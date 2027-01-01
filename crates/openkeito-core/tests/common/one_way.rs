//! Circuits in which an element lets a current or a charge pass one way only,
//! and how to run and compare them (`tests/overshoot.rs`).

use super::{run_model, Run};
use serde_json::{json, Value};

/// The time step of the circuits that name none.
pub const H: f64 = 1e-5;
pub const SWITCHINGS: [&str; 2] = ["grid", "interpolated"];

pub fn model(method: &str, h: f64, end: f64, components: Value, outputs: Value) -> Value {
    json!({
        "format": "openkeito-model", "version": "0.24", "name": "overshoot",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "none", "method": method},
        "components": components, "outputs": outputs,
    })
}

pub fn run(model: &Value, switching: &str) -> Run {
    let mut model = model.clone();
    model["simulation"]["switching"] = json!(switching);
    run_model(&model)
}

/// i = 1e-7 S v below 0, 1000 S v above.
pub fn table_diode(a: &str, b: &str) -> Value {
    json!({"type": "nonlinear_resistor", "name": "D1", "nodes": [a, b], "characteristic":
        {"type": "table", "voltage_v": [-1.0, 0.0, 1.0], "current_a": [-1e-7, 0.0, 1000.0], "symmetric": false}})
}

pub fn diode(a: &str, b: &str) -> Value {
    json!({"type": "diode", "name": "D1", "nodes": [a, b], "off_resistance_ohm": 1e7})
}

/// 10 mH with 10 A whose switch opens at `open` beside `one_way` (from a to
/// b, against the current) and `beside` ohm.
pub fn cut(method: &str, open: f64, one_way: Value, beside: f64) -> Value {
    model(
        method,
        H,
        3e-4,
        json!([
            {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 0.01, "initial_current_a": 10.0},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": open,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
            {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 1.0},
            {"type": "resistor", "name": "RS", "nodes": ["a", "b"], "resistance_ohm": beside},
            one_way,
        ]),
        json!([{"type": "branch_current", "component": "L1"}]),
    )
}

/// The model beside a line that is not connected to it, solved as one circuit
/// and with a part of its own.
pub fn whole_and_in_a_part(m: &Value) -> [Value; 2] {
    let mut m = m.clone();
    let c = m["components"].as_array_mut().unwrap();
    c.push(
        json!({"type": "bergeron_line", "name": "WX", "buses": ["sx", "tx"], "length_km": 20.0, "per_km":
        {"type": "sequence", "r1_ohm_per_km": 0.03, "r0_ohm_per_km": 0.2, "l1_h_per_km": 9e-4, "l0_h_per_km": 3e-3,
         "c1_f_per_km": 1.25e-8, "c0_f_per_km": 6e-9}}),
    );
    for node in ["sx.a", "sx.b", "sx.c", "tx.a", "tx.b", "tx.c"] {
        c.push(
            json!({"type": "resistor", "name": format!("RX{node}").replace('.', ""), "nodes": [node, "gnd"],
                      "resistance_ohm": 50.0}),
        );
    }
    ["off", "every_line"].map(|p| {
        let mut m = m.clone();
        m["simulation"]["partitioning"] = json!(p);
        m
    })
}

/// The largest difference of every output from the run `fine`, `n` rows of
/// which make one, over the largest value there.
pub fn errors(run: &Run, fine: &Run, n: usize) -> Vec<f64> {
    (0..run.rows[0].len())
        .map(|k| {
            let top = fine.rows.iter().fold(0.0_f64, |m, r| m.max(r[k].abs()));
            let e = run.rows.iter().enumerate();
            e.fold(0.0_f64, |m, (i, r)| {
                m.max((r[k] - fine.rows[n * i][k]).abs())
            }) / top
        })
        .collect()
}

/// A source, a coil and a diode D1 into a large capacitor; at the zero of
/// D1, about `n` steps from the start, D2 lets `c3` take the coil over.
pub fn handover(source: f64, l: f64, i: f64, c2: f64, v2: f64, c3: f64, v3: f64) -> Vec<Value> {
    let c = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": source}},
        {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": l, "initial_current_a": i},
        {"type": "diode", "name": "D1", "nodes": ["a", "b"], "off_resistance_ohm": 1e6},
        {"type": "capacitor", "name": "C2", "nodes": ["b", "gnd"], "capacitance_f": c2, "initial_voltage_v": v2},
        {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1e6},
        {"type": "diode", "name": "D2", "nodes": ["q", "a"], "off_resistance_ohm": 1e6},
        {"type": "capacitor", "name": "C3", "nodes": ["q", "gnd"], "capacitance_f": c3, "initial_voltage_v": v3},
        {"type": "resistor", "name": "R3", "nodes": ["q", "gnd"], "resistance_ohm": 1e8},
    ]);
    c.as_array().unwrap().clone()
}
