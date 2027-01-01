//! A switch opens and the current of a coil charges the capacitance at its node (#513). The
//! diode that takes over conducts once the node has come to the other rail, also where that
//! takes a small part of the time step. Until then the coil, the capacitance and the
//! resistance in series with it are a series RLC circuit, after it the current falls by a
//! line: `Leg::exact` takes both from the equations, not from the solver.

mod common;

use common::{run_model, Run};
use serde_json::{json, Value};

const H: f64 = 1e-5;
const V: f64 = 400.0;
const E: f64 = 200.0;
const L: f64 = 1e-3;
const I: f64 = 20.0;
const STEPS: f64 = 5.0;

/// Where the capacitance of a leg lies. Between the rails is a dc source, so that the
/// circuit is the same in all of them.
#[derive(Clone, Copy, Debug)]
enum At {
    /// Across the diode, its first terminal at the cathode or at the anode.
    Diode,
    DiodeTurned,
    /// Across the switch.
    Switch,
    /// Across the diode, with its value from a control signal.
    Controlled,
    /// Half of it in series with a 100 times larger one that holds the lower rail.
    Rail,
    /// No capacitance: the diode takes the current over at once.
    Nowhere,
}

/// One leg between `V` and gnd with a coil to `E`. The upper switch opens at `open` steps
/// with the current `amperes`, which charges the capacitance in `share` of a step.
#[derive(Clone, Copy, Debug)]
struct Leg {
    share: f64,
    open: f64,
    amperes: f64,
    at: At,
    /// The resistance in series with the capacitance, on the side of the node or of the rail.
    ohms: f64,
    at_the_rail: bool,
}

impl Leg {
    fn new(share: f64, open: f64, at: At) -> Leg {
        Leg {
            share,
            open,
            amperes: I,
            at,
            ohms: 0.0,
            at_the_rail: false,
        }
    }

    fn farads(&self) -> f64 {
        self.share * H * self.amperes / (V - self.ohms * self.amperes)
    }

    /// Its elements; `k` ends their names and those of the nodes.
    fn components(&self, k: usize) -> Vec<Value> {
        let n = |name: &str| format!("{name}{k}");
        let i0 = self.amperes - (V - E) * self.open * H / L;
        let mut all = vec![
            json!({"type": "voltage_source", "name": n("E"), "nodes": [n("p"), "gnd"], "waveform": {"type": "dc", "value": V}}),
            json!({"type": "voltage_source", "name": n("O"), "nodes": [n("o"), "gnd"], "waveform": {"type": "dc", "value": E}}),
            json!({"type": "switch", "name": n("S"), "nodes": [n("p"), n("a")], "initially_closed": true, "open_at_current_zero": false, "open_time_s": self.open * H}),
            json!({"type": "diode", "name": n("D"), "nodes": ["gnd", n("a")]}),
            json!({"type": "inductor", "name": n("L"), "nodes": [n("a"), n("o")], "inductance_h": L, "initial_current_a": i0}),
        ];
        // From the node to the rail at the far end of the capacitance, with its voltage.
        let (mut ends, volts) = match self.at {
            At::Diode | At::Controlled => ([n("a"), "gnd".into()], V),
            At::DiodeTurned => (["gnd".into(), n("a")], -V),
            At::Switch => ([n("p"), n("a")], 0.0),
            At::Rail => ([n("a"), n("m")], V),
            At::Nowhere => return all,
        };
        if let At::Rail = self.at {
            // The capacitor `B` would take 1 % of the charge: the source beside it holds m.
            all.push(json!({"type": "capacitor", "name": n("B"), "nodes": ["gnd", n("m")], "capacitance_f": 1e-3}));
            all.push(json!({"type": "voltage_source", "name": n("M"), "nodes": [n("m"), "gnd"], "waveform": {"type": "dc", "value": 0.0}}));
        }
        if self.ohms > 0.0 {
            let node_first = ends[0] == n("a");
            let k = usize::from(node_first == self.at_the_rail);
            all.push(json!({"type": "resistor", "name": n("R"), "nodes": [ends[k], n("s")], "resistance_ohm": self.ohms}));
            ends[k] = n("s");
        }
        all.push(if let At::Controlled = self.at {
            json!({"type": "controlled_capacitor", "name": n("C"), "nodes": ends, "signal": "c", "minimum_capacitance_f": 1e-12, "keep": "voltage",
                   "initial_capacitance_f": self.farads()})
        } else {
            json!({"type": "capacitor", "name": n("C"), "nodes": ends, "capacitance_f": self.farads(), "initial_voltage_v": volts})
        });
        all
    }

