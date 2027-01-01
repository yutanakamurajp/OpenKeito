//! Long runs of lines between inductances and capacitances (issue #161).
//!
//! - The three passive circuits of a `bergeron_line` and a
//!   `frequency_dependent_line` whose values grew without bound under
//!   2S-DIRK (to 1e241 and more over 1e5 steps when the stages read the
//!   delayed values by a straight line between neighbouring samples) stay
//!   bounded under both methods.
//! - A travel time of a whole number of steps with an action at a grid
//!   point follows the solution at a fortieth of the step.
//! - Line ends switched within the steps, in series with the source, or by
//!   a switch that carries almost nothing every few steps stay bounded.
//! - A `frequency_dependent_line` whose P is an all-pass (|P| = 1, residues
//!   of both signs) stays bounded between inductors and when open.
//! - Lines switched within the steps far more than 8 times (after the
//!   lock, which reads by the remap of the cells under 2S-DIRK and by the
//!   straight line of the same place under the trapezoidal rule), and a
//!   network of lines with diodes whose half steps are cells of one stage,
//!   stay bounded (docs/adr/0007).
//! - A circuit that grows by itself completes with W223; a source that
//!   starts late from 0 has none.
//! - The current of a diode at the far end of a line does not flow backwards
//!   while the short parts of a step read the waves of long ones (issue #438,
//!   docs/adr/0044).
//! - A `phase_domain_line` of 6 conductors, 2.9 km, whose P_g convolved
//!   over the whole step grew without bound under 2S-DIRK, stays bounded
//!   with the convolution per stage.
//!
//! The criterion of growth: the rows are split into 20 windows; the largest
//! |value| of the last two windows is at most 3 times that of the windows 4
//! to 8 (beats of an undamped circuit stay below that).

mod common;

use common::{run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

const FD_LINE_2KM: &str = include_str!("data/fd_line_2km.json");
const PD_LINE_2_9KM: &str = include_str!("data/pd_line_6_2_9km.json");

fn run(model: &Value) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    let sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    run_sim(sim, loaded.model.simulation.time_step_s)
}

/// The largest |value| of the last 2 of 20 windows of the rows over that of
/// the windows 4 to 8.
fn growth(run: &Run) -> f64 {
    let largest: Vec<f64> = run
        .rows
        .iter()
        .skip(1)
        .map(|r| r.iter().fold(0.0_f64, |m, v| m.max(v.abs())))
        .collect();
    assert!(largest.iter().all(|v| v.is_finite()));
    let n = largest.len();
    let window = |k: usize| {
        largest[k * n / 20..(k + 1) * n / 20]
            .iter()
            .fold(0.0_f64, |m, v| m.max(*v))
    };
    let middle = (3..8).map(window).fold(0.0_f64, f64::max);
    window(18).max(window(19)) / middle
}

/// A dc source of 1 V behind `l` henry at the sending ends of `line` (the
/// first conductor driven, the others held at 0 V behind the same
/// inductance), `c` farad from every receiving end to gnd.
fn lc_circuit(line: Value, n: usize, l: f64, c: f64, h: f64, method: &str, steps: u64) -> Value {
    let mut components = vec![line];
    for k in 0..n {
        components.push(json!({"type": "voltage_source", "name": format!("E{k}"),
            "nodes": [format!("e{k}"), "gnd"],
            "waveform": {"type": "dc", "value": if k == 0 { 1.0 } else { 0.0 }}}));
        components.push(json!({"type": "inductor", "name": format!("X{k}"),
            "nodes": [format!("e{k}"), format!("s{k}")], "inductance_h": l}));
        components.push(json!({"type": "capacitor", "name": format!("C{k}"),
            "nodes": [format!("r{k}"), "gnd"], "capacitance_f": c}));
    }
    let outputs: Vec<Value> = ["s", "r"]
        .iter()
        .flat_map(|e| {
            (0..n).map(move |k| json!({"type": "node_voltage", "node": format!("{e}{k}")}))
        })
        .collect();
    json!({
        "format": "openkeito-model",
        "version": "0.17",
        "simulation": {"time_step_s": h, "end_time_s": steps as f64 * h, "method": method,
            "initialization": "none", "output_interval_steps": 10},
        "components": components,
        "outputs": outputs,
    })
}

