//! The electrolyzer stack (`electrolyzer_stack`, format 0.16, #80): its
//! current at a voltage against the solved equation of the cell, its
//! response to a step of the current against the closed form of R_ohm and
//! R_act || C_dl, the same stack built from a resistor, a table, a capacitor
//! and a dc source, and a stack behind a rectifier that starts in its steady
//! state without excluded components (#79).

mod common;

use common::{run_model as run, Run};
use serde_json::{json, Value};

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(name);
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

/// A stack: cells in series, electrode area in m2, temperature in degrees
/// Celsius and the coefficients [r1, r2], [s1, s2, s3], [t1, t2, t3].
#[derive(Clone, Copy)]
struct Stack {
    n: f64,
    area: f64,
    temperature: f64,
    u_rev: f64,
    r: [f64; 2],
    s: [f64; 3],
    t: [f64; 3],
}

/// The coefficients tabulated by Cantisani et al. (arXiv:2311.09882,
/// Table I, from Rizwan et al. 2021), a second set with every term of s
/// and t in use, and a PEM stack: the cell of Pfennig et al. (2025, Int. J.
/// Hydrogen Energy 104, Tables 2 and 6: 25 cells of 6000 cm2) at 60 degC,
/// mapped from its Tafel form by `openkeito.electrolyzer.tafel_coefficients`
/// (docs/tutorial/02_electrolyzer_plant.py). Its coefficients hold at 60 degC
/// only; the test at 40 degC uses them as numbers.
const SETS: [Stack; 3] = [
    Stack {
        n: 200.0,
        area: 2.5,
        temperature: 70.0,
        u_rev: 1.18,
        r: [2.18e-4, -4.25e-7],
        s: [0.11793, 0.0, 0.0],
        t: [-0.14529, 11.794, 395.68],
    },
    Stack {
        n: 120.0,
        area: 0.8,
        temperature: 60.0,
        u_rev: 1.23,
        r: [1.5e-4, -3e-7],
        s: [0.08, 1e-4, 2e-6],
        t: [0.01, 2.0, 30.0],
    },
    Stack {
        n: 25.0,
        area: 0.6,
        temperature: 60.0,
        u_rev: 1.1991225,
        r: [1.2312719e-5, 0.0],
        s: [0.1322082, 0.0, 0.0],
        t: [0.05997601, 0.0, 0.0],
    },
];

/// The sets for a single step: the alkaline one at 0.3 A/cm2 and the PEM one
/// at 2 A/cm2 (in A/m2).
const RATED: [(usize, f64); 2] = [(0, 3000.0), (2, 2.0e4)];

impl Stack {
    fn at(self, temperature: f64) -> Stack {
        Stack {
            temperature,
            ..self
        }
    }

    fn json(&self, name: &str, nodes: [&str; 2], c_per_m2: Option<f64>) -> Value {
        let mut v = json!({"type": "electrolyzer_stack", "name": name, "nodes": nodes,
            "cells_in_series": self.n as u32, "electrode_area_m2": self.area,
            "reversible_voltage_v": self.u_rev, "ohmic_coefficients": self.r,
            "overvoltage_coefficients": self.s, "current_density_coefficients": self.t,
            "temperature_c": self.temperature});
        if let Some(c) = c_per_m2 {
            v["double_layer_capacitance_f_per_m2"] = c.into();
        }
        v
    }

    fn resistance(&self) -> f64 {
        self.n * (self.r[0] + self.r[1] * self.temperature) / self.area
    }

    /// (a, b) of the overvoltage a log10(b I + 1).
    fn activation(&self) -> (f64, f64) {
        let t = self.temperature;
        let s = self.s[0] + self.s[1] * t + self.s[2] * t * t;
        let tt = self.t[0] + self.t[1] / t + self.t[2] / (t * t);
        (self.n * s, tt / self.area)
    }

    fn overvoltage(&self, i: f64) -> f64 {
        let (a, b) = self.activation();
        a * (b * i + 1.0).log10()
    }

