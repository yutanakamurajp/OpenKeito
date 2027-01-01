//! The rounding of the solution at t = 0+ (#143): over 1e-6 of a time step a
//! capacitance is a very large conductance and an inductance a very small one.
//! Every circuit here is in a dc steady state with a closed form: the first
//! row must show it, and under the trapezoidal rule nothing may swing after it.

mod common;

use common::run_model;
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn source(name: &str, a: &str, b: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": volts}})
}

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn inductor(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

fn capacitor(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn current(name: &str, a: &str, b: &str, amperes: f64) -> Value {
    json!({"type": "current_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": amperes}})
}

fn diode(name: &str, a: &str, b: &str, on: f64, off: f64) -> Value {
    json!({"type": "diode", "name": name, "nodes": [a, b],
        "on_resistance_ohm": on, "off_resistance_ohm": off})
}

/// (The solution of the nodal equations stays where it is within 1e-7 of the
/// largest voltage, 1.5e-4 V of 1500 V.)
///
/// Runs 50 steps of `h` in every rotation of the components, with both
/// methods and both linear solvers. Compares the quantities of `exact`
/// (name, value, allowed error at t = 0, allowed error later).
fn check(what: &str, components: &[Value], h: f64, exact: &[(&str, f64, f64, f64)]) {
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            for first in 0..components.len() {
                let mut components = components.to_vec();
                components.rotate_left(first);
                let r = run_model(&json!({
                    "format": "openkeito-model", "version": "0.16",
                    "simulation": {"time_step_s": h, "end_time_s": 50.0 * h, "method": method,
                        "initialization": "steady_state", "linear_solver": solver},
                    "components": components}));
                let case = format!("{what}, {method}, {solver}, from component {first}");
                for &(name, value, at_start, later) in exact {
                    let k = r.col(name);
                    for (step, row) in r.rows.iter().enumerate() {
                        let d = (row[k] - value).abs();
                        let allowed = if step == 0 { at_start } else { later };
                        assert!(d <= allowed, "{case}: {name} = {} at step {step}", row[k]);
                    }
                }
                assert!(
                    r.stats.warnings.iter().all(|w| w.code != "W220"),
                    "{case}: {:?}",
                    r.stats.warnings
                );
            }
        }
    }
}

/// 1500 V, a reactor in each pole and a capacitor between them: V(n) was
/// -1029 V in place of 0 at t = 0, and swung by up to 500 V afterwards under
/// the trapezoidal rule.
#[test]
fn a_dc_link_between_two_reactors_starts_at_its_voltage() {
    let i = 1500.0 / 10.1;
    let link = [
        source("E", "s", "gnd", 1500.0),
        resistor("R1", "s", "a", 0.1),
        inductor("L1", "a", "p", 1e-3),
        capacitor("C1", "p", "n", 1e-3),
        resistor("RL", "p", "n", 10.0),
        inductor("L2", "n", "gnd", 1e-3),
    ];
    let exact = [
        ("V(p)", 10.0 * i, 1.5e-4, 1.5e-4),
        ("V(n)", 0.0, 1.5e-4, 1.5e-4),
        ("I(L1)", i, 1e-9, 1e-9),
        ("I(L2)", i, 1e-9, 1e-9),
        ("I(C1)", 0.0, 1.5e-4, 1.5e-4),
    ];
    check("link", &link, 1e-5, &exact);
}

/// The same with 0.1 F, a load of 100 kohm and 100 ohm from each pole to gnd:
/// no warning was given, and I(L2) was 11 % off under the trapezoidal rule.
#[test]
fn the_small_current_of_a_lightly_loaded_link_is_right() {
    let link = [
        resistor("R1", "s", "a", 1.0),
        resistor("RL", "p", "n", 1e5),
        capacitor("C1", "p", "n", 0.1),
        resistor("RG", "n", "gnd", 100.0),
        inductor("L2", "n", "b", 1e-4),
        inductor("L1", "a", "p", 1e-4),
        resistor("R2", "b", "gnd", 0.01),
        source("E", "s", "gnd", 800.0),
        resistor("RG2", "p", "gnd", 100.0),
    ];
    // n: RL from p, RG and R2 to gnd.
    let low = 1.0 / (1.0 / 100.0 + 1.0 / 0.01);
    let p = 800.0 / (1.0 + 1.0 * (1.0 / 100.0 + 1.0 / (1e5 + low)));
    let n = p * low / (1e5 + low);
    let exact = [
        ("V(n)", n, 1e-9, 1e-5),
        ("I(L2)", n / 0.01, 1e-9, 1e-7),
        ("I(RL)", (p - n) / 1e5, 1e-9, 1e-9),
    ];
    check("light load", &link, 1e-6, &exact);
}

