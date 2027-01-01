//! The solution at t = 0+ without the rounding of the capacitances.
//!
//! The first row is solved over a negligible interval eps
//! (`Stages::initial`). There a capacitance is a conductance C / eps, which
//! can be 1e16 times that of an inductance, eps / L, and it brings the current
//! C v / eps, far above every current of the circuit, into the right-hand
//! side. The rounding of these numbers, in the matrix, in the right-hand side
//! and in the elimination, acts like a current from the circuit to gnd. Where
//! only inductances and large resistances lead to gnd, it becomes a voltage
//! (#143). The states are right, but the first row is not, nor, under the
//! trapezoidal rule, are the derivatives the run starts with.
//!
//! Here the current i of a capacitance is an unknown of its own, with the
//! equation v - i eps / C = v_start: the same equations without a large
//! number in them. The equations of its two nodes hold i with opposite signs,
//! so it cancels exactly. What the rounding of large conductances of
//! resistances leaves is closed by iterative refinement (`linalg::refine`).
//!
//! Where this solution and that of the nodal equations agree (`agree`), the
//! latter stays, to the last bit.

use super::dc::Sets;
use super::operating_point::MAX_OPERATING_POINT_ITERATIONS;
use super::parts::{
    factor_error, Common, Counts, Doubt, Entry, Part, PartError, PartLu, PartRun, RunStart,
    Settled, Slot, Solved, WentOn,
};
use crate::element::{Element, Stage};
use crate::linalg::{refine, FactorError, Scales, Solver, Stamp};
use crate::sparse::Triplets;
use crate::sums;

/// The refinement must end with a correction below this, relative to the
/// largest voltage or current of the connected set; otherwise the solution
/// of the nodal equations stays.
const REFINED: f64 = 1e-9;

/// The two solutions agree when no voltage differs by more than this
/// fraction of the largest voltage of its connected set, ...
const VOLTAGE: f64 = 1e-7;

/// (a set has no voltage when its largest one is below this fraction of what
/// its largest current gives across its smallest resistance, `Scales::terms`:
/// there only a difference above that counts), ...
const NO_VOLTAGE: f64 = 128.0 * f64::EPSILON;

/// ... no current by more than this fraction of itself (a difference below
/// `NO_CURRENT` of the largest current of the set does not count), ...
const CURRENT: f64 = 1e-5;
const NO_CURRENT: f64 = 1e-9;

/// The current of a conductance follows from two node voltages, of which this
/// fraction is rounding in any solution.
const LAST_DIGITS: f64 = 4.0 * f64::EPSILON;

/// ... and no current of a capacitance by more than this fraction of the
/// largest current of the set (it is 0 in a dc circuit), nor by more than
/// what moves the voltage of that capacitance by `VOLTAGE` of the largest
/// voltage of the set over a regular stage: the trapezoidal rule takes this
/// current as the derivative of the voltage (#157).
const CAPACITANCE: f64 = 1e-6;

/// Under the trapezoidal rule the first stage at t = 0+ took up a jump where
/// the voltage that the current of a capacitance moves it by over the stage
/// differs from that of the second stage by more than this fraction of the
/// largest voltage of the connected set, or a node voltage by more than that
/// voltage itself (the jump of the current of an inductance L gives L di / eps
/// there; an operating point that takes another segment in the second stage
/// moves a node voltage by less), ...
const JUMP: f64 = 1e-3;

/// ... and by more than this many times what `agree` lets pass in a set
/// without a voltage. Without a jump the two differ by what changes over the
/// interval and by the rounding that `agree` lets pass.
const JUMP_OVER_NONE: f64 = 1e3;

/// The second solution of a part as every element and link wrote it, each on
/// its own (`crate::sums`).
struct Written {
    terms: Vec<sums::Term>,
    /// The right-hand side of the elements.
    rhs: Vec<(usize, f64)>,
    /// The unknowns of the part and the currents of the capacitances.
    size: usize,
}

