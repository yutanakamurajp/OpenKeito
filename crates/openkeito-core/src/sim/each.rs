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

use openkeito_model::Method;

use super::parts::{
    eval_terms, peak_magnitudes, Counts, Entry, Layout, Magnitudes, Outputs, Part, PartError,
    PartGroup, PartLu, PartRun, Plain, Version,
};
use super::report::{cancel_reversals, push_event, Events, SwitchEvent};
use super::split::{
    scheduled_times, shortest_part, time_tolerance, At, Crossings, Scheduled, SAFE_PART,
};
use super::stages::StepKind;
use super::{
    part_error_in, ControllerHook, DampWatch, GridPoint, Matrix, RunStats, SimError, Simulator,
    Stages, Steady, Work, DAMPING_FLOOR, MAX_DAMPING_EXTENSIONS,
};
use crate::clock::Stopwatch;
use crate::control::Controls;
use crate::element::{Element, EndView, SignalResponse, Stage, SwitchAction, Tolerance};

/// What a part keeps from step to step when it takes its own switching
/// instants, and what it works in during a step. Elements are numbered
/// among those of the circuit. On cache lines of its own: the parts of a
/// step write theirs side by side.
#[repr(align(128))]
pub(super) struct PartState {
    /// The ends of links in the part: link and end.
    ends: Vec<(usize, usize)>,
    /// Its elements in the order of the model.
    made: Vec<usize>,
    /// Its diodes, in the order of `Simulator::diodes`.
    diodes: Vec<usize>,
    /// Its elements that are told the time and that read control signals.
    timed: Vec<usize>,
    signal_readers: Vec<usize>,
    crossings: Crossings,
    action_times: Vec<f64>,
    next_action: usize,
    /// Largest number of switching instants placed within one step.
    instant_limit: u64,
    /// Something in the part keeps what every stage leaves (a line, or the
    /// end of a link).
    stage_history: bool,
    /// See `Simulator::damp_until`.
    damp_until: f64,
    /// See `Work::instant_time`.
    instant_time: f64,
    instant_states: Vec<i8>,
    /// The stage coefficient of the factors in use.
    alpha: f64,
    /// The entries of the links in its matrix for one stage coefficient
    /// other than that of the regular stages.
    boundary_other: (f64, Vec<Entry>),
    /// Largest voltage and current of its solutions in the present step,
    /// and of its solution at the end of the step.
    peaks: (f64, f64),
    end_peaks: (f64, f64),
    /// The gaps of the part that sparked over and are watched
    /// (`Simulator::damp_watch`), and the gaps whose damping reached its
    /// limit in the present step.
    damp_watch: Vec<DampWatch>,
    capped: Vec<usize>,
    /// The zones the part acted in since its last action
    /// (`Simulator::acted`), numbered within the part (`Each::zone_place`);
    /// the last place is for any zone outside the part.
    acted: Vec<bool>,
    /// The crossings located in the last attempt (`Simulator::located`).
    located: Vec<(usize, f64)>,
    /// The switching actions being handled.
    actions: Vec<(String, SwitchAction)>,
    /// The control signals previewed at `preview_time` (NaN when none).
    preview: Vec<f64>,
    preview_time: f64,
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

impl PartState {
    /// Marks what the part counted so far (`grid_mark`).
    fn mark(&mut self) {
        let ps = &self.stats;
        self.grid_mark = StatsMark {
            events: ps.events.len(),
            resolves: ps.resolves,
            max_resolves_per_step: ps.max_resolves_per_step,
            cycle_fallbacks: ps.cycle_fallbacks,
            instants_within_steps: ps.instants_within_steps,
            capped: self.capped.len(),
        };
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
    /// used).
    choice: ThreadChoice,
    groups: Vec<Vec<usize>>,
    /// The tally of every part, when they are not solved in the order of
    /// the model.
    tallies: Vec<Tally>,
}

/// How many threads of the pool solve the steps of a divided circuit. More
/// threads pay when the parts have much to do in a step (many switching
/// instants, large parts) and cost when they have little, and on cores of
/// different speeds the parts given to the slower ones hold a step up
/// (docs/performance.md); the model does not tell, so the run measures it.
/// The candidates are 1 and the threads of the pool, halved down to 2.
/// After the first `WARMUP` steps (on all threads), each candidate solves
/// `SEGMENT` steps in a row, one thread first and then from the most
/// threads down; the first `SETTLE` of them (threads waking up, data moving
/// to other cores) and the slowest eighth (the system paused the run) do
/// not count. A candidate more than `GIVE_UP` times as slow as the best so
/// far ends the way down, so that a model on which the threads do not pay
/// spends one segment on them. The fastest, more threads only when at least
/// 10 % faster than the best with fewer, then solves the next `HOLD` steps,
/// and so on.
/// (Short blocks of the candidates in turn favoured more threads.) The
/// results do not depend on the choice.
#[derive(Default)]
pub(super) struct ThreadChoice {
    /// Threads that solve the present step (1: no thread of the pool).
    pub threads: usize,
    /// From the most threads to 1.
    candidates: Vec<usize>,
    /// Steps left before the next measurement; while measuring, the
    /// candidate measured, the steps of its segment so far, their times, and
    /// the mean time per step of the candidates measured.
    hold: u32,
    at: usize,
    step: u32,
    times: Vec<f64>,
    means: Vec<Option<f64>>,
}

impl ThreadChoice {
    const WARMUP: u32 = 64;
    const SEGMENT: u32 = 64;
    const SETTLE: u32 = 8;
    const GIVE_UP: f64 = 1.25;
    const HOLD: u32 = 16384;

