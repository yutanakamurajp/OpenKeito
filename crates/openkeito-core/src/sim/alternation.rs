//! Watching the derivatives of the capacitances and inductances of a
//! trapezoidal run for an alternation that grows (W225).
//!
//! The stability function of the trapezoidal rule is -1 at infinity, so a
//! quantity that the circuit fixes algebraically keeps an error as an
//! alternation `b (-1)^n` that does not decay. Where such a quantity feeds
//! the derivative of another one (a capacitor whose voltage is fixed by a
//! source and contains the voltage of an inductor in a cutset of current
//! sources: an index 3 circuit), the alternation `a` of the inner quantity is
//! a resonance of the outer one, and its alternation grows by 4 C a / h at
//! every step. The run goes on with values that mean nothing, with no
//! diagnostic of the solver on the way.
//!
//! Every step takes the currents C dv/dt of the capacitances and the
//! voltages L di/dt of the inductances, the derivatives that the elements
//! carry from step to step (`Element::derivatives`: those of every linear
//! capacitance and inductance, single, controlled or coupled, also where
//! they make up a line or a load, not only those of the output columns;
//! nonlinear inductances and machines are not watched). The alternation of a
//! value is measured by its fourth difference over 16, `|y_n - 4 y_{n-1} + 6
//! y_{n-2} - 4 y_{n-3} + y_{n-4}| / 16`: an alternation `a (-1)^n` gives its
//! amplitude, a sine gives `(w h)^4 / 16` of its own. The steps are split
//! into `WINDOWS` windows of equal length, with the largest alternation of
//! the value in each, and the largest of the smooth part (the same with plus
//! signs).
//!
//! A value is reported when, at the end of the run,
//! - the alternation of the last window is at least `RELATIVE` of the
//!   largest smooth part of the value, which counts at least `FLOOR` of the
//!   largest of its kind and of the voltages (or currents) of the unknowns:
//!   what rounding leaves in a value near zero is not reported;
//! - it was at least `SUSTAINED` of that of the last window in each of the
//!   windows from `FROM` on: a single action leaves a spike of one or two
//!   windows, which is not a growth, and a value that grows by more than
//!   `SUSTAINED^(-1/8)` = 1.33 times from window to window (an unstable
//!   circuit or method: W223, which asks for a doubling) is not this growth;
//! - it is `GROWTH` times that of the window `FROM`, and did not shrink from
//!   window to window in all but one of the windows after it: an alternation
//!   that stays where it is (an index 2 quantity) does not grow.
//!
//! Where W223 is given, W225 is not. The status of the run does not change.
//! Only trapezoidal runs are watched, and runs of fewer than `MIN_STEPS`
//! steps are not judged.
//!
//! The same values are watched for an alternation that lasts without growing
//! (W277): `s_n = (-1)^n d_n`, with `d_n` the fourth difference over 16
//! with its sign, keeps one sign as long as the value alternates from step to
//! step, while a spike, a ramp or an oscillation of more than about 2.2 steps
//! per period changes it within `HELD` steps. The smallest |s| over `HELD`
//! differences of one sign is the alternation that was held; a value is
//! reported when that is at least `HELD_RELATIVE` of its largest |value|
//! (at least `FLOOR` of the largest of its kind). The blocks of `HELD`
//! overlap by half where the steps are watched one after the other. In a long
//! run a burst goes on to the `LONG_BURST` steps that one block takes when
//! its two differences have one sign and reach the threshold already
//! (`goes_on`): a block that is reported starts so. Where W223 or W225 is
//! given, W277 is not (ADR 0029).
//!
//! The steps taken are looked at some at a time, and in groups of `LANES`
//! values: the two differences of W225 in a burst together, and the six of a
//! half block together, where a value that does not alternate is left after
//! the first two. What is found is the same as step by step (tested against
//! the rules above written out one by one).

use crate::element::Element;

/// The windows the steps are split into.
const WINDOWS: usize = 20;
/// Fewer steps than this are not judged: the windows would be too short.
const MIN_STEPS: u64 = 4 * WINDOWS as u64;
/// The alternation of the last window, as a part of the largest smooth part
/// of the value.
const RELATIVE: f64 = 1e-2;
/// The smooth part of a value counts at least this part of the largest one of
/// the values of its kind (currents of capacitances, voltages of
/// inductances) and of the voltages or currents of the unknowns.
const FLOOR: f64 = 1e-3;
/// The window from which the alternation must have been there and growing.
const FROM: usize = 11;
/// The alternation of the last window over that of window `FROM`.
const GROWTH: f64 = 1.3;
/// The alternation of every window from `FROM` on, as a part of the last.
const SUSTAINED: f64 = 0.1;
/// The largest values of the unknowns are taken at every this many steps.
const SCALE_EVERY: u64 = 8;
/// A long run is watched in bursts of `BURST` consecutive steps (one fourth
/// difference of the five first, two of the six) at every `stride` steps, so
/// that the watch costs a part of a step in place of a step's worth in
/// every step: an alternation that grows does so in every step, and the
/// largest of the bursts of a window stands for the window. A run whose
/// windows are shorter than four strides of more than `BURST` steps is watched in
/// every step.
const BURST: u64 = 6;
/// The longest stride of the bursts.
const MAX_STRIDE: u64 = 48;

/// The differences in a row, all of one sign, that make an alternation held.
const HELD: u64 = 12;
/// Two halves of a block: the blocks overlap by one.
const HALF: u64 = HELD / 2;
/// The steps of a burst that holds one block: four more than its differences.
const LONG_BURST: u64 = HELD + 4;
/// The alternation held, as a part of the largest |value|.
const HELD_RELATIVE: f64 = 0.05;
/// What counts as rounding: a value counts at least `ROUNDING` epsilons of
/// the terms that cancel in it, (2 C / h) times the largest voltage for a
/// current C dv/dt and (2 L / h) times the largest current for a voltage
/// L di/dt. The solution at t = 0+ takes an interval of 1e-6 h, where a
/// rounding of the voltage of some epsilons is a current of some 1e6 epsilons
/// of (2 C / h) V, and the trapezoidal rule carries it on as an alternation:
/// divided by `HELD_RELATIVE`, 2e7 is the least that covers it. On the other
/// side the floor must stay below what the circuit carries: below the current
/// w C V of a capacitance at 50 Hz it does for steps above 0.15 ns. An
/// alternation that is left out is one of 1.1e-9 of the largest voltage.
const ROUNDING: f64 = 1e8;

/// The watched values are kept and compared in groups of `LANES`, which the
/// compiler turns into vector instructions; the last group is filled up with
/// values that stay 0.
const LANES: usize = 4;
type Lanes = [f64; LANES];
/// The steps kept: the six of a half block and the four that their
/// differences reach back.
const KEPT: usize = HALF as usize + 4;

/// 16 times the fourth difference of five values in a row (the newest first),
/// and the same with plus signs.
#[inline(always)]
fn fourth(y: [&Lanes; 5]) -> (Lanes, Lanes) {
    let (mut d, mut m) = ([0.0; LANES], [0.0; LANES]);
    for j in 0..LANES {
        let (y1, y2, y3) = (4.0 * y[1][j], 6.0 * y[2][j], 4.0 * y[3][j]);
        d[j] = y[0][j] - y1 + y2 - y3 + y[4][j];
        m[j] = y[0][j] + y1 + y2 + y3 + y[4][j];
    }
    (d, m)
}

/// Raises `most` to `scale` times |v|. (`>` is false for NaN.)
#[inline(always)]
fn raise(most: &mut Lanes, v: &Lanes, scale: f64) {
    for j in 0..LANES {
        let a = v[j].abs() * scale;
        most[j] = if a > most[j] { a } else { most[j] };
    }
}

