//! With `"switching": "interpolated"` a command (a time of the model, a gate
//! signal) acts at its own time, whatever the condition of the matrix (#329).

mod common;

use common::{island, run_model, taken_back, Run};
use serde_json::{json, Value};

/// The time step.
const H: f64 = 1e-5;
const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

/// The signal `name`, on from `from` to `to` (in steps) by a carrier with its
/// vertex between them.
fn gate(name: &str, from: f64, to: f64) -> Vec<Value> {
    let (f, mid) = (1.0 / (90.0 * H), 0.5 * (from + to));
    vec![
        json!({"type": "triangle_wave", "name": format!("{name}t"), "frequency_hz": f,
            "minimum": 0.0, "maximum": 1.0, "phase_deg": 180.0 - 4.0 * mid}),
        json!({"type": "constant", "name": format!("{name}l"), "value": 1.0 - (to - from) / 90.0}),
        json!({"type": "comparator", "name": name,
            "inputs": [format!("{name}t"), format!("{name}l")]}),
    ]
}

/// 100 V behind 10 ohm at the node a, and with `divided` a line to a load of
/// its own; `rest` are the other components.
fn model(method: &str, divided: bool, rest: Vec<Value>, controls: Vec<Value>) -> Value {
    let mut c = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 100.0}}),
        json!({"type": "resistor", "name": "RS", "nodes": ["s", "a"], "resistance_ohm": 10.0}),
    ];
    c.extend(rest);
    if divided {
        c.push(
            json!({"type": "bergeron_line", "name": "LN", "nodes": [["s"], ["e"]],
            "length_km": 6.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}}),
        );
        c.push(
            json!({"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 300.0}),
        );
    }
    let mut m = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 20.0 * H, "method": method,
            "switching": "interpolated",
            "partitioning": if divided { "every_line" } else { "off" }},
        "components": c, "outputs": [{"type": "node_voltage", "node": "b"}]});
    if !controls.is_empty() {
        m["controls"] = json!(controls);
    }
    m
}

/// The times of the events of `name`, in steps.
fn times(run: &Run, name: &str) -> Vec<f64> {
    let own = run.stats.events.iter().filter(|e| e.component == name);
    own.map(|e| e.time_s / H).collect()
}

fn at(times: &[f64], expected: &[f64]) -> bool {
    times.len() == expected.len() && (times.iter().zip(expected)).all(|(a, b)| (a - b).abs() < 1e-5)
}

/// The circuit of #329: a contact r between a switch and 10 pF, which charge
/// within 1e-5 of a step. The switch closes and opens within 0.06 of a step
/// across a grid point, before it and after it.
#[test]
fn a_pulse_beside_a_grid_point_is_not_lost() {
    for method in METHODS {
        for r in [1e-4, 1e-6] {
            for (from, to) in [(5.97, 6.03), (5.95, 5.98), (6.01, 6.04), (5.999, 6.0005)] {
                for (gated, divided) in [(false, false), (false, true), (true, false), (true, true)]
                {
                    let mut s = json!({"type": "switch", "name": "S", "nodes": ["a", "d"],
                        "open_at_current_zero": false});
                    let mut controls = Vec::new();
                    if gated {
                        s["type"] = json!("controlled_switch");
                        s.as_object_mut().unwrap().remove("open_at_current_zero");
                        s["gate"] = json!("g");
                        s["on_resistance_ohm"] = json!(1e-3);
                        s["off_resistance_ohm"] = json!(1e13);
                        controls = gate("g", from, to);
                    } else {
                        s["close_time_s"] = json!(from * H);
                        s["open_time_s"] = json!(to * H);
                    }
                    let rest = vec![
                        s,
                        json!({"type": "resistor", "name": "R", "nodes": ["d", "b"],
                            "resistance_ohm": r}),
                        json!({"type": "resistor", "name": "RL", "nodes": ["d", "gnd"],
                            "resistance_ohm": 1e12}),
                        json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"],
                            "capacitance_f": 1e-11}),
                    ];
                    let run = run_model(&model(method, divided, rest, controls));
                    let what = format!("{method}, {r} ohm, {from} to {to}, {gated}, {divided}");
                    assert_eq!(run.stats.parts > 1, divided, "{what}");
                    let e = times(&run, "S");
                    assert!(at(&e, &[from, to]), "{what}: {e:?}");
                    let v = run.rows.last().unwrap()[0];
                    // 2S-DIRK overshoots in the short parts, also with 1 ohm for
                    // r.
                    assert!((v - 100.0).abs() < 1.0, "{what}: {v} V");
                }
            }
        }
    }
}

/// A switch puts 100 V on 10 ohm and 0.1 uF (a tenth of a step) 0.02 or 0.045 of
/// a step before a grid point (the shortest part is 0.05 of it). The rest of the step is too short to damp that mode;
/// the trapezoidal rule would carry it on with alternating signs.
#[test]
fn a_command_just_before_a_grid_point_leaves_no_oscillation() {
    for method in METHODS {
        for (divided, before) in [(false, 0.02), (false, 0.045), (true, 0.02), (true, 0.045)] {
            let rest = vec![
                json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                    "close_time_s": (6.0 - before) * H}),
                json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"],
                    "capacitance_f": 1e-7}),
                // A contact of 0.1 uohm and 10 pF: the condition of the matrix.
                json!({"type": "resistor", "name": "RW", "nodes": ["a", "w"],
                    "resistance_ohm": 1e12}),
                json!({"type": "resistor", "name": "RK", "nodes": ["w", "k"],
                    "resistance_ohm": 1e-7}),
                json!({"type": "capacitor", "name": "CK", "nodes": ["k", "gnd"],
                    "capacitance_f": 1e-11}),
            ];
            let rest = [rest, taken_back("w", 5e3).to_vec()].concat();
            let run = run_model(&model(method, divided, rest, Vec::new()));
            assert!(run.stats.max_condition_estimate > 5e9);
            assert!(at(&times(&run, "S"), &[6.0 - before]));
            assert!(run.stats.moved_instants.is_none());
            let off = |k: usize| run.rows[k][0] - 100.0;
            // One step after the grid point 4.5e-3 V are left. 2S-DIRK
            // overshoots by up to 21 % once; from the second step on both are
            // close.
            let what = format!("{method}, {divided}, {before}");
            assert!(off(7).abs() < 21.0, "{what}: {}", off(7));
            for k in 8..12 {
                assert!(off(k).abs() < 5.0, "{what}, {k}: {}", off(k));
            }
        }
    }
}

