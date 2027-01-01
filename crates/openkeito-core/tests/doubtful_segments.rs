//! Stages in which the search of a piecewise-linear element contradicts
//! itself close to a breakpoint while the others still move (#324).

mod common;

use common::run_model;
use serde_json::{json, Value};

/// Three kinks of 1 kS and 0.1 uS, with tables that end at +-10 kV, coupled
/// by loops of ideal transformers. At 34 us the search of the second one
/// contradicts itself on its 1 kS segment, 2.4 uV below the breakpoint and so
/// within 1e-6 of the end of its table, because the others moved. Taken for
/// rounding, that was -2.4 mA in place of -0.58 nA. The reference is the one
/// set of segments of the eight that agrees with its own solution, in
/// rational numbers.
#[test]
fn a_search_that_the_other_elements_contradict_is_not_taken_for_rounding() {
    let text = include_str!("data/doubtful_segments.json");
    let reference = [
        0.008106378293530607,
        -5.846141234610851e-10,
        0.8310514925543091,
    ];
    for solver in ["dense", "sparse"] {
        let mut m: Value = serde_json::from_str(text).unwrap();
        m["simulation"]["linear_solver"] = solver.into();
        let r = run_model(&m);
        let k = r.t.iter().position(|t| (t - 3.4e-5).abs() < 1e-12);
        let row = &r.rows[k.expect("a row at 34 us")];
        for (k, value) in reference.iter().enumerate() {
            let i = row[r.col(&format!("I(D{k})"))];
            assert!(
                (i - value).abs() <= 1e-9,
                "{solver}: I(D{k}) = {i} for {value}"
            );
        }
        // Every row lies on the characteristic.
        for row in &r.rows {
            for k in 0..3 {
                let (v, i) = (
                    row[r.col(&format!("V(n{k})"))],
                    row[r.col(&format!("I(D{k})"))],
                );
                let on = if v > 0.0 { 1e3 * v } else { 1e-7 * v };
                // 1e-12 of the end of the table, times 1 kS.
                assert!((i - on).abs() <= 1e-5, "{solver}: {i} A at {v} V");
            }
        }
    }
}

/// A circuit of `data/doubtful_cases.json` and its currents in the first row,
/// solved in rational numbers: the one current of every element that agrees
/// with its own characteristic, over all sets of segments.
fn case(name: &str) -> (Value, Vec<(String, f64)>) {
    let cases: Value = serde_json::from_str(include_str!("data/doubtful_cases.json")).unwrap();
    let row = cases[name]["first_row"].as_object().expect("a case");
    let row = row.iter().map(|(k, v)| (k.clone(), v.as_f64().unwrap()));
    (cases[name]["model"].clone(), row.collect())
}

/// Runs the case with both solvers. Every current of the first row must agree
/// with the reference to 1e-6 of the largest one.
fn first_row_agrees(name: &str) -> Vec<common::Run> {
    let (mut model, reference) = case(name);
    let top = reference.iter().fold(0.0_f64, |m, (_, i)| m.max(i.abs()));
    let mut runs = Vec::new();
    for solver in ["dense", "sparse"] {
        model["simulation"]["linear_solver"] = solver.into();
        let r = run_model(&model);
        for (column, value) in &reference {
            let i = r.rows[0][r.col(column)];
            assert!(
                (i - value).abs() <= 1e-6 * top,
                "{name}, {solver}: {column} = {i} for {value}"
            );
        }
        runs.push(r);
    }
    runs
}

/// Solutions exactly on breakpoints at -100 kV, where the rounding of a node
/// voltage (1.5e-11 V) exceeds the narrow bounds of a table that ends at 1 V.
/// With two elements on theirs one is in doubt while the other moves, for
/// ever: the search after the 50th solution must know of the doubt. In the
/// second circuit the last solution shows none, only those before it.
#[test]
fn doubts_that_go_from_one_element_to_another_settle() {
    for name in ["two_on_breakpoints", "doubt_moves_on", "rounding_late"] {
        first_row_agrees(name);
    }
}

/// Capacitances of some 10 mF that only resistances of some Mohm hold, at
/// t = 0+. The rounding of the nodal equations leaves segments in doubt. The
/// second solution decides, and the first attempt does not spend the 200
/// solutions of a common search before it.
#[test]
fn a_doubt_at_the_start_is_left_to_the_second_solution() {
    for r in first_row_agrees("start") {
        let n = r.stats.factorizations;
        assert!(n < 100, "{n} factorizations");
    }
}

