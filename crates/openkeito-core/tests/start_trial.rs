//! The start of a trapezoidal run from rest or from initial values: a mode
//! far faster than the step, or a quantity that the circuit fixes
//! algebraically, can be set off at t = 0, and the stability function of the
//! trapezoidal rule, near -1 there, keeps it as an alternation that does not
//! decay. The first two steps are tried (`Simulator::damp_start`), and where
//! they alternate more than they change the step after t = 0 takes two half
//! steps of backward Euler. A start that is consistent takes none, and then
//! the run is the same as without the trial, to the last bit.

mod common;

use common::{run_model, run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

type Case = (&'static str, Vec<Value>, Option<&'static str>);

fn sine(amplitude: f64, phase_deg: f64) -> Value {
    json!({"type": "sine", "amplitude": amplitude, "frequency_hz": 50.0,
        "phase_deg": phase_deg, "offset": 0.0})
}

fn dc(value: f64) -> Value {
    json!({"type": "dc", "value": value})
}

fn v(name: &str, a: &str, b: &str, waveform: Value) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b], "waveform": waveform})
}

fn j(name: &str, a: &str, b: &str, waveform: Value) -> Value {
    json!({"type": "current_source", "name": name, "nodes": [a, b], "waveform": waveform})
}

fn r(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn l(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

fn c(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn e(name: &str, out: [&str; 2], control: [&str; 2], gain: f64) -> Value {
    json!({"type": "vcvs", "name": name, "output": out, "control": control,
        "gain_v_per_v": gain})
}

/// The model of `components`, with a node voltage per node and a current per
/// component as outputs; the rows are at every `every` steps.
fn model(
    components: &[Value],
    init: Option<&str>,
    method: &str,
    h: f64,
    steps: u64,
    every: u64,
) -> Value {
    let mut nodes: Vec<String> = Vec::new();
    for comp in components {
        for key in ["nodes", "output", "control"] {
            for n in comp[key].as_array().into_iter().flatten() {
                let n = n.as_str().unwrap().to_string();
                if n != "gnd" && !nodes.contains(&n) {
                    nodes.push(n);
                }
            }
        }
    }
    nodes.sort();
    let mut outputs: Vec<Value> = nodes
        .iter()
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    outputs.extend(
        components
            .iter()
            .map(|comp| json!({"type": "branch_current", "component": comp["name"]})),
    );
    let mut simulation = json!({"time_step_s": h, "end_time_s": steps as f64 * h,
        "method": method, "output_interval_steps": every});
    if let Some(init) = init {
        simulation["initialization"] = init.into();
    }
    json!({"format": "openkeito-model", "version": "0.21", "simulation": simulation,
        "components": components, "outputs": outputs})
}

/// The run of `model` with or without the trial of the start.
fn run(model: &Value, trial: bool) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    let sim = Simulator::from_model(&loaded.model)
        .expect("circuit builds")
        .with_start_trial(trial);
    run_sim(sim, loaded.model.simulation.time_step_s)
}

/// The error of the last 20 rows of `run` against `reference` (the rows at the
/// same times), per column relative to the largest |value| of the column in
/// the reference (from row 1: the row of t = 0 of a start that sets off a jump
/// carries its impulse), at least 1e-3 of the largest voltage or current of the
/// circuit; the largest over the columns.
fn last_20_rows_error(run: &Run, reference: &Run) -> f64 {
    assert_eq!(run.rows.len(), reference.rows.len());
    let n = run.rows.len();
    let kind = |name: &str| name.chars().next().unwrap();
    let big = |k: char| {
        reference
            .columns
            .iter()
            .enumerate()
            .filter(|(_, name)| kind(name) == k)
            .flat_map(|(i, _)| reference.rows.iter().skip(1).map(move |row| row[i].abs()))
            .fold(1e-12, f64::max)
    };
    let (big_v, big_i) = (big('V'), big('I'));
    let mut worst = 0.0f64;
    for (k, name) in reference.columns.iter().enumerate() {
        let largest = reference
            .rows
            .iter()
            .skip(1)
            .map(|row| row[k].abs())
            .fold(0.0, f64::max);
        let floor = 1e-3 * if kind(name) == 'V' { big_v } else { big_i };
        let scale = largest.max(floor).max(1e-12);
        for i in n - 20..n {
            worst = worst.max((run.rows[i][k] - reference.rows[i][k]).abs() / scale);
        }
    }
    worst
}

/// What a run counted, without its timings.
fn counted(run: &Run) -> Value {
    let mut stats = serde_json::to_value(&run.stats).unwrap();
    for key in ["timing", "thread_choice", "part_balance"] {
        stats.as_object_mut().unwrap().remove(key);
    }
    stats
}

fn assert_same_run(case: &str, a: &Run, b: &Run) {
    assert_eq!(a.columns, b.columns, "{case}");
    assert_eq!(a.t.len(), b.t.len(), "{case}");
    for (i, (ra, rb)) in a.rows.iter().zip(&b.rows).enumerate() {
        for (k, (x, y)) in ra.iter().zip(rb).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "{case}: {} at row {i}",
                a.columns[k]
            );
        }
    }
    assert_eq!(counted(a), counted(b), "{case}: what the runs counted");
}