/// An electrolyzer stack behind blocking diodes, with the 25 mF of its double
/// layer: 14 mA flow, and the right-hand side held them beside 6e11 A. V(n2)
/// was -0.92 V in place of 0, without a warning.
#[test]
fn a_stack_behind_blocking_diodes_starts_at_its_current() {
    let stack = json!({"type": "electrolyzer_stack", "name": "EL", "nodes": ["n2", "n3"],
        "cells_in_series": 200, "electrode_area_m2": 2.5, "temperature_c": 70.0,
        "reversible_voltage_v": 1.18, "ohmic_coefficients": [0.000218, -4.25e-07],
        "overvoltage_coefficients": [0.11793, 0.0, 0.0],
        "current_density_coefficients": [-0.14529, 11.794, 395.68], "faraday_efficiency": 0.98,
        "double_layer_capacitance_f_per_m2": 2.0});
    let circuit = [
        stack,
        diode("D0", "n1", "gnd", 0.0013, 230e3),
        inductor("L1", "gnd", "n2", 0.00023),
        source("V2", "n3", "n1", 1080.0),
        source("V3", "n2", "n4", 82.6),
        resistor("R4", "n5", "gnd", 0.35),
        diode("D5", "n3", "n5", 0.00041, 29e3),
    ];
    // The current of the bisection of the stack equation with both diodes
    // blocking.
    let i = -0.013859334707586858;
    let exact = [("V(n2)", 0.0, 1e-9, 1e-6), ("I(L1)", i, 1e-9, 1e-9)];
    check("stack", &circuit, 1e-5, &exact);
}

/// Without a capacitance: 770 kA round a loop of 1.3 mohm beside an inductor to
/// gnd. V(n1) was 53 mV in place of 0.
#[test]
fn a_small_resistance_beside_an_inductor_leaves_no_voltage() {
    let circuit = [
        inductor("L0", "gnd", "n1", 0.0025),
        diode("D1", "n1", "n2", 0.0022, 48e6),
        source("V2", "n2", "n1", 1000.0),
        resistor("R3", "n1", "n2", 0.0013),
    ];
    check("loop", &circuit, 1e-6, &[("V(n1)", 0.0, 1e-4, 1e-4)]);
}

/// A capacitor that a stiff circuit holds: the voltages were right and its
/// current at t = 0 was the rounding of C v / eps (0.24 mA).
#[test]
fn the_current_of_a_capacitor_at_rest_is_zero_in_the_first_row() {
    let circuit = [
        resistor("R0", "n1", "gnd", 42.0),
        resistor("R1", "n2", "n1", 26.0),
        capacitor("C2", "n1", "gnd", 0.026),
        json!({"type": "current_source", "name": "J3", "nodes": ["n1", "gnd"],
            "waveform": {"type": "dc", "value": 3.2}}),
        source("V4", "gnd", "n2", 17.0),
    ];
    let v = -(3.2 + 17.0 / 26.0) / (1.0 / 42.0 + 1.0 / 26.0);
    let exact = [("V(n1)", v, 1e-9, 1e-9), ("I(C2)", 0.0, 4e-6, 4e-6)];
    check("capacitor", &circuit, 1e-6, &exact);
}

/// A capacitor that a closed switch bypasses, at 7300 V against gnd: the
/// voltages and the current of the capacitor were right, and the 33 mA of the
/// source were 0.15 % off.
#[test]
fn the_small_current_beside_a_bypassed_capacitor_is_right() {
    let circuit = [
        source("V0", "n1", "gnd", -7300.0),
        json!({"type": "switch", "name": "W1", "nodes": ["n1", "n2"], "initially_closed": true}),
        capacitor("C2", "n2", "n1", 0.00029),
        diode("D3", "n1", "gnd", 0.056, 220e3),
    ];
    let i = 7300.0 / 220e3;
    let exact = [("I(V0)", i, 1e-5 * i, 1e-5 * i)];
    check("bypassed capacitor", &circuit, 1e-6, &exact);
}

/// 17 kA round a loop without a capacitance, whose only way to gnd is an
/// inductor: in double precision the inductor currents at their node leave
/// 1.8e-12 A, some mV on the 1e9 ohm of L0 over eps. That is what remains
/// (docs/numerical-method.md); it is no departure (W220).
#[test]
fn a_large_current_that_passes_a_node_leaves_millivolts() {
    let circuit = [
        inductor("L0", "n1", "gnd", 0.00099),
        inductor("L1", "n1", "n2", 0.098),
        resistor("R2", "n3", "n1", 0.058),
        current("J3", "gnd", "n2", 19.0),
        source("V4", "n2", "n3", 1000.0),
        inductor("L5", "n1", "n2", 3.3e-6),
        current("J6", "n3", "gnd", 4.4),
    ];
    let exact = [("V(n1)", 0.0, 4e-3, 4e-3), ("V(n2)", 0.0, 4e-3, 4e-3)];
    check("large current", &circuit, 1e-6, &exact);
}