/// Widens `low` and `high` to `sign` times `d`.
#[inline(always)]
fn widen(low: &mut Lanes, high: &mut Lanes, d: &Lanes, sign: f64) {
    for j in 0..LANES {
        let s = sign * d[j];
        low[j] = if s < low[j] { s } else { low[j] };
        high[j] = if s > high[j] { s } else { high[j] };
    }
}

/// Widens `low` and `high` to the alternations of the steps `k + 1` and `k`
/// before the newest of `y`, whose sign is `sign`. False where every value
/// has changed its sign.
#[inline(always)]
fn two_more(y: &[&Lanes; KEPT], k: usize, sign: f64, low: &mut Lanes, high: &mut Lanes) -> bool {
    let (d, _) = fourth([y[k + 1], y[k + 2], y[k + 3], y[k + 4], y[k + 5]]);
    widen(low, high, &d, -sign);
    let (d, _) = fourth([y[k], y[k + 1], y[k + 2], y[k + 3], y[k + 4]]);
    widen(low, high, &d, sign);
    let mut any = false;
    for j in 0..LANES {
        any |= (low[j] > 0.0) | (high[j] < 0.0);
    }
    any
}

/// The alternation of one sign between `low` and `high`: below 0 where the
/// signs differ.
#[inline(always)]
fn one_sign(low: &Lanes, high: &Lanes) -> Lanes {
    let mut a = [0.0; LANES];
    for j in 0..LANES {
        let h = -high[j];
        a[j] = if low[j] > h { low[j] } else { h };
    }
    a
}

/// An alternation that was held.
pub(in crate::sim) struct Held {
    pub element: usize,
    pub current: bool,
    /// The largest alternation held, and its part of the largest |value|.
    pub amplitude: f64,
    pub relative: f64,
    /// The first step (from 0) of the first block that held at least half
    /// of it.
    pub since: u64,
}

/// The value with the largest `relative`, the first where several are equal.
pub(in crate::sim) fn largest_held(found: &[Held]) -> Option<&Held> {
    found
        .iter()
        .fold(None, |best: Option<&Held>, r| match best {
            Some(b) if b.relative >= r.relative => Some(b),
            _ => Some(r),
        })
}

/// What the watch found of a value.
pub(in crate::sim) struct Rising {
    /// The element that holds the value.
    pub element: usize,
    /// True for the current of a capacitance, false for the voltage of an
    /// inductance.
    pub current: bool,
    /// The alternation of the last window, and its ratio to that of window
    /// `FROM`.
    pub last: f64,
    pub ratio: f64,
    /// The alternation of the last window as a part of the largest smooth
    /// part of the value.
    pub relative: f64,
}

/// The value with the largest `relative`, the first of them (in the order of
/// the watch, which the threads do not change) where several are equal.
pub(in crate::sim) fn largest(found: &[Rising]) -> Option<&Rising> {
    found
        .iter()
        .fold(None, |best: Option<&Rising>, r| match best {
            Some(b) if b.relative >= r.relative => Some(b),
            _ => Some(r),
        })
}

/// The alternation and the smooth part of every watched value.
pub(in crate::sim) struct Alternation {
    steps: u64,
    /// The steps seen, and the steps of the burst in turn.
    seen: u64,
    run: u64,
    /// Every `stride` steps, the first `BURST` of them are taken (all of
    /// them where `stride` is 1).
    stride: u64,
    /// The elements that hold watched values, with the place of their first
    /// value among the values and their number.
    holders: Vec<(usize, usize, usize)>,
    /// The holders in stretches: how many follow each other that have one
    /// value each (true) or several.
    stretches: Vec<(usize, bool)>,
    /// The element of every value, and whether it is a current.
    owners: Vec<usize>,
    is_current: Vec<bool>,
    /// The place of step `seen` in its stride.
    pos: u64,
    /// The values of the last `KEPT` steps, in turn.
    ring: Vec<Lanes>,
    alt: Vec<Lanes>,
    smooth: Vec<Lanes>,
    /// The largest |voltage| and |current| among the unknowns of the run.
    unknown_scale: [f64; 2],
    /// `ROUNDING` epsilons of 2 C / h (S) or 2 L / h (ohm) of every value, and
    /// the largest current of the inductances at the start. (A current that
    /// they take up later needs a voltage L di/dt, which is in `peak`.)
    rounding: Vec<f64>,
    start_current: f64,
    /// The time step (s).
    h: f64,
    /// Whether the burst in turn goes on to `LONG_BURST` steps.
    goes_on: bool,
    /// The largest |value| of the samples (infinite where a group has no value).
    peak: Vec<Lanes>,
    /// The least and the largest `(-1)^n d_n` of the half block before, or of
    /// as many of them as show that they are not of one sign.
    low_before: Vec<Lanes>,
    high_before: Vec<Lanes>,
    /// The largest alternation held, the one at `since`, and `since`.
    held: Vec<Lanes>,
    held_since: Vec<(f64, u64)>,
}

impl Alternation {
    /// For a run of `steps` steps over `elements`. Only the elements that
    /// hold watched values are asked for them afterwards.
    pub(in crate::sim) fn new(steps: u64, h: f64, elements: &[Box<dyn Element>]) -> Self {
        let mut holders = Vec::new();
        let mut owners = Vec::new();
        let mut is_current = Vec::new();
        for (e, element) in elements.iter().enumerate() {
            let count = element.derivative_count();
            if count > 0 {
                holders.push((e, owners.len(), count));
                owners.extend(std::iter::repeat_n(e, count));
                is_current.extend(std::iter::repeat_n(element.derivative_is_current(), count));
            }
        }
        // A window of at least 4 bursts; the shorter ones take every step.
        let stride = match (steps / WINDOWS as u64 / 4).min(MAX_STRIDE) {
            s if s > BURST => s,
            _ => 1,
        };
        Self::of(steps, h, stride, holders, owners, is_current)
    }

    fn of(
        steps: u64,
        h: f64,
        stride: u64,
        holders: Vec<(usize, usize, usize)>,
        owners: Vec<usize>,
        is_current: Vec<bool>,
    ) -> Self {
        let n = owners.len();
        let mut stretches: Vec<(usize, bool)> = Vec::new();
        for &(_, _, count) in &holders {
            match stretches.last_mut() {
                Some((number, single)) if *single == (count == 1) => *number += 1,
                _ => stretches.push((1, count == 1)),
            }
        }
        let zeros = |rows: usize| vec![[0.0; LANES]; rows * n.div_ceil(LANES)];
        let mut peak = zeros(1);
        peak.as_flattened_mut()[n..].fill(f64::INFINITY);
        Alternation {
            steps,
            seen: 0,
            run: 0,
            stride,
            pos: 0,
            holders,
            stretches,
            owners,
            is_current,
            ring: zeros(KEPT),
            alt: zeros(WINDOWS),
            smooth: zeros(WINDOWS),
            unknown_scale: [0.0; 2],
            rounding: vec![0.0; n],
            start_current: 0.0,
            h,
            goes_on: false,
            peak,
            low_before: zeros(1),
            high_before: zeros(1),
            held: zeros(1),
            held_since: vec![(0.0, 0); n],
        }
    }

    /// Takes the capacitances, the inductances and their currents: at the start
    /// of the run, and again at its end (a signal or a schedule changes them).
    pub(in crate::sim) fn note_rounding(&mut self, elements: &[Box<dyn Element>]) {
        let mut terms = Vec::new();
        for &(e, at, count) in &self.holders {
            terms.clear();
            terms.resize(count, 0.0);
            let i = elements[e].rounding_terms(&mut terms);
            self.start_current = self.start_current.max(i);
            for (r, t) in self.rounding[at..at + count].iter_mut().zip(&terms) {
                *r = r.max(ROUNDING * f64::EPSILON * 2.0 / self.h * t);
            }
        }
    }

