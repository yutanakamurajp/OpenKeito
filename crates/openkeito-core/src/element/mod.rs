//! Circuit elements and their stamps.
//!
//! Sign convention of every two-terminal element: the branch current is
//! positive from `a` to `b` through the element, and the branch voltage is
//! V(a) - V(b). Elements with several phases (`CoupledRl`,
//! `CapacitanceMatrix`) apply it phase by phase.
//!
//! The elements live in one module per family. A new element implements
//! [`Element`] in the module of its family (or a new module) and is created
//! by the expansion of its component in `netlist`.

mod converters;
mod dependent;
mod fd_line;
mod lines;
mod loads;
mod machines;
pub(crate) mod nonlinear;
pub(crate) use nonlinear::Segmented;
mod passive;
mod pd_line;
mod sources;
mod stack;
mod switches;
mod transformers;

pub(crate) use converters::*;
pub(crate) use dependent::*;
pub(crate) use fd_line::*;
pub(crate) use lines::*;
pub(crate) use loads::*;
pub(crate) use machines::*;
pub(crate) use nonlinear::*;
pub(crate) use passive::*;
pub(crate) use pd_line::*;
pub(crate) use sources::*;
pub(crate) use stack::*;
pub(crate) use switches::*;
pub(crate) use transformers::*;

use openkeito_model::{Corner, Diagnostic};

use crate::linalg::{AddTo, Complex64, Keeping, RealPart, Scalar, Stamp};
use crate::sim::Stages;

/// `Element::rhs` and `Element::rhs_keeping` from one body, in which `b` is
/// either a slice or a `Keeping` (`AddTo`).
macro_rules! both_rhs {
    (fn rhs(&$self:ident, $t:ident, $stage:ident, $b:ident) $body:block) => {
        fn rhs(&$self, $t: f64, $stage: &Stage, $b: &mut [f64]) $body
        fn rhs_keeping(&$self, $t: f64, $stage: &Stage, $b: &mut crate::linalg::Keeping) $body
    };
}
pub(crate) use both_rhs;

/// Index of a node voltage among the unknowns; `None` is the reference node.
pub type Node = Option<usize>;

/// How an element holds the voltage between its ends where a switch acts (`Element::holds`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    /// A capacitor: its voltage does not jump.
    Capacitor,
    /// A voltage source: its voltage does not depend on the switch.
    Source,
    /// A resistor of so many siemens: by the current that flows on in it.
    Resistor(f64),
}

/// What an element can write between two nodes (`Element::conductance_range`).
pub struct Range {
    pub a: Node,
    pub b: Node,
    /// The least that joins them; 0 where nothing does in some state.
    pub least: f64,
    /// The largest entry in the equation of a node.
    pub most: f64,
}

/// A branch without resistance in the dc solution of the steady state: its
/// voltage does not depend on its current.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DcBranch {
    /// A given voltage in volt (0 for a closed ideal switch or a sense port),
    /// which the element stamps itself.
    Voltage(f64),
    /// An inductance in henry: 0 V dc. The solution adds its current as an
    /// unknown (`sim/dc.rs`).
    Inductance(f64),
}

/// A port of an element whose ports are not connected to each other: its
/// nodes, and the unknown of the current between them, if it has one.
pub type Port = (Node, Node, Option<usize>);

/// What a dependent source reads and what it drives through its gain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    /// The nodes it reads: those of a voltage, or those of the sense port of
    /// a current.
    pub read: (Node, Node),
    /// True when it reads the current of a sense port.
    pub reads_current: bool,
    /// The nodes of its output.
    pub output: (Node, Node),
    /// True when its output is a current.
    pub drives_current: bool,
    /// The gain: V/V, ohm, S or A/A.
    pub gain: f64,
}

/// One implicit stage of a time step.
///
/// For a state `y` with derivative `f`, every supported method can be written
/// as `f = alpha * (y - y_start) - c * f_prev`, where `y_start` is the state at
/// the start of the step and `f_prev` the derivative of the previous stage.
/// See `docs/numerical-method.md`.
#[derive(Debug, Clone, Copy)]
pub struct Stage {
    pub alpha: f64,
    pub c: f64,
    /// Time of the stage as a fraction of the step, 0..=1.
    pub time_fraction: f64,
    /// True when the stage result becomes the new `y_start`.
    pub commit: bool,
}

/// A state of an element over a stage (`Element::states`).
#[derive(Debug, Clone, Copy)]
pub struct State {
    /// A current, otherwise a voltage.
    pub is_current: bool,
    /// At the start of the step and in the solution of the stage.
    pub start: f64,
    pub end: f64,
    /// Its derivative in the stage before and in this one.
    pub f_prev: f64,
    pub f: f64,
}

impl Stage {
    /// True for the negligible step at t = 0+ (`Stages::initial`), which
    /// either starts at `time_fraction == 0.0` (first trapezoidal stage) or
    /// ends at `time_fraction == 1.0` without committing (`!commit`).
    #[inline]
    pub fn is_initial(&self) -> bool {
        self.time_fraction == 0.0 || (self.time_fraction == 1.0 && !self.commit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SwitchAction {
    Close,
    /// Carries the current interrupted, in ampere.
    Open(f64),
    /// A source with a step waveform went to its value after the step.
    Step,
}

/// Thresholds below which a voltage or current counts as zero when the
/// states of diodes are checked, so that rounding cannot flip a state.
#[derive(Debug, Clone, Copy)]
pub struct Tolerance {
    /// The voltage threshold of every element (1e-6 of the largest voltage).
    pub voltage: f64,
    /// The current threshold of every element (1e-6 of the largest current).
    /// It does not grow with the condition estimate (ADR 0013).
    pub current: f64,
    /// The rounding of an ill-conditioned matrix relative to the potentials
    /// of the terminals of an element: see `voltage_between`. 1e-14 times the
    /// condition estimate when that is above 1e-6, otherwise 0; less where that
    /// alone would keep an element in its state and the rounding of its voltage
    /// was measured (`Simulator::tolerance`).
    pub rounding: f64,
}

/// Grid points in a row at which the rounding part of its voltage threshold
/// must hold a diode or thyristor blocking, or a gap open, before W274 reports it.
pub const HOLD_GRID_POINTS: u32 = 10;

/// How the rounding part of its voltage threshold held an element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Held {
    /// A diode or a fired thyristor, blocking.
    Blocking,
    /// A gap, open; its sparkover voltage.
    Open(f64),
    /// A gap that sparked over, conducting after its voltage changed its sign.
    Conducting,
}

/// An element that the rounding part of its voltage threshold held in its state
/// (W274, #309, #391). The voltage beyond which it changes was passed by more
/// than the threshold of every element (`Tolerance::voltage`), but not by more
/// than the rounding of the potentials of its terminals
/// (`Tolerance::voltage_between`). `RoundingWatch` says how often it has to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundingHold {
    pub held: Held,
    /// The first grid point of the first such run of grid points.
    pub time_s: f64,
    /// At the grid point where that run reached `HOLD_GRID_POINTS` (of a gap,
    /// the last solution of the run): the forward voltage (the voltage of an open
    /// gap, the reverse voltage of a conducting one), the two thresholds and the
    /// larger terminal potential.
    pub voltage_v: f64,
    pub base_v: f64,
    pub threshold_v: f64,
    pub potential_v: f64,
    /// Every grid point at which it was held, in runs of any length.
    pub grid_points: u64,
}

/// The state of a gap in a solution, for `RoundingWatch::note_gap`.
#[derive(Debug, Clone, Copy)]
pub struct GapSeen {
    /// The direction in which it conducts, +1 or -1; 0 when it is open.
    pub direction: i8,
    pub sparkover_v: f64,
    /// The potentials of its terminals.
    pub terminals: (f64, f64),
    /// In a trial solution after an action, not at a grid point.
    pub trial: bool,
}

/// Counts the grid points in a row at which an element was held in its state by
/// the rounding part of its threshold (`RoundingHold`).
#[derive(Debug, Clone, PartialEq)]
pub struct RoundingWatch {
    streak: u32,
    start: f64,
    /// The last grid point noted: a grid point solved again (a trial that
    /// is dropped) counts once.
    last: f64,
    grid_points: u64,
    first: Option<RoundingHold>,
    /// The last hold of an open gap (`note_gap`).
    pending: Option<RoundingHold>,
}

impl Default for RoundingWatch {
    fn default() -> Self {
        RoundingWatch {
            streak: 0,
            start: 0.0,
            last: f64::NEG_INFINITY,
            grid_points: 0,
            first: None,
            pending: None,
        }
    }
}

impl RoundingWatch {
    /// Notes the grid point `t` of a blocking element whose terminals are
    /// at `va` and `vb`; `allowed`: its state may follow a forward voltage
    /// (a diode, a fired or recovering thyristor).
    pub fn note(&mut self, t: f64, allowed: bool, va: f64, vb: f64, tol: &Tolerance) {
        if t <= self.last {
            return;
        }
        self.last = t;
        let v = va - vb;
        let threshold = tol.voltage_between(va, vb);
        if !(allowed && v > tol.voltage && v <= threshold) {
            self.streak = 0;
            return;
        }
        if self.streak == 0 {
            self.start = t;
        }
        self.streak = self.streak.saturating_add(1);
        self.grid_points += 1;
        if let Some(first) = self.first.as_mut() {
            first.grid_points = self.grid_points;
        } else if self.streak >= HOLD_GRID_POINTS {
            self.first = Some(RoundingHold {
                held: Held::Blocking,
                time_s: self.start,
                voltage_v: v,
                base_v: tol.voltage,
                threshold_v: threshold,
                potential_v: va.abs().max(vb.abs()),
                grid_points: self.grid_points,
            });
        }
    }

