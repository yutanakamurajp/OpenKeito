//! W224 (#27): a factorization whose examination for a unique solution
//! cannot decide (`crate::unique`) completes the run with one warning, in
//! every phase that examines: the steps, the second solution at t = 0+, the
//! dc and the phasor solution of the steady state, and the frequency scan.
//!
//! The circuits have a matrix that step 3 settles in two iterations (unique)
//! but not in one, and the tests let it make one (`unique::with_budget`): the
//! run then keeps the solution it has, to the last bit, and says so.

use serde_json::{json, Value};

use super::*;
use crate::unique;

/// The radius of the cells below, in `unique::LIMIT`.
const RADIUS: f64 = 0.9;

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

/// A current `amperes` from `from` to `to`: dc, or a sine of 50 Hz.
fn source(name: &str, from: &str, to: &str, amperes: f64, sine: bool) -> Value {
    let waveform = if sine {
        json!({"type": "sine", "amplitude": amperes, "frequency_hz": 50.0, "phase_deg": 30.0})
    } else {
        json!({"type": "dc", "value": amperes})
    };
    json!({"type": "current_source", "name": name, "nodes": [from, to], "waveform": waveform})
}

fn vccs(name: &str, control: &str, into: &str, siemens: f64) -> Value {
    json!({"type": "vccs", "name": name, "control": [control, "gnd"], "output": ["gnd", into],
        "transconductance_s": siemens})
}

/// A node with 1 S to gnd, a vccs that takes 1 S of it back (their sum is
/// zero to the last bit) and a conductance of `d`: |A^-1| E of this entry
/// alone has the radius (2 + d) / d.
fn cell(node: &str, radius: f64) -> Vec<Value> {
    let d = 2.0 / (radius - 1.0);
    vec![
        resistor(&format!("R{node}"), node, "gnd", 1.0),
        vccs(&format!("G{node}"), node, node, 1.0),
        resistor(&format!("D{node}"), node, "gnd", 1.0 / d),
    ]
}

/// Two cells of the same radius, the first reading the voltage of the second
/// through 1 S: |A^-1| E is a Jordan block, whose largest ratio is far above
/// the radius in the first iteration and below it from the second on (the
/// squared vector). With one iteration the examination cannot say that the
/// solution is unique, with two it can.
fn defective(first: &str, second: &str) -> Vec<Value> {
    let mut c = cell(first, RADIUS * unique::LIMIT);
    c.extend(cell(second, RADIUS * unique::LIMIT));
    c.push(vccs(&format!("K{first}"), second, first, 1.0));
    c
}

fn model(components: Vec<Value>, nodes: &[&str], simulation: Value) -> Value {
    let mut s = json!({"time_step_s": 1e-4, "end_time_s": 1e-3, "method": "trapezoidal"});
    for (k, v) in simulation.as_object().unwrap() {
        s[k] = v.clone();
    }
    let outputs: Vec<Value> = nodes
        .iter()
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    json!({"format": "openkeito-model", "version": "0.21", "simulation": s,
        "components": components, "outputs": outputs})
}

