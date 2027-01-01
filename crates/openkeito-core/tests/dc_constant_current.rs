//! Nonlinear resistors with a segment of constant current (a limiter, a dead
//! band) in the dc part of the steady-state initialization (#358). Such an
//! element does not hold its nodes (E141, E143), but it carries a direct
//! current: up to v0.39.2 the dc solution left it out.

mod common;

use std::collections::BTreeMap;

use common::{diagnostics, run_model as run, try_run, Run};
use serde_json::{json, Value};

/// The row t = 0 of V(n), and the largest departure from it.
fn start(r: &Run) -> (f64, f64) {
    let k = r.col("V(n)");
    let v = r.rows[0][k];
    let drift = r.rows.iter().fold(0.0_f64, |m, x| m.max((x[k] - v).abs()));
    (v, drift)
}

fn codes(model: &Value) -> Vec<&'static str> {
    diagnostics(model).iter().map(|d| d.code).collect()
}

fn model(end: f64, components: Vec<Value>, output: &str) -> Value {
    json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": 1e-5, "end_time_s": end, "initialization": "steady_state"},
        "components": components, "outputs": [{"type": "node_voltage", "node": output}]})
}

fn element(name: &str, nodes: [&str; 2], points: &[[f64; 2]]) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": nodes, "characteristic": {
        "type": "table", "symmetric": true,
        "voltage_v": points.iter().map(|p| p[0]).collect::<Vec<f64>>(),
        "current_a": points.iter().map(|p| p[1]).collect::<Vec<f64>>()}})
}

/// With points on both sides of 0 V, 0 A.
fn table(name: &str, nodes: [&str; 2], points: &[[f64; 2]]) -> Value {
    let mut e = element(name, nodes, points);
    e["characteristic"]["symmetric"] = false.into();
    e
}

fn dc_source(node: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": "E", "nodes": [node, "gnd"],
        "waveform": {"type": "dc", "value": volts}})
}

fn into(node: &str, amperes: f64) -> Value {
    json!({"type": "current_source", "name": "J", "nodes": ["gnd", node],
        "waveform": {"type": "dc", "value": amperes}})
}

fn resistor(nodes: [&str; 2], ohms: f64) -> Value {
    json!({"type": "resistor", "name": "R", "nodes": nodes, "resistance_ohm": ohms})
}

fn capacitor(nodes: [&str; 2]) -> Value {
    json!({"type": "capacitor", "name": "C", "nodes": nodes, "capacitance_f": 1e-3})
}

/// The component under another name.
fn named(name: &str, mut c: Value) -> Value {
    c["name"] = name.into();
    c
}

/// Runs the circuit as it is and with its components and the nodes of its
/// elements in reverse order, with both methods, and hands the runs, which
/// must have no warning, to `check`.
fn in_both_orders(what: &str, components: &[Value], outputs: &[&str], check: impl Fn(&str, &Run)) {
    for (reversed, method) in [
        (false, "2s-dirk"),
        (true, "trapezoidal"),
        (false, "trapezoidal"),
        (true, "2s-dirk"),
    ] {
        let mut c = components.to_vec();
        if reversed {
            c.reverse();
            for x in c
                .iter_mut()
                .filter(|x| x["characteristic"]["symmetric"] == true)
            {
                x["nodes"].as_array_mut().unwrap().reverse();
            }
        }
        let mut m = model(2e-3, c, outputs[0]);
        m["outputs"] = (outputs.iter())
            .map(|n| json!({"type": "node_voltage", "node": n}))
            .collect();
        m["simulation"]["method"] = method.into();
        let r = run(&m);
        let what = format!("{what}, reversed {reversed}, {method}");
        let w = &r.stats.warnings;
        assert!(w.is_empty(), "{what}: {w:?}");
        check(&what, &r);
    }
}

/// V(n) starts at `volts` and stays there, also in the circuit with the signs
/// of its sources changed (at -`volts`).
fn starts_at(what: &str, components: &[Value], volts: f64) {
    for sign in [1.0, -1.0] {
        let mut c = components.to_vec();
        for x in &mut c {
            if let Some(v) = x.pointer("/waveform/value").and_then(Value::as_f64) {
                x["waveform"]["value"] = (sign * v).into();
            }
        }
        in_both_orders(&format!("{what}, sign {sign}"), &c, &["n"], |what, r| {
            let (v, drift) = start(r);
            assert!((v - sign * volts).abs() <= 1e-9 * volts, "{what}: {v}");
            assert!(drift <= 1e-9 * volts, "{what}: {drift}");
        });
    }
}

/// 1 A from 1 V to 2 V, then up to 5 A at 3 V.
const STEP: [[f64; 2]; 3] = [[1.0, 1.0], [2.0, 1.0], [3.0, 5.0]];
/// At most 1 A.
const LIMIT: [[f64; 2]; 2] = [[1.0, 1.0], [2.0, 1.0]];
/// Nothing below 10 V, then 5 A per V.
const DEAD: [[f64; 2]; 2] = [[10.0, 0.0], [11.0, 5.0]];

