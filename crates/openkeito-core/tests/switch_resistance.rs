//! Verification of `switch.on_resistance_ohm` and `switch.off_resistance_ohm`
//! (format 0.13, #66) against equivalent ideal-switch + resistor circuits,
//! steady-state initialization, frequency scans, and W271 absence.

mod common;

use common::run_model;
use openkeito_core::{Complex64, FrequencyScanner};
use serde_json::{json, Value};

/// Builds a switch with `on` and `off` resistances, and an equivalent circuit
/// made of an ideal switch plus series/parallel resistors:
/// - Both finite (R_on > 0, R_off < inf): R_par = R_off across [a, b],
///   ideal switch in series with R_ser = R_on * R_off / (R_off - R_on).
/// - R_on > 0, R_off = None: ideal switch in series with R_on.
/// - R_on = 0, R_off < inf: R_off in parallel with ideal switch.
/// - R_on = 0, R_off = None: ideal switch alone.
#[allow(clippy::too_many_arguments)]
fn pair_models(
    on: Option<f64>,
    off: Option<f64>,
    initially_closed: bool,
    close_time_s: Option<f64>,
    open_time_s: Option<f64>,
    open_at_current_zero: bool,
    method: &str,
    switching: &str,
) -> (Value, Value) {
    let mut sw = json!({
        "type": "switch",
        "name": "S1",
        "nodes": ["a", "b"],
        "initially_closed": initially_closed,
        "open_at_current_zero": open_at_current_zero,
    });
    if let Some(t) = close_time_s {
        sw["close_time_s"] = json!(t);
    }
    if let Some(t) = open_time_s {
        sw["open_time_s"] = json!(t);
    }
    if let Some(r) = on {
        sw["on_resistance_ohm"] = json!(r);
    }
    if let Some(r) = off {
        sw["off_resistance_ohm"] = json!(r);
    }

    let direct = json!({
        "format": "openkeito-model",
        "version": "0.13",
        "name": "direct_switch",
        "simulation": {
            "time_step_s": 1e-5,
            "end_time_s": 0.03,
            "method": method,
            "switching": switching,
        },
        "components": [
            {
                "type": "voltage_source",
                "name": "E1",
                "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0},
            },
            sw,
            {"type": "resistor", "name": "Rload", "nodes": ["b", "c"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "Lload", "nodes": ["c", "gnd"], "inductance_h": 0.02},
        ],
        "outputs": [
            {"type": "node_voltage", "node": "b"},
            {"type": "branch_current", "component": "S1"},
            {"type": "branch_current", "component": "Rload"},
        ],
    });

    let r_on = on.unwrap_or(0.0);
    let mut ref_comps = vec![json!({
        "type": "voltage_source",
        "name": "E1",
        "nodes": ["a", "gnd"],
        "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0},
    })];
    let mut ideal_sw = json!({
        "type": "switch",
        "name": "S1",
        "nodes": if r_on > 0.0 { json!(["a", "m"]) } else { json!(["a", "b"]) },
        "initially_closed": initially_closed,
        "open_at_current_zero": open_at_current_zero,
    });
    if let Some(t) = close_time_s {
        ideal_sw["close_time_s"] = json!(t);
    }
    if let Some(t) = open_time_s {
        ideal_sw["open_time_s"] = json!(t);
    }
    ref_comps.push(ideal_sw);
    if r_on > 0.0 {
        let r_ser = match off {
            Some(r_off) => r_on * r_off / (r_off - r_on),
            None => r_on,
        };
        ref_comps.push(json!({
            "type": "resistor",
            "name": "Rser",
            "nodes": ["m", "b"],
            "resistance_ohm": r_ser,
        }));
    }
    if let Some(r_off) = off {
        ref_comps.push(json!({
            "type": "resistor",
            "name": "Rpar",
            "nodes": ["a", "b"],
            "resistance_ohm": r_off,
        }));
    }
    ref_comps.push(
        json!({"type": "resistor", "name": "Rload", "nodes": ["b", "c"], "resistance_ohm": 10.0}),
    );
    ref_comps.push(
        json!({"type": "inductor", "name": "Lload", "nodes": ["c", "gnd"], "inductance_h": 0.02}),
    );

    let mut ref_outputs = vec![
        json!({"type": "node_voltage", "node": "b"}),
        json!({"type": "branch_current", "component": "S1"}),
        json!({"type": "branch_current", "component": "Rload"}),
    ];
    if off.is_some() {
        ref_outputs.push(json!({"type": "branch_current", "component": "Rpar"}));
    }
    let reference = json!({
        "format": "openkeito-model",
        "version": "0.13",
        "name": "ref_switch",
        "simulation": {
            "time_step_s": 1e-5,
            "end_time_s": 0.03,
            "method": method,
            "switching": switching,
        },
        "components": ref_comps,
        "outputs": ref_outputs,
    });

    (direct, reference)
}

#[test]
fn switch_with_resistances_matches_equivalent_ideal_switch_and_resistors() {
    // 1) Closing and chopping open (open_at_current_zero = false): all cases
    //    must match to floating-point rounding across methods and switching modes.
    let cases = [
        ("default", None, None),
        ("explicit_zero_on", Some(0.0), None),
        ("on_only", Some(2.0), None),
        ("off_only", None, Some(50.0)),
        ("both_moderate", Some(2.0), Some(50.0)),
        ("both_typical", Some(1e-3), Some(1e6)),
    ];
    for (label, on, off) in cases {
        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                let (mut m_dir, m_ref) = pair_models(
                    on,
                    off,
                    false,
                    Some(0.00234),
                    Some(0.01567),
                    false,
                    method,
                    switching,
                );
                let r_dir = run_model(&m_dir);
                let r_ref = run_model(&m_ref);
                // Also verify sparse LU (exercises `Switch::structure` for all 4 combinations).
                if method == "2s-dirk" && switching == "grid" {
                    m_dir["simulation"]["linear_solver"] = json!("sparse");
                    let r_sparse = run_model(&m_dir);
                    let vb_s = r_sparse.col("V(b)");
                    let vb_d0 = r_dir.col("V(b)");
                    let sparse_diff = r_dir
                        .rows
                        .iter()
                        .zip(&r_sparse.rows)
                        .map(|(a, b)| (a[vb_d0] - b[vb_s]).abs())
                        .fold(0.0_f64, f64::max);
                    let scale = r_dir
                        .rows
                        .iter()
                        .map(|a| a[vb_d0].abs())
                        .fold(1.0_f64, f64::max);
                    assert!(
                        sparse_diff <= 1e-11 * scale,
                        "{label} sparse diff={sparse_diff:e} (scale {scale:e})"
                    );
                }
                assert_eq!(
                    r_dir.rows.len(),
                    r_ref.rows.len(),
                    "{label} {method} {switching}"
                );
                assert_eq!(
                    r_dir.stats.events.len(),
                    r_ref.stats.events.len(),
                    "{label} {method} {switching}: {:?} vs {:?}",
                    r_dir.stats.events,
                    r_ref.stats.events
                );
                let vb_d = r_dir.col("V(b)");
                let is_d = r_dir.col("I(S1)");
                let il_d = r_dir.col("I(Rload)");
                let vb_r = r_ref.col("V(b)");
                let is_r = r_ref.col("I(S1)");
                let il_r = r_ref.col("I(Rload)");
                let ip_r = off.map(|_| r_ref.col("I(Rpar)"));

                let mut max_v_diff = 0.0_f64;
                let mut max_i_diff = 0.0_f64;
                let mut v_scale = 1.0_f64;
                let mut i_scale = 1.0_f64;
                for (rd, rr) in r_dir.rows.iter().zip(&r_ref.rows) {
                    v_scale = v_scale.max(rr[vb_r].abs());
                    max_v_diff = max_v_diff.max((rd[vb_d] - rr[vb_r]).abs());
                    let i_ref_total = rr[is_r] + ip_r.map_or(0.0, |c| rr[c]);
                    i_scale = i_scale.max(i_ref_total.abs()).max(rr[il_r].abs());
                    max_i_diff = max_i_diff
                        .max((rd[is_d] - i_ref_total).abs())
                        .max((rd[il_d] - rr[il_r]).abs());
                }
                if on.unwrap_or(0.0) == 0.0 && off.is_none() {
                    assert_eq!(max_v_diff, 0.0, "{label} must be bit-identical");
                    assert_eq!(max_i_diff, 0.0, "{label} must be bit-identical");
                } else {
                    // For 1e-3 / 1e6 (ratio 1e9) chopping an inductor, the
                    // intermediate half-step spikes to ~20 kV, so double-precision
                    // rounding relative to the 100 V steady-state scale is ~1e-7.
                    let tol = if label == "both_typical" { 1e-7 } else { 1e-10 };
                    assert!(
                        max_v_diff <= tol * v_scale,
                        "{label} {method} {switching}: max_v_diff={max_v_diff:e} (scale {v_scale:e})"
                    );
                    assert!(
                        max_i_diff <= tol * i_scale,
                        "{label} {method} {switching}: max_i_diff={max_i_diff:e} (scale {i_scale:e})"
                    );
                }
            }
        }
    }

    // 2) Current-zero interruption (open_at_current_zero = true): on_only,
    //    off_only and typical (1e-3 / 1e6) open at the current zero under both
    //    2S-DIRK and the trapezoidal rule.
    for (label, on, off) in [
        ("on_only", Some(1e-3), None),
        ("off_only", None, Some(1e6)),
        ("both_typical", Some(1e-3), Some(1e6)),
    ] {
        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                let (m_dir, m_ref) =
                    pair_models(on, off, true, None, Some(0.005), true, method, switching);
                let r_dir = run_model(&m_dir);
                let r_ref = run_model(&m_ref);
                assert_eq!(r_dir.stats.events.len(), 1, "{label} {method} {switching}");
                assert_eq!(r_ref.stats.events.len(), 1, "{label} {method} {switching}");
                assert_eq!(r_dir.stats.events[0].action, "open");
                assert!(
                    (r_dir.stats.events[0].time_s - r_ref.stats.events[0].time_s).abs() < 1e-10,
                    "{label} {method} {switching}: {:?} vs {:?}",
                    r_dir.stats.events[0],
                    r_ref.stats.events[0]
                );
                let il_d = r_dir.col("I(Rload)");
                let il_r = r_ref.col("I(Rload)");
                let max_diff = r_dir
                    .rows
                    .iter()
                    .zip(&r_ref.rows)
                    .map(|(a, b)| (a[il_d] - b[il_r]).abs())
                    .fold(0.0_f64, f64::max);
                assert!(
                    max_diff < 1e-8,
                    "{label} {method} {switching}: max_diff={max_diff:e}"
                );
            }
        }
    }
}

