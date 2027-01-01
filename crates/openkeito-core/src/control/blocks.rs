//! The first block types: constant, gain, sum, triangular carrier,
//! comparator, PI controller and the measurements.

use std::sync::Arc;

use openkeito_model as model;

use super::{apply_limits, Block, Bound, Build, Context, NO_WIDTH};

/// The output of a gain block. The expressions of this and the other plain
/// blocks are functions of their own, which the blocks (`evaluate`,
/// `preview`) and the compiled program of `ir.rs` both call: there is one
/// formula of each, and the same rounding.
#[inline]
pub(super) fn gain(k: f64, x: f64) -> f64 {
    k * x
}

/// Sum of sign * input, from `(sign, input)` pairs.
#[inline]
pub(super) fn sum_of(terms: impl Iterator<Item = (f64, f64)>) -> f64 {
    terms.map(|(s, x)| s * x).sum()
}

/// 1 when `a` is above `b`, otherwise 0.
#[inline]
pub(super) fn compare(a: f64, b: f64) -> f64 {
    if a > b {
        1.0
    } else {
        0.0
    }
}

/// Value of a triangular carrier between `min` and `max`, of frequency `f`
/// and `phase` (periods), at time `t`.
#[inline]
pub(super) fn carrier(min: f64, max: f64, f: f64, phase: f64, t: f64) -> f64 {
    min + (max - min) * triangle(f * t + phase)
}

#[derive(Clone)]
pub(super) struct Constant(f64);

impl Constant {
    pub fn new(c: &model::Constant) -> Self {
        Constant(c.value)
    }
}

