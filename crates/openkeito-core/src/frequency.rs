//! Means over a period, and the frequency of the positive sequence of three
//! phase quantities that a `voltage_dependent_load` with
//! `frequency_dependence` and the block `frequency_meter` measure.
//!
//! The space vector of the phases, turned back at the rated angular
//! frequency w0, is averaged over the last period T0 = 1/f0 (the values at
//! the grid points joined by straight lines, as in [`Window`]):
//!
//! ```text
//! z(t)  = 2/3 (a + b e^{j 2pi/3} + c e^{-j 2pi/3}) e^{-j w0 t}
//! V+(t) = mean of z over [t - T0, t]
//! df(t) = (phi(t) - phi(t - T0)) / (2 pi T0)
//! ```
//!
//! For balanced phases sqrt(2) V cos(w t + theta) the space vector is
//! sqrt(2) V e^{j(w t + theta)}; at w = w0 the mean removes a negative
//! sequence and every harmonic of whole order, and V+ is the phasor of the
//! positive sequence (Phadke and Thorp 2008, section 4.2, with a window of
//! one period). Its angle phi, unwrapped from grid point to grid point,
//! advances at 2 pi (f - f0), and df is the mean frequency deviation over
//! the last period. Off the rated frequency the window no longer fits a
//! whole period, and a negative sequence leaves a ripple of twice the
//! frequency (ibid., equation 3.22).
//!
//! Where |V+| is below `LOW` of the rated amplitude (a fault to 0 V) the
//! angle has no meaning: it advances at the deviation of the last grid
//! point. The deviation is held within the largest one asked for.

use std::f64::consts::PI;

use crate::linalg::Complex64;

/// The mean of a quantity over the last `length` time steps (not a whole
/// number), from its values at the grid points joined by straight lines.
pub(crate) struct Window {
    /// Whole steps in the window and the rest.
    whole: usize,
    rest: f64,
    /// The last `whole + 1` values given to `push`, as a ring; `next` is
    /// the place of the next one (the oldest value).
    values: Vec<f64>,
    next: usize,
    /// Sum of the last `whole - 1` values.
    inner: f64,
}

impl Window {
    pub fn new(length: f64) -> Window {
        let whole = (length + 1e-9).floor().max(2.0);
        let rest = (length - whole).max(0.0);
        Window {
            whole: whole as usize,
            rest: if rest < 1e-9 { 0.0 } else { rest },
            values: Vec::new(),
            next: 0,
            inner: 0.0,
        }
    }

    /// Number of values that are kept.
    fn len(&self) -> usize {
        self.whole + 1
    }

    /// Fills the window; `values` gives the value `k` steps before the next
    /// one, k >= 1.
    pub fn fill(&mut self, value: impl Fn(usize) -> f64) {
        let n = self.len();
        self.values = (0..n).map(|i| value(n - i)).collect();
        self.next = 0;
        self.sum();
    }

    /// The value `k` places before the next one, 1 <= k <= len.
    #[inline]
    fn before(&self, k: usize) -> f64 {
        let n = self.len();
        self.values[(self.next + n - k) % n]
    }

    fn sum(&mut self) {
        self.inner = (1..self.whole).map(|k| self.before(k)).sum();
    }

    /// The mean over the window that ends at the value `new`, which follows
    /// the last one pushed. Before the first value, the quantity is taken to
    /// have had the value `new`.
    pub fn mean(&self, new: f64) -> f64 {
        if self.values.is_empty() {
            return new;
        }
        let (oldest, f) = (self.before(self.whole), self.rest);
        let mut total = 0.5 * new + self.inner + 0.5 * oldest;
        if f > 0.0 {
            let beyond = self.before(self.whole + 1);
            total += f * (oldest + 0.5 * f * (beyond - oldest));
        }
        total / (self.whole as f64 + f)
    }

    pub fn push(&mut self, new: f64) {
        if self.values.is_empty() {
            self.fill(|_| new);
        }
        self.inner += new - self.before(self.whole - 1);
        self.values[self.next] = new;
        self.next += 1;
        if self.next == self.len() {
            self.next = 0;
            // The rounding of the running sum does not grow.
            self.sum();
        }
    }

