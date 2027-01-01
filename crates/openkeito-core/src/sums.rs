//! Sums of node equations where a set of nodes is weakly held.
//!
//! A large conductance g that joins the nodes of a set is added to the same
//! diagonal entries as the small conductances that alone hold the set
//! (eps / L of an inductance at t = 0+), and the rounding of g hides them. In
//! the sum of the node equations of the set g cancels. Here it cancels in the
//! values as the elements wrote them (+g and -g of one element), before any
//! of them is rounded, so the sum holds what leaves the set and nothing
//! else. It replaces the equation of one node of the set: a change of rows
//! that can be undone, with the same solution.

use crate::linalg::Compensated;

type Entry = (usize, usize, f64);

/// A set is weakly held where what joins it to the rest is this many times
/// weaker than the largest value within. Between this and the limit of the
/// condition (`unique::SUMMED_LIMIT`) a set may stay as it is.
pub(crate) const RATIO: f64 = 1e9;

/// g w z^T: a value `g` that an element wrote with both signs. `w` holds the
/// rows with +g and -g, `z` the columns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Term {
    g: f64,
    w: (usize, Option<usize>),
    z: (usize, Option<usize>),
}

impl Term {
    /// A conductance `g` from node `u` to gnd.
    pub(crate) fn to_gnd(u: usize, g: f64) -> Term {
        Term {
            g,
            w: (u, None),
            z: (u, None),
        }
    }

    /// The rows of a value that an element wrote with both signs into two
    /// rows: a current that leaves one node for another.
    pub(crate) fn both_rows(&self) -> Option<(usize, usize)> {
        self.w.1.map(|r| (self.w.0, r))
    }

    /// The entries of the term, none where both its rows are in one set
    /// (`set` of a row): there they cancel in the sum of the set.
    pub(crate) fn leaving(&self, set: &[usize]) -> impl Iterator<Item = Entry> + '_ {
        let within = self.w.1.is_some_and(|r| set[r] == set[self.w.0]);
        let rows = self.rows().zip([1.0, -1.0]).filter(move |_| !within);
        rows.flat_map(move |(r, a)| {
            (self.columns().zip([1.0, -1.0])).map(move |(c, b)| (r, c, a * b * self.g))
        })
    }

    fn rows(&self) -> impl Iterator<Item = usize> {
        [Some(self.w.0), self.w.1].into_iter().flatten()
    }

    pub(crate) fn columns(&self) -> impl Iterator<Item = usize> {
        [Some(self.z.0), self.z.1].into_iter().flatten()
    }
}

/// A set of nodes, and the row that the sum of their equations takes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WeakSet {
    pub row: usize,
    pub nodes: Vec<usize>,
}

/// Adds the entries `own` of one element to `out` as values written with
/// both signs: (+g, -g, -g, +g) at the crossings of two rows and two columns,
/// a pair in a column (a current that leaves one node and enters another), a
/// pair in a row (a difference of voltages), or a single entry. Values of
/// different elements are never paired: where those cancel, rounding fixes
/// the solution.
pub(crate) fn terms(own: &[Entry], out: &mut Vec<Term>) {
    let mut used = vec![false; own.len()];
    for i in 0..own.len() {
        let (r, c, g) = own[i];
        if used[i] || g == 0.0 {
            continue;
        }
        used[i] = true;
        let find = |used: &[bool], is: &dyn Fn(Entry) -> bool| {
            (i + 1..own.len()).find(|&k| !used[k] && is(own[k]))
        };
        // The entry across fixes the other two.
        let block = (i + 1..own.len()).find_map(|k| {
            let (r2, c2, v) = own[k];
            if used[k] || r2 == r || c2 == c || v != g {
                return None;
            }
            let a = find(&used, &|e| e == (r, c2, -g))?;
            let b = find(&used, &|e| e == (r2, c, -g))?;
            Some(([k, a, b], r2, c2))
        });
        let (w, z) = if let Some((places, r2, c2)) = block {
            places.into_iter().for_each(|k| used[k] = true);
            (Some(r2), Some(c2))
        } else if let Some(k) = find(&used, &|(x, y, v)| y == c && x != r && v == -g) {
            used[k] = true;
            (Some(own[k].0), None)
        } else if let Some(k) = find(&used, &|(x, y, v)| x == r && y != c && v == -g) {
            used[k] = true;
            (None, Some(own[k].1))
        } else {
            (None, None)
        };
        out.push(Term {
            g,
            w: (r, w),
            z: (c, z),
        });
    }
}

