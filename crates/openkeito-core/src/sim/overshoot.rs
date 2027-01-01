//! A stage that overshoots into a branch that lets the current (or the
//! voltage) pass only one way, and the short parts that take its place.
//!
//! A stage with `c != 0` starts from `y* = y_start + (c / alpha) f_prev`. When
//! a state decays within a small part of the step, as the current of an
//! inductor that a switch has cut does in the blocking resistances, `f_prev`
//! belongs to a transient that is over, and `y*` lies on the other side of
//! the solution: `y1 - sqrt(2) (y_start - y1)` in the second stage of 2S-DIRK,
//! `y_start + (h / 2) f_prev` under the trapezoidal rule. A linear circuit
//! takes that back, since what made the decay fast acts on both sides. A
//! diode does not: the current of `-sqrt(2)` times the old one flows on
//! through it, and the voltage of a capacitor stays reversed behind it.
//!
//! `Guard::overshoots` finds such a step from two signs that come together:
//! a state whose derivative has fallen below `STOPPED` of the one the stage
//! starts from, or has turned round, and that `y*` missed by more than
//! `SIGNIFICANT` of the largest value of that state; and an element that now
//! is in another state than the one `f_prev` belongs to (a nonlinear resistor
//! in another segment, a diode that the solution contradicts).
//!
//! Neither sign says what the state does in the step. With a capacitance
//! beside the diode, if only that of a winding, the current swings to the
//! other side and is kept there: the reversal is real, and a rule that takes
//! every overshoot to zero (two backward-Euler half steps) is as wrong as the
//! step was. The step is therefore solved again in short parts (`Ladder`),
//! whose lengths follow from their error: they resolve the decay or the
//! oscillation, and grow to the end of the step. Where they are still short
//! there, the next step begins with them: a whole step would take away what
//! still oscillates. A current that comes to zero in the step, as at any
//! commutation, can show both signs as well; the short parts place that zero.
//!
//! Backward-Euler half steps hide an overshoot (`StepKind::hides_overshoot`):
//! they bring the state to rest whether it decays or swings. Where a state came
//! to rest in them (`Guard::rests`), a step of 2S-DIRK that is discarded tells
//! whether it overshoots. Under the trapezoidal rule they follow every action.
//! The short parts are steps of 2S-DIRK under both methods.

use openkeito_model::Method;

use super::stages::StepKind;
use crate::element::{Element, Stage, State};

/// The part of the derivative at the start of a stage below which the one at
/// its end counts as that of a transient that is over.
const STOPPED: f64 = 0.1;
/// The part of the largest value of a state by which the start of the stage
/// has to miss its solution.
const SIGNIFICANT: f64 = 1e-4;
/// The same over its value at the start of the step: what a transient that is
/// over within the step took away, an overshoot misses by 2.4 times.
const CHANGED: f64 = 0.1;
/// The part of its derivative over the first backward-Euler half step that a
/// state that came to rest has left over the second one. It is `1 / (1 + x)`
/// with `x = h / (2 tau)`, and 2S-DIRK overshoots from `h / tau = 2.41` on
/// (0.45); an oscillation comes to rest later.
const RESTED: f64 = 0.6;
/// What rounding leaves of the largest current (or voltage) of the states: a
/// state that never was larger is measured by this, and no step is solved
/// again for an overshoot below it.
const ROUNDING: f64 = 1e-9;

/// The length of the first short part tried, over that of the step. Its error
/// decides: with a shorter or a longer first one the parts are soon the same.
const FIRST: f64 = 1.0 / 1024.0;
/// The shortest one, over the step: an oscillation whose half swing is a
/// thousandth of the step is still followed, and the matrix of a part grows
/// ill-conditioned with 1 / d at least. (Never below twice the shortest part of a
/// split step, `shortest_part`.)
const SHORTEST: f64 = 1e-4;
/// The largest error of a short part (`Guard::too_long`). It is
/// `gamma (1 - gamma) (w d)^2` for an oscillation of the angular frequency `w`
/// over a part of the length `d`, so `w d <= 0.44`: 7 parts or more per half
/// swing, with an error of the third order, `0.04 (w d)^3`, below 3.4e-3 each.
const LARGEST_ERROR: f64 = 4e-2;
/// A state that comes to rest in a short part is measured by its values since the
/// last command or signal (`Rest`) in the parts that begin at most this many times their own
/// length after it. 2S-DIRK overshoots a decay in a part longer than `1 + sqrt(2)` of
/// its time constants, and 4.8 of them later 0.8 % of it is left: what comes to rest
/// later than that is an oscillation, which need not be followed because it is small.
const REST_PARTS: f64 = 2.0;
/// A part whose error is too large is taken again with this length over its
/// own.
pub(super) const SHORTER: f64 = 0.125;
/// The error that a whole step would have (`Ladder::end_step`) above which an
/// oscillation that is given up is lost: as large as the state itself. A half
/// swing then is shorter than 1.4 steps.
const LOST: f64 = 1.0;
/// The error of a decay from which 2S-DIRK overshoots it: `gamma |f_2 - f_1| d`
/// at `d / tau = 1 + sqrt(2)`, where its stability function changes its sign.
const OVERSHOT: f64 = std::f64::consts::SQRT_2 - 1.0;
/// The ratio of the slopes of two segments of a characteristic above which one
/// of them lets pass what the other stops.
const OTHER_SLOPE: f64 = 3.0;
/// After this many parts, tried or taken, an oscillation is no longer followed:
/// the parts grow whatever their error.
const MOST_PARTS: u32 = 64;
/// The largest number of steps after the one that overshot that are solved in
/// short parts because it still oscillates.
const MOST_STEPS: u32 = 32;

/// By how much the start of `stage` misses a state whose derivative stopped
/// or turned round; 0 for one that goes on changing, and for one that turned
/// round faster than it went. What a transient that is over leaves is at most
/// `sqrt(2)` of its derivative, the other way: something else, as a wave that
/// arrived, drives that state.
fn missed(stage: &Stage, s: &State) -> f64 {
    let turned = s.f.abs() > 2.0 * s.f_prev.abs();
    if s.f * s.f_prev < STOPPED * s.f_prev * s.f_prev && !turned {
        (stage.c / stage.alpha * (s.f_prev - s.f)).abs()
    } else {
        0.0
    }
}

