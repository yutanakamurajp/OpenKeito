//! The dc solution of the steady-state initialization (format 0.16 on).
//!
//! An inductor is an exact short circuit in it: its current is an unknown
//! of its own, and its equation says that its two nodes have one voltage.
//! The system of the dc solution is therefore that of the run (its stamps at
//! zero frequency) followed by one unknown per inductor.
//!
//! Loops of inductors and voltage sources are the one place where these
//! equations do not give one solution, and they are found in the graph of
//! those branches before anything is solved (`Inductors`): a loop with a
//! voltage has no steady state, and a loop without one has many, of which
//! the one without flux linkage is taken.
//!
//! A set of nodes that only capacitors (and open switches) join to the rest
//! has no dc voltage of its own: its node equations add up to 0. It takes
//! the voltage at which the charge of its capacitors to the rest is 0
//! (`Island`), where it arrives from rest when the sources rise, the dual of
//! the loops of inductors (#145).
//!
//! What the solution of the linear system leaves open by rounding is closed
//! by iterative refinement (`linalg::refine`), which also tells a system
//! that cannot be solved from one that can.

use super::{Equations, RunStats, SimError, Simulator, MAX_OPERATING_POINT_ITERATIONS};
use crate::element::{volt, DcBranch, Node, OperatingPoint, Tolerance};
use crate::linalg::{refine, Complex64, FactorError, Scales, Solver, Stamp};
use crate::sparse::Triplets;

/// The refinement of the linear solution must end with a correction below
/// this, relative to the largest voltage or current of the connected set;
/// otherwise the equations are singular to working precision.
const REFINED: f64 = 1e-9;

/// A voltage or a current of a diode below this fraction of the largest one
/// of its connected set counts as zero: with refinement, and without it.
const ZERO_REFINED: f64 = 1e-13;
const ZERO: f64 = 1e-9;

/// And the sine at a diode, below this fraction of the largest phasor of a
/// node voltage.
const ZERO_SINE: f64 = 1e-12;

/// The departure of a connected set from its dc solution is relative to at
/// least this fraction of the voltage that its largest inductor current
/// gives across the smallest resistance of a node (in a set without
/// resistances, of the voltage that brings an inductor to its current within
/// one time step). It only counts where inductors hold every node of the set
/// at 0 V dc.
const LEAST_AMPLITUDE: f64 = 1e-3;

/// And relative to at least this fraction of the largest dc voltage of all
/// sets: a set that a dependent source drives from a difference of 0 V is at
/// the rounding of the others (and at least at a fraction of what the source
/// gives from its read side, `steady::LEAST_DRIVEN`).
const LEAST_OF_ALL: f64 = 1e-12;

/// A dc voltage of a connected set below this fraction of the largest dc
/// voltage of all sets, of the voltage that its largest inductor current
/// gives across its smallest resistance (`LEAST_AMPLITUDE`) and of the
/// largest L·i/h of its inductors is the rounding of the solution: the set has
/// no voltage of its own. The rounding of the run reached 2.5e-8 of the
/// second where a large inductor carries a large current, and 2.8e-14 of the
/// third.
pub(super) const ROUNDING: f64 = 1e-9;

/// The departure of a connected set of the dc part is relative to at least
/// this fraction of the largest dc value or amplitude of the sine of the sets
/// that capacitors join to it. The node between the capacitor and the resistor
/// of a snubber has no voltage of its own in the steady state, and the rounding
/// of the voltage on the other side of the capacitor moves it by up to 1e-5 of
/// that voltage (5 mF at steps of 1 us). A circuit of its own voltage that a
/// capacitor joins to a higher one keeps its own scale down to this fraction.
pub(super) const LEAST_BESIDE_CAPACITORS: f64 = 1e-2;

/// The column sums of the node equations of a set below this fraction of
/// their largest entry count as 0: the conductances between its own nodes
/// cancel there, up to the rounding of their sum.
const CANCEL: f64 = 64.0 * f64::EPSILON;

/// A set of node voltages that only capacitors join to the rest (#145): the
/// equation of `row` is that of its charge, sum C (v - v_other) = 0 over the
/// capacitors to the rest. Without one, `row` is at 0 V.
struct Island {
    row: usize,
    nodes: Vec<usize>,
}

/// Disjoint sets of 0..n.
pub(super) struct Sets(Vec<usize>);

impl Sets {
    pub fn new(n: usize) -> Sets {
        Sets((0..n).collect())
    }
    pub fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    /// Joins the sets of `a` and `b`; false when they were one already.
    pub fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
        a != b
    }
}

