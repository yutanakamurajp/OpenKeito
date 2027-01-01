//! Nodes that a small resistance joins and that inductances alone hold. At
//! t = 0+ an inductance is eps / L, about 1e-13 S, which the rounding of the
//! conductance of the resistance hides: E208 stopped such runs although the
//! circuit fixes their solution. The second solution at t = 0+ now sums the
//! node equations of such a set, every later matrix of the part must keep its
//! condition below 1e12, whatever switches in the run, and the solutions of
//! the part are refined until they settle.

mod common;

use common::{taken_back, try_run};
use serde_json::{json, Value};

fn part(kind: &str, name: &str, nodes: [&str; 2], key: &str, value: f64) -> Value {
    json!({"type": kind, "name": name, "nodes": nodes, key: value})
}
fn r(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    part("resistor", name, [a, b], "resistance_ohm", ohms)
}
fn l(name: &str, a: &str, b: &str, henries: f64) -> Value {
    part("inductor", name, [a, b], "inductance_h", henries)
}
fn source(name: &str, node: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
        "waveform": {"type": "dc", "value": volts}})
}
fn opens(name: &str, a: &str, b: &str, time_s: f64) -> Value {
    json!({"type": "switch", "name": name, "nodes": [a, b], "initially_closed": true,
        "open_at_current_zero": false, "open_time_s": time_s})
}

/// 100 V - 1 ohm - L1 - x - Rm - y - L2 - `load` ohm.
fn surge(l1: f64, rm: f64, l2: f64, load: f64) -> Vec<Value> {
    vec![
        source("E", "s", 100.0),
        r("Rs", "s", "a", 1.0),
        l("L1", "a", "x", l1),
        r("Rm", "x", "y", rm),
        l("L2", "y", "c", l2),
        r("Rl", "c", "gnd", load),
    ]
}

fn model(components: &[Value], nodes: &[&str], h: f64, method: &str, solver: &str) -> Value {
    let outputs: Vec<Value> = (nodes.iter())
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 20.0 * h, "method": method,
            "linear_solver": solver},
        "components": components,
        "outputs": outputs
    })
}

const METHODS: [(&str, &str); 4] = [
    ("2s-dirk", "dense"),
    ("2s-dirk", "sparse"),
    ("trapezoidal", "dense"),
    ("trapezoidal", "sparse"),
];

/// Every method, solver and order (as given, reversed, rotated).
fn every_way(
    components: &[Value],
    nodes: &[&str],
    h: f64,
    mut check: impl FnMut(&str, Result<common::Run, openkeito_core::SimError>),
) {
    let mut orders = vec![components.to_vec(), components.to_vec()];
    orders[1].reverse();
    for k in 1..components.len() {
        let mut c = components.to_vec();
        c.rotate_left(k);
        orders.push(c);
    }
    for (method, solver) in METHODS {
        for (k, order) in orders.iter().enumerate() {
            let what = format!("{method}, {solver}, order {k}");
            check(&what, try_run(&model(order, nodes, h, method, solver)));
        }
    }
}

/// `components` without the resistance Rm: x and y are one node.
fn without_rm(components: &[Value]) -> Vec<Value> {
    let mut c = components.to_vec();
    c.retain(|c| c["name"] != "Rm");
    for c in &mut c {
        let nodes = c.get_mut("nodes").and_then(Value::as_array_mut);
        for node in nodes.into_iter().flatten() {
            if *node == "y" {
                *node = json!("x");
            }
        }
    }
    c
}

#[test]
fn a_pair_that_inductances_hold_divides_the_voltage() {
    // 1 mohm between 3 mH and 2 mH at 1 ns, and the same with 1e-6 S at x:
    // 1e9 times weaker than the resistance, on the ratio that finds a set.
    for shunt in [None, Some(1e6)] {
        let mut c = surge(3e-3, 1e-3, 2e-3, 50.0);
        c.extend(shunt.map(|ohms| r("Rg", "x", "gnd", ohms)));
        for (method, solver) in METHODS {
            let merged = model(&without_rm(&c), &["x"], 1e-9, method, "dense");
            let merged = try_run(&merged).unwrap().rows;
            let made = try_run(&model(&c, &["x", "y"], 1e-9, method, solver)).unwrap();
            for (k, (row, one)) in made.rows.iter().zip(&merged).enumerate() {
                assert!((row[0] - one[0]).abs() < 1e-4, "{k}: {row:?} {one:?}");
                assert!((row[1] - one[0]).abs() < 1e-4, "{k}: {row:?} {one:?}");
            }
        }
        every_way(&c, &["x", "y"], 1e-9, |what, run| {
            let run = run.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
            // i stays below 100 V x 20 ns / 5 mH = 0.4 mA: the resistances
            // take less than 0.03 V of E L2 / (L1 + L2).
            for row in run.rows.iter().filter(|_| shunt.is_none()) {
                assert!((row[0] - 40.0).abs() < 0.03, "{what}: {row:?}");
                assert!((row[1] - 40.0).abs() < 0.03, "{what}: {row:?}");
            }
        });
    }
}

#[test]
fn a_switch_that_takes_the_support_away_stops_the_run() {
    // L3 beside L1 opens after three steps: the condition of the steps rises
    // to 4.3e14, below the limit of main (5.6e14), and V(y) was
    // 25.09 V where E L2 / (L1 + L2) is 13.285 V.
    let h = 1.45e-8;
    let mut c = vec![
        source("E", "s", 100.0),
        r("Rs", "s", "a", 1.0),
        l("L1", "a", "x", 7.18),
        r("Rm", "x", "y", 2.1e-6),
        l("L2", "y", "gnd", 1.1),
        l("L3", "a", "w", 1.41e-4),
        opens("S", "w", "x", 3.0 * h),
    ];
    c.extend(taken_back("y", 1e5));
    // The dense solver: with the sparse one the first matrix at t = 0+ is
    // singular (W222), and the sums are not reached.
    for method in ["2s-dirk", "trapezoidal"] {
        for k in 0..c.len() {
            let mut c = c.clone();
            c.rotate_left(k);
            let e = try_run(&model(&c, &["y"], h, method, "dense"))
                .map(|r| r.rows)
                .expect_err(method)
                .to_diagnostic();
            assert_eq!(e.code, "E208", "{method}, order {k}: {e:?}");
            assert!(e.message.contains("t = 4.35e-8 s"), "{method}: {e:?}");
            assert!(e.message.contains("limit 1.0e12"), "{method}: {e:?}");
        }
    }
}

#[test]
fn a_short_part_of_a_step_is_examined_too() {
    // The condition of a part of a step is that of the step (1.8e9) over the
    // fraction that it covers. An instant in the middle of a step passes; one
    // 1e-5 before the grid point leaves a last part of 1.6e14, whose rounding
    // the row at the grid point would show (1.7 % in the study).
    let h = 6.34e-8;
    for (fraction, passes) in [(0.5, true), (0.99999, false)] {
        let mut c = vec![source("E", "s", 1e4), r("Rs", "s", "a", 530.0)];
        c.extend([
            l("L1", "a", "x", 2.57e-4),
            r("Rm", "x", "y", 4.52e-6),
            l("L2", "y", "b", 1.03e-4),
            r("Rl", "b", "gnd", 193.0),
            opens("S", "b", "k", (2.0 + fraction) * h),
            r("Rk", "k", "gnd", 5.49),
            r("Rk2", "k", "gnd", 1e4),
        ]);
        for (method, solver) in METHODS {
            match try_run(&model(&c, &["x"], h, method, solver)) {
                Ok(run) => {
                    assert!(passes, "{method}, {solver} at {fraction}");
                    let merged = model(&without_rm(&c), &["x"], h, method, "dense");
                    for (a, b) in run.rows.iter().zip(&try_run(&merged).unwrap().rows) {
                        assert!((a[0] - b[0]).abs() < 0.1, "{method}: {a:?} {b:?}");
                    }
                }
                Err(e) => {
                    let e = e.to_diagnostic();
                    assert!(!passes && e.code == "E208", "{method}, {solver}: {e:?}");
                    assert!(e.message.contains("limit 1.0e12"), "{e:?}");
                }
            }
        }
    }
}

/// 100 V - 10 ohm - 1 mH - x - Rm - y - 2 mH - c - 3 kohm; `act` at c.
fn acted_on(act: &[Value]) -> Vec<Value> {
    let mut c = surge(1e-3, 1e-6, 2e-3, 3e3);
    c[1] = r("Rs", "s", "a", 10.0);
    c.extend_from_slice(act);
    c
}

/// Adds a line on its own, so that the circuit is solved part by part.
fn divide(m: &mut Value) {
    m["simulation"]["partitioning"] = json!("every_line");
    m["components"].as_array_mut().unwrap().extend([
        source("EX", "x1", 1.0),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        r("RX", "x2", "gnd", 300.0),
    ]);
}

/// A command 1.5e-6 of a step from a grid point leaves a part whose matrix is
/// refused, and the run would end there. That matrix is not asked for: the part
/// is solved with the one of a whole step, the command keeps its time, and W276
/// tells of it. The same for the trial that decides a diode at the command, and
/// for a circuit that is solved part by part.
#[test]
fn a_command_beside_a_grid_point_does_not_ask_for_the_matrix_of_the_rest() {
    let h = 1e-7;
    let rest = 1.5e-6;
    let load = |ohms: f64| [r("Rk", "k", "gnd", ohms), r("Rk2", "k", "gnd", 1e7)];
    let closes =
        |at: f64| json!({"type": "switch", "name": "S", "nodes": ["c", "k"], "close_time_s": at});
    let free = [
        json!({"type": "diode", "name": "D", "nodes": ["c", "f"]}),
        r("Rf", "f", "gnd", 300.0),
    ];
    let mut pulse = closes((6.0 + rest) * h);
    pulse["open_time_s"] = json!((9.0 - rest) * h);
    pulse["open_at_current_zero"] = json!(false);
    let cases = [
        ("before", closes((6.0 - rest) * h), &free[..0], 6),
        ("after", closes((6.0 + rest) * h), &free[..0], usize::MAX),
        ("pulse", pulse, &free[..0], 9),
        (
            "diode",
            opens("S", "c", "k", (6.0 - rest) * h),
            &free[..],
            6,
        ),
    ];
    for (name, switch, more, shown) in cases {
        for method in ["2s-dirk", "trapezoidal"] {
            for divided in [false, true] {
                let what = format!("{name}, {method}, divided {divided}");
                let mut c = acted_on(&load(1e3));
                c.push(switch.clone());
                c.extend_from_slice(more);
                let run = |c: &[Value]| {
                    let mut m = model(c, &["c"], h, method, "dense");
                    m["simulation"]["switching"] = json!("interpolated");
                    let outputs = m["outputs"].as_array_mut().unwrap();
                    outputs.push(json!({"type": "branch_current", "component": "L2"}));
                    if divided {
                        divide(&mut m);
                    }
                    let run =
                        try_run(&m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
                    assert_eq!(run.stats.switching_by_parts, divided, "{what}");
                    run
                };
                let (made, one) = (run(&c), run(&without_rm(&c)));
                assert!(warned(&made, "W276") && !warned(&one, "W276"), "{what}");
                let times = |r: &common::Run| -> Vec<(String, f64)> {
                    let of = r.stats.events.iter().filter(|e| e.component == "S");
                    of.map(|e| (e.action.to_string(), e.time_s)).collect()
                };
                assert_eq!(times(&made), times(&one), "{what}");
                // The row that ends such a part shows the solution that lies a whole
                // step after the command. No other row is off: the trapezoidal
                // rule takes the next step in half steps, whose error is of
                // first order (h over the 4 us of L / R, for one step).
                let allowed = if method == "2s-dirk" { 1e-4 } else { 0.1 };
                for (k, (a, b)) in made.rows.iter().zip(&one.rows).enumerate() {
                    let ends = k == shown;
                    let (b, allowed) = if ends {
                        (&one.rows[k + 1], 0.2)
                    } else {
                        (b, allowed)
                    };
                    assert!((a[0] - b[0]).abs() < allowed, "{what}, {k}: {a:?} {b:?}");
                    // The current of the coil is that of the grid point in every row.
                    let i = one.rows[k][1];
                    assert!(
                        (a[1] - i).abs() < 1e-3 * i.abs() + 1e-6,
                        "{what}, {k}: {a:?}, {i} A"
                    );
                }
            }
        }
    }
}

/// A coil in two pieces with 2 or 3 uohm between them, whose current a diode carries
/// until a switch 8e-6 or 1.5e-6 of a step before a grid point takes it over at
/// 1000 A/us. The trial solution at the command (0.05 of a step) opens the diode,
/// which conducts for 0.0094 of a step: in the rest of the step it cut the coil,
/// and the row at the grid point showed up to 3e5 V. With 2 uohm the matrix of the rest
/// of 1.5e-6 is refused, and one stage over ten times its length solves it (W276),
/// which does not tell when the diode should have closed. By hand x stays at 0 V, and the
/// switch has 1000 A/us times the rest.
#[test]
fn a_diode_goes_on_in_a_short_rest_beside_a_pair_that_inductances_hold() {
    let h = 1e-6;
    let coil = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    for method in ["2s-dirk", "trapezoidal"] {
        for divided in [false, true] {
            for (rm, rest) in [(3e-6, 1.5e-6), (3e-6, 8e-6), (2e-6, 1.5e-6)] {
                let what = format!("{method}, divided {divided}, {rm}, {rest}");
                let c = [
                    source("E", "s", 100.0),
                    coil("LS", "s", "p", 1e-7, 0.0),
                    json!({"type": "switch", "name": "S", "nodes": ["p", "d"],
                        "close_time_s": (6.0 - rest) * h, "on_resistance_ohm": 1e-6,
                        "off_resistance_ohm": 1e6}),
                    json!({"type": "diode", "name": "D", "nodes": ["gnd", "d"],
                        "on_resistance_ohm": 1e-6, "off_resistance_ohm": 1e6}),
                    coil("L1", "d", "x", 5e-4, 10.0),
                    r("Rm", "x", "y", rm),
                    coil("L2", "y", "o", 5e-4, 10.0),
                    r("R", "o", "gnd", 10.0),
                    r("RP", "p", "gnd", 1e5),
                ];
                let mut m = model(&c, &["d"], h, method, "dense");
                m["simulation"]["switching"] = json!("interpolated");
                let outputs = m["outputs"].as_array_mut().unwrap();
                outputs.push(json!({"type": "branch_current", "component": "LS"}));
                if divided {
                    divide(&mut m);
                }
                let run = try_run(&m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
                assert!(rm > 2e-6 || warned(&run, "W276"), "{what}");
                let (v, i) = (run.rows[6][0], run.rows[6][1]);
                assert!(v.abs() < 1e-3, "{what}: {v} V");
                // 1.1 mA through the blocking resistance and RP before it.
                let taken = 1.1e-3 + 100.0 * rest * h / 1e-7;
                assert!((i - taken).abs() < 2e-3 * taken, "{what}: {i} A");
            }
        }
    }
}

/// The row at the end of a part solved with the matrix of a whole step gives the
/// currents that are states as they are there, whatever the coil: also one with
/// saturation or a controlled value, and what a control measures of it.
#[test]
fn coils_of_every_kind_show_their_own_current_beside_a_command() {
    let h = 1e-7;
    let coils = [
        json!({"type": "nonlinear_inductor", "name": "L2", "nodes": ["y", "c"],
            "current_a": [1e-3, 1.0], "flux_linkage_wb": [2e-6, 1e-3]}),
        json!({"type": "controlled_inductor", "name": "L2", "nodes": ["y", "c"], "signal": "l",
            "minimum_inductance_h": 1e-3, "initial_inductance_h": 2e-3, "keep": "current"}),
        json!({"type": "controlled_inductor", "name": "L2", "nodes": ["y", "c"], "signal": "l",
            "minimum_inductance_h": 1e-3, "initial_inductance_h": 2e-3, "keep": "flux"}),
    ];
    for coil in &coils {
        for method in ["2s-dirk", "trapezoidal"] {
            for divided in [false, true] {
                let what = format!("{coil}, {method}, divided {divided}");
                let mut c = acted_on(&[
                    r("Rk", "k", "gnd", 100.0),
                    r("Rk2", "k", "gnd", 1e7),
                    json!({"type": "switch", "name": "S", "nodes": ["c", "k"],
                        "close_time_s": (6.0 - 1.5e-6) * h}),
                ]);
                let at = c.iter().position(|c| c["name"] == "L2").unwrap();
                c[at] = coil.clone();
                let saturable = coil["type"] == "nonlinear_inductor";
                let run = |c: &[Value]| {
                    let mut m = model(c, &["c"], h, method, "dense");
                    m["simulation"]["switching"] = json!("interpolated");
                    let quantity = json!({"type": "branch_current", "component": "L2"});
                    m["controls"] = json!([{"type": "constant", "name": "l", "value": 2e-3},
                        {"type": "measurement", "name": "i", "quantity": quantity}]);
                    m["outputs"] = json!([quantity, {"type": "signal", "signal": "i"}]);
                    if saturable {
                        m["controls"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"type": "measurement",
                            "name": "flux", "quantity": {"type": "component_signal",
                                "component": "L2", "signal": "flux_wb"}}));
                        let outputs = m["outputs"].as_array_mut().unwrap();
                        outputs.push(json!({"type": "signal", "signal": "flux"}));
                    }
                    if divided {
                        divide(&mut m);
                    }
                    try_run(&m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()))
                };
                let (made, one) = (run(&c), run(&without_rm(&c)));
                assert!(warned(&made, "W276") && !warned(&one, "W276"), "{what}");
                for (k, (a, b)) in made.rows.iter().zip(&one.rows).enumerate().skip(1) {
                    for (a, b) in a.iter().zip(b) {
                        let near = (a - b).abs() < 1e-3 * b.abs();
                        assert!(near, "{what}, {k}: {a} for {b}");
                    }
                }
            }
        }
    }
}

