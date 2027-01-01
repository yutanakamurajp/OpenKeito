//! The common search over the segments of all piecewise-linear branches of a
//! part, for a stage in which their own searches do not end
//! (docs/numerical-method.md, "Finding the segment").
//!
//! Two things keep the searches of the branches from ending. Rounding: where
//! only small conductances hold the potential of a group of nodes, the error
//! of a solution can be larger than the distance of a branch from its
//! breakpoint, and no set of segments agrees with its own solution. The
//! search therefore refines its solutions. And Newton's method itself, which
//! can go around a few sets of segments for ever when the branches move
//! together. The search therefore takes only the part of a step that brings
//! the co-content of the part to its smallest value along the step.
//!
//! Every branch j sees the rest of the part through its voltage v_j and its
//! current i_j. All (v, i) that satisfy the equations of the rest form a
//! linear set. Every solution of the stage lies in it, whatever segments it
//! was computed with, and so does every point on the line through two of
//! them. The search keeps one such point and looks for the one with
//! i_j = f_j(v_j) in every branch.

use super::parts::{Counts, PartError, PartRun, Settled};
use super::SimError;
use crate::element::nonlinear::ROUNDING;
use crate::element::{Element, Segmented, Stage};
use crate::linalg::Steps;

/// Largest number of solutions of the common search in one stage. With the
/// step that reaches the smallest co-content along the line, a characteristic
/// i ~ v^q is crossed in some ln(ratio of the currents) solutions, not in one
/// for every segment: the tables of arresters from 1 uA to 100 kA took at most
/// some 30. No bound is proven, and this number guards the search.
pub(super) const MAX_COMMON_SOLUTIONS: u64 = 200;

/// Longest step of the search in units of the way to the last solution. Beyond
/// it the difference of the two is rounding.
const FARTHEST: f64 = 1e6;

/// Solutions of the search in a stage with a doubt after which the bounds
/// also take in the rounding of the equations (`Branch::noise`): a search
/// that ends has nearly always ended before, without the solutions it costs.
const NOISE_AFTER: u64 = 20;

/// Times the estimate `Factors::rounding_of` by which a voltage may miss its
/// segment. Of 18 runs that stopped without the estimate and without the
/// refinement at t = 0+, a factor of 2 left one and 8 none.
const NOISE: f64 = 8.0;

/// Solutions of a search after which it does everything it can about the
/// rounding: the bounds take it in without a doubt too, and every solution
/// is refined until it settles, with what the sums of its right-hand side
/// lose (`Steps::Searched`). Branches that agree with every other solution
/// never doubt, and which numbers a right-hand side adds up depends on the
/// segments: where only large resistances hold a node, either can keep the
/// branches moving for ever (#388). Without rounding a search ends long
/// before.
const WIDE_AFTER: u64 = 100;

/// A branch of the search.
struct Branch {
    /// What the rounding of the equations may move the voltage by, beyond the
    /// rounding of the two potentials: large where only large resistances
    /// hold a node. 0 but for a branch that otherwise misses its segment
    /// after `NOISE_AFTER` solutions.
    noise: f64,
    /// How many roundings of the voltages the search allows beyond the bounds of the
    /// element: `ROUNDING` in a stage in which an operating point was doubtful,
    /// otherwise 0: it accepts what the elements accept by themselves.
    roundings: f64,
    /// Its element among those of the part.
    element: usize,
    /// The argument of its characteristic is s v + d.
    s: f64,
    d: f64,
    /// The point of the search.
    v: f64,
    i: f64,
    /// From the point to the last solution.
    dv: f64,
    di: f64,
}

