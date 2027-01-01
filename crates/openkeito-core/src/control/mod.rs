//! Control blocks.
//!
//! The blocks are evaluated once per grid point, after the circuit has been
//! solved up to that point, in the order of their inputs. Measurements read
//! the circuit solution at that grid point; the outputs act on the circuit
//! over the next time step. The controls therefore reach the circuit one
//! time step later, and no equation couples them within a step.
//!
//! A block with a state integrates it with the trapezoidal rule from the
//! last grid point to the present one, which needs its input at both. In a
//! loop of blocks (allowed when it passes through such a state) the present
//! input depends on the present output: the blocks of the loop are evaluated
//! again and again, each with the latest outputs of the others, until no
//! output changes. The first pass uses the inputs of the last grid point for
//! what is not known yet, which makes it a forward-Euler prediction; the
//! passes that follow converge to the solution of the trapezoidal rule for
//! the whole loop (second order). They converge when the gain around the
//! loop within one step, about time_step_s / 2 times the loop gain in 1/s,
//! is below 1. `evaluate` therefore must not change the state of a block;
//! `commit` does, once the grid point is settled.
//!
//! A block type implements [`Block`] in a module here. To add one, write
//! the block and add one line to the list of `build`.
//!
//! The evaluation does not walk the blocks as trait objects only: the plain
//! stateless ones are compiled to a program of `ir.rs`, which calls the same
//! functions of the blocks and gives the same bits (see there).

mod blocks;
mod dll;
mod dynamic;
mod ir;
pub(crate) use ir::{ControlsPartitionPlan, PartControlError, PartControls, PartPreview};
#[cfg(test)]
mod ir_tests;
mod logic;
mod nonlinear;
mod positive_sequence;
mod time;
mod transforms;
mod vector;

use openkeito_model as model;

#[cfg(test)]
use blocks::triangle;

use std::sync::atomic::{AtomicU64, Ordering};

/// Largest number of passes over the blocks of a loop at one grid point.
pub const MAX_LOOP_ITERATIONS: u64 = 100;

/// A loop is settled when no output changed by more than this fraction of
/// the largest output of the loop.
const LOOP_TOLERANCE: f64 = 1e-12;

/// A pulse shorter than this fraction of a time step has no width: rounding
/// makes it, or a reference that only touches its carrier (ADR 0041). It is far
/// above the rounding of a signal or of a time, and below the shortest part of
/// a step.
pub(crate) const NO_WIDTH: f64 = 1e-7;

/// What a block is evaluated with.
pub(crate) struct Context<'a> {
    /// Time of the grid point.
    pub t: f64,
    /// The time step; the last grid point was at `t - h`.
    pub h: f64,
    /// True at the first grid point (t = 0): a block with a state gives its
    /// initial state.
    pub start: bool,
    /// The circuit quantities read at `t`.
    pub measured: &'a [f64],
}

/// One control block.
pub(crate) trait Block: Sync {
    /// Writes the outputs of the block at `ctx.t` to `out`. `signals` holds
    /// the value of every signal: those the block reads directly are already
    /// at `ctx.t`; in a loop, others may still be those of the last pass or
    /// of the last grid point. A block with a state computes its new state
    /// from the state at the last grid point and keeps it aside: the call is
    /// repeated at the same grid point while a loop settles.
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]);

    /// True for a block that keeps something from one grid point to the
    /// next; only these are told by `commit`.
    fn has_state(&self) -> bool {
        false
    }

    /// The grid point is settled: the state of the last `evaluate` becomes
    /// the state of the block, and the inputs in `signals` its last inputs.
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {}

    /// The outputs the block would have at a time `t` within the next time
    /// step, when every measured quantity and every state of a block stays
    /// as at the last grid point. `signals` holds these values of the
    /// inputs; `out` holds the outputs at the last grid point and is
    /// overwritten. The default leaves them, which is right for a block
    /// whose output depends on measurements or states only. A block that is
    /// a known function of time (a carrier, a step) or of its inputs alone
    /// (a comparator, a limiter) computes it, so that the solver can find
    /// the instant within a step at which a gate signal changes
    /// (`simulation.switching` = "interpolated"). The block is not changed.
    fn preview(&self, _t: f64, _signals: &[f64], _out: &mut [f64]) {}

    /// True for a block whose `preview` is not the default: the preview of
    /// the other blocks leaves their outputs, and the compiled preview does
    /// not call them. A block that implements `preview` must say so here.
    fn has_preview(&self) -> bool {
        false
    }

    /// An instant `t` within a step at which the solver has switched
    /// elements on the signals previewed there (`signals`). A block that
    /// latches what its inputs were (a flip-flop, a hysteresis) takes them
    /// into its state, so that the rest of the step and the next grid point
    /// go on from it: a pulse that set a latch within a step keeps the
    /// switch that it closed. The previews themselves change nothing.
    fn accept(&mut self, _t: f64, _signals: &[f64]) {}

    /// True for a block whose `accept` changes its state.
    fn accepts(&self) -> bool {
        false
    }

    /// True for a block whose `accept` matters only with switching instants
    /// within steps (a timer that counts from them), not at grid points.
    fn accepts_only_at_instants(&self) -> bool {
        false
    }

    /// True for a timer that counts from instants (`accepts` and
    /// `accepts_only_at_instants`) whose input in the previewed `signals`
    /// differs from its state: its input changed within the step at an
    /// instant that it has not taken in.
    fn instant_pending(&self, _signals: &[f64]) -> bool {
        false
    }

    /// For a timer that counts from instants: its input changed at `t`
    /// within a step, where no element switched; it takes the previewed
    /// `signals` in as `accept` does, and keeps what it was before so that
    /// `rewind` can go back.
    fn take_instant(&mut self, _t: f64, _signals: &[f64]) {}

    /// The solver discarded the part of the step after `t` (a zero crossing
    /// came first): the instants later than `t` that `take_instant` took in
    /// are given back.
    fn rewind(&mut self, _t: f64) {}

    /// True for a block whose output is a function of time that turns
    /// within a step (a carrier), or that changes at a time it knows in
    /// advance (a timer whose delay runs out); only these are asked for
    /// `vertices`.
    fn has_vertices(&self) -> bool {
        false
    }

    /// Adds to `out` the times strictly between `ta` and `tb` at which the
    /// output turns from rising to falling or back, or at which a delay
    /// runs out. A pulse that a carrier makes and ends within one step is
    /// widest there, and a pulse that a timer starts may end with its input
    /// at the end of the step, so the solver previews these times as well
    /// as the end of the step.
    fn vertices(&self, _ta: f64, _tb: f64, _out: &mut Vec<f64>) {}

    /// For a block that calls outside code (a DLL): the function that
    /// failed in the last `evaluate` and its message. Asked once after every
    /// evaluation of the blocks; the run then stops.
    fn failure(&mut self) -> Option<(&'static str, String)> {
        None
    }

    /// For a block that calls a DLL: ends the use of the DLL and reports
    /// on it. Called once at the end of a run.
    fn finish(&mut self) -> Option<crate::dll::DllReport> {
        None
    }

    /// Returns a fresh clone of this block when it is stateless (or a pure
    /// function of time) and can safely be replicated into independent
    /// per-part control subgraphs (`PartControls`). Blocks with circuit-
    /// dependent state return `None`.
    fn clone_stateless(&self) -> Option<Box<dyn Block + Send>> {
        None
    }
}

/// Ownership wrapper for a control block inside `Controls`: built-in blocks
/// are `Send + Sync` and can be moved into per-part `PartControls` on worker
/// threads without `unsafe`; external DLL blocks stay on the main thread.
pub(super) enum StoredBlock {
    BuiltIn(Box<dyn Block + Send>),
    External(Box<dyn Block>),
}