    /// The time from the opening to the closing of the diode, and the current of the coil
    /// at the end of the run. The node is at v = u - R i with C du/dt = -i, L di/dt = v - E;
    /// steps of 1/20000 of the charge of the classical Runge-Kutta method.
    fn exact(&self) -> (f64, f64) {
        let rest = (STEPS - self.open) * H;
        if let At::Nowhere = self.at {
            return (0.0, self.amperes - E / L * rest);
        }
        let (c, r) = (self.farads(), self.ohms);
        let slope = |(i, u): (f64, f64)| ((u - r * i - E) / L, -i / c);
        let d = self.share * H / 2e4;
        let (mut x, mut t) = ((self.amperes, V), 0.0);
        loop {
            let along = |k: (f64, f64), d: f64| (x.0 + d * k.0, x.1 + d * k.1);
            let k1 = slope(x);
            let k2 = slope(along(k1, 0.5 * d));
            let k3 = slope(along(k2, 0.5 * d));
            let k4 = slope(along(k3, d));
            let mean = |a: f64, b: f64, c: f64, e: f64| (a + 2.0 * b + 2.0 * c + e) / 6.0;
            let k = (mean(k1.0, k2.0, k3.0, k4.0), mean(k1.1, k2.1, k3.1, k4.1));
            x = along(k, d);
            t += d;
            if x.1 - r * x.0 <= 0.0 {
                return (t, x.0 - E / L * (rest - t));
            }
            assert!(t < rest, "the charge does not end");
        }
    }

    /// What the coil loses where the diode closes at the command.
    fn loss(&self) -> f64 {
        (V - self.ohms * self.amperes) * self.share * H / (2.0 * L)
    }
}

/// A circuit of its own, by which the others are solved part by part (`sim/each.rs`).
fn apart() -> Vec<Value> {
    vec![
        json!({"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"], "waveform": {"type": "dc", "value": 1.0}}),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
               "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                          "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        json!({"type": "resistor", "name": "RX", "nodes": ["x2", "gnd"], "resistance_ohm": 300.0}),
    ]
}

/// The run of `components` as a whole and beside a circuit of its own.
fn both_paths(components: &[Value], controls: &Value, outputs: &Value, set: &Value) -> [Run; 2] {
    [false, true].map(|divided| {
        let mut all = components.to_vec();
        if divided {
            all.extend(apart());
        }
        let mut model = json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": H, "end_time_s": STEPS * H, "method": "2s-dirk",
                           "switching": "interpolated", "initialization": "none",
                           "partitioning": "every_line"},
            "components": all, "controls": controls, "outputs": outputs,
        });
        for (key, value) in set.as_object().unwrap() {
            model["simulation"][key] = value.clone();
        }
        let run = run_model(&model);
        assert_eq!(run.stats.switching_by_parts, divided);
        run
    })
}

/// The runs of `legs` in one part: resistors between the sources join them, and change
/// nothing in any.
fn run(legs: &[Leg], more: &[Value], set: &Value) -> [Run; 2] {
    let value = json!([{"type": "constant", "name": "c", "value": legs[0].farads()}]);
    let mut components: Vec<Value> = Vec::new();
    let mut outputs = Vec::new();
    for (k, leg) in legs.iter().enumerate() {
        components.extend(leg.components(k));
        outputs.push(json!({"type": "branch_current", "component": format!("L{k}")}));
        if k > 0 {
            components.push(json!({"type": "resistor", "name": format!("J{k}"), "nodes": [format!("p{}", k - 1), format!("p{k}")], "resistance_ohm": 1e3}));
        }
    }
    components.extend_from_slice(more);
    both_paths(&components, &value, &json!(outputs), set)
}