#[test]
fn switch_with_resistances_works_in_steady_state_and_scan_and_never_emits_w271() {
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let r_load = 10.0;
    let l_load = 0.02;
    // E1 is sin(w t), whose RMS phasor is -j * 100 kV / sqrt(2).
    let v_phasor = Complex64::new(0.0, -100_000.0 / 2.0_f64.sqrt());

    // Cover all resistance modes: both (pure conductance), off_only (ideal closed +
    // conductance open), and on_only (conductance closed + ideal open).
    let configs = [
        ("both_closed", Some(2.0), Some(50.0), true, Some(2.0)),
        ("both_open", Some(2.0), Some(50.0), false, Some(50.0)),
        ("off_only_closed", Some(0.0), Some(50.0), true, Some(0.0)),
        ("off_only_open", Some(0.0), Some(50.0), false, Some(50.0)),
        ("on_only_closed", Some(2.0), None, true, Some(2.0)),
        ("on_only_open", Some(2.0), None, false, None),
    ];

    for (label, on, off, initially_closed, effective_r) in configs {
        let mut sw = json!({
            "type": "switch",
            "name": "S1",
            "nodes": ["a", "b"],
            "initially_closed": initially_closed,
        });
        if let Some(r) = on {
            sw["on_resistance_ohm"] = json!(r);
        }
        if let Some(r) = off {
            sw["off_resistance_ohm"] = json!(r);
        }
        let model = json!({
            "format": "openkeito-model",
            "version": "0.13",
            "name": "sw_steady_scan",
            "simulation": {
                "time_step_s": 2e-5,
                "end_time_s": 0.02,
                "initialization": "steady_state",
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "E1",
                    "nodes": ["a", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100_000.0, "frequency_hz": 50.0},
                },
                sw,
                {"type": "resistor", "name": "R1", "nodes": ["b", "c"], "resistance_ohm": r_load},
                {"type": "inductor", "name": "L1", "nodes": ["c", "gnd"], "inductance_h": l_load},
            ],
            "outputs": [
                {"type": "node_voltage", "node": "b"},
                {"type": "branch_current", "component": "S1"},
            ],
            "frequency_scan": {
                "frequencies_hz": [50.0, 250.0],
                "nodes": ["b"],
            },
        });
        let r = run_model(&model);
        let init = r.stats.initialization.as_ref().expect("steady state");
        assert!(
            init.relative_voltage_deviation < 1e-4,
            "{label}: {}",
            init.relative_voltage_deviation
        );
        // W271 is only for diode/controlled_switch/thyristor defaults, never switch.
        assert!(
            !r.stats.warnings.iter().any(|w| w.code == "W271"),
            "{label}: unexpected W271: {:?}",
            r.stats.warnings
        );
        // Check full complex phasor (magnitude AND phase) of I(S1).
        let i_sw = r.steady("I(S1)");
        match effective_r {
            Some(r_sw) => {
                let z_tot = Complex64::new(r_sw + r_load, w * l_load);
                let i_expected = v_phasor / z_tot;
                assert!(
                    (i_sw - i_expected).norm() / i_expected.norm() < 1e-12,
                    "{label}: {i_sw} vs {i_expected}"
                );
            }
            None => {
                assert!(i_sw.norm() < 1e-12, "{label}: expected 0 A, got {i_sw}");
            }
        }

        // Frequency scan at node b: E1 is shorted to gnd, so Z(b) = r_sw || z_rl
        // (or just z_rl when open with no off_resistance_ohm, and 0 when ideal short).
        let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
        let scanner = FrequencyScanner::from_model(&loaded.model).expect("scan builds");
        let cols: Vec<String> = scanner.columns().iter().map(|c| c.name.clone()).collect();
        let col_idx = cols.iter().position(|c| c == "Zmag(b)").expect("Zmag(b)");
        let mut scan_rows = Vec::new();
        scanner
            .run(|f, v| {
                scan_rows.push((f, v.to_vec()));
                Ok(())
            })
            .unwrap();
        for (idx, &f) in [50.0_f64, 250.0].iter().enumerate() {
            let z_rl = Complex64::new(r_load, 2.0 * std::f64::consts::PI * f * l_load);
            let z_expected = match effective_r {
                Some(0.0) => Complex64::ZERO,
                Some(r_sw) => {
                    let z_sw = Complex64::new(r_sw, 0.0);
                    (z_sw * z_rl) / (z_sw + z_rl)
                }
                None => z_rl,
            };
            let mag = scan_rows[idx].1[col_idx].expect("nonsingular");
            let deg = scan_rows[idx].1[col_idx + 1].expect("nonsingular");
            let z_got = Complex64::from_polar(mag, deg.to_radians());
            let scale = z_expected.norm().max(1.0);
            assert!(
                (z_got - z_expected).norm() / scale < 1e-12,
                "{label} f={f}: {z_got} vs {z_expected}"
            );
        }
    }
}