impl StoredBlock {
    #[inline]
    pub(super) fn as_ref(&self) -> &dyn Block {
        match self {
            StoredBlock::BuiltIn(b) => &**b,
            StoredBlock::External(b) => &**b,
        }
    }

    #[inline]
    pub(super) fn as_mut(&mut self) -> &mut dyn Block {
        match self {
            StoredBlock::BuiltIn(b) => &mut **b,
            StoredBlock::External(b) => &mut **b,
        }
    }

    #[inline]
    pub(super) fn into_built_in(self) -> Box<dyn Block + Send> {
        match self {
            StoredBlock::BuiltIn(b) => b,
            StoredBlock::External(_) => unreachable!("DLL blocks are not partitioned into parts"),
        }
    }
}

/// Largest number of outputs of a block, except a dll block (whose outputs
/// hold within a step).
const MAX_OUTPUTS: usize = 5;

/// What the blocks are built from.
pub(crate) struct Build<'a> {
    /// Index of a signal by its name.
    pub index: &'a dyn Fn(&str) -> usize,
    /// Index of the first value of this block among the measured quantities
    /// (for a block that measures).
    pub slot: usize,
    /// The time step.
    pub h: f64,
    /// The index of the block among the controls.
    pub block: usize,
    /// The compiled expression of an `expression` block, by the index of
    /// the block (`ValidatedModel::compiled_expression`).
    pub expression: &'a dyn Fn(usize) -> model::CompiledExpression,
    /// The tips of the carriers that the block compares, when it is a
    /// comparator with carriers.
    pub tips: Option<&'a std::sync::Arc<blocks::Tips>>,
}

impl Build<'_> {
    pub fn signal(&self, name: &str) -> usize {
        (self.index)(name)
    }

    pub fn signals(&self, names: &[String]) -> Vec<usize> {
        names.iter().map(|n| self.signal(n)).collect()
    }

    pub fn three(&self, names: &[String; 3]) -> [usize; 3] {
        [
            self.signal(&names[0]),
            self.signal(&names[1]),
            self.signal(&names[2]),
        ]
    }
}

/// A limit of a control block: a constant number or a signal index.
#[derive(Clone, Copy)]
pub(super) enum Bound {
    Value(f64),
    Signal(usize),
}

impl Bound {
    pub fn from_limit(limit: Option<&model::LimitValue>, b: &Build) -> Option<Self> {
        limit.map(|l| match l {
            model::LimitValue::Value(v) => Bound::Value(*v),
            model::LimitValue::Signal(s) => Bound::Signal(b.signal(s)),
        })
    }

    #[inline]
    pub fn get(&self, signals: &[f64]) -> f64 {
        match *self {
            Bound::Value(v) => v,
            Bound::Signal(i) => signals[i],
        }
    }
}

/// Clamps `y` into `[min, max]`, returning `f64::NAN` if `y` or any present
/// bound is non-finite so `Controls::evaluate` stops with `ControlError::NotFinite`.
/// When signal limits transiently invert (`min > max`), `min` overrides `max`.
#[inline]
pub(super) fn apply_limits(mut y: f64, min: Option<f64>, max: Option<f64>) -> f64 {
    if !y.is_finite() || min.is_some_and(|m| !m.is_finite()) || max.is_some_and(|m| !m.is_finite())
    {
        return f64::NAN;
    }
    if let Some(m) = max {
        y = y.min(m);
    }
    if let Some(m) = min {
        y = y.max(m);
    }
    y
}

/// Builds the block of a validated control.
fn build(c: &model::Control, b: &Build) -> Box<dyn Block + Send> {
    // One line per block type.
    match c {
        model::Control::Constant(c) => Box::new(blocks::Constant::new(c)),
        model::Control::Gain(c) => Box::new(blocks::Gain::new(c, b)),
        model::Control::Sum(c) => Box::new(blocks::Sum::new(c, b)),
        model::Control::TriangleWave(c) => Box::new(blocks::Triangle::new(c)),
        model::Control::Comparator(c) => Box::new(blocks::Comparator::new(c, b)),
        model::Control::Pi(c) => Box::new(blocks::Pi::new(c, b)),
        model::Control::Measurement(_) => Box::new(blocks::Measurement::new(b.slot)),
        model::Control::TransferFunction(c) => Box::new(dynamic::TransferFunction::new(c, b)),
        model::Control::Integrator(c) => Box::new(dynamic::Integrator::new(c, b)),
        model::Control::Lag(c) => Box::new(dynamic::Lag::new(c, b)),
        model::Control::LeadLag(c) => Box::new(dynamic::LeadLag::new(c, b)),
        model::Control::Delay(c) => Box::new(dynamic::Delay::new(c, b)),
        model::Control::Limiter(c) => Box::new(nonlinear::Limiter::new(c, b)),
        model::Control::RateLimiter(c) => Box::new(nonlinear::RateLimiter::new(c, b)),
        model::Control::DeadBand(c) => Box::new(nonlinear::DeadBand::new(c, b)),
        model::Control::Product(c) => Box::new(nonlinear::Product::new(c, b)),
        model::Control::Quotient(c) => Box::new(nonlinear::Quotient::new(c, b)),
        model::Control::Function(c) => Box::new(nonlinear::Function::new(c, b)),
        model::Control::Expression(_) => Box::new(nonlinear::Expression::new(b)),
        model::Control::Selector(c) => Box::new(nonlinear::Selector::new(c, b)),
        model::Control::PiecewiseLinear(c) => Box::new(nonlinear::PiecewiseLinear::new(c, b)),
        model::Control::Table2d(c) => Box::new(nonlinear::Table2d::new(c, b)),
        model::Control::InitialValue(c) => Box::new(nonlinear::InitialValue::new(c, b)),
        model::Control::Step(c) => Box::new(time::Step::new(c)),
        model::Control::Ramp(c) => Box::new(time::Ramp::new(c)),
        model::Control::SineWave(c) => Box::new(time::SineWave::new(c)),
        model::Control::TimeSeries(c) => Box::new(time::TimeSeries::new(c)),
        model::Control::AbcToDq0(c) => Box::new(transforms::AbcToDq0::new(c, b)),
        model::Control::Dq0ToAbc(c) => Box::new(transforms::Dq0ToAbc::new(c, b)),
        model::Control::Pll(c) => Box::new(transforms::Pll::new(c, b)),
        model::Control::FrequencyMeter(c) => Box::new(transforms::FrequencyMeter::new(c, b)),
        model::Control::PositiveSequence(c) => {
            Box::new(positive_sequence::PositiveSequence::new(c, b))
        }
        model::Control::ThreePhaseMeasurement(_) => {
            Box::new(blocks::ThreePhaseMeasurement::new(b.slot))
        }
        model::Control::DqLimiter(c) => Box::new(vector::DqLimiter::new(c, b)),
        model::Control::PiDq(c) => Box::new(vector::PiDq::new(c, b)),
        model::Control::Timer(c) => Box::new(logic::Timer::new(c, b)),
        model::Control::FlipFlop(c) => Box::new(logic::FlipFlop::new(c, b)),
        model::Control::Hysteresis(c) => Box::new(logic::Hysteresis::new(c, b)),
        model::Control::SampleHold(c) => Box::new(logic::SampleHold::new(c, b)),
        model::Control::Sampler(c) => Box::new(logic::Sampler::new(c, b)),
        model::Control::Derivative(c) => Box::new(logic::Derivative::new(c, b)),
        // Every dll block of a `PreparedModel` has its opened DLL, with which
        // `Controls::assemble` builds it.
        model::Control::Dll(_) => unreachable!("built with its DLL by Controls::assemble"),
    }
}