/// Beside `island` no part of a step up to about 0.05 of it can be solved as it
/// is. The run must not stop: the part is solved with the
/// matrix of a longer one, and W276 names the switch. The commands keep their
/// times and their order, and a pulse gives a capacitor no more than it should.
#[test]
fn a_part_that_cannot_be_solved_does_not_stop_the_run() {
    // 1 nF behind 10 ohm: 1e-3 of a step.
    for method in METHODS {
        for (from, to) in [
            (5.97, 9.4),
            (5.98, 6.01),
            (5.9999, 6.0001),
            (6.01, 6.013),
            (6.4, 6.42),
        ] {
            for (gated, divided) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut s = json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                    "open_at_current_zero": false});
                let mut controls = Vec::new();
                if gated {
                    s["command"] = json!("g");
                    controls = gate("g", from, to);
                } else {
                    s["close_time_s"] = json!(from * H);
                    s["open_time_s"] = json!(to * H);
                }
                let mut rest = vec![
                    s,
                    json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"],
                        "capacitance_f": 1e-9}),
                ];
                rest.extend(island("s", H));
                let run = run_model(&model(method, divided, rest, controls));
                let what = format!("{method}, {from} to {to}, {gated}, {divided}");
                assert!(at(&times(&run, "S"), &[from, to]), "{what}");
                let m = run.stats.moved_instants.as_ref();
                let m = m.unwrap_or_else(|| panic!("no W276: {what}"));
                assert!(m.moved >= 1 && m.vanished == 0, "{what}: {m:?}");
                assert_eq!(m.components, ["S"], "{what}");
                // At most the length of a short part: no command is early.
                assert!(
                    m.largest_shift_s > 0.0 && m.largest_shift_s <= 0.05 * H,
                    "{what}"
                );
                let v = run.rows.last().unwrap()[0];
                let exact = 100.0 * (1.0 - (-(to - from) * 1e3).exp());
                assert!(v > 0.0 && v < exact + 1.0, "{what}: {v} V for {exact} V");
                if to > 9.0 {
                    assert!((v - 100.0).abs() < 1.0, "{what}: {v} V");
                }
            }
        }
    }
}

/// A coil whose current rises by 100 A/s is slow against every part of a step: a
/// part with the matrix of a longer one moves it on by its own length.
#[test]
fn a_part_with_the_matrix_of_a_longer_one_takes_its_own_time() {
    for method in METHODS {
        for divided in [false, true] {
            let mut rest = vec![
                json!({"type": "switch", "name": "S", "nodes": ["s", "b"], "close_time_s": 5.97 * H,
                    "open_time_s": 1.0}),
                json!({"type": "inductor", "name": "L", "nodes": ["b", "gnd"], "inductance_h": 1.0,
                    "initial_current_a": 0.0}),
            ];
            rest.extend(island("s", H));
            let mut m = model(method, divided, rest, Vec::new());
            m["outputs"] = json!([{"type": "branch_current", "component": "L"}]);
            let run = run_model(&m);
            assert!(run.stats.moved_instants.is_some());
            for (k, row) in run.rows.iter().enumerate().skip(7) {
                let exact = 100.0 * (k as f64 - 5.97) * H;
                let i = row[0];
                assert!(
                    (i - exact).abs() < 1e-6 * exact,
                    "{method}, {divided}, {k}: {i} A"
                );
            }
        }
    }
}

/// Thirty switches that each close and open at times of their own in one step.
#[test]
fn many_switches_with_times_in_one_step_are_all_placed() {
    for method in METHODS {
        for divided in [false, true] {
            let mut rest = vec![
                json!({"type": "resistor", "name": "RB", "nodes": ["a", "b"],
                "resistance_ohm": 1.0}),
            ];
            let time = |k: usize| 6.1 + 0.012 * k as f64;
            for k in 0..30 {
                rest.push(json!({"type": "switch", "name": format!("S{k}"),
                    "nodes": ["a", format!("p{k}")], "open_at_current_zero": false,
                    "close_time_s": time(k) * H, "open_time_s": (time(k) + 0.4) * H}));
                rest.push(json!({"type": "resistor", "name": format!("P{k}"),
                    "nodes": [format!("p{k}"), "gnd"], "resistance_ohm": 1e3}));
            }
            let run = run_model(&model(method, divided, rest, Vec::new()));
            assert_eq!(run.stats.instant_limit_steps, 0, "{method}, {divided}");
            for k in 0..30 {
                let e = times(&run, &format!("S{k}"));
                assert!(
                    at(&e, &[time(k), time(k) + 0.4]),
                    "{method}, {divided}: {e:?}"
                );
            }
        }
    }
}

/// A gate that is on for a shorter time within the pulse of another gate, or
/// over again before the other one switches at the end of the step: the
/// preview at the end of the step does not see it. The matrix is
/// well-conditioned.
#[test]
fn a_pulse_that_another_gate_hides_is_seen() {
    for method in METHODS {
        for (own, other) in [
            ((4.8057, 4.8089), (4.7875, 4.8307)),
            ((4.3, 4.32), (4.7, 9.2)),
        ] {
            for divided in [false, true] {
                let switch = |name: &str, node: &str, gate: &str| {
                    json!({"type": "controlled_switch", "name": name, "nodes": ["a", node],
                        "gate": gate, "on_resistance_ohm": 1.0, "off_resistance_ohm": 1e7})
                };
                let rest = vec![
                    switch("S", "b", "g"),
                    json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"],
                        "capacitance_f": 1e-12}),
                    switch("S2", "c", "h"),
                    json!({"type": "resistor", "name": "R2", "nodes": ["c", "gnd"],
                        "resistance_ohm": 1e3}),
                ];
                let mut controls = gate("g", own.0, own.1);
                controls.extend(gate("h", other.0, other.1));
                let run = run_model(&model(method, divided, rest, controls));
                let what = format!("{method}, {own:?} beside {other:?}, {divided}");
                let e = times(&run, "S");
                assert!(at(&e, &[own.0, own.1]), "{what}: {e:?}");
                assert!(at(&times(&run, "S2"), &[other.0, other.1]), "{what}");
                let v = run.rows[5][0];
                assert!((v - 100.0).abs() < 1.0, "{what}: {v} V");
            }
        }
    }
}

/// Two gates that are each on for a short time in one step, one after the
/// other, before a third one switches: the first of them comes first, and the
/// second is still found after it.
#[test]
fn two_pulses_that_another_gate_hides_are_seen() {
    let pulses = [("S1", 4.2, 4.23), ("S2", 4.5, 4.51), ("S3", 4.7, 9.2)];
    for method in METHODS {
        for divided in [false, true] {
            let (mut rest, mut controls) = (Vec::new(), Vec::new());
            for (k, (name, from, to)) in pulses.into_iter().enumerate() {
                let (node, gate_name) = (["b", "c", "d"][k], format!("g{k}"));
                rest.push(json!({"type": "controlled_switch", "name": name,
                    "nodes": ["a", node], "gate": gate_name,
                    "on_resistance_ohm": 1.0, "off_resistance_ohm": 1e7}));
                rest.push(json!({"type": "resistor", "name": format!("R{k}"),
                    "nodes": [node, "gnd"], "resistance_ohm": 1e3}));
                controls.extend(gate(&gate_name, from, to));
            }
            let run = run_model(&model(method, divided, rest, controls));
            assert_eq!(run.stats.parts > 1, divided);
            for (name, from, to) in pulses {
                let e = times(&run, name);
                assert!(at(&e, &[from, to]), "{method}, {divided}, {name}: {e:?}");
            }
        }
    }
}