/// The gate of T2 falls just after a grid point, while its current swings through
/// LC and C to turn T1 off. No state changes there, so the rest of the step goes on
/// with the derivatives of the short part before it, which is solved with the
/// matrix of a whole step. The trapezoidal rule must not take them over as they are:
/// T1 stayed on, and the current of L rose to 215 A where 21 A are right.
#[test]
fn the_derivatives_of_a_part_solved_with_a_longer_one_do_not_go_on() {
    let h = 1e-6;
    let valve = |name: &str, a: &str, b: &str, gate: &str| {
        json!({"type": "thyristor", "name": name, "nodes": [a, b], "gate": gate,
            "on_resistance_ohm": 1e-5, "off_resistance_ohm": 3e4})
    };
    let gate = |name: &str, on: f64, off: f64| {
        json!({"type": "time_series", "name": name, "times_s": [0.0, on * h, off * h],
            "values": [0.0, 1.0, 0.0], "interpolation": "step"})
    };
    let c = [
        source("E", "p", 72.0),
        valve("T1", "p", "s", "g1"),
        valve("T2", "p", "c", "g2"),
        l("LC", "c", "x", 1.6e-7),
        r("Rm", "x", "y", 1.3e-10),
        l("LC2", "y", "d", 1.6e-7),
        json!({"type": "capacitor", "name": "C", "nodes": ["d", "s"], "capacitance_f": 1.36e-6,
            "initial_voltage_v": -54.0}),
        l("L", "s", "o", 6.5e-6),
        r("R", "o", "gnd", 0.26),
        json!({"type": "diode", "name": "D", "nodes": ["gnd", "s"], "on_resistance_ohm": 1e-5,
            "off_resistance_ohm": 3e4}),
        r("RS2", "s", "e", 0.02),
        json!({"type": "capacitor", "name": "CX", "nodes": ["e", "gnd"],
            "capacitance_f": 2.25e-9}),
        r("RP", "p", "gnd", 27.0),
        r("RC", "c", "gnd", 2.7e3),
    ];
    for (method, divided) in [
        ("2s-dirk", false),
        ("2s-dirk", true),
        ("trapezoidal", false),
        ("trapezoidal", true),
    ] {
        for (before, rest) in [(0.31, 6.5e-4), (0.31, 2e-5), (0.1, 6.5e-4)] {
            let what = format!("{method}, divided {divided}, {before}, {rest}");
            let run = |c: &[Value]| {
                let mut m = model(c, &["s"], h, method, "dense");
                m["simulation"]["switching"] = json!("interpolated");
                m["simulation"]["end_time_s"] = json!(40.0 * h);
                m["controls"] =
                    json!([gate("g1", 2.58, 5.15), gate("g2", 8.0 - before, 8.0 + rest)]);
                m["outputs"][0] = json!({"type": "branch_current", "component": "L"});
                if divided {
                    divide(&mut m);
                }
                try_run(&m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()))
            };
            let (made, one) = (run(&c), run(&without_rm(&c)));
            assert_eq!(made.stats.switching_by_parts, divided, "{what}");
            assert!(warned(&made, "W276") && !warned(&one, "W276"), "{what}");
            for r in [&made, &one] {
                let mut of = r.stats.events.iter().filter(|e| e.component == "T1");
                assert!(of.any(|e| e.action == "open"), "{what}");
            }
            let last = |r: &common::Run| r.rows.last().unwrap()[0];
            // Within 3 %: the instants of the commutation differ a little.
            let (a, b) = (last(&made), last(&one));
            assert!((a - b).abs() < 0.03 * b, "{what}: {a} A for {b} A");
        }
    }
}

/// The gate of T falls 1e-5 of a step before a grid point and changes nothing. The
/// trapezoidal rule takes the whole step after it in two half steps of backward
/// Euler, which do not ask for the derivatives of the part before: those are of a
/// solution a step ahead. The steps after that are its own again.
#[test]
fn a_command_that_changes_nothing_before_a_grid_point_damps_the_next_step() {
    let h = 1e-7;
    let c = acted_on(&[
        json!({"type": "thyristor", "name": "T", "nodes": ["c", "k"], "gate": "g",
            "off_resistance_ohm": 1e10}),
        r("Rk", "k", "b", 100.0),
        source("EB", "b", 200.0),
        // A contact that widens the shortest part to 5 % of a step.
        r("Rc", "s", "w", 1e-10),
        r("Rw", "w", "gnd", 1.0),
    ]);
    // The current of the coils goes to 100 V / 3010 ohm with 3 mH / 3010 ohm.
    let (end, z) = (100.0 / 3010.0, h * 3010.0 / 3e-3);
    for divided in [false, true] {
        let mut m = model(&c, &["c"], h, "trapezoidal", "dense");
        m["simulation"]["switching"] = json!("interpolated");
        m["controls"] = json!([{"type": "time_series", "name": "g",
            "times_s": [0.0, 2.5 * h, (6.0 - 1e-5) * h], "values": [0.0, 1.0, 0.0],
            "interpolation": "step"}]);
        m["outputs"] = json!([{"type": "branch_current", "component": "L2"}]);
        if divided {
            divide(&mut m);
        }
        let run = try_run(&m).unwrap_or_else(|e| panic!("{:?}", e.to_diagnostic()));
        assert!(warned(&run, "W276"), "divided {divided}");
        assert!(run.stats.events.is_empty(), "{:?}", run.stats.events);
        let left = |k: usize| end - run.rows[k][0];
        for (k, factor) in [
            (6, (1.0 + z / 2.0).powi(-2)),
            (7, (1.0 - z / 2.0) / (1.0 + z / 2.0)),
        ] {
            let now = left(k + 1) / left(k);
            assert!(
                (now - factor).abs() < 5e-5,
                "divided {divided}, {k}: {now} for {factor}"
            );
        }
    }
}

/// The gate of T falls 0.02 of a step after a grid point, and the voltage of T turns
/// forward 0.3 of a step after it. The part up to the gate is solved with the matrix
/// of a whole step, so its solution already shows the forward voltage, with the gate
/// still on: T must not fire on it, as it would conduct from there to its next zero.
#[test]
fn a_thyristor_does_not_fire_on_a_voltage_that_turns_after_its_gate() {
    let h = 1e-7;
    // v(c) = 100 V 3000 / 3010 (1 - exp(-3010 ohm / 3 mH t)).
    let v = |t: f64| 100.0 * 3000.0 / 3010.0 * (1.0 - (-3010.0 / 3e-3 * t).exp());
    let c = acted_on(&[
        json!({"type": "thyristor", "name": "T", "nodes": ["c", "k"], "gate": "g",
            "off_resistance_ohm": 1e9}),
        r("Rk", "k", "b", 100.0),
        source("EB", "b", v(6.3 * h)),
        // A contact that widens the shortest part to 5 % of a step.
        r("Rc", "s", "w", 1e-10),
        r("Rw", "w", "gnd", 1.0),
    ]);
    for method in ["2s-dirk", "trapezoidal"] {
        for divided in [false, true] {
            for (gate, fires) in [(6.02, false), (6.6, true)] {
                let what = format!("{method}, divided {divided}, gate to {gate}");
                let run = |c: &[Value]| {
                    let mut m = model(c, &["c"], h, method, "dense");
                    m["simulation"]["switching"] = json!("interpolated");
                    m["controls"] = json!([{"type": "time_series", "name": "g",
                        "times_s": [0.0, 2.5 * h, gate * h], "values": [0.0, 1.0, 0.0],
                        "interpolation": "step"}]);
                    if divided {
                        divide(&mut m);
                    }
                    try_run(&m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()))
                };
                for run in [run(&c), run(&without_rm(&c))] {
                    let fired = run.stats.events.iter().any(|e| e.component == "T");
                    assert_eq!(fired, fires, "{what}: {:?}", run.stats.events);
                }
            }
        }
    }
}

/// A rest just longer than the shortest part keeps its own matrices, and their
/// refusal ends the run: here that of the trial over 5 % of a step which
/// decides the diode.
#[test]
fn a_rest_above_the_shortest_part_still_meets_the_limit() {
    let h = 1e-7;
    let c = acted_on(&[
        r("Rk", "k", "gnd", 1e3),
        r("Rk2", "k", "gnd", 1e7),
        opens("S", "c", "k", (6.0 - 1e-5) * h),
        json!({"type": "diode", "name": "D", "nodes": ["c", "f"]}),
        r("Rf", "f", "gnd", 300.0),
    ]);
    for method in ["2s-dirk", "trapezoidal"] {
        for divided in [false, true] {
            let what = format!("{method}, divided {divided}");
            let run = |c: &[Value]| {
                let mut m = model(c, &["c"], h, method, "dense");
                m["simulation"]["switching"] = json!("interpolated");
                if divided {
                    divide(&mut m);
                }
                try_run(&m)
            };
            let e = run(&c).map(|_| ()).expect_err(&what).to_diagnostic();
            assert_eq!(e.code, "E208", "{what}: {e:?}");
            assert!(e.message.contains("limit 1.0e12"), "{what}: {e:?}");
            assert!(e.message.contains("t = 5.9999"), "{what}: {e:?}");
            // Without the small resistance nothing is refused.
            let one =
                run(&without_rm(&c)).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
            assert_eq!(one.stats.switching_by_parts, divided, "{what}");
        }
    }
}