/// The sets of nodes (`is_node` among the unknowns) that are joined to the
/// rest `RATIO` times weaker than within: Kruskal's algorithm, the strongest
/// join first. Two sets are apart or one holds the other, and no two take
/// the same row. A set that holds gnd is not one.
pub(crate) fn weak_sets(terms: &[Term], is_node: &[bool]) -> Vec<WeakSet> {
    struct Join {
        ends: [usize; 2],
        /// Infinite for the current of a branch.
        strength: f64,
        g: f64,
    }
    let n = is_node.len();
    let gnd = n;
    // The currents whose own equation reads another unknown. The others are
    // fixed alone (an open switch) and join nothing.
    let mut reads = vec![false; n];
    for t in terms {
        for r in t.rows().filter(|&r| !is_node[r]) {
            reads[r] |= t.columns().any(|c| c != r);
        }
    }
    let mut size = vec![0.0_f64; n];
    let mut joins = Vec::new();
    for t in terms {
        for r in t.rows() {
            size[r] = size[r].max(t.g.abs());
        }
        let of_current = !is_node[t.z.0];
        // A dependent source is no join: its current leaves one node for
        // another, but the voltage that drives it is elsewhere.
        let joins_nodes = if of_current {
            reads[t.z.0]
        } else {
            t.w.0 == t.z.0 || Some(t.w.0) == t.z.1
        };
        if is_node[t.w.0] && joins_nodes {
            joins.push(Join {
                ends: [t.w.0, t.w.1.unwrap_or(gnd)],
                strength: if of_current { f64::INFINITY } else { t.g.abs() },
                g: t.g.abs(),
            });
        }
    }
    joins.sort_by(|a, b| b.strength.total_cmp(&a.strength));
    /// A chain of nodes: the first and the last.
    type Ends = (usize, usize);
    fn chain(ends: Ends, next: &[usize]) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(ends.0), move |&k| (k != ends.1).then(|| next[k]))
    }
    /// A set while it grows.
    struct Growing {
        nodes: Ends,
        count: usize,
        /// The rows that its sum can take: one alone after a sum within.
        rows: Ends,
        largest: f64,
        gnd: bool,
    }
    let mut of: Vec<usize> = (0..=n).collect();
    let mut sets: Vec<Growing> = (0..=n)
        .map(|k| Growing {
            nodes: (k, k),
            count: 1,
            rows: (k, k),
            largest: 0.0,
            gnd: k == gnd,
        })
        .collect();
    // The node after each in the chains of its set.
    let (mut next_node, mut next_row) = (vec![0; n + 1], vec![0; n + 1]);
    let mut found: Vec<WeakSet> = Vec::new();
    for join in &joins {
        let [a, b] = join.ends.map(|k| of[k]);
        if a == b {
            sets[a].largest = sets[a].largest.max(join.g);
            continue;
        }
        for s in [a, b] {
            let set = &mut sets[s];
            if set.count < 2 || set.gnd || join.strength * RATIO >= set.largest {
                continue;
            }
            let row = chain(set.rows, &next_row)
                .max_by(|&x, &y| size[x].total_cmp(&size[y]))
                .expect("a set has a row");
            // A set grown from the one that took this row before holds more.
            found.retain(|f| f.row != row);
            found.push(WeakSet {
                row,
                nodes: chain(set.nodes, &next_node).collect(),
            });
            set.rows = (row, row);
        }
        // The nodes keep their order: those of `a` before those of `b`. The
        // smaller set takes the name of the other.
        let joined = |a: Ends, b: Ends, next: &mut [usize]| {
            next[a.1] = b.0;
            (a.0, b.1)
        };
        let (small, large) = if sets[a].count < sets[b].count {
            (a, b)
        } else {
            (b, a)
        };
        for k in chain(sets[small].nodes, &next_node) {
            of[k] = large;
        }
        sets[large] = Growing {
            nodes: joined(sets[a].nodes, sets[b].nodes, &mut next_node),
            count: sets[a].count + sets[b].count,
            rows: joined(sets[a].rows, sets[b].rows, &mut next_row),
            largest: sets[a].largest.max(sets[b].largest).max(join.g),
            gnd: sets[a].gnd || sets[b].gnd,
        };
    }
    found
}

