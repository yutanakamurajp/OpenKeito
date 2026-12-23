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
mod nonlinear;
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

use crate::linalg::{Complex64, RealPart, Scalar, Stamp};
use crate::sim::Stages;

/// Index of a node voltage among the unknowns; `None` is the reference node.
pub type Node = Option<usize>;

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
    /// of the terminals of an element (1e-14 times the condition estimate
    /// when that is above 1e-6, otherwise 0): see `voltage_between`.
    pub rounding: f64,
}

/// Grid points in a row at which the rounding part of its voltage threshold
/// must hold a diode or thyristor blocking before W274 reports it.
pub const HOLD_GRID_POINTS: u32 = 10;

/// A diode or a fired thyristor that the rounding part of its voltage
/// threshold held blocking (W274, #309): its forward voltage was above the
/// threshold of every element (`Tolerance::voltage`) but not above the
/// rounding of the potentials of its terminals
/// (`Tolerance::voltage_between`), at `HOLD_GRID_POINTS` grid points in a row
/// or more.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundingHold {
    /// The first grid point of the first such run of grid points.
    pub time_s: f64,
    /// At the grid point where that run reached `HOLD_GRID_POINTS`: the
    /// forward voltage, the two thresholds, the larger terminal potential
    /// and the condition estimate.
    pub voltage_v: f64,
    pub base_v: f64,
    pub threshold_v: f64,
    pub potential_v: f64,
    pub condition: f64,
    /// Every grid point at which it was held, in runs of any length.
    pub grid_points: u64,
}

/// Counts the grid points in a row at which an element was held blocking by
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
}

impl Default for RoundingWatch {
    fn default() -> Self {
        RoundingWatch {
            streak: 0,
            start: 0.0,
            last: f64::NEG_INFINITY,
            grid_points: 0,
            first: None,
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
                time_s: self.start,
                voltage_v: v,
                base_v: tol.voltage,
                threshold_v: threshold,
                potential_v: va.abs().max(vb.abs()),
                condition: tol.rounding / 1e-14,
                grid_points: self.grid_points,
            });
        }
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

/// How often the signal of an element that limits it (a controlled
/// resistor, inductor or capacitor, the temperature of an electrolyzer stack) was outside its limits, in grid points (for warning W272).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LimitedSignal {
    pub below: u64,
    pub above: u64,
}

/// An element is `Send`: the parts of a divided circuit are solved on
/// several threads, each element by one thread at a time.
pub trait Element: Send {
    fn name(&self) -> &str;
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
    fn rhs(&self, _t: f64, _stage: &Stage, _b: &mut [f64]) {}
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
    /// asks again, until every element answers `Consistent` (or stops with
    /// E205 after `MAX_OPERATING_POINT_ITERATIONS` solutions). Called before
    /// `advance`, and also on solutions that are not kept (t = 0+, the trial
    /// solution that settles the diode states): the operating point is a
    /// guess for the next solution, not a state, so `save` and `restore`
    /// leave it alone. `structure` must cover the stamps of every operating
    /// point.
    fn update_operating_point(&mut self, _t: f64, _stage: &Stage, _x: &[f64]) -> OperatingPoint {
        OperatingPoint::Consistent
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
    /// Updates the element's state from the stage solution `x`.
    fn advance(&mut self, _stage: &Stage, _x: &[f64]) {}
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
    /// An unknown of the element when its own equations cannot be solved at
    /// angular frequency `omega` (its phasor stamp would not be finite).
    fn phasor_singular(&self, _omega: f64) -> Option<usize> {
        None
    }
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
    /// (`sim::split::scheduled_times`). Fixed for the run.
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
    /// threshold holds it blocking (`RoundingWatch`, W274).
    fn note_rounding_hold(&mut self, _t: f64, _x: &[f64], _tol: &Tolerance) {}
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
    /// The voltage across an element that `damps_after_closing`, in the
    /// solution `x`; the solver follows its change after the closing.
    fn gap_voltage(&self, _x: &[f64]) -> f64 {
        0.0
    }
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
    fn rhs_dc(&self, _b: &mut [f64]) {}
    /// Compares the operating point (the segment of a characteristic, the
    /// state of a diode, the linearization of a constant power) with the dc
    /// solution `x` and moves it when they disagree, as
    /// `update_operating_point` does.
    fn update_dc(&mut self, _x: &[f64], _tol: &Tolerance) -> OperatingPoint {
        OperatingPoint::Consistent
    }
    /// Starts the iteration of the operating points again, after it did not
    /// settle: a diode conducting, a converter at its rated dc voltage.
    fn restart_dc(&mut self) {}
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
pub(crate) fn inject<T: Scalar>(rhs: &mut [T], a: Node, b: Node, i: T) {
    if let Some(k) = a {
        rhs[k] = rhs[k] - i;
    }
    if let Some(k) = b {
        rhs[k] = rhs[k] + i;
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
}
