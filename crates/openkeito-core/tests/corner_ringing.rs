//! The trapezoidal rule after a corner of a source waveform (#325): a branch
//! whose time constant is far shorter than the step, and a quantity that the
//! circuit fixes, must not go on alternating; what the rule already solved
//! well stays as good. The expected values are closed forms.

mod common;

use common::{run_model, run_sim, run_whole_switching, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

const SWITCHINGS: [&str; 2] = ["interpolated", "grid"];

fn model(h: f64, end: f64, components: Vec<Value>, outputs: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": "trapezoidal"},
        "components": components, "outputs": outputs})
}

fn run_with(model: &Value, switching: &str) -> Run {
    let mut model = model.clone();
    model["simulation"]["switching"] = json!(switching);
    run_model(&model)
}

fn source(name: &str, node: &str, waveform: Value) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"], "waveform": waveform})
}

fn table(times: &[f64], values: &[f64]) -> Value {
    json!({"type": "table", "times_s": times, "values": values})
}

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

fn capacitor(name: &str, a: &str, b: &str, c: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": c})
}

fn current(name: &str) -> Value {
    json!({"type": "branch_current", "component": name})
}

fn column(r: &Run, name: &str) -> Vec<f64> {
    let k = r.col(name);
    r.rows.iter().map(|row| row[k]).collect()
}

/// The circuit of #325: 1 mohm into 0.1 uF beside 10 ohm.
fn stiff(h: f64, waveform: Value) -> Value {
    model(
        h,
        4e-4,
        vec![
            source("E1", "a", waveform),
            resistor("RS", "a", "k", 1e-3),
            resistor("R1", "k", "gnd", 10.0),
            capacitor("C1", "k", "gnd", 1e-7),
        ],
        vec![current("RS")],
    )
}

#[test]
fn the_current_of_a_stiff_branch_settles_after_the_last_corner() {
    // The source ends at 40 V: 40 V / 10.001 ohm from then on.
    let waveforms = [
        // Within a step (the circuit of #325), on grid points, a ramp that
        // starts at t = 0, and pulses.
        (table(&[0.0, 203e-6, 207e-6], &[0.0, 0.0, 40.0]), 207e-6),
        (table(&[0.0, 200e-6, 210e-6], &[0.0, 0.0, 40.0]), 210e-6),
        (
            json!({"type": "ramp", "peak": 40.0, "front_time_s": 1.3e-5, "start_time_s": 0.0}),
            1.3e-5,
        ),
        (
            table(
                &[0.0, 203e-6, 204e-6, 252e-6, 253e-6, 303e-6, 304e-6],
                &[0.0, 0.0, 80.0, 80.0, 20.0, 20.0, 40.0],
            ),
            304e-6,
        ),
    ];
    let exact = 40.0 / 10.001;
    for (waveform, last) in waveforms {
        for h in [1e-5, 5e-6, 2e-6, 1e-6] {
            for switching in SWITCHINGS {
                let out = run_with(&stiff(h, waveform.clone()), switching);
                let i = column(&out, "I(RS)");
                for (t, i) in out.t.iter().zip(&i) {
                    if *t > last + 2.01 * h {
                        let error = (i - exact).abs();
                        assert!(error < 0.02, "{switching} h {h} at {t}: {i} ({waveform})");
                    }
                }
            }
        }
    }
}

#[test]
fn a_capacitor_across_a_smooth_source_keeps_its_current_beside_a_corner() {
    // The current of C2 is C dE/dt of a sine; the corner is that of another
    // source of the circuit. A step after the corner whose last derivative is
    // of first order (half steps, 2S-DIRK) leaves an alternation of 0.25 to
    // 0.35 omega h (0.8 to 1.1 %) here up to the end.
    let (h, w) = (1e-5, 2.0 * std::f64::consts::PI * 500.0);
    let sine = json!({"type": "sine", "amplitude": 100.0, "frequency_hz": 500.0,
        "phase_deg": 90.0, "offset": 0.0});
    let circuit = model(
        h,
        2e-3,
        vec![
            source(
                "E1",
                "a",
                table(&[0.0, 5.03e-4, 6.21e-4], &[0.0, 0.0, 40.0]),
            ),
            source("E2", "b", sine),
            resistor("R1", "a", "b", 10.0),
            capacitor("C2", "b", "gnd", 1e-6),
        ],
        vec![current("C2")],
    );
    let peak = 1e-6 * w * 100.0;
    for switching in SWITCHINGS {
        let out = run_with(&circuit, switching);
        for (t, i) in out.t.iter().zip(column(&out, "I(C2)")).skip(80) {
            let error = (i + peak * (w * t).sin()).abs() / peak;
            assert!(error < 2e-3, "{switching} at {t}: {error}");
        }
    }
}