/// The dc initialization. In the first circuit another element had moved, and
/// a segment in doubt that was accepted gave a wrong steady state, off by a
/// large part of the largest current. In the second a solution on a breakpoint
/// at a high potential must still be accepted, and the third stopped with
/// E206 when a segment in doubt opened the range alone. In the fourth only
/// large resistances hold the nodes, and the error of a solution that is not
/// refined exceeds the rounding of the potentials: it stopped too.
#[test]
fn the_dc_initialization_solves_a_doubtful_segment_again() {
    for name in [
        "dc_wrong_segment",
        "dc_on_breakpoint",
        "dc_former_stop",
        "dc_large_resistances",
    ] {
        for r in first_row_agrees(name) {
            // Each settles within the 50 solutions of the iteration. The path
            // that follows them (#358) would find the state too.
            let n = r.stats.factorizations;
            assert!(n < 50, "{name}: {n} factorizations");
        }
    }
}

/// The trial of the start of a trapezoidal run meets a segment in doubt. If it
/// stopped there, the run would start without half steps and stay 1.8 V off.
/// The reference is the other method, with an error of 0.012 V against steps
/// of a twentieth.
#[test]
fn a_doubt_in_the_trial_of_the_start_does_not_end_the_trial() {
    let (mut model, _) = case("trial");
    let r = run_model(&model);
    model["simulation"]["method"] = "2s-dirk".into();
    let reference = run_model(&model);
    for (k, (row, other)) in r.rows.iter().zip(&reference.rows).enumerate() {
        for (c, (v, w)) in row.iter().zip(other).enumerate() {
            if r.columns[c].starts_with("V(") {
                assert!(
                    (v - w).abs() <= 0.1,
                    "row {k}: {} = {v} for {w}",
                    r.columns[c]
                );
            }
        }
    }
}

/// Capacitances that change with the time beside a negative conductance. Two
/// steps of the trapezoidal rule without half steps, which the trial of the
/// start takes, lead to a stage that has no solution. The run takes the half
/// steps and has one in every stage; when the trial that stopped there
/// answered "no half steps", the run took the same two steps (no switching and
/// no breakpoint of a waveform lies in them) and stopped with E205. The
/// reference is the other method.
#[test]
fn a_trial_that_stops_at_a_doubt_leads_to_the_half_steps() {
    for (name, largest) in [("trial_stops", 1e-4), ("trial_stops_2", 2e-3)] {
        let (mut model, _) = case(name);
        let r = run_model(&model);
        assert_eq!(r.stats.start_trial, Some(true), "{name}");
        model["simulation"]["method"] = "2s-dirk".into();
        let reference = run_model(&model);
        assert_eq!(r.rows.len(), 61, "{name}");
        for (k, (row, other)) in r.rows.iter().zip(&reference.rows).enumerate() {
            for (c, (v, w)) in row.iter().zip(other).enumerate() {
                if r.columns[c].starts_with("V(") {
                    assert!(
                        (v - w).abs() <= largest,
                        "{name}, row {k}: {} = {v} for {w}",
                        r.columns[c]
                    );
                }
            }
        }
    }
}