/// Why the controls could not be evaluated at a grid point.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ControlError {
    /// The outputs of the blocks of a loop still changed after
    /// `MAX_LOOP_ITERATIONS` passes.
    LoopNotConverged { blocks: Vec<String> },
    /// A signal is NaN or infinite.
    NotFinite {
        signal: String,
        block_type: &'static str,
    },
    /// A DLL returned an error.
    Dll {
        block: String,
        function: &'static str,
        message: String,
    },
}

pub(crate) struct Controls {
    blocks: Vec<Option<StoredBlock>>,
    /// Name and type of every block, for error messages.
    labels: Vec<(String, &'static str)>,
    /// First signal and number of signals of every block.
    ranges: Vec<(usize, usize)>,
    plan: Vec<model::EvaluationGroup>,
    /// The blocks with a state.
    stateful: Vec<usize>,
    /// The blocks whose output turns within a step (see `Block::vertices`).
    turning: Vec<usize>,
    /// The timers that count from instants (`Block::accepts` and
    /// `Block::accepts_only_at_instants`).
    instant_timers: Vec<usize>,
    /// The blocks that call a DLL.
    external: Vec<usize>,
    names: Vec<String>,
    h: f64,
    started: bool,
    /// Outputs of the block being evaluated.
    scratch: Vec<f64>,
    /// Present value of every signal, indexed like `model::signal_names`.
    pub values: Vec<f64>,
    /// Passes over the blocks of loops beyond the first, in the whole run.
    pub loop_iterations: u64,
    /// The plan compiled to a program (`ir.rs`).
    ir: ir::Program,
    /// Measure the time of the previews (`PREVIEW_SAMPLE`).
    detail_timing: bool,
    /// Calls of `preview_with_overrides` (counted with `detail_timing` only).
    preview_calls: AtomicU64,
    /// Time in them, in nanoseconds: that of every `PREVIEW_SAMPLE`-th call
    /// times `PREVIEW_SAMPLE`.
    preview_ns: AtomicU64,
}

/// With the detail timing, one preview in this many is timed (a clock
/// reading costs more than a preview does) and counted this many times.
const PREVIEW_SAMPLE: u64 = 64;

impl Controls {
    /// Builds the blocks `controls` (of the tests, without dll blocks) for
    /// the time step `h` at the format version `version`. `measurement`
    /// maps the index of a measuring block to the index of its first value
    /// in the slice that `evaluate` receives.
    #[cfg(test)]
    pub fn new(
        controls: &[model::Control],
        h: f64,
        version: model::FormatVersion,
        measurement: impl Fn(usize) -> usize,
    ) -> Controls {
        let plan = model::evaluation_plan(controls, h).expect("blocks without an algebraic loop");
        let expressions: Vec<Option<model::CompiledExpression>> = controls
            .iter()
            .map(|c| match c {
                model::Control::Expression(e) => {
                    Some(e.compile_in(version).expect("an expression"))
                }
                _ => None,
            })
            .collect();
        let expression = |i: usize| expressions[i].clone().expect("an expression block");
        Controls::assemble(controls, h, measurement, Vec::new(), plan, &expression)
    }

    /// Builds the control blocks of a validated model, with those of its
    /// converters (`ValidatedModel::expanded`), and the opened DLLs of its
    /// dll blocks by the index of the block (`PreparedModel`). `measurement`
    /// maps the index of a measuring block to the index of its first value
    /// in the slice that `evaluate` receives.
    pub fn with_dlls(
        validated: &model::ValidatedModel,
        measurement: impl Fn(usize) -> usize,
        dlls: Vec<Option<crate::dll::Opened>>,
    ) -> Controls {
        let m = validated.expanded();
        Controls::assemble(
            &m.controls,
            m.simulation.time_step_s,
            measurement,
            dlls,
            validated.evaluation_plan().to_vec(),
            &|i| validated.compiled_expression(i).clone(),
        )
    }