    fn voltage(&self, i: f64) -> f64 {
        self.n * self.u_rev + self.resistance() * i + self.overvoltage(i)
    }

    /// The current at the voltage `v`, by bisection to the last bits.
    fn current(&self, v: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, (v - self.n * self.u_rev) / self.resistance());
        for _ in 0..300 {
            let mid = 0.5 * (lo + hi);
            if self.voltage(mid) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    /// dv/di of the overvoltage at the current i.
    fn activation_resistance(&self, i: f64) -> f64 {
        let (a, b) = self.activation();
        a * b / (std::f64::consts::LN_10 * (b * i + 1.0))
    }
}

fn model(h: f64, end: f64, components: Vec<Value>, outputs: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": components, "outputs": outputs})
}

#[test]
fn on_a_voltage_source_the_stack_draws_the_current_of_its_equation() {
    // The three sets, two temperatures each, current densities 0.01 to 3 A/cm2.
    let mut worst: f64 = 0.0;
    for set in SETS {
        for temperature in [set.temperature, set.temperature - 20.0] {
            let stack = set.at(temperature);
            for j in [100.0, 1e3, 5e3, 2e4, 3e4] {
                let i = j * stack.area;
                let v = stack.voltage(i);
                let m = model(
                    1e-5,
                    1e-3,
                    vec![
                        json!({"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
                            "waveform": {"type": "dc", "value": v}}),
                        stack.json("EL1", ["dc", "gnd"], Some(2.0)),
                    ],
                    vec![
                        json!({"type": "branch_current", "component": "EL1"}),
                        json!({"type": "signal", "signal": "EL1.p"}),
                        json!({"type": "signal", "signal": "EL1.h2_mol_per_s"}),
                    ],
                );
                let r = run(&m);
                assert!(r.codes().is_empty(), "{:?}", r.codes());
                let exact = stack.current(v);
                for x in r.values("I(EL1)") {
                    worst = worst.max((x - exact).abs() / exact);
                }
                let p = r.values("S(EL1.p)");
                assert!((p[0] - v * exact).abs() <= 1e-6 * v * exact);
                let h2 = r.values("S(EL1.h2_mol_per_s)");
                let faraday = 96485.33212;
                assert!((h2[0] - stack.n * exact / (2.0 * faraday)).abs() <= 1e-6 * h2[0]);
            }
        }
    }
    // The equation within the stage, without a table: rounding only.
    eprintln!("constant voltage: worst relative current error {worst:e}");
    assert!(worst <= 1e-6, "{worst}");
    assert!(worst <= 1e-10, "{worst}");
}

/// The stack on a current source of i0 that steps by di at t1: the
/// voltage across it.
fn step_response(stack: Stack, c_per_m2: f64, i0: f64, di: f64, h: f64, end: f64) -> Run {
    let m = model(
        h,
        end,
        vec![
            json!({"type": "current_source", "name": "J", "nodes": ["gnd", "dc"],
                "waveform": {"type": "step", "time_s": 1e-3, "before": i0, "after": i0 + di}}),
            stack.json("EL1", ["dc", "gnd"], Some(c_per_m2)),
        ],
        vec![json!({"type": "node_voltage", "node": "dc"})],
    );
    run(&m)
}

#[test]
fn a_step_of_the_current_jumps_by_r_ohm_and_rises_with_r_act_c_dl() {
    for (k, j0) in RATED {
        step_of_the_current(SETS[k], j0);
    }
}

fn step_of_the_current(stack: Stack, j0: f64) {
    let i0 = j0 * stack.area;
    let di = 0.01 * i0;
    let r_act = stack.activation_resistance(i0);
    // C_dl per area that makes the time constant 10 ms.
    let c = 0.01 / r_act;
    let c_per_m2 = c * stack.n / stack.area;
    let h = 1e-6;
    let r = step_response(stack, c_per_m2, i0, di, h, 0.2);
    let v = r.values("V(dc)");
    let k1 = (1e-3 / h).round() as usize;
    // Steady before the step.
    assert!(
        (v[0] - stack.voltage(i0)).abs() <= 1e-9 * v[0],
        "{} {}",
        v[0],
        stack.voltage(i0)
    );
    assert!((v[k1] - v[0]).abs() <= 1e-9 * v[0]);
    // The jump of the first step: R_ohm di, and the start of the rise.
    let jump = v[k1 + 1] - v[k1];
    let expected = stack.resistance() * di + r_act * di * (1.0 - (-h / 0.01_f64).exp());
    assert!(
        (jump - expected).abs() <= 1e-3 * expected,
        "{jump} {expected}"
    );
    // The time constant: 63.2 % of the change of the overvoltage.
    let total = stack.voltage(i0 + di) - stack.voltage(i0);
    let after_jump = stack.resistance() * di;
    let target = v[k1] + after_jump + (1.0 - (-1.0_f64).exp()) * (total - after_jump);
    let k = (k1..v.len()).find(|&k| v[k] >= target).unwrap();
    let tau = (k - k1) as f64 * h;
    eprintln!(
        "step: jump {:e} (expected {expected:e}), tau {tau:e} s, end {:e}",
        (jump - expected) / expected,
        (v.last().unwrap() - stack.voltage(i0 + di)) / v.last().unwrap()
    );
    assert!((tau - 0.01).abs() <= 0.01 * 0.01, "{tau}");
    // The end: the voltage of the equation at the new current.
    let last = *v.last().unwrap();
    assert!(
        (last - stack.voltage(i0 + di)).abs() <= 1e-6 * last,
        "{last}"
    );
}

#[test]
fn the_stack_agrees_with_a_resistor_a_table_a_capacitor_and_a_source() {
    // The way of the case of #98: R_ohm, the overvoltage as a nonlinear
    // resistor of 2000 points (log-spaced currents) in parallel with C_dl,
    // and the reversible voltage. A step of the load: the waveforms agree to
    // the error of the table.
    for (k, j0) in RATED {
        agreement(SETS[k], j0);
    }
}

fn agreement(stack: Stack, j0: f64) {
    let i0 = j0 * stack.area;
    let di = 0.3 * i0;
    let c_per_m2 = 2.0;
    let c = c_per_m2 * stack.area / stack.n;
    let currents: Vec<f64> = (0..2000)
        .map(|k| 1e-3 * i0 * (1e4_f64).powf(k as f64 / 1999.0))
        .collect();
    let voltages: Vec<f64> = currents.iter().map(|&i| stack.overvoltage(i)).collect();
    let source = |name: &str, node: &str| {
        json!({"type": "current_source", "name": name, "nodes": ["gnd", node],
            "waveform": {"type": "step", "time_s": 1e-3, "before": i0, "after": i0 + di}})
    };
    let h = 1e-5;
    let m = model(
        h,
        0.05,
        vec![
            source("J1", "a"),
            stack.json("EL1", ["a", "gnd"], Some(c_per_m2)),
            source("J2", "b"),
            json!({"type": "resistor", "name": "R", "nodes": ["b", "m"], "resistance_ohm": stack.resistance()}),
            json!({"type": "nonlinear_resistor", "name": "ACT", "nodes": ["m", "e"],
                "characteristic": {"type": "table", "voltage_v": voltages, "current_a": currents, "symmetric": true}}),
            json!({"type": "capacitor", "name": "CDL", "nodes": ["m", "e"], "capacitance_f": c}),
            json!({"type": "voltage_source", "name": "EREV", "nodes": ["e", "gnd"],
                "waveform": {"type": "dc", "value": stack.n * stack.u_rev}}),
        ],
        vec![
            json!({"type": "node_voltage", "node": "a"}),
            json!({"type": "node_voltage", "node": "b"}),
        ],
    );
    let r = run(&m);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    let (a, b) = (r.values("V(a)"), r.values("V(b)"));
    let worst = a
        .iter()
        .zip(&b)
        .fold(0.0_f64, |w, (x, y)| w.max((x - y).abs() / x.abs()));
    eprintln!("table of 2000 points: worst relative difference {worst:e}");
    assert!(worst <= 1e-3, "{worst}");
}

#[test]
fn a_stack_behind_a_rectifier_starts_in_its_steady_state() {
    // A grid, a transformer and a grid-following rectifier whose dc voltage
    // a PI controls, with C_dc and the stack on its dc side: no component
    // excluded, the controller's set point the dc voltage at t = 0.
    let stack = json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
        "cells_in_series": 600, "electrode_area_m2": 0.68, "reversible_voltage_v": 1.18,
        "ohmic_coefficients": [2.18e-4, -4.25e-7], "overvoltage_coefficients": [0.11793, 0.0, 0.0],
        "current_density_coefficients": [-0.14529, 11.794, 395.68], "temperature_c": 70.0,
        "double_layer_capacitance_f_per_m2": 2.0});
    let m = json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 2.0, "initialization": "steady_state"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "grid", "line_voltage_rms_v": 22000.0,
                "frequency_hz": 50.0,
                "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.015, "r0_ohm": 1.0, "l0_h": 0.03}},
            {"type": "three_phase_transformer", "name": "T1", "buses": ["grid", "ac"],
                "vector_group": "YNyn0", "lv_neutral": "gnd", "rated_voltage_kv": [22.0, 0.69],
                "rated_power_mva": 2.5, "rated_frequency_hz": 50.0, "impedance_percent": 6.0,
                "resistance_percent": 0.6},
            {"type": "grid_following_converter", "name": "REC", "bus": "ac", "rated_power_mva": 2.0,
                "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0, "dc_voltage_kv": 1.2,
                "modulation_limit": 1.155, "dc_nodes": ["dc", "gnd"],
                "reference": {"type": "current", "d_pu": "i_d_ref", "q_pu": 0.0},
                "operating_point": {"active_power_mw": -1.5, "voltage_kv": 0.6855, "angle_deg": -2.93}},
            {"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 0.02},
            stack
        ],
        "controls": [
            {"type": "initial_value", "name": "vdc_ref", "input": "REC.v_dc"},
            {"type": "sum", "name": "vdc_err", "inputs": ["REC.v_dc", "vdc_ref"], "signs": [1.0, -1.0]},
            {"type": "pi", "name": "i_d_ref", "input": "vdc_err", "proportional_gain": 0.01,
                "integral_gain_per_s": 0.5, "initial_integral": "REC.i_d"}
        ],
        "outputs": [{"type": "node_voltage", "node": "dc"}, {"type": "signal", "signal": "REC.p"}]});
    let codes: Vec<&str> = common::diagnostics(&m).iter().map(|d| d.code).collect();
    assert_eq!(codes, ["W183"]);
    let r = run(&m);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    let v = r.values("V(dc)");
    let drift = v.iter().fold(0.0_f64, |w, x| w.max((x - v[0]).abs()));
    // The case of #98 held 0.02 V with its dc side started by hand.
    assert!(drift <= 0.02, "{drift}");
    let p = r.values("S(REC.p)");
    let p_drift = p.iter().fold(0.0_f64, |w, x| w.max((x - p[0]).abs()));
    eprintln!(
        "rectifier: V_dc {:e} V, drift {drift:e} V, P drift {p_drift:e} pu",
        v[0]
    );
    assert!(p_drift <= 5e-5, "{p_drift}");
}