fn closings(run: &Run, name: &str) -> Vec<f64> {
    let events = run.stats.events.iter();
    let closes = events.filter(|e| e.component == name && e.action == "close");
    closes.map(|e| e.time_s).collect()
}

/// The diode of every leg closes once, `within` that share of its charge of the exact
/// time, and the coil loses no more than that share of what an early closing takes.
fn check(run: &Run, legs: &[Leg], within: f64, what: &str) {
    for (k, leg) in legs.iter().enumerate() {
        let (at, current) = leg.exact();
        let closed = closings(run, &format!("D{k}"));
        assert_eq!(closed.len(), 1, "{what}, {leg:?}: {closed:?}");
        let off = (closed[0] - leg.open * H - at).abs();
        assert!(
            off <= within * leg.share * H,
            "{what}, {leg:?}: closes after {} s, {at} s are right",
            closed[0] - leg.open * H
        );
        let end = run.rows.last().unwrap()[run.col(&format!("I(L{k})"))];
        // 2 mA: the resistances of the contacts and of the blocking elements.
        assert!(
            (end - current).abs() < within * leg.loss() + 2e-3,
            "{what}, {leg:?}: {end} A, {current} A are right"
        );
    }
}

/// The charge takes 1 to 40 % of a step, and the command lies anywhere in the step. Taken at
/// once, the diode would close the whole charge early, and the coil would lose 0.02 to
/// 0.8 A. At t = 0 no diode waits (`at_t_0_no_diode_waits`).
#[test]
fn a_diode_waits_until_the_capacitance_beside_it_is_charged() {
    for open in [2.0, 2.1, 2.5, 2.9, 2.96] {
        for share in [0.01, 0.03, 0.1, 0.2, 0.4] {
            let leg = Leg::new(share, open, At::Diode);
            for out in run(&[leg], &[], &json!({})) {
                check(&out, &[leg], 0.15, "one leg");
            }
        }
    }
}

/// The charge goes on over the grid point, 0.01 of a step after the command: what was
/// known at the command says nothing of the next step.
#[test]
fn a_charge_goes_on_over_a_grid_point() {
    for share in [0.0105, 0.012, 0.014] {
        let leg = Leg::new(share, 2.99, At::Diode);
        for out in run(&[leg], &[], &json!({})) {
            check(&out, &[leg], 0.15, "over a grid point");
        }
    }
}

/// The capacitance of a leg can lie across the switch as well, or go to the rail by way of
/// a source, either way round, with a resistance on either side. A large resistance across
/// the diode is no way to it.
#[test]
fn the_capacitance_may_lie_anywhere_between_the_node_and_the_rails() {
    let leak = [
        json!({"type": "resistor", "name": "RD", "nodes": ["gnd", "a0"], "resistance_ohm": 1e6}),
        json!({"type": "resistor", "name": "RP", "nodes": ["a0", "p0"], "resistance_ohm": 1e6}),
    ];
    for at in [
        At::Diode,
        At::DiodeTurned,
        At::Switch,
        At::Rail,
        At::Controlled,
    ] {
        for (ohms, at_the_rail) in [(0.0, false), (8.0, false), (8.0, true)] {
            let leg = Leg {
                ohms,
                at_the_rail,
                ..Leg::new(0.1, 2.3, at)
            };
            for more in [&[][..], &leak[..]] {
                for out in run(&[leg], more, &json!({})) {
                    check(&out, &[leg], 0.12, "places");
                }
            }
        }
    }
}

