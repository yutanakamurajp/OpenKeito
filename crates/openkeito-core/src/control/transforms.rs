//! The transformations between phase quantities and the rotating dq0 frame,
//! and the phase-locked loop.

use std::f64::consts::PI;

use openkeito_model as model;

use super::dynamic::wrapped;
use super::{Block, Build, Context};
use crate::frequency::{Lag, PositiveSequenceFrequency};

/// 120 degrees.
const SHIFT: f64 = 2.0 * PI / 3.0;

/// (d, q, zero) of the phase quantities `x` for the angle `theta` of the d
/// axis ahead of the axis of phase a; the q axis leads the d axis by 90
/// degrees and amplitudes are kept:
/// d + j q = 2/3 (a + b e^{j 2pi/3} + c e^{-j 2pi/3}) e^{-j theta}.
#[inline]
pub(super) fn to_dq0(x: [f64; 3], theta: f64) -> [f64; 3] {
    let [a, b, c] = x;
    let (s0, c0) = theta.sin_cos();
    let (s1, c1) = (theta - SHIFT).sin_cos();
    let (s2, c2) = (theta + SHIFT).sin_cos();
    [
        2.0 / 3.0 * (a * c0 + b * c1 + c * c2),
        -2.0 / 3.0 * (a * s0 + b * s1 + c * s2),
        (a + b + c) / 3.0,
    ]
}

/// The inverse of `to_dq0`.
#[inline]
pub(super) fn to_abc(dq0: [f64; 3], theta: f64) -> [f64; 3] {
    let [d, q, zero] = dq0;
    let (s0, c0) = theta.sin_cos();
    let (s1, c1) = (theta - SHIFT).sin_cos();
    let (s2, c2) = (theta + SHIFT).sin_cos();
    [
        d * c0 - q * s0 + zero,
        d * c1 - q * s1 + zero,
        d * c2 - q * s2 + zero,
    ]
}

#[derive(Clone)]
pub(super) struct AbcToDq0 {
    inputs: [usize; 3],
    angle: usize,
}

impl AbcToDq0 {
    pub fn new(t: &model::AbcToDq0, b: &Build) -> Self {
        AbcToDq0 {
            inputs: b.three(&t.inputs),
            angle: b.signal(&t.angle),
        }
    }
}

impl AbcToDq0 {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        let x = self.inputs.map(|k| signals[k]);
        out.copy_from_slice(&to_dq0(x, signals[self.angle]));
    }
}

impl Block for AbcToDq0 {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct Dq0ToAbc {
    d: usize,
    q: usize,
    zero: Option<usize>,
    angle: usize,
}

impl Dq0ToAbc {
    pub fn new(t: &model::Dq0ToAbc, b: &Build) -> Self {
        Dq0ToAbc {
            d: b.signal(&t.d),
            q: b.signal(&t.q),
            zero: t.zero.as_deref().map(|z| b.signal(z)),
            angle: b.signal(&t.angle),
        }
    }
}

impl Dq0ToAbc {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        let zero = self.zero.map_or(0.0, |k| signals[k]);
        let dq0 = [signals[self.d], signals[self.q], zero];
        out.copy_from_slice(&to_abc(dq0, signals[self.angle]));
    }
}

impl Block for Dq0ToAbc {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The frequency of the positive sequence of three phase quantities
/// (`crate::frequency`), as a voltage_dependent_load measures it at its
/// terminals: the same numbers for the same phases at the grid points. At t
/// = 0 the inputs are taken to have been balanced at the rated frequency over
/// the last periods (the space vector turned back is constant), so that the
/// deviation starts at 0.
pub(super) struct FrequencyMeter {
    inputs: [usize; 3],
    f0: f64,
    meter: PositiveSequenceFrequency,
    lag: Lag,
    /// The input of the lag and the output at the grid point being
    /// evaluated.
    next: (f64, f64),
}

impl FrequencyMeter {
    pub fn new(m: &model::FrequencyMeter, b: &Build) -> Self {
        FrequencyMeter {
            inputs: b.three(&m.inputs),
            f0: m.rated_frequency_hz,
            meter: PositiveSequenceFrequency::new(
                m.rated_frequency_hz,
                b.h,
                m.maximum_deviation(),
                m.rated_amplitude,
            ),
            lag: Lag::new(m.time_constant_s, b.h),
            next: (0.0, 0.0),
        }
    }
}

impl Block for FrequencyMeter {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let x = self.inputs.map(|k| signals[k]);
        let raw = self.meter.peek(x).deviation;
        let y = self.lag.peek(raw);
        self.next = (raw, y);
        out[0] = self.f0 + y;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, signals: &[f64]) {
        let x = self.inputs.map(|k| signals[k]);
        let r = self.meter.peek(x);
        self.meter.take(&r);
        self.lag.take(self.next.0, self.next.1);
    }
}

