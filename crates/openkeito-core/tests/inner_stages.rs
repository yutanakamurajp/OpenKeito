//! A diode that is forward in the course of a step and would block again at
//! its end (#408): the coil of a converter that a switch cuts swings with the
//! stray capacitance of its node within about one step. The bounds are closed
//! forms: diodes hold the node between the rails, and the coil keeps its path.
//! The tests of the missed diode take 2S-DIRK only: a whole trapezoidal step has no
//! stage to look at (its parts of three stages after a corner of a source do, and
//! are looked at too). Then the place of the crossing itself, which is found again
//! where the part up to it shows an earlier one (#421).

mod common;

use common::{run_model, Run};
use serde_json::{json, Value};

const H: f64 = 1e-5;
const L: f64 = 4.0948e-4;

/// The components as they are, and with a circuit of its own behind a line, so
/// that the parts take their steps on their own.
fn whole_and_divided(components: Vec<Value>, gates: Value) -> [Run; 2] {
    whole_and_divided_until(components, gates, 7.5e-5)
}

fn whole_and_divided_until(components: Vec<Value>, gates: Value, end: f64) -> [Run; 2] {
    let mut m = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": end, "method": "2s-dirk",
            "switching": "interpolated"},
        "components": components, "controls": gates,
        "outputs": [{"type": "node_voltage", "node": "x"},
            {"type": "branch_current", "component": "L1"}]});
    both(&mut m)
}

fn both(m: &mut Value) -> [Run; 2] {
    let whole = run_model(m);
    let c = m["components"].as_array_mut().unwrap();
    c.extend([
        source("E9", "s9", 1.0),
        resistor("R8", "s9", "p9", 200.0),
        resistor("R9", "q9", "gnd", 200.0),
        json!({"type": "bergeron_line", "name": "L9", "nodes": [["p9"], ["q9"]],
            "length_km": 23.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                "inductance_h_per_km": [[200.0 / 2.5e5]],
                "capacitance_f_per_km": [[1.0 / (200.0 * 2.5e5)]]}}),
    ]);
    m["simulation"]["partitioning"] = json!("every_line");
    let parts = run_model(m);
    assert!(parts.stats.parts > 1);
    [whole, parts]
}

fn source(name: &str, node: &str, v: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
        "waveform": {"type": "dc", "value": v}})
}

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

fn diode(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "diode", "name": name, "nodes": [a, b], "on_resistance_ohm": 1e-2,
        "off_resistance_ohm": 1e6})
}

/// A switch that is on until `at`.
fn switch(a: &str, b: &str) -> Value {
    json!({"type": "controlled_switch", "name": "Q1", "nodes": [a, b], "gate": "g",
        "on_resistance_ohm": 1e-2, "off_resistance_ohm": 1e6})
}

fn off_at(at: f64) -> Value {
    json!([{"type": "step", "name": "g", "time_s": at, "before": 1.0, "after": 0.0}])
}

/// 2.32 ohm and a capacitance that swings with `L` in `periods` steps.
fn stray(periods: f64, v0: f64) -> [Value; 2] {
    let c = (periods * H / (2.0 * std::f64::consts::PI)).powi(2) / L;
    [
        resistor("RS", "x", "n", 2.32),
        json!({"type": "capacitor", "name": "C1", "nodes": ["n", "gnd"], "capacitance_f": c, "initial_voltage_v": v0}),
    ]
}

/// The node stays within the rails, and from the second step after `at` on the
/// current is that of a coil that goes on through a diode.
fn holds(out: &Run, at: f64, rails: (f64, f64), i: impl Fn(f64) -> f64, what: &str) {
    for (t, row) in out.t.iter().zip(&out.rows) {
        let v = row[0];
        assert!(
            v > rails.0 - 1.0 && v < rails.1 + 1.0,
            "{what} at {t}: {v} V"
        );
        if *t > at + 2.0 * H {
            let (now, exact) = (row[1], i(*t));
            assert!(
                (now - exact).abs() < 0.35,
                "{what} at {t}: {now} for {exact} A"
            );
        }
    }
}

