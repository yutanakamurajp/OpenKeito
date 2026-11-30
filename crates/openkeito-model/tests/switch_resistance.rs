//! Validation and topology checks for `switch.on_resistance_ohm` and
//! `switch.off_resistance_ohm` (format 0.13, #66).

use openkeito_model::{load_str, parse_str, validate, Component, Diagnostic, Severity};
use serde_json::{json, Value};

fn model(version: &str, components: Value) -> String {
    json!({
        "format": "openkeito-model",
        "version": version,
        "name": "sw_res",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
        "components": components,
    })
    .to_string()
}

fn codes(text: &str) -> Vec<String> {
    match load_str(text) {
        Ok(loaded) => loaded
            .warnings
            .into_iter()
            .map(|d| d.code.to_string())
            .collect(),
        Err(errs) => errs
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.code.to_string())
            .collect(),
    }
}

fn errors(text: &str) -> Vec<Diagnostic> {
    let (m, _) = parse_str(text).expect("parses");
    validate(&m)
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .collect()
}

#[test]
fn switch_accepts_on_and_off_resistances_in_0_13() {
    for sw in [
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 1e-3}),
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "off_resistance_ohm": 1e6}),
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 0.0}),
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 0.0, "off_resistance_ohm": 1e6}),
    ] {
        let text = model(
            "0.13",
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
                sw,
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            ]),
        );
        let loaded =
            load_str(&text).unwrap_or_else(|e| panic!("expected valid for {text}: {e:#?}"));
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let Component::Switch(s) = &loaded.model.components[1] else {
            panic!("expected switch");
        };
        assert_eq!(s.name, "S1");
    }
}

#[test]
fn switch_resistances_require_format_0_13() {
    for (field, sw) in [
        (
            "on_resistance_ohm",
            json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 1e-3}),
        ),
        (
            "on_resistance_ohm",
            json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 0.0}),
        ),
        (
            "off_resistance_ohm",
            json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "off_resistance_ohm": 1e6}),
        ),
    ] {
        for old_version in ["0.11", "0.12"] {
            let text = model(
                old_version,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
                    sw,
                    {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
                ]),
            );
            let errs = errors(&text);
            assert_eq!(errs.len(), 1, "{old_version} {field}: {errs:?}");
            assert_eq!(errs[0].code, "E102", "{errs:?}");
            assert!(errs[0].path.contains(field), "{}", errs[0].path);
            assert!(
                errs[0].hint.contains("\"version\": \"0.13\""),
                "{}",
                errs[0].hint
            );
        }
    }
}

#[test]
fn switch_resistance_ranges_and_order_are_checked() {
    let check = |sw: Value, expected_code: &str, expected_field: &str| {
        let text = model(
            "0.13",
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
                sw,
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            ]),
        );
        let errs = errors(&text);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(errs[0].code, expected_code, "{errs:?}");
        assert_eq!(errs[0].path, format!("components[1].{expected_field}"));
    };

    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": -1.0}),
        "E130",
        "on_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 1e-310}),
        "E130",
        "on_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "off_resistance_ohm": 0.0}),
        "E130",
        "off_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "off_resistance_ohm": 1e-310}),
        "E130",
        "off_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "off_resistance_ohm": -10.0}),
        "E130",
        "off_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 10.0, "off_resistance_ohm": 10.0}),
        "E132",
        "off_resistance_ohm",
    );
    check(
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "on_resistance_ohm": 10.0, "off_resistance_ohm": 5.0}),
        "E132",
        "off_resistance_ohm",
    );
}

#[test]
fn switch_resistances_update_topology_branches() {
    // A closed switch with on_resistance_ohm > 0 across a voltage source is a
    // conductance, not an ideal loop (E142).
    let with_on = model(
        "0.13",
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "on_resistance_ohm": 1.0},
        ]),
    );
    assert!(codes(&with_on).is_empty(), "{:?}", codes(&with_on));

    // With explicit on_resistance_ohm = 0, it is still an ideal loop (E142).
    let with_zero_on = model(
        "0.13",
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "on_resistance_ohm": 0.0},
        ]),
    );
    assert_eq!(codes(&with_zero_on), ["E142"]);

    // An open switch with off_resistance_ohm holds the downstream node (no E143).
    let with_off = model(
        "0.13",
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": false, "off_resistance_ohm": 1e6},
            {"type": "current_source", "name": "J1", "nodes": ["b", "gnd"], "waveform": {"type": "dc", "value": 1e-6}},
        ]),
    );
    assert!(codes(&with_off).is_empty(), "{:?}", codes(&with_off));

    // Without off_resistance_ohm, node b floats (E143).
    let without_off = model(
        "0.13",
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": false},
            {"type": "current_source", "name": "J1", "nodes": ["b", "gnd"], "waveform": {"type": "dc", "value": 1e-6}},
        ]),
    );
    assert_eq!(codes(&without_off), ["E143"]);
}
