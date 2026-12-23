//! Switching instants within a time step (`simulation.switching` =
//! "interpolated").
//!
//! The methods of the run are one-step methods: a step needs nothing of the
//! steps before it but the states (and, for the trapezoidal rule, their
//! derivatives). A step from t0 to t1 with a switching instant t* inside is
//! therefore solved as two steps of the same method, [t0, t*] and [t*, t1],
//! with the switching action between them. The solution comes back to the
//! grid point t1 without any interpolation of states, and the output stays
//! on the grid.
//!
//! Instants known before the part is solved (the time of a switch, a fault
//! or a step source; the instant at which a gate signal crosses its
//! threshold) end a part directly. Zero crossings (a diode, a contact that
//! opens at a current zero) are found on the solution of a part: every such
//! element has a zero-crossing function, the part is discarded when one of
//! them changed sign, and solved again up to the crossing.
//!
//! At every instant the logic of a grid point applies: the actions are
//! taken, then the diode states are settled with the trial solution
//! (`settle`). No part is shorter than `min_part`: an instant closer than
//! that to a grid point, or to the instant before it, is moved there.

use openkeito_model::{Corner, Method};

use super::parts::Layout;
use super::report::{cancel_reversals, push_event};
use super::stages::StepKind;
use super::{GridPoint, Matrix, RunStats, SimError, Simulator, Stages, Steady, Work};
use crate::element::{Element, SignalResponse, Stage, Tolerance};

/// Shortest part of a time step as a fraction of it, when the matrix is
/// well conditioned. The validation knows it: it checks the series
/// impedances for the stage coefficient of such a part (E139).
const MIN_PART: f64 = openkeito_model::SHORTEST_STEP_PART;
/// The largest number of corners of waveforms at which a step is divided.
const MAX_CORNERS: usize = 10;
/// In a step with more corners, a corner is sharp when its slope jumps by at
/// least this fraction of the steepest slope that the waveform has there.
const SHARP_CORNER: f64 = 0.5;
/// The largest number of changes of the inputs of timers that count from
/// instants taken in by one search for the end of a part
/// (`Simulator::next_scheduled`); a later one counts from the instant that
/// ends the part or from the grid point.
const MAX_TIMER_INSTANTS: usize = 64;
/// The fraction above which a part is never refused.
pub(super) const SAFE_PART: f64 = 0.05;
/// The largest condition estimate allowed for the matrix of a part. A part
/// that covers the fraction f of a step has the stage coefficient alpha / f;
/// conductances alpha C grow and 1/(alpha L) shrink against the blocking and
/// conducting resistances, so the condition estimate grows as 1/f at most.
/// 1e11 keeps the smallest scaled pivot 100 times above the threshold of a
/// singular matrix (1e-13) and the rounding part of the voltage thresholds
/// of the diode states (1e-14 times the estimate) at 1e-3 of the potentials
/// of an element.
pub(super) const MAX_PART_CONDITION: f64 = 1e11;

/// Where the zero-crossing functions are evaluated.
#[derive(Debug, Clone, Copy)]
pub(super) enum At {
    /// The start of a part (the solution there).
    Start,
    /// After the first of two stages.
    Stage,
    /// The end of the part.
    End,
}

/// The zero-crossing functions of the elements (`Element::event_functions`)
/// and their values in the part of a step being solved.
#[derive(Debug, Default)]
pub(super) struct Crossings {
    /// Element, index of its first function, number of its functions.
    owners: Vec<(usize, usize, usize)>,
    /// Element and index within the element, per function.
    functions: Vec<(usize, usize)>,
    /// [value, threshold] per function.
    start: Vec<[f64; 2]>,
    stage: Vec<[f64; 2]>,
    end: Vec<[f64; 2]>,
    /// `start` holds the values at the end of the part solved last, which
    /// are those at the start of the next part unless an action follows.
    pub start_valid: bool,
    /// True when at least one owner watches for zero crossings
    /// unconditionally throughout the run (`Element::always_watching_events`).
    always_watching: bool,
    /// True when at least one owner watches for zero crossings conditionally
    /// (`!Element::always_watching_events`).
    has_conditional: bool,
}

