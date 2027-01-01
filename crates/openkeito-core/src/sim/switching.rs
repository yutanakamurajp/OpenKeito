//! The states of diodes, thyristors and controlled switches: thresholds, the solution
//! that settles the diode states after a switching action, and their events.

use super::parts::{
    measured_rounding, peak_magnitudes, Counts, Entry, Part, PartLu, PartRun, WentOn,
};
use super::report::push_event;
use super::segments::{moved_by_refusal, refused, return_segments, segments_of};
use super::split::shortest_trial;
use super::stages::{Damping, Stages};
use super::{DampWatch, Lu, RunStats, SimError, Simulator, Work};
use crate::element::{Element, SignalResponse, Stage, SwitchAction, Tolerance};

/// The thresholds of the diode states from the largest voltage `v` and
/// current `i` of the solution, the `peaks` of the run so far and the
/// condition estimate of the factors (`Simulator::tolerance`).
///
/// The condition estimate enters only the rounding part of the voltage
/// thresholds. An ill-conditioned matrix here comes from a part whose common
/// potential is held only weakly (stray capacitances, ADR 0011 and 0012):
/// its rounding lies in that potential, not in the currents through the
/// diodes, so the current threshold stays 1e-6 of the largest current
/// (ADR 0013).
pub(super) fn tolerance_of(v: f64, i: f64, peaks: (f64, f64), condition: f64) -> Tolerance {
    let rounding = 1e-14 * condition;
    Tolerance {
        voltage: (1e-6 * v.max(peaks.0)).max(1e-12),
        current: (1e-6 * i.max(peaks.1)).max(1e-12),
        rounding: if rounding > 1e-6 { rounding } else { 0.0 },
    }
}

/// True when only the rounding part of the voltage threshold (`tol.rounding`)
/// keeps the element in its state.
fn held_by_rounding(e: &dyn Element, x: &[f64], tol: &Tolerance) -> bool {
    let narrow = Tolerance {
        rounding: 0.0,
        ..*tol
    };
    !e.inconsistent(x, tol) && e.inconsistent(x, &narrow)
}

/// The rounding measured (`measured_rounding`) of those of the elements `states`
/// (diodes, thyristors and gaps, by their numbers in the circuit) of a part that
/// the rounding part of `wide` alone keeps in their states; 0 where there are
/// none, and that of `wide` where it cannot be measured. `boundary` gives the
/// entries of the links in the matrix for a stage coefficient, `b` and `x` are
/// those of the part.
pub(super) fn rounding_of_held<'a>(
    part: &Part,
    lu: &PartLu,
    elements: &[Box<dyn Element>],
    states: &[usize],
    boundary: impl Fn(f64) -> Option<&'a [Entry]>,
    (b, x): (&[f64], &[f64]),
    wide: &Tolerance,
) -> f64 {
    let own = states.iter().filter(|e| part.elements.contains(e));
    let held: Vec<usize> = own
        .map(|e| e - part.elements.start)
        .filter(|&e| held_by_rounding(elements[e].as_ref(), x, wide))
        .collect();
    if held.is_empty() {
        return 0.0;
    }
    let measured = lu.of_solution().and_then(|of| {
        let boundary = boundary(of.1)?;
        Some(measured_rounding(of, elements, boundary, b, x, &held))
    });
    measured.unwrap_or(wide.rounding)
}

/// `wide` with the measured rounding of the elements that it held (0: it held
/// none), where that is smaller.
pub(super) fn narrowed(wide: Tolerance, measured: f64) -> Tolerance {
    if measured > 0.0 && measured < wide.rounding {
        Tolerance {
            rounding: measured,
            ..wide
        }
    } else {
        wide
    }
}

/// What the settling of the diode states knows of the instant it is at (ADR
/// 0016). An instant can be settled several times: a part that is
/// contradicted from its very start is discarded, and the actions are taken
/// again at the same instant.
#[derive(Debug, Default)]
pub(super) struct SameInstant {
    /// The actions follow a part that was discarded at its very start.
    pub again: bool,
    /// Something acted at which a voltage can jump: an element at its time or
    /// on its signal, or a gap that sparked over. A zero crossing alone does not
    /// count.
    pub jumps: bool,
    /// A gap beyond its sparkover voltage in the solution at the grid point
    /// itself had to wait for another element that acts there. The sources can
    /// have fallen again by the end of the trial step, so those at the instant
    /// decide.
    pub left: bool,
    /// The diodes whose state the solution at the instant itself decided, and
    /// the gaps that sparked over in a shorter trial step (`ask_open_gaps`):
    /// `settle` does not change them until time moves on, also where that
    /// solution contradicts them: releasing them brings the repeated
    /// actions back. Empty when there are none.
    pinned: Vec<bool>,
    /// The diodes that `settle` lets wait, with their reverse voltages.
    pub waiting: Vec<(usize, f64)>,
    /// The factors that `settle` left are not those of the states it left.
    pub stale: bool,
}

/// What `settle_with` found when it first saw diodes forward only once the capacitance
/// beside them is charged: they wait. The others are judged as if they had closed, for
/// without them the trial solution runs on beyond the voltage at which they take over.
pub(super) struct Waits {
    /// The states then.
    pub states: Vec<i8>,
    /// The other contradicted diodes.
    pub others: Vec<usize>,
    /// The diodes that wait, with their reverse voltages.
    pub diodes: Vec<(usize, f64)>,
}

impl Waits {
    /// `diodes` wait among the contradicted ones `bad`, in which nothing is left when
    /// there is no other: then `states` hold.
    pub fn of(states: Vec<i8>, bad: &mut Vec<usize>, diodes: Vec<(usize, f64)>) -> Waits {
        let mut others = bad.clone();
        others.retain(|k| diodes.iter().all(|d| d.0 != *k));
        if others.is_empty() {
            bad.clear();
        }
        Waits {
            states,
            others,
            diodes,
        }
    }

    /// The states at the instant, from those `settled` with the waiting diodes closed: a
    /// diode has changed when both solutions say so. What changed only because a waiting
    /// one conducts has not happened yet.
    pub fn at_instant(&self, settled: &[i8]) -> Vec<i8> {
        let mut states = self.states.clone();
        for &k in &self.others {
            states[k] = settled[k];
        }
        states
    }
}

/// The part of the time step below which the charge of a capacitance beside a diode is
/// not waited for: what the coil loses then is that share of the loss of a whole step.
pub(super) const WAIT: f64 = 1e-3;

/// Whether a diode waits after an action at `t` (#539): not at t = 0, nor where the shortest
/// part `min_part` is longer than the shortest charge that is waited for, for among parts
/// so long the end of a charge cannot be placed.
pub(super) fn may_wait(h: f64, min_part: f64, t: f64) -> bool {
    t > 0.0 && min_part <= WAIT * h
}

/// The reverse voltage of the blocking diode `d` at the start of the trial step `trial`,
/// at whose end `x` shows it forward: before the capacitors of its `snubber` have moved, with
/// the current at the end. `None` where the diode is forward at once, or after less than
/// `WAIT` of the time step `h`.
pub(super) fn reverse_at_start<'a>(
    d: &dyn Element,
    snubber: &[(usize, bool)],
    element: impl Fn(usize) -> &'a dyn Element,
    trial: &Stage,
    h: f64,
    x: &[f64],
) -> Option<f64> {
    if snubber.is_empty() || d.conducting() != Some(false) {
        return None;
    }
    let end = d.gap_voltage(x);
    let mut reverse = -end;
    for &(c, first) in snubber {
        let sign = if first { 1.0 } else { -1.0 };
        element(c).states(trial, x, &mut |s| reverse += sign * (s.end - s.start));
    }
    let share = reverse / (reverse + end);
    (reverse > 0.0 && share / trial.alpha > WAIT * h).then_some(reverse)
}

