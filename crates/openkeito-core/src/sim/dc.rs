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

mod lasting;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::operating_point::Rounds;
use super::{Equations, RunStats, SimError, Simulator, MAX_OPERATING_POINT_ITERATIONS};
use crate::element::nonlinear::ROUNDING as SEGMENT_ROUNDING;
use crate::element::{volt, DcBranch, DcState, Node, OperatingPoint, Segmented, Tolerance};
use crate::linalg::{
    beyond, refine, residual_and_terms, AddTo, Compensated, Complex64, FactorError, Factors,
    Scales, Solver, Stamp,
};
use crate::sparse::Triplets;
use crate::sums::{self, Term, WeakSet};
use openkeito_model::Diagnostic;

/// The refinement of the linear solution must end with a correction below
/// this, relative to the largest voltage or current of the connected set;
/// otherwise the equations are singular to working precision.
const REFINED: f64 = 1e-9;

/// Voltages on the way of a dc solution (`Path`) are the same point where they are no
/// farther apart than `REFINED` of the largest of their connected set. Where that finds
/// no solution, and the run would stop, they are taken as the same within this part of
/// it (`Simulator::dc_again`): an element at its breakpoint can go back and forth over it
/// by a little more than `REFINED`.
const SAME_POINT: f64 = 10.0 * REFINED;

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

/// Solutions along the path from the last solution of an iteration that did
/// not settle (`Path`), for every segment of the characteristics. Each of them
/// crosses one breakpoint; circuits made to need the path took up to 1.42 for a
/// segment. No bound is proven, and this number ends a search that goes on.
const PATH_SOLUTIONS_PER_SEGMENT: u64 = 3;

/// The column sums of what leaves a set of nodes below this fraction of their
/// largest entry count as 0: a dependent source whose gain cancels a
/// conductance, up to the rounding of the sum. What joins the nodes of the set
/// to each other is not in it.
const CANCEL: f64 = 64.0 * f64::EPSILON;

/// A set of node voltages that only capacitors join to the rest (#145): the
/// equation of `row` is that of its charge, sum C (v - v_other) = 0 over the
/// capacitors to the rest. Without one, `row` is at 0 V.
struct Island {
    row: usize,
    nodes: Vec<usize>,
}

/// How an attempt at the dc solution (`Simulator::dc_attempt`) starts again
/// where its first solutions, from blocking diodes, do not settle.
#[derive(Clone, Copy, PartialEq)]
enum DcStart {
    /// With conducting diodes, the converters at their rated voltage and the
    /// nonlinear resistors in the segment of the origin, then in those in which
    /// the first solutions left them. After that comes the path.
    Origin,
    /// The nonlinear resistors go on with their searches as they are, and the
    /// range that each has found stays. After that comes the path.
    Kept,
    /// At once along the path, from the first solution with conducting diodes
    /// and the converters at their rated voltage. They keep these states until
    /// the path arrives. With a diode that blocks, a converter alone can hold
    /// its node, as a negative conductance, and then the two sides of a
    /// breakpoint can point at each other for ever.
    Path,
    /// From the states as they are, which are those of a solution nearby
    /// (`Simulator::dc_search`): every solution is refined, and the iteration
    /// does not start again from others.
    Near,
}

/// Times ε² of the terms of an equation by which the residual of a solution of twice
/// the precision may be off: a product and a sum in it are each rounded by ε² of
/// their size, with a margin.
const PRECISE_ROUNDING: f64 = 16.0;

/// How often `Simulator::leave_steeper` puts an element into a flatter segment.
/// Those left over keep the segments they have, and W227 says so.
const MAX_FLATTER: usize = MAX_OPERATING_POINT_ITERATIONS as usize;

/// W227: no try was left for the element `name` and `more` others.
fn untried_warning(name: &str, more: usize) -> Diagnostic {
    let others = match more {
        0 => String::new(),
        _ => format!(" and up to {more} more nonlinear resistors"),
    };
    Diagnostic::warning(
        "W227",
        "simulation.initialization",
        format!(
            "the dc solution ended its search after {MAX_FLATTER} tries of a flatter segment: it holds \
             {name}{others} at a breakpoint by the steeper segment, although the steady state can \
             lie elsewhere"
        ),
        "Compare the voltages of these components at t = 0 with those expected. Where a source \
         fixes the voltage at the breakpoint (a load at its rated voltage), or the charge of the \
         capacitors does in a part without a resistance to gnd, the start is right. Otherwise make \
         the resistances to gnd smaller until this warning is gone, and add one to a part that has \
         none: the steeper the segment, the smaller they must be, in inverse proportion to its \
         slope. Or run parts of the circuit that do not touch as models of their own.",
    )
}

/// W229: the solution of twice the precision puts the element `name` and `more` others
/// into another segment than the one that the start keeps.
fn wrong_side_warning(name: &str, more: usize) -> Diagnostic {
    let others = match more {
        0 => String::new(),
        _ => format!(" and {more} more nonlinear resistors"),
    };
    Diagnostic::warning(
        "W229",
        "simulation.initialization",
        format!(
            "the dc solution holds {name}{others} at a breakpoint by the steeper segment, although \
             the equations put it on the other side: no segments were found that agree with \
             them, and voltages at t = 0 can be wrong"
        ),
        "Compare the voltages of these components at t = 0 with those expected. Make the resistances \
         to gnd smaller until this warning is gone: the steeper the segment, the smaller they \
         must be, in inverse proportion to its slope.",
    )
}

/// What an attempt at the dc solution found, with every element in agreement.
struct Settled {
    solution: DcSolution,
    /// The current of each inductor, with its element.
    currents: Vec<(usize, f64)>,
    /// The elements whose solution lies beyond the end of their segment, on the side of
    /// a flatter one, each with that one: the solution of twice the precision tells it,
    /// also where the voltage rounds to the breakpoint.
    beyond: Vec<(usize, usize)>,
    /// How many of them, from the first, that solution tells. The others are at the
    /// breakpoint within the rounding of the voltage.
    sure: usize,
}

/// A solution of twice the precision, x + lo.
struct Precise<'a> {
    lu: &'a Factors<f64>,
    x: &'a [f64],
    lo: Vec<f64>,
    /// The largest correction of the last step to `lo`.
    last: f64,
    /// The sum of the magnitudes of the terms of every equation.
    terms: Vec<f64>,
}

/// The equations of the dc solution.
struct Equation {
    matrix: Triplets<f64>,
    islands: Vec<Island>,
    /// The sets of nodes that little joins to the rest (`sums::weak_sets`):
    /// the equation of `row` is the sum of theirs, in which the conductances
    /// within the set cancel before they are rounded (#433).
    sums: Vec<WeakSet>,
    /// The node equations as the elements wrote them, where `sums` replace
    /// some.
    written: Option<Triplets<f64>>,
}

