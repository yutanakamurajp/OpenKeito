//! The control law of the test DLL: a phase-locked loop and a current
//! control in the rotating frame, written with the same arithmetic, in the
//! same order, as the OpenKeito blocks `pll`, `abc_to_dq0`, `sum`, `gain`,
//! `pi_dq` and `dq0_to_abc` (crates/openkeito-core/src/control). Called
//! every `dt`, it gives at dt = time_step_s what those blocks give, to the
//! last bit when the inputs are the same.
//!
//! All the state is in two arrays, as the IEEE/Cigre DLL interface keeps it
//! in the instance: `d` (`DOUBLE_STATES` values) and `n` (`INT_STATES`).

use std::f64::consts::PI;

/// Number of the states of type real64_T and int32_T.
pub const DOUBLE_STATES: usize = 9;
pub const INT_STATES: usize = 2;

/// Indices of the states.
const THETA: usize = 0;
const PLL_INTEGRAL: usize = 1;
const PLL_ERROR: usize = 2;
const OMEGA: usize = 3;
const X_D: usize = 4;
const X_Q: usize = 5;
const E_D: usize = 6;
const E_Q: usize = 7;
const T_PREV: usize = 8;
const STARTED: usize = 0;
const CALLS: usize = 1;

/// The parameters.
#[derive(Debug, Clone, Copy)]
pub struct Gains {
    /// Rated peak of the phase voltages (V): the PLL error is q / vpk.
    pub vpk: f64,
    /// Nominal frequency (Hz).
    pub f0: f64,
    /// Gains of the PLL (rad/s and rad/s^2 per unit of error).
    pub kp_pll: f64,
    pub ki_pll: f64,
    /// Gains of the current control (V/A and V/(A s)).
    pub kp: f64,
    pub ki: f64,
    /// Inductance of the filter (H), for the decoupling 2 pi f0 Lf.
    pub lf: f64,
}

/// What the control reads at a call.
#[derive(Debug, Clone, Copy)]
pub struct Inputs {
    /// Phase voltages at the point of connection and currents of the filter.
    pub v: [f64; 3],
    pub i: [f64; 3],
    /// References of the currents in d and q.
    pub i_ref: [f64; 2],
    /// False: the outputs are the measured voltages (no control).
    pub enable: bool,
}

/// What the control gives: the voltages of the source and the angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outputs {
    pub e: [f64; 3],
    pub theta: f64,
    /// Calls so far, this one included.
    pub calls: u32,
}

const SHIFT: f64 = 2.0 * PI / 3.0;
const PLL_ITERATIONS: usize = 30;

/// The amplitude-invariant transformation of the block abc_to_dq0.
pub fn to_dq0(x: [f64; 3], theta: f64) -> [f64; 3] {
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

/// The inverse (block dq0_to_abc).
pub fn to_abc(dq0: [f64; 3], theta: f64) -> [f64; 3] {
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

fn wrapped(x: f64, period: f64) -> f64 {
    let r = x.rem_euclid(period);
    if r >= period {
        0.0
    } else {
        r
    }
}

/// One call at time `t`, `dt` after the last one.
pub fn step(g: &Gains, dt: f64, t: f64, x: &Inputs, d: &mut [f64], n: &mut [i32]) -> Outputs {
    n[CALLS] += 1;
    let calls = n[CALLS] as u32;
    if !x.enable {
        return Outputs {
            e: x.v,
            theta: 0.0,
            calls,
        };
    }
    let start = n[STARTED] == 0;
    n[STARTED] = 1;
    // The PLL.
    let omega0 = 2.0 * PI * g.f0;
    let (theta, integral, dq0) = if start {
        let [alpha, beta, _] = to_dq0(x.v, 0.0);
        let theta = beta.atan2(alpha);
        (theta, 0.0, to_dq0(x.v, theta))
    } else {
        let half = dt / 2.0;
        let gain = g.kp_pll + g.ki_pll * half;
        let known = d[THETA]
            + half * (d[OMEGA] + omega0 + d[PLL_INTEGRAL] + g.ki_pll * half * d[PLL_ERROR]);
        let mut theta = d[THETA] + dt * d[OMEGA];
        let mut dq0 = to_dq0(x.v, theta);
        let mut settled = false;
        for _ in 0..PLL_ITERATIONS {
            let residual = known + half * gain * dq0[1] / g.vpk - theta;
            let slope = -half * gain * dq0[0] / g.vpk - 1.0;
            let step = residual / slope;
            theta -= step;
            dq0 = to_dq0(x.v, theta);
            if step.abs() <= 8.0 * f64::EPSILON * theta.abs().max(1.0) {
                settled = true;
                break;
            }
        }
        if !settled {
            theta = f64::NAN;
        }
        let e = dq0[1] / g.vpk;
        (
            theta,
            d[PLL_INTEGRAL] + g.ki_pll * half * (d[PLL_ERROR] + e),
            dq0,
        )
    };
    let e = dq0[1] / g.vpk;
    let omega = omega0 + g.kp_pll * e + integral;
    let theta = wrapped(theta, 2.0 * PI);
    d[THETA] = theta;
    d[PLL_INTEGRAL] = integral;
    d[PLL_ERROR] = e;
    d[OMEGA] = omega;
    let (vd, vq) = (dq0[0], dq0[1]);
    // The currents in the frame of the PLL, the errors and the decoupling.
    let idq = to_dq0(x.i, theta);
    let err = [x.i_ref[0] - idq[0], x.i_ref[1] - idq[1]];
    let wl = 2.0 * PI * g.f0 * g.lf;
    let ff = [vd - wl * idq[1], vq + wl * idq[0]];
    // The PI controllers (trapezoidal rule from the last call).
    let mut xi = [d[X_D], d[X_Q]];
    if !start {
        let half = g.ki * 0.5 * (t - d[T_PREV]);
        xi = [
            xi[0] + half * (err[0] + d[E_D]),
            xi[1] + half * (err[1] + d[E_Q]),
        ];
    }
    let u = [g.kp * err[0] + xi[0] + ff[0], g.kp * err[1] + xi[1] + ff[1]];
    d[X_D] = xi[0];
    d[X_Q] = xi[1];
    d[E_D] = err[0];
    d[E_Q] = err[1];
    d[T_PREV] = t;
    Outputs {
        e: to_abc([u[0], u[1], 0.0], theta),
        theta,
        calls,
    }
}
