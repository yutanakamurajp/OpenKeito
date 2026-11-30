//! Regression tests for the `t = 0+` initial solution:
//! - #72: a large capacitor whose ends reach ground only through large
//!   resistances must not fail with a false E200 at `t = 0+`.
//! - #73: an impulse spike in the `t = 0+` solution must not poison the
//!   diode/thyristor switching thresholds for the rest of the run.

mod common;

use common::{run_model, try_run};
use openkeito_core::SimError;
use serde_json::{json, Value};

fn capacitor_weak_ground(
    capacitance_f: f64,
    initial_voltage_v: f64,
    h: f64,
    method: &str,
    solver: &str,
) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.10",
        "name": "c_weak_ground",
        "simulation": {
            "time_step_s": h,
            "end_time_s": 10.0 * h,
            "method": method,
            "linear_solver": solver,
        },
        "components": [
            {
                "type": "capacitor",
                "name": "C1",
                "nodes": ["a", "b"],
                "capacitance_f": capacitance_f,
                "initial_voltage_v": initial_voltage_v,
            },
            {"type": "resistor", "name": "Ra", "nodes": ["a", "gnd"], "resistance_ohm": 1e5},
            {"type": "resistor", "name": "Rb", "nodes": ["b", "gnd"], "resistance_ohm": 1e5},
        ],
        "outputs": [
            {"type": "node_voltage", "node": "a"},
            {"type": "node_voltage", "node": "b"},
        ],
    })
}

#[test]
fn large_capacitor_weakly_grounded_does_not_fail_at_t0() {
    for c in [1e-3, 5e-3] {
        for h in [1e-6, 1e-5] {
            for method in ["2s-dirk", "trapezoidal"] {
                for solver in ["dense", "sparse"] {
                    let r = run_model(&capacitor_weak_ground(c, 0.0, h, method, solver));
                    assert_eq!(r.rows.len(), 11, "c={c} h={h} {method} {solver}");
                    if c / h > 200.0 {
                        assert!(
                            r.stats.warnings.iter().any(|w| w.code == "W222"),
                            "c={c} h={h} {method} {solver}: expected W222, got {:?}",
                            r.stats.warnings
                        );
                    }
                    let vb = r.col("V(b)");
                    for row in &r.rows {
                        assert!(
                            row[vb].abs() < 1e-12,
                            "c={c} h={h} {method} {solver}: V(b)={}",
                            row[vb]
                        );
                    }
                }
            }
        }
    }

    // A normal circuit whose default t = 0+ interval succeeds must not emit W222.
    let normal = run_model(&capacitor_weak_ground(
        1e-6, 100.0, 1e-5, "2s-dirk", "dense",
    ));
    assert!(
        !normal.stats.warnings.iter().any(|w| w.code == "W222"),
        "unexpected W222 on well-conditioned circuit: {:?}",
        normal.stats.warnings
    );

    // With an initial voltage V0 = 100 V and symmetric 100 kΩ grounding resistors,
    // V(a) = +50 exp(-t/(2 R C)), V(b) = -50 exp(-t/(2 R C)).
    let c = 1e-3;
    let r_gnd = 1e5;
    let tau = 2.0 * r_gnd * c;
    for method in ["2s-dirk", "trapezoidal"] {
        let r = run_model(&capacitor_weak_ground(c, 100.0, 1e-6, method, "dense"));
        let va = r.col("V(a)");
        let vb = r.col("V(b)");
        for (step, (&t, row)) in r.t.iter().zip(&r.rows).enumerate() {
            let expected = 50.0 * (-t / tau).exp();
            // At t = 0+ the widened interval still has condition ~5e10 (5+ digits);
            // from the first regular step on, the condition is ~2e8 (8+ digits).
            let tol = if step == 0 { 1e-3 } else { 1e-5 };
            assert!(
                (row[va] - expected).abs() < tol,
                "{method} t={t}: V(a)={} vs {expected}",
                row[va]
            );
            assert!(
                (row[vb] + expected).abs() < tol,
                "{method} t={t}: V(b)={} vs {}",
                row[vb],
                -expected
            );
        }
    }
}