/// The largest error of the voltage of an R-C circuit (time constant tau)
/// behind a ramp of slope 1/s that starts at `start` and goes on, over the rows.
fn slow_error(h: f64, start: f64, switching: &str) -> f64 {
    let (tau, end) = (3e-4, 2e-3);
    let circuit = model(
        h,
        end,
        vec![
            source(
                "E1",
                "a",
                table(&[0.0, start, start + 1.0], &[0.0, 0.0, 1.0]),
            ),
            resistor("R1", "a", "k", 300.0),
            capacitor("C1", "k", "gnd", 1e-6),
        ],
        vec![json!({"type": "node_voltage", "node": "k"})],
    );
    let out = run_with(&circuit, switching);
    let v = column(&out, "V(k)");
    let exact = |t: f64| {
        let x = (t - start).max(0.0);
        x - tau * (1.0 - (-x / tau).exp())
    };
    out.t
        .iter()
        .zip(&v)
        .map(|(t, v)| (v - exact(*t)).abs())
        .fold(0.0, f64::max)
        / tau
}

#[test]
fn a_slow_circuit_stays_of_second_order_and_loses_nothing_at_a_corner() {
    // The trapezoidal rule alone leaves at most (h / tau)^2 / 12 of tau e^-1
    // here; two half steps after the corner would add (h / tau)^2 / 4.
    for start in [2e-4, 2.13e-4] {
        let [a, b] = [2e-5, 1e-5].map(|h| slow_error(h, start, "interpolated"));
        assert!((3.5..4.6).contains(&(a / b)), "{start}: {a} {b}");
        assert!(a < (2e-5_f64 / 3e-4).powi(2) / 12.0 * 0.5, "{start}: {a}");
    }
}

#[test]
fn a_diode_keeps_conducting_after_a_corner() {
    // The voltage turns positive on a ramp and then stays: the diode carries
    // v / (Rs + RL). An alternation after the corner would be a current zero
    // that is not there.
    let circuit = model(
        1e-5,
        5e-4,
        vec![
            source(
                "E1",
                "a",
                table(
                    &[0.0, 2.031e-4, 2.049e-4, 2.062e-4],
                    &[-40.0, -40.0, 60.0, 90.0],
                ),
            ),
            json!({"type": "diode", "name": "D1", "nodes": ["a", "k"]}),
            resistor("RL", "k", "gnd", 10.0),
            capacitor("CP", "k", "gnd", 1e-8),
        ],
        vec![current("D1")],
    );
    for switching in SWITCHINGS {
        let out = run_with(&circuit, switching);
        let i = column(&out, "I(D1)");
        for i in &i[i.len() - 10..] {
            assert!((i - 9.0).abs() < 0.01, "{switching}: {i}");
        }
    }
}

