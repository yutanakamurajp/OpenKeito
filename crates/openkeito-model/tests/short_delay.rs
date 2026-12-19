//! Warning W273: a delay shorter than ten time steps that is
//! counted from grid points although its start lies within a step. Under
//! switching "interpolated", a `timer` that counts from grid points (the
//! default `count_from` "grid") whose input changes within steps (it follows
//! a carrier or another source of time); under switching "grid", the dead
//! time of a `two_level_bridge` that is not a whole number of steps (it is
//! rounded up). Inputs that change only at grid points (measured quantities,
//! the blocks of dynamics), timers that count from instants, long delays and
//! dead times of whole steps give no warning.

use openkeito_model::{load_str, Diagnostic};
use serde_json::{json, Value};

/// A half bridge at a step of 5 us whose switches take the gates `gu` and
/// `gl`; `controls` follow the carrier.
fn half_bridge(version: &str, switching: Option<&str>, controls: Vec<Value>) -> Value {
    let mut all = vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 5000.0, "minimum": -1.0, "maximum": 1.0}),
        json!({"type": "sine_wave", "name": "ref", "amplitude": 0.8, "frequency_hz": 50.0}),
    ];
    all.extend(controls);
    let mut m = json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": {"time_step_s": 5e-6, "end_time_s": 0.02},
        "components": [
            {"type": "voltage_source", "name": "EP", "nodes": ["dcp", "gnd"], "waveform": {"type": "dc", "value": 350.0}},
            {"type": "voltage_source", "name": "EN", "nodes": ["gnd", "dcn"], "waveform": {"type": "dc", "value": 350.0}},
            {"type": "controlled_switch", "name": "SU", "nodes": ["dcp", "out"], "gate": "gu"},
            {"type": "diode", "name": "DU", "nodes": ["out", "dcp"]},
            {"type": "controlled_switch", "name": "SL", "nodes": ["out", "dcn"], "gate": "gl"},
            {"type": "diode", "name": "DL", "nodes": ["dcn", "out"]},
            {"type": "resistor", "name": "R", "nodes": ["out", "m"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "L", "nodes": ["m", "gnd"], "inductance_h": 5e-3}
        ],
        "controls": all,
        "outputs": [{"type": "branch_current", "component": "L"}]
    });
    if let Some(s) = switching {
        m["simulation"]["switching"] = json!(s);
    }
    m
}

fn timer(name: &str, input: &str, delay_s: f64) -> Value {
    json!({"type": "timer", "name": name, "input": input, "delay_s": delay_s})
}

