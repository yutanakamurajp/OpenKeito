//! The dc part of the steady-state initialization (format 0.16 on).
//!
//! The steady state a run starts from is the sum of two solutions: the
//! phasor solution at the frequency of the sine sources, and a dc solution
//! of the sources that have a constant value at t = 0 (`dc`, the value
//! before a `step`, and the value at t = 0 of `table`, `ramp`,
//! `double_exponential` and `heidler`), of the dc sides of the converters (which draw the power
//! of their operating point) and of the electrolyzer stacks. On a linear
//! network the sum is exact. The dc solution is only solved where it can be
//! other than zero: on the sets of nodes that the conducting paths of the
//! included components join (gnd does not join them) and that hold a dc
//! source and a component besides the dc sides of converters. A dependent
//! source passes the dc value of the nodes that control it on to the set of
//! its output, which is then solved with them. The other way round nothing
//! passes: a set that no dc source reaches is at 0 V and 0 A dc, also where a
//! dependent source of the dc part reads it. The solved sets are the dc part;
//! the components on them must have a dc model (E184), and diodes on them
//! take their state from the dc solution unless a sine source is on the set
//! (E182). Where a sine reaches a diode through a dependent source, the dc
//! solution checks that the diode keeps that state.

use std::collections::HashMap;

use crate::components::{converter_dc_nodes, Component, ComponentInitialization, Waveform};
use crate::model::{Initialization, Model, GROUND};
use crate::version::VersionRule;

/// The first format version whose steady-state initialization solves the
/// dc part, as text ([`VersionRule::DcInitialization`]).
pub const DC_INITIALIZATION_SINCE: &str = VersionRule::DcInitialization.since().name();

/// What every component of a model is to the dc part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DcPart {
    /// True for the components on the dc part (for a converter: its dc
    /// side).
    pub component: Vec<bool>,
    /// True for the components on a set of nodes on which a sine source also
    /// acts (its steady state is then the sum of a dc value and a sine).
    pub with_sine: Vec<bool>,
    /// True for those of them that share their set with the sine source: it
    /// does not only act through a dependent source.
    pub beside_sine: Vec<bool>,
    /// The nodes that a dependent source reads and that no dc source reaches:
    /// 0 V dc, and no direct current through a sense port there.
    pub at_rest: Vec<String>,
}

impl DcPart {
    /// True when the model has a dc part.
    pub fn any(&self) -> bool {
        self.component.iter().any(|&c| c)
    }
}

/// The dc value at t = 0 of a waveform: `Some` for a source that has one
/// (other than 0).
pub(crate) fn dc_value(w: &Waveform) -> Option<f64> {
    let value = match w {
        Waveform::Step { before, .. } => *before,
        Waveform::Sine { .. } => return None,
        _ => w.value_at(0.0),
    };
    (value != 0.0).then_some(value)
}

/// True when the component drives the dc part.
fn is_dc_source(c: &Component) -> bool {
    match c {
        Component::VoltageSource(s) => dc_value(&s.waveform).is_some(),
        Component::CurrentSource(s) => dc_value(&s.waveform).is_some(),
        Component::ElectrolyzerStack(_) => true,
        _ => converter_dc_nodes(c).is_some(),
    }
}

/// The two nodes that control a dependent source, and those of its output.
fn dependent_ports(c: &Component) -> Option<[&[String; 2]; 2]> {
    match c {
        Component::Vcvs(s) => Some([&s.control, &s.output]),
        Component::Vccs(s) => Some([&s.control, &s.output]),
        Component::Cccs(s) => Some([&s.sense, &s.output]),
        Component::Ccvs(s) => Some([&s.sense, &s.output]),
        _ => None,
    }
}

/// True when the component has a dc model.
pub(crate) fn has_dc_model(c: &Component) -> bool {
    matches!(
        c,
        Component::Resistor(_)
            | Component::Capacitor(_)
            | Component::ControlledInductor(_)
            | Component::ControlledCapacitor(_)
            | Component::VoltageSource(_)
            | Component::CurrentSource(_)
            | Component::Switch(_)
            | Component::Diode(_)
            | Component::NonlinearResistor(_)
            | Component::Vcvs(_)
            | Component::Vccs(_)
            | Component::Cccs(_)
            | Component::Ccvs(_)
            | Component::ElectrolyzerStack(_)
            | Component::GridFollowingConverter(_)
            | Component::GridFormingConverter(_)
    ) || matches!(c, Component::Inductor(l) if !l.artificial_line)
}

/// True when the model solves a dc part in its steady-state initialization.
pub fn solves_dc_part(model: &Model) -> bool {
    model.simulation.initialization == Initialization::SteadyState
        && model.follows(VersionRule::DcInitialization)
}