    /// `plan`: the order of evaluation of `controls`; `expression`: the
    /// compiled expression of the `expression` block of an index.
    fn assemble(
        controls: &[model::Control],
        h: f64,
        measurement: impl Fn(usize) -> usize,
        mut dlls: Vec<Option<crate::dll::Opened>>,
        plan: Vec<model::EvaluationGroup>,
        expression: &dyn Fn(usize) -> model::CompiledExpression,
    ) -> Controls {
        let names = model::signal_names(controls);
        // The blocks come from a `ValidatedModel` (`Simulator::new_in`),
        // whose every input names a signal (E170, E240).
        let index = |name: &str| {
            names
                .iter()
                .position(|n| n == name)
                .expect("validated signal name")
        };
        let mut ranges = Vec::with_capacity(controls.len());
        let mut first = 0;
        for c in controls {
            let count = c.signal_names().len();
            ranges.push((first, count));
            first += count;
        }
        let tips = blocks::Tips::of(controls, &plan, index, names.len(), h);
        let blocks: Vec<Option<StoredBlock>> = controls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let b = Build {
                    index: &index,
                    slot: measurement(i),
                    h,
                    block: i,
                    expression,
                    tips: tips[i].as_ref(),
                };
                match (c, dlls.get_mut(i).and_then(Option::take)) {
                    (model::Control::Dll(d), Some(opened)) => Some(StoredBlock::External(
                        Box::new(dll::Dll::new(d, &b, opened.instance(d))),
                    )),
                    _ => Some(StoredBlock::BuiltIn(build(c, &b))),
                }
            })
            .collect();
        let stateful = (0..blocks.len())
            .filter(|&i| {
                blocks[i]
                    .as_ref()
                    .expect("block present")
                    .as_ref()
                    .has_state()
            })
            .collect();
        let turning = (0..blocks.len())
            .filter(|&i| {
                blocks[i]
                    .as_ref()
                    .expect("block present")
                    .as_ref()
                    .has_vertices()
            })
            .collect();
        let instant_timers = (0..blocks.len())
            .filter(|&i| {
                let b = blocks[i].as_ref().expect("block present").as_ref();
                b.has_state() && b.accepts() && b.accepts_only_at_instants()
            })
            .collect();
        let external = controls
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c, model::Control::Dll(_)))
            .map(|(i, _)| i)
            .collect();
        let widest = ranges.iter().map(|r| r.1).max().unwrap_or(0);
        assert!(
            controls
                .iter()
                .zip(&ranges)
                .all(|(c, r)| r.1 <= MAX_OUTPUTS || matches!(c, model::Control::Dll(_))),
            "a block has more than {MAX_OUTPUTS} outputs"
        );
        let ir = ir::compile(
            controls,
            &blocks,
            &ranges,
            &plan,
            &names,
            &measurement,
            &tips,
        );
        Controls {
            ir,
            detail_timing: false,
            preview_calls: AtomicU64::new(0),
            preview_ns: AtomicU64::new(0),
            labels: controls
                .iter()
                .map(|c| (c.name().to_string(), c.type_name()))
                .collect(),
            blocks,
            ranges,
            plan,
            stateful,
            turning,
            instant_timers,
            external,
            values: vec![0.0; names.len()],
            names,
            h,
            started: false,
            scratch: vec![0.0; widest],
            loop_iterations: 0,
        }
    }

    #[inline]
    pub(super) fn block(&self, i: usize) -> &dyn Block {
        self.blocks[i].as_ref().expect("block present").as_ref()
    }

    /// Resolves a lightweight per-part control error into a `ControlError`
    /// with the signal or block names from `self`.
    pub(crate) fn resolve_part_error(&self, err: PartControlError) -> ControlError {
        match err {
            PartControlError::LoopNotConverged { plan_group } => ControlError::LoopNotConverged {
                blocks: self.plan[plan_group]
                    .blocks
                    .iter()
                    .map(|&i| self.labels[i].0.clone())
                    .collect(),
            },
            PartControlError::NotFinite { signal, block_type } => ControlError::NotFinite {
                signal: self.names[signal].clone(),
                block_type,
            },
        }
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Evaluates every block at time `t`. Call once per grid point, with
    /// `t` increasing by the time step; the first call gives the initial
    /// states.
    pub fn evaluate(&mut self, t: f64, measured: &[f64]) -> Result<(), ControlError> {
        self.evaluate_inner(t, measured, &[], true)
    }

    /// Evaluates every block at time `t` with signal `overrides` applied right
    /// after each block writes its outputs, then commits stateful blocks.
    pub fn evaluate_with_overrides(
        &mut self,
        t: f64,
        measured: &[f64],
        overrides: &[(usize, f64)],
    ) -> Result<(), ControlError> {
        self.evaluate_inner(t, measured, overrides, true)
    }

    /// Evaluates every block at time `t` with signal `overrides` without
    /// committing stateful blocks or marking `started`. Used to expose fresh
    /// measurements and upstream block outputs to a controller before overrides
    /// are chosen and committed.
    pub fn evaluate_preview_state(
        &mut self,
        t: f64,
        measured: &[f64],
        overrides: &[(usize, f64)],
    ) -> Result<(), ControlError> {
        self.evaluate_inner(t, measured, overrides, false)
    }

    #[inline(always)]
    fn evaluate_inner(
        &mut self,
        t: f64,
        measured: &[f64],
        overrides: &[(usize, f64)],
        commit: bool,
    ) -> Result<(), ControlError> {
        self.evaluate_ir(t, measured, overrides, commit)
    }

    /// `evaluate_inner` by the blocks alone, without the compiled program:
    /// the reference that the tests compare it with.
    #[cfg(test)]
    fn evaluate_reference(
        &mut self,
        t: f64,
        measured: &[f64],
        overrides: &[(usize, f64)],
        commit: bool,
    ) -> Result<(), ControlError> {
        let ctx = Context {
            t,
            h: self.h,
            start: !self.started,
            measured,
        };
        for group in &self.plan {
            if !group.iterate {
                let i = group.blocks[0];
                let (first, n) = self.ranges[i];
                self.blocks[i]
                    .as_mut()
                    .expect("block present")
                    .as_mut()
                    .evaluate(&ctx, &self.values, &mut self.scratch[..n]);
                self.values[first..first + n].copy_from_slice(&self.scratch[..n]);
                if !overrides.is_empty() {
                    for &(sig_idx, val) in overrides {
                        if (first..first + n).contains(&sig_idx) {
                            self.values[sig_idx] = val;
                        }
                    }
                }
                continue;
            }
            let mut passes = 0;
            loop {
                let (mut change, mut scale) = (0.0_f64, 0.0_f64);
                let mut non_finite = false;
                for &i in &group.blocks {
                    let (first, n) = self.ranges[i];
                    self.blocks[i]
                        .as_mut()
                        .expect("block present")
                        .as_mut()
                        .evaluate(&ctx, &self.values, &mut self.scratch[..n]);
                    if !overrides.is_empty() {
                        for &(sig_idx, val) in overrides {
                            if (first..first + n).contains(&sig_idx) {
                                self.scratch[sig_idx - first] = val;
                            }
                        }
                    }
                    for (old, new) in self.values[first..first + n].iter_mut().zip(&self.scratch) {
                        // A value that is not finite ends the loop; it is
                        // reported below (f64::max discards NaN, so check it
                        // directly).
                        if !new.is_finite() {
                            non_finite = true;
                        }
                        change = change.max((new - *old).abs());
                        scale = scale.max(new.abs());
                        *old = *new;
                    }
                }
                passes += 1;
                if non_finite || change <= LOOP_TOLERANCE * scale {
                    break;
                }
                if passes >= MAX_LOOP_ITERATIONS {
                    return Err(ControlError::LoopNotConverged {
                        blocks: group
                            .blocks
                            .iter()
                            .map(|&i| self.labels[i].0.clone())
                            .collect(),
                    });
                }
            }
            if commit {
                self.loop_iterations += passes - 1;
            }
        }
        for &i in &self.external {
            if let Some((function, message)) = self.blocks[i]
                .as_mut()
                .expect("block present")
                .as_mut()
                .failure()
            {
                return Err(ControlError::Dll {
                    block: self.labels[i].0.clone(),
                    function,
                    message,
                });
            }
        }
        if let Some(k) = self.values.iter().position(|v| !v.is_finite()) {
            let block = self
                .ranges
                .iter()
                .position(|&(first, n)| (first..first + n).contains(&k))
                .expect("every signal belongs to a block");
            return Err(ControlError::NotFinite {
                signal: self.names[k].clone(),
                block_type: self.labels[block].1,
            });
        }
        if commit {
            for &i in &self.stateful {
                self.blocks[i]
                    .as_mut()
                    .expect("block present")
                    .as_mut()
                    .commit(&ctx, &self.values);
            }
            self.started = true;
        }
        Ok(())
    }

    /// Writes to `out` the signals as they would be at a time `t` within the
    /// step after the last `evaluate`, with the measured quantities and the
    /// states of the blocks held (see `Block::preview`). Nothing is changed.
    /// The blocks of a loop are previewed once, in their order: those with a
    /// state hold their outputs, and the others follow from them.
    #[cfg(test)]
    pub fn preview(&self, t: f64, out: &mut [f64]) {
        self.preview_with_overrides(t, out, &[])
    }

    /// Ends the use of the DLLs of the dll blocks and reports on them.
    pub fn finish_dlls(&mut self) -> Vec<crate::dll::DllReport> {
        self.external
            .iter()
            .filter_map(|&i| self.blocks[i].as_mut().and_then(|b| b.as_mut().finish()))
            .collect()
    }

    /// The solver has switched elements at `t` within a step on the signals
    /// previewed there (`signals`): the blocks with a state take them in
    /// (see `Block::accept`).
    pub fn accept(&mut self, t: f64, signals: &[f64]) {
        for &i in &self.stateful {
            self.blocks[i]
                .as_mut()
                .expect("block present")
                .as_mut()
                .accept(t, signals);
        }
    }

    /// True when a block changes its state within a step on previewed
    /// signals (`Block::accept`): a latch, or with `interpolated` a timer
    /// that counts from an instant.
    pub fn accepts_within_step(&self, interpolated: bool) -> bool {
        self.stateful.iter().any(|&i| {
            let b = self.block(i);
            b.accepts() && (interpolated || !b.accepts_only_at_instants())
        })
    }

    /// True when a timer counts from instants within steps.
    pub fn has_instant_timers(&self) -> bool {
        !self.instant_timers.is_empty()
    }

    /// True when the input of a timer that counts from instants, in the
    /// previewed `signals`, differs from its state (see
    /// `Block::instant_pending`).
    pub fn instant_pending(&self, signals: &[f64]) -> bool {
        self.instant_timers
            .iter()
            .any(|&i| self.block(i).instant_pending(signals))
    }

    /// The input of a timer that counts from instants changed at `t` within
    /// a step, where no element switched: the timers that count from
    /// instants, and no other block, take the previewed `signals` in (see
    /// `Block::take_instant`).
    pub fn take_instant(&mut self, t: f64, signals: &[f64]) {
        for &i in &self.instant_timers {
            self.blocks[i]
                .as_mut()
                .expect("block present")
                .as_mut()
                .take_instant(t, signals);
        }
    }

    /// The solver discarded the part of the step after `t`: the timers give
    /// back the instants later than `t` that they took in (see
    /// `Block::rewind`).
    pub fn rewind(&mut self, t: f64) {
        for &i in &self.instant_timers {
            self.blocks[i]
                .as_mut()
                .expect("block present")
                .as_mut()
                .rewind(t);
        }
    }

    /// True when a block has vertices within steps (see `Block::vertices`).
    pub fn has_vertices(&self) -> bool {
        !self.turning.is_empty()
    }

    /// Writes to `out` the times strictly between `ta` and `tb` at which the
    /// output of a block turns (see `Block::vertices`), in increasing order.
    pub fn vertices(&self, ta: f64, tb: f64, out: &mut Vec<f64>) {
        out.clear();
        for &i in &self.turning {
            self.block(i).vertices(ta, tb, out);
        }
        if self.turning.len() > 1 {
            out.sort_by(f64::total_cmp);
        }
    }

    /// Writes to `out` the times strictly between `ta` and `tb` at which the
    /// output of a turning block feeding `plan` turns (see `Block::vertices`),
    /// in increasing order.
    pub(crate) fn vertices_part(&self, ta: f64, tb: f64, out: &mut Vec<f64>, plan: &PartPreview) {
        out.clear();
        for &i in &plan.turning {
            self.block(i).vertices(ta, tb, out);
        }
        if plan.turning.len() > 1 {
            out.sort_by(f64::total_cmp);
        }
    }

    /// Runs `run`, recording preview call counts and sampled timing when
    /// `detail_timing` is enabled.
    #[inline]
    fn time_preview(&self, run: impl FnOnce()) {
        // The workers of the pool call this in parallel, so without the detail
        // timing nothing shared is written (a counter would lose counts and
        // bounce its cache line between the cores): only `detail_timing`, which
        // is not changed during a run, is read.
        if !self.detail_timing {
            run();
            return;
        }
        let calls = self.preview_calls.fetch_add(1, Ordering::Relaxed) + 1;
        if calls % PREVIEW_SAMPLE == 0 {
            let started = crate::clock::Stopwatch::start();
            run();
            let ns = (started.elapsed_s() * 1e9) as u64 * PREVIEW_SAMPLE;
            self.preview_ns.fetch_add(ns, Ordering::Relaxed);
        } else {
            run();
        }
    }

    /// Like `preview_with_overrides`, evaluating only the dependency closure
    /// of one circuit part when `overrides` is empty and the compiled preview
    /// program is available.
    pub(crate) fn preview_part_with_overrides(
        &self,
        t: f64,
        out: &mut [f64],
        overrides: &[(usize, f64)],
        plan: &PartPreview,
    ) {
        if overrides.is_empty() && self.ir.pv_ok {
            self.time_preview(|| {
                self.preview_ir_part(t, out, plan);
            });
            return;
        }
        self.preview_with_overrides(t, out, overrides);
    }

    /// Like `preview`, keeping any `overrides` held over the step.
    pub fn preview_with_overrides(&self, t: f64, out: &mut [f64], overrides: &[(usize, f64)]) {
        self.time_preview(|| self.preview_untimed(t, out, overrides));
    }

    /// Measures the time of the previews from now on (`preview_seconds`).
    pub fn set_detail_timing(&mut self, enabled: bool) {
        self.detail_timing = enabled;
    }

    /// Number of previews (`preview_with_overrides`) so far with the detail
    /// timing; 0 without it.
    pub fn preview_calls(&self) -> u64 {
        self.preview_calls.load(Ordering::Relaxed)
    }

    /// Estimate of the time in the previews so far, in seconds, from one in
    /// `PREVIEW_SAMPLE` timed; 0 without the detail timing.
    pub fn preview_seconds(&self) -> f64 {
        self.preview_ns.load(Ordering::Relaxed) as f64 * 1e-9
    }

    #[inline]
    fn preview_untimed(&self, t: f64, out: &mut [f64], overrides: &[(usize, f64)]) {
        if overrides.is_empty() && self.preview_ir(t, out) {
            return;
        }
        self.preview_by_plan(t, out, overrides);
    }

    /// The preview by the walk over the plan, which calls the `preview` of
    /// every block. It is that of a model whose previewed blocks read a
    /// signal that the plan writes after them (the walk then reads what the
    /// last preview left in `out`), and with overrides held over the step.
    fn preview_by_plan(&self, t: f64, out: &mut [f64], overrides: &[(usize, f64)]) {
        let mut outputs = [0.0; MAX_OUTPUTS];
        for group in &self.plan {
            for &i in &group.blocks {
                let (first, n) = self.ranges[i];
                if n > MAX_OUTPUTS {
                    // A dll block: its outputs hold.
                    out[first..first + n].copy_from_slice(&self.values[first..first + n]);
                } else {
                    outputs[..n].copy_from_slice(&self.values[first..first + n]);
                    self.block(i).preview(t, out, &mut outputs[..n]);
                    out[first..first + n].copy_from_slice(&outputs[..n]);
                }
                if !overrides.is_empty() {
                    for &(sig_idx, val) in overrides {
                        if (first..first + n).contains(&sig_idx) {
                            out[sig_idx] = val;
                        }
                    }
                }
            }
        }
    }
}

