//! The control blocks with a discrete state (format "0.14"): timer,
//! flip-flop, hysteresis, track and hold, periodic sampler and derivative,
//! against their definitions worked out by hand at the grid points.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, Run};
use openkeito_model::Severity;
use serde_json::{json, Value};

/// The values of the signal `name`.
fn signal(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(&format!("S({name})"));
    run.rows.iter().map(|r| r[k]).collect()
}

/// A model whose circuit the controls do not touch: the blocks alone, with
/// the signals `signals` recorded.
fn blocks(h: f64, end: f64, controls: Value, signals: &[&str]) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": h, "end_time_s": end},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": controls,
        "outputs": signals.iter().map(|s| json!({"type": "signal", "signal": s})).collect::<Vec<_>>(),
    })
}

/// A logical signal `name` that is 1 over the intervals [on, off) (the sum
/// of step blocks; `None` for an interval that does not end).
fn pulses(name: &str, intervals: &[(f64, Option<f64>)]) -> Vec<Value> {
    let mut v = Vec::new();
    let mut inputs = Vec::new();
    for (k, (on, off)) in intervals.iter().enumerate() {
        v.push(
            json!({"type": "step", "name": format!("{name}_on{k}"), "time_s": on, "after": 1.0}),
        );
        inputs.push(format!("{name}_on{k}"));
        if let Some(off) = off {
            v.push(json!({"type": "step", "name": format!("{name}_off{k}"), "time_s": off, "after": -1.0}));
            inputs.push(format!("{name}_off{k}"));
        }
    }
    let signs = vec![1.0; inputs.len()];
    v.push(json!({"type": "sum", "name": name, "inputs": inputs, "signs": signs}));
    v
}

/// True at time `t` when it lies in one of the intervals [on, off).
fn within(t: f64, intervals: &[(f64, Option<f64>)], tol: f64) -> bool {
    intervals
        .iter()
        .any(|(on, off)| t >= on - tol && off.is_none_or(|off| t < off - tol))
}

fn with(mut list: Vec<Value>, more: Value) -> Value {
    list.extend(more.as_array().unwrap().iter().cloned());
    Value::Array(list)
}

#[test]
fn an_on_delay_timer_turns_on_delay_s_after_its_input_and_off_with_it() {
    // A pulse shorter than the delay does not get through; a longer one is
    // delayed by delay_s and ends with the input.
    let input = [(1e-3, Some(2e-3)), (4e-3, Some(9e-3))];
    let delay = 2.5e-3;
    for h in [1e-4, 1e-5] {
        let controls = with(
            pulses("u", &input),
            json!([{"type": "timer", "name": "y", "input": "u", "delay_s": delay}]),
        );
        let run = run_model(&blocks(h, 12e-3, controls, &["y"]));
        let y = signal(&run, "y");
        let tol = 1e-9 * h;
        for (t, v) in run.t.iter().zip(&y) {
            let expected = within(*t, &[(4e-3 + delay, Some(9e-3))], tol);
            assert_eq!(*v, f64::from(u8::from(expected)), "h = {h}, t = {t}");
        }
        // The same instant for a time step ten times smaller.
        let first = run.t[y.iter().position(|v| *v == 1.0).unwrap()];
        assert!((first - 6.5e-3).abs() < 1e-12, "h = {h}: {first}");
    }
}

#[test]
fn an_off_delay_timer_holds_its_one_for_delay_s_after_the_input() {
    let h = 1e-4;
    let input = [(1e-3, Some(2e-3)), (5e-3, Some(5.3e-3))];
    let controls = with(
        pulses("u", &input),
        json!([
            {"type": "timer", "name": "y", "input": "u", "delay_s": 0.5e-3, "mode": "off_delay"},
            // A delay of 0 passes the input on in both modes.
            {"type": "timer", "name": "on0", "input": "u", "delay_s": 0.0},
            {"type": "timer", "name": "off0", "input": "u", "delay_s": 0.0, "mode": "off_delay"},
        ]),
    );
    let run = run_model(&blocks(h, 8e-3, controls, &["u", "y", "on0", "off0"]));
    let tol = 1e-9 * h;
    let expected_y = [(1e-3, Some(2.5e-3)), (5e-3, Some(5.8e-3))];
    for (k, t) in run.t.iter().enumerate() {
        let y = signal(&run, "y")[k];
        assert_eq!(
            y,
            f64::from(u8::from(within(*t, &expected_y, tol))),
            "t = {t}"
        );
        let u = signal(&run, "u")[k];
        assert_eq!(signal(&run, "on0")[k], u, "t = {t}");
        assert_eq!(signal(&run, "off0")[k], u, "t = {t}");
    }
}