/// The dc part of a model (empty without a steady-state initialization or
/// before format 0.16).
pub fn dc_part(model: &Model) -> DcPart {
    let n = model.components.len();
    let mut part = DcPart {
        component: vec![false; n],
        with_sine: vec![false; n],
        beside_sine: vec![false; n],
        at_rest: Vec::new(),
    };
    if !solves_dc_part(model) {
        return part;
    }
    // The sets of nodes: union-find over the pairs that every included
    // component joins. For a converter, its dc side is one pair of its own.
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // The pairs of every component, kept for the second pass.
    let mut pairs: Vec<Vec<(String, String)>> = Vec::with_capacity(n);
    for c in &model.components {
        let p = if c.initialization() == ComponentInitialization::Exclude {
            Vec::new()
        } else if let Some([a, b]) = converter_dc_nodes(c) {
            vec![(a.clone(), b.clone())]
        } else {
            match c {
                // `connections` leaves it out when its characteristic has a
                // segment of constant current, where it does not hold its
                // nodes. It carries a direct current all the same (#358). An
                // open series gap does not.
                Component::NonlinearResistor(r) if r.sparkover_voltage_v.is_none() => {
                    vec![(r.nodes[0].clone(), r.nodes[1].clone())]
                }
                _ => c.spec().connections(),
            }
        };
        pairs.push(p);
    }
    for p in &pairs {
        for (a, b) in p {
            let mut ids = [None, None];
            for (k, node) in [a, b].into_iter().enumerate() {
                if node == GROUND {
                    continue;
                }
                let next = index.len();
                let id = *index.entry(node.as_str()).or_insert_with(|| {
                    parent.push(next);
                    next
                });
                ids[k] = Some(id);
            }
            if let [Some(x), Some(y)] = ids {
                let (rx, ry) = (find(&mut parent, x), find(&mut parent, y));
                if rx != ry {
                    parent[rx] = ry;
                }
            }
        }
    }
    let set_of = |parent: &mut Vec<usize>, p: &[(String, String)]| -> Vec<usize> {
        let mut sets = Vec::new();
        for (a, b) in p {
            for node in [a, b] {
                if let Some(&id) = index.get(node.as_str()) {
                    let r = find(parent, id);
                    if !sets.contains(&r) {
                        sets.push(r);
                    }
                }
            }
        }
        sets
    };
    let mut driven = vec![false; parent.len()];
    let mut sine = vec![false; parent.len()];
    // A set that holds only the dc sides of converters (their other
    // components excluded) is not solved: nothing there carries a current.
    let mut other = vec![false; parent.len()];
    let mut component_sets = Vec::with_capacity(n);
    for (c, p) in model.components.iter().zip(&pairs) {
        let sets = set_of(&mut parent, p);
        if is_dc_source(c) {
            for &s in &sets {
                driven[s] = true;
            }
        }
        if converter_dc_nodes(c).is_none() {
            for &s in &sets {
                other[s] = true;
            }
        }
        if converter_dc_nodes(c).is_none() && c.spec().sine_frequency().is_some() {
            for &s in &sets {
                sine[s] = true;
            }
        }
        component_sets.push(sets);
    }
    let beside_sine = sine.clone();
    // Through the dependent sources, one after the other until nothing
    // changes: what drives the nodes that control one drives its output.
    let ports: Vec<[&[String; 2]; 2]> = model
        .components
        .iter()
        .filter(|c| c.initialization() != ComponentInitialization::Exclude)
        .filter_map(dependent_ports)
        .collect();
    let links: Vec<[Vec<usize>; 2]> = ports
        .iter()
        .map(|ports| ports.map(|[a, b]| set_of(&mut parent, &[(a.clone(), b.clone())])))
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        let mut pass = |flags: &mut [bool], from: &[usize], to: &[usize]| {
            if from.iter().any(|&s| flags[s]) {
                for &s in to {
                    changed |= !flags[s];
                    flags[s] = true;
                }
            }
        };
        for [control, output] in &links {
            pass(&mut driven, control, output);
            pass(&mut sine, control, output);
        }
    }
    for (k, sets) in component_sets.iter().enumerate() {
        part.component[k] = sets.iter().any(|&s| driven[s] && other[s]);
        part.with_sine[k] = part.component[k] && sets.iter().any(|&s| sine[s]);
        part.beside_sine[k] = part.component[k] && sets.iter().any(|&s| beside_sine[s]);
    }
    for node in ports.iter().flat_map(|[control, _]| control.iter()) {
        if let Some(&id) = index.get(node.as_str()) {
            if !driven[find(&mut parent, id)] && !part.at_rest.contains(node) {
                part.at_rest.push(node.clone());
            }
        }
    }
    part
}