#[test]
fn a_resistor_with_a_segment_of_constant_current_is_on_the_dc_part() {
    // Behind 65.5 V and 1 ohm, between 19.14 V, 3.902 A and 22.01 V, 49.92 A.
    // The run started at 65.5 V, as without the element.
    let table = [[19.14, 3.902], [22.01, 49.92], [23.57, 49.92]];
    let g = (49.92 - 3.902) / (22.01 - 19.14);
    starts_at(
        "behind a resistance",
        &[
            dc_source("s", 65.5),
            resistor(["s", "n"], 1.0),
            element("N", ["n", "gnd"], &table),
            capacitor(["n", "gnd"]),
        ],
        (65.5 - 3.902 + g * 19.14) / (1.0 + g),
    );
    // On the segment itself: 1 A of the 3 A, 2 A through 0.75 ohm.
    starts_at(
        "on the segment",
        &[
            into("n", 3.0),
            resistor(["n", "gnd"], 0.75),
            element("N", ["n", "gnd"], &STEP),
            capacitor(["n", "gnd"]),
        ],
        1.5,
    );
    // In series with a load, which started without dc and without a warning:
    // 5 = v + u and v / 2 = 1 + 4 (u - 2).
    starts_at(
        "in series",
        &[
            dc_source("s", 5.0),
            element("N", ["s", "n"], &STEP),
            resistor(["n", "gnd"], 2.0),
            capacitor(["n", "gnd"]),
        ],
        26.0 / 9.0,
    );
}

#[test]
fn the_voltage_of_nodes_that_constant_currents_leave_open_is_found() {
    let alone = |amperes: f64, points: &[[f64; 2]]| {
        vec![
            into("n", amperes),
            element("N", ["n", "gnd"], points),
            capacitor(["n", "gnd"]),
        ]
    };
    starts_at("beyond the segment", &alone(3.0, &STEP), 2.5);
    starts_at("beyond the dead band", &alone(1.0, &DEAD), 10.2);
    // Any voltage from 1 V to 2 V takes 1 A: the run starts at 1 V, where
    // the capacitor arrives from rest.
    starts_at("exactly the constant current", &alone(1.0, &STEP), 1.0);
    // 1 A through both: the second is below its own constant current.
    let series = |second: &[[f64; 2]]| {
        vec![
            dc_source("s", 5.0),
            element("N1", ["s", "n"], &LIMIT),
            element("N2", ["n", "gnd"], second),
            capacitor(["n", "gnd"]),
        ]
    };
    starts_at("two in series", &series(&[[1.0, 2.0], [2.0, 2.0]]), 0.5);
    starts_at("two equal ones in series", &series(&LIMIT), 1.0);
    // Behind a capacitor: at the end of the dead band, or without charge.
    for (volts, exact) in [(25.0, 10.0), (5.0, 5.0)] {
        let c = [
            dc_source("s", volts),
            capacitor(["s", "n"]),
            element("N", ["n", "gnd"], &DEAD),
        ];
        starts_at("behind a capacitor", &c, exact);
    }
}

#[test]
fn islands_that_the_same_elements_join_are_judged_together() {
    // Nothing below 5 V, then up to 1 A and no more.
    let band = [[5.0, 0.0], [6.0, 1.0], [7.0, 1.0]];
    let cap = |name: &str, nodes: [&str; 2]| {
        let mut c = capacitor(nodes);
        c["name"] = name.into();
        c["capacitance_f"] = 1e-6.into();
        c
    };
    // No direct current can flow: every state with all elements in their dead
    // bands is steady. The element between a and b must leave its last
    // segment for one of the two islands, and the other then found nothing to
    // move: E206 with 1 A left over.
    let quiet = |what: &str, components: &[Value], pairs: &[[&str; 2]]| {
        let mut nodes: Vec<&str> = pairs.iter().flatten().copied().collect();
        nodes.sort();
        nodes.dedup();
        in_both_orders(what, components, &nodes, |what, r| {
            for row in &r.rows {
                for [a, b] in pairs {
                    let v = |n: &str| row[r.col(&format!("V({n})"))];
                    assert!((v(a) - v(b)).abs() <= 5.0 + 1e-6, "{what}: {a} {b} {row:?}");
                }
            }
        });
    };
    let two = [
        dc_source("s", 28.0),
        cap("C1", ["s", "a"]),
        element("N", ["a", "b"], &band),
        cap("C2", ["b", "gnd"]),
    ];
    quiet("two islands", &two, &[["a", "b"]]);
    // Three and four in a chain, and three in a ring.
    let chain = [
        dc_source("s", 60.0),
        cap("C1", ["s", "a"]),
        element("N1", ["a", "b"], &band),
        cap("C2", ["b", "gnd"]),
        element("N2", ["b", "c"], &band),
        cap("C3", ["c", "s"]),
        element("N3", ["c", "d"], &band),
        cap("C4", ["d", "gnd"]),
    ];
    let pairs = [["a", "b"], ["b", "c"], ["c", "d"]];
    quiet("three islands", &chain[..6], &pairs[..2]);
    quiet("four islands", &chain, &pairs);
    let mut ring = chain[..6].to_vec();
    ring.push(element("N3", ["c", "a"], &band));
    quiet("a ring", &ring, &[["a", "b"], ["b", "c"], ["c", "a"]]);
}