/// A diode whose current comes to zero 0.02 of a step after a grid point, and
/// 0.03 before one: the part up to the zero, the rest of the step after it, and
/// the states settled there, beside an island that refuses a matrix for so short
/// a part. The run stopped with E208 there, without any command.
#[test]
fn a_zero_crossing_beside_a_part_that_cannot_be_solved_does_not_stop_the_run() {
    for method in METHODS {
        for zero in [6.02, 6.97] {
            for divided in [false, true] {
                let mut rest = vec![
                    json!({"type": "voltage_source", "name": "EA", "nodes": ["v", "gnd"],
                        "waveform": {"type": "sine", "amplitude": 100.0,
                            "frequency_hz": 1.0 / (40.0 * H), "phase_deg": 180.0 - 9.0 * zero}}),
                    json!({"type": "diode", "name": "D", "nodes": ["v", "d"]}),
                    json!({"type": "resistor", "name": "RD", "nodes": ["d", "b"],
                        "resistance_ohm": 10.0}),
                    json!({"type": "resistor", "name": "RB", "nodes": ["b", "gnd"],
                        "resistance_ohm": 1.0}),
                    // One part with the island.
                    json!({"type": "resistor", "name": "RT", "nodes": ["b", "s"],
                        "resistance_ohm": 1e6}),
                    // Slow against every part of a step: 100 A/s.
                    json!({"type": "inductor", "name": "L", "nodes": ["s", "gnd"],
                        "inductance_h": 1.0, "initial_current_a": 0.0}),
                ];
                rest.extend(island("s", H));
                let mut m = model(method, divided, rest, Vec::new());
                m["outputs"] = json!([{"type": "branch_current", "component": "L"}]);
                let run = run_model(&m);
                let what = format!("{method}, {zero}, {divided}");
                let e = times(&run, "D");
                assert!(e.len() == 2 && e[0] == 0.0, "{what}: {e:?}");
                assert!((e[1] - zero).abs() < 1e-3, "{what}: {e:?}");
                let m = run.stats.moved_instants.as_ref();
                let m = m.unwrap_or_else(|| panic!("no W276: {what}"));
                assert_eq!(m.components, ["D"], "{what}");
                for (k, row) in run.rows.iter().enumerate().skip(1) {
                    if zero > 6.9 && k == 7 {
                        // The row at the end of such a part shows the solution
                        // with the longer one: up to 0.05 of a step later.
                        assert!((row[0] - 7e-3).abs() < 5.1e-5, "{what}: {row:?}");
                        continue;
                    }
                    // (The start of the trapezoidal rule takes 1e-6 of a step.)
                    let exact = 100.0 * k as f64 * H;
                    assert!((row[0] - exact).abs() < 2e-9, "{what}, {k}: {row:?}");
                }
            }
        }
    }
}

/// A switch that feeds a line through a coil 1e-4 to 0.04 of a step before a
/// grid point, beside a part of the circuit whose matrix is refused for so short
/// a rest of the step. A `frequency_dependent_line` without losses is the
/// `bergeron_line`, and a `phase_domain_line` of one conductor with the
/// functions of a `frequency_dependent_line` is that line: whatever a line keeps
/// of such a rest, all three keep the same.
#[test]
fn every_kind_of_line_keeps_the_same_of_a_refused_part() {
    let z = 300.0;
    let ends = json!([["b"], ["far"]]);
    let tau = 4.3 * H;
    let (b, a) = (1e4, 4e5);
    let fd = |poles: Value, residues: Value, p: Value| {
        json!({"type": "frequency_dependent_line", "name": "LN", "nodes": ends,
            "transform": [[1.0]], "modes": [{"travel_time_s": tau, "characteristic_admittance":
                {"constant_s": 1.0 / z, "poles_per_s": poles, "residues_s_per_s": residues},
                "propagation": p}]})
    };
    let bergeron = json!({"type": "bergeron_line", "name": "LN", "nodes": ends,
        "length_km": 3e5 * tau, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
        "inductance_h_per_km": [[z / 3e5]], "capacitance_f_per_km": [[1.0 / (z * 3e5)]]}});
    let lossless = fd(
        json!([]),
        json!([]),
        json!({"constant": 1.0, "poles_per_s": [], "residues_per_s": []}),
    );
    let lossy = fd(
        json!([-b]),
        json!([-0.1 * b / z]),
        json!({"constant": 0.0, "poles_per_s": [-a], "residues_per_s": [0.95 * a]}),
    );
    let phases = json!({"type": "phase_domain_line", "name": "LN", "nodes": ends,
        "characteristic_admittance": {"constant_s": [[1.0 / z]], "poles_per_s": [-b],
            "residues_s_per_s": [[[-0.1 * b / z]]]},
        "propagation": [{"travel_time_s": tau, "poles_per_s": [-a],
            "residues_per_s": [[[0.95 * a]]]}]});
    for method in METHODS {
        for before in [1e-4, 0.01, 0.04] {
            let rows = |line: &Value| {
                let mut rest = vec![
                    json!({"type": "switch", "name": "S", "nodes": ["s", "x"],
                        "close_time_s": (6.0 - before) * H, "open_at_current_zero": false}),
                    json!({"type": "inductor", "name": "L", "nodes": ["x", "b"],
                        "inductance_h": z * H, "initial_current_a": 0.0}),
                    line.clone(),
                    json!({"type": "resistor", "name": "RF", "nodes": ["far", "gnd"],
                        "resistance_ohm": z}),
                ];
                rest.extend(island("s", H));
                let mut m = model(method, false, rest, vec![]);
                m["outputs"] = json!([{"type": "node_voltage", "node": "b"},
                    {"type": "node_voltage", "node": "far"}]);
                let run = run_model(&m);
                assert!(run.stats.moved_instants.is_some());
                run.rows
            };
            for (one, other) in [(&bergeron, &lossless), (&lossy, &phases)] {
                let (one, other) = (rows(one), rows(other));
                let far = one.iter().map(|r| r[1]).fold(0.0, f64::max);
                assert!(far > 50.0, "{far} V");
                for (k, (a, b)) in one.iter().zip(&other).enumerate() {
                    for (a, b) in a.iter().zip(b) {
                        let what = format!("{method}, {before} of a step, row {k}: {a} {b}");
                        assert!((a - b).abs() < 1e-8 * 100.0, "{what}");
                    }
                }
            }
        }
    }
}