#[test]
fn switch_with_resistances_works_with_control_measurement_and_divided_circuit() {
    // 1) Control measurement of branch_current on switches with finite on/off resistances.
    for (label, on, off) in [
        ("off_only", Some(0.0), Some(100.0)),
        ("both", Some(2.0), Some(100.0)),
    ] {
        let mut sw = json!({
            "type": "switch",
            "name": "S1",
            "nodes": ["a", "b"],
            "initially_closed": false,
            "close_time_s": 5e-4,
            "open_time_s": 1e-3,
            "open_at_current_zero": false,
        });
        if let Some(r) = on {
            sw["on_resistance_ohm"] = json!(r);
        }
        if let Some(r) = off {
            sw["off_resistance_ohm"] = json!(r);
        }
        let model = json!({
            "format": "openkeito-model",
            "version": "0.13",
            "name": "sw_ctrl_meas",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 1.5e-3},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                sw,
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            ],
            "controls": [
                {"type": "measurement", "name": "i_meas", "quantity": {"type": "branch_current", "component": "S1"}},
                {"type": "gain", "name": "i_scaled", "input": "i_meas", "gain": 2.0},
            ],
            "outputs": [
                {"type": "branch_current", "component": "S1"},
                {"type": "signal", "signal": "i_scaled"},
            ],
        });
        let r = run_model(&model);
        let isw = r.col("I(S1)");
        let sig = r.col("S(i_scaled)");
        for (idx, row) in r.rows.iter().enumerate() {
            assert!(
                (row[sig] - 2.0 * row[isw]).abs() < 1e-12,
                "{label} row {idx}: sig={} vs 2*I(S1)={}",
                row[sig],
                2.0 * row[isw]
            );
        }
    }

    // 2) Resistance-equipped switch inside a divided circuit (Bergeron line).
    let divided_model = |partitioning: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.13",
            "name": "sw_divided",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 5e-4,
                "partitioning": partitioning,
            },
            "components": [
                {
                    "type": "three_phase_source",
                    "name": "G1",
                    "bus": "b1",
                    "line_voltage_rms_v": 66e3,
                    "frequency_hz": 50.0,
                    "impedance": {"type": "sequence", "r1_ohm": 1.0, "l1_h": 0.01, "r0_ohm": 3.0, "l0_h": 0.03},
                },
                {
                    "type": "bergeron_line",
                    "name": "L1",
                    "buses": ["b1", "b2"],
                    "length_km": 30.0,
                    "per_km": {
                        "type": "sequence",
                        "r1_ohm_per_km": 0.05,
                        "l1_h_per_km": 1e-3,
                        "c1_f_per_km": 1e-8,
                        "r0_ohm_per_km": 0.2,
                        "l0_h_per_km": 3e-3,
                        "c0_f_per_km": 5e-9,
                    },
                },
                {
                    "type": "switch",
                    "name": "S2a",
                    "nodes": ["b2.a", "load_a"],
                    "initially_closed": false,
                    "close_time_s": 2e-4,
                    "on_resistance_ohm": 0.5,
                    "off_resistance_ohm": 1e5,
                },
                {"type": "resistor", "name": "R2a", "nodes": ["load_a", "gnd"], "resistance_ohm": 100.0},
                {"type": "resistor", "name": "R2b", "nodes": ["b2.b", "gnd"], "resistance_ohm": 100.0},
                {"type": "resistor", "name": "R2c", "nodes": ["b2.c", "gnd"], "resistance_ohm": 100.0},
            ],
            "outputs": [
                {"type": "node_voltage", "node": "load_a"},
                {"type": "branch_current", "component": "S2a"},
            ],
        })
    };
    let r_div = run_model(&divided_model("every_line"));
    let r_one = run_model(&divided_model("off"));
    assert!(r_div.stats.parts >= 2, "parts={}", r_div.stats.parts);
    let col_i_d = r_div.col("I(S2a)");
    let col_i_o = r_one.col("I(S2a)");
    let scale = r_one
        .rows
        .iter()
        .map(|row| row[col_i_o].abs())
        .fold(1.0_f64, f64::max);
    let max_diff = r_div
        .rows
        .iter()
        .zip(&r_one.rows)
        .map(|(a, b)| (a[col_i_d] - b[col_i_o]).abs())
        .fold(0.0_f64, f64::max);
    assert!(
        max_diff < 1e-11 * scale,
        "divided vs single diff={max_diff:e} (scale {scale:e})"
    );
}
