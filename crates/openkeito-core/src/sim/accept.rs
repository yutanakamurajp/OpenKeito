//! The one gate for the matrices of the stages (#310).
//!
//! Every matrix of a stage, at t = 0+ or later, with a regular coefficient,
//! that of half steps or that of a part of a step, becomes factors in
//! `PartRun::accept` alone: a `Slot` needs a `Pass`, and only this module
//! makes one. Two promises hold there, whatever asked for the matrix:
//!
//! 1. Which sets of nodes float follows from the states of the elements and
//!    the matrix of the regular stages (`PartRun::sets`), never from the
//!    length of the stage: over a short part of a step a stray capacitance
//!    looks stiff, and the rounding of that one solution stays in the steps
//!    after it. The other way round, a set that an inductance joins to the
//!    rest can look afloat over a short part alone, where h / L is small:
//!    it gets no sum, and its matrix is examined as without the sums.
//! 2. Once the sums (`crate::charge`) carried a part past a matrix that ends
//!    the run without them, every later matrix of the part, to the end of the
//!    run, must be `unique::RESOLVED` and its solutions are refined until they
//!    settle (`Guard::refused`). A refused matrix of other stages than the
//!    regular ones does not count where that of the regular stages passes in
//!    the same states (`PartRun::regular_passes`): the length of the stage
//!    alone refused it.
//!
//! The first interval at t = 0+ is outside the second promise (`Role::Start`):
//! without the sums a refused matrix does not end the run there, and the
//! second solution (`start.rs`) examines what it gives. Where that one is
//! refused, the interval is widened as it is without the sums
//! (`PartLu::widens`).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

use super::parts::{factor_error, factor_part_reusing, Entry, PartError, PartLu, PartRun, Slot};
use crate::charge::{self, Charge, Support, Written};
use crate::element::{Element, Port};
use crate::linalg::{FactorError, Factors, Stamp, Steps};
use crate::unique::{Demand, Inconclusive, RESOLVED, UNIQUE};

/// What the gate remembers of a part. It lies with the part, not with its
/// factors, which are made anew within t = 0+ and after it.
#[derive(Default)]
pub(super) struct Guard {
    /// The sums carried the part past a matrix that ends the run without them.
    refused: AtomicBool,
    /// The part had sums: solutions without them are refined, too.
    floated: AtomicBool,
    /// What the search of the floating sets needs of the elements.
    search: OnceLock<Search>,
    /// The entries of the links with the coefficient of the regular stages.
    pub links: Vec<Entry>,
    /// The number of floating sets that each search found.
    #[cfg(test)]
    pub searches: std::sync::Mutex<Vec<usize>>,
}

impl Guard {
    /// For the start of a run.
    pub fn reset(&mut self, links: Vec<Entry>) {
        *self = Guard {
            links,
            ..Guard::default()
        };
    }

    #[cfg(test)]
    pub fn refused(&self) -> bool {
        self.refused.load(Relaxed)
    }

    pub fn floated(&self) -> bool {
        self.floated.load(Relaxed)
    }
}

/// What the search of the floating sets needs of the elements of a part, the
/// same for the whole run.
struct Search {
    /// What holds the nodes in any state of the elements.
    support: Support,
    /// The elements whose entries can change (`permanent`).
    changing: Vec<usize>,
    /// Those of them that say no bound of what they write.
    unbounded: Vec<usize>,
    ports: Vec<Port>,
}

/// What the changing elements write with the coefficient of the regular
/// stages. Everything else of that matrix stays as it is for the whole run, so
/// that two states with the same entries have the same matrix, to the last bit.
#[derive(Default)]
struct Key {
    hash: u64,
    /// Those of each element, closed by one with the row `usize::MAX`.
    entries: Vec<Entry>,
}

