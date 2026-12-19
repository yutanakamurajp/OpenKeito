//! The positive sequence of three phase quantities by delayed-signal
//! cancellation (the block `positive_sequence`).

use std::f64::consts::PI;

use openkeito_model as model;

use super::{Block, Build, Context};

/// sqrt(3) / 2.
const HALF_SQRT3: f64 = 0.866_025_403_784_438_6;

/// y(t) = (s(t) + j s(t - T/4)) / 2 with s = alpha + j beta, T/4 = (k + r) h.
///
/// The vectors of the last k + 1 grid points are kept and the two around
/// t - T/4 joined by a straight line, as in `Delay`.
pub(super) struct PositiveSequence {
    inputs: [usize; 3],
    k: usize,
    r: f64,
    /// 2 pi f0 h: the turn of the vector in one step at the nominal
    /// frequency, for the history before t = 0.
    turn: f64,
    /// (alpha, beta) of the last k + 1 grid points; `head` is the latest.
    ring: Vec<[f64; 2]>,
    head: usize,
}

impl PositiveSequence {
    pub fn new(c: &model::PositiveSequence, b: &Build) -> Self {
        let steps = 0.25 / c.nominal_frequency_hz / b.h;
        // Within rounding of a whole number of steps counts as that number.
        let k = (steps + 1e-9).floor();
        let r = if steps - k < 1e-9 { 0.0 } else { steps - k };
        let k = k as usize;
        PositiveSequence {
            inputs: b.three(&c.inputs),
            k,
            r,
            turn: 2.0 * PI * c.nominal_frequency_hz * b.h,
            ring: vec![[0.0; 2]; k + 1],
            head: 0,
        }
    }

    /// The vector `back` grid points before the last one.
    #[inline]
    fn past(&self, back: usize) -> [f64; 2] {
        let n = self.ring.len();
        self.ring[(self.head + n - back) % n]
    }

    /// (alpha, beta) of the phase quantities `x`: 2/3 (a + e^{j 2 pi/3} b +
    /// e^{j 4 pi/3} c).
    #[inline]
    fn alpha_beta(x: [f64; 3]) -> [f64; 2] {
        let [a, b, c] = x;
        [2.0 / 3.0 * (a - 0.5 * (b + c)), (b - c) / 3.0_f64.sqrt()]
    }
}

impl Block for PositiveSequence {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let [alpha, beta] = Self::alpha_beta(self.inputs.map(|k| signals[k]));
        if ctx.start {
            // Before t = 0 the vector was the one of t = 0 turned back at
            // the nominal frequency: the grid point `back + 1` steps before
            // t = 0 holds s(0) e^{-j turn (back + 1)}.
            self.head = 0;
            let n = self.ring.len();
            for back in 0..n {
                let (sin, cos) = (-self.turn * (back + 1) as f64).sin_cos();
                self.ring[(n - back) % n] = [alpha * cos - beta * sin, alpha * sin + beta * cos];
            }
        }
        let newer = if self.k == 0 {
            [alpha, beta]
        } else {
            self.past(self.k - 1)
        };
        let [ad, bd] = if self.r == 0.0 {
            newer
        } else {
            let older = self.past(self.k);
            [
                (1.0 - self.r) * newer[0] + self.r * older[0],
                (1.0 - self.r) * newer[1] + self.r * older[1],
            ]
        };
        // y = (s + j s_d) / 2.
        let pa = 0.5 * (alpha - bd);
        let pb = 0.5 * (beta + ad);
        out[0] = pa;
        out[1] = -0.5 * pa + HALF_SQRT3 * pb;
        out[2] = -0.5 * pa - HALF_SQRT3 * pb;
        let magnitude = pa.hypot(pb);
        out[3] = magnitude;
        out[4] = if magnitude > 0.0 { pb.atan2(pa) } else { 0.0 };
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, signals: &[f64]) {
        let v = Self::alpha_beta(self.inputs.map(|k| signals[k]));
        self.head = (self.head + 1) % self.ring.len();
        self.ring[self.head] = v;
    }
}