#[test]
fn currents_that_contradict_each_other_share_their_flux() {
    // The current i comes in through L1 and nothing leaves through L2: an
    // impulse of i L1 L2 / (L1 + L2) / eps at t = 0+ (eps = 1e-15 s), after
    // which both carry L1 / (L1 + L2) i. With 0.1 A it is 1.2e11 V, 2.9e9
    // times the 41.776 V of a step: below 1e10, and the rounding is refined
    // away. With 1 A it is 1.2e12 V, 2.1e10 times 57.76 V: the trapezoidal
    // rule, whose first stage takes up all of it, stops. 2S-DIRK sees 1e-6
    // of it at t = 0+ and goes on.
    for (amperes, volts) in [(0.1, 41.776), (1.0, 57.76)] {
        let mut c = surge(3e-3, 1e-3, 2e-3, 50.0);
        c[2]["initial_current_a"] = json!(amperes);
        for (method, solver) in METHODS {
            let what = format!("{amperes} A, {method}, {solver}");
            let made = try_run(&model(&c, &["x"], 1e-9, method, solver));
            if amperes == 1.0 && method == "trapezoidal" {
                let e = made.map(|r| r.rows).expect_err(&what).to_diagnostic();
                assert_eq!(e.code, "E208", "{what}: {e:?}");
                assert!(e.message.contains("more than 1e10 times"), "{e:?}");
                assert!(e.hint.contains("initial current"), "{e:?}");
                assert!(e.hint.contains("contradicts the circuit"), "{e:?}");
                assert!(e.hint.contains("Make initial_current_a and"), "{e:?}");
                continue;
            }
            let made = made.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
            let merged = model(&without_rm(&c), &["x"], 1e-9, method, "dense");
            let merged = try_run(&merged).unwrap().rows;
            assert_eq!(made.rows.len(), merged.len());
            for (k, (row, one)) in made.rows.iter().zip(&merged).enumerate() {
                let off = (row[0] - one[0]).abs();
                assert!(off < 1e-3 + 1e-9 * one[0].abs(), "{what}, {k}: {off:e}");
                // V(x) of the circuit with x and y as one node, (L2 (100 V -
                // i' 1 ohm) + L1 i' 50 ohm) / (L1 + L2) with i' = 0.6 i, once
                // the impulse is over (2S-DIRK shows it at 0 and 1 ns).
                // i' grows by less than 100 V x 20 ns / 5 mH = 0.4 mA, which
                // moves V(x) by 29.6 ohm times that.
                assert!(
                    k < 2 || (row[0] - volts).abs() < 0.012,
                    "{what}, {k}: {row:?}"
                );
            }
        }
    }
}

/// 100 V - 1 ohm - 1 mH - x - 1 uohm - y - 2 mH - 50 ohm, and an inductance
/// `lo` at x whose initial current `amperes` has no way on at its other end o.
/// A controlled source takes `gm` times V(o) - V(x) out of y.
fn impulse_of_an_impulse(amperes: f64, gm: f64, lo: f64) -> Vec<Value> {
    let mut c = surge(1e-3, 1e-6, 2e-3, 50.0);
    c.push(l("Lo", "o", "x", lo));
    c[6]["initial_current_a"] = json!(amperes);
    c.push(json!({"type": "vccs", "name": "G", "control": ["o", "x"],
        "output": ["y", "gnd"], "transconductance_s": gm}));
    c
}

fn with_trial(model: &Value, trial: bool) -> Result<common::Run, openkeito_core::SimError> {
    let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
    let sim = openkeito_core::Simulator::from_model(&loaded.model).unwrap();
    common::try_run_sim(
        sim.with_start_trial(trial),
        loaded.model.simulation.time_step_s,
    )
}

#[test]
fn an_impulse_that_makes_another_stops_the_trapezoidal_rule() {
    // V(o) - V(x) is Lo i / eps = 5e15 V at t = 0+, the source makes 5e13 A
    // of it, and the inductances 5e13 A L1 L2 / (L1 + L2) / eps = 3.3e24 V.
    // One stage of backward Euler has 1 / 5e5 of that, below the limit of the
    // ratio, and the second half step 1.3e5 V. The first half step knows V(o)
    // - V(x) to 1e-16 of 6.7e18 V: without the check the later rows were off
    // by 8.0e6 V, 60 times what is there, without a warning. Where nothing
    // halves the first step (`with_start_trial(false)`) the impulse stays with
    // a change of sign, and its rounding as well.
    let c = impulse_of_an_impulse(100.0, 0.01, 0.5);
    for trial in [true, false] {
        for solver in ["dense", "sparse"] {
            let what = format!("{solver}, trial {trial}");
            let m = model(&c, &["x"], 1e-8, "trapezoidal", solver);
            let e = with_trial(&m, trial).map(|r| r.rows).expect_err(&what);
            let e = e.to_diagnostic();
            assert_eq!(e.code, "E208", "{what}: {e:?}");
            let text = "the rounding of the first step after it moves";
            assert!(e.message.contains(text), "{what}: {e:?}");
            assert!(e.message.contains("more than 1e-6 of"), "{what}: {e:?}");
            assert!(e.hint.contains("initial_current_a"), "{what}: {e:?}");
            let up_to = if trial {
                "up to 2.0e6 V"
            } else {
                "up to 2.0e12 V"
            };
            assert!(e.message.contains(up_to), "{what}: {e:?}");
            // The voltage of the second of the two halves, also where they are not
            // taken: less than the rounding of the damped start. How much is there
            // depends on how the matrix rounds what is left of the impulse.
            let after = e.message.split("impulse is over (").nth(1);
            let after = after.and_then(|m| m.split(" V)").next()?.parse().ok());
            let after: f64 = after.unwrap_or_else(|| panic!("{what}: {e:?}"));
            assert!(after > 0.0 && after <= 2.0e6, "{what}: {e:?}");
        }
    }
}