/// 50 km of lossless line of one conductor, 1 mH/km and 11.126 nF/km:
/// 166.8 us of travel time, Zc = 300 ohm.
fn lossless_50km() -> Value {
    json!({"type": "bergeron_line", "name": "L", "nodes": [["s0"], ["r0"]], "length_km": 50.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1.0e-3]], "capacitance_f_per_km": [[1.1126e-8]]}})
}

/// 2 km of a flat line of three conductors, fitted (`line_constants`):
/// travel times of 6.67 to 7.6 us.
fn fd_2km() -> Value {
    let mut line: Value = serde_json::from_str(FD_LINE_2KM).unwrap();
    line["nodes"] = json!([["s0", "s1", "s2"], ["r0", "r1", "r2"]]);
    line
}

#[test]
fn the_circuits_that_grew_under_2s_dirk_stay_bounded() {
    // The circuits of issue #161, with the largest |value| that v0.24.1
    // reached in 1e5 steps under 2S-DIRK (its stages read the delayed values
    // by a straight line between the neighbouring samples, a different
    // filter at each stage); under the trapezoidal rule all four stayed
    // bounded already. The last is a neighbour of the second that did not
    // grow.
    let cases = [
        (
            "bergeron_line 51.37 us",
            lossless_50km(),
            1,
            10.38e-3,
            22.99e-9,
            51.37e-6,
            "9.9e241",
        ),
        (
            "bergeron_line 127 us",
            lossless_50km(),
            1,
            18.29e-3,
            34.54e-9,
            127e-6,
            "1.8e284",
        ),
        (
            "bergeron_line 120 us",
            lossless_50km(),
            1,
            18.29e-3,
            34.54e-9,
            120e-6,
            "-",
        ),
        (
            "frequency_dependent_line 2.887 us",
            fd_2km(),
            3,
            0.1122e-3,
            2.463e-9,
            2.887e-6,
            "not finite (E201)",
        ),
    ];
    for (name, line, n, l, c, h, before) in cases {
        for method in ["2s-dirk", "trapezoidal"] {
            let r = run(&lc_circuit(line.clone(), n, l, c, h, method, 100_000));
            let g = growth(&r);
            eprintln!("{name} {method}: growth {g:.3} (v0.24.1 under 2S-DIRK: {before})");
            assert!(g <= 3.0, "{name} {method}: {g}");
            assert!(
                !r.stats.warnings.iter().any(|w| w.code == "W223"),
                "{:?}",
                r.stats.warnings
            );
        }
    }
}