/// Every voltage is 0: the two solutions differ by the rounding of 0, which is
/// no reason to leave the dc solution (W220).
#[test]
fn rounding_where_every_voltage_is_zero_is_no_departure() {
    let cccs = |name: &str, output: [&str; 2], sense: [&str; 2], gain: f64| {
        json!({"type": "cccs", "name": name, "output": output, "sense": sense,
            "gain_a_per_a": gain})
    };
    let circuit = [
        resistor("R0", "gnd", "n1", 0.013),
        cccs("G1", ["n2", "gnd"], ["gnd", "n3"], -7.7),
        json!({"type": "current_source", "name": "J2", "nodes": ["gnd", "n3"],
            "waveform": {"type": "dc", "value": 120.0}}),
        diode("D3", "n2", "n1", 0.0049, 35e3),
        cccs("G5", ["gnd", "n2"], ["n1", "gnd"], 0.44),
        json!({"type": "vcvs", "name": "A6", "output": ["gnd", "n1"],
            "control": ["gnd", "n2"], "gain_v_per_v": -0.11}),
    ];
    check("zero", &circuit, 1e-6, &[("V(n2)", 0.0, 1e-12, 1e-12)]);
}

/// The dc link beside a 50 Hz circuit that is divided at its line: every part
/// has its own second solution, and the waveforms of the line stay those of
/// the undivided run.
#[test]
fn every_part_of_a_divided_circuit_starts_right() {
    let sine = json!({"type": "voltage_source", "name": "G", "nodes": ["g", "gnd"],
        "waveform": {"type": "sine", "amplitude": 800.0, "frequency_hz": 50.0}});
    let line = json!({"type": "bergeron_line", "name": "LINE", "nodes": [["x"], ["y"]],
        "length_km": 30.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.1]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[12e-9]]}});
    let components = [
        sine,
        resistor("RG", "g", "x", 1.0),
        line,
        resistor("RY", "y", "gnd", 300.0),
        capacitor("CY", "y", "gnd", 1e-6),
        source("E", "s", "gnd", 1500.0),
        resistor("R1", "s", "a", 0.1),
        inductor("L1", "a", "p", 1e-3),
        capacitor("C1", "p", "n", 1e-3),
        resistor("RL", "p", "n", 10.0),
        inductor("L2", "n", "gnd", 1e-3),
    ];
    for method in METHODS {
        let run = |partitioning: &str| {
            run_model(&json!({
                "format": "openkeito-model", "version": "0.16",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "method": method,
                    "initialization": "steady_state", "partitioning": partitioning},
                "components": components}))
        };
        let (whole, divided) = (run("off"), run("every_line"));
        assert_eq!(whole.stats.parts, 1);
        assert!(divided.stats.parts > 1);
        for r in [&whole, &divided] {
            let (n, y) = (r.col("V(n)"), r.col("V(y)"));
            for (row, w) in r.rows.iter().zip(&whole.rows) {
                assert!(row[n].abs() < 1.5e-4, "{method}: V(n) = {}", row[n]);
                assert!(
                    (row[y] - w[y]).abs() < 1e-8,
                    "{method}: {} {}",
                    row[y],
                    w[y]
                );
            }
            assert!(r.stats.warnings.iter().all(|w| w.code != "W220"));
        }
    }
}

/// The link with a voltage limiter from the negative pole to gnd, at 0 V: the
/// first solution takes it far beyond its knee, and it must come back with the
/// second one.
#[test]
fn a_limiter_follows_the_voltage_of_the_second_solution() {
    let link = [
        source("E", "s", "gnd", 1500.0),
        resistor("R1", "s", "a", 0.1),
        inductor("L1", "a", "p", 1e-3),
        capacitor("C1", "p", "n", 1e-3),
        resistor("RL", "p", "n", 10.0),
        inductor("L2", "n", "gnd", 1e-3),
        json!({"type": "nonlinear_resistor", "name": "N", "nodes": ["n", "gnd"],
            "characteristic": {"type": "table", "symmetric": true,
                "voltage_v": [1.0, 2.0], "current_a": [1e-6, 1e-3]}}),
    ];
    let exact = [
        ("V(n)", 0.0, 1.5e-4, 1.5e-4),
        ("I(N)", 0.0, 1e-9, 1e-9),
        ("I(L2)", 1500.0 / 10.1, 1e-9, 1e-9),
    ];
    check("limiter", &link, 1e-5, &exact);
}

/// The link with a current source as its load: without a small resistance in
/// the circuit, the largest current across the smallest one is no scale for a
/// voltage. With a bleeder of 1 Mohm V(n) was +-134 V to the end of the run,
/// without a resistance +-621 V. With 5 V, 5 kA, 10 mH and a step of 0.1 us,
/// 1e-12 of that scale are the 5 V themselves.
#[test]
fn a_link_that_feeds_a_current_source_starts_at_its_voltage() {
    for (volts, amperes, henries, farads, bleeder, h, allowed) in [
        (400.0, 200.0, 1e-4, 1e-4, Some(1e6), 1e-6, 4e-5),
        (400.0, 2000.0, 1e-4, 1e-4, Some(1e6), 1e-6, 4e-5),
        (1500.0, 1000.0, 1e-3, 1e-5, None, 1e-6, 1.5e-4),
        (24.0, 1000.0, 1e-2, 1e-2, Some(1e6), 1e-6, 5e-3),
        (24.0, 1000.0, 1e-2, 1e-2, None, 1e-6, 5e-3),
        (5.0, 5000.0, 1e-2, 1e-4, Some(1e9), 1e-7, 5e-3),
    ] {
        let mut link = vec![
            source("E", "s", "gnd", volts),
            inductor("L1", "s", "p", henries),
            capacitor("C1", "p", "n", farads),
            current("JL", "p", "n", amperes),
            inductor("L2", "n", "gnd", henries),
        ];
        link.extend(bleeder.map(|ohms| resistor("RB", "p", "n", ohms)));
        let i = amperes + bleeder.map_or(0.0, |ohms| volts / ohms);
        let exact = [
            ("V(n)", 0.0, allowed, allowed),
            ("V(p)", volts, allowed, allowed),
            ("I(L2)", i, 1e-9 * i, 1e-9 * i),
        ];
        let what = format!("{volts} V, {amperes} A, {bleeder:?}");
        check(&what, &link, h, &exact);
    }
}

