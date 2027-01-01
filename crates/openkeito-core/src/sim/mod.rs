//! The time loop: builds the circuit of a model and runs it.

mod accept;
mod alternation;
mod corners;
mod dc;
mod each;
mod error;
mod growth;
mod islands;
mod moved;
mod operating_point;
mod overshoot;
mod parts;
mod pool;
mod report;
mod segments;
mod snubbers;
mod split;
mod stages;
mod start;
mod steady;
mod switching;

use crate::clock::Stopwatch;
use std::collections::HashMap;

use openkeito_model::{self as model, Diagnostic, Method, Model, ValidatedModel};

use crate::PreparedModel;

use corners::{Corners, Follow, Kink};
pub use error::{Equations, SimError};
use islands::{alternation_ratios, Islands, Tried};
pub use moved::MovedInstantsReport;
pub use operating_point::MAX_OPERATING_POINT_ITERATIONS;
use overshoot::{Guard, Ladder, Look};
use parts::{
    eval_terms, solve_and_check, AfterParts, Counts, Entry, Layout, LinkGroup, Lu, Magnitudes,
    Outputs, PartError, PartGroup, PartLu, PartRun, Plain,
};
use pool::Pool;
use report::push_event;
pub use report::{
    ArtificialLineReport, Column, PartBalanceReport, PhasorValue, RunStats, SteadyStateReport,
    SwitchEvent, ThreadChoiceReport, ThreadDecision, ThreadSearch, Timing,
};
use segments::segments_of;
use stages::Damping;
pub use stages::Stages;
use stages::{Part, StepKind};
use steady::Steady;
use switching::gaps_last;
pub(crate) use switching::SHORT_REVERSAL_S;

use crate::control::{ControlError, Controls, MAX_LOOP_ITERATIONS};
use crate::element::{DefaultStress, Element, Stage, State, SwitchAction, Tolerance};
use crate::netlist::{self, ElementSignal, Term};

enum Probe {
    /// A linear combination of unknowns and element currents.
    Terms(Vec<Term>),
    /// A control signal, filled in when the row is written.
    Signal(usize),
}

/// The voltage above which a diode or controlled switch cannot be one
/// device: published data sheets of single thyristors, diodes and IGBTs end
/// at blocking voltages of 8.5 kV. Above it the element stands for a series
/// connection, for which the default resistances of one device are not meant
/// (W271).
pub const SINGLE_DEVICE_BLOCKING_VOLTAGE_V: f64 = 10e3;

/// Number of output rows buffered before flushing to the sink and reading the
/// output stopwatch once for the batch.
const OUTPUT_BATCH: usize = 256;

/// W296 reports a grid-forming converter at its current limit at any time
/// step within this time before the end of the run. Behind a short-circuit
/// ratio of 1.2, converters that went in and out of the limit to the end, 15 s
/// after faults of 0.5 to 2 s, were out of it for less than 0.31 s at a time
/// (`a_converter_that_loses_synchronism_after_a_fault_is_reported`). Those
/// that came back left it for good within 1.3 s of the clearing
/// (`after_a_long_fault_the_converter_leaves_its_limit_and_returns`); the
/// example `grid_forming.json` is last at its limit 0.85 s before its end, so
/// a window of a second would report it.
const GRID_FORMING_LIMIT_WINDOW_S: f64 = 0.5;

/// The damping after a sparkover (`Simulator::damping`) lasts at most this
/// many steps longer than its first step (`Simulator::extend_damping`). A
/// voltage that decays to zero by a factor below 2/3 a step (a discharge
/// time constant C/g below about 2.2 time steps, with nothing to hold the
/// voltage up) would otherwise keep it going to underflow, and keep the
/// whole circuit at first order. Eight passed the tests of
/// `gapped_arrester` and the cases of the sparkover at every position
/// within the step that were tried; the gaps that reach it are W263.
const MAX_DAMPING_EXTENSIONS: u32 = 8;

/// Below this part of its sparkover voltage the voltage of a gap no longer
/// extends the damping: what is left of the discharge is then of the order
/// of the tolerance of the states (1e-6 of the largest voltage), and a step
/// of the method takes the gap through zero by no more than that.
const DAMPING_FLOOR: f64 = 1e-6;

/// The largest voltage at t = 0+ over the one of a step that a solution by
/// sums may have (`Simulator::check_impulse`). In random circuits with ratios
/// above 1e8 the error of the run was at most 22 times 1.1e-16 of the ratio:
/// 2.4e-5 here. What the rounding of the first step of the trapezoidal rule
/// moves in the next has the same limit (`Simulator::check_first_step`):
/// `IMPULSE` times 1.1e-16, about 1e-6, of the largest voltage.
const IMPULSE: f64 = 1e10;

/// Whether the matrix of an element depends on the coefficient of the stage: so it is for
/// everything that integrates (an inductance, a capacitance, a machine), and for nothing else.
fn integrates(e: &dyn Element, stages: &Stages) -> bool {
    struct Entries(Vec<(usize, usize, f64)>);
    impl crate::linalg::Stamp for Entries {
        fn add(&mut self, row: usize, col: usize, value: f64) {
            self.0.push((row, col, value));
        }
    }
    // Two that every element is prepared for.
    let [one, _, two] = stages.alphas().map(|alpha| {
        let mut entries = Entries(Vec::new());
        e.stamp(alpha, &mut entries);
        entries.0
    });
    one != two
}

/// What the node voltages `x1` of the first of two `stages` move in the
/// solution of the second, each by its own size and added up without signs
/// (`Simulator::check_first_step`), and the solutions it took. `elements` have
/// saved their states before the first stage; `outside` is what the elements
/// outside the part add to the right-hand side of the second.
fn moved_by_rounding(
    factors: &crate::linalg::Factors<f64>,
    elements: &mut [Box<dyn Element>],
    stages: [&Stage; 2],
    t2: f64,
    outside: &[f64],
    x1: &mut [f64],
    is_voltage: &[bool],
) -> (Vec<f64>, u64) {
    /// The part of itself by which a voltage is moved: small enough for the
    /// elements that are not linear, and far above the rounding of the states.
    const MOVED: f64 = 1.0 / (1u64 << 20) as f64;
    let rhs = |elements: &[Box<dyn Element>]| {
        let mut b = outside.to_vec();
        for e in elements {
            e.rhs(t2, stages[1], &mut b);
        }
        b
    };
    let still = rhs(elements);
    let (mut sums, mut change) = (vec![0.0; x1.len()], vec![0.0; x1.len()]);
    let mut solves = 0;
    for k in 0..x1.len() {
        let v = x1[k];
        if !is_voltage[k] || v == 0.0 {
            continue;
        }
        x1[k] = v + MOVED * v;
        let scale = v / (x1[k] - v);
        for e in elements.iter_mut() {
            e.restore();
            e.save();
            e.advance(stages[0], x1);
        }
        x1[k] = v;
        let mut b = rhs(elements);
        for (b, still) in b.iter_mut().zip(&still) {
            *b = (*b - still) * scale;
        }
        factors.solve(&b, &mut change);
        solves += 1;
        for (sum, c) in sums.iter_mut().zip(&change) {
            *sum += c.abs();
        }
    }
    (sums, solves)
}

/// A gap that sparked over and is followed by `Simulator::damping`.
#[derive(Clone, Copy)]
pub(in crate::sim) struct DampWatch {
    /// Index of the element.
    pub element: usize,
    /// Voltage of the gap at the last grid point; the sparkover voltage
    /// before the first.
    pub last: f64,
    /// The steps by which the damping was extended for it.
    pub extensions: u32,
}

/// What the circuit that is the probe of a start (`Simulator::start_trial`)
/// keeps of its first two steps.
#[derive(Default)]
pub(in crate::sim) struct StartProbe {
    /// For every zone, the largest ratio of the alternation of a value of
    /// the first two steps to its smooth change (`alternation_ratios`), when
    /// they were solved.
    ratios: Option<Vec<f64>>,
    /// The parts that gave no solution: they are left as they are, and their
    /// islands are not judged by their values; the others are.
    failed: Vec<Unsolved>,
    /// The step that is solved, 1 or 2; 0 before them, at t = 0+, where what
    /// the start of a run does about an error (a wider interval, a shorter
    /// trial step) stays as in the run.
    step: usize,
}

/// A part without a solution in the probe of a start (`StartProbe::failed`).
struct Unsolved {
    part: usize,
    /// The `StartProbe::step` in which it failed.
    step: usize,
    /// The error, where its matrix cannot be used; `None` where its operating
    /// points did not settle.
    refused: Option<SimError>,
    /// The ratio that this says by itself (`Simulator::ratio_of_failure`): 0, or
    /// infinite where an element was in doubt.
    ratio: f64,
}

/// The start of a trapezoidal run takes half steps when a value of the
/// probe alternates more than it changes: the ratio of one (`StartProbe`). A
/// start that is consistent has a ratio of at most 1/4 (a value that starts
/// as t^2 has exactly that).
const START_TRIAL_RATIO: f64 = 1.0;

/// Working vectors of a run.
pub(in crate::sim) struct Work {
    b: Vec<f64>,
    x: Vec<f64>,
    row: Vec<f64>,
    measured: Vec<f64>,
    /// Buffered output rows handed to the sink in batches of `OUTPUT_BATCH`.
    out_times: Vec<f64>,
    out_values: Vec<f64>,
    /// The largest values of the output columns, for W223.
    growth: growth::Growth,
    /// The derivatives of the capacitances and inductances of a trapezoidal
    /// run, for W225.
    alternation: Option<alternation::Alternation>,
    /// The switching actions of the grid point being handled.
    actions: Vec<(String, SwitchAction)>,
    /// The control signals previewed at a time within a step.
    preview: Vec<f64>,
    /// The vertices of the carriers within a part (`Controls::vertices`).
    vertices: Vec<f64>,
    /// The currents of the links at their ports for the stage being solved,
    /// and the voltages at their ports in its solution.
    port_b: Vec<f64>,
    port_x: Vec<f64>,
    /// The solution of the first of two stages of a step whose parts are
    /// solved on their own (`plain_step`).
    x_first: Vec<f64>,
    /// The solution at the start of a step that can be solved again from there.
    x_start: Vec<f64>,
    /// The currents of the links at their ports for every stage of such a
    /// step, written when the step before it ended, and whether they are
    /// those of the step to be solved next.
    ahead: [Vec<f64>; 2],
    ahead_ready: bool,
    /// The outputs and measured quantities that the parts and links of such
    /// a step computed, before they are put in their places.
    staged: Vec<f64>,
    /// The states and the currents of the diodes at the grid point being
    /// handled, before its actions. Kept from step to step: a grid point
    /// asks for them in every step, and allocating the two vectors there
    /// took a fifth of the step of a circuit of four unknowns (214 against
    /// 172 ns for the buck converter of `tests/power_electronics.rs`).
    diode_states: Vec<i8>,
    diode_currents: Vec<f64>,
    /// The last instant at which the diode states were handled, and their
    /// states before its first change: an instant that is handled more than
    /// once keeps only the net changes (`cancel_reversals`).
    instant_time: f64,
    instant_states: Vec<i8>,
    /// Current zero-order-held controller overrides `(signal_index, value)`.
    overrides: Vec<(usize, f64)>,
    /// Scratch buffer for updates returned by one controller invocation.
    controller_updates: Vec<(usize, f64)>,
    /// The grid point of every part, when the parts take their own
    /// switching actions (`each.rs`).
    points: Vec<GridPoint>,
    /// The time of the control signals in `preview` within the present
    /// step (`each.rs`), NaN when none.
    preview_time: f64,
}

pub(in crate::sim) trait ControllerHook {
    const ENABLED: bool;
    fn call(
        &mut self,
        t: f64,
        columns: &[f64],
        signals: &[f64],
        updates: &mut Vec<(usize, f64)>,
    ) -> Result<(), String>;
}

struct NoController;

impl ControllerHook for NoController {
    const ENABLED: bool = false;
    #[inline(always)]
    fn call(
        &mut self,
        _t: f64,
        _columns: &[f64],
        _signals: &[f64],
        _updates: &mut Vec<(usize, f64)>,
    ) -> Result<(), String> {
        Ok(())
    }
}

struct FnController<C>(C);

impl<C> ControllerHook for FnController<C>
where
    C: FnMut(f64, &[f64], &[f64], &mut Vec<(usize, f64)>) -> Result<(), String>,
{
    const ENABLED: bool = true;
    #[inline]
    fn call(
        &mut self,
        t: f64,
        columns: &[f64],
        signals: &[f64],
        updates: &mut Vec<(usize, f64)>,
    ) -> Result<(), String> {
        (self.0)(t, columns, signals, updates)
    }
}

/// Per-step or per-chunk wall-clock timing emitted by [`Simulator::run_with_step_observer`].
///
/// `count == 1` denotes a single simulation step (`step`); `count >= 2` denotes
/// a windowed multi-step chunk covering `step .. step + count`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepTimingRecord {
    pub step: u64,
    pub count: u64,
    pub compute_ns: u64,
    pub total_ns: u64,
}

pub(in crate::sim) trait StepObserver {
    const ENABLED: bool;
    fn on_step(&mut self, step: u64, count: u64, compute_ns: u64, total_ns: u64);
}

struct NoObserver;

impl StepObserver for NoObserver {
    const ENABLED: bool = false;
    #[inline(always)]
    fn on_step(&mut self, _step: u64, _count: u64, _compute_ns: u64, _total_ns: u64) {}
}

struct FnObserver<O>(O);

impl<O> StepObserver for FnObserver<O>
where
    O: FnMut(StepTimingRecord),
{
    const ENABLED: bool = true;
    #[inline]
    fn on_step(&mut self, step: u64, count: u64, compute_ns: u64, total_ns: u64) {
        (self.0)(StepTimingRecord {
            step,
            count,
            compute_ns,
            total_ns,
        });
    }
}

/// The factors of the system matrix, part by part.
struct Matrix {
    lu: Lu,
    /// The stage coefficient `lu` was computed for. When it is not the one
    /// of the regular stages, `lu` belongs to another matrix than theirs.
    alpha: f64,
}

/// What the switching actions at a grid point left.
#[derive(Default, Clone, Copy)]
struct GridPoint {
    /// A state changed.
    changed: bool,
    /// A diode stopped conducting because its current had crossed zero.
    opened_at_zero: bool,
    /// A diode that conducted when the instant began is open now, for whatever
    /// reason.
    opened: bool,
    /// Something acted besides the diodes that opened: an element that is no
    /// diode, or a diode or thyristor that closed. A state of it can
    /// overshoot. Not set where `Guard::late` applies.
    cut: bool,
    /// The factors already belong to the matrix of the new states (with the
    /// stage coefficient of the regular stages).
    fresh: bool,
}

/// A circuit ready to run once.
pub struct Simulator {
    /// Takes the switching events during the run (`send_events_to`).
    event_receiver: Option<report::EventReceiver>,
    elements: Vec<Box<dyn Element>>,
    steady_state_excluded: Vec<bool>,
    /// True for the elements that start from zero state.
    zero_state: Vec<bool>,
    /// The components that start from zero state, and the synchronous
    /// machines that start from their operating point (format 0.19): the run
    /// is asked to leave the steady state at t = 0, so W220 does not come.
    zero_state_components: Vec<String>,
    operating_point_machines: Vec<String>,
    /// True for the elements of the dc part of the steady state.
    dc_part: Vec<bool>,
    /// The nodes that the dc part reads and that are at 0 V dc.
    dc_at_rest: Vec<usize>,
    /// Name of every unknown, for error messages.
    labels: Vec<String>,
    /// Unknowns that are node voltages (named or inner nodes).
    voltage_unknowns: Vec<usize>,
    /// Unknowns that are branch currents.
    current_unknowns: Vec<usize>,
    probes: Vec<Probe>,
    columns: Vec<Column>,
    controls: Controls,
    /// The grid-forming converters and the index of their signal
    /// `<name>.limited` among the control signals (W296).
    grid_forming_limits: Vec<(String, usize)>,
    /// The last time at which each of `grid_forming_limits` was at its
    /// limit (minus infinity when never), for W296.
    grid_forming_last_limited: Vec<f64>,
    /// Circuit quantities read by the measurement blocks. The terms of a
    /// quantity that is a signal of an element are empty.
    measurements: Vec<Vec<Term>>,
    /// The measured quantities that are signals of elements: their index
    /// among the measurements and among the element signals.
    measured_signals: Vec<(usize, usize)>,
    /// Elements whose state follows from the solution (diodes).
    diodes: Vec<usize>,
    /// The capacitor across each of them (`snubbers::snubbers`).
    snubbers: Vec<snubbers::Snubber>,
    /// The thyristors that `watch_reversals` tells of every part of a step.
    reversals: Vec<usize>,
    /// One of `reversals` may have something to measure (`Element::awaits_reversal`): an
    /// element changed its state (`touch`) since the last part of a step that was kept, or a
    /// reversal was not over at its end. Most parts have neither, and cost one comparison.
    reversals_due: bool,
    /// Every element with two states (diodes, controlled switches and
    /// thyristors).
    two_state: Vec<usize>,
    /// Elements whose operating point follows from the solution of each
    /// stage.
    operating_points: Vec<usize>,
    /// Elements that read control signals at the start of a step.
    signal_readers: Vec<usize>,
    /// Elements that are told the time before their states change.
    timed: Vec<usize>,
    /// Elements whose `pre_step_changed` can act (`netlist::Roles::steppers`),
    /// in the order of the model (`made`): the order of their actions.
    steppers: Vec<usize>,
    /// The internal quantities that elements offer as signals.
    element_signals: Vec<ElementSignal>,
    /// Where switching instants lie.
    switching: model::Switching,
    /// The zero-crossing functions of the elements, whose changes of sign
    /// are placed within a step.
    crossings: split::Crossings,
    /// The zero crossings found in the part of a step just solved: index of
    /// the function and fraction of the part.
    located: Vec<(usize, f64)>,
    /// An element keeps what every stage leaves (a travelling-wave line):
    /// a part that can be discarded needs `save` and `restore`.
    stage_history: bool,
    /// The stage coefficient of the regular stages, and the largest
    /// condition estimate of the matrices factorized with it so far.
    alpha_regular: f64,
    regular_condition: std::cell::Cell<f64>,
    /// The times at which elements act on their own, in ascending order,
    /// and the first of them that is still to come.
    action_times: Vec<f64>,
    next_action: usize,
    /// The number of elements that act at times of the model
    /// (`instant_limit`).
    acting_on_time: usize,
    /// The share of the part being solved in the longer one whose stage coefficient
    /// it takes (`Stages::stiff_part`): for the currents of the row (`record`).
    row_share: Option<f64>,
    /// The instants moved away from their commands (W276).
    moved: moved::Moved,
    /// Grid points after t = 0 at which a resistance that follows a signal changed: under
    /// the trapezoidal rule the step from there has backward Euler half steps (W279).
    /// Where the parts take their own actions, each counts its own.
    restamped: u64,
    /// The names of the components of the model.
    component_names: Vec<String>,
    /// Which commands the instants of the run have taken.
    taken: split::Taken,
    /// The time up to which the steps are taken with backward Euler after
    /// a gap sparked over (`damping`), after an instant without an action
    /// in a step of which a part was taken again from its very start
    /// (`step_split`), or after t = 0 under the trapezoidal rule
    /// (`damp_start`). Set by `damp`.
    damp_until: f64,
    /// The parts of trapezoidal steps that start before this time take the
    /// three stages after an action within a step. Set by `follow`.
    follows: Follow,
    /// The parts whose start needs no half steps when another part takes
    /// them (`damp_start`), true for each; empty when there are none, or no
    /// half steps. For the step after t = 0 where the whole circuit takes
    /// its steps together (`start_step`).
    undamped_parts: Vec<bool>,
    /// The same for the voltage of a gap alone (`damping_of_gap`).
    gap_until: f64,
    /// The corners of the sources: which steps of a trapezoidal run follow
    /// one.
    corners: Corners,
    /// Both are found in `prepare_each`: they read the travel times in steps.
    circuit_corners: corners::CircuitCorners,
    /// While the two stages of a widened t = 0+ run under the trapezoidal
    /// rule, the row and the measured quantities (`w.row`, `w.measured`) that
    /// the stage solved before them wrote are kept: the stages record none
    /// (`attempt_initial`).
    keeps_row: bool,
    /// The model, for the probe of the start of a trapezoidal run
    /// (`start_trial`) and for a second start from the steady state
    /// (`built_again`), kept until the start is over. `None` where neither
    /// can come, in a model with dll blocks and in the probe itself.
    trial_model: Option<Box<ValidatedModel>>,
    /// False when the caller asked for the start of the trapezoidal rule
    /// without the probe (`with_start_trial`).
    start_trial_wanted: bool,
    /// Set in the circuit that is the probe: it solves the first two steps
    /// and keeps here what they show (`probe_steps`).
    probe: Option<StartProbe>,
    /// The gaps that sparked over and are still followed by `damping`.
    damp_watch: Vec<DampWatch>,
    /// The gaps whose damping after a sparkover reached
    /// `MAX_DAMPING_EXTENSIONS` (element, number of sparkovers), for W263.
    damp_capped: Vec<(usize, u64)>,
    /// What a stage can overshoot into (`overshoot.rs`), whether the next
    /// attempt looks for it, and whether it found it (the last stage is then
    /// not advanced).
    guard: Guard,
    look: Look,
    overshot: bool,
    method: Method,
    h: f64,
    steps: u64,
    interval: u64,
    /// Largest node voltage and current of the solutions so far.
    peaks: (f64, f64),
    /// The thresholds of the last grid point had a rounding part: the
    /// diodes note whether it held them (`Element::note_rounding_hold`).
    /// Without it nothing can hold them, and they note once that nothing
    /// did.
    rounding_watch: bool,
    /// Frequency of the steady state to start from.
    init_frequency: Option<f64>,
    /// Named nodes and their unknowns.
    named_nodes: Vec<(String, usize)>,
    /// Artificial one-step travelling-wave lines (`artificial_line: true`).
    artificial_lines: Vec<ArtificialLineReport>,
    /// The parts of the circuit that are solved on their own, and the
    /// elements that join them.
    layout: Layout,
    /// Counts the changes of the matrix of every part (a switching action,
    /// a diode that changes its state, an operating point that moves a
    /// stamp): factors are those of the version they were computed for.
    versions: Vec<parts::Version>,
    /// The zones of every element (`netlist::Netlist::zones`), and for the
    /// elements with decoupled ends (the lines) their two zones.
    zones: Vec<[u32; 2]>,
    line_zones: Vec<Option<[u32; 2]>>,
    /// The islands of the circuit (`damp_start`).
    islands: Islands,
    /// The zone of every unknown.
    unknown_zones: Vec<u32>,
    /// The zones in which a switching action took effect at the present
    /// time, collected until the lines are told (`after_action_all`).
    acted: Vec<bool>,
    /// What `settle` knows of the present instant.
    instant: switching::SameInstant,
    /// The elements in the order in which the components of the model made
    /// them, when that is not the order of `elements`.
    order: Option<Vec<usize>>,
    /// The entries of the links in the matrix of every part, for the stage
    /// coefficient of the regular stages, and cached for one other stage
    /// coefficient (half steps or a split part).
    boundary_regular: Vec<Vec<Entry>>,
    boundary_other: (f64, Vec<Vec<Entry>>),
    /// The parts that a trial of t = 0+ solved by sums (`PartLu::summed`),
    /// with the largest voltage of the last trial (`PartLu::largest`).
    summed_at_start: std::collections::BTreeMap<usize, (f64, usize)>,
    /// This is the second start of a run (`built_again`), and why the first
    /// was refused. Its phasors are refined (`steady_state`), and no stage at
    /// t = 0+ ends with a solution that nothing confirms
    /// (`parts::RunStart::Second`).
    refused_before: Option<Box<parts::NotUnique>>,
    /// The phasors are refined: the circuit was built again (`built_anew`).
    refined: bool,
    /// The circuit that the run starts again with, because its row of t = 0 is
    /// not that of the steady state (`departs`): nothing after that row is done
    /// with this one.
    again: Option<Box<Simulator>>,
    /// t = 0+ was refused (E208) where refined phasors allow the sums
    /// (`PartLu::refused`), and why: the run starts again.
    start_again: Option<Box<parts::NotUnique>>,
    /// The controller outside the run has been called for t = 0: a second
    /// start would call it again.
    controller_called: bool,
    linear_solver: model::LinearSolver,
    /// Largest number of threads of the run; with `exact_threads`, the
    /// number to use whatever the size of the parts.
    threads: usize,
    exact_threads: bool,
    /// Whether the run measures how many of them pay off, and how often.
    thread_search: ThreadSearch,
    /// For a divided circuit: which part or link computes every output and
    /// measured quantity when the parts are solved on their own. `None` for
    /// a circuit that is one part.
    outputs: Option<Outputs>,
    /// Per part: what the thresholds of the diode states look at.
    magnitudes: Vec<Magnitudes>,
    /// The threads that solve parts side by side, and the first part (and
    /// the first link) of every group of them that is one task.
    pool: Option<Pool>,
    part_groups: Vec<usize>,
    link_groups: Vec<usize>,
    /// The threads of the pool that solve a step without actions
    /// (`plain_threads`).
    plain_pool_threads: usize,
    /// The most threads that solved a step of the run (`RunStats::threads`).
    threads_used: std::cell::Cell<usize>,
    /// Steps without a switching action are solved by `plain_step`.
    plain: bool,
    /// The model asks for the division of the circuit.
    divide: bool,
    /// One part and no element with an operating point: a stage is one
    /// solution of one matrix.
    simple: bool,
    /// Measure control evaluation time (`Timing::control_s`).
    detail_timing: bool,
    /// The parts take their own switching actions (`each.rs`); `None` when
    /// the steps with actions are solved over the whole circuit.
    each: Option<each::Each>,
    /// Steps with actions are solved over the whole circuit even where the
    /// parts could take their own (for comparisons).
    whole_switching: bool,
    /// See `with_part_order`.
    part_order: u64,
    /// Optional cap on the windowed multi-step chunk length (`each.rs`).
    /// `Some(1)` disables windowed chunking (`L = 1`).
    max_chunk: Option<u64>,
    /// Disables per-part `PartControls` in unit tests so `PartControls` can be
    /// compared bit-for-bit against whole `Controls` on the same `each` path.
    #[cfg(test)]
    disable_part_controls: bool,
}

impl std::fmt::Debug for Simulator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Simulator")
            .field("unknowns", &self.labels)
            .field("columns", &self.columns)
            .field("method", &self.method)
            .field("time_step_s", &self.h)
            .field("steps", &self.steps)
            .finish()
    }
}

impl Simulator {
    /// Builds the circuit of a validated model.
    pub fn new(m: &ValidatedModel) -> Result<Simulator, Vec<Diagnostic>> {
        Simulator::new_in(m, std::path::Path::new(""))
    }

    /// Builds the circuit of a model. What its declared version leaves out
    /// is written in first and the model is validated
    /// ([`ValidatedModel::new`], as `load_str` does); errors are returned as
    /// diagnostics. A model that is validated already is built by
    /// [`Simulator::new`] without a copy and a second validation.
    pub fn from_model(m: &Model) -> Result<Simulator, Vec<Diagnostic>> {
        Simulator::from_model_in(m, std::path::Path::new(""))
    }

    /// Like `from_model`, for a model whose dll blocks give their paths
    /// relative to `dir` (see [`Simulator::new_in`]).
    pub fn from_model_in(m: &Model, dir: &std::path::Path) -> Result<Simulator, Vec<Diagnostic>> {
        Simulator::new_in(&ValidatedModel::new(m.clone())?, dir)
    }

