//! The trapezoidal rule after an action within a step (#363): a branch whose time
//! constant is far shorter than the step must not go on alternating. The
//! expected values are closed forms.

mod common;

use common::{run_model, run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

fn model(h: f64, end: f64, switching: &str, components: Value, controls: Value) -> Value {
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": "trapezoidal",
            "switching": switching},
        "components": components, "controls": controls,
        "outputs": [{"type": "branch_current", "component": "RS"}]})
}

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

/// `m` with a circuit of its own that a line divides: every part then takes
/// its steps on its own, also the one with the branch of the test.
fn divided(mut m: Value) -> Value {
    let beside = json!([
        {"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
            "waveform": {"type": "dc", "value": 1.0}},
        resistor("R8", "s9", "p9", 200.0), resistor("R9", "q9", "gnd", 200.0),
        {"type": "bergeron_line", "name": "L9", "nodes": [["p9"], ["q9"]], "length_km": 23.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[200.0 / 2.5e5]],
                "capacitance_f_per_km": [[1.0 / (200.0 * 2.5e5)]]}}]);
    let components = m["components"].as_array_mut().unwrap();
    components.extend(beside.as_array().unwrap().iter().cloned());
    m["simulation"]["partitioning"] = json!("every_line");
    m
}

/// The model solved whole and in parts.
fn whole_and_divided(m: &Value) -> [Run; 2] {
    let parts = run_model(&divided(m.clone()));
    assert!(parts.stats.parts > 1);
    [run_model(m), parts]
}

/// 40 V over 10.001 ohm.
const SETTLED: f64 = 40.0 / 10.001;

fn current(r: &Run) -> Vec<f64> {
    let k = r.col("I(RS)");
    r.rows.iter().map(|row| row[k]).collect()
}

#[test]
fn the_current_settles_after_a_switch_that_closes_within_a_step() {
    // The rest of the step is 0.999 to 0.001 of it. The half steps over a rest
    // much shorter than the time constant leave the capacitor half charged:
    // here 0.4 us, 1/25 of the step.
    for (c, rest) in [
        (4e-4, 0.999),
        (4e-4, 0.3),
        (4e-4, 0.04),
        (4e-4, 0.01),
        (4e-4, 0.001),
    ] {
        let (h, at) = (1e-5, 2e-4 + (1.0 - rest) * 1e-5);
        let circuit = json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
                "waveform": {"type": "dc", "value": 40.0}},
            {"type": "switch", "name": "S1", "nodes": ["s", "a"], "on_resistance_ohm": 1e-6,
                "off_resistance_ohm": 1e9, "close_time_s": at},
            resistor("RS", "a", "k", 1e-3), resistor("R1", "k", "gnd", 10.0),
            {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": c}]);
        for out in whole_and_divided(&model(h, 6e-4, "interpolated", circuit, json!([]))) {
            for (t, i) in out.t.iter().zip(current(&out)) {
                if *t > at + 3.0 * h {
                    // Of the 40 kA at the switching instant, two steps with
                    // the three stages leave 0.011 at most. Before, up to
                    // 15 kA went on.
                    assert!((i - SETTLED).abs() < 450.0, "rest {rest} at {t}: {i}");
                }
            }
        }
    }
}

