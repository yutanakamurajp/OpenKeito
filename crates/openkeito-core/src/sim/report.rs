//! What a run reports: its columns, its switching events and its counts.

use openkeito_model::Diagnostic;
use std::collections::BTreeMap;

use serde::Serialize;

use crate::clock::Stopwatch;
use crate::element::SwitchAction;
use crate::linalg::Complex64;

/// One recorded quantity (CSV column after `time_s`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    /// Column header: `V(<node>)`, `I(<component>)`, `U(<component>)` or
    /// `S(<signal>)`.
    pub name: String,
    /// "node_voltage", "branch_current", "branch_voltage" or "signal".
    pub kind: &'static str,
    pub unit: &'static str,
    /// Node, component or signal name.
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwitchEvent {
    /// Time at which the action took effect: a grid point, or with
    /// `switching` "interpolated" the instant within a step.
    pub time_s: f64,
    pub component: String,
    /// "close" (starts conducting), "open" (stops conducting) or "step" (a
    /// source with a step waveform changes its value).
    pub action: &'static str,
    /// Current interrupted by an opening action, in ampere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted_current_a: Option<f64>,
}

/// Wall-clock time spent in the parts of a run, in seconds.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Timing {
    /// Building and factorizing system matrices.
    pub factorize_s: f64,
    /// Right-hand sides, solutions, controls and switching logic: the rest
    /// of the time loop.
    pub solve_s: f64,
    /// Evaluating control blocks when detail timing is enabled.
    #[serde(skip)]
    pub control_s: f64,
    /// Previewing the control blocks within steps (`simulation.switching` =
    /// "interpolated", which `control_s` does not contain) when detail timing
    /// is enabled: one preview in 64 is timed, and the time counted 64 times.
    #[serde(skip)]
    pub control_preview_s: f64,
    /// Number of previews of the control blocks (counted when detail timing is
    /// enabled).
    #[serde(skip)]
    pub control_preview_calls: u64,
    /// Handing rows and switching events to the output (formatting and writing
    /// the files during the run).
    pub output_s: f64,
    pub total_s: f64,
    /// In a divided circuit: the steps that were not solved as steps
    /// without an action (`RunStats::steps_with_actions`), without the output.
    pub action_steps_s: f64,
}

/// One decision of the search for the threads of a divided circuit
/// (`ThreadChoiceReport`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThreadDecision {
    /// How many steps of the run had been solved part by part when the
    /// search ended.
    pub step: u64,
    /// The threads chosen.
    pub threads: usize,
    /// The time of a step in microseconds, per number of threads measured in
    /// the search (the smaller of two measurements when it was made twice).
    pub us_per_step: BTreeMap<usize, f64>,
    /// The numbers of threads whose measurement was stopped early because
    /// they were much slower than the best so far.
    pub stopped: Vec<usize>,
}

/// Whether and how often a run measures how many threads solve its steps
/// part by part (`Simulator::set_thread_search`). The results are the same
/// bit for bit; only the time of the steps differs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ThreadSearch {
    /// Measure near the start, and again after every 16,384 steps on the
    /// choice.
    #[default]
    Repeat,
    /// Measure near the start only, and keep that choice to the end of the
    /// run, also when the load of the parts changes later.
    Once,
    /// Never measure: solve every step on the threads asked for, at most
    /// what the machine offers and one per part.
    Off,
}

impl ThreadSearch {
    /// The name in options and summaries: "repeat", "once" or "off".
    pub fn as_str(self) -> &'static str {
        match self {
            ThreadSearch::Repeat => "repeat",
            ThreadSearch::Once => "once",
            ThreadSearch::Off => "off",
        }
    }
}

impl std::str::FromStr for ThreadSearch {
    type Err = String;

    fn from_str(text: &str) -> Result<ThreadSearch, String> {
        [ThreadSearch::Repeat, ThreadSearch::Once, ThreadSearch::Off]
            .into_iter()
            .find(|s| s.as_str() == text)
            .ok_or_else(|| format!("\"{text}\" is not one of \"repeat\", \"once\" and \"off\""))
    }
}