    /// The value `length` steps before the value `new` that follows the
    /// last one pushed, on the straight line between the grid points around
    /// it. The window must have been filled.
    fn delayed(&self) -> f64 {
        let near = self.before(self.whole);
        if self.rest > 0.0 {
            near + self.rest * (self.before(self.whole + 1) - near)
        } else {
            near
        }
    }
}

/// Fraction of the rated amplitude below which the angle of V+ is not
/// measured.
pub(crate) const LOW: f64 = 0.05;

/// The space vector 2/3 (a + b e^{j 2pi/3} + c e^{-j 2pi/3}).
#[inline]
pub(crate) fn space_vector(v: [f64; 3]) -> Complex64 {
    let [a, b, c] = v;
    Complex64::new(
        2.0 / 3.0 * (a - 0.5 * b - 0.5 * c),
        (b - c) / 3.0_f64.sqrt(),
    )
}

/// `deviation` held within +-`largest`, and whether it had to be.
#[inline]
pub(crate) fn held(deviation: f64, largest: f64) -> (f64, bool) {
    if deviation > largest {
        (largest, true)
    } else if deviation < -largest {
        (-largest, true)
    } else {
        (deviation, false)
    }
}

/// What a grid point gives the measurement: kept by `take`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reading {
    /// The turned space vector of the grid point.
    z: Complex64,
    /// The unwrapped angle of V+.
    phi: f64,
    /// The deviation in Hz, held, and whether it had to be.
    pub deviation: f64,
    pub limited: bool,
}

/// The frequency of the positive sequence (see the module).
pub(crate) struct PositiveSequenceFrequency {
    f0: f64,
    /// f0 h: the turn of the reference over a time step, in periods.
    turn: f64,
    /// h (s).
    h: f64,
    /// Largest deviation (Hz).
    largest: f64,
    /// |V+| below which the angle is not measured.
    low: f64,
    re: Window,
    im: Window,
    /// The angles of V+ at the last grid points (a window of the same
    /// length, of which only the ring is used).
    angles: Window,
    /// Index of the next grid point: 0 at t = 0.
    index: i64,
    /// The held deviation of the last grid point (Hz).
    deviation: f64,
    filled: bool,
}

impl PositiveSequenceFrequency {
    /// For the rated frequency `f0` (Hz), the time step `h` (s), the
    /// largest deviation (Hz) and the rated amplitude of the phases.
    pub fn new(f0: f64, h: f64, largest: f64, amplitude: f64) -> Self {
        let length = 1.0 / (f0 * h);
        PositiveSequenceFrequency {
            f0,
            turn: f0 * h,
            h,
            largest,
            low: LOW * amplitude,
            re: Window::new(length),
            im: Window::new(length),
            angles: Window::new(length),
            index: 0,
            deviation: 0.0,
            filled: false,
        }
    }

    /// e^{-j w0 t} at the grid point `index`.
    #[inline]
    fn reference(&self, index: i64) -> Complex64 {
        let periods = (index as f64 * self.turn).rem_euclid(1.0);
        let (s, c) = (2.0 * PI * periods).sin_cos();
        Complex64::new(c, -s)
    }

    /// The reading of the phases `v` at the next grid point; nothing is
    /// changed. Before a fill the phases are taken to have been balanced at
    /// the rated frequency over the last periods: the deviation is 0.
    pub fn peek(&self, v: [f64; 3]) -> Reading {
        let z = space_vector(v) * self.reference(self.index);
        if !self.filled {
            return Reading {
                z,
                phi: z.im.atan2(z.re),
                deviation: 0.0,
                limited: false,
            };
        }
        let mean = Complex64::new(self.re.mean(z.re), self.im.mean(z.im));
        let last = self.angles.before(1);
        let phi = if mean.norm() < self.low {
            last + 2.0 * PI * self.deviation * self.h
        } else {
            let turned = (mean.im.atan2(mean.re) - last + PI).rem_euclid(2.0 * PI) - PI;
            last + turned
        };
        let raw = (phi - self.angles.delayed()) * self.f0 / (2.0 * PI);
        let (deviation, limited) = held(raw, self.largest);
        Reading {
            z,
            phi,
            deviation,
            limited,
        }
    }