#[test]
fn a_diode_takes_over_a_coil_whose_switch_opens_just_before_a_grid_point() {
    // A chopper at 100 V: the coil swings with the stray capacitance within a
    // step or two, so the diode is forward in the course of a step and would
    // block again at its end. Without a look at the stages before the last the
    // coil went on without a path and the node rose to 2.9 kV.
    let (h, l, i0) = (1e-5, 4.0948e-4, 8.0);
    for periods in [0.6, 0.83, 1.1, 1.4] {
        for rest in [1.2e-4, 1e-3, 5e-3, 0.03, 0.3] {
            let c = (periods * h / (2.0 * std::f64::consts::PI)).powi(2) / l;
            let at = (10.0 - rest) * h;
            let circuit = json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 100.0}},
                {"type": "controlled_switch", "name": "Q1", "nodes": ["s", "x"], "gate": "g",
                    "on_resistance_ohm": 1e-2, "off_resistance_ohm": 1e6},
                {"type": "diode", "name": "D1", "nodes": ["gnd", "x"],
                    "on_resistance_ohm": 1e-2, "off_resistance_ohm": 1e6},
                {"type": "inductor", "name": "L1", "nodes": ["x", "o"], "inductance_h": l,
                    "initial_current_a": i0},
                {"type": "voltage_source", "name": "E2", "nodes": ["o", "gnd"],
                    "waveform": {"type": "dc", "value": 80.0}},
                resistor("RS", "x", "n", 2.32),
                {"type": "capacitor", "name": "C1", "nodes": ["n", "gnd"], "capacitance_f": c}]);
            let gate = json!([{"type": "step", "name": "g", "time_s": at, "before": 1.0,
                "after": 0.0}]);
            let mut m = model(h, 1.6e-4, "interpolated", circuit, gate);
            m["outputs"] = json!([{"type": "node_voltage", "node": "x"},
                {"type": "branch_current", "component": "L1"}]);
            for out in whole_and_divided(&m) {
                for (t, row) in out.t.iter().zip(&out.rows) {
                    let what = format!("{periods} steps, rest {rest}, at {t}: {row:?}");
                    assert!((-1.0..100.1).contains(&row[0]), "{what}");
                    if *t > at + 2.0 * h {
                        // 20 V drive the coil before, -80 V after. What the
                        // capacitance takes until the diode conducts is less
                        // than its charge at 100 V and half a swing.
                        let peak = i0 + 20.0 / l * at;
                        let exact = peak - 80.0 / l * (t - at);
                        assert!((row[1] - exact).abs() < 0.35, "{what}: {exact}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_loop_that_switches_within_almost_every_step_does_not_grow() {
    // A current control that adds the measured voltage of its bus, and a load
    // there that a carrier of 3.1 steps switches. With the three stages after
    // every action the loop grows without bound, to 1e11 V over this run;
    // under the plain rule and in the exact solution it settles.
    let components = json!([
        {"type": "controlled_voltage_source", "name": "E1", "nodes": ["e", "gnd"],
            "signal": "u"},
        resistor("RS", "e", "m", 0.0925),
        {"type": "inductor", "name": "L1", "nodes": ["m", "b"], "inductance_h": 5.166e-5},
        resistor("RL", "b", "gnd", 24.34),
        {"type": "controlled_switch", "name": "S1", "nodes": ["b", "x"], "gate": "g"},
        resistor("RX", "x", "gnd", 7.786)]);
    let controls = json!([
        {"type": "step", "name": "ref", "time_s": 1e-3, "before": 6.21, "after": 10.52},
        {"type": "measurement", "name": "i",
            "quantity": {"type": "branch_current", "component": "L1"}},
        {"type": "sum", "name": "e", "inputs": ["ref", "i"], "signs": [1.0, -1.0]},
        {"type": "pi", "name": "w", "input": "e", "proportional_gain": 0.1561,
            "integral_gain_per_s": 59.66, "output_min": -300.0, "output_max": 300.0},
        {"type": "measurement", "name": "vb",
            "quantity": {"type": "node_voltage", "node": "b"}},
        {"type": "sum", "name": "u", "inputs": ["w", "vb"], "signs": [1.0, 1.0]},
        {"type": "constant", "name": "duty", "value": 0.5378},
        {"type": "triangle_wave", "name": "carrier", "frequency_hz": 32335.8,
            "phase_deg": 324.7},
        {"type": "comparator", "name": "g", "inputs": ["duty", "carrier"]}]);
    let mut m = model(1e-5, 0.024, "interpolated", components, controls);
    m["simulation"]["initialization"] = json!("none");
    for out in whole_and_divided(&m) {
        assert!(out.stats.instants_within_steps > 1000);
        let largest = current(&out).iter().fold(0.0f64, |a, i| a.max(i.abs()));
        assert!(largest < 100.0, "{largest}");
    }
}

#[test]
fn threads_and_chunks_of_steps_count_the_same_steps_after_an_action() {
    // Several steps are solved per hand-over to the threads while a switch
    // waits for the zero of its current. It opens in the course of such a
    // hand-over, and nothing waits any more: the two steps after it differ
    // from the ordinary ones only by their three stages. The command is moved
    // over the steps, so that the zero falls on every place in a hand-over.
    // Before that, both ends of the line have seen the actions it needs.
    let circuit = |place: usize| {
        let timed = |name: String, a: &str, b: &str, close: f64, open: Option<f64>| {
            let mut c = json!({"type": "switch", "name": name, "nodes": [a, b],
                "close_time_s": close});
            if let Some(t) = open {
                c["open_time_s"] = json!(t);
            }
            c
        };
        let mut components = vec![
            json!({"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 40.0, "frequency_hz": 1e3,
                    "phase_deg": 0.0}}),
            resistor("RS", "a", "k", 1.0),
            json!({"type": "bergeron_line", "name": "LX", "nodes": [["k"], ["m"]],
                "length_km": 20.0, "per_km": {"type": "matrix",
                    "resistance_ohm_per_km": [[0.0]], "inductance_h_per_km": [[1e-3]],
                    "capacitance_f_per_km": [[1e-8]]}}),
            resistor("R2", "m", "gnd", 300.0),
            timed(
                "S1".into(),
                "k",
                "d",
                0.0,
                Some(2.103e-3 + 1e-5 * place as f64),
            ),
            resistor("R1", "d", "gnd", 10.0),
        ];
        for k in 0..12 {
            for (end, shift) in [("k", 0.3e-5), ("m", 0.6e-5)] {
                let (name, node) = (format!("S{end}{k}"), format!("{end}{k}"));
                let close = 1e-4 * f64::from(k + 1) + shift;
                components.push(timed(name, end, &node, close, None));
                components.push(resistor(&format!("R{end}{k}"), &node, "gnd", 1e4));
            }
        }
        let mut m = model(1e-5, 3e-3, "interpolated", json!(components), json!([]));
        m["simulation"]["partitioning"] = json!("every_line");
        m
    };
    for place in 0..12 {
        let loaded = openkeito_model::load_str(&circuit(place).to_string()).expect("valid");
        let threads = |n: usize| {
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(n);
            let r = run_sim(sim, 1e-5);
            let s = &r.stats;
            assert_eq!(s.instants_within_steps, 25);
            let counts = [
                s.steps_solved_by_parts,
                s.steps_with_actions,
                s.factorizations,
                s.solves,
                s.split_steps,
            ];
            (r.rows, counts)
        };
        let one = threads(1);
        assert_eq!(threads(2), one, "command moved by {place} steps");
    }
}

#[test]
fn a_floating_part_settles_after_every_action_just_before_a_grid_point() {
    // Two switches join a capacitor by turns to 400 V and to its other end,
    // every 3 steps, for longer than the three stages follow them. The part
    // reaches gnd only through stray capacitances: with the balance of its charge
    // its condition is small, and so is the shortest part of a step. Without
    // half steps in the step after such a rest, 1.2 times the voltage
    // alternated.
    let (h, e, every, actions) = (1e-5, 400.0, 3, 30);
    let steps = (actions + 1) * every;
    let end = f64::from(steps) * h;
    for (tau, rest) in [(0.02, 0.01), (0.02, 1e-3), (0.01, 2e-4)] {
        let at = |k: i32| (f64::from((k + 1) * every) - rest) * h;
        let gate = |name: &str, first: i32| {
            let times: Vec<f64> = std::iter::once(0.0).chain((0..actions).map(at)).collect();
            let values: Vec<i32> = (0..=actions).map(|k| (k + first) % 2).collect();
            json!({"type": "time_series", "name": name, "times_s": times, "values": values,
                "interpolation": "step"})
        };
        let switch = |name: &str, a: &str, b: &str, gate: &str| {
            json!({"type": "switch", "name": name, "nodes": [a, b], "initially_closed": false,
                "open_at_current_zero": false, "command": gate})
        };
        let components = json!([
            {"type": "voltage_source", "name": "E", "nodes": ["p", "n"],
                "waveform": {"type": "dc", "value": e}},
            switch("SU", "p", "u", "up"), switch("SD", "d", "n", "down"),
            resistor("RU", "u", "a", 1.0), resistor("RD", "a", "d", 1.0),
            resistor("RS", "a", "c", 1e-5),
            {"type": "capacitor", "name": "C", "nodes": ["c", "n"], "capacitance_f": tau * h},
            {"type": "capacitor", "name": "CS", "nodes": ["n", "gnd"], "capacitance_f": 1e-13}]);
        let controls = json!([gate("up", 0), gate("down", 1)]);
        let mut m = model(h, end, "interpolated", components, controls);
        m["outputs"] = json!([{"type": "branch_voltage", "component": "C"}]);
        for (route, out) in whole_and_divided(&m).iter().enumerate() {
            assert!(out.stats.instants_within_steps >= actions as u64);
            // The closed form at the grid points. The row right after an action is left
            // out: two half steps do not follow what has not settled there.
            let (mut v, mut t, mut to) = (0.0, 0.0, 0.0);
            let mut worst = 0.0f64;
            for (k, row) in (0..=steps).zip(&out.rows) {
                let grid = f64::from(k) * h;
                if k > 0 && k % every == 0 && k / every <= actions {
                    let action = at(k / every - 1);
                    v = to + (v - to) * ((t - action) / (tau * h)).exp();
                    (t, to) = (action, e - to);
                } else {
                    let exact = to + (v - to) * ((t - grid) / (tau * h)).exp();
                    worst = worst.max((row[0] - exact).abs() / e);
                }
            }
            println!("{tau} {rest:e} route {route}: {worst:e}");
            assert!(worst < 5e-3, "{tau} {rest:e} route {route}: {worst:e}");
        }
    }
}