    /// Whether every step is taken: strides of at most a long burst.
    #[inline]
    fn dense(&self) -> bool {
        self.stride < LONG_BURST
    }

    /// Whether step `step` (`self.seen` or a later one) may sample element
    /// derivatives: where the burst has not decided yet whether it goes on,
    /// the steps after its first `BURST` may (`takes_next` decides).
    #[inline]
    pub(in crate::sim) fn will_sample(&self, step: u64) -> bool {
        !self.owners.is_empty() && self.steps > 0 && self.takes(step)
    }

    #[inline]
    fn takes(&self, step: u64) -> bool {
        let pos = step % self.stride;
        let decided =
            step / self.stride == self.seen / self.stride && self.seen % self.stride >= BURST;
        self.dense() || pos < BURST || (pos < LONG_BURST && (self.goes_on || !decided))
    }

    /// Whether the step in turn is sampled. Every step before it was taken or
    /// skipped, so that this does not depend on the threads.
    #[inline]
    pub(in crate::sim) fn takes_next(&self) -> bool {
        self.will_sample(self.seen)
    }

    /// Whether step `step` also updates `unknown_scale`.
    #[inline]
    pub(in crate::sim) fn needs_scale(&self, step: u64) -> bool {
        self.will_sample(step)
            && ((self.stride > 1 && step % self.stride == 0)
                || (self.stride == 1 && step % SCALE_EVERY == 0))
    }

    /// Advances past a step that is not sampled (`!will_sample`).
    #[inline]
    pub(in crate::sim) fn skip_step(&mut self) {
        self.seen += 1;
        self.pos += 1;
        if self.pos == self.stride {
            self.pos = 0;
        }
    }

    /// Starts a sampled step whose derivatives were collected per part in a
    /// chunk: resets `run` at the start of a burst, updates `unknown_scale`
    /// when `scales` is `Some`, and returns the mutable slice of `ring` for
    /// this step.
    pub(in crate::sim) fn begin_chunk_sample(&mut self, scales: Option<[f64; 2]>) -> &mut [f64] {
        debug_assert!(self.takes_next(), "a step that one thread would skip");
        self.start_burst();
        if let Some(s) = scales {
            if s[0] > self.unknown_scale[0] {
                self.unknown_scale[0] = s[0];
            }
            if s[1] > self.unknown_scale[1] {
                self.unknown_scale[1] = s[1];
            }
        }
        self.slot()
    }

    /// At the first step of a burst: forgets the one before.
    #[inline]
    fn start_burst(&mut self) {
        if self.pos == 0 && !self.dense() {
            self.run = 0;
            self.goes_on = false;
        }
    }

    /// The place for the values of the step in turn.
    #[inline]
    fn slot(&mut self) -> &mut [f64] {
        let groups = self.peak.len();
        let first = (self.run % KEPT as u64) as usize * groups;
        &mut self.ring[first..first + groups].as_flattened_mut()[..self.owners.len()]
    }

    /// Finishes a sampled step begun with `begin_chunk_sample`.
    pub(in crate::sim) fn finish_chunk_sample(&mut self) {
        self.note();
    }

    /// Takes the values of the elements after a step, whose solution is `x`
    /// (`voltage` and `current` are the places of the voltages and the
    /// currents of the unknowns in it).
    #[inline]
    pub(in crate::sim) fn sample(
        &mut self,
        elements: &[Box<dyn Element>],
        x: &[f64],
        voltage: &[usize],
        current: &[usize],
    ) {
        // `takes` for the step in turn.
        let taken = if self.goes_on { LONG_BURST } else { BURST };
        if self.pos < taken || self.dense() {
            self.take(elements, x, voltage, current);
        } else {
            self.skip_step();
        }
    }

    /// `sample` for a step that is sampled.
    fn take(
        &mut self,
        elements: &[Box<dyn Element>],
        x: &[f64],
        voltage: &[usize],
        current: &[usize],
    ) {
        if self.owners.is_empty() || self.steps == 0 {
            return;
        }
        self.start_burst();
        if self.pos == 0 && (self.stride > 1 || self.seen % SCALE_EVERY == 0) {
            for (scale, places) in self.unknown_scale.iter_mut().zip([voltage, current]) {
                for &i in places {
                    // `>` is false for NaN: a value that is not finite stops
                    // the run on its own (E201).
                    if x[i].abs() > *scale {
                        *scale = x[i].abs();
                    }
                }
            }
        }
        let holders = std::mem::take(&mut self.holders);
        let stretches = std::mem::take(&mut self.stretches);
        let slot = self.slot();
        let mut from = 0;
        for &(number, single) in &stretches {
            let stretch = &holders[from..from + number];
            from += number;
            let at = stretch[0].1;
            if single {
                for (&(e, ..), out) in stretch.iter().zip(&mut slot[at..]) {
                    *out = elements[e].derivative();
                }
            } else {
                for &(e, at, count) in stretch {
                    elements[e].derivatives(&mut slot[at..at + count]);
                }
            }
        }
        self.holders = holders;
        self.stretches = stretches;
        self.note();
    }

    /// Takes the values of the step in its slot of the ring (the step
    /// `seen`, the `run`-th of its burst). They are looked at a few steps at a
    /// time: W225 has two differences in a burst, and a half block six.
    fn note(&mut self) {
        let run = self.run;
        if self.stride == 1 {
            if run >= 4 {
                self.growth::<1>(0);
            }
        } else if self.pos + 1 == BURST && run + 1 >= BURST {
            self.growth_of_burst();
        }
        if run >= 3 + HALF && (run - 3) % HALF == 0 {
            if run == 3 + HALF && self.dense() {
                // The first steps of the run; a burst has taken its own.
                self.peaks();
            }
            self.half_block(run >= 3 + HELD);
        }
        self.run += 1;
        self.skip_step();
    }

    /// The values of the step `back` steps before the one in turn.
    #[inline(always)]
    fn row(&self, back: u64) -> &[Lanes] {
        let groups = self.peak.len();
        let first = ((self.run + KEPT as u64 - back) % KEPT as u64) as usize * groups;
        &self.ring[first..first + groups]
    }

    /// The window of step `step`.
    fn window(&self, step: u64) -> usize {
        ((step * WINDOWS as u64) / self.steps).min(WINDOWS as u64 - 1) as usize
    }

    /// W225: the alternation and the smooth part of the `N` steps (one or two,
    /// of one window) up to the one `back` steps before the one in turn.
    fn growth<const N: usize>(&mut self, back: u64) {
        let groups = self.peak.len();
        let at = self.window(self.seen - back) * groups;
        let mut alt = std::mem::take(&mut self.alt);
        let mut smooth = std::mem::take(&mut self.smooth);
        let y: [&[Lanes]; 6] = std::array::from_fn(|k| self.row(back + k as u64));
        for (g, (alt, smooth)) in alt[at..at + groups]
            .iter_mut()
            .zip(&mut smooth[at..at + groups])
            .enumerate()
        {
            let (mut a, mut s) = (*alt, *smooth);
            for k in 0..N {
                // The fourth difference over 16: `a` for a (-1)^n.
                let (d, m) = fourth(std::array::from_fn(|i| &y[k + i][g]));
                raise(&mut a, &d, 0.0625);
                raise(&mut s, &m, 0.0625);
            }
            (*alt, *smooth) = (a, s);
        }
        self.alt = alt;
        self.smooth = smooth;
    }

