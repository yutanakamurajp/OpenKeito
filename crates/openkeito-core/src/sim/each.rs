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

use super::parts::{
    eval_terms, peak_magnitudes, Counts, Entry, Layout, Magnitudes, Outputs, Part, PartError,
    PartGroup, PartLu, PartRun, Plain, Version,
};
use super::report::{
    cancel_reversals_by, push_event, Events, PartBalanceReport, SwitchEvent, ThreadChoiceReport,
    ThreadDecision,
};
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
    /// Its elements whose `pre_step_changed` can act, in the order of the
    /// model (`Simulator::steppers`).
    steppers: Vec<usize>,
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
    /// The weights the groups are made from, learned from the switching
    /// events of the parts.
    balance: PartBalance,
    /// Some part looks for zero crossings or reads control signals in every
    /// step, so that no step is one without actions over the whole circuit
    /// (`Simulator::nothing_scheduled`): with `interpolated` switching such
    /// a step on the threads is one hand-over (`Simulator::one_call`).
    never_quiet: bool,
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
        self.steps += 1;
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
/// search starts again at the choice, the top and one thread.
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
    /// The steps of the segment so far, the time they counted, their times
    /// and the fastest of them.
    step: u32,
    counted_s: f64,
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
        if ladder == self.ladder || self.step != 0 || self.means.iter().any(Option::is_some) {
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

    /// Decides how many threads solve the next step: `None` while the
    /// choice holds, else whether the time of the step counts.
    pub fn begin(&mut self) -> Option<bool> {
        self.seen += 1;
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
        if counted {
            self.times.push(seconds);
            self.counted_s += seconds;
            self.fastest = self.fastest.min(seconds);
        }
        self.step += 1;
        self.measured_steps += 1;
        let best = self.best();
        let n = self.times.len();
        let hopeless = self.phase < Phase::ChoiceAgain
            && best.is_finite()
            && ((n >= Self::MIN_STEPS && self.fastest > Self::GIVE_UP * best)
                || (n >= Self::MEAN_STEPS
                    && self.counted_s / n as f64 > Self::GIVE_UP_MEAN * best));
        let s = self.schedule;
        let full =
            self.step >= s.seg_max || (self.step >= s.seg_min && self.counted_s >= s.seg_time);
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
                v.len(),
                if hopeless { " (stopped)" } else { "" }
            ));
        }
        v.clear();
        self.step = 0;
        self.counted_s = 0.0;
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
            let steppers: Vec<usize> = self.steppers.iter().copied().filter(inside).collect();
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
                steppers,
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
        // Both are fixed for the run (`nothing_scheduled_in`).
        let never_quiet = state
            .iter()
            .any(|s| !s.crossings.is_empty() || !s.signal_readers.is_empty());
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
            balance: PartBalance::new(
                self.layout.parts.iter().map(super::parts::work).collect(),
                ThreadChoice::log_asked(),
            ),
            never_quiet,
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
            balance,
            ..
        } = each.as_mut().expect("switching steps part by part");
        let pool = pool.as_mut().filter(|_| choice.threads > 1);
        if let Some(pool) = &pool {
            let threads = choice.threads.min(pool.threads());
            if groups.len() != threads {
                *groups = balance.groups(threads);
            }
        }
        let groups = &*groups;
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
        if self.each().choice.pool() != all {
            let guess = self.plain_pool_threads;
            let work: Vec<usize> = self.layout.parts.iter().map(super::parts::work).collect();
            let steps = self.steps;
            self.each_mut().choice = ThreadChoice::for_pool(all, guess, &work, steps);
        }
        let parts = self.layout.parts.len();
        if all == 1 || self.exact_threads {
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
        let Each {
            balance,
            groups,
            choice,
            ..
        } = self.each_mut();
        if balance.end_step(step, threads, groups) && searches {
            let cost = balance.learned.clone().expect("weights of the change");
            let ladder = ThreadChoice::ladder_by(choice.pool(), &cost, |n| {
                groups_of(balance.weights_for(n), n)
            });
            choice.reladder(ladder);
        }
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
        let reads_signals = |e: &Each| e.parts.iter().any(|s| !s.signal_readers.is_empty());
        if self.one_call(step, interpolated) {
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

    /// Whether `step_parts` hands the parts of step `step` over once, each
    /// with its grid point and the rest of its step in one task, rather than
    /// twice: first the grid points, then the rest, in which a part where
    /// nothing happens solves the regular stages from the currents of the
    /// links that the thread of the time loop computed for all parts at
    /// once (`PartCtx::quiet`).
    ///
    /// Once: when no part can be solved as a quiet part, whatever its grid
    /// point (something iterates, or every part reads control signals); and
    /// on the threads (issue #19), when the switching is `interpolated` and
    /// no step can be one without actions over the whole circuit
    /// (`Each::never_quiet`). A part in which nothing happens then takes the
    /// step as the others do (`PartCtx::split`) and reads the currents of
    /// its own link ends itself, in the same samples at the same places, so
    /// the rows are the same bits either way. On one thread nothing is
    /// handed over, and the currents of the links computed once for both
    /// ends cost less than each end reading its own (docs/performance.md).
    fn one_call(&self, step: u64, interpolated: bool) -> bool {
        if step == 0 {
            return false;
        }
        if !self.plain {
            return true;
        }
        if !interpolated {
            // A step with no action anywhere is solved as one without
            // actions (`plain_step`).
            return false;
        }
        let each = self.each();
        each.parts.iter().all(|s| !s.signal_readers.is_empty())
            || (each.never_quiet && self.steps_on_threads() > 1)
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
        };
        let result = run.refresh(alpha, t, &mut self.tally.counts);
        s.alpha = alpha;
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

    /// The currents of the diodes of the part in its solution.
    fn diode_currents(&mut self) -> Vec<f64> {
        let mut v = self.s.spare_currents.pop().unwrap_or_default();
        v.clear();
        v.extend(
            self.s
                .diodes
                .iter()
                .map(|&i| self.el(i).conduction_current(self.x)),
        );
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
                    index: self.p,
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
        let mut reversed = self.indices();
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
            self.give_states(now);
        }
        self.give_states(start);
        self.give_currents(start_current);
        self.give_indices(reversed);
        Ok(GridPoint {
            changed,
            opened_at_zero,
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
        let steppers = std::mem::take(&mut self.s.steppers);
        for &e in &steppers {
            if self.el_mut(e).pre_step_changed(t, tol, actions) {
                self.touch(sh, e);
                any = true;
            }
        }
        self.s.steppers = steppers;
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
        // The states tried, `n` after `n` (none when there are no diodes:
        // then the first solution settles).
        let mut visited = std::mem::take(&mut self.s.visited);
        visited.clear();
        visited.extend_from_slice(&start);
        let seen = |visited: &[i8], state: &[i8]| states_seen(visited, n, state);
        let mut changed = std::mem::take(&mut self.s.settle_changed);
        reset_flags(&mut changed, n);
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
                    index: self.p,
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
            let mut bad = self.indices();
            bad.extend((0..n).filter(|&k| self.inconsistent(self.s.diodes[k], &tol)));
            if bad.is_empty() {
                let stats = &mut self.s.stats;
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                self.give_indices(bad);
                self.give_states(start);
                self.s.visited = visited;
                self.s.settle_changed = changed;
                return Ok(());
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
        let mut reversed = self.indices();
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
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .with_part_order(way.order);
        if way.exact {
            sim.use_threads(way.threads);
        } else {
            sim.set_threads(way.threads);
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
    fn a_ring_never_quiet_gives_the_bits_of_one_thread_on_any_threads_in_any_order() {
        // Issue #19: the fault looks for its zero crossings in every step,
        // so on two threads and more every step is one hand-over, and the
        // parts in which nothing happens read the currents of their own
        // line ends; on one thread a step is two hand-overs, those parts
        // solved from the currents of the links computed for all at once.
        for method in ["2s-dirk", "trapezoidal"] {
            let model = ring_with(12, method, "interpolated", true);
            let (one, stats, sim) = run_kept(&model, Way::exact(1));
            assert!(sim.each().never_quiet);
            assert_eq!(stats.parts, 12);
            assert!(stats.instants_within_steps > 0, "{method}");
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
    fn a_step_is_one_hand_over_on_the_threads_only_when_never_quiet_and_interpolated() {
        // The simulator after a run on `threads` threads, with the pool of
        // such a run again (a run drops its threads at its end).
        let kept = |model: &Value, threads: usize| {
            let (_, _, mut sim) = run_kept(model, Way::exact(threads));
            sim.pool = super::super::pool::Pool::new(threads);
            sim.each_mut().choice.threads = threads;
            sim
        };
        let ring = ring_with(12, "2s-dirk", "interpolated", true);
        // One thread: two hand-overs, as before.
        let sim = kept(&ring, 1);
        assert!(sim.pool.is_none());
        assert!(sim.each().never_quiet);
        assert!(!sim.one_call(5, true));
        // Two threads: one, from the second step on.
        let mut sim = kept(&ring, 2);
        assert_eq!(sim.steps_on_threads(), 2);
        assert!(sim.one_call(5, true));
        assert!(!sim.one_call(0, true));
        // A step that the search for the threads measures on one thread of
        // the pool: two.
        sim.each_mut().choice.threads = 1;
        assert!(!sim.one_call(5, true));
        // Without the fault a step can be one without actions over the
        // whole circuit: two hand-overs on the threads too.
        let sim = kept(&ring_with(12, "2s-dirk", "interpolated", false), 2);
        assert!(!sim.each().never_quiet);
        assert!(!sim.one_call(5, true));
        // `grid` switching: two.
        let sim = kept(&ring_with(12, "2s-dirk", "grid", true), 2);
        assert!(sim.each().never_quiet);
        assert!(!sim.places_instants());
        assert!(!sim.one_call(5, false));
        // Every part reads control signals: one, on one thread too.
        let sim = kept(&inverters(&[]), 1);
        assert!(sim.pool.is_none());
        assert!(sim.one_call(5, true));
    }
}
