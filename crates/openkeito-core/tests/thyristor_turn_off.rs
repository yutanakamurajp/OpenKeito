//! The turn-off time t_q of a thyristor (`turn_off_time_s`, format "0.14"):
//! within t_q after its current fell to zero, a forward voltage turns it on
//! again whatever its gate (a commutation failure; Mohan, Undeland and
//! Robbins, "Power Electronics: Converters, Applications, and Design", 3rd
//! ed., Wiley 2003, ch. 23, and Rashid, "Power Electronics: Circuits,
//! Devices, and Applications", 4th ed., Pearson 2014, ch. 9). The
//! circuits fix the instant of the turn-off and of the forward voltage, so
//! that the boundary t_q is known exactly.

mod common;

use common::{diagnostics, run_model, Run};
use openkeito_model::Severity;
use serde_json::{json, Value};

fn column(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|r| r[k]).collect()
}

/// The instants at which T1 starts conducting.
fn closes(run: &Run) -> Vec<f64> {
    run.stats
        .events
        .iter()
        .filter(|e| e.component == "T1" && e.action == "close")
        .map(|e| e.time_s)
        .collect()
}

/// The instants at which T1 stops conducting.
fn opens(run: &Run) -> Vec<f64> {
    run.stats
        .events
        .iter()
        .filter(|e| e.component == "T1" && e.action == "open")
        .map(|e| e.time_s)
        .collect()
}

/// A voltage of +100 V up to 5.03 ms, -100 V from 5.03 to 8.06 ms and +100 V
/// from 8.06 ms on (two step sources in series), across T1 and 10 ohm. The
/// gate fires T1 from 1 to 2 ms: it conducts from 1 ms, stops when the
/// voltage reverses (its current falls to zero at once), and has a forward
/// voltage again later. With switching "interpolated" these are the
/// instants 5.03 and 8.06 ms within steps of 0.1 ms (3.03 ms apart); on the
/// grid, the grid points 5.1 and 8.1 ms (3 ms apart). `None`: no turn-off
/// time (the field is not written).
fn stepped(turn_off: Option<f64>, method: &str, switching: &str) -> Value {
    let mut t1 = json!({"type": "thyristor", "name": "T1", "nodes": ["a", "k"], "gate": "g"});
    if let Some(t) = turn_off {
        t1["turn_off_time_s"] = json!(t);
    }
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 12e-3, "method": method, "switching": switching},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["m", "gnd"],
             "waveform": {"type": "step", "time_s": 5.03e-3, "before": 100.0, "after": -100.0}},
            {"type": "voltage_source", "name": "E2", "nodes": ["a", "m"],
             "waveform": {"type": "step", "time_s": 8.06e-3, "before": 0.0, "after": 200.0}},
            t1,
            {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        ],
        "controls": [
            {"type": "step", "name": "on", "time_s": 1e-3, "after": 1.0},
            {"type": "step", "name": "off", "time_s": 2e-3, "after": -1.0},
            {"type": "sum", "name": "g", "inputs": ["on", "off"], "signs": [1.0, 1.0]},
        ],
        "outputs": [{"type": "branch_current", "component": "R1"}],
    })
}

#[test]
fn a_forward_voltage_just_within_the_turn_off_time_turns_the_thyristor_on_again() {
    // The forward voltage comes `apart` after the turn-off: t_q = apart +
    // eps turns T1 on again then without its gate, t_q = apart - eps does
    // not.
    let eps = 1e-9;
    for method in ["2s-dirk", "trapezoidal"] {
        for (switching, off_at, on_at) in
            [("grid", 5.1e-3, 8.1e-3), ("interpolated", 5.03e-3, 8.06e-3)]
        {
            let apart = on_at - off_at;
            let what = format!("{method} {switching}");
            let again = run_model(&stepped(Some(apart + eps), method, switching));
            let blocked = run_model(&stepped(Some(apart - eps), method, switching));
            for run in [&again, &blocked] {
                assert_eq!(opens(run).len(), 1, "{what}: {:?}", run.stats.events);
                assert!((opens(run)[0] - off_at).abs() < 1e-12, "{what}");
            }
            let c = closes(&again);
            assert_eq!(c.len(), 2, "{what}: {c:?}");
            assert!(
                (c[0] - 1e-3).abs() < 1e-12 && (c[1] - on_at).abs() < 1e-12,
                "{what}: {c:?}"
            );
            assert_eq!(closes(&blocked).len(), 1, "{what}");
            // After that: 100 V across 10 ohm and the conducting resistance
            // (1e-3 ohm), or the blocking resistance (1e6 ohm).
            let (i_again, i_blocked) = (column(&again, "I(R1)"), column(&blocked, "I(R1)"));
            for (k, t) in again.t.iter().enumerate() {
                if *t > 8.15e-3 {
                    let on = 100.0 / (10.0 + 1e-3);
                    let off = 100.0 / (10.0 + 1e6);
                    assert!((i_again[k] - on).abs() < 1e-9 * on, "{what} t = {t}");
                    assert!((i_blocked[k] - off).abs() < 1e-9 * on, "{what} t = {t}");
                }
            }
        }
    }
}

