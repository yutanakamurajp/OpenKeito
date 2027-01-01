//! Switching commands within 5 % of a step after an instant, in circuits whose
//! matrix is poorly conditioned (a contact of 1 uohm in front of 10 pF): such a
//! command acts at its own time, once (#352, #353, #329). The expected values are
//! those of the circuit with ideal contacts.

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

/// A switch that closes and opens at the given times in steps.
fn switch(name: &str, a: &str, b: &str, close: f64, open: f64) -> Value {
    json!({"type": "switch", "name": name, "nodes": [a, b], "close_time_s": close * H,
        "open_time_s": open * H, "open_at_current_zero": false})
}

fn model(method: &str, mut components: Vec<Value>, controls: Value, divided: bool) -> Value {
    components.push(
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
        "waveform": {"type": "dc", "value": 100.0}}),
    );
    components.push(resistor("RS", "s", "a", 10.0));
    if divided {
        // A circuit of its own behind a line: the run has more than one part.
        components.push(
            json!({"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"],
            "waveform": {"type": "dc", "value": 1.0}}),
        );
        components.push(
            json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]],
            "length_km": 60.0, "per_km": {"type": "matrix",
                "resistance_ohm_per_km": [[0.0]], "inductance_h_per_km": [[1e-3]],
                "capacitance_f_per_km": [[1e-8]]}}),
        );
        components.push(resistor("RX", "x2", "gnd", 300.0));
    }
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 20.0 * H, "method": method,
            "switching": "interpolated", "partitioning": "every_line"},
        "components": components, "controls": controls,
        "outputs": [{"type": "node_voltage", "node": "c"}]})
}

/// A gate that is on for `width` steps about step `mid`, as control blocks.
fn gate(name: &str, mid: f64, width: f64) -> [Value; 3] {
    let f = 1.0 / (80.0 * H);
    let (t, l) = (format!("t{name}"), format!("l{name}"));
    [
        json!({"type": "triangle_wave", "name": t, "frequency_hz": f, "minimum": 0.0,
            "maximum": 1.0, "phase_deg": 180.0 - 360.0 * f * mid * H}),
        json!({"type": "constant", "name": l, "value": 1.0 - f * width * H}),
        json!({"type": "comparator", "name": name, "inputs": [t, l]}),
    ]
}

/// 10 pF behind 1 uohm and the switch S: 100 V as soon as S has closed.
fn contact(s: Value) -> Vec<Value> {
    vec![
        resistor("RA", "a", "gnd", 1e12),
        s,
        resistor("R", "b", "c", 1e-6),
        capacitor("C", "c", 1e-11),
    ]
}

/// The run part by part, the same in 1, 2 and 4 threads.
fn in_parts(model: &Value) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
    let run = |threads: usize| {
        let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
        sim.use_threads(threads);
        run_sim(sim, H)
    };
    let one = run(1);
    assert!(one.stats.parts > 1);
    for threads in [2, 4] {
        assert_eq!(run(threads).rows, one.rows, "{threads} threads");
    }
    one
}

/// The events of `name` as (time in steps, kind).
fn events(run: &Run, name: &str) -> Vec<(f64, String)> {
    let of = run.stats.events.iter().filter(|e| e.component == name);
    of.map(|e| {
        (
            (e.time_s / H * 1e4).round() / 1e4,
            format!("{:?}", e.action),
        )
    })
    .collect()
}

/// The runs of a circuit: over the whole circuit, in parts, and in parts with
/// the steps that have actions solved over the whole circuit.
fn runs(build: impl Fn(bool) -> Value) -> Vec<Run> {
    vec![
        run_model(&build(false)),
        in_parts(&build(true)),
        run_whole_switching(&build(true)),
    ]
}