impl Controls {
    /// The preview by the walk over the plan alone: the reference that the
    /// tests compare the compiled preview with.
    #[cfg(test)]
    fn preview_reference(&self, t: f64, out: &mut [f64], overrides: &[(usize, f64)]) {
        self.preview_by_plan(t, out, overrides)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(json: serde_json::Value) -> Vec<model::Control> {
        serde_json::from_value(json).unwrap()
    }

    /// The controls for a time step `h`, with every measurement in slot 0.
    fn controls(h: f64, json: serde_json::Value) -> Controls {
        Controls::new(&blocks(json), h, model::FormatVersion::CURRENT, |_| 0)
    }

    #[test]
    fn triangle_rises_from_the_minimum_and_is_symmetric() {
        assert_eq!(triangle(0.0), 0.0);
        assert!((triangle(0.25) - 0.5).abs() < 1e-15);
        assert!((triangle(0.5) - 1.0).abs() < 1e-15);
        assert!((triangle(0.75) - 0.5).abs() < 1e-15);
        assert!((triangle(1.1) - triangle(0.9)).abs() < 1e-12);
        assert!((triangle(-0.1) - triangle(0.1)).abs() < 1e-12);
    }

    #[test]
    fn pwm_chain_is_evaluated_in_the_order_of_the_inputs() {
        // Listed in reverse order of evaluation on purpose.
        let mut k = controls(
            1e-4,
            serde_json::json!([
                {"type": "comparator", "name": "pwm", "inputs": ["ref", "carrier"]},
                {"type": "triangle_wave", "name": "carrier", "frequency_hz": 1000.0, "minimum": -1.0, "maximum": 1.0},
                {"type": "sum", "name": "ref", "inputs": ["half", "m"], "signs": [1.0, -1.0]},
                {"type": "gain", "name": "half", "input": "m", "gain": 3.0},
                {"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n1"}},
            ]),
        );
        // ref = 3m - m = 2m = 0.4. Carrier at t = 0.1 ms is -1 + 2*0.2 = -0.6.
        k.evaluate(1e-4, &[0.2]).unwrap();
        assert!((k.values[2] - 0.4).abs() < 1e-15);
        assert!((k.values[1] + 0.6).abs() < 1e-12);
        assert_eq!(k.values[0], 1.0);
        // At t = 0.45 ms the carrier is 1 - 2*0.1*2 = 0.8 > 0.4.
        k.evaluate(4.5e-4, &[0.2]).unwrap();
        assert_eq!(k.values[0], 0.0);
    }