/// How a run chose the threads that solve its steps part by part
/// (`sim/each.rs`, `ThreadChoice`), for `timing.thread_choice` of the
/// summary. Only a run that searched has it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThreadChoiceReport {
    /// The numbers of threads the search could take, from 1 to the pool.
    pub candidates: Vec<usize>,
    /// The number of threads at which the first search started (from the
    /// work of the parts).
    pub guess: usize,
    /// The threads chosen by the last search.
    pub threads: usize,
    /// Searches made, and the steps spent measuring (after the first
    /// `WARMUP` steps of the run).
    pub searches: u64,
    pub measured_steps: u64,
    /// The first decisions (at most `ThreadChoice::DECISIONS`).
    pub decisions: Vec<ThreadDecision>,
    pub decisions_truncated: bool,
}

/// How the parts of a divided circuit were grouped on the threads by their
/// switching events (`sim/each.rs`, `PartBalance`), for
/// `timing.part_balance` of the summary. Only a run that solved steps part
/// by part on at least two threads with at least three parts per thread
/// has it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PartBalanceReport {
    /// What the groups of the last steps on the threads were made from:
    /// "work" (the unknowns and elements of the parts) or "events" (that
    /// work times 1 + 4 x the switching events of the part per step, over
    /// the window that made the groups again).
    pub weights: &'static str,
    /// Times the groups were made again from the events of a window.
    pub regroups: u64,
    /// Windows of 512 steps counted (on the same threads, while the choice
    /// of the threads held).
    pub windows: u64,
    /// The load of every group after the last window: the sum over its
    /// parts of work x (1 + 4 x events per step) in that window. Before the
    /// end of the first window, the work of the groups of the first step
    /// counted.
    pub last_group_loads: Vec<f64>,
}

