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
//! (`settle`). A command (a time of the model, a gate signal) acts at its own
//! time, up to `MIN_PART` of a step. A zero crossing closer than `min_part`,
//! which grows with the condition estimate of the matrix, to a grid point or
//! to the instant before it is moved there.

use openkeito_model::Corner;

use super::corners::Kink;
use super::overshoot::{self, Ladder};
use super::parts::Layout;
use super::report::{cancel_reversals, push_event};
use super::stages::{Damping, StepKind};
use super::switching::{gaps_last, trial_at, watch_reversal, WAIT};
use super::{GridPoint, Matrix, RunStats, SimError, Simulator, Stages, Steady, Work};
use crate::control::NO_WIDTH;
use crate::element::{Element, SignalResponse, Stage, Tolerance};

/// Shortest part of a time step as a fraction of it, when the matrix is
/// well conditioned. The validation knows it: it checks the series
/// impedances for the stage coefficient of such a part (E139).
pub(super) const MIN_PART: f64 = openkeito_model::SHORTEST_STEP_PART;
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
/// A part that ends at a zero crossing is solved again up to an earlier one that
/// its solution shows before this fraction of it (#421), ...
pub(super) const EARLY: f64 = 0.5;
/// The same for a diode that waits for the charge of a capacitance: its voltage runs on
/// after the place, and would drive a current that never was once the diode conducts.
pub(super) const EARLY_CHARGE: f64 = 0.9;
/// ... at most this many times.
pub(super) const PLACED_AGAIN: u32 = 3;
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
    /// After the first of several stages.
    Stage,
    /// After the second of three stages.
    Second,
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
    second: Vec<[f64; 2]>,
    end: Vec<[f64; 2]>,
    /// `start` holds the values at the end of the part solved last, which
    /// are those at the start of the next part unless an action follows.
    pub start_valid: bool,
    /// `start` comes from a trial solution with the sources at the start of
    /// the part, not from the part before it. Only the functions in `held`
    /// use it, and only when they would otherwise cross at the start.
    pub start_solved: bool,
    /// The part begins with an action and is shorter than the trial solution that
    /// settled the states there (`SAFE_PART`). Those are the states at the end of
    /// the trial, after the part, and an element that blocks there may have to
    /// conduct first: the inner stages are asked too (`against`). The trial of a
    /// longer part is as long as the part and shows the states of its end; there a
    /// moving source alone can make an inner stage contradict a right state.
    pub near_action: bool,
    /// Whether a contact found together with a diode waits (`contacts_wait`).
    pub contacts_last: bool,
    /// The functions whose element conducts, in a part that `near_action` marks:
    /// their inner stages are not asked. The first stage of 2S-DIRK can carry the
    /// current of a diode through zero that conducts rightly, and opening it would
    /// cut a coil. The voltage of a diode that blocks wrongly while a coil needs it
    /// swings the same way, forward in one stage and back in the next. Neither are those
    /// of a contact that waits for a zero (it is no element of two states): once it has
    /// opened or closed it stays so, also when the current was that of a wrong state.
    conducts: Vec<bool>,
    /// The functions of the pinned diodes (`SameInstant::pin`).
    pub held: Vec<usize>,
    /// True when at least one owner watches for zero crossings
    /// unconditionally throughout the run (`Element::always_watching_events`).
    always_watching: bool,
    /// True when at least one owner watches for zero crossings conditionally
    /// (`!Element::always_watching_events`).
    has_conditional: bool,
    /// The part being solved ends at a crossing found before, and only an earlier
    /// one counts: that of a function that held at the start, beyond this fraction
    /// of the part (`locate`).
    pub earlier: Option<f64>,
    /// Per function, whether it is that of a gap.
    gaps: Vec<bool>,
    /// The functions of the diodes that wait at the start of the part for the charge of
    /// the capacitance beside them (`snubbers::Snubber`), with their values there: the
    /// only values known after an action.
    pub waiting: Vec<(usize, f64)>,
}

/// The rounding of a time `t` within a run with step `h`.
pub(super) fn time_tolerance(h: f64, t: f64) -> f64 {
    (1e-9 * h).max(4.0 * f64::EPSILON * t)
}

/// The shortest trial step in which a gap is asked (`Simulator::ask_open_gaps`):
/// that of a part in a well-conditioned circuit. It does not grow with the
/// condition estimate, because nothing of a trial solution is kept but the states
/// of the diodes, and the thresholds that decide those follow the estimate of the
/// trial matrix itself.
pub(super) fn shortest_trial(h: f64, t: f64) -> f64 {
    command_tolerance(h, t)
}

/// The time by which a command (a time of the model, a gate signal) may lie
/// after an instant, or before a grid point, and be taken there. It does not
/// grow with the condition estimate: two commands that it brought to one
/// instant would undo each other (#329). It is `shortest_part(1.0, h, t)`, that
/// of a well-conditioned circuit, written out: it is asked several times a step.
#[inline]
pub(super) fn command_tolerance(h: f64, t: f64) -> f64 {
    (MIN_PART * h).max(4.0 * f64::EPSILON * t)
}

/// Largest number of switching instants placed within one time step for
/// `count` two-state elements, zero-crossing functions and elements that act
/// at times of the model (`Simulator::instant_limit`).
pub(super) fn instant_limit_of(count: usize) -> u64 {
    20 + 2 * count as u64
}

/// The number of `elements` that act at times of the model.
pub(super) fn acting_on_time(elements: &[Box<dyn Element>]) -> usize {
    let times = elements.iter().map(|e| e.action_times());
    times.filter(|t| !t.is_empty()).count()
}

/// The length whose stage coefficient a part takes when it cannot be solved
/// with that of `span`: ten times as long up to `SAFE_PART`, then twice as long,
/// and at most a whole step `h`. The coefficient is that of one stage of backward
/// Euler over that length (`Stages::stiff_part`), 1 / h for a whole step. The stages
/// of an ordinary step have 2 / h (trapezoidal) or 3.41 / h (2S-DIRK): the matrix is
/// one of its own, which can be refused where theirs are not.
pub(super) fn wider(span: f64, h: f64) -> f64 {
    if span < SAFE_PART * h {
        (10.0 * span).min(SAFE_PART * h)
    } else {
        (2.0 * span).min(h)
    }
}

/// The zero crossings `located` in a part that takes the stage coefficient of a
/// longer one, of which it is `share`: the solution belongs to the end of the
/// longer one, and so do the places. What crosses after the end of the part has not
/// crossed in it. A place of 1 is unknown (`crossing`): it stays at the end, unless
/// the longer part ends `sooner` than the trial solution that settled the states at
/// the start. A state that holds at the end of the trial but not that soon has not
/// held from the start.
pub(super) fn within_part(share: f64, sooner: bool, located: &mut Vec<(usize, f64)>) {
    located.retain_mut(|(_, place)| {
        if *place < 1.0 {
            *place /= share;
        } else if sooner {
            *place = 0.0;
        }
        *place <= 1.0
    });
}

/// Whether the part of `length` is shorter than `min_part`: only commands end
/// or begin one, and only where an ill-conditioned matrix widens `min_part`.
pub(super) fn is_short(length: f64, min_part: f64) -> bool {
    length < (1.0 - 1e-6) * min_part
}

/// A crossing found in a part of `length` before this fraction of it ends the part
/// there; a later one is taken at the end of the part. `reach` is the interval of the
/// solution: that of the part, or of the longer one whose stage coefficient it takes.
///
/// Where that is shorter than the trial solution that settled the states at the start
/// (`probe_at`), the part is taken back at its start when a state did not hold from
/// there (a place of 0), however short it is: a diode that is open only later in the
/// trial would cut the current of a coil in the part. A solution that reaches
/// further says nothing of the start.
pub(super) fn latest_crossing(min_part: f64, length: f64, reach: f64, h: f64) -> f64 {
    let latest = 1.0 - min_part / length;
    if reach < SAFE_PART * h {
        latest.max(f64::MIN_POSITIVE)
    } else {
        latest
    }
}

/// Whether a contact found at the instant of the functions `due` waits, after a part
/// that `contacts_last` marks (one after an action, or one of the short parts, both
/// below `SAFE_PART`): the states of the diodes there may still be wrong, and so the
/// current that it interrupts. It acts when no element of two states is found with it
/// any more, as a gap does (`gaps_last`).
pub(super) fn contacts_wait<'a>(
    contacts_last: bool,
    mut due: impl Iterator<Item = &'a dyn Element>,
) -> bool {
    contacts_last && due.any(|e| e.conducting().is_some())
}