/// Where t = 0+ needed no sums, the diode at a command just before a grid point is
/// settled over 5 % of a step, however short the rest is. A coil takes the node of
/// a snubber down to 0 V within 0.05 of a step: the solution a whole step after the
/// command shows the diode conducting, and with it the row at the grid point would
/// have 0 V. It is V - i R - i t / C.
#[test]
fn a_diode_does_not_close_ahead_of_its_time_at_a_command_beside_a_grid_point() {
    let h = 1e-5;
    let rest = 8e-4;
    let r = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let v = |name: &str, node: &str, volts: f64| json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"], "waveform": {"type": "dc", "value": volts}});
    for method in ["2s-dirk", "trapezoidal"] {
        for divided in [false, true] {
            let mut m = json!({
                "format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": h, "end_time_s": 7.0 * h, "method": method,
                    "switching": "interpolated"},
                "components": [v("E1", "s", 100.0),
                    {"type": "controlled_switch", "name": "Q1", "nodes": ["s", "x"], "gate": "g",
                        "on_resistance_ohm": 1e-9, "off_resistance_ohm": 1e6},
                    {"type": "diode", "name": "D1", "nodes": ["gnd", "x"],
                        "on_resistance_ohm": 1e-9, "off_resistance_ohm": 1e6},
                    {"type": "inductor", "name": "L1", "nodes": ["x", "o"], "inductance_h": 4e-4,
                        "initial_current_a": 8.0},
                    v("E2", "o", 100.0),
                    r("RS", "x", "n", 2.5),
                    {"type": "capacitor", "name": "C1", "nodes": ["n", "gnd"],
                        "capacitance_f": 3e-8, "initial_voltage_v": 100.0}],
                "controls": [{"type": "step", "name": "g", "time_s": (4.0 - rest) * h,
                    "before": 1.0, "after": 0.0}],
                "outputs": [{"type": "node_voltage", "node": "x"}]
            });
            if divided {
                m["simulation"]["partitioning"] = json!("every_line");
                m["components"].as_array_mut().unwrap().extend([
                    v("EX", "x1", 1.0),
                    json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
                        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
                    r("RX", "x2", "gnd", 300.0),
                ]);
            }
            let out = common::run_model(&m);
            assert_eq!(out.stats.switching_by_parts, divided);
            let expected = 100.0 - 8.0 * 2.5 - 8.0 * rest * h / 3e-8;
            let now = out.rows[4][0];
            assert!(
                (now - expected).abs() < 0.05,
                "{method}, divided {divided}: {now} V for {expected} V"
            );
            let mut of = out.stats.events.iter().filter(|e| e.component == "D1");
            let closes = of.find(|e| e.action == "close" && e.time_s > h).unwrap();
            assert!(
                closes.time_s > 4.0 * h,
                "{method}, divided {divided}: {closes:?}"
            );
        }
    }
}

/// 100 V behind 0.1 uH, a switch that closes `rest` of a step before the grid point
/// 6, and a diode that carries the current of a coil until then. The switch takes
/// it over at 1000 A/us, so the diode opens 0.0094 of a step after the command:
/// after the grid point, but within the trial solution (0.05 of a step) that
/// settles its state at the command. Opened there, it cut the current of the coil:
/// the row showed up to 3e5 V, without W276. One chopper, two at one time, and two
/// or three whose switches close one after the other; the shortest part is longer
/// than each rest.
#[test]
fn a_diode_that_a_trial_opens_too_soon_does_not_cut_its_coil() {
    let h = 1e-6;
    let chopper = |k: usize, close: f64| {
        let n = |name: &str| format!("{name}{k}");
        let coil = |name: String, a: &str, b: String, henries: f64, amperes: f64| {
            json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
                "initial_current_a": amperes})
        };
        [
            coil(n("LS"), "s", n("p"), 1e-7, 0.0),
            json!({"type": "switch", "name": n("S"), "nodes": [n("p"), n("x")],
                "close_time_s": close * h, "on_resistance_ohm": 1e-9,
                "off_resistance_ohm": 1e6}),
            json!({"type": "diode", "name": n("D"), "nodes": ["gnd", n("x")],
                "on_resistance_ohm": 1e-9, "off_resistance_ohm": 1e6}),
            coil(n("L"), &n("x"), n("o"), 1e-3, 10.0),
            json!({"type": "resistor", "name": n("R"), "nodes": [n("o"), "gnd"],
                "resistance_ohm": 10.0}),
        ]
    };
    let contact = [
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 100.0}}),
        json!({"type": "resistor", "name": "RW", "nodes": ["s", "w"], "resistance_ohm": 1e12}),
        json!({"type": "resistor", "name": "RK", "nodes": ["w", "k"], "resistance_ohm": 1e-7}),
        json!({"type": "capacitor", "name": "CK", "nodes": ["k", "gnd"], "capacitance_f": 1e-12}),
    ];
    for method in METHODS {
        for divided in [false, true] {
            for rest in [1.5e-6, 2e-5] {
                for apart in [&[0.0][..], &[0.0, 0.0], &[2e-6, 0.0], &[6e-6, 3e-6, 0.0]] {
                    let what = format!("{method}, divided {divided}, {rest}, {apart:?}");
                    let mut c = contact.to_vec();
                    let mut outputs = Vec::new();
                    for (k, before) in apart.iter().enumerate() {
                        c.extend(chopper(k, 6.0 - rest - before));
                        outputs.push(json!({"type": "node_voltage", "node": format!("x{k}")}));
                        outputs
                            .push(json!({"type": "branch_current", "component": format!("LS{k}")}));
                    }
                    if divided {
                        c.extend([
                            json!({"type": "bergeron_line", "name": "LN", "nodes": [["s"], ["e"]],
                                "length_km": 1.0, "per_km": {"type": "matrix",
                                "resistance_ohm_per_km": [[0.0]],
                                "inductance_h_per_km": [[1.2e-3]],
                                "capacitance_f_per_km": [[8e-9]]}}),
                            json!({"type": "resistor", "name": "RE", "nodes": ["e", "gnd"],
                                "resistance_ohm": 300.0}),
                        ]);
                    }
                    let run = run_model(&json!({"format": "openkeito-model", "version": "0.24",
                        "simulation": {"time_step_s": h, "end_time_s": 12.0 * h, "method": method,
                            "switching": "interpolated",
                            "partitioning": if divided { "every_line" } else { "off" }},
                        "components": c, "outputs": outputs}));
                    assert_eq!(run.stats.parts > 1, divided, "{what}");
                    for (k, before) in apart.iter().enumerate() {
                        let (v, i) = (run.rows[6][2 * k], run.rows[6][2 * k + 1]);
                        // The switch had 100 uA through its blocking resistance.
                        let taken = 1e-4 + 100.0 * (rest + before) * h / 1e-7;
                        assert!(v.abs() < 1e-3, "{what}: {v} V");
                        assert!((i - taken).abs() < 1e-3 * taken, "{what}: {i} A");
                        // The coil has 10 exp(-t / 100 us) A at the command.
                        let close = 6.0 - rest - before;
                        let load = 10.0 * (-close * h / 1e-4).exp();
                        let opens = close + load * 1e-7 / 100.0 / h;
                        let own = run.stats.events.iter();
                        let own = own.filter(|e| e.component == format!("D{k}") && e.time_s > 0.0);
                        let own: Vec<f64> = own.map(|e| e.time_s / h).collect();
                        // A zero crossing can be moved by the shortest part.
                        assert!(
                            own.len() == 1 && (own[0] - opens).abs() < 0.05,
                            "{what}: {own:?}, {opens}"
                        );
                    }
                }
            }
        }
    }
}