impl SameInstant {
    /// Keeps the state of diode `k` of `n` for the rest of the instant.
    pub fn pin(&mut self, k: usize, n: usize) {
        self.pinned.resize(n, false);
        self.pinned[k] = true;
    }

    pub fn is_pinned(&self, k: usize) -> bool {
        self.pinned.get(k).is_some_and(|&p| p)
    }

    /// Time moves on: the next actions are at another instant.
    pub fn moves_on(&mut self) {
        self.again = false;
        self.left = false;
        self.pinned.clear();
    }
}

/// The trial stage from `t` with the sources read at the fraction `place` of
/// its interval, and the time of the sources. The matrix is the same for
/// every place. At 0 the delayed waves of the lines are read just after `t`.
pub(super) fn trial_at(probe: &Stage, t: f64, place: f64) -> (Stage, f64) {
    if place == 1.0 {
        return (*probe, t + 1.0 / probe.alpha);
    }
    let stage = Stage {
        time_fraction: probe.time_fraction * place.max(1e-9),
        ..*probe
    };
    (stage, t + place / probe.alpha)
}

/// By how much `ask_open_gaps` shortens the trial stage at a time. Any
/// factor above 1 finds the same sparkovers but those close to the sparkover
/// voltage; a smaller one takes more factorizations.
pub(super) const SHORTER: f64 = 4.0;

/// The next trial stage of `ask_open_gaps` after `trial`; `None` when
/// it would be shorter than `shortest`.
pub(super) fn shorter_trial(trial: &Stage, shortest: f64) -> Option<Stage> {
    let alpha = trial.alpha * SHORTER;
    (alpha * shortest <= 1.0).then_some(Stage {
        alpha,
        time_fraction: trial.time_fraction / SHORTER,
        ..*trial
    })
}

/// Leaves in `bad`, the contradicted elements, those that change now. A gap
/// that sparked over conducts on, also when the voltage that sparked it over
/// was that of states which do not hold; the state of any other element
/// follows from the solution. So the open gaps come last (a diode that clamps
/// the voltage does so before a gap is asked, #359), and of them only the one
/// reached first (`Element::sparkover_instant`): it takes the voltage off those
/// beside it. Gaps reached together, but for rounding, spark over together.
/// Returns true when a gap has to wait.
pub(super) fn gaps_last(bad: &mut Vec<usize>, instant: impl Fn(usize) -> Option<f64>) -> bool {
    let all = bad.len();
    if bad.iter().any(|&k| instant(k).is_none()) {
        bad.retain(|&k| instant(k).is_none());
    } else if all > 1 {
        let first = bad.iter().filter_map(|&k| instant(k));
        let first = first.fold(f64::INFINITY, f64::min);
        bad.retain(|&k| instant(k) <= Some(first + 1e-9));
    }
    bad.len() < all
}

/// The trial stage before `trial` among those that `shorter_trial` gives after `probe`.
pub(super) fn longer_trial(trial: &Stage, probe: &Stage) -> Stage {
    let mut longer = *probe;
    while let Some(next) = shorter_trial(&longer, 1.0 / trial.alpha) {
        if next.alpha >= trial.alpha {
            break;
        }
        longer = next;
    }
    longer
}

/// The shortest trial step in which a conducting thyristor is asked whether its
/// current ends (`Simulator::ask_lit`), as a fraction of the time step.
const SHORTEST_REVERSAL: f64 = 1e-4;

/// Where the current of a thyristor falls so slowly after an instant that it would
/// last this many times the longest trial step, shorter ones are not asked.
const SLOW_FALL: f64 = 10.0;

/// A trial step that ends the current of a thyristor and lasts this many times its
/// turn-off time shows that the thyristor has recovered. Not 1: backward Euler
/// returns the forward voltage late.
pub(super) const RECOVERED: f64 = 2.0;

/// A reversal of the current of a thyristor for less than this, in seconds, that puts
/// it out is reported (W278; ADR 0031): real thyristors take from several microseconds
/// to several hundred to turn off ("SCR Manual", 5th ed., General Electric 1972,
/// ch. 1). The value itself is a choice near the lower end.
pub(crate) const SHORT_REVERSAL_S: f64 = 5e-6;

/// How long the current of a thyristor that the trial stage `ends` puts out was in
/// reverse: it was `before` and is `now` at the end of the trial stage `lasts`, the
/// longest that does not end it.
///
/// A trial is one step of backward Euler. What the circuit takes from the current by
/// the end of `lasts` is the charge (before - now) times the length, and the thyristor
/// is in reverse until its own current has brought as much. That is C V / I for
/// a capacitor that takes the current over, and more than the reversal that a
/// snubber makes. It lies between the two trial stages.
pub(super) fn reversal_time(before: f64, now: f64, lasts: &Stage, ends: &Stage) -> f64 {
    let (longest, shortest) = (1.0 / lasts.alpha, 1.0 / ends.alpha);
    if before > 0.0 {
        (longest * (1.0 - now / before)).clamp(shortest, longest)
    } else {
        longest
    }
}

/// True when a thyristor with this turn-off time that a reversal of `reversal` seconds
/// has put out is to be reported (W278). Not one whose turn-off time is as long as the
/// reversal: it conducts again. 1e-9 is the rounding of the length of a trial.
pub(super) fn is_too_short(reversal: f64, turn_off_time: f64) -> bool {
    reversal <= SHORT_REVERSAL_S * (1.0 + 1e-9) && turn_off_time < reversal.min(SHORT_REVERSAL_S)
}

/// Tells the thyristor `e` of the part from `ta` to `te` that was kept with the solution
/// `x`, and counts a reversal that was too short (W278). `peak_v` is the largest voltage
/// of the run. Solves nothing and changes no state. Returns whether it measures on.
pub(super) fn watch_reversal(
    e: &mut dyn Element,
    ta: f64,
    te: f64,
    x: &[f64],
    peak_v: f64,
) -> bool {
    // Forward as for a thyristor that is fired (`tolerance_of`).
    if let Some((t, reversal)) = e.reversal_over(ta, te, x, (1e-6 * peak_v).max(1e-12)) {
        if is_too_short(reversal, e.turn_off_time()) {
            e.note_short_reversal(t);
        }
    }
    e.awaits_reversal()
}

/// How long after the instant a current ends that was `before` and is `now` at the
/// end of the trial stage `lasts`, the longest that does not end it, when the trial
/// stage `ends` does: on the line through the two, but within `ends`.
pub(super) fn end_between(before: f64, now: f64, lasts: &Stage, ends: &Stage) -> f64 {
    let falls = before - now;
    if now > 0.0 && falls > 0.0 {
        (before / falls / lasts.alpha).min(1.0 / ends.alpha)
    } else {
        0.5 / ends.alpha
    }
}

/// The shortest trial step of `Simulator::ask_lit` at `t`, in seconds.
pub(super) fn shortest_reversal(h: f64, t: f64) -> f64 {
    shortest_trial(h, t).max(SHORTEST_REVERSAL * h)
}

/// The shortest of the trial stages after `probe` down to `shortest`.
pub(super) fn last_trial(probe: &Stage, shortest: f64) -> Stage {
    let mut last = *probe;
    while let Some(next) = shorter_trial(&last, shortest) {
        last = next;
    }
    last
}

/// True when a current that was `before` and is `now` at the end of the trial
/// stage `trial` could end within the trial stage `probe`.
pub(super) fn may_end(before: f64, now: f64, trial: &Stage, probe: &Stage) -> bool {
    SLOW_FALL * (now - before).abs() * trial.alpha >= before.abs() * probe.alpha
}