/// Three legs are cut at one instant. The diode without a capacitance closes there, the
/// others wait, and go on waiting when the first of them closes. Nothing else happens: one
/// instant for the command, and one for the end of each charge.
#[test]
fn diodes_wait_each_for_its_own_charge() {
    let at = [At::Diode, At::Switch, At::Nowhere];
    for (share, amperes) in [
        ([0.1, 0.2, 0.0], [I; 3]),
        ([0.05, 0.25, 0.0], [I; 3]),
        ([0.2, 0.1, 0.0], [I; 3]),
        ([0.02, 0.07, 0.0], [37.0, 13.0, 18.0]),
    ] {
        let leg = |k: usize| Leg {
            amperes: amperes[k],
            ..Leg::new(share[k], 2.3, at[k])
        };
        let legs = [leg(0), leg(1), leg(2)];
        for out in run(&legs, &[], &json!({})) {
            check(&out, &legs, 0.12, "three legs");
            assert_eq!(out.stats.instants_within_steps, 3, "{share:?}");
        }
    }
}

/// A charge that is not worth a wait: the diode closes at the command, as without a
/// capacitance. The trial step is so much longer than the charge that it takes most of the
/// current from the coil, and the charge seems to last 0.01 of a step however short it is.
/// Placed there, or at any place after the end of the charge, the diode closed at up to
/// 100 kV, and the coil had lost up to 98 % of its current (#539). A leg beside it with a
/// longer charge goes on waiting.
#[test]
fn a_charge_far_shorter_than_a_step_takes_nothing_from_the_coil() {
    let slow = Leg::new(0.1, 0.0, At::Diode);
    for open in [2.0, 2.3, 2.9, 2.999] {
        for share in [1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 5e-4] {
            for (at, ohms) in [(At::Diode, 0.0), (At::Switch, 0.0), (At::Switch, 8.0)] {
                let short = Leg {
                    ohms,
                    ..Leg::new(share, open, at)
                };
                for legs in [&[short][..], &[short, Leg { open, ..slow }][..]] {
                    for out in run(legs, &[], &json!({})) {
                        let closed = closings(&out, "D0");
                        assert!(!closed.is_empty(), "{legs:?}");
                        if share < 1e-6 {
                            // No part is made as short as that.
                            assert_eq!(closed, [open * H], "{legs:?}");
                        }
                        for t in closed {
                            let after = (t - open * H) / H;
                            assert!(after.abs() < 1e-3, "{legs:?}: closes after {after} steps");
                        }
                        let end = out.rows.last().unwrap()[out.col("I(L0)")];
                        let current = short.exact().1;
                        assert!(
                            (end - current).abs() < 4e-3,
                            "{legs:?}: {end} A, {current} A are right"
                        );
                        if legs.len() > 1 {
                            let off = closings(&out, "D1")[0] - open * H - legs[1].exact().0;
                            assert!(off.abs() < 0.15 * 0.1 * H, "{legs:?}: {off} s");
                        }
                    }
                }
            }
        }
    }
}

/// Gives the switches and diodes contacts of `ohms`, which block with 10 Gohm.
fn with_contacts(all: &mut [Value], ohms: f64) {
    for e in all {
        if e["type"] == "switch" || e["type"] == "diode" {
            e["on_resistance_ohm"] = json!(ohms);
            e["off_resistance_ohm"] = json!(1e10);
        }
    }
}

/// Contacts of nanoohms make the shortest part 0.005 to 0.02 of a step, and those of 20 nohm
/// 0.0005, among which a diode may wait. A charge that ends within it, or within a part that
/// the next command makes as short, cannot be placed: the diode closes at the command, not at
/// the end of the part, by when the node had run on far beyond the rail (#539).
#[test]
fn a_charge_too_short_to_be_placed_is_not_waited_for() {
    for (share, open, next, ohms) in [
        (0.004, 2.978, None, 5e-10),
        (0.008, 2.978, None, 1e-9),
        (1e-5, 2.0, Some(2.003), 1e-9),
        (1e-5, 2.0, Some(2.003), 2e-9),
        (1e-9, 2.0, Some(2.0002), 2e-8),
        (1e-7, 2.0, Some(2.0004), 2e-8),
    ] {
        let leg = Leg::new(share, open, At::Switch);
        let mut all = leg.components(0);
        if let Some(next) = next {
            all.push(json!({"type": "switch", "name": "SN", "nodes": ["p0", "n"], "initially_closed": true, "open_at_current_zero": false, "open_time_s": next * H}));
            all.push(json!({"type": "resistor", "name": "RN", "nodes": ["n", "gnd"], "resistance_ohm": 100.0}));
        }
        with_contacts(&mut all, ohms);
        let outputs = json!([{"type": "branch_current", "component": "L0"}]);
        for out in both_paths(&all, &json!([]), &outputs, &json!({})) {
            assert_eq!(closings(&out, "D0"), [open * H], "{leg:?}, {ohms} ohm");
            let end = out.rows.last().unwrap()[out.col("I(L0)")];
            let current = leg.exact().1;
            assert!(
                (end - current).abs() < 1.1 * leg.loss() + 2e-3,
                "{leg:?}, {ohms} ohm: {end} A, {current} A are right"
            );
        }
    }
}