/// The dc solution, and what the comparison of the run with it needs.
pub(super) struct DcSolution {
    /// Every unknown of the run.
    pub x: Vec<f64>,
    /// The unknowns that the dc part holds.
    pub touched: Vec<bool>,
    /// The node voltages of the dc part, by connected sets (gnd joins
    /// nothing).
    pub sets: Vec<DcSet>,
}

/// The node voltages of one connected set of the dc part.
pub(super) struct DcSet {
    pub unknowns: Vec<usize>,
    /// The voltage below which a departure has no meaning
    /// (`LEAST_AMPLITUDE`).
    pub least_amplitude: f64,
    /// The same number for the sets that capacitors join.
    pub group: usize,
    /// The voltage below which the set has no voltage of its own
    /// (`ROUNDING`).
    pub rounding: f64,
    /// The largest current of an inductor of the set.
    pub current: f64,
    /// The largest conductance of a node of the set.
    pub conductance: f64,
    /// The conductance of each node of `unknowns` (the resistances at it).
    pub conductances: Vec<f64>,
}

/// An inductor of the dc part, with its nodes among the unknowns of the run.
struct Inductor {
    element: usize,
    a: Node,
    b: Node,
    henries: f64,
    /// For an inductor that closes a loop: the inductors of the loop, itself
    /// included, each with its inductance as a fraction of the largest, signed
    /// by its direction in the loop. The equation of its current is that the
    /// flux linkage of the loop is 0; that of any other inductor is that its
    /// voltage is 0.
    flux: Option<Vec<(usize, f64)>>,
    /// The `vcvs` and `ccvs` whose outputs are in that loop: its voltage is
    /// known only from the solution (#144).
    outputs: Vec<usize>,
}

/// The inductors of the dc part and the equations of their currents.
struct Inductors {
    list: Vec<Inductor>,
    /// The unknown of the current of the first; the others follow.
    first: usize,
}

/// A branch of a forest: a given voltage (its element and its value), the
/// output of a dependent source of voltage (its element) or an inductor (its
/// place in the list).
#[derive(Clone, Copy)]
enum Branch {
    Voltage(usize, f64),
    Output(usize),
    Inductor(usize),
}

/// A spanning forest of a graph whose branches have directions.
struct Forest {
    /// For every node but the roots: the node above it, the branch to that
    /// node, and +1 when the branch leads there, -1 when it comes from there.
    above: Vec<Option<(usize, Branch, f64)>>,
    depth: Vec<usize>,
}

impl Forest {
    /// The forest of the branches (from, to, branch), the first ones first,
    /// and the branches that close a loop with it.
    fn new(nodes: usize, branches: &[(usize, usize, Branch)]) -> (Forest, Vec<usize>) {
        let mut sets = Sets::new(nodes);
        let mut at: Vec<Vec<(usize, Branch, f64)>> = vec![Vec::new(); nodes];
        let mut closing = Vec::new();
        for (k, &(a, b, branch)) in branches.iter().enumerate() {
            if sets.join(a, b) {
                at[a].push((b, branch, 1.0));
                at[b].push((a, branch, -1.0));
            } else {
                closing.push(k);
            }
        }
        let mut forest = Forest {
            above: vec![None; nodes],
            depth: vec![0; nodes],
        };
        let mut next: Vec<usize> = (0..nodes).filter(|&n| sets.find(n) == n).collect();
        while let Some(n) = next.pop() {
            for &(m, branch, sign) in &at[n] {
                if forest.above[n].is_none_or(|(up, ..)| up != m) {
                    forest.above[m] = Some((n, branch, -sign));
                    forest.depth[m] = forest.depth[n] + 1;
                    next.push(m);
                }
            }
        }
        (forest, closing)
    }

    /// The branches on the way from node `a` to node `b` of one tree, with +1
    /// for those that lead that way.
    fn way(&self, mut a: usize, mut b: usize) -> Vec<(Branch, f64)> {
        let mut way = Vec::new();
        while a != b {
            let from_a = self.depth[a] >= self.depth[b];
            let end = if from_a { &mut a } else { &mut b };
            let Some((up, branch, sign)) = self.above[*end] else {
                break;
            };
            way.push((branch, if from_a { sign } else { -sign }));
            *end = up;
        }
        way
    }
}

