//! How far a solution may lie outside the segment of a piecewise-linear
//! element (#364).

mod common;

use common::run_model;
use serde_json::{json, Value};

fn model(method: &str, solver: &str, initialization: &str, components: Value) -> Value {
    let mut outputs = Vec::new();
    for node in ["a", "b"] {
        if components.to_string().contains(&format!("\"{node}\"")) {
            outputs.push(json!({"type": "node_voltage", "node": node}));
        }
    }
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {
            "time_step_s": 1e-5, "end_time_s": 1e-3, "method": method,
            "linear_solver": solver, "initialization": initialization
        },
        "components": components,
        "outputs": outputs
    })
}

fn source(volt: f64) -> Value {
    json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
           "waveform": {"type": "dc", "value": volt}})
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohm})
}

/// -90 V behind 1 Mohm on a kink of 1 kS above 0 V and 0.1 uS below: the
/// divider gives -90/1.1 V. The segment of 1 kS holds the node at -9e-8 V,
/// which is within 1e-12 of the end of a table that ends at 100 kV.
#[test]
fn the_end_of_a_long_table_does_not_widen_the_bounds_at_a_kink() {
    for end in [1e3, 1e5] {
        for method in ["2s-dirk", "trapezoidal"] {
            for solver in ["dense", "sparse"] {
                for initialization in ["none", "steady_state"] {
                    let mut components = json!([
                        source(-90.0), resistor("R", "s", "a", 1e6),
                        {"type": "nonlinear_resistor", "name": "D", "nodes": ["a", "gnd"],
                         "characteristic": {"type": "table", "symmetric": false,
                            "voltage_v": [-end, 0.0, end],
                            "current_a": [-end * 1e-7, 0.0, end * 1e3]}}
                    ]);
                    if initialization == "steady_state" {
                        // It keeps the voltage of the dc solution.
                        let held = json!({"type": "capacitor", "name": "C", "nodes": ["a", "gnd"],
                            "capacitance_f": 1e-6});
                        components.as_array_mut().unwrap().push(held);
                    }
                    let r = run_model(&model(method, solver, initialization, components));
                    for row in &r.rows {
                        let v = row[r.col("V(a)")];
                        assert!(
                            (v + 90.0 / 1.1).abs() <= 1e-9,
                            "{end} V, {method}, {solver}, {initialization}: {v} V"
                        );
                    }
                }
            }
        }
    }
}

/// The same of the flux linkage: an inductor of 1 mH above 1 Wb and 10 MH
/// below, driven down from 1 Wb through 1 Mohm. The voltage is
/// -90 V exp(-t/10 s).
#[test]
fn the_end_of_a_long_table_does_not_hold_a_flux_linkage_at_a_kink() {
    let end = 1e5;
    for solver in ["dense", "sparse"] {
        let r = run_model(&model(
            "2s-dirk",
            solver,
            "none",
            json!([
                source(-89.9), resistor("R", "s", "a", 1e6),
                {"type": "nonlinear_inductor", "name": "D", "nodes": ["a", "gnd"],
                 "flux_linkage_wb": [1.0, end], "current_a": [1e-7, 1e-7 + (end - 1.0) * 1e3],
                 "initial_flux_linkage_wb": 1.0 + 1e-9}
            ]),
        ));
        for (t, row) in r.t.iter().zip(&r.rows).skip(1) {
            let (v, exact) = (row[r.col("V(a)")], -90.0 * (-0.1 * t).exp());
            assert!(
                (v - exact).abs() <= 1e-6,
                "{solver}, {t} s: {v} V for {exact} V"
            );
        }
    }
}