#[test]
fn a_whole_number_of_steps_with_an_action_at_a_grid_point_follows_the_fine_solution() {
    // A lossless line of tau = 7 h (h = 1 us), 1 V behind Zc/3 switched on
    // at the grid point of 20 us, the far end at a capacitance, an inductance
    // beside a resistance, or an inductance beside a capacitance. The
    // reference is the same circuit at h/40. The rows next to a front are
    // left out (a front between two rows is in one or the other); the rest
    // is within 1 % under 2S-DIRK and 1.5 % under the trapezoidal rule (root
    // mean square, of the largest value).
    let h = 1e-6;
    let zc = 300.0;
    let length = 7.0 * h / (1e-3 * 1.1126e-8_f64).sqrt();
    let ends = [
        (
            "C",
            vec![
                json!({"type": "capacitor", "name": "C", "nodes": ["r0", "gnd"], "capacitance_f": 3.0 * h / zc}),
            ],
        ),
        (
            "L || R",
            vec![
                json!({"type": "inductor", "name": "Lr", "nodes": ["r0", "gnd"], "inductance_h": 3.0 * h * zc}),
                json!({"type": "resistor", "name": "R", "nodes": ["r0", "gnd"], "resistance_ohm": 2.0 * zc}),
            ],
        ),
        (
            "L || C",
            vec![
                json!({"type": "inductor", "name": "Lr", "nodes": ["r0", "gnd"], "inductance_h": 30.0 * h * zc}),
                json!({"type": "capacitor", "name": "C", "nodes": ["r0", "gnd"], "capacitance_f": 3.0 * h / zc}),
            ],
        ),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        for (name, end) in &ends {
            let model = |step: f64| {
                let mut components = vec![
                    json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                        "waveform": {"type": "dc", "value": 1.0}}),
                    json!({"type": "resistor", "name": "Rs", "nodes": ["e", "x"], "resistance_ohm": zc / 3.0}),
                    json!({"type": "switch", "name": "S", "nodes": ["x", "s0"], "close_time_s": 20e-6}),
                    json!({"type": "bergeron_line", "name": "L", "nodes": [["s0"], ["r0"]], "length_km": length,
                        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                            "inductance_h_per_km": [[1.0e-3]], "capacitance_f_per_km": [[1.1126e-8]]}}),
                ];
                components.extend(end.iter().cloned());
                json!({
                    "format": "openkeito-model",
                    "version": "0.17",
                    "simulation": {"time_step_s": step, "end_time_s": 400e-6, "method": method,
                        "initialization": "none",
                        "output_interval_steps": (h / step).round() as u64},
                    "components": components,
                    "outputs": [{"type": "node_voltage", "node": "r0"}],
                })
            };
            let coarse = run(&model(h));
            let fine = run(&model(h / 40.0));
            assert_eq!(coarse.rows.len(), fine.rows.len());
            let tau = 7.0 * h;
            let near_front = |t: f64| {
                (0..30).any(|m| {
                    let arrival = 20e-6 + (2 * m + 1) as f64 * tau;
                    (t - arrival).abs() <= 1.01 * h
                })
            };
            let largest = fine.rows.iter().fold(0.0_f64, |m, r| m.max(r[0].abs()));
            let (sum, count) = coarse
                .t
                .iter()
                .zip(coarse.rows.iter().zip(&fine.rows))
                .filter(|(t, _)| !near_front(**t))
                .fold((0.0, 0), |(s, n), (_, (a, b))| {
                    (s + (a[0] - b[0]).powi(2), n + 1)
                });
            let rms = (sum / count as f64).sqrt() / largest;
            eprintln!("{method}, far end {name}: rms {:.3} %", 100.0 * rms);
            // The trapezoidal rule is the less accurate method at the ends
            // (found: 0.04 to 0.06 % under 2S-DIRK, 0.64 to 0.94 % under
            // the trapezoidal rule).
            let limit = if method == "2s-dirk" { 0.01 } else { 0.015 };
            assert!(rms < limit, "{method} {name}: {rms}");
        }
    }
}

#[test]
fn a_line_end_switched_within_the_steps_stays_bounded() {
    // Lossless lines of three conductors (a random transformation, 250 to
    // 650 ohm, travel times 3.3 and 9.0 steps) between 1 V behind an
    // inductance and capacitances, with a resistance at one far end
    // switched within every step (`switching` "interpolated", 4e4 steps):
    // cases of a scan of 480 that grew under 2S-DIRK in v0.24.1 (to the
    // growth in parentheses).
    for (name, text, before) in [
        (
            "k = 1, 3.29 steps",
            include_str!("data/toggle_224.json"),
            "1.7e161",
        ),
        (
            "k = 1, 8.99 steps",
            include_str!("data/toggle_352.json"),
            "2.5e24",
        ),
    ] {
        let model: Value = serde_json::from_str(text).unwrap();
        let r = run(&model);
        let g = growth(&r);
        eprintln!("{name}: growth {g:.3} (v0.24.1: {before})");
        assert!(g <= 3.0, "{name}: {g}");
    }
}