/// The space vector of balanced phases is their phasor (a check of the
/// convention that `frequency_meter` shares with `abc_to_dq0`).
#[cfg(test)]
#[test]
fn the_space_vector_is_the_dq_frame_at_angle_0() {
    let x = [311.0, -47.5, 12.25];
    let [d, q, _] = to_dq0(x, 0.0);
    let s = crate::frequency::space_vector(x);
    assert!((s.re - d).abs() < 1e-12 && (s.im - q).abs() < 1e-12);
}

/// Phase-locked loop in the synchronous reference frame [Kaura, Blasko;
/// Chung]: with e = q(theta) / rated amplitude,
///
/// ```text
/// integral' = Ki e,   omega = omega0 + Kp e + integral,   theta' = omega.
/// ```
///
/// Both states are integrated with the trapezoidal rule. The present e
/// depends on the present theta, so the step is one equation for theta,
///
/// ```text
/// theta = theta_prev + h/2 (omega_prev + omega0 + integral_prev
///         + Ki h/2 e_prev + (Kp + Ki h/2) e(theta)),
/// ```
///
/// solved by Newton's method with de/dtheta = -d / rated amplitude. The
/// result is that of the loop built from the blocks abc_to_dq0, pi and
/// integrator.
///
/// Within a step (`preview`) the angle advances at the frequency of the last
/// grid point, theta_k + omega_k (t - t_k), while the frequency, d and q hold:
/// a gate made from the angle then switches within the step as one made from
/// a sine wave does.
pub(super) struct Pll {
    inputs: [usize; 3],
    omega0: f64,
    rated: f64,
    kp: f64,
    ki: f64,
    initial_angle: Option<f64>,
    /// Angle (folded into [0, 2 pi)), integral, error and frequency at the
    /// last grid point.
    theta: f64,
    integral: f64,
    e_prev: f64,
    omega_prev: f64,
    /// Time of the last grid point (for `preview`).
    t_prev: f64,
    /// The same at the grid point being evaluated.
    next: [f64; 4],
    /// A signal that holds the frequency while it is >= 0.5.
    hold: Option<usize>,
    /// The phases of the positive sequence whose angle the held angle
    /// follows, and the smallest magnitude (in the units of the inputs) at
    /// which it does.
    hold_angle: Option<([usize; 3], f64)>,
}

/// Passes of Newton's method; it converges in two or three while
/// h/2 (Kp + Ki h/2) is small against 1.
const PLL_ITERATIONS: usize = 30;

impl Pll {
    pub fn new(p: &model::Pll, b: &Build) -> Self {
        Pll {
            inputs: b.three(&p.inputs),
            omega0: 2.0 * PI * p.nominal_frequency_hz,
            rated: p.rated_amplitude,
            kp: p.proportional_gain,
            ki: p.integral_gain_per_s,
            initial_angle: p.initial_angle_rad,
            theta: 0.0,
            integral: 0.0,
            e_prev: 0.0,
            omega_prev: 0.0,
            t_prev: 0.0,
            next: [0.0; 4],
            hold: p.hold.as_deref().map(|s| b.signal(s)),
            hold_angle: p.hold_angle_inputs.as_ref().map(|i| {
                (
                    b.three(i),
                    p.hold_angle_minimum_pu
                        .unwrap_or(model::DEFAULT_HOLD_ANGLE_MINIMUM_PU)
                        * p.rated_amplitude,
                )
            }),
        }
    }
}