/// A sine of 100 V at 50 Hz across T1 and 10 ohm; the gate fires T1 from 1
/// to 2 ms. T1 conducts up to the current zero at 10 ms, blocks the reverse
/// voltage to 20 ms and has a forward voltage again from 20 ms on.
fn sine(turn_off: f64, switching: &str) -> Value {
    let mut m = stepped(Some(turn_off), "2s-dirk", switching);
    m["simulation"]["time_step_s"] = json!(5e-5);
    m["simulation"]["end_time_s"] = json!(30e-3);
    m["components"][0] = json!({"type": "voltage_source", "name": "E1", "nodes": ["m", "gnd"],
        "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}});
    m["components"][1] =
        json!({"type": "resistor", "name": "Rm", "nodes": ["a", "m"], "resistance_ohm": 1e-6});
    m
}

#[test]
fn a_thyristor_whose_turn_off_time_exceeds_the_reverse_half_cycle_conducts_again() {
    for switching in ["grid", "interpolated"] {
        let again = run_model(&sine(10.5e-3, switching));
        let blocked = run_model(&sine(9.5e-3, switching));
        let c = closes(&again);
        assert_eq!(c.len(), 2, "{switching}: {c:?}");
        // The forward voltage returns at 20 ms. Interpolated switching finds
        // that instant within the step; on the grid, T1 turns on at the
        // first grid point at which the voltage is forward.
        let at = if switching == "grid" { 20.05e-3 } else { 20e-3 };
        assert!((c[1] - at).abs() < 1e-9, "{switching}: {c:?}");
        assert_eq!(closes(&blocked).len(), 1, "{switching}");
        // The second positive half cycle: the current of the resistive
        // load, sin(w t) * 100 / (10 + R_on), within 0.1 % (the phase error of
        // the start is gone a millisecond later).
        let i = column(&again, "I(R1)");
        let w = 2.0 * std::f64::consts::PI * 50.0;
        for (k, t) in again.t.iter().enumerate() {
            if *t > 21e-3 && *t < 29e-3 {
                let exact = 100.0 * (w * t).sin() / (10.0 + 1e-3 + 1e-6);
                assert!(
                    (i[k] - exact).abs() < 1e-3 * 100.0 / 10.0,
                    "{switching} t = {t}"
                );
            }
        }
        let i = column(&blocked, "I(R1)");
        assert!(
            again
                .t
                .iter()
                .zip(&i)
                .filter(|(t, _)| **t > 20e-3)
                .all(|(_, v)| v.abs() < 1e-3),
            "{switching}"
        );
    }
}

#[test]
fn no_turn_off_time_gives_the_bits_of_a_thyristor_without_the_field() {
    for switching in ["grid", "interpolated"] {
        let without = run_model(&stepped(None, "2s-dirk", switching));
        let zero = run_model(&stepped(Some(0.0), "2s-dirk", switching));
        assert_eq!(column(&without, "I(R1)"), column(&zero, "I(R1)"));
        let mut older = stepped(None, "2s-dirk", switching);
        older["version"] = json!("0.13");
        let older = run_model(&older);
        assert_eq!(column(&without, "I(R1)"), column(&older, "I(R1)"));
        // Without a turn-off time, the forward voltage at 8.06 ms finds T1
        // blocking: its gate no longer fires it.
        assert_eq!(closes(&without).len(), 1);
    }
}

#[test]
fn the_turn_off_time_and_its_version_are_checked() {
    let codes = |m: &Value| -> Vec<&'static str> {
        diagnostics(m)
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.code)
            .collect()
    };
    assert_eq!(codes(&stepped(Some(-1e-6), "2s-dirk", "grid")), ["E130"]);
    let mut older = stepped(Some(1e-4), "2s-dirk", "grid");
    older["version"] = json!("0.13");
    assert_eq!(codes(&older), ["E102"]);
}

