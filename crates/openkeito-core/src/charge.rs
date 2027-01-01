//! The charge equation of a floating island (#310).
//!
//! A set S of nodes that only small conductances (the C / (alpha h) of stray
//! capacitances) join to the rest has the sum of its node equations as an
//! equation of its own: every current that stays within S cancels, and what
//! is left is the balance of the charge of the island. In floating point the
//! sum is lost beside the large conductances of each row. Here it is formed
//! from the entries as the elements wrote them, where a current that stays
//! within S is a pair (+v, -v) in one column and cancels exactly, and it takes
//! the place of the node equation of one node of S. The system is the same
//! one in exact arithmetic for any S; only its condition changes.

use crate::element::{Element, Port, Range};

/// A set counts as floating when what joins it to the rest is this many
/// times smaller than its largest entry (as `openkeito_model::ISLAND_RATIO`).
const RATIO: f64 = 1e9;

/// The same for a set that something other than capacitances joins to gnd (a large
/// resistance, an inductance at a short step). Larger, so that the parts that the
/// node equations solve well stay as they are.
const HELD_RATIO: f64 = 1e11;

/// The entries of the matrix of a part as the elements wrote them, element by
/// element, those of the capacitances last.
#[derive(Default)]
pub(crate) struct Written {
    pub entries: Vec<(usize, usize, f64)>,
    /// The end of the entries of the links and of each element.
    pub groups: Vec<usize>,
    /// The first entry of a capacitance.
    pub conductive: usize,
}

impl Written {
    pub fn new(elements: &[Box<dyn Element>], links: &[(usize, usize, f64)], alpha: f64) -> Self {
        Written::of(elements, links, alpha, |_| true)
    }

    /// Of the elements that `take` picks.
    pub fn of(
        elements: &[Box<dyn Element>],
        links: &[(usize, usize, f64)],
        alpha: f64,
        take: impl Fn(usize) -> bool,
    ) -> Self {
        let mut t = crate::sparse::Triplets {
            entries: links.to_vec(),
        };
        let mut groups = vec![links.len()];
        let mut conductive = 0;
        for capacitive in [false, true] {
            conductive = t.entries.len();
            for (k, e) in elements.iter().enumerate() {
                if e.is_capacitive() == capacitive && take(k) {
                    e.stamp(alpha, &mut t);
                    groups.push(t.entries.len());
                }
            }
        }
        Written {
            entries: t.entries,
            groups,
            conductive,
        }
    }

    /// The entries of group `g`.
    fn group(&self, g: usize) -> &[(usize, usize, f64)] {
        let from = if g == 0 { 0 } else { self.groups[g - 1] };
        &self.entries[from..self.groups[g]]
    }

    /// Calls `column(column, entries)` for every column that group `g` writes
    /// into the rows `keep`. Only values of the same element may cancel: a
    /// resistance and the dependent source that takes its current back stay in
    /// the sums, where the examination of the matrix (`crate::unique`) sees
    /// them. `work` is empty again after it.
    fn columns(
        &self,
        g: usize,
        work: &mut Work,
        keep: impl Fn(usize) -> bool,
        mut column: impl FnMut(usize, &[(usize, f64)]),
    ) {
        let Work(own, rows) = work;
        own.extend(self.group(g).iter().filter(|e| e.2 != 0.0 && keep(e.0)));
        own.sort_by_key(|e| e.1);
        for c in own.chunk_by(|a, b| a.1 == b.1) {
            rows.clear();
            rows.extend(c.iter().map(|e| (e.0, e.2)));
            column(c[0].1, rows);
        }
        own.clear();
    }
}

/// The buffers of `Written::columns`.
#[derive(Default)]
struct Work(Vec<(usize, usize, f64)>, Vec<(usize, f64)>);

/// The equation of the charge of the nodes `members`, in place of row `row`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Charge {
    pub row: usize,
    /// Sorted.
    pub members: Vec<usize>,
    /// Currents that their own equation alone fixes (that of an open switch):
    /// the unknown and its coefficient in the sum over that in its equation.
    /// They stand in the right-hand side.
    pub fixed: Vec<(usize, f64)>,
}