/// A model in which a timer closes a controlled switch that connects a
/// source to a resistor: the event gives the instant of the switching.
fn timer_switch(switching: &str, delay: f64) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 3e-3, "switching": switching},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "controlled_switch", "name": "S1", "nodes": ["n1", "n2"], "gate": "y"},
            {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": [
            {"type": "step", "name": "u", "time_s": 1e-3, "after": 1.0},
            {"type": "timer", "name": "y", "input": "u", "delay_s": delay},
        ],
        "outputs": [{"type": "branch_current", "component": "R1"}],
    })
}

#[test]
fn with_interpolated_switching_the_timer_closes_a_switch_when_its_delay_runs_out() {
    // The run of the input starts at the grid point 1 ms; 0.25 ms later is
    // within a step. Interpolated switching closes the switch there; on the
    // grid the switch closes at the grid point after it, 1.3 ms.
    for (switching, at) in [("interpolated", 1.25e-3), ("grid", 1.3e-3)] {
        let run = run_model(&timer_switch(switching, 0.25e-3));
        let closes: Vec<f64> = run
            .stats
            .events
            .iter()
            .filter(|e| e.component == "S1" && e.action == "close")
            .map(|e| e.time_s)
            .collect();
        assert_eq!(closes.len(), 1, "{switching}: {closes:?}");
        assert!((closes[0] - at).abs() < 1e-12, "{switching}: {closes:?}");
    }
}

/// The times at which the switch `name` closes and opens.
fn switchings(run: &Run, name: &str) -> (Vec<f64>, Vec<f64>) {
    let of = |action: &str| {
        run.stats
            .events
            .iter()
            .filter(|e| e.component == name && e.action == action)
            .map(|e| e.time_s)
            .collect()
    };
    (of("close"), of("open"))
}

#[test]
fn a_delay_that_runs_out_just_before_its_input_falls_still_closes_the_switch() {
    // The input is 1 over [1.0, 1.3) ms; the delay of 0.25 ms runs out at
    // 1.25 ms, within the step whose end at 1.3 ms already sees the input
    // fall. The time at which the delay runs out is previewed: the switch
    // closes there and opens at the grid point.
    let mut model = timer_switch("interpolated", 0.25e-3);
    model["controls"] = with(
        pulses("u", &[(1e-3, Some(1.3e-3))]),
        json!([{"type": "timer", "name": "y", "input": "u", "delay_s": 0.25e-3}]),
    );
    let run = run_model(&model);
    let (closes, opens) = switchings(&run, "S1");
    assert_eq!(closes.len(), 1, "{closes:?}");
    assert!((closes[0] - 1.25e-3).abs() < 1e-12, "{closes:?}");
    assert_eq!(opens.len(), 1, "{opens:?}");
    assert!((opens[0] - 1.3e-3).abs() < 1e-12, "{opens:?}");
}

#[test]
fn a_latch_set_within_a_step_keeps_the_switch_it_closed() {
    // A triangle from -1 to 1 at 100 Hz peaks at 5 ms, within the step
    // [4.8, 5.1] ms, and lies above 0.99 over [4.975, 5.025] ms. A
    // flip-flop set by that pulse, and a hysteresis whose upper threshold
    // is 0.99, close their switch at 4.975 ms and keep it closed: the
    // pulse that ends within the step is remembered at the grid point.
    let model = json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 3e-4, "end_time_s": 9e-3, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "controlled_switch", "name": "S1", "nodes": ["n1", "n2"], "gate": "latch"},
            {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0},
            {"type": "controlled_switch", "name": "S2", "nodes": ["n1", "n3"], "gate": "band"},
            {"type": "resistor", "name": "R2", "nodes": ["n3", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": [
            {"type": "triangle_wave", "name": "u", "frequency_hz": 100.0, "minimum": -1.0, "maximum": 1.0},
            {"type": "constant", "name": "level", "value": 0.99},
            {"type": "comparator", "name": "set", "inputs": ["u", "level"]},
            {"type": "flip_flop", "name": "latch", "set": "set"},
            {"type": "hysteresis", "name": "band", "input": "u", "lower": -0.995, "upper": 0.99},
        ],
        "outputs": [{"type": "signal", "signal": "latch"}, {"type": "signal", "signal": "band"}],
    });
    let run = run_model(&model);
    for (switch, signal_name) in [("S1", "latch"), ("S2", "band")] {
        let (closes, opens) = switchings(&run, switch);
        assert_eq!(closes.len(), 1, "{switch}: {closes:?}");
        assert!((closes[0] - 4.975e-3).abs() < 1e-9, "{switch}: {closes:?}");
        assert!(opens.is_empty(), "{switch}: {opens:?}");
        // The signal at the grid points: 1 from 5.1 ms on.
        for (t, v) in run.t.iter().zip(signal(&run, signal_name)) {
            assert_eq!(
                v,
                f64::from(u8::from(*t > 5e-3)),
                "{signal_name} at t = {t}"
            );
        }
    }
}

