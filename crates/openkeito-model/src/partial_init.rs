//! The checks of the partial initialization (format 0.19): which components
//! accept `"initialization": "zero_state"` and `"operating_point"` (E185),
//! and where the current that a component of zero state takes away at t = 0
//! has no path (W187).
//!
//! A component of zero state is solved with the network in the steady state
//! and its own states are set to 0 at t = 0. The current of each of its
//! inductances then steps from its steady value to 0. The step leaves the
//! network through what can carry a step of current at once: resistances,
//! capacitances, voltage sources and the travelling waves of lines (their
//! ends are resistances to gnd at t = 0+). Inductances cannot. Where the
//! step finds no such path back to the other end of the inductance, the
//! voltage at t = 0+ grows as 1/h with the time step h: the problem is
//! ill-posed.

use std::collections::{BTreeSet, HashMap};

use crate::components::{Component, ComponentInitialization};
use crate::diagnostic::Diagnostic;
use crate::model::{Initialization, Model, GROUND};

/// The components that accept `"zero_state"`: those whose states are
/// currents of inductances and voltages of capacitances.
fn accepts_zero_state(c: &Component) -> bool {
    matches!(
        c,
        Component::Inductor(_)
            | Component::Capacitor(_)
            | Component::ControlledInductor(_)
            | Component::ControlledCapacitor(_)
            | Component::CoupledRl(_)
            | Component::ThreePhaseLoad(_)
            | Component::VoltageDependentLoad(_)
    )
}

/// E185 for a value of `initialization` that the component does not accept,
/// and W187 where a component of zero state has no path for the step of its
/// current.
pub(crate) fn check(model: &Model, d: &mut Vec<Diagnostic>) {
    for (i, c) in model.components.iter().enumerate() {
        let (value, accepted, which) = match c.initialization() {
            ComponentInitialization::ZeroState => (
                "zero_state",
                accepts_zero_state(c),
                "inductor, capacitor, controlled_inductor, controlled_capacitor, coupled_rl, \
                 three_phase_load and voltage_dependent_load",
            ),
            ComponentInitialization::OperatingPoint => (
                "operating_point",
                matches!(c, Component::SynchronousMachine(_)),
                "synchronous_machine",
            ),
            _ => continue,
        };
        if !accepted {
            d.push(
                Diagnostic::error(
                    "E185",
                    format!("components[{i}].initialization"),
                    format!(
                        "\"{}\" ({}) has \"initialization\": \"{value}\", which only {which} \
                         accept",
                        c.name(),
                        c.type_name()
                    ),
                    "Use \"include\" (in the steady state) or \"exclude\" (out of the phasor \
                     solution, from rest at t = 0) on this component.",
                )
                .about_components([c.name().to_string()]),
            );
        }
    }
    if model.simulation.initialization == Initialization::SteadyState {
        check_paths(model, d);
    }
}

/// What a component is to a step of current at t = 0+.
struct StepBranches {
    /// Pairs of nodes that it joins for a step: resistances, capacitances,
    /// voltage sources; (node, gnd) for the end of a line.
    carries: Vec<(String, String)>,
    /// Its inductances: the pairs of nodes of the currents that "zero_state"
    /// sets to 0.
    inductances: Vec<(String, String)>,
}

/// The pairs of every node in `nodes` with the first one.
fn joined(nodes: &[String]) -> Vec<(String, String)> {
    nodes
        .iter()
        .skip(1)
        .map(|n| (nodes[0].clone(), n.clone()))
        .collect()
}

fn phases_to(bus: [String; 3], neutral: &str) -> Vec<(String, String)> {
    bus.into_iter().map(|p| (p, neutral.to_string())).collect()
}