/// The gate `g` = ref > carrier, its complement `gn` and the timers `gu` and
/// `gl` of 2 us on them, each changed by `edit`.
fn pwm(edit: impl Fn(&mut Value)) -> Vec<Value> {
    let mut gu = timer("gu", "g", 2e-6);
    let mut gl = timer("gl", "gn", 2e-6);
    edit(&mut gu);
    edit(&mut gl);
    vec![
        json!({"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]}),
        json!({"type": "comparator", "name": "gn", "inputs": ["carrier", "ref"]}),
        gu,
        gl,
    ]
}

fn diagnostics(m: &Value) -> Vec<Diagnostic> {
    match load_str(&m.to_string()) {
        Ok(loaded) => loaded.warnings,
        Err(d) => d,
    }
}

/// The paths of the W273 of `m`; it must have no other diagnostic.
fn w273(m: &Value) -> Vec<String> {
    let d = diagnostics(m);
    assert!(d.iter().all(|d| d.code == "W273"), "{d:#?}");
    d.into_iter().map(|d| d.path).collect()
}

#[test]
fn a_short_timer_counting_from_grid_points_on_a_carrier_is_warned_of() {
    // count_from left out (the default "grid"), or written.
    for version in ["0.23", "0.16", "0.15"] {
        let m = half_bridge(version, None, pwm(|_| {}));
        assert_eq!(
            w273(&m),
            ["controls[4].delay_s", "controls[5].delay_s"],
            "{version}"
        );
    }
    let m = half_bridge("0.23", None, pwm(|t| t["count_from"] = json!("grid")));
    assert_eq!(w273(&m).len(), 2);
    let d = diagnostics(&m);
    assert!(d[0].message.contains("\"gu\""), "{}", d[0].message);
    assert!(d[0].message.contains("0.40 time steps"), "{}", d[0].message);
    assert!(
        d[0].hint.contains("\"count_from\": \"instant\""),
        "{}",
        d[0].hint
    );
    assert!(d[0].hint.contains("2e-7 s"), "{}", d[0].hint);
    // Up to 10 steps; 10 steps and more are not warned of.
    let m = half_bridge("0.23", None, pwm(|t| t["delay_s"] = json!(49e-6)));
    assert_eq!(w273(&m).len(), 2);
    let m = half_bridge("0.23", None, pwm(|t| t["delay_s"] = json!(50e-6)));
    assert!(w273(&m).is_empty());
}

#[test]
fn inputs_that_follow_a_source_of_time_through_other_blocks_are_warned_of() {
    // A step between grid points, through a gain and an expression; a timer
    // of a timer; a flip-flop set by a comparator of the carrier.
    let m = half_bridge(
        "0.23",
        None,
        vec![
            json!({"type": "step", "name": "s", "time_s": 1.0012e-3, "after": 1.0}),
            json!({"type": "gain", "name": "s2", "input": "s", "gain": 2.0}),
            json!({"type": "expression", "name": "s3", "inputs": ["s2"], "expression": "s2 > 1"}),
            timer("gu", "s3", 2e-6),
            json!({"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]}),
            json!({"type": "timer", "name": "g1", "input": "g", "delay_s": 1e-6, "count_from": "instant"}),
            timer("g2", "g1", 2e-6),
            json!({"type": "flip_flop", "name": "ff", "set": "g", "reset": "g2"}),
            timer("gl", "ff", 2e-6),
        ],
    );
    assert_eq!(
        w273(&m),
        [
            "controls[5].delay_s",
            "controls[8].delay_s",
            "controls[10].delay_s"
        ]
    );
}

#[test]
fn a_timer_driven_by_pll_theta_is_warned_of_but_not_by_pll_frequency() {
    let m = json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": 5e-6, "end_time_s": 0.02, "switching": "interpolated"},
        "components": [
            {"type": "three_phase_source", "name": "VS", "bus": "ac",
                "line_voltage_rms_v": 400.0, "frequency_hz": 50.0},
            {"type": "three_phase_load", "name": "LD", "bus": "ac", "rated_voltage_kv": 0.4,
                "rated_frequency_hz": 50.0, "active_power_mw": 0.01, "reactive_power_mvar": 0.002}
        ],
        "controls": [
            {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "ac"}},
            {"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 50.0,
                "rated_amplitude": 326.6, "proportional_gain": 10.0, "integral_gain_per_s": 100.0},
            {"type": "constant", "name": "limit", "value": 1.0},
            {"type": "comparator", "name": "c_theta", "inputs": ["pll.theta", "limit"]},
            {"type": "comparator", "name": "c_freq", "inputs": ["pll.frequency_hz", "limit"]},
            timer("t_theta", "c_theta", 2e-6),
            timer("t_freq", "c_freq", 2e-6)
        ],
        "outputs": [{"type": "bus_voltage", "bus": "ac"}]
    });
    assert_eq!(w273(&m), ["controls[5].delay_s"]);
}

#[test]
fn a_timer_whose_input_changes_at_grid_points_or_that_counts_from_instants_is_not_warned_of() {
    // count_from "instant".
    let m = half_bridge("0.23", None, pwm(|t| t["count_from"] = json!("instant")));
    assert!(w273(&m).is_empty());
    // Switching "grid": every input changes at grid points.
    let m = half_bridge("0.23", Some("grid"), pwm(|_| {}));
    assert!(w273(&m).is_empty());
    // A measured current, a lag of the carrier, a step at a grid point, a
    // constant, and a delay of 0.
    let m = half_bridge(
        "0.23",
        None,
        vec![
            json!({"type": "measurement", "name": "i", "quantity": {"type": "branch_current", "component": "L"}}),
            json!({"type": "constant", "name": "limit", "value": 1.0}),
            json!({"type": "comparator", "name": "over", "inputs": ["i", "limit"]}),
            timer("gu", "over", 2e-6),
            json!({"type": "lag", "name": "slow", "input": "carrier", "time_constant_s": 1e-3}),
            json!({"type": "comparator", "name": "c", "inputs": ["slow", "limit"]}),
            timer("gl", "c", 2e-6),
            json!({"type": "step", "name": "s", "time_s": 1e-3, "after": 1.0}),
            timer("t1", "s", 2e-6),
            timer("t2", "limit", 2e-6),
            timer("t3", "ref", 0.0),
        ],
    );
    assert!(w273(&m).is_empty(), "{:#?}", diagnostics(&m));
}

/// A three-phase bridge with `dead_time_s` at a step `time_step_s` and
/// `switching`.
fn bridge_at(time_step_s: f64, switching: &str, dead_time_s: f64) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": time_step_s, "end_time_s": 0.02, "switching": switching},
        "components": [
            {"type": "voltage_source", "name": "EP", "nodes": ["dcp", "gnd"], "waveform": {"type": "dc", "value": 400.0}},
            {"type": "voltage_source", "name": "EN", "nodes": ["gnd", "dcn"], "waveform": {"type": "dc", "value": 400.0}},
            {"type": "two_level_bridge", "name": "VSC", "bus": "ac", "dc_nodes": ["dcp", "dcn"],
                "gates": ["g_a", "g_b", "g_c"], "dead_time_s": dead_time_s},
            {"type": "three_phase_load", "name": "LD", "bus": "ac", "rated_voltage_kv": 0.4,
                "rated_frequency_hz": 50.0, "active_power_mw": 0.01, "reactive_power_mvar": 0.002}
        ],
        "controls": [
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": 2930.0, "minimum": -1.0, "maximum": 1.0},
            {"type": "sine_wave", "name": "ref_a", "amplitude": 0.8, "frequency_hz": 50.0},
            {"type": "sine_wave", "name": "ref_b", "amplitude": 0.8, "frequency_hz": 50.0, "phase_deg": -120.0},
            {"type": "sine_wave", "name": "ref_c", "amplitude": 0.8, "frequency_hz": 50.0, "phase_deg": 120.0},
            {"type": "comparator", "name": "g_a", "inputs": ["ref_a", "carrier"]},
            {"type": "comparator", "name": "g_b", "inputs": ["ref_b", "carrier"]},
            {"type": "comparator", "name": "g_c", "inputs": ["ref_c", "carrier"]}
        ],
        "outputs": [{"type": "bus_voltage", "bus": "ac"}]
    })
}