/// The circuits of a start from rest or from initial values that set off a
/// mode far faster than the step (a bleeder of 1 Mohm on a current source
/// into an inductor, a snubber) or an algebraic quantity: with the
/// trapezoidal rule from the start they carry an alternation of the size of
/// the signal, or far more.
fn bad_starts() -> Vec<Case> {
    let jump = vec![
        j("J1", "gnd", "a", sine(10.0, 90.0)),
        l("L1", "a", "b", 1e-2),
        r("R1", "b", "gnd", 5.0),
        r("RP", "a", "gnd", 1e6),
    ];
    let rest_ph0 = {
        let mut k = jump.clone();
        k[0] = j("J1", "gnd", "a", sine(10.0, 0.0));
        k
    };
    let ic = {
        let mut k = jump.clone();
        k[1]["initial_current_a"] = json!(3.0);
        k
    };
    vec![
        ("jump_L_series_J", jump, None),
        ("stiff_J_bleeder_rest_ph0", rest_ph0, None),
        ("stiff_J_bleeder_ic", ic, None),
        (
            "w222_b",
            vec![
                v("V1", "s", "gnd", sine(100.0, 90.0)),
                r("Ra", "s", "x", 1.0),
                c("C2", "x", "y", 1e-2),
                r("RF", "y", "gnd", 1e9),
                e("A1", ["o", "gnd"], ["x", "y"], 2.0),
                c("C1", "o", "gnd", 1e-3),
                r("R1", "o", "gnd", 10.0),
            ],
            Some("steady_state"),
        ),
    ]
}

/// Starts that are consistent: the trial finds no alternation in them.
fn consistent_starts() -> Vec<Case> {
    vec![
        (
            "C across V, from rest",
            vec![
                v("V1", "s", "gnd", sine(1000.0, 90.0)),
                c("C1", "s", "gnd", 1e-4),
                r("R1", "s", "gnd", 10.0),
            ],
            None,
        ),
        (
            "C across V, from rest, phase 0",
            vec![
                v("V1", "s", "gnd", sine(1000.0, 0.0)),
                c("C1", "s", "gnd", 1e-4),
                r("R1", "s", "gnd", 10.0),
            ],
            None,
        ),
        (
            "RC from rest",
            vec![
                v("V1", "s", "gnd", sine(100.0, 0.0)),
                r("R1", "s", "a", 10.0),
                c("C1", "a", "gnd", 1e-4),
            ],
            None,
        ),
        (
            "RL from rest",
            vec![
                v("V1", "s", "gnd", sine(100.0, 90.0)),
                r("R1", "s", "a", 1.0),
                l("L1", "a", "gnd", 1e-2),
            ],
            None,
        ),
        (
            "RLC from rest, dc",
            vec![
                v("V1", "s", "gnd", dc(100.0)),
                r("R1", "s", "a", 1.0),
                l("L1", "a", "b", 1e-3),
                c("C1", "b", "gnd", 1e-5),
            ],
            None,
        ),
        (
            "a capacitor of initial voltage against a source",
            {
                let mut k = vec![
                    v("V1", "s", "gnd", sine(1000.0, 30.0)),
                    c("C1", "s", "gnd", 1e-5),
                    r("R1", "s", "gnd", 10.0),
                ];
                k[1]["initial_voltage_v"] = json!(200.0);
                k
            },
            None,
        ),
        (
            "RLC in the steady state",
            vec![
                v("V1", "s", "gnd", sine(1000.0, 60.0)),
                r("R1", "s", "m", 0.5),
                l("L1", "m", "b", 5e-3),
                r("RL", "b", "gnd", 50.0),
                c("C1", "b", "gnd", 2e-4),
            ],
            Some("steady_state"),
        ),
    ]
}

