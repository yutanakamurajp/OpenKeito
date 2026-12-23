//! Parts of a circuit that reach gnd only through capacitances (#309): a
//! secondary winding of an ideal transformer, or of a transformer whose
//! windings are coupled only magnetically, whose terminals have stray
//! capacitances to gnd and nothing else. The circuit equations fix the common
//! potential of such a part only through the conductances C / (alpha h) of
//! those capacitances, which may be 1e12 times smaller than the conductances
//! within the part: the rounding of the solution moves it at every step. The
//! solver refines the solutions of the parts of the circuit that hold one
//! (`openkeito-core`), and validation tells of them (W145).

use std::collections::BTreeMap;

use crate::check::Sets;
use crate::components::{Branch, DependentKind};
use crate::model::{Model, GROUND};

/// A set of nodes that the components other than capacitances connect to
/// each other but not to gnd, and that capacitances connect to the rest of
/// the circuit.
#[derive(Debug, Clone, PartialEq)]
pub struct FloatingIsland {
    /// The nodes of the island, sorted; those inside a component are written
    /// `<component>:<node>`.
    pub nodes: Vec<String>,
    /// The capacitances between the island and the rest of the circuit (gnd
    /// or other nodes): indices of `Model::components`, in their order.
    pub capacitors: Vec<usize>,
    /// The sum of those capacitances, in farad.
    pub capacitance_f: f64,
    /// The largest conductance of the components within the island, at the
    /// time step of the run (`ComponentSpec::conductance`), in siemens.
    pub conductance_s: f64,
}

/// An island counts when its largest conductance is at least this many times
/// C / time_step_s of its capacitances: the rounding of a solution then
/// moves its common potential by about 1e-16 times this ratio times its
/// voltages at every step, 1e-7 of them and more.
pub const ISLAND_RATIO: f64 = 1e9;

/// The floating islands of `model` in the states of its components at t = 0
/// whose largest conductance is at least `ISLAND_RATIO` times C / time_step_s
/// of the capacitances that connect them to the rest of the circuit.
///
/// Components connect the nodes of their branches (`ComponentSpec::branches`):
/// conductances (also those of blocking diodes and thyristors and of
/// inductances), ideal branches, ideal transformers, the outputs of voltage
/// sources and the sense ports of current-controlled sources. Capacitances
/// (`ComponentSpec::capacitance`), current sources, the outputs of
/// current sources and control ports connect nothing. A component that holds
/// its nodes to gnd without naming it (a line, `grounds_implicitly`) grounds
/// them. A set of a single node (the point between two capacitances in
/// series) is not an island: no conductance lies within it.
pub fn floating_islands(model: &Model) -> Vec<FloatingIsland> {
    let mut numbered = Numbered::default();
    let mut of = |name: &str| numbered.of(name);
    let mut joins: Vec<(usize, usize)> = Vec::new();
    let mut capacitors: Vec<(usize, f64, Vec<usize>)> = Vec::new();
    // The conductance of every other component, and one of its nodes.
    let mut conductances: Vec<(f64, usize)> = Vec::new();
    let h = model.simulation.time_step_s;
    for (i, c) in model.components.iter().enumerate() {
        let spec = c.spec();
        let nodes: Vec<usize> = c.node_names().iter().map(|n| of(n)).collect();
        if let Some(capacitance) = spec.capacitance() {
            capacitors.push((i, capacitance, nodes));
            continue;
        }
        if let (Some(g), Some(&n)) = (spec.conductance(h), nodes.first()) {
            conductances.push((g, n));
        }
        if spec.grounds_implicitly() {
            joins.extend(nodes.iter().map(|&n| (n, 0)));
            continue;
        }
        for branch in spec.branches(0.0) {
            let groups: Vec<Vec<&String>> = match &branch {
                Branch::Conductance(a, b) | Branch::Voltage(a, b) => vec![vec![a, b]],
                Branch::Constraint(terms) => constraint_groups(terms),
                Branch::Dependent {
                    kind,
                    input,
                    output,
                    ..
                } => match kind {
                    DependentKind::Vcvs => vec![output.iter().collect()],
                    DependentKind::Cccs => vec![input.iter().collect()],
                    DependentKind::Ccvs => vec![input.iter().chain(output.iter()).collect()],
                    DependentKind::Vccs => Vec::new(),
                },
            };
            for group in groups {
                let ends: Vec<usize> = group.into_iter().map(|n| of(n)).collect();
                for pair in ends.windows(2) {
                    joins.push((pair[0], pair[1]));
                }
            }
        }
    }
    let names = numbered.names;
    let mut sets = Sets::new(names.len());
    for (a, b) in joins {
        sets.join(a, b);
    }
    let ground = sets.find(0);
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 1..names.len() {
        let root = sets.find(n);
        if root != ground {
            members.entry(root).or_default().push(n);
        }
    }
    let mut islands = Vec::new();
    for (root, nodes) in members {
        if nodes.len() < 2 {
            continue;
        }
        let mut found = Vec::new();
        let mut capacitance_f = 0.0;
        for (i, c, ends) in &capacitors {
            let inside = ends.iter().filter(|&&n| sets.find(n) == root).count();
            if inside > 0 && inside < ends.len() {
                found.push(*i);
                capacitance_f += c;
            }
        }
        if found.is_empty() {
            // Nothing holds it: E141 or E143.
            continue;
        }
        let conductance_s = conductances
            .iter()
            .filter(|&&(_, n)| sets.find(n) == root)
            .fold(0.0_f64, |m, &(g, _)| m.max(g));
        let needed = ISLAND_RATIO * capacitance_f / h;
        if needed.is_nan() || conductance_s < needed {
            continue;
        }
        let mut nodes: Vec<String> = nodes.iter().map(|&n| names[n].clone()).collect();
        nodes.sort();
        islands.push(FloatingIsland {
            nodes,
            capacitors: found,
            capacitance_f,
            conductance_s,
        });
    }
    islands
}