/// Leaves in `bad`, the contradicted elements, a thyristor whose current ends
/// (`ends`) only when no thyristor is fired (`fires`): that happens at the instant,
/// the end of the current within the trial step, and the one that is fired may
/// carry the current on (a short circuit of a leg) or end it (a commutation).
/// Those that have to wait go to `late`. Once no other element is contradicted,
/// they come back, but for those that carry a forward current (`forward`): beside
/// the thyristor that was fired, a reverse current can be below the tolerance.
pub(super) fn firing_first(
    bad: &mut Vec<usize>,
    late: &mut Vec<usize>,
    fires: impl Fn(usize) -> bool,
    ends: impl Fn(usize) -> bool,
    forward: impl Fn(usize) -> bool,
) {
    if bad.iter().any(|&k| fires(k)) {
        late.extend(bad.iter().copied().filter(|&k| ends(k)));
        bad.retain(|&k| !ends(k));
    } else if bad.is_empty() && !late.is_empty() {
        late.sort_unstable();
        late.dedup();
        bad.extend(late.drain(..).filter(|&k| ends(k) && !forward(k)));
    }
}

impl Simulator {
    /// The current of the two-state element `e` in the solution `x`.
    #[inline]
    fn conduction_current(&self, e: usize, x: &[f64]) -> f64 {
        self.layout
            .with(e, x, |x| self.elements[e].conduction_current(x))
    }

    /// Largest node voltage and largest current (sources, switches, diodes)
    /// of the solution `x`.
    pub(super) fn magnitudes(&self, x: &[f64]) -> (f64, f64) {
        if self.layout.is_whole() {
            peak_magnitudes(
                &self.voltage_unknowns,
                &self.current_unknowns,
                &self.two_state,
                x,
                |i| self.elements[i].conduction_current(x),
            )
        } else {
            peak_magnitudes(
                &self.voltage_unknowns,
                &self.current_unknowns,
                &self.two_state,
                x,
                |i| self.conduction_current(i, x),
            )
        }
    }

    /// Thresholds below which a diode voltage or current counts as zero:
    /// 1e-6 of the largest voltage and current seen in the run so far, and
    /// for the voltage more when the matrix is badly conditioned (1e-14
    /// times the condition estimate, about the size of the rounding errors);
    /// the current threshold does not grow with it (ADR 0013). Peaks rather than
    /// the present values, because at a commutation every current of the
    /// circuit can be near zero at once. At the slopes of a switching circuit
    /// the thresholds move a decision by far less than a time step. A part of
    /// the circuit held only by blocking resistances, such as the DC side of
    /// a bridge with every diode off, has a potential the equations fix only
    /// weakly; the condition estimate covers it in the voltage threshold,
    /// where it scales the potentials of the terminals of each element
    /// (`Tolerance::voltage_between`), not the largest voltage.
    ///
    /// The estimate follows the weakest place of the circuit, which need not
    /// concern the element (#391). So where that part of the threshold alone keeps
    /// an element in its state, the rounding of its voltage is measured and takes
    /// the place of the estimate (`rounding_of_held`, ADR 0032). `b` is the
    /// right-hand side of `x`.
    pub(super) fn tolerance(&self, x: &[f64], b: &[f64], lu: &Lu) -> Tolerance {
        self.tolerance_from(self.magnitudes(x), x, b, lu)
    }

    /// `tolerance` where the `magnitudes` of `x` are known.
    pub(super) fn tolerance_from(
        &self,
        (v, i): (f64, f64),
        x: &[f64],
        b: &[f64],
        lu: &Lu,
    ) -> Tolerance {
        let wide = tolerance_of(v, i, self.peaks, lu.condition_estimate());
        if wide.rounding == 0.0 {
            return wide;
        }
        let parts = self.layout.parts.iter().zip(&lu.parts).enumerate();
        let measured = parts.map(|(p, (part, lu))| {
            let boundary = |alpha: f64| {
                if alpha == self.alpha_regular || self.layout.links.is_empty() {
                    Some(&self.boundary_regular[p][..])
                } else {
                    let (of, entries) = &self.boundary_other;
                    (*of == alpha).then(|| &entries[p][..])
                }
            };
            rounding_of_held(
                part,
                lu,
                &self.elements[part.elements.clone()],
                &self.diodes,
                boundary,
                (&b[part.unknowns.clone()], &x[part.unknowns.clone()]),
                &wide,
            )
        });
        narrowed(wide, measured.fold(0.0, f64::max))
    }

    /// The error for diode states that do not settle; names the diodes that
    /// changed during the step or contradict the last solution.
    pub(super) fn not_settled(
        &self,
        t0: f64,
        changed: &[bool],
        bad: &[usize],
        resolves: u64,
    ) -> SimError {
        let components = (0..changed.len())
            .filter(|k| changed[*k] || bad.contains(k))
            .map(|k| self.elements[self.diodes[k]].name().to_string())
            .collect();
        SimError::SwitchingNotSettled {
            time_s: t0,
            components,
            resolves,
        }
    }

    /// The states of the diodes: 0 when blocking, otherwise the direction
    /// in which they conduct (`Element::direction`).
    pub(super) fn diode_states(&self) -> Vec<i8> {
        let mut states = Vec::new();
        self.diode_states_into(&mut states);
        states
    }

    /// `diode_states` into a vector that is kept.
    pub(super) fn diode_states_into(&self, states: &mut Vec<i8>) {
        states.clear();
        states.extend(self.diodes.iter().map(|&i| {
            let e = &self.elements[i];
            if e.conducting().unwrap_or(false) {
                e.direction()
            } else {
                0
            }
        }));
    }