/// Whether a diode that conducts in the states `before` is open in `now`.
pub(super) fn opened(before: &[i8], now: &[i8]) -> bool {
    before.iter().zip(now).any(|(&a, &b)| a != 0 && b == 0)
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

/// `crossing` for a part of three stages, with the fractions and the values
/// after the first two: between the second and the end when the state still
/// held at the second, otherwise in the interval up to the second, which has
/// the first as its only stage.
fn crossing_of_three(start: Option<f64>, first: (f64, f64), second: (f64, f64), end: f64) -> f64 {
    let (u, mid) = second;
    if !mid.is_finite() {
        crossing(start, Some(first), end)
    } else if mid > 0.0 {
        crossing(start, Some(second), end)
    } else {
        u * crossing(start, Some((first.0 / u, first.1)), mid)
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
                c.gaps.extend((0..n).map(|_| e.damps_after_closing()));
            }
        }
        let n = c.functions.len();
        c.start = vec![[f64::INFINITY, 0.0]; n];
        c.stage = c.start.clone();
        c.second = c.start.clone();
        c.end = c.start.clone();
        c
    }

    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    /// The diodes that wait from now on: their elements, and the reverse voltages they have.
    pub fn wait(&mut self, diodes: impl Iterator<Item = (usize, f64)>) {
        let owners = &self.owners;
        let function = |(e, reverse)| owners.iter().find(|o| o.0 == e).map(|o| (o.1, reverse));
        self.waiting.clear();
        self.waiting.extend(diodes.filter_map(function));
    }

    /// Time moves on: what is known of the start of a part is that of the next one.
    pub fn moves_on(&mut self) {
        self.waiting.clear();
        self.held.clear();
    }

    /// The value at the start of the part of function `n` of a diode that waits.
    fn waits(&self, n: usize) -> Option<f64> {
        let of = |w: &&(usize, f64)| w.0 == n;
        self.waiting.iter().find(of).map(|w| w.1)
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
    /// only needed at the end of a part. In a part that `near_action` marks,
    /// `note_conducting` has to follow the evaluation of an inner stage
    /// (`At::Stage`, `At::Second`): `against` and `locate` read what it notes.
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
            At::Second => &mut self.second,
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
    /// of the circuit, and `x` its solution. `note_conducting` follows it too.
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
            At::Second => &mut self.second,
            At::End => &mut self.end,
        };
        for &(i, first_function, n) in &self.owners {
            elements[i - first].event_functions(x, tol, &mut g[first_function..first_function + n]);
        }
    }

    /// Notes which of the `elements`, the first of which is element `first` of the
    /// circuit, conduct: for `against` and `locate`, in a part that `near_action`
    /// marks.
    #[cold]
    pub fn note_conducting(&mut self, elements: &[Box<dyn Element>], first: usize) {
        self.conducts.resize(self.functions.len(), false);
        for &(i, k, n) in &self.owners {
            self.conducts[k..k + n].fill(elements[i - first].conducting() != Some(false));
        }
    }

    /// True when a function that held at the start contradicts the state in the
    /// stage just evaluated (`At::Stage`, `At::Second`), rounding aside: then
    /// `locate` needs the thresholds of that stage.
    pub fn turned(&self, at: At) -> bool {
        let g = match at {
            At::Second => &self.second,
            _ => &self.stage,
        };
        let held = self.start.iter().zip(g);
        held.into_iter().any(|(s, g)| s[0] > 0.0 && g[0] < 0.0)
    }

    /// True when, in a part that `near_action` marks, an element that blocks
    /// contradicts its state in the stage just evaluated, rounding aside (as
    /// `turned`, without the values at the start: an action leaves none).
    pub fn against(&self, at: At) -> bool {
        let g = match at {
            At::Second => &self.second,
            _ => &self.stage,
        };
        self.near_action && (g.iter().zip(&self.conducts)).any(|(g, on)| !on && g[0] < 0.0)
    }

    /// Where function `n`, positive at the start, crossed zero before the first
    /// of `stages` whose value contradicts the state.
    fn crossing_within(&self, n: usize, stages: &[f64]) -> Option<f64> {
        let start = self.start[n][0];
        let (&phi, [mid, tol]) = (stages.first()?, self.stage[n]);
        if start.is_nan() || start <= tol {
            return None;
        }
        if mid < -tol {
            return Some(phi * crossing(Some(start), None, mid));
        }
        let (&u, [value, tol]) = (stages.get(1)?, self.second[n]);
        (value < -tol).then(|| u * crossing(Some(start), Some((phi / u, mid)), value))
    }

    /// `latest_crossing` of a part in which a diode waits: a crossing within the shortest
    /// part after the start, `shortest` of the part, is taken at the start also where that is
    /// the whole of a part that the next command ends. At its end the diode would close late,
    /// after its voltage has run on (#539). In a `rung`, one of the short parts that nothing
    /// but their length ends, every crossing is placed: its end is no instant to keep clear of.
    pub fn latest_with_waits(&self, latest: f64, shortest: f64, rung: bool) -> f64 {
        if self.waiting.is_empty() {
            latest
        } else if rung {
            1.0
        } else {
            latest.max(shortest.min(1.0))
        }
    }

    /// Whether the first of the places `located` in a part, at `theta`, is that of a diode
    /// that waits, and `after` the start of the part by less than the shortest charge
    /// `shortest_wait` that is waited for: it closes at the start.
    pub fn ends_too_soon(
        &self,
        located: &[(usize, f64)],
        theta: f64,
        after: f64,
        shortest_wait: f64,
    ) -> bool {
        let waits = |&(n, place): &(usize, f64)| place <= theta && self.waits(n).is_some();
        after <= shortest_wait && located.iter().any(waits)
    }

    /// Where the diode of function `n`, which waits with the value `start`, is forward:
    /// before the first of `stages`, or the end, that shows it.
    fn end_of_wait(&self, n: usize, start: f64, stages: &[f64]) -> Option<f64> {
        let tol = self.end[n][1];
        let inner = [self.stage[n][0], self.second[n][0]];
        let ends = stages.iter().copied().zip(inner);
        let (mut from, mut value) = (0.0, start);
        for (at, next) in ends.chain([(1.0, self.end[n][0])]) {
            if next < -tol {
                return Some(from + (at - from) * value / (value - next));
            }
            (from, value) = (at, next.max(0.0));
        }
        None
    }

    /// The functions whose value at the end of the part contradicts the
    /// state, each with the fraction of the part at which it crossed zero.
    /// `stages` are the fractions of the stages before the last.
    ///
    /// A function that held at the start and contradicts the state after one of
    /// those stages crossed zero too, also where it holds again at the end. A coil
    /// that a switch cut swings with a stray capacitance within a step or less: the
    /// diode that must take over its current is forward within the part and
    /// blocks again at its end, and the coil would go on without a path (#408).
    ///
    /// With `earlier`, what contradicts the state from the start is no crossing: a
    /// diode that has just closed carries next to nothing, and the short part
    /// can show its current on the wrong side of zero. Placed again and again, it
    /// would only creep from one shortest part to the next. Nor is that of a gap: it
    /// sparks over for good, where its first place says.
    pub fn locate(&self, start_known: bool, stages: &[f64], out: &mut Vec<(usize, f64)>) {
        for (n, end) in self.end.iter().enumerate() {
            if let Some(start) = self.waits(n) {
                out.extend(self.end_of_wait(n, start, stages).map(|place| (n, place)));
            } else if end[0] >= -end[1] {
                if start_known && !self.start_solved {
                    out.extend(self.crossing_within(n, stages).map(|place| (n, place)));
                } else if self.near_action && !self.conducts.get(n).is_some_and(|&on| on) {
                    // The end agrees with the state. A coil that a wrong state cuts
                    // turns its voltage between the first stage of 2S-DIRK and the
                    // end: the element should have conducted from the start, or
                    // from the first stage when only the second one shows it.
                    let against = |g: [f64; 2]| g[0] < -g[1];
                    if !stages.is_empty() && against(self.stage[n]) {
                        out.push((n, 0.0));
                    } else if stages.len() > 1 && against(self.second[n]) {
                        out.push((n, stages[0]));
                    }
                }
            } else {
                let value = Some(self.start[n][0]);
                let start = value.filter(|_| start_known && !self.start_solved);
                let first = stages.first().map(|&phi| (phi, self.stage[n][0]));
                let second = stages.get(1).map(|&u| (u, self.second[n][0]));
                let place_from = |start| {
                    let place = match (first, second) {
                        (Some(first), Some(second)) => {
                            crossing_of_three(start, first, second, end[0])
                        }
                        _ => crossing(start, first, end[0]),
                    };
                    place.clamp(0.0, 1.0)
                };
                let mut place = place_from(start);
                if place == 0.0
                    && self.start_solved
                    && self.held.contains(&n)
                    && self.start[n][0] > end[1]
                {
                    // The values after the start place the crossing at the
                    // start, where the diode was just found to hold.
                    place = place_from(value);
                }
                out.push((n, place));
            }
        }
        if let Some(from) = self.earlier {
            let held = |n: usize| start_known && self.start[n][0] > self.end[n][1];
            out.retain(|&(n, place)| {
                // A diode that waits must not be placed later than it is forward, however
                // early that is: by then the current of a coil is gone (#539).
                (place > from && held(n) || self.waits(n).is_some())
                    && !self.gaps.get(n).is_some_and(|&g| g)
            });
        }
    }
}

