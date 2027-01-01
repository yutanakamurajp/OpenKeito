//! Converters: the source of the averaged grid-following and grid-forming
//! converters and their reactor. Their controls are blocks
//! (`model::expanded`).

use openkeito_model::{self as model, PHASES};

use super::switches::two_state;
use super::{
    phase_differences, phase_quantities, Builder, Expansion, Quantity, Term, PHASE_SHIFT_DEG,
};
use crate::element::{
    Breaker, Capacitor, ControlledCurrentSource, ControlledVoltageSource, ConverterDcSource,
    ConverterSource, CoupledRl, Followed, Node, Resistor, Switch,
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
    let mut phases = [(None, None, 0); 3];
    // A converter that can be blocked: each source behind a switch that the
    // block opens, and with diodes, a switch that it closes onto the
    // antiparallel diodes of the bridge.
    let source_nodes = match c.block {
        Some(blocked) => blocked_circuit(b, c, inner, blocked),
        None => inner,
    };
    for (p, ph) in PHASES.iter().enumerate() {
        phases[p] = (source_nodes[p], neutral, b.next_aux());
        let e = b.push(Box::new(ConverterSource {
            source: ControlledVoltageSource {
                name: format!("{}.{ph}", c.name),
                a: source_nodes[p],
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
                i_start: None,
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
        dc_and_rest(b, c, phases, currents, voltages, source)
    } else {
        let e = b.push(Box::new(CoupledRl::new(
            format!("{}:z", c.name),
            3,
            bus,
            inner,
            r,
            l,
        )));
        if c.block.is_some() {
            // The source can be cut from the reactor: the current into the
            // bus is that of the reactor (from the bus to the inner nodes),
            // the current of the sources I(<name>.source.a) etc.
            let source: Vec<Quantity> = currents
                .drain(..)
                .map(|q| Quantity {
                    suffix: format!(".source{}", q.suffix),
                    terms: q.terms,
                })
                .collect();
            currents.extend(phase_quantities(e, "", -1.0));
            return dc_and_rest(b, c, phases, currents, voltages, source);
        }
        dc_and_rest(b, c, phases, currents, voltages, Vec::new())
    }
}

/// The circuit of a converter that can be blocked (`block`, format 0.16):
/// per phase, from the inner node, a switch `<name>.source.<ph>` to the node
/// of the source, closed while <name>.unblocked is 1 (with "open" it opens
/// at its current zero, with "diodes" at once). With "diodes", also a switch
/// `<name>.bridge.<ph>` closed while <name>.blocked is 1 (opening at its
/// current zero) to a node from which the diodes `<name>.upper_diode.<ph>`
/// (to dc_nodes[0]) and `<name>.lower_diode.<ph>` (from dc_nodes[1]) lead:
/// the antiparallel diodes of a bridge whose switches are off. Returns the
/// nodes of the sources.
fn blocked_circuit(
    b: &mut Builder,
    c: &model::ConverterCircuit,
    inner: [Node; 3],
    kind: model::BlockedCircuit,
) -> [Node; 3] {
    let blocked = b.signal(&format!("{}.blocked", c.name));
    let unblocked = b.signal(&format!("{}.unblocked", c.name));
    let switch = |name: String, a: Node, bb: Node, closed: bool, command: usize, at_zero: bool| {
        Box::new(Switch {
            name,
            a,
            b: bb,
            k: 0,
            initially_closed: closed,
            close_time: None,
            open_time: None,
            open_at_current_zero: at_zero,
            command: Some(command),
            close_at_voltage_zero: false,
            signal_closed: closed,
            g_on: None,
            g_off: None,
            breaker: Breaker::new(closed),
        })
    };
    let diodes = match kind {
        model::BlockedCircuit::Diodes { dc_nodes } => Some(dc_nodes),
        model::BlockedCircuit::Open => None,
    };
    let mut sources = [None; 3];
    for (p, ph) in PHASES.iter().enumerate() {
        sources[p] = b.inner(format!("V({}:source:{ph})", c.name));
        b.push(switch(
            format!("{}.source.{ph}", c.name),
            sources[p],
            inner[p],
            true,
            unblocked,
            diodes.is_none(),
        ));
    }
    if let Some(dc) = diodes {
        let (plus, minus) = b.two_nodes(dc);
        for (p, ph) in PHASES.iter().enumerate() {
            let node = b.inner(format!("V({}:bridge:{ph})", c.name));
            b.push(switch(
                format!("{}.bridge.{ph}", c.name),
                inner[p],
                node,
                false,
                blocked,
                true,
            ));
            for (name, a, bb) in [("upper_diode", node, plus), ("lower_diode", minus, node)] {
                let e = two_state(
                    format!("{}.{name}.{ph}", c.name),
                    a,
                    bb,
                    model::default_on_resistance(),
                    model::default_off_resistance(),
                    None,
                );
                // On the dc part of the steady state the diodes hold the
                // nodes of the bridge there (they block).
                b.current_dc = b.component_dc;
                b.push_diode(e);
                b.current_dc = false;
            }
        }
    }
    sources
}

/// The dc side, and the expansion: the currents into the bus, that of the
/// dc side and those of the sources (with an LC filter).
fn dc_and_rest(
    b: &mut Builder,
    c: &model::ConverterCircuit,
    phases: [(Node, Node, usize); 3],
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
        let source = ControlledCurrentSource {
            name: format!("{}.dc", c.name),
            a: plus,
            b: minus,
            value: Followed::new(b.signal(signal)),
            phasor: Complex64::ZERO,
        };
        // On the dc part of the steady state (format 0.16 on), it draws the
        // power of the operating point in the dc solution.
        let e = if b.component_dc {
            b.current_dc = true;
            let e = b.push(Box::new(ConverterDcSource {
                source,
                phases,
                floor_v: 0.1 * c.rated_dc_voltage_v,
                power_w: 0.0,
                share: 1.0,
                rated_v: c.rated_dc_voltage_v,
                v_guess: c.rated_dc_voltage_v,
                modulation_limit: c.modulation_limit,
                source_peak_v: 0.0,
            }));
            b.current_dc = false;
            e
        } else {
            b.push(Box::new(source))
        };
        b.current_excluded = excluded;
        currents.push(Quantity {
            suffix: ".dc".to_string(),
            terms: vec![Term::Current(e, 0, 1.0)],
        });
    }
    currents.extend(source);
    Expansion { currents, voltages }
}