#[test]
fn a_start_that_sets_off_a_fast_mode_or_an_algebraic_quantity_takes_half_steps() {
    // (the error of the last 20 rows against 2S-DIRK at h/50, at 50 us: what the
    // trapezoidal rule from that start has without the trial, at least, and
    // what it has with it, at most)
    let allowed = [
        ("jump_L_series_J", 1e4, 0.05),
        ("stiff_J_bleeder_rest_ph0", 0.4, 1e-4),
        ("stiff_J_bleeder_ic", 1e4, 0.05),
        ("w222_b", 0.9, 0.05),
    ];
    for (name, components, init) in bad_starts() {
        let h = 5e-5;
        let reference = run(
            &model(&components, init, "2s-dirk", h / 50.0, 200 * 50, 50),
            true,
        );
        let m = model(&components, init, "trapezoidal", h, 200, 1);
        let without = last_20_rows_error(&run(&m, false), &reference);
        let with = run(&m, true);
        let error = last_20_rows_error(&with, &reference);
        let (least, limit) = allowed
            .iter()
            .find(|a| a.0 == name)
            .map(|a| (a.1, a.2))
            .unwrap();
        assert_eq!(with.stats.start_trial, Some(true), "{name}");
        assert!(
            without >= least && error <= limit,
            "{name}: error of the last 20 rows {without:.3e} without the trial, \
             {error:.3e} with it (at least {least} and at most {limit} expected)"
        );
    }
}

#[test]
fn a_consistent_start_takes_no_half_step_and_is_the_run_without_the_trial() {
    for (name, components, init) in consistent_starts() {
        for h in [5e-5, 1e-5] {
            for solver in ["dense", "sparse"] {
                let mut m = model(&components, init, "trapezoidal", h, 200, 1);
                m["simulation"]["linear_solver"] = solver.into();
                let with = run(&m, true);
                let without = run(&m, false);
                let case = format!("{name}, h = {h}, {solver}");
                assert_eq!(with.stats.start_trial, Some(false), "{case}");
                assert_eq!(without.stats.start_trial, None, "{case}");
                assert_same_run(&case, &with, &without);
            }
        }
    }
}

/// The same circuits in every order of their components: the trial, which
/// builds the circuit again, finds the same.
#[test]
fn the_trial_does_not_depend_on_the_order_of_the_components() {
    for (name, components, init) in bad_starts().into_iter().chain(consistent_starts()) {
        let expected = {
            let m = model(&components, init, "trapezoidal", 5e-5, 40, 1);
            run(&m, true).stats.start_trial
        };
        assert!(expected.is_some(), "{name}");
        for first in 1..components.len() {
            let mut rotated = components.clone();
            rotated.rotate_left(first);
            let m = model(&rotated, init, "trapezoidal", 5e-5, 40, 1);
            assert_eq!(
                run(&m, true).stats.start_trial,
                expected,
                "{name}, from {first}"
            );
        }
    }
}

/// 2S-DIRK has no trial: the run is the same, with the trial asked for or not.
#[test]
fn a_run_of_2s_dirk_makes_no_trial() {
    for (name, components, init) in bad_starts() {
        let m = model(&components, init, "2s-dirk", 5e-5, 100, 1);
        let with = run(&m, true);
        assert_eq!(with.stats.start_trial, None, "{name}");
        assert_same_run(name, &with, &run(&m, false));
    }
}

/// A start that takes half steps already (an element from zero state, or a
/// widened t = 0+ that W222 reports) needs no trial.
#[test]
fn a_start_that_takes_half_steps_without_the_trial_makes_none() {
    let (name, mut components, _) = bad_starts().remove(0);
    components[1]["initialization"] = "zero_state".into();
    let m = model(&components, None, "trapezoidal", 5e-5, 100, 1);
    let with = run(&m, true);
    assert_eq!(with.stats.start_trial, None, "{name}");
    assert_same_run(name, &with, &run(&m, false));
}

/// A circuit of two parts joined by a travelling-wave line (`partitioning`
/// "every_line"): the first two steps of the trial are those of the whole
/// circuit, in the divided one as well. The bad start is the bleeder of
/// 1 Mohm on a current source into an inductor, beside the first
/// bus (on nodes of their own); the good one is an RC from rest there.
#[test]
fn a_divided_circuit_is_tried_like_the_whole_one() {
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let tail = || {
        vec![
            json!({"type": "bergeron_line", "name": "LINE", "buses": ["b1", "b2"],
                "length_km": 20.0, "per_km": per_km}),
            json!({"type": "coupled_rl", "name": "LD", "buses": ["b2", "gnd"],
                "impedance": {"type": "sequence", "r1_ohm": 200.0, "l1_h": 0.1,
                    "r0_ohm": 200.0, "l0_h": 0.1}}),
        ]
    };
    let mut bad = vec![
        j("J1", "gnd", "a", sine(10.0, 90.0)),
        l("L1", "a", "x", 1e-2),
        r("R1", "x", "gnd", 5.0),
        r("RP", "a", "gnd", 1e6),
    ];
    bad.extend(tail());
    let mut good = vec![
        v("V1", "s", "gnd", sine(100.0, 0.0)),
        r("R1", "s", "a", 10.0),
        c("C1", "a", "gnd", 1e-4),
    ];
    good.extend(tail());
    for (name, components, taken) in [("bad", bad, true), ("good", good, false)] {
        for partitioning in ["every_line", "off"] {
            let mut m = model(&components, None, "trapezoidal", 2e-5, 200, 1);
            m["simulation"]["partitioning"] = partitioning.into();
            m["outputs"] = json!([
                {"type": "bus_voltage", "bus": "b1"}, {"type": "bus_voltage", "bus": "b2"},
                {"type": "branch_current", "component": "LINE"},
                {"type": "branch_current", "component": "LD"}]);
            let with = run(&m, true);
            let case = format!("{name}, partitioning {partitioning}");
            assert_eq!(with.stats.start_trial, Some(taken), "{case}");
            // (the nodes of the circuit beside the line are a part of their own)
            assert_eq!(
                with.stats.parts,
                if partitioning == "off" { 1 } else { 3 },
                "{case}"
            );
            if !taken {
                assert_same_run(&case, &with, &run(&m, false));
            }
        }
    }
}

