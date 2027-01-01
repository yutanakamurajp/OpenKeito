//! The capacitors beside each diode that a switch charges when it opens (ADR 0064): found once,
//! before the first step.

use std::collections::BTreeMap;

use super::parts::Layout;
use crate::element::{Element, Hold, Node};

/// The capacitors on a way from the anode of a diode to its cathode, each with whether the
/// way enters it at its first terminal; empty without such a way. Between them lie voltage
/// sources alone, and one resistor at most: where a switch acts the voltage of the diode
/// moves as much as theirs do together.
pub(super) type Snubber = Vec<(usize, bool)>;

/// A node beside another: the element between them, whether that is a capacitor (or a voltage
/// source), and whether the way there enters it at its first terminal.
#[derive(Clone, Copy, Default)]
struct Beside {
    to: usize,
    element: usize,
    capacitor: bool,
    first: bool,
}

/// An element that holds the voltage between two nodes of a part, or a resistor there.
type Held = (usize, (Node, Node, Hold));

/// The `Snubber` of each of `diodes`. A thyristor has none, and no diode in a part with a
/// gap: these conduct on once they do, and are asked with trial steps of their own. The
/// nodes are numbered within the part of an element: only those of its own part count.
pub(super) fn snubbers(
    elements: &[Box<dyn Element>],
    layout: &Layout,
    diodes: &[usize],
) -> Vec<Snubber> {
    let mut found = vec![Vec::new(); diodes.len()];
    if diodes.is_empty() {
        return found;
    }
    let ascending = || {
        let mut asked: Vec<(usize, usize)> = (diodes.iter().enumerate())
            .filter(|&(_, &d)| !elements[d].reads_signals())
            .map(|(k, &d)| (d, k))
            .collect();
        asked.sort_unstable();
        asked
    };
    let mut asked = None;
    for part in &layout.parts {
        let range = part.elements.clone();
        if range.clone().any(|i| elements[i].damps_after_closing()) {
            continue;
        }
        let asked = asked.get_or_insert_with(ascending);
        let from = asked.partition_point(|a| a.0 < range.start);
        let to = asked.partition_point(|a| a.0 < range.end);
        if from == to {
            continue;
        }
        let held: Vec<Held> = range
            .filter_map(|i| Some((i, elements[i].holds()?)))
            .collect();
        // Without a capacitor every way is empty.
        if held.iter().all(|h| h.1 .2 != Hold::Capacitor) {
            continue;
        }
        let ends: Vec<_> = (asked[from..to].iter())
            .filter_map(|&(d, k)| Some((k, elements[d].terminals()?)))
            .collect();
        let mut ways = Ways::new(&held, ends.iter().map(|e| e.1));
        for (k, ends) in ends {
            found[k] = ways.way(ends);
        }
    }
    found
}

/// Where a search has come to a node: after how many elements (from 1; 0: not yet), from which
/// node and over which of its `Beside`, and its place among the nodes reached.
#[derive(Clone, Copy, Default)]
struct Reached {
    level: usize,
    from: usize,
    over: usize,
    place: usize,
}

/// The nodes a search has reached in their order, and from where on those of the last level lie.
#[derive(Default)]
struct Front {
    nodes: Vec<usize>,
    last: usize,
}

/// The capacitors, voltage sources and resistors of a part, for the ways between its nodes.
/// Set up once, so that a way costs what lies near its ends and not the whole part.
struct Ways {
    /// The nodes beside node `n` are `beside[starts[n]..starts[n + 1]]`, in the order of the
    /// elements.
    starts: Vec<usize>,
    beside: Vec<Beside>,
    /// The set of nodes joined by capacitors and sources that a node is in.
    set: Vec<usize>,
    /// The least resistor between two sets (the last of equal ones), under their numbers in
    /// ascending order.
    least: BTreeMap<(usize, usize), (usize, usize, f64)>,
    /// What the searches from the two ends have reached, empty between two ways.
    reached: [Vec<Reached>; 2],
    fronts: [Front; 2],
}