    /// `note` for a gap, at the grid point `t` or in a trial solution after an
    /// action there.
    ///
    /// A gap conducts on once it sparked over, so one solution beyond its
    /// sparkover voltage is enough to miss a sparkover: the hold is reported when
    /// the voltage falls below again while the gap is open, and after
    /// `HOLD_GRID_POINTS`. One that sparks over after all is late by a few steps
    /// and not reported.
    ///
    /// A conducting gap that is held at a grid point clears a step late or more,
    /// and carries a current in reverse until then: that is reported at once.
    pub fn note_gap(&mut self, t: f64, gap: GapSeen, tol: &Tolerance) {
        let open = gap.direction == 0;
        if !open {
            self.streak = 0;
        }
        // The trials at `t` come after the grid point. That of a conducting gap
        // tells nothing: the grid point that follows does.
        if t < self.last || (t == self.last && !gap.trial) || (!open && gap.trial) {
            return;
        }
        let (va, vb) = gap.terminals;
        let (voltage, held) = if open {
            ((va - vb).abs(), Held::Open(gap.sparkover_v))
        } else {
            (f64::from(-gap.direction) * (va - vb), Held::Conducting)
        };
        let beyond = if open {
            voltage - gap.sparkover_v
        } else {
            voltage
        };
        let threshold = tol.voltage_between(va, vb);
        if beyond > tol.voltage && beyond <= threshold {
            if self.streak == 0 {
                self.start = t;
            }
            if self.streak == 0 || t > self.last {
                self.streak = self.streak.saturating_add(1);
                self.grid_points += 1;
            }
            let hold = RoundingHold {
                held,
                time_s: self.start,
                voltage_v: voltage,
                base_v: tol.voltage,
                threshold_v: threshold,
                potential_v: va.abs().max(vb.abs()),
                grid_points: self.grid_points,
            };
            if let Some(first) = self.first.as_mut() {
                first.grid_points = self.grid_points;
            } else if !open || self.streak >= HOLD_GRID_POINTS {
                self.first = Some(hold);
            }
            self.pending = Some(hold);
        } else if !gap.trial {
            if self.streak > 0 && self.first.is_none() {
                self.first = self.pending;
            }
            self.streak = 0;
        }
        self.last = t;
    }

    /// `hold` of a gap at the end of the run: one that still lasts counts.
    pub fn gap_hold(&self) -> Option<RoundingHold> {
        self.first.or(self.pending.filter(|_| self.streak > 0))
    }

    /// The first run of `HOLD_GRID_POINTS` grid points or more.
    pub fn hold(&self) -> Option<RoundingHold> {
        self.first
    }
}

impl Tolerance {
    /// The voltage threshold of an element whose terminals are at the
    /// potentials `va` and `vb`: `voltage`, or the rounding of those
    /// potentials if that is larger (#309). The rounding of a potential is
    /// about the condition estimate times the machine epsilon times the
    /// potential itself, not times the largest voltage of the circuit: a
    /// floating secondary at 100 V beside a primary at 100 kV keeps its own
    /// scale.
    #[inline]
    pub fn voltage_between(&self, va: f64, vb: f64) -> f64 {
        if self.rounding == 0.0 {
            self.voltage
        } else {
            self.voltage.max(self.rounding * va.abs().max(vb.abs()))
        }
    }
}

/// What an element found when it compared its operating point with the
/// solution of a stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperatingPoint {
    /// The solution agrees with the operating point.
    Consistent,
    /// The element moved its operating point, and only its `rhs` changed:
    /// the stage is solved again with the same factors.
    RhsChanged,
    /// The element moved its operating point and its `stamp` changed: the
    /// matrix is factorized again before the stage is solved again.
    MatrixChanged,
    /// The element has not moved, but does not agree either: its search has
    /// contradicted itself close to a breakpoint. The rounding of the
    /// solution does that, and so do other elements that move at the same
    /// time. The solver finds out which, when nothing else moves any more.
    Doubtful,
}

/// What an element did with the control signals it read at the start of a
/// step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SignalResponse {
    /// Nothing the solver has to know of.
    Unchanged,
    /// A value that the element takes for the step changed (the value of a
    /// controlled source): its `rhs` differs, its `stamp` does not. It is
    /// not a switching action: the step is solved with the regular stages
    /// (a value that follows a signal changes at every step, and
    /// backward-Euler half steps after each change would make the run of
    /// first order).
    ValueChanged,
    /// The element switched: its `stamp` changed. Recorded as an event and
    /// handled like any switching action.
    Switched(SwitchAction),
    /// A thyristor that blocks a forward voltage is fired: the diode
    /// states are settled now (as after a switching action), and the diode
    /// logic turns it on and records the event.
    Fired,
    /// A value that the element takes for the step changed its `stamp` (the
    /// resistance of a controlled resistor). The solver handles it as a
    /// switching action without an event: the matrix of its part is
    /// factorized again, the diode states are settled, and the step has the
    /// stages that follow an action (those of a regular step under 2S-DIRK,
    /// two backward-Euler half steps under the trapezoidal rule, whose
    /// derivatives of the states a change of the matrix makes inconsistent).
    Restamped,
}

impl SignalResponse {
    /// True for a switching action, not for a value that changed.
    pub(crate) fn switches(self) -> bool {
        matches!(self, SignalResponse::Switched(_) | SignalResponse::Fired)
    }
}

/// How often the signal of an element that limits it (a controlled
/// resistor, inductor or capacitor, the temperature of an electrolyzer stack) was outside its limits, in grid points (for warning W272).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LimitedSignal {
    pub below: u64,
    pub above: u64,
    /// Grid points at which the element answered `SignalResponse::Restamped`
    /// (for warning W279).
    pub restamped: u64,
}

/// What the iteration of the dc solution moves in an element
/// (`Element::dc_state`).
#[derive(Clone, PartialEq)]
pub enum DcState {
    None,
    /// Whether a diode conducts.
    Diode(bool),
    /// The voltage at which a converter is linearized.
    Converter(f64),
    /// The segment of a nonlinear resistor, with the range of its search.
    Search(nonlinear::Search),
    /// The line of an electrolyzer stack: its current, its slope, and whether
    /// the last move kept the slope.
    Line(f64, f64, bool),
}

/// The dc side of a converter: a constant power between two nodes.
#[derive(Clone, Copy, Debug)]
pub struct DcSide {
    pub a: Node,
    pub b: Node,
    /// The power drawn from the nodes, in watt; negative where the converter
    /// feeds them.
    pub power_w: f64,
    pub rated_v: f64,
}