#[test]
fn a_command_just_after_t_0_acts_at_its_time() {
    // The condition of the matrix is not known at t = 0: the command was
    // passed over and waited for the next instant, or for ever (#352).
    for method in METHODS {
        for (close, open) in [(0.02, 0.5), (0.02, 3.5), (1e-4, 0.5), (0.049, 0.5)] {
            for run in runs(|divided| {
                let s = switch("S", "a", "b", close, open);
                model(method, contact(s), json!([]), divided)
            }) {
                let what = format!("{method}, {close} to {open}, {} parts", run.stats.parts);
                let e = events(&run, "S");
                assert_eq!(e.len(), 2, "{what}: {e:?}");
                assert_eq!((e[0].0, e[1].0), (close, open), "{what}");
                assert!((run.rows[1][0] - 100.0).abs() < 1.0, "{what}");
                assert!((run.rows[20][0] - 100.0).abs() < 1.0, "{what}");
            }
        }
    }
}

#[test]
fn a_command_after_an_action_that_worsens_the_matrix_is_not_passed_over() {
    // S1 joins two nodes that little holds (1 pF each) at step 5. The matrix
    // that settles the diode is the first with that condition, between the
    // instant and the part that starts there. S2 closes 0.02 step later and
    // opens at 5.5.
    for method in METHODS {
        for run in runs(|divided| {
            let mut s1 = switch("S1", "b", "b2", 5.0, 100.0);
            s1["on_resistance_ohm"] = json!(1e-6);
            let components = vec![
                json!({"type": "diode", "name": "D", "nodes": ["a", "p"]}),
                resistor("RP", "p", "gnd", 100.0),
                resistor("RA", "a", "b", 1e9),
                capacitor("CB", "b", 1e-12),
                s1,
                capacitor("CB2", "b2", 1e-12),
                switch("S2", "a", "d", 5.02, 5.5),
                resistor("RD", "d", "c", 1.0),
                capacitor("C", "c", 1e-10),
            ];
            model(method, components, json!([]), divided)
        }) {
            let what = format!("{method}, {} parts", run.stats.parts);
            let e = events(&run, "S2");
            assert_eq!(e.len(), 2, "{what}: {e:?}");
            assert_eq!((e[0].0, e[1].0), (5.02, 5.5), "{what}");
            // 100 V behind 10 ohm and 100 ohm in parallel.
            let v = run.rows[20][0];
            assert!((v - 1000.0 / 11.0).abs() < 1.0, "{what}: {v}");
        }
    }
}

#[test]
fn a_short_gate_pulse_switches_twice_and_no_more() {
    // The end of the pulse was moved to its start, where the search then found
    // the pulse again, up to the limit of instants (#353); T, commanded in the
    // same step, waited for the grid point. The last pulse is shorter than any
    // part of a step: its two ends are one instant.
    for method in METHODS {
        for width in [0.005, 0.02, 0.04, 4e-7] {
            for run in runs(|divided| {
                let mut c = contact(json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                    "command": "g", "open_at_current_zero": false}));
                c.push(switch("T", "a", "d", 6.7, 9.3));
                c.push(resistor("RD", "d", "e", 10.0));
                c.push(capacitor("CD", "e", 1e-6));
                let controls = json!(gate("g", 6.51, width).to_vec());
                let mut m = model(method, c, controls, divided);
                m["outputs"] = json!([{"type": "node_voltage", "node": "e"}]);
                m
            }) {
                let what = format!("{method}, {width}, {} parts", run.stats.parts);
                let (s, t) = (events(&run, "S"), events(&run, "T"));
                assert_eq!(s.len(), 2, "{what}: {s:?}");
                for (e, at) in s.iter().zip([6.51 - 0.5 * width, 6.51 + 0.5 * width]) {
                    assert!((e.0 - at).abs() < 1.1e-4, "{what}: {s:?}");
                }
                assert_eq!((t[0].0, t[1].0), (6.7, 9.3), "{what}");
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
                let v = run.rows[20][0];
                let exact = 100.0 * (1.0 - (-2.6 * H / 20e-6_f64).exp());
                assert!((v - exact).abs() < 0.5, "{what}: {v} for {exact}");
            }
        }
    }
}