#[test]
fn ynd1_delta_filter_weakly_grounded_steady_state_starts() {
    let model = |method: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.11",
            "name": "ynd1_weak_ground",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 1e-3,
                "method": method,
                "initialization": "steady_state",
            },
            "components": [
                {
                    "type": "three_phase_source",
                    "name": "G",
                    "bus": "pcc",
                    "line_voltage_rms_v": 230_000.0,
                    "frequency_hz": 60.0,
                },
                {
                    "type": "three_phase_transformer",
                    "name": "TC",
                    "buses": ["pcc", "cvt"],
                    "vector_group": "YNd1",
                    "rated_voltage_kv": [230.0, 2.0],
                    "rated_power_mva": 100.0,
                    "rated_frequency_hz": 60.0,
                    "impedance_percent": 2.0,
                    "resistance_percent": 0.02,
                },
                {"type": "resistor", "name": "RGa", "nodes": ["cvt.a", "gnd"], "resistance_ohm": 1e5},
                {"type": "resistor", "name": "RGb", "nodes": ["cvt.b", "gnd"], "resistance_ohm": 1e5},
                {"type": "resistor", "name": "RGc", "nodes": ["cvt.c", "gnd"], "resistance_ohm": 1e5},
                {"type": "capacitor", "name": "CFa", "nodes": ["cvt.a", "cfa"], "capacitance_f": 5e-3},
                {"type": "resistor", "name": "RDa", "nodes": ["cfa", "cfn"], "resistance_ohm": 0.01},
                {"type": "capacitor", "name": "CFb", "nodes": ["cvt.b", "cfb"], "capacitance_f": 5e-3},
                {"type": "resistor", "name": "RDb", "nodes": ["cfb", "cfn"], "resistance_ohm": 0.01},
                {"type": "capacitor", "name": "CFc", "nodes": ["cvt.c", "cfc"], "capacitance_f": 5e-3},
                {"type": "resistor", "name": "RDc", "nodes": ["cfc", "cfn"], "resistance_ohm": 0.01},
                {"type": "resistor", "name": "RGN", "nodes": ["cfn", "gnd"], "resistance_ohm": 1e5},
            ],
            "outputs": [{"type": "bus_voltage", "bus": "cvt"}],
        })
    };

    for method in ["2s-dirk", "trapezoidal"] {
        let r = run_model(&model(method));
        assert_eq!(r.rows.len(), 101, "{method}");
        assert!(
            r.stats.warnings.iter().any(|w| w.code == "W222"),
            "{method}: expected W222, got {:?}",
            r.stats.warnings
        );
        assert!(
            !r.stats.warnings.iter().any(|w| w.code == "W220"),
            "{method}: unexpected W220: {:?}",
            r.stats.warnings
        );
        let init = r.stats.initialization.as_ref().expect("steady state");
        assert!(
            init.relative_voltage_deviation < 1e-4,
            "{method}: deviation {}",
            init.relative_voltage_deviation
        );
    }
}

#[test]
fn truly_singular_circuit_still_reports_e200_at_t0() {
    // A vccs whose negative conductance exactly cancels R2 leaves V(b)
    // undetermined at every stage coefficient (including alpha_regular).
    let model = json!({
        "format": "openkeito-model",
        "version": "0.10",
        "name": "singular_t0",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "resistor", "name": "R1", "nodes": ["a", "gnd"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            {"type": "vccs", "name": "G1", "control": ["b", "gnd"], "output": ["b", "gnd"], "transconductance_s": -0.1},
        ],
        "outputs": [{"type": "node_voltage", "node": "b"}],
    });
    let err = match try_run(&model) {
        Err(e) => e,
        Ok(_) => panic!("expected Singular at t = 0"),
    };
    match &err {
        SimError::Singular { time_s, .. } => assert_eq!(*time_s, 0.0),
        other => panic!("expected Singular at t = 0, got {other:?}"),
    }
    assert_eq!(err.to_diagnostic().code, "E200");
}