/// The phasor solution, and what one attempt at the dc solution leaves for the
/// next: the states of the elements change between them, the circuit does not.
struct Phasors<'a> {
    x: &'a [Complex64],
    shape: RefCell<Option<Rc<Shape>>>,
    /// The positions of the entries that the last sparse solver was made for:
    /// they alone decide the order of its columns.
    order: RefCell<Option<Order>>,
    /// How far apart the voltages of one point of a path are, relative to the largest one
    /// of their connected set.
    same_point: Cell<f64>,
    /// A path has ended without a solution.
    path_ended: Cell<bool>,
}

impl Phasors<'_> {
    fn new(x: &[Complex64]) -> Phasors<'_> {
        Phasors {
            x,
            shape: RefCell::new(None),
            order: RefCell::new(None),
            same_point: Cell::new(REFINED),
            path_ended: Cell::new(false),
        }
    }
}

type Order = (Vec<(usize, usize)>, Rc<Solver>);

/// What the states of the elements do not change.
struct Shape {
    inductors: Rc<Inductors>,
    at_rest: Vec<bool>,
    scales: Scales,
    /// `Simulator::dc_sets`.
    unknown_of: Vec<Option<usize>>,
    group: Vec<usize>,
}

impl Shape {
    /// The connected set of the element `i`.
    fn set_of(&self, i: usize) -> Option<usize> {
        self.unknown_of[i].map(|u| self.scales.set[u])
    }
}

/// Collects the entries of every element on its own.
struct Each<'a> {
    entries: Vec<(usize, usize, f64)>,
    /// The first entry of every element that wrote one.
    starts: Vec<usize>,
    /// The element that writes, set by the caller.
    element: &'a std::cell::Cell<usize>,
    last: usize,
}

impl Stamp for Each<'_> {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        if self.last != self.element.get() {
            self.last = self.element.get();
            self.starts.push(self.entries.len());
        }
        self.entries.push((row, col, value));
    }
}

/// The way from the last solution of an iteration that did not settle to an
/// operating point, one breakpoint after the other (Katzenelson 1965).
struct Path {
    /// The solution reached.
    point: Vec<f64>,
    /// The breakpoints crossed at this point: the element and the place of the
    /// breakpoint among those of its characteristic. Several elements can be at
    /// a breakpoint at the same point, and the rounding of the solutions could
    /// send them back and forth in turn for ever.
    crossed: Vec<(usize, usize)>,
}

impl Path {
    /// The voltages of the point have moved, each unknown of `by` by so much. It is another
    /// point where one has moved farther than the width of its connected set
    /// (`Simulator::path_widths`).
    fn moved(&mut self, mut by: impl Iterator<Item = (usize, f64)>, widths: &[f64], set: &[usize]) {
        if by.any(|(u, by)| by.abs() > widths[set[u]]) {
            self.crossed.clear();
        }
    }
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