    /// The choice for a pool of `threads` threads.
    pub fn for_pool(threads: usize) -> ThreadChoice {
        let mut candidates = Vec::new();
        let mut n = threads;
        while n >= 2 {
            candidates.push(n);
            n /= 2;
        }
        candidates.push(1);
        ThreadChoice {
            threads,
            means: vec![None; candidates.len()],
            candidates,
            hold: Self::WARMUP,
            at: 0,
            step: 0,
            times: Vec::new(),
        }
    }

    /// The candidate measured `n`-th: one thread first, then from the most
    /// threads down.
    fn measured_as(&self, n: usize) -> usize {
        let last = self.candidates.len() - 1;
        if n == 0 {
            last
        } else {
            n - 1
        }
    }

    /// Decides how many threads solve the next step: `None` while the
    /// choice holds, else whether the time of the step counts.
    pub fn begin(&mut self) -> Option<bool> {
        if self.hold > 0 {
            self.hold -= 1;
            return None;
        }
        self.threads = self.candidates[self.measured_as(self.at)];
        Some(self.step >= Self::SETTLE)
    }

    /// Takes the time `seconds` of a step that `begin` measures.
    pub fn end(&mut self, counted: bool, seconds: f64) {
        if counted {
            self.times.push(seconds);
        }
        self.step += 1;
        if self.step < Self::SEGMENT {
            return;
        }
        let v = &mut self.times;
        v.sort_by(f64::total_cmp);
        let kept = &v[..v.len() - v.len() / 8];
        let mean = kept.iter().sum::<f64>() / kept.len() as f64;
        v.clear();
        self.step = 0;
        let k = self.measured_as(self.at);
        self.means[k] = Some(mean);
        let best = self
            .means
            .iter()
            .flatten()
            .fold(f64::INFINITY, |a, &b| a.min(b));
        let last = self.candidates.len() - 1;
        if self.at < last && mean <= Self::GIVE_UP * best {
            self.at += 1;
            return;
        }
        // From the fewest threads up.
        let mut chosen = last;
        for k in (0..last).rev() {
            if let (Some(m), Some(c)) = (self.means[k], self.means[chosen]) {
                if m < 0.9 * c {
                    chosen = k;
                }
            }
        }
        self.threads = self.candidates[chosen];
        self.hold = Self::HOLD;
        self.at = 0;
        self.means.iter_mut().for_each(|m| *m = None);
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
    magnitudes: &'a [Magnitudes],
    outputs: &'a Outputs,
    /// The currents of the links at their ports for the regular stages of
    /// the step, for the parts in which nothing happens.
    ahead: &'a [Vec<f64>; 2],
    /// The largest values of the run up to the start of the step.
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
    regular_condition: f64,
    interpolated: bool,
    has_diodes: bool,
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

    /// `Simulator::min_part`.
    fn min_part(&self, t: f64) -> f64 {
        shortest_part(self.regular_condition, self.h, t)
    }

    /// `Simulator::action_tolerance`.
    fn action_tolerance(&self, t: f64) -> f64 {
        if self.interpolated {
            self.min_part(t)
        } else {
            time_tolerance(self.h, t)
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
    /// prepared: the links keep a history per end from now on.
    pub(super) fn prepare_each(&mut self, stats: &mut RunStats) {
        self.each = None;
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
            e.link_ends().expect("a link").split();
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
        for (p, ends) in ends.into_iter().enumerate() {
            let part = &self.layout.parts[p];
            let range = part.elements.clone();
            let inside = |e: &usize| range.contains(e);
            let made: Vec<usize> = (0..self.elements.len())
                .map(|k| self.made(k))
                .filter(inside)
                .collect();
            let action_times = scheduled_times(&self.elements[range.clone()], self.h);
            let crossings = Crossings::of_some(&self.elements, range.clone());
            let two_state = self.two_state.iter().filter(|e| inside(e)).count();
            let stage_history = !ends.is_empty()
                || self.elements[range.clone()]
                    .iter()
                    .any(|e| e.decoupled_ends().is_some());
            let diodes: Vec<usize> = self.diodes.iter().copied().filter(inside).collect();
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
            state.push(PartState {
                instant_limit: 20 + 2 * (two_state + crossings.len()) as u64,
                ends,
                made,
                instant_states: Vec::with_capacity(diodes.len()),
                diodes,
                timed: self.timed.iter().copied().filter(inside).collect(),
                signal_readers: self.signal_readers.iter().copied().filter(inside).collect(),
                crossings,
                action_times,
                next_action: 0,
                stage_history,
                damp_until: f64::NEG_INFINITY,
                instant_time: f64::NAN,
                alpha: f64::NAN,
                boundary_other: (f64::NAN, Vec::new()),
                peaks: (0.0, 0.0),
                damp_watch: Vec::new(),
                capped: Vec::new(),
                acted: vec![false; zone_counts[p] + 1],
                located: Vec::new(),
                actions: Vec::new(),
                preview: vec![0.0; self.controls.values.len()],
                preview_time: f64::NAN,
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
                end_peaks: (0.0, 0.0),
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
        });
    }

    /// Makes part `p` take its steps with backward Euler up to `until`
    /// after a gap sparked over (`damping`), when the parts take their own
    /// switching actions.
    pub(super) fn damp_part(&mut self, p: usize, until: f64) {
        if let Some(each) = self.each.as_mut() {
            let state = &mut each.parts[p];
            state.damp_until = state.damp_until.max(until);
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
        let regular_condition = self.regular_condition.get();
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
            peaks,
            diodes,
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
            choice,
            groups,
            ..
        } = each.as_mut().expect("switching steps part by part");
        let pool = pool.as_ref().filter(|_| choice.threads > 1);
        if let Some(pool) = pool {
            let threads = choice.threads.min(pool.threads());
            if groups.len() != threads {
                let work: Vec<usize> = layout.parts.iter().map(super::parts::work).collect();
                *groups = groups_of(&work, threads);
            }
        }
        let groups = &*groups;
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
            regular_condition,
            interpolated,
            has_diodes: !diodes.is_empty(),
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
            /// A task's lock on a cache line of its own.
            #[repr(align(128))]
            struct Unit<T>(std::sync::Mutex<T>);
            let units: Vec<Unit<(PartCtx, Ends)>> = ctxs
                .map(|(ctx, ends)| Unit(std::sync::Mutex::new((ctx, ends.expect("views")))))
                .collect();
            let run = |k: usize| {
                for &p in &groups[k] {
                    let mut unit = units[p].0.lock().expect("no other thread");
                    let (ctx, ends) = &mut *unit;
                    task(ctx, &shared, ends);
                }
            };
            // A group always on the same thread (the data of its parts stay
            // in the caches of one core).
            threads_used.set(threads_used.get().max(groups.len()));
            pool.run_fixed(groups.len(), &run);
            for unit in units {
                let (ctx, _) = unit.0.into_inner().expect("no other thread");
                acc.tally.add(&std::mem::take(ctx.tally));
                acc.absorb(ctx.p, ctx.s);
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
        let all = self.pool.as_ref().map_or(1, |p| p.threads());
        if self.each().choice.candidates.first() != Some(&all) {
            self.each_mut().choice = ThreadChoice::for_pool(all);
        }
        if all == 1 || self.exact_threads {
            self.each_mut().choice.threads = all;
            return self.step_parts(
                step,
                call_controller,
                stages,
                matrix,
                w,
                steady,
                controller,
                stats,
            );
        }
        let counted = self.each_mut().choice.begin();
        // The threads left out sleep at once.
        let threads = self.each().choice.threads;
        if let Some(pool) = &self.pool {
            pool.keep(threads);
        }
        let Some(counted) = counted else {
            return self.step_parts(
                step,
                call_controller,
                stages,
                matrix,
                w,
                steady,
                controller,
                stats,
            );
        };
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
        self.each_mut().choice.end(counted, seconds);
        result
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
        let mut tally = Tally::default();
        let mut acc = std::mem::take(&mut self.each_mut().acc);
        w.preview_time = f64::NAN;
        // The gaps watched over the whole circuit (since the start) are
        // watched by their parts.
        if !self.damp_watch.is_empty() {
            for watch in std::mem::take(&mut self.damp_watch) {
                let p = self.layout.part_of(watch.element).expect("a gap in a part");
                self.each_mut().parts[p].damp_watch.push(watch);
            }
        }
        // The grid point of every part.
        let mut points = std::mem::take(&mut w.points);
        points.clear();
        points.resize(parts, GridPoint::default());
        // No part can be solved as a quiet part below, whatever its grid
        // point: the grid point and the rest of the step in one task.
        let reads_signals = |e: &Each| e.parts.iter().any(|s| !s.signal_readers.is_empty());
        let one_call = step > 0
            && (!self.plain
                || (interpolated
                    && self
                        .each()
                        .parts
                        .iter()
                        .all(|s| !s.signal_readers.is_empty())));
        if one_call {
            self.set_time(t0);
            // As below: the parts read only the controls, so the preview
            // is the same before their grid points as after.
            if interpolated && !self.controls.is_empty() && reads_signals(self.each()) {
                self.controls
                    .preview_with_overrides(t1, &mut w.preview, &w.overrides);
                w.preview_time = t1;
            }
            acc.collect = false;
            std::mem::swap(&mut acc.points, &mut points);
            self.for_each_part(matrix, w, stages, &mut acc, true, |ctx, sh, links| {
                let point = match ctx.grid_point(sh, links, t0) {
                    Ok(g) => g,
                    Err(e) => {
                        ctx.s.error = Some(e);
                        ctx.tally.part_done();
                        return;
                    }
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
                    ctx.whole(sh, links, t0, t1, point)
                };
                match result {
                    Ok(()) => {
                        ctx.end_peaks(sh);
                        links.publish();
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
            return self.finish_step(
                step,
                events,
                points,
                acc,
                tally,
                matrix,
                call_controller,
                w,
                steady,
                controller,
                stats,
            );
        }
        if step > 0 {
            self.set_time(t0);
            acc.collect = false;
            std::mem::swap(&mut acc.points, &mut points);
            self.for_each_part(matrix, w, stages, &mut acc, false, |ctx, sh, links| {
                match ctx.grid_point(sh, links, t0) {
                    Ok(g) => ctx.s.point = g,
                    Err(e) => ctx.s.error = Some(e),
                }
                ctx.tally.part_done();
            });
            std::mem::swap(&mut acc.points, &mut points);
            if acc.failed.is_some() {
                self.collect_parts(&mut acc);
                self.apply(&mut acc, &mut tally, steady, stats);
                let (_, e) = acc.failed.take().expect("a part failed");
                self.each_mut().acc = acc;
                return Err(e);
            }
        }
        // Nothing happens anywhere: the parts on their own as in a step
        // without actions, side by side.
        let quiet = self.plain
            && points.iter().all(|g| !g.changed)
            && (0..parts).all(|p| !self.damping_of(p, t0))
            && (!interpolated || self.nothing_scheduled(t0, t1));
        if quiet {
            w.points = points;
            self.collect_parts(&mut acc);
            self.apply(&mut acc, &mut tally, steady, stats);
            self.each_mut().acc = acc;
            self.finish_tally(&tally, stats);
            if matrix.alpha != stages.alpha() {
                self.refresh(&mut matrix.lu, stages.alpha(), t0, stats)?;
                matrix.alpha = stages.alpha();
            }
            for s in &mut self.each_mut().parts {
                s.crossings.start_valid = false;
                s.alpha = stages.alpha();
            }
            let t2 = (step + 2) as f64 * h;
            self.plain_step(&mut matrix.lu, &stages.regular, t0, t1, t2, w, stats)?;
            return self.end_of_step(t1, false, call_controller, w, steady, controller, stats);
        }
        // A part in which nothing happens solves the regular stages as in a
        // step without actions, with the currents of the links computed for
        // the whole step at its start: the same arithmetic as below, with
        // the history of the links read once for both ends.
        let quiet: Vec<bool> = (0..parts)
            .map(|p| {
                self.plain
                    && !points[p].changed
                    && !self.damping_of(p, t0)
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
            && (0..parts).any(|p| !quiet[p] && !self.each().parts[p].signal_readers.is_empty())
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
                ctx.quiet(sh, links, times)
            } else if interpolated {
                ctx.split(sh, links, step, points[p])
            } else {
                ctx.whole(sh, links, t0, t1, points[p])
            };
            match result {
                // The other ends read the step from the next one on.
                Ok(()) => {
                    ctx.end_peaks(sh);
                    links.publish();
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
            matrix,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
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
        matrix: &mut Matrix,
        call_controller: bool,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let t1 = (step + 1) as f64 * self.h;
        self.apply(&mut acc, &mut tally, steady, stats);
        let failed = acc.failed.take();
        self.each_mut().acc = acc;
        if let Some((_, e)) = failed {
            return Err(e);
        }
        w.points = points;
        // Only the order of the events of different parts within the step
        // follows from the order of the parts.
        if stats.events.len() > events + 1 {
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
            stats.events[events..].sort_by(|a, b| {
                a.time_s
                    .total_cmp(&b.time_s)
                    .then_with(|| place(&a.component).cmp(&place(&b.component)))
            });
        }
        if tally.limit {
            stats.instant_limit_steps += 1;
        }
        matrix.alpha = f64::NAN;
        w.ahead_ready = false;
        self.crossings.start_valid = false;
        self.finish_tally(&tally, stats);
        if !self.diodes.is_empty() {
            // The thresholds of the diode states look at the largest values
            // of every part, as over the whole circuit: those of the parts
            // within the step, and those of every part at its end.
            let mut peaks = self.peaks;
            peaks = (
                peaks.0.max(tally.counts.peaks.0),
                peaks.1.max(tally.counts.peaks.1),
            );
            let by_part = self.each().peaks_by_part;
            for s in &mut self.each_mut().parts {
                peaks = (peaks.0.max(s.peaks.0), peaks.1.max(s.peaks.1));
                s.peaks = (0.0, 0.0);
                if by_part {
                    let (v, i) = std::mem::take(&mut s.end_peaks);
                    peaks = (peaks.0.max(v), peaks.1.max(i));
                }
            }
            let (v, i) = if by_part {
                (0.0, 0.0)
            } else {
                self.magnitudes(&w.x)
            };
            self.peaks = (peaks.0.max(v), peaks.1.max(i));
        }
        self.place_outputs(w, true);
        self.measure_signals(w);
        self.end_of_step(
            t1,
            tally.split,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// True when no part has zero crossings to look for, elements that read
    /// control signals, or times of actions within the step from `t0` to
    /// `t1`: a step that is split nowhere.
    fn nothing_scheduled(&self, t0: f64, t1: f64) -> bool {
        (0..self.layout.parts.len()).all(|p| self.nothing_scheduled_in(p, t0, t1))
    }

    /// `nothing_scheduled` for part `p`.
    fn nothing_scheduled_in(&self, p: usize, t0: f64, t1: f64) -> bool {
        let min_part = self.min_part(t1);
        let s = &self.each().parts[p];
        s.crossings.is_empty()
            && s.signal_readers.is_empty()
            && !s.action_times[s.next_action..]
                .iter()
                .take_while(|&&t| t < t1 - min_part)
                .any(|&t| t > t0 + min_part)
    }

    /// Adds what the parts of a step counted to the run.
    fn finish_tally(&self, tally: &Tally, stats: &mut RunStats) {
        if !tally.counts.is_empty() {
            self.count(&tally.counts, stats);
        }
        stats.timing.factorize_s += tally.factorize_s;
        stats.solves += tally.solves;
    }

    /// True when the step of part `p` from `t` follows a gap of the part
    /// that sparked over (`Simulator::damping`).
    fn damping_of(&self, p: usize, t: f64) -> bool {
        t < self.each().parts[p].damp_until - self.action_tolerance(t)
    }
}

impl PartCtx<'_> {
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
        self.acted_in(sh, e);
    }

    /// Notes that element `e` took a switching action (`Simulator::acted_in`).
    fn acted_in(&mut self, sh: &Shared, e: usize) {
        let places = self.s.acted.len();
        for z in sh.zones[e] {
            self.s.acted[sh.zone_in(self.p, z, places)] = true;
        }
    }

    /// True when the step of the part from `t` follows a gap of the part
    /// that sparked over (`Simulator::damping`).
    fn damping(&self, sh: &Shared, t: f64) -> bool {
        t < self.s.damp_until - sh.action_tolerance(t)
    }

    /// The stages of the part from `t` (`kind_after`).
    fn kind(&self, sh: &Shared, t: f64, after_action: bool, opened_at_zero: bool) -> StepKind {
        if (opened_at_zero && sh.method == Method::TwoStageDirk) || self.damping(sh, t) {
            StepKind::HalfSteps
        } else if after_action {
            StepKind::AfterEvent
        } else {
            StepKind::Regular
        }
    }

    /// The step of the part from t0 to t1 with switching at grid points.
    fn whole(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        t0: f64,
        t1: f64,
        point: GridPoint,
    ) -> Result<(), SimError> {
        let kind = self.kind(sh, t0, point.changed, point.opened_at_zero);
        let stages_now = sh.stages.of(kind);
        let alpha = stages_now[0].alpha;
        let dirty = point.changed && !point.fresh;
        self.matrix(sh, links, alpha, dirty, t0)?;
        self.attempt(sh, links, stages_now, t0, t1, t1, false, false, None)?;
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
            s.boundary_other = (
                alpha,
                sh.layout.boundary_of_part(self.p, |l, m| {
                    let n = ends
                        .iter()
                        .position(|&(k, _)| k == l)
                        .expect("an end of the part");
                    links.stamp(n, l, alpha, m);
                }),
            );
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
        };
        let result = run.refresh(alpha, &mut self.tally.counts);
        s.alpha = alpha;
        self.tally.factorize_s += started.elapsed_s();
        result.map_err(|k| self.error(sh, PartError::Singular(k), t))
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
    fn quiet(&mut self, sh: &Shared, links: &mut Ends, times: [f64; 2]) -> Result<(), SimError> {
        let stages = sh.stages;
        let alpha = stages.alpha();
        self.matrix(sh, links, alpha, false, times[0])?;
        let plain = Plain {
            stages: &stages.regular,
            times,
            port_b: [&sh.ahead[0], &sh.ahead[1]],
            boundary: sh.boundary_regular,
            alpha_regular: sh.alpha_regular,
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
    /// end of the step (`PartState::end_peaks`), when there are diodes.
    fn end_peaks(&mut self, sh: &Shared) {
        if sh.has_diodes {
            let x: &[f64] = self.x;
            let m = &sh.magnitudes[self.p];
            let elements: &[Box<dyn Element>] = self.elements;
            self.s.end_peaks = peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
                elements[e].conduction_current(x)
            });
        }
    }

    /// Thresholds of the diode states of the part (`tolerance`): its own
    /// solution and factors, and the peaks of the run up to the start of
    /// the step and of the part within it.
    fn tolerance(&self, sh: &Shared) -> Tolerance {
        let x: &[f64] = self.x;
        let m = &sh.magnitudes[self.p];
        let elements: &[Box<dyn Element>] = self.elements;
        let (v, i) = peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
            elements[e].conduction_current(x)
        });
        let own = self.s.peaks;
        let condition = self.lu.active().condition_estimate();
        let relative = 1e-6_f64.max(1e-14 * condition);
        Tolerance {
            voltage: (relative * v.max(sh.peaks.0).max(own.0)).max(1e-12),
            current: (relative * i.max(sh.peaks.1).max(own.1)).max(1e-12),
        }
    }

    /// True when the solution of the part contradicts the state of element
    /// `e` (`Simulator::inconsistent`).
    fn inconsistent(&self, e: usize, tol: &Tolerance) -> bool {
        self.el(e).inconsistent(self.x, tol)
    }

    /// The diode states of the part.
    fn diode_states(&self) -> Vec<i8> {
        self.s
            .diodes
            .iter()
            .map(|&i| {
                let e = self.el(i);
                if e.conducting().unwrap_or(false) {
                    e.direction()
                } else {
                    0
                }
            })
            .collect()
    }

    /// The currents of the diodes of the part in its solution.
    fn diode_currents(&self) -> Vec<f64> {
        self.s
            .diodes
            .iter()
            .map(|&i| self.el(i).conduction_current(self.x))
            .collect()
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
        let locate = locate && !self.s.crossings.is_empty();
        let mut found = None;
        let mut stage_fraction = None;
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
                };
                self.tally.part_solves += 1;
                let result = run.stage(stage, t, &s.port_b, self.b, self.x, &mut self.tally.counts);
                if let Err(e) = result {
                    return Err(self.error(sh, e, t));
                }
            }
            if locate && k == 0 && !last {
                self.s
                    .crossings
                    .evaluate_part(self.elements, first, self.x, None, At::Stage);
                stage_fraction = Some(stage.time_fraction);
            }
            if last {
                if locate {
                    let tol = self.tolerance(sh);
                    let s = &mut *self.s;
                    s.crossings
                        .evaluate_part(self.elements, first, self.x, Some(&tol), At::End);
                    s.crossings
                        .locate(start_known, stage_fraction, &mut s.located);
                    found = s.located.iter().map(|l| l.1).reduce(f64::min);
                    if let (Some(theta), Some(limit)) = (found, stop_before) {
                        if theta < limit {
                            return Ok(found);
                        }
                    }
                    s.crossings.accept();
                }
                if te == t1 {
                    self.record(sh, t, stage);
                }
                if !self.s.diodes.is_empty() && !stage.is_initial() {
                    let x: &[f64] = self.x;
                    let m = &sh.magnitudes[self.p];
                    let elements: &[Box<dyn Element>] = self.elements;
                    let (v, i) = peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
                        elements[e].conduction_current(x)
                    });
                    let peaks = &mut self.s.peaks;
                    *peaks = (peaks.0.max(v), peaks.1.max(i));
                }
            }
            self.advance(sh, links, stage);
        }
        Ok(found)
    }

    /// The outputs and measured quantities of the part from its solution
    /// of `stage` at the end of the step, before it is advanced.
    fn record(&mut self, sh: &Shared, t: f64, stage: &Stage) {
        let x: &[f64] = self.x;
        let elements: &[Box<dyn Element>] = self.elements;
        for owned in &sh.outputs.of_parts[self.p] {
            self.staged[owned.staged] =
                eval_terms(&owned.terms, x, |e, k| elements[e].current(k, t, stage, x));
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
        let mut fresh = false;
        self.extend_damping(sh, t0);
        let start = self.diode_states();
        let start_current = self.diode_currents();
        let mut reversed = Vec::new();
        if !start.is_empty() {
            // The factors the step before left.
            let tol = self.tolerance(sh);
            for (k, &state) in start.iter().enumerate() {
                let e = self.s.diodes[k];
                if self.inconsistent(e, &tol) {
                    if state != 0 {
                        reversed.push(k);
                    }
                    self.el_mut(e).flip();
                    self.touch(sh, e);
                    changed = true;
                }
            }
        }
        let tol = sh.action_tolerance(t0);
        let mut actions = std::mem::take(&mut self.s.actions);
        changed |= self.pre_step(sh, t0, tol, &mut actions);
        for (name, action) in actions.drain(..) {
            changed = true;
            push_event(&mut self.s.stats, t0, &name, action);
        }
        self.s.actions = actions;
        let (switched, value_changed, restamped) = self.read_signals(sh, t0);
        changed |= switched || restamped;
        if changed || value_changed {
            self.s.crossings.start_valid = false;
        }
        if changed {
            self.after_action(sh, links);
            self.s.steady_off = true;
        }
        if changed && !start.is_empty() {
            self.settle(sh, links, &sh.stages.probe, t0)?;
            fresh = true;
            self.diode_events(sh, t0, &start, &start_current);
            self.s.instant_time = t0;
            self.s.instant_states.clone_from(&start);
            let now = self.diode_states();
            opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
        }
        Ok(GridPoint {
            changed,
            opened_at_zero,
            fresh,
        })
    }

    /// `pre_step` for the elements of the part.
    fn pre_step(
        &mut self,
        sh: &Shared,
        t: f64,
        tol: f64,
        actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let mut any = false;
        let made = std::mem::take(&mut self.s.made);
        for &e in &made {
            if self.el_mut(e).pre_step_changed(t, tol, actions) {
                self.touch(sh, e);
                any = true;
            }
        }
        self.s.made = made;
        any
    }

    /// `read_signals` for the elements of the part.
    fn read_signals(&mut self, sh: &Shared, t: f64) -> (bool, bool, bool) {
        let (mut switched, mut value_changed, mut restamped) = (false, false, false);
        let readers = std::mem::take(&mut self.s.signal_readers);
        for &i in &readers {
            let e = self.el_mut(i);
            match e.read_signals(&sh.controls.values) {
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
        self.s.signal_readers = readers;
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
            self.s.damp_until = self.s.damp_until.max(t0 + sh.h);
        }
    }

    /// `settle` for the diodes of the part.
    fn settle(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        probe: &Stage,
        t: f64,
    ) -> Result<(), SimError> {
        let start = self.diode_states();
        let n = start.len();
        let limit = 20 + 2 * n as u64;
        let mut visited = vec![start.clone()];
        let mut changed = vec![false; n];
        let mut single = false;
        let mut resolves = 0;
        let t_probe = t + 1.0 / probe.alpha;
        loop {
            self.refresh(sh, links, probe.alpha, t)?;
            self.port_currents(sh, links, probe);
            {
                let s = &mut *self.s;
                let other = probe.alpha != sh.alpha_regular && !sh.layout.links.is_empty();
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
                };
                self.tally.part_solves += 1;
                let result = run.stage(
                    probe,
                    t_probe,
                    &s.port_b,
                    self.b,
                    self.x,
                    &mut self.tally.counts,
                );
                if let Err(e) = result {
                    return Err(self.error(sh, e, t_probe));
                }
            }
            resolves += 1;
            let tol = self.tolerance(sh);
            let bad: Vec<usize> = (0..n)
                .filter(|&k| self.inconsistent(self.s.diodes[k], &tol))
                .collect();
            if bad.is_empty() {
                let stats = &mut self.s.stats;
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                return Ok(());
            }
            if resolves >= limit {
                return Err(self.not_settled(t, &changed, &bad, resolves));
            }
            let flips: Vec<usize> = if single { vec![bad[0]] } else { bad.clone() };
            for &k in &flips {
                let e = self.s.diodes[k];
                self.el_mut(e).flip();
                self.touch(sh, e);
            }
            let mut state = self.diode_states();
            if visited.contains(&state) {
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
                state = self.diode_states();
                if visited.contains(&state) {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
            }
            for (k, (now, before)) in state.iter().zip(&start).enumerate() {
                changed[k] |= now != before;
            }
            changed[bad[0]] = true;
            visited.push(state);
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

    /// `diode_events` for the diodes of the part.
    fn diode_events(&mut self, sh: &Shared, t: f64, start: &[i8], current: &[f64]) {
        let end = self.diode_states();
        let mut damp = false;
        for (k, (&now, &before)) in end.iter().zip(start).enumerate() {
            if now == before {
                continue;
            }
            let i = self.s.diodes[k];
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
            self.s.damp_until = self.s.damp_until.max(t + sh.h);
        }
    }

    /// Makes the preview of the part that of time `t`: the one of the step
    /// (`Shared::preview`) when it is of `t`. A preview depends only on
    /// the time and the signals at the start of the step.
    fn ensure_preview(&mut self, sh: &Shared, t: f64) {
        let s = &mut *self.s;
        if s.preview_time.to_bits() != t.to_bits() {
            if sh.preview_time.to_bits() == t.to_bits() {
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

    /// `next_scheduled` for the part.
    fn next_scheduled(
        &mut self,
        sh: &Shared,
        ta: f64,
        t1: f64,
        min_part: f64,
    ) -> Option<Scheduled> {
        let state = &mut *self.s;
        while state
            .action_times
            .get(state.next_action)
            .is_some_and(|&t| t <= ta + min_part)
        {
            state.next_action += 1;
        }
        let mut at = state
            .action_times
            .get(state.next_action)
            .copied()
            .filter(|&t| t < t1 - min_part);
        let mut gate = None;
        if !self.s.signal_readers.is_empty() && !sh.controls.is_empty() {
            let mut end = at.unwrap_or(t1);
            let mut switches = self.would_switch(sh, end);
            if !switches && sh.controls.has_vertices() {
                let mut vertices = std::mem::take(&mut self.s.vertices);
                sh.controls.vertices(ta, end, &mut vertices);
                for &v in &vertices {
                    if self.would_switch(sh, v) {
                        end = v;
                        switches = true;
                        break;
                    }
                }
                self.s.vertices = vertices;
            }
            if switches {
                let (mut lo, mut hi) = (ta, end);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if self.would_switch(sh, mid) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                if hi < t1 - min_part {
                    gate = Some(hi);
                    at = Some(if hi <= ta + min_part { ta } else { hi });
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
        t1: f64,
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
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.s.acted.fill(false);
        let mut reversed = Vec::new();
        let mut actions = std::mem::take(&mut self.s.actions);
        if let Some(max) = theta_max {
            let located = std::mem::take(&mut self.s.located);
            for &(function, theta) in &located {
                if theta <= max {
                    let (i, k) = self.s.crossings.function(function);
                    let is_diode = if let Some(d) = self.s.diodes.iter().position(|&d| d == i) {
                        if start[d] != 0 {
                            reversed.push(d);
                        }
                        changed = true;
                        true
                    } else {
                        false
                    };
                    let before = actions.len();
                    self.el_mut(i).take_event(k, &mut actions);
                    if is_diode || actions.len() > before {
                        self.touch(sh, i);
                    }
                }
            }
            self.s.located = located;
        }
        self.s.located.clear();
        let tol = sh.min_part(t);
        changed |= self.pre_step(sh, t, tol, &mut actions);
        for (name, action) in actions.drain(..) {
            changed = true;
            push_event(&mut self.s.stats, t, &name, action);
        }
        self.s.actions = actions;
        if let Some(tg) = gate {
            self.ensure_preview(sh, tg);
            let preview = std::mem::take(&mut self.s.preview);
            let n = self.s.signal_readers.len();
            for k in 0..n {
                let i = self.s.signal_readers[k];
                let e = self.el_mut(i);
                if !e.would_switch(&preview) {
                    continue;
                }
                match e.read_signals(&preview) {
                    SignalResponse::Switched(action) => {
                        changed = true;
                        let name = e.name().to_string();
                        push_event(&mut self.s.stats, t, &name, action);
                        self.touch(sh, i);
                    }
                    SignalResponse::Fired => {
                        changed = true;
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
        let mut out = GridPoint {
            changed,
            ..GridPoint::default()
        };
        if changed {
            self.s.crossings.start_valid = false;
            self.s.stats.instants_within_steps += 1;
            self.after_action(sh, links);
            self.s.steady_off = true;
        }
        if changed && !start.is_empty() {
            self.use_alpha(sh, probe.alpha)?;
            if self.s.stage_history {
                self.begin_part(links, t, t1, true);
            }
            self.settle(sh, links, probe, t)?;
            out.fresh = true;
            self.diode_events(sh, t, &start, &start_current);
            let now = self.diode_states();
            out.opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            let first = self.part.elements.start;
            let elements: &[Box<dyn Element>] = self.elements;
            let s = &mut *self.s;
            let names: Vec<&str> = s
                .diodes
                .iter()
                .map(|&i| elements[i - first].name())
                .collect();
            cancel_reversals(&mut s.stats, t, &names, &s.instant_states, &now);
        }
        Ok(out)
    }

    /// The step of the part with switching instants within it
    /// (`step_split`).
    fn split(
        &mut self,
        sh: &Shared,
        links: &mut Ends,
        step: u64,
        point: GridPoint,
    ) -> Result<(), SimError> {
        let h = sh.h;
        let stages = sh.stages;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let min_part = sh.min_part(t1);
        let probe_at = |t: f64| {
            if t == t0 {
                stages.probe
            } else {
                stages.probe_of_part(((t1 - t) / h).max(SAFE_PART))
            }
        };
        let mut after_action = point.changed;
        let mut opened_at_zero = point.opened_at_zero;
        let mut dirty = point.changed && !point.fresh;
        let limit = self.s.instant_limit;
        let stage_history = self.s.stage_history;
        let has_crossings = !self.s.crossings.is_empty();
        let mut instants = 0;
        let mut ta = t0;
        loop {
            let placing = instants < limit;
            let mut te = t1;
            let mut gate = None;
            if placing {
                if let Some(s) = self.next_scheduled(sh, ta, t1, min_part) {
                    if s.at <= ta {
                        let probe = probe_at(ta);
                        let r = self.act(sh, links, ta, t1, None, s.gate, &probe)?;
                        instants += 1;
                        after_action |= r.changed;
                        opened_at_zero |= r.opened_at_zero;
                        if r.changed {
                            dirty = !r.fresh;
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
            let whole = ta == t0 && te == t1;
            let length = te - ta;
            let kind = self.kind(sh, ta, after_action, opened_at_zero);
            let part = stages.part(kind, if whole { 1.0 } else { length / h });
            if !whole {
                self.tally.split = true;
            }
            if !whole || (stage_history && instants > 0) {
                self.begin_part(links, ta, te, te == t1);
            }
            self.matrix(sh, links, part.alpha(), dirty, ta)?;
            dirty = false;
            let locate = placing && has_crossings;
            let stages_now = part.stages();
            let save = locate
                && (stage_history || stages_now[..stages_now.len() - 1].iter().any(|s| s.commit));
            if save {
                self.save(links, false);
            }
            let stop = 1.0 - min_part / length;
            let found = self.attempt(
                sh,
                links,
                stages_now,
                ta,
                te,
                t1,
                locate,
                !after_action,
                Some(stop),
            )?;
            match found {
                Some(theta) if theta < stop => {
                    if save {
                        self.save(links, true);
                    }
                    let mut t_star = ta;
                    if theta * length > min_part {
                        t_star = ta + theta * length;
                        self.tally.split = true;
                        let first = stages.part(kind, (t_star - ta) / h);
                        self.begin_part(links, ta, t_star, false);
                        self.matrix(sh, links, first.alpha(), false, ta)?;
                        self.attempt(
                            sh,
                            links,
                            first.stages(),
                            ta,
                            t_star,
                            t1,
                            false,
                            false,
                            None,
                        )?;
                        after_action = false;
                        opened_at_zero = false;
                    }
                    let theta_max = theta + min_part / length;
                    let probe = probe_at(t_star);
                    let r = self.act(sh, links, t_star, t1, Some(theta_max), None, &probe)?;
                    instants += 1;
                    after_action |= r.changed;
                    opened_at_zero |= r.opened_at_zero;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    ta = t_star;
                }
                _ => {
                    if te == t1 {
                        break;
                    }
                    let probe = probe_at(te);
                    let r = self.act(sh, links, te, t1, found.map(|_| 1.0), gate, &probe)?;
                    instants += 1;
                    after_action = r.changed;
                    opened_at_zero = r.opened_at_zero;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    ta = te;
                }
            }
        }
        Ok(())
    }
}