#[test]
fn elements_that_go_round_the_same_segments_are_led_along_a_path() {
    // Both stopped with E206 after 50 solutions. No current flows here: V(n)
    // is within the dead band of N2.
    let c = [
        dc_source("s", -32.19),
        capacitor(["n", "s"]),
        table("N1", ["n", "s"], &[[-1.604, 0.0], [0.0, 0.0], [1.604, 0.0]]),
        element(
            "N2",
            ["n", "gnd"],
            &[
                [1.038, 0.0],
                [2.11, 1.4444],
                [5.582, 1.927],
                [12.369, 1.927],
            ],
        ),
    ];
    in_both_orders("a dead band", &c, &["n"], |what, r| {
        let (v, drift) = start(r);
        assert!(
            v.abs() <= 1.038 + 1e-9 && drift <= 1e-9,
            "{what}: {v} {drift}"
        );
    });
    // Three tables without a segment of constant current, 6.097 A out of n:
    // the lines of the segments that hold the solution, i = g v + j.
    let lines = [
        [[0.302, 3.3993], [6.995, 3.7284]],
        [[3.036, 0.0316], [4.615, 1.7348]],
        [[1.449, 1.8166], [1.899, 1.8306]],
    ];
    let (mut g, mut j) = (0.0, 0.0);
    for [[v0, i0], [v1, i1]] in lines {
        let slope = (i1 - i0) / (v1 - v0);
        g += slope;
        j += i0 - slope * v0;
    }
    let exact = (6.097 - j) / g;
    assert!(3.036 < exact && exact < 4.615);
    let c = [
        into("n", -6.097),
        capacitor(["n", "gnd"]),
        element("N1", ["n", "gnd"], &lines[0]),
        table(
            "N2",
            ["n", "gnd"],
            &[
                [-6.272, -2.1471],
                [-4.615, -1.7348],
                [-3.036, -0.0316],
                [-1.543, -0.0128],
                [0.0, 0.0],
                [1.394, 2.4608],
                [19.48, 5.0956],
            ],
        ),
        table(
            "N3",
            ["n", "gnd"],
            &[
                [-1.899, -1.8306],
                [-1.449, -1.8166],
                [0.0, 0.0],
                [4.018, 0.0109],
            ],
        ),
    ];
    in_both_orders("no constant current", &c, &["n"], |what, r| {
        let (v, drift) = start(r);
        assert!((v + exact).abs() <= 1e-9 * exact, "{what}: {v} {exact}");
        assert!(drift <= 1e-9 * exact, "{what}: {drift}");
    });
}

/// The direct currents out of every node but gnd and those that a voltage
/// source holds: the smallest and the largest sum of the currents of the
/// tables, the diodes and the current sources, with every branch voltage
/// anywhere within `slack` of that of the row t = 0. Capacitors carry nothing.
fn currents_out(r: &Run, components: &[Value], slack: f64) -> BTreeMap<String, [f64; 2]> {
    let volts = |n: &str| match n {
        "gnd" => 0.0,
        n => r.rows[0][r.col(&format!("V({n})"))],
    };
    let number = |x: &Value| x.as_f64().unwrap();
    let mut out: BTreeMap<String, [f64; 2]> = BTreeMap::new();
    let mut held = vec!["gnd".to_string()];
    for c in components {
        let node = |k: usize| c["nodes"][k].as_str().unwrap().to_string();
        let current = |v: f64| match c["type"].as_str().unwrap() {
            "nonlinear_resistor" => {
                let points = |key: &str| -> Vec<f64> {
                    let p = c["characteristic"][key].as_array().unwrap();
                    p.iter().map(number).collect()
                };
                let (u, i) = (points("voltage_v"), points("current_a"));
                let k = u[1..u.len() - 1].partition_point(|&b| b <= v);
                i[k] + (i[k + 1] - i[k]) / (u[k + 1] - u[k]) * (v - u[k])
            }
            "diode" if v > 0.0 => v / number(&c["on_resistance_ohm"]),
            "diode" => v / number(&c["off_resistance_ohm"]),
            "current_source" => number(&c["waveform"]["value"]),
            _ => 0.0,
        };
        if c["type"] == "voltage_source" {
            held.push(node(0));
        }
        let v = volts(&node(0)) - volts(&node(1));
        let (least, most) = (current(v - slack), current(v + slack));
        for (n, low, high) in [(node(0), least, most), (node(1), -most, -least)] {
            let sum = out.entry(n).or_default();
            sum[0] += low;
            sum[1] += high;
        }
    }
    out.retain(|n, _| !held.contains(n));
    out
}