#[test]
fn the_parts_and_the_whole_circuit_follow_the_same_corners() {
    // Two circuits joined by a line, a corner in each: solved part by part
    // and with the switching over the whole circuit.
    let line = json!({"type": "bergeron_line", "name": "LX", "nodes": [["k"], ["m"]],
        "length_km": 20.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
        "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}});
    let circuit = model(
        1e-5,
        1e-3,
        vec![
            source(
                "E1",
                "a",
                table(&[0.0, 2.03e-4, 2.07e-4], &[0.0, 0.0, 40.0]),
            ),
            resistor("RS", "a", "k", 1.0),
            capacitor("C1", "k", "gnd", 1e-9),
            line,
            source("E2", "b", table(&[0.0, 5.0e-4, 5.5e-4], &[0.0, 0.0, 20.0])),
            resistor("R2", "b", "m", 1.0),
            capacitor("C2", "m", "gnd", 1e-9),
        ],
        vec![current("RS"), current("R2")],
    );
    for switching in SWITCHINGS {
        let mut circuit = circuit.clone();
        circuit["simulation"]["switching"] = json!(switching);
        circuit["simulation"]["partitioning"] = json!("every_line");
        let loaded = openkeito_model::load_str(&circuit.to_string()).expect("model is valid");
        let threads = |n: usize| {
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(n);
            run_sim(sim, 1e-5)
        };
        let parts = threads(1);
        assert!(parts.stats.parts > 1, "the circuit is divided");
        for n in [2, 4] {
            assert_eq!(threads(n).rows, parts.rows, "{switching}, {n} threads");
        }
        let whole = run_whole_switching(&circuit);
        for (a, b) in parts.rows.iter().zip(&whole.rows) {
            for (a, b) in a.iter().zip(b) {
                assert!((a - b).abs() < 0.03, "{switching}: {a} {b}");
            }
        }
    }
}

#[test]
fn a_circuit_divided_at_its_lines_takes_the_steps_of_the_whole_one() {
    // Two lines in a row, and at each end a branch whose time constant is far
    // shorter than the step. With switching at grid points only the kind of a
    // step could tell the divided circuit from the whole one, so the rows are
    // the same up to rounding. Where a part followed the corners of its own
    // sources only, the currents were up to 0.1 of their peaks apart.
    let line = |name: &str, a: &str, b: &str, km: f64| {
        json!({"type": "bergeron_line", "name": name, "nodes": [[a], [b]],
            "length_km": km, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}})
    };
    let mut circuit = model(
        1e-5,
        1.5e-3,
        vec![
            source(
                "E1",
                "s",
                table(&[0.0, 2.03e-4, 2.14e-4, 3.3e-4], &[0.0, 0.0, 80.0, -30.0]),
            ),
            resistor("RS", "s", "a", 20.0),
            capacitor("CA", "a", "gnd", 1e-8),
            line("L1", "a", "b", 23.0),
            resistor("RB", "b", "gnd", 900.0),
            resistor("Q1", "b", "c", 5.0),
            capacitor("C1", "c", "gnd", 2e-9),
            line("L2", "b", "e", 37.0),
            resistor("RE", "e", "gnd", 150.0),
            resistor("Q2", "e", "f", 5.0),
            capacitor("C2", "f", "gnd", 2e-9),
        ],
        ["CA", "C1", "C2", "RB", "RE"].map(current).to_vec(),
    );
    let mut solve = |partitioning: &str| {
        circuit["simulation"]["partitioning"] = json!(partitioning);
        run_with(&circuit, "grid")
    };
    let (whole, divided) = (solve("off"), solve("every_line"));
    assert_eq!((whole.stats.parts, divided.stats.parts), (1, 3));
    for name in ["I(CA)", "I(C1)", "I(C2)", "I(RB)", "I(RE)"] {
        let [a, b] = [&whole, &divided].map(|r| column(r, name));
        let peak = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        let apart = a.iter().zip(&b).map(|(a, b)| (a - b).abs());
        let apart = apart.fold(0.0, f64::max) / peak;
        println!("{name}: {apart:e}");
        assert!(apart < 1e-9, "{name}: {apart:e} of the peak");
    }
}

/// A branch far faster than the step at each end of two artificial lines of
/// one step in a row, with the source `waveform` at the end `s`; with
/// `far` the source lies beyond an ordinary line of 6.3 steps.
fn beside_artificial_lines(waveform: Value, far: bool) -> Vec<Value> {
    let tie = |name: &str, a: &str, b: &str| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": 2e-3,
            "artificial_line": true})
    };
    let mut components = vec![
        source("E1", "s", waveform),
        resistor("RS", "s", if far { "n" } else { "a" }, 20.0),
        resistor("Q1", "a", "a1", 1.0),
        capacitor("C1", "a1", "gnd", 1e-8),
        tie("T1", "a", "b"),
        resistor("RB", "b", "gnd", 300.0),
        tie("T2", "b", "c"),
        resistor("RC", "c", "gnd", 100.0),
        resistor("Q2", "c", "c1", 1.0),
        capacitor("C2", "c1", "gnd", 1e-8),
    ];
    if far {
        components.push(
            json!({"type": "bergeron_line", "name": "L1", "nodes": [["n"], ["a"]],
            "length_km": 20.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        );
    }
    components
}

#[test]
fn a_circuit_with_an_artificial_line_keeps_its_steps_with_switching_at_grid_points() {
    // The solves tell the steps: three stages take more than one. A constant
    // source has no corner and starts from the same 0 V. The whole circuit
    // follows no corner, also beyond an ordinary line, and however it is divided
    // and in any number of threads.
    // With interpolated switching it does; the corners lie on grid points there,
    // where they divide no step.
    let constant = json!({"type": "dc", "value": 0.0});
    for far in [false, true] {
        for (switching, times) in [
            ("grid", [0.0, 2.03e-4, 2.14e-4, 3.3e-4]),
            ("interpolated", [0.0, 2.0e-4, 2.1e-4, 3.3e-4]),
        ] {
            let corners = table(&times, &[0.0, 0.0, 80.0, -30.0]);
            let solve = |waveform: &Value, partitioning: &str, threads: usize| {
                let mut circuit = model(
                    1e-5,
                    1e-3,
                    beside_artificial_lines(waveform.clone(), far),
                    ["RS", "C1", "C2", "RB", "RC"].map(current).to_vec(),
                );
                circuit["simulation"]["switching"] = json!(switching);
                circuit["simulation"]["partitioning"] = json!(partitioning);
                let loaded =
                    openkeito_model::load_str(&circuit.to_string()).expect("model is valid");
                let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
                sim.use_threads(threads);
                run_sim(sim, 1e-5)
            };
            let whole = solve(&corners, "off", 1);
            assert_eq!(whole.stats.parts, 1);
            let peak = whole
                .rows
                .iter()
                .flatten()
                .fold(0.0_f64, |m, x| m.max(x.abs()));
            for partitioning in ["off", "auto", "every_line"] {
                let one = solve(&corners, partitioning, 1);
                let regular = solve(&constant, partitioning, 1).stats.solves;
                let case = format!("{switching}, {partitioning}, far {far}");
                if switching == "grid" {
                    assert_eq!(one.stats.solves, regular, "{case}");
                    for (a, b) in one.rows.iter().flatten().zip(whole.rows.iter().flatten()) {
                        assert!((a - b).abs() < 1e-9 * peak, "{case}: {a} {b}");
                    }
                } else {
                    assert!(one.stats.solves > regular, "{case}");
                }
                for threads in [2, 4] {
                    let more = solve(&corners, partitioning, threads);
                    assert_eq!(more.rows, one.rows, "{case}, {threads} threads");
                }
            }
        }
    }
}

/// `beside_artificial_lines` with every artificial line written as a
/// `bergeron_line` of the same surge impedance (L / h = 200 ohm) and a travel
/// time of `steps` steps of 10 us, at 2.5e5 km/s.
fn beside_ordinary_lines(waveform: Value, steps: f64) -> Vec<Value> {
    let mut components = beside_artificial_lines(waveform, false);
    for c in &mut components {
        if c.get("artificial_line").is_some() {
            *c = json!({"type": "bergeron_line", "name": c["name"],
                "nodes": [[c["nodes"][0]], [c["nodes"][1]]], "length_km": 2.5 * steps,
                "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[200.0 / 2.5e5]],
                "capacitance_f_per_km": [[1.0 / (200.0 * 2.5e5)]]}});
        }
    }
    components
}

