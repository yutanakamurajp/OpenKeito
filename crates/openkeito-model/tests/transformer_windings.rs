//! The `transformer` of three to eight windings (format 0.22): its fields,
//! the diagnostics E340 (windings and lengths), E341 (fields that do not
//! fit the number of windings, pairs), E342 (reactances that are not those
//! of a passive transformer) and W340 (resistances that are not), and the
//! reduced leakage matrices that the validation and the solver share.

use openkeito_model::{load_str, Component, Diagnostic, LeakageMatrices, Transformer};
use serde_json::{json, Value};

/// A source on winding 0 and resistors on the others of `t`.
fn model(t: Value) -> Value {
    let n = t["windings"].as_array().map_or(0, Vec::len);
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": 1e4, "frequency_hz": 50.0}}),
        t,
    ];
    for k in 1..n {
        components.push(json!({"type": "resistor", "name": format!("R{k}"),
                               "nodes": [format!("d{k}"), "gnd"], "resistance_ohm": 10.0}));
    }
    json!({"format": "openkeito-model", "version": "0.22",
           "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
           "components": components})
}

/// Three windings with the negative star 2, 8 and 3 percent.
fn three() -> Value {
    json!({"type": "transformer", "name": "T1",
           "windings": [["d0", "gnd"], ["d1", "gnd"], ["d2", "gnd"]],
           "rated_voltage_kv": [12.47, 4.16, 0.48], "rated_power_mva": 3.0, "rated_frequency_hz": 50.0,
           "short_circuit": [
               {"windings": [0, 1], "impedance_percent": 2.0, "resistance_percent": 0.4},
               {"windings": [0, 2], "impedance_percent": 8.0, "resistance_percent": 0.5},
               {"windings": [1, 2], "impedance_percent": 3.0, "resistance_percent": 0.3}],
           "no_load_current_percent": 1.0, "no_load_loss_kw": 6.0})
}

fn two() -> Value {
    json!({"type": "transformer", "name": "T1", "windings": [["d0", "gnd"], ["d1", "gnd"]],
           "rated_voltage_kv": [6.6, 0.2], "rated_power_mva": 0.1, "rated_frequency_hz": 50.0,
           "impedance_percent": 4.0, "resistance_percent": 1.0})
}

fn diagnostics(m: &Value) -> Vec<Diagnostic> {
    match load_str(&m.to_string()) {
        Ok(loaded) => loaded.warnings,
        Err(d) => d,
    }
}

/// (code, path) of every diagnostic.
fn found(t: Value) -> Vec<(&'static str, String)> {
    diagnostics(&model(t))
        .into_iter()
        .map(|d| (d.code, d.path))
        .collect()
}

fn transformer(t: &Value) -> Transformer {
    match serde_json::from_value(t.clone()).unwrap() {
        Component::Transformer(t) => t,
        _ => unreachable!(),
    }
}

#[test]
fn three_windings_are_valid_and_need_format_0_22() {
    assert!(found(three()).is_empty(), "{:?}", found(three()));
    let mut m = model(three());
    m["version"] = "0.21".into();
    let d = diagnostics(&m);
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].code, "E102");
    assert_eq!(d[0].path, "components[1] (transformer)");
    assert!(
        d[0].hint.contains("transformer of three to eight windings"),
        "{}",
        d[0].hint
    );
    // Two windings stay what they were.
    let mut m = model(two());
    m["version"] = "0.3".into();
    assert!(diagnostics(&m).is_empty());
}

#[test]
fn two_windings_are_read_and_written_as_before() {
    let text = two();
    let c: Component = serde_json::from_value(text.clone()).unwrap();
    let back = serde_json::to_value(c).unwrap();
    let mut expected = text.clone();
    expected["no_load_current_percent"] = 0.0.into();
    expected["no_load_loss_kw"] = 0.0.into();
    assert_eq!(back, expected);
}