/// The diode closed at the command, and the coil has the current that it has without a
/// capacitance: what an early closing takes from it is lost.
fn closed_at_once(run: &Run, leg: &Leg, what: &str) {
    assert_eq!(closings(run, "D0"), [leg.open * H], "{what}, {leg:?}");
    let current = Leg {
        at: At::Nowhere,
        ..*leg
    }
    .exact()
    .1;
    let end = run.rows.last().unwrap()[run.col("I(L0)")];
    assert!(
        (end - current).abs() < 4e-3,
        "{what}, {leg:?}: {end} A, {current} A are right"
    );
}

/// At t = 0 no diode waits for a charge, be it 1e-10 or 0.2 of a step, with a command there and in a circuit
/// without any, which starts with the current in the coil and the switch open; also where the
/// parts take the first step on their own. The row of t = 0 shows the
/// node between the rails: the capacitance goes to the lower one through the contact.
#[test]
fn at_t_0_no_diode_waits() {
    for share in [1e-10, 1e-7, 1e-6, 1e-5, 5e-4, 0.003, 0.04, 0.1, 0.2] {
        for (at, ohms) in [(At::Diode, 0.0), (At::Switch, 0.0), (At::Switch, 8.0)] {
            let leg = Leg {
                ohms,
                ..Leg::new(share, 0.0, at)
            };
            for command in [true, false] {
                let mut all = leg.components(0);
                if !command {
                    // Without the switch the upper rail can be a part of its own.
                    let rail = matches!(at, At::Diode);
                    all.retain(|e| e["type"] != "switch" && !(rail && e["name"] == "E0"));
                }
                let outputs = json!([{"type": "branch_current", "component": "L0"}, {"type": "node_voltage", "node": "a0"}]);
                for out in both_paths(&all, &json!([]), &outputs, &json!({})) {
                    closed_at_once(&out, &leg, &format!("command {command}"));
                    let node = out.rows[0][out.col("V(a0)")];
                    let between = (-1.0..=V + 1.0).contains(&node);
                    assert!(between, "{leg:?}, command {command}: {node} V");
                }
            }
        }
    }
}

/// Two diodes in series, with contacts of 5 nohm and 1e-19 F beside one of them, take over 20 A at
/// t = 0. A diode that waited there, and closed once the solution showed it forward, asked for a
/// matrix that is refused (E208), and the run ended (#539).
#[test]
fn a_start_with_contacts_of_nanoohms_goes_on() {
    let contact = |name: &str, from: &str, to: &str| {
        json!({"type": "diode", "name": name, "nodes": [from, to],
               "on_resistance_ohm": 5.4e-9, "off_resistance_ohm": 1.1e11})
    };
    let all = [
        json!({"type": "voltage_source", "name": "E", "nodes": ["gnd", "n"], "waveform": {"type": "dc", "value": 2750.0}}),
        contact("D1", "w", "x"),
        contact("D2", "n", "w"),
        json!({"type": "capacitor", "name": "C", "nodes": ["w", "n"], "capacitance_f": 1.25e-19, "initial_voltage_v": 2750.0}),
        json!({"type": "inductor", "name": "L", "nodes": ["x", "m"], "inductance_h": 1e-3, "initial_current_a": 20.0}),
        json!({"type": "voltage_source", "name": "O", "nodes": ["m", "gnd"], "waveform": {"type": "dc", "value": 880.0}}),
    ];
    let h = 1.4e-7;
    let outputs = json!([{"type": "branch_current", "component": "L"}, {"type": "node_voltage", "node": "x"}]);
    let set = json!({"time_step_s": h, "end_time_s": 5.0 * h});
    for out in both_paths(&all, &json!([]), &outputs, &set) {
        for (k, row) in out.rows.iter().enumerate() {
            let current = 20.0 - (2750.0 + 880.0) / 1e-3 * k as f64 * h;
            assert!((row[out.col("I(L)")] - current).abs() < 2e-5, "{k}");
            assert!((row[out.col("V(x)")] + 2750.0).abs() < 1e-3, "{k}");
        }
    }
}

