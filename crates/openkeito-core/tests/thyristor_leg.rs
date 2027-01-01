//! The two arms of a leg: a capacitor takes the current of the upper thyristor
//! away while the lower one is fired within the same step (#397). A switch puts
//! the capacitor beside the upper arm. When its discharge ends the current there
//! before the lower gate comes on, the arms never conduct together; when the gate
//! is first, the source feeds both arms to the end of the run.

mod common;

use common::{run_model, run_whole_switching, Run};
use serde_json::{json, Value};

const H: f64 = 1e-5;
const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

/// The leg between 200 V and gnd with 10 ohm and 2 mH at `o`.
#[derive(Clone, Copy)]
struct Leg {
    load_a: f64,
    /// The coil behind which the capacitor, charged to 200 V, takes the current.
    coil_h: f64,
    capacitor_f: f64,
    turn_off_steps: f64,
    /// The end of the upper gate, the switch and the start of the lower gate, in steps.
    times: [f64; 3],
}

/// 4 A, taken over within some 0.4 ns; the capacitor is empty after 0.5 us. The
/// upper arm carries its current again long before the end of a trial step.
const LIGHT: Leg = Leg {
    load_a: 4.0,
    coil_h: 2e-8,
    capacitor_f: 1e-8,
    turn_off_steps: 0.0,
    times: [10.07, 10.114, 10.131],
};

/// As `LIGHT`, with the capacitor empty after 0.005 of a step.
const LIGHTER: Leg = Leg {
    coil_h: 2e-9,
    capacitor_f: 1e-9,
    ..LIGHT
};

/// 20 A, taken over within 0.2 us (0.02 of a step); the capacitor is empty after 0.1
/// of a step. Neither the longest nor the shortest trial step ends the current.
const BETWEEN: Leg = Leg {
    capacitor_f: 1e-7,
    ..SLOW
};

/// 20 A, taken over within 0.2 us (0.02 of a step); the capacitor holds the upper
/// arm in reverse for a step.
const SLOW: Leg = Leg {
    load_a: 20.0,
    coil_h: 2e-6,
    capacitor_f: 1e-6,
    turn_off_steps: 0.0,
    times: [10.07, 10.114, 10.164],
};

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

fn coil(name: &str, a: &str, b: &str, h: f64, i: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": h, "initial_current_a": i})
}

fn capacitor(name: &str, a: &str, b: &str, c: f64, v: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": c, "initial_voltage_v": v})
}

fn source(name: &str, a: &str, v: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"], "waveform": {"type": "dc", "value": v}})
}

fn switch(name: &str, a: &str, b: &str, at: f64) -> Value {
    json!({"type": "switch", "name": name, "nodes": [a, b], "close_time_s": at * H})
}

fn thyristor(name: &str, a: &str, b: &str, gate: &str, turn_off_steps: f64) -> Value {
    json!({"type": "thyristor", "name": name, "nodes": [a, b], "gate": gate, "turn_off_time_s": turn_off_steps * H})
}

fn diode(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "diode", "name": name, "nodes": [a, b]})
}

/// A model of `components` whose upper gate is on up to `upper_off` and whose lower
/// gate comes on at `lower_on` (in steps). `divided`: a circuit of its own behind a
/// line, so that the run has more than one part.
fn model(
    mut components: Vec<Value>,
    [upper_off, lower_on]: [f64; 2],
    method: &str,
    switching: &str,
    divided: bool,
) -> Value {
    if divided {
        components.extend([
            source("EX", "x1", 1.0),
            json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
                "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                    "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
            resistor("RX", "x2", "gnd", 300.0),
        ]);
    }
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 20.0 * H, "method": method,
            "switching": switching, "partitioning": "every_line"},
        "components": components,
        "controls": [
            {"type": "step", "name": "g1", "time_s": upper_off * H, "before": 1.0, "after": 0.0},
            {"type": "step", "name": "g2", "time_s": lower_on * H, "before": 0.0, "after": 1.0},
        ],
        "outputs": [{"type": "branch_current", "component": "T1"}]})
}