impl Written {
    fn new(
        part: &Part,
        elements: &[Box<dyn Element>],
        boundary: &[Entry],
        stage: &Stage,
        t: f64,
    ) -> Self {
        let n = part.unknowns.len();
        let size = n + elements.iter().map(|e| e.capacitances()).sum::<usize>();
        let (mut terms, mut rhs) = (Vec::new(), Vec::new());
        for entry in boundary {
            sums::terms(std::slice::from_ref(entry), &mut terms);
        }
        let (mut first, mut own_b) = (n, vec![0.0; size]);
        let mut own = Triplets {
            entries: Vec::new(),
        };
        for e in elements {
            let branches = e.capacitances();
            if branches == 0 {
                e.stamp(stage.alpha, &mut own);
                e.rhs(t, stage, &mut own_b[..n]);
            } else {
                e.stamp_start(t, stage, first, &mut own, &mut own_b);
                first += branches;
            }
            sums::terms(&own.entries, &mut terms);
            own.entries.clear();
            for (k, v) in own_b.iter_mut().enumerate().filter(|(_, v)| **v != 0.0) {
                rhs.push((k, std::mem::take(v)));
            }
        }
        Written { terms, rhs, size }
    }

    fn weak_sets(&self, part: &Part) -> Vec<sums::WeakSet> {
        let mut is_node = part.is_voltage.clone();
        is_node.resize(self.size, false);
        sums::weak_sets(&self.terms, &is_node)
    }
}

/// The system of the second solution, and the currents of the capacitances
/// that belong to the solution of the stage.
type Second = (System, Vec<f64>);

/// How a stage at t = 0+ ends. The fields are private to this module: a stage
/// ends in one of the three ways below, or with an error.
mod answer {
    use super::{PartError, PartLu, RunStart, Second, Settled, System};

    pub(super) struct Answer {
        settled: Settled,
        second: Option<Second>,
    }

    impl Answer {
        /// With the second solution `y` of `system`, which becomes the solution
        /// `x` of the stage.
        pub(super) fn second(
            settled: Settled,
            system: System,
            mut y: Vec<f64>,
            x: &mut [f64],
        ) -> Answer {
            let currents = y.split_off(x.len());
            x.copy_from_slice(&y);
            Answer {
                settled,
                second: Some((system, currents)),
            }
        }

        /// With the solution of the nodal equations that `x` holds, which the
        /// second solution confirms (`agree`). Never in a part where a matrix
        /// of t = 0+ was refused and sums took its place (`PartLu::refusal`):
        /// there rounding alone fixes that solution, and the refusal is the
        /// answer.
        pub(super) fn confirmed(
            lu: &PartLu,
            settled: Settled,
            second: Second,
        ) -> Result<Answer, PartError> {
            match &lu.refusal {
                Some(refused) => Err(PartError::NotUnique(refused.clone())),
                None => Ok(Answer {
                    settled,
                    second: Some(second),
                }),
            }
        }

        /// With the solution of the nodal equations that `x` holds and that
        /// nothing confirms: only in the first start of a run, and not where
        /// `confirmed` refuses. A second start was refused before, and that
        /// refusal is the answer (`RunStart::Second`).
        pub(super) fn nodal(
            lu: &PartLu,
            settled: Settled,
            second: Option<Second>,
        ) -> Result<Answer, PartError> {
            if let Some(refused) = &lu.refusal {
                return Err(PartError::NotUnique(refused.clone()));
            }
            match &lu.nodal_start {
                Some(RunStart::First | RunStart::Unrefined) => Ok(Answer { settled, second }),
                Some(RunStart::Second(refused)) => Err(PartError::NotUnique(refused.clone())),
                None => unreachable!("t = 0+ is solved with the factors of Lu::nodal_start"),
            }
        }

        pub(super) fn into_parts(self) -> (Settled, Option<Second>) {
            (self.settled, self.second)
        }
    }
}
use answer::Answer;

/// Says that `PartRun::take` made the second solution the solution of the
/// stage.
pub(super) struct SecondTaken(());

/// An error of the second solution for a part of `n` unknowns: those after them
/// are the currents of the capacitances, which the part has no name for.
fn within(e: PartError, n: usize) -> PartError {
    match e {
        PartError::Singular(k) => PartError::Singular(k.min(n.saturating_sub(1))),
        e => e,
    }
}