/// `components` alone (one part), or beside a line between two buses
/// (several parts, each solved on its own when something switches).
fn alone_and_divided(mut model: Value) -> [Value; 2] {
    model["simulation"]["partitioning"] = json!("every_line");
    let mut divided = model.clone();
    let more = json!([
        {"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
        {"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
         "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                    "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}},
        {"type": "resistor", "name": "RX", "nodes": ["x2", "gnd"], "resistance_ohm": 300.0},
    ]);
    divided["components"]
        .as_array_mut()
        .unwrap()
        .extend(more.as_array().unwrap().iter().cloned());
    [model, divided]
}

#[test]
fn a_thyristor_that_never_conducted_does_not_recover_after_a_discarded_part() {
    // -10 V up to 203.5 us, +100 V from 204.5 us on, across T1 and 10 ohm.
    // S1 closes at 202.5 us, and the gate of T1 falls 5 ps later (the same
    // instant to the solver). The trial solution that settles the states
    // there looks ahead to the forward voltage and lets T1 conduct; the part
    // that follows starts with a reverse voltage and is discarded (#316). T1
    // has carried no current when its gate falls, so it has nothing to
    // recover from: it blocks the forward voltage whatever its turn-off time.
    let model = |method: &str, turn_off: Option<f64>| {
        let mut t1 = json!({"type": "thyristor", "name": "T1", "nodes": ["a", "k"], "gate": "gt"});
        if let Some(t) = turn_off {
            t1["turn_off_time_s"] = json!(t);
        }
        json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 6e-4, "method": method, "switching": "interpolated"},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                 "waveform": {"type": "table", "times_s": [0.0, 203.5e-6, 204.5e-6], "values": [-10.0, -10.0, 100.0]}},
                t1,
                {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
                {"type": "controlled_switch", "name": "S1", "nodes": ["a", "c"], "gate": "gs"},
                {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 10.0},
            ],
            "controls": [
                {"type": "constant", "name": "d1", "value": 0.405},
                {"type": "constant", "name": "d2", "value": 0.405 + 1e-8},
                {"type": "triangle_wave", "name": "tri", "frequency_hz": 1000.0},
                {"type": "comparator", "name": "gs", "inputs": ["tri", "d1"]},
                {"type": "comparator", "name": "gt", "inputs": ["d2", "tri"]},
            ],
            "outputs": [{"type": "branch_current", "component": "R1"}],
        })
    };
    // The blocking resistance (1e6 ohm) in series with 10 ohm.
    let leak = |v: f64| v / (1e6 + 10.0);
    for method in ["trapezoidal", "2s-dirk"] {
        for turn_off in [None, Some(1e-6), Some(1e-4), Some(1e-3)] {
            for m in alone_and_divided(model(method, turn_off)) {
                let divided = m["components"].as_array().unwrap().len() > 5;
                let out = run_model(&m);
                let what = format!("{method} t_q = {turn_off:?} divided = {divided}");
                assert_eq!(out.stats.switching_by_parts, divided, "{what}");
                assert!(
                    closes(&out).is_empty(),
                    "{what}: T1 closed at {:?}",
                    closes(&out)
                );
                assert_eq!(out.stats.instant_limit_steps, 0, "{what}");
                let i = column(&out, "I(R1)");
                for (t, i) in out.t.iter().zip(&i) {
                    let v = if *t < 203.5e-6 { -10.0 } else { 100.0 };
                    assert!(
                        (i - leak(v)).abs() < 1e-9 * leak(100.0),
                        "{what} t = {t}: {i}"
                    );
                }
            }
        }
    }
}
