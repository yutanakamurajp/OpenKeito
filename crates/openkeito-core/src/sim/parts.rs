//! The parts of a circuit that are solved on their own.
//!
//! An element with decoupled ends (a travelling-wave line, [Dommel 1969])
//! has no matrix entry between its ends, and what one end reads of the other
//! is at least one time step old. Where only such elements join two sets of
//! nodes, the system matrix is block diagonal: every block is a part with
//! its own unknowns, matrix, factors and solution. A part is smaller than
//! the circuit, a switching action factorizes only the part it happens in,
//! and within a stage the parts do not depend on each other, so they can be
//! solved side by side ([Marti and Linares 1994]).
//!
//! The elements of a part number their unknowns from the first unknown of
//! the part (`netlist`): they are given the slice of the right-hand side and
//! of the solution that belongs to the part, so parts never share memory
//! that one of them writes. An element that joins parts (a link) numbers the
//! nodes of its ends from 0; the solver copies their voltages into a buffer
//! of the link and takes the currents it injects from another (its ports).
//!
//! What makes the result independent of the order and of the number of
//! threads: within the stages of a step, a part reads only its own elements
//! and the port currents of its links, which were written before the parts
//! started; a link is advanced, and its port currents for the next stages
//! are written, only when every part has finished.

use std::ops::Range;

use openkeito_model::LinearSolver;

use super::accept::{self, Accepted};
use super::operating_point::{Rounds, MAX_OPERATING_POINT_ITERATIONS};
use super::segments::{return_segments, segments_of};
use crate::element::{Element, OperatingPoint, Stage};
use crate::linalg::{FactorError, Factors, Keeping, Scalar, Solver, Stamp, Steps};
use crate::netlist::{Netlist, Term};
use crate::sums;

/// A matrix entry: row, column, value.
pub(super) type Entry = (usize, usize, f64);

/// The version of the matrix of a part (`Simulator::versions`), on a cache
/// line of its own: the parts of a step change theirs side by side.
#[derive(Clone, Copy, Default)]
#[repr(align(128))]
pub(super) struct Version(pub u64);

/// A part of the circuit.
pub(super) struct Part {
    /// Its elements among the elements of the circuit.
    pub elements: Range<usize>,
    /// Its unknowns among the unknowns of the circuit.
    pub unknowns: Range<usize>,
    /// True for the node voltages among them.
    pub is_voltage: Vec<bool>,
    pub solver: Solver,
    /// Its elements with an operating point, numbered within the part.
    pub operating_points: Vec<usize>,
    /// The ports of links that lie in the part: the unknown within the part
    /// and the place of the port in the port buffers.
    pub ports: Vec<(usize, usize)>,
    /// The part holds a floating island (`openkeito_model::floating_islands`):
    /// its regular factors keep their entries and its solutions are refined
    /// (`Factors::refine_kept`, #309).
    pub refine: bool,
    /// What the gate of its matrices remembers.
    pub guard: accept::Guard,
}

/// An element that joins parts.
pub(super) struct Link {
    pub element: usize,
    /// The unknown of the circuit behind every port.
    pub ports: Vec<usize>,
    /// Its ports in the port buffers.
    pub buffer: Range<usize>,
}

/// How a circuit is divided.
pub(super) struct Layout {
    pub parts: Vec<Part>,
    pub links: Vec<Link>,
    /// The part of every element; for a link, the number of parts plus its
    /// number among the links.
    home: Vec<u32>,
    /// The first of the links among the elements.
    pub links_from: usize,
    /// The part of every unknown, and the first unknown of every part.
    part_of_unknown: Vec<u32>,
    first: Vec<usize>,
    /// Length of the port buffers.
    pub port_count: usize,
    /// The circuit is one part without links.
    single: bool,
}

/// Collects the entries an element writes.
struct Collect<T>(Vec<(usize, usize, T)>);

impl<T: Scalar> Stamp<T> for Collect<T> {
    fn add(&mut self, row: usize, col: usize, value: T) {
        self.0.push((row, col, value));
    }
}

/// Passes the entries of an element of a part on to a matrix of the whole
/// circuit.
pub(super) struct Shifted<'a, T> {
    pub m: &'a mut dyn Stamp<T>,
    pub first: usize,
}

impl<T: Scalar> Stamp<T> for Shifted<'_, T> {
    #[inline]
    fn add(&mut self, row: usize, col: usize, value: T) {
        self.m.add(self.first + row, self.first + col, value);
    }
}

/// Passes the entries of a link on to a matrix of the whole circuit.
pub(super) struct Ported<'a, T> {
    pub m: &'a mut dyn Stamp<T>,
    pub ports: &'a [usize],
}

impl<T: Scalar> Stamp<T> for Ported<'_, T> {
    #[inline]
    fn add(&mut self, row: usize, col: usize, value: T) {
        self.m.add(self.ports[row], self.ports[col], value);
    }
}

/// Largest number of ports whose values are gathered without an allocation.
const INLINE_PORTS: usize = 12;

impl Layout {
    pub fn new(net: &Netlist, choice: LinearSolver) -> Layout {
        let count = net.parts.len();
        let mut home = vec![0; net.elements.len()];
        let mut part_of_unknown = vec![0; net.labels.len()];
        for (p, part) in net.parts.iter().enumerate() {
            home[part.elements.clone()].fill(p as u32);
            part_of_unknown[part.unknowns.clone()].fill(p as u32);
        }
        let mut links = Vec::with_capacity(net.links.len());
        let mut port_count = 0;
        for (k, link) in net.links.iter().enumerate() {
            home[link.element] = (count + k) as u32;
            links.push(Link {
                element: link.element,
                ports: link.ports.clone(),
                buffer: port_count..port_count + link.ports.len(),
            });
            port_count += link.ports.len();
        }
        let mut layout = Layout {
            parts: Vec::new(),
            links_from: net.links.first().map_or(net.elements.len(), |l| l.element),
            links,
            home,
            part_of_unknown,
            first: net.parts.iter().map(|p| p.unknowns.start).collect(),
            port_count,
            single: count == 1 && net.links.is_empty(),
        };
        // Every entry a link can have, per part.
        let boundary = layout.boundary_with(&net.elements, |e, m| e.structure(m));
        for (p, part) in net.parts.iter().enumerate() {
            let n = part.unknowns.len();
            let elements = &net.elements[part.elements.clone()];
            let solver = Solver::new(choice.is_sparse(n), n, |s| {
                for e in elements {
                    e.structure(s);
                }
                for &(row, col, value) in &boundary[p] {
                    s.add(row, col, value);
                }
            });
            let mut ports = Vec::new();
            for link in &layout.links {
                for (k, &unknown) in link.ports.iter().enumerate() {
                    if part.unknowns.contains(&unknown) {
                        ports.push((unknown - part.unknowns.start, link.buffer.start + k));
                    }
                }
            }
            layout.parts.push(Part {
                elements: part.elements.clone(),
                unknowns: part.unknowns.clone(),
                is_voltage: net.is_voltage[part.unknowns.clone()].to_vec(),
                solver,
                operating_points: Vec::new(),
                ports,
                refine: false,
                guard: Default::default(),
            });
        }
        layout.find_operating_points(&net.elements);
        layout
    }

    /// Finds the elements with an operating point of every part.
    pub fn find_operating_points(&mut self, elements: &[Box<dyn Element>]) {
        for part in &mut self.parts {
            part.operating_points = elements[part.elements.clone()]
                .iter()
                .enumerate()
                .filter(|(_, e)| e.has_operating_point())
                .map(|(i, _)| i)
                .collect();
        }
    }

    /// The part of element `e`; `None` for a link.
    #[inline]
    pub fn part_of(&self, e: usize) -> Option<usize> {
        let h = self.home[e] as usize;
        (h < self.parts.len()).then_some(h)
    }

    /// The unknown of the circuit that element `e` numbers `k`.
    pub fn unknown(&self, e: usize, k: usize) -> usize {
        match self.part_of(e) {
            Some(p) => self.parts[p].unknowns.start + k,
            None => self.links[self.home[e] as usize - self.parts.len()].ports[k],
        }
    }

    /// True when the circuit is one part without links: every element then
    /// numbers the unknowns of the circuit, and `with` hands on `x` as it
    /// is. Loops over elements ask this once instead of calling `with` for
    /// each.
    #[inline]
    pub fn is_whole(&self) -> bool {
        self.single
    }

    /// Calls `f` with what element `e` sees of the vector `x` over the
    /// unknowns of the circuit: the unknowns of its part, or for a link the
    /// values at its ports.
    #[inline(always)]
    pub fn with<T: Scalar, R>(&self, e: usize, x: &[T], f: impl FnOnce(&[T]) -> R) -> R {
        if self.single {
            f(x)
        } else {
            self.with_divided(e, x, f)
        }
    }

    /// `with` for a divided circuit.
    #[inline(never)]
    fn with_divided<T: Scalar, R>(&self, e: usize, x: &[T], f: impl FnOnce(&[T]) -> R) -> R {
        let h = self.home[e] as usize;
        if h < self.parts.len() {
            return f(&x[self.parts[h].unknowns.clone()]);
        }
        let ports = &self.links[h - self.parts.len()].ports;
        if ports.len() <= INLINE_PORTS {
            let mut values = [T::ZERO; INLINE_PORTS];
            for (v, &p) in values.iter_mut().zip(ports) {
                *v = x[p];
            }
            f(&values[..ports.len()])
        } else {
            let values: Vec<T> = ports.iter().map(|&p| x[p]).collect();
            f(&values)
        }
    }

    /// Lets every element write its entries into a matrix of the whole
    /// circuit through `stamp`, passing the element's index.
    pub fn assemble_indexed<T: Scalar>(
        &self,
        elements: &[Box<dyn Element>],
        m: &mut dyn Stamp<T>,
        mut stamp: impl FnMut(usize, &dyn Element, &mut dyn Stamp<T>),
    ) {
        for part in &self.parts {
            let mut shifted = Shifted {
                m: &mut *m,
                first: part.unknowns.start,
            };
            for idx in part.elements.clone() {
                stamp(idx, elements[idx].as_ref(), &mut shifted);
            }
        }
        for link in &self.links {
            let mut ported = Ported {
                m: &mut *m,
                ports: &link.ports,
            };
            stamp(link.element, elements[link.element].as_ref(), &mut ported);
        }
    }

    /// The entries the links write into the matrix of every part.
    fn boundary_with(
        &self,
        elements: &[Box<dyn Element>],
        stamp: impl Fn(&dyn Element, &mut dyn Stamp),
    ) -> Vec<Vec<Entry>> {
        let mut entries = vec![Vec::new(); self.first.len()];
        let mut collect = Collect(Vec::new());
        for link in &self.links {
            collect.0.clear();
            stamp(elements[link.element].as_ref(), &mut collect);
            for &(row, col, value) in &collect.0 {
                let (row, col) = (link.ports[row], link.ports[col]);
                let p = self.part_of_unknown[row] as usize;
                assert_eq!(
                    p, self.part_of_unknown[col] as usize,
                    "an element that joins parts has no matrix entry between them"
                );
                let first = self.first[p];
                entries[p].push((row - first, col - first, value));
            }
        }
        entries
    }

    /// The part of unknown `u` of the circuit.
    #[inline]
    pub fn part_of_unknown(&self, u: usize) -> usize {
        self.part_of_unknown[u] as usize
    }