fn leg(l: &Leg) -> Vec<Value> {
    vec![
        source("E", "s", 200.0),
        resistor("RE", "s", "s1", 0.02),
        coil("LE", "s1", "p", 2e-8, 0.0),
        thyristor("T1", "p", "o", "g1", l.turn_off_steps),
        thyristor("T2", "o", "gnd", "g2", 0.0),
        resistor("RO", "o", "l", 10.0),
        coil("LO", "l", "gnd", 2e-3, l.load_a),
        capacitor("CC", "cx", "p", l.capacitor_f, 200.0),
        coil("LC", "cx", "cy", l.coil_h, 0.0),
        resistor("RC", "cy", "cz", 0.01),
        switch("S1", "cz", "o", l.times[1]),
    ]
}

/// The runs with both methods, over the whole circuit, in parts, and in parts
/// with the steps that have actions solved over the whole circuit.
fn runs(components: &[Value], gates: [f64; 2]) -> Vec<(String, Run)> {
    let mut all = Vec::new();
    for method in METHODS {
        let of = |divided| model(components.to_vec(), gates, method, "interpolated", divided);
        all.push((format!("{method}, whole"), run_model(&of(false))));
        let parts = run_model(&of(true));
        assert!(parts.stats.switching_by_parts);
        all.push((format!("{method}, parts"), parts));
        let together = run_whole_switching(&of(true));
        all.push((format!("{method}, together"), together));
    }
    all
}

fn leg_runs(l: &Leg) -> Vec<(String, Run)> {
    runs(&leg(l), [l.times[0], l.times[2]])
}

/// When `name` closed and opened, in steps.
fn times(run: &Run, name: &str) -> (Vec<f64>, Vec<f64>) {
    let of = |close: bool| {
        let events = run.stats.events.iter().filter(|e| e.component == name);
        let kind = events.filter(|e| e.action.starts_with("clo") == close);
        kind.map(|e| e.time_s / H).collect()
    };
    (of(true), of(false))
}

/// The upper arm went out between the switch and the lower gate, and stayed out.
fn went_out(run: &Run, what: &str, [_, at, lower_on]: [f64; 3]) {
    let (on, off) = times(run, "T1");
    assert_eq!((on.len(), off.len()), (1, 1), "{what}: {on:?} {off:?}");
    assert!(off[0] >= at - 1e-6 && off[0] <= lower_on, "{what}: {off:?}");
    let last = run.rows.last().unwrap()[0];
    assert!(last.abs() < 0.1, "{what}: {last} A at the end");
}

/// Both arms conduct at the end.
fn short(run: &Run, what: &str) {
    let last = run.rows.last().unwrap()[0];
    assert!(last > 1000.0, "{what}: {last} A at the end");
}

#[test]
fn a_reversal_shorter_than_the_trial_step_puts_a_thyristor_out() {
    // A gate soon after the switch shortens the trial step by itself, a late one does not.
    for (name, l) in [("light", LIGHT), ("lighter", LIGHTER), ("between", BETWEEN)] {
        for lower_on in [l.times[2], 10.9] {
            let mut l = l;
            l.times[2] = lower_on;
            for (what, run) in leg_runs(&l) {
                went_out(&run, &format!("{what}, {name}, {lower_on}"), l.times);
            }
        }
    }
}

#[test]
fn a_thyristor_that_its_gate_fires_goes_on_after_a_short_reversal() {
    // The upper gate is on: whatever the discharge does, the lower arm short-circuits it.
    let mut l = LIGHT;
    l.times[0] = 15.0;
    for (what, run) in leg_runs(&l) {
        short(&run, &what);
    }
}

/// The gate of the upper arm is on all the time: it conducts on through reversals of
/// 0.0019 to 0.17 of a step, and does not wait for a forward voltage a step later.
#[test]
fn a_thyristor_whose_gate_is_on_is_not_asked() {
    for capacitor_f in [1e-9, 1e-8, 1e-7] {
        let mut l = LIGHTER;
        l.capacitor_f = capacitor_f;
        l.times = [30.0, 10.114, 31.0];
        for (what, run) in leg_runs(&l) {
            assert_eq!(times(&run, "T1").1.len(), 0, "{what}, {capacitor_f}");
            // 200 V on 10 ohm and 2 mH from 4 A, over 200 us.
            let exact = 20.0 - 16.0 * (-1.0f64).exp();
            let last = run.rows.last().unwrap()[0];
            assert!(
                (last - exact).abs() < 0.05,
                "{what}, {capacitor_f}: {last} A"
            );
        }
    }
}

