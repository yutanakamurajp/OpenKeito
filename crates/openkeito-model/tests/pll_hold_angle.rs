//! The fields `hold_angle_inputs` and `hold_angle_minimum_pu` of the block
//! `pll` and `pll_hold_angle` of the grid-following converter (format 0.23):
//! what they need (E291), their range (E130) and the version (E102).

use openkeito_model::{load_str, Diagnostic};
use serde_json::{json, Value};

/// A source, a three-phase measurement, the positive sequence of its phases
/// and a `pll` that holds on a constant.
fn with_pll(version: &str, pll: Value) -> Value {
    let mut block = json!({"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"],
        "nominal_frequency_hz": 50.0, "rated_amplitude": 563.4, "proportional_gain": 177.7,
        "integral_gain_per_s": 15791.0, "hold": "hold"});
    for (k, v) in pll.as_object().unwrap() {
        block[k] = v.clone();
    }
    json!({
        "format": "openkeito-model", "version": version,
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.01},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": 690.0, "frequency_hz": 50.0},
            {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": 0.69,
             "rated_frequency_hz": 50.0, "active_power_mw": 0.5, "reactive_power_mvar": 0.1}
        ],
        "controls": [
            {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "b1"}},
            {"type": "positive_sequence", "name": "pos", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 50.0},
            {"type": "constant", "name": "hold", "value": 0.0},
            block
        ],
        "outputs": [{"type": "signal", "signal": "pll.theta"}]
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

const INPUTS: [&str; 3] = ["pos.a", "pos.b", "pos.c"];

#[test]
fn the_loop_that_follows_the_inputs_while_it_holds_is_valid() {
    let m = with_pll("0.23", json!({"hold_angle_inputs": INPUTS}));
    assert!(codes(&m).is_empty(), "{:#?}", diagnostics(&m));
    for minimum in [0.0, 0.02, 0.5, 0.999] {
        let m = with_pll(
            "0.23",
            json!({"hold_angle_inputs": INPUTS, "hold_angle_minimum_pu": minimum}),
        );
        assert!(codes(&m).is_empty(), "{minimum}: {:#?}", diagnostics(&m));
    }
}

#[test]
fn the_inputs_of_the_angle_are_signals_that_must_exist() {
    let m = with_pll(
        "0.23",
        json!({"hold_angle_inputs": ["pos.a", "pos.b", "pos.x"]}),
    );
    let d = diagnostics(&m);
    assert_eq!(codes(&m), ["E170"], "{d:#?}");
    assert!(d[0].path.contains("hold_angle_inputs[2]"), "{}", d[0].path);
}

#[test]
fn the_angle_of_the_inputs_needs_the_hold() {
    let mut m = with_pll("0.23", json!({"hold_angle_inputs": INPUTS}));
    m["controls"][3].as_object_mut().unwrap().remove("hold");
    let d = diagnostics(&m);
    assert_eq!(codes(&m), ["E291"], "{d:#?}");
    assert!(d[0].path.ends_with("hold_angle_inputs"), "{}", d[0].path);
    assert!(d[0].hint.contains("\"hold\""), "{}", d[0].hint);
}

#[test]
fn the_minimum_needs_the_inputs_and_lies_in_zero_to_one() {
    let m = with_pll("0.23", json!({"hold_angle_minimum_pu": 0.05}));
    let d = diagnostics(&m);
    assert_eq!(codes(&m), ["E291"], "{d:#?}");
    assert!(d[0].hint.contains("hold_angle_inputs"), "{}", d[0].hint);
    for bad in [-0.01, 1.0, 2.0] {
        let m = with_pll(
            "0.23",
            json!({"hold_angle_inputs": INPUTS, "hold_angle_minimum_pu": bad}),
        );
        let d = diagnostics(&m);
        assert_eq!(codes(&m), ["E130"], "{bad}: {d:#?}");
        assert!(
            d[0].path.ends_with("hold_angle_minimum_pu"),
            "{}",
            d[0].path
        );
    }
    // A text is no number: the loader refuses it before the validation.
    let m = with_pll(
        "0.23",
        json!({"hold_angle_inputs": INPUTS, "hold_angle_minimum_pu": "small"}),
    );
    assert!(load_str(&m.to_string()).is_err());
}