#[test]
fn a_high_voltage_elsewhere_does_not_hide_an_impulse() {
    // 10 mA make 200 V of rounding beside 62 V. A source of 1e9 V at the other
    // end of 1 km of line, 330 steps away, is no measure of them: whether the
    // line divides the circuit ("every_line") or not ("off", one part).
    let mut c = impulse_of_an_impulse(0.01, 0.01, 0.5);
    c.extend([
        source("Eh", "h", 1e9),
        r("Rh", "h", "t.a", 100.0),
        json!({"type": "bergeron_line", "name": "LN", "buses": ["t", "u"], "length_km": 1.0,
            "per_km": {"type": "sequence",
                "r1_ohm_per_km": 0.03, "l1_h_per_km": 9e-4, "c1_f_per_km": 1.27e-8,
                "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}),
        r("Ru", "u.a", "c", 1e3),
    ]);
    for node in ["t.b", "t.c", "u.a", "u.b", "u.c"] {
        c.push(r(&format!("Rg_{node}"), node, "gnd", 100.0));
    }
    for solver in ["dense", "sparse"] {
        for partitioning in ["off", "every_line"] {
            let what = format!("{solver}, {partitioning}");
            let mut m = model(&c, &["x"], 1e-8, "trapezoidal", solver);
            m["simulation"]["partitioning"] = json!(partitioning);
            let e = try_run(&m).map(|r| r.rows).expect_err(&what);
            let e = e.to_diagnostic();
            assert_eq!(e.code, "E208", "{what}: {e:?}");
            assert!(e.message.contains("up to 2.0e2 V"), "{what}: {e:?}");
        }
    }
}

#[test]
fn an_impulse_that_the_first_step_ends_goes_on() {
    // The same with 1 A in 1 mH and 0.1 mS at 1 us: 6.7e13 V at t = 0+, 6.7e11
    // times the 100 V of the second half step, but the first has 1.3e8 V
    // and leaves 1.1e-16 of that times 1.5: no more than 2e-8 V.
    let c = impulse_of_an_impulse(1.0, 1e-4, 1e-3);
    for solver in ["dense", "sparse"] {
        let made = try_run(&model(&c, &["x", "o"], 1e-6, "trapezoidal", solver));
        let made = made.unwrap_or_else(|e| panic!("{solver}: {:?}", e.to_diagnostic()));
        assert!(made.rows[0][0].abs() > 6e13, "{solver}: {:?}", made.rows[0]);
        let mut one = without_rm(&c);
        one[6]["output"] = json!(["x", "gnd"]);
        let merged = model(&one, &["x"], 1e-6, "trapezoidal", "dense");
        let merged = try_run(&merged).unwrap().rows;
        for (k, (row, one)) in made.rows.iter().zip(&merged).enumerate().skip(1) {
            // 1 uohm times the current of the pair, below 1 A, is left out of the merged one.
            assert!(
                (row[0] - one[0]).abs() < 2e-6,
                "{solver}, {k}: {row:?} {one:?}"
            );
            // V(x) = (L2 (100 V - i 1 ohm) + L1 i 50 ohm) / (L1 + L2) with i =
            // 100 V / 51 ohm (1 - exp(-t 51 ohm / 3 mH)); the charge that the
            // source moved in the impulse is some 0.01 V of it.
            let i = 100.0 / 51.0 * (1.0 - (-made.t[k] * 51.0 / 3e-3).exp());
            let v = (2e-3 * (100.0 - i) + 1e-3 * 50.0 * i) / 3e-3;
            assert!((row[0] - v).abs() < 0.02, "{solver}, {k}: {row:?} {v}");
            // No current is left in Lo.
            assert!((row[1] - row[0]).abs() < 1e-6, "{solver}, {k}: {row:?}");
        }
    }
}

#[test]
fn another_part_keeps_the_limit_of_its_own() {
    // Beside the pair, in a circuit that shares only gnd, 1 mohm joins two
    // nodes that 10 Gohm holds: a condition of 4e13, above 1e12 and below
    // 5.6e14, that the run takes with or without the pair.
    let mut c = surge(3e-3, 1e-3, 2e-3, 50.0);
    c.extend([
        source("E2", "p", 1.0),
        r("R1", "p", "q", 1e10),
        r("R2", "q", "z", 1e-3),
        r("R3", "z", "gnd", 1e10),
    ]);
    every_way(&c, &["x", "q"], 1e-9, |what, run| {
        let run = run.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
        for row in &run.rows {
            assert!((row[0] - 40.0).abs() < 0.03, "{what}: {row:?}");
            assert!((row[1] - 0.5).abs() < 0.01, "{what}: {row:?}");
        }
    });
}

#[test]
fn a_mark_of_the_first_trial_at_the_start_stays() {
    // The control closes S at t = 0, so t = 0+ is solved twice: with S open
    // the sums are needed, with S closed Rk holds the pair. When S opens at
    // 3 h, the condition of a step is 3.7e14 and V(y) was 25.8 V where
    // E L2 / (L1 + L2) is 42.1 V.
    let h = 2.22e-7;
    let mut c = vec![
        source("E", "s", 100.0),
        r("Rs", "s", "a", 1.0),
        l("L1", "a", "x", 6.52),
        r("Rm", "x", "y", 4.66e-7),
        l("L2", "y", "gnd", 4.74),
        r("Rk", "k", "gnd", 50.0),
        json!({"type": "switch", "name": "S", "nodes": ["x", "k"], "initially_closed": false,
            "open_at_current_zero": false, "command": "cmd"}),
    ];
    c.extend(taken_back("y", 2e4));
    let mut m = model(&c, &["y"], h, "2s-dirk", "dense");
    m["controls"] =
        json!([{"type": "step", "name": "cmd", "before": 1.0, "after": 0.0, "time_s": 3.0 * h}]);
    let e = try_run(&m)
        .map(|r| r.rows)
        .expect_err("a condition above 1e12")
        .to_diagnostic();
    assert_eq!(e.code, "E208", "{e:?}");
    assert!(e.message.contains("limit 1.0e12"), "{e:?}");
}

#[test]
fn a_switch_that_cuts_a_current_leaves_no_rounding() {
    // S joins y to gnd through 20 ohm at 1.5 h and opens at 12.9978 h: the
    // current that it cuts gives 9.4e6 V over the last 0.0022 h, whose
    // condition is 8e11 under the trapezoidal rule. Unrefined, V(y) then went
    // between 660 V and 1152 V, where E Lb / (La + Lb) is 906.15 V.
    let h = 2.06e-8;
    let mut c = vec![source("E", "s", 1000.0), r("Rs", "s", "a", 1.0)];
    c.extend([
        l("La", "a", "x", 1.74e-3),
        r("Rm", "x", "y", 3.47e-4),
        l("Lb", "y", "b", 1.68e-2),
        r("Rl", "b", "gnd", 1.0),
        json!({"type": "switch", "name": "S", "nodes": ["y", "k"], "initially_closed": false,
            "open_at_current_zero": false, "close_time_s": 1.5 * h,
            "open_time_s": 2.6775461273762917e-7}),
        r("Rk", "k", "gnd", 20.0),
    ]);
    every_way(&c, &["y"], h, |what, run| {
        // The shorter stages of 2S-DIRK take the condition to 1.4e12: E208
        // where t = 0+ needed the sums (the dense solver).
        if what.starts_with("2s-dirk") {
            return;
        }
        let run = run.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
        for row in &run.rows[14..] {
            assert!((row[0] - 906.15).abs() < 0.1, "{what}: {row:?}");
        }
    });
}

#[test]
fn rounding_does_not_add_up_over_a_long_run() {
    // A condition of 4.7e11 without any switch: the trapezoidal rule keeps
    // the rounding of every step, 3 V after 1000 steps unrefined.
    let mut c = surge(1.86e-2, 2.96e-6, 5.96e-4, 7.56);
    c[0]["waveform"] =
        json!({"type": "sine", "amplitude": 13300.0, "frequency_hz": 2.473e6, "phase_deg": 50.0});
    for (method, solver) in METHODS {
        let run = |c: &[Value]| {
            let mut m = model(c, &["x"], 3.33e-9, method, solver);
            m["simulation"]["end_time_s"] = json!(3000.0 * 3.33e-9);
            try_run(&m).unwrap().rows
        };
        for (k, (a, b)) in run(&c).iter().zip(&run(&without_rm(&c))).enumerate() {
            assert!(
                (a[0] - b[0]).abs() < 1e-3,
                "{method}, {solver}, {k}: {a:?} {b:?}"
            );
        }
    }
}

#[test]
fn a_capacitor_inside_the_set_leaves_no_rounding() {
    // E - Rs - a - La - x - Rm - p, C and Rd from p to n, n - Lb - gnd: the
    // two inductances carry one current from 0 A on, so that
    // Lb (V(a) - V(x)) = La V(n) in every step of either method. C writes
    // +a C v and -a C v into the right-hand sides of p and n. With each sum
    // rounded on its own, what was left over moved V(x) and V(n) together by
    // u (a C) (a L) v in every step, however often the solution was refined:
    // 0.02 V (2S-DIRK) and 0.06 V (trapezoidal) after 1000 steps. (The dense
    // solver: with the sparse one the first matrix at t = 0+ is singular
    // (W222), and the sums are not reached.)
    let (h, la, lb) = (1.25e-8, 0.0364, 0.0234);
    let mut c = vec![
        r("Rm", "x", "p", 2.46e-3),
        l("La", "a", "x", la),
        r("Rd", "p", "n", 677.0),
        r("Rs", "s", "a", 61.9),
        source("E", "s", 1000.0),
        l("Lb", "n", "gnd", lb),
        part("capacitor", "C", ["p", "n"], "capacitance_f", 1.62e-4),
    ];
    c[6]["initial_voltage_v"] = json!(500.0);
    for method in ["2s-dirk", "trapezoidal"] {
        let mut m = model(&c, &["a", "x", "n"], h, method, "dense");
        m["simulation"]["end_time_s"] = json!(1000.0 * h);
        let run = try_run(&m).unwrap_or_else(|e| panic!("{method}: {:?}", e.to_diagnostic()));
        for (k, row) in run.rows.iter().enumerate() {
            let off = (lb * (row[0] - row[1]) - la * row[2]) / (la + lb);
            assert!(off.abs() < 1e-6, "{method}, {k}: {off:e} V, {row:?}");
        }
    }
}

/// The largest difference of a voltage between `m` and the same model without
/// Rm, over all rows and `nodes` (without y), and the row.
fn differs_from_one_node(m: &Value, nodes: &[&str]) -> (f64, usize) {
    let mut m = m.clone();
    m["outputs"] = (nodes.iter())
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    let mut one = m.clone();
    one["components"] = json!(without_rm(m["components"].as_array().unwrap()));
    let (run, one) = (try_run(&m).unwrap().rows, try_run(&one).unwrap().rows);
    assert_eq!(run.len(), one.len());
    let mut largest = (0.0, 0);
    for (k, (a, b)) in run.iter().zip(&one).enumerate() {
        for (p, q) in a.iter().zip(b) {
            assert!((p - q).is_finite(), "{k}: {a:?} {b:?}");
            if (p - q).abs() > largest.0 {
                largest = ((p - q).abs(), k);
            }
        }
    }
    largest
}

#[test]
fn a_steady_state_start_gives_currents_that_agree() {
    // The phasors solve the same equations with 1 / Rm in them: their
    // rounding leaves a difference between the two currents, and eps makes a
    // voltage of L di / eps of it.
    let mut c = surge(36.4e-3, 3e-7, 23.4e-3, 50.0);
    c[0]["waveform"] = json!({"type": "sine", "amplitude": 1000.0, "frequency_hz": 50.0,
        "phase_deg": 30.0});
    for (method, solver) in METHODS {
        // With the sparse solver and the load first the first matrix at
        // t = 0+ is singular (W222), and the sums are not reached.
        for k in 0..c.len() - 1 {
            let mut c = c.clone();
            c.rotate_left(k);
            let mut m = model(&c, &["x"], 5e-5, method, solver);
            m["simulation"]["initialization"] = json!("steady_state");
            let (volts, row) = differs_from_one_node(&m, &["a", "x", "c"]);
            assert!(volts < 1e-3, "{method}, {solver}, {k}: {volts} V at {row}");
        }
    }
}

/// An example with a branch La - x - Rm - y - Lb - z - Rl to gnd on the node
/// `at`, over 20 steps of its own.
fn beside(example: &str, at: &str, [la, rm, lb, rl]: [f64; 4]) -> Value {
    let path = format!(
        "{}/../../examples/{example}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let h = m["simulation"]["time_step_s"].as_f64().unwrap();
    m["simulation"]["end_time_s"] = json!(20.0 * h);
    m["simulation"]["output_interval_steps"] = json!(1);
    m["components"].as_array_mut().unwrap().extend([
        l("La", at, "x", la),
        r("Rm", "x", "y", rm),
        l("Lb", "y", "z", lb),
        r("Rl", "z", "gnd", rl),
    ]);
    m
}

#[test]
fn a_machine_beside_the_set_starts_from_its_states() {
    // The machine iterates on the voltages of its bus: rounding alone fixes
    // those of the first solution at t = 0+.
    let mut m = beside(
        "machine_avr_governor",
        "b1.a",
        [0.0117, 1e-7, 0.0304, 200.0],
    );
    for method in ["2s-dirk", "trapezoidal"] {
        m["simulation"]["method"] = json!(method);
        let (volts, row) = differs_from_one_node(&m, &["b1.a", "b1.b", "b1.c", "x", "z"]);
        assert!(volts < 1e-3, "{method}: {volts} V at {row}");
    }
}

#[test]
fn a_machine_forgets_what_rounding_told_it() {
    // A generator of 24 kV. With the guess that the machine took from the
    // first solution at t = 0+ the voltages went off by 356 V.
    let mut m = beside("load_step", "g1.c", [0.0811, 2.89e-9, 0.0337, 325.0]);
    m["simulation"]["method"] = json!("trapezoidal");
    m["simulation"]["linear_solver"] = json!("sparse");
    let (volts, row) = differs_from_one_node(&m, &["g1.a", "g1.b", "g1.c", "x", "z"]);
    assert!(volts < 1e-3, "{volts} V at {row}");
}

#[test]
fn a_machine_that_forgot_does_not_go_back_to_the_first_solution() {
    // The branch hangs on a node behind an open switch, away from the
    // machine: the two solutions at t = 0+ agree, but the machine has
    // forgotten its operating point (E201 with the first one).
    let mut m = beside(
        "machine_avr_governor",
        "step.b",
        [0.00465, 1.95e-8, 0.00114, 65.3],
    );
    for (method, solver) in METHODS {
        m["simulation"]["method"] = json!(method);
        m["simulation"]["linear_solver"] = json!(solver);
        let (volts, row) = differs_from_one_node(&m, &["b1.a", "b1.b", "b1.c", "step.b", "x"]);
        assert!(volts < 1e-3, "{method}, {solver}: {volts} V at {row}");
    }
}

fn vccs(name: &str, control: [&str; 2], output: [&str; 2], siemens: f64) -> Value {
    json!({"type": "vccs", "name": name, "control": control, "output": output,
        "transconductance_s": siemens})
}

/// The pair and, in the same part, a node z: 1e-12 S of the 100 V flow into
/// 0.1 S + 0.2 S, of which a vccs takes back all but `rest`.
fn beside_a_cancelled_node(rest: f64) -> Vec<Value> {
    let mut c = surge(3e-3, 1e-3, 2e-3, 50.0);
    c.extend([
        r("R1", "z", "gnd", 10.0),
        r("R2", "z", "gnd", 5.0),
        vccs("G", ["z", "gnd"], ["z", "gnd"], -(0.3 - rest)),
        vccs("Gs", ["s", "gnd"], ["gnd", "z"], 1e-12),
    ]);
    c
}

#[test]
fn the_solution_of_the_sums_is_refined() {
    // V(z) = 1e-12 x 100 / (1/10 + 1/5 - (0.3 - 1e-12)) with each value as
    // its double, in rational numbers. The condition is 6e11: the sum of
    // three rounded numbers was 2.8 mV off.
    let c = beside_a_cancelled_node(1e-12);
    for (method, solver) in METHODS {
        let run = try_run(&model(&c, &["z"], 1e-9, method, solver))
            .unwrap_or_else(|e| panic!("{method}, {solver}: {:?}", e.to_diagnostic()));
        for (k, row) in run.rows.iter().enumerate() {
            let off = (row[0] - 99.9994366176246).abs();
            assert!(off < 1e-9, "{method}, {solver}, {k}: {row:?}");
        }
    }
}

#[test]
fn sums_that_do_not_resolve_the_solution_stop_the_run() {
    // (0.1 + 0.2 + 0.3) / 1e-13 = 6e12, above 1e12 and below 5.6e14: the sums
    // do not take the place of the matrix that t = 0+ refused.
    let c = beside_a_cancelled_node(1e-13);
    for (method, solver) in METHODS {
        let e = try_run(&model(&c, &["z"], 1e-9, method, solver))
            .map(|r| r.rows)
            .expect_err(method)
            .to_diagnostic();
        assert_eq!(e.code, "E208", "{method}, {solver}: {e:?}");
        assert!(e.message.contains("is not unique"), "{e:?}");
    }
}

#[test]
fn values_of_different_components_do_not_cancel() {
    // Two resistors to gnd and two vccs write together what a resistor of
    // 1 mohm from x to y writes: a loop gain of 1 up to the last digit of
    // four values that have nothing to do with each other.
    let mut c = without_rm(&surge(3e-3, 1e-3, 2e-3, 50.0));
    let l2 = c.iter_mut().find(|c| c["name"] == "L2").unwrap();
    l2["nodes"] = json!(["y", "c"]);
    c.extend([
        r("R1", "x", "gnd", 1e-3),
        r("R2", "y", "gnd", 1e-3),
        vccs("G1", ["y", "gnd"], ["x", "gnd"], -1.0 / 1e-3),
        vccs("G2", ["x", "gnd"], ["y", "gnd"], -1.0 / 1e-3),
    ]);
    for (method, solver) in METHODS {
        let e = try_run(&model(&c, &["x", "y"], 1e-9, method, solver))
            .map(|r| r.rows)
            .expect_err(method)
            .to_diagnostic();
        assert_eq!(e.code, "E208", "{method}, {solver}: {e:?}");
        assert!(e.message.contains("is not unique"), "{e:?}");
    }
}

fn warned(run: &common::Run, code: &str) -> bool {
    run.stats.warnings.iter().any(|w| w.code == code)
}

#[test]
fn a_singular_matrix_of_a_summed_part_goes_to_the_sums() {
    // The control closes S0 at t = 0 beside a capacitor that a resistance of
    // 812 Gohm alone held. t = 0+ is solved twice; the second solution of the
    // second time is singular to the last bit where the first time the
    // examination refused it, and the same sums solve it: no wider interval.
    let switch = |name: &str, to: &str, closed: bool| {
        json!({"type": "switch", "name": name, "nodes": ["f", to], "initially_closed": closed,
            "open_at_current_zero": false, "command": name.replace('S', "g")})
    };
    let capacitor = |farads: f64| part("capacitor", "Cb", ["s", "f"], "capacitance_f", farads);
    let constant = |name: &str, v: f64| json!({"type": "constant", "name": name, "value": v});
    let cases = [
        (
            "sparse",
            5.74e-5,
            vec![
                l("Lb", "y", "b", 0.0539),
                capacitor(1.22e-4),
                r("Rl", "b", "gnd", 3.06),
                switch("S0", "k0", false),
                r("Rk0", "k0", "gnd", 85.2),
                source("E", "s", 100.0),
                l("La", "a", "x", 3.03e-3),
                r("Rf", "f", "gnd", 8.12e11),
                r("Rs", "s", "a", 1.0),
                r("Rm", "x", "y", 2.36e-9),
            ],
            json!([constant("g0", 1.0)]),
        ),
        (
            "dense",
            9.84e-5,
            vec![
                switch("S1", "k1", false),
                r("Rk1", "k1", "gnd", 0.641),
                switch("S0", "k0", true),
                r("Rm", "x", "y", 1.3e-8),
                r("Rs", "s", "a", 1.0),
                r("Rk0", "k0", "gnd", 0.111),
                l("La", "a", "x", 0.0533),
                capacitor(0.0138),
                l("Lb", "y", "b", 0.022),
                r("Rl", "b", "gnd", 222.0),
                r("Rf", "f", "gnd", 6.88e8),
                source("E", "s", 100.0),
            ],
            json!([constant("g0", 0.0), constant("g1", 1.0)]),
        ),
    ];
    for (solver, h, c, controls) in cases {
        for method in ["2s-dirk", "trapezoidal"] {
            let mut m = model(&c, &["x"], h, method, solver);
            m["controls"] = controls.clone();
            let run = try_run(&m).unwrap_or_else(|e| panic!("{method}: {:?}", e.to_diagnostic()));
            assert!(!warned(&run, "W222"), "{method}, {solver}");
            let (volts, row) = differs_from_one_node(&m, &["a", "b", "f", "x"]);
            assert!(volts < 1e-6, "{method}, {solver}: {volts} V at {row}");
        }
    }
}

#[test]
fn a_singular_matrix_of_another_part_widens_the_interval_as_before() {
    // No matrix of this part was refused: the second solution at t = 0+ is
    // singular at once, and the run takes the wider interval that it took
    // before there were sums.
    let c = [
        l("La", "a", "x", 5.54e-3),
        r("Rs", "s", "a", 1.0),
        part("capacitor", "Cb", ["s", "f"], "capacitance_f", 1.03e-3),
        source("E", "s", 100.0),
        r("Rl", "b", "gnd", 632.0),
        r("Rf", "f", "gnd", 6.81e9),
        r("Rm", "x", "y", 6.92e-7),
        l("Lb", "y", "b", 0.349),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        let run = try_run(&model(&c, &["x"], 1.21e-7, method, "sparse")).unwrap();
        assert!(warned(&run, "W222"), "{method}");
    }
}

#[test]
fn an_impulse_of_the_first_trial_at_the_start_does_not_count() {
    // 1 A in L1. With S open it has no way on: 1.2e12 V at t = 0+, 2.1e10
    // times a step (`currents_that_contradict_each_other_share_their_flux`).
    // The control closes S at t = 0 and it goes through Rk: V(x) = 50 ohm (i1 -
    // i2) starts from 50 V, i1 grows by less than 50 V x 20 h / L1 = 0.34 mA
    // and i2 by less than 50.1 V x 20 h / L2 = 0.51 mA.
    let h = 1e-9;
    let mut c = surge(3e-3, 1e-3, 2e-3, 50.0);
    c[2]["initial_current_a"] = json!(1.0);
    c.extend([
        r("Rk", "k", "gnd", 50.0),
        json!({"type": "switch", "name": "S", "nodes": ["x", "k"], "initially_closed": false,
            "open_at_current_zero": false, "command": "cmd"}),
    ]);
    // (The sparse solver takes a wider interval where S stays open, with W222.)
    for (solver, both) in [("dense", [false, true]), ("sparse", [true, true])] {
        for closes in both {
            let mut m = model(&c, &["x"], h, "trapezoidal", solver);
            m["controls"] =
                json!([{"type": "constant", "name": "cmd", "value": f64::from(closes)}]);
            let made = try_run(&m);
            if !closes {
                let e = made.map(|r| r.rows).expect_err(solver).to_diagnostic();
                assert_eq!(e.code, "E208", "{solver}: {e:?}");
                assert!(e.message.contains("more than 1e10 times"), "{e:?}");
                continue;
            }
            let made = made.unwrap_or_else(|e| panic!("{solver}: {:?}", e.to_diagnostic()));
            for (k, row) in made.rows.iter().enumerate() {
                assert!((row[0] - 50.0).abs() < 0.026, "{solver}, {k}: {row:?}");
            }
        }
    }
}

#[test]
fn a_mark_outlives_a_wider_interval() {
    // At t = 0 the control opens S2, which leaves a capacitor to 1e10 ohm on
    // either side: the first solution of t = 0+ needed the sums, the second
    // one a wider interval, over which the pair needs none. When S takes L3
    // away after three steps, the condition is 4.3e14 (2.5e14): without the
    // mark V(y) was 15.96 V (trapezoidal) where E L2 / (L1 + L2) is 13.285 V.
    let h = 1.45e-8;
    let mut c = vec![
        source("E", "s", 100.0),
        r("Rs", "s", "a", 1.0),
        l("L1", "a", "x", 7.18),
        r("Rm", "x", "y", 2.1e-6),
        l("L2", "y", "gnd", 1.1),
        l("L3", "a", "w", 1.41e-4),
        opens("S", "w", "x", 3.0 * h),
        source("E2", "p", 1.0),
        part("capacitor", "C", ["n", "f"], "capacitance_f", 1e-6),
        r("Rf", "f", "gnd", 1e10),
        r("Rn", "n", "p", 1e10),
        json!({"type": "switch", "name": "S2", "nodes": ["f", "k"], "initially_closed": true,
            "open_at_current_zero": false, "command": "cmd"}),
        r("Rk", "k", "gnd", 1e-3),
    ];
    c.extend(taken_back("y", 1e5));
    for method in ["2s-dirk", "trapezoidal"] {
        let mut m = model(&c, &["y"], h, method, "dense");
        m["controls"] = json!([{"type": "constant", "name": "cmd", "value": 0.0}]);
        let e = try_run(&m)
            .map(|r| r.rows)
            .expect_err(method)
            .to_diagnostic();
        assert_eq!(e.code, "E208", "{method}: {e:?}");
        assert!(e.message.contains("t = 4.35e-8 s"), "{method}: {e:?}");
        assert!(e.message.contains("limit 1.0e12"), "{method}: {e:?}");
    }
}

/// Between La from a terminal of a machine and Lb to z9 stands Rm = 1.21
/// nohm: both inductances carry one current, so the voltages across them are
/// as La to Lb, and V(x9) = V(y9) divides V(g1.c) - V(z9) between them. In the
/// order of the file the second solution at t = 0+ gives no answer at the end,
/// and the run completed with V(x9) = 365 kV from the nodal equations, where
/// the terminal has -12 kV. An order that does not get there completes.
#[test]
fn without_an_answer_from_the_sums_the_run_stops() {
    let file: Value = serde_json::from_str(include_str!("data/sums_without_answer.json")).unwrap();
    let components = file["components"].as_array().unwrap();
    let henries = |name: &str| {
        let c = components.iter().find(|c| c["name"] == name).unwrap();
        c["inductance_h"].as_f64().unwrap()
    };
    let (la, lb) = (henries("La9"), henries("Lb9"));
    let mut completed = 0;
    for k in 0..8 {
        let mut m = file.clone();
        m["components"].as_array_mut().unwrap().rotate_left(4 * k);
        match try_run(&m) {
            Ok(run) => {
                let row = &run.rows[0];
                let v = |node: &str| row[run.col(&format!("V({node})"))];
                let expected = (v("g1.c") * lb + v("z9") * la) / (la + lb);
                assert!(expected < -1e4, "order {k}: {row:?}");
                assert!(
                    (v("x9") / expected - 1.0).abs() < 1e-4,
                    "order {k}: V(x9) = {} for {expected}",
                    v("x9")
                );
                completed += 1;
            }
            Err(e) => {
                let e = e.to_diagnostic();
                assert!(e.code == "E205" || e.code == "E208", "order {k}: {e:?}");
            }
        }
    }
    assert!(completed > 0);
}

/// The same with Rm = 0.215 nohm at V(g1.a), where V(x9) = 19,456 V in the
/// circuit without Rm. In the order of the file the first start from the steady
/// state is refused, and the matrix of the second is not: its refinement does
/// not settle, and the run completed with V(x9) = -1.1e9 V at t = 0+ from the
/// nodal equations. No order that was tried has an answer from the sums; one
/// that has must be right.
#[test]
fn a_second_start_without_an_answer_stops() {
    let file = include_str!("data/second_start_without_answer.json");
    let file: Value = serde_json::from_str(file).unwrap();
    for k in 0..8 {
        let mut m = file.clone();
        m["components"].as_array_mut().unwrap().rotate_left(4 * k);
        match try_run(&m) {
            Ok(run) => {
                let v = run.rows[0][run.col("V(x9)")];
                assert!((v / 19456.0 - 1.0).abs() < 1e-3, "order {k}: V(x9) = {v}");
            }
            Err(e) => assert_eq!(e.to_diagnostic().code, "E208", "order {k}"),
        }
    }
}

/// 250 V behind 1 ohm and a diode on 0.1 uF, and 300 V behind 10 ohm on the gap
/// G (200 V) to the same capacitor, both closed at 202 us; the 100 ohm there,
/// and beside them 1 mH - x - Rm - y - 1 mH - 100 ohm.
fn waiting_gap(rm: f64) -> Vec<Value> {
    let closes = |name: &str, a: &str, b: &str| json!({"type": "switch", "name": name, "nodes": [a, b], "close_time_s": 2.02e-4});
    let mut c = vec![
        source("E1", "d1", 250.0),
        closes("S1", "d1", "c1"),
        r("R1", "c1", "a", 1.0),
        r("RA", "a", "gnd", 1e6),
        json!({"type": "diode", "name": "DC", "nodes": ["a", "k"]}),
        part("capacitor", "C1", ["k", "gnd"], "capacitance_f", 1e-7),
        r("RL", "k", "gnd", 100.0),
        source("E2", "d2", 300.0),
        closes("S2", "d2", "c2"),
        r("R2", "c2", "e", 10.0),
        r("RE", "e", "gnd", 1e6),
        json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["e", "k"], "sparkover_voltage_v": 200.0,
            "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0], "symmetric": true}}),
        l("L1", "k", "x", 1e-3),
        r("Rm", "x", "y", rm),
        l("L2", "y", "z", 1e-3),
        r("R3", "z", "gnd", 100.0),
    ];
    c.extend(taken_back("y", 5e10 * rm));
    c
}

/// The gap waits for the diode, and only shorter trial steps see that it has
/// 300 V at the closing (#370). Where t = 0+ needed the sums, the matrices of
/// those steps can pass the limit: the run then stops, as it did at t = 0+
/// before the sums. It completed with the gap open, 0 A where it carries 4.6 A,
/// without a warning. Whatever completes has the sparkover and the current of
/// the circuit in which x and y are one node; on its own and beside a circuit
/// behind a line, which is solved part by part.
#[test]
fn a_gap_that_waits_sparks_over_or_the_run_stops() {
    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["interpolated", "grid"] {
            for divided in [false, true] {
                let run = |components: Vec<Value>| {
                    let mut m = model(&components, &["k"], 1e-5, method, "dense");
                    m["simulation"]["end_time_s"] = json!(3e-4);
                    m["simulation"]["switching"] = json!(switching);
                    let outputs = m["outputs"].as_array_mut().unwrap();
                    outputs.push(json!({"type": "branch_current", "component": "G"}));
                    m["simulation"]["partitioning"] = json!("off");
                    if divided {
                        m["simulation"]["partitioning"] = json!("every_line");
                        m["components"].as_array_mut().unwrap().extend([
                            source("EX", "x1", 1.0),
                            json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
                                "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                                    "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
                            r("RX", "x2", "gnd", 300.0),
                        ]);
                    }
                    let run = try_run(&m);
                    if let Ok(run) = &run {
                        assert_eq!(run.stats.switching_by_parts, divided);
                    }
                    run
                };
                let closed = |run: &common::Run| -> Vec<f64> {
                    let of = |e: &&openkeito_core::SwitchEvent| {
                        e.component == "G" && e.action == "close"
                    };
                    (run.stats.events.iter().filter(of).map(|e| e.time_s)).collect()
                };
                let what = format!("{method}, {switching}, divided {divided}");
                let one = run(without_rm(&waiting_gap(1.0))).unwrap();
                let at = closed(&one);
                assert!(at.len() == 1 && (at[0] - 2.02e-4).abs() < 1e-5, "{what}");
                let expected = one.rows.last().unwrap()[1];
                assert!(expected > 4.0, "{what}: {expected}");
                // t = 0+ of the first needs no sums.
                for rm in [1e-6, 1e-7, 3e-8, 1e-8, 3e-9] {
                    match run(waiting_gap(rm)) {
                        Ok(run) => {
                            assert!(rm > 1e-8, "{what}, {rm}");
                            assert_eq!(closed(&run), at, "{what}, {rm}");
                            let i = run.rows.last().unwrap()[1];
                            assert!((i / expected - 1.0).abs() < 1e-3, "{what}, {rm}: {i}");
                        }
                        Err(e) => {
                            let e = e.to_diagnostic();
                            assert!(rm < 1e-6 && e.code == "E208", "{what}, {rm}: {e:?}");
                            assert!(e.message.contains("limit 1.0e12"), "{what}: {e:?}");
                        }
                    }
                }
            }
        }
    }
}

/// The trial of the first two steps of the trapezoidal rule keeps the switches
/// as they are at t = 0+. T leaves its saturation (141 uH, which holds the
/// pair) in the first step, and the trial meets a matrix above the limit. In the
/// run S puts L3 beside T before that. Without an answer of the trial nothing
/// says whether the first step has to be damped: the run stops.
#[test]
fn a_trial_of_the_start_that_meets_the_limit_stops_the_run() {
    let h = 1.45e-8;
    // The flux at the knee (1 A, 10 H) and 0.12 nWb more; the 100 V take away
    // 0.19 nWb per step.
    let excess = 1.2e-10;
    let mut c = vec![
        source("E", "s", -100.0),
        r("Rs", "s", "a", 1.0),
        l("L1", "a", "x", 7.18),
        r("Rm", "x", "y", 2.1e-6),
        json!({"type": "inductor", "name": "L2", "nodes": ["y", "gnd"], "inductance_h": 1.1,
            "initial_current_a": 1.0 + excess / 1.41e-4}),
        json!({"type": "nonlinear_inductor", "name": "T", "nodes": ["a", "x"],
            "current_a": [1.0, 1001.0], "flux_linkage_wb": [10.0, 10.141],
            "initial_flux_linkage_wb": 10.0 + excess}),
        json!({"type": "switch", "name": "S", "nodes": ["a", "w"], "close_time_s": 0.4 * h}),
        l("L3", "w", "x", 1.41e-4),
    ];
    c.extend(taken_back("y", 1e5));
    let mut m = model(&c, &["y"], h, "trapezoidal", "dense");
    m["simulation"]["switching"] = json!("interpolated");
    let e = with_trial(&m, true).map(|r| r.rows).unwrap_err();
    let e = e.to_diagnostic();
    assert_eq!(e.code, "E208", "{e:?}");
    assert!(e.message.contains("limit 1.0e12"), "{e:?}");
    // The run itself does not meet that matrix.
    assert_eq!(with_trial(&m, false).unwrap().rows.len(), 21);
}

/// The same limit in the trial, for a circuit whose first step is damped
/// already: its inductance Lz starts from zero state. Alone it makes no trial.
/// A circuit beside it, which nothing connects to it, has to be tried, and what
/// the trial then meets in the first says nothing that the run needs. (The
/// phase of the source puts the flux of T, 252 Wb sin(wt + psi) with the 10 H of
/// its unsaturated part, 0.63 of what a step takes away above the knee.)
#[test]
fn a_damped_circuit_does_not_stop_for_a_trial_that_another_needs() {
    let h = 1.45e-8;
    let omega = 100.0 * std::f64::consts::PI;
    let (l1, l2, amplitude) = (7.18, 1.1, 1e5);
    let parallel = l1 * 10.0 / (l1 + 10.0);
    let reactance: f64 = omega * (parallel + l2);
    let flux = amplitude * parallel / reactance.hypot(1.0);
    let psi = std::f64::consts::PI - ((10.0 + 0.63 * omega * flux * h) / flux).asin();
    let sine = |name: &str, node: &str, volts: f64, phase: f64| {
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
            "waveform": {"type": "sine", "amplitude": volts, "frequency_hz": 50.0,
                "phase_deg": phase.to_degrees()}})
    };
    let circuit = |zero_state: bool| {
        let mut lz = l("Lz", "s", "z", 0.1);
        if zero_state {
            lz["initialization"] = json!("zero_state");
        }
        let mut c = vec![
            sine("E", "s", amplitude, psi + reactance.atan()),
            r("Rs", "s", "a", 1.0),
            l("L1", "a", "x", l1),
            r("Rm", "x", "y", 2.1e-6),
            l("L2", "y", "gnd", l2),
            json!({"type": "nonlinear_inductor", "name": "T", "nodes": ["a", "x"],
                "current_a": [1.0, 1001.0], "flux_linkage_wb": [10.0, 10.141]}),
            json!({"type": "switch", "name": "S", "nodes": ["a", "w"], "close_time_s": 0.4 * h}),
            l("L3", "w", "x", 1.41e-4),
            lz,
            r("Rz", "z", "gnd", 10.0),
        ];
        c.extend(taken_back("y", 1e5));
        c
    };
    // The second one needs the sums at t = 0+ itself.
    let plain = vec![
        sine("EB", "b1", 10.0, 0.0),
        r("RB", "b1", "b2", 1.0),
        l("LB", "b2", "gnd", 0.01),
    ];
    let summed = vec![
        sine("EC", "c1", 100.0, 0.0),
        r("RC", "c1", "c2", 1.0),
        l("LC1", "c2", "c3", 3e-3),
        r("RCm", "c3", "c4", 1e-4),
        l("LC2", "c4", "c5", 2e-3),
        r("RCl", "c5", "gnd", 50.0),
    ];
    for partitioning in ["auto", "off"] {
        let run = |zero_state: bool, beside: &[Value]| {
            let c = [&circuit(zero_state)[..], beside].concat();
            let mut m = model(&c, &["a", "x", "y"], h, "trapezoidal", "dense");
            m["simulation"]["switching"] = json!("interpolated");
            m["simulation"]["initialization"] = json!("steady_state");
            m["simulation"]["partitioning"] = json!(partitioning);
            try_run(&m)
        };
        let alone = run(true, &[]).unwrap();
        assert_eq!(alone.stats.start_trial, None);
        for (what, beside) in [("plain", &plain), ("summed", &summed)] {
            let what = format!("{partitioning}, {what}");
            let both = run(true, beside);
            let both = both.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
            assert!(both.stats.start_trial.is_some(), "{what}");
            assert_eq!(both.rows.len(), 21, "{what}");
            for (row, one) in both.rows.iter().zip(&alone.rows) {
                for (v, w) in row.iter().zip(one) {
                    assert!((v - w).abs() < 1e-9 * amplitude, "{what}: {row:?} {one:?}");
                }
            }
        }
        // Where nothing damps it, the trial is its own, and the run stops
        // alone and beside another one.
        for beside in [&[][..], &plain, &summed] {
            let e = run(false, beside).map(|r| r.rows).unwrap_err();
            let e = e.to_diagnostic();
            assert_eq!(e.code, "E208", "{partitioning}: {e:?}");
            assert!(e.message.contains("limit 1.0e12"), "{e:?}");
        }
    }
}

#[test]
fn a_matrix_refused_with_the_sources_at_an_action_stops_the_run() {
    // S0 lets go of x while E2 is still 0 V: with the sources at that instant
    // the arrester Z leaves its steep segment, and the matrix of the flat one
    // (Rm beside about 1e-5 S) is refused. A few microseconds later E2 drives
    // 0.3 A and more into Z, so the trial step itself is sound. The stages
    // after the action have the coefficient of the trial: they went on with the
    // factors of the steep segment and the currents of the flat one, 1 V where
    // Z holds more than 100 V. Lc and Rn need the sums at t = 0+. An action
    // within a step leaves a shorter rest of it, whose coefficient is not that
    // of the regular stages: the factors in use are then the other ones.
    let gap = json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
        "sparkover_voltage_v": 5000.0,
        "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0],
            "symmetric": true}});
    let thyristor = json!({"type": "thyristor", "name": "T", "nodes": ["gnd", "x"], "gate": "on"});
    let line = [
        source("EX", "x1", 1.0),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        r("RX", "x2", "gnd", 300.0),
    ];
    for (method, solver) in METHODS {
        for (kind, latch) in [("gap", &gap), ("thyristor", &thyristor)] {
            for (divided, at) in [(false, 5e-5), (true, 5e-5), (false, 5.3e-5), (true, 5.3e-5)] {
                let mut c = vec![
                    json!({"type": "voltage_source", "name": "E2", "nodes": ["s", "gnd"],
                        "waveform": {"type": "table", "times_s": [0.0, at, at + 1e-3],
                            "values": [0.0, 0.0, 1e7]}}),
                    r("R2", "s", "x", 1e5),
                    json!({"type": "controlled_switch", "name": "S0", "nodes": ["x", "e0"],
                        "gate": "hold"}),
                    source("E0", "e0", 500.0),
                    json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                        "characteristic": {"type": "table", "voltage_v": [100.0, 101.0],
                            "current_a": [1e-4, 1.0], "symmetric": true}}),
                    r("Rm", "x", "y", 1e-7),
                    l("Lc", "s", "z", 1.0),
                    r("Rn", "z", "w", 2e-5),
                    latch.clone(),
                ];
                c.extend(taken_back("y", 5e3));
                if divided {
                    c.extend(line.clone());
                }
                let mut m = model(&c, &["x"], 1e-5, method, solver);
                m["simulation"]["switching"] = json!("interpolated");
                m["simulation"]["partitioning"] = json!(if divided { "every_line" } else { "off" });
                m["controls"] = json!([
                    {"type": "step", "name": "hold", "time_s": at, "before": 1.0, "after": 0.0},
                    {"type": "constant", "name": "on", "value": 1.0}
                ]);
                let what = format!("{method}, {solver}, {kind}, divided {divided}, at {at}");
                let e = match try_run(&m) {
                    Ok(out) => {
                        // The sparse factors need no sums at t = 0+, and none
                        // of their matrices is refused: Z holds 100 V and 1 ohm
                        // times the current of R2, which rises by 1 A per step.
                        assert_eq!(solver, "sparse", "{what}: completed");
                        for (t, row) in out.t.iter().zip(&out.rows).filter(|r| *r.0 > 5.5e-5) {
                            let v = 100.0 + (t - at) / 1e-5;
                            assert!(
                                (row[0] - v).abs() < 0.01,
                                "{what}: {} at {t}, not {v}",
                                row[0]
                            );
                        }
                        continue;
                    }
                    Err(e) => e,
                };
                let e = e.to_diagnostic();
                assert_eq!(e.code, "E208", "{what}: {e:?}");
                // Before the end of the step that follows the action: no row
                // with the factors left is written.
                let time_s = e
                    .message
                    .split("t = ")
                    .nth(1)
                    .and_then(|m| m.split(' ').next());
                let time_s: f64 = time_s.and_then(|v| v.parse().ok()).expect("a time");
                assert!((at..6e-5).contains(&time_s), "{what}: {e:?}");
            }
        }
    }
}