    /// The entries the links write into the matrix of part `p`: `stamp(l,
    /// m)` stamps link `l` (one with ports in the part) into `m`.
    /// The entries go into `entries` (emptied first); `scratch` holds those
    /// of one link: no allocation once both are large enough (issue #19).
    pub fn boundary_of_part_into(
        &self,
        p: usize,
        mut stamp: impl FnMut(usize, &mut dyn Stamp),
        entries: &mut Vec<Entry>,
        scratch: &mut Vec<(usize, usize, f64)>,
    ) {
        entries.clear();
        let mut collect = Collect(std::mem::take(scratch));
        let first = self.first[p];
        for (l, link) in self.links.iter().enumerate() {
            if !link
                .ports
                .iter()
                .any(|&u| self.part_of_unknown[u] as usize == p)
            {
                continue;
            }
            collect.0.clear();
            stamp(l, &mut collect);
            for &(row, col, value) in &collect.0 {
                let (row, col) = (link.ports[row], link.ports[col]);
                if self.part_of_unknown[row] as usize == p {
                    entries.push((row - first, col - first, value));
                }
            }
        }
        *scratch = collect.0;
    }

    /// The entries the links write into the matrix of every part for the
    /// stage coefficient `alpha`.
    pub fn boundary(&self, elements: &[Box<dyn Element>], alpha: f64) -> Vec<Vec<Entry>> {
        self.boundary_with(elements, |e, m| e.stamp(alpha, m))
    }
}

/// The factors of the matrix of a part for one stage coefficient.
pub(super) struct Slot {
    pub alpha: f64,
    /// The version of the part (`Simulator::versions`) they were computed
    /// for: they hold while it stays.
    pub version: u64,
    pub factors: Factors<f64>,
    /// Rounding alone fixes the solutions of these factors, for this reason: only
    /// noted in the trial of t = 0+ (`PartLu::trial`).
    pub refused: Option<Box<PartError>>,
    /// What the gate of the matrices asked them for (`accept.rs`).
    pub pass: accept::Pass,
}

/// The factors of a part: those of the regular stages and those of one
/// other stage coefficient (the half steps after a switching action under
/// the trapezoidal rule, the part of a split step). A part in which nothing
/// changed keeps both when another part switches.
#[derive(Default)]
#[repr(align(128))]
pub(super) struct PartLu {
    regular: Option<Slot>,
    other: Option<Slot>,
    /// `other` is the one in use.
    use_other: bool,
    /// The sets that float in the states met last (`accept.rs`).
    pub memory: super::accept::Memory,
    /// Those of the second solution at t = 0+ (`start.rs`).
    pub start: Option<Slot>,
    /// Under the trapezoidal rule, what the first stage at t = 0+ gave
    /// (`start.rs`): its node voltages and currents, then what the currents
    /// of the capacitances move their voltages by over the stage. The second
    /// stage compares its own with them.
    pub first: Option<Vec<f64>>,
    /// The two stages at t = 0+ differ: the first one took up a jump.
    pub jumped: bool,
    /// The first stage takes the second solution.
    pub take_second: bool,
    /// A singular matrix of the second solution is an error: a wider interval
    /// at t = 0+ may make it regular (`Simulator::solve_initial` sets it for
    /// every interval but the widest, where the nodal equations stay).
    pub second_needed: bool,
    /// The nodal equations of the circuit were singular over this interval at
    /// t = 0+, in this part or in another: only the sums (`accept.rs`) carried
    /// it. Without them the interval is widened (W222), and so it is where
    /// the solution with them is refused.
    pub widens: bool,
    /// The matrix of the steps is asked for at t = 0+ alone, before a wider
    /// interval is tried (`Simulator::solve_initial`); nothing is solved with
    /// it.
    pub confirms: bool,
    /// Factors no longer in use, whose vectors the next factorization of
    /// the part takes (issue #19).
    pub spare: Option<Factors<f64>>,
    /// The factors of the nodal equations at t = 0+ (`Simulator::start`):
    /// the uniqueness of their solution is not examined. There C / eps and
    /// eps / L stand side by side, and the componentwise condition of a
    /// sound circuit reaches 7e16; the second solution (`start.rs`), whose
    /// matrix is examined, settles what the rounding leaves. The value says
    /// which start of the run it is; `None` in the factors of the steps.
    pub nodal_start: Option<RunStart>,
    /// t = 0+ of the part was solved by sums (`start.rs`), in any of its
    /// trials. Every later matrix of the part is then examined for
    /// `unique::RESOLVED`, and its solutions are refined
    /// (`linalg::Steps::Settled`).
    pub summed: bool,
    /// Why the last matrix of the part that failed could not be used, or why its
    /// segments did not settle (`PartRun::settle_together`). The factors of states before the present ones are gone since then
    /// (`PartLu::fail`): a solution that asks for them (`PartLu::active`) gets
    /// this answer, also where the caller passed over the error of the
    /// factorization (`Simulator::volts_at_instant`).
    failed: Option<Box<Failed>>,
    /// Why the first matrix that sums replaced was refused, in any trial of
    /// t = 0+: from then on no stage at t = 0+ ends with the solution of the
    /// nodal equations of the part (`start.rs`, `Answer`).
    pub refusal: Option<Box<NotUnique>>,
    /// The refusal of a matrix that sums would have replaced, had the phasors
    /// been refined (`RunStart::Unrefined`).
    pub refused: Option<Box<NotUnique>>,
    /// The largest node voltage of the solutions by sums of this trial of
    /// t = 0+, and its unknown (`Simulator::check_impulse`).
    pub largest: (f64, usize),
    /// The solutions are those that settle the states of the diodes at t = 0+
    /// (`Simulator::settle_start`), and nothing else is kept of them. Where
    /// rounding alone fixes one, it can have the wrong sign, and a gap sparks over
    /// that a diode should have protected (#412): then sums of the node equations
    /// take the place of the matrix (`PartRun::trial_stage`).
    pub trial: bool,
    /// The last solution of the trial came from sums.
    by_sums: bool,
    /// Why the first matrix was refused that the stage of the trial met.
    met: Option<Box<PartError>>,
    /// The common search over the segments is at work (`segments.rs`): the
    /// factors keep their entries, and every solution is refined by these
    /// steps. With `Steps::Measured`, the nodal equations at t = 0+
    /// (`nodal_start`) only where the stage is `doubted`.
    pub refine: Option<Steps>,
    /// An operating point was `OperatingPoint::Doubtful` in the stage at work,
    /// in any attempt at it. After an error it says so of the stage that did
    /// not settle; a stage that settled leaves false.
    pub doubted: bool,
    /// Largest condition estimate of the regular-stage factorizations of this
    /// part so far (zero until the first regular factorization; callers clamp
    /// against `1.0`).
    pub regular_condition: f64,
}

/// `PartLu::failed`.
struct Failed {
    error: PartError,
    /// The matrix was one of the steps of a part solved by sums. Then the part
    /// has no factors from then on, and every later `PartRun::refresh` answers
    /// with the error, too: the run ends with it even where the caller passes
    /// over a trial that failed (`Simulator::ask_open_gaps`) or tries in another
    /// way. The part has solutions only because the examination of its matrices
    /// vouches for them; without the sums the run would have ended at t = 0+.
    stays: bool,
    /// Whoever asked for that matrix went on without it, as a trial step of a gap
    /// does (`PartLu::pass_over`): the answer to its question is not known, and
    /// nobody may forget the failure.
    passed_over: bool,
}

impl PartLu {
    /// The factors in use, or why there are none (`PartLu::failed`). Nothing
    /// outside this module reads the factors in another way, so no solution
    /// comes from the factors of states that a failed factorization has left
    /// behind, whatever the caller made of the error.
    #[inline]
    pub fn active(&self) -> Result<&Factors<f64>, PartError> {
        match self.slot_in_use() {
            Some(s) => Ok(&s.factors),
            None => Err(self.why_none()),
        }
    }

    #[cold]
    #[inline(never)]
    fn why_none(&self) -> PartError {
        let failed = self.failed.as_ref();
        failed.expect("factorized before it is used").error.clone()
    }

    /// Notes that the states `version` have no solution, because their matrix
    /// could not be used or their segments did not settle, and drops the factors
    /// of other states: whoever asks for a matrix (`PartRun::refresh`) never gets
    /// them again, and nobody else may. Those of the same states for the other
    /// stage coefficient hold, unless the failure `stays`. One that stays is not
    /// replaced.
    #[cold]
    #[inline(never)]
    pub(super) fn fail(&mut self, error: PartError, version: u64, stays: bool) {
        if self.failed.as_ref().is_some_and(|f| f.stays) {
            return;
        }
        for slot in [&mut self.regular, &mut self.other] {
            if stays || slot.as_ref().is_some_and(|s| s.version != version) {
                *slot = None;
            }
        }
        self.failed = Some(Box::new(Failed {
            error,
            stays,
            passed_over: false,
        }));
    }

    /// The caller goes on without the matrix that was refused last.
    pub fn pass_over(&mut self) {
        if let Some(failed) = self.failed.as_mut() {
            failed.passed_over = true;
        }
    }

    /// The refusal of the matrix of a very short part of a step no longer `stays`:
    /// for a caller that asked for that matrix itself, has the error in hand and
    /// solves the same time again in a longer part, whose matrix is examined as this
    /// one was (`overshoot.rs`). False where a refusal that stays was passed over.
    pub fn forget_refusal(&mut self) -> bool {
        match self.failed.as_mut() {
            Some(failed) if failed.stays && failed.passed_over => false,
            Some(failed) => {
                failed.stays = false;
                true
            }
            None => true,
        }
    }

    /// The refusal that took the factors of the steps away
    /// (`Failed::stays`), also where a search on the way answered with another
    /// error.
    pub fn refused_for_good(&self) -> Option<&PartError> {
        let failed = self.failed.as_deref();
        failed.filter(|f| f.stays).map(|f| &f.error)
    }

    /// The condition estimate of the factors in use; 1 where there are none.
    pub fn condition_estimate(&self) -> f64 {
        if self.by_sums {
            // The rounding of the refused matrix is not that of the sums.
            return 1.0;
        }
        self.active().map_or(1.0, |f| f.condition_estimate())
    }

    /// The factors that the last solution came from, with their stage coefficient,
    /// for `measured_rounding`. None where it came from sums, or where rounding
    /// alone fixes it (`Slot::refused`): then the factors do not measure it.
    pub fn of_solution(&self) -> Option<(&Factors<f64>, f64)> {
        let slot = if self.use_other {
            &self.other
        } else {
            &self.regular
        };
        let slot = slot
            .as_ref()
            .filter(|s| !self.by_sums && s.refused.is_none())?;
        Some((&slot.factors, slot.alpha))
    }

    /// The factors in use; the gate asserts of them what every solution needs
    /// (`accept::holds_in_use`). Solutions take them from `active`.
    #[inline]
    pub(super) fn slot_in_use(&self) -> Option<&Slot> {
        let slot = if self.use_other {
            &self.other
        } else {
            &self.regular
        };
        slot.as_ref()
    }

    /// Why rounding alone fixes the solutions of the factors in use (`Slot`).
    fn refused(&self) -> Option<Box<PartError>> {
        self.slot_in_use()?.refused.clone()
    }