/// Summary of one series branch approximated as an artificial one-step
/// travelling-wave line (`artificial_line: true`, format 0.24).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArtificialLineReport {
    /// Component name.
    pub component: String,
    /// Propagation delay in time steps (1).
    pub delay_steps: u32,
    /// Propagation delay in seconds (`time_step_s`).
    pub delay_s: f64,
    /// Added modal shunt capacitance `C_k = delay_s / Zc_k = delay_s^2 / L_k`
    /// in farad, in the order of the line's modes (length 1 for a single-phase
    /// `inductor`, `N` for an `N`-conductor `coupled_rl`).
    pub added_capacitance_f: Vec<f64>,
    /// Branch LC self-resonance frequency `1 / (2 * pi * delay_s)` in Hz.
    pub self_resonance_hz: f64,
    /// Quarter-wave resonance frequency `1 / (4 * delay_s)` in Hz.
    pub quarter_wave_hz: f64,
    /// True when the line's two ends lie in different parts of the divided
    /// circuit (false when `partitioning` is `"off"` or another non-decoupled
    /// path keeps both ends in one part).
    pub decouples_parts: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RunStats {
    pub unknowns: usize,
    /// "dense" or "sparse"; "mixed" when the parts of a divided circuit do
    /// not all use the same.
    pub linear_solver: &'static str,
    /// Number of parts the circuit is divided into at its travelling-wave
    /// lines, each with its own matrix (1: not divided), and the number of
    /// unknowns of the largest.
    pub parts: usize,
    pub largest_part_unknowns: usize,
    /// Number of lines that join parts.
    pub links: usize,
    /// Number of threads that solved the parts.
    pub threads: usize,
    /// How the threads of the steps solved part by part were chosen; none
    /// when the run did not search (one part, exact threads, the steps with
    /// actions over the whole circuit, or a run too short for a search).
    #[serde(skip)]
    pub thread_choice: Option<ThreadChoiceReport>,
    /// How the parts were grouped on the threads by their switching
    /// events; none when no step was solved part by part on two or more
    /// threads with three or more parts per thread.
    #[serde(skip)]
    pub part_balance: Option<PartBalanceReport>,
    /// Largest condition estimate (reciprocal of the smallest scaled pivot)
    /// of the factorizations. Rounding errors in the solutions are about
    /// this many times the machine epsilon (2.2e-16), relative to their
    /// largest entries.
    pub max_condition_estimate: f64,
    pub steps: u64,
    /// Output rows, including the row at t = 0.
    pub rows: u64,
    pub factorizations: u64,
    pub solves: u64,
    /// Solutions beyond one per stage: the trial solution that fixes the
    /// diode states after every switching action (also when no diode
    /// changes), and one more for every change of the diode states.
    pub resolves: u64,
    /// Largest number of additional solutions in one step.
    pub max_resolves_per_step: u64,
    /// Steps in which the diode states came back to an earlier combination,
    /// after which only one diode was changed per solution.
    pub cycle_fallbacks: u64,
    /// Steps, or parts of steps, that overshot into an element that keeps it
    /// and were solved again in short parts (`sim/overshoot.rs`).
    pub overshoots: u64,
    /// Those of them in which an oscillation was too fast to be followed to the
    /// end (W275).
    pub unresolved: u64,
    /// Solutions of a stage beyond the first, made because an element moved
    /// its operating point (the segment of a piecewise-linear
    /// characteristic). 0 in a circuit without such elements.
    pub operating_point_iterations: u64,
    /// Largest number of such additional solutions in one stage.
    pub max_operating_point_iterations: u64,
    /// Switching instants placed within a time step (with `switching`
    /// "interpolated"): each is one instant at which one or more elements
    /// changed.
    pub instants_within_steps: u64,
    /// Time steps that were solved in parts because of such instants.
    pub split_steps: u64,
    /// Time steps of a divided circuit whose parts were solved each on its
    /// own (side by side on the threads): steps without a switching action
    /// at their start and, with `switching` "interpolated", without
    /// zero crossings to look for. Every other step is solved stage by stage
    /// over the whole circuit. Not in the summary.
    pub steps_solved_by_parts: u64,
    /// The parts of a divided circuit take their own switching actions and
    /// instants (`sim/each.rs`); otherwise why the steps with actions are
    /// solved over the whole circuit.
    pub switching_by_parts: bool,
    pub switching_whole_reason: Option<&'static str>,
    /// True when the control blocks were partitioned into per-part
    /// `PartControls` subgraphs and evaluated independently per part.
    /// Not part of the serialized summary.
    #[serde(skip)]
    pub(crate) controls_by_parts: bool,
    /// In a divided circuit: the steps not solved as steps without an
    /// action (`steps_solved_by_parts`), whose time is
    /// `Timing::action_steps_s`.
    pub steps_with_actions: u64,
    /// Under the trapezoidal rule from a start that no rule takes half steps
    /// for (`Simulator::damp_start`): whether the trial of its first two
    /// steps found an alternation and took them (`None`: no trial was made).
    /// Not in the summary.
    #[serde(skip)]
    pub start_trial: Option<bool>,
    /// Time steps in which the limit of instants within one step was
    /// reached; the later instants moved to the next grid point (W270).
    pub instant_limit_steps: u64,
    /// Passes over the control blocks of loops beyond the first pass of
    /// each grid point.
    pub control_loop_iterations: u64,
    pub events: Vec<SwitchEvent>,
    pub timing: Timing,
    /// The steady state the run started from, with `initialization`
    /// "steady_state".
    pub initialization: Option<SteadyStateReport>,
    /// Warnings found during the run.
    pub warnings: Vec<Diagnostic>,
    /// Factorizations whose examination for a unique solution could not
    /// decide (W224), and the first of them. Not in the summary: W224 holds
    /// them.
    #[serde(skip)]
    pub(super) inconclusive: u64,
    #[serde(skip)]
    pub(super) first_inconclusive: Option<Box<super::parts::Doubt>>,
    /// What W226 tells of (`parts::PassedOver`). Not in the summary either.
    #[serde(skip)]
    pub(super) passed_over: super::parts::PassedOver,
    /// The control DLLs of the dll blocks.
    pub dlls: Vec<crate::dll::DllReport>,
    /// The loads that measure their frequency, each with the number of grid
    /// points at which the deviation was held at the largest one.
    pub load_frequency_limits: Vec<(String, u64)>,
    /// Series branches approximated as artificial one-step travelling-wave
    /// lines (`artificial_line: true`). Empty when none are used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artificial_lines: Vec<ArtificialLineReport>,
    /// The switching instants that an ill-conditioned matrix moved away from
    /// their commands (W276). `None` when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_instants: Option<super::MovedInstantsReport>,
}

/// The phasor of a recorded quantity.
#[derive(Debug, Clone, PartialEq)]
pub struct PhasorValue {
    /// Column name, such as `V(b2.a)` or `I(LINE1.0.a)`.
    pub name: String,
    pub unit: &'static str,
    /// Rms phasor, cosine reference.
    pub value: Complex64,
}