/// The output of a set-reset flip-flop, by its truth table.
fn truth_table(set: bool, reset: bool, set_dominant: bool, before: f64) -> f64 {
    match (set, reset) {
        (true, true) => f64::from(u8::from(set_dominant)),
        (true, false) => 1.0,
        (false, true) => 0.0,
        (false, false) => before,
    }
}

#[test]
fn a_flip_flop_follows_its_truth_table_from_its_initial_output() {
    // Set and reset go through (0,0) (1,0) (0,0) (0,1) (0,0) (1,1) (0,0)
    // (0,1) (1,1), one millisecond each.
    let h = 1e-4;
    let set = [(1e-3, Some(2e-3)), (5e-3, Some(6e-3)), (8e-3, None)];
    let reset = [(3e-3, Some(4e-3)), (5e-3, Some(6e-3)), (7e-3, None)];
    let mut controls = pulses("s", &set);
    controls.extend(pulses("r", &reset));
    let mut names = vec!["s", "r"];
    for (name, dominant, initial) in [
        ("rs0", "reset", 0.0),
        ("rs1", "reset", 1.0),
        ("sr0", "set", 0.0),
        ("sr1", "set", 1.0),
    ] {
        controls.push(
            json!({"type": "flip_flop", "name": name, "set": "s", "reset": "r",
                             "dominant": dominant, "initial_output": initial}),
        );
        names.push(name);
    }
    // Without reset: a latch.
    controls.push(json!({"type": "flip_flop", "name": "latch", "set": "s"}));
    names.push("latch");
    let run = run_model(&blocks(h, 10e-3, Value::Array(controls), &names));
    let (s, r) = (signal(&run, "s"), signal(&run, "r"));
    for (name, set_dominant, initial) in [
        ("rs0", false, 0.0),
        ("rs1", false, 1.0),
        ("sr0", true, 0.0),
        ("sr1", true, 1.0),
    ] {
        let y = signal(&run, name);
        let mut before = initial;
        for k in 0..run.t.len() {
            let expected = truth_table(s[k] >= 0.5, r[k] >= 0.5, set_dominant, before);
            assert_eq!(y[k], expected, "{name} at t = {}", run.t[k]);
            before = expected;
        }
        // The initial output shows until the first set or reset.
        assert_eq!(y[0], initial, "{name}");
        assert_eq!(y[9], initial, "{name}");
    }
    // The latch: 0 until the set at 1 ms, then 1 to the end.
    for (t, v) in run.t.iter().zip(signal(&run, "latch")) {
        assert_eq!(v, f64::from(u8::from(*t >= 1e-3 - 1e-12)), "t = {t}");
    }
}