#[test]
fn the_path_ends_where_several_elements_are_at_a_breakpoint() {
    let diode = |name: &str, nodes: [&str; 2]| {
        json!({"type": "diode", "name": name, "nodes": nodes,
            "on_resistance_ohm": 0.01, "off_resistance_ohm": 1e7})
    };
    // Elements at a breakpoint each, which crossed it in turn for ever when no
    // crossing was remembered, or when they counted as at the breakpoint only
    // without any rounding.
    let turns = [
        dc_source("s", 30.0),
        named("C1", capacitor(["a", "gnd"])),
        named("C2", capacitor(["b", "gnd"])),
        named("C3", capacitor(["c", "gnd"])),
        table(
            "N1",
            ["b", "c"],
            &[[-0.003, 0.0], [0.0, 0.0], [0.62, 19.65]],
        ),
        table("N2", ["a", "b"], &[[-0.004, 0.0], [0.0, 0.0], [0.92, 0.01]]),
        table(
            "N3",
            ["s", "a"],
            &[
                [-0.4, 0.0],
                [0.0, 0.0],
                [0.5241, 0.008922],
                [0.53174, 0.008922],
            ],
        ),
    ];
    // A chain in which that went on also when only the last crossing was
    // remembered, when the breakpoints were forgotten at each move, and when
    // the path went on to the solution beyond the breakpoint.
    let chain = [
        dc_source("s", 40.0),
        named("C1", capacitor(["a", "gnd"])),
        named("C2", capacitor(["c", "gnd"])),
        named("C3", capacitor(["e", "gnd"])),
        named("C4", capacitor(["f", "gnd"])),
        table("N1", ["s", "a"], &[[-0.003, 0.0], [0.0, 0.0], [0.01, 0.01]]),
        table(
            "N2",
            ["a", "b"],
            &[[-0.01, -0.01], [0.0, 0.0], [0.005, 0.004]],
        ),
        table("N3", ["b", "c"], &[[0.0, 0.0], [0.01, 0.0], [0.015, 26.07]]),
        table(
            "N4",
            ["c", "d"],
            &[[-9.0, -1.0], [-0.01, -0.55], [0.0, 0.0]],
        ),
        table(
            "N5",
            ["d", "e"],
            &[[0.0, 0.0], [0.45409, 0.0], [8.738, 0.005]],
        ),
        table("N6", ["e", "f"], &[[0.0, 0.0], [0.4, 0.0], [0.44, 26.86]]),
    ];
    // At 585 kV the 1e-9 of the voltages within which an element counts as at
    // its breakpoint is far above the rounding; at 1e-5 the start was wrong.
    // (With 1 mF the iteration settles without the path.)
    let mut small = capacitor(["m", "t"]);
    small["capacitance_f"] = 1e-6.into();
    let high = [
        named("E1", dc_source("t", -584650.0)),
        named("E2", dc_source("s", -584640.0)),
        small,
        table(
            "N1",
            ["h", "t"],
            &[[-10.0, -27.0], [-9.21, -0.02], [0.0, 0.0]],
        ),
        table("N2", ["h", "m"], &[[-3.0, 0.0], [0.0, 0.0], [0.008, 0.004]]),
        table("N3", ["m", "s"], &[[-10.0, -2.0], [-5.1, 0.0], [0.0, 0.0]]),
    ];
    // Nine segments, more than one solution on the path for each.
    let long = [
        dc_source("s", 50.0),
        named("J1", into("n0", -1.0)),
        named("J2", into("n2", -0.3)),
        table(
            "N1",
            ["n2", "gnd"],
            &[
                [-0.02, -17.75],
                [-0.01, -0.01],
                [-0.008, 0.0],
                [0.0, 0.0],
                [0.004, 0.0],
            ],
        ),
        table(
            "N2",
            ["n0", "s"],
            &[
                [-16.2645, -26.5232],
                [-16.2582, -26.5232],
                [-10.0, 0.0],
                [0.0, 0.0],
            ],
        ),
        table("N3", ["n1", "n0"], &[[-3.1, -0.4], [0.0, 0.0], [1.0, 0.0]]),
        diode("D1", ["n0", "s"]),
        diode("D2", ["n0", "n1"]),
        diode("D3", ["n2", "n1"]),
    ];
    for (what, components, nodes, largest) in [
        ("in turn", &turns[..], &["s", "a", "b", "c"][..], 30.0),
        (
            "a chain",
            &chain,
            &["s", "a", "b", "c", "d", "e", "f"],
            40.0,
        ),
        ("at 585 kV", &high, &["h", "m", "s", "t"], 584650.0),
        ("many solutions", &long, &["s", "n0", "n1", "n2"], 50.0),
    ] {
        in_both_orders(what, components, nodes, |what, r| {
            // The first attempt settles: three times 50 solutions and three on
            // the path for each of up to nine segments are 177. Another attempt
            // would come on top of them.
            let n = r.stats.factorizations;
            assert!(n < 200, "{what}: {n} factorizations");
            let sums = currents_out(r, components, 1e-14 * largest);
            assert!(sums.len() >= 2, "{what}: {sums:?}");
            for (node, [low, high]) in sums {
                assert!(low <= 0.0 && 0.0 <= high, "{what}: {node} {low} {high}");
            }
        });
    }
}

#[test]
fn the_path_takes_the_nearest_breakpoint_first() {
    // 1000 V, a limiter of about 1 A, a cable and a load of 0.8 A beside a
    // limiter of 0.3 A. With the current i in the second segment of the first
    // table, i = 0.97 A + (v - 43 V) / r, and in the first ones of the others.
    // With the farthest breakpoint first, the search did not end.
    let c = [
        dc_source("s", 1000.0),
        table(
            "N1",
            ["s", "a"],
            &[[0.0, 0.0], [43.0, 0.97], [2000.0, 1.0], [2500.0, 2.7]],
        ),
        table(
            "N2",
            ["b", "gnd"],
            &[[-1.0, 0.0], [0.0, 0.0], [6.0, 0.3], [200.0, 0.3]],
        ),
        table(
            "N3",
            ["a", "b"],
            &[[-9000.0, -80.0], [0.0, 0.0], [9000.0, 80.0]],
        ),
        into("b", -0.8),
    ];
    // 1000 V = v + i 112.5 ohm + b, with b = 20 ohm (i - 0.8 A).
    let r = (2000.0 - 43.0) / (1.0 - 0.97);
    let i = (1000.0 - 43.0 + 0.97 * r + 20.0 * 0.8) / (r + 112.5 + 20.0);
    let b = 20.0 * (i - 0.8);
    in_both_orders("limiters", &c, &["a", "b"], |what, run| {
        for (node, exact) in [("a", b + 112.5 * i), ("b", b)] {
            let v = run.rows[0][run.col(&format!("V({node})"))];
            assert!(
                (v - exact).abs() <= 1e-9 * exact,
                "{what}: {node} {v} {exact}"
            );
        }
    });
}

