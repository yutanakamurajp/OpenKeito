//! The iteration of a stage for elements whose operating point follows from
//! its solution (the segment of a piecewise-linear characteristic, the
//! speed terms of a machine).
//!
//! Every solution of a stage is followed by this iteration: the stages of a
//! step, the solution at t = 0+ and the trial solution that settles the
//! diode states (so that the diodes are judged on a solution the nonlinear
//! elements agree with). The solutions at t = 0+ and of the trial are not
//! kept, but the operating points they leave are: an operating point is the
//! guess for the next solution, which is iterated in its turn, so it needs
//! no `save` and `restore`. The states of diodes are not decided here; they
//! change at grid points only (`switching`).
//!
//! The iteration stays within a part of the circuit (`parts`): a part
//! whose elements agree with its solution is not solved again when another
//! part iterates (`PartRun::stage`).

/// Largest number of additional solutions of one stage in which every element
/// moves for itself. A piecewise-linear element that moves to the segment of
/// the solution settles within a few; 50 is far beyond that and still cheap
/// for a stage that fails. A part with piecewise-linear branches then looks
/// for their segments together, with at most `MAX_COMMON_SOLUTIONS` more
/// (`segments`), before the run stops with E205.
pub const MAX_OPERATING_POINT_ITERATIONS: u64 = 50;

/// Finds that an iteration goes round. A solution and the states of the elements
/// after it settle all that follows: where they are, to the bit, those of an earlier
/// solution, and the solutions were refined after both or after neither (`doubted`),
/// the ones between come again and again until the limit. That holds only within
/// one fifty: at a multiple of the limit the iteration of the dc solution starts anew.
pub(super) struct Rounds<S>(Option<Seen<S>>);

struct Seen<S> {
    at: u64,
    doubted: bool,
    x: Vec<u64>,
    states: Vec<S>,
}

impl<S: PartialEq> Rounds<S> {
    pub fn new() -> Rounds<S> {
        Rounds(None)
    }

    /// The solutions, in whole rounds, that solution `n` (from 1) leaves out before
    /// the next multiple of the limit. It is compared with the 4th, 8th, 16th or
    /// 32nd of its fifty; `states` gives none where they cannot be compared.
    pub fn left_out(
        &mut self,
        n: u64,
        doubted: bool,
        x: &[f64],
        states: impl Fn() -> Option<Vec<S>>,
    ) -> u64 {
        let of_fifty = n % MAX_OPERATING_POINT_ITERATIONS;
        let start = n - of_fifty;
        // What was seen before the iteration started anew tells nothing.
        self.0.take_if(|seen| seen.at < start);
        let bits = || x.iter().map(|x| x.to_bits());
        if let Some(seen) = self.0.as_ref().filter(|seen| seen.doubted == doubted) {
            if seen.x.iter().copied().eq(bits()) && states().as_ref() == Some(&seen.states) {
                let round = n - seen.at;
                return (MAX_OPERATING_POINT_ITERATIONS - 1 - of_fifty) / round * round;
            }
        }
        if of_fifty >= 4 && of_fifty.is_power_of_two() {
            self.0 = states().map(|states| Seen {
                at: n,
                doubted,
                x: bits().collect(),
                states,
            });
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: u32 = MAX_OPERATING_POINT_ITERATIONS as u32;

    /// An iteration of 150 solutions over numbered states, which starts anew from
    /// `starts` as that of the dc solution does: the last state, the solutions
    /// computed, and how often it came to a multiple of the limit. `next` gives the
    /// state after another one and whether that is in doubt.
    fn iterate(
        starts: [u32; 3],
        next: impl Fn(u32) -> (u32, bool),
        leave_out: bool,
    ) -> ((u32, bool, u32), u32) {
        let (mut n, mut computed, mut limits) = (0, 0, 0);
        let (mut state, mut doubted) = (starts[0], false);
        let mut rounds = Rounds::new();
        while n < 3 * LIMIT {
            if n % LIMIT == 0 {
                state = starts[(n / LIMIT) as usize];
            }
            // The solution shows the state only in part.
            let x = [f64::from(state % 100)];
            let (after, doubt) = next(state);
            (state, doubted) = (after, doubted || doubt);
            n += 1;
            computed += 1;
            if n % LIMIT == 0 {
                limits += 1;
            } else if leave_out {
                n += rounds.left_out(n.into(), doubted, &x, || Some(vec![state])) as u32;
            }
        }
        ((state, doubted, limits), computed)
    }

    /// The end is that of all the solutions, of which `most` are computed.
    fn ends_the_same(starts: [u32; 3], next: impl Fn(u32) -> (u32, bool) + Copy, most: u32) {
        let (all, solutions) = iterate(starts, next, false);
        assert_eq!((all.2, solutions), (3, 3 * LIMIT));
        let (some, solutions) = iterate(starts, next, true);
        assert_eq!(some, all, "{starts:?}");
        assert!(solutions <= most, "{starts:?}: {solutions} solutions");
    }

    #[test]
    fn whole_rounds_are_left_out_and_the_phase_stays() {
        for period in [1, 2, 3, 4, 5, 7, 11, 13] {
            // Down to the round 0, 1, ..., period - 1.
            let next = move |s: u32| match s {
                s if s > period => (s - 1, false),
                s => ((s + 1) % period, false),
            };
            // After each start at most 32 solutions until one is kept in the round,
            // the round, and its rest before the limit.
            let most = 3 * (32 + 2 * period);
            for starts in [[0, 0, 0], [3, 1, 2], [17, 0, 5], [0, 1, 9], [21, 2, 0]] {
                ends_the_same(starts, next, most);
            }
        }
    }

    /// The round of 7 begins elsewhere after each start: a solution kept from before
    /// comes again after a number of solutions that is no multiple of 7.
    #[test]
    fn a_new_start_forgets_the_solutions_before_it() {
        for shift in 0..7 {
            let starts = [0, shift, (3 * shift) % 7];
            ends_the_same(starts, |s| ((s + 1) % 7, false), 3 * (8 + 2 * 7));
        }
        let mut rounds = Rounds::new();
        let mut at = |n| rounds.left_out(n, false, &[1.0], || Some(vec![0]));
        assert_eq!((at(48), at(51), at(54), at(55)), (0, 0, 0, 44));
    }

    #[test]
    fn the_states_are_compared_where_the_solutions_are_the_same() {
        // 0, 100, ..., 600 give the same solution.
        ends_the_same([0, 0, 0], |s| ((s + 100) % 700, false), 3 * (8 + 2 * 7));
    }

    #[test]
    fn the_solution_and_the_refinement_are_compared() {
        let mut rounds = Rounds::new();
        let mut at = |n, doubted, x: f64| rounds.left_out(n, doubted, &[x], || Some(vec![1]));
        assert_eq!(at(4, false, 0.0), 0);
        assert_eq!(at(5, false, 1.0), 0);
        assert_eq!(at(5, false, -0.0), 0);
        assert_eq!(at(6, true, 0.0), 0);
        assert_eq!(at(7, false, 0.0), 42);
    }

    #[test]
    fn without_states_nothing_is_left_out() {
        let mut rounds = Rounds::<u32>::new();
        assert!((1..50).all(|n| rounds.left_out(n, false, &[1.0], || None) == 0));
    }
}
