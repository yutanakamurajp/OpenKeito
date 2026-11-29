//! The control block `dll` (format 0.11): what the validation finds without
//! the DLL. What the DLL itself says (ports, parameters, sample time) is
//! compared when it is loaded (crates/openkeito-core/tests/dll.rs).

use openkeito_model::{parse_str, signal_names, Control};
use serde_json::{json, Value};

fn model(version: &str, controls: Value) -> String {
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": {"time_step_s": 5e-5, "end_time_s": 1e-3},
        "components": [
            {"type": "voltage_source", "name": "V1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0}
        ],
        "controls": controls,
    })
    .to_string()
}

fn block(path: &str, outputs: Value) -> Value {
    json!({"type": "dll", "name": "ctl", "path": path, "inputs": ["v", "v"],
           "outputs": outputs, "parameters": {"Kp": 2.0, "Mode": 1.0}})
}

fn codes_and_paths(version: &str, controls: Value) -> Vec<(&'static str, String)> {
    let (_, d) = parse_str(&model(version, controls)).expect("the model can be read");
    d.into_iter().map(|d| (d.code, d.path)).collect()
}

fn measured(more: Value) -> Value {
    let mut v = vec![json!({"type": "measurement", "name": "v",
                            "quantity": {"type": "node_voltage", "node": "n1"}})];
    v.extend(more.as_array().unwrap().iter().cloned());
    Value::Array(v)
}

#[test]
fn a_dll_block_is_read_with_its_outputs_as_signals() {
    let text = model(
        "0.11",
        measured(json!([block("controls/c.dll", json!(["ea", "eb"]))])),
    );
    let (m, d) = parse_str(&text).unwrap();
    assert!(d.is_empty(), "{d:#?}");
    assert_eq!(signal_names(&m.controls), ["v", "ctl.ea", "ctl.eb"]);
    let Control::Dll(b) = &m.controls[1] else {
        panic!("a dll block")
    };
    assert_eq!(b.parameters["Kp"], 2.0);
    // Another block reads an output; a backslash also separates folders.
    let more = json!([block("controls\\c.dll", json!(["y"])),
                      {"type": "gain", "name": "z", "input": "ctl.y", "gain": 2.0}]);
    assert!(codes_and_paths("0.11", measured(more)).is_empty());
}

#[test]
fn a_dll_block_needs_version_0_11() {
    let d = codes_and_paths("0.10", measured(json!([block("c.dll", json!(["y"]))])));
    assert_eq!(d, [("E102", "controls[1] (dll)".to_string())]);
}

#[test]
fn the_path_is_relative_without_going_up_and_names_a_dll() {
    for path in [
        "",
        "/c.dll",
        "\\\\server\\share\\c.dll",
        "C:/c.dll",
        "C:c.dll",
        "../c.dll",
        "a/../../c.dll",
        "a//c.dll",
        "c.so",
    ] {
        let d = codes_and_paths("0.11", measured(json!([block(path, json!(["y"]))])));
        assert_eq!(d, [("E320", "controls[1].path".to_string())], "{path}");
    }
    for path in ["c.dll", "a/b/C.DLL", "./c.dll", "a.b/c.dll"] {
        let d = codes_and_paths("0.11", measured(json!([block(path, json!(["y"]))])));
        assert!(d.is_empty(), "{path}: {d:?}");
    }
}

#[test]
fn outputs_are_named_once_each_with_letters_digits_and_underscores() {
    let cases = [
        (json!([]), "controls[1].outputs"),
        (json!(["a.b"]), "controls[1].outputs[0]"),
        (json!(["ok", "a b"]), "controls[1].outputs[1]"),
        (json!(["y", "y"]), "controls[1].outputs[1]"),
    ];
    for (outputs, path) in cases {
        let d = codes_and_paths("0.11", measured(json!([block("c.dll", outputs.clone())])));
        assert_eq!(d, [("E322", path.to_string())], "{outputs}");
    }
}

#[test]
fn a_dll_block_in_a_loop_of_blocks_is_refused() {
    // ctl -> integrator x -> ctl: a loop through a state, which other blocks
    // may form, is evaluated again and again at every grid point.
    let controls = json!([
        {"type": "integrator", "name": "x", "input": "ctl.y"},
        {"type": "dll", "name": "ctl", "path": "c.dll", "inputs": ["x"], "outputs": ["y"]}
    ]);
    let d = codes_and_paths("0.11", controls);
    assert_eq!(d, [("E329", "controls[1]".to_string())]);
}
