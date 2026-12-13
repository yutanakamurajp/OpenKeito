//! Rotating machines: the synchronous machine and the induction machine.

use openkeito_model::{self as model, PHASES};

use super::{phase_differences, Builder, Expansion, Quantity, Term};
use crate::element;

/// One element between the phases of the bus and gnd. Its currents flow
/// from the bus into the machine.
/// `shaft`: the shaft of `m` with its generator mass (`ValidatedModel::shaft`).
pub(super) fn synchronous_machine(
    b: &mut Builder,
    m: &model::SynchronousMachine,
    shaft: Option<(&model::Shaft, usize)>,
) -> Expansion {
    let bus = b.bus(&m.bus);
    let signals = [&m.field_voltage_signal, &m.mechanical_torque_signal]
        .map(|s| s.as_ref().map(|name| b.signal(name)));
    let mut machine = element::SynchronousMachine::new(m, bus, signals, shaft);
    machine.from_operating_point =
        m.initialization == model::ComponentInitialization::OperatingPoint;
    let e = b.push(Box::new(machine));
    let currents = PHASES
        .iter()
        .enumerate()
        .map(|(p, ph)| Quantity {
            suffix: format!(".{ph}"),
            terms: vec![Term::Current(e, p, 1.0)],
        })
        .collect();
    Expansion {
        currents,
        voltages: phase_differences(bus, [None; 3]),
    }
}

/// One element between the phases of the bus and gnd, as the synchronous
/// machine: the element of a synchronous machine in the frame of the rotor.
pub(super) fn induction_machine(b: &mut Builder, m: &model::InductionMachine) -> Expansion {
    let bus = b.bus(&m.bus);
    let signal = m.load_torque_signal.as_ref().map(|name| b.signal(name));
    let machine = element::SynchronousMachine::induction(m, bus, signal);
    let e = b.push(Box::new(machine));
    let currents = PHASES
        .iter()
        .enumerate()
        .map(|(p, ph)| Quantity {
            suffix: format!(".{ph}"),
            terms: vec![Term::Current(e, p, 1.0)],
        })
        .collect();
    Expansion {
        currents,
        voltages: phase_differences(bus, [None; 3]),
    }
}
