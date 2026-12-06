//! `controlled_resistor` (format "0.14"): a resistance that a control signal
//! gives at the grid points and that holds over the step, against closed
//! forms, against a controlled switch with the same two resistances, and
//! with its limits, phasor solutions and checks.

mod common;

use common::{diagnostics, run_model, run_whole_switching, Run};
use openkeito_core::{Complex64, FrequencyScanner};
use openkeito_model::Severity;
use serde_json::{json, Value};

fn column(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|r| r[k]).collect()
}

/// A capacitor charged to `v0` that discharges through the controlled
/// resistor, whose signal is `r1` before `t_s` and `r2` from `t_s` on.
fn rc(method: &str, h: f64, r1: f64, r2: f64, t_s: f64) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": h, "end_time_s": 4e-3, "method": method},
        "components": [
            {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 100.0},
            {"type": "controlled_resistor", "name": "R1", "nodes": ["n1", "gnd"], "signal": "r",
             "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": r1},
        ],
        "controls": [{"type": "step", "name": "r", "time_s": t_s, "before": r1, "after": r2}],
        "outputs": [{"type": "node_voltage", "node": "n1"}],
    })
}

#[test]
fn a_resistance_changed_at_a_grid_point_follows_the_exponentials_of_both_values() {
    // tau = 1 ms before 1 ms, 0.25 ms after: v = 100 e^(-t/1ms), then
    // v(1ms) e^(-(t - 1ms)/0.25ms).
    let (r1, r2, c, t_s) = (1000.0, 250.0, 1e-6, 1e-3);
    let exact = |t: f64| {
        if t <= t_s {
            100.0 * (-t / (r1 * c)).exp()
        } else {
            100.0 * (-t_s / (r1 * c)).exp() * (-(t - t_s) / (r2 * c)).exp()
        }
    };
    for method in ["2s-dirk", "trapezoidal"] {
        let error = |h: f64| {
            let run = run_model(&rc(method, h, r1, r2, t_s));
            run.t
                .iter()
                .zip(column(&run, "V(n1)"))
                .map(|(t, v)| (v - exact(*t)).abs())
                .fold(0.0, f64::max)
        };
        let (coarse, fine) = (error(1e-5), error(0.5e-5));
        assert!(coarse < 0.05, "{method}: {coarse}");
        let ratio = coarse / fine;
        assert!(
            (3.6..4.4).contains(&ratio),
            "{method}: {coarse:e} -> {fine:e}, {ratio}"
        );
    }
}

#[test]
fn a_resistance_that_grows_with_time_converges_to_the_closed_form_with_the_step() {
    // L di/dt = -R(t) i with R(t) = R0 (1 + t/tau): i = I0 exp(-(R0/L)(t +
    // t^2/(2 tau))). The resistance holds over each step, so the error
    // falls with the step (first order).
    let (r0, tau, l, i0) = (10.0, 1e-3, 10e-3, 2.0);
    let model = |h: f64| {
        json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {"time_step_s": h, "end_time_s": 2e-3},
            "components": [
                {"type": "inductor", "name": "L1", "nodes": ["n1", "gnd"], "inductance_h": l, "initial_current_a": i0},
                {"type": "controlled_resistor", "name": "R1", "nodes": ["gnd", "n1"], "signal": "r",
                 "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": r0},
            ],
            "controls": [{"type": "ramp", "name": "r", "initial": r0, "slope_per_s": r0 / tau}],
            "outputs": [{"type": "branch_current", "component": "L1"}],
        })
    };
    let exact = |t: f64| i0 * (-(r0 / l) * (t + t * t / (2.0 * tau))).exp();
    let error = |h: f64| {
        let run = run_model(&model(h));
        run.t
            .iter()
            .zip(column(&run, "I(L1)"))
            .map(|(t, i)| (i - exact(*t)).abs())
            .fold(0.0, f64::max)
    };
    let errors = [error(4e-6), error(2e-6), error(1e-6)];
    assert!(errors[2] < 2e-3 * i0, "{errors:?}");
    for k in 0..2 {
        let ratio = errors[k] / errors[k + 1];
        assert!((1.8..2.2).contains(&ratio), "{errors:?}");
    }
}