/// The error of a state over a part of 2S-DIRK (`Guard::too_long`); `size` is its
/// largest value before.
fn first_order(stage: &Stage, s: &State, size: f64) -> f64 {
    (s.f - s.f_prev).abs() / stage.alpha / size.max(s.end.abs())
}

/// The largest error of the voltages and of the currents.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Error([f64; 2]);

impl Error {
    fn add(&mut self, stage: &Stage, s: &State, size: f64) {
        let kind = &mut self.0[usize::from(s.is_current)];
        *kind = kind.max(first_order(stage, s, size));
    }

    pub fn largest(self) -> f64 {
        self.0[0].max(self.0[1])
    }

    /// The larger one of each kind.
    fn with(self, other: Error) -> Error {
        Error([self.0[0].max(other.0[0]), self.0[1].max(other.0[1])])
    }

    /// Voltages and currents change alike, as in an oscillation. In a decay
    /// only one of them does.
    fn of_both(self) -> f64 {
        self.0[0].min(self.0[1])
    }
}

/// True when the state stays where the start of the stage put it, more or
/// less: behind a nonlinear resistor that now is in a segment that stops the
/// way back. In one that lets it back, the stage has taken the overshoot back
/// itself, faster than it came.
fn stays(s: &State) -> bool {
    s.f.abs() <= s.f_prev.abs()
}

/// True when the derivative `f_prev` of the stage before is not that with
/// which the step began, `f_start`: the state began to change in the step or
/// just before it, or changes fast. A state that goes on as before and comes
/// to a diode is no overshoot.
fn jumped(s: &State, f_start: f64) -> bool {
    (s.f_prev - f_start).abs() > 0.5 * s.f_prev.abs()
}

/// What an attempt at a step looks for in its last solution, before it
/// advances the elements over it. When it finds it, the step is discarded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Look {
    #[default]
    Nothing,
    /// An overshoot (`Guard::overshoots`).
    Overshoot,
    /// A state that came to rest in half steps (`StepKind::hides_overshoot`).
    Rest,
    /// An overshoot, in a solution that is discarded in any case
    /// (`Guard::tried`).
    Trial,
    /// A short part that is too long (`Guard::too_long`).
    Error,
}

/// The largest values of the states so far.
#[derive(Default)]
struct Largest {
    /// Of all voltages and of all currents.
    kinds: [f64; 2],
    /// Of every state, in the order in which the elements give them.
    own: Vec<f64>,
}

impl Largest {
    /// Takes in the start of state `n` and returns what the state is measured
    /// by. A state of its own size: a coil of 1 A beside a circuit of 20 kA is
    /// judged as it is alone, whether or not a line divides the two.
    fn take(&mut self, n: usize, is_current: bool, start: f64) -> f64 {
        if self.own.len() <= n {
            self.own.resize(n + 1, 0.0);
        }
        let kind = &mut self.kinds[usize::from(is_current)];
        *kind = kind.max(start.abs());
        self.own[n] = self.own[n].max(start.abs());
        self.own[n].max(ROUNDING * *kind).max(f64::MIN_POSITIVE)
    }

    /// The overshoot of a state, measured by `size` (`take`), above which a
    /// step is solved again.
    fn least(&self, s: &State, size: f64) -> f64 {
        (SIGNIFICANT * size)
            .max(CHANGED * s.start.abs())
            .max(ROUNDING * self.kinds[usize::from(s.is_current)])
    }
}

/// The states since the last command or signal, or since the start of the step or part that
/// overshot: a transient that takes one of them to rest began there.
#[derive(Default)]
struct Rest {
    began: f64,
    /// The largest value of every state since then.
    largest: Vec<f64>,
    /// No short part was solved since then.
    new: bool,
    /// The part that is solved begins early enough after it (`REST_PARTS`).
    asked: bool,
}

impl Rest {
    fn begin(&mut self, t: f64) {
        self.began = t;
        self.largest.clear();
    }

    /// The error of state `n` where it came to rest in a part, over its largest
    /// value since then, and 0 elsewhere. `least` is what rounding leaves.
    fn error(&mut self, n: usize, stage: &Stage, s: &State, least: f64) -> f64 {
        if self.largest.len() <= n {
            self.largest.resize(n + 1, 0.0);
        }
        self.largest[n] = self.largest[n].max(s.start.abs());
        let size = self.largest[n];
        let seen = (SIGNIFICANT * size).max(CHANGED * s.start.abs()).max(least);
        if self.asked && missed(stage, s) > seen {
            first_order(stage, s, size.max(least))
        } else {
            0.0
        }
    }
}

/// What is watched in a circuit or in a part.
#[derive(Default)]
pub(super) struct Guard {
    /// The elements with states (`Element::states`).
    states: Vec<usize>,
    /// The nonlinear resistors (`Element::curve`), and their segments in the
    /// stage before.
    curves: Vec<usize>,
    segments: Vec<(f64, f64)>,
    /// The contacts that open at a current zero or close at a voltage zero, and
    /// those of them that wait for it (`wait`).
    contacts: Vec<usize>,
    waiting: Vec<usize>,
    waited: bool,
    /// The start of a step that does not look for an overshoot (`late`).
    late_at: Option<f64>,
    /// With switching at grid points: a diode closed at the grid point at which
    /// the step begins, up to a step after its voltage had turned round. The
    /// excess of that voltage never was, and neither was the current that it
    /// drives through the contacts: one that waits for its current zero must
    /// not open on it within the short parts, and acts at grid points only.
    pub excess: bool,
    /// There are diodes, thyristors or gaps.
    diodes: bool,
    /// The step has three stages (`StepKind::AfterCorner`). The last one starts
    /// from 1.46 times the derivative of the one before, the other way: where a
    /// nonlinear resistor stopped a current in the step, the voltage of its coil
    /// at the end is up to 1.46 times the one that brought the current down, or
    /// lies between those before and after where only the last stage reaches
    /// the end, and the trapezoidal rule keeps either with a change of sign at every
    /// step. Neither is an overshoot of the current. The step is solved again
    /// wherever a resistor changed its segment in it: against the start of the
    /// step, since the current can end in the first stage, and in every stage,
    /// since it can end in the second and flow again in the third.
    pub three_stages: bool,
    /// One was in another segment after a stage before the last (`pass`).
    passed: bool,
    /// The time up to which the whole steps look for an overshoot (`watch`).
    until: f64,
    /// The time up to which the steps are those of 2S-DIRK (`follow`).
    graded_until: f64,
    /// The short parts with which the next step goes on.
    pub ladder: Option<Ladder>,
    largest: Largest,
    /// The derivatives with which the step began, taken in its first stage;
    /// empty when it has one, and without diodes.
    began: Vec<f64>,
    /// What `Look::Trial` found.
    pub tried: bool,
    /// The step that was discarded is to be solved in short parts.
    pub divide: bool,
    /// The error of the last part that was looked at, and the largest one that a
    /// short part may have.
    pub error: Error,
    pub largest_error: f64,
    /// The short part ends the step.
    pub ends_step: bool,
    /// What a state that comes to rest in a short part is also measured by
    /// (`too_long`).
    rest: Rest,
    /// The step is being solved in short parts: their largest voltage and
    /// current do not count for the thresholds of the diodes. A coil that a
    /// contact cuts drives its whole current through the blocking resistances in
    /// them, 1 MV and more for less than a thousandth of a step, which a step
    /// without short parts seldom shows. 1e-6 of that would keep a diode of a
    /// circuit of some 100 V from conducting for the rest of the run. While such a part
    /// is solved, its own solution sets the thresholds; what lasts counts in
    /// the next step.
    pub short_parts: bool,
}

