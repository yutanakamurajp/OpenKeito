//! `moved_instants` of the summary (W276, #329): there when a part of a step
//! beside a switching command could not be solved as it is, absent otherwise.

use openkeito_cli::{load_text, run_texts};
use serde_json::{json, Value};

/// A switch closed from 0.03 of a step before a grid point to 0.03 after it,
/// before `r` ohm and 10 pF; with `island`, beside two coils joined by 1 nohm that
/// hang free from step 1.5 on, whose matrix is singular for so short a part.
fn summary(r: f64, island: bool) -> Value {
    let mut model = json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"method": "2s-dirk", "time_step_s": 1e-5, "end_time_s": 2e-4},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
             "waveform": {"type": "dc", "value": 100.0}},
            {"type": "resistor", "name": "RS", "nodes": ["s", "a"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "RL", "nodes": ["a", "gnd"], "resistance_ohm": 1e12},
            {"type": "switch", "name": "S", "nodes": ["a", "b"], "close_time_s": 59.7e-6,
             "open_time_s": 60.3e-6, "open_at_current_zero": false},
            {"type": "resistor", "name": "R", "nodes": ["b", "c"], "resistance_ohm": r},
            {"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": 1e-11},
        ],
        "outputs": [{"type": "node_voltage", "node": "c"}],
    });
    if island {
        let coil = |name: &str, a: &str, b: &str| {
            json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": 0.1,
                "initial_current_a": 0.0})
        };
        let c = model["components"].as_array_mut().unwrap();
        c.push(coil("Z1", "s", "z1"));
        c.push(
            json!({"type": "resistor", "name": "ZM", "nodes": ["z1", "z2"],
            "resistance_ohm": 1e-9}),
        );
        c.push(coil("Z2", "z2", "z3"));
        c.push(
            json!({"type": "resistor", "name": "ZR", "nodes": ["z3", "gnd"],
            "resistance_ohm": 1e3}),
        );
        c.push(
            json!({"type": "switch", "name": "ZX", "nodes": ["z2", "gnd"],
            "initially_closed": true, "open_time_s": 1.5e-5, "open_at_current_zero": false,
            "off_resistance_ohm": 1e9}),
        );
        // The two change nothing, but no sum solves the pair in the steps.
        c.push(
            json!({"type": "resistor", "name": "ZT", "nodes": ["z2", "gnd"],
            "resistance_ohm": 1.0}),
        );
        c.push(
            json!({"type": "vccs", "name": "ZG", "control": ["z2", "gnd"],
            "output": ["z2", "gnd"], "transconductance_s": -1.0}),
        );
    }
    let (loaded, sha256) = load_text(&model.to_string()).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = run_texts("<inline>", &loaded, &sha256, None);
    assert_eq!(out.summary["status"], "completed", "{}", out.summary);
    out.summary
}

#[test]
fn the_summary_names_a_switching_beside_a_refused_part() {
    let s = summary(1e-6, true);
    let m = &s["moved_instants"];
    // The part from the closing to the grid point, and that up to the opening.
    assert_eq!(m["moved"], 2);
    assert_eq!(m["vanished"], 0);
    assert_eq!(m["component_count"], 1);
    assert_eq!(m["components"], json!(["S"]));
    let late = m["largest_shift_s"].as_f64().unwrap();
    assert!(late > 0.0 && late < 3.001e-7, "{late}");
    let warnings = s["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w["code"] == "W276"), "{warnings:?}");
    for r in [1.0, 1e-6] {
        assert!(summary(r, false).get("moved_instants").is_none());
    }
}