    /// Notes the first refusal that the stage of the trial met (`met`).
    pub(super) fn note_refusal(&mut self, refused: &Option<Box<PartError>>) {
        if self.met.is_none() {
            self.met.clone_from(refused);
        }
    }

    /// True when the factors for `alpha` are those of `version` and have
    /// the pass that they need now.
    fn holds(&self, other: bool, alpha: f64, version: u64, needs: accept::Pass) -> bool {
        let slot = if other { &self.other } else { &self.regular };
        slot.as_ref()
            .is_some_and(|s| s.alpha == alpha && s.version == version && s.pass == needs)
    }

    fn set(&mut self, other: bool, slot: Slot) {
        let old = if other {
            self.other.replace(slot)
        } else {
            self.regular.replace(slot)
        };
        if let Some(old) = old {
            self.spare = Some(old.factors);
        }
    }
}

/// Which start of a run the factors of t = 0+ belong to. No factors for t =
/// 0+ are made without it (`Lu::nodal_start`).
#[derive(Clone, Debug)]
pub(super) enum RunStart {
    /// The first, from states that sums can start from.
    First,
    /// The first, from phasors that are not refined: no sums. Where they would
    /// have been tried the start is refused (`PartLu::refused`).
    Unrefined,
    /// The second (`Simulator::built_again`), after the first was refused for
    /// this reason. The first stopped at the first part that was refused, and
    /// nothing is known of the parts after it. In no part does a stage end
    /// with a solution of the nodal equations that no second solution
    /// confirms (`start.rs`, `Answer`).
    Second(Box<NotUnique>),
}

/// The factors of every part.
pub(super) struct Lu {
    pub parts: Vec<PartLu>,
}

impl Lu {
    pub fn new(parts: usize) -> Lu {
        Lu {
            parts: (0..parts).map(|_| PartLu::default()).collect(),
        }
    }

    /// For the nodal equations at t = 0+: factors whose uniqueness is not
    /// examined (`PartLu::nodal_start`).
    pub fn nodal_start(parts: usize, start: &RunStart) -> Lu {
        let mut lu = Lu::new(parts);
        for p in lu.parts.iter_mut() {
            p.nodal_start = Some(start.clone());
        }
        lu
    }

    /// `PartLu::pass_over` for every part.
    pub fn pass_over(&mut self) {
        self.parts.iter_mut().for_each(PartLu::pass_over);
    }

    /// `PartLu::forget_refusal` for every part.
    pub fn forget_refusals(&mut self) -> bool {
        self.parts.iter_mut().all(PartLu::forget_refusal)
    }

    /// True when t = 0+ of a part was solved by sums (`PartLu::summed`).
    pub fn summed(&self) -> bool {
        self.parts.iter().any(|p| p.summed)
    }

    /// `nodal_start` for another trial of t = 0+, after those that this one
    /// belongs to: the start is the same, and the refusals stay
    /// (`PartLu::refusal`).
    pub fn another_start(&self) -> Lu {
        let mut lu = Lu::new(self.parts.len());
        for (new, old) in lu.parts.iter_mut().zip(&self.parts) {
            new.nodal_start.clone_from(&old.nodal_start);
            new.refusal.clone_from(&old.refusal);
        }
        lu
    }

    /// The stages that follow are the trial of t = 0+ (`PartLu::trial`), or no more.
    pub fn set_trial(&mut self, trial: bool) {
        for p in self.parts.iter_mut() {
            (p.trial, p.by_sums) = (trial, false);
        }
    }

    /// The largest condition estimate of the factors in use.
    pub fn condition_estimate(&self) -> f64 {
        self.parts
            .iter()
            .map(|p| p.condition_estimate())
            .fold(1.0, f64::max)
    }
}

/// The rounding of the voltages of the elements `held` of a part in its solution
/// `x`, relative to the larger potential of their terminals: the largest of them.
/// `factors` are those of the solution, for `alpha`.
///
/// The error of the voltage v = c^T x of an element in the solution `x` of A x =
/// b is y^T r with A^T y = c and the residual r = b - A x, and what the rounding
/// of the entries and of the right-hand side gives it is at most their
/// magnitudes times |y| (the componentwise condition of this voltage alone:
/// Arioli, Demmel and Duff 1989). A common potential that the equations fix only
/// weakly does not count: y holds nothing of it. Where `b` or the matrix are not
/// those of `x`, the residual is large and says so.
///
/// Factors that keep their entries (`Factors::kept`) were made from those: where
/// sums take the place of node equations (`charge.rs`), `b` holds theirs, too.
///
/// It is the rounding of this one solution. The errors that the states of the
/// inductors and capacitors have gathered over the steps are in `b`, and nothing
/// here sees them.
#[cold]
#[inline(never)]
pub(super) fn measured_rounding(
    (factors, alpha): (&Factors<f64>, f64),
    elements: &[Box<dyn Element>],
    boundary: &[Entry],
    b: &[f64],
    x: &[f64],
    held: &[usize],
) -> f64 {
    let (r, terms) = if let Some(entries) = factors.kept_entries() {
        crate::linalg::residual_and_terms(entries, b, x)
    } else {
        let mut own = Collect(Vec::new());
        for e in elements {
            e.stamp(alpha, &mut own);
        }
        own.0.extend_from_slice(boundary);
        crate::linalg::residual_and_terms(&own.0, b, x)
    };
    let n = x.len();
    let (mut c, mut y) = (vec![0.0; n], vec![0.0; n]);
    let mut worst = 0.0_f64;
    for &e in held {
        let Some(nodes) = elements[e].terminals() else {
            return f64::INFINITY;
        };
        c.fill(0.0);
        let mut potential = 0.0_f64;
        for (node, sign) in [(nodes.0, 1.0), (nodes.1, -1.0)] {
            if let Some(k) = node {
                c[k] += sign;
                potential = potential.max(x[k].abs());
            }
        }
        factors.solve_transpose(&c, &mut y);
        let error: f64 = y.iter().zip(&r).map(|(y, r)| y * r).sum();
        let data: f64 = y.iter().zip(&terms).map(|(y, t)| (y * t).abs()).sum();
        let bound = error.abs() + 4.0 * f64::EPSILON * data;
        if bound.is_nan() {
            return f64::INFINITY;
        }
        worst = worst.max(bound / potential);
    }
    worst
}

/// What the solution of parts counted.
#[derive(Debug, Default, Clone)]
pub(super) struct Counts {
    /// Solutions beyond the first of each stage.
    pub solves: u64,
    pub factorizations: u64,
    /// Largest condition estimate of the factorizations, and of those with
    /// the stage coefficient of the regular stages.
    pub condition: f64,
    pub regular_condition: f64,
    /// Additional solutions for operating points: in all, and the most in
    /// one stage of one part.
    pub iterations: u64,
    pub max_iterations: u64,
    /// `RunStats::overshoots` and `RunStats::unresolved`.
    pub overshoots: u64,
    pub unresolved: u64,
    /// Largest node voltage and current of the solutions recorded.
    pub peaks: (f64, f64),
    /// Factorizations that `unique::examine` could not decide (W224), and
    /// the first of them: its time, its part and what it found. The doubt
    /// is boxed.
    pub inconclusive: u64,
    pub first_inconclusive: Option<Box<Doubt>>,
    pub passed_over: PassedOver,
}

/// Where a run went on after a solution that failed or that nothing confirmed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum WentOn {
    /// None of the open gaps and blocking thyristors turns on at the instant by
    /// the sums of node equations (`Simulator::without_volts`).
    Stay,
    /// Nothing says whether one of them should have turned on. They stayed open.
    Unknown,
    /// The states did not hold with the gaps decided last. They were settled all
    /// at once, and a gap sparked over (`Simulator::settle`).
    AtOnce,
    /// The solution at t = 0+ is that of the nodal equations, which no second
    /// solution confirms (`start.rs`, `Answer::nodal`).
    Start,
    /// The first solution at t = 0+ was refused. The controls and the elements that
    /// read them were given one that rounding fixed, for the second to follow
    /// (`Simulator::start`).
    Signals,
    /// The solution that tells whether half steps hide an overshoot failed. The
    /// half steps stayed (`Simulator::attempt_guarded`).
    Unchecked,
}

/// The time of a failure and the message of its error.
type Failure = (f64, String);

/// The first failures that did not end the run (W226): for each `WentOn` the time
/// of the first and the message of its error. Of those of one time it is the first
/// by the message, so that it does not depend on the threads. Nearly every step
/// has none, and counts are made and dropped in every stage: they hold one empty
/// pointer.
#[derive(Debug, Default, Clone)]
pub(super) struct PassedOver(Option<Box<[Option<Failure>; 6]>>);

impl PassedOver {
    pub fn message(&self, how: WentOn) -> Option<&str> {
        let first = self.0.as_ref()?[how as usize].as_ref();
        first.map(|(_, message)| message.as_str())
    }

    pub fn add(&mut self, how: WentOn, t: f64, message: &str) {
        Self::keep(
            &mut self.0.get_or_insert_default()[how as usize],
            t,
            message,
        );
    }

    #[inline]
    pub fn merge(&mut self, other: &PassedOver) {
        if let Some(firsts) = &other.0 {
            self.merge_firsts(firsts);
        }
    }

    #[cold]
    #[inline(never)]
    fn merge_firsts(&mut self, firsts: &[Option<Failure>; 6]) {
        let slots = self.0.get_or_insert_default();
        for (slot, first) in slots.iter_mut().zip(firsts) {
            if let Some((t, message)) = first {
                Self::keep(slot, *t, message);
            }
        }
    }

    fn keep(slot: &mut Option<Failure>, t: f64, message: &str) {
        let kept = slot.as_ref();
        if kept.is_none_or(|(time, m)| (t, message) < (*time, m.as_str())) {
            *slot = Some((t, message.to_string()));
        }
    }
}

/// An examination that could not decide (W224): the time of the
/// factorization, the part, what `unique::examine` found (the unknown is
/// numbered within the part) and the name of that unknown where it is not one
/// of the part (the current of a capacitance in the second solution at t =
/// 0+).
#[derive(Debug, Clone)]
pub(super) struct Doubt {
    pub time_s: f64,
    pub part: usize,
    pub found: crate::unique::Inconclusive,
    pub name: Option<String>,
}

impl Doubt {
    /// True when `self` comes before `other`: the earlier time, then the
    /// lower part, so that the first of a run does not depend on the threads
    /// that solved the parts.
    pub fn precedes(&self, other: &Doubt) -> bool {
        (self.time_s, self.part).partial_cmp(&(other.time_s, other.part))
            == Some(std::cmp::Ordering::Less)
    }
}

impl Counts {
    pub fn merge(&mut self, other: &Counts) {
        self.solves += other.solves;
        self.factorizations += other.factorizations;
        self.condition = self.condition.max(other.condition);
        self.regular_condition = self.regular_condition.max(other.regular_condition);
        self.iterations += other.iterations;
        self.max_iterations = self.max_iterations.max(other.max_iterations);
        self.overshoots += other.overshoots;
        self.unresolved += other.unresolved;
        self.peaks = (
            self.peaks.0.max(other.peaks.0),
            self.peaks.1.max(other.peaks.1),
        );
        self.passed_over.merge(&other.passed_over);
        self.inconclusive += other.inconclusive;
        if let Some(d) = &other.first_inconclusive {
            self.keep_first(d);
        }
    }