impl Guard {
    /// The elements `of` those of the circuit, whose steps have the length `h`.
    pub fn new(
        elements: &[Box<dyn Element>],
        of: impl Iterator<Item = usize>,
        diodes: bool,
        h: f64,
    ) -> Guard {
        let mut guard = Guard {
            diodes,
            ..Guard::default()
        };
        guard.watch(0.0, h);
        for i in of {
            if elements[i].has_states() {
                guard.states.push(i);
            }
            if elements[i].curve().is_some() {
                guard.curves.push(i);
            }
            if elements[i].event_count() > 0 && !elements[i].always_watching_events() {
                guard.contacts.push(i);
            }
        }
        guard
    }

    /// After an action, or a step that overshot, at `t`: the derivative it
    /// leaves can take the step after the next one beyond the solution under
    /// the trapezoidal rule, so these two steps of length `h` are not solved
    /// as steps in which nothing happens.
    pub fn watch(&mut self, t: f64, h: f64) {
        self.until = self.until.max(t + 2.0 * h);
    }

    /// A step of length `h` or a part of one overshot at `t`, and is discarded: it
    /// is solved again in short parts.
    pub fn solve_again(&mut self, t: f64, h: f64) {
        self.watch(t, h);
        self.divide = true;
        self.rest.begin(t);
    }

    /// An element acted at `t` on a command or on a signal: a new transient begins
    /// there. What the circuit brings about itself is a part of the transient that is
    /// going on: a diode, a thyristor or a contact that switches at its zero leaves
    /// nothing to come to rest, and an oscillation can have them, or a gap, act in every
    /// half swing.
    pub fn acted(&mut self, t: f64) {
        self.rest.begin(t);
        self.rest.new = true;
    }

    /// A short part of `length` from `t` is solved next. A new transient has
    /// `MOST_PARTS` of its own, whatever those before it in the step needed.
    pub fn short_part(&mut self, t: f64, length: f64, ladder: &mut Ladder) {
        if std::mem::take(&mut self.rest.new) {
            ladder.parts = 0;
        }
        self.rest.asked = t - self.rest.began <= REST_PARTS * length;
        self.largest_error = ladder.largest_error(length);
    }

    /// Notes the contacts that wait for a zero, before the elements act at a
    /// grid point.
    pub fn wait(&mut self, watching: impl Fn(usize) -> bool) {
        // Only `looks` and the half steps after a diode opened ask for it.
        if self.contacts.is_empty() || !self.active() {
            return;
        }
        self.waited = false;
        self.waiting.clear();
        self.waiting
            .extend(self.contacts.iter().copied().filter(|&e| watching(e)));
    }

    /// Element `e` acts there.
    pub fn acts(&mut self, e: usize) {
        self.waited |= self.waiting.contains(&e);
    }

    /// With switching at grid points, after an element that waits for a zero (a
    /// diode, a thyristor, a gap, a contact) acted at the grid point `t`, up to
    /// a step after it. The current that has turned round by then (or the
    /// voltage) never was: the step from `t` takes it away as it did before
    /// there were short parts, and is not looked at. Short parts would follow
    /// it, and charge a small capacitance until it had taken up its energy.
    /// Returns whether that applies: `opened_at_zero` tells of the diodes,
    /// `wait` and `acts` of the contacts.
    pub fn late(&mut self, t: f64, opened_at_zero: bool) -> bool {
        let late = opened_at_zero || self.waited;
        if late {
            self.late_at = Some(t);
        }
        late
    }

    /// True when the step from `t` is one of them.
    pub fn watches(&self, t: f64, h: f64) -> bool {
        t < self.until - 0.5 * h && self.active()
    }

    /// True when `fraction` of a step from `t` looks for an overshoot: a part
    /// of a step, and the whole steps that `watch` tells. The others do not,
    /// also where they are not solved side by side with the quiet parts: the
    /// result must not depend on how a step is solved.
    /// Half steps that follow a gap (`StepKind::HalfSteps`) are not, and every
    /// step of three stages is: they reach further than the two steps of
    /// `watch`, and what their last stage leaves the trapezoidal rule keeps.
    pub fn looks(&self, kind: StepKind, t: f64, h: f64, fraction: f64) -> bool {
        match kind {
            StepKind::HalfSteps => return false,
            StepKind::AfterCorner if self.active() => return true,
            _ => (),
        }
        self.late_at != Some(t) && (self.watches(t, h) || (fraction < 1.0 && self.active()))
    }

    /// True where something can keep an overshoot.
    pub fn active(&self) -> bool {
        (self.diodes || !self.curves.is_empty()) && !self.states.is_empty()
    }

    /// After short parts that end at `te`: under the trapezoidal rule the step
    /// after them is one of 2S-DIRK, which damps what still oscillates faster
    /// than the step. The trapezoidal rule would keep it, with a change of
    /// sign at every step.
    pub fn follow(&mut self, te: f64, h: f64, method: Method) {
        if method == Method::Trapezoidal {
            self.graded_until = te + h;
        }
    }