impl Inductors {
    /// Finds the inductors of the dc part and the loops they form with each
    /// other and with the branches of a given voltage (voltage sources,
    /// closed ideal switches, the sense ports of dependent sources) and the
    /// outputs of dependent sources of voltage.
    ///
    /// The forest of these branches takes the voltages and the outputs first,
    /// so an inductor closes every other loop. (Loops of voltages alone are left to the
    /// equations, which are singular.) The voltage of such an inductor
    /// follows from the loop: when the sources there do not cancel, there is
    /// no steady state. When they do, every current round the loop is one.
    /// The one taken has no flux linkage in the loop, sum L i = 0: the loop
    /// has no resistance, so this is where the circuit arrives from rest when
    /// its sources rise together, however they rise. It depends neither on
    /// the forest nor on the order and the directions of the components: the
    /// loops of any forest span the same equations, and on the currents that
    /// Kirchhoff's current law leaves free they are the minimum of the energy
    /// sum L i^2 / 2.
    ///
    /// The voltage of an output follows from the solution. A loop with one
    /// takes the same equation, and the voltage of its closing inductor is
    /// looked at after the solution (`held_outputs`): before, its current
    /// was left to the rounding of a singular matrix (#144). Where the
    /// voltage is not 0, the current of the loop was not free: the sense
    /// port of a dependent source in the loop or around it decides it. The
    /// inductors are then found again with that output left out of the
    /// forest (`without`), as up to v0.27.0, and only where that solution
    /// fails too has the loop no steady state.
    fn new(sim: &Simulator, without: &[usize]) -> Result<Inductors, SimError> {
        let ground = sim.labels.len();
        let mut list: Vec<Inductor> = Vec::new();
        let mut branches = Vec::new();
        for (element, e) in sim.elements.iter().enumerate() {
            let branch = e.dc_branch().filter(|_| sim.dc_part[element]);
            let Some((a, b, branch)) = branch else {
                continue;
            };
            let [a, b] = [a, b].map(|n| n.map(|k| sim.layout.unknown(element, k)));
            let branch = match branch {
                DcBranch::Voltage(v) => Branch::Voltage(element, v),
                DcBranch::Inductance(henries) => {
                    list.push(Inductor {
                        element,
                        a,
                        b,
                        henries,
                        flux: None,
                        outputs: Vec::new(),
                    });
                    Branch::Inductor(list.len() - 1)
                }
            };
            branches.push((a.unwrap_or(ground), b.unwrap_or(ground), branch));
        }
        for (element, e) in sim.elements.iter().enumerate() {
            let output =
                (e.dc_output()).filter(|_| sim.dc_part[element] && !without.contains(&element));
            if let Some((a, b)) = output {
                let [a, b] = [a, b].map(|n| n.map(|k| sim.layout.unknown(element, k)));
                let branch = Branch::Output(element);
                branches.push((a.unwrap_or(ground), b.unwrap_or(ground), branch));
            }
        }
        branches.sort_by_key(|(_, _, branch)| match branch {
            Branch::Voltage(..) => 0,
            Branch::Output(_) => 1,
            Branch::Inductor(_) => 2,
        });
        let (forest, closing) = Forest::new(ground + 1, &branches);
        for (a, b, branch) in closing.into_iter().map(|k| branches[k]) {
            let Branch::Inductor(k) = branch else {
                continue;
            };
            let mut coils = vec![(k, list[k].henries)];
            let mut sources = Vec::new();
            let mut outputs = Vec::new();
            let (mut volts, mut size) = (0.0, 0.0);
            for (branch, sign) in forest.way(b, a) {
                match branch {
                    Branch::Inductor(j) => coils.push((j, sign * list[j].henries)),
                    Branch::Voltage(element, v) => {
                        sources.push(element);
                        volts += sign * v;
                        size += v.abs();
                    }
                    Branch::Output(element) => outputs.push(element),
                }
            }
            // Sources that cancel may leave the rounding of their values and
            // of the sum.
            let cancel = 2.0 * sources.len() as f64 * f64::EPSILON * size;
            if outputs.is_empty() && volts.abs() > cancel {
                let name = |element: usize| sim.elements[element].name().to_string();
                let coils: Vec<String> =
                    coils.iter().map(|&(j, _)| name(list[j].element)).collect();
                let sources: Vec<String> = sources.into_iter().map(name).collect();
                return Err(SimError::DcOperatingPoint {
                    unknown: None,
                    detail: format!(
                        "{} and {} form a loop without resistance and with a dc voltage of {:e} \
                         V, in which the current grows without end",
                        coils.join(", "),
                        sources.join(", "),
                        volts.abs()
                    ),
                    components: coils.into_iter().chain(sources).collect(),
                });
            }
            let largest = coils.iter().fold(0.0_f64, |m, c| m.max(c.1.abs()));
            list[k].flux = Some(coils.iter().map(|&(j, l)| (j, l / largest)).collect());
            list[k].outputs = outputs;
        }
        Ok(Inductors {
            list,
            first: ground,
        })
    }