#[test]
fn elements_do_not_judge_themselves_on_the_path() {
    // 1.5 S from 30 V to a, 30 ohm from there to gnd: a = 45 / (1.5 + 1/30) V.
    // Behind the other elements b and c have only capacitors, so no current
    // flows there: c is not below s, and b neither below c nor below a.
    // Where the elements moved by themselves on the path too, it did not end.
    let c = [
        dc_source("s", 30.0),
        table(
            "N1",
            ["s", "a"],
            &[[-0.0008, 0.0], [0.0, 0.0], [0.02, 0.03]],
        ),
        table("N2", ["a", "b"], &[[-0.0002, 0.0], [0.0, 0.0], [0.8, 0.9]]),
        named("C1", capacitor(["b", "gnd"])),
        table(
            "N3",
            ["c", "b"],
            &[[-0.0003, 0.0], [0.0, 0.0], [0.02, 20.0]],
        ),
        named("C2", capacitor(["c", "gnd"])),
        table(
            "N4",
            ["s", "c"],
            &[[-0.005, 0.0], [0.0, 0.0], [0.027, 0.91]],
        ),
        resistor(["a", "gnd"], 30.0),
    ];
    in_both_orders("dead bands", &c, &["a", "b", "c"], |what, run| {
        let [a, b, c] = ["a", "b", "c"].map(|n| run.rows[0][run.col(&format!("V({n})"))]);
        let exact = 45.0 / (1.5 + 1.0 / 30.0);
        assert!((a - exact).abs() <= 1e-9 * exact, "{what}: {a} {exact}");
        assert!(c >= 30.0 - 1e-9 && b >= c - 1e-9, "{what}: {b} {c}");
    });
}

#[test]
fn a_current_that_no_segment_carries_names_the_elements() {
    // 3 A into at most 1 A has no steady state.
    for (sign, way) in [(1.0, "into V(n)"), (-1.0, "out of V(n)")] {
        let c = vec![
            into("n", sign * 3.0),
            element("LIM", ["n", "gnd"], &LIMIT),
            capacitor(["n", "gnd"]),
        ];
        let Err(e) = try_run(&model(1e-4, c, "n")) else {
            panic!("a start without a steady state")
        };
        let d = e.to_diagnostic();
        assert_eq!(d.code, "E206", "{d:?}");
        assert!(format!("{:?}", d.about).contains("LIM"), "{d:?}");
        for text in [way, "2e0 A more than LIM can carry", "constant current"] {
            assert!(d.message.contains(text), "{text}: {d:?}");
        }
        assert!(d.hint.contains("in parallel with it"), "{d:?}");
    }
}

#[test]
fn what_a_segment_of_constant_current_does_not_hold_and_what_follows_it() {
    // The element does not hold a node by itself, as before.
    let c = vec![into("n", 3.0), element("N", ["n", "gnd"], &STEP)];
    assert!(codes(&model(1e-4, c, "n")).contains(&"E143"));
    // The components behind it are on the dc part too: a diode takes its
    // state there (E182 before), and one without a dc model is E184.
    let behind = |first: &Value, x: &Value| {
        let c = vec![
            dc_source("s", 5.0),
            first.clone(),
            x.clone(),
            resistor(["k", "gnd"], 2.0),
        ];
        codes(&model(1e-4, c, "k"))
    };
    let diode = json!({"type": "diode", "name": "D", "nodes": ["n", "k"]});
    let mut first = element("N", ["s", "n"], &STEP);
    assert_eq!(behind(&first, &diode), Vec::<&str>::new());
    let reactor = json!({"type": "nonlinear_inductor", "name": "X", "nodes": ["n", "k"],
        "current_a": [1.0, 10.0], "flux_linkage_wb": [1.0, 1.5]});
    assert_eq!(behind(&first, &reactor), ["E184"]);
    // An open series gap carries nothing, and nothing behind it has a dc part.
    first["sparkover_voltage_v"] = 50.0.into();
    assert!(!behind(&first, &reactor).contains(&"E184"));
    let mut gap = element("N", ["n", "gnd"], &STEP);
    gap["sparkover_voltage_v"] = 50.0.into();
    let c = [
        dc_source("s", 5.0),
        resistor(["s", "n"], 1.0),
        gap,
        capacitor(["n", "gnd"]),
    ];
    starts_at("an open gap", &c, 5.0);
}