/// A switch takes over the current of a coil from a diode for 2e-5 or 3e-3 of a step
/// from a grid point on: 0.02 A or 3 A of 9.4 A, and the diode conducts all the time.
/// Its state at the grid point is settled over a whole step, in which it opens. After
/// the pulse LS has the current of RP, 1 A: what is left of the 3 A is gone in 1 ns.
#[test]
fn a_diode_does_not_open_for_a_pulse_too_short_to_take_its_current() {
    let h = 1e-6;
    let coil = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    for method in METHODS {
        for (divided, pulse) in [(false, 2e-5), (false, 3e-3), (true, 2e-5), (true, 3e-3)] {
            let mut m = model(
                method,
                divided,
                vec![
                    coil("LS", "s", "p", 1e-7, 0.0),
                    json!({"type": "switch", "name": "S", "nodes": ["p", "b"],
                        "close_time_s": 6.0 * h, "open_time_s": (6.0 + pulse) * h,
                        "open_at_current_zero": false, "on_resistance_ohm": 1e-9,
                        "off_resistance_ohm": 1e6}),
                    json!({"type": "resistor", "name": "RP", "nodes": ["p", "gnd"],
                        "resistance_ohm": 100.0}),
                    json!({"type": "diode", "name": "D", "nodes": ["gnd", "b"],
                        "on_resistance_ohm": 1e-9, "off_resistance_ohm": 1e6}),
                    coil("L", "b", "o", 1e-3, 10.0),
                    json!({"type": "resistor", "name": "R", "nodes": ["o", "gnd"],
                        "resistance_ohm": 10.0}),
                    json!({"type": "resistor", "name": "RW", "nodes": ["s", "w"],
                        "resistance_ohm": 1e12}),
                    json!({"type": "resistor", "name": "RK", "nodes": ["w", "k"],
                        "resistance_ohm": 1e-7}),
                    json!({"type": "capacitor", "name": "CK", "nodes": ["k", "gnd"],
                        "capacitance_f": 1e-12}),
                ],
                Vec::new(),
            );
            m["simulation"]["time_step_s"] = json!(h);
            m["simulation"]["end_time_s"] = json!(12.0 * h);
            m["outputs"] = json!([{"type": "branch_current", "component": "LS"}]);
            let run = run_model(&m);
            let what = format!("{method}, divided {divided}, {pulse}");
            let events = |name: &str| {
                let own = run.stats.events.iter().filter(|e| e.component == name);
                own.filter(|e| e.time_s > 0.0).count()
            };
            assert_eq!((events("S"), events("D")), (2, 0), "{what}");
            let left = run.rows[7][0] - 1.0;
            assert!(left.abs() < 0.01 * 3.0, "{what}: {left} A");
        }
    }
}

/// `components` at 1 us per step for 12 steps, with `divided` a line of its own
/// beside them.
fn beside_a_line(
    method: &str,
    divided: bool,
    mut components: Vec<Value>,
    controls: Vec<Value>,
    outputs: Value,
) -> Run {
    let h = 1e-6;
    if divided {
        components.extend([
            json!({"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
                "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "bergeron_line", "name": "LN", "nodes": [["s9"], ["e9"]],
                "length_km": 1.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[1.2e-3]], "capacitance_f_per_km": [[8e-9]]}}),
            json!({"type": "resistor", "name": "R9", "nodes": ["e9", "gnd"],
                "resistance_ohm": 300.0}),
        ]);
    }
    let run = run_model(&json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 12.0 * h, "method": method,
            "switching": "interpolated",
            "partitioning": if divided { "every_line" } else { "off" }},
        "components": components, "controls": controls, "outputs": outputs}));
    assert_eq!(run.stats.parts > 1, divided);
    run
}

/// The actions of `name` after t = 0: whether it closes, and the time in steps of 1 us.
fn actions(run: &Run, name: &str) -> Vec<(bool, f64)> {
    let own = run.stats.events.iter().filter(|e| e.component == name);
    let own = own.filter(|e| e.time_s > 0.0);
    own.map(|e| (e.action == "close", e.time_s / 1e-6))
        .collect()
}

/// A chopper: 100 V behind LS, a switch S, a coil L with 10 A and its freewheeling
/// diode DF. Within 0.003 of a step before the grid point 6 the current changes its
/// path: S opens and a clamp at 150 V takes the 10 A of LS; S closes, or is a
/// thyristor that fires; S is a diode, and the source jumps from 0 to 100 V, or
/// from 100 to -100 V. The states at the action are those at the end of a trial of
/// 0.05 of a step, when LS has long given up or taken over the 10 A (after 0.001 to
/// 0.02 of a step). With them the row at 6 showed -2.8e5, 4.1e4 and -4.4e4 V under
/// 2S-DIRK, whose first stage alone contradicts them, and no warning. By hand: every
/// voltage is that of a conducting diode or of the clamp, and LS has its voltage /
/// inductance times the rest.
#[test]
fn a_current_changes_its_path_beside_a_grid_point() {
    let h = 1e-6;
    let dc = |name: &str, a: &str, b: &str, volts: f64| {
        json!({"type": "voltage_source", "name": name, "nodes": [a, b],
            "waveform": {"type": "dc", "value": volts}})
    };
    let coil = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    let contact = |kind: &str, name: &str, a: &str, b: &str| {
        json!({"type": kind, "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-6,
            "off_resistance_ohm": 1e6})
    };
    let resistor = |name: &str, a: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, "gnd"], "resistance_ohm": ohms});
    for what in ["opens", "closes", "fires", "up", "down"] {
        for ls in [1e-8, 1e-7] {
            for rest in [1.5e-6, 1e-4, 1e-3, 3e-3] {
                // The voltage across LS, and the time it needs for the 10 A.
                let across = if what == "opens" { 50.0 } else { 100.0 };
                let (moved, whole) = (across * rest * h / ls, 10.0 * ls / across / h);
                if rest > 0.9 * whole {
                    continue;
                }
                // Whether LS has the 10 A and loses them to DF.
                let loses = matches!(what, "opens" | "down");
                let at = (6.0 - rest) * h;
                let jump = |b: &str, after: f64| {
                    json!({"type": "voltage_source", "name": "E", "nodes": ["s", b],
                        "waveform": {"type": "step", "time_s": at, "before": 0.0, "after": after}})
                };
                let mut c = vec![
                    contact("diode", "DF", "gnd", "x"),
                    coil("L", "x", "o", 1e-3, 10.0),
                    resistor("R", "o", 10.0),
                    resistor("RP", "p", 1e5),
                ];
                let mut controls = Vec::new();
                let mut s = contact("switch", "S", "p", "x");
                let mut clamped: f64 = 0.0;
                match what {
                    "opens" => {
                        s["initially_closed"] = json!(true);
                        s["open_time_s"] = json!(at);
                        s["open_at_current_zero"] = json!(false);
                        c.extend([
                            dc("E", "s", "gnd", 100.0),
                            contact("diode", "DC", "p", "c"),
                            dc("EC", "c", "gnd", 150.0),
                        ]);
                        clamped = 150.0;
                    }
                    "closes" | "fires" => {
                        c.push(dc("E", "s", "gnd", 100.0));
                        s["close_time_s"] = json!(at);
                        if what == "fires" {
                            s = contact("thyristor", "S", "p", "x");
                            s["gate"] = json!("g");
                            controls = vec![json!({"type": "time_series", "name": "g",
                                "times_s": [0.0, at], "values": [0.0, 1.0],
                                "interpolation": "step"})];
                        }
                    }
                    "up" => {
                        c.push(jump("gnd", 100.0));
                        s = contact("diode", "S", "p", "x");
                    }
                    _ => {
                        c.extend([dc("E1", "b", "gnd", 100.0), jump("b", -200.0)]);
                        s = contact("diode", "S", "p", "x");
                    }
                }
                let (start, mut current) = if loses {
                    (10.0, 10.0 - moved)
                } else {
                    (0.0, moved)
                };
                if what == "up" {
                    // S conducts from t = 0, and LS has the 10 uV across DF.
                    current += 1e-5 * at / ls;
                }
                c.extend([s, coil("LS", "s", "p", ls, start)]);
                let outputs = json!([{"type": "node_voltage", "node": "p"},
                    {"type": "node_voltage", "node": "x"},
                    {"type": "branch_current", "component": "LS"}]);
                for method in METHODS {
                    for divided in [false, true] {
                        let run = beside_a_line(
                            method,
                            divided,
                            c.clone(),
                            controls.clone(),
                            outputs.clone(),
                        );
                        let case = format!("{what}, {ls} H, {rest}, {method}, divided {divided}");
                        let row = &run.rows[6];
                        assert!((row[0] - clamped).abs() < 1e-3, "{case}: {row:?}");
                        assert!(row[1].abs() < 1e-3, "{case}: {row:?}");
                        // RP and the blocking contacts carry up to 1.6 mA.
                        assert!(
                            (row[2] - current).abs() < 2e-3,
                            "{case}: {row:?}, {current}"
                        );
                        // No row lies above the clamp or the source, but for the 1 % that the
                        // half steps of the trapezoidal rule leave when DF opens.
                        let volts = run.rows.iter().flat_map(|r| &r[..2]);
                        let largest = volts.fold(0.0, |m: f64, v| m.max(v.abs()));
                        assert!(largest < 1.02 * clamped.max(100.0), "{case}: {largest} V");
                        // DF switches once: it takes the current of L at the command,
                        // or gives it up when LS has all of it (L has lost 6 %).
                        let own = actions(&run, "DF");
                        let when = 6.0 - rest + if loses { 0.0 } else { whole };
                        assert!(
                            own.len() == 1 && own[0].0 == loses && (own[0].1 - when).abs() < 1e-3,
                            "{case}: {own:?}, {when}"
                        );
                    }
                }
            }
        }
    }
}