    /// The matrix of a short part was refused: that of a whole step of 2S-DIRK can be,
    /// too, where that of the trapezoidal rule is not. Half steps end the step instead
    /// (`Ladder::too_short`), and what oscillates comes to rest in them.
    pub fn follow_no_more(&mut self) {
        self.graded_until = f64::NEG_INFINITY;
    }

    /// True when a part from `t` belongs to that step.
    pub fn follows(&self, t: f64, h: f64) -> bool {
        t < self.graded_until - 1e-3 * h
    }

    /// Takes the derivatives with which a step of two stages begins and the
    /// segments of the nonlinear resistors, before the elements are advanced
    /// over the first.
    pub fn begin(
        &mut self,
        starts: impl Fn(usize, &mut dyn FnMut(bool, f64, f64)),
        curve: impl Fn(usize) -> Option<(f64, f64)>,
    ) {
        self.began.clear();
        if self.diodes {
            for &i in &self.states {
                starts(i, &mut |_, _, f_prev| self.began.push(f_prev));
            }
        }
        if self.three_stages {
            self.passed = false;
            self.pass(curve);
        } else {
            self.note_segments(curve);
        }
    }

    /// Notes whether a nonlinear resistor is in another segment after a stage
    /// before the last one of a step of three stages: a current that ends in
    /// the second one can flow again in the third.
    pub fn pass(&mut self, curve: impl Fn(usize) -> Option<(f64, f64)>) {
        self.passed |= self.moved_on(curve);
    }

    /// `pass` found one in a step of three stages.
    pub fn has_passed(&self) -> bool {
        self.three_stages && self.passed
    }

    /// In a step of one stage there is no derivative to compare with: that of
    /// an earlier step says nothing about this one.
    pub fn one_stage(&mut self) {
        self.passed = false;
        self.began.clear();
    }

    /// Takes the segments of the nonlinear resistors in the present solution.
    pub fn note_segments(&mut self, curve: impl Fn(usize) -> Option<(f64, f64)>) {
        self.segments.clear();
        self.segments
            .extend(self.curves.iter().filter_map(|&i| curve(i)));
    }

    /// True when a nonlinear resistor has another slope than in the stage
    /// before. The segments of a fine table act alike; a segment and its mirror
    /// image of a symmetric table have the same slope.
    pub fn moved_on(&self, curve: impl Fn(usize) -> Option<(f64, f64)>) -> bool {
        let now = self.curves.iter().filter_map(|&i| curve(i));
        now.zip(&self.segments).any(|(now, before)| {
            if now.0 == before.0 {
                now.1 != before.1
            } else {
                now.0 > OTHER_SLOPE * before.0 || before.0 > OTHER_SLOPE * now.0
            }
        })
    }

    /// True when the solution of `stage`, the last one of a step, overshot
    /// into an element that keeps it. `states(i, give)` asks element `i` for
    /// its states. `moved_on`: a nonlinear resistor did (`moved_on`);
    /// `contradicted`: the solution contradicts a diode. Where neither holds the
    /// answer is no, and `keep_largest` takes the place of this.
    pub fn overshoots(
        &mut self,
        stage: &Stage,
        states: impl Fn(usize, &mut dyn FnMut(State)),
        moved_on: bool,
        contradicted: bool,
    ) -> bool {
        // Behind a nonlinear resistor, and behind a diode.
        let (mut kept_by_curve, mut kept_by_diode) = (false, false);
        let mut n = 0;
        for &i in &self.states {
            states(i, &mut |s| {
                let size = self.largest.take(n, s.is_current, s.start);
                if missed(stage, &s) > self.largest.least(&s, size) {
                    kept_by_curve |= stays(&s);
                    kept_by_diode |= self.began.get(n).is_none_or(|&f| jumped(&s, f));
                }
                n += 1;
            });
        }
        let three = self.three_stages;
        self.has_passed() || (kept_by_curve || three) && moved_on || kept_by_diode && contradicted
    }

    /// Takes the starts of the states in, as `overshoots` does, where it need not
    /// be asked.
    pub fn keep_largest(&mut self, starts: impl Fn(usize, &mut dyn FnMut(bool, f64, f64))) {
        let mut n = 0;
        for &i in &self.states {
            starts(i, &mut |is_current, start, _| {
                self.largest.take(n, is_current, start);
                n += 1;
            });
        }
    }

    /// There are diodes, thyristors or gaps, which a solution can contradict.
    pub fn has_diodes(&self) -> bool {
        self.diodes
    }

    /// True when a state came to rest over the half steps, whose last stage is
    /// `stage`: only then can a step of 2S-DIRK have overshot.
    pub fn rests(&mut self, stage: &Stage, states: impl Fn(usize, &mut dyn FnMut(State))) -> bool {
        let mut rests = false;
        let mut n = 0;
        for &i in &self.states {
            states(i, &mut |s| {
                let size = self.largest.take(n, s.is_current, s.start);
                let rested = s.f.abs() <= RESTED * s.f_prev.abs();
                rests |= rested && s.f_prev.abs() / stage.alpha > self.largest.least(&s, size);
                n += 1;
            });
        }
        rests
    }