    /// The first `BURST` steps of a stride: W225 takes its two differences,
    /// whatever else is taken. Where the bursts lie apart, also the largest
    /// values, and whether the burst goes on.
    fn growth_of_burst(&mut self) {
        let window = self.window(self.seen);
        let one_window = window == self.window(self.seen - 1);
        if !one_window {
            self.growth::<1>(1);
            self.growth::<1>(0);
        } else if self.dense() {
            self.growth::<2>(0);
        }
        if self.dense() {
            return;
        }
        let groups = self.peak.len();
        let at = window * groups;
        let mut alt = std::mem::take(&mut self.alt);
        let mut smooth = std::mem::take(&mut self.smooth);
        let mut peak = std::mem::take(&mut self.peak);
        let y: [&[Lanes]; BURST as usize] = std::array::from_fn(|k| {
            let first = ((self.run + KEPT as u64 - k as u64) % KEPT as u64) as usize * groups;
            &self.ring[first..first + groups]
        });
        // No scale is below this.
        let least = HELD_RELATIVE * (FLOOR * self.unknown_scale[0].min(self.unknown_scale[1]));
        let mut may = false;
        for (g, ((alt, smooth), peak)) in alt[at..at + groups]
            .iter_mut()
            .zip(&mut smooth[at..at + groups])
            .zip(&mut peak)
            .enumerate()
        {
            let y: [&Lanes; BURST as usize] = std::array::from_fn(|k| &y[k][g]);
            let (d0, m0) = fourth([y[0], y[1], y[2], y[3], y[4]]);
            let (d1, m1) = fourth([y[1], y[2], y[3], y[4], y[5]]);
            if one_window {
                raise(alt, &d0, 0.0625);
                raise(alt, &d1, 0.0625);
                raise(smooth, &m0, 0.0625);
                raise(smooth, &m1, 0.0625);
            }
            for y in y {
                raise(peak, y, 1.0);
            }
            // `goes_on` compares with `scale`, which is at least the largest value.
            let mut above = [false; LANES];
            for j in 0..LANES {
                let (a, b) = (0.0625 * d0[j], -0.0625 * d1[j]);
                let (low, high) = if a < b { (a, b) } else { (b, a) };
                let held = if low > -high { low } else { -high };
                above[j] = held >= HELD_RELATIVE * peak[j] && held >= least;
            }
            may |= above.contains(&true);
        }
        self.alt = alt;
        self.smooth = smooth;
        self.peak = peak;
        self.goes_on = may && self.reaches();
    }

    /// Whether the last two differences of a value have one sign and reach
    /// the part of its scale that is reported.
    fn reaches(&self) -> bool {
        let floors = self.floors();
        let y: [&[f64]; BURST as usize] =
            std::array::from_fn(|k| self.row(k as u64).as_flattened());
        (0..self.owners.len()).any(|i| {
            let d = |k: usize| {
                y[k][i] - 4.0 * y[k + 1][i] + 6.0 * y[k + 2][i] - 4.0 * y[k + 3][i] + y[k + 4][i]
            };
            let (a, b) = (0.0625 * d(0), -0.0625 * d(1));
            a.min(b).max(-a.max(b)) >= HELD_RELATIVE * self.scale(i, floors)
        })
    }

    /// Takes the largest values of the last steps (all that are kept) before
    /// the one in turn.
    fn peaks(&mut self) {
        let mut peak = std::mem::take(&mut self.peak);
        let groups = peak.len();
        for k in 1..=self.run.min(KEPT as u64) {
            let first = ((self.run - k) % KEPT as u64) as usize * groups;
            for (p, y) in peak.iter_mut().zip(&self.ring[first..first + groups]) {
                raise(p, y, 1.0);
            }
        }
        self.peak = peak;
    }

    /// Ends a half block, the six differences of the last ten steps: with the
    /// one before it (`whole`) it is a block.
    fn half_block(&mut self, whole: bool) {
        let groups = self.peak.len();
        let since = self.seen + 1 - LONG_BURST.min(self.seen + 1);
        // `(-1)^n` over 16 of the newest step.
        let sign = if self.seen % 2 == 0 { 0.0625 } else { -0.0625 };
        // Where the bursts lie apart, no half follows the second one.
        let last = whole && !self.dense();
        let y: [&[Lanes]; KEPT] = std::array::from_fn(|k| {
            let first = ((self.run + KEPT as u64 - k as u64) % KEPT as u64) as usize * groups;
            &self.ring[first..first + groups]
        });
        for (g, ((peak, low_before), high_before)) in self
            .peak
            .iter_mut()
            .zip(&mut self.low_before)
            .zip(&mut self.high_before)
            .enumerate()
        {
            let y: [&Lanes; KEPT] = std::array::from_fn(|k| &y[k][g]);
            let mut most = *peak;
            for y in &y[..HALF as usize] {
                raise(&mut most, y, 1.0);
            }
            *peak = most;
            let mut low = [f64::INFINITY; LANES];
            let mut high = [f64::NEG_INFINITY; LANES];
            if last {
                low = *low_before;
                high = *high_before;
            }
            // The newest two first, from the six steps just taken: of a value
            // that does not alternate they differ in sign already, and nothing
            // is held.
            if two_more(&y, 0, sign, &mut low, &mut high)
                && two_more(&y, 2, sign, &mut low, &mut high)
                && two_more(&y, 4, sign, &mut low, &mut high)
                && whole
            {
                let (mut l, mut h) = (low, high);
                widen(&mut l, &mut h, low_before, 1.0);
                widen(&mut l, &mut h, high_before, 1.0);
                let a = one_sign(&l, &h);
                for j in 0..LANES {
                    if a[j] > self.held[g][j] {
                        self.held[g][j] = a[j];
                        let first = &mut self.held_since[g * LANES + j];
                        if a[j] > 2.0 * first.0 {
                            *first = (a[j], since);
                        }
                    }
                }
            }
            *low_before = low;
            *high_before = high;
        }
    }

    /// Looks at the steps at the end of the run that no pass has taken yet.
    /// (Taking one twice changes nothing.)
    fn finish(&mut self) {
        self.peaks();
        if self.stride > 1 && self.pos + 1 == BURST && self.run >= 5 {
            // The burst ends between its two differences of W225.
            self.growth::<1>(1);
        }
    }

    /// The least scale of the voltages and of the currents.
    fn floors(&self) -> [f64; 2] {
        let mut floors = self.unknown_scale;
        for (p, &current) in self.peak.as_flattened().iter().zip(&self.is_current) {
            let f = &mut floors[usize::from(current)];
            *f = f.max(*p);
        }
        floors.map(|f| FLOOR * f)
    }

    /// What the alternation of value `i` is compared with.
    fn scale(&self, i: usize, floors: [f64; 2]) -> f64 {
        let terms = if self.is_current[i] {
            self.unknown_scale[0]
        } else {
            self.unknown_scale[1].max(self.start_current)
        };
        self.peak.as_flattened()[i]
            .max(floors[usize::from(self.is_current[i])])
            .max(self.rounding[i] * terms)
    }

    /// The values that held an alternation, in the order of the watch.
    pub(in crate::sim) fn held(&mut self) -> Vec<Held> {
        self.finish();
        let held = self.held.as_flattened();
        let floors = self.floors();
        (0..self.owners.len())
            .filter_map(|i| {
                let scale = self.scale(i, floors);
                let relative = held[i] / scale;
                (scale > 0.0 && relative >= HELD_RELATIVE).then(|| Held {
                    element: self.owners[i],
                    current: self.is_current[i],
                    amplitude: held[i],
                    relative,
                    since: self.held_since[i].1,
                })
            })
            .collect()
    }