/// The coefficient of every current that its own equation alone fixes, 0
/// elsewhere.
fn fixed_currents(entries: &[(usize, usize, f64)], is_voltage: &[bool]) -> Vec<f64> {
    let mut own: Vec<f64> = is_voltage.iter().map(|_| 0.0).collect();
    for &(row, col, v) in entries {
        if !is_voltage[row] && row == col {
            own[row] += v;
        }
    }
    for &(row, col, v) in entries {
        if row != col && v != 0.0 {
            own[row] = 0.0;
        }
    }
    own
}

/// What joins two nodes (or a node and gnd, `n`).
struct Join {
    a: usize,
    b: usize,
    /// Infinite for a branch without a resistance.
    strength: f64,
    /// The magnitude of its entries.
    entry: f64,
    capacitive: bool,
}

/// The pairs (+v, -v) of a column cancel; calls `pair(row, row, |v|)` for
/// each and `single(row, v)` for what is left. A value takes the latest
/// unmatched one of the opposite sign.
fn cancel(
    column: &[(usize, f64)],
    mut pair: impl FnMut(usize, usize, f64),
    mut single: impl FnMut(usize, f64),
) {
    let mut open: Vec<(usize, f64)> = Vec::with_capacity(column.len());
    for &(row, v) in column {
        match open.iter().rposition(|&(_, o)| o == -v) {
            Some(k) => {
                let (other, _) = open.remove(k);
                pair(other, row, v.abs());
            }
            None => open.push((row, v)),
        }
    }
    for (row, v) in open {
        single(row, v);
    }
}

/// The most entries of an element that `left_over` takes.
const FEW: usize = 64;

/// What `cancel` leaves of every column of `Written::columns`, in the same order,
/// without sorting what cancels: the column and the value of each.
fn left_over(
    entries: &[(usize, usize, f64)],
    keep: impl Fn(usize) -> bool,
    left: &mut Vec<(usize, f64)>,
) {
    left.clear();
    for &(row, col, v) in entries {
        if v != 0.0 && keep(row) {
            match left.iter().rposition(|&(c, o)| c == col && o == -v) {
                Some(k) => {
                    left.remove(k);
                }
                None => left.push((col, v)),
            }
        }
    }
    left.sort_by_key(|l| l.0);
}

/// The ports of the elements that do not join them to each other.
pub(crate) fn ports(elements: &[Box<dyn Element>]) -> Vec<Port> {
    let ports = elements.iter().filter_map(|e| e.isolated_ports());
    ports.flatten().collect()
}

/// The root of the set of `k`.
fn at(root: &mut [usize], mut k: usize) -> usize {
    while root[k] != k {
        root[k] = root[root[k]];
        k = root[k];
    }
    k
}

/// What joins the nodes; `ports` as for `find`.
fn joins(written: &Written, ports: &[Port], is_voltage: &[bool]) -> Vec<Join> {
    let entries = &written.entries;
    let n = is_voltage.len();
    let mut joins: Vec<Join> = Vec::new();
    let fixed = fixed_currents(entries, is_voltage);
    let mut of_ports = vec![false; n];
    for &(a, b, current) in ports {
        let Some(k) = current else { continue };
        of_ports[k] = true;
        if a != b {
            joins.push(Join {
                a: a.unwrap_or(n),
                b: b.unwrap_or(n),
                strength: f64::INFINITY,
                entry: 1.0,
                capacitive: false,
            });
        }
    }
    let mut work = Work::default();
    for g in 0..written.groups.len() {
        let capacitive = written.groups[g] > written.conductive;
        let voltage = |r: usize| is_voltage[r];
        written.columns(g, &mut work, voltage, |col, column| {
            if fixed[col] != 0.0 || of_ports[col] {
                return;
            }
            let ideal = !is_voltage[col];
            let strength = |v: f64| if ideal { f64::INFINITY } else { v };
            let mut singles = Vec::new();
            cancel(
                column,
                |a, b, v| {
                    if a != b && (ideal || a == col || b == col) {
                        joins.push(Join {
                            a,
                            b,
                            strength: strength(v),
                            entry: v,
                            capacitive,
                        });
                    }
                },
                |a, v| singles.push((a, v.abs())),
            );
            // A mutual term or a dependent source that is not paired is no join
            // to gnd of its row unless it is in the column of the row itself.
            for (a, v) in singles {
                if ideal || a == col {
                    joins.push(Join {
                        a,
                        b: n,
                        strength: strength(v),
                        entry: v,
                        capacitive,
                    });
                }
            }
        });
    }
    joins
}