#[test]
fn hysteresis_switches_at_its_two_thresholds() {
    // A triangle from -1 at t = 0 up to 1 at 5 ms and back: above 0.5
    // after 3.75 ms of each period, below -0.5 after 8.75 ms.
    let h = 1e-4;
    let controls = json!([
        {"type": "triangle_wave", "name": "u", "frequency_hz": 100.0, "minimum": -1.0, "maximum": 1.0},
        {"type": "hysteresis", "name": "y", "input": "u", "lower": -0.5, "upper": 0.5},
        // Within the band from t = 0, the output keeps its initial value.
        {"type": "constant", "name": "zero", "value": 0.0},
        {"type": "hysteresis", "name": "held1", "input": "zero", "lower": -0.5, "upper": 0.5, "initial_output": 1.0},
        {"type": "hysteresis", "name": "held0", "input": "zero", "lower": -0.5, "upper": 0.5},
    ]);
    let run = run_model(&blocks(h, 30e-3, controls, &["u", "y", "held1", "held0"]));
    for (t, y) in run.t.iter().zip(signal(&run, "y")) {
        let phase = (t * 1e3).rem_euclid(10.0);
        let expected = phase > 3.75 && phase <= 8.75;
        assert_eq!(y, f64::from(u8::from(expected)), "t = {t}");
    }
    assert!(signal(&run, "held1").iter().all(|v| *v == 1.0));
    assert!(signal(&run, "held0").iter().all(|v| *v == 0.0));
}

#[test]
fn track_and_hold_keeps_the_input_of_the_grid_point_at_which_hold_rises() {
    let h = 1e-4;
    let mut controls = pulses("hold", &[(2e-3, Some(5e-3))]);
    controls.extend(pulses("hold0", &[(0.0, Some(3e-3))]));
    controls.extend(
        json!([
            {"type": "ramp", "name": "u", "slope_per_s": 1000.0},
            {"type": "sample_hold", "name": "y", "input": "u", "hold": "hold"},
            // Holding from t = 0: the initial output, or the input at t = 0.
            {"type": "sample_hold", "name": "y7", "input": "u", "hold": "hold0", "initial_output": 7.0},
            {"type": "sample_hold", "name": "y0", "input": "u", "hold": "hold0"},
        ])
        .as_array()
        .unwrap()
        .iter()
        .cloned(),
    );
    let run = run_model(&blocks(
        h,
        8e-3,
        Value::Array(controls),
        &["u", "y", "y7", "y0"],
    ));
    let u = signal(&run, "u");
    for (k, t) in run.t.iter().enumerate() {
        let held = *t >= 2e-3 - 1e-12 && *t < 5e-3 - 1e-12;
        let expected = if held { u[20] } else { u[k] };
        assert_eq!(signal(&run, "y")[k], expected, "t = {t}");
        let from_start = *t < 3e-3 - 1e-12;
        assert_eq!(
            signal(&run, "y7")[k],
            if from_start { 7.0 } else { u[k] },
            "t = {t}"
        );
        assert_eq!(
            signal(&run, "y0")[k],
            if from_start { 0.0 } else { u[k] },
            "t = {t}"
        );
    }
    assert!((u[20] - 2.0).abs() < 1e-12);
}

#[test]
fn a_sampler_takes_the_input_at_its_instants_and_holds_it() {
    // A ramp sampled every 0.37 ms from 0.25 ms on: instants between grid
    // points, where the ramp is interpolated exactly. Before the first
    // instant the output is initial_output.
    let h = 1e-4;
    let (period, offset, slope) = (0.37e-3, 0.25e-3, 1000.0);
    let controls = json!([
        {"type": "ramp", "name": "u", "slope_per_s": slope, "initial": 0.5},
        {"type": "sampler", "name": "y", "input": "u", "period_s": period, "offset_s": offset, "initial_output": -1.0},
        // Instants on the grid points: the sine block at those grid points.
        {"type": "sine_wave", "name": "s", "amplitude": 1.0, "frequency_hz": 50.0},
        {"type": "sampler", "name": "ys", "input": "s", "period_s": 1e-3},
    ]);
    let run = run_model(&blocks(h, 10e-3, controls, &["y", "s", "ys"]));
    let y = signal(&run, "y");
    for (k, t) in run.t.iter().enumerate() {
        let expected = if *t < offset {
            -1.0
        } else {
            let n = ((t + 1e-9 * h - offset) / period).floor();
            0.5 + slope * (offset + n * period)
        };
        assert!(
            (y[k] - expected).abs() < 1e-11,
            "t = {t}: {} vs {expected}",
            y[k]
        );
    }
    let (s, ys) = (signal(&run, "s"), signal(&run, "ys"));
    for k in 0..run.t.len() {
        // Every tenth grid point is an instant: the value of the sine there.
        assert_eq!(ys[k], s[10 * (k / 10)], "t = {}", run.t[k]);
    }
}