impl Ways {
    /// `ends`: the nodes that will be asked for.
    fn new(held: &[Held], ends: impl Iterator<Item = (Node, Node)>) -> Ways {
        let pairs = held.iter().map(|&(_, (a, b, _))| (a, b)).chain(ends);
        let n = pairs.map(|(a, b)| index(a).max(index(b)) + 1);
        let n = n.max().unwrap_or(0);
        let joins = |h: &&Held| !matches!(h.1 .2, Hold::Resistor(_));
        let mut starts = vec![0; n + 1];
        for &(_, (a, b, _)) in held.iter().filter(joins) {
            starts[index(a)] += 1;
            starts[index(b)] += 1;
        }
        let mut sum = 0;
        for start in &mut starts {
            sum += *start;
            *start = sum;
        }
        // Filled from the back: each start comes down to its first entry.
        let mut beside = vec![Beside::default(); sum];
        for &(element, (a, b, hold)) in held.iter().filter(joins).rev() {
            for (at, to, first) in [(b, a, false), (a, b, true)] {
                let start = &mut starts[index(at)];
                *start -= 1;
                beside[*start] = Beside {
                    to: index(to),
                    element,
                    capacitor: hold == Hold::Capacitor,
                    first,
                };
            }
        }
        let mut set = vec![usize::MAX; n];
        let mut next = Vec::new();
        for node in 0..n {
            if set[node] != usize::MAX {
                continue;
            }
            set[node] = node;
            next.push(node);
            while let Some(at) = next.pop() {
                for b in &beside[starts[at]..starts[at + 1]] {
                    if set[b.to] == usize::MAX {
                        set[b.to] = node;
                        next.push(b.to);
                    }
                }
            }
        }
        let mut least = BTreeMap::<_, (usize, usize, f64)>::new();
        for &(_, (p, q, hold)) in held {
            let (p, q) = (index(p), index(q));
            let Hold::Resistor(g) = hold else { continue };
            if set[p] == set[q] {
                continue;
            }
            let sets = (set[p].min(set[q]), set[p].max(set[q]));
            let known = least.entry(sets).or_insert((p, q, g));
            if g.total_cmp(&known.2).is_ge() {
                *known = (p, q, g);
            }
        }
        Ways {
            starts,
            beside,
            set,
            least,
            reached: [vec![Reached::default(); n], vec![Reached::default(); n]],
            fronts: Default::default(),
        }
    }

    /// The way from `a` to `b` over the capacitors and sources, and where there is none over
    /// the least of the resistors that joins two such ways (a larger one beside a snubber only
    /// leaks).
    fn way(&mut self, (a, b): (Node, Node)) -> Snubber {
        let (a, b) = (index(a), index(b));
        let (set_a, set_b) = (self.set[a], self.set[b]);
        if set_a == set_b {
            return self.shortest(a, b);
        }
        let sets = (set_a.min(set_b), set_a.max(set_b));
        let Some(&(p, q, _)) = self.least.get(&sets) else {
            return Vec::new();
        };
        let (p, q) = if self.set[p] == set_a { (p, q) } else { (q, p) };
        let mut found = self.shortest(a, p);
        found.extend((self.shortest(b, q).into_iter()).map(|(c, first)| (c, !first)));
        found
    }

