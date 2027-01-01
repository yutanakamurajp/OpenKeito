//! A reference that a limiter holds at the very end of its carrier meets the
//! tip of it for no time at all: that switches nothing, whether the tip lies
//! within a step or on a grid point, and whatever the rounding of the
//! reference (#414, ADR 0041). A pulse that is longer than 1e-7 of a step stays,
//! however close to the tip.

use openkeito_cli::{load_text, run_texts};
use serde_json::{json, Value};

const H: f64 = 10e-6;
const END: f64 = 1e-3;

/// The switchings (time, component, action) of a run after its first step.
fn switchings(model: &Value) -> Vec<(f64, String, String)> {
    let (loaded, sha256) = load_text(&model.to_string()).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = run_texts("<inline>", &loaded, &sha256, None);
    assert_eq!(out.summary["status"], "completed", "{}", out.summary);
    let events = &out
        .texts
        .iter()
        .find(|(n, _)| *n == "events.csv")
        .unwrap()
        .1;
    let rows = events.lines().skip(1).map(|line| {
        let f: Vec<&str> = line.split(',').collect();
        (f[0].parse().unwrap(), f[1].to_string(), f[2].to_string())
    });
    rows.filter(|e: &(f64, _, _)| e.0 > H).collect()
}

/// Two switches on the gates `gu` and `gl` of `controls`, with a carrier from
/// -1 to 1 whose tips lie `period / 2` apart from t = 0 on.
fn model(period: f64, controls: Vec<Value>, switching: &str, method: &str) -> Value {
    let mut all = vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 1.0 / period, "minimum": -1.0, "maximum": 1.0}),
    ];
    all.extend(controls);
    json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": H, "end_time_s": END, "switching": switching, "method": method},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
            {"type": "controlled_switch", "name": "U", "nodes": ["p", "o"], "gate": "gu"},
            {"type": "controlled_switch", "name": "L", "nodes": ["o", "gnd"], "gate": "gl"},
            {"type": "resistor", "name": "R", "nodes": ["o", "gnd"], "resistance_ohm": 10.0}
        ],
        "controls": all,
        "outputs": [{"type": "branch_current", "component": "R"}]
    })
}

/// The circuit with a line from its source to a resistor, divided there.
fn divided(mut model: Value) -> Value {
    model["simulation"]["partitioning"] = json!("every_line");
    let components = model["components"].as_array_mut().unwrap();
    components.extend([
        json!({"type": "resistor", "name": "RA", "nodes": ["p", "a"], "resistance_ohm": 200.0}),
        json!({"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 200.0}),
        json!({"type": "bergeron_line", "name": "T", "nodes": [["a"], ["b"]], "length_km": 23.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[200.0 / 2.5e5]],
                "capacitance_f_per_km": [[1.0 / (200.0 * 2.5e5)]]}}),
    ]);
    model
}

/// The gates of an arm from `ref` and the carrier: without a timer, or with a
/// dead time that counts from instants or from grid points.
fn arm(dead: Option<&str>) -> Vec<Value> {
    let (up, low) = match dead {
        None => ("gu", "gl"),
        Some(_) => ("up", "low"),
    };
    let mut c = vec![
        json!({"type": "comparator", "name": up, "inputs": ["ref", "carrier"]}),
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "sum", "name": low, "inputs": ["one", up], "signs": [1.0, -1.0]}),
    ];
    if let Some(from) = dead {
        for (gate, input) in [("gu", up), ("gl", low)] {
            c.push(json!({"type": "timer", "name": gate, "input": input, "delay_s": 2e-6, "count_from": from}));
        }
    }
    c
}

#[test]
fn a_reference_at_the_very_end_of_its_carrier_switches_nothing() {
    // Tips on grid points (200 us), within steps (170 us) and on both (250 us).
    for period in [200e-6, 170e-6, 250e-6] {
        for dead in [None, Some("instant"), Some("grid")] {
            for end in [1.0, -1.0] {
                // As the limiter gives it, and off by the rounding of a computation.
                for rounding in [0.0, 1e-16, -1e-16, 1e-13] {
                    for (switching, method) in [
                        ("interpolated", "2s-dirk"),
                        ("interpolated", "trapezoidal"),
                        ("grid", "2s-dirk"),
                    ] {
                        let mut c = vec![
                            json!({"type": "constant", "name": "over", "value": 1.2 * end}),
                            json!({"type": "limiter", "name": "ref", "input": "over",
                                "minimum": -1.0 + rounding, "maximum": 1.0 - rounding}),
                        ];
                        c.extend(arm(dead));
                        let got = switchings(&model(period, c, switching, method));
                        assert!(
                            got.is_empty(),
                            "{period} {dead:?} {end} {rounding} {switching} {method}: {got:?}"
                        );
                    }
                }
            }
        }
    }
}