/// The steady state a run started from, and how far the waveforms departed
/// from it before the first switching action.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SteadyStateReport {
    pub frequency_hz: f64,
    /// The waveforms were compared with the steady state from t = 0 to this
    /// time: the end of the run, or the first switching action.
    pub checked_until_s: f64,
    /// Largest |v(t) - sqrt(2) Re(V e^{jwt})| over every node voltage.
    pub max_voltage_deviation_v: f64,
    /// The same, divided by the largest steady-state node voltage amplitude.
    pub relative_voltage_deviation: f64,
    /// The same over the recorded currents (none recorded: `None`).
    pub max_current_deviation_a: Option<f64>,
    pub relative_current_deviation: Option<f64>,
    /// Largest departure of a node voltage of the dc part (format 0.16 on)
    /// from its steady state, the dc value plus the sine (`None` without a
    /// dc part).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_dc_voltage_deviation_v: Option<f64>,
    /// The same, divided by the largest dc value of a node of the dc part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_dc_voltage_deviation: Option<f64>,
    /// The components that started from zero state (format 0.19): the
    /// departure includes their entry, and it gives no W220.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub zero_state_components: Vec<String>,
    /// The synchronous machines that started from their operating point
    /// (format 0.19), and the largest difference of their stator currents of
    /// the phasor solution to those of the operating point, per unit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub operating_point_machines: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operating_point_current_difference_pu: Option<f64>,
    /// With an induction machine (format 0.20): the phasor solutions that
    /// the steady state took to find the slips.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phasor_solutions: Option<u64>,
    /// Phasors of every named node voltage and every recorded quantity.
    #[serde(skip)]
    pub phasors: Vec<PhasorValue>,
}

/// The counts of `RunStats` that steps add to, at one moment of the run: a
/// chunk of steps that ends early goes back to them (`Simulator::step_chunk`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RunCounts {
    pub max_condition_estimate: f64,
    pub steps: u64,
    pub factorizations: u64,
    pub solves: u64,
    pub overshoots: u64,
    pub unresolved: u64,
    pub resolves: u64,
    pub max_resolves_per_step: u64,
    pub cycle_fallbacks: u64,
    pub operating_point_iterations: u64,
    pub max_operating_point_iterations: u64,
    pub instants_within_steps: u64,
    pub split_steps: u64,
    pub steps_solved_by_parts: u64,
    pub steps_with_actions: u64,
    pub instant_limit_steps: u64,
    pub control_loop_iterations: u64,
}

impl RunStats {
    /// Every field is named here, so that a new one does not compile until it
    /// is either a count, which a step that fails gives back, or not.
    pub(super) fn counts(&self) -> RunCounts {
        let RunStats {
            max_condition_estimate,
            steps,
            factorizations,
            solves,
            overshoots,
            unresolved,
            resolves,
            max_resolves_per_step,
            cycle_fallbacks,
            operating_point_iterations,
            max_operating_point_iterations,
            instants_within_steps,
            split_steps,
            steps_solved_by_parts,
            steps_with_actions,
            instant_limit_steps,
            control_loop_iterations,
            unknowns: _,
            linear_solver: _,
            parts: _,
            largest_part_unknowns: _,
            links: _,
            threads: _,
            thread_choice: _,
            part_balance: _,
            rows: _,
            switching_by_parts: _,
            switching_whole_reason: _,
            controls_by_parts: _,
            start_trial: _,
            events: _,
            timing: _,
            initialization: _,
            warnings: _,
            inconclusive: _,
            first_inconclusive: _,
            passed_over: _,
            dlls: _,
            load_frequency_limits: _,
            artificial_lines: _,
            moved_instants: _,
        } = self;
        RunCounts {
            max_condition_estimate: *max_condition_estimate,
            steps: *steps,
            factorizations: *factorizations,
            solves: *solves,
            overshoots: *overshoots,
            unresolved: *unresolved,
            resolves: *resolves,
            max_resolves_per_step: *max_resolves_per_step,
            cycle_fallbacks: *cycle_fallbacks,
            operating_point_iterations: *operating_point_iterations,
            max_operating_point_iterations: *max_operating_point_iterations,
            instants_within_steps: *instants_within_steps,
            split_steps: *split_steps,
            steps_solved_by_parts: *steps_solved_by_parts,
            steps_with_actions: *steps_with_actions,
            instant_limit_steps: *instant_limit_steps,
            control_loop_iterations: *control_loop_iterations,
        }
    }