#[test]
fn a_switch_in_series_with_the_source_every_few_steps_stays_bounded() {
    // A switch between 1 V and the sending end of a lossless line (one
    // conductor, or three in a `bergeron_line` or a `frequency_dependent_line`
    // of a random transformation), opened and closed by a comparator every 2
    // or 3 steps within the steps, L, C and R at random at the ends, 1.2e5
    // steps of 1 µs (`switching` "interpolated"). v0.24.1 kept them bounded;
    // reading the steps of the actions by the cubic (a mark once per 20
    // steps) made them grow to the values in parentheses.
    for (name, text, grew) in [
        (
            "one conductor, every 2 steps",
            include_str!("data/series_b1_150.json"),
            "3.4e6",
        ),
        (
            "one conductor, every 3 steps",
            include_str!("data/series_b1_24.json"),
            "1.4e10",
        ),
        (
            "three conductors, every 2 steps",
            include_str!("data/series_b3_1.json"),
            "1.5e3",
        ),
        (
            "frequency-dependent, every 2 steps",
            include_str!("data/series_fd3_52.json"),
            "6.9e166",
        ),
    ] {
        let model: Value = serde_json::from_str(text).unwrap();
        let r = run(&model);
        let g = growth(&r);
        eprintln!("{name}: growth {g:.3} (with the cubic through the actions: {grew})");
        assert!(g <= 3.0, "{name}: {g}");
    }
}

#[test]
fn a_switch_carrying_almost_nothing_every_few_steps_stays_bounded() {
    // A lossless line between L and C with 10 mA dc into the sending end
    // and a switch of 1e9 / 1e10 ohm to ground at the sending end (or at
    // both ends), opened and closed by a comparator every about k steps:
    // physically the circuit without the switch. v0.24.1 kept them bounded.
    // With the end of the switch alone reading the old way around its
    // actions (the other by the cubic) their growth was the first value in
    // parentheses; with both ends so but without the old reading for good
    // after 8 actions, the second (the readings change every k steps).
    for (name, text, grew) in [
        (
            "one conductor, k = 2, \"grid\", 6e4 steps",
            include_str!("data/negligible_b1_77_grid.json"),
            "9.0e39, 1.0e-5",
        ),
        (
            "one conductor, k = 5",
            include_str!("data/negligible_b1_5_30.json"),
            "1.5e45, 0.90",
        ),
        (
            "three conductors, k = 2",
            include_str!("data/negligible_b3_148.json"),
            "7.8e8, 1.0",
        ),
        (
            "frequency-dependent, k = 2",
            include_str!("data/negligible_fd3_77.json"),
            "710, 0.08",
        ),
        (
            "one conductor, both ends, k = 14",
            include_str!("data/negligible_b1_both_14_239.json"),
            "74, 74",
        ),
    ] {
        let model: Value = serde_json::from_str(text).unwrap();
        let r = run(&model);
        let g = growth(&r);
        eprintln!("{name}: growth {g:.3} (ends apart, changing readings: {grew})");
        assert!(g <= 3.0, "{name}: {g}");
    }
}

