//! W279: a resistance that follows a signal makes a run with the trapezoidal rule one of
//! backward Euler (#532).
//!
//! 100 V at 50 Hz behind 1 ohm and a reactance of 10 ohm, and beside it a
//! `controlled_resistor` of 1 Gohm or more, whose signal rises on a ramp: the number of
//! the steps in which it changes is chosen by hand, and it carries nearly nothing.

mod common;

use common::{run_model, run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

const H: f64 = 1e-4;
const W: f64 = 2.0 * std::f64::consts::PI * 50.0;

/// A resistance from `node` whose signal changes at the grid points `from + 1` to `to`.
fn moving(name: &str, node: &str, from: u32, to: u32) -> (Value, [Value; 2]) {
    let (ramp, signal) = (format!("{name}_ramp"), format!("{name}_ohm"));
    // In the middle between two grid points, so that rounding decides nothing.
    let start = (f64::from(from) + 0.5) * H;
    let top = 1e9 + (f64::from(to) - f64::from(from) - 0.5) * H * 1e9;
    (
        json!({"type": "controlled_resistor", "name": name, "nodes": [node, "gnd"],
            "signal": signal, "minimum_resistance_ohm": 1.0, "initial_resistance_ohm": 1e9}),
        [
            json!({"type": "ramp", "name": ramp, "start_time_s": start, "slope_per_s": 1e9, "initial": 1e9}),
            json!({"type": "limiter", "name": signal, "input": ramp, "minimum": 0.0, "maximum": top}),
        ],
    )
}

/// The circuit with `steps` steps and the resistances `moved`.
fn model(method: &str, steps: u32, moved: &[(&str, &str, u32, u32)]) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "V", "nodes": ["s", "gnd"],
            "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}}),
        json!({"type": "resistor", "name": "R", "nodes": ["s", "a"], "resistance_ohm": 1.0}),
        json!({"type": "inductor", "name": "L", "nodes": ["a", "gnd"], "inductance_h": 10.0 / W}),
    ];
    let mut controls = Vec::new();
    for &(name, node, from, to) in moved {
        let (component, blocks) = moving(name, node, from, to);
        components.push(component);
        controls.extend(blocks);
    }
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": f64::from(steps) * H, "method": method,
            "initialization": "steady_state"},
        "components": components, "controls": controls,
        "outputs": [{"type": "branch_current", "component": "L"}]})
}

/// The path and the message of the W279 of a run, of which there is one at most.
fn w279(run: &Run) -> Option<(String, String)> {
    let mut found = run.stats.warnings.iter().filter(|w| w.code == "W279");
    let first = found.next().map(|w| (w.path.clone(), w.message.clone()));
    assert!(found.next().is_none(), "one warning at most");
    first
}

fn of(m: &Value) -> Option<(String, String)> {
    w279(&run_model(m))
}

#[test]
fn more_than_half_of_the_steps_are_reported_with_the_element_and_the_share() {
    for (changed, share) in [
        (400, None),
        (500, None),
        (501, Some("50 %")),
        (750, Some("75 %")),
    ] {
        let found = of(&model(
            "trapezoidal",
            1000,
            &[("RX", "s", 100, 100 + changed)],
        ));
        let Some(share) = share else {
            assert_eq!(found, None, "{changed}");
            continue;
        };
        let (path, message) = found.unwrap_or_else(|| panic!("{changed}: no W279"));
        assert_eq!(path, "RX");
        assert!(
            message.contains(&format!("in {share} of the steps, ")),
            "{message}"
        );
        assert!(
            message.contains(&format!("RX (in {share} of the steps)")),
            "{message}"
        );
    }
}

#[test]
fn the_default_method_and_a_resistance_that_stays_give_none() {
    assert_eq!(of(&model("2s-dirk", 1000, &[("RX", "s", 0, 1000)])), None);
    assert_eq!(
        of(&model("trapezoidal", 1000, &[("RX", "s", 2000, 3000)])),
        None
    );
}

#[test]
fn a_run_of_fewer_than_100_steps_gives_none() {
    assert_eq!(of(&model("trapezoidal", 99, &[("RX", "s", 0, 99)])), None);
    assert!(of(&model("trapezoidal", 100, &[("RX", "s", 0, 100)])).is_some());
}