    /// The pattern has a place for every count: one that is left out does not
    /// compile.
    pub(super) fn set_counts(&mut self, counts: RunCounts) {
        RunCounts {
            max_condition_estimate: self.max_condition_estimate,
            steps: self.steps,
            factorizations: self.factorizations,
            solves: self.solves,
            overshoots: self.overshoots,
            unresolved: self.unresolved,
            resolves: self.resolves,
            max_resolves_per_step: self.max_resolves_per_step,
            cycle_fallbacks: self.cycle_fallbacks,
            operating_point_iterations: self.operating_point_iterations,
            max_operating_point_iterations: self.max_operating_point_iterations,
            instants_within_steps: self.instants_within_steps,
            split_steps: self.split_steps,
            steps_solved_by_parts: self.steps_solved_by_parts,
            steps_with_actions: self.steps_with_actions,
            instant_limit_steps: self.instant_limit_steps,
            control_loop_iterations: self.control_loop_iterations,
        } = counts;
    }
}

/// Something that keeps the events of a run, or of a part in a step.
pub(super) trait Events {
    fn events(&mut self) -> &mut Vec<SwitchEvent>;
}

impl Events for RunStats {
    #[inline]
    fn events(&mut self) -> &mut Vec<SwitchEvent> {
        &mut self.events
    }
}

/// Events that wait in [`RunStats::events`] before they go to the receiver
/// of [`Simulator::send_events_to`](super::Simulator::send_events_to).
pub(super) const EVENT_BUFFER: usize = 4096;

/// Takes the next events of a run, in their order.
type Receive = Box<dyn FnMut(Vec<SwitchEvent>) -> std::io::Result<()> + Send>;

/// Where the events of a run go during the run.
pub(super) struct EventReceiver {
    pub(super) receive: Receive,
    /// The number of waiting events at which they are handed over.
    pub(super) buffer: usize,
}

/// How many of the `events` at a grid point no later step changes: all but
/// those of the last instant. The next step can still cancel these
/// (`cancel_reversals` looks at the end of the list): an element that closed
/// at t = 0 can open again at the start of the first step.
pub(super) fn settled(events: &[SwitchEvent]) -> usize {
    let Some(last) = events.last() else {
        return 0;
    };
    events
        .iter()
        .rposition(|e| e.time_s != last.time_s)
        .map_or(0, |k| k + 1)
}

impl RunStats {
    /// Between two steps: hands the settled events to `receiver` once enough
    /// of them wait, and counts the time as output.
    #[inline]
    pub(super) fn send_events(&mut self, receiver: &mut EventReceiver) -> std::io::Result<()> {
        if self.events.len() < receiver.buffer {
            return Ok(());
        }
        let settled = settled(&self.events);
        if settled == 0 {
            return Ok(());
        }
        let started = Stopwatch::start();
        let rest = self.events.split_off(settled);
        let sent = (receiver.receive)(std::mem::replace(&mut self.events, rest));
        self.timing.output_s += started.elapsed_s();
        sent
    }

    /// `send_events` as it was at the start of the step at `t0`, after the
    /// events of later steps came in (`Simulator::step_chunk`). An error
    /// leaves the events that waited then.
    #[inline]
    pub(super) fn send_events_before(
        &mut self,
        t0: f64,
        receiver: &mut EventReceiver,
    ) -> std::io::Result<()> {
        if self.events.len() < receiver.buffer {
            return Ok(());
        }
        let mut later = self.events.split_off(self.events_before(t0));
        self.send_events(receiver)?;
        self.events.append(&mut later);
        Ok(())
    }

    /// The number of kept events of the steps before the one at `t0`.
    pub(super) fn events_before(&self, t0: f64) -> usize {
        self.events.partition_point(|e| e.time_s < t0)
    }
}