    /// Makes every diode state hold just after the grid point `t` at which
    /// a switch changed. The circuit is solved with `probe`, one
    /// backward-Euler step of length 1/alpha that is not kept (states stay as
    /// they are). Backward Euler damps fast modes without changing their
    /// sign, so a current that an opening switch forces into blocking
    /// resistances shows up as the voltage it drives. Contradicted diodes are
    /// changed until none is left: all at once but for the gaps, which come
    /// last (`gaps_last`), and after a combination of states comes back, one
    /// at a time (the contradicted diode with the least index). Leaves in `lu`
    /// the factors of the last solution (matrix with `probe.alpha`; only the
    /// parts in which a diode changed are factorized again); the solution is
    /// left in `w.x` (after `ask_open_gaps` it can be the one with the sources at
    /// the instant; nothing reads it).
    ///
    /// The sources are those at the end of the trial step. When the part that
    /// followed was contradicted from its very start (`SameInstant::again`), they
    /// had answered for a later time: then the sources at `t` itself decide.
    /// So they do when a gap was left at the grid point (`SameInstant::left`).
    /// A gap that had to wait is asked again with shorter trial steps, and so is
    /// one that is beyond its sparkover voltage at `t` alone (`ask_open_gaps`).
    ///
    /// Where a thyristor conducts that nothing would fire again, the trial step
    /// ends before the next command (`before_next_command`), and the thyristor is
    /// asked with shorter ones whether its current ends (`ask_lit`). Not where a part
    /// was solved by sums at t = 0+ (`lit`).
    ///
    /// A diode that is forward only once a capacitance beside it is charged (`Snubber`)
    /// waits: it is left open, and the part that follows ends where it is forward
    /// (`Crossings::waiting`, #513). None does where a part was solved by sums: the
    /// matrices of the short parts up to there can be refused, and end the run.
    /// Returns the stage coefficient of the factors it leaves.
    pub(super) fn settle(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        probe: &Stage,
        t: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<f64, SimError> {
        let again = std::mem::take(&mut self.instant.again);
        let left = std::mem::take(&mut self.instant.left);
        let place = if again || left { 0.0 } else { 1.0 };
        let start = self.diode_states();
        let lit = self.lit(lu);
        let mut trial = *probe;
        if !lit.is_empty() {
            trial = self.before_next_command(probe, t, w);
        }
        let mut settled = Ok(false);
        while trial.alpha != probe.alpha {
            settled = self
                .use_alpha(trial.alpha, stages)
                .and_then(|()| self.settle_with(lu, &trial, t, place, true, w, stats));
            if !matches!(&settled, Err(e) if e.is_refusal()) {
                break;
            }
            // The matrix of so short a trial step is refused: a longer one, up to `probe`.
            self.return_to(&start);
            trial = longer_trial(&trial, probe);
            self.use_alpha(trial.alpha, stages)?;
        }
        if trial.alpha == probe.alpha {
            settled = self.settle_with(lu, probe, t, place, true, w, stats);
        }
        let probe = &trial;
        let waited = match settled {
            Ok(waited) => waited,
            Err(e) if self.has_gap() => {
                // No states hold in this order: all at once, the gaps too.
                self.return_to(&start);
                let waited = self.settle_with(lu, probe, t, place, false, w, stats)?;
                if (0..start.len()).any(|k| start[k] == 0 && self.is_sparked_gap(k)) {
                    let message = e.to_diagnostic().message;
                    stats.passed_over.add(WentOn::AtOnce, t, &message);
                }
                waited
            }
            Err(e) => return Err(e),
        };
        if again || !self.instant.jumps || !(waited || self.places_instants()) {
            return Ok(self.settled(probe.alpha));
        }
        // `ask_open_gaps` can leave another solution.
        let currents = self.currents_of(&lit, &w.x);
        let mut alpha = self.ask_open_gaps(lu, stages, probe, t, place, waited, w, stats)?;
        if !lit.is_empty() {
            alpha = self.ask_lit(
                lu, stages, probe, alpha, t, &lit, currents, &start, w, stats,
            )?;
        }
        Ok(self.settled(alpha))
    }

    /// The end of `settle`: the diodes that wait are handed on. Returns the stage
    /// coefficient `alpha` of the factors, or none (NaN) where they are not those of the
    /// states that `settle` leaves.
    fn settled(&mut self, alpha: f64) -> f64 {
        let (diodes, waiting) = (&self.diodes, self.instant.waiting.drain(..));
        self.crossings.wait(waiting.map(|(k, v)| (diodes[k], v)));
        if std::mem::take(&mut self.instant.stale) {
            f64::NAN
        } else {
            alpha
        }
    }

    /// The diodes of `bad`, forward at the end `x` of `trial`, that are in reverse at its
    /// start (`reverse_at_start`), with their voltages there.
    fn waiting_among(&self, bad: &[usize], trial: &Stage, x: &[f64]) -> Vec<(usize, f64)> {
        let of = |&k: &usize| {
            let (d, element) = (self.diodes[k], |e: usize| &*self.elements[e]);
            let reverse = (self.layout).with(d, x, |x| {
                reverse_at_start(element(d), &self.snubbers[k], element, trial, self.h, x)
            })?;
            Some((k, reverse))
        };
        bad.iter().filter_map(of).collect()
    }

    /// The currents of the diodes `lit` in the solution `x`.
    fn currents_of(&self, lit: &[usize], x: &[f64]) -> Vec<f64> {
        let current = |&k: &usize| self.conduction_current(self.diodes[k], x);
        lit.iter().map(current).collect()
    }

    /// With instants placed within the steps, the conducting thyristors that
    /// nothing would fire again. None where a part was solved by sums at t = 0+: the
    /// trial steps for them would ask for matrices that nothing else asks for, and one
    /// that is refused there ends the run (`PartLu::failed`).
    fn lit(&self, lu: &Lu) -> Vec<usize> {
        if !self.places_instants() || lu.summed() {
            return Vec::new();
        }
        let ends = |&k: &usize| self.elements[self.diodes[k]].may_go_out();
        let free = |k: &usize| !self.instant.is_pinned(*k);
        (0..self.diodes.len()).filter(ends).filter(free).collect()
    }

    /// The first of `probe` and the shorter trial stages that ends before the next
    /// command of the step (a time of the model, a gate signal): the current of a
    /// thyristor that ends after it says nothing, because the command can be what
    /// keeps the thyristor conducting (#397).
    fn before_next_command(&mut self, probe: &Stage, t: f64, w: &mut Work) -> Stage {
        let shortest = shortest_trial(self.h, t);
        let mut trial = *probe;
        while self.command_within(t, t + 1.0 / trial.alpha, w) {
            match shorter_trial(&trial, shortest) {
                Some(next) => trial = next,
                None => break,
            }
        }
        trial
    }

    /// True when a time of the model comes after the instant `t` and up to `end`,
    /// or an element would switch there on the previewed control signals. The
    /// change of an input of a timer that counts from instants counts too: what
    /// the timer gives after its delay, perhaps still within the trial, shows in
    /// the signals only once the timer has taken the change in
    /// (`Simulator::next_scheduled`). A model with such a timer is always solved
    /// as a whole (`reason_for_whole`), so `each.rs` needs no such check.
    fn command_within(&mut self, t: f64, end: f64, w: &mut Work) -> bool {
        let taken = self.taken.times_until(t, self.action_tolerance(t));
        if self.action_times.iter().any(|&x| x > taken && x <= end) {
            return true;
        }
        if self.signal_readers.is_empty() || self.controls.is_empty() {
            return false;
        }
        let timers = self.controls.has_instant_timers();
        let command = |s: &mut Self, at: f64, w: &mut Work| {
            s.would_switch_at(at, w) || (timers && s.timer_input_changed(at, w))
        };
        if command(self, end, w) {
            return true;
        }
        if !self.controls.has_vertices() {
            return false;
        }
        self.controls.vertices(t, end, &mut w.vertices);
        (0..w.vertices.len()).any(|k| command(self, w.vertices[k], w))
    }

    /// True when one of the diodes is a gap. Also one that conducted at first
    /// can open within the settling and wait then.
    fn has_gap(&self) -> bool {
        let gap = |&e: &usize| self.elements[e].damps_after_closing();
        self.diodes.iter().any(gap)
    }

    /// `Element::sparkover_instant` of diode `k` in the solution `x`.
    pub(super) fn sparkover_instant(&self, k: usize, x: &[f64]) -> Option<f64> {
        let e = self.diodes[k];
        self.layout
            .with(e, x, |x| self.elements[e].sparkover_instant(x))
    }

    /// True when diode `k` is a gap that has not sparked over.
    pub(super) fn is_open_gap(&self, k: usize) -> bool {
        let e = &self.elements[self.diodes[k]];
        e.damps_after_closing() && e.conducting() == Some(false)
    }

    /// True when diode `k` is a gap that has sparked over.
    fn is_sparked_gap(&self, k: usize) -> bool {
        let e = &self.elements[self.diodes[k]];
        e.damps_after_closing() && e.conducting() == Some(true)
    }

    /// True when diode `k` is an open gap or, with instants placed within the
    /// steps, a blocking thyristor that its gate or its recovery lets turn on.
    fn may_latch(&self, k: usize) -> bool {
        self.is_open_gap(k) || self.places_instants() && self.elements[self.diodes[k]].may_fire()
    }

    /// The voltages of the gaps `open` in the solution with the states and the
    /// matrix of `trial`, but the sources at `t` itself. `None` when no gap is
    /// beyond its sparkover voltage there, or the circuit cannot be solved
    /// (`without_volts`).
    fn volts_at_instant(
        &mut self,
        lu: &mut Lu,
        trial: &Stage,
        t: f64,
        open: &[usize],
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<Vec<f64>>, SimError> {
        let (stage, at) = trial_at(trial, t, 0.0);
        stats.resolves += 1;
        let before = segments_of(&self.elements);
        let solved = self
            .refresh(lu, stage.alpha, t, stats)
            .and_then(|()| self.solve(lu, &stage, at, w, stats));
        if let Err(e) = solved {
            lu.pass_over();
            self.without_volts(lu, (&stage, t, at), &before, open, e, w, stats)?;
            return Ok(None);
        }
        let tol = self.tolerance(&w.x, &w.b, lu);
        let mut beyond = open.iter().map(|&k| self.diodes[k]);
        let found = beyond.any(|e| self.inconsistent(e, &w.x, &tol));
        Ok(found.then(|| {
            let volts = |&k: &usize| {
                let e = self.diodes[k];
                self.layout
                    .with(e, &w.x, |x| self.elements[e].gap_voltage(x))
            };
            open.iter().map(volts).collect()
        }))
    }

    /// After the solution of `volts_at_instant` failed with `error`, for `stage`
    /// from `t` with the sources of `at`. It moved segments from those of
    /// `before`, so the steps that follow had no factors and ended the run,
    /// although the look at the voltages changes nothing (#407). Where a solution
    /// by sums (`PartRun::look_by_sums`) shows that none of `open` is beyond its
    /// voltage, the segments go back, and the run goes on with W226.
    ///
    /// Where one is beyond it, or the sums give no solution, a gap that sparks
    /// over within a shorter trial step could be missed: the run ends here with
    /// `error`. It must not be left to the next solution of the part. The
    /// operating points of machines have followed the sums, and with them that one
    /// can be solved: the run then went on without the gap and without a word.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn without_volts(
        &mut self,
        lu: &mut Lu,
        (stage, t, at): (&Stage, f64, f64),
        before: &[(usize, usize)],
        open: &[usize],
        error: SimError,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        if !moved_by_refusal(&self.elements, before, &error) {
            if refused(&error) {
                let message = error.to_diagnostic().message;
                stats.passed_over.add(WentOn::Unknown, t, &message);
            }
            return Ok(());
        }
        self.back_to(before);
        let below = self.look_by_sums(lu, stage, at, w, stats) && {
            // The rounding of the failed matrix is not that of the sums.
            let (v, i) = self.magnitudes(&w.x);
            let tol = tolerance_of(v, i, self.peaks, 1.0);
            let mut open = open.iter().map(|&k| self.diodes[k]);
            !open.any(|e| self.inconsistent(e, &w.x, &tol))
        };
        self.back_to(before);
        if !below || self.refresh(lu, stage.alpha, t, stats).is_err() {
            return Err(error);
        }
        (stats.passed_over).add(WentOn::Stay, t, &error.to_diagnostic().message);
        Ok(())
    }

    /// Gives the segments `before` back. No part keeps its factors.
    pub(super) fn back_to(&mut self, before: &[(usize, usize)]) {
        return_segments(&mut self.elements, before);
        for version in self.versions.iter_mut() {
            version.0 += 1;
        }
    }

    /// `PartRun::look_by_sums` over the parts, into `w.x`.
    fn look_by_sums(
        &mut self,
        lu: &mut Lu,
        stage: &Stage,
        t: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> bool {
        self.port_currents(stage, t, &mut w.port_b);
        w.ahead_ready = false;
        let boundary = if self.ensure_boundary(stage.alpha) {
            &self.boundary_other.1
        } else {
            &self.boundary_regular
        };
        let together = self.common_search();
        let mut counts = Counts::default();
        let found = self.layout.parts.iter().enumerate().all(|(p, part)| {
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
            let x = &mut w.x[part.unknowns.clone()];
            run.look_by_sums(stage, t, &w.port_b, x, &mut counts)
        });
        self.count(&counts, stats);
        found
    }

    /// True when diode `k` is a gap or thyristor that conducts against the
    /// voltage `volts` it had at the instant. A gap below its sparkover voltage
    /// there does not count: the sparkover of another one can put it in reverse.
    fn sparked_against(&self, k: usize, volts: f64) -> bool {
        let e = &self.elements[self.diodes[k]];
        e.conducting() == Some(true)
            && f64::from(e.direction()) * volts < 0.0
            && volts.abs() > e.sparkover_voltage()
    }

    /// Asks the gaps again that `settle` left open, in two cases.
    ///
    /// One of them had to wait for another element (`waited`): within the trial
    /// step the current of a diode can have charged a capacitor whose voltage
    /// cannot jump, and the gap was beyond its sparkover voltage before (#359).
    ///
    /// Or a gap is beyond its sparkover voltage at `t`, but no more at the end of
    /// the trial step (#326): once over it conducts on, so the later time must not
    /// answer for it. The solution with the sources at `t` tells where to look
    /// (`volts_at_instant`), and is taken again with every trial step: when it
    /// too has no gap beyond, the search ends. It must not decide by itself,
    /// because the states of inductors and capacitors have moved on in it: a
    /// voltage that a capacitor holds back while the source falls again never
    /// comes to that value. A step of backward Euler with the sources at its end
    /// stays below the peak of the voltage of such a capacitor whatever its length,
    /// while the source falls and there is one time constant; with more it can
    /// pass it by about 1 %, and beside a peak of the source within the step, or
    /// at a node that the source reaches directly, by more. A gap that sparks over
    /// against its voltage at `t` does so at a later time, when the source has
    /// changed its sign: such a trial is passed over.
    ///
    /// A thyristor that its gate fires, or that has not recovered, is asked in the
    /// same way, its forward voltage in the place of a voltage beyond the
    /// sparkover voltage (#360): once fired it conducts on, too. Where the gaps
    /// are asked because one of them waited, so are the thyristors.
    ///
    /// The states are settled with shorter and shorter trial steps, always down
    /// to `shortest_trial`: a gap that sparks over says nothing of
    /// the others, which can lie beside a smaller capacitor or in a circuit of
    /// their own. A gap that sparked over is held (`SameInstant::pin`) for the
    /// rest of the instant, so that neither the shorter trials nor a second
    /// settling at the instant take it back. A trial that fails is passed over,
    /// unless a part solved by sums at t = 0+ could not use its matrix: that
    /// refusal stays and ends the run here, or with the next solution of the
    /// part (`Failed::stays`), for the gap that was not asked could have
    /// sparked over. So every gap that is open in
    /// the end was asked with every trial step at which states hold.
    ///
    /// Leaves the states and the factors of the last trial in which a gap sparked
    /// over, or, without one, those that `settle` had found. `w.x` can hold the
    /// solution with the sources at the instant instead. Returns as `settle`.
    #[allow(clippy::too_many_arguments)]
    fn ask_open_gaps(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        probe: &Stage,
        t: f64,
        place: f64,
        waited: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<f64, SimError> {
        let mut open: Vec<usize> = (0..self.diodes.len())
            .filter(|&k| self.may_latch(k) && !self.instant.is_pinned(k))
            .collect();
        let shortest = shortest_trial(self.h, t);
        let mut found = self.diode_states();
        // The trial stage of `found` and the place of its sources.
        let mut of_found = (*probe, place);
        let mut trial = *probe;
        // Why the first trial without an answer had none.
        let mut unknown: Option<String> = None;
        while !open.is_empty() {
            let mut volts = Vec::new();
            if !waited {
                match self.volts_at_instant(lu, &trial, t, &open, w, stats)? {
                    Some(v) => volts = v,
                    None => break,
                }
            }
            let Some(next) = shorter_trial(&trial, shortest) else {
                break;
            };
            trial = next;
            let settled = self
                .use_alpha(trial.alpha, stages)
                .and_then(|()| self.settle_with(lu, &trial, t, 1.0, true, w, stats));
            if let Some(e) = settled.as_ref().err().filter(|e| refused(e)) {
                unknown.get_or_insert_with(|| e.to_diagnostic().message);
            }
            if settled.is_err() {
                lu.pass_over();
            }
            let mut now = open.iter().zip(&volts);
            if settled.is_err() || now.any(|(&k, &v)| self.sparked_against(k, v)) {
                self.return_to(&found);
                continue;
            }
            let asked = open.len();
            for k in std::mem::take(&mut open) {
                if self.may_latch(k) {
                    open.push(k);
                } else {
                    self.instant.pin(k, self.diodes.len());
                }
            }
            if open.len() < asked {
                found = self.diode_states();
                of_found = (trial, 1.0);
            }
        }
        if let Some(message) = unknown.filter(|_| !open.is_empty()) {
            stats.passed_over.add(WentOn::Unknown, t, &message);
        }
        let (stage, place) = of_found;
        if trial.alpha != stage.alpha {
            self.return_to(&found);
            self.use_alpha(stage.alpha, stages)?;
            self.settle_with(lu, &stage, t, place, true, w, stats)?;
        }
        Ok(stage.alpha)
    }

    /// Asks the thyristors `lit`, which conducted before the instant and which
    /// nothing would fire again, whether their current ends just after it (#397).
    ///
    /// A capacitor can take the current away for much less than a time step: at the
    /// end of the trial step of `settle` it is back, and the thyristor, which should
    /// have gone out, conducts on. So the states are settled again with shorter and
    /// shorter trial steps, down to `shortest_reversal`. The first one that ends a
    /// current gives the states. It has to end it from the states `start` before the
    /// instant, too: the trials start from those of `settle`, and what that fired
    /// within a longer trial step can end the current before its time.
    ///
    /// A trial step within the turn-off time of a thyristor at whose end it conducts
    /// ends the search for that one: when a shorter one ends its current, the forward
    /// voltage is back before the thyristor can block it.
    ///
    /// The shortest of the trial steps comes first. Where the current changes too
    /// slowly in it (`may_end`), as in a rectifier behind which a converter
    /// switches, there is nothing to look for.
    ///
    /// The current ends some time after the instant, not at it. The turn-off time
    /// of a thyristor put out, here or by `settle`, counts from there (`ends_of`). It is
    /// over when the trial step that put the thyristor out goes on for `RECOVERED` times
    /// as long after that: the voltage is still in reverse at its end. (The next part has
    /// no value at its start from which to place the return of the forward voltage, and
    /// can place it at the instant.)
    ///
    /// One that a reversal shorter than `SHORT_REVERSAL_S` puts out is noted for W278
    /// (`reversal_time`). That solves nothing and changes nothing.
    ///
    /// `alpha` is the stage coefficient of the factors in `lu`, and `currents` are those
    /// of `lit` at the end of `probe`; returns as `settle`.
    #[allow(clippy::too_many_arguments)]
    fn ask_lit(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        probe: &Stage,
        mut alpha: f64,
        t: f64,
        lit: &[usize],
        mut currents: Vec<f64>,
        start: &[i8],
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<f64, SimError> {
        let shortest = shortest_reversal(self.h, t);
        let mut found = self.diode_states();
        let (mut left, out): (Vec<usize>, Vec<usize>) = lit.iter().partition(|&&k| found[k] != 0);
        let start: Vec<i8> = (0..found.len())
            .map(|k| [start[k], found[k]][usize::from(self.instant.is_pinned(k))])
            .collect();
        // The thyristors put out, with the trial stage that ended their current.
        let mut out: Vec<(usize, Stage)> = out.into_iter().map(|k| (k, *probe)).collect();
        let last = last_trial(probe, shortest);
        let mut asks = !left.is_empty() && last.alpha > probe.alpha;
        if asks {
            let ended = self.ended_in(lu, stages, &last, t, &left, &found, w, stats);
            asks = !ended.is_some_and(|ended| ended.is_empty())
                || left.iter().any(|&k| {
                    let e = self.diodes[k];
                    let now = self.conduction_current(e, &w.x);
                    may_end(self.elements[e].last_current(), now, &last, probe)
                });
        }
        let mut next = shorter_trial(probe, shortest).filter(|_| asks);
        let mut longer = *probe;
        // Those of them that a short reversal put out.
        let mut short = Vec::new();
        while let Some(trial) = next {
            let lasts = 1.0 / longer.alpha;
            left.retain(|&k| self.elements[self.diodes[k]].turn_off_time() < lasts);
            let mut ended = self.ended_in(lu, stages, &trial, t, &left, &found, w, stats);
            if start != found && ended.as_ref().is_some_and(|ended| !ended.is_empty()) {
                ended = self.ended_in(lu, stages, &trial, t, &left, &start, w, stats);
            }
            let ended = ended.unwrap_or_default();
            if !ended.is_empty() {
                (found, alpha) = (self.diode_states(), trial.alpha);
                for (&k, &now) in lit.iter().zip(&currents) {
                    let e = &self.elements[self.diodes[k]];
                    let reversal = reversal_time(e.last_current(), now, &longer, &trial);
                    if ended.contains(&k) && is_too_short(reversal, e.turn_off_time()) {
                        short.push(k);
                    }
                }
                out.extend(ended.into_iter().map(|k| (k, trial)));
                break;
            }
            longer = trial;
            currents = self.currents_of(lit, &w.x);
            next = shorter_trial(&trial, shortest).filter(|_| !left.is_empty());
        }
        out.retain(|&(k, _)| self.elements[self.diodes[k]].needs_time());
        let lasted: Vec<f64> = out.iter().map(|(_, s)| t + 1.0 / s.alpha).collect();
        let ends = self.ends_of(lu, stages, t, out, &start, w, stats);
        self.return_to(&found);
        for ((k, end), until) in ends.into_iter().zip(lasted) {
            let e = &mut self.elements[self.diodes[k]];
            let recovered = until - end >= RECOVERED * e.turn_off_time();
            e.stopped_at(if recovered { f64::NEG_INFINITY } else { end });
        }
        self.use_alpha(alpha, stages)?;
        self.refresh(lu, alpha, t, stats)?;
        // Once nothing can fail: the caller settles the states again after a refusal.
        for k in short {
            self.elements[self.diodes[k]].note_short_reversal(t);
        }
        Ok(alpha)
    }

    /// Settles the states over `trial` from the states `from`. Returns which of the
    /// thyristors `lit` block then; `None` when no states hold.
    #[allow(clippy::too_many_arguments)]
    fn ended_in(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        trial: &Stage,
        t: f64,
        lit: &[usize],
        from: &[i8],
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Option<Vec<usize>> {
        self.return_to(from);
        self.use_alpha(trial.alpha, stages)
            .and_then(|()| self.settle_with(lu, trial, t, 1.0, true, w, stats))
            .ok()?;
        let blocks = |&k: &usize| self.elements[self.diodes[k]].conducting() == Some(false);
        Some(lit.iter().copied().filter(blocks).collect())
    }

    /// When the currents of the thyristors `out` end: on the line through the current
    /// before the instant and that at the end of the longest trial step too short to end
    /// it (`end_between`), looked for from the trial step that put each out. When no
    /// trial step is too short for that, the current ends at the instant itself.
    #[allow(clippy::too_many_arguments)]
    fn ends_of(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        t: f64,
        out: Vec<(usize, Stage)>,
        start: &[i8],
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Vec<(usize, f64)> {
        let shortest = shortest_reversal(self.h, t);
        let all: Vec<usize> = out.iter().map(|&(k, _)| k).collect();
        let mut next = out.last().and_then(|(_, s)| shorter_trial(s, shortest));
        let middle = |(k, s): (usize, Stage)| (k, s, 0.5 / s.alpha);
        let mut out: Vec<(usize, Stage, f64)> = out.into_iter().map(middle).collect();
        while let Some(trial) = next {
            let ended = self.ended_in(lu, stages, &trial, t, &all, start, w, stats);
            let ended = ended.unwrap_or_default();
            for (k, stage, end) in &mut out {
                if ended.contains(k) {
                    (*stage, *end) = (trial, 0.5 / trial.alpha);
                } else if stage.alpha * SHORTER == trial.alpha {
                    let e = self.diodes[*k];
                    let (before, now) = (
                        self.elements[e].last_current(),
                        self.conduction_current(e, &w.x),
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

    /// Gives the diodes the states `found` again, the conducting gaps with
    /// their directions: `flip` takes the direction from the last trial.
    pub(super) fn return_to(&mut self, found: &[i8]) {
        let now = self.diode_states();
        for (k, (&now, &before)) in now.iter().zip(found).enumerate() {
            let e = self.diodes[k];
            if (now != 0) != (before != 0) {
                self.elements[e].flip();
                self.touch(e);
            }
            if before != 0 {
                self.elements[e].turn(before);
            }
        }
    }

    /// `settle` with the sources at the fraction `place` of the trial step, and
    /// the gaps last (`gaps_last`) or together with the other elements. Returns
    /// whether a gap had to wait.
    #[allow(clippy::too_many_arguments)]
    fn settle_with(
        &mut self,
        lu: &mut Lu,
        probe: &Stage,
        t: f64,
        place: f64,
        last: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<bool, SimError> {
        let mut waited = false;
        let start = self.diode_states();
        let limit = 20 + 2 * self.diodes.len() as u64;
        let mut visited = vec![start.clone()];
        let mut changed = vec![false; self.diodes.len()];
        let mut late = Vec::new();
        let mut single = false;
        let mut resolves = 0;
        let mut waits: Option<Waits> = None;
        let (trial, t_probe) = trial_at(probe, t, place);
        loop {
            self.refresh(lu, probe.alpha, t, stats)?;
            self.solve(lu, &trial, t_probe, w, stats)?;
            resolves += 1;
            let tol = self.tolerance(&w.x, &w.b, lu);
            let mut bad: Vec<usize> = (0..self.diodes.len())
                .filter(|&k| !self.instant.is_pinned(k))
                .filter(|&k| self.inconsistent(self.diodes[k], &w.x, &tol))
                .collect();
            if last {
                waited |= gaps_last(&mut bad, |k| self.sparkover_instant(k, &w.x));
                // In 1,400 runs of circuits solved by sums (#397) the results were the same
                // without `!lu.summed()`: it is here so that such a circuit, whose thyristors
                // are not asked (`lit`), is settled as before in every way.
                if self.places_instants() && !lu.summed() {
                    let of = |k: usize| &self.elements[self.diodes[k]];
                    let forward = |k: usize| self.conduction_current(self.diodes[k], &w.x) > 0.0;
                    let (fires, ends) = (|k| of(k).may_fire(), |k| of(k).may_go_out());
                    firing_first(&mut bad, &mut late, fires, ends, forward);
                }
            }
            // Once: the solutions after it have the diodes that wait closed.
            let may_wait = || !lu.summed() && may_wait(self.h, self.min_part(t), t);
            if waits.is_none() && !bad.is_empty() && may_wait() {
                let diodes = self.waiting_among(&bad, &trial, &w.x);
                if !diodes.is_empty() {
                    waits = Some(Waits::of(self.diode_states(), &mut bad, diodes));
                }
            }
            if bad.is_empty() {
                if let Some(waits) = waits {
                    let settled = self.diode_states();
                    let states = waits.at_instant(&settled);
                    if states != settled {
                        self.return_to(&states);
                        self.instant.stale = true;
                    }
                    self.instant.waiting.extend(waits.diodes);
                }
                // The solution for the sources at `t` itself does not decide
                // on its own (`ask_open_gaps`).
                if place != 0.0 && tol.rounding != 0.0 {
                    // The next grid point tells whether the hold ended.
                    self.rounding_watch = true;
                    for k in (0..self.diodes.len()).filter(|&k| !self.instant.is_pinned(k)) {
                        let (e, elements) = (self.diodes[k], &mut self.elements);
                        self.layout
                            .with(e, &w.x, |x| elements[e].note_trial_hold(t, x, &tol));
                    }
                }
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                return Ok(waited);
            }
            if resolves >= limit {
                return Err(self.not_settled(t, &changed, &bad, resolves));
            }
            let flips: Vec<usize> = if single { vec![bad[0]] } else { bad.clone() };
            for &k in &flips {
                self.elements[self.diodes[k]].flip();
                self.touch(self.diodes[k]);
            }
            let mut state = self.diode_states();
            if visited.contains(&state) {
                if single {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
                // The states cycle. From now on change only the first
                // contradicted diode (least-index rule).
                for &k in &flips[1..] {
                    self.elements[self.diodes[k]].flip();
                    self.touch(self.diodes[k]);
                }
                single = true;
                stats.cycle_fallbacks += 1;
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

    /// Currents of the diodes just before the present instant
    /// (`Element::last_current`). They do not come from `Work::x`, which
    /// within a step can hold a discarded part or the trial solution of
    /// `settle`.
    pub(super) fn diode_currents(&self) -> Vec<f64> {
        let mut currents = Vec::new();
        self.diode_currents_into(&mut currents);
        currents
    }

    /// `diode_currents` into a vector that is kept.
    pub(super) fn diode_currents_into(&self, currents: &mut Vec<f64>) {
        currents.clear();
        let last = |&i: &usize| self.elements[i].last_current();
        currents.extend(self.diodes.iter().map(last));
    }

    /// Records the diodes whose state differs from `start` as switching
    /// events at time `t`; `current` holds their currents before the change.
    /// A change of direction (a gap that cleared and sparked over the other
    /// way) is an open and a close. An element that `damps_after_closing`
    /// and closed starts the damping of `damping`, from its sparkover
    /// voltage.
    pub(super) fn diode_events(
        &mut self,
        t: f64,
        start: &[i8],
        current: &[f64],
        stats: &mut RunStats,
    ) {
        let end = self.diode_states();
        for (k, (&now, &before)) in end.iter().zip(start).enumerate() {
            if now == before {
                continue;
            }
            if now != 0 {
                self.elements[self.diodes[k]].closed_again(t);
            }
            let e = &self.elements[self.diodes[k]];
            if before != 0 {
                push_event(stats, t, e.name(), SwitchAction::Open(current[k]));
            }
            if now != 0 {
                push_event(stats, t, e.name(), SwitchAction::Close);
                if e.damps_after_closing() {
                    // The fall is followed from the sparkover voltage: the
                    // settled solution is a trial solution at the end of a
                    // step, whose voltage depends on the method.
                    let i = self.diodes[k];
                    let v = e.sparkover_voltage();
                    let until = self.damp(Damping::Sparkover, t, t + self.h);
                    // The solution at t = 0+ is taken over the whole
                    // circuit also when the parts take their own steps.
                    if let Some(p) = self.layout.part_of(i) {
                        self.damp_part(p, Damping::Sparkover, until);
                    }
                    self.damp_watch.retain(|w| w.element != i);
                    self.damp_watch.push(DampWatch {
                        element: i,
                        last: v,
                        extensions: 0,
                    });
                }
            }
        }
    }

    /// Hands the control signals to the elements that read them, at the
    /// grid point `t`. Returns whether an element switched (recorded as an
    /// event), whether a value that an element holds over the step changed,
    /// and whether such a value changed a stamp (`SignalResponse::Restamped`;
    /// then the value is also counted as changed).
    pub(super) fn read_signals(&mut self, t: f64, stats: &mut RunStats) -> (bool, bool, bool) {
        let (mut switched, mut value_changed, mut restamped) = (false, false, false);
        let widened = self
            .moved
            .widened(super::split::command_tolerance(self.h, t));
        for k in 0..self.signal_readers.len() {
            let i = self.signal_readers[k];
            let e = &mut self.elements[i];
            let response = e.read_signals(&self.controls.values);
            let switches = response.switches();
            if widened && (switches || e.waiting_for_a_zero()) {
                self.moved.switched_at_grid(i, t, switches);
            } else if switches {
                self.moved.acted_here(i, t);
            }
            match response {
                SignalResponse::Unchanged => {}
                SignalResponse::ValueChanged => value_changed = true,
                SignalResponse::Restamped => {
                    value_changed = true;
                    restamped = true;
                    self.touch(i);
                }
                // The diode states are settled: see `SignalResponse::Fired`.
                SignalResponse::Fired => {
                    switched = true;
                    self.acted_in(i);
                }
                SignalResponse::Switched(action) => {
                    switched = true;
                    let name = e.name().to_string();
                    push_event(stats, t, &name, action);
                    self.touch(i);
                }
            }
        }
        self.moved.signals_read(t);
        (switched, value_changed, restamped)
    }
}

#[cfg(test)]
mod tests {
    use super::{tolerance_of, Stage};

    /// The capacitor across a diode has moved by 6 V within the trial, at whose end the diode
    /// is forward by 1 V: it was in reverse by 5 V. A diode that conducts has no such voltage,
    /// also where its current has turned round.
    #[test]
    fn only_a_blocking_diode_waits() {
        let model = r#"{"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1.0, "end_time_s": 1.0, "initialization": "none"},
            "components": [
              {"type": "resistor", "name": "R", "nodes": ["a", "gnd"], "resistance_ohm": 1.0},
              {"type": "diode", "name": "D", "nodes": ["a", "gnd"]},
              {"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": 1.0,
               "initial_voltage_v": -5.0}]}"#;
        let model = openkeito_model::load_str(model).unwrap().model;
        let mut sim = crate::Simulator::from_model(&model).unwrap();
        let find = |name: &str| sim.elements.iter().position(|e| e.name() == name);
        let (d, c) = (find("D").unwrap(), find("C").unwrap());
        assert_eq!(sim.snubbers, [[(c, true)]]);
        let trial = Stage {
            alpha: 1.0,
            c: 0.0,
            time_fraction: 1.0,
            commit: false,
        };
        for (conducts, end, found) in [(false, 1.0, Some(5.0)), (true, -1.0, None)] {
            if sim.elements[d].conducting() != Some(conducts) {
                sim.elements[d].flip();
            }
            let element = |e: usize| &*sim.elements[e];
            let reverse =
                super::reverse_at_start(element(d), &[(c, true)], element, &trial, 1.0, &[end]);
            assert_eq!(reverse, found);
        }
    }

    #[test]
    fn a_diode_may_wait_after_the_start_and_among_short_enough_parts() {
        for (min_part, t, waits) in [
            (1e-6, 1e-9, true),
            (1e-3, 5.0, true),
            (1.1e-3, 5.0, false),
            (0.05, 5.0, false),
            (1e-6, 0.0, false),
        ] {
            for h in [1.0, 1e-5] {
                assert_eq!(super::may_wait(h, min_part * h, t * h), waits);
            }
        }
    }

    /// What is measured never widens the threshold.
    #[test]
    fn a_measured_rounding_only_narrows() {
        let wide = tolerance_of(1.0, 1.0, (0.0, 0.0), 1e10);
        for (measured, rounding) in [
            (1e-9, 1e-9),
            (1e-3, wide.rounding),
            (f64::INFINITY, wide.rounding),
            // Nothing was held.
            (0.0, wide.rounding),
        ] {
            assert_eq!(super::narrowed(wide, measured).rounding, rounding);
        }
    }

    /// Reported are reversals shorter than 5 us, unless the turn-off time is that long.
    #[test]
    fn a_reversal_is_short_below_5_us() {
        // The trial steps of a step of 20 us: the second lasts 5 us but for rounding.
        for reversal in [1e-9, 4.99e-6, 5e-6, 1.0 / (1.0 / 2e-5 * 4.0)] {
            assert!(super::is_too_short(reversal, 0.0), "{reversal}");
            assert!(super::is_too_short(reversal, 0.9 * reversal), "{reversal}");
            assert!(!super::is_too_short(reversal, reversal), "{reversal}");
            assert!(!super::is_too_short(reversal, 5e-6), "{reversal}");
        }
        for reversal in [5.01e-6, 1e-5, 5e-5] {
            assert!(!super::is_too_short(reversal, 0.0), "{reversal}");
        }
    }

    /// Over trial steps of 12.5 and 3.125 us (a step of 50 us), 10 A.
    #[test]
    fn the_length_of_a_reversal_comes_from_the_charge_that_the_circuit_takes() {
        let of = |length: f64| Stage {
            alpha: 1.0 / length,
            c: 0.0,
            time_fraction: 1.0,
            commit: false,
        };
        let time = |now: f64| super::reversal_time(10.0, now, &of(12.5e-6), &of(3.125e-6));
        for reversal in [4e-6, 5e-6, 7e-6, 12e-6] {
            // A capacitor that holds I times the reversal: C V = I t.
            let charge = 10.0 * reversal;
            let found = time(10.0 - charge / 12.5e-6);
            assert!((found - reversal).abs() < 1e-15, "{found}");
            // A snubber takes K exp(-t/T), and in one step of backward Euler K / (1 + t/T):
            // no less than the reversal comes out.
            for tau in [1e-7, 1e-6, 1e-5] {
                let k = 10.0 * f64::exp(reversal / tau);
                let found = time(10.0 - k / (1.0 + 12.5e-6 / tau));
                assert!(found >= reversal - 1e-15, "{tau}: {found}");
            }
        }
        // Never beyond the trial steps, whatever else drives the current.
        assert_eq!([time(20.0), time(-5.0)], [3.125e-6, 12.5e-6]);
        assert_eq!(super::reversal_time(0.0, 1.0, &of(1.0), &of(0.25)), 1.0);
    }

    #[test]
    fn a_well_conditioned_matrix_keeps_the_thresholds_of_the_run() {
        // At a condition estimate up to 1e8 the thresholds are 1e-6 of the
        // peaks, as before #309, and there is no rounding part.
        for condition in [1.0, 4.0e5, 1e8] {
            let t = tolerance_of(80.0, 3.0, (100.0, 2.0), condition);
            assert_eq!(t.voltage, 1e-6 * 100.0);
            assert_eq!(t.current, 1e-6 * 3.0);
            assert_eq!(t.rounding, 0.0);
        }
        // Above it, the thresholds keep 1e-6 of the peaks; the rounding part
        // goes to the potentials of each element (ADR 0011). The current
        // threshold does not grow with the condition estimate (#313, ADR
        // 0013).
        let t = tolerance_of(80.0, 3.0, (100.0, 2.0), 1e11);
        assert_eq!(t.voltage, 1e-6 * 100.0);
        assert_eq!(t.current, 1e-6 * 3.0);
        assert_eq!(t.rounding, 1e-3);
        // A circuit at rest has no peaks yet.
        let t = tolerance_of(0.0, 0.0, (0.0, 0.0), 1.0);
        assert_eq!((t.voltage, t.current), (1e-12, 1e-12));
    }
}