/// The nodes (and gnd, the last) that something other than capacitances joins
/// to gnd.
fn held(joins: &[Join], n: usize) -> Vec<bool> {
    let mut root: Vec<usize> = (0..=n).collect();
    for j in joins.iter().filter(|j| !j.capacitive) {
        let (a, b) = (at(&mut root, j.a), at(&mut root, j.b));
        root[b] = a;
    }
    let gnd = at(&mut root, n);
    (0..=n).map(|k| at(&mut root, k) == gnd).collect()
}

/// What the elements whose entries stay the same in a run (`written`) and the least
/// that others conduct (`ranges`) say of the sets in every state.
pub(crate) struct Support {
    /// Nothing but capacitances may join some node to gnd.
    pub floats: bool,
    /// Every set of nodes is joined to the rest at least this strongly: no more
    /// than the weakest join on the strongest way from any node to gnd.
    least: f64,
    /// The largest entry that those elements can write for a join.
    most: f64,
}

impl Support {
    pub fn new(written: &Written, ports: &[Port], ranges: &[Range], is_voltage: &[bool]) -> Self {
        let n = is_voltage.len();
        let mut joins = joins(written, ports, is_voltage);
        let mut most = joins.iter().fold(0.0_f64, |m, j| m.max(j.entry));
        for r in ranges {
            most = most.max(r.most);
            if r.least > 0.0 {
                joins.push(Join {
                    a: r.a.unwrap_or(n),
                    b: r.b.unwrap_or(n),
                    strength: r.least,
                    entry: r.most,
                    capacitive: false,
                });
            }
        }
        let held = held(&joins, n);
        joins.sort_by(|x, y| y.strength.total_cmp(&x.strength));
        let mut root: Vec<usize> = (0..=n).collect();
        // The nodes that no way joins to gnd yet.
        let mut left = is_voltage.iter().filter(|v| **v).count();
        let mut size: Vec<usize> = is_voltage.iter().map(|v| usize::from(*v)).collect();
        size.push(0);
        let mut least = f64::INFINITY;
        for j in &joins {
            if left == 0 {
                break;
            }
            let (a, b, gnd) = (at(&mut root, j.a), at(&mut root, j.b), at(&mut root, n));
            if a == b {
                continue;
            }
            least = j.strength;
            if a == gnd || b == gnd {
                left -= size[a + b - gnd];
            }
            root[b] = a;
            size[a] += size[b];
        }
        Support {
            floats: (0..n).any(|k| is_voltage[k] && !held[k]),
            least: if left == 0 { least } else { 0.0 },
            most,
        }
    }

    /// Whether a set can be held `HELD_RATIO` times more weakly than it is joined
    /// where the other elements write entries up to `other`.
    pub fn weak(&self, other: f64) -> bool {
        self.least * HELD_RATIO < self.most.max(other)
    }
}