/// An element is `Send`: the parts of a divided circuit are solved on
/// several threads, each element by one thread at a time.
pub trait Element: Send {
    fn name(&self) -> &str;
    /// The type of the element, so that a test can tell that it reached
    /// every type (`netlist/trial_tests.rs`). Only in the tests of the crate.
    #[cfg(test)]
    fn type_label(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
    /// Number of extra unknowns (branch currents) the element needs.
    fn aux_count(&self) -> usize {
        0
    }
    /// Receives the index of the first extra unknown.
    fn set_aux(&mut self, _index: usize) {}
    /// Name of extra unknown `k`, for error messages.
    fn aux_label(&self, _k: usize) -> String {
        format!("I({})", self.name())
    }
    /// True for a dependent source (`vcvs`, `vccs`, `cccs`, `ccvs`), whose
    /// gains can make the equations singular (for the hint of E200).
    fn is_dependent_source(&self) -> bool {
        false
    }
    /// Receives the conditions of the run, once before it starts: the time
    /// step, the method and every stage the solver will use. The element
    /// computes what depends only on them: what belongs to a stage
    /// coefficient (`stages.alphas()`), or the length of a history and the
    /// interpolation weights of an element with a delay (the time step and
    /// the `time_fraction` of the stages). An error says why the element
    /// cannot be solved under these conditions.
    fn prepare(&mut self, _stages: &Stages) -> Result<(), String> {
        Ok(())
    }
    /// Adds the element to the system matrix for a stage coefficient `alpha`.
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp);
    /// Writes every entry the element can have in any of its states (values
    /// do not matter), for the order of a sparse factorization.
    fn structure(&self, m: &mut dyn Stamp) {
        self.stamp(1.0, m);
    }
    /// Adds the element's sources and history terms to the right-hand side.
    /// Written with `both_rhs`, together with `rhs_keeping`.
    fn rhs(&self, _t: f64, _stage: &Stage, _b: &mut [f64]) {}
    /// `rhs` into a sum that keeps the rounding of its additions, for the parts
    /// that t = 0+ solved by sums and for those that float or did
    /// (`sim/accept.rs`). What flows from one node to another is one
    /// value, written with either sign (`inject`): the two cancel in the sum of
    /// the equations of a set of nodes that holds both. A method of its own,
    /// so that `rhs` of all other parts holds nothing of it.
    fn rhs_keeping(&self, _t: f64, _stage: &Stage, _b: &mut Keeping) {}
    /// Current `k` (phase k, or winding k) for the stage solution `x`. Call
    /// before `advance`.
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64;
    /// Current of an element with two states (a diode or a controlled
    /// switch) in a solution `x`. It does not depend on the stage.
    fn conduction_current(&self, _x: &[f64]) -> f64 {
        0.0
    }
    /// The `conduction_current` at the end of the last stage that was kept
    /// (`advance`; a discarded part gives it back with `restore`): at a
    /// switching instant, the current just before it. The solution the
    /// solver holds there can be a trial solution of a later time (#315).
    /// Every element with a state that follows from the solution
    /// (`conducting`) gives it.
    fn last_current(&self) -> f64 {
        0.0
    }
    /// True for an element with an operating point that follows from the
    /// solution of each stage (the segment of a piecewise-linear
    /// characteristic, the speed terms of a machine). Only these elements
    /// are asked by `update_operating_point`. The answer is fixed for the
    /// run.
    fn has_operating_point(&self) -> bool {
        false
    }
    /// Compares the operating point with the solution `x` of a stage at time
    /// `t`. When they disagree, the element moves its operating point and
    /// says what changed; the solver then solves the same stage again and
    /// asks again, until every element answers `Consistent`. After
    /// `MAX_OPERATING_POINT_ITERATIONS` solutions the piecewise-linear
    /// branches of the part are searched together (`sim/segments.rs`), and
    /// the run stops with E205 where that does not end either. Called before
    /// `advance`, and also on solutions that are not kept (t = 0+, the trial
    /// solution that settles the diode states): the operating point is a
    /// guess for the next solution, not a state, so `save` and `restore`
    /// leave it alone. `structure` must cover the stamps of every operating
    /// point.
    fn update_operating_point(&mut self, _t: f64, _stage: &Stage, _x: &[f64]) -> OperatingPoint {
        OperatingPoint::Consistent
    }
    /// The piecewise-linear branch of an element whose operating point is the
    /// segment of its characteristic, as the common search over all of them
    /// sees it (`sim/segments.rs`). `None` for every other element, and
    /// while the characteristic is not in the circuit (an open gap).
    fn segmented(&self) -> Option<&dyn Segmented> {
        None
    }
    fn segmented_mut(&mut self) -> Option<&mut dyn Segmented> {
        None
    }
    /// The ports of an element that it does not join to each other, for the
    /// search of floating parts (`crate::charge`).
    fn isolated_ports(&self) -> Option<Vec<Port>> {
        self.separate_ports()
    }
    /// For an element that is a conductance between two nodes, or an ideal short
    /// or nothing, whose value changes in a run: what bounds it in every state
    /// it can have (`crate::charge`). `None` where that is not known.
    fn conductance_range(&self) -> Option<Range> {
        None
    }
    /// True for an element that is nothing but capacitances: it holds the
    /// common potential of a floating part only by its charge (`crate::charge`).
    fn is_capacitive(&self) -> bool {
        false
    }
    /// Number of capacitances of the element whose currents are unknowns of
    /// their own in the solution at t = 0+ (`sim/start.rs`).
    fn capacitances(&self) -> usize {
        0
    }
    /// In place of `stamp` and `rhs` in that solution, for `stage` at time `t`:
    /// the equations with the currents as the unknowns from `first` on.
    fn stamp_start(
        &self,
        _t: f64,
        _stage: &Stage,
        _first: usize,
        _m: &mut dyn Stamp,
        _b: &mut [f64],
    ) {
    }
    /// The current of capacitance `k` as the node voltages `x` give it.
    fn capacitance_current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.current(k, t, stage, x)
    }
    /// Receives these currents: `current` of the stage counts them, and a
    /// capacitor takes its derivative from its own (the others take theirs from
    /// the node voltages). `None` when they follow from the node voltages as in
    /// any other stage.
    fn set_start_currents(&mut self, _i: Option<&[f64]>) {}
    /// Drops what the iteration of the operating point learned from the
    /// solutions so far, which rounding alone fixed: it starts again from the
    /// states.
    fn forget_operating_point(&mut self) {}
    /// Updates the element's state from the stage solution `x`.
    fn advance(&mut self, _stage: &Stage, _x: &[f64]) {}
    /// True for an element that gives its states (`states`). The answer is
    /// fixed for the run.
    fn has_states(&self) -> bool {
        false
    }
    /// Gives its states over `stage` with the solution `x`, currents of
    /// inductances and voltages of capacitances (`sim/overshoot.rs`). Call
    /// before `advance`.
    fn states(&self, _stage: &Stage, _x: &[f64], _give: &mut dyn FnMut(State)) {}
    /// Of the states that `states` would give, in its order, only what needs no
    /// solution: `State::is_current`, `start` and `f_prev`, to the last bit.
    fn starts(&self, _give: &mut dyn FnMut(bool, f64, f64)) {}
    /// The slope and the intercept of the present segment of a resistance with
    /// a characteristic of its own (`sim/overshoot.rs`). `None` for the other
    /// elements; which of the two is fixed for the run.
    fn curve(&self) -> Option<(f64, f64)> {
        None
    }
    /// How many derivatives the element carries from step to step that the run
    /// watches for an alternation that grows under the trapezoidal rule (W225):
    /// one per capacitance (C dv/dt, a current) or inductance (L di/dt, a
    /// voltage). The same number every time, 0 where it is not watched.
    fn derivative_count(&self) -> usize {
        0
    }
    /// True where the watched values are currents (capacitances), false where
    /// they are voltages (inductances).
    fn derivative_is_current(&self) -> bool {
        true
    }
    /// Writes the watched values into `out` (`derivative_count` long).
    fn derivatives(&self, _out: &mut [f64]) {}
    /// The watched value of an element that has one: what `derivatives` writes.
    /// (A single value is asked for in this way, which is faster.)
    fn derivative(&self) -> f64 {
        let mut value = [0.0];
        self.derivatives(&mut value);
        value[0]
    }
    /// Writes the capacitance (F) or inductance (H) behind each watched value
    /// into `out` (of a matrix, the sum of the absolute values of the row),
    /// and returns the largest |current| (A) that an inductance carries now,
    /// 0 for a capacitance: what the rounding of the watched value is
    /// measured with (`sim/alternation.rs`).
    fn rounding_terms(&self, _out: &mut [f64]) -> f64 {
        0.0
    }
    /// Called at the start of a step at time `t`; pushes the switching
    /// actions taken now, each with the name of the switching element.
    /// `tol` absorbs rounding when comparing times.
    fn pre_step(&mut self, _t: f64, _tol: f64, _actions: &mut Vec<(String, SwitchAction)>) {}
    /// Like `pre_step`, and returns `true` when the element changed its
    /// stamp or parameters (so its part must be re-factorized) even if no
    /// separate event row was pushed to `actions`.
    fn pre_step_changed(
        &mut self,
        t: f64,
        tol: f64,
        actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let before = actions.len();
        self.pre_step(t, tol, actions);
        actions.len() > before
    }
    /// False when `pre_step_changed` can never act in this run: it would
    /// always return `false`, push nothing and change nothing (no schedule,
    /// no step waveform). Only the elements that answer `true` are asked at
    /// the grid points and instants (`netlist::Roles::steppers`); debug
    /// builds ask the others too and panic if one acts. The answer is fixed
    /// for the run. The default asks; an element that overrides `pre_step`
    /// or `pre_step_changed` keeps it or answers from its schedule.
    fn acts_at_steps(&self) -> bool {
        true
    }
    /// True while a contact of the element has been told to open and still
    /// waits for a current zero.
    fn waiting_to_open(&self) -> bool {
        false
    }
    /// `waiting_to_open`, or the same for a closing at a voltage zero.
    fn waiting_for_a_zero(&self) -> bool {
        self.waiting_to_open()
    }
    /// An unknown of the element when its own equations cannot be solved at
    /// angular frequency `omega` (its phasor stamp would not be finite).
    fn phasor_singular(&self, _omega: f64) -> Option<usize> {
        None
    }
    /// Called once, when the solution at t = 0+ is complete and before the
    /// first step.
    fn started(&mut self) {}
    /// True for an element that reads control signals. Only these elements
    /// are given the signals by `read_signals`. The answer is fixed for the
    /// run.
    fn reads_signals(&self) -> bool {
        false
    }
    /// Reads the control signals (indexed like `model::signal_names` of the
    /// model's `controls`) at the start of a step, after the output of its
    /// grid point. The signals are those computed at that grid point, and
    /// what the element takes from them is what it uses over the step: the
    /// controls reach the circuit one step late. A switch holds its state
    /// over the step; a controlled source moves in a straight line from the
    /// value it took at the step before to this one (`Followed`). At t = 0 the signals are read after a first solution at
    /// t = 0+, which is solved again when an element answers anything but
    /// `Unchanged`. What is read is not a state: `save` and `restore` leave
    /// it alone.
    fn read_signals(&mut self, _signals: &[f64]) -> SignalResponse {
        SignalResponse::Unchanged
    }
    /// Appends every control signal index read by `read_signals` to `out`.
    /// Returns `false` when the element reads signals whose indices are not
    /// reported, causing per-part control partitioning to fall back safely.
    fn signal_indices(&self, _out: &mut Vec<usize>) -> bool {
        !self.reads_signals()
    }
    /// Names of the internal quantities the element offers as signals (a
    /// speed, an angle, a flux). Their full names are
    /// `<element name>.<signal name>`. Fixed for the run.
    fn signal_names(&self) -> Vec<String> {
        Vec::new()
    }
    /// Value of signal `k` of `signal_names` at the grid point the element
    /// was last advanced to (at t = 0, its initial value).
    fn signal(&self, _k: usize) -> f64 {
        0.0
    }
    /// Stores the state at the start of a step, so that the step can be
    /// solved again after `restore`. The state is everything that a stage
    /// with `commit` changes in `advance`, also what is only kept for a
    /// warning (#316).
    fn save(&mut self) {}
    /// Returns to the state stored by `save`.
    fn restore(&mut self) {}
    /// Keeps only `share` of the change since `save` of every state whose
    /// derivative a stage solves for. A part that cannot be solved with its own
    /// stage coefficient is solved with that of a longer one, and the state then
    /// goes on by its derivative over the length of the part
    /// (`Simulator::step_split`). What follows the time itself (the waves on a
    /// line) or only records the solution is not changed.
    fn keep_share(&mut self, _share: f64) {}
    /// The current `i` that the element has in the solution of a stage
    /// (`current`), after only `share` of the change since the start of the part,
    /// as `keep_share` leaves the states. Only where the current is a state or
    /// follows from one (a coil): it is known at the end of the part although the
    /// solution lies ahead of it. What follows the voltage of the solution stays as
    /// it is. Asked for before `advance`.
    fn share_of_current(&self, _k: usize, i: f64, _share: f64) -> f64 {
        i
    }

    // Switching instants within a step (`simulation.switching` =
    // "interpolated"). The solver then splits a step at every switching
    // instant t* into parts [t0, t*] and [t*, t1], each solved with the
    // stages of the method scaled to its length. What this asks of every
    // element:
    //
    // - Any stage coefficient: a part of length f h has the coefficients
    //   `alpha / f` of the stages in `Stages` (same `c`, `time_fraction` and
    //   `commit`). `stamp`, `rhs`, `current` and `advance` must work for
    //   them; an element that prepares values per coefficient gets
    //   `prepare_alpha` first.
    // - The time of a stage is the `t` it is given. `time_fraction` is the
    //   fraction of the part, not of the time step.
    // - A stage with `commit` can end within a time step. An element that
    //   keeps values of several grid points (a history) is told by
    //   `begin_part` whether the part ends at a grid point.
    // - A part can be solved and then discarded: the solver calls `save`
    //   before a part whose stages commit before the last one, and `restore`
    //   when it discards it. `advance` of a stage without `commit` must
    //   leave nothing that a later solution from the same start depends on,
    //   except the derivative of the previous stage (which a first stage
    //   with c = 0 does not read). When an element keeps what every stage
    //   leaves (the history of a travelling-wave line, which answers
    //   `decoupled_ends`), `save` is called before every part that can be
    //   discarded.

    /// Makes the element ready for the stage coefficient `alpha` of a part
    /// of a split step, which is not among `stages.alphas()`. Called before
    /// every use of such a coefficient; only the last one prepared is in use
    /// (besides those of `prepare`). An error says why the element cannot be
    /// solved with it.
    fn prepare_alpha(&mut self, _alpha: f64) -> Result<(), String> {
        Ok(())
    }
    /// Called before the stages of every part [t_start, t_end] of a split
    /// step, and before the trial solution that settles the diode states at
    /// its start. `ends_at_grid_point` is false for a part that ends at a
    /// switching instant within the step: what its last stage commits does
    /// not belong to a grid point. The last part of a step ends at the grid
    /// point. Not called for a step that is solved whole: an element that
    /// keeps what it was told forgets it when a part has ended at the grid
    /// point.
    fn begin_part(&mut self, _t_start: f64, _t_end: f64, _ends_at_grid_point: bool) {}
    /// Called for every element when a switching action of any element has
    /// taken effect at the present time (a grid point after its output, or
    /// an instant within a step at which a part has ended), before the
    /// solutions that follow it. An element with a history keeps the values
    /// before and after the action apart. Not called at t = 0, where the
    /// solution at t = 0+ is the one after the actions.
    fn after_action(&mut self) {}
    /// In place of `after_action` for an element with `decoupled_ends`:
    /// `ends[e]` is true when the action took effect among the elements
    /// that end `e` is joined to without a travelling-wave line between
    /// (its zone, `netlist::Netlist::zones`), however the circuit is divided
    /// for the solution. A line marks the value just after the action in
    /// the history of those ends only.
    fn after_action_at_ends(&mut self, ends: [bool; 2]) {
        if ends[0] || ends[1] {
            self.after_action();
        }
    }
    /// The times at which the element acts on its own (`pre_step` pushes an
    /// action): a switch closing at a given time, the step of a source.
    /// Fixed for the run. The solver ends a part at each of them and calls
    /// `pre_step` there.
    fn action_times(&self) -> Vec<f64> {
        Vec::new()
    }
    /// The times, in ascending order, at which the slope of the waveform of a
    /// source jumps. No action, but with switching instants within steps the
    /// solver ends a part there too, so that no stage formula is laid across
    /// the corner; of too many in one step it takes the sharp ones
    /// (`sim::split::scheduled_times`). Under the trapezoidal rule the steps
    /// after each of them take other stages (`sim::corners`). Fixed for the
    /// run.
    fn corners(&self) -> Vec<Corner> {
        Vec::new()
    }
    /// The time up to which the source of the element is the one of the
    /// steady state a run starts from (a surge that sets in later). Fixed for
    /// the run; the comparison with the steady state ends there. A source
    /// that acts (`action_times`, `pre_step`) ends it by its action.
    fn steady_until(&self) -> f64 {
        f64::INFINITY
    }
    /// True when `read_signals` with these signals would switch the element.
    /// The solver looks for the instant within a step from which this holds,
    /// with the signals previewed at times within the step. Any element that
    /// overrides this method must also override `preview_signals`.
    fn would_switch(&self, _signals: &[f64]) -> bool {
        false
    }
    /// Appends the control signal indices read by `would_switch` (and by
    /// `read_signals` when `would_switch` returns `true`) to `out`. Returns
    /// `false` if the element cannot enumerate every signal index it may read
    /// during within-step preview, in which case the solver falls back to
    /// previewing all control blocks.
    fn preview_signals(&self, _out: &mut Vec<usize>) -> bool {
        true
    }
    /// Number of zero-crossing functions of the element: quantities whose
    /// change of sign changes its state (the current of a conducting diode,
    /// the voltage of a blocking one, the current of a contact that waits
    /// for a current zero). Fixed for the run; `event_functions` and
    /// `take_event` are only called when it is not 0.
    fn event_count(&self) -> usize {
        0
    }
    /// True when at least one zero-crossing function of the element can
    /// currently cross zero (a diode, a gap, or a contact actively waiting
    /// for a current or voltage zero). When false, every entry of
    /// `event_functions` is infinity until an action or state change.
    fn watching_events(&self) -> bool {
        self.event_count() > 0
    }
    /// True when `watching_events` remains true unconditionally throughout
    /// the run without waiting for a specific command (such as a diode,
    /// thyristor, or spark gap). Fixed for the run.
    fn always_watching_events(&self) -> bool {
        self.event_count() > 0
    }
    /// Writes for every zero-crossing function its value in the solution `x`
    /// and its threshold: `g[k] = [value, threshold]`. The value is positive
    /// while the present state holds, in any unit; the state is contradicted
    /// when the value is below -threshold. A function that cannot change
    /// the state now (a contact that is not waiting) has the value infinity.
    /// The solver asks at the start of a part, after its first stage and at
    /// its end, and places the instant of the change where the value crosses
    /// zero, by linear interpolation between these.
    fn event_functions(&self, _x: &[f64], _tol: &Tolerance, _g: &mut [[f64; 2]]) {}
    /// Makes the change of state of zero-crossing function `k`, after the
    /// solver has brought the circuit to the instant of the crossing. A
    /// change that is a switching action with its own event is pushed to
    /// `actions`; a diode only changes its state.
    fn take_event(&mut self, _k: usize, _actions: &mut Vec<(String, SwitchAction)>) {}
    /// For a diode or controlled switch whose model leaves a resistance to
    /// its default: what it blocked and carried in the run so far (for
    /// warning W271).
    fn default_stress(&self) -> Option<DefaultStress> {
        None
    }
    /// For an element that limits the value of its signal (a controlled
    /// resistor, inductor or capacitor): how often the signal was outside the limits (warning W272).
    fn limited_signal(&self) -> Option<LimitedSignal> {
        None
    }
    /// For a load whose active power is a signal: the number of grid points
    /// at which the signal was below 0 and the power taken as 0 (warning
    /// W310).
    fn negative_power_points(&self) -> u64 {
        0
    }
    /// For a load that measures its frequency: the number of grid points at
    /// which the deviation was held at the largest one (in the summary).
    fn frequency_limited_points(&self) -> Option<u64> {
        None
    }
    /// True for an element that needs the present time before its states
    /// change at a grid point or an instant within a step (`set_time`). Fixed
    /// for the run.
    fn needs_time(&self) -> bool {
        false
    }
    /// The time of the grid point or of the instant within a step at which
    /// the solver is about to change states (`flip`, `take_event`) and
    /// check them (`inconsistent`, `event_functions`). Only called for an
    /// element that `needs_time`.
    fn set_time(&mut self, _t: f64) {}
    /// For an element whose state follows from the solution (a diode): true
    /// when the solution `x` at the end of a step contradicts the state.
    fn inconsistent(&self, _x: &[f64], _tol: &Tolerance) -> bool {
        false
    }
    /// At a grid point `t` at which the states are checked against the
    /// solution `x`, before a contradicted state changes: a diode or
    /// thyristor notes whether only the rounding part of its voltage
    /// threshold holds it blocking, a gap whether that alone keeps it open or
    /// conducting (`RoundingWatch`, W274).
    fn note_rounding_hold(&mut self, _t: f64, _x: &[f64], _tol: &Tolerance) {}
    /// The terminals of an element whose state follows from the voltage between
    /// them (`parts::measured_rounding`).
    fn terminals(&self) -> Option<(Node, Node)> {
        None
    }
    /// `note_rounding_hold` in a trial solution `x` after an action at `t`, in
    /// which the states hold: a gap can be beyond its sparkover voltage there
    /// alone.
    fn note_trial_hold(&mut self, _t: f64, _x: &[f64], _tol: &Tolerance) {}
    /// Its ends, and how it holds the voltage between them where a switch acts
    /// (`sim::snubbers::snubbers`).
    fn holds(&self) -> Option<(Node, Node, Hold)> {
        None
    }
    /// What `note_rounding_hold` found: the first run of grid points at
    /// which the element was held, if one was long enough.
    fn rounding_hold(&self) -> Option<RoundingHold> {
        None
    }
    /// Changes the state of such an element.
    fn flip(&mut self) {}
    /// Conducting or not, for elements with two states.
    fn conducting(&self) -> Option<bool> {
        None
    }
    /// The direction in which a conducting element of two states conducts,
    /// +1 or -1. A diode conducts one way; a gap the way of its sparkover,
    /// and a gap that clears and sparks over the other way at one instant
    /// has changed its state (an open and a close).
    fn direction(&self) -> i8 {
        1
    }
    /// True for an element of two states whose closing discharges the
    /// capacitances beside it at once (a gap at its sparkover voltage): the
    /// solver follows a closing with backward Euler for a time step or more
    /// (see `Simulator::damping`).
    fn damps_after_closing(&self) -> bool {
        false
    }
    /// True for a blocking thyristor that a forward voltage would turn on: it
    /// conducts on, also when that voltage is over at once.
    fn may_fire(&self) -> bool {
        false
    }
    /// True for a conducting thyristor whose gate is off: once its current has come to
    /// zero, it stays off, unless a forward voltage returns within the turn-off time
    /// that starts then. (A turn-off time that runs since an earlier end of its current
    /// says nothing: a trial step can have started it.)
    fn may_go_out(&self) -> bool {
        false
    }
    /// The current of a thyristor with a turn-off time that was opened at the
    /// present instant comes to zero only at `t`: the turn-off time counts from then.
    fn stopped_at(&mut self, _t: f64) {}
    /// A reversal of its current that began at `t` and lasted for less than
    /// `sim::switching::SHORT_REVERSAL_S` put the thyristor out (W278). As the state
    /// itself, the count is no part of what `save` stores: the states are settled
    /// at an instant, before the part of the step that can be discarded.
    fn note_short_reversal(&mut self, _t: f64) {}
    /// The element conducts from the instant `t` on: where it had gone out at the same
    /// instant (a thyristor within its turn-off time), it has not switched, and
    /// what `note_short_reversal` counted there is taken back.
    fn closed_again(&mut self, _t: f64) {}
    /// True for a thyristor for which `reversal_over` can find a reversal to report
    /// (W278): one whose turn-off time is shorter than all of them. Fixed for the run.
    fn measures_reversals(&self) -> bool {
        false
    }
    /// Told after every part of a step that is kept, from `ta` to `te` and with the
    /// solution `x` at its end, in the order of time and only with switching instants
    /// placed within the steps. A forward voltage above `forward_v` is one. A part at whose end
    /// `awaits_reversal` is false may be left out.
    ///
    /// Once after a thyristor went out: the instant at which it did, and how long
    /// its voltage was in reverse from the zero of its current on, when a forward
    /// voltage is back about `sim::SHORT_REVERSAL_S` after that at the latest.
    fn reversal_over(
        &mut self,
        _ta: f64,
        _te: f64,
        _x: &[f64],
        _forward_v: f64,
    ) -> Option<(f64, f64)> {
        None
    }
    /// `reversal_over` has something to do when it is told of the next part: the thyristor
    /// measures a reversal, or it went out or began to conduct since the last part.
    fn awaits_reversal(&self) -> bool {
        false
    }
    /// What `note_short_reversal` counted.
    fn short_reversals(&self) -> ShortReversals {
        ShortReversals::default()
    }
    /// The turn-off time of a thyristor; 0 without one.
    fn turn_off_time(&self) -> f64 {
        0.0
    }
    /// The voltage across a thyristor or an element that `damps_after_closing`, in the
    /// solution `x`; the solver follows its change after the closing.
    fn gap_voltage(&self, _x: &[f64]) -> f64 {
        0.0
    }
    /// `None` but for an open gap. There when its voltage reaches the sparkover
    /// voltage, on straight lines through the ends of the last completed step
    /// (at -1 and 0) and the solution `x` (at 1): of two gaps beyond it, the one
    /// with the smaller value comes first.
    fn sparkover_instant(&self, _x: &[f64]) -> Option<f64> {
        None
    }
    /// Gives a conducting gap its direction again.
    fn turn(&mut self, _direction: i8) {}
    /// The sparkover voltage of an element that `damps_after_closing`, in
    /// volt (> 0): the voltage from which the solver follows the fall after
    /// the closing.
    fn sparkover_voltage(&self) -> f64 {
        0.0
    }
    /// Adds the admittance of the element at angular frequency `omega` to a
    /// phasor solution. The default passes the real stamp on, which is right
    /// for elements without states (their stamp does not use `alpha`).
    fn stamp_phasor(&self, _omega: f64, m: &mut dyn Stamp<Complex64>) {
        self.stamp(f64::NAN, &mut RealPart(m));
    }
    /// Adds the phasors of the sources of the element at `omega` (rms,
    /// cosine reference).
    fn rhs_phasor(&self, _omega: f64, _b: &mut [Complex64]) {}
    /// Phasor of current `k` in the phasor solution `x`.
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64;
    /// True for an element whose current in the steady state is no linear
    /// function of its voltages (a load of constant power). Only these
    /// elements are asked by `update_phasor`. The answer is fixed for the
    /// run.
    fn has_phasor_operating_point(&self) -> bool {
        false
    }
    /// Compares the phasor stamp and sources with the phasor solution `x`
    /// of the steady state and moves them when they disagree, as
    /// `update_operating_point` does for a stage. A frequency scan does not
    /// ask: it takes the element as it is built.
    fn update_phasor(&mut self, _omega: f64, _x: &[Complex64]) -> OperatingPoint {
        OperatingPoint::Consistent
    }
    /// Sets the state at t = 0 to the steady state of the phasor solution
    /// `x`: x(0) = sqrt(2) Re(X).
    fn init_from_phasor(&mut self, _omega: f64, _x: &[Complex64]) {}
    /// Sets the states of the element to 0 after the steady state
    /// (`"initialization": "zero_state"`, format 0.19): the currents of its
    /// inductances and the voltages of its capacitances, with their
    /// derivatives of the previous stage. What it measures (the voltage of
    /// its terminals) stays on the steady state.
    fn zero_state(&mut self) {}
    /// Of a synchronous machine that starts from its operating point
    /// (`"initialization": "operating_point"`): the largest difference of a
    /// stator current of the phasor solution to that of the operating point,
    /// per unit of the rated current.
    fn operating_point_departure(&self) -> Option<f64> {
        None
    }
    /// A warning when the steady state that `init_from_phasor` received is
    /// not one the element's phasor stamp describes: a nonlinear element
    /// whose steady state leaves the segment through the origin. Asked once,
    /// after `init_from_phasor`.
    fn steady_state_warning(&self) -> Option<Diagnostic> {
        None
    }
    /// A warning about the run as a whole, asked once at its end: a
    /// saturated machine that went beyond its open-circuit curve (W282).
    fn run_warning(&self) -> Option<Diagnostic> {
        None
    }
    /// The error of an element whose operating point of the steady state
    /// does not exist, asked once after the phasor solution has settled: an
    /// induction machine whose load torque no slip meets (E331).
    fn phasor_failure(&self) -> Option<crate::sim::SimError> {
        None
    }
    /// True for an induction machine, whose steady state the phasor
    /// solution finds by iterating on its slip.
    fn iterates_slip(&self) -> bool {
        false
    }

    // The dc solution of the steady-state initialization (format 0.16 on,
    // `sim/steady.rs`): only the elements of the dc part are asked. It is
    // the solution at zero frequency of the dc sources, which the phasor
    // solution adds its sines to.

    /// The branch from a to b without resistance that the element is there,
    /// in its present state.
    fn dc_branch(&self) -> Option<(Node, Node, DcBranch)> {
        None
    }
    /// For an element that relates nodes without connecting them (a
    /// dependent source): its ports. `None` when the entries of `stamp_dc`
    /// connect what they relate.
    fn separate_ports(&self) -> Option<Vec<Port>> {
        None
    }
    /// For a dependent source: what it reads and what it drives. The
    /// departure of its output from the dc solution is relative to at least
    /// a fraction of what the read side gives there (`sim/steady.rs`).
    fn drive(&self) -> Option<Drive> {
        None
    }
    /// For a capacitor: its nodes, which no direct current joins but which
    /// move together, and its capacitance in farad (that at t = 0).
    fn dc_open(&self) -> Option<(Node, Node, f64)> {
        None
    }
    /// For a dependent source of voltage (`vcvs`, `ccvs`): the nodes of its
    /// output, a branch without resistance whose voltage the solution
    /// decides.
    fn dc_output(&self) -> Option<(Node, Node)> {
        None
    }
    /// Adds the element at zero frequency. The default passes the real
    /// stamp on, which is right for elements without states (their stamp
    /// does not use `alpha`).
    fn stamp_dc(&self, m: &mut dyn Stamp) {
        self.stamp(f64::NAN, m);
    }
    /// Adds the dc sources of the element (its value at t = 0).
    fn rhs_dc(&self, _b: &mut dyn AddTo<f64>) {}
    /// What `rhs_dc` leaves out by rounding.
    fn rhs_dc_rounding(&self, _b: &mut dyn AddTo<f64>) {}
    /// Compares the operating point (the segment of a characteristic, the
    /// state of a diode, the linearization of a constant power) with the dc
    /// solution `x` and moves it when they disagree, as
    /// `update_operating_point` does.
    fn update_dc(&mut self, _x: &[f64], _tol: &Tolerance) -> OperatingPoint {
        OperatingPoint::Consistent
    }
    /// Starts the iteration of the operating points again, after it did not
    /// settle: a diode conducting, a converter at its rated dc voltage, a
    /// nonlinear resistor in the segment of the origin.
    fn restart_dc(&mut self) {}
    /// What the iteration of the dc solution moves in the element, so that
    /// another attempt can begin from the same place (`set_dc_state`).
    fn dc_state(&self) -> DcState {
        DcState::None
    }
    /// Returns to a state that `dc_state` gave.
    fn set_dc_state(&mut self, _state: &DcState) {}
    /// For the dc side of a converter: its constant power.
    fn dc_side(&self) -> Option<DcSide> {
        None
    }
    /// For the dc side of a converter and an independent source of current: the
    /// part of its power or current that it takes in the dc solution, 1 but in
    /// `Simulator::dc_search`.
    fn dc_share(&mut self) -> Option<&mut f64> {
        None
    }
    /// For a diode: true when the sine of the phasor solution `ac`, which was
    /// solved with the diode blocking, and the dc solution `x` together do not
    /// keep it blocking through the whole period.
    fn sine_switches(&self, _ac: &[Complex64], _x: &[f64], _tol: &Tolerance) -> bool {
        false
    }
    /// Adds the dc solution `x` to the state at t = 0 that
    /// `init_from_phasor` set.
    fn init_from_dc(&mut self, _x: &[f64]) {}
    /// For a `DcBranch::Inductance`: adds its current in the dc solution to
    /// the state at t = 0 that `init_from_phasor` set.
    fn add_dc_current(&mut self, _i: f64) {}
    /// For the dc side of a converter: takes the power its sources deliver
    /// in the phasor solution `x` of its part, which it draws from its dc
    /// nodes.
    fn take_dc_power(&mut self, _x: &[Complex64]) {}
    /// For the dc side of a converter whose power it cannot draw at any
    /// voltage (the error of the dc solution): the power in watt.
    fn dc_power(&self) -> Option<f64> {
        None
    }
    /// A warning about the operating point of the dc solution `x` (the dc
    /// side of a converter at a voltage that does not let its source reach
    /// the voltage it needs).
    fn dc_warning(&self, _x: &[f64]) -> Option<Diagnostic> {
        None
    }
    /// For an element with a delay between two ends (a travelling-wave
    /// line): the unknowns of the nodes of each end. Such an element has no
    /// matrix entry between the two sets, and what one end reads of the
    /// other is at least one time step old, so parts of a circuit that only
    /// such elements join can be solved independently of each other within
    /// a time step (`sim/parts.rs`). When its ends lie in different parts,
    /// the element is a link: it is built with its nodes numbered from 0,
    /// `rhs` is given a buffer of that many entries, from which the parts
    /// take their currents, and `current` and `advance` (and their phasor
    /// counterparts) are given the node voltages in the same order. What
    /// the solver relies on:
    ///
    /// - no unknowns (`aux_count`), no operating point and no switching
    ///   state of its own, and a `stamp` that depends on `alpha` only;
    /// - in a step that no switching action precedes and that is not split,
    ///   `rhs` of every stage follows from the solutions up to the start of
    ///   the step: the solver asks for all of them before it advances any
    ///   stage, and again for the next step right after `advance` of the
    ///   last stage. After an action (`after_action`), and in the parts of a
    ///   split step, it asks stage by stage, each after `advance` of the
    ///   stage before.
    fn decoupled_ends(&self) -> Option<[Vec<usize>; 2]> {
        None
    }
    /// For an element with `decoupled_ends` whose two ends can be solved
    /// apart (`LinkEnds`).
    fn link_ends(&mut self) -> Option<&mut dyn LinkEnds> {
        None
    }
    fn link_ends_ref(&self) -> Option<&dyn LinkEnds> {
        None
    }
}