impl Key {
    fn write(&mut self, elements: &[Box<dyn Element>], changing: &[usize], alpha: f64) {
        self.hash = 0;
        self.entries.clear();
        for &k in changing {
            elements[k].stamp(alpha, self);
            self.add(usize::MAX, k, 0.0);
        }
    }

    fn is(&self, other: &Key) -> bool {
        let bits = |e: &Entry| (e.0, e.1, e.2.to_bits());
        self.hash == other.hash
            && self.entries.len() == other.entries.len()
            && (self.entries.iter().zip(&other.entries)).all(|(a, b)| bits(a) == bits(b))
    }
}

impl Stamp for Key {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        for word in [(row as u64).rotate_left(32) ^ col as u64, value.to_bits()] {
            self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        self.entries.push((row, col, value));
    }
}

/// The largest entry.
struct Largest(f64);

impl Stamp for Largest {
    fn add(&mut self, _: usize, _: usize, value: f64) {
        self.0 = self.0.max(value.abs());
    }
}

/// What the matrix of the regular stages in one state of the elements says.
#[derive(Default)]
struct Known {
    key: Key,
    /// The sets that float.
    sets: Vec<Charge>,
    /// Whether the node equations pass for `UNIQUE`, once it was asked.
    passes: Option<bool>,
    /// When it was last asked for.
    used: u64,
}

/// The states whose matrices were looked into last: a converter goes through
/// the same ones in every period.
#[derive(Default)]
pub(super) struct Memory {
    known: Vec<Known>,
    /// The version of the present states, and which of `known` it is.
    now: Option<(u64, usize)>,
    clock: u64,
    spare: Key,
}

/// The most states that a `Memory` keeps, and the most entries of all of them
/// (two states are kept whatever they hold).
const STATES: usize = 256;
const ENTRIES: usize = 1 << 17;

impl Memory {
    /// The place of `spare` among the known, or the place to put it, and
    /// whether it is known.
    fn place(&mut self) -> (usize, bool) {
        if let Some(k) = self.known.iter().position(|s| s.key.is(&self.spare)) {
            return (k, true);
        }
        let most = (ENTRIES / self.spare.entries.len().max(1)).clamp(2, STATES);
        if self.known.len() < most {
            self.known.push(Known::default());
            return (self.known.len() - 1, false);
        }
        let oldest = self.known.iter().enumerate().min_by_key(|(_, s)| s.used);
        (oldest.map_or(0, |(k, _)| k), false)
    }

    /// Makes `spare` the state at `k`, where `sets` float. Nothing stays of the
    /// one that was there but the vectors of its key.
    fn put(&mut self, k: usize, sets: Vec<Charge>) {
        let new = Known {
            key: std::mem::take(&mut self.spare),
            sets,
            passes: None,
            used: 0,
        };
        self.spare = std::mem::replace(&mut self.known[k], new).key;
    }
}

/// Says that factors came through the gate.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pass {
    /// They meet the second promise.
    bound: bool,
}

impl Pass {
    /// The second solution at t = 0+ (`start.rs`), which has its own matrix
    /// and is examined where it is made.
    pub const SECOND_SOLUTION: Pass = Pass { bound: false };
}

/// What becomes of the run where the matrix is refused without the sums.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// The first interval at t = 0+: it is widened.
    Start,
    /// The matrix of the regular stages, not examined, at t = 0+: the run
    /// ends where it is singular.
    Trial,
    /// The run ends (E200, E208).
    Step,
}

pub(super) struct Accepted {
    pub factors: Factors<f64>,
    /// What an examination that could not decide found.
    pub doubt: Option<Box<Inconclusive>>,
    /// `Slot::refused`.
    pub refused: Option<Box<PartError>>,
    pub pass: Pass,
}

/// Nothing changes what the element writes into the matrix in a run.
fn permanent(e: &dyn Element) -> bool {
    !(e.acts_at_steps() || e.reads_signals() || e.has_operating_point() || e.conducting().is_some())
}