#[test]
fn a_dead_band_starts_beside_nodes_that_only_an_inductor_and_a_small_resistance_hold() {
    // 10 V behind 1 ohm, a small resistance and an inductor, and an element of
    // 1 ohm above its dead band: 5 A. Only L2 holds c and d, which RT2 joins,
    // so the nodal equations at t = 0+ say nothing of them and their part is
    // solved by sums (#327). Without the element in the dc solution the run
    // starts at 0 A (#358); without the sums it stops with E208.
    let small = 2.585e-8;
    let inductor = |name: &str, nodes: [&str; 2], henry: f64| json!({"type": "inductor", "name": name, "nodes": nodes, "inductance_h": henry});
    let components = [
        named("RT2", resistor(["c", "d"], 2.2e-7)),
        inductor("L2", ["s", "c"], 3.65e-3),
        table("N", ["n", "gnd"], &[[-1.0, 0.0], [0.0, 0.0], [1.0, 1.0]]),
        inductor("L1", ["b", "n"], 0.0417),
        named("RT1", resistor(["a", "b"], small)),
        resistor(["s", "a"], 1.0),
        dc_source("s", 10.0),
    ];
    let volts = 10.0 / (2.0 + small);
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut m = model(2e-3, components.to_vec(), "n");
            m["simulation"]["method"] = method.into();
            m["simulation"]["linear_solver"] = solver.into();
            let r = run(&m);
            assert!(r.stats.warnings.is_empty(), "{:?}", r.stats.warnings);
            let (v, drift) = start(&r);
            assert!((v - volts).abs() <= 1e-9 * volts, "{method}, {solver}: {v}");
            assert!(drift <= 1e-9 * volts, "{method}, {solver}: {drift}");
        }
    }
}

/// A converter that takes `watts` from the node dc to an ideal ac source of its
/// rated voltage `kv`, a capacitor at dc, a dc source of `volts` at s and an
/// arrester with a dead band at dc; and the power that the converter takes
/// there, with the losses of its reactor (0.005 pu).
fn converter_on(
    volts: f64,
    mva: f64,
    kv: f64,
    watts: f64,
    arrester: &[[f64; 2]],
) -> (Vec<Value>, f64) {
    let components = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "b1",
            "line_voltage_rms_v": kv * 1e3, "frequency_hz": 50.0}),
        json!({"type": "grid_following_converter", "name": "PV1", "bus": "b1",
            "rated_power_mva": mva, "rated_voltage_kv": kv, "rated_frequency_hz": 50.0,
            "dc_voltage_kv": volts / 1e3, "modulation_limit": 1.155, "dc_nodes": ["dc", "gnd"],
            "reference": {"type": "power", "active_power_mw": watts / 1e6}}),
        dc_source("s", volts),
        capacitor(["dc", "gnd"]),
        element("A", ["dc", "gnd"], arrester),
    ];
    let current = watts / (3.0_f64.sqrt() * kv * 1e3);
    let reactor = 0.005 * kv * kv / mva;
    (components, watts + 3.0 * reactor * current * current)
}

/// V(dc) starts at `volts`, without a warning, and stays there, in both orders
/// of the components, with both methods and both solvers.
fn converter_starts_at(components: &[Value], volts: f64) {
    for reversed in [false, true] {
        let mut c = components.to_vec();
        if reversed {
            c.reverse();
        }
        let mut m = model(1e-3, c, "dc");
        m["version"] = "0.24".into();
        for method in ["2s-dirk", "trapezoidal"] {
            for solver in ["dense", "sparse"] {
                m["simulation"]["method"] = method.into();
                m["simulation"]["linear_solver"] = solver.into();
                let r = run(&m);
                let what = format!("reversed {reversed}, {method}, {solver}");
                assert!(
                    r.stats.warnings.is_empty(),
                    "{what}: {:?}",
                    r.stats.warnings
                );
                let k = r.col("V(dc)");
                let off = |row: &Vec<f64>| (row[k] - volts).abs() / volts;
                assert!(off(&r.rows[0]) <= 1e-9, "{what}: {}", r.rows[0][k]);
                // The steps of the ac side move the power by their own error.
                let largest = r.rows.iter().map(off).fold(0.0_f64, f64::max);
                assert!(largest <= 1e-6, "{what}: {largest}");
            }
        }
    }
}

fn diode(nodes: [&str; 2], on: f64, off: f64) -> Value {
    json!({"type": "diode", "name": "D", "nodes": nodes,
        "on_resistance_ohm": on, "off_resistance_ohm": off})
}

#[test]
fn an_arrester_starts_again_with_the_diode_that_feeds_a_converter() {
    // 0.1 MW from 12 kV through 1.67 ohm and a diode. With the diode blocking,
    // as the iteration begins, nothing can give the power, and the arrester
    // ends far up its characteristic. The second start, with the diode
    // conducting, must not keep that segment: its line feeds a current back
    // that turns the diode off again. Below 14 kV the arrester carries nothing:
    // v = 12 kV - R P / v.
    let arrester = [[14e3, 0.0], [14.5e3, 0.01], [15.6e3, 64.0], [16.4e3, 184e3]];
    let (mut c, p) = converter_on(12e3, 2.0, 6.6, 1e5, &arrester);
    c.push(resistor(["s", "f"], 1.67));
    c.push(diode(["f", "dc"], 0.0667, 1e7));
    let volts = (12e3 + (12e3_f64.powi(2) - 4.0 * (1.67 + 0.0667) * p).sqrt()) / 2.0;
    assert!((volts - 11_985.506).abs() < 1e-3, "{volts}");
    converter_starts_at(&c, volts);
}

