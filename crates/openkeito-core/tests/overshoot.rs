//! A current that is cut, or a voltage that is discharged, within a small
//! part of a step beside an element that lets it pass one way only. The
//! equation of the one state is autonomous and holds 0 (or the voltage of
//! the other side) as an equilibrium, so its sign cannot change: whatever
//! the resistances are, the state ends at the equilibrium and stays there.

mod common;

use common::one_way::{
    cut, diode, errors, handover, model, run, table_diode, whole_and_in_a_part, H, SWITCHINGS,
};
use common::{try_run, Run};
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

#[test]
fn a_current_that_a_switch_cuts_does_not_turn_round() {
    // Time constants of the decay: 2 ns, 2 us and 5 us. Without the short
    // parts -14.1 A (table) and -1.75 A (diode, 5 kohm) flowed on.
    for method in METHODS {
        for switching in SWITCHINGS {
            for open in [3e-5, 3.4e-5] {
                for beside in [1e9, 5e3, 2e3] {
                    for one_way in [table_diode("a", "b"), diode("a", "b")] {
                        let what = format!("{method} {switching} {open} {beside} {one_way}");
                        let out = run(&cut(method, open, one_way, beside), switching);
                        for (t, row) in out.t.iter().zip(&out.rows) {
                            assert!(row[0] > -1e-2, "{what}: {} A at {t}", row[0]);
                        }
                        let last = out.rows.last().unwrap()[0];
                        assert!(last.abs() < 1e-2, "{what}: {last} A at the end");
                    }
                }
            }
        }
    }
}

