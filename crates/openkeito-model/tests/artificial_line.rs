//! Artificial one-step travelling-wave lines (`artificial_line: true`,
//! format "0.24") on `inductor` and `coupled_rl`: congruence simultaneous
//! diagonalization and diagnostics E102, E141, E184, E350, W230, W350, W351.

use openkeito_model::{artificial_line_modes, load_str, Diagnostic, Severity};
use serde_json::{json, Value};

fn validate_json(model: &Value) -> (bool, Vec<Diagnostic>) {
    match load_str(&model.to_string()) {
        Ok(loaded) => (true, loaded.warnings),
        Err(diags) => (false, diags),
    }
}

fn codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags.iter().map(|d| d.code).collect()
}

fn error_codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

fn warning_codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.code)
        .collect()
}

fn single_phase_model(version: &str, l_extra: Value, sim_extra: Value) -> Value {
    let mut inductor = json!({
        "type": "inductor",
        "name": "L1",
        "nodes": ["n1", "n2"],
        "inductance_h": 0.01,
        "artificial_line": true
    });
    for (k, v) in l_extra.as_object().unwrap() {
        inductor[k] = v.clone();
    }
    let mut sim = json!({
        "time_step_s": 1e-5,
        "end_time_s": 1e-3
    });
    for (k, v) in sim_extra.as_object().unwrap() {
        sim[k] = v.clone();
    }
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": sim,
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            inductor,
            {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 10.0}
        ],
        "outputs": [
            {"type": "node_voltage", "node": "n2"},
            {"type": "branch_current", "component": "L1"}
        ]
    })
}

fn three_phase_model(version: &str, rl_extra: Value, sim_extra: Value) -> Value {
    let mut rl = json!({
        "type": "coupled_rl",
        "name": "TIE",
        "buses": ["b1", "b2"],
        "impedance": {
            "type": "sequence",
            "r1_ohm": 0.5,
            "l1_h": 0.01,
            "r0_ohm": 1.5,
            "l0_h": 0.03
        },
        "artificial_line": true
    });
    for (k, v) in rl_extra.as_object().unwrap() {
        rl[k] = v.clone();
    }
    let mut sim = json!({
        "time_step_s": 1e-5,
        "end_time_s": 1e-3
    });
    for (k, v) in sim_extra.as_object().unwrap() {
        sim[k] = v.clone();
    }
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": sim,
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1",
             "line_voltage_rms_v": 10000.0, "frequency_hz": 50.0},
            rl,
            {"type": "three_phase_load", "name": "LD1", "bus": "b2",
             "rated_voltage_kv": 10.0, "rated_frequency_hz": 50.0,
             "active_power_mw": 1.0, "reactive_power_mvar": 0.2}
        ],
        "outputs": [
            {"type": "bus_voltage", "bus": "b2"},
            {"type": "branch_current", "component": "TIE"}
        ]
    })
}

