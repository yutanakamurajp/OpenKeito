//! Switching commands in circuits with an ill-conditioned matrix: they act at
//! their own times, and W276 and `moved_instants` tell where a part of a step
//! beside them could not be solved as it is (#329, ADR 0034).
//!
//! The expected times are those of the commands, the expected voltages and zeros
//! those of the circuit with an ordinary contact.

mod common;

use common::{island, run_model, run_sim, run_whole_switching, Run};
use openkeito_core::{MovedInstantsReport, Simulator};
use serde_json::{json, Value};

const H: f64 = 1e-5;

/// The circuit of #329 at node `x.a`: 100 V behind 10 ohm, switch S (closed
/// between the two times) and `r` ohm in series onto 10 pF. The capacitor
/// keeps what a pulse of the switch leaves.
fn pulse(switch: Value, r: f64, method: &str) -> Value {
    let mut s = json!({"type": "switch", "name": "S", "nodes": ["x.a", "b"], "open_at_current_zero": false});
    for (k, v) in switch.as_object().unwrap() {
        s[k] = v.clone();
    }
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"method": method, "time_step_s": H, "end_time_s": 2e-4, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
             "waveform": {"type": "dc", "value": 100.0}},
            {"type": "resistor", "name": "RS", "nodes": ["s", "x.a"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "RL", "nodes": ["x.a", "gnd"], "resistance_ohm": 1e12},
            s,
            {"type": "resistor", "name": "R", "nodes": ["b", "c"], "resistance_ohm": r},
            {"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": 1e-11},
        ],
        "outputs": [{"type": "node_voltage", "node": "c"}],
    })
}

fn at_times(close: f64, open: f64) -> Value {
    json!({"close_time_s": close, "open_time_s": open})
}

/// S follows a gate that is on for `width` seconds about `middle`: a triangle
/// of 5 kHz, whose maximum lies there, against a constant.
fn with_gate(mut model: Value, middle: f64, width: f64) -> Value {
    let f = 5e3;
    model["controls"] = json!([
        {"type": "triangle_wave", "name": "tri", "frequency_hz": f, "minimum": 0.0, "maximum": 1.0,
         "phase_deg": 180.0 - 360.0 * f * middle},
        {"type": "constant", "name": "level", "value": 1.0 - f * width},
        {"type": "comparator", "name": "g", "inputs": ["tri", "level"]},
    ]);
    model
}

fn gated(middle: f64, width: f64) -> Value {
    with_gate(
        pulse(json!({"command": "g"}), 1e-6, "2s-dirk"),
        middle,
        width,
    )
}

fn run(model: &Value) -> Run {
    run_threads(model, 1)
}

fn run_threads(model: &Value, threads: usize) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("a valid model");
    let mut sim = Simulator::from_model(&loaded.model).expect("the circuit builds");
    sim.use_threads(threads);
    run_sim(sim, H)
}

fn w276(out: &Run) -> Vec<String> {
    let warnings = out.stats.warnings.iter().filter(|w| w.code == "W276");
    warnings
        .map(|w| format!("{} | {}", w.path, w.message))
        .collect()
}

fn report(out: &Run) -> &MovedInstantsReport {
    assert_eq!(w276(out).len(), 1, "{:?}", out.stats.warnings);
    out.stats.moved_instants.as_ref().expect("a report")
}

/// `model` with `common::island` on its source: no short part of a step can then
/// be solved as it is.
fn refused(mut model: Value) -> Value {
    let c = model["components"].as_array_mut().unwrap();
    c.extend(island("s", H));
    model
}

/// The times of the events of `name`, in steps.
fn times(out: &Run, name: &str) -> Vec<f64> {
    let own = out.stats.events.iter().filter(|e| e.component == name);
    own.map(|e| e.time_s / H).collect()
}

fn at(times: &[f64], expected: &[f64]) -> bool {
    times.len() == expected.len() && (times.iter().zip(expected)).all(|(a, b)| (a - b).abs() < 1e-5)
}

