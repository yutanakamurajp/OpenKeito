//! A stack whose `temperature_signal` is a constant equal to `temperature_c`
//! leaves the files of a run as they are without the signal, byte for byte:
//! `result.csv`, `events.csv` and the warnings and the solver counts of
//! `summary.json`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(model: &Value, dir: &Path, name: &str) -> (Value, PathBuf) {
    let file = dir.join(format!("{name}.json"));
    std::fs::write(&file, model.to_string()).unwrap();
    let out = dir.join(name);
    let output = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args([
            "run",
            file.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ])
        .output()
        .expect("openkeito starts");
    let summary: Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(output.status.code(), Some(0), "{summary}");
    assert_eq!(summary["status"], "completed", "{summary}");
    (summary, out)
}

fn model(with_signal: bool, method: &str) -> Value {
    let stack = json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
        "cells_in_series": 200, "electrode_area_m2": 2.5, "reversible_voltage_v": 1.18,
        "ohmic_coefficients": [2.18e-4, -4.25e-7], "overvoltage_coefficients": [0.11793, 0.0, 0.0],
        "current_density_coefficients": [-0.14529, 11.794, 395.68], "temperature_c": 70.0,
        "double_layer_capacitance_f_per_m2": 2.0, "faraday_efficiency": 0.98});
    model_of(stack, (420.0, 400.0), 1e-2, with_signal, method)
}

/// The same in the physical Tafel form of a PEM cell (format 0.22), 25 cells
/// at 60 degC with an Arrhenius membrane and exchange current densities.
fn model_tafel(with_signal: bool, method: &str) -> Value {
    let stack = json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
        "cells_in_series": 25, "electrode_area_m2": 0.6, "temperature_c": 60.0,
        "reversible_voltage_v": 1.1991225, "reversible_voltage_slope_v_per_c": -8.5e-4,
        "tafel": {"electrons": 2,
            "anode": {"exchange_current_density_a_per_m2": 0.10000001,
                "charge_transfer_coefficient": 0.5, "activation_energy_j_per_mol": 30000.0},
            "cathode": {"exchange_current_density_a_per_m2": 2780.0,
                "charge_transfer_coefficient": 0.5},
            "membrane_area_resistance_ohm_m2": 1.1101e-5, "membrane_arrhenius_k": 1268.0,
            "other_area_resistance_ohm_m2": 1.0381e-6},
        "double_layer_capacitance_f_per_m2": 2.0, "faraday_efficiency": 0.98});
    model_of(stack, (58.0, 54.0), 1e-3, with_signal, method)
}

fn model_of(
    mut stack: Value,
    (before, after): (f64, f64),
    r_ohm: f64,
    with_signal: bool,
    method: &str,
) -> Value {
    let t0 = stack["temperature_c"].clone();
    let mut controls = vec![];
    if with_signal {
        stack["temperature_signal"] = "T".into();
        stack["minimum_temperature_c"] = 20.0.into();
        stack["maximum_temperature_c"] = 95.0.into();
        controls.push(json!({"type": "constant", "name": "T", "value": t0}));
    }
    json!({"format": "openkeito-model", "version": "0.22",
        "simulation": {"time_step_s": 2e-5, "end_time_s": 0.02, "method": method},
        "components": [
            {"type": "voltage_source", "name": "V", "nodes": ["e", "gnd"],
             "waveform": {"type": "step", "time_s": 0.01, "before": before, "after": after}},
            {"type": "switch", "name": "CB1", "nodes": ["e", "f"], "close_time_s": 0.0, "open_time_s": 0.015},
            {"type": "resistor", "name": "R", "nodes": ["f", "dc"], "resistance_ohm": r_ohm},
            stack],
        "controls": controls,
        "outputs": [{"type": "branch_current", "component": "EL1"},
                    {"type": "node_voltage", "node": "dc"},
                    {"type": "signal", "signal": "EL1.p"}]})
}

#[test]
fn a_signal_equal_to_temperature_c_leaves_every_file_of_the_run_as_it_is() {
    equal_files(model, "electrolyzer_temperature_bytes");
}

#[test]
fn a_signal_equal_to_temperature_c_leaves_every_file_of_a_tafel_run_as_it_is() {
    equal_files(model_tafel, "electrolyzer_tafel_temperature_bytes");
}

fn equal_files(model: fn(bool, &str) -> Value, scratch_name: &str) {
    let dir = scratch(scratch_name);
    for method in ["2s-dirk", "trapezoidal"] {
        let (plain, plain_dir) = run(&model(false, method), &dir, &format!("plain_{method}"));
        let (signal, signal_dir) = run(&model(true, method), &dir, &format!("signal_{method}"));
        for file in ["result.csv", "events.csv"] {
            let a = std::fs::read(plain_dir.join(file)).unwrap();
            let b = std::fs::read(signal_dir.join(file)).unwrap();
            assert!(!a.is_empty());
            assert_eq!(a, b, "{method}: {file}");
        }
        let events = std::fs::read_to_string(plain_dir.join("events.csv")).unwrap();
        assert!(
            events.lines().count() > 1,
            "{method}: the breaker opens: {events}"
        );
        assert_eq!(plain["events"], signal["events"], "{method}");
        assert_eq!(plain["warnings"], signal["warnings"], "{method}");
        assert_eq!(plain["solver"], signal["solver"], "{method}");
        assert_eq!(
            plain["result"]["rows"], signal["result"]["rows"],
            "{method}"
        );
    }
}