    /// The closing inductors of the loops with the output of a dependent
    /// source whose voltage is not 0, the equation of the inductor being the
    /// flux linkage of the loop.
    fn held_outputs(&self, x: &[f64], largest: &[f64], set: &[usize]) -> Vec<usize> {
        let held = |l: &Inductor| {
            let v = volt(x, l.a) - volt(x, l.b);
            let scale = [l.a, l.b]
                .into_iter()
                .flatten()
                .fold(0.0_f64, |m, u| m.max(largest[2 * set[u] + 1]));
            v.abs() > REFINED * scale
        };
        (self.list.iter().enumerate())
            .filter(|(_, l)| !l.outputs.is_empty() && held(l))
            .map(|(k, _)| k)
            .collect()
    }

    /// The error of a loop whose output holds it at a voltage, where the
    /// equations of the inductors without the flux linkage fail too.
    fn held(&self, sim: &Simulator, k: usize, x: &[f64]) -> SimError {
        let l = &self.list[k];
        let v = volt(x, l.a) - volt(x, l.b);
        let name = |element: usize| sim.elements[element].name().to_string();
        let coils: Vec<String> = (l.flux.iter().flatten())
            .map(|&(j, _)| name(self.list[j].element))
            .collect();
        let outputs: Vec<String> = l.outputs.iter().map(|&e| name(e)).collect();
        SimError::DcOperatingPoint {
            unknown: None,
            detail: format!(
                "{} and the output of {} form a loop without resistance, which the output \
                 holds at {:e} V dc: the current grows without end",
                coils.join(", "),
                outputs.join(", "),
                v.abs()
            ),
            components: coils.into_iter().chain(outputs).collect(),
        }
    }

    fn stamp(&self, m: &mut dyn Stamp) {
        for (k, l) in self.list.iter().enumerate() {
            let k = self.first + k;
            crate::element::stamp_branch_current(m, l.a, l.b, k, l.flux.is_none());
            for &(j, share) in l.flux.iter().flatten() {
                m.add(k, self.first + j, share);
            }
        }
    }
}

impl Simulator {
    /// The entries of the dc solution; the unknowns that nothing of the dc
    /// part touches are 0, and the islands (`Island`) take the equation of
    /// their charge.
    fn dc_entries(
        &self,
        inductors: &Inductors,
        at_rest: &[bool],
        touched: &mut [bool],
    ) -> (Triplets<f64>, Vec<Island>) {
        let mut t = Triplets {
            entries: Vec::with_capacity(8 * touched.len()),
        };
        self.layout
            .assemble_indexed(&self.elements, &mut t, |idx, e, m| {
                if self.dc_part[idx] {
                    e.stamp_dc(m);
                }
            });
        inductors.stamp(&mut t);
        t.entries
            .retain(|&(row, col, _)| !at_rest[row] && !at_rest[col]);
        for &(row, col, _) in &t.entries {
            touched[row] = true;
            touched[col] = true;
        }
        for (u, &seen) in touched.iter().enumerate() {
            if !seen {
                t.entries.push((u, u, 1.0));
            }
        }
        let islands = self.islands(&t.entries, touched);
        for island in &islands {
            t.entries.retain(|&(row, ..)| row != island.row);
            let mut charge = Vec::new();
            for (idx, e) in self.elements.iter().enumerate() {
                let Some((a, b, c)) = e.dc_open().filter(|_| self.dc_part[idx]) else {
                    continue;
                };
                let [a, b] = [a, b].map(|n| n.map(|k| self.layout.unknown(idx, k)));
                let inside = |n: Node| n.is_some_and(|u| island.nodes.contains(&u));
                let (inner, outer) = match (inside(a), inside(b)) {
                    (true, false) => (a, b),
                    (false, true) => (b, a),
                    _ => continue,
                };
                charge.extend(inner.map(|u| (island.row, u, c)));
                charge.extend(outer.map(|u| (island.row, u, -c)));
            }
            if charge.is_empty() {
                charge.push((island.row, island.row, 1.0));
            }
            t.entries.extend(charge);
        }
        (t, islands)
    }