/// A circuit at q whose matrix cannot be used in the second step of the trial:
/// the current of LI has brought D to the flat part of its table, where in the
/// run S has closed.
fn refused_in_the_second_step(h: f64) -> Vec<Value> {
    vec![
        source("EQ", "q", 1.0),
        r("RI", "q", "i1", 1.0),
        l("LI", "i1", "i2", 1.5 * h),
        source("EI", "i3", -0.5),
        json!({"type": "cccs", "name": "FQ", "sense": ["i2", "i3"], "output": ["gnd", "d1"],
            "gain_a_per_a": 1.0}),
        r("RD", "d1", "d", 1.0),
        json!({"type": "nonlinear_resistor", "name": "D", "nodes": ["d", "q"],
            "characteristic": {"type": "table", "voltage_v": [1.0, 2.0, 3.0],
                "current_a": [1.0, 1.0, 2.0], "symmetric": true}}),
        r("RH", "d", "q", 1e17),
        json!({"type": "switch", "name": "S", "nodes": ["d", "w"], "close_time_s": h}),
        r("RS", "w", "q", 0.5),
    ]
}

/// A lossless line of 1000 ohm with the travel time `tau`.
fn line(name: &str, from: &str, to: &str, tau: f64) -> Value {
    json!({"type": "bergeron_line", "name": name, "nodes": [[from], [to]], "length_km": 1.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e3 * tau]], "capacitance_f_per_km": [[1e-3 * tau]]}})
}

