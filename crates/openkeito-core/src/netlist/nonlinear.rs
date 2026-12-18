//! Nonlinear components: the piecewise-linear resistor and inductor.

use openkeito_model as model;

use super::{Builder, Expansion};
use crate::element;

pub(super) fn nonlinear_resistor(b: &mut Builder, r: &model::NonlinearResistor) -> Expansion {
    let (a, bb) = b.two_nodes(&r.nodes);
    let points = r.characteristic.points();
    let e = match r.sparkover_voltage_v {
        // A series gap: two states that follow from the solution, as a
        // diode's.
        Some(sparkover) => b.push_diode(Box::new(element::GappedResistor::new(
            r.name.clone(),
            a,
            bb,
            &points,
            sparkover,
        ))),
        None => b.push(Box::new(element::NonlinearResistor::new(
            r.name.clone(),
            a,
            bb,
            &points,
        ))),
    };
    Expansion::two_terminal(e, a, bb)
}

pub(super) fn nonlinear_inductor(b: &mut Builder, l: &model::NonlinearInductor) -> Expansion {
    let (a, bb) = b.two_nodes(&l.nodes);
    let e = b.push(Box::new(element::NonlinearInductor::new(
        l.name.clone(),
        a,
        bb,
        &l.points(),
        l.initial_flux_linkage_wb,
    )));
    Expansion::two_terminal(e, a, bb)
}

/// An electrolyzer stack: from nodes[0] the ohmic resistance, the
/// reversible voltage and the overvoltage of activation (in parallel with
/// the double layer capacitance) to nodes[1]. Its current I(<name>) is that
/// of the reversible voltage.
pub(super) fn electrolyzer_stack(b: &mut Builder, s: &model::ElectrolyzerStack) -> Expansion {
    let (a, bb) = b.two_nodes(&s.nodes);
    let ohmic = b.inner(format!("V({}:ohmic)", s.name));
    let reversible = b.inner(format!("V({}:reversible)", s.name));
    // With a temperature signal the three elements read it (and follow it
    // from `temperature_c`); without, they are the elements of a constant
    // temperature and nothing of this reaches them.
    let temperature = s
        .temperature_limits()
        .zip(s.temperature_signal.as_deref())
        .map(|(limits, name)| element::StackTemperature::new(s, b.signal(name), limits));
    let resistor = element::Resistor {
        name: format!("{}:r", s.name),
        a,
        b: ohmic,
        g: 1.0 / s.resistance_ohm(),
        changes: Vec::new(),
        next_change: 0,
    };
    let source = element::VoltageSource {
        name: format!("{}:e", s.name),
        a: ohmic,
        b: reversible,
        waveform: model::Waveform::Dc {
            value: s.stack_reversible_voltage_v(),
        },
        stepped: false,
        k: 0,
    };
    let activation = element::Activation::new(
        format!("{}:activation", s.name),
        reversible,
        bb,
        s.activation(),
    );
    let e = match temperature {
        None => {
            b.push(Box::new(resistor));
            let e = b.push(Box::new(source));
            b.push(Box::new(activation));
            e
        }
        Some(temperature) => {
            b.push(Box::new(element::StackResistor {
                name: resistor.name,
                a,
                b: ohmic,
                g: resistor.g,
                temperature: temperature.clone(),
                limited: element::LimitedSignal::default(),
            }));
            let e = b.push(Box::new(element::StackSource::new(
                source,
                temperature.clone(),
            )));
            b.push(Box::new(element::StackActivation {
                activation,
                temperature,
            }));
            e
        }
    };
    if let Some(c) = s.capacitance_f() {
        b.push(Box::new(element::Capacitor {
            name: format!("{}:c", s.name),
            a: reversible,
            b: bb,
            c,
            v_start: 0.0,
            f_prev: 0.0,
            saved: (0.0, 0.0),
            i_start: None,
        }));
    }
    Expansion::two_terminal(e, a, bb)
}