/// A sine source, a resistance that a gate switches between two values, and
/// a load: as a controlled resistor, or as a controlled switch.
fn switched(as_resistor: bool, method: &str, switching: &str) -> Value {
    let (r_on, r_off) = (0.5, 2000.0);
    let element = if as_resistor {
        json!({"type": "controlled_resistor", "name": "S1", "nodes": ["a", "b"], "signal": "r",
               "minimum_resistance_ohm": r_on, "maximum_resistance_ohm": r_off, "initial_resistance_ohm": r_off})
    } else {
        json!({"type": "controlled_switch", "name": "S1", "nodes": ["a", "b"], "gate": "g",
               "on_resistance_ohm": r_on, "off_resistance_ohm": r_off})
    };
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 2e-5, "end_time_s": 0.04, "method": method, "switching": switching},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": 30.0}},
            element,
            {"type": "resistor", "name": "Rl", "nodes": ["b", "c"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "Ll", "nodes": ["c", "gnd"], "inductance_h": 0.02},
        ],
        "controls": [
            {"type": "step", "name": "on1", "time_s": 3e-3, "after": 1.0},
            {"type": "step", "name": "off1", "time_s": 17e-3, "after": -1.0},
            {"type": "step", "name": "on2", "time_s": 25e-3, "after": 1.0},
            {"type": "sum", "name": "g", "inputs": ["on1", "off1", "on2"], "signs": [1.0, 1.0, 1.0]},
            {"type": "gain", "name": "dg", "input": "g", "gain": r_on - r_off},
            {"type": "constant", "name": "roff", "value": r_off},
            {"type": "sum", "name": "r", "inputs": ["roff", "dg"], "signs": [1.0, 1.0]},
        ],
        "outputs": [
            {"type": "node_voltage", "node": "b"},
            {"type": "branch_current", "component": "Ll"},
        ],
    })
}

#[test]
fn two_values_at_grid_points_give_the_bits_of_a_controlled_switch() {
    // A change of the resistance is handled as a switching action without
    // an event, so the two runs solve the same equations (under the
    // trapezoidal rule with the backward-Euler half steps after each change).
    for (method, switching) in [
        ("2s-dirk", "grid"),
        ("2s-dirk", "interpolated"),
        ("trapezoidal", "grid"),
        ("trapezoidal", "interpolated"),
    ] {
        let resistor = run_model(&switched(true, method, switching));
        let switch = run_model(&switched(false, method, switching));
        assert_eq!(resistor.t, switch.t);
        for name in ["V(b)", "I(Ll)"] {
            assert_eq!(
                column(&resistor, name),
                column(&switch, name),
                "{method} {switching}: {name}"
            );
        }
        // A switch records its actions; the resistor does not switch.
        assert_eq!(switch.stats.events.len(), 3, "{method} {switching}");
        assert!(resistor.stats.events.is_empty(), "{method} {switching}");
        // Three changes: the matrix is factorized for each, not at every
        // step.
        assert!(
            resistor.stats.factorizations <= switch.stats.factorizations,
            "{method} {switching}: {} > {}",
            resistor.stats.factorizations,
            switch.stats.factorizations
        );
    }
}

#[test]
fn a_constant_signal_equal_to_the_initial_resistance_is_a_plain_resistor() {
    let model = |controlled: bool| {
        let r = if controlled {
            json!({"type": "controlled_resistor", "name": "R1", "nodes": ["a", "b"], "signal": "r",
                   "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": 5.0})
        } else {
            json!({"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 5.0})
        };
        json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 0.02},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 10.0, "frequency_hz": 50.0}},
                r,
                {"type": "inductor", "name": "L1", "nodes": ["b", "gnd"], "inductance_h": 0.01},
            ],
            "controls": [{"type": "constant", "name": "r", "value": 5.0}],
            "outputs": [{"type": "branch_current", "component": "L1"}],
        })
    };
    let (controlled, plain) = (run_model(&model(true)), run_model(&model(false)));
    assert_eq!(column(&controlled, "I(L1)"), column(&plain, "I(L1)"));
    assert_eq!(controlled.stats.factorizations, plain.stats.factorizations);
    assert!(controlled.stats.warnings.is_empty());
}