/// The floating sets of the matrix that `entries` write, each with the row
/// its sum takes (`fixed` left empty). Kruskal's algorithm over what joins
/// the nodes, the strongest first: when two sets are joined by something
/// `RATIO` times weaker than what lies within one of them, that one floats.
/// A set inside a floating set can float itself. `candidates` holds the
/// rows of a set that are independent of the sums taken so far.
///
/// A set that something other than capacitances (`entries` before `conductive`)
/// joins to gnd is looked into only with `held_too`, and from `HELD_RATIO` on:
/// most sets held through blocking diodes stay as they are, and so does a circuit
/// without such a set, to the last bit.
/// `ports` are the ports of the elements that do not join them to each other
/// (`Element::isolated_ports`): their coefficients alone do not tell the
/// windings of an ideal transformer 1:1 apart.
pub(crate) fn find(
    written: &Written,
    ports: &[Port],
    is_voltage: &[bool],
    held_too: bool,
) -> Vec<Charge> {
    let n = is_voltage.len();
    let mut joins = joins(written, ports, is_voltage);
    let mut held = held(&joins, n);
    if !held_too && (0..n).all(|k| held[k] || !is_voltage[k]) {
        return Vec::new();
    }
    joins.sort_by(|x, y| y.strength.total_cmp(&x.strength));
    // The magnitude of the row of every node, to choose the row to replace.
    let mut size = vec![0.0_f64; n + 1];
    for &(row, _, v) in &written.entries {
        size[row] = size[row].max(v.abs());
    }
    let mut root: Vec<usize> = (0..=n).collect();
    let mut members: Vec<Vec<usize>> = (0..=n).map(|k| vec![k]).collect();
    let mut candidates = members.clone();
    let mut largest = vec![0.0_f64; n + 1];
    let mut charges: Vec<Charge> = Vec::new();
    for j in &joins {
        let (a, b) = (at(&mut root, j.a), at(&mut root, j.b));
        if a == b {
            largest[a] = largest[a].max(j.entry);
            continue;
        }
        for s in [a, b] {
            let ratio = if held[s] { HELD_RATIO } else { RATIO };
            if (held[s] && !held_too)
                || members[s].len() < 2
                || j.strength * ratio >= largest[s]
                || at(&mut root, n) == s
            {
                continue;
            }
            let row = *candidates[s]
                .iter()
                .max_by(|x, y| size[**x].total_cmp(&size[**y]))
                .expect("a set has a candidate");
            let mut m = members[s].clone();
            m.sort_unstable();
            charges.retain(|c| c.row != row);
            charges.push(Charge {
                row,
                members: m,
                fixed: Vec::new(),
            });
            candidates[s] = vec![row];
        }
        root[b] = a;
        held[a] |= held[b];
        largest[a] = largest[a].max(largest[b]).max(j.entry);
        let (m, c) = (
            std::mem::take(&mut members[b]),
            std::mem::take(&mut candidates[b]),
        );
        members[a].extend(m);
        candidates[a].extend(c);
    }
    charges.sort_by_key(|c| c.row);
    charges
}

/// Puts the sums into the entries. An entry that is 0 (the slope of a
/// characteristic where its current is constant) says nothing of what its element
/// writes to the right-hand side: that of the sum (`put`) asks no entry.
pub(crate) fn replace(written: &mut Written, charges: &mut [Charge], is_voltage: &[bool]) {
    let own = fixed_currents(&written.entries, is_voltage);
    // The charges that hold each node.
    let mut holding: Vec<Vec<usize>> = vec![Vec::new(); is_voltage.len()];
    for (k, c) in charges.iter().enumerate() {
        for &m in &c.members {
            holding[m].push(k);
        }
    }
    let mut sums = vec![Vec::new(); charges.len()];
    let mut work = Work::default();
    let mut touched: Vec<usize> = Vec::new();
    let mut left = Vec::new();
    for g in 0..written.groups.len() {
        // An element sums to nothing where it writes into no member, and so does a
        // conductance between two nodes that the same sets hold.
        if let &[(a, c, g), (b, d, h), ab, ba] = written.group(g) {
            let conductance = (a, b, g) == (c, d, h) && ab == (a, b, -g) && ba == (b, a, -g);
            if conductance && holding[a] == holding[b] {
                continue;
            }
        }
        touched.clear();
        for e in written.group(g) {
            for &k in &holding[e.0] {
                if !touched.contains(&k) {
                    touched.push(k);
                }
            }
        }
        for &k in &touched {
            let row = charges[k].row;
            let fixed = &mut charges[k].fixed;
            let inside = |r: usize| holding[r].contains(&k);
            let mut single = |col: usize, v: f64| {
                if own[col] != 0.0 {
                    fixed.push((col, v / own[col]));
                } else {
                    sums[k].push((row, col, v));
                }
            };
            if written.group(g).len() <= FEW {
                left_over(written.group(g), inside, &mut left);
                left.iter().for_each(|&(col, v)| single(col, v));
                continue;
            }
            written.columns(g, &mut work, inside, |col, column| {
                cancel(column, |_, _, _| {}, |_, v| single(col, v));
            });
        }
    }
    let mut taken = vec![false; is_voltage.len()];
    for c in charges.iter() {
        taken[c.row] = true;
    }
    written.entries.retain(|&(row, ..)| !taken[row]);
    written.entries.extend(sums.into_iter().flatten());
}

