//! Converters: the source of the averaged grid-following and grid-forming
//! converters and their reactor. Their controls are blocks
//! (`model::expanded`).

use openkeito_model::{self as model, PHASES};

use super::{phase_differences, Builder, Expansion, Quantity, Term, PHASE_SHIFT_DEG};
use crate::element::{
    ControlledCurrentSource, ControlledVoltageSource, ConverterSource, CoupledRl, Followed,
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
    b.push(Box::new(CoupledRl::new(
        format!("{}:z", c.name),
        3,
        bus,
        inner,
        r,
        l,
    )));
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
    Expansion {
        currents,
        voltages: phase_differences(bus, [neutral; 3]),
    }
}
