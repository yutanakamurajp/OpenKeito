//! The blocks that are not linear: limiter, rate limiter, dead band,
//! product, quotient, function, expression, selector and the value at t = 0.

use openkeito_model as model;

use super::{apply_limits, Block, Bound, Build, Context};

/// `input` limited to `[min, max]` (see `apply_limits`). The formulas of the
/// blocks here that `ir.rs` compiles are functions of their own, which the
/// blocks and the program both call.
#[inline]
pub(super) fn limit(
    signals: &[f64],
    input: usize,
    min: &Option<Bound>,
    max: &Option<Bound>,
) -> f64 {
    let min = min.as_ref().map(|b| b.get(signals));
    let max = max.as_ref().map(|b| b.get(signals));
    apply_limits(signals[input], min, max)
}

/// The output of a dead band of `[lower, upper]` for the input `u`.
#[inline]
pub(super) fn dead_band(u: f64, lower: f64, upper: f64) -> f64 {
    if u > upper {
        u - upper
    } else if u < lower {
        u - lower
    } else {
        0.0
    }
}

/// Product of the inputs.
#[inline]
pub(super) fn product_of(inputs: impl Iterator<Item = f64>) -> f64 {
    inputs.product()
}

/// `numerator / denominator`, the magnitude of the denominator at least
/// `guard` when there is one.
#[inline]
pub(super) fn quotient(numerator: f64, denominator: f64, guard: Option<f64>) -> f64 {
    let mut den = denominator;
    if let Some(m) = guard {
        if den.abs() < m {
            den = if den < 0.0 { -m } else { m };
        }
    }
    // Without a guard, a denominator of 0 gives a value that is not
    // finite, which stops the run with the signal named.
    numerator / den
}

/// The value of an initial-value block: the input at the first grid point
/// (`start`), which `held` keeps afterwards.
#[inline]
pub(super) fn initial_value(start: bool, held: &mut f64, input: f64) -> f64 {
    if start {
        *held = input;
    }
    *held
}

#[derive(Clone)]
pub(super) struct Limiter {
    input: usize,
    min: Option<Bound>,
    max: Option<Bound>,
}

impl Limiter {
    pub fn new(l: &model::Limiter, b: &Build) -> Self {
        Limiter {
            input: b.signal(&l.input),
            min: Bound::from_limit(l.minimum.as_ref(), b),
            max: Bound::from_limit(l.maximum.as_ref(), b),
        }
    }
}

impl Limiter {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        out[0] = limit(signals, self.input, &self.min, &self.max);
    }
}

impl Block for Limiter {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The output moves towards the input by at most `rise` up and `fall` down
/// per time step.
pub(super) struct RateLimiter {
    input: usize,
    rise: f64,
    fall: f64,
    initial: Option<f64>,
    y: f64,
    next: f64,
}

impl RateLimiter {
    pub fn new(l: &model::RateLimiter, b: &Build) -> Self {
        RateLimiter {
            input: b.signal(&l.input),
            rise: l.rising_rate_per_s * b.h,
            fall: l.falling_rate_per_s * b.h,
            initial: l.initial_output,
            y: 0.0,
            next: 0.0,
        }
    }
}

impl Block for RateLimiter {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let u = signals[self.input];
        self.next = if ctx.start {
            self.initial.unwrap_or(u)
        } else {
            self.y + (u - self.y).clamp(-self.fall, self.rise)
        };
        out[0] = self.next;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        self.y = self.next;
    }
}

#[derive(Clone)]
pub(super) struct DeadBand {
    input: usize,
    lower: f64,
    upper: f64,
}

impl DeadBand {
    pub fn new(d: &model::DeadBand, b: &Build) -> Self {
        DeadBand {
            input: b.signal(&d.input),
            lower: d.lower,
            upper: d.upper,
        }
    }
}

impl DeadBand {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        out[0] = dead_band(signals[self.input], self.lower, self.upper);
    }
}

impl Block for DeadBand {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) enum Product {
    Inline { inputs: [usize; 4], len: u8 },
    Many(Vec<usize>),
}