#[test]
fn a_pulse_that_was_taken_is_not_found_again_on_the_way_to_the_next_one() {
    // Two pulses within one shortest part, of two switches: halving the time
    // up to the second passes through the first. With a voltage of one part
    // that a source of the other follows, the parts share the controls.
    for method in METHODS {
        for shared in [false, true] {
            for run in runs(|divided| {
                let mut c = contact(json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                    "command": "g", "open_at_current_zero": false}));
                c.push(json!({"type": "switch", "name": "S2", "nodes": ["a", "d"],
                    "command": "g2", "open_at_current_zero": false}));
                c.push(resistor("RD", "d", "gnd", 10.0));
                let mut controls = gate("g", 6.51, 0.02).to_vec();
                controls.extend(gate("g2", 6.525, 0.004));
                if divided && shared {
                    controls.push(json!({"type": "measurement", "name": "v",
                        "quantity": {"type": "node_voltage", "node": "c"}}));
                    c.push(json!({"type": "controlled_voltage_source", "name": "EY",
                        "nodes": ["y", "gnd"], "signal": "v"}));
                    c.push(resistor("RY", "y", "x2", 300.0));
                }
                model(method, c, json!(controls), divided)
            }) {
                let what = format!("{method}, {} parts, shared {shared}", run.stats.parts);
                for name in ["S", "S2"] {
                    let e = events(&run, name);
                    assert_eq!(e.len(), 2, "{what}: {name} {e:?}");
                }
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
            }
        }
    }
}

#[test]
fn a_pulse_and_a_time_within_one_shortest_part_are_each_taken_once() {
    // S follows a pulse from 6.5 to 6.52 and T closes at 6.51 or 6.53: the
    // instant of the one must not make the other forgotten, nor bring the
    // pulse back.
    for method in METHODS {
        for close in [6.505, 6.51, 6.53] {
            for run in runs(|divided| {
                let mut c = contact(json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                    "command": "g", "open_at_current_zero": false}));
                c.push(switch("T", "a", "d", close, 9.3));
                c.push(resistor("RD", "d", "e", 10.0));
                c.push(capacitor("CD", "e", 1e-6));
                let controls = json!(gate("g", 6.51, 0.02).to_vec());
                let mut m = model(method, c, controls, divided);
                m["outputs"] = json!([{"type": "node_voltage", "node": "e"}]);
                m
            }) {
                let what = format!("{method}, {close}, {} parts", run.stats.parts);
                let (s, t) = (events(&run, "S"), events(&run, "T"));
                assert_eq!((s.len(), t.len()), (2, 2), "{what}: {s:?} {t:?}");
                assert!(s.iter().chain(&t[..1]).all(|e| (e.0 - 6.5).abs() < 0.05));
                assert_eq!(t[1].0, 9.3, "{what}");
                assert_eq!(run.stats.instant_limit_steps, 0, "{what}");
                let v = run.rows[20][0];
                let exact = 100.0 * (1.0 - (-(9.3 - close) * H / 20e-6_f64).exp());
                assert!((v - exact).abs() < 0.8, "{what}: {v} for {exact}");
            }
        }
    }
}

/// 100 V of a period of 30 steps, which crosses zero at step 10.83, onto
/// resistances through the switch S; beside them two nodes that little holds,
/// which J joins at step `joined` or, without it, from the start.
fn alternating(method: &str, s: Value, joined: Option<f64>, divided: bool) -> Value {
    let mut s = s;
    s["type"] = json!("switch");
    s["name"] = json!("S");
    s["nodes"] = json!(["a", "d"]);
    let mut j = json!({"type": "switch", "name": "J", "nodes": ["b", "b2"],
        "on_resistance_ohm": 1e-6, "open_at_current_zero": false});
    match joined {
        Some(t) => j["close_time_s"] = json!(t * H),
        None => j["initially_closed"] = json!(true),
    }
    let components = vec![
        resistor("RL", "a", "gnd", 1e4),
        s,
        resistor("RD", "d", "c", 1.0),
        resistor("RE", "c", "gnd", 20.0),
        json!({"type": "diode", "name": "D", "nodes": ["a", "p"]}),
        resistor("RP", "p", "gnd", 300.0),
        resistor("RA", "a", "b", 1e9),
        capacitor("CB", "b", 1e-12),
        j,
        capacitor("CB2", "b2", 1e-12),
    ];
    let mut m = model(method, components, json!([]), divided);
    let c = m["components"].as_array_mut().unwrap();
    let e = c.iter_mut().find(|c| c["name"] == "E").unwrap();
    e["waveform"] = json!({"type": "sine", "amplitude": 100.0, "frequency_hz": 1.0 / (30.0 * H),
        "phase_deg": 50.0});
    m
}