const PERIODS: [f64; 6] = [0.4, 0.5, 0.65, 0.83, 1.1, 1.4];
const RESTS: [f64; 7] = [3e-5, 1.2e-4, 1e-3, 5e-3, 0.03, 0.3, 0.9];

#[test]
fn the_diode_of_a_chopper_takes_over_the_coil_wherever_the_switch_opens() {
    // 100 V, 80 V behind the coil. Without a look at the first stage the node
    // rose to 2.1 kV and the current of the coil was lost.
    for periods in PERIODS {
        for rest in RESTS {
            let at = (4.0 - rest) * H;
            let mut c = vec![
                source("E1", "s", 100.0),
                switch("s", "x"),
                diode("D1", "gnd", "x"),
                json!({"type": "inductor", "name": "L1", "nodes": ["x", "o"],
                    "inductance_h": L, "initial_current_a": 8.0}),
                source("E2", "o", 80.0),
            ];
            c.extend(stray(periods, 100.0));
            let i = |t: f64| 8.0 + 20.0 / L * at - 80.0 / L * (t - at);
            let what = format!("{periods} steps, rest {rest}");
            for out in whole_and_divided(c.clone(), off_at(at)) {
                holds(&out, at, (0.0, 100.0), i, &what);
            }
        }
    }
}

#[test]
fn the_current_of_a_bridge_leg_goes_on_through_the_right_diode() {
    // The lower switch of a leg opens on a current out of the node of the load,
    // which goes on through the upper diode. When that diode was missed, the
    // lower one conducted when the node had swung back, within the rails.
    for periods in PERIODS {
        for rest in RESTS {
            let at = (4.0 - rest) * H;
            let mut c = vec![
                source("E1", "p", 100.0),
                switch("x", "gnd"),
                diode("DU", "x", "p"),
                diode("DL", "gnd", "x"),
                json!({"type": "inductor", "name": "L1", "nodes": ["o", "x"],
                    "inductance_h": L, "initial_current_a": 8.0}),
                source("E2", "o", 20.0),
            ];
            c.extend(stray(periods, 0.0));
            let i = |t: f64| 8.0 + 20.0 / L * at - 80.0 / L * (t - at);
            let what = format!("{periods} steps, rest {rest}");
            for out in whole_and_divided(c.clone(), off_at(at)) {
                holds(&out, at, (0.0, 100.0), i, &what);
            }
        }
    }
}

#[test]
fn a_ringing_that_has_died_away_moves_no_diode() {
    // A series circuit released at 100 V swings with a period of a few steps and
    // dies away with a known envelope. The diode follows it, until what is left
    // is below the threshold of the diode states, 1e-6 of the largest voltage:
    // the threshold holds after an inner stage as it does at the end of a step.
    for (periods, q) in [(2.1, 6.0), (2.1, 12.0), (3.3, 6.0), (3.3, 12.0)] {
        let at = 5.3 * H;
        let w = 2.0 * std::f64::consts::PI / (periods * H);
        let z = w * L;
        let c = vec![
            source("E1", "s", 100.0),
            // Nearly open: what leaks through must stay below the threshold too.
            json!({"type": "controlled_switch", "name": "Q1", "nodes": ["s", "x"], "gate": "g",
                "on_resistance_ohm": 1e-2, "off_resistance_ohm": 1e9}),
            json!({"type": "inductor", "name": "L1", "nodes": ["x", "o"], "inductance_h": L}),
            resistor("RL", "o", "gnd", z / q),
            resistor("RS", "x", "n", z / q),
            json!({"type": "capacitor", "name": "C1", "nodes": ["n", "gnd"],
                "capacitance_f": 1.0 / (w * z), "initial_voltage_v": 100.0}),
            json!({"type": "diode", "name": "D1", "nodes": ["x", "y"], "on_resistance_ohm": 1e-2,
                "off_resistance_ohm": 1e8}),
            resistor("RY", "y", "gnd", 50.0 * z),
        ];
        // exp(-w t / q) is 1e-6 here; 2S-DIRK damps no less.
        let still = at + 1e6_f64.ln() * q / w;
        let end = at + 2.0 * (still - at);
        for out in whole_and_divided_until(c.clone(), off_at(at), end) {
            let events = out.stats.events.iter().filter(|e| e.component == "D1");
            let times: Vec<f64> = events.map(|e| e.time_s).collect();
            assert!(times.len() > 5, "{periods} steps, q {q}: the diode follows");
            let last = times.iter().copied().fold(0.0, f64::max);
            assert!(
                last < still,
                "{periods} steps, q {q}: moved at {last}, still from {still}"
            );
        }
    }
}

