//! The switching commands beside which a part of a step could not be solved with
//! its own stage coefficient (`Stages::stiff_part`), for W276 and the summary
//! (#329, ADR 0018 and 0034). Nothing in the solution depends on it. No command is
//! taken away from its time any more: what notes that (`defer`, `switched`,
//! `waits`) finds nothing.

use std::collections::BTreeSet;
use std::sync::Arc;

use openkeito_model::Diagnostic;
use serde::Serialize;

use super::split::MIN_PART;
use super::{RunStats, Simulator};
use crate::element::Element;

/// A length above this fraction of a step is reported.
const REPORTED: f64 = 1e-3;
/// The most components named.
const MAX_NAMED: usize = 10;

/// The switching commands beside which an ill-conditioned matrix could not be
/// solved (W276).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MovedInstantsReport {
    /// Commands beside a part of a step that was solved with the matrix of a
    /// longer one, and that can take effect late for it, however little: a pulse
    /// can be shorter still. What the commands of one time do in a component (its
    /// phases) counts once.
    pub moved: u64,
    /// Commands taken at one instant with another of the same component, so
    /// that the state between the two never held. 0 since every command acts at
    /// its own time.
    pub vanished: u64,
    /// How late such a command can take effect at most.
    pub largest_shift_s: f64,
    /// The number of components concerned, and the names of the first 10 in
    /// the order of the model.
    pub component_count: usize,
    pub components: Vec<String>,
}

/// What a circuit, or a part that takes its own instants, notes. Elements
/// are numbered among those of the circuit.
#[derive(Default)]
pub(super) struct Moved {
    h: f64,
    /// The component of every element of the circuit.
    component: Arc<[usize]>,
    /// The times given in the model, ascending, with their elements, and the
    /// first that is still to come.
    times: Vec<(f64, usize)>,
    next: usize,
    /// The corners of the sources, as `times`: a part of a step ends at them too
    /// (`split::scheduled_times`).
    corners: Vec<(f64, usize)>,
    /// The elements that acted in the `pre_step` going on.
    pub acted: Vec<usize>,
    /// Gate signals that change too close to the grid point for an instant
    /// of their own: element, time, and whether the signal is back at the
    /// grid point (a pulse).
    deferred: Vec<(usize, f64, bool)>,
    /// The elements that switched on signals at the instant `at`, each with
    /// whether a state of it vanished there, and what is counted there:
    /// component, command, and whether a state vanished.
    at: f64,
    here: Vec<(usize, bool)>,
    /// The elements that were given a command at the instant `at` (`told`).
    told: Vec<usize>,
    /// The end of the last part solved with the stage coefficient of a longer one
    /// and how late a command beside it can take effect, and whether that command
    /// is still to come, at that end (`stiff`).
    beside: (f64, f64),
    wanted: bool,
    counted: Vec<(usize, f64, bool)>,
    /// What is reported; the names are filled in at the end.
    found: MovedInstantsReport,
    components: BTreeSet<usize>,
}