/// The stack of `examples/electrolyzer.json` (600 cells, 0.68 m2, 70 degC)
/// on a dc source behind 1 mohm that steps from the voltage of 1360 A to
/// `after` at 10 ms, with or without its double layer capacitance.
fn voltage_step(after: f64, with_c: bool) -> Run {
    let mut stack = SETS[0].at(70.0);
    stack.n = 600.0;
    stack.area = 0.68;
    let m = model(
        2e-5,
        0.05,
        vec![
            json!({"type": "voltage_source", "name": "V", "nodes": ["e", "gnd"],
                "waveform": {"type": "step", "time_s": 0.01, "before": 1098.19, "after": after}}),
            json!({"type": "resistor", "name": "R", "nodes": ["e", "dc"], "resistance_ohm": 1e-3}),
            stack.json("EL1", ["dc", "gnd"], with_c.then_some(2.0)),
        ],
        vec![json!({"type": "branch_current", "component": "EL1"})],
    );
    run(&m)
}

#[test]
fn large_steps_of_the_voltage_converge_on_both_sides_of_zero_current() {
    // Steps of -15 % and down to below the reversible voltage of the stack
    // (708 V), where the current changes its sign: the overvoltage is
    // solved within a few iterations per stage, and the run ends at the
    // current of the equation.
    let mut stack = SETS[0].at(70.0);
    stack.n = 600.0;
    stack.area = 0.68;
    // The current through 1 mohm and the stack, by bisection over both
    // signs (the overvoltage continued as an odd function).
    let exact = |v: f64| {
        let f = |i: f64| {
            stack.n * stack.u_rev
                + (stack.resistance() + 1e-3) * i
                + i.signum() * stack.overvoltage(i.abs())
        };
        let (mut lo, mut hi) = (-1e6, 1e6);
        for _ in 0..300 {
            let mid = 0.5 * (lo + hi);
            if f(mid) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    for after in [933.0, 800.0, 708.0, 700.0] {
        for with_c in [true, false] {
            let r = voltage_step(after, with_c);
            let most = r.stats.max_operating_point_iterations;
            let end = *r.values("I(EL1)").last().unwrap();
            let i = exact(after);
            eprintln!(
                "{after} V, C_dl {with_c}: {most} iterations, end {end:e} A (equation {i:e})"
            );
            assert!(most <= 10, "{after} {with_c}: {most}");
            assert!(
                (end - i).abs() <= 1e-7 * i.abs().max(1.0),
                "{after} {with_c}: {end} {i}"
            );
        }
    }
}

#[test]
fn a_deep_fault_behind_the_rectifier_does_not_stop_the_stack() {
    // examples/electrolyzer.json with a three-phase fault on the ac side of
    // the rectifier from 0.2 s to 0.35 s: the dc voltage falls (to 866 V
    // with 3 mohm) and the stack follows it.
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/electrolyzer.json"),
    )
    .unwrap();
    for r_fault in [0.003, 0.006, 0.012] {
        for with_c in [true, false] {
            let mut m: Value = serde_json::from_str(&text).unwrap();
            m["simulation"]["end_time_s"] = 0.5.into();
            m["controls"][1]["time_s"] = 10.0.into();
            if !with_c {
                m["components"][4]
                    .as_object_mut()
                    .unwrap()
                    .remove("double_layer_capacitance_f_per_m2");
            }
            m["components"]
                .as_array_mut()
                .unwrap()
                .push(json!({"type": "fault", "name": "F1",
                "bus": "ac", "phases": ["a", "b", "c"], "ground": true,
                "fault_resistance_ohm": r_fault, "ground_resistance_ohm": 0.0,
                "start_time_s": 0.2, "clear_time_s": 0.35}));
            let r = run(&m);
            let lowest = r
                .values("V(dc)")
                .iter()
                .fold(f64::INFINITY, |m, v| m.min(*v));
            let most = r.stats.max_operating_point_iterations;
            eprintln!(
                "fault {r_fault} ohm, C_dl {with_c}: lowest V_dc {lowest:e} V, {most} iterations"
            );
            assert!(most <= 10, "{most}");
            assert!(lowest < 1050.0, "{lowest}");
        }
    }
}