#[test]
fn the_reduced_matrices_of_the_negative_star() {
    let t = transformer(&three());
    let LeakageMatrices {
        resistance,
        reactance,
    } = t.leakage_matrices().unwrap();
    let r = |z: f64, r: f64| ((z / 100.0).powi(2) - (r / 100.0).powi(2)).sqrt();
    let x = [r(2.0, 0.4), r(8.0, 0.5), r(3.0, 0.3)];
    assert_eq!(reactance[0][0], x[0]);
    assert_eq!(reactance[1][1], x[1]);
    assert_eq!(reactance[0][1], 0.5 * (x[0] + x[1] - x[2]));
    assert_eq!(reactance[1][0], reactance[0][1]);
    for (got, expected) in resistance
        .iter()
        .flatten()
        .zip([0.004, 0.003, 0.003, 0.005])
    {
        assert!((got - expected).abs() < 1e-18, "{resistance:?}");
    }
    // Each pair on its own base: the same pair on half the power in half
    // the percent is the same.
    let mut other = three();
    other["short_circuit"][2] = json!({"windings": [1, 2], "impedance_percent": 1.5, "resistance_percent": 0.15, "base_power_mva": 1.5});
    let m = transformer(&other).leakage_matrices().unwrap();
    for (a, b) in m.reactance.iter().flatten().zip(reactance.iter().flatten()) {
        assert!((a - b).abs() < 1e-16, "{a} {b}");
    }
    // Two windings: the 1 x 1 matrices of the pair.
    let m = transformer(&two()).leakage_matrices().unwrap();
    assert_eq!(m.resistance, [[0.01]]);
    assert_eq!(m.reactance, [[(0.04_f64 * 0.04 - 0.01 * 0.01).sqrt()]]);
}