    /// Like `new`, for a model whose dll blocks give their paths relative to
    /// `dir` (the folder of the model file; `new` takes them relative to the
    /// current directory). The DLLs are loaded and compared with their
    /// blocks here ([`PreparedModel::new`], E321–E327).
    pub fn new_in(
        validated: &ValidatedModel,
        dir: &std::path::Path,
    ) -> Result<Simulator, Vec<Diagnostic>> {
        Simulator::prepared(PreparedModel::new(validated, dir)?)
    }

    /// Builds the circuit of a prepared model: a validated model with its
    /// DLLs loaded and compared with their blocks. The DLLs are called from
    /// t = 0 on. Errors of the building (a measurement that names no current
    /// or voltage of its component) are returned as diagnostics.
    pub fn prepared(prepared: PreparedModel<'_>) -> Result<Simulator, Vec<Diagnostic>> {
        Self::prepared_with(prepared, false)
    }

    /// `prepared`; with `every_output`, whatever outputs the model asks for,
    /// the columns are those of a model that asks for none: every named node,
    /// every component and every signal (the probe of a start).
    fn prepared_with(
        prepared: PreparedModel<'_>,
        every_output: bool,
    ) -> Result<Simulator, Vec<Diagnostic>> {
        let (validated, dlls) = prepared.into_parts();
        let m = validated.model();

        // The blocks written in the model, whose signals are recorded when
        // no outputs are given, and the model with the blocks of its
        // converters, which the solver runs (`netlist::build_divided` adds
        // them on its own).
        let written = model::signal_names(&m.controls);
        let net = netlist::build_divided(validated);
        let m = validated.expanded();
        let h = m.simulation.time_step_s;
        let node_terms = |n: &str| vec![Term::Unknown(net.node_index[n], 1.0)];

        let mut measurements = Vec::new();
        let mut measured_signals = Vec::new();
        let mut measurement_slot = vec![0; m.controls.len()];
        let mut unknown = Vec::new();
        for (i, c) in m.controls.iter().enumerate() {
            measurement_slot[i] = measurements.len();
            let path = format!("controls[{i}].quantity");
            // The currents and voltages of a component are known here, where
            // the circuit is built: a choice of terminal and phase that
            // names none of them is reported now.
            let mut chosen = |measurements: &mut Vec<Vec<Term>>,
                              map: &HashMap<String, Vec<netlist::Quantity>>,
                              letter: &str,
                              component: &str,
                              suffix: String| {
                match measured_terms(map, letter, component, &suffix, &path) {
                    Ok(terms) => measurements.push(terms),
                    Err(d) => {
                        unknown.push(*d);
                        measurements.push(Vec::new());
                    }
                }
            };
            match c {
                model::Control::Measurement(meas) => match &meas.quantity {
                    model::Quantity::NodeVoltage { node } => measurements.push(node_terms(node)),
                    model::Quantity::BranchCurrent {
                        component,
                        terminal,
                        phase,
                    } => {
                        let suffix = model::Quantity::column_suffix(*terminal, phase.as_deref());
                        chosen(&mut measurements, &net.currents, "I", component, suffix);
                    }
                    model::Quantity::BranchVoltage { component, phase } => {
                        let suffix = model::Quantity::column_suffix(None, phase.as_deref());
                        chosen(&mut measurements, &net.voltages, "U", component, suffix);
                    }
                    model::Quantity::ComponentSignal { component, signal } => {
                        let name = format!("{component}.{signal}");
                        // The model is a `ValidatedModel`, whose validation
                        // has compared the signal with those the component
                        // type declares (E244).
                        let k = net
                            .roles
                            .signals
                            .iter()
                            .position(|s| s.name == name)
                            .expect("validated: the element offers the signal");
                        measured_signals.push((measurements.len(), k));
                        measurements.push(Vec::new());
                    }
                },
                model::Control::ThreePhaseMeasurement(meas) => match &meas.quantity {
                    model::ThreePhaseQuantity::BusVoltage { bus } => {
                        for node in model::BusRef::Bus(bus.clone()).nodes() {
                            measurements.push(node_terms(&node));
                        }
                    }
                    model::ThreePhaseQuantity::BranchCurrent {
                        component,
                        terminal,
                    } => {
                        for ph in model::PHASES {
                            let suffix = model::Quantity::column_suffix(*terminal, Some(ph));
                            chosen(&mut measurements, &net.currents, "I", component, suffix);
                        }
                    }
                },
                _ => {}
            }
        }
        if !unknown.is_empty() {
            // One diagnostic per block is enough.
            unknown.dedup_by(|a, b| a.path == b.path);
            return Err(unknown);
        }
        let has_dlls = dlls.iter().any(Option::is_some);
        let controls = Controls::with_dlls(validated, |i| measurement_slot[i], dlls);
        let signal_names = written;
        let grid_forming_limits: Vec<(String, usize)> = m
            .components
            .iter()
            .filter_map(|c| match c {
                model::Component::GridFormingConverter(g) => {
                    // With a virtual impedance as the limit, the signal that
                    // says that either limit acts.
                    let names = controls.names();
                    let find = |s: &str| {
                        let name = format!("{}.{s}", g.name);
                        names.iter().position(|n| *n == name)
                    };
                    let k = find("limit_active").or_else(|| find("limited"))?;
                    Some((g.name.clone(), k))
                }
                _ => None,
            })
            .collect();

        let outputs: Vec<model::Output> = match &m.outputs {
            Some(o) if !every_output => o.clone(),
            _ => net
                .named_nodes
                .iter()
                .map(|n| model::Output::NodeVoltage { node: n.clone() })
                .chain(m.components.iter().map(|c| model::Output::BranchCurrent {
                    component: c.name().to_string(),
                }))
                .chain(
                    signal_names
                        .iter()
                        .map(|s| model::Output::Signal { signal: s.clone() }),
                )
                .collect(),
        };
        let mut probes = Vec::with_capacity(outputs.len());
        let mut columns = Vec::with_capacity(outputs.len());
        let node_column = |node: &str, probes: &mut Vec<Probe>, columns: &mut Vec<Column>| {
            probes.push(Probe::Terms(node_terms(node)));
            columns.push(Column {
                name: format!("V({node})"),
                kind: "node_voltage",
                unit: "V",
                target: node.to_string(),
            });
        };
        for o in &outputs {
            match o {
                model::Output::NodeVoltage { node } => node_column(node, &mut probes, &mut columns),
                model::Output::BusVoltage { bus } => {
                    for node in model::BusRef::Bus(bus.clone()).nodes() {
                        node_column(&node, &mut probes, &mut columns);
                    }
                }
                model::Output::BranchCurrent { component }
                | model::Output::BranchVoltage { component } => {
                    let (map, letter, kind, unit) = match o {
                        model::Output::BranchCurrent { .. } => {
                            (&net.currents, "I", "branch_current", "A")
                        }
                        _ => (&net.voltages, "U", "branch_voltage", "V"),
                    };
                    for q in &map[component.as_str()] {
                        probes.push(Probe::Terms(q.terms.clone()));
                        columns.push(Column {
                            name: format!("{letter}({component}{})", q.suffix),
                            kind,
                            unit,
                            target: component.clone(),
                        });
                    }
                }
                model::Output::Signal { signal } => {
                    probes.push(Probe::Signal(net.signal_index[signal.as_str()]));
                    columns.push(Column {
                        name: format!("S({signal})"),
                        kind: "signal",
                        unit: "",
                        target: signal.clone(),
                    });
                }
            }
        }

        let named_nodes = net
            .named_nodes
            .iter()
            .map(|n| (n.clone(), net.node_index[n.as_str()]))
            .collect();
        let init_frequency = match m.simulation.initialization {
            model::Initialization::SteadyState => model::source_frequency(m),
            model::Initialization::None => None,
        };
        let voltage_unknowns = (0..net.labels.len())
            .filter(|&i| net.is_voltage[i])
            .collect();
        let current_unknowns = (0..net.labels.len())
            .filter(|&i| !net.is_voltage[i])
            .collect();
        let mut layout = Layout::new(&net, m.simulation.linear_solver);
        // The parts that hold a floating island refine their solutions (#309).
        for island in model::floating_islands(m) {
            if let Some(&u) = island.nodes.iter().find_map(|n| net.node_index.get(n)) {
                let p = layout.part_of_unknown(u);
                layout.parts[p].refine = true;
            }
        }
        let divided = !layout.is_whole();
        let order = divided.then(|| net.order.clone());
        let outputs = divided.then(|| {
            let quantities: Vec<Option<&[Term]>> = probes
                .iter()
                .map(|p| match p {
                    Probe::Terms(terms) => Some(terms.as_slice()),
                    Probe::Signal(_) => None,
                })
                .chain(measurements.iter().map(|terms| Some(terms.as_slice())))
                .collect();
            Outputs::new(&layout, &quantities)
        });
        debug_assert_eq!(layout.is_whole(), outputs.is_none());
        let magnitudes = layout
            .parts
            .iter()
            .map(|part| {
                let local = |voltage: bool| {
                    part.unknowns
                        .clone()
                        .filter(|&i| net.is_voltage[i] == voltage)
                        .map(|i| i - part.unknowns.start)
                        .collect()
                };
                Magnitudes {
                    voltages: local(true),
                    currents: local(false),
                    two_state: net
                        .two_state
                        .iter()
                        .filter(|e| part.elements.contains(e))
                        .map(|e| e - part.elements.start)
                        .collect(),
                }
            })
            .collect();
        let crossings = split::Crossings::of(&net.elements);
        let action_times = split::scheduled_times(&net.elements, h);
        // With `grid` a current ends, and a voltage is back, up to a step late: too coarse
        // for a reversal of 5 us.
        let placed = m.simulation.switching() == model::Switching::Interpolated;
        let measures = |&e: &usize| placed && net.elements[e].measures_reversals();
        let reversals = net.diodes.iter().copied().filter(measures).collect();
        let acting_on_time = split::acting_on_time(&net.elements);
        let line_zones = net
            .elements
            .iter()
            .zip(&net.zones)
            .map(|(e, z)| e.decoupled_ends().map(|_| *z))
            .collect();
        let steppers = in_made_order(net.roles.steppers, order.as_deref());
        // With `grid` a diode that waits would close up to a step late, and the trapezoidal rule
        // loses about as much of the current while it waits (#517).
        let snubbers = if placed && m.simulation.method == Method::TwoStageDirk {
            snubbers::snubbers(&net.elements, &layout, &net.diodes)
        } else {
            vec![Vec::new(); net.diodes.len()]
        };
        Ok(Simulator {
            versions: vec![parts::Version(0); layout.parts.len()],
            zones: net.zones.clone(),
            line_zones,
            unknown_zones: net.unknown_zones,
            islands: Islands::new(net.zone_count, &net.zones),
            acted: vec![false; net.zone_count.max(1)],
            instant: switching::SameInstant::default(),
            layout,
            order,
            boundary_regular: Vec::new(),
            boundary_other: (f64::NAN, Vec::new()),
            summed_at_start: std::collections::BTreeMap::new(),
            refused_before: None,
            refined: false,
            again: None,
            start_again: None,
            controller_called: false,
            linear_solver: m.simulation.linear_solver,
            threads: m.simulation.threads(),
            exact_threads: false,
            thread_search: ThreadSearch::Repeat,
            outputs,
            magnitudes,
            pool: None,
            part_groups: Vec::new(),
            link_groups: Vec::new(),
            plain_pool_threads: 1,
            threads_used: std::cell::Cell::new(1),
            plain: true,
            divide: m.simulation.partitioning() != model::Partitioning::Off,
            simple: !divided && net.roles.operating_points.is_empty(),
            detail_timing: false,
            event_receiver: None,
            each: None,
            whole_switching: false,
            part_order: 0,
            max_chunk: None,
            #[cfg(test)]
            disable_part_controls: false,
            switching: m.simulation.switching(),
            crossings,
            stage_history: net.elements.iter().any(|e| e.decoupled_ends().is_some()),
            located: Vec::new(),
            alpha_regular: Stages::new(m.simulation.method, h).alpha(),
            regular_condition: std::cell::Cell::new(1.0),
            action_times,
            next_action: 0,
            acting_on_time,
            row_share: None,
            moved: moved::Moved::new(&net.elements, 0, net.component.into(), h),
            restamped: 0,
            component_names: m.components.iter().map(|c| c.name().to_string()).collect(),
            taken: split::Taken::nothing(),
            damp_until: f64::NEG_INFINITY,
            follows: Follow::nothing(),
            undamped_parts: Vec::new(),
            corners: Corners::default(),
            gap_until: f64::NEG_INFINITY,
            circuit_corners: corners::CircuitCorners::default(),
            keeps_row: false,
            trial_model: ((m.simulation.method == Method::Trapezoidal || init_frequency.is_some())
                && !has_dlls)
                .then(|| Box::new(validated.clone())),
            start_trial_wanted: true,
            probe: None,
            damp_watch: Vec::new(),
            damp_capped: Vec::new(),
            guard: Guard::default(),
            look: Look::Nothing,
            overshot: false,
            elements: net.elements,
            steady_state_excluded: net.excluded_from_steady_state,
            zero_state: net.zero_state,
            zero_state_components: partial_start(m, model::ComponentInitialization::ZeroState),
            operating_point_machines: partial_start(
                m,
                model::ComponentInitialization::OperatingPoint,
            ),
            dc_part: net.dc_part,
            dc_at_rest: net.dc_at_rest,
            labels: net.labels,
            voltage_unknowns,
            current_unknowns,
            probes,
            columns,
            controls,
            grid_forming_last_limited: vec![f64::NEG_INFINITY; grid_forming_limits.len()],
            grid_forming_limits,
            measurements,
            measured_signals,
            snubbers,
            diodes: net.diodes,
            reversals,
            reversals_due: true,
            two_state: net.two_state,
            operating_points: net.roles.operating_points,
            signal_readers: net.roles.signal_readers,
            timed: net.roles.timed,
            steppers,
            element_signals: net.roles.signals,
            method: m.simulation.method,
            h,
            steps: model::step_count(&m.simulation),
            interval: m.simulation.output_interval(),
            peaks: (0.0, 0.0),
            rounding_watch: false,
            init_frequency,
            named_nodes,
            artificial_lines: net.artificial_lines,
        })
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Names of all control signals in the order indexed by `updates`.
    pub fn signal_names(&self) -> &[String] {
        self.controls.names()
    }

    /// Number of unknowns of the circuit equations.
    pub fn unknowns(&self) -> usize {
        self.labels.len()
    }

    /// Number of unknowns of every part the circuit is divided into (one
    /// part: the whole circuit).
    pub fn parts(&self) -> Vec<usize> {
        let parts = &self.layout.parts;
        parts.iter().map(|p| p.unknowns.len()).collect()
    }

    /// Sets the largest number of threads of the run, instead of
    /// `simulation.threads` of the model: a caller that runs several cases
    /// side by side gives each of them one.
    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
        self.exact_threads = false;
    }