    /// True when a short part of 2S-DIRK, whose last stage is `stage`, has to be
    /// shorter. Either its error is too large (`error`: how far the solution is
    /// from the one of first order, `y_start + d f_1`, over the largest value of
    /// the state). Or it ends the step, and a nonlinear resistor stopped a
    /// current within it: that error is small then where the current was, and
    /// the current is right, but the derivative at the end, the voltage of a
    /// coil in the output, is up to `sqrt(2)` times the one before, the other
    /// way. In a part that does not end the step this is left as it is: the
    /// next part starts without the derivative, and the rows and the controls
    /// take the end of a step. Only a gap is asked there with that voltage, and
    /// can spark over. (Looking in every part did not end that, and lost an
    /// oscillation that has to be followed into the next steps.) The segments
    /// are those at the start of the part (`note_segments`): a current that ends
    /// in the first stage is in its last segment there already. And the resistor
    /// does not have to keep the overshoot (`stays`).
    ///
    /// A state that came to rest in the part (`missed`)
    /// is also measured by the largest value it had since the last command (`Rest`). By
    /// that of the whole run, a small rest of a large current, 1.7 A of a coil that
    /// once carried 100 A, could be taken away in a part of any length: what 2S-DIRK
    /// leaves of it, up to `sqrt(2) - 1` the other way, is an error of less than
    /// `LARGEST_ERROR` then, and a diode keeps it. Every state is asked by itself:
    /// what another one does, in this circuit or in one that has nothing to do with
    /// it, can only make the part shorter.
    pub fn too_long(
        &mut self,
        stage: &Stage,
        states: impl Fn(usize, &mut dyn FnMut(State)),
        curve: impl Fn(usize) -> Option<(f64, f64)>,
    ) -> bool {
        self.error = Error::default();
        let mut stopped = false;
        let mut at_rest = false;
        let mut n = 0;
        for &i in &self.states {
            states(i, &mut |s| {
                let size = self.largest.take(n, s.is_current, s.start);
                let stops = missed(stage, &s) > self.largest.least(&s, size);
                self.error.add(stage, &s, size);
                let least = ROUNDING * self.largest.kinds[usize::from(s.is_current)];
                at_rest |= self.rest.error(n, stage, &s, least) > self.largest_error;
                stopped |= stops;
                n += 1;
            });
        }
        self.error.largest() > self.largest_error
            || at_rest
            || (stopped && self.ends_step && self.largest_error.is_finite() && self.moved_on(curve))
    }
}

/// The short parts in which a step (or the rest of one) that overshot is solved
/// again: steps of 2S-DIRK whose length follows from their error. A part whose
/// error is too large is discarded and taken again, `SHORTER`; one with less
/// than a sixteenth of it is followed by one of twice the length, whose error
/// is four times as large. The lengths are doubled and not chosen freely, so
/// that parts of one length follow each other and share their factors. They go
/// on in the next steps as long as a whole step would have too large an error.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ladder {
    /// The length of the next part, and the shortest one.
    length: f64,
    shortest: f64,
    /// The part that is taken again was close to the shortest one, and is
    /// solved with half steps (`shorten`).
    halves: bool,
    /// The largest errors in the shortest parts of the step.
    in_shortest: Error,
    /// The parts tried or taken in the step.
    parts: u32,
    /// The steps before this one that were solved in short parts.
    steps: u32,
    /// The error that a part of the length 1 s would have had in place of the
    /// last one: the error grows with the square of the length.
    error_per_s2: f64,
    /// What may be an oscillation was not followed: it was too fast for the
    /// shortest part, or went on after `MOST_PARTS` or `MOST_STEPS`.
    unresolved: bool,
    /// `end_step` told of that.
    told: bool,
}

impl Ladder {
    /// For a step of the length `h`; `min_part` is the shortest part of a
    /// split step.
    pub fn new(h: f64, min_part: f64) -> Ladder {
        let shortest = (SHORTEST * h).max(2.0 * min_part);
        Ladder {
            length: (FIRST * h).max(shortest),
            shortest,
            halves: false,
            in_shortest: Error::default(),
            parts: 0,
            steps: 0,
            error_per_s2: 0.0,
            unresolved: false,
            told: false,
        }
    }

    /// The end of the part from `ta` in the step that ends at `end`: the last
    /// one takes what is left.
    pub fn next(&self, ta: f64, end: f64) -> f64 {
        if ta + 1.4 * self.length < end {
            ta + self.length
        } else {
            end
        }
    }

    /// True when a part of `length` is among the shortest. It is solved with
    /// backward-Euler half steps, whatever its error: a state that decays
    /// within it would overshoot in it as it did in the step. So is one of up
    /// to twice the length (what is left of the step) after 2S-DIRK had too
    /// large an error in it.
    pub fn is_shortest(&self, length: f64) -> bool {
        length <= if self.halves { 2.0 } else { 1.01 } * self.shortest
    }

    /// The largest error that a part of `length` may have: any when it cannot
    /// be shorter, and after `MOST_PARTS`.
    pub fn largest_error(&self, length: f64) -> f64 {
        if self.is_shortest(length) || self.parts >= MOST_PARTS {
            f64::INFINITY
        } else {
            LARGEST_ERROR
        }
    }

    /// The part of `length` had too large an error. Where the shortest part is
    /// not much shorter, `next` would give the same part again, until after
    /// `MOST_PARTS` it was taken with any error: 86 A that a switch cut flowed on
    /// as -118 A. Half steps solve it then.
    pub fn shorten(&mut self, length: f64) {
        self.halves = length <= 2.0 * self.shortest;
        self.length = (SHORTER * length).max(self.shortest);
        self.parts += 1;
    }

    /// The matrix of a part of `length` has no solution in floating point: no
    /// part is that short. False when none is left. `halves`: half steps solve the next
    /// one, also where it takes in what is left of the step: under the trapezoidal rule
    /// they have the stage coefficient of a regular step, and 2S-DIRK one 1.7 times as
    /// large, which can be refused where the regular step is not.
    pub fn too_short(&mut self, length: f64, halves: bool) -> bool {
        self.halves = halves;
        self.shortest = length / SHORTER;
        self.length = self.shortest;
        self.parts += 1;
        self.parts < 2 * MOST_PARTS
    }

    /// A part of `length` was taken with `error`: too large a one of 2S-DIRK only
    /// after `MOST_PARTS`, where also a decay can overshoot. Half steps over more
    /// than a half swing change the voltage in one part and the current in the
    /// next, and take both to rest.
    pub fn taken(&mut self, length: f64, error: Error) {
        self.unresolved |= error.of_both() > LARGEST_ERROR;
        if self.is_shortest(length) {
            self.in_shortest = self.in_shortest.with(error);
            self.unresolved |= self.in_shortest.of_both() > LARGEST_ERROR;
        } else {
            self.unresolved |= error.largest() > OVERSHOT;
        }
        self.halves = false;
        self.parts += 1;
        self.error_per_s2 = error.largest() / (length * length);
        let twice = 2.0 * self.length;
        if self.error_per_s2 * twice * twice < LARGEST_ERROR / 4.0 || self.parts >= MOST_PARTS {
            self.length = twice;
        }
    }