    /// Keeps a reading of `peek` as that of the next grid point.
    pub fn take(&mut self, r: &Reading) {
        if !self.filled {
            self.fill_constant(r.z, r.phi);
        }
        self.re.push(r.z.re);
        self.im.push(r.z.im);
        self.angles.push(r.phi);
        self.deviation = r.deviation;
        self.index += 1;
    }

    /// The past of a quantity that was z at every grid point, with V+ at the
    /// angle `phi`.
    fn fill_constant(&mut self, z: Complex64, phi: f64) {
        self.re.fill(|_| z.re);
        self.im.fill(|_| z.im);
        self.angles.fill(|_| phi);
        self.deviation = 0.0;
        self.filled = true;
    }

    /// Fills the past from the phases `v(k)` at the grid points k steps
    /// before t = 0 (k >= 1), as a run that measured them would have, so
    /// that the measurement at t = 0 goes on from it.
    pub fn fill(&mut self, v: impl Fn(usize) -> [f64; 3]) {
        // V+ at the past grid points whose angles the first deviation reads,
        // from the values before them.
        let first = self.angles.len() + 1;
        self.index = -(first as i64);
        // z at k = first, first + 1, ...
        let z: Vec<Complex64> = (first..=first + self.re.len())
            .map(|k| space_vector(v(k)) * self.reference(-(k as i64)))
            .collect();
        self.re.fill(|k| z[k].re);
        self.im.fill(|k| z[k].im);
        let start = Complex64::new(self.re.mean(z[0].re), self.im.mean(z[0].im));
        self.angles.fill(|_| start.im.atan2(start.re));
        self.deviation = 0.0;
        self.filled = true;
        for k in (1..=first).rev() {
            let r = self.peek(v(k));
            self.take(&r);
        }
        debug_assert_eq!(self.index, 0);
    }

    /// The held deviation of the last grid point, in Hz.
    #[cfg(test)]
    pub fn deviation(&self) -> f64 {
        self.deviation
    }
}

/// A lag T y' = x - y by the trapezoidal rule, as the block `lag`; with T =
/// 0 the output is the input. It starts at its first input.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lag {
    /// h / (2 T); infinite for T = 0.
    a: f64,
    y: f64,
    x: f64,
    started: bool,
}

impl Lag {
    pub fn new(time_constant_s: f64, h: f64) -> Lag {
        Lag {
            a: h / (2.0 * time_constant_s),
            y: 0.0,
            x: 0.0,
            started: false,
        }
    }

    /// The output for the input `x` at the next grid point.
    #[inline]
    pub fn peek(&self, x: f64) -> f64 {
        if !self.started || self.a.is_infinite() {
            x
        } else {
            ((1.0 - self.a) * self.y + self.a * (self.x + x)) / (1.0 + self.a)
        }
    }