/// Which commands the instants of a run have taken. An instant takes the
/// commands within the shortest part after it, and what it took must not be
/// looked for again; but the shortest part can grow between the instant and the
/// part that starts there (at t = 0 the condition of the matrix is not known
/// yet, and settling the diodes can factor a worse one), and a command that the
/// longer one covers is still to be taken.
#[derive(Debug, Clone, Copy)]
pub(super) struct Taken {
    /// The instant at which the elements were last asked to act on their own
    /// times, and the time up to which they did.
    at: f64,
    until: f64,
    /// The time of the last gate signal taken: later than its instant when it
    /// was moved there.
    gate: f64,
}

impl Taken {
    pub fn nothing() -> Taken {
        Taken {
            at: f64::NAN,
            until: f64::NAN,
            gate: f64::NEG_INFINITY,
        }
    }

    /// The elements were asked at `t` to act on their times up to `t + tol`.
    pub fn times(&mut self, t: f64, tol: f64) {
        (self.at, self.until) = (t, t + tol);
    }

    /// The gate signals of the time `t` were taken.
    pub fn signals(&mut self, t: f64) {
        self.gate = t;
    }

    /// The time up to which the instant `ta` took the times of the elements;
    /// `ta + min_part` where none was asked, which has none that acts, or where
    /// `min_part` cannot have grown since.
    pub fn times_until(&self, ta: f64, min_part: f64) -> f64 {
        let end = ta + min_part;
        if self.at == ta {
            end.min(self.until)
        } else {
            end
        }
    }

    /// The time from which the gate signals are still to be looked at in a
    /// part from `ta`.
    pub fn signals_from(&self, ta: f64) -> f64 {
        ta.max(self.gate)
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
    /// The instant; the start of the part when it lies within
    /// `command_tolerance` after it.
    pub at: f64,
    /// The time at which a gate signal has crossed its threshold, when that
    /// is (one of) the reasons.
    pub gate: Option<f64>,
}

/// What `Simulator::quiet_step` found before a step turned out to need
/// `Simulator::parts_of_step`, for its first part.
#[derive(Default)]
pub(super) struct First {
    /// The answer of `next_scheduled` at the start of the step.
    pub scheduled: Option<Option<Scheduled>>,
    /// The place of a zero crossing in the whole step, which was solved and not
    /// advanced.
    pub crossing: Option<f64>,
    /// The solution at the start of the step where it was looked at.
    pub start: Vec<f64>,
    /// `Simulator::min_part` where the step was solved. A matrix that was factorized
    /// for it can have changed that since.
    pub min_part: Option<f64>,
}

/// What became of a step that `Simulator::quiet_step` solved.
pub(super) enum Quiet {
    Solved,
    /// It is solved in parts.
    No(First),
    /// It overshot (`Guard::divide`), and the circuit is back at its start.
    Overshot(First),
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
    /// than the rounding of the time itself. Zero crossings closer than that to
    /// an instant are moved to it; commands are not (`command_tolerance`).
    pub(super) fn min_part(&self, t: f64) -> f64 {
        shortest_part(self.regular_condition.get(), self.h, t)
    }

    /// Largest number of switching instants placed within one time step.
    /// Beyond it the states stay as they are until the grid point, where the
    /// rules of switching at grid points take over: the step always ends.
    pub(super) fn instant_limit(&self) -> u64 {
        instant_limit_of(self.two_state.len() + self.crossings.len() + self.acting_on_time)
    }

    /// True when an element would switch on the control signals previewed
    /// at time `t`.
    pub(super) fn would_switch_at(&self, t: f64, w: &mut Work) -> bool {
        self.controls
            .preview_with_overrides(t, &mut w.preview, &w.overrides);
        self.signal_readers
            .iter()
            .any(|&i| self.elements[i].would_switch(&w.preview))
    }

    /// Between `from` and `end`, the times before and at which `changed` first
    /// holds, by bisection to 2^-40 of the interval; `None` when it does not hold
    /// at `end` nor at a vertex of the controls before it. A pulse that is over
    /// before `end`, or before the change that the bisection from `end` finds, is
    /// seen at a vertex within it. What holds at a vertex but not half of `NO_WIDTH`
    /// before or after it (two delays that run out together but for rounding) is
    /// none.
    fn first_change(
        &self,
        from: f64,
        end: f64,
        command: f64,
        w: &mut Work,
        changed: impl Fn(&Self, f64, &mut Work) -> bool,
    ) -> Option<(f64, f64)> {
        let bisect = |mut lo: f64, mut hi: f64, w: &mut Work| {
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if changed(self, mid, w) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            (lo, hi)
        };
        let found = changed(self, end, w).then(|| bisect(from, end, w));
        if self.controls.has_vertices() {
            let until = found.map_or(end, |(_, hi)| hi - command);
            self.controls.vertices(from, until, &mut w.vertices);
            let half = (0.5 * NO_WIDTH * self.h).max(time_tolerance(self.h, end));
            for k in 0..w.vertices.len() {
                let v = w.vertices[k];
                let (before, after) = (v - half, v + half);
                if changed(self, v, w)
                    && (changed(self, before.max(from), w) || changed(self, after.min(end), w))
                {
                    return Some(bisect(from, v, w));
                }
            }
        }
        found
    }

    /// True when the input of a timer that counts from instants, in the
    /// control signals previewed at time `t`, differs from its state.
    pub(super) fn timer_input_changed(&self, t: f64, w: &mut Work) -> bool {
        self.controls
            .preview_with_overrides(t, &mut w.preview, &w.overrides);
        self.controls.instant_pending(&w.preview)
    }

    /// The earliest switching instant after `ta` that is known before the
    /// part from `ta` is solved and leaves at least `min_part`
    /// (`command_tolerance`) up to the grid point `t1`: a time at which an
    /// element acts on its own, or the
    /// instant from which an element would switch on the previewed control
    /// signals (found by bisection, to 2^-40 of the step). The signals are
    /// previewed at the end of the part and at the vertices of the carriers
    /// before the instant found from there: a pulse that begins and ends
    /// within the part is widest at a vertex. Later instants are left to the
    /// grid point.
    ///
    /// On the way, an input of a timer that counts from instants that
    /// changes before the first switching, at an instant where no element
    /// switches, is found the same way and taken in by the timers
    /// there (`Controls::take_instant`); no part ends at it. A part that is
    /// discarded, for a zero crossing or because its matrix is refused, gives
    /// these instants back (`Controls::rewind`).
    pub(super) fn next_scheduled(
        &mut self,
        ta: f64,
        t1: f64,
        min_part: f64,
        w: &mut Work,
    ) -> Option<Scheduled> {
        let taken = self.taken.times_until(ta, min_part);
        while self
            .action_times
            .get(self.next_action)
            .is_some_and(|&t| t <= taken)
        {
            self.next_action += 1;
        }
        let mut at = self
            .action_times
            .get(self.next_action)
            .copied()
            .filter(|&t| t < t1 - min_part);
        if at.is_some_and(|t| t <= ta + min_part) {
            // Not taken at ta yet: it acts there now.
            return Some(Scheduled { at: ta, gate: None });
        }
        let mut gate = None;
        if !self.signal_readers.is_empty() && !self.controls.is_empty() {
            let timers = self.controls.has_instant_timers();
            // Where the search starts: `ta` or the gate signals taken last,
            // then the last instant at which a timer that counts from
            // instants took in a change of its input (nothing switches before
            // it).
            let mut from = self.taken.signals_from(ta);
            let mut taken = 0;
            loop {
                let end = at.unwrap_or(t1);
                let switching = self.first_change(from, end, min_part, w, Self::would_switch_at);
                // The input of a timer that counts from instants changed
                // before the first switching (or within the part, when
                // nothing switches) at an instant where no element switches:
                // the timers take that instant in, and the search starts
                // again from it with their new states (the delay that
                // starts there runs out at a vertex). An input that changes
                // with a switching is taken in by `act`.
                if timers && taken < MAX_TIMER_INSTANTS {
                    let probe = switching.map_or(end, |(lo, _)| lo);
                    if probe > from {
                        let pending = Self::timer_input_changed;
                        if let Some((_, b)) = self.first_change(from, probe, min_part, w, pending) {
                            self.controls
                                .preview_with_overrides(b, &mut w.preview, &w.overrides);
                            self.controls.take_instant(b, &w.preview);
                            from = b;
                            taken += 1;
                            continue;
                        }
                    }
                }
                let (switches, hi) = switching.map_or((false, end), |(_, hi)| (true, hi));
                if switches && hi < t1 - min_part {
                    gate = Some(hi);
                    at = Some(if hi <= ta + min_part { ta } else { hi });
                } else if switches && self.moved.widened(min_part) {
                    self.defer_gates(from, t1, min_part, w);
                }
                break;
            }
        }
        at.map(|at| Scheduled { at, gate })
    }