const ZERO: f64 = 10.0 + 5.0 / 6.0;

/// The one event of S after `skipped` others lies at the zero.
fn acts_at_the_zero(run: &Run, skipped: usize, what: &str) {
    let e = events(run, "S");
    assert_eq!(e.len(), skipped + 1, "{what}: {e:?}");
    assert!((e[skipped].0 - ZERO).abs() < 0.05, "{what}: {e:?}");
}

#[test]
fn an_opening_just_after_t_0_waits_for_the_current_zero() {
    // At t = 0 no step has ended: the current the contact keeps is no zero.
    for method in METHODS {
        for (open, joined) in [(0.02, None), (0.0005, None), (5.02, Some(5.0))] {
            for run in runs(|divided| {
                let s = json!({"initially_closed": true, "open_time_s": open * H});
                alternating(method, s, joined, divided)
            }) {
                acts_at_the_zero(&run, 0, &format!("{method}, {open}"));
                let m = run.stats.moved_instants.as_ref();
                assert!(m.is_none(), "{method}, {open}: {m:?}");
            }
        }
    }
}

#[test]
fn a_closing_just_after_an_instant_waits_for_the_voltage_zero() {
    for method in METHODS {
        for (close, joined) in [(0.02, None), (0.0005, None), (5.02, Some(5.0))] {
            for run in runs(|divided| {
                let s = json!({"close_at_voltage_zero": true, "close_time_s": close * H});
                alternating(method, s, joined, divided)
            }) {
                acts_at_the_zero(&run, 0, &format!("{method}, {close}"));
                let m = run.stats.moved_instants.as_ref();
                assert!(m.is_none(), "{method}, {close}: {m:?}");
            }
        }
    }
}

#[test]
fn a_contact_that_has_just_moved_waits_for_the_next_zero() {
    // S closes at step 5, where the matrix gets worse, and is told to open
    // just after it: it has carried little current yet, and its state goes on.
    for method in METHODS {
        for open in [5.02, 5.0005] {
            for run in runs(|divided| {
                let s = json!({"close_time_s": 5.0 * H, "open_time_s": open * H});
                alternating(method, s, Some(5.0), divided)
            }) {
                let what = format!("{method}, {open}, {} parts", run.stats.parts);
                acts_at_the_zero(&run, 1, &what);
                assert_eq!(events(&run, "S")[0].0, 5.0, "{what}");
                let m = run.stats.moved_instants.as_ref();
                assert_eq!(m.map_or(0, |m| m.vanished), 0, "{what}: {m:?}");
            }
            // The other way round: opened at 5, told to close at a zero of
            // the voltage.
            for run in runs(|divided| {
                let s = json!({"initially_closed": true, "open_time_s": 5.0 * H,
                    "open_at_current_zero": false, "close_at_voltage_zero": true,
                    "close_time_s": open * H});
                alternating(method, s, Some(5.0), divided)
            }) {
                acts_at_the_zero(&run, 1, &format!("{method}, closing {open}"));
            }
        }
    }
}

#[test]
fn a_gate_that_opens_a_contact_just_closed_waits_for_the_current_zero() {
    // The same with a signal: on for 0.02 or 0.0005 of a step just after
    // step 5, where the matrix gets worse, or after t = 0.
    for method in METHODS {
        for (width, from) in [(0.02, 5.0), (0.0005, 5.0), (0.02, 0.0), (0.0005, 0.0)] {
            for run in runs(|divided| {
                let s = json!({"command": "g"});
                let joined = (from > 0.0).then_some(from);
                let mut m = alternating(method, s, joined, divided);
                m["controls"] = json!(gate("g", from + 0.6 * width, width).to_vec());
                m
            }) {
                let what = format!("{method}, {width}, {from}, {} parts", run.stats.parts);
                acts_at_the_zero(&run, 1, &what);
                let m = run.stats.moved_instants.as_ref();
                assert_eq!(m.map_or(0, |m| m.vanished), 0, "{what}: {m:?}");
            }
        }
    }
}