/// The run of `components` at 10 us, divided as `partitioning` says.
fn divided(components: Vec<Value>, switching: &str, partitioning: &str) -> Run {
    let outputs = ["RS", "C1", "C2", "RB", "RC"].map(current).to_vec();
    let mut circuit = model(1e-5, 1e-3, components, outputs);
    circuit["simulation"]["partitioning"] = json!(partitioning);
    run_with(&circuit, switching)
}

#[test]
fn an_ordinary_line_of_one_step_counts_as_an_artificial_line() {
    // The same line written in two ways: the same steps, and the same rows up to
    // rounding. A quotient of travel time and step that is one to rounding
    // (within 1e-9) is one step.
    let corners = table(&[0.0, 2.0e-4, 2.1e-4, 3.3e-4], &[0.0, 0.0, 80.0, -30.0]);
    let constant = json!({"type": "dc", "value": 0.0});
    for switching in SWITCHINGS {
        for partitioning in ["off", "auto", "every_line"] {
            let artificial = divided(
                beside_artificial_lines(corners.clone(), false),
                switching,
                partitioning,
            );
            let peak = artificial.rows.iter().flatten();
            let peak = peak.fold(0.0_f64, |m, x| m.max(x.abs()));
            for steps in [1.0, 1.0 - 5e-10, 1.0 + 5e-10] {
                let solve = |waveform: &Value| {
                    let lines = beside_ordinary_lines(waveform.clone(), steps);
                    divided(lines, switching, partitioning)
                };
                let case = format!("{switching}, {partitioning}, {steps} steps");
                let (line, regular) = (solve(&corners), solve(&constant));
                assert_eq!(
                    line.stats.solves > regular.stats.solves,
                    switching == "interpolated",
                    "{case}"
                );
                let pairs = line.rows.iter().flatten();
                for (a, b) in pairs.zip(artificial.rows.iter().flatten()) {
                    assert!((a - b).abs() < 1e-9 * peak, "{case}: {a} {b}");
                }
            }
        }
    }
}

