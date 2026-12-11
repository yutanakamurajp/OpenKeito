//! The checks of the partial initialization (format 0.19): which components
//! accept `"initialization": "zero_state"` and `"operating_point"` (E185),
//! where the current that a component of zero state takes away at t = 0
//! has no path (W187), and where the voltage that a capacitance of zero state
//! takes away at t = 0 is held by the rest of the circuit (W188).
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
//!
//! The voltage of each of its capacitances steps from its steady value to 0
//! in the same way. Where other capacitances, voltage sources and closed
//! switches alone join the two ends of the capacitance, they hold that
//! voltage: the charge moves between them at once, an impulse of current,
//! which the first row, solved over 1e-6 h, shows as a current that grows as
//! 1/h. The rows after it are those of the ideal circuit.
//!
//! Both checks take the circuit at t = 0+, where a switch is in the state
//! that its actions at t = 0 give it (#179).

use std::collections::{BTreeSet, HashMap};

use crate::components::{Component, ComponentInitialization, Switch};
use crate::controls::Control;
use crate::diagnostic::Diagnostic;
use crate::model::{Initialization, Method, Model, GROUND};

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
/// W187 where a component of zero state has no path for the step of its
/// current, and W188 where the step of the voltage of its capacitances is
/// held.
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
        let zero: Vec<usize> = (model.components.iter().enumerate())
            .filter(|(_, c)| c.initialization() == ComponentInitialization::ZeroState)
            .filter(|(_, c)| accepts_zero_state(c))
            .map(|(i, _)| i)
            .collect();
        if zero.is_empty() {
            return;
        }
        let users = users(model);
        check_paths(model, &zero, &users, d);
        if model.simulation.method == Method::TwoStageDirk {
            check_held(model, &zero, &users, d);
        }
    }
}

/// The value of the signal `name` when a `constant` block gives it.
fn constant(model: &Model, name: &str) -> Option<f64> {
    model.controls.iter().find_map(|c| match c {
        Control::Constant(k) if k.name == name => Some(k.value),
        _ => None,
    })
}

/// Whether a switch is closed at t = 0+, where the steps of zero state are
/// taken (#179): its actions at t = 0 (`close_time_s` or `open_time_s` 0, a
/// `command` that is a `constant`) are in effect there. A closing that
/// waits for a zero of the voltage across it is taken as not yet done, and
/// an opening at a current zero as done: the step of a current of zero state
/// can turn the current through the switch at t = 0 (in the circuit of #179
/// one phase opened at t = 0). A `command` that another block gives is
/// known only in the run: the switch is taken in `initially_closed`.
fn closed_at_start(s: &Switch, model: &Model) -> bool {
    let commanded = match &s.command {
        Some(signal) => constant(model, signal).map_or(s.initially_closed, |v| v >= 0.5),
        None => s.commanded_closed(0.0),
    };
    commanded && (s.initially_closed || !s.close_at_voltage_zero)
}