#[test]
fn an_older_version_does_not_have_the_fields() {
    // (The block positive_sequence is left out: it is an addition of 0.23
    // too, and the angle of the measurement does as input.)
    let measured = ["v.a", "v.b", "v.c"];
    for version in ["0.22", "0.16"] {
        for pll in [
            json!({"hold_angle_inputs": measured}),
            json!({"hold_angle_inputs": measured, "hold_angle_minimum_pu": 0.05}),
        ] {
            let mut m = with_pll(version, pll);
            m["controls"].as_array_mut().unwrap().remove(1);
            let d = diagnostics(&m);
            assert_eq!(d.len(), 1, "{version}: {d:#?}");
            assert_eq!(d[0].code, "E102");
            assert!(d[0].path.starts_with("controls[2]"), "{}", d[0].path);
            assert!(d[0].hint.contains("0.23"), "{}", d[0].hint);
            assert!(d[0].hint.contains("hold_angle_inputs"), "{}", d[0].hint);
        }
    }
}

/// A converter on a source with a fault ride-through hold.
fn converter(version: &str, extra: Value) -> Value {
    let mut pv = json!({"type": "grid_following_converter", "name": "PV", "bus": "b1",
        "rated_power_mva": 1.0, "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
        "reference": {"type": "current", "d_pu": 0.5, "q_pu": 0.0}});
    for (k, v) in extra.as_object().unwrap() {
        pv[k] = v.clone();
    }
    json!({
        "format": "openkeito-model", "version": version,
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.01},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": 690.0, "frequency_hz": 50.0},
            pv
        ]
    })
}

#[test]
fn the_hold_angle_of_the_converter_needs_the_hold_voltage_and_0_23() {
    let both = json!({"pll_freeze_voltage_pu": 0.5, "pll_hold_angle": "positive_sequence"});
    assert!(codes(&converter("0.23", both.clone())).is_empty());
    assert!(codes(&converter(
        "0.23",
        json!({"pll_freeze_voltage_pu": 0.5, "pll_hold_angle": "advance"})
    ))
    .is_empty());
    // Without the voltage below which the loop holds there is no hold.
    let m = converter("0.23", json!({"pll_hold_angle": "positive_sequence"}));
    let d = diagnostics(&m);
    assert_eq!(codes(&m), ["E291"], "{d:#?}");
    assert!(d[0].path.ends_with("pll_hold_angle"), "{}", d[0].path);
    assert!(d[0].hint.contains("pll_freeze_voltage_pu"), "{}", d[0].hint);
    // A version before 0.23 does not have the field.
    for version in ["0.22", "0.16"] {
        let d = diagnostics(&converter(version, both.clone()));
        assert_eq!(d.len(), 1, "{version}: {d:#?}");
        assert_eq!(d[0].code, "E102");
        assert!(d[0].hint.contains("pll_hold_angle"), "{}", d[0].hint);
    }
    // Only the two words.
    let m = converter(
        "0.23",
        json!({"pll_freeze_voltage_pu": 0.5, "pll_hold_angle": "instantaneous"}),
    );
    assert!(load_str(&m.to_string()).is_err());
}

#[test]
fn the_block_of_the_converter_gives_w241_for_a_coarse_step() {
    // The block <name>.pos has a quarter period of 1/(4 f) at the rated
    // frequency: fewer than 10 steps (the step above 1/(40 f)) is W241 of
    // the converter, as it is of a block written by hand.
    let positive = json!({"pll_freeze_voltage_pu": 0.5, "pll_hold_angle": "positive_sequence"});
    let with_step = |extra: Value, h: f64, f: f64| {
        let mut m = converter("0.23", extra);
        m["simulation"]["time_step_s"] = h.into();
        m["components"][1]["rated_frequency_hz"] = f.into();
        diagnostics(&m)
    };
    for (h, f) in [(1e-3, 50.0), (5e-4, 60.0)] {
        let d = with_step(positive.clone(), h, f);
        let w241: Vec<_> = d.iter().filter(|d| d.code == "W241").collect();
        assert_eq!(w241.len(), 1, "{h} s {f} Hz: {d:#?}");
        assert!(w241[0].path.ends_with("pll_hold_angle"), "{}", w241[0].path);
        assert!(w241[0].message.contains("PV.pos"), "{}", w241[0].message);
    }
    // Fine enough (5e-5 s at 50 and 60 Hz), or the hold left as it was: none.
    for (extra, h, f) in [
        (positive.clone(), 5e-5, 50.0),
        (positive.clone(), 4e-4, 60.0),
        (
            json!({"pll_freeze_voltage_pu": 0.5, "pll_hold_angle": "advance"}),
            1e-3,
            50.0,
        ),
        (json!({"pll_freeze_voltage_pu": 0.5}), 1e-3, 50.0),
    ] {
        let d = with_step(extra, h, f);
        assert!(d.iter().all(|d| d.code != "W241"), "{h} s {f} Hz: {d:#?}");
    }
}