/// The rows (as bits) and the statistics of a run on `threads` threads
/// (`None`: as the model says) with `budget` iterations of step 3 where it is
/// given.
fn run_with(
    model: &Value,
    budget: Option<usize>,
    threads: Option<usize>,
) -> (Vec<Vec<u64>>, RunStats) {
    let loaded = openkeito_model::load_str(&model.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
    let mut sim = Simulator::from_model(&loaded.model).unwrap();
    if let Some(n) = threads {
        sim.use_threads(n);
    }
    let go = || {
        let mut rows = Vec::new();
        let stats = sim
            .run(|_, row| {
                rows.push(row.iter().map(|v| v.to_bits()).collect());
                Ok(())
            })
            .map_err(|e| e.to_diagnostic());
        (rows, stats)
    };
    let (rows, stats) = match budget {
        Some(b) => unique::with_budget(b, go),
        None => go(),
    };
    (rows, stats.unwrap_or_else(|d| panic!("{d:?}")))
}

fn run(model: &Value, budget: Option<usize>) -> (Vec<Vec<u64>>, RunStats) {
    run_with(model, budget, None)
}

fn w224(stats: &RunStats) -> Vec<&Diagnostic> {
    stats.warnings.iter().filter(|w| w.code == "W224").collect()
}

/// The time that a W224 of a run names first.
fn time_of(w: &Diagnostic) -> f64 {
    let after = w.message.split("t = ").nth(1).expect("a time");
    after.split(" s").next().unwrap().parse().expect("a number")
}

/// Runs `model` as it is and with one iteration of step 3: the first is
/// without W224, the second has `expected` of them, and the rows are the same
/// to the last bit. Returns the warnings of the second.
fn undecided(model: &Value, expected: usize) -> Vec<Diagnostic> {
    let (rows, stats) = run(model, None);
    assert!(w224(&stats).is_empty(), "{:?}", w224(&stats));
    let (kept, stats) = run(model, Some(1));
    assert_eq!(rows.len(), 11);
    assert!(rows == kept, "{rows:?} {kept:?}");
    let found: Vec<Diagnostic> = w224(&stats).into_iter().cloned().collect();
    assert_eq!(found.len(), expected, "{found:?}");
    for w in &found {
        assert!(
            w.message
                .contains("could not be shown unique to working precision"),
            "{}",
            w.message
        );
        assert!(w.message.contains("limit 5.6e14"), "{}", w.message);
        assert!(w.message.ends_with("the solution is kept"), "{}", w.message);
    }
    found
}

#[test]
fn the_steps_that_step_3_cannot_decide_complete_with_one_w224() {
    // A closed switch joins the cells to gnd until 0.5 ms: their matrix is
    // well conditioned, then it is the one of `defective`.
    for solver in ["dense", "sparse"] {
        let mut c = defective("a", "b");
        for n in ["a", "b"] {
            c.push(
                json!({"type": "switch", "name": format!("S{n}"), "nodes": [n, "gnd"],
                "initially_closed": true, "open_time_s": 5e-4, "on_resistance_ohm": 1e-3,
                "off_resistance_ohm": 1e20}),
            );
        }
        c.push(source("J", "b", "a", 1e-12, false));
        let m = model(
            c,
            &["a", "b"],
            json!({"linear_solver": solver, "initialization": "none"}),
        );
        let found = undecided(&m, 1);
        assert_eq!(found[0].path, "simulation");
        assert!(
            found[0].message.contains("around V(a)"),
            "{}",
            found[0].message
        );
        assert!(time_of(&found[0]) >= 5e-4 - 1e-12, "{}", found[0].message);
    }
}

#[test]
fn the_second_solution_at_t_0_plus_completes_with_the_same_w224() {
    // The matrix is the same at every step: the second solution at t = 0+
    // and the first regular step are the two factorizations that the run
    // makes, and the first is at t = 0.
    for solver in ["dense", "sparse"] {
        let mut c = defective("a", "b");
        c.push(source("J", "b", "a", 1e-12, false));
        let m = model(
            c,
            &["a", "b"],
            json!({"linear_solver": solver, "initialization": "none"}),
        );
        let found = undecided(&m, 1);
        assert_eq!(found[0].path, "simulation");
        assert!(
            found[0]
                .message
                .starts_with("the solutions of 2 factorizations (the first at t = 0e0 s)"),
            "{}",
            found[0].message
        );
        assert!(
            found[0].message.contains("around V(a)"),
            "{}",
            found[0].message
        );
    }
}

/// The W224 of a run whose path is `simulation.initialization` (the steady
/// state) and the one of the steps and of t = 0+, after the run with one
/// iteration of step 3 kept the rows of the run with all of them.
fn steady_state(sine: bool, solution: &str) {
    for solver in ["dense", "sparse"] {
        let mut c = defective("a", "b");
        c.push(source("J", "b", "a", 1e-12, sine));
        let m = model(
            c,
            &["a", "b"],
            json!({"linear_solver": solver, "initialization": "steady_state"}),
        );
        let found = undecided(&m, 2);
        let (start, run) = (&found[0], &found[1]);
        assert_eq!(start.path, "simulation.initialization");
        assert!(
            start
                .message
                .starts_with(&format!("{solution} could not be shown unique")),
            "{}",
            start.message
        );
        assert!(start.message.contains("around V(a)"), "{}", start.message);
        assert_eq!(run.path, "simulation");
    }
}

#[test]
fn the_dc_solution_of_the_steady_state_completes_with_one_w224() {
    steady_state(false, "the dc solution of the steady state");
}

#[test]
fn the_phasor_solution_of_the_steady_state_completes_with_one_w224() {
    steady_state(true, "the steady-state (phasor) solution at 50 Hz");
}

/// A row of a frequency scan: the bits of the frequency and of the values.
type ScanRow = (u64, Vec<Option<u64>>);

/// The rows of a frequency scan of `model` with `budget` iterations of step 3
/// where given (the bits of the values, `None` where a row has none), and its
/// W224.
fn scan(model: &Value, budget: Option<usize>) -> (Vec<ScanRow>, Vec<Diagnostic>) {
    let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
    let scanner = crate::FrequencyScanner::from_model(&loaded.model).expect("the scan builds");
    let go = || {
        let mut rows = Vec::new();
        let stats = scanner
            .run(|f, row| {
                rows.push((
                    f.to_bits(),
                    row.iter().map(|v| v.map(f64::to_bits)).collect(),
                ));
                Ok(())
            })
            .unwrap();
        (rows, stats)
    };
    let (rows, stats) = match budget {
        Some(b) => unique::with_budget(b, go),
        None => go(),
    };
    let found = stats
        .warnings
        .into_iter()
        .filter(|w| w.code == "W224")
        .collect();
    (rows, found)
}

#[test]
fn a_frequency_scan_keeps_its_rows_and_completes_with_one_w224() {
    for solver in ["dense", "sparse"] {
        let mut m = model(
            defective("a", "b"),
            &["a", "b"],
            json!({"linear_solver": solver}),
        );
        m["frequency_scan"] = json!({"frequencies_hz": [50.0, 60.0, 70.0], "nodes": ["a"]});
        let (rows, found) = scan(&m, None);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|(_, row)| row.iter().all(Option::is_some)));
        let (kept, found) = scan(&m, Some(1));
        assert!(rows == kept, "the rows are kept, not emptied as with W193");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "frequency_scan");
        assert!(
            found[0].message.starts_with(
                "the network equations at 3 frequencies (50, 60, 70 Hz) could not be shown unique"
            ),
            "{}",
            found[0].message
        );
        assert!(
            found[0].message.contains("around V(a)"),
            "{}",
            found[0].message
        );
    }
}