#[test]
#[allow(clippy::needless_range_loop)]
fn congruence_diagonalization_is_exact_for_asymmetric_three_phase_matrices() {
    let r = vec![
        vec![1.2, 0.3, 0.1],
        vec![0.3, 2.5, 0.45],
        vec![0.1, 0.45, 0.8],
    ];
    let l = vec![
        vec![0.015, 0.004, 0.002],
        vec![0.004, 0.022, 0.006],
        vec![0.002, 0.006, 0.011],
    ];
    let h = 20e-6;
    let modes = artificial_line_modes(&r, &l, h).expect("modes exist");
    assert_eq!(modes.modes.len(), 3);
    assert_eq!(modes.resistance_coupling, 0.0);
    let w = &modes.transform;

    // Verify W * L * W^T = diag(L_k) and W * R * W^T = diag(R_k).
    let mut wlwt = vec![vec![0.0; 3]; 3];
    let mut wrwt = vec![vec![0.0; 3]; 3];
    for i in 0..3 {
        let row_norm: f64 = w[i].iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!((row_norm - 1.0).abs() < 1e-14, "row {i} norm = {row_norm}");
        assert_eq!(modes.modes[i].travel_time_s, h);
        for j in 0..3 {
            let mut sl = 0.0;
            let mut sr = 0.0;
            for p in 0..3 {
                for q in 0..3 {
                    sl += w[i][p] * l[p][q] * w[j][q];
                    sr += w[i][p] * r[p][q] * w[j][q];
                }
            }
            wlwt[i][j] = sl;
            wrwt[i][j] = sr;
        }
    }
    for i in 0..3 {
        let l_k = modes.modes[i].surge_impedance_ohm * h;
        let r_k = modes.modes[i].resistance_ohm;
        assert!(
            (wlwt[i][i] - l_k).abs() <= 1e-13 * l_k,
            "L diag {i}: {} vs {l_k}",
            wlwt[i][i]
        );
        assert!(
            (wrwt[i][i] - r_k).abs() <= 1e-13 * r_k.max(1.0),
            "R diag {i}: {} vs {r_k}",
            wrwt[i][i]
        );
        for j in 0..3 {
            if i != j {
                assert!(
                    wlwt[i][j].abs() <= 1e-13,
                    "L offdiag ({i},{j}) = {}",
                    wlwt[i][j]
                );
                assert!(
                    wrwt[i][j].abs() <= 1e-13,
                    "R offdiag ({i},{j}) = {}",
                    wrwt[i][j]
                );
            }
        }
    }

    // Verify L * C_phase = h^2 * I_3, where C_phase = W^T * diag(h / Zc_k) * W.
    let mut c_phase = vec![vec![0.0; 3]; 3];
    for p in 0..3 {
        for q in 0..3 {
            for k in 0..3 {
                let c_k = h / modes.modes[k].surge_impedance_ohm;
                c_phase[p][q] += w[k][p] * c_k * w[k][q];
            }
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            let prod: f64 = (0..3).map(|k| l[i][k] * c_phase[k][j]).sum();
            let want = if i == j { h * h } else { 0.0 };
            assert!(
                (prod - want).abs() <= 1e-13 * h * h,
                "(L * C_phase)[{i},{j}] = {prod:e} vs {want:e}"
            );
        }
    }
}

#[test]
fn artificial_line_requires_format_0_24() {
    for (name, m) in [
        ("inductor", single_phase_model("0.23", json!({}), json!({}))),
        (
            "coupled_rl",
            three_phase_model("0.23", json!({}), json!({})),
        ),
    ] {
        let (ok, d) = validate_json(&m);
        assert!(!ok, "{name} should fail at 0.23");
        assert_eq!(codes(&d), ["E102"], "{name}: {d:#?}");
        assert!(d[0].hint.contains("0.24"), "{name}: {}", d[0].hint);
    }

    // Explicit false is the default and allowed in older versions without E102.
    let m_false = single_phase_model("0.23", json!({"artificial_line": false}), json!({}));
    let (ok, d) = validate_json(&m_false);
    assert!(ok && d.is_empty(), "{d:#?}");
}

#[test]
fn valid_artificial_line_emits_mandatory_w350_with_quantitative_details_and_hint() {
    for (name, m) in [
        ("inductor", single_phase_model("0.24", json!({}), json!({}))),
        (
            "coupled_rl",
            three_phase_model("0.24", json!({}), json!({})),
        ),
    ] {
        let (ok, d) = validate_json(&m);
        assert!(ok, "{name}: {d:#?}");
        assert_eq!(warning_codes(&d), ["W350"], "{name}: {d:#?}");
        let w = &d[0];
        assert!(w.message.contains("1-step travel time"), "{}", w.message);
        assert!(w.message.contains("capacitance"), "{}", w.message);
        assert!(w.message.contains("self-resonance"), "{}", w.message);
        assert!(w.message.contains("quarter-wave"), "{}", w.message);
        assert!(w.message.contains("<= 1%"), "{}", w.message);
        assert!(
            w.hint.contains("Remove \"artificial_line\"") && w.hint.contains("time_step_s"),
            "{}",
            w.hint
        );
        assert!(
            w.hint.contains("neighbouring network") && w.hint.contains("resonance"),
            "{}",
            w.hint
        );
        assert!(
            w.hint.contains("PWM") && w.hint.contains("switching_by_parts"),
            "{}",
            w.hint
        );
    }
}