/// Without a steady state: 3 kV switched onto 4.3 mF at t = 0, an impulse of
/// 1e12 A. The current through L0 settles within 0.3 us, so V(n1) is 0 at the
/// end; under the trapezoidal rule it was up to 1545 V.
#[test]
fn a_capacitor_charged_at_the_start_leaves_no_voltage_behind() {
    let circuit = [
        inductor("L1", "n2", "n1", 0.0031),
        inductor("L8", "n4", "n3", 0.00074),
        source("V9", "n1", "n4", 3000.0),
        capacitor("C3", "n4", "n1", 0.0043),
        inductor("L0", "n1", "gnd", 4.8e-5),
        resistor("R5", "n3", "gnd", 140.0),
        resistor("R2", "n3", "n2", 0.02),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            for first in 0..circuit.len() {
                let mut components = circuit.to_vec();
                components.rotate_left(first);
                let r = run_model(&json!({
                    "format": "openkeito-model", "version": "0.16",
                    "simulation": {"time_step_s": 1e-5, "end_time_s": 6e-5, "method": method,
                        "initialization": "none", "linear_solver": solver},
                    "components": components}));
                let v = r.rows.last().unwrap()[r.col("V(n1)")];
                assert!(v.abs() < 0.1, "{method}, {solver}, from {first}: {v}");
            }
        }
    }
}

/// Capacitive three-phase loads whose neutral only 0.5 H or 1 Mohm joins to
/// gnd: it is at 0 V in a balanced circuit. The neutral of the voltage
/// dependent load, whose capacitances are its own, was at 6.5 kV.
#[test]
fn the_neutral_of_a_capacitive_load_starts_at_zero() {
    let source = json!({"type": "three_phase_source", "name": "G", "bus": "b", "neutral": "gnd",
        "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0, "impedance": {"type": "sequence",
            "r1_ohm": 0.1, "l1_h": 1e-3, "r0_ohm": 0.1, "l0_h": 3e-3}});
    let load = |exponent: Option<f64>, mvar: f64| {
        let mut l = json!({"type": "three_phase_load", "name": "LD", "bus": "b", "neutral": "m",
            "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0, "active_power_mw": 1.0,
            "reactive_power_mvar": mvar});
        if let Some(n) = exponent {
            l["type"] = "voltage_dependent_load".into();
            l["voltage_dependence"] = json!({"type": "exponential",
                "active_exponent": n, "reactive_exponent": n});
        }
        l
    };
    let neutrals = [
        inductor("ZN", "m", "gnd", 0.5),
        resistor("ZN", "m", "gnd", 1e6),
    ];
    for neutral in neutrals {
        for (exponent, mvar) in [
            (None, -50.0),
            (Some(2.0), -50.0),
            (Some(2.0), -1.0),
            (Some(1.5), -5.0),
        ] {
            for h in [1e-6, 1e-5] {
                let components = [source.clone(), load(exponent, mvar), neutral.clone()];
                for method in METHODS {
                    for first in 0..3 {
                        let mut components = components.to_vec();
                        components.rotate_left(first);
                        let r = run_model(&json!({
                            "format": "openkeito-model", "version": "0.17",
                            "simulation": {"time_step_s": h, "end_time_s": 100.0 * h,
                                "method": method, "initialization": "steady_state"},
                            "components": components}));
                        let case = format!("{neutral} {exponent:?} {mvar} {h} {method} {first}");
                        let m = r.col("V(m)");
                        for row in &r.rows {
                            assert!(row[m].abs() < 6.6e-3, "{case}: V(m) = {}", row[m]);
                        }
                        // What the load takes is what the source gives (at t = 0
                        // within what the first solution may keep).
                        let (load, source) = (r.col("I(LD.a)"), r.col("I(G.a)"));
                        for (step, row) in r.rows.iter().enumerate() {
                            let sum = (row[load] + row[source]).abs();
                            let allowed = if step == 0 { 1e-5 } else { 1e-9 } * row[source].abs();
                            assert!(sum < allowed + 1e-7, "{case}: {sum} A left at step {step}");
                        }
                        assert!(
                            r.stats.warnings.iter().all(|w| w.code != "W220"),
                            "{case}: {:?}",
                            r.stats.warnings
                        );
                    }
                }
            }
        }
    }
}