/// One conductor, Yc = 0.01 S, P(s) = (a - s)/(a + s) = -1 + 2a/(s + a)
/// with a = 0.5/h, τ = `steps` steps; 10 mA dc into the sending end, `ends`
/// ("L": 0.1 mH to gnd at both ends, "open": nothing), 1e5 steps of 1 µs.
fn all_pass(steps: f64, ends: &str, method: &str) -> Value {
    let h = 1e-6;
    let a = 0.5 / h;
    let mut components = vec![
        json!({"type": "frequency_dependent_line", "name": "LN", "nodes": [["s"], ["r"]],
            "transform": [[1.0]],
            "modes": [{"travel_time_s": steps * h,
                "characteristic_admittance": {"constant_s": 0.01, "poles_per_s": [],
                    "residues_s_per_s": []},
                "propagation": {"constant": -1.0, "poles_per_s": [-a],
                    "residues_per_s": [2.0 * a]}}]}),
        json!({"type": "current_source", "name": "J", "nodes": ["gnd", "s"],
            "waveform": {"type": "dc", "value": 0.01}}),
    ];
    if ends == "L" {
        for node in ["s", "r"] {
            components.push(json!({"type": "inductor", "name": format!("L{node}"),
                "nodes": [node, "gnd"], "inductance_h": 1e-4}));
        }
    }
    json!({"format": "openkeito-model", "version": "0.17", "name": "all_pass",
        "simulation": {"time_step_s": h, "end_time_s": 1e5 * h, "method": method,
            "initialization": "none", "output_interval_steps": 10},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": "s"}, {"type": "node_voltage", "node": "r"}]})
}

#[test]
fn a_propagation_function_that_is_an_all_pass_stays_bounded() {
    // Passive (|P(jω)| = 1 at every ω) with residues of both signs: the
    // convolution of P per stage by the parabola through three steps reached
    // |P_d| = 1.15 for a·h = 0.5 and grew here to 3.3e9 (2S-DIRK, 10.5
    // steps), 5.1e53 (trapezoidal, 3.3 steps) and 3.4e21 (open ends). The
    // straight line keeps |P_d| <= 1. Open, the source charges the line
    // (a ramp: a growth of 2.5 by the criterion).
    for (steps, ends, method) in [
        (10.5, "L", "2s-dirk"),
        (3.3, "L", "2s-dirk"),
        (3.3, "L", "trapezoidal"),
        (3.3, "open", "trapezoidal"),
        (10.5, "open", "2s-dirk"),
    ] {
        let r = run(&all_pass(steps, ends, method));
        let g = growth(&r);
        eprintln!("all-pass {steps} steps, {ends}, {method}: growth {g:.3}");
        assert!(g <= 3.0, "{steps} {ends} {method}: {g}");
        assert!(r.stats.warnings.iter().all(|w| w.code != "W223"));
    }
}

#[test]
fn a_circuit_that_grows_by_itself_completes_with_w223() {
    // A parallel L C (1 mH, 1 uF) fed through 1 kohm, with a vccs that
    // feeds 2 mS of the voltage back into the node: a negative conductance
    // of 1 mS, an oscillation that grows by e^(500 t). Over 0.1 s it grows
    // by e^50; the run completes, with W223 for the voltage.
    let model = json!({
        "format": "openkeito-model",
        "version": "0.17",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 0.1, "initialization": "none",
            "output_interval_steps": 10},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R", "nodes": ["e", "n"], "resistance_ohm": 1e3},
            {"type": "inductor", "name": "L", "nodes": ["n", "gnd"], "inductance_h": 1e-3},
            {"type": "capacitor", "name": "C", "nodes": ["n", "gnd"], "capacitance_f": 1e-6},
            {"type": "vccs", "name": "G", "control": ["n", "gnd"], "output": ["gnd", "n"], "transconductance_s": 2e-3},
        ],
        "outputs": [{"type": "node_voltage", "node": "n"}, {"type": "node_voltage", "node": "e"}],
    });
    let r = run(&model);
    let w223: Vec<_> = r
        .stats
        .warnings
        .iter()
        .filter(|w| w.code == "W223")
        .collect();
    assert_eq!(w223.len(), 1, "{:?}", r.stats.warnings);
    assert_eq!(w223[0].path, "V(n)");
    assert!(w223[0].message.contains("V(n) ("), "{}", w223[0].message);
    // The source voltage does not grow and is not named.
    assert!(!w223[0].message.contains("V(e)"), "{}", w223[0].message);
}