/// The current of the upper arm ends 0.02 of a step after the switch. A lower gate
/// before that finds the upper arm conducting: a short circuit, that a trial step
/// which reaches beyond the gate, or beyond the end of the current, must not hide.
#[test]
fn a_lower_gate_before_the_current_zero_short_circuits_the_leg() {
    for after in [0.002, 0.005, 0.01] {
        let mut l = SLOW;
        l.times[2] = l.times[1] + after;
        for (what, run) in leg_runs(&l) {
            short(&run, &format!("{what}, {after}"));
        }
    }
    for after in [0.05, 0.3] {
        let mut l = SLOW;
        l.times[2] = l.times[1] + after;
        for (what, run) in leg_runs(&l) {
            went_out(&run, &format!("{what}, {after}"), l.times);
        }
    }
}

/// As above, with a switch in the place of the lower arm: its time is a command, too.
#[test]
fn a_switch_before_the_current_zero_short_circuits_the_leg() {
    for (after, shorts) in [(0.01, true), (0.05, false)] {
        let at = SLOW.times[1] + after;
        let mut components = leg(&SLOW);
        components[4] = switch("T2", "o", "gnd", at);
        for (what, run) in runs(&components, [SLOW.times[0], 15.0]) {
            if shorts {
                short(&run, &what);
            } else {
                went_out(&run, &what, [SLOW.times[0], SLOW.times[1], at]);
            }
        }
    }
}

/// The lower gate is a pulse of a carrier that starts before the end of the current of
/// the upper arm and is over at the end of the trial step.
#[test]
fn a_pulse_before_the_current_zero_short_circuits_the_leg() {
    let (from, to) = (SLOW.times[1] + 0.01, SLOW.times[1] + 0.03);
    // A triangle from 0 to 1 whose only top in the run is in the middle of the pulse.
    let period = from + to;
    for method in METHODS {
        for divided in [false, true] {
            let mut m = model(
                leg(&SLOW),
                [SLOW.times[0], 15.0],
                method,
                "interpolated",
                divided,
            );
            m["controls"] = json!([
                {"type": "step", "name": "g1", "time_s": SLOW.times[0] * H, "before": 1.0, "after": 0.0},
                {"type": "triangle_wave", "name": "carrier", "frequency_hz": 1.0 / (period * H),
                    "minimum": 0.0, "maximum": 1.0},
                {"type": "constant", "name": "level", "value": 2.0 * from / period},
                {"type": "comparator", "name": "g2", "inputs": ["carrier", "level"]},
            ]);
            let run = run_model(&m);
            short(&run, &format!("{method}, {divided}"));
        }
    }
}

/// The lower gate comes from a timer that counts from the instant of its input. Its
/// input changes after the switch and the delay ends within the trial step, so that
/// the gate shows in the signals only once the timer has taken the change in. The
/// current of the upper arm ends 0.02 of a step after the switch (20 A, 2 uH, 200 V):
/// a gate before that is a short circuit, one after it finds the arm out.
#[test]
fn a_timer_whose_input_changes_after_the_switch_gives_a_command_too() {
    // The input stays on, or is a pulse of a carrier (up to `to`, in steps after the
    // switch) that is over at the end of the longer trial steps.
    for to in [None, Some(0.06)] {
        for (from, after) in [(0.002, 0.005), (0.002, 0.01), (0.007, 0.01), (0.007, 0.05)] {
            let switch = SLOW.times[1];
            let input = match to {
                None => json!([
                    {"type": "step", "name": "u", "time_s": (switch + from) * H, "before": 0.0, "after": 1.0},
                ]),
                Some(to) => {
                    // A triangle from 0 to 1 whose only top in the run is in the middle.
                    let period = 2.0 * switch + from + to;
                    json!([
                        {"type": "triangle_wave", "name": "carrier", "frequency_hz": 1.0 / (period * H),
                            "minimum": 0.0, "maximum": 1.0},
                        {"type": "constant", "name": "level", "value": 2.0 * (switch + from) / period},
                        {"type": "comparator", "name": "u", "inputs": ["carrier", "level"]},
                    ])
                }
            };
            for (method, divided) in METHODS.iter().flat_map(|m| [(*m, false), (*m, true)]) {
                let gates = [SLOW.times[0], 15.0];
                let mut m = model(leg(&SLOW), gates, method, "interpolated", divided);
                let controls = m["controls"].as_array_mut().unwrap();
                controls.truncate(1);
                controls.extend(input.as_array().unwrap().iter().cloned());
                controls.push(
                    json!({"type": "timer", "name": "g2", "input": "u", "mode": "on_delay",
                    "delay_s": (after - from) * H, "count_from": "instant"}),
                );
                let run = run_model(&m);
                let what = format!("{method}, {divided}, {to:?}, {from}, {after}");
                // Only the search over the whole circuit asks the timers.
                assert!(!run.stats.switching_by_parts, "{what}");
                if after < 0.02 {
                    short(&run, &what);
                } else {
                    went_out(&run, &what, [SLOW.times[0], switch, switch + after]);
                }
            }
        }
    }
}