/// Under the trapezoidal rule a capacitor takes the current of the first row
/// as the derivative of its voltage. A large link with 1 nF or 10 nF from each
/// pole to gnd: 1e-6 of the 5 kA of the link, which the nodal solution may
/// keep, moves the voltage of 1 nF by 2.7 V over the next step (#157). The
/// pole n is at 0 V.
#[test]
fn small_capacitors_at_the_poles_of_a_large_link_do_not_move() {
    for (volts, henries, farads, amperes, small, ground) in [
        (400.0, 1e-4, 1e-2, 5000.0, 1e-9, 1e6),
        (800.0, 1e-4, 1.0, 1000.0, 1e-8, 1e6),
        (400.0, 1e-3, 0.1, 5000.0, 1e-9, 1e5),
    ] {
        let link = [
            capacitor("CP", "p", "gnd", small),
            capacitor("CN", "n", "gnd", small),
            source("E", "s", "g", volts),
            resistor("G", "g", "gnd", ground),
            inductor("L1", "s", "p", henries),
            capacitor("C1", "p", "n", farads),
            current("JL", "p", "n", amperes),
            inductor("L2", "n", "g", henries),
        ];
        let allowed = 1e-5 * volts;
        let exact = [
            ("V(n)", 0.0, allowed, allowed),
            ("V(p)", volts, allowed, allowed),
        ];
        let what = format!("{volts} V, {farads} F, {amperes} A, {small} F");
        check(&what, &link, 5e-5, &exact);
    }
}

/// `"initialization": "none"` under the trapezoidal rule, with initial values
/// that the sources contradict: the first stage at t = 0+ takes up the jump,
/// and the rounding of its large numbers was left in the states. The run then
/// swung from step to step: -40 kA and +41 kA for 420 A, +2347 V and -2349 V
/// for -1.26 V (#156). `exact` are the rows of the discrete equations of the
/// trapezoidal rule solved in 60 digits.
fn check_jump(what: &str, circuit: &[Value], h: f64, name: &str, exact: [f64; 7]) {
    let largest = exact.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    for solver in ["dense", "sparse"] {
        for first in 0..circuit.len() {
            let mut components = circuit.to_vec();
            components.rotate_left(first);
            let r = run_model(&json!({
                "format": "openkeito-model", "version": "0.17",
                "simulation": {"time_step_s": h, "end_time_s": 6.0 * h, "method": "trapezoidal",
                    "initialization": "none", "linear_solver": solver},
                "components": components}));
            let k = r.col(name);
            for (step, (row, value)) in r.rows.iter().zip(exact).enumerate() {
                let d = (row[k] - value).abs();
                assert!(
                    d <= 1e-5 * largest,
                    "{what}, {solver}, from component {first}: {name} = {} at step {step}, \
                     not {value}",
                    row[k]
                );
            }
        }
    }
}

#[test]
fn a_capacitor_between_two_sources_that_contradict_it_carries_their_current() {
    let sine = json!({"type": "voltage_source", "name": "V3", "nodes": ["gnd", "n3"],
        "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 50,
            "phase_deg": 141.86127179904747, "offset": 300.0}});
    let circuit = [
        capacitor("C2", "n3", "n1", 0.0017),
        source("V0", "n1", "gnd", 1000.0),
        capacitor("C4", "n3", "n1", 1.6e-7),
        sine,
        current("J1", "n1", "n2", 25.0),
        inductor("L5", "n2", "n1", 0.011),
    ];
    let exact = [
        420.095669,
        420.1992823,
        420.3028406,
        420.406371,
        420.5098463,
        420.6132937,
        420.7166859,
    ];
    check_jump(
        "1.7 mF between 1 kV and a sine",
        &circuit,
        1e-6,
        "I(V3)",
        exact,
    );
}

#[test]
fn an_inductor_that_a_current_source_contradicts_leaves_no_voltage_swing() {
    let sine = json!({"type": "current_source", "name": "J2", "nodes": ["n2", "n3"],
        "waveform": {"type": "sine", "amplitude": 0.64, "frequency_hz": 50,
            "phase_deg": 0.0, "offset": 0.192}});
    let circuit = [
        inductor("L7", "n6", "n1", 0.083),
        capacitor("C0", "n1", "gnd", 3e-5),
        capacitor("C1", "n2", "n1", 2.3e-4),
        sine,
        resistor("R6", "n5", "n4", 4000.0),
        resistor("R5", "n4", "n6", 0.0039),
        inductor("L4", "gnd", "n5", 1.4e-4),
        inductor("L3", "n4", "n3", 0.019),
    ];
    let exact = [
        -1.262961337,
        -1.256900678,
        -1.250869097,
        -1.244866461,
        -1.23889263,
        -1.232947466,
        -1.227030831,
    ];
    check_jump("0 A in series with 0.192 A", &circuit, 1e-7, "V(n5)", exact);
}