#[test]
fn w351_warns_when_partitioning_is_off_or_parallel_path_prevents_decoupling() {
    // 1. partitioning: "off"
    let m_off = single_phase_model("0.24", json!({}), json!({"partitioning": "off"}));
    let (ok, d) = validate_json(&m_off);
    assert!(ok, "{d:#?}");
    assert_eq!(warning_codes(&d), ["W350", "W351"], "{d:#?}");
    assert!(d[1].message.contains("\"off\""), "{}", d[1].message);

    // 2. Parallel non-decoupled resistor between n1 and n2 (single-phase)
    let mut m_par = single_phase_model("0.24", json!({}), json!({}));
    m_par["components"].as_array_mut().unwrap().push(json!({
        "type": "resistor",
        "name": "Rpar",
        "nodes": ["n1", "n2"],
        "resistance_ohm": 100.0
    }));
    let (ok, d) = validate_json(&m_par);
    assert!(ok, "{d:#?}");
    assert_eq!(warning_codes(&d), ["W350", "W351"], "{d:#?}");
    assert!(d[1].message.contains("same part"), "{}", d[1].message);

    // 3. Parallel non-decoupled coupled_rl between b1 and b2 (three-phase)
    let mut m_par3 = three_phase_model("0.24", json!({}), json!({}));
    m_par3["components"].as_array_mut().unwrap().push(json!({
        "type": "coupled_rl",
        "name": "TIE_PAR",
        "buses": ["b1", "b2"],
        "impedance": {
            "type": "sequence",
            "r1_ohm": 1.0,
            "l1_h": 0.02,
            "r0_ohm": 2.0,
            "l0_h": 0.04
        }
    }));
    let (ok, d) = validate_json(&m_par3);
    assert!(ok, "{d:#?}");
    assert_eq!(warning_codes(&d), ["W350", "W351"], "{d:#?}");
}

#[test]
fn w230_warns_when_series_resistance_exceeds_surge_impedance() {
    // h = 10 us, l1 = 1e-4 H -> Zc1 = 10 ohm; r1 = 15 ohm > Zc1 -> W230.
    let m_lossy = three_phase_model(
        "0.24",
        json!({
            "impedance": {
                "type": "sequence",
                "r1_ohm": 15.0,
                "l1_h": 1e-4,
                "r0_ohm": 5.0,
                "l0_h": 3e-4
            }
        }),
        json!({}),
    );
    let (ok, d) = validate_json(&m_lossy);
    assert!(ok, "{d:#?}");
    assert_eq!(warning_codes(&d), ["W350", "W230"], "{d:#?}");

    // Same impedance with smaller time step (h = 1 us -> Zc1 = 100 ohm > r1): no W230.
    let m_fine = three_phase_model(
        "0.24",
        json!({
            "impedance": {
                "type": "sequence",
                "r1_ohm": 15.0,
                "l1_h": 1e-4,
                "r0_ohm": 5.0,
                "l0_h": 3e-4
            }
        }),
        json!({"time_step_s": 1e-6}),
    );
    let (ok, d) = validate_json(&m_fine);
    assert!(ok, "{d:#?}");
    assert_eq!(warning_codes(&d), ["W350"], "{d:#?}");
}

#[test]
fn e350_rejects_shunt_branches_impedance_changes_initial_current_and_zero_state() {
    // 1. Shunt inductor (to gnd)
    let m_shunt = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "inductor", "name": "Lshunt", "nodes": ["n1", "gnd"],
             "inductance_h": 0.01, "artificial_line": true}
        ]
    });
    let (ok, d) = validate_json(&m_shunt);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    // 2. Shunt coupled_rl (to gnd)
    let m_shunt3 = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1",
             "line_voltage_rms_v": 10000.0, "frequency_hz": 50.0},
            {"type": "coupled_rl", "name": "RLshunt", "buses": ["b1", "gnd"],
             "impedance": {"type": "sequence", "r1_ohm": 1.0, "l1_h": 0.01, "r0_ohm": 2.0, "l0_h": 0.03},
             "artificial_line": true}
        ]
    });
    let (ok, d) = validate_json(&m_shunt3);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    // 3. coupled_rl with impedance_changes
    let m_changes = three_phase_model(
        "0.24",
        json!({
            "impedance_changes": [{
                "time_s": 5e-4,
                "impedance": {"type": "sequence", "r1_ohm": 1.0, "l1_h": 0.02, "r0_ohm": 3.0, "l0_h": 0.05}
            }]
        }),
        json!({}),
    );
    let (ok, d) = validate_json(&m_changes);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    // 4. inductor with non-zero initial_current_a
    let m_ic = single_phase_model("0.24", json!({"initial_current_a": 2.5}), json!({}));
    let (ok, d) = validate_json(&m_ic);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    // 5. inductor and coupled_rl with initialization: "zero_state"
    let m_zs = single_phase_model(
        "0.24",
        json!({"initialization": "zero_state"}),
        json!({"initialization": "steady_state"}),
    );
    let (ok, d) = validate_json(&m_zs);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    let m_zs3 = three_phase_model(
        "0.24",
        json!({"initialization": "zero_state"}),
        json!({"initialization": "steady_state"}),
    );
    let (ok, d) = validate_json(&m_zs3);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");

    // 6. Extreme inductance causing non-finite Zc = L / h (decomposition failure)
    let m_ovf = single_phase_model("0.24", json!({"inductance_h": 1e305}), json!({}));
    let (ok, d) = validate_json(&m_ovf);
    assert!(!ok);
    assert_eq!(error_codes(&d), ["E350"], "{d:#?}");
}