/// The phases of a switch or a three-phase switch that are closed at t = 0+,
/// each with its resistance when closed.
fn closed_phases(c: &Component, model: &Model) -> Vec<Switch> {
    let phases = match c {
        Component::Switch(s) => vec![s.clone()],
        Component::ThreePhaseSwitch(s) => s.phases().to_vec(),
        _ => return Vec::new(),
    };
    (phases.into_iter())
        .filter(|s| closed_at_start(s, model))
        .collect()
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

fn step_branches(c: &Component, model: &Model) -> StepBranches {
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
        // A switch carries the step only where it is closed at t = 0+
        // (`closed_at_start`): open, it is ideal by default, and an
        // `off_resistance_ohm` given to it is no path either. Diodes,
        // controlled switches and thyristors (1 Mohm off by default) are
        // taken as open, since their state follows from the run.
        Component::Switch(_) | Component::ThreePhaseSwitch(_) => (
            (closed_phases(c, model).iter())
                .flat_map(|s| joined(&s.nodes))
                .collect(),
            none(),
        ),
        Component::Diode(_) | Component::ControlledSwitch(_) | Component::Thyristor(_) => {
            (none(), none())
        }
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

/// The capacitances of a component: the pairs of nodes of the voltages that
/// "zero_state" sets to 0.
fn capacitances(c: &Component) -> Vec<(String, String)> {
    match c {
        Component::Capacitor(k) => vec![(k.nodes[0].clone(), k.nodes[1].clone())],
        Component::ControlledCapacitor(k) => vec![(k.nodes[0].clone(), k.nodes[1].clone())],
        Component::ThreePhaseLoad(l) if l.reactive_power_mvar < 0.0 => {
            phases_to(l.bus.nodes().clone(), &l.neutral)
        }
        Component::VoltageDependentLoad(l) if l.initial_powers().1 < 0.0 => {
            phases_to(l.bus.nodes().clone(), &l.neutral)
        }
        _ => Vec::new(),
    }
}

/// The pairs of nodes whose voltage a component holds at t = 0+: its
/// capacitances (those of a `pi_line` to gnd), ideal voltage sources (also
/// the outputs of a `vcvs` and a `ccvs` and the sense port of a `ccvs`) and
/// closed switches without a resistance. Anything with a resistance or an
/// inductance in series lets the voltage step. Ideal transformers,
/// converters and machines are not taken to hold a voltage, so that no
/// warning comes where it may not belong.
fn held(c: &Component, model: &Model) -> Vec<(String, String)> {
    let pair = |n: &[String; 2]| vec![(n[0].clone(), n[1].clone())];
    match c {
        Component::Capacitor(_)
        | Component::ControlledCapacitor(_)
        | Component::ThreePhaseLoad(_)
        | Component::VoltageDependentLoad(_) => capacitances(c),
        Component::PiLine(_) => (c.node_names().into_iter())
            .map(|n| (n, GROUND.to_string()))
            .collect(),
        Component::VoltageSource(s) => pair(&s.nodes),
        Component::ControlledVoltageSource(s) => pair(&s.nodes),
        Component::ThreePhaseSource(s) if s.impedance.is_none() => {
            phases_to(s.bus.nodes().clone(), &s.neutral)
        }
        Component::ThreePhaseControlledSource(s) if s.impedance.is_none() => {
            phases_to(s.bus.nodes().clone(), &s.neutral)
        }
        Component::Vcvs(s) => pair(&s.output),
        Component::Ccvs(s) => [pair(&s.output), pair(&s.sense)].concat(),
        Component::Switch(_) | Component::ThreePhaseSwitch(_) => (closed_phases(c, model).iter())
            .filter(|s| s.on_resistance_ohm.is_none_or(|r| r == 0.0))
            .flat_map(|s| pair(&s.nodes))
            .collect(),
        _ => Vec::new(),
    }
}

/// Union-find over node names.
struct Sets {
    index: HashMap<String, usize>,
    parent: Vec<usize>,
}

impl Sets {
    fn new() -> Sets {
        let mut sets = Sets {
            index: HashMap::new(),
            parent: Vec::new(),
        };
        sets.id(GROUND);
        sets
    }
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

/// The number of components at every node.
fn users(model: &Model) -> HashMap<String, usize> {
    let mut users: HashMap<String, usize> = HashMap::new();
    for c in &model.components {
        for n in c.node_names().into_iter().collect::<BTreeSet<_>>() {
            *users.entry(n).or_default() += 1;
        }
    }
    users
}

/// W187: a component of zero state whose step of current at t = 0 finds no
/// path through resistances, capacitances, sources or the ends of lines
/// back to the other end of its inductance.
fn check_paths(
    model: &Model,
    zero: &[usize],
    users: &HashMap<String, usize>,
    d: &mut Vec<Diagnostic>,
) {
    let branches: Vec<StepBranches> = (model.components.iter())
        .map(|c| step_branches(c, model))
        .collect();
    let mut sets = Sets::new();
    for b in &branches {
        for (p, q) in &b.carries {
            sets.join(p, q);
        }
    }
    let ground = sets.of(GROUND);
    for &i in zero {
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

/// W188: a component of zero state whose capacitance has its two ends joined
/// by capacitances, voltage sources and closed switches of the components
/// that do not start from zero state: the step of its voltage at t = 0 moves
/// their charge at once. A star point that only the component reaches
/// counts through its other ends: two of them joined are held. Only under
/// 2S-DIRK: under the trapezoidal rule the first of the two negligible steps
/// at t = 0+ takes up the step and the row at t = 0 is the solution after
/// it (in the circuit of #181 the current of the load at t = 0 was 1.31e3 A
/// with and without the capacitances at the bus).
fn check_held(
    model: &Model,
    zero: &[usize],
    users: &HashMap<String, usize>,
    d: &mut Vec<Diagnostic>,
) {
    let mut sets = Sets::new();
    for c in &model.components {
        if c.initialization() != ComponentInitialization::ZeroState {
            for (p, q) in held(c, model) {
                sets.join(&p, &q);
            }
        }
    }
    for &i in zero {
        let c = &model.components[i];
        let star = |n: &str| n != GROUND && users.get(n) == Some(&1);
        let mut groups: Vec<Vec<String>> = Vec::new();
        let mut stars: HashMap<String, Vec<String>> = HashMap::new();
        for (p, q) in capacitances(c) {
            match (star(&p), star(&q)) {
                (false, false) => groups.push(vec![p, q]),
                (true, false) => stars.entry(p).or_default().push(q),
                (false, true) => stars.entry(q).or_default().push(p),
                (true, true) => {}
            }
        }
        groups.extend(stars.into_values());
        let mut held = BTreeSet::new();
        for group in &groups {
            let roots: Vec<usize> = group.iter().map(|n| sets.of(n)).collect();
            for (n, r) in group.iter().zip(&roots) {
                if roots.iter().filter(|&s| s == r).count() > 1 {
                    held.insert(n.clone());
                }
            }
        }
        if held.is_empty() {
            continue;
        }
        let nodes: Vec<String> = held.iter().map(|n| format!("\"{n}\"")).collect();
        d.push(
            Diagnostic::warning(
                "W188",
                format!("components[{i}].initialization"),
                format!(
                    "\"{}\" ({}) starts from zero state, but other capacitances, voltage \
                     sources or closed switches hold the voltage between {}: the step of its \
                     voltage at t = 0 moves their charge at once, and the row at t = 0, solved \
                     over 1e-6 time_step_s, shows it as a current that grows as \
                     1/time_step_s (the rows after it are not affected)",
                    c.name(),
                    c.type_name(),
                    nodes.join(", ")
                ),
                "Read the row at t = 0 as the impulse of the ideal circuit (the charge it moves \
                 over 1e-6 time_step_s), give the capacitance a resistance in series (a damping \
                 resistor, the resistance of its feeder), or use \"initialization\": \
                 \"include\" on this component.",
            )
            .about_components([c.name().to_string()]),
        );
    }
}