#[test]
fn a_source_that_starts_late_from_0_has_no_w223() {
    // A source on a resistor, 0 V until 91 to 99 % of the run: from there on a
    // constant 100 V, or a straight line up to the end. Neither diverges
    // (#341), whatever the method and the division of the circuit.
    for percent in [91, 94, 95, 96, 99] {
        let start = percent as f64 * 1e-4;
        for waveform in [
            json!({"type": "step", "before": 0.0, "after": 100.0, "time_s": start}),
            json!({"type": "ramp", "peak": 100.0, "front_time_s": 1e-2, "start_time_s": start}),
        ] {
            for method in ["2s-dirk", "trapezoidal"] {
                for partitioning in ["off", "auto", "every_line"] {
                    let r = run(&json!({
                        "format": "openkeito-model",
                        "version": "0.24",
                        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-2,
                            "initialization": "none", "method": method,
                            "partitioning": partitioning},
                        "components": [
                            {"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                             "waveform": waveform},
                            {"type": "resistor", "name": "R", "nodes": ["a", "gnd"],
                             "resistance_ohm": 10.0},
                        ],
                    }));
                    // It did start before the end.
                    assert!(r.rows.last().unwrap()[r.col("V(a)")] > 0.5);
                    assert!(
                        r.stats.warnings.iter().all(|w| w.code != "W223"),
                        "{waveform} {method} {partitioning}: {:?}",
                        r.stats.warnings
                    );
                }
            }
        }
    }
}

#[test]
fn a_phase_domain_line_that_grew_without_the_convolution_per_stage_stays_bounded() {
    // A fit of a prototype of the line (6 conductors, 2.9 km, rho 3000 ohm m,
    // groups of 10.67 and 9.585 us, under its rule of that time) between
    // 0.55 mH and 22.3 nF, h = 2.398 us (tau / h = 4.0). With every P_g
    // convolved over the whole step from f of the last sample, 2S-DIRK grew
    // to values that are not finite (E201 before 1e5 steps; measured with a
    // build of that form). With the convolution per stage both methods stay
    // bounded (measured: 0.99986 and 0.99984).
    let mut line: Value = serde_json::from_str(PD_LINE_2_9KM).unwrap();
    line["nodes"] = json!([
        (0..6).map(|k| format!("s{k}")).collect::<Vec<_>>(),
        (0..6).map(|k| format!("r{k}")).collect::<Vec<_>>()
    ]);
    for method in ["2s-dirk", "trapezoidal"] {
        let mut m = lc_circuit(line.clone(), 6, 0.55e-3, 22.3e-9, 2.398e-6, method, 100_000);
        m["version"] = json!("0.18");
        let r = run(&m);
        let g = growth(&r);
        eprintln!("phase_domain_line 2.9 km {method}: growth {g:.5}");
        assert!(g <= 1.001, "{method}: {g}");
    }
}

/// The model of `text` run `times` times as long.
fn longer(text: &str, times: f64) -> Value {
    let mut model: Value = serde_json::from_str(text).unwrap();
    let end = model["simulation"]["end_time_s"].as_f64().unwrap();
    model["simulation"]["end_time_s"] = json!(end * times);
    model
}

#[test]
fn a_line_that_switches_often_stays_bounded_after_the_lock() {
    // Lossless lines between weakly damped L and C, switched within the
    // steps (`switching` "interpolated", h = 1 us) far more than 8 times:
    // after the lock the line reads by the remap of its cells under 2S-DIRK
    // and by the straight line of the same place under the trapezoidal rule
    // (docs/adr/0007). Before, it read as in 0.24.1 and grew to the value in
    // parentheses (the growth at the length run here).
    for (name, text, times, grew) in [
        // Bounded in 0.24.1, growing since the lock (with W223 at 16 times
        // the length: 1.3e4); a `frequency_dependent_line` without poles.
        (
            "frequency-dependent, a resistance at one end, every 2 steps, 1.6e5 steps",
            include_str!("data/remap_fd3_end_117_k2.json"),
            4.0,
            "10.5",
        ),
        (
            "frequency-dependent, a switch in series, every step, 1.6e5 steps",
            include_str!("data/remap_fd3_series_7_k1.json"),
            4.0,
            "1.9e3",
        ),
        // Growing in 0.24.1 too.
        (
            "one conductor, a switch in series, every step, 4e4 steps",
            include_str!("data/remap_b1_series_32_k1.json"),
            1.0,
            "1.3e17",
        ),
        (
            "three conductors, both ends, every step, trapezoidal, 4e4 steps",
            include_str!("data/remap_b3_both_18_k1_trapezoidal.json"),
            1.0,
            "2.2e57",
        ),
    ] {
        let r = run(&longer(text, times));
        let g = growth(&r);
        eprintln!("{name}: growth {g:.4} (before: {grew})");
        assert!(r.stats.events.len() > 1000, "{name}");
        assert!(g <= 3.0, "{name}: {g}");
        assert!(r.stats.warnings.iter().all(|w| w.code != "W223"), "{name}");
    }
}