/// A circuit that t = 0+ solves by sums, with a fast branch (RF, CF) that needs
/// the half steps, at one end of a line; at the other one whose matrix cannot
/// be used in the second step of the trial. The trial says nothing of either
/// end, and the run stops as it does where it is refused at the first end, in
/// whatever parts the circuit is solved: "auto" joins the two ends again unless
/// they are large (the ladders of 25 nodes). (It completed where they are apart,
/// V(f) at 196 V and 7.7 V in turn for 100 V.)
#[test]
fn a_trial_refused_at_the_other_end_of_a_line_stops_the_run() {
    let h = 1.45e-8;
    let mut far = surge(3e-3, 1e-4, 2e-3, 50.0);
    far.extend([
        r("RF", "s", "f", 0.1),
        part("capacitor", "CF", ["f", "gnd"], "capacitance_f", 0.1 * h),
        r("RP", "s", "p", 1000.0),
    ]);
    let near = refused_in_the_second_step(h);
    let line = line("LN", "q", "p", 2.5 * h);
    let ladder = |at: &str| -> Vec<Value> {
        let node = |k: usize| match k {
            0 => at.to_string(),
            25 => "gnd".to_string(),
            k => format!("{at}{k}"),
        };
        (0..25)
            .map(|k| r(&format!("R{at}{k}"), &node(k), &node(k + 1), 1000.0))
            .collect()
    };
    let large = [ladder("s"), ladder("q")].concat();
    let ways = [
        ("off", &[][..]),
        ("auto", &[]),
        ("auto", &large),
        ("every_line", &[]),
    ];
    for (partitioning, more) in ways {
        for joined in [true, false] {
            let mut c = [&far[..], &near[..], more].concat();
            c.extend(joined.then(|| line.clone()));
            let mut m = model(&c, &["f"], h, "trapezoidal", "dense");
            m["simulation"]["partitioning"] = json!(partitioning);
            let run = with_trial(&m, true).map(|r| r.rows);
            if joined {
                let e = run.unwrap_err().to_diagnostic();
                assert_eq!(e.code, "E200", "{partitioning}: {e:?}");
            } else if partitioning != "off" {
                // Without the line the first is judged on its own.
                for row in &run.unwrap()[1..] {
                    assert!((row[0] - 100.0).abs() < 0.05, "{partitioning}: {row:?}");
                }
            }
        }
    }
}

/// The first failure of the trial among the circuits that lines join decides,
/// as it did when any failure ended the trial of the whole circuit. The kinks
/// do not settle in its first step (E205), the matrix of the circuit in the
/// middle is refused in the second: the run goes on as without the trial, and
/// does not stop for the sums of the third. Without the kinks it stops.
#[test]
fn a_matrix_refused_after_segments_that_did_not_settle_does_not_stop_the_run() {
    let h = 1.45e-8;
    let text = include_str!("data/start_trial_unsettled.json");
    let kinks: Value = serde_json::from_str(text).unwrap();
    let mut kinks = kinks["components"].as_array().unwrap().clone();
    // (without the capacitor beside the kinks)
    kinks.retain(|k| !["EC", "RC", "CC"].contains(&k["name"].as_str().unwrap()));
    for k in &mut kinks {
        if k["waveform"]["times_s"].is_array() {
            k["waveform"]["times_s"] = json!([0.0, 0.5 * h, h]);
        } else if k["type"] == "switch" {
            k["close_time_s"] = json!(0.4 * h);
        }
        k["name"] = json!(format!("K{}", k["name"].as_str().unwrap()));
    }
    kinks.push(
        json!({"type": "vcvs", "name": "TK", "control": ["n0", "gnd"],
        "output": ["k", "gnd"], "gain_v_per_v": 1e-3}),
    );
    kinks.push(r("RK", "k", "kq", 10.0));
    let summed = [
        surge(3e-3, 1e-4, 2e-3, 50.0),
        vec![r("RP", "s", "p", 1000.0)],
        refused_in_the_second_step(h),
        vec![line("LN", "q", "p", 2.5 * h)],
    ]
    .concat();
    kinks.push(line("LK", "kq", "q", 2.5 * h));
    for partitioning in ["off", "auto", "every_line"] {
        let run = |c: &[Value], trial: bool| {
            let mut m = model(c, &["x", "c", "q"], h, "trapezoidal", "dense");
            m["simulation"]["switching"] = json!("interpolated");
            m["simulation"]["partitioning"] = json!(partitioning);
            with_trial(&m, trial).map(|r| r.rows)
        };
        let e = run(&summed, true).unwrap_err().to_diagnostic();
        assert_eq!(e.code, "E200", "{partitioning}: {e:?}");
        let all = [&summed[..], &kinks[..]].concat();
        let with = run(&all, true);
        let with = with.unwrap_or_else(|e| panic!("{partitioning}: {:?}", e.to_diagnostic()));
        assert_eq!(with, run(&all, false).unwrap(), "{partitioning}");
    }
}

/// Lines join a circuit solved by sums at t = 0+ to one whose segments do not
/// settle in the first step of the trial (E205) and to one whose matrix is
/// refused in the same step. The run stops in whatever order the model gives
/// the circuits and in whatever parts it is solved. (It completed without a
/// warning, V(f) at 196 V and 7.7 V in turn for 100 V, where the first of the
/// two came first in the model.)
#[test]
fn a_matrix_refused_in_the_step_of_another_failure_stops_the_run_in_any_order() {
    let file: Value =
        serde_json::from_str(include_str!("data/start_trial_same_step.json")).unwrap();
    for partitioning in ["off", "auto", "every_line"] {
        for reversed in [false, true] {
            let mut m = file.clone();
            m["simulation"]["partitioning"] = json!(partitioning);
            if reversed {
                m["components"].as_array_mut().unwrap().reverse();
            }
            let e = with_trial(&m, true).map(|r| r.rows);
            let e = e.expect_err(partitioning).to_diagnostic();
            assert_eq!(e.code, "E200", "{partitioning} {reversed}: {e:?}");
        }
    }
}

/// As above, but the segments do not settle at t = 0+ in the trial already
/// (the run searches on and finds them): that comes before the refusal in the
/// first step, which then does not stop the run, in whatever parts it is
/// solved.
#[test]
fn a_matrix_refused_in_the_step_after_a_failure_at_the_start_does_not_stop_the_run() {
    let mut file: Value =
        serde_json::from_str(include_str!("data/start_trial_same_step.json")).unwrap();
    let all = file["components"].as_array_mut().unwrap();
    // The sources of the segments are constant, and their switch stays open.
    all.retain(|c| {
        let name = c["name"].as_str().unwrap();
        !["BWE0", "BWE3", "BWE4", "BEU", "BRU", "BCU", "BSW3"].contains(&name)
    });
    for (name, node, v) in [
        ("BE0", "Bs0", -101.5),
        ("BE3", "Bs3", 84.8),
        ("BE4", "Bs4", 56.3),
    ] {
        let source = all.iter_mut().find(|c| c["name"] == name).unwrap();
        source["nodes"][0] = json!(node);
        source["waveform"]["value"] = json!(v);
    }
    for partitioning in ["off", "auto", "every_line"] {
        for reversed in [false, true] {
            let mut m = file.clone();
            m["simulation"]["partitioning"] = json!(partitioning);
            if reversed {
                m["components"].as_array_mut().unwrap().reverse();
            }
            let with = with_trial(&m, true).unwrap().rows;
            let without = with_trial(&m, false).unwrap().rows;
            assert_eq!(with, without, "{partitioning} {reversed}");
        }
    }
    // Without the segments the refusal stops the run.
    let all = file["components"].as_array_mut().unwrap();
    all.retain(|c| {
        let name = c["name"].as_str().unwrap();
        name == "L1x" || name == "BEQ" || !name.starts_with('B')
    });
    let e = with_trial(&file, true).map(|r| r.rows).unwrap_err();
    assert_eq!(e.to_diagnostic().code, "E200");
}