#[test]
fn a_line_a_little_longer_than_one_step_takes_the_steps_after_a_corner() {
    // The corners lie on grid points: only the three stages add solves.
    let corners = table(&[0.0, 2.0e-4, 2.1e-4, 3.3e-4], &[0.0, 0.0, 80.0, -30.0]);
    let constant = json!({"type": "dc", "value": 0.0});
    for steps in [1.0 + 1e-6, 1.02] {
        for switching in SWITCHINGS {
            for partitioning in ["off", "auto", "every_line"] {
                let [with, without] = [&corners, &constant].map(|waveform| {
                    let lines = beside_ordinary_lines(waveform.clone(), steps);
                    divided(lines, switching, partitioning).stats.solves
                });
                assert!(
                    with > without,
                    "{switching}, {partitioning}, {steps} steps: {with} {without}"
                );
            }
        }
    }
}

#[test]
fn an_artificial_line_leaves_the_steps_of_a_circuit_apart_from_it() {
    // The circuit of #325 beside one with artificial lines, joined by nothing.
    // Its own corners still give it the three stages (40 V / 10.001 ohm), and
    // those of the other one do not.
    let corner = table(&[0.0, 203e-6, 207e-6], &[0.0, 0.0, 40.0]);
    let sine = json!({"type": "sine", "amplitude": 40.0, "frequency_hz": 500.0,
        "phase_deg": 90.0, "offset": 0.0});
    let constant = json!({"type": "dc", "value": 0.0});
    let solve = |own: &Value, other: &Value, partitioning: &str| {
        let mut circuit = stiff(1e-5, own.clone());
        let components = circuit["components"].as_array_mut().expect("components");
        for mut c in beside_artificial_lines(other.clone(), false) {
            // Names and nodes of their own.
            c["name"] = json!(format!("X{}", c["name"].as_str().expect("a name")));
            for node in c["nodes"].as_array_mut().expect("nodes") {
                if node != "gnd" {
                    *node = json!(format!("x{}", node.as_str().expect("a node")));
                }
            }
            components.push(c);
        }
        circuit["simulation"]["partitioning"] = json!(partitioning);
        run_with(&circuit, "grid")
    };
    for partitioning in ["off", "auto", "every_line"] {
        let out = solve(&corner, &constant, partitioning);
        for (t, i) in out.t.iter().zip(column(&out, "I(RS)")) {
            let exact = 40.0 / 10.001;
            assert!(
                *t < 228e-6 || (i - exact).abs() < 0.02,
                "{partitioning} at {t}: {i}"
            );
        }
        let [quiet, beside] = [&constant, &corner].map(|other| solve(&sine, other, partitioning));
        assert_eq!(beside.stats.solves, quiet.stats.solves, "{partitioning}");
        assert_eq!(beside.rows, quiet.rows, "{partitioning}");
    }
}