/// The 6 A of LS lose their path when S opens 3e-6 to 5e-5 of a step before the grid
/// point 6, and only the arrester behind the gap can take them: DP is in parallel
/// with the coil LQ. Until the gap sparks over, both contradict their states, the
/// gap from the start of the part and DP only at its end. DP was closed with the gap
/// and taken back, over and over up to the limit of the instants, or the gap was not
/// asked and p showed up to 4 kV. By hand: V = 7.5 V + 2.5 ohm * i across the
/// arrester, and LS i' = 600 V - V.
#[test]
fn a_gap_sparks_over_beside_a_diode_that_only_the_end_of_the_part_contradicts() {
    let h = 1e-6;
    let coil = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    let diode = |name: &str, a: &str, b: &str| {
        json!({"type": "diode", "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-8,
            "off_resistance_ohm": 5e6})
    };
    for method in METHODS {
        for divided in [false, true] {
            for rest in [3e-6, 1.4e-5, 5e-5] {
                let run = beside_a_line(
                    method,
                    divided,
                    vec![
                        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                            "waveform": {"type": "dc", "value": 600.0}}),
                        coil("LS", "s", "p", 5e-8, 6.0),
                        json!({"type": "switch", "name": "S", "nodes": ["p", "x"],
                            "initially_closed": true, "open_time_s": (6.0 - rest) * h,
                            "open_at_current_zero": false, "on_resistance_ohm": 1e-8,
                            "off_resistance_ohm": 5e6}),
                        diode("D", "gnd", "x"),
                        coil("L", "x", "gnd", 5e-3, 6.0),
                        json!({"type": "nonlinear_resistor", "name": "GAP",
                            "nodes": ["p", "gnd"], "sparkover_voltage_v": 1300.0,
                            "characteristic": {"type": "table", "voltage_v": [10.0, 110.0],
                                "current_a": [1.0, 41.0], "symmetric": true}}),
                        diode("DQ", "gnd", "q"),
                        diode("DP", "q", "p"),
                        coil("LQ", "q", "p", 8e-5, 0.0),
                    ],
                    Vec::new(),
                    json!([{"type": "node_voltage", "node": "p"},
                        {"type": "node_voltage", "node": "q"},
                        {"type": "branch_current", "component": "LS"}]),
                );
                let case = format!("{method}, divided {divided}, {rest}");
                // L has 600 V for six steps, then LS 600 V less that of the arrester.
                let (opened, last) = (6.0 + 600.0 * 6.0 * h / 5e-3, (600.0 - 7.5) / 2.5);
                let current = last + (opened - last) * f64::exp(-2.5 * rest * h / 5e-8);
                let volts = 7.5 + 2.5 * current;
                let row = &run.rows[6];
                for v in &row[..2] {
                    assert!((v - volts).abs() < 0.01 * volts, "{case}: {row:?}, {volts}");
                }
                assert!((row[2] - current).abs() < 0.01 * current, "{case}: {row:?}");
                let own = actions(&run, "GAP");
                assert!(own.len() == 1 && own[0].0, "{case}: {own:?}");
                assert!((own[0].1 - (6.0 - rest)).abs() < 1e-6, "{case}: {own:?}");
                assert_eq!(run.stats.instant_limit_steps, 0, "{case}");
                assert!(run.stats.instants_within_steps <= 4, "{case}");
            }
        }
    }
}

/// DN opens at the grid point 5, where SN draws its current. Later in the step S puts
/// 1 nF behind 10 ohm on 100 V for 0.001 of a step, up to the grid point 6: one time
/// constant, 63 V. No diode opens at that command: the part after it keeps the stages
/// of 2S-DIRK (65 V) and does not take the half steps of backward Euler (56 V) that
/// follow a diode that opens beside a grid point.
#[test]
fn a_diode_that_opened_earlier_in_the_step_does_not_change_the_stages() {
    for divided in [false, true] {
        let resistor = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
        let rest = vec![
            json!({"type": "switch", "name": "S", "nodes": ["a", "b"],
                "close_time_s": 5.999 * H, "on_resistance_ohm": 1e-6}),
            json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"], "capacitance_f": 1e-9}),
            resistor("RN", "a", "n", 1000.0),
            json!({"type": "diode", "name": "DN", "nodes": ["n", "gnd"]}),
            json!({"type": "voltage_source", "name": "EN", "nodes": ["m", "gnd"],
                "waveform": {"type": "dc", "value": -50.0}}),
            resistor("RM", "m", "m2", 1.0),
            json!({"type": "switch", "name": "SN", "nodes": ["m2", "n"], "close_time_s": 5.0 * H}),
            // A contact of 0.1 uohm and 10 pF: the condition of the matrix.
            resistor("RW", "a", "w", 1e12),
            resistor("RK", "w", "k", 1e-7),
            json!({"type": "capacitor", "name": "CK", "nodes": ["k", "gnd"],
                "capacitance_f": 1e-11}),
        ];
        let run = run_model(&model("2s-dirk", divided, rest, Vec::new()));
        assert!(run.stats.max_condition_estimate > 5e9);
        let own = run.stats.events.iter().filter(|e| e.component == "DN");
        let own: Vec<_> = own.map(|e| (e.action.to_string(), e.time_s / H)).collect();
        assert!(
            own.last()
                .is_some_and(|e| e.0 == "open" && (e.1 - 5.0).abs() < 1e-9),
            "{own:?}"
        );
        assert!(at(&times(&run, "S"), &[5.999]));
        // 10 ohm in parallel with RN and RM would change it by 1 %.
        let v = run.rows[6][0];
        assert!((v - 63.2).abs() < 3.0, "divided {divided}: {v} V");
    }
}