#[test]
fn t0_voltage_spike_does_not_suppress_thyristor_firing() {
    let model = |method: &str, switching: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.10",
            "name": "thy_t0_spike",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 0.01,
                "method": method,
                "switching": switching,
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "E1",
                    "nodes": ["s", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 3900.0, "frequency_hz": 60.0, "phase_deg": 0.0, "offset": 0.0},
                },
                {"type": "resistor", "name": "R1", "nodes": ["s", "a"], "resistance_ohm": 10.0},
                {"type": "thyristor", "name": "T1", "nodes": ["a", "gnd"], "gate": "g"},
                {
                    "type": "current_source",
                    "name": "J1",
                    "nodes": ["gnd", "n"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": 90.0, "offset": 0.0},
                },
                {"type": "inductor", "name": "L2", "nodes": ["n", "gnd"], "inductance_h": 0.01},
            ],
            "controls": [
                {"type": "step", "name": "g", "time_s": 2e-3, "before": 0.0, "after": 1.0},
            ],
            "outputs": [
                {"type": "branch_current", "component": "T1"},
                {"type": "node_voltage", "node": "n"},
            ],
        })
    };

    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            let r = run_model(&model(method, switching));
            let close = r
                .stats
                .events
                .iter()
                .find(|e| e.component == "T1" && e.action == "close")
                .unwrap_or_else(|| {
                    panic!(
                        "{method} {switching}: T1 never closed: {:?}",
                        r.stats.events
                    )
                });
            assert!(
                (close.time_s - 2e-3).abs() <= 2e-5,
                "{method} {switching}: T1 closed at {} s",
                close.time_s
            );
            let open = r
                .stats
                .events
                .iter()
                .find(|e| e.component == "T1" && e.action == "open")
                .unwrap_or_else(|| {
                    panic!(
                        "{method} {switching}: T1 never opened: {:?}",
                        r.stats.events
                    )
                });
            let half_period = 1.0 / 120.0;
            assert!(
                (open.time_s - half_period).abs() <= 2e-5,
                "{method} {switching}: T1 opened at {} s vs {half_period} s",
                open.time_s
            );
            let it = r.col("I(T1)");
            let peak = r.rows.iter().map(|row| row[it]).fold(0.0_f64, f64::max);
            let expected_peak = 3900.0 / (10.0 + 1e-3);
            assert!(
                (peak - expected_peak).abs() / expected_peak < 1e-3,
                "{method} {switching}: peak I(T1)={peak} vs {expected_peak}"
            );
        }
    }
}

#[test]
fn t0_current_spike_does_not_suppress_diode_turn_off() {
    // Capacitor at rest directly across a 100 V DC source produces a C*V/eps = 1e10 A
    // current spike at t = 0+. An independent diode branch carrying 10 A peak must still
    // turn off when its sine source reverses at t = 10 ms.
    let model = |method: &str, switching: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.10",
            "name": "diode_t0_current_spike",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 0.015,
                "method": method,
                "switching": switching,
            },
            "components": [
                {"type": "voltage_source", "name": "Edc", "nodes": ["dc", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                {"type": "capacitor", "name": "Cspike", "nodes": ["dc", "gnd"], "capacitance_f": 1e-3},
                {
                    "type": "voltage_source",
                    "name": "Eac",
                    "nodes": ["ac", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0},
                },
                {"type": "resistor", "name": "R1", "nodes": ["ac", "a"], "resistance_ohm": 10.0},
                {"type": "diode", "name": "D1", "nodes": ["a", "gnd"]},
            ],
            "outputs": [
                {"type": "branch_current", "component": "D1"},
            ],
        })
    };

    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            let r = run_model(&model(method, switching));
            let open = r
                .stats
                .events
                .iter()
                .find(|e| e.component == "D1" && e.action == "open")
                .unwrap_or_else(|| {
                    panic!(
                        "{method} {switching}: D1 never opened: {:?}",
                        r.stats.events
                    )
                });
            assert!(
                (open.time_s - 0.01).abs() <= 2.5e-5,
                "{method} {switching}: D1 opened at {} s",
                open.time_s
            );
            let id = r.col("I(D1)");
            // After t = 10 ms, the diode must block (|I(D1)| <= 100 / 1e6 = 1e-4 A).
            let last = r.rows.last().unwrap()[id];
            assert!(
                last.abs() < 1e-3,
                "{method} {switching}: D1 did not block at end: I(D1)={last}"
            );
            // No spurious W271 from t = 0+.
            assert!(
                !r.stats.warnings.iter().any(|w| w.code == "W271"),
                "{method} {switching}: unexpected W271: {:?}",
                r.stats.warnings
            );
        }
    }
}