/// The rounding of a time `t` within a run with step `h`.
pub(super) fn time_tolerance(h: f64, t: f64) -> f64 {
    (1e-9 * h).max(4.0 * f64::EPSILON * t)
}

/// `Simulator::min_part` from the largest condition estimate of the matrix
/// of the regular stages and the step `h`.
pub(super) fn shortest_part(regular_condition: f64, h: f64, t: f64) -> f64 {
    let fraction = (regular_condition / MAX_PART_CONDITION).clamp(MIN_PART, SAFE_PART);
    (fraction * h).max(time_tolerance(h, t))
}

/// The fraction of a part at which a zero-crossing function, positive while
/// the state holds, crossed zero, given that its value `end` at the end of
/// the part contradicts the state. `start` is its value at the start of the
/// part when that is known, `stage` the fraction and the value after the
/// first of two stages. Linear interpolation between neighbouring values;
/// without a start value, the line through the stage value and the end
/// value is followed back. 0 means the state did not hold from the start.
/// With one stage and no start value nothing places the crossing; it is
/// left to the end of the part (1).
fn crossing(start: Option<f64>, stage: Option<(f64, f64)>, end: f64) -> f64 {
    let start = start.filter(|g| g.is_finite());
    match stage.filter(|s| s.1.is_finite()) {
        Some((phi, mid)) => {
            if mid > 0.0 {
                phi + (1.0 - phi) * mid / (mid - end)
            } else {
                match start {
                    Some(g0) if g0 > 0.0 => phi * g0 / (g0 - mid),
                    Some(_) => 0.0,
                    None if end < mid => (phi + (1.0 - phi) * mid / (mid - end)).max(0.0),
                    None => 0.0,
                }
            }
        }
        None => match start {
            Some(g0) if g0 > 0.0 => g0 / (g0 - end),
            Some(_) => 0.0,
            None => 1.0,
        },
    }
}

impl Crossings {
    pub fn of(elements: &[Box<dyn Element>]) -> Crossings {
        Crossings::of_some(elements, 0..elements.len())
    }

    /// The functions of the elements `which` (numbered among `elements`).
    pub fn of_some(elements: &[Box<dyn Element>], which: impl Iterator<Item = usize>) -> Crossings {
        let mut c = Crossings::default();
        for i in which {
            let e = &elements[i];
            let n = e.event_count();
            if n > 0 {
                if e.always_watching_events() {
                    c.always_watching = true;
                } else {
                    c.has_conditional = true;
                }
                c.owners.push((i, c.functions.len(), n));
                c.functions.extend((0..n).map(|k| (i, k)));
            }
        }
        let n = c.functions.len();
        c.start = vec![[f64::INFINITY, 0.0]; n];
        c.stage = c.start.clone();
        c.end = c.start.clone();
        c
    }

    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    /// True when at least one owner watches for zero crossings unconditionally
    /// throughout the run.
    pub fn always_watching(&self) -> bool {
        self.always_watching
    }

    #[cfg(test)]
    pub(super) fn force_always_watching(&mut self) {
        self.always_watching = !self.functions.is_empty();
    }

    /// True when at least one owner currently watches for a zero crossing.
    pub fn any_watching(&self, elements: &[Box<dyn Element>]) -> bool {
        self.always_watching
            || self
                .owners
                .iter()
                .any(|&(i, _, _)| elements[i].watching_events())
    }

    /// `any_watching` on the element slice of a part starting at `first`.
    pub fn any_watching_part(&self, elements: &[Box<dyn Element>], first: usize) -> bool {
        self.always_watching
            || self
                .owners
                .iter()
                .any(|&(i, _, _)| elements[i - first].watching_events())
    }