#[test]
fn a_signal_outside_the_limits_is_held_at_the_limit_with_a_warning() {
    // The signal falls from 2000 ohm to 0 and below: the resistance stops
    // at 100 ohm, as with a constant 100 ohm from the first such grid point.
    let model = |signal: Value| {
        json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-3},
            "components": [
                {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 100.0},
                {"type": "controlled_resistor", "name": "R1", "nodes": ["n1", "gnd"], "signal": "r",
                 "minimum_resistance_ohm": 100.0, "maximum_resistance_ohm": 1000.0, "initial_resistance_ohm": 1000.0},
            ],
            "controls": [signal],
            "outputs": [{"type": "node_voltage", "node": "n1"}],
        })
    };
    let limited = run_model(&model(
        json!({"type": "step", "name": "r", "time_s": 1e-3, "before": 2000.0, "after": -5.0}),
    ));
    let within = run_model(&model(
        json!({"type": "step", "name": "r", "time_s": 1e-3, "before": 1000.0, "after": 100.0}),
    ));
    assert_eq!(column(&limited, "V(n1)"), column(&within, "V(n1)"));
    assert!(within.stats.warnings.is_empty());
    let w: Vec<_> = limited
        .stats
        .warnings
        .iter()
        .filter(|d| d.code == "W272")
        .collect();
    assert_eq!(w.len(), 1, "{:?}", limited.stats.warnings);
    // Read at the start of every step: 0..0.99 ms above (100 grid points),
    // 1..2.99 ms below (200).
    assert!(
        w[0].message
            .contains("R1 (below the minimum at 200 and above the maximum at 100 grid points)"),
        "{}",
        w[0].message
    );
}

#[test]
fn the_phasor_solutions_use_the_initial_resistance() {
    // The steady state of a source across the resistor and an inductor:
    // I = V / (R0 + j w L), and the controls hold R0, so the run stays there.
    let (r0, l, w) = (8.0, 0.02, 2.0 * std::f64::consts::PI * 50.0);
    let model = json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.04, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "controlled_resistor", "name": "R1", "nodes": ["a", "b"], "signal": "r",
             "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": r0},
            {"type": "inductor", "name": "L1", "nodes": ["b", "gnd"], "inductance_h": l},
        ],
        "controls": [{"type": "constant", "name": "r", "value": r0}],
        "outputs": [{"type": "branch_current", "component": "L1"}],
    });
    let run = run_model(&model);
    // Sine source of peak 100: rms phasor 100/sqrt(2) at -90 deg (cosine
    // reference).
    let v = Complex64::new(0.0, -100.0 / 2f64.sqrt());
    let i = v / Complex64::new(r0, w * l);
    let got = run.steady("I(L1)");
    assert!((got - i).norm() < 1e-9 * i.norm(), "{got} vs {i}");
    assert!(run.stats.warnings.is_empty(), "{:?}", run.stats.warnings);
    // The scan sees the resistor in series with the inductor from node a
    // (the source is shorted in a scan).
    let mut scan = model.clone();
    scan["frequency_scan"] = json!({"frequencies_hz": [50.0], "nodes": ["b"]});
    let loaded = openkeito_model::load_str(&scan.to_string()).unwrap();
    let scanner = FrequencyScanner::from_model(&loaded.model).expect("scan builds");
    let cols: Vec<String> = scanner.columns().iter().map(|c| c.name.clone()).collect();
    let mag = cols.iter().position(|c| c == "Zmag(b)").expect("Zmag(b)");
    let mut rows = Vec::new();
    scanner
        .run(|f, v| {
            rows.push((f, v.to_vec()));
            Ok(())
        })
        .unwrap();
    // R0 in parallel with j w L.
    let z = 1.0 / (1.0 / Complex64::new(r0, 0.0) + 1.0 / Complex64::new(0.0, w * l));
    let got = rows[0].1[mag].expect("a value at 50 Hz");
    assert!((got - z.norm()).abs() < 1e-9 * z.norm(), "{rows:?}");
}