/// The turn-off time counts from the end of the current, 0.02 of a step after the
/// switch, not from the switch: the lower gate comes just within it, and its arm
/// puts a forward voltage on the upper one.
#[test]
fn the_turn_off_time_counts_from_the_end_of_the_current() {
    for (turn_off_steps, after) in [(0.05, 0.057), (0.2, 0.207)] {
        let mut l = SLOW;
        l.turn_off_steps = turn_off_steps;
        l.times[2] = l.times[1] + after;
        for (what, run) in leg_runs(&l) {
            short(&run, &format!("{what}, {turn_off_steps}"));
        }
        l.times[2] = l.times[1] + turn_off_steps + 0.1;
        for (what, run) in leg_runs(&l) {
            went_out(&run, &format!("{what}, {turn_off_steps}"), l.times);
        }
    }
}

/// The end of the current is known to much less than the length of the trial steps
/// between which it lies: with a lower gate 0.004 of a step before the end of the
/// turn-off time the arms conduct together, and 0.006 after it they do not. (The
/// current ends 0.0202 of a step after the switch: a run with a step of 1/1000.)
#[test]
fn the_end_of_the_current_lies_on_a_line_between_the_trial_steps() {
    for turn_off_steps in [0.02, 0.05, 0.2] {
        let mut l = SLOW;
        l.turn_off_steps = turn_off_steps;
        l.times[2] = l.times[1] + turn_off_steps + 0.016;
        for (what, run) in leg_runs(&l) {
            short(&run, &format!("{what}, {turn_off_steps}"));
        }
        l.times[2] = l.times[1] + turn_off_steps + 0.026;
        for (what, run) in leg_runs(&l) {
            went_out(&run, &format!("{what}, {turn_off_steps}"), l.times);
        }
    }
}

/// The voltage of the capacitor turns 0.0019 of a step after the switch and puts a
/// forward voltage on the upper arm: within its turn-off time it conducts again.
#[test]
fn a_reversal_within_the_turn_off_time_does_not_put_a_thyristor_out() {
    for (turn_off_steps, goes_out) in [(0.1, false), (0.002, false), (0.0005, true)] {
        let mut l = LIGHTER;
        l.turn_off_steps = turn_off_steps;
        l.times[2] = l.times[1] + 0.3;
        for (what, run) in leg_runs(&l) {
            if goes_out {
                went_out(&run, &what, l.times);
            } else {
                short(&run, &what);
            }
        }
    }
}

/// A first capacitor takes the current away for 0.005 of a step, less than the turn-off
/// time: the upper arm conducts on. A second one does so for 0.1 of a step, 0.02 of a step
/// after the first and so within the turn-off time counted from there: it puts the arm out.
#[test]
fn a_second_reversal_within_the_turn_off_time_puts_a_thyristor_out() {
    let l = Leg {
        load_a: 20.0,
        coil_h: 2e-9,
        capacitor_f: 5e-9,
        turn_off_steps: 0.05,
        times: [10.07, 10.114, 10.714],
    };
    let mut components = leg(&l);
    components.extend([
        capacitor("CC2", "dx", "p", 1e-7, 200.0),
        coil("LC2", "dx", "dy", 2e-9, 0.0),
        resistor("RC2", "dy", "dz", 0.01),
        switch("S2", "dz", "o", 10.134),
    ]);
    for (what, run) in runs(&components, [l.times[0], l.times[2]]) {
        let last = run.rows.last().unwrap()[0];
        assert!(last.abs() < 0.1, "{what}: {last} A at the end");
    }
}