impl Moved {
    /// For `elements`, the first of which has the number `first`.
    /// The times that every circuit takes at t = 0 are left out.
    pub fn new(
        elements: &[Box<dyn Element>],
        first: usize,
        component: Arc<[usize]>,
        h: f64,
    ) -> Moved {
        let (mut times, mut corners) = (Vec::new(), Vec::new());
        for (k, e) in elements.iter().enumerate() {
            times.extend(e.action_times().into_iter().map(|t| (t, first + k)));
            corners.extend(e.corners().iter().map(|c| (c.time_s, first + k)));
        }
        times.retain(|x| x.0 > MIN_PART * h);
        for v in [&mut times, &mut corners] {
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        Moved {
            h,
            component,
            times,
            corners,
            ..Moved::default()
        }
    }

    /// For the `elements` of a part, the first of which has the number
    /// `first`.
    pub fn of_part(&self, elements: &[Box<dyn Element>], first: usize) -> Moved {
        Moved::new(elements, first, self.component.clone(), self.h)
    }

    /// True when `min_part` is wider than for a well-conditioned matrix.
    #[inline]
    pub fn widened(&self, min_part: f64) -> bool {
        min_part > 1.000001 * MIN_PART * self.h
    }

    fn come_to(&mut self, t: f64) {
        if self.at != t {
            self.at = t;
            self.here.clear();
            self.told.clear();
            self.wanted &= self.beside.0 == t;
            self.counted.clear();
        }
    }

    /// The element took `command` at `t`, or the state that began with it
    /// vanished there.
    fn note(&mut self, element: usize, t: f64, command: f64, vanished: bool) {
        if vanished || (command - t).abs() > REPORTED * self.h {
            self.count(element, t, command, vanished);
        }
    }

    /// `note` whatever the shift.
    fn count(&mut self, element: usize, t: f64, command: f64, vanished: bool) {
        self.come_to(t);
        let found = (self.component[element], command, vanished);
        if self.counted.contains(&found) {
            return;
        }
        self.counted.push(found);
        if vanished {
            self.found.vanished += 1;
        } else {
            self.found.moved += 1;
        }
        self.found.largest_shift_s = self.found.largest_shift_s.max((command - t).abs());
        self.components.insert(found.0);
    }

    /// The elements took the times of the model up to `t + tol` at `t`:
    /// those in `acted` acted, and those that `waiting` tells wait for a
    /// zero from there on. Two times of another element had a state between
    /// them that never held.
    pub fn scheduled(&mut self, t: f64, tol: f64, waiting: impl Fn(usize) -> bool) {
        let from = self.next;
        while self.times.get(self.next).is_some_and(|x| x.0 <= t + tol) {
            self.next += 1;
        }
        if !self.widened(tol) {
            for k in 0..self.acted.len() {
                let e = self.acted[k];
                self.told(e, t);
            }
            for k in from..self.next {
                let e = self.times[k].1;
                if waiting(e) {
                    self.told(e, t);
                }
            }
        } else if self.next > from {
            let mut due = self.times[from..self.next].to_vec();
            due.sort_by_key(|x| x.1);
            for times in due.chunk_by(|a, b| a.1 == b.1) {
                let ((first, e), (last, _)) = (times[0], times[times.len() - 1]);
                if self.acted.contains(&e) {
                    self.switched(e, t, last);
                } else if waiting(e) {
                    self.note(e, t, last, false);
                } else if last - first > MIN_PART * self.h {
                    let further = (first - t).abs() > (last - t).abs();
                    self.note(e, t, if further { first } else { last }, true);
                }
            }
        }
        self.acted.clear();
    }

    /// Element `e` switched at `t`, where nothing is moved: the shortest part
    /// can still grow at this instant, and move the next command there.
    pub fn acted_here(&mut self, e: usize, t: f64) {
        self.come_to(t);
        if !self.here.iter().any(|x| x.0 == e) {
            self.here.push((e, false));
        }
    }

    /// The elements that acted at the instant of `whole`, t = 0, which was
    /// taken over the whole circuit. (An element of another part is not asked
    /// for.)
    pub fn start_from(&mut self, whole: &Moved) {
        self.at = whole.at;
        self.here.clone_from(&whole.here);
    }

    /// Element `e` switched at `t` on a signal that changed at `command`. A
    /// second time at one instant, the state between had no duration; the
    /// times after that count no more.
    pub fn switched(&mut self, e: usize, t: f64, command: f64) {
        self.come_to(t);
        let shifted = (command - t).abs() > MIN_PART * self.h;
        match self.here.iter_mut().find(|x| x.0 == e) {
            None => {
                self.here.push((e, false));
                self.note(e, t, command, false);
            }
            Some((_, vanished)) if shifted && !*vanished => {
                *vanished = true;
                self.note(e, t, command, true);
            }
            Some(_) => {}
        }
    }

    /// The part from `t` to `end` was solved with the stage coefficient of one of
    /// the length `wide`: what a command at `t` set going takes effect late, by the
    /// length of the part at most, and by no more than the two lengths differ.
    /// Counts the commands that bound the part: those taken at `t`, else those at
    /// `end`.
    pub fn stiff(&mut self, t: f64, end: f64, wide: f64) {
        self.come_to(t);
        let late = (end - t).min(wide - (end - t));
        self.beside = (end, late);
        let here = self.here.iter().map(|x| x.0);
        let elements: Vec<usize> = here.chain(self.told.iter().copied()).collect();
        for &e in &elements {
            self.count(e, t, t + late, false);
        }
        if elements.is_empty() && !self.corner(t, t, late) && !self.corner(end, t, late) {
            self.wanted = true;
        }
    }

    /// Counts the corners of sources at `corner` for the part from `t`.
    fn corner(&mut self, corner: f64, t: f64, late: f64) -> bool {
        let tol = MIN_PART * self.h;
        let from = self.corners.partition_point(|x| x.0 < corner - tol);
        let until = self.corners.partition_point(|x| x.0 <= corner + tol);
        for k in from..until {
            self.count(self.corners[k].1, t, t + late, false);
        }
        from < until
    }

    /// Element `e` was given a command at `t`, or crossed a zero there. A command
    /// may not have switched it: it waits for a zero, or its gate fires it later.
    pub fn told(&mut self, e: usize, t: f64) {
        self.come_to(t);
        if !self.told.contains(&e) {
            self.told.push(e);
        }
        if self.wanted && self.beside.0 == t {
            self.count(e, t, t + self.beside.1, false);
        }
    }

    /// Element `e` waits for a zero from `t` on, on a signal that changed at
    /// `command`: its state goes on, whatever it did at this instant before.
    pub fn waits(&mut self, e: usize, t: f64, command: f64) {
        self.note(e, t, command, false);
    }

    /// Notes the gate signals that change after `ta` and are left to the
    /// grid point `t1`. `switching(t)` gives the elements that would switch
    /// on the signals previewed at `t`, `vertices` those of the carriers.
    /// A search repeated in the step finds the same changes again.
    pub fn defer(
        &mut self,
        ta: f64,
        t1: f64,
        min_part: f64,
        vertices: &[f64],
        mut switching: impl FnMut(f64) -> Vec<usize>,
    ) {
        let near = vertices.iter().filter(|&&v| v > t1 - min_part);
        for (end, pulse) in std::iter::once((t1, false)).chain(near.map(|&v| (v, true))) {
            for e in switching(end) {
                if self.deferred.iter().any(|d| d.0 == e) {
                    continue;
                }
                let (mut lo, mut hi) = (ta, end);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if switching(mid).contains(&e) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                self.deferred.push((e, hi, pulse));
            }
        }
    }

    /// Element `e` switched at the grid point `t` on its signals, or
    /// (`switches` is false) waits for a zero, perhaps from there on.
    pub fn switched_at_grid(&mut self, e: usize, t: f64, switches: bool) {
        let mut deferred = self.deferred.iter();
        match deferred.position(|d| d.0 == e && (switches || !d.2)) {
            Some(k) => {
                let command = self.deferred.swap_remove(k).1;
                if switches {
                    self.switched(e, t, command);
                } else {
                    self.waits(e, t, command);
                }
            }
            None if switches => self.switched(e, t, t),
            None => {}
        }
    }

    /// The elements have read their signals at the grid point `t`: a pulse
    /// that switched nothing is gone.
    pub fn signals_read(&mut self, t: f64) {
        while let Some((e, at, pulse)) = self.deferred.pop() {
            if pulse && t - at > MIN_PART * self.h {
                self.note(e, t, at, true);
            }
        }
    }
}

/// `share` with three decimals, or in powers of ten where those would show 0.
fn share_of_step(share: f64) -> String {
    if share < REPORTED {
        format!("{share:.1e}")
    } else {
        format!("{share:.3}")
    }
}

impl Simulator {
    /// W276 and `RunStats::moved_instants`.
    pub(super) fn moved_instants_warning(&self, stats: &mut RunStats) {
        let mut all = MovedInstantsReport::default();
        let mut components = BTreeSet::<usize>::new();
        for m in std::iter::once(&self.moved).chain(self.moved_of_parts()) {
            all.moved += m.found.moved;
            all.vanished += m.found.vanished;
            all.largest_shift_s = all.largest_shift_s.max(m.found.largest_shift_s);
            components.extend(&m.components);
        }
        if components.is_empty() {
            return;
        }
        all.component_count = components.len();
        let named = components.iter().take(MAX_NAMED);
        all.components = named.map(|&c| self.component_names[c].clone()).collect();
        let mut names = all.components.join(", ");
        if all.component_count > MAX_NAMED {
            names += &format!(" and {} more", all.component_count - MAX_NAMED);
        }
        let mut what = Vec::new();
        if all.moved > 0 {
            what.push(format!(
                "{} beside a part of a time step that was solved with the matrix of a longer part, \
                 because its own is singular to rounding or, where t = 0+ was solved by sums, can be",
                all.moved
            ));
        }
        if all.vanished > 0 {
            what.push(format!(
                "{} on one instant with another command of the same component, so that the state \
                 between the two never held",
                all.vanished
            ));
        }
        stats.warnings.push(Diagnostic::warning(
            "W276",
            names.clone(),
            format!(
                "the matrix is ill-conditioned, and switching commands can take effect up to \
                 {} of a time step late: {}: {names}",
                share_of_step(all.largest_shift_s / self.h),
                what.join(", and ")
            ),
            "The row at the end of such a part shows voltages of a later time, by up to one time \
             step, and can be far off; the rows after it follow the states, which are right. A diode, \
             a thyristor, a gap or a contact that waits for a current zero beside it can \
             switch up to a step early. \
             The commands act at their own times, but a pulse of about that length can lose part of \
             its effect, and a contact that waits for a current zero can miss a short one. Look \
             for resistances far below the others (a contact or a snubber of micro-ohms) or \
             conductances far apart, and bring them closer together \
             (solver.max_condition_estimate in the summary); or move the commands onto grid points.",
        ));
        stats.moved_instants = Some(all);
    }
}

#[cfg(test)]
mod tests {
    use super::{Moved, MIN_PART};

