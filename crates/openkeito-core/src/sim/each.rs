//! Steps with switching actions solved part by part (issue #51).
//!
//! A step in which nothing switches is solved part by part already
//! (`plain_step`): within it a part reads nothing that another part writes.
//! A step with an action, or one split at a switching instant, is solved
//! stage by stage over the whole circuit (`Simulator::step`,
//! `Simulator::step_split`): every part is split where any part switches,
//! the diode states of every part are settled with a trial solution, and
//! every line takes the second value of an action anywhere.
//!
//! Here every part solves the step on its own: the actions of its own
//! elements at the grid point, its own switching instants within the step
//! (zero crossings of its diodes, the instants of its switches and of the
//! gate signals of its elements), and the trial solutions after them. A
//! part in which nothing happens takes a regular step. What joins the parts
//! are links whose ends are solved apart (`LinkEnds`): every travel time is
//! longer than one step, so what an end reads in a step lies at or before
//! its start, in the histories of both ends, whatever the places at which
//! the other part solves the step. The result therefore does not depend on
//! the order of the parts. No approximation is added; against the run in
//! which every part is split where any part switches, the result differs by
//! the error of the method over the parts of a step that are no longer
//! split there, and by the interpolation of the lines between other
//! samples.
//!
//! A part is solved through a `PartCtx`: its elements, factors, unknowns
//! and staged values, and a `PartState` with everything it keeps and works
//! in (the zones it acted in, the crossings it located, its actions, its
//! preview of the control signals, its events and counts of the step, the
//! currents at the ports of its link ends). What every part reads during
//! the step and none writes is in `Shared`. What the parts counted is added
//! to the run in the order of the parts, and their events are put in the
//! order of an instant over the whole circuit, so that neither the order in
//! which the parts are solved (`Simulator::with_part_order`) nor, later,
//! the threads that solve them change a result.
//!
//! The controls are evaluated at grid points on the solution of every part,
//! as before. A block that changes its state within a step on a previewed
//! gate signal (`Block::accept`, the latches, and with "interpolated" the
//! timers that count from an instant) would see the instants of the
//! parts out of their order: a model with such a block keeps the steps over
//! the whole circuit, as does a circuit with a link whose ends cannot be
//! solved apart (a travel time of one step, a frequency-dependent line, an
//! end with nodes in two parts).

use std::collections::BTreeMap;

use openkeito_model::Method;

use super::corners::{CircuitCorners, Corners, Follow, Kink};
use super::moved::Moved;
use super::overshoot::{self, Guard, Ladder, Look};
use super::parts::{
    eval_terms, peak_magnitudes, Counts, Entry, Layout, Magnitudes, Outputs, Part, PartError,
    PartGroup, PartLu, PartRun, Plain, Version, WentOn,
};
use super::report::{
    cancel_reversals_by, push_event, Events, PartBalanceReport, RunCounts, SwitchEvent,
    ThreadChoiceReport, ThreadDecision, ThreadSearch,
};
use super::segments::{moved_by_refusal, refused, return_segments, segments_of};
use super::split::{
    acting_on_time, command_tolerance, instant_limit_of, is_short, latest_crossing,
    scheduled_times, shortest_part, shortest_trial, time_tolerance, wider, At, Crossings, First,
    Quiet, Scheduled, Taken, EARLY, EARLY_CHARGE, PLACED_AGAIN, SAFE_PART,
};
use super::stages::{Damping, StepKind};
use super::switching::{
    end_between, firing_first, gaps_last, is_too_short, last_trial, longer_trial, may_end,
    may_wait, reversal_time, reverse_at_start, shorter_trial, shortest_reversal, watch_reversal,
    Waits, RECOVERED, SHORTER, WAIT,
};
use super::{
    part_error_in, ControllerHook, DampWatch, GridPoint, Matrix, RunStats, SimError, Simulator,
    Stages, Steady, Work, DAMPING_FLOOR, MAX_DAMPING_EXTENSIONS,
};
use crate::clock::Stopwatch;
use crate::control::{
    Controls, ControlsPartitionPlan, PartControlError, PartControls, PartPreview, NO_WIDTH,
};
use crate::element::{Element, EndView, SignalResponse, Stage, State, SwitchAction, Tolerance};

/// Maximum number of consecutive steps solved per part inside a single
/// windowed multi-step hand-over.
const MAX_CHUNK: usize = 16;

/// Earliest error raised by one part during a windowed multi-step chunk.
/// Ordered strictly by `(chunk_step, phase, tie_breaker)` across parts so
/// multi-threaded chunks always match single-step execution deterministically.
enum ChunkError {
    GridPoint(u64, SimError),
    Step(u64, SimError),
    Control(u64, PartControlError),
}

impl ChunkError {
    fn step(&self) -> u64 {
        match self {
            ChunkError::GridPoint(j, _) | ChunkError::Step(j, _) | ChunkError::Control(j, _) => *j,
        }
    }

    fn phase(&self) -> u8 {
        match self {
            ChunkError::GridPoint(_, _) => 0,
            ChunkError::Step(_, _) => 1,
            ChunkError::Control(_, _) => 2,
        }
    }

    /// True when `(self, p_self)` precedes `(other, p_other)` in the exact
    /// single-step execution order.
    fn precedes(&self, p_self: usize, other: &ChunkError, p_other: usize) -> bool {
        let key_self = (self.step(), self.phase());
        let key_other = (other.step(), other.phase());
        if key_self != key_other {
            return key_self < key_other;
        }
        match (self, other) {
            (ChunkError::Control(_, a), ChunkError::Control(_, b)) => a.precedes(b),
            _ => p_self < p_other,
        }
    }
}

/// Parameters for one windowed multi-step hand-over (`Simulator::step_chunk`).
#[derive(Clone, Copy)]
pub(super) struct ChunkPlan {
    /// Number of consecutive steps (`>= 2`, `<= MAX_CHUNK`) to run.
    pub(super) count: u64,
    /// Number of threads to use for this chunk.
    threads: usize,
    /// `Some(counted)` when `ThreadChoice` is actively searching; `None` when
    /// holding or using exact thread counts.
    search_counted: Option<bool>,
}

/// Where one local control measurement of a part reads its value at `t1`.
#[derive(Clone, Copy)]
enum PartMeasSource {
    /// Index into part `p`'s `staged` slice (written by `record` or `PartGroup::run`).
    Staged(usize),
    /// `(local_element_index, signal_index)` within part `p`'s `elements` slice
    /// (read after `advance`).
    ElementSignal(usize, usize),
}

/// What a part keeps from step to step when it takes its own switching
/// instants, and what it works in during a step. Elements are numbered
/// among those of the circuit. On cache lines of its own: the parts of a
/// step write theirs side by side.
#[repr(align(128))]
pub(super) struct PartState {
    /// The ends of links in the part: link and end.
    ends: Vec<(usize, usize)>,
    /// Its elements whose `pre_step_changed` can act, in the order of the
    /// model (`Simulator::steppers`).
    steppers: Vec<usize>,
    /// Its diodes, in the order of `Simulator::diodes`.
    diodes: Vec<usize>,
    /// See `Simulator::snubbers`.
    snubbers: Vec<super::snubbers::Snubber>,
    /// Those of `Simulator::reversals` in the part.
    reversals: Vec<usize>,
    /// `Simulator::reversals_due` of the part.
    reversals_due: bool,
    /// Its elements that are told the time and that read control signals.
    timed: Vec<usize>,
    signal_readers: Vec<usize>,
    crossings: Crossings,
    action_times: Vec<f64>,
    next_action: usize,
    /// The instants moved away from their commands (`Simulator::moved`).
    moved: Moved,
    /// `Simulator::restamped` of the part.
    restamped: u64,
    /// See `Simulator::taken`.
    taken: Taken,
    /// Largest number of switching instants placed within one step.
    instant_limit: u64,
    /// Something in the part keeps what every stage leaves (a line, or the
    /// end of a link).
    stage_history: bool,
    /// See `Simulator::damp_until` and `gap_until`.
    damp_until: f64,
    /// See `Simulator::follows`.
    follows: Follow,
    /// See `Simulator::row_share`.
    row_share: Option<f64>,
    gap_until: f64,
    /// The corners of the sources of the circuit that lines join to the part.
    corners: Corners,
    /// See `Work::instant_time`.
    instant_time: f64,
    instant_states: Vec<i8>,
    /// The stage coefficient of the factors in use.
    alpha: f64,
    /// The entries of the links in its matrix for one stage coefficient
    /// other than that of the regular stages.
    boundary_other: (f64, Vec<Entry>),
    /// Largest voltage and current of its solutions in the present step,
    /// of its solution at the end of the step, and over the run up to the
    /// start of the present step.
    peaks: (f64, f64),
    end_peaks: (f64, f64),
    /// The step was solved in short parts (`PartCtx::end_peaks`).
    short_step: bool,
    run_peaks: (f64, f64),
    /// `Simulator::rounding_watch` of the part.
    rounding_watch: bool,
    /// Largest condition estimate of this part's regular-stage factorizations
    /// up to the start of the present step (for `shortest_part`).
    regular_condition: f64,
    /// The gaps of the part that sparked over and are watched
    /// (`Simulator::damp_watch`), and the gaps whose damping reached its
    /// limit in the present step.
    damp_watch: Vec<DampWatch>,
    capped: Vec<usize>,
    /// `Simulator::guard`, `guarded` and `overshot` of the part.
    guard: Guard,
    look: Look,
    overshot: bool,
    /// The zones the part acted in since its last action
    /// (`Simulator::acted`), numbered within the part (`Each::zone_place`);
    /// the last place is for any zone outside the part.
    acted: Vec<bool>,
    /// `Simulator::instant` of the part.
    instant: super::switching::SameInstant,
    /// The crossings located in the last attempt (`Simulator::located`).
    located: Vec<(usize, f64)>,
    /// The solution at the start of a step that can be solved again from there.
    x_start: Vec<f64>,
    /// The switching actions being handled.
    actions: Vec<(String, SwitchAction)>,
    /// The control signals previewed at `preview_time` (NaN when none).
    preview: Vec<f64>,
    preview_time: f64,
    /// Minimal preview sub-program for the signals read by this part's
    /// switching elements (`None` falls back to previewing all blocks).
    preview_plan: Option<PartPreview>,
    /// Independent per-part control subgraph (`Some` when controls are
    /// partitioned across parts after `t = 0+`).
    controls: Option<Box<PartControls>>,
    /// Local measurement sources and staging buffer for `controls`.
    meas_sources: Vec<PartMeasSource>,
    meas_buf: Vec<f64>,
    /// Control evaluation error and timing for the current step (staged in
    /// `rest_*` during `one_call` until every part's grid point succeeds).
    control_error: Option<PartControlError>,
    rest_control_error: Option<PartControlError>,
    control_s: f64,
    rest_control_s: f64,
    /// `(output_row_col, control_signal_index)` for signal probes canonically
    /// owned by this part's `PartControls`.
    signal_probe_slots: Vec<(usize, usize)>,
    /// `(grid_forming_limit_slot, control_signal_index)` for grid-forming limit
    /// flags canonically owned by this part's `PartControls`.
    gfl_signals: Vec<(usize, usize)>,
    /// Per-part staging buffers and per-step bitmasks for windowed multi-step
    /// chunks (`step_chunk`).
    chunk_staged: Vec<f64>,
    chunk_signal_values: Vec<f64>,
    chunk_gfl_last: Vec<f64>,
    /// Per-part trapezoidal alternation watch metadata (empty under 2S-DIRK):
    /// `(local_element_index, global_derivative_offset, count)`.
    alt_holders: Vec<(usize, usize, usize)>,
    alt_volt_unknowns: Vec<usize>,
    alt_curr_unknowns: Vec<usize>,
    chunk_alt_derivs: Vec<f64>,
    chunk_alt_scales: Vec<[f64; 2]>,
    chunk_solves: [u64; MAX_CHUNK],
    chunk_split_mask: u64,
    chunk_limit_mask: u64,
    chunk_active_mask: u64,
    chunk_err: Option<ChunkError>,
    /// What the part had counted in every step of the chunk it took or
    /// failed in.
    chunk_marks: Vec<ChunkMark>,
    /// The vertices of the carriers within a part of the step.
    vertices: Vec<f64>,
    /// The ports of its link ends: the unknown within the part and the
    /// place in `port_b`; the currents of its link ends there; the first
    /// place of every end of `ends`; room for the ports of a link.
    ports: Vec<(usize, usize)>,
    port_b: Vec<f64>,
    end_slots: Vec<usize>,
    link_values: Vec<f64>,
    /// What the part did in the present step: its events and the counts of
    /// its trial solutions and instants, whether it took an action that
    /// ends the steady state, and the error it stopped at.
    stats: PartStats,
    steady_off: bool,
    error: Option<SimError>,
    /// What the actions at the grid point of the step left.
    point: GridPoint,
    /// The ends (places in `ends`) that the actions at the grid point
    /// touched while the part had no view of them: told at the start of the
    /// rest of the step.
    deferred: Vec<usize>,
    /// When the grid point and the rest of the step are one task
    /// (`Simulator::step_each`): what `stats` and `capped` held after the
    /// grid point, and the end of the steady state and the error of the
    /// rest of the step, kept apart until every grid point succeeded.
    grid_mark: StatsMark,
    rest_steady_off: bool,
    rest_error: Option<SimError>,
    /// Vectors that the grid point, the instants and the trial solutions of
    /// the part work in, taken and given back (`PartCtx::states`): a step
    /// allocates nothing once they are large enough (issue #19).
    spare_states: Vec<Vec<i8>>,
    spare_currents: Vec<Vec<f64>>,
    spare_indices: Vec<Vec<usize>>,
    /// The diode states tried by `settle`, one after the other, and the
    /// diodes it changed.
    visited: Vec<i8>,
    settle_changed: Vec<bool>,
    /// The entries of one link while `boundary_other` is made.
    boundary_scratch: Vec<(usize, usize, f64)>,
}

/// The counts of `PartStats` and the number of gaps capped at one moment.
#[derive(Clone, Copy, Default)]
struct StatsMark {
    events: usize,
    resolves: u64,
    max_resolves_per_step: u64,
    cycle_fallbacks: u64,
    instants_within_steps: u64,
    capped: usize,
}

/// What a part had counted since the start of a chunk when it ended one of
/// its steps (or failed in it), so that a run that ends within the chunk
/// keeps what it had counted by then (`Simulator::chunk_counts`).
#[derive(Clone, Copy)]
struct ChunkMark {
    /// After the grid point of the step, and at its end.
    grid: StatsMark,
    end: StatsMark,
    factorizations: u64,
    solves: u64,
    condition: f64,
    iterations: u64,
    max_iterations: u64,
    overshoots: u64,
    unresolved: u64,
    control_loops: u64,
}

impl RunCounts {
    /// Adds what a part counted between two marks.
    fn add_part(&mut self, to: &StatsMark, from: &StatsMark) {
        self.resolves += to.resolves - from.resolves;
        self.max_resolves_per_step = self.max_resolves_per_step.max(to.max_resolves_per_step);
        self.cycle_fallbacks += to.cycle_fallbacks - from.cycle_fallbacks;
        self.instants_within_steps += to.instants_within_steps - from.instants_within_steps;
    }
}

impl PartState {
    /// True when the part has any element that can act at a grid point
    /// (diodes, steppers, signal readers, or gaps watched for damping).
    #[inline]
    fn can_grid_point(&self) -> bool {
        !self.diodes.is_empty()
            || !self.steppers.is_empty()
            || !self.signal_readers.is_empty()
            || !self.damp_watch.is_empty()
    }

    /// Marks what the part counted so far (`grid_mark`).
    fn mark(&mut self) {
        self.grid_mark = self.counted();
    }

    /// What the part counted so far.
    #[inline]
    fn counted(&self) -> StatsMark {
        let ps = &self.stats;
        StatsMark {
            events: ps.events.len(),
            resolves: ps.resolves,
            max_resolves_per_step: ps.max_resolves_per_step,
            cycle_fallbacks: ps.cycle_fallbacks,
            instants_within_steps: ps.instants_within_steps,
            capped: self.capped.len(),
        }
    }

    /// Forgets what the part counted after `grid_mark`, and the end of the
    /// steady state and the error of the rest of the step.
    fn back_to_mark(&mut self) {
        let m = self.grid_mark;
        let ps = &mut self.stats;
        ps.events.truncate(m.events);
        ps.resolves = m.resolves;
        ps.max_resolves_per_step = m.max_resolves_per_step;
        ps.cycle_fallbacks = m.cycle_fallbacks;
        ps.instants_within_steps = m.instants_within_steps;
        self.capped.truncate(m.capped);
        self.rest_steady_off = false;
        self.rest_error = None;
        self.rest_control_error = None;
        self.rest_control_s = 0.0;
    }
}

/// What a part did in a step and the run counts (`RunStats`): its events,
/// trial solutions and instants.
#[derive(Default)]
struct PartStats {
    events: Vec<SwitchEvent>,
    resolves: u64,
    max_resolves_per_step: u64,
    cycle_fallbacks: u64,
    instants_within_steps: u64,
}

impl Events for PartStats {
    #[inline]
    fn events(&mut self) -> &mut Vec<SwitchEvent> {
        &mut self.events
    }
}

/// What the parts of a call of `for_each_part` did, taken in the order of
/// the parts.
#[derive(Default)]
struct StepAcc {
    tally: Tally,
    /// A part took an action: the steady state ends.
    steady_off: bool,
    /// The first part (in the order of the model) that failed, and its
    /// error.
    failed: Option<(usize, SimError)>,
    /// With `collect`: the events and counts of the parts (those up to the
    /// one that failed), and the gaps whose damping reached its limit.
    collect: bool,
    stats: PartStats,
    capped: Vec<usize>,
    /// A part kept events or counts that were not collected.
    pending: bool,
    /// The grid point of every part.
    points: Vec<GridPoint>,
}

impl StepAcc {
    /// Takes what part `p` did (its tally is taken apart).
    fn absorb(&mut self, p: usize, s: &mut PartState) {
        if let Some(point) = self.points.get_mut(p) {
            *point = s.point;
        }
        self.steady_off |= std::mem::take(&mut s.steady_off);
        if let Some(e) = s.error.take() {
            self.failed.get_or_insert((p, e));
        }
        let ps = &s.stats;
        let empty = ps.events.is_empty()
            && ps.resolves == 0
            && ps.cycle_fallbacks == 0
            && ps.instants_within_steps == 0
            && ps.max_resolves_per_step == 0
            && s.capped.is_empty();
        self.pending |= !self.collect && !empty;
        if self.collect && !empty {
            let ps = &mut s.stats;
            if self.failed.as_ref().is_none_or(|f| p <= f.0) {
                let out = &mut self.stats;
                out.events.append(&mut ps.events);
                out.resolves += ps.resolves;
                out.max_resolves_per_step = out.max_resolves_per_step.max(ps.max_resolves_per_step);
                out.cycle_fallbacks += ps.cycle_fallbacks;
                out.instants_within_steps += ps.instants_within_steps;
                self.capped.append(&mut s.capped);
            }
            *ps = PartStats {
                events: std::mem::take(&mut ps.events),
                ..PartStats::default()
            };
            ps.events.clear();
            s.capped.clear();
        }
    }
}

/// The parts that solve their switching steps on their own.
pub(super) struct Each {
    parts: Vec<PartState>,
    /// Per link: its ports at each end, within the ports of the link.
    end_ports: Vec<[Vec<usize>; 2]>,
    /// The place of the events of every element at one instant
    /// (`event_place`), by its name.
    event_order: std::collections::HashMap<String, (u8, usize)>,
    /// The part of every zone (`ALL_PARTS` when the zones are not numbered
    /// within parts) and its place among the zones of that part.
    zone_part: Vec<u32>,
    zone_place: Vec<u32>,
    /// The place of every end of every link among the ends of all parts,
    /// in the order of the parts.
    end_place: Vec<[usize; 2]>,
    /// The links that get views at the grid points: those with an end in a
    /// part with diodes, whose trial solution reads them.
    grid_links: Vec<bool>,
    /// Every element whose current sets the thresholds of the diode states
    /// lies in a part: the peaks at the end of a step are those of the
    /// parts (`PartState::end_peaks`).
    peaks_by_part: bool,
    /// The order in which the parts of a step are solved
    /// (`Simulator::with_part_order`), and whether that is the order of the
    /// model.
    order: Vec<usize>,
    in_order: bool,
    /// What the parts of a step did (kept for its vectors).
    acc: StepAcc,
    /// Whether the present step uses the threads of the pool, and the
    /// groups of parts of the threads (one per thread, made when first
    /// used), together with the group index of each part.
    choice: ThreadChoice,
    groups: Vec<Vec<usize>>,
    part_group: Vec<usize>,
    /// The tally of every part, when they are not solved in the order of
    /// the model.
    tallies: Vec<Tally>,
    /// The weights the groups are made from, learned from the switching
    /// events of the parts.
    balance: PartBalance,
    /// True when at least one part has an element that watches for zero
    /// crossings unconditionally throughout the run (such as a diode,
    /// thyristor, or spark gap). When true, `has_active_crossings` returns
    /// true in O(1) without scanning `crossing_parts`, and link histories
    /// are split upfront in `prepare_each`.
    always_watching: bool,
    /// Parts that can act at a grid point (`PartState::can_grid_point`),
    /// kept sorted without duplicates.
    grid_parts: Vec<usize>,
    /// Parts that can schedule an instant within a step (`crossings`,
    /// `signal_readers`, or `action_times`).
    scheduled_parts: Vec<usize>,
    /// Parts with zero-crossing functions (`!crossings.is_empty()`).
    crossing_parts: Vec<usize>,
    /// Largest `PartState::special_until` across all parts.
    special_until_max: f64,
    /// True when every part's `PartState::alpha` already equals the regular
    /// stage coefficient.
    all_regular_alpha: bool,
    /// True when at least one part reads control signals.
    has_signal_readers: bool,
    /// True when every part reads control signals.
    all_signal_readers: bool,
    /// Sliding 64-step bitmask of `grid` steps that were not quiet (bit 0 is
    /// the most recent step). When at least half of the last 64 steps had
    /// actions on multiple threads, `one_call` fuses `grid_point` and `whole`
    /// into a single hand-over.
    grid_act_recent: u64,
    /// Scratch buffer for per-part end-of-step `(voltage, current)` peaks
    /// during `plain_step` when the circuit has diodes; empty otherwise.
    pub(super) plain_peaks: Vec<(f64, f64)>,
    /// Verified control partition plan built in `prepare_each` and consumed by
    /// `activate_part_controls` on the first `step_each` when no external
    /// controller hook is active.
    controls_plan: Option<ControlsPartitionPlan>,
    /// True once `PartState::controls` owns the partitioned control blocks.
    part_controls_active: bool,
    /// Maximum consecutive steps (`>= 2`, `<= MAX_CHUNK`) that every link's
    /// travel time permits per windowed hand-over (0 when disabled).
    chunk_max: u64,
    /// True once every link has both ends locked past `LOCK_ACTIONS`.
    links_locked: bool,
    /// Active chunk alternation-watch bitmasks (non-zero only during
    /// `step_chunk` under the trapezoidal rule).
    alt_sample_mask: u64,
    alt_scale_mask: u64,
    /// Total steps executed through `step_chunk` (used by unit tests to verify
    /// that windowed chunk execution actually ran).
    #[cfg(test)]
    pub(super) chunk_steps_run: u64,
}

impl Each {
    /// Minimum active steps in the last 64 `grid` steps for multi-threaded
    /// runs to fuse `grid_point` and `whole` into one hand-over.
    const GRID_ONE_CALL_MIN_ACTIVE: u32 = 32;

    /// Tells the parts what the instant t = 0 took over the whole circuit.
    pub(super) fn taken_at_start(&mut self, taken: Taken, moved: &Moved) {
        for s in &mut self.parts {
            s.taken = taken;
            s.moved.start_from(moved);
        }
    }

    /// Updates each part's `regular_condition` from its own regular-stage
    /// factorization history in `lu`.
    pub(super) fn sync_regular_condition(&mut self, lu: &super::parts::Lu) {
        for (p, s) in self.parts.iter_mut().enumerate() {
            s.regular_condition = s.regular_condition.max(lu.parts[p].regular_condition);
        }
    }

    /// Merges the per-part peaks recorded by `plain_step` into each part's
    /// running `run_peaks`.
    pub(super) fn absorb_plain_peaks(&mut self) {
        for (s, &(v, i)) in self.parts.iter_mut().zip(&self.plain_peaks) {
            s.run_peaks = (s.run_peaks.0.max(v), s.run_peaks.1.max(i));
        }
    }

    /// Records part `p` in `grid_parts` in ascending order without duplicates.
    fn add_grid_part(&mut self, p: usize) {
        if let Err(pos) = self.grid_parts.binary_search(&p) {
            self.grid_parts.insert(pos, p);
        }
    }

    /// Records whether the most recent `grid` step was active (`!quiet`).
    #[inline]
    fn record_grid_step(&mut self, active: bool) {
        self.grid_act_recent = (self.grid_act_recent << 1) | u64::from(active);
    }

    /// True when recent `grid` steps were active often enough for one
    /// multi-threaded hand-over to pay.
    #[inline]
    fn grid_mostly_active(&self) -> bool {
        self.grid_act_recent.count_ones() >= Self::GRID_ONE_CALL_MIN_ACTIVE
    }

    /// Sums per-part control preview calls and estimated seconds (when detail
    /// timing is enabled).
    pub(super) fn preview_timing(&self) -> (u64, f64) {
        let mut calls = 0u64;
        let mut secs = 0.0;
        for s in &self.parts {
            if let Some(pc) = s.controls.as_ref() {
                calls += pc.preview_calls();
                secs += pc.preview_seconds();
            }
        }
        (calls, secs)
    }
}

/// Records each part's thread group index across `groups` so `for_each_part`
/// can place each part directly into its group's lock without a scratch table.
fn sync_part_groups(groups: &[Vec<usize>], part_group: &mut Vec<usize>) {
    let parts: usize = groups.iter().map(Vec::len).sum();
    part_group.resize(parts, 0);
    let mut seen = 0usize;
    for (k, g) in groups.iter().enumerate() {
        for &p in g {
            part_group[p] = k;
            seen += 1;
        }
    }
    debug_assert_eq!(seen, parts);
}

/// The weights of the parts for their groups on the threads (issue #24).
/// The groups (`groups_of`) are first made by the work of the parts
/// (`parts::work`), which does not see how often a part switches: a part
/// with a carrier four times as fast takes three times as long per step,
/// and two of them in one group hold every step up. While the threads stay
/// the same (the choice holds, or the run has its threads exactly), each
/// part counts its switching events (no clock is read: the counts and so
/// the groups are the same in every run), and at the end of a window of
/// `WINDOW` steps the weight of part p is `work_p x (1 + EVENT_WEIGHT x
/// e_p)`, e_p its events per step in the window. When the groups made by
/// these weights have a largest load below 1 - `GAIN_TENTHS` / 10 times
/// that of the groups in use (both by these weights), they solve the
/// following steps (at most once a window; the threads are not searched
/// again for it). Groups made for another number of threads,
/// and the candidates of the next search of the threads
/// (`ThreadChoice::reladder`), take the weights of the last change.
///
/// Only with at least `PARTS_PER_THREAD` parts per thread: with one or two
/// parts per group the heaviest part of a step decides, which changes from
/// step to step, and on cores of different speeds one part per fast core
/// gained nothing. A group decides only which thread solves a part; the
/// rows, events and counts are those of one thread to the last bit
/// whatever the groups.
pub(super) struct PartBalance {
    /// `parts::work` of every part.
    work: Vec<usize>,
    /// The switching events of every part in the present window, each
    /// added to by the thread that solves the part.
    events: Vec<EventSlot>,
    /// Whether the parts of the present step count their events.
    counting: bool,
    /// Steps of the present window and the threads that solved them (0: no
    /// window).
    steps: u32,
    threads: usize,
    /// The weights of the last change of the groups, if any.
    learned: Option<Vec<usize>>,
    /// Whether the groups in use were made from `learned`.
    by_events: bool,
    /// The load of every group after the last window (`PartBalanceReport`).
    loads: Vec<f64>,
    regroups: u64,
    windows: u64,
    /// A step was counted.
    used: bool,
    log: bool,
    /// The length of the windows of a test, in which the groups change at
    /// the end of every window, by weights turned around the parts.
    #[cfg(test)]
    forced: Option<u32>,
    /// The groups made at every change, with the step.
    #[cfg(test)]
    history: Vec<(u64, Vec<Vec<usize>>)>,
}

/// The events of one part on a cache line of its own. Only the thread that
/// solves the part in a call writes it; the time loop reads it between
/// calls.
#[repr(align(128))]
#[derive(Default)]
struct EventSlot(std::sync::atomic::AtomicU64);

#[cfg(test)]
thread_local! {
    /// The windows that the next `Simulator::prepare_each` of this thread
    /// takes (`PartBalance::forced`).
    static FORCED_BALANCE: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
}

impl PartBalance {
    const WINDOW: u32 = 512;
    const EVENT_WEIGHT: usize = 4;
    /// The groups change when their largest load drops by this fraction
    /// (in tenths).
    const GAIN_TENTHS: u64 = 1;
    const PARTS_PER_THREAD: usize = 3;

    fn new(work: Vec<usize>, log: bool) -> PartBalance {
        PartBalance {
            events: work.iter().map(|_| EventSlot::default()).collect(),
            work,
            counting: false,
            steps: 0,
            threads: 0,
            learned: None,
            by_events: false,
            loads: Vec::new(),
            regroups: 0,
            windows: 0,
            used: false,
            log,
            #[cfg(test)]
            forced: FORCED_BALANCE.with(std::cell::Cell::get),
            #[cfg(test)]
            history: Vec::new(),
        }
    }

    /// Whether the groups of `threads` threads are made by the events: at
    /// least two threads and `PARTS_PER_THREAD` parts for each.
    fn applies(&self, threads: usize) -> bool {
        #[cfg(test)]
        if self.forced.is_some() {
            return threads >= 2 && self.work.len() >= 2;
        }
        threads >= 2 && self.work.len() >= Self::PARTS_PER_THREAD * threads
    }

    /// The weights that the groups of `threads` threads are made from.
    fn weights_for(&self, threads: usize) -> &[usize] {
        match &self.learned {
            Some(w) if self.applies(threads) => w,
            _ => &self.work,
        }
    }

    /// The groups of `threads` threads.
    fn groups(&mut self, threads: usize) -> Vec<Vec<usize>> {
        self.by_events = self.learned.is_some() && self.applies(threads);
        groups_of(self.weights_for(threads), threads)
    }

    /// The load of every group of `groups` by `weights`.
    fn loads_of(groups: &[Vec<usize>], weights: &[usize]) -> Vec<u64> {
        groups
            .iter()
            .map(|g| g.iter().map(|&p| weights[p] as u64).sum())
            .collect()
    }

    /// Starts a window anew: no steps, no events.
    fn reset(&mut self) {
        self.steps = 0;
        self.threads = 0;
        for slot in &self.events {
            slot.0.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The weights of the window that ends, `work x (WINDOW + EVENT_WEIGHT
    /// x events)` (in integers: `WINDOW` times `work x (1 + EVENT_WEIGHT x
    /// events per step)`), and a new window.
    fn window_weights(&mut self, window: u32) -> Vec<usize> {
        let weights = self
            .work
            .iter()
            .zip(&self.events)
            .map(|(&work, slot)| {
                let events = slot.0.swap(0, std::sync::atomic::Ordering::Relaxed);
                let events = usize::try_from(events).unwrap_or(usize::MAX);
                work.max(1).saturating_mul(
                    (window as usize).saturating_add(Self::EVENT_WEIGHT.saturating_mul(events)),
                )
            })
            .collect();
        self.steps = 0;
        weights
    }

    /// Steps remaining before the current balance window ends for `threads`,
    /// or `None` when event-weighted balancing does not apply to `threads`.
    fn remaining_in_window(&self, threads: usize) -> Option<u64> {
        if !self.applies(threads) {
            return None;
        }
        let window = self.window();
        let cur = if self.threads == threads {
            self.steps
        } else {
            0
        };
        Some(window.saturating_sub(cur).max(1) as u64)
    }

    /// After a step of the parts: `threads` the threads that solved it when
    /// its events were counted (`counting`), else none, and `groups` the
    /// groups in use. At the end of a window, new groups when they pay;
    /// whether they changed.
    fn end_step(
        &mut self,
        step: u64,
        threads: Option<usize>,
        groups: &mut Vec<Vec<usize>>,
    ) -> bool {
        self.end_steps(step, 1, threads, groups)
    }

    /// Like `end_step`, advancing the balance window by `steps` consecutive
    /// steps (clamped so a chunk never straddles a window boundary).
    fn end_steps(
        &mut self,
        step: u64,
        steps: u32,
        threads: Option<usize>,
        groups: &mut Vec<Vec<usize>>,
    ) -> bool {
        self.counting = false;
        let Some(n) = threads else {
            if self.threads != 0 {
                self.reset();
            }
            return false;
        };
        if n != self.threads {
            self.reset();
            self.threads = n;
        }
        if groups.len() != n {
            *groups = self.groups(n);
        }
        if !self.used {
            self.used = true;
            self.loads = Self::loads_of(groups, &self.work)
                .into_iter()
                .map(|l| l as f64)
                .collect();
        }
        self.steps += steps;
        let window = self.window();
        if self.steps < window {
            return false;
        }
        self.windows += 1;
        let weights = self.window_weights(window);
        let largest = |groups: &[Vec<usize>]| {
            Self::loads_of(groups, &weights)
                .into_iter()
                .max()
                .unwrap_or(0)
        };
        let made = self.made(&weights, n);
        let (old, new) = (largest(groups), largest(&made));
        let pays =
            self.forced() || new.saturating_mul(10) < old.saturating_mul(10 - Self::GAIN_TENTHS);
        let changed = pays && made != *groups;
        if changed {
            if self.log {
                let per_step = |l: u64| l as f64 / f64::from(window);
                ThreadChoice::note(format_args!(
                    "part balance: step {} threads {n} largest group {:.1} -> {:.1} \
                     (work x (1 + {} x events per step)), groups made again",
                    step + 1,
                    per_step(old),
                    per_step(new),
                    Self::EVENT_WEIGHT,
                ));
            }
            *groups = made;
            self.by_events = true;
            self.regroups += 1;
            #[cfg(test)]
            self.history.push((step, groups.clone()));
        }
        self.loads = Self::loads_of(groups, &weights)
            .into_iter()
            .map(|l| l as f64 / f64::from(window))
            .collect();
        if changed {
            self.learned = Some(weights);
        }
        changed
    }

    /// The steps of a window.
    fn window(&self) -> u32 {
        #[cfg(test)]
        if let Some(w) = self.forced {
            return w;
        }
        Self::WINDOW
    }

    /// Whether a test makes the groups change at every window.
    fn forced(&self) -> bool {
        #[cfg(test)]
        return self.forced.is_some();
        #[cfg(not(test))]
        false
    }

    /// The groups of `threads` threads by `weights`; in a test that forces
    /// changes, by weights 1 to the number of parts turned around the parts
    /// once more at every window.
    fn made(&self, weights: &[usize], threads: usize) -> Vec<Vec<usize>> {
        #[cfg(test)]
        if self.forced.is_some() {
            let parts = weights.len();
            let k = self.windows as usize;
            let turned: Vec<usize> = (0..parts).map(|p| (p + k) % parts + 1).collect();
            return groups_of(&turned, threads);
        }
        groups_of(weights, threads)
    }

    /// What the run did, when it counted a step.
    fn report(&self) -> Option<PartBalanceReport> {
        self.used.then(|| PartBalanceReport {
            weights: if self.by_events { "events" } else { "work" },
            regroups: self.regroups,
            windows: self.windows,
            last_group_loads: self.loads.clone(),
        })
    }
}

/// How many threads of the pool solve the steps of a divided circuit. More
/// threads pay when the parts have much to do in a step (many switching
/// instants, large parts) and cost when they have little, and on cores of
/// different speeds the parts given to the slower ones hold a step up
/// (docs/performance.md); the model does not tell, so the run measures it.
/// Nothing is assumed of the processor: the search uses the time of the
/// steps, the work of the parts (`parts::work`) and the steps of the run.
///
/// The candidates are the ladder 1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96,
/// 128 below the pool, and the pool, without a count whose largest group of
/// parts (`groups_of`, by work) is no smaller than that of a smaller count:
/// more threads that leave the heaviest thread as busy gain nothing.
/// The first `WARMUP` steps are solved on the top of the ladder (as the pool
/// did before). The search then measures the anchors: the guess from the
/// work of the parts (`Simulator::plain_threads`), the top and one thread,
/// in that order (the first steps of a run make many threads look slow, so
/// the top is not first). From the best of them it walks: down while fewer
/// threads are within `GAIN` of the best so far, up while more are faster
/// than the present choice by `GAIN`. When the best other candidate is within
/// `DUEL` of the choice, both are measured again (a candidate counts with the
/// smaller of its two means). The choice is the fewest threads within `GAIN`
/// of the best.
///
/// A segment, the steps of one candidate in a row, lasts from `SEG_MIN`
/// steps until `SEG_TIME` of counted time, at most `SEG_MAX` steps (a run
/// of `steps` steps at most `steps / 40`, and not below 32); its first
/// `SETTLE` steps (threads waking up, data moving to other cores) and its
/// slowest eighth (the system paused the run) do not count. It ends early
/// when its fastest counted step is `GIVE_UP` times slower than the best so
/// far, or its mean after 16 counted steps `GIVE_UP_MEAN` times, so that a
/// candidate that does not pay costs few steps. After `HOLD` steps the
/// search starts again at the choice, the top and one thread; with
/// `ThreadSearch::Once` it does not, and the first choice holds.
///
/// The results do not depend on the choice. The decisions are kept for the
/// summary (`ThreadChoice::report`, `timing.thread_choice`), and with the
/// variable OPENKEITO_THREAD_LOG (set to anything but "" or "0") the
/// segments and decisions go to the standard error stream, whose failure is
/// ignored.
#[derive(Default)]
pub(super) struct ThreadChoice {
    /// Threads that solve the present step (1: no thread of the pool).
    pub threads: usize,
    /// The numbers of threads that can be chosen, from the fewest, and the
    /// place of the first guess in it.
    ladder: Vec<usize>,
    guess: usize,
    schedule: Schedule,
    /// The place of the choice (while searching, of the best found so far
    /// that the walk goes from) and of the candidate being measured.
    cur: usize,
    at: usize,
    /// Steps left before the next search.
    hold: u32,
    /// Only one search (`ThreadSearch::Once`): its choice holds to the end
    /// of the run.
    pub once: bool,
    /// The steps of the segment so far, the time and steps they counted, their
    /// per-step times and the fastest of them.
    step: u32,
    counted_s: f64,
    counted_steps: usize,
    times: Vec<f64>,
    fastest: f64,
    /// The mean time per step of each candidate in this search, the second
    /// measurement of those measured again, and those stopped early.
    means: Vec<Option<f64>>,
    again: Vec<Option<f64>>,
    stopped: Vec<bool>,
    /// The candidate that the choice is measured against again.
    rival: usize,
    /// Anchors still to measure (the next last).
    anchors: Vec<usize>,
    phase: Phase,
    pool: usize,
    log: bool,
    /// Steps seen, steps spent measuring, searches made, the threads of the
    /// last one and its decisions.
    seen: u64,
    measured_steps: u64,
    searches: u64,
    chosen: usize,
    decisions: Vec<ThreadDecision>,
    truncated: bool,
}

/// What a search is measuring.
#[derive(Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    /// The anchors.
    #[default]
    Anchors,
    /// The walk from the best anchor.
    Walk,
    /// The choice again, then the rival again.
    ChoiceAgain,
    RivalAgain,
    /// All measured: decide.
    Done,
}

/// The lengths of the phases of the search, in steps.
#[derive(Clone, Copy)]
struct Schedule {
    warmup: u32,
    settle: u32,
    hold: u32,
    seg_min: u32,
    seg_max: u32,
    seg_time: f64,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule::of_run(u64::MAX)
    }
}

impl Schedule {
    /// The lengths for a run of `steps` steps: a short run gets shorter
    /// segments.
    fn of_run(steps: u64) -> Schedule {
        let seg_max = (steps / 40).clamp(32, ThreadChoice::SEG_MAX as u64) as u32;
        Schedule {
            warmup: ThreadChoice::WARMUP,
            settle: ThreadChoice::SETTLE,
            hold: ThreadChoice::HOLD,
            seg_min: ThreadChoice::SEG_MIN.min(seg_max),
            seg_max,
            seg_time: ThreadChoice::SEG_TIME,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Schedule that the next `ThreadChoice::for_pool` of this thread takes
    /// instead of the one of the run: segments of a few steps, so that the
    /// threads change every few steps.
    static FORCED_SCHEDULE: std::cell::Cell<Option<Schedule>> =
        const { std::cell::Cell::new(None) };
}

impl ThreadChoice {
    const WARMUP: u32 = 64;
    const SEG_MIN: u32 = 64;
    const SEG_MAX: u32 = 512;
    const SEG_TIME: f64 = 2e-3;
    const SETTLE: u32 = 8;
    const GIVE_UP: f64 = 1.25;
    const GIVE_UP_MEAN: f64 = 1.5;
    /// Counted steps after which the mean of a segment is compared.
    const MEAN_STEPS: usize = 16;
    /// Counted steps after which the fastest of a segment is compared.
    const MIN_STEPS: usize = 8;
    const GAIN: f64 = 0.05;
    const DUEL: f64 = 0.10;
    const HOLD: u32 = 16384;
    /// The decisions kept for the report.
    const DECISIONS: usize = 8;
    const LADDER: [usize; 13] = [1, 2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128];

    /// The choice for a pool of `threads` threads over parts of `work`,
    /// starting at `guess` threads, for a run of `steps` steps.
    pub fn for_pool(threads: usize, guess: usize, work: &[usize], steps: u64) -> ThreadChoice {
        let schedule = Schedule::of_run(steps);
        #[cfg(test)]
        let schedule = FORCED_SCHEDULE
            .with(std::cell::Cell::get)
            .unwrap_or(schedule);
        let log = Self::log_asked();
        let mut choice = ThreadChoice::new(Self::ladder_of(threads, work), guess, schedule, log);
        // The pool is what `step_each` compares, the top of the ladder may
        // be below it.
        choice.pool = threads;
        choice
    }

    /// The candidates for a pool of `threads` threads over parts of `work`.
    fn ladder_of(threads: usize, work: &[usize]) -> Vec<usize> {
        Self::ladder_by(threads, work, |n| groups_of(work, n))
    }

    /// The candidates for a pool of `threads` threads whose groups of `n`
    /// threads are `groups(n)`, the load of a group the sum of `cost` over
    /// its parts.
    fn ladder_by(
        threads: usize,
        cost: &[usize],
        groups: impl Fn(usize) -> Vec<Vec<usize>>,
    ) -> Vec<usize> {
        let max_load = |n: usize| -> u64 {
            groups(n)
                .iter()
                .map(|g| g.iter().map(|&p| cost[p] as u64).sum::<u64>())
                .max()
                .unwrap_or(0)
        };
        let mut ladder = Vec::new();
        let mut last = u64::MAX;
        for n in Self::LADDER
            .into_iter()
            .filter(|&n| n < threads)
            .chain([threads.max(1)])
        {
            let load = max_load(n);
            if load < last {
                ladder.push(n);
                last = load;
            }
        }
        ladder
    }

    /// The choice among `ladder` (not empty, increasing), starting at the
    /// largest number at most `guess`.
    fn new(ladder: Vec<usize>, guess: usize, schedule: Schedule, log: bool) -> ThreadChoice {
        let top = ladder[ladder.len() - 1];
        let start = ladder
            .iter()
            .rposition(|&n| n <= guess.clamp(1, top))
            .unwrap_or(0);
        if log {
            Self::note(format_args!(
                "thread choice: candidates {ladder:?}, start {}, segments of at most {} steps",
                ladder[start], schedule.seg_max
            ));
        }
        ThreadChoice {
            anchors: Self::anchors_of(start, ladder.len()),
            threads: top,
            chosen: top,
            means: vec![None; ladder.len()],
            again: vec![None; ladder.len()],
            stopped: vec![false; ladder.len()],
            guess: start,
            cur: start,
            at: start,
            hold: schedule.warmup,
            pool: top,
            fastest: f64::INFINITY,
            ladder,
            schedule,
            log,
            ..ThreadChoice::default()
        }
    }

    /// Whether the variable OPENKEITO_THREAD_LOG asks for the lines of
    /// `note`.
    fn log_asked() -> bool {
        std::env::var_os("OPENKEITO_THREAD_LOG").is_some_and(|v| !v.is_empty() && v != "0")
    }

    /// A line for the developer on the standard error stream. A stream that
    /// cannot be written (closed, a pipe nobody reads) is no reason to stop
    /// the run, which `eprintln!` would.
    fn note(line: std::fmt::Arguments) {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
    }

    /// The anchors after `start` (measured first): the top of the ladder
    /// and one thread, in the order of `pop` (the top first).
    fn anchors_of(start: usize, len: usize) -> Vec<usize> {
        let mut a = Vec::new();
        for k in [0, len - 1] {
            if k != start && !a.contains(&k) {
                a.push(k);
            }
        }
        a
    }

    /// The threads of the pool the choice was made for.
    pub fn pool(&self) -> usize {
        self.pool
    }

    /// Takes `ladder` (not empty, increasing) as the candidates from the
    /// next search on, the weights of the parts having changed
    /// (`PartBalance`). Only while the choice holds, between two searches:
    /// the next search starts from the most threads of `ladder` up to the
    /// choice, and the first guess is kept the same way.
    pub fn reladder(&mut self, ladder: Vec<usize>) {
        if self.settled()
            || ladder == self.ladder
            || self.step != 0
            || self.means.iter().any(Option::is_some)
        {
            return;
        }
        let place = |threads: usize| ladder.iter().rposition(|&n| n <= threads).unwrap_or(0);
        self.cur = place(self.ladder[self.cur]);
        self.guess = place(self.ladder[self.guess]);
        self.at = self.cur;
        self.anchors = Self::anchors_of(self.cur, ladder.len());
        self.means = vec![None; ladder.len()];
        self.again = vec![None; ladder.len()];
        self.stopped = vec![false; ladder.len()];
        if self.log {
            Self::note(format_args!(
                "thread choice: candidates {ladder:?} by the weights of the parts, from {} at the next search",
                ladder[self.cur]
            ));
        }
        self.ladder = ladder;
    }

    /// The threads of the candidate currently being measured (when `hold == 0`).
    pub fn candidate_threads(&self) -> usize {
        self.ladder[self.at]
    }

    /// Whether the choice holds to the end of the run.
    fn settled(&self) -> bool {
        self.once && self.searches > 0
    }

    /// Steps left in the current warmup or hold period (0 when searching,
    /// `u64::MAX` when no search follows).
    pub fn holding_steps(&self) -> u64 {
        if self.settled() {
            u64::MAX
        } else {
            self.hold as u64
        }
    }

    /// Advances the warmup or hold counter by `n` steps solved in one chunk.
    pub fn advance_hold(&mut self, n: u64) {
        self.hold = self.hold.saturating_sub(n as u32);
        self.seen += n;
    }

    /// Maximum chunk length for a search segment when `hold == 0`: full
    /// `chunk_max` in normal runs (`seg_max >= 2 * chunk_max`), clamped to the
    /// remaining segment steps only for tiny test schedules (`FORCED_SCHEDULE`).
    pub fn search_chunk_cap(&self, chunk_max: u64) -> u64 {
        if (self.schedule.seg_max as u64) < 2 * chunk_max {
            self.schedule.seg_max.saturating_sub(self.step).max(1) as u64
        } else {
            chunk_max
        }
    }

    /// Prepares a chunk measurement step during an active search (`hold == 0`)
    /// and returns whether the chunk counts toward the segment statistics.
    pub fn begin_chunk_search(&mut self) -> bool {
        debug_assert_eq!(self.hold, 0);
        self.threads = self.ladder[self.at];
        self.step >= self.schedule.settle
    }

    /// Decides how many threads solve the next step: `None` while the
    /// choice holds, else whether the time of the step counts.
    pub fn begin(&mut self) -> Option<bool> {
        self.seen += 1;
        if self.settled() {
            return None;
        }
        if self.hold > 0 {
            self.hold -= 1;
            return None;
        }
        self.threads = self.ladder[self.at];
        Some(self.step >= self.schedule.settle)
    }

    /// The time per step of candidate `k` in this search: the smaller of
    /// its measurements.
    fn value(&self, k: usize) -> Option<f64> {
        match (self.means[k], self.again[k]) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn best(&self) -> f64 {
        (0..self.ladder.len())
            .filter_map(|k| self.value(k))
            .fold(f64::INFINITY, f64::min)
    }

    /// The fewest threads within `GAIN` of the best.
    fn fewest_near_best(&self) -> usize {
        let best = self.best();
        (0..self.ladder.len())
            .find(|&k| {
                self.value(k)
                    .is_some_and(|v| v <= (1.0 + Self::GAIN) * best)
            })
            .unwrap_or(self.cur)
    }

    /// The next candidate of the walk, from the one just measured.
    fn walk(&mut self) -> Option<usize> {
        let (at, cur) = (self.at, self.cur);
        let best = self.best();
        let m = |s: &Self, k: usize| s.means[k].expect("measured");
        let open = |s: &Self, k: usize| k < s.ladder.len() && s.means[k].is_none();
        if at == cur {
            if cur > 0 && open(self, cur - 1) {
                Some(cur - 1)
            } else if open(self, cur + 1) {
                Some(cur + 1)
            } else {
                None
            }
        } else if at < cur {
            if m(self, at) <= (1.0 + Self::GAIN) * best {
                self.cur = at;
                (at > 0 && open(self, at - 1)).then(|| at - 1)
            } else if open(self, cur + 1) {
                Some(cur + 1)
            } else {
                None
            }
        } else if m(self, at) < (1.0 - Self::GAIN) * m(self, cur) {
            self.cur = at;
            open(self, at + 1).then_some(at + 1)
        } else {
            None
        }
    }

    /// Takes the time `seconds` of a step that `begin` measures.
    pub fn end(&mut self, counted: bool, seconds: f64) {
        self.record_measured(counted, 1, seconds);
    }

    /// Takes the total time `seconds` of a chunk of `steps` steps during an
    /// active search (`begin_chunk_search`).
    pub fn end_chunk(&mut self, counted: bool, steps: u64, seconds: f64) {
        self.seen += steps;
        self.record_measured(counted, steps, seconds);
    }

    fn record_measured(&mut self, counted: bool, steps: u64, seconds: f64) {
        if counted {
            let per_step = seconds / steps as f64;
            self.times.push(per_step);
            self.counted_s += seconds;
            self.counted_steps += steps as usize;
            self.fastest = self.fastest.min(per_step);
        }
        self.step = self.step.saturating_add(steps as u32);
        self.measured_steps += steps;
        let best = self.best();
        let n = self.counted_steps;
        let hopeless = self.phase < Phase::ChoiceAgain
            && best.is_finite()
            && !self.times.is_empty()
            && ((n >= Self::MIN_STEPS && self.fastest > Self::GIVE_UP * best)
                || (n >= Self::MEAN_STEPS
                    && self.counted_s / n as f64 > Self::GIVE_UP_MEAN * best));
        let s = self.schedule;
        let full = !self.times.is_empty()
            && (self.step >= s.seg_max || (self.step >= s.seg_min && self.counted_s >= s.seg_time));
        if !full && !hopeless {
            return;
        }
        let v = &mut self.times;
        v.sort_by(f64::total_cmp);
        let kept = &v[..v.len() - v.len() / 8];
        let mean = kept.iter().sum::<f64>() / kept.len() as f64;
        if self.log {
            Self::note(format_args!(
                "thread choice: step {} threads {} mean {:.3} us median {:.3} us fastest {:.3} us over {} steps{}",
                self.seen,
                self.ladder[self.at],
                mean * 1e6,
                v[v.len() / 2] * 1e6,
                v[0] * 1e6,
                self.counted_steps,
                if hopeless { " (stopped)" } else { "" }
            ));
        }
        v.clear();
        self.step = 0;
        self.counted_s = 0.0;
        self.counted_steps = 0;
        self.fastest = f64::INFINITY;
        let at = self.at;
        if self.phase >= Phase::ChoiceAgain {
            self.again[at] = Some(mean);
        } else {
            self.means[at] = Some(mean);
            self.stopped[at] = hopeless;
        }
        let mut next = None;
        match self.phase {
            Phase::Anchors => {
                next = self.anchors.pop();
                if next.is_none() {
                    // The walk from the best anchor.
                    self.cur = self.fewest_near_best();
                    self.phase = Phase::Walk;
                    let (cur, len) = (self.cur, self.ladder.len());
                    next = if cur > 0 && self.means[cur - 1].is_none() {
                        Some(cur - 1)
                    } else if cur + 1 < len && self.means[cur + 1].is_none() {
                        Some(cur + 1)
                    } else {
                        None
                    };
                }
            }
            Phase::Walk => next = self.walk(),
            Phase::ChoiceAgain => {
                self.phase = Phase::RivalAgain;
                next = Some(self.rival);
            }
            Phase::RivalAgain => self.phase = Phase::Done,
            Phase::Done => {}
        }
        if next.is_none() && self.phase == Phase::Walk {
            // A rival close to the choice: both again.
            let choice = self.fewest_near_best();
            let rival = (0..self.ladder.len())
                .filter(|&k| k != choice)
                .filter_map(|k| self.value(k).map(|v| (k, v)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let vc = self.value(choice).expect("measured");
            if let Some((r, _)) = rival.filter(|&(_, vr)| vr <= (1.0 + Self::DUEL) * vc) {
                self.rival = r;
                self.cur = choice;
                self.phase = Phase::ChoiceAgain;
                next = Some(choice);
            } else {
                self.phase = Phase::Done;
            }
        }
        if let Some(n) = next {
            self.at = n;
            return;
        }
        self.decide();
    }

    /// Ends a search: the choice, its record, and the next search after
    /// `HOLD` steps from the choice.
    fn decide(&mut self) {
        self.cur = self.fewest_near_best();
        self.threads = self.ladder[self.cur];
        self.chosen = self.threads;
        self.searches += 1;
        let per_thread: BTreeMap<usize, f64> = (0..self.ladder.len())
            .filter_map(|k| {
                self.value(k)
                    .map(|v| (self.ladder[k], (v * 1e8).round() / 100.0))
            })
            .collect();
        if self.log {
            Self::note(format_args!(
                "thread choice: step {} -> {} threads, us per step {per_thread:?}, {} steps measured",
                self.seen, self.threads, self.measured_steps
            ));
        }
        if self.decisions.len() < Self::DECISIONS {
            self.decisions.push(ThreadDecision {
                step: self.seen,
                threads: self.threads,
                us_per_step: per_thread,
                stopped: (0..self.ladder.len())
                    .filter(|&k| self.stopped[k])
                    .map(|k| self.ladder[k])
                    .collect(),
            });
        } else {
            self.truncated = true;
        }
        self.hold = self.schedule.hold;
        self.phase = Phase::Anchors;
        self.at = self.cur;
        self.anchors = Self::anchors_of(self.cur, self.ladder.len());
        self.means.iter_mut().for_each(|m| *m = None);
        self.again.iter_mut().for_each(|m| *m = None);
        self.stopped.iter_mut().for_each(|m| *m = false);
    }

    /// What the run chose, when it searched (a run that ended before the end
    /// of its first search has no decision to report).
    pub fn report(&self) -> Option<ThreadChoiceReport> {
        (self.searches > 0).then(|| ThreadChoiceReport {
            candidates: self.ladder.clone(),
            guess: self.ladder[self.guess],
            threads: self.chosen,
            searches: self.searches,
            measured_steps: self.measured_steps,
            decisions: self.decisions.clone(),
            decisions_truncated: self.truncated,
        })
    }
}

/// Groups of the parts for `threads` threads, balanced by `work`: the parts
/// from the largest, each to the group with the least work so far (the
/// first of equal ones); the parts of a group in their order.
pub(super) fn groups_of(work: &[usize], threads: usize) -> Vec<Vec<usize>> {
    let threads = threads.clamp(1, work.len().max(1));
    let mut by_work: Vec<usize> = (0..work.len()).collect();
    by_work.sort_by(|&a, &b| work[b].cmp(&work[a]).then(a.cmp(&b)));
    let mut groups = vec![Vec::new(); threads];
    let mut load = vec![0usize; threads];
    for p in by_work {
        let g = (0..threads).min_by_key(|&g| (load[g], g)).expect("a group");
        groups[g].push(p);
        load[g] += work[p];
    }
    for g in &mut groups {
        g.sort_unstable();
    }
    groups
}

/// What the parts of a step counted, added to the run when the step is
/// done.
#[derive(Default)]
#[repr(align(128))]
struct Tally {
    counts: Counts,
    factorize_s: f64,
    split: bool,
    /// Stages and trial solutions of the part being solved, and the most of
    /// any part of the step: the solutions of the step (`RunStats::solves`
    /// counts the stages of the circuit).
    part_solves: u64,
    solves: u64,
    /// A part reached the limit of instants within the step (W270).
    limit: bool,
}

impl Tally {
    /// The part being solved is done.
    fn part_done(&mut self) {
        self.solves = self.solves.max(self.part_solves);
        self.part_solves = 0;
    }

    /// Adds what a part counted.
    fn add(&mut self, part: &Tally) {
        self.counts.merge(&part.counts);
        self.factorize_s += part.factorize_s;
        self.split |= part.split;
        self.limit |= part.limit;
        self.solves = self.solves.max(part.solves);
    }
}

/// What every part reads during a step and no part writes.
struct Shared<'a> {
    layout: &'a Layout,
    controls: &'a Controls,
    overrides: &'a [(usize, f64)],
    /// The control signals previewed at `preview_time` for every part (the
    /// end of the step), NaN when none.
    preview: &'a [f64],
    preview_time: f64,
    boundary_regular: &'a [Vec<Entry>],
    alpha_regular: f64,
    /// `PartRun::together`.
    together: bool,
    magnitudes: &'a [Magnitudes],
    outputs: &'a Outputs,
    /// The currents of the links at their ports for the regular stages of
    /// the step, for the parts in which nothing happens.
    ahead: &'a [Vec<f64>; 2],
    /// The largest values of the run up to the start of the step (fallback
    /// only when `peaks_by_part` is false).
    peaks: (f64, f64),
    zones: &'a [[u32; 2]],
    line_zones: &'a [Option<[u32; 2]>],
    zone_part: &'a [u32],
    zone_place: &'a [u32],
    end_ports: &'a [[Vec<usize>; 2]],
    labels: &'a [String],
    stages: &'a Stages,
    method: Method,
    h: f64,
    interpolated: bool,
    plain: bool,
    has_diodes: bool,
    peaks_by_part: bool,
    detail_timing: bool,
    /// Bitmasks over `0..count` in `step_chunk` indicating which steps sample
    /// trapezoidal alternation derivatives and unknown scales (0 under 2S-DIRK).
    alt_sample_mask: u64,
    alt_scale_mask: u64,
}

impl Shared<'_> {
    /// The place of zone `z` in what part `p` notes (`PartState::acted`):
    /// its place among the zones of the part, or the last one for a zone
    /// outside it.
    #[inline]
    fn zone_in(&self, p: usize, z: u32, places: usize) -> usize {
        let part = self.zone_part[z as usize];
        if part == p as u32 || part == ALL_PARTS {
            self.zone_place[z as usize] as usize
        } else {
            places - 1
        }
    }
}

/// The ends of links in a part for one call of `for_each_part` (the n-th
/// of `PartState::ends` is end `end` of link `l`). Each reads the other end
/// as it was at the start of the step.
enum Ends<'a, 'v> {
    /// Views of the ends of the part (`EndView`), for parts solved side by
    /// side or in another order: the other end is read in its copy.
    Views(&'a mut [Option<EndView<'v>>]),
    /// The elements of all links, for parts solved one after the other in
    /// the order of the model: an end at a time (`LinkEnds::rhs_end` and
    /// the like), reading the other end's own history.
    Links(&'a mut [Box<dyn Element>]),
}

impl Ends<'_, '_> {
    #[inline]
    fn rhs(&mut self, n: usize, l: usize, end: usize, stage: &Stage, b: &mut [f64]) {
        match self {
            Ends::Views(v) => v[n].as_ref().expect("a view").rhs(stage, b),
            Ends::Links(e) => e[l].link_ends().expect("a link").rhs_end(end, stage, b),
        }
    }

    #[inline]
    fn advance(&mut self, n: usize, l: usize, end: usize, stage: &Stage, x: &[f64]) {
        match self {
            Ends::Views(v) => v[n].as_mut().expect("a view").advance(stage, x),
            Ends::Links(e) => e[l].link_ends().expect("a link").advance_end(end, stage, x),
        }
    }

    fn begin_part(&mut self, n: usize, l: usize, end: usize, ta: f64, te: f64, grid: bool) {
        match self {
            Ends::Views(v) => v[n].as_mut().expect("a view").begin_part(ta, te, grid),
            Ends::Links(e) => e[l]
                .link_ends()
                .expect("a link")
                .begin_part_end(end, ta, te, grid),
        }
    }

    /// False when the part has no view of the end (`Each::grid_links`).
    fn after_action(&mut self, n: usize, l: usize, end: usize) -> bool {
        match self {
            Ends::Views(v) => match v[n].as_mut() {
                Some(view) => {
                    view.after_action();
                    true
                }
                None => false,
            },
            Ends::Links(e) => {
                e[l].link_ends().expect("a link").after_action_end(end);
                true
            }
        }
    }

    fn save(&mut self, n: usize, l: usize, end: usize, restore: bool) {
        match self {
            Ends::Views(v) => {
                let view = v[n].as_mut().expect("a view");
                if restore {
                    view.restore();
                } else {
                    view.save();
                }
            }
            Ends::Links(e) => {
                let ends = e[l].link_ends().expect("a link");
                if restore {
                    ends.restore_end(end);
                } else {
                    ends.save_end(end);
                }
            }
        }
    }

    /// The part has solved its step: its ends give it to the other ends.
    fn publish(&mut self) {
        if let Ends::Views(v) = self {
            v.iter_mut().flatten().for_each(EndView::publish);
        }
    }

    /// Stamps link `l` (the n-th end of the part) into `m`.
    fn stamp(&self, n: usize, l: usize, alpha: f64, m: &mut dyn crate::linalg::Stamp) {
        match self {
            Ends::Views(v) => v[n].as_ref().expect("a view").stamp(m),
            Ends::Links(e) => e[l].stamp(alpha, m),
        }
    }
}

/// A part with what it reads and writes during a step. Nothing in it
/// belongs to another part.
struct PartCtx<'a> {
    p: usize,
    part: &'a Part,
    /// The elements of the part; element `i` of the circuit is
    /// `elements[i - part.elements.start]`.
    elements: &'a mut [Box<dyn Element>],
    lu: &'a mut PartLu,
    version: &'a mut Version,
    /// Its unknowns in the solution of the step, in the solution of the
    /// first of two regular stages, and in the right-hand side.
    x: &'a mut [f64],
    x_first: &'a mut [f64],
    b: &'a mut [f64],
    staged: &'a mut [f64],
    s: &'a mut PartState,
    /// What the part counts: the tally of the call (parts in the order of
    /// the model) or its own.
    tally: &'a mut Tally,
}

/// Why the steps with switching actions are solved over the whole circuit.
pub(super) fn reason_for_whole(sim: &Simulator) -> Option<&'static str> {
    if sim.layout.is_whole() {
        return Some("one part");
    }
    let interpolated = sim.switching == openkeito_model::Switching::Interpolated;
    if sim.controls.accepts_within_step(interpolated) {
        return Some("a latch");
    }
    for link in &sim.layout.links {
        let e = &sim.elements[link.element];
        let Some(ends) = e.link_ends_ref() else {
            return Some("a link without separate ends");
        };
        if !ends.apart() {
            return Some("a travel time of one step");
        }
        let Some(nodes) = e.decoupled_ends() else {
            return Some("a link without separate ends");
        };
        for ports in &nodes {
            if ports.is_empty() {
                return Some("a line end without nodes");
            }
            let mut parts = ports
                .iter()
                .map(|&k| sim.layout.part_of_unknown(link.ports[k]));
            let first = parts.next();
            if parts.any(|p| Some(p) != first) {
                return Some("a line end in two parts");
            }
        }
    }
    None
}

/// `Each::zone_part` of a zone that every part numbers as the circuit does.
const ALL_PARTS: u32 = u32::MAX;

/// The part of every zone and its place among the zones of the part, and
/// the number of zones of every part: from the zones of the elements of the
/// parts and of the ends of links. A zone lies in one part (the parts are
/// cut at lines, which bound the zones); if one were found in two, every
/// part numbers the zones as the circuit does.
fn zones_of_parts(
    zones: &[[u32; 2]],
    zone_count: usize,
    parts: &[Part],
    ends: &[Vec<(usize, usize)>],
    links: &[super::parts::Link],
) -> (Vec<u32>, Vec<u32>, Vec<usize>) {
    let mut zone_part = vec![u32::MAX - 1; zone_count];
    let mut zone_place = vec![0; zone_count];
    let mut counts = vec![0; parts.len()];
    let mut shared = false;
    for (p, part) in parts.iter().enumerate() {
        let of_ends = ends[p].iter().map(|&(l, end)| zones[links[l].element][end]);
        let of_elements = part.elements.clone().flat_map(|e| zones[e]);
        for z in of_elements.chain(of_ends) {
            let z = z as usize;
            if zone_part[z] == u32::MAX - 1 {
                zone_part[z] = p as u32;
                zone_place[z] = counts[p] as u32;
                counts[p] += 1;
            } else if zone_part[z] != p as u32 {
                shared = true;
            }
        }
    }
    if shared {
        let all = (0..zone_count as u32).collect();
        return (
            vec![ALL_PARTS; zone_count],
            all,
            vec![zone_count; parts.len()],
        );
    }
    (zone_part, zone_place, counts)
}

/// The order in which `parts` parts are solved: 0 the order of the model, 1
/// the reverse, another number a shuffle drawn from it.
fn part_order(parts: usize, order: u64) -> Vec<usize> {
    let mut v: Vec<usize> = (0..parts).collect();
    match order {
        0 => {}
        1 => v.reverse(),
        seed => {
            // xorshift64*, enough to mix the parts of a test.
            let mut state = seed;
            for i in (1..parts).rev() {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                let r = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
                v.swap(i, (r % (i as u64 + 1)) as usize);
            }
        }
    }
    v
}

impl Simulator {
    /// Sets up the solution of switching steps part by part when the
    /// circuit allows it (`reason_for_whole`), after the elements were
    /// prepared. Links split their histories upfront when any part has
    /// diodes or signal readers that may act on every step; otherwise they
    /// keep a single history until a step is solved apart and re-merge once
    /// synchronized again.
    pub(super) fn prepare_each(&mut self, stats: &mut RunStats) {
        self.each = None;
        self.circuit_corners = CircuitCorners::of(
            &self.elements,
            &self.zones,
            self.acted.len(),
            self.method,
            self.switching == openkeito_model::Switching::Interpolated,
        );
        self.corners = self
            .circuit_corners
            .in_zones(self.zones.iter().flatten().copied());
        if std::env::var_os("OPENKEITO_WHOLE_SWITCHING").is_some() {
            self.whole_switching = true;
        }
        let reason = if self.whole_switching {
            Some("asked for")
        } else {
            reason_for_whole(self)
        };
        stats.switching_by_parts = reason.is_none();
        stats.switching_whole_reason = reason;
        if reason.is_some() {
            return;
        }
        let parts = self.layout.parts.len();
        let mut ends = vec![Vec::new(); parts];
        let mut end_ports = Vec::with_capacity(self.layout.links.len());
        let mut widest = 0;
        for (l, link) in self.layout.links.iter().enumerate() {
            let e = &mut self.elements[link.element];
            let nodes = e.decoupled_ends().expect("a link");
            for (end, ports) in nodes.iter().enumerate() {
                if let Some(&k) = ports.first() {
                    ends[self.layout.part_of_unknown(link.ports[k])].push((l, end));
                }
            }
            end_ports.push(nodes);
            widest = widest.max(link.ports.len());
        }
        let (zone_part, zone_place, zone_counts) = zones_of_parts(
            &self.zones,
            self.acted.len(),
            &self.layout.parts,
            &ends,
            &self.layout.links,
        );
        let mut state = Vec::with_capacity(parts);
        let mut part_alt_holders: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); parts];
        let mut part_alt_volt: Vec<Vec<usize>> = vec![Vec::new(); parts];
        let mut part_alt_curr: Vec<Vec<usize>> = vec![Vec::new(); parts];
        if self.method == Method::Trapezoidal {
            let mut offset = 0usize;
            for (e, element) in self.elements.iter().enumerate() {
                let count = element.derivative_count();
                if count > 0 {
                    if let Some(p) = self.layout.part_of(e) {
                        let local_e = e - self.layout.parts[p].elements.start;
                        part_alt_holders[p].push((local_e, offset, count));
                    }
                    offset += count;
                }
            }
            for &u in &self.voltage_unknowns {
                let p = self.layout.part_of_unknown(u);
                part_alt_volt[p].push(u - self.layout.parts[p].unknowns.start);
            }
            for &u in &self.current_unknowns {
                let p = self.layout.part_of_unknown(u);
                part_alt_curr[p].push(u - self.layout.parts[p].unknowns.start);
            }
        }
        let mut part_read_signals = Vec::with_capacity(parts);
        let mut part_preview_signals = Vec::with_capacity(parts);
        let mut all_signals_known = self
            .signal_readers
            .iter()
            .all(|&e| self.layout.part_of(e).is_some());
        for (p, ends) in ends.into_iter().enumerate() {
            let part = &self.layout.parts[p];
            let range = part.elements.clone();
            let inside = |e: &usize| range.contains(e);
            let steppers: Vec<usize> = self.steppers.iter().copied().filter(inside).collect();
            let action_times = scheduled_times(&self.elements[range.clone()], self.h);
            let crossings = Crossings::of_some(&self.elements, range.clone());
            let two_state = self.two_state.iter().filter(|e| inside(e)).count();
            let stage_history = !ends.is_empty()
                || self.elements[range.clone()]
                    .iter()
                    .any(|e| e.decoupled_ends().is_some());
            let diodes: Vec<usize> = self.diodes.iter().copied().filter(inside).collect();
            let across = self.diodes.iter().zip(&self.snubbers);
            let snubbers: Vec<super::snubbers::Snubber> = across
                .filter(|(d, _)| inside(d))
                .map(|(_, s)| s.clone())
                .collect();
            let of_elements = range.clone().flat_map(|e| self.zones[e]);
            let links = &self.layout.links;
            let of_ends = ends
                .iter()
                .map(|&(l, end)| self.zones[links[l].element][end]);
            let corners = self.circuit_corners.in_zones(of_elements.chain(of_ends));
            // The ports of its link ends get places of their own, end after
            // end; the ports of the part read them there.
            let mut end_slots = Vec::with_capacity(ends.len());
            let mut place_of = std::collections::HashMap::new();
            let mut slots = 0;
            for &(l, end) in &ends {
                end_slots.push(slots);
                for &k in &end_ports[l][end] {
                    place_of.insert(self.layout.links[l].buffer.start + k, slots);
                    slots += 1;
                }
            }
            let ports = part
                .ports
                .iter()
                .map(|&(unknown, port)| (unknown, place_of[&port]))
                .collect();
            let signal_readers: Vec<usize> =
                self.signal_readers.iter().copied().filter(inside).collect();
            let mut read_sigs = Vec::new();
            for &i in &signal_readers {
                if !self.elements[i].signal_indices(&mut read_sigs) {
                    all_signals_known = false;
                }
            }
            part_read_signals.push(read_sigs);
            let mut preview_sigs = Vec::new();
            let mut preview_known = true;
            for &i in &signal_readers {
                if !self.elements[i].preview_signals(&mut preview_sigs) {
                    preview_known = false;
                    break;
                }
            }
            let preview_plan = if !signal_readers.is_empty() && !self.controls.is_empty() {
                if preview_known {
                    self.controls.part_preview(&preview_sigs)
                } else {
                    None
                }
            } else {
                None
            };
            part_preview_signals.push(preview_known.then_some(preview_sigs));
            state.push(PartState {
                instant_limit: instant_limit_of(
                    two_state + crossings.len() + acting_on_time(&self.elements[range.clone()]),
                ),
                ends,
                steppers,
                instant_states: Vec::with_capacity(diodes.len()),
                diodes,
                snubbers,
                reversals: self.reversals.iter().copied().filter(inside).collect(),
                reversals_due: true,
                timed: self.timed.iter().copied().filter(inside).collect(),
                signal_readers,
                crossings,
                action_times,
                next_action: 0,
                moved: self
                    .moved
                    .of_part(&self.elements[range.clone()], range.start),
                restamped: 0,
                taken: Taken::nothing(),
                stage_history,
                damp_until: f64::NEG_INFINITY,
                follows: Follow::nothing(),
                row_share: None,
                gap_until: f64::NEG_INFINITY,
                corners,
                instant_time: f64::NAN,
                alpha: f64::NAN,
                boundary_other: (f64::NAN, Vec::new()),
                peaks: (0.0, 0.0),
                end_peaks: (0.0, 0.0),
                short_step: false,
                run_peaks: (0.0, 0.0),
                rounding_watch: false,
                regular_condition: 1.0,
                damp_watch: Vec::new(),
                capped: Vec::new(),
                guard: Guard::new(
                    &self.elements,
                    range.clone(),
                    self.diodes.iter().any(|e| range.contains(e)),
                    self.h,
                ),
                look: Look::Nothing,
                overshot: false,
                acted: vec![false; zone_counts[p] + 1],
                instant: Default::default(),
                located: Vec::new(),
                x_start: Vec::new(),
                actions: Vec::new(),
                preview: vec![0.0; self.controls.values.len()],
                preview_time: f64::NAN,
                preview_plan,
                controls: None,
                meas_sources: Vec::new(),
                meas_buf: Vec::new(),
                control_error: None,
                rest_control_error: None,
                control_s: 0.0,
                rest_control_s: 0.0,
                signal_probe_slots: Vec::new(),
                gfl_signals: Vec::new(),
                chunk_staged: Vec::new(),
                chunk_signal_values: Vec::new(),
                chunk_gfl_last: Vec::new(),
                alt_holders: std::mem::take(&mut part_alt_holders[p]),
                alt_volt_unknowns: std::mem::take(&mut part_alt_volt[p]),
                alt_curr_unknowns: std::mem::take(&mut part_alt_curr[p]),
                chunk_alt_derivs: Vec::new(),
                chunk_alt_scales: Vec::new(),
                chunk_solves: [0; MAX_CHUNK],
                chunk_split_mask: 0,
                chunk_limit_mask: 0,
                chunk_active_mask: 0,
                chunk_err: None,
                chunk_marks: Vec::new(),
                vertices: Vec::new(),
                ports,
                port_b: vec![0.0; slots],
                end_slots,
                link_values: vec![0.0; widest],
                stats: PartStats::default(),
                steady_off: false,
                error: None,
                point: GridPoint::default(),
                deferred: Vec::new(),
                grid_mark: StatsMark::default(),
                rest_steady_off: false,
                rest_error: None,
                spare_states: Vec::new(),
                spare_currents: Vec::new(),
                spare_indices: Vec::new(),
                visited: Vec::new(),
                settle_changed: Vec::new(),
                boundary_scratch: Vec::new(),
            });
        }
        // At an instant over the whole circuit, the actions of the elements
        // that act on their own come first, then those of the elements that
        // read control signals, then the changes of the diodes; each in the
        // order of the model.
        let mut event_order = std::collections::HashMap::new();
        for k in 0..self.elements.len() {
            let e = self.made(k);
            let kind = if self.diodes.contains(&e) {
                2
            } else if self.signal_readers.contains(&e) {
                1
            } else {
                0
            };
            event_order.insert(self.elements[e].name().to_string(), (kind, k));
        }
        let order = match std::env::var("OPENKEITO_PART_ORDER") {
            Ok(v) if v == "reverse" => 1,
            Ok(v) => v.parse().unwrap_or(self.part_order),
            Err(_) => self.part_order,
        };
        let order = part_order(parts, order);
        let mut end_place = vec![[usize::MAX; 2]; self.layout.links.len()];
        let mut grid_links = vec![false; self.layout.links.len()];
        let mut place = 0;
        for s in &state {
            for &(l, end) in &s.ends {
                end_place[l][end] = place;
                place += 1;
                grid_links[l] |= !s.diodes.is_empty();
            }
        }
        let peaks_by_part = self
            .two_state
            .iter()
            .all(|&e| self.layout.part_of(e).is_some());
        let has_signal_readers = state.iter().any(|s| !s.signal_readers.is_empty());
        let all_signal_readers = state.iter().all(|s| !s.signal_readers.is_empty());
        let always_watching = state.iter().any(|s| s.crossings.always_watching());
        let grid_parts: Vec<usize> = state
            .iter()
            .enumerate()
            .filter_map(|(p, s)| s.can_grid_point().then_some(p))
            .collect();
        let scheduled_parts: Vec<usize> = state
            .iter()
            .enumerate()
            .filter_map(|(p, s)| {
                (!s.crossings.is_empty()
                    || !s.signal_readers.is_empty()
                    || !s.action_times.is_empty())
                .then_some(p)
            })
            .collect();
        let crossing_parts: Vec<usize> = state
            .iter()
            .enumerate()
            .filter_map(|(p, s)| (!s.crossings.is_empty()).then_some(p))
            .collect();
        #[cfg(test)]
        let allow_part_controls = !self.disable_part_controls;
        #[cfg(not(test))]
        let allow_part_controls = true;
        let controls_plan = if allow_part_controls && all_signals_known && !self.controls.is_empty()
        {
            let outputs = self.outputs.as_ref().expect("a divided circuit");
            let rows = self.probes.len();
            let mut meas_sources_global: Vec<Option<(usize, PartMeasSource)>> =
                vec![None; self.measurements.len()];
            for (p, owned) in outputs.of_parts.iter().enumerate() {
                let base = outputs.staged_of_parts[p].start;
                for o in owned {
                    let dest = outputs.destinations[base + o.staged];
                    if dest >= rows {
                        meas_sources_global[dest - rows] =
                            Some((p, PartMeasSource::Staged(o.staged)));
                    }
                }
            }
            for &(slot, k) in &self.measured_signals {
                let es = &self.element_signals[k];
                if let Some(p) = self.layout.part_of(es.element) {
                    let local_el = es.element - self.layout.parts[p].elements.start;
                    meas_sources_global[slot] =
                        Some((p, PartMeasSource::ElementSignal(local_el, es.index)));
                }
            }
            let measurement_owner: Vec<Option<usize>> = meas_sources_global
                .iter()
                .map(|src| src.map(|(p, _)| p))
                .collect();
            let interpolated = self.places_instants();
            let plan = self.controls.plan_partition(
                parts,
                interpolated,
                &measurement_owner,
                &part_read_signals,
                &part_preview_signals,
            );
            if let Some(plan) = &plan {
                for (p, s) in state.iter_mut().enumerate() {
                    let slots = plan.part_meas_slots(p);
                    s.meas_sources = slots
                        .iter()
                        .map(|&m| meas_sources_global[m].expect("part-owned measurement").1)
                        .collect();
                    s.meas_buf = vec![0.0; slots.len()];
                }
            }
            plan
        } else {
            None
        };
        debug_assert!(self.timed.iter().all(|&e| self.layout.part_of(e).is_some()));
        let chunk_outputs_ok = self
            .outputs
            .as_ref()
            .is_some_and(|o| o.of_circuit.is_empty() && o.of_links.iter().all(Vec::is_empty));
        let controls_chunk_ok = self.controls.is_empty() || controls_plan.is_some();
        let raw_chunk = self
            .layout
            .links
            .iter()
            .map(|l| {
                self.elements[l.element]
                    .link_ends_ref()
                    .expect("a link")
                    .max_chunk_steps()
            })
            .min()
            .unwrap_or(MAX_CHUNK as u64);
        let chunk_cap = self
            .max_chunk
            .map_or(MAX_CHUNK as u64, |n| n.max(1).min(MAX_CHUNK as u64));
        let chunk_max = if chunk_outputs_ok
            && controls_chunk_ok
            && peaks_by_part
            && raw_chunk >= 2
            && chunk_cap >= 2
        {
            raw_chunk.min(chunk_cap)
        } else {
            0
        };
        if chunk_max >= 2 {
            for link in &self.layout.links {
                self.elements[link.element]
                    .link_ends()
                    .expect("a link")
                    .extend_keep(chunk_max);
            }
        }
        // Circuits with elements that always watch for zero crossings or read
        // control signals can act on every step: keep separate per-end
        // histories upfront to avoid lazy allocation and repeated re-merge
        // churn (after `extend_keep`, so `init_apart` inherits the extended
        // ring length directly).
        if always_watching || has_signal_readers {
            for link in &self.layout.links {
                self.elements[link.element]
                    .link_ends()
                    .expect("a link")
                    .split();
            }
        }
        self.each = Some(Each {
            peaks_by_part,
            parts: state,
            end_ports,
            event_order,
            in_order: order.iter().enumerate().all(|(k, &p)| k == p),
            order,
            zone_part,
            zone_place,
            end_place,
            grid_links,
            acc: StepAcc::default(),
            tallies: (0..parts).map(|_| Tally::default()).collect(),
            choice: ThreadChoice::default(),
            groups: Vec::new(),
            part_group: Vec::new(),
            balance: PartBalance::new(
                self.layout.parts.iter().map(super::parts::work).collect(),
                ThreadChoice::log_asked(),
            ),
            always_watching,
            grid_parts,
            scheduled_parts,
            crossing_parts,
            special_until_max: f64::NEG_INFINITY,
            all_regular_alpha: false,
            has_signal_readers,
            all_signal_readers,
            grid_act_recent: 0,
            plain_peaks: if self.diodes.is_empty() {
                Vec::new()
            } else {
                vec![(0.0, 0.0); parts]
            },
            controls_plan,
            part_controls_active: false,
            chunk_max,
            links_locked: false,
            alt_sample_mask: 0,
            alt_scale_mask: 0,
            #[cfg(test)]
            chunk_steps_run: 0,
        });
    }

    /// Materializes per-part `PartControls` on the first `step_each` (after
    /// `t = 0+` in `start`) when all control blocks are part-independent and
    /// no external controller hook is active.
    pub(super) fn activate_part_controls(
        &mut self,
        controller_enabled: bool,
        stats: &mut RunStats,
    ) {
        stats.controls_by_parts = false;
        let has_controls = !self.controls.is_empty();
        let Some(each) = self.each.as_mut() else {
            return;
        };
        if controller_enabled {
            each.controls_plan = None;
            each.part_controls_active = false;
            each.chunk_max = 0;
            return;
        }
        let Some(plan) = each.controls_plan.take() else {
            if has_controls {
                each.chunk_max = 0;
            }
            return;
        };
        let parts_ctrl = self.controls.split_into_parts(&plan);
        for (s, pc) in each.parts.iter_mut().zip(parts_ctrl) {
            s.controls = Some(Box::new(pc));
            s.signal_probe_slots.clear();
            s.gfl_signals.clear();
            s.chunk_gfl_last.clear();
        }
        let mut all_chunk_signals_owned = true;
        for (col, probe) in self.probes.iter().enumerate() {
            if let super::Probe::Signal(sig) = *probe {
                if let Some(s) = each
                    .parts
                    .iter_mut()
                    .find(|s| s.controls.as_ref().is_some_and(|pc| pc.owns_signal(sig)))
                {
                    s.signal_probe_slots.push((col, sig));
                } else {
                    all_chunk_signals_owned = false;
                }
            }
        }
        for (slot, &(_, sig)) in self.grid_forming_limits.iter().enumerate() {
            if let Some(s) = each
                .parts
                .iter_mut()
                .find(|s| s.controls.as_ref().is_some_and(|pc| pc.owns_signal(sig)))
            {
                s.gfl_signals.push((slot, sig));
                s.chunk_gfl_last.push(f64::NAN);
            } else {
                all_chunk_signals_owned = false;
            }
        }
        if !all_chunk_signals_owned {
            each.chunk_max = 0;
        }
        each.part_controls_active = true;
        stats.controls_by_parts = true;
    }

    /// Synchronizes per-part `PartControls` outputs, loop iterations, detail
    /// timings and errors back into `self.controls` and `stats` after a step
    /// whose parts evaluated their controls on their own.
    fn sync_part_controls(&mut self, t1: f64, stats: &mut RunStats) -> Result<(), SimError> {
        let detail = self.detail_timing;
        let mut earliest_err: Option<PartControlError> = None;
        let mut extra_control_s = 0.0;
        let mut extra_loops = 0u64;
        for s in &mut self.each.as_mut().expect("each").parts {
            if let Some(err) = s.control_error.take() {
                if earliest_err.as_ref().is_none_or(|prev| err.precedes(prev)) {
                    earliest_err = Some(err);
                }
            }
            if detail {
                extra_control_s += std::mem::take(&mut s.control_s);
            }
            if let Some(pc) = s.controls.as_mut() {
                if !pc.is_empty() {
                    pc.sync_outputs_to(&mut self.controls.values);
                    extra_loops += pc.take_loop_iterations();
                }
            }
        }
        self.controls.loop_iterations += extra_loops;
        stats.control_loop_iterations = self.controls.loop_iterations;
        if detail {
            stats.timing.control_s += extra_control_s;
        }
        if let Some(err) = earliest_err {
            return Err(Self::map_control_error(
                t1,
                self.controls.resolve_part_error(err),
            ));
        }
        Ok(())
    }

    /// Evaluates every part's `PartControls` after a quiet `plain_step`,
    /// reading each part's staged outputs and advanced element signals, and
    /// synchronizes outputs back into `self.controls.values`.
    fn evaluate_part_controls_plain(
        &mut self,
        t1: f64,
        w: &Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let started = self.detail_timing.then(Stopwatch::start);
        let outputs = self.outputs.as_ref().expect("a divided circuit");
        let layout = &self.layout;
        let elements = &self.elements;
        let each = self.each.as_mut().expect("each");
        let mut earliest_err: Option<PartControlError> = None;
        let mut extra_loops = 0u64;
        for (p, s) in each.parts.iter_mut().enumerate() {
            let Some(pc) = s.controls.as_mut() else {
                continue;
            };
            if pc.is_empty() {
                continue;
            }
            let staged = &w.staged[outputs.staged_of_parts[p].clone()];
            let part_els = &elements[layout.parts[p].elements.clone()];
            for (dst, src) in s.meas_buf.iter_mut().zip(&s.meas_sources) {
                *dst = match *src {
                    PartMeasSource::Staged(idx) => staged[idx],
                    PartMeasSource::ElementSignal(el, sig) => part_els[el].signal(sig),
                };
            }
            match pc.evaluate(t1, &s.meas_buf) {
                Ok(()) => pc.sync_outputs_to(&mut self.controls.values),
                Err(err) => {
                    if earliest_err.as_ref().is_none_or(|prev| err.precedes(prev)) {
                        earliest_err = Some(err);
                    }
                }
            }
            extra_loops += pc.take_loop_iterations();
        }
        self.controls.loop_iterations += extra_loops;
        stats.control_loop_iterations = self.controls.loop_iterations;
        if let Some(started) = started {
            stats.timing.control_s += started.elapsed_s();
        }
        if let Some(err) = earliest_err {
            return Err(Self::map_control_error(
                t1,
                self.controls.resolve_part_error(err),
            ));
        }
        Ok(())
    }

    /// Makes part `p` take its steps with backward Euler up to `until`
    /// for `reason` (`damping`), when the parts take their own switching
    /// actions.
    pub(super) fn damp_part(&mut self, p: usize, reason: Damping, until: f64) {
        if let Some(each) = self.each.as_mut() {
            let state = &mut each.parts[p];
            state.damp_until = state.damp_until.max(until);
            if reason.of_gap() {
                state.gap_until = state.gap_until.max(until);
            }
            each.special_until_max = each.special_until_max.max(until);
        }
    }

    /// The threads of the pool that solve the present step
    /// (`ThreadChoice`; all when the parts do not take their own actions).
    pub(super) fn steps_on_threads(&self) -> usize {
        let all = self.pool.as_ref().map_or(1, |p| p.threads());
        self.each
            .as_ref()
            .map_or(all, |e| e.choice.threads.min(all))
    }

    /// How the run chose the threads of its steps solved part by part, when
    /// it searched (`ThreadChoice::report`).
    pub(super) fn thread_choice_report(&self) -> Option<ThreadChoiceReport> {
        self.each.as_ref().and_then(|e| e.choice.report())
    }

    /// How the run grouped the parts on the threads by their events, when
    /// it counted them (`PartBalance::report`).
    pub(super) fn part_balance_report(&self) -> Option<PartBalanceReport> {
        self.each.as_ref().and_then(|e| e.balance.report())
    }

    /// What the parts that take their own instants noted of them.
    pub(super) fn moved_of_parts(&self) -> impl Iterator<Item = &Moved> {
        self.each.iter().flat_map(|e| &e.parts).map(|s| &s.moved)
    }

    /// `Simulator::restamped` of the parts that take their own actions.
    pub(super) fn restamped_of_parts(&self) -> impl Iterator<Item = u64> + '_ {
        self.each.iter().flat_map(|e| &e.parts).map(|s| s.restamped)
    }

    fn each(&self) -> &Each {
        self.each.as_ref().expect("switching steps part by part")
    }

    fn each_mut(&mut self) -> &mut Each {
        self.each.as_mut().expect("switching steps part by part")
    }

    /// Runs `task` for every part with what every part reads (the values of
    /// the step: the largest values of the run so far and the condition
    /// estimate are those at its start) and the ends of its links. On the
    /// threads of the pool when the run has one; else in the order of
    /// `Each::order`. What the parts did is taken into `acc` in the order of
    /// the parts either way.
    fn for_each_part(
        &mut self,
        matrix: &mut Matrix,
        w: &mut Work,
        stages: &Stages,
        acc: &mut StepAcc,
        all_links: bool,
        task: impl Fn(&mut PartCtx, &Shared, &mut Ends) + Sync,
    ) {
        let interpolated = self.places_instants();
        let Simulator {
            elements,
            layout,
            controls,
            versions,
            each,
            pool,
            threads_used,
            magnitudes,
            outputs,
            boundary_regular,
            zones,
            line_zones,
            labels,
            alpha_regular,
            method,
            h,
            plain,
            peaks,
            diodes,
            detail_timing,
            probe,
            ..
        } = self;
        let Each {
            parts: states,
            end_ports,
            order,
            in_order,
            tallies,
            zone_part,
            zone_place,
            end_place,
            grid_links,
            peaks_by_part,
            choice,
            groups,
            part_group,
            balance,
            alt_sample_mask,
            alt_scale_mask,
            ..
        } = each.as_mut().expect("switching steps part by part");
        let pool = pool.as_mut().filter(|_| choice.threads > 1);
        let n_parts = states.len();
        if let Some(pool) = &pool {
            let threads = choice.threads.min(pool.threads()).min(n_parts);
            if groups.len() != threads || part_group.len() != n_parts {
                if groups.len() != threads {
                    *groups = balance.groups(threads);
                }
                sync_part_groups(groups, part_group);
            }
        }
        let groups = &*groups;
        let part_group = &*part_group;
        let counting = balance.counting;
        let slots = &balance.events;
        let in_order = *in_order && pool.is_none();
        let outputs = outputs.as_ref().expect("a divided circuit");
        let Work {
            x,
            b,
            x_first,
            staged,
            preview,
            preview_time,
            overrides,
            ahead,
            ..
        } = w;
        let shared = Shared {
            layout,
            controls,
            overrides,
            preview,
            preview_time: *preview_time,
            boundary_regular,
            alpha_regular: *alpha_regular,
            together: probe.is_none(),
            magnitudes,
            outputs,
            ahead,
            peaks: *peaks,
            zones,
            line_zones,
            zone_part,
            zone_place,
            end_ports,
            labels,
            stages,
            method: *method,
            h: *h,
            interpolated,
            plain: *plain,
            has_diodes: !diodes.is_empty(),
            peaks_by_part: *peaks_by_part,
            detail_timing: *detail_timing,
            alt_sample_mask: *alt_sample_mask,
            alt_scale_mask: *alt_scale_mask,
        };
        /// Takes the first `n` of `slice`.
        fn take<'a, T>(slice: &mut &'a mut [T], n: usize) -> &'a mut [T] {
            let (head, tail) = std::mem::take(slice).split_at_mut(n);
            *slice = tail;
            head
        }
        let (part_elements, link_elements) = elements.split_at_mut(layout.links_from);
        // In the order of the model the parts use the links themselves;
        // else the views of their ends, in the order of the parts.
        let (view_links, own_links) = if in_order {
            (&mut [][..], link_elements)
        } else {
            (link_elements, &mut [][..])
        };
        let mut views: Vec<Option<EndView>> = Vec::new();
        views.resize_with(2 * view_links.len(), || None);
        for (l, e) in view_links.iter_mut().enumerate() {
            if !all_links && !grid_links[l] {
                continue;
            }
            let [a, b] = e.link_ends().expect("a link").ends_apart();
            views[end_place[l][0]] = Some(a);
            views[end_place[l][1]] = Some(b);
        }
        let mut views = &mut views[..];
        // Every part cut out of the circuit, with its own tally.
        let mut elements = part_elements;
        let (mut x, mut x_first, mut b) = (&mut x[..], &mut x_first[..], &mut b[..]);
        let mut staged = &mut staged[..];
        let ctxs = layout
            .parts
            .iter()
            .zip(matrix.lu.parts.iter_mut())
            .zip(versions.iter_mut())
            .zip(states.iter_mut())
            .zip(tallies.iter_mut())
            .enumerate()
            .map(|(p, ((((part, lu), version), s), tally))| {
                let n = part.unknowns.len();
                let ends = if in_order {
                    None
                } else {
                    Some(Ends::Views(take(&mut views, s.ends.len())))
                };
                let ctx = PartCtx {
                    p,
                    part,
                    elements: take(&mut elements, part.elements.len()),
                    lu,
                    version,
                    x: take(&mut x, n),
                    x_first: take(&mut x_first, n),
                    b: take(&mut b, n),
                    staged: take(&mut staged, outputs.staged_of_parts[p].len()),
                    s,
                    tally,
                };
                (ctx, ends)
            });
        if in_order {
            // Each part is solved as soon as it is cut out, and counts in
            // the tally of the call (as one tally over the parts in order).
            for (ctx, _) in ctxs {
                let p = ctx.p;
                let s = ctx.s;
                let mut ctx = PartCtx {
                    s: &mut *s,
                    tally: &mut acc.tally,
                    ..ctx
                };
                task(&mut ctx, &shared, &mut Ends::Links(&mut *own_links));
                acc.absorb(p, s);
            }
        } else if let Some(pool) = pool {
            /// One thread group's lock on a cache line of its own.
            #[repr(align(128))]
            struct Unit<T>(std::sync::Mutex<T>);
            /// Items owned by one thread group: inline for single-part groups
            /// so no inner `Vec` is allocated and each part stays on its own
            /// cache line.
            enum GroupItems<T> {
                Empty,
                One(T),
                Many(Vec<T>),
            }
            impl<T> GroupItems<T> {
                fn as_mut_slice(&mut self) -> &mut [T] {
                    match self {
                        GroupItems::Empty => &mut [],
                        GroupItems::One(item) => std::slice::from_mut(item),
                        GroupItems::Many(items) => items.as_mut_slice(),
                    }
                }
            }
            type TaskPair<'a, 'v> = (PartCtx<'a>, Ends<'a, 'v>);
            let mut g_units: Vec<Unit<GroupItems<TaskPair<'_, '_>>>> = groups
                .iter()
                .map(|g| {
                    let items = if g.len() <= 1 {
                        GroupItems::Empty
                    } else {
                        GroupItems::Many(Vec::with_capacity(g.len()))
                    };
                    Unit(std::sync::Mutex::new(items))
                })
                .collect();
            for (ctx, ends) in ctxs {
                let k = part_group[ctx.p];
                let slot = g_units[k].0.get_mut().expect("no other thread");
                let pair = (ctx, ends.expect("views"));
                match slot {
                    GroupItems::Empty => *slot = GroupItems::One(pair),
                    GroupItems::Many(items) => items.push(pair),
                    GroupItems::One(_) => unreachable!("group capacity matches groups"),
                }
            }
            let run = |k: usize| {
                let mut items = g_units[k].0.lock().expect("no other thread");
                for (ctx, ends) in items.as_mut_slice() {
                    let p = ctx.p;
                    // The events of the part (`PartBalance`): only this
                    // thread writes its slot in this call. One call of
                    // `task`, so that it is not inlined twice.
                    let before = counting.then_some(ctx.s.stats.events.len());
                    task(ctx, &shared, ends);
                    if let Some(before) = before {
                        let events = ctx.s.stats.events.len().saturating_sub(before) as u64;
                        if events > 0 {
                            use std::sync::atomic::Ordering::Relaxed;
                            let slot = &slots[p].0;
                            slot.store(slot.load(Relaxed) + events, Relaxed);
                        }
                    }
                }
            };
            // A group always on the same thread (the data of its parts stay
            // in the caches of one core).
            threads_used.set(threads_used.get().max(groups.len()));
            pool.run_fixed(groups.len(), &run);
            drop(g_units);
            for (p, (s, tally)) in states.iter_mut().zip(tallies.iter_mut()).enumerate() {
                acc.tally.add(&std::mem::take(tally));
                acc.absorb(p, s);
            }
        } else {
            let mut ctxs: Vec<(PartCtx, Ends)> = ctxs
                .map(|(ctx, ends)| (ctx, ends.expect("views")))
                .collect();
            for &p in order.iter() {
                let (ctx, ends) = &mut ctxs[p];
                task(ctx, &shared, ends);
            }
            for (ctx, _) in ctxs {
                acc.tally.add(&std::mem::take(ctx.tally));
                acc.absorb(ctx.p, ctx.s);
            }
        }
    }

    /// Adds what `acc` took from the parts to the step: the tally, the end
    /// of the steady state, the events and counts and the gaps capped.
    fn apply(
        &mut self,
        acc: &mut StepAcc,
        tally: &mut Tally,
        steady: &mut Option<Steady>,
        stats: &mut RunStats,
    ) {
        tally.add(&std::mem::take(&mut acc.tally));
        if std::mem::take(&mut acc.steady_off) {
            if let Some(steady) = steady.as_mut() {
                steady.active = false;
            }
        }
        let collected = &mut acc.stats;
        stats.events.append(&mut collected.events);
        stats.resolves += collected.resolves;
        stats.max_resolves_per_step = stats
            .max_resolves_per_step
            .max(collected.max_resolves_per_step);
        stats.cycle_fallbacks += collected.cycle_fallbacks;
        stats.instants_within_steps += collected.instants_within_steps;
        *collected = PartStats {
            events: std::mem::take(&mut collected.events),
            ..PartStats::default()
        };
        for e in acc.capped.drain(..) {
            match self.damp_capped.iter_mut().find(|(i, _)| *i == e) {
                Some((_, n)) => *n += 1,
                None => self.damp_capped.push((e, 1)),
            }
        }
    }

    /// Collects the events and counts of the parts after the grid points,
    /// when the step goes no further (nothing happens, or part `failed`
    /// stopped the run).
    fn collect_parts(&mut self, acc: &mut StepAcc) {
        acc.collect = true;
        if !std::mem::take(&mut acc.pending) && acc.failed.is_none() {
            return;
        }
        for (p, s) in self.each_mut().parts.iter_mut().enumerate() {
            acc.absorb(p, s);
        }
    }

    /// One time step whose parts take their own switching actions:
    /// `Simulator::step` and `Simulator::step_split` part by part.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_each<C: ControllerHook>(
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
        if self.each().controls_plan.is_some() {
            self.activate_part_controls(C::ENABLED, stats);
        }
        let all = self.pool.as_ref().map_or(1, |p| p.threads());
        if self.each().choice.pool() != all {
            let guess = self.plain_pool_threads;
            let work: Vec<usize> = self.layout.parts.iter().map(super::parts::work).collect();
            let steps = self.steps;
            let mut choice = ThreadChoice::for_pool(all, guess, &work, steps);
            choice.once = self.thread_search == ThreadSearch::Once;
            self.each_mut().choice = choice;
        }
        let parts = self.layout.parts.len();
        if all == 1 || self.fixed_threads() {
            self.each_mut().choice.threads = all;
            let counted = self.balance_begin(Some(all.min(parts)));
            let result = self.step_parts(
                step,
                call_controller,
                stages,
                matrix,
                w,
                steady,
                controller,
                stats,
            );
            self.balance_end(step, counted, false);
            return result;
        }
        let counted = self.each_mut().choice.begin();
        // The threads left out sleep at once.
        let threads = self.each().choice.threads;
        if let Some(pool) = &self.pool {
            pool.keep(threads);
        }
        let Some(counted) = counted else {
            // The choice holds: the parts count their events.
            let balanced = self.balance_begin(Some(threads.min(all).min(parts)));
            let result = self.step_parts(
                step,
                call_controller,
                stages,
                matrix,
                w,
                steady,
                controller,
                stats,
            );
            self.balance_end(step, balanced, true);
            return result;
        };
        self.balance_begin(None);
        let start = std::time::Instant::now();
        let result = self.step_parts(
            step,
            call_controller,
            stages,
            matrix,
            w,
            steady,
            controller,
            stats,
        );
        let seconds = start.elapsed().as_secs_f64();
        let each = self.each_mut();
        each.choice.end(counted, seconds);
        // A search measures: no window counts its steps.
        each.balance.end_step(step, None, &mut each.groups);
        result
    }

    /// Whether the parts of the next step, solved on `threads` threads
    /// (none: a search measures it), count their events (`PartBalance`):
    /// the threads when they do.
    fn balance_begin(&mut self, threads: Option<usize>) -> Option<usize> {
        let balance = &mut self.each_mut().balance;
        let on = threads.filter(|&n| balance.applies(n));
        balance.counting = on.is_some();
        on
    }

    /// After a step that `balance_begin` started: the window, new groups
    /// when they pay, and then, when the run `searches` for its threads,
    /// the candidates of the next search by the new weights.
    fn balance_end(&mut self, step: u64, threads: Option<usize>, searches: bool) {
        self.balance_end_steps(step, 1, threads, searches);
    }

    /// Like `balance_end`, advancing the balance window by `steps` consecutive
    /// steps ending at `last_step`.
    fn balance_end_steps(
        &mut self,
        last_step: u64,
        steps: u32,
        threads: Option<usize>,
        searches: bool,
    ) {
        let Each {
            balance,
            groups,
            part_group,
            choice,
            ..
        } = self.each_mut();
        let before_len = groups.len();
        let changed = balance.end_steps(last_step, steps, threads, groups);
        if changed || groups.len() != before_len {
            sync_part_groups(groups, part_group);
        }
        if changed && searches {
            let cost = balance.learned.clone().expect("weights of the change");
            let ladder = ThreadChoice::ladder_by(choice.pool(), &cost, |n| {
                groups_of(balance.weights_for(n), n)
            });
            choice.reladder(ladder);
        }
    }

    /// Returns a windowed multi-step chunk plan starting at `step` when
    /// multiple threads, locked links, and part-independent controls allow
    /// solving `count >= 2` consecutive steps per part in a single hand-over.
    pub(super) fn chunk_plan(
        &mut self,
        step: u64,
        controller_enabled: bool,
        steady: &Option<Steady>,
        _w: &Work,
        stats: &mut RunStats,
    ) -> Option<ChunkPlan> {
        if step == 0 || controller_enabled {
            return None;
        }
        if steady.as_ref().is_some_and(|s| s.active) {
            return None;
        }
        if self.each().controls_plan.is_some() {
            self.activate_part_controls(controller_enabled, stats);
        }
        let chunk_max = self.each().chunk_max;
        if chunk_max < 2 {
            return None;
        }
        if !self.controls.is_empty() && !self.each().part_controls_active {
            return None;
        }
        let all = self.pool.as_ref().map_or(1, |p| p.threads());
        let parts = self.layout.parts.len();
        if all <= 1 || parts <= 1 {
            // Keep single-thread runs on the single-step path so 1T vs 2/4/8T
            // directly verifies L = 1 against L > 1 bit-identity without
            // EndView copy or chunk staging overhead on 1 thread.
            return None;
        }
        let interpolated = self.places_instants();
        let active_regime = !self.plain
            || if interpolated {
                let each = self.each();
                each.has_signal_readers || self.has_active_crossings()
            } else {
                self.each().grid_mostly_active()
            };
        if !active_regime {
            return None;
        }
        if self.each().choice.pool() != all {
            let guess = self.plain_pool_threads;
            let work: Vec<usize> = self.layout.parts.iter().map(super::parts::work).collect();
            let steps = self.steps;
            let mut choice = ThreadChoice::for_pool(all, guess, &work, steps);
            choice.once = self.thread_search == ThreadSearch::Once;
            self.each_mut().choice = choice;
        }
        if !self.each().links_locked {
            let locked = self.layout.links.iter().all(|l| {
                self.elements[l.element]
                    .link_ends_ref()
                    .expect("a link")
                    .both_ends_locked()
            });
            if !locked {
                return None;
            }
            self.each_mut().links_locked = true;
        }
        let remaining = self.steps.saturating_sub(step);
        if remaining < 2 {
            return None;
        }
        if self.fixed_threads() {
            let threads = all.min(parts);
            if threads <= 1 {
                return None;
            }
            self.each_mut().choice.threads = all;
            let mut count = chunk_max.min(remaining);
            if let Some(rem) = self.each().balance.remaining_in_window(threads) {
                count = count.min(rem);
            }
            if count < 2 {
                return None;
            }
            Some(ChunkPlan {
                count,
                threads,
                search_counted: None,
            })
        } else {
            let hold = self.each().choice.holding_steps();
            if hold > 0 {
                let threads = self.each().choice.threads.min(all).min(parts);
                if threads <= 1 || hold < 2 {
                    return None;
                }
                let mut count = chunk_max.min(hold).min(remaining);
                if let Some(rem) = self.each().balance.remaining_in_window(threads) {
                    count = count.min(rem);
                }
                if count < 2 {
                    return None;
                }
                Some(ChunkPlan {
                    count,
                    threads,
                    search_counted: None,
                })
            } else {
                let cand = self.each().choice.candidate_threads();
                let threads = cand.min(all).min(parts);
                if threads <= 1 {
                    return None;
                }
                let cap = self.each().choice.search_chunk_cap(chunk_max);
                let count = cap.min(remaining);
                if count < 2 {
                    return None;
                }
                let counted = self.each_mut().choice.begin_chunk_search();
                Some(ChunkPlan {
                    count,
                    threads,
                    search_counted: Some(counted),
                })
            }
        }
    }

    /// Windowed multi-step execution: solves `plan.count` consecutive steps
    /// (`step .. step + plan.count`) per part in a single `for_each_part`
    /// hand-over, reading every link's other end from its pre-chunk snapshot
    /// and committing events, counts, controls, limits, and output rows in
    /// exact chronological and model order.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_chunk<F, O>(
        &mut self,
        step: u64,
        plan: ChunkPlan,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        sink: &mut F,
        stats: &mut RunStats,
        obs_start: Option<(Stopwatch, u64)>,
        observer: &mut O,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
        O: super::StepObserver,
    {
        let count = plan.count;
        debug_assert!((2..=MAX_CHUNK as u64).contains(&count));
        let search_start = plan.search_counted.map(|_| std::time::Instant::now());
        let started = Stopwatch::start();
        let h = self.h;
        let interval = self.interval;
        let interpolated = self.places_instants();
        if !self.fixed_threads() {
            if let Some(pool) = &self.pool {
                pool.keep(plan.threads);
            }
        }
        let balanced = if plan.search_counted.is_some() {
            self.balance_begin(None)
        } else {
            self.balance_begin(Some(plan.threads))
        };
        let events_before = stats.events.len();
        let counts_before = stats.counts();
        let mut tally = Tally::default();
        let mut acc = std::mem::take(&mut self.each_mut().acc);
        w.preview_time = f64::NAN;
        if !self.damp_watch.is_empty() {
            for watch in std::mem::take(&mut self.damp_watch) {
                let p = self.layout.part_of(watch.element).expect("a gap in a part");
                let each = self.each_mut();
                each.parts[p].damp_watch.push(watch);
                each.add_grid_part(p);
            }
        }
        let mut alt_sample_mask = 0u64;
        let mut alt_scale_mask = 0u64;
        if let Some(alt) = w.alternation.as_ref() {
            for j in 0..count {
                let s_cur = step + j;
                if alt.will_sample(s_cur) {
                    alt_sample_mask |= 1u64 << j;
                    if alt.needs_scale(s_cur) {
                        alt_scale_mask |= 1u64 << j;
                    }
                }
            }
        }
        {
            let each = self.each_mut();
            each.alt_sample_mask = alt_sample_mask;
            each.alt_scale_mask = alt_scale_mask;
        }
        // The parts keep their events until it is known how far they count.
        acc.collect = false;
        acc.pending = false;
        acc.points.clear();
        self.for_each_part(matrix, w, stages, &mut acc, true, |ctx, sh, links| {
            ctx.s.chunk_staged.clear();
            ctx.s.chunk_signal_values.clear();
            ctx.s.chunk_gfl_last.fill(f64::NAN);
            ctx.s.chunk_alt_derivs.clear();
            ctx.s.chunk_alt_scales.clear();
            ctx.s.chunk_solves[..count as usize].fill(0);
            ctx.s.chunk_split_mask = 0;
            ctx.s.chunk_limit_mask = 0;
            ctx.s.chunk_active_mask = 0;
            ctx.s.chunk_err = None;
            ctx.s.chunk_marks.clear();
            for j in 0..count {
                let s_cur = step + j;
                let t0 = s_cur as f64 * h;
                let t1 = (s_cur + 1) as f64 * h;
                if !ctx.s.timed.is_empty() {
                    let timed = std::mem::take(&mut ctx.s.timed);
                    for &i in &timed {
                        ctx.el_mut(i).set_time(t0);
                    }
                    ctx.s.timed = timed;
                }
                let point = if ctx.s.can_grid_point() {
                    match ctx.grid_point(sh, links, t0) {
                        Ok(g) => g,
                        Err(e) => {
                            ctx.s.chunk_err = Some(ChunkError::GridPoint(j, e));
                            ctx.tally.part_solves = 0;
                            ctx.end_chunk_step(ctx.s.counted());
                            break;
                        }
                    }
                } else {
                    GridPoint::default()
                };
                let grid = ctx.s.counted();
                let gp_solves = std::mem::take(&mut ctx.tally.part_solves);
                let active = !sh.plain
                    || point.changed
                    || ctx.damping(sh, t0)
                    || ctx.s.guard.watches(t0, sh.h)
                    || ctx.follows(sh, t0)
                    || (interpolated && !ctx.nothing_scheduled_self(sh, t0, t1));
                if active {
                    ctx.s.chunk_active_mask |= 1u64 << j;
                }
                ctx.s.preview_time = f64::NAN;
                ctx.tell_deferred(links);
                let result = if interpolated {
                    ctx.split(sh, links, s_cur, point)
                } else {
                    ctx.whole(sh, links, s_cur, point)
                };
                if let Err(e) = result {
                    ctx.s.chunk_err = Some(ChunkError::Step(j, e));
                    ctx.tally.part_solves = 0;
                    ctx.end_chunk_step(grid);
                    break;
                }
                let rest_solves = std::mem::take(&mut ctx.tally.part_solves);
                ctx.s.chunk_solves[j as usize] = gp_solves.max(rest_solves);
                ctx.end_peaks(sh);
                ctx.s.regular_condition = ctx.s.regular_condition.max(ctx.lu.regular_condition);
                if sh.has_diodes {
                    let sp = std::mem::take(&mut ctx.s.peaks);
                    let ep = std::mem::take(&mut ctx.s.end_peaks);
                    ctx.s.run_peaks.0 = ctx.s.run_peaks.0.max(sp.0).max(ep.0);
                    ctx.s.run_peaks.1 = ctx.s.run_peaks.1.max(sp.1).max(ep.1);
                }
                if std::mem::take(&mut ctx.tally.split) {
                    ctx.s.chunk_split_mask |= 1u64 << j;
                }
                if std::mem::take(&mut ctx.tally.limit) {
                    ctx.s.chunk_limit_mask |= 1u64 << j;
                }
                ctx.evaluate_part_controls(sh, t1, false);
                ctx.end_chunk_step(grid);
                if let Some(err) = ctx.s.control_error.take() {
                    ctx.s.chunk_err = Some(ChunkError::Control(j, err));
                    break;
                }
                if !ctx.s.gfl_signals.is_empty() {
                    if let Some(pc) = ctx.s.controls.as_ref() {
                        let vals = pc.values();
                        for (slot, &(_, sig)) in ctx.s.gfl_signals.iter().enumerate() {
                            if vals[sig] > 0.5 {
                                ctx.s.chunk_gfl_last[slot] = t1;
                            }
                        }
                    }
                }
                if (s_cur + 1) % interval == 0 {
                    ctx.s.chunk_staged.extend_from_slice(ctx.staged);
                    if !ctx.s.signal_probe_slots.is_empty() {
                        if let Some(pc) = ctx.s.controls.as_ref() {
                            let vals = pc.values();
                            for &(_, sig) in &ctx.s.signal_probe_slots {
                                ctx.s.chunk_signal_values.push(vals[sig]);
                            }
                        }
                    }
                }
                if (sh.alt_sample_mask & (1u64 << j)) != 0 {
                    for &(local_e, _, n_d) in &ctx.s.alt_holders {
                        let start = ctx.s.chunk_alt_derivs.len();
                        ctx.s.chunk_alt_derivs.resize(start + n_d, 0.0);
                        ctx.elements[local_e]
                            .derivatives(&mut ctx.s.chunk_alt_derivs[start..start + n_d]);
                    }
                    if (sh.alt_scale_mask & (1u64 << j)) != 0 {
                        let mut max_v = 0.0_f64;
                        for &u in &ctx.s.alt_volt_unknowns {
                            let v = ctx.x[u].abs();
                            if v > max_v {
                                max_v = v;
                            }
                        }
                        let mut max_i = 0.0_f64;
                        for &u in &ctx.s.alt_curr_unknowns {
                            let v = ctx.x[u].abs();
                            if v > max_i {
                                max_i = v;
                            }
                        }
                        ctx.s.chunk_alt_scales.push([max_v, max_i]);
                    }
                }
            }
            if ctx.s.chunk_err.is_none() {
                links.publish();
            }
        });
        {
            let each = self.each_mut();
            each.alt_sample_mask = 0;
            each.alt_scale_mask = 0;
        }
        let mut earliest_err: Option<(usize, ChunkError)> = None;
        for (p, s) in self.each_mut().parts.iter_mut().enumerate() {
            if let Some(err) = s.chunk_err.take() {
                if earliest_err
                    .as_ref()
                    .is_none_or(|(prev_p, prev_err)| err.precedes(p, prev_err, *prev_p))
                {
                    earliest_err = Some((p, err));
                }
            }
        }
        if let Some((p, err)) = earliest_err {
            return Err(self.fail_chunk(step, p, err, &counts_before, w, sink, stats));
        }
        let mut no_steady = None;
        self.collect_parts(&mut acc);
        self.apply(&mut acc, &mut tally, &mut no_steady, stats);
        self.each_mut().acc = acc;
        let mut split_mask = 0u64;
        let mut limit_mask = 0u64;
        let mut active_mask = 0u64;
        let mut chunk_solves = 0u64;
        {
            let each = self.each_mut();
            let mut dmax = each.special_until_max;
            for s in &each.parts {
                split_mask |= s.chunk_split_mask;
                limit_mask |= s.chunk_limit_mask;
                active_mask |= s.chunk_active_mask;
                dmax = dmax.max(s.special_until());
            }
            each.special_until_max = dmax;
            for j in 0..count as usize {
                let mut max_j = 0u64;
                for s in &each.parts {
                    max_j = max_j.max(s.chunk_solves[j]);
                }
                chunk_solves += max_j;
            }
            if !interpolated {
                for j in 0..count {
                    each.record_grid_step((active_mask & (1u64 << j)) != 0);
                }
            }
            debug_assert!(each
                .parts
                .iter()
                .enumerate()
                .all(|(p, s)| !s.can_grid_point() || each.grid_parts.binary_search(&p).is_ok()));
        }
        self.order_events(stats, events_before);
        let active_steps = u64::from(active_mask.count_ones());
        let quiet_steps = count - active_steps;
        stats.split_steps += u64::from(split_mask.count_ones());
        stats.instant_limit_steps += u64::from(limit_mask.count_ones());
        stats.steps += count;
        stats.steps_solved_by_parts += quiet_steps;
        stats.steps_with_actions += active_steps;
        let last_quiet = (active_mask & (1u64 << (count - 1))) == 0 && self.plain;
        if last_quiet {
            let alpha = stages.alpha();
            self.each_mut().all_regular_alpha = true;
            matrix.alpha = alpha;
        } else {
            self.each_mut().all_regular_alpha = false;
            matrix.alpha = f64::NAN;
        }
        w.ahead_ready = false;
        self.crossings.start_valid = false;
        self.finish_tally(&tally, stats);
        stats.solves += chunk_solves;
        if !self.diodes.is_empty() {
            let mut peaks = self.peaks;
            peaks = (
                peaks.0.max(tally.counts.peaks.0),
                peaks.1.max(tally.counts.peaks.1),
            );
            for s in &self.each().parts {
                peaks.0 = peaks.0.max(s.run_peaks.0);
                peaks.1 = peaks.1.max(s.run_peaks.1);
            }
            self.peaks = peaks;
        }
        if let Some(alt) = w.alternation.as_mut() {
            let each = self.each.as_ref().expect("each");
            let mut sample_idx = 0usize;
            let mut scale_idx = 0usize;
            for j in 0..count {
                if (alt_sample_mask & (1u64 << j)) == 0 {
                    alt.skip_step();
                    continue;
                }
                // The parts took it in case the burst goes on.
                if !alt.takes_next() {
                    alt.skip_step();
                    sample_idx += 1;
                    continue;
                }
                let scales = if (alt_scale_mask & (1u64 << j)) != 0 {
                    let mut combined = [0.0_f64; 2];
                    for s in &each.parts {
                        let ps = s.chunk_alt_scales[scale_idx];
                        if ps[0] > combined[0] {
                            combined[0] = ps[0];
                        }
                        if ps[1] > combined[1] {
                            combined[1] = ps[1];
                        }
                    }
                    scale_idx += 1;
                    Some(combined)
                } else {
                    None
                };
                let ring = alt.begin_chunk_sample(scales);
                for s in &each.parts {
                    let per_step: usize = s.alt_holders.iter().map(|&(_, _, c)| c).sum();
                    if per_step == 0 {
                        continue;
                    }
                    let mut src = sample_idx * per_step;
                    for &(_, at, n_d) in &s.alt_holders {
                        ring[at..at + n_d].copy_from_slice(&s.chunk_alt_derivs[src..src + n_d]);
                        src += n_d;
                    }
                }
                alt.finish_chunk_sample();
                sample_idx += 1;
            }
        }
        if !self.grid_forming_limits.is_empty() {
            let each = self.each.as_ref().expect("each");
            for s in &each.parts {
                for (&(gfl_slot, _), &last) in s.gfl_signals.iter().zip(&s.chunk_gfl_last) {
                    if last.is_finite() {
                        self.grid_forming_last_limited[gfl_slot] = last;
                    }
                }
            }
        }
        if !self.measured_signals.is_empty() {
            self.measure_signals(w);
        }
        if self.each().part_controls_active {
            self.sync_part_controls((step + count) as f64 * h, stats)?;
        }
        debug_assert_eq!(self.chunk_counts(&counts_before, count), stats.counts());
        if let Some(counted) = plan.search_counted {
            let seconds = search_start.expect("search timer").elapsed().as_secs_f64();
            let each = self.each_mut();
            each.choice.end_chunk(counted, count, seconds);
            each.balance
                .end_step(step + count - 1, None, &mut each.groups);
        } else {
            if !self.fixed_threads() {
                self.each_mut().choice.advance_hold(count);
            }
            self.balance_end_steps(
                step + count - 1,
                count as u32,
                balanced,
                !self.fixed_threads(),
            );
        }
        let elapsed = started.elapsed_s();
        if active_steps == count {
            stats.timing.action_steps_s += elapsed;
        } else if active_steps > 0 {
            stats.timing.action_steps_s += elapsed * (active_steps as f64 / count as f64);
        }
        #[cfg(test)]
        {
            self.each_mut().chunk_steps_run += count;
        }
        let obs_compute_ns = if O::ENABLED {
            let (start, output_ns) = obs_start.expect("observer enabled");
            Stopwatch::start()
                .since_ns(&start)
                .saturating_sub(output_ns)
        } else {
            0
        };
        let emitted = (step + count) / interval - step / interval;
        self.emit_chunk(step, count, &counts_before, w, sink, stats)?;
        if O::ENABLED {
            let (start, output_ns) = obs_start.expect("observer enabled");
            let total_ns = if emitted > 0 || self.event_receiver.is_some() {
                Stopwatch::start().since_ns(&start).max(obs_compute_ns)
            } else {
                obs_compute_ns + output_ns
            };
            observer.on_step(step, count, obs_compute_ns, total_ns);
        }
        Ok(())
    }

    /// The counts of the run after the first `steps` steps of the chunk that
    /// started with `before`.
    fn chunk_counts(&self, before: &RunCounts, steps: u64) -> RunCounts {
        let mut c = *before;
        let Some(last) = (steps as usize).checked_sub(1) else {
            return c;
        };
        let (mut split, mut limit, mut active) = (0u64, 0u64, 0u64);
        for s in &self.each().parts {
            split |= s.chunk_split_mask;
            limit |= s.chunk_limit_mask;
            active |= s.chunk_active_mask;
            let m = &s.chunk_marks[last];
            c.add_part(&m.end, &StatsMark::default());
            c.factorizations += m.factorizations;
            c.solves += m.solves;
            c.overshoots += m.overshoots;
            c.unresolved += m.unresolved;
            c.max_condition_estimate = c.max_condition_estimate.max(m.condition);
            c.operating_point_iterations += m.iterations;
            c.max_operating_point_iterations =
                c.max_operating_point_iterations.max(m.max_iterations);
            c.control_loop_iterations += m.control_loops;
        }
        for j in 0..=last {
            let solves = self.each().parts.iter().map(|s| s.chunk_solves[j]);
            c.solves += solves.max().unwrap_or(0);
        }
        let of_steps = |mask: u64| u64::from((mask & ((1 << steps) - 1)).count_ones());
        c.steps += steps;
        c.split_steps += of_steps(split);
        c.instant_limit_steps += of_steps(limit);
        c.steps_with_actions += of_steps(active);
        c.steps_solved_by_parts += steps - of_steps(active);
        c
    }

    /// Ends a chunk in which part `failed` stopped at `err`, the first error
    /// in the order of the steps: the steps before it are part of the run,
    /// and of its own step what a step solved alone leaves (`step_parts`).
    /// What the other parts did after it is forgotten. Returns the error of
    /// the run: that of an output of an earlier step comes first.
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn fail_chunk<F>(
        &mut self,
        step: u64,
        failed: usize,
        err: ChunkError,
        before: &RunCounts,
        w: &mut Work,
        sink: &mut F,
        stats: &mut RunStats,
    ) -> SimError
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        let j = err.step();
        let whole = |s: &PartState| match j {
            0 => StatsMark::default(),
            _ => s.chunk_marks[j as usize - 1].end,
        };
        let events = stats.events.len();
        for s in &mut self.each_mut().parts {
            let n = whole(s).events;
            stats.events.extend(s.stats.events.drain(..n));
        }
        self.order_events(stats, events);
        let mut counts = self.chunk_counts(before, j);
        stats.set_counts(counts);
        if let Err(e) = self.emit_chunk(step, j, before, w, sink, stats) {
            return e;
        }
        if j > 0 {
            if let Err(e) = self.send_events_before(step + j, stats) {
                return e;
            }
        }
        // The step that failed. When only a control block failed, every part
        // solved it; else the parts up to the failed one count what they did,
        // but not their solutions.
        let control = matches!(err, ChunkError::Control(..));
        if control {
            counts = RunCounts {
                steps: counts.steps,
                split_steps: counts.split_steps,
                steps_with_actions: counts.steps_with_actions,
                ..self.chunk_counts(before, j + 1)
            };
        }
        let events = stats.events.len();
        for (p, s) in self.each_mut().parts.iter_mut().enumerate() {
            if !control && p > failed {
                break;
            }
            let from = whole(s);
            let mark = &s.chunk_marks[j as usize];
            let to = match err {
                ChunkError::GridPoint(..) => mark.grid,
                _ => mark.end,
            };
            if !control {
                counts.add_part(&to, &from);
            }
            let n = to.events - from.events;
            stats.events.extend(s.stats.events.drain(..n));
        }
        if control {
            self.order_events(stats, events);
        }
        stats.set_counts(counts);
        match err {
            ChunkError::GridPoint(_, e) | ChunkError::Step(_, e) => e,
            ChunkError::Control(_, e) => {
                let t1 = (step + j + 1) as f64 * self.h;
                Self::map_control_error(t1, self.controls.resolve_part_error(e))
            }
        }
    }

    /// Hands over the rows and the waiting events of the first `steps` steps
    /// of the chunk from `step`, in the order in which steps solved one by
    /// one do. When that fails, the events and counts of the steps after it
    /// are taken back.
    fn emit_chunk<F>(
        &mut self,
        step: u64,
        steps: u64,
        before: &RunCounts,
        w: &mut Work,
        sink: &mut F,
        stats: &mut RunStats,
    ) -> Result<(), SimError>
    where
        F: FnMut(f64, &[f64]) -> std::io::Result<()>,
    {
        let mut emit_idx = 0usize;
        for j in 0..steps {
            if j > 0 {
                if let Err(e) = self.send_events_before(step + j, stats) {
                    stats.set_counts(self.chunk_counts(before, j));
                    return Err(e);
                }
            }
            let s_next = step + j + 1;
            if s_next % self.interval != 0 {
                continue;
            }
            let outputs = self.outputs.as_ref().expect("a divided circuit");
            let rows = self.probes.len();
            let each = self.each();
            for (p, range) in outputs.staged_of_parts.iter().enumerate() {
                let len = range.len();
                if len > 0 {
                    let slice = &each.parts[p].chunk_staged[emit_idx * len..(emit_idx + 1) * len];
                    for (&v, &dest) in slice.iter().zip(&outputs.destinations[range.clone()]) {
                        if dest < rows {
                            w.row[dest] = v;
                        }
                    }
                }
                let n_sig = each.parts[p].signal_probe_slots.len();
                if n_sig > 0 {
                    let sigs = &each.parts[p].chunk_signal_values
                        [emit_idx * n_sig..(emit_idx + 1) * n_sig];
                    for (&(col, _), &v) in each.parts[p].signal_probe_slots.iter().zip(sigs) {
                        w.row[col] = v;
                    }
                }
            }
            let t1 = s_next as f64 * self.h;
            if let Err(e) = self.emit_row(t1, w, sink, stats) {
                stats.events.truncate(stats.events_before(t1));
                stats.set_counts(self.chunk_counts(before, j + 1));
                return Err(e);
            }
            emit_idx += 1;
        }
        Ok(())
    }

    /// `RunStats::send_events` at the start of `step`, within a chunk.
    #[inline]
    fn send_events_before(&mut self, step: u64, stats: &mut RunStats) -> Result<(), SimError> {
        let Some(receiver) = &mut self.event_receiver else {
            return Ok(());
        };
        stats
            .send_events_before(step as f64 * self.h, receiver)
            .map_err(SimError::Output)
    }

    /// Puts the events from `from` on, which came part by part, in the order
    /// of the run: only the order of the events of different parts within a
    /// step follows from the order of the parts.
    fn order_events(&self, stats: &mut RunStats, from: usize) {
        if stats.events.len() <= from + 1 {
            return;
        }
        let order = &self.each().event_order;
        // An element that acts per phase names its events after them
        // (a fault: `F1.a`): the place of the element whose name is the
        // part before the last dot.
        let place = |name: &str| {
            let mut name = name;
            loop {
                if let Some(&place) = order.get(name) {
                    return place;
                }
                match name.rfind('.') {
                    Some(dot) => name = &name[..dot],
                    None => return (3, usize::MAX),
                }
            }
        };
        stats.events[from..].sort_by(|a, b| {
            a.time_s
                .total_cmp(&b.time_s)
                .then_with(|| place(&a.component).cmp(&place(&b.component)))
        });
    }

    /// `step_each` with the threads or without, as `Each::choice` says.
    #[allow(clippy::too_many_arguments)]
    fn step_parts<C: ControllerHook>(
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
        let events = stats.events.len();
        let parts = self.layout.parts.len();
        let interpolated = self.places_instants();
        w.preview_time = f64::NAN;
        // The gaps watched over the whole circuit (since the start) are
        // watched by their parts.
        if !self.damp_watch.is_empty() {
            for watch in std::mem::take(&mut self.damp_watch) {
                let p = self.layout.part_of(watch.element).expect("a gap in a part");
                let each = self.each_mut();
                each.parts[p].damp_watch.push(watch);
                each.add_grid_part(p);
            }
        }
        // Fast path for quiet steps when no part has diodes, signal readers,
        // or active damping: check steppers in `grid_parts` directly without
        // moving `StepAcc`/`Work::points` or building `Shared`.
        let any_damping_before = self.any_damping(t0) || self.any_watched(t0);
        if self.plain
            && !self.one_call(step, interpolated)
            && self.diodes.is_empty()
            && !self.each().has_signal_readers
            && !any_damping_before
            && (!interpolated || self.nothing_scheduled(t0, t1))
            && self
                .each()
                .grid_parts
                .iter()
                .all(|&p| self.each().parts[p].damp_watch.is_empty())
        {
            debug_assert!(self.timed.is_empty());
            debug_assert_eq!(
                self.each().special_until_max.to_bits(),
                self.each()
                    .parts
                    .iter()
                    .map(|s| s.special_until())
                    .fold(f64::NEG_INFINITY, f64::max)
                    .to_bits()
            );
            if step == 0 {
                if !interpolated {
                    self.each_mut().record_grid_step(false);
                }
                return self.quiet_plain_step(
                    step,
                    t0,
                    t1,
                    stages,
                    matrix,
                    call_controller,
                    w,
                    steady,
                    controller,
                    stats,
                );
            }
            if let Some(points) = self.grid_point_steppers_only(w, t0) {
                if !interpolated {
                    self.each_mut().record_grid_step(true);
                }
                let tally = Tally::default();
                let mut acc = std::mem::take(&mut self.each_mut().acc);
                acc.collect = false;
                let Each {
                    grid_parts,
                    parts: states,
                    ..
                } = self.each_mut();
                for &p in grid_parts.iter() {
                    if points[p].changed {
                        acc.absorb(p, &mut states[p]);
                    }
                }
                return self.step_non_quiet(
                    step,
                    t0,
                    t1,
                    events,
                    interpolated,
                    points,
                    acc,
                    tally,
                    stages,
                    matrix,
                    call_controller,
                    w,
                    steady,
                    controller,
                    stats,
                );
            }
            // A stepper at `t0` (such as a switch or fault commanded to open
            // at current zero or close at voltage zero) can arm a zero-crossing
            // watch without changing the circuit state immediately.
            if interpolated && !self.each().grid_parts.is_empty() && self.has_active_crossings() {
                debug_assert!(self
                    .each()
                    .crossing_parts
                    .iter()
                    .all(|&p| !self.each().parts[p].crossings.start_valid));
                let mut points = std::mem::take(&mut w.points);
                points.clear();
                points.resize(parts, GridPoint::default());
                let tally = Tally::default();
                let mut acc = std::mem::take(&mut self.each_mut().acc);
                acc.collect = false;
                return self.step_non_quiet(
                    step,
                    t0,
                    t1,
                    events,
                    interpolated,
                    points,
                    acc,
                    tally,
                    stages,
                    matrix,
                    call_controller,
                    w,
                    steady,
                    controller,
                    stats,
                );
            }
            if !interpolated {
                self.each_mut().record_grid_step(false);
            }
            return self.quiet_plain_step(
                step,
                t0,
                t1,
                stages,
                matrix,
                call_controller,
                w,
                steady,
                controller,
                stats,
            );
        }
        let mut tally = Tally::default();
        let mut acc = std::mem::take(&mut self.each_mut().acc);
        // The grid point of every part (passive parts stay default).
        let mut points = std::mem::take(&mut w.points);
        if points.len() != parts {
            points.clear();
            points.resize(parts, GridPoint::default());
        } else {
            for &p in &self.each().grid_parts {
                points[p] = GridPoint::default();
            }
        }
        if self.one_call(step, interpolated) {
            self.set_time(t0);
            // As below: the parts read only the controls, so the preview
            // is the same before their grid points as after.
            let need_shared_preview = !self.each().part_controls_active
                && (!w.overrides.is_empty()
                    || self
                        .each()
                        .parts
                        .iter()
                        .any(|s| !s.signal_readers.is_empty() && s.preview_plan.is_none()));
            if interpolated
                && !self.controls.is_empty()
                && self.each().has_signal_readers
                && need_shared_preview
            {
                self.controls
                    .preview_with_overrides(t1, &mut w.preview, &w.overrides);
                w.preview_time = t1;
            }
            acc.collect = false;
            std::mem::swap(&mut acc.points, &mut points);
            self.for_each_part(matrix, w, stages, &mut acc, true, |ctx, sh, links| {
                let point = if ctx.s.can_grid_point() {
                    match ctx.grid_point(sh, links, t0) {
                        Ok(g) => g,
                        Err(e) => {
                            ctx.s.error = Some(e);
                            ctx.tally.part_done();
                            // What it did up to the failure stays.
                            ctx.s.mark();
                            return;
                        }
                    }
                } else {
                    GridPoint::default()
                };
                ctx.s.point = point;
                ctx.tally.part_done();
                ctx.s.mark();
                let grid_off = std::mem::take(&mut ctx.s.steady_off);
                ctx.s.preview_time = f64::NAN;
                ctx.tell_deferred(links);
                let result = if interpolated {
                    ctx.split(sh, links, step, point)
                } else {
                    ctx.whole(sh, links, step, point)
                };
                match result {
                    Ok(()) => {
                        ctx.end_peaks(sh);
                        links.publish();
                        ctx.evaluate_part_controls(sh, t1, true);
                    }
                    Err(e) => ctx.s.rest_error = Some(e),
                }
                ctx.s.rest_steady_off = std::mem::replace(&mut ctx.s.steady_off, grid_off);
                ctx.tally.part_done();
            });
            std::mem::swap(&mut acc.points, &mut points);
            let grid_failed = acc.failed.is_some();
            for s in &mut self.each_mut().parts {
                if grid_failed {
                    s.back_to_mark();
                } else {
                    s.steady_off |= std::mem::take(&mut s.rest_steady_off);
                    s.error = s.rest_error.take();
                    // `collect_parts` takes the error also when no part counted
                    // anything.
                    acc.pending |= s.error.is_some();
                    s.control_error = s.rest_control_error.take();
                    s.control_s += std::mem::take(&mut s.rest_control_s);
                }
            }
            if grid_failed {
                // As when the grid points are a call of their own: the step
                // ends after them.
                self.collect_parts(&mut acc);
                self.apply(&mut acc, &mut tally, steady, stats);
                let (_, e) = acc.failed.take().expect("a part failed");
                self.each_mut().acc = acc;
                return Err(e);
            }
            self.collect_parts(&mut acc);
            let was_quiet = if !interpolated {
                let tol = time_tolerance(self.h, t0);
                let after_corner = self.after_corner_anywhere(t0);
                let plain = self.plain;
                let watched = self.any_watched(t0);
                let each = self.each_mut();
                let mut dmax = each.special_until_max;
                for &p in &each.grid_parts {
                    dmax = dmax.max(each.parts[p].special_until());
                }
                each.special_until_max = dmax;
                let any_changed = each.grid_parts.iter().any(|&p| points[p].changed);
                let any_damping = t0 < dmax - tol || watched || after_corner;
                let quiet = plain && !any_changed && !any_damping;
                each.record_grid_step(!quiet);
                quiet
            } else {
                false
            };
            return self.finish_step(
                step,
                events,
                points,
                acc,
                tally,
                stages,
                matrix,
                was_quiet,
                call_controller,
                w,
                steady,
                controller,
                stats,
            );
        }
        if step > 0 {
            if !self.each().grid_parts.is_empty() {
                self.set_time(t0);
                acc.collect = false;
                self.grid_point_active(matrix, w, stages, &mut acc, &mut points, t0);
                if acc.failed.is_some() {
                    self.collect_parts(&mut acc);
                    self.apply(&mut acc, &mut tally, steady, stats);
                    let (_, e) = acc.failed.take().expect("a part failed");
                    self.each_mut().acc = acc;
                    return Err(e);
                }
            } else {
                debug_assert!(self.timed.is_empty());
            }
        }
        // Nothing happens anywhere: the parts on their own as in a step
        // without actions, side by side.
        debug_assert_eq!(
            self.each().special_until_max.to_bits(),
            self.each()
                .parts
                .iter()
                .map(|s| s.special_until())
                .fold(f64::NEG_INFINITY, f64::max)
                .to_bits()
        );
        let any_changed = self.each().grid_parts.iter().any(|&p| points[p].changed);
        let any_damping = self.any_damping(t0) || self.any_watched(t0);
        let quiet = self.plain
            && !any_changed
            && !any_damping
            && (!interpolated || self.nothing_scheduled(t0, t1));
        if !interpolated {
            self.each_mut().record_grid_step(!quiet);
        }
        if quiet {
            w.points = points;
            self.collect_parts(&mut acc);
            self.apply(&mut acc, &mut tally, steady, stats);
            self.each_mut().acc = acc;
            self.finish_tally(&tally, stats);
            return self.quiet_plain_step(
                step,
                t0,
                t1,
                stages,
                matrix,
                call_controller,
                w,
                steady,
                controller,
                stats,
            );
        }
        self.step_non_quiet(
            step,
            t0,
            t1,
            events,
            interpolated,
            points,
            acc,
            tally,
            stages,
            matrix,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// The error of a quiet step in which the matrix of a part could not be
    /// factorized (`first`). `refresh` factorizes every part before any is
    /// solved, but a part before that one can fail in its solution: solved
    /// part by part, as on threads, the step fails with the error of the first
    /// part that fails in any way.
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn fail_quiet_step<C: ControllerHook>(
        &mut self,
        first: SimError,
        step: u64,
        t0: f64,
        t1: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> SimError {
        let mut points = std::mem::take(&mut w.points);
        points.clear();
        points.resize(self.layout.parts.len(), GridPoint::default());
        let mut acc = std::mem::take(&mut self.each_mut().acc);
        acc.collect = false;
        let (events, interpolated) = (stats.events.len(), self.places_instants());
        let again = self.step_non_quiet(
            step,
            t0,
            t1,
            events,
            interpolated,
            points,
            acc,
            Tally::default(),
            stages,
            matrix,
            call_controller,
            w,
            steady,
            controller,
            stats,
        );
        debug_assert!(again.is_err(), "the factorization that failed succeeds");
        again.err().unwrap_or(first)
    }

    /// Executes a quiet step through `plain_step`, keeping `Each::all_regular_alpha`
    /// and `Crossings::start_valid` synchronized.
    #[allow(clippy::too_many_arguments)]
    fn quiet_plain_step<C: ControllerHook>(
        &mut self,
        step: u64,
        t0: f64,
        t1: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        // A step that fails counts no solution, however its parts are solved.
        let before = stats.counts();
        if matrix.alpha != stages.alpha() {
            if let Err(first) = self.refresh(&mut matrix.lu, stages.alpha(), t0, stats) {
                stats.set_counts(before);
                return Err(self.fail_quiet_step(
                    first,
                    step,
                    t0,
                    t1,
                    stages,
                    matrix,
                    call_controller,
                    w,
                    steady,
                    controller,
                    stats,
                ));
            }
            matrix.alpha = stages.alpha();
        }
        let alpha = stages.alpha();
        let each = self.each_mut();
        if !each.all_regular_alpha {
            for s in &mut each.parts {
                s.alpha = alpha;
            }
            each.all_regular_alpha = true;
        }
        for &p in &each.crossing_parts {
            each.parts[p].crossings.start_valid = false;
        }
        debug_assert!(each.parts.iter().all(|s| s.alpha == alpha));
        debug_assert!(each
            .parts
            .iter()
            .all(|s| s.crossings.is_empty() || !s.crossings.start_valid));
        let t2 = (step + 2) as f64 * self.h;
        self.plain_step(&mut matrix.lu, &stages.regular, t0, t1, t2, w, stats)
            .inspect_err(|_| stats.set_counts(before))?;
        self.each_mut().sync_regular_condition(&matrix.lu);
        let controls_done = if self.each().part_controls_active {
            self.evaluate_part_controls_plain(t1, w, stats)?;
            true
        } else {
            false
        };
        self.end_of_step_inner(
            t1,
            false,
            controls_done,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// Checks steppers in `Each::grid_parts` when no diodes, signal readers,
    /// or watched gaps are active. Returns `None` when nothing changed; when
    /// any stepper acts, applies its grid-point side effects and returns the
    /// populated `points` vector for `step_non_quiet`.
    fn grid_point_steppers_only(&mut self, w: &mut Work, t0: f64) -> Option<Vec<GridPoint>> {
        let interpolated = self.places_instants();
        let h = self.h;
        let Simulator {
            elements,
            layout,
            versions,
            each,
            zones,
            line_zones,
            ..
        } = self;
        let Each {
            parts: states,
            zone_part,
            zone_place,
            grid_parts,
            balance,
            ..
        } = each.as_mut().expect("switching steps part by part");
        let (part_elements, link_elements) = elements.split_at_mut(layout.links_from);
        let counting = balance.counting;
        let slots = &balance.events;
        let mut points: Option<Vec<GridPoint>> = None;
        for &p in grid_parts.iter() {
            let part = &layout.parts[p];
            let s = &mut states[p];
            let tol = if interpolated {
                command_tolerance(h, t0)
            } else {
                time_tolerance(h, t0)
            };
            #[cfg(debug_assertions)]
            super::check_quiet_at_steps(&mut part_elements[part.elements.clone()], t0, tol);
            s.taken.times(t0, tol);
            let mut changed = false;
            let mut actions = std::mem::take(&mut s.actions);
            for &e in &s.steppers {
                if part_elements[e].pre_step_changed(t0, tol, &mut actions) {
                    s.moved.acted.push(e);
                    if !changed {
                        s.acted.fill(false);
                        changed = true;
                    }
                    versions[p].0 += 1;
                    let places = s.acted.len();
                    for z in zones[e] {
                        let place = if zone_part[z as usize] == p as u32
                            || zone_part[z as usize] == ALL_PARTS
                        {
                            zone_place[z as usize] as usize
                        } else {
                            places - 1
                        };
                        s.acted[place] = true;
                    }
                }
            }
            let waiting = |e: usize| part_elements[e].waiting_for_a_zero();
            s.moved.scheduled(t0, tol, waiting);
            if !changed && actions.is_empty() {
                s.actions = actions;
                continue;
            }
            if !changed {
                s.acted.fill(false);
                changed = true;
            }
            let before = counting.then_some(s.stats.events.len());
            for (name, action) in actions.drain(..) {
                push_event(&mut s.stats, t0, &name, action);
            }
            s.actions = actions;
            s.crossings.start_valid = false;
            s.guard.watch(t0, h);
            // Notify elements and link ends in the acted zones (`PartCtx::after_action`).
            let any_zone = s.acted.iter().any(|&a| a);
            let told = |z: u32, acted: &[bool]| {
                if !any_zone {
                    return true;
                }
                let place =
                    if zone_part[z as usize] == p as u32 || zone_part[z as usize] == ALL_PARTS {
                        zone_place[z as usize] as usize
                    } else {
                        acted.len() - 1
                    };
                acted[place]
            };
            let first = part.elements.start;
            for (k, e) in part_elements[part.elements.clone()].iter_mut().enumerate() {
                match line_zones[first + k] {
                    Some([a, b]) => e.after_action_at_ends([told(a, &s.acted), told(b, &s.acted)]),
                    None => e.after_action(),
                }
            }
            for &(l, end) in &s.ends {
                let element = layout.links[l].element;
                if told(zones[element][end], &s.acted) {
                    link_elements[l]
                        .link_ends()
                        .expect("a link")
                        .after_action_end(end);
                }
            }
            s.acted.fill(false);
            s.steady_off = true;
            if let Some(before) = before {
                let events = s.stats.events.len().saturating_sub(before) as u64;
                if events > 0 {
                    use std::sync::atomic::Ordering::Relaxed;
                    let slot = &slots[p].0;
                    slot.store(slot.load(Relaxed) + events, Relaxed);
                }
            }
            let point = GridPoint {
                changed,
                cut: changed,
                fresh: false,
                ..GridPoint::default()
            };
            s.point = point;
            let pts = points.get_or_insert_with(|| {
                let mut v = std::mem::take(&mut w.points);
                v.clear();
                v.resize(layout.parts.len(), GridPoint::default());
                v
            });
            pts[p] = point;
        }
        points
    }

    /// Second half of `step_parts` when at least one part is not quiet.
    #[allow(clippy::too_many_arguments)]
    fn step_non_quiet<C: ControllerHook>(
        &mut self,
        step: u64,
        t0: f64,
        t1: f64,
        events: usize,
        interpolated: bool,
        points: Vec<GridPoint>,
        mut acc: StepAcc,
        tally: Tally,
        stages: &Stages,
        matrix: &mut Matrix,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let parts = self.layout.parts.len();
        // A part in which nothing happens solves the regular stages as in a
        // step without actions, with the currents of the links computed for
        // the whole step at its start: the same arithmetic as below, with
        // the history of the links read once for both ends.
        let quiet: Vec<bool> = (0..parts)
            .map(|p| {
                self.plain
                    && !points[p].changed
                    && !self.damping_of(p, t0)
                    && !self.each().parts[p].guard.watches(t0, self.h)
                    && (!interpolated || self.nothing_scheduled_in(p, t0, t1))
            })
            .collect();
        let times = [
            if stages.regular.len() == 1 {
                t1
            } else {
                t0 + stages.regular[0].time_fraction * (t1 - t0)
            },
            t1,
        ];
        if quiet.iter().any(|&q| q) {
            for k in 0..stages.regular.len() {
                self.port_currents(&stages.regular[k], times[k], &mut w.ahead[k]);
            }
        }
        // Every part that places instants asks for the control signals at
        // the end of the step: they are previewed once for all.
        if interpolated
            && !self.controls.is_empty()
            && !self.each().part_controls_active
            && (0..parts).any(|p| {
                let s = &self.each().parts[p];
                !quiet[p]
                    && !s.signal_readers.is_empty()
                    && (!w.overrides.is_empty() || s.preview_plan.is_none())
            })
        {
            self.controls
                .preview_with_overrides(t1, &mut w.preview, &w.overrides);
            w.preview_time = t1;
        }
        acc.collect = true;
        acc.pending = false;
        self.for_each_part(matrix, w, stages, &mut acc, true, |ctx, sh, links| {
            let p = ctx.p;
            ctx.s.preview_time = f64::NAN;
            ctx.tell_deferred(links);
            let result = if quiet[p] {
                ctx.quiet(sh, links, t0, times)
            } else if interpolated {
                ctx.split(sh, links, step, points[p])
            } else {
                ctx.whole(sh, links, step, points[p])
            };
            match result {
                // The other ends read the step from the next one on.
                Ok(()) => {
                    ctx.end_peaks(sh);
                    links.publish();
                    ctx.evaluate_part_controls(sh, t1, false);
                }
                Err(e) => ctx.s.error = Some(e),
            }
            ctx.tally.part_done();
        });
        self.finish_step(
            step,
            events,
            points,
            acc,
            tally,
            stages,
            matrix,
            false,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// Runs `grid_point` only on parts in `Each::grid_parts`. When the active
    /// set has one part, runs in model order without the pool, or has no
    /// diodes, executes directly on the calling thread without allocating
    /// link views or waking the thread pool.
    fn grid_point_active(
        &mut self,
        matrix: &mut Matrix,
        w: &mut Work,
        stages: &Stages,
        acc: &mut StepAcc,
        points: &mut Vec<GridPoint>,
        t0: f64,
    ) {
        let each = self.each();
        let use_pool = self.pool.is_some() && each.choice.threads > 1;
        let can_direct = each.grid_parts.len() == 1
            || (!use_pool && each.in_order)
            || each
                .grid_parts
                .iter()
                .all(|&p| each.parts[p].diodes.is_empty());
        if !can_direct {
            std::mem::swap(&mut acc.points, points);
            self.for_each_part(matrix, w, stages, acc, false, |ctx, sh, links| {
                if ctx.s.can_grid_point() {
                    match ctx.grid_point(sh, links, t0) {
                        Ok(g) => ctx.s.point = g,
                        Err(e) => ctx.s.error = Some(e),
                    }
                } else {
                    ctx.s.point = GridPoint::default();
                }
                ctx.tally.part_done();
            });
            std::mem::swap(&mut acc.points, points);
            let each = self.each_mut();
            let mut dmax = each.special_until_max;
            for &p in &each.grid_parts {
                dmax = dmax.max(each.parts[p].special_until());
            }
            each.special_until_max = dmax;
            return;
        }
        let interpolated = self.places_instants();
        let Simulator {
            elements,
            layout,
            controls,
            versions,
            each,
            magnitudes,
            outputs,
            boundary_regular,
            zones,
            line_zones,
            labels,
            alpha_regular,
            method,
            h,
            plain,
            peaks,
            diodes,
            detail_timing,
            probe,
            ..
        } = self;
        let Each {
            parts: states,
            end_ports,
            zone_part,
            zone_place,
            peaks_by_part,
            grid_parts,
            special_until_max,
            balance,
            alt_sample_mask,
            alt_scale_mask,
            ..
        } = each.as_mut().expect("switching steps part by part");
        let outputs = outputs.as_ref().expect("a divided circuit");
        let Work {
            x,
            b,
            x_first,
            staged,
            preview,
            preview_time,
            overrides,
            ahead,
            ..
        } = w;
        let shared = Shared {
            layout,
            controls,
            overrides,
            preview,
            preview_time: *preview_time,
            boundary_regular,
            alpha_regular: *alpha_regular,
            together: probe.is_none(),
            magnitudes,
            outputs,
            ahead,
            peaks: *peaks,
            zones,
            line_zones,
            zone_part,
            zone_place,
            end_ports,
            labels,
            stages,
            method: *method,
            h: *h,
            interpolated,
            plain: *plain,
            has_diodes: !diodes.is_empty(),
            peaks_by_part: *peaks_by_part,
            detail_timing: *detail_timing,
            alt_sample_mask: *alt_sample_mask,
            alt_scale_mask: *alt_scale_mask,
        };
        let counting = balance.counting;
        let slots = &balance.events;
        let (part_elements, link_elements) = elements.split_at_mut(layout.links_from);
        let mut links = Ends::Links(link_elements);
        for &p in grid_parts.iter() {
            let part = &layout.parts[p];
            let s = &mut states[p];
            if !s.can_grid_point() {
                continue;
            }
            let before = counting.then_some(s.stats.events.len());
            {
                let mut ctx = PartCtx {
                    p,
                    part,
                    elements: &mut part_elements[part.elements.clone()],
                    lu: &mut matrix.lu.parts[p],
                    version: &mut versions[p],
                    x: &mut x[part.unknowns.clone()],
                    x_first: &mut x_first[part.unknowns.clone()],
                    b: &mut b[part.unknowns.clone()],
                    staged: &mut staged[outputs.staged_of_parts[p].clone()],
                    s: &mut *s,
                    tally: &mut acc.tally,
                };
                match ctx.grid_point(&shared, &mut links, t0) {
                    Ok(g) => {
                        ctx.s.point = g;
                        points[p] = g;
                    }
                    Err(e) => ctx.s.error = Some(e),
                }
                ctx.tally.part_done();
            }
            *special_until_max = (*special_until_max).max(s.special_until());
            if let Some(before) = before {
                let events = s.stats.events.len().saturating_sub(before) as u64;
                if events > 0 {
                    use std::sync::atomic::Ordering::Relaxed;
                    let slot = &slots[p].0;
                    slot.store(slot.load(Relaxed) + events, Relaxed);
                }
            }
            acc.absorb(p, s);
        }
    }

    /// The end of `step_each` after the parts solved the step: what they
    /// did added to the run, the events in order, the peaks, the outputs
    /// and the controls. `events` is the number of events of the run before
    /// the step.
    #[allow(clippy::too_many_arguments)]
    fn finish_step<C: ControllerHook>(
        &mut self,
        step: u64,
        events: usize,
        points: Vec<GridPoint>,
        mut acc: StepAcc,
        mut tally: Tally,
        stages: &Stages,
        matrix: &mut Matrix,
        was_quiet: bool,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let t1 = (step + 1) as f64 * self.h;
        self.apply(&mut acc, &mut tally, steady, stats);
        let failed = acc.failed.take();
        let each = self.each_mut();
        each.acc = acc;
        each.all_regular_alpha = false;
        let mut dmax = each.special_until_max;
        for &p in &each.grid_parts {
            dmax = dmax.max(each.parts[p].special_until());
        }
        each.special_until_max = dmax;
        debug_assert!(each
            .parts
            .iter()
            .enumerate()
            .all(|(p, s)| !s.can_grid_point() || each.grid_parts.binary_search(&p).is_ok()));
        if let Some((_, e)) = failed {
            return Err(e);
        }
        w.points = points;
        self.order_events(stats, events);
        if tally.limit {
            stats.instant_limit_steps += 1;
        }
        if was_quiet {
            let alpha = stages.alpha();
            let each = self.each_mut();
            debug_assert!(each.parts.iter().all(|s| s.alpha == alpha));
            debug_assert!(each
                .parts
                .iter()
                .all(|s| s.crossings.is_empty() || !s.crossings.start_valid));
            each.all_regular_alpha = true;
            matrix.alpha = alpha;
            stats.steps_solved_by_parts += 1;
        } else {
            matrix.alpha = f64::NAN;
        }
        w.ahead_ready = false;
        self.crossings.start_valid = false;
        self.finish_tally(&tally, stats);
        self.each_mut().sync_regular_condition(&matrix.lu);
        if !self.diodes.is_empty() {
            // Each part keeps its own running peaks (`PartState::run_peaks`)
            // for its diode thresholds; `Simulator::peaks` keeps the circuit
            // aggregate.
            let mut peaks = self.peaks;
            peaks = (
                peaks.0.max(tally.counts.peaks.0),
                peaks.1.max(tally.counts.peaks.1),
            );
            let by_part = self.each().peaks_by_part;
            for s in &mut self.each_mut().parts {
                let sp = std::mem::take(&mut s.peaks);
                peaks = (peaks.0.max(sp.0), peaks.1.max(sp.1));
                s.run_peaks = (s.run_peaks.0.max(sp.0), s.run_peaks.1.max(sp.1));
                if by_part {
                    let (v, i) = std::mem::take(&mut s.end_peaks);
                    peaks = (peaks.0.max(v), peaks.1.max(i));
                    s.run_peaks = (s.run_peaks.0.max(v), s.run_peaks.1.max(i));
                }
            }
            let (v, i) = if by_part || self.each().parts.iter().any(|s| s.short_step) {
                (0.0, 0.0)
            } else {
                self.magnitudes(&w.x)
            };
            self.peaks = (peaks.0.max(v), peaks.1.max(i));
        }
        self.place_outputs(w, true);
        self.measure_signals(w);
        let controls_done = if self.each().part_controls_active {
            self.sync_part_controls(t1, stats)?;
            true
        } else {
            false
        };
        self.end_of_step_inner(
            t1,
            tally.split,
            controls_done,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// True when at least one part currently has a zero-crossing function
    /// actively watching for a crossing. Short-circuits in O(1) when
    /// `Each::always_watching` is true.
    fn has_active_crossings(&self) -> bool {
        let each = self.each();
        each.always_watching
            || each
                .crossing_parts
                .iter()
                .any(|&p| each.parts[p].crossings.any_watching(&self.elements))
    }

    /// Whether `step_parts` hands the parts of step `step` over once, each
    /// with its grid point and the rest of its step in one task, rather than
    /// twice: first the grid points, then the rest, in which a part where
    /// nothing happens solves the regular stages from the currents of the
    /// links that the thread of the time loop computed for all parts at
    /// once (`PartCtx::quiet`).
    ///
    /// Once: when no part can be solved as a quiet part, whatever its grid
    /// point (something iterates, or every part reads control signals); on
    /// multiple threads with `grid` switching when at least half of the last
    /// 64 steps had actions (`Each::grid_mostly_active`); and on multiple
    /// threads, when the switching is `interpolated` and at least one part
    /// reads control signals or is actively watching for zero crossings
    /// (`has_active_crossings`). A part in which nothing happens then takes
    /// the step as the others do (`PartCtx::split` or `PartCtx::whole`) and
    /// reads the currents of its own link ends itself, in the same samples at
    /// the same places, so the rows are the same bits either way. On one
    /// thread nothing is handed over, and the currents of the links computed
    /// once for both ends cost less than each end reading its own
    /// (docs/performance.md).
    fn one_call(&self, step: u64, interpolated: bool) -> bool {
        if step == 0 {
            return false;
        }
        if !self.plain {
            return true;
        }
        let each = self.each();
        if !interpolated {
            return self.steps_on_threads() > 1 && each.grid_mostly_active();
        }
        each.all_signal_readers
            || ((each.has_signal_readers || self.has_active_crossings())
                && self.steps_on_threads() > 1)
    }

    /// True when no part has zero crossings to look for, elements that read
    /// control signals, or times of actions within the step from `t0` to
    /// `t1`: a step that is split nowhere.
    fn nothing_scheduled(&self, t0: f64, t1: f64) -> bool {
        let each = self.each();
        if each.always_watching || each.has_signal_readers {
            return false;
        }
        each.scheduled_parts
            .iter()
            .all(|&p| self.nothing_scheduled_in(p, t0, t1))
    }

    /// `nothing_scheduled` for part `p`.
    fn nothing_scheduled_in(&self, p: usize, t0: f64, t1: f64) -> bool {
        let min_part = command_tolerance(self.h, t1);
        let s = &self.each().parts[p];
        !s.crossings.any_watching(&self.elements)
            && s.signal_readers.is_empty()
            && !s.action_times[s.next_action..]
                .iter()
                .take_while(|&&t| t < t1 - min_part)
                .any(|&t| t > s.taken.times_until(t0, min_part))
    }

    /// Adds what the parts of a step counted to the run.
    fn finish_tally(&self, tally: &Tally, stats: &mut RunStats) {
        if !tally.counts.is_empty() {
            self.count(&tally.counts, stats);
        }
        stats.timing.factorize_s += tally.factorize_s;
        stats.solves += tally.solves;
    }

    /// Shortest split part for part `p`, using only that part's own
    /// regular-stage condition estimate.
    #[cfg(test)]
    fn min_part_of(&self, p: usize, t: f64) -> f64 {
        shortest_part(self.each().parts[p].regular_condition, self.h, t)
    }

    /// `Simulator::action_tolerance`, the same for every part.
    fn tolerance_of_actions(&self, t: f64) -> f64 {
        if self.places_instants() {
            command_tolerance(self.h, t)
        } else {
            time_tolerance(self.h, t)
        }
    }

    /// True when any part is in post-sparkover or startup damping at time
    /// `t`, or follows a corner of a source.
    fn any_damping(&self, t: f64) -> bool {
        let each = self.each();
        (each.special_until_max.is_finite() || self.corners.near(t, self.h))
            && (0..each.parts.len()).any(|p| self.damping_of(p, t))
    }

    /// True when any part follows a corner of a source at time `t`.
    fn after_corner_anywhere(&self, t: f64) -> bool {
        self.corners.near(t, self.h)
            && (0..self.each().parts.len()).any(|p| self.after_corner_of(p, t))
    }

    /// True when the step of part `p` from `t` follows a corner of a source
    /// of its circuit (`corners.rs`).
    fn after_corner_of(&self, p: usize, t: f64) -> bool {
        let tol = self.tolerance_of_actions(t);
        self.each().parts[p].corners.before(t, self.h, tol)
    }

    /// True when a part looks for an overshoot in the step from `t` although
    /// nothing happens in it (`Guard::watch`).
    fn any_watched(&self, t: f64) -> bool {
        self.guard.active() && self.each().parts.iter().any(|s| s.guard.watches(t, self.h))
    }

    /// True when the step of part `p` from `t` follows a gap of the part
    /// that sparked over (`Simulator::damping`), an action within a step
    /// (`Simulator::follow`), or a corner of a source.
    fn damping_of(&self, p: usize, t: f64) -> bool {
        t < self.each().parts[p].special_until() - self.tolerance_of_actions(t)
            || self.after_corner_of(p, t)
    }
}

impl PartState {
    /// Until when the part does not take the regular stages everywhere, the
    /// corners of its sources aside.
    fn special_until(&self) -> f64 {
        self.damp_until.max(self.follows.until)
    }
}

impl PartCtx<'_> {
    /// Notes what the part counted up to the end of a step of a chunk, or up
    /// to its failure there; `grid` is what it had counted after the grid
    /// point.
    #[inline]
    fn end_chunk_step(&mut self, grid: StatsMark) {
        // Every field is named, so that a new one does not compile until it
        // is either marked or known to be of no use to a run that fails.
        // The four left out are read by the steps that follow and for the
        // warnings of a completed run; a run that fails has neither.
        let Counts {
            solves,
            factorizations,
            condition,
            regular_condition: _,
            iterations,
            max_iterations,
            overshoots,
            unresolved,
            peaks: _,
            inconclusive: _,
            first_inconclusive: _,
            passed_over: _,
        } = self.tally.counts;
        let mark = ChunkMark {
            grid,
            end: self.s.counted(),
            factorizations,
            solves,
            condition,
            iterations,
            max_iterations,
            overshoots,
            unresolved,
            control_loops: self.s.controls.as_ref().map_or(0, |c| c.loop_iterations()),
        };
        self.s.chunk_marks.push(mark);
    }

    /// Tells the ends that the actions at the grid point touched without a
    /// view of them (`PartState::deferred`).
    fn tell_deferred(&mut self, links: &mut Ends) {
        for n in std::mem::take(&mut self.s.deferred) {
            let (l, end) = self.s.ends[n];
            links.after_action(n, l, end);
        }
    }

    /// Element `i` of the circuit, which lies in the part.
    fn el(&self, i: usize) -> &dyn Element {
        &*self.elements[i - self.part.elements.start]
    }

    fn el_mut(&mut self, i: usize) -> &mut dyn Element {
        &mut *self.elements[i - self.part.elements.start]
    }

    /// The error of the part as an error of the run at time `t`.
    fn error(&self, sh: &Shared, error: PartError, t: f64) -> SimError {
        part_error_in(sh.labels, self.part, self.elements, error, t)
    }

    /// Notes that the matrix of the part changed with element `e`
    /// (`Simulator::touch`).
    fn touch(&mut self, sh: &Shared, e: usize) {
        debug_assert_eq!(sh.layout.part_of(e), Some(self.p));
        self.version.0 += 1;
        self.s.reversals_due = true;
        self.acted_in(sh, e);
    }

    /// Notes that element `e` took a switching action (`Simulator::acted_in`).
    fn acted_in(&mut self, sh: &Shared, e: usize) {
        let places = self.s.acted.len();
        for z in sh.zones[e] {
            self.s.acted[sh.zone_in(self.p, z, places)] = true;
        }
    }

    /// Shortest split part for this part, using only its own regular-stage
    /// condition estimate.
    fn min_part(&self, sh: &Shared, t: f64) -> f64 {
        shortest_part(self.s.regular_condition, sh.h, t)
    }

    /// `Simulator::action_tolerance` for this part.
    fn action_tolerance(&self, sh: &Shared, t: f64) -> f64 {
        if sh.interpolated {
            command_tolerance(sh.h, t)
        } else {
            time_tolerance(sh.h, t)
        }
    }

    /// True when the step of the part from `t` follows a gap of the part
    /// that sparked over (`Simulator::damping`).
    fn damping(&self, sh: &Shared, t: f64) -> bool {
        t < self.s.damp_until - self.action_tolerance(sh, t)
    }

    /// True when this part has no active zero crossings, signal readers, or
    /// scheduled action times within `(t0, t1)`.
    fn nothing_scheduled_self(&self, sh: &Shared, t0: f64, t1: f64) -> bool {
        let min_part = command_tolerance(sh.h, t1);
        let s = &*self.s;
        !s.crossings
            .any_watching_part(self.elements, self.part.elements.start)
            && s.signal_readers.is_empty()
            && !s.action_times[s.next_action..]
                .iter()
                .take_while(|&&t| t < t1 - min_part)
                .any(|&t| t > s.taken.times_until(t0, min_part))
    }

    /// `Simulator::follow` for the part.
    fn follow(&mut self, sh: &Shared, kink: Kink, t: f64) {
        if sh.method == Method::Trapezoidal {
            self.s.follows.follow(kink, t, sh.h);
        }
    }

    /// `Simulator::follows` for the part.
    fn follows(&self, sh: &Shared, t: f64) -> bool {
        self.after_corner(sh, t) || t < self.s.follows.until - self.action_tolerance(sh, t)
    }

    /// `Simulator::damping_of_gap` for the part.
    fn damping_of_gap(&self, sh: &Shared, t: f64) -> bool {
        t < self.s.gap_until - self.action_tolerance(sh, t)
    }

    /// True when the step of the part from `t` follows a corner of a source
    /// of its circuit (`corners.rs`).
    fn after_corner(&self, sh: &Shared, t: f64) -> bool {
        let tol = self.action_tolerance(sh, t);
        self.s.corners.before(t, sh.h, tol)
    }

    /// The stages of the part from `t` (`kind_after`).
    fn kind(
        &self,
        sh: &Shared,
        t: f64,
        after_action: bool,
        opened_at_zero: bool,
        cut: bool,
    ) -> StepKind {
        if self.damping_of_gap(sh, t) || (opened_at_zero && !cut && !self.damping(sh, t)) {
            StepKind::HalfSteps
        } else if opened_at_zero || self.damping(sh, t) {
            StepKind::HalfStepsAfterCut
        } else if after_action {
            // Before the step that follows short parts: the trapezoidal rule
            // would keep, with a change of sign at every step, what one step
            // of 2S-DIRK leaves of a current that is cut here.
            StepKind::AfterEvent
        } else if self.follows(sh, t) {
            StepKind::AfterCorner
        } else if self.s.guard.follows(t, sh.h) {
            StepKind::Graded
        } else {
            StepKind::Regular
        }
    }

    /// The time step `step` of the part with switching at grid points.
    fn whole(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        step: u64,
        point: GridPoint,
    ) -> Result<(), SimError> {
        let t0 = step as f64 * sh.h;
        let t1 = (step + 1) as f64 * sh.h;
        let kind = self.kind(sh, t0, point.changed, point.opened_at_zero, point.cut);
        if self.s.guard.ladder.is_some() {
            return self.parts_of_step(sh, links, step, point, First::default(), false);
        }
        let whole = sh.stages.of(kind);
        let dirty = point.changed && !point.fresh;
        self.matrix(sh, links, whole[0].alpha, dirty, t0)?;
        self.note_segments(sh, kind);
        if !self.s.guard.looks(kind, t0, sh.h, 1.0) {
            self.attempt(sh, links, whole, t0, t1, t1, false, false, None)?;
            return Ok(());
        }
        let mut start = std::mem::take(&mut self.s.x_start);
        start.clear();
        start.extend_from_slice(self.x);
        self.attempt_guarded(
            sh,
            links,
            &sh.stages.part(kind, 1.0),
            Some(kind),
            (t0, t1, t1),
            false,
            false,
            None,
            (&mut false, &start),
        )?;
        let overshot = std::mem::take(&mut self.s.guard.divide);
        if overshot {
            self.x.copy_from_slice(&start);
        }
        self.s.x_start = start;
        if overshot {
            self.parts_of_step(sh, links, step, point, First::default(), true)?;
        }
        Ok(())
    }

    /// Makes the factors of the part those of `alpha` and its present
    /// states (`set_matrix`).
    fn matrix(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        alpha: f64,
        dirty: bool,
        t: f64,
    ) -> Result<(), SimError> {
        if dirty || self.s.alpha != alpha {
            self.use_alpha(sh, alpha)?;
            self.refresh(sh, links, alpha, t)?;
        }
        Ok(())
    }

    /// `use_alpha` for the elements of the part.
    fn use_alpha(&mut self, sh: &Shared, alpha: f64) -> Result<(), SimError> {
        if sh.stages.alphas().contains(&alpha) {
            return Ok(());
        }
        for e in self.elements.iter_mut() {
            e.prepare_alpha(alpha)
                .map_err(|detail| SimError::IllConditioned {
                    component: e.name().to_string(),
                    detail,
                })?;
        }
        Ok(())
    }

    /// Makes the factors of the part for `alpha` those of its present
    /// states, and the ones in use (`refresh`).
    fn refresh(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        alpha: f64,
        t: f64,
    ) -> Result<(), SimError> {
        let started = Stopwatch::start();
        let s = &mut *self.s;
        let other = alpha != sh.alpha_regular && !sh.layout.links.is_empty();
        if other && s.boundary_other.0 != alpha {
            let ends = &s.ends;
            let links = &*links;
            let mut entries = std::mem::take(&mut s.boundary_other.1);
            sh.layout.boundary_of_part_into(
                self.p,
                |l, m| {
                    let n = ends
                        .iter()
                        .position(|&(k, _)| k == l)
                        .expect("an end of the part");
                    links.stamp(n, l, alpha, m);
                },
                &mut entries,
                &mut s.boundary_scratch,
            );
            s.boundary_other = (alpha, entries);
        }
        let mut run = PartRun {
            part: self.part,
            elements: self.elements,
            lu: self.lu,
            version: &mut self.version.0,
            boundary: if other {
                &s.boundary_other.1
            } else {
                &sh.boundary_regular[self.p]
            },
            alpha_regular: sh.alpha_regular,
            ports: &s.ports,
            index: self.p,
            together: sh.together,
        };
        let result = run.refresh(alpha, t, &mut self.tally.counts);
        // As in `set_matrix`, only when the part has the factors.
        if result.is_ok() {
            s.alpha = alpha;
        }
        self.tally.factorize_s += started.elapsed_s();
        result.map_err(|e| self.error(sh, e, t))
    }

    /// Writes the currents of the link ends of the part for `stage` into
    /// `PartState::port_b`.
    fn port_currents(&mut self, sh: &Shared, links: &mut Ends, stage: &Stage) {
        let s = &mut *self.s;
        for (n, &(l, end)) in s.ends.iter().enumerate() {
            let ports = &sh.end_ports[l][end];
            let values = &mut s.link_values[..sh.layout.links[l].ports.len()];
            for &k in ports {
                values[k] = 0.0;
            }
            links.rhs(n, l, end, stage, values);
            let first = s.end_slots[n];
            for (j, &k) in ports.iter().enumerate() {
                s.port_b[first + j] = values[k];
            }
        }
    }

    /// Advances the link ends of the part over `stage` with the solution
    /// `x` of the part.
    fn advance_ends(
        s: &mut PartState,
        sh: &Shared,
        links: &mut Ends,
        first_unknown: usize,
        stage: &Stage,
        x: &[f64],
    ) {
        for (n, &(l, end)) in s.ends.iter().enumerate() {
            let link = &sh.layout.links[l];
            let values = &mut s.link_values[..link.ports.len()];
            for &k in &sh.end_ports[l][end] {
                values[k] = x[link.ports[k] - first_unknown];
            }
            links.advance(n, l, end, stage, values);
        }
    }

    /// Advances the elements of the part and its link ends over `stage`
    /// with the solution of the part.
    fn advance(&mut self, sh: &Shared, links: &mut Ends, stage: &Stage) {
        for e in self.elements.iter_mut() {
            e.advance(stage, self.x);
        }
        Self::advance_ends(self.s, sh, links, self.part.unknowns.start, stage, self.x);
    }

    /// The regular stages of the part, in which nothing happens, solved as
    /// in a step without actions (`PartGroup::run`) with the currents of
    /// the links in `Shared::ahead`; then its link ends are advanced.
    fn quiet(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t0: f64,
        times: [f64; 2],
    ) -> Result<(), SimError> {
        let stages = sh.stages;
        let alpha = stages.alpha();
        self.matrix(sh, links, alpha, false, t0)?;
        let plain = Plain {
            stages: &stages.regular,
            times,
            port_b: [&sh.ahead[0], &sh.ahead[1]],
            boundary: sh.boundary_regular,
            alpha_regular: sh.alpha_regular,
            together: sh.together,
            outputs: sh.outputs,
            magnitudes: sh.has_diodes.then_some(sh.magnitudes),
        };
        let p = self.p;
        let mut group = PartGroup {
            first_part: p,
            parts: std::slice::from_ref(self.part),
            elements: self.elements,
            lu: std::slice::from_mut(self.lu),
            versions: std::slice::from_mut(self.version),
            b: self.b,
            x_first: self.x_first,
            x: self.x,
            staged: self.staged,
            part_peaks: &mut [],
            counts: Counts::default(),
            error: None,
        };
        group.run(&plain);
        let (counts, error) = (group.counts, group.error);
        self.tally.counts.merge(&counts);
        if let Some((_, e, t)) = error {
            return Err(self.error(sh, e, t));
        }
        self.tally.part_solves += stages.regular.len() as u64;
        let count = stages.regular.len();
        self.s.crossings.start_valid = false;
        let first = self.part.unknowns.start;
        for (k, stage) in stages.regular.iter().enumerate() {
            let x: &[f64] = if k + 1 == count { self.x } else { self.x_first };
            Self::advance_ends(self.s, sh, links, first, stage, x);
        }
        Ok(())
    }

    /// `Element::begin_part` for the elements of the part and its link
    /// ends.
    fn begin_part(&mut self, links: &mut Ends, ta: f64, te: f64, at_grid_point: bool) {
        for e in self.elements.iter_mut() {
            e.begin_part(ta, te, at_grid_point);
        }
        for (n, &(l, end)) in self.s.ends.iter().enumerate() {
            links.begin_part(n, l, end, ta, te, at_grid_point);
        }
    }

    /// `Element::after_action` for the elements of the part and its link
    /// ends. The lines among them are told at the ends in the zones noted
    /// for the action (`Simulator::after_action_all`).
    fn after_action(&mut self, sh: &Shared, links: &mut Ends) {
        let acted = &self.s.acted;
        let any = acted.iter().any(|&a| a);
        let p = self.p;
        let told = |z: u32| {
            // The zones asked about are those of the part.
            debug_assert!(
                sh.zone_part[z as usize] == p as u32 || sh.zone_part[z as usize] == ALL_PARTS
            );
            !any || acted[sh.zone_in(p, z, acted.len())]
        };
        let first = self.part.elements.start;
        for (k, e) in self.elements.iter_mut().enumerate() {
            match sh.line_zones[first + k] {
                Some([a, b]) => e.after_action_at_ends([told(a), told(b)]),
                None => e.after_action(),
            }
        }
        for n in 0..self.s.ends.len() {
            let (l, end) = self.s.ends[n];
            let element = sh.layout.links[l].element;
            // Without a view at the grid point (`Each::grid_links`) the end is
            // told later.
            if told(sh.zones[element][end]) && !links.after_action(n, l, end) {
                self.s.deferred.push(n);
            }
        }
        self.s.acted.fill(false);
    }

    /// `Element::save` (or with `restore`, `Element::restore`) for the
    /// elements of the part and its link ends.
    fn save(&mut self, links: &mut Ends, restore: bool) {
        for e in self.elements.iter_mut() {
            if restore {
                e.restore();
            } else {
                e.save();
            }
        }
        for (n, &(l, end)) in self.s.ends.iter().enumerate() {
            links.save(n, l, end, restore);
        }
    }

    /// The largest voltage and current of the solution of the part at the
    /// end of the step (`PartState::end_peaks`), when there are diodes; none
    /// after a step that was solved in short parts (`Guard::short_parts`).
    fn end_peaks(&mut self, sh: &Shared) {
        self.s.short_step = std::mem::take(&mut self.s.guard.short_parts);
        if self.s.short_step {
            self.s.end_peaks = (0.0, 0.0);
        } else if sh.has_diodes {
            self.s.end_peaks = self.magnitudes(sh);
        }
    }

    /// Thresholds of the diode states of the part (`tolerance`): its own
    /// solution and factors, and the peaks of this part up to the start of
    /// the step and within it. `x` and `b` are those of the last solution.
    fn tolerance(&self, sh: &Shared) -> Tolerance {
        self.tolerance_from(sh, self.magnitudes(sh))
    }

    /// The largest voltage and current of the solution of the part.
    fn magnitudes(&self, sh: &Shared) -> (f64, f64) {
        let x: &[f64] = self.x;
        let m = &sh.magnitudes[self.p];
        let elements: &[Box<dyn Element>] = self.elements;
        peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
            elements[e].conduction_current(x)
        })
    }

    /// `tolerance` where the `magnitudes` are known.
    fn tolerance_from(&self, sh: &Shared, largest: (f64, f64)) -> Tolerance {
        let wide = self.tolerance_with(sh, largest, self.lu.condition_estimate());
        if wide.rounding == 0.0 {
            return wide;
        }
        let boundary = |alpha: f64| {
            if alpha == sh.alpha_regular || sh.layout.links.is_empty() {
                Some(&sh.boundary_regular[self.p][..])
            } else {
                let (of, entries) = &self.s.boundary_other;
                (*of == alpha).then_some(&entries[..])
            }
        };
        let measured = super::switching::rounding_of_held(
            self.part,
            self.lu,
            self.elements,
            &self.s.diodes,
            boundary,
            (self.b, self.x),
            &wide,
        );
        super::switching::narrowed(wide, measured)
    }

    /// `tolerance` with a condition estimate of its own.
    fn tolerance_with(&self, sh: &Shared, (v, i): (f64, f64), condition: f64) -> Tolerance {
        let own = self.s.peaks;
        let base = if sh.peaks_by_part {
            self.s.run_peaks
        } else {
            sh.peaks
        };
        let peaks = (base.0.max(own.0), base.1.max(own.1));
        super::switching::tolerance_of(v, i, peaks, condition)
    }

    /// True when the solution of the part contradicts the state of element
    /// `e` (`Simulator::inconsistent`).
    fn inconsistent(&self, e: usize, tol: &Tolerance) -> bool {
        self.el(e).inconsistent(self.x, tol)
    }

    /// The diode states of the part.
    fn diode_states(&mut self) -> Vec<i8> {
        let mut v = self.s.spare_states.pop().unwrap_or_default();
        v.clear();
        v.extend(self.s.diodes.iter().map(|&i| {
            let e = self.el(i);
            if e.conducting().unwrap_or(false) {
                e.direction()
            } else {
                0
            }
        }));
        v
    }

    /// Gives a vector of `diode_states` back.
    fn give_states(&mut self, v: Vec<i8>) {
        self.s.spare_states.push(v);
    }

    /// An empty vector of indices, to give back with `give_indices`.
    fn indices(&mut self) -> Vec<usize> {
        let mut v = self.s.spare_indices.pop().unwrap_or_default();
        v.clear();
        v
    }

    fn give_indices(&mut self, v: Vec<usize>) {
        self.s.spare_indices.push(v);
    }

    /// The currents of the diodes of the part just before the present
    /// instant (`Simulator::diode_currents`).
    fn diode_currents(&mut self) -> Vec<f64> {
        let mut v = self.s.spare_currents.pop().unwrap_or_default();
        v.clear();
        v.extend(self.s.diodes.iter().map(|&i| self.el(i).last_current()));
        v
    }

    fn give_currents(&mut self, v: Vec<f64>) {
        self.s.spare_currents.push(v);
    }

    /// Solves `stages` of the part from `ta` to `te` (`attempt_located`):
    /// with `locate`, its zero crossings are placed; the earliest fraction
    /// is returned, and the part is not advanced over its last stage when
    /// that lies before `stop_before`. The outputs of the part are taken
    /// when `te` is the end `t1` of the step.
    #[allow(clippy::too_many_arguments)]
    fn attempt(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        stages: &[Stage],
        ta: f64,
        te: f64,
        t1: f64,
        locate: bool,
        start_known: bool,
        stop_before: Option<f64>,
    ) -> Result<Option<f64>, SimError> {
        let first = self.part.elements.start;
        let locate = locate && self.s.crossings.any_watching_part(self.elements, first);
        let mut found = None;
        let (mut fractions, mut before_last) = ([0.0; 2], 0);
        let looks = self.s.look != Look::Nothing;
        if locate {
            self.s.located.clear();
            let crossings = &mut self.s.crossings;
            if start_known && !crossings.start_valid {
                crossings.evaluate_part(self.elements, first, self.x, None, At::Start);
            }
        } else {
            self.s.crossings.start_valid = false;
        }
        for (k, stage) in stages.iter().enumerate() {
            let last = k + 1 == stages.len();
            let t = if last {
                te
            } else {
                ta + stage.time_fraction * (te - ta)
            };
            self.port_currents(sh, links, stage);
            {
                let s = &mut *self.s;
                let other = stage.alpha != sh.alpha_regular && !sh.layout.links.is_empty();
                let mut run = PartRun {
                    part: self.part,
                    elements: self.elements,
                    lu: self.lu,
                    version: &mut self.version.0,
                    boundary: if other && s.boundary_other.0 == stage.alpha {
                        &s.boundary_other.1
                    } else {
                        &sh.boundary_regular[self.p]
                    },
                    alpha_regular: sh.alpha_regular,
                    ports: &s.ports,
                    index: self.p,
                    together: sh.together,
                };
                self.tally.part_solves += 1;
                let result = run.stage(stage, t, &s.port_b, self.b, self.x, &mut self.tally.counts);
                if let Err(e) = result {
                    return Err(self.error(sh, e, t));
                }
            }
            if locate && !last {
                let at = [At::Stage, At::Second][k];
                self.s
                    .crossings
                    .evaluate_part(self.elements, first, self.x, None, at);
                if self.s.crossings.near_action {
                    self.s.crossings.note_conducting(self.elements, first);
                }
                if start_known && self.s.crossings.turned(at) || self.s.crossings.against(at) {
                    let tol = self.tolerance(sh);
                    self.s
                        .crossings
                        .evaluate_part(self.elements, first, self.x, Some(&tol), at);
                }
                fractions[k] = stage.time_fraction;
                before_last = k + 1;
            }
            if !last {
                if looks {
                    self.look_at(sh, stage, (k == 0, false), (0.0, 0.0), &mut None);
                }
            } else {
                // See `Simulator::attempt_located`.
                let watches = !self.s.diodes.is_empty() && !stage.is_initial();
                let (mut largest, mut tol) = ((0.0, 0.0), None);
                if watches || locate || looks {
                    largest = self.magnitudes(sh);
                }
                if looks && self.look_at(sh, stage, (k == 0, true), largest, &mut tol) {
                    return Ok(None);
                }
                if locate {
                    let tol = tol.unwrap_or_else(|| self.tolerance_from(sh, largest));
                    let s = &mut *self.s;
                    s.crossings
                        .evaluate_part(self.elements, first, self.x, Some(&tol), At::End);
                    s.crossings
                        .locate(start_known, &fractions[..before_last], &mut s.located);
                    if let Some(share) = s.row_share {
                        let wide = (te - ta) / share;
                        let sooner = !start_known && wide < SAFE_PART * sh.h;
                        super::split::within_part(share, sooner, &mut s.located);
                    }
                    if s.guard.excess {
                        let (crossings, elements) = (&s.crossings, &*self.elements);
                        s.located.retain(|l| {
                            elements[crossings.function(l.0).0 - first].always_watching_events()
                        });
                    }
                    found = s.located.iter().map(|l| l.1).reduce(f64::min);
                    if let (Some(theta), Some(limit)) = (found, stop_before) {
                        if theta < limit {
                            return Ok(found);
                        }
                    }
                    self.s.crossings.accept();
                }
                if te == t1 {
                    self.record(sh, t, stage);
                }
                if watches && !self.s.guard.short_parts {
                    let (v, i) = largest;
                    let peaks = &mut self.s.peaks;
                    *peaks = (peaks.0.max(v), peaks.1.max(i));
                }
            }
            self.advance(sh, links, stage);
        }
        Ok(found)
    }

    /// `Simulator::look_at` for the solution of the part.
    #[inline(never)]
    fn look_at(
        &mut self,
        sh: &Shared,
        stage: &Stage,
        (first, last): (bool, bool),
        largest: (f64, f64),
        tol: &mut Option<Tolerance>,
    ) -> bool {
        let looks = matches!(self.s.look, Look::Overshoot | Look::Trial);
        let zero = self.part.elements.start;
        if !last {
            if first && looks {
                let elements = &self.elements;
                self.s.guard.begin(
                    |i, give| elements[i - zero].starts(give),
                    |i| elements[i - zero].curve(),
                );
            } else if self.s.look == Look::Overshoot {
                let elements = &self.elements;
                self.s.guard.pass(|i| elements[i - zero].curve());
            }
            return false;
        }
        if first {
            self.s.guard.one_stage();
        }
        let (mut moved_on, mut contradicted) = (false, false);
        let looks = looks && stage.c != 0.0 && !stage.is_initial();
        if looks {
            moved_on = self.s.guard.moved_on(|i| self.el(i).curve());
            contradicted = self.s.guard.has_diodes() && {
                let tol = tol.insert(self.tolerance_from(sh, largest));
                let bad = |&e: &usize| self.inconsistent(e, tol);
                self.s.diodes.iter().any(bad)
            };
        }
        let (elements, x, s) = (&*self.elements, &*self.x, &mut *self.s);
        let guard = &mut s.guard;
        let states = |i: usize, give: &mut dyn FnMut(State)| {
            elements[i - zero].states(stage, x, give);
        };
        let mut overshot = false;
        if moved_on || contradicted || looks && guard.has_passed() {
            overshot = guard.overshoots(stage, states, moved_on, contradicted);
        } else if looks {
            guard.keep_largest(|i, give| elements[i - zero].starts(give));
        }
        s.overshot = match s.look {
            Look::Nothing => false,
            Look::Overshoot => overshot,
            Look::Trial => {
                guard.tried = overshot;
                true
            }
            Look::Rest => guard.rests(stage, states),
            Look::Error => guard.too_long(stage, states, |i| elements[i - zero].curve()),
        };
        s.overshot
    }

    /// `Simulator::note_segments` for the part.
    fn note_segments(&mut self, sh: &Shared, kind: StepKind) {
        let three = kind == StepKind::AfterCorner;
        self.s.guard.three_stages = three;
        if three
            || kind == StepKind::Graded
            || (kind == StepKind::Regular && sh.method == Method::Trapezoidal)
        {
            let first = self.part.elements.start;
            let elements = &self.elements;
            self.s.guard.note_segments(|i| elements[i - first].curve());
        }
    }

    /// `Simulator::attempt_guarded` for the part; `t1` is the end of the
    /// step.
    #[allow(clippy::too_many_arguments)]
    fn attempt_guarded(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        part: &super::stages::Part,
        kind: Option<StepKind>,
        (ta, te, t1): (f64, f64, f64),
        locate: bool,
        start_known: bool,
        stop_before: Option<f64>,
        (saved, start): (&mut bool, &[f64]),
    ) -> Result<Option<f64>, SimError> {
        let hidden = kind.is_some_and(|k| k.hides_overshoot(sh.method));
        // Only the first stage of a step may move nothing that the stages read.
        let (_, before) = part.stages().split_last().expect("a step has stages");
        let moves = hidden || self.s.stage_history || before.iter().any(|s| s.commit);
        if kind.is_some() && moves && !*saved {
            self.save(links, false);
            *saved = true;
        }
        self.s.look = match kind {
            Some(_) if hidden => Look::Rest,
            Some(_) => Look::Overshoot,
            None => Look::Nothing,
        };
        let fraction = sh.stages.fraction(ta, te);
        let attempt = |ctx: &mut Self, links: &mut Ends, part: &super::stages::Part, again| {
            if again {
                ctx.save(links, true);
                if !start.is_empty() {
                    ctx.x.copy_from_slice(start);
                }
                if fraction < 1.0 || ctx.s.stage_history {
                    ctx.begin_part(links, ta, te, te == t1);
                }
                ctx.matrix(sh, links, part.alpha(), false, ta)?;
            }
            ctx.attempt(
                sh,
                links,
                part.stages(),
                ta,
                te,
                t1,
                locate,
                start_known,
                stop_before,
            )
        };
        let found = attempt(self, links, part, false);
        self.s.look = Look::Nothing;
        let found = found?;
        if !std::mem::take(&mut self.s.overshot) {
            return Ok(found);
        }
        if !*saved {
            // The first stage has moved nothing that the stages read.
            self.save(links, false);
            *saved = true;
        }
        if hidden {
            self.s.look = Look::Trial;
            let graded = sh.stages.part(StepKind::Graded, fraction);
            let tried = attempt(self, links, &graded, true);
            self.s.look = Look::Nothing;
            self.s.overshot = false;
            if let Err(e) = tried {
                let stays = sh.method == Method::Trapezoidal && e.of_trial();
                if !stays || !self.lu.forget_refusal() {
                    return Err(e);
                }
                self.s.alpha = f64::NAN;
                self.s.guard.tried = false;
                let message = e.to_diagnostic().message;
                let passed_over = &mut self.tally.counts.passed_over;
                passed_over.add(WentOn::Unchecked, ta, &message);
            }
            if !self.s.guard.tried {
                return attempt(self, links, part, true);
            }
        }
        self.save(links, true);
        self.s.guard.solve_again(ta, sh.h);
        Ok(None)
    }

    /// `Simulator::attempt_short` for the part.
    #[allow(clippy::too_many_arguments)]
    fn attempt_short(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        stages: &[Stage],
        ladder: &mut Ladder,
        (ta, te, t1): (f64, f64, f64),
        locate: bool,
        start_known: bool,
        stop_before: f64,
    ) -> Result<Option<Option<f64>>, SimError> {
        let length = te - ta;
        self.s.guard.short_part(ta, length, ladder);
        self.s.guard.ends_step = te == t1;
        self.s.look = Look::Error;
        let stop = Some(stop_before);
        let found = self.attempt(sh, links, stages, ta, te, t1, locate, start_known, stop);
        self.s.look = Look::Nothing;
        let found = found?;
        if std::mem::take(&mut self.s.overshot) {
            self.save(links, true);
            ladder.shorten(length);
            return Ok(None);
        }
        ladder.taken(length, self.s.guard.error);
        Ok(Some(found))
    }

    /// The outputs and measured quantities of the part from its solution
    /// of `stage` at the end of the step, before it is advanced.
    fn record(&mut self, sh: &Shared, t: f64, stage: &Stage) {
        let x: &[f64] = self.x;
        let elements: &[Box<dyn Element>] = self.elements;
        for owned in &sh.outputs.of_parts[self.p] {
            self.staged[owned.staged] = eval_terms(&owned.terms, x, |e, k| {
                let i = elements[e].current(k, t, stage, x);
                match self.s.row_share {
                    Some(share) => elements[e].share_of_current(k, i, share),
                    None => i,
                }
            });
        }
    }

    /// The switching actions of the part at the grid point `t0`
    /// (`grid_point`).
    fn grid_point(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t0: f64,
    ) -> Result<GridPoint, SimError> {
        let mut changed = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.s.acted.fill(false);
        let mut opened_at_zero = false;
        let mut opened = false;
        self.s.guard.excess = false;
        let mut fresh = false;
        self.extend_damping(sh, t0);
        let start = self.diode_states();
        let start_current = self.diode_currents();
        let mut reversed = self.indices();
        let mut sparked = false;
        let mut left = false;
        if !start.is_empty() {
            // The factors the step before left.
            let tol = self.tolerance(sh);
            let watch = self.s.rounding_watch || tol.rounding != 0.0;
            self.s.rounding_watch = tol.rounding != 0.0;
            let mut bad = self.indices();
            for k in 0..start.len() {
                let e = self.s.diodes[k];
                if watch {
                    let x: &[f64] = self.x;
                    self.elements[e - self.part.elements.start].note_rounding_hold(t0, x, &tol);
                }
                if self.inconsistent(e, &tol) {
                    sparked |= self.is_open_gap(k);
                    bad.push(k);
                }
            }
            // See `Simulator::grid_point`.
            left = gaps_last(&mut bad, |k| self.sparkover_instant(k));
            for &k in &bad {
                if start[k] == 0 {
                    self.s.guard.excess = !sh.interpolated;
                } else {
                    reversed.push(k);
                }
                let e = self.s.diodes[k];
                self.el_mut(e).flip();
                self.touch(sh, e);
                changed = true;
            }
            self.give_indices(bad);
        }
        let tol = self.action_tolerance(sh, t0);
        let mut actions = std::mem::take(&mut self.s.actions);
        let (elements, first) = (&*self.elements, self.part.elements.start);
        let watching = |e: usize| elements[e - first].watching_events();
        self.s.guard.wait(watching);
        let mut cut = self.pre_step(sh, t0, tol, &mut actions);
        let mut acted = cut;
        for (name, action) in actions.drain(..) {
            acted = true;
            push_event(&mut self.s.stats, t0, &name, action);
        }
        self.s.actions = actions;
        let (switched, value_changed, restamped) = self.read_signals(sh, t0);
        self.s.restamped += u64::from(restamped);
        acted |= switched || restamped;
        changed |= acted;
        cut |= switched || restamped;
        if acted {
            self.s.guard.acted(t0);
        }
        if changed || value_changed {
            self.s.crossings.start_valid = false;
        } else {
            self.s
                .crossings
                .invalidate_if_newly_watching_part(self.elements, self.part.elements.start);
        }
        if changed {
            self.after_action(sh, links);
            self.s.steady_off = true;
            self.s.guard.watch(t0, sh.h);
        }
        if changed && !start.is_empty() {
            self.s.instant.moves_on();
            self.s.instant.left = left;
            self.s.instant.jumps = acted || sparked;
            self.settle(sh, links, &sh.stages.probe, t0)?;
            fresh = true;
            self.diode_events(sh, t0, &start, &start_current);
            self.s.instant_time = t0;
            self.s.instant_states.clone_from(&start);
            let now = self.diode_states();
            opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            opened = super::split::opened(&start, &now);
            cut |= overshoot::closed(&start, &now);
            self.give_states(now);
        }
        self.give_states(start);
        self.give_currents(start_current);
        self.give_indices(reversed);
        if changed {
            cut &= sh.interpolated || !self.s.guard.late(t0, opened_at_zero);
        }
        Ok(GridPoint {
            changed,
            opened_at_zero,
            opened,
            cut,
            fresh,
        })
    }

    /// `pre_step` for the elements of the part that can act at grid points.
    fn pre_step(
        &mut self,
        sh: &Shared,
        t: f64,
        tol: f64,
        actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        #[cfg(debug_assertions)]
        super::check_quiet_at_steps(self.elements, t, tol);
        let mut any = false;
        self.s.taken.times(t, tol);
        let steppers = std::mem::take(&mut self.s.steppers);
        for &e in &steppers {
            if self.el_mut(e).pre_step_changed(t, tol, actions) {
                self.touch(sh, e);
                self.s.moved.acted.push(e);
                self.s.guard.acts(e);
                any = true;
            }
        }
        self.s.steppers = steppers;
        let (elements, first) = (&*self.elements, self.part.elements.start);
        let waiting = |e: usize| elements[e - first].waiting_for_a_zero();
        self.s.moved.scheduled(t, tol, waiting);
        any
    }

    /// Evaluates this part's independent `PartControls` at grid point `t1`
    /// using only this part's staged outputs and advanced element signals.
    fn evaluate_part_controls(&mut self, sh: &Shared, t1: f64, in_one_call: bool) {
        let s = &mut *self.s;
        let Some(pc) = s.controls.as_mut() else {
            return;
        };
        if pc.is_empty() {
            return;
        }
        for (dst, src) in s.meas_buf.iter_mut().zip(&s.meas_sources) {
            *dst = match *src {
                PartMeasSource::Staged(idx) => self.staged[idx],
                PartMeasSource::ElementSignal(el, sig) => self.elements[el].signal(sig),
            };
        }
        let started = sh.detail_timing.then(Stopwatch::start);
        let res = pc.evaluate(t1, &s.meas_buf);
        if let Some(started) = started {
            let elapsed = started.elapsed_s();
            if in_one_call {
                s.rest_control_s += elapsed;
            } else {
                s.control_s += elapsed;
            }
        }
        if let Err(err) = res {
            if in_one_call {
                s.rest_control_error = Some(err);
            } else {
                s.control_error = Some(err);
            }
        }
    }

    /// `read_signals` for the elements of the part.
    fn read_signals(&mut self, sh: &Shared, t: f64) -> (bool, bool, bool) {
        let (mut switched, mut value_changed, mut restamped) = (false, false, false);
        let readers = std::mem::take(&mut self.s.signal_readers);
        let controls = self.s.controls.take();
        let signals: &[f64] = match controls.as_ref() {
            Some(pc) => pc.values(),
            None => &sh.controls.values,
        };
        let widened = self.s.moved.widened(command_tolerance(sh.h, t));
        for &i in &readers {
            let e = self.el_mut(i);
            let response = e.read_signals(signals);
            let switches = response.switches();
            if widened && (switches || e.waiting_for_a_zero()) {
                self.s.moved.switched_at_grid(i, t, switches);
            } else if switches {
                self.s.moved.acted_here(i, t);
            }
            let e = self.el_mut(i);
            match response {
                SignalResponse::Unchanged => {}
                SignalResponse::ValueChanged => value_changed = true,
                SignalResponse::Restamped => {
                    value_changed = true;
                    restamped = true;
                    self.touch(sh, i);
                }
                SignalResponse::Fired => {
                    switched = true;
                    self.acted_in(sh, i);
                }
                SignalResponse::Switched(action) => {
                    switched = true;
                    let name = e.name().to_string();
                    push_event(&mut self.s.stats, t, &name, action);
                    self.touch(sh, i);
                }
            }
        }
        self.s.controls = controls;
        self.s.signal_readers = readers;
        self.s.moved.signals_read(t);
        (switched, value_changed, restamped)
    }

    /// `extend_damping` for the gaps of the part.
    fn extend_damping(&mut self, sh: &Shared, t0: f64) {
        if self.s.damp_watch.is_empty() {
            return;
        }
        let damping = self.damping(sh, t0);
        let mut extend = false;
        let mut watch = std::mem::take(&mut self.s.damp_watch);
        let mut capped = std::mem::take(&mut self.s.capped);
        watch.retain_mut(|w| {
            let e = self.el(w.element);
            if e.conducting() != Some(true) {
                return false;
            }
            let v = e.gap_voltage(self.x);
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
        self.s.damp_watch = watch;
        self.s.capped = capped;
        if extend {
            self.damp(sh, Damping::Falling, t0, t0 + sh.h);
        }
    }

    /// `Simulator::sparkover_instant` for diode `k` of the part.
    fn sparkover_instant(&self, k: usize) -> Option<f64> {
        self.el(self.s.diodes[k]).sparkover_instant(self.x)
    }

    /// `Simulator::is_open_gap` for diode `k` of the part.
    fn is_open_gap(&self, k: usize) -> bool {
        let e = self.el(self.s.diodes[k]);
        e.damps_after_closing() && e.conducting() == Some(false)
    }

    /// `settle` for the diodes of the part.
    fn settle(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
    ) -> Result<(), SimError> {
        let again = std::mem::take(&mut self.s.instant.again);
        let left = std::mem::take(&mut self.s.instant.left);
        let place = if again || left { 0.0 } else { 1.0 };
        let start = self.diode_states();
        let lit = self.lit(sh);
        let mut trial = *probe;
        if !lit.is_empty() {
            trial = self.before_next_command(sh, probe, t);
        }
        let mut settled = Ok(false);
        while trial.alpha != probe.alpha {
            settled = self
                .use_alpha(sh, trial.alpha)
                .and_then(|()| self.settle_with(sh, links, &trial, t, place, true));
            if !matches!(&settled, Err(e) if e.is_refusal()) {
                break;
            }
            // See `Simulator::settle`.
            self.return_to(sh, &start);
            trial = longer_trial(&trial, probe);
            self.use_alpha(sh, trial.alpha)?;
        }
        if trial.alpha == probe.alpha {
            settled = self.settle_with(sh, links, probe, t, place, true);
        }
        let probe = &trial;
        let waited = match settled {
            Ok(waited) => waited,
            Err(e) if self.has_gap() => {
                // See `Simulator::settle`.
                self.return_to(sh, &start);
                let waited = self.settle_with(sh, links, probe, t, place, false)?;
                if (0..start.len()).any(|k| start[k] == 0 && self.is_sparked_gap(k)) {
                    let message = e.to_diagnostic().message;
                    let passed_over = &mut self.tally.counts.passed_over;
                    passed_over.add(WentOn::AtOnce, t, &message);
                }
                waited
            }
            Err(e) => return Err(e),
        };
        if !again && self.s.instant.jumps && (waited || sh.interpolated) {
            let currents = self.currents_of(&lit);
            self.ask_open_gaps(sh, links, probe, t, place, waited)?;
            if !lit.is_empty() {
                self.ask_lit(sh, links, probe, t, &lit, currents, &start)?;
            }
        }
        let s = &mut *self.s;
        let waiting = s.instant.waiting.drain(..);
        s.crossings.wait(waiting.map(|(k, v)| (s.diodes[k], v)));
        if std::mem::take(&mut self.s.instant.stale) {
            self.s.alpha = f64::NAN;
        }
        self.give_indices(lit);
        self.give_states(start);
        Ok(())
    }

    /// `Simulator::currents_of` for the diodes of the part.
    fn currents_of(&self, lit: &[usize]) -> Vec<f64> {
        let current = |&k: &usize| self.el(self.s.diodes[k]).conduction_current(self.x);
        lit.iter().map(current).collect()
    }

    /// `Simulator::lit` for the diodes of the part.
    fn lit(&mut self, sh: &Shared) -> Vec<usize> {
        let mut lit = self.indices();
        if sh.interpolated && !self.lu.summed {
            let ends = |&k: &usize| self.el(self.s.diodes[k]).may_go_out();
            let free = |k: &usize| !self.s.instant.is_pinned(*k);
            lit.extend((0..self.s.diodes.len()).filter(ends).filter(free));
        }
        lit
    }

    /// `Simulator::before_next_command` for the commands of the part.
    fn before_next_command(&mut self, sh: &Shared, probe: &Stage, t: f64) -> Stage {
        let shortest = shortest_trial(sh.h, t);
        let mut trial = *probe;
        while self.command_within(sh, t, t + 1.0 / trial.alpha) {
            match shorter_trial(&trial, shortest) {
                Some(next) => trial = next,
                None => break,
            }
        }
        trial
    }

    /// `Simulator::command_within` for the commands of the part, which are
    /// never those of a timer that counts from instants: a model with one is solved
    /// as a whole (`reason_for_whole`).
    fn command_within(&mut self, sh: &Shared, t: f64, end: f64) -> bool {
        debug_assert!(!sh.controls.has_instant_timers());
        let taken = self.s.taken.times_until(t, self.action_tolerance(sh, t));
        let mut times = self.s.action_times.iter();
        if times.any(|&x| x > taken && x <= end) {
            return true;
        }
        let has_controls = self.s.controls.is_some() || !sh.controls.is_empty();
        if self.s.signal_readers.is_empty() || !has_controls {
            return false;
        }
        if self.would_switch(sh, end) {
            return true;
        }
        if !self.find_vertices(sh, t, end) {
            return false;
        }
        let vertices = std::mem::take(&mut self.s.vertices);
        let within = vertices.iter().any(|&v| self.would_switch(sh, v));
        self.s.vertices = vertices;
        within
    }

    /// `Simulator::has_gap` for the diodes of the part.
    fn has_gap(&self) -> bool {
        let gap = |&e: &usize| self.el(e).damps_after_closing();
        self.s.diodes.iter().any(gap)
    }

    /// `Simulator::is_sparked_gap` for diode `k` of the part.
    fn is_sparked_gap(&self, k: usize) -> bool {
        let e = self.el(self.s.diodes[k]);
        e.damps_after_closing() && e.conducting() == Some(true)
    }

    /// `Simulator::may_latch` for diode `k` of the part.
    fn may_latch(&self, sh: &Shared, k: usize) -> bool {
        self.is_open_gap(k) || sh.interpolated && self.el(self.s.diodes[k]).may_fire()
    }

    /// `Simulator::volts_at_instant` for the gaps `open` of the part.
    fn volts_at_instant(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        trial: &Stage,
        t: f64,
        open: &[usize],
    ) -> Result<Option<Vec<f64>>, SimError> {
        self.s.stats.resolves += 1;
        let before = segments_of(self.elements);
        if let Err(e) = self.trial(sh, links, trial, t, 0.0) {
            self.lu.pass_over();
            self.without_volts(sh, links, trial, t, &before, open, e)?;
            return Ok(None);
        }
        let tol = self.tolerance(sh);
        let mut beyond = open.iter().map(|&k| self.s.diodes[k]);
        let found = beyond.any(|e| self.inconsistent(e, &tol));
        Ok(found.then(|| {
            let volts = |&k: &usize| self.el(self.s.diodes[k]).gap_voltage(self.x);
            open.iter().map(volts).collect()
        }))
    }

    /// `Simulator::without_volts` for the gaps `open` of the part.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn without_volts(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        trial: &Stage,
        t: f64,
        before: &[(usize, usize)],
        open: &[usize],
        error: SimError,
    ) -> Result<(), SimError> {
        if !moved_by_refusal(self.elements, before, &error) {
            if refused(&error) {
                let message = error.to_diagnostic().message;
                let passed_over = &mut self.tally.counts.passed_over;
                passed_over.add(WentOn::Unknown, t, &message);
            }
            return Ok(());
        }
        self.back_to(before);
        let below = self.look_by_sums(sh, links, trial, t) && {
            let tol = self.tolerance_with(sh, self.magnitudes(sh), 1.0);
            let mut open = open.iter().map(|&k| self.s.diodes[k]);
            !open.any(|e| self.inconsistent(e, &tol))
        };
        self.back_to(before);
        if !below || self.refresh(sh, links, trial.alpha, t).is_err() {
            return Err(error);
        }
        let passed_over = &mut self.tally.counts.passed_over;
        passed_over.add(WentOn::Stay, t, &error.to_diagnostic().message);
        Ok(())
    }

    /// `Simulator::back_to` for the part.
    fn back_to(&mut self, before: &[(usize, usize)]) {
        return_segments(self.elements, before);
        self.version.0 += 1;
    }

    /// `PartRun::look_by_sums` for the part, with the sources at `t` itself, into
    /// `x`.
    fn look_by_sums(&mut self, sh: &Shared, links: &mut Ends, trial: &Stage, t: f64) -> bool {
        let (stage, at) = super::switching::trial_at(trial, t, 0.0);
        self.port_currents(sh, links, &stage);
        let s = &mut *self.s;
        let other = stage.alpha != sh.alpha_regular && !sh.layout.links.is_empty();
        let mut run = PartRun {
            part: self.part,
            elements: self.elements,
            lu: self.lu,
            version: &mut self.version.0,
            boundary: if other {
                &s.boundary_other.1
            } else {
                &sh.boundary_regular[self.p]
            },
            alpha_regular: sh.alpha_regular,
            ports: &s.ports,
            index: self.p,
            together: sh.together,
        };
        let counts = &mut self.tally.counts;
        run.look_by_sums(&stage, at, &s.port_b, self.x, counts)
    }

    /// `Simulator::sparked_against` for diode `k` of the part.
    fn sparked_against(&self, k: usize, volts: f64) -> bool {
        let e = self.el(self.s.diodes[k]);
        e.conducting() == Some(true)
            && f64::from(e.direction()) * volts < 0.0
            && volts.abs() > e.sparkover_voltage()
    }

    /// `Simulator::ask_open_gaps` for the gaps of the part.
    fn ask_open_gaps(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
        place: f64,
        waited: bool,
    ) -> Result<(), SimError> {
        let n = self.s.diodes.len();
        let mut open = self.indices();
        open.extend((0..n).filter(|&k| self.may_latch(sh, k) && !self.s.instant.is_pinned(k)));
        let shortest = shortest_trial(sh.h, t);
        let mut found = self.diode_states();
        let mut of_found = (*probe, place);
        let mut trial = *probe;
        let mut unknown: Option<String> = None;
        while !open.is_empty() {
            let mut volts = Vec::new();
            if !waited {
                match self.volts_at_instant(sh, links, &trial, t, &open)? {
                    Some(v) => volts = v,
                    None => break,
                }
            }
            let Some(next) = shorter_trial(&trial, shortest) else {
                break;
            };
            trial = next;
            let settled = self
                .use_alpha(sh, trial.alpha)
                .and_then(|()| self.settle_with(sh, links, &trial, t, 1.0, true));
            if let Some(e) = settled.as_ref().err().filter(|e| refused(e)) {
                unknown.get_or_insert_with(|| e.to_diagnostic().message);
            }
            let mut now = open.iter().zip(&volts);
            if settled.is_err() {
                self.lu.pass_over();
            }
            if settled.is_err() || now.any(|(&k, &v)| self.sparked_against(k, v)) {
                self.return_to(sh, &found);
                continue;
            }
            let asked = open.len();
            for k in std::mem::take(&mut open) {
                if self.may_latch(sh, k) {
                    open.push(k);
                } else {
                    self.s.instant.pin(k, n);
                }
            }
            if open.len() < asked {
                let now = self.diode_states();
                self.give_states(std::mem::replace(&mut found, now));
                of_found = (trial, 1.0);
            }
        }
        if let Some(message) = unknown.filter(|_| !open.is_empty()) {
            let passed_over = &mut self.tally.counts.passed_over;
            passed_over.add(WentOn::Unknown, t, &message);
        }
        let (stage, place) = of_found;
        if trial.alpha != stage.alpha {
            self.return_to(sh, &found);
            self.use_alpha(sh, stage.alpha)?;
            self.settle_with(sh, links, &stage, t, place, true)?;
        }
        self.give_indices(open);
        self.give_states(found);
        Ok(())
    }

    /// `Simulator::ask_lit` for the thyristors `lit` of the part.
    #[allow(clippy::too_many_arguments)]
    fn ask_lit(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
        lit: &[usize],
        mut currents: Vec<f64>,
        start: &[i8],
    ) -> Result<(), SimError> {
        let shortest = shortest_reversal(sh.h, t);
        let mut found = self.diode_states();
        let (mut left, out): (Vec<usize>, Vec<usize>) = lit.iter().partition(|&&k| found[k] != 0);
        let start: Vec<i8> = (0..found.len())
            .map(|k| [start[k], found[k]][usize::from(self.s.instant.is_pinned(k))])
            .collect();
        let mut out: Vec<(usize, Stage)> = out.into_iter().map(|k| (k, *probe)).collect();
        let last = last_trial(probe, shortest);
        let mut asks = !left.is_empty() && last.alpha > probe.alpha;
        if asks {
            let ended = self.ended_in(sh, links, &last, t, &left, &found);
            asks = !ended.is_some_and(|ended| ended.is_empty())
                || left.iter().any(|&k| {
                    let e = self.el(self.s.diodes[k]);
                    may_end(e.last_current(), e.conduction_current(self.x), &last, probe)
                });
        }
        let mut next = shorter_trial(probe, shortest).filter(|_| asks);
        let mut longer = *probe;
        let mut short = Vec::new();
        while let Some(trial) = next {
            let lasts = 1.0 / longer.alpha;
            left.retain(|&k| self.el(self.s.diodes[k]).turn_off_time() < lasts);
            let mut ended = self.ended_in(sh, links, &trial, t, &left, &found);
            if start != found && ended.as_ref().is_some_and(|ended| !ended.is_empty()) {
                ended = self.ended_in(sh, links, &trial, t, &left, &start);
            }
            let ended = ended.unwrap_or_default();
            if !ended.is_empty() {
                let now = self.diode_states();
                self.give_states(std::mem::replace(&mut found, now));
                for (&k, &now) in lit.iter().zip(&currents) {
                    let e = self.el(self.s.diodes[k]);
                    let reversal = reversal_time(e.last_current(), now, &longer, &trial);
                    if ended.contains(&k) && is_too_short(reversal, e.turn_off_time()) {
                        short.push(k);
                    }
                }
                out.extend(ended.into_iter().map(|k| (k, trial)));
                break;
            }
            longer = trial;
            currents = self.currents_of(lit);
            next = shorter_trial(&trial, shortest).filter(|_| !left.is_empty());
        }
        out.retain(|&(k, _)| self.el(self.s.diodes[k]).needs_time());
        let lasted: Vec<f64> = out.iter().map(|(_, s)| t + 1.0 / s.alpha).collect();
        let ends = self.ends_of(sh, links, t, out, &start);
        self.return_to(sh, &found);
        for ((k, end), until) in ends.into_iter().zip(lasted) {
            let e = self.s.diodes[k];
            let recovered = until - end >= RECOVERED * self.el(e).turn_off_time();
            let end = if recovered { f64::NEG_INFINITY } else { end };
            self.el_mut(e).stopped_at(end);
        }
        for k in short {
            self.el_mut(self.s.diodes[k]).note_short_reversal(t);
        }
        self.give_states(found);
        Ok(())
    }

    /// `Simulator::ended_in` for the part.
    fn ended_in(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        trial: &Stage,
        t: f64,
        lit: &[usize],
        from: &[i8],
    ) -> Option<Vec<usize>> {
        self.return_to(sh, from);
        self.use_alpha(sh, trial.alpha)
            .and_then(|()| self.settle_with(sh, links, trial, t, 1.0, true))
            .ok()?;
        let blocks = |&k: &usize| self.el(self.s.diodes[k]).conducting() == Some(false);
        Some(lit.iter().copied().filter(blocks).collect())
    }

    /// `Simulator::ends_of` for the part.
    fn ends_of(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t: f64,
        out: Vec<(usize, Stage)>,
        start: &[i8],
    ) -> Vec<(usize, f64)> {
        let shortest = shortest_reversal(sh.h, t);
        let all: Vec<usize> = out.iter().map(|&(k, _)| k).collect();
        let mut next = out.last().and_then(|(_, s)| shorter_trial(s, shortest));
        let middle = |(k, s): (usize, Stage)| (k, s, 0.5 / s.alpha);
        let mut out: Vec<(usize, Stage, f64)> = out.into_iter().map(middle).collect();
        while let Some(trial) = next {
            let ended = self.ended_in(sh, links, &trial, t, &all, start);
            let ended = ended.unwrap_or_default();
            for (k, stage, end) in &mut out {
                if ended.contains(k) {
                    (*stage, *end) = (trial, 0.5 / trial.alpha);
                } else if stage.alpha * SHORTER == trial.alpha {
                    let e = self.s.diodes[*k];
                    let (before, now) = (
                        self.el(e).last_current(),
                        self.el(e).conduction_current(self.x),
                    );
                    *end = end_between(before, now, &trial, stage);
                }
            }
            next = shorter_trial(&trial, shortest).filter(|_| !ended.is_empty());
        }
        let end = |(k, stage, end): (usize, Stage, f64)| match shorter_trial(&stage, shortest) {
            Some(_) => (k, t + end),
            None => (k, t),
        };
        out.into_iter().map(end).collect()
    }

    /// `Simulator::return_to` for the diodes of the part.
    fn return_to(&mut self, sh: &Shared, found: &[i8]) {
        let now = self.diode_states();
        for (k, (&now, &before)) in now.iter().zip(found).enumerate() {
            let e = self.s.diodes[k];
            if (now != 0) != (before != 0) {
                self.el_mut(e).flip();
                self.touch(sh, e);
            }
            if before != 0 {
                self.el_mut(e).turn(before);
            }
        }
        self.give_states(now);
    }

    /// The trial solution of the part from `t` with the sources at the
    /// fraction `place` of its interval (`trial_at`), left in `x`.
    fn trial(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
        place: f64,
    ) -> Result<(), SimError> {
        let (stage, at) = super::switching::trial_at(probe, t, place);
        self.refresh(sh, links, stage.alpha, t)?;
        self.port_currents(sh, links, &stage);
        let s = &mut *self.s;
        let other = stage.alpha != sh.alpha_regular && !sh.layout.links.is_empty();
        let mut run = PartRun {
            part: self.part,
            elements: self.elements,
            lu: self.lu,
            version: &mut self.version.0,
            boundary: if other {
                &s.boundary_other.1
            } else {
                &sh.boundary_regular[self.p]
            },
            alpha_regular: sh.alpha_regular,
            ports: &s.ports,
            index: self.p,
            together: sh.together,
        };
        self.tally.part_solves += 1;
        let counts = &mut self.tally.counts;
        let result = run.stage(&stage, at, &s.port_b, self.b, self.x, counts);
        match result {
            Ok(_) => Ok(()),
            Err(e) => Err(self.error(sh, e, at)),
        }
    }

    /// `Simulator::waiting_among` in the solution of the part.
    fn waiting_among(&self, bad: &[usize], trial: &Stage, h: f64) -> Vec<(usize, f64)> {
        let of = |&k: &usize| {
            let (d, snubber) = (self.el(self.s.diodes[k]), &self.s.snubbers[k]);
            let reverse = reverse_at_start(d, snubber, |c| self.el(c), trial, h, self.x)?;
            Some((k, reverse))
        };
        bad.iter().filter_map(of).collect()
    }

    /// `settle_with` for the diodes of the part.
    fn settle_with(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
        place: f64,
        last: bool,
    ) -> Result<bool, SimError> {
        let mut waited = false;
        let start = self.diode_states();
        let n = start.len();
        let limit = 20 + 2 * n as u64;
        // The states tried, `n` after `n` (none when there are no diodes:
        // then the first solution settles).
        let mut visited = std::mem::take(&mut self.s.visited);
        visited.clear();
        visited.extend_from_slice(&start);
        let seen = |visited: &[i8], state: &[i8]| states_seen(visited, n, state);
        let mut changed = std::mem::take(&mut self.s.settle_changed);
        reset_flags(&mut changed, n);
        let mut late = Vec::new();
        let mut single = false;
        let mut resolves = 0;
        let mut waits: Option<Waits> = None;
        loop {
            self.trial(sh, links, probe, t, place)?;
            resolves += 1;
            let tol = self.tolerance(sh);
            let mut bad = self.indices();
            let held = |k: usize| self.s.instant.is_pinned(k);
            bad.extend((0..n).filter(|&k| !held(k) && self.inconsistent(self.s.diodes[k], &tol)));
            if last {
                waited |= gaps_last(&mut bad, |k| self.sparkover_instant(k));
                // `!summed` changes no result so far: see `Simulator::settle_with`.
                if sh.interpolated && !self.lu.summed {
                    let of = |k: usize| self.el(self.s.diodes[k]);
                    let forward = |k: usize| of(k).conduction_current(self.x) > 0.0;
                    let (fires, ends) = (|k| of(k).may_fire(), |k| of(k).may_go_out());
                    firing_first(&mut bad, &mut late, fires, ends, forward);
                }
            }
            let may_wait = || !self.lu.summed && may_wait(sh.h, self.min_part(sh, t), t);
            if waits.is_none() && !bad.is_empty() && may_wait() {
                let diodes = self.waiting_among(&bad, probe, sh.h);
                if !diodes.is_empty() {
                    waits = Some(Waits::of(self.diode_states(), &mut bad, diodes));
                }
            }
            if bad.is_empty() {
                if let Some(waits) = waits {
                    let settled = self.diode_states();
                    let states = waits.at_instant(&settled);
                    if states != settled {
                        self.return_to(sh, &states);
                        self.s.instant.stale = true;
                    }
                    self.s.instant.waiting.extend(waits.diodes);
                }
                // `Simulator::settle_with`.
                if place != 0.0 && tol.rounding != 0.0 {
                    self.s.rounding_watch = true;
                    for k in (0..n).filter(|&k| !self.s.instant.is_pinned(k)) {
                        let e = self.s.diodes[k] - self.part.elements.start;
                        self.elements[e].note_trial_hold(t, self.x, &tol);
                    }
                }
                let stats = &mut self.s.stats;
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                self.give_indices(bad);
                self.give_states(start);
                self.s.visited = visited;
                self.s.settle_changed = changed;
                return Ok(waited);
            }
            if resolves >= limit {
                return Err(self.not_settled(t, &changed, &bad, resolves));
            }
            let mut flips = self.indices();
            if single {
                flips.push(bad[0]);
            } else {
                flips.extend_from_slice(&bad);
            }
            for &k in &flips {
                let e = self.s.diodes[k];
                self.el_mut(e).flip();
                self.touch(sh, e);
            }
            let mut state = self.diode_states();
            if seen(&visited, &state) {
                if single {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
                for &k in &flips[1..] {
                    let e = self.s.diodes[k];
                    self.el_mut(e).flip();
                    self.touch(sh, e);
                }
                single = true;
                self.s.stats.cycle_fallbacks += 1;
                self.give_states(state);
                state = self.diode_states();
                if seen(&visited, &state) {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
            }
            for (k, (now, before)) in state.iter().zip(&start).enumerate() {
                changed[k] |= now != before;
            }
            changed[bad[0]] = true;
            visited.extend_from_slice(&state);
            self.give_states(state);
            self.give_indices(flips);
            self.give_indices(bad);
        }
    }

    /// `not_settled` for the diodes of the part.
    fn not_settled(&self, t: f64, changed: &[bool], bad: &[usize], resolves: u64) -> SimError {
        let diodes = &self.s.diodes;
        let components = (0..changed.len())
            .filter(|k| changed[*k] || bad.contains(k))
            .map(|k| self.el(diodes[k]).name().to_string())
            .collect();
        SimError::SwitchingNotSettled {
            time_s: t,
            components,
            resolves,
        }
    }

    /// `Simulator::damp` for the part.
    fn damp(&mut self, sh: &Shared, reason: Damping, t: f64, t1: f64) {
        let until = reason.until(sh.method, t, t1, sh.h);
        self.s.damp_until = self.s.damp_until.max(until);
        if reason.of_gap() {
            self.s.gap_until = self.s.gap_until.max(until);
        }
    }

    /// `diode_events` for the diodes of the part.
    fn diode_events(&mut self, sh: &Shared, t: f64, start: &[i8], current: &[f64]) {
        let end = self.diode_states();
        self.diode_events_to(sh, t, start, current, &end);
        self.give_states(end);
    }

    fn diode_events_to(&mut self, sh: &Shared, t: f64, start: &[i8], current: &[f64], end: &[i8]) {
        let mut damp = false;
        for (k, (&now, &before)) in end.iter().zip(start).enumerate() {
            if now == before {
                continue;
            }
            let i = self.s.diodes[k];
            if now != 0 {
                self.el_mut(i).closed_again(t);
            }
            let e = &*self.elements[i - self.part.elements.start];
            let stats = &mut self.s.stats;
            if before != 0 {
                push_event(stats, t, e.name(), SwitchAction::Open(current[k]));
            }
            if now != 0 {
                push_event(stats, t, e.name(), SwitchAction::Close);
                if e.damps_after_closing() {
                    damp = true;
                    let v = e.sparkover_voltage();
                    self.s.damp_watch.retain(|w| w.element != i);
                    self.s.damp_watch.push(DampWatch {
                        element: i,
                        last: v,
                        extensions: 0,
                    });
                }
            }
        }
        if damp {
            self.damp(sh, Damping::Sparkover, t, t + sh.h);
        }
    }

    /// Makes the preview of the part that of time `t`: the one of the step
    /// (`Shared::preview`) when it is of `t`. A preview depends only on
    /// the time and the signals at the start of the step.
    fn ensure_preview(&mut self, sh: &Shared, t: f64) {
        let s = &mut *self.s;
        if s.preview_time.to_bits() != t.to_bits() {
            if let Some(pc) = s.controls.as_mut() {
                pc.preview_part(t, &mut s.preview);
            } else if let Some(plan) = s.preview_plan.as_ref().filter(|_| sh.overrides.is_empty()) {
                sh.controls
                    .preview_part_with_overrides(t, &mut s.preview, sh.overrides, plan);
            } else if sh.preview_time.to_bits() == t.to_bits() {
                s.preview.copy_from_slice(sh.preview);
            } else {
                sh.controls
                    .preview_with_overrides(t, &mut s.preview, sh.overrides);
            }
            s.preview_time = t;
        }
    }

    /// True when an element of the part would switch on the control signals
    /// previewed at time `t` (`would_switch_at`).
    fn would_switch(&mut self, sh: &Shared, t: f64) -> bool {
        self.ensure_preview(sh, t);
        let s = &*self.s;
        s.signal_readers
            .iter()
            .any(|&i| self.el(i).would_switch(&s.preview))
    }

    /// True when an element of the part would switch at the vertex `v` and also
    /// half of `NO_WIDTH` before or after it, between `from` and `end`
    /// (`Simulator::first_change`).
    fn switches_about(&mut self, sh: &Shared, v: f64, from: f64, end: f64) -> bool {
        let half = (0.5 * NO_WIDTH * sh.h).max(time_tolerance(sh.h, end));
        self.would_switch(sh, v)
            && (self.would_switch(sh, (v - half).max(from))
                || self.would_switch(sh, (v + half).min(end)))
    }

    /// Puts the vertices of the carriers that the part previews between `ta`
    /// and `end` into `vertices`; false when it has none.
    fn find_vertices(&mut self, sh: &Shared, ta: f64, end: f64) -> bool {
        let s = &mut *self.s;
        let plan = s.preview_plan.as_ref();
        if let Some(pc) = s.controls.as_ref() {
            if !pc.has_preview_vertices() {
                return false;
            }
            pc.vertices_part(ta, end, &mut s.vertices);
        } else if !sh.controls.has_vertices() || !plan.is_none_or(PartPreview::has_vertices) {
            return false;
        } else if let Some(plan) = plan {
            sh.controls.vertices_part(ta, end, &mut s.vertices, plan);
        } else {
            sh.controls.vertices(ta, end, &mut s.vertices);
        }
        true
    }

    /// `Simulator::defer_gates` for the part.
    fn defer_gates(&mut self, sh: &Shared, ta: f64, t1: f64, min_part: f64) {
        if !self.find_vertices(sh, ta, t1) {
            self.s.vertices.clear();
        }
        let vertices = std::mem::take(&mut self.s.vertices);
        let mut moved = std::mem::take(&mut self.s.moved);
        moved.defer(ta, t1, min_part, &vertices, |t| {
            self.ensure_preview(sh, t);
            let switching = |&&i: &&usize| self.el(i).would_switch(&self.s.preview);
            let readers = self.s.signal_readers.iter();
            readers.filter(switching).copied().collect()
        });
        self.s.moved = moved;
        self.s.vertices = vertices;
    }

    /// `Simulator::first_switching` for the part: the later of the two times.
    fn first_switching(&mut self, sh: &Shared, mut lo: f64, mut hi: f64) -> f64 {
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if self.would_switch(sh, mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }

    /// `next_scheduled` for the part.
    fn next_scheduled(
        &mut self,
        sh: &Shared,
        ta: f64,
        t1: f64,
        min_part: f64,
    ) -> Option<Scheduled> {
        let state = &mut *self.s;
        let taken = state.taken.times_until(ta, min_part);
        while state
            .action_times
            .get(state.next_action)
            .is_some_and(|&t| t <= taken)
        {
            state.next_action += 1;
        }
        let mut at = state
            .action_times
            .get(state.next_action)
            .copied()
            .filter(|&t| t < t1 - min_part);
        if at.is_some_and(|t| t <= ta + min_part) {
            return Some(Scheduled { at: ta, gate: None });
        }
        let mut gate = None;
        let has_controls = self.s.controls.is_some() || !sh.controls.is_empty();
        if !self.s.signal_readers.is_empty() && has_controls {
            let from = self.s.taken.signals_from(ta);
            let mut end = at.unwrap_or(t1);
            let mut switches = self.would_switch(sh, end);
            if !switches && self.find_vertices(sh, from, end) {
                let vertices = std::mem::take(&mut self.s.vertices);
                for &v in &vertices {
                    if self.switches_about(sh, v, from, end) {
                        end = v;
                        switches = true;
                        break;
                    }
                }
                self.s.vertices = vertices;
            }
            if switches {
                let mut hi = self.first_switching(sh, from, end);
                // See `Simulator::next_scheduled`.
                if self.find_vertices(sh, from, hi) {
                    let vertices = std::mem::take(&mut self.s.vertices);
                    let before = hi - command_tolerance(sh.h, t1);
                    let mut on = vertices.iter().take_while(|&&v| v < before);
                    if let Some(&v) = on.find(|&&v| self.switches_about(sh, v, from, end)) {
                        hi = self.first_switching(sh, from, v);
                    }
                    self.s.vertices = vertices;
                }
                if hi < t1 - min_part {
                    gate = Some(hi);
                    at = Some(if hi <= ta + min_part { ta } else { hi });
                } else if self.s.moved.widened(min_part) {
                    self.defer_gates(sh, from, t1, min_part);
                }
            }
        }
        at.map(|at| Scheduled { at, gate })
    }

    /// `act` for the part.
    #[allow(clippy::too_many_arguments)]
    fn act(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t: f64,
        (rest, at_grid_point): (f64, bool),
        theta_max: Option<f64>,
        gate: Option<f64>,
        probe: &Stage,
    ) -> Result<GridPoint, SimError> {
        let timed = std::mem::take(&mut self.s.timed);
        for &i in &timed {
            self.el_mut(i).set_time(t);
        }
        self.s.timed = timed;
        let start = self.diode_states();
        let start_current = self.diode_currents();
        if self.s.instant_time != t {
            self.s.instant_time = t;
            self.s.instant_states.clone_from(&start);
        }
        let mut changed = false;
        let mut acted = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.s.acted.fill(false);
        let mut reversed = self.indices();
        let mut cut = false;
        let mut actions = std::mem::take(&mut self.s.actions);
        let sparks_over = |&(f, _): &(usize, f64)| {
            let e = self.el(self.s.crossings.function(f).0);
            e.damps_after_closing() && e.conducting() == Some(false)
        };
        let mut due = self.s.located.iter().filter(|l| Some(l.1) <= theta_max);
        let sparked = due.any(sparks_over);
        if self.s.instant.again && self.s.located.iter().any(sparks_over) {
            // See `Simulator::act`.
            self.use_alpha(sh, probe.alpha)?;
            self.trial(sh, links, probe, t, 0.0)?;
        }
        if let Some(max) = theta_max {
            let located = std::mem::take(&mut self.s.located);
            // See `Simulator::act`.
            let mut now = self.indices();
            let due = located.iter().filter(|l| l.1 <= max);
            let due = due.map(|l| self.s.crossings.function(l.0).0);
            now.extend(due.filter_map(|i| self.s.diodes.iter().position(|&d| d == i)));
            gaps_last(&mut now, |k| self.sparkover_instant(k));
            let due = located.iter().filter(|l| l.1 <= max);
            let due = due.map(|l| self.el(self.s.crossings.function(l.0).0));
            let wait = super::split::contacts_wait(self.s.crossings.contacts_last, due);
            for &(function, theta) in &located {
                if theta <= max {
                    let (i, k) = self.s.crossings.function(function);
                    if wait && self.el(i).conducting().is_none() {
                        continue;
                    }
                    let is_diode = if let Some(d) = self.s.diodes.iter().position(|&d| d == i) {
                        if !now.contains(&d) {
                            continue;
                        }
                        if start[d] != 0 {
                            reversed.push(d);
                        }
                        if self.s.instant.again {
                            self.s.instant.pin(d, start.len());
                            self.s.crossings.held.push(function);
                        }
                        changed = true;
                        true
                    } else {
                        false
                    };
                    let before = actions.len();
                    self.el_mut(i).take_event(k, &mut actions);
                    cut |= !is_diode && actions.len() > before;
                    changed |= actions.len() > before;
                    if is_diode || actions.len() > before {
                        self.s.moved.told(i, t);
                        self.touch(sh, i);
                    }
                }
            }
            self.give_indices(now);
            self.s.located = located;
        }
        self.s.located.clear();
        let tol = command_tolerance(sh.h, t);
        let at_zero = actions.len();
        if sh.interpolated {
            acted |= self.pre_step(sh, t, tol, &mut actions);
        }
        acted |= actions.len() > at_zero;
        cut |= acted;
        for (name, action) in actions.drain(..) {
            push_event(&mut self.s.stats, t, &name, action);
        }
        self.s.actions = actions;
        if let Some(tg) = gate {
            self.s.taken.signals(tg);
            self.ensure_preview(sh, tg);
            let preview = std::mem::take(&mut self.s.preview);
            let n = self.s.signal_readers.len();
            for k in 0..n {
                let i = self.s.signal_readers[k];
                let e = self.el_mut(i);
                if !e.would_switch(&preview) {
                    continue;
                }
                let response = e.read_signals(&preview);
                self.s.moved.told(i, t);
                let e = self.el_mut(i);
                match response {
                    SignalResponse::Switched(action) => {
                        acted = true;
                        cut = true;
                        let name = e.name().to_string();
                        push_event(&mut self.s.stats, t, &name, action);
                        self.touch(sh, i);
                    }
                    SignalResponse::Fired => {
                        acted = true;
                        self.acted_in(sh, i);
                    }
                    SignalResponse::ValueChanged => self.s.crossings.start_valid = false,
                    SignalResponse::Restamped => {
                        self.s.crossings.start_valid = false;
                        self.touch(sh, i);
                    }
                    SignalResponse::Unchanged => {}
                }
            }
            self.s.preview = preview;
        }
        changed |= acted;
        if acted {
            self.s.guard.acted(t);
        }
        self.s.instant.jumps = acted || sparked;
        let mut out = GridPoint {
            changed,
            cut,
            ..GridPoint::default()
        };
        if changed {
            self.follow(sh, Kink::Action, t);
            self.s.crossings.start_valid = false;
            self.s.stats.instants_within_steps += 1;
            self.s.guard.watch(t, sh.h);
            self.after_action(sh, links);
            self.s.steady_off = true;
        } else {
            self.s
                .crossings
                .invalidate_if_newly_watching_part(self.elements, self.part.elements.start);
        }
        if changed && !start.is_empty() {
            if self.s.stage_history {
                self.begin_part(links, t, rest, at_grid_point);
            }
            let taken = self.diode_states();
            // See `Simulator::act`.
            let again = self.s.instant.again;
            let longest = sh.stages.probe_of_part(SAFE_PART).alpha;
            let mut trial = *probe;
            let settled = loop {
                self.s.instant.again = again;
                let settled = self
                    .use_alpha(sh, trial.alpha)
                    .and_then(|()| self.settle(sh, links, &trial, t));
                match settled {
                    Err(e)
                        if e.is_refusal() && trial.alpha > longest && self.lu.forget_refusal() =>
                    {
                        self.return_to(sh, &taken);
                        trial.alpha = (overshoot::SHORTER * trial.alpha).max(longest);
                    }
                    settled => break settled,
                }
            };
            match settled {
                Err(e) if e.is_refusal() => {
                    // See `Simulator::act`.
                    self.return_to(sh, &taken);
                    if !at_grid_point {
                        self.lu.forget_refusal();
                    }
                    self.settle(sh, links, &sh.stages.probe, t)?;
                }
                settled => settled?,
            }
            self.give_states(taken);
            out.fresh = true;
            self.diode_events(sh, t, &start, &start_current);
            let now = self.diode_states();
            out.opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            out.opened = super::split::opened(&self.s.instant_states, &now);
            out.cut |= overshoot::closed(&start, &now);
            let first = self.part.elements.start;
            let elements: &[Box<dyn Element>] = self.elements;
            let s = &mut *self.s;
            let diodes = &s.diodes;
            cancel_reversals_by(
                &mut s.stats,
                t,
                diodes.len(),
                |k| elements[diodes[k] - first].name(),
                &s.instant_states,
                &now,
            );
            self.give_states(now);
        }
        self.give_states(start);
        self.give_currents(start_current);
        self.give_indices(reversed);
        Ok(out)
    }

    /// `Simulator::start_again` for the part, whose controls keep no instants.
    fn start_again(&mut self) {
        self.s.crossings.start_valid = false;
        self.s.located.clear();
    }

    /// `Simulator::solve_to_crossing` for the part.
    #[allow(clippy::too_many_arguments)]
    fn solve_to_crossing(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        kind: StepKind,
        (ta, mut t_star, min_part, mut theta_max): (f64, f64, f64, f64),
        t1: f64,
        known: bool,
        looks: bool,
        short_parts: bool,
        save: &mut bool,
    ) -> Result<Option<(f64, f64)>, SimError> {
        let mut placed = None;
        let mut located = std::mem::take(&mut self.s.located);
        for round in 0..=PLACED_AGAIN {
            let length = t_star - ta;
            let mut part = sh.stages.part(kind, length / sh.h);
            self.begin_part(links, ta, t_star, false);
            let mut wide = length;
            while let Err(e) = self.matrix(sh, links, part.alpha(), false, ta) {
                if !e.is_refusal() || wide >= sh.h {
                    return Err(e);
                }
                self.s.alpha = f64::NAN;
                if short_parts && self.lu.forget_refusal() {
                    // See `Simulator::solve_to_crossing`.
                    self.start_again();
                    self.s.located = located;
                    return Ok(Some((ta, theta_max)));
                }
                wide = wider(wide, sh.h);
                part = sh.stages.stiff_part(wide / sh.h);
            }
            let stiff = wide > length;
            if stiff {
                self.save(links, false);
            }
            // See `Simulator::solve_to_crossing`.
            let waits = !known && !self.s.crossings.waiting.is_empty();
            let look = (known || waits) && !stiff && round < PLACED_AGAIN;
            let early = if waits { EARLY_CHARGE } else { EARLY };
            self.s.crossings.start_valid = look;
            self.s.crossings.earlier = look.then_some(min_part / length);
            let found = self.attempt_guarded(
                sh,
                links,
                &part,
                (looks && !stiff).then_some(kind),
                (ta, t_star, t1),
                look,
                known,
                look.then_some(early),
                (&mut *save, &[]),
            );
            self.s.crossings.earlier = None;
            let found = found?;
            if self.s.guard.divide {
                break;
            }
            if stiff {
                for e in self.elements.iter_mut() {
                    e.keep_share(length / wide);
                }
                self.s.moved.stiff(ta, t_star, wide);
                self.damp(sh, Damping::StiffPart, ta, t1);
            }
            let Some(theta) = found.filter(|&theta| theta < early) else {
                break;
            };
            if *save {
                self.save(links, true);
            }
            theta_max = theta + min_part / length;
            let (after, wait) = (theta * length, WAIT * sh.h);
            if (self.s.crossings).ends_too_soon(&self.s.located, theta, after, wait) {
                self.s.crossings.start_valid = false;
                return Ok(Some((ta, theta_max)));
            }
            t_star = ta + theta * length;
            placed = Some((t_star, theta_max));
            std::mem::swap(&mut located, &mut self.s.located);
        }
        self.s.located = located;
        self.s.crossings.start_valid = false;
        Ok(placed)
    }

    /// `Simulator::step_split` for the part: a step that `is_quiet`, or its parts.
    fn split(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        step: u64,
        point: GridPoint,
    ) -> Result<(), SimError> {
        let t0 = step as f64 * sh.h;
        let quiet = !point.changed
            && self.s.guard.ladder.is_none()
            && !self.damping(sh, t0)
            && !self.follows(sh, t0)
            && !self.s.guard.follows(t0, sh.h);
        let found = if quiet {
            self.quiet_step(sh, links, t0, (step + 1) as f64 * sh.h)?
        } else {
            Quiet::No(First::default())
        };
        match found {
            Quiet::Solved => Ok(()),
            Quiet::No(first) => self.parts_of_step(sh, links, step, point, first, false),
            Quiet::Overshot(first) => self.parts_of_step(sh, links, step, point, first, true),
        }
    }

    /// `Simulator::watch_reversals` for the part. (A thyristor reads its gate signal, and a
    /// part with such an element is never solved by `plain_step` with `interpolated`.)
    #[inline(always)]
    fn watch_reversals(&mut self, sh: &Shared, ta: f64, te: f64) {
        if self.s.reversals_due {
            self.tell_reversals(sh, ta, te);
        } else {
            debug_assert!(!self
                .s
                .reversals
                .iter()
                .any(|&e| self.el(e).awaits_reversal()));
        }
    }

    #[inline(never)]
    fn tell_reversals(&mut self, sh: &Shared, ta: f64, te: f64) {
        self.s.reversals_due = false;
        let run = if sh.peaks_by_part {
            self.s.run_peaks
        } else {
            sh.peaks
        };
        let peak_v = run.0.max(self.s.peaks.0);
        for &e in &self.s.reversals {
            let e = self.elements[e - self.part.elements.start].as_mut();
            self.s.reversals_due |= watch_reversal(e, ta, te, self.x, peak_v);
        }
    }

    /// `Simulator::quiet_step` for the part.
    #[inline(always)]
    fn quiet_step(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t0: f64,
        t1: f64,
    ) -> Result<Quiet, SimError> {
        if sh.interpolated {
            let scheduled = self.next_scheduled(sh, t0, t1, command_tolerance(sh.h, t1));
            if scheduled.is_some() {
                return Ok(Quiet::No(First {
                    scheduled: Some(scheduled),
                    ..First::default()
                }));
            }
        }
        let crossings = &mut self.s.crossings;
        let locate = crossings.any_watching_part(self.elements, self.part.elements.start);
        crossings.start_solved = false;
        crossings.near_action = false;
        crossings.contacts_last = false;
        let regular = &sh.stages.regular;
        let looks = self.s.guard.looks(StepKind::Regular, t0, sh.h, 1.0);
        let min_part = if locate || looks {
            self.min_part(sh, t1)
        } else {
            0.0
        };
        self.matrix(sh, links, regular[0].alpha, false, t0)?;
        let stop = 1.0 - min_part / (t1 - t0);
        if locate && self.s.stage_history {
            self.save(links, false);
        }
        let mut start = Vec::new();
        let found = if looks {
            self.note_segments(sh, StepKind::Regular);
            start = std::mem::take(&mut self.s.x_start);
            start.clear();
            start.extend_from_slice(self.x);
            let mut saved = locate && self.s.stage_history;
            let found = self.attempt_guarded(
                sh,
                links,
                &sh.stages.part(StepKind::Regular, 1.0),
                Some(StepKind::Regular),
                (t0, t1, t1),
                locate,
                true,
                Some(stop),
                (&mut saved, &start),
            )?;
            if std::mem::take(&mut self.s.guard.divide) {
                self.x.copy_from_slice(&start);
                self.s.x_start = start;
                self.start_again();
                return Ok(Quiet::Overshot(First {
                    min_part: Some(min_part),
                    ..First::default()
                }));
            }
            found
        } else {
            self.attempt(sh, links, regular, t0, t1, t1, locate, true, Some(stop))?
        };
        if found.is_some_and(|theta| theta < stop) {
            return Ok(Quiet::No(First {
                scheduled: Some(None),
                crossing: found,
                start,
                min_part: Some(min_part),
            }));
        }
        if !start.is_empty() {
            self.s.x_start = start;
        }
        self.watch_reversals(sh, t0, t1);
        self.s.instant.moves_on();
        self.s.crossings.held.clear();
        Ok(Quiet::Solved)
    }

    /// The step of the part with switching instants within it
    /// (`parts_of_step`).
    fn parts_of_step(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        step: u64,
        point: GridPoint,
        mut first: First,
        overshot: bool,
    ) -> Result<(), SimError> {
        let h = sh.h;
        let stages = sh.stages;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let min_part = first.min_part.unwrap_or_else(|| self.min_part(sh, t1));
        // See `Simulator::step_split`.
        let summed = self.lu.summed;
        // The end of the part that starts at t, and whether it is t1.
        let rest_at = |t: f64, ladder: &Option<Ladder>| {
            let end = ladder.map_or(t1, |l| l.next(t, t1));
            (end, end == t1)
        };
        let probe_at = |t: f64, ladder: &Option<Ladder>| {
            if let Some(l) = ladder {
                stages.probe_of_part((l.next(t, t1) - t).max(2.0 * min_part) / h)
            } else if t == t0 || summed && is_short(t1 - t, min_part) {
                stages.probe
            } else {
                stages.probe_of_part(((t1 - t) / h).max(SAFE_PART))
            }
        };
        let mut after_action = point.changed;
        let mut opened_at_zero = point.opened_at_zero;
        let mut opened = point.opened;
        let mut cut = point.cut;
        let mut dirty = point.changed && !point.fresh;
        let limit = self.s.instant_limit;
        let stage_history = self.s.stage_history;
        let mut instants = 0;
        let mut ta = t0;
        // The solution that settled the states at `ta` has the sources of `ta`.
        let mut start_solved = false;
        // A part of this step was discarded at its very start.
        let mut taken_again = false;
        // See `Simulator::step_split`.
        let mut refused = (f64::NAN, 0.0);
        let mut ladder = self.s.guard.ladder.take();
        if overshot {
            self.tally.counts.overshoots += 1;
            ladder = Some(Ladder::new(h, min_part));
        }
        if ladder.is_some() {
            self.s.guard.watch(t0, h);
            self.s.guard.follow(t1, h, sh.method);
        }
        // See `Simulator::parts_of_step`.
        let mut start = std::mem::take(&mut first.start);
        // Some 1,000 parts at most, each with up to 9 coefficients, for every command in the step.
        let mut turns = 0usize;
        loop {
            turns += 1;
            debug_assert!(
                turns <= 100_000 + limit as usize,
                "step {step} does not end at {ta:e}"
            );
            let placing = instants < limit;
            let mut te = t1;
            let mut gate = None;
            if placing && sh.interpolated {
                let scheduled = match first.scheduled.take() {
                    Some(scheduled) => scheduled,
                    None => self.next_scheduled(sh, ta, t1, command_tolerance(h, t1)),
                };
                if let Some(s) = scheduled {
                    if s.at <= ta {
                        let probe = probe_at(ta, &ladder);
                        let r =
                            self.act(sh, links, ta, rest_at(ta, &ladder), None, s.gate, &probe)?;
                        instants += 1;
                        after_action |= r.changed;
                        opened_at_zero |= r.opened_at_zero;
                        cut |= r.cut;
                        if r.changed {
                            opened = r.opened;
                            dirty = !r.fresh;
                            start_solved = false;
                        }
                        continue;
                    }
                    te = s.at;
                    gate = s.gate;
                }
            } else if instants == limit {
                // Counted once per step (`step_each`), as over the circuit.
                self.tally.limit = true;
                instants += 1;
            }
            let mut rung = false;
            if let Some(l) = &ladder {
                let next = l.next(ta, t1);
                // A part that ends just before an instant would move it here.
                if next < te - min_part {
                    te = next;
                    gate = None;
                    rung = true;
                }
            }
            let whole = ta == t0 && te == t1;
            let length = te - ta;
            let short = !whole && is_short(length, min_part);
            // See `Simulator::step_split`.
            let open = opened_at_zero || short && opened;
            let half_steps = |l: &Ladder| l.is_shortest(length) || self.damping_of_gap(sh, ta);
            let kind = match &ladder {
                Some(l) if half_steps(l) => StepKind::HalfSteps,
                Some(_) => StepKind::Graded,
                None => self.kind(sh, ta, after_action, open, cut),
            };
            // How long the trapezoidal rule takes half steps after a part that is
            // solved with the stage coefficient of a longer one: its derivatives
            // are those of a solution that lies ahead, and must not go on.
            let reason = || {
                if te == t1 {
                    Damping::ShortRest
                } else {
                    Damping::StiffPart
                }
            };
            let (part, stiff, stop) = if whole {
                (stages.part(kind, 1.0), false, 1.0 - min_part / length)
            } else {
                self.tally.split = true;
                if summed && short {
                    refused = (ta, h);
                    self.damp(sh, reason(), ta, t1);
                }
                let stiff = ta == refused.0 && length < refused.1;
                let (part, reach) = if stiff {
                    (stages.stiff_part(refused.1 / h), refused.1)
                } else {
                    (stages.part(kind, length / h), length)
                };
                (part, stiff, latest_crossing(min_part, length, reach, h))
            };
            let stop = self
                .s
                .crossings
                .latest_with_waits(stop, min_part / length, rung);
            if !whole || (stage_history && (instants > 0 || ladder.is_some())) {
                self.begin_part(links, ta, te, te == t1);
            }
            // See `Simulator::step_split`.
            let near = !whole && is_short(length, SAFE_PART * h) && self.part.guard.floated();
            if after_action && te == t1 && (short || near) {
                self.damp(sh, Damping::ShortRest, ta, t1);
            }
            let locate = placing
                && self
                    .s
                    .crossings
                    .any_watching_part(self.elements, self.part.elements.start);
            let stages_now = part.stages();
            let share = if whole { 1.0 } else { length / h };
            let looks = ladder.is_none() && !stiff && self.s.guard.looks(kind, ta, h, share);
            let kept = short || stiff || ladder.is_some();
            let mut save = kept
                || locate
                    && (stage_history
                        || stages_now[..stages_now.len() - 1].iter().any(|s| s.commit));
            if save && first.crossing.is_none() {
                self.save(links, false);
            }
            if first.crossing.is_none() && (kept || looks) {
                start.clear();
                start.extend_from_slice(self.x);
            }
            self.s.crossings.start_solved = after_action && start_solved;
            let near = !whole && after_action && length < SAFE_PART * h;
            self.s.crossings.near_action =
                near && ladder.as_ref().is_none_or(|l| l.is_shortest(length));
            self.s.crossings.contacts_last =
                near || !whole && ladder.is_some() && length < SAFE_PART * h;
            if stiff {
                self.s.row_share = Some(length / refused.1);
            }
            let known = !after_action || start_solved;
            self.note_segments(sh, kind);
            self.s.guard.short_parts = ladder.is_some();
            // A short part had too large an error.
            let mut again = false;
            let mut refusal = false;
            let solved = if let Err(e) = self.matrix(sh, links, part.alpha(), dirty, ta) {
                refusal = true;
                Err(e)
            } else if first.crossing.is_some() {
                Ok(first.crossing.take())
            } else if let Some(l) = ladder.as_mut().filter(|_| !stiff) {
                let at = (ta, te, t1);
                let tried = self.attempt_short(sh, links, stages_now, l, at, locate, known, stop);
                tried.map(|found| {
                    again = found.is_none();
                    found.flatten()
                })
            } else {
                self.attempt_guarded(
                    sh,
                    links,
                    &part,
                    looks.then_some(kind),
                    (ta, te, t1),
                    locate,
                    known,
                    Some(stop),
                    (&mut save, &start),
                )
            };
            if stiff {
                self.s.row_share = None;
            }
            dirty = false;
            let found = match solved {
                Ok(found) => found,
                Err(e)
                    if rung
                        && !stiff
                        && e.is_refusal()
                        && self.lu.forget_refusal()
                        && ladder.as_mut().is_some_and(|l| {
                            l.too_short(length, sh.method == openkeito_model::Method::Trapezoidal)
                        }) =>
                {
                    self.save(links, true);
                    self.x.copy_from_slice(&start);
                    self.start_again();
                    self.s.guard.follow_no_more();
                    self.s.alpha = f64::NAN;
                    dirty = true;
                    continue;
                }
                Err(_) if !whole && (kept || refusal) && !(stiff && refused.1 >= h) => {
                    // See `Simulator::step_split`.
                    if ladder.is_some() {
                        self.lu.forget_refusal();
                    }
                    if kept {
                        self.save(links, true);
                        self.x.copy_from_slice(&start);
                    }
                    self.start_again();
                    self.s.alpha = f64::NAN;
                    dirty = true;
                    let before = if stiff { refused.1 } else { length };
                    refused = (ta, wider(before, h));
                    self.damp(sh, reason(), ta, t1);
                    continue;
                }
                Err(e) => return Err(e),
            };
            if std::mem::take(&mut self.s.guard.divide) {
                self.tally.counts.overshoots += 1;
                self.s.guard.follow(t1, h, sh.method);
                ladder = Some(Ladder::new(h, min_part));
                again = true;
            }
            if again {
                self.x.copy_from_slice(&start);
                self.start_again();
                continue;
            };
            match found {
                Some(theta) if theta < stop => {
                    if save {
                        self.save(links, true);
                    }
                    let mut t_star = ta;
                    // As in `Simulator::step_split`: in a part shorter than the
                    // shortest one, `min_part` reaches past its end.
                    let mut theta_max = if short {
                        theta.max(0.0)
                    } else {
                        theta + min_part / length
                    };
                    if theta * length > min_part {
                        t_star = ta + theta * length;
                    }
                    if t_star > ta {
                        self.tally.split = true;
                        let places = (ta, t_star, min_part, theta_max);
                        let known = !after_action;
                        let short_parts = ladder.is_some();
                        let placed = self.solve_to_crossing(
                            sh,
                            links,
                            kind,
                            places,
                            t1,
                            known,
                            looks,
                            short_parts,
                            &mut save,
                        )?;
                        if std::mem::take(&mut self.s.guard.divide) {
                            self.tally.counts.overshoots += 1;
                            self.s.guard.follow(t1, h, sh.method);
                            ladder = Some(Ladder::new(h, min_part));
                            self.x.copy_from_slice(&start);
                            self.start_again();
                            continue;
                        }
                        if let Some(earlier) = placed {
                            (t_star, theta_max) = earlier;
                        }
                    }
                    let again = t_star == ta;
                    if !again {
                        after_action = false;
                        opened_at_zero = false;
                        cut = false;
                    }
                    taken_again |= again;
                    if !again {
                        self.watch_reversals(sh, ta, t_star);
                        self.s.instant.moves_on();
                        self.s.crossings.moves_on();
                    }
                    self.s.instant.again = again;
                    let probe = probe_at(t_star, &ladder);
                    let r = self.act(
                        sh,
                        links,
                        t_star,
                        rest_at(t_star, &ladder),
                        Some(theta_max),
                        None,
                        &probe,
                    )?;
                    instants += 1;
                    after_action |= r.changed;
                    opened_at_zero |= r.opened_at_zero;
                    cut |= r.cut;
                    if r.changed {
                        opened = r.opened;
                        dirty = !r.fresh;
                    }
                    self.s.instant.again = false;
                    if r.changed {
                        start_solved = r.fresh && again;
                    }
                    ta = t_star;
                }
                _ => {
                    if stiff {
                        for e in self.elements.iter_mut() {
                            e.keep_share(length / refused.1);
                        }
                        self.s.moved.stiff(ta, te, refused.1);
                    }
                    self.watch_reversals(sh, ta, te);
                    self.s.instant.moves_on();
                    self.s.crossings.moves_on();
                    if te == t1 {
                        if let Some(l) = ladder {
                            let (rest, lost) = l.end_step(h);
                            self.s.guard.ladder = rest;
                            self.tally.counts.unresolved += u64::from(lost);
                        }
                        break;
                    }
                    if rung && found.is_none() {
                        start_solved = false;
                        after_action = false;
                        opened_at_zero = false;
                        (opened, cut) = (false, false);
                        ta = te;
                        continue;
                    }
                    let probe = probe_at(te, &ladder);
                    let r = self.act(
                        sh,
                        links,
                        te,
                        rest_at(te, &ladder),
                        found.map(|_| 1.0),
                        gate,
                        &probe,
                    )?;
                    instants += 1;
                    after_action = r.changed;
                    opened_at_zero = r.opened_at_zero;
                    opened = r.opened;
                    cut = r.cut;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    if taken_again && !r.changed && !self.after_corner(sh, te) {
                        // See `Simulator::step_split`.
                        self.damp(sh, Damping::SettledAgain, te, t1);
                    }
                    start_solved = false;
                    ta = te;
                }
            }
        }
        Ok(())
    }
}

/// `flags` as `n` flags all false, whatever the last step left in the vector
/// (the diodes `settle` changed, which `not_settled` names).
fn reset_flags(flags: &mut Vec<bool>, n: usize) {
    flags.clear();
    flags.resize(n, false);
}

/// Whether `state` (`n` diode states) is one of the states of `visited`,
/// which holds the states tried by `settle` one after the other, `n` each.
/// With no diodes (`n` = 0) every state is the one already tried.
fn states_seen(visited: &[i8], n: usize, state: &[i8]) -> bool {
    n == 0 || visited.chunks_exact(n).any(|v| v == state)
}

/// The random circuits of `tests/random_parts.rs`.
#[cfg(test)]
#[path = "../../tests/common/random_rings.rs"]
mod random_rings;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn the_changed_diodes_of_a_step_do_not_carry_over_to_the_next() {
        // A step that settled leaves flags set in the vector the part
        // keeps; the next step names only the diodes it changes itself.
        let mut flags = vec![true, false, true, true];
        for n in [4, 2, 6, 0, 3] {
            flags.iter_mut().for_each(|f| *f = true);
            reset_flags(&mut flags, n);
            assert_eq!(flags, vec![false; n], "n = {n}");
        }
    }

    #[test]
    fn the_flat_list_of_tried_states_finds_a_cycle_like_a_list_of_vectors() {
        // Three diodes: the states tried are (0,1,0), (1,1,0) and (1,-1,0).
        let tried: [[i8; 3]; 3] = [[0, 1, 0], [1, 1, 0], [1, -1, 0]];
        let flat: Vec<i8> = tried.iter().flatten().copied().collect();
        for state in &tried {
            assert!(states_seen(&flat, 3, state), "{state:?}");
        }
        // States that are not there, also those that only match across the
        // border of two states (1,0,1 is made of the end of the first state
        // and the start of the second).
        for state in [[0, 0, 0], [1, 0, 1], [-1, 1, 0], [1, -1, 1]] {
            assert!(!states_seen(&flat, 3, &state), "{state:?}");
            let by_vectors = tried.iter().any(|v| v[..] == state[..]);
            assert_eq!(states_seen(&flat, 3, &state), by_vectors);
        }
        // No diodes: the empty state is the one tried.
        assert!(states_seen(&[], 0, &[]));
        // A single diode.
        assert!(states_seen(&[1, 0], 1, &[0]) && !states_seen(&[1, 0], 1, &[-1]));
    }

    /// The choice among `ladder` with the lengths of a run of `steps` steps.
    fn choice(ladder: &[usize], guess: usize, steps: u64) -> ThreadChoice {
        ThreadChoice::new(ladder.to_vec(), guess, Schedule::of_run(steps), false)
    }

    const LADDER: [usize; 8] = [1, 2, 4, 6, 8, 12, 16, 24];

    /// The time of a step in seconds from a table of microseconds per number
    /// of threads.
    fn table(us: &'static [(usize, f64)]) -> impl Fn(usize) -> f64 {
        move |n| {
            us.iter()
                .find(|&&(k, _)| k == n)
                .unwrap_or_else(|| panic!("no time for {n} threads"))
                .1
                * 1e-6
        }
    }

    /// Solves steps, the time of each given by `time(threads, steps measured
    /// so far)`, until `searches` searches are done.
    fn drive(c: &mut ThreadChoice, searches: u64, time: impl Fn(usize, u64) -> f64) {
        for _ in 0..10_000_000 {
            if c.searches >= searches {
                return;
            }
            if let Some(counted) = c.begin() {
                c.end(counted, time(c.threads, c.measured_steps));
            }
        }
        panic!("the search does not end");
    }

    /// Solves steps until the segment being measured ends: the threads that
    /// solved it and its steps.
    fn segment(c: &mut ThreadChoice, mut time: impl FnMut(usize) -> f64) -> (usize, u32) {
        let mut steps = 0;
        loop {
            if let Some(counted) = c.begin() {
                let n = c.threads;
                c.end(counted, time(n));
                steps += 1;
                if c.step == 0 {
                    return (n, steps);
                }
            }
        }
    }

    fn chosen(ladder: &[usize], guess: usize, time: impl Fn(usize) -> f64) -> ThreadChoice {
        let mut c = choice(ladder, guess, 1_000_000);
        drive(&mut c, 1, |n, _| time(n));
        c
    }

    #[test]
    fn the_ladder_leaves_out_counts_that_do_not_relieve_the_heaviest_thread() {
        // 8 equal parts: 6 threads leave a thread with 2 parts, as 4 do.
        assert_eq!(ThreadChoice::ladder_of(8, &[10; 8]), [1, 2, 4, 8]);
        // 21 equal parts on 21 threads: 16 leaves 2, as 12 does.
        assert_eq!(
            ThreadChoice::ladder_of(21, &[10; 21]),
            [1, 2, 4, 6, 8, 12, 21]
        );
        // One part that is heavy: from 6 threads on, it is alone on one.
        let mut work = vec![5; 27];
        work[0] = 40;
        assert_eq!(ThreadChoice::ladder_of(24, &work), [1, 2, 4, 6]);
        // One thread leaves one candidate. The pool is the top of the ladder
        // when it relieves the heaviest thread (not in the heavy-part case
        // above, where only 1 to 6 remain).
        assert_eq!(ThreadChoice::ladder_of(1, &[10; 4]), [1]);
        assert_eq!(ThreadChoice::ladder_of(3, &[10; 3]), [1, 2, 3]);
        assert_eq!(
            ThreadChoice::ladder_of(24, &[10; 70]),
            [1, 2, 4, 6, 8, 12, 16, 24]
        );
        // The pool of a number given as `threads: N` is the top.
        assert_eq!(ThreadChoice::ladder_of(5, &[10; 70]), [1, 2, 4, 5]);
    }

    #[test]
    fn the_search_starts_at_the_guess_and_the_warm_up_is_on_the_top() {
        let c = choice(&LADDER, 13, 1_000_000);
        assert_eq!(c.report().map(|r| r.guess), None);
        assert_eq!(c.ladder[c.guess], 12);
        assert_eq!(c.threads, 24);
        let c = choice(&LADDER, 0, 1_000_000);
        assert_eq!(c.ladder[c.guess], 1);
        let c = choice(&LADDER, 1000, 1_000_000);
        assert_eq!(c.ladder[c.guess], 24);
        let mut c = choice(&LADDER, 12, 1_000_000);
        for _ in 0..ThreadChoice::WARMUP {
            assert_eq!(c.begin(), None);
            assert_eq!(c.threads, 24);
        }
        assert_eq!(c.begin(), Some(false));
        assert_eq!(c.threads, 12);
    }

    #[test]
    fn a_u_shape_finds_its_bottom() {
        // Many parts: 1 thread 4.5 times slower than 16, 24 a little slower.
        let c = chosen(
            &LADDER,
            12,
            table(&[
                (1, 300.0),
                (2, 193.0),
                (4, 120.0),
                (6, 90.0),
                (8, 77.0),
                (12, 73.0),
                (16, 67.0),
                (24, 72.0),
            ]),
        );
        assert_eq!(c.threads, 16);
        let r = c.report().expect("a search");
        assert_eq!(r.threads, 16);
        assert_eq!(r.decisions.len(), 1);
        assert_eq!(r.decisions[0].us_per_step[&16], 67.0);
        assert_eq!(r.decisions[0].stopped, [1]);
    }

    #[test]
    fn more_threads_that_only_cost_leave_one() {
        // Small parts: 1 thread is best and 2 are much slower, the rest
        // gain a little on 2.
        let c = chosen(
            &LADDER,
            4,
            table(&[
                (1, 45.0),
                (2, 81.0),
                (4, 67.0),
                (6, 63.0),
                (8, 58.0),
                (12, 59.0),
                (16, 57.0),
                (24, 57.0),
            ]),
        );
        assert_eq!(c.threads, 1);
    }

    #[test]
    fn a_plateau_is_stepped_over() {
        // 8 equal parts: 6 threads would equal 4, so the ladder goes 4, 8.
        let ladder = ThreadChoice::ladder_of(8, &[10; 8]);
        let c = chosen(
            &ladder,
            2,
            table(&[(1, 33.0), (2, 29.0), (4, 25.0), (8, 21.0)]),
        );
        assert_eq!(c.threads, 8);
    }

    #[test]
    fn the_fewest_threads_within_five_percent_win() {
        let times: &[(usize, f64)] = &[
            (1, 300.0),
            (2, 190.0),
            (4, 120.0),
            (6, 95.0),
            (8, 80.0),
            (12, 72.0),
            (16, 70.0),
            (24, 68.0),
        ];
        // 3 % faster on 24: not worth the threads.
        assert_eq!(chosen(&LADDER, 16, table(times)).threads, 16);
        // 6 % faster on 24: worth them.
        let faster: &[(usize, f64)] = &[
            (1, 300.0),
            (2, 190.0),
            (4, 120.0),
            (6, 95.0),
            (8, 80.0),
            (12, 75.0),
            (16, 70.0),
            (24, 66.0),
        ];
        assert_eq!(chosen(&LADDER, 16, table(faster)).threads, 24);
    }

    #[test]
    fn a_candidate_much_slower_stops_after_its_fastest_steps() {
        let mut c = choice(&LADDER, 12, 1_000_000);
        let time = table(&[(12, 73.0), (24, 73.0), (1, 292.0)]);
        // The guess is measured in full, the top too; one thread, 4 times
        // slower, ends after the steps that do not count and 8 that do.
        assert_eq!(segment(&mut c, &time), (12, 64));
        assert_eq!(segment(&mut c, &time), (24, 64));
        let (n, steps) = segment(&mut c, &time);
        assert_eq!(n, 1);
        assert_eq!(steps, ThreadChoice::SETTLE + ThreadChoice::MIN_STEPS as u32);
    }

    #[test]
    fn a_candidate_whose_steps_vary_stops_by_its_mean() {
        // Steps of 10 and 55 us against 20 us: the fastest is no slower than
        // the best, the mean is 1.6 times slower.
        let mut c = choice(&[1, 2, 4, 8], 8, 1_000_000);
        let mut flip = false;
        let mut time = |n: usize| {
            flip = !flip;
            if n == 1 {
                if flip {
                    10e-6
                } else {
                    55e-6
                }
            } else {
                20e-6
            }
        };
        let (n, _) = segment(&mut c, &mut time);
        assert_eq!(n, 8);
        let (n, steps) = segment(&mut c, &mut time);
        assert_eq!(n, 1);
        assert_eq!(
            steps,
            ThreadChoice::SETTLE + ThreadChoice::MEAN_STEPS as u32
        );
    }

    #[test]
    fn a_passing_slowness_of_the_best_is_made_good_by_the_duel() {
        // 16 threads are best (70), 24 a little slower (72). The first
        // segment, 16, runs 9 % slow. Alone that would give 24; the duel
        // measures both again and keeps the smaller time of each.
        let times = table(&[
            (1, 300.0),
            (2, 193.0),
            (4, 120.0),
            (6, 90.0),
            (8, 80.0),
            (12, 90.0),
            (16, 70.0),
            (24, 72.0),
        ]);
        let mut c = choice(&LADDER, 16, 1_000_000);
        drive(&mut c, 1, |n, measured| {
            if n == 16 && measured < 64 {
                76.5e-6
            } else {
                times(n)
            }
        });
        assert_eq!(c.threads, 16);
        let d = &c.report().expect("a search").decisions[0];
        assert_eq!(d.us_per_step[&16], 70.0);
        // The same on the short ladder [1, 16, 24] with no warm-up: the duel
        // between 16 and 24 again gives 16.
        let mut c = choice(&[1, 16, 24], 16, 1_000_000);
        c.schedule.warmup = 0;
        c.hold = 0;
        let slow = |n: usize, measured: u64| {
            if n == 16 && measured < 64 {
                76.5e-6
            } else {
                times(n)
            }
        };
        drive(&mut c, 1, slow);
        assert_eq!(c.threads, 16);
    }

    #[test]
    fn a_search_is_bounded() {
        // All candidates alike, the longest walk: the search and its warm-up
        // stay within WARMUP + 10 segments of SEG_MAX steps.
        let ladder = [1, 2, 4, 6, 8, 12, 16, 24];
        for us in [0.5, 1.0, 5.0, 70.0] {
            let mut c = choice(&ladder, 6, 1_000_000);
            drive(&mut c, 1, |_, _| us * 1e-6);
            assert!(c.seen <= (ThreadChoice::WARMUP + 10 * ThreadChoice::SEG_MAX) as u64);
            assert_eq!(c.threads, 1);
        }
        // A segment of steps that are very short ends at SEG_MAX.
        let mut c = choice(&ladder, 6, 1_000_000);
        assert_eq!(segment(&mut c, |_| 1e-6).1, ThreadChoice::SEG_MAX);
        // One of long steps at SEG_MIN.
        let mut c = choice(&ladder, 6, 1_000_000);
        assert_eq!(segment(&mut c, |_| 70e-6).1, ThreadChoice::SEG_MIN);
        // A run of 500 steps has segments of 32 steps at most.
        let mut c = choice(&ladder, 6, 500);
        assert_eq!(segment(&mut c, |_| 1e-6).1, 32);
        let mut c = choice(&ladder, 6, 500);
        assert_eq!(segment(&mut c, |_| 70e-6).1, 32);
        // 20000 steps: 500.
        assert_eq!(Schedule::of_run(20_000).seg_max, 500);
        assert_eq!(Schedule::of_run(20).seg_max, 32);
        assert_eq!(Schedule::of_run(1_000_000).seg_max, 512);
    }

    #[test]
    fn the_choice_holds_and_the_search_starts_again_from_it() {
        let times = table(&[(1, 40.0), (2, 30.0), (4, 20.0), (8, 21.0)]);
        let mut c = choice(&[1, 2, 4, 8], 2, 1_000_000);
        drive(&mut c, 1, |n, _| times(n));
        assert_eq!(c.threads, 4);
        // HOLD steps with no time taken, on the choice.
        let mut quiet = 0;
        let counted = loop {
            match c.begin() {
                None => {
                    quiet += 1;
                    assert_eq!(c.threads, 4);
                }
                Some(counted) => break counted,
            }
        };
        assert_eq!(quiet, ThreadChoice::HOLD);
        // The next search measures the choice, the top, then one thread.
        let mut seen = vec![c.threads];
        c.end(counted, times(c.threads));
        while c.step != 0 {
            let counted = c.begin().expect("measuring");
            c.end(counted, times(c.threads));
        }
        for _ in 0..2 {
            seen.push(segment(&mut c, &times).0);
        }
        assert_eq!(seen, [4, 8, 1]);
    }

    #[test]
    fn the_decisions_kept_are_the_first_eight() {
        let times = table(&[(1, 40.0), (2, 30.0), (4, 20.0), (8, 21.0)]);
        let mut c = choice(&[1, 2, 4, 8], 2, 1_000_000);
        c.schedule.hold = 0;
        drive(&mut c, 8, |n, _| times(n));
        let r = c.report().expect("searches");
        assert_eq!(
            (r.searches, r.decisions.len(), r.decisions_truncated),
            (8, 8, false)
        );
        drive(&mut c, 11, |n, _| times(n));
        let r = c.report().expect("searches");
        assert_eq!(
            (r.searches, r.decisions.len(), r.decisions_truncated),
            (11, 8, true)
        );
        assert_eq!(r.threads, 4);
        assert_eq!(r.candidates, [1, 2, 4, 8]);
        assert!(r.measured_steps >= 11 * 3 * 16);
        assert!(r.decisions.windows(2).all(|w| w[0].step < w[1].step));
        // The record goes to JSON with the numbers of threads as keys.
        let text = serde_json::to_string(&r.decisions[0]).expect("json");
        assert!(text.contains("\"us_per_step\":{\"1\":"), "{text}");
    }

    #[test]
    fn a_run_that_never_finishes_a_search_reports_nothing() {
        let mut c = choice(&LADDER, 12, 1_000_000);
        for _ in 0..100 {
            if let Some(counted) = c.begin() {
                c.end(counted, 70e-6);
            }
        }
        assert_eq!(c.report(), None);
    }

    /// A ring of buses joined by Bergeron lines, a load on every bus, a
    /// source on every fourth, and a fault: parts that switch.
    fn ring(n: usize) -> Value {
        let w = 2.0 * std::f64::consts::PI * 50.0;
        let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
            "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
        let mut c = Vec::new();
        for k in 0..n {
            c.push(json!({"type": "bergeron_line", "name": format!("L{k}"),
                "buses": [format!("b{k}"), format!("b{}", (k + 1) % n)], "length_km": 10.0,
                "per_km": per_km}));
            let (p, q, v) = (10e6, 3e6, 66e3);
            let s2 = p * p + q * q;
            let (r, x) = (v * v * p / s2, v * v * q / s2);
            c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [format!("b{k}"), "gnd"],
                "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / w, "r0_ohm": r, "l0_h": x / w}}));
            if k % 4 == 0 {
                c.push(json!({"type": "three_phase_source", "name": format!("G{k}"), "bus": format!("g{k}"),
                    "line_voltage_rms_v": 11e3, "frequency_hz": 50.0,
                    "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": 0.1 / w, "r0_ohm": 0.01, "l0_h": 0.1 / w}}));
                c.push(json!({"type": "three_phase_transformer", "name": format!("T{k}"),
                    "buses": [format!("b{k}"), format!("g{k}")],
                    "vector_group": "YNd11", "rated_voltage_kv": [66.0, 11.0], "rated_power_mva": 100.0,
                    "rated_frequency_hz": 50.0, "impedance_percent": 12.0, "resistance_percent": 0.3,
                    "no_load_current_percent": 0.2, "no_load_loss_kw": 50.0}));
            }
        }
        c.push(
            json!({"type": "fault", "name": "F1", "bus": format!("b{}", n / 2),
            "phases": ["a", "b", "c"], "ground": true, "start_time_s": 2e-3, "clear_time_s": 6e-3}),
        );
        json!({
            "format": "openkeito-model", "version": "0.21",
            "simulation": {"time_step_s": 10e-6, "end_time_s": 0.012, "method": "2s-dirk",
                           "initialization": "steady_state", "partitioning": "every_line",
                           "threads": "auto"},
            "components": c,
            "outputs": [{"type": "bus_voltage", "bus": format!("b{}", n / 2)},
                        {"type": "bus_voltage", "bus": "b1"},
                        {"type": "branch_current", "component": "L0"},
                        {"type": "branch_current", "component": "T0"}],
        })
    }

    /// How a run of the tests solves the parts of its steps.
    #[derive(Clone, Copy)]
    struct Way {
        /// Exactly this many threads (`use_threads`), or up to this many as
        /// the search for the threads chooses.
        threads: usize,
        exact: bool,
        /// The lengths of the search (`FORCED_SCHEDULE`) and the windows
        /// at the end of which the groups change (`FORCED_BALANCE`).
        schedule: Option<Schedule>,
        balance: Option<u32>,
        /// The order of the parts (`Simulator::with_part_order`).
        order: u64,
    }

    impl Way {
        fn exact(threads: usize) -> Way {
            Way {
                threads,
                exact: true,
                schedule: None,
                balance: None,
                order: 0,
            }
        }
    }

    /// The groups made at the changes of a run, with their steps.
    type History = Vec<(u64, Vec<Vec<usize>>)>;

    /// Rows, events and counts of a run of `model` in `way`, what the run
    /// reports, and the groups made at its changes.
    fn run_way(model: &Value, way: Way) -> (String, RunStats, History) {
        let (rows, stats, sim) = run_kept(model, way);
        let history = sim
            .each
            .as_ref()
            .map(|e| e.balance.history.clone())
            .unwrap_or_default();
        (rows, stats, history)
    }

    /// `run_way` with the simulator after the run.
    fn run_kept(model: &Value, way: Way) -> (String, RunStats, Simulator) {
        run_searching(model, way, None)
    }

    /// `run_kept` with the search for the threads as often as `search`, or
    /// as a run that does not say.
    fn run_searching(
        model: &Value,
        way: Way,
        search: Option<ThreadSearch>,
    ) -> (String, RunStats, Simulator) {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .with_part_order(way.order);
        if way.exact {
            sim.use_threads(way.threads);
        } else {
            sim.set_threads(way.threads);
        }
        if let Some(search) = search {
            sim.set_thread_search(search);
        }
        FORCED_SCHEDULE.with(|f| f.set(way.schedule));
        FORCED_BALANCE.with(|f| f.set(way.balance));
        let mut rows = Vec::new();
        let mut sink = |t: f64, row: &[f64]| {
            rows.push((
                t.to_bits(),
                row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ));
            Ok(())
        };
        // The loop of `Simulator::run`, which keeps the simulator.
        let mut stats = RunStats::default();
        let result =
            sim.run_loop_with_controller(&mut sink, 1, &mut super::super::NoController, &mut stats);
        FORCED_SCHEDULE.with(|f| f.set(None));
        FORCED_BALANCE.with(|f| f.set(None));
        result.expect("the run completes");
        let events: Vec<_> = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        let counts = (
            stats.steps,
            stats.rows,
            stats.factorizations,
            stats.solves,
            stats.resolves,
            stats.instants_within_steps,
            stats.split_steps,
            stats.steps_solved_by_parts,
            stats.max_condition_estimate.to_bits(),
            stats.parts,
        );
        (format!("{rows:?}\n{events:?}\n{counts:?}"), stats, sim)
    }

    /// Rows, events and counts of a run of `model` on one thread
    /// (`exact`) or with the search for the threads, the search taking
    /// `forced` as its lengths.
    fn run_ring(
        model: &Value,
        exact: bool,
        forced: Option<Schedule>,
    ) -> (String, Option<ThreadChoiceReport>) {
        let way = Way {
            threads: if exact { 1 } else { usize::MAX },
            exact,
            schedule: forced,
            balance: None,
            order: 0,
        };
        let (rows, stats, _) = run_way(model, way);
        (rows, stats.thread_choice)
    }

    #[test]
    fn changing_the_threads_every_few_steps_changes_nothing() {
        // Segments of 2 and 3 steps and a hold of 3: the threads, and with
        // them the groups of parts, change every few steps through the run.
        let model = ring(12);
        let (one, none) = run_ring(&model, true, None);
        assert_eq!(none, None);
        for (seg, hold) in [(2, 3), (3, 5), (2, 0)] {
            let forced = Schedule {
                warmup: 0,
                settle: 0,
                hold,
                seg_min: seg,
                seg_max: seg,
                seg_time: 0.0,
            };
            let (rows, report) = run_ring(&model, false, Some(forced));
            assert!(rows == one, "segments of {seg} steps, hold {hold}");
            if crate::available_threads() > 1 {
                let report = report.expect("a search");
                assert!(report.searches > 10, "{report:?}");
                assert!(report.candidates.len() > 1);
            }
        }
    }

    #[test]
    fn a_search_made_once_holds_its_choice() {
        let mut c = choice(&[1, 2, 4, 8], 2, 1_000_000);
        c.once = true;
        let times = table(&[(1, 40.0), (2, 30.0), (4, 20.0), (8, 21.0)]);
        drive(&mut c, 1, |n, _| times(n));
        assert_eq!(c.threads, 4);
        for _ in 0..3 * ThreadChoice::HOLD {
            assert_eq!(c.begin(), None);
            assert_eq!(c.threads, 4);
        }
        // Chunks of steps neither, and new weights leave the candidates.
        for _ in 0..3 {
            assert_eq!(c.holding_steps(), u64::MAX);
            c.advance_hold(ThreadChoice::HOLD as u64);
        }
        c.reladder(vec![1, 2]);
        assert_eq!(c.begin(), None);
        let report = c.report().expect("a search");
        assert_eq!((report.searches, report.threads), (1, 4));
        assert_eq!(report.candidates, [1, 2, 4, 8]);
    }

    #[test]
    fn how_often_the_threads_are_searched_changes_nothing() {
        // A hold of 3 steps, so that a run that searches again does so many
        // times.
        let model = ring(12);
        let forced = Schedule {
            warmup: 0,
            settle: 0,
            hold: 3,
            seg_min: 2,
            seg_max: 2,
            seg_time: 0.0,
        };
        let run = |search| {
            let way = Way {
                threads: usize::MAX,
                exact: false,
                schedule: Some(forced),
                balance: Some(7),
                order: 0,
            };
            let (rows, stats, _) = run_searching(&model, way, search);
            (rows, stats)
        };
        let (unsaid, default) = run(None);
        let (repeat, repeated) = run(Some(ThreadSearch::Repeat));
        let (once, single) = run(Some(ThreadSearch::Once));
        let (off, fixed) = run(Some(ThreadSearch::Off));
        assert!(unsaid == repeat && once == repeat && off == repeat);
        assert_eq!(fixed.thread_choice, None);
        assert_eq!(fixed.threads, crate::available_threads().min(fixed.parts));
        if crate::available_threads() > 1 {
            // A run that does not say repeats the search.
            assert!(default.thread_choice.expect("a search").searches > 10);
            assert!(repeated.thread_choice.expect("a search").searches > 10);
            assert_eq!(single.thread_choice.expect("a search").searches, 1);
        }
    }

    /// The run of `model` on up to `threads` threads, searched as often as
    /// `search`, with the steps over the whole circuit or part by part.
    fn run_asked(model: &Value, threads: usize, search: ThreadSearch, whole: bool) -> RunStats {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .with_whole_switching(whole);
        sim.set_threads(threads);
        sim.set_thread_search(search);
        let (stats, result) = sim.run_with_stats(|_, _| Ok(()));
        result.expect("the run completes");
        stats
    }

    /// Without a search every step is solved on the threads asked for, but
    /// on no more than one per logical processor and one per part.
    #[test]
    fn without_a_search_the_machine_and_the_parts_still_limit_the_threads() {
        let cores = crate::available_threads();
        let mut model = ring((cores + 1).max(4));
        model["simulation"]["end_time_s"] = 1e-3.into();
        for whole in [false, true] {
            let run = |threads| run_asked(&model, threads, ThreadSearch::Off, whole);
            let all = run(usize::MAX);
            assert!(all.parts > cores);
            assert_eq!(all.threads, cores);
            assert_eq!(run(cores + 7).threads, cores);
            assert_eq!(run(2).threads, cores.min(2));
        }
    }

    /// Without a search the threads asked for solve the steps also when the
    /// parts are too small for them to pay off, where a run that may choose
    /// takes one.
    #[test]
    fn without_a_search_small_parts_take_the_threads_asked_for() {
        let mut model = ring(4);
        model["simulation"]["end_time_s"] = 1e-3.into();
        let run = |search| run_asked(&model, 2, search, true);
        assert_eq!(run(ThreadSearch::Repeat).threads, 1);
        assert_eq!(run(ThreadSearch::Once).threads, 1);
        let two = crate::available_threads().min(2);
        assert_eq!(run(ThreadSearch::Off).threads, two);
    }

    /// W301 is about the circuit, not about the search: threads asked for in
    /// a circuit of one part are told in every way.
    #[test]
    fn a_circuit_of_one_part_warns_of_its_threads_with_and_without_a_search() {
        let mut model = ring(4);
        model["simulation"]["end_time_s"] = 1e-4.into();
        model["simulation"]["partitioning"] = "off".into();
        for search in [ThreadSearch::Repeat, ThreadSearch::Once, ThreadSearch::Off] {
            let warned = |threads| {
                let stats = run_asked(&model, threads, search, false);
                assert_eq!((stats.parts, stats.threads), (1, 1));
                stats.warnings.iter().any(|w| w.code == "W301")
            };
            assert!(warned(2) && !warned(1), "{search:?}");
        }
    }

    #[test]
    fn a_run_of_the_search_has_a_report() {
        let model = ring(12);
        let forced = Schedule {
            warmup: 0,
            settle: 0,
            hold: 5,
            seg_min: 3,
            seg_max: 3,
            seg_time: 0.0,
        };
        let (_, report) = run_ring(&model, false, Some(forced));
        if crate::available_threads() > 1 {
            let r = report.expect("a search");
            assert!(r.candidates.contains(&r.threads));
            assert!(r.candidates.contains(&r.guess));
            assert!(r.measured_steps <= 1200);
            assert_eq!(r.decisions.len(), 8);
            assert!(r.decisions_truncated);
        }
    }

    /// A balance over parts of `work`, with the windows of a run.
    fn balance(work: &[usize]) -> PartBalance {
        PartBalance::new(work.to_vec(), false)
    }

    /// Events of every part, as the threads that solve them add them.
    fn add_events(b: &PartBalance, events: &[u64]) {
        for (slot, &e) in b.events.iter().zip(events) {
            slot.0.fetch_add(e, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Ends `steps` steps on `threads` threads (none: a search measures
    /// them): the changes of the groups.
    fn end_steps(
        b: &mut PartBalance,
        groups: &mut Vec<Vec<usize>>,
        threads: Option<usize>,
        steps: u32,
    ) -> u32 {
        (0..steps)
            .filter(|&k| b.end_step(u64::from(k), threads, groups))
            .count() as u32
    }

    #[test]
    fn groups_are_made_by_weight_with_ties_in_the_order_of_the_parts() {
        // Equal weights: in turn, in the order of the parts.
        assert_eq!(groups_of(&[1; 6], 2), [vec![0, 2, 4], vec![1, 3, 5]]);
        assert_eq!(groups_of(&[7; 5], 3), [vec![0, 3], vec![1, 4], vec![2]]);
        // The heaviest first (the first of equal ones), each to the
        // lightest group (the first of equal ones).
        assert_eq!(
            groups_of(&[1, 4, 1, 1, 4, 1], 2),
            [vec![0, 1, 3], vec![2, 4, 5]]
        );
        // Fewer parts than threads: one group per part.
        assert_eq!(groups_of(&[1, 2], 4), [vec![1], vec![0]]);
    }

    #[test]
    fn the_events_count_with_three_parts_per_thread() {
        let b = balance(&[1; 6]);
        assert!(b.applies(2));
        assert!(!b.applies(3));
        assert!(!b.applies(1));
        assert!(!balance(&[1; 5]).applies(2));
        let b = balance(&[1; 24]);
        assert!(b.applies(8) && !b.applies(9));
        // Not a step counted: no report.
        assert_eq!(b.report(), None);
    }

    #[test]
    fn the_weight_of_a_part_is_its_work_times_one_and_four_events_per_step() {
        let mut b = balance(&[3, 1, 2]);
        add_events(&b, &[512, 0, 128]);
        // In WINDOW steps: WINDOW x work x (1 + 4 x events per step).
        assert_eq!(b.window_weights(512), [512 * 3 * 5, 512, 512 * 2 * 2]);
        // The window after it has no events yet.
        assert_eq!(b.window_weights(512), [512 * 3, 512, 512 * 2]);
    }

    #[test]
    fn the_groups_change_when_the_largest_load_drops_by_more_than_a_tenth() {
        // Parts 0 and 2 switch, a events each in the window, and are in the
        // same group by work. The groups by the events put them apart: the
        // largest load (x WINDOW) from 1536 + 8a to 1536 + 4a, which is
        // below nine tenths from a = 49 on.
        for (a, change) in [(48, false), (49, true)] {
            let mut b = balance(&[1; 6]);
            let mut groups = Vec::new();
            assert!(!b.end_step(0, Some(2), &mut groups));
            assert_eq!(groups, [vec![0, 2, 4], vec![1, 3, 5]]);
            add_events(&b, &[a, 0, a, 0, 0, 0]);
            let changes = end_steps(&mut b, &mut groups, Some(2), PartBalance::WINDOW - 1);
            assert_eq!(changes, u32::from(change), "{a} events");
            let r = b.report().expect("steps counted");
            assert_eq!((r.windows, r.regroups), (1, u64::from(change)));
            let a = a as f64;
            if change {
                assert_eq!(groups, [vec![0, 1, 4], vec![2, 3, 5]]);
                assert_eq!(r.weights, "events");
                assert_eq!(r.last_group_loads, [3.0 + a / 128.0; 2]);
                assert!(b.learned.is_some());
            } else {
                assert_eq!(groups, [vec![0, 2, 4], vec![1, 3, 5]]);
                assert_eq!(r.weights, "work");
                assert_eq!(r.last_group_loads, [3.0 + a / 64.0, 3.0]);
                assert!(b.learned.is_none());
            }
            // The next window has no events: the groups stay.
            assert_eq!(
                end_steps(&mut b, &mut groups, Some(2), PartBalance::WINDOW),
                0
            );
            assert_eq!(b.windows, 2);
        }
    }

    #[test]
    fn a_window_counts_only_steps_on_the_same_threads_while_the_choice_holds() {
        // Parts 0 and 2 would be put apart at the end of a window.
        let heavy = [200, 0, 200, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let zero = |b: &PartBalance| {
            b.events
                .iter()
                .all(|s| s.0.load(std::sync::atomic::Ordering::Relaxed) == 0)
        };
        let window = PartBalance::WINDOW;
        let mut b = balance(&[1; 12]);
        let mut groups = Vec::new();
        // A search measures a step in the middle of a window: the window
        // starts again, without its events.
        end_steps(&mut b, &mut groups, Some(2), 1);
        add_events(&b, &heavy);
        end_steps(&mut b, &mut groups, Some(2), 300);
        end_steps(&mut b, &mut groups, None, 1);
        assert_eq!((b.steps, b.threads), (0, 0));
        assert!(zero(&b));
        assert_eq!(end_steps(&mut b, &mut groups, Some(2), window - 1), 0);
        assert_eq!(b.windows, 0);
        assert_eq!(end_steps(&mut b, &mut groups, Some(2), 1), 0);
        assert_eq!((b.windows, b.regroups), (1, 0));
        // Other threads in the middle of a window: a new window on them.
        end_steps(&mut b, &mut groups, Some(2), 1);
        add_events(&b, &heavy);
        end_steps(&mut b, &mut groups, Some(2), 300);
        end_steps(&mut b, &mut groups, Some(4), 1);
        assert_eq!((b.steps, b.threads, groups.len()), (1, 4, 4));
        assert!(zero(&b));
        assert_eq!(end_steps(&mut b, &mut groups, Some(4), window - 1), 0);
        assert_eq!((b.windows, b.regroups), (2, 0));
        // A whole window with the events: the groups change once.
        add_events(&b, &heavy);
        assert_eq!(end_steps(&mut b, &mut groups, Some(4), window), 1);
        assert_eq!((b.windows, b.regroups), (3, 1));
        // Groups made for other threads take the weights learned.
        assert_eq!(b.groups(2), groups_of(b.learned.as_ref().unwrap(), 2));
        assert_ne!(b.groups(2), groups_of(&b.work, 2));
        assert!(b.by_events);
        // Not for threads with fewer than three parts each.
        assert_eq!(b.groups(6), groups_of(&b.work, 6));
        assert!(!b.by_events);
    }

    #[test]
    fn the_next_search_takes_the_candidates_of_the_learned_weights() {
        // Eight parts alike: 6 threads leave 2 parts to a thread, as 4 do.
        assert_eq!(ThreadChoice::ladder_of(8, &[1; 8]), [1, 2, 4, 8]);
        // Parts 0 and 4 four times as heavy: 8 threads leave a thread as
        // busy as 4 do.
        let w = [4, 1, 1, 1, 4, 1, 1, 1];
        assert_eq!(
            ThreadChoice::ladder_by(8, &w, |n| groups_of(&w, n)),
            [1, 2, 4]
        );
        let times = table(&[(1, 40.0), (2, 30.0), (4, 20.0), (8, 21.0)]);
        let mut c = choice(&[1, 2, 4, 8], 2, 1_000_000);
        drive(&mut c, 1, |n, _| times(n));
        assert_eq!(c.threads, 4);
        // While the choice holds: the candidates of the next search, which
        // starts from the choice.
        assert!(c.begin().is_none());
        c.reladder(vec![1, 2, 4]);
        assert_eq!(c.ladder, [1, 2, 4]);
        assert_eq!(c.threads, 4);
        let counted = loop {
            if let Some(counted) = c.begin() {
                break counted;
            }
        };
        let mut seen = vec![c.threads];
        c.end(counted, times(c.threads));
        while c.step != 0 {
            let counted = c.begin().expect("measuring");
            c.end(counted, times(c.threads));
        }
        // In the middle of a search the candidates stay.
        c.reladder(vec![1, 8]);
        assert_eq!(c.ladder, [1, 2, 4]);
        seen.push(segment(&mut c, &times).0);
        assert_eq!(seen, [4, 1]);
        drive(&mut c, 2, |n, _| times(n));
        let r = c.report().expect("searches");
        assert_eq!((r.threads, r.guess), (4, 2));
        assert_eq!(r.candidates, [1, 2, 4]);
        assert!(!r.decisions[1].us_per_step.contains_key(&8));
        // A choice that is not a candidate any more: the next search
        // starts from the most threads below it.
        assert!(c.begin().is_none());
        c.reladder(vec![1, 2, 8]);
        while c.begin().is_none() {}
        assert_eq!(c.threads, 2);
    }

    /// The model of `benchmarks/` with eight PWM inverters on lines, each a
    /// part, solved for 1100 steps; the carriers of `fast` four times as
    /// fast.
    fn inverters(fast: &[usize]) -> Value {
        let mut model: Value = serde_json::from_str(include_str!(
            "../../../../benchmarks/models/pwm_inverters_8_divided.json"
        ))
        .expect("a model");
        model["simulation"]["end_time_s"] = json!(0.011);
        for k in fast {
            let carrier = model["controls"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| c["name"] == format!("carrier{k}"))
                .expect("a carrier");
            carrier["frequency_hz"] = json!(9800.0);
        }
        model
    }

    #[test]
    fn inverters_that_switch_more_are_put_apart_the_same_way_in_every_run() {
        // Inverters 1, 2, 4 and 6 (and their parts) are one group by work.
        let model = inverters(&[1, 2, 4, 6]);
        let (one, stats, _) = run_way(&model, Way::exact(1));
        assert_eq!(stats.part_balance, None);
        let (rows, stats, history) = run_way(&model, Way::exact(2));
        assert!(rows == one, "the rows on two threads");
        let r = stats.part_balance.expect("eight parts on two threads");
        assert_eq!((r.weights, r.windows), ("events", 2));
        assert!(r.regroups >= 1, "{r:?}");
        assert_eq!(r.last_group_loads.len(), 2);
        assert_eq!(history.len() as u64, r.regroups);
        // The same groups at the same steps in another run.
        let (again, _, history_again) = run_way(&model, Way::exact(2));
        assert!(again == one);
        assert_eq!(history_again, history);
        // Inverters alike: the groups by work stay.
        let (_, stats, _) = run_way(&inverters(&[]), Way::exact(2));
        let r = stats.part_balance.expect("eight parts on two threads");
        assert_eq!((r.weights, r.windows, r.regroups), ("work", 2, 0));
        // Eight parts on four threads: two parts per thread, no window.
        let (_, stats, _) = run_way(&model, Way::exact(4));
        assert_eq!(stats.part_balance, None);
    }

    #[test]
    fn the_groups_of_a_ring_by_work_stay() {
        // No part switches but the one with the fault.
        let (_, stats, history) = run_way(&ring(24), Way::exact(2));
        let r = stats.part_balance.expect("24 parts on two threads");
        assert_eq!((r.weights, r.windows, r.regroups), ("work", 2, 0));
        assert!(history.is_empty());
    }

    #[test]
    fn groups_that_change_at_every_window_change_nothing() {
        // The random rings of `random_parts.rs`, with the groups made again
        // every two steps (by weights turned around the parts, so that they
        // do change): on two and three threads exactly, and with the search
        // for the threads, whose candidates then change between searches.
        let searching = Schedule {
            warmup: 0,
            settle: 0,
            hold: 5,
            seg_min: 3,
            seg_max: 3,
            seg_time: 0.0,
        };
        let (mut divided, mut changes) = (0, 0);
        for seed in 0..40 {
            let model = super::random_rings::circuit(seed);
            let (one, stats, _) = run_way(&model, Way::exact(1));
            if stats.parts < 2 {
                continue;
            }
            divided += 1;
            let ways = [
                Way {
                    balance: Some(2),
                    ..Way::exact(2)
                },
                Way {
                    balance: Some(2),
                    ..Way::exact(3)
                },
                Way {
                    threads: 3,
                    exact: false,
                    schedule: Some(searching),
                    balance: Some(2),
                    order: 0,
                },
            ];
            for (k, way) in ways.into_iter().enumerate() {
                let (rows, stats, history) = run_way(&model, way);
                assert!(rows == one, "seed {seed}: way {k}");
                // With the search the threads held depend on the times
                // measured (one thread holds no window).
                if way.exact && stats.threads > 1 {
                    assert!(!history.is_empty(), "seed {seed}: way {k}");
                }
                changes += history.len();
            }
        }
        assert!(divided >= 20, "{divided} divided");
        assert!(changes >= 1000, "{changes} changes");
    }

    /// `ring(n)` under `method` with `switching`, with the fault or without.
    fn ring_with(n: usize, method: &str, switching: &str, fault: bool) -> Value {
        let mut model = ring(n);
        model["simulation"]["method"] = json!(method);
        model["simulation"]["switching"] = json!(switching);
        if !fault {
            let components = model["components"].as_array_mut().unwrap();
            components.retain(|c| c["type"] != "fault");
        }
        model
    }

    #[test]
    fn a_ring_with_dynamic_crossings_gives_the_bits_of_one_thread_on_any_threads_in_any_order() {
        // The fault watches for zero crossings only while waiting to clear:
        // quiet steps before and after take `plain_step`, while waiting steps
        // on two threads and more take one hand-over (`one_call`) and on one
        // thread take two hand-overs. The output bits are identical across
        // thread counts and part orders.
        for method in ["2s-dirk", "trapezoidal"] {
            let model = ring_with(12, method, "interpolated", true);
            let (one, stats, sim) = run_kept(&model, Way::exact(1));
            assert!(!sim.each().always_watching);
            assert!(!sim.each().crossing_parts.is_empty());
            assert_eq!(stats.parts, 12);
            assert!(stats.instants_within_steps > 0, "{method}");
            assert!(
                stats.steps_with_actions < stats.steps,
                "{method}: quiet steps should use plain_step (got {} / {})",
                stats.steps_with_actions,
                stats.steps
            );
            for threads in [1, 2, 3, 8] {
                for order in [0, 1, 7] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, stats, _) = run_kept(&model, way);
                    assert!(rows == one, "{method}: {threads} threads, order {order}");
                    assert_eq!(stats.threads, threads, "{method}");
                }
            }
        }
    }

    #[test]
    fn a_step_is_one_hand_over_on_the_threads_only_when_watching_and_interpolated() {
        // The simulator after a run on `threads` threads, with the pool of
        // such a run again (a run drops its threads at its end).
        let kept = |model: &Value, threads: usize| {
            let (_, _, mut sim) = run_kept(model, Way::exact(threads));
            sim.pool = super::super::pool::Pool::new(threads);
            sim.each_mut().choice.threads = threads;
            sim
        };
        // Stop shortly after `clear_time_s = 6 ms` while fault phases are
        // actively waiting for current zero.
        let mut ring_waiting = ring_with(12, "2s-dirk", "interpolated", true);
        ring_waiting["simulation"]["end_time_s"] = json!(0.0062);
        // One thread: two hand-overs, even while actively watching.
        let sim = kept(&ring_waiting, 1);
        assert!(sim.pool.is_none());
        assert!(!sim.each().always_watching);
        assert!(sim.has_active_crossings());
        assert!(!sim.one_call(5, true));
        // Two threads while actively watching: one hand-over from step 1 on.
        let mut sim = kept(&ring_waiting, 2);
        assert_eq!(sim.steps_on_threads(), 2);
        assert!(sim.has_active_crossings());
        assert!(sim.one_call(5, true));
        assert!(!sim.one_call(0, true));
        // A step that the search for the threads measures on one thread of
        // the pool: two.
        sim.each_mut().choice.threads = 1;
        assert!(!sim.one_call(5, true));
        // After all fault phases have cleared, watching stops and two threads
        // return to two hand-overs (which enter `plain_step`).
        let mut ring_cleared = ring_with(12, "2s-dirk", "interpolated", true);
        ring_cleared["simulation"]["end_time_s"] = json!(0.020);
        let sim = kept(&ring_cleared, 2);
        assert!(!sim.each().always_watching);
        assert!(!sim.has_active_crossings());
        assert!(!sim.one_call(5, true));
        // Without the fault a step can be one without actions over the
        // whole circuit: two hand-overs on the threads too.
        let sim = kept(&ring_with(12, "2s-dirk", "interpolated", false), 2);
        assert!(!sim.each().always_watching);
        assert!(!sim.has_active_crossings());
        assert!(!sim.one_call(5, true));
        // `grid` switching: two hand-overs even while waiting.
        let mut ring_grid_waiting = ring_with(12, "2s-dirk", "grid", true);
        ring_grid_waiting["simulation"]["end_time_s"] = json!(0.0062);
        let sim = kept(&ring_grid_waiting, 2);
        assert!(!sim.places_instants());
        assert!(!sim.one_call(5, false));
        // Always-watching elements (diodes) and signal readers in every part:
        // one hand-over, on one thread too.
        let sim = kept(&inverters(&[]), 1);
        assert!(sim.pool.is_none());
        assert!(sim.each().always_watching);
        assert!(sim.has_active_crossings());
        assert!(sim.one_call(5, true));
    }

    type BitRows = Vec<(u64, Vec<u64>)>;
    type BitEvents = Vec<(u64, String, &'static str)>;

    /// Runs `model` with whole-circuit switching (`whole_switching = true`),
    /// returning `(rows, events)` serialized by bit pattern.
    fn run_whole_bits(model: &Value) -> (BitRows, BitEvents) {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
        sim.whole_switching = true;
        sim.use_threads(1);
        let mut rows = Vec::new();
        let mut sink = |t: f64, row: &[f64]| {
            rows.push((
                t.to_bits(),
                row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ));
            Ok(())
        };
        let mut stats = RunStats::default();
        sim.run_loop_with_controller(&mut sink, 1, &mut super::super::NoController, &mut stats)
            .expect("whole run completes");
        assert!(!stats.switching_by_parts);
        let events = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        (rows, events)
    }

    /// Runs `model` part by part in `way`, returning bit-exact `(rows, events)`,
    /// stats, and the simulator after the run.
    fn run_parts_bits(model: &Value, way: Way) -> (BitRows, BitEvents, RunStats, Simulator) {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .with_part_order(way.order);
        if way.exact {
            sim.use_threads(way.threads);
        } else {
            sim.set_threads(way.threads);
        }
        let mut rows = Vec::new();
        let mut sink = |t: f64, row: &[f64]| {
            rows.push((
                t.to_bits(),
                row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ));
            Ok(())
        };
        let mut stats = RunStats::default();
        sim.run_loop_with_controller(&mut sink, 1, &mut super::super::NoController, &mut stats)
            .expect("part run completes");
        let events = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        (rows, events, stats, sim)
    }

    /// Prepares a single-threaded `Simulator` ready to step manually via
    /// `step_each`, matching `run_loop_with_controller`.
    fn setup_step_by_step(
        model: &Value,
    ) -> (Simulator, Stages, Matrix, Work, Option<Steady>, RunStats) {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
        sim.use_threads(1);
        let mut stats = RunStats::default();
        let n = sim.labels.len();
        let stages = Stages::new(sim.method, sim.h);
        for k in 0..sim.elements.len() {
            let made = sim.made(k);
            sim.elements[made]
                .prepare(&stages)
                .expect("element prepares");
        }
        sim.boundary_regular = sim.layout.boundary(&sim.elements, stages.alpha());
        sim.prepare_each(&mut stats);
        sim.part_groups = super::super::parts::balanced(
            sim.layout.parts.iter().map(super::super::parts::work),
            1,
        );
        sim.link_groups = super::super::parts::balanced(sim.layout.links.iter().map(|_| 1), 1);
        let mut w = Work {
            b: vec![0.0; n],
            x: vec![0.0; n],
            x_start: Vec::new(),
            row: vec![0.0; sim.probes.len()],
            measured: vec![0.0; sim.measurements.len()],
            out_times: Vec::new(),
            out_values: Vec::new(),
            growth: super::super::growth::Growth::new(
                1 + sim.steps / sim.interval.max(1),
                sim.probes.len(),
            ),
            alternation: None,
            actions: Vec::new(),
            preview: vec![0.0; sim.controls.values.len()],
            vertices: Vec::new(),
            port_b: vec![0.0; sim.layout.port_count],
            port_x: vec![0.0; sim.layout.port_count],
            x_first: vec![0.0; if !sim.layout.is_whole() { n } else { 0 }],
            ahead: [
                vec![0.0; sim.layout.port_count],
                vec![0.0; sim.layout.port_count],
            ],
            ahead_ready: false,
            staged: vec![0.0; sim.outputs.as_ref().map_or(0, |o| o.destinations.len())],
            diode_states: Vec::with_capacity(sim.diodes.len()),
            diode_currents: Vec::with_capacity(sim.diodes.len()),
            instant_time: f64::NAN,
            instant_states: Vec::with_capacity(sim.diodes.len()),
            overrides: Vec::new(),
            controller_updates: Vec::new(),
            points: Vec::new(),
            preview_time: f64::NAN,
        };
        let has_dc_part = sim.dc_part.iter().any(|&d| d);
        let mut steady = if sim.init_frequency.is_some() || has_dc_part {
            Some(
                sim.steady_state(sim.init_frequency, &mut stats)
                    .expect("steady state succeeds"),
            )
        } else {
            None
        };
        sim.start(
            &stages,
            &mut w,
            &mut steady,
            &mut super::super::NoController,
            &mut stats,
        )
        .expect("start succeeds");
        let mut matrix = Matrix {
            lu: super::super::parts::Lu::new(sim.layout.parts.len()),
            alpha: stages.alpha(),
        };
        sim.refresh(&mut matrix.lu, stages.alpha(), 0.0, &mut stats)
            .expect("refresh succeeds");
        (sim, stages, matrix, w, steady, stats)
    }

    /// Three-part divided circuit: a gapped arrester with a surge source in
    /// the middle part, flanked by two passive resistive terminations through
    /// Bergeron lines whose travel time exceeds the damping window.
    fn divided_gapped_arrester(method: &str, switching: &str, step_start_s: f64) -> Value {
        json!({
            "format": "openkeito-model",
            "version": "0.15",
            "simulation": {
                "time_step_s": 1e-7,
                "end_time_s": 6e-6,
                "method": method,
                "switching": switching,
                "initialization": "none",
                "partitioning": "every_line"
            },
            "components": [
                {"type": "resistor", "name": "R0", "nodes": ["b0", "gnd"], "resistance_ohm": 380.0},
                {
                    "type": "bergeron_line",
                    "name": "LINE1",
                    "nodes": [["b0"], ["sub"]],
                    "length_km": 1.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.2]],
                        "inductance_h_per_km": [[1.3e-3]],
                        "capacitance_f_per_km": [[9e-9]]
                    }
                },
                {
                    "type": "voltage_source",
                    "name": "VS",
                    "nodes": ["src", "gnd"],
                    "waveform": {
                        "type": "step",
                        "before": 0.0,
                        "after": 60000.0,
                        "time_s": step_start_s
                    }
                },
                {"type": "resistor", "name": "RS", "nodes": ["src", "sub"], "resistance_ohm": 200.0},
                {"type": "capacitor", "name": "CT", "nodes": ["sub", "gnd"], "capacitance_f": 2e-9},
                {
                    "type": "nonlinear_resistor",
                    "name": "A1",
                    "nodes": ["sub", "gnd"],
                    "sparkover_voltage_v": 25000.0,
                    "characteristic": {
                        "type": "power_law",
                        "reference_voltage_v": 20000.0,
                        "max_current_a": 20000.0,
                        "segments": [{"coefficient_a": 5000.0, "exponent": 4.0, "from_voltage_pu": 0.05}]
                    }
                },
                {
                    "type": "bergeron_line",
                    "name": "LINE2",
                    "nodes": [["sub"], ["b2"]],
                    "length_km": 1.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.2]],
                        "inductance_h_per_km": [[1.3e-3]],
                        "capacitance_f_per_km": [[9e-9]]
                    }
                },
                {"type": "resistor", "name": "R2", "nodes": ["b2", "gnd"], "resistance_ohm": 380.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "b0"},
                {"type": "node_voltage", "node": "sub"},
                {"type": "node_voltage", "node": "b2"},
                {"type": "branch_current", "component": "A1"}
            ]
        })
    }

    #[test]
    fn the_preview_kept_after_the_search_for_deferred_gates_is_of_its_time() {
        // The gate of S rises at 0.7 of the first step. What is kept of the
        // signals after `defer_gates` is taken for those of `preview_time`.
        let h = 1e-5;
        let model = json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": h, "end_time_s": 1e-4, "switching": "interpolated",
                           "partitioning": "every_line", "initialization": "none"},
            "controls": [
                {"type": "triangle_wave", "name": "tri", "frequency_hz": 5e3, "minimum": 0.0,
                 "maximum": 1.0, "phase_deg": 180.0 - 360.0 * 5e3 * 1.2 * h},
                {"type": "constant", "name": "level", "value": 1.0 - 5e3 * h},
                {"type": "comparator", "name": "g", "inputs": ["tri", "level"]}
            ],
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                 "waveform": {"type": "dc", "value": 100.0}},
                {"type": "switch", "name": "S", "nodes": ["s", "a"], "command": "g"},
                {"type": "resistor", "name": "RA", "nodes": ["a", "gnd"], "resistance_ohm": 1e3},
                {"type": "bergeron_line", "name": "LINE", "nodes": [["a"], ["b"]], "length_km": 20.0,
                 "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.2]],
                            "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}},
                {"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 380.0}
            ],
            "outputs": [{"type": "node_voltage", "node": "b"}]
        });
        let (mut sim, stages, mut matrix, mut w, _, _) = setup_step_by_step(&model);
        let mut acc = std::mem::take(&mut sim.each_mut().acc);
        let checked = std::sync::atomic::AtomicUsize::new(0);
        sim.for_each_part(
            &mut matrix,
            &mut w,
            &stages,
            &mut acc,
            true,
            |ctx, sh, _| {
                if ctx.s.signal_readers.is_empty() {
                    return;
                }
                ctx.defer_gates(sh, 0.0, h, 1e-6 * h);
                let (at, kept) = (ctx.s.preview_time, ctx.s.preview.clone());
                assert!((at - 0.7 * h).abs() < 1e-9 * h, "{at}");
                ctx.s.preview_time = f64::NAN;
                ctx.ensure_preview(sh, at);
                assert_eq!(ctx.s.preview, kept);
                checked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            },
        );
        assert_eq!(checked.into_inner(), 1);
    }

    #[test]
    fn dynamic_damp_watch_promotes_grid_part_and_matches_whole_switching() {
        // 1) A gapped arrester sparking over mid-run (and at t = 0+) adds
        // `damp_watch` and updates `special_until_max`, while passive flanking
        // parts stay excluded from `grid_parts`, matching whole switching bit
        // for bit.
        for (method, switching, step_start_s) in [
            ("2s-dirk", "grid", 5e-7),
            ("trapezoidal", "grid", 5e-7),
            ("2s-dirk", "interpolated", 5e-7),
            ("2s-dirk", "grid", 0.0),
        ] {
            let model = divided_gapped_arrester(method, switching, step_start_s);
            let whole = run_whole_bits(&model);
            for threads in [1, 2, 4] {
                let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                assert!(stats.switching_by_parts, "{method}/{switching}");
                assert_eq!(stats.parts, 3, "{method}/{switching}");
                assert_eq!(sim.each().grid_parts.len(), 1, "{method}/{switching}");
                assert!(
                    events
                        .iter()
                        .any(|(_, name, act)| name == "A1" && *act == "close"),
                    "{method}/{switching}: gap must spark over"
                );
                assert!(
                    sim.each().special_until_max > 0.0,
                    "{method}/{switching}: special_until_max updated"
                );
                assert_eq!(
                    (rows, events),
                    whole,
                    "{method}/{switching} on {threads} threads must match whole switching"
                );
            }
        }

        // 2) Dynamically adding a `damp_watch` to a passive part mid-run
        // promotes that part into `grid_parts` in sorted order without
        // duplicates and updates `special_until_max`, staying bit-exact with
        // whole-circuit switching.
        let model = divided_gapped_arrester("2s-dirk", "grid", 5e-7);
        let whole = run_whole_bits(&model);
        let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) =
            setup_step_by_step(&model);

        let passive_part = (0..sim.layout.parts.len())
            .find(|&p| !sim.each().parts[p].can_grid_point())
            .expect("at least one passive part");
        assert!(
            sim.each().grid_parts.binary_search(&passive_part).is_err(),
            "passive part must not start in grid_parts"
        );
        let passive_element = sim.layout.parts[passive_part].elements.start;

        let mut rows = Vec::new();
        let mut emit_row = |t: f64, sim: &mut Simulator, w: &mut Work, stats: &mut RunStats| {
            let mut sink = |ts: f64, row: &[f64]| {
                rows.push((
                    ts.to_bits(),
                    row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                ));
                Ok(())
            };
            sim.emit(t, w, &mut sink, stats).expect("emit succeeds");
            Simulator::flush_output(w, &mut sink, stats).expect("flush succeeds");
        };
        emit_row(0.0, &mut sim, &mut w, &mut stats);

        let mut promoted = false;
        for step in 0..sim.steps {
            if step == 3 {
                // Inject duplicate watches on the passive part mid-run.
                for _ in 0..2 {
                    sim.damp_watch.push(DampWatch {
                        element: passive_element,
                        last: 0.0,
                        extensions: 0,
                    });
                }
            }
            sim.step_each(
                step,
                false,
                &stages,
                &mut matrix,
                &mut w,
                &mut steady,
                &mut super::super::NoController,
                &mut stats,
            )
            .expect("step_each succeeds");
            if step == 3 {
                let gp = &sim.each().grid_parts;
                assert!(gp.contains(&passive_part), "passive part promoted");
                assert!(
                    gp.windows(2).all(|pair| pair[0] < pair[1]),
                    "grid_parts must remain strictly sorted without duplicates: {gp:?}"
                );
                promoted = true;
            }
            emit_row((step + 1) as f64 * sim.h, &mut sim, &mut w, &mut stats);
        }
        assert!(promoted);
        let events: Vec<_> = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        assert_eq!((rows, events), whole);
    }

    #[test]
    fn sparse_grid_parts_matches_across_threads() {
        for method in ["2s-dirk", "trapezoidal"] {
            let model = ring_with(24, method, "grid", true);
            let (one, stats, sim) = run_kept(&model, Way::exact(1));
            assert!(stats.switching_by_parts, "{method}");
            assert_eq!(stats.parts, 24, "{method}");
            assert_eq!(sim.each().grid_parts.len(), 1, "{method}");
            assert!(stats.steps_solved_by_parts > 0, "{method}");
            assert!(!stats.events.is_empty(), "{method}");
            for threads in [1, 2, 4, 8] {
                for order in [0, 1] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, stats, _) = run_kept(&model, way);
                    assert!(rows == one, "{method}: {threads} threads, order {order}");
                    assert_eq!(stats.threads, threads, "{method}");
                }
            }
        }
    }

    #[test]
    fn returning_to_quiet_after_irregular_step_keeps_alpha_consistent() {
        for method in ["2s-dirk", "trapezoidal"] {
            let mut model = ring_with(8, method, "grid", true);
            model["simulation"]["end_time_s"] = json!(0.012);
            let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) =
                setup_step_by_step(&model);

            let mut saw_irregular = false;
            let mut saw_return_to_quiet = false;
            let mut prev_irregular = false;
            for step in 0..sim.steps {
                let plain_before = stats.steps_solved_by_parts;
                sim.step_each(
                    step,
                    false,
                    &stages,
                    &mut matrix,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("step_each succeeds");
                let was_quiet = stats.steps_solved_by_parts > plain_before;
                if !was_quiet {
                    assert!(
                        !sim.each().all_regular_alpha,
                        "{method} step {step}: irregular step must clear all_regular_alpha"
                    );
                    saw_irregular = true;
                    prev_irregular = true;
                } else {
                    assert!(
                        sim.each().all_regular_alpha,
                        "{method} step {step}: quiet step must mark all_regular_alpha"
                    );
                    assert!(
                        sim.each().parts.iter().all(|s| s.alpha == stages.alpha()),
                        "{method} step {step}: every part (including passive) must match regular alpha"
                    );
                    assert!(
                        sim.each()
                            .parts
                            .iter()
                            .all(|s| s.crossings.is_empty() || !s.crossings.start_valid),
                        "{method} step {step}: crossings.start_valid must be cleared"
                    );
                    if prev_irregular {
                        saw_return_to_quiet = true;
                        prev_irregular = false;
                    }
                }
            }
            assert!(
                saw_irregular,
                "{method}: expected at least one irregular step"
            );
            assert!(
                saw_return_to_quiet,
                "{method}: expected return to quiet step after an irregular step"
            );

            // Multi-thread and part-order bit-exactness on the same model.
            let (one, _, _) = run_kept(&model, Way::exact(1));
            for threads in [2, 4] {
                for order in [0, 1] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, _, _) = run_kept(&model, way);
                    assert!(rows == one, "{method}: {threads} threads, order {order}");
                }
            }
        }
    }

    #[test]
    fn off_grid_action_times_only_part_splits_via_scheduled_parts_and_matches_whole() {
        // Part 0 has only a `table` voltage source with off-grid corners
        // (no diodes, steppers, signal readers, or crossings), so `grid_parts`
        // and `crossing_parts` are empty while `scheduled_parts` contains only
        // that part. Part 1 is purely resistive behind a Bergeron line whose
        // travel time exceeds the split step, so both parts stay bit-exact
        // against whole-circuit switching.
        for method in ["2s-dirk", "trapezoidal"] {
            let model = json!({
                "format": "openkeito-model",
                "version": "0.17",
                "simulation": {
                    "time_step_s": 1e-5,
                    "end_time_s": 2e-4,
                    "method": method,
                    "switching": "interpolated",
                    "initialization": "none",
                    "partitioning": "every_line"
                },
                "components": [
                    {
                        "type": "voltage_source",
                        "name": "VT",
                        "nodes": ["src", "gnd"],
                        "waveform": {
                            "type": "table",
                            "times_s": [0.0, 5.3e-5, 5.7e-5, 2e-4],
                            "values": [0.0, 0.0, 1000.0, 1000.0]
                        }
                    },
                    {"type": "resistor", "name": "R0", "nodes": ["src", "b0"], "resistance_ohm": 100.0},
                    {"type": "inductor", "name": "L0", "nodes": ["b0", "gnd"], "inductance_h": 1e-3},
                    {
                        "type": "bergeron_line",
                        "name": "LINE1",
                        "nodes": [["b0"], ["b1"]],
                        "length_km": 10.0,
                        "per_km": {
                            "type": "matrix",
                            "resistance_ohm_per_km": [[0.2]],
                            "inductance_h_per_km": [[1.3e-3]],
                            "capacitance_f_per_km": [[9e-9]]
                        }
                    },
                    {"type": "resistor", "name": "R1", "nodes": ["b1", "gnd"], "resistance_ohm": 380.0}
                ],
                "outputs": [
                    {"type": "node_voltage", "node": "b0"},
                    {"type": "node_voltage", "node": "b1"},
                    {"type": "branch_current", "component": "L0"}
                ]
            });
            let whole = run_whole_bits(&model);
            for threads in [1, 2] {
                let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                assert!(stats.switching_by_parts, "{method}");
                assert_eq!(stats.parts, 2, "{method}");
                assert!(
                    stats.split_steps > 0,
                    "{method}: off-grid corners must trigger step splitting"
                );
                assert_eq!(
                    (rows, events),
                    whole,
                    "{method} on {threads} threads must match whole switching bit-for-bit"
                );
                let each = sim.each();
                assert!(
                    each.grid_parts.is_empty(),
                    "{method}: grid_parts must be empty"
                );
                assert!(
                    each.crossing_parts.is_empty(),
                    "{method}: crossing_parts must be empty"
                );
                assert_eq!(
                    each.scheduled_parts.len(),
                    1,
                    "{method}: exactly one scheduled part"
                );
                let sp = each.scheduled_parts[0];
                let ps = &each.parts[sp];
                assert!(
                    ps.diodes.is_empty()
                        && ps.steppers.is_empty()
                        && ps.signal_readers.is_empty()
                        && ps.crossings.is_empty()
                        && !ps.action_times.is_empty(),
                    "{method}: scheduled part must have action_times only"
                );
            }
        }
    }

    /// Runs `model` step by step through either `step_split` (`whole = true`)
    /// or `step_each` (`whole = false`), optionally forcing static
    /// always-watching behavior as a bit-exact reference. Also checks that
    /// `start_valid` is cleared whenever a step finishes without watching.
    fn run_watching_step_by_step(
        model: &Value,
        whole: bool,
        force_always_watching: bool,
    ) -> (BitRows, BitEvents, RunStats, Simulator) {
        let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) = setup_step_by_step(model);
        if whole {
            sim.whole_switching = true;
            sim.each = None;
            stats.switching_by_parts = false;
            if force_always_watching {
                sim.crossings.force_always_watching();
            }
        } else if force_always_watching {
            let each = sim.each_mut();
            each.always_watching = !each.crossing_parts.is_empty();
            for s in &mut each.parts {
                s.crossings.force_always_watching();
            }
        }
        let mut rows = Vec::new();
        let mut emit_row = |t: f64, sim: &mut Simulator, w: &mut Work, stats: &mut RunStats| {
            let mut sink = |ts: f64, row: &[f64]| {
                rows.push((
                    ts.to_bits(),
                    row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                ));
                Ok(())
            };
            sim.emit(t, w, &mut sink, stats).expect("emit succeeds");
            Simulator::flush_output(w, &mut sink, stats).expect("flush succeeds");
        };
        emit_row(0.0, &mut sim, &mut w, &mut stats);
        let mut saw_watching = false;
        let mut saw_quiet_after_watching = false;
        for step in 0..sim.steps {
            let plain_before = stats.steps_solved_by_parts;
            if whole {
                sim.step_split(
                    step,
                    false,
                    &stages,
                    &mut matrix,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("step_split succeeds");
            } else {
                sim.step_each(
                    step,
                    false,
                    &stages,
                    &mut matrix,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("step_each succeeds");
            }
            if stats.steps_solved_by_parts == plain_before {
                stats.steps_with_actions += 1;
            }
            if !force_always_watching {
                let watching_now = if whole {
                    sim.crossings.any_watching(&sim.elements)
                } else {
                    sim.has_active_crossings()
                };
                if watching_now {
                    saw_watching = true;
                } else {
                    if saw_watching {
                        saw_quiet_after_watching = true;
                    }
                    if whole {
                        assert!(
                            !sim.crossings.start_valid,
                            "step {step}: whole crossings.start_valid must be false when not watching"
                        );
                    } else {
                        assert!(
                            sim.each()
                                .parts
                                .iter()
                                .all(|s| s.crossings.is_empty() || !s.crossings.start_valid),
                            "step {step}: part crossings.start_valid must be false when not watching"
                        );
                    }
                }
            }
            emit_row((step + 1) as f64 * sim.h, &mut sim, &mut w, &mut stats);
        }
        stats.steps = sim.steps;
        if !force_always_watching {
            assert!(
                saw_watching || stats.instants_within_steps > 0,
                "expected at least one watching step or within-step crossing"
            );
            let has_always = if whole {
                sim.crossings.always_watching()
            } else {
                sim.each().always_watching
            };
            if !has_always {
                assert!(
                    saw_quiet_after_watching || stats.instants_within_steps > 0,
                    "expected quiet steps after watching completed"
                );
            }
        }
        let events = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        (rows, events, stats, sim)
    }

    /// Builds a 2-part Bergeron-line circuit with a configurable switch on
    /// part 1 for verifying dynamic `watching_events` transitions.
    fn divided_switch_model(method: &str, switch: Value, end_time_s: f64) -> Value {
        json!({
            "format": "openkeito-model",
            "version": "0.21",
            "simulation": {
                "time_step_s": 50e-6,
                "end_time_s": end_time_s,
                "method": method,
                "switching": "interpolated",
                "initialization": "none",
                "partitioning": "every_line"
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "VS",
                    "nodes": ["s0", "gnd"],
                    "waveform": {
                        "type": "sine",
                        "amplitude": 1000.0,
                        "frequency_hz": 50.0,
                        "phase_deg": 0.0
                    }
                },
                {"type": "resistor", "name": "RS", "nodes": ["s0", "b0"], "resistance_ohm": 2.0},
                {
                    "type": "bergeron_line",
                    "name": "LINE1",
                    "nodes": [["b0"], ["b1"]],
                    "length_km": 30.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.1]],
                        "inductance_h_per_km": [[1.0e-3]],
                        "capacitance_f_per_km": [[10.0e-9]]
                    }
                },
                switch,
                {"type": "resistor", "name": "RL", "nodes": ["b2", "gnd"], "resistance_ohm": 20.0},
                {"type": "inductor", "name": "LL", "nodes": ["b2", "gnd"], "inductance_h": 0.05},
                {"type": "resistor", "name": "RB1", "nodes": ["b1", "gnd"], "resistance_ohm": 1e5}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "b0"},
                {"type": "node_voltage", "node": "b1"},
                {"type": "node_voltage", "node": "b2"},
                {"type": "branch_current", "component": "SW1"}
            ]
        })
    }

    #[test]
    fn switch_and_fault_dynamic_watching_reduces_action_steps_and_matches_static_bits() {
        for method in ["2s-dirk", "trapezoidal"] {
            // (1) Switch opening at current zero.
            let open_model = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": true,
                    "open_time_s": 0.008,
                    "open_at_current_zero": true
                }),
                0.04,
            );
            // Whole (`step_split`): dynamic watching matches static watching bit-for-bit
            // while reducing `steps_with_actions`.
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&open_model, true, false);
            let (w_ref_rows, w_ref_events, w_ref_stats, _) =
                run_watching_step_by_step(&open_model, true, true);
            assert_eq!((w_dyn_rows, w_dyn_events), (w_ref_rows, w_ref_events));
            assert_eq!(w_ref_stats.steps_with_actions, w_ref_stats.steps);
            assert!(w_dyn_stats.steps_with_actions < w_dyn_stats.steps / 2);

            // By parts (`step_each`): dynamic watching matches static watching bit-for-bit
            // and agrees across thread counts.
            let (p_dyn_rows, p_dyn_events, p_dyn_stats, p_sim) =
                run_watching_step_by_step(&open_model, false, false);
            let (p_ref_rows, p_ref_events, p_ref_stats, _) =
                run_watching_step_by_step(&open_model, false, true);
            assert!(!p_sim.each().always_watching);
            assert_eq!(p_ref_stats.steps_with_actions, p_ref_stats.steps);
            assert!(p_dyn_stats.steps_with_actions < p_dyn_stats.steps / 2);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events)
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, _) = run_parts_bits(&open_model, Way::exact(threads));
                assert!(stats.steps_with_actions < stats.steps / 2);
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }

            // (2) Switch closing at voltage zero.
            let close_model = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "close_time_s": 0.006,
                    "close_at_voltage_zero": true
                }),
                0.04,
            );
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&close_model, true, false);
            let (w_ref_rows, w_ref_events, w_ref_stats, _) =
                run_watching_step_by_step(&close_model, true, true);
            assert_eq!((w_dyn_rows, w_dyn_events), (w_ref_rows, w_ref_events));
            assert_eq!(w_ref_stats.steps_with_actions, w_ref_stats.steps);
            assert!(w_dyn_stats.steps_with_actions < w_dyn_stats.steps / 2);

            let (p_dyn_rows, p_dyn_events, p_dyn_stats, p_sim) =
                run_watching_step_by_step(&close_model, false, false);
            let (p_ref_rows, p_ref_events, p_ref_stats, _) =
                run_watching_step_by_step(&close_model, false, true);
            assert!(!p_sim.each().always_watching);
            assert_eq!(p_ref_stats.steps_with_actions, p_ref_stats.steps);
            assert!(p_dyn_stats.steps_with_actions < p_dyn_stats.steps / 2);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events)
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, _) = run_parts_bits(&close_model, Way::exact(threads));
                assert!(stats.steps_with_actions < stats.steps / 2);
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }

            // First-step-after-command transition: issue the close command on
            // the grid point immediately preceding the voltage zero so
            // `grid_point_steppers_only` arms `watching_events` and the zero
            // crossing occurs within that very first step `[t0, t0 + h]`.
            let t_zero = f64::from_bits(
                p_dyn_events
                    .iter()
                    .find(|e| e.2 == "close")
                    .expect("close event")
                    .0,
            );
            let h = 50e-6;
            let cmd_before_zero = ((t_zero / h).floor() * h).max(h);
            let immediate_model = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "close_time_s": cmd_before_zero,
                    "close_at_voltage_zero": true
                }),
                0.04,
            );
            let (one_rows, one_events, one_stats, _) =
                run_parts_bits(&immediate_model, Way::exact(1));
            let (w_imm_rows, w_imm_events, w_imm_stats, _) =
                run_watching_step_by_step(&immediate_model, true, false);
            let (p_imm_ref_rows, p_imm_ref_events, _, _) =
                run_watching_step_by_step(&immediate_model, false, true);
            let t_imm = f64::from_bits(
                one_events
                    .iter()
                    .find(|e| e.2 == "close")
                    .expect("immediate close event")
                    .0,
            );
            let w_t_imm = f64::from_bits(
                w_imm_events
                    .iter()
                    .find(|e| e.2 == "close")
                    .expect("whole immediate close event")
                    .0,
            );
            assert!(
                one_stats.instants_within_steps >= 1 && w_imm_stats.instants_within_steps >= 1,
                "{method}: crossing must be located within the arming step"
            );
            assert!(
                t_imm > cmd_before_zero + 1e-9 && t_imm < cmd_before_zero + h - 1e-9,
                "{method}: crossing at {t_imm} must lie strictly inside ({cmd_before_zero}, {})",
                cmd_before_zero + h
            );
            assert_eq!(
                t_imm.to_bits(),
                w_t_imm.to_bits(),
                "{method}: arming-step crossing instant must match whole bit-for-bit"
            );
            assert_eq!(
                (one_rows.clone(), one_events.clone()),
                (p_imm_ref_rows, p_imm_ref_events),
                "{method}: arming-step run must match static always-watching bit-for-bit"
            );
            let _ = w_imm_rows;
            assert!(one_stats.steps_with_actions < one_stats.steps / 4);
            for threads in [2, 4] {
                let (rows, events, _, _) = run_parts_bits(&immediate_model, Way::exact(threads));
                assert_eq!((rows, events), (one_rows.clone(), one_events.clone()));
            }

            // (3) Fault clearing at current zero on a divided ring.
            let mut fault_model = ring_with(6, method, "interpolated", true);
            fault_model["simulation"]["end_time_s"] = json!(0.030);
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&fault_model, true, false);
            let (w_ref_rows, w_ref_events, w_ref_stats, _) =
                run_watching_step_by_step(&fault_model, true, true);
            assert_eq!((w_dyn_rows, w_dyn_events), (w_ref_rows, w_ref_events));
            assert_eq!(w_ref_stats.steps_with_actions, w_ref_stats.steps);
            assert!(w_dyn_stats.steps_with_actions < w_dyn_stats.steps / 2);

            let (p_dyn_rows, p_dyn_events, p_dyn_stats, p_sim) =
                run_watching_step_by_step(&fault_model, false, false);
            let (p_ref_rows, p_ref_events, p_ref_stats, _) =
                run_watching_step_by_step(&fault_model, false, true);
            assert!(!p_sim.each().always_watching);
            assert_eq!(p_ref_stats.steps_with_actions, p_ref_stats.steps);
            assert!(p_dyn_stats.steps_with_actions < p_dyn_stats.steps / 2);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events)
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, _) = run_parts_bits(&fault_model, Way::exact(threads));
                assert!(stats.steps_with_actions < stats.steps / 2);
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }

            // First-step-after-command transition for Fault: place
            // `clear_time_s` on the grid point right before the first phase
            // current zero so `grid_point_steppers_only` arms `Fault` and the
            // first phase clears strictly inside that arming step.
            let first_clear = f64::from_bits(
                p_dyn_events
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("fault clear event")
                    .0,
            );
            let fh = 10e-6;
            let clear_before_zero = ((first_clear / fh).floor() * fh).max(2.1e-3);
            let mut imm_fault = fault_model.clone();
            for comp in imm_fault["components"].as_array_mut().unwrap() {
                if comp["type"] == "fault" {
                    comp["clear_time_s"] = json!(clear_before_zero);
                }
            }
            let (f_one_rows, f_one_events, f_one_stats, _) =
                run_parts_bits(&imm_fault, Way::exact(1));
            let (f_ref_rows, f_ref_events, _, _) =
                run_watching_step_by_step(&imm_fault, false, true);
            let f_t_imm = f64::from_bits(
                f_one_events
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("immediate fault clear event")
                    .0,
            );
            assert!(
                f_one_stats.instants_within_steps >= 1,
                "{method}: fault arming-step crossing must occur within step"
            );
            assert!(
                f_t_imm > clear_before_zero + 1e-9 && f_t_imm < clear_before_zero + fh - 1e-9,
                "{method}: fault clear {f_t_imm} must lie strictly inside ({clear_before_zero}, {})",
                clear_before_zero + fh
            );
            assert_eq!(
                (f_one_rows.clone(), f_one_events.clone()),
                (f_ref_rows, f_ref_events),
                "{method}: immediate fault clear must match static watching bit-for-bit"
            );
            for threads in [2, 4] {
                let (rows, events, _, _) = run_parts_bits(&imm_fault, Way::exact(threads));
                assert_eq!((rows, events), (f_one_rows.clone(), f_one_events.clone()));
            }
        }
    }

    #[test]
    fn crossings_start_valid_survives_wait_act_quiet_rewait_in_whole_and_by_parts() {
        for method in ["2s-dirk", "trapezoidal"] {
            // (1) Time-scheduled close-at-voltage-zero followed by quiet steps
            // and then open-at-current-zero: quiet -> wait -> close -> quiet
            // -> wait -> open -> quiet.
            let model = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "close_time_s": 0.004,
                    "open_time_s": 0.024,
                    "close_at_voltage_zero": true,
                    "open_at_current_zero": true
                }),
                0.05,
            );
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&model, true, false);
            let (w_ref_rows, w_ref_events, w_ref_stats, _) =
                run_watching_step_by_step(&model, true, true);
            assert!(w_dyn_events.iter().any(|e| e.2 == "close"), "{method}");
            assert!(w_dyn_events.iter().any(|e| e.2 == "open"), "{method}");
            assert!(w_dyn_stats.instants_within_steps >= 2, "{method}");
            assert_eq!(w_ref_stats.steps_with_actions, w_ref_stats.steps);
            assert!(w_dyn_stats.steps_with_actions < w_dyn_stats.steps / 2);
            assert_eq!(
                (w_dyn_rows, w_dyn_events),
                (w_ref_rows, w_ref_events),
                "{method} whole must match static watching bit-for-bit across re-wait"
            );

            let (p_dyn_rows, p_dyn_events, p_dyn_stats, p_sim) =
                run_watching_step_by_step(&model, false, false);
            let (p_ref_rows, p_ref_events, p_ref_stats, _) =
                run_watching_step_by_step(&model, false, true);
            assert!(!p_sim.each().always_watching);
            assert_eq!(p_ref_stats.steps_with_actions, p_ref_stats.steps);
            assert!(p_dyn_stats.steps_with_actions < p_dyn_stats.steps / 2);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events),
                "{method} by_parts must match static watching bit-for-bit across re-wait"
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, _) = run_parts_bits(&model, Way::exact(threads));
                assert!(stats.steps_with_actions < stats.steps / 2);
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }

            // (2) Signal-commanded switch cycling twice through wait -> close
            // -> quiet -> wait -> open -> quiet -> wait -> close -> quiet.
            let mut cycled = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "command": "CMD",
                    "close_at_voltage_zero": true,
                    "open_at_current_zero": true
                }),
                0.07,
            );
            cycled["controls"] = json!([
                {
                    "type": "time_series",
                    "name": "CMD",
                    "times_s": [0.0, 0.004, 0.022, 0.042, 0.058],
                    "values": [0.0, 1.0, 0.0, 1.0, 0.0],
                    "interpolation": "step"
                }
            ]);
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&cycled, true, false);
            let (w_ref_rows, w_ref_events, _, _) = run_watching_step_by_step(&cycled, true, true);
            assert_eq!(w_dyn_events.iter().filter(|e| e.2 == "close").count(), 2);
            assert_eq!(w_dyn_events.iter().filter(|e| e.2 == "open").count(), 2);
            assert!(w_dyn_stats.instants_within_steps >= 4, "{method}");
            assert_eq!(
                (w_dyn_rows, w_dyn_events),
                (w_ref_rows, w_ref_events),
                "{method} cycled whole must match static watching bit-for-bit"
            );

            let (p_dyn_rows, p_dyn_events, _, p_sim) =
                run_watching_step_by_step(&cycled, false, false);
            let (p_ref_rows, p_ref_events, _, _) = run_watching_step_by_step(&cycled, false, true);
            assert!(!p_sim.each().always_watching);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events),
                "{method} cycled by_parts must match static watching bit-for-bit"
            );
            for threads in [1, 2, 4] {
                let (rows, events, _, _) = run_parts_bits(&cycled, Way::exact(threads));
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }
        }
    }

    #[test]
    fn mixed_always_watching_part_and_conditional_arming_matches_whole_and_by_parts() {
        // When another part has an always-watching element (a reverse-biased
        // diode that never conducts), `whole` (`step_split`) enters the arming
        // step with `start_valid == true` and cached `INFINITY` for the switch
        // or fault. Arming at `t0` without changing circuit topology must
        // invalidate `start_valid` so `whole` and `by_parts` both interpolate
        // from a finite start value and agree bit-for-bit.
        let h = 50e-6;
        for method in ["2s-dirk", "trapezoidal"] {
            // (1) Two independent parts (`links == 0`, `switching_by_parts == true`):
            // Part 0 has DC 100 kV reverse-biased diode D0, Part 1 has an AC
            // circuit with Switch `close_at_voltage_zero` armed right before
            // the voltage zero (`t = 10 ms` -> `cmd = 9.95 ms` or `10.00 ms`
            // with slight phase shift so zero lies strictly inside the step).
            let unlinked_switch = |switch: Value, end_time_s: f64| -> Value {
                json!({
                    "format": "openkeito-model",
                    "version": "0.21",
                    "simulation": {
                        "time_step_s": h,
                        "end_time_s": end_time_s,
                        "method": method,
                        "switching": "interpolated",
                        "initialization": "none",
                        "partitioning": "every_line"
                    },
                    "components": [
                        // Part 0: DC reverse-biased diode (always watching, never conducts).
                        {
                            "type": "voltage_source",
                            "name": "VDC",
                            "nodes": ["dc0", "gnd"],
                            "waveform": {"type": "dc", "value": 100_000.0}
                        },
                        {"type": "diode", "name": "D0", "nodes": ["gnd", "dc1"]},
                        {"type": "resistor", "name": "RDC", "nodes": ["dc0", "dc1"], "resistance_ohm": 1000.0},
                        // Part 1: AC source with conditional switch.
                        {
                            "type": "voltage_source",
                            "name": "VS",
                            "nodes": ["s0", "gnd"],
                            "waveform": {
                                "type": "sine",
                                "amplitude": 1000.0,
                                "frequency_hz": 50.0,
                                "phase_deg": -0.5
                            }
                        },
                        {"type": "resistor", "name": "RS", "nodes": ["s0", "b1"], "resistance_ohm": 2.0},
                        switch,
                        {"type": "resistor", "name": "RL", "nodes": ["b2", "gnd"], "resistance_ohm": 20.0},
                        {"type": "inductor", "name": "LL", "nodes": ["b2", "gnd"], "inductance_h": 0.05},
                        {"type": "resistor", "name": "RB1", "nodes": ["b1", "gnd"], "resistance_ohm": 1e5}
                    ],
                    "outputs": [
                        {"type": "node_voltage", "node": "dc1"},
                        {"type": "node_voltage", "node": "b1"},
                        {"type": "node_voltage", "node": "b2"},
                        {"type": "branch_current", "component": "SW1"}
                    ]
                })
            };

            // (1a) Switch `close_at_voltage_zero` armed right before voltage zero.
            let close_cmd = 0.010;
            let close_m = unlinked_switch(
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "close_time_s": close_cmd,
                    "close_at_voltage_zero": true
                }),
                0.02,
            );
            let (w_rows, w_events, w_stats, _) = run_watching_step_by_step(&close_m, true, false);
            assert!(
                w_stats.instants_within_steps >= 1,
                "{method}: whole close must interpolate within the arming step"
            );
            let w_t = f64::from_bits(
                w_events
                    .iter()
                    .find(|e| e.2 == "close")
                    .expect("whole close")
                    .0,
            );
            assert!(
                w_t > close_cmd + 1e-9 && w_t < close_cmd + h - 1e-9,
                "{method}: whole close {w_t} must lie strictly inside ({close_cmd}, {})",
                close_cmd + h
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, sim) = run_parts_bits(&close_m, Way::exact(threads));
                assert!(stats.switching_by_parts);
                assert!(sim.each().always_watching);
                assert_eq!(
                    (rows, events),
                    (w_rows.clone(), w_events.clone()),
                    "{method} close {threads}T must match whole bit-for-bit"
                );
            }

            // (1b) Switch `open_at_current_zero` armed right before current zero.
            let open_probe = unlinked_switch(
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": true,
                    "open_time_s": 0.008,
                    "open_at_current_zero": true
                }),
                0.03,
            );
            let (_, probe_ev, _, _) = run_watching_step_by_step(&open_probe, true, false);
            let t_open_zero = f64::from_bits(
                probe_ev
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("probe open")
                    .0,
            );
            let open_cmd = ((t_open_zero / h).floor() * h).max(h);
            let open_m = unlinked_switch(
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": true,
                    "open_time_s": open_cmd,
                    "open_at_current_zero": true
                }),
                0.03,
            );
            let (w_rows, w_events, w_stats, _) = run_watching_step_by_step(&open_m, true, false);
            assert!(
                w_stats.instants_within_steps >= 1,
                "{method}: whole open must interpolate within the arming step"
            );
            let w_t = f64::from_bits(
                w_events
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("whole open")
                    .0,
            );
            assert!(
                w_t > open_cmd + 1e-9 && w_t < open_cmd + h - 1e-9,
                "{method}: whole open {w_t} must lie strictly inside ({open_cmd}, {})",
                open_cmd + h
            );
            for threads in [1, 2, 4] {
                let (rows, events, stats, _) = run_parts_bits(&open_m, Way::exact(threads));
                assert!(stats.switching_by_parts);
                assert_eq!(
                    (rows, events),
                    (w_rows.clone(), w_events.clone()),
                    "{method} open {threads}T must match whole bit-for-bit"
                );
            }

            // (2) Bergeron-line-linked parts: Part 0 carries a reverse-biased
            // diode D0 alongside the source, Part 1 carries `SW1` armed at the
            // grid point immediately before its voltage zero.
            let mut linked = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": false,
                    "close_time_s": 0.006,
                    "close_at_voltage_zero": true
                }),
                0.02,
            );
            linked["components"].as_array_mut().unwrap().extend([
                json!({
                    "type": "voltage_source",
                    "name": "VDC",
                    "nodes": ["dc0", "gnd"],
                    "waveform": {"type": "dc", "value": 100_000.0}
                }),
                json!({"type": "diode", "name": "D0", "nodes": ["gnd", "dc1"]}),
                json!({"type": "resistor", "name": "RDC", "nodes": ["dc0", "dc1"], "resistance_ohm": 1000.0}),
                json!({"type": "resistor", "name": "RTIE", "nodes": ["dc1", "b0"], "resistance_ohm": 1e9}),
            ]);
            let (_, linked_probe_ev, _, _) = run_watching_step_by_step(&linked, false, false);
            let t_linked_zero = f64::from_bits(
                linked_probe_ev
                    .iter()
                    .find(|e| e.2 == "close")
                    .expect("linked probe close")
                    .0,
            );
            let linked_cmd = ((t_linked_zero / h).floor() * h).max(h);
            for comp in linked["components"].as_array_mut().unwrap() {
                if comp["name"] == "SW1" {
                    comp["close_time_s"] = json!(linked_cmd);
                }
            }
            let (_, w_ev, w_st, _) = run_watching_step_by_step(&linked, true, false);
            let (p_rows, p_ev, p_st, _) = run_parts_bits(&linked, Way::exact(1));
            let w_t = f64::from_bits(w_ev.iter().find(|e| e.2 == "close").unwrap().0);
            let p_t = f64::from_bits(p_ev.iter().find(|e| e.2 == "close").unwrap().0);
            assert!(
                w_st.instants_within_steps >= 1 && p_st.instants_within_steps >= 1,
                "{method}: both whole and by_parts must interpolate inside arming step"
            );
            assert!(
                w_t > linked_cmd + 1e-9 && w_t < linked_cmd + h - 1e-9,
                "{method}: linked whole close {w_t} must lie strictly inside ({linked_cmd}, {})",
                linked_cmd + h
            );
            assert_eq!(
                w_t.to_bits(),
                p_t.to_bits(),
                "{method}: linked whole ({w_t}) and by_parts ({p_t}) must match bit-for-bit on crossing instant"
            );
            for threads in [2, 4] {
                let (rows, events, _, _) = run_parts_bits(&linked, Way::exact(threads));
                assert_eq!((rows, events), (p_rows.clone(), p_ev.clone()));
            }
        }
    }

    #[test]
    fn split_plain_step_clears_start_valid_across_disarm_and_rewait() {
        // Exercises the disarm-without-switching path:
        // arm (start_valid becomes true with finite `start`) -> disarm via
        // command reversal (`changed == false`) -> quiet `plain_step` steps in
        // `step_split` -> re-arm right before a current zero.
        // Without clearing `start_valid` on entering `plain_step` in
        // `step_split`, the stale finite `start` from the first arming phase
        // survives into the re-arming step and corrupts the zero-crossing time.
        let h = 50e-6;
        for method in ["2s-dirk", "trapezoidal"] {
            // Find the exact current-zero time in the circuit when opening
            // after 0.010 s.
            let probe = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": true,
                    "open_time_s": 0.010,
                    "open_at_current_zero": true
                }),
                0.03,
            );
            let (_, probe_ev, _, _) = run_watching_step_by_step(&probe, true, false);
            let t_zero = f64::from_bits(
                probe_ev
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("probe open")
                    .0,
            );
            let rearm_cmd = ((t_zero / h).floor() * h).max(0.010);

            let mut model = divided_switch_model(
                method,
                json!({
                    "type": "switch",
                    "name": "SW1",
                    "nodes": ["b1", "b2"],
                    "initially_closed": true,
                    "command": "CMD",
                    "open_at_current_zero": true
                }),
                0.03,
            );
            // Arm at 4 ms (current far from zero), disarm at 5 ms (before zero,
            // so `changed == false` and `step_split` enters `plain_step`), then
            // re-arm right before the current zero at `rearm_cmd`.
            model["controls"] = json!([
                {
                    "type": "time_series",
                    "name": "CMD",
                    "times_s": [0.0, 0.004, 0.005, rearm_cmd],
                    "values": [1.0, 0.0, 1.0, 0.0],
                    "interpolation": "step"
                }
            ]);

            // (1) Whole (`step_split`): dynamic watching must take `plain_step`
            // during the disarmed gap, clear `start_valid`, and match static
            // always-watching bit-for-bit on rows and events.
            let (w_dyn_rows, w_dyn_events, w_dyn_stats, _) =
                run_watching_step_by_step(&model, true, false);
            let (w_ref_rows, w_ref_events, _, _) = run_watching_step_by_step(&model, true, true);
            assert!(
                w_dyn_stats.steps_solved_by_parts > 50,
                "{method}: expected plain_step during disarmed gap (got {})",
                w_dyn_stats.steps_solved_by_parts
            );
            assert!(w_dyn_stats.instants_within_steps >= 1, "{method}");
            let t_open = f64::from_bits(
                w_dyn_events
                    .iter()
                    .find(|e| e.2 == "open")
                    .expect("rearm open event")
                    .0,
            );
            assert!(
                t_open > rearm_cmd + 1e-9 && t_open < rearm_cmd + h - 1e-9,
                "{method}: rearm open {t_open} must lie strictly inside ({rearm_cmd}, {})",
                rearm_cmd + h
            );
            assert_eq!(
                (w_dyn_rows, w_dyn_events),
                (w_ref_rows, w_ref_events),
                "{method}: whole disarm-plain-rearm must match static watching bit-for-bit"
            );

            // (2) By parts (`step_each`): must also match static watching
            // bit-for-bit across thread counts.
            let (p_dyn_rows, p_dyn_events, _, _) = run_watching_step_by_step(&model, false, false);
            let (p_ref_rows, p_ref_events, _, _) = run_watching_step_by_step(&model, false, true);
            assert_eq!(
                (p_dyn_rows.clone(), p_dyn_events.clone()),
                (p_ref_rows, p_ref_events),
                "{method}: by_parts disarm-plain-rearm must match static watching bit-for-bit"
            );
            for threads in [1, 2, 4] {
                let (rows, events, _, _) = run_parts_bits(&model, Way::exact(threads));
                assert_eq!((rows, events), (p_dyn_rows.clone(), p_dyn_events.clone()));
            }
        }
    }

    #[test]
    fn part_preview_matches_full_preview_with_multiple_parts_and_controller_hook() {
        // Two Bergeron-line-coupled parts, each with its own carrier,
        // Expression/PI/Sum/Gain/Comparator chain, controlled switch, diode,
        // and a controlled resistor (which reads a signal at grid points but
        // never switches within a step). Verifies:
        // 1. Each part gets a strictly pruned `PartPreview` with only its own
        //    turning carrier block.
        // 2. Results and events match full-circuit preview bit-for-bit across
        //    threads (1, 2, 4) both without and with an external ControllerHook
        //    producing signal overrides.
        let model = json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {
                "time_step_s": 2e-5,
                "end_time_s": 4e-3,
                "switching": "interpolated",
                "partitioning": "every_line"
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "VS0",
                    "nodes": ["src0", "gnd"],
                    "waveform": {"type": "dc", "value": 100.0}
                },
                {
                    "type": "controlled_switch",
                    "name": "SW0",
                    "nodes": ["src0", "n0"],
                    "gate": "gate0"
                },
                {
                    "type": "diode",
                    "name": "D0",
                    "nodes": ["gnd", "n0"]
                },
                {
                    "type": "inductor",
                    "name": "L0",
                    "nodes": ["n0", "b0"],
                    "inductance_h": 2e-3
                },
                {
                    "type": "resistor",
                    "name": "R0",
                    "nodes": ["b0", "gnd"],
                    "resistance_ohm": 20.0
                },
                {
                    "type": "bergeron_line",
                    "name": "TL",
                    "nodes": [["b0"], ["b1"]],
                    "length_km": 30.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.2]],
                        "inductance_h_per_km": [[1.3e-3]],
                        "capacitance_f_per_km": [[9e-9]]
                    }
                },
                {
                    "type": "voltage_source",
                    "name": "VS1",
                    "nodes": ["src1", "gnd"],
                    "waveform": {"type": "dc", "value": 80.0}
                },
                {
                    "type": "controlled_switch",
                    "name": "SW1",
                    "nodes": ["src1", "n1"],
                    "gate": "gate1"
                },
                {
                    "type": "diode",
                    "name": "D1",
                    "nodes": ["gnd", "n1"]
                },
                {
                    "type": "inductor",
                    "name": "L1",
                    "nodes": ["n1", "b1"],
                    "inductance_h": 2e-3
                },
                {
                    "type": "controlled_resistor",
                    "name": "RC1",
                    "nodes": ["b1", "gnd"],
                    "signal": "r_cmd",
                    "initial_resistance_ohm": 25.0,
                    "minimum_resistance_ohm": 10.0,
                    "maximum_resistance_ohm": 100.0
                }
            ],
            "controls": [
                {"type": "measurement", "name": "vb0", "quantity": {"type": "node_voltage", "node": "b0"}},
                {"type": "pi", "name": "pi0", "input": "vb0", "proportional_gain": 0.002, "integral_gain_per_s": 1.0},
                {"type": "constant", "name": "d0_base", "value": 0.45},
                {"type": "expression", "name": "ref0", "inputs": ["d0_base", "pi0"], "expression": "d0_base - 0.05 * pi0"},
                {"type": "triangle_wave", "name": "tri0", "frequency_hz": 2000.0, "minimum": 0.0, "maximum": 1.0, "phase_deg": 0.0},
                {"type": "comparator", "name": "gate0", "inputs": ["ref0", "tri0"]},

                {"type": "constant", "name": "d1_base", "value": 0.55},
                {"type": "constant", "name": "d1_bias", "value": 0.05},
                {"type": "gain", "name": "d1_scaled", "input": "d1_base", "gain": 0.9},
                {"type": "sum", "name": "ref1", "inputs": ["d1_scaled", "d1_bias"], "signs": [1.0, -1.0]},
                {"type": "triangle_wave", "name": "tri1", "frequency_hz": 3300.0, "minimum": 0.0, "maximum": 1.0, "phase_deg": 35.0},
                {"type": "comparator", "name": "gate1", "inputs": ["ref1", "tri1"]},
                {"type": "constant", "name": "r_cmd", "value": 25.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "b0"},
                {"type": "node_voltage", "node": "b1"},
                {"type": "branch_current", "component": "L0"},
                {"type": "branch_current", "component": "L1"}
            ]
        });

        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");

        // Verify each part builds a strictly pruned `PartPreview` with only its
        // own carrier in `turning`.
        let (sim_check, _, _, _, _, _) = setup_step_by_step(&model);
        let each = sim_check.each.as_ref().expect("divided into parts");
        assert_eq!(each.parts.len(), 2);
        let p0 = each.parts[0].preview_plan.as_ref().expect("part 0 plan");
        let p1 = each.parts[1].preview_plan.as_ref().expect("part 1 plan");
        assert_eq!(p0.turning().len(), 1);
        assert_eq!(p1.turning().len(), 1);
        assert_ne!(p0.turning()[0], p1.turning()[0]);

        // Reference runner: runs `step_each` with `preview_plan` cleared on
        // every part so every preview uses the full-graph path.
        let run_full_preview_ref = |with_hook: bool| -> (BitRows, BitEvents) {
            let mut sim = Simulator::from_model(&loaded.model).expect("builds");
            let ref0_idx = sim
                .signal_names()
                .iter()
                .position(|n| n == "d0_base")
                .expect("d0_base");
            let ref1_idx = sim
                .signal_names()
                .iter()
                .position(|n| n == "d1_base")
                .expect("d1_base");
            let n = sim.unknowns();
            let mut stats = RunStats::default();
            let stages = Stages::new(sim.method, sim.h);
            for k in 0..sim.elements.len() {
                let made = sim.made(k);
                sim.elements[made].prepare(&stages).expect("prepares");
            }
            sim.boundary_regular = sim.layout.boundary(&sim.elements, stages.alpha());
            sim.prepare_each(&mut stats);
            for s in &mut sim.each.as_mut().expect("parts").parts {
                s.preview_plan = None;
            }
            sim.part_groups = super::super::parts::balanced(
                sim.layout.parts.iter().map(super::super::parts::work),
                1,
            );
            sim.link_groups = super::super::parts::balanced(sim.layout.links.iter().map(|_| 1), 1);
            let mut w = Work {
                b: vec![0.0; n],
                x: vec![0.0; n],
                x_start: Vec::new(),
                row: vec![0.0; sim.probes.len()],
                measured: vec![0.0; sim.measurements.len()],
                out_times: Vec::new(),
                out_values: Vec::new(),
                growth: super::super::growth::Growth::new(
                    1 + sim.steps / sim.interval.max(1),
                    sim.probes.len(),
                ),
                alternation: None,
                actions: Vec::new(),
                preview: vec![0.0; sim.controls.values.len()],
                vertices: Vec::new(),
                port_b: vec![0.0; sim.layout.port_count],
                port_x: vec![0.0; sim.layout.port_count],
                x_first: vec![0.0; if !sim.layout.is_whole() { n } else { 0 }],
                ahead: [
                    vec![0.0; sim.layout.port_count],
                    vec![0.0; sim.layout.port_count],
                ],
                ahead_ready: false,
                staged: vec![0.0; sim.outputs.as_ref().map_or(0, |o| o.destinations.len())],
                diode_states: Vec::with_capacity(sim.diodes.len()),
                diode_currents: Vec::with_capacity(sim.diodes.len()),
                instant_time: f64::NAN,
                instant_states: Vec::with_capacity(sim.diodes.len()),
                overrides: Vec::new(),
                controller_updates: Vec::new(),
                points: Vec::new(),
                preview_time: f64::NAN,
            };
            let mut steady = None;
            let mut hook = super::super::FnController(
                |t: f64, _cols: &[f64], _signals: &[f64], updates: &mut Vec<(usize, f64)>| {
                    updates.push((
                        ref0_idx,
                        0.35 + 0.25 * (2.0 * std::f64::consts::PI * 250.0 * t).sin(),
                    ));
                    updates.push((
                        ref1_idx,
                        0.60 - 0.15 * (2.0 * std::f64::consts::PI * 180.0 * t).cos(),
                    ));
                    Ok(())
                },
            );
            if with_hook {
                sim.start(&stages, &mut w, &mut steady, &mut hook, &mut stats)
                    .expect("start");
            } else {
                sim.start(
                    &stages,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("start");
            }
            let mut matrix = Matrix {
                lu: super::super::parts::Lu::new(sim.layout.parts.len()),
                alpha: stages.alpha(),
            };
            sim.refresh(&mut matrix.lu, stages.alpha(), 0.0, &mut stats)
                .expect("refresh");
            let mut rows = Vec::new();
            let mut emit_row = |t: f64, sim: &mut Simulator, w: &mut Work, stats: &mut RunStats| {
                let mut sink = |ts: f64, row: &[f64]| {
                    rows.push((
                        ts.to_bits(),
                        row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    ));
                    Ok(())
                };
                sim.emit(t, w, &mut sink, stats).expect("emit");
                Simulator::flush_output(w, &mut sink, stats).expect("flush");
            };
            emit_row(0.0, &mut sim, &mut w, &mut stats);
            for step in 0..sim.steps {
                let call_ctrl = with_hook && (step + 1) % 2 == 0;
                if with_hook {
                    sim.step_each(
                        step,
                        call_ctrl,
                        &stages,
                        &mut matrix,
                        &mut w,
                        &mut steady,
                        &mut hook,
                        &mut stats,
                    )
                    .expect("step");
                } else {
                    sim.step_each(
                        step,
                        false,
                        &stages,
                        &mut matrix,
                        &mut w,
                        &mut steady,
                        &mut super::super::NoController,
                        &mut stats,
                    )
                    .expect("step");
                }
                emit_row((step + 1) as f64 * sim.h, &mut sim, &mut w, &mut stats);
            }
            let events: BitEvents = stats
                .events
                .iter()
                .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
                .collect();
            assert!(stats.switching_by_parts);
            assert!(stats.instants_within_steps > 20);
            (rows, events)
        };

        let run_part_preview = |threads: usize, with_hook: bool| -> (BitRows, BitEvents) {
            let mut sim = Simulator::from_model(&loaded.model).expect("builds");
            sim.use_threads(threads);
            let ref0_idx = sim
                .signal_names()
                .iter()
                .position(|n| n == "d0_base")
                .expect("d0_base");
            let ref1_idx = sim
                .signal_names()
                .iter()
                .position(|n| n == "d1_base")
                .expect("d1_base");
            let mut rows = Vec::new();
            let mut sink = |t: f64, row: &[f64]| {
                rows.push((
                    t.to_bits(),
                    row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                ));
                Ok(())
            };
            let mut stats = RunStats::default();
            if with_hook {
                let mut hook = super::super::FnController(
                    |t: f64, _cols: &[f64], _signals: &[f64], updates: &mut Vec<(usize, f64)>| {
                        updates.push((
                            ref0_idx,
                            0.35 + 0.25 * (2.0 * std::f64::consts::PI * 250.0 * t).sin(),
                        ));
                        updates.push((
                            ref1_idx,
                            0.60 - 0.15 * (2.0 * std::f64::consts::PI * 180.0 * t).cos(),
                        ));
                        Ok(())
                    },
                );
                sim.run_loop_with_controller(&mut sink, 2, &mut hook, &mut stats)
                    .expect("hook run completes");
            } else {
                sim.run_loop_with_controller(
                    &mut sink,
                    1,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("run completes");
            }
            let events: BitEvents = stats
                .events
                .iter()
                .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
                .collect();
            assert!(stats.switching_by_parts);
            assert!(stats.instants_within_steps > 20);
            (rows, events)
        };

        for with_hook in [false, true] {
            let reference = run_full_preview_ref(with_hook);
            for threads in [1, 2, 4] {
                let actual = run_part_preview(threads, with_hook);
                assert_eq!(
                    actual, reference,
                    "PartPreview mismatch (with_hook={with_hook}, threads={threads})"
                );
            }
        }
    }

    fn solver_counts(stats: &RunStats) -> [u64; 13] {
        [
            stats.steps,
            stats.rows,
            stats.factorizations,
            stats.solves,
            stats.resolves,
            stats.max_resolves_per_step,
            stats.cycle_fallbacks,
            stats.instants_within_steps,
            stats.split_steps,
            stats.steps_solved_by_parts,
            stats.steps_with_actions,
            stats.max_condition_estimate.to_bits(),
            stats.parts as u64,
        ]
    }

    #[test]
    fn adaptive_grid_one_call_fires_on_busy_circuit_and_matches_threads_and_whole() {
        // (1) Eight-part Bergeron-coupled PWM inverter circuit in `grid` mode:
        // verify that adaptive `one_call` activates on multi-threaded runs,
        // handles quiet steps inside `one_call` with consistent `all_regular_alpha`,
        // `matrix.alpha`, and `steps_solved_by_parts`, and matches 1/2/4/8 threads
        // (and part orders) bit-for-bit on rows, events, and all solver counts.
        for method in ["2s-dirk", "trapezoidal"] {
            let mut model = inverters(&[]);
            model["simulation"]["method"] = json!(method);
            model["simulation"]["switching"] = json!("grid");
            model["simulation"]["end_time_s"] = json!(0.004);

            // Step-by-step on 4 threads to observe `one_call` firing on both
            // active and quiet steps.
            let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) =
                setup_step_by_step(&model);
            sim.use_threads(4);
            sim.pool = super::super::pool::Pool::new(4);
            let mut one_call_active = 0u64;
            let mut one_call_quiet = 0u64;
            for step in 0..sim.steps {
                let will_one_call = sim.one_call(step, false);
                let plain_before = stats.steps_solved_by_parts;
                sim.step_each(
                    step,
                    false,
                    &stages,
                    &mut matrix,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("step completes");
                let was_quiet = stats.steps_solved_by_parts > plain_before;
                if will_one_call {
                    if was_quiet {
                        one_call_quiet += 1;
                        assert!(
                            sim.each().all_regular_alpha,
                            "{method} step {step}: quiet grid one_call must set all_regular_alpha"
                        );
                        assert_eq!(matrix.alpha, stages.alpha());
                    } else {
                        one_call_active += 1;
                    }
                }
            }
            sim.pool = None;
            assert!(
                one_call_active > 100,
                "{method}: expected adaptive grid one_call to fire frequently (got {one_call_active})"
            );
            assert!(
                one_call_quiet > 10,
                "{method}: expected quiet steps inside grid one_call (got {one_call_quiet})"
            );

            // Bit-exact rows, events, and solver counts across 1/2/4/8 threads
            // (1T keeps `one_call == false`, 2/4/8T fire `one_call == true`).
            let (ref_rows, ref_events, ref_stats, ref_sim) = run_parts_bits(&model, Way::exact(1));
            assert!(ref_stats.switching_by_parts);
            assert!(ref_stats.steps_with_actions > ref_stats.steps / 2);
            assert!(ref_stats.steps_solved_by_parts > 0);
            assert_eq!(
                ref_stats.steps_with_actions + ref_stats.steps_solved_by_parts,
                ref_stats.steps
            );
            assert!(ref_sim.each().grid_mostly_active());
            assert!(!ref_sim.one_call(ref_stats.steps, false));
            let ref_counts = solver_counts(&ref_stats);
            for threads in [2, 4, 8] {
                for order in [0, 1, 7] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, events, stats, sim) = run_parts_bits(&model, way);
                    assert!(sim.each().grid_mostly_active());
                    assert_eq!(
                        (rows, events, solver_counts(&stats)),
                        (ref_rows.clone(), ref_events.clone(), ref_counts),
                        "{method}: {threads}T order {order} mismatch"
                    );
                }
            }
        }

        // (2) Four-part frequently switching `grid` circuit under 2S-DIRK:
        // verify bit-exact match across `threads = 1/2/4/8` and
        // `whole_switching = true` (`OPENKEITO_WHOLE_SWITCHING`) on rows,
        // events, and solver counts.
        let mut components = Vec::new();
        let mut controls = Vec::new();
        let mut outputs = Vec::new();
        let freqs = [11200.0, 13100.0, 15300.0, 17400.0];
        let phases = [0.0, 27.0, 61.0, 113.0];
        for (k, (&freq, &phase)) in freqs.iter().zip(&phases).enumerate() {
            components.extend([
                json!({
                    "type": "voltage_source",
                    "name": format!("V{k}"),
                    "nodes": [format!("src{k}"), "gnd"],
                    "waveform": {"type": "dc", "value": 100.0 + 10.0 * k as f64}
                }),
                json!({
                    "type": "controlled_switch",
                    "name": format!("SW{k}"),
                    "nodes": [format!("src{k}"), format!("n{k}")],
                    "gate": format!("gate{k}")
                }),
                json!({
                    "type": "resistor",
                    "name": format!("R{k}"),
                    "nodes": [format!("n{k}"), "gnd"],
                    "resistance_ohm": 10.0 + k as f64
                }),
                json!({
                    "type": "inductor",
                    "name": format!("L{k}"),
                    "nodes": [format!("n{k}"), "gnd"],
                    "inductance_h": 5e-3
                }),
            ]);
            controls.extend([
                json!({"type": "constant", "name": format!("ref{k}"), "value": 0.45 + 0.03 * k as f64}),
                json!({
                    "type": "triangle_wave",
                    "name": format!("tri{k}"),
                    "frequency_hz": freq,
                    "minimum": 0.0,
                    "maximum": 1.0,
                    "phase_deg": phase
                }),
                json!({
                    "type": "comparator",
                    "name": format!("gate{k}"),
                    "inputs": [format!("ref{k}"), format!("tri{k}")]
                }),
            ]);
            outputs.push(json!({"type": "node_voltage", "node": format!("n{k}")}));
            outputs.push(json!({"type": "branch_current", "component": format!("L{k}")}));
        }
        let multi_sw = json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {
                "time_step_s": 10e-6,
                "end_time_s": 0.004,
                "method": "2s-dirk",
                "switching": "grid",
                "partitioning": "every_line"
            },
            "components": components,
            "controls": controls,
            "outputs": outputs
        });

        let loaded = openkeito_model::load_str(&multi_sw.to_string()).expect("valid model");
        let mut whole_sim = Simulator::from_model(&loaded.model).expect("builds");
        whole_sim.whole_switching = true;
        whole_sim.use_threads(1);
        let mut whole_rows = Vec::new();
        let mut whole_sink = |t: f64, row: &[f64]| {
            whole_rows.push((
                t.to_bits(),
                row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ));
            Ok(())
        };
        let mut whole_stats = RunStats::default();
        whole_sim
            .run_loop_with_controller(
                &mut whole_sink,
                1,
                &mut super::super::NoController,
                &mut whole_stats,
            )
            .expect("whole run completes");
        assert!(!whole_stats.switching_by_parts);
        let whole_events: BitEvents = whole_stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        let whole_counts = solver_counts(&whole_stats);
        assert!(whole_stats.steps_with_actions > whole_stats.steps / 2);
        assert!(whole_stats.steps_solved_by_parts > 0);

        for threads in [1, 2, 4, 8] {
            let (rows, events, stats, sim) = run_parts_bits(&multi_sw, Way::exact(threads));
            assert!(stats.switching_by_parts);
            assert!(sim.each().grid_mostly_active());
            assert_eq!(
                (rows, events, solver_counts(&stats)),
                (whole_rows.clone(), whole_events.clone(), whole_counts),
                "busy 4-part grid {threads}T must match whole switching bit-for-bit"
            );
        }
    }

    #[test]
    fn quiet_grid_circuit_never_triggers_adaptive_one_call_and_uses_plain_step() {
        // A divided `grid` ring with a brief fault acts on only a few steps out
        // of 2000: adaptive `one_call` must never trigger, and quiet steps must
        // stay on `plain_step`.
        for method in ["2s-dirk", "trapezoidal"] {
            let model = ring_with(12, method, "grid", true);
            let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) =
                setup_step_by_step(&model);
            sim.use_threads(4);
            sim.pool = super::super::pool::Pool::new(4);
            for step in 0..sim.steps {
                assert!(
                    !sim.one_call(step, false),
                    "{method} step {step}: quiet grid ring must never enable one_call"
                );
                assert!(
                    sim.each().grid_act_recent.count_ones() < Each::GRID_ONE_CALL_MIN_ACTIVE,
                    "{method} step {step}: recent active count unexpectedly reached threshold"
                );
                sim.step_each(
                    step,
                    false,
                    &stages,
                    &mut matrix,
                    &mut w,
                    &mut steady,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect("step completes");
            }
            sim.pool = None;
            assert!(
                stats.steps_solved_by_parts > stats.steps - 20,
                "{method}: expected nearly all steps on plain_step (got {} / {})",
                stats.steps_solved_by_parts,
                stats.steps
            );

            let (ref_rows, ref_events, ref_stats, _) = run_parts_bits(&model, Way::exact(1));
            let ref_counts = solver_counts(&ref_stats);
            for threads in [2, 4, 8] {
                let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                assert!(!sim.each().grid_mostly_active());
                assert_eq!(
                    (rows, events, solver_counts(&stats)),
                    (ref_rows.clone(), ref_events.clone(), ref_counts),
                    "{method}: quiet grid ring {threads}T mismatch"
                );
            }
        }
    }

    #[test]
    fn group_mutex_with_fewer_groups_than_parts_is_bit_exact() {
        // Eight parts dispatched across 2 and 4 thread groups (fewer groups
        // than parts) as well as 1 and 8 threads, including mid-run regrouping
        // via `PartBalance`, must match bit-for-bit across all thread counts.
        for switching in ["interpolated", "grid"] {
            let mut model = inverters(&[1, 2, 4, 6]);
            model["simulation"]["switching"] = json!(switching);
            model["simulation"]["end_time_s"] = json!(0.006);

            let (ref_rows, ref_events, ref_stats, _) = run_parts_bits(&model, Way::exact(1));
            let ref_counts = solver_counts(&ref_stats);
            assert_eq!(ref_stats.parts, 8);

            for threads in [2, 4, 8] {
                let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                assert_eq!(sim.each().groups.len(), threads);
                assert_eq!(sim.each().part_group.len(), 8);
                assert_eq!(
                    (rows, events, solver_counts(&stats)),
                    (ref_rows.clone(), ref_events.clone(), ref_counts),
                    "{switching}: {threads}T group-mutex mismatch"
                );
            }

            // Also verify dynamic regrouping (`PartBalance`) with 2 groups < 8 parts.
            let way_regroup = Way {
                balance: Some(16),
                ..Way::exact(2)
            };
            let (one_text, _, _) = run_way(&model, Way::exact(1));
            let (regroup_text, regroup_stats, history) = run_way(&model, way_regroup);
            assert!(
                !history.is_empty(),
                "{switching}: expected dynamic regrouping"
            );
            assert_eq!(
                regroup_text, one_text,
                "{switching}: dynamic regrouping mismatch"
            );
            assert_eq!(solver_counts(&regroup_stats), ref_counts);
        }
    }

    #[test]
    fn mixed_frequency_grid_one_call_matches_threads_across_lock_actions() {
        // Mixed carrier frequencies (fast inverters alongside 400 Hz inverters)
        // in `grid` mode: adaptive `one_call` activates on multi-threaded runs
        // while a Bergeron line end crosses `LOCK_ACTIONS` on a step where its
        // opposite end is quiet. Every thread count (1/2/4/8) and part order
        // must match bit-for-bit on all rows, events, and solver counts.
        for method in ["2s-dirk", "trapezoidal"] {
            let mut model = inverters(&[0, 1, 2, 3]);
            model["simulation"]["method"] = json!(method);
            model["simulation"]["switching"] = json!("grid");
            model["simulation"]["end_time_s"] = json!(0.004);
            for k in 5..8 {
                let carrier = model["controls"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["name"] == format!("carrier{k}"))
                    .expect("a carrier");
                carrier["frequency_hz"] = json!(400.0);
            }

            let (ref_rows, ref_events, ref_stats, ref_sim) = run_parts_bits(&model, Way::exact(1));
            assert!(ref_stats.switching_by_parts);
            assert!(ref_sim.each().grid_mostly_active());
            assert!(!ref_sim.one_call(ref_stats.steps, false));
            let ref_counts = solver_counts(&ref_stats);

            for threads in [2, 4, 8] {
                for order in [0, 1, 7] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, events, stats, sim) = run_parts_bits(&model, way);
                    assert!(sim.each().grid_mostly_active());
                    assert_eq!(
                        (rows, events, solver_counts(&stats)),
                        (ref_rows.clone(), ref_events.clone(), ref_counts),
                        "{method}: mixed-frequency grid {threads}T order {order} mismatch"
                    );
                }
            }
        }
    }

    #[test]
    fn per_part_peaks_and_condition_isolate_diode_part_from_other_parts() {
        // Four parts connected by Bergeron lines whose travel time exceeds the
        // run duration, so no travelling wave crosses between parts. Changing
        // the voltage/current scale (10 V -> 10 MV, 1 A -> 100 MA) and matrix
        // condition number (10 -> >1e9) of the other parts must not move the
        // diode part's `run_peaks`, `regular_condition`, `min_part`, events,
        // or output rows by a single bit, while circuit-wide aggregates still
        // reflect all parts and threads 1/2/4/8 + part orders match bit-for-bit.
        let build = |method: &str,
                     switching: &str,
                     v_other: f64,
                     r_load: f64,
                     r_small: f64,
                     l_float: f64,
                     r_large: f64| {
            let mut components = vec![
                // Part 0: low-voltage diode rectifier + switch opening 100 ns after a grid point.
                // Start V0 slightly negative so D0 is blocking at t = 0+ (which is solved
                // over the whole circuit) and switches purely during the per-part steps.
                json!({
                    "type": "voltage_source",
                    "name": "V0",
                    "nodes": ["p0_src", "gnd"],
                    "waveform": {
                        "type": "sine",
                        "amplitude": 5.0,
                        "frequency_hz": 500.0,
                        "phase_deg": -10.0
                    }
                }),
                json!({
                    "type": "resistor",
                    "name": "R0_src",
                    "nodes": ["p0_src", "p0_an"],
                    "resistance_ohm": 1.0
                }),
                json!({
                    "type": "diode",
                    "name": "D0",
                    "nodes": ["p0_an", "p0_out"]
                }),
                json!({
                    "type": "resistor",
                    "name": "R0_load",
                    "nodes": ["p0_out", "gnd"],
                    "resistance_ohm": 10.0
                }),
                json!({
                    "type": "capacitor",
                    "name": "C0_load",
                    "nodes": ["p0_out", "gnd"],
                    "capacitance_f": 50e-6
                }),
                json!({
                    "type": "switch",
                    "name": "SW0",
                    "nodes": ["p0_out", "p0_sw"],
                    "initially_closed": false,
                    "close_time_s": 500.1e-6
                }),
                json!({
                    "type": "resistor",
                    "name": "R0_sw",
                    "nodes": ["p0_sw", "gnd"],
                    "resistance_ohm": 20.0
                }),
            ];
            for k in 1..=3usize {
                components.push(json!({
                    "type": "bergeron_line",
                    "name": format!("L{k}"),
                    "nodes": [["p0_an"], [format!("p{k}_end")]],
                    "length_km": 800.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.0]],
                        "inductance_h_per_km": [[1.0e-3]],
                        "capacitance_f_per_km": [[1.0e-8]]
                    }
                }));
                components.push(json!({
                    "type": "voltage_source",
                    "name": format!("V{k}"),
                    "nodes": [format!("p{k}_src"), "gnd"],
                    "waveform": {
                        "type": "sine",
                        "amplitude": v_other,
                        "frequency_hz": 500.0,
                        "phase_deg": 0.0
                    }
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": format!("R{k}_small"),
                    "nodes": [format!("p{k}_src"), format!("p{k}_end")],
                    "resistance_ohm": r_small
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": format!("R{k}_load"),
                    "nodes": [format!("p{k}_end"), "gnd"],
                    "resistance_ohm": r_load
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": format!("R{k}_large1"),
                    "nodes": [format!("p{k}_end"), format!("p{k}_hi1")],
                    "resistance_ohm": r_large
                }));
                components.push(json!({
                    "type": "inductor",
                    "name": format!("L{k}_float"),
                    "nodes": [format!("p{k}_hi1"), format!("p{k}_hi2")],
                    "inductance_h": l_float
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": format!("R{k}_large2"),
                    "nodes": [format!("p{k}_hi2"), "gnd"],
                    "resistance_ohm": r_large
                }));
            }
            json!({
                "format": "openkeito-model",
                "version": openkeito_model::VERSION,
                "simulation": {
                    "time_step_s": 10e-6,
                    "end_time_s": 2.0e-3,
                    "method": method,
                    "switching": switching,
                    "partitioning": "every_line"
                },
                "components": components,
                "outputs": [
                    { "type": "node_voltage", "node": "p0_out" },
                    { "type": "branch_current", "component": "D0" },
                    { "type": "node_voltage", "node": "p0_sw" },
                    { "type": "node_voltage", "node": "p1_end" }
                ]
            })
        };

        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["interpolated", "grid"] {
                let low = build(method, switching, 10.0, 10.0, 1.0, 1.0e-3, 10.0);
                let high = build(method, switching, 1.0e7, 0.1, 1.0e-4, 1.0e-9, 1.0e6);

                let (low_rows, low_events, low_stats, low_sim) =
                    run_parts_bits(&low, Way::exact(1));
                let (high_rows, high_events, high_stats, high_sim) =
                    run_parts_bits(&high, Way::exact(1));

                assert!(low_stats.switching_by_parts && high_stats.switching_by_parts);
                assert_eq!(low_stats.parts, 4);
                assert_eq!(high_stats.parts, 4);

                // Find the part that owns diode D0.
                let p0 = low_sim
                    .each()
                    .parts
                    .iter()
                    .position(|s| !s.diodes.is_empty())
                    .expect("diode part");
                let p0_high = high_sim
                    .each()
                    .parts
                    .iter()
                    .position(|s| !s.diodes.is_empty())
                    .expect("diode part");
                assert_eq!(p0, p0_high);

                // Circuit-wide aggregates still record the extreme parts.
                assert!(
                    high_sim.peaks.0 > 1.0e6 && high_sim.peaks.1 > 1.0e7,
                    "{method}/{switching}: expected circuit-wide peaks > (1e6, 1e7), got {:?}",
                    high_sim.peaks
                );
                assert!(
                    high_sim.regular_condition.get() > 1.0e9,
                    "{method}/{switching}: expected circuit-wide regular_condition > 1e9, got {}",
                    high_sim.regular_condition.get()
                );

                // Part 0's own peaks, regular_condition, and min_part are untouched to the bit.
                assert_eq!(
                    high_sim.each().parts[p0].run_peaks.0.to_bits(),
                    low_sim.each().parts[p0].run_peaks.0.to_bits(),
                    "{method}/{switching}: diode part voltage peak drifted"
                );
                assert_eq!(
                    high_sim.each().parts[p0].run_peaks.1.to_bits(),
                    low_sim.each().parts[p0].run_peaks.1.to_bits(),
                    "{method}/{switching}: diode part current peak drifted"
                );
                assert_eq!(
                    high_sim.each().parts[p0].regular_condition.to_bits(),
                    low_sim.each().parts[p0].regular_condition.to_bits(),
                    "{method}/{switching}: diode part regular_condition drifted"
                );
                assert_eq!(
                    high_sim.min_part_of(p0, 510e-6).to_bits(),
                    low_sim.min_part_of(p0, 510e-6).to_bits(),
                    "{method}/{switching}: diode part min_part drifted"
                );
                assert!(
                    high_sim.min_part_of(p0, 510e-6) < 1.0e-10
                        && high_sim.min_part(510e-6) > 1.0e-7,
                    "{method}/{switching}: expected part min_part ({}) << circuit min_part ({})",
                    high_sim.min_part_of(p0, 510e-6),
                    high_sim.min_part(510e-6)
                );

                // Part 0 outputs (columns 0..3) and events (D0, SW0) are bit-for-bit identical.
                let low_p0_rows: Vec<(u64, Vec<u64>)> = low_rows
                    .iter()
                    .map(|(t, cols)| (*t, cols[..3].to_vec()))
                    .collect();
                let high_p0_rows: Vec<(u64, Vec<u64>)> = high_rows
                    .iter()
                    .map(|(t, cols)| (*t, cols[..3].to_vec()))
                    .collect();
                assert_eq!(
                    high_p0_rows, low_p0_rows,
                    "{method}/{switching}: diode part rows changed when other parts changed"
                );
                assert_eq!(
                    high_events, low_events,
                    "{method}/{switching}: diode part events changed when other parts changed"
                );
                assert!(
                    high_events.iter().any(|(_, c, _)| c == "D0"),
                    "{method}/{switching}: expected diode events"
                );
                if switching == "interpolated" {
                    let sw_time = high_events
                        .iter()
                        .find(|(_, c, _)| c == "SW0")
                        .map(|(t, _, _)| f64::from_bits(*t))
                        .expect("SW0 event");
                    assert!(
                        (sw_time - 500.1e-6).abs() < 1e-12,
                        "{method}: expected SW0 split at 500.1 us (not snapped), got {sw_time}"
                    );
                }

                // Multi-threaded runs (1/2/4/8T) and part orders match bit-for-bit.
                let ref_counts = solver_counts(&high_stats);
                for threads in [2, 4, 8] {
                    for order in [0, 1, 3] {
                        let way = Way {
                            order,
                            ..Way::exact(threads)
                        };
                        let (rows, events, stats, sim) = run_parts_bits(&high, way);
                        assert_eq!(
                            (rows, events, solver_counts(&stats)),
                            (high_rows.clone(), high_events.clone(), ref_counts),
                            "{method}/{switching}: {threads}T order {order} mismatch"
                        );
                        for p in 0..4 {
                            assert_eq!(
                                (
                                    sim.each().parts[p].run_peaks.0.to_bits(),
                                    sim.each().parts[p].run_peaks.1.to_bits(),
                                    sim.each().parts[p].regular_condition.to_bits(),
                                ),
                                (
                                    high_sim.each().parts[p].run_peaks.0.to_bits(),
                                    high_sim.each().parts[p].run_peaks.1.to_bits(),
                                    high_sim.each().parts[p].regular_condition.to_bits(),
                                ),
                                "{method}/{switching}: part {p} state mismatch on {threads}T order {order}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn plain_step_updates_per_part_run_peaks_matching_one_call_across_threads() {
        // In `grid` mode with diodes, quiet steps take `plain_step` on 1T while
        // multi-threaded runs fuse `grid_point` + `whole` into `one_call` once
        // `grid_mostly_active()` holds. Every part's `run_peaks`, output rows,
        // events, and solver counts must match bit-for-bit across 1/2/4/8T.
        for method in ["2s-dirk", "trapezoidal"] {
            let mut model = inverters(&[0, 1, 2, 3]);
            model["simulation"]["method"] = json!(method);
            model["simulation"]["switching"] = json!("grid");
            model["simulation"]["end_time_s"] = json!(0.004);
            for k in 4..8 {
                let carrier = model["controls"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["name"] == format!("carrier{k}"))
                    .expect("a carrier");
                carrier["frequency_hz"] = json!(400.0);
            }

            let (ref_rows, ref_events, ref_stats, ref_sim) = run_parts_bits(&model, Way::exact(1));
            assert!(ref_stats.switching_by_parts);
            assert!(
                ref_stats.steps_solved_by_parts > 0,
                "{method}: expected quiet plain_step steps on 1T"
            );
            assert!(ref_sim.each().grid_mostly_active());
            let ref_counts = solver_counts(&ref_stats);

            for threads in [2, 4, 8] {
                for order in [0, 1, 5] {
                    let way = Way {
                        order,
                        ..Way::exact(threads)
                    };
                    let (rows, events, stats, sim) = run_parts_bits(&model, way);
                    assert_eq!(
                        (rows, events, solver_counts(&stats)),
                        (ref_rows.clone(), ref_events.clone(), ref_counts),
                        "{method}: grid plain_step vs one_call mismatch on {threads}T order {order}"
                    );
                    for p in 0..ref_sim.each().parts.len() {
                        assert_eq!(
                            (
                                sim.each().parts[p].run_peaks.0.to_bits(),
                                sim.each().parts[p].run_peaks.1.to_bits(),
                                sim.each().parts[p].regular_condition.to_bits(),
                            ),
                            (
                                ref_sim.each().parts[p].run_peaks.0.to_bits(),
                                ref_sim.each().parts[p].run_peaks.1.to_bits(),
                                ref_sim.each().parts[p].regular_condition.to_bits(),
                            ),
                            "{method}: part {p} run_peaks/regular_condition mismatch on {threads}T order {order}"
                        );
                    }
                }
            }
        }
    }

    /// Runs `model` with whole-circuit `Controls` (`without_part_controls`) or
    /// whole-circuit switching (`with_whole_switching`) and returns exact bit
    /// rows, events and stats.
    fn run_control_reference(
        model: &Value,
        whole_switching: bool,
    ) -> (BitRows, BitEvents, RunStats) {
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .without_part_controls()
            .with_whole_switching(whole_switching);
        sim.use_threads(1);
        let mut rows = Vec::new();
        let mut sink = |t: f64, row: &[f64]| {
            rows.push((
                t.to_bits(),
                row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            ));
            Ok(())
        };
        let mut stats = RunStats::default();
        sim.run_loop_with_controller(&mut sink, 1, &mut super::super::NoController, &mut stats)
            .expect("reference run completes");
        let events = stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect();
        (rows, events, stats)
    }

    #[test]
    fn part_controls_open_loop_inverters_individual_and_shared_carrier_match_whole_controls() {
        // Test (1): open-loop 8-inverter circuits with (a) individual carriers +
        // shared sine modulation and (b) one shared stateless triangle carrier +
        // shared sine modulation must both enable `PartControls` and match
        // whole `Controls` bit-for-bit on all outputs, events, and solver counts.
        for shared_carrier in [false, true] {
            for switching in ["interpolated", "grid"] {
                let mut model = inverters(&[0, 1, 2, 3]);
                model["simulation"]["switching"] = json!(switching);
                model["simulation"]["end_time_s"] = json!(0.004);
                if shared_carrier {
                    let controls = model["controls"].as_array_mut().unwrap();
                    controls.retain(|c| {
                        let name = c["name"].as_str().unwrap_or("");
                        !name.starts_with("carrier") || name == "carrier0"
                    });
                    for c in controls.iter_mut() {
                        if let Some(inputs) = c.get_mut("inputs").and_then(|v| v.as_array_mut()) {
                            for inp in inputs.iter_mut() {
                                if inp.as_str().is_some_and(|s| s.starts_with("carrier")) {
                                    *inp = json!("carrier0");
                                }
                            }
                        }
                    }
                }
                // Include signal probes to verify `PartControls` -> `Controls::values` sync.
                model["outputs"].as_array_mut().unwrap().extend([
                    json!({"type": "signal", "signal": "m_a"}),
                    json!({"type": "signal", "signal": "gp0a"}),
                    json!({"type": "signal", "signal": "gp7c"}),
                ]);

                let (ref_rows, ref_events, ref_stats) = run_control_reference(&model, false);
                assert!(ref_stats.switching_by_parts);
                assert!(!ref_stats.controls_by_parts);
                let ref_counts = solver_counts(&ref_stats);

                for threads in [1, 2, 4, 8] {
                    for order in [0, 1, 5] {
                        let way = Way {
                            order,
                            ..Way::exact(threads)
                        };
                        let (rows, events, stats, sim) = run_parts_bits(&model, way);
                        assert!(stats.switching_by_parts);
                        assert!(
                            stats.controls_by_parts,
                            "shared_carrier={shared_carrier}/{switching}: expected PartControls active"
                        );
                        assert!(
                            sim.each()
                                .parts
                                .iter()
                                .all(|s| s.controls.as_ref().is_some_and(|pc| !pc.is_empty())),
                            "shared_carrier={shared_carrier}/{switching}: every inverter part should own PartControls"
                        );
                        assert_eq!(
                            (
                                rows,
                                events,
                                solver_counts(&stats),
                                stats.control_loop_iterations,
                            ),
                            (
                                ref_rows.clone(),
                                ref_events.clone(),
                                ref_counts,
                                ref_stats.control_loop_iterations,
                            ),
                            "shared_carrier={shared_carrier}/{switching} {threads}T order {order} mismatch"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn part_controls_closed_loop_stateful_blocks_and_step_boundary_match_whole_controls() {
        // Test (2): closed-loop per-part stateful controls (Measurement,
        // ThreePhaseMeasurement, PositiveSequence, Pll, Pi, Integrator in an
        // algebraic loop, Delay, Timer(grid), InitialValue, Expression,
        // PiecewiseLinear, Table2d, shared Step on an exact grid-point boundary
        // plus mid-step Step, shared Ramp, shared Constant) across 4 parts.
        // Verifies bit-exact agreement with whole `Controls`, with whole
        // switching (`with_whole_switching(true)`), and across `2s-dirk` /
        // `trapezoidal`, `grid` / `interpolated`, `threads = 1/2/4/8`, and
        // mid-run `reclaim_from_parts`.
        let h = 20e-6;
        let build = |method: &str, switching: &str, with_substep_switch: bool| {
            let mut components = vec![json!({
                "type": "three_phase_source",
                "name": "G0",
                "bus": "b0",
                "line_voltage_rms_v": 400.0,
                "frequency_hz": 50.0,
                "impedance": {
                    "type": "sequence",
                    "r1_ohm": 0.1,
                    "l1_h": 1e-3,
                    "r0_ohm": 0.2,
                    "l0_h": 2e-3
                }
            })];
            let mut controls = vec![
                json!({"type": "constant", "name": "zero", "value": 0.0}),
                json!({"type": "constant", "name": "vref_base", "value": 300.0}),
                // Exact grid-point boundary (20 * h = 400 us) plus a sub-tolerance
                // offset (+0.5e-9 * h) where `step_on_grid` returns `after` (1.0)
                // while `step_at` (preview) returns `before` (0.0).
                json!({"type": "step", "name": "step_grid", "time_s": 20.0 * h, "before": 0.0, "after": 1.0}),
                json!({"type": "step", "name": "step_grid_tol", "time_s": 20.0 * h + 0.5e-9 * h, "before": 0.0, "after": 1.0}),
                // Mid-step step (25.5 * h): exercises within-step preview.
                json!({"type": "step", "name": "step_mid", "time_s": 25.5 * h, "before": 0.0, "after": 1.0}),
                json!({"type": "ramp", "name": "ramp_shared", "start_time_s": 5.0 * h, "slope_per_s": 500.0, "initial": 0.1}),
            ];
            let mut outputs = Vec::new();
            let n_parts = 4usize;
            for p in 0..n_parts {
                let next = (p + 1) % n_parts;
                components.push(json!({
                    "type": "bergeron_line",
                    "name": format!("L{p}"),
                    "buses": [format!("b{p}"), format!("b{next}")],
                    "length_km": 40.0,
                    "per_km": {
                        "type": "sequence",
                        "r1_ohm_per_km": 0.03,
                        "l1_h_per_km": 0.9e-3,
                        "c1_f_per_km": 12.7e-9,
                        "r0_ohm_per_km": 0.2,
                        "l0_h_per_km": 3e-3,
                        "c0_f_per_km": 7e-9
                    }
                }));
                components.push(json!({
                    "type": "coupled_rl",
                    "name": format!("LD{p}"),
                    "buses": [format!("b{p}"), "gnd"],
                    "impedance": {
                        "type": "sequence",
                        "r1_ohm": 20.0 + p as f64 * 2.0,
                        "l1_h": 5e-3,
                        "r0_ohm": 20.0,
                        "l0_h": 5e-3
                    }
                }));
                // Local controlled resistor driven by closed-loop expression + step.
                components.push(json!({
                    "type": "controlled_resistor",
                    "name": format!("CR{p}"),
                    "nodes": [format!("b{p}.a"), "gnd"],
                    "signal": format!("r_cmd{p}"),
                    "initial_resistance_ohm": 50.0,
                    "minimum_resistance_ohm": 5.0,
                    "maximum_resistance_ohm": 500.0
                }));
                // Local switch switched at exact grid-point step boundary (or mid-step in part 0).
                if p == 0 && with_substep_switch {
                    components.push(json!({
                        "type": "controlled_switch",
                        "name": "SW_SUB0",
                        "nodes": ["b0.b", "sw0_load"],
                        "gate": "gate_sub0"
                    }));
                    components.push(json!({
                        "type": "resistor",
                        "name": "R_SW_SUB0",
                        "nodes": ["sw0_load", "gnd"],
                        "resistance_ohm": 30.0
                    }));
                    controls.push(json!({
                        "type": "triangle_wave",
                        "name": "carr_sub0",
                        "frequency_hz": 2000.0,
                        "minimum": -1.0,
                        "maximum": 1.0
                    }));
                    controls.push(json!({
                        "type": "gain",
                        "name": "pi0_scaled",
                        "input": "pi0",
                        "gain": 0.005
                    }));
                    controls.push(json!({
                        "type": "sum",
                        "name": "mod_sub0",
                        "inputs": ["step_mid", "pi0_scaled"],
                        "signs": [1.0, 1.0]
                    }));
                    controls.push(json!({
                        "type": "comparator",
                        "name": "gate_sub0",
                        "inputs": ["mod_sub0", "carr_sub0"]
                    }));
                } else {
                    components.push(json!({
                        "type": "controlled_switch",
                        "name": format!("SW_GRID{p}"),
                        "nodes": [format!("b{p}.c"), format!("swg{p}")],
                        "gate": format!("gate_grid{p}")
                    }));
                    components.push(json!({
                        "type": "resistor",
                        "name": format!("R_SWG{p}"),
                        "nodes": [format!("swg{p}"), "gnd"],
                        "resistance_ohm": 40.0
                    }));
                    controls.push(json!({
                        "type": "comparator",
                        "name": format!("gate_grid{p}"),
                        "inputs": ["step_grid", "zero"]
                    }));
                }

                // Per-part closed-loop control chain covering all block families.
                controls.extend([
                    json!({
                        "type": "three_phase_measurement",
                        "name": format!("vm{p}"),
                        "quantity": {"type": "bus_voltage", "bus": format!("b{p}")}
                    }),
                    json!({
                        "type": "measurement",
                        "name": format!("ia{p}"),
                        "quantity": {"type": "branch_current", "component": format!("LD{p}"), "phase": "a"}
                    }),
                    json!({
                        "type": "positive_sequence",
                        "name": format!("pos{p}"),
                        "inputs": [format!("vm{p}.a"), format!("vm{p}.b"), format!("vm{p}.c")],
                        "nominal_frequency_hz": 50.0
                    }),
                    json!({
                        "type": "pll",
                        "name": format!("pll{p}"),
                        "inputs": [format!("vm{p}.a"), format!("vm{p}.b"), format!("vm{p}.c")],
                        "nominal_frequency_hz": 50.0,
                        "rated_amplitude": 326.6,
                        "proportional_gain": 120.0,
                        "integral_gain_per_s": 4000.0
                    }),
                    json!({
                        "type": "sum",
                        "name": format!("err{p}"),
                        "inputs": ["vref_base", format!("pos{p}.magnitude")],
                        "signs": [1.0, -1.0]
                    }),
                    json!({
                        "type": "pi",
                        "name": format!("pi{p}"),
                        "input": format!("err{p}"),
                        "proportional_gain": 0.05,
                        "integral_gain_per_s": 20.0,
                        "output_min": -50.0,
                        "output_max": 50.0
                    }),
                    // Local feedback loop through Integrator (`iterate == true`).
                    json!({
                        "type": "sum",
                        "name": format!("loop_in{p}"),
                        "inputs": [format!("ia{p}"), format!("loop_x{p}")],
                        "signs": [1.0, -1.0]
                    }),
                    json!({
                        "type": "integrator",
                        "name": format!("loop_x{p}"),
                        "input": format!("loop_in{p}"),
                        "gain_per_s": 50.0
                    }),
                    json!({
                        "type": "delay",
                        "name": format!("dly{p}"),
                        "input": format!("pi{p}"),
                        "delay_s": 3.0 * h
                    }),
                    json!({
                        "type": "initial_value",
                        "name": format!("iv{p}"),
                        "input": format!("vm{p}.a")
                    }),
                    json!({
                        "type": "timer",
                        "name": format!("tmr{p}"),
                        "input": "step_grid",
                        "delay_s": 2.0 * h,
                        "mode": "on_delay",
                        "count_from": "grid"
                    }),
                    json!({
                        "type": "piecewise_linear",
                        "name": format!("lut{p}"),
                        "input": format!("dly{p}"),
                        "x": [-50.0, 0.0, 50.0],
                        "y": [10.0, 40.0, 80.0]
                    }),
                    json!({
                        "type": "table_2d",
                        "name": format!("tbl{p}"),
                        "input_x": "ramp_shared",
                        "input_y": format!("loop_x{p}"),
                        "x": [0.0, 1.0],
                        "y": [-100.0, 100.0],
                        "z": [[1.0, 2.0], [3.0, 4.0]]
                    }),
                    json!({
                        "type": "gain",
                        "name": format!("f_pll{p}"),
                        "input": format!("pll{p}.frequency_hz"),
                        "gain": 1.0
                    }),
                    json!({
                        "type": "expression",
                        "name": format!("r_cmd{p}"),
                        "inputs": [format!("lut{p}"), format!("tbl{p}"), format!("tmr{p}"), format!("iv{p}"), format!("f_pll{p}"), "step_grid", "step_grid_tol"],
                        "expression": format!("lut{p} + tbl{p} + 5.0 * tmr{p} + 10.0 * step_grid + 7.0 * step_grid_tol + 0.001 * abs(iv{p}) + 0.1 * f_pll{p}")
                    }),
                ]);

                outputs.push(json!({"type": "node_voltage", "node": format!("b{p}.a")}));
                outputs.push(json!({"type": "signal", "signal": format!("r_cmd{p}")}));
                outputs.push(json!({"type": "signal", "signal": format!("loop_x{p}")}));
                outputs.push(json!({"type": "signal", "signal": format!("pll{p}.theta")}));
            }
            outputs.push(json!({"type": "signal", "signal": "step_grid"}));
            outputs.push(json!({"type": "signal", "signal": "step_grid_tol"}));

            json!({
                "format": "openkeito-model",
                "version": openkeito_model::VERSION,
                "simulation": {
                    "time_step_s": h,
                    "end_time_s": 60.0 * h,
                    "method": method,
                    "switching": switching,
                    "partitioning": "every_line"
                },
                "components": components,
                "controls": controls,
                "outputs": outputs
            })
        };

        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                // (a) Grid-point switching + closed-loop controls: matches BOTH
                // whole `Controls` AND `with_whole_switching(true)` bit-for-bit.
                let model_sync = build(method, switching, false);
                let (ref_rows, ref_events, ref_stats) = run_control_reference(&model_sync, false);
                let (whole_rows, whole_events, whole_stats) =
                    run_control_reference(&model_sync, true);
                assert!(ref_stats.switching_by_parts && !ref_stats.controls_by_parts);
                assert!(!whole_stats.switching_by_parts && !whole_stats.controls_by_parts);
                assert!(
                    ref_stats.control_loop_iterations > 0,
                    "{method}/{switching}: expected non-zero control loop iterations"
                );
                // Confirm the exact grid-point `step_grid` closed SW_GRID0 at 20 * h,
                // and `step_grid_tol` (20*h + 0.5e-9*h) evaluated to 1.0 at grid point 20.
                let sw_time = ref_events
                    .iter()
                    .find(|(_, c, _)| c == "SW_GRID0")
                    .map(|(t, _, _)| f64::from_bits(*t))
                    .expect("SW_GRID0 event");
                assert!(
                    (sw_time - 20.0 * h).abs() < 1e-12,
                    "{method}/{switching}: expected SW_GRID0 at 20*h, got {sw_time}"
                );
                let step_tol_col = ref_rows[20].1.len() - 1;
                assert_eq!(
                    f64::from_bits(ref_rows[20].1[step_tol_col]),
                    1.0,
                    "{method}/{switching}: step_grid_tol must be 1.0 at grid point 20 (step_on_grid)"
                );
                let ref_counts = solver_counts(&ref_stats);
                for threads in [1, 2, 4, 8] {
                    for order in [0, 1, 7] {
                        let way = Way {
                            order,
                            ..Way::exact(threads)
                        };
                        let (rows, events, stats, _) = run_parts_bits(&model_sync, way);
                        assert!(stats.switching_by_parts && stats.controls_by_parts);
                        assert_eq!(
                            (
                                &rows,
                                &events,
                                solver_counts(&stats),
                                stats.control_loop_iterations,
                            ),
                            (
                                &ref_rows,
                                &ref_events,
                                ref_counts,
                                ref_stats.control_loop_iterations,
                            ),
                            "{method}/{switching} sync {threads}T order {order} vs whole Controls mismatch"
                        );
                        assert_eq!(
                            (&rows, &events, stats.control_loop_iterations),
                            (
                                &whole_rows,
                                &whole_events,
                                whole_stats.control_loop_iterations
                            ),
                            "{method}/{switching} sync {threads}T order {order} vs whole switching mismatch"
                        );
                    }
                }

                // (b) Sub-step PWM switching + closed-loop controls: matches
                // whole `Controls` bit-for-bit across 1/2/4/8T and part orders.
                let model_sub = build(method, switching, true);
                let (sub_ref_rows, sub_ref_events, sub_ref_stats) =
                    run_control_reference(&model_sub, false);
                let sub_ref_counts = solver_counts(&sub_ref_stats);
                for threads in [1, 2, 4, 8] {
                    let (rows, events, stats, _) = run_parts_bits(&model_sub, Way::exact(threads));
                    assert!(stats.switching_by_parts && stats.controls_by_parts);
                    assert_eq!(
                        (
                            rows,
                            events,
                            solver_counts(&stats),
                            stats.control_loop_iterations,
                        ),
                        (
                            sub_ref_rows.clone(),
                            sub_ref_events.clone(),
                            sub_ref_counts,
                            sub_ref_stats.control_loop_iterations,
                        ),
                        "{method}/{switching} substep {threads}T mismatch"
                    );
                }
            }
        }

        // (c) Verify `reclaim_from_parts` mid-run preserves exact stateful block
        // state (`Pi`, `Pll`, `Integrator`, `Delay`, `PositiveSequence`, `InitialValue`)
        // when transitioning back from `PartControls` to whole `Controls`.
        let model = build("2s-dirk", "interpolated", false);
        let (ref_rows, _, ref_stats) = run_control_reference(&model, false);
        let (mut sim, stages, mut matrix, mut w, mut steady, mut stats) =
            setup_step_by_step(&model);
        let mut rows = Vec::new();
        let mut emit_row = |t: f64, sim: &mut Simulator, w: &mut Work, stats: &mut RunStats| {
            let mut sink = |ts: f64, row: &[f64]| {
                rows.push((
                    ts.to_bits(),
                    row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                ));
                Ok(())
            };
            sim.emit(t, w, &mut sink, stats).expect("emit");
            Simulator::flush_output(w, &mut sink, stats).expect("flush");
        };
        emit_row(0.0, &mut sim, &mut w, &mut stats);
        let mid = sim.steps / 2;
        for step in 0..sim.steps {
            if step == mid {
                assert!(sim.each().part_controls_active);
                let mut part_ctrls: Vec<Option<Box<PartControls>>> = sim
                    .each_mut()
                    .parts
                    .iter_mut()
                    .map(|s| s.controls.take())
                    .collect();
                sim.controls.reclaim_from_parts(&mut part_ctrls);
                sim.each_mut().part_controls_active = false;
            }
            sim.step_each(
                step,
                false,
                &stages,
                &mut matrix,
                &mut w,
                &mut steady,
                &mut super::super::NoController,
                &mut stats,
            )
            .expect("step");
            emit_row((step + 1) as f64 * sim.h, &mut sim, &mut w, &mut stats);
        }
        assert_eq!(rows, ref_rows, "reclaim_from_parts mid-run drifted");
        assert_eq!(
            stats.control_loop_iterations,
            ref_stats.control_loop_iterations
        );

        // (d) Quiet `plain_step` <-> active `step_parts` <-> quiet `plain_step`
        // transition with stateful per-part PI + Integrator (no controlled_resistor
        // restamping, only a single timed switch event in part 0 at 20*h in `grid`
        // mode): verifies stateful `PartControls` stays bit-exact across both paths.
        let quiet_active_model = json!({
            "format": "openkeito-model",
            "version": openkeito_model::VERSION,
            "simulation": {
                "time_step_s": h,
                "end_time_s": 50.0 * h,
                "method": "2s-dirk",
                "switching": "grid",
                "partitioning": "every_line"
            },
            "components": [
                {"type": "voltage_source", "name": "V0", "nodes": ["n0", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
                {"type": "resistor", "name": "R0", "nodes": ["n0", "b0"], "resistance_ohm": 2.0},
                {"type": "switch", "name": "SW0", "nodes": ["b0", "s0"], "initially_closed": false, "close_time_s": 20.0 * h},
                {"type": "resistor", "name": "RS0", "nodes": ["s0", "gnd"], "resistance_ohm": 15.0},
                {"type": "bergeron_line", "name": "L0", "nodes": [["b0"], ["b1"]], "length_km": 30.0,
                 "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.02]], "inductance_h_per_km": [[1.0e-3]], "capacitance_f_per_km": [[1.0e-8]]}},
                {"type": "resistor", "name": "R1", "nodes": ["b1", "gnd"], "resistance_ohm": 25.0}
            ],
            "controls": [
                {"type": "measurement", "name": "vb0", "quantity": {"type": "node_voltage", "node": "b0"}},
                {"type": "measurement", "name": "vb1", "quantity": {"type": "node_voltage", "node": "b1"}},
                {"type": "step", "name": "st", "time_s": 20.0 * h + 0.5e-9 * h, "before": 0.0, "after": 10.0},
                {"type": "sum", "name": "e0", "inputs": ["vb0", "st"], "signs": [1.0, -1.0]},
                {"type": "pi", "name": "pi0", "input": "e0", "proportional_gain": 0.5, "integral_gain_per_s": 100.0},
                {"type": "integrator", "name": "int1", "input": "vb1", "gain_per_s": 50.0}
            ],
            "outputs": [
                {"type": "node_voltage", "node": "b0"},
                {"type": "node_voltage", "node": "b1"},
                {"type": "signal", "signal": "pi0"},
                {"type": "signal", "signal": "int1"},
                {"type": "signal", "signal": "st"}
            ]
        });
        let (qa_ref_rows, qa_ref_events, qa_ref_stats) =
            run_control_reference(&quiet_active_model, false);
        let (qa_rows, qa_events, qa_stats, _) = run_parts_bits(&quiet_active_model, Way::exact(2));
        assert!(qa_stats.switching_by_parts && qa_stats.controls_by_parts);
        assert!(qa_stats.steps_solved_by_parts > 30);
        assert!(qa_stats.steps_with_actions >= 1);
        assert_eq!(
            (qa_rows, qa_events, solver_counts(&qa_stats)),
            (qa_ref_rows, qa_ref_events, solver_counts(&qa_ref_stats)),
            "quiet plain_step <-> active step_parts stateful PartControls drifted"
        );
    }

    #[test]
    fn part_controls_falls_back_on_cross_part_measurement_dependency() {
        // Test (3): cross-part measurement dependencies (a) Part 0 switch reads
        // Part 1's voltage, (b) a signal block sums Part 0 and Part 1 voltages,
        // and (c) a measurement reads the linking Bergeron line current must all
        // be detected as non-independent, fall back safely (`controls_by_parts ==
        // false`), and match whole `Controls` bit-for-bit across threads.
        let base_model = |controls: Value, outputs: Value, sw0_gate: bool| {
            let mut components = vec![
                json!({
                    "type": "voltage_source",
                    "name": "V0",
                    "nodes": ["n0", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}
                }),
                json!({
                    "type": "resistor",
                    "name": "R0",
                    "nodes": ["n0", "b0"],
                    "resistance_ohm": 2.0
                }),
                json!({
                    "type": "bergeron_line",
                    "name": "L0",
                    "nodes": [["b0"], ["b1"]],
                    "length_km": 30.0,
                    "per_km": {
                        "type": "matrix",
                        "resistance_ohm_per_km": [[0.02]],
                        "inductance_h_per_km": [[1.0e-3]],
                        "capacitance_f_per_km": [[1.0e-8]]
                    }
                }),
                json!({
                    "type": "resistor",
                    "name": "R1",
                    "nodes": ["b1", "gnd"],
                    "resistance_ohm": 25.0
                }),
            ];
            if sw0_gate {
                components.push(json!({
                    "type": "controlled_switch",
                    "name": "SW0",
                    "nodes": ["b0", "s0"],
                    "gate": "g0"
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": "RS0",
                    "nodes": ["s0", "gnd"],
                    "resistance_ohm": 10.0
                }));
            }
            json!({
                "format": "openkeito-model",
                "version": openkeito_model::VERSION,
                "simulation": {
                    "time_step_s": 20e-6,
                    "end_time_s": 2e-3,
                    "method": "2s-dirk",
                    "switching": "interpolated",
                    "partitioning": "every_line"
                },
                "components": components,
                "controls": controls,
                "outputs": outputs
            })
        };

        let cases = [
            (
                "part0_switch_reads_part1_voltage",
                base_model(
                    json!([
                        {"type": "measurement", "name": "vb1", "quantity": {"type": "node_voltage", "node": "b1"}},
                        {"type": "constant", "name": "th", "value": 10.0},
                        {"type": "comparator", "name": "g0", "inputs": ["vb1", "th"]}
                    ]),
                    json!([
                        {"type": "node_voltage", "node": "b0"},
                        {"type": "node_voltage", "node": "b1"},
                        {"type": "signal", "signal": "g0"}
                    ]),
                    true,
                ),
            ),
            (
                "sum_combines_part0_and_part1_voltages",
                base_model(
                    json!([
                        {"type": "measurement", "name": "vb0", "quantity": {"type": "node_voltage", "node": "b0"}},
                        {"type": "measurement", "name": "vb1", "quantity": {"type": "node_voltage", "node": "b1"}},
                        {"type": "sum", "name": "vdiff", "inputs": ["vb0", "vb1"], "signs": [1.0, -1.0]}
                    ]),
                    json!([
                        {"type": "node_voltage", "node": "b0"},
                        {"type": "signal", "signal": "vdiff"}
                    ]),
                    false,
                ),
            ),
            (
                "measurement_reads_link_current",
                base_model(
                    json!([
                        {"type": "measurement", "name": "il0", "quantity": {"type": "branch_current", "component": "L0", "terminal": 0, "phase": "1"}},
                        {"type": "gain", "name": "g_il0", "input": "il0", "gain": 2.0}
                    ]),
                    json!([
                        {"type": "node_voltage", "node": "b0"},
                        {"type": "signal", "signal": "g_il0"}
                    ]),
                    false,
                ),
            ),
        ];

        for (label, model) in cases {
            let (ref_rows, ref_events, ref_stats) = run_control_reference(&model, false);
            assert!(ref_stats.switching_by_parts, "{label}");
            assert!(!ref_stats.controls_by_parts, "{label}");
            let ref_counts = solver_counts(&ref_stats);

            for threads in [1, 2, 4] {
                let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                assert!(stats.switching_by_parts, "{label}");
                assert!(
                    !stats.controls_by_parts && !sim.each().part_controls_active,
                    "{label}: cross-part dependency must fall back to whole Controls"
                );
                assert_eq!(
                    (rows, events, solver_counts(&stats)),
                    (ref_rows.clone(), ref_events.clone(), ref_counts),
                    "{label} {threads}T mismatch"
                );
            }
        }
    }

    #[test]
    fn part_controls_falls_back_with_external_controller_hook() {
        // Test (4): a divided inverter circuit that enables `PartControls`
        // without an external controller hook must safely fall back to whole
        // `Controls` (`controls_by_parts == false`) when run through
        // `run_with_controller`, matching `without_part_controls` bit-for-bit
        // across thread counts.
        let mut model = inverters(&[0, 1]);
        model["simulation"]["switching"] = json!("interpolated");
        model["simulation"]["end_time_s"] = json!(0.002);
        model["outputs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "signal", "signal": "m_a"}));

        // First verify the model activates `PartControls` without a controller hook.
        let (_, _, no_hook_stats, _) = run_parts_bits(&model, Way::exact(2));
        assert!(no_hook_stats.switching_by_parts);
        assert!(no_hook_stats.controls_by_parts);

        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let run_hooked = |threads: usize, disable_part_controls: bool| {
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            if disable_part_controls {
                sim = sim.without_part_controls();
            }
            sim.use_threads(threads);
            let m_a_idx = sim
                .signal_names()
                .iter()
                .position(|n| n == "m_a")
                .expect("m_a signal");
            let mut rows = Vec::new();
            let stats = sim
                .run_with_controller(
                    |t, row| {
                        rows.push((
                            t.to_bits(),
                            row.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        ));
                        Ok(())
                    },
                    2,
                    |t, _cols, _signals, updates| {
                        updates.push((
                            m_a_idx,
                            0.5 * (2.0 * std::f64::consts::PI * 100.0 * t).sin(),
                        ));
                        Ok(())
                    },
                )
                .expect("hooked run completes");
            let events: BitEvents = stats
                .events
                .iter()
                .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
                .collect();
            (rows, events, stats)
        };

        let (ref_rows, ref_events, ref_stats) = run_hooked(1, true);
        assert!(ref_stats.switching_by_parts);
        assert!(!ref_stats.controls_by_parts);
        let ref_counts = solver_counts(&ref_stats);

        for threads in [1, 2, 4] {
            let (rows, events, stats) = run_hooked(threads, false);
            assert!(stats.switching_by_parts);
            assert!(
                !stats.controls_by_parts,
                "threads={threads}: external ControllerHook must disable PartControls"
            );
            assert_eq!(
                (rows, events, solver_counts(&stats)),
                (ref_rows.clone(), ref_events.clone(), ref_counts),
                "hooked run {threads}T mismatch"
            );
        }
    }

    #[test]
    fn windowed_chunk_open_and_closed_loop_matches_single_thread_bit_exact() {
        // Test (1): windowed Stage B chunk execution (L > 1 on 2/4/8T) must
        // match single-thread execution (L = 1) bit-for-bit across all outputs,
        // events, and solver counts (`solves`, `factorizations`,
        // `steps_with_actions`, `steps_solved_by_parts`, etc.) for:
        // (a) open-loop PWM inverters with signal probes and output_interval_steps > 1,
        // (b) closed-loop stateful `PartControls` (`Pll`, `Pi`, `Step`, `Measurement`),
        // across both `2s-dirk` and `trapezoidal` and both `grid` and `interpolated`.
        let full_counts = |s: &RunStats| {
            (
                solver_counts(s),
                s.steps_with_actions,
                s.instant_limit_steps,
                s.control_loop_iterations,
                s.events.len(),
            )
        };

        // (a) Open-loop 4-part PWM inverters with 50 km Bergeron lines (tau ~ 169 us),
        // signal probes, and both interval = 1 and interval = 7.
        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                for interval in [1u64, 7u64] {
                    let mut model = inverters(&[0, 1, 2, 3]);
                    model["simulation"]["method"] = json!(method);
                    model["simulation"]["switching"] = json!(switching);
                    model["simulation"]["time_step_s"] = json!(1e-5);
                    model["simulation"]["end_time_s"] = json!(0.004);
                    model["simulation"]["output_interval_steps"] = json!(interval);
                    model["outputs"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"type": "signal", "signal": "gp0a"}));
                    model["outputs"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"type": "signal", "signal": "m_a"}));

                    let (ref_rows, ref_events, ref_stats, ref_sim) =
                        run_parts_bits(&model, Way::exact(1));
                    assert!(ref_stats.switching_by_parts && ref_stats.controls_by_parts);
                    assert_eq!(ref_sim.each().chunk_steps_run, 0);
                    assert!(
                        ref_sim.each().chunk_max >= 2,
                        "{method}/{switching}: expected chunk_max >= 2, got {}",
                        ref_sim.each().chunk_max
                    );
                    let ref_fc = full_counts(&ref_stats);

                    for threads in [2usize, 4, 8] {
                        let (rows, events, stats, sim) =
                            run_parts_bits(&model, Way::exact(threads));
                        assert!(stats.switching_by_parts && stats.controls_by_parts);
                        assert!(
                            sim.each().chunk_steps_run > 100,
                            "{method}/{switching}/int={interval}/{threads}T: expected chunked execution, got {}",
                            sim.each().chunk_steps_run
                        );
                        assert_eq!(
                            (rows, events, full_counts(&stats)),
                            (ref_rows.clone(), ref_events.clone(), ref_fc),
                            "open-loop chunk mismatch: {method}/{switching}/int={interval}/{threads}T"
                        );
                    }
                }
            }
        }

        // (b) Closed-loop stateful `PartControls` (4-part 40 km Bergeron ring
        // with per-part `Pll`, `Pi`, `Step` on exact grid boundary + sub-tol,
        // `Measurement`, PWM carrier/switches + diodes so links lock early)
        // with `output_interval_steps = 3` and signal probes.
        let h = 1e-5_f64;
        let build_closed_loop = |method: &str, switching: &str| {
            let mut components = vec![json!({
                "type": "three_phase_source",
                "name": "G0",
                "bus": "b0",
                "line_voltage_rms_v": 400.0,
                "frequency_hz": 50.0,
                "impedance": {
                    "type": "sequence",
                    "r1_ohm": 0.1,
                    "l1_h": 1e-3,
                    "r0_ohm": 0.2,
                    "l0_h": 2e-3
                }
            })];
            let mut controls = vec![
                json!({"type": "constant", "name": "vref_base", "value": 300.0}),
                json!({"type": "step", "name": "step_grid", "time_s": 80.0 * h, "before": 0.0, "after": 0.2}),
                json!({"type": "step", "name": "step_grid_tol", "time_s": 80.0 * h + 0.5e-9 * h, "before": 0.0, "after": 0.1}),
            ];
            let mut outputs = Vec::new();
            let n_parts = 4usize;
            for p in 0..n_parts {
                let next = (p + 1) % n_parts;
                components.push(json!({
                    "type": "bergeron_line",
                    "name": format!("L{p}"),
                    "buses": [format!("b{p}"), format!("b{next}")],
                    "length_km": 40.0,
                    "per_km": {
                        "type": "sequence",
                        "r1_ohm_per_km": 0.03,
                        "l1_h_per_km": 0.9e-3,
                        "c1_f_per_km": 12.7e-9,
                        "r0_ohm_per_km": 0.2,
                        "l0_h_per_km": 3e-3,
                        "c0_f_per_km": 7e-9
                    }
                }));
                components.push(json!({
                    "type": "coupled_rl",
                    "name": format!("LD{p}"),
                    "buses": [format!("b{p}"), "gnd"],
                    "impedance": {
                        "type": "sequence",
                        "r1_ohm": 15.0 + p as f64 * 2.0,
                        "l1_h": 4e-3,
                        "r0_ohm": 15.0,
                        "l0_h": 4e-3
                    }
                }));
                // Active PWM switch + antiparallel diode in every part so every
                // link locks past LOCK_ACTIONS quickly and chunks run.
                components.push(json!({
                    "type": "controlled_switch",
                    "name": format!("SW{p}"),
                    "nodes": [format!("b{p}.a"), format!("sw{p}")],
                    "gate": format!("gate{p}")
                }));
                components.push(json!({
                    "type": "diode",
                    "name": format!("D{p}"),
                    "nodes": [format!("sw{p}"), format!("b{p}.a")]
                }));
                components.push(json!({
                    "type": "resistor",
                    "name": format!("RS{p}"),
                    "nodes": [format!("sw{p}"), "gnd"],
                    "resistance_ohm": 25.0
                }));
                controls.extend([
                    json!({
                        "type": "three_phase_measurement",
                        "name": format!("vm{p}"),
                        "quantity": {"type": "bus_voltage", "bus": format!("b{p}")}
                    }),
                    json!({
                        "type": "measurement",
                        "name": format!("ia{p}"),
                        "quantity": {"type": "branch_current", "component": format!("LD{p}"), "phase": "a"}
                    }),
                    json!({
                        "type": "pll",
                        "name": format!("pll{p}"),
                        "inputs": [format!("vm{p}.a"), format!("vm{p}.b"), format!("vm{p}.c")],
                        "nominal_frequency_hz": 50.0,
                        "rated_amplitude": 326.6,
                        "proportional_gain": 120.0,
                        "integral_gain_per_s": 4000.0
                    }),
                    json!({
                        "type": "sum",
                        "name": format!("err{p}"),
                        "inputs": ["vref_base", format!("ia{p}")],
                        "signs": [1.0, -1.0]
                    }),
                    json!({
                        "type": "pi",
                        "name": format!("pi{p}"),
                        "input": format!("err{p}"),
                        "proportional_gain": 0.001,
                        "integral_gain_per_s": 0.5,
                        "output_min": -0.5,
                        "output_max": 0.5
                    }),
                    json!({
                        "type": "triangle_wave",
                        "name": format!("carr{p}"),
                        "frequency_hz": 9000.0 + p as f64 * 300.0,
                        "minimum": -1.0,
                        "maximum": 1.0
                    }),
                    json!({
                        "type": "sum",
                        "name": format!("mod{p}"),
                        "inputs": [format!("pi{p}"), "step_grid", "step_grid_tol"],
                        "signs": [1.0, 1.0, 1.0]
                    }),
                    json!({
                        "type": "comparator",
                        "name": format!("gate{p}"),
                        "inputs": [format!("mod{p}"), format!("carr{p}")]
                    }),
                ]);
                outputs.push(json!({"type": "node_voltage", "node": format!("b{p}.a")}));
                outputs.push(json!({"type": "signal", "signal": format!("pi{p}")}));
                outputs.push(json!({"type": "signal", "signal": format!("pll{p}.theta")}));
            }
            outputs.push(json!({"type": "signal", "signal": "step_grid_tol"}));
            json!({
                "format": "openkeito-model",
                "version": openkeito_model::VERSION,
                "simulation": {
                    "time_step_s": h,
                    "end_time_s": 250.0 * h,
                    "output_interval_steps": 3,
                    "method": method,
                    "switching": switching,
                    "partitioning": "every_line"
                },
                "components": components,
                "controls": controls,
                "outputs": outputs
            })
        };

        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                let model = build_closed_loop(method, switching);
                let (ref_rows, ref_events, ref_stats, ref_sim) =
                    run_parts_bits(&model, Way::exact(1));
                assert!(ref_stats.switching_by_parts && ref_stats.controls_by_parts);
                assert_eq!(ref_sim.each().chunk_steps_run, 0);
                let ref_fc = full_counts(&ref_stats);

                for threads in [2usize, 4, 8] {
                    let (rows, events, stats, sim) = run_parts_bits(&model, Way::exact(threads));
                    assert!(stats.switching_by_parts && stats.controls_by_parts);
                    assert!(
                        sim.each().chunk_steps_run > 50,
                        "closed-loop {method}/{switching}/{threads}T: expected chunked execution, got {}",
                        sim.each().chunk_steps_run
                    );
                    assert_eq!(
                        (rows, events, full_counts(&stats)),
                        (ref_rows.clone(), ref_events.clone(), ref_fc),
                        "closed-loop chunk mismatch: {method}/{switching}/{threads}T"
                    );
                }
            }
        }
    }

    #[test]
    fn windowed_chunk_errors_are_deterministic_across_threads() {
        // Test (2): when errors occur inside a windowed multi-step chunk (both
        // control errors with simultaneous multi-part failures and solver
        // errors with different fail steps/parts), threads = 1/2/4/8 must
        // return the exact same error at the exact same simulation time.
        let run_err = |model: &Value, threads: usize| -> (SimError, u64) {
            let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            let mut stats = RunStats::default();
            let err = sim
                .run_loop_with_controller(
                    &mut |_, _| Ok(()),
                    1,
                    &mut super::super::NoController,
                    &mut stats,
                )
                .expect_err("expected simulation error");
            let chunk_steps = sim.each().chunk_steps_run;
            (err, chunk_steps)
        };

        // (a) Control error (SignalNotFinite from quotient divide-by-zero with
        // guard = 0) firing inside a chunk: part 2's control block appears
        // earlier in `controls` than part 1's at the same step (step 120),
        // while part 0 fails later (step 122). Every thread count must report
        // part 2's signal at step 120.
        let h = 1e-5_f64;
        let mut ctrl_err_model = inverters(&[0, 1, 2, 3]);
        ctrl_err_model["version"] = json!(openkeito_model::VERSION);
        ctrl_err_model["simulation"]["time_step_s"] = json!(h);
        ctrl_err_model["simulation"]["end_time_s"] = json!(300.0 * h);
        ctrl_err_model["simulation"]["switching"] = json!("interpolated");
        {
            let ctrls = ctrl_err_model["controls"].as_array_mut().unwrap();
            ctrls.push(json!({"type": "constant", "name": "one_num", "value": 1.0}));
            ctrls.push(json!({"type": "step", "name": "den_early", "time_s": 120.0 * h, "before": 1.0, "after": 0.0}));
            ctrls.push(json!({"type": "step", "name": "den_late", "time_s": 122.0 * h, "before": 1.0, "after": 0.0}));
            // Part 2's expression is declared BEFORE Part 1's at the same step 120,
            // so Part 2's error must win over Part 1's (control order, not part order)
            // and over Part 0's (step 120 < step 122).
            ctrls.push(json!({
                "type": "measurement",
                "name": "m2",
                "quantity": {"type": "node_voltage", "node": "b2.a"}
            }));
            ctrls.push(json!({
                "type": "expression",
                "name": "bad_p2",
                "inputs": ["one_num", "m2", "den_early"],
                "expression": "(one_num + 0.0 * m2) / den_early"
            }));
            ctrls.push(json!({
                "type": "measurement",
                "name": "m1",
                "quantity": {"type": "node_voltage", "node": "b1.a"}
            }));
            ctrls.push(json!({
                "type": "expression",
                "name": "bad_p1",
                "inputs": ["one_num", "m1", "den_early"],
                "expression": "(one_num + 0.0 * m1) / den_early"
            }));
            ctrls.push(json!({
                "type": "measurement",
                "name": "m0",
                "quantity": {"type": "node_voltage", "node": "b0.a"}
            }));
            ctrls.push(json!({
                "type": "expression",
                "name": "bad_p0",
                "inputs": ["one_num", "m0", "den_late"],
                "expression": "(one_num + 0.0 * m0) / den_late"
            }));
        }

        let (ref_ctrl_err, ref_chunks) = run_err(&ctrl_err_model, 1);
        assert_eq!(ref_chunks, 0);
        let ref_ctrl_str = format!("{ref_ctrl_err:?}");
        assert!(
            matches!(ref_ctrl_err, SimError::SignalNotFinite { ref signal, .. } if signal == "bad_p2"),
            "expected bad_p2 SignalNotFinite, got {ref_ctrl_str}"
        );
        for threads in [2usize, 4, 8] {
            let (err, chunks) = run_err(&ctrl_err_model, threads);
            assert!(
                chunks > 0,
                "control error {threads}T: expected chunked execution before failure"
            );
            assert_eq!(
                format!("{err:?}"),
                ref_ctrl_str,
                "control error mismatch on {threads}T"
            );
        }

        // (b) Solver error (Singular) firing mid-chunk: add an ideal switch in
        // part 2 that closes at step 120 to short a voltage source (Singular),
        // an ideal switch in part 3 that closes at the same step 120, and one
        // in part 1 that closes later at step 122. Every thread count must
        // report part 2's error at step 120.
        let mut solver_err_model = inverters(&[0, 1, 2, 3]);
        solver_err_model["simulation"]["time_step_s"] = json!(h);
        solver_err_model["simulation"]["end_time_s"] = json!(300.0 * h);
        solver_err_model["simulation"]["switching"] = json!("interpolated");
        {
            let comps = solver_err_model["components"].as_array_mut().unwrap();
            for (p, close_step) in [(1usize, 122u64), (2usize, 120u64), (3usize, 120u64)] {
                comps.push(json!({
                    "type": "switch",
                    "name": format!("SHORT{p}"),
                    "nodes": [format!("dcp{p}"), "gnd"],
                    "initially_closed": false,
                    "close_time_s": close_step as f64 * h
                }));
            }
        }
        let (ref_solver_err, ref_chunks) = run_err(&solver_err_model, 1);
        assert_eq!(ref_chunks, 0);
        let ref_solver_str = format!("{ref_solver_err:?}");
        assert!(
            matches!(ref_solver_err, SimError::Singular { .. }),
            "expected Singular solver error, got {ref_solver_str}"
        );
        for threads in [2usize, 4, 8] {
            let (err, chunks) = run_err(&solver_err_model, threads);
            assert!(
                chunks > 0,
                "solver error {threads}T: expected chunked execution before failure"
            );
            assert_eq!(
                format!("{err:?}"),
                ref_solver_str,
                "solver error mismatch on {threads}T"
            );
        }
    }

    #[test]
    fn windowed_chunk_auto_threads_selects_parallel_and_matches_single_thread() {
        // Test (3): `threads: "auto"` (`ThreadChoice`) measures multi-thread
        // candidates in Stage B chunks on both `pwm8_grid` and `pwm8_interp`,
        // matches 1T bit-for-bit across outputs/events/counts, and chooses
        // multiple threads.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../benchmarks/models/pwm_inverters_8_divided.json");
        let text = std::fs::read_to_string(&path).expect("read pwm_inverters_8_divided.json");
        let base: Value = serde_json::from_str(&text).expect("parse benchmark model");
        let avail = crate::available_threads();
        let target_pool = avail.min(8);

        for switching in ["grid", "interpolated"] {
            let mut model = base.clone();
            model["simulation"]["switching"] = json!(switching);
            model["simulation"]["end_time_s"] = json!(0.03);

            let (ref_rows, ref_events, ref_stats, ref_sim) = run_parts_bits(&model, Way::exact(1));
            assert!(ref_stats.switching_by_parts && ref_stats.controls_by_parts);
            assert_eq!(ref_sim.each().chunk_steps_run, 0);
            let ref_counts = (
                solver_counts(&ref_stats),
                ref_stats.steps_with_actions,
                ref_stats.control_loop_iterations,
            );

            let way_auto = Way {
                threads: target_pool,
                exact: false,
                schedule: None,
                balance: None,
                order: 0,
            };
            let (rows, events, stats, sim) = run_parts_bits(&model, way_auto);
            assert!(stats.switching_by_parts && stats.controls_by_parts);
            assert_eq!(
                (
                    rows,
                    events,
                    (
                        solver_counts(&stats),
                        stats.steps_with_actions,
                        stats.control_loop_iterations,
                    ),
                ),
                (ref_rows, ref_events, ref_counts),
                "pwm8 {switching} auto threads mismatch vs 1T"
            );
            if target_pool >= 2 {
                let report = stats
                    .thread_choice
                    .as_ref()
                    .expect("auto threads must record a ThreadChoiceReport");
                assert!(
                    report.searches >= 1,
                    "pwm8 {switching}: expected at least one search"
                );
                assert!(report.candidates.contains(&report.threads));
                assert!(
                    sim.each().chunk_steps_run > 0,
                    "pwm8 {switching}: expected chunked execution during auto search/hold, got {}",
                    sim.each().chunk_steps_run
                );
                if report.threads > 1 {
                    assert!(
                        sim.each().chunk_steps_run > 500,
                        "pwm8 {switching}: parallel choice ({}T) must stay chunked during hold, got {}",
                        report.threads,
                        sim.each().chunk_steps_run
                    );
                }
            }
        }

        // Deterministic verification of `ThreadChoice` chunk measurement (free
        // from parallel test-runner CPU contention): with Stage B chunk timings
        // representative of `pwm8_grid` and `pwm8_interp` (L = 15), the search
        // measures multi-thread candidates in chunks, stops 1T early, and picks
        // 8 threads.
        let drive_chunk_search = |per_step_us: &dyn Fn(usize) -> f64, chunk_len: u64| {
            let ladder = ThreadChoice::ladder_of(8, &[16, 10, 10, 10, 10, 10, 10, 10]);
            let mut c = ThreadChoice::new(ladder, 2, Schedule::of_run(6000), false);
            c.advance_hold(c.holding_steps());
            while c.holding_steps() == 0 {
                let cand = c.candidate_threads();
                if cand == 1 {
                    let counted = c.begin().expect("searching");
                    c.end(counted, per_step_us(1) * 1e-6);
                } else {
                    let counted = c.begin_chunk_search();
                    c.end_chunk(
                        counted,
                        chunk_len,
                        per_step_us(cand) * 1e-6 * chunk_len as f64,
                    );
                }
            }
            c
        };
        let grid_choice = drive_chunk_search(
            &|t| match t {
                1 => 11.2,
                2 => 6.3,
                4 => 4.5,
                6 => 4.3,
                _ => 4.0,
            },
            15,
        );
        let grid_report = grid_choice.report().expect("grid chunk search decided");
        assert_eq!(grid_report.threads, 8, "grid chunk search: {grid_report:?}");
        assert!(grid_report.decisions[0].stopped.contains(&1));

        let interp_choice = drive_chunk_search(
            &|t| match t {
                1 => 18.7,
                2 => 10.2,
                4 => 6.8,
                6 => 6.2,
                _ => 5.8,
            },
            15,
        );
        let interp_report = interp_choice.report().expect("interp chunk search decided");
        assert_eq!(
            interp_report.threads, 8,
            "interp chunk search: {interp_report:?}"
        );
        assert!(interp_report.decisions[0].stopped.contains(&1));
    }

    /// A diode that still waits at the end of a step is one whose voltage is known there:
    /// what `settle` found at the command is forgotten, on both paths. The charge takes
    /// 0.012 of a step, of which 0.01 is left after the command.
    #[test]
    fn no_diode_is_kept_waiting_after_the_part() {
        for divided in [false, true] {
            let mut components = serde_json::json!([
                {"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 400.0}},
                {"type": "switch", "name": "S", "nodes": ["p", "a"], "initially_closed": true,
                 "open_at_current_zero": false, "open_time_s": 1.99e-5},
                {"type": "diode", "name": "D", "nodes": ["gnd", "a"]},
                {"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": 6e-9, "initial_voltage_v": 400.0},
                {"type": "inductor", "name": "L", "nodes": ["a", "gnd"], "inductance_h": 1.0, "initial_current_a": 20.0}]);
            if divided {
                let all = components.as_array_mut().unwrap();
                all.push(serde_json::json!({"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"],
                    "waveform": {"type": "dc", "value": 1.0}}));
                all.push(serde_json::json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]],
                    "length_km": 60.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                    "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}));
                all.push(serde_json::json!({"type": "resistor", "name": "RX", "nodes": ["x2", "gnd"], "resistance_ohm": 300.0}));
            }
            let model = serde_json::json!({"format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-5, "method": "2s-dirk",
                               "switching": "interpolated", "partitioning": "every_line"},
                "components": components});
            let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
            let mut sim = Simulator::from_model(&loaded.model).unwrap();
            let mut stats = RunStats::default();
            sim.run_loop(&mut |_, _| Ok(()), &mut stats).unwrap();
            assert_eq!(stats.switching_by_parts, divided);
            assert_eq!(stats.instants_within_steps, 1);
            assert_eq!(stats.events.len(), 1);
            assert!(sim.crossings.waiting.is_empty());
            let parts = sim.each.iter().flat_map(|e| &e.parts);
            assert!(parts.into_iter().all(|s| s.crossings.waiting.is_empty()));
        }
    }

    /// ADR 0016, decision 2: what an instant pinned is free again when time moves
    /// on, on both paths. The diode is pinned at the voltage zero at 210.9 us.
    #[test]
    fn nothing_stays_pinned_after_the_instant() {
        for divided in [false, true] {
            let far = if divided {
                r#", {"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
          {"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
           "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                      "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}},
          {"type": "resistor", "name": "RX", "nodes": ["x2", "gnd"], "resistance_ohm": 300.0}"#
            } else {
                ""
            };
            let text = format!(
                r#"{{"format": "openkeito-model", "version": "0.24",
        "simulation": {{"time_step_s": 1e-5, "end_time_s": 2.6e-4, "method": "2s-dirk",
                       "switching": "interpolated", "partitioning": "every_line"}},
        "components": [
          {{"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform":
            {{"type": "table", "times_s": [0.0, 208e-6, 211e-6, 213e-6, 214e-6],
             "values": [-60.0, -60.0, 2.0, 2.0, -100.0]}}}},
          {{"type": "diode", "name": "D1", "nodes": ["a", "k"]}},
          {{"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0}},
          {{"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 1e-8}}{far}]}}"#
            );
            let loaded = openkeito_model::load_str(&text).unwrap();
            let mut sim = Simulator::from_model(&loaded.model).unwrap();
            let mut stats = RunStats::default();
            sim.run_loop(&mut |_, _| Ok(()), &mut stats).unwrap();
            assert_eq!(stats.switching_by_parts, divided);
            assert!(!sim.instant.is_pinned(0));
            let parts = sim.each.iter().flat_map(|e| &e.parts);
            assert!(parts.into_iter().all(|s| !s.instant.is_pinned(0)));
        }
    }
}