/// A capacitor across the output of a vcvs whose control reads a node far
/// from gnd (19 MOhm): t = 0+ is solved over a widened interval (W222), which
/// shifts the states by about eps * dy/dt. The current of the capacitor is
/// fixed by the circuit at every instant, and the trapezoidal rule kept the
/// wrong one of the start with a change of sign at every row: 1.9e6 A for at
/// most 10.6 A of 2S-DIRK at h / 50 (#194, its circuit 555).
/// The step after t = 0 now takes two half steps of backward Euler: 0.26 of
/// it at most over the 100 steps here. Over a longer run the error of the
/// trapezoidal rule in this circuit still grows from step to step (#212), so
/// only the start is checked.
#[test]
fn a_capacitor_across_a_vcvs_keeps_no_current_of_a_widened_start() {
    let sine = |name: &str, a: &str, b: &str, kind: &str, amplitude: f64| {
        json!({"type": kind, "name": name, "nodes": [a, b],
            "waveform": {"type": "sine", "amplitude": amplitude, "frequency_hz": 50, "phase_deg": 0.0}})
    };
    let circuit = [
        current("J6", "n1", "n5", 0.22),
        inductor("L10", "gnd", "n2", 0.17),
        resistor("R4", "n2", "n5", 0.21),
        resistor("D2", "gnd", "n3", 1.9e7),
        capacitor("C8", "n1", "n6", 0.0035),
        json!({"name": "A5", "type": "vcvs", "output": ["n1", "n6"], "control": ["n3", "n6"],
            "gain_v_per_v": -0.15}),
        json!({"name": "W7", "nodes": ["gnd", "n2"], "type": "switch", "initially_closed": true}),
        source("V9", "n3", "n5", -150.0),
        sine("V3", "n4", "n1", "voltage_source", 620.0),
        sine("J0", "gnd", "n1", "current_source", 43.0),
        inductor("L1", "n1", "n2", 0.0031),
    ];
    let h = 1e-5;
    let run = |method: &str, step: f64, solver: &str| {
        run_model(&json!({
            "format": "openkeito-model", "version": "0.20",
            "simulation": {"time_step_s": step, "end_time_s": 100.0 * h, "method": method,
                "initialization": "steady_state", "linear_solver": solver},
            "components": circuit}))
    };
    let largest = |r: &common::Run, from: usize| {
        let k = r.col("I(C8)");
        r.rows[from..]
            .iter()
            .fold(0.0_f64, |m, row| m.max(row[k].abs()))
    };
    let reference = largest(&run("2s-dirk", h / 50.0, "dense"), 0);
    for solver in ["dense", "sparse"] {
        let r = run("trapezoidal", h, solver);
        assert!(
            r.stats.warnings.iter().any(|w| w.code == "W222"),
            "{solver}"
        );
        let ratio = largest(&r, 1) / reference;
        eprintln!("{solver}: largest I(C8) after t = 0 {ratio:.3} of 2S-DIRK at h / 50");
        assert!(ratio < 0.5, "{solver}: {ratio:.3e}");
    }
}

/// The row of t = 0 of the circuit above, under the trapezoidal rule: it came
/// from the second stage of the widened t = 0+, whose derivative C / eps * dv
/// is the one the half steps of the next step never read. I(C8) was 1.9e6 A
/// there, where 2S-DIRK has a few microamperes. The row is now the solution of
/// the one stage of 2S-DIRK, with both solvers and in every order of the
/// components.
#[test]
fn the_row_of_t_0_of_a_widened_start_keeps_no_current_under_the_trapezoidal_rule() {
    let sine = |name: &str, a: &str, b: &str, kind: &str, amplitude: f64| {
        json!({"type": kind, "name": name, "nodes": [a, b],
            "waveform": {"type": "sine", "amplitude": amplitude, "frequency_hz": 50, "phase_deg": 0.0}})
    };
    let circuit = [
        current("J6", "n1", "n5", 0.22),
        inductor("L10", "gnd", "n2", 0.17),
        resistor("R4", "n2", "n5", 0.21),
        resistor("D2", "gnd", "n3", 1.9e7),
        capacitor("C8", "n1", "n6", 0.0035),
        json!({"name": "A5", "type": "vcvs", "output": ["n1", "n6"], "control": ["n3", "n6"],
            "gain_v_per_v": -0.15}),
        json!({"name": "W7", "nodes": ["gnd", "n2"], "type": "switch", "initially_closed": true}),
        source("V9", "n3", "n5", -150.0),
        sine("V3", "n4", "n1", "voltage_source", 620.0),
        sine("J0", "gnd", "n1", "current_source", 43.0),
        inductor("L1", "n1", "n2", 0.0031),
    ];
    let run = |method: &str, solver: &str, components: &[serde_json::Value]| {
        run_model(&json!({
            "format": "openkeito-model", "version": "0.20",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 5e-5, "method": method,
                "initialization": "steady_state", "linear_solver": solver},
            "components": components}))
    };
    for solver in ["dense", "sparse"] {
        for first in 0..circuit.len() {
            let mut components = circuit.to_vec();
            components.rotate_left(first);
            let reference = run("2s-dirk", solver, &components);
            let r = run("trapezoidal", solver, &components);
            assert!(
                r.stats.warnings.iter().any(|w| w.code == "W222"),
                "{solver}, from component {first}"
            );
            let k = r.col("I(C8)");
            assert!(
                r.rows[0][k].abs() < 1e-3,
                "{solver}, from component {first}: I(C8) = {} at t = 0",
                r.rows[0][k]
            );
            // The row is the solution of the one stage of 2S-DIRK, to the last
            // bit, in the same order of the components.
            assert_eq!(r.columns, reference.columns, "{solver}, from {first}");
            for (name, (a, b)) in r
                .columns
                .iter()
                .zip(r.rows[0].iter().zip(&reference.rows[0]))
            {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "{solver}, from component {first}: {name} at t = 0: {a} against {b}"
                );
            }
        }
    }
}