/// The sets that hold each of `n` unknowns. Two sets are apart or one holds
/// the other, so an unknown is in few.
pub(crate) fn sets_of(sets: &[WeakSet], n: usize) -> Vec<Vec<usize>> {
    let mut of = vec![Vec::new(); n];
    for (k, set) in sets.iter().enumerate() {
        set.nodes.iter().for_each(|&u| of[u].push(k));
    }
    of
}

/// The matrix and the right-hand side of `n` unknowns with the sum of every
/// set in place of its row. `rhs` holds what every element wrote.
pub(crate) fn system(
    terms: &[Term],
    rhs: &[(usize, f64)],
    sets: &[WeakSet],
    n: usize,
) -> (Vec<Entry>, Vec<f64>) {
    let mut row_of = vec![None; n];
    for (k, set) in sets.iter().enumerate() {
        row_of[set.row] = Some(k);
    }
    let sets_of = sets_of(sets, n);
    let mut entries = Vec::new();
    let mut write = |row: usize, t: &Term, sign: f64| {
        entries.push((row, t.z.0, sign * t.g));
        if let Some(c) = t.z.1 {
            entries.push((row, c, -sign * t.g));
        }
    };
    for t in terms {
        for (r, sign) in t.rows().zip([1.0, -1.0]) {
            if row_of[r].is_none() {
                write(r, t, sign);
            }
        }
        let of = |r: Option<usize>| r.map_or(&[][..], |r| &sets_of[r]);
        let (plus, minus) = (of(Some(t.w.0)), of(t.w.1));
        for &k in plus.iter().filter(|k| !minus.contains(k)) {
            write(sets[k].row, t, 1.0);
        }
        for &k in minus.iter().filter(|k| !plus.contains(k)) {
            write(sets[k].row, t, -1.0);
        }
    }
    let mut b = vec![Compensated::default(); n];
    for &(r, v) in rhs {
        if row_of[r].is_none() {
            b[r].add(v);
        }
        for &k in &sets_of[r] {
            b[sets[k].row].add(v);
        }
    }
    (entries, b.iter().map(Compensated::value).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conductance(a: usize, b: usize, g: f64) -> [Entry; 4] {
        [(a, a, g), (b, b, g), (a, b, -g), (b, a, -g)]
    }

    fn of(elements: &[&[Entry]]) -> Vec<Term> {
        let mut out = Vec::new();
        elements.iter().for_each(|e| terms(e, &mut out));
        out
    }

    /// The sum of the entries at (row, col), written one by one.
    fn at(entries: &[Entry], row: usize, col: usize) -> f64 {
        (entries.iter())
            .filter(|e| (e.0, e.1) == (row, col))
            .map(|e| e.2)
            .sum()
    }

    #[test]
    fn the_nodes_of_a_set_keep_the_order_of_the_joins() {
        // Two pairs, then the join between them: the second end of a join comes
        // after the first, whichever set is larger, and of rows of the same size
        // the last gets the sum.
        let order = |joins: &[(usize, usize, f64)]| {
            let mut elements: Vec<Vec<Entry>> = joins
                .iter()
                .map(|&(a, b, g)| conductance(a, b, g).into())
                .collect();
            elements.push(vec![(0, 0, 1e-12)]);
            let elements: Vec<&[Entry]> = elements.iter().map(Vec::as_slice).collect();
            let sets = weak_sets(&of(&elements), &[true; 5]);
            let last = sets.last().expect("a set");
            (last.nodes.clone(), last.row)
        };
        assert_eq!(
            order(&[(0, 1, 2.0), (2, 3, 2.0), (3, 0, 1.0), (4, 1, 1.0)]),
            (vec![4, 2, 3, 0, 1], 1)
        );
        assert_eq!(
            order(&[(0, 1, 2.0), (2, 3, 2.0), (0, 3, 1.0), (1, 4, 1.0)]),
            (vec![0, 1, 2, 3, 4], 3)
        );
    }

    #[test]
    fn terms_give_back_what_the_elements_wrote() {
        // A conductance, a source between two nodes, a dependent source, a
        // branch current, and a value beside itself: 2 g on the diagonal.
        let elements: [&[Entry]; 5] = [
            &conductance(0, 1, 0.1),
            &[(0, 3, 1.0), (1, 3, -1.0), (3, 0, 1.0), (3, 1, -1.0)],
            &[(0, 1, 2.0), (0, 2, -2.0), (2, 1, -2.0), (2, 2, 2.0)],
            &[(3, 3, 1.0)],
            &[(2, 2, 0.3), (2, 2, 0.3), (2, 1, -0.3)],
        ];
        let written: Vec<Entry> = elements.concat();
        let (entries, _) = system(&of(&elements), &[], &[], 4);
        for r in 0..4 {
            for c in 0..4 {
                assert_eq!(at(&entries, r, c), at(&written, r, c), "{r} {c}");
            }
        }
        assert_eq!(of(&elements[..1]).len(), 1);
    }

    #[test]
    fn what_joins_a_set_leaves_its_sum_without_rounding() {
        // 0.1 S joins 0 and 1; 1e-20 S and 3e-20 S hold them, below the
        // rounding of 0.1 S (1.4e-17 S).
        let terms = of(&[
            &conductance(0, 1, 0.1),
            &conductance(0, 2, 1e-20),
            &[(1, 1, 3e-20)],
            &[(2, 2, 1.0)],
        ]);
        let sets = weak_sets(&terms, &[true; 3]);
        assert_eq!(sets.len(), 1);
        let row = sets[0].row;
        let (entries, b) = system(&terms, &[(0, 0.1), (0, 1e-20), (1, -0.1)], &sets, 3);
        assert_eq!(at(&entries, row, 0), 1e-20);
        assert_eq!(at(&entries, row, 1), 3e-20);
        assert_eq!(at(&entries, row, 2), -1e-20);
        assert_eq!(b[row], 1e-20);
    }

    #[test]
    fn a_set_at_the_ratio_stays_and_one_below_it_is_found() {
        for (support, found) in [(1.0 / RATIO, 0), (0.99 / RATIO, 1)] {
            let terms = of(&[&conductance(0, 1, 1.0), &[(1, 1, support)]]);
            assert_eq!(weak_sets(&terms, &[true; 2]).len(), found, "{support}");
        }
    }

    #[test]
    fn a_set_that_grows_keeps_one_sum_of_every_part() {
        // 0 and 1 joined by 1e12 S, 3 and 4 by 1e11 S, both to 2 by 1 S, and
        // all held by 1e-12 S: the outer sum takes the row of one pair, whose
        // other row still holds what joins that pair.
        let terms = of(&[
            &conductance(0, 1, 1e12),
            &conductance(3, 4, 1e11),
            &conductance(1, 2, 1.0),
            &conductance(2, 3, 1.0),
            &[(2, 2, 1e-12)],
        ]);
        let mut sets = weak_sets(&terms, &[true; 5]);
        sets.sort_by_key(|s| s.nodes.len());
        assert_eq!(
            sets.iter().map(|s| s.nodes.len()).collect::<Vec<_>>(),
            [2, 5]
        );
        assert!(sets[0].nodes.contains(&3) && sets[0].nodes.contains(&sets[0].row));
        assert!([0, 1].contains(&sets[1].row));
    }

    #[test]
    fn dependent_sources_and_open_switches_join_nothing() {
        // The current of 5 S into node 0 is driven by node 2; the switch
        // between 0 and 1 is open (i = 0).
        let terms = of(&[
            &[(0, 2, 5.0), (1, 2, -5.0)],
            &[(0, 3, 1.0), (1, 3, -1.0), (3, 3, 1.0)],
            &[(0, 0, 1e-12)],
            &[(1, 1, 1e-12)],
            &[(2, 2, 1.0)],
        ]);
        assert!(weak_sets(&terms, &[true, true, true, false]).is_empty());
    }
}