/// The contacts put the source on the leg and the capacitor across the upper arm at the
/// same instant; the diode carries the load current. The capacitor swings back within
/// the turn-off time of the upper arm, which conducts on: the lower gate, 0.035 of a
/// step after the contacts, short-circuits the leg. A trial step ends the current of
/// the upper arm there only when it is shorter than the reversal. The branch of SQ
/// makes the condition of the matrix so bad that no zero is placed within 0.05 of a
/// step of the contacts: put out there, the thyristor would not conduct again.
#[test]
fn a_reversal_shorter_than_the_turn_off_time_leaves_a_short_circuit() {
    let components = [
        source("E", "s", 500.0),
        switch("S1", "s", "s1", 10.0),
        coil("LE", "s1", "p", 7e-8, 0.0),
        resistor("RP", "p", "gnd", 5000.0),
        thyristor("T1", "p", "o", "g1", 0.03),
        thyristor("T2", "o", "gnd", "g2", 0.0),
        diode("D2", "gnd", "o"),
        resistor("RO", "o", "l", 7.0),
        coil("LO", "l", "m", 4e-3, 40.0),
        source("EM", "m", -200.0),
        capacitor("CC", "cx", "p", 1e-8, 70.0),
        coil("LC", "cx", "cy", 2e-9, 0.0),
        resistor("RC", "cy", "cz", 0.02),
        switch("S2", "cz", "o", 10.0),
        resistor("RW", "o", "qa", 1e6),
        switch("SQ", "qa", "qb", 1.0),
        resistor("RQ", "qb", "qc", 1e-6),
        capacitor("CQ", "qc", "gnd", 1e-11, 0.0),
    ];
    for (what, run) in runs(&components, [7.46, 10.035]) {
        short(&run, &what);
    }
}

/// 20 A, taken over within 0.4 ns; the capacitor is empty after 5e-4 of a step. A trial
/// step of 1e-3 of a step does not end the current: they have to go down to 1e-4.
#[test]
fn a_reversal_of_some_nanoseconds_puts_a_thyristor_out() {
    let mut l = LIGHTER;
    l.load_a = 20.0;
    for coil_h in [2e-9, 4e-9] {
        l.coil_h = coil_h;
        for (what, run) in leg_runs(&l) {
            went_out(&run, &format!("{what}, {coil_h}"), l.times);
        }
    }
}

/// The commutating current passes a second capacitor and coil, and the current of the
/// upper arm falls slowly at first: the shortest trial step alone would let it last some
/// times longer than the step. It ends within the step (with 1/500 of the step, too).
#[test]
fn a_current_that_falls_slowly_at_first_puts_a_thyristor_out() {
    for after in [0.15, 0.3, 0.6] {
        let mut l = SLOW;
        (l.coil_h, l.capacitor_f) = (1e-8, 5e-8);
        l.times[2] = l.times[1] + after;
        let mut components = leg(&l);
        components[10] = switch("S1", "cz", "m", l.times[1]);
        components.extend([
            capacitor("CM", "m", "p", 1.5e-7, 0.0),
            coil("LM", "m", "m1", 6e-8, 0.0),
            resistor("RM", "m1", "o", 0.01),
        ]);
        for (what, run) in runs(&components, [l.times[0], l.times[2]]) {
            went_out(&run, &format!("{what}, {after}"), l.times);
        }
    }
}

/// The current of the upper arm ends 0.02 of a step after the switch, and the lower gate,
/// 0.04 after it, comes within the turn-off time of 0.03: a short circuit. Beside `island`
/// the trial steps that end before the gate cannot be solved. The next longer one ends 0.055
/// of a step after the switch: after the turn-off time, but too soon after it to show
/// that the thyristor has recovered. A trial to the end of the step would show it, wrongly.
#[test]
fn the_shortest_trial_step_that_can_be_solved_keeps_the_turn_off_time() {
    let mut l = SLOW;
    l.turn_off_steps = 0.03;
    l.times[2] = l.times[1] + 0.04;
    let mut components = leg(&l);
    components.extend(common::island("s", H));
    for (what, run) in runs(&components, [l.times[0], l.times[2]]) {
        short(&run, &what);
    }
}