#[test]
fn a_network_of_lines_with_diodes_and_half_steps_stays_bounded_after_the_lock() {
    // Four lines in a chain (one of them with losses) between capacitances,
    // an inductance and three diodes with snubbers, fed by a source behind
    // a resistance, 1e5 steps of 1 us, solved whole: the diodes act far
    // more than 8 times, and a diode that stops at a current zero takes two
    // half steps of backward Euler, cells of one stage. The remap reads a
    // cell of two stages for one of one by the weights b of the method
    // (`LineConst::remap`); passing the value of the first stage instead,
    // or reading the half steps as cells of two stages, made these grow to
    // 1.2e5 ("interpolated") and 3.6e9 ("grid").
    for (name, text) in [
        ("interpolated", include_str!("data/remap_diodes_55.json")),
        ("grid", include_str!("data/remap_diodes_55_grid.json")),
    ] {
        let r = run(&serde_json::from_str(text).unwrap());
        let g = growth(&r);
        eprintln!("diodes, {name}: growth {g:.4}");
        assert!(r.stats.events.len() > 1000, "{name}");
        assert!(g <= 3.0, "{name}: {g}");
        assert!(r.stats.warnings.iter().all(|w| w.code != "W223"), "{name}");
    }
}

#[test]
fn a_fitted_frequency_dependent_line_keeps_its_reading_after_the_lock() {
    // The remap of the cells after the lock is for lines without poles
    // (docs/adr/0007). Fitted `frequency_dependent_line`s of three
    // conductors (Yc and P with 9 to 15 poles, travel times of 1.26 to 1.27
    // steps, a resistance at one end switched within every step, 6e4 steps)
    // keep the reading of 0.24.1: read by the remap, with P convolved per
    // stage, they grew to the value in parentheses. That a pole in Yc alone
    // keeps the reading too is checked in `fd_line.rs`.
    for (name, text, grew) in [
        (
            "1.27 steps",
            include_str!("data/remap_fitted_fd3_97_k1.json"),
            "1.0e2",
        ),
        (
            "1.26 steps",
            include_str!("data/remap_fitted_fd3_1_k1.json"),
            "8.3",
        ),
    ] {
        let r = run(&serde_json::from_str(text).unwrap());
        let g = growth(&r);
        eprintln!("fitted frequency-dependent, {name}: growth {g:.4} (by the remap: {grew})");
        assert!(r.stats.events.len() > 1000, "{name}");
        assert!(g <= 3.0, "{name}: {g}");
        assert!(r.stats.warnings.iter().all(|w| w.code != "W223"), "{name}");
    }
}

#[test]
fn the_trapezoidal_rule_keeps_the_straight_line_of_the_same_place_after_the_lock() {
    // A `bergeron_line` of three conductors between weakly damped L and C,
    // both ends switched within the steps every 5 steps, 4e4 steps of the
    // trapezoidal rule: after the lock it reads the straight line between
    // the same place of two steps (docs/adr/0007). Read by the remap of the
    // cells, as under 2S-DIRK, it grew to 8.6e23 (1.5e96 in 1.6e5 steps).
    let r = run(
        &serde_json::from_str(include_str!("data/remap_b3_both_24_k5_trapezoidal.json")).unwrap(),
    );
    let g = growth(&r);
    eprintln!("three conductors, both ends, every 5 steps, trapezoidal: growth {g:.4}");
    assert!(r.stats.events.len() > 1000);
    assert!(g <= 3.0, "{g}");
    assert!(r.stats.warnings.iter().all(|w| w.code != "W223"));
}