#[test]
fn the_coil_keeps_its_current_where_the_switch_opens_just_before_a_grid_point() {
    // The node falls below 0 V within a few thousandths of a step, and swings on
    // with the stray capacitance. On the line from the start to the first stage
    // the diode closed up to 0.05 of a step late, and the coil lost 0.92 A of 8 A
    // (#421). What is left are the 10 mohm of the switch and the diode.
    for periods in [0.2, 0.3, 0.4, 0.5, 0.65, 0.83, 1.1, 1.4] {
        for rest in [3e-5, 1.2e-4, 1e-3, 5e-3, 0.03] {
            let at = (4.0 - rest) * H;
            let mut c = vec![
                source("E1", "s", 100.0),
                switch("s", "x"),
                diode("D1", "gnd", "x"),
                json!({"type": "inductor", "name": "L1", "nodes": ["x", "o"],
                    "inductance_h": L, "initial_current_a": 8.0}),
                source("E2", "o", 80.0),
            ];
            c.extend(stray(periods, 100.0));
            for out in whole_and_divided(c.clone(), off_at(at)) {
                for (t, row) in out.t.iter().zip(&out.rows).filter(|r| *r.0 > at + 2.0 * H) {
                    let exact = 8.0 + 20.0 / L * at - 80.0 / L * (t - at);
                    let off = (row[1] - exact).abs();
                    assert!(
                        off < 0.02,
                        "{periods} steps, rest {rest} at {t}: off by {off} A"
                    );
                }
            }
        }
    }
}