thread_local! {
    static SUMS: std::cell::Cell<Vec<f64>> = const { std::cell::Cell::new(Vec::new()) };
}

/// Puts the sums over the members into the right-hand side `b`, in the rows
/// that the charges replaced: of everything that is written there, by whatever
/// element or link and in whatever state, so that nothing can be left out. `b`
/// and `roundings` together are what the elements wrote (`Keeping`): what flows
/// from one member to another stands in both with either sign, and cancels but
/// for the square of the machine epsilon of it. The currents that their own
/// equation fixes are taken off.
pub(crate) fn put(charges: &[Charge], b: &mut [f64], roundings: &mut [f64]) {
    let mut sums = SUMS.take();
    sums.clear();
    // All of them first: a member of one set can have the row of another.
    for c in charges {
        let mut sum = crate::linalg::Compensated::default();
        for &m in &c.members {
            sum.add(b[m]);
            sum.add(roundings[m]);
        }
        for &(k, a) in &c.fixed {
            sum.add(-a * b[k]);
        }
        sums.push(sum.value());
    }
    for (c, &v) in charges.iter().zip(&sums) {
        (b[c.row], roundings[c.row]) = (v, 0.0);
    }
    SUMS.set(sums);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(elements: &[&[(usize, usize, f64)]], capacitances: usize) -> Written {
        let mut w = Written::default();
        for (k, e) in elements.iter().enumerate() {
            if k + capacitances == elements.len() {
                w.conductive = w.entries.len();
            }
            w.entries.extend_from_slice(e);
            w.groups.push(w.entries.len());
        }
        w
    }

    fn branch(a: usize, b: usize, g: f64) -> [(usize, usize, f64); 4] {
        [(a, a, g), (a, b, -g), (b, a, -g), (b, b, g)]
    }

    fn row(w: &Written, r: usize, col: usize) -> Vec<f64> {
        let at = w.entries.iter().filter(|e| e.0 == r && e.1 == col);
        at.map(|e| e.2).collect()
    }

    /// Two pairs of 1e5 S (0-1 and 2-3) joined by 1e-6 S, each with 1e-9 S of
    /// capacitance to gnd at its first node, and `held` from 3 to gnd.
    fn pairs(held: f64) -> Written {
        let (a, b) = (branch(0, 1, 1e5), branch(2, 3, 1e5));
        let c = branch(1, 2, 1e-6);
        let held = [(3, 3, held)];
        written(&[&a, &b, &c, &held, &[(0, 0, 1e-9)], &[(2, 2, 1e-9)]], 2)
    }

    #[test]
    fn a_floating_set_and_one_inside_it_take_a_sum_each() {
        let mut w = pairs(0.0);
        let mut c = find(&w, &[], &[true; 4], false);
        assert_eq!(c.len(), 2, "{c:?}");
        replace(&mut w, &mut c, &[true; 4]);
        for c in &c {
            // Nothing of the 1e5 S is left in a sum, not even its rounding.
            let all: Vec<f64> = (0..4).flat_map(|col| row(&w, c.row, col)).collect();
            assert!(all.iter().all(|v| v.abs() <= 1e-6), "{all:?}");
        }
    }

    #[test]
    fn a_set_with_a_conductance_to_gnd_stays_as_it_is() {
        let w = pairs(1e-3);
        assert!(find(&w, &[], &[true; 4], false).is_empty());
    }

    #[test]
    fn what_a_set_that_is_held_joins_is_held_too() {
        // 1e5 S between 0 and 1, which only 1 S of a capacitance joins to 2; 1e-5 S
        // hold 2. The three together are held, whichever way the capacitance points.
        for (a, b) in [(1, 2), (2, 1)] {
            let (pair, c) = (branch(0, 1, 1e5), branch(a, b, 1.0));
            let w = written(&[&pair, &[(2, 2, 1e-5)], &c], 1);
            assert!(find(&w, &[], &[true; 3], false).is_empty());
            assert!(find(&w, &[], &[true; 3], true).is_empty());
        }
    }

    #[test]
    fn a_set_that_a_small_conductance_alone_holds_floats_from_the_ratio_on() {
        // 1e5 S inside, `held` from 3 to gnd; the 1e-6 S between the pairs
        // are weak enough for the first pair, which nothing else holds.
        let sets = |held, held_too| find(&pairs(held), &[], &[true; 4], held_too).len();
        assert_eq!([sets(1e-7, true), sets(1e-7, false)], [1, 0]);
        assert_eq!(sets(1e-5, true), 0);
    }

    #[test]
    fn support_is_the_weakest_join_on_the_strongest_way_to_gnd() {
        let weak = |elements: &[&[(usize, usize, f64)]], ranges: &[Range], other: f64| {
            // No capacitance: the last element writes nothing.
            let w = written(&[elements, &[&[]]].concat(), 1);
            let s = Support::new(&w, &[], ranges, &[true; 2]);
            (s.floats, s.weak(other))
        };
        let pair = branch(0, 1, 1e5);
        // 1e10 and 1e12 times weaker than the 1e5 S; the second node to be reached
        // is the one that hangs on the weak join.
        let (some, little) = ([(1, 1, 1e-5)], [(1, 1, 1e-7)]);
        assert_eq!(weak(&[&pair, &some], &[], 0.0), (false, false));
        assert_eq!(weak(&[&pair, &little], &[], 0.0), (false, true));
        let far = branch(0, 1, 1e-7);
        assert_eq!(weak(&[&[(0, 0, 1e5)], &far], &[], 0.0), (false, true));
        // Another way to gnd that is strong enough.
        let other_way = [(0, 0, 1.0)];
        assert_eq!(
            weak(&[&pair, &little, &other_way], &[], 0.0),
            (false, false)
        );
        // Nothing reaches gnd.
        assert_eq!(weak(&[&pair], &[], 0.0), (true, true));
        // The largest entry can be one of an element that changes: of one that says
        // between what bounds, or of another (`other`).
        let range = |least, most| Range {
            a: Some(1),
            b: None,
            least,
            most,
        };
        let held = [&pair[..], &some[..]];
        assert_eq!(weak(&held, &[range(0.0, 1.0)], 0.0), (false, false));
        assert_eq!(weak(&held, &[range(0.0, 1e7)], 0.0), (false, true));
        assert_eq!(weak(&held, &[], 1e7), (false, true));
        // What such an element conducts at least holds a node, too.
        assert_eq!(weak(&[&pair], &[range(1e-5, 1.0)], 0.0), (false, false));
        assert_eq!(weak(&[&pair], &[range(1e-7, 1.0)], 0.0), (false, true));
        assert_eq!(weak(&[&pair], &[range(0.0, 1.0)], 0.0), (true, true));
    }

    #[test]
    fn what_cancels_leaves_the_same_with_and_without_sorting() {
        let mut state = 1_u64;
        let mut draw = |n: u64| {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            ((state >> 33) % n) as usize
        };
        let (mut work, mut left, mut some) = (Work::default(), Vec::new(), 0);
        for _ in 0..2000 {
            let value = [1.0, -1.0, 2.0, -2.0, 0.0];
            let entries: Vec<_> = (0..draw(14))
                .map(|_| (draw(4), draw(3), value[draw(5)]))
                .collect();
            let w = written(&[&entries], 0);
            let mut sorted = Vec::new();
            w.columns(
                0,
                &mut work,
                |r| r != 3,
                |col, column| {
                    cancel(column, |_, _, _| {}, |_, v| sorted.push((col, v)));
                },
            );
            left_over(&entries, |r| r != 3, &mut left);
            assert_eq!(left, sorted, "{entries:?}");
            some += usize::from(left.len() > 2);
        }
        assert!(some > 500);
    }

    #[test]
    fn values_of_two_elements_that_cancel_stay_in_the_sum() {
        // 1e3 S from 0 to 2 and a source that takes its current back.
        let (a, g, back) = (branch(0, 1, 1e5), branch(0, 2, 1e3), branch(0, 2, -1e3));
        let mut w = written(&[&a, &g, &back, &[(2, 2, 1.0)], &[(0, 0, 1e-9)]], 1);
        let mut c = vec![Charge {
            row: 1,
            members: vec![0, 1],
            fixed: Vec::new(),
        }];
        replace(&mut w, &mut c, &[true; 3]);
        assert_eq!(row(&w, 1, 0), [1e3, -1e3, 1e-9]);
        assert!(row(&w, 1, 1).is_empty());
    }

    #[test]
    fn a_current_that_its_own_equation_fixes_stands_in_the_right_hand_side() {
        // The current 2 leaves node 0 and 4 i = 6 fixes it.
        let a = branch(0, 1, 1e5);
        let mut w = written(&[&a, &[(0, 2, 1.0), (2, 2, 4.0)], &[(0, 0, 1e-9)]], 1);
        let voltage = [true, true, false];
        let mut c = find(&w, &[], &voltage, false);
        assert_eq!(c.len(), 1, "{c:?}");
        replace(&mut w, &mut c, &voltage);
        assert!(row(&w, c[0].row, 2).is_empty());
        let mut b = [0.0, 0.0, 6.0];
        put(&c, &mut b, &mut [0.0; 3]);
        assert_eq!(b[c[0].row], -1.5);
    }

    #[test]
    fn a_right_hand_side_is_the_sum_of_all_that_the_members_hold() {
        // Of a set within another one, too, whose row the first one takes: 1e16 A
        // from 0 to 1 cancel, and 3 A into 0 and 0.25 A into 2 stay.
        let charge = |row, members| Charge {
            row,
            members,
            fixed: Vec::new(),
        };
        let c = [charge(0, vec![0, 1]), charge(1, vec![0, 1, 2])];
        let (mut b, mut roundings) = ([0.0; 3], [0.0; 3]);
        let mut rhs = crate::linalg::Keeping::new(&mut b, &mut roundings);
        for (k, v) in [(0, 3.0), (0, -1e16), (1, 1e16), (2, 0.25)] {
            crate::linalg::AddTo::add_to(&mut rhs, k, v);
        }
        put(&c, &mut b, &mut roundings);
        assert_eq!((b, roundings), ([3.0, 3.25, 0.25], [0.0; 3]));
    }

    #[test]
    fn the_windings_of_an_ideal_transformer_one_to_one_are_told_apart() {
        // V0 - (V1 - V2) = 0 with current 3; 1e5 S from 1 to 2, 1e-9 S at 2.
        let t = [
            (0, 3, 1.0),
            (1, 3, -1.0),
            (2, 3, 1.0),
            (3, 0, 1.0),
            (3, 1, -1.0),
            (3, 2, 1.0),
        ];
        let w = written(
            &[&[(0, 0, 1.0)], &t, &branch(1, 2, 1e5), &[(2, 2, 1e-9)]],
            1,
        );
        let voltage = [true, true, true, false];
        let ports = [(Some(0), None, Some(3)), (Some(1), Some(2), Some(3))];
        let c = find(&w, &ports, &voltage, false);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].members, [1, 2]);
    }
}