    #[test]
    fn a_share_of_a_step_is_never_shown_as_0() {
        let shown = super::share_of_step;
        assert_eq!(shown(0.0412), "0.041");
        assert_eq!(shown(1e-3), "0.001");
        assert_eq!(shown(2e-5), "2.0e-5");
    }

    #[test]
    fn nothing_is_kept_for_every_instant() {
        let mut m = Moved {
            h: 1.0,
            component: [0, 0].into(),
            ..Moved::default()
        };
        assert!(m.widened(0.05) && !m.widened(MIN_PART));
        for k in 1..1000 {
            let t = k as f64;
            for e in [0, 1] {
                m.switched(e, t, t - 0.03);
                // The end of a pulse is found at its time or at `t`; an
                // element can switch there many times.
                for _ in 0..3 {
                    m.switched(e, t, if k % 2 == 0 { t + 0.02 } else { t });
                    m.switched(e, t, t - 0.03);
                }
            }
            assert!(m.here.len() == 2 && m.counted.len() == 2);
        }
        // Two elements of one component: each command counts once.
        assert_eq!((m.found.moved, m.found.vanished), (999, 999));
        assert_eq!(m.components.len(), 1);
    }

    #[test]
    fn commands_of_one_time_do_not_make_a_state_vanish() {
        let mut m = Moved {
            h: 1.0,
            component: [0].into(),
            ..Moved::default()
        };
        // The search finds a time only to its rounding.
        m.switched(0, 5.0, 5.0);
        m.switched(0, 5.0, 5.0 + 0.5 * MIN_PART);
        assert_eq!((m.found.moved, m.found.vanished), (0, 0));
        m.switched(0, 5.0, 5.0 + 2.0 * MIN_PART);
        assert_eq!((m.found.moved, m.found.vanished), (0, 1));
    }
}