    fn stamp(&self, m: &mut dyn Stamp, element: &std::cell::Cell<usize>, elements: usize) {
        for (k, l) in self.list.iter().enumerate() {
            element.set(elements + k);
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
    ) -> Equation {
        let element = std::cell::Cell::new(0);
        let mut each = Each {
            entries: Vec::with_capacity(8 * touched.len()),
            starts: Vec::new(),
            element: &element,
            last: usize::MAX,
        };
        self.layout
            .assemble_indexed(&self.elements, &mut each, |idx, e, m| {
                if self.dc_part[idx] {
                    element.set(idx);
                    e.stamp_dc(m);
                }
            });
        inductors.stamp(&mut each, &element, self.elements.len());
        let Each {
            entries, starts, ..
        } = each;
        let mut is_node = vec![false; touched.len()];
        for &u in &self.voltage_unknowns {
            is_node[u] = true;
        }
        let mut terms = Vec::with_capacity(starts.len() + touched.len());
        let mut t = Triplets {
            entries: Vec::with_capacity(entries.len() + touched.len()),
        };
        for (k, &from) in starts.iter().enumerate() {
            let to = starts.get(k + 1).copied().unwrap_or(entries.len());
            let first = t.entries.len();
            t.entries.extend(
                (entries[from..to].iter()).filter(|&&(r, c, _)| !at_rest[r] && !at_rest[c]),
            );
            // The node equations and the others apart: a value that one of
            // each holds with opposite signs does not cancel in a sum of nodes.
            let own = &mut t.entries[first..];
            own.sort_by_key(|&(row, ..)| !is_node[row]);
            let nodes = own.partition_point(|&(row, ..)| is_node[row]);
            sums::terms(&own[..nodes], &mut terms);
            sums::terms(&own[nodes..], &mut terms);
        }
        for &(row, col, _) in &t.entries {
            touched[row] = true;
            touched[col] = true;
        }
        for (u, &seen) in touched.iter().enumerate() {
            if !seen {
                t.entries.push((u, u, 1.0));
                terms.push(Term::to_gnd(u, 1.0));
            }
        }
        let mut islands = self.islands(&t.entries, touched, &terms);
        let mut sums = sums::weak_sets(&terms, &is_node);
        if !sums.is_empty() && !islands.is_empty() {
            // An island is a set that nothing joins to gnd. Taken as one that
            // something does join, its sum gets the row that the sums within
            // leave to it.
            let written = terms.len();
            terms.extend((islands.iter()).map(|i| Term::to_gnd(i.row, f64::MIN_POSITIVE)));
            sums = sums::weak_sets(&terms, &is_node);
            terms.truncate(written);
            for island in &mut islands {
                let widest = (0..sums.len())
                    .filter(|&k| sums[k].nodes.contains(&island.row))
                    .max_by_key(|&k| sums[k].nodes.len());
                if let Some(k) = widest {
                    island.row = sums.remove(k).row;
                }
            }
        }
        let written = (!sums.is_empty()).then(|| {
            let (entries, _) = sums::system(&terms, &[], &sums, touched.len());
            std::mem::replace(&mut t, Triplets { entries })
        });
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
        Equation {
            matrix: t,
            islands,
            sums,
            written,
        }
    }

    /// The sets of node voltages whose node equations add up to 0 in every
    /// column (`CANCEL`): no conductance, source or inductor joins them to
    /// gnd or to the rest. The sets are those of the node equations and the
    /// unknowns in them: the equation of a voltage (that of a source, or the
    /// output of a `vcvs`) does not join the nodes it reads. A current that
    /// its own equation alone fixes (that of an open switch) joins nothing,
    /// and its column does not count.
    fn islands(
        &self,
        entries: &[(usize, usize, f64)],
        touched: &[bool],
        terms: &[Term],
    ) -> Vec<Island> {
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
        // What a current from one node to another depends on does not join
        // them: a dependent source in an island reads another system.
        for t in terms {
            match t.both_rows() {
                Some((p, q)) => {
                    if is_voltage[p] && is_voltage[q] && t.columns().any(|c| !fixed(c)) {
                        sets.join(p, q);
                    }
                }
                None => {
                    for (row, col, _) in t.leaving(&[]) {
                        if is_voltage[row] && !fixed(col) {
                            sets.join(row, col);
                        }
                    }
                }
            }
        }
        let set: Vec<usize> = (0..size).map(|u| sets.find(u)).collect();
        // The sum and the largest entry of every column over the node
        // equations of a set, of what leaves the set: a value that an element
        // wrote with both signs within the set is none, however small what is
        // left beside it (#433).
        let mut sums: std::collections::HashMap<(usize, usize), (f64, f64)> =
            std::collections::HashMap::new();
        for (row, col, value) in terms.iter().flat_map(|t| t.leaving(&set)) {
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
        for i in 0..self.elements.len() {
            if self.dc_part[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, x_ac, |x| e.take_dc_power(x));
            }
        }
        let ac = &Phasors::new(x_ac);
        let states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
        let warnings = stats.warnings.len();
        let Settled {
            solution, currents, ..
        } = match self.dc_settled(ac, stats) {
            Ok(found) => {
                let found = self.leave_steeper(found, ac, stats);
                self.dc_start_warnings(&found.solution.x, ac, stats);
                found
            }
            Err(error @ SimError::DcOperatingPoint { .. }) => {
                // The run would stop here (E206).
                let reported = stats.warnings.split_off(warnings);
                if let Some(found) = self.dc_search(ac, stats) {
                    let searched = self.dc_search_warning(&found.solution.x);
                    stats.warnings.extend(searched);
                    found
                } else if let Some(found) = self.dc_again(&states, ac, stats) {
                    self.dc_start_warnings(&found.solution.x, ac, stats);
                    found
                } else {
                    stats.warnings.extend(reported);
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        };
        for i in 0..self.elements.len() {
            if self.dc_part[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, &solution.x, |x| e.init_from_dc(x));
                if let Some(w) = self.layout.with(i, &solution.x, |x| e.dc_warning(x)) {
                    stats.warnings.push(w);
                }
            }
        }
        for (element, current) in currents {
            self.elements[element].add_dc_current(current);
        }
        Ok(solution)
    }

    /// The first of the attempts at `dc_solution` that settles.
    fn dc_settled(&mut self, ac: &Phasors, stats: &mut RunStats) -> Result<Settled, SimError> {
        let states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
        let warnings = stats.warnings.len();
        let error = match self.dc_attempt(DcStart::Origin, None, ac, stats) {
            Err(e @ SimError::DcOperatingPoint { .. }) => e,
            result => return result,
        };
        // The run would stop here (E206).
        let reported = stats.warnings.split_off(warnings);
        for &start in self.other_dc_starts() {
            for (e, state) in self.elements.iter_mut().zip(&states) {
                e.set_dc_state(state);
            }
            if let Ok(solution) = self.dc_attempt(start, None, ac, stats) {
                return Ok(solution);
            }
            stats.warnings.truncate(warnings);
        }
        stats.warnings.extend(reported);
        Err(error)
    }

    /// The starts that can lead elsewhere than `DcStart::Origin`. They differ in
    /// the segments of the nonlinear resistors, and in the diodes and the
    /// converters that decide where these go; `DcStart::Kept` differs only
    /// where a diode makes the iteration start again.
    fn other_dc_starts(&self) -> &'static [DcStart] {
        let any = |of: fn(&DcState) -> bool| {
            (self.elements.iter().zip(&self.dc_part)).any(|(e, &on)| on && of(&e.dc_state()))
        };
        if !any(|s| matches!(s, DcState::Search(_))) {
            &[]
        } else if any(|s| matches!(s, DcState::Diode(_))) {
            &[DcStart::Kept, DcStart::Path]
        } else if any(|s| matches!(s, DcState::Converter(_))) {
            &[DcStart::Path]
        } else {
            &[]
        }
    }

    fn dc_shape(&self, ac: &Phasors) -> Result<Rc<Shape>, SimError> {
        if let Some(shape) = &*ac.shape.borrow() {
            return Ok(shape.clone());
        }
        let inductors = Inductors::new(self, &[])?;
        let size = self.labels.len() + inductors.list.len();
        let (set, unknown_of, group) = self.dc_sets(&inductors, size);
        let mut is_voltage = vec![false; size];
        for &i in &self.voltage_unknowns {
            is_voltage[i] = true;
        }
        let shape = Rc::new(Shape {
            inductors: Rc::new(inductors),
            at_rest: self.dc_unknowns_at_rest(size),
            scales: Scales { set, is_voltage },
            unknown_of,
            group,
        });
        *ac.shape.borrow_mut() = Some(shape.clone());
        Ok(shape)
    }

    /// The solver for `matrix`: the last one where the entries have the same places.
    fn dc_solver(&self, matrix: &Triplets<f64>, size: usize, ac: &Phasors) -> Rc<Solver> {
        let places = || matrix.entries.iter().map(|&(row, col, _)| (row, col));
        let sparse = self.linear_solver.is_sparse(size);
        if let Some((of, solver)) = &*ac.order.borrow() {
            if of.len() == matrix.entries.len() && places().eq(of.iter().copied()) {
                return solver.clone();
            }
        }
        let solver = Rc::new(Solver::new(sparse, size, |s| {
            for &(row, col, value) in &matrix.entries {
                s.add(row, col, value);
            }
        }));
        if sparse {
            *ac.order.borrow_mut() = Some((places().collect(), solver.clone()));
        }
        solver
    }

    /// One attempt at `dc_solution`, from the states of the elements. It changes
    /// nothing that outlives it but what `Element::dc_state` holds and the counts
    /// and warnings of `stats`. `tried`: the element that `leave_steeper` has put
    /// into the flatter segment, and whether it was above.
    fn dc_attempt(
        &mut self,
        start: DcStart,
        mut tried: Option<(usize, bool)>,
        ac: &Phasors,
        stats: &mut RunStats,
    ) -> Result<Settled, SimError> {
        let n = self.labels.len();
        // The outputs left out of the forest of the inductors.
        let mut without: Vec<usize> = Vec::new();
        let shape = self.dc_shape(ac)?;
        let (at_rest, scales) = (&shape.at_rest, &shape.scales);
        let mut inductors = shape.inductors.clone();
        let size = n + inductors.list.len();
        // Without an inductor the matrix is that of the resistances alone,
        // which the run solves in the same way: it needs no refinement, unless
        // an element is in doubt about its segment. Where only large
        // resistances hold a node, the error of the solution can exceed the
        // rounding that a segment in doubt may miss its voltage by, and the
        // iteration would not end.
        let refined = !inductors.list.is_empty();
        let trying = tried.is_some();
        let mut doubted = false;
        let coils: Vec<usize> = inductors.list.iter().map(|l| l.element).collect();
        let label = |sim: &Simulator, k: usize| match k.checked_sub(n) {
            None => sim.labels[k].clone(),
            Some(l) => format!("I({})", sim.elements[coils[l]].name()),
        };
        let mut touched = vec![false; size];
        // The first solution takes these equations, unless the elements start
        // from other states.
        let equation = self.dc_entries(&inductors, at_rest, &mut touched);
        let mut solver = self.dc_solver(&equation.matrix, size, ac);
        let mut ready = (start != DcStart::Path).then_some(equation);
        // The error of the loops released, where their release fails too.
        let mut released: Option<SimError> = None;
        // A sine below this is the rounding of the phasor solution.
        let no_sine =
            ZERO_SINE * (self.voltage_unknowns.iter()).fold(0.0_f64, |a, &i| a.max(ac.x[i].norm()));
        let mut x = vec![0.0; size];
        let mut moved: Vec<usize> = Vec::new();
        // The iteration starts from blocking diodes. A converter behind one
        // then sees the resistance of the blocking diode, from which it cannot
        // draw its power: where the iteration does not settle, it starts once
        // more from conducting diodes.
        //
        // The nonlinear resistors then start from the segment of the origin,
        // and, where that does not settle either, from the segments in which the
        // first start left them. An arrester left far up its characteristic
        // feeds a current back at a lower voltage; a limiter at the origin draws
        // far too much at a higher one.
        let mut solutions = MAX_OPERATING_POINT_ITERATIONS;
        if start == DcStart::Path {
            solutions = 1;
            for (e, _) in self.elements.iter_mut().zip(&self.dc_part).filter(|e| *e.1) {
                e.restart_dc();
            }
        }
        let mut solution = 0;
        // Once the iteration has not settled. From then on every solution is
        // refined: the rounding of the others can send a diode without a
        // current, or an element at a breakpoint, back and forth for ever
        // (#387).
        let mut unsettled = start == DcStart::Near;
        let mut path: Option<Path> = None;
        let mut left: Vec<(usize, usize)> = Vec::new();
        let mut rounds = Rounds::new();
        while solution < solutions {
            let first = solution == MAX_OPERATING_POINT_ITERATIONS && path.is_none();
            let second = solution == 2 * MAX_OPERATING_POINT_ITERATIONS && !left.is_empty();
            if first || second {
                // None are at hand here, so no test fails without this line.
                // They come from a solution that releases a loop of inductors,
                // which moves no element, and only one that moves some raises
                // `solutions`: the 50th or 100th ends the iteration if it
                // releases a loop. With `DcStart::Path` the limit is raised
                // earlier, but then there is a path, and no restart. The line
                // stays for a change of these limits: the equations would be
                // those of the states before the restart.
                ready = None;
                for i in (0..self.elements.len()).filter(|&i| self.dc_part[i]) {
                    let e = &mut self.elements[i];
                    let segment = e.segmented().map(|s| s.segment());
                    if start != DcStart::Origin && segment.is_some() {
                        continue;
                    }
                    e.restart_dc();
                    if first && segment != e.segmented().map(|s| s.segment()) {
                        left.extend(segment.map(|k| (i, k)));
                    }
                }
            }
            if second {
                for (i, segment) in left.drain(..) {
                    if let Some(e) = self.elements[i].segmented_mut() {
                        e.set_segment(segment);
                    }
                }
            }
            solution += 1;
            let Equation {
                matrix,
                islands,
                sums,
                written,
            } = (ready.take())
                .unwrap_or_else(|| self.dc_entries(&inductors, at_rest, &mut touched));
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
            let sources = self.dc_sources();
            for &(u, v) in &sources {
                b[u] += v;
            }
            // An island has a steady state only without a direct current into
            // it; the equation of its charge has no source.
            let mut unbalanced: Vec<(&Island, f64)> = Vec::new();
            // A source within a set cancels in its sum as the conductances do.
            // Two islands are apart, so an unknown is in one.
            let mut island_of = vec![None; size];
            for (k, island) in islands.iter().enumerate() {
                island.nodes.iter().for_each(|&u| island_of[u] = Some(k));
            }
            let sets_of = sums::sets_of(&sums, size);
            let mut into_island = vec![Compensated::default(); islands.len()];
            let mut into_set = vec![Compensated::default(); sums.len()];
            for &(u, v) in &sources {
                island_of[u]
                    .into_iter()
                    .for_each(|k: usize| into_island[k].add(v));
                sets_of[u].iter().for_each(|&k| into_set[k].add(v));
            }
            for (k, island) in islands.iter().enumerate() {
                let into = if sums.is_empty() {
                    island.nodes.iter().map(|&u| b[u]).sum()
                } else {
                    into_island[k].value()
                };
                let size: f64 = island.nodes.iter().map(|&u| b[u].abs()).sum();
                if into.abs() > CANCEL * size {
                    unbalanced.push((island, into));
                }
            }
            for (s, sum) in sums.iter().zip(&into_set) {
                b[s.row] = sum.value();
            }
            for island in &islands {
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
            let refining = refined || doubted || unsettled || trying || !sums.is_empty();
            if refining {
                let r = refine(&lu, &matrix.entries, &b, &mut x, scales);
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
            if let Some((i, above)) = tried.take() {
                into_set.fill(Compensated::default());
                let e = self.elements[i].segmented().expect("with segments");
                let voltage = |x: &[f64]| self.layout.with(i, &x[..n], |x| e.branch_voltage(x));
                // Back over the breakpoint while the others stay: it is at it.
                let (v, k, ends) = (voltage(&x), e.segment(), e.curve().breakpoints());
                let back = if above { v > ends[k] } else { v < ends[k - 1] };
                // The voltage of the branch from 1 A into it, with the sums as in `b`,
                // where it is not back.
                let (mut at, mut unit) = (vec![0.0; n], vec![0.0; size]);
                let mut into = vec![0.0; islands.len()];
                for u in 0..n {
                    at[u] = 1.0;
                    let side = voltage(&at);
                    at[u] = 0.0;
                    unit[u] += side;
                    island_of[u]
                        .into_iter()
                        .for_each(|k: usize| into[k] += side);
                    sets_of[u].iter().for_each(|&k| into_set[k].add(side));
                }
                sums.iter()
                    .zip(&into_set)
                    .for_each(|(s, sum)| unit[s.row] = sum.value());
                islands.iter().for_each(|island| unit[island.row] = 0.0);
                // Into an island only capacitors take that current. They are the limit of
                // conductances above 0, however small: their charge tells the side.
                let flatter = back || into.iter().any(|&into| into != 0.0) || {
                    let mut y = vec![0.0; size];
                    lu.solve(&unit, &mut y);
                    stats.solves += 1 + refine(&lu, &matrix.entries, &unit, &mut y, scales).solves;
                    voltage(&y) > 0.0
                };
                if back || !flatter {
                    return Err(self.unsettled(&[i], solution));
                }
            }
            let largest = scales.largest(&x);
            let zero = if refined { ZERO_REFINED } else { ZERO };
            moved.clear();
            // A nonlinear resistor in a segment of constant current leaves an
            // island too. The voltage of the island follows the current into
            // it to the nearest end of such a segment (#358), one island at a
            // time. All are judged first: one that can go no further has no
            // steady state, whatever the others do.
            let at = path.as_ref().map_or(&x, |p| &p.point);
            let mut first = None;
            for &(island, into) in &unbalanced {
                let Some(end) = self.nearest_end(island, into > 0.0, &at[..n]) else {
                    return Err(self.island_current(island, into));
                };
                first.get_or_insert((island, into, end));
            }
            let mut crossing = None;
            if let Some((island, into, (i, next, reach))) = first {
                crossing = Some((i, next));
                if let Some(p) = &mut path {
                    for &u in &island.nodes {
                        p.point[u] += if into > 0.0 { reach } else { -reach };
                    }
                    let widths = self.path_widths(&x, &shape, ac);
                    p.moved(
                        island.nodes.iter().map(|&u| (u, reach)),
                        &widths,
                        &scales.set,
                    );
                }
            } else if let Some(p) = &mut path {
                // To the first breakpoint on the way to the solution.
                let found = self.first_crossing(p, &x, &shape, ac);
                let part = found.map_or(1.0, |f| f.2);
                let by: Vec<(usize, f64)> = (self.voltage_unknowns.iter())
                    .map(|&u| (u, part * (x[u] - p.point[u])))
                    .collect();
                for (p, x) in p.point.iter_mut().zip(&x) {
                    *p += part * (x - *p);
                }
                p.moved(
                    by.into_iter(),
                    &self.path_widths(&x, &shape, ac),
                    &scales.set,
                );
                crossing = found.map(|(i, next, _)| (i, next));
            }
            if let Some((i, next)) = crossing {
                let e = self.elements[i].segmented_mut();
                let e = e.expect("an element with segments");
                if let Some(p) = &mut path {
                    p.crossed.push((i, next.min(e.segment())));
                }
                e.set_segment(next);
                moved.push(i);
            }
            // Where one has moved, `x` is no solution for the others to judge.
            let judged = moved.is_empty();
            let mut switching = None;
            for i in 0..self.elements.len() {
                // On the path the segments have been judged above.
                let on_path = path.is_some() && self.elements[i].segmented().is_some();
                if self.dc_part[i] && judged && !on_path {
                    let e = &mut self.elements[i];
                    let of = |voltage: bool| {
                        shape.unknown_of[i]
                            .map_or(0.0, |u| largest[2 * scales.set[u] + usize::from(voltage)])
                    };
                    let tol = Tolerance {
                        voltage: zero * of(true).max(1e-6),
                        current: zero * of(false).max(1e-9),
                        rounding: 0.0,
                    };
                    let op = self.layout.with(i, &x[..n], |x| e.update_dc(x, &tol));
                    doubted |= op == OperatingPoint::Doubtful;
                    if op != OperatingPoint::Consistent {
                        moved.push(i);
                    }
                    let tol = Tolerance {
                        voltage: tol.voltage.max(no_sine),
                        ..tol
                    };
                    let (e, layout) = (&self.elements[i], &self.layout);
                    if layout.with(i, ac.x, |ac| {
                        layout.with(i, &x[..n], |x| e.sine_switches(ac, x, &tol))
                    }) {
                        switching.get_or_insert(i);
                    }
                }
            }
            if !moved.is_empty() {
                let diodes = (0..self.elements.len())
                    .any(|i| self.dc_part[i] && self.elements[i].conducting().is_some());
                let again = diodes && start != DcStart::Near;
                if solution == MAX_OPERATING_POINT_ITERATIONS && again {
                    solutions = 2 * MAX_OPERATING_POINT_ITERATIONS;
                }
                if solution == 2 * MAX_OPERATING_POINT_ITERATIONS && !left.is_empty() {
                    solutions = 3 * MAX_OPERATING_POINT_ITERATIONS;
                }
                // Elements that move together can go round the same segments for
                // ever. One at a time, along the way from the last solution,
                // they do not (Katzenelson 1965).
                if solution == solutions && !unsettled {
                    unsettled = true;
                    for i in (0..self.elements.len()).filter(|&i| self.dc_part[i]) {
                        if let Some(e) = self.elements[i].segmented_mut() {
                            let v = self.layout.with(i, &x[..n], |x| e.branch_voltage(x));
                            e.set_segment(e.curve().segment_of(v));
                            let segments = e.curve().breakpoints().len() as u64 + 1;
                            solutions += PATH_SOLUTIONS_PER_SEGMENT * segments;
                            path.get_or_insert_with(|| Path {
                                point: x.clone(),
                                crossed: Vec::new(),
                            });
                        } else if start == DcStart::Path {
                            self.elements[i].restart_dc();
                        }
                    }
                    // Without such an element the iteration goes on.
                    if path.is_none() {
                        solutions += MAX_OPERATING_POINT_ITERATIONS;
                    }
                }
                if path.is_none() && solution % MAX_OPERATING_POINT_ITERATIONS != 0 {
                    let states = || Some(self.elements.iter().map(|e| e.dc_state()).collect());
                    solution += rounds.left_out(solution, doubted, &x, states);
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
                    Ok(found) => inductors = Rc::new(found),
                    Err(_) => return Err(error),
                }
                released = Some(error);
                rounds = Rounds::new();
                let equation = self.dc_entries(&inductors, at_rest, &mut touched);
                solver = self.dc_solver(&equation.matrix, size, ac);
                ready = Some(equation);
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
            // How near an element is to a breakpoint only an accurate solution tells.
            let near = self.steeper_ends(&x[..n]);
            let mut judged = x[..n].to_vec();
            let mut beyond_end = Vec::new();
            if !near.is_empty() {
                // What `b` leaves out by rounding.
                let mut lost = vec![Compensated::default(); size];
                for (u, v) in sources.iter().copied().chain(self.dc_source_roundings()) {
                    lost[u].add(v);
                    let summed = sets_of[u].iter().map(|&k| sums[k].row);
                    summed
                        .filter(|&row| row != u)
                        .for_each(|row| lost[row].add(v));
                }
                lost.iter_mut().zip(&b).for_each(|(lost, b)| lost.add(-b));
                let mut lost: Vec<f64> = lost.iter().map(Compensated::value).collect();
                islands.iter().for_each(|island| lost[island.row] = 0.0);
                let solves = &mut stats.solves;
                if let Some((lo, last)) = beyond(&lu, &matrix.entries, &b, &lost, &x, solves) {
                    judged.iter_mut().zip(&lo).for_each(|(x, lo)| *x += lo);
                    let precise = Precise {
                        lu: &lu,
                        terms: residual_and_terms(&matrix.entries, &b, &x).1,
                        x: &x,
                        lo,
                        last: last.iter().fold(0.0_f64, |m, v| m.max(v.abs())),
                    };
                    beyond_end = near;
                    beyond_end.retain(|&(i, next)| {
                        stats.solves += 1;
                        self.crosses(i, next, &precise)
                    });
                } else if !refining {
                    let mut y = x.clone();
                    stats.solves += refine(&lu, &matrix.entries, &b, &mut y, scales).solves;
                    judged.copy_from_slice(&y[..n]);
                }
            }
            let sure = beyond_end.len();
            // Those at the breakpoint within the rounding of their voltage come after.
            for end in self.ends_within_rounding(&judged) {
                if !beyond_end.contains(&end) {
                    beyond_end.push(end);
                }
            }
            let sets = self.dc_voltage_sets(
                &inductors,
                written.as_ref().unwrap_or(&matrix),
                &islands,
                &scales.set,
                &shape.group,
                &x,
                &touched,
            );
            let currents = coils.iter().copied().zip(x.drain(n..)).collect();
            touched.truncate(n);
            return Ok(Settled {
                solution: DcSolution { x, touched, sets },
                currents,
                sure,
                beyond: beyond_end,
            });
        }
        ac.path_ended.set(ac.path_ended.get() || path.is_some());
        Err(self.unsettled(&moved, solutions))
    }

    /// The error of the elements `moved` that still move after `solutions`.
    fn unsettled(&self, moved: &[usize], solutions: u64) -> SimError {
        let names: Vec<String> = moved
            .iter()
            .map(|&i| self.elements[i].name().to_string())
            .collect();
        SimError::DcOperatingPoint {
            unknown: None,
            detail: format!(
                "the operating points of {} did not settle after {} solutions",
                names.join(", "),
                solutions
            ),
            components: names,
        }
    }

    /// The rounding of the voltage of the element `i`, `e`, in the solution `x`.
    fn branch_rounding(&self, i: usize, e: &dyn Segmented, x: &[f64]) -> f64 {
        let terminals = self.layout.with(i, x, |x| e.terminal_voltages(x));
        SEGMENT_ROUNDING * f64::EPSILON * terminals
    }

    /// Whether the voltage of the element `i` in the solution `precise` lies in the segment
    /// `next` beside its own, by more than that solution can miss: by the rounding of
    /// its residual, carried to the voltage by one solution with the transposed
    /// factors, by its last correction and by the rounding of `lo`.
    fn crosses(&self, i: usize, next: usize, precise: &Precise) -> bool {
        let Some(e) = self.elements[i].segmented() else {
            return false;
        };
        let (n, size) = (self.labels.len(), precise.x.len());
        let (mut at, mut c, mut y) = (vec![0.0; n], vec![0.0; size], vec![0.0; size]);
        for u in 0..n {
            at[u] = 1.0;
            c[u] = self.layout.with(i, &at, |x| e.branch_voltage(x));
            at[u] = 0.0;
        }
        precise.lu.solve_transpose(&c, &mut y);
        let terms = y.iter().zip(&precise.terms).map(|(y, t)| (y * t).abs());
        let of = |x: &[f64]| self.layout.with(i, &x[..n], |x| e.terminals_of(x));
        let ([a, b], [c, d]) = (of(precise.x), of(&precise.lo));
        let missed = PRECISE_ROUNDING * f64::EPSILON * f64::EPSILON * terms.sum::<f64>()
            + 2.0 * precise.last
            + SEGMENT_ROUNDING * f64::EPSILON * (c.abs() + d.abs());
        let end = e.curve().breakpoints()[next.min(e.segment())];
        let mut off = Compensated::default();
        [a, -b, -end, c, -d]
            .into_iter()
            .for_each(|part| off.add(part));
        let off = off.value();
        off.abs() > missed && (off > 0.0) == (next > e.segment())
    }

    /// The elements of `steeper_ends` that the rounding of their voltage alone keeps from
    /// the flatter segment or puts into it.
    fn ends_within_rounding(&self, x: &[f64]) -> Vec<(usize, usize)> {
        let mut near = self.steeper_ends(x);
        near.retain(|&(i, next)| {
            let e = self.elements[i].segmented().expect("with segments");
            let v = self.layout.with(i, x, |x| e.branch_voltage(x));
            e.curve()
                .flatter_beside(e.segment(), v, self.branch_rounding(i, e, x))
                == Some(next)
        });
        near
    }

    /// What the sources of `dc_sources` leave out by rounding.
    fn dc_source_roundings(&self) -> Vec<(usize, f64)> {
        self.dc_written(|e, b| e.rhs_dc_rounding(b))
    }

    /// The elements near an end of their segment with a flatter one beside it, each with
    /// that one: within the distance in which a search is doubtful.
    fn steeper_ends(&self, x: &[f64]) -> Vec<(usize, usize)> {
        let beside = |i: usize| {
            let e = self.elements[i].segmented().filter(|_| self.dc_part[i])?;
            let v = self.layout.with(i, x, |x| e.branch_voltage(x));
            let rounding = e.curve().doubtful_within();
            let next = e.curve().flatter_beside(e.segment(), v, rounding)?;
            Some((i, next))
        };
        (0..self.elements.len()).filter_map(beside).collect()
    }

    /// Whether a dependent source is in the dc part.
    fn dc_beside_dependent_source(&self) -> bool {
        let mut of_dc = self.elements.iter().zip(&self.dc_part);
        of_dc.any(|(e, &on)| on && e.is_dependent_source())
    }

    /// The dc solution beyond `found`, in which an element may stand at the end of
    /// its segment only because that is the steeper of two (#446). Each such one is
    /// put into the flatter, one at a time. Where it comes back or the way from there
    /// finds no solution, that of before stays.
    ///
    /// The flatter one tells the side of the breakpoint where its conductance and that
    /// of the circuit, the others held in their segments, add up to more than 0. A
    /// converter that draws power can prevent that (`dc_attempt` looks). Beside a
    /// dependent source none is tried: a circuit with one can pass that look, which is
    /// at the dc voltage of one element, and still be unstable (ADR 0050).
    fn leave_steeper(&mut self, mut found: Settled, ac: &Phasors, stats: &mut RunStats) -> Settled {
        let segments = |sim: &Simulator| -> Vec<Option<usize>> {
            (sim.elements.iter())
                .map(|e| Some(e.segmented()?.segment()))
                .collect()
        };
        // The segments of the solutions so far. None is taken twice, which ends the search.
        let mut seen = vec![segments(self)];
        let (mut tries, mut after) = (0, 0);
        if self.dc_beside_dependent_source() {
            self.wrong_sides(&found.beyond[..found.sure], stats);
            return found;
        }
        'found: loop {
            let states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
            let warnings = stats.warnings.len();
            // Those that the precise solution tells come first. In each group on from the
            // element that has moved: those before it have had their turn.
            let mut ends = found.beyond.clone();
            let (sure, unsure) = ends.split_at_mut(found.sure);
            for part in [sure, unsure] {
                let passed = part.partition_point(|&(i, _)| i < after);
                part.rotate_left(passed);
            }
            for (k, &(i, next)) in ends.iter().enumerate() {
                if tries == MAX_FLATTER {
                    let name = self.elements[i].name();
                    (stats.warnings).push(untried_warning(name, ends.len() - k - 1));
                    return found;
                }
                let Some(e) = self.elements[i].segmented_mut() else {
                    continue;
                };
                let above = e.segment() > next;
                tries += 1;
                e.set_segment(next);
                if let Ok(beyond) = self.dc_attempt(DcStart::Kept, Some((i, above)), ac, stats) {
                    let now = segments(self);
                    if !seen.contains(&now) {
                        seen.push(now);
                        after = i + 1;
                        found = beyond;
                        continue 'found;
                    }
                }
                stats.warnings.truncate(warnings);
                for (e, state) in self.elements.iter_mut().zip(&states) {
                    e.set_dc_state(state);
                }
            }
            self.wrong_sides(&ends[..found.sure], stats);
            return found;
        }
    }

    /// W229 for `ends`, which the start leaves on the wrong side.
    fn wrong_sides(&self, ends: &[(usize, usize)], stats: &mut RunStats) {
        if let Some(&(i, _)) = ends.first() {
            let name = self.elements[i].name();
            (stats.warnings).push(wrong_side_warning(name, ends.len() - 1));
        }
    }

    /// The dc sources of every element, each on its own.
    fn dc_sources(&self) -> Vec<(usize, f64)> {
        self.dc_written(|e, b| e.rhs_dc(b))
    }

    /// What `write` of every element of the dc part adds, each on its own.
    fn dc_written(
        &self,
        write: impl Fn(&dyn crate::element::Element, &mut dyn AddTo<f64>),
    ) -> Vec<(usize, f64)> {
        let mut written = Vec::new();
        struct Own<'a> {
            first: usize,
            written: &'a mut Vec<(usize, f64)>,
        }
        impl AddTo<f64> for Own<'_> {
            fn add_to(&mut self, k: usize, v: f64) {
                self.written.push((self.first + k, v));
            }
            fn take_from(&mut self, k: usize, v: f64) {
                self.written.push((self.first + k, -v));
            }
        }
        for part in &self.layout.parts {
            for idx in part.elements.clone() {
                if self.dc_part[idx] {
                    let mut own = Own {
                        first: part.unknowns.start,
                        written: &mut written,
                    };
                    write(self.elements[idx].as_ref(), &mut own);
                }
            }
        }
        written
    }

    /// The nonlinear resistors that join the island to other nodes, each with
    /// 1 when the voltage of its branch goes with that of the island, -1 when
    /// it goes against it.
    fn joining(&self, island: &Island) -> Vec<(usize, f64)> {
        let mut inside = vec![0.0; self.labels.len()];
        for &u in &island.nodes {
            inside[u] = 1.0;
        }
        (0..self.elements.len())
            .filter(|&i| self.dc_part[i])
            .filter_map(|i| {
                let e = self.elements[i].segmented()?;
                let side = self.layout.with(i, &inside, |x| e.branch_voltage(x));
                (side != 0.0).then_some((i, side))
            })
            .collect()
    }

    /// The element whose segment of constant current ends first when the
    /// voltage of the island goes `up` (or down) from the solution `x`, and
    /// the segment beyond. `None` when none ends that way.
    fn nearest_end(&self, island: &Island, up: bool, x: &[f64]) -> Option<(usize, usize, f64)> {
        let ends = self.joining(island).into_iter().filter_map(|(i, side)| {
            let e = self.elements[i].segmented()?;
            let (k, curve) = (e.segment(), e.curve());
            if curve.line(k).0 != 0.0 {
                return None;
            }
            let v = self.layout.with(i, x, |x| e.branch_voltage(x));
            let (next, reach) = if (side > 0.0) == up {
                (k + 1, curve.breakpoints().get(k)? - v)
            } else {
                let next = k.checked_sub(1)?;
                (next, v - curve.breakpoints()[next])
            };
            Some((i, next, reach))
        });
        ends.min_by(|a, b| a.2.total_cmp(&b.2))
    }

    /// How far apart two solutions on the path can be and still be the same
    /// point: the rounding of the solution `x`, for every connected set a fraction
    /// of its own largest voltage. That of a circuit that does not touch it says
    /// nothing of its rounding (#453).
    fn path_widths(&self, x: &[f64], shape: &Shape, ac: &Phasors) -> Vec<f64> {
        let mut widths = vec![0.0_f64; shape.scales.set.len()];
        for &u in &self.voltage_unknowns {
            let width = &mut widths[shape.scales.set[u]];
            *width = width.max(ac.same_point.get() * x[u].abs());
        }
        widths
    }

    /// The first element that leaves its segment on the way from the point of
    /// `path` to `x`, the segment beyond, and the part of the way to it. An
    /// element that comes back through a breakpoint it crossed at this point is
    /// at that breakpoint: only rounding tells its two sides apart.
    fn first_crossing(
        &self,
        path: &Path,
        x: &[f64],
        shape: &Shape,
        ac: &Phasors,
    ) -> Option<(usize, usize, f64)> {
        let n = self.labels.len();
        let widths = self.path_widths(x, shape, ac);
        let crossing = (0..self.elements.len())
            .filter(|&i| self.dc_part[i])
            .filter_map(|i| {
                let e = self.elements[i].segmented()?;
                let (k, curve) = (e.segment(), e.curve());
                let [from, to] =
                    [&path.point, x].map(|x| self.layout.with(i, &x[..n], |x| e.branch_voltage(x)));
                if curve.holds(k, to, self.branch_rounding(i, e, &x[..n]), 0.0) {
                    return None;
                }
                let up = curve.breakpoints().get(k).is_some_and(|&end| to > end);
                let next = if up { k + 1 } else { k - 1 };
                let end = curve.breakpoints()[next.min(k)];
                let width = shape.set_of(i).map_or(0.0, |set| widths[set]);
                if path.crossed.contains(&(i, next.min(k))) && (to - end).abs() <= width {
                    return None;
                }
                let part = ((end - from) / (to - from)).clamp(0.0, 1.0);
                Some((i, next, if part.is_nan() { 0.0 } else { part }))
            });
        crossing.min_by(|a, b| a.2.total_cmp(&b.2))
    }

    /// The error of a direct current into an island that nothing carries.
    fn island_current(&self, island: &Island, into: f64) -> SimError {
        let names: Vec<&str> = (island.nodes.iter())
            .map(|&u| self.labels[u].as_str())
            .collect();
        let nodes = names.join(", ");
        let components: Vec<String> = (self.joining(island).into_iter())
            .map(|(i, _)| self.elements[i].name().to_string())
            .collect();
        let amperes = into.abs();
        let detail = if components.is_empty() {
            format!(
                "a direct current of {amperes:e} A flows into {nodes}, which only capacitors \
                 join to the rest"
            )
        } else {
            let way = if into > 0.0 { "into" } else { "out of" };
            format!(
                "the direct current {way} {nodes} is {amperes:e} A more than {} can carry: at \
                 any voltage beyond, the characteristic there gives a constant current, and \
                 only capacitors join {nodes} to the rest besides",
                components.join(" and ")
            )
        };
        SimError::DcOperatingPoint {
            unknown: Some(self.labels[island.row].clone()),
            components,
            detail,
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn simulator() -> Simulator {
        let text = r#"{
          "format": "openkeito-model", "version": "0.24",
          "simulation": { "time_step_s": 1e-5, "end_time_s": 1e-4, "linear_solver": "sparse" },
          "components": [
            { "type": "resistor", "name": "r", "nodes": ["a", "gnd"], "resistance_ohm": 1.0 }
          ],
          "outputs": [ { "type": "node_voltage", "node": "a" } ]
        }"#;
        let model = openkeito_model::load_str(text).unwrap().model;
        Simulator::from_model(&model).unwrap()
    }

    fn solution(solver: &Solver, matrix: &Triplets<f64>, b: &[f64]) -> Vec<f64> {
        let lu = solver
            .factor(|m| {
                for &(row, col, value) in &matrix.entries {
                    m.add(row, col, value);
                }
            })
            .unwrap();
        let mut x = vec![0.0; b.len()];
        lu.solve(b, &mut x);
        x
    }

    /// The unknowns 0 and 1 are a set of small voltages, 2 is in a circuit of a large one.
    #[test]
    fn a_point_has_moved_by_the_width_of_the_set_that_moves() {
        let (widths, set) = ([1e-6, 1e3], [0, 0, 1]);
        let still_crossed = |by: [f64; 3]| {
            let mut path = Path {
                point: vec![0.0; 3],
                crossed: vec![(7, 0)],
            };
            path.moved(by.into_iter().enumerate(), &widths, &set);
            !path.crossed.is_empty()
        };
        assert!(still_crossed([1e-6, -1e-6, -1e3]));
        assert!(!still_crossed([0.0, -2e-6, 0.0]));
        assert!(!still_crossed([0.0, 0.0, 2e3]));
    }

    /// The column order depends on the places of the entries and on their
    /// sequence, not on the values: it is the last one only where both agree.
    #[test]
    fn the_column_order_is_kept_only_for_the_same_places_in_the_same_sequence() {
        let sim = simulator();
        let ac = Phasors::new(&[]);
        let matrix = |entries: &[(usize, usize, f64)]| Triplets {
            entries: entries.to_vec(),
        };
        // Row 0 joins the unknowns 0 and 1.
        let first = matrix(&[(0, 0, 2.0), (1, 1, 1.0), (2, 2, 1.0), (0, 1, 1.0)]);
        let solver = sim.dc_solver(&first, 3, &ac);
        assert_eq!(solution(&solver, &first, &[4.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);

        let values = matrix(&[(0, 0, 4.0), (1, 1, 2.0), (2, 2, 8.0), (0, 1, -2.0)]);
        let kept = sim.dc_solver(&values, 3, &ac);
        assert!(Rc::ptr_eq(&solver, &kept), "only the values differ");
        assert_eq!(solution(&kept, &values, &[0.0, 4.0, 8.0]), [1.0, 2.0, 1.0]);

        // As many entries: row 2 joins the unknowns 2 and 0.
        let places = matrix(&[(0, 0, 2.0), (1, 1, 1.0), (2, 2, 1.0), (2, 0, 1.0)]);
        let other = sim.dc_solver(&places, 3, &ac);
        assert!(!Rc::ptr_eq(&solver, &other), "one entry is elsewhere");
        assert_eq!(solution(&other, &places, &[2.0, 2.0, 4.0]), [1.0, 2.0, 3.0]);

        let sequence = matrix(&[(2, 0, 1.0), (0, 0, 2.0), (1, 1, 1.0), (2, 2, 1.0)]);
        let again = sim.dc_solver(&sequence, 3, &ac);
        assert!(!Rc::ptr_eq(&other, &again), "the sequence differs");

        // One entry more, after the same ones.
        let mut longer = sequence.entries.clone();
        longer.push((1, 0, 1.0));
        let longest = sim.dc_solver(&matrix(&longer), 3, &ac);
        assert!(!Rc::ptr_eq(&again, &longest), "one entry more");
    }
}
