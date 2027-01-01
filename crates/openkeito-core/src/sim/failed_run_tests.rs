//! Tests of what a run that fails leaves behind when its parts are solved on
//! threads: the rows, the events and the counts of the run on one thread,
//! handed over in the same order, wherever in a chunk of steps
//! (`Simulator::step_chunk`) the failure falls. And of runs that fail in a
//! step in which no part has counted anything else (no action, no instant):
//! the failure ends the run in its own step, also when that is the last one
//! (#357).

use std::io;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;

const H: f64 = 1e-5;
const STEPS: u64 = 100;

/// Four parts in a chain of lines of 18.97 steps (chunks of 16), with a
/// switch on a gate signal, an inductor and a diode in three of them. With
/// `grid` the carrier takes three steps, two of them with an action: when
/// fewer than half have one, the steps are not solved in chunks
/// (`Each::grid_mostly_active`).
fn chain(method: &str, switching: &str, steps: u64) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
               "waveform": {"type": "dc", "value": 100.0}}),
        json!({"type": "resistor", "name": "R", "nodes": ["a", "b0"], "resistance_ohm": 10.0}),
    ];
    for k in 1..4 {
        let (b, s, p) = (format!("b{k}"), format!("s{k}"), format!("p{k}"));
        components.extend([
            json!({"type": "bergeron_line", "name": format!("T{k}"),
                   "nodes": [[format!("b{}", k - 1)], [b]], "length_km": 60.0,
                   "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                              "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
            json!({"type": "resistor", "name": format!("R{k}"), "nodes": [b, s], "resistance_ohm": 50.0}),
            json!({"type": "resistor", "name": format!("G{k}"), "nodes": [b, "gnd"], "resistance_ohm": 500.0}),
            json!({"type": "controlled_switch", "name": format!("S{k}"), "nodes": [s, "gnd"], "gate": "g"}),
            json!({"type": "inductor", "name": format!("L{k}"), "nodes": [s, p], "inductance_h": 1e-3}),
            json!({"type": "diode", "name": format!("D{k}"), "nodes": [p, "gnd"]}),
        ]);
    }
    let carrier = if switching == "grid" {
        1.0 / (3.0 * H)
    } else {
        7000.0
    };
    let outputs: Vec<Value> = (0..4)
        .map(|k| json!({"type": "node_voltage", "node": format!("b{k}")}))
        .collect();
    json!({"format": "openkeito-model", "version": openkeito_model::VERSION,
        "simulation": {"time_step_s": H, "end_time_s": steps as f64 * H, "method": method,
                       "switching": switching, "partitioning": "every_line"},
        "components": components,
        "controls": [
            {"type": "triangle_wave", "name": "tri", "frequency_hz": carrier},
            {"type": "constant", "name": "d", "value": 0.137},
            {"type": "comparator", "name": "g", "inputs": ["tri", "d"]},
            // A closed loop in part 1, so that passes are counted.
            {"type": "measurement", "name": "v1", "quantity": {"type": "node_voltage", "node": "b1"}},
            {"type": "gain", "name": "u1", "input": "x1", "gain": -0.2 / H},
            {"type": "sum", "name": "e1", "inputs": ["v1", "u1"], "signs": [1, 1]},
            {"type": "integrator", "name": "x1", "input": "e1", "initial_value": 0.0}],
        "outputs": outputs})
}

fn add(model: &mut Value, list: &str, items: Value) {
    let Value::Array(items) = items else {
        unreachable!("a list")
    };
    model[list].as_array_mut().unwrap().extend(items);
}

/// Makes `model` fail with `code` at about time `t`, in the part of `b2`.
fn fail(model: &mut Value, code: &str, t: f64) {
    let source = json!([
        {"type": "controlled_current_source", "name": "JQ", "nodes": ["gnd", "q"], "signal": "level"},
        {"type": "resistor", "name": "RP", "nodes": ["q", "b2"], "resistance_ohm": 1e6}]);
    let level = |before: f64, after: f64| json!([{"type": "step", "name": "level", "time_s": t, "before": before, "after": after}]);
    let measured = json!([
        {"type": "measurement", "name": "v2", "quantity": {"type": "node_voltage", "node": "b2"}}]);
    let opens = json!({"type": "switch", "name": "SQ", "nodes": ["q", "b2"], "initially_closed": true,
                       "open_time_s": t, "open_at_current_zero": false});
    match code {
        // A node is left with a current source alone.
        "E200" => add(
            model,
            "components",
            json!([{"type": "current_source", "name": "JQ", "nodes": ["gnd", "q"],
                    "waveform": {"type": "dc", "value": 1.0}}, opens]),
        ),
        // A finite signal gives a voltage beyond the largest number.
        "E201" => {
            add(model, "controls", level(0.0, 1e308));
            add(model, "components", source);
            add(
                model,
                "components",
                json!([{"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 1e4}]),
            );
        }
        // The conductance of the node is 0.5 S up to 1 V and -0.4 S beyond:
        // the segments of the characteristic take turns.
        "E205" => {
            add(model, "controls", level(0.1, 3.0));
            add(model, "components", source);
            add(
                model,
                "components",
                json!([
                    {"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 1.0},
                    {"type": "vccs", "name": "GQ", "control": ["q", "gnd"], "output": ["gnd", "q"],
                     "transconductance_s": 1.5},
                    {"type": "nonlinear_resistor", "name": "NQ", "nodes": ["q", "gnd"],
                     "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                                        "current_a": [1.0, 1.1], "symmetric": true}}]),
            );
        }
        // A vccs cancels the two conductances of the node.
        "E208" => add(
            model,
            "components",
            json!([
                {"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 5000.0},
                {"type": "resistor", "name": "RU", "nodes": ["q", "gnd"], "resistance_ohm": 0.0011},
                {"type": "vccs", "name": "GQ", "control": ["q", "gnd"], "output": ["gnd", "q"],
                 "transconductance_s": 909.0911090909091}, opens]),
        ),
        // A loop whose gain over a step grows beyond 1.
        "E250" => {
            add(model, "controls", measured);
            add(model, "controls", level(-0.2 / H, -6.0 / H));
            add(
                model,
                "controls",
                json!([
                    {"type": "product", "name": "u", "inputs": ["level", "x"]},
                    {"type": "sum", "name": "e", "inputs": ["v2", "u"], "signs": [1, 1]},
                    {"type": "integrator", "name": "x", "input": "e", "initial_value": 0.0}]),
            );
        }
        "E251" => {
            add(model, "controls", measured);
            add(model, "controls", level(1.0, 0.0));
            add(
                model,
                "controls",
                json!([{"type": "expression", "name": "bad", "inputs": ["v2", "level"],
                        "expression": "(1 + 0 * v2) / level"}]),
            );
        }
        _ => unreachable!("{code}"),
    }
}

/// `fail` in the part of `node`, with `tag` after its names: a model can have
/// two failures.
fn fail_at(model: &mut Value, code: &str, t: f64, node: &str, tag: &str) {
    fn rename(value: &mut Value, node: &str, tag: &str) {
        const NAMES: [&str; 14] = [
            "JQ", "RP", "q", "RQ", "GQ", "NQ", "RU", "SQ", "level", "v2", "u", "e", "x", "bad",
        ];
        match value {
            Value::Array(items) => items.iter_mut().for_each(|v| rename(v, node, tag)),
            Value::Object(fields) => fields.values_mut().for_each(|v| rename(v, node, tag)),
            // The words of an expression one by one.
            Value::String(s) => {
                let words = s.split_inclusive(|c: char| !c.is_alphanumeric());
                *s = words
                    .map(|part| {
                        let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
                        let rest = &part[word.len()..];
                        match word {
                            "b2" => format!("{node}{rest}"),
                            _ if NAMES.contains(&word) => format!("{word}{tag}{rest}"),
                            _ => part.to_string(),
                        }
                    })
                    .collect();
            }
            _ => {}
        }
    }
    let mut failure = json!({"components": [], "controls": []});
    fail(&mut failure, code, t);
    rename(&mut failure, node, tag);
    for list in ["components", "controls"] {
        add(model, list, failure[list].take());
    }
}

/// Gates of their own for the switches of `chain`, in place of the common
/// one: `levels` are those of `S1` to `S3`.
fn own_gates(model: &mut Value, levels: [f64; 3]) {
    for c in model["components"].as_array_mut().unwrap() {
        if c["type"] == "controlled_switch" {
            c["gate"] = json!(c["name"].as_str().unwrap().replace('S', "g"));
        }
    }
    let controls = model["controls"].as_array_mut().unwrap();
    controls.retain(|c| c["name"] != "d" && c["name"] != "g");
    for (n, level) in levels.into_iter().enumerate() {
        let (d, g) = (format!("d{}", n + 1), format!("g{}", n + 1));
        controls.extend([
            json!({"type": "constant", "name": d, "value": level}),
            json!({"type": "comparator", "name": g, "inputs": ["tri", d]}),
        ]);
    }
}

/// What a run hands over, in its order.
#[derive(Debug, Clone, PartialEq)]
enum Handed {
    Row(u64, Vec<u64>),
    Events(Vec<SwitchEvent>),
}

/// How a run is made.
#[derive(Debug, Clone, Copy, Default)]
struct Way {
    threads: usize,
    /// `Simulator::with_max_chunk`.
    chunk: Option<u64>,
    /// The number of waiting events, and the hand-over of events and the row
    /// that fail, counted from 0.
    buffer: Option<usize>,
    events_fail: Option<usize>,
    row_fails: Option<usize>,
}

/// All that a run leaves (the times it took and its threads aside), the code
/// of its error and the steps it solved in chunks.
fn leaves(model: &Value, way: Way) -> (Vec<Handed>, Value, String, u64) {
    let model = openkeito_model::load_str(&model.to_string()).unwrap().model;
    let mut sim = Simulator::from_model(&model)
        .unwrap()
        .with_max_chunk(way.chunk);
    sim.use_threads(way.threads);
    let log: Arc<Mutex<Vec<Handed>>> = Arc::default();
    if let Some(buffer) = way.buffer {
        let (log, mut sent) = (Arc::clone(&log), 0);
        sim.send_events_by(buffer, move |events| {
            log.lock().unwrap().push(Handed::Events(events));
            sent += 1;
            match way.events_fail {
                Some(n) if n + 1 == sent => Err(io::Error::other("no room for events")),
                _ => Ok(()),
            }
        });
    }
    let (rows, mut written) = (Arc::clone(&log), 0);
    let mut stats = RunStats::default();
    let result = sim.run_loop(
        &mut |t, row| {
            if way.row_fails == Some(written) {
                return Err(io::Error::other("no room for rows"));
            }
            written += 1;
            let row = row.iter().map(|v| v.to_bits()).collect();
            rows.lock().unwrap().push(Handed::Row(t.to_bits(), row));
            Ok(())
        },
        &mut stats,
    );
    let chunked = sim.each.as_ref().unwrap().chunk_steps_run;
    let error = match result {
        Ok(()) => "completed".to_string(),
        Err(e) => {
            let d = e.to_diagnostic();
            format!("{} {}", d.code, d.message)
        }
    };
    let mut stats = json!(stats);
    for key in ["timing", "threads"] {
        stats.as_object_mut().unwrap().remove(key).unwrap();
    }
    drop(sim);
    let log = std::mem::take(&mut *log.lock().unwrap());
    (log, stats, error, chunked)
}

/// Compares the runs on 2 and 4 threads with the one on one thread, whose
/// error starts with `code`.
fn assert_as_on_one_thread(model: &Value, way: Way, code: &str) {
    let one = leaves(model, Way { threads: 1, ..way });
    assert!(one.2.starts_with(code), "{code}: {}", one.2);
    assert_eq!(one.3, 0);
    for threads in [2, 4] {
        let way = Way { threads, ..way };
        let many = leaves(model, way);
        let what = format!("{code}, {way:?}, {}", model["simulation"]);
        assert!(many.3 > 10, "{what}: {} steps in chunks", many.3);
        assert_eq!(many.2, one.2, "{what}");
        assert_eq!(many.1, one.1, "{what}");
        assert!(many.0 == one.0, "{what}: other rows or events");
    }
}

const WAYS: [(&str, &str); 4] = [
    ("2s-dirk", "interpolated"),
    ("2s-dirk", "grid"),
    ("trapezoidal", "interpolated"),
    ("trapezoidal", "grid"),
];

/// The failure falls into every step of a chunk, and between two steps.
#[test]
fn a_failed_run_leaves_the_same_on_any_number_of_threads() {
    for (method, switching) in WAYS {
        for code in ["E200", "E201", "E205", "E208", "E250", "E251"] {
            if (code, method) == ("E205", "trapezoidal") {
                // There the operating point finds the other branch.
                continue;
            }
            for k in 0..17 {
                let mut model = chain(method, switching, 300);
                model["simulation"]["output_interval_steps"] = json!(1 + k % 3);
                let at = 150 + k;
                let part = if k % 2 == 0 { 0.0 } else { 0.4 };
                fail(&mut model, code, (at as f64 + part) * H);
                // With a buffer, the events that wait at the start of the
                // failed step go out before it.
                let buffer = (k % 3 > 0).then_some(2 + k as usize % 4);
                assert_as_on_one_thread(
                    &model,
                    Way {
                        buffer,
                        ..Way::default()
                    },
                    code,
                );
            }
        }
    }
}

/// A part that sums solved at t = 0+ (`PartLu::summed`) stops at the lower
/// limit of its steps, where a switch takes away what held its small
/// resistance. The other parts have no such limit.
#[test]
fn a_part_solved_by_sums_that_fails_later_leaves_the_same_on_any_number_of_threads() {
    let l = |name: &str, a: &str, b: &str, henries: f64| json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries});
    let r = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    for (method, switching) in WAYS {
        for k in 0..17 {
            let at = 150 + k;
            let part = if k % 2 == 0 { 0.0 } else { 0.4 };
            let mut model = chain(method, switching, 300);
            add(
                &mut model,
                "components",
                json!([
                    {"type": "voltage_source", "name": "EW", "nodes": ["ws", "gnd"],
                     "waveform": {"type": "dc", "value": 100.0}},
                    r("RW", "ws", "wa", 1.0), r("RJ", "wa", "b2", 1e6),
                    // The two change nothing, but no sum solves the pair in the steps.
                    r("RT", "wy", "gnd", 4e3),
                    {"type": "vccs", "name": "GT", "control": ["wy", "gnd"],
                     "output": ["wy", "gnd"], "transconductance_s": -1.0 / 4e3},
                    l("LA", "wa", "wx", 7.18), r("RM", "wx", "wy", 8e-8),
                    l("LB", "wy", "gnd", 1.1), l("LC", "wa", "ww", 5e-4),
                    {"type": "switch", "name": "SW", "nodes": ["ww", "wx"], "initially_closed": true,
                     "open_time_s": (f64::from(at) + part) * H, "open_at_current_zero": false}]),
            );
            let way = Way {
                threads: 1,
                ..Way::default()
            };
            let (handed, _, error, _) = leaves(&model, way);
            let what = format!("{method}, {switching}, step {at}: {error}");
            assert!(error.contains("not resolved"), "{what}");
            let rows = handed.iter().filter(|h| matches!(h, Handed::Row(..)));
            assert!(rows.count() as i32 >= at, "{what}");
            assert_as_on_one_thread(&model, Way::default(), "E208");
        }
    }
}

/// With `grid` and nothing that iterates, one thread solves the steps after
/// the damping of an action as regular ones (`Simulator::quiet_plain_step`): a
/// failure there counts the passes of the loops as in the other steps. The
/// three gates act in six steps in a row of the ten of the carrier, enough
/// for chunks, and leave four without an action.
#[test]
fn a_failure_in_a_quiet_step_leaves_the_same_on_any_number_of_threads() {
    for method in ["2s-dirk", "trapezoidal"] {
        for code in ["E201", "E250", "E251"] {
            for k in 0..17 {
                let mut model = chain(method, "grid", 300);
                let parts = model["components"].as_array_mut().unwrap();
                parts.retain(|c| c["type"] != "diode" && c["type"] != "inductor");
                model["controls"][0]["frequency_hz"] = json!(1.0 / (10.0 * H));
                own_gates(&mut model, [0.45, 0.65, 0.85]);
                // A loop that settles in the part that fails.
                add(
                    &mut model,
                    "controls",
                    json!([
                        {"type": "measurement", "name": "w2", "quantity": {"type": "node_voltage", "node": "b2"}},
                        {"type": "gain", "name": "u2", "input": "x2", "gain": -0.2 / H},
                        {"type": "sum", "name": "e2", "inputs": ["w2", "u2"], "signs": [1, 1]},
                        {"type": "integrator", "name": "x2", "input": "e2", "initial_value": 0.0}]),
                );
                fail(&mut model, code, f64::from(150 + k) * H);
                assert_as_on_one_thread(&model, Way::default(), code);
            }
        }
    }
}

/// Two parts that fail in the same chunk: the earlier failure counts, and
/// the events before it.
#[test]
fn of_two_failures_in_a_chunk_the_first_one_ends_the_run() {
    for (method, switching) in WAYS {
        for k in 0..6_i32 {
            let mut model = chain(method, switching, 300);
            fail(&mut model, "E200", 155.0 * H);
            add(
                &mut model,
                "components",
                json!([{"type": "switch", "name": "SHORT", "nodes": ["a", "gnd"], "on_resistance_ohm": 0.0,
                        "close_time_s": f64::from(153 + k) * H}]),
            );
            assert_as_on_one_thread(&model, Way::default(), "E200");
        }
    }
}

/// In the same step the solution of one part fails and the controls of
/// another: the controls come after every solution, whichever part is first.
#[test]
fn a_failed_solution_comes_before_failed_controls_of_the_same_step() {
    for (method, switching) in WAYS {
        for control in ["E250", "E251"] {
            for (solution_at, control_at) in [("b1", "b3"), ("b3", "b1")] {
                for k in 0..5 {
                    let at = f64::from(150 + 3 * k);
                    let mut model = chain(method, switching, 300);
                    fail_at(&mut model, "E201", at * H, solution_at, "_s");
                    // The controls at the end of the step from `at`.
                    fail_at(&mut model, control, (at + 1.0) * H, control_at, "_c");
                    assert_as_on_one_thread(&model, Way::default(), "E201");
                }
            }
        }
    }
}

/// A step in which the controls fail keeps its events, in the order of their
/// times: with gates of their own the parts act one after another within a
/// step, the last part first where the carrier rises.
#[test]
fn the_events_of_a_step_whose_controls_fail_are_in_order() {
    for method in ["2s-dirk", "trapezoidal"] {
        let mut mixed = false;
        for k in 0..17 {
            let mut model = chain(method, "interpolated", 300);
            own_gates(&mut model, [0.2, 0.15, 0.1]);
            fail(&mut model, "E251", f64::from(150 + k) * H);
            assert_as_on_one_thread(&model, Way::default(), "E251");
            let way = Way {
                threads: 1,
                ..Way::default()
            };
            let stats = leaves(&model, way).1;
            let start = f64::from(149 + k) * H;
            let switches: Vec<&str> = stats["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["time_s"].as_f64().unwrap() > start)
                .filter_map(|e| e["component"].as_str())
                .filter(|c| c.starts_with('S'))
                .collect();
            mixed |= switches.windows(2).any(|w| w[0] > w[1]);
        }
        assert!(
            mixed,
            "{method}: no failed step has events out of the order of the parts"
        );
    }
}

/// Three parts with `grid` in which the matrix of the part of `singular`
/// cannot be factorized in the step from `k`, one without an action after the
/// two half steps of a diode that turned off: in those half steps its
/// characteristic moved to a segment with which the matrix of the regular
/// step has no unique solution. With `overflow` the solution of that part
/// fails in the same step.
fn matrix_fails(k: u32, singular: &str, overflow: Option<&str>) -> Value {
    let k = f64::from(k);
    let alpha = 1.0 / ((1.0 - 0.5_f64.sqrt()) * H);
    let (l, g) = (1e-4, 0.01);
    let mut model = chain("2s-dirk", "grid", 400);
    let components = model["components"].as_array_mut().unwrap();
    components.retain(|c| {
        let name = c["name"].as_str().unwrap();
        ![
            "L1", "L2", "L3", "D1", "D2", "D3", "T3", "R2", "S2", "R3", "S3", "G3",
        ]
        .contains(&name)
    });
    model["outputs"].as_array_mut().unwrap().pop();
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohm});
    add(
        &mut model,
        "components",
        json!([
            {"type": "voltage_source", "name": "VD", "nodes": ["d1", "gnd"],
             "waveform": {"type": "table", "times_s": [0.0, (k - 1.0) * H, k * H, 1.0],
                          "values": [10.0, 10.0, -10.0, -10.0]}},
            resistor("RD", "d1", "d2", 10.0),
            {"type": "diode", "name": "D", "nodes": ["d2", "d3"]},
            resistor("RD3", "d3", "gnd", 1.0),
            resistor("RD4", "d3", singular, 1e4),
            {"type": "nonlinear_resistor", "name": "NL", "nodes": ["q", "gnd"],
             "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                                "current_a": [1.0, 1.0 + g], "symmetric": true}},
            {"type": "inductor", "name": "LQ", "nodes": ["q", "gnd"], "inductance_h": l},
            {"type": "vccs", "name": "GM", "control": ["q", "gnd"], "output": ["gnd", "q"],
             "transconductance_s": g + 1.0 / (alpha * l) + 1e-3},
            resistor("RP", "q", "gnd", 1e3),
            {"type": "vccs", "name": "GL", "control": [singular, "gnd"], "output": ["q", "gnd"],
             "transconductance_s": 1e-9},
            {"type": "current_source", "name": "JQ", "nodes": ["gnd", "q"],
             "waveform": {"type": "table", "times_s": [0.0, (k + 0.55) * H, (k + 0.9) * H, 1.0],
                          "values": [0.0, 0.0, 1.6, 1.6]}}]),
    );
    if let Some(node) = overflow {
        add(
            &mut model,
            "controls",
            json!([{"type": "step", "name": "big", "time_s": (k + 1.0) * H, "before": 0.0, "after": 1e308}]),
        );
        add(
            &mut model,
            "components",
            json!([
                {"type": "controlled_current_source", "name": "JB", "nodes": ["gnd", "z"], "signal": "big"},
                resistor("RZ", "z", "gnd", 1e4),
                resistor("RZP", "z", node, 1e6)]),
        );
    }
    model
}

/// One thread factorizes the matrices of all parts before it solves a step
/// without an action. The error is still that of the first part that fails,
/// in its matrix or in its solution, and the failed step counts nothing.
#[test]
fn of_a_failed_matrix_and_a_failed_solution_the_first_part_ends_the_run() {
    for k in [199, 202, 205] {
        for (singular, overflow, code) in [
            ("b2", None, "E208"),
            ("b2", Some("b0"), "E201"),
            ("b2", Some("b1"), "E201"),
            ("b0", None, "E208"),
            ("b0", Some("b2"), "E208"),
        ] {
            let model = matrix_fails(k, singular, overflow);
            assert_as_on_one_thread(&model, Way::default(), code);
        }
    }
}

/// A row or a batch of events that cannot be written ends the run where it
/// ends on one thread, with the counts up to there. The rows go out in
/// blocks of 256: the length of the chunks moves the end of a block through
/// them.
#[test]
fn a_failed_write_leaves_the_same_on_any_number_of_threads() {
    for (method, switching) in WAYS {
        let model = chain(method, switching, 700);
        for chunk in [3, 7, 16] {
            let way = Way {
                chunk: Some(chunk),
                buffer: Some(9),
                ..Way::default()
            };
            // Without a failure: the same batches between the same rows.
            assert_as_on_one_thread(&model, way, "completed");
            for row in [10, 300] {
                let row_fails = Some(row);
                assert_as_on_one_thread(&model, Way { row_fails, ..way }, "E210");
            }
            for batch in 20..24 {
                let events_fail = Some(batch);
                assert_as_on_one_thread(&model, Way { events_fail, ..way }, "E210");
            }
        }
    }
}

/// Every part reads a gate signal, so that the grid point and the rest of a
/// step are one task (`Simulator::one_call`), also on one thread.
fn two_gates(steps: u64) -> Value {
    let mut model = chain("2s-dirk", "interpolated", steps);
    model["controls"] = json!([{"type": "constant", "name": "g", "value": 0.0}]);
    add(
        &mut model,
        "components",
        json!([{"type": "resistor", "name": "R0", "nodes": ["b0", "s0"], "resistance_ohm": 50.0},
               {"type": "controlled_switch", "name": "S0", "nodes": ["s0", "gnd"], "gate": "g"}]),
    );
    model
}

/// The switch whose opening leaves the equations singular is the last event,
/// also where its part has diodes and fails while their states are settled.
#[test]
fn the_action_that_causes_a_failure_is_among_the_events() {
    for threads in [1, 2] {
        let mut model = two_gates(100);
        fail(&mut model, "E200", 60.0 * H);
        let way = Way {
            threads,
            chunk: Some(1),
            ..Way::default()
        };
        let (_, stats, error, _) = leaves(&model, way);
        assert!(error.starts_with("E200"), "{error}");
        let events = stats["events"].as_array().unwrap();
        assert_eq!(events.last().unwrap()["component"], "SQ", "{events:?}");
    }
}

/// A controller that gives up (the way to cancel a run from outside) ends it
/// at its step.
#[test]
fn a_controller_that_stops_the_run_leaves_the_same_on_any_number_of_threads() {
    let model = chain("2s-dirk", "interpolated", 400);
    let model = openkeito_model::load_str(&model.to_string()).unwrap().model;
    for stop in [5, 263, 300] {
        let run = |threads: usize| {
            let mut sim = Simulator::from_model(&model).unwrap();
            sim.use_threads(threads);
            let (mut rows, mut calls) = (Vec::new(), 0);
            let (stats, result) = sim.run_with_stats_and_controller(
                |t, row| {
                    rows.push((t, row.to_vec()));
                    Ok(())
                },
                1,
                |_, _, _, _| {
                    calls += 1;
                    if calls == stop {
                        return Err("stopped".to_string());
                    }
                    Ok(())
                },
            );
            assert!(matches!(result, Err(SimError::Controller { .. })));
            (rows, stats.counts(), stats.events)
        };
        let one = run(1);
        assert_eq!(one.0.len(), stop - 1);
        for threads in [2, 4] {
            assert!(
                run(threads) == one,
                "stopped at call {stop}, {threads} threads"
            );
        }
    }
}

/// Two parts joined by a line. From step `at` on a source of part 1 gives a
/// current that part 1 cannot take: for `E201` one whose voltage is beyond the
/// largest number, for `E205` one beyond the corner of a characteristic whose
/// node has 0.5 S before it and -0.4 S after it, so that the segments take
/// turns. With `gates` both parts have a switch on a signal that never
/// changes: every part then reads signals, and with `interpolated` also one
/// thread takes the grid point and the rest of a step as one task
/// (`Simulator::one_call`).
fn model(code: &str, method: &str, gates: bool, at: u64) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
               "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 900.0}}),
        json!({"type": "resistor", "name": "R", "nodes": ["a", "b0"], "resistance_ohm": 10.0}),
        json!({"type": "bergeron_line", "name": "T", "nodes": [["b0"], ["b1"]], "length_km": 60.0,
               "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                          "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        json!({"type": "resistor", "name": "G", "nodes": ["b1", "gnd"], "resistance_ohm": 500.0}),
        json!({"type": "controlled_current_source", "name": "J", "nodes": ["gnd", "q"], "signal": "level"}),
        json!({"type": "resistor", "name": "RP", "nodes": ["q", "b1"], "resistance_ohm": 1e6}),
    ];
    let level = if code == "E201" {
        components.push(
            json!({"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 1e4}),
        );
        1e308
    } else {
        components.extend([
            json!({"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 1.0}),
            json!({"type": "vccs", "name": "GQ", "control": ["q", "gnd"], "output": ["gnd", "q"],
                   "transconductance_s": 1.5}),
            json!({"type": "nonlinear_resistor", "name": "NQ", "nodes": ["q", "gnd"],
                   "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                                      "current_a": [1.0, 1.1], "symmetric": true}}),
        ]);
        3.0
    };
    if gates {
        for k in 0..2 {
            let (b, s) = (format!("b{k}"), format!("s{k}"));
            components.extend([
                json!({"type": "resistor", "name": format!("R{k}"), "nodes": [b, s], "resistance_ohm": 50.0}),
                json!({"type": "controlled_switch", "name": format!("S{k}"), "nodes": [s, "gnd"], "gate": "g"}),
            ]);
        }
    }
    json!({"format": "openkeito-model", "version": openkeito_model::VERSION,
        "simulation": {"time_step_s": H, "end_time_s": STEPS as f64 * H, "method": method,
                       "switching": "interpolated", "partitioning": "every_line"},
        "components": components,
        "controls": [
            {"type": "constant", "name": "g", "value": 0.0},
            {"type": "step", "name": "level", "time_s": at as f64 * H, "before": 0.0, "after": level}],
        "outputs": [{"type": "node_voltage", "node": "b0"}, {"type": "node_voltage", "node": "b1"},
                    {"type": "node_voltage", "node": "q"}]})
}

type Rows = Vec<(f64, Vec<f64>)>;

/// The rows of a run, its statistics and how it ended.
fn run(model: &Value, threads: usize) -> (Rows, RunStats, Result<(), SimError>) {
    let model = openkeito_model::load_str(&model.to_string()).unwrap().model;
    let mut sim = Simulator::from_model(&model).unwrap();
    sim.use_threads(threads);
    let mut rows = Vec::new();
    let mut stats = RunStats::default();
    let result = sim.run_loop(
        &mut |t, row| {
            rows.push((t, row.to_vec()));
            Ok(())
        },
        &mut stats,
    );
    assert!(sim.each.is_some(), "the circuit is not divided");
    (rows, stats, result)
}

/// Runs that fail in the last step, the one before it and half-way end with
/// the rows of the same run without the failure up to the step before it.
fn assert_ends_in_its_step(code: &str, method: &str, gates: bool) {
    // The level changes only after the end.
    let (whole, stats, result) = run(&model(code, method, gates, 2 * STEPS), 1);
    result.unwrap();
    assert!(stats.events.is_empty());
    assert_eq!((whole.len() as u64, stats.steps), (STEPS + 1, STEPS));
    for at in [STEPS - 1, STEPS - 2, STEPS / 2] {
        for threads in [1, 2, 4] {
            let what = format!("{code}, {method}, gates {gates}, step {at}, {threads} threads");
            let (rows, stats, result) = run(&model(code, method, gates, at), threads);
            let error = result.expect_err(&what).to_diagnostic();
            assert_eq!(error.code, code, "{what}: {}", error.message);
            assert!(stats.events.is_empty(), "{what}");
            assert_eq!(stats.steps, at, "{what}");
            assert!(rows == whole[..=at as usize], "{what}: {} rows", rows.len());
        }
    }
}

/// The circuit of #357: it completed when the failure was in the last step,
/// also on one thread, with the row before it given again.
#[test]
fn a_failure_ends_the_run_in_its_step_when_every_part_reads_signals() {
    for method in ["2s-dirk", "trapezoidal"] {
        assert_ends_in_its_step("E201", method, true);
    }
    // With the trapezoidal rule the operating point is found.
    assert_ends_in_its_step("E205", "2s-dirk", true);
}

/// On threads one part that reads signals is enough with `interpolated`.
#[test]
fn a_failure_ends_the_run_in_its_step_when_one_part_reads_signals() {
    for method in ["2s-dirk", "trapezoidal"] {
        assert_ends_in_its_step("E201", method, false);
    }
    assert_ends_in_its_step("E205", "2s-dirk", false);
}

/// With `grid` threads take the grid point and the rest of a step as one task
/// while at least half of the last 64 steps had an action
/// (`Each::grid_mostly_active`). Here the switches act in two of three steps,
/// and the run fails in its last step, one of the third kind.
#[test]
fn a_failure_ends_a_grid_run_in_its_step_after_many_actions() {
    for method in ["2s-dirk", "trapezoidal"] {
        for steps in [51, 99] {
            let gated = |at: u64| {
                let mut m = model("E201", method, true, at);
                m["simulation"]["switching"] = json!("grid");
                m["simulation"]["end_time_s"] = json!(steps as f64 * H);
                // A delay of 1.3 steps: the steps are solved one at a time.
                m["components"][2]["length_km"] = json!(4.0);
                let controls = m["controls"].as_array_mut().unwrap();
                controls[0] = json!({"type": "comparator", "name": "g", "inputs": ["half", "tri"]});
                controls.extend([
                    json!({"type": "constant", "name": "half", "value": 0.35}),
                    json!({"type": "triangle_wave", "name": "tri",
                           "frequency_hz": 1.0 / (3.0 * H), "phase_deg": 40.0}),
                ]);
                m
            };
            // The level changes only after the end.
            let (whole, _, result) = run(&gated(2 * steps), 1);
            result.unwrap();
            let at = steps - 1;
            for threads in [1, 2, 4] {
                let what = format!("{method}, {steps} steps, {threads} threads");
                let (rows, stats, result) = run(&gated(at), threads);
                let error = result.expect_err(&what).to_diagnostic();
                assert_eq!(error.code, "E201", "{what}: {}", error.message);
                assert_eq!(stats.steps, at, "{what}");
                assert!(rows == whole[..=at as usize], "{what}: {} rows", rows.len());
                // Many actions, and none in the step that fails.
                let last = (at as f64 - 0.5) * H;
                assert!(stats.events.len() as u64 > steps / 2, "{what}");
                assert!(stats.events.iter().all(|e| e.time_s < last), "{what}");
            }
        }
    }
}