/// The half steps that a doubt asks for go to the circuit with the doubt and to
/// no other (#410): both circuits run as each does alone. Half steps would leave
/// the current of the capacitor alternating.
#[test]
fn a_doubt_in_the_trial_gives_half_steps_to_its_own_circuit_alone() {
    let beside = [
        json!({"type": "voltage_source", "name": "EC", "nodes": ["c", "gnd"],
            "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}}),
        json!({"type": "capacitor", "name": "CC", "nodes": ["c", "gnd"], "capacitance_f": 1e-6}),
    ];
    let current = json!({"type": "branch_current", "component": "CC"});
    for name in ["trial_stops", "trial_stops_2"] {
        let (doubt, _) = case(name);
        let mut other = doubt.clone();
        other["components"] = json!(beside);
        other["controls"] = json!([]);
        other["outputs"] = json!([current]);
        let mut both = doubt.clone();
        let components = both["components"].as_array_mut().unwrap();
        components.extend(beside.iter().cloned());
        both["outputs"]
            .as_array_mut()
            .unwrap()
            .push(current.clone());
        let together = run_model(&both);
        let (doubt, other) = (run_model(&doubt), run_model(&other));
        assert_eq!(other.stats.start_trial, Some(false));
        assert_eq!(together.stats.start_trial, Some(true));
        assert_eq!(together.rows.len(), 61);
        for (row, (a, b)) in together.rows.iter().zip(doubt.rows.iter().zip(&other.rows)) {
            assert_eq!(row[..], [&a[..], &b[..]].concat(), "{name}");
        }
    }
}

/// Solutions near breakpoints at a high potential, with the common search but
/// without a doubt: then nothing may miss its segment by the rounding of the
/// potentials. Every current is that of the characteristic at the voltage of
/// the row, within the narrow bounds (1e-12 of the end of the table, times the
/// steepest slope). In the second circuit other stages have a doubt; it ends
/// with its stage.
#[test]
fn without_a_doubt_the_bounds_stay_narrow() {
    for (name, solver) in [
        ("no_doubt", "dense"),
        ("no_doubt", "sparse"),
        ("doubt_before", "dense"),
    ] {
        let (mut model, _) = case(name);
        model["simulation"]["linear_solver"] = solver.into();
        // The capacitors join p0 to p3, and little else holds them. The two change
        // nothing, but the steps then take no sum of the equations of the four,
        // which would spare them the common search.
        let ped = if name == "no_doubt" { "ped" } else { "gnd" };
        model["components"].as_array_mut().unwrap().extend([
            json!({"type": "resistor", "name": "Ztb", "nodes": ["p3", ped], "resistance_ohm": 1e6}),
            json!({"type": "vccs", "name": "Gtb", "control": ["p3", ped], "output": ["p3", ped],
                "transconductance_s": -1e-6}),
        ]);
        let r = run_model(&model);
        // The common search was at work.
        assert!(r.stats.max_operating_point_iterations > 50, "{solver}");
        for d in model["components"].as_array().unwrap() {
            if d["type"] != "nonlinear_resistor" {
                continue;
            }
            let table = |key: &str| -> Vec<f64> {
                let values = d["characteristic"][key].as_array().unwrap();
                values.iter().map(|v| v.as_f64().unwrap()).collect()
            };
            let (v, i) = (table("voltage_v"), table("current_a"));
            let slope = |k: usize| (i[k + 1] - i[k]) / (v[k + 1] - v[k]);
            let steepest = (0..v.len() - 1).map(slope).fold(0.0, f64::max);
            let end = v.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            let name = d["name"].as_str().unwrap();
            let current = r.col(&format!("I({name})"));
            for row in &r.rows {
                let at = |n: &Value| match n.as_str().unwrap() {
                    "gnd" => 0.0,
                    n => row[r.col(&format!("V({n})"))],
                };
                let x = at(&d["nodes"][0]) - at(&d["nodes"][1]);
                let k = (1..v.len() - 1).filter(|&k| x >= v[k]).count();
                let expected = i[k] + slope(k) * (x - v[k]);
                let slack = 1.01e-12 * end * steepest + 1e-12 * expected.abs();
                assert!(
                    (row[current] - expected).abs() <= slack,
                    "{solver}: I({name}) = {} for {expected}",
                    row[current]
                );
            }
        }
    }
}

/// The trial of the start searches the stage with a doubt and goes on to its
/// answer, here that the run needs no half steps. A trial that stopped at the
/// doubt would take them without need.
#[test]
fn a_trial_goes_on_after_a_doubt_that_the_search_settles() {
    let (model, _) = case("trial_answers");
    let r = run_model(&model);
    assert_eq!(r.stats.start_trial, Some(false));
}

/// Nodes that only 1e5 ohm and more and inductors hold, with the solution on a
/// breakpoint. The rounding of the equations moves such a node by more than
/// the rounding of its potential. In the first circuit the search at t = 0+
/// ends only with refined solutions; in the second a later stage ends only
/// with bounds that take in the rounding of the equations.
#[test]
fn nodes_that_only_large_resistances_hold_settle_on_a_breakpoint() {
    for name in ["start_large_resistances", "stage_large_resistances"] {
        for r in first_row_agrees(name) {
            assert_eq!(r.rows.len(), 21, "{name}");
        }
    }
}

/// Without a doubt and without an inductor the dc initialization solves each
/// set of segments once: nothing is refined, so the start keeps its bits.
#[test]
fn a_dc_initialization_without_a_doubt_is_not_refined() {
    let mut model = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-6, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
             "waveform": {"type": "dc", "value": 3.0}},
            {"type": "resistor", "name": "R", "nodes": ["e", "n"], "resistance_ohm": 1.0},
            {"type": "nonlinear_resistor", "name": "D", "nodes": ["n", "gnd"],
             "characteristic": {"type": "table", "voltage_v": [0.0, 1.0, 2.0],
                                "current_a": [0.0, 1.0, 5.0]}}],
        "outputs": [{"type": "node_voltage", "node": "n"}]});
    let kinked = run_model(&model);
    // 3 - v = 1 + 4 (v - 1).
    assert!((kinked.rows[0][kinked.col("V(n)")] - 1.2).abs() < 1e-12);
    // The same without the move to the second segment, which costs one
    // solution of the initialization.
    model["components"][2]["characteristic"]["current_a"] = json!([0.0, 1.0, 2.0]);
    let straight = run_model(&model);
    assert_eq!(kinked.stats.solves, straight.stats.solves + 1);
}