#[test]
fn switches_alone_give_none_and_do_not_count() {
    // A switch that changes at every grid point: the half steps follow it as well.
    for changed in [0, 400] {
        let mut m = model("trapezoidal", 1000, &[("RX", "s", 0, changed)]);
        m["simulation"]["switching"] = "grid".into();
        m["simulation"]["initialization"] = "none".into();
        m["components"].as_array_mut().unwrap().push(json!(
            {"type": "controlled_switch", "name": "S", "nodes": ["s", "gnd"], "gate": "g",
             "on_resistance_ohm": 1e6, "off_resistance_ohm": 1e9}));
        m["controls"].as_array_mut().unwrap().extend([
            json!({"type": "ramp", "name": "n", "slope_per_s": 1.0 / H}),
            json!({"type": "expression", "name": "g", "expression": "cos(pi * n)", "variables": {"n": "n"}}),
        ]);
        let run = run_model(&m);
        assert!(run.stats.events.len() > 900, "{}", run.stats.events.len());
        assert_eq!(w279(&run), None, "{changed}");
    }
}

#[test]
fn the_steps_of_several_resistances_are_taken_together_once_each() {
    // 40 % of the steps each: one after the other, and at the same steps.
    let after = [("RX", "s", 0, 400), ("RY", "a", 500, 900)];
    let (path, message) = of(&model("trapezoidal", 1000, &after)).expect("W279");
    assert_eq!(path, "RX, RY");
    assert!(message.contains("in 80 % of the steps, "), "{message}");
    assert!(
        message.contains("RX (in 40 % of the steps), RY (in 40 % of the steps)"),
        "{message}"
    );
    let together = [("RX", "s", 0, 400), ("RY", "a", 0, 400)];
    assert_eq!(of(&model("trapezoidal", 1000, &together)), None);
    // Six are named, those that changed most often first.
    let names = ["R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8"];
    let many: Vec<_> = (0..8)
        .map(|k| (names[k as usize], "s", 0, 600 + 10 * k))
        .collect();
    let (path, _) = of(&model("trapezoidal", 1000, &many)).expect("W279");
    assert_eq!(path, "R8, R7, R6, R5, R4, R3, and 2 more");
}

/// Whatever integrates is known by its matrix, also where it is prepared for the
/// coefficients of the run alone.
#[test]
fn coupled_branches_count_as_something_that_is_integrated() {
    let mut m = model("trapezoidal", 200, &[("RX", "b.a", 0, 200)]);
    m["components"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["name"] == "RX");
    m["components"].as_array_mut().unwrap().extend([
        json!({"type": "three_phase_source", "name": "G", "bus": "s", "line_voltage_rms_v": 100.0,
            "frequency_hz": 50.0}),
        json!({"type": "coupled_rl", "name": "LN", "buses": ["s", "b"], "impedance":
            {"type": "sequence", "r1_ohm": 0.1, "l1_h": 0.01, "r0_ohm": 0.3, "l0_h": 0.03}}),
        json!({"type": "three_phase_load", "name": "LD", "bus": "b", "rated_voltage_kv": 0.1,
            "rated_frequency_hz": 50.0, "active_power_mw": 1e-3, "reactive_power_mvar": 0.0}),
    ]);
    m["outputs"] = json!([{"type": "branch_current", "component": "LN"}]);
    assert_eq!(of(&m).expect("W279").0, "RX");
}

/// The losses that the hint and the documents give, against the phasors of the current:
/// a series resistance of w h / 4 times the reactance.
#[test]
fn the_current_is_that_of_the_circuit_with_the_added_resistance() {
    let current = |method: &str| {
        let run = run_model(&model(method, 4000, &[("RX", "s", 0, 4000)]));
        // The last whole period, sin as the reference.
        let k = run.col("I(L)");
        let (mut re, mut im) = (0.0, 0.0);
        for n in 3800..4000 {
            let (i, angle) = (run.rows[n][k], W * run.t[n]);
            re += i * angle.sin() / 100.0;
            im += i * angle.cos() / 100.0;
        }
        (re, im)
    };
    let closed = |r: f64| {
        let z2 = r * r + 100.0;
        (100.0 * r / z2, -1000.0 / z2)
    };
    let apart = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) / b.0.hypot(b.1);
    let added = 10.0 * W * H / 4.0;
    // The rule itself is within (w h)^2 / 12 = 8e-5; what is added is 7.8e-3.
    assert!(apart(current("trapezoidal"), closed(1.0 + added)) < 1e-4);
    assert!(apart(current("trapezoidal"), closed(1.0)) > 7e-3);
    assert!(apart(current("2s-dirk"), closed(1.0)) < 1e-4);
}