#[test]
fn an_arrester_starts_again_with_the_diode_that_takes_the_rest_of_a_current() {
    // 75 A into a converter that takes 3 MW, and a diode that passes the rest on
    // to 99.6 kV: v = 99.6 kV + R (75 A - P / v). With the arrester left up its
    // characteristic the run started at the other state, with the diode
    // blocking, at 3 MW / 75 A = 40 kV.
    let arrester = [
        [111e3, 0.0],
        [115e3, 2.51e-3],
        [132e3, 15.3],
        [155e3, 4440.0],
    ];
    let (mut c, p) = converter_on(99.6e3, 50.0, 55.0, 3e6, &arrester);
    c.push(resistor(["f", "s"], 1.85));
    c.push(diode(["dc", "f"], 8.82e-3, 2.64e6));
    c.push(into("dc", 75.0));
    let r = 1.85 + 8.82e-3;
    let open = 99.6e3 + 75.0 * r;
    let volts = (open + (open * open - 4.0 * r * p).sqrt()) / 2.0;
    converter_starts_at(&c, volts);
}

#[test]
fn a_limiter_keeps_its_segment_where_the_start_from_the_origin_does_not_settle() {
    // 37 A, of which a limiter takes 9 A from 100 V on and the converter 3 kW;
    // the diode passes the rest on to 384 V: v = 384 V + R (28 A - P / v). In the
    // segment of the origin the limiter would take 35 A at that voltage, and
    // the diode turns off. The start in the segments that the elements had
    // reached settles.
    let arrester = [[431.0, 0.0], [460.0, 1.14e-4], [510.0, 3.07e-3]];
    let (mut c, p) = converter_on(384.0, 0.05, 0.22, 3e3, &arrester);
    c.push(resistor(["f", "s"], 0.0339));
    c.push(diode(["dc", "f"], 2.52e-3, 1.68e5));
    c.push(into("dc", 37.0));
    c.push(element("N", ["dc", "gnd"], &[[100.0, 9.0], [3340.0, 9.0]]));
    let r = 0.0339 + 2.52e-3;
    let open = 384.0 + 28.0 * r;
    let volts = (open + (open * open - 4.0 * r * p).sqrt()) / 2.0;
    converter_starts_at(&c, volts);
}

/// The higher voltage at which the conductance `g` and the current `j` give the
/// power `p`: j - g v = p / v.
fn higher_voltage(g: f64, j: f64, p: f64) -> f64 {
    (j + (j * j - 4.0 * g * p).sqrt()) / (2.0 * g)
}

#[test]
fn a_diode_to_a_higher_voltage_does_not_keep_a_converter_from_starting() {
    // 14.2 kW from 401 V through a diode; a second diode, which blocks, leads on
    // to 431 V, and the arrester (from 461 V on) carries its leakage alone. No
    // start that sets the arrester to a segment settles: only the one in which
    // it goes on with the range of segments that it has found.
    let arrester = [
        [461.0, 4.3e-4],
        [483.0, 2.85],
        [538.0, 1350.0],
        [566.0, 3.38e6],
    ];
    let (mut c, p) = converter_on(401.0, 0.03, 0.2, 14.2e3, &arrester);
    c.push(resistor(["s", "f"], 3.99e-3));
    c.push(named("D1", diode(["f", "dc"], 6.19e-3, 1.88e5)));
    c.push(named("D2", diode(["dc", "g"], 6.61e-4, 1.3e6)));
    c.push(named("R2", resistor(["g", "h"], 0.419)));
    c.push(named("E2", dc_source("h", 431.0)));
    let (feed, blocked) = (1.0 / (3.99e-3 + 6.19e-3), 1.0 / (0.419 + 1.3e6));
    let g = feed + blocked + 4.3e-4 / 461.0;
    let volts = higher_voltage(g, 401.0 * feed + 431.0 * blocked, p);
    assert!((volts - 400.638).abs() < 1e-3, "{volts}");
    converter_starts_at(&c, volts);
}

#[test]
fn a_path_with_a_converter_begins_with_conducting_diodes() {
    // 221 kW from 796 V through a diode and, 200 A of them, from 841 V through a
    // limiter. With the diode blocking the converter is all that is left at its
    // node, a negative conductance: the two sides of a breakpoint of the limiter
    // point at each other, and the path never ends.
    let arrester = [[950.0, 0.0], [1000.0, 100.0]];
    let (mut c, p) = converter_on(796.0, 0.25, 0.4, 221e3, &arrester);
    c.push(resistor(["s", "f"], 2.89e-3));
    c.push(diode(["f", "dc"], 1.32e-4, 1.46e5));
    let limiter = [[2.46, 200.0], [84.4, 200.0], [107.0, 1100.0]];
    c.push(element("N", ["g", "dc"], &limiter));
    c.push(named("R2", resistor(["g", "h"], 8.68e-4)));
    c.push(named("E2", dc_source("h", 841.0)));
    let feed = 1.0 / (2.89e-3 + 1.32e-4);
    let volts = higher_voltage(feed, 796.0 * feed + 200.0, p);
    converter_starts_at(&c, volts);
}