/// A contact, or a fault to be cleared, that waits for a current zero carries the
/// current of the coil L3 (1 mH), about 6 A. Just before the grid point 6 the switch Q4
/// closes, and the diodes beside it are settled in several steps. By hand: L3 has no
/// other path (the diode A3 could only add to the current of the contact), so there is
/// no zero, and the node x3 is at -0.7 mohm times 6 A. The first stage of the wrong
/// states, or the end of a part in them, showed a reversed current, and the contact cut
/// L3: 6 A in 16 Mohm, 7.8e7 V in the row at 6 without a warning.
#[test]
fn a_waiting_contact_is_not_opened_by_states_that_are_not_settled() {
    let h = 1e-6;
    let two = |kind: &str, name: &str, a: &str, b: &str| {
        json!({"type": kind, "name": name, "nodes": [a, b], "on_resistance_ohm": 3e-6,
            "off_resistance_ohm": 2e7})
    };
    let coil = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    for fault in [false, true] {
        for rest in [1e-5, 3e-5, 1e-4] {
            for (method, divided) in METHODS.into_iter().flat_map(|m| [(m, false), (m, true)]) {
                let what = format!("fault {fault}, {rest}, {method}, divided {divided}");
                let mut q4 = two("controlled_switch", "Q4", "p", "x4");
                q4["gate"] = json!("g");
                let mut c = vec![
                    json!({"type": "voltage_source", "name": "E", "nodes": ["w1", "gnd"],
                        "waveform": {"type": "dc", "value": 700.0}}),
                    coil("LS", "w1", "p", 3e-8, 0.0),
                    two("diode", "A1", "o1", "p"),
                    coil("M1", "o", "o1", 8e-7, 0.0),
                    json!({"type": "capacitor", "name": "C1", "nodes": ["o1", "gnd"],
                        "capacitance_f": 8e-10}),
                    two("diode", "D2", "gnd", "x2"),
                    json!({"type": "nonlinear_resistor", "name": "GAP2", "nodes": ["x2", "p"],
                        "characteristic": {"type": "table", "voltage_v": [40.0, 100.0],
                            "current_a": [0.2, 60.0], "symmetric": true},
                        "sparkover_voltage_v": 2000.0}),
                    two("diode", "A3", "x3", "p"),
                    coil("L3", "x3", "o", 1e-3, 7.0),
                    q4,
                    two("diode", "D4", "gnd", "x4"),
                    coil("L4", "x4", "gnd", 1e-2, 3.0),
                    json!({"type": "resistor", "name": "R1", "nodes": ["o1", "gnd"],
                        "resistance_ohm": 30.0}),
                ];
                if fault {
                    c.push(
                        json!({"type": "fault", "name": "CB", "bus": ["x3", "u2", "u3"],
                        "phases": ["a"], "ground": true, "fault_resistance_ohm": 7e-4,
                        "start_time_s": 0.0, "clear_time_s": 2.03 * h}),
                    );
                    c.extend(["u2", "u3"].map(|n| {
                        json!({"type": "resistor", "name": format!("R{n}"),
                            "nodes": [n, "gnd"], "resistance_ohm": 1.0})
                    }));
                } else {
                    c.push(
                        json!({"type": "switch", "name": "CB", "nodes": ["gnd", "x3"],
                        "on_resistance_ohm": 7e-4, "off_resistance_ohm": 7e7,
                        "initially_closed": true, "open_time_s": 2.03 * h}),
                    );
                }
                let g = json!({"type": "time_series", "name": "g",
                    "times_s": [0.0, (6.0 - rest) * h], "values": [0.0, 1.0],
                    "interpolation": "step"});
                let outputs = json!([{"type": "node_voltage", "node": "x3"},
                    {"type": "branch_current", "component": "L3"}]);
                let run = beside_a_line(method, divided, c, vec![g], outputs);
                let opened = run
                    .stats
                    .events
                    .iter()
                    .find(|e| e.component.starts_with("CB") && e.action == "open");
                assert!(opened.is_none(), "{what}: {opened:?}");
                for (n, row) in run.rows.iter().enumerate().skip(1) {
                    let by_hand = -7e-4 * row[1];
                    assert!(
                        row[1] > 4.0 && (row[0] - by_hand).abs() < 1e-3,
                        "{what}, row {n}: {row:?}"
                    );
                }
            }
        }
    }
}

/// A contact that waits for its zero and 60 diodes stand beside each other, each with a
/// coil of its own. After a step of the source just before the grid point 6 the 10 A of
/// the diodes end halfway through the rest (10 A = 80 V * 0.5 * rest / LS), within 6e-5
/// of each other, and the 5 A of the contact after a quarter of it: the contact opens
/// there, and nothing flows afterwards. A known limit (ADR 0034): the contact lets the
/// diodes act first, and with some 25 of them the instant can repeat to its limit. The
/// rows are right all the same, and W270 must tell of it.
#[test]
fn a_waiting_contact_opens_at_its_own_zero_beside_diodes() {
    let h = 1e-6;
    let rest = 1e-5;
    let ls = 80.0 * 0.5 * rest * h / 10.0;
    let two = |kind: &str, name: &str, a: &str, b: &str| {
        json!({"type": kind, "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-3,
            "off_resistance_ohm": 1e5})
    };
    let coil = |name: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": ["s", b], "inductance_h": henries,
            "initial_current_a": amperes})
    };
    for (method, divided) in METHODS.into_iter().flat_map(|m| [(m, false), (m, true)]) {
        let what = format!("{method}, divided {divided}");
        let mut cb = two("switch", "CB", "b", "a");
        cb["initially_closed"] = json!(true);
        cb["open_time_s"] = json!(2.03 * h);
        let mut c = vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                "waveform": {"type": "step", "time_s": (6.0 - rest) * h, "before": 0.01,
                    "after": -80.0}}),
            coil("LS", "b", ls, 5.0),
            cb,
            json!({"type": "resistor", "name": "RA", "nodes": ["a", "gnd"],
                "resistance_ohm": 1e-3}),
        ];
        for k in 0..60 {
            let x = format!("x{k}");
            let own = ls * (1.0 + 1e-6 * f64::from(k));
            c.push(coil(&format!("LX{k}"), &x, own, 10.0));
            c.push(two("diode", &format!("DX{k}"), &x, "gnd"));
        }
        let outputs = json!([{"type": "branch_current", "component": "LS"}]);
        let run = beside_a_line(method, divided, c, Vec::new(), outputs);
        let own = actions(&run, "CB");
        assert!(
            own.len() == 1 && !own[0].0 && (own[0].1 - (6.0 - 0.75 * rest)).abs() < 1e-5,
            "{what}: {own:?}"
        );
        let told = run.stats.warnings.iter().any(|w| w.code == "W270");
        assert_eq!(run.stats.instant_limit_steps > 0, told, "{what}");
        for (n, row) in run.rows.iter().enumerate().skip(7) {
            assert!(row[0].abs() < 0.01, "{what}, row {n}: {row:?}");
        }
    }
}