    /// The sets of node voltages whose node equations add up to 0 in every
    /// column (`CANCEL`): no conductance, source or inductor joins them to
    /// gnd or to the rest. The sets are those of the node equations and the
    /// unknowns in them: the equation of a voltage (that of a source, or the
    /// output of a `vcvs`) does not join the nodes it reads. A current that
    /// its own equation alone fixes (that of an open switch) joins nothing,
    /// and its column does not count.
    fn islands(&self, entries: &[(usize, usize, f64)], touched: &[bool]) -> Vec<Island> {
        let size = touched.len();
        let mut is_voltage = vec![false; size];
        for &u in &self.voltage_unknowns {
            is_voltage[u] = touched[u];
        }
        let mut coupled = vec![false; size];
        for &(row, col, value) in entries {
            if row != col && value != 0.0 {
                coupled[row] = true;
            }
        }
        let fixed = |u: usize| !coupled[u] && !is_voltage[u];
        let mut sets = Sets::new(size);
        for &(row, col, value) in entries {
            if value != 0.0 && is_voltage[row] && !fixed(col) {
                sets.join(row, col);
            }
        }
        let set: Vec<usize> = (0..size).map(|u| sets.find(u)).collect();
        // The sum and the largest entry of every column over the node
        // equations of a set.
        let mut sums: std::collections::HashMap<(usize, usize), (f64, f64)> =
            std::collections::HashMap::new();
        for &(row, col, value) in entries {
            if is_voltage[row] && !fixed(col) {
                let s = sums.entry((set[row], col)).or_default();
                s.0 += value;
                s.1 = s.1.max(value.abs());
            }
        }
        let mut grounded = vec![false; size];
        for (&(s, _), &(sum, largest)) in &sums {
            if sum.abs() > CANCEL * largest {
                grounded[s] = true;
            }
        }
        let mut islands: Vec<Island> = Vec::new();
        let mut index: Vec<Option<usize>> = vec![None; size];
        for u in (0..size).filter(|&u| is_voltage[u] && !grounded[set[u]]) {
            match index[set[u]] {
                Some(k) => islands[k].nodes.push(u),
                None => {
                    index[set[u]] = Some(islands.len());
                    islands.push(Island {
                        row: u,
                        nodes: vec![u],
                    });
                }
            }
        }
        islands
    }

    /// True for the unknowns that are 0 in the dc solution because no dc source
    /// reaches them: the nodes that a dependent source reads there, and the
    /// current of a sense port between them.
    fn dc_unknowns_at_rest(&self, size: usize) -> Vec<bool> {
        let mut at_rest = vec![false; size];
        for &u in &self.dc_at_rest {
            at_rest[u] = true;
        }
        for (idx, e) in self.elements.iter().enumerate() {
            for (a, b, current) in e.separate_ports().into_iter().flatten() {
                let global = |k: usize| self.layout.unknown(idx, k);
                let resting = |n: Node| n.is_some_and(|k| at_rest[global(k)]);
                if let Some(k) = current.filter(|_| resting(a) || resting(b)) {
                    at_rest[global(k)] = true;
                }
            }
        }
        at_rest
    }

    /// The connected set of every unknown of the dc solution: the nodes that
    /// the conducting paths of its elements join (gnd joins nothing, and a
    /// dependent source does not join its two ports), with the currents of
    /// the branches between them. Second, an unknown of every element (of its
    /// first port), which tells its set. Third, the set of every unknown when
    /// capacitors join their nodes too.
    fn dc_sets(
        &self,
        inductors: &Inductors,
        size: usize,
    ) -> (Vec<usize>, Vec<Option<usize>>, Vec<usize>) {
        let mut sets = Sets::new(size);
        let mut unknown_of = vec![None; self.elements.len()];
        let mut join = |idx: usize, a: Node, b: Node, current: Option<usize>| {
            let mut known = [a, b, current].into_iter().flatten();
            if let Some(first) = known.next() {
                unknown_of[idx].get_or_insert(first);
                for other in known {
                    sets.join(first, other);
                }
            }
        };
        for (idx, e) in self.elements.iter().enumerate() {
            if !self.dc_part[idx] {
                continue;
            }
            let global = |k: usize| self.layout.unknown(idx, k);
            if let Some(ports) = e.separate_ports() {
                for (a, b, current) in ports {
                    join(idx, a.map(global), b.map(global), current.map(global));
                }
            } else {
                let mut t = Triplets {
                    entries: Vec::new(),
                };
                e.stamp_dc(&mut t);
                for (row, col, _) in t.entries {
                    join(idx, Some(global(row)), Some(global(col)), None);
                }
            }
        }
        for (k, l) in inductors.list.iter().enumerate() {
            join(l.element, l.a, l.b, Some(inductors.first + k));
        }
        let set = (0..size).map(|u| sets.find(u)).collect();
        for (idx, e) in self.elements.iter().enumerate() {
            if let Some((Some(a), Some(b), _)) = e.dc_open().filter(|_| self.dc_part[idx]) {
                sets.join(self.layout.unknown(idx, a), self.layout.unknown(idx, b));
            }
        }
        let group = (0..size).map(|u| sets.find(u)).collect();
        (set, unknown_of, group)
    }