#[test]
fn e184_rejects_artificial_line_on_dc_part_of_steady_state() {
    let m_dc = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {
            "time_step_s": 1e-5,
            "end_time_s": 1e-3,
            "initialization": "steady_state"
        },
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "dc", "value": 100.0}},
            {"type": "inductor", "name": "L1", "nodes": ["n1", "n2"],
             "inductance_h": 0.01, "artificial_line": true},
            {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 10.0}
        ]
    });
    let (ok, d) = validate_json(&m_dc);
    assert!(!ok);
    assert!(error_codes(&d).contains(&"E184"), "{d:#?}");
}

#[test]
fn e141_is_not_hidden_by_artificial_line_shunt_capacitance() {
    // Floating subcircuit connected only via an artificial-line inductor (no gnd anywhere on it).
    let m_float = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "Lfloat", "nodes": ["f1", "f2"],
             "inductance_h": 0.01, "artificial_line": true},
            {"type": "resistor", "name": "Rfloat", "nodes": ["f1", "f2"], "resistance_ohm": 100.0}
        ]
    });
    let (ok, d) = validate_json(&m_float);
    assert!(!ok);
    assert!(error_codes(&d).contains(&"E141"), "{d:#?}");
}

#[test]
fn artificial_line_modes_clamps_roundoff_negative_eigenvalues_and_rejects_indefinite_r() {
    let h = 20e-6;
    let l = vec![
        vec![0.015, 0.004, 0.002],
        vec![0.004, 0.022, 0.006],
        vec![0.002, 0.006, 0.011],
    ];

    // 1. Rank-1 positive semidefinite R (two exact zero eigenvalues; Jacobi
    //    may yield tiny negative roundoff ~ -1e-16) must succeed and clamp to 0.
    let v = [1.0, 2.0, -0.5];
    let r_psd: Vec<Vec<f64>> = (0..3)
        .map(|i| (0..3).map(|j| v[i] * v[j]).collect())
        .collect();
    let modes_psd = artificial_line_modes(&r_psd, &l, h).expect("rank-1 PSD R succeeds");
    assert_eq!(modes_psd.modes.len(), 3);
    assert!(modes_psd.modes.iter().all(|m| m.resistance_ohm >= 0.0));
    let zero_modes = modes_psd
        .modes
        .iter()
        .filter(|m| m.resistance_ohm <= 1e-12)
        .count();
    assert_eq!(zero_modes, 2, "two modes should have zero resistance");

    // 2. Tiny negative perturbation within MATRIX_TOLERANCE (1e-9), consistent
    //    with `definiteness_ok`, is clamped to 0.0.
    let r_tiny_neg = vec![vec![1.0, 1.0 + 1e-10], vec![1.0 + 1e-10, 1.0]];
    let l2 = vec![vec![0.01, 0.002], vec![0.002, 0.012]];
    let modes_tiny =
        artificial_line_modes(&r_tiny_neg, &l2, h).expect("tiny roundoff within tolerance clamps");
    assert!(modes_tiny.modes.iter().all(|m| m.resistance_ohm >= 0.0));
    assert!(modes_tiny.modes.iter().any(|m| m.resistance_ohm == 0.0));

    // 3. Genuinely indefinite R (negative eigenvalue well beyond MATRIX_TOLERANCE)
    //    must be rejected with None instead of silently clamping to 0.
    let r_indef = vec![vec![1.0, 1.0 + 1e-6], vec![1.0 + 1e-6, 1.0]];
    assert!(
        artificial_line_modes(&r_indef, &l2, h).is_none(),
        "indefinite R beyond tolerance must return None"
    );

    let r_neg_diag = vec![vec![-0.5, 0.0], vec![0.0, 1.0]];
    assert!(
        artificial_line_modes(&r_neg_diag, &l2, h).is_none(),
        "negative diagonal R must return None"
    );

    let r_only_tiny_neg = vec![vec![0.0, 0.0], vec![0.0, -1e-15]];
    assert!(
        artificial_line_modes(&r_only_tiny_neg, &l2, h).is_none(),
        "purely negative R must return None"
    );
}