impl PartRun<'_> {
    /// `stage` for a stage at t = 0+: where the rounding of the capacitances
    /// shows in its solution, the second solution takes its place, and the
    /// operating points follow that one. So it does where the operating points
    /// do not settle: the rounding can throw them to and fro.
    pub(super) fn start_stage(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        self.lu.doubted = false;
        let answer = self.start_solution(stage, t, port_b, b, x, counts)?;
        let (settled, solution) = answer.into_parts();
        self.lu.doubted = false;
        self.watch_jump(stage, x, solution);
        Ok(settled)
    }

    /// The solution of `start_stage` in `x`, with the system of the second
    /// solution and the currents of the capacitances in the solution taken,
    /// where there is a second solution.
    fn start_solution(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Answer, PartError> {
        self.follow_node_voltages();
        // Without the common search: the second solution settles what the
        // rounding of the nodal equations does not. A doubtful segment counts
        // as not settled.
        let nodal = match self.stage_with(Common::Never, stage, t, port_b, b, x, counts) {
            Ok(settled) => Ok(settled),
            Err(e @ PartError::NotConverged { .. }) => Err(e),
            Err(e) => return Err(e),
        };
        let (mut y, system) = match self.second_solution(stage, t, port_b, counts) {
            Ok(Some(solution)) => solution,
            // Rounding errors alone fix the solution (E208): the nodal
            // equations, whose matrix is not examined, would hide it.
            Err(e @ PartError::NotUnique(_)) => return Err(e),
            // A wider interval may make the matrix regular
            // (`Simulator::solve_initial`, W222). The error only says so: it
            // is not reported, and at the widest interval the nodal equations
            // stay.
            Err(PartError::Singular(k)) if self.lu.second_needed => {
                return Err(within(PartError::Singular(k), x.len()));
            }
            other => {
                let why = match other {
                    Err(PartError::Singular(k)) => {
                        format!("its matrix is singular{}", self.beside(stage, t, k))
                    }
                    _ => "its refinement does not converge".to_string(),
                };
                let settled = match nodal {
                    Ok(settled) => settled,
                    Err(e) => self.stage_again(e, stage, t, port_b, b, x, counts)?,
                };
                let answer = Answer::nodal(self.lu, settled, None)?;
                counts.passed_over.add(WentOn::Start, t, &why);
                return Ok(answer);
            }
        };
        // Rounding alone fixed the solution of the nodal equations, and the
        // operating points followed it: they start again from the states, and
        // have to be moved to a solution before the elements advance.
        let iterated = !self.part.operating_points.is_empty();
        if let Some(refused) = self.lu.refusal.clone().filter(|_| iterated) {
            self.forget_operating_points();
            match self.second_solution(stage, t, port_b, counts) {
                Ok(Some((next, _))) => y = next,
                Ok(None) => return Err(PartError::NotUnique(refused)),
                Err(e) => return Err(within(e, x.len())),
            }
        }
        let given = self.capacitance_currents(t, stage, x);
        let mut unsettled = match nodal {
            Ok(settled) => {
                if self.lu.refusal.is_none()
                    && !(stage.commit && self.lu.take_second)
                    && agree(&system, &y, x, &given, stage.alpha / self.alpha_regular)
                    && self.in_segments(stage, &y)
                {
                    return Answer::confirmed(self.lu, settled, (system, given));
                }
                None
            }
            Err(e) => Some(e),
        };
        let settled = loop {
            // False where the second solution gave no answer on the way.
            let mut answered = true;
            for iterations in 0..MAX_OPERATING_POINT_ITERATIONS {
                let solved = self.take(&y, x);
                let moved = match self.move_operating_points(t, stage, x, solved) {
                    Ok(settled) => {
                        counts.iterations += iterations;
                        counts.max_iterations = counts.max_iterations.max(iterations);
                        return Ok(Answer::second(settled, system, y, x));
                    }
                    // A doubtful branch has forgotten its range: it moves
                    // at the next check.
                    Err(moved) => moved,
                };
                if moved.matrix {
                    *self.version += 1;
                    self.refresh(stage.alpha, t, counts)?;
                }
                match self.second_solution(stage, t, port_b, counts) {
                    Ok(Some((next, _))) => y = next,
                    Err(e @ PartError::NotUnique(_)) => return Err(e),
                    // Not back to the nodal equations: these are singular.
                    Err(PartError::Singular(_)) if self.lu.widens && self.lu.second_needed => {
                        return Err(PartError::Singular(0));
                    }
                    Err(e) if self.lu.refusal.is_some() => return Err(within(e, x.len())),
                    _ => {
                        answered = false;
                        break;
                    }
                }
            }
            // The solution of the nodal equations of a part solved by sums is
            // rounding alone, and operating points that agree with it say
            // nothing: only another second solution ends its stage.
            if answered && self.lu.refusal.is_some() && unsettled.is_none() {
                let solved = self.take(&y, x);
                let iterations = MAX_OPERATING_POINT_ITERATIONS;
                let settled = self.collect_not_converged(t, stage, x, solved, iterations)?;
                counts.iterations += iterations;
                counts.max_iterations = counts.max_iterations.max(iterations);
                return Ok(Answer::second(settled, system, y, x));
            }
            // Back to the nodal equations.
            self.follow_node_voltages();
            let Some(e) = unsettled.take() else {
                break self.stage_with(self.common(), stage, t, port_b, b, x, counts)?;
            };
            let settled = self.stage_again(e, stage, t, port_b, b, x, counts)?;
            if self.lu.refusal.is_some() {
                self.forget_operating_points();
            }
            // Neither settled on its own: once more from the segments that the
            // common search found.
            match self.second_solution(stage, t, port_b, counts) {
                Ok(Some((next, _))) => y = next,
                Err(e) if self.lu.refusal.is_some() => return Err(within(e, x.len())),
                Err(PartError::Singular(_)) if self.lu.widens && self.lu.second_needed => {
                    return Err(PartError::Singular(0));
                }
                _ => {
                    self.follow_node_voltages();
                    break settled;
                }
            }
        };
        let given = self.capacitance_currents(t, stage, x);
        let answer = Answer::nodal(self.lu, settled, Some((system, given)))?;
        let why = "its operating points do not settle";
        counts.passed_over.add(WentOn::Start, t, why);
        Ok(answer)
    }

    /// `stage` after one that did not settle and ended with the error
    /// `unsettled` (E205), with the common search. Without it (`together`)
    /// that error stays the answer, unless an operating point was doubtful
    /// (`PartLu::doubted`; giving up there would end a trial that used to have an
    /// answer): another iteration, from where the last one was left, could
    /// settle where the run stopped before. The last
    /// check of that stage moved the operating points, and the factors are
    /// those of before.
    #[allow(clippy::too_many_arguments)]
    fn stage_again(
        &mut self,
        unsettled: PartError,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        if !self.together && !self.lu.doubted {
            return Err(unsettled);
        }
        self.follow_node_voltages();
        *self.version += 1;
        let again = match self.refresh(stage.alpha, t, counts) {
            Ok(()) => self.stage_with(self.common(), stage, t, port_b, b, x, counts),
            Err(e) => Err(e),
        };
        again.map_err(|e| match e {
            PartError::NotConverged { .. } => e,
            // A matrix that is singular on the way must not widen the
            // interval of t = 0+ (`Simulator::solve_initial`).
            _ => unsettled,
        })
    }

    /// The operating points start again from the states: they followed a
    /// solution that rounding alone fixed. The segments stay: they are only
    /// where the search begins.
    fn forget_operating_points(&mut self) {
        for e in self.elements.iter_mut() {
            e.forget_operating_point();
        }
    }

    /// Whether every operating point agrees with the node voltages `x` too.
    /// That two solutions agree (`agree`) does not say so: in a steep segment
    /// the rounding of the nodal equations holds an element where the refined
    /// solution puts it just outside (#425, ADR 0065).
    fn in_segments(&self, stage: &Stage, x: &[f64]) -> bool {
        let points = &self.part.operating_points;
        points.iter().all(|&i| match self.elements[i].segmented() {
            Some(e) => {
                let (scale, offset) = e.argument(stage);
                let at = scale * e.branch_voltage(x) + offset;
                e.curve()
                    .holds(e.segment(), at, e.own_rounding(stage, x), 0.0)
            }
            None => true,
        })
    }

    /// The currents of the capacitances as the node voltages `x` give them.
    fn capacitance_currents(&self, t: f64, stage: &Stage, x: &[f64]) -> Vec<f64> {
        let mut currents = Vec::new();
        for e in self.elements.iter() {
            currents.extend((0..e.capacitances()).map(|k| e.capacitance_current(k, t, stage, x)));
        }
        currents
    }

    /// Under the trapezoidal rule, keeps what the first stage at t = 0+ gave
    /// (`x`, and how far the currents of the capacitances move their voltages
    /// over the stage); the second stage compares its own with it (`jumped`).
    /// `solved` is what `start_solution` gave: without a second solution in
    /// both stages nothing is compared.
    fn watch_jump(&mut self, stage: &Stage, x: &[f64], solved: Option<Second>) {
        let first = self.lu.first.take();
        let Some((system, currents)) = solved else {
            return;
        };
        if !stage.commit && first.is_none() {
            return;
        }
        let n = x.len();
        let mut y = x.to_vec();
        y.extend(currents);
        // i / (alpha C): the matrix holds -1 / (alpha C) on the diagonal of the
        // row of the current of a capacitance.
        let mut moves = y.clone();
        for &(row, col, a) in &system.entries {
            if row == col && row >= n {
                moves[row] = y[row] * a.abs();
            }
        }
        match first {
            None => self.lu.first = Some(moves),
            Some(first) => self.lu.jumped = jumped(&first, &moves, &system, &y, n),
        }
    }

    /// The currents of the capacitances follow from the node voltages.
    fn follow_node_voltages(&mut self) {
        for e in self.elements.iter_mut() {
            e.set_start_currents(None);
        }
    }

    /// Makes `y`, the node voltages and the currents of the capacitances, the
    /// solution of the stage.
    fn take(&mut self, y: &[f64], x: &mut [f64]) -> Solved {
        let (nodes, mut currents) = y.split_at(x.len());
        x.copy_from_slice(nodes);
        for e in self.elements.iter_mut() {
            let (own, others) = currents.split_at(e.capacitances());
            if !own.is_empty() {
                e.set_start_currents(Some(own));
            }
            currents = others;
        }
        Solved::by_second_solution(SecondTaken(()))
    }

    /// The refined solution of `stage` with the currents of the capacitances
    /// as unknowns after those of the part, and its system; `None` when the
    /// refinement does not settle. The error is `PartError::Singular` with
    /// the unknown that cannot be determined when the matrix is singular to
    /// working precision, and `PartError::NotUnique` when rounding errors
    /// alone fix its solution (`crate::unique`).
    fn second_solution(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        counts: &mut Counts,
    ) -> Result<Option<(Vec<f64>, System)>, PartError> {
        #[cfg(test)]
        if tests::unsettled(self.lu.refusal.is_some()) {
            return Ok(None);
        }
        let n = self.part.unknowns.len();
        let mut b = vec![0.0; n];
        for &(unknown, port) in &self.part.ports {
            b[unknown] += port_b[port];
        }
        let mut m = Triplets {
            entries: Vec::with_capacity(8 * n),
        };
        m.entries.extend_from_slice(self.boundary);
        for e in self.elements.iter() {
            let branches = e.capacitances();
            if branches == 0 {
                e.stamp(stage.alpha, &mut m);
                e.rhs(t, stage, &mut b[..n]);
            } else {
                let first = b.len();
                b.resize(first + branches, 0.0);
                e.stamp_start(t, stage, first, &mut m, &mut b);
            }
        }
        let entries = m.entries;
        // The matrix is the one of the stage before unless a state changed.
        let held = self.lu.start.take();
        let held = held.filter(|s| s.alpha == stage.alpha && s.version == *self.version);
        let slot = match held {
            Some(slot) => slot,
            None => {
                let assemble = |m: &mut dyn Stamp| {
                    for &(row, col, value) in &entries {
                        m.add(row, col, value);
                    }
                };
                let sparse = matches!(self.part.solver, Solver::Sparse(_));
                counts.factorizations += 1;
                let mut doubt = None;
                let made =
                    Solver::new(sparse, b.len(), assemble).factor_unique(assemble, &mut doubt);
                let factors = match made {
                    Ok(factors) => factors,
                    Err(e) => {
                        let refused = self.second_error(e, stage, t);
                        // Without the sums of a floating set a wider interval
                        // would have been taken before this solution
                        // (`PartLu::widens`).
                        if self.lu.widens && self.lu.second_needed {
                            return Err(PartError::Singular(0));
                        }
                        // Singular to working precision is the same rounding
                        // where another matrix of the part was refused.
                        if self.lu.summed || matches!(refused, PartError::NotUnique(_)) {
                            return self.solution_by_sums(
                                stage,
                                t,
                                port_b,
                                (entries, b),
                                refused,
                                counts,
                            );
                        }
                        return Err(refused);
                    }
                };
                if let Some(found) = doubt {
                    let name = self.capacitance_name(found.unknown);
                    counts.doubted(Doubt {
                        time_s: t,
                        part: self.index,
                        found: *found,
                        name,
                    });
                }
                Slot {
                    alpha: stage.alpha,
                    version: *self.version,
                    factors,
                    refused: None,
                    pass: super::accept::Pass::SECOND_SOLUTION,
                }
            }
        };
        let factors = &self.lu.start.insert(slot).factors;
        let scales = scales(&entries, b.len(), &self.part.is_voltage);
        let mut y = vec![0.0; b.len()];
        factors.solve(&b, &mut y);
        let refined = refine(factors, &entries, &b, &mut y, &scales);
        counts.solves += 1 + refined.solves;
        let settled = refined.stopped.is_none_or(|(_, c)| c <= REFINED);
        Ok((settled && y.iter().all(|v| v.is_finite()))
            .then_some((y, System { entries, b, scales })))
    }

    /// `second_solution` where its matrix is refused (`refused`, E208). The
    /// equation of one node of every set of nodes that is weakly held is
    /// replaced by the sum of the equations of the set, made from the values
    /// that the elements wrote: what joins the nodes of the set cancels
    /// before it is rounded (`crate::sums`). The solution counts only where
    /// the new matrix is `unique::RESOLVED`; so must be the matrices of the
    /// steps after it (`PartLu::summed`).
    #[cold]
    #[inline(never)]
    fn solution_by_sums(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        (entries, b): (Vec<Entry>, Vec<f64>),
        refused: PartError,
        counts: &mut Counts,
    ) -> Result<Option<(Vec<f64>, System)>, PartError> {
        let size = b.len();
        let mut written = Written::new(self.part, self.elements, self.boundary, stage, t);
        let ports = self.part.ports.iter();
        (written.rhs).extend(ports.map(|&(unknown, port)| (unknown, port_b[port])));
        let sets = written.weak_sets(self.part);
        if sets.is_empty() {
            return Err(refused);
        }
        if matches!(self.lu.nodal_start, Some(RunStart::Unrefined)) {
            if let PartError::NotUnique(e) = &refused {
                self.lu.refused = Some(e.clone());
            }
            return Err(refused);
        }
        let (summed, summed_b) = sums::system(&written.terms, &written.rhs, &sets, size);
        let assemble = |m: &mut dyn Stamp| {
            for &(row, col, value) in &summed {
                m.add(row, col, value);
            }
        };
        let sparse = matches!(self.part.solver, Solver::Sparse(_));
        counts.factorizations += 1;
        let made = Solver::new(sparse, size, assemble).factor_unique_reusing(
            assemble,
            None,
            None,
            crate::unique::RESOLVED,
            &mut None,
        );
        // Also where the sums are singular: a wider interval (W222) would
        // hide what the examination found.
        let Ok(factors) = made else {
            return Err(refused);
        };
        let scales = scales(&entries, size, &self.part.is_voltage);
        let mut y = vec![0.0; size];
        factors.solve(&summed_b, &mut y);
        let refined = refine(&factors, &summed, &summed_b, &mut y, &scales);
        counts.solves += 1 + refined.solves;
        let settled = refined.stopped.is_none_or(|(_, c)| c <= REFINED);
        if !settled || !y.iter().all(|v| v.is_finite()) {
            return Err(refused);
        }
        self.lu.summed = true;
        if let PartError::NotUnique(refused) = refused {
            self.lu.refusal.get_or_insert(refused);
        }
        for (k, v) in y.iter().enumerate().take(self.part.unknowns.len()) {
            if self.part.is_voltage[k] && v.abs() > self.lu.largest.0 {
                self.lu.largest = (v.abs(), k);
            }
        }
        Ok(Some((y, System { entries, b, scales })))
    }

    /// The components in the equation of the unknown `k` of the second solution, for
    /// a message: " at C1, R2, R3"; nothing where there are none.
    #[cold]
    fn beside(&self, stage: &Stage, t: f64, k: usize) -> String {
        const NAMED: usize = 6;
        let mut first = self.part.unknowns.len();
        let mut names = Vec::new();
        for e in self.elements.iter() {
            let mut own = Triplets {
                entries: Vec::new(),
            };
            let branches = e.capacitances();
            if branches == 0 {
                e.stamp(stage.alpha, &mut own);
            } else {
                let mut b = vec![0.0; first + branches];
                e.stamp_start(t, stage, first, &mut own, &mut b);
                first += branches;
            }
            if own.entries.iter().any(|&(row, _, v)| row == k && v != 0.0) {
                names.push(e.name());
            }
        }
        if names.is_empty() {
            return String::new();
        }
        names.sort_unstable();
        let more = if names.len() > NAMED { ", ..." } else { "" };
        names.truncate(NAMED);
        format!(" at {}{more}", names.join(", "))
    }

    /// The name of the current of a capacitance that an unknown of the second
    /// solution after those of the part stands for; none for an unknown of the
    /// part.
    fn capacitance_name(&self, unknown: usize) -> Option<String> {
        let mut first = self.part.unknowns.len();
        if unknown < first {
            return None;
        }
        for e in self.elements.iter() {
            let branches = e.capacitances();
            if first <= unknown && unknown < first + branches {
                return Some(format!("I({})", e.name()));
            }
            first += branches;
        }
        None
    }

    /// A failed factorization of the matrix of the second solution as an
    /// error of the part. An unknown after those of the part is the current
    /// of a capacitance, named after it.
    fn second_error(&self, error: FactorError, stage: &Stage, t: f64) -> PartError {
        let n = self.part.unknowns.len();
        // The first unknown of the currents of every element.
        let mut firsts = Vec::with_capacity(self.elements.len());
        let mut first = n;
        for e in self.elements.iter() {
            firsts.push(first);
            first += e.capacitances();
        }
        let mut error = factor_error(error, self.elements, |k, e, m| {
            if e.capacitances() == 0 {
                e.stamp(stage.alpha, m);
            } else {
                e.stamp_start(t, stage, firsts[k], m, &mut vec![0.0; first]);
            }
        });
        if let PartError::NotUnique(e) = &mut error {
            if e.unknown >= n {
                let u = e.unknown;
                let of = (0..firsts.len())
                    .find(|&k| firsts[k] <= u && u < firsts[k] + self.elements[k].capacitances());
                e.name = of.map(|k| format!("I({})", self.elements[k].name()));
                e.unknown = 0;
            }
        }
        error
    }
}