/// Beside `island` no short part of a step can be solved, and so no short trial step
/// before the lower gate. The states are settled with a longer one then: the run does
/// not stop.
#[test]
fn a_trial_step_that_cannot_be_solved_does_not_stop_the_run() {
    let mut l = LIGHT;
    l.times[2] = l.times[1] + 0.03;
    let mut components = leg(&l);
    components.extend(common::island("s", H));
    for (what, run) in runs(&components, [l.times[0], l.times[2]]) {
        assert_eq!(times(&run, "T2").0.len(), 1, "{what}");
    }
}

/// The upper arm feeds a load of 8 A from a small capacitor, with the source still off;
/// the lower gate is on, but the voltage at `o` is negative. The switch brings the
/// source: the lower arm fires 0.02 of a step later, when that voltage turns, and the
/// upper one conducts on. A long trial step fires the lower arm at the switch, and
/// from there a short one takes the load current away from the upper arm.
#[test]
fn an_arm_that_a_long_trial_step_fires_does_not_put_the_other_out() {
    let components = [
        source("E", "s", 450.0),
        switch("S1", "s", "s1", 1.0),
        coil("LE", "s1", "p", 2.5e-7, 0.0),
        capacitor("CD", "p", "gnd", 4e-7, -20.0),
        resistor("RP", "p", "gnd", 500.0),
        thyristor("T1", "p", "o", "g1", 0.0),
        thyristor("T2", "o", "gnd", "g2", 0.0),
        resistor("RO", "o", "l", 3.0),
        coil("LO", "l", "gnd", 7e-4, 8.0),
        resistor("RS", "o", "os", 20.0),
        capacitor("CS", "os", "gnd", 3e-8, -20.0),
    ];
    for (what, run) in runs(&components, [0.99, 0.996]) {
        short(&run, &what);
        assert_eq!(times(&run, "T1").1.len(), 0, "{what}");
    }
}

/// A breaker of two thyristors, fired all the time, bypasses a charging resistor with
/// a breaker of its own, whose gates are off by now. When the load current reverses,
/// the other thyristor of the bypass is fired at once, and the millivolts across it
/// drive a reverse current below the tolerance through the resistor. The thyristor
/// there goes out at that instant all the same.
#[test]
fn a_thyristor_beside_a_fired_one_goes_out_with_a_current_below_the_tolerance() {
    let mut e = source("E", "s", 0.0);
    e["waveform"] = json!({"type": "sine", "amplitude": 1e5, "frequency_hz": 1.0 / (20.8 * H)});
    let components = [
        e,
        resistor("RS", "s", "a", 1.0),
        thyristor("T1", "a", "b", "on", 0.0),
        thyristor("T2", "b", "a", "on", 0.0),
        resistor("RC", "a", "c", 500.0),
        thyristor("T3", "c", "b", "g1", 0.0),
        thyristor("T4", "b", "c", "g1", 0.0),
        resistor("RL", "b", "l", 100.0),
        coil("LL", "l", "gnd", 1e-2, 0.0),
    ];
    for method in METHODS {
        for divided in [false, true] {
            let mut m = model(
                components.to_vec(),
                [5.0, 0.0],
                method,
                "interpolated",
                divided,
            );
            m["controls"][1] = json!({"type": "constant", "name": "on", "value": 1.0});
            let run = run_model(&m);
            let (off, of_the_bypass) = (times(&run, "T3").1, times(&run, "T1").1);
            assert_eq!(off.len(), 1, "{method}, {divided}: {off:?}");
            assert_eq!(off, of_the_bypass, "{method}, {divided}");
        }
    }
}