/// Every example and benchmark model, with the trapezoidal rule forced and
/// its first steps (the start decides at t = 0): where the trial takes no
/// half step, the run is the run without the trial to the last bit, its
/// rows, its events, its warnings and what it counted. The models that take
/// half steps are exactly three that start from an alternation (see
/// the end of the test); the machines, loads and controls among the others are those
/// whose memory a probe that shared the circuit would have changed in the
/// last digits.
#[test]
fn the_examples_with_the_trapezoidal_rule_are_the_run_without_the_trial_unless_it_takes_steps() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files: Vec<std::path::PathBuf> = ["examples", "benchmarks/models"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join(d)).unwrap())
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(files.len() >= 50, "{} models", files.len());
    let mut taken = Vec::new();
    let mut compared = 0;
    for path in files {
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        let mut m: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let h = match m["simulation"]["time_step_s"].as_f64() {
            Some(h) => h,
            None => continue,
        };
        m["simulation"]["method"] = "trapezoidal".into();
        let end = m["simulation"]["end_time_s"].as_f64().unwrap();
        m["simulation"]["end_time_s"] = json!(end.min(200.0 * h));
        let loaded =
            openkeito_model::load_str(&m.to_string()).unwrap_or_else(|e| panic!("{name}: {e:#?}"));
        let dir = path.parent().unwrap();
        let build = |trial: bool| {
            let sim = Simulator::from_model_in(&loaded.model, dir)
                .unwrap_or_else(|d| panic!("{name}: {d:?}"))
                .with_start_trial(trial);
            run_sim(sim, h)
        };
        let with = build(true);
        if with.stats.start_trial == Some(true) {
            taken.push(name);
            continue;
        }
        compared += 1;
        assert_same_run(&name, &with, &build(false));
    }
    assert!(compared >= 40, "{compared} models compared");
    taken.sort();
    // Exactly these three take half steps. A difference of the first order in place of the
    // second, or no floor under the change, would take more (the floor at 0: nine).
    assert_eq!(
        taken,
        [
            "expression_logic",
            "pwm_inverters_8_divided",
            "thyristor_rectifier"
        ],
        "the models that take half steps"
    );
}