/// Cells in each of two parts, which a line divides: the first W224 does not
/// depend on the threads that solved the parts. With `switched`, a switch
/// across every cell is closed until 0.1 ms: the matrix is well conditioned
/// before, and undecided from the step at 0.1 ms on, in the parts one by one
/// (on the threads of the pool).
fn two_parts(switched: bool) -> Value {
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let mut c = vec![
        json!({"type": "bergeron_line", "name": "L1", "buses": ["p1", "p2"],
        "length_km": 10.0, "per_km": per_km}),
    ];
    for p in ["p1", "p2"] {
        c.push(
            json!({"type": "coupled_rl", "name": format!("LD{p}"), "buses": [p, "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": 400.0, "l1_h": 0.4,
                "r0_ohm": 400.0, "l0_h": 0.4}}),
        );
    }
    for k in ["1", "2"] {
        c.extend(defective(&format!("a{k}"), &format!("b{k}")));
        c.push(source(
            &format!("J{k}"),
            &format!("b{k}"),
            &format!("a{k}"),
            1e-12,
            false,
        ));
        if switched {
            for n in [format!("a{k}"), format!("b{k}")] {
                c.push(
                    json!({"type": "switch", "name": format!("S{n}"), "nodes": [n, "gnd"],
                    "initially_closed": true, "open_time_s": 1e-4, "on_resistance_ohm": 1e-3,
                    "off_resistance_ohm": 1e20}),
                );
            }
        }
    }
    model(
        c,
        &["a1", "a2"],
        json!({"time_step_s": 2e-5, "end_time_s": 2e-4, "partitioning": "every_line",
            "initialization": "none"}),
    )
}

#[test]
fn the_first_w224_of_the_parts_does_not_depend_on_the_threads() {
    let m = two_parts(false);
    let (rows, stats) = run_with(&m, None, Some(1));
    assert!(stats.parts >= 2, "{} parts", stats.parts);
    assert!(w224(&stats).is_empty());
    let (kept, base) = run_with(&m, Some(1), Some(1));
    assert!(rows == kept);
    let base = w224(&base).into_iter().cloned().collect::<Vec<_>>();
    assert_eq!(base.len(), 1, "{base:?}");
    // Both parts are undecided at every factorization.
    assert!(
        base[0]
            .message
            .starts_with("the solutions of 4 factorizations (the first at t = 0e0 s)"),
        "{}",
        base[0].message
    );
    for threads in [2, 3, 4] {
        let (again, stats) = run_with(&m, Some(1), Some(threads));
        assert!(rows == again, "{threads} threads");
        let found: Vec<Diagnostic> = w224(&stats).into_iter().cloned().collect();
        assert!(found == base, "{threads} threads: {found:?}");
    }
}