pub(super) fn push_event(
    stats: &mut impl Events,
    time_s: f64,
    component: &str,
    action: SwitchAction,
) {
    let (action, interrupted_current_a) = match action {
        SwitchAction::Close => ("close", None),
        SwitchAction::Open(i) => ("open", Some(i)),
        SwitchAction::Step => ("step", None),
    };
    stats.events().push(SwitchEvent {
        time_s,
        component: component.to_string(),
        action,
        interrupted_current_a,
    });
}

/// Removes, among the events of the instant `time_s` at the end of the
/// list, those of the components `names` that undo each other: an element
/// that opened and closed again at one instant has not switched, and of one
/// that changed three times only the first change is left. With switching
/// instants within steps, the states at an instant are settled more than
/// once when the part that follows contradicts them from its start
/// (`step_split`); at a grid point they are compared once, before and after.
/// `before` and `after` are the states of the components at the instant,
/// before its first change and now (0: open, otherwise the direction of
/// conduction). A gap that conducts the other way afterwards has changed:
/// its first open and the close after it are left.
pub(super) fn cancel_reversals(
    stats: &mut impl Events,
    time_s: f64,
    names: &[&str],
    before: &[i8],
    after: &[i8],
) {
    cancel_reversals_by(stats, time_s, names.len(), |k| names[k], before, after);
}

/// `cancel_reversals` with the name of the k-th of `count` elements given
/// by `name`, without a vector of names (issue #19).
pub(super) fn cancel_reversals_by<'n>(
    stats: &mut impl Events,
    time_s: f64,
    count: usize,
    name: impl Fn(usize) -> &'n str,
    before: &[i8],
    after: &[i8],
) {
    let events = stats.events();
    let first = events
        .iter()
        .rposition(|e| e.time_s != time_s)
        .map_or(0, |k| k + 1);
    if events.len() - first < 2 {
        return;
    }
    for k in 0..count {
        let name = name(k);
        let of_name = |e: &SwitchEvent| e.component == name && e.action != "step";
        let changes = events[first..].iter().filter(|e| of_name(e)).count();
        if changes < 2 {
            continue;
        }
        // An odd number of changes is one change: the first. An even
        // number is none, or a change of direction: the first two.
        let turned = before[k] != 0 && after[k] != 0 && before[k] != after[k];
        let mut keep: usize = if changes % 2 == 1 {
            1
        } else if turned {
            2
        } else {
            0
        };
        let mut index = 0;
        events.retain(|e| {
            index += 1;
            if index <= first || !of_name(e) {
                return true;
            }
            let kept = keep > 0;
            keep = keep.saturating_sub(1);
            kept
        });
    }
}

impl RunStats {
    /// Adds `count` examinations that could not decide, the first of them
    /// `first`: the one of the earlier time, then of the lower part, so
    /// that the first of a run does not depend on the threads.
    pub(super) fn add_doubts(&mut self, count: u64, first: Option<&super::parts::Doubt>) {
        self.inconclusive += count;
        if let Some(d) = first {
            if self
                .first_inconclusive
                .as_ref()
                .is_none_or(|f| d.precedes(f))
            {
                self.first_inconclusive = Some(Box::new(d.clone()));
            }
        }
    }

    /// What `add_doubts` counted so far, to give back with `restore_doubts`
    /// where a trial is dropped.
    pub(super) fn doubts(&self) -> (u64, Option<Box<super::parts::Doubt>>) {
        (self.inconclusive, self.first_inconclusive.clone())
    }