impl Product {
    pub fn new(p: &model::Product, b: &Build) -> Self {
        if p.inputs.len() <= 4 {
            let mut inputs = [0; 4];
            for (slot, n) in inputs.iter_mut().zip(&p.inputs) {
                *slot = b.signal(n);
            }
            Product::Inline {
                inputs,
                len: p.inputs.len() as u8,
            }
        } else {
            Product::Many(b.signals(&p.inputs))
        }
    }

    #[inline]
    fn inputs(&self) -> &[usize] {
        match self {
            Product::Inline { inputs, len } => &inputs[..*len as usize],
            Product::Many(v) => v,
        }
    }

    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        out[0] = product_of(self.inputs().iter().map(|&k| signals[k]));
    }
}

impl Block for Product {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct Quotient {
    numerator: usize,
    denominator: usize,
    /// Smallest magnitude of the denominator.
    guard: Option<f64>,
}

impl Quotient {
    pub fn new(q: &model::Quotient, b: &Build) -> Self {
        Quotient {
            numerator: b.signal(&q.inputs[0]),
            denominator: b.signal(&q.inputs[1]),
            guard: q.minimum_denominator,
        }
    }
}

impl Quotient {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        out[0] = quotient(
            signals[self.numerator],
            signals[self.denominator],
            self.guard,
        );
    }
}

impl Block for Quotient {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct Function {
    kind: model::FunctionKind,
    inputs: Vec<usize>,
}

impl Function {
    pub fn new(f: &model::Function, b: &Build) -> Self {
        Function {
            kind: f.function,
            inputs: b.signals(&f.inputs),
        }
    }
}

impl Function {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        use model::FunctionKind as F;
        let x = signals[self.inputs[0]];
        let second = || signals[self.inputs[1]];
        let rest = || self.inputs[1..].iter().map(|&k| signals[k]);
        out[0] = match self.kind {
            F::Sin => x.sin(),
            F::Cos => x.cos(),
            F::Tan => x.tan(),
            F::Atan => x.atan(),
            F::Atan2 => x.atan2(second()),
            F::Abs => x.abs(),
            F::Sqrt => x.sqrt(),
            F::Exp => x.exp(),
            F::Ln => x.ln(),
            F::Sign => {
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    // Also NaN stays NaN.
                    x
                }
            }
            // A NaN among the inputs must stay one: f64::min would drop it.
            F::Min => rest().fold(x, |a, v| if v < a || v.is_nan() { v } else { a }),
            F::Max => rest().fold(x, |a, v| if v > a || v.is_nan() { v } else { a }),
            F::Hypot => x.hypot(second()),
        };
    }
}

impl Block for Function {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct Selector {
    condition: usize,
    when_true: usize,
    when_false: usize,
}

impl Selector {
    pub fn new(s: &model::Selector, b: &Build) -> Self {
        Selector {
            condition: b.signal(&s.condition),
            when_true: b.signal(&s.inputs[0]),
            when_false: b.signal(&s.inputs[1]),
        }
    }
}

impl Selector {
    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        out[0] = if signals[self.condition] >= 0.5 {
            signals[self.when_true]
        } else {
            signals[self.when_false]
        };
    }
}

impl Block for Selector {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

#[derive(Clone)]
pub(super) struct PiecewiseLinear {
    input: usize,
    x: Vec<f64>,
    y: Vec<f64>,
}

impl PiecewiseLinear {
    pub fn new(p: &model::PiecewiseLinear, b: &Build) -> Self {
        PiecewiseLinear {
            input: b.signal(&p.input),
            x: p.x.clone(),
            y: p.y.clone(),
        }
    }

    /// The outputs for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        let u = signals[self.input];
        out[0] = if !u.is_finite() {
            f64::NAN
        } else if self.x.len() == 1 || u <= self.x[0] {
            self.y[0]
        } else if u >= self.x[self.x.len() - 1] {
            self.y[self.x.len() - 1]
        } else {
            let k = self.x.partition_point(|&xk| xk <= u) - 1;
            let frac = (u - self.x[k]) / (self.x[k + 1] - self.x[k]);
            self.y[k] + frac * (self.y[k + 1] - self.y[k])
        };
    }
}