/// A dc source behind a switch (closed from `close` to `open`) and a diode to gnd
/// at one end of an overhead line of 3.6 km (1.24 steps), and at the other a diode
/// that charges a capacitor with a load.
fn charging_line(close: f64, open: f64, partitioning: &str) -> Value {
    let step = |name: &str, t: f64| json!({ "type": "step", "name": name, "time_s": t, "before": 0.0, "after": 1.0 });
    let resistor = |name: &str, a: &str, r: f64| json!({ "type": "resistor", "name": name, "nodes": [a, "gnd"], "resistance_ohm": r });
    let diode = |name: &str, a: &str, b: &str| {
        json!({ "type": "diode", "name": name, "nodes": [a, b],
                "on_resistance_ohm": 0.02, "off_resistance_ohm": 1e8 })
    };
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": { "time_step_s": 1e-5, "end_time_s": 2e-3, "method": "2s-dirk",
                        "switching": "interpolated", "initialization": "none",
                        "partitioning": partitioning },
        "components": [
            { "type": "voltage_source", "name": "E", "nodes": ["p", "gnd"],
              "waveform": { "type": "dc", "value": 20e3 } },
            { "type": "controlled_switch", "name": "Q", "nodes": ["p", "x"], "gate": "g",
              "on_resistance_ohm": 0.02, "off_resistance_ohm": 1e8 },
            diode("DF", "gnd", "x"),
            { "type": "bergeron_line", "name": "LN", "nodes": [["x"], ["z"]], "length_km": 3.6,
              "per_km": { "type": "matrix", "resistance_ohm_per_km": [[0.3]],
                          "inductance_h_per_km": [[1.36e-3]],
                          "capacitance_f_per_km": [[8.7e-9]] } },
            diode("DZ", "z", "c"),
            { "type": "capacitor", "name": "CC", "nodes": ["c", "gnd"],
              "capacitance_f": 80e-9, "initial_voltage_v": 4500.0 },
            resistor("RC", "c", 150.0),
            resistor("RZ", "z", 5000.0),
        ],
        "controls": [
            step("on", close),
            step("off", open),
            { "type": "sum", "name": "g", "inputs": ["on", "off"], "signs": [1.0, -1.0] }
        ],
        "outputs": [{ "type": "branch_current", "component": "DZ" }]
    })
}

#[test]
fn a_diode_at_the_end_of_a_line_does_not_switch_in_every_short_part_of_a_step() {
    // The diodes act more than 8 times, so the line reads by the remap of the cells.
    // Before (docs/adr/0044) both stages of a short part of a step took the values of
    // a long cell one travel time back, so the wave jumped by as much in every part
    // however short: DZ was found to cross zero in every one of them, and the rows
    // held up to 4.8 A backwards through it while it conducted.
    for (close, open, before) in [
        (21e-6, 73e-6, 15655),
        (23.5e-6, 65e-6, 14288),
        (26e-6, 65e-6, 401),
    ] {
        for partitioning in ["off", "every_line"] {
            let r = run(&charging_line(close, open, partitioning));
            let what = format!("{close}, {open}, {partitioning}");
            assert_eq!(r.stats.parts > 1, partitioning != "off", "{what}");
            assert!(r.stats.events.len() > 8, "{what}: the line is not locked");
            let backwards = r.rows.iter().fold(0.0_f64, |m, row| m.max(-row[0]));
            let factorizations = r.stats.factorizations;
            eprintln!("{what}: {backwards:.2e} A, {factorizations} factorizations ({before})");
            assert!(backwards < 1e-3, "{what}: {backwards} A backwards");
            assert!(factorizations < 400, "{what}: {factorizations}");
            assert!(r.stats.warnings.iter().all(|w| w.code != "W270"), "{what}");
        }
    }
}