    /// The values whose alternation was still growing at the end, in the
    /// order of the watch.
    pub(in crate::sim) fn rising(&mut self) -> Vec<Rising> {
        let n = self.owners.len();
        if n == 0 || self.seen < MIN_STEPS {
            return Vec::new();
        }
        self.finish();
        let groups = self.peak.len();
        let at = |v: &[Lanes], w: usize, i: usize| v[w * groups + i / LANES][i % LANES];
        let largest = |i: usize| {
            (0..WINDOWS)
                .map(|w| at(&self.smooth, w, i))
                .fold(0.0, f64::max)
        };
        // Currents of capacitances against the currents of the unknowns,
        // voltages of inductances against the voltages.
        let floor = |current: bool| {
            let unknowns = self.unknown_scale[usize::from(current)];
            FLOOR
                * (0..n)
                    .filter(|&i| self.is_current[i] == current)
                    .map(largest)
                    .fold(unknowns, f64::max)
        };
        let floors = [floor(false), floor(true)];
        let mut found = Vec::new();
        for i in 0..n {
            let current = self.is_current[i];
            let big = largest(i).max(floors[usize::from(current)]);
            if big <= 0.0 {
                continue;
            }
            let last = at(&self.alt, WINDOWS - 1, i);
            let from = at(&self.alt, FROM, i);
            let relative = last / big;
            if !(relative >= RELATIVE && last >= GROWTH * from) {
                continue;
            }
            let sustained = (FROM..WINDOWS).all(|w| at(&self.alt, w, i) >= SUSTAINED * last);
            // Not shrinking in all but one of the steps from window to window.
            let not_shrinking = (FROM + 1..WINDOWS)
                .filter(|&w| at(&self.alt, w, i) >= 0.999 * at(&self.alt, w - 1, i))
                .count()
                + 1
                >= WINDOWS - FROM - 1;
            if sustained && not_shrinking {
                found.push(Rising {
                    element: self.owners[i],
                    current,
                    last,
                    ratio: if from > 0.0 {
                        last / from
                    } else {
                        f64::INFINITY
                    },
                    relative,
                });
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A watch of `currents` + `voltages` values over `steps` steps that is
    /// fed the values directly (the currents first).
    fn watch(steps: u64, currents: usize, voltages: usize, unknowns: [f64; 2]) -> Alternation {
        let n = currents + voltages;
        let is_current = (0..n).map(|i| i < currents).collect();
        let mut a = Alternation::of(steps, 1e-6, 1, Vec::new(), (0..n).collect(), is_current);
        a.unknown_scale = unknowns;
        a
    }

    impl Alternation {
        /// Takes the values `y` as those of the next step.
        fn feed(&mut self, y: &[f64]) {
            self.start_burst();
            self.slot().copy_from_slice(y);
            self.note();
        }
    }

    /// The report of one value (a current) of `steps` steps, `value(k)` at step `k`.
    fn found(steps: u64, value: impl Fn(u64) -> f64) -> Vec<Rising> {
        let mut a = watch(steps, 1, 0, [0.0; 2]);
        for k in 0..steps {
            a.feed(&[value(k)]);
        }
        a.rising()
    }

    fn sine(k: u64) -> f64 {
        (k as f64 * 0.05).sin()
    }

    fn sign(k: u64) -> f64 {
        if k % 2 == 0 {
            1.0
        } else {
            -1.0
        }
    }

    #[test]
    fn an_alternation_that_grows_by_the_same_amount_every_step_is_reported() {
        // 4 C a / h per step on a sine that the alternation passes after a
        // few steps: from the start, from a seed at 5 % of the run, and for
        // runs of 200 to 20 000 steps.
        for steps in [200, 2_000, 20_000] {
            let found = found(steps, |k| sine(k) + 1e-3 * (k as f64) * sign(k));
            assert_eq!(found.len(), 1, "{steps} steps");
            assert!(found[0].relative > 1e-2 && found[0].ratio > 1.3);
            let seed = steps / 20;
            let late = self::found(steps, |k| {
                sine(k) + 1e-3 * k.saturating_sub(seed) as f64 * sign(k)
            });
            assert_eq!(late.len(), 1, "{steps} steps, a seed at 5 %");
        }
    }

    #[test]
    fn an_alternation_that_stays_or_dies_away_is_not() {
        for steps in [200, 2_000, 20_000] {
            // A constant alternation (an index 2 quantity).
            assert!(found(steps, |k| sine(k) + 0.3 * sign(k)).is_empty());
            // One that decays.
            assert!(found(steps, |k| sine(k)
                + 0.3 * sign(k) * (-(k as f64) * 10.0 / steps as f64).exp())
            .is_empty());
            // One that grows to a level and stays (a forced stiff mode).
            assert!(found(steps, |k| sine(k)
                + 0.3 * sign(k) * (1.0 - (-(k as f64) * 20.0 / steps as f64).exp()))
            .is_empty());
            // A single action in the middle (or in the last window): a spike
            // of the derivative, and then nothing.
            for at in [steps / 2, steps - 3] {
                assert!(found(steps, |k| sine(k) + if k == at { 5.0 } else { 0.0 }).is_empty());
                assert!(found(steps, |k| if k < at { sine(k) } else { sine(k) + 5.0 }).is_empty());
            }
        }
    }

    #[test]
    fn a_smooth_signal_is_not_an_alternation_but_a_second_difference_would_say_so() {
        // A sine of 0.5 rad per step whose amplitude grows 1.5 times over the
        // run: the fourth difference over 16 is (0.5)^4 / 16 = 0.4 % of it,
        // below RELATIVE; the second difference over 4 would be 6 %, with the
        // same growth and no shrinking.
        for steps in [200, 2_000, 20_000] {
            let amplitude = |k: u64| 1.0 + 0.5 * k as f64 / steps as f64;
            assert!(found(steps, |k| amplitude(k) * (0.5 * k as f64).sin()).is_empty());
            // The same growth of an alternation of the same size is reported.
            let found = found(steps, |k| 0.01 * amplitude(k) * sign(k));
            assert_eq!(
                found.len(),
                0,
                "a constant ratio of alternation to smooth part"
            );
            let found = self::found(steps, |k| {
                sine(k) + 0.01 * (k as f64) * 20.0 / steps as f64 * sign(k)
            });
            assert_eq!(found.len(), 1, "an alternation that grows");
        }
    }

    #[test]
    fn a_growth_faster_than_1_33_times_per_window_is_left_to_w223_and_a_slower_one_is_ours() {
        let steps = 2_000;
        // 100 steps per window.
        let per_window = |factor: f64| {
            found(steps, move |k| {
                sine(k) + 1e-3 * sign(k) * factor.powf(k as f64 / 100.0)
            })
            .len()
        };
        // A doubling per window, and 1.5 times.
        assert_eq!(per_window(2.0), 0);
        assert_eq!(per_window(1.5), 0);
        // 1.25 times: 1.25^8 = 6 < 10, the window `FROM` is above a tenth.
        assert_eq!(per_window(1.25), 1);
        assert_eq!(per_window(1.15), 1);
    }

    #[test]
    fn a_voltage_of_an_inductance_is_watched_like_a_current_of_a_capacitance() {
        let steps = 2_000;
        let mut a = watch(steps, 1, 1, [0.0; 2]);
        for k in 0..steps {
            // The current is steady; the voltage has the growing alternation.
            a.feed(&[sine(k), sine(k) + 1e-3 * (k as f64) * sign(k)]);
        }
        let found = a.rising();
        assert_eq!(found.len(), 1);
        assert!(!found[0].current);
        assert_eq!(found[0].element, 1);
        // And the other way round.
        let mut a = watch(steps, 1, 1, [0.0; 2]);
        for k in 0..steps {
            a.feed(&[sine(k) + 1e-3 * (k as f64) * sign(k), sine(k)]);
        }
        let found = a.rising();
        assert_eq!(found.len(), 1);
        assert!(found[0].current);
        assert_eq!(found[0].element, 0);
    }

    #[test]
    fn the_first_of_equal_values_is_the_one_that_is_named() {
        let rising = |element: usize, relative: f64| Rising {
            element,
            current: true,
            last: 1.0,
            ratio: 2.0,
            relative,
        };
        let found = vec![rising(4, 0.5), rising(2, 0.5), rising(9, 0.5)];
        assert_eq!(largest(&found).unwrap().element, 4);
        let found = vec![rising(4, 0.5), rising(2, 0.6), rising(9, 0.6)];
        assert_eq!(largest(&found).unwrap().element, 2);
        assert!(largest(&[]).is_none());
        // Two values with the same growth are found in the order of the watch.
        let steps = 2_000;
        let mut a = watch(steps, 2, 0, [0.0; 2]);
        for k in 0..steps {
            let y = sine(k) + 1e-3 * (k as f64) * sign(k);
            a.feed(&[y, y]);
        }
        let found = a.rising();
        assert_eq!(found.len(), 2);
        assert_eq!(largest(&found).unwrap().element, 0);
    }

    #[test]
    fn rounding_and_values_near_zero_are_not() {
        let steps = 2_000;
        // A growth of 1e-14 beside voltages of 1 kV in the unknowns: rounding.
        let mut a = watch(steps, 0, 1, [1e3, 0.0]);
        for k in 0..steps {
            a.feed(&[1e-14 * (k as f64) * sign(k)]);
        }
        assert!(a.rising().is_empty());
        // A growth of 1e-14 of a value that is the largest of its kind, with no
        // unknowns to compare with: still far below `RELATIVE` of itself.
        let mut a = watch(steps, 0, 1, [0.0, 0.0]);
        for k in 0..steps {
            a.feed(&[(1.0 + 1e-14 * (k as f64) * sign(k)) * sine(k)]);
        }
        assert!(a.rising().is_empty());
        // A value that is 0 all along.
        assert!(found(steps, |_| 0.0).is_empty());
    }

    #[test]
    fn short_runs_are_not_judged() {
        for steps in [0, 1, 4, 5, 79] {
            assert!(found(steps, |k| 1e-3 * (k as f64) * sign(k) + sine(k)).is_empty());
        }
        // Enough steps for the windows.
        assert_eq!(
            found(200, |k| 1e-3 * (k as f64) * sign(k) + sine(k)).len(),
            1
        );
    }

    #[test]
    fn the_values_of_the_two_kinds_have_their_own_floors() {
        // A current of 1e-6 beside currents of the unknowns of 1 A with an
        // alternation that grows: 1e-6 is below FLOOR of the unknowns, so
        // it is not reported; the same values as voltages beside 1e-6 are.
        let steps = 2_000;
        let run = |unknowns: [f64; 2], current: bool| {
            let (c, v) = if current { (1, 0) } else { (0, 1) };
            let mut a = watch(steps, c, v, unknowns);
            for k in 0..steps {
                a.feed(&[1e-6 * (sine(k) + 1e-3 * (k as f64) * sign(k))]);
            }
            a.rising().len()
        };
        assert_eq!(run([0.0, 1.0], true), 0);
        assert_eq!(run([1.0, 0.0], true), 1);
        assert_eq!(run([1.0, 0.0], false), 0);
        assert_eq!(run([0.0, 1.0], false), 1);
    }

    /// The alternations held of one value; the stride is that of the run.
    fn held(steps: u64, value: impl Fn(u64) -> f64) -> Vec<Held> {
        let mut a = watch(steps, 1, 0, [0.0; 2]);
        a.stride = Alternation::new(steps, 1e-6, &[]).stride;
        for k in 0..steps {
            if a.will_sample(k) {
                a.begin_chunk_sample(None)[0] = value(k);
                a.finish_chunk_sample();
            } else {
                a.skip_step();
            }
        }
        a.held()
    }

    #[test]
    fn an_alternation_that_stays_is_held_and_says_since_when() {
        for steps in [40, 200, 1_000, 2_000, 20_000] {
            let from = steps / 2;
            let found = held(steps, |k| {
                sine(k) + if k >= from { 0.3 * sign(k) } else { 0.0 }
            });
            assert_eq!(found.len(), 1, "{steps} steps");
            assert!(
                (found[0].amplitude - 0.3).abs() < 0.01,
                "{}",
                found[0].amplitude
            );
            // At once, or in the next long burst.
            let late = found[0].since as i64 - from as i64;
            assert!((-6..=48).contains(&late), "{steps} steps: {late}");
        }
    }

    #[test]
    fn spikes_noise_floor_and_oscillations_of_three_steps_are_not_held() {
        for steps in [40, 200, 1_000, 2_000, 20_000] {
            assert!(held(steps, sine).is_empty());
            assert!(held(steps, |k| sine(k) + 0.04 * sign(k)).is_empty());
            assert!(held(steps, |k| if k % 25 == 0 { 9.0 } else { sine(k) }).is_empty());
            for period in [2.5, 3.0, 4.0, 6.0] {
                let w = std::f64::consts::TAU / period;
                assert!(held(steps, |k| (w * k as f64).sin()).is_empty(), "{period}");
            }
            // Six steps of an alternation, ten differences.
            assert!(held(steps, |k| if (18..24).contains(&k) { sign(k) } else { 0.0 }).is_empty());
        }
    }

    #[test]
    fn rounding_is_measured_with_what_cancels() {
        // 100 V and 100 A in the unknowns; 2 C / h = 1e3 S, 2 L / h = 1e3 ohm:
        // the rounding is some 1e6 eps * 1e5 = 2e-5 A (V).
        let held = |current: bool, amplitude: f64| {
            let (c, v) = if current { (1, 0) } else { (0, 1) };
            let mut a = watch(200, c, v, if current { [100.0, 0.0] } else { [0.0, 100.0] });
            a.rounding[0] = ROUNDING * f64::EPSILON * 1e3;
            for k in 0..200 {
                a.feed(&[amplitude * sign(k)]);
            }
            a.held().len()
        };
        for current in [true, false] {
            assert_eq!(held(current, 2e-11), 0);
            assert_eq!(held(current, 2e-5), 0);
            assert_eq!(held(current, 2e-3), 1);
        }
    }

    /// The watch as its rules say it, one step and one value after the other.
    #[derive(Default)]
    struct Plain {
        /// The values of the burst in turn.
        burst: Vec<f64>,
        alt: [f64; WINDOWS],
        smooth: [f64; WINDOWS],
        peak: f64,
        half: Option<(f64, f64)>,
        held: f64,
        since: (f64, u64),
    }

    impl Plain {
        /// Whether the first two differences of the burst have one sign and reach
        /// `least` or the part of the largest value.
        fn reaches(&self, step: u64, least: f64) -> bool {
            let s = |back: usize| self.signed(step, back);
            s(0).min(s(1)).max(-s(0).max(s(1))) >= HELD_RELATIVE * self.peak.max(least)
        }

        fn difference(&self, back: usize, plus: f64) -> f64 {
            let y = |k: usize| self.burst[self.burst.len() - 1 - back - k];
            y(0) + plus * 4.0 * y(1) + 6.0 * y(2) + plus * 4.0 * y(3) + y(4)
        }

        fn signed(&self, step: u64, back: usize) -> f64 {
            sign(step - back as u64) * self.difference(back, -1.0) / 16.0
        }

        fn take(&mut self, step: u64, steps: u64, stride: u64, y: f64) {
            self.burst.push(y);
            self.peak = self.peak.max(y.abs());
            let n = self.burst.len();
            if n < 5 {
                return;
            }
            if stride == 1 || (4..BURST).contains(&(step % stride)) {
                let w = (step * WINDOWS as u64 / steps).min(WINDOWS as u64 - 1) as usize;
                self.alt[w] = self.alt[w].max(self.difference(0, -1.0).abs() / 16.0);
                self.smooth[w] = self.smooth[w].max(self.difference(0, 1.0).abs() / 16.0);
            }
            if n >= 10 && (n - 4) % HALF as usize == 0 {
                let s = (0..HALF as usize).map(|back| self.signed(step, back));
                let half = s.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), s| {
                    (low.min(s), high.max(s))
                });
                if let Some((low, high)) = self.half.replace(half) {
                    let a = half.0.min(low).max(-half.1.max(high));
                    self.held = self.held.max(a);
                    if a > 0.0 && a > 2.0 * self.since.0 && a == self.held {
                        self.since = (a, step + 1 - LONG_BURST);
                    }
                }
            }
        }
    }

    #[test]
    fn the_passes_over_several_steps_find_what_one_step_after_the_other_does() {
        // Values that alternate, turn their phase, stop, grow, rest at 0 or are
        // noise, in runs of every stride that also end within a burst, for numbers
        // of values that fill the last group or not.
        let mut state = 7_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let (mut held, mut rising, mut long) = (0, 0, 0);
        for case in 0..600 {
            let n = 1 + case % 9;
            let steps = match case % 3 {
                0 => 30 + (random() * 600.0) as u64,
                1 => 500 + (random() * 900.0) as u64,
                _ => 1_200 + (random() * 4_000.0) as u64,
            };
            // Some with unknowns far above the values, whose alternations count less.
            let unknown = [0.0, 1e2, 1e3][case / 3 % 3];
            let mut a = watch(steps, n, 0, [unknown; 2]);
            a.stride = Alternation::new(steps, 1e-6, &[]).stride;
            let stride = a.stride;
            let dense = stride < LONG_BURST;
            let shape: Vec<[f64; 6]> = (0..n).map(|_| std::array::from_fn(|_| random())).collect();
            let mut plain: Vec<Plain> = (0..n).map(|_| Plain::default()).collect();
            let mut goes_on = false;
            // The largest value at one of the first or of the last steps.
            let spike = match case % 4 {
                0 => case as u64 / 4 % 10,
                1 => steps - 1 - case as u64 / 4 % 10,
                _ => steps,
            };
            for k in 0..steps {
                let part = k as f64 / steps as f64;
                let y: Vec<f64> = shape
                    .iter()
                    .map(|s| {
                        let on = part > s[0] && part < s[0] + s[1];
                        let turned = if part > s[2] { -1.0 } else { 1.0 };
                        let size = 0.3 * s[3] * if s[5] > 0.7 { part } else { 1.0 };
                        let base = match (s[4] * 5.0) as u32 {
                            0 => 0.0,
                            1 => random() - 0.5,
                            2 => 1e-3 * (random() - 0.5),
                            _ => sine(k),
                        };
                        let spike = if k == spike { 1.5 } else { 0.0 };
                        base + spike + if on { size * turned * sign(k) } else { 0.0 }
                    })
                    .collect();
                let pos = k % stride;
                if !dense && pos == 0 {
                    goes_on = false;
                    plain.iter_mut().for_each(|p| {
                        p.burst.clear();
                        p.half = None;
                    });
                }
                let takes = dense || pos < BURST || (goes_on && pos < LONG_BURST);
                assert_eq!(a.takes_next(), takes, "case {case}, step {k}");
                if !takes {
                    a.skip_step();
                    continue;
                }
                a.feed(&y);
                for (p, y) in plain.iter_mut().zip(&y) {
                    p.take(k, steps, stride, *y);
                }
                if !dense && pos + 1 == BURST {
                    let least = FLOOR * plain.iter().fold(unknown, |m: f64, p| m.max(p.peak));
                    goes_on = plain.iter().any(|p| p.reaches(k, least));
                    long += u32::from(goes_on);
                }
            }
            held += a.held().len();
            rising += a.rising().len();
            for (i, p) in plain.iter().enumerate() {
                let at =
                    |v: &[Lanes], row: usize| v[row * n.div_ceil(LANES) + i / LANES][i % LANES];
                assert_eq!(at(&a.peak, 0), p.peak, "case {case}, value {i}");
                assert_eq!(at(&a.held, 0), p.held, "case {case}, value {i}");
                assert_eq!(a.held_since[i], p.since, "case {case}, value {i}");
                for w in 0..WINDOWS {
                    assert_eq!(at(&a.alt, w), p.alt[w], "case {case}, value {i}, {w}");
                    assert_eq!(at(&a.smooth, w), p.smooth[w], "case {case}, value {i}, {w}");
                }
            }
        }
        assert!(
            held > 500 && rising > 5 && long > 500,
            "{held} {rising} {long}"
        );
    }

    /// An element with the watched values it is given.
    struct Holder(Vec<f64>);

    impl Element for Holder {
        fn name(&self) -> &str {
            "H"
        }
        fn stamp(&self, _: f64, _: &mut dyn crate::linalg::Stamp) {}
        fn current(&self, _: usize, _: f64, _: &crate::element::Stage, _: &[f64]) -> f64 {
            0.0
        }
        fn current_phasor(
            &self,
            _: usize,
            _: f64,
            _: &[crate::linalg::Complex64],
        ) -> crate::linalg::Complex64 {
            unreachable!()
        }
        fn derivative_count(&self) -> usize {
            self.0.len()
        }
        fn derivatives(&self, out: &mut [f64]) {
            out.copy_from_slice(&self.0);
        }
    }

    #[test]
    fn the_steps_taken_from_the_elements_are_those_a_chunk_collects() {
        // Elements with one value, with several and with none, one after the other;
        // the unknowns grow, so that it matters in which steps they are looked at.
        let counts = [1, 3, 0, 1, 1, 2, 1];
        let n: usize = counts.iter().sum();
        for steps in [130, 1_000, 1_500, 5_000] {
            let value = |k: u64, i: usize| {
                let on = k > steps / 20 && (i + 2) as u64 * steps / 11 > k;
                (1.0 + i as f64) * (sine(k + i as u64) + if on { 0.2 * sign(k) } else { 0.0 })
            };
            let elements = |k: u64| -> Vec<Box<dyn Element>> {
                let mut from = 0;
                let holder = |&count: &usize| -> Box<dyn Element> {
                    from += count;
                    Box::new(Holder((from - count..from).map(|i| value(k, i)).collect()))
                };
                counts.iter().map(holder).collect()
            };
            let mut one = Alternation::new(steps, 1e-6, &elements(0));
            let mut chunk = Alternation::new(steps, 1e-6, &elements(0));
            for k in 0..steps {
                let x = [k as f64, -2.0 * k as f64];
                one.sample(&elements(k), &x, &[0], &[1]);
                if chunk.takes_next() {
                    let scales = chunk.needs_scale(k).then(|| x.map(f64::abs));
                    for (i, y) in chunk.begin_chunk_sample(scales).iter_mut().enumerate() {
                        *y = value(k, i);
                    }
                    chunk.finish_chunk_sample();
                } else {
                    chunk.skip_step();
                }
                assert_eq!(one.unknown_scale, chunk.unknown_scale, "{steps}, {k}");
            }
            assert_eq!(one.owners.len(), n);
            assert_eq!((one.seen, one.pos), (chunk.seen, chunk.pos));
            assert_eq!(one.peak, chunk.peak, "{steps}");
            assert_eq!(one.alt, chunk.alt, "{steps}");
            assert_eq!(one.held, chunk.held, "{steps}");
            assert_eq!(one.held_since, chunk.held_since, "{steps}");
            assert!(
                one.held.as_flattened()[1..n].iter().all(|&a| a > 0.1),
                "{steps}"
            );
        }
    }

    #[test]
    fn a_burst_goes_on_only_where_its_differences_say_so() {
        let sampled = |value: &dyn Fn(u64) -> f64| {
            let steps = 20_000;
            let mut a = watch(steps, 1, 0, [0.0; 2]);
            a.stride = Alternation::new(steps, 1e-6, &[]).stride;
            let mut taken = 0;
            for k in 0..steps {
                if a.takes_next() {
                    a.begin_chunk_sample(None)[0] = value(k);
                    a.finish_chunk_sample();
                    taken += 1;
                } else {
                    a.skip_step();
                }
            }
            taken
        };
        let bursts = 20_000_u64.div_ceil(48);
        let short = sampled(&sine);
        assert!(short <= bursts * BURST, "{short}");
        assert!(sampled(&|k| sine(k) + 0.3 * sign(k)) > 15 * bursts);
    }

    #[test]
    fn the_watch_for_growth_takes_the_same_steps_as_without_the_long_bursts() {
        // Values outside the first `BURST` steps of a stride do not count, neither
        // in a run whose bursts lie apart nor in one that takes every step.
        for steps in [1_000, 20_000] {
            let stride = Alternation::new(steps, 1e-6, &[]).stride;
            assert!(stride > BURST);
            assert!(found_with_stride(steps, |k| if k % stride < BURST {
                sine(k)
            } else {
                1e6 * k as f64 * sign(k)
            })
            .is_empty());
            assert_eq!(
                found_with_stride(steps, |k| sine(k) + 2e1 / steps as f64 * k as f64 * sign(k))
                    .len(),
                1
            );
        }
    }

    #[test]
    fn a_half_block_does_not_join_one_of_an_earlier_burst() {
        // One burst turns its phase after 6 steps, so that its second half alone
        // alternates one way; the next does so in its first half alone.
        let found = held(20_000, |k| match (k / 48, k % 48) {
            (2, 0..=5) => sign(k),
            (2, 6..=15) => -sign(k),
            (3, 0..=9) => -sign(k),
            _ => 0.0,
        });
        assert!(found.is_empty());
        // The same phase throughout is a block.
        assert_eq!(
            held(20_000, |k| if k / 48 == 2 { sign(k) } else { 0.0 }).len(),
            1
        );
    }

    #[test]
    fn an_alternation_is_held_whichever_step_it_starts_with() {
        // From step 100 on, nothing before. The difference at step 102 is the
        // first with at least half of the amplitude (1/16, 5/16, 11/16 of it), so
        // the first block that holds half has its 12 differences from there or
        // later, and its steps from 98 on: blocks start every 6 steps, at 102.
        for (from, first) in [(100, 102), (101, 102), (105, 108)] {
            for way in [0.3, -0.3] {
                let found = held(200, |k| if k >= from { way * sign(k) } else { 0.0 });
                assert_eq!(found.len(), 1);
                assert!((found[0].amplitude - 0.3).abs() < 1e-12);
                assert_eq!(found[0].since, first, "from {from}, {way}");
            }
        }
    }

    #[test]
    fn the_part_is_that_of_the_largest_value_in_the_steps_watched() {
        // 1 in turn, and one value of `peak` in the burst from step 9600 on: at its
        // 11th step, which is watched because the burst goes on, or at its 21st,
        // which is not.
        let one = |peak: f64, at: u64| {
            let found = held(20_000, |k| if k == 9600 + at { peak } else { sign(k) });
            found.first().map(|h| h.relative)
        };
        assert_eq!(one(1.0, 10), Some(1.0));
        assert!((one(10.0, 10).unwrap() - 0.1).abs() < 1e-12);
        assert_eq!(one(40.0, 10), None);
        assert_eq!(one(40.0, 20), Some(1.0));
    }

    #[test]
    fn five_per_cent_of_the_own_value_decide_not_the_amplitude() {
        // 7 % of 100 and 40 % of 1: both are held, the second one is named. 4 % is
        // not held.
        let run = |parts: [f64; 2]| {
            let mut a = watch(200, 2, 0, [0.0; 2]);
            for k in 0..200 {
                a.feed(&[
                    100.0 * (sine(k) * (1.0 - parts[0]) + parts[0] * sign(k)),
                    sine(k) * (1.0 - parts[1]) + parts[1] * sign(k),
                ]);
            }
            let found = a.held();
            (found.len(), largest_held(&found).map(|h| h.element))
        };
        assert_eq!(run([0.07, 0.4]), (2, Some(1)));
        assert_eq!(run([0.07, 0.04]), (1, Some(0)));
        assert_eq!(run([0.04, 0.04]), (0, None));
    }

    #[test]
    fn the_rounding_of_coupled_values_takes_the_sums_of_their_rows() {
        // One section of a line of two conductors, 10 km: a coupled branch, and
        // half of the capacitance matrix at each end.
        let m = serde_json::json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "method": "trapezoidal"},
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                    "waveform": {"type": "dc", "value": 1.0}},
                {"type": "pi_line", "name": "PL", "nodes": [["a", "b"], ["c", "d"]],
                    "length_km": 10.0, "sections": 1, "per_km": {"type": "matrix",
                        "resistance_ohm_per_km": [[0.1, 0.0], [0.0, 0.1]],
                        "inductance_h_per_km": [[2e-3, 5e-4], [5e-4, 3e-3]],
                        "capacitance_f_per_km": [[9e-9, -2e-9], [-2e-9, 8e-9]]}},
                {"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 1.0},
                {"type": "resistor", "name": "RC", "nodes": ["c", "gnd"], "resistance_ohm": 1.0},
                {"type": "resistor", "name": "RD", "nodes": ["d", "gnd"], "resistance_ohm": 1.0}],
            "outputs": [{"type": "node_voltage", "node": "c"}]});
        let loaded = openkeito_model::load_str(&m.to_string()).expect("valid");
        let sim = crate::Simulator::from_model(&loaded.model).expect("circuit builds");
        let mut a = Alternation::new(100, 1e-5, &sim.elements);
        a.note_rounding(&sim.elements);
        let expected = [2.5e-2, 3.5e-2, 5.5e-8, 5.0e-8, 5.5e-8, 5.0e-8];
        assert_eq!(a.is_current, [false, false, true, true, true, true]);
        for (r, x) in a.rounding.iter().zip(expected) {
            let floor = 1e8 * f64::EPSILON * 2.0 / 1e-5 * x;
            assert!((r - floor).abs() < 1e-9 * floor, "{r} {floor}");
        }
    }

    fn found_with_stride(steps: u64, value: impl Fn(u64) -> f64) -> Vec<Rising> {
        let mut a = watch(steps, 1, 0, [0.0; 2]);
        a.stride = Alternation::new(steps, 1e-6, &[]).stride;
        for k in 0..steps {
            if a.will_sample(k) {
                a.begin_chunk_sample(None)[0] = value(k);
                a.finish_chunk_sample();
            } else {
                a.skip_step();
            }
        }
        a.rising()
    }
}