/// A contact that waits for its zero, in series with the diode D1 into 100 V, carries 10 A
/// of LS. Just before the grid point 6 the source falls to 80 or 60 V, and the 10 A end
/// after 0.9 of the rest (10 A = (100 V - V) * 0.9 * rest / LS). By hand, with the 100
/// kohm of the open diodes: the contact carries the current of D1 and the leak of D4, so
/// D1 comes to zero first and opens. What is left in the contact is V / 100 kohm through
/// D4 less (100 V - V) / 100 kohm back through D1: above zero, and the contact stays
/// closed. It opened with D1, at a current that has no zero.
#[test]
fn a_waiting_contact_stays_closed_where_a_leak_keeps_its_current_from_zero() {
    let h = 1e-6;
    let two = |kind: &str, name: &str, a: &str, b: &str| {
        json!({"type": kind, "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-3,
            "off_resistance_ohm": 1e5})
    };
    for volts in [80.0, 60.0] {
        for rest in [1e-4, 1e-3, 1e-2] {
            for (method, divided) in METHODS.into_iter().flat_map(|m| [(m, false), (m, true)]) {
                let what = format!("{volts} V, {rest}, {method}, divided {divided}");
                let mut cb = two("switch", "CB", "b", "a");
                cb["initially_closed"] = json!(true);
                cb["open_time_s"] = json!(2.03 * h);
                let c = vec![
                    json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                        "waveform": {"type": "step", "time_s": (6.0 - rest) * h,
                            "before": 100.02, "after": volts}}),
                    json!({"type": "inductor", "name": "LS", "nodes": ["s", "b"],
                        "inductance_h": (100.0 - volts) * 0.9 * rest * h / 10.0,
                        "initial_current_a": 10.0}),
                    cb,
                    two("diode", "D1", "a", "p"),
                    json!({"type": "voltage_source", "name": "EP", "nodes": ["p", "gnd"],
                        "waveform": {"type": "dc", "value": 100.0}}),
                    two("diode", "D4", "gnd", "a"),
                ];
                let outputs = json!([{"type": "branch_current", "component": "LS"}]);
                let run = beside_a_line(method, divided, c, Vec::new(), outputs);
                assert_eq!(actions(&run, "CB"), [], "{what}");
                let d1 = actions(&run, "D1");
                let zero = 6.0 - 0.1 * rest;
                assert!(
                    d1.len() == 1 && !d1[0].0 && (d1[0].1 - zero).abs() < 0.05 * rest,
                    "{what}: {d1:?}"
                );
                let leak = (2.0 * volts - 100.0) / 1e5;
                for (n, row) in run.rows.iter().enumerate().skip(7) {
                    assert!((row[0] - leak).abs() < 0.01 * leak, "{what}, {n}: {row:?}");
                }
            }
        }
    }
}

/// S opens 1e-5 to 1e-4 of a step before the grid point 6 and cuts the 10 A that LS drives
/// into 50 V. The node x behind it falls to 0, and the diode D opens at the same instant.
/// By hand: LS works against the 10 Mohm of S alone, its current is gone after 1e-15 s,
/// and p shows the 100 V of the source. Two half steps of backward Euler leave
/// 1 / (1 + x / 2)^2 of the 1e8 V that the 10 A make (x = rest * 10 Mohm / LS, at least
/// 1e4): up to 4 V. The stages of 2S-DIRK would leave about -4.8 / x of them, -4.8e4 V.
#[test]
fn a_diode_that_opens_with_a_switch_beside_a_grid_point_brings_the_half_steps() {
    let h = 1e-6;
    let two = |kind: &str, name: &str, a: &str, b: &str| {
        json!({"type": kind, "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-7,
            "off_resistance_ohm": 1e7})
    };
    let resistor = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let dc = |name: &str, a: &str, volts: f64| {
        json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"],
            "waveform": {"type": "dc", "value": volts}})
    };
    for rest in [1e-5, 3e-5, 1e-4] {
        for (method, divided) in METHODS.into_iter().flat_map(|m| [(m, false), (m, true)]) {
            let what = format!("{rest}, {method}, divided {divided}");
            let mut s = two("switch", "S", "p", "x");
            s["initially_closed"] = json!(true);
            s["open_time_s"] = json!((6.0 - rest) * h);
            s["open_at_current_zero"] = json!(false);
            let c = vec![
                dc("E", "s", 100.0),
                resistor("RS", "s", "s1", 5.0),
                json!({"type": "inductor", "name": "LS", "nodes": ["s1", "p"],
                    "inductance_h": 1e-8, "initial_current_a": 10.0}),
                s,
                two("diode", "D", "x", "c"),
                dc("EP", "c", 50.0),
                resistor("RX", "x", "gnd", 1e3),
            ];
            let outputs = json!([{"type": "node_voltage", "node": "p"},
                {"type": "node_voltage", "node": "x"}]);
            let run = beside_a_line(method, divided, c, Vec::new(), outputs);
            let d = actions(&run, "D");
            assert!(
                d.len() == 1 && !d[0].0 && (d[0].1 - (6.0 - rest)).abs() < 1e-9,
                "{what}: {d:?}"
            );
            let row = &run.rows[6];
            assert!((row[0] - 100.0).abs() < 5.0, "{what}: {row:?}");
            assert!(row[1].abs() < 0.1, "{what}: {row:?}");
        }
    }
}

/// The gate of S is on after a pulse p, for 3 steps: `off_delay` of p and not p. S0
/// closes just before the pulse, so the part up to its end is short; beside the
/// `island` its matrix is refused and the part is solved again. The timer had taken in
/// the start of the pulse. Kept, its output was on before the pulse too, and S closed
/// with S0, opened with the pulse and closed again.
#[test]
fn a_part_solved_again_gives_the_timers_their_inputs_back() {
    for method in METHODS {
        for (before, from, to) in [(5.9, 5.927, 5.94), (5.95, 5.977, 5.985)] {
            for refused in [false, true] {
                let mut rest = vec![
                    json!({"type": "switch", "name": "S0", "nodes": ["s", "q"],
                        "close_time_s": before * H, "open_at_current_zero": false}),
                    json!({"type": "resistor", "name": "RQ", "nodes": ["q", "gnd"],
                        "resistance_ohm": 10.0}),
                    json!({"type": "controlled_switch", "name": "S", "nodes": ["s", "b"],
                        "gate": "g", "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e9}),
                    json!({"type": "resistor", "name": "RB", "nodes": ["b", "gnd"],
                        "resistance_ohm": 10.0}),
                ];
                if refused {
                    rest.extend(island("s", H));
                }
                let mut controls = gate("p", from, to);
                controls.extend([
                    json!({"type": "timer", "name": "hold", "input": "p", "delay_s": 3.0 * H,
                        "mode": "off_delay", "count_from": "instant"}),
                    json!({"type": "constant", "name": "one", "value": 1.0}),
                    json!({"type": "sum", "name": "after", "inputs": ["one", "p"],
                        "signs": [1.0, -1.0]}),
                    json!({"type": "product", "name": "g", "inputs": ["hold", "after"]}),
                ]);
                let run = run_model(&model(method, false, rest, controls));
                let what = format!("{method}, {from} to {to}, refused: {refused}");
                assert_eq!(run.stats.moved_instants.is_some(), refused, "{what}");
                let e = times(&run, "S");
                assert!(at(&e, &[to, to + 3.0]), "{what}: {e:?}");
            }
        }
    }
}
