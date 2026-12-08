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
use super::parts::{Counts, Entry, PartError, PartRun, Slot};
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
/// largest current of the set: it is 0 in a dc circuit.
const CAPACITANCE: f64 = 1e-6;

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
        self.follow_node_voltages();
        let unsettled = match self.stage(stage, t, port_b, b, x, counts) {
            Ok(()) => None,
            Err(e @ PartError::NotConverged { .. }) => Some(e),
            Err(e) => return Err(e),
        };
        let Some((mut y, system)) = self.second_solution(stage, t, port_b, counts) else {
            return unsettled.map_or(Ok(()), Err);
        };
        if unsettled.is_none() {
            // The currents of the capacitances as the node voltages give them.
            let mut given = Vec::with_capacity(y.len() - x.len());
            for e in self.elements.iter() {
                given.extend((0..e.capacitances()).map(|k| e.capacitance_current(k, t, stage, x)));
            }
            if agree(&system, &y, x, &given) {
                return Ok(());
            }
        }
        for iterations in 0..MAX_OPERATING_POINT_ITERATIONS {
            self.take(&y, x);
            let (any_moved, matrix_changed) = self.move_operating_points(t, stage, x);
            if !any_moved {
                counts.iterations += iterations;
                counts.max_iterations = counts.max_iterations.max(iterations);
                return Ok(());
            }
            if matrix_changed {
                *self.version += 1;
                self.refresh(stage.alpha, counts)
                    .map_err(PartError::Singular)?;
            }
            match self.second_solution(stage, t, port_b, counts) {
                Some((next, _)) => y = next,
                None => break,
            }
        }
        // Back to the nodal equations.
        self.follow_node_voltages();
        match unsettled {
            Some(e) => Err(e),
            None => self.stage(stage, t, port_b, b, x, counts),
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
    /// matrix is singular to working precision or the refinement does not
    /// settle.
    fn second_solution(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        counts: &mut Counts,
    ) -> Option<(Vec<f64>, System)> {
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
                Slot {
                    alpha: stage.alpha,
                    version: *self.version,
                    factors: Solver::new(sparse, b.len(), assemble)
                        .factor(assemble)
                        .ok()?,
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
        (settled && y.iter().all(|v| v.is_finite())).then_some((y, System { entries, b, scales }))
    }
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
fn agree(system: &System, y: &[f64], x: &[f64], given: &[f64]) -> bool {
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
    }) && (n..y.len())
        .zip(given)
        .all(|(k, given)| (given - y[k]).abs() <= CAPACITANCE * most[scales.set[k]])
}