    /// Makes the run use `threads` threads (or one per part, when the parts
    /// are fewer) whatever the size of the parts and the number of cores of
    /// the machine: for measurements of where threads pay off, and for
    /// tests.
    pub fn use_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
        self.exact_threads = true;
    }

    /// Sets whether the run measures how many of the threads of
    /// `set_threads` (or of the model) pay off for its steps, and how often.
    /// Without this call it is `ThreadSearch::Repeat`. It means nothing
    /// after `use_threads`, which never measures.
    pub fn set_thread_search(&mut self, search: ThreadSearch) {
        self.thread_search = search;
    }

    /// Whether the run solves all steps on the threads of its pool, without
    /// a search for a better number.
    fn fixed_threads(&self) -> bool {
        self.exact_threads || self.thread_search == ThreadSearch::Off
    }

    /// Measures the time spent evaluating control blocks (`Timing::control_s`).
    pub fn with_detail_timing(mut self, enabled: bool) -> Self {
        self.detail_timing = enabled;
        self
    }

    /// Asks for the start of a trapezoidal run with (the default) or without
    /// the trial of its first two steps (`damp_start`): for comparisons and
    /// tests, which see what a run takes from the trial. Without it an impulse
    /// at t = 0+ stays in every step, and in rare circuits an error above 1e-3
    /// passes the check of the first step (`check_first_step`).
    pub fn with_start_trial(mut self, wanted: bool) -> Self {
        self.start_trial_wanted = wanted;
        self
    }

    /// Solves the steps with switching actions over the whole circuit, as
    /// before the parts took their own (`each.rs`): for comparisons. The
    /// environment variable `OPENKEITO_WHOLE_SWITCHING` does the same for
    /// every run.
    pub fn with_whole_switching(mut self, whole: bool) -> Self {
        self.whole_switching = whole;
        self
    }

    /// Solves the parts of a step whose parts take their own switching
    /// actions in another order: 0 is the order of the model, 1 the reverse,
    /// any other number a shuffle drawn from it. The results do not depend
    /// on the order (nor on the number of threads); this is for tests of
    /// that. The variable `OPENKEITO_PART_ORDER` does the same for a run.
    pub fn with_part_order(mut self, order: u64) -> Self {
        self.part_order = order;
        self
    }

    /// Caps the windowed multi-step chunk length (`each.rs`). `Some(1)`
    /// disables windowed chunking so every step is solved and observed
    /// individually (`L = 1`). Values below 1 are clamped to 1.
    #[doc(hidden)]
    pub fn with_max_chunk(mut self, max_chunk: Option<u64>) -> Self {
        self.max_chunk = max_chunk.map(|n| n.max(1));
        self
    }

    /// Solves every step stage by stage over the whole circuit, as the
    /// steps with switching actions are solved.
    #[cfg(test)]
    pub(crate) fn without_plain_steps(mut self) -> Self {
        self.plain = false;
        self
    }

    /// Disables per-part `PartControls`, keeping whole-circuit `Controls`
    /// evaluation alongside per-part switching (`each.rs`).
    #[cfg(test)]
    pub(crate) fn without_part_controls(mut self) -> Self {
        self.disable_part_controls = true;
        self
    }

    /// The number of threads of the pool of this circuit: at most `threads`,
    /// what the machine offers and the number of parts. The steps without
    /// actions use fewer (`plain_threads`); whether the steps whose parts
    /// take their own switching actions use them is measured
    /// (`each::ThreadChoice`).
    fn threads_of_run(&self) -> usize {
        if self.layout.is_whole() {
            return 1;
        }
        if self.exact_threads {
            return self.threads.min(self.layout.parts.len());
        }
        self.threads
            .min(crate::available_threads())
            .min(self.layout.parts.len())
            .max(1)
    }

    /// The threads of the pool (`threads`) that solve a step without
    /// actions: one when the parts are too small for more to gain
    /// (`THREAD_WORK`).
    fn plain_threads(&self, threads: usize) -> usize {
        if self.fixed_threads() || !self.plain {
            return threads;
        }
        let work: usize = self.layout.parts.iter().map(parts::work).sum();
        threads.min(work / parts::THREAD_WORK).max(1)
    }

    /// Names of the internal quantities that elements offer as signals,
    /// each `<element name>.<signal name>`.
    pub fn element_signals(&self) -> impl Iterator<Item = &str> {
        self.element_signals.iter().map(|s| s.name.as_str())
    }

    /// Value of element signal `k` (in the order of `element_signals`) at
    /// the grid point the run has reached.
    fn element_signal(&self, k: usize) -> f64 {
        let s = &self.element_signals[k];
        self.elements[s.element].signal(s.index)
    }

    /// The `k`-th element in the order in which the components of the model
    /// made them: the order in which elements act and are named.
    #[inline]
    fn made(&self, k: usize) -> usize {
        match &self.order {
            Some(order) => order[k],
            None => k,
        }
    }

    /// Tells the elements that need it the time `t` at which states are
    /// about to change (`Element::set_time`).
    fn set_time(&mut self, t: f64) {
        for &i in &self.timed {
            self.elements[i].set_time(t);
        }
    }

    /// Notes that the matrix of the part of element `e` changed.
    #[inline]
    fn touch(&mut self, e: usize) {
        if let Some(p) = self.layout.part_of(e) {
            self.versions[p].0 += 1;
        }
        self.reversals_due = true;
        self.acted_in(e);
    }

    /// Notes that element `e` took a switching action at the present time.
    #[inline]
    fn acted_in(&mut self, e: usize) {
        for z in self.zones[e] {
            self.acted[z as usize] = true;
        }
    }

    /// `Element::after_action` for every element, `after_action_at_ends`
    /// with the zones of the actions noted since the last call for the
    /// lines. When no zone was noted, every line is told at both ends.
    fn after_action_all(&mut self) {
        let any = self.acted.iter().any(|&a| a);
        for (e, zones) in self.elements.iter_mut().zip(&self.line_zones) {
            match zones {
                Some([a, b]) => e.after_action_at_ends(if any {
                    [self.acted[*a as usize], self.acted[*b as usize]]
                } else {
                    [true, true]
                }),
                None => e.after_action(),
            }
        }
        self.acted.fill(false);
    }

    /// Asks the elements that can act at grid points (`steppers`) for the
    /// switching actions they take at time `t` (`Element::pre_step_changed`),
    /// in the order of the model.
    fn pre_step(&mut self, t: f64, tol: f64, actions: &mut Vec<(String, SwitchAction)>) -> bool {
        #[cfg(debug_assertions)]
        check_quiet_at_steps(&mut self.elements, t, tol);
        self.taken.times(t, tol);
        if self.layout.is_whole() {
            // One part: every action changes its matrix.
            let mut any_changed = false;
            for k in 0..self.steppers.len() {
                let e = self.steppers[k];
                if self.elements[e].pre_step_changed(t, tol, actions) {
                    any_changed = true;
                    self.acted_in(e);
                    self.moved.acted.push(e);
                    self.guard.acts(e);
                }
            }
            let elements = &self.elements;
            self.moved
                .scheduled(t, tol, |e| elements[e].waiting_for_a_zero());
            if any_changed {
                self.versions[0].0 += 1;
            }
            return any_changed;
        }
        let mut any_changed = false;
        for k in 0..self.steppers.len() {
            let e = self.steppers[k];
            if self.elements[e].pre_step_changed(t, tol, actions) {
                self.touch(e);
                self.moved.acted.push(e);
                self.guard.acts(e);
                any_changed = true;
            }
        }
        let elements = &self.elements;
        self.moved
            .scheduled(t, tol, |e| elements[e].waiting_for_a_zero());
        any_changed
    }

    /// True when the solution `x` contradicts the state of element `e`.
    #[inline]
    fn inconsistent(&self, e: usize, x: &[f64], tol: &crate::element::Tolerance) -> bool {
        self.layout
            .with(e, x, |x| self.elements[e].inconsistent(x, tol))
    }

    /// Finds again what the solver asks only some elements for, after a
    /// test has replaced elements.
    #[cfg(test)]
    fn refresh_roles(&mut self) {
        let roles = netlist::Roles::of(&self.elements);
        self.operating_points = roles.operating_points;
        self.layout.find_operating_points(&self.elements);
        self.simple = self.layout.is_whole() && self.operating_points.is_empty();
        self.signal_readers = roles.signal_readers;
        self.timed = roles.timed;
        self.steppers = in_made_order(roles.steppers, self.order.as_deref());
        self.element_signals = roles.signals;
    }

    /// Adds what the solution of parts counted to the statistics.
    fn count(&self, counts: &Counts, stats: &mut RunStats) {
        stats.factorizations += counts.factorizations;
        stats.solves += counts.solves;
        stats.max_condition_estimate = stats.max_condition_estimate.max(counts.condition);
        self.regular_condition
            .set(self.regular_condition.get().max(counts.regular_condition));
        stats.operating_point_iterations += counts.iterations;
        stats.overshoots += counts.overshoots;
        stats.unresolved += counts.unresolved;
        stats.max_operating_point_iterations = stats
            .max_operating_point_iterations
            .max(counts.max_iterations);
        stats.add_doubts(counts.inconclusive, counts.first_inconclusive.as_deref());
        stats.passed_over.merge(&counts.passed_over);
    }

    /// The error of part `p` as an error of the run at time `t`.
    fn part_error(&self, p: usize, error: PartError, t: f64) -> SimError {
        let part = &self.layout.parts[p];
        part_error_in(
            &self.labels,
            part,
            &self.elements[part.elements.clone()],
            error,
            t,
        )
    }

    /// Ensures `boundary_other` holds the link boundary entries for `alpha`
    /// when `alpha` differs from `alpha_regular` and there are links.
    fn ensure_boundary(&mut self, alpha: f64) -> bool {
        let use_other = alpha != self.alpha_regular && !self.layout.links.is_empty();
        if use_other && self.boundary_other.0 != alpha {
            self.boundary_other = (alpha, self.layout.boundary(&self.elements, alpha));
        }
        use_other
    }

    /// Makes `lu` hold, and use, the factors for `alpha` of the present
    /// states of every part. Parts whose factors are still those of their
    /// states are not factorized again.
    fn refresh(
        &mut self,
        lu: &mut Lu,
        alpha: f64,
        t: f64,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let started = Stopwatch::start();
        let use_other = self.ensure_boundary(alpha);
        let boundary = if use_other {
            &self.boundary_other.1
        } else {
            &self.boundary_regular
        };
        let together = self.common_search();
        let mut counts = Counts::default();
        let mut failed = None;
        for (p, part) in self.layout.parts.iter().enumerate() {
            let mut run = PartRun {
                part,
                elements: &mut self.elements[part.elements.clone()],
                lu: &mut lu.parts[p],
                version: &mut self.versions[p].0,
                boundary: &boundary[p],
                alpha_regular: self.alpha_regular,
                ports: &part.ports,
                index: p,
                together,
            };
            if let Err(e) = run.refresh(alpha, t, &mut counts) {
                failed = Some((p, e));
                break;
            }
        }
        self.count(&counts, stats);
        stats.timing.factorize_s += started.elapsed_s();
        match failed {
            Some((p, e)) => Err(self.part_error(p, e, t)),
            None => {
                if alpha == self.alpha_regular {
                    if let Some(each) = self.each.as_mut() {
                        each.sync_regular_condition(lu);
                    }
                }
                Ok(())
            }
        }
    }

    /// Writes the currents of the links at their ports for `stage` at time
    /// `t` into `port_b`.
    fn port_currents(&self, stage: &Stage, t: f64, port_b: &mut [f64]) {
        for link in &self.layout.links {
            let b = &mut port_b[link.buffer.clone()];
            b.fill(0.0);
            self.elements[link.element].rhs(t, stage, b);
        }
    }

    /// Whether a stage whose operating points do not settle is searched on
    /// (`segments.rs`) before the run stops with E205. In the probe of a
    /// start only a stage with an element in doubt is (`Common::Doubtful`):
    /// E205 there means that the start of the island is not judged
    /// (`start_trial`), and a search that settles it would take half steps in a
    /// run that never needed the search.
    fn common_search(&self) -> bool {
        self.probe.is_none()
    }

    /// Solves `stage` at time `t` into `w.x`: every part until the
    /// operating points of its elements agree with its solution.
    #[inline]
    fn solve(
        &mut self,
        lu: &mut Lu,
        stage: &Stage,
        t: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        if !self.simple || stage.is_initial() || lu.parts[0].trial {
            return self.solve_parts(lu, stage, t, w, stats);
        }
        let factors = match lu.parts[0].active() {
            Ok(factors) => factors,
            Err(e) => return Err(self.part_error(0, e, t)),
        };
        debug_assert!(
            accept::holds_in_use(
                &self.layout.parts[0].guard,
                &lu.parts[0],
                stage.alpha,
                self.versions[0].0,
                self.alpha_regular
            ),
            "t = {t:e}"
        );
        self.solve_whole(factors, stage, t, &mut w.b, &mut w.x, stats)
    }

    /// `solve` for a circuit that is one part without elements that
    /// iterate: the right-hand side and one solution, without the
    /// bookkeeping of the parts.
    fn solve_whole(
        &self,
        lu: &crate::linalg::Factors<f64>,
        stage: &Stage,
        t: f64,
        b: &mut [f64],
        x: &mut [f64],
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        b.fill(0.0);
        let res = solve_and_check(lu, &self.elements, stage, t, b, x);
        stats.solves += 1;
        res.map_err(|k| SimError::NonFinite {
            time_s: t,
            unknown: self.labels[k].clone(),
        })
    }

    /// `solve` for a circuit of several parts or with elements that have an
    /// operating point: part by part (`PartRun::stage`).
    #[inline(never)]
    fn solve_parts(
        &mut self,
        lu: &mut Lu,
        stage: &Stage,
        t: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        self.port_currents(stage, t, &mut w.port_b);
        w.ahead_ready = false;
        // The stage reads the entries of the links where it writes the matrix
        // again: to iterate, and for the second solution at t = 0+.
        let initial = stage.is_initial();
        let use_other =
            (initial || !self.operating_points.is_empty()) && self.ensure_boundary(stage.alpha);
        let boundary = if use_other {
            &self.boundary_other.1
        } else {
            &self.boundary_regular
        };
        let together = self.common_search();
        let mut counts = Counts::default();
        let mut failed = None;
        // The interval at t = 0+ is one for the whole circuit.
        let mut widens = initial && lu.parts.iter().any(|p| p.widens);
        for (p, part) in self.layout.parts.iter().enumerate() {
            if (self.probe.as_ref()).is_some_and(|probe| probe.failed.iter().any(|f| f.part == p)) {
                continue;
            }
            let unknowns = part.unknowns.clone();
            lu.parts[p].widens |= widens;
            let mut run = PartRun {
                part,
                elements: &mut self.elements[part.elements.clone()],
                lu: &mut lu.parts[p],
                version: &mut self.versions[p].0,
                boundary: &boundary[p],
                alpha_regular: self.alpha_regular,
                ports: &part.ports,
                index: p,
                together,
            };
            let (b, x) = (&mut w.b[unknowns.clone()], &mut w.x[unknowns]);
            let result = if initial {
                run.start_stage(stage, t, &w.port_b, b, x, &mut counts)
            } else {
                run.stage(stage, t, &w.port_b, b, x, &mut counts)
            };
            widens |= initial && run.lu.widens;
            if let Err(e) = result {
                let Some(step) = self.probe.as_ref().map(|probe| probe.step) else {
                    failed = Some((p, e));
                    break;
                };
                let of_part = &lu.parts[p];
                let passed_over = if step > 0 {
                    of_part.doubted || !matches!(e, PartError::NonFinite(_))
                } else {
                    initial && matches!(e, PartError::NotConverged { .. })
                };
                if !passed_over {
                    failed = Some((p, e));
                    break;
                }
                if matches!(e, PartError::NonFinite(_)) {
                    // Nothing of it reaches the parts that lines join to it.
                    w.x[part.unknowns.clone()].fill(0.0);
                }
                let own = self.part_error(p, e.clone(), t);
                // At t = 0+ a doubt says nothing of the steps.
                let (error, ratio) = if step == 0 {
                    (own, 0.0)
                } else {
                    match self.ratio_of_failure(p, of_part, own, t) {
                        Ok(ratio) => (self.part_error(p, e, t), ratio),
                        Err(error) => (error, 0.0),
                    }
                };
                let refused = segments::refused(&error).then_some(error);
                if let Some(probe) = self.probe.as_mut() {
                    probe.failed.push(Unsolved {
                        part: p,
                        step,
                        refused,
                        ratio,
                    });
                }
            }
        }
        stats.solves += 1;
        if !counts.is_empty() {
            self.count(&counts, stats);
        }
        match failed {
            Some((p, e)) => Err(self.part_error(p, e, t)),
            None => Ok(()),
        }
    }

    /// One time step from t0 to t1 without a switching action at its start,
    /// in a divided circuit: every part solves all `stages` of the step and
    /// advances its elements, on its own; then every link is advanced over
    /// the stages and writes the currents at its ports for the stages of the
    /// step that follows (to `t2`). The parts, and then the links, are run
    /// in groups by the threads of the pool.
    ///
    /// This rests on what a link reads: in a step that no action precedes,
    /// its currents of every stage follow from solutions up to the start of
    /// the step (`Element::decoupled_ends`). A part therefore reads nothing
    /// that another part writes during the step, and the result is the same
    /// in any order and on any number of threads. Steps with a switching
    /// action, and parts of split steps, are solved stage by stage over the
    /// whole circuit (`attempt`).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn plain_step(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        t0: f64,
        t1: f64,
        t2: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        /// Takes the first `n` of `slice`.
        fn take<'a, T>(slice: &mut &'a mut [T], n: usize) -> &'a mut [T] {
            let (head, tail) = std::mem::take(slice).split_at_mut(n);
            *slice = tail;
            head
        }
        let count = stages.len();
        let time = |from: f64, to: f64, k: usize| {
            if k + 1 == count {
                to
            } else {
                from + stages[k].time_fraction * (to - from)
            }
        };
        stats.steps_solved_by_parts += 1;
        let (mut times, mut next_times) = ([t1; 2], [t2; 2]);
        for k in 0..count {
            times[k] = time(t0, t1, k);
            next_times[k] = time(t1, t2, k);
        }
        if !w.ahead_ready {
            for k in 0..count {
                self.port_currents(&stages[k], times[k], &mut w.ahead[k]);
            }
        }
        let together = self.common_search();
        let layout = &self.layout;
        let outputs = self.outputs.as_ref().expect("a divided circuit");
        let on_threads = self.steps_on_threads();
        let (part_elements, link_elements) = self.elements.split_at_mut(layout.links_from);
        let staged_of_parts = outputs.staged_of_parts.last().map_or(0, |r| r.end);
        let (staged_parts, staged_links) = w.staged.split_at_mut(staged_of_parts);

        // The parts.
        let plain = Plain {
            stages,
            times,
            port_b: [&w.ahead[0], &w.ahead[1]],
            boundary: &self.boundary_regular,
            alpha_regular: self.alpha_regular,
            together,
            outputs,
            magnitudes: (!self.diodes.is_empty()).then_some(&self.magnitudes[..]),
        };
        let mut counts = Counts::default();
        let mut failed = None;
        let mut plain_peaks: &mut [(f64, f64)] = match self.each.as_mut() {
            Some(each) if !each.plain_peaks.is_empty() => &mut each.plain_peaks[..],
            _ => &mut [],
        };
        if self.part_groups.len() == 2 {
            let mut group = PartGroup {
                first_part: 0,
                parts: &layout.parts,
                elements: part_elements,
                lu: &mut lu.parts,
                versions: &mut self.versions,
                b: &mut w.b,
                x_first: &mut w.x_first,
                x: &mut w.x,
                staged: staged_parts,
                part_peaks: plain_peaks,
                counts: Counts::default(),
                error: None,
            };
            group.run(&plain);
            counts = group.counts;
            failed = group.error;
        } else {
            let mut groups = Vec::with_capacity(self.part_groups.len() - 1);
            {
                let mut elements = part_elements;
                let mut lus = &mut lu.parts[..];
                let mut versions = &mut self.versions[..];
                let (mut b, mut x_first, mut x) = (&mut w.b[..], &mut w.x_first[..], &mut w.x[..]);
                let mut staged = staged_parts;
                for bounds in self.part_groups.windows(2) {
                    let parts = &layout.parts[bounds[0]..bounds[1]];
                    let (first, last) = (&parts[0], &parts[parts.len() - 1]);
                    let unknowns = last.unknowns.end - first.unknowns.start;
                    let values = outputs.staged_of_parts[bounds[1] - 1].end
                        - outputs.staged_of_parts[bounds[0]].start;
                    let group_peaks = if plain_peaks.is_empty() {
                        &mut [][..]
                    } else {
                        take(&mut plain_peaks, parts.len())
                    };
                    groups.push(std::sync::Mutex::new(PartGroup {
                        first_part: bounds[0],
                        parts,
                        elements: take(&mut elements, last.elements.end - first.elements.start),
                        lu: take(&mut lus, parts.len()),
                        versions: take(&mut versions, parts.len()),
                        b: take(&mut b, unknowns),
                        x_first: take(&mut x_first, unknowns),
                        x: take(&mut x, unknowns),
                        staged: take(&mut staged, values),
                        part_peaks: group_peaks,
                        counts: Counts::default(),
                        error: None,
                    }));
                }
            }
            let run = |g: usize| groups[g].lock().expect("no other thread").run(&plain);
            match &mut self.pool {
                Some(pool) if groups.len() > 1 && on_threads > 1 => {
                    let threads = self.plain_pool_threads.min(on_threads);
                    self.threads_used.set(self.threads_used.get().max(threads));
                    pool.run_on(threads, groups.len(), &run)
                }
                _ => (0..groups.len()).for_each(run),
            }
            for group in groups {
                let group = group.into_inner().expect("no other thread");
                counts.merge(&group.counts);
                if failed.is_none() {
                    failed = group.error;
                }
            }
        }
        if let Some((p, error, t)) = failed {
            // What the other parts counted in this step depends on how far
            // they came: it is left out.
            return Err(self.part_error(p, error, t));
        }
        if let Some(each) = self.each.as_mut() {
            each.absorb_plain_peaks();
        }

        // The links.
        if !layout.links.is_empty() {
            let after = AfterParts {
                stages,
                times,
                next_times,
                x: [if count == 1 { &w.x } else { &w.x_first }, &w.x],
                outputs,
            };
            let [ahead_first, ahead_last] = &mut w.ahead;
            if self.link_groups.len() == 2 {
                let mut group = LinkGroup {
                    first_link: 0,
                    links: &layout.links,
                    elements: link_elements,
                    port_x: &mut w.port_x,
                    port_b: [&mut ahead_first[..], &mut ahead_last[..]],
                    staged: staged_links,
                };
                group.run(&after);
            } else {
                let mut groups = Vec::with_capacity(self.link_groups.len() - 1);
                let mut elements = link_elements;
                let mut port_x = &mut w.port_x[..];
                let (mut ahead_first, mut ahead_last) = (&mut ahead_first[..], &mut ahead_last[..]);
                let mut staged = staged_links;
                for bounds in self.link_groups.windows(2) {
                    let links = &layout.links[bounds[0]..bounds[1]];
                    let ports = links[links.len() - 1].buffer.end - links[0].buffer.start;
                    let values = outputs.staged_of_links[bounds[1] - 1].end
                        - outputs.staged_of_links[bounds[0]].start;
                    groups.push(std::sync::Mutex::new(LinkGroup {
                        first_link: bounds[0],
                        links,
                        elements: take(&mut elements, links.len()),
                        port_x: take(&mut port_x, ports),
                        port_b: [take(&mut ahead_first, ports), take(&mut ahead_last, ports)],
                        staged: take(&mut staged, values),
                    }));
                }
                let run = |g: usize| groups[g].lock().expect("no other thread").run(&after);
                match &mut self.pool {
                    Some(pool) if groups.len() > 1 && on_threads > 1 => {
                        let threads = self.plain_pool_threads.min(on_threads);
                        self.threads_used.set(self.threads_used.get().max(threads));
                        pool.run_on(threads, groups.len(), &run)
                    }
                    _ => (0..groups.len()).for_each(run),
                }
            }
        }
        w.ahead_ready = true;
        self.place_outputs(w, false);
        stats.solves += count as u64;
        if !counts.is_empty() {
            self.count(&counts, stats);
        }
        if !self.diodes.is_empty() {
            self.peaks = (
                self.peaks.0.max(counts.peaks.0),
                self.peaks.1.max(counts.peaks.1),
            );
        }
        self.measure_signals(w);
        Ok(())
    }

    /// Puts the outputs and measured quantities that the parts and links of
    /// a divided circuit computed (`Work::staged`) in their places, and
    /// computes those of node voltages of several parts. With `link_ends`,
    /// the links compute theirs from the currents at their ends
    /// (`LinkEnds::current_at_grid`) first.
    fn place_outputs(&self, w: &mut Work, link_ends: bool) {
        let outputs = self.outputs.as_ref().expect("a divided circuit");
        if link_ends {
            for (l, owned) in outputs.of_links.iter().enumerate() {
                let ends = self.elements[self.layout.links[l].element]
                    .link_ends_ref()
                    .expect("a link with separate ends");
                let staged = &mut w.staged[outputs.staged_of_links[l].clone()];
                for o in owned {
                    staged[o.staged] = eval_terms(&o.terms, &w.x, |_, k| ends.current_at_grid(k));
                }
            }
        }
        let rows = self.probes.len();
        for (&v, &destination) in w.staged.iter().zip(&outputs.destinations) {
            if destination < rows {
                w.row[destination] = v;
            } else {
                w.measured[destination - rows] = v;
            }
        }
        for (destination, terms) in &outputs.of_circuit {
            let v = eval_terms(terms, &w.x, |_, _| unreachable!("currents have an owner"));
            if *destination < rows {
                w.row[*destination] = v;
            } else {
                w.measured[*destination - rows] = v;
            }
        }
    }

    /// Updates the states of every element from the solution `w.x` of
    /// `stage`: the parts, then the links.
    #[inline]
    fn advance(&mut self, stage: &Stage, w: &mut Work) {
        if self.layout.is_whole() {
            for e in self.elements.iter_mut() {
                e.advance(stage, &w.x);
            }
            return;
        }
        self.advance_parts(stage, w);
    }

    /// `advance` for a divided circuit.
    #[inline(never)]
    fn advance_parts(&mut self, stage: &Stage, w: &mut Work) {
        for part in &self.layout.parts {
            let x = &w.x[part.unknowns.clone()];
            for e in &mut self.elements[part.elements.clone()] {
                e.advance(stage, x);
            }
        }
        for link in &self.layout.links {
            let x = &mut w.port_x[link.buffer.clone()];
            for (v, &unknown) in x.iter_mut().zip(&link.ports) {
                *v = w.x[unknown];
            }
            self.elements[link.element].advance(stage, x);
        }
    }

    /// Records the outputs and the measured quantities of a stage solution.
    /// Call before `advance`. The signal columns are filled by `emit`.
    ///
    /// Whether the circuit is divided is asked once per row, not once per
    /// current (`Layout::with`): asked in the innermost loop, it cost 2 % of
    /// the step of a circuit of four unknowns (219 against 215 ns for the
    /// buck converter of `tests/power_electronics.rs`).
    ///
    /// The solution of a part that takes the stage coefficient of a longer one lies
    /// ahead of its time; the currents that are states are given at that time
    /// (`Element::share_of_current`).
    fn record(&self, t: f64, stage: &Stage, w: &mut Work) {
        if let Some(share) = self.row_share {
            self.record_by(w, |e, k, x| {
                self.layout.with(e, x, |x| {
                    let of = &self.elements[e];
                    of.share_of_current(k, of.current(k, t, stage, x), share)
                })
            });
            return;
        }
        if self.layout.is_whole() {
            self.record_by(w, |e, k, x| self.elements[e].current(k, t, stage, x));
        } else {
            self.record_by(w, |e, k, x| {
                self.layout
                    .with(e, x, |x| self.elements[e].current(k, t, stage, x))
            });
        }
    }

    /// `record` with `current(e, k, x)`, the `k`-th current of element `e`
    /// in the solution `x` over the unknowns of the circuit.
    #[inline(always)]
    fn record_by(&self, w: &mut Work, current: impl Fn(usize, usize, &[f64]) -> f64) {
        let x = &w.x[..];
        let value = |terms: &[Term]| eval_terms(terms, x, |e, k| current(e, k, x));
        for (p, out) in self.probes.iter().zip(w.row.iter_mut()) {
            if let Probe::Terms(terms) = p {
                *out = value(terms);
            }
        }
        for (terms, out) in self.measurements.iter().zip(w.measured.iter_mut()) {
            *out = value(terms);
        }
    }

    /// Fills the signal columns, buffers the row, and flushes to the sink in
    /// batches of `OUTPUT_BATCH`.
    #[inline(always)]
    fn emit<F>(
        &self,
        t: f64,
        w: &mut Work,
        sink: &mut F,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        for (p, out) in self.probes.iter().zip(w.row.iter_mut()) {
            if let Probe::Signal(i) = *p {
                *out = self.controls.values[i];
            }
        }
        self.emit_row(t, w, sink, stats)
    }

    /// Buffers `w.row` (already populated including any signal columns) at time
    /// `t` and flushes to the sink in batches of `OUTPUT_BATCH`.
    pub(in crate::sim) fn emit_row<F>(
        &self,
        t: f64,
        w: &mut Work,
        sink: &mut F,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        w.out_times.push(t);
        w.out_values.extend_from_slice(&w.row);
        w.growth.note(&w.row);
        if w.out_times.len() >= OUTPUT_BATCH {
            Self::flush_output(w, sink, stats)?;
        }
        Ok(())
    }

    /// Hands any buffered output rows to `sink`, timing the batch as a whole.
    fn flush_output<F>(w: &mut Work, sink: &mut F, stats: &mut RunStats) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        if w.out_times.is_empty() {
            return Ok(());
        }
        let started = Stopwatch::start();
        let cols = w.row.len();
        let mut written = 0;
        let mut err = None;
        if cols == 0 {
            for &t in &w.out_times {
                if let Err(e) = sink(t, &[]) {
                    err = Some(e);
                    break;
                }
                written += 1;
            }
        } else {
            for (&t, row) in w.out_times.iter().zip(w.out_values.chunks_exact(cols)) {
                if let Err(e) = sink(t, row) {
                    err = Some(e);
                    break;
                }
                written += 1;
            }
        }
        w.out_times.clear();
        w.out_values.clear();
        stats.rows += written;
        stats.timing.output_s += started.elapsed_s();
        match err {
            Some(e) => Err(SimError::Output(e)),
            None => Ok(()),
        }
    }

    /// Solves the stages of one step from t0 to t1 with fixed switch states.
    /// Each stage is solved until the operating points agree with its
    /// solution, which replaces `lu` when a stamp changed.
    fn attempt(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        t0: f64,
        t1: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        debug_assert!(self.look == Look::Nothing);
        self.crossings.start_valid = false;
        for (k, stage) in stages.iter().enumerate() {
            let last = k + 1 == stages.len();
            let t = if last {
                t1
            } else {
                t0 + stage.time_fraction * (t1 - t0)
            };
            self.solve(lu, stage, t, w, stats)?;
            if last {
                if !self.keeps_row {
                    self.record(t, stage, w);
                }
                self.keep_peaks(stage, w);
            }
            self.advance(stage, w);
            if last {
                self.measure_signals(w);
            }
        }
        Ok(())
    }

    /// Takes the solution of the last stage of a step in for the thresholds of the
    /// diodes (`tolerance`).
    #[inline(always)]
    fn keep_peaks(&mut self, stage: &Stage, w: &Work) {
        // The solution at t = 0+ uses a negligible interval eps = 1e-6 h,
        // where inconsistent initial conditions produce impulse spikes
        // (L*I/eps, C*dV/eps). Do not let those spikes set the diode /
        // thyristor thresholds for the rest of the run (#73).
        // Nor those of the short parts (`Guard::short_parts`).
        if !self.diodes.is_empty() && !stage.is_initial() && !self.guard.short_parts {
            let (v, i) = self.magnitudes(&w.x);
            self.peaks = (self.peaks.0.max(v), self.peaks.1.max(i));
        }
    }

    /// Reads the measured quantities that are signals of elements. They
    /// belong to the point the elements have been advanced to: call after
    /// `advance` of the last stage.
    fn measure_signals(&self, w: &mut Work) {
        for &(slot, k) in &self.measured_signals {
            w.measured[slot] = self.element_signal(k);
        }
    }

    fn map_control_error(t: f64, e: ControlError) -> SimError {
        match e {
            ControlError::LoopNotConverged { blocks } => SimError::ControlLoopNotConverged {
                time_s: t,
                blocks,
                iterations: MAX_LOOP_ITERATIONS,
            },
            ControlError::NotFinite { signal, block_type } => SimError::SignalNotFinite {
                time_s: t,
                signal,
                block_type,
            },
            ControlError::Dll {
                block,
                function,
                message,
            } => SimError::Dll {
                time_s: t,
                block,
                function,
                message,
            },
        }
    }

    /// Evaluates the control blocks at the grid point `t`, on the measured
    /// quantities of its solution.
    fn evaluate_controls(
        &mut self,
        t: f64,
        measured: &[f64],
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let started = self.detail_timing.then(Stopwatch::start);
        let result = self.controls.evaluate(t, measured);
        stats.control_loop_iterations = self.controls.loop_iterations;
        if let Some(started) = started {
            stats.timing.control_s += started.elapsed_s();
        }
        result.map_err(|e| Self::map_control_error(t, e))
    }

    /// Evaluates controls at grid point `t`, optionally invoking `controller`
    /// after previewing fresh measurements and upstream blocks, and holding
    /// the latest overrides across intermediate ZOH steps.
    fn evaluate_controls_with_controller<C: ControllerHook>(
        &mut self,
        t: f64,
        call_controller: bool,
        w: &mut Work,
        stats: &mut RunStats,
        controller: &mut C,
    ) -> Result<(), SimError> {
        let started = self.detail_timing.then(Stopwatch::start);
        let result = if call_controller {
            if !self.controls.is_empty() {
                self.controls
                    .evaluate_preview_state(t, &w.measured, &w.overrides)
                    .map_err(|e| Self::map_control_error(t, e))?;
            }
            for (p, out) in self.probes.iter().zip(w.row.iter_mut()) {
                if let Probe::Signal(i) = *p {
                    *out = self.controls.values[i];
                }
            }
            w.controller_updates.clear();
            controller
                .call(t, &w.row, &self.controls.values, &mut w.controller_updates)
                .map_err(|message| SimError::Controller { time_s: t, message })?;
            let n_signals = self.controls.names().len();
            for &(sig_idx, val) in &w.controller_updates {
                if sig_idx >= n_signals {
                    return Err(SimError::Controller {
                        time_s: t,
                        message: format!(
                            "signal index {sig_idx} is out of range (model has {n_signals} control signals)"
                        ),
                    });
                }
                if !val.is_finite() {
                    return Err(SimError::Controller {
                        time_s: t,
                        message: format!(
                            "controller returned non-finite value ({val}) for signal \"{}\"",
                            self.controls.names()[sig_idx]
                        ),
                    });
                }
                if let Some(existing) = w.overrides.iter_mut().find(|(idx, _)| *idx == sig_idx) {
                    existing.1 = val;
                } else {
                    w.overrides.push((sig_idx, val));
                }
            }
            if self.controls.is_empty() {
                Ok(())
            } else {
                self.controls
                    .evaluate_with_overrides(t, &w.measured, &w.overrides)
                    .map_err(|e| Self::map_control_error(t, e))
            }
        } else if !self.controls.is_empty() {
            self.controls
                .evaluate_with_overrides(t, &w.measured, &w.overrides)
                .map_err(|e| Self::map_control_error(t, e))
        } else {
            Ok(())
        };
        stats.control_loop_iterations = self.controls.loop_iterations;
        if let Some(started) = started {
            stats.timing.control_s += started.elapsed_s();
        }
        result
    }

    /// Like `attempt`, for a part of a step in which zero crossings are
    /// placed (`locate`). The zero-crossing functions are evaluated at the
    /// start of the part (when `start_known`: `w.x` is the solution there
    /// and no action followed it), after every stage and at the end;
    /// the crossings found are left in `self.located` and the earliest
    /// fraction is returned. When `stop_before` is given and that fraction
    /// lies before it, the last stage is not advanced: the part is to be
    /// solved again up to the crossing. A value that contradicts the state after a
    /// stage before the last is a crossing also where the state holds again at the
    /// end (`Crossings::locate`).
    #[allow(clippy::too_many_arguments)]
    fn attempt_located(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        t0: f64,
        t1: f64,
        locate: bool,
        start_known: bool,
        stop_before: Option<f64>,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<f64>, SimError> {
        let locate = locate && self.crossings.any_watching(&self.elements);
        let mut found: Option<f64> = None;
        let (mut fractions, mut before_last) = ([0.0; 2], 0);
        let looks = self.look != Look::Nothing;
        if locate {
            self.located.clear();
            if start_known && !self.crossings.start_valid {
                self.crossings
                    .evaluate(&self.elements, &self.layout, &w.x, None, split::At::Start);
            }
        } else {
            self.crossings.start_valid = false;
        }
        for (k, stage) in stages.iter().enumerate() {
            let last = k + 1 == stages.len();
            let t = if last {
                t1
            } else {
                t0 + stage.time_fraction * (t1 - t0)
            };
            self.solve(lu, stage, t, w, stats)?;
            if locate && !last {
                let at = [split::At::Stage, split::At::Second][k];
                self.crossings
                    .evaluate(&self.elements, &self.layout, &w.x, None, at);
                if self.crossings.near_action {
                    self.crossings.note_conducting(&self.elements, 0);
                }
                if start_known && self.crossings.turned(at) || self.crossings.against(at) {
                    let tol = self.tolerance(&w.x, &w.b, lu);
                    self.crossings
                        .evaluate(&self.elements, &self.layout, &w.x, Some(&tol), at);
                }
                fractions[k] = stage.time_fraction;
                before_last = k + 1;
            }
            if !last {
                if looks {
                    self.look_at(lu, stage, (k == 0, false), (0.0, 0.0), &mut None, w);
                }
            } else {
                // The largest values of the last solution, and the thresholds that follow
                // from them: what looks at that solution takes them from here.
                let watches = !self.diodes.is_empty() && !stage.is_initial();
                let (mut largest, mut tol) = ((0.0, 0.0), None);
                if watches || locate || looks {
                    largest = self.magnitudes(&w.x);
                }
                if looks && self.look_at(lu, stage, (k == 0, true), largest, &mut tol, w) {
                    return Ok(None);
                }
                if locate {
                    let tol = tol.unwrap_or_else(|| self.tolerance_from(largest, &w.x, &w.b, lu));
                    self.crossings.evaluate(
                        &self.elements,
                        &self.layout,
                        &w.x,
                        Some(&tol),
                        split::At::End,
                    );
                    self.crossings.locate(
                        start_known,
                        &fractions[..before_last],
                        &mut self.located,
                    );
                    if let Some(share) = self.row_share {
                        let wide = (t1 - t0) / share;
                        let sooner = !start_known && wide < split::SAFE_PART * self.h;
                        split::within_part(share, sooner, &mut self.located);
                    }
                    if self.guard.excess {
                        let (crossings, elements) = (&self.crossings, &self.elements);
                        self.located.retain(|l| {
                            elements[crossings.function(l.0).0].always_watching_events()
                        });
                    }
                    found = self.located.iter().map(|l| l.1).reduce(f64::min);
                    if let (Some(theta), Some(limit)) = (found, stop_before) {
                        if theta < limit {
                            return Ok(found);
                        }
                    }
                    self.crossings.accept();
                }
                if !self.keeps_row {
                    self.record(t, stage, w);
                }
                // As in `keep_peaks`.
                if watches && !self.guard.short_parts {
                    let (v, i) = largest;
                    self.peaks = (self.peaks.0.max(v), self.peaks.1.max(i));
                }
            }
            self.advance(stage, w);
            if last {
                self.measure_signals(w);
            }
        }
        Ok(found)
    }

    /// Sends the switching events to `receive` during the run, in their order,
    /// whenever 4,096 of them wait, instead of keeping them all: the memory
    /// does not grow with the number of actions. [`RunStats::events`] then
    /// holds the last events, those not sent, also after a failure. An error
    /// of `receive` ends the run ([`SimError::Output`]).
    #[doc(hidden)]
    pub fn send_events_to(
        &mut self,
        receive: impl FnMut(Vec<SwitchEvent>) -> std::io::Result<()> + Send + 'static,
    ) {
        self.send_events_by(report::EVENT_BUFFER, receive);
    }

    /// `send_events_to` with the number of waiting events (the tests take a
    /// small one).
    fn send_events_by(
        &mut self,
        buffer: usize,
        receive: impl FnMut(Vec<SwitchEvent>) -> std::io::Result<()> + Send + 'static,
    ) {
        self.event_receiver = Some(report::EventReceiver {
            receive: Box::new(receive),
            buffer,
        });
    }

    /// What the attempt looks for (`Look`) in the solution of `stage`, the first or
    /// the last one of a step: true when the step is to be discarded. `largest`: its
    /// `magnitudes`; `tol`: its thresholds, where they were needed.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn look_at(
        &mut self,
        lu: &Lu,
        stage: &Stage,
        (first, last): (bool, bool),
        largest: (f64, f64),
        tol: &mut Option<Tolerance>,
        w: &Work,
    ) -> bool {
        let x = &w.x;
        let looks = matches!(self.look, Look::Overshoot | Look::Trial);
        if !last {
            if first && looks {
                let elements = &self.elements;
                self.guard
                    .begin(|i, give| elements[i].starts(give), |i| elements[i].curve());
            } else if self.look == Look::Overshoot {
                let elements = &self.elements;
                self.guard.pass(|i| elements[i].curve());
            }
            return false;
        }
        if first {
            self.guard.one_stage();
        }
        // What a solution can overshoot into, first: most have not moved, and the
        // states need not be asked then.
        let (mut moved_on, mut contradicted) = (false, false);
        let looks = looks && stage.c != 0.0 && !stage.is_initial();
        if looks {
            moved_on = self.guard.moved_on(|i| self.elements[i].curve());
            contradicted = self.guard.has_diodes() && {
                let tol = tol.insert(self.tolerance_from(largest, x, &w.b, lu));
                let bad = |&e: &usize| self.inconsistent(e, x, tol);
                self.diodes.iter().any(bad)
            };
        }
        let (layout, elements, guard) = (&self.layout, &self.elements, &mut self.guard);
        let states = |i: usize, give: &mut dyn FnMut(State)| {
            layout.with(i, x, |x| elements[i].states(stage, x, give));
        };
        let mut overshot = false;
        if moved_on || contradicted || looks && guard.has_passed() {
            overshot = guard.overshoots(stage, states, moved_on, contradicted);
        } else if looks {
            guard.keep_largest(|i, give| elements[i].starts(give));
        }
        self.overshot = match self.look {
            Look::Nothing => false,
            Look::Overshoot => overshot,
            Look::Trial => {
                guard.tried = overshot;
                true
            }
            Look::Rest => guard.rests(stage, states),
            Look::Error => guard.too_long(stage, states, |i| elements[i].curve()),
        };
        self.overshot
    }

    /// `Guard::note_segments` before a step of the trapezoidal rule, which
    /// has one stage, and before a short part (`Guard::too_long`).
    fn note_segments(&mut self, kind: StepKind) {
        let three = kind == StepKind::AfterCorner;
        self.guard.three_stages = three;
        if three
            || kind == StepKind::Graded
            || (kind == StepKind::Regular && self.method == Method::Trapezoidal)
        {
            let elements = &self.elements;
            self.guard.note_segments(|i| elements[i].curve());
        }
    }

    /// `Element::save` (or with `restore`, `Element::restore`) for every
    /// element.
    fn save(&mut self, restore: bool) {
        for e in self.elements.iter_mut() {
            if restore {
                e.restore();
            } else {
                e.save();
            }
        }
    }

    /// `attempt_located` for a step or a part of one from `t0` to `t1`, whose factors
    /// `matrix` holds. With `kind`, the kind of its stages, the last solution is looked
    /// at. When it overshoots into an element that keeps it (`overshoot.rs`), it is
    /// discarded, the elements are back at the start and `Guard::divide` asks for short
    /// parts. `saved` says that the elements were saved at the start, and is set when
    /// they have been; `start` is the solution there, empty where it is not known.
    #[allow(clippy::too_many_arguments)]
    fn attempt_guarded(
        &mut self,
        matrix: &mut Matrix,
        stages: &Stages,
        part: &Part,
        kind: Option<StepKind>,
        (t0, t1, at_grid_point): (f64, f64, bool),
        locate: bool,
        start_known: bool,
        stop_before: Option<f64>,
        (saved, start): (&mut bool, &[f64]),
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<f64>, SimError> {
        let hidden = kind.is_some_and(|k| k.hides_overshoot(self.method));
        // Only the first stage of a step may move nothing that the stages read.
        let (_, before) = part.stages().split_last().expect("a step has stages");
        let moves = hidden || self.stage_history || before.iter().any(|s| s.commit);
        if kind.is_some() && moves && !*saved {
            self.save(false);
            *saved = true;
        }
        self.look = match kind {
            Some(_) if hidden => Look::Rest,
            Some(_) => Look::Overshoot,
            None => Look::Nothing,
        };
        let mut attempt = |sim: &mut Self,
                           matrix: &mut Matrix,
                           stats: &mut RunStats,
                           part: &Part,
                           again: bool| {
            if again {
                sim.save(true);
                if !start.is_empty() {
                    w.x.copy_from_slice(start);
                }
                if stages.fraction(t0, t1) < 1.0 || sim.stage_history {
                    for e in sim.elements.iter_mut() {
                        e.begin_part(t0, t1, at_grid_point);
                    }
                }
            }
            let made = sim.set_matrix(matrix, part.alpha(), false, t0, stages, stats);
            made.and_then(|()| {
                sim.attempt_located(
                    &mut matrix.lu,
                    part.stages(),
                    t0,
                    t1,
                    locate,
                    start_known,
                    stop_before,
                    w,
                    stats,
                )
            })
        };
        let found = attempt(self, matrix, stats, part, false);
        self.look = Look::Nothing;
        let found = found?;
        if !std::mem::take(&mut self.overshot) {
            return Ok(found);
        }
        if !*saved {
            // The first stage has moved nothing that the stages read.
            self.save(false);
            *saved = true;
        }
        if hidden {
            self.look = Look::Trial;
            let graded = stages.part(StepKind::Graded, stages.fraction(t0, t1));
            let tried = attempt(self, matrix, stats, &graded, true);
            self.look = Look::Nothing;
            self.overshot = false;
            // Where this trial has no solution the run ends: the half steps can hide
            // an overshoot, and nothing would tell of it.
            if let Err(e) = tried {
                // Under the trapezoidal rule the trial has 1.7 times the stage
                // coefficient of the step: near the limit of E208 it is refused where
                // the step is not. The half steps stay, and W226 says so.
                let stays = self.method == Method::Trapezoidal && e.of_trial();
                if !stays || !matrix.lu.forget_refusals() {
                    return Err(e);
                }
                matrix.alpha = f64::NAN;
                self.guard.tried = false;
                let message = e.to_diagnostic().message;
                (stats.passed_over).add(parts::WentOn::Unchecked, t0, &message);
            }
            if !self.guard.tried {
                return attempt(self, matrix, stats, part, true);
            }
        }
        self.save(true);
        self.guard.solve_again(t0, self.h);
        Ok(None)
    }

    /// One of the short parts of `ladder`, from `t0` to `t1`, whose factors `lu` holds:
    /// `None` when its error is too large. The elements, saved before, are then back at
    /// its start.
    #[allow(clippy::too_many_arguments)]
    fn attempt_short(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        ladder: &mut Ladder,
        (t0, t1, at_grid_point): (f64, f64, bool),
        locate: bool,
        start_known: bool,
        stop_before: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<Option<f64>>, SimError> {
        let length = t1 - t0;
        self.guard.short_part(t0, length, ladder);
        self.guard.ends_step = at_grid_point;
        self.look = Look::Error;
        let stop = Some(stop_before);
        let found = self.attempt_located(lu, stages, t0, t1, locate, start_known, stop, w, stats);
        self.look = Look::Nothing;
        let found = found?;
        if std::mem::take(&mut self.overshot) {
            self.save(true);
            ladder.shorten(length);
            return Ok(None);
        }
        ladder.taken(length, self.guard.error);
        Ok(Some(found))
    }

    /// Runs the simulation. `sink` receives the time and the recorded values
    /// of every output row, starting with t = 0.
    pub fn run<F>(self, sink: F) -> Result<RunStats, SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        let (stats, result) = self.run_with_stats(sink);
        result.map(|_| stats)
    }

    /// Like `run`, but a run that fails also returns what it counted up to
    /// the failure: the switching events before a singular matrix are often
    /// its cause.
    pub fn run_with_stats<F>(self, sink: F) -> (RunStats, Result<(), SimError>)
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        self.run_with_stats_inner(sink, 1, NoController, NoObserver)
    }

    /// Like `run_with_stats`, invoking `on_step` with wall-clock timing after
    /// every step (or windowed multi-step chunk) for benchmarking.
    ///
    /// `on_step` is called only after both the solve and any output emission
    /// for that step or chunk succeed. If `sink` returns an I/O error during a
    /// mid-run flush, the failing step or chunk is not delivered to `on_step`
    /// (so observed counts sum to `stats.steps` minus that step or chunk),
    /// whereas an error during the final post-loop flush occurs after all
    /// steps have already been reported.
    #[doc(hidden)]
    pub fn run_with_step_observer<F, O>(
        self,
        sink: F,
        on_step: O,
    ) -> (RunStats, Result<(), SimError>)
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        O: FnMut(StepTimingRecord),
    {
        self.run_with_stats_inner(sink, 1, NoController, FnObserver(on_step))
    }

    /// Runs the simulation with an external controller called at `t = 0` and
    /// every `interval_steps` steps, holding its latest signal overrides with
    /// zero-order hold in between.
    pub fn run_with_controller<F, C>(
        self,
        sink: F,
        interval_steps: u64,
        controller: C,
    ) -> Result<RunStats, SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: FnMut(f64, &[f64], &[f64], &mut Vec<(usize, f64)>) -> Result<(), String>,
    {
        let (stats, result) = self.run_with_stats_and_controller(sink, interval_steps, controller);
        result.map(|_| stats)
    }

    /// Like `run_with_controller`, returning statistics even if the run fails.
    pub fn run_with_stats_and_controller<F, C>(
        self,
        sink: F,
        interval_steps: u64,
        controller: C,
    ) -> (RunStats, Result<(), SimError>)
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: FnMut(f64, &[f64], &[f64], &mut Vec<(usize, f64)>) -> Result<(), String>,
    {
        if interval_steps == 0 {
            return (
                RunStats::default(),
                Err(SimError::Controller {
                    time_s: 0.0,
                    message: "control interval_steps must be at least 1".to_string(),
                }),
            );
        }
        self.run_with_stats_inner(sink, interval_steps, FnController(controller), NoObserver)
    }

    fn run_with_stats_inner<F, C, O>(
        mut self,
        mut sink: F,
        interval_steps: u64,
        mut controller: C,
        mut observer: O,
    ) -> (RunStats, Result<(), SimError>)
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: ControllerHook,
        O: StepObserver,
    {
        let started = Stopwatch::start();
        let mut stats = RunStats::default();
        // One call for both starts: a second one here would keep the compiler
        // from building the time loop into this function.
        let result = loop {
            let result = self.run_loop_with_controller_and_observer(
                &mut sink,
                interval_steps,
                &mut controller,
                &mut observer,
                &mut stats,
            );
            // Nothing has left the run yet: no row, no event, no call of the
            // controller. A second start is the last.
            match self.built_again() {
                Some(again) => {
                    self = again;
                    stats = RunStats::default();
                }
                None => break result,
            }
        };
        // The DLLs end also after a failure.
        self.finish_dlls(&mut stats);
        let t = &mut stats.timing;
        t.total_s = started.elapsed_s();
        t.solve_s = (t.total_s - t.factorize_s - t.output_s).max(0.0);
        if self.detail_timing {
            let (part_calls, part_s) = self
                .each
                .as_ref()
                .map_or((0, 0.0), each::Each::preview_timing);
            t.control_preview_calls = self.controls.preview_calls() + part_calls;
            t.control_preview_s = self.controls.preview_seconds() + part_s;
            LAST_DETAIL_CONTROL_S.with(|c| c.set(t.control_s));
        }
        (stats, result)
    }

    /// The circuit for a second start from the steady state, with refined
    /// phasors, after t = 0+ was refused where a set of nodes is weakly held
    /// (`start_again`). The rounding of the phasors leaves a difference
    /// between the currents of the inductances around the set, of which t =
    /// 0+ makes a voltage; refined phasors from the first would change the
    /// states of runs that need no sums. The circuit is built again from the
    /// model, so that nothing of the first start (states, operating points,
    /// controls, counts, events) reaches the second but why it was refused:
    /// that takes no other path in the second, and only forbids it to end t =
    /// 0+ with a solution that nothing confirms.
    ///
    /// The same, without a refusal, where the row of t = 0 departed from the
    /// steady state (`departs`). A start that is then refused is made once more.
    #[cold]
    fn built_again(&mut self) -> Option<Simulator> {
        if let Some(again) = self.again.take() {
            return Some(*again);
        }
        let refused = self.start_again.take()?;
        if self.refused_before.is_some() {
            return None;
        }
        self.built_anew(Some(refused))
    }

    /// The circuit built again from the model for a start with refined phasors,
    /// with what the caller set. `None` without the model (`trial_model`).
    #[cold]
    fn built_anew(&mut self, refused: Option<Box<parts::NotUnique>>) -> Option<Simulator> {
        let model = self.trial_model.as_ref()?;
        let prepared = PreparedModel::new(model, std::path::Path::new("")).ok()?;
        let mut again = Simulator::prepared(prepared).ok()?;
        again.refused_before = refused;
        again.refined = true;
        again.threads = self.threads;
        again.exact_threads = self.exact_threads;
        again.thread_search = self.thread_search;
        again.plain = self.plain;
        again.detail_timing = self.detail_timing;
        again.start_trial_wanted = self.start_trial_wanted;
        again.whole_switching = self.whole_switching;
        again.part_order = self.part_order;
        again.max_chunk = self.max_chunk;
        again.event_receiver = self.event_receiver.take();
        #[cfg(test)]
        {
            again.disable_part_controls = self.disable_part_controls;
            start::tests::second_start();
        }
        Some(again)
    }

    /// Ends the use of the DLLs of the dll blocks: their reports, and W320
    /// for the messages they returned and for a failed `Model_Terminate`.
    fn finish_dlls(&mut self, stats: &mut RunStats) {
        stats.dlls = self.controls.finish_dlls();
        for r in &stats.dlls {
            if r.messages > 0 {
                stats.warnings.push(Diagnostic::warning(
                    "W320",
                    r.block.clone(),
                    format!(
                        "the DLL of \"{}\" returned a message {} times (return value 1); the \
                         first: {}",
                        r.block,
                        r.messages,
                        r.first_message.as_deref().unwrap_or("")
                    ),
                    "The DLL reports something it wants to be known, such as a parameter it \
                     changed; the run went on. Read its documentation for the message.",
                ));
            }
            if let Some(e) = &r.terminate_error {
                stats.warnings.push(Diagnostic::warning(
                    "W320",
                    r.block.clone(),
                    format!(
                        "the DLL of \"{}\" returned an error from Model_Terminate: {e}",
                        r.block
                    ),
                    "The run is complete; the DLL may not have released what it allocated. Read \
                     its documentation for the message.",
                ));
            }
        }
    }

    /// Rounding allowed when a time is compared with a grid point: a small
    /// part of the step, or the rounding of the grid time itself in a long
    /// run.
    fn time_tolerance(&self, t: f64) -> f64 {
        split::time_tolerance(self.h, t)
    }

    #[cfg(test)]
    fn run_loop<F>(&mut self, sink: &mut F, stats: &mut RunStats) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        self.run_loop_with_controller_and_observer(
            sink,
            1,
            &mut NoController,
            &mut NoObserver,
            stats,
        )
    }

    fn run_loop_with_controller<F, C>(
        &mut self,
        sink: &mut F,
        interval_steps: u64,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: ControllerHook,
    {
        self.run_loop_with_controller_and_observer(
            sink,
            interval_steps,
            controller,
            &mut NoObserver,
            stats,
        )
    }

    fn run_loop_with_controller_and_observer<F, C, O>(
        &mut self,
        sink: &mut F,
        interval_steps: u64,
        controller: &mut C,
        observer: &mut O,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: ControllerHook,
        O: StepObserver,
    {
        if std::env::var_os("OPENKEITO_DETAIL_TIMING").is_some() {
            self.detail_timing = true;
        }
        self.controls.set_detail_timing(self.detail_timing);
        let h = self.h;
        let n = self.labels.len();
        stats.unknowns = n;
        stats.linear_solver = self.layout.parts[0].solver.name();
        if self
            .layout
            .parts
            .iter()
            .any(|p| p.solver.name() != stats.linear_solver)
        {
            stats.linear_solver = "mixed";
        }

        let stages = Stages::new(self.method, h);
        for k in 0..self.elements.len() {
            let made = self.made(k);
            let e = &mut self.elements[made];
            e.prepare(&stages)
                .map_err(|detail| SimError::IllConditioned {
                    component: e.name().to_string(),
                    detail,
                })?;
        }
        self.boundary_regular = self.layout.boundary(&self.elements, stages.alpha());
        for (part, links) in self.layout.parts.iter_mut().zip(&self.boundary_regular) {
            part.guard.reset(links.clone());
        }
        self.prepare_each(stats);
        let mut w = Work {
            b: vec![0.0; n],
            x: vec![0.0; n],
            row: vec![0.0; self.probes.len()],
            measured: vec![0.0; self.measurements.len()],
            out_times: Vec::with_capacity(OUTPUT_BATCH),
            out_values: Vec::with_capacity(OUTPUT_BATCH * self.probes.len()),
            growth: growth::Growth::new(1 + self.steps / self.interval.max(1), self.probes.len()),
            // The probe of a start is not watched: it takes two steps.
            alternation: (self.method == model::Method::Trapezoidal && self.probe.is_none())
                .then(|| alternation::Alternation::new(self.steps, self.h, &self.elements)),
            actions: Vec::new(),
            preview: vec![0.0; self.controls.values.len()],
            vertices: Vec::new(),
            port_b: vec![0.0; self.layout.port_count],
            port_x: vec![0.0; self.layout.port_count],
            x_first: vec![0.0; if !self.layout.is_whole() { n } else { 0 }],
            x_start: Vec::new(),
            ahead: [
                vec![0.0; self.layout.port_count],
                vec![0.0; self.layout.port_count],
            ],
            ahead_ready: false,
            staged: vec![0.0; self.outputs.as_ref().map_or(0, |o| o.destinations.len())],
            diode_states: Vec::with_capacity(self.diodes.len()),
            diode_currents: Vec::with_capacity(self.diodes.len()),
            instant_time: f64::NAN,
            instant_states: Vec::with_capacity(self.diodes.len()),
            overrides: Vec::new(),
            controller_updates: Vec::new(),
            points: Vec::new(),
            preview_time: f64::NAN,
        };
        // The threads of the run and their tasks: several groups of parts
        // per thread, so that a thread on a slower core holds up less. The
        // variable OPENKEITO_EXACT_THREADS (set to anything but "" or "0")
        // makes the run use exactly the threads it is given (`use_threads`),
        // for measurements.
        if std::env::var_os("OPENKEITO_EXACT_THREADS").is_some_and(|v| !v.is_empty() && v != "0") {
            self.exact_threads = true;
        }
        self.guard = Guard::new(
            &self.elements,
            0..self.elements.len(),
            !self.diodes.is_empty(),
            self.h,
        );
        self.pool = Pool::new(self.threads_of_run());
        let threads = self.pool.as_ref().map_or(1, Pool::threads);
        let plain_threads = self.plain_threads(threads);
        self.plain_pool_threads = plain_threads;
        let tasks = if plain_threads > 1 {
            4 * plain_threads
        } else {
            1
        };
        self.part_groups = parts::balanced(self.layout.parts.iter().map(parts::work), tasks);
        self.link_groups = parts::balanced(self.layout.links.iter().map(|_| 1), tasks);
        stats.parts = self.layout.parts.len();
        stats.largest_part_unknowns = self.parts().into_iter().max().unwrap_or(0);
        stats.links = self.layout.links.len();
        stats.artificial_lines = self.artificial_lines.clone();
        self.threads_used.set(1);

        // The steady state before t = 0: switches in their initial state,
        // faults not started. Actions at t = 0 then take effect as usual.
        let has_dc_part = self.dc_part.iter().any(|&d| d);
        let mut steady = if self.init_frequency.is_some() || has_dc_part {
            Some(self.steady_state(self.init_frequency, stats)?)
        } else {
            None
        };

        if let Some(a) = w.alternation.as_mut() {
            a.note_rounding(&self.elements);
        }
        let run_result = self.run_steps(
            &stages,
            &mut w,
            &mut steady,
            sink,
            interval_steps,
            controller,
            observer,
            stats,
        );
        let flush_result = Self::flush_output(&mut w, sink, stats);
        self.pool = None;
        stats.threads = self.threads_used.get();
        stats.thread_choice = self.thread_choice_report();
        stats.part_balance = self.part_balance_report();
        run_result?;
        flush_result?;
        if self.again.is_some() {
            return Ok(());
        }
        self.growth_warning(&w.growth, stats);
        self.rounding_hold_warning(stats);
        self.short_reversal_warning(stats);
        self.alternation_warning(w.alternation.as_mut(), stats);
        if let Some(a) = w.alternation.as_mut() {
            a.note_rounding(&self.elements);
        }
        self.held_alternation_warning(w.alternation.as_mut(), stats);
        self.backward_euler_warning(stats);
        self.inconclusive_warning(stats);
        Self::passed_over_warning(stats);
        self.finish(steady.as_ref(), stats);
        Ok(())
    }

    /// W226 for the failures that did not end the run (`parts::WentOn`): one
    /// warning, with the first of each kind.
    fn passed_over_warning(stats: &mut RunStats) {
        let mut said = Vec::new();
        for (how, what, then) in [
            (
                parts::WentOn::Unknown,
                "open gaps and blocking thyristors could not be asked again over a short time \
                 after an instant of switching",
                "Whether one of them should have turned on there is not known, and the run went \
                 on with them open",
            ),
            (
                parts::WentOn::AtOnce,
                "the states of the diodes and gaps did not hold with the gaps decided last",
                "They were settled all at once, and a gap sparked over that another element may \
                 protect",
            ),
            (
                parts::WentOn::Unchecked,
                "a step after a switching action could not be checked for a current or a \
                 voltage that it takes beyond its end, which a diode, a gap or a nonlinear \
                 resistor then keeps",
                "The run went on with the step as it was. If a matrix was refused, a smaller \
                 time_step_s makes that more likely",
            ),
            (
                parts::WentOn::Start,
                "the solution at t = 0+ could not be confirmed by a second one",
                "The run started from it all the same",
            ),
            (
                parts::WentOn::Signals,
                "the solution at t = 0+ before the control signals act has no answer",
                "The controls and the gates of thyristors were given values that rounding had \
                 fixed, and the circuit was solved again with what they did",
            ),
            (
                parts::WentOn::Stay,
                "no voltages could be computed in the usual way for the open gaps and blocking \
                 thyristors at an instant of switching",
                "Computed from the sums of node equations, they turn none of them on, and the run \
                 went on",
            ),
        ] {
            if let Some(failed) = stats.passed_over.message(how) {
                said.push(format!("{what}: {failed}. {then}"));
            }
        }
        if said.is_empty() {
            return;
        }
        let warning = Diagnostic::warning(
            "W226",
            "simulation",
            said.join(". Also, "),
            "Do not rely on the results before you have compared them: values can be wrong by as \
             much as the largest voltage of the run, in one row or in all that follow, and \
             switching instants can have moved. Most often a resistance is far smaller there than \
             all others around it: make it 100 to 1000 times larger or join its two nodes into one, \
             run again and compare.",
        );
        stats.warnings.push(warning);
    }

    /// W224 for the factorizations of the run that the examination for a
    /// unique solution could not decide (`crate::unique`): one warning of
    /// the first and their number.
    fn inconclusive_warning(&self, stats: &mut RunStats) {
        let Some(first) = &stats.first_inconclusive else {
            return;
        };
        let part = &self.layout.parts[first.part];
        let unknown = first
            .name
            .clone()
            .unwrap_or_else(|| self.labels[part.unknowns.start + first.found.unknown].clone());
        let solution = if stats.inconclusive == 1 {
            format!("the solution at t = {:e} s", first.time_s)
        } else {
            format!(
                "the solutions of {} factorizations (the first at t = {:e} s)",
                stats.inconclusive, first.time_s
            )
        };
        let warning =
            crate::unique::inconclusive_warning(&solution, "simulation", &unknown, &first.found);
        stats.warnings.push(warning);
    }

    /// W225 for the derivatives of capacitances and inductances of a
    /// trapezoidal run whose alternation was still growing at the end
    /// (`alternation`): one warning, of the value with the largest
    /// alternation. Not given where W223 is: the growth of a divergence is
    /// not that of an index 3 circuit.
    fn alternation_warning(
        &self,
        alternation: Option<&mut alternation::Alternation>,
        stats: &mut RunStats,
    ) {
        let Some(alternation) = alternation else {
            return;
        };
        if stats.warnings.iter().any(|d| d.code == "W223") {
            return;
        }
        let found = alternation.rising();
        // The first of the largest: the order of the watch, which does not
        // depend on the threads.
        let Some(worst) = alternation::largest(&found) else {
            return;
        };
        let name = self.elements[worst.element].name().to_string();
        let (what, unit) = if worst.current {
            ("current C dv/dt", "A")
        } else {
            ("voltage L di/dt", "V")
        };
        let others = if found.len() > 1 {
            format!(
                " ({} more values of capacitances and inductances do the same)",
                found.len() - 1
            )
        } else {
            String::new()
        };
        let ratio = if worst.ratio.is_finite() {
            format!("{:.1} times that at 55 % of the steps", worst.ratio)
        } else {
            "from 0 at 55 % of the steps".to_string()
        };
        stats.warnings.push(Diagnostic::warning(
            "W225",
            name.clone(),
            format!(
                "the alternation from step to step of the {what} of {name} grows under the \
                 trapezoidal rule: {:.3e} {unit} in the last twentieth of the steps ({ratio}, \
                 {:.0} % of the largest smooth part of the value){others}",
                worst.last,
                100.0 * worst.relative,
            ),
            "A quantity that the circuit fixes algebraically (the current of a capacitor across \
             an ideal voltage, the voltage of an inductor beside an ideal current) keeps an \
             alternation under the trapezoidal rule, whose stability function is -1 at \
             infinity. Where the derivative of that quantity is taken by another one (a \
             capacitor whose voltage contains the voltage of an inductor in a cutset of current \
             sources: an index 3 circuit), the alternation grows by about 4 C a / h at every \
             step, and halving time_step_s does not stop it. Use \"method\": \"2s-dirk\", the \
             default, which damps it.",
        ));
    }

    /// W277 for the derivatives of capacitances and inductances of a
    /// trapezoidal run that alternated from step to step without growing
    /// (`alternation`): one warning, of the value with the largest part. Not
    /// given beside W223 and W225, which say more.
    fn held_alternation_warning(
        &self,
        alternation: Option<&mut alternation::Alternation>,
        stats: &mut RunStats,
    ) {
        let Some(alternation) = alternation else {
            return;
        };
        if stats
            .warnings
            .iter()
            .any(|d| matches!(d.code, "W223" | "W225"))
        {
            return;
        }
        let found = alternation.held();
        let Some(worst) = alternation::largest_held(&found) else {
            return;
        };
        let name = self.elements[worst.element].name().to_string();
        let (what, unit) = if worst.current {
            ("current C dv/dt", "A")
        } else {
            ("voltage L di/dt", "V")
        };
        let others = match found.len() - 1 {
            0 => String::new(),
            1 => " (1 more value of a capacitance or inductance does the same)".to_string(),
            n => format!(" ({n} more values of capacitances and inductances do the same)"),
        };
        stats.warnings.push(Diagnostic::warning(
            "W277",
            name.clone(),
            format!(
                "the {what} of {name} alternates from step to step under the trapezoidal rule, \
                 from about t = {:.6e} s: by +-{:.3e} {unit}, {:.0} % of its largest \
                 value in the steps watched{others}",
                (worst.since + 1) as f64 * self.h,
                worst.amplitude,
                100.0 * worst.relative,
            ),
            "Probably an oscillation of the trapezoidal rule and not of the circuit: the rule \
             does not damp what is faster than the step (after a switching or a step of a \
             source, or behind a line). Use \"method\": \"2s-dirk\", the default, which damps \
             it; a shorter time_step_s alone may not, and can make it larger. A run with 2S-DIRK \
             never gives this warning, so look at the result: put into \"outputs\" the \
             \"branch_current\" of the component for a current C dv/dt, and the \"node_voltage\" \
             of its nodes for a voltage L di/dt. A name such as T1.0, T1:b.1 or T1:c1 is a \
             part of the component T1: outputs take the name of the component, and show it as \
             a whole, not the part alone. Where they still alternate from step to step with \
             2S-DIRK, something in the model changes at every step (a control loop, a PWM \
             whose period is only a few steps), and time_step_s is too long for that.",
        ));
    }

    /// W279 where a resistance that follows a signal changed at more than half of the
    /// steps of a trapezoidal run, which is then mostly one of backward Euler (#532):
    /// one warning, with the elements that changed in the parts of the circuit concerned.
    /// Not where nothing is integrated: the two rules then solve the same equations.
    fn backward_euler_warning(&self, stats: &mut RunStats) {
        /// In a shorter run some tens of steps, such as those in which the controls settle
        /// at the start, are already the half.
        const LEAST_STEPS: u64 = 100;
        const LISTED: usize = 6;
        if self.method != Method::Trapezoidal || stats.steps < LEAST_STEPS {
            return;
        }
        let stages = Stages::new(self.method, self.h);
        let of_parts: Vec<u64> = self.restamped_of_parts().collect();
        let mut acting: Vec<(std::ops::Range<usize>, u64)> = if of_parts.is_empty() {
            vec![(0..self.elements.len(), self.restamped)]
        } else {
            let ranges = self.layout.parts.iter().map(|p| p.elements.clone());
            ranges
                .zip(of_parts.iter().map(|n| n + self.restamped))
                .collect()
        };
        acting.retain(|(elements, n)| {
            2 * n > stats.steps
                && self.elements[elements.clone()]
                    .iter()
                    .any(|e| integrates(&**e, &stages))
        });
        let Some(most) = acting.iter().map(|&(_, n)| n).max() else {
            return;
        };
        let share = |n: u64| 100.0 * n as f64 / stats.steps as f64;
        let mut found: Vec<(&str, u64)> = (0..self.elements.len())
            .map(|k| self.made(k))
            .filter_map(|i| {
                let restamped = self.elements[i].limited_signal()?.restamped;
                let (_, of_part) = acting.iter().find(|(elements, _)| elements.contains(&i))?;
                // One at t = 0 is not among the steps of the part.
                (restamped > 0).then(|| (self.elements[i].name(), restamped.min(*of_part)))
            })
            .collect();
        found.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        let mut names: Vec<String> = Vec::new();
        let mut list: Vec<String> = Vec::new();
        for (name, n) in found.iter().take(LISTED) {
            names.push(name.to_string());
            list.push(format!("{name} (in {:.0} % of the steps)", share(*n)));
        }
        if found.len() > LISTED {
            names.push(format!("and {} more", found.len() - LISTED));
            list.push(format!("and {} more", found.len() - LISTED));
        }
        stats.warnings.push(Diagnostic::warning(
            "W279",
            names.join(", "),
            format!(
                "the trapezoidal rule was backward Euler in {:.0} % of the steps, because a \
                 resistance that follows a signal changed there: {}",
                share(most),
                list.join(", ")
            ),
            "A change of the resistance of a controlled_resistor, or of an electrolyzer_stack \
             with temperature_signal, is handled like a switching action: under the \
             trapezoidal rule two backward Euler half steps follow it. Backward Euler adds \
             losses: at the angular frequency w every inductance gets a series resistance of \
             w * time_step_s / 4 times its reactance, and every capacitance a parallel \
             conductance in the same proportion. Use \"method\": \"2s-dirk\", the default, which \
             does not change its stages there. A shorter time_step_s makes the error smaller only \
             in proportion.",
        ));
    }

    /// W274 for the diodes and fired thyristors that the rounding part of
    /// their voltage threshold held blocking at `HOLD_GRID_POINTS` grid
    /// points in a row (#309), and for the gaps that it held open or conducting
    /// (#391; `RoundingWatch`): one warning, of the earliest (then of the first
    /// element), and the number of the others.
    fn rounding_hold_warning(&self, stats: &mut RunStats) {
        let held: Vec<(usize, crate::element::RoundingHold)> = self
            .elements
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.rounding_hold().map(|h| (i, h)))
            .collect();
        let Some(&(i, h)) = held
            .iter()
            .min_by(|a, b| a.1.time_s.total_cmp(&b.1.time_s).then(a.0.cmp(&b.0)))
        else {
            return;
        };
        let name = self.elements[i].name().to_string();
        let others = match held.len() {
            1 => String::new(),
            2 => " (1 more element was held the same way)".to_string(),
            n => format!(" ({} more elements were held the same way)", n - 1),
        };
        let rounding = format!(
            "{:.3e} V, the rounding of the potentials of its terminals ({:.3e} V){others}",
            h.threshold_v, h.potential_v,
        );
        let of_gap = match h.held {
            crate::element::Held::Blocking => None,
            crate::element::Held::Open(sparkover) => Some(format!(
                "the gap of {name} stayed open from t = {:e} s, at {} solutions in all: its \
                 voltage, {:.6e} V, was above its sparkover voltage, {sparkover:.6e} V, but by \
                 less than {rounding}",
                h.time_s, h.grid_points, h.voltage_v,
            )),
            crate::element::Held::Conducting => Some(format!(
                "the gap of {name} went on conducting from t = {:e} s, at {} solutions in all: its \
                 voltage had changed its sign and was {:.3e} V in reverse, above the threshold of \
                 the run, {:.3e} V, but not above {rounding}",
                h.time_s, h.grid_points, h.voltage_v, h.base_v,
            )),
        };
        if let Some(message) = of_gap {
            stats.warnings.push(Diagnostic::warning(
                "W274",
                name,
                message,
                "A voltage this close to the one at which the gap changes its state cannot be told \
                 from one before it, and the gap keeps its state where it may spark over or clear: \
                 what follows can be wrong. The matrix is badly conditioned, by a part of the \
                 circuit held to gnd only by small capacitances or large resistances, or by a very \
                 small resistance beside inductances, which can lie away from the gap. Hold that \
                 part with a resistance to gnd, raise the small resistance, or shorten time_step_s.",
            ));
            return;
        }
        stats.warnings.push(Diagnostic::warning(
            "W274",
            name.clone(),
            format!(
                "{name} was held blocking at {} grid points in a row from t = {:e} s ({} in \
                 all): its forward voltage, {:.3e} V, was above the threshold of the run, \
                 {:.3e} V, but not above {rounding}",
                crate::element::HOLD_GRID_POINTS,
                h.time_s,
                h.grid_points,
                h.voltage_v,
                h.base_v,
            ),
            "The equations fix the potentials of this element only to within their rounding: \
             a part of the circuit held to gnd only by small capacitances (a floating secondary \
             winding with stray capacitances of a picofarad or less) beside large conductances, \
             so that the condition estimate (about time_step_s / C times the largest \
             conductance) is high. \
             A forward voltage below the rounding cannot be told from 0, and the element keeps \
             blocking where it may conduct. Hold the floating part with a resistance to gnd \
             whose conductance is well above C / time_step_s of the small capacitances, raise \
             those capacitances, or shorten time_step_s.",
        ));
    }

    /// W278 for the thyristors that a reversal shorter than
    /// `switching::SHORT_REVERSAL_S` put out (#487): one warning.
    fn short_reversal_warning(&self, stats: &mut RunStats) {
        let found: Vec<(&str, crate::element::ShortReversals)> = (0..self.elements.len())
            .map(|k| &self.elements[self.made(k)])
            .map(|e| (e.name(), e.short_reversals()))
            .filter(|(_, s)| s.count > 0)
            .collect();
        if found.is_empty() {
            return;
        }
        const LISTED: usize = 6;
        let mut list: Vec<String> = found
            .iter()
            .take(LISTED)
            .map(|(name, s)| {
                let times = if s.count == 1 { "time" } else { "times" };
                format!(
                    "{name} ({} {times}, first at t = {:.6e} s)",
                    s.count, s.first_s
                )
            })
            .collect();
        let mut names: Vec<String> = found
            .iter()
            .take(LISTED)
            .map(|(name, _)| name.to_string())
            .collect();
        if found.len() > LISTED {
            let more = format!("and {} more", found.len() - LISTED);
            list.push(more.clone());
            names.push(more);
        }
        stats.warnings.push(Diagnostic::warning(
            "W278",
            names.join(", "),
            format!(
                "{} went out although the current was in reverse for less than {:.0} us, which \
                 is too short for most real thyristors to turn off: {}",
                if found.len() == 1 {
                    "1 thyristor".to_string()
                } else {
                    format!("{} thyristors", found.len())
                },
                switching::SHORT_REVERSAL_S * 1e6,
                list.join(", ")
            ),
            "Without turn_off_time_s a thyristor is ideal: any reversal of its current puts it \
             out once its gate is off, also one of some nanoseconds that the snubbers make when \
             another thyristor is fired. A real one would conduct on, and the currents after \
             it can then be far off. Set turn_off_time_s (format version \"0.14\" or later) of \
             these thyristors to the turn-off time in the data sheet of the device, run again and \
             compare: with 5e-6 or more this warning does not come. Where the result changes, \
             that with the turn-off time is usually nearer to the device. Where the device turns \
             off in less than 5 us and its own value is set, the warning can be left as it is. A \
             smaller time step can make this warning go away, but not its cause. A gate signal \
             that lasts beyond the commutation also keeps the thyristor conducting.",
        ));
    }

    /// W223 for the output columns whose values were still growing fast at
    /// the end of the run (`growth`).
    fn growth_warning(&self, growth: &growth::Growth, stats: &mut RunStats) {
        let found = growth.growing();
        if found.is_empty() {
            return;
        }
        const LISTED: usize = 6;
        let columns = self.columns();
        let mut list: Vec<String> = found
            .iter()
            .take(LISTED)
            .map(|&(c, ratio)| {
                if ratio.is_finite() {
                    format!("{} ({ratio:.1e} times)", columns[c].name)
                } else {
                    format!("{} (from 0)", columns[c].name)
                }
            })
            .collect();
        if found.len() > LISTED {
            list.push(format!("and {} more", found.len() - LISTED));
        }
        let names: Vec<&str> = found
            .iter()
            .map(|&(c, _)| columns[c].name.as_str())
            .collect();
        stats.warnings.push(Diagnostic::warning(
            "W223",
            names.join(", "),
            format!(
                "values still growing fast at the end of the run: the largest |value| of the \
                 last twentieth of the rows is more than 1e3 times that of the first four \
                 fifths, and doubled at least from twentieth to twentieth over the last five: {}",
                list.join(", ")
            ),
            "The run may be numerically unstable, or the circuit itself unstable (a control \
             loop, a negative resistance). Run again with half the time_step_s, and with \
             \"method\": \"trapezoidal\", and compare: a growth that changes with them is \
             numerical. For lines, a travel time below two time steps (W235) reads the delays \
             by a straight line.",
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn run_steps<F, C, O>(
        &mut self,
        stages: &Stages,
        w: &mut Work,
        steady: &mut Option<Steady>,
        sink: &mut F,
        interval_steps: u64,
        controller: &mut C,
        observer: &mut O,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        C: ControllerHook,
        O: StepObserver,
    {
        let h = self.h;
        self.start(stages, w, steady, controller, stats)?;
        if self.again.is_some() {
            return Ok(());
        }
        self.trial_model = None;
        let mut matrix = Matrix {
            lu: Lu::new(self.layout.parts.len()),
            alpha: stages.alpha(),
        };
        for &p in self.summed_at_start.keys() {
            matrix.lu.parts[p].summed = true;
        }
        // The matrix of the steps must be regular, and its solution unique to
        // working precision (E200, E208), before a row is written.
        self.refresh(&mut matrix.lu, stages.alpha(), 0.0, stats)?;
        self.check_impulse(&matrix.lu, stages, stats)?;
        self.check_first_step(&matrix.lu, stages, stats)?;
        if self.probe.is_some() {
            return self.probe_steps(stages, &mut matrix, w, stats);
        }
        self.emit(0.0, w, sink, stats)?;
        let divided = !self.layout.is_whole();
        let mut step = 0u64;
        while step < self.steps {
            // The time given to the events before the step is output of its
            // observation, not computation.
            let mut obs_start = O::ENABLED.then(|| (Stopwatch::start(), 0));
            if let Some(receiver) = &mut self.event_receiver {
                stats.send_events(receiver).map_err(SimError::Output)?;
                if let Some((start, output_ns)) = &mut obs_start {
                    *output_ns = Stopwatch::start().since_ns(start);
                }
            }
            if self.each.is_some() {
                if let Some(plan) = self.chunk_plan(step, C::ENABLED, steady, w, stats) {
                    let count = plan.count;
                    self.step_chunk(
                        step,
                        plan,
                        stages,
                        &mut matrix,
                        w,
                        sink,
                        stats,
                        obs_start,
                        observer,
                    )?;
                    step += count;
                    continue;
                }
            }
            let call_controller = C::ENABLED && (step + 1) % interval_steps == 0;
            // In a divided circuit, the time of the steps with actions: what
            // solving the parts side by side in those steps could shorten.
            let watch = divided.then(|| (stats.steps_solved_by_parts, Stopwatch::start()));
            if self.each.is_some() {
                self.step_each(
                    step,
                    call_controller,
                    stages,
                    &mut matrix,
                    w,
                    steady,
                    controller,
                    stats,
                )?;
            } else if self.switching == model::Switching::Interpolated {
                self.step_split(
                    step,
                    call_controller,
                    stages,
                    &mut matrix,
                    w,
                    steady,
                    controller,
                    stats,
                )?;
            } else {
                self.step(
                    step,
                    call_controller,
                    stages,
                    &mut matrix,
                    w,
                    steady,
                    controller,
                    stats,
                )?;
            }
            if let Some((plain, started)) = watch {
                if stats.steps_solved_by_parts == plain {
                    stats.steps_with_actions += 1;
                    stats.timing.action_steps_s += started.elapsed_s();
                }
            }
            if O::ENABLED {
                let (start, output_ns) = obs_start.expect("observer enabled");
                let compute_ns = Stopwatch::start()
                    .since_ns(&start)
                    .saturating_sub(output_ns);
                if (step + 1) % self.interval == 0 {
                    self.emit((step + 1) as f64 * h, w, sink, stats)?;
                    let total_ns = Stopwatch::start().since_ns(&start).max(compute_ns);
                    observer.on_step(step, 1, compute_ns, total_ns);
                } else {
                    observer.on_step(step, 1, compute_ns, compute_ns + output_ns);
                }
            } else if (step + 1) % self.interval == 0 {
                self.emit((step + 1) as f64 * h, w, sink, stats)?;
            }
            step += 1;
        }
        Ok(())
    }

    /// The solution at t = 0+, for the first output row: time-controlled
    /// actions at t = 0 are in effect and the diode states follow from the
    /// initial conditions. The controls are evaluated on this solution; if
    /// they turn a switch on, or change a value that an element reads,
    /// t = 0+ is solved again.
    fn start<C: ControllerHook>(
        &mut self,
        stages: &Stages,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let tol = self.action_tolerance(0.0);
        self.pre_step(0.0, tol, &mut w.actions);
        if !w.actions.is_empty() {
            // The circuit leaves the steady state at once.
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        }
        for (name, action) in w.actions.drain(..) {
            push_event(stats, 0.0, &name, action);
        }
        for e in self.elements.iter_mut() {
            e.save();
        }
        let no_current = vec![0.0; self.diodes.len()];
        let mut lu = Lu::nodal_start(self.layout.parts.len(), &self.run_start());
        let mut widened_initial_eps = None;
        self.summed_at_start.clear();
        // Why the first pass has no solution, where the controls can still give the
        // circuit one: a switch that its signal closes at t = 0 is open in it.
        let mut refused = None;
        let before = (self.diode_states(), segments_of(&self.elements));
        for pass in 0..2 {
            if pass == 1 {
                // An element that reads the signals can be there without
                // any: a load, for the voltage it measures.
                if self.controls.is_empty() && self.signal_readers.is_empty() && !C::ENABLED {
                    break;
                }
                if C::ENABLED {
                    self.controller_called = true;
                    self.evaluate_controls_with_controller(0.0, true, w, stats, controller)?;
                } else if !self.controls.is_empty() {
                    self.evaluate_controls(0.0, &w.measured, stats)?;
                }
                let (switched, value_changed, _) = self.read_signals(0.0, stats);
                if !(switched || value_changed) {
                    break;
                }
                for e in self.elements.iter_mut() {
                    e.restore();
                }
                if let Some((e, _)) = refused.take() {
                    let why = SimError::to_diagnostic(&e).message;
                    stats.passed_over.add(parts::WentOn::Signals, 0.0, &why);
                    self.return_to(&before.0);
                    self.back_to(&before.1);
                }
            }
            if !self.diodes.is_empty() {
                let start = self.diode_states();
                // The second pass settles the same instant again, with the
                // control signals.
                self.instant.moves_on();
                self.instant.jumps = true;
                let noted = (stats.doubts(), stats.passed_over.clone());
                match self.settle_start(&mut lu, stages, true, w, stats) {
                    Ok(widened) => widened_initial_eps = widened,
                    Err(e @ (SimError::Singular { .. } | SimError::NotUnique { .. }, _))
                        if pass == 0 && !self.signal_readers.is_empty() =>
                    {
                        // The controls need a solution, be it fixed by rounding:
                        // that with the states of the nodal equations. Nothing else
                        // is kept of it, and without a second pass the run ends
                        // with the error.
                        refused = Some(e);
                        for e in self.elements.iter_mut() {
                            e.restore();
                        }
                        self.return_to(&before.0);
                        self.back_to(&before.1);
                        self.forget_start(&mut lu);
                        if let Err(e) = self.settle_start(&mut lu, stages, false, w, stats) {
                            return Err(self.end_at_start(e, &start, stats));
                        }
                        self.forget_start(&mut lu);
                        // Nor do W224 and W226 tell of it.
                        stats.restore_doubts(noted.0);
                        stats.passed_over = noted.1;
                        continue;
                    }
                    Err(e) => return Err(self.end_at_start(e, &start, stats)),
                }
                self.diode_events(0.0, &start, &no_current, stats);
                w.instant_time = 0.0;
                w.instant_states = start;
            } else {
                widened_initial_eps = self.solve_initial(&mut lu, stages, w, stats)?;
            }
        }
        if let Some(e) = refused {
            return Err(self.end_at_start(e, &before.0, stats));
        }
        if let Some(eps) = widened_initial_eps {
            let ratio = eps / stages.initial_interval;
            let trap_note = if self.method == model::Method::Trapezoidal {
                "; under the trapezoidal rule committed initial states shift by about eps*dy/dt, \
                 and the first step damps the error this leaves, but in such a circuit the \
                 error of the trapezoidal rule can still grow from step to step: use 2s-dirk"
            } else {
                ""
            };
            stats.warnings.push(Diagnostic::warning(
                "W222",
                "simulation",
                format!(
                    "t = 0+ was solved over a widened interval eps = {eps:.3e} s \
                     ({ratio:.0}x the default 1e-6*time_step_s){trap_note}"
                ),
                "The default t = 0+ interval was singular (for example, a large capacitor \
                 connected to ground only through a very large resistance), or its second \
                 solution was (a dependent source whose gain cancels C/eps of a capacitor \
                 there). Use method \
                 \"2s-dirk\" to avoid shifting committed initial states, or adjust the \
                 grounding resistance or time_step_s if an exact t = 0+ jump is needed.",
            ));
        }
        if let Some(s) = steady.as_mut() {
            s.check(widened_initial_eps.unwrap_or(0.0), &w.x, &w.row);
            if self.departs(s) {
                self.again = self.built_anew(None).map(Box::new);
                if self.again.is_some() {
                    return Ok(());
                }
            }
        }
        self.damp_start(widened_initial_eps.is_some(), stats)?;
        for e in self.elements.iter_mut() {
            e.started();
        }
        if let Some(each) = self.each.as_mut() {
            each.taken_at_start(self.taken, &self.moved);
        }
        Ok(())
    }

    /// Whether the steps resolve the states that t = 0+ left in the parts it
    /// solved by sums. States that contradict each other (an inductance whose
    /// current has no way on) give L i / eps at t = 0+, about 1e6 times what
    /// they give over a step, and the last digits of that voltage stay in the
    /// states (`IMPULSE`). `lu` holds the matrices of the regular steps,
    /// already examined. The step it compares with (`Stages::probe`, with the
    /// sources at the end of the interval of t = 0+) is not kept.
    fn check_impulse(
        &self,
        lu: &Lu,
        stages: &Stages,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        if self.summed_at_start.is_empty() {
            return Ok(());
        }
        let (probe, t) = (&stages.probe, stages.initial_interval);
        let mut port_b = vec![0.0; self.layout.port_count];
        self.port_currents(probe, t, &mut port_b);
        for (&p, &(voltage_v, unknown)) in &self.summed_at_start {
            let part = &self.layout.parts[p];
            let n = part.unknowns.len();
            let (mut b, mut x) = (vec![0.0; n], vec![0.0; n]);
            for &(unknown, port) in &part.ports {
                b[unknown] += port_b[port];
            }
            let elements = &self.elements[part.elements.clone()];
            stats.solves += 1;
            let factors = lu.parts[p].active().map_err(|e| self.part_error(p, e, t))?;
            solve_and_check(factors, elements, probe, t, &mut b, &mut x)
                .map_err(|k| self.part_error(p, PartError::NonFinite(k), t))?;
            let step_voltage_v = (x.iter().zip(&part.is_voltage))
                .filter(|(_, voltage)| **voltage)
                .fold(0.0_f64, |most, (v, _)| most.max(v.abs()));
            if voltage_v > IMPULSE * step_voltage_v {
                return Err(SimError::StartImpulse {
                    unknown: self.labels[part.unknowns.start + unknown].clone(),
                    voltage_v,
                    step_voltage_v,
                });
            }
        }
        Ok(())
    }

    /// Whether the steps of the trapezoidal rule resolve what the first one
    /// leaves in the parts that t = 0+ solved by sums. `check_impulse`
    /// compares t = 0+ with one stage of backward Euler, and that one can be
    /// an impulse as well: an inductance whose current has no way on, read by
    /// a controlled source that feeds another inductance, gives 4e23 V at t =
    /// 0+, 8e17 V in the first half step of a damped start (`damp_start`) and
    /// 1e8 V in the second. The states that the first leaves come from
    /// differences of its voltages, right to 1.1e-16 of the voltages and not
    /// of the differences, and the next stage makes voltages of what is lost.
    ///
    /// How much, the elements tell: each node voltage of the first stage is
    /// moved alone, and the voltages of the next stage that follow are added
    /// up without their signs, which are not known. That is one solution per
    /// node, once per run. The stages are those that the run takes (whole
    /// steps where the start is not damped: they carry the impulse on, with a
    /// change of sign), the voltage to compare with is that of the second half
    /// step in both cases: what is there once the impulse is over, in the same
    /// connected set, so that a line that divides the circuit changes nothing.
    /// The states are restored after the trials. What stays is the guess of the
    /// operating point of a machine or a voltage-dependent load, which `save`
    /// does not keep: the iteration of the first step begins elsewhere, which
    /// moved results by up to 9.3e-7 of the largest value of their column,
    /// within the tolerance of the iteration. Runs whose t = 0+ needs no sums
    /// never come here.
    fn check_first_step(
        &mut self,
        lu: &Lu,
        stages: &Stages,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        // 2S-DIRK keeps no state of its first stage, and starts from the
        // states before t = 0. The circuit that is the probe of a start takes
        // two steps and writes nothing.
        if self.summed_at_start.is_empty()
            || self.method != model::Method::Trapezoidal
            || self.probe.is_some()
        {
            return Ok(());
        }
        let halves = [&stages.half_steps[0], &stages.half_steps[1]];
        let taken = if self.damping(0.0) {
            halves
        } else {
            [&stages.regular[0], &stages.regular[0]]
        };
        let mut port_b = vec![0.0; self.layout.port_count];
        for (&p, &(voltage_v, unknown)) in &self.summed_at_start {
            let part = &self.layout.parts[p];
            let label = |k: usize| self.labels[part.unknowns.start + k].clone();
            let factors = lu.parts[p]
                .active()
                .map_err(|e| self.part_error(p, e, 0.0))?;
            let n = part.unknowns.len();
            let (mut x1, mut x2) = (vec![0.0; n], vec![0.0; n]);
            let scales = factors
                .kept()
                .map(|kept| start::scales(&kept.entries, n, &part.is_voltage));
            let Some(scales) = scales else {
                continue;
            };
            let mut sums = Vec::new();
            for (stages, last) in [(halves, false), (taken, true)] {
                let t1 = stages[0].time_fraction * self.h;
                let t2 = if stages[0].time_fraction < 1.0 {
                    self.h
                } else {
                    2.0 * self.h
                };
                // What the elements outside the part add to its equations.
                let mut from_ports = |stage: &Stage, t: f64| {
                    self.port_currents(stage, t, &mut port_b);
                    let mut b = vec![0.0; n];
                    for &(unknown, port) in &part.ports {
                        b[unknown] += port_b[port];
                    }
                    b
                };
                let (mut b, outside) = (from_ports(stages[0], t1), from_ports(stages[1], t2));
                let elements = &mut self.elements[part.elements.clone()];
                let failed = |k: usize, time_s: f64| SimError::NonFinite {
                    time_s,
                    unknown: label(k),
                };
                solve_and_check(factors, elements, stages[0], t1, &mut b, &mut x1)
                    .map_err(|k| failed(k, t1))?;
                stats.solves += 1;
                for e in elements.iter_mut() {
                    e.save();
                    e.advance(stages[0], &x1);
                }
                if last {
                    let (moved, solves) = moved_by_rounding(
                        factors,
                        elements,
                        stages,
                        t2,
                        &outside,
                        &mut x1,
                        &part.is_voltage,
                    );
                    stats.solves += solves;
                    sums = moved;
                } else {
                    let mut b = outside;
                    let solved = solve_and_check(factors, elements, stages[1], t2, &mut b, &mut x2);
                    stats.solves += 1;
                    if let Err(k) = solved {
                        return Err(failed(k, t2));
                    }
                }
                for e in elements.iter_mut() {
                    e.restore();
                }
            }
            let largest = scales.largest(&x2);
            // The node whose voltage is moved most among those above the limit.
            let mut found: Option<(usize, f64)> = None;
            for (k, &sum) in sums.iter().enumerate() {
                if part.is_voltage[k]
                    && sum > IMPULSE * largest[scales.of(k)]
                    && found.is_none_or(|(_, most)| sum > most)
                {
                    found = Some((k, sum));
                }
            }
            if let Some((moved, sum)) = found {
                return Err(SimError::StartRounding {
                    unknown: label(unknown),
                    voltage_v,
                    moved: label(moved),
                    moved_v: 0.5 * f64::EPSILON * sum,
                    step_voltage_v: largest[scales.of(moved)],
                });
            }
        }
        Ok(())
    }

    /// The states of the diodes at t = 0+, and the solution with them
    /// (`solve_initial`). With `trial`, sums decide where rounding hides the
    /// solution that the states follow (`PartLu::trial`). An error comes with
    /// the states if they were found before it.
    fn settle_start(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        trial: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<f64>, (SimError, Option<Vec<i8>>)> {
        lu.set_trial(trial);
        let settled = self.settle(lu, stages, &stages.probe, 0.0, w, stats);
        lu.set_trial(false);
        settled.map_err(|e| (e, None))?;
        let found = self.diode_states();
        let solved = self.solve_initial(lu, stages, w, stats);
        solved.map_err(|e| (e, Some(found)))
    }

    /// The error of `settle_start` that ends the run. The events up to it stay: the
    /// states that were `found`, from those in `start`.
    fn end_at_start(
        &mut self,
        (e, found): (SimError, Option<Vec<i8>>),
        start: &[i8],
        stats: &mut RunStats,
    ) -> SimError {
        if let Some(found) = found {
            self.return_to(&found);
            self.diode_events(0.0, start, &vec![0.0; start.len()], stats);
        }
        e
    }

    /// Nothing stays of what `settle_start` noted: the next one is the first at
    /// t = 0+.
    fn forget_start(&mut self, lu: &mut Lu) {
        *lu = Lu::nodal_start(self.layout.parts.len(), &self.run_start());
        self.summed_at_start.clear();
        self.start_again = None;
        self.instant.moves_on();
        self.instant.jumps = true;
    }

    /// Under the trapezoidal rule, the step after t = 0 is taken with two
    /// half steps of backward Euler (`damping`) when the start is not
    /// consistent: an element starts from zero state, or t = 0+ was solved
    /// over a widened interval (W222, which shifts the states by about
    /// eps * dy/dt). A mode far faster than the step, or a quantity that the
    /// circuit fixes algebraically (the current of a capacitor across an
    /// ideal voltage, the voltage of an inductor in series with an ideal
    /// current), then starts from a value that does not belong to the
    /// solution, and the stability function of the trapezoidal rule, near -1
    /// there, keeps that error with a change of sign at every step (#195:
    /// 3812 A on 4649 A at 5e-5 s, 1 A with the half steps). A jump that
    /// the first stage takes up (#156) is consistent after its second
    /// solution and is left alone: the half steps would leave their error
    /// of first order there, as an alternation that does not decay.
    ///
    /// The other starts are tried (`start_trial`): a start from rest or from
    /// initial values can leave such a mode or quantity as well, and where
    /// the first two steps show it, the step after t = 0 takes the half
    /// steps too. A start that the trial does not catch stays as it was, to
    /// the last bit.
    ///
    /// Each zone of the circuit (what lies between lines) is judged on its
    /// own, and all that lines join to one that needs the half steps takes
    /// them, but nothing else: a circuit that nothing connects to another does
    /// not change the start of the other. (t = 0+ is
    /// solved over one interval for the whole circuit, so a widened one
    /// concerns every island; and islands solved as one part, with
    /// "partitioning": "off", take the half steps together.)
    fn damp_start(&mut self, widened: bool, stats: &mut RunStats) -> Result<(), SimError> {
        if self.method != model::Method::Trapezoidal {
            return Ok(());
        }
        let mut damped = vec![widened; self.islands.count];
        let of_zone = &self.islands.of_zone;
        for (zone, &zero) in self.zones.iter().zip(&self.zero_state) {
            damped[of_zone[zone[0] as usize]] |= zero;
        }
        if damped.contains(&false) {
            self.start_trial(&mut damped, stats)?;
        }
        if !damped.contains(&true) {
            return Ok(());
        }
        let until = self.damp(Damping::Start, 0.0, self.h);
        let mut undamped = Vec::with_capacity(self.layout.parts.len());
        for p in 0..self.layout.parts.len() {
            let takes = self.islands_of_part(p).any(|island| damped[island]);
            undamped.push(!takes);
            if takes {
                self.damp_part(p, Damping::Start, until);
            }
        }
        if undamped.contains(&true) {
            self.undamped_parts = undamped;
        }
        Ok(())
    }

    /// The trial of the start of a trapezoidal run (`damp_start`): sets
    /// `damped` for every island with a zone in which the first two steps of the
    /// trapezoidal rule from t = 0 alternate more than they change
    /// (`alternation_ratios` above `START_TRIAL_RATIO`).
    /// The steps are solved by a second circuit built from the model, the
    /// probe, so that nothing of them reaches this run: its states, the
    /// memory of its machines and controls, its counts and events stay as
    /// they were, and a trial that finds nothing leaves the run as the same
    /// run without it, to the last bit. A model with control DLLs (which
    /// the probe would have to load again) and the circuit that is the probe
    /// itself are not tried; nor is a run whose probe fails to build. A
    /// circuit that the probe does not solve is not judged, the others are
    /// (the run then fails or not as it would have). The probe searches on
    /// (`common_search`) only in a stage with an element in doubt
    /// (`OperatingPoint::Doubtful`); where such a stage does not settle, the
    /// island takes the half steps: without them the run would stop there,
    /// unless a switching or a breakpoint of a waveform lies in the first two
    /// steps. Where t = 0+ solved a part of the island by sums, a
    /// matrix that the probe cannot use, in that part or in one that lines join
    /// to it, is the error of the run, also beside an element in doubt: without
    /// the sums the run would have ended before, and no trial says how its first
    /// step is to be taken. Not where the island takes the half steps anyway: it
    /// needs no trial, and would make none without the circuits beside it.
    fn start_trial(&mut self, damped: &mut [bool], stats: &mut RunStats) -> Result<(), SimError> {
        let Some(model) = self.trial_model.take() else {
            return Ok(());
        };
        if !self.start_trial_wanted {
            return Ok(());
        }
        // Whether the run needs what the trial says of part `p`.
        let asks = |p: usize| {
            self.summed_at_start.contains_key(&p)
                && !self.islands_of_part(p).any(|island| damped[island])
        };
        let probe = match Self::probed(&model, self.refused_before.clone(), self.refined) {
            Ok(probe) => probe,
            // The start of the probe, which is that of the run.
            Err(e @ (SimError::NotUnique { .. } | SimError::Singular { .. }))
                if (0..self.layout.parts.len()).any(asks) =>
            {
                return Err(e)
            }
            Err(_) => StartProbe::default(),
        };
        // A part that fails leaves its whole island without a judgement, so
        // the first step in which one fails decides, as when the island is the
        // whole circuit: a refusal in it stops the run where a part of the
        // island asks, whichever part of the island comes first in the model.
        let mut first = vec![usize::MAX; self.islands.count];
        for f in &probe.failed {
            (self.islands_of_part(f.part)).for_each(|i| first[i] = first[i].min(f.step));
        }
        let mut in_doubt = vec![false; self.islands.count];
        for f in probe.failed {
            if !self.islands_of_part(f.part).all(|i| first[i] == f.step) {
                continue;
            }
            let mut of_part = vec![false; self.islands.count];
            self.islands_of_part(f.part).for_each(|i| of_part[i] = true);
            let asked = |q: usize| asks(q) && self.islands_of_part(q).any(|i| of_part[i]);
            if let Some(e) = f
                .refused
                .filter(|_| (0..self.layout.parts.len()).any(asked))
            {
                return Err(e);
            }
            if f.ratio > START_TRIAL_RATIO {
                (in_doubt.iter_mut().zip(of_part)).for_each(|(doubt, of)| *doubt |= of);
            }
        }
        let mut found = false;
        for (&island, ratio) in (self.islands.of_zone.iter()).zip(probe.ratios.unwrap_or_default())
        {
            if !damped[island] && ratio > START_TRIAL_RATIO {
                damped[island] = true;
                found = true;
            }
        }
        for (damped, doubt) in damped.iter_mut().zip(in_doubt) {
            found |= doubt && !*damped;
            *damped |= doubt;
        }
        stats.start_trial = Some(found);
        Ok(())
    }

    /// The islands of part `p`: one, unless the circuit is not divided.
    fn islands_of_part(&self, p: usize) -> impl Iterator<Item = usize> + '_ {
        let part = &self.layout.parts[p];
        (self.zones[part.elements.clone()].iter().map(|zone| zone[0]))
            .chain(self.unknown_zones[part.unknowns.clone()].iter().copied())
            .map(|zone| self.islands.of_zone[zone as usize])
    }

    /// What the probe of the circuit of `model` finds: it solves over the
    /// whole circuit with one thread (the results do not depend on either) and
    /// with the currents of all components, whatever the model records.
    /// Nothing when it cannot be built, and the error that ends it. It is the
    /// start that `refused_before` and `refined` make the run.
    fn probed(
        model: &ValidatedModel,
        refused_before: Option<Box<parts::NotUnique>>,
        refined: bool,
    ) -> Result<StartProbe, SimError> {
        let built = PreparedModel::new(model, std::path::Path::new(""))
            .map(|prepared| Simulator::prepared_with(prepared, true));
        let Ok(Ok(mut probe)) = built else {
            return Ok(StartProbe::default());
        };
        probe.trial_model = None;
        probe.refused_before = refused_before;
        probe.refined = refined;
        probe.probe = Some(StartProbe::default());
        probe.whole_switching = true;
        probe.threads = 1;
        let mut stats = RunStats::default();
        probe.run_loop_with_controller(&mut |_, _| Ok(()), 1, &mut NoController, &mut stats)?;
        Ok(probe.probe.unwrap_or_default())
    }

    /// The probe: the first two steps of the trapezoidal rule from t = 0
    /// (`start_trial`), from the solution at t = 0+ of `start`, with the
    /// switches as they are there. Called by `run_steps` in place of the
    /// steps of the run.
    fn probe_steps(
        &mut self,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let h = self.h;
        if let Some(p) = self.probe.as_mut() {
            p.step = 1;
        }
        let (x0, r0) = (w.x.clone(), w.row.clone());
        self.attempt(&mut matrix.lu, &stages.regular, 0.0, h, w, stats)?;
        if let Some(p) = self.probe.as_mut() {
            p.step = 2;
        }
        let (x1, r1) = (w.x.clone(), w.row.clone());
        self.attempt(&mut matrix.lu, &stages.regular, h, 2.0 * h, w, stats)?;
        let mut values = Vec::with_capacity(x0.len() + r0.len());
        for (kind, unknowns) in [&self.voltage_unknowns, &self.current_unknowns]
            .into_iter()
            .enumerate()
        {
            values.extend(unknowns.iter().map(|&i| Tried {
                zone: self.unknown_zones[i] as usize,
                kind,
                x: [x0[i], x1[i], w.x[i]],
            }));
        }
        // The currents of capacitors and inductors, which are not unknowns,
        // show a start that the unknowns do not.
        for (k, column) in self.columns.iter().enumerate() {
            let kind = match column.kind {
                "node_voltage" => 2,
                "branch_current" => 3,
                _ => continue,
            };
            let Probe::Terms(terms) = &self.probes[k] else {
                continue;
            };
            let zone = match terms.first() {
                Some(&Term::Unknown(i, _)) => self.unknown_zones[i],
                Some(&Term::Current(e, _, _)) => match self.zones[e] {
                    [from, to] if from == to => from,
                    // (the voltages at the ends of a line show what its
                    // currents do)
                    _ => continue,
                },
                None => continue,
            };
            values.push(Tried {
                zone: zone as usize,
                kind,
                x: [r0[k], r1[k], w.row[k]],
            });
        }
        let mut ratios = alternation_ratios(&values, self.islands.of_zone.len());
        if let Some(p) = self.probe.as_mut() {
            // What a part without a solution shows is no answer, nor what its
            // lines bring to the rest of its island.
            let mut unknown = vec![false; self.islands.count];
            for f in &p.failed {
                let part = &self.layout.parts[f.part];
                let of_elements = self.zones[part.elements.clone()].iter().map(|z| z[0]);
                let of_unknowns = self.unknown_zones[part.unknowns.clone()].iter().copied();
                for zone in of_elements.chain(of_unknowns) {
                    unknown[self.islands.of_zone[zone as usize]] = true;
                }
            }
            for (ratio, &island) in ratios.iter_mut().zip(&self.islands.of_zone) {
                if unknown[island] {
                    *ratio = 0.0;
                }
            }
            p.ratios = Some(ratios);
        }
        Ok(())
    }

    /// What it says of the start of its island that part `p`, with the factors
    /// `lu`, failed with `error` in a step of the probe at `t`: an error, or a
    /// ratio for the half steps.
    ///
    /// A matrix that a part solved by sums at t = 0+ cannot use is the error
    /// (`start_trial`), with or without an element in doubt.
    ///
    /// Otherwise a stage that did not settle with an element in doubt asks for
    /// half steps. The run without them takes the same steps and stops
    /// there, unless a switching or a breakpoint of a waveform falls into
    /// them, which the probe leaves out. With half steps it takes others, which
    /// may settle. Neither answer is right for every such run.
    #[cold]
    fn ratio_of_failure(
        &self,
        p: usize,
        lu: &PartLu,
        error: SimError,
        t: f64,
    ) -> Result<f64, SimError> {
        if let Some(refused) = lu.refused_for_good() {
            return Err(self.part_error(p, refused.clone(), t));
        }
        if lu.doubted {
            return Ok(f64::INFINITY);
        }
        Err(error)
    }

    /// `attempt` of the stages at t = 0+ over the interval `eps`. Under the
    /// trapezoidal rule, where the first stage took up a jump (its solution
    /// differs from that of the second, `start.rs`), solves them again with
    /// the second solution in the first stage: the states it keeps then carry
    /// no rounding of the large numbers of the jump, which the derivatives of
    /// the second stage would multiply by C / eps or L / eps (#156).
    fn attempt_initial(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        eps: f64,
        widened: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        for part in &mut lu.parts {
            (part.refused, part.largest) = (None, (0.0, 0));
        }
        for largest in self.summed_at_start.values_mut() {
            *largest = (0.0, 0);
        }
        let result = self.attempt_initial_widened(lu, stages, eps, widened, w, stats);
        // That a trial needed the sums stays, whatever the next one needs:
        // the refusal would have stopped the run there, and the circuit can
        // come back to that state. The voltages are those of the last trial.
        let summed = (lu.parts.iter().enumerate()).filter(|(_, part)| part.summed);
        self.summed_at_start
            .extend(summed.map(|(p, part)| (p, part.largest)));
        let refused =
            (lu.parts.iter().enumerate()).find_map(|(p, part)| Some((p, part.refused.as_ref()?)));
        if let Some((p, refused)) = refused.filter(|_| !self.controller_called) {
            // Any part of the second start may answer with it: the unknown
            // goes by its name.
            let mut refused = refused.clone();
            let unknown = self.layout.parts[p].unknowns.start + refused.unknown;
            (refused.name).get_or_insert_with(|| self.labels[unknown].clone());
            self.start_again = Some(refused);
        }
        result
    }

    /// Which start of the run this is, for the factors of t = 0+.
    fn run_start(&self) -> parts::RunStart {
        match &self.refused_before {
            Some(refused) => parts::RunStart::Second(refused.clone()),
            None if self.init_frequency.is_some() => parts::RunStart::Unrefined,
            None => parts::RunStart::First,
        }
    }

    /// `attempt_initial` without the account of the sums.
    fn attempt_initial_widened(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        eps: f64,
        widened: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        if !(widened && self.method == model::Method::Trapezoidal) {
            return self.attempt_initial_stages(lu, stages, eps, w, stats);
        }
        // Over a widened interval the second stage of the trapezoidal rule
        // aligns the derivatives with the shifted states of the first, and
        // its row carries C / eps of that shift. The step after t = 0 takes
        // half steps (`damp_start`) and reads none of those derivatives, so
        // the row of t = 0 is the solution of the one stage of 2S-DIRK, from
        // the states before t = 0 (the second stage, solved first); the
        // stages then run as before, without recording. The controls of
        // t = 0 and the check of the steady state therefore read that row
        // (the measured quantities in `w.measured` come from it too), not
        // the second stage's. The states and the rows after t = 0 stay the
        // same where no control, machine or steady-state check reads the row
        // of t = 0. `restore` returns `f_prev` and the states of the elements;
        // the memory of the iterations of a machine's operating point
        // (`advance` writes it) is not returned, so those iterations may start
        // from other values than before.
        for p in lu.parts.iter_mut() {
            (p.first, p.jumped, p.take_second) = (None, false, false);
        }
        self.attempt(lu, &stages[stages.len() - 1..], 0.0, eps, w, stats)?;
        for e in self.elements.iter_mut() {
            e.restore();
        }
        self.keeps_row = true;
        let result = self.attempt_initial_stages(lu, stages, eps, w, stats);
        self.keeps_row = false;
        result
    }

    fn attempt_initial_stages(
        &mut self,
        lu: &mut Lu,
        stages: &[Stage],
        eps: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        for p in lu.parts.iter_mut() {
            (p.first, p.jumped, p.take_second) = (None, false, false);
        }
        self.attempt(lu, stages, 0.0, eps, w, stats)?;
        if !lu.parts.iter().any(|p| p.jumped) {
            return Ok(());
        }
        for e in self.elements.iter_mut() {
            e.restore();
        }
        for p in lu.parts.iter_mut() {
            p.take_second = p.jumped;
        }
        self.attempt(lu, stages, 0.0, eps, w, stats)
    }

    /// Solves the `t = 0+` stages. Starts with the default negligible interval
    /// `stages.initial_interval` (1e-6 h). If that matrix is singular (for
    /// example, a large capacitor whose ends reach ground only through large
    /// resistances has alpha*C inflated at `t = 0+`), checks that the regular
    /// matrix (`stages.alpha()`) is nonsingular and its solution unique (E200,
    /// E208) and, if so, widens the initial interval by powers of ten up to
    /// `1 / stages.alpha()` until the matrix is factorizable with a
    /// well-behaved condition estimate (#72). Returns `Ok(None)` when the
    /// default interval succeeded, or `Ok(Some(eps))` when a widened interval
    /// `eps` was used.
    fn solve_initial(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<f64>, SimError> {
        // A singular matrix of the second solution widens the interval too:
        // the nodal equations, whose matrix is not examined, would otherwise
        // keep a solution that rounding alone can fix (a dependent source
        // that cancels C / eps only at the default interval).
        for p in lu.parts.iter_mut() {
            p.second_needed = true;
        }
        match self.refresh(lu, stages.initial[0].alpha, 0.0, stats) {
            Ok(()) => {
                // A trial that is dropped does not count for W224 and W226.
                let doubts = stats.doubts();
                let passed_over = stats.passed_over.clone();
                match self.attempt_initial(
                    lu,
                    &stages.initial,
                    stages.initial_interval,
                    false,
                    w,
                    stats,
                ) {
                    Ok(()) => return Ok(None),
                    Err(SimError::Singular { .. }) => {
                        stats.restore_doubts(doubts);
                        stats.passed_over = passed_over;
                        for e in self.elements.iter_mut() {
                            e.restore();
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(SimError::Singular { .. }) => {}
            Err(e) => return Err(e),
        }

        // Confirm that the circuit itself is nonsingular at the regular stage
        // coefficient, and its solution unique; if not, report E200 or E208
        // immediately.
        let regular_alpha = stages.alpha();
        let mut regular_lu = Lu::new(self.layout.parts.len());
        for p in regular_lu.parts.iter_mut() {
            p.confirms = true;
        }
        let mut probe_stats = RunStats::default();
        let regular_res = self.refresh(&mut regular_lu, regular_alpha, 0.0, &mut probe_stats);
        stats.factorizations += probe_stats.factorizations;
        stats.timing.factorize_s += probe_stats.timing.factorize_s;
        stats.add_doubts(
            probe_stats.inconclusive,
            probe_stats.first_inconclusive.as_deref(),
        );
        regular_res?;
        let target_cond = split::MAX_PART_CONDITION.max(10.0 * regular_lu.condition_estimate());

        let max_eps = 1.0 / regular_alpha;
        let mut candidates: Vec<(f64, f64)> = Vec::new();
        let mut eps = 10.0 * stages.initial_interval;
        while eps < max_eps * (1.0 - 1e-12) {
            candidates.push((eps, 1.0 / eps));
            eps *= 10.0;
        }
        candidates.push((max_eps, regular_alpha));

        let last_idx = candidates.len() - 1;
        for (idx, &(eps, alpha)) in candidates.iter().enumerate() {
            let is_last = idx == last_idx;
            match self.use_alpha(alpha, stages) {
                Ok(()) => {}
                Err(_) if !is_last => continue,
                Err(e) => return Err(e),
            }
            let mut trial_lu = lu.another_start();
            let mut trial_stats = RunStats::default();
            let refresh_res = self.refresh(&mut trial_lu, alpha, 0.0, &mut trial_stats);
            stats.factorizations += trial_stats.factorizations;
            stats.timing.factorize_s += trial_stats.timing.factorize_s;
            match refresh_res {
                Ok(()) => {}
                Err(SimError::Singular { .. }) if !is_last => continue,
                Err(e) => return Err(e),
            }
            if !is_last && trial_lu.condition_estimate() > target_cond {
                continue;
            }
            let initial_stages: Vec<Stage> = stages
                .initial
                .iter()
                .map(|s| Stage { alpha, ..*s })
                .collect();
            // Widen further where the second solution at t = 0+ is singular
            // (#146), but not beyond the widest interval.
            for p in trial_lu.parts.iter_mut() {
                p.second_needed = !is_last;
            }
            let mut attempt_stats = RunStats::default();
            match self.attempt_initial(
                &mut trial_lu,
                &initial_stages,
                eps,
                true,
                w,
                &mut attempt_stats,
            ) {
                Ok(()) => {
                    stats.solves += attempt_stats.solves;
                    stats.factorizations += attempt_stats.factorizations;
                    stats.operating_point_iterations += attempt_stats.operating_point_iterations;
                    stats.max_operating_point_iterations = stats
                        .max_operating_point_iterations
                        .max(attempt_stats.max_operating_point_iterations);
                    stats.max_condition_estimate = stats
                        .max_condition_estimate
                        .max(trial_stats.max_condition_estimate)
                        .max(attempt_stats.max_condition_estimate);
                    stats.timing.factorize_s += attempt_stats.timing.factorize_s;
                    stats.passed_over.merge(&attempt_stats.passed_over);
                    // Only the widened interval that was taken counts for W224.
                    for s in [&trial_stats, &attempt_stats] {
                        stats.add_doubts(s.inconclusive, s.first_inconclusive.as_deref());
                    }
                    *lu = trial_lu;
                    return Ok(Some(eps));
                }
                Err(SimError::Singular { .. }) if !is_last => {
                    stats.solves += attempt_stats.solves;
                    stats.factorizations += attempt_stats.factorizations;
                    stats.timing.factorize_s += attempt_stats.timing.factorize_s;
                    *lu = trial_lu;
                    for e in self.elements.iter_mut() {
                        e.restore();
                    }
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!("the last candidate uses regular_alpha and returns its result")
    }

    /// True when the part of a step from `t` follows a gap that sparked over
    /// less than a time step before, or an instant without an action in a
    /// step whose states were settled again (`step_split`): it is taken with
    /// backward-Euler half steps, under both methods. The sparkover discharges the capacitances
    /// beside the gap into its resistor, a mode far faster than the step.
    /// The 2S-DIRK stability function tends to zero from below there, and
    /// the trapezoidal one to -1, so the voltage of the gap would overshoot
    /// zero at the end of the step, or ring about it, and clear the gap at a
    /// current zero that is not there. Backward Euler damps the mode without
    /// a change of sign. A part that ends at the next grid point would leave
    /// the mode undamped when the sparkover lies near its end, so the
    /// damping lasts a whole step: the rest of the step of the sparkover and
    /// the step after it (only that step when the sparkover lies on a grid
    /// point), and longer while the voltage of the gap still falls fast, by
    /// at most `MAX_DAMPING_EXTENSIONS` steps (`extend_damping`).
    /// `Damping::until` says how long each reason lasts.
    pub(super) fn damping(&self, t: f64) -> bool {
        t < self.damp_until - self.action_tolerance(t)
    }

    /// `damping` because of the voltage of a gap (`Damping::of_gap`).
    pub(super) fn damping_of_gap(&self, t: f64) -> bool {
        t < self.gap_until - self.action_tolerance(t)
    }

    /// Takes the steps with half steps from `t`, in the step that ends at
    /// `t1`, for as long as `reason` asks for. Returns the time up to which
    /// that is. The only place in `Simulator` that sets its `damp_until`; the
    /// parts of a divided circuit have their own (`PartCtx::damp`, `damp_part`).
    fn damp(&mut self, reason: Damping, t: f64, t1: f64) -> f64 {
        let until = reason.until(self.method, t, t1, self.h);
        self.damp_until = self.damp_until.max(until);
        if reason.of_gap() {
            self.gap_until = self.gap_until.max(until);
        }
        until
    }

    /// Takes the three stages of `corners.rs` after `kink` at `t`, under the
    /// trapezoidal rule.
    fn follow(&mut self, kink: Kink, t: f64) {
        if self.method == Method::Trapezoidal {
            self.follows.follow(kink, t, self.h);
        }
    }

    /// True when the part of a step from `t` takes the three stages: after a
    /// corner or an action within a step.
    fn follows(&self, t: f64) -> bool {
        self.after_corner(t) || t < self.follows.until - self.action_tolerance(t)
    }

    /// True when the part of a step from `t` follows a corner of a source
    /// under the trapezoidal rule (`corners.rs`).
    fn after_corner(&self, t: f64) -> bool {
        self.corners.before(t, self.h, self.action_tolerance(t))
    }

    /// At the grid point `t0`, with its solution `x` (the end of the step,
    /// before the actions at `t0`: the solution that follows an action is a
    /// trial solution of `settle`, which depends on the method): the damping
    /// after a sparkover lasts a step longer while the voltage of a gap that
    /// sparked over still fell in the last step by more than a third, to
    /// below 2/3 of its voltage at the grid point before (of the sparkover
    /// voltage after the first step; a voltage that rises, as after a
    /// sparkover at a zero of the follow current, does not count). A
    /// characteristic of high conductance about the origin takes the
    /// capacitances down to a voltage far below the sparkover voltage, and a
    /// step of backward Euler leaves more of the fast mode than that voltage:
    /// the stages of the method would then take the gap through zero. Where
    /// the mode is slow, or has decayed, the change in a step is a small part
    /// of the voltage and the damping ends after one step. It also ends below `DAMPING_FLOOR` of the sparkover
    /// voltage, and after `MAX_DAMPING_EXTENSIONS` steps: a voltage that
    /// decays to zero falls by the same part in every step, and would keep
    /// the damping on to underflow (such gaps are counted for W263).
    fn extend_damping(&mut self, t0: f64, x: &[f64]) {
        if self.damp_watch.is_empty() {
            return;
        }
        let damping = self.damping(t0);
        let mut extend = false;
        let mut watch = std::mem::take(&mut self.damp_watch);
        let mut capped = Vec::new();
        watch.retain_mut(|w| {
            let e = &self.elements[w.element];
            if e.conducting() != Some(true) {
                return false;
            }
            let v = self.layout.with(w.element, x, |x| e.gap_voltage(x));
            let fast = w.last.abs() - v.abs() > 0.5 * v.abs()
                && v.abs() > DAMPING_FLOOR * e.sparkover_voltage();
            w.last = v;
            if damping {
                return true;
            }
            if !fast {
                return false;
            }
            if w.extensions == MAX_DAMPING_EXTENSIONS {
                capped.push(w.element);
                return false;
            }
            w.extensions += 1;
            extend = true;
            true
        });
        self.damp_watch = watch;
        for e in capped {
            match self.damp_capped.iter_mut().find(|(i, _)| *i == e) {
                Some((_, n)) => *n += 1,
                None => self.damp_capped.push((e, 1)),
            }
        }
        if extend {
            self.damp(Damping::Falling, t0, t0 + self.h);
        }
    }

    /// The time by which an action may lie after the instant `t` at which
    /// the elements are asked to act, and still be taken there. With
    /// switching at grid points it only absorbs rounding. With switching
    /// instants within steps, a command closer than `command_tolerance` to a
    /// grid point is moved to it.
    fn action_tolerance(&self, t: f64) -> f64 {
        if self.places_instants() {
            split::command_tolerance(self.h, t)
        } else {
            self.time_tolerance(t)
        }
    }

    /// The switching actions at the grid point `t0`, after its output: a
    /// diode contradicted by the solution there changes its state,
    /// time-controlled elements and elements that read signals act, and the
    /// diode states are settled.
    fn grid_point(
        &mut self,
        t0: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        stats: &mut RunStats,
    ) -> Result<GridPoint, SimError> {
        let mut changed = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.acted.fill(false);
        let mut opened_at_zero = false;
        let mut opened = false;
        self.guard.excess = false;
        // `matrix.lu` already holds the regular matrix of the present states.
        let mut fresh = false;
        self.set_time(t0);
        // Before the actions: the solution of `settle` below is a trial
        // solution, which depends on the method.
        self.extend_damping(t0, &w.x);
        // A diode contradicted by the solution at t0 (the end of the
        // last step) changes its state now, after the output of t0.
        let mut start = std::mem::take(&mut w.diode_states);
        let mut start_current = std::mem::take(&mut w.diode_currents);
        self.diode_states_into(&mut start);
        self.diode_currents_into(&mut start_current);
        let mut reversed = Vec::new();
        let mut sparked = false;
        let mut left = false;
        if !self.diodes.is_empty() {
            let tol_x = self.tolerance(&w.x, &w.b, &matrix.lu);
            let watch = self.rounding_watch || tol_x.rounding != 0.0;
            let mut bad = Vec::new();
            self.rounding_watch = tol_x.rounding != 0.0;
            for k in 0..self.diodes.len() {
                let e = self.diodes[k];
                if watch {
                    let elements = &mut self.elements;
                    self.layout
                        .with(e, &w.x, |x| elements[e].note_rounding_hold(t0, x, &tol_x));
                }
                if self.inconsistent(e, &w.x, &tol_x) {
                    sparked |= self.is_open_gap(k);
                    bad.push(k);
                }
            }
            // The settling below asks the gaps that are left out here again.
            left = gaps_last(&mut bad, |k| self.sparkover_instant(k, &w.x));
            for k in bad {
                if start[k] == 0 {
                    self.guard.excess = !self.places_instants();
                } else {
                    reversed.push(k);
                }
                let e = self.diodes[k];
                self.elements[e].flip();
                self.touch(e);
                changed = true;
            }
        }
        let tol = self.action_tolerance(t0);
        let elements = &self.elements;
        self.guard.wait(|e| elements[e].watching_events());
        let mut cut = self.pre_step(t0, tol, &mut w.actions);
        let mut acted = cut;
        for (name, action) in w.actions.drain(..) {
            acted = true;
            push_event(stats, t0, &name, action);
        }
        let (switched, value_changed, restamped) = self.read_signals(t0, stats);
        self.restamped += u64::from(restamped);
        // A changed stamp (a controlled resistor) is handled as a switching
        // action without an event: the diode states are settled and the step
        // after it has the stages that follow an action.
        acted |= switched || restamped;
        changed |= acted;
        cut |= switched || restamped;
        if acted {
            self.guard.acted(t0);
        }
        if changed || value_changed {
            // A changed value can be the gate of a thyristor, which changes
            // its zero-crossing function (see `act`).
            self.crossings.start_valid = false;
        } else {
            self.crossings.invalidate_if_newly_watching(&self.elements);
        }
        if changed {
            self.after_action_all();
            self.guard.watch(t0, self.h);
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        }
        if changed && !self.diodes.is_empty() {
            self.instant.moves_on();
            self.instant.left = left;
            self.instant.jumps = acted || sparked;
            matrix.alpha = self.settle(&mut matrix.lu, stages, &stages.probe, t0, w, stats)?;
            fresh = true;
            self.diode_events(t0, &start, &start_current, stats);
            w.instant_time = t0;
            w.instant_states.clone_from(&start);
            let now = self.diode_states();
            opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            opened = split::opened(&start, &now);
            cut |= overshoot::closed(&start, &now);
        }
        w.diode_states = start;
        w.diode_currents = start_current;
        if changed {
            cut &= self.places_instants() || !self.guard.late(t0, opened_at_zero);
        }
        Ok(GridPoint {
            changed,
            opened_at_zero,
            opened,
            cut,
            fresh,
        })
    }

    /// One time step, from grid point `step` to the next: the switching
    /// actions at its start, the stages, and the controls at its end. Built into
    /// the time loop, its only caller, whatever else the loop holds: so are
    /// `step_split` and `emit`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn step<C: ControllerHook>(
        &mut self,
        step: u64,
        call_controller: bool,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let h = self.h;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let at = if step > 0 {
            self.grid_point(t0, stages, matrix, w, steady, stats)?
        } else {
            GridPoint::default()
        };
        if self.guard.ladder.is_some() {
            // The short parts of the step before go on.
            let first = split::First::default();
            let split =
                self.parts_of_step(step, at, first, false, stages, matrix, w, steady, stats)?;
            return self.end_of_step(t1, split, call_controller, w, steady, controller, stats);
        }
        let GridPoint {
            changed,
            opened_at_zero,
            cut,
            fresh,
            ..
        } = at;
        // A diode that stops conducting one step after its current crossed
        // zero cuts a small current. If an inductor carried it, the current
        // now decays through the blocking resistances, a mode far faster
        // than the step. The 2S-DIRK stability function tends to zero from
        // below there, so the mode would change sign at the next grid point
        // and forward-bias the diode again (chattering). Backward Euler
        // damps it without a change of sign.
        // A gap that sparked over discharges the capacitances beside it in
        // a mode far faster than the step: see `damping`.
        let damping = self.damping(t0);
        let after_corner = !changed && !damping && self.follows(t0);
        let kind = if opened_at_zero || damping {
            let alpha = stages.half_steps[0].alpha;
            if damping || (changed && !fresh) || matrix.alpha != alpha {
                self.refresh(&mut matrix.lu, alpha, t0, stats)?;
                matrix.alpha = alpha;
            }
            self.kind_after(t0, changed, opened_at_zero, cut)
        } else if after_corner {
            let alpha = stages.after_corner[0].alpha;
            self.set_matrix(matrix, alpha, false, t0, stages, stats)?;
            StepKind::AfterCorner
        } else if !changed && self.guard.follows(t0, h) {
            // After an action the half steps go first (`kind_after`).
            let alpha = stages.graded[0].alpha;
            self.set_matrix(matrix, alpha, false, t0, stages, stats)?;
            StepKind::Graded
        } else {
            if (changed && !fresh) || matrix.alpha != stages.alpha() {
                self.refresh(&mut matrix.lu, stages.alpha(), t0, stats)?;
                matrix.alpha = stages.alpha();
            }
            if changed {
                StepKind::AfterEvent
            } else {
                StepKind::Regular
            }
        };
        let watched = self.guard.watches(t0, h);
        let mut split = false;
        if !changed
            && !opened_at_zero
            && !damping
            && !watched
            && !after_corner
            && kind != StepKind::Graded
            && self.plain
            && !self.layout.is_whole()
        {
            let t2 = (step + 2) as f64 * h;
            self.plain_step(&mut matrix.lu, stages.of(kind), t0, t1, t2, w, stats)?;
        } else if step == 0 && !self.undamped_parts.is_empty() && !self.follows(t0) {
            self.start_step(&mut matrix.lu, stages, t0, t1, false, w, stats)?;
        } else {
            let looks = self.guard.looks(kind, t0, h, 1.0);
            if looks {
                self.note_segments(kind);
                let mut start = std::mem::take(&mut w.x_start);
                start.clone_from(&w.x);
                self.attempt_guarded(
                    matrix,
                    stages,
                    &stages.part(kind, 1.0),
                    Some(kind),
                    (t0, t1, true),
                    false,
                    false,
                    None,
                    (&mut false, &start),
                    w,
                    stats,
                )?;
                let overshot = std::mem::take(&mut self.guard.divide);
                if overshot {
                    w.x.copy_from_slice(&start);
                }
                w.x_start = start;
                if overshot {
                    let first = split::First::default();
                    split = self
                        .parts_of_step(step, at, first, true, stages, matrix, w, steady, stats)?;
                }
            } else {
                self.attempt(&mut matrix.lu, stages.of(kind), t0, t1, w, stats)?;
            }
        }
        self.end_of_step(t1, split, call_controller, w, steady, controller, stats)
    }

    /// Updates step counters, steady-state comparison and controls at the end
    /// of a step (`t1`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::sim) fn end_of_step<C: ControllerHook>(
        &mut self,
        t1: f64,
        split: bool,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        self.end_of_step_inner(
            t1,
            split,
            false,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// Like `end_of_step`, skipping whole-circuit control evaluation when
    /// `controls_done` is true (per-part `PartControls` already evaluated and
    /// synchronized `self.controls.values`).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::sim) fn end_of_step_inner<C: ControllerHook>(
        &mut self,
        t1: f64,
        split: bool,
        controls_done: bool,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        stats.steps += 1;
        if let Some(a) = w.alternation.as_mut() {
            a.sample(
                &self.elements,
                &w.x,
                &self.voltage_unknowns,
                &self.current_unknowns,
            );
        }
        if split {
            stats.split_steps += 1;
        }
        if let Some(s) = steady.as_mut() {
            s.check(t1, &w.x, &w.row);
        }
        if !controls_done {
            if C::ENABLED {
                self.evaluate_controls_with_controller(t1, call_controller, w, stats, controller)?;
            } else if !self.controls.is_empty() {
                self.evaluate_controls(t1, &w.measured, stats)?;
            }
        }
        for ((_, k), last) in self
            .grid_forming_limits
            .iter()
            .zip(&mut self.grid_forming_last_limited)
        {
            if self.controls.values[*k] > 0.5 {
                *last = t1;
            }
        }
        Ok(())
    }

    /// Warning W271: diodes, controlled switches and thyristors that the model leaves at
    /// a default resistance and that blocked more than one device can.
    fn warn_of_default_resistances(&self, stats: &mut RunStats) {
        let unit = |v: f64, unit: &str| {
            if v >= 1e6 {
                format!("{:.3} M{unit}", v / 1e6)
            } else if v >= 1e3 {
                format!("{:.3} k{unit}", v / 1e3)
            } else {
                format!("{v:.3} {unit}")
            }
        };
        let found: Vec<(&str, DefaultStress)> = self
            .two_state
            .iter()
            .filter_map(|&i| {
                let e = &self.elements[i];
                e.default_stress().map(|s| (e.name(), s))
            })
            .filter(|(_, s)| s.blocked_v > SINGLE_DEVICE_BLOCKING_VOLTAGE_V)
            .collect();
        if found.is_empty() {
            return;
        }
        const LISTED: usize = 12;
        let mut list: Vec<String> = found
            .iter()
            .take(LISTED)
            .map(|(name, s)| {
                let defaults = match (s.default_on, s.default_off) {
                    (true, true) => "on_resistance_ohm and off_resistance_ohm",
                    (true, false) => "on_resistance_ohm",
                    _ => "off_resistance_ohm",
                };
                format!(
                    "{name} (default {defaults}; blocked {}, a leak loss of up to V^2/R_off = {}; \
                     carried {}, a drop of R_on I = {})",
                    unit(s.blocked_v, "V"),
                    unit(s.blocked_v * s.blocked_v / s.off_resistance_ohm, "W"),
                    unit(s.carried_a, "A"),
                    unit(s.on_resistance_ohm * s.carried_a, "V"),
                )
            })
            .collect();
        if found.len() > LISTED {
            list.push(format!("and {} more", found.len() - LISTED));
        }
        let names: Vec<&str> = found.iter().map(|(name, _)| *name).collect();
        stats.warnings.push(Diagnostic::warning(
            "W271",
            names.join(", "),
            format!(
                "{} with default resistances blocked more than {}, which is more than one \
                 semiconductor device blocks: {}",
                if found.len() == 1 {
                    "1 element".to_string()
                } else {
                    format!("{} elements", found.len())
                },
                unit(SINGLE_DEVICE_BLOCKING_VOLTAGE_V, "V"),
                list.join("; ")
            ),
            "Such an element stands for n devices in series, and the defaults (1e-3 and 1e6 ohm) \
             are those of one device: the conduction loss comes out n times too small, and the \
             leak loss V^2/R_off has no counterpart in the valve. Set on_resistance_ohm to \
             n (V_T0 + r_T I)/I (threshold voltage V_T0 and slope resistance r_T of one device \
             from its data sheet, I the current the element carries) and off_resistance_ohm to \
             the rated voltage / leakage current, or to the grading resistance of the valve. A \
             resistor with two values has no threshold voltage, no switching loss and no \
             snubber. To keep the defaults, write them in the model.",
        ));
    }

    /// The warnings and the report at the end of a run.
    fn finish(&self, steady: Option<&Steady>, stats: &mut RunStats) {
        if self.threads > 1 && !self.exact_threads && self.layout.parts.len() == 1 {
            stats.warnings.push(Diagnostic::warning(
                "W301",
                "simulation.threads",
                format!(
                    "threads is {} but the circuit is one part: it was solved by one thread",
                    if self.threads == usize::MAX {
                        "\"auto\"".to_string()
                    } else {
                        self.threads.to_string()
                    }
                ),
                if self.divide {
                    "Threads solve the parts of a circuit that only bergeron_line components \
                     join. This circuit has no such line, or other components (a pi_line, a \
                     coupled_rl, a transformer) hold the buses of its lines together, or it is \
                     so small that \"partitioning\": \"auto\" keeps it in one part (parts joined \
                     by a line stay together up to 48 named nodes). Remove \"threads\", or model \
                     the lines between its areas as bergeron_line (their travel times must be \
                     at least time_step_s)."
                } else {
                    "Threads solve the parts of a divided circuit, and \"partitioning\" is \
                     \"off\". Remove \"partitioning\" (the default \"auto\" divides the circuit at \
                     its bergeron_line components), or remove \"threads\"."
                },
            ));
        }
        if !self.damp_capped.is_empty() {
            let list: Vec<String> = self
                .damp_capped
                .iter()
                .map(|&(e, n)| {
                    let name = self.elements[e].name();
                    if n == 1 {
                        format!("{name} (once)")
                    } else {
                        format!("{name} ({n} times)")
                    }
                })
                .collect();
            let names: Vec<&str> = self
                .damp_capped
                .iter()
                .map(|&(e, _)| self.elements[e].name())
                .collect();
            stats.warnings.push(Diagnostic::warning(
                "W263",
                names.join(", "),
                format!(
                    "after a sparkover the voltage of the gap still fell by more than a third \
                     in a step when the backward-Euler steps that follow the sparkover reached \
                     their limit ({} time steps); the run went on with its method: {}",
                    MAX_DAMPING_EXTENSIONS + 1,
                    list.join("; ")
                ),
                "The capacitances beside the gap discharge into its resistor with a time \
                 constant C/g below about 2.2 time_step_s (C beside the gap, g the slope of the \
                 characteristic about the origin), and nothing holds the voltage up. The \
                 method of the run can take the gap through zero after the limit and clear it \
                 early: look in the events for a clearing soon after the sparkover. To follow \
                 the discharge, reduce time_step_s below C/(3g) (the damping is extended while \
                 it is above about C/(2.2g)).",
            ));
        }
        let waiting: Vec<&str> = (0..self.elements.len())
            .map(|k| &self.elements[self.made(k)])
            .filter(|e| e.waiting_to_open())
            .map(|e| e.name())
            .collect();
        if !waiting.is_empty() {
            stats.warnings.push(Diagnostic::warning(
                "W221",
                waiting.join(", "),
                format!(
                    "still closed at the end of the run, waiting for a current zero to open: {}",
                    waiting.join(", ")
                ),
                "The current did not cross zero after the opening time (a direct current never \
                 does). Set \"open_at_current_zero\": false (for a fault, \
                 \"clear_at_current_zero\": false) to open at the given time, or run longer.",
            ));
        }
        let limited: Vec<(&str, crate::element::LimitedSignal)> = self
            .signal_readers
            .iter()
            .filter_map(|&i| {
                let e = &self.elements[i];
                e.limited_signal().map(|l| (e.name(), l))
            })
            .filter(|(_, l)| l.below + l.above > 0)
            .collect();
        if !limited.is_empty() {
            let list: Vec<String> = limited
                .iter()
                .map(|(name, l)| {
                    format!(
                        "{name} (below the minimum at {} and above the maximum at {} grid points)",
                        l.below, l.above
                    )
                })
                .collect();
            let names: Vec<&str> = limited.iter().map(|(name, _)| *name).collect();
            stats.warnings.push(Diagnostic::warning(
                "W272",
                names.join(", "),
                format!(
                    "the signal of a controlled resistor, inductor or capacitor, or the temperature \
                     signal of an electrolyzer stack, was outside its limits, and the value was \
                     held at the limit: {}",
                    list.join("; ")
                ),
                "Check the unit of the signal (ohm, henry, farad or degree Celsius) and the range \
                 the controls give it. Widen the minimum or maximum (minimum_resistance_ohm, \
                 maximum_inductance_h, maximum_temperature_c, ...) if the value should go \
                 further, or limit the signal in the controls (a limiter) to make the bound part \
                 of the model.",
            ));
        }
        stats.load_frequency_limits = self
            .signal_readers
            .iter()
            .filter_map(|&i| {
                let e = &self.elements[i];
                e.frequency_limited_points()
                    .map(|n| (e.name().to_string(), n))
            })
            .collect();
        let negative: Vec<(&str, u64)> = self
            .signal_readers
            .iter()
            .map(|&i| {
                let e = &self.elements[i];
                (e.name(), e.negative_power_points())
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        if !negative.is_empty() {
            let list: Vec<String> = negative
                .iter()
                .map(|(name, n)| format!("{name} (at {n} grid points)"))
                .collect();
            let names: Vec<&str> = negative.iter().map(|(name, _)| *name).collect();
            stats.warnings.push(Diagnostic::warning(
                "W310",
                names.join(", "),
                format!(
                    "the active power signal of a load was below 0, and the load took no active \
                     power: {}",
                    list.join("; ")
                ),
                "A voltage_dependent_load does not deliver active power. Limit the signal to \
                 >= 0 in the controls (a limiter) to make the bound part of the model, or use a \
                 grid_following_converter for a device that feeds power back.",
            ));
        }
        if stats.instant_limit_steps > 0 {
            stats.warnings.push(Diagnostic::warning(
                "W270",
                "simulation.switching",
                format!(
                    "{} time steps had more than {} switching instants within the step; the \
                     later ones were moved to the next grid point",
                    stats.instant_limit_steps,
                    self.instant_limit()
                ),
                "Elements keep switching within one time step: look in the events for the \
                 elements that change again and again (a diode that conducts and blocks in \
                 turn, a gate signal that oscillates). Reduce time_step_s, or put an RC \
                 snubber across the element. The run is complete; these instants were handled \
                 as with \"switching\": \"grid\".",
            ));
        }
        if stats.unresolved > 0 {
            stats.warnings.push(Diagnostic::warning(
                "W275",
                "simulation.time_step_s",
                format!(
                    "in {} of the {} time steps that were solved again in short parts after a \
                     switching action, an oscillation faster than the time step was damped instead \
                     of followed",
                    stats.unresolved, stats.overshoots
                ),
                "A switch or a diode set off an oscillation that is too fast for the short parts, \
                 or goes on for too many steps. What is left of a current or a voltage beside a \
                 diode after such a step can be wrong. Give the oscillation the damping that the \
                 real circuit has: a resistance in series with the stray capacitance or beside the \
                 stray inductance, or an RC snubber. A smaller time_step_s helps where a half \
                 swing is longer than a thousandth of the step.",
            ));
        }
        self.moved_instants_warning(stats);
        // A converter that has lost synchronism or keeps swinging goes in and out
        // of its limit, out of it for a few tenths of a second at a time: the
        // last point alone can fall into such a stretch.
        let since = self.steps as f64 * self.h - GRID_FORMING_LIMIT_WINDOW_S - 0.5 * self.h;
        let limited: Vec<&str> = self
            .grid_forming_limits
            .iter()
            .zip(&self.grid_forming_last_limited)
            .filter(|(_, last)| **last >= since)
            .map(|((name, _), _)| name.as_str())
            .collect();
        if !limited.is_empty() {
            stats.warnings.push(Diagnostic::warning(
                "W296",
                limited.join(", "),
                format!(
                    "grid-forming converter at its current limit within the last \
                     {GRID_FORMING_LIMIT_WINDOW_S} s of the run: {}",
                    limited.join(", ")
                ),
                "While the current is limited the converter is not a voltage source. If a \
                 fault is still on near the end, or was cleared shortly before it, run longer. \
                 If the converter goes in and out of the limit to the end (the signal \
                 <name>.limited, or <name>.limit_active with a virtual impedance as the \
                 limit), it has lost synchronism after a fault or keeps swinging \
                 without settling: its angle slips against the grid or swings about the \
                 operating point. This is a limit of transient \
                 stability, which depends on the length of the fault, the inertia and damping \
                 and the operating point: clear the fault sooner, raise damping_pu or \
                 inertia_constant_s, or lower the power. Otherwise the converter cannot reach \
                 the operating point its references ask for within current_limit_pu: the grid \
                 after the event takes less (a weaker grid, a lower voltage), or the references \
                 ask for more current than the limit. Lower reference.active_power_mw or \
                 reference.reactive_power_mvar, or raise current_limit_pu. The signals \
                 <name>.i_d_cmd and <name>.i_q_cmd show the current that the converter asks for.",
            ));
        }
        for k in 0..self.elements.len() {
            if let Some(w) = self.elements[self.made(k)].run_warning() {
                stats.warnings.push(w);
            }
        }
        self.warn_of_default_resistances(stats);
        if let Some(s) = steady {
            self.report_steady(s, self.init_frequency.unwrap_or(0.0), stats);
        }
    }
}

/// The names of the components whose `initialization` is `value`.
fn partial_start(m: &model::Model, value: model::ComponentInitialization) -> Vec<String> {
    (m.components.iter())
        .filter(|c| c.initialization() == value)
        .map(|c| c.name().to_string())
        .collect()
}

/// The terms of the current (`letter` "I") or voltage ("U") of `component`
/// whose column has the suffix `suffix`, for the measurement at `path`.
fn measured_terms(
    map: &HashMap<String, Vec<netlist::Quantity>>,
    letter: &str,
    component: &str,
    suffix: &str,
    path: &str,
) -> Result<Vec<Term>, Box<Diagnostic>> {
    let quantities = map.get(component).map_or(&[][..], Vec::as_slice);
    if let Some(q) = quantities.iter().find(|q| q.suffix == suffix) {
        return Ok(q.terms.clone());
    }
    // Validation reports this for the component types that declare their
    // currents (`current_suffixes`); this is for those that do not.
    let existing: Vec<String> = quantities.iter().map(|q| q.suffix.clone()).collect();
    Err(Box::new(model::Quantity::missing(
        letter, component, suffix, &existing, path,
    )))
}

thread_local! {
    static LAST_DETAIL_CONTROL_S: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

/// Control evaluation time recorded by the last run with detail timing enabled
/// on the current thread.
#[doc(hidden)]
pub fn last_detail_control_s() -> f64 {
    LAST_DETAIL_CONTROL_S.with(std::cell::Cell::get)
}

#[cfg(test)]
mod accept_tests;
#[cfg(test)]
mod doubt_tests;
#[cfg(test)]
mod events_tests;
#[cfg(test)]
mod failed_run_tests;
#[cfg(test)]
mod part_tests;
#[cfg(test)]
mod ports_tests;
#[cfg(test)]
mod start_again_tests;

#[cfg(test)]
mod inconclusive_tests;

/// `elements` (ascending indices) in the order of the model: `order[k]` is
/// the `k`-th element made (`Simulator::made`); `None` when that is the
/// order of the indices.
fn in_made_order(elements: Vec<usize>, order: Option<&[usize]>) -> Vec<usize> {
    match order {
        None => elements,
        Some(order) => order
            .iter()
            .copied()
            .filter(|e| elements.binary_search(e).is_ok())
            .collect(),
    }
}

/// Debug builds: asks the elements that answer `acts_at_steps` with `false`
/// at time `t` anyway, and panics when one of them acts. A wrong answer would
/// lose its action in a release build, where they are not asked.
#[cfg(debug_assertions)]
pub(in crate::sim) fn check_quiet_at_steps(elements: &mut [Box<dyn Element>], t: f64, tol: f64) {
    for e in elements.iter_mut().filter(|e| !e.acts_at_steps()) {
        let mut actions = Vec::new();
        let changed = e.pre_step_changed(t, tol, &mut actions);
        assert!(
            !changed && actions.is_empty(),
            "{} answers acts_at_steps with false but acted at t = {t}",
            e.name()
        );
    }
}

/// The error of a part (its labels of unknowns and its elements) as an error
/// of the run at time `t`.
pub(in crate::sim) fn part_error_in(
    labels: &[String],
    part: &parts::Part,
    elements: &[Box<dyn Element>],
    error: PartError,
    t: f64,
) -> SimError {
    let label = |k: usize| labels[part.unknowns.start + k].clone();
    match error {
        PartError::Singular(k) => SimError::Singular {
            time_s: t,
            unknown: label(k),
            dependent_sources: elements
                .iter()
                .filter(|e| e.is_dependent_source())
                .map(|e| e.name().to_string())
                .collect(),
        },
        PartError::NonFinite(k) => SimError::NonFinite {
            time_s: t,
            unknown: label(k),
        },
        PartError::NotUnique(e) => SimError::NotUnique {
            equations: Equations::Run { time_s: t },
            unknown: e.name.unwrap_or_else(|| label(e.unknown)),
            condition: e.condition,
            components: e.components,
            cancelled: e.cancelled,
        },
        PartError::NotConverged {
            components,
            iterations,
        } => SimError::OperatingPointNotConverged {
            time_s: t,
            components,
            iterations,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::element::{self, Node, Tolerance};
    use crate::linalg::{Complex64, Stamp};

    /// A conductance to gnd that behaves like a diode whose consistency
    /// follows a rule on the states of all mocks.
    struct Mock {
        name: String,
        a: Node,
        index: usize,
        states: Arc<Mutex<Vec<bool>>>,
        contradicted: fn(&[bool], usize) -> bool,
        /// Its zero-crossing function says in every part that its state
        /// does not hold.
        restless: bool,
        /// Number of calls of `take_event`.
        taken: Arc<AtomicU64>,
    }

    impl Element for Mock {
        fn name(&self) -> &str {
            &self.name
        }
        fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
            let i = self.a.unwrap();
            m.add(i, i, 1.0);
        }
        fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
            element::volt(x, self.a)
        }
        fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
            element::phasor(x, self.a)
        }
        fn inconsistent(&self, _x: &[f64], _tol: &Tolerance) -> bool {
            (self.contradicted)(&self.states.lock().unwrap(), self.index)
        }
        fn flip(&mut self) {
            let mut s = self.states.lock().unwrap();
            s[self.index] = !s[self.index];
        }
        fn event_count(&self) -> usize {
            1
        }
        fn event_functions(&self, _x: &[f64], _tol: &Tolerance, g: &mut [[f64; 2]]) {
            // Contradicted from the start of every part when `restless`.
            g[0] = [if self.restless { -1.0 } else { 1.0 }, 0.0];
        }
        fn take_event(&mut self, _k: usize, _actions: &mut Vec<(String, SwitchAction)>) {
            self.taken.fetch_add(1, Ordering::Relaxed);
        }
        fn conducting(&self) -> Option<bool> {
            Some(self.states.lock().unwrap()[self.index])
        }
    }

    /// A source, a resistor and two diodes replaced by mocks with `rule`.
    fn with_mocks(rule: fn(&[bool], usize) -> bool) -> Simulator {
        mocks(rule, "grid", false).0
    }

    /// The same with the given `switching`; `restless` mocks contradict
    /// their state in every part of a step. Also returns the number of
    /// calls of `take_event`.
    fn mocks(
        rule: fn(&[bool], usize) -> bool,
        switching: &str,
        restless: bool,
    ) -> (Simulator, Arc<AtomicU64>) {
        let text = r#"{"format": "openkeito-model", "version": "0.5",
            "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5, "switching": "SWITCHING"},
            "components": [
              {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0},
              {"type": "diode", "name": "D1", "nodes": ["n2", "gnd"]},
              {"type": "diode", "name": "D2", "nodes": ["n2", "gnd"]}
            ]}"#;
        let text = text.replace("SWITCHING", switching);
        let model = openkeito_model::load_str(&text).unwrap().model;
        let mut sim = Simulator::from_model(&model).unwrap();
        let states = Arc::new(Mutex::new(vec![false, false]));
        let taken = Arc::new(AtomicU64::new(0));
        for (index, name) in ["D1", "D2"].into_iter().enumerate() {
            let k = sim.diodes[index];
            // The diodes are connected from n2 to gnd.
            let a = Some(1);
            sim.elements[k] = Box::new(Mock {
                name: name.to_string(),
                a,
                index,
                states: states.clone(),
                contradicted: rule,
                restless,
                taken: taken.clone(),
            });
        }
        (sim, taken)
    }

    #[test]
    fn instants_beyond_the_limit_of_a_step_wait_for_the_grid_point() {
        // Both mocks say in every part that their state does not hold from
        // its start, and taking the event does not change that: the solver
        // places instants at the start of the step until the limit, then
        // ends the step. The run completes with a warning.
        let (sim, taken) = mocks(|_, _| false, "interpolated", true);
        let limit = sim.instant_limit();
        assert_eq!(limit, 20 + 2 * (2 + 2));
        let stats = sim.run(|_, _| Ok(())).unwrap();
        assert_eq!(stats.steps, 10);
        assert_eq!(stats.instant_limit_steps, 10);
        // Two mocks per instant.
        assert_eq!(taken.load(Ordering::Relaxed), 10 * limit * 2);
        let w: Vec<String> = stats.warnings.iter().map(|d| d.code.to_string()).collect();
        assert_eq!(w, ["W270"]);
        assert!(stats.warnings[0].hint.contains("snubber"));
        // Without them the same circuit has no instant and no warning.
        let (sim, taken) = mocks(|_, _| false, "interpolated", false);
        let stats = sim.run(|_, _| Ok(())).unwrap();
        assert_eq!(
            (stats.instant_limit_steps, taken.load(Ordering::Relaxed)),
            (0, 0)
        );
        assert!(stats.warnings.is_empty());
    }

    #[test]
    fn states_without_a_consistent_combination_end_in_e202() {
        // D1 holds when it equals D2, D2 when it differs from D1: no
        // combination satisfies both.
        let sim = with_mocks(|s, i| if i == 0 { s[0] != s[1] } else { s[0] == s[1] });
        let err = sim.run(|_, _| Ok(())).unwrap_err();
        match &err {
            SimError::SwitchingNotSettled {
                time_s, components, ..
            } => {
                assert_eq!(*time_s, 0.0);
                assert_eq!(components, &["D1", "D2"]);
            }
            other => panic!("unexpected error {other:?}"),
        }
        let d = err.to_diagnostic();
        assert_eq!(d.code, "E202");
        assert!(d.hint.contains("snubber"));
    }

    #[test]
    fn a_cycle_of_simultaneous_changes_falls_back_to_one_change_at_a_time() {
        // Both are contradicted while they are equal. Changing both at once
        // cycles (off, off) -> (on, on) -> (off, off); from (on, on) only D1
        // is changed instead, which settles at (off, on): D2 has closed.
        let sim = with_mocks(|s, _| s[0] == s[1]);
        let stats = sim.run(|_, _| Ok(())).unwrap();
        assert_eq!(stats.cycle_fallbacks, 1);
        assert_eq!(stats.events.len(), 1);
        assert_eq!(stats.events[0].component, "D2");
        assert_eq!(stats.events[0].action, "close");
    }

    #[test]
    fn buffered_output_flushes_rows_up_to_failure_and_with_zero_columns() {
        // Fails at step 290 (> OUTPUT_BATCH = 256) when S1 opens a floating node:
        // rows 0..=289 (290 rows) must be flushed before returning Err.
        let h = 1e-5;
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.5",
                "simulation": {{"time_step_s": {h}, "end_time_s": {end}}},
                "components": [
                  {{"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"],
                    "waveform": {{"type": "dc", "value": 1.0}}}},
                  {{"type": "switch", "name": "S1", "nodes": ["n1", "gnd"],
                    "initially_closed": true, "open_time_s": {open}, "open_at_current_zero": false}}
                ],
                "outputs": [{{"type": "node_voltage", "node": "n1"}}]}}"#,
            end = 400.0 * h,
            open = 290.0 * h,
        );
        let model = openkeito_model::load_str(&text).unwrap().model;
        let sim = Simulator::from_model(&model).unwrap();
        let mut received = Vec::new();
        let (stats, res) = sim.run_with_stats(|t, row| {
            received.push((t, row[0]));
            Ok(())
        });
        assert!(matches!(res, Err(SimError::Singular { .. })));
        assert_eq!(received.len(), 291);
        assert_eq!(stats.rows, 291);

        // Zero output columns must also buffer and flush without panicking.
        let empty_out = r#"{"format": "openkeito-model", "version": "0.5",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-3},
            "components": [
              {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
               "waveform": {"type": "dc", "value": 1.0}},
              {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
            ],
            "outputs": []}"#;
        let model = openkeito_model::load_str(empty_out).unwrap().model;
        let sim = Simulator::from_model(&model).unwrap();
        let mut times = Vec::new();
        let stats = sim
            .run(|t, row| {
                assert!(row.is_empty());
                times.push(t);
                Ok(())
            })
            .unwrap();
        assert_eq!(times.len(), 301);
        assert_eq!(stats.rows, 301);
    }

    #[test]
    fn detail_timing_measures_control_evaluation_time() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let text = std::fs::read_to_string(dir.join("control_blocks.json")).unwrap();
        let model = openkeito_model::load_str(&text).unwrap().model;
        let stats = Simulator::from_model(&model)
            .unwrap()
            .with_detail_timing(true)
            .run(|_, _| Ok(()))
            .unwrap();
        assert!(
            stats.timing.control_s > 0.0 && stats.timing.control_s <= stats.timing.solve_s,
            "control_s={} solve_s={}",
            stats.timing.control_s,
            stats.timing.solve_s
        );
        let serialized = serde_json::to_value(&stats.timing).unwrap();
        assert!(serialized.get("control_s").is_none());

        if std::env::var_os("OPENKEITO_DETAIL_TIMING").is_none() {
            let default_stats = Simulator::from_model(&model)
                .unwrap()
                .run(|_, _| Ok(()))
                .unwrap();
            assert_eq!(default_stats.timing.control_s, 0.0);
        }
    }

    #[test]
    fn controller_every_step_matches_builtin_gain_block() {
        let builtin_json = r#"{
            "format": "openkeito-model",
            "version": "0.5",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 5e-3},
            "components": [
                {"type": "controlled_voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "signal": "u"},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 2.0},
                {"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": 1e-2},
                {"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": 1e-4}
            ],
            "controls": [
                {"type": "constant", "name": "v_ref", "value": 10.0},
                {"type": "measurement", "name": "v_c", "quantity": {"type": "node_voltage", "node": "n3"}},
                {"type": "sum", "name": "err", "inputs": ["v_ref", "v_c"], "signs": [1.0, -1.0]},
                {"type": "gain", "name": "u", "input": "err", "gain": 3.5}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "n3"},
                {"type": "signal", "signal": "u"}
            ]
        }"#;
        let ctrl_json = r#"{
            "format": "openkeito-model",
            "version": "0.5",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 5e-3},
            "components": [
                {"type": "controlled_voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "signal": "u"},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 2.0},
                {"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": 1e-2},
                {"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": 1e-4}
            ],
            "controls": [
                {"type": "measurement", "name": "v_c", "quantity": {"type": "node_voltage", "node": "n3"}},
                {"type": "constant", "name": "u", "value": 0.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "n3"},
                {"type": "signal", "signal": "u"}
            ]
        }"#;

        let m_ref = openkeito_model::load_str(builtin_json).unwrap().model;
        let mut ref_rows = Vec::new();
        Simulator::from_model(&m_ref)
            .unwrap()
            .run(|t, row| {
                ref_rows.push((t, row[0], row[1]));
                Ok(())
            })
            .unwrap();

        let m_ctrl = openkeito_model::load_str(ctrl_json).unwrap().model;
        let sim = Simulator::from_model(&m_ctrl).unwrap();
        let v_c_idx = sim.signal_names().iter().position(|n| n == "v_c").unwrap();
        let u_idx = sim.signal_names().iter().position(|n| n == "u").unwrap();
        let mut ctrl_rows = Vec::new();
        let mut calls = 0_u64;
        sim.run_with_controller(
            |t, row| {
                ctrl_rows.push((t, row[0], row[1]));
                Ok(())
            },
            1,
            |_t, _cols, signals, updates| {
                calls += 1;
                let err = 10.0 - signals[v_c_idx];
                updates.push((u_idx, 3.5 * err));
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(calls, 51);
        assert_eq!(ref_rows.len(), ctrl_rows.len());
        for (a, b) in ref_rows.iter().zip(&ctrl_rows) {
            assert!((a.0 - b.0).abs() <= 1e-15);
            assert!((a.1 - b.1).abs() <= 1e-12, "V(n3): {} vs {}", a.1, b.1);
            assert!((a.2 - b.2).abs() <= 1e-12, "S(u): {} vs {}", a.2, b.2);
        }
    }

    #[test]
    fn controller_periodic_zoh_calls_and_holds_between_updates() {
        let json = r#"{
            "format": "openkeito-model",
            "version": "0.5",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 3.5e-3},
            "components": [
                {"type": "controlled_voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "signal": "u"},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0}
            ],
            "controls": [
                {"type": "constant", "name": "u", "value": 0.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "n1"},
                {"type": "signal", "signal": "u"}
            ]
        }"#;
        let model = openkeito_model::load_str(json).unwrap().model;
        let sim = Simulator::from_model(&model).unwrap();
        assert_eq!(sim.steps, 35);
        let u_idx = sim.signal_names().iter().position(|n| n == "u").unwrap();
        let mut calls = Vec::new();
        let mut rows = Vec::new();
        sim.run_with_controller(
            |t, row| {
                rows.push((t, row[0], row[1]));
                Ok(())
            },
            10,
            |t, _cols, _signals, updates| {
                let k = calls.len() + 1;
                calls.push(t);
                updates.push((u_idx, k as f64));
                Ok(())
            },
        )
        .unwrap();

        // steps = 35, interval_steps = 10 -> t = 0, 10h, 20h, 30h -> 4 calls.
        assert_eq!(calls.len() as u64, 1 + 35 / 10);
        assert_eq!(rows.len(), 36);
        for (step, &(_, v_n1, s_u)) in rows.iter().enumerate() {
            let expected_u = (step / 10 + 1) as f64;
            assert_eq!(s_u, expected_u, "step {step}");
            // At step 0, pass 1 sets u = 1.0 and re-solves t = 0+.
            // At step 10, u becomes 2.0 at end_of_step, reaching circuit at step 11.
            let expected_v = if step == 0 {
                1.0
            } else {
                ((step - 1) / 10 + 1) as f64
            };
            assert!(
                (v_n1 - expected_v).abs() <= 1e-12,
                "step {step}: {v_n1} vs {expected_v}"
            );
        }
    }

    #[test]
    fn controller_error_stops_with_e252_and_flushes_partial_rows() {
        // Steps = 300 (> OUTPUT_BATCH = 256), fail at step 280.
        let json = r#"{
            "format": "openkeito-model",
            "version": "0.5",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 3e-2},
            "components": [
                {"type": "controlled_voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "signal": "u"},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0}
            ],
            "controls": [
                {"type": "constant", "name": "u", "value": 0.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "n1"},
                {"type": "signal", "signal": "u"}
            ]
        }"#;
        let model = openkeito_model::load_str(json).unwrap().model;
        let sim = Simulator::from_model(&model).unwrap();
        let u_idx = sim.signal_names().iter().position(|n| n == "u").unwrap();
        let mut rows = Vec::new();
        let mut calls = 0_u64;
        let (stats, res) = sim.run_with_stats_and_controller(
            |t, row| {
                rows.push((t, row[0], row[1]));
                Ok(())
            },
            1,
            |_t, _cols, _signals, updates| {
                if calls == 280 {
                    return Err("boom".to_string());
                }
                calls += 1;
                updates.push((u_idx, 1.0));
                Ok(())
            },
        );

        match &res {
            Err(SimError::Controller { time_s, message }) => {
                assert!((*time_s - 280e-4).abs() <= 1e-15);
                assert_eq!(message, "boom");
            }
            other => panic!("unexpected result: {other:?}"),
        }
        let diag = res.unwrap_err().to_diagnostic();
        assert_eq!(diag.code, "E252");
        assert_eq!(diag.path, "controller");
        // Calls 0..279 emitted rows 0..=279 (280 rows); call 280 at t = 280*h failed before emit.
        assert_eq!(rows.len(), 280);
        assert_eq!(stats.rows, 280);
    }

    /// Names of the elements asked at grid points, in the order asked.
    fn stepper_names(sim: &Simulator) -> Vec<&str> {
        sim.steppers
            .iter()
            .map(|&e| sim.elements[e].name())
            .collect()
    }

    fn simulator_of(text: &str) -> Simulator {
        let model = openkeito_model::load_str(text).unwrap().model;
        Simulator::from_model(&model).unwrap()
    }

    #[test]
    fn only_elements_that_can_act_are_asked_at_grid_points() {
        // Asked: the step sources and the switch. Not asked: the sine and dc
        // sources, the resistors without a schedule and the capacitor.
        let sim = simulator_of(
            r#"{"format": "openkeito-model", "version": "0.6",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
            "components": [
              {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "sine", "amplitude": 1.0, "frequency_hz": 50.0}},
              {"type": "current_source", "name": "I1", "nodes": ["n2", "gnd"], "waveform": {"type": "step", "time_s": 5e-4, "after": 1.0}},
              {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0},
              {"type": "capacitor", "name": "C1", "nodes": ["n2", "gnd"], "capacitance_f": 1e-6},
              {"type": "switch", "name": "S1", "nodes": ["n2", "n3"], "close_time_s": 2e-4},
              {"type": "resistor", "name": "R2", "nodes": ["n3", "gnd"], "resistance_ohm": 10.0},
              {"type": "voltage_source", "name": "E2", "nodes": ["n4", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "resistor", "name": "R3", "nodes": ["n4", "n5"], "resistance_ohm": 1.0},
              {"type": "voltage_source", "name": "E3", "nodes": ["n5", "gnd"], "waveform": {"type": "step", "time_s": 3e-4, "after": 2.0}}
            ]}"#,
        );
        assert_eq!(stepper_names(&sim), ["I1", "S1", "E3"]);
        // Every element left out answers false, and the list keeps the
        // order of the model.
        let made: Vec<usize> = (0..sim.elements.len()).map(|k| sim.made(k)).collect();
        let expected: Vec<usize> = made
            .into_iter()
            .filter(|&e| sim.elements[e].acts_at_steps())
            .collect();
        assert_eq!(sim.steppers, expected);
    }

    #[test]
    fn elements_with_a_schedule_are_asked_at_grid_points() {
        // The tap changes of a transformer reach its elements as schedules:
        // with them the transformer is asked, without them it is not.
        let model = |taps: &str| {
            format!(
                r#"{{"format": "openkeito-model", "version": "0.6",
                "simulation": {{"time_step_s": 1e-4, "end_time_s": 0.01}},
                "components": [
                  {{"type": "three_phase_source", "name": "G", "bus": "p", "line_voltage_rms_v": 110e3, "frequency_hz": 50.0}},
                  {{"type": "three_phase_ideal_transformer", "name": "T", "buses": ["p", "s"],
                   "rated_voltage_kv": [110.0, 22.0], "tap_changes": {taps}}},
                  {{"type": "resistor", "name": "Ra", "nodes": ["s.a", "gnd"], "resistance_ohm": 100.0}},
                  {{"type": "resistor", "name": "Rb", "nodes": ["s.b", "gnd"], "resistance_ohm": 100.0}},
                  {{"type": "resistor", "name": "Rc", "nodes": ["s.c", "gnd"], "resistance_ohm": 100.0}}
                ]}}"#
            )
        };
        let sim = simulator_of(&model(
            r#"[{"time_s": 0.005, "rated_voltage_kv": [100.0, 22.0]}]"#,
        ));
        let names = stepper_names(&sim);
        assert!(
            !names.is_empty() && names.iter().all(|n| n.starts_with('T')),
            "{names:?}"
        );
        let sim = simulator_of(&model("[]"));
        assert!(stepper_names(&sim).is_empty());
        // A transformer with core loss: the conductance of its core (a
        // resistor) follows the tap of the high-voltage winding, and is
        // asked with its windings; without tap changes nothing is.
        let model = |taps: &str| {
            format!(
                r#"{{"format": "openkeito-model", "version": "0.6",
                "simulation": {{"time_step_s": 1e-4, "end_time_s": 0.01}},
                "components": [
                  {{"type": "three_phase_source", "name": "G", "bus": "p", "line_voltage_rms_v": 66e3, "frequency_hz": 50.0}},
                  {{"type": "three_phase_transformer", "name": "T", "buses": ["p", "s"], "vector_group": "YNyn0",
                   "rated_voltage_kv": [66.0, 6.6], "rated_power_mva": 10.0, "rated_frequency_hz": 50.0,
                   "impedance_percent": 10.0, "resistance_percent": 0.5, "no_load_current_percent": 0.5,
                   "no_load_loss_kw": 10.0, "tap_changes": {taps}}},
                  {{"type": "resistor", "name": "Ra", "nodes": ["s.a", "gnd"], "resistance_ohm": 10.0}},
                  {{"type": "resistor", "name": "Rb", "nodes": ["s.b", "gnd"], "resistance_ohm": 10.0}},
                  {{"type": "resistor", "name": "Rc", "nodes": ["s.c", "gnd"], "resistance_ohm": 10.0}}
                ]}}"#
            )
        };
        let sim = simulator_of(&model(
            r#"[{"time_s": 0.005, "rated_voltage_kv": [62.7, 6.6]}]"#,
        ));
        let names = stepper_names(&sim);
        for core in ["T:a.core", "T:b.core", "T:c.core"] {
            assert!(names.contains(&core), "{names:?}");
        }
        assert!(names.iter().all(|n| n.starts_with('T')), "{names:?}");
        let sim = simulator_of(&model("[]"));
        assert!(stepper_names(&sim).is_empty());
    }

    #[test]
    fn steppers_follow_the_order_in_which_the_model_made_the_elements() {
        assert_eq!(in_made_order(vec![1, 3, 4], None), [1, 3, 4]);
        assert_eq!(
            in_made_order(vec![1, 3, 4], Some(&[4, 0, 3, 1, 2])),
            [4, 3, 1]
        );
        assert!(in_made_order(Vec::new(), Some(&[1, 0])).is_empty());
    }

    /// An element that acts once at `at` and answers `acts_at_steps` with
    /// `answer`.
    struct Acting {
        answer: bool,
        at: f64,
        acted: bool,
    }

    impl Element for Acting {
        fn name(&self) -> &str {
            "R1"
        }
        fn acts_at_steps(&self) -> bool {
            self.answer
        }
        fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
            m.add(1, 1, 1.0);
        }
        fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
            x[1]
        }
        fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
            x[1]
        }
        fn pre_step(&mut self, t: f64, tol: f64, actions: &mut Vec<(String, SwitchAction)>) {
            if !self.acted && t >= self.at - tol {
                self.acted = true;
                actions.push(("R1".to_string(), SwitchAction::Step));
            }
        }
    }

    /// The source and resistor of `mocks`, with the resistor replaced by an
    /// element that acts at 3 µs and answers `acts_at_steps` with `answer`.
    fn with_acting(answer: bool) -> Simulator {
        let mut sim = simulator_of(
            r#"{"format": "openkeito-model", "version": "0.5",
            "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5},
            "components": [
              {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
            ]}"#,
        );
        assert!(sim.steppers.is_empty());
        let k = (0..sim.elements.len())
            .find(|&e| sim.elements[e].name() == "R1")
            .unwrap();
        sim.elements[k] = Box::new(Acting {
            answer,
            at: 3e-6,
            acted: false,
        });
        sim.refresh_roles();
        sim
    }

    #[test]
    fn an_element_that_can_act_is_asked_and_acts() {
        let sim = with_acting(true);
        assert_eq!(stepper_names(&sim), ["R1"]);
        let stats = sim.run(|_, _| Ok(())).unwrap();
        let events: Vec<(&str, &str)> = stats
            .events
            .iter()
            .map(|e| (e.component.as_str(), e.action))
            .collect();
        assert_eq!(events, [("R1", "step")]);
        assert!((stats.events[0].time_s - 3e-6).abs() < 1e-12);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "R1 answers acts_at_steps with false but acted")]
    fn an_element_that_acts_against_its_answer_panics_in_debug_builds() {
        // Left out of the list, its action would be lost in a release
        // build; a debug build asks it anyway and stops.
        let sim = with_acting(false);
        assert!(sim.steppers.is_empty());
        let _ = sim.run(|_, _| Ok(()));
    }

    /// 1 ohm to gnd that refuses the parts of a step below about 0.04 of it:
    /// before anything is solved (`late` is false), or at their last stage, whose
    /// operating point never agrees with the solution.
    struct Refusing {
        a: Node,
        limit: f64,
        late: bool,
        refused: Arc<AtomicU64>,
    }

    impl Element for Refusing {
        fn name(&self) -> &str {
            "RM"
        }
        fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
            let i = self.a.unwrap();
            m.add(i, i, 1.0);
        }
        fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
            element::volt(x, self.a)
        }
        fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
            element::phasor(x, self.a)
        }
        fn acts_at_steps(&self) -> bool {
            false
        }
        fn prepare_alpha(&mut self, alpha: f64) -> Result<(), String> {
            if !self.late && alpha > self.limit {
                self.refused.fetch_add(1, Ordering::Relaxed);
                return Err("refused".into());
            }
            Ok(())
        }
        fn has_operating_point(&self) -> bool {
            true
        }
        fn update_operating_point(
            &mut self,
            _t: f64,
            stage: &Stage,
            _x: &[f64],
        ) -> element::OperatingPoint {
            let last = stage.commit && stage.time_fraction == 1.0;
            if self.late && last && stage.alpha > self.limit {
                self.refused.fetch_add(1, Ordering::Relaxed);
                return element::OperatingPoint::RhsChanged;
            }
            element::OperatingPoint::Consistent
        }
    }

    /// The first row that an element stamps.
    struct First(Node);

    impl Stamp for First {
        fn add(&mut self, row: usize, _col: usize, _value: f64) {
            self.0.get_or_insert(row);
        }
    }

    #[test]
    fn a_refused_part_leaves_nothing_behind() {
        // A switch and a diode beside coils and capacitors, with commands 0.02 of
        // a step before a grid point and after one. The part refused at its last
        // stage has committed others, set factors and left a solution: the run
        // must go on to the bit as when nothing of it was solved.
        let h = 1e-5;
        for (method, partitioning) in ["2s-dirk", "trapezoidal"]
            .into_iter()
            .flat_map(|m| [(m, "off"), (m, "every_line")])
        {
            let text = serde_json::json!({
                "format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": h, "end_time_s": 30.0 * h, "method": method,
                    "switching": "interpolated", "partitioning": partitioning},
                "components": [
                    {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                     "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 4e3}},
                    {"type": "inductor", "name": "L", "nodes": ["s", "a"], "inductance_h": 1e-5,
                     "initial_current_a": 0.0},
                    {"type": "resistor", "name": "RM", "nodes": ["a", "gnd"], "resistance_ohm": 1.0},
                    {"type": "switch", "name": "S", "nodes": ["a", "b"], "close_time_s": 5.98 * h,
                     "open_time_s": 12.02 * h, "open_at_current_zero": false},
                    {"type": "capacitor", "name": "C", "nodes": ["b", "gnd"], "capacitance_f": 3e-6},
                    {"type": "diode", "name": "D", "nodes": ["b", "d"]},
                    {"type": "resistor", "name": "RD", "nodes": ["d", "gnd"], "resistance_ohm": 2.0},
                    // A contact of 0.1 uohm before 10 pF: a short part is one of
                    // which the solution too can be taken back.
                    {"type": "resistor", "name": "RW", "nodes": ["a", "w"], "resistance_ohm": 1e12},
                    {"type": "resistor", "name": "RK", "nodes": ["w", "k"], "resistance_ohm": 1e-7},
                    {"type": "capacitor", "name": "CK", "nodes": ["k", "gnd"], "capacitance_f": 1e-11},
                    {"type": "bergeron_line", "name": "LN", "nodes": [["a"], ["e"]], "length_km": 6.0,
                     "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                        "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}},
                    {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 100.0}
                ],
                "outputs": [{"type": "node_voltage", "node": "b"}, {"type": "node_voltage", "node": "e"},
                    {"type": "branch_current", "component": "L"}]
            });
            let run = |late: bool| {
                let model = openkeito_model::load_str(&text.to_string()).unwrap().model;
                let mut sim = Simulator::from_model(&model).unwrap();
                let k = (0..sim.elements.len())
                    .find(|&e| sim.elements[e].name() == "RM")
                    .unwrap();
                let mut found = First(None);
                sim.elements[k].stamp(1.0, &mut found);
                let refused = Arc::new(AtomicU64::new(0));
                sim.elements[k] = Box::new(Refusing {
                    a: found.0,
                    limit: 25.0 / h,
                    late,
                    refused: refused.clone(),
                });
                sim.refresh_roles();
                let mut rows: Vec<Vec<u64>> = Vec::new();
                let stats = sim
                    .run(|_, row| {
                        rows.push(row.iter().map(|v| v.to_bits()).collect());
                        Ok(())
                    })
                    .unwrap();
                assert!(refused.load(Ordering::Relaxed) > 0);
                (rows, stats)
            };
            let (none, late) = (run(false), run(true));
            let what = format!("{method}, {partitioning}");
            assert_eq!(none.1.parts > 1, partitioning != "off", "{what}");
            assert!(none.1.max_condition_estimate > 5e9, "{what}");
            assert_eq!(none.0, late.0, "{what}");
            let events = |s: &RunStats| {
                let of = s.events.iter();
                of.map(|e| (e.time_s.to_bits(), e.component.clone()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(events(&none.1), events(&late.1), "{what}");
            assert_eq!(none.1.moved_instants, late.1.moved_instants, "{what}");
            assert_eq!(none.1.moved_instants.unwrap().moved, 2, "{what}");
        }
    }
}