fn step_branches(c: &Component) -> StepBranches {
    let none = Vec::new;
    let (carries, inductances) = match c {
        Component::Inductor(l) => (none(), vec![(l.nodes[0].clone(), l.nodes[1].clone())]),
        Component::ControlledInductor(l) => {
            (none(), vec![(l.nodes[0].clone(), l.nodes[1].clone())])
        }
        Component::NonlinearInductor(_) => (none(), none()),
        Component::CoupledRl(r) => {
            let [from, to] = r.ends().node_lists();
            (none(), from.into_iter().zip(to).collect())
        }
        Component::ThreePhaseLoad(l) => {
            let branches = phases_to(l.bus.nodes().clone(), &l.neutral);
            let resistive = l.active_power_mw != 0.0 || l.reactive_power_mvar < 0.0;
            let inductive = l.reactive_power_mvar > 0.0;
            (
                if resistive { branches.clone() } else { none() },
                if inductive { branches } else { none() },
            )
        }
        Component::VoltageDependentLoad(l) => {
            let (p, q) = l.initial_powers();
            let branches = phases_to(l.bus.nodes().clone(), &l.neutral);
            (
                if p != 0.0 || q < 0.0 {
                    branches.clone()
                } else {
                    none()
                },
                if q > 0.0 { branches } else { none() },
            )
        }
        Component::ThreePhaseSource(s) if s.impedance.is_some() => (none(), none()),
        // Inductances behind their sources, transformers, sources of
        // current and faults that have not started: no step.
        Component::Transformer(_)
        | Component::ThreePhaseTransformer(_)
        | Component::SynchronousMachine(_)
        | Component::InductionMachine(_)
        | Component::CurrentSource(_)
        | Component::ThreePhaseCurrentSource(_)
        | Component::ControlledCurrentSource(_)
        | Component::ThreePhaseControlledCurrentSource(_)
        | Component::Vccs(_)
        | Component::Cccs(_)
        | Component::Fault(_) => (none(), none()),
        // The ends of a line hold a step through their capacitances or
        // their characteristic impedances.
        Component::PiLine(_)
        | Component::BergeronLine(_)
        | Component::FrequencyDependentLine(_)
        | Component::PhaseDomainLine(_) => (
            c.node_names()
                .into_iter()
                .map(|n| (n, GROUND.to_string()))
                .collect(),
            none(),
        ),
        // A switch carries the step only when it is closed at t = 0
        // (`initially_closed`): open, it is ideal by default, and an
        // `off_resistance_ohm` given to it is no path either. Diodes,
        // controlled switches and thyristors (1 Mohm off by default) are
        // taken as open, since their state follows from the run. A switch
        // whose state changes at the first grid point (`close_time_s` 0, a
        // constant `command`) is taken by `initially_closed` alone (#179).
        Component::Switch(s) if s.initially_closed => (joined(&s.nodes), none()),
        Component::ThreePhaseSwitch(s) if s.initially_closed => {
            let [from, to] = [s.buses[0].nodes().clone(), s.buses[1].nodes().clone()];
            (from.into_iter().zip(to).collect(), none())
        }
        Component::Switch(_)
        | Component::ThreePhaseSwitch(_)
        | Component::Diode(_)
        | Component::ControlledSwitch(_)
        | Component::Thyristor(_) => (none(), none()),
        // Converters and what else has its own controls: taken to hold a
        // step, so that no warning comes where it may not belong.
        Component::GridFollowingConverter(_)
        | Component::GridFormingConverter(_)
        | Component::TwoLevelBridge(_) => {
            let mut nodes = c.node_names();
            nodes.push(GROUND.to_string());
            (joined(&nodes), none())
        }
        // Resistances, capacitances, voltage sources.
        _ => (joined(&c.node_names()), none()),
    };
    StepBranches {
        carries,
        inductances,
    }
}

/// Union-find over node names.
struct Sets {
    index: HashMap<String, usize>,
    parent: Vec<usize>,
}