/// The operating points of the trial do not settle (E205), while those of the
/// run do: a source or a switch acts between the two. The trial then says
/// nothing of that circuit, and it runs as without the trial. The common search
/// over the segments (`sim/segments.rs`) would settle the trial: it must not
/// work there, or it changes runs that never need it (half steps after t = 0,
/// and voltages and currents other by up to half of the largest).
///
/// Each model also holds a circuit that nothing connects to the kinks, and
/// that is judged on its own: its source charges a capacitor through a
/// resistance, with a time constant below the step.
#[test]
fn a_trial_whose_operating_points_do_not_settle_changes_nothing() {
    // The voltage of the capacitor at t: the source `volts` sin(wt + phase)
    // behind the time constant tau, from `start` at t = 0.
    let charged = |t: f64, tau: f64, volts: f64, w: f64, phase: f64, start: f64| {
        let (size, lag) = (volts / (w * tau).hypot(1.0), (w * tau).atan());
        let settled = |t: f64| size * (w * t + phase - lag).sin();
        settled(t) + (start - settled(0.0)) * (-t / tau).exp()
    };
    let w = 1000.0 * std::f64::consts::PI;
    let quarter = std::f64::consts::FRAC_PI_2;
    // The column of that capacitor, its time constant and its source: 2000 V
    // behind 0.1 ohm and 1 uF from 1000 V; -74.5 V sin(wt + 300 deg) behind 1
    // ohm and 0.196 uF from rest (the controlled sources at that node carry no
    // current that counts: solved without them the voltage is the same).
    for (name, text, column, tau, source, start) in [
        (
            "coupled kinks and a capacitor",
            include_str!("data/start_trial_unsettled.json"),
            "V(cc)",
            1e-7,
            (2000.0, 0.0, quarter),
            1000.0,
        ),
        (
            "two groups of coupled kinks",
            include_str!("data/start_trial_unsettled_mixed.json"),
            "V(an3)",
            1.96e-7,
            (-74.5, w, 300.0f64.to_radians()),
            0.0,
        ),
    ] {
        let m: Value = serde_json::from_str(text).expect("valid JSON");
        let mut with = run(&m, true);
        let mut without = run(&m, false);
        assert_eq!(with.stats.start_trial, Some(true), "{name}");
        let k = with.columns.iter().position(|c| c == column).unwrap();
        // What two half steps of backward Euler, and then the trapezoidal
        // rule, leave of the first difference to the source.
        let z = m["simulation"]["time_step_s"].as_f64().unwrap() / (2.0 * tau);
        let (volts, w, phase) = source;
        let mut left = (volts * phase.sin() - start).abs() / (1.0 + z).powi(2);
        for (i, &t) in with.t.iter().enumerate().skip(1) {
            let right = charged(t, tau, volts, w, phase, start);
            let error = |run: &Run| (run.rows[i][k] - right).abs();
            assert!(
                error(&with) < 1.01 * left,
                "{name}: {} at {t}",
                error(&with)
            );
            assert!(error(&without) > 5.0 * left, "{name}: {}", error(&without));
            left *= (1.0 - z).abs() / (1.0 + z);
        }
        // The kinks run as without the trial.
        for run in [&mut with, &mut without] {
            run.rows.iter_mut().for_each(|row| row[k] = 0.0);
        }
        with.stats.start_trial = Some(false);
        assert_same_run(name, &with, &without);
    }
}

/// The starts of the study that the trial sets right, as models of the
/// repository run through the whole path: a run of the first, with the
/// default, is the run with the trial.
#[test]
fn the_default_run_makes_the_trial() {
    let (_, components, init) = bad_starts().remove(0);
    let m = model(&components, init, "trapezoidal", 5e-5, 100, 1);
    assert_eq!(run_model(&m).stats.start_trial, Some(true));
}

/// 10 V into 1 ohm and 10 nH from rest: 10 A after 10 ns, 19.9 and 0.1 A in
/// turn under the trapezoidal rule at 10 us.
fn fast_branch() -> Vec<Value> {
    vec![
        v("VF", "f", "gnd", dc(10.0)),
        r("RF", "f", "g", 1.0),
        l("LF", "g", "gnd", 1e-8),
    ]
}

/// 10 kV that carries 3000 A from the start: at 5 % of these voltages and
/// currents the whole of `fast_branch` is rounding.
fn large_circuit() -> Vec<Value> {
    let mut k = vec![
        v("VB", "p", "gnd", dc(1e4)),
        r("RB", "p", "q", 1e4 / 3000.0),
        l("LB", "q", "gnd", 1e-2),
    ];
    k[2]["initial_current_a"] = json!(3000.0);
    k
}

/// A capacitor across a sine voltage, whose current half steps would leave
/// alternating (h/4 times its derivative), and a line that it feeds.
fn line_circuit() -> Vec<Value> {
    vec![
        v("VL", "s", "gnd", sine(1e5, 0.0)),
        c("CL", "s", "gnd", 1e-6),
        json!({"type": "bergeron_line", "name": "LN", "nodes": [["s"], ["t"]], "length_km": 12.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.03]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        r("RL", "t", "gnd", 300.0),
        c("CT", "t", "gnd", 1e-7),
    ]
}

/// `run` with the switching steps of the parts or of the whole circuit, on
/// `threads` threads.
fn run_on(model: &Value, whole: bool, threads: usize) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    let mut sim = Simulator::from_model(&loaded.model)
        .expect("circuit builds")
        .with_whole_switching(whole);
    sim.set_threads(threads);
    run_sim(sim, loaded.model.simulation.time_step_s)
}

/// The columns of `alone` have the same bits in `together`.
fn assert_columns_kept(case: &str, together: &Run, alone: &Run) {
    assert_eq!(together.t, alone.t, "{case}");
    for (k, name) in alone.columns.iter().enumerate() {
        let at = together.columns.iter().position(|n| n == name).unwrap();
        for (i, (a, b)) in together.rows.iter().zip(&alone.rows).enumerate() {
            assert_eq!(
                a[at].to_bits(),
                b[k].to_bits(),
                "{case}: {name} at row {i}: {} for {}",
                a[at],
                b[k]
            );
        }
    }
}