impl Branch {
    fn of<'e>(&self, elements: &'e [Box<dyn Element>]) -> &'e dyn Segmented {
        elements[self.element]
            .segmented()
            .expect("a branch of the search")
    }

    /// Whether the segment is that of the solution `x`, by the bounds of the
    /// element and what the search allows beyond them.
    fn settled(&self, elements: &[Box<dyn Element>], x: &[f64]) -> bool {
        let b = self.of(elements);
        b.curve().holds(
            b.segment(),
            self.s * b.branch_voltage(x) + self.d,
            // `Segmented::own_rounding`, for the stage of the search.
            ROUNDING * self.unit(elements, x),
            self.rounding(elements, x),
        )
    }

    /// One rounding of the argument of the characteristic in the solution `x`.
    fn unit(&self, elements: &[Box<dyn Element>], x: &[f64]) -> f64 {
        let voltages = self.of(elements).terminal_voltages(x);
        f64::EPSILON * (self.s.abs() * voltages + self.d.abs())
    }

    /// What the search allows beyond the bounds of the element: that rounding
    /// once more where it is to (`roundings`), and `noise` where it had to
    /// estimate it.
    fn rounding(&self, elements: &[Box<dyn Element>], x: &[f64]) -> f64 {
        self.roundings * self.unit(elements, x) + self.s.abs() * self.noise
    }

    /// The most that `noise` may be: the distance from a breakpoint within which
    /// a search can be doubtful. An estimate above it says that the equations do
    /// not fix the voltage at all (1e36 V were found beside nodes that only
    /// inductances hold, at t = 0+), and any segments would do.
    fn most_noise(&self, elements: &[Box<dyn Element>]) -> f64 {
        self.of(elements).curve().doubtful_within() / self.s.abs()
    }

    /// The coefficients of the voltage of the branch: c^T x for every x.
    fn coefficients(&self, elements: &[Box<dyn Element>], n: usize) -> Vec<f64> {
        let b = self.of(elements);
        let mut unit = vec![0.0; n];
        (0..n)
            .map(|k| {
                unit[k] = 1.0;
                let c = b.branch_voltage(&unit);
                unit[k] = 0.0;
                c
            })
            .collect()
    }

    /// Without a range from before, the element does not accept a segment by
    /// the wide bounds of its own search.
    fn forget_range(&self, elements: &mut [Box<dyn Element>]) {
        if let Some(b) = elements[self.element].segmented_mut() {
            b.set_segment(b.segment());
        }
    }

    /// The voltage and the current in the solution `x` with the present
    /// segment.
    fn read(&self, elements: &[Box<dyn Element>], x: &[f64]) -> (f64, f64) {
        let b = self.of(elements);
        let v = b.branch_voltage(x);
        let (g, j) = b.curve().line(b.segment());
        (v, g * (self.s * v + self.d) + j)
    }

    /// The current of the characteristic at the voltage v.
    fn current(&self, elements: &[Box<dyn Element>], v: f64) -> f64 {
        let c = self.of(elements).curve();
        let y = self.s * v + self.d;
        let (g, j) = c.line(c.segment_of(y));
        g * y + j
    }

    /// Moves to the segment that holds the point, coming from below or from
    /// above; whether the matrix changed.
    fn follow(&self, elements: &mut [Box<dyn Element>]) -> bool {
        let b = elements[self.element]
            .segmented_mut()
            .expect("a branch of the search");
        let (k, y) = (b.segment(), self.s * self.v + self.d);
        // The point is no solution: its own two terms are all that is rounded.
        let own = ROUNDING * f64::EPSILON * ((self.s * self.v).abs() + self.d.abs());
        if b.curve().holds(k, y, own, 0.0) {
            return false;
        }
        let mut next = b.curve().segment_of(y);
        if self.dv < 0.0 && next > 0 && b.curve().breakpoints()[next - 1] == y {
            next -= 1;
        }
        let changed = b.curve().line(next).0 != b.curve().line(k).0;
        b.set_segment(next);
        changed
    }
}

/// The elements whose operating point is the segment of a characteristic, each
/// with its segment.
pub(super) fn segments_of(elements: &[Box<dyn Element>]) -> Vec<(usize, usize)> {
    let all = elements.iter().enumerate();
    all.filter_map(|(k, e)| Some((k, e.segmented()?.segment())))
        .collect()
}