/// A three-phase bridge with `dead_time_s` at a step of 5 us and
/// `switching`.
fn bridge(switching: &str, dead_time_s: f64) -> Value {
    bridge_at(5e-6, switching, dead_time_s)
}

#[test]
fn a_dead_time_rounded_up_to_whole_steps_is_warned_of() {
    let m = bridge("grid", 2e-6);
    assert_eq!(w273(&m), ["components[2].dead_time_s"]);
    let d = diagnostics(&m);
    assert!(d[0].message.contains("0.40 time steps"), "{}", d[0].message);
    assert!(d[0].message.contains("5e-6 s"), "{}", d[0].message);
    assert!(d[0].hint.contains("\"interpolated\""), "{}", d[0].hint);
    assert_eq!(w273(&bridge("grid", 12e-6)).len(), 1);
    // Whole steps (to rounding), 10 steps and more, none, or the dead time
    // counted from the instant with switching "interpolated".
    for (switching, dead) in [
        ("grid", 10e-6),
        ("grid", 3.0 * 5e-6),
        ("grid", 51e-6),
        ("grid", 0.0),
        ("interpolated", 2e-6),
        ("interpolated", 12e-6),
    ] {
        let m = bridge(switching, dead);
        assert!(
            w273(&m).is_empty(),
            "{switching} {dead}: {:#?}",
            diagnostics(&m)
        );
    }
    // 5e-6 / 1e-6 = 5.000000000000001 in f64: a whole number of steps to
    // rounding must not give W273.
    let ratio = 5e-6_f64 / 1e-6_f64;
    assert_ne!(ratio, ratio.round());
    let m = bridge_at(1e-6, "grid", 5e-6);
    assert!(w273(&m).is_empty(), "{:#?}", diagnostics(&m));
    // A negative dead time already fails validation (E130); W273 is not
    // added on top of it.
    let d = diagnostics(&bridge("grid", -2e-6));
    assert!(d.iter().any(|d| d.code == "E130"), "{d:#?}");
    assert!(d.iter().all(|d| d.code != "W273"), "{d:#?}");
}

/// None of the examples and benchmark models is warned of: their timers
/// count from instants (the bridge of `two_level_bridge.json`) or read
/// measured quantities, with delays of many steps.
#[test]
fn no_example_or_benchmark_model_is_warned_of() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut models = 0;
    for dir in ["examples", "benchmarks/models"] {
        for entry in std::fs::read_dir(format!("{root}/{dir}")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["format"] != "openkeito-model" {
                continue;
            }
            models += 1;
            let d = diagnostics(&value);
            assert!(d.iter().all(|d| d.code != "W273"), "{path:?}: {d:#?}");
        }
    }
    assert!(models >= 53, "{models} models");
}