#[test]
fn every_start_begins_from_the_same_states() {
    // Two converters of 30 kVA beside limiters and arresters: PV1 feeds the node
    // dc, PV2 takes 50 W at the node d2, which a blocking diode parts from it.
    // It starts only where the searches of the resistors go on with the ranges
    // that they found, and only from the states before the attempts that failed.
    let converter = |name: &str, node: &str, watts: f64| {
        json!({"type": "grid_following_converter", "name": name, "bus": "b1",
            "rated_power_mva": 0.03, "rated_voltage_kv": 0.2, "rated_frequency_hz": 50.0,
            "dc_voltage_kv": 0.4, "modulation_limit": 1.155, "dc_nodes": [node, "gnd"],
            "reference": {"type": "power", "active_power_mw": watts / 1e6}})
    };
    let limiter = [[43.2, 21.2], [1550.0, 21.2], [2510.0, 203.0]];
    let leaky = [[521.0, 3.28e-6], [570.0, 4.58e-5], [654.0, 2.29e-3]];
    let arrester = [
        [421.0, 0.0],
        [468.0, 6.29e-3],
        [497.0, 17.9],
        [552.0, 2660.0],
    ];
    let c = [
        json!({"type": "three_phase_source", "name": "G1", "bus": "b1",
            "line_voltage_rms_v": 200.0, "frequency_hz": 50.0}),
        converter("PV1", "dc", -1100.0),
        converter("PV2", "d2", 50.0),
        dc_source("s", 394.0),
        resistor(["s", "f"], 0.25),
        element("L2", ["f", "dc"], &[[1.0, 35.2], [19.8, 35.2]]),
        element("L1", ["dc", "gnd"], &limiter),
        element("A1", ["dc", "gnd"], &leaky),
        named("R2", resistor(["dc", "g"], 8.21e-4)),
        diode(["g", "d2"], 3.64e-4, 6.29e5),
        element("A2", ["d2", "gnd"], &arrester),
        into("d2", 0.5),
        named("C1", capacitor(["dc", "gnd"])),
        named("C2", capacitor(["d2", "gnd"])),
    ];
    // With the losses of the reactor: 0.005 pu of the square of the power.
    let takes = |watts: f64| watts + 0.005 * watts * watts / 30e3;
    for reversed in [false, true] {
        let mut c = c.to_vec();
        if reversed {
            c.reverse();
        }
        let mut m = model(1e-3, c, "dc");
        m["version"] = "0.24".into();
        m["outputs"] = json!([{"type": "node_voltage", "node": "dc"},
            {"type": "node_voltage", "node": "d2"}]);
        for method in ["2s-dirk", "trapezoidal"] {
            m["simulation"]["method"] = method.into();
            let r = run(&m);
            assert!(r.stats.warnings.is_empty(), "{:?}", r.stats.warnings);
            let (v, w) = (r.rows[0][r.col("V(dc)")], r.rows[0][r.col("V(d2)")]);
            assert!(43.2 < v && v < 394.0 && 468.0 < w && w < 497.0, "{v} {w}");
            // The direct currents into both nodes.
            let back = (w - v) / (6.29e5 + 8.21e-4);
            let feed = (394.0 - v) / (0.25 + 1.0 / 35.2);
            let dc = feed + back - takes(-1100.0) / v - 21.2 - 3.28e-6 / 521.0 * v;
            let steep = 6.29e-3 + (17.9 - 6.29e-3) / 29.0 * (w - 468.0);
            let d2 = 0.5 - back - takes(50.0) / w - steep;
            assert!(dc.abs() <= 1e-9 && d2.abs() <= 1e-9, "{method}: {dc} {d2}");
        }
    }
}

#[test]
fn a_converter_that_a_limiter_feeds_starts_without_a_diode() {
    // PV1 feeds 10 kW, less its losses, into the node dc, where one limiter takes
    // 40 A from 1 V on and another brings at most 10 A from 400 V. Above 380 V
    // that one brings less, and below it 10 A + p / v = 40 A.
    let (mut c, p) = converter_on(400.0, 0.03, 0.2, -1e4, &[[1.0, 40.0], [300.0, 40.0]]);
    c.push(resistor(["s", "f"], 0.01));
    c.push(element("N", ["f", "dc"], &[[20.0, 10.0], [200.0, 10.0]]));
    let volts = -p / 30.0;
    assert!((volts - 332.7778).abs() < 1e-4, "{volts}");
    converter_starts_at(&c, volts);
}

#[test]
fn a_solution_that_rounding_fixes_is_not_tried_again() {
    // 20 V through a diode, a small resistance and a dead band that carries 5 A
    // per V above 10 V: 20 V = i (1 mohm + r) + 10 V + i / 5. With the diode
    // blocking, as the iteration begins, and the dead band open, 1 Mohm alone
    // holds the nodes that `r` joins. Where a dependent source takes all but
    // 1e-7 of it away, that is beyond the limit of E208, which stops the run at
    // once; the attempts that begin with a conducting diode are for E206 alone.
    // A small `r` alone is none: the sum of the two equations holds the nodes
    // (#433).
    let circuit = |r: f64, taken: f64| {
        let mut c = vec![
            dc_source("s", 20.0),
            diode(["s", "a"], 1e-3, 1e6),
            resistor(["a", "n"], r),
            element("N", ["n", "gnd"], &DEAD),
        ];
        if taken != 0.0 {
            c.push(
                json!({"type": "vccs", "name": "G", "control": ["a", "gnd"], "output": ["a", "gnd"],
                "transconductance_s": -1e-6 * taken}),
            );
        }
        model(1e-3, c, "n")
    };
    for r in [1e-3, 1e-9] {
        let (v, drift) = start(&run(&circuit(r, 0.0)));
        let volts = 10.0 + 0.2 * 10.0 / (1e-3 + r + 0.2);
        assert!((v - volts).abs() <= 1e-9 * volts, "{r}: {v} {volts}");
        assert!(drift <= 1e-9 * volts, "{r}: {drift}");
    }
    let error = (try_run(&circuit(1e-3, 1.0 - 1e-7)).err()).expect("the run stops");
    assert_eq!(error.to_diagnostic().code, "E208");
}