/// An arrester with a series gap that has sparked over, at the kink of its table: 10 nS up to
/// 10 V and 1 kS above, behind 1 Mohm. Above 10.1 V of the source it holds 10 V, and below the
/// divider gives E / 1.01.
#[test]
fn the_end_of_a_long_table_does_not_hold_a_gapped_arrester_at_its_kink() {
    let end = 1e5;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let r = run_model(&model(
                method,
                solver,
                "none",
                json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                     "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 500.0}},
                    resistor("R", "s", "a", 1e6),
                    {"type": "nonlinear_resistor", "name": "D", "nodes": ["a", "gnd"],
                     "sparkover_voltage_v": 50.0,
                     "characteristic": {"type": "table", "symmetric": true,
                        "voltage_v": [10.0, end], "current_a": [1e-7, 1e-7 + (end - 10.0) * 1e3]}}
                ]),
            ));
            let mut below = 0;
            for (t, row) in r.t.iter().zip(&r.rows) {
                let e = 100.0 * (1e3 * std::f64::consts::PI * t).sin();
                if *t < 0.5e-3 || *t > 0.995e-3 {
                    continue;
                }
                let (v, exact) = (row[r.col("V(a)")], (e / 1.01).min(10.0));
                assert!(
                    (v - exact).abs() <= 1e-6,
                    "{method}, {solver}, {t} s: {v} V for {exact} V"
                );
                below += usize::from(e < 10.1);
            }
            assert!(below >= 2, "{below} rows below the kink");
        }
    }
}

/// Three kinks that go around for ever when each looks for its own segment
/// (`segments_together.rs`), with sources of some uV and tables that end at 100 kV. All lines go
/// through the origin, so the solution is that of the circuit there times 1e-7: at most 2e-8 V,
/// where the bound of the table is 1e-7 V. The steps take the common search, and the dc solution,
/// which the capacitors keep, follows a path.
#[test]
fn the_end_of_a_long_table_does_not_end_a_search_at_wrong_segments() {
    let (rg, e) = ([5.0, 10.0, 20.0], [-100.0, 35.0, -30.0]);
    let loops = [(20.0, [4.0, -2.0, 0.2]), (1.0, [-10.0, 1.0, -5.0])];
    let mut c = Vec::new();
    for k in 0..3 {
        let (s, n) = (format!("s{k}"), format!("n{k}"));
        c.push(
            json!({"type": "voltage_source", "name": format!("E{k}"), "nodes": [s, "gnd"],
            "waveform": {"type": "dc", "value": e[k] * 1e-7}}),
        );
        c.push(resistor(&format!("Rg{k}"), &s, &n, rg[k]));
        c.push(
            json!({"type": "nonlinear_resistor", "name": format!("D{k}"), "nodes": [n, "gnd"],
            "characteristic": {"type": "table", "voltage_v": [-1e5, 0.0, 1e5],
                "current_a": [-1e-2, 0.0, 1e8]}}),
        );
    }
    for (j, (r, w)) in loops.iter().enumerate() {
        let mut last = "gnd".to_string();
        for (k, w) in w.iter().enumerate() {
            let next = format!("t{j}_{k}");
            c.push(
                json!({"type": "vcvs", "name": format!("T{j}_{k}"), "gain_v_per_v": w,
                "control": [format!("n{k}"), "gnd"], "output": [next, last]}),
            );
            last = next;
        }
        for (k, w) in w.iter().enumerate() {
            let next = format!("x{j}_{k}");
            c.push(
                json!({"type": "cccs", "name": format!("F{j}_{k}"), "sense": [last, next],
                "output": [format!("n{k}"), "gnd"], "gain_a_per_a": w}),
            );
            last = next;
        }
        c.push(resistor(&format!("RL{j}"), &last, "gnd", *r));
    }
    let expected = [
        ("V(n0)", -2.020365925052e-08),
        ("V(n1)", 1.439149349999e-10),
        ("V(n2)", 8.406535101340e-10),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for initialization in ["none", "steady_state"] {
                let mut c = c.clone();
                if initialization == "steady_state" {
                    for k in 0..3 {
                        c.push(json!({"type": "capacitor", "name": format!("C{k}"),
                            "nodes": [format!("n{k}"), "gnd"], "capacitance_f": 1.0}));
                    }
                }
                let mut m = model(method, solver, initialization, json!(c));
                m.as_object_mut().unwrap().remove("outputs");
                m["simulation"]["end_time_s"] = json!(1e-4);
                let r = run_model(&m);
                for (name, exact) in expected {
                    for row in &r.rows {
                        let v = row[r.col(name)];
                        assert!(
                            (v - exact).abs() <= 1e-9 * exact.abs(),
                            "{method}, {solver}, {initialization}: {name} = {v} for {exact}"
                        );
                    }
                }
            }
        }
    }
}