#[test]
fn threads_and_chunks_of_steps_take_the_same_steps_after_a_corner() {
    // Once both ends of the line have seen many actions, and most steps have
    // one, several steps are solved per hand-over to the threads. The corner
    // is moved over them, so that the steps after it end such a chunk in some
    // of the runs: the rows and the counts are those of one thread.
    // A travel time below two steps leaves one step per hand-over.
    let line = |km: f64| {
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["k"], ["m"]],
        "length_km": km, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
        "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}})
    };
    for (place, km) in (0..14)
        .map(|k| (k / 2, [20.0, 4.0][k % 2]))
        .chain((7..14).map(|k| (k, 20.0)))
    {
        let start = 2.003e-3 + 1e-5 * place as f64;
        for switching in SWITCHINGS {
            let mut circuit = model(
                1e-5,
                3e-3,
                vec![
                    source(
                        "E1",
                        "a",
                        table(&[0.0, start, start + 4e-6], &[0.0, 0.0, 40.0]),
                    ),
                    resistor("RS", "a", "k", 1.0),
                    capacitor("C1", "k", "gnd", 1e-6),
                    line(km),
                    json!({"type": "controlled_switch", "name": "S1", "nodes": ["k", "d"],
                        "gate": "g"}),
                    resistor("RD", "d", "gnd", 100.0),
                    json!({"type": "controlled_switch", "name": "S2", "nodes": ["m", "e"],
                        "gate": "g"}),
                    resistor("R2", "e", "gnd", 100.0),
                ],
                vec![current("RS"), current("R2")],
            );
            circuit["controls"] = json!([
                {"type": "triangle_wave", "name": "tri", "frequency_hz": 29e3},
                {"type": "constant", "name": "half", "value": 0.51},
                {"type": "comparator", "name": "g", "inputs": ["tri", "half"]}
            ]);
            circuit["simulation"]["switching"] = json!(switching);
            circuit["simulation"]["partitioning"] = json!("every_line");
            let loaded = openkeito_model::load_str(&circuit.to_string()).expect("model is valid");
            let threads = |n: usize| {
                let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
                sim.use_threads(n);
                let r = run_sim(sim, 1e-5);
                let s = &r.stats;
                let counts = [
                    s.steps_solved_by_parts,
                    s.steps_with_actions,
                    s.factorizations,
                    s.solves,
                    s.split_steps,
                ];
                (r.rows, counts)
            };
            let one = threads(1);
            assert_eq!(threads(2), one, "{switching}, {km} km, corner at {start}");
        }
    }
}

/// 5 A in 10 ohm and L = 10 ohm tau through a diode, then from a grid point on a
/// ramp of the source from 50 V to `low` over `front` steps: the zero of the
/// current, in steps after the corner, and how much later the diode opens. With
/// x the time after the corner in steps the current is
/// 5 A + s / R (x - tau (1 - e^(-x / tau))), whose zero is found by halving.
fn opening_after_a_corner(tau: f64, low: f64, front: f64, divided: bool) -> (f64, f64) {
    let h = 1e-5;
    let s = (low - 50.0) / front / 10.0;
    let current_at = |x: f64| 5.0 + s * (x - tau * (1.0 - (-x / tau).exp()));
    let (mut lo, mut hi) = (0.0, front);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if current_at(mid) > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let mut components = vec![
        source(
            "E1",
            "a",
            table(&[0.0, 20.0 * h, (20.0 + front) * h], &[50.0, 50.0, low]),
        ),
        json!({"type": "diode", "name": "D1", "nodes": ["a", "k"]}),
        json!({"type": "inductor", "name": "L1", "nodes": ["k", "m"],
            "inductance_h": 10.0 * tau * h}),
        resistor("RL", "m", "gnd", 10.0),
    ];
    if divided {
        components.extend(idle(json!({"type": "dc", "value": 1.0})));
    }
    let mut circuit = model(h, 40.0 * h, components, vec![current("D1")]);
    circuit["simulation"]["partitioning"] = json!("every_line");
    let out = run_with(&circuit, "interpolated");
    assert_eq!(out.stats.parts > 1, divided);
    let mut opened = out.stats.events.iter().filter(|e| e.action == "open");
    let at = opened.next().expect("the diode opens").time_s / h;
    (lo, at - 20.0 - lo)
}