/// A circuit that nothing connects to another is judged, and takes half
/// steps or not, as it does alone (#410): a large one beside it hid its
/// alternation, and it gave its half steps to the other. By parts and over
/// the whole circuit, on any number of threads.
#[test]
fn circuits_side_by_side_start_as_each_does_alone() {
    let circuits = [
        ("fast", fast_branch(), true),
        ("large", large_circuit(), false),
        ("line", line_circuit(), false),
    ];
    let of = |components: &[Value], switching: &str, partitioning: &str| {
        // (`model` reads the nodes of components without phases)
        let (lines, others): (Vec<Value>, Vec<Value>) =
            (components.iter().cloned()).partition(|k| k["type"] == "bergeron_line");
        let mut m = model(&others, None, "trapezoidal", 1e-5, 100, 1);
        for line in lines {
            let current = json!({"type": "branch_current", "component": line["name"]});
            m["outputs"].as_array_mut().unwrap().push(current);
            m["components"].as_array_mut().unwrap().push(line);
        }
        m["simulation"]["switching"] = switching.into();
        m["simulation"]["partitioning"] = partitioning.into();
        m
    };
    let mut all: Vec<Value> = Vec::new();
    for (_, k, _) in &circuits {
        all.extend(k.iter().cloned());
    }
    for switching in ["grid", "interpolated"] {
        for partitioning in ["auto", "every_line"] {
            let together = of(&all, switching, partitioning);
            for (name, components, taken) in &circuits {
                let alone = run(&of(components, switching, partitioning), true);
                assert_eq!(alone.stats.start_trial, Some(*taken), "{name}");
                for whole in [false, true] {
                    for threads in [1, 2, 4, 8] {
                        let case = format!(
                            "{name}, {switching}, {partitioning}, whole {whole}, {threads} threads"
                        );
                        let run = run_on(&together, whole, threads);
                        assert_eq!(run.stats.start_trial, Some(true), "{case}");
                        assert_columns_kept(&case, &run, &alone);
                    }
                }
            }
            // 10 A, up to the (2 L / (R h))^2 = 4e-6 that two half steps leave.
            let run = run(&together, true);
            let k = run.columns.iter().position(|n| n == "I(LF)").unwrap();
            for row in &run.rows[1..] {
                assert!((row[k] - 10.0).abs() < 1e-4, "{}", row[k]);
            }
        }
    }
}

/// A circuit whose operating points do not settle in the trial is not tried,
/// but a circuit beside it is.
#[test]
fn a_trial_that_does_not_settle_in_one_circuit_judges_the_other() {
    let text = include_str!("data/start_trial_unsettled.json");
    let mut unsettled: Value = serde_json::from_str(text).expect("valid JSON");
    // (without the capacitor beside the kinks)
    (unsettled["components"].as_array_mut().unwrap())
        .retain(|k| !["EC", "RC", "CC"].contains(&k["name"].as_str().unwrap()));
    (unsettled["outputs"].as_array_mut().unwrap()).retain(|o| o["node"] != "cc");
    assert_eq!(run(&unsettled, true).stats.start_trial, Some(false));
    let h = unsettled["simulation"]["time_step_s"].as_f64().unwrap();
    let mut beside = vec![
        v("VF", "beside_f", "gnd", dc(10.0)),
        r("RF", "beside_f", "beside_g", 1.0),
        l("LF", "beside_g", "gnd", 1e-3 * h),
    ];
    let mut m = unsettled.clone();
    let components = m["components"].as_array_mut().unwrap();
    components.append(&mut beside);
    m["outputs"] = json!([{"type": "branch_current", "component": "LF"}]);
    for switching in ["grid", "interpolated"] {
        m["simulation"]["switching"] = switching.into();
        for whole in [false, true] {
            let run = run_on(&m, whole, 1);
            assert_eq!(run.stats.start_trial, Some(true), "{switching}, {whole}");
            for row in &run.rows[1..] {
                assert!((row[0] - 10.0).abs() < 1e-4, "{switching}: {}", row[0]);
            }
        }
    }
}

/// The trial reads the currents of every component, whatever the model
/// records: a start that only the current of an inductor shows takes the half
/// steps, and a column has the same bits, with any choice of outputs.
#[test]
fn the_outputs_do_not_decide_the_start() {
    // 10 A into 1 ohm beside 10 nH, on 1 Mohm to 10 kV that carries 100 A:
    // the 10 V are small beside the 10 kV, and the current of the
    // inductor is no unknown.
    let mut components = vec![
        v("VB", "p", "gnd", dc(1e4)),
        r("RB", "p", "q", 100.0),
        l("LB", "q", "gnd", 1e-2),
        r("RM", "q", "a", 1e6),
        j("JF", "gnd", "a", dc(10.0)),
        r("RF", "a", "gnd", 1.0),
        l("LF", "a", "gnd", 1e-8),
    ];
    components[2]["initial_current_a"] = json!(100.0);
    let every = model(&components, None, "trapezoidal", 1e-5, 100, 1);
    let all = run(&every, true);
    assert_eq!(all.stats.start_trial, Some(true));
    for output in every["outputs"].as_array().unwrap() {
        let mut m = every.clone();
        m["outputs"] = json!([output]);
        let one = run(&m, true);
        assert_eq!(one.stats.start_trial, Some(true), "{output}");
        assert_columns_kept(&output.to_string(), &all, &one);
    }
}

