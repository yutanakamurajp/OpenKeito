//! Converters: the source of the averaged grid-following and grid-forming
//! converters and their reactor. Their controls are blocks
//! (`model::expanded`).

use openkeito_model::{self as model, PHASES};

use super::{
    phase_differences, phase_quantities, Builder, Expansion, Quantity, Term, PHASE_SHIFT_DEG,
};
use crate::element::{
    Capacitor, ControlledCurrentSource, ControlledVoltageSource, ConverterSource, CoupledRl,
    Followed, Resistor,
};
use crate::linalg::Complex64;

/// Three sources from the star point to inner nodes, which the reactor
/// connects to the bus. The currents I(<name>.a) etc. flow into the bus.
/// With dc nodes, a current source from dc_nodes[0] to dc_nodes[1] follows
/// the signal of the current the converter draws (I(<name>.dc)).
pub(super) fn converter(b: &mut Builder, c: &model::ConverterCircuit) -> Expansion {
    let bus = b.bus(c.bus);
    let neutral = b.node(c.neutral);
    let mut inner = [None; 3];
    for (p, ph) in PHASES.iter().enumerate() {
        inner[p] = b.inner(format!("V({}:{ph})", c.name));
    }
    let (rms, angle_deg) = c.steady_current.unwrap_or((0.0, 0.0));
    let signals = &c.source_signals;
    let mut currents = Vec::with_capacity(3);
    for (p, ph) in PHASES.iter().enumerate() {
        let e = b.push(Box::new(ConverterSource {
            source: ControlledVoltageSource {
                name: format!("{}.{ph}", c.name),
                a: inner[p],
                b: neutral,
                value: match c.sine_omega {
                    Some(omega) => Followed::harmonic(b.signal(&signals[p]), omega),
                    None => Followed::new(b.signal(&signals[p])),
                },
                phasor: Complex64::ZERO,
                k: 0,
            },
            injection: Complex64::from_polar(rms, (angle_deg + PHASE_SHIFT_DEG[p]).to_radians()),
        }));
        // The branch current of the source flows from the inner node to the
        // star point: out of the bus.
        currents.push(Quantity {
            suffix: format!(".{ph}"),
            terms: vec![Term::Current(e, 0, -1.0)],
        });
    }
    let (r, l) = c.reactor;
    let mut voltages = phase_differences(bus, [neutral; 3]);
    if let Some(f) = &c.filter {
        // The reactor from the sources to the filter nodes, the capacitors
        // (behind their damping resistances) from the filter nodes to the
        // star point, and the grid-side reactor to the bus.
        let mut node = [None; 3];
        for (p, ph) in PHASES.iter().enumerate() {
            node[p] = b.inner(format!("V({}:filter:{ph})", c.name));
        }
        b.push(Box::new(CoupledRl::new(
            format!("{}:z", c.name),
            3,
            node,
            inner,
            r,
            l,
        )));
        let mut plates = node;
        if f.damping_resistance_ohm > 0.0 {
            for (p, ph) in PHASES.iter().enumerate() {
                plates[p] = b.inner(format!("V({}:damping:{ph})", c.name));
                b.push(Box::new(Resistor {
                    name: format!("{}:rd:{ph}", c.name),
                    a: node[p],
                    b: plates[p],
                    g: 1.0 / f.damping_resistance_ohm,
                    changes: Vec::new(),
                    next_change: 0,
                }));
            }
        }
        for (p, ph) in PHASES.iter().enumerate() {
            b.push(Box::new(Capacitor {
                name: format!("{}:c:{ph}", c.name),
                a: plates[p],
                b: neutral,
                c: f.capacitance_f,
                v_start: 0.0,
                f_prev: 0.0,
                saved: (0.0, 0.0),
            }));
        }
        let (rg, lg) = f.grid_side;
        let e = b.push(Box::new(CoupledRl::new(
            format!("{}:zg", c.name),
            3,
            node,
            bus,
            rg,
            lg,
        )));
        // The current into the bus is that of the grid-side reactor, from
        // the filter nodes to the bus; the current of the sources is
        // I(<name>.source.a) etc.
        let source: Vec<Quantity> = currents
            .drain(..)
            .map(|q| Quantity {
                suffix: format!(".source{}", q.suffix),
                terms: q.terms,
            })
            .collect();
        currents.extend(phase_quantities(e, "", 1.0));
        let filter = PHASES
            .iter()
            .enumerate()
            .map(|(p, ph)| Quantity {
                suffix: format!(".filter.{ph}"),
                terms: Builder::difference(node[p], neutral),
            })
            .collect::<Vec<_>>();
        voltages.extend(filter);
        dc_and_rest(b, c, currents, voltages, source)
    } else {
        b.push(Box::new(CoupledRl::new(
            format!("{}:z", c.name),
            3,
            bus,
            inner,
            r,
            l,
        )));
        dc_and_rest(b, c, currents, voltages, Vec::new())
    }
}

/// The dc side, and the expansion: the currents into the bus, that of the
/// dc side and those of the sources (with an LC filter).
fn dc_and_rest(
    b: &mut Builder,
    c: &model::ConverterCircuit,
    mut currents: Vec<Quantity>,
    voltages: Vec<Quantity>,
    source: Vec<Quantity>,
) -> Expansion {
    if let (Some(dc), Some(signal)) = (c.dc_nodes, &c.dc_current_signal) {
        let (plus, minus) = b.two_nodes(dc);
        // Direct current: the steady state at the frequency of the network
        // knows nothing of it, so the source is left out of the phasor
        // solution (and of the comparison with it) and starts with the
        // signal at t = 0.
        let excluded = std::mem::replace(&mut b.current_excluded, true);
        let e = b.push(Box::new(ControlledCurrentSource {
            name: format!("{}.dc", c.name),
            a: plus,
            b: minus,
            value: Followed::new(b.signal(signal)),
            phasor: Complex64::ZERO,
        }));
        b.current_excluded = excluded;
        currents.push(Quantity {
            suffix: ".dc".to_string(),
            terms: vec![Term::Current(e, 0, 1.0)],
        });
    }
    currents.extend(source);
    Expansion { currents, voltages }
}