#[test]
fn a_divided_circuit_gives_the_bits_of_the_undivided_one() {
    // A line divides the circuit; the resistor that changes is in one part.
    let model = |partitioning: &str| {
        json!({
            "format": "openkeito-model",
            "version": "0.14",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 5e-3, "partitioning": partitioning},
            "components": [
                {"type": "three_phase_source", "name": "G", "bus": "s", "line_voltage_rms_v": 1000.0, "frequency_hz": 50.0},
                {"type": "bergeron_line", "name": "Ln", "buses": ["s", "r"], "length_km": 30.0,
                 "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                            "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}},
                {"type": "controlled_resistor", "name": "Ra", "nodes": ["r.a", "gnd"], "signal": "r",
                 "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": 1000.0},
                {"type": "resistor", "name": "Rb", "nodes": ["r.b", "gnd"], "resistance_ohm": 1000.0},
                {"type": "resistor", "name": "Rc", "nodes": ["r.c", "gnd"], "resistance_ohm": 1000.0},
            ],
            "controls": [{"type": "step", "name": "r", "time_s": 2e-3, "before": 1000.0, "after": 20.0}],
            "outputs": [{"type": "node_voltage", "node": "r.a"}, {"type": "node_voltage", "node": "s.a"}],
        })
    };
    let (on, off) = (run_model(&model("every_line")), run_model(&model("off")));
    let whole = run_whole_switching(&model("every_line"));
    assert!(on.stats.parts > 1 && off.stats.parts == 1);
    assert!(on.stats.switching_by_parts && !whole.stats.switching_by_parts);
    for name in ["V(r.a)", "V(s.a)"] {
        let b = column(&off, name);
        let scale = b.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let diff = |a: Vec<f64>| {
            a.iter()
                .zip(&b)
                .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()))
                / scale
        };
        // Solved over the whole circuit at the change, the divided circuit
        // gives the bits of the undivided one to rounding.
        let (by_parts, over_whole) = (diff(column(&on, name)), diff(column(&whole, name)));
        assert!(over_whole <= 1e-9, "{name}: {over_whole:e}");
        // When the part of the resistor takes the change on its own, the
        // line keeps the value just after the change at that end only: the
        // other end keeps its solution there, which the undivided run
        // replaces by the straight line through the two solutions after it
        // (an error of second order in the step). 4.9e-7 of the largest
        // value.
        assert!(by_parts <= 1e-6, "{name}: {by_parts:e}");
    }
    // The change at 2 ms shows at the receiving end.
    let v = column(&on, "V(r.a)");
    let before = v[..200].iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let after = v[300..].iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    assert!(after < 0.5 * before, "{before} {after}");
}

fn error_codes(model: &Value) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = diagnostics(model)
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect();
    codes.sort_unstable();
    codes
}

#[test]
fn the_limits_and_the_version_are_checked() {
    let model = |fields: Value, version: &str| {
        let mut r = json!({"type": "controlled_resistor", "name": "R1", "nodes": ["n1", "gnd"], "signal": "r"});
        for (k, v) in fields.as_object().unwrap() {
            r[k] = v.clone();
        }
        json!({
            "format": "openkeito-model",
            "version": version,
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                r,
            ],
            "controls": [{"type": "constant", "name": "r", "value": 1.0}],
        })
    };
    assert!(error_codes(&model(json!({"minimum_resistance_ohm": 0.5}), "0.14")).is_empty());
    for (fields, code) in [
        (json!({"minimum_resistance_ohm": 0.0}), "E130"),
        (json!({"minimum_resistance_ohm": 1e-310}), "E130"),
        (
            json!({"minimum_resistance_ohm": 1.0, "maximum_resistance_ohm": 1.0}),
            "E132",
        ),
        (
            json!({"minimum_resistance_ohm": 1.0, "maximum_resistance_ohm": -2.0}),
            "E130",
        ),
        (
            json!({"minimum_resistance_ohm": 1.0, "initial_resistance_ohm": 0.5}),
            "E130",
        ),
        (
            json!({"minimum_resistance_ohm": 1.0, "maximum_resistance_ohm": 10.0, "initial_resistance_ohm": 11.0}),
            "E130",
        ),
    ] {
        assert_eq!(
            error_codes(&model(fields.clone(), "0.14")),
            [code],
            "{fields}"
        );
    }
    assert_eq!(
        error_codes(&model(json!({"minimum_resistance_ohm": 0.5}), "0.13")),
        ["E102"]
    );
}