    /// Keeps `doubt` where it comes before the first one counted.
    fn keep_first(&mut self, doubt: &Doubt) {
        if self
            .first_inconclusive
            .as_ref()
            .is_none_or(|first| doubt.precedes(first))
        {
            self.first_inconclusive = Some(Box::new(doubt.clone()));
        }
    }

    /// Counts an examination that could not decide.
    pub fn doubted(&mut self, doubt: Doubt) {
        self.inconclusive += 1;
        self.keep_first(&doubt);
    }

    fn factorized(&mut self, factors: &Factors<f64>, regular: bool) {
        let condition = factors.condition_estimate();
        self.condition = self.condition.max(condition);
        if regular {
            self.regular_condition = self.regular_condition.max(condition);
        }
    }

    /// True when nothing was counted.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.solves == 0 && self.factorizations == 0 && self.overshoots == 0 && self.unresolved == 0
    }
}

/// Says that `x` is the solution with the operating points that the part has
/// now. `PartRun::move_operating_points` uses it up, whether they agree or
/// move, and only another solution gives a new one: a solution that failed
/// the check can not be checked a second time, against operating points that
/// have moved since. (By chance they can agree, and the row would be no
/// solution.) It does not borrow `x` or the elements: code that changes
/// either between the solution and its check has to see to it itself.
#[must_use]
pub(super) struct Solved(());

impl Solved {
    /// For the second solution at t = 0+, which has a system of its own: only
    /// `start.rs` can make a `SecondTaken`.
    pub fn by_second_solution(_: super::start::SecondTaken) -> Solved {
        Solved(())
    }
}

/// Says that every operating point of the part agreed with a `Solved` (or
/// that it has none). A stage ends with it or with an error.
#[must_use]
pub(super) struct Settled(());

/// Not every operating point agrees with the solution.
pub(super) struct Moved {
    /// One moved, ...
    pub any: bool,
    /// ... and changed the matrix.
    pub matrix: bool,
}

/// Which stages go on to the common search (`segments.rs`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Common {
    /// None: in the first attempt at t = 0+ the second solution follows.
    Never,
    /// Those with a doubtful operating point: in the probe of a start, whose
    /// failure is an answer (`Simulator::common_search`). Taking the doubtful
    /// segment instead could make the answer that of a wrong current.
    Doubtful,
    /// Also those whose iteration does not end.
    Always,
}

/// Why the solution of a part failed. Unknowns are numbered within the part.
#[derive(Debug, Clone)]
pub(super) enum PartError {
    Singular(usize),
    /// Rounding errors alone fix the solution (E208). Boxed: the error is
    /// returned by every stage, and stays as small as before.
    NotUnique(Box<NotUnique>),
    NonFinite(usize),
    NotConverged {
        components: Vec<String>,
        iterations: u64,
    },
}

/// E208 of a part (`PartError::NotUnique`).
#[derive(Clone, Debug)]
pub(super) struct NotUnique {
    pub unknown: usize,
    /// The name of `unknown` where it is not one of the part (the current of
    /// a capacitance in the second solution at t = 0+).
    pub name: Option<String>,
    pub condition: f64,
    /// The elements that wrote the entries of `crate::unique::NotUnique`.
    pub components: Vec<String>,
    pub cancelled: bool,
}

/// The refinement of the solutions of a part whose matrix `demand` examines;
/// `refine` asks for one (a floating island, the common search over the
/// segments). A part that t = 0+ solved by sums keeps its own in both cases.
fn steps(refine: Option<Steps>, demand: crate::unique::Demand) -> Option<Steps> {
    if demand == crate::unique::RESOLVED {
        Some(Steps::Settled)
    } else {
        refine
    }
}

/// Factorizes the matrix of a part for `alpha`; `boundary` holds the entries
/// of the links. With `examine`, the factors are also examined for the
/// uniqueness of the solution they give (`crate::unique`), and what an
/// examination that could not decide found is given with them. With `refine`
/// they keep their entries for the refinement of the solutions. The factors
/// are made in the vectors of `reuse` (`PartLu::spare`) when it is given.
pub(super) fn factor_part_reusing(
    part: &Part,
    elements: &[Box<dyn Element>],
    boundary: &[Entry],
    alpha: f64,
    examine: Option<crate::unique::Demand>,
    refine: Option<Steps>,
    reuse: Option<Factors<f64>>,
) -> Result<(Factors<f64>, Option<Box<crate::unique::Inconclusive>>), PartError> {
    let assemble = |m: &mut dyn Stamp| {
        for e in elements {
            e.stamp(alpha, m);
        }
        for &(row, col, value) in boundary {
            m.add(row, col, value);
        }
    };
    let mut doubt = None;
    let factors = if let Some(demand) = examine {
        part.solver.factor_unique_reusing(
            assemble,
            reuse,
            if part.guard.floated() {
                Some(Steps::Settled)
            } else {
                steps(refine.or(part.refine.then_some(Steps::Measured)), demand)
            },
            demand,
            &mut doubt,
        )
    } else {
        let factors = part.solver.factor(assemble);
        factors.map_err(FactorError::Singular).map(|mut f| {
            if let Some(steps) = refine {
                let mut t = crate::sparse::Triplets {
                    entries: Vec::new(),
                };
                assemble(&mut t);
                f.keep(t.entries, steps);
            }
            f
        })
    };
    factors
        .map(|f| (f, doubt))
        .map_err(|e| factor_error(e, elements, |_, e, m| e.stamp(alpha, m)))
}

/// A failed factorization of the matrix that `elements` write with `stamp`
/// as an error of the part.
#[cold]
pub(super) fn factor_error(
    error: FactorError,
    elements: &[Box<dyn Element>],
    stamp: impl Fn(usize, &dyn Element, &mut dyn Stamp),
) -> PartError {
    match error {
        FactorError::Singular(k) => PartError::Singular(k),
        FactorError::NotUnique(e) => {
            let element = std::cell::Cell::new(0);
            let mut writers = crate::unique::Writers::new(&e.positions, &element);
            for (k, el) in elements.iter().enumerate() {
                element.set(k);
                stamp(k, el.as_ref(), &mut writers);
            }
            PartError::NotUnique(Box::new(NotUnique {
                unknown: e.unknown,
                name: None,
                condition: e.condition,
                components: writers
                    .elements()
                    .into_iter()
                    .map(|k| elements[k].name().to_string())
                    .collect(),
                cancelled: e.cancelled,
            }))
        }
    }
}

/// A part with what the solution of its stages reads and writes. Nothing in
/// it belongs to another part.
pub(super) struct PartRun<'a> {
    pub part: &'a Part,
    /// The elements of the part.
    pub elements: &'a mut [Box<dyn Element>],
    pub lu: &'a mut PartLu,
    pub version: &'a mut u64,
    /// The entries of the links in the matrix of the part, for the stage
    /// coefficient of the stages to be solved.
    pub boundary: &'a [Entry],
    /// The stage coefficient of the regular stages.
    pub alpha_regular: f64,
    /// The ports of links in the part: the unknown within the part and the
    /// place of the port in the `port_b` given to `stage` (`Part::ports`,
    /// or the places of a buffer of the part's own).
    pub ports: &'a [(usize, usize)],
    /// The part among the parts of the circuit.
    pub index: usize,
    /// Whether every stage whose iteration does not end goes on to the common
    /// search (`segments.rs`): in the probe of a start, whose failure is an
    /// answer (`Simulator::common_search`), only one with an element in doubt.
    pub together: bool,
}