#[test]
fn a_diode_opens_at_the_zero_of_its_current_after_the_second_stage_after_a_corner() {
    // The step after the corner has stages at 0.186, 0.543 and 1. Without the
    // solution at the second the opening came 0.06 of a step early.
    for tau in [0.3, 0.5] {
        for divided in [false, true] {
            let (zero, error) = opening_after_a_corner(tau, -150.0, 1.5, divided);
            assert!((0.55..1.0).contains(&zero), "{zero}");
            assert!(
                error.abs() < 0.02,
                "tau {tau}, divided {divided}: {error} of a step"
            );
        }
    }
}

#[test]
fn a_diode_opens_at_the_zero_of_its_current_between_the_first_two_stages_after_a_corner() {
    // The zero is placed on the line between the solutions at 0.186 and 0.543,
    // 0.017 to 0.021 of a step early here. Without the second it came 0.056 to
    // 0.075 early, with the regular stage of the trapezoidal rule 0.076 to 0.092.
    for tau in [0.2, 0.3] {
        for divided in [false, true] {
            let (zero, error) = opening_after_a_corner(tau, -150.0, 1.0, divided);
            assert!((0.19..0.54).contains(&zero), "{zero}");
            assert!(
                error.abs() < 0.025,
                "tau {tau}, divided {divided}: {error} of a step"
            );
        }
    }
}

/// A circuit of its own with a line, which divides the run.
fn idle(waveform: Value) -> Vec<Value> {
    vec![
        source("EX", "x0", waveform),
        resistor("RY", "x0", "x1", 1.0),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]],
            "length_km": 20.0, "per_km": {"type": "matrix",
                "resistance_ohm_per_km": [[0.0]], "inductance_h_per_km": [[1e-3]],
                "capacitance_f_per_km": [[1e-8]]}}),
        resistor("RX", "x2", "gnd", 300.0),
    ]
}

#[test]
fn a_part_follows_its_own_corners_as_the_circuit_alone_does() {
    // The same circuit alone and beside another one, with corners at other
    // times, from which only the division into parts comes: the same rows to
    // the last bit. A switch closes in the step of a corner, before it, with
    // it (within a step and on a grid point) and after it, so that an action
    // and a corner meet at the start of a part.
    let h = 1e-5;
    for close in [20.1, 20.3, 20.7, 21.0, 30.0, 30.0001] {
        for switching in SWITCHINGS {
            let circuit = |beside: Option<Value>| {
                let mut components = vec![
                    source(
                        "E1",
                        "a",
                        table(
                            &[0.0, 20.3 * h, 21.4 * h, 30.0 * h, 33.0 * h],
                            &[10.0, 10.0, 60.0, 60.0, 20.0],
                        ),
                    ),
                    resistor("RS", "a", "k", 1.0),
                    capacitor("C1", "k", "gnd", 1e-6),
                    json!({"type": "switch", "name": "S1", "nodes": ["k", "m"],
                        "close_time_s": close * h}),
                    resistor("R1", "m", "n", 5.0),
                    capacitor("C2", "n", "gnd", 2e-6),
                ];
                components.extend(beside.into_iter().flat_map(idle));
                let mut m = model(
                    h,
                    60.0 * h,
                    components,
                    vec![current("RS"), current("C1"), current("C2")],
                );
                m["simulation"]["partitioning"] = json!("every_line");
                run_with(&m, switching)
            };
            let alone = circuit(None);
            assert_eq!(alone.stats.parts, 1);
            let other = table(&[0.0, 10.4 * h, 12.0 * h, 41.0 * h], &[0.0, 0.0, 5.0, 1.0]);
            let beside = circuit(Some(other));
            assert!(beside.stats.parts > 1);
            assert_eq!(
                beside.rows, alone.rows,
                "{switching}, closes at step {close}"
            );
        }
    }
}