    /// Notes the gate signals that change after `ta` too close to the grid
    /// point `t1` for an instant of their own (`Moved::defer`).
    fn defer_gates(&mut self, ta: f64, t1: f64, min_part: f64, w: &mut Work) {
        w.vertices.clear();
        if self.controls.has_vertices() {
            self.controls.vertices(ta, t1, &mut w.vertices);
        }
        let (controls, readers, elements) = (&self.controls, &self.signal_readers, &self.elements);
        let (preview, overrides) = (&mut w.preview, &w.overrides);
        self.moved.defer(ta, t1, min_part, &w.vertices, |t| {
            controls.preview_with_overrides(t, preview, overrides);
            let switching = |&&i: &&usize| elements[i].would_switch(preview);
            readers.iter().filter(switching).copied().collect()
        });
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
    /// settled with `probe`, as at a grid point, in the part up to `rest`
    /// (which ends `at_grid_point`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn act(
        &mut self,
        t: f64,
        (rest, at_grid_point): (f64, bool),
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
        let mut acted = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.acted.fill(false);
        let mut reversed = Vec::new();
        let sparks_over = |&(f, _): &(usize, f64)| {
            let e = &self.elements[self.crossings.function(f).0];
            e.damps_after_closing() && e.conducting() == Some(false)
        };
        let mut due = self.located.iter().filter(|l| Some(l.1) <= theta_max);
        let sparked = due.any(sparks_over);
        if self.instant.again && self.located.iter().any(sparks_over) {
            // A gap takes its direction from the last solution, which here is
            // that of the discarded part: solve at the instant itself.
            self.use_alpha(probe.alpha, stages)?;
            self.refresh(&mut matrix.lu, probe.alpha, t, stats)?;
            matrix.alpha = probe.alpha;
            let (stage, at) = trial_at(probe, t, 0.0);
            self.solve(&mut matrix.lu, &stage, at, w, stats)?;
        }
        let mut cut = false;
        if let Some(max) = theta_max {
            // Of the diodes and gaps found at one instant, the gaps come last.
            let due = self.located.iter().filter(|l| l.1 <= max);
            let due = due.map(|l| self.crossings.function(l.0).0);
            let mut now: Vec<usize> = due
                .filter_map(|i| self.diodes.iter().position(|&d| d == i))
                .collect();
            gaps_last(&mut now, |k| self.sparkover_instant(k, &w.x));
            let due = self.located.iter().filter(|l| l.1 <= max);
            let due = due.map(|l| &*self.elements[self.crossings.function(l.0).0]);
            let wait = contacts_wait(self.crossings.contacts_last, due);
            for n in 0..self.located.len() {
                let (function, theta) = self.located[n];
                if theta <= max {
                    let (i, k) = self.crossings.function(function);
                    if wait && self.elements[i].conducting().is_none() {
                        continue;
                    }
                    let is_diode = if let Some(d) = self.diodes.iter().position(|&d| d == i) {
                        if !now.contains(&d) {
                            continue;
                        }
                        if start[d] != 0 {
                            reversed.push(d);
                        }
                        if self.instant.again {
                            self.instant.pin(d, start.len());
                            self.crossings.held.push(function);
                        }
                        changed = true;
                        true
                    } else {
                        false
                    };
                    let before = w.actions.len();
                    self.elements[i].take_event(k, &mut w.actions);
                    cut |= !is_diode && w.actions.len() > before;
                    changed |= w.actions.len() > before;
                    if is_diode || w.actions.len() > before {
                        self.moved.told(i, t);
                        self.touch(i);
                    }
                }
            }
        }
        self.located.clear();
        let tol = command_tolerance(self.h, t);
        let at_zero = w.actions.len();
        if self.places_instants() {
            acted |= self.pre_step(t, tol, &mut w.actions);
        }
        acted |= w.actions.len() > at_zero;
        cut |= acted;
        for (name, action) in w.actions.drain(..) {
            push_event(stats, t, &name, action);
        }
        if let Some(tg) = gate {
            self.taken.signals(tg);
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
                let response = e.read_signals(&w.preview);
                self.moved.told(i, t);
                match response {
                    SignalResponse::Switched(action) => {
                        acted = true;
                        cut = true;
                        let name = e.name().to_string();
                        push_event(stats, t, &name, action);
                        self.touch(i);
                    }
                    // The diode states are settled below.
                    SignalResponse::Fired => {
                        acted = true;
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
        changed |= acted;
        if acted {
            self.guard.acted(t);
        }
        self.instant.jumps = acted || sparked;
        let mut out = GridPoint {
            changed,
            cut,
            ..GridPoint::default()
        };
        if changed {
            self.follow(Kink::Action, t);
            self.crossings.start_valid = false;
            stats.instants_within_steps += 1;
            self.guard.watch(t, self.h);
            self.after_action_all();
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        } else {
            self.crossings.invalidate_if_newly_watching(&self.elements);
        }
        if changed && !self.diodes.is_empty() {
            if self.stage_history {
                // The trial solution lies in the part that follows.
                for e in self.elements.iter_mut() {
                    e.begin_part(t, rest, at_grid_point);
                }
            }
            let taken = self.diode_states();
            // Among short parts the trial solution is as short as they are, and
            // rounding alone can make its matrix singular: a longer one judges the
            // diodes then. (`settle` takes the mark `again`, which that one needs too.)
            let again = self.instant.again;
            let longest = stages.probe_of_part(SAFE_PART).alpha;
            let mut trial = *probe;
            let settled = loop {
                self.instant.again = again;
                let settled = self
                    .use_alpha(trial.alpha, stages)
                    .and_then(|()| self.settle(&mut matrix.lu, stages, &trial, t, w, stats));
                match settled {
                    Err(e)
                        if e.is_refusal()
                            && trial.alpha > longest
                            && matrix.lu.forget_refusals() =>
                    {
                        self.return_to(&taken);
                        trial.alpha = (overshoot::SHORTER * trial.alpha).max(longest);
                    }
                    settled => break settled,
                }
            };
            matrix.alpha = match settled {
                Err(e) if e.is_refusal() => {
                    // With the matrix of the regular stages, as at a grid point.
                    self.return_to(&taken);
                    if !at_grid_point {
                        // Only a short part asked for the refused one.
                        matrix.lu.forget_refusals();
                    }
                    self.settle(&mut matrix.lu, stages, &stages.probe, t, w, stats)?
                }
                settled => settled?,
            };
            out.fresh = true;
            self.diode_events(t, &start, &start_current, stats);
            let now = self.diode_states();
            out.opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            out.opened = opened(&w.instant_states, &now);
            out.cut |= overshoot::closed(&start, &now);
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

    /// The part from `ta` to `te` is kept: the thyristors measure how long their voltage
    /// is in reverse (W278).
    #[inline(always)]
    fn watch_reversals(&mut self, ta: f64, te: f64, w: &Work) {
        if self.reversals_due {
            self.tell_reversals(ta, te, w);
        } else {
            let awaits = |&e: &usize| self.elements[e].awaits_reversal();
            debug_assert!(!self.reversals.iter().any(awaits));
        }
    }

    #[inline(never)]
    fn tell_reversals(&mut self, ta: f64, te: f64, w: &Work) {
        self.reversals_due = false;
        for &e in &self.reversals {
            let e = self.elements[e].as_mut();
            self.reversals_due |= watch_reversal(e, ta, te, &w.x, self.peaks.0);
        }
    }

    /// The stages of the part from `t` that follows what happened at its
    /// start.
    pub(super) fn kind_after(
        &self,
        t: f64,
        after_action: bool,
        opened_at_zero: bool,
        cut: bool,
    ) -> StepKind {
        // See `step`: backward Euler after a diode cut a current under
        // 2S-DIRK, and after a gap sparked over (`damping`). The half steps
        // after states were settled again, and those at the start of a
        // trapezoidal run, are looked at for an overshoot, and short parts go
        // before them (`step_split`):
        // 2S-DIRK in short parts damps the fast mode of a corner by itself.
        if self.damping_of_gap(t) || (opened_at_zero && !cut && !self.damping(t)) {
            StepKind::HalfSteps
        } else if opened_at_zero || self.damping(t) {
            StepKind::HalfStepsAfterCut
        } else if after_action {
            // Before the step that follows short parts: the trapezoidal rule
            // would keep, with a change of sign at every step, what one step
            // of 2S-DIRK leaves of a current that is cut here.
            StepKind::AfterEvent
        } else if self.follows(t) {
            StepKind::AfterCorner
        } else if self.guard.follows(t, self.h) {
            StepKind::Graded
        } else {
            StepKind::Regular
        }
    }

    /// A part from `ta` is solved again from its start: with the changes of their
    /// inputs that the timers took in on the way to its end, a gate would seem to
    /// switch before them.
    fn start_again(&mut self, ta: f64) {
        self.controls.rewind(ta);
        self.crossings.start_valid = false;
        self.located.clear();
    }

    /// Solves the part from `ta` up to the crossing placed at `t_star`. Where its
    /// solution shows a crossing before the fraction `EARLY` of it, the first
    /// place was too late, and the part is solved again up to the earlier one: the
    /// line from the start to a stage does not follow a voltage that a stray
    /// capacitance turns within the stage, and meanwhile the current of a coil has
    /// no path (#421). Returns the earlier instant with the limit of `act` for the
    /// functions left in `located`, or `None` where the first place stays.
    /// `known`: the solution at the start is that of the part, which it is not after
    /// an action. So a part is either placed again or, right after an action, asked in
    /// its inner stages (`Crossings::near_action`), and never both.
    ///
    /// `looks`: the solution is looked at for an overshoot (`attempt_guarded`); where
    /// it has one, `Guard::divide` is set, and nothing else that this returns counts.
    /// `short_parts`: this is one of those that take the place of a step that overshot.
    ///
    /// A part whose matrix is refused takes the stage coefficient of a longer one, as
    /// in `step_split`. Its solution lies ahead of `t_star`, and no crossing is looked
    /// for in it.
    #[allow(clippy::too_many_arguments)]
    fn solve_to_crossing(
        &mut self,
        kind: StepKind,
        (ta, mut t_star, min_part, mut theta_max): (f64, f64, f64, f64),
        known: bool,
        looks: bool,
        short_parts: bool,
        save: &mut bool,
        t1: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Option<(f64, f64)>, SimError> {
        let mut placed = None;
        let mut located = std::mem::take(&mut self.located);
        for round in 0..=PLACED_AGAIN {
            let length = t_star - ta;
            let mut part = stages.part(kind, length / self.h);
            for e in self.elements.iter_mut() {
                e.begin_part(ta, t_star, false);
            }
            let mut wide = length;
            while let Err(e) = self.set_matrix(matrix, part.alpha(), false, ta, stages, stats) {
                if !e.is_refusal() || wide >= self.h {
                    return Err(e);
                }
                if short_parts && matrix.lu.forget_refusals() {
                    // The crossing is taken at the start of the part.
                    self.start_again(ta);
                    self.located = located;
                    matrix.alpha = f64::NAN;
                    return Ok(Some((ta, theta_max)));
                }
                matrix.alpha = f64::NAN;
                wide = wider(wide, self.h);
                part = stages.stiff_part(wide / self.h);
            }
            let stiff = wide > length;
            if stiff {
                for e in self.elements.iter_mut() {
                    e.save();
                }
            }
            // After an action the values at the start of the diodes that wait are known alone.
            let waits = !known && !self.crossings.waiting.is_empty();
            let look = (known || waits) && !stiff && round < PLACED_AGAIN;
            let early = if waits { EARLY_CHARGE } else { EARLY };
            // The values at the start are those of the attempt before, and
            // `w.x` is no longer the solution there.
            self.crossings.start_valid = look;
            self.crossings.earlier = look.then_some(min_part / length);
            let found = self.attempt_guarded(
                matrix,
                stages,
                &part,
                (looks && !stiff).then_some(kind),
                (ta, t_star, false),
                look,
                known,
                look.then_some(early),
                (&mut *save, &[]),
                w,
                stats,
            );
            self.crossings.earlier = None;
            let found = found?;
            if self.guard.divide {
                break;
            }
            if stiff {
                for e in self.elements.iter_mut() {
                    e.keep_share(length / wide);
                }
                self.moved.stiff(ta, t_star, wide);
                self.damp(Damping::StiffPart, ta, t1);
            }
            let Some(theta) = found.filter(|&theta| theta < early) else {
                break;
            };
            if *save {
                self.save(true);
            }
            theta_max = theta + min_part / length;
            let (after, wait) = (theta * length, WAIT * self.h);
            if (self.crossings).ends_too_soon(&self.located, theta, after, wait) {
                self.controls.rewind(ta);
                self.crossings.start_valid = false;
                return Ok(Some((ta, theta_max)));
            }
            t_star = ta + theta * length;
            self.controls.rewind(t_star);
            placed = Some((t_star, theta_max));
            std::mem::swap(&mut located, &mut self.located);
        }
        self.located = located;
        self.crossings.start_valid = false;
        Ok(placed)
    }

    /// One time step with switching instants within it: the actions at the
    /// grid point, then the parts between the instants up to the next grid
    /// point, and the controls there. Built into the time loop, as `step`.
    #[inline(always)]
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
        let found = if at.changed || !self.is_quiet(step, t0) {
            Quiet::No(First::default())
        } else {
            self.quiet_step(step, t0, t1, stages, matrix, w, stats)?
        };
        let split = match found {
            Quiet::Solved => false,
            Quiet::No(first) => {
                self.parts_of_step(step, at, first, false, stages, matrix, w, steady, stats)?
            }
            Quiet::Overshot(first) => {
                self.parts_of_step(step, at, first, true, stages, matrix, w, steady, stats)?
            }
        };
        self.end_of_step(t1, split, call_controller, w, steady, controller, stats)
    }

    /// True for a step from `t0` with the stages of a regular step, where nothing acts at
    /// its start: nothing before it is damped or followed.
    #[inline(always)]
    fn is_quiet(&self, step: u64, t0: f64) -> bool {
        self.guard.ladder.is_none()
            && !self.damping(t0)
            && !self.follows(t0)
            && !self.guard.follows(t0, self.h)
            && (step > 0 || self.undamped_parts.is_empty())
    }

    /// The step from `t0` to `t1` that `is_quiet`, solved as `parts_of_step` would
    /// solve it: most steps need nothing else of it. Where an instant lies in the
    /// step, or it overshot, what was found so far goes to `parts_of_step`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn quiet_step(
        &mut self,
        step: u64,
        t0: f64,
        t1: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<Quiet, SimError> {
        let h = self.h;
        let scheduled = self.next_scheduled(t0, t1, command_tolerance(h, t1), w);
        if scheduled.is_some() {
            return Ok(Quiet::No(First {
                scheduled: Some(scheduled),
                ..First::default()
            }));
        }
        let locate = self.crossings.any_watching(&self.elements);
        self.crossings.start_solved = false;
        self.crossings.near_action = false;
        self.crossings.contacts_last = false;
        let watched = self.guard.watches(t0, h);
        let min_part = if locate || watched {
            self.min_part(t1)
        } else {
            0.0
        };
        self.set_matrix(matrix, stages.alpha(), false, t0, stages, stats)?;
        if !locate && !watched && self.plain && !self.layout.is_whole() {
            self.crossings.start_valid = false;
            let t2 = (step + 2) as f64 * h;
            self.plain_step(&mut matrix.lu, &stages.regular, t0, t1, t2, w, stats)?;
        } else {
            let stop = 1.0 - min_part / (t1 - t0);
            if locate && self.stage_history {
                self.save(false);
            }
            let mut start = Vec::new();
            let found = if watched && self.guard.looks(StepKind::Regular, t0, h, 1.0) {
                self.note_segments(StepKind::Regular);
                start = std::mem::take(&mut w.x_start);
                start.clone_from(&w.x);
                let found = self.attempt_guarded(
                    matrix,
                    stages,
                    &stages.part(StepKind::Regular, 1.0),
                    Some(StepKind::Regular),
                    (t0, t1, true),
                    locate,
                    true,
                    Some(stop),
                    (&mut (locate && self.stage_history), &start),
                    w,
                    stats,
                )?;
                if std::mem::take(&mut self.guard.divide) {
                    w.x.copy_from_slice(&start);
                    w.x_start = start;
                    self.start_again(t0);
                    return Ok(Quiet::Overshot(First {
                        min_part: Some(min_part),
                        ..First::default()
                    }));
                }
                found
            } else if locate {
                let lu = &mut matrix.lu;
                let stages = &stages.regular;
                self.attempt_located(lu, stages, t0, t1, true, true, Some(stop), w, stats)?
            } else {
                self.attempt(&mut matrix.lu, &stages.regular, t0, t1, w, stats)?;
                None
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
                w.x_start = start;
            }
        }
        self.watch_reversals(t0, t1, w);
        self.instant.moves_on();
        self.crossings.held.clear();
        Ok(Quiet::Solved)
    }

    /// The parts of the time step `step`, after the actions `at` its start:
    /// whether it was divided. With `overshot` the step was solved whole and
    /// overshot (`overshoot.rs`), and short parts take its place. With
    /// switching at grid points these are the only parts, and only the zero
    /// crossings within them are placed. `first`: what `quiet_step` found.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn parts_of_step(
        &mut self,
        step: u64,
        at: GridPoint,
        mut first: First,
        overshot: bool,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        stats: &mut RunStats,
    ) -> Result<bool, SimError> {
        let h = self.h;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let on_grid = !self.places_instants();
        let min_part = first.min_part.unwrap_or_else(|| self.min_part(t1));
        // A matrix refused in a part that t = 0+ solved by sums ends the run
        // (`PartLu::failed`). None is asked for with the coefficient of a part
        // this short (`is_short`): that of backward Euler over a whole step stands in
        // for it (`wider`). It too can be refused, and then ends the run.
        let summed = |matrix: &Matrix| matrix.lu.parts.iter().any(|p| p.summed);
        // The trial solution that settles the diode states at the start of
        // the part [t, t1]. Its interval is not made shorter than a part
        // that is always allowed.
        // Among short parts it is as long as the next one: the state of a
        // later time would be contradicted from the start of that part.
        let probe_at = |t: f64, matrix: &Matrix, ladder: &Option<Ladder>| {
            if let Some(l) = ladder {
                stages.probe_of_part((l.next(t, t1) - t).max(2.0 * min_part) / h)
            } else if t == t0 || is_short(t1 - t, min_part) && summed(matrix) {
                stages.probe
            } else {
                stages.probe_of_part(((t1 - t) / h).max(SAFE_PART))
            }
        };
        // The end of the part that starts at t, and whether it is t1.
        let rest_at = |t: f64, ladder: &Option<Ladder>| {
            let end = ladder.map_or(t1, |l| l.next(t, t1));
            (end, end == t1)
        };
        // What the part to be solved next follows: an action at its start
        // (then `w.x` is not the solution there).
        let mut after_action = at.changed;
        let mut opened_at_zero = at.opened_at_zero;
        let mut opened = at.opened;
        let mut cut = at.cut;
        // A state changed since `matrix.lu` was computed.
        let mut dirty = at.changed && !at.fresh;
        let limit = self.instant_limit();
        let mut instants = 0;
        let mut ta = t0;
        // The solution that settled the states at `ta` has the sources of `ta`.
        let mut start_solved = false;
        // A part of this step was discarded at its very start.
        let mut taken_again = false;
        let mut split = false;
        // A part that could not be solved with its own stage coefficient:
        // its start, and the length whose coefficient it takes.
        let mut refused = (f64::NAN, 0.0);
        let mut ladder = self.guard.ladder.take();
        if overshot {
            stats.overshoots += 1;
            ladder = Some(Ladder::new(h, min_part));
        }
        if ladder.is_some() {
            self.guard.watch(t0, h);
            self.guard.follow(t1, h, self.method);
        }
        // The solution at the start of a part that is solved again from there. (Of a
        // whole step in which `quiet_step` found a crossing it is that of the step.)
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
            if placing && !on_grid {
                let scheduled = match first.scheduled.take() {
                    Some(scheduled) => scheduled,
                    None => self.next_scheduled(ta, t1, command_tolerance(h, t1), w),
                };
                if let Some(s) = scheduled {
                    if s.at <= ta {
                        let probe = probe_at(ta, matrix, &ladder);
                        let r = self.act(
                            ta,
                            rest_at(ta, &ladder),
                            None,
                            s.gate,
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
                stats.instant_limit_steps += 1;
                instants += 1;
            }
            // One of the short parts, before the last one of the step.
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
            // The current of a coil that a diode cut makes the first stage of 2S-DIRK
            // and its end go to opposite sides, and the end alone is asked whether the
            // diode should have opened. In a part shorter than the trial that opened
            // it, half steps of backward Euler show it.
            let open = opened_at_zero || short && opened;
            // Among short parts too the half steps follow a sparkover: an error
            // that is small beside the sparkover voltage can take the gap
            // through the zero that its voltage comes close to.
            let half_steps = |l: &Ladder| l.is_shortest(length) || self.damping_of_gap(ta);
            let kind = match &ladder {
                Some(l) if half_steps(l) => StepKind::HalfSteps,
                Some(_) => StepKind::Graded,
                None => self.kind_after(ta, after_action, open, cut),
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
            // `stop`: a crossing later than this is taken at the end of the part. For a
            // whole step it is that of `latest_crossing`, whose lower bound counts only
            // for a solution that reaches less far than `SAFE_PART` of a step.
            let (part, stiff, stop) = if whole {
                (stages.part(kind, 1.0), false, 1.0 - min_part / length)
            } else {
                split = true;
                if short && summed(matrix) {
                    refused = (ta, h);
                    self.damp(reason(), ta, t1);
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
                .crossings
                .latest_with_waits(stop, min_part / length, rung);
            if !whole || (self.stage_history && (instants > 0 || ladder.is_some())) {
                for e in self.elements.iter_mut() {
                    e.begin_part(ta, te, te == t1);
                }
            }
            // The sums of a floating part (`charge.rs`) lower its condition, and with it
            // `min_part`: a rest of up to `SAFE_PART` that used to be shorter than that
            // would no longer be damped, and what alternates in such a part would stay
            // where actions go on (`Follow`).
            let near = !whole
                && is_short(length, SAFE_PART * h)
                && self.layout.parts.iter().any(|p| p.guard.floated());
            if after_action && te == t1 && (short || near) {
                self.damp(Damping::ShortRest, ta, t1);
            }
            let locate = placing && self.crossings.any_watching(&self.elements);
            let stages_now = part.stages();
            // A stage before the last one that commits changes what the
            // part starts from.
            let share = if whole { 1.0 } else { length / h };
            let looks = ladder.is_none() && !stiff && self.guard.looks(kind, ta, h, share);
            let kept = short || stiff || ladder.is_some();
            let mut save = kept
                || locate
                    && (self.stage_history
                        || stages_now[..stages_now.len() - 1].iter().any(|s| s.commit));
            // (`quiet_step` saved them before it solved the step.)
            if save && first.crossing.is_none() {
                self.save(false);
            }
            if first.crossing.is_none() && (kept || looks) {
                start.clone_from(&w.x);
            }
            self.crossings.start_solved = after_action && start_solved;
            // Among short parts the trial that settled the states was as short as the
            // part, but for the shortest ones.
            let near = !whole && after_action && length < SAFE_PART * h;
            self.crossings.near_action =
                near && ladder.as_ref().is_none_or(|l| l.is_shortest(length));
            self.crossings.contacts_last =
                near || !whole && ladder.is_some() && length < SAFE_PART * h;
            if stiff {
                self.row_share = Some(length / refused.1);
            }
            let made = self.set_matrix(matrix, part.alpha(), dirty, ta, stages, stats);
            let mut refusal = false;
            // The step after t = 0 where not every island takes half steps.
            // One with an instant in it is solved with half steps in all. It is a
            // whole step: a matrix refused in it, or an error, ends the run.
            let mut mixed = step == 0
                && whole
                && !after_action
                && !self.undamped_parts.is_empty()
                && !self.follows(ta);
            let start_x = if mixed && locate {
                w.x.clone()
            } else {
                Vec::new()
            };
            if mixed
                && made.is_ok()
                && self.start_step(&mut matrix.lu, stages, ta, te, locate, w, stats)?
            {
                mixed = false;
                w.x.clone_from(&start_x);
                for e in self.elements.iter_mut() {
                    e.restore();
                    e.save();
                }
            }
            // A short part had too large an error.
            let mut again = false;
            self.guard.short_parts = ladder.is_some();
            let solved = if let Err(e) = made {
                refusal = true;
                Err(e)
            } else if first.crossing.is_some() {
                Ok(first.crossing.take())
            } else if whole
                && kind == StepKind::Regular
                && !locate
                && !self.guard.watches(t0, h)
                && self.plain
                && !self.layout.is_whole()
            {
                // A whole step without an action at its start and without
                // zero crossings to look for: the parts on their own.
                self.crossings.start_valid = false;
                let t2 = (step + 2) as f64 * h;
                self.plain_step(&mut matrix.lu, stages_now, ta, te, t2, w, stats)
                    .map(|()| None)
            } else if mixed {
                Ok(None)
            } else {
                let known = !after_action || start_solved;
                self.note_segments(kind);
                match ladder.as_mut().filter(|_| !stiff) {
                    Some(l) => {
                        let tried = self.attempt_short(
                            &mut matrix.lu,
                            stages_now,
                            l,
                            (ta, te, te == t1),
                            locate,
                            known,
                            stop,
                            w,
                            stats,
                        );
                        tried.map(|found| {
                            again = found.is_none();
                            found.flatten()
                        })
                    }
                    None => self.attempt_guarded(
                        matrix,
                        stages,
                        &part,
                        looks.then_some(kind),
                        (ta, te, te == t1),
                        locate,
                        known,
                        Some(stop),
                        (&mut save, &start),
                        w,
                        stats,
                    ),
                }
            };
            if stiff {
                self.row_share = None;
            }
            dirty = false;
            let found = match solved {
                Ok(found) => found,
                Err(e)
                    if rung
                        && !stiff
                        && e.is_refusal()
                        && matrix.lu.forget_refusals()
                        && ladder.as_mut().is_some_and(|l| {
                            l.too_short(length, self.method == openkeito_model::Method::Trapezoidal)
                        }) =>
                {
                    // Rounding alone makes the matrix of so short a part
                    // singular: the part is made longer.
                    self.save(true);
                    w.x.copy_from_slice(&start);
                    self.start_again(ta);
                    self.guard.follow_no_more();
                    matrix.alpha = f64::NAN;
                    dirty = true;
                    continue;
                }
                // A whole step, also as the last of the short parts, has no longer
                // one to take the coefficient of: its error ends the run.
                Err(_) if !whole && (kept || refusal) && !(stiff && refused.1 >= h) => {
                    if ladder.is_some() {
                        matrix.lu.forget_refusals();
                    }
                    // The matrix of the part is singular to rounding (which that
                    // of a longer one need not be, nor that of the whole step), or
                    // its operating points do not settle: the part is solved
                    // again with the stage coefficient of a longer one. The
                    // trial leaves nothing: neither what its stages committed,
                    // nor its solution, nor its factors. (A refused matrix has
                    // solved nothing yet.)
                    if kept {
                        for e in self.elements.iter_mut() {
                            e.restore();
                        }
                        w.x.copy_from_slice(&start);
                    }
                    // The search for the end of the part begins again: with the
                    // changes of their inputs that the timers took in on the way
                    // to it, a gate would seem to switch before them.
                    self.start_again(ta);
                    matrix.alpha = f64::NAN;
                    dirty = true;
                    let before = if stiff { refused.1 } else { length };
                    refused = (ta, wider(before, h));
                    self.damp(reason(), ta, t1);
                    continue;
                }
                Err(e) => return Err(e),
            };
            if std::mem::take(&mut self.guard.divide) {
                stats.overshoots += 1;
                self.guard.follow(t1, h, self.method);
                ladder = Some(Ladder::new(h, min_part));
                again = true;
            }
            if again {
                w.x.copy_from_slice(&start);
                self.start_again(ta);
                continue;
            }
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
                    // In a part shorter than the shortest one, `min_part` reaches
                    // past its end: what contradicts its state only there would act
                    // here too, and the next trial would take it back, up to the
                    // limit of the instants. (Such a part is never placed again.)
                    let mut theta_max = if short {
                        theta.max(0.0)
                    } else {
                        theta + min_part / length
                    };
                    if t_star > ta {
                        split = true;
                        let places = (ta, t_star, min_part, theta_max);
                        let known = !after_action;
                        let placed = self.solve_to_crossing(
                            kind,
                            places,
                            known,
                            looks,
                            ladder.is_some(),
                            &mut save,
                            t1,
                            stages,
                            matrix,
                            w,
                            stats,
                        )?;
                        if std::mem::take(&mut self.guard.divide) {
                            stats.overshoots += 1;
                            self.guard.follow(t1, h, self.method);
                            ladder = Some(Ladder::new(h, min_part));
                            w.x.copy_from_slice(&start);
                            self.start_again(ta);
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
                        self.watch_reversals(ta, t_star, w);
                        self.instant.moves_on();
                        self.crossings.moves_on();
                    }
                    self.instant.again = again;
                    let probe = probe_at(t_star, matrix, &ladder);
                    let r = self.act(
                        t_star,
                        rest_at(t_star, &ladder),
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
                    cut |= r.cut;
                    if r.changed {
                        opened = r.opened;
                        dirty = !r.fresh;
                    }
                    self.instant.again = false;
                    if r.changed {
                        start_solved = r.fresh && again;
                    }
                    ta = t_star;
                }
                _ => {
                    // The part is solved. Crossings near its end are left
                    // to the grid point, or taken with the instant that
                    // ends the part.
                    if stiff {
                        for e in self.elements.iter_mut() {
                            e.keep_share(length / refused.1);
                        }
                        // The signals of the elements, of the states kept.
                        self.measure_signals(w);
                        self.moved.stiff(ta, te, refused.1);
                    }
                    self.watch_reversals(ta, te, w);
                    self.instant.moves_on();
                    self.crossings.moves_on();
                    if te == t1 {
                        if let Some(l) = ladder {
                            let (rest, lost) = l.end_step(h);
                            self.guard.ladder = rest;
                            stats.unresolved += u64::from(lost);
                        }
                        break;
                    }
                    if rung && found.is_none() {
                        // Nothing happens between two short parts.
                        start_solved = false;
                        after_action = false;
                        opened_at_zero = false;
                        (opened, cut) = (false, false);
                        ta = te;
                        continue;
                    }
                    let probe = probe_at(te, matrix, &ladder);
                    let r = self.act(
                        te,
                        rest_at(te, &ladder),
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
                    opened = r.opened;
                    cut = r.cut;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    if taken_again && !r.changed && !self.after_corner(te) {
                        // The step is divided without an action: at a corner of a
                        // source, or where a gate or another signal changes. What
                        // the settling at the same instant again put right conducts
                        // now, and at a corner the current of a capacitance or the
                        // voltage of an inductance jumps: the trapezoidal rule would
                        // ring about the solution and 2S-DIRK overshoot it. After a
                        // corner the trapezoidal rule takes the stages of
                        // `corners.rs` instead.
                        self.damp(Damping::SettledAgain, te, t1);
                    }
                    start_solved = false;
                    ta = te;
                }
            }
        }
        self.guard.short_parts = false;
        Ok(split)
    }
}

#[cfg(test)]
mod tests {
    use super::{command_tolerance, crossing, latest_crossing, shortest_part, At, Crossings};

    /// Told of their reverse voltage are the thyristors whose turn-off time is shorter than 5 us, and
    /// none with `grid`, also not in the short parts of a step (W278).
    #[test]
    fn reversals_are_watched_where_instants_are_placed() {
        for (switching, watched) in [("interpolated", vec!["T0", "T1"]), ("grid", vec![])] {
            let model = serde_json::json!({"format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5, "switching": switching},
                "components": [
                    {"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                        "waveform": {"type": "dc", "value": 1.0}},
                    {"type": "thyristor", "name": "T0", "nodes": ["a", "b"], "gate": "g"},
                    {"type": "thyristor", "name": "T1", "nodes": ["a", "b"], "gate": "g",
                        "turn_off_time_s": 4.9e-6},
                    {"type": "thyristor", "name": "T2", "nodes": ["a", "b"], "gate": "g",
                        "turn_off_time_s": 5e-6},
                    {"type": "diode", "name": "D", "nodes": ["a", "b"]},
                    {"type": "resistor", "name": "R", "nodes": ["b", "gnd"], "resistance_ohm": 1.0}],
                "controls": [{"type": "constant", "name": "g", "value": 1.0}],
                "outputs": [{"type": "node_voltage", "node": "b"}]});
            let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
            let sim = crate::Simulator::from_model(&loaded.model).unwrap();
            let names = sim.reversals.iter().map(|&e| sim.elements[e].name());
            assert_eq!(names.collect::<Vec<_>>(), watched, "{switching}");
        }
    }

    #[test]
    fn the_tolerance_of_a_command_is_the_shortest_part_of_a_sound_circuit() {
        for h in [1e-9, 5e-8, 1e-6, 2e-5, 1e-3] {
            // From the start to where the rounding of the time is above 1e-6 of a step.
            for steps in [0.0, 1.0, 12345.0, 1e6, 1.1e9, 1.2e9, 1e10, 1e13] {
                let t = steps * h;
                let (own, shortest) = (command_tolerance(h, t), shortest_part(1.0, h, t));
                assert_eq!(own.to_bits(), shortest.to_bits(), "h = {h}, t = {t}");
            }
        }
    }

    /// A state settled over a longer trial than the part can contradict it at its
    /// start, and is taken there; one that a stage read over 0.05 of a step or more
    /// ahead is not.
    #[test]
    fn a_short_part_takes_a_crossing_at_its_start() {
        let at = |length: f64, reach: f64| latest_crossing(0.05, length, reach, 1.0);
        assert!((at(0.5, 0.5) - 0.9).abs() < 1e-12);
        assert!(at(1e-3, 1e-3) > 0.0);
        assert!(at(1e-3, 1e-2) > 0.0);
        assert!(at(1e-3, 0.05) < 0.0);
        assert!(at(1e-3, 0.4) < 0.0);
    }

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
        // Three stages (at 0.2 and 0.5): in the interval where the sign
        // changes, whatever the values outside it.
        let three = super::crossing_of_three;
        assert!((three(Some(9.0), (0.2, 7.0), (0.5, 1.0), -4.0) - 0.6).abs() < 1e-15);
        assert!((three(Some(9.0), (0.2, 1.0), (0.5, -0.5), -4.0) - 0.4).abs() < 1e-15);
        assert!((three(Some(1.0), (0.2, -1.0), (0.5, -2.0), -4.0) - 0.1).abs() < 1e-15);
        assert_eq!(three(Some(-1.0), (0.2, -1.0), (0.5, -2.0), -4.0), 0.0);
        // A function that was not armed at the start (infinity) counts as
        // unknown there.
        assert!((crossing(Some(f64::INFINITY), Some((0.5, 1.0)), -1.0) - 0.75).abs() < 1e-15);
    }

    #[test]
    fn a_crossing_after_the_end_of_a_part_is_not_in_it() {
        // A part of 0.1 of the length that its solution belongs to.
        let mut located = vec![(0, 0.05), (1, 0.2), (2, 1.0), (3, 0.0)];
        super::within_part(0.1, false, &mut located);
        // Halfway through the part, after it, unknown, at its start.
        assert_eq!(located, [(0, 0.5), (2, 1.0), (3, 0.0)]);
        // The longer part ends before the trial that settled the states.
        super::within_part(1.0, true, &mut located);
        assert_eq!(located, [(0, 0.5), (2, 0.0), (3, 0.0)]);
    }

    #[test]
    fn the_coefficient_of_a_refused_part_goes_up_to_that_of_a_step() {
        // By tens up to the shortest part, then doubled, and it ends.
        let mut spans = vec![2e-4];
        while *spans.last().unwrap() < 1.0 {
            spans.push(super::wider(*spans.last().unwrap(), 1.0));
        }
        let expected = [2e-4, 2e-3, 0.02, 0.05, 0.1, 0.2, 0.4, 0.8, 1.0];
        assert_eq!(spans.len(), expected.len());
        for (a, b) in spans.iter().zip(expected) {
            assert!((a - b).abs() < 1e-12, "{spans:?}");
        }
        assert!(super::is_short(0.045, 0.05) && !super::is_short(0.05, 0.05));
    }

    /// In a short part after an action, an element that blocks but contradicts that in
    /// an inner stage is taken there, also when it agrees again at the end. One that
    /// conducts is not, and neither is one in a part that `near_action` does not mark.
    #[test]
    fn an_inner_stage_shows_what_should_have_conducted_after_an_action() {
        let locate =
            |near_action: bool, conducts: bool, first: f64, second: f64, stages: &[f64]| {
                let c = Crossings {
                    start: vec![[f64::NAN, 0.0]],
                    stage: vec![[first, 0.01]],
                    second: vec![[second, 0.01]],
                    end: vec![[1.0, 0.01]],
                    near_action,
                    conducts: vec![conducts],
                    ..Default::default()
                };
                let mut out = Vec::new();
                c.locate(false, stages, &mut out);
                (out, c.against(At::Stage) || c.against(At::Second))
            };
        let (two, three) = (&[0.3][..], &[0.2, 0.6][..]);
        assert_eq!(locate(true, false, -1.0, 1.0, two), (vec![(0, 0.0)], true));
        assert_eq!(
            locate(true, false, -1.0, -1.0, three),
            (vec![(0, 0.0)], true)
        );
        // The second stage alone: it held up to the first.
        assert_eq!(
            locate(true, false, 1.0, -1.0, three),
            (vec![(0, 0.2)], true)
        );
        // Rounding, a conducting element, any other part, one stage.
        assert_eq!(locate(true, false, -0.005, 1.0, two), (vec![], true));
        assert_eq!(locate(true, true, -1.0, 1.0, two), (vec![], false));
        assert_eq!(locate(false, false, -1.0, 1.0, two), (vec![], false));
        assert_eq!(locate(true, false, 1.0, 1.0, &[]), (vec![], false));
    }

    #[test]
    fn a_function_that_holds_again_at_the_end_crossed_zero_before_an_earlier_stage() {
        // [value, threshold] at the start, after the stages and at the end.
        let of = |start: f64, first: f64, second: f64, end: f64| Crossings {
            start: vec![[start, 0.01]],
            stage: vec![[first, 0.01]],
            second: vec![[second, 0.01]],
            end: vec![[end, 0.01]],
            ..Default::default()
        };
        let located = |c: &Crossings, known: bool, stages: &[f64]| {
            let mut out = Vec::new();
            c.locate(known, stages, &mut out);
            out.first().map(|l| l.1)
        };
        let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 1e-15, "{a:?}");
        let (two, three) = ([0.4], [0.2, 0.5]);
        near(located(&of(1.0, -3.0, 0.0, 3.0), true, &two), 0.1);
        near(located(&of(1.0, -1.0, 2.0, 3.0), true, &three), 0.1);
        near(located(&of(3.0, 1.0, -1.0, 3.0), true, &three), 0.35);
        // Within the threshold, where the start already contradicts the state,
        // and where the start is not known.
        assert_eq!(located(&of(1.0, -0.009, -0.009, 3.0), true, &three), None);
        assert_eq!(located(&of(-1.0, -1.0, -1.0, 3.0), true, &three), None);
        assert_eq!(located(&of(1.0, -1.0, 2.0, 3.0), false, &three), None);
        // What contradicts the state at the end is placed as before.
        near(located(&of(1.0, 1.0, 1.0, -1.0), true, &three), 0.75);
        // The thresholds are asked for only where a stage has turned.
        assert!(of(1.0, -1.0, 2.0, 3.0).turned(At::Stage));
        assert!(!of(1.0, -1.0, 2.0, 3.0).turned(At::Second));
        assert!(!of(-1.0, -1.0, 2.0, 3.0).turned(At::Stage));
    }

    #[test]
    fn only_a_function_that_held_at_the_start_crosses_zero_earlier() {
        // Five functions of a part that ends at a crossing found before. The first
        // holds at the start, the second contradicts the state there, the third
        // holds within its threshold, the fourth by so little that the crossing
        // lies within the shortest part, and the last is that of a gap.
        let of = |earlier: Option<f64>| Crossings {
            start: [1.0, -1.0, 0.005, 0.011, 1.0].map(|v| [v, 0.0]).to_vec(),
            stage: vec![[-1.0, 0.0]; 5],
            end: vec![[-3.0, 0.01]; 5],
            earlier,
            gaps: vec![false, false, false, false, true],
            ..Default::default()
        };
        let located = |c: Crossings| {
            let mut out = Vec::new();
            c.locate(true, &[0.4], &mut out);
            out.iter().map(|l| l.0).collect::<Vec<_>>()
        };
        assert_eq!(located(of(None)), [0, 1, 2, 3, 4]);
        assert_eq!(located(of(Some(1e-3))), [0, 3]);
        assert_eq!(located(of(Some(0.01))), [0]);
    }

    #[test]
    fn after_an_action_only_the_start_of_a_diode_that_waits_is_known() {
        // Both functions contradict the state from the first stage on. The value of the first
        // at the start is left from an earlier part; the second waits with 100 V.
        let c = Crossings {
            start: vec![[50.0, 0.0]; 2],
            stage: vec![[-100.0, 0.0]; 2],
            second: vec![[f64::INFINITY, 0.0]; 2],
            end: vec![[-300.0, 0.01]; 2],
            waiting: vec![(1, 100.0)],
            earlier: Some(1e-3),
            ..Default::default()
        };
        let mut out = Vec::new();
        c.locate(false, &[0.4], &mut out);
        assert_eq!(out, [(1, 0.2)]);
    }

    #[test]
    fn a_diode_that_waits_is_found_however_early_it_is_forward() {
        // Both are forward after 1e-9 of the part, before the shortest place that counts for
        // the first, which held at the start and does not wait.
        let c = Crossings {
            start: vec![[1.0, 0.0]; 2],
            stage: vec![[-1e9, 0.0]; 2],
            second: vec![[f64::INFINITY, 0.0]; 2],
            end: vec![[-3e9, 0.01]; 2],
            waiting: vec![(1, 1.0)],
            earlier: Some(1e-3),
            ..Default::default()
        };
        let mut out = Vec::new();
        c.locate(true, &[1.0], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 1);
        let theta = out[0].1;
        assert!((theta - 1e-9).abs() < 1e-15);
        // A crossing counts up to 0.2 of the part, or within the shortest part of its start.
        for (shortest, latest) in [(0.1, 0.2), (0.6, 0.6), (3.0, 1.0)] {
            assert_eq!(c.latest_with_waits(0.2, shortest, false), latest);
            assert_eq!(c.latest_with_waits(0.2, shortest, true), 1.0);
            for rung in [false, true] {
                let none = Crossings::default();
                assert_eq!(none.latest_with_waits(0.2, shortest, rung), 0.2);
            }
        }
        // It closes at the start below the shortest wait, and only where it is the first.
        assert!(c.ends_too_soon(&out, theta, theta, 1e-3));
        assert!(!c.ends_too_soon(&out, theta, 2e-3, 1e-3));
        assert!(!c.ends_too_soon(&[(0, 1e-9), (1, 1e-4)], 1e-9, 1e-9, 1e-3));
    }
}
