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
    /// The element of every value, and whether it is a current.
    owners: Vec<usize>,
    is_current: Vec<bool>,
    /// The values of the last five steps, in turn.
    ring: Vec<f64>,
    alt: Vec<f64>,
    smooth: Vec<f64>,
    /// The largest |voltage| and |current| among the unknowns of the run.
    unknown_scale: [f64; 2],
}

impl Alternation {
    /// For a run of `steps` steps over `elements`. Only the elements that
    /// hold watched values are asked for them afterwards.
    pub(in crate::sim) fn new(steps: u64, elements: &[Box<dyn Element>]) -> Self {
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
        let n = owners.len();
        Alternation {
            steps,
            seen: 0,
            run: 0,
            // A window of at least 4 bursts; the shorter ones take every step.
            stride: match (steps / WINDOWS as u64 / 4).min(MAX_STRIDE) {
                s if s > BURST => s,
                _ => 1,
            },
            holders,
            owners,
            is_current,
            ring: vec![0.0; 5 * n],
            alt: vec![0.0; WINDOWS * n],
            smooth: vec![0.0; WINDOWS * n],
            unknown_scale: [0.0; 2],
        }
    }

    /// Whether step `step` (equal to `self.seen`) will sample element
    /// derivatives.
    #[inline]
    pub(in crate::sim) fn will_sample(&self, step: u64) -> bool {
        !self.owners.is_empty() && self.steps > 0 && (step % self.stride) < BURST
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
        if !self.owners.is_empty() && self.steps > 0 {
            self.seen += 1;
        }
    }

    /// Starts a sampled step whose derivatives were collected per part in a
    /// chunk: resets `run` at the start of a burst, updates `unknown_scale`
    /// when `scales` is `Some`, and returns the mutable slice of `ring` for
    /// this step.
    pub(in crate::sim) fn begin_chunk_sample(&mut self, scales: Option<[f64; 2]>) -> &mut [f64] {
        let pos = self.seen % self.stride;
        if self.stride > 1 && pos == 0 {
            self.run = 0;
        }
        if let Some(s) = scales {
            if s[0] > self.unknown_scale[0] {
                self.unknown_scale[0] = s[0];
            }
            if s[1] > self.unknown_scale[1] {
                self.unknown_scale[1] = s[1];
            }
        }
        let n = self.owners.len();
        let first = (self.run % 5) as usize * n;
        &mut self.ring[first..first + n]
    }

    /// Finishes a sampled step begun with `begin_chunk_sample`.
    pub(in crate::sim) fn finish_chunk_sample(&mut self) {
        self.note();
    }

    /// Takes the values of the elements after a step, whose solution is `x`
    /// (`voltage` and `current` are the places of the voltages and the
    /// currents of the unknowns in it).
    pub(in crate::sim) fn sample(
        &mut self,
        elements: &[Box<dyn Element>],
        x: &[f64],
        voltage: &[usize],
        current: &[usize],
    ) {
        let n = self.owners.len();
        if n == 0 || self.steps == 0 {
            return;
        }
        let step = self.seen;
        let pos = step % self.stride;
        if pos >= BURST {
            self.seen += 1;
            return;
        }
        if self.stride > 1 && pos == 0 {
            self.run = 0;
        }
        if (self.stride > 1 && pos == 0) || (self.stride == 1 && step % SCALE_EVERY == 0) {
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
        let first = (self.run % 5) as usize * n;
        for &(e, at, count) in &self.holders {
            elements[e].derivatives(&mut self.ring[first + at..first + at + count]);
        }
        self.note();
    }

    /// Takes the values of the step in its slot of the ring (the step
    /// `seen`, the `run`-th of its burst).
    fn note(&mut self) {
        let n = self.owners.len();
        let run = self.run;
        if run >= 4 {
            let window =
                ((self.seen * WINDOWS as u64) / self.steps).min(WINDOWS as u64 - 1) as usize;
            let slot = |back: u64| (((run + 5 - back) % 5) as usize) * n;
            let (s0, s1, s2, s3, s4) = (slot(0), slot(1), slot(2), slot(3), slot(4));
            let (y0, y1, y2) = (
                &self.ring[s0..s0 + n],
                &self.ring[s1..s1 + n],
                &self.ring[s2..s2 + n],
            );
            let (y3, y4) = (&self.ring[s3..s3 + n], &self.ring[s4..s4 + n]);
            let alt = &mut self.alt[window * n..(window + 1) * n];
            let smooth = &mut self.smooth[window * n..(window + 1) * n];
            for i in 0..n {
                // The fourth difference over 16: `a` for a (-1)^n.
                let d = (y0[i] - 4.0 * y1[i] + 6.0 * y2[i] - 4.0 * y3[i] + y4[i]).abs() / 16.0;
                let m = (y0[i] + 4.0 * y1[i] + 6.0 * y2[i] + 4.0 * y3[i] + y4[i]).abs() / 16.0;
                if d > alt[i] {
                    alt[i] = d;
                }
                if m > smooth[i] {
                    smooth[i] = m;
                }
            }
        }
        self.run += 1;
        self.seen += 1;
    }

    /// The values whose alternation was still growing at the end, in the
    /// order of the watch.
    pub(in crate::sim) fn rising(&self) -> Vec<Rising> {
        let n = self.owners.len();
        if n == 0 || self.seen < MIN_STEPS {
            return Vec::new();
        }
        let at = |v: &[f64], w: usize, i: usize| v[w * n + i];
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
        Alternation {
            steps,
            seen: 0,
            run: 0,
            stride: 1,
            holders: Vec::new(),
            owners: (0..n).collect(),
            is_current: (0..n).map(|i| i < currents).collect(),
            ring: vec![0.0; 5 * n],
            alt: vec![0.0; WINDOWS * n],
            smooth: vec![0.0; WINDOWS * n],
            unknown_scale: unknowns,
        }
    }

    impl Alternation {
        /// Takes the values `y` as those of the next step.
        fn feed(&mut self, y: &[f64]) {
            let n = self.owners.len();
            let first = (self.run % 5) as usize * n;
            self.ring[first..first + n].copy_from_slice(y);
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
}