#[test]
fn a_gap_at_the_start_does_not_spark_over_against_a_diode_that_rounding_hides() {
    // 70 V behind 343.9 kohm, an arrester in series with a diode, and a gap of
    // 100 V: nothing here can spark it over. While the diode blocks, only its
    // off resistance and that of T hold x and y, which 2e-11 ohm joins, and
    // rounding gives x the wrong sign and hundreds of volts. So the gap was
    // beyond its sparkover voltage, the diode saw a reverse voltage, and the gap
    // sparked over in its place: 18.5 A in it from t = 0 on, without a warning.
    let circuit = |rm: f64| {
        vec![
            source("H", "e", 70.0),
            r("Q", "e", "x", 343.9e3),
            r("T", "x", "gnd", 111.7e6),
            json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "m"],
                "characteristic": {"type": "table", "voltage_v": [20.0, 25.0, 30.0],
                    "current_a": [0.1, 1.0, 3.0], "symmetric": true}}),
            json!({"type": "diode", "name": "D", "nodes": ["m", "gnd"],
                "on_resistance_ohm": 1e-3, "off_resistance_ohm": 30.68e6}),
            r("Rm", "x", "y", rm),
            json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "e"],
                "sparkover_voltage_v": 100.0,
                "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                    "current_a": [8.0, 100.0], "symmetric": true}}),
        ]
    };
    // The first segment of Z is 200 ohm.
    let exact = 70.0 / 343.9e3 / (1.0 / 343.9e3 + 1.0 / 111.7e6 + 1.0 / 200.001);
    let mut solved = 0;
    for rm in [1e-9, 1e-10, 3e-11, 2e-11, 1.5e-11, 1e-11] {
        every_way(&circuit(rm), &["x"], 1e-5, |what, out| {
            // E200 or E208 is an answer, too: the matrix has the smallest pivot
            // allowed near 1e-11 ohm.
            let Ok(out) = out else { return };
            solved += 1;
            for (t, row) in out.t.iter().zip(&out.rows) {
                // 1 / Rm rounds the 5e-3 S of Z to 1e-3 of itself.
                let off = (row[0] - exact).abs();
                assert!(off < 1e-3, "{what}, Rm {rm:e}, t = {t:e}: {}", row[0]);
            }
        });
    }
    assert!(solved >= 80, "{solved}");
}

#[test]
fn a_switch_that_its_signal_closes_at_the_start_is_waited_for() {
    // S is closed at t = 0 by its signal, and open in the first of the two
    // solutions at t = 0+: there only blocking resistances hold x and y, which Rm
    // joins, and no solution counts. It must not end the run, nor leave a state
    // behind: 40 V behind S keep x above the 10 V of the gap in any case.
    let run = |rm: f64| {
        let c = [
            source("H", "e", 40.0),
            json!({"type": "controlled_switch", "name": "S", "nodes": ["x", "e"], "gate": "k",
                "off_resistance_ohm": 1.382e10}),
            json!({"type": "diode", "name": "D", "nodes": ["m", "gnd"],
                "off_resistance_ohm": 1.211e7}),
            json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "m"],
                "characteristic": {"type": "table", "voltage_v": [9.7, 9.8, 10.0],
                    "current_a": [2e-6, 0.3, 8.0], "symmetric": true}}),
            r("Rm", "x", "y", rm),
            l("B", "y", "p", 10.0),
            json!({"type": "capacitor", "name": "C", "nodes": ["p", "gnd"],
                "capacitance_f": 2e-10, "initial_voltage_v": 0.0}),
            json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
                "sparkover_voltage_v": 10.0,
                "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                    "current_a": [0.4, 100.0], "symmetric": true}}),
            json!({"type": "thyristor", "name": "T", "nodes": ["x", "e"], "gate": "k",
                "off_resistance_ohm": 2.365e8}),
        ];
        let mut m = model(&c, &["x"], 1e-5, "2s-dirk", "dense");
        m["simulation"]["switching"] = json!("grid");
        m["controls"] = json!([{"type": "constant", "name": "k", "value": 1.0}]);
        try_run(&m)
    };
    let sound = run(2e-7).unwrap();
    let out = run(2e-10).unwrap();
    for ((t, a), b) in out.t.iter().zip(&out.rows).zip(&sound.rows) {
        assert!((a[0] - b[0]).abs() < 1e-3, "t = {t:e}: {}, {}", a[0], b[0]);
    }
}

#[test]
fn a_start_without_a_solution_stops_where_the_controls_change_nothing() {
    // As the gap of 100 V above, with a source that rises from 0 V: with the
    // diode on, only the flat segment of Z holds x at t = 0+, and the matrix is
    // singular. The signal of TS changes nothing there, so no second solution
    // follows, and the first, with a gap that sparked over by rounding, must not
    // take its place.
    let c = [
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "table", "times_s": [0.0, 2e-4],
                "values": [0.0, 335072520.0]}}),
        r("R", "s", "x", 70.78e6),
        json!({"type": "diode", "name": "D", "nodes": ["m", "gnd"],
            "on_resistance_ohm": 1e-3, "off_resistance_ohm": 917.4e6}),
        json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "m"],
            "characteristic": {"type": "table", "voltage_v": [8.105, 9.0881365, 9.3987201],
                "current_a": [3.425173e-6, 0.27890343, 0.76040343], "symmetric": true}}),
        r("Rm", "x", "y", 7.676e-11),
        json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["y", "gnd"],
            "sparkover_voltage_v": 9.9139,
            "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                "current_a": [1.209, 207.5], "symmetric": true}}),
        source("H", "h", 1.0),
        json!({"type": "thyristor", "name": "TS", "nodes": ["h", "gnd"], "gate": "k",
            "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
    ];
    let mut m = model(&c, &["x"], 1e-5, "2s-dirk", "dense");
    m["simulation"]["switching"] = json!("interpolated");
    m["controls"] = json!([{"type": "constant", "name": "k", "value": 0.0}]);
    let e = try_run(&m).err().expect("no solution").to_diagnostic();
    assert!(e.code == "E200" || e.code == "E208", "{e:?}");
}

/// The model `text` and the same without its very small resistances (`Rm..`), whose nodes
/// (`n2_` and `n2`) are one: the exact answer of a random circuit.
fn and_joined(text: &str) -> (Value, Value) {
    let given: Value = serde_json::from_str(text).unwrap();
    let mut joined = given.clone();
    let components = joined["components"].as_array_mut().unwrap();
    components.retain(|c| !c["name"].as_str().unwrap().starts_with("Rm"));
    for c in components {
        for node in c["nodes"].as_array_mut().unwrap() {
            *node = node.as_str().unwrap().trim_end_matches('_').into();
        }
    }
    (given, joined)
}

/// Asserts that every output is that of the circuit without the very small resistances.
/// Returns the run.
fn agrees_with_joined(what: &str, text: &str) -> common::Run {
    let (given, joined) = and_joined(text);
    let run = |m: &Value| try_run(m).unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
    let (out, exact) = (run(&given), run(&joined));
    let largest = (exact.rows.iter()).fold(1e-6_f64, |most, row| most.max(row[0].abs()));
    assert_eq!(out.rows.len(), exact.rows.len());
    for ((t, a), b) in out.t.iter().zip(&out.rows).zip(&exact.rows) {
        let off = (a[0] - b[0]).abs() / largest;
        assert!(off < 1e-3, "{what}, t = {t:e}: {}, not {}", a[0], b[0]);
    }
    out
}

#[test]
fn the_states_at_the_start_follow_no_solution_that_rounding_moves() {
    // Random circuits, made smaller. Each was off by more than a tenth of the largest
    // value, or stopped, with one part of the trial at t = 0+ left out (#412, ADR 0040).
    for (what, text) in [
        (
            "a condition between the limit of a part solved by sums and that of a step, a gap in the wrong place",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": -187.52029}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 0.3},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n1", "gnd"], "sparkover_voltage_v": 78.269, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.02289, 322.8], "symmetric": true}},
  {"type": "resistor", "name": "R2", "nodes": ["n1", "n2_"], "resistance_ohm": 69.0},
  {"type": "thyristor", "name": "T1", "nodes": ["gnd", "n1"], "gate": "g3", "off_resistance_ohm": 2000000000.0},
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n0", "gnd"], "sparkover_voltage_v": 21.405, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [1.646, 52.91], "symmetric": true}},
  {"type": "diode", "name": "D1", "nodes": ["n1", "n0"]},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 3e-09}],
 "controls": [{"type": "step", "name": "g3", "time_s": 1e-09, "before": 0.0, "after": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G2"}]}"#,
        ),
        (
            "the same with a gap that sparks over and must not",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "grid", "linear_solver": "dense"},
 "components": [
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n2", "n0"], "sparkover_voltage_v": 1989.2, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [1.504, 747.4], "symmetric": true}},
  {"type": "resistor", "name": "R3", "nodes": ["n1", "n2_"], "resistance_ohm": 1000000.0},
  {"type": "resistor", "name": "R2", "nodes": ["gnd", "n1"], "resistance_ohm": 90000.0},
  {"type": "resistor", "name": "R8", "nodes": ["n2_", "gnd"], "resistance_ohm": 200000000.0},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["gnd", "n2_"], "sparkover_voltage_v": 1102.8, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.4156, 40.41], "symmetric": true}},
  {"type": "diode", "name": "D1", "nodes": ["n0", "n2"], "off_resistance_ohm": 4000000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 1e-09},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 1000.0},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "sine", "amplitude": 6478.7773, "frequency_hz": 50.0, "phase_deg": 30.194156}},
  {"type": "diode", "name": "D2", "nodes": ["n0", "n1"], "off_resistance_ohm": 20000000.0},
  {"type": "inductor", "name": "L1", "nodes": ["n2_", "n1"], "inductance_h": 100.0}],
 "controls": [],
 "outputs": [{"type": "branch_current", "component": "G2"}]}"#,
        ),
        (
            "no small pivot shows the matrix that rounding hides",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": 98.916496}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 200.0},
  {"type": "inductor", "name": "L1", "nodes": ["n1", "n0"], "inductance_h": 2e-05},
  {"type": "thyristor", "name": "T1", "nodes": ["n1", "n3_"], "gate": "g1", "off_resistance_ohm": 30000000.0},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n0", "n4"], "characteristic": {"type": "table", "voltage_v": [3.067911, 3.0746942, 3.2071212], "current_a": [1.2966657e-06, 3.9081504e-05, 0.0093092142], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n0", "n4"], "sparkover_voltage_v": 6.2498, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [2.696, 79.96], "symmetric": true}},
  {"type": "resistor", "name": "R7", "nodes": ["n3", "gnd"], "resistance_ohm": 1000000000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n3_", "n3"], "resistance_ohm": 1e-08}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G2"}]}"#,
        ),
        (
            "the thresholds of the diodes follow the sums, not the refused matrix",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "sparse"},
 "components": [
  {"type": "inductor", "name": "L1", "nodes": ["n5", "n1"], "inductance_h": 0.008},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n2"], "resistance_ohm": 30.0},
  {"type": "diode", "name": "D2", "nodes": ["n5", "n4_"]},
  {"type": "diode", "name": "D1", "nodes": ["n5", "n1"], "off_resistance_ohm": 500000000.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "dc", "value": -6300.4655}},
  {"type": "resistor", "name": "R4", "nodes": ["n4", "gnd"], "resistance_ohm": 0.2},
  {"type": "resistor", "name": "Rm2", "nodes": ["n4_", "n4"], "resistance_ohm": 9e-12},
  {"type": "resistor", "name": "Rm1", "nodes": ["n3_", "n3"], "resistance_ohm": 3e-09},
  {"type": "capacitor", "name": "C1", "nodes": ["n2", "n1"], "capacitance_f": 6e-10, "initial_voltage_v": 0.0},
  {"type": "resistor", "name": "R3", "nodes": ["n3_", "n2"], "resistance_ohm": 3000.0}],
 "controls": [],
 "outputs": [{"type": "node_voltage", "node": "n5"}]}"#,
        ),
        (
            "no element has segments, so that a stage is one solution",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "diode", "name": "D2", "nodes": ["n2", "n1"], "off_resistance_ohm": 3000000.0},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 400.0},
  {"type": "controlled_switch", "name": "S1", "nodes": ["n2_", "gnd"], "gate": "g2", "off_resistance_ohm": 10000000000.0},
  {"type": "resistor", "name": "R4", "nodes": ["n1", "gnd"], "resistance_ohm": 5300000000.0},
  {"type": "thyristor", "name": "T1", "nodes": ["n1", "n0"], "gate": "g1", "off_resistance_ohm": 2879000000.0},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": 5574.2756}},
  {"type": "capacitor", "name": "C1", "nodes": ["n0", "n2"], "capacitance_f": 4e-06, "initial_voltage_v": 1721.6319},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 9.977e-11}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}, {"type": "constant", "name": "g2", "value": 1.0}],
 "outputs": [{"type": "node_voltage", "node": "n1"}]}"#,
        ),
    ] {
        let out = agrees_with_joined(what, text);
        let told = out.stats.warnings.iter().any(|w| w.code == "W226");
        assert!(!told, "{what}: {:?}", out.stats.warnings);
    }
}