/// `width` is that of the pulse at the maximum of the carrier, in seconds.
fn pulses(period: f64, width: f64, dead: Option<&str>) -> Vec<(f64, String, String)> {
    let level = 1.0 - 2.0 * width / period;
    let mut c = vec![json!({"type": "constant", "name": "ref", "value": level})];
    c.extend(arm(dead));
    switchings(&model(period, c, "interpolated", "2s-dirk"))
}

#[test]
fn a_pulse_stays_when_it_is_longer_than_1e_7_of_a_step() {
    let shortest = 1e-7 * H;
    for dead in [None, Some("instant")] {
        // Tips at 85 + 170 k us, within the steps.
        let tips = (0..).map(|k| 85e-6 + 170e-6 * k as f64);
        let tips: Vec<f64> = tips.take_while(|t| *t < END).collect();
        for width in [1.2 * shortest, 4.0 * shortest, 12.0 * shortest, 1e-3 * H] {
            let got = pulses(170e-6, width, dead);
            let opens = got.iter().filter(|e| e.1 == "U" && e.2 == "open");
            let opens: Vec<f64> = opens.map(|e| e.0).collect();
            assert_eq!(opens.len(), tips.len(), "{dead:?} {width}: {got:?}");
            for (open, tip) in opens.iter().zip(&tips) {
                assert!((open - (tip - 0.5 * width)).abs() < 1e-15, "{open} {tip}");
            }
        }
        let got = pulses(170e-6, 0.8 * shortest, dead);
        assert!(got.is_empty(), "{dead:?}: {got:?}");
    }
}

/// The pulse of 3 us that is seen at the tip ends 2e-13 s (2e-8 of a step) after
/// it, or begins as much before it, so only what comes before the tip, or after
/// it, tells that the pulse has a width; in a circuit that is solved as a whole
/// and in one that is divided at a line.
#[test]
fn a_pulse_that_ends_or_begins_right_at_the_tip_is_seen_whole_or_divided() {
    let (tip, short) = (85e-6, 2e-13);
    for (at, before, edges) in [
        (tip + short, 1.0, [82e-6, tip + short]),
        (tip - short, 0.0, [tip - short, 88e-6]),
    ] {
        let c = vec![
            json!({"type": "constant", "name": "level", "value": 1.0 - 4.0 * 3.0 / 170.0}),
            json!({"type": "comparator", "name": "pulse", "inputs": ["carrier", "level"]}),
            json!({"type": "step", "name": "cut", "time_s": at, "before": before, "after": 1.0 - before}),
            json!({"type": "product", "name": "gu", "inputs": ["pulse", "cut"]}),
            json!({"type": "constant", "name": "gl", "value": 0.0}),
        ];
        for method in ["2s-dirk", "trapezoidal"] {
            let mut m = model(170e-6, c.clone(), "interpolated", method);
            // Later pulses, which the step does not cut, are not looked at.
            m["simulation"]["end_time_s"] = json!(200e-6);
            for (what, m) in [("whole", m.clone()), ("divided", divided(m))] {
                let got = switchings(&m);
                assert_eq!(got.len(), 2, "{method}, {what}: {got:?}");
                for (e, edge) in got.iter().zip(edges) {
                    assert!((e.0 - edge).abs() < 1e-15, "{method}, {what}: {got:?}");
                }
            }
        }
    }
}

/// Two ways to delay by 0.7 us, 0.7 and 0.5 + 0.2, run out together but for
/// rounding: a gate between the two is on for no time at all.
#[test]
fn delays_that_run_out_together_but_for_rounding_give_no_pulse() {
    let timer = |name: &str, input: &str, delay: f64| json!({"type": "timer", "name": name, "input": input, "delay_s": delay, "count_from": "instant"});
    let c = vec![
        json!({"type": "constant", "name": "ref", "value": 0.3}),
        json!({"type": "comparator", "name": "pwm", "inputs": ["ref", "carrier"]}),
        json!({"type": "constant", "name": "one", "value": 1.0}),
        timer("whole", "pwm", 0.7e-6),
        timer("half", "pwm", 0.5e-6),
        timer("rest", "half", 0.2e-6),
        json!({"type": "sum", "name": "gu", "inputs": ["whole", "rest"], "signs": [1.0, -1.0]}),
        json!({"type": "sum", "name": "gl", "inputs": ["rest", "whole"], "signs": [1.0, -1.0]}),
    ];
    for period in [170e-6, 233e-6, 71e-6] {
        let got = switchings(&model(period, c.clone(), "interpolated", "2s-dirk"));
        assert!(got.is_empty(), "{period}: {got:?}");
    }
}

