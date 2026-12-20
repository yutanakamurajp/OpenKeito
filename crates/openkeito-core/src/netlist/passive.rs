//! Passive components: resistor, inductor, capacitor and coupled RL
//! branches.

use openkeito_model as model;

use super::{
    by_conductors, conductor_differences, conductor_quantities, fixed, Builder, Expansion,
};
use crate::element;

pub(super) fn resistor(b: &mut Builder, r: &model::Resistor) -> Expansion {
    let (a, bb) = b.two_nodes(&r.nodes);
    let e = b.push(Box::new(element::Resistor {
        name: r.name.clone(),
        a,
        b: bb,
        g: 1.0 / r.resistance_ohm,
        changes: Vec::new(),
        next_change: 0,
    }));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn controlled_resistor(b: &mut Builder, r: &model::ControlledResistor) -> Expansion {
    let (a, bb) = b.two_nodes(&r.nodes);
    let signal = b.signal(&r.signal);
    let e = b.push(Box::new(element::ControlledResistor {
        name: r.name.clone(),
        a,
        b: bb,
        signal,
        r_min: r.minimum_resistance_ohm,
        r_max: r.maximum_resistance_ohm.unwrap_or(f64::INFINITY),
        g: 1.0 / r.initial_resistance(),
        limited: element::LimitedSignal::default(),
    }));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn controlled_inductor(b: &mut Builder, l: &model::ControlledInductor) -> Expansion {
    let nodes = b.two_nodes(&l.nodes);
    let signal = b.signal(&l.signal);
    let limits = (
        l.minimum_inductance_h,
        l.maximum_inductance_h.unwrap_or(f64::INFINITY),
        l.initial_inductance(),
    );
    let keep_flux = l.keep == model::InductorKeeps::Flux;
    let e = b.push(Box::new(element::ControlledInductor::new(
        l.name.clone(),
        nodes,
        signal,
        limits,
        keep_flux,
    )));
    Expansion::two_terminal(e, nodes.0, nodes.1)
}

pub(super) fn controlled_capacitor(b: &mut Builder, k: &model::ControlledCapacitor) -> Expansion {
    let nodes = b.two_nodes(&k.nodes);
    let signal = b.signal(&k.signal);
    let limits = (
        k.minimum_capacitance_f,
        k.maximum_capacitance_f.unwrap_or(f64::INFINITY),
        k.initial_capacitance(),
    );
    let keep_charge = k.keep == model::CapacitorKeeps::Charge;
    let e = b.push(Box::new(element::ControlledCapacitor::new(
        k.name.clone(),
        nodes,
        signal,
        limits,
        keep_charge,
    )));
    Expansion::two_terminal(e, nodes.0, nodes.1)
}

pub(super) fn inductor(b: &mut Builder, l: &model::Inductor) -> Expansion {
    let (a, bb) = b.two_nodes(&l.nodes);
    let e = b.push(Box::new(element::Inductor {
        name: l.name.clone(),
        a,
        b: bb,
        l: l.inductance_h,
        i_start: l.initial_current_a,
        f_prev: 0.0,
        saved: (0.0, 0.0),
        changes: Vec::new(),
        next_change: 0,
    }));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn inductor_artificial_line(
    b: &mut Builder,
    l: &model::Inductor,
    modes: &model::LineModes,
) -> Expansion {
    let (a, bb) = b.two_nodes(&l.nodes);
    let e = b.push(Box::new(element::BergeronLine::<3>::new(
        l.name.clone(),
        [a, None, None],
        [bb, None, None],
        modes,
    )));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn capacitor(b: &mut Builder, k: &model::Capacitor) -> Expansion {
    let (a, bb) = b.two_nodes(&k.nodes);
    let e = b.push(Box::new(element::Capacitor {
        name: k.name.clone(),
        a,
        b: bb,
        c: k.capacitance_f,
        v_start: k.initial_voltage_v,
        f_prev: 0.0,
        saved: (0.0, 0.0),
        i_start: None,
    }));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn coupled_rl(b: &mut Builder, c: &model::CoupledRl) -> Expansion {
    by_conductors!(c.ends().count(), coupled_rl_of(b, c))
}

pub(super) fn coupled_rl_artificial_line(
    b: &mut Builder,
    c: &model::CoupledRl,
    modes: &model::LineModes,
) -> Expansion {
    by_conductors!(c.ends().count(), coupled_rl_artificial_line_of(b, c, modes))
}

fn coupled_rl_artificial_line_of<const M: usize>(
    b: &mut Builder,
    c: &model::CoupledRl,
    modes: &model::LineModes,
) -> Expansion {
    let ends = c.ends();
    let labels = ends.labels();
    let [from_names, to_names] = ends.node_lists();
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let e = b.push(Box::new(element::BergeronLine::<M>::new(
        c.name.clone(),
        from,
        to,
        modes,
    )));
    Expansion {
        currents: conductor_quantities(e, "", 0, 1.0, &labels),
        voltages: conductor_differences(&from, &to, &labels),
    }
}

fn coupled_rl_of<const M: usize>(b: &mut Builder, c: &model::CoupledRl) -> Expansion {
    let ends = c.ends();
    let labels = ends.labels();
    let [from_names, to_names] = ends.node_lists();
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let (r, l) = c.impedance.square_matrices();
    let changes = c
        .impedance_changes
        .iter()
        .map(|ch| {
            let (cr, cl) = ch.impedance.square_matrices();
            (ch.time_s, fixed::<M>(&cr), fixed::<M>(&cl))
        })
        .collect();
    let e = b.push(Box::new(element::CoupledRl::<M>::with_changes(
        c.name.clone(),
        labels.len(),
        from,
        to,
        fixed(&r),
        fixed(&l),
        changes,
        Some(c.name.clone()),
    )));
    Expansion {
        currents: conductor_quantities(e, "", 0, 1.0, &labels),
        voltages: conductor_differences(&from, &to, &labels),
    }
}