    /// A carrier from -1 to 1, as it is and moved to 4 to 0 by `gain` and `sum`
    /// blocks, against its own ends: the comparators see it end 5e-13 s (half of
    /// `NO_WIDTH`) before its vertices, at grid points, in the
    /// preview, and along both ways of evaluation. Its signal goes to the ends.
    #[test]
    fn comparators_cut_the_tips_of_carriers_and_leave_their_signals() {
        let h = 1e-5;
        let (slope, half) = (4000.0, 5e-13);
        // `depth` seconds of the slope inside the ends.
        let make = |depth: f64| {
            let inside = 1.0 - slope * depth;
            controls(
                h,
                serde_json::json!([
                    {"type": "triangle_wave", "name": "c", "frequency_hz": 1000.0, "minimum": -1.0, "maximum": 1.0},
                    {"type": "gain", "name": "twice", "input": "c", "gain": 2.0},
                    {"type": "constant", "name": "two", "value": 2.0},
                    {"type": "sum", "name": "moved", "inputs": ["twice", "two"], "signs": [-1.0, 1.0]},
                    {"type": "constant", "name": "top", "value": inside},
                    {"type": "constant", "name": "bottom", "value": -inside},
                    {"type": "constant", "name": "high", "value": 2.0 + 2.0 * inside},
                    {"type": "comparator", "name": "over", "inputs": ["c", "top"]},
                    {"type": "comparator", "name": "under", "inputs": ["bottom", "c"]},
                    {"type": "comparator", "name": "over_moved", "inputs": ["moved", "high"]},
                ]),
            )
        };
        let gates = |v: &[f64]| (v[7], v[8], v[9]);
        for (depth, seen) in [
            (-1e-17, 0.0),
            (0.0, 0.0),
            (0.9 * half, 0.0),
            (1.1 * half, 1.0),
        ] {
            let mut k = make(depth);
            for (t, end, expected) in [
                (0.0, -1.0, (0.0, seen, seen)),
                (0.5e-3, 1.0, (seen, 0.0, 0.0)),
                (1.0e-3, -1.0, (0.0, seen, seen)),
            ] {
                k.evaluate_reference(t, &[], &[], false).unwrap();
                assert_eq!(gates(&k.values), expected, "blocks, {depth} {t}");
                k.evaluate(t, &[]).unwrap();
                assert_eq!(gates(&k.values), expected, "{depth} {t}");
                assert_eq!(k.values[0], end);
                let mut out = vec![0.0; k.values.len()];
                k.preview(t, &mut out);
                assert_eq!(gates(&out), expected, "preview, {depth} {t}");
                k.preview_reference(t, &mut out, &[]);
                assert_eq!(gates(&out), expected, "preview by blocks, {depth} {t}");
            }
        }
    }

    #[test]
    fn vertices_of_the_carriers_lie_strictly_within_the_interval_in_order() {
        let k = controls(
            1e-4,
            serde_json::json!([
                {"type": "triangle_wave", "name": "a", "frequency_hz": 1000.0},
                // A quarter of a period ahead: vertices at 0.25, 0.75 ms, ...
                {"type": "triangle_wave", "name": "b", "frequency_hz": 1000.0, "phase_deg": 90.0},
                {"type": "triangle_wave", "name": "flat", "frequency_hz": 1000.0, "minimum": 0.5, "maximum": 0.5},
                {"type": "sine_wave", "name": "s", "amplitude": 1.0, "frequency_hz": 50.0},
            ]),
        );
        assert!(k.has_vertices());
        let mut out = vec![9.0];
        k.vertices(0.4e-3, 1.6e-3, &mut out);
        let expected = [0.5e-3, 0.75e-3, 1.0e-3, 1.25e-3, 1.5e-3];
        assert_eq!(out.len(), expected.len(), "{out:?}");
        for (t, e) in out.iter().zip(expected) {
            assert!((t - e).abs() < 1e-15, "{out:?}");
        }
        // The ends of the interval are not vertices within it.
        k.vertices(0.5e-3, 1.0e-3, &mut out);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!((out[0] - 0.75e-3).abs() < 1e-15);
        let none = controls(
            1e-4,
            serde_json::json!([{"type": "sine_wave", "name": "s", "amplitude": 1.0, "frequency_hz": 50.0}]),
        );
        assert!(!none.has_vertices());
    }