/// Contacts of nanoohms make the shortest part 0.005 to 0.02 of a step, longer than the 0.001
/// from which on a charge is waited for. Among parts so long its end cannot be placed: no
/// diode waits there, also not for a charge that lasts longer. (One that lasts longer than the
/// trial step, 0.29 of the rest of the step, ends where the solution shows it, as ever.)
#[test]
fn among_long_parts_no_diode_waits() {
    for ohms in [5e-10, 1e-9, 2e-9] {
        for (open, longest) in [(2.0, 0.25), (2.3, 0.17), (2.9, 0.025)] {
            for share in [0.004, 0.012, 0.3 * longest, longest] {
                let leg = Leg::new(share, open, At::Switch);
                let mut all = leg.components(0);
                with_contacts(&mut all, ohms);
                let outputs = json!([{"type": "branch_current", "component": "L0"}]);
                for out in both_paths(&all, &json!([]), &outputs, &json!({})) {
                    closed_at_once(&out, &leg, &format!("{ohms} ohm"));
                }
            }
        }
    }
}

/// Two bridges with a transformer between them, one of them freewheeling: its diodes carry
/// 980 A when the switches of the other open. The voltage at the coil turns round, and the
/// current falls to zero within 0.75 of a step. The circuit is held to ground by 1 Mohm alone, and the
/// shortest part is 0.05 of a step. Diodes that waited there for a charge of 0.003 of a step were
/// passed by: the solution ran on beyond its end, took the current from the freewheeling
/// diodes, and these opened at the command (#539).
#[test]
fn a_diode_that_carries_current_does_not_open_at_a_command() {
    let h = 3e-6;
    let (ohms, source, other, coil) = (6e-5, 48.0, 11.0, 1.5e-7);
    for open in [9.2, 12.18, 12.3, 15.18] {
        let contact = json!({"on_resistance_ohm": ohms, "off_resistance_ohm": 3e8});
        let of = |kind: &str, name: &str, from: &str, to: &str, more: Value| {
            let mut e = json!({"type": kind, "name": name, "nodes": [from, to]});
            let e_ = e.as_object_mut().unwrap();
            e_.extend(more.as_object().unwrap().clone());
            if kind == "diode" || kind == "switch" {
                e_.extend(contact.as_object().unwrap().clone());
            }
            e
        };
        let dc = |v: f64| json!({"waveform": {"type": "dc", "value": v}});
        let times = json!({"close_time_s": 0.5 * h, "open_time_s": open * h, "open_at_current_zero": false});
        let all = [
            of("voltage_source", "E1", "p", "gnd", dc(source)),
            of("voltage_source", "E2", "q", "m", dc(other)),
            of("resistor", "RM", "m", "gnd", json!({"resistance_ohm": 1e6})),
            of("diode", "D1", "gnd", "x", json!({})),
            of("diode", "D2", "y", "p", json!({})),
            of("switch", "S3", "u", "m", times.clone()),
            of("switch", "S4", "q", "v", times),
            of("diode", "D3", "u", "q", json!({})),
            of("diode", "D4", "m", "v", json!({})),
            of(
                "capacitor",
                "C3",
                "u",
                "m",
                json!({"capacitance_f": 1.6e-9}),
            ),
            of(
                "capacitor",
                "C4",
                "v",
                "m",
                json!({"capacitance_f": 1.6e-9}),
            ),
            of("inductor", "L", "x", "z", json!({"inductance_h": coil})),
            json!({"type": "transformer", "name": "TR", "windings": [["z", "y"], ["u", "v"]],
                   "rated_voltage_kv": [0.05, 0.01], "rated_power_mva": 0.027, "rated_frequency_hz": 1e4,
                   "impedance_percent": 6.0, "no_load_current_percent": 1.0}),
        ];
        // The loop seen from the first bridge: the coil and the leakage, two contacts there and
        // two of the other bridge, and 5 times the voltage of that, which turns round.
        let leakage = 0.06 * 50.0 * 50.0 / 27e3 / (2.0 * std::f64::consts::PI * 1e4);
        let r = 2.0 * ohms * (1.0 + 25.0);
        let tau = (coil + leakage) / r;
        let current = (5.0 * other - source) / r * (1.0 - (-(open - 0.5) * h / tau).exp());
        let zero = tau * (1.0 + current * r / (5.0 * other + source)).ln();
        let outputs = json!([{"type": "branch_current", "component": "L"}]);
        let set = json!({"time_step_s": h, "end_time_s": 18.0 * h});
        for out in both_paths(&all, &json!([]), &outputs, &set) {
            for name in ["D1", "D2"] {
                let events = out.stats.events.iter();
                let opens = events.filter(|e| e.component == name && e.action == "open");
                let after: Vec<f64> = opens.map(|e| e.time_s / h - open).collect();
                assert_eq!(after.len(), 1, "{name}, {open}: {after:?}");
                // The current of magnetization, 1 %, is left out of the loop.
                let right = zero / h;
                assert!(
                    (after[0] - right).abs() < 0.02 * right,
                    "{name}, {open}: {after:?}, {right}"
                );
            }
        }
    }
}