/// The capacitor behind S holds 100 V at the end (2S-DIRK overshoots by up to
/// 0.2 V in a short part, with an ordinary contact too).
fn charged(out: &Run) -> bool {
    (out.rows.last().unwrap()[0] - 100.0).abs() < 0.3
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * H
}

#[test]
fn a_switching_within_a_twentieth_of_a_step_does_not_vanish() {
    // The runs of the issue: closed from 0.3 us before the grid point 60 us
    // to 0.3 us after it. The capacitor is charged within 1e-5 of a step,
    // whatever the contact.
    for r in [1.0, 1e-4, 1e-6] {
        for method in ["2s-dirk", "trapezoidal"] {
            let out = run(&pulse(at_times(59.7e-6, 60.3e-6), r, method));
            let v = out.rows.last().unwrap()[0];
            let what = format!("{r} ohm, {method}: {v} V, {:?}", out.stats.warnings);
            assert!(at(&times(&out, "S"), &[5.97, 6.03]), "{what}");
            assert!(charged(&out), "{what}");
            assert!(
                w276(&out).is_empty() && out.stats.moved_instants.is_none(),
                "{what}"
            );
        }
    }
}

#[test]
fn a_time_beside_a_part_that_cannot_be_solved_is_reported() {
    // 0.03 and 2e-3 of a step before the grid point, and 5e-4. Where the matrix
    // can be solved there is nothing to report.
    for shift in [0.03, 2e-3, 5e-4] {
        for (island, method) in [
            (false, "trapezoidal"),
            (true, "2s-dirk"),
            (true, "trapezoidal"),
        ] {
            let model = pulse(at_times((6.0 - shift) * H, 1e-4), 1e-6, method);
            let out = run(&if island { refused(model) } else { model });
            let what = format!("{shift}, {island}, {method}");
            assert!(at(&times(&out, "S"), &[6.0 - shift, 10.0]), "{what}");
            assert!(charged(&out), "{what}");
            if !island {
                assert!(w276(&out).is_empty(), "{what}");
                continue;
            }
            // Reported however short the part, and late by its length at most.
            let m = report(&out);
            assert_eq!((m.moved, m.vanished, m.component_count), (1, 0, 1));
            assert_eq!(m.components, ["S"]);
            assert!(m.largest_shift_s > 0.0 && m.largest_shift_s < (shift + 1e-6) * H);
            let text = &w276(&out)[0];
            assert!(text.starts_with("S | ") && !text.contains("on one instant"));
        }
    }
    // Two commands close to one grid point keep their times.
    for (close_at, open_at) in [(5.97, 6.01), (5.99, 6.03), (5.9998, 6.0002)] {
        for island in [false, true] {
            let model = pulse(at_times(close_at * H, open_at * H), 1e-6, "2s-dirk");
            let out = run(&if island { refused(model) } else { model });
            assert!(at(&times(&out, "S"), &[close_at, open_at]));
            assert_eq!(w276(&out).len(), usize::from(island));
            if island {
                // Beside each of the two there is a part that is refused.
                assert_eq!((report(&out).moved, report(&out).vanished), (2, 0));
            } else {
                // As with 1 ohm (the shortest pulse has too few stages for 100 V).
                let ordinary = run(&pulse(at_times(close_at * H, open_at * H), 1.0, "2s-dirk"));
                let v = [&out, &ordinary].map(|out| out.rows.last().unwrap()[0]);
                assert!((v[0] - v[1]).abs() < 1.0, "{close_at} to {open_at}: {v:?}");
            }
        }
    }
    // With "grid", where every instant is at a grid point, no part is short.
    let mut grid = refused(pulse(at_times(59.7e-6, 60.3e-6), 1e-6, "trapezoidal"));
    grid["simulation"]["switching"] = json!("grid");
    assert!(w276(&run(&grid)).is_empty());
}