    pub(super) fn restore_doubts(&mut self, doubts: (u64, Option<Box<super::parts::Doubt>>)) {
        (self.inconclusive, self.first_inconclusive) = doubts;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_that_undo_each_other_at_one_instant_leave_no_event() {
        let mut stats = RunStats::default();
        push_event(&mut stats, 1.0, "D1", SwitchAction::Close);
        push_event(&mut stats, 2.0, "D1", SwitchAction::Open(-0.01));
        push_event(&mut stats, 2.0, "D2", SwitchAction::Open(-0.02));
        push_event(&mut stats, 2.0, "S1", SwitchAction::Close);
        push_event(&mut stats, 2.0, "D1", SwitchAction::Close);
        push_event(&mut stats, 2.0, "D2", SwitchAction::Close);
        push_event(&mut stats, 2.0, "D2", SwitchAction::Open(-0.03));
        cancel_reversals(&mut stats, 2.0, &["D1", "D2"], &[1, 1], &[1, 0]);
        let left: Vec<(f64, &str, &str, Option<f64>)> = stats
            .events
            .iter()
            .map(|e| {
                (
                    e.time_s,
                    e.component.as_str(),
                    e.action,
                    e.interrupted_current_a,
                )
            })
            .collect();
        // D1 opened and closed: nothing. D2 opened, closed and opened: its
        // first opening. The close of D1 at another time and S1 stay.
        assert_eq!(
            left,
            [
                (1.0, "D1", "close", None),
                (2.0, "D2", "open", Some(-0.02)),
                (2.0, "S1", "close", None),
            ]
        );
        // Nothing to do when the last instant has one event.
        cancel_reversals(&mut stats, 3.0, &["D1", "D2"], &[0, 0], &[0, 0]);
        assert_eq!(stats.events.len(), 3);
    }

    #[test]
    fn a_gap_that_conducts_the_other_way_after_an_instant_keeps_an_open_and_a_close() {
        // A1 conducted forwards before the instant and backwards after it;
        // its changes at the instant: open, close (the other way), open,
        // close. A2 conducted forwards before and after: nothing.
        let mut stats = RunStats::default();
        for name in ["A1", "A2"] {
            push_event(&mut stats, 2.0, name, SwitchAction::Open(0.5));
            push_event(&mut stats, 2.0, name, SwitchAction::Close);
        }
        push_event(&mut stats, 2.0, "A1", SwitchAction::Open(-0.1));
        push_event(&mut stats, 2.0, "A1", SwitchAction::Close);
        cancel_reversals(&mut stats, 2.0, &["A1", "A2"], &[1, 1], &[-1, 1]);
        let left: Vec<(&str, &str)> = stats
            .events
            .iter()
            .map(|e| (e.component.as_str(), e.action))
            .collect();
        assert_eq!(left, [("A1", "open"), ("A1", "close")]);
        assert_eq!(stats.events[0].interrupted_current_a, Some(0.5));
    }
    /// The events left at 2 s of a run, by one of the two ways to cancel.
    fn left_after(by_names: bool, before: &[i8], after: &[i8]) -> Vec<(String, &'static str)> {
        let mut stats = RunStats::default();
        push_event(&mut stats, 1.0, "D1", SwitchAction::Close);
        for (name, action) in [
            ("D1", SwitchAction::Open(-0.01)),
            ("D2", SwitchAction::Open(-0.02)),
            ("D1", SwitchAction::Close),
            ("D2", SwitchAction::Close),
            ("D2", SwitchAction::Open(-0.03)),
            ("D3", SwitchAction::Open(0.4)),
            ("D3", SwitchAction::Close),
            ("D3", SwitchAction::Open(0.5)),
            ("D3", SwitchAction::Close),
        ] {
            push_event(&mut stats, 2.0, name, action);
        }
        // The names live in a table the diodes index, as in a part.
        let table = ["X", "D1", "Y", "D2", "D3"];
        let diodes = [1_usize, 3, 4];
        if by_names {
            let names: Vec<&str> = diodes.iter().map(|&i| table[i]).collect();
            cancel_reversals(&mut stats, 2.0, &names, before, after);
        } else {
            cancel_reversals_by(
                &mut stats,
                2.0,
                diodes.len(),
                |k| table[diodes[k]],
                before,
                after,
            );
        }
        stats
            .events
            .iter()
            .map(|e| (e.component.clone(), e.action))
            .collect()
    }

    #[test]
    fn cancelling_by_a_function_of_the_index_is_cancelling_by_a_list_of_names() {
        for (before, after) in [
            ([1, 1, 1], [1, 0, 1]),
            ([1, 1, 0], [0, 1, 0]),
            ([0, 0, 0], [0, 0, 0]),
            ([-1, 1, 1], [1, -1, -1]),
        ] {
            assert_eq!(
                left_after(true, &before, &after),
                left_after(false, &before, &after),
                "{before:?} -> {after:?}"
            );
        }
        // D1 and D3 end as they began, so their changes go; D2 keeps its
        // first opening; the close of D1 at 1 s stays.
        let left = left_after(false, &[1, 1, 1], &[1, 0, 1]);
        assert_eq!(
            left,
            [("D1".to_string(), "close"), ("D2".to_string(), "open")]
        );
    }
}