#[test]
fn e340_the_number_of_windings_and_of_rated_voltages() {
    let mut t = two();
    t["windings"] = json!([["d0", "gnd"]]);
    t["rated_voltage_kv"] = json!([6.6]);
    assert!(found(t).contains(&("E340", "components[1].windings".into())));
    let mut t = three();
    let nine: Vec<Value> = (0..9).map(|k| json!([format!("d{k}"), "gnd"])).collect();
    t["windings"] = nine.into();
    assert!(found(t).contains(&("E340", "components[1].windings".into())));
    let mut t = three();
    t["rated_voltage_kv"] = json!([12.47, 4.16]);
    assert_eq!(
        found(t),
        [("E340", "components[1].rated_voltage_kv".into())]
    );
    let mut t = three();
    t["tap_changes"] = json!([{"time_s": 0.1, "rated_voltage_kv": [12.47, 4.2]}]);
    assert_eq!(
        found(t),
        [(
            "E340",
            "components[1].tap_changes[0].rated_voltage_kv".into()
        )]
    );
    // Two sides of a three-phase transformer.
    let m = json!({"format": "openkeito-model", "version": "0.6",
    "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
    "components": [
        {"type": "three_phase_source", "name": "G", "bus": "p", "line_voltage_rms_v": 66e3, "frequency_hz": 50.0},
        {"type": "three_phase_transformer", "name": "T1", "buses": ["p", "s"], "vector_group": "YNyn0",
         "rated_voltage_kv": [66.0, 6.6], "rated_power_mva": 10.0, "rated_frequency_hz": 50.0,
         "impedance_percent": 10.0, "tap_changes": [{"time_s": 0.1, "rated_voltage_kv": [66.0, 6.6, 1.0]}]},
        {"type": "resistor", "name": "Ra", "nodes": ["s.a", "gnd"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "Rb", "nodes": ["s.b", "gnd"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "Rc", "nodes": ["s.c", "gnd"], "resistance_ohm": 10.0}
    ]});
    let d: Vec<(&str, String)> = diagnostics(&m)
        .into_iter()
        .map(|d| (d.code, d.path))
        .collect();
    assert_eq!(
        d,
        [(
            "E340",
            "components[1].tap_changes[0].rated_voltage_kv".into()
        )]
    );
}

#[test]
fn e341_fields_that_do_not_fit_the_number_of_windings() {
    // Two windings: impedance_percent, not short_circuit or
    // magnetizing_leakage.
    let mut t = two();
    t.as_object_mut().unwrap().remove("impedance_percent");
    assert!(found(t).contains(&("E341", "components[1].impedance_percent".into())));
    let mut t = two();
    t["short_circuit"] = three()["short_circuit"].clone();
    assert_eq!(found(t), [("E341", "components[1].short_circuit".into())]);
    let mut t = two();
    t["magnetizing_leakage"] = json!({"reactance_percent": 1.0});
    assert_eq!(
        found(t),
        [("E341", "components[1].magnetizing_leakage".into())]
    );
    // Three windings: short_circuit, not impedance_percent or
    // resistance_percent, nor in a tap change.
    let mut t = three();
    t["impedance_percent"] = 4.0.into();
    t["resistance_percent"] = 1.0.into();
    assert_eq!(
        found(t),
        [
            ("E341", "components[1].impedance_percent".into()),
            ("E341", "components[1].resistance_percent".into())
        ]
    );
    let mut t = three();
    t["tap_changes"] =
        json!([{"time_s": 0.1, "rated_voltage_kv": [12.47, 4.2, 0.48], "impedance_percent": 3.0}]);
    assert_eq!(
        found(t),
        [(
            "E341",
            "components[1].tap_changes[0].impedance_percent".into()
        )]
    );
    // The pairs: missing, twice, not i < j, out of range.
    let mut t = three();
    t["short_circuit"].as_array_mut().unwrap().pop();
    let d = diagnostics(&model(t));
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(
        (d[0].code, d[0].path.as_str()),
        ("E341", "components[1].short_circuit")
    );
    assert!(d[0].message.contains("[1, 2]"), "{}", d[0].message);
    for pair in [json!([0, 1]), json!([2, 1]), json!([1, 3]), json!([1, 1])] {
        let mut t = three();
        t["short_circuit"][2]["windings"] = pair.clone();
        let f = found(t);
        assert!(
            f.contains(&("E341", "components[1].short_circuit[2].windings".into())),
            "{pair}: {f:?}"
        );
        assert!(
            f.contains(&("E341", "components[1].short_circuit".into())),
            "{pair}: {f:?}"
        );
    }
}

#[test]
fn the_values_of_a_pair_are_checked_as_those_of_two_windings() {
    let mut t = three();
    t["short_circuit"][1]["impedance_percent"] = 0.0.into();
    t["short_circuit"][2]["base_power_mva"] = (-1.0).into();
    assert_eq!(
        found(t),
        [
            (
                "E130",
                "components[1].short_circuit[1].impedance_percent".into()
            ),
            (
                "E130",
                "components[1].short_circuit[2].base_power_mva".into()
            )
        ]
    );
    let mut t = three();
    t["short_circuit"][0]["resistance_percent"] = 2.0.into();
    assert_eq!(
        found(t),
        [(
            "E132",
            "components[1].short_circuit[0].resistance_percent".into()
        )]
    );
    let mut t = three();
    t["magnetizing_leakage"] = json!({"resistance_percent": -0.1, "reactance_percent": 0.5});
    assert_eq!(
        found(t),
        [(
            "E130",
            "components[1].magnetizing_leakage.resistance_percent".into()
        )]
    );
}

#[test]
fn e342_reactances_that_are_not_those_of_a_passive_transformer() {
    // sqrt(x01) + sqrt(x12) = sqrt(x02): on the boundary, not positive
    // definite. Any winding as winding 0 says the same.
    let mut t = three();
    for (k, z) in [(0, 2.0), (1, 18.0), (2, 8.0)] {
        t["short_circuit"][k]["impedance_percent"] = z.into();
        t["short_circuit"][k]["resistance_percent"] = 0.0.into();
    }
    assert_eq!(
        found(t.clone()),
        [("E342", "components[1].short_circuit".into())]
    );
    t["short_circuit"][1]["impedance_percent"] = 17.9.into();
    assert!(found(t.clone()).is_empty());
    t["short_circuit"][1]["impedance_percent"] = 18.1.into();
    assert_eq!(found(t), [("E342", "components[1].short_circuit".into())]);
    // The leakage in front of the magnetizing branch is less than what
    // winding 0 sees with the others short-circuited: 1 / (1^T X^-1 1),
    // 1.4423 percent for the negative star.
    let x = transformer(&three()).leakage_matrices().unwrap().reactance;
    let det = x[0][0] * x[1][1] - x[0][1] * x[1][0];
    let limit = 100.0 * det / (x[0][0] + x[1][1] - 2.0 * x[0][1]);
    let mut t = three();
    t["magnetizing_leakage"] = json!({"reactance_percent": limit * 0.999});
    assert!(found(t.clone()).is_empty(), "{:?}", found(t.clone()));
    t["magnetizing_leakage"] = json!({"reactance_percent": limit * 1.001});
    let d = diagnostics(&model(t));
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(
        (d[0].code, d[0].path.as_str()),
        (
            "E342",
            "components[1].magnetizing_leakage.reactance_percent"
        )
    );
    assert!(
        d[0].message.contains(&format!("{limit:.6}")),
        "{} {limit}",
        d[0].message
    );
}

/// The three-winding transformer of a public example network of a power-flow
/// tool: 110 / 20 / 10 kV, 40 / 15 / 25 MVA, 10.1 percent for every pair on
/// the smaller rating of its two windings, and pair losses whose star
/// equivalent has a negative resistance on the low-voltage side.
fn pair_losses() -> Value {
    json!({"type": "transformer", "name": "T1",
           "windings": [["d0", "gnd"], ["d1", "gnd"], ["d2", "gnd"]],
           "rated_voltage_kv": [110.0, 20.0, 10.0], "rated_power_mva": 40.0, "rated_frequency_hz": 50.0,
           "short_circuit": [
               {"windings": [0, 1], "impedance_percent": 10.1, "resistance_percent": 0.2667, "base_power_mva": 15.0},
               {"windings": [1, 2], "impedance_percent": 10.1, "resistance_percent": 0.0333, "base_power_mva": 15.0},
               {"windings": [0, 2], "impedance_percent": 10.1, "resistance_percent": 0.04, "base_power_mva": 25.0}]})
}

#[test]
fn w340_resistances_that_are_not_passive_are_run_with_their_time_constant() {
    let d = diagnostics(&model(pair_losses()));
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(
        (d[0].code, d[0].path.as_str()),
        ("W340", "components[1].short_circuit")
    );
    // All three windings short-circuited: -L^-1 R has the eigenvalue
    // +2.2084 / s, a time constant of 0.4528 s.
    assert!(
        d[0].message.contains("time constant 0.452"),
        "{}",
        d[0].message
    );
    // Not with resistances of the windings (r_ij = r_i + r_j).
    assert!(found(three()).is_empty());
    // Behind the leakage in front of the magnetizing branch, a resistance
    // larger than that of the pairs leaves a block that is not passive.
    let mut t = three();
    t["magnetizing_leakage"] = json!({"resistance_percent": 0.45, "reactance_percent": 0.5});
    assert_eq!(
        found(t),
        [(
            "W340",
            "components[1].magnetizing_leakage.resistance_percent".into()
        )]
    );
}

#[test]
fn a_measurement_reads_the_current_of_any_winding() {
    let mut m = model(three());
    m["controls"] = json!([{"type": "measurement", "name": "i2",
        "quantity": {"type": "branch_current", "component": "T1", "terminal": 2}}]);
    assert!(diagnostics(&m).is_empty(), "{:#?}", diagnostics(&m));
    m["controls"][0]["quantity"]["terminal"] = 3.into();
    let d = diagnostics(&m);
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].code, "E173");
    assert!(d[0].hint.contains("I(T1.2)"), "{}", d[0].hint);
}