#[test]
fn a_gate_acts_and_is_reported_like_a_time() {
    // On from 0.03 of a step before the grid point 60 us, and off 1.97 steps
    // later; a pulse that is over before the grid point; a short pulse within a
    // step.
    for (middle, width) in [(6.955, 1.97), (5.98, 0.02), (6.51, 0.02)] {
        let edges = [middle - 0.5 * width, middle + 0.5 * width];
        let model = gated(middle * H, width * H);
        // The same gates in a well-conditioned circuit.
        let mut good = model.clone();
        good["components"][4]["resistance_ohm"] = json!(1.0);
        for model in [&model, &good] {
            let out = run(model);
            assert!(at(&times(&out, "S"), &edges), "{:?}", out.stats.events);
            assert!(charged(&out) && w276(&out).is_empty(), "{middle}, {width}");
        }
        let out = run(&refused(model));
        assert!(at(&times(&out, "S"), &edges), "{:?}", out.stats.events);
        assert!(!out.stats.warnings.iter().any(|w| w.code == "W270"));
        let m = report(&out);
        assert!(m.moved >= 1 && m.vanished == 0, "{m:?}");
        assert_eq!(m.components, ["S"]);
    }
}

fn line(name: &str, from: &str, to: &str) -> Value {
    json!({"type": "bergeron_line", "name": name, "buses": [from, to], "length_km": 20.0,
           "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                      "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}})
}

/// The circuits of S and T at phase a of the two ends of a line.
fn two_parts(first: Value, second: Value) -> Value {
    let mut model = first;
    let mut c = model["components"].as_array().unwrap().clone();
    for e in second["components"].as_array().unwrap() {
        let mut e = e.clone();
        let name = e["name"].as_str().unwrap();
        e["name"] = json!(if name == "S" {
            "T".into()
        } else {
            format!("{name}2")
        });
        for key in ["nodes", "control", "output"] {
            let nodes = e.get_mut(key).and_then(Value::as_array_mut);
            for n in nodes.into_iter().flatten().filter(|n| *n != "gnd") {
                let node = n.as_str().unwrap().replace("x.", "y.");
                *n = json!(if node == "y.a" {
                    node
                } else {
                    format!("{node}2")
                });
            }
        }
        c.push(e);
    }
    // One of each end in turn: the parts put the elements in another order.
    let (ends_x, ends_y) = c.split_at(c.len() / 2);
    let pairs = ends_x.iter().zip(ends_y);
    c = pairs.flat_map(|(x, y)| [x.clone(), y.clone()]).collect();
    c.push(line("L", "x", "y"));
    model["components"] = json!(c);
    model
}

#[test]
fn the_report_does_not_depend_on_the_division_or_the_threads() {
    // The pulse of S ends just before a grid point, or lies within a step.
    for middle in [5.98, 6.51] {
        let gate = refused(gated(middle * H, 0.02 * H));
        let command = refused(pulse(at_times(59.7e-6, 1e-4), 1e-6, "2s-dirk"));
        let mut model = two_parts(gate, command);
        model["simulation"]["partitioning"] = json!("every_line");
        let divided = run(&model);
        assert_eq!(divided.stats.parts, 2);
        assert!(divided.stats.switching_by_parts);
        let right = |out: &Run| {
            at(&times(out, "S"), &[middle - 0.01, middle + 0.01])
                && at(&times(out, "T"), &[5.97, 10.0])
        };
        assert!(right(&divided), "{:?}", divided.stats.events);
        let m = report(&divided).clone();
        assert_eq!((m.vanished, m.component_count), (0, 2));
        assert_eq!(m.components, ["S", "T"]);
        for threads in [2, 4] {
            let out = run_threads(&model, threads);
            assert_eq!(report(&out), &m);
            assert_eq!(w276(&out), w276(&divided));
        }
        model["simulation"]["partitioning"] = json!("off");
        let whole = run(&model);
        assert_eq!(whole.stats.parts, 1);
        // Divided, but with the actions taken over the whole circuit. A command
        // then ends a part of both circuits: more parts are short, beside the
        // same commands.
        model["simulation"]["partitioning"] = json!("every_line");
        let over_all = run_whole_switching(&model);
        assert!(over_all.stats.parts == 2 && !over_all.stats.switching_by_parts);
        for out in [&whole, &over_all] {
            assert!(right(out), "{:?}", out.stats.events);
            assert_eq!(report(out).components, m.components);
            assert_eq!(report(out).vanished, 0);
        }
    }
}