    /// The step of the length `h` ended: the short parts with which the next
    /// one goes on, and whether an oscillation was lost for the first time.
    pub fn end_step(mut self, h: f64) -> (Option<Ladder>, bool) {
        let mut go_on = self.length < 0.5 * h;
        self.parts = 0;
        self.in_shortest = Error::default();
        self.steps += 1;
        if go_on && self.steps > MOST_STEPS {
            self.unresolved |= self.error_per_s2 * h * h > LOST;
            go_on = false;
        }
        let lost = self.unresolved && !std::mem::replace(&mut self.told, self.unresolved);
        (go_on.then_some(self), lost)
    }
}

/// True when a diode, thyristor or gap that did not conduct in the states
/// `before` does so in `now`: the current that begins in it can overshoot,
/// while another diode that opened at the same instant asks for half steps.
pub(super) fn closed(before: &[i8], now: &[i8]) -> bool {
    before.iter().zip(now).any(|(&b, &n)| b == 0 && n != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_parts_follow_the_error_and_reach_the_end() {
        // An error of (d / 1e-8)^2 over the first 1e-7 s and of nothing after.
        let (h, mut t) = (1e-5, 0.0);
        let mut ladder = Ladder::new(h, 1e-12);
        let (mut taken, mut tried) = (0, 0);
        while t < h {
            let te = ladder.next(t, h);
            let d = te - t;
            tried += 1;
            let error = if t < 1e-7 { (d / 1e-8).powi(2) } else { 0.0 };
            if error > ladder.largest_error(d) {
                ladder.shorten(d);
                continue;
            }
            assert!(error <= LARGEST_ERROR || ladder.parts >= MOST_PARTS);
            ladder.taken(d, Error([error, 0.0]));
            (t, taken) = (te, taken + 1);
        }
        assert_eq!(t, h);
        assert!(taken <= tried && tried <= 2 * MOST_PARTS, "{tried} parts");
        // Nothing is left of it: the next step is a whole one again. After
        // `MOST_PARTS` the parts grew with too large an error, and that is told.
        let (rest, lost) = ladder.end_step(h);
        assert!(rest.is_none() && lost);
        ladder.taken(h, Error([1.0, 1.0]));
        assert!(ladder.end_step(h).1);
    }

    #[test]
    fn a_singular_matrix_makes_the_shortest_part_longer() {
        let mut ladder = Ladder::new(1.0, 1e-9);
        assert!(ladder.too_short(FIRST, false));
        assert_eq!(ladder.next(0.0, 1.0), 8.0 * FIRST);
        // It is not made shorter again.
        assert_eq!(ladder.largest_error(8.0 * FIRST), f64::INFINITY);
        // A matrix that never has a solution ends it.
        let most = 2 * MOST_PARTS as usize;
        let tried = (0..=most)
            .take_while(|_| ladder.too_short(FIRST, false))
            .count();
        assert!(tried < most, "{tried} parts");
        // The next one takes in what is left of the step, 1.25 times the shortest: under the
        // trapezoidal rule half steps solve it as well.
        for halves in [false, true] {
            let mut ladder = Ladder::new(1.0, 1e-9);
            assert!(ladder.too_short(0.1, halves));
            assert_eq!(ladder.next(0.0, 1.0), 1.0);
            assert_eq!(ladder.is_shortest(1.0), halves);
        }
    }

    #[test]
    fn what_is_left_of_a_step_is_solved_with_half_steps_where_it_cannot_be_shorter() {
        // The shortest part is half a step long, and 0.62 of the step are left:
        // one part, which is a little longer than the shortest one.
        let mut ladder = Ladder::new(1.0, 1e-9);
        assert!(ladder.too_short(0.0625, false));
        let left = ladder.next(0.38, 1.0) - 0.38;
        assert!(left == 0.62 && !ladder.is_shortest(left));
        assert_eq!(ladder.largest_error(left), LARGEST_ERROR);
        ladder.shorten(left);
        assert_eq!(ladder.next(0.38, 1.0), 1.0);
        assert!(ladder.is_shortest(left) && ladder.largest_error(left) == f64::INFINITY);
        // The error of a decay in them says nothing: they do not overshoot.
        ladder.taken(left, Error([0.0, 1.0]));
        assert!(!ladder.is_shortest(left) && !ladder.unresolved);
    }

    #[test]
    fn a_large_error_that_is_taken_after_the_most_parts_is_told() {
        let mut ladder = Ladder::new(1.0, 1e-9);
        for _ in 0..MOST_PARTS {
            assert_eq!(ladder.largest_error(0.5), LARGEST_ERROR);
            ladder.shorten(0.5);
        }
        assert_eq!(ladder.largest_error(0.5), f64::INFINITY);
        // Of the currents alone, as in a decay: 2S-DIRK overshoots a fast one.
        ladder.taken(0.5, Error([0.0, 0.9 * OVERSHOT]));
        assert!(!ladder.end_step(1.0).1);
        ladder.taken(0.5, Error([0.0, 1.1 * OVERSHOT]));
        assert!(ladder.end_step(1.0).1);
    }

    #[test]
    fn half_steps_that_take_an_oscillation_to_rest_in_two_parts_are_told() {
        // The shortest parts are longer than a half swing: the error of the
        // voltage in the first one, that of the current in the second one.
        let mut ladder = Ladder::new(1.0, 1e-9);
        assert!(ladder.too_short(FIRST, false));
        let d = ladder.next(0.0, 1.0);
        ladder.taken(d, Error([0.9, 0.01]));
        // A decay changes one of them, in every part. The next step begins anew.
        let (next, lost) = ladder.end_step(1.0);
        let mut next = next.unwrap();
        next.taken(d, Error([0.02, 0.3]));
        assert!(!lost && !next.end_step(1.0).1);
        ladder.taken(d, Error([0.02, 0.3]));
        assert!(ladder.end_step(1.0).1);
    }

    #[test]
    fn an_oscillation_that_goes_on_is_given_up_after_the_most_steps() {
        // The steps in short parts of the length `d`, and how often a loss is told.
        // The error is small enough for the part and too large for one of twice `d`.
        let followed = |d: f64| {
            let mut ladder = Ladder::new(1.0, 1e-9);
            ladder.length = d;
            let (mut steps, mut told) = (0, 0);
            let mut next = Some(ladder);
            while let Some(mut ladder) = next.filter(|_| steps < 3 * MOST_STEPS) {
                ladder.taken(d, Error([0.03, 0.03]));
                let (rest, lost) = ladder.end_step(1.0);
                (steps, told, next) = (steps + 1, told + u32::from(lost), rest);
            }
            (steps, told)
        };
        assert_eq!(followed(FIRST), (MOST_STEPS + 1, 1));
        // A whole step follows this one: an error of 0.03 * 16.
        assert_eq!(followed(0.25), (MOST_STEPS + 1, 0));
    }

    #[test]
    fn an_oscillation_that_is_lost_in_every_step_is_told_once() {
        let mut ladder = Ladder::new(1.0, 1e-9);
        ladder.taken(FIRST, Error([1.0, 1.0]));
        let (next, lost) = ladder.end_step(1.0);
        let mut next = next.unwrap();
        next.taken(FIRST, Error([1.0, 1.0]));
        assert!(lost && !next.end_step(1.0).1);
    }

    #[test]
    fn a_step_after_a_contact_that_waited_for_its_zero_is_not_looked_at() {
        let mut guard = Guard {
            states: vec![0],
            contacts: vec![3, 5],
            diodes: true,
            ..Guard::default()
        };
        guard.watch(1.0, 1.0);
        guard.wait(|e| e == 5);
        // One that a command moves cuts a current that flowed.
        guard.acts(3);
        assert!(!guard.late(1.0, false) && guard.looks(StepKind::Regular, 1.0, 1.0, 1.0));
        guard.acts(5);
        assert!(guard.late(1.0, false) && !guard.looks(StepKind::Regular, 1.0, 1.0, 1.0));
        // The next steps: two are watched, and every part of a step is looked at.
        assert!(
            guard.looks(StepKind::Regular, 2.0, 1.0, 1.0)
                && !guard.looks(StepKind::Regular, 3.0, 1.0, 1.0)
        );
        assert!(guard.looks(StepKind::Regular, 3.0, 1.0, 0.5));
        // Nothing waits at a later grid point, but a diode opened at its zero.
        guard.wait(|_| false);
        guard.acts(5);
        assert!(!guard.late(4.0, false) && guard.late(4.0, true));
    }

    #[test]
    fn a_diode_that_begins_to_conduct_has_closed() {
        assert!(closed(&[1, 0], &[0, 1]) && closed(&[0], &[-1]));
        // One that opened, that blocks, or that changed its direction.
        assert!(!closed(&[1, 0, 1], &[0, 0, -1]));
    }

    #[test]
    fn the_error_of_a_decay_from_which_it_is_overshot() {
        // Two stages of 2S-DIRK for y' = -y / tau from 1, at d / tau = 1 + sqrt(2).
        let (g, z) = (
            1.0 - std::f64::consts::FRAC_1_SQRT_2,
            1.0 + std::f64::consts::SQRT_2,
        );
        let f1 = -z / (1.0 + g * z);
        let end = (1.0 + (1.0 - g) * f1) / (1.0 + g * z);
        assert!(end.abs() < 1e-15 && (g * (-z * end - f1) - OVERSHOT).abs() < 1e-15);
    }

    #[test]
    fn a_resistor_has_moved_on_where_its_slope_is_another_one() {
        let moved = |before: (f64, f64), now: (f64, f64)| {
            let mut guard = Guard {
                curves: vec![0],
                ..Guard::default()
            };
            guard.begin(|_, _| (), |_| Some(before));
            guard.moved_on(|_| Some(now))
        };
        assert!(!moved((1.0, 0.0), (1.0, 0.0)));
        // The next segment of a fine table, and the blocking one.
        assert!(!moved((1.0, 0.0), (2.0, -1.0)));
        assert!(moved((1.0, 0.0), (1e-7, 0.0)) && moved((1e-7, 0.0), (1.0, 0.0)));
        // The mirror image in a symmetric table.
        assert!(moved((1.0, 5.0), (1.0, -5.0)));
    }

    #[test]
    fn a_state_that_its_resistor_lets_back_is_no_overshoot() {
        // The state turned round in the last stage and the resistor is in
        // another segment: with 1.5 times the derivative it came with, the stage
        // has taken the overshoot back itself.
        let overshoots = |f: f64| {
            let state = State {
                is_current: true,
                start: 1.0,
                end: 0.0,
                f_prev: -1.0,
                f,
            };
            let mut guard = Guard {
                states: vec![0],
                curves: vec![0],
                segments: vec![(1.0, 0.0)],
                ..Guard::default()
            };
            let stage = Stage {
                alpha: 1.0,
                c: 1.0,
                time_fraction: 1.0,
                commit: true,
            };
            let moved_on = guard.moved_on(|_| Some((1e-7, 0.0)));
            assert!(moved_on);
            guard.overshoots(&stage, |_, give| give(state), moved_on, false)
        };
        assert!(overshoots(0.0) && overshoots(0.9));
        assert!(!overshoots(1.5));
    }

    #[test]
    fn the_last_part_is_shorter_only_where_a_resistor_stopped_the_current_in_it() {
        // A current of 0.01 A, 1 A at its largest, that ends in the part: the
        // error is 0.024, below the largest one, and the derivative turned.
        let too_long = |before: (f64, f64), largest_error: f64, ends_step: bool| {
            let state = |start: f64| State {
                is_current: true,
                start,
                end: 0.0,
                f_prev: -0.01,
                f: 0.014,
            };
            let mut guard = Guard {
                states: vec![0],
                curves: vec![0],
                largest_error,
                ends_step,
                ..Guard::default()
            };
            guard.largest.take(0, true, 1.0);
            guard.note_segments(|_| Some(before));
            let stage = Stage {
                alpha: 1.0,
                c: 1.0,
                time_fraction: 1.0,
                commit: true,
            };
            guard.too_long(&stage, |_, give| give(state(0.01)), |_| Some((1e-7, 0.0)))
        };
        assert!(too_long((1.0, 0.0), LARGEST_ERROR, true));
        // It ended before the part, in another one, or after `MOST_PARTS`.
        assert!(!too_long((1e-7, 0.0), LARGEST_ERROR, true));
        assert!(!too_long((1.0, 0.0), LARGEST_ERROR, false));
        assert!(!too_long((1.0, 0.0), f64::INFINITY, true));
    }

    #[test]
    fn a_state_that_comes_to_rest_is_measured_by_what_was_left_at_the_last_action() {
        // 1.7 A of a coil that once carried 100 A turn round in a part of 1 ms. Of
        // 100 A the error is 0.024, of 1.7 A 1.4.
        let current = State {
            is_current: true,
            start: 1.7,
            end: -0.7,
            f_prev: -1.7,
            f: 0.7,
        };
        let voltage = State {
            is_current: false,
            start: 1.0,
            end: 1.0,
            f_prev: 1.0,
            f: 1.0,
        };
        let stage = Stage {
            alpha: 1.0,
            c: 1.0,
            time_fraction: 1.0,
            commit: true,
        };
        let too_long = |guard: &mut Guard, t: f64, current: State, voltage: State| {
            guard.short_part(t, 1e-3, &mut Ladder::new(1.0, 1e-9));
            let give = |i: usize, give: &mut dyn FnMut(State)| give([current, voltage][i]);
            guard.too_long(&stage, give, |_| None)
        };
        let new = || {
            let mut guard = Guard {
                states: vec![0, 1],
                largest_error: LARGEST_ERROR,
                ..Guard::default()
            };
            guard.largest.take(0, true, 100.0);
            guard.largest.take(1, false, 100.0);
            guard.solve_again(2.0, 1.0);
            guard
        };
        assert!(too_long(&mut new(), 2.0, current, voltage));
        // What another state does makes no difference.
        for f in [0.9, 0.0, -1.0] {
            assert!(too_long(&mut new(), 2.0, current, State { f, ..voltage }));
        }
        // A current that goes on changing is measured by the 100 A.
        let goes_on = State {
            end: 0.7,
            f: -1.0,
            ..current
        };
        assert!(!too_long(&mut new(), 2.0, goes_on, voltage));
        // So is one that comes to rest long after the action, and one that is no
        // more than what rounding leaves.
        assert!(too_long(&mut new(), 2.0019, current, voltage));
        assert!(!too_long(&mut new(), 2.0021, current, voltage));
        let rounding = State {
            start: 1.7e-8,
            end: -0.7e-8,
            f_prev: -1.7e-8,
            f: 0.7e-8,
            ..current
        };
        assert!(!too_long(&mut new(), 2.0, rounding, voltage));
        // The coil still carried 100 A in the short parts: it counts until
        // something acts.
        let mut guard = new();
        let carries = State {
            start: 100.0,
            end: 100.0,
            f_prev: 0.0,
            f: 0.0,
            ..current
        };
        assert!(!too_long(&mut guard, 2.0, carries, voltage));
        assert!(!too_long(&mut guard, 2.001, current, voltage));
        guard.acted(2.001);
        assert!(too_long(&mut guard, 2.001, current, voltage));
        // The transient that begins there has the full number of parts, once.
        let mut guard = new();
        let mut ladder = Ladder::new(1.0, 1e-9);
        guard.short_part(2.0, 1e-3, &mut ladder);
        guard.acted(2.001);
        ladder.parts = MOST_PARTS;
        guard.short_part(2.001, 1e-3, &mut ladder);
        assert_eq!(ladder.parts, 0);
        ladder.parts = MOST_PARTS;
        guard.short_part(2.001, 1e-3, &mut ladder);
        assert_eq!(guard.largest_error, f64::INFINITY);
    }

    #[test]
    fn a_current_that_goes_on_as_before_and_comes_to_a_diode_is_no_overshoot() {
        // The derivative stops in the last stage in both cases, and the diode 7
        // is contradicted. In the first one the step began with the derivative
        // of the first stage, in the second one it began in the step.
        let overshoots = |f_start: f64| {
            let state = |f_prev: f64, f: f64| State {
                is_current: true,
                start: 1.0,
                end: 0.0,
                f_prev,
                f,
            };
            let mut guard = Guard {
                states: vec![0],
                diodes: true,
                ..Guard::default()
            };
            guard.begin(|_, give| give(true, 1.0, f_start), |_| None);
            let stage = Stage {
                alpha: 1.0,
                c: 1.0,
                time_fraction: 1.0,
                commit: true,
            };
            let last = |_: usize, give: &mut dyn FnMut(State)| give(state(-1.0, 0.0));
            guard.overshoots(&stage, last, false, true)
        };
        assert!(!overshoots(-1.0));
        assert!(overshoots(0.0));
    }

    #[test]
    fn a_decay_that_2s_dirk_overshoots_comes_to_rest_in_half_steps() {
        // y' = -y / tau, from 1, over two backward-Euler half steps.
        let rests = |h_over_tau: f64| {
            let half = 0.5 * h_over_tau;
            let (y1, y2) = (1.0 / (1.0 + half), 1.0 / (1.0 + half).powi(2));
            let stage = Stage {
                alpha: 2.0,
                c: 0.0,
                time_fraction: 1.0,
                commit: true,
            };
            let mut guard = Guard {
                states: vec![0],
                ..Guard::default()
            };
            guard.rests(&stage, |_, give| {
                give(State {
                    is_current: true,
                    start: y1,
                    end: y2,
                    f_prev: -h_over_tau * y1,
                    f: -h_over_tau * y2,
                })
            })
        };
        // The stability function of 2S-DIRK is negative from 1 + sqrt(2) on.
        assert!(rests(2.42) && rests(1e3));
        assert!(!rests(1.0));
    }

    #[test]
    fn a_state_is_measured_by_its_own_largest_value() {
        let state = |start, is_current| State {
            is_current,
            start,
            end: 0.0,
            f_prev: 0.0,
            f: 0.0,
        };
        let mut largest = Largest::default();
        assert_eq!(largest.take(0, true, -2e4), 2e4);
        assert_eq!(largest.take(1, true, 1.0), 1.0);
        assert_eq!(largest.take(1, true, 0.0), 1.0);
        // One that never was more than rounding, and one of the other kind.
        assert_eq!(largest.take(2, true, 1e-12), 2e-5);
        assert_eq!(largest.take(3, false, 1e-12), 1e-12);
        // The least overshoot: of a small one, of one that began at 0.5 A,
        // and never what rounding leaves of the 20 kA.
        assert_eq!(largest.least(&state(0.0, true), 1.0), 1e-4);
        assert_eq!(largest.least(&state(0.5, true), 1.0), 0.05);
        assert_eq!(largest.least(&state(0.0, true), 2e-5), ROUNDING * 2e4);
    }
}