#[test]
fn a_small_rest_of_a_large_current_that_a_switch_cuts_does_not_turn_round() {
    // 100 A in 10 mH decay through 500 ohm until S1 cuts the 1.8 A that are left. The current
    // is zero from then on. In short parts whose error is measured by the 100 A, a part of any
    // length may take the 1.8 A away, and 0.7 A stay in the one-way element the other way.
    let one_ways = [table_diode("a", "gnd"), diode("a", "gnd")];
    for (method, one_way) in METHODS
        .iter()
        .flat_map(|m| one_ways.iter().map(move |d| (*m, d)))
    {
        let m = model(
            method,
            1e-5,
            3e-4,
            json!([
                {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 1e-2, "initial_current_a": 100.0},
                {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 8e-5,
                 "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 500.0},
                one_way,
            ]),
            json!([{"type": "branch_current", "component": "L1"}]),
        );
        for switching in SWITCHINGS {
            for m in whole_and_in_a_part(&m) {
                let r = run(&m, switching);
                let cut = 100.0 * (-500.001_f64 * 8e-5 / 1e-2).exp();
                assert!(
                    (r.rows[8][0] - cut).abs() < 0.1 * cut,
                    "{method} {switching}: {} A at the cut",
                    r.rows[8][0]
                );
                for row in &r.rows[9..] {
                    assert!(
                        row[0].abs() < 0.02 * cut,
                        "{method} {switching}: {} A",
                        row[0]
                    );
                }
            }
        }
    }
}

/// Circuits that have nothing to do with the coil that is cut at 80 us, each at the
/// node p: capacitors that begin to charge at that instant within 0.03 to 10 of the
/// first short parts, tanks that begin to ring then or 1.5 steps before, and a buck
/// converter with a snubber.
fn neighbours() -> Vec<(String, Vec<Value>, Vec<Value>)> {
    let source = |node: &str, volts: f64| json!({"type": "voltage_source", "name": "E8", "nodes": [node, "gnd"], "waveform": {"type": "dc", "value": volts}});
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohm});
    let capacitor = |name: &str, a: &str, farad: f64, volts: f64| json!({"type": "capacitor", "name": name, "nodes": [a, "gnd"], "capacitance_f": farad, "initial_voltage_v": volts});
    let mut all = Vec::new();
    for farad in [3e-12, 3e-11, 3e-10, 1e-9] {
        let charged = vec![
            source("e", 100.0),
            resistor("R8", "e", "p", 100.0),
            capacitor("C8", "p", farad, 100.0),
            json!({"type": "switch", "name": "S8", "nodes": ["p", "gnd"], "close_time_s": 1.2e-5, "open_time_s": 8e-5,
                   "open_at_current_zero": false, "on_resistance_ohm": 0.01, "off_resistance_ohm": 1e9}),
        ];
        all.push((format!("RC of {farad} F"), charged, Vec::new()));
    }
    // Half swings of 0.5, 0.03 and 0.003 steps.
    for (farad, close) in [(1e-9, 8e-5), (4e-12, 8e-5), (4e-14, 8e-5), (4e-12, 6.5e-5)] {
        let tank = vec![
            source("e", 1000.0),
            json!({"type": "switch", "name": "S8", "nodes": ["e", "q"], "close_time_s": close,
                   "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9}),
            json!({"type": "inductor", "name": "L8", "nodes": ["q", "p"], "inductance_h": 2.5e-3}),
            capacitor("C8", "p", farad, 0.0),
            resistor("R8", "p", "gnd", 1e6),
        ];
        all.push((
            format!("tank of {farad} F from {close} s"),
            tank,
            Vec::new(),
        ));
    }
    // Another coil that is cut a step before, beside a capacitance and a one-way element that
    // passes one half swing (0.03 to 0.3 steps): the short parts go on into the step of the cut.
    for farad in [1e-9, 1e-10, 1e-11] {
        let ringing = vec![
            json!({"type": "inductor", "name": "L8", "nodes": ["p", "gnd"], "inductance_h": 1e-3, "initial_current_a": 5.0}),
            json!({"type": "switch", "name": "S8", "nodes": ["p", "q"], "initially_closed": true, "open_time_s": 7e-5,
                   "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9}),
            resistor("R8", "q", "gnd", 0.01),
            capacitor("C8", "p", farad, 0.0),
            json!({"type": "nonlinear_resistor", "name": "D8", "nodes": ["p", "r"], "characteristic":
                {"type": "table", "voltage_v": [-1.0, 0.0, 1.0], "current_a": [-1e-9, 0.0, 10.0], "symmetric": false}}),
            resistor("R9", "r", "gnd", 1e5),
        ];
        all.push((
            format!("coil that rings with {farad} F"),
            ringing,
            Vec::new(),
        ));
    }
    // Ten steps in a period; the switch opens at 80 us, too.
    let edges = [
        (1e-5, 1.0),
        (3e-5, -1.0),
        (4e-5, 1.0),
        (8e-5, -1.0),
        (1.1e-4, 1.0),
        (1.6e-4, -1.0),
    ];
    let mut controls: Vec<Value> = (0..edges.len())
        .map(|k| json!({"type": "step", "name": format!("g{k}"), "time_s": edges[k].0, "before": 0.0, "after": edges[k].1}))
        .collect();
    let names: Vec<String> = (0..edges.len()).map(|k| format!("g{k}")).collect();
    controls.push(json!({"type": "expression", "name": "g", "inputs": names, "expression": names.join(" + ")}));
    let buck = vec![
        source("e", 400.0),
        json!({"type": "controlled_switch", "name": "S8", "nodes": ["e", "p"], "gate": "g",
               "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7}),
        json!({"type": "diode", "name": "D8", "nodes": ["gnd", "p"], "off_resistance_ohm": 1e7}),
        json!({"type": "inductor", "name": "L8", "nodes": ["p", "o"], "inductance_h": 1e-3, "initial_current_a": 10.0}),
        capacitor("C8", "o", 1e-4, 200.0),
        resistor("R8", "o", "gnd", 20.0),
        resistor("R9", "p", "s", 47.0),
        capacitor("C9", "s", 1e-9, 0.0),
    ];
    all.push(("buck converter".to_string(), buck, controls));
    all
}

#[test]
fn what_lies_beside_a_small_rest_that_is_cut_makes_no_difference() {
    // The coil of the test before: 100 A, and 1.8 A when it is cut; and a capacitor of
    // 100 V that is shorted behind a one-way element when 1.8 V are left. Both end at
    // zero, whatever a circuit beside them does: joined to them by 10 Mohm (10 uA or
    // 100 uA through it) or only by the ground, in one matrix or in parts. A short part
    // may be wrong by 0.04 of what was left (`LARGEST_ERROR`).
    let coil = |one_way: Value| {
        vec![
            json!({"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 1e-2, "initial_current_a": 100.0}),
            json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 8e-5,
                   "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7}),
            json!({"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 500.0}),
            one_way,
        ]
    };
    let capacitor = |one_way: Value| {
        vec![
            json!({"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 100.0}),
            json!({"type": "resistor", "name": "R1", "nodes": ["a", "gnd"], "resistance_ohm": 20.0}),
            json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "close_time_s": 8e-5,
                   "on_resistance_ohm": 1e-4, "off_resistance_ohm": 1e9}),
            one_way,
            json!({"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 1e-3}),
            json!({"type": "resistor", "name": "R3", "nodes": ["b", "gnd"], "resistance_ohm": 1e7}),
        ]
    };
    let current = json!([{"type": "branch_current", "component": "L1"}]);
    let voltage = json!([{"type": "node_voltage", "node": "a"}]);
    let cut = [
        (coil(table_diode("a", "gnd")), &current),
        (coil(diode("a", "gnd")), &current),
        (capacitor(table_diode("b", "c")), &voltage),
        (capacitor(diode("b", "c")), &voltage),
    ];
    let left = 100.0 * (-4.0_f64).exp();
    for (components, output) in &cut {
        for (beside, neighbour, controls) in neighbours() {
            for (method, joined) in METHODS.iter().flat_map(|m| [(*m, false), (*m, true)]) {
                let mut all = components.clone();
                all.extend(neighbour.iter().cloned());
                if joined {
                    all.push(json!({"type": "resistor", "name": "RJ", "nodes": ["a", "p"], "resistance_ohm": 1e7}));
                }
                let mut m = model(method, 1e-5, 2e-4, json!(all), (*output).clone());
                m["controls"] = json!(controls);
                let [whole, part] = whole_and_in_a_part(&m);
                for (m, switching) in [&m, &whole, &part]
                    .iter()
                    .flat_map(|m| SWITCHINGS.map(|s| (*m, s)))
                {
                    let r = run(m, switching);
                    let what = format!(
                        "{} {method} {switching} {beside} {joined}",
                        components[0]["name"]
                    );
                    assert!(
                        (r.rows[8][0] - left).abs() < 0.15 * left,
                        "{what}: {}",
                        r.rows[8][0]
                    );
                    for row in &r.rows[9..] {
                        assert!(
                            row[0].abs() < 0.05 * left,
                            "{what}: {} of {left} left",
                            row[0]
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_discharge_that_swings_many_times_in_a_step_comes_to_its_end() {
    // A thyristor discharges 1 uF through a stray inductance, and a one-way element lets the
    // current swing back: a half swing of 0.01 steps with 1 nH, 0.002 with 0.05 nH, damped
    // within 0.5 steps or less. Then V(a) is what 1.1 mohm leaves of 100 V behind 10 ohm. The two
    // elements act in every half swing. With a full number of short parts for each of
    // these actions the parts never grew, the step came to the limit of its instants (W270) and
    // every step after it, too: V(a) stood at 60 V for 30 steps, and 27,000 solutions took the
    // place of 280.
    let end = 100.0 * 1.1e-3 / 10.0011;
    for (method, henry) in METHODS
        .iter()
        .flat_map(|m| [1e-9, 2e-10, 5e-11].map(|l| (*m, l)))
    {
        for (back, fired) in [
            (table_diode("c", "b"), 0.0),
            (diode("c", "b"), 0.0),
            (table_diode("c", "b"), 5.3e-5),
        ] {
            let mut m = model(
                method,
                1e-5,
                4e-4,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                    {"type": "resistor", "name": "R0", "nodes": ["s", "a"], "resistance_ohm": 10.0},
                    {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 100.0},
                    {"type": "inductor", "name": "L1", "nodes": ["a", "b"], "inductance_h": henry},
                    {"type": "thyristor", "name": "T1", "nodes": ["b", "c"], "gate": "g",
                     "on_resistance_ohm": 1e-4, "off_resistance_ohm": 1e6},
                    {"type": "resistor", "name": "R1", "nodes": ["c", "gnd"], "resistance_ohm": 1e-3},
                    back,
                ]),
                json!([{"type": "node_voltage", "node": "a"}]),
            );
            m["controls"] = json!([{"type": "step", "name": "g", "time_s": fired, "before": 0.0, "after": 1.0}]);
            for switching in SWITCHINGS {
                for m in whole_and_in_a_part(&m) {
                    let r = run(&m, switching);
                    for row in &r.rows[9..] {
                        assert!(
                            (row[0] - end).abs() < 1.0,
                            "{method} {henry} H {fired} s {switching}: {} V",
                            row[0]
                        );
                    }
                    assert!(
                        r.stats.solves < 2500,
                        "{method} {henry} H {fired} s {switching}: {} solutions",
                        r.stats.solves
                    );
                }
            }
        }
    }
}

#[test]
fn every_coil_that_is_cut_in_a_step_has_its_own_short_parts() {
    // Ten coils of 10 mH with 1 A to 7 A, each beside its own one-way element and joined by current sources of 0 A, whose contacts
    // open one after the other within one step. With one number of parts for all of them it was
    // used up before the last one, and up to 5.9 A flowed on.
    let h = 1e-5;
    let mut components = Vec::new();
    for k in 0..10 {
        let (a, b) = (format!("a{k}"), format!("b{k}"));
        let mut one_way = if k % 2 == 0 {
            table_diode(&a, "gnd")
        } else {
            diode(&a, "gnd")
        };
        one_way["name"] = json!(format!("D{k}"));
        components.extend([
            json!({"type": "inductor", "name": format!("L{k}"), "nodes": [a, "gnd"], "inductance_h": 1e-2, "initial_current_a": 1.0 + (k % 7) as f64}),
            json!({"type": "switch", "name": format!("S{k}"), "nodes": [a, b], "initially_closed": true, "open_time_s": h * (3.05 + 0.1 * k as f64),
                   "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7}),
            json!({"type": "resistor", "name": format!("R{k}"), "nodes": [b, "gnd"], "resistance_ohm": 50.0}),
            one_way,
        ]);
    }
    for k in 1..10 {
        components.push(json!({"type": "current_source", "name": format!("J{k}"), "nodes": ["a0", format!("a{k}")], "waveform": {"type": "dc", "value": 0.0}}));
    }
    let currents: Vec<Value> = (0..10)
        .map(|k| json!({"type": "branch_current", "component": format!("L{k}")}))
        .collect();
    let of = |method| model(method, h, 12.0 * h, json!(components), json!(currents));
    for m in METHODS.iter().flat_map(|m| whole_and_in_a_part(&of(m))) {
        let r = run(&m, "interpolated");
        for row in &r.rows[5..] {
            assert!(row.iter().all(|i| i.abs() < 0.05), "{row:?}");
        }
    }
}

#[test]
fn a_gap_that_sparks_over_in_every_half_swing_does_not_keep_the_parts_short() {
    // A capacitor that is charged within 0.2 steps discharges through a gap and 4.4 nH, half swings
    // of 0.03 steps, again and again. Only the work is asked here (no step of this
    // length follows it, with or without short parts): 227 solutions, and 7957 where every sparkover
    // had 64 parts of its own.
    let h = 1e-5;
    let m = model(
        "trapezoidal",
        h,
        60.0 * h,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 120.0}},
            {"type": "resistor", "name": "R1", "nodes": ["s", "a"], "resistance_ohm": 0.86},
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 2.1e-6},
            {"type": "inductor", "name": "L1", "nodes": ["a", "b"], "inductance_h": 4.4e-9},
            {"type": "nonlinear_resistor", "name": "G1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 94.0,
             "characteristic": {"type": "table", "voltage_v": [19.0, 56.0], "current_a": [12.0, 12000.0], "symmetric": true}},
        ]),
        json!([{"type": "node_voltage", "node": "a"}]),
    );
    for m in whole_and_in_a_part(&m) {
        let r = run(&m, "grid");
        assert!(r.stats.solves < 1000, "{} solutions", r.stats.solves);
    }
}

#[test]
fn the_current_of_a_start_that_does_not_fit_does_not_turn_round() {
    // The same from t = 0. The derivative at t = 0+ took the trapezoidal
    // rule to -24740 A.
    for method in METHODS {
        for switching in SWITCHINGS {
            let m = model(
                method,
                H,
                1e-4,
                json!([
                    {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 0.01, "initial_current_a": 10.0},
                    {"type": "resistor", "name": "R1", "nodes": ["a", "gnd"], "resistance_ohm": 1e7},
                    table_diode("a", "gnd"),
                ]),
                json!([{"type": "branch_current", "component": "L1"}]),
            );
            for row in &run(&m, switching).rows[1..] {
                assert!(row[0].abs() < 1e-2, "{method} {switching}: {} A", row[0]);
            }
        }
    }
}

#[test]
fn a_capacitor_that_a_switch_discharges_through_a_diode_ends_at_zero() {
    // 1 uF at 100 V through 0.1 ohm (0.1 us) and 2 ohm (2 us): -133 V and
    // -43 V were left behind the table, -4 V to -18 V behind the diode.
    for method in METHODS {
        for switching in SWITCHINGS {
            for r in [0.1, 2.0] {
                for one_way in [table_diode("b", "c"), diode("b", "c")] {
                    let m = model(
                        method,
                        H,
                        3e-4,
                        json!([
                            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 100.0},
                            {"type": "resistor", "name": "RB", "nodes": ["a", "gnd"], "resistance_ohm": 1e6},
                            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": false, "close_time_s": 3e-5,
                             "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
                            {"type": "resistor", "name": "R1", "nodes": ["c", "gnd"], "resistance_ohm": r},
                            one_way,
                        ]),
                        json!([{"type": "node_voltage", "node": "a"}]),
                    );
                    let out = run(&m, switching);
                    for row in &out.rows {
                        assert!(row[0] > -0.1, "{method} {switching} {r}: {} V", row[0]);
                    }
                    assert!(out.rows.last().unwrap()[0].abs() < 0.1);
                }
            }
        }
    }
}

#[test]
fn a_current_that_a_capacitance_takes_up_turns_round() {
    // With 10 pF to 100 pF beside the diode (a winding, a contact) the
    // current does swing to the other side, in half a period of
    // T/2 = pi sqrt(L C), and the diode takes it there: -10 A less what the
    // blocking resistance R = 5 Mohm takes, exp(-T / (4 R C)), and what the
    // resistance of the switch and the diode's path takes within the rows
    // (0.4 %). Half steps brought it to 0; before them 1.2 A to 13.8 A were
    // left.
    for method in METHODS {
        for switching in SWITCHINGS {
            for open in [3e-5, 3.4e-5] {
                for c in [1e-11, 1e-10] {
                    for one_way in [table_diode("a", "b"), diode("a", "b")] {
                        let what = format!("{method} {switching} {open} {c} {one_way}");
                        let mut m = cut(method, open, one_way, 1e9);
                        m["components"].as_array_mut().unwrap().push(json!(
                            {"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": c}));
                        let half = std::f64::consts::PI * (0.01_f64 * c).sqrt();
                        let expected = -10.0 * (-half / (2.0 * 5e6 * c)).exp();
                        let out = run(&m, switching);
                        let k = (open / H).ceil() as usize + 2;
                        let i = out.rows[k][0];
                        assert!(
                            (i - expected).abs() < 0.1,
                            "{what}: {i} A against {expected} A"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_current_that_ends_within_the_shortest_part_does_not_turn_round() {
    // The current of `cut` in blocking resistances of 1 Gohm and 1 Mohm: it
    // decays in 1e-11 s and 1e-8 s, a hundredth of the shortest part (1e-9 s) and
    // ten of them. In the first one the short parts overshoot as the step did
    // (a fifth of the current was left).
    for method in METHODS {
        for switching in SWITCHINGS {
            for r in [1e9, 1e6] {
                let mut one_way = table_diode("a", "b");
                one_way["characteristic"]["current_a"] = json!([-1.0 / r, 0.0, 1000.0]);
                let mut m = cut(method, 3e-5, one_way, 1e12);
                m["components"][1]["off_resistance_ohm"] = json!(r);
                for m in whole_and_in_a_part(&m) {
                    let what = format!(
                        "{method} {switching} {r} {}",
                        m["simulation"]["partitioning"]
                    );
                    for row in &run(&m, switching).rows[4..] {
                        assert!(row[0].abs() < 0.02, "{what}: {} A", row[0]);
                    }
                }
            }
        }
    }
}

#[test]
fn a_small_coil_beside_a_large_circuit_is_judged_as_alone() {
    // A coil of 1 A whose contact opens, joined by a line to a coil that
    // carries 20 kA: the overshoot of the small current is 7e-5 of the large
    // one. Neither the large current nor the division of the circuit at the
    // line decides whether it is seen.
    let line = |method: &str, one_way: &Value, partitioning: &str| {
        let mut m = cut(method, 3e-5, one_way.clone(), 5e3);
        let c = m["components"].as_array_mut().unwrap();
        c[0]["initial_current_a"] = json!(1.0);
        for e in c.iter_mut() {
            for node in e["nodes"].as_array_mut().unwrap() {
                if node == "gnd" {
                    *node = json!("t.a");
                }
            }
        }
        c.extend(json!([
            {"type": "inductor", "name": "LB", "nodes": ["x", "s.a"], "inductance_h": 1e-3, "initial_current_a": 2e4},
            {"type": "resistor", "name": "RB", "nodes": ["x", "s.a"], "resistance_ohm": 1e-3},
            {"type": "bergeron_line", "name": "W", "buses": ["s", "t"], "length_km": 20.0, "per_km":
                {"type": "sequence", "r1_ohm_per_km": 0.03, "r0_ohm_per_km": 0.2, "l1_h_per_km": 9e-4, "l0_h_per_km": 3e-3,
                 "c1_f_per_km": 1.25e-8, "c0_f_per_km": 6e-9}},
        ]).as_array().unwrap().clone());
        for bus in ["s", "t"] {
            for p in ["a", "b", "c"] {
                c.push(json!({"type": "resistor", "name": format!("R{bus}{p}"), "nodes": [format!("{bus}.{p}"), "gnd"],
                              "resistance_ohm": 50.0}));
            }
        }
        m["simulation"]["partitioning"] = json!(partitioning);
        m
    };
    for method in METHODS {
        for switching in SWITCHINGS {
            for one_way in [table_diode("a", "b"), diode("a", "b")] {
                let what = format!("{method} {switching} {one_way}");
                let runs = ["off", "auto", "every_line"]
                    .map(|p| run(&line(method, &one_way, p), switching));
                assert_eq!(runs[0].stats.parts, 1);
                assert_eq!(runs[2].stats.parts, 2);
                for r in &runs {
                    assert!(r.stats.overshoots > 0, "{what}");
                    for (a, b) in r.rows.iter().zip(&runs[0].rows) {
                        assert!(a[0] > -1e-3, "{what}: {} A", a[0]);
                        assert!((a[0] - b[0]).abs() < 1e-6, "{what}: {} {}", a[0], b[0]);
                    }
                    let last = r.rows.last().unwrap()[0];
                    assert!(last.abs() < 1e-3, "{what}: {last} A");
                }
            }
        }
    }
}

#[test]
fn an_oscillation_that_is_not_followed_is_a_warning() {
    // 1 uH and 100 pF with 20 mohm beside a diode at a step of 1 ms: half
    // swings of 31 ns, thousands in the step, and little damping.
    let m = |h: f64| {
        let mut m = model(
            "2s-dirk",
            h,
            20.0 * h,
            json!([
                {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 1e-6, "initial_current_a": 10.0},
                {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 3.0 * h,
                 "open_at_current_zero": false, "on_resistance_ohm": 1e-6, "off_resistance_ohm": 1e7},
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 1e-5},
                {"type": "resistor", "name": "RS", "nodes": ["a", "c"], "resistance_ohm": 0.02},
                {"type": "capacitor", "name": "C1", "nodes": ["c", "b"], "capacitance_f": 1e-10},
                diode("d", "b"),
                {"type": "resistor", "name": "RD", "nodes": ["a", "d"], "resistance_ohm": 1e4},
            ]),
            json!([{"type": "branch_current", "component": "L1"}]),
        );
        m["name"] = json!("ring");
        m
    };
    let codes = |h: f64| {
        let out = run(&m(h), "interpolated");
        let codes: Vec<String> = out
            .stats
            .warnings
            .iter()
            .map(|w| w.code.to_string())
            .collect();
        (codes, out.stats.overshoots, out.stats.unresolved)
    };
    let (found, overshoots, unresolved) = codes(1e-3);
    assert!(
        overshoots >= 1 && unresolved >= 1,
        "{overshoots} {unresolved}"
    );
    assert_eq!(
        found.iter().filter(|c| *c == "W275").count(),
        1,
        "{found:?}"
    );
    assert!(!codes(1e-9).0.contains(&"W275".to_string()));
}

#[test]
fn a_current_that_comes_to_zero_in_the_step_keeps_the_method() {
    // A half-wave rectifier with an inductance: its current zeros and its
    // commutations are no overshoots.
    for method in METHODS {
        for switching in SWITCHINGS {
            let m = model(
                method,
                H,
                0.04,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"],
                     "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": 0.0}},
                    {"type": "diode", "name": "D1", "nodes": ["e", "a"]},
                    {"type": "diode", "name": "D2", "nodes": ["gnd", "a"]},
                    {"type": "inductor", "name": "L1", "nodes": ["a", "b"], "inductance_h": 0.01},
                    {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
                ]),
                json!([{"type": "branch_current", "component": "L1"}]),
            );
            assert_eq!(
                run(&m, switching).stats.overshoots,
                0,
                "{method} {switching}"
            );
        }
    }
}

/// Runs `m` in every way, and gives the errors against steps of 1/200.
fn for_every_way(m: &Value, mut check: impl FnMut(&str, Vec<f64>, &Run)) {
    for method in METHODS {
        let mut m = m.clone();
        m["simulation"]["method"] = json!(method);
        let mut fine = m.clone();
        fine["simulation"]["time_step_s"] =
            json!(m["simulation"]["time_step_s"].as_f64().unwrap() / 200.0);
        let fine = run(&fine, "interpolated");
        for switching in SWITCHINGS {
            for m in whole_and_in_a_part(&m) {
                let r = run(&m, switching);
                let what = format!(
                    "{method} {switching} {}",
                    m["simulation"]["partitioning"].as_str().unwrap()
                );
                check(&what, errors(&r, &fine, 200), &r);
            }
        }
    }
}

#[test]
fn an_oscillation_that_outlasts_the_step_is_followed_in_the_next_ones() {
    // A thyristor discharges 14 uF through 0.47 nH: half swings of 0.25 us, a
    // quarter of the step, damped by a few milliohm over some steps. The
    // current comes to zero after the first one, and the thyristor turns off.
    // Whole steps after the first one took the current to that of the
    // discharge without the oscillation, and the thyristor went on carrying it
    // (an error of 0.97 of the capacitor voltage).
    let h = 1e-6;
    let mut m = model(
        "2s-dirk",
        h,
        60.0 * h,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform": {"type": "dc", "value": 534.0}},
            {"type": "resistor", "name": "R1", "nodes": ["e", "p"], "resistance_ohm": 0.066},
            {"type": "capacitor", "name": "C1", "nodes": ["p", "gnd"], "capacitance_f": 1.4e-5, "initial_voltage_v": 534.0},
            {"type": "inductor", "name": "L1", "nodes": ["p", "a"], "inductance_h": 4.7e-10},
            {"type": "thyristor", "name": "T1", "nodes": ["a", "gnd"], "gate": "g"},
            {"type": "resistor", "name": "R2", "nodes": ["a", "gnd"], "resistance_ohm": 3.42},
            table_diode("gnd", "a"),
        ]),
        json!([{"type": "branch_current", "component": "L1"}, {"type": "node_voltage", "node": "p"}]),
    );
    m["controls"] = json!([
        {"type": "step", "name": "on", "time_s": 3e-6, "before": 0.0, "after": 1.0},
        {"type": "step", "name": "off", "time_s": 4e-6, "before": 1.0, "after": 0.0},
        {"type": "expression", "name": "g", "inputs": ["on", "off"], "expression": "on * off"},
    ]);
    for_every_way(&m, |what, e, run| {
        assert!(e.iter().all(|e| *e < 0.02), "{what}: {e:?}");
        assert!(
            run.stats.split_steps > 1,
            "{what}: {}",
            run.stats.split_steps
        );
    });
}

/// A coil of 1 mH whose contact opens at 30 us beside 3 nF, with 0.1 mH before
/// the diode: half swings of 0.17 steps without damping.
fn endless_ring() -> Value {
    let mut m = cut("2s-dirk", 3e-5, table_diode("d", "b"), 1e9);
    m["simulation"]["end_time_s"] = json!(1e-3);
    let c = m["components"].as_array_mut().unwrap();
    c[0]["inductance_h"] = json!(1e-3);
    c.push(json!({"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 3e-9}));
    c.push(json!({"type": "inductor", "name": "L2", "nodes": ["a", "d"], "inductance_h": 1e-4}));
    m
}

/// A tank of its own that rings with half swings of three steps for ever, and
/// a cut current beside it.
fn slow_ring() -> Value {
    let mut m = cut("2s-dirk", 3e-5, table_diode("a", "b"), 1e9);
    m["simulation"]["end_time_s"] = json!(1e-3);
    let c = m["components"].as_array_mut().unwrap();
    c.push(json!({"type": "capacitor", "name": "C3", "nodes": ["x", "gnd"], "capacitance_f": 1e-7, "initial_voltage_v": 100.0}));
    c.push(
        json!({"type": "inductor", "name": "L3", "nodes": ["x", "gnd"], "inductance_h": 9.12e-4}),
    );
    c.push(json!({"type": "resistor", "name": "R3", "nodes": ["x", "a"], "resistance_ohm": 1e9}));
    m
}

#[test]
fn an_oscillation_is_followed_for_some_steps_and_giving_it_up_is_a_warning() {
    for method in METHODS {
        for switching in SWITCHINGS {
            for (ring, lost) in [(endless_ring(), 1), (slow_ring(), 0)] {
                let mut ring = ring;
                ring["simulation"]["method"] = json!(method);
                for m in whole_and_in_a_part(&ring) {
                    let what = format!("{method} {switching} {}", m["simulation"]["partitioning"]);
                    let s = run(&m, switching).stats;
                    // The step that overshot and 32 after it.
                    assert_eq!((s.overshoots, s.split_steps), (1, 33), "{what}");
                    assert_eq!(s.unresolved, lost, "{what}");
                    let w = s.warnings.iter().filter(|w| w.code == "W275").count();
                    assert_eq!(w as u64, lost, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_diode_that_opens_at_the_same_instant_hides_nothing() {
    // The coil of `a_current_that_a_capacitance_takes_up_turns_round` at the
    // end of a line, with a rectifier beside it whose diode D2 comes to its
    // current zero about when the contact opens (130 us): one step after the
    // zero with 122 us, so that the half steps after it hid the swing (-0.35 A
    // was left); at the start of the short parts with 128 us, while a wave
    // front arrives: the diode was settled for the rest of the step and
    // contradicted in the short part, 30 times, and the diode of the coil
    // closed at the next grid point only (-8.5 A); with the zero at the instant
    // itself, -8.2 A in the whole circuit. (With `grid` see
    // `what_a_late_diode_leaves_is_not_followed`.)
    for method in METHODS {
        for switching in ["interpolated"] {
            for partitioning in ["off", "auto", "every_line"] {
                for (zero, gated) in [
                    (122e-6, false),
                    (125e-6, false),
                    (128e-6, false),
                    (130e-6, false),
                    (122e-6, true),
                ] {
                    let mut m = cut(method, 1.3e-4, diode("a", "b"), 1e9);
                    let c = m["components"].as_array_mut().unwrap();
                    for e in c.iter_mut() {
                        for node in e["nodes"].as_array_mut().unwrap() {
                            if node == "gnd" {
                                *node = json!("t.a");
                            }
                        }
                    }
                    c.extend(json!([
                        {"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 1e-10},
                        {"type": "bergeron_line", "name": "W", "buses": ["s", "t"], "length_km": 20.0, "per_km":
                            {"type": "sequence", "r1_ohm_per_km": 0.03, "r0_ohm_per_km": 0.2, "l1_h_per_km": 9e-4,
                             "l0_h_per_km": 3e-3, "c1_f_per_km": 1.25e-8, "c0_f_per_km": 6e-9}},
                        {"type": "voltage_source", "name": "V2", "nodes": ["w", "t.a"], "waveform":
                            {"type": "sine", "amplitude": -100.0, "frequency_hz": 1e3, "phase_deg": -360e3 * zero}},
                        {"type": "diode", "name": "D2", "nodes": ["w", "z"], "off_resistance_ohm": 1e7},
                        {"type": "resistor", "name": "RZ", "nodes": ["z", "gnd"], "resistance_ohm": 30.0},
                    ]).as_array().unwrap().clone());
                    for bus in ["s", "t"] {
                        for p in ["a", "b", "c"] {
                            c.push(json!({"type": "resistor", "name": format!("R{bus}{p}"), "nodes": [format!("{bus}.{p}"), "gnd"],
                                          "resistance_ohm": 50.0}));
                        }
                    }
                    if gated {
                        // The contact follows a signal in place of a time.
                        c[1] = json!({"type": "controlled_switch", "name": "S1", "nodes": ["a", "b"], "gate": "g",
                                      "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7});
                        m["controls"] = json!([{"type": "step", "name": "g", "time_s": 1.3e-4, "before": 1.0, "after": 0.0}]);
                    }
                    m["simulation"]["partitioning"] = json!(partitioning);
                    let i = run(&m, switching).rows[15][0];
                    assert!(
                        (i + 9.78).abs() < 0.1,
                        "{method} {switching} {partitioning} {zero} {gated}: {i} A"
                    );
                }
            }
        }
    }
}

#[test]
fn a_charging_current_that_ends_within_a_step_stops_at_the_peak() {
    // A voltage doubler of table diodes from a source of 5 kHz: the charging
    // currents end within a step, some at a step without an action before it.
    // The trapezoidal rule took a capacitor to 2.7 times its voltage.
    let table = |name: &str, a: &str, b: &str| {
        let mut d = table_diode(a, b);
        d["name"] = json!(name);
        d["characteristic"]["current_a"] = json!([-1e-6, 0.0, 1000.0]);
        d
    };
    let m = model(
        "2s-dirk",
        H,
        6e-4,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform":
                {"type": "sine", "amplitude": 166.58, "frequency_hz": 5e3, "phase_deg": 154.0}},
            {"type": "resistor", "name": "R1", "nodes": ["e", "a"], "resistance_ohm": 3.36},
            {"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 1.08e-6},
            table("D1", "gnd", "b"),
            table("D2", "b", "o"),
            {"type": "capacitor", "name": "C2", "nodes": ["o", "gnd"], "capacitance_f": 1.01e-7},
            {"type": "switch", "name": "S1", "nodes": ["o", "l"], "initially_closed": true, "open_time_s": 2.2e-4,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6},
            {"type": "resistor", "name": "R2", "nodes": ["l", "gnd"], "resistance_ohm": 517.0},
            {"type": "capacitor", "name": "C3", "nodes": ["b", "gnd"], "capacitance_f": 1.67e-9},
        ]),
        json!([{"type": "node_voltage", "node": "b"}, {"type": "node_voltage", "node": "o"}]),
    );
    for_every_way(&m, |what, e, _| {
        assert!(e.iter().all(|e| *e < 0.05), "{what}: {e:?}");
    });
}

#[test]
fn a_gap_that_sparks_over_among_short_parts_starts_from_the_voltage_it_had() {
    // A contact cuts 300 A in 0.1 mH beside 2 uF and a gapped arrester, while
    // another one makes the short parts. The gap sparks over within one of
    // them; the half steps after it are taken again and again until they
    // resolve the discharge (0.2 us), each time from 1 kV. From the middle of
    // the part before, the coil would lose 1.6 A less.
    let mut m = cut("2s-dirk", 3.4e-5, diode("a", "b"), 1e9);
    m["simulation"]["end_time_s"] = json!(2e-4);
    m["components"].as_array_mut().unwrap().extend(json!([
        {"type": "inductor", "name": "L2", "nodes": ["x", "gnd"], "inductance_h": 1e-4, "initial_current_a": -300.0},
        {"type": "switch", "name": "S2", "nodes": ["x", "y"], "initially_closed": true, "open_time_s": 3.4e-5,
         "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
        {"type": "resistor", "name": "R2", "nodes": ["y", "gnd"], "resistance_ohm": 1e-3},
        {"type": "capacitor", "name": "C2", "nodes": ["x", "gnd"], "capacitance_f": 2e-6},
        {"type": "nonlinear_resistor", "name": "A1", "nodes": ["x", "gnd"], "sparkover_voltage_v": 1e3, "characteristic":
            {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 1000.0], "symmetric": true}},
        {"type": "resistor", "name": "R3", "nodes": ["a", "x"], "resistance_ohm": 1e6},
    ]).as_array().unwrap().clone());
    m["outputs"] = json!([{"type": "branch_current", "component": "L2"}]);
    for_every_way(&m, |what, e, _| {
        if what.contains("interpolated") {
            assert!(e[0] < 2e-3, "{what}: {e:?}");
        }
    });
}

#[test]
fn a_look_that_finds_nothing_leaves_nothing() {
    // The current of a coil comes to rest in 5 kohm after its contact opened:
    // under the trapezoidal rule a step is solved and discarded to see whether
    // it overshoots. A diode that always blocks makes the run look; with a
    // resistor of the same resistance it does not, and the rows are the same.
    // The line keeps what its ends solved, also what they should forget.
    let rows = |method: &str, blocking: Value, partitioning: &str| {
        let mut m = cut(method, 3e-5, blocking, 5e3);
        let c = m["components"].as_array_mut().unwrap();
        for e in c.iter_mut().take(3) {
            for node in e["nodes"].as_array_mut().unwrap() {
                if node == "gnd" {
                    *node = json!("t.a");
                }
            }
        }
        c.extend(json!([
            {"type": "voltage_source", "name": "V9", "nodes": ["q", "gnd"], "waveform": {"type": "dc", "value": 1e7}},
            {"type": "bergeron_line", "name": "W", "buses": ["s", "t"], "length_km": 20.0, "per_km":
                {"type": "sequence", "r1_ohm_per_km": 0.03, "r0_ohm_per_km": 0.2, "l1_h_per_km": 9e-4, "l0_h_per_km": 3e-3,
                 "c1_f_per_km": 1.25e-8, "c0_f_per_km": 6e-9}},
        ]).as_array().unwrap().clone());
        for bus in ["s", "t"] {
            for p in ["a", "b", "c"] {
                c.push(json!({"type": "resistor", "name": format!("R{bus}{p}"), "nodes": [format!("{bus}.{p}"), "gnd"],
                              "resistance_ohm": 50.0}));
            }
        }
        m["simulation"]["partitioning"] = json!(partitioning);
        m["outputs"] = json!([{"type": "branch_current", "component": "L1"}, {"type": "node_voltage", "node": "t.a"},
                              {"type": "node_voltage", "node": "s.a"}]);
        run(&m, "grid").rows
    };
    for method in METHODS {
        for partitioning in ["off", "every_line"] {
            let r = json!({"type": "resistor", "name": "D1", "nodes": ["t.a", "q"], "resistance_ohm": 1e7});
            assert_eq!(
                rows(method, diode("t.a", "q"), partitioning),
                rows(method, r, partitioning),
                "{method} {partitioning}"
            );
        }
    }
}

#[test]
fn a_part_too_short_for_the_matrix_is_made_longer() {
    // A six-pulse bridge with small snubbers: in parts of a thousandth of a step
    // the snubbers hide in rounding what holds their nodes, and the matrix is
    // singular. In the first case that is a short part, in the second one the
    // trial solution that settles the diodes after such a part, in the third one
    // the part up to the zero of a current within a short part.
    let bridge = |method: &str, h: f64, end: f64, r: f64, c_snub: f64| {
        let mut c = vec![
            json!({"type": "inductor", "name": "LD", "nodes": ["p", "q"], "inductance_h": 5e-3}),
            json!({"type": "capacitor", "name": "CD", "nodes": ["q", "n"], "capacitance_f": 1e-3, "initial_voltage_v": 150.0}),
            json!({"type": "resistor", "name": "RD", "nodes": ["q", "n"], "resistance_ohm": 20.0}),
            json!({"type": "resistor", "name": "RG", "nodes": ["n", "gnd"], "resistance_ohm": 1e6}),
        ];
        for (k, p) in ["a", "b", "c"].into_iter().enumerate() {
            c.push(json!({"type": "voltage_source", "name": format!("E{p}"), "nodes": [format!("e{p}"), "gnd"], "waveform":
                {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": -120.0 * k as f64}}));
            c.push(json!({"type": "inductor", "name": format!("L{p}"), "nodes": [format!("e{p}"), p], "inductance_h": 1e-3}));
            for (side, a, b) in [("P", p, "p"), ("N", "n", p)] {
                let mid = format!("m{side}{p}");
                c.push(json!({"type": "diode", "name": format!("D{side}{p}"), "nodes": [a, b], "off_resistance_ohm": 1e6}));
                c.push(json!({"type": "resistor", "name": format!("R{side}{p}"), "nodes": [a, mid], "resistance_ohm": r}));
                c.push(json!({"type": "capacitor", "name": format!("C{side}{p}"), "nodes": [mid, b], "capacitance_f": c_snub}));
            }
        }
        model(
            method,
            h,
            end,
            json!(c),
            json!([{"type": "node_voltage", "node": "q"}]),
        )
    };
    for (m, switching) in [
        (bridge("2s-dirk", 1e-6, 2e-5, 0.1, 1e-9), "grid"),
        (bridge("2s-dirk", 2e-6, 2e-5, 0.1, 1e-10), "interpolated"),
        (
            bridge("trapezoidal", 3e-7, 9e-4, 0.01, 1e-9),
            "interpolated",
        ),
    ] {
        for m in whole_and_in_a_part(&m) {
            let out = run(&m, switching);
            assert!(out.stats.overshoots > 0);
            assert!(out.rows.iter().all(|r| r[0].abs() < 200.0));
        }
    }
}

#[test]
fn what_a_short_part_leaves_does_not_ring_under_the_trapezoidal_rule() {
    // 0.1 mH before the diode and 100 pF: half swings of 0.03 steps, which
    // the short parts give up. The current then flows through 1 ohm and the
    // diode, and the voltage of the coil is theirs, 9.7 V; a trapezoidal step
    // after the short parts left it at -90 V to 90 V for good.
    for switching in SWITCHINGS {
        let mut m = cut("trapezoidal", 3e-5, diode("d", "b"), 1e9);
        let c = m["components"].as_array_mut().unwrap();
        c.push(
            json!({"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 1e-10}),
        );
        c.push(
            json!({"type": "inductor", "name": "L2", "nodes": ["a", "d"], "inductance_h": 1e-4}),
        );
        m["outputs"] = json!([{"type": "node_voltage", "node": "a"}]);
        for m in whole_and_in_a_part(&m) {
            for row in &run(&m, switching).rows[8..] {
                assert!((row[0] - 9.7).abs() < 10.0, "{switching}: {} V", row[0]);
            }
        }
    }
}

#[test]
fn an_action_in_the_step_after_short_parts_is_followed_by_half_steps() {
    // The first coil is cut before a diode and a small capacitor and is solved
    // in short parts; in the step after them a second coil is cut that has
    // nothing beside it but the blocking resistance R of its switch. The two
    // half steps of backward Euler leave i R / (1 + z)^2 of its voltage,
    // z = (h / 2) R / L. One step of 2S-DIRK, which else follows short parts,
    // left a fortieth of i R = 180 kV, and the trapezoidal rule kept that with
    // a change of sign at every step (-15100 V behind 46 V).
    let (h, l, r) = (1e-6, 1.187e-3, 5.45e4);
    let bound = |f: f64| 1.05 * 3.3 * r / (1.0 + f * h / 2.0 * r / l).powi(2);
    // The times of the two cuts in steps, and the part of the step after the
    // second one that `interpolated` leaves to the half steps.
    for (first, second, rest) in [(11.0, 13.0, 1.0), (10.3, 13.05, 0.95), (10.3, 12.6, 1.0)] {
        let mut m = model(
            "trapezoidal",
            h,
            2.6e-5,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform": {"type": "dc", "value": 46.2}},
                {"type": "resistor", "name": "RE", "nodes": ["e", "v"], "resistance_ohm": 0.37},
                {"type": "inductor", "name": "L1", "nodes": ["v", "a"], "inductance_h": 2.05e-4, "initial_current_a": 0.99},
                {"type": "controlled_switch", "name": "S1", "nodes": ["a", "gnd"], "gate": "g1"},
                {"type": "diode", "name": "D1", "nodes": ["a", "q"]},
                {"type": "capacitor", "name": "CQ", "nodes": ["q", "gnd"], "capacitance_f": 2.33e-10},
                {"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"], "resistance_ohm": 675.0},
                {"type": "resistor", "name": "RA", "nodes": ["a", "x"], "resistance_ohm": 6.1},
                {"type": "capacitor", "name": "CX", "nodes": ["x", "gnd"], "capacitance_f": 7.8e-11},
                {"type": "inductor", "name": "L2", "nodes": ["v", "b"], "inductance_h": l, "initial_current_a": 2.744},
                {"type": "controlled_switch", "name": "S2", "nodes": ["b", "gnd"], "gate": "g2", "off_resistance_ohm": r},
            ]),
            json!([{"type": "node_voltage", "node": "b"}]),
        );
        let gate = |name: &str, t: f64| json!({"type": "step", "name": name, "time_s": t * h, "before": 1.0, "after": 0.0});
        m["controls"] = json!([gate("g1", first), gate("g2", second)]);
        for switching in SWITCHINGS {
            for m in whole_and_in_a_part(&m) {
                let rows = run(&m, switching).rows;
                for (k, row) in rows.iter().enumerate().skip(second.ceil() as usize + 1) {
                    assert!(
                        (row[0] - 46.2).abs() < bound(rest),
                        "{switching} {first} {second} {}: {} V in row {k}",
                        m["simulation"]["partitioning"],
                        row[0]
                    );
                }
            }
        }
    }
}

#[test]
fn a_gap_among_short_parts_does_not_clear_at_a_zero_that_is_not_there() {
    // The circuit of `gapped_arrester.rs` with 0.1 nF beside the gap and 10 V left
    // after its sparkover, which discharges it in 0.1 ns, also with a part of its
    // own: the gap sparks over among the short parts that a clearing set off, and
    // clears at the five zeros of the follow current only. A part of 2S-DIRK whose
    // error is small beside the sparkover voltage took it through zero, up to
    // 120 times.
    for method in METHODS {
        let m = model(
            method,
            2e-6,
            0.06,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 1500.0, "frequency_hz": 50.0, "phase_deg": 37.0}},
                {"type": "inductor", "name": "L1", "nodes": ["s", "n1"], "inductance_h": 0.05},
                {"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"], "sparkover_voltage_v": 1000.0,
                 "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 1000.0], "symmetric": true}},
                {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": 1e-10},
            ]),
            json!([{"type": "branch_current", "component": "L1"}]),
        );
        for m in whole_and_in_a_part(&m) {
            let events = run(&m, "interpolated").stats.events;
            assert_eq!(
                events.len(),
                11,
                "{method} {}",
                m["simulation"]["partitioning"]
            );
        }
    }
}

#[test]
fn a_current_cut_after_states_were_settled_again_turns_round() {
    // The source has corners within the step from 200 us, and a diode is
    // settled twice at one instant between them: half steps follow to the end
    // of the step, and of the next one under the trapezoidal rule. A coil in
    // the same matrix is cut in them. Half a swing with 3.8 pF is 0.04 steps.
    // The half steps alone left nothing of the current, and half steps among
    // the short parts took a tenth of it.
    let (l, c) = (4.5e-3, 3.8e-12);
    let half = std::f64::consts::PI * f64::sqrt(l * c);
    let expected = -(-0.14 / l * 2.05e-4_f64).exp() * (-half / (2.0 * 1e7 * c)).exp();
    for method in METHODS {
        let mut m = model(
            method,
            H,
            2.6e-4,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform":
                    {"type": "table", "times_s": [0.0, 2.015e-4, 2.021e-4, 2.025e-4], "values": [-60.0, -60.0, 95.0, -40.0]}},
                {"type": "controlled_switch", "name": "S1", "nodes": ["a", "c"], "gate": "gs"},
                {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 16.0},
                {"type": "diode", "name": "X1", "nodes": ["a", "k"]},
                {"type": "resistor", "name": "RL", "nodes": ["k", "gnd"], "resistance_ohm": 11.0},
                {"type": "capacitor", "name": "CP", "nodes": ["k", "gnd"], "capacitance_f": 2.5e-9},
                {"type": "inductor", "name": "L1", "nodes": ["d", "gnd"], "inductance_h": l, "initial_current_a": 1.0},
                {"type": "switch", "name": "S2", "nodes": ["d", "e"], "initially_closed": true, "open_time_s": 2.05e-4,
                 "open_at_current_zero": false, "off_resistance_ohm": 1e9},
                {"type": "resistor", "name": "R1", "nodes": ["e", "gnd"], "resistance_ohm": 0.14},
                {"type": "diode", "name": "D1", "nodes": ["d", "e"], "off_resistance_ohm": 1e9},
                {"type": "capacitor", "name": "C1", "nodes": ["d", "e"], "capacitance_f": c},
                {"type": "resistor", "name": "RC", "nodes": ["d", "a"], "resistance_ohm": 1e7},
            ]),
            json!([{"type": "branch_current", "component": "L1"}]),
        );
        m["controls"] = json!([
            {"type": "triangle_wave", "name": "tri", "frequency_hz": 1000.0},
            {"type": "constant", "name": "half", "value": 0.4001},
            {"type": "comparator", "name": "gs", "inputs": ["tri", "half"]},
        ]);
        for m in whole_and_in_a_part(&m) {
            let i = run(&m, "interpolated").rows[22][0];
            assert!(
                (i - expected).abs() < 0.01,
                "{method} {}: {i} A against {expected} A",
                m["simulation"]["partitioning"]
            );
        }
    }
}

#[test]
fn a_short_part_moves_no_command() {
    // 1 uohm before 10 pF make the matrix so ill-conditioned that the shortest
    // part of a step is long. Short parts follow the swing of a coil that was
    // cut a step before; one that ended just before the command to close took
    // it to a later time, together with the command to open 2 us after it: the
    // switch did not close, and the capacitor stayed at 0 V.
    let times = [6.44e-5, 6.66e-5];
    for method in METHODS {
        let m = model(
            method,
            H,
            2e-4,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                {"type": "resistor", "name": "RS", "nodes": ["s", "x"], "resistance_ohm": 10.0},
                {"type": "resistor", "name": "RL", "nodes": ["x", "gnd"], "resistance_ohm": 1e12},
                {"type": "switch", "name": "S1", "nodes": ["x", "y"], "close_time_s": times[0], "open_time_s": times[1],
                 "open_at_current_zero": false},
                {"type": "resistor", "name": "R1", "nodes": ["y", "c"], "resistance_ohm": 1.3e-6},
                {"type": "capacitor", "name": "C1", "nodes": ["c", "gnd"], "capacitance_f": 1e-11},
                {"type": "inductor", "name": "L2", "nodes": ["d", "gnd"], "inductance_h": 0.03, "initial_current_a": 1.0},
                {"type": "switch", "name": "S2", "nodes": ["d", "e"], "initially_closed": true, "open_time_s": 5.06e-5,
                 "open_at_current_zero": false},
                {"type": "resistor", "name": "R2", "nodes": ["e", "gnd"], "resistance_ohm": 1.0},
                {"type": "diode", "name": "D2", "nodes": ["d", "e"]},
                {"type": "capacitor", "name": "C2", "nodes": ["d", "e"], "capacitance_f": 8.2e-11},
                {"type": "resistor", "name": "RC", "nodes": ["d", "x"], "resistance_ohm": 1e7},
            ]),
            json!([{"type": "node_voltage", "node": "c"}]),
        );
        for m in whole_and_in_a_part(&m) {
            let out = run(&m, "interpolated");
            let what = format!("{method} {}", m["simulation"]["partitioning"]);
            let acted: Vec<f64> = (out.stats.events.iter())
                .filter(|e| e.component == "S1")
                .map(|e| e.time_s)
                .collect();
            assert_eq!(acted, times, "{what}");
            let v = out.rows.last().unwrap()[0];
            assert!((v - 100.0).abs() < 0.1, "{what}: {v} V");
        }
    }
}

#[test]
fn a_part_that_ends_at_a_placed_zero_is_looked_at() {
    // A capacitor swings through a coil, a thyristor and the diode beside it, eight half
    // periods of pi sqrt(L C) = 1.08 steps until the gate is off. Each zero of the current
    // is placed within a step, and the part up to it overshoots as a whole step does: the
    // zeros came later and later, and 87 V were left (13 V without the short parts). By
    // hand: V exp(-R t / (2 L)).
    let (l, c, r, v) = (1.0218e-6_f64, 1.1477e-5_f64, 1.4e-3, 196.8);
    let half = std::f64::consts::PI * (l * c).sqrt();
    let mut m = model(
        "2s-dirk",
        H,
        1.2e-4,
        json!([
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": c, "initial_voltage_v": v},
            {"type": "inductor", "name": "L1", "nodes": ["a", "b"], "inductance_h": l},
            {"type": "resistor", "name": "R1", "nodes": ["b", "d"], "resistance_ohm": r},
            {"type": "thyristor", "name": "T1", "nodes": ["d", "gnd"], "gate": "g", "on_resistance_ohm": 1e-3,
             "off_resistance_ohm": 1e6},
            {"type": "diode", "name": "D1", "nodes": ["gnd", "d"], "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6},
        ]),
        json!([{"type": "node_voltage", "node": "a"}]),
    );
    m["controls"] =
        json!([{"type": "step", "name": "g", "time_s": 7e-5, "before": 1.0, "after": 0.0}]);
    let expected = v * (-(r + 1e-3) * 8.0 * half / (2.0 * l)).exp();
    for m in whole_and_in_a_part(&m) {
        let out = run(&m, "interpolated");
        let left = out.rows.last().unwrap()[0];
        assert!(
            (left - expected).abs() < 0.12 * expected,
            "{left} V for {expected} V"
        );
    }
}

#[test]
fn a_command_stays_on_the_grid_among_short_parts() {
    // With `grid` the diode takes the current over 3.1 us after the cut at 30 us, within
    // the step. S2 is told to open at 32 us: it does so at the next grid point, as
    // without the short parts, and not at the instant of the diode.
    let mut m = cut("2s-dirk", 3e-5, diode("a", "b"), 1e9);
    m["components"].as_array_mut().unwrap().extend([
        json!({"type": "capacitor", "name": "C1", "nodes": ["a", "b"], "capacitance_f": 1e-10}),
        json!({"type": "switch", "name": "S2", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": 3.2e-5,
               "open_at_current_zero": false, "on_resistance_ohm": 1e8, "off_resistance_ohm": 1e9}),
    ]);
    for m in whole_and_in_a_part(&m) {
        let out = run(&m, "grid");
        let at = |name: &str| -> Vec<f64> {
            let own = out.stats.events.iter().filter(|e| e.component == name);
            own.map(|e| (e.time_s / H * 1e6).round() / 1e6).collect()
        };
        assert!(at("D1")[0] > 3.2 && at("D1")[0] < 3.4, "{:?}", at("D1"));
        assert_eq!(at("S2"), [4.0]);
    }
}

#[test]
fn a_diode_that_closes_while_another_opens_hides_nothing() {
    // A source that jumps from -50 V to 100 V charges 1 uF through a coil and
    // a diode in half a swing of 0.2 steps, to twice its voltage. A diode of a
    // circuit of its own comes to its current zero in the step before the one
    // in which that diode closes, or not: only diodes act at the grid point,
    // and the half steps after the zero hid the overshoot (100 V was left).
    let (l, c) = ((0.2 * H / std::f64::consts::PI).powi(2) / 1e-6, 1e-6);
    let f = 1.0 / (60.0 * H);
    for method in METHODS {
        for zero in [18.5, 19.05, 19.3, 19.9] {
            let m = model(
                method,
                H,
                3e-4,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform":
                        {"type": "table", "times_s": [0.0, 19.5 * H, 19.5001 * H], "values": [-50.0, -50.0, 100.0]}},
                    {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": l},
                    {"type": "diode", "name": "D1", "nodes": ["a", "b"]},
                    {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": c},
                    {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 1e5},
                    {"type": "voltage_source", "name": "E2", "nodes": ["u", "gnd"], "waveform":
                        {"type": "sine", "amplitude": 100.0, "frequency_hz": f, "phase_deg": 180.0 - 360.0 * f * zero * H}},
                    {"type": "diode", "name": "D2", "nodes": ["u", "v"]},
                    {"type": "resistor", "name": "R2", "nodes": ["v", "gnd"], "resistance_ohm": 10.0},
                    // Keeps the two in one part of a divided circuit.
                    {"type": "resistor", "name": "R3", "nodes": ["v", "s"], "resistance_ohm": 1e6},
                ]),
                json!([{"type": "node_voltage", "node": "b"}]),
            );
            // With `grid` the late diode keeps its half steps.
            let switchings = if zero == 18.5 {
                &SWITCHINGS[..]
            } else {
                &SWITCHINGS[1..]
            };
            for switching in switchings {
                for m in whole_and_in_a_part(&m) {
                    let v = run(&m, switching).rows[25][0];
                    assert!(
                        (v - 199.5).abs() < 1.0,
                        "{method} {switching} {zero} {}: {v} V",
                        m["simulation"]["partitioning"]
                    );
                }
            }
        }
    }
}

#[test]
fn a_diode_that_the_zero_of_another_closes_is_looked_at() {
    // The current of L2 charges C2 from 160 V to 220 V through D2, which opens at
    // the current zero after 5.5 steps, a sixth of a period. The voltage at L2
    // falls to the 100 V of the source there, and D3 closes at that very
    // instant: C3 swings from 150 V to 50 V in half a swing of 0.2 steps, and
    // stays there.
    let w = std::f64::consts::PI / 3.0 / (5.5 * H);
    let l = 1.0 / (w * w * 1e-5);
    let current = 60.0 * f64::sqrt(3.0) * w * 1e-5;
    let c = (0.2 * H / std::f64::consts::PI).powi(2) / l;
    for method in METHODS {
        let m = model(
            method,
            H,
            1.2e-4,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                {"type": "inductor", "name": "L2", "nodes": ["s", "a"], "inductance_h": l, "initial_current_a": current},
                {"type": "diode", "name": "D2", "nodes": ["a", "b"]},
                {"type": "capacitor", "name": "C2", "nodes": ["b", "gnd"], "capacitance_f": 1e-5, "initial_voltage_v": 160.0},
                {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1e6},
                {"type": "diode", "name": "D3", "nodes": ["c", "a"]},
                {"type": "capacitor", "name": "C3", "nodes": ["c", "gnd"], "capacitance_f": c, "initial_voltage_v": 150.0},
                {"type": "resistor", "name": "R3", "nodes": ["c", "gnd"], "resistance_ohm": 1e8},
            ]),
            json!([{"type": "node_voltage", "node": "c"}]),
        );
        for m in whole_and_in_a_part(&m) {
            let v = run(&m, "interpolated").rows[9][0];
            assert!(
                (v - 50.0).abs() < 1.0,
                "{method} {}: {v} V",
                m["simulation"]["partitioning"]
            );
        }
    }
}

#[test]
fn a_capacitor_that_a_rectifier_charges_from_the_start_reaches_the_peak() {
    // 293 V on a capacitor of 100 V through a coil and a diode from t = 0,
    // half a swing of 0.05 to 0.4 steps: 2 * 293 V - 100 V, less what 100 kohm
    // take. The half steps at the start of a trapezoidal run left 293 V.
    let c = 1e-6;
    for method in METHODS {
        for half in [0.05, 0.2, 0.4] {
            let l = (half * H / std::f64::consts::PI).powi(2) / c;
            let m = model(
                method,
                H,
                1e-4,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform": {"type": "dc", "value": 293.0}},
                    {"type": "resistor", "name": "RE", "nodes": ["e", "s"], "resistance_ohm": 1e-3},
                    {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": l},
                    {"type": "diode", "name": "D1", "nodes": ["a", "b"]},
                    {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": c, "initial_voltage_v": 100.0},
                    {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 1e5},
                ]),
                json!([{"type": "node_voltage", "node": "b"}]),
            );
            for switching in SWITCHINGS {
                for m in whole_and_in_a_part(&m) {
                    let v = run(&m, switching).rows[5][0];
                    assert!(
                        (v - 484.0).abs() < 3.0,
                        "{method} {switching} {half} {}: {v} V",
                        m["simulation"]["partitioning"]
                    );
                }
            }
        }
    }
}

#[test]
fn a_step_of_one_stage_is_not_compared_with_an_earlier_step() {
    // A pulse of the source charges 1.4 nF behind 157 ohm for 0.08 steps and
    // then takes it to -800 V. The gap must not spark over: its voltage stays
    // below the 850 V. The derivatives that the look at the start of the run
    // (or short parts before) had left hid the overshoot of a trapezoidal step
    // after the pulse, which took the voltage beyond them.
    for method in METHODS {
        let t = 1.0718e-4;
        let m = model(
            method,
            H,
            2e-4,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "table",
                    "times_s": [0.0, t, t + 2e-7, t + 9.9e-7, t + 1.99e-6], "values": [-200.0, -200.0, 1100.0, 1100.0, -800.0]}},
                {"type": "resistor", "name": "RS", "nodes": ["s", "b"], "resistance_ohm": 157.0},
                {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": 1.376e-9},
                {"type": "resistor", "name": "RD", "nodes": ["b", "d"], "resistance_ohm": 95.0},
                {"type": "diode", "name": "D1", "nodes": ["d", "gnd"]},
                {"type": "nonlinear_resistor", "name": "G1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 852.0,
                 "characteristic": {"type": "table", "voltage_v": [400.0, 800.0], "current_a": [10.0, 20.0], "symmetric": true}},
            ]),
            json!([{"type": "node_voltage", "node": "b"}]),
        );
        for m in whole_and_in_a_part(&m) {
            let out = run(&m, "interpolated");
            assert!(
                !out.stats.events.iter().any(|e| e.component == "G1"),
                "{method} {}: {:?}",
                m["simulation"]["partitioning"],
                out.stats.events
            );
        }
    }
}

/// A source of `volts` with two coils of `l` in series that `resistance` joins:
/// nothing else holds the nodes of it once SX opened at `open`. `R2` leads from
/// the source to the node a.
fn two_coils(volts: f64, l: (f64, f64), resistance: f64, open: f64, r2: f64) -> Vec<Value> {
    json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": volts}},
        {"type": "inductor", "name": "LX", "nodes": ["s", "x"], "inductance_h": l.0},
        {"type": "resistor", "name": "RM", "nodes": ["x", "y"], "resistance_ohm": resistance},
        {"type": "inductor", "name": "LY", "nodes": ["y", "gnd"], "inductance_h": l.1},
        {"type": "switch", "name": "SX", "nodes": ["y", "gnd"], "initially_closed": true, "open_time_s": open,
         "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9},
        {"type": "resistor", "name": "R2", "nodes": ["a", "s"], "resistance_ohm": r2},
    ])
    .as_array()
    .unwrap()
    .clone()
}

#[test]
fn a_part_whose_solution_rounding_alone_fixes_is_made_longer() {
    // 0.1 to 1 micro-ohm joins two coils of 1 H and more that nothing else holds
    // once SX opened. Their matrix is sound over a step, but over a short part of
    // the step in which S1 cuts L1 rounding alone fixes its solution, and E208
    // ended a run that completes without the short parts. The parts are made
    // longer, and the current of L1 turns round nearly as it does without the
    // two coils: the longer parts follow it less closely. In the last circuit
    // the trial solution that settles the diode after S1 is refused as well.
    for (l, i, c, cut_at, resistance, ly, within) in [
        (0.01, 10.0, 1e-10, 4.03e-5, 1e-6, 1.0, 0.03),
        (0.01, 10.0, 1e-10, 4.03e-5, 1e-7, 1.0, 0.03),
        (0.003, 5.0, 3e-11, 3e-5, 2e-7, 2.0, 0.25),
    ] {
        for method in METHODS {
            let mut m = cut(method, cut_at, diode("a", "b"), 1e9);
            m["simulation"]["end_time_s"] = json!(1e-4);
            let of = m["components"].as_array_mut().unwrap();
            of[0]["inductance_h"] = json!(l);
            of[0]["initial_current_a"] = json!(i);
            of.push(json!({"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": c}));
            let alone = m.clone();
            let of = m["components"].as_array_mut().unwrap();
            of.extend(two_coils(600.0, (1.0, ly), resistance, 2e-5, 1e6));
            for switching in SWITCHINGS {
                let end = run(&alone, switching).rows[10][0];
                assert!(end < -0.9 * i, "{method} {switching}: {end} A");
                for m in whole_and_in_a_part(&m) {
                    let i = run(&m, switching).rows[10][0];
                    let what = format!(
                        "{method} {switching} {resistance} {}",
                        m["simulation"]["partitioning"]
                    );
                    assert!(
                        (i / end - 1.0).abs() < within,
                        "{what}: {i} A, alone {end} A"
                    );
                }
            }
        }
    }
}

#[test]
fn a_part_that_sums_started_is_made_longer_too() {
    // The two coils without SX: rounding alone fixes their node at t = 0+, and sums of
    // the node equations start the run (ADR 0017). From then on a matrix that is
    // refused ended it, and that of the first short part is. The parts are made longer
    // instead, and L1 swings as it does without the two coils.
    for method in METHODS {
        let mut m = cut(method, 4.03e-5, diode("a", "b"), 1e9);
        m["simulation"]["end_time_s"] = json!(1e-4);
        let of = m["components"].as_array_mut().unwrap();
        of.push(json!({"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-10}));
        let alone = m.clone();
        // With less resistance hardly a part shorter than the step has a matrix that
        // passes, the trial that settles the diode where the current turns included. The
        // run ends all the same.
        let mut near = m.clone();
        let of = near["components"].as_array_mut().unwrap();
        of.extend(
            two_coils(600.0, (1.0, 1.0), 1e-5, 2e-5, 1e6)
                .into_iter()
                .filter(|c| c["name"] != "SX"),
        );
        for m in whole_and_in_a_part(&near) {
            run(&m, "grid");
        }
        let of = m["components"].as_array_mut().unwrap();
        of.extend(
            two_coils(600.0, (1.0, 1.0), 1e-4, 2e-5, 1e6)
                .into_iter()
                .filter(|c| c["name"] != "SX"),
        );
        for switching in SWITCHINGS {
            let end = run(&alone, switching).rows[10][0];
            assert!(end < -9.0, "{method} {switching}: {end} A");
            for m in whole_and_in_a_part(&m) {
                let i = run(&m, switching).rows[10][0];
                assert!(
                    (i / end - 1.0).abs() < 0.03,
                    "{method} {switching}: {i} A, alone {end} A"
                );
            }
        }
    }
}

#[test]
fn what_is_left_of_a_step_after_a_refused_part_does_not_turn_the_current_round() {
    // As above, with 0.28 micro-ohm between coils of 4.8 H and 2.9 H at 1 us: the parts
    // are made longer to half a step, and what is left of the step after S1 cut
    // 86 A, 0.62 of it, is one part. 2S-DIRK overshot in it to -118 A, which D1
    // carried on without a warning. Once D1 blocks, only the current of E1
    // through R2 and L1 is left, 250 V / 29 kohm = 8.6 mA.
    for method in METHODS {
        let mut m = cut(method, 7.3755e-6, table_diode("a", "b"), 1e9);
        m["simulation"]["time_step_s"] = json!(1e-6);
        m["simulation"]["end_time_s"] = json!(1.6e-5);
        let of = m["components"].as_array_mut().unwrap();
        of[0]["inductance_h"] = json!(6.05e-5);
        of[0]["initial_current_a"] = json!(85.9);
        of[2]["resistance_ohm"] = json!(0.1);
        of.extend(two_coils(250.0, (4.76, 2.88), 2.81e-7, 1.5e-6, 2.9e4));
        for switching in SWITCHINGS {
            for m in whole_and_in_a_part(&m) {
                let rows = run(&m, switching).rows;
                assert!(rows[7][0] > 84.0, "{method} {switching}: {} A", rows[7][0]);
                for row in &rows[9..] {
                    let what = format!("{method} {switching} {}", m["simulation"]["partitioning"]);
                    assert!((row[0] - 8.6e-3).abs() < 0.05, "{what}: {} A", row[0]);
                }
            }
        }
    }
}

#[test]
fn a_longer_trial_solution_reads_the_sources_at_the_same_instant() {
    // The current of the gap GF ends at 103.8 us, the very start of a part. The
    // states are settled again there with the sources at the instant itself, first
    // with a trial step that E208 refuses, then with longer ones. With the sources
    // at the end of those GF sparked over again at once; with steps of 0.1 us (and
    // 1 mohm between LX and LY) it does so at 104.7 us.
    let mut m = cut("2s-dirk", 6e-5, diode("a", "b"), 1e9);
    m["simulation"]["end_time_s"] = json!(1.2e-4);
    let of = m["components"].as_array_mut().unwrap();
    of[0]["inductance_h"] = json!(2e-4);
    of[0]["initial_current_a"] = json!(40.0);
    of[2]["resistance_ohm"] = json!(2e-3);
    of.extend(two_coils(70.0, (0.08, 0.082), 2.8e-9, 2e-5, 1e9));
    of.extend(
        json!([
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1e-10},
            {"type": "voltage_source", "name": "EF", "nodes": ["f", "gnd"], "waveform":
                {"type": "sine", "amplitude": 200.0, "frequency_hz": 72e3, "phase_deg": 6.0}},
            {"type": "resistor", "name": "RF", "nodes": ["f", "g"], "resistance_ohm": 0.3},
            {"type": "nonlinear_resistor", "name": "GF", "nodes": ["g", "u"], "sparkover_voltage_v": 70.0,
             "characteristic": {"type": "table", "voltage_v": [7.0, 14.0], "current_a": [1.0, 10.0], "symmetric": true}},
            {"type": "resistor", "name": "RG", "nodes": ["u", "a"], "resistance_ohm": 40.0},
            {"type": "resistor", "name": "RG2", "nodes": ["g", "s"], "resistance_ohm": 1e6},
        ])
        .as_array()
        .unwrap()
        .clone(),
    );
    for m in whole_and_in_a_part(&m) {
        let out = run(&m, "grid");
        let sparks = out
            .stats
            .events
            .iter()
            .filter(|e| e.component == "GF" && e.action == "close");
        let first = sparks.map(|e| e.time_s).find(|t| *t > 1e-4).unwrap();
        assert!(
            (first - 1.047e-4).abs() < 2e-7,
            "{} {first}",
            m["simulation"]["partitioning"]
        );
    }
}

#[test]
fn what_a_late_diode_leaves_is_not_followed() {
    // With `grid` an element that waits for a zero acts up to a step after it, with a reverse
    // current that never flowed. Short parts that follow it charge the small
    // capacitor C3 to thousands of volts, and D2 keeps them. Without that
    // current C3 swings about the source and stays within `bound`, the largest
    // distance from it that a voltage at the coil can have.
    let mut circuits = Vec::new();
    // D2 is closed by the zero of D1 itself (-6480 V).
    circuits.push((
        handover(253.1, 2.807e-4, 272.6, 1.0166e-5, 450.3, 1.7556e-9, 337.2),
        json!([]),
        500.0,
    ));
    // The same beside a switch of a circuit of its own (-2820 V).
    let beside = |t: f64, before: f64| {
        let c = json!([
            {"type": "voltage_source", "name": "E4", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "controlled_switch", "name": "S4", "nodes": ["p", "r"], "gate": "g"},
            {"type": "resistor", "name": "R4", "nodes": ["r", "gnd"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "R5", "nodes": ["r", "s"], "resistance_ohm": 1e9},
        ]);
        let gate = json!([{"type": "step", "name": "g", "time_s": t, "before": before, "after": 1.0 - before}]);
        (c.as_array().unwrap().clone(), gate)
    };
    let mut c = handover(88.5, 1.2505e-4, 167.92, 6.377e-5, 125.7, 6.525e-10, 100.7);
    let (switch, gate) = beside(1.3e-4, 1.0);
    c.extend(switch);
    circuits.push((c, gate, 200.0));
    // A rectifier with a clamp at the node of its coil (-698 V).
    let c = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform":
            {"type": "sine", "amplitude": 185.5, "frequency_hz": 5e3, "phase_deg": 151.0}},
        {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": 5.535e-5},
        {"type": "resistor", "name": "R1", "nodes": ["s", "a"], "resistance_ohm": 16460.0},
        {"type": "diode", "name": "D1", "nodes": ["a", "b"], "off_resistance_ohm": 1e6},
        {"type": "capacitor", "name": "C2", "nodes": ["b", "gnd"], "capacitance_f": 1.829e-5, "initial_voltage_v": 92.05},
        {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 51.08},
        {"type": "diode", "name": "D2", "nodes": ["q", "a"], "off_resistance_ohm": 1e6},
        {"type": "capacitor", "name": "C3", "nodes": ["q", "gnd"], "capacitance_f": 3.464e-8, "initial_voltage_v": 123.95},
        {"type": "resistor", "name": "R3", "nodes": ["q", "b"], "resistance_ohm": 46554.0},
    ]);
    circuits.push((c.as_array().unwrap().clone(), json!([]), 400.0));
    // Two coils meet at D1, which carries the difference of their currents:
    // both go on when it comes to its zero, as the switch acts (-949 V).
    let c = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 114.3}},
        {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": 1.8919e-4, "initial_current_a": 28.167},
        {"type": "diode", "name": "D1", "nodes": ["a", "b"], "off_resistance_ohm": 1e6},
        {"type": "voltage_source", "name": "E2", "nodes": ["b", "gnd"], "waveform": {"type": "dc", "value": 140.56}},
        {"type": "inductor", "name": "L2", "nodes": ["a", "m"], "inductance_h": 3.3129e-4, "initial_current_a": 20.664},
        {"type": "voltage_source", "name": "E3", "nodes": ["m", "gnd"], "waveform": {"type": "dc", "value": 82.51}},
        table_diode("q", "a"),
        {"type": "capacitor", "name": "C3", "nodes": ["q", "gnd"], "capacitance_f": 2.7448e-10, "initial_voltage_v": 106.46},
        {"type": "resistor", "name": "R3", "nodes": ["q", "gnd"], "resistance_ohm": 4.0576e5},
        {"type": "capacitor", "name": "C4", "nodes": ["a", "gnd"], "capacitance_f": 4.47e-11, "initial_voltage_v": 114.3},
    ]);
    let mut c = c.as_array().unwrap().clone();
    c[6]["name"] = json!("D2");
    let (switch, gate) = beside(3e-5, 0.0);
    c.extend(switch);
    circuits.push((c, gate, 300.0));
    // A contact that waits for the current zero opens as late (-1620 V).
    let c = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform":
            {"type": "sine", "amplitude": 116.88, "frequency_hz": 1339.58, "phase_deg": 53.3}},
        {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": 2.4290e-4},
        {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 2.1858e-4,
         "open_at_current_zero": true},
        {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 0.0937},
        {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1.92e-11},
        {"type": "resistor", "name": "RP", "nodes": ["a", "gnd"], "resistance_ohm": 20444.0},
        {"type": "diode", "name": "D1", "nodes": ["a", "q"]},
        {"type": "capacitor", "name": "C3", "nodes": ["q", "gnd"], "capacitance_f": 2.762e-10},
        {"type": "resistor", "name": "R3", "nodes": ["q", "gnd"], "resistance_ohm": 2.0444e5},
    ]);
    circuits.push((c.as_array().unwrap().clone(), json!([]), 300.0));
    for method in METHODS {
        for (n, (c, controls, bound)) in circuits.iter().enumerate() {
            let mut m = model(
                method,
                H,
                6e-4,
                json!(c),
                json!([{"type": "node_voltage", "node": "q"}]),
            );
            m["controls"] = controls.clone();
            for m in whole_and_in_a_part(&m) {
                for (k, row) in run(&m, "grid").rows.iter().enumerate() {
                    assert!(
                        row[0].abs() < *bound,
                        "{method} circuit {n} {}: {} V in row {k}",
                        m["simulation"]["partitioning"],
                        row[0]
                    );
                }
            }
        }
    }
}

#[test]
fn a_current_that_ends_in_the_last_short_part_leaves_no_voltage() {
    // The current of 20 mH goes on through a table diode into 12 kV after S1
    // opened, falls by 6 A in a step and ends in the last short part of a step,
    // the longest one. The current was right, but the voltage of the coil in the
    // row at the end of the step was 2.4 kV, the other way round: the error of
    // that part is small beside the 10 A before the cut. In truth it is 0 after
    // the current ended.
    for method in METHODS {
        for (switching, open, i) in [("interpolated", 2.7e-5, 10.92), ("grid", 3e-5, 9.12)] {
            let m = model(
                method,
                H,
                8e-5,
                json!([
                    {"type": "inductor", "name": "L1", "nodes": ["gnd", "a"], "inductance_h": 0.02,
                     "initial_current_a": i},
                    {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": open,
                     "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
                    table_diode("a", "b"),
                    {"type": "voltage_source", "name": "E1", "nodes": ["b", "gnd"], "waveform":
                        {"type": "dc", "value": 12e3}},
                ]),
                json!([{"type": "branch_voltage", "component": "L1"}, {"type": "branch_current", "component": "L1"}]),
            );
            for m in whole_and_in_a_part(&m) {
                let rows = run(&m, switching).rows;
                let what = format!("{method} {switching} {}", m["simulation"]["partitioning"]);
                // The current ends at 45.2 us.
                assert!((rows[4][0] + 12e3).abs() < 30.0, "{what}: {:?}", rows[4]);
                assert!(rows[5][0].abs() < 30.0, "{what}: {} V", rows[5][0]);
                assert!(rows[5][1].abs() < 0.01, "{what}: {} A", rows[5][1]);
            }
        }
    }
}

#[test]
fn a_current_that_ends_in_a_step_of_three_stages_leaves_no_voltage() {
    // S1 opens within a step, and the trapezoidal rule takes three stages in the
    // two steps after it. The current of 20 mH falls by 6 A in a step into 12 kV
    // behind a table diode and ends in one of them. The last stage starts from
    // the derivative of the one before: the voltage of the coil was up to 1.46
    // times the 12 kV, the other way round, and the trapezoidal rule kept it with
    // a change of sign at every step, or let the current flow again (0.41 A).
    // In truth it is -12 kV before the current ends and 0 after it. The row at the
    // end of the step in which it ends lies between them where only the last
    // stage reaches the end, and 24 V are left of that in the next row. L2, at
    // 100 V in the same matrix, tells whether a step that is solved again starts
    // where it began.
    let (e, fall) = (12e3, 6.0);
    for open in [2.1, 2.35, 2.6, 2.85] {
        for end in [3.1, 3.2, 3.5, 3.8, 3.958, 4.1, 4.2, 4.5, 4.8, 4.958] {
            if end > open + 2.0 && end < 4.0 {
                continue;
            }
            let m = model(
                "trapezoidal",
                H,
                1e-4,
                json!([
                    {"type": "inductor", "name": "L1", "nodes": ["gnd", "a"], "inductance_h": e * H / fall,
                     "initial_current_a": fall * (end - open)},
                    {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true,
                     "open_time_s": open * H, "open_at_current_zero": false, "on_resistance_ohm": 1e-3,
                     "off_resistance_ohm": 1e7},
                    table_diode("a", "b"),
                    {"type": "voltage_source", "name": "E1", "nodes": ["b", "gnd"], "waveform": {"type": "dc", "value": e}},
                    {"type": "voltage_source", "name": "E2", "nodes": ["c", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                    {"type": "inductor", "name": "L2", "nodes": ["c", "gnd"], "inductance_h": 1e-3},
                    {"type": "resistor", "name": "R2", "nodes": ["c", "a"], "resistance_ohm": 1e9},
                ]),
                json!([
                    {"type": "branch_voltage", "component": "L1"},
                    {"type": "branch_current", "component": "L1"},
                    {"type": "branch_current", "component": "L2"},
                ]),
            );
            // Without a line nothing else saves the state at the start of a step.
            let [whole, part] = whole_and_in_a_part(&m);
            for m in [m, whole, part] {
                let rows = run(&m, "interpolated").rows;
                let part = &m["simulation"]["partitioning"];
                for (k, row) in rows.iter().enumerate().skip(3) {
                    let what = format!("{open} {end} {part}, row {k}: {row:?}");
                    let (t, i) = (k as f64, fall * (end - k as f64));
                    if t < end {
                        assert!((row[0] + e).abs() < 0.003 * e, "{what}");
                        assert!((row[1] - i).abs() < 0.02, "{what}");
                    } else if t < end + 1.0 {
                        assert!(row[0] > -1.003 * e && row[0] < 0.01 * e, "{what}");
                        assert!(row[1].abs() < 0.05, "{what}");
                    } else {
                        assert!(row[0].abs() < 0.003 * e && row[1].abs() < 0.01, "{what}");
                    }
                    assert!((row[2] - t).abs() < 1e-3, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_current_that_ended_earlier_does_not_shorten_the_last_part() {
    // The current of L1, cut at 30 us, goes on through a table diode and ends
    // at 52 us. That of L2 rings with 0.47 nF all the time, faster than the step.
    // The last part of a step is shorter only where the diode blocked in that
    // part. Compared with a segment that an earlier step noted, it was so in
    // the steps after 60 us too: 166 solutions instead of 76. The currents are the
    // same within 0.1 % of their largest value, so only the count tells.
    let m = model(
        "trapezoidal",
        H,
        1.4e-4,
        json!([
            {"type": "inductor", "name": "L1", "nodes": ["gnd", "a"], "inductance_h": 1.1e-3, "initial_current_a": 60.0},
            {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": 3e-5,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
            {"type": "nonlinear_resistor", "name": "D1", "nodes": ["a", "b"], "characteristic":
                {"type": "table", "voltage_v": [-1.0, 0.0, 1.0], "current_a": [-2e-8, 0.0, 1e4], "symmetric": false}},
            {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": 4e-6, "initial_voltage_v": 2920.0},
            {"type": "resistor", "name": "R1", "nodes": ["q", "a"], "resistance_ohm": 6e3},
            {"type": "switch", "name": "S2", "nodes": ["q", "gnd"], "initially_closed": true, "open_time_s": 3.3e-5,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
            {"type": "resistor", "name": "R2", "nodes": ["a", "c"], "resistance_ohm": 4e4},
            {"type": "inductor", "name": "L2", "nodes": ["gnd", "c"], "inductance_h": 1e-3, "initial_current_a": 80.0},
            {"type": "resistor", "name": "R3", "nodes": ["c", "s"], "resistance_ohm": 0.2},
            {"type": "capacitor", "name": "C2", "nodes": ["s", "gnd"], "capacitance_f": 4.7e-10},
        ]),
        json!([{"type": "branch_current", "component": "L1"}]),
    );
    for m in whole_and_in_a_part(&m) {
        let solves = run(&m, "grid").stats.solves;

        assert!(
            solves < 130,
            "{} {solves} solutions",
            m["simulation"]["partitioning"]
        );
    }
}

#[test]
fn a_corner_in_the_step_after_short_parts_takes_its_three_stages() {
    // L1 is cut at 30 us and solved in short parts; under the trapezoidal rule
    // the step after them, from 40 us, is one of 2S-DIRK. The source begins to
    // rise in that step or at its start, and the stages after a corner go
    // first, in the whole circuit as in a part: 1 uF then takes 3.4 A (2.5 A in
    // truth) at 50 us with `grid`, and 5.1 A with the step of 2S-DIRK.
    for corner in [4e-5, 4.4e-5] {
        let mut m = cut("trapezoidal", 3e-5, diode("a", "b"), 1e9);
        m["components"].as_array_mut().unwrap().extend(
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform":
                    {"type": "table", "times_s": [0.0, corner, corner + 4e-5], "values": [0.0, 0.0, 100.0]}},
                {"type": "resistor", "name": "R2", "nodes": ["s", "c"], "resistance_ohm": 0.01},
                {"type": "capacitor", "name": "C1", "nodes": ["c", "gnd"], "capacitance_f": 1e-6},
                {"type": "resistor", "name": "R3", "nodes": ["c", "a"], "resistance_ohm": 1e5},
            ])
            .as_array()
            .unwrap()
            .clone(),
        );
        m["outputs"] = json!([{"type": "branch_current", "component": "C1"}]);
        for switching in SWITCHINGS {
            let [whole, part] = whole_and_in_a_part(&m).map(|m| run(&m, switching).rows);
            assert_eq!(whole, part, "{corner} {switching}");
            assert!(whole[5][0] < 3.5, "{corner} {switching}: {} A", whole[5][0]);
        }
    }
}

#[test]
fn a_breaker_does_not_open_in_the_inrush_of_a_diode_that_closed_late() {
    // The breaker S1 waits for its current zero from 84 us on. At 320 us D1
    // closes with `grid`, up to a step late, and 17 uF take the excess voltage
    // from the 0.18 uF behind S1 and the 0.35 uF before it. In the short parts
    // the current of S1, -160 A, went through zero in that inrush: S1 opened
    // and the coil behind it left 4.2 kV. It carries on in truth (`interpolated`
    // with steps of 50 ns) and nothing goes beyond 1.1 kV.
    for method in METHODS {
        let m = model(
            method,
            H,
            4e-4,
            json!([
                {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform":
                    {"type": "sine", "amplitude": 1000.0, "frequency_hz": 1438.0, "phase_deg": 196.0}},
                {"type": "inductor", "name": "L1", "nodes": ["e", "a"], "inductance_h": 2.2e-4},
                {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 3.5e-7},
                {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 8.4e-5,
                 "open_at_current_zero": true},
                {"type": "capacitor", "name": "C2", "nodes": ["b", "gnd"], "capacitance_f": 1.8e-7},
                {"type": "inductor", "name": "L2", "nodes": ["b", "m"], "inductance_h": 1.1e-3},
                {"type": "resistor", "name": "R2", "nodes": ["m", "gnd"], "resistance_ohm": 0.12},
                {"type": "diode", "name": "D1", "nodes": ["b", "q"]},
                {"type": "capacitor", "name": "C3", "nodes": ["q", "gnd"], "capacitance_f": 1.7e-5},
                {"type": "resistor", "name": "R3", "nodes": ["q", "gnd"], "resistance_ohm": 55.0},
            ]),
            json!([{"type": "node_voltage", "node": "b"}]),
        );
        for switching in SWITCHINGS {
            for m in whole_and_in_a_part(&m) {
                let out = run(&m, switching);
                let what = format!("{method} {switching} {}", m["simulation"]["partitioning"]);
                assert!(
                    !out.stats.events.iter().any(|e| e.component == "S1"),
                    "{what}: {:?}",
                    out.stats.events
                );
                for row in &out.rows {
                    assert!(row[0].abs() < 1500.0, "{what}: {} V", row[0]);
                }
            }
        }
    }
}

#[test]
fn a_spike_among_short_parts_keeps_no_diode_from_conducting() {
    // S1 has no blocking resistance: the current of the coil that it cuts goes
    // through the 1 Mohm of the diode beside it, 5 MV to 1 GV for some
    // nanoseconds, in short parts of the step. The thresholds of the diodes are
    // 1e-6 of the largest voltage so far. With that spike in it the rectifier
    // in the same matrix, which only 10 kohm join to the coil, conducted later or
    // never again (0 V behind 1000 A and 325 V). Its voltage is known: the
    // positive half waves. S1 opens at the grid point 203, or 0.4 of a step after
    // it, or so close to the end of the step that the row there still has
    // something of the spike. With `grid` a diode acts up to a step late, 0.3 % of
    // the amplitude at a zero.
    for (current, volts) in [(5.0, 24.0), (100.0, 100.0), (1000.0, 325.0)] {
        for (switching, open) in [
            ("grid", 203.0),
            ("interpolated", 203.4),
            ("interpolated", 203.997),
        ] {
            let m = model(
                "2s-dirk",
                H,
                0.04,
                json!([
                    {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": current}},
                    {"type": "resistor", "name": "R1", "nodes": ["s", "p"], "resistance_ohm": 1.0},
                    {"type": "inductor", "name": "L1", "nodes": ["p", "a"], "inductance_h": 0.01, "initial_current_a": current},
                    {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": open * H,
                     "open_at_current_zero": false},
                    {"type": "diode", "name": "D1", "nodes": ["gnd", "a"]},
                    {"type": "voltage_source", "name": "E2", "nodes": ["u", "gnd"], "waveform":
                        {"type": "sine", "amplitude": volts, "frequency_hz": 50.0}},
                    {"type": "resistor", "name": "RJ", "nodes": ["s", "u"], "resistance_ohm": 1e4},
                    {"type": "diode", "name": "D2", "nodes": ["u", "w"]},
                    {"type": "resistor", "name": "R2", "nodes": ["w", "gnd"], "resistance_ohm": 10.0},
                ]),
                json!([{"type": "node_voltage", "node": "w"}]),
            );
            for m in whole_and_in_a_part(&m) {
                let out = run(&m, switching);
                let part = &m["simulation"]["partitioning"];
                for (t, row) in out.t.iter().zip(&out.rows).skip(2010) {
                    let v = volts * (2.0 * std::f64::consts::PI * 50.0 * t).sin().max(0.0);
                    assert!(
                        (row[0] - v).abs() < 4e-3 * volts,
                        "{current} A {volts} V {switching} {open} {part}: {} V, {v} V at {t} s",
                        row[0]
                    );
                }
            }
        }
    }
}

#[test]
fn an_oscillation_goes_on_being_followed_in_a_part_of_its_own() {
    // S1 leaves 0.1 mH and 0.412 uF at 3 kV, which then swing without a loss,
    // half a swing in 1.01 steps, and cuts the current of L2, which ends in the diode.
    // The short parts go on in every step after it. Each of them has to put off the
    // steps that a part takes without a look: where one did not, the part of the
    // circuit went back to whole steps after two of them, and the energy of the
    // swing fell to a third in two steps more. Solved as a whole it did not.
    let (e, l, c) = (-3000.0, 1e-4, 4.12e-7);
    let h = 2e-5;
    let m = model(
        "2s-dirk",
        h,
        46.0 * h,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": e}},
            {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": l, "initial_current_a": -50.0},
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": c},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 18.0 * h,
             "open_at_current_zero": false, "on_resistance_ohm": 5e-4, "off_resistance_ohm": 5e7},
            {"type": "inductor", "name": "L2", "nodes": ["b", "d"], "inductance_h": 3e-4, "initial_current_a": -50.0},
            {"type": "resistor", "name": "R2", "nodes": ["d", "gnd"], "resistance_ohm": 100.0},
            {"type": "switch", "name": "S2", "nodes": ["b", "q"], "initially_closed": false, "close_time_s": 10.0 * h,
             "on_resistance_ohm": 5e-4, "off_resistance_ohm": 5e7},
            {"type": "diode", "name": "D1", "nodes": ["gnd", "q"], "on_resistance_ohm": 1e-4, "off_resistance_ohm": 1e8},
        ]),
        json!([{"type": "branch_current", "component": "L1"}, {"type": "node_voltage", "node": "a"}]),
    );
    for m in whole_and_in_a_part(&m) {
        for switching in SWITCHINGS {
            let rows = run(&m, switching).rows;
            let energy = |r: &[f64]| 0.5 * l * r[0] * r[0] + 0.5 * c * (r[1] - e).powi(2);
            let start = energy(&rows[18]);
            for (k, row) in rows.iter().enumerate().skip(19) {
                let part = energy(row) / start;
                assert!(
                    (0.85..1.02).contains(&part),
                    "{switching} {}, row {k}: {part} of the energy",
                    m["simulation"]["partitioning"]
                );
            }
        }
    }
}

#[test]
fn a_voltage_after_the_short_parts_counts_for_the_thresholds() {
    // The step in which S1 cuts the coil is solved in short parts, whose largest
    // voltage does not count. That of the steps after them does: E2 gives 1000 V
    // at 100 us and 110 us, and from then on a diode has to see 1 mV before it
    // conducts. D2 sees 0.5 mV from 300 us on and stays off. Without the 1000 V its
    // threshold would be 10 uV, 1e-6 of the 10 V of the coil's source. S2 closes just
    // before: a part of the circuit takes the steps without an action another way.
    let m = model(
        "2s-dirk",
        H,
        5e-4,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
            {"type": "resistor", "name": "R1", "nodes": ["s", "p"], "resistance_ohm": 1.0},
            {"type": "inductor", "name": "L1", "nodes": ["p", "a"], "inductance_h": 0.01, "initial_current_a": 10.0},
            {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": 3e-5,
             "open_at_current_zero": false},
            {"type": "diode", "name": "D1", "nodes": ["gnd", "a"]},
            {"type": "voltage_source", "name": "E2", "nodes": ["u", "gnd"], "waveform": {"type": "table",
                "times_s": [0.0, 9e-5, 1e-4, 1.1e-4, 1.2e-4], "values": [0.0, 0.0, 1000.0, 1000.0, 0.0]}},
            {"type": "resistor", "name": "R2", "nodes": ["u", "s"], "resistance_ohm": 1e4},
            {"type": "voltage_source", "name": "E3", "nodes": ["v", "gnd"], "waveform": {"type": "table",
                "times_s": [0.0, 2.9e-4, 3e-4], "values": [-1.0, -1.0, 5e-4]}},
            {"type": "diode", "name": "D2", "nodes": ["v", "w"]},
            {"type": "resistor", "name": "R3", "nodes": ["w", "gnd"], "resistance_ohm": 1.0},
            {"type": "resistor", "name": "R4", "nodes": ["w", "s"], "resistance_ohm": 1e9},
            {"type": "switch", "name": "S2", "nodes": ["s", "x"], "initially_closed": false, "close_time_s": 9e-5},
            {"type": "resistor", "name": "R5", "nodes": ["x", "gnd"], "resistance_ohm": 100.0},
        ]),
        json!([{"type": "branch_current", "component": "D2"}, {"type": "branch_current", "component": "L1"}]),
    );
    for m in whole_and_in_a_part(&m) {
        let part = &m["simulation"]["partitioning"];
        let out = run(&m, "grid");
        assert!(
            out.rows[5][1].abs() < 0.1,
            "{part}: S1 did not cut the coil"
        );
        let acts = out.stats.events.iter().filter(|e| e.component == "D2");
        let acts: Vec<f64> = acts.map(|e| e.time_s).collect();
        assert!(acts.is_empty(), "{part}: D2 acts at {acts:?}");
    }
}

#[test]
fn a_whole_step_refused_among_short_parts_ends_the_run() {
    // S1 cuts L1 at 2 us, and its current swings with 1.8 pF: the short parts go on
    // in the next steps. At 3 us S2 lets go of the node between two coils that 0.1
    // pohm join. The last of the short parts is then the whole step, and its matrix is
    // singular to rounding. The run ends with the error that it has without short
    // parts; it went on trying the same step for ever.
    let m = model(
        "2s-dirk",
        1e-6,
        1.6e-5,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 4000.0}},
            {"type": "inductor", "name": "LA", "nodes": ["s", "x"], "inductance_h": 3.3e-3},
            {"type": "resistor", "name": "RM", "nodes": ["x", "y"], "resistance_ohm": 1e-13},
            {"type": "inductor", "name": "LB", "nodes": ["y", "gnd"], "inductance_h": 1.5e-3},
            {"type": "switch", "name": "S2", "nodes": ["y", "gnd"], "initially_closed": true, "open_time_s": 3e-6,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9},
            {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 2.2e-4, "initial_current_a": 20.0},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 2e-6,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
            {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 0.5},
            {"type": "resistor", "name": "R2", "nodes": ["a", "s"], "resistance_ohm": 2e6},
            table_diode("a", "b"),
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 1.8e-12},
            {"type": "resistor", "name": "RT", "nodes": ["y", "gnd"], "resistance_ohm": 0.01},
            {"type": "vccs", "name": "GT", "control": ["y", "gnd"], "output": ["gnd", "y"], "transconductance_s": 100.0},
        ]),
        json!([{"type": "branch_current", "component": "L1"}]),
    );
    for switching in SWITCHINGS {
        for mut m in whole_and_in_a_part(&m) {
            m["simulation"]["switching"] = json!(switching);
            let error = try_run(&m).err().expect("the run fails").to_diagnostic();
            assert!(
                error.code == "E200" || error.code == "E208",
                "{switching} {}: {}",
                m["simulation"]["partitioning"],
                error.message
            );
        }
    }
}

#[test]
fn an_overshoot_is_measured_by_the_largest_value_that_the_coil_had() {
    // 10 mH discharge through 500 ohm, half a step a time constant, and a contact cuts what is
    // left of the current beside the table of a diode. Of 100 A, 0.2 mA are left after 26 steps:
    // the overshoot is below 1e-4 of the largest current of the coil, and the step is not solved
    // again. The coil had the 100 A in steps that are looked at, since S2 acts at 10 us, but
    // in which nothing overshot. A coil that never carried more than 1 mA is solved again
    // for as small a current.
    let circuit = |current: f64, cut: f64| {
        model(
            "2s-dirk",
            H,
            (cut + 6.0) * H,
            json!([
                {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 0.01, "initial_current_a": current},
                {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": cut * H,
                 "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
                {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 500.0},
                table_diode("a", "b"),
                {"type": "switch", "name": "S2", "nodes": ["b", "c"], "close_time_s": H},
                {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 1e6},
            ]),
            json!([{"type": "branch_current", "component": "L1"}]),
        )
    };
    let (large, small) = (circuit(100.0, 26.0), circuit(1e-3, 3.0));
    for switching in SWITCHINGS {
        for (large, small) in whole_and_in_a_part(&large)
            .iter()
            .zip(&whole_and_in_a_part(&small))
        {
            let what = format!("{switching} {}", large["simulation"]["partitioning"]);
            let run_large = run(large, switching);
            let left = run_large.rows[26][0];
            assert!(left > 1e-4 && left < 3e-4, "{what}: {left} A");
            assert_eq!(run_large.stats.split_steps, 0, "{what}");
            let run_small = run(small, switching);
            let (left, after) = (run_small.rows[3][0], run_small.rows[4][0]);
            assert!(left > 1e-4 && left < 3e-4, "{what}: {left} A");
            assert_eq!(run_small.stats.split_steps, 1, "{what}");
            assert!(after.abs() < 1e-3 * left, "{what}: {after} A of {left} A");
        }
    }
}

#[test]
fn the_shortest_part_is_that_from_before_the_step_was_solved() {
    // The matrix of the step that overshot can be the worst conditioned so far, and allows only
    // longer parts than the matrices before it. The short parts that take the place of the
    // step do not wait for it. (A part of the circuit takes the condition of its matrices in
    // after a step alone.)
    // S1 cuts 1 A at the first grid point. L2 with its diode hangs on a contact that is open still,
    // and the voltage of the cut coil, some 100 kV, drives a current through it.
    let m = model(
        "2s-dirk",
        1e-6,
        2.4e-5,
        json!([
            {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 3.1e-3, "initial_current_a": 1.0},
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 1e-6,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 4.9e6},
            {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 1300.0},
            {"type": "capacitor", "name": "C1", "nodes": ["a", "gnd"], "capacitance_f": 2.3e-14},
            {"type": "switch", "name": "S2", "nodes": ["a", "f"], "close_time_s": 4.5e-6,
             "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9},
            {"type": "inductor", "name": "L2", "nodes": ["f", "g"], "inductance_h": 1.2e-3},
            {"type": "resistor", "name": "R2", "nodes": ["g", "k"], "resistance_ohm": 110.0},
            {"type": "resistor", "name": "R3", "nodes": ["k", "gnd"], "resistance_ohm": 1.5e8},
            table_diode("f", "k"),
        ]),
        json!([{"type": "branch_current", "component": "L1"}, {"type": "branch_current", "component": "L2"}]),
    );
    let mut fine = m.clone();
    fine["simulation"]["time_step_s"] = json!(5e-9);
    let fine = run(&fine, "interpolated");
    for m in whole_and_in_a_part(&m) {
        // With the length after the step, 0.76 of the largest current of L2 in the whole circuit.
        let e = errors(&run(&m, "interpolated"), &fine, 200);
        assert!(e.iter().all(|e| *e < 0.05), "{e:?}");
    }
}

#[test]
fn a_step_whose_check_is_refused_goes_on_and_says_so() {
    // S1 cuts 20 A at two steps. At the same instant the switches at z0 and z1 let go
    // of a capacitor beside a negative conductance, which takes its place in the matrix of
    // 2S-DIRK, C / (gamma d), exactly: for d of a step at z0, and of the first short part (1/1024 of
    // it) at z1. So the half steps after S1 have a solution, and the step of 2S-DIRK that tells
    // whether they hide an overshoot has none. They stay, and the next step, which does
    // overshoot, ends with half steps, too: its first short part is refused, and so would be the
    // step of 2S-DIRK after them. Current sources of 0 A join z0 and z1 to the coil in one
    // matrix, and nothing drives them. (2^-20 s is a step whose parts are exact numbers.)
    let h = 2.0_f64.powi(-20);
    let gamma = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 4000.0}}),
        json!({"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 2.2e-4, "initial_current_a": 20.0}),
        json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "initially_closed": true, "open_time_s": 2.0 * h,
               "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7}),
        json!({"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 0.5}),
        json!({"type": "resistor", "name": "R2", "nodes": ["a", "s"], "resistance_ohm": 2e6}),
        table_diode("a", "b"),
    ];
    for (z, part) in [("z0", 1.0), ("z1", 1.0 / 1024.0)] {
        let (farad, off) = (4e-9, 1e9);
        let siemens = farad / (gamma * h * part) + 1.0 / off;
        components.extend([
            json!({"type": "capacitor", "name": format!("C{z}"), "nodes": [z, "gnd"], "capacitance_f": farad}),
            json!({"type": "switch", "name": format!("S{z}"), "nodes": [z, "gnd"], "initially_closed": true, "open_time_s": 2.0 * h,
                   "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": off}),
            json!({"type": "vccs", "name": format!("G{z}"), "control": [z, "gnd"], "output": ["gnd", z], "transconductance_s": siemens}),
            json!({"type": "current_source", "name": format!("J{z}"), "nodes": ["a", z], "waveform": {"type": "dc", "value": 0.0}}),
        ]);
    }
    let m = model(
        "trapezoidal",
        h,
        16.0 * h,
        json!(components),
        json!([{"type": "branch_current", "component": "L1"}]),
    );
    for switching in SWITCHINGS {
        for m in whole_and_in_a_part(&m) {
            let r = run(&m, switching);
            // 4 kV over 2 Mohm.
            for row in &r.rows[4..] {
                assert!((row[0] - 2e-3).abs() < 1e-3, "{switching}: {} A", row[0]);
            }
            let warnings = &r.stats.warnings;
            let w = warnings.iter().find(|w| w.code == "W226").expect("W226");
            assert!(w.message.contains("could not be checked"), "{}", w.message);
            // Nothing is said of a trial whose operating points did not settle.
            let advice = "If a matrix was refused, a smaller time_step_s makes that more likely";
            assert!(w.message.contains(advice), "{}", w.message);
        }
    }
}

#[test]
fn a_step_after_short_parts_that_go_on_damps_what_still_oscillates() {
    // S1 cuts a coil beside 3.6 nH and 0.13 uF, half swings of 0.07 steps: the short parts go
    // on over some steps. Without a step of 2S-DIRK after the last of them the trapezoidal rule
    // keeps what is left of the oscillation (0.047 of the largest current on average).
    let m = model(
        "trapezoidal",
        1e-6,
        4e-5,
        json!([
            {"type": "inductor", "name": "L1", "nodes": ["s", "a"], "inductance_h": 4.731e-5, "initial_current_a": 6.485},
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 24.0}},
            {"type": "switch", "name": "S1", "nodes": ["a", "gnd"], "initially_closed": true, "open_time_s": 3e-6,
             "open_at_current_zero": false, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e7},
            {"type": "inductor", "name": "L2", "nodes": ["a", "b"], "inductance_h": 3.612e-9},
            {"type": "resistor", "name": "R2", "nodes": ["b", "c"], "resistance_ohm": 6.463e-3},
            {"type": "capacitor", "name": "C2", "nodes": ["c", "gnd"], "capacitance_f": 1.2719e-7},
            table_diode("a", "p"),
            {"type": "voltage_source", "name": "E2", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 36.0}},
        ]),
        json!([{"type": "branch_current", "component": "L2"}]),
    );
    let mut fine = m.clone();
    fine["simulation"]["method"] = json!("2s-dirk");
    fine["simulation"]["time_step_s"] = json!(5e-9);
    let fine = run(&fine, "interpolated");
    for m in whole_and_in_a_part(&m) {
        let r = run(&m, "interpolated");
        let rows = 8..r.rows.len();
        let largest = fine.rows.iter().map(|x| x[0].abs()).fold(0.0, f64::max);
        let error = rows
            .clone()
            .map(|k| (r.rows[k][0] - fine.rows[200 * k][0]).abs())
            .sum::<f64>();
        let error = error / rows.len() as f64 / largest;
        assert!(error < 0.02, "{error}");
    }
}