    /// The capacitors on the shortest way from `a` to `b` of the same set, from `b` back; of
    /// ways of one length the first in the order of the elements, compared from `a` on. The
    /// search goes on from the end with fewer elements at its last nodes: a bus with an element
    /// to every converter is then mostly not gone through for each of them.
    fn shortest(&mut self, a: usize, b: usize) -> Snubber {
        if a == b {
            return Vec::new();
        }
        for (side, node) in [(0, a), (1, b)] {
            self.reached[side][node].level = 1;
            self.fronts[side].nodes.push(node);
        }
        let met = loop {
            let [work_a, work_b] = [0, 1].map(|side| {
                let front = &self.fronts[side];
                let beside = |&n: &usize| self.starts[n + 1] - self.starts[n];
                front.nodes[front.last..].iter().map(beside).sum::<usize>()
            });
            let met = if work_a <= work_b {
                self.on_from_a()
            } else {
                self.on_from_b()
            };
            if let Some(met) = met {
                break met;
            }
        };
        let mut found = Vec::new();
        let capacitor = |over: usize| {
            let beside = &self.beside[over];
            beside.capacitor.then_some((beside.element, beside.first))
        };
        let mut node = met;
        while node != b {
            let reached = self.reached[1][node];
            found.extend(capacitor(reached.over).map(|(c, first)| (c, !first)));
            node = reached.from;
        }
        found.reverse();
        node = met;
        while node != a {
            let reached = self.reached[0][node];
            found.extend(capacitor(reached.over));
            node = reached.from;
        }
        for (front, reached) in self.fronts.iter_mut().zip(&mut self.reached) {
            for node in front.nodes.drain(..) {
                reached[node] = Reached::default();
            }
            front.last = 0;
        }
        found
    }

    /// One level more from `a`: each node keeps the first way to it. The first node that the
    /// search from `b` has reached too is on the way looked for.
    fn on_from_a(&mut self) -> Option<usize> {
        let front = &mut self.fronts[0];
        let last = front.last..front.nodes.len();
        front.last = last.end;
        for at in last {
            let from = front.nodes[at];
            let level = self.reached[0][from].level + 1;
            for over in self.starts[from]..self.starts[from + 1] {
                let to = self.beside[over].to;
                if self.reached[0][to].level != 0 {
                    continue;
                }
                self.reached[0][to] = Reached {
                    level,
                    from,
                    over,
                    place: front.nodes.len(),
                };
                front.nodes.push(to);
                if self.reached[1][to].level != 0 {
                    return Some(to);
                }
            }
        }
        None
    }

    /// One level more from `b`: each node keeps the first element on from it towards `b`. Of the
    /// nodes that the search from `a` has reached too, the first there is on the way looked for.
    fn on_from_b(&mut self) -> Option<usize> {
        let front = &mut self.fronts[1];
        let last = front.last..front.nodes.len();
        front.last = last.end;
        for at in last {
            let from = front.nodes[at];
            let level = self.reached[1][from].level + 1;
            for over in self.starts[from]..self.starts[from + 1] {
                let Beside { to, element, .. } = self.beside[over];
                let known = &mut self.reached[1][to];
                if known.level == 0 {
                    front.nodes.push(to);
                } else if known.level != level || self.beside[known.over].element < element {
                    continue;
                }
                *known = Reached {
                    level,
                    from,
                    over,
                    place: 0,
                };
            }
        }
        let both = |n: &&usize| self.reached[0][**n].level != 0;
        let met = front.nodes[front.last..].iter().filter(both);
        met.min_by_key(|&&n| self.reached[0][n].place).copied()
    }
}