/// A gap that has to wait for a diode (ADR 0025): the elements are asked again with
/// shorter trial steps with `grid`, too. The thyristors are not: nothing places the
/// zero of their current within the step. Nor does a gate within the step shorten
/// the trial step, because it acts at the grid point.
#[test]
fn with_grid_a_thyristor_is_put_out_by_the_whole_trial_step_only() {
    let waiting_gap = [
        source("EB", "b0", 100.0),
        json!({"type": "diode", "name": "DB", "nodes": ["b", "b0"]}),
        resistor("RB", "b", "gnd", 1e4),
        source("EH", "h0", 300.0),
        resistor("RH", "h0", "h", 1.0),
        switch("SH", "h", "b", 10.0),
        json!({"type": "nonlinear_resistor", "name": "GB", "nodes": ["b", "gnd"],
            "sparkover_voltage_v": 200.0,
            "characteristic": {"type": "table", "voltage_v": [50.0, 100.0, 200.0],
                "current_a": [1e-3, 1.0, 100.0], "symmetric": true}}),
        resistor("RL", "b", "o", 1e6),
    ];
    for method in METHODS {
        for divided in [false, true] {
            let what = format!("{method}, {divided}");
            let mut l = LIGHT;
            l.times = [9.0, 10.0, 12.0];
            let mut components = leg(&l);
            components.extend(waiting_gap.clone());
            let run = run_model(&model(components, [9.0, 12.0], method, "grid", divided));
            short(&run, &what);
            // The lower gate at the switch, or within the step after it.
            for lower_on in [10.0, 10.01] {
                let mut l = SLOW;
                l.times = [9.0, 10.0, lower_on];
                let run = run_model(&model(leg(&l), [9.0, lower_on], method, "grid", divided));
                assert_eq!(times(&run, "T1").1, [10.0], "{what}, {lower_on}");
            }
        }
    }
}

/// A thyristor whose gate is off feeds 10 ohm and a coil in two pieces with 0.1 uohm
/// between them, and a contact beside it closes within a step. Inductances alone hold the
/// two ends of that resistance, so that t = 0+ is solved by sums, and from then on a
/// refused matrix ends the run (E208): that of the shorter trial steps is. They are
/// not asked for there.
#[test]
fn in_a_part_solved_by_sums_a_thyristor_is_not_asked() {
    let of = |between: f64| {
        vec![
            source("E", "s", 100.0),
            thyristor("T1", "s", "a", "g1", 0.0),
            resistor("R", "a", "l", 10.0),
            coil("L1", "l", "m1", 5e-4, 5.0),
            resistor("RM", "m1", "m2", between),
            coil("L2", "m2", "gnd", 5e-4, 5.0),
            switch("S", "s", "b", 4.5),
            resistor("RB", "b", "gnd", 100.0),
        ]
    };
    // 1 mohm, which needs no sums, is 1e-4 of the 10 ohm.
    let wide = runs(&of(1e-3), [2.0, 100.0]);
    for between in [1e-7, 1e-8] {
        for ((what, run), (_, wide)) in runs(&of(between), [2.0, 100.0]).iter().zip(&wide) {
            for (k, (a, b)) in run.rows.iter().zip(&wide.rows).enumerate() {
                assert!(
                    (a[0] - b[0]).abs() < 1e-3,
                    "{what}, {between}, {k}: {a:?}, {b:?}"
                );
            }
        }
    }
}

/// The leg of `LIGHT`, and at the far end of a line a part that t = 0+ solves by sums.
/// Solved part by part, the upper arm is asked and goes out. Solved over the whole
/// circuit, the matrix of the other part would be asked for as well, and the upper arm
/// conducts on: a limit, without a warning.
#[test]
fn beside_a_part_solved_by_sums_a_thyristor_is_asked_part_by_part() {
    let mut components = leg(&LIGHT);
    components.extend([
        json!({"type": "bergeron_line", "name": "LZ", "nodes": [["s"], ["z"]], "length_km": 60.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        resistor("RZ", "z", "z0", 10.0),
        coil("Z1", "z0", "z1", 5e-4, 0.0),
        resistor("ZM", "z1", "z2", 1e-7),
        coil("Z2", "z2", "z3", 5e-4, 0.0),
        resistor("ZR", "z3", "gnd", 10.0),
    ]);
    let [upper_off, _, lower_on] = LIGHT.times;
    let gates = [upper_off, lower_on];
    for method in METHODS {
        let m = model(components.clone(), gates, method, "interpolated", false);
        let parts = run_model(&m);
        assert!(parts.stats.switching_by_parts, "{method}");
        went_out(&parts, method, LIGHT.times);
        let together = run_whole_switching(&m);
        assert!(!together.stats.switching_by_parts, "{method}");
        short(&together, method);
        assert!(together.stats.warnings.is_empty(), "{method}");
    }
}