impl Sets {
    fn id(&mut self, n: &str) -> usize {
        if let Some(&k) = self.index.get(n) {
            return k;
        }
        let k = self.parent.len();
        self.parent.push(k);
        self.index.insert(n.to_string(), k);
        k
    }
    fn root(&mut self, mut k: usize) -> usize {
        while self.parent[k] != k {
            self.parent[k] = self.parent[self.parent[k]];
            k = self.parent[k];
        }
        k
    }
    fn join(&mut self, a: &str, b: &str) {
        let (a, b) = (self.id(a), self.id(b));
        let (a, b) = (self.root(a), self.root(b));
        self.parent[a] = b;
    }
    fn of(&mut self, n: &str) -> usize {
        let k = self.id(n);
        self.root(k)
    }
}

/// W187: a component of zero state whose step of current at t = 0 finds no
/// path through resistances, capacitances, sources or the ends of lines
/// back to the other end of its inductance.
fn check_paths(model: &Model, d: &mut Vec<Diagnostic>) {
    let zero: Vec<usize> = (model.components.iter().enumerate())
        .filter(|(_, c)| c.initialization() == ComponentInitialization::ZeroState)
        .filter(|(_, c)| accepts_zero_state(c))
        .map(|(i, _)| i)
        .collect();
    if zero.is_empty() {
        return;
    }
    let branches: Vec<StepBranches> = model.components.iter().map(step_branches).collect();
    let mut sets = Sets {
        index: HashMap::new(),
        parent: Vec::new(),
    };
    sets.id(GROUND);
    for b in &branches {
        for (p, q) in &b.carries {
            sets.join(p, q);
        }
    }
    // The number of components at every node.
    let mut users: HashMap<String, usize> = HashMap::new();
    for c in &model.components {
        for n in c.node_names().into_iter().collect::<BTreeSet<_>>() {
            *users.entry(n).or_default() += 1;
        }
    }
    let ground = sets.of(GROUND);
    for i in zero {
        let c = &model.components[i];
        // A node that only this component's inductances reach (the star
        // point of a load): the steps meet there and leave by the other ends.
        let star = |sets: &mut Sets, n: &str| {
            n != GROUND
                && users.get(n) == Some(&1)
                && (branches.iter().flat_map(|b| &b.carries)).all(|(p, q)| p != n && q != n)
                && sets.of(n) != ground
        };
        let mut groups: Vec<Vec<String>> = Vec::new();
        let mut stars: HashMap<String, Vec<String>> = HashMap::new();
        for (p, q) in &branches[i].inductances {
            match (star(&mut sets, p), star(&mut sets, q)) {
                (false, false) => groups.push(vec![p.clone(), q.clone()]),
                (true, false) => stars.entry(p.clone()).or_default().push(q.clone()),
                (false, true) => stars.entry(q.clone()).or_default().push(p.clone()),
                (true, true) => {}
            }
        }
        groups.extend(stars.into_values());
        let mut open = BTreeSet::new();
        for group in &groups {
            let roots: Vec<usize> = group.iter().map(|n| sets.of(n)).collect();
            let together = roots.iter().all(|&r| r == roots[0]);
            let grounded = roots.iter().all(|&r| r == ground);
            if !together && !grounded {
                for (n, &r) in group.iter().zip(&roots) {
                    if r != ground {
                        open.insert(n.clone());
                    }
                }
            }
        }
        if open.is_empty() {
            continue;
        }
        let nodes: Vec<String> = open.iter().map(|n| format!("\"{n}\"")).collect();
        d.push(
            Diagnostic::warning(
                "W187",
                format!("components[{i}].initialization"),
                format!(
                    "\"{}\" ({}) starts from zero state, but from {} the step of its \
                     current at t = 0 finds no path back through resistances, capacitances, \
                     sources or the ends of lines, only inductances: the voltage at t = 0+ \
                     grows as 1/time_step_s",
                    c.name(),
                    c.type_name(),
                    nodes.join(", ")
                ),
                "Give the node a capacitance to gnd (a pi_line with its shunt capacitance, or a \
                 capacitor at the bus) or a resistance, or use \"initialization\": \"exclude\" \
                 on this component.",
            )
            .about_components([c.name().to_string()]),
        );
    }
}