/// Two legs that nothing joins are two parts, each with nodes numbered from the first: a diode
/// is not taken for one beside the capacitance of the other leg.
#[test]
fn a_capacitance_belongs_to_the_diodes_of_its_own_part() {
    for at in [[At::Nowhere, At::Diode], [At::Switch, At::Nowhere]] {
        let legs = at.map(|at| Leg::new(0.1, 2.3, at));
        let components = [legs[0].components(0), legs[1].components(1)].concat();
        let current = |k: usize| json!({"type": "branch_current", "component": format!("L{k}")});
        for partitioning in ["off", "every_line"] {
            let run = run_model(&json!({
                "format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": H, "end_time_s": STEPS * H, "method": "2s-dirk",
                               "switching": "interpolated", "initialization": "none",
                               "partitioning": partitioning},
                "components": components, "controls": [], "outputs": [current(0), current(1)],
            }));
            check(&run, &legs, 0.12, partitioning);
        }
    }
}

/// With `grid` a state changes at grid points alone: a diode that waited there would close a
/// step late, 0.9 of one after the end of the charge. It closes at the command, 0.1 early.
#[test]
fn with_grid_a_diode_does_not_wait() {
    let leg = Leg::new(0.1, 2.0, At::Diode);
    for out in run(&[leg], &[], &json!({"switching": "grid"})) {
        assert_eq!(closings(&out, "D0"), [2.0 * H]);
    }
}

/// Under the trapezoidal rule a diode does not wait: it would lose about as much while it
/// waits (#517), and closes at the command as it did.
#[test]
fn under_the_trapezoidal_rule_a_diode_does_not_wait() {
    let leg = Leg::new(0.1, 2.0, At::Diode);
    for out in run(&[leg], &[], &json!({"method": "trapezoidal"})) {
        assert_eq!(closings(&out, "D0"), [2.0 * H]);
    }
}