#[test]
fn the_w224_of_factorizations_on_the_pool_threads_does_not_depend_on_the_threads() {
    // The switches open at 0.1 ms, so that the undecided factorizations of
    // the two parts are those of the steps, which the pool solves: one of
    // each part. The first is the one of the lower part (V(a1)), whatever
    // the threads and the order in which they merge.
    let m = two_parts(true);
    let (rows, stats) = run_with(&m, None, Some(1));
    assert!(stats.parts >= 2, "{} parts", stats.parts);
    assert!(w224(&stats).is_empty());
    for threads in [1, 2, 3, 4] {
        let (kept, stats) = run_with(&m, Some(1), Some(threads));
        assert!(rows == kept, "{threads} threads");
        let found = w224(&stats);
        assert_eq!(found.len(), 1, "{threads} threads: {found:?}");
        assert!(
            found[0]
                .message
                .starts_with("the solutions of 2 factorizations (the first at t = 1e-4 s)"),
            "{threads} threads: {}",
            found[0].message
        );
        assert!(
            found[0].message.contains("around V(a1)"),
            "{threads} threads: {}",
            found[0].message
        );
    }
}

fn capacitor(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

/// Cells in the first part, and in the second part nodes whose vccs cancels
/// the conductances and C / eps of a capacitor at the default interval of
/// t = 0+ (`eps_of`: 1 times it) and at ten times it (the first widened
/// interval): both matrices of the second part are singular there, and the
/// run is solved over the interval widened to a hundred times (W222).
fn widened() -> Value {
    let h: f64 = 2e-5;
    let eps = 1e-6 * h;
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let mut c = defective("a", "b");
    c.push(source("J", "b", "a", 1e-12, false));
    c.push(
        json!({"type": "bergeron_line", "name": "L1", "buses": ["p1", "p2"],
        "length_km": 10.0, "per_km": per_km}),
    );
    for p in ["p1", "p2"] {
        c.push(
            json!({"type": "coupled_rl", "name": format!("LD{p}"), "buses": [p, "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": 400.0, "l1_h": 0.4,
                "r0_ohm": 400.0, "l0_h": 0.4}}),
        );
    }
    for (n, scale) in [("n", 1.0), ("m", 10.0)] {
        let farads = 1.3e-11;
        c.extend([
            resistor(&format!("Ra{n}"), n, "gnd", 10.0),
            resistor(&format!("Rb{n}"), n, "gnd", 5.0),
            capacitor(&format!("C{n}"), n, "gnd", farads),
            vccs(&format!("G{n}"), n, n, 0.1 + 0.2 + farads / (scale * eps)),
            source(&format!("I{n}"), "gnd", n, 1.0, false),
        ]);
    }
    model(
        c,
        &["a", "n", "m"],
        json!({"time_step_s": 2e-5, "end_time_s": 2e-4, "partitioning": "every_line",
            "initialization": "none"}),
    )
}

#[test]
fn only_the_factorizations_of_the_taken_interval_at_t_0_plus_are_counted() {
    // The cells of the first part are undecided in every factorization that
    // is examined and kept: the regular matrix that `solve_initial` checks,
    // the second solution over the interval that was taken (100 times the
    // default) and the regular matrix of the steps. The second solution of
    // the first part over the default interval and over ten times it was
    // made too, and dropped with the second part, whose matrix is singular
    // there: it does not count.
    for solver in ["dense", "sparse"] {
        let mut m = widened();
        m["simulation"]["linear_solver"] = json!(solver);
        let (rows, stats) = run(&m, None);
        assert!(w224(&stats).is_empty(), "{solver}");
        let (kept, stats) = run(&m, Some(1));
        assert!(rows == kept, "{solver}");
        assert!(
            stats
                .warnings
                .iter()
                .any(|w| w.code == "W222" && w.message.contains("(100x the default")),
            "{solver}"
        );
        let found = w224(&stats);
        assert_eq!(found.len(), 1, "{solver}: {found:?}");
        assert!(
            found[0]
                .message
                .starts_with("the solutions of 3 factorizations (the first at t = 0e0 s)"),
            "{solver}: {}",
            found[0].message
        );
    }
}