    /// Invalidates `start_valid` if any conditionally watching owner became
    /// active while its cached `start` values are still infinity (for example,
    /// when a switch or fault is armed without changing the circuit state).
    pub fn invalidate_if_newly_watching(&mut self, elements: &[Box<dyn Element>]) {
        if !self.start_valid || !self.has_conditional {
            return;
        }
        for &(i, first, n) in &self.owners {
            let e = &elements[i];
            if !e.always_watching_events()
                && e.watching_events()
                && self.start[first..first + n]
                    .iter()
                    .all(|g| !g[0].is_finite())
            {
                self.start_valid = false;
                return;
            }
        }
    }

    /// `invalidate_if_newly_watching` on the element slice of a part starting
    /// at `first_el`.
    pub fn invalidate_if_newly_watching_part(
        &mut self,
        elements: &[Box<dyn Element>],
        first_el: usize,
    ) {
        if !self.start_valid || !self.has_conditional {
            return;
        }
        for &(i, first, n) in &self.owners {
            let e = &elements[i - first_el];
            if !e.always_watching_events()
                && e.watching_events()
                && self.start[first..first + n]
                    .iter()
                    .all(|g| !g[0].is_finite())
            {
                self.start_valid = false;
                return;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.functions.len()
    }

    /// The part just evaluated at its end was solved to that end: its end
    /// values are the start values of the part that follows.
    pub fn accept(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        self.start_valid = true;
    }

    /// Element and index within the element of function `n`.
    pub fn function(&self, n: usize) -> (usize, usize) {
        self.functions[n]
    }

    /// Evaluates every function in the solution `x`. The thresholds are
    /// only needed at the end of a part.
    pub fn evaluate(
        &mut self,
        elements: &[Box<dyn Element>],
        layout: &Layout,
        x: &[f64],
        tol: Option<&Tolerance>,
        at: At,
    ) {
        let zero = Tolerance {
            voltage: 0.0,
            current: 0.0,
            rounding: 0.0,
        };
        let tol = tol.unwrap_or(&zero);
        let g = match at {
            At::Start => &mut self.start,
            At::Stage => &mut self.stage,
            At::End => &mut self.end,
        };
        for &(i, first, n) in &self.owners {
            layout.with(i, x, |x| {
                elements[i].event_functions(x, tol, &mut g[first..first + n])
            });
        }
    }

    /// `evaluate` for functions whose elements all lie in one part:
    /// `elements` are those of the part, the first of them element `first`
    /// of the circuit, and `x` its solution.
    pub fn evaluate_part(
        &mut self,
        elements: &[Box<dyn Element>],
        first: usize,
        x: &[f64],
        tol: Option<&Tolerance>,
        at: At,
    ) {
        let zero = Tolerance {
            voltage: 0.0,
            current: 0.0,
            rounding: 0.0,
        };
        let tol = tol.unwrap_or(&zero);
        let g = match at {
            At::Start => &mut self.start,
            At::Stage => &mut self.stage,
            At::End => &mut self.end,
        };
        for &(i, first_function, n) in &self.owners {
            elements[i - first].event_functions(x, tol, &mut g[first_function..first_function + n]);
        }
    }

    /// The functions whose value at the end of the part contradicts the
    /// state, each with the fraction of the part at which it crossed zero.
    pub fn locate(
        &self,
        start_known: bool,
        stage_fraction: Option<f64>,
        out: &mut Vec<(usize, f64)>,
    ) {
        for (n, end) in self.end.iter().enumerate() {
            if end[0] < -end[1] {
                let start = start_known.then(|| self.start[n][0]);
                let stage = stage_fraction.map(|phi| (phi, self.stage[n][0]));
                out.push((n, crossing(start, stage, end[0]).clamp(0.0, 1.0)));
            }
        }
    }
}

/// The times, in ascending order, at which a part of a time step ends without
/// a look at the solution: the actions of the elements, and the corners of
/// waveforms in the steps of length `h` that hold at most `MAX_CORNERS` of
/// them. In a step with more (a table finer than the steps) the stages take
/// the waveform at their own times, as with switching at grid points: every
/// corner would cost a factorization, and all of them together would reach
/// the limit of instants, which is there for elements that keep switching.
/// Only the sharp corners divide such a step, where the waveform starts to
/// move or turns at a peak: a fine table is smooth between them, and the
/// stages follow it as they follow a function.
pub(super) fn scheduled_times(elements: &[Box<dyn Element>], h: f64) -> Vec<f64> {
    let step_of = |t: f64| (t / h).floor();
    let instants = |mut corners: Vec<f64>| {
        corners.sort_by(f64::total_cmp);
        // The corners of several sources at one time are one instant.
        corners.dedup_by(|b, a| *b - *a <= MIN_PART * h);
        // No part ends this close to a grid point.
        corners.retain(|t| {
            let x = t / h;
            (x - x.round()).abs() > MIN_PART
        });
        corners
    };
    let mut times: Vec<f64> = elements.iter().flat_map(|e| e.action_times()).collect();
    let corners: Vec<Vec<Corner>> = elements
        .iter()
        .map(|e| e.corners())
        .filter(|c| !c.is_empty())
        .collect();
    let mut full = Vec::new();
    let all = instants(corners.iter().flatten().map(|c| c.time_s).collect());
    for step in all.chunk_by(|a, b| step_of(*a) == step_of(*b)) {
        if step.len() <= MAX_CORNERS {
            times.extend(step);
        } else {
            full.push(step_of(step[0]));
        }
    }
    if !full.is_empty() {
        let mut sharp = Vec::new();
        for waveform in &corners {
            for step in waveform.chunk_by(|a, b| step_of(a.time_s) == step_of(b.time_s)) {
                let k = step_of(step[0].time_s);
                if full.binary_search_by(|f| f.total_cmp(&k)).is_err() {
                    continue;
                }
                let steepest = step
                    .iter()
                    .fold(0.0_f64, |m, c| m.max(c.before.abs()).max(c.after.abs()));
                let jumps = step.iter().filter(|c| {
                    let jump = (c.after - c.before).abs();
                    jump > 0.0 && jump >= SHARP_CORNER * steepest
                });
                sharp.extend(jumps.map(|c| c.time_s));
            }
        }
        for step in instants(sharp).chunk_by(|a, b| step_of(*a) == step_of(*b)) {
            if step.len() <= MAX_CORNERS {
                times.extend(step);
            }
        }
    }
    times.sort_by(f64::total_cmp);
    times
}

/// A switching instant that is known before a part is solved.
pub(super) struct Scheduled {
    /// The instant; the start of the part when it lies within `min_part`
    /// after it.
    pub at: f64,
    /// The time at which a gate signal has crossed its threshold, when that
    /// is (one of) the reasons.
    pub gate: Option<f64>,
}

impl Simulator {
    /// True when switching instants are placed within time steps.
    pub(super) fn places_instants(&self) -> bool {
        self.switching == openkeito_model::Switching::Interpolated
    }

    /// The shortest part of a time step, in seconds, at time `t`: 1e-6 of
    /// the step, more when the matrix of the regular stages is badly
    /// conditioned (so that the estimate for the part stays below
    /// `MAX_PART_CONDITION`; never more than 5 % of the step), and not less
    /// than the rounding of the time itself.
    pub(super) fn min_part(&self, t: f64) -> f64 {
        shortest_part(self.regular_condition.get(), self.h, t)
    }

    /// Largest number of switching instants placed within one time step.
    /// Beyond it the states stay as they are until the grid point, where the
    /// rules of switching at grid points take over: the step always ends.
    pub(super) fn instant_limit(&self) -> u64 {
        20 + 2 * (self.two_state.len() + self.crossings.len()) as u64
    }

    /// True when an element would switch on the control signals previewed
    /// at time `t`.
    fn would_switch_at(&self, t: f64, w: &mut Work) -> bool {
        self.controls
            .preview_with_overrides(t, &mut w.preview, &w.overrides);
        self.signal_readers
            .iter()
            .any(|&i| self.elements[i].would_switch(&w.preview))
    }

    /// True when the input of a timer that counts from instants, in the
    /// control signals previewed at time `t`, differs from its state.
    fn timer_input_changed(&self, t: f64, w: &mut Work) -> bool {
        self.controls
            .preview_with_overrides(t, &mut w.preview, &w.overrides);
        self.controls.instant_pending(&w.preview)
    }

    /// The earliest switching instant after `ta` that is known before the
    /// part from `ta` is solved and leaves at least `min_part` up to the
    /// grid point `t1`: a time at which an element acts on its own, or the
    /// instant from which an element would switch on the previewed control
    /// signals (found by bisection, to 2^-40 of the step). The signals are
    /// previewed at the end of the part and, when no element would switch
    /// there, at the vertices of the carriers within it: a pulse that
    /// begins and ends within the part is widest at a vertex. Later
    /// instants are left to the grid point.
    ///
    /// On the way, an input of a timer that counts from instants that
    /// changes before the first switching, at an instant where no element
    /// switches, is found by the same bisection and taken in by the timers
    /// there (`Controls::take_instant`); no part ends at it. A part that is
    /// discarded for a zero crossing gives these instants back
    /// (`Controls::rewind`).
    pub(super) fn next_scheduled(
        &mut self,
        ta: f64,
        t1: f64,
        min_part: f64,
        w: &mut Work,
    ) -> Option<Scheduled> {
        // Times up to ta + min_part were taken by `pre_step` at ta.
        while self
            .action_times
            .get(self.next_action)
            .is_some_and(|&t| t <= ta + min_part)
        {
            self.next_action += 1;
        }
        let mut at = self
            .action_times
            .get(self.next_action)
            .copied()
            .filter(|&t| t < t1 - min_part);
        let mut gate = None;
        if !self.signal_readers.is_empty() && !self.controls.is_empty() {
            let timers = self.controls.has_instant_timers();
            // Where the search starts: `ta`, then the last instant at which
            // a timer that counts from instants took in a change of its
            // input (nothing switches before it).
            let mut from = ta;
            let mut taken = 0;
            loop {
                let mut end = at.unwrap_or(t1);
                let mut switches = self.would_switch_at(end, w);
                if !switches && self.controls.has_vertices() {
                    self.controls.vertices(from, end, &mut w.vertices);
                    for k in 0..w.vertices.len() {
                        let v = w.vertices[k];
                        if self.would_switch_at(v, w) {
                            end = v;
                            switches = true;
                            break;
                        }
                    }
                }
                let (mut lo, mut hi) = (from, end);
                if switches {
                    for _ in 0..40 {
                        let mid = 0.5 * (lo + hi);
                        if self.would_switch_at(mid, w) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                }
                // The input of a timer that counts from instants changed
                // before the first switching (or within the part, when
                // nothing switches) at an instant where no element switches:
                // the timers take that instant in, and the search starts
                // again from it with their new states (the delay that
                // starts there runs out at a vertex). An input that changes
                // with a switching is taken in by `act`.
                if timers && taken < MAX_TIMER_INSTANTS {
                    let probe = if switches { lo } else { end };
                    if probe > from && self.timer_input_changed(probe, w) {
                        let (mut a, mut b) = (from, probe);
                        for _ in 0..40 {
                            let mid = 0.5 * (a + b);
                            if self.timer_input_changed(mid, w) {
                                b = mid;
                            } else {
                                a = mid;
                            }
                        }
                        self.controls
                            .preview_with_overrides(b, &mut w.preview, &w.overrides);
                        self.controls.take_instant(b, &w.preview);
                        from = b;
                        taken += 1;
                        continue;
                    }
                }
                if switches && hi < t1 - min_part {
                    gate = Some(hi);
                    at = Some(if hi <= ta + min_part { ta } else { hi });
                }
                break;
            }
        }
        at.map(|at| Scheduled { at, gate })
    }

    /// Computes what the elements need for the stage coefficient `alpha`
    /// when it is not one of `stages`.
    pub(super) fn use_alpha(&mut self, alpha: f64, stages: &Stages) -> Result<(), SimError> {
        if stages.alphas().contains(&alpha) {
            return Ok(());
        }
        for k in 0..self.elements.len() {
            let made = self.made(k);
            let e = &mut self.elements[made];
            e.prepare_alpha(alpha)
                .map_err(|detail| SimError::IllConditioned {
                    component: e.name().to_string(),
                    detail,
                })?;
        }
        Ok(())
    }

    /// Makes `matrix` hold the factors for `alpha` and the present states;
    /// `dirty` says that a state changed since the last factorization.
    pub(super) fn set_matrix(
        &mut self,
        matrix: &mut Matrix,
        alpha: f64,
        dirty: bool,
        t: f64,
        stages: &Stages,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        if dirty || matrix.alpha != alpha {
            self.use_alpha(alpha, stages)?;
            self.refresh(&mut matrix.lu, alpha, t, stats)?;
            matrix.alpha = alpha;
        }
        Ok(())
    }

    /// The switching actions at an instant `t` within a step, to which the
    /// circuit has been brought: the zero crossings found at fractions up
    /// to `theta_max` of the part just solved, the actions of
    /// time-controlled elements due at `t`, and the elements that switch on
    /// the control signals previewed at `gate`. The diode states are then
    /// settled with `probe`, as at a grid point.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn act(
        &mut self,
        t: f64,
        t1: f64,
        theta_max: Option<f64>,
        gate: Option<f64>,
        probe: &Stage,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        stats: &mut RunStats,
    ) -> Result<GridPoint, SimError> {
        self.set_time(t);
        let start = self.diode_states();
        let start_current = self.diode_currents();
        if w.instant_time != t {
            w.instant_time = t;
            w.instant_states.clone_from(&start);
        }
        let mut changed = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.acted.fill(false);
        let mut reversed = Vec::new();
        if let Some(max) = theta_max {
            for n in 0..self.located.len() {
                let (function, theta) = self.located[n];
                if theta <= max {
                    let (i, k) = self.crossings.function(function);
                    let is_diode = if let Some(d) = self.diodes.iter().position(|&d| d == i) {
                        if start[d] != 0 {
                            reversed.push(d);
                        }
                        changed = true;
                        true
                    } else {
                        false
                    };
                    let before = w.actions.len();
                    self.elements[i].take_event(k, &mut w.actions);
                    if is_diode || w.actions.len() > before {
                        self.touch(i);
                    }
                }
            }
        }
        self.located.clear();
        let tol = self.min_part(t);
        changed |= self.pre_step(t, tol, &mut w.actions);
        for (name, action) in w.actions.drain(..) {
            changed = true;
            push_event(stats, t, &name, action);
        }
        if let Some(tg) = gate {
            self.controls
                .preview_with_overrides(tg, &mut w.preview, &w.overrides);
            for n in 0..self.signal_readers.len() {
                let i = self.signal_readers[n];
                let e = &mut self.elements[i];
                // Only the elements that switch read the previewed signals:
                // an element that takes a value from its signals (a
                // controlled source) reads them at grid points only.
                if !e.would_switch(&w.preview) {
                    continue;
                }
                match e.read_signals(&w.preview) {
                    SignalResponse::Switched(action) => {
                        changed = true;
                        let name = e.name().to_string();
                        push_event(stats, t, &name, action);
                        self.touch(i);
                    }
                    // The diode states are settled below.
                    SignalResponse::Fired => {
                        changed = true;
                        self.acted_in(i);
                    }
                    // A thyristor that its gate starts or stops firing
                    // changes its zero-crossing function: the value at the
                    // start of the next part is taken again.
                    SignalResponse::ValueChanged => self.crossings.start_valid = false,
                    // Not reached: an element whose value changes its stamp
                    // does not switch (`would_switch`), so it reads its
                    // signals at grid points only.
                    SignalResponse::Restamped => {
                        self.crossings.start_valid = false;
                        self.touch(i);
                    }
                    SignalResponse::Unchanged => {}
                }
            }
            // The latches keep what set them at this instant.
            self.controls.accept(tg, &w.preview);
        }
        let mut out = GridPoint {
            changed,
            ..GridPoint::default()
        };
        if changed {
            self.crossings.start_valid = false;
            stats.instants_within_steps += 1;
            self.after_action_all();
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        } else {
            self.crossings.invalidate_if_newly_watching(&self.elements);
        }
        if changed && !self.diodes.is_empty() {
            self.use_alpha(probe.alpha, stages)?;
            if self.stage_history {
                // The trial solution lies in the rest of the step.
                for e in self.elements.iter_mut() {
                    e.begin_part(t, t1, true);
                }
            }
            self.settle(&mut matrix.lu, probe, t, w, stats)?;
            matrix.alpha = probe.alpha;
            out.fresh = true;
            self.diode_events(t, &start, &start_current, stats);
            let now = self.diode_states();
            out.opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            // A diode that was opened at this instant and whose state the
            // part after it contradicted from its start is closed here, at
            // the same instant (or the other way round): it has not
            // switched, and the two events are taken back.
            let names: Vec<&str> = self
                .diodes
                .iter()
                .map(|&i| self.elements[i].name())
                .collect();
            cancel_reversals(stats, t, &names, &w.instant_states, &now);
        }
        Ok(out)
    }

    /// The stages of the part from `t` that follows what happened at its
    /// start.
    pub(super) fn kind_after(&self, t: f64, after_action: bool, opened_at_zero: bool) -> StepKind {
        // See `step`: backward Euler after a diode cut a current under
        // 2S-DIRK, and after a gap sparked over (`damping`).
        if (opened_at_zero && self.method == Method::TwoStageDirk) || self.damping(t) {
            StepKind::HalfSteps
        } else if after_action {
            StepKind::AfterEvent
        } else {
            StepKind::Regular
        }
    }

    /// One time step with switching instants within it: the actions at the
    /// grid point, then the parts between the instants up to the next grid
    /// point, and the controls there.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_split<C: super::ControllerHook>(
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
        let min_part = self.min_part(t1);
        // The trial solution that settles the diode states at the start of
        // the part [t, t1]. Its interval is not made shorter than a part
        // that is always allowed.
        let probe_at = |t: f64| {
            if t == t0 {
                stages.probe
            } else {
                stages.probe_of_part(((t1 - t) / h).max(SAFE_PART))
            }
        };
        // What the part to be solved next follows: an action at its start
        // (then `w.x` is not the solution there).
        let mut after_action = at.changed;
        let mut opened_at_zero = at.opened_at_zero;
        // A state changed since `matrix.lu` was computed.
        let mut dirty = at.changed && !at.fresh;
        let limit = self.instant_limit();
        let mut instants = 0;
        let mut ta = t0;
        let mut split = false;
        loop {
            let placing = instants < limit;
            let mut te = t1;
            let mut gate = None;
            if placing {
                if let Some(s) = self.next_scheduled(ta, t1, min_part, w) {
                    if s.at <= ta {
                        let probe = probe_at(ta);
                        let r = self.act(
                            ta, t1, None, s.gate, &probe, stages, matrix, w, steady, stats,
                        )?;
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
                stats.instant_limit_steps += 1;
                instants += 1;
            }
            let whole = ta == t0 && te == t1;
            let length = te - ta;
            let kind = self.kind_after(ta, after_action, opened_at_zero);
            let part = stages.part(kind, if whole { 1.0 } else { length / h });
            if !whole {
                split = true;
            }
            if !whole || (self.stage_history && instants > 0) {
                for e in self.elements.iter_mut() {
                    e.begin_part(ta, te, te == t1);
                }
            }
            self.set_matrix(matrix, part.alpha(), dirty, ta, stages, stats)?;
            dirty = false;
            let locate = placing && self.crossings.any_watching(&self.elements);
            let stages_now = part.stages();
            // A stage before the last one that commits changes what the
            // part starts from.
            let save = locate
                && (self.stage_history
                    || stages_now[..stages_now.len() - 1].iter().any(|s| s.commit));
            if save {
                for e in self.elements.iter_mut() {
                    e.save();
                }
            }
            // A crossing later than this is taken at the end of the part.
            let stop = 1.0 - min_part / length;
            let found = if whole
                && kind == StepKind::Regular
                && !locate
                && self.plain
                && !self.layout.is_whole()
            {
                // A whole step without an action at its start and without
                // zero crossings to look for: the parts on their own.
                self.crossings.start_valid = false;
                let t2 = (step + 2) as f64 * h;
                self.plain_step(&mut matrix.lu, stages_now, ta, te, t2, w, stats)?;
                None
            } else {
                self.attempt_located(
                    &mut matrix.lu,
                    stages_now,
                    ta,
                    te,
                    locate,
                    !after_action,
                    Some(stop),
                    w,
                    stats,
                )?
            };
            match found {
                Some(theta) if theta < stop => {
                    // The part is discarded and solved again up to the
                    // crossing.
                    if save {
                        for e in self.elements.iter_mut() {
                            e.restore();
                        }
                    }
                    let mut t_star = ta;
                    if theta * length > min_part {
                        t_star = ta + theta * length;
                    }
                    // The timers forget the changes of their inputs that
                    // they took in after the crossing: the search from it
                    // finds them again.
                    self.controls.rewind(t_star);
                    if t_star > ta {
                        split = true;
                        let first = stages.part(kind, (t_star - ta) / h);
                        for e in self.elements.iter_mut() {
                            e.begin_part(ta, t_star, false);
                        }
                        self.set_matrix(matrix, first.alpha(), false, ta, stages, stats)?;
                        self.attempt_located(
                            &mut matrix.lu,
                            first.stages(),
                            ta,
                            t_star,
                            false,
                            false,
                            None,
                            w,
                            stats,
                        )?;
                        after_action = false;
                        opened_at_zero = false;
                    }
                    let theta_max = theta + min_part / length;
                    let probe = probe_at(t_star);
                    let r = self.act(
                        t_star,
                        t1,
                        Some(theta_max),
                        None,
                        &probe,
                        stages,
                        matrix,
                        w,
                        steady,
                        stats,
                    )?;
                    instants += 1;
                    after_action |= r.changed;
                    opened_at_zero |= r.opened_at_zero;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    ta = t_star;
                }
                _ => {
                    // The part is solved. Crossings near its end are left
                    // to the grid point, or taken with the instant that
                    // ends the part.
                    if te == t1 {
                        break;
                    }
                    let probe = probe_at(te);
                    let r = self.act(
                        te,
                        t1,
                        found.map(|_| 1.0),
                        gate,
                        &probe,
                        stages,
                        matrix,
                        w,
                        steady,
                        stats,
                    )?;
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
        self.end_of_step(t1, split, call_controller, w, steady, controller, stats)
    }
}

#[cfg(test)]
mod tests {
    use super::crossing;

    #[test]
    fn a_crossing_is_placed_between_the_values_around_it() {
        // One stage: between the start and the end.
        assert_eq!(crossing(Some(1.0), None, -1.0), 0.5);
        assert_eq!(crossing(Some(-0.1), None, -1.0), 0.0);
        // Without a start value nothing places it.
        assert_eq!(crossing(None, None, -1.0), 1.0);
        // Two stages (the first at 0.3): after the stage,
        assert!((crossing(Some(5.0), Some((0.3, 1.0)), -1.0) - 0.65).abs() < 1e-15);
        // before it,
        assert!((crossing(Some(1.0), Some((0.3, -1.0)), -3.0) - 0.15).abs() < 1e-15);
        // and before it without a start value: the line through the stage
        // (0.3, -1) and the end (1, -8) crosses zero at 0.2.
        assert!((crossing(None, Some((0.3, -1.0)), -8.0) - 0.2).abs() < 1e-15);
        // A line that would cross before the start: the state never held.
        assert_eq!(crossing(None, Some((0.3, -1.0)), -1.5), 0.0);
        // A function that was not armed at the start (infinity) counts as
        // unknown there.
        assert!((crossing(Some(f64::INFINITY), Some((0.5, 1.0)), -1.0) - 0.75).abs() < 1e-15);
    }
}