/// A link (an element with `decoupled_ends` between two parts) whose ends
/// the parts solve apart: each part takes its own switching instants within
/// a step (`sim/each.rs`), so the two ends are solved at different places in
/// the step. The ends are numbered 0 and 1 as in `decoupled_ends`; `x` and
/// `b` are the buffers of the ports of the link, of which only the nodes of
/// the end are read or written.
///
/// What the solver relies on, besides what `decoupled_ends` says: with
/// `apart`, everything an end reads in a step (`EndView::rhs`,
/// `EndView::advance`) follows from the solutions of both ends up to the
/// start of the step, whatever the places at which either end is solved
/// within it; an end reads the other as it was at the start of the step.
pub trait LinkEnds {
    /// True when the ends can be solved apart (every travel time longer
    /// than one step). Asked after `prepare`.
    fn apart(&self) -> bool;
    /// Minimum travel time across all modes, in whole time steps.
    fn min_travel_steps(&self) -> u64 {
        1
    }
    /// Maximum number of consecutive steps (`>= 1`) that the two ends can
    /// solve independently from their snapshots at the start of a chunk once
    /// `both_ends_locked` is true.
    fn max_chunk_steps(&self) -> u64 {
        1
    }
    /// Extends the retained history length by `extra` steps so multi-step
    /// chunks keep all samples needed for delayed reads and incremental
    /// publishing.
    fn extend_keep(&mut self, _extra: u64) {}
    /// True once both ends are locked past `LOCK_ACTIONS` so neither end can
    /// change its interpolation mode within a chunk.
    fn both_ends_locked(&self) -> bool {
        false
    }
    /// From now on the ends may be solved apart: called after `prepare` and
    /// before the solution at t = 0+. The operations of `Element` still act
    /// on both ends at once, at the same places.
    fn split(&mut self);
    /// The two ends for one step, at whose start they both are: each
    /// solved on its own (`EndView`), reading the other as it was at the
    /// start of the step. When an end has solved the step, `EndView::publish`
    /// gives it to the other end for the next.
    fn ends_apart(&mut self) -> [EndView<'_>; 2];
    /// Current `k` (as `Element::current`) at the grid point its end reached
    /// last.
    fn current_at_grid(&self, k: usize) -> f64;
    /// What `EndView` does, one end at a time, for parts solved one after
    /// the other on one thread: the end reads the other end's own history,
    /// as it was at the start of the step (what the copies of `ends_apart`
    /// hold), with no copy.
    fn rhs_end(&mut self, end: usize, stage: &Stage, b: &mut [f64]);
    fn advance_end(&mut self, end: usize, stage: &Stage, x: &[f64]);
    fn begin_part_end(&mut self, end: usize, t_start: f64, t_end: f64, ends_at_grid_point: bool);
    fn after_action_end(&mut self, end: usize);
    fn save_end(&mut self, end: usize);
    fn restore_end(&mut self, end: usize);
}

/// `share` of the change from `from` to `to`, added to `from`.
#[inline]
pub(crate) fn part_way(from: f64, to: f64, share: f64) -> f64 {
    from + share * (to - from)
}

/// `part_way` for each of the states `to`.
pub(crate) fn all_part_way(from: &[f64], to: &mut [f64], share: f64) {
    for (y, &y0) in to.iter_mut().zip(from) {
        *y = part_way(y0, *y, share);
    }
}

/// Value at t = 0 of the waveform with rms phasor `x` (cosine reference).
#[inline]
pub(crate) fn instant(x: Complex64) -> f64 {
    std::f64::consts::SQRT_2 * x.re
}

#[inline]
pub(crate) fn phasor(x: &[Complex64], n: Node) -> Complex64 {
    n.map_or(Complex64::ZERO, |i| x[i])
}

#[inline]
pub(crate) fn volt(x: &[f64], n: Node) -> f64 {
    n.map_or(0.0, |i| x[i])
}

#[inline]
pub(crate) fn add<T: Scalar>(m: &mut dyn Stamp<T>, row: Node, col: Node, v: T) {
    if let (Some(i), Some(j)) = (row, col) {
        m.add(i, j, v);
    }
}

#[inline]
pub(crate) fn stamp_conductance<T: Scalar>(m: &mut dyn Stamp<T>, a: Node, b: Node, g: T) {
    add(m, a, a, g);
    add(m, b, b, g);
    add(m, a, b, -g);
    add(m, b, a, -g);
}

/// Stamps the conductance matrix `g` (n x n) of n branches between the nodes
/// `a[k]` and `b[k]`: i = g (v_a - v_b).
pub(crate) fn stamp_conductance_matrix<T: Scalar, const M: usize>(
    m: &mut dyn Stamp<T>,
    a: &[Node],
    b: &[Node],
    g: &[[T; M]; M],
    n: usize,
) {
    for j in 0..n {
        for k in 0..n {
            let v = g[j][k];
            if v != T::ZERO {
                add(m, a[j], a[k], v);
                add(m, b[j], b[k], v);
                add(m, a[j], b[k], -v);
                add(m, b[j], a[k], -v);
            }
        }
    }
}

/// A known current `i` flowing from `a` to `b` through an element.
#[inline]
pub(crate) fn inject<T: Scalar, B: AddTo<T> + ?Sized>(rhs: &mut B, a: Node, b: Node, i: T) {
    if let Some(k) = a {
        rhs.take_from(k, i);
    }
    if let Some(k) = b {
        rhs.add_to(k, i);
    }
}

/// Phasor branch currents y (v_a - v_b) of n coupled branches.
pub(crate) fn matrix_currents<const M: usize>(
    y: &[[Complex64; M]; M],
    a: &[Node; M],
    b: &[Node; M],
    n: usize,
    x: &[Complex64],
) -> [Complex64; M] {
    let mut v = [Complex64::ZERO; M];
    for k in 0..n {
        v[k] = phasor(x, a[k]) - phasor(x, b[k]);
    }
    let mut i = [Complex64::ZERO; M];
    for k in 0..n {
        i[k] = (0..n).fold(Complex64::ZERO, |s, j| s + y[k][j] * v[j]);
    }
    i
}

/// Couples the branch-current unknown `k` into the node equations and puts
/// V(a) - V(b) into row `k`.
pub(crate) fn stamp_branch_current(
    m: &mut dyn Stamp,
    a: Node,
    b: Node,
    k: usize,
    voltage_row: bool,
) {
    if let Some(i) = a {
        m.add(i, k, 1.0);
        if voltage_row {
            m.add(k, i, 1.0);
        }
    }
    if let Some(j) = b {
        m.add(j, k, -1.0);
        if voltage_row {
            m.add(k, j, -1.0);
        }
    }
}

pub(crate) const PHASE_NAMES: [&str; 3] = ["a", "b", "c"];

/// V(a[k]) - V(b[k]) of the first n branches in the solution `x`.
#[inline]
pub(crate) fn branch_voltages<const M: usize>(
    x: &[f64],
    a: &[Node; M],
    b: &[Node; M],
    n: usize,
) -> [f64; M] {
    let mut v = [0.0; M];
    for (k, vk) in v.iter_mut().enumerate().take(n) {
        *vk = volt(x, a[k]) - volt(x, b[k]);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tol(rounding: f64) -> Tolerance {
        Tolerance {
            voltage: 0.1,
            current: 1e-3,
            rounding,
        }
    }

    #[test]
    fn the_threshold_of_an_element_scales_the_rounding_by_its_own_potentials() {
        // Without the rounding part, every element has the threshold of the run.
        assert_eq!(tol(0.0).voltage_between(1e6, -1e6), 0.1);
        // With it, the larger potential of the two terminals counts, not the
        // largest voltage of the circuit; below the threshold of the run it
        // does not count.
        assert_eq!(tol(1e-3).voltage_between(-500.0, 200.0), 0.5);
        assert_eq!(tol(1e-3).voltage_between(20.0, -50.0), 0.1);
    }

    #[test]
    fn a_hold_is_counted_in_grid_points_in_a_row() {
        let t = tol(1e-3);
        let mut w = RoundingWatch::default();
        // 1 V forward at terminals of 1000 V: threshold 1 V, held.
        let held = |w: &mut RoundingWatch, k: u32| w.note(k as f64 * 1e-5, true, 1000.0, 999.0, &t);
        for k in 1..HOLD_GRID_POINTS {
            held(&mut w, k);
        }
        assert_eq!(w.hold(), None);
        // A forward voltage above the rounding ends the run of grid points.
        w.note(1e-5 * HOLD_GRID_POINTS as f64, true, 1000.0, 998.0, &t);
        // A thyristor that its gate does not fire is not held by the rounding.
        w.note(
            1e-5 * (HOLD_GRID_POINTS + 1) as f64,
            false,
            1000.0,
            999.0,
            &t,
        );
        let start = HOLD_GRID_POINTS + 2;
        for k in start..start + HOLD_GRID_POINTS {
            held(&mut w, k);
            // A grid point solved again counts once.
            held(&mut w, k);
        }
        let h = w.hold().expect("held");
        assert_eq!(h.time_s, start as f64 * 1e-5);
        assert_eq!(h.grid_points, u64::from(2 * HOLD_GRID_POINTS - 1));
        assert_eq!((h.voltage_v, h.base_v, h.threshold_v), (1.0, 0.1, 1.0));
        assert_eq!(h.potential_v, 1000.0);
        // Later grid points add to the count, not to the first run.
        held(&mut w, 3 * HOLD_GRID_POINTS);
        let later = w.hold().unwrap();
        assert_eq!(later.time_s, h.time_s);
        assert_eq!(later.grid_points, h.grid_points + 1);
    }

    /// 1000 V at the terminals, 1 V of it rounding, a sparkover voltage of 100 V.
    fn seen(w: &mut RoundingWatch, k: u32, direction: i8, trial: bool, volts: f64) {
        let gap = GapSeen {
            direction,
            sparkover_v: 100.0,
            terminals: (1000.0, 1000.0 - volts),
            trial,
        };
        w.note_gap(k as f64 * 1e-5, gap, &tol(1e-3));
    }

    #[test]
    fn a_gap_that_rounding_holds_open_is_reported_when_its_voltage_falls() {
        let mut w = RoundingWatch::default();
        // At the slope of a wave the gap sparks over a step late: no report.
        seen(&mut w, 1, 0, false, 100.5);
        seen(&mut w, 2, 1, false, 5.0);
        assert_eq!(w.gap_hold(), None);
        // Within the threshold of the run nothing hides a sparkover.
        seen(&mut w, 3, 0, false, 100.05);
        assert_eq!(w.gap_hold(), None);
        // Beyond it for one grid point, then below again: missed.
        seen(&mut w, 4, 0, false, -100.5);
        assert!(w.gap_hold().is_some(), "also at the end of the run");
        // The grid point solved again counts once.
        seen(&mut w, 4, 0, false, -100.5);
        seen(&mut w, 5, 0, false, 90.0);
        let h = w.gap_hold().expect("held");
        assert_eq!((h.time_s, h.voltage_v), (4.0 * 1e-5, 100.5));
        assert_eq!(
            (h.base_v, h.threshold_v, h.potential_v),
            (0.1, 1.1005, 1100.5)
        );
        assert_eq!((h.held, h.grid_points), (Held::Open(100.0), 2));
    }

    #[test]
    fn a_gap_that_rounding_holds_open_in_a_trial_alone_is_reported() {
        let mut w = RoundingWatch::default();
        // The trials at an action come after its grid point; the last one, in
        // which the gap sparks over, takes the hold back.
        seen(&mut w, 1, 0, false, 50.0);
        seen(&mut w, 1, 0, true, 100.5);
        seen(&mut w, 1, 1, true, 5.0);
        seen(&mut w, 2, 1, false, 5.0);
        assert_eq!(w.gap_hold(), None);
        // A trial below the sparkover voltage does not take back one above it.
        seen(&mut w, 3, 0, true, 100.5);
        seen(&mut w, 3, 0, true, 50.0);
        seen(&mut w, 4, 0, false, 50.0);
        assert_eq!(w.gap_hold().expect("held").time_s, 3.0 * 1e-5);
        // The trials of an instant count once.
        let mut w = RoundingWatch::default();
        seen(&mut w, 3, 0, true, 100.5);
        seen(&mut w, 3, 0, true, 100.6);
        assert_eq!(w.gap_hold().expect("held").grid_points, 1);
        // One below does not say that the sparkover was missed: a later one can find it.
        let mut w = RoundingWatch::default();
        seen(&mut w, 3, 0, true, 100.5);
        seen(&mut w, 3, 0, true, 50.0);
        seen(&mut w, 3, 1, true, 5.0);
        seen(&mut w, 4, 1, false, 5.0);
        assert_eq!(w.gap_hold(), None);
    }

    #[test]
    fn a_gap_that_rounding_holds_open_for_long_is_reported() {
        let mut w = RoundingWatch::default();
        for k in 1..=HOLD_GRID_POINTS {
            seen(&mut w, k, 0, false, 100.5);
        }
        // It is reported although it sparks over in the end.
        seen(&mut w, 100, 1, false, 5.0);
        assert!(w.gap_hold().is_some());
    }

    #[test]
    fn a_gap_that_rounding_keeps_conducting_at_a_grid_point_is_reported() {
        for direction in [1, -1] {
            let volts = |forward: f64| f64::from(direction) * forward;
            let mut w = RoundingWatch::default();
            // Forward, within the threshold of the run, and in a trial.
            seen(&mut w, 1, direction, false, volts(0.5));
            seen(&mut w, 2, direction, false, volts(-0.05));
            seen(&mut w, 2, direction, true, volts(-0.5));
            // Beyond the rounding it clears at this very grid point.
            seen(&mut w, 3, direction, false, volts(-1.5));
            assert_eq!(w.gap_hold(), None);
            seen(&mut w, 4, direction, false, volts(-0.5));
            seen(&mut w, 5, 0, false, volts(-1.5));
            let h = w.gap_hold().expect("held");
            assert_eq!(
                (h.held, h.time_s, h.voltage_v),
                (Held::Conducting, 4.0 * 1e-5, 0.5)
            );
            assert_eq!(h.grid_points, 1);
            // Also where the voltage turns forward again before it clears.
            let mut w = RoundingWatch::default();
            seen(&mut w, 1, direction, false, volts(-0.5));
            seen(&mut w, 2, direction, false, volts(0.5));
            assert_eq!(w.gap_hold().expect("held").time_s, 1e-5);
        }
    }
}