impl Block for PiecewiseLinear {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The segment of a strictly ascending grid that holds `u` and the fraction
/// along it, as `PiecewiseLinear` takes them; `None` at or beyond an end
/// (the index of that end).
#[inline]
fn segment(grid: &[f64], u: f64) -> Result<(usize, f64), usize> {
    if grid.len() == 1 || u <= grid[0] {
        Err(0)
    } else if u >= grid[grid.len() - 1] {
        Err(grid.len() - 1)
    } else {
        let k = grid.partition_point(|&g| g <= u) - 1;
        Ok((k, (u - grid[k]) / (grid[k + 1] - grid[k])))
    }
}

/// Two-dimensional lookup table: bilinear between the grid points, the edge
/// of the grid outside it. Along x as `PiecewiseLinear` along its input, so
/// that a table with one y gives the same numbers.
#[derive(Clone)]
pub(super) struct Table2d {
    input_x: usize,
    input_y: usize,
    x: Vec<f64>,
    y: Vec<f64>,
    z: Vec<Vec<f64>>,
}

impl Table2d {
    pub fn new(t: &model::Table2d, b: &Build) -> Self {
        Table2d {
            input_x: b.signal(&t.input_x),
            input_y: b.signal(&t.input_y),
            x: t.x.clone(),
            y: t.y.clone(),
            z: t.z.clone(),
        }
    }

    /// Row `j` at `u` along x.
    #[inline]
    fn row(&self, j: usize, at: Result<(usize, f64), usize>) -> f64 {
        let r = &self.z[j];
        match at {
            Err(k) => r[k],
            Ok((k, frac)) => r[k] + frac * (r[k + 1] - r[k]),
        }
    }

    fn write(&self, signals: &[f64], out: &mut [f64]) {
        let (u, v) = (signals[self.input_x], signals[self.input_y]);
        out[0] = if !u.is_finite() || !v.is_finite() {
            f64::NAN
        } else {
            let along_x = segment(&self.x, u);
            match segment(&self.y, v) {
                Err(j) => self.row(j, along_x),
                Ok((j, frac)) => {
                    let (a, b) = (self.row(j, along_x), self.row(j + 1, along_x));
                    a + frac * (b - a)
                }
            }
        };
    }
}

impl Block for Table2d {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}

/// The value the input had at t = 0.
pub(super) struct InitialValue {
    input: usize,
    value: f64,
}

impl InitialValue {
    pub fn new(i: &model::InitialValue, b: &Build) -> Self {
        InitialValue {
            input: b.signal(&i.input),
            value: 0.0,
        }
    }
}

impl Block for InitialValue {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        out[0] = initial_value(ctx.start, &mut self.value, signals[self.input]);
    }
}

/// Compiled scalar mathematical expression of input signals.
#[derive(Clone)]
pub(super) struct Expression {
    compiled: model::CompiledExpression,
    inputs: Vec<usize>,
}

impl Expression {
    pub fn new(b: &Build) -> Self {
        let compiled = (b.expression)(b.block);
        let inputs = compiled
            .resolved_signals()
            .iter()
            .map(|s| b.signal(s))
            .collect();
        Expression { compiled, inputs }
    }

    /// Evaluates the compiled expression for the inputs in `signals`.
    fn write(&self, signals: &[f64], out: &mut [f64]) {
        let mut buf = [0.0_f64; 32];
        let mut heap = Vec::new();
        let args: &mut [f64] = if self.inputs.len() <= buf.len() {
            for (slot, &idx) in buf.iter_mut().zip(&self.inputs) {
                *slot = signals[idx];
            }
            &mut buf[..self.inputs.len()]
        } else {
            heap.extend(self.inputs.iter().map(|&idx| signals[idx]));
            &mut heap
        };
        out[0] = self.compiled.eval(args);
    }
}

impl Block for Expression {
    fn evaluate(&mut self, _ctx: &Context, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        self.write(signals, out);
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        Some(Box::new(self.clone()))
    }
}