#[test]
fn weakly_grounded_large_capacitor_works_in_divided_circuit_and_pass1() {
    // Combines a weakly grounded 5 mF capacitor with a travelling-wave line
    // (partitioning = every_line) and a controlled switch turned on at t = 0
    // (exercising pass 1 of Simulator::start), under both dense and sparse solvers.
    for solver in ["dense", "sparse"] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.10",
            "name": "weak_cap_divided",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 1e-4,
                "partitioning": "every_line",
                "linear_solver": solver,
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
                {"type": "resistor", "name": "R2a", "nodes": ["b2.a", "gnd"], "resistance_ohm": 100.0},
                {"type": "resistor", "name": "R2b", "nodes": ["b2.b", "gnd"], "resistance_ohm": 100.0},
                {"type": "resistor", "name": "R2c", "nodes": ["b2.c", "gnd"], "resistance_ohm": 100.0},
                {"type": "capacitor", "name": "Cdc", "nodes": ["dc_p", "dc_n"], "capacitance_f": 5e-3, "initial_voltage_v": 200.0},
                {"type": "resistor", "name": "Rdp", "nodes": ["dc_p", "gnd"], "resistance_ohm": 1e5},
                {"type": "resistor", "name": "Rdn", "nodes": ["dc_n", "gnd"], "resistance_ohm": 1e5},
                {"type": "controlled_switch", "name": "S0", "nodes": ["dc_p", "load"], "gate": "on0"},
                {"type": "resistor", "name": "Rload", "nodes": ["load", "dc_n"], "resistance_ohm": 100.0},
            ],
            "controls": [
                {"type": "constant", "name": "on0", "value": 1.0},
            ],
            "outputs": [
                {"type": "node_voltage", "node": "dc_p"},
                {"type": "node_voltage", "node": "dc_n"},
                {"type": "branch_current", "component": "Rload"},
            ],
        });
        let r = run_model(&model);
        assert_eq!(r.rows.len(), 11, "{solver}");
        assert!(
            r.stats.parts >= 2,
            "{solver}: expected divided circuit: {}",
            r.stats.parts
        );
        assert!(
            r.stats.warnings.iter().any(|w| w.code == "W222"),
            "{solver}: expected W222: {:?}",
            r.stats.warnings
        );
        let il = r.col("I(Rload)");
        assert!(
            (r.rows[0][il] - 2.0).abs() < 1e-2,
            "{solver}: I(Rload) at t=0: {}",
            r.rows[0][il]
        );
    }
}

#[test]
fn trapezoidal_t0_capacitor_spike_does_not_cause_early_current_zero_open() {
    // Under the trapezoidal rule, the first t = 0+ stage commits the C*ΔV/eps = 1e10 A
    // impulse into the circuit. Without excluding stage.is_initial() from Breaker::i_peak,
    // negligible = 1e-9 * i_peak = 10 A causes S1 to open prematurely (~10.9 ms, chopping
    // ~10 A) instead of waiting for the true current zero at ~11.81 ms.
    let model = |switching: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.10",
            "name": "breaker_t0_spike",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 0.015,
                "method": "trapezoidal",
                "switching": switching,
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "E1",
                    "nodes": ["s", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": 90.0},
                },
                {
                    "type": "switch",
                    "name": "S1",
                    "nodes": ["s", "a"],
                    "initially_closed": true,
                    "open_time_s": 3e-3,
                    "open_at_current_zero": true,
                },
                {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-3},
                {"type": "resistor", "name": "R1", "nodes": ["a", "gnd"], "resistance_ohm": 5.0},
            ],
            "outputs": [
                {"type": "branch_current", "component": "S1"},
            ],
        })
    };

    // Analytic zero crossing of I(S1) = 20 cos(ωt) - 10π sin(ωt) after t = 3 ms:
    // tan(ωt) = 20 / (10π) => ωt = atan(2/π) + π => t ≈ 11.805 ms.
    let omega = 2.0 * std::f64::consts::PI * 50.0;
    let expected_zero = ((2.0 / std::f64::consts::PI).atan() + std::f64::consts::PI) / omega;

    for switching in ["grid", "interpolated"] {
        let r = run_model(&model(switching));
        let open = r
            .stats
            .events
            .iter()
            .find(|e| e.component == "S1" && e.action == "open")
            .unwrap_or_else(|| panic!("{switching}: S1 never opened: {:?}", r.stats.events));
        assert!(
            (open.time_s - expected_zero).abs() < 2e-5,
            "{switching}: S1 opened at {} s vs true zero {expected_zero} s",
            open.time_s
        );
        let chopped = open.interrupted_current_a.unwrap_or(0.0).abs();
        assert!(
            chopped < 0.2,
            "{switching}: S1 chopped {chopped} A (should open near 0 A)"
        );
    }
}