#[test]
fn a_sampler_with_a_period_far_below_the_time_step_follows_its_input() {
    // The indices of the sampling instants exceed every integer type: the
    // sampler takes the input at every grid point, from the first on.
    let h = 1e-4;
    let controls = json!([
        {"type": "ramp", "name": "u", "slope_per_s": 1000.0, "initial": 0.5},
        {"type": "sampler", "name": "y", "input": "u", "period_s": 1e-40},
    ]);
    let run = run_model(&blocks(h, 2e-3, controls, &["u", "y"]));
    let (u, y) = (signal(&run, "u"), signal(&run, "y"));
    for k in 0..run.t.len() {
        assert!(
            (y[k] - u[k]).abs() < 1e-12,
            "t = {}: {} vs {}",
            run.t[k],
            y[k],
            u[k]
        );
    }
}

#[test]
fn a_derivative_is_exact_for_a_ramp_and_of_second_order_half_a_step_back() {
    let controls = || {
        json!([
            {"type": "ramp", "name": "u", "slope_per_s": 250.0, "initial": 3.0},
            {"type": "derivative", "name": "du", "input": "u", "initial_output": 9.0},
            {"type": "sine_wave", "name": "s", "amplitude": 2.0, "frequency_hz": 50.0},
            {"type": "derivative", "name": "ds", "input": "s"},
        ])
    };
    let w = 2.0 * PI * 50.0;
    let errors = |h: f64| {
        let run = run_model(&blocks(h, 20e-3, controls(), &["du", "ds"]));
        let du = signal(&run, "du");
        assert_eq!(du[0], 9.0);
        for v in &du[1..] {
            assert!((v - 250.0).abs() < 1e-9, "{v}");
        }
        let ds = signal(&run, "ds");
        assert_eq!(ds[0], 0.0);
        let half_back = (1..run.t.len())
            .map(|k| (ds[k] - 2.0 * w * (w * (run.t[k] - h / 2.0)).cos()).abs())
            .fold(0.0, f64::max);
        let at_grid = (1..run.t.len())
            .map(|k| (ds[k] - 2.0 * w * (w * run.t[k]).cos()).abs())
            .fold(0.0, f64::max);
        (half_back, at_grid)
    };
    let (coarse, fine) = (errors(1e-4), errors(0.5e-4));
    let ratio = coarse.0 / fine.0;
    assert!((3.9..4.1).contains(&ratio), "{coarse:?} {fine:?}");
    // At the grid point itself the difference is of first order.
    let ratio = coarse.1 / fine.1;
    assert!((1.9..2.1).contains(&ratio), "{coarse:?} {fine:?}");
}

/// The grid points at which the logical signals `a` and `b` differ lie next
/// to a change of `a`, and `a` and `b` change as often.
fn same_within_a_step(t: &[f64], a: &[f64], b: &[f64], what: &str) {
    let changes = |y: &[f64]| y.windows(2).filter(|w| w[0] != w[1]).count();
    assert_eq!(changes(a), changes(b), "{what}");
    assert!(changes(a) > 0, "{what}");
    for k in 0..a.len() {
        if a[k] != b[k] {
            let next_to_change =
                (k > 0 && a[k - 1] != a[k]) || (k + 1 < a.len() && a[k + 1] != a[k]);
            assert!(
                next_to_change,
                "{what} at t = {}: {} vs {}",
                t[k], a[k], b[k]
            );
        }
    }
}