#[test]
fn switches_with_times_alone_act_at_them_in_a_divided_circuit() {
    // Without diodes and gates the parts take their actions at grid points
    // on a way of their own. The pulse of the issue, and one time.
    for open in [60.3e-6, 1e-4] {
        for (lines, partitioning, parts) in [(1, "every_line", 2), (40, "auto", 3)] {
            for method in ["2s-dirk", "trapezoidal"] {
                for island in [false, true] {
                    let mut model = pulse(at_times(59.7e-6, open), 1e-6, method);
                    if island {
                        model = refused(model);
                    }
                    let c = model["components"].as_array_mut().unwrap();
                    for k in 0..lines {
                        let bus = |k: usize| if k == 0 { "x".into() } else { format!("y{k}") };
                        c.push(line(&format!("L{k}"), &bus(k), &bus(k + 1)));
                    }
                    model["simulation"]["partitioning"] = json!(partitioning);
                    for threads in [1, 2] {
                        let out = run_threads(&model, threads);
                        let what = format!("{open}, {lines}, {method}, {island}");
                        assert_eq!(out.stats.parts, parts);
                        assert!(out.stats.switching_by_parts);
                        assert!(at(&times(&out, "S"), &[5.97, open / H]), "{what}");
                        if island {
                            assert_eq!(report(&out).components, ["S"], "{what}");
                        } else {
                            assert!(w276(&out).is_empty(), "{what}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_command_taken_at_the_start_is_not_taken_again_by_a_part() {
    // Closed at t = 0 and opened one step later (at a current zero, or at
    // once): both are taken where they are given.
    for at_zero in [false, true] {
        let mut s = at_times(0.0, H);
        s["open_at_current_zero"] = json!(at_zero);
        let mut model = pulse(s, 1e-6, "2s-dirk");
        let c = model["components"].as_array_mut().unwrap();
        c.push(line("L", "x", "y"));
        for diode in [false, true] {
            if diode {
                let c = model["components"].as_array_mut().unwrap();
                c.push(json!({"type": "diode", "name": "D", "nodes": ["y.b", "gnd"]}));
            }
            for partitioning in ["off", "every_line"] {
                model["simulation"]["partitioning"] = json!(partitioning);
                let out = run(&model);
                assert!(close(out.stats.events[0].time_s, 0.0));
                assert!(
                    w276(&out).is_empty(),
                    "{at_zero}, {diode}: {:?}",
                    w276(&out)
                );
            }
        }
    }
}

/// A 50 Hz circuit of 100 V whose breaker S is told to open `before` of a
/// step before the current zero at 0.01 of a step before 5 ms, and waits
/// for a zero. Beside it, a switch closes through
/// `contact` ohm onto 50 kohm to ground: with 1 uohm the matrix is
/// ill-conditioned, and no charge equation takes that away.
fn breaker(contact: f64, before: f64, by_signal: bool) -> Value {
    let h = 5e-5;
    let zero = (100.0 - 0.01) * h;
    let command = zero - before * h;
    let mut s =
        json!({"type": "switch", "name": "S", "nodes": ["x.a", "b"], "initially_closed": true});
    if by_signal {
        s["command"] = json!("g");
    } else {
        s["open_time_s"] = json!(command);
    }
    let mut m = json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"method": "2s-dirk", "time_step_s": h, "end_time_s": 0.03,
                       "switching": "interpolated", "initialization": "none"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0,
                          "phase_deg": -360.0 * 50.0 * zero}},
            {"type": "resistor", "name": "RS", "nodes": ["s", "x.a"], "resistance_ohm": 1.0},
            s,
            {"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            {"type": "switch", "name": "K", "nodes": ["x.a", "d"], "close_time_s": 5.0 * h},
            {"type": "resistor", "name": "RD", "nodes": ["d", "e"], "resistance_ohm": contact},
            {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 5e4},
            line("L", "x", "y"),
        ],
        "outputs": [{"type": "branch_current", "component": "S"}],
    });
    if by_signal {
        m["controls"] =
            json!([{"type": "step", "name": "g", "time_s": command, "before": 1.0, "after": 0.0}]);
    }
    m
}

fn first_of_s(out: &Run) -> f64 {
    let mut events = out.stats.events.iter();
    events.find(|e| e.component == "S").expect("S acts").time_s
}

#[test]
fn a_wait_that_began_at_the_start_is_not_taken_again_by_a_part() {
    // Told to open at t = 0, at the zero of 5 ms, and to stay closed one
    // step later: both are taken where they are given.
    let h = 5e-5;
    let mut m = breaker(1e-6, 0.0, false);
    m["simulation"]["initialization"] = json!("steady_state");
    let c = m["components"].as_array_mut().unwrap();
    c[2]["open_time_s"] = json!(0.0);
    c[2]["close_time_s"] = json!(h);
    c[4]["close_time_s"] = json!(1.0);
    for x in &mut c[4..7] {
        x["initialization"] = json!("exclude");
    }
    for partitioning in ["off", "every_line"] {
        m["simulation"]["partitioning"] = json!(partitioning);
        let out = run_model(&m);
        assert!(out.stats.events.is_empty(), "{:?}", out.stats.events);
        assert!(w276(&out).is_empty(), "{:?}", w276(&out));
        // The circuit is one whose matrix is ill-conditioned: a zero crossing
        // less than 0.01 of a step from an instant would be moved there.
        assert!(out.stats.max_condition_estimate > 1e9);
        // Told to open at 8.98 steps and to stay closed at 9.02, before the zero.
        let mut again = m.clone();
        again["components"][2]["open_time_s"] = json!(8.98 * h);
        again["components"][2]["close_time_s"] = json!(9.02 * h);
        let out = run_model(&again);
        assert!(out.stats.events.is_empty(), "{:?}", out.stats.events);
        assert!(w276(&out).is_empty(), "{:?}", w276(&out));
    }
}

#[test]
fn an_opening_that_waits_for_a_zero_takes_the_first_one_after_its_command() {
    let h = 5e-5;
    for by_signal in [false, true] {
        // With a diode the parts take their grid points on another way.
        for (partitioning, diode) in [("off", false), ("every_line", false), ("every_line", true)] {
            let run = |contact: f64, before: f64| {
                let mut m = breaker(contact, before, by_signal);
                m["simulation"]["partitioning"] = json!(partitioning);
                if diode {
                    let c = m["components"].as_array_mut().unwrap();
                    c.push(json!({"type": "diode", "name": "D", "nodes": ["x.b", "gnd"]}));
                }
                run_model(&m)
            };
            // The command 0.02 of a step before the zero, which lies 0.01 of a
            // step before a grid point; within a step; at a grid point. And 0.03
            // of a step after the zero: half a period later.
            for (before, zero) in [
                (0.02, 0.005),
                (0.4, 0.005),
                (20.5, 0.005),
                (50.99, 0.005),
                (0.99, 0.005),
                (-0.03, 0.015),
            ] {
                for contact in [1.0, 1e-6] {
                    let out = run(contact, before);
                    let opened = first_of_s(&out);
                    let what = format!("{by_signal}, {partitioning}, {diode}, {contact} ohm");
                    let what = format!("{what}, {before}: {opened}");
                    assert!((opened - zero).abs() < 0.1 * h, "{what}");
                    assert!(w276(&out).is_empty(), "{what}, {:?}", w276(&out));
                }
            }
        }
    }
}

#[test]
fn a_pulse_to_a_waiting_contact_leaves_it_closed() {
    // Told to open at 2 steps, S waits for a zero that a direct current
    // never has; a pulse from 5.97 to 5.99 tells it to stay closed.
    let mut m = with_gate(
        pulse(
            json!({"command": "g2", "initially_closed": true, "open_at_current_zero": true}),
            1e-6,
            "2s-dirk",
        ),
        5.98 * H,
        0.02 * H,
    );
    let c = m["controls"].as_array_mut().unwrap();
    c.push(json!({"type": "step", "name": "on", "time_s": 2.0 * H, "before": 1.0, "after": 0.0}));
    c.push(json!({"type": "sum", "name": "g2", "inputs": ["g", "on"], "signs": [1.0, 1.0]}));
    // S carries a current past R and C, which an open switch leaves alone.
    let c = m["components"].as_array_mut().unwrap();
    c[3]["nodes"] = json!(["x.a", "q"]);
    c.push(
        json!({"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 10.0}),
    );
    c.push(json!({"type": "switch", "name": "K", "nodes": ["x.a", "b"], "close_time_s": 1.0}));
    m["outputs"] = json!([{"type": "branch_current", "component": "S"}]);
    let out = run(&m);
    assert!(out.stats.events.is_empty() && w276(&out).is_empty());
    // 100 V on 20 ohm all the time.
    assert!(out.rows[1..].iter().all(|r| (r[0] - 5.0).abs() < 1e-3));
    // Where the parts beside the pulse are refused, S is named and stays closed.
    let out = run(&refused(m));
    assert!(times(&out, "S").is_empty(), "{:?}", out.stats.events);
    assert_eq!(report(&out).components, ["S"]);
    assert_eq!(report(&out).vanished, 0);
}

#[test]
fn a_closing_that_waits_for_a_voltage_zero_takes_the_first_one_too() {
    for contact in [1.0, 1e-6] {
        let mut m = breaker(contact, 0.02, false);
        let s = &mut m["components"][2];
        s["initially_closed"] = json!(false);
        s["close_at_voltage_zero"] = json!(true);
        s["close_time_s"] = s["open_time_s"].take();
        s.as_object_mut().unwrap().remove("open_time_s");
        let out = run_model(&m);
        assert!((first_of_s(&out) - 0.005).abs() < 5e-6, "{contact}");
        assert!(w276(&out).is_empty(), "{:?}", w276(&out));
    }
}

#[test]
fn a_tap_change_counts_once_under_the_name_of_the_transformer() {
    let with_taps = |times: &[f64]| {
        let mut m = pulse(json!({"close_time_s": 2.0 * H}), 1e-6, "2s-dirk");
        let taps: Vec<Value> = times
            .iter()
            .map(|t| json!({"time_s": t * H, "rated_voltage_kv": [6.765, 0.2]}))
            .collect();
        let c = m["components"].as_array_mut().unwrap();
        c.push(json!({"type": "transformer", "name": "T.1", "windings": [["x.a", "gnd"], ["s1", "gnd"]],
                      "rated_power_mva": 0.1, "rated_frequency_hz": 50.0, "rated_voltage_kv": [6.6, 0.2],
                      "impedance_percent": 4.0, "resistance_percent": 1.0,
                      "no_load_current_percent": 1.0, "no_load_loss_kw": 0.2, "tap_changes": taps}));
        c.push(json!({"type": "resistor", "name": "RT", "nodes": ["s1", "gnd"], "resistance_ohm": 1.0}));
        m
    };
    // The change acts in five elements of the transformer.
    for changes in [vec![6.97], vec![6.97, 7.02]] {
        let model = with_taps(&changes);
        let out = run(&model);
        assert!(at(&times(&out, "T.1"), &changes), "{:?}", out.stats.events);
        assert!(w276(&out).is_empty());
        let out = run(&refused(model));
        assert!(at(&times(&out, "T.1"), &changes), "{:?}", out.stats.events);
        let m = report(&out);
        let count = changes.len() as u64;
        assert_eq!((m.moved, m.vanished, m.component_count), (count, 0, 1));
        assert_eq!(m.components, ["T.1"]);
    }
}

#[test]
fn the_phases_of_a_breaker_count_as_one_command() {
    // By times, and by a signal that is on from 5.97 to 6.03 or 9.4 steps.
    for by_signal in [false, true] {
        for (open, expected) in [(6.03, 2), (9.4, 1)] {
            let mut m = refused(pulse(at_times(1e-3, 2e-3), 1e-6, "2s-dirk"));
            let mut s = json!({"type": "three_phase_switch", "name": "CB", "buses": ["x", "z"],
                               "open_at_current_zero": false});
            if by_signal {
                s["command"] = json!("g");
                m = with_gate(m, 0.5 * (5.97 + open) * H, (open - 5.97) * H);
            } else {
                s["close_time_s"] = json!(5.97 * H);
                s["open_time_s"] = json!(open * H);
            }
            let c = m["components"].as_array_mut().unwrap();
            c.push(s);
            for p in ["a", "b", "c"] {
                c.push(
                    json!({"type": "resistor", "name": format!("Z{p}"), "resistance_ohm": 1e-6,
                              "nodes": [format!("z.{p}"), format!("w{p}")]}),
                );
                c.push(
                    json!({"type": "capacitor", "name": format!("W{p}"), "capacitance_f": 1e-11,
                              "nodes": [format!("w{p}"), "gnd"]}),
                );
            }
            c.push(line("L", "x", "y"));
            let out = run(&m);
            // Three phases, each at the commands.
            for phase in ["CB.a", "CB.b", "CB.c"] {
                let e = times(&out, phase);
                assert!(at(&e, &[5.97, open]), "{by_signal}, {open}: {e:?}");
            }
            let m = report(&out);
            assert_eq!((m.moved, m.vanished), (expected, 0), "{by_signal}, {open}");
            assert_eq!(m.components, ["CB"]);
        }
    }
}

#[test]
fn a_gate_is_found_again_after_a_zero_crossing() {
    // In the step before the gate closes S, the current of a diode in the
    // same part crosses zero, and the search for the gate begins again.
    for k in 0..12 {
        let shift = 0.021 + 0.0023 * k as f64;
        let zero = 5.4 * H;
        let mut m = with_gate(
            pulse(json!({"command": "g"}), 1e-6, "2s-dirk"),
            (6.0 - shift + 1.75) * H,
            3.5 * H,
        );
        let c = m["components"].as_array_mut().unwrap();
        c.push(line("L", "x", "y"));
        c.push(
            json!({"type": "voltage_source", "name": "ED", "nodes": ["d", "gnd"],
                      "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 5e3,
                                   "phase_deg": -360.0 * 5e3 * zero}}),
        );
        c.push(json!({"type": "diode", "name": "D", "nodes": ["d", "e"]}));
        c.push(
            json!({"type": "resistor", "name": "RD", "nodes": ["e", "x.b"], "resistance_ohm": 10.0}),
        );
        for partitioning in ["off", "every_line"] {
            m["simulation"]["partitioning"] = json!(partitioning);
            let out = run(&m);
            let mut events = out.stats.events.iter();
            let crossed = |t: f64| t > 5.0 * H && t < 5.9 * H;
            assert!(events.any(|e| e.component == "D" && crossed(e.time_s)));
            let e = times(&out, "S");
            assert!(at(&e, &[6.0 - shift, 9.5 - shift]), "{shift}: {e:?}");
            assert!(w276(&out).is_empty(), "{shift}, {partitioning}");
        }
    }
}

#[test]
fn the_names_are_limited() {
    // 103 switches from b to gnd through 1 ohm, with commands beside parts of a
    // step that are refused. (The sparse solver of the larger matrix would refuse
    // the island of the other tests over a whole step too.)
    let mut model = refused(pulse(at_times(1e-5, 1e-3), 1e-6, "2s-dirk"));
    let c = model["components"].as_array_mut().unwrap();
    let joint = c.iter_mut().find(|e| e["name"] == "ZM").unwrap();
    joint["resistance_ohm"] = json!(2e-8);
    let c = model["components"].as_array_mut().unwrap();
    for k in 0..103 {
        c.push(json!({"type": "switch", "name": format!("P{k}"), "nodes": ["x.a", format!("p{k}")],
                      "close_time_s": 59.7e-6, "open_time_s": 60.3e-6, "open_at_current_zero": false}));
        c.push(
            json!({"type": "resistor", "name": format!("RP{k}"), "nodes": [format!("p{k}"), "gnd"],
                      "resistance_ohm": 1.0}),
        );
    }
    let out = run(&model);
    for k in 0..103 {
        assert!(at(&times(&out, &format!("P{k}")), &[5.97, 6.03]), "P{k}");
    }
    let m = report(&out);
    assert_eq!((m.moved, m.vanished, m.component_count), (206, 0, 103));
    assert_eq!(m.components.len(), 10);
    let text = &w276(&out)[0];
    assert!(
        text.starts_with("P0, P1, P2, P3, P4, P5, P6, P7, P8, P9 and 93 more | "),
        "{text}"
    );
    assert!(!text.contains("P10"), "{text}");
    // Only what happened is told.
    assert!(text.contains("206 beside") && !text.contains("on one instant"));
}

#[test]
fn a_time_just_after_the_start_acts_at_its_time() {
    // The condition of the matrix is known only after the start: the command
    // was passed over (#352).
    for method in ["2s-dirk", "trapezoidal"] {
        for close_at in [0.02, 1e-4] {
            let out = run(&pulse(at_times(close_at * H, 1e-4), 1e-6, method));
            assert!(at(&times(&out, "S"), &[close_at, 10.0]), "{method}");
            assert!((out.rows[1][0] - 100.0).abs() < 0.3, "{method}, {close_at}");
            assert!(w276(&out).is_empty(), "{method}, {close_at}");
        }
    }
}

#[test]
fn a_short_pulse_beside_a_part_that_cannot_be_solved_keeps_its_share() {
    // The capacitor of `pulse` has the time constant T = 1e-5 of a step. Where
    // the matrix can be solved it takes the 100 V whatever the pulse. The matrix
    // with `island` is singular for parts up to w = 0.05 of a step, so each part
    // of the pulse, of the length l, is solved with that of w: of the voltage
    // still missing it leaves 1 - l / (w + T) (ADR 0034), and that is not made
    // up for later. With a line on the source, the same in a divided circuit.
    let (w, t) = (0.05, 1e-5);
    let divided = |model: &Value| {
        let mut model: Value =
            serde_json::from_str(&model.to_string().replace(r#""s""#, r#""q.a""#)).unwrap();
        let c = model["components"].as_array_mut().unwrap();
        c.push(line("L", "q", "y"));
        c.push(json!({"type": "resistor", "name": "RY", "nodes": ["y.a", "gnd"], "resistance_ohm": 300.0}));
        model["simulation"]["partitioning"] = json!("every_line");
        model
    };
    let pulses: [(f64, &[f64]); 5] = [
        (6.40, &[0.04]),
        (6.40, &[0.02]),
        (6.40, &[0.01]),
        (5.97, &[0.03, 0.03]),
        (5.98, &[0.02, 0.01]),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        for (start, parts) in pulses {
            let end = start + parts.iter().sum::<f64>();
            let model = pulse(at_times(start * H, end * H), 1e-6, method);
            let what = format!("{method}, {start} to {end}");
            // 2S-DIRK overshoots by 4.83 T / l of the 100 V, 0.48 V at the shortest.
            let ordinary = run(&model).rows.last().unwrap()[0];
            assert!((ordinary - 100.0).abs() < 0.5, "{what}: {ordinary} V");
            let left = parts.iter().fold(100.0, |v, l| v * (1.0 - l / (w + t)));
            let whole = refused(model);
            for (model, parts) in [(divided(&whole), 2), (whole, 1)] {
                let out = run(&model);
                assert_eq!(out.stats.parts, parts, "{what}");
                assert_eq!(out.stats.switching_by_parts, parts == 2, "{what}");
                for row in &out.rows[7..] {
                    let v = 100.0 - left;
                    assert!(
                        (row[0] - v).abs() < 0.1,
                        "{what}, {parts}: {} V, not {v}",
                        row[0]
                    );
                }
                assert!(at(&times(&out, "S"), &[start, end]), "{what}");
                assert_eq!(report(&out).components, ["S"], "{what}");
            }
        }
    }
}
