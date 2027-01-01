//! Switching commands within the shortest part of a step that an ill-conditioned
//! matrix allows: they act at their own times all the same, once (#329, #352, #353,
//! ADR 0034). `moved_instants.rs` and `commands_near_instants.rs` ask this with
//! 1 uohm in front of 10 pF. The balance of the charge now solves that pair well
//! (#310, ADR 0054), and the shortest part is short there. Here a resistance holds
//! the pair and a source takes its current back: nothing changes in the circuit, but
//! the pair does not float, and the matrix stays as poor as it was.
//!
//! The expected values are those of the circuit with an ideal contact.

mod common;

use common::{run_model, run_sim, run_whole_switching, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

const H: f64 = 1e-5;
const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

fn capacitor(name: &str, a: &str, c: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, "gnd"], "capacitance_f": c})
}

/// A switch from a to `b` with `how` it is told.
fn switch(name: &str, b: &str, how: Value) -> Value {
    let mut s =
        json!({"type": "switch", "name": name, "nodes": ["a", b], "open_at_current_zero": false});
    for (k, v) in how.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

/// Closed between two times in steps.
fn between(close: f64, open: f64) -> Value {
    json!({"close_time_s": close * H, "open_time_s": open * H})
}

/// A gate that is on for `width` steps about step `mid`, as control blocks.
fn gate(name: &str, mid: f64, width: f64) -> Vec<Value> {
    let f = 1.0 / (80.0 * H);
    let (t, l) = (format!("t{name}"), format!("l{name}"));
    vec![
        json!({"type": "triangle_wave", "name": t, "frequency_hz": f, "minimum": 0.0,
            "maximum": 1.0, "phase_deg": 180.0 - 360.0 * f * mid * H}),
        json!({"type": "constant", "name": l, "value": 1.0 - f * width * H}),
        json!({"type": "comparator", "name": name, "inputs": [t, l]}),
    ]
}

/// 100 V behind 10 ohm at a, 1 uohm from b to 10 pF at c, held and let go; with the
/// switches in `rest`.
fn model(method: &str, rest: Vec<Value>, controls: Vec<Value>, output: &str) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 100.0}}),
        resistor("RS", "s", "a", 10.0),
        resistor("RA", "a", "gnd", 1e12),
        resistor("R", "b", "c", 1e-6),
        capacitor("C", "c", 1e-11),
        resistor("RB", "c", "gnd", 5e4),
        json!({"type": "vccs", "name": "GB", "control": ["c", "gnd"], "output": ["c", "gnd"],
            "transconductance_s": -2e-5}),
    ];
    components.extend(rest);
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 20.0 * H, "method": method,
            "switching": "interpolated", "partitioning": "every_line"},
        "components": components, "controls": controls,
        "outputs": [{"type": "node_voltage", "node": output}]})
}

/// Behind a line, so that the run has two parts.
fn divided(mut m: Value) -> Value {
    m["components"].as_array_mut().unwrap().extend([
        json!({"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"],
            "waveform": {"type": "dc", "value": 1.0}}),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        resistor("RX", "x2", "gnd", 300.0),
    ]);
    m
}

/// Over the whole circuit, in parts, and in parts with the steps that have actions
/// solved over the whole circuit; the shortest part is 5 % of a step in all.
fn runs(m: Value) -> Vec<Run> {
    let d = divided(m.clone());
    let runs = vec![run_model(&m), run_model(&d), run_whole_switching(&d)];
    for run in &runs {
        let condition = run.stats.max_condition_estimate;
        assert!(condition > 1e10, "the matrix is good: {condition:e}");
    }
    runs
}

/// The times of the events of `name`, in steps.
fn times(run: &Run, name: &str) -> Vec<f64> {
    let own = run.stats.events.iter().filter(|e| e.component == name);
    own.map(|e| e.time_s / H).collect()
}