#[test]
fn the_diodes_of_the_earlier_crossing_act_and_not_those_of_the_first_place() {
    // The swing of 0.2 to 0.3 steps passes both rails within the step: at its
    // first stage the upper diode seems to conduct, and before that the lower one
    // takes over. With the upper one the coil turned round and lost 9 A.
    for periods in [0.2, 0.3] {
        for rest in [1e-5, 3e-5] {
            for (i0, e2) in [(2.0, 30.0), (2.0, 60.0), (8.0, 60.0)] {
                let at = (4.0 - rest) * H;
                let mut c = vec![
                    source("E1", "p", 100.0),
                    switch("p", "x"),
                    diode("DU", "x", "p"),
                    diode("DL", "gnd", "x"),
                    json!({"type": "inductor", "name": "L1", "nodes": ["x", "o"],
                        "inductance_h": L, "initial_current_a": i0}),
                    source("E2", "o", e2),
                ];
                c.extend(stray(periods, 100.0));
                for out in whole_and_divided(c.clone(), off_at(at)) {
                    for (t, row) in out.t.iter().zip(&out.rows).filter(|r| *r.0 > at + 2.0 * H) {
                        let exact = i0 + (100.0 - e2) / L * at - e2 / L * (t - at);
                        let off = (row[1] - exact).abs();
                        assert!(
                            exact < 0.5 || off < 0.02,
                            "{periods} steps, rest {rest}, {i0} A, {e2} V at {t}: off by {off} A"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn no_earlier_crossing_is_looked_for_right_after_an_action() {
    // A three-level leg of a random set, cut down. The diode at the middle takes
    // over and opens again within the settling. The value at the start of the
    // part that follows is that before the action: taken for the start, it gave
    // a crossing a shortest part away, again and again up to the limit (W270).
    let r = |name: &str, a: &str, b: &str, ohm: f64| resistor(name, a, b, ohm);
    let d = |name: &str, a: &str, b: &str| {
        json!({"type": "diode", "name": name, "nodes": [a, b],
            "on_resistance_ohm": 0.0009630195773215319,
            "off_resistance_ohm": 211668.77126605005})
    };
    let half = |name: &str, a: &str, b: &str| {
        json!({"type": "voltage_source", "name": name, "nodes": [a, b],
            "waveform": {"type": "dc", "value": 64.36485344456692}})
    };
    let c = |name: &str, a: &str, farad: f64| {
        json!({"type": "capacitor", "name": name, "nodes": [a, "gnd"], "capacitance_f": farad,
            "initial_voltage_v": 128.69})
    };
    let s = |name: &str, a: &str, b: &str, gate: &str| {
        json!({"type": "controlled_switch", "name": name, "nodes": [a, b], "gate": gate,
            "on_resistance_ohm": 0.0009630195773215319,
            "off_resistance_ohm": 211668.77126605005})
    };
    let h = 5e-7;
    let mut m = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 7.5 * h, "method": "2s-dirk",
            "switching": "interpolated"},
        "components": [half("E", "e", "mid"), half("E2", "mid", "n"),
            r("RG", "n", "gnd", 0.002116687712660501),
            s("Q1", "e", "u", "g1"), s("Q2", "u", "x", "g2"),
            d("D3", "w", "x"), d("D4", "n", "w"), d("DU", "mid", "u"),
            r("RSx", "x", "nx", 0.35094725107894775), c("CSx", "nx", 6.325336954827961e-11),
            r("RNu", "u", "mu", 59.48568130984996), c("CNu", "mu", 1.5062305622684508e-10),
            {"type": "inductor", "name": "Lx", "nodes": ["x", "zx"],
                "inductance_h": 9.491233367836038e-5, "initial_current_a": 41.53},
            r("Rx", "zx", "mid", 0.8466750850642002)],
        "controls": [
            {"type": "step", "name": "g1", "time_s": (4.0 - 6e-5) * h, "before": 1.0, "after": 0.0},
            {"type": "step", "name": "g2", "time_s": 1.0, "before": 1.0, "after": 0.0}],
        "outputs": [{"type": "node_voltage", "node": "x"},
            {"type": "branch_current", "component": "Lx"}]});
    for out in both(&mut m) {
        assert!(!out.stats.warnings.iter().any(|w| w.code == "W270"));
        // The coil goes on through the diode at the middle.
        let last = out.rows.last().unwrap();
        assert!(
            (last[0] - 64.3).abs() < 0.1 && (last[1] - 41.58).abs() < 0.02,
            "{last:?}"
        );
    }
}

#[test]
fn what_a_discarded_part_left_does_not_stay_where_it_is_solved_again() {
    // The gap sparks over as the switch opens, and goes out when the diode takes
    // the coil over. The step after it takes half steps, and the first of them changes
    // the states: each time the part up to the crossing is solved again, they have to be
    // those of its start. With what the discarded part left the coil was off by up to 0.2 A.
    for (periods, rest, i0) in [
        (1.195, 3.1e-5, 1.6),
        (1.34, 1.5e-4, 2.2),
        (1.035, 4e-4, 1.6),
    ] {
        let at = (4.0 - rest) * H;
        let mut c = vec![
            source("E1", "s", 100.0),
            switch("s", "x"),
            diode("D1", "gnd", "x"),
            json!({"type": "inductor", "name": "L1", "nodes": ["x", "o"],
                "inductance_h": L, "initial_current_a": i0}),
            source("E2", "o", 50.0),
            json!({"type": "nonlinear_resistor", "name": "G1", "nodes": ["x", "gnd"],
                "sparkover_voltage_v": 120.0, "characteristic": {"type": "table",
                    "voltage_v": [20.0, 30.0], "current_a": [20.0, 2000.0], "symmetric": true}}),
        ];
        c.extend(stray(periods, 100.0));
        let mut m = json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": H, "end_time_s": 7.5 * H, "method": "trapezoidal",
                "switching": "interpolated"},
            "components": c, "controls": off_at(at),
            "outputs": [{"type": "node_voltage", "node": "x"},
                {"type": "branch_current", "component": "L1"}]});
        for out in both(&mut m) {
            for (t, row) in out.t.iter().zip(&out.rows).filter(|r| *r.0 > at + 2.0 * H) {
                let exact = i0 + 50.0 / L * at - 50.0 / L * (t - at);
                let off = (row[1] - exact).abs();
                assert!(
                    off < 0.015,
                    "{periods} steps, rest {rest} at {t}: off by {off} A"
                );
            }
        }
    }
}