impl PartRun<'_> {
    /// Makes the factors for `alpha` those of the present states of the
    /// part, and the ones in use. `t` is the time of the stage, for W224.
    /// Once it failed in the steps of a part solved by sums, it always fails
    /// (`Failed::stays`).
    pub fn refresh(&mut self, alpha: f64, t: f64, counts: &mut Counts) -> Result<(), PartError> {
        if let Some(failed) = self.lu.failed.as_ref().filter(|f| f.stays) {
            return Err(failed.error.clone());
        }
        let other = alpha != self.alpha_regular;
        if !(self.lu).holds(other, alpha, *self.version, self.needs(alpha)) {
            let spare = self.lu.spare.take();
            let accepted = self.accept(alpha, spare, &mut counts.factorizations);
            if let Err(e) = &accepted {
                let stays = accept::ends(self.lu);
                self.lu.fail(e.clone(), *self.version, stays);
            }
            if let Ok(Accepted {
                factors: f, doubt, ..
            }) = &accepted
            {
                counts.factorized(f, !other);
                if !other {
                    self.lu.regular_condition =
                        self.lu.regular_condition.max(f.condition_estimate());
                }
                if let Some(found) = doubt {
                    counts.doubted(Doubt {
                        time_s: t,
                        part: self.index,
                        found: (**found).clone(),
                        name: None,
                    });
                }
            }
            let accepted = accepted?;
            self.lu.set(
                other,
                Slot {
                    alpha,
                    version: *self.version,
                    factors: accepted.factors,
                    refused: accepted.refused,
                    pass: accepted.pass,
                },
            );
        }
        self.lu.use_other = other;
        Ok(())
    }

    /// The right-hand side of `stage` and its solution with the factors in
    /// use. `port_b` holds the currents of the links at their ports. Always inline:
    /// a call is 3 % of the step of a small circuit without its output (#444).
    #[inline(always)]
    pub(super) fn solve(
        &self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
    ) -> Result<Solved, PartError> {
        b.fill(0.0);
        for &(unknown, port) in self.ports {
            b[unknown] += port_b[port];
        }
        let factors = self.lu.active()?;
        debug_assert!(
            accept::holds_in_use(
                &self.part.guard,
                self.lu,
                stage.alpha,
                *self.version,
                self.alpha_regular
            ),
            "t = {t:e}"
        );
        solve_and_check(factors, self.elements, stage, t, b, x)
            .map(Solved)
            .map_err(PartError::NonFinite)
    }

    /// Moves the operating points of the elements of the part to the solution
    /// `x` of `stage`, or finds that all agree with it.
    #[inline]
    pub(super) fn move_operating_points(
        &mut self,
        t: f64,
        stage: &Stage,
        x: &[f64],
        _solved: Solved,
    ) -> Result<Settled, Moved> {
        let (mut any_moved, mut matrix) = (false, false);
        let mut doubtful = false;
        for &i in &self.part.operating_points {
            match self.elements[i].update_operating_point(t, stage, x) {
                OperatingPoint::Consistent => {}
                OperatingPoint::RhsChanged => any_moved = true,
                OperatingPoint::MatrixChanged => {
                    matrix = true;
                    any_moved = true;
                }
                OperatingPoint::Doubtful => doubtful = true,
            }
        }
        if any_moved || doubtful {
            self.lu.doubted |= doubtful;
            Err(Moved {
                any: any_moved,
                matrix,
            })
        } else {
            Ok(Settled(()))
        }
    }

    /// `move_operating_points` for the last solution of the iteration, with
    /// the names of the elements that still moved.
    #[cold]
    #[inline(never)]
    pub(super) fn collect_not_converged(
        &mut self,
        t: f64,
        stage: &Stage,
        x: &[f64],
        _solved: Solved,
        iterations: u64,
    ) -> Result<Settled, PartError> {
        let mut components = Vec::new();
        for &i in &self.part.operating_points {
            let found = self.elements[i].update_operating_point(t, stage, x);
            self.lu.doubted |= found == OperatingPoint::Doubtful;
            if found != OperatingPoint::Consistent {
                components.push(self.elements[i].name().to_string());
            }
        }
        if components.is_empty() {
            return Ok(Settled(()));
        }
        Err(PartError::NotConverged {
            components,
            iterations,
        })
    }

    /// Solves `stage` at time `t` into `x`, again and again until the
    /// operating point of every element of the part agrees with the
    /// solution. When a stamp changed, the factors in use are replaced by
    /// those of the present operating points; when only right-hand sides
    /// changed, they are used again.
    #[inline(always)]
    pub fn stage(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        self.lu.doubted = false;
        let settled = if self.lu.trial {
            self.trial_stage(stage, t, port_b, b, x, counts)?
        } else {
            self.stage_with(self.common(), stage, t, port_b, b, x, counts)?
        };
        self.lu.doubted = false;
        Ok(settled)
    }

    /// The stages of this run that go on to the common search.
    pub(super) fn common(&self) -> Common {
        if self.together {
            Common::Always
        } else {
            Common::Doubtful
        }
    }

    /// `stage` in the trial of t = 0+ (`PartLu::trial`). A refused matrix on the way
    /// is enough for the sums: the operating points followed its solution, and on
    /// the steep side of a breakpoint rounding lets the next one agree. Where the
    /// sums give no solution either, that of the nodal equations stays.
    #[cold]
    #[inline(never)]
    fn trial_stage(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        let before = segments_of(self.elements);
        self.lu.by_sums = false;
        self.lu.met = self.lu.refused();
        let solved = self.stage_with(self.common(), stage, t, port_b, b, x, counts);
        if self.lu.met.take().is_none() {
            return solved;
        }
        let (after, nodal) = (segments_of(self.elements), x.to_vec());
        return_segments(self.elements, &before);
        // The factors are not those of the segments that the sums find: whoever
        // solves next asks for new ones.
        *self.version += 1;
        if self.look_by_sums(stage, t, port_b, x, counts) {
            self.lu.by_sums = true;
            return Ok(Settled(()));
        }
        return_segments(self.elements, &after);
        x.copy_from_slice(&nodal);
        solved
    }

    /// `stage` with the common search for the stages of `common`, and with
    /// `PartLu::doubted` as earlier attempts at the same stage left it. Most
    /// stages settle with their first solution: only that is inline.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub fn stage_with(
        &mut self,
        common: Common,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        let solved = self.solve(stage, t, port_b, b, x)?;
        if self.part.operating_points.is_empty() {
            return Ok(Settled(()));
        }
        match self.move_operating_points(t, stage, x, solved) {
            Ok(settled) => Ok(settled),
            Err(moved) => self.iterate(moved, common, stage, t, port_b, b, x, counts),
        }
    }

    /// The rest of `stage_with`, after a first solution with which not every
    /// operating point agreed.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn iterate(
        &mut self,
        mut moved: Moved,
        common: Common,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        b: &mut [f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> Result<Settled, PartError> {
        let mut iterations = 0;
        // Solutions that whole rounds leave out.
        let (mut left_out, mut rounds) = (0, Rounds::new());
        let settled = loop {
            if !moved.any {
                let unsettled = self.doubt(stage, x, iterations);
                if common == Common::Never {
                    return Err(unsettled);
                }
                let (settled, solutions) =
                    self.settle_together(unsettled, stage, t, port_b, b, x, counts)?;
                iterations += solutions;
                break settled;
            }
            iterations += 1;
            if moved.matrix {
                // The factors kept for the other stage coefficient are
                // those of the operating points before.
                *self.version += 1;
                self.refresh(stage.alpha, t, counts)?;
            }
            let solved = self.solve(stage, t, port_b, b, x)?;
            counts.solves += 1;
            let solutions = iterations + left_out;
            if solutions >= MAX_OPERATING_POINT_ITERATIONS {
                // The common search begins only where the run would stop here.
                let unsettled = match self.collect_not_converged(t, stage, x, solved, solutions) {
                    Ok(settled) => break settled,
                    Err(unsettled) => unsettled,
                };
                if common == Common::Always || common == Common::Doubtful && self.lu.doubted {
                    let (settled, solutions) =
                        self.settle_together(unsettled, stage, t, port_b, b, x, counts)?;
                    iterations += solutions;
                    break settled;
                }
                return Err(unsettled);
            }
            moved = match self.move_operating_points(t, stage, x, solved) {
                Ok(settled) => break settled,
                Err(moved) => moved,
            };
            if left_out == 0 {
                left_out = rounds.left_out(iterations, self.lu.doubted, x, || {
                    let search = |&i: &usize| Some(self.elements[i].segmented()?.search().clone());
                    self.part.operating_points.iter().map(search).collect()
                });
            }
        };
        counts.iterations += iterations;
        counts.max_iterations = counts.max_iterations.max(iterations + left_out);
        Ok(settled)
    }

    /// The solution of `stage` where the matrix of the part cannot be used: the
    /// equation of one node of every set of nodes that is weakly held is
    /// replaced by the sum of the equations of the set (`crate::sums`). For a
    /// look at the voltages alone, of which nothing is kept
    /// (`Simulator::volts_at_instant`): the factors of the part stay as they
    /// are, and the caller gives the segments back. False where the new matrix is
    /// not `unique::RESOLVED` either, or the operating points do not settle.
    #[cold]
    #[inline(never)]
    pub(super) fn look_by_sums(
        &mut self,
        stage: &Stage,
        t: f64,
        port_b: &[f64],
        x: &mut [f64],
        counts: &mut Counts,
    ) -> bool {
        let n = self.part.unknowns.len();
        for _ in 0..=MAX_OPERATING_POINT_ITERATIONS {
            let (mut terms, mut rhs) = (Vec::new(), Vec::new());
            for entry in self.boundary {
                sums::terms(std::slice::from_ref(entry), &mut terms);
            }
            let ports = self.ports.iter();
            rhs.extend(ports.map(|&(unknown, port)| (unknown, port_b[port])));
            let (mut own, mut own_b) = (Collect(Vec::new()), vec![0.0; n]);
            for e in self.elements.iter() {
                own.0.clear();
                e.stamp(stage.alpha, &mut own);
                sums::terms(&own.0, &mut terms);
                e.rhs(t, stage, &mut own_b);
                let written = own_b.iter_mut().enumerate().filter(|(_, v)| **v != 0.0);
                rhs.extend(written.map(|(k, v)| (k, std::mem::take(v))));
            }
            let sets = sums::weak_sets(&terms, &self.part.is_voltage);
            let (entries, b) = sums::system(&terms, &rhs, &sets, n);
            let assemble = |m: &mut dyn Stamp| {
                for &(row, col, value) in &entries {
                    m.add(row, col, value);
                }
            };
            counts.factorizations += 1;
            let sparse = matches!(self.part.solver, Solver::Sparse(_));
            let made = Solver::new(sparse, n, assemble).factor_unique_reusing(
                assemble,
                None,
                Some(Steps::Settled),
                crate::unique::RESOLVED,
                &mut None,
            );
            let Ok(factors) = made else {
                return false;
            };
            factors.solve(&b, x);
            factors.refine_kept(&b, &[], x);
            counts.solves += 1;
            if !x.iter().all(|v| v.is_finite()) {
                return false;
            }
            if self.move_operating_points(t, stage, x, Solved(())).is_ok() {
                return true;
            }
        }
        false
    }

    /// Updates the states of the elements of the part from the solution `x`
    /// of `stage`.
    #[inline]
    pub fn advance(&mut self, stage: &Stage, x: &[f64]) {
        for e in self.elements.iter_mut() {
            e.advance(stage, x);
        }
    }
}

/// A recorded or measured quantity that one part or one link computes, with
/// the place of its value in the staged values of a step.
pub(super) struct Owned {
    /// Its terms; unknowns and elements are numbered within the part. For a
    /// link, unknowns are those of the circuit and every current is one of
    /// the link.
    pub terms: Vec<Term>,
    pub staged: usize,
}

/// Where the outputs and the measured quantities of a step are computed
/// when the parts are solved on their own: a quantity is computed by the
/// part (or the link) whose elements carry its currents, right after its
/// solution and before its elements are advanced.
#[derive(Default)]
pub(super) struct Outputs {
    /// Per part and per link.
    pub of_parts: Vec<Vec<Owned>>,
    pub of_links: Vec<Vec<Owned>>,
    /// The destination of every staged value: an output column, or the
    /// number of output columns plus a measured quantity.
    pub destinations: Vec<usize>,
    /// The staged values of every part and of every link.
    pub staged_of_parts: Vec<Range<usize>>,
    pub staged_of_links: Vec<Range<usize>>,
    /// Quantities of node voltages of several parts: destination and terms.
    pub of_circuit: Vec<(usize, Vec<Term>)>,
}

impl Outputs {
    /// Assigns every quantity (`None`: not a combination of terms) to its
    /// owner. Every component keeps its currents within one part or one link.
    pub fn new(layout: &Layout, quantities: &[Option<&[Term]>]) -> Outputs {
        let parts = layout.parts.len();
        let mut of_parts: Vec<Vec<(usize, Vec<Term>)>> = vec![Vec::new(); parts];
        let mut of_links: Vec<Vec<(usize, Vec<Term>)>> = vec![Vec::new(); layout.links.len()];
        let mut of_circuit = Vec::new();
        for (destination, terms) in quantities.iter().enumerate() {
            let Some(terms) = terms else { continue };
            // The owners of its currents and the parts of its unknowns.
            let mut carriers: Vec<usize> = Vec::new();
            let mut homes: Vec<usize> = Vec::new();
            for term in terms.iter() {
                let (list, owner) = match *term {
                    Term::Unknown(i, _) => (&mut homes, layout.part_of_unknown[i] as usize),
                    Term::Current(e, _, _) => (&mut carriers, layout.home[e] as usize),
                };
                if !list.contains(&owner) {
                    list.push(owner);
                }
            }
            let quantity = (destination, terms.to_vec());
            match (carriers.as_slice(), homes.as_slice()) {
                ([], [p]) => of_parts[*p].push(quantity),
                ([], _) => of_circuit.push(quantity),
                ([p], homes) if *p < parts && homes.iter().all(|h| h == p) => {
                    of_parts[*p].push(quantity)
                }
                ([l], _) if *l >= parts => of_links[*l - parts].push(quantity),
                _ => unreachable!("every component keeps its currents in one part or link"),
            }
        }
        let mut out = Outputs {
            of_circuit,
            ..Outputs::default()
        };
        for (p, owned) in of_parts.into_iter().enumerate() {
            let part = &layout.parts[p];
            let first = out.destinations.len();
            let owned = owned
                .into_iter()
                .map(|(destination, terms)| {
                    out.destinations.push(destination);
                    let terms = terms
                        .into_iter()
                        .map(|t| match t {
                            Term::Unknown(i, c) => Term::Unknown(i - part.unknowns.start, c),
                            Term::Current(e, k, c) => Term::Current(e - part.elements.start, k, c),
                        })
                        .collect();
                    Owned {
                        terms,
                        staged: out.destinations.len() - 1 - first,
                    }
                })
                .collect();
            out.of_parts.push(owned);
            out.staged_of_parts.push(first..out.destinations.len());
        }
        for owned in of_links {
            let first = out.destinations.len();
            let owned = owned
                .into_iter()
                .map(|(destination, terms)| {
                    out.destinations.push(destination);
                    Owned {
                        terms,
                        staged: out.destinations.len() - 1 - first,
                    }
                })
                .collect();
            out.of_links.push(owned);
            out.staged_of_links.push(first..out.destinations.len());
        }
        out
    }
}