    /// Keeps the input `x` and the output `y` of the next grid point.
    pub fn take(&mut self, x: f64, y: f64) {
        self.x = x;
        self.y = y;
        self.started = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mean of the values joined by straight lines, over a window of
    /// `length` steps that ends at value n.
    fn mean(values: &dyn Fn(f64) -> f64, n: usize, length: f64) -> f64 {
        // Every straight piece by its ends, from the newest back.
        let (mut total, mut from) = (0.0, n as f64);
        let end = n as f64 - length;
        while from > end + 1e-12 {
            let to = (from - 1.0).max(end);
            total += 0.5 * (from - to) * (values(from) + values(to));
            from = to;
        }
        total / length
    }

    #[test]
    fn the_window_is_the_mean_of_the_joined_values() {
        let at_grid = |k: i64| (0.37 * k as f64).sin() + 2.0;
        let joined = |x: f64| {
            let k = x.floor();
            let f = x - k;
            (1.0 - f) * at_grid(k as i64) + f * at_grid(k as i64 + 1)
        };
        for length in [20.0, 20.25, 33.333, 400.0] {
            let mut w = Window::new(length);
            w.fill(|k| at_grid(-(k as i64)));
            for n in 0..3000usize {
                let new = at_grid(n as i64);
                let exact = mean(&joined, n, length);
                assert!((w.mean(new) - exact).abs() < 1e-12, "{length} {n}");
                assert!(
                    (w.delayed() - joined(n as f64 - length)).abs() < 1e-12,
                    "{length} {n}"
                );
                w.push(new);
            }
        }
    }

    #[test]
    fn a_window_without_values_takes_the_first_one_for_the_past() {
        let mut w = Window::new(20.5);
        assert_eq!(w.mean(3.0), 3.0);
        w.push(3.0);
        assert!((w.mean(3.0) - 3.0).abs() < 1e-14);
    }

    /// Phases of `amplitude` at `f` Hz with a negative sequence of `negative`
    /// of it and the harmonics 5 (5 %) and 7 (3 %) when `harmonics`.
    fn phases(t: f64, f: f64, negative: f64, harmonics: bool) -> [f64; 3] {
        let w = 2.0 * PI * f;
        [0.0, -1.0, 1.0].map(|k: f64| {
            let shift = k * 2.0 * PI / 3.0;
            let mut v = (w * t + shift).cos() + negative * (w * t - shift + 0.3).cos();
            if harmonics {
                v += 0.05 * (5.0 * (w * t + shift)).cos() + 0.03 * (7.0 * (w * t + shift)).cos();
            }
            v
        })
    }

    /// The largest error of the deviation after the first two periods.
    fn largest_error(f: f64, negative: f64, harmonics: bool, h: f64) -> f64 {
        let mut m = PositiveSequenceFrequency::new(50.0, h, 5.0, 1.0);
        m.fill(|k| phases(-(k as f64) * h, f, negative, harmonics));
        let mut worst = 0.0_f64;
        for n in 0..(0.2 / h) as usize {
            let r = m.peek(phases(n as f64 * h, f, negative, harmonics));
            m.take(&r);
            worst = worst.max((r.deviation - (f - 50.0)).abs());
        }
        worst
    }

    #[test]
    fn at_the_rated_frequency_harmonics_and_a_negative_sequence_leave_no_error() {
        for h in [5e-5, 4.7e-5] {
            let e = largest_error(50.0, 0.3, true, h);
            assert!(e < 1e-10, "{h}: {e}");
        }
        // Off the rated frequency, a balanced input is still exact.
        let e = largest_error(49.5, 0.0, false, 5e-5);
        assert!(e < 1e-9, "{e}");
        let harmonics = largest_error(49.5, 0.0, true, 5e-5);
        let negative = largest_error(49.5, 0.3, false, 5e-5);
        println!("49.5 Hz: harmonics {harmonics:.2e} Hz, negative sequence 30 % {negative:.2e} Hz");
        assert!(
            harmonics < 5e-4 && negative < 3e-3,
            "{harmonics} {negative}"
        );
    }

    #[test]
    fn the_deviation_is_held_and_counted() {
        let (h, f) = (5e-5, 50.0);
        let mut m = PositiveSequenceFrequency::new(f, h, 5.0, 1.0);
        m.fill(|k| phases(-(k as f64) * h, f, 0.0, false));
        let mut limited = 0;
        // A jump of the angle by 90 degrees.
        for n in 0..2000usize {
            let t = n as f64 * h;
            let v = phases(t + 0.25 / f, f, 0.0, false);
            let r = m.peek(v);
            m.take(&r);
            assert!(r.deviation.abs() <= 5.0);
            limited += r.limited as u32;
        }
        assert!(limited > 0);
        assert!(m.deviation().abs() < 1e-9, "{}", m.deviation());
    }

    #[test]
    fn a_lag_of_0_passes_its_input() {
        let mut l = Lag::new(0.0, 1e-4);
        for x in [1.0, -2.0, 3.5] {
            let y = l.peek(x);
            assert_eq!(y, x);
            l.take(x, y);
        }
        let mut l = Lag::new(0.02, 1e-4);
        let mut y = 0.0;
        for k in 0..2000 {
            let x = if k == 0 { 0.0 } else { 1.0 };
            y = l.peek(x);
            l.take(x, y);
        }
        // 0.2 s = 10 T.
        assert!((y - (1.0 - (-10.0_f64).exp())).abs() < 1e-6, "{y}");
    }
}