fn at(times: &[f64], expected: &[f64]) -> bool {
    times.len() == expected.len() && (times.iter().zip(expected)).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn a_switching_across_a_grid_point_does_not_vanish() {
    for method in METHODS {
        let s = switch("S", "b", between(5.97, 6.03));
        for run in runs(model(method, vec![s], vec![], "c")) {
            assert!(at(&times(&run, "S"), &[5.97, 6.03]), "{method}");
            let v = run.rows.last().unwrap()[0];
            assert!((v - 100.0).abs() < 0.3, "{method}: {v} V");
        }
    }
}

#[test]
fn a_time_just_after_the_start_acts_at_its_time() {
    for method in METHODS {
        for close in [0.02, 1e-3] {
            let s = switch("S", "b", between(close, 10.0));
            for run in runs(model(method, vec![s], vec![], "c")) {
                assert!(at(&times(&run, "S"), &[close, 10.0]), "{method}, {close}");
                let v = run.rows[1][0];
                assert!((v - 100.0).abs() < 1.0, "{method}, {close}: {v} V");
            }
        }
    }
}

#[test]
fn a_pulse_keeps_a_waiting_contact_closed() {
    // Told to open at 2 steps, S waits for a zero of its current. The only one comes at
    // 5.98, while a pulse from 5.97 to 5.99 tells it to stay closed.
    let how = json!({"command": "g2", "initially_closed": true, "open_at_current_zero": true});
    let rest = vec![
        switch("S", "q", how),
        resistor("RQ", "q", "gnd", 10.0),
        switch("K", "b", json!({"close_time_s": 1.0})),
    ];
    let mut controls = gate("g", 5.98, 0.02);
    controls.push(
        json!({"type": "step", "name": "on", "time_s": 2.0 * H, "before": 1.0, "after": 0.0}),
    );
    controls.push(json!({"type": "sum", "name": "g2", "inputs": ["g", "on"], "signs": [1.0, 1.0]}));
    let mut m = model("2s-dirk", rest, controls, "q");
    m["components"][0]["waveform"] = json!({"type": "table",
        "times_s": [0.0, 5.0 * H, 6.96 * H], "values": [100.0, 100.0, -100.0]});
    for run in runs(m) {
        assert!(times(&run, "S").is_empty());
        let v = run.rows.last().unwrap()[0];
        assert!((v + 50.0).abs() < 1e-3, "{v} V");
    }
}

#[test]
fn a_gate_is_found_again_after_a_zero_crossing() {
    // In the step before the gate closes S, the current of a diode crosses zero, and
    // the search for the gate begins again.
    for method in METHODS {
        for shift in [0.021, 0.034, 0.046] {
            let zero = 5.4 * H;
            let rest = vec![
                switch("S", "b", json!({"command": "g"})),
                json!({"type": "voltage_source", "name": "ED", "nodes": ["d", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 5e3,
                        "phase_deg": -360.0 * 5e3 * zero}}),
                json!({"type": "diode", "name": "D", "nodes": ["d", "e"]}),
                resistor("RD", "e", "gnd", 10.0),
            ];
            let g = gate("g", 6.0 - shift + 1.75, 3.5);
            for run in runs(model(method, rest, g, "c")) {
                let crossed = |t: &f64| *t > 5.0 && *t < 5.9;
                assert!(times(&run, "D").iter().any(crossed));
                let e = times(&run, "S");
                assert!(at(&e, &[6.0 - shift, 9.5 - shift]), "{method}: {e:?}");
            }
        }
    }
}

/// T with 1 uF behind 10 ohm, and 100 V from there on: the charge at the end tells
/// when it was closed.
fn charging(close: f64) -> Vec<Value> {
    vec![
        switch("T", "d", between(close, 9.3)),
        resistor("RD", "d", "e", 10.0),
        capacitor("CD", "e", 1e-6),
    ]
}

fn charge(steps: f64) -> f64 {
    100.0 * (1.0 - (-steps * H / 20e-6).exp())
}

#[test]
fn a_short_gate_pulse_switches_twice_and_no_more() {
    for method in METHODS {
        for width in [0.005, 0.02, 0.04] {
            let mut rest = charging(6.7);
            rest.push(switch("S", "b", json!({"command": "g"})));
            for run in runs(model(method, rest, gate("g", 6.51, width), "e")) {
                let what = format!("{method}, {width}");
                let s = times(&run, "S");
                let expected = [6.51 - 0.5 * width, 6.51 + 0.5 * width];
                assert!(at(&s, &expected), "{what}: {s:?}");
                assert!(at(&times(&run, "T"), &[6.7, 9.3]), "{what}");
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
                let v = run.rows.last().unwrap()[0];
                assert!((v - charge(2.6)).abs() < 0.5, "{what}: {v} V");
            }
        }
    }
}

#[test]
fn a_pulse_and_a_time_close_to_it_are_each_taken_once() {
    for method in METHODS {
        for close in [6.505, 6.515, 6.53] {
            let mut rest = charging(close);
            rest.push(switch("S", "b", json!({"command": "g"})));
            for run in runs(model(method, rest, gate("g", 6.51, 0.02), "e")) {
                let what = format!("{method}, {close}");
                let (s, t) = (times(&run, "S"), times(&run, "T"));
                assert!(at(&s, &[6.5, 6.52]), "{what}: {s:?}");
                assert!(at(&t, &[close, 9.3]), "{what}: {t:?}");
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
                let v = run.rows.last().unwrap()[0];
                assert!((v - charge(9.3 - close)).abs() < 0.8, "{what}: {v} V");
            }
        }
    }
}

#[test]
fn two_pulses_within_the_shortest_part_are_each_taken_once() {
    // The search for the second passes through the first.
    for method in METHODS {
        let rest = vec![
            switch("S", "b", json!({"command": "g"})),
            switch("S2", "d", json!({"command": "g2"})),
            resistor("RD", "d", "gnd", 10.0),
        ];
        let controls = [gate("g", 6.51, 0.02), gate("g2", 6.525, 0.004)].concat();
        for run in runs(model(method, rest, controls, "c")) {
            let (s, s2) = (times(&run, "S"), times(&run, "S2"));
            assert!(at(&s, &[6.5, 6.52]), "{method}: {s:?}");
            assert!(at(&s2, &[6.523, 6.527]), "{method}: {s2:?}");
            assert_eq!(run.stats.instant_limit_steps, 0, "{method}");
        }
    }
}

#[test]
fn parts_that_share_the_controls_take_a_pulse_once_on_any_number_of_threads() {
    // A source beyond the line follows the voltage of c: neither part can take the
    // pulses by itself. The third pulse is shorter than any part of a step, and its
    // two ends are one instant.
    for method in METHODS {
        for (width, mid2, width2) in [
            (0.02, 6.525, 0.004),
            (0.04, 6.6, 0.02),
            (4e-7, 6.525, 0.004),
        ] {
            let mut m = divided(model(
                method,
                vec![
                    switch("S", "b", json!({"command": "g"})),
                    switch("S2", "d", json!({"command": "g2"})),
                    resistor("RD", "d", "gnd", 10.0),
                    json!({"type": "controlled_voltage_source", "name": "EY",
                        "nodes": ["y", "gnd"], "signal": "v"}),
                    resistor("RY", "y", "x2", 300.0),
                ],
                [gate("g", 6.51, width), gate("g2", mid2, width2)].concat(),
                "c",
            ));
            m["controls"]
                .as_array_mut()
                .unwrap()
                .push(json!({"type": "measurement",
                "name": "v", "quantity": {"type": "node_voltage", "node": "c"}}));
            let loaded = openkeito_model::load_str(&m.to_string()).expect("model is valid");
            let mut first = None;
            for threads in [1, 2, 4] {
                let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
                sim.use_threads(threads);
                let run = run_sim(sim, H);
                let what = format!("{method}, {width}, {threads} threads");
                assert!(run.stats.parts > 1, "{what}");
                assert!(run.stats.max_condition_estimate > 1e10, "{what}");
                let (s, s2) = (times(&run, "S"), times(&run, "S2"));
                assert!(
                    at(&s, &[6.51 - 0.5 * width, 6.51 + 0.5 * width]),
                    "{what}: {s:?}"
                );
                assert!(
                    at(&s2, &[mid2 - 0.5 * width2, mid2 + 0.5 * width2]),
                    "{what}: {s2:?}"
                );
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
                let rows = run.rows;
                assert_eq!(&rows, first.get_or_insert_with(|| rows.clone()), "{what}");
            }
        }
    }
}