    #[test]
    fn preview_moves_the_carrier_and_holds_the_measurement() {
        let mut k = controls(
            1e-4,
            serde_json::json!([
                {"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n1"}},
                {"type": "gain", "name": "ref", "input": "m", "gain": 2.0},
                {"type": "triangle_wave", "name": "carrier", "frequency_hz": 1000.0},
                {"type": "sum", "name": "d", "inputs": ["ref", "carrier"], "signs": [1.0, -1.0]},
                {"type": "comparator", "name": "pwm", "inputs": ["ref", "carrier"]},
            ]),
        );
        // ref = 0.4; the carrier at 0.1 ms is 0.2.
        k.evaluate(1e-4, &[0.2]).unwrap();
        assert_eq!(k.values[4], 1.0);
        let mut ahead = vec![0.0; 5];
        // At 0.3 ms the carrier is 0.6: the comparator has changed. The
        // measurement and what follows from it alone are held.
        k.preview(3e-4, &mut ahead);
        assert_eq!(ahead[0], 0.2);
        assert!((ahead[1] - 0.4).abs() < 1e-15);
        assert!((ahead[2] - 0.6).abs() < 1e-12);
        assert!((ahead[3] + 0.2).abs() < 1e-12);
        assert_eq!(ahead[4], 0.0);
        // The blocks and their values are as before.
        assert_eq!(k.values[4], 1.0);
        assert!((k.values[2] - 0.2).abs() < 1e-12);
    }

    #[test]
    fn preview_follows_time_and_inputs_through_the_blocks_without_a_state() {
        // A ramp through a limiter and a product, an integrator of the ramp,
        // and the frame of a rotating set of phases.
        let h = 1e-3;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "ramp", "name": "u", "slope_per_s": 100.0},
                {"type": "limiter", "name": "limited", "input": "u", "maximum": 0.15},
                {"type": "product", "name": "square", "inputs": ["u", "limited"]},
                {"type": "integrator", "name": "x", "input": "u"},
                {"type": "sum", "name": "y", "inputs": ["x", "u"], "signs": [1.0, 1.0]},
                {"type": "step", "name": "s", "time_s": 1.5e-3, "after": 2.0},
                {"type": "constant", "name": "zero", "value": 0.0},
                {"type": "dq0_to_abc", "name": "p", "d": "u", "q": "zero", "angle": "zero"},
            ]),
        );
        k.evaluate(0.0, &[]).unwrap();
        k.evaluate(h, &[]).unwrap();
        // At 1 ms: u = 0.1, x = 5e-5.
        let x = k.values[3];
        assert!((x - 5e-5).abs() < 1e-18);
        let mut ahead = vec![0.0; k.values.len()];
        k.preview(1.8e-3, &mut ahead);
        assert!((ahead[0] - 0.18).abs() < 1e-15);
        assert_eq!(ahead[1], 0.15);
        assert!((ahead[2] - 0.18 * 0.15).abs() < 1e-15);
        // The state is held; what reads it follows the other input.
        assert_eq!(ahead[3], x);
        assert!((ahead[4] - (x + 0.18)).abs() < 1e-15);
        assert_eq!(ahead[5], 2.0);
        // Phase a of d = u at the angle 0.
        assert!((ahead[7] - 0.18).abs() < 1e-15);
        assert!((ahead[8] + 0.09).abs() < 1e-15);
        // Nothing has changed.
        assert_eq!(k.values[5], 0.0);
        assert!((k.values[0] - 0.1).abs() < 1e-15);
    }

    #[test]
    fn preview_evaluates_piecewise_linear_and_signal_limits() {
        let h = 1e-3;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "ramp", "name": "u", "slope_per_s": 1000.0},
                {"type": "piecewise_linear", "name": "lut", "input": "u", "x": [0.0, 1.0, 2.0], "y": [0.0, 2.0, 1.0]},
                {"type": "ramp", "name": "hi", "initial": 1.5, "slope_per_s": -200.0},
                {"type": "limiter", "name": "lim", "input": "lut", "maximum": "hi"},
            ]),
        );
        k.evaluate(0.0, &[]).unwrap();
        let mut ahead = vec![0.0; k.values.len()];
        // At t = 1.5 ms: u = 1.5, lut = 1.5, hi = 1.2, lim = 1.2.
        k.preview(1.5e-3, &mut ahead);
        assert!((ahead[0] - 1.5).abs() < 1e-15);
        assert!((ahead[1] - 1.5).abs() < 1e-15);
        assert!((ahead[2] - 1.2).abs() < 1e-15);
        assert!((ahead[3] - 1.2).abs() < 1e-15);
    }

    #[test]
    fn table_2d_returns_a_bilinear_function_and_holds_the_edges() {
        // z = a + b x + c y + d x y on an uneven grid is exact within it.
        let f = |x: f64, y: f64| 0.3 - 1.7 * x + 2.9 * y + 0.45 * x * y;
        let (gx, gy) = ([-1.0, 0.2, 0.5, 3.0], [0.8, 0.95, 1.0, 1.2, 2.0]);
        let z: Vec<Vec<f64>> = gy
            .iter()
            .map(|&y| gx.iter().map(|&x| f(x, y)).collect())
            .collect();
        // The measurements u and v in slots 0 and 1.
        let mut k = Controls::new(
            &blocks(serde_json::json!([
                {"type": "measurement", "name": "u", "quantity": {"type": "node_voltage", "node": "n1"}},
                {"type": "measurement", "name": "v", "quantity": {"type": "node_voltage", "node": "n2"}},
                {"type": "table_2d", "name": "t", "input_x": "u", "input_y": "v", "x": gx, "y": gy, "z": z},
            ])),
            1e-3,
            model::FormatVersion::CURRENT,
            |i| i,
        );
        let mut ahead = vec![0.0; 3];
        for i in 0..=40 {
            for j in 0..=30 {
                let x = -1.0 + 4.0 * f64::from(i) / 40.0;
                let y = 0.8 + 1.2 * f64::from(j) / 30.0;
                k.evaluate(1e-3, &[x, y]).unwrap();
                let exact = f(x, y);
                assert!(
                    (k.values[2] - exact).abs() <= 1e-14 * exact.abs().max(1.0),
                    "{x} {y}"
                );
                k.preview(1e-3, &mut ahead);
                assert_eq!(ahead[2].to_bits(), k.values[2].to_bits());
            }
        }
        // Outside the grid each input is held at its edge; the corners.
        for (x, y, at) in [
            (-5.0, 0.0, (-1.0, 0.8)),
            (9.0, 7.0, (3.0, 2.0)),
            (0.35, -3.0, (0.35, 0.8)),
            (-2.0, 1.1, (-1.0, 1.1)),
            (3.0, 1.2, (3.0, 1.2)),
        ] {
            k.evaluate(1e-3, &[x, y]).unwrap();
            let exact = f(at.0, at.1);
            assert!(
                (k.values[2] - exact).abs() <= 1e-14 * exact.abs().max(1.0),
                "{x} {y}"
            );
        }
        k.evaluate(1e-3, &[0.0, f64::NAN]).unwrap_err();
    }

    #[test]
    fn table_2d_with_one_y_is_the_piecewise_linear_of_its_row() {
        let (x, row) = ([0.0, 0.3, 1.0, 2.5], [0.17, -0.4, 1.3, 2.2]);
        let mut k = controls(
            1e-3,
            serde_json::json!([
                {"type": "measurement", "name": "u", "quantity": {"type": "node_voltage", "node": "n1"}},
                {"type": "constant", "name": "v", "value": 7.0},
                {"type": "table_2d", "name": "t", "input_x": "u", "input_y": "v", "x": x, "y": [1.0], "z": [row]},
                {"type": "piecewise_linear", "name": "p", "input": "u", "x": x, "y": row},
            ]),
        );
        for i in 0..=300 {
            let u = -0.5 + 3.5 * f64::from(i) / 300.0 + 1e-3 * (f64::from(i) * 0.7).sin();
            k.evaluate(1e-3, &[u]).unwrap();
            assert_eq!(k.values[2].to_bits(), k.values[3].to_bits(), "{u}");
        }
    }

    #[test]
    fn pi_integrates_with_the_trapezoidal_rule_and_holds_at_its_limits() {
        let h = 1e-3;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "measurement", "name": "e", "quantity": {"type": "node_voltage", "node": "n1"}},
                {"type": "pi", "name": "u", "input": "e", "proportional_gain": 2.0,
                 "integral_gain_per_s": 100.0, "initial_integral": 0.5, "output_max": 3.0},
            ]),
        );
        // A ramp e = 10 t is integrated exactly by the trapezoidal rule:
        // integral = 0.5 + 100 * 5 t^2.
        for n in 0..=10 {
            let t = n as f64 * h;
            k.evaluate(t, &[10.0 * t]).unwrap();
            let exact = 2.0 * 10.0 * t + 0.5 + 500.0 * t * t;
            assert!((k.values[1] - exact.min(3.0)).abs() < 1e-12, "t = {t}");
        }
        // At t = 0.01 the unclamped output is 0.2 + 0.55 = 0.75. A large
        // positive error drives it to the limit and holds the integral there.
        for n in 11..200 {
            k.evaluate(n as f64 * h, &[10.0]).unwrap();
        }
        assert_eq!(k.values[1], 3.0);
        // The integral was held at 0.55 during the saturation, so when the
        // error reverses the output leaves the limit at once (no wind-up):
        // -0.2 + 0.55 + 100 * 0.5 * (10 - 0.1) * 1e-3 = 0.845.
        k.evaluate(0.2, &[-0.1]).unwrap();
        assert!((k.values[1] - 0.845).abs() < 1e-12, "{}", k.values[1]);
    }

    #[test]
    fn a_loop_through_an_integrator_settles_on_the_trapezoidal_rule() {
        // x' = r - x with r = 1 and x(0) = 0. The trapezoidal rule gives
        // x_n+1 = (x_n (1 - h/2) + h) / (1 + h/2), whatever the order in
        // which the blocks are listed.
        let h = 0.1;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "sum", "name": "e", "inputs": ["r", "x"], "signs": [1.0, -1.0]},
                {"type": "integrator", "name": "x", "input": "e"},
                {"type": "constant", "name": "r", "value": 1.0},
            ]),
        );
        let mut x = 0.0;
        for n in 0..=20 {
            k.evaluate(n as f64 * h, &[]).unwrap();
            if n > 0 {
                x = (x * (1.0 - h / 2.0) + h) / (1.0 + h / 2.0);
            }
            assert!((k.values[1] - x).abs() < 1e-12, "step {n}");
            assert!((k.values[0] - (1.0 - x)).abs() < 1e-12, "step {n}");
        }
        // Each pass multiplies the error by h/2 = 0.05: about 10 passes per
        // grid point for 1e-12.
        assert!(k.loop_iterations > 20 && k.loop_iterations < 400);
    }

    #[test]
    fn a_loop_that_does_not_settle_is_an_error_that_names_its_blocks() {
        // With h/2 * gain = 5 each pass multiplies the difference by 5.
        let mut k = controls(
            0.1,
            serde_json::json!([
                {"type": "gain", "name": "e", "input": "x", "gain": -100.0},
                {"type": "integrator", "name": "x", "input": "e", "initial_value": 1.0},
            ]),
        );
        k.evaluate(0.0, &[]).unwrap();
        assert_eq!(
            k.evaluate(0.1, &[]),
            Err(ControlError::LoopNotConverged {
                blocks: vec!["x".to_string(), "e".to_string()]
            })
        );
    }

    #[test]
    fn a_signal_that_is_not_finite_is_an_error_that_names_it() {
        let mut k = controls(
            0.1,
            serde_json::json!([
                {"type": "constant", "name": "zero", "value": 0.0},
                {"type": "constant", "name": "one", "value": 1.0},
                {"type": "quotient", "name": "q", "inputs": ["one", "zero"]},
            ]),
        );
        assert_eq!(
            k.evaluate(0.0, &[]),
            Err(ControlError::NotFinite {
                signal: "q".to_string(),
                block_type: "quotient"
            })
        );
    }

    #[test]
    fn a_held_pll_keeps_the_frequency_of_its_integral_without_the_proportional_term() {
        // Inputs at 50 Hz on a loop of 45 Hz: the error is still growing
        // when the hold starts (fifth grid point), so the proportional term
        // Kp e is large. Held, the frequency is omega0 + integral, i.e. that
        // of the grid point before less Kp e / (2 pi), and the angle
        // advances at it.
        let (h, kp) = (1e-4, 180.0);
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "sine_wave", "name": "va", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": 90.0},
                {"type": "sine_wave", "name": "vb", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": -30.0},
                {"type": "sine_wave", "name": "vc", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": 210.0},
                {"type": "pll", "name": "pll", "inputs": ["va", "vb", "vc"], "nominal_frequency_hz": 45.0,
                 "rated_amplitude": 1.0, "proportional_gain": kp, "integral_gain_per_s": 15800.0,
                 "hold": "hold"},
                {"type": "step", "name": "hold", "time_s": 4.5 * h, "after": 1.0},
            ]),
        );
        let two_pi = 2.0 * std::f64::consts::PI;
        for n in 0..5 {
            k.evaluate(n as f64 * h, &[]).unwrap();
        }
        let (f_before, q_before) = (k.values[4], k.values[6]);
        let proportional_hz = kp * q_before / two_pi;
        let expected = f_before - proportional_hz;
        eprintln!("before the hold {f_before} Hz, Kp e = {proportional_hz} Hz");
        assert!(proportional_hz.abs() > 0.1, "{proportional_hz}");
        let mut theta = k.values[3];
        for n in 5..12 {
            k.evaluate(n as f64 * h, &[]).unwrap();
            assert_eq!(k.values[7], 1.0);
            let f = k.values[4];
            assert!((f - expected).abs() < 1e-12, "{n}: {f} vs {expected}");
            let step = (k.values[3] - theta).rem_euclid(two_pi);
            assert!((step - two_pi * f * h).abs() < 1e-14, "{n}: {step}");
            theta = k.values[3];
        }
    }

    #[test]
    fn preview_advances_the_angle_of_a_pll_and_holds_the_rest() {
        // Inputs at 50 Hz on a loop of 45 Hz: after two grid points the
        // frequency is no longer the nominal one.
        let h = 1e-4;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "sine_wave", "name": "va", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": 90.0},
                {"type": "sine_wave", "name": "vb", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": -30.0},
                {"type": "sine_wave", "name": "vc", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": 210.0},
                {"type": "pll", "name": "pll", "inputs": ["va", "vb", "vc"], "nominal_frequency_hz": 45.0,
                 "rated_amplitude": 1.0, "proportional_gain": 180.0, "integral_gain_per_s": 15800.0},
            ]),
        );
        k.evaluate(0.0, &[]).unwrap();
        k.evaluate(h, &[]).unwrap();
        let at_grid = k.values.clone();
        let (theta, f) = (at_grid[3], at_grid[4]);
        let omega = 2.0 * std::f64::consts::PI * f;
        assert!((f - 45.0).abs() > 1e-3, "{f}");
        let mut ahead = vec![0.0; at_grid.len()];
        // Within the step: theta_k + omega_k (t - t_k); frequency, d, q held.
        k.preview(h + 0.4 * h, &mut ahead);
        assert!(
            (ahead[3] - (theta + omega * 0.4 * h)).abs() < 1e-14,
            "{} vs {theta}",
            ahead[3]
        );
        assert_eq!(&ahead[4..7], &at_grid[4..7]);
        // Past 2 pi the angle is folded back into [0, 2 pi).
        let tau = (2.0 * std::f64::consts::PI - theta) / omega + 0.25 * h;
        k.preview(h + tau, &mut ahead);
        assert!(ahead[3] >= 0.0 && ahead[3] < 2.0 * std::f64::consts::PI);
        assert!(
            (ahead[3] - (theta + omega * tau - 2.0 * std::f64::consts::PI)).abs() < 1e-12,
            "{}",
            ahead[3]
        );
        // Nothing has changed.
        assert_eq!(k.values, at_grid);
    }

    #[test]
    fn preview_evaluates_expression_and_drives_comparator() {
        let h = 1e-3;
        let mut k = controls(
            h,
            serde_json::json!([
                {"type": "ramp", "name": "u", "slope_per_s": 1000.0},
                {"type": "expression", "name": "sq", "inputs": ["u"], "expression": "2*u^2 - 0.5"},
                {"type": "constant", "name": "zero", "value": 0.0},
                {"type": "comparator", "name": "pwm", "inputs": ["sq", "zero"]},
            ]),
        );
        k.evaluate(0.0, &[]).unwrap();
        assert_eq!(k.values[1], -0.5);
        assert_eq!(k.values[3], 0.0);
        let mut ahead = vec![0.0; k.values.len()];
        // At t = 1 ms: u = 1.0, sq = 1.5, pwm = 1.0.
        k.preview(1e-3, &mut ahead);
        assert!((ahead[0] - 1.0).abs() < 1e-15);
        assert!((ahead[1] - 1.5).abs() < 1e-15);
        assert_eq!(ahead[3], 1.0);
        // State at t = 0 is untouched.
        assert_eq!(k.values[1], -0.5);
        assert_eq!(k.values[3], 0.0);
    }

    #[test]
    fn expression_handles_more_than_32_inputs() {
        let mut list: Vec<serde_json::Value> = (0..35)
            .map(|i| serde_json::json!({"type": "constant", "name": format!("c{i}"), "value": (i + 1) as f64}))
            .collect();
        let inputs: Vec<String> = (0..35).map(|i| format!("c{i}")).collect();
        let expr = inputs.join(" + ");
        list.push(serde_json::json!({
            "type": "expression",
            "name": "total",
            "inputs": inputs,
            "expression": expr,
        }));
        let mut k = controls(1e-3, serde_json::Value::Array(list));
        k.evaluate(0.0, &[]).unwrap();
        let expected: f64 = (1..=35).sum::<usize>() as f64;
        assert_eq!(k.values[35], expected);
    }
}