/// Evaluates `elements`' right-hand sides (added onto `b`), solves `lu`, and
/// returns the index of any non-finite entry in `x`.
#[inline(always)]
pub(super) fn solve_and_check(
    lu: &Factors<f64>,
    elements: &[Box<dyn Element>],
    stage: &Stage,
    t: f64,
    b: &mut [f64],
    x: &mut [f64],
) -> Result<(), usize> {
    // The one question whether the part refines its solutions, for the whole
    // solution: nothing of it is left in the way of the other parts.
    if lu.keeps() {
        solve_and_refine(lu, elements, stage, t, b, x);
    } else {
        for e in elements {
            e.rhs(t, stage, b);
        }
        lu.solve(b, x);
    }
    match x.iter().position(|v| !v.is_finite()) {
        Some(k) => Err(k),
        None => Ok(()),
    }
}

/// The solution of `solve_and_check` for factors that keep their entries. For
/// a part that t = 0+ solved by sums (`PartLu::summed`) and for one that floats
/// or did (`accept.rs`) the refinement starts from a right-hand side that keeps
/// its rounding.
#[inline(never)]
fn solve_and_refine(
    lu: &Factors<f64>,
    elements: &[Box<dyn Element>],
    stage: &Stage,
    t: f64,
    b: &mut [f64],
    x: &mut [f64],
) {
    if !lu.settles() {
        for e in elements {
            e.rhs(t, stage, b);
        }
        lu.solve(b, x);
        return lu.refine_kept(b, &[], x);
    }
    thread_local! {
        static ROUNDINGS: std::cell::Cell<Vec<f64>> = const { std::cell::Cell::new(Vec::new()) };
    }
    let mut roundings = ROUNDINGS.take();
    roundings.clear();
    roundings.resize(b.len(), 0.0);
    let mut rhs = Keeping::new(b, &mut roundings);
    for e in elements {
        e.rhs_keeping(t, stage, &mut rhs);
    }
    crate::charge::put(lu.charges(), b, &mut roundings);
    lu.solve(b, x);
    lu.refine_kept(b, &roundings, x);
    ROUNDINGS.set(roundings);
}

/// Value of a linear combination of unknowns and element currents.
#[inline(always)]
pub(super) fn eval_terms(terms: &[Term], x: &[f64], current: impl Fn(usize, usize) -> f64) -> f64 {
    terms
        .iter()
        .map(|term| match *term {
            Term::Unknown(i, c) => c * x[i],
            Term::Current(e, k, c) => c * current(e, k),
        })
        .sum()
}

/// Largest node voltage and largest branch/conduction current of `x`.
#[inline(always)]
pub(super) fn peak_magnitudes(
    voltages: &[usize],
    currents: &[usize],
    two_state: &[usize],
    x: &[f64],
    conduction: impl Fn(usize) -> f64,
) -> (f64, f64) {
    let largest = |v: &[usize]| v.iter().fold(0.0_f64, |a, &i| a.max(x[i].abs()));
    let mut current = largest(currents);
    for &e in two_state {
        current = current.max(conduction(e).abs());
    }
    (largest(voltages), current)
}

/// The unknowns and elements of a part whose magnitudes set the thresholds
/// of the diode states, numbered within the part.
#[derive(Default)]
pub(super) struct Magnitudes {
    pub voltages: Vec<usize>,
    pub currents: Vec<usize>,
    pub two_state: Vec<usize>,
}

/// What the parts of a step that is solved without a switching action share:
/// they only read it.
pub(super) struct Plain<'a> {
    pub stages: &'a [Stage],
    /// The time of every stage.
    pub times: [f64; 2],
    /// The currents of the links at their ports for every stage.
    pub port_b: [&'a [f64]; 2],
    pub boundary: &'a [Vec<Entry>],
    pub alpha_regular: f64,
    /// `PartRun::together`.
    pub together: bool,
    pub outputs: &'a Outputs,
    /// For the largest voltage and current of the solutions: the unknowns
    /// and elements to look at in every part. `None` in a circuit without
    /// diodes.
    pub magnitudes: Option<&'a [Magnitudes]>,
}

/// Some parts that follow each other, with everything their step writes.
/// The groups of a step share no memory that any of them writes.
pub(super) struct PartGroup<'a> {
    pub first_part: usize,
    pub parts: &'a [Part],
    pub elements: &'a mut [Box<dyn Element>],
    pub lu: &'a mut [PartLu],
    pub versions: &'a mut [Version],
    /// Right-hand side, solution of the first of two stages and solution of
    /// the last stage, over the unknowns of the group.
    pub b: &'a mut [f64],
    pub x_first: &'a mut [f64],
    pub x: &'a mut [f64],
    pub staged: &'a mut [f64],
    /// Per-part end-of-step `(voltage, current)` peaks when tracked per part
    /// (divided runs with diodes); empty otherwise.
    pub part_peaks: &'a mut [(f64, f64)],
    pub counts: Counts,
    /// The part that failed, why, and the time of the stage.
    pub error: Option<(usize, PartError, f64)>,
}

impl PartGroup<'_> {
    /// Solves every stage of the step for every part of the group, and
    /// advances its elements. Stops at the first part that fails.
    pub fn run(&mut self, s: &Plain) {
        let Some(first) = self.parts.first() else {
            return;
        };
        let (first_element, first_unknown) = (first.elements.start, first.unknowns.start);
        let first_staged = s.outputs.staged_of_parts[self.first_part].start;
        let count = s.stages.len();
        for (idx, part) in self.parts.iter().enumerate() {
            let p = self.first_part + idx;
            let unknowns = part.unknowns.start - first_unknown..part.unknowns.end - first_unknown;
            let mut run = PartRun {
                part,
                elements: &mut self.elements
                    [part.elements.start - first_element..part.elements.end - first_element],
                lu: &mut self.lu[idx],
                version: &mut self.versions[idx].0,
                boundary: &s.boundary[p],
                alpha_regular: s.alpha_regular,
                ports: &part.ports,
                index: p,
                together: s.together,
            };
            let b = &mut self.b[unknowns.clone()];
            for (k, stage) in s.stages.iter().enumerate() {
                let last = k + 1 == count;
                let x = if last {
                    &mut self.x[unknowns.clone()]
                } else {
                    &mut self.x_first[unknowns.clone()]
                };
                let t = s.times[k];
                if let Err(e) = run.stage(stage, t, s.port_b[k], b, x, &mut self.counts) {
                    self.error = Some((p, e, t));
                    return;
                }
                if last {
                    let staged = &s.outputs.staged_of_parts[p];
                    let staged =
                        &mut self.staged[staged.start - first_staged..staged.end - first_staged];
                    for owned in &s.outputs.of_parts[p] {
                        staged[owned.staged] = eval_terms(&owned.terms, x, |e, k| {
                            run.elements[e].current(k, t, stage, x)
                        });
                    }
                    if let Some(magnitudes) = s.magnitudes {
                        let m = &magnitudes[p];
                        let (v, i) =
                            peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
                                run.elements[e].conduction_current(x)
                            });
                        let peaks = &mut self.counts.peaks;
                        *peaks = (peaks.0.max(v), peaks.1.max(i));
                        if let Some(slot) = self.part_peaks.get_mut(idx) {
                            *slot = (v, i);
                        }
                    }
                }
                run.advance(stage, x);
            }
        }
    }
}

/// What the links of a step read after its parts are solved.
pub(super) struct AfterParts<'a> {
    pub stages: &'a [Stage],
    /// The time of every stage of this step and of the next one.
    pub times: [f64; 2],
    pub next_times: [f64; 2],
    /// The solutions of the stages over the unknowns of the circuit.
    pub x: [&'a [f64]; 2],
    pub outputs: &'a Outputs,
}

/// Some links that follow each other, with everything their step writes.
pub(super) struct LinkGroup<'a> {
    pub first_link: usize,
    pub links: &'a [Link],
    /// The elements of the links of the group.
    pub elements: &'a mut [Box<dyn Element>],
    /// The voltages at the ports of the group, and for every stage of the
    /// next step the currents there.
    pub port_x: &'a mut [f64],
    pub port_b: [&'a mut [f64]; 2],
    pub staged: &'a mut [f64],
}

impl LinkGroup<'_> {
    /// Advances every link of the group over the stages of the step, and
    /// writes the currents at its ports for the stages of the next step,
    /// which follow from the solutions up to the end of this one.
    pub fn run(&mut self, s: &AfterParts) {
        let Some(first) = self.links.first() else {
            return;
        };
        let first_port = first.buffer.start;
        let first_staged = s.outputs.staged_of_links[self.first_link].start;
        let count = s.stages.len();
        for (i, link) in self.links.iter().enumerate() {
            let l = self.first_link + i;
            let element = &mut self.elements[i];
            let ports = link.buffer.start - first_port..link.buffer.end - first_port;
            let x = &mut self.port_x[ports.clone()];
            for (k, stage) in s.stages.iter().enumerate() {
                for (v, &unknown) in x.iter_mut().zip(&link.ports) {
                    *v = s.x[k][unknown];
                }
                if k + 1 == count {
                    let staged = &s.outputs.staged_of_links[l];
                    let staged =
                        &mut self.staged[staged.start - first_staged..staged.end - first_staged];
                    for owned in &s.outputs.of_links[l] {
                        staged[owned.staged] = eval_terms(&owned.terms, s.x[k], |_, n| {
                            element.current(n, s.times[k], stage, x)
                        });
                    }
                }
                element.advance(stage, x);
            }
            for (k, stage) in s.stages.iter().enumerate() {
                let b = &mut self.port_b[k][ports.clone()];
                b.fill(0.0);
                element.rhs(s.next_times[k], stage, b);
            }
        }
    }
}

/// Divides items with the given weights into at most `groups` groups of
/// items that follow each other, of about the same weight: the first item of
/// every group, and the number of items at the end.
pub(super) fn balanced(weights: impl Iterator<Item = usize>, groups: usize) -> Vec<usize> {
    let weights: Vec<usize> = weights.map(|w| w.max(1)).collect();
    let total: usize = weights.iter().sum();
    let groups = groups.clamp(1, weights.len().max(1));
    let mut bounds = vec![0];
    let mut sum = 0;
    for (i, w) in weights.iter().enumerate() {
        // A group starts where the weight before it has reached the share
        // of the groups before it.
        if i > 0 && bounds.len() < groups && sum * groups >= bounds.len() * total {
            bounds.push(i);
        }
        sum += w;
    }
    bounds.push(weights.len());
    bounds
}

/// The work of a step in a part, in the unit of `THREAD_WORK`: its unknowns
/// and its elements.
pub(super) fn work(part: &Part) -> usize {
    part.unknowns.len() + part.elements.len()
}

/// The work of a step (`work` over all parts) that every thread must have
/// for a further thread to gain: below it, handing the parts to the threads
/// and waiting for them costs more than it saves (docs/performance.md).
pub(super) const THREAD_WORK: usize = 100;