/// At the command a charged capacitor also takes over the 40 A of a thyristor whose gate has
/// ended: 200 A/us, so its current ends after 0.02 of a step. Shorter trial steps find that,
/// and in the first of them the diode would be forward too, 0.03 to 0.07 of a step after
/// the command. It still waits for its own charge.
#[test]
fn a_diode_waits_while_a_thyristor_is_asked() {
    let beside = [
        json!({"type": "voltage_source", "name": "ET", "nodes": ["q", "gnd"], "waveform": {"type": "dc", "value": V}}),
        json!({"type": "thyristor", "name": "T", "nodes": ["q", "b"], "gate": "g"}),
        json!({"type": "resistor", "name": "RT", "nodes": ["b", "gnd"], "resistance_ohm": 10.0}),
        json!({"type": "capacitor", "name": "CT", "nodes": ["b", "c"], "capacitance_f": 2e-7, "initial_voltage_v": V}),
        json!({"type": "inductor", "name": "LT", "nodes": ["c", "d"], "inductance_h": 2e-6}),
        json!({"type": "switch", "name": "SX", "nodes": ["d", "q"], "close_time_s": 2.0 * H}),
        json!({"type": "resistor", "name": "JT", "nodes": ["q", "p0"], "resistance_ohm": 1e3}),
    ];
    let gate =
        json!([{"type": "step", "name": "g", "time_s": 0.5 * H, "before": 1.0, "after": 0.0}]);
    for share in [0.03, 0.05, 0.07] {
        let leg = Leg::new(share, 2.0, At::Diode);
        let mut components = leg.components(0);
        components.extend_from_slice(&beside);
        let outputs = json!([{"type": "branch_current", "component": "L0"}]);
        for out in both_paths(&components, &gate, &outputs, &json!({})) {
            check(&out, &[leg], 0.15, "beside a thyristor");
            let mut events = out.stats.events.iter();
            let ends = events.find(|e| e.component == "T" && e.action == "open");
            let after = ends.expect("the thyristor goes out").time_s - 2.0 * H;
            assert!(after < 0.03 * H, "{after}");
        }
    }
}

/// The coil comes in two pieces with 0.46 uohm between them, and sums solve t = 0+ of the
/// part. The matrix of a part as short as the charge (0.0036 of a step) is refused there
/// and would end the run, so the diode does not wait: the run goes on, and the coil
/// loses what an early closing takes. Its current otherwise is that of 8.12 mH and 31.7 ohm.
#[test]
fn no_diode_waits_where_sums_solve_the_start() {
    let (volts, amperes, ohms, open) = (894.0, 41.8, 31.7, 2.9 * H);
    let (l1, l2, farads) = (3.01e-3, 5.11e-3, 1.7e-9);
    let components = [
        json!({"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": volts}}),
        json!({"type": "switch", "name": "S", "nodes": ["p", "a"], "initially_closed": true, "open_at_current_zero": false, "open_time_s": open}),
        json!({"type": "diode", "name": "D", "nodes": ["gnd", "a"]}),
        json!({"type": "capacitor", "name": "C", "nodes": ["p", "a"], "capacitance_f": farads}),
        json!({"type": "inductor", "name": "L1", "nodes": ["a", "x"], "inductance_h": l1, "initial_current_a": amperes}),
        json!({"type": "resistor", "name": "RM", "nodes": ["x", "y"], "resistance_ohm": 4.6e-7}),
        json!({"type": "inductor", "name": "L2", "nodes": ["y", "o"], "inductance_h": l2, "initial_current_a": amperes}),
        json!({"type": "resistor", "name": "RL", "nodes": ["o", "gnd"], "resistance_ohm": ohms}),
    ];
    let outputs = json!([{"type": "branch_current", "component": "L1"}]);
    let decay = |i: f64, end: f64, t: f64| end + (i - end) * (-ohms * t / (l1 + l2)).exp();
    let at_the_command = decay(amperes, volts / ohms, open);
    let right = decay(at_the_command, 0.0, STEPS * H - open);
    let loss = volts * (farads * volts / at_the_command) / (2.0 * (l1 + l2));
    for out in both_paths(&components, &json!([]), &outputs, &json!({})) {
        assert_eq!(closings(&out, "D"), [open]);
        let end = out.rows.last().unwrap()[out.col("I(L1)")];
        assert!(
            (end - right).abs() < 2.0 * loss,
            "{end} A, {right} A are right"
        );
    }
}
