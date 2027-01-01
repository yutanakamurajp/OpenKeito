//! Switching components: the time-controlled switch, the diode, the switch
//! driven by a control signal, the thyristor and the fault.

use openkeito_model as model;

use super::{Builder, Expansion, Quantity, Term};
use crate::element::{self, Breaker, Node};

pub(super) fn switch(b: &mut Builder, s: &model::Switch) -> Expansion {
    let (a, bb) = b.two_nodes(&s.nodes);
    let e = push_switch(b, s, a, bb);
    Expansion::two_terminal(e, a, bb)
}

/// The element of a `switch` between `a` and `b`, as the one-phase and the
/// three-phase switch build it.
fn push_switch(b: &mut Builder, s: &model::Switch, a: Node, bb: Node) -> usize {
    let command = s.command.as_deref().map(|c| b.signal(c));
    b.push(Box::new(element::Switch {
        name: s.name.clone(),
        a,
        b: bb,
        k: 0,
        initially_closed: s.initially_closed,
        close_time: s.close_time_s,
        open_time: s.open_time_s,
        open_at_current_zero: s.open_at_current_zero,
        command,
        close_at_voltage_zero: s.close_at_voltage_zero,
        signal_closed: s.initially_closed,
        g_on: s.on_resistance_ohm.filter(|&r| r > 0.0).map(|r| 1.0 / r),
        g_off: s.off_resistance_ohm.map(|r| 1.0 / r),
        breaker: Breaker::new(s.initially_closed),
    }))
}

/// The three switches of a `three_phase_switch`, each as the `switch` of the
/// same name (`<name>.a` ...) would be built, with the columns `.a` ...
pub(super) fn three_phase_switch(b: &mut Builder, t: &model::ThreePhaseSwitch) -> Expansion {
    let mut x = Expansion::currents(Vec::with_capacity(3));
    for (s, ph) in t.phases().iter().zip(model::PHASES) {
        let (a, bb) = b.two_nodes(&s.nodes);
        let e = push_switch(b, s, a, bb);
        let one = Expansion::two_terminal(e, a, bb);
        let suffix = format!(".{ph}");
        for (list, q) in [
            (&mut x.currents, one.currents),
            (&mut x.voltages, one.voltages),
        ] {
            list.extend(q.into_iter().map(|q| Quantity {
                suffix: suffix.clone(),
                ..q
            }));
        }
    }
    x
}

/// A diode (`gate` None) or a controlled switch between `a` and `b`, as
/// both the components and the bridge build them.
pub(super) fn two_state(
    name: String,
    a: Node,
    b: Node,
    on: model::TwoStateResistance,
    off: model::TwoStateResistance,
    gate: Option<usize>,
) -> Box<element::TwoState> {
    Box::new(element::TwoState {
        name,
        a,
        b,
        g_on: 1.0 / on.ohm(),
        g_off: 1.0 / off.ohm(),
        on: false,
        gate,
        latching: false,
        fired: false,
        i_last: 0.0,
        saved: Default::default(),
        stress: element::DefaultStress::of(on, off),
        recovery: None,
        hold: Default::default(),
        short_reversals: Default::default(),
        reversal: Default::default(),
    })
}

pub(super) fn diode(b: &mut Builder, d: &model::Diode) -> Expansion {
    let (a, bb) = b.two_nodes(&d.nodes);
    let e = two_state(
        d.name.clone(),
        a,
        bb,
        d.on_resistance_ohm,
        d.off_resistance_ohm,
        None,
    );
    let e = b.push_diode(e);
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn controlled_switch(b: &mut Builder, s: &model::ControlledSwitch) -> Expansion {
    let (a, bb) = b.two_nodes(&s.nodes);
    let gate = b.signal(&s.gate);
    let e = two_state(
        s.name.clone(),
        a,
        bb,
        s.on_resistance_ohm,
        s.off_resistance_ohm,
        Some(gate),
    );
    let e = b.push_two_state(e);
    Expansion::two_terminal(e, a, bb)
}

/// The twelve elements of a two-level bridge, each built as the diode or
/// controlled switch of the same name, nodes and gate would be
/// (`model::TwoLevelBridge::devices`).
pub(super) fn two_level_bridge(b: &mut Builder, br: &model::TwoLevelBridge) -> Expansion {
    let mut x = Expansion::currents(Vec::with_capacity(12));
    for d in br.devices() {
        let (a, bb) = b.two_nodes(&d.nodes);
        let gate = d.gate.as_deref().map(|g| b.signal(g));
        let name = format!("{}{}", br.name, d.suffix);
        let e = two_state(
            name,
            a,
            bb,
            br.on_resistance_ohm,
            br.off_resistance_ohm,
            gate,
        );
        let e = if gate.is_some() {
            b.push_two_state(e)
        } else {
            b.push_diode(e)
        };
        let one = Expansion::two_terminal(e, a, bb);
        for (list, q) in [
            (&mut x.currents, one.currents),
            (&mut x.voltages, one.voltages),
        ] {
            list.extend(q.into_iter().map(|q| Quantity {
                suffix: d.suffix.clone(),
                ..q
            }));
        }
    }
    x
}

pub(super) fn thyristor(b: &mut Builder, s: &model::Thyristor) -> Expansion {
    let (a, bb) = b.two_nodes(&s.nodes);
    let gate = b.signal(&s.gate);
    // A diode that reads its gate: its state follows from the solution.
    let e = b.push_diode(Box::new(element::TwoState {
        name: s.name.clone(),
        a,
        b: bb,
        g_on: 1.0 / s.on_resistance_ohm.ohm(),
        g_off: 1.0 / s.off_resistance_ohm.ohm(),
        on: false,
        gate: Some(gate),
        latching: true,
        fired: false,
        i_last: 0.0,
        saved: Default::default(),
        stress: element::DefaultStress::of(s.on_resistance_ohm, s.off_resistance_ohm),
        recovery: (s.turn_off_time() > 0.0).then(|| element::Recovery::new(s.turn_off_time())),
        hold: Default::default(),
        short_reversals: Default::default(),
        reversal: Default::default(),
    }));
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn fault(b: &mut Builder, f: &model::Fault) -> Expansion {
    let nodes = f.bus.nodes();
    let point = if f.ground && f.ground_resistance_ohm == 0.0 {
        None
    } else {
        b.inner(format!("V({}:f)", f.name))
    };
    let phases: Vec<(String, Node)> = f
        .phases
        .iter()
        .map(|ph| {
            (
                format!("{}.{}", f.name, ph.as_str()),
                b.node(&nodes[ph.index()]),
            )
        })
        .collect();
    let count = phases.len();
    let e = b.push(Box::new(element::Fault {
        name: f.name.clone(),
        phases,
        point,
        r_f: f.fault_resistance_ohm,
        g_ground: (f.ground && f.ground_resistance_ohm > 0.0)
            .then_some(1.0 / f.ground_resistance_ohm),
        grounded: f.ground,
        k: 0,
        start: f.start_time_s,
        clear: f.clear_time_s,
        clear_at_current_zero: f.clear_at_current_zero,
        breakers: vec![Breaker::new(false); count],
    }));
    let mut currents: Vec<Quantity> = f
        .phases
        .iter()
        .enumerate()
        .map(|(i, ph)| Quantity {
            suffix: format!(".{}", ph.as_str()),
            terms: vec![Term::Current(e, i, 1.0)],
        })
        .collect();
    if f.ground {
        currents.push(Quantity {
            suffix: ".g".into(),
            terms: (0..count).map(|i| Term::Current(e, i, 1.0)).collect(),
        });
    }
    Expansion::currents(currents)
}