#[cfg(test)]
thread_local! {
    static NODAL_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` without the sums, as before #310 (parts solved by this thread).
#[cfg(test)]
pub(super) fn nodal_only<R>(f: impl FnOnce() -> R) -> R {
    NODAL_ONLY.set(true);
    let r = f();
    NODAL_ONLY.set(false);
    r
}

fn role(lu: &PartLu, alpha: f64, regular: f64) -> Role {
    match (&lu.nodal_start, alpha == regular) {
        (None, _) => Role::Step,
        (Some(_), true) => Role::Trial,
        (Some(_), false) => Role::Start,
    }
}

/// Whether a refused matrix ends the run, also where the caller passes over the
/// error (`PartLu::fail`): t = 0+ had no solution but by sums (E208). A part
/// that only the sums of the steps carried goes on where a longer part of the
/// step has a matrix that passes.
pub(super) fn ends(lu: &PartLu) -> bool {
    lu.summed && lu.nodal_start.is_none()
}

/// The pass that the factors of a part for `alpha` need now; `regular` is the
/// coefficient of the regular stages.
fn needs(guard: &Guard, lu: &PartLu, alpha: f64, regular: f64) -> Pass {
    let refused = guard.refused.load(Relaxed);
    Pass {
        bound: match role(lu, alpha, regular) {
            Role::Start => false,
            // Nothing is kept of a trial that settles the states
            // (`PartLu::trial`): a refusal there has an answer of its own.
            Role::Trial => refused && !lu.trial,
            // E208: t = 0+ solved by sums (`start.rs`).
            Role::Step => refused || lu.summed,
        },
    }
}

/// What every solution of a stage asserts of the factors in use: they are
/// those of the states of `version` for `alpha`, with the pass that they need
/// now, and solutions with sums, of a bound part and of one that floated are
/// refined until they settle (those of the nodal equations at t = 0+ are not:
/// the second solution settles what they leave).
pub(super) fn holds_in_use(
    guard: &Guard,
    lu: &PartLu,
    alpha: f64,
    version: u64,
    regular: f64,
) -> bool {
    let needs = needs(guard, lu, alpha, regular);
    let floated = guard.floated() && role(lu, alpha, regular) == Role::Step;
    let holds = |s: &Slot| {
        let settles = needs.bound || floated || !s.factors.charges().is_empty();
        (s.alpha, s.version) == (alpha, version)
            && s.pass == needs
            && (!settles || s.factors.settles())
    };
    lu.slot_in_use().is_some_and(holds)
}

impl PartRun<'_> {
    /// The pass that the factors for `alpha` need now.
    pub(super) fn needs(&self, alpha: f64) -> Pass {
        needs(&self.part.guard, self.lu, alpha, self.alpha_regular)
    }

    fn search(&self) -> &Search {
        let (guard, elements) = (&self.part.guard, &*self.elements);
        guard.search.get_or_init(|| {
            let changing = (0..elements.len()).filter(|&k| !permanent(elements[k].as_ref()));
            let changing: Vec<usize> = changing.collect();
            let ports = charge::ports(elements);
            let range = |&k: &usize| elements[k].conductance_range();
            let ranges: Vec<_> = changing.iter().filter_map(range).collect();
            let w = Written::of(elements, &guard.links, self.alpha_regular, |k| {
                changing.binary_search(&k).is_err()
            });
            Search {
                support: Support::new(&w, &ports, &ranges, &self.part.is_voltage),
                unbounded: (changing.iter().copied())
                    .filter(|k| range(k).is_none())
                    .collect(),
                changing,
                ports,
            }
        })
    }

    /// `charge::find` for the matrix of the regular stages in the present states.
    fn find(&self) -> Vec<Charge> {
        let regular = Written::new(self.elements, &self.part.guard.links, self.alpha_regular);
        let held_too = self.held_too();
        charge::find(
            &regular,
            &self.search().ports,
            &self.part.is_voltage,
            held_too,
        )
    }

    /// Whether a set that something holds weakly takes a sum, too. At t = 0+ the
    /// second solution (`start.rs`) settles what the rounding leaves of it, and what
    /// a refusal there leads to stays (`PartLu::confirms`).
    fn held_too(&self) -> bool {
        self.lu.nodal_start.is_none() && !self.lu.confirms
    }

    /// Whether some set may take a sum in the present states.
    fn may_float(&self) -> bool {
        let search = self.search();
        if search.support.floats {
            return true;
        }
        if !self.held_too() {
            return false;
        }
        let mut largest = Largest(0.0);
        for &k in &search.unbounded {
            self.elements[k].stamp(self.alpha_regular, &mut largest);
        }
        search.support.weak(largest.0)
    }

    /// Which of `Memory::known` holds the present states, where a set floats in
    /// them, each with the row of its sum: from the matrix of the regular stages
    /// (the first promise).
    fn floating(&mut self) -> Option<usize> {
        #[cfg(test)]
        if NODAL_ONLY.get() {
            return None;
        }
        if !self.may_float() {
            debug_assert!(self.find().is_empty());
            return None;
        }
        let k = match self.lu.memory.now {
            Some((version, k)) if version == *self.version => k,
            _ => self.recall(),
        };
        debug_assert!(self.lu.memory.known[k].sets == self.find());
        (!self.lu.memory.known[k].sets.is_empty()).then_some(k)
    }

    /// Finds the present states among those that are known, or looks into them.
    fn recall(&mut self) -> usize {
        let mut key = std::mem::take(&mut self.lu.memory.spare);
        key.write(self.elements, &self.search().changing, self.alpha_regular);
        self.lu.memory.spare = key;
        let (k, known) = self.lu.memory.place();
        if !known {
            let sets = self.find();
            #[cfg(test)]
            self.part.guard.searches.lock().unwrap().push(sets.len());
            self.lu.memory.put(k, sets);
        }
        let memory = &mut self.lu.memory;
        memory.clock += 1;
        memory.known[k].used = memory.clock;
        memory.now = Some((*self.version, k));
        k
    }

    /// The factors of the matrix of the part for `alpha` in the present
    /// states, made in the vectors of `reuse` where it can; `made` counts the
    /// factorizations.
    pub(super) fn accept(
        &mut self,
        alpha: f64,
        reuse: Option<Factors<f64>>,
        made: &mut u64,
    ) -> Result<Accepted, PartError> {
        match self.floating() {
            None => self.accept_nodal(alpha, reuse, made),
            Some(state) => self.accept_sums(state, alpha, reuse, made),
        }
    }

    /// The factors of the node equations as the elements write them, examined
    /// for `demand`.
    fn nodal(
        &self,
        alpha: f64,
        demand: Option<Demand>,
        reuse: Option<Factors<f64>>,
        made: &mut u64,
    ) -> Result<(Factors<f64>, Option<Box<Inconclusive>>), PartError> {
        // The nodal equations at t = 0+ are refined only after a doubt, or
        // late in the common search (`segments::WIDE_AFTER`): a search
        // without either stays the same to the last bit.
        let start = self.lu.nodal_start.is_some() && !self.lu.doubted;
        let refine = (self.lu.refine).filter(|&steps| !start || steps == Steps::Searched);
        let (part, elements, boundary) = (self.part, &*self.elements, self.boundary);
        *made += 1;
        factor_part_reusing(part, elements, boundary, alpha, demand, refine, reuse)
    }

    /// Whether the node equations have a matrix that passes for `UNIQUE` in the
    /// present states (`state` of the memory) with the coefficient of the regular
    /// stages. Where it does and that of other stages is refused, the steps that
    /// follow have one that the rounding does not decide, and the refused one binds
    /// nothing. Backward Euler over most of a step has a smaller coefficient than
    /// the regular stages of 2S-DIRK, and one over a short part of it a far larger
    /// one: the length of the stage alone refuses either.
    fn regular_passes(&mut self, state: usize, made: &mut u64) -> bool {
        let known = self.lu.memory.known[state].passes;
        if known.is_some() && !cfg!(debug_assertions) {
            return known == Some(true);
        }
        // The elements stay prepared for the regular stages (`Element::prepare`).
        let boundary = std::mem::replace(&mut self.boundary, &self.part.guard.links);
        let mut count = 0;
        let found = self.nodal(self.alpha_regular, Some(UNIQUE), None, &mut count);
        self.boundary = boundary;
        let passes = found.is_ok();
        debug_assert!(known.is_none_or(|k| k == passes));
        if known.is_none() {
            *made += count;
            self.lu.memory.known[state].passes = Some(passes);
        }
        passes
    }

    /// `accept` in states in which no set floats.
    fn accept_nodal(
        &mut self,
        alpha: f64,
        reuse: Option<Factors<f64>>,
        made: &mut u64,
    ) -> Result<Accepted, PartError> {
        let pass = self.needs(alpha);
        let demand = match role(self.lu, alpha, self.alpha_regular) {
            _ if pass.bound => Some(RESOLVED),
            Role::Step => Some(UNIQUE),
            Role::Start | Role::Trial => None,
        };
        if !self.lu.trial {
            let (factors, doubt) = self.nodal(alpha, demand, reuse, made)?;
            return Ok(Accepted {
                factors,
                doubt,
                refused: None,
                pass,
            });
        }
        // Not `UNIQUE`: a solution that passes with a rounding of a tenth, beside
        // one by sums, lets the states go round and round, and `settle` then asks
        // the gaps together with the diodes that protect them.
        let mut again = 0;
        let (factors, refused) = match self.nodal(alpha, Some(RESOLVED), reuse, made) {
            Err(e @ PartError::NotUnique(_)) => {
                let refused = Some(Box::new(e));
                self.lu.note_refusal(&refused);
                (self.nodal(alpha, None, None, &mut again)?.0, refused)
            }
            // W224 is for solutions that are kept.
            made => (made?.0, None),
        };
        Ok(Accepted {
            factors,
            doubt: None,
            refused,
            pass,
        })
    }

    /// `accept` in states in which sets float (`state` of the memory).
    #[cold]
    #[inline(never)]
    fn accept_sums(
        &mut self,
        state: usize,
        alpha: f64,
        reuse: Option<Factors<f64>>,
        made: &mut u64,
    ) -> Result<Accepted, PartError> {
        let mut sets = self.lu.memory.known[state].sets.clone();
        let role = role(self.lu, alpha, self.alpha_regular);
        let needs = self.needs(alpha);
        let (part, boundary) = (self.part, self.boundary);
        // What the matrix is asked for without the sums.
        let plain = (role == Role::Step).then_some(UNIQUE);
        part.guard.floated.store(true, Relaxed);
        let mut written = Written::new(self.elements, boundary, alpha);
        charge::replace(&mut written, &mut sets, &part.is_voltage);
        let assemble = |m: &mut dyn Stamp| {
            for &(row, col, value) in &written.entries {
                m.add(row, col, value);
            }
        };
        let sums = |demand: Option<Demand>, reuse, doubt: &mut _| {
            let mut f = match demand {
                Some(d) => {
                    let steps = Some(Steps::Settled);
                    part.solver
                        .factor_unique_reusing(assemble, reuse, steps, d, doubt)?
                }
                // Not examined, but refined: the trapezoidal rule passes the
                // rounding of this short interval on to the steps, 1/eps larger.
                None => {
                    let f = part.solver.factor(assemble);
                    let mut f = f.map_err(FactorError::Singular)?;
                    f.keep(written.entries.clone(), Steps::Settled);
                    f
                }
            };
            f.set_charges(sets.clone());
            Ok(f)
        };
        let accepted = |factors, doubt, pass| Accepted {
            factors,
            doubt,
            refused: None,
            pass,
        };
        *made += 1;
        if role == Role::Start {
            return match sums(None, None, &mut None) {
                Ok(f) => {
                    // Without the sums the interval would be widened here.
                    if !self.lu.widens {
                        self.lu.widens = self.nodal(alpha, plain, None, made).is_err();
                    }
                    Ok(accepted(f, None, needs))
                }
                Err(_) => {
                    let (f, doubt) = self.nodal(alpha, plain, reuse, made)?;
                    Ok(accepted(f, doubt, needs))
                }
            };
        }
        match sums(Some(RESOLVED), reuse, &mut None) {
            Ok(f) if needs.bound => Ok(accepted(f, None, needs)),
            Ok(f) => {
                // One matrix that is refused binds the part, unless that of the
                // regular stages passes in the same states: this one is asked first,
                // for it is known after the first time.
                let refused = match plain {
                    None => self.nodal(alpha, None, None, made).is_err(),
                    Some(_) if self.regular_passes(state, made) => false,
                    plain => {
                        alpha == self.alpha_regular || self.nodal(alpha, plain, None, made).is_err()
                    }
                };
                if refused {
                    part.guard.refused.store(true, Relaxed);
                }
                Ok(accepted(f, None, self.needs(alpha)))
            }
            Err(e) if needs.bound => {
                Err(factor_error(e, self.elements, |_, e, m| e.stamp(alpha, m)))
            }
            // The states at t = 0+ are settled as without the sums.
            Err(_) if self.lu.trial => self.accept_nodal(alpha, None, made),
            // Refused without the sums, too: the error is that one. Otherwise
            // the sums are asked for no more than the nodal matrix is.
            Err(_) => {
                let (nodal, nodal_doubt) = self.nodal(alpha, plain, None, made)?;
                let mut doubt = None;
                Ok(match sums(plain, None, &mut doubt) {
                    Ok(f) => accepted(f, doubt, needs),
                    Err(_) => accepted(nodal, nodal_doubt, needs),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(elements: &[&[Entry]]) -> Key {
        let mut key = Key::default();
        for (k, entries) in elements.iter().enumerate() {
            for &(row, col, value) in *entries {
                key.add(row, col, value);
            }
            key.add(usize::MAX, k, 0.0);
        }
        key
    }

    #[test]
    fn a_state_is_known_only_by_every_bit_of_its_entries() {
        let (a, b) = ((0, 0, 1.0), (0, 1, 0.0));
        let one = key(&[&[a], &[b]]);
        assert!(one.is(&key(&[&[a], &[b]])));
        let last = f64::from_bits(1.0_f64.to_bits() + 1);
        for other in [
            key(&[&[(0, 0, last)], &[b]]),
            key(&[&[a], &[(0, 1, -0.0)]]),
            key(&[&[(1, 0, 1.0)], &[b]]),
            key(&[&[a, b], &[]]),
            key(&[&[a]]),
        ] {
            assert!(!one.is(&other));
            // Nor where the hashes meet.
            let hash = one.hash;
            assert!(!one.is(&Key { hash, ..other }));
        }
    }

    #[test]
    fn the_state_used_longest_ago_makes_room() {
        let mut memory = Memory::default();
        let mut ask = |k: usize| {
            memory.spare = key(&[&[(k, 0, 1.0)]]);
            let (at, known) = memory.place();
            if !known {
                memory.put(at, Vec::new());
                assert_eq!(memory.known[at].passes, None);
                memory.known[at].passes = Some(k % 2 == 0);
            }
            memory.clock += 1;
            memory.known[at].used = memory.clock;
            known
        };
        assert!((0..STATES).all(|k| !ask(k)));
        assert!(ask(0));
        assert!(!ask(STATES)); // in the place of state 1
        assert!(ask(0) && ask(2) && !ask(1));
    }
}