#[cfg(test)]
mod tests {
    use super::{balanced, steps, Collect, Lu, PartError, PassedOver, WentOn};
    use crate::linalg::Steps;
    use crate::sim::{RunStats, SimError, Simulator};

    #[test]
    fn the_first_solution_passed_over_does_not_depend_on_the_order() {
        let found = [(2.0, "a"), (1.0, "c"), (1.0, "b"), (3.0, "a")];
        for order in [[0, 1, 2, 3], [3, 2, 1, 0], [2, 0, 3, 1]] {
            let (mut one, mut other) = (PassedOver::default(), PassedOver::default());
            assert_eq!(one.message(WentOn::Stay), None);
            for (k, at) in order.into_iter().enumerate() {
                let to = if k < 2 { &mut one } else { &mut other };
                to.add(WentOn::Stay, found[at].0, found[at].1);
            }
            one.merge(&other);
            assert_eq!(one.message(WentOn::Stay), Some("b"), "{order:?}");
            assert_eq!(one.message(WentOn::Unknown), None);
        }
    }
    use crate::unique::{RESOLVED, UNIQUE};

    /// Two parts at the ends of a line. In each, two gaps between nodes at 1000 V
    /// and 960 V beside 1e13 ohm to gnd, 0.01 V beyond their sparkover voltage, and
    /// two sources whose matrix is not symmetric, one of them read at the line. The threshold is measured on solutions with known errors:
    /// it is the largest error of the voltage of a gap, whatever that of the
    /// potentials, relative to the larger potential of its terminals.
    #[test]
    fn the_threshold_is_the_largest_measured_error_of_the_voltages_that_it_holds() {
        let curve = r#""characteristic": {"type": "table", "symmetric": true,
            "voltage_v": [10.0, 20.0], "current_a": [1.0, 2.0]}, "sparkover_voltage_v": 39.99"#;
        let part = |k: usize| {
            let gap = |name: &str, from: &str, to: &str| {
                format!(
                    r#"{{"type": "nonlinear_resistor", "name": "{name}{k}", "nodes": ["{from}{k}", "{to}{k}"], {curve}}},"#
                )
            };
            // The second gap lies the other way round, between nodes of its own.
            [gap("G", "a", "c"), gap("H", "c", "d")].concat()
                + &format!(
                    r#"{{"type": "resistor", "name": "Ra{k}", "nodes": ["a{k}", "c{k}"], "resistance_ohm": 10.0}},
                    {{"type": "resistor", "name": "Rd{k}", "nodes": ["d{k}", "c{k}"], "resistance_ohm": 20.0}},
                    {{"type": "resistor", "name": "Rc{k}", "nodes": ["c{k}", "gnd"], "resistance_ohm": 1e13}},
                    {{"type": "resistor", "name": "Rt{k}", "nodes": ["c{k}", "gnd"], "resistance_ohm": 1e9}},
                    {{"type": "vccs", "name": "Gt{k}", "control": ["c{k}", "gnd"], "output": ["c{k}", "gnd"], "transconductance_s": -1e-9}},
                    {{"type": "vcvs", "name": "K{k}", "control": ["a{k}", "c{k}"], "output": ["e{k}", "m{k}"], "gain_v_per_v": 3.0}},
                    {{"type": "vcvs", "name": "N{k}", "control": ["l{k}", "gnd"], "output": ["m{k}", "c{k}"], "gain_v_per_v": 3.0}},
                    {{"type": "resistor", "name": "Re{k}", "nodes": ["e{k}", "d{k}"], "resistance_ohm": 15.0}},
                    {{"type": "resistor", "name": "Rl{k}", "nodes": ["l{k}", "a{k}"], "resistance_ohm": 1e13}},
                    {{"type": "resistor", "name": "Rg{k}", "nodes": ["l{k}", "gnd"], "resistance_ohm": 1e3}},"#
                )
        };
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.24",
            "simulation": {{"time_step_s": 1e-5, "end_time_s": 1e-4, "partitioning": "every_line"}},
            "components": [{} {}
                {{"type": "bergeron_line", "name": "LN", "nodes": [["l1"], ["l2"]], "length_km": 60.0,
                    "per_km": {{"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                        "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}}}],
            "outputs": [{{"type": "node_voltage", "node": "a1"}}]}}"#,
            part(1),
            part(2)
        );
        let model = openkeito_model::load_str(&text).unwrap().model.into_model();
        let mut sim = Simulator::from_model(&model).unwrap();
        assert_eq!(sim.layout.parts.len(), 2);
        let node = |sim: &Simulator, gap: &str| {
            let e = (sim.elements.iter().position(|e| e.name() == gap)).unwrap();
            let p = &sim.layout.parts[sim.layout.part_of(e).unwrap()];
            let (a, b) = sim.elements[e].terminals().unwrap();
            let at = |n: Option<usize>| p.unknowns.start + n.unwrap();
            (at(a), at(b))
        };
        let end = |sim: &Simulator, k: usize| {
            let part = &sim.layout.parts[k - 1];
            part.unknowns.start + part.ports[0].0
        };
        sim.alpha_regular = 1e5;
        sim.boundary_regular = sim.layout.boundary(&sim.elements, 1e5);
        for alpha in [1e5, 4e5] {
            let mut lu = Lu::new(2);
            sim.refresh(&mut lu, alpha, 0.0, &mut RunStats::default())
                .unwrap();
            let estimate = lu.condition_estimate();
            assert!(estimate > 1e10, "{estimate:e}");
            // 40 V at every gap, and the right-hand side of it.
            let mut right = vec![0.0; sim.unknowns()];
            for k in 1..=2 {
                let (a, c) = node(&sim, &format!("G{k}"));
                let (_, d) = node(&sim, &format!("H{k}"));
                (right[a], right[c], right[d]) = (1000.0, 960.0, 1000.0);
                // The end of the line, which the source reads.
                right[end(&sim, k)] = 100.0;
            }
            let mut b = vec![0.0; right.len()];
            let boundary = sim.layout.boundary(&sim.elements, alpha);
            assert!(boundary.iter().all(|b| !b.is_empty()));
            for (part, boundary) in sim.layout.parts.iter().zip(&boundary) {
                let mut own = Collect(boundary.clone());
                for e in &sim.elements[part.elements.clone()] {
                    e.stamp(alpha, &mut own);
                }
                let (zero, x) = (
                    vec![0.0; part.unknowns.len()],
                    &right[part.unknowns.clone()],
                );
                let (r, _) = crate::linalg::residual_and_terms(&own.0, &zero, x);
                for (b, r) in b[part.unknowns.clone()].iter_mut().zip(r) {
                    *b = -r;
                }
            }
            // The errors of a, c and d of the two parts.
            for (errors, worst) in [
                ([[0.0; 3]; 2], 0.0),
                ([[0.1, 0.0, 0.0], [0.0; 3]], 0.1),
                ([[0.0, -0.1, 0.0], [0.02, 0.0, 0.0]], 0.1),
                ([[0.02, 0.0, 0.0], [0.0, 0.0, 0.1]], 0.1),
                ([[0.03, 0.0, 0.1], [0.0; 3]], 0.1),
                // A common error of the potentials is none of the voltage.
                ([[0.3; 3], [0.1, 0.1, 0.12]], 0.02),
            ] {
                let mut x = right.clone();
                for (k, [a, c, d]) in errors.into_iter().enumerate() {
                    let (na, nc) = node(&sim, &format!("G{}", k + 1));
                    let (_, nd) = node(&sim, &format!("H{}", k + 1));
                    (x[na], x[nc], x[nd]) = (x[na] + a, x[nc] + c, x[nd] + d);
                }
                let found = sim.tolerance(&x, &b, &lu).rounding * 1000.0;
                // At least the rounding of the 40 V.
                assert!(found >= 4.0 * f64::EPSILON * 40.0, "{errors:?} {found:e}");
                assert!(
                    (found - worst).abs() < 1e-3 * worst + 1e-9,
                    "{alpha:e} {errors:?} {found:e}"
                );
            }
        }
    }

    /// The same where a sum takes the place of a node equation (`charge.rs`): a gap
    /// of 40 V between a and c, which 1e5 S join and only 1 fF hold to gnd. With the
    /// residual of the node equations in place of that of the sum, the rounding
    /// came out as something else.
    #[test]
    fn the_rounding_of_a_solution_with_a_sum_is_measured_with_the_sum() {
        for solver in ["dense", "sparse"] {
            let text = format!(
                r#"{{"format": "openkeito-model", "version": "0.24",
                "simulation": {{"time_step_s": 1e-5, "end_time_s": 1e-4, "linear_solver": "{solver}"}},
                "components": [
                    {{"type": "nonlinear_resistor", "name": "G", "nodes": ["a", "c"],
                        "sparkover_voltage_v": 39.99, "characteristic": {{"type": "table",
                        "symmetric": true, "voltage_v": [10.0, 20.0], "current_a": [1.0, 2.0]}}}},
                    {{"type": "resistor", "name": "Ra", "nodes": ["a", "d"], "resistance_ohm": 10.0}},
                    {{"type": "resistor", "name": "Rd", "nodes": ["d", "c"], "resistance_ohm": 1e-5}},
                    {{"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 1e-15}},
                    {{"type": "capacitor", "name": "Cc", "nodes": ["c", "gnd"], "capacitance_f": 1e-15}}],
                "outputs": [{{"type": "node_voltage", "node": "a"}}]}}"#
            );
            let model = openkeito_model::load_str(&text).unwrap().model.into_model();
            let mut sim = Simulator::from_model(&model).unwrap();
            sim.alpha_regular = 1e5;
            sim.boundary_regular = sim.layout.boundary(&sim.elements, 1e5);
            let mut lu = Lu::new(1);
            sim.refresh(&mut lu, 1e5, 0.0, &mut RunStats::default())
                .unwrap();
            let of = lu.parts[0].of_solution().unwrap();
            let sums = of.0.charges();
            assert_eq!(sums.len(), 1, "{solver}");
            let gap = sim.elements.iter().position(|e| e.name() == "G").unwrap();
            let (a, c) = sim.elements[gap].terminals().unwrap();
            let (a, c) = (a.unwrap(), c.unwrap());
            let mut right = vec![960.0; sim.unknowns()];
            right[a] = 1000.0;
            // The right-hand side of the node equations, and of their sum.
            let mut own = Collect(Vec::new());
            for e in &sim.elements {
                e.stamp(1e5, &mut own);
            }
            let zero = vec![0.0; right.len()];
            let (r, _) = crate::linalg::residual_and_terms(&own.0, &zero, &right);
            let mut b: Vec<f64> = r.iter().map(|r| -r).collect();
            b[sums[0].row] = sums[0].members.iter().map(|&m| -r[m]).sum();
            // An error of a alone, of c alone, and one of the common potential.
            for (errors, voltage) in [((0.1, 0.0), 0.1), ((0.0, 0.1), 0.1), ((0.3, 0.3), 0.0)] {
                let mut x = right.clone();
                if errors.0 == errors.1 {
                    x.iter_mut().for_each(|x| *x += errors.0);
                } else {
                    (x[a], x[c]) = (x[a] + errors.0, x[c] + errors.1);
                }
                let found = super::measured_rounding(of, &sim.elements, &[], &b, &x, &[gap]) * 1e3;
                assert!(
                    (found - voltage).abs() < 1e-3 * voltage + 1e-6,
                    "{solver} {errors:?}: {found:e}"
                );
            }
        }
    }

    /// The common search over the segments asks for a refinement of its own;
    /// a part solved by sums keeps the longer one meanwhile.
    #[test]
    fn a_part_solved_by_sums_keeps_its_refinement_in_the_common_search() {
        for refine in [None, Some(Steps::Measured), Some(Steps::Searched)] {
            assert_eq!(steps(refine, RESOLVED), Some(Steps::Settled));
            assert_eq!(steps(refine, UNIQUE), refine);
        }
    }

    /// A matrix that the steps of a part solved by sums refuse ends the run, even
    /// where the caller drops the error and asks for another matrix: the
    /// condition is about alpha L / Rm, 1e8 in the steps and 1e14 with a trial
    /// step a million times shorter, between the two limits.
    #[test]
    fn a_refused_matrix_of_a_part_solved_by_sums_is_not_passed_over() {
        let text = r#"{"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-4},
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "inductor", "name": "La", "nodes": ["s", "x"], "inductance_h": 1e-3},
                {"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-6},
                {"type": "inductor", "name": "Lb", "nodes": ["y", "gnd"], "inductance_h": 1e-3}],
            "outputs": [{"type": "node_voltage", "node": "x"}]}"#;
        let model = openkeito_model::load_str(text).unwrap().model.into_model();
        for summed in [false, true] {
            let mut sim = Simulator::from_model(&model).unwrap();
            sim.alpha_regular = 1e5;
            sim.boundary_regular = sim.layout.boundary(&sim.elements, 1e5);
            let mut lu = Lu::new(1);
            lu.parts[0].summed = summed;
            let mut stats = RunStats::default();
            let mut refused = |alpha: f64, t: f64| {
                let e = sim.refresh(&mut lu, alpha, t, &mut stats).err()?;
                Some(e.to_diagnostic().message)
            };
            assert_eq!(refused(1e5, 0.0), None);
            let trial = refused(1e11, 1e-5);
            assert_eq!(trial.is_some(), summed);
            // The first matrix again, whose factors are still there.
            assert_eq!(refused(1e5, 1e-5), trial);
            assert!(trial.is_none_or(|e| e.contains("limit 1.0e12")));
            // Beyond the limit of every part, a part without sums goes on after
            // a trial that failed, as it always did.
            assert!(refused(1e13, 1e-5).is_some());
            assert_eq!(refused(1e5, 1e-5).is_some(), summed);
            // In the trial of a start it is the answer also with an element in
            // doubt; without the sums the doubt asks for half steps, and without
            // a doubt the stage keeps its own error.
            let own = || SimError::NonFinite {
                time_s: 1e-5,
                unknown: "own".into(),
            };
            let failed = |lu: &Lu| sim.ratio_of_failure(0, &lu.parts[0], own(), 1e-5);
            let without = failed(&lu).unwrap_err().to_diagnostic().message;
            assert_eq!(without.contains("own"), !summed, "{without}");
            lu.parts[0].doubted = true;
            match failed(&lu) {
                Ok(ratio) => assert!(!summed && ratio == f64::INFINITY),
                Err(e) => assert!(summed && e.to_diagnostic().code == "E208"),
            }
            // Nor has a part solved by sums factors left for the same states.
            assert_eq!(lu.parts[0].active().is_err(), summed);
            // A stage that does not settle afterwards does not take the refusal
            // back.
            let unsettled = PartError::NotConverged {
                components: Vec::new(),
                iterations: 0,
            };
            lu.parts[0].fail(unsettled, sim.versions[0].0, false);
            let again = sim.refresh(&mut lu, 1e5, 2e-5, &mut stats);
            assert_eq!(again.is_err(), summed);
        }
    }

    /// The short parts of a step (`overshoot.rs`) ask for a matrix again with the
    /// coefficient of a longer part, and take back that the first one ends the run.
    /// They do not where a trial step of a gap was refused and passed over.
    #[test]
    fn only_who_asked_for_a_refused_matrix_takes_the_end_of_the_run_back() {
        let text = r#"{"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-4},
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "inductor", "name": "La", "nodes": ["s", "x"], "inductance_h": 1e-3},
                {"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-6},
                {"type": "inductor", "name": "Lb", "nodes": ["y", "gnd"], "inductance_h": 1e-3}],
            "outputs": [{"type": "node_voltage", "node": "x"}]}"#;
        let model = openkeito_model::load_str(text).unwrap().model.into_model();
        let mut sim = Simulator::from_model(&model).unwrap();
        sim.alpha_regular = 1e5;
        sim.boundary_regular = sim.layout.boundary(&sim.elements, 1e5);
        let mut lu = Lu::new(1);
        lu.parts[0].summed = true;
        let mut stats = RunStats::default();
        let mut passes = |lu: &mut Lu, alpha: f64| sim.refresh(lu, alpha, 0.0, &mut stats).is_ok();
        assert!(lu.forget_refusals() && passes(&mut lu, 1e5));
        assert!(!passes(&mut lu, 1e11) && !passes(&mut lu, 1e5));
        assert!(lu.forget_refusals());
        // There are no factors left, and the next matrix is examined as the first.
        assert!(lu.parts[0].active().is_err());
        assert!(passes(&mut lu, 1e5) && !passes(&mut lu, 1e11));
        lu.pass_over();
        assert!(!lu.forget_refusals() && !passes(&mut lu, 1e5));
    }

    /// After a matrix that could not be used, no solution gets the factors of
    /// states before, whoever drops the error and whichever factors were in use.
    /// Those of the same states stay, and a matrix that can be used ends it.
    #[test]
    fn factors_of_states_before_a_failed_matrix_are_dropped() {
        let text = r#"{"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-4},
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "inductor", "name": "La", "nodes": ["s", "x"], "inductance_h": 1e-3},
                {"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-6},
                {"type": "inductor", "name": "Lb", "nodes": ["y", "gnd"], "inductance_h": 1e-3}],
            "outputs": [{"type": "node_voltage", "node": "x"}]}"#;
        let model = openkeito_model::load_str(text).unwrap().model.into_model();
        // The coefficient of the regular stages and another one; that of a trial
        // step whose matrix is beyond the limit of every part.
        let (regular, other, trial) = (1e5, 1e6, 1e13);
        for in_use in [regular, other] {
            let mut sim = Simulator::from_model(&model).unwrap();
            sim.alpha_regular = regular;
            sim.boundary_regular = sim.layout.boundary(&sim.elements, regular);
            let mut lu = Lu::new(1);
            let mut stats = RunStats::default();
            sim.refresh(&mut lu, regular, 0.0, &mut stats).unwrap();
            sim.refresh(&mut lu, in_use, 0.0, &mut stats).unwrap();
            // The same states: the factors in use still hold.
            sim.refresh(&mut lu, trial, 0.0, &mut stats).unwrap_err();
            assert!(lu.parts[0].active().is_ok());
            // Other states: both are of the states before.
            sim.versions[0].0 += 1;
            sim.refresh(&mut lu, trial, 0.0, &mut stats).unwrap_err();
            let kept = lu.parts[0].active().err();
            assert!(matches!(kept, Some(PartError::NotUnique(_))), "{kept:?}");
            assert_eq!(lu.condition_estimate(), 1.0);
            assert!(lu.parts[0].regular.is_none() && lu.parts[0].other.is_none());
            sim.refresh(&mut lu, in_use, 0.0, &mut stats).unwrap();
            assert!(lu.parts[0].active().is_ok());
        }
    }

    /// Six buses joined into a ring by Bergeron lines, a source on bus 0, a
    /// load on every bus and a fault on bus 3.
    fn ring(method: &str) -> openkeito_model::Model {
        let mut c = vec![
            r#"{"type": "three_phase_source", "name": "G", "bus": "b0", "line_voltage_rms_v": 66e3,
            "frequency_hz": 50.0, "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.016,
            "r0_ohm": 1.0, "l0_h": 0.048}}"#
                .to_string(),
            r#"{"type": "fault", "name": "F1", "bus": "b3", "phases": ["a", "b"], "ground": true,
            "start_time_s": 1.5e-3, "clear_time_s": 4e-3}"#
                .to_string(),
        ];
        for k in 0..6 {
            let next = (k + 1) % 6;
            c.push(format!(
                r#"{{"type": "bergeron_line", "name": "L{k}", "buses": ["b{k}", "b{next}"], "length_km": 10.0,
                "per_km": {{"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}}}"#
            ));
            c.push(format!(
                r#"{{"type": "coupled_rl", "name": "LD{k}", "buses": ["b{k}", "gnd"],
                "impedance": {{"type": "sequence", "r1_ohm": 400.0, "l1_h": 0.4, "r0_ohm": 400.0, "l0_h": 0.4}}}}"#
            ));
        }
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.5",
            "simulation": {{"time_step_s": 1e-5, "end_time_s": 0.01, "method": "{method}",
                            "initialization": "steady_state", "partitioning": "every_line"}},
            "components": [{}],
            "outputs": [{{"type": "bus_voltage", "bus": "b3"}}, {{"type": "branch_current", "component": "L2"}},
                        {{"type": "branch_voltage", "component": "L4"}}, {{"type": "branch_current", "component": "LD5"}},
                        {{"type": "branch_current", "component": "F1"}}]}}"#,
            c.join(",\n")
        );
        openkeito_model::load_str(&text).unwrap().model.into_model()
    }

    fn rows(sim: Simulator) -> (Vec<Vec<u64>>, u64, u64) {
        let mut rows = Vec::new();
        let stats = sim
            .run(|_, row| {
                rows.push(row.iter().map(|v| v.to_bits()).collect());
                Ok(())
            })
            .unwrap();
        assert_eq!(stats.parts, 6);
        (rows, stats.solves, stats.factorizations)
    }

    #[test]
    fn the_parts_on_their_own_give_what_the_stages_over_the_circuit_give() {
        // A step without an action is solved part by part, all stages of a
        // part at once (`plain_step`); a step with one, stage by stage over
        // the circuit (`attempt`). Both are the same arithmetic in another
        // order of the parts: the same rows to the last bit, also when every
        // step is solved the second way.
        for method in ["2s-dirk", "trapezoidal"] {
            let model = ring(method);
            let plain = rows(Simulator::from_model(&model).unwrap());
            let staged = rows(Simulator::from_model(&model).unwrap().without_plain_steps());
            assert!(plain == staged, "{method}");
        }
    }

    #[test]
    fn groups_follow_each_other_and_have_about_the_same_weight() {
        assert_eq!(balanced([1, 1, 1, 1].into_iter(), 2), [0, 2, 4]);
        assert_eq!(balanced([1, 1, 1, 1].into_iter(), 1), [0, 4]);
        // Not more groups than items.
        assert_eq!(balanced([5, 5].into_iter(), 8), [0, 1, 2]);
        // A heavy item is a group of its own.
        assert_eq!(balanced([10, 1, 1, 1, 1].into_iter(), 2), [0, 1, 5]);
        assert_eq!(balanced(std::iter::empty(), 3), [0, 0]);
        // Every item is in one group, whatever the weights.
        for groups in 1..9 {
            let bounds = balanced((0..37).map(|i| i * i % 11), groups);
            assert_eq!((bounds[0], bounds[bounds.len() - 1]), (0, 37));
            assert!(bounds.windows(2).all(|b| b[0] < b[1]));
            assert!(bounds.len() - 1 <= groups);
        }
    }
}