#[test]
fn a_command_at_t_0_itself_acts_as_before() {
    // A contact of a run from rest is judged by the 0 it starts from. A
    // signal is read after the first solution of t = 0+, which only the
    // trapezoidal rule hands to the contact: it then waits for the zero.
    for method in METHODS {
        for (closed, by_time, by_signal) in [
            (
                true,
                json!({"open_time_s": 0.0}),
                json!({"open_at_current_zero": true}),
            ),
            (
                false,
                json!({"close_time_s": 0.0, "close_at_voltage_zero": true}),
                json!({"close_at_voltage_zero": true}),
            ),
        ] {
            for run in runs(|divided| {
                let mut s = by_time.clone();
                s["initially_closed"] = json!(closed);
                alternating(method, s, None, divided)
            }) {
                let e = events(&run, "S");
                assert!(e.len() == 1 && e[0].0 == 0.0, "{method}, {closed}: {e:?}");
            }
            for run in runs(|divided| {
                let mut s = by_signal.clone();
                s["initially_closed"] = json!(closed);
                s["command"] = json!("g");
                let mut m = alternating(method, s, None, divided);
                m["controls"] = json!([{"type": "constant", "name": "g",
                    "value": if closed { 0.0 } else { 1.0 }}]);
                m
            }) {
                let what = format!("{method}, signal, {closed}");
                if method == "trapezoidal" {
                    acts_at_the_zero(&run, 0, &what);
                } else {
                    let e = events(&run, "S");
                    assert!(e.len() == 1 && e[0].0 == 0.0, "{what}: {e:?}");
                }
            }
        }
    }
}

#[test]
fn a_pulse_at_an_action_that_worsens_the_matrix_is_not_lost() {
    // S2 closes at step 5, where S1 worsens the matrix, and opens at 5.0005: both
    // were taken at one instant, and the capacitor stayed at 0 V. The same at
    // t = 0, where S1 is closed. The voltage is that with 1 ohm for S1.
    for method in METHODS {
        // The gate is on from just after step 5, or from just before it (and
        // is read at the grid point).
        for (from, gate_on) in [
            (5.0, None),
            (0.0, None),
            (5.0, Some(5e-7)),
            (5.0, Some(-5e-7)),
        ] {
            let build = |divided: bool, contact: f64| {
                let mut s1 = switch("S1", "b", "b2", from, 100.0);
                s1["on_resistance_ohm"] = json!(contact);
                let mut s2 = switch("S2", "a", "d", from, from + 0.0005);
                let mut controls = json!([]);
                if let Some(on) = gate_on {
                    s2 = json!({"type": "switch", "name": "S2", "nodes": ["a", "d"],
                        "command": "g", "open_at_current_zero": false});
                    controls = json!(gate("g", 5.00025 + on / 2.0, 0.0005 - on).to_vec());
                }
                let components = vec![
                    json!({"type": "diode", "name": "D", "nodes": ["a", "p"]}),
                    resistor("RP", "p", "gnd", 100.0),
                    resistor("RA", "a", "b", 1e9),
                    capacitor("CB", "b", 1e-12),
                    s1,
                    capacitor("CB2", "b2", 1e-12),
                    s2,
                    resistor("RD", "d", "c", 1.0),
                    capacitor("C", "c", 1e-9),
                ];
                model(method, components, controls, divided)
            };
            let ordinary = run_model(&build(false, 1.0)).rows[20][0];
            // 5 ns onto 1 nF behind 10.1 ohm: 35 V, in few stages.
            assert!((30.0..45.0).contains(&ordinary), "{ordinary}");
            for run in runs(|divided| build(divided, 1e-6)) {
                let what = format!("{method}, {from}, {gate_on:?}, {} parts", run.stats.parts);
                let e = events(&run, "S2");
                assert!(e.len() == 2 && e[0].0 < e[1].0, "{what}: {e:?}");
                assert!((e[1].0 - from - 0.0005).abs() < 1.1e-4, "{what}: {e:?}");
                let v = run.rows[20][0];
                assert!((v - ordinary).abs() < 1.0, "{what}: {v} for {ordinary}");
                assert!(run.stats.moved_instants.is_none(), "{what}");
            }
        }
    }
}