#[test]
fn widened_eps_reaches_last_candidate_and_warns_w222() {
    // A 10 F capacitor weakly grounded through 1 MΩ resistors has α*C / G_R = 1e7 * α;
    // at h = 10 µs, even α_regular ≈ 2e5 gives ratio 2e12, so solve_initial widens all
    // the way to the last candidate (1 / α_regular) and emits W222.
    let model = |method: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.10",
            "name": "max_widen_t0",
            "simulation": {
                "time_step_s": 1e-5,
                "end_time_s": 2e-4,
                "method": method,
                "initialization": "steady_state",
            },
            "components": [
                {
                    "type": "voltage_source",
                    "name": "E1",
                    "nodes": ["src", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 60.0, "phase_deg": 90.0},
                },
                {"type": "inductor", "name": "L1", "nodes": ["src", "gnd"], "inductance_h": 0.1},
                {"type": "capacitor", "name": "Cbig", "nodes": ["a", "b"], "capacitance_f": 10.0},
                {"type": "resistor", "name": "Ra", "nodes": ["a", "gnd"], "resistance_ohm": 3e6},
                {"type": "resistor", "name": "Rb", "nodes": ["b", "gnd"], "resistance_ohm": 3e6},
            ],
            "outputs": [
                {"type": "branch_current", "component": "L1"},
                {"type": "node_voltage", "node": "a"},
            ],
        })
    };

    for (method, expected_ratio) in [("2s-dirk", "292893x"), ("trapezoidal", "500000x")] {
        let r = run_model(&model(method));
        let w222 = r
            .stats
            .warnings
            .iter()
            .find(|w| w.code == "W222")
            .unwrap_or_else(|| panic!("{method}: expected W222, got {:?}", r.stats.warnings));
        assert!(
            w222.message.contains(expected_ratio),
            "{method}: expected {expected_ratio} in W222 message: {}",
            w222.message
        );
        let init = r.stats.initialization.as_ref().expect("steady state");
        let dev = init.relative_current_deviation.expect("current deviation");
        if method == "2s-dirk" {
            // 2S-DIRK does not commit t = 0+ and steady.check uses the widened eps,
            // so no spurious W220 occurs and steady-state accuracy is preserved.
            assert!(
                !r.stats.warnings.iter().any(|w| w.code == "W220"),
                "2s-dirk: unexpected W220: {:?}",
                r.stats.warnings
            );
            assert!(dev < 1e-4, "2s-dirk: deviation {dev}");
        } else {
            // Under trapezoidal, committing the widened ε = h/2 shifts L1's initial
            // current by O(ω·h/2) ≈ 1.9e-3; W222 explicitly warns about this shift.
            assert!(
                w222.message.contains("trapezoidal"),
                "trapezoidal: W222 should mention trapezoidal shift: {}",
                w222.message
            );
            assert!(dev < 5e-3, "trapezoidal: unexpected large deviation {dev}");
        }
    }
}

#[test]
fn operating_point_circuit_widens_eps_and_succeeds() {
    // Weakly grounded 5 mF capacitor alongside a piecewise-linear nonlinear resistor
    // (exercising operating-point iteration inside solve_initial after widening eps).
    let model = json!({
        "format": "openkeito-model",
        "version": "0.10",
        "name": "weak_cap_nonlinear",
        "simulation": {
            "time_step_s": 1e-5,
            "end_time_s": 1e-4,
            "method": "2s-dirk",
        },
        "components": [
            {"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 5e-3, "initial_voltage_v": 100.0},
            {"type": "resistor", "name": "Ra", "nodes": ["a", "gnd"], "resistance_ohm": 1e5},
            {"type": "resistor", "name": "Rb", "nodes": ["b", "gnd"], "resistance_ohm": 1e5},
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 50.0}},
            {"type": "resistor", "name": "Rs", "nodes": ["s", "nl"], "resistance_ohm": 10.0},
            {
                "type": "nonlinear_resistor",
                "name": "NR1",
                "nodes": ["nl", "gnd"],
                "characteristic": {
                    "type": "table",
                    "voltage_v": [20.0, 60.0],
                    "current_a": [0.2, 4.2],
                    "symmetric": true,
                },
            },
        ],
        "outputs": [
            {"type": "node_voltage", "node": "a"},
            {"type": "node_voltage", "node": "nl"},
        ],
    });
    let r = run_model(&model);
    assert_eq!(r.rows.len(), 11);
    assert!(
        r.stats.warnings.iter().any(|w| w.code == "W222"),
        "expected W222: {:?}",
        r.stats.warnings
    );
    // Analytic operating point on segment [20 V, 60 V]: I = 0.2 + 0.1*(V - 20) = 0.1*V - 1.8,
    // and (50 - V)/10 = I => 5 - 0.1*V = 0.1*V - 1.8 => V = 34 V.
    let vnl = r.col("V(nl)");
    assert!(
        (r.rows[0][vnl] - 34.0).abs() < 1e-6,
        "V(nl) at t=0: {}",
        r.rows[0][vnl]
    );
}