/// A control reads the same row of t = 0 that is written: the current of the
/// capacitor of the circuit above, measured, is that of 2S-DIRK at t = 0 under
/// the trapezoidal rule, where the second stage of the widened t = 0+ would
/// have given it 1.9e6 A. The columns of the signals are those of the row.
#[test]
fn a_control_reads_the_row_of_t_0_of_a_widened_start() {
    let sine = |name: &str, a: &str, b: &str, kind: &str, amplitude: f64| {
        json!({"type": kind, "name": name, "nodes": [a, b],
            "waveform": {"type": "sine", "amplitude": amplitude, "frequency_hz": 50, "phase_deg": 0.0}})
    };
    let circuit = [
        current("J6", "n1", "n5", 0.22),
        inductor("L10", "gnd", "n2", 0.17),
        resistor("R4", "n2", "n5", 0.21),
        resistor("D2", "gnd", "n3", 1.9e7),
        capacitor("C8", "n1", "n6", 0.0035),
        json!({"name": "A5", "type": "vcvs", "output": ["n1", "n6"], "control": ["n3", "n6"],
            "gain_v_per_v": -0.15}),
        json!({"name": "W7", "nodes": ["gnd", "n2"], "type": "switch", "initially_closed": true}),
        source("V9", "n3", "n5", -150.0),
        sine("V3", "n4", "n1", "voltage_source", 620.0),
        sine("J0", "gnd", "n1", "current_source", 43.0),
        inductor("L1", "n1", "n2", 0.0031),
    ];
    let run = |method: &str, solver: &str| {
        run_model(&json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 5e-5, "method": method,
            "initialization": "steady_state", "linear_solver": solver},
        "components": circuit,
        "controls": [
            {"type": "measurement", "name": "ic",
                "quantity": {"type": "branch_current", "component": "C8"}},
            {"type": "gain", "name": "ic_out", "input": "ic", "gain": 1.0},
        ]}))
    };
    for solver in ["dense", "sparse"] {
        let reference = run("2s-dirk", solver);
        let r = run("trapezoidal", solver);
        assert!(
            r.stats.warnings.iter().any(|w| w.code == "W222"),
            "{solver}"
        );
        for name in ["I(C8)", "S(ic)", "S(ic_out)"] {
            let (a, b) = (
                r.rows[0][r.col(name)],
                reference.rows[0][reference.col(name)],
            );
            assert!(a.abs() < 1e-3, "{solver}: {name} = {a} at t = 0");
            assert_eq!(
                a.to_bits(),
                b.to_bits(),
                "{solver}: {name}: {a} against {b}"
            );
        }
    }
}

/// A capacitor across the output of a vcvs, where only inductors lead from it
/// to gnd: t = 0+ is solved over a widened interval (W222), and there the
/// matrix of the second solution was singular to working precision, so the
/// first row kept 1334 A in place of 0 A in 10 of the 11 rotations with the
/// dense solver (#146). The interval is now widened until it is regular.
#[test]
fn a_capacitor_across_the_output_of_a_vcvs_starts_without_current() {
    let circuit = [
        resistor("R4", "n2", "n5", 1.9),
        inductor("L1", "n1", "n2", 0.035),
        inductor("L10", "gnd", "n2", 0.11),
        current("J0", "gnd", "n1", 5.6),
        diode("D2", "gnd", "n3", 0.0095, 1.9e7),
        current("J6", "n1", "n5", 18.0),
        capacitor("C8", "n1", "n6", 7.5e-5),
        source("V9", "n3", "n5", -1000.0),
        json!({"name": "A5", "type": "vcvs", "output": ["n1", "n6"], "control": ["n3", "n6"],
            "gain_v_per_v": -1.5}),
        json!({"name": "W7", "nodes": ["gnd", "n2"], "type": "switch", "initially_closed": true}),
        source("V3", "n4", "n1", 1000.0),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            for first in 0..circuit.len() {
                let mut components = circuit.to_vec();
                components.rotate_left(first);
                let r = run_model(&json!({
                    "format": "openkeito-model", "version": "0.16",
                    "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "method": method,
                        "initialization": "steady_state", "linear_solver": solver},
                    "components": components}));
                let k = r.col("I(C8)");
                for (step, row) in r.rows.iter().enumerate() {
                    assert!(
                        row[k].abs() < 1e-6,
                        "{method}, {solver}, from component {first}: I(C8) = {} at step {step}",
                        row[k]
                    );
                }
            }
        }
    }
}

