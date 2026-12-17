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
use super::parts::{factor_error, Counts, Doubt, Entry, PartError, PartRun, Slot};
use crate::element::Stage;
use crate::linalg::{refine, Scales, Solver, Stamp};
use crate::sparse::Triplets;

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
    ) -> Result<(), PartError> {
        let solved = self.start_solution(stage, t, port_b, b, x, counts)?;
        self.watch_jump(stage, x, solved);
        Ok(())
    }

    /// The solution of `start_stage` in `x`, with the system of the second
    /// solution and the currents of the capacitances in the solution taken;
    /// `None` without a second solution.
    fn start_solution(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Option<(System, Vec<f64>)>, PartError> {
        self.follow_node_voltages();
        let unsettled = match self.stage(stage, t, port_b, b, x, counts) {
            Ok(()) => None,
            Err(e @ PartError::NotConverged { .. }) => Some(e),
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
                return Err(PartError::Singular(k.min(x.len().saturating_sub(1))));
            }
            _ => return unsettled.map_or(Ok(None), Err),
        };
        let given = self.capacitance_currents(t, stage, x);
        if unsettled.is_none()
            && !(stage.commit && self.lu.take_second)
            && agree(&system, &y, x, &given, stage.alpha / self.alpha_regular)
        {
            return Ok(Some((system, given)));
        }
        for iterations in 0..MAX_OPERATING_POINT_ITERATIONS {
            self.take(&y, x);
            let (any_moved, matrix_changed) = self.move_operating_points(t, stage, x);
            if !any_moved {
                counts.iterations += iterations;
                counts.max_iterations = counts.max_iterations.max(iterations);
                let currents = y.split_off(x.len());
                return Ok(Some((system, currents)));
            }
            if matrix_changed {
                *self.version += 1;
                self.refresh(stage.alpha, t, counts)?;
            }
            match self.second_solution(stage, t, port_b, counts) {
                Ok(Some((next, _))) => y = next,
                Err(e @ PartError::NotUnique(_)) => return Err(e),
                _ => break,
            }
        }
        // Back to the nodal equations.
        self.follow_node_voltages();
        if let Some(e) = unsettled {
            return Err(e);
        }
        self.stage(stage, t, port_b, b, x, counts)?;
        let given = self.capacitance_currents(t, stage, x);
        Ok(Some((system, given)))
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
    fn watch_jump(&mut self, stage: &Stage, x: &[f64], solved: Option<(System, Vec<f64>)>) {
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
    fn take(&mut self, y: &[f64], x: &mut [f64]) {
        let (nodes, mut currents) = y.split_at(x.len());
        x.copy_from_slice(nodes);
        for e in self.elements.iter_mut() {
            let (own, others) = currents.split_at(e.capacitances());
            if !own.is_empty() {
                e.set_start_currents(Some(own));
            }
            currents = others;
        }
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
                let factors = Solver::new(sparse, b.len(), assemble)
                    .factor_unique(assemble, &mut doubt)
                    .map_err(|e| self.second_error(e, stage, t))?;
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
    fn second_error(&self, error: crate::linalg::FactorError, stage: &Stage, t: f64) -> PartError {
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
fn scales(entries: &[Entry], size: usize, is_voltage: &[bool]) -> Scales {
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