/// A component that starts from zero state gives half steps to its own
/// circuit only; the others are tried.
#[test]
fn a_zero_state_start_leaves_the_circuit_beside_it_alone() {
    let steady = consistent_starts().pop().unwrap().1;
    let mut from_zero = vec![
        v("VZ", "z", "gnd", sine(10.0, 90.0)),
        r("RZ", "z", "y", 1.0),
        l("LZ", "y", "gnd", 1e-2),
    ];
    from_zero[2]["initialization"] = "zero_state".into();
    let init = Some("steady_state");
    let of = |k: &[Value]| model(k, init, "trapezoidal", 5e-5, 100, 1);
    let both = [steady.clone(), from_zero.clone()].concat();
    let alone = run(&of(&steady), true);
    assert_eq!(alone.stats.start_trial, Some(false));
    assert_eq!(run(&of(&from_zero), true).stats.start_trial, None);
    for whole in [false, true] {
        let together = run_on(&of(&both), whole, 1);
        assert_eq!(together.stats.start_trial, Some(false));
        assert_columns_kept(&format!("whole {whole}"), &together, &alone);
    }
}

/// Where the whole circuit takes the step after t = 0 together, a crossing in
/// that step is still placed within it: a diode beside `fast_branch` whose
/// current passes zero at 8 us.
#[test]
fn a_crossing_in_the_first_step_beside_a_damped_circuit_is_placed() {
    let crossing = 8e-6 * 50.0 * 360.0;
    let mut components = fast_branch();
    components.extend([
        v("VD", "d", "gnd", sine(1e4, 180.0 - crossing)),
        json!({"type": "diode", "name": "D1", "nodes": ["d", "k"]}),
        r("RD", "k", "gnd", 10.0),
    ]);
    let mut m = model(&components, None, "trapezoidal", 1e-5, 20, 1);
    m["simulation"]["switching"] = "interpolated".into();
    for whole in [false, true] {
        let run = run_on(&m, whole, 1);
        assert_eq!(run.stats.start_trial, Some(true));
        let at: Vec<f64> = run.stats.events.iter().map(|e| e.time_s).collect();
        // (it closes at t = 0)
        assert_eq!(at.len(), 2, "whole {whole}: {at:?}");
        assert!((at[1] - 8e-6).abs() < 1e-9, "whole {whole}: {at:?}");
        let k = run.columns.iter().position(|n| n == "I(LF)").unwrap();
        for row in &run.rows[1..] {
            assert!((row[k] - 10.0).abs() < 1e-3, "whole {whole}: {}", row[k]);
        }
    }
}

/// The first step in which a crossing lies is solved again, from t = 0: the
/// damped circuit has then taken its first half step already, and has to give
/// it back. With a fast branch behind the source of the diode, that circuit
/// takes the half steps itself and nothing is solved twice.
#[test]
fn a_first_step_solved_again_starts_from_the_states_of_t_0() {
    let h = 1e-5;
    let mut damped = [
        v("VA", "a", "gnd", dc(10.0)),
        r("RA", "a", "b", 1.0),
        c("CA", "b", "gnd", 3.0 * h),
        r("RA2", "b", "g", 0.5),
        l("LA", "g", "gnd", 1e-3 * h),
    ];
    damped[2]["initial_voltage_v"] = json!(1.0);
    let crossing = 8e-6 * 50.0 * 360.0;
    let diode = [
        v("VD", "d", "gnd", sine(1e4, 180.0 - crossing)),
        json!({"type": "diode", "name": "D1", "nodes": ["d", "k"]}),
        r("RD", "k", "gnd", 10.0),
    ];
    let of = |more: &[Value]| {
        let all: Vec<Value> = damped.iter().chain(&diode).chain(more).cloned().collect();
        let mut m = model(&all, None, "trapezoidal", h, 20, 1);
        m["simulation"]["switching"] = "interpolated".into();
        run_on(&m, true, 1)
    };
    // The same branch in both, so that the short parts after the diode has opened, whose
    // lengths follow from every state in the matrix, are the same: once with a source of its
    // own, once behind that of the diode.
    let branch = |from: &str| [r("RF", from, "e", 1.0), l("LF", "e", "gnd", 1e-3 * h)];
    let mut apart = vec![v("VF", "f", "gnd", sine(1e4, 180.0 - crossing))];
    apart.extend(branch("f"));
    let again = of(&apart);
    let once = of(&branch("d"));
    assert_eq!(again.stats.start_trial, Some(true));
    for name in ["V(b)", "V(g)", "I(LA)", "V(k)"] {
        let at = |run: &Run| run.columns.iter().position(|n| n == name).unwrap();
        let (i, k) = (at(&again), at(&once));
        for (a, b) in again.rows.iter().zip(&once.rows) {
            assert!((a[i] - b[k]).abs() < 1e-6, "{name}: {} for {}", a[i], b[k]);
        }
    }
}