impl Block for Constant {
    fn evaluate(&mut self, _ctx: &Context, _signals: &[f64], out: &mut [f64]) {
        out[0] = self.0;
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct Gain {
    input: usize,
    gain: f64,
}

impl Gain {
    pub fn new(g: &model::Gain, b: &Build) -> Self {
        Gain {
            input: b.signal(&g.input),
            gain: g.gain,
        }
    }
}

impl Block for Gain {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        out[0] = gain(self.gain, signals[self.input]);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = gain(self.gain, signals[self.input]);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// Sum of sign * input.
#[derive(Clone)]
pub(super) enum Sum {
    Inline { terms: [(usize, f64); 4], len: u8 },
    Many(Vec<(usize, f64)>),
}

impl Sum {
    pub fn new(s: &model::Sum, b: &Build) -> Self {
        if s.inputs.len() <= 4 {
            let mut terms = [(0, 0.0); 4];
            for (slot, (n, sign)) in terms.iter_mut().zip(s.inputs.iter().zip(&s.signs)) {
                *slot = (b.signal(n), *sign);
            }
            Sum::Inline {
                terms,
                len: s.inputs.len() as u8,
            }
        } else {
            Sum::Many(
                s.inputs
                    .iter()
                    .zip(&s.signs)
                    .map(|(n, sign)| (b.signal(n), *sign))
                    .collect(),
            )
        }
    }

    #[inline]
    fn terms(&self) -> &[(usize, f64)] {
        match self {
            Sum::Inline { terms, len } => &terms[..*len as usize],
            Sum::Many(v) => v,
        }
    }
}

impl Block for Sum {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        out[0] = sum_of(self.terms().iter().map(|&(k, s)| (s, signals[k])));
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = sum_of(self.terms().iter().map(|&(k, s)| (s, signals[k])));
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// Value of a symmetric triangular carrier between 0 and 1 at `cycles`
/// periods after its minimum.
pub(crate) fn triangle(cycles: f64) -> f64 {
    let f = cycles - cycles.floor();
    if f < 0.5 {
        2.0 * f
    } else {
        2.0 - 2.0 * f
    }
}

#[derive(Clone)]
pub(super) struct Triangle {
    frequency_hz: f64,
    minimum: f64,
    maximum: f64,
    /// Phase advance as a fraction of a period.
    phase: f64,
}

impl Triangle {
    pub fn new(w: &model::TriangleWave) -> Self {
        Triangle {
            frequency_hz: w.frequency_hz,
            minimum: w.minimum,
            maximum: w.maximum,
            phase: w.phase_deg / 360.0,
        }
    }
}

impl Block for Triangle {
    fn evaluate(&mut self, ctx: &Context, _signals: &[f64], out: &mut [f64]) {
        out[0] = carrier(
            self.minimum,
            self.maximum,
            self.frequency_hz,
            self.phase,
            ctx.t,
        );
    }
    fn preview(&self, t: f64, _signals: &[f64], out: &mut [f64]) {
        out[0] = carrier(self.minimum, self.maximum, self.frequency_hz, self.phase, t);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn has_vertices(&self) -> bool {
        self.frequency_hz > 0.0 && self.maximum != self.minimum
    }
    fn vertices(&self, ta: f64, tb: f64, out: &mut Vec<f64>) {
        // The minimum and the maximum at every half period: f t + phase =
        // k / 2.
        let f = self.frequency_hz;
        let first = (2.0 * (f * ta + self.phase)).floor() as i64;
        let last = (2.0 * (f * tb + self.phase)).ceil() as i64;
        for k in first..=last {
            let t = (0.5 * k as f64 - self.phase) / f;
            if t > ta && t < tb {
                out.push(t);
            }
        }
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The triangular carriers in the difference of the inputs of a comparator,
/// with their tips cut off by what they cover in half of `NO_WIDTH`. A
/// reference that is limited to the very end of its carrier would meet the tip
/// of a sharp one, for no time at all, and rounding would decide whether it
/// does. A pulse of `NO_WIDTH` or longer keeps its two edges as they are while
/// the reference does not move, because the cut lies between them (ADR 0041).
/// The signal of the carrier itself is not cut.
#[derive(Debug)]
pub(crate) struct Tips {
    /// The most that the cuts change the difference by.
    near: f64,
    each: Vec<Tip>,
}

#[derive(Debug)]
struct Tip {
    frequency_hz: f64,
    phase: f64,
    /// `maximum - minimum`, times the factor of the carrier in the difference.
    height: f64,
    /// The cut, as a fraction of `maximum - minimum`.
    cut: f64,
}

impl Tips {
    /// 1 when `a` is above `b` at time `t`, otherwise 0, with the cut carriers.
    #[inline]
    pub fn compare(&self, a: f64, b: f64, t: f64) -> f64 {
        let difference = a - b;
        if difference.abs() <= self.near {
            let change = self.each.iter().map(|c| {
                let sharp = triangle(c.frequency_hz * t + c.phase);
                c.height * (sharp.max(c.cut).min(1.0 - c.cut) - sharp)
            });
            let change: f64 = change.sum();
            if change != 0.0 {
                return compare(difference + change, 0.0);
            }
        }
        compare(a, b)
    }

    /// The tips for every comparator of `controls` (`None` for the other
    /// blocks) whose inputs hold a `triangle_wave`, as it is or through `gain`
    /// and `sum` blocks, for the time step `h`. `plan` gives the order of
    /// evaluation, `signal` the index of a signal among `count`.
    pub fn of(
        controls: &[model::Control],
        plan: &[model::EvaluationGroup],
        signal: impl Fn(&str) -> usize,
        count: usize,
        h: f64,
    ) -> Vec<Option<Arc<Tips>>> {
        let mut tips = vec![None; controls.len()];
        // The carriers in every signal, each with its factor.
        let mut within: Vec<Vec<(usize, f64)>> = vec![Vec::new(); count];
        let add = |from: &[(usize, f64)], k: f64, to: &mut Vec<(usize, f64)>| {
            for &(carrier, factor) in from {
                match to.iter_mut().find(|c| c.0 == carrier) {
                    Some(c) => c.1 += k * factor,
                    None => to.push((carrier, k * factor)),
                }
            }
        };
        // The blocks of a loop too: it is cut only where an output does not
        // depend on the input at the same instant (`evaluation_plan`), never at
        // a `gain`, a `sum` or a `comparator`, so what these read comes before
        // them in the order.
        for &i in plan.iter().flat_map(|g| &g.blocks) {
            let mut sum = Vec::new();
            match &controls[i] {
                model::Control::TriangleWave(_) => sum.push((i, 1.0)),
                model::Control::Gain(g) => add(&within[signal(&g.input)], g.gain, &mut sum),
                model::Control::Sum(s) => {
                    for (name, sign) in s.inputs.iter().zip(&s.signs) {
                        add(&within[signal(name)], *sign, &mut sum);
                    }
                }
                model::Control::Comparator(c) => {
                    for (name, sign) in c.inputs.iter().zip([1.0, -1.0]) {
                        add(&within[signal(name)], sign, &mut sum);
                    }
                    let each = sum.iter().filter_map(|&(k, factor)| match &controls[k] {
                        model::Control::TriangleWave(w) => Some(Tip {
                            frequency_hz: w.frequency_hz,
                            phase: w.phase_deg / 360.0,
                            height: factor * (w.maximum - w.minimum),
                            cut: (NO_WIDTH * w.frequency_hz * h).min(0.25),
                        }),
                        _ => None,
                    });
                    let each: Vec<Tip> = each.filter(|c| c.height != 0.0).collect();
                    if !each.is_empty() {
                        let near = each.iter().map(|c| c.height.abs() * c.cut).sum();
                        tips[i] = Some(Arc::new(Tips { near, each }));
                    }
                    continue;
                }
                _ => continue,
            }
            within[signal(controls[i].name())] = sum;
        }
        tips
    }
}

/// 1 when the first input is above the second, otherwise 0.
#[derive(Clone)]
pub(super) struct Comparator(usize, usize, Option<Arc<Tips>>);

impl Comparator {
    pub fn new(c: &model::Comparator, b: &Build) -> Self {
        let tips = b.tips.cloned();
        Comparator(b.signal(&c.inputs[0]), b.signal(&c.inputs[1]), tips)
    }

    #[inline]
    fn output(&self, t: f64, signals: &[f64]) -> f64 {
        let (x, y) = (signals[self.0], signals[self.1]);
        match &self.2 {
            Some(tips) => tips.compare(x, y, t),
            None => compare(x, y),
        }
    }
}

impl Block for Comparator {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        out[0] = self.output(ctx.t, signals);
    }
    fn preview(&self, t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = self.output(t, signals);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

pub(super) struct Pi {
    input: usize,
    kp: f64,
    ki: f64,
    min: Option<Bound>,
    max: Option<Bound>,
    anti_windup: model::PiAntiWindup,
    integral: f64,
    /// Signal whose value at t = 0 is the integral at t = 0.
    initial: Option<usize>,
    /// Input and time of the last grid point.
    previous: Option<(f64, f64)>,
    /// The integral at the grid point being evaluated.
    pending: f64,
}

impl Pi {
    pub fn new(p: &model::Pi, b: &Build) -> Self {
        let (integral, initial) = match &p.initial_integral {
            model::StartValue::Value(v) => (*v, None),
            model::StartValue::Signal(s) => (0.0, Some(b.signal(s))),
        };
        Pi {
            input: b.signal(&p.input),
            kp: p.proportional_gain,
            ki: p.integral_gain_per_s,
            min: Bound::from_limit(p.output_min.as_ref(), b),
            max: Bound::from_limit(p.output_max.as_ref(), b),
            anti_windup: p.anti_windup,
            integral,
            initial,
            previous: None,
            pending: integral,
        }
    }
}

impl Block for Pi {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let e = signals[self.input];
        let min = self.min.as_ref().map(|b| b.get(signals));
        let max = self.max.as_ref().map(|b| b.get(signals));
        let mut integral = if ctx.start {
            let init = self.initial.map_or(self.integral, |s| signals[s]);
            apply_limits(init, min, max)
        } else {
            self.integral
        };
        if let Some((e_prev, t_prev)) = self.previous {
            // Trapezoidal rule. Either conditional integration (hold the
            // integral while the output is beyond a limit and the step would
            // drive it further out) or IEEE 421.5 non-windup state limiting.
            let delta = self.ki * 0.5 * (e + e_prev) * (ctx.t - t_prev);
            match self.anti_windup {
                model::PiAntiWindup::Conditional => {
                    let unclamped = self.kp * e + self.integral + delta;
                    let held = (max.is_some_and(|m| unclamped > m) && delta > 0.0)
                        || (min.is_some_and(|m| unclamped < m) && delta < 0.0);
                    if !held {
                        integral += delta;
                    }
                }
                model::PiAntiWindup::State => {
                    integral = apply_limits(self.integral + delta, min, max);
                }
            }
        }
        self.pending = integral;
        out[0] = apply_limits(self.kp * e + integral, min, max);
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, ctx: &Context, signals: &[f64]) {
        self.integral = self.pending;
        self.previous = Some((signals[self.input], ctx.t));
    }
}

/// A circuit quantity: the index into the measured values handed to
/// `evaluate`.
pub(super) struct Measurement(usize);

impl Measurement {
    pub fn new(slot: usize) -> Self {
        Measurement(slot)
    }
}

impl Block for Measurement {
    fn evaluate(&mut self, ctx: &Context, _signals: &[f64], out: &mut [f64]) {
        out[0] = ctx.measured[self.0];
    }
}

/// Three phase quantities: the index of the first among the measured values.
pub(super) struct ThreePhaseMeasurement(usize);

impl ThreePhaseMeasurement {
    pub fn new(slot: usize) -> Self {
        ThreePhaseMeasurement(slot)
    }
}

impl Block for ThreePhaseMeasurement {
    fn evaluate(&mut self, ctx: &Context, _signals: &[f64], out: &mut [f64]) {
        out.copy_from_slice(&ctx.measured[self.0..self.0 + 3]);
    }
}
