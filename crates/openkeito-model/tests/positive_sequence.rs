//! The control block `positive_sequence` (format 0.23): its fields, its
//! outputs and its diagnostics E102 (a version before 0.23), E130
//! (`nominal_frequency_hz`) and W241 (a coarse time step).

use openkeito_model::{load_str, Control, Diagnostic};
use serde_json::{json, Value};

/// A source across a resistor, a three-phase measurement and the block.
fn model(version: &str, h: f64, f0: Value) -> Value {
    json!({
        "format": "openkeito-model", "version": version,
        "simulation": {"time_step_s": h, "end_time_s": 1000.0 * h},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": 690.0, "frequency_hz": 60.0},
            {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": 0.69,
             "rated_frequency_hz": 60.0, "active_power_mw": 0.5, "reactive_power_mvar": 0.1}
        ],
        "controls": [
            {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "b1"}},
            {"type": "positive_sequence", "name": "pos", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": f0}
        ],
        "outputs": [{"type": "signal", "signal": "pos.magnitude"}, {"type": "signal", "signal": "pos.angle"}]
    })
}

fn diagnostics(m: &Value) -> Vec<Diagnostic> {
    match load_str(&m.to_string()) {
        Ok(loaded) => loaded.warnings,
        Err(d) => d,
    }
}

fn codes(m: &Value) -> Vec<&'static str> {
    diagnostics(m).iter().map(|d| d.code).collect()
}

#[test]
fn the_block_has_five_outputs_and_needs_format_0_23() {
    let m = model("0.23", 5e-5, json!(60.0));
    assert!(codes(&m).is_empty(), "{:#?}", diagnostics(&m));
    let loaded = load_str(&m.to_string()).unwrap();
    let block = loaded.model.into_model().controls.remove(1);
    assert!(matches!(block, Control::PositiveSequence(_)));
    assert_eq!(block.type_name(), "positive_sequence");
    assert_eq!(
        block.signal_names(),
        ["pos.a", "pos.b", "pos.c", "pos.magnitude", "pos.angle"]
    );
    // An older version does not have it.
    for version in ["0.22", "0.16", "0.5"] {
        let d = diagnostics(&model(version, 5e-5, json!(60.0)));
        assert_eq!(d.len(), 1, "{version}: {d:#?}");
        assert_eq!(d[0].code, "E102");
        assert!(d[0].hint.contains("0.23"), "{}", d[0].hint);
        assert!(d[0].hint.contains("positive_sequence"), "{}", d[0].hint);
        assert!(
            d[0].message.contains("positive_sequence"),
            "{}",
            d[0].message
        );
    }
}

#[test]
fn the_nominal_frequency_must_be_positive_and_finite() {
    for f0 in [json!(0.0), json!(-60.0)] {
        let d = diagnostics(&model("0.23", 5e-5, f0.clone()));
        assert_eq!(d.len(), 1, "{f0}: {d:#?}");
        assert_eq!(d[0].code, "E130");
        assert_eq!(d[0].path, "controls[1].nominal_frequency_hz");
    }
    // Not a number at all.
    let d = diagnostics(&model("0.23", 5e-5, json!("60")));
    assert_eq!(d.len(), 1, "{d:#?}");
    // A quarter period of more than 1e8 steps.
    let d = diagnostics(&model("0.23", 1e-12, json!(1e-3)));
    assert!(d.iter().any(|d| d.code == "E130"), "{d:#?}");
}

#[test]
fn a_quarter_period_of_less_than_ten_steps_is_warned_about() {
    // T/4 < 10 h, h > 1/(40 f0): 416.67 us at 60 Hz, 500 us at 50 Hz.
    assert!(codes(&model("0.23", 4e-4, json!(60.0))).is_empty());
    assert!(codes(&model("0.23", 4.16e-4, json!(60.0))).is_empty());
    let d = diagnostics(&model("0.23", 4.2e-4, json!(60.0)));
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].code, "W241");
    assert_eq!(d[0].path, "controls[1].nominal_frequency_hz");
    assert!(d[0].hint.contains("4.1667e-4"), "{}", d[0].hint);
    assert_eq!(codes(&model("0.23", 5.1e-4, json!(50.0))), ["W241"]);
    assert!(codes(&model("0.23", 5e-4, json!(50.0))).is_empty());
    // An error of the frequency is reported on its own.
    assert_eq!(codes(&model("0.23", 5e-4, json!(0.0))), ["E130"]);
}