/// Two circuits joined by a line. Each part takes its own steps after an action, on any
/// number of threads; solved as a whole, the steps of both count.
#[test]
fn the_parts_of_a_divided_circuit_count_their_own_steps_on_any_number_of_threads() {
    let divided = |moved: &[(&str, &str, u32, u32)], partitioning: &str| {
        let mut m = model("trapezoidal", 1000, moved);
        m["simulation"]["partitioning"] = partitioning.into();
        m["components"].as_array_mut().unwrap().extend([
            json!({"type": "bergeron_line", "name": "LN", "nodes": [["a"], ["b"]], "length_km": 100.0,
                "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                    "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1.6e-8]]}}),
            json!({"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 250.0}),
            json!({"type": "capacitor", "name": "CB", "nodes": ["b", "gnd"], "capacitance_f": 1e-6}),
        ]);
        m
    };
    let run = |m: &Value, threads: usize, whole: bool| {
        let loaded = openkeito_model::load_str(&m.to_string()).expect("valid");
        let mut sim = Simulator::from_model(&loaded.model)
            .expect("circuit builds")
            .with_whole_switching(whole);
        sim.use_threads(threads);
        run_sim(sim, H)
    };
    // RY changes in 75 % of the steps, RX, in the other part, in 40 %.
    let m = divided(&[("RX", "s", 0, 400), ("RY", "b", 100, 850)], "every_line");
    let one = run(&m, 1, false);
    assert_eq!(one.stats.parts, 2);
    let (path, message) = w279(&one).expect("W279");
    assert_eq!(path, "RY");
    assert!(message.contains("in 75 % of the steps, "), "{message}");
    for threads in [2, 4] {
        assert_eq!(w279(&run(&m, threads, false)), w279(&one), "{threads}");
    }
    // As a whole: 850 of the 1000 steps.
    let off = divided(&[("RX", "s", 0, 400), ("RY", "b", 100, 850)], "off");
    for (m, whole) in [(&m, true), (&off, false)] {
        let (path, message) = w279(&run(m, 1, whole)).expect("W279");
        assert_eq!(path, "RY, RX");
        assert!(message.contains("in 85 % of the steps, "), "{message}");
    }
    // The part of RY without its capacitance integrates nothing.
    let mut bare = m.clone();
    bare["components"].as_array_mut().unwrap().pop();
    assert_eq!(w279(&run(&bare, 2, false)), None);
    // Neither part has more than half of its own.
    let less = [("RX", "s", 0, 400), ("RY", "b", 500, 900)];
    assert_eq!(w279(&run(&divided(&less, "every_line"), 2, false)), None);
    assert!(w279(&run(&divided(&less, "off"), 1, false)).is_some());
}

#[test]
fn the_temperature_of_a_stack_counts_as_well_unless_it_is_sampled() {
    let stack = |signal: &str, method: &str, between: Value| {
        json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": H, "end_time_s": 0.1, "method": method},
            "components": [
                {"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
                    "waveform": {"type": "dc", "value": 360.0}},
                between,
                {"type": "electrolyzer_stack", "name": "EL", "nodes": ["a", "gnd"],
                    "cells_in_series": 200, "electrode_area_m2": 2.5, "temperature_c": 40.0,
                    "reversible_voltage_v": 1.18, "reversible_voltage_slope_v_per_c": -8.5e-4,
                    "ohmic_coefficients": [2.18e-4, -4.25e-7],
                    "overvoltage_coefficients": [0.11793, 0.0, 0.0],
                    "current_density_coefficients": [-0.14529, 11.794, 395.68],
                    "temperature_signal": signal, "minimum_temperature_c": 20.0,
                    "maximum_temperature_c": 95.0}],
            "controls": [
                {"type": "ramp", "name": "T", "slope_per_s": 100.0, "initial": 40.0},
                {"type": "sampler", "name": "TS", "input": "T", "period_s": 0.01, "initial_output": 40.0}],
            "outputs": [{"type": "branch_current", "component": "EL"}]})
    };
    let coil = json!({"type": "inductor", "name": "L", "nodes": ["dc", "a"], "inductance_h": 1e-3});
    let (path, message) = of(&stack("T", "trapezoidal", coil.clone())).expect("W279");
    assert!(path.starts_with("EL"), "{path}");
    assert!(message.contains("in 100 % of the steps, "), "{message}");
    assert_eq!(of(&stack("T", "2s-dirk", coil.clone())), None);
    assert_eq!(of(&stack("TS", "trapezoidal", coil)), None);
    // With resistances alone nothing is integrated, and the rule does not matter.
    let wire =
        json!({"type": "resistor", "name": "W", "nodes": ["dc", "a"], "resistance_ohm": 1e-3});
    assert_eq!(of(&stack("T", "trapezoidal", wire)), None);
}