/// True when the first stage at t = 0+ under the trapezoidal rule took up a
/// jump: `first` and `second` (the node voltages, then what the currents of
/// the capacitances move their voltages by over the stage) differ by more
/// than the largest voltage of the connected set in the second stage (a node
/// voltage) or `JUMP` of it (a capacitance), and by more than
/// `JUMP_OVER_NONE` times what `agree` lets pass in a set without a voltage.
/// `y` is the solution of the second stage with the currents of the
/// capacitances after the `n` unknowns of the part, and `system` that of its
/// second solution.
fn jumped(first: &[f64], second: &[f64], system: &System, y: &[f64], n: usize) -> bool {
    let System { entries, b, scales } = system;
    let (largest, terms) = (scales.largest(y), scales.terms(entries, b, y));
    first
        .iter()
        .zip(second)
        .enumerate()
        .filter(|&(k, _)| k >= n || scales.is_voltage[k])
        .any(|(k, (a, b))| {
            let set = 2 * scales.set[k] + 1;
            let share = if k < n { 1.0 } else { JUMP };
            let bound = (share * largest[set]).max(JUMP_OVER_NONE * NO_VOLTAGE * terms[set]);
            (a - b).abs() > bound
        })
}

/// The matrix of the second solution, as the elements wrote it, its right-hand
/// side and the scales of its unknowns.
struct System {
    entries: Vec<Entry>,
    b: Vec<f64>,
    scales: Scales,
}