    /// E208 for the dc solution: `e.unknown` is named `unknown`, and the
    /// elements that write the entries of `e` (the inductors `coils` for the
    /// rows of their currents) are named in it.
    fn dc_not_unique(
        &self,
        e: crate::unique::NotUnique,
        unknown: String,
        coils: &[usize],
    ) -> SimError {
        let n = self.labels.len();
        let element = std::cell::Cell::new(0);
        let mut writers = crate::unique::Writers::new(&e.positions, &element);
        self.layout
            .assemble_indexed(&self.elements, &mut writers, |idx, el, m| {
                if self.dc_part[idx] {
                    element.set(idx);
                    el.stamp_dc(m);
                }
            });
        let mut found = writers.elements();
        for &(row, col) in &e.positions {
            for u in [row, col] {
                if let Some(&k) = u.checked_sub(n).and_then(|l| coils.get(l)) {
                    if !found.contains(&k) {
                        found.push(k);
                    }
                }
            }
        }
        SimError::NotUnique {
            equations: Equations::Dc,
            unknown,
            condition: e.condition,
            components: found
                .into_iter()
                .map(|k| self.elements[k].name().to_string())
                .collect(),
            cancelled: e.cancelled,
        }
    }

    /// The dc solution of the dc part, from the phasor solution `x_ac` (the
    /// power the converters deliver): every element of the dc part adds it
    /// to its state at t = 0.
    pub(super) fn dc_solution(
        &mut self,
        x_ac: &[Complex64],
        stats: &mut RunStats,
    ) -> Result<DcSolution, SimError> {
        let n = self.labels.len();
        for i in 0..self.elements.len() {
            if self.dc_part[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, x_ac, |x| e.take_dc_power(x));
            }
        }
        // The outputs left out of the forest of the inductors.
        let mut without: Vec<usize> = Vec::new();
        let mut inductors = Inductors::new(self, &without)?;
        let size = n + inductors.list.len();
        // Without an inductor the matrix is that of the resistances alone,
        // which the run solves in the same way: it needs no refinement.
        let refined = !inductors.list.is_empty();
        let coils: Vec<usize> = inductors.list.iter().map(|l| l.element).collect();
        let label = |sim: &Simulator, k: usize| match k.checked_sub(n) {
            None => sim.labels[k].clone(),
            Some(l) => format!("I({})", sim.elements[coils[l]].name()),
        };
        let mut touched = vec![false; size];
        let at_rest = self.dc_unknowns_at_rest(size);
        let (pattern, _) = self.dc_entries(&inductors, &at_rest, &mut touched);
        let new_solver = |pattern: &Triplets<f64>| {
            Solver::new(self.linear_solver.is_sparse(size), size, |s| {
                for &(row, col, value) in &pattern.entries {
                    s.add(row, col, value);
                }
            })
        };
        let mut solver = new_solver(&pattern);
        // The error of the loops released, where their release fails too.
        let mut released: Option<SimError> = None;
        let (set, unknown_of, group) = self.dc_sets(&inductors, size);
        let mut is_voltage = vec![false; size];
        for &i in &self.voltage_unknowns {
            is_voltage[i] = true;
        }
        let scales = Scales { set, is_voltage };
        // A sine below this is the rounding of the phasor solution.
        let no_sine =
            ZERO_SINE * (self.voltage_unknowns.iter()).fold(0.0_f64, |a, &i| a.max(x_ac[i].norm()));
        let mut x = vec![0.0; size];
        let mut moved: Vec<usize> = Vec::new();
        // The iteration starts from blocking diodes. A converter behind one
        // then sees the resistance of the blocking diode, from which it cannot
        // draw its power: where the iteration does not settle, it starts once
        // more from conducting diodes.
        let mut solutions = MAX_OPERATING_POINT_ITERATIONS;
        let mut solution = 0;
        while solution < solutions {
            if solution == MAX_OPERATING_POINT_ITERATIONS {
                for (e, _) in self.elements.iter_mut().zip(&self.dc_part).filter(|e| *e.1) {
                    e.restart_dc();
                }
            }
            solution += 1;
            let (matrix, islands) = self.dc_entries(&inductors, &at_rest, &mut touched);
            let singular = |sim: &Simulator, k: usize| SimError::DcOperatingPoint {
                unknown: Some(label(sim, k)),
                components: Vec::new(),
                detail: format!(
                    "its equations are singular: {} cannot be determined",
                    label(sim, k)
                ),
            };
            let mut doubt = None;
            let lu = solver.factor_unique(
                |m| {
                    for &(row, col, value) in &matrix.entries {
                        m.add(row, col, value);
                    }
                },
                &mut doubt,
            );
            // Where the loops released fail too, their error stays (#144).
            let lu = match lu {
                Ok(lu) => lu,
                Err(FactorError::Singular(k)) => {
                    return Err(released.take().unwrap_or_else(|| singular(self, k)))
                }
                Err(FactorError::NotUnique(e)) => {
                    return Err(released.take().unwrap_or_else(|| {
                        let unknown = label(self, e.unknown);
                        self.dc_not_unique(e, unknown, &coils)
                    }))
                }
            };
            stats.factorizations += 1;
            // W224, once for the dc solution.
            if let Some(found) = doubt {
                let solution = "the dc solution of the steady state";
                if !stats
                    .warnings
                    .iter()
                    .any(|w| w.code == "W224" && w.message.starts_with(solution))
                {
                    let unknown = label(self, found.unknown);
                    stats.warnings.push(crate::unique::inconclusive_warning(
                        solution,
                        "simulation.initialization",
                        &unknown,
                        &found,
                    ));
                }
            }
            let mut b = vec![0.0; size];
            for part in &self.layout.parts {
                let b = &mut b[part.unknowns.clone()];
                for idx in part.elements.clone() {
                    if self.dc_part[idx] {
                        self.elements[idx].rhs_dc(b);
                    }
                }
            }
            // An island has a steady state only without a direct current into
            // it; the equation of its charge has no source.
            for island in &islands {
                let into: f64 = island.nodes.iter().map(|&u| b[u]).sum();
                let size: f64 = island.nodes.iter().map(|&u| b[u].abs()).sum();
                if into.abs() > CANCEL * size {
                    let names: Vec<&str> = island
                        .nodes
                        .iter()
                        .map(|&u| self.labels[u].as_str())
                        .collect();
                    return Err(SimError::DcOperatingPoint {
                        unknown: Some(self.labels[island.row].clone()),
                        components: Vec::new(),
                        detail: format!(
                            "a direct current of {:e} A flows into {}, which only capacitors \
                             join to the rest",
                            into.abs(),
                            names.join(", ")
                        ),
                    });
                }
                b[island.row] = 0.0;
            }
            // A node that only capacitors reach has no dc voltage; a direct
            // current into it has no steady state.
            if let Some(k) = (0..n).find(|&k| !touched[k] && b[k] != 0.0) {
                return Err(SimError::DcOperatingPoint {
                    unknown: Some(self.labels[k].clone()),
                    components: Vec::new(),
                    detail: format!(
                        "a direct current flows into {}, which only capacitors reach",
                        self.labels[k]
                    ),
                });
            }
            lu.solve(&b, &mut x);
            stats.solves += 1;
            if refined {
                let r = refine(&lu, &matrix.entries, &b, &mut x, &scales);
                stats.solves += r.solves;
                if let Some((k, correction)) = r.stopped {
                    if correction.is_nan() || correction > REFINED {
                        return Err(released.take().unwrap_or_else(|| singular(self, k)));
                    }
                }
            }
            if let Some(k) = x.iter().position(|v| !v.is_finite()) {
                return Err(SimError::DcOperatingPoint {
                    unknown: Some(label(self, k)),
                    components: Vec::new(),
                    detail: format!("{} is not a finite number", label(self, k)),
                });
            }
            let largest = scales.largest(&x);
            let zero = if refined { ZERO_REFINED } else { ZERO };
            moved.clear();
            let mut switching = None;
            for i in 0..self.elements.len() {
                if self.dc_part[i] {
                    let e = &mut self.elements[i];
                    let of = |voltage: bool| {
                        unknown_of[i]
                            .map_or(0.0, |u| largest[2 * scales.set[u] + usize::from(voltage)])
                    };
                    let tol = Tolerance {
                        voltage: zero * of(true).max(1e-6),
                        current: zero * of(false).max(1e-9),
                        rounding: 0.0,
                    };
                    let op = self.layout.with(i, &x[..n], |x| e.update_dc(x, &tol));
                    if op != OperatingPoint::Consistent {
                        moved.push(i);
                    }
                    let tol = Tolerance {
                        voltage: tol.voltage.max(no_sine),
                        ..tol
                    };
                    let (e, layout) = (&self.elements[i], &self.layout);
                    if layout.with(i, x_ac, |ac| {
                        layout.with(i, &x[..n], |x| e.sine_switches(ac, x, &tol))
                    }) {
                        switching.get_or_insert(i);
                    }
                }
            }
            if !moved.is_empty() {
                let diodes = (0..self.elements.len())
                    .any(|i| self.dc_part[i] && self.elements[i].conducting().is_some());
                if solution == MAX_OPERATING_POINT_ITERATIONS && diodes {
                    solutions = 2 * MAX_OPERATING_POINT_ITERATIONS;
                }
                continue;
            }
            let held = inductors.held_outputs(&x, &largest, &scales.set);
            if let Some(&k) = held.first() {
                // The error of the first loop held, should its solution
                // without those outputs fail too.
                let error = released
                    .take()
                    .unwrap_or_else(|| inductors.held(self, k, &x));
                for &k in &held {
                    without.extend(inductors.list[k].outputs.iter().copied());
                }
                match Inductors::new(self, &without) {
                    Ok(found) => inductors = found,
                    Err(_) => return Err(error),
                }
                released = Some(error);
                let (pattern, _) = self.dc_entries(&inductors, &at_rest, &mut touched);
                solver = new_solver(&pattern);
                continue;
            }
            if let Some(i) = switching {
                let name = self.elements[i].name().to_string();
                // The phasor solution has the diode blocking: a conducting
                // one cannot take the sine, whether or not it would switch
                // (#150).
                let detail = if self.elements[i].conducting() == Some(true) {
                    format!(
                        "the diode {name} conducts, and a dependent source brings a sine to it, \
                         which the phasor solution (with the diode blocking) cannot carry, \
                         also where the diode would conduct through the whole period"
                    )
                } else {
                    format!(
                        "the sine that a dependent source brings to the blocking diode {name} \
                         turns it on within the period"
                    )
                };
                return Err(SimError::DcOperatingPoint {
                    unknown: None,
                    detail,
                    components: vec![name],
                });
            }
            for i in 0..self.elements.len() {
                if self.dc_part[i] {
                    let e = &mut self.elements[i];
                    self.layout.with(i, &x[..n], |x| e.init_from_dc(x));
                    if let Some(w) = self.layout.with(i, &x[..n], |x| e.dc_warning(x)) {
                        stats.warnings.push(w);
                    }
                }
            }
            for (l, &i) in inductors.list.iter().zip(&x[n..]) {
                self.elements[l.element].add_dc_current(i);
            }
            let sets = self.dc_voltage_sets(
                &inductors,
                &matrix,
                &islands,
                &scales.set,
                &group,
                &x,
                &touched,
            );
            x.truncate(n);
            touched.truncate(n);
            return Ok(DcSolution { x, touched, sets });
        }
        let names: Vec<String> = moved
            .iter()
            .map(|&i| self.elements[i].name().to_string())
            .collect();
        Err(SimError::DcOperatingPoint {
            unknown: None,
            detail: format!(
                "the operating points of {} did not settle after {} solutions",
                names.join(", "),
                solutions
            ),
            components: names,
        })
    }

    /// The node voltages of the dc part by connected sets.
    #[allow(clippy::too_many_arguments)]
    fn dc_voltage_sets(
        &self,
        inductors: &Inductors,
        matrix: &Triplets<f64>,
        islands: &[Island],
        set_of: &[usize],
        group_of: &[usize],
        x: &[f64],
        touched: &[bool],
    ) -> Vec<DcSet> {
        let n = self.labels.len();
        let mut conductance = vec![0.0; n];
        // The equation of the charge of an island is no conductance.
        let charge = |row: usize| islands.iter().any(|i| i.row == row);
        for &(row, col, g) in &matrix.entries {
            if row == col && row < n && !charge(row) {
                conductance[row] += g;
            }
        }
        #[derive(Default)]
        struct Set {
            unknowns: Vec<usize>,
            /// The largest conductance of a node, current of an inductor and
            /// flux linkage of an inductor.
            conductance: f64,
            current: f64,
            flux: f64,
            /// The conductance of each node, in the order of `unknowns`.
            conductances: Vec<f64>,
        }
        let mut index: Vec<Option<usize>> = vec![None; set_of.len()];
        let mut sets: Vec<Set> = Vec::new();
        let mut largest = 0.0_f64;
        for &u in self.voltage_unknowns.iter().filter(|&&u| touched[u]) {
            let k = *index[set_of[u]].get_or_insert_with(|| {
                sets.push(Set::default());
                sets.len() - 1
            });
            sets[k].unknowns.push(u);
            sets[k].conductances.push(conductance[u].abs());
            sets[k].conductance = sets[k].conductance.max(conductance[u].abs());
            largest = largest.max(x[u].abs());
        }
        for (u, l) in (n..).zip(&inductors.list) {
            if let Some(set) = index[set_of[u]].map(|k| &mut sets[k]) {
                set.current = set.current.max(x[u].abs());
                set.flux = set.flux.max((l.henries * x[u]).abs());
            }
        }
        sets.into_iter()
            .map(|set| {
                let drop = if set.conductance > 0.0 {
                    set.current / set.conductance
                } else {
                    set.flux / self.h
                };
                DcSet {
                    group: group_of[set.unknowns[0]],
                    unknowns: set.unknowns,
                    least_amplitude: (LEAST_AMPLITUDE * drop).max(LEAST_OF_ALL * largest),
                    rounding: ROUNDING * drop.max(set.flux / self.h).max(largest),
                    current: set.current,
                    conductance: set.conductance,
                    conductances: set.conductances,
                }
            })
            .collect()
    }
}