#[test]
fn the_blocks_give_what_the_integrator_substitutes_of_issue_83_gave() {
    // Before the blocks, the case study of #83 built them from an integrator
    // with limits that a large gain drives to one of them within a step:
    // the on-delay timer counts the time with the input true (gain 1) and
    // falls back at once (gain -1e6), within [0, T + 1], and trips at T; the
    // latch and the hysteresis drive [0, 1] with +-1e7 and compare with 0.5.
    // The blocks give the same signals, within one step, for time steps ten
    // times apart.
    let delay = 2.5e-3;
    let input = [(1e-3, Some(2e-3)), (4e-3, Some(9e-3)), (11e-3, None)];
    let set = [(2e-3, Some(2.5e-3)), (12e-3, Some(13e-3))];
    let reset = [(6e-3, Some(7e-3))];
    for h in [1e-4, 1e-5] {
        let mut controls = pulses("c", &input);
        controls.extend(pulses("s", &set));
        controls.extend(pulses("r", &reset));
        let more = json!([
            {"type": "timer", "name": "timer", "input": "c", "delay_s": delay},
            {"type": "expression", "name": "count_in", "inputs": ["c"],
             "expression": "(c > 0.5) - (c <= 0.5) * 1e6"},
            {"type": "integrator", "name": "count", "input": "count_in", "minimum": 0.0, "maximum": delay + 1.0},
            {"type": "expression", "name": "timer_sub", "inputs": ["count"], "expression": format!("count >= {delay} - 1e-12")},
            {"type": "flip_flop", "name": "latch", "set": "s", "reset": "r"},
            {"type": "expression", "name": "latch_in", "inputs": ["s", "r"],
             "expression": "(s > 0.5) * 1e7 - (r > 0.5) * 1e7"},
            {"type": "integrator", "name": "latch_x", "input": "latch_in", "minimum": 0.0, "maximum": 1.0},
            {"type": "expression", "name": "latch_sub", "inputs": ["latch_x"], "expression": "latch_x > 0.5"},
            // Hysteresis on a triangle from -1 to 1 at 100 Hz.
            {"type": "triangle_wave", "name": "u", "frequency_hz": 100.0, "minimum": -1.0, "maximum": 1.0},
            {"type": "hysteresis", "name": "band", "input": "u", "lower": -0.5, "upper": 0.5},
            {"type": "expression", "name": "band_in", "inputs": ["u"],
             "expression": "(u > 0.5) * 1e7 - (u < -0.5) * 1e7"},
            {"type": "integrator", "name": "band_x", "input": "band_in", "minimum": 0.0, "maximum": 1.0},
            {"type": "expression", "name": "band_sub", "inputs": ["band_x"], "expression": "band_x > 0.5"},
        ]);
        let names = [
            "timer",
            "timer_sub",
            "latch",
            "latch_sub",
            "band",
            "band_sub",
        ];
        let run = run_model(&blocks(h, 15e-3, with(controls, more), &names));
        for pair in names.chunks(2) {
            let (a, b) = (signal(&run, pair[0]), signal(&run, pair[1]));
            same_within_a_step(&run.t, &a, &b, &format!("{} with h = {h}", pair[0]));
        }
    }
}

fn error_codes(model: &Value) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = diagnostics(model)
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect();
    codes.sort_unstable();
    codes
}

#[test]
fn the_parameters_of_the_blocks_are_checked() {
    let model = |block: Value| {
        blocks(
            1e-4,
            1e-3,
            json!([{"type": "constant", "name": "u", "value": 1.0}, block]),
            &[],
        )
    };
    for (block, code) in [
        (
            json!({"type": "timer", "name": "y", "input": "u", "delay_s": -1e-3}),
            "E130",
        ),
        (
            json!({"type": "flip_flop", "name": "y", "set": "u", "initial_output": 0.5}),
            "E130",
        ),
        (
            json!({"type": "hysteresis", "name": "y", "input": "u", "lower": 1.0, "upper": 1.0}),
            "E132",
        ),
        (
            json!({"type": "hysteresis", "name": "y", "input": "u", "lower": 0.0, "upper": 1.0, "initial_output": 2.0}),
            "E130",
        ),
        (
            json!({"type": "sample_hold", "name": "y", "input": "u", "hold": "missing"}),
            "E170",
        ),
        (
            json!({"type": "sampler", "name": "y", "input": "u", "period_s": 0.0}),
            "E130",
        ),
        (
            json!({"type": "sampler", "name": "y", "input": "u", "period_s": 1e-3, "offset_s": -1.0}),
            "E130",
        ),
    ] {
        assert_eq!(error_codes(&model(block.clone())), [code], "{block}");
    }
    // A model of version 0.13 does not have the blocks.
    for block in [
        json!({"type": "timer", "name": "y", "input": "u", "delay_s": 1e-3}),
        json!({"type": "flip_flop", "name": "y", "set": "u"}),
        json!({"type": "hysteresis", "name": "y", "input": "u", "lower": 0.0, "upper": 1.0}),
        json!({"type": "sample_hold", "name": "y", "input": "u", "hold": "u"}),
        json!({"type": "sampler", "name": "y", "input": "u", "period_s": 1e-3}),
        json!({"type": "derivative", "name": "y", "input": "u"}),
    ] {
        let mut m = model(block.clone());
        m["version"] = json!("0.13");
        assert_eq!(error_codes(&m), ["E102"], "{block}");
    }
}