/// The sets of nodes that the equation sum c V(node) = 0 of a constraint
/// holds to each other. An equation fixes the common potential of a set of
/// its nodes only if their coefficients do not sum to 0. A constraint
/// between windings (the ideal transformer of a `transformer` or of a unit
/// of a `three_phase_transformer`) lists every winding as two consecutive
/// terms (dotted node, c), (other node, -c) (`Branch::Constraint`): it fixes
/// the voltage across each winding and holds only the two nodes of each
/// winding together, so that a secondary winding can float. Any other
/// constraint (the voltages to gnd of a `three_phase_ideal_transformer`)
/// holds all its nodes together.
pub(crate) fn constraint_groups(terms: &[(String, f64)]) -> Vec<Vec<&String>> {
    let windings = terms.len() >= 4
        && terms.len() % 2 == 0
        && terms.chunks(2).all(|pair| pair[0].1 + pair[1].1 == 0.0);
    if windings {
        terms
            .chunks(2)
            .map(|pair| vec![&pair[0].0, &pair[1].0])
            .collect()
    } else {
        vec![terms.iter().map(|(n, _)| n).collect()]
    }
}

/// The nodes met so far, numbered from gnd (0) on.
struct Numbered {
    number: BTreeMap<String, usize>,
    names: Vec<String>,
}

impl Default for Numbered {
    fn default() -> Self {
        Numbered {
            number: BTreeMap::from([(GROUND.to_string(), 0)]),
            names: vec![GROUND.to_string()],
        }
    }
}

impl Numbered {
    fn of(&mut self, name: &str) -> usize {
        if let Some(&n) = self.number.get(name) {
            return n;
        }
        self.names.push(name.to_string());
        self.number.insert(name.to_string(), self.names.len() - 1);
        self.names.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::constraint_groups;

    fn terms(t: &[(&str, f64)]) -> Vec<(String, f64)> {
        t.iter().map(|&(n, c)| (n.to_string(), c)).collect()
    }

    fn names(groups: Vec<Vec<&String>>) -> Vec<Vec<String>> {
        groups
            .into_iter()
            .map(|g| g.into_iter().cloned().collect())
            .collect()
    }

    #[test]
    fn a_constraint_between_windings_holds_each_winding_on_its_own() {
        // V(m) - V(hn) = 2 (V(x) - V(ln)): each pair sums to 0.
        let windings = terms(&[("m", 1.0), ("hn", -1.0), ("x", -2.0), ("ln", 2.0)]);
        assert_eq!(
            names(constraint_groups(&windings)),
            [["m", "hn"], ["x", "ln"]]
        );
        // V(l) = 2 V(h) (an ideal three-phase transformer): the voltages to
        // gnd; so is a row with a phase shift, or pairs that do not sum to 0.
        for t in [
            terms(&[("l", 1.0), ("h", -2.0)]),
            terms(&[("l", 1.0), ("ha", -0.9), ("hb", -0.2)]),
            terms(&[("a", 1.0), ("b", -1.0), ("c", -2.0), ("d", 1.0)]),
        ] {
            let all: Vec<String> = t.iter().map(|(n, _)| n.clone()).collect();
            assert_eq!(names(constraint_groups(&t)), [all]);
        }
    }
}
