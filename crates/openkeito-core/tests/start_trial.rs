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

/// The starts of the study that the trial sets right, as models of the
/// repository run through the whole path: a run of the first, with the
/// default, is the run with the trial.
#[test]
fn the_default_run_makes_the_trial() {
    let (_, components, init) = bad_starts().remove(0);
    let m = model(&components, init, "trapezoidal", 5e-5, 100, 1);
    assert_eq!(run_model(&m).stats.start_trial, Some(true));
}