impl Block for Pll {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let x = self.inputs.map(|k| signals[k]);
        let (theta, integral, dq0) = if ctx.start {
            // Locked: the angle of the space vector of the inputs, so that
            // q = 0 and d > 0.
            let theta = self.initial_angle.unwrap_or_else(|| {
                let [alpha, beta, _] = to_dq0(x, 0.0);
                beta.atan2(alpha)
            });
            (theta, 0.0, to_dq0(x, theta))
        } else if self.hold.is_some_and(|k| signals[k] >= 0.5) {
            // Held: the frequency of the integral alone, omega0 + integral
            // (the proportional term Kp e of the grid point before is left
            // out: taken in a transient it would hold a frequency off by
            // it), the integral and the angle advancing at it; no error is
            // taken in, and the error of the trapezoidal rule starts afresh
            // when the hold ends. With `hold_angle_inputs` the angle is
            // that of the positive sequence, as long as its magnitude is
            // not below the minimum (an angle of nothing is noise, and
            // atan2(0, 0) is not an angle): the loop then goes on from it.
            let omega = self.omega0 + self.integral;
            let mut theta = self.theta + ctx.h * omega;
            if let Some((inputs, minimum)) = self.hold_angle {
                let [alpha, beta, _] = to_dq0(inputs.map(|k| signals[k]), 0.0);
                let magnitude = alpha.hypot(beta);
                if magnitude > 0.0 && magnitude >= minimum {
                    theta = beta.atan2(alpha);
                }
            }
            let dq0 = to_dq0(x, theta);
            let theta = wrapped(theta, 2.0 * PI);
            self.next = [theta, self.integral, 0.0, omega];
            out.copy_from_slice(&[theta, omega / (2.0 * PI), dq0[0], dq0[1]]);
            return;
        } else {
            let half = ctx.h / 2.0;
            let gain = self.kp + self.ki * half;
            let known = self.theta
                + half
                    * (self.omega_prev
                        + self.omega0
                        + self.integral
                        + self.ki * half * self.e_prev);
            let mut theta = self.theta + ctx.h * self.omega_prev;
            let mut dq0 = to_dq0(x, theta);
            let mut settled = false;
            for _ in 0..PLL_ITERATIONS {
                let residual = known + half * gain * dq0[1] / self.rated - theta;
                let slope = -half * gain * dq0[0] / self.rated - 1.0;
                let step = residual / slope;
                theta -= step;
                dq0 = to_dq0(x, theta);
                // A few units of rounding of theta.
                if step.abs() <= 8.0 * f64::EPSILON * theta.abs().max(1.0) {
                    settled = true;
                    break;
                }
            }
            if !settled {
                // Not a number: the run stops and names the signal.
                theta = f64::NAN;
            }
            let e = dq0[1] / self.rated;
            (
                theta,
                self.integral + self.ki * half * (self.e_prev + e),
                dq0,
            )
        };
        let e = dq0[1] / self.rated;
        let omega = self.omega0 + self.kp * e + integral;
        let theta = wrapped(theta, 2.0 * PI);
        self.next = [theta, integral, e, omega];
        out.copy_from_slice(&[theta, omega / (2.0 * PI), dq0[0], dq0[1]]);
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, ctx: &Context, _signals: &[f64]) {
        [self.theta, self.integral, self.e_prev, self.omega_prev] = self.next;
        self.t_prev = ctx.t;
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, t: f64, _signals: &[f64], out: &mut [f64]) {
        // out holds the outputs of the last grid point: advance the angle
        // only (the measured inputs, and with them d, q and the frequency,
        // hold over the step).
        out[0] = wrapped(self.theta + self.omega_prev * (t - self.t_prev), 2.0 * PI);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_transformation_and_its_inverse_give_the_phases_back() {
        // Unbalanced values with a zero component, at angles around the
        // circle: the round trip differs by rounding only.
        let x = [311.0, -47.5, 12.25];
        for k in 0..64 {
            let theta = -7.0 + 0.3 * k as f64;
            let back = to_abc(to_dq0(x, theta), theta);
            for p in 0..3 {
                assert!((back[p] - x[p]).abs() < 4e-13, "theta {theta}: {back:?}");
            }
        }
    }

    #[test]
    fn balanced_phases_give_the_phasor_in_the_rotating_frame() {
        // Phasor X = 100 V rms at 30 degrees (cosine reference, sequence a,
        // b, c) and theta = w t + theta0: d + j q = sqrt(2) X e^{-j theta0},
        // constant in time.
        let (rms, angle, theta0) = (100.0_f64, 30.0_f64.to_radians(), 0.2);
        let peak = std::f64::consts::SQRT_2 * rms;
        let w = 2.0 * PI * 50.0;
        for k in 0..40 {
            let t = 1e-3 * k as f64;
            let phase = |shift: f64| peak * (w * t + angle + shift).cos();
            let x = [phase(0.0), phase(-SHIFT), phase(SHIFT)];
            let [d, q, zero] = to_dq0(x, w * t + theta0);
            assert!((d - peak * (angle - theta0).cos()).abs() < 1e-11, "t {t}");
            assert!((q - peak * (angle - theta0).sin()).abs() < 1e-11, "t {t}");
            assert!(zero.abs() < 1e-12);
        }
    }
}