/// The connected sets of the system: what its entries join. The unknowns
/// after those of the part are the currents of the capacitances.
pub(super) fn scales(entries: &[Entry], size: usize, is_voltage: &[bool]) -> Scales {
    let mut sets = Sets::new(size);
    for &(row, col, _) in entries {
        sets.join(row, col);
    }
    let mut is_voltage = is_voltage.to_vec();
    is_voltage.resize(size, false);
    Scales {
        set: (0..size).map(|k| sets.find(k)).collect(),
        is_voltage,
    }
}

/// A current in the comparison of the two solutions.
struct Compared {
    set: usize,
    /// Its value in the corrected solution, and the difference.
    value: f64,
    difference: f64,
    /// What the last digits of the node voltages make of it.
    digits: f64,
}

/// True when the solution `x` of the nodal equations agrees with `y` in every
/// node voltage, in the currents that are unknowns, in those of the
/// conductances between two nodes and from a node to gnd, and in those of the
/// capacitances (`given` in `x`).
fn agree(system: &System, y: &[f64], x: &[f64], given: &[f64], longer: f64) -> bool {
    let System { entries, b, scales } = system;
    let n = x.len();
    let voltage = |k: usize| k < n && scales.is_voltage[k];
    let (largest, terms) = (scales.largest(y), scales.terms(entries, b, y));
    let off = |k: usize| {
        let (largest, none) = (largest[scales.of(k)], NO_VOLTAGE * terms[scales.of(k)]);
        let allowed = if largest > none {
            VOLTAGE * largest
        } else {
            none
        };
        (x[k] - y[k]).abs() > allowed
    };
    if (0..n).any(|k| voltage(k) && off(k)) {
        return false;
    }
    // 1 / (alpha C) of every capacitance, for the regular alpha.
    let mut per_ampere = vec![0.0_f64; y.len() - n];
    for &(row, col, a) in entries {
        if row == col && row >= n {
            per_ampere[row - n] += a.abs() * longer;
        }
    }
    let moves = |k: usize, given: f64| {
        let set = 2 * scales.set[k] + 1;
        let allowed = (VOLTAGE * largest[set]).max(NO_VOLTAGE * terms[set]);
        (given - y[k]).abs() * per_ampere[k - n] > allowed
    };
    let mut currents = Vec::new();
    // Per node: the sum of its conductances (the one to gnd), the largest of
    // them, and the rounding of the sum of its currents.
    let mut nodes = vec![(0.0_f64, 0.0_f64, 0.0_f64); n];
    for &(row, col, g) in entries {
        if !(voltage(row) && voltage(col)) {
            continue;
        }
        let (sum, most, digits) = &mut nodes[row];
        *sum += g;
        *most = most.max(g.abs());
        *digits += LAST_DIGITS * (g * y[col]).abs();
        if row != col {
            currents.push(Compared {
                set: scales.set[row],
                value: g * (y[row] - y[col]),
                difference: g * ((x[row] - y[row]) - (x[col] - y[col])),
                digits: LAST_DIGITS * g.abs() * (y[row].abs() + y[col].abs()),
            });
        }
    }
    let mut digits_of = vec![0.0_f64; n];
    for &(row, col, _) in entries {
        if voltage(row) && col < n && !voltage(col) {
            digits_of[col] = digits_of[col].max(nodes[row].2);
        }
    }
    for (k, &(g, most, digits)) in nodes.iter().enumerate() {
        let (g, digits) = if !voltage(k) {
            (1.0, digits_of[k])
        } else if g.abs() > 1e-12 * most {
            (g, digits)
        } else {
            continue;
        };
        currents.push(Compared {
            set: scales.set[k],
            value: g * y[k],
            difference: g * (x[k] - y[k]),
            digits,
        });
    }
    let mut most = vec![0.0_f64; y.len()];
    let values = currents.iter().map(|c| (c.set, c.value));
    for (set, i) in values.chain((n..y.len()).map(|k| (scales.set[k], y[k]))) {
        most[set] = most[set].max(i.abs());
    }
    currents.iter().all(|c| {
        let allowed = (CURRENT * c.value.abs()).max(NO_CURRENT * most[c.set]);
        c.difference.abs() <= allowed + c.digits
    }) && (n..y.len()).zip(given).all(|(k, given)| {
        (given - y[k]).abs() <= CAPACITANCE * most[scales.set[k]] && !moves(k, *given)
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::{Cell, RefCell};
    use std::ops::Range;

    thread_local! {
        /// The calls of `second_solution` on this thread so far, in parts that
        /// sums have solved, and those that give no solution, as if the
        /// refinement had not settled.
        static CALLS: RefCell<(usize, Range<usize>)> = const { RefCell::new((0, 0..0)) };
        /// The calls in every part count: a second start is under way. It does
        /// not follow from what the parts know of it, which is under test.
        static EVERY_PART: Cell<bool> = const { Cell::new(false) };
    }

    /// Counts from 0 again; the calls in `none` give no solution.
    pub(in crate::sim) fn give_none(none: Range<usize>) {
        CALLS.set((0, none));
        EVERY_PART.set(false);
    }

    /// From now on the calls in every part count.
    pub(in crate::sim) fn second_start() {
        EVERY_PART.set(true);
    }

    /// The calls since `give_none`.
    pub(in crate::sim) fn calls() -> usize {
        CALLS.with_borrow(|c| c.0)
    }

    pub(super) fn unsettled(summed: bool) -> bool {
        if !summed && !EVERY_PART.get() {
            return false;
        }
        CALLS.with_borrow_mut(|(calls, none)| {
            *calls += 1;
            none.contains(&(*calls - 1))
        })
    }
}