fn arrester(name: &str, a: &str, b: &str, table: [[f64; 2]; 2]) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
        "characteristic": {"type": "table", "symmetric": true,
            "voltage_v": [table[0][0], table[1][0]], "current_a": [table[0][1], table[1][1]]}})
}

/// Nodes that a small resistance joins, that only inductors hold at t = 0+, with
/// an arrester below its dead band (#425): in every rotation of the components and
/// with both linear solvers the voltage of `node` is `exact(t)`, within 1e-9 of
/// `volts`, in the row of t = 0 and the `steps` after it. In some of the rotations the
/// first interval is widened (W222), which only `at_any_interval` leaves comparable.
fn check_below_the_dead_band(
    components: &[Value],
    simulation: (&str, f64, u32),
    node: &str,
    volts: f64,
    at_any_interval: bool,
    exact: &dyn Fn(f64) -> f64,
) {
    let (method, h, steps) = simulation;
    let (mut off, mut compared) = (Vec::new(), 0);
    for solver in ["dense", "sparse"] {
        for first in 0..components.len() {
            let mut components = components.to_vec();
            components.rotate_left(first);
            let r = run_model(&json!({
                "format": "openkeito-model", "version": "0.16",
                "simulation": {"time_step_s": h, "end_time_s": f64::from(steps.max(1)) * h,
                    "method": method, "linear_solver": solver},
                "components": components}));
            let warnings = &r.stats.warnings;
            assert!(warnings.iter().all(|w| w.code == "W222"), "{warnings:?}");
            if !(at_any_interval || warnings.is_empty()) {
                continue;
            }
            compared += 1;
            let v = r.col(&format!("V({node})"));
            for (row, &t) in r.rows.iter().zip(&r.t).take(steps as usize + 1) {
                if (row[v] - exact(t)).abs() > 1e-9 * volts {
                    off.push((solver, first, t, row[v], exact(t)));
                }
            }
        }
    }
    assert!(compared >= components.len(), "{compared} runs compared");
    assert!(
        off.is_empty(),
        "solver, first component, time, voltage, expected: {off:?}"
    );
}

/// 125.7 kV behind a reactor, and an arrester that conducts from 147.371 kV on: no
/// current flows, and the node is at the voltage of the source. It was at the end of
/// the dead band in the first row.
#[test]
fn an_arrester_behind_a_reactor_starts_below_its_dead_band() {
    let circuit = [
        resistor("R", "a", "b", 0.0003429),
        source("E", "s", "gnd", 125.7e3),
        arrester("Z", "b", "gnd", [[147_371.0, 0.0], [176_800.0, 58.51]]),
        inductor("L", "s", "a", 91.51),
    ];
    let run = ("2s-dirk", 5e-5, 0);
    check_below_the_dead_band(&circuit, run, "b", 125.7e3, true, &|_| 125.7e3);
}

/// The load is behind a second reactor, and holds nothing at t = 0+: over the
/// interval eps of the first row the voltage divides as L / eps + R. It was at the
/// other end of the dead band, -750 kV in place of 30.3 kV.
#[test]
fn a_load_behind_a_reactor_does_not_turn_the_sign_of_the_first_row() {
    let (h, volts) = (1e-6, 500e3);
    let circuit = [
        resistor("R3", "b", "c", 1.577e-5),
        arrester("Z", "a", "gnd", [[750e3, 0.0], [825e3, 277.1]]),
        resistor("R2", "a", "b", 1e-6),
        inductor("L1", "r", "a", 1.548),
        resistor("RL", "d", "gnd", 5213.0),
        inductor("L2", "c", "d", 0.1),
        resistor("R1", "s", "r", 100.0),
        source("E", "s", "gnd", volts),
    ];
    let eps = 1e-6 * h;
    let (above, below) = (100.0 + 1.548 / eps, 0.1 / eps + 5213.0 + 1.677e-5);
    let first = volts * below / (above + below);
    assert!((first - 30_339.807).abs() < 1e-3);
    check_below_the_dead_band(&circuit, ("2s-dirk", h, 0), "a", volts, false, &|_| first);
}

/// No current flows here either: every node follows the source. Under the trapezoidal
/// rule the wrong first row, 122.263 kV, came back in every second row to the end.
#[test]
fn a_wrong_first_row_does_not_swing_on_under_the_trapezoidal_rule() {
    let volts = 125.7e3;
    let circuit = [
        resistor("R1", "s", "r", 1.991),
        resistor("R2", "a", "b", 1.256e-5),
        resistor("R3", "b", "c", 1.523e-5),
        inductor("L", "r", "a", 0.03459),
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "sine", "amplitude": volts, "frequency_hz": 50.0,
                "phase_deg": 90.0}}),
        arrester("Z", "b", "gnd", [[129_137.0, 0.0], [155e3, 89.82]]),
    ];
    let source = |t: f64| volts * (std::f64::consts::TAU * 50.0 * t).cos();
    let run = ("trapezoidal", 1e-5, 50);
    check_below_the_dead_band(&circuit, run, "a", volts, true, &source);
}