/// What lies at the other end of a line does not hide an alternation either:
/// the two first steps end before a wave has crossed it. The two ends then
/// take the half steps together.
#[test]
fn a_large_circuit_behind_a_line_does_not_hide_an_alternation() {
    let mut components = large_circuit();
    components.extend(fast_branch());
    components.extend([r("RT", "f", "e", 300.0), c("CT", "e", "gnd", 1e-7)]);
    let mut m = model(&components, None, "trapezoidal", 1e-5, 100, 1);
    let line = json!({"type": "bergeron_line", "name": "LN", "nodes": [["q"], ["e"]],
        "length_km": 12.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.03]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}});
    m["components"].as_array_mut().unwrap().push(line);
    for partitioning in ["off", "auto", "every_line"] {
        m["simulation"]["partitioning"] = partitioning.into();
        for whole in [false, true] {
            let run = run_on(&m, whole, 2);
            let case = format!("{partitioning}, whole {whole}");
            assert_eq!(run.stats.start_trial, Some(true), "{case}");
            let k = run.columns.iter().position(|n| n == "I(LF)").unwrap();
            for row in &run.rows[1..] {
                assert!((row[k] - 10.0).abs() < 1e-3, "{case}: {}", row[k]);
            }
        }
    }
}

/// The other end of a line from a circuit that the trial does not solve is
/// not judged: what the line brings from there is not the solution. The source
/// JD puts D on the flat part of its table in the first step, where the matrix
/// cannot be used unless S has closed, which it does within that step, but not
/// in the trial. The iteration ends there with V(d) at 1.5 V, where the circuit
/// keeps 0.5 V, and so with V(q) = 2 V - 2 V(d) at -1 V for 1 V. The wave comes
/// to p after one step: V(p) is -1, 0 and 1 V in the circuit, a change without
/// an alternation, but -1, 0 and -1 V in the trial.
#[test]
fn the_other_end_of_a_line_from_an_unsolved_circuit_is_not_judged() {
    let h = 1e-5;
    let components = [
        v("EP", "e", "gnd", dc(-2.0)),
        r("RP", "e", "p", 1000.0),
        v("EM", "m", "gnd", dc(2.0)),
        e("EQ", ["q", "m"], ["d", "gnd"], -2.0),
        json!({"type": "current_source", "name": "JD", "nodes": ["gnd", "c"], "waveform":
            {"type": "table", "times_s": [0.0, 0.5 * h, h], "values": [0.5, 0.5, 1.5]}}),
        r("RD", "c", "d", 1.0),
        json!({"type": "nonlinear_resistor", "name": "D", "nodes": ["d", "gnd"],
            "characteristic": {"type": "table", "voltage_v": [1.0, 2.0, 3.0],
                "current_a": [1.0, 1.0, 2.0], "symmetric": true}}),
        r("RH", "d", "gnd", 1e17),
        json!({"type": "switch", "name": "S", "nodes": ["d", "w"], "close_time_s": 0.4 * h,
            "on_resistance_ohm": 1e-3}),
        r("RS", "w", "gnd", 0.499),
    ];
    let mut m = model(&components, None, "trapezoidal", h, 10, 1);
    // One step long, 1000 ohm.
    m["components"].as_array_mut().unwrap().push(
        json!({"type": "bergeron_line", "name": "LN", "nodes": [["q"], ["p"]],
        "length_km": 10.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-9]]}}),
    );
    m["simulation"]["switching"] = json!("interpolated");
    for partitioning in ["off", "auto", "every_line"] {
        m["simulation"]["partitioning"] = partitioning.into();
        let with = run(&m, true);
        assert_eq!(with.stats.start_trial, Some(false), "{partitioning}");
        assert_same_run(partitioning, &with, &run(&m, false));
        let p = with.columns.iter().position(|n| n == "V(p)").unwrap();
        for (row, volts) in with.rows.iter().zip([-1.0, 0.0, 1.0, 1.0]) {
            assert!((row[p] - volts).abs() < 1e-9, "{partitioning}: {}", row[p]);
        }
    }
}