/// The error says that a matrix could not be used: refused (E208) or singular
/// (E200).
pub(super) fn refused(error: &SimError) -> bool {
    matches!(
        error,
        SimError::NotUnique { .. } | SimError::Singular { .. }
    )
}

/// True where the solution that ended with `error` left other segments than
/// `before` behind because its matrix was refused (E208) or singular (E200).
/// Operating points that do not settle (E205) are no refused matrix: the sums are
/// not for them (#407).
pub(super) fn moved_by_refusal(
    elements: &[Box<dyn Element>],
    before: &[(usize, usize)],
    error: &SimError,
) -> bool {
    refused(error) && segments_of(elements) != before
}

/// Gives the elements the segments `before` of `segments_of` again. The caller
/// raises the versions of their parts.
pub(super) fn return_segments(elements: &mut [Box<dyn Element>], before: &[(usize, usize)]) {
    for &(k, segment) in before {
        if let Some(e) = elements[k].segmented_mut() {
            e.set_segment(segment);
        }
    }
}

impl PartRun<'_> {
    /// Looks for the segments of all branches together, for a stage whose
    /// iteration ended with the error `unsettled` (E205). Gives the number of
    /// solutions, with `x` the solution that every operating point agrees
    /// with. Where an operating point of the stage was ever doubtful, the
    /// branches may miss their segments by the rounding of their voltages:
    /// with several of them on their breakpoints the doubt goes from one to
    /// another while the others move, and no segments hold all voltages.
    ///
    /// Whatever ends the search otherwise (`MAX_COMMON_SOLUTIONS`, a singular
    /// matrix or a value that is not finite with segments on the way), the
    /// answer is `unsettled` with the solutions counted in: the run stops as
    /// it would have without the search. The search moves segments, the other
    /// operating points, factors and `x`, and nothing of that is taken back:
    /// it is never looked at again. The caller has no `Settled` then, and
    /// `Solved` keeps `x` from being checked a second time.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn settle_together(
        &mut self,
        unsettled: PartError,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<(Settled, u64), PartError> {
        let roundings = if self.lu.doubted { ROUNDING } else { 0.0 };
        let mut solutions = 0;
        self.lu.refine = Some(Steps::Measured);
        let found = self.search_together(roundings, stage, t, port_b, b, x, counts, &mut solutions);
        self.lu.refine = None;
        if let Ok(Some(settled)) = found {
            return Ok((settled, solutions));
        }
        // No factors of the search serve anything that may follow: a caller that
        // passes over the error has to ask for new ones.
        *self.version += 1;
        let unsettled = match unsettled {
            PartError::NotConverged {
                components,
                iterations,
            } => PartError::NotConverged {
                components,
                iterations: iterations + solutions,
            },
            e => e,
        };
        self.lu.fail(unsettled.clone(), *self.version, false);
        Err(unsettled)
    }

    /// The branches of the part, for a search in `stage`.
    fn branches(&self, stage: &Stage, roundings: f64) -> Vec<Branch> {
        let mut branches = Vec::new();
        for &k in &self.part.operating_points {
            if let Some(e) = self.elements[k].segmented() {
                let (s, d) = e.argument(stage);
                branches.push(Branch {
                    noise: 0.0,
                    roundings,
                    element: k,
                    s,
                    d,
                    v: 0.0,
                    i: 0.0,
                    dv: 0.0,
                    di: 0.0,
                });
            }
        }
        branches
    }

    /// The error `unsettled` of `settle_together` for a stage in which every
    /// operating point agrees with the solution `x` but for the branches that
    /// are `OperatingPoint::Doubtful`: `x` was computed with segments that may
    /// be wrong. The common search solves the stage again, refined, from these
    /// segments. When they were right and the solution was inexact, its first
    /// solution shows it. Otherwise it finds the segments, or the run stops
    /// with E205.
    #[cold]
    #[inline(never)]
    pub(super) fn doubt(&self, stage: &Stage, x: &[f64], iterations: u64) -> PartError {
        let components = self
            .branches(stage, ROUNDING)
            .iter()
            .filter(|b| !b.settled(self.elements, x))
            .map(|b| self.elements[b.element].name().to_string())
            .collect();
        PartError::NotConverged {
            components,
            iterations,
        }
    }

    /// The search of `settle_together`; `None` when it does not end or the
    /// part has no branch for it. While `PartLu::refine` is set, the factors
    /// keep their entries and the solutions are refined.
    #[allow(clippy::too_many_arguments)]
    fn search_together(
        &mut self,
        roundings: f64,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
        solutions: &mut u64,
    ) -> Result<Option<Settled>, PartError> {
        let mut branches = self.branches(stage, roundings);
        if branches.is_empty() {
            return Ok(None);
        }
        // The point of the search starts from the next solution.
        let mut fresh = true;
        let mut matrix = true;
        let mut roundings = roundings;
        while *solutions < MAX_COMMON_SOLUTIONS {
            if *solutions == WIDE_AFTER {
                roundings = ROUNDING;
                branches.iter_mut().for_each(|b| b.roundings = ROUNDING);
                self.lu.refine = Some(Steps::Searched);
                // The factors in use keep their entries for other steps.
                matrix = true;
            }
            if fresh {
                for b in &branches {
                    b.forget_range(self.elements);
                }
            }
            if matrix {
                *self.version += 1;
                self.refresh(stage.alpha, t, counts)?;
            }
            let solved = self.solve(stage, t, port_b, b, x)?;
            counts.solves += 1;
            *solutions += 1;
            matrix = false;
            if roundings > 0.0 && *solutions > NOISE_AFTER {
                for branch in &mut branches {
                    branch.noise = 0.0;
                    if !branch.settled(self.elements, x) {
                        let c = branch.coefficients(self.elements, x.len());
                        let noise = NOISE * self.lu.active()?.rounding_of(&c, b, x);
                        // In a part solved by sums at t = 0+ the search only looks for
                        // segments to begin with: the sums judge them.
                        branch.noise = if self.lu.refusal.is_some() {
                            noise
                        } else {
                            noise.min(branch.most_noise(self.elements))
                        };
                        counts.solves += 1;
                    }
                }
            }
            if branches.iter().all(|b| b.settled(self.elements, x)) {
                // The other operating points move only between two searches:
                // a move changes the equations of the rest.
                for b in &branches {
                    let rounding = b.rounding(self.elements, x);
                    if let Some(e) = self.elements[b.element].segmented_mut() {
                        e.allow(rounding);
                    }
                }
                match self.move_operating_points(t, stage, x, solved) {
                    Ok(settled) => return Ok(Some(settled)),
                    Err(moved) => (fresh, matrix) = (true, moved.matrix),
                }
                continue;
            }
            if fresh {
                for b in &mut branches {
                    (b.v, b.i) = b.read(self.elements, x);
                    b.dv = 0.0;
                }
                fresh = false;
            } else {
                for b in &mut branches {
                    let (v, i) = b.read(self.elements, x);
                    (b.dv, b.di) = (v - b.v, i - b.i);
                }
                let step = self.smallest_co_content(&branches);
                for b in &mut branches {
                    if step == 1.0 {
                        (b.v, b.i) = b.read(self.elements, x);
                    } else {
                        b.v += step * b.dv;
                        b.i += step * b.di;
                    }
                }
            }
            for b in &branches {
                matrix |= b.follow(self.elements);
            }
        }
        Ok(None)
    }

    /// The step from the point of the search along the line to the last
    /// solution at which the co-content of the part is the smallest; it can
    /// lie beyond that solution (step > 1), down a steep characteristic. The
    /// derivative of the co-content along the line is the sum of
    /// dv (f(v) - i) over the branches (the rest contributes -dv i, by
    /// Tellegen's theorem), which grows with the step where the rest is
    /// passive. 1, the solution itself, where the co-content does not fall at
    /// the start: rounding is all that is left of the difference, or the rest
    /// is not passive (then nothing says that the search ends, and
    /// `MAX_COMMON_SOLUTIONS` guards it).
    fn smallest_co_content(&self, branches: &[Branch]) -> f64 {
        let slope = |step: f64| -> f64 {
            branches
                .iter()
                .map(|b| b.dv * (b.current(self.elements, b.v + step * b.dv) - (b.i + step * b.di)))
                .sum()
        };
        let start = slope(0.0);
        if start.is_nan() || start >= 0.0 {
            return 1.0;
        }
        // Every breakpoint on the way; between two of them the derivative is
        // a straight line.
        let mut steps = vec![0.0];
        for b in branches {
            for y in b.of(self.elements).curve().breakpoints() {
                let step = ((y - b.d) / b.s - b.v) / b.dv;
                if step > 0.0 && step < FARTHEST {
                    steps.push(step);
                }
            }
        }
        steps.push(FARTHEST);
        steps.sort_by(f64::total_cmp);
        let (mut lo, mut hi) = (0, steps.len() - 1);
        if slope(steps[hi]) <= 0.0 {
            return 1.0;
        }
        while hi - lo > 1 {
            let middle = (lo + hi) / 2;
            if slope(steps[middle]) <= 0.0 {
                lo = middle;
            } else {
                hi = middle;
            }
        }
        let (a, b) = (slope(steps[lo]), slope(steps[hi]));
        let step = steps[lo] + (steps[hi] - steps[lo]) * (-a / (b - a));
        if step > 0.0 {
            step
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Branch;
    use crate::element::nonlinear::{NonlinearInductor, NonlinearResistor};
    use crate::element::{Element, OperatingPoint, Stage};

    /// A search whose voltage comes back below the breakpoint that it crossed is
    /// in doubt within 1e-6 of the end of the table (4 V, or 4 Vs, which are 4
    /// alpha volts in a stage), and that distance is the most that the estimate
    /// of the rounding may add to the bounds.
    #[test]
    fn the_estimate_of_the_rounding_is_bounded_by_the_distance_of_a_doubt() {
        let stage = Stage {
            alpha: 2e5,
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        let points = [[-4.0, -9.0], [-1.0, -1e-3], [1.0, 1e-3], [4.0, 9.0]];
        type Build = fn(&[[f64; 2]]) -> Box<dyn Element>;
        let resistor: Build = |p| Box::new(NonlinearResistor::new("D".into(), Some(0), None, p));
        let inductor: Build =
            |p| Box::new(NonlinearInductor::new("M".into(), Some(0), None, p, 0.0));
        // The voltage of 1 V, or of 1 Vs in the stage.
        for (build, unit) in [(resistor, 1.0), (inductor, stage.alpha)] {
            let distance = 1e-6 * 4.0 * unit;
            for (part, doubtful) in [(0.99, true), (1.01, false)] {
                let mut e = build(&points);
                let mut at = |v: f64| e.update_operating_point(0.0, &stage, &[v]);
                assert_eq!(at(unit + 0.5 * distance), OperatingPoint::MatrixChanged);
                let back = at(unit - part * distance);
                assert_eq!(back == OperatingPoint::Doubtful, doubtful, "{unit} {part}");
            }
            let elements = [build(&points)];
            let (s, d) = elements[0].segmented().unwrap().argument(&stage);
            let branch = Branch {
                noise: 0.0,
                roundings: 0.0,
                element: 0,
                s,
                d,
                v: 0.0,
                i: 0.0,
                dv: 0.0,
                di: 0.0,
            };
            let most = branch.most_noise(&elements);
            assert!((most / distance - 1.0).abs() < 1e-12, "{most} {distance}");
        }
    }
}