/// A carrier that a block other than `gain` and `sum` passes on is not cut, but
/// within a step the tip has no width either, in a circuit that is solved as a
/// whole and in one that is divided at a line.
#[test]
fn a_tip_within_a_step_switches_nothing_behind_other_blocks_whole_or_divided() {
    let c = vec![
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "product", "name": "same", "inputs": ["carrier", "one"]}),
        json!({"type": "comparator", "name": "gu", "inputs": ["one", "same"]}),
        // Switches 3 us after a tip, in the same step.
        json!({"type": "step", "name": "gl", "time_s": 86e-6, "before": 0.0, "after": 1.0}),
    ];
    let only_the_step = |got: &[(f64, String, String)]| {
        got.len() == 1 && got[0].1 == "L" && (got[0].0 - 86e-6).abs() < 1e-15
    };
    for method in ["2s-dirk", "trapezoidal"] {
        // Tips at 83 + 166 k us, within the steps and not in their middle.
        let m = model(166e-6, c.clone(), "interpolated", method);
        for (what, m) in [("whole", m.clone()), ("divided", divided(m))] {
            let got = switchings(&m);
            assert!(only_the_step(&got), "{method}, {what}: {got:?}");
        }
    }
}

/// The gate goes back to its own reference one step later: the level is 1, the
/// end of the carrier, and then -0.65, plus half of the gate. While it is 1 the
/// limited reference is exactly 1 with either value of the gate, so nothing
/// switches; after that the gate goes on where the falling carrier meets -0.65
/// and off where the rising one meets -0.15. The carrier is compared as it is, or
/// after a `gain` and a `sum` that are blocks of the loop themselves, in either
/// order of the blocks in the model.
#[test]
fn a_gate_that_goes_back_to_its_reference_switches_at_the_crossings_alone() {
    let blocks = |last: f64, moved: bool| {
        let mut c = vec![
            json!({"type": "step", "name": "level", "time_s": last, "before": 1.0, "after": -0.65}),
            json!({"type": "delay", "name": "back", "input": "gu", "delay_s": H}),
            json!({"type": "gain", "name": "half", "input": "back", "gain": 0.5}),
            json!({"type": "sum", "name": "raised", "inputs": ["level", "half"], "signs": [1.0, 1.0]}),
            json!({"type": "limiter", "name": "ref", "input": "raised", "minimum": -1.0, "maximum": 1.0}),
            json!({"type": "constant", "name": "gl", "value": 0.0}),
        ];
        if moved {
            // -2 (x + back) of both.
            for (name, of) in [("a", "ref"), ("b", "carrier")] {
                let sum = format!("{name}_sum");
                c.push(json!({"type": "sum", "name": sum, "inputs": [of, "back"], "signs": [1.0, 1.0]}));
                c.push(json!({"type": "gain", "name": name, "input": sum, "gain": -2.0}));
            }
            c.push(json!({"type": "comparator", "name": "gu", "inputs": ["b", "a"]}));
        } else {
            c.push(json!({"type": "comparator", "name": "gu", "inputs": ["ref", "carrier"]}));
        }
        c
    };
    // Tips within the steps and on grid points.
    for period in [170e-6, 200e-6] {
        let last = 2.66 * period;
        let mut exact = vec![(last, "open")];
        for k in 2.. {
            let tip = (k as f64 + 0.5) * period;
            exact.push((tip + 0.4125 * period, "close"));
            exact.push((tip + 0.7125 * period, "open"));
            if tip > END {
                break;
            }
        }
        for (switching, moved, reverse, method) in [
            ("interpolated", false, false, "2s-dirk"),
            ("interpolated", false, true, "trapezoidal"),
            ("interpolated", true, false, "trapezoidal"),
            ("interpolated", true, true, "2s-dirk"),
            ("grid", false, false, "trapezoidal"),
            ("grid", false, true, "2s-dirk"),
            ("grid", true, false, "2s-dirk"),
            ("grid", true, true, "trapezoidal"),
        ] {
            let at = |t: f64| match switching {
                "grid" => (t / H).ceil() * H,
                _ => t,
            };
            let expected = exact.iter().map(|&(t, action)| (at(t), action));
            let expected: Vec<_> = expected.filter(|e| e.0 < END).collect();
            let mut c = blocks(last, moved);
            if reverse {
                c.reverse();
            }
            let m = model(period, c, switching, method);
            for (what, m) in [("whole", m.clone()), ("divided", divided(m))] {
                let label = format!("{period} {switching} {moved} {reverse} {method} {what}");
                let got = switchings(&m);
                assert_eq!(got.len(), expected.len(), "{label}: {got:?}");
                for (e, (t, action)) in got.iter().zip(&expected) {
                    let same = e.1 == "U" && e.2 == *action && (e.0 - t).abs() < 1e-13;
                    assert!(same, "{label}: {t} {action} in {got:?}");
                }
            }
        }
    }
}