#[test]
fn a_start_that_gave_the_controls_values_fixed_by_rounding_is_reported() {
    // Random circuits, made smaller, with switches that their signals close at t = 0. The
    // first solution has no answer. The second starts from the states before the first
    // and with its own matrices, and is right. It is not always, so W226 tells of it.
    for (what, text) in [
        (
            "the states before the first solution come back",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "grid", "linear_solver": "dense"},
 "components": [
  {"type": "thyristor", "name": "T1", "nodes": ["n1", "n2"], "gate": "g3", "off_resistance_ohm": 1000000.0},
  {"type": "controlled_switch", "name": "S1", "nodes": ["gnd", "n3_"], "gate": "g1", "off_resistance_ohm": 20000000.0},
  {"type": "resistor", "name": "R4", "nodes": ["gnd", "n0"], "resistance_ohm": 100000.0},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": 824.35078}},
  {"type": "controlled_switch", "name": "S2", "nodes": ["n3", "n1_"], "gate": "g2", "off_resistance_ohm": 10000000.0},
  {"type": "nonlinear_resistor", "name": "G3", "nodes": ["n2", "n3_"], "sparkover_voltage_v": 117.8, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.1026, 29.86], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["gnd", "n2"], "sparkover_voltage_v": 427.32, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [4.385, 75.48], "symmetric": true}},
  {"type": "resistor", "name": "Rm2", "nodes": ["n1_", "n1"], "resistance_ohm": 4e-10},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n3", "n0"], "characteristic": {"type": "table", "voltage_v": [707.7376, 709.1644, 850.6427, 857.58139], "current_a": [2.2618651e-05, 0.00051977661, 0.001786992, 0.0024345979], "symmetric": true}},
  {"type": "capacitor", "name": "C1", "nodes": ["gnd", "n1"], "capacitance_f": 7e-14, "initial_voltage_v": 0.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n3_", "n3"], "resistance_ohm": 5.7e-11},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 20000000.0},
  {"type": "resistor", "name": "R3", "nodes": ["n1", "n0"], "resistance_ohm": 100000.0},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n2"], "resistance_ohm": 10000000.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "dc", "value": 1961.0473}}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}, {"type": "constant", "name": "g2", "value": 1.0}, {"type": "step", "name": "g3", "time_s": 0.00041503445, "before": 0.0, "after": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G1"}]}"#,
        ),
        (
            "the marks of the first solution are gone",
            r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n4", "n5"], "characteristic": {"type": "table", "voltage_v": [361.6737, 362.17679], "current_a": [0.018499934, 3.907186], "symmetric": true}},
  {"type": "resistor", "name": "R8", "nodes": ["n3", "gnd"], "resistance_ohm": 100000000.0},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "sine", "amplitude": 10608.257, "frequency_hz": 500.0, "phase_deg": 94.878156}},
  {"type": "resistor", "name": "Rm2", "nodes": ["n4_", "n4"], "resistance_ohm": 2e-09},
  {"type": "resistor", "name": "Rm1", "nodes": ["n0_", "n0"], "resistance_ohm": 3e-11},
  {"type": "diode", "name": "D1", "nodes": ["n5", "gnd"], "off_resistance_ohm": 200000000.0},
  {"type": "controlled_switch", "name": "S2", "nodes": ["n1", "n5"], "gate": "g2", "off_resistance_ohm": 70000000000.0},
  {"type": "thyristor", "name": "T1", "nodes": ["n0_", "n5"], "gate": "g3", "off_resistance_ohm": 8000000000.0},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0_"], "resistance_ohm": 6000000.0},
  {"type": "switch", "name": "S3", "nodes": ["n3", "n1"], "initially_closed": false, "close_time_s": 0.0}],
 "controls": [{"type": "step", "name": "g2", "time_s": 1e-09, "before": 0.0, "after": 1.0}, {"type": "constant", "name": "g3", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "T1"}]}"#,
        ),
    ] {
        let out = agrees_with_joined(what, text);
        let told = out.stats.warnings.iter().filter(|w| w.code == "W226");
        let told: Vec<_> = told.map(|w| w.message.as_str()).collect();
        assert_eq!(told.len(), 1, "{what}: {told:?}");
        assert!(
            told[0].contains("before the control signals act has no answer"),
            "{what}: {told:?}"
        );
    }
}

#[test]
fn a_refused_matrix_on_the_way_is_enough_for_the_sums() {
    // A random circuit, made smaller. The last matrix of the trial passes, but its segments
    // followed the solution of a refused one. The gap sparked over by it, and the run
    // completed 3e4 times off. An error is an answer.
    let text = r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": -32182.856}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 30.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "table", "times_s": [0.0, 8e-05, 0.00018], "values": [0.0, 0.0, -33404.881]}},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n2"], "resistance_ohm": 100.0},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n1", "n0"], "characteristic": {"type": "table", "voltage_v": [1919.3244, 1924.9864, 2030.2254, 2032.8343], "current_a": [0.0012744518, 0.0026088028, 0.26505437, 1.3682106], "symmetric": true}},
  {"type": "inductor", "name": "L1", "nodes": ["n1_", "n2"], "inductance_h": 0.3},
  {"type": "thyristor", "name": "T2", "nodes": ["n2", "n0"], "gate": "g2", "off_resistance_ohm": 10000000000.0},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n1_", "n2"], "sparkover_voltage_v": 21912.0, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.08793, 23.49], "symmetric": true}},
  {"type": "diode", "name": "D1", "nodes": ["n1", "gnd"], "off_resistance_ohm": 10000000.0},
  {"type": "resistor", "name": "R4", "nodes": ["n1", "gnd"], "resistance_ohm": 60000000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n1_", "n1"], "resistance_ohm": 1e-10}],
 "controls": [{"type": "constant", "name": "g2", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G1"}]}"#;
    let (given, _) = and_joined(text);
    let e = try_run(&given).err().expect("no answer").to_diagnostic();
    assert!(["E200", "E202", "E208"].contains(&e.code), "{e:?}");
}

#[test]
fn a_run_that_stops_at_the_start_keeps_the_events_of_diodes_and_gaps() {
    // Random circuits, made smaller. In the first C1 begins with 3446 V, so the gap of 847 V
    // sparks over and D2 conducts at t = 0, but L1 alone holds n4 and rounding decides V(n4):
    // E208. The events tell what turned on before the run stopped (docs/model.md, "Results of
    // a run").
    let text = r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-06, "end_time_s": 2.5e-05, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n0", "n2"], "sparkover_voltage_v": 846.78, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.1668, 124.0], "symmetric": true}},
  {"type": "diode", "name": "D2", "nodes": ["n1", "n3"]},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n1"], "resistance_ohm": 70000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n4_", "n4"], "resistance_ohm": 5e-10},
  {"type": "capacitor", "name": "C1", "nodes": ["n0", "n3"], "capacitance_f": 6e-12, "initial_voltage_v": 3445.5994},
  {"type": "nonlinear_resistor", "name": "Z4", "nodes": ["n2", "gnd"], "characteristic": {"type": "table", "voltage_v": [1712.964, 1723.4422], "current_a": [0.28736185, 4.3477848], "symmetric": true}},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "sine", "amplitude": 7715.3175, "frequency_hz": 3000.0, "phase_deg": 15.188257}},
  {"type": "inductor", "name": "L1", "nodes": ["n4_", "n3"], "inductance_h": 0.3}],
 "controls": [],
 "outputs": [{"type": "branch_current", "component": "G1"}]}"#;
    let (given, joined) = and_joined(text);
    let closed = |stats: &openkeito_core::RunStats| {
        let mut names: Vec<_> = (stats.events.iter())
            .filter(|e| e.time_s == 0.0)
            .map(|e| (e.component.clone(), e.action))
            .collect();
        names.sort();
        names
    };
    let exact = closed(&try_run(&joined).expect("the joined circuit runs").stats);
    assert_eq!(exact.len(), 2, "{exact:?}");
    // With a thyristor whose signal changes nothing, the first solution is followed by that
    // of the nodal equations, for the controls, which stops too.
    let mut read = given.clone();
    let components = read["components"].as_array_mut().unwrap();
    components.push(source("H", "h", 1.0));
    components.push(
        json!({"type": "thyristor", "name": "TS", "nodes": ["h", "gnd"], "gate": "k",
            "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
    );
    read["controls"] = json!([{"type": "constant", "name": "k", "value": 0.0}]);
    // Another random circuit: only the first solution is refused, and its signal changes
    // nothing at t = 0. E1 of 6253 V is beyond the 751 V of the gap.
    let (waits, waits_joined) = and_joined(
        r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "trapezoidal", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "diode", "name": "D1", "nodes": ["n1_", "n0"], "off_resistance_ohm": 400000000.0},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 0.6},
  {"type": "resistor", "name": "Rm3", "nodes": ["n2_", "n2"], "resistance_ohm": 7e-09},
  {"type": "capacitor", "name": "C1", "nodes": ["n2", "n1"], "capacitance_f": 1.032e-06, "initial_voltage_v": 0.0},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["gnd", "n0"], "sparkover_voltage_v": 751.03, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.7751, 373.0], "symmetric": true}},
  {"type": "thyristor", "name": "T1", "nodes": ["gnd", "n3"], "gate": "g1", "off_resistance_ohm": 20000000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n1_", "n1"], "resistance_ohm": 3e-11},
  {"type": "inductor", "name": "L1", "nodes": ["n0", "n2_"], "inductance_h": 5.0},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": 6253.1638}}],
 "controls": [{"type": "step", "name": "g1", "time_s": 0.00044878926, "before": 0.0, "after": 1.0}],
 "outputs": [{"type": "branch_current", "component": "T1"}]}"#,
    );
    let gap = closed(&try_run(&waits_joined).expect("it runs").stats);
    assert_eq!(gap.len(), 1, "{gap:?}");
    for (what, m, exact) in [
        ("no controls", &given, &exact),
        ("a signal is read", &read, &exact),
        ("the first is refused", &waits, &gap),
    ] {
        let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
        let sim = openkeito_core::Simulator::from_model(&loaded.model).unwrap();
        let mut rows = 0;
        let (stats, result) = sim.run_with_stats(|_, _| {
            rows += 1;
            Ok(())
        });
        let e = result.expect_err(what).to_diagnostic();
        assert_eq!((e.code, rows), ("E208", 0), "{what}: {e:?}");
        assert_eq!(&closed(&stats), exact, "{what}");
    }
}

#[test]
fn a_first_solution_that_is_not_used_leaves_no_other_reasons() {
    // A random circuit, made smaller. The first solution at t = 0+, before the thyristor has
    // its signal, is refused. Its gap was not asked again and sparked over with all the
    // others at once, but nothing of that is kept: W226 must tell of the values that the
    // controls were given, and of nothing else.
    let text = r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "sine", "amplitude": 620.17385, "frequency_hz": 50.0, "phase_deg": 250.50416}},
  {"type": "diode", "name": "D4", "nodes": ["gnd", "n1"]},
  {"type": "inductor", "name": "L6", "nodes": ["n4", "n3"], "inductance_h": 6.0},
  {"type": "inductor", "name": "L1", "nodes": ["n1_", "n0"], "inductance_h": 0.0001},
  {"type": "diode", "name": "D2", "nodes": ["n0", "n6"]},
  {"type": "thyristor", "name": "T1", "nodes": ["gnd", "n6"], "gate": "g1", "off_resistance_ohm": 20000000.0},
  {"type": "diode", "name": "D3", "nodes": ["n3", "n2_"]},
  {"type": "resistor", "name": "Rm2", "nodes": ["n1_", "n1"], "resistance_ohm": 2e-08},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 1e-11},
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n6", "n3"], "sparkover_voltage_v": 44.646, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.456, 41.68], "symmetric": true}},
  {"type": "diode", "name": "D1", "nodes": ["n2", "n1_"], "off_resistance_ohm": 1000000.0},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n4"], "resistance_ohm": 1.0},
  {"type": "resistor", "name": "R3", "nodes": ["n3", "gnd"], "resistance_ohm": 40000.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "dc", "value": 168.37509}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 1000.0}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G2"}]}"#;
    let (given, _) = and_joined(text);
    let run = try_run(&given).unwrap_or_else(|e| panic!("{:?}", e.to_diagnostic()));
    let told = run.stats.warnings.iter().filter(|w| w.code == "W226");
    let told: Vec<_> = told.map(|w| w.message.as_str()).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    let first = "the solution at t = 0+ before the control signals act has no answer";
    assert!(told[0].starts_with(first), "{told:?}");
    assert!(!told[0].contains("Also, "), "{told:?}");
}

#[test]
fn the_segments_come_back_where_the_sums_give_no_solution_either() {
    // A random circuit, made smaller. Neither the nodal equations nor the sums pass at t =
    // 0+. The run goes on from the nodal solution, with its segments, and is right. With the
    // segments that the sums left it stopped with E208.
    let text = r#"{"format": "openkeito-model", "version": "0.24",
 "simulation": {"time_step_s": 1e-06, "end_time_s": 2.5e-05, "method": "trapezoidal", "switching": "interpolated", "linear_solver": "dense"},
 "components": [
  {"type": "nonlinear_resistor", "name": "Z2", "nodes": ["gnd", "n0"], "characteristic": {"type": "table", "voltage_v": [6.001965, 6.0178762, 6.0497048, 6.1059126, 6.2049505], "current_a": [2.3988669e-06, 4.9272726e-06, 0.0015304109, 0.0017212531, 0.0059693058], "symmetric": true}},
  {"type": "resistor", "name": "Rm2", "nodes": ["n1_", "n1"], "resistance_ohm": 7e-11},
  {"type": "switch", "name": "S2", "nodes": ["n0", "n2"], "initially_closed": false, "close_time_s": 0.0},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n2"], "resistance_ohm": 90000.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "sine", "amplitude": 61.792209, "frequency_hz": 500.0, "phase_deg": 120.73273}},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n0", "n2"], "sparkover_voltage_v": 21.654, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.05978, 107.9], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["gnd", "n1"], "characteristic": {"type": "table", "voltage_v": [28.44801, 28.506983], "current_a": [8.8789045e-06, 6.5011339e-05], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "Z3", "nodes": ["n1_", "n2_"], "characteristic": {"type": "table", "voltage_v": [30.14334, 31.644478, 33.785227, 35.441041, 36.1208], "current_a": [0.010218081, 0.01468747, 0.19049649, 0.33283546, 0.50897199], "symmetric": true}},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 1e-09}],
 "controls": [],
 "outputs": [{"type": "node_voltage", "node": "n0"}]}"#;
    agrees_with_joined("the sums give no solution", text);
}