/// The place of a node in the lists of `Ways`: ground is the first.
fn index(node: Node) -> usize {
    node.map_or(0, |n| n + 1)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};

    use super::{Held, Snubber, Ways};
    use crate::element::{Hold, Node};

    type Beside = (Node, Option<(usize, bool)>);

    /// The ways as they were first written: both ends are searched to the last node, and every
    /// resistor is looked at.
    fn whole(held: &[Held], ends: (Node, Node)) -> Snubber {
        let mut beside = BTreeMap::<Node, Vec<Beside>>::new();
        let mut resistors = Vec::new();
        for &(i, (a, b, hold)) in held {
            if let Hold::Resistor(g) = hold {
                resistors.push((a, b, g));
                continue;
            }
            let c = |first| (hold == Hold::Capacitor).then_some((i, first));
            beside.entry(a).or_default().push((b, c(true)));
            beside.entry(b).or_default().push((a, c(false)));
        }
        way(ends, &beside, &resistors)
    }

    fn way(
        (a, b): (Node, Node),
        held: &BTreeMap<Node, Vec<Beside>>,
        resistors: &[(Node, Node, f64)],
    ) -> Snubber {
        let reach = |from: Node| {
            let mut reached = BTreeMap::from([(from, (from, None))]);
            let mut next = VecDeque::from([from]);
            while let Some(node) = next.pop_front() {
                for &(to, c) in held.get(&node).into_iter().flatten() {
                    let known = reached.len();
                    reached.entry(to).or_insert((node, c));
                    if reached.len() > known {
                        next.push_back(to);
                    }
                }
            }
            reached
        };
        let back = |reached: &BTreeMap<Node, Beside>, mut node: Node| {
            let mut found = Vec::new();
            while reached[&node].0 != node {
                found.extend(reached[&node].1);
                node = reached[&node].0;
            }
            found
        };
        let from_a = reach(a);
        if from_a.contains_key(&b) {
            return back(&from_a, b);
        }
        let from_b = reach(b);
        let joins = |&(p, q, g): &(Node, Node, f64)| {
            let across = |p, q| from_a.contains_key(&p) && from_b.contains_key(&q);
            let turned = || across(q, p).then_some((q, p, g));
            across(p, q).then_some((p, q, g)).or_else(turned)
        };
        let least = |x: &(Node, Node, f64), y: &(Node, Node, f64)| x.2.total_cmp(&y.2);
        let Some((p, q, _)) = resistors.iter().filter_map(joins).max_by(least) else {
            return Vec::new();
        };
        let mut found = back(&from_a, p);
        found.extend((back(&from_b, q).into_iter()).map(|(c, first)| (c, !first)));
        found
    }

    /// A sequence of numbers of its own (xorshift), so that a network stays the same.
    struct Draw(u64);

    impl Draw {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % n
        }
    }

    /// Networks with elements side by side, with both ends at one node, with buses, with nodes
    /// that no element touches and with equal resistors: the ways between all nodes are, with
    /// the order and the directions of their capacitors, those of `whole`.
    #[test]
    fn the_ways_are_those_of_a_search_of_the_whole_part() {
        let mut draw = Draw(0x9e37_79b9_7f4a_7c15);
        let (mut direct, mut over, mut long) = (0, 0, 0);
        for case in 0..3000 {
            let n = 2 + draw.below(11);
            let count = 1 + draw.below(2 * n);
            let (buses, share) = (draw.below(3), draw.below(5));
            let node = |draw: &mut Draw| {
                let n = if buses > 0 && draw.below(2) == 0 {
                    draw.below(buses)
                } else {
                    draw.below(n)
                };
                n.checked_sub(1)
            };
            let mut held: Vec<Held> = Vec::new();
            for i in 0..count {
                let hold = match draw.below(6) {
                    0 => Hold::Source,
                    k if k <= share => Hold::Resistor((1 + draw.below(3)) as f64),
                    _ => Hold::Capacitor,
                };
                held.push((3 * i + 1, (node(&mut draw), node(&mut draw), hold)));
            }
            let all = || (0..n + 1).map(|n| n.checked_sub(1));
            let ends: Vec<_> = all().flat_map(|a| all().map(move |b| (a, b))).collect();
            let mut ways = Ways::new(&held, ends.iter().copied());
            for ends in ends {
                let found = ways.way(ends);
                assert_eq!(
                    found,
                    whole(&held, ends),
                    "case {case}: {ends:?} of {held:?}"
                );
                let (a, b) = (super::index(ends.0), super::index(ends.1));
                direct += usize::from(ways.set[a] == ways.set[b] && !found.is_empty());
                over += usize::from(ways.set[a] != ways.set[b] && !found.is_empty());
                long += usize::from(found.len() > 3);
            }
        }
        assert!(
            direct > 5_000 && over > 5_000 && long > 1_000,
            "{direct} {over} {long}"
        );
    }

    /// Three parts between lines, the components of one between those of the others: the diodes
    /// are not in the order of the elements, and are the first and the last of their part. The
    /// numbers of the nodes start again in every part. No diode beside a gap and no thyristor
    /// has a capacitor to wait for.
    #[test]
    fn each_diode_is_searched_in_its_own_part() {
        let line = |name: &str, a: &str, b: &str| {
            format!(
                r#"{{"type": "bergeron_line", "name": "{name}", "nodes": [["{a}"], ["{b}"]],
                "length_km": 10.0, "per_km": {{"type": "matrix",
                "resistance_ohm_per_km": [[0.0]], "inductance_h_per_km": [[1e-3]],
                "capacitance_f_per_km": [[1e-8]]}}}}"#
            )
        };
        let two = |kind: &str, name: &str, a: &str, b: &str| {
            let value = match kind {
                "capacitor" => r#", "capacitance_f": 1e-9"#,
                "resistor" => r#", "resistance_ohm": 1.0"#,
                "thyristor" => r#", "gate": "g""#,
                "gap" => {
                    r#", "sparkover_voltage_v": 1e3, "characteristic": {"type": "power_law",
                    "reference_voltage_v": 1.0, "max_current_a": 1e3, "segments":
                    [{"coefficient_a": 1.0, "exponent": 4.0, "from_voltage_pu": 0.05}]}"#
                }
                _ => "",
            };
            let kind = if kind == "gap" {
                "nonlinear_resistor"
            } else {
                kind
            };
            format!(r#"{{"type": "{kind}", "name": "{name}", "nodes": ["{a}", "{b}"]{value}}}"#)
        };
        let components = [
            two("diode", "DZ1", "z", "gnd"),
            two("diode", "DX1", "x", "gnd"),
            two("diode", "DY1", "y", "gnd"),
            two("resistor", "RX", "x", "gnd"),
            two("capacitor", "CY", "gnd", "y"),
            two("capacitor", "CX", "x", "gnd"),
            two("capacitor", "CZ", "z", "gnd"),
            two("resistor", "RY", "y", "gnd"),
            two("resistor", "RZ", "z", "gnd"),
            two("gap", "GY", "z", "gnd"),
            two("thyristor", "TX", "x", "gnd"),
            line("L1", "x", "y"),
            line("L2", "y", "z"),
            two("diode", "DY2", "gnd", "y"),
            two("diode", "DX2", "gnd", "x"),
        ]
        .join(", ");
        let model = format!(
            r#"{{"format": "openkeito-model", "version": "0.24", "simulation": {{
            "time_step_s": 1e-6, "end_time_s": 1e-6, "initialization": "none",
            "partitioning": "every_line"}},
            "components": [{components}], "controls": [
            {{"type": "step", "name": "g", "time_s": 0.0, "before": 0.0, "after": 1.0}}]}}"#
        );
        let model = openkeito_model::load_str(&model).unwrap().model;
        let sim = crate::Simulator::from_model(&model).unwrap();
        assert_eq!(sim.layout.parts.len(), 3);
        assert!(!sim.diodes.is_sorted());
        let mut found: Vec<_> = (sim.diodes.iter().zip(&sim.snubbers))
            .map(|(&d, snubber)| {
                let named = |&(c, first): &(usize, bool)| (sim.elements[c].name(), first);
                let snubber: Vec<_> = snubber.iter().map(named).collect();
                (sim.elements[d].name(), snubber)
            })
            .collect();
        found.sort_unstable();
        let expected = [
            ("DX1", vec![("CX", true)]),
            ("DX2", vec![("CX", false)]),
            ("DY1", vec![("CY", false)]),
            ("DY2", vec![("CY", true)]),
            ("DZ1", vec![]),
            ("GY", vec![]),
            ("TX", vec![]),
        ];
        assert_eq!(found, expected);
    }
}
