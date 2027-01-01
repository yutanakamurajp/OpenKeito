//! A circuit divided at its travelling-wave lines (`simulation.partitioning`)
//! and solved by several threads (`simulation.threads`).
//!
//! What is checked, and against what:
//!
//! - Sequential and parallel runs of a divided circuit agree to the last
//!   bit: rows, events and counts. The parts of a step share nothing that
//!   one of them writes, so there is nothing for the order to change. This
//!   holds with the parts taking their own switching actions (the default,
//!   issue #51) and with the steps with actions solved over the whole
//!   circuit (`Simulator::with_whole_switching`). With the parts on their
//!   own, solving the parts of a step in the reverse or a shuffled order
//!   (`Simulator::with_part_order`) changes nothing either: this checks,
//!   without relying on the threads to meet in a rare order, that a part
//!   reads nothing another part writes in the step.
//! - Solved over the whole circuit at actions, divided and undivided runs
//!   agree to rounding. The equations are the same; the matrix of the
//!   undivided run is block diagonal with the matrices of the parts as
//!   blocks, and only the order of the eliminations and of the sums
//!   differs. The bound is the one of `RunStats`: the condition estimate
//!   times the machine epsilon, relative to the largest values, per
//!   solution. The tests allow that bound for the whole run (the
//!   differences found are 1e-14 to 1e-12 of the largest value, far below
//!   it), and more only where diodes decide on the solution.
//! - With the parts taking their own actions, a part without an action
//!   takes a regular step where the undivided run takes the stages after an
//!   action, or splits it at the instant of another part: the runs then
//!   differ by an error of the method of the order of a step, recorded per
//!   test, and not by more than that against a solution at smaller steps.
//! - A switching action factorizes the matrix of its part only.

mod common;

use common::metamorphic::fingerprint;
use common::{run_sim, Run};
use openkeito_core::{SimError, Simulator};
use serde_json::{json, Value};

const PER_KM: &str = r#"{"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
    "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}"#;

fn per_km() -> Value {
    serde_json::from_str(PER_KM).unwrap()
}

/// A ring of `n` buses at 66 kV joined by 10 km Bergeron lines (travel
/// times 33.8 and 45.8 us), a load on every bus and a source behind a
/// transformer on every fourth bus. A three-phase fault on bus n/2 starts at
/// 2 ms and is cleared at the current zeros after 6 ms.
fn ring(n: usize, method: &str, fault: bool) -> Value {
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let mut c = Vec::new();
    for k in 0..n {
        let next = (k + 1) % n;
        c.push(json!({"type": "bergeron_line", "name": format!("L{k}"),
            "buses": [format!("b{k}"), format!("b{next}")], "length_km": 10.0, "per_km": per_km()}));
        let (p, q, v) = (10e6, 3e6, 66e3);
        let s2 = p * p + q * q;
        let (r, x) = (v * v * p / s2, v * v * q / s2);
        c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [format!("b{k}"), "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / w, "r0_ohm": r, "l0_h": x / w}}));
        if k % 4 == 0 {
            c.push(json!({"type": "three_phase_source", "name": format!("G{k}"), "bus": format!("g{k}"),
                "line_voltage_rms_v": 11e3, "frequency_hz": 50.0,
                "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": 0.1 / w, "r0_ohm": 0.01, "l0_h": 0.1 / w}}));
            c.push(
                json!({"type": "three_phase_transformer", "name": format!("T{k}"),
                "buses": [format!("b{k}"), format!("g{k}")],
                "vector_group": "YNd11", "rated_voltage_kv": [66.0, 11.0], "rated_power_mva": 100.0,
                "rated_frequency_hz": 50.0, "impedance_percent": 12.0, "resistance_percent": 0.3,
                "no_load_current_percent": 0.2, "no_load_loss_kw": 50.0}),
            );
        }
    }
    let faulted = n / 2;
    if fault {
        c.push(json!({"type": "fault", "name": "F1", "bus": format!("b{faulted}"), "phases": ["a", "b", "c"],
            "ground": true, "start_time_s": 2e-3, "clear_time_s": 6e-3}));
    }
    json!({
        "format": "openkeito-model", "version": "0.5",
        "simulation": {"time_step_s": 10e-6, "end_time_s": 0.02, "method": method,
                       "initialization": "steady_state"},
        "components": c,
        "outputs": [{"type": "bus_voltage", "bus": format!("b{faulted}")},
                    {"type": "bus_voltage", "bus": "b1"},
                    {"type": "branch_current", "component": "L0"},
                    {"type": "branch_voltage", "component": "L1"},
                    {"type": "branch_current", "component": "LD2"},
                    {"type": "branch_current", "component": "T0"}],
    })
}

/// A source feeds a three-phase diode bridge with a smoothed load through a
/// 20 km Bergeron line, and beyond the bridge a second line with a load on
/// which a switch closes: three parts, with diodes in the middle one.
fn rectifier(switching: &str) -> Value {
    let mut c = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": 6600.0,
            "frequency_hz": 50.0,
            "impedance": {"type": "sequence", "r1_ohm": 0.05, "l1_h": 1e-3, "r0_ohm": 0.1, "l0_h": 3e-3}}),
        json!({"type": "bergeron_line", "name": "LINE1", "buses": ["b1", "b2"], "length_km": 20.0, "per_km": per_km()}),
        json!({"type": "coupled_rl", "name": "LD2", "buses": ["b2", "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": 200.0, "l1_h": 0.1, "r0_ohm": 200.0, "l0_h": 0.1}}),
        json!({"type": "capacitor", "name": "CD", "nodes": ["p", "n"], "capacitance_f": 2e-3}),
        json!({"type": "resistor", "name": "RD", "nodes": ["p", "n"], "resistance_ohm": 50.0}),
        json!({"type": "resistor", "name": "RN", "nodes": ["n", "gnd"], "resistance_ohm": 1e4}),
        json!({"type": "bergeron_line", "name": "LINE2", "buses": ["b2", "b3"], "length_km": 20.0, "per_km": per_km()}),
        json!({"type": "coupled_rl", "name": "LD3", "buses": ["b3", "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": 100.0, "l1_h": 0.05, "r0_ohm": 100.0, "l0_h": 0.05}}),
        json!({"type": "switch", "name": "S3", "nodes": ["b3.a", "s"], "close_time_s": 7.503e-3}),
        json!({"type": "resistor", "name": "RS", "nodes": ["s", "gnd"], "resistance_ohm": 20.0}),
    ];
    for ph in ["a", "b", "c"] {
        // A commutation inductance in front of every leg of the bridge.
        c.push(json!({"type": "inductor", "name": format!("LC{ph}"), "nodes": [format!("b2.{ph}"), format!("r.{ph}")],
            "inductance_h": 2e-3}));
        c.push(
            json!({"type": "diode", "name": format!("DP{ph}"), "nodes": [format!("r.{ph}"), "p"]}),
        );
        c.push(
            json!({"type": "diode", "name": format!("DN{ph}"), "nodes": ["n", format!("r.{ph}")]}),
        );
    }
    json!({
        "format": "openkeito-model", "version": "0.5",
        "simulation": {"time_step_s": 20e-6, "end_time_s": 0.03, "switching": switching},
        "components": c,
        "outputs": [{"type": "bus_voltage", "bus": "b2"}, {"type": "bus_voltage", "bus": "b3"},
                    {"type": "branch_voltage", "component": "RD"},
                    {"type": "branch_current", "component": "DPa"},
                    {"type": "branch_current", "component": "LINE2"},
                    {"type": "branch_current", "component": "S3"}],
    })
}

/// The machine of `examples/synchronous_machine.json` (stage iteration of
/// its speed terms) behind a 100 km Bergeron line to the infinite bus, with
/// a surge arrester (a nonlinear resistor, whose segments change the
/// matrix) at the far end and the fault at the machine: two parts, each
/// with elements that iterate.
fn machine_and_arrester() -> Value {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(dir.join("synchronous_machine.json")).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    let components = m["components"].as_array_mut().unwrap();
    components.retain(|c| c["name"] != "LINE1" && c["name"] != "LINE2");
    components.push(
        json!({"type": "bergeron_line", "name": "LINE1", "buses": ["b1", "far"],
        "length_km": 100.0, "per_km": per_km()}),
    );
    components.push(json!({"type": "coupled_rl", "name": "TIE", "buses": ["far", "inf"],
        "impedance": {"type": "sequence", "r1_ohm": 0.02, "l1_h": 0.0013263, "r0_ohm": 0.06, "l0_h": 0.0039789}}));
    for ph in ["a", "b", "c"] {
        // Conducts from about 0.6 of 30 kV on: the peaks of the 24 kV
        // system lie on its curved part.
        components.push(json!({"type": "nonlinear_resistor", "name": format!("MOV{ph}"),
            "nodes": [format!("far.{ph}"), "gnd"],
            "characteristic": {"type": "power_law", "reference_voltage_v": 30e3, "max_current_a": 40e3,
                "segments": [{"coefficient_a": 0.01, "exponent": 12.0, "from_voltage_pu": 0.6},
                             {"coefficient_a": 0.0017985878990921362, "exponent": 30.0, "from_voltage_pu": 1.1}]}}));
    }
    m["simulation"]["end_time_s"] = 0.3.into();
    m["simulation"]["output_interval_steps"] = 1.into();
    m["outputs"].as_array_mut().unwrap().extend([
        json!({"type": "bus_voltage", "bus": "far"}),
        json!({"type": "branch_current", "component": "MOVa"}),
    ]);
    m
}

/// `examples/converter.json` (a grid-following converter: 38 control
/// blocks and controlled sources that follow their signals) with a
/// synchronous machine behind a 100 km Bergeron line on its bus: the
/// converter with the grid in one part, the machine in the other. A fault
/// at the machine and the step of the power command of the example.
fn machine_and_converter() -> Value {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
    };
    let mut m = read("converter.json");
    let mut machine = read("synchronous_machine.json")["components"][0].clone();
    assert_eq!(machine["type"], "synchronous_machine");
    machine["name"] = "SM1".into();
    machine["bus"] = "m1".into();
    machine["rated_power_mva"] = 2.0.into();
    machine["rated_voltage_kv"] = 6.6.into();
    machine["frequency_hz"] = 50.0.into();
    let components = m["components"].as_array_mut().unwrap();
    components.push(machine);
    components.push(
        json!({"type": "bergeron_line", "name": "LINE1", "buses": ["b1", "m1"],
        "length_km": 100.0, "per_km": per_km()}),
    );
    components.push(
        json!({"type": "three_phase_load", "name": "LDM", "bus": "m1", "rated_voltage_kv": 6.6,
        "rated_frequency_hz": 50.0, "active_power_mw": 0.5, "reactive_power_mvar": 0.1}),
    );
    components.push(
        json!({"type": "fault", "name": "F1", "bus": "m1", "phases": ["a", "b", "c"],
        "ground": true, "fault_resistance_ohm": 1.0, "ground_resistance_ohm": 1.0,
        "start_time_s": 0.15, "clear_time_s": 0.2}),
    );
    m["simulation"]["end_time_s"] = 0.3.into();
    m["outputs"].as_array_mut().unwrap().extend([
        json!({"type": "bus_voltage", "bus": "m1"}),
        json!({"type": "branch_current", "component": "SM1"}),
        json!({"type": "branch_current", "component": "LINE1"}),
    ]);
    m
}

fn simulator(model: &Value, partitioning: Option<&str>) -> Simulator {
    let mut model = model.clone();
    if let Some(p) = partitioning {
        model["simulation"]["partitioning"] = p.into();
    }
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    match Simulator::from_model(&loaded.model) {
        Ok(sim) => sim,
        Err(diagnostics) => panic!("{diagnostics:?}"),
    }
}

/// Runs `model` not divided ("off") or divided ("every_line", "auto") on exactly
/// `threads` threads (fewer when the parts are fewer).
fn run(model: &Value, partitioning: &str, threads: usize) -> Run {
    run_in_order(model, partitioning, threads, 0)
}

/// `run` with the parts of a step solved in another order
/// (`Simulator::with_part_order`: 1 the reverse, more a shuffle).
fn run_in_order(model: &Value, partitioning: &str, threads: usize, order: u64) -> Run {
    let mut sim = simulator(model, Some(partitioning)).with_part_order(order);
    sim.use_threads(threads);
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    run_sim(sim, h)
}

/// `run` with the steps with switching actions solved over the whole
/// circuit (`Simulator::with_whole_switching`).
fn run_joint(model: &Value, partitioning: &str, threads: usize) -> Run {
    let mut sim = simulator(model, Some(partitioning)).with_whole_switching(true);
    sim.use_threads(threads);
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    run_sim(sim, h)
}

/// Largest difference between the rows of two runs, relative to the largest
/// value of each column.
fn difference(a: &Run, b: &Run) -> f64 {
    assert_eq!(a.rows.len(), b.rows.len());
    let columns = a.rows[0].len();
    let mut worst = 0.0_f64;
    for c in 0..columns {
        let largest = a.rows.iter().fold(0.0_f64, |m, r| m.max(r[c].abs()));
        let apart = a
            .rows
            .iter()
            .zip(&b.rows)
            .fold(0.0_f64, |m, (ra, rb)| m.max((ra[c] - rb[c]).abs()));
        if largest > 0.0 {
            worst = worst.max(apart / largest);
        }
    }
    worst
}

/// The same events at the same times.
fn same_events(a: &Run, b: &Run) {
    let list = |r: &Run| -> Vec<(u64, String, &'static str)> {
        r.stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect()
    };
    assert_eq!(list(a), list(b));
}

/// Checks a model as the header says. Divided runs on 1, 2, 3 and 8
/// threads agree to the last bit, with the parts taking their own switching
/// actions and with the steps with actions solved over the whole circuit.
/// Solved over the whole circuit, the divided run agrees with the undivided
/// one to `allowed` (relative), or to the rounding bound when `None`; with
/// the parts on their own, to `by_parts`. Returns the undivided run, the
/// divided one with the parts on their own and the divided one solved over
/// the whole circuit at actions.
fn check(model: &Value, parts: usize, allowed: Option<f64>, by_parts: f64) -> (Run, Run, Run) {
    let whole = run(model, "off", 1);
    let divided = run(model, "every_line", 1);
    let joint = run_joint(model, "every_line", 1);
    assert_eq!(whole.stats.parts, 1);
    assert_eq!(whole.stats.threads, 1);
    assert_eq!(divided.stats.parts, parts);
    assert_eq!(divided.stats.threads, 1);
    assert_eq!(divided.stats.unknowns, whole.stats.unknowns);
    assert!(divided.stats.switching_by_parts);
    assert!(!joint.stats.switching_by_parts);
    for (reference, joined) in [(&divided, false), (&joint, true)] {
        let reference = fingerprint(reference);
        for threads in [2, 3, 8] {
            let parallel = if joined {
                run_joint(model, "every_line", threads)
            } else {
                run(model, "every_line", threads)
            };
            // The most threads that solved a step: all of them when the
            // parts take their own actions; over the whole circuit only the
            // steps without actions use them.
            if joined {
                assert!((1..=threads.min(parts)).contains(&parallel.stats.threads));
            } else {
                assert_eq!(parallel.stats.threads, threads.min(parts));
            }
            let found = fingerprint(&parallel);
            assert!(
                found.1 == reference.1,
                "{threads} threads: {} / {}",
                found.1,
                reference.1
            );
            assert!(found.0 == reference.0, "{threads} threads: rows differ");
        }
        if !joined {
            // Nor on the order in which the parts of a step are solved.
            for (order, threads) in [(1, 1), (5, 1), (11, 3)] {
                let found = fingerprint(&run_in_order(model, "every_line", threads, order));
                assert!(
                    found.1 == reference.1,
                    "order {order}: {} / {}",
                    found.1,
                    reference.1
                );
                assert!(found.0 == reference.0, "order {order}: rows differ");
            }
        }
    }
    let bound = whole.stats.max_condition_estimate * f64::EPSILON;
    let apart = difference(&whole, &joint);
    let own = difference(&whole, &divided);
    println!(
        "{parts} parts: divided against undivided {apart:.1e} of the largest values; condition estimate {:.1e} (bound {bound:.1e}); parts on their own {own:.1e}",
        whole.stats.max_condition_estimate
    );
    assert!(
        apart <= allowed.unwrap_or(bound),
        "{apart:e} against {bound:e}"
    );
    assert!(
        own <= by_parts,
        "parts on their own: {own:e} against {by_parts:e}"
    );
    (whole, divided, joint)
}

#[test]
fn a_ring_divides_into_its_buses_and_gives_the_same_result() {
    for method in ["2s-dirk", "trapezoidal"] {
        // The parts take their own actions: under 2S-DIRK the step after the
        // fault is a regular one, and the lines read nothing between the
        // grid point of an action and the first stage after it (travel
        // times of 3.38 and 4.58 steps), so the result is that of the
        // whole circuit to rounding. Under the trapezoidal rule only the
        // faulted part takes the half steps of backward Euler after an
        // action, which the undivided run takes in every part: 9.4e-4 when
        // the lines read between the two neighbouring samples, 5.1e-3 since
        // they read the cubic through the same place of four steps. The half
        // steps of the other parts read the middle of the steps then, from
        // four grid points that lie a step further apart than the two
        // neighbours; why the difference grows by five times so is not yet
        // known (it is not a loss of stability: the same circuit stays
        // bounded over 1e5 steps in the tests of the lines).
        let by_parts = if method == "2s-dirk" { 1e-12 } else { 6e-3 };
        let (whole, divided, _) = check(&ring(12, method, true), 12, None, by_parts);
        same_events(&whole, &divided);
        assert_eq!(divided.stats.links, 12);
        // A bus with a transformer: 3 bus nodes, 3 nodes of the source,
        // currents of the windings and of the source.
        assert!(divided.stats.largest_part_unknowns < whole.stats.unknowns / 2);
        // The fault and its clearing happened: every phase closed and
        // opened at its current zero.
        assert_eq!(divided.stats.events.len(), 6);
        // The runs start on the steady state and stay on it until the fault.
        let init = divided.stats.initialization.as_ref().unwrap();
        assert!(init.relative_voltage_deviation < 1e-4, "{init:?}");
    }
}

#[test]
fn a_fault_factorizes_the_matrix_of_its_part_only() {
    // Without the fault, a run factorizes every matrix three times at the start
    // (for t = 0+, its second solution and the regular stages), after the one of the steady
    // state. With the fault, the matrix of the faulted bus again at every
    // instant with an action: the fault and the three current zeros at
    // which it is cleared. The undivided run factorizes its one matrix as
    // often. (The half steps that follow an action under the trapezoidal
    // rule have the stage coefficient of its regular steps.)
    let parts = 12;
    let count = |method: &str, partitioning: &str, fault: bool| {
        run(&ring(parts, method, fault), partitioning, 1)
            .stats
            .factorizations
    };
    for method in ["2s-dirk", "trapezoidal"] {
        assert_eq!(count(method, "off", false), 1 + 3);
        assert_eq!(count(method, "every_line", false), 1 + 3 * parts as u64);
        assert_eq!(count(method, "off", true), 1 + 3 + 4);
        assert_eq!(count(method, "every_line", true), 1 + 3 * parts as u64 + 4);
    }
}

#[test]
fn diodes_in_one_part_switch_as_in_the_undivided_circuit() {
    // The parts on their own against the undivided run (`by_parts`). Up to
    // 0.36.0, with the lines reading between neighbouring samples after 8
    // actions: 0.97e-2 (grid) and 1.2e-2 (interpolated; 1.84e-2 with the
    // cubic through the same place of four steps before the lock, whose
    // front overshoots by 1/16). With the remap of the cells after the lock
    // (docs/adr/0007) 1.80e-1 (grid) and 8.77e-2 (interpolated): the diodes
    // act far more than 8 times in the part of the line ends, and the remap,
    // of first order across cells of unequal lengths, follows how each run
    // splits its steps. Under `grid`, once each end of a line solved apart
    // reads its own history independently (not leaking end 0's grid-point
    // action into a quiet end 1), end 1 of LINE2 enters the post-lock cell
    // remap one step after the undivided run (at step 643 instead of 642),
    // giving a single-step 1.80e-1 difference on the arriving front at V(b3.c)
    // (7.06e-2 before, when end 0's action leaked to end 1; V(b2.c) is
    // 5.90e-2). These bounds are of the accuracy of the parts on their own;
    // the divided runs still agree with each other to the bit (threads and
    // orders, `check`) and with the undivided run to 7.6e-11 (grid) and
    // 3.8e-7 (interpolated; 3.1e-6 measured on Linux) when the whole circuit
    // takes the actions.
    for (switching, by_parts) in [("grid", 2e-1), ("interpolated", 1e-1)] {
        // Solved over the whole circuit at every action, the divided run
        // takes the diode states on the solution as the undivided one, with
        // thresholds far above rounding (1e-6 of the largest values): both
        // runs take the same decisions at the same instants, and the
        // waveforms between them agree to rounding. The blocking resistances
        // make the condition estimate 1e12, so the bound is 2e-4; the runs
        // are 1e-10 (grid) and 1e-9 (interpolated) apart. Instants within a
        // step are placed by interpolation on the solution, so they agree to
        // rounding too, not to the last bit: the events are compared by name
        // and their times to 1e-12 s.
        let model = rectifier(switching);
        let (whole, divided, joint) = check(&model, 3, None, by_parts);
        let names = |r: &Run| -> Vec<(String, &'static str)> {
            r.stats
                .events
                .iter()
                .map(|e| (e.component.clone(), e.action))
                .collect()
        };
        assert_eq!(names(&whole), names(&joint));
        // The lines read after the lock: the bridge, in the part of an end
        // of both lines, acts more than 8 times.
        let bridge = |r: &Run| {
            r.stats
                .events
                .iter()
                .filter(|e| e.component.starts_with('D'))
                .count()
        };
        assert!(
            bridge(&divided) > 8 && bridge(&whole) > 8,
            "{}",
            bridge(&divided)
        );
        assert!(
            joint.stats.events.len() > 10,
            "{}",
            joint.stats.events.len()
        );
        // The instants within steps agree to 1.13e-9 s on Linux and 9.51e-10 s
        // on Windows (1e-12 up to 0.36.0), for two reasons. The shortest part
        // is 0.64 ns in the undivided circuit and 0.10 ns in the divided one,
        // which moves DPb by 0.95 ns. And a remap weight is an overlap over
        // the length of a cell, so an instant moved by rounding within a
        // short part moves what the lines read by that over the length of the
        // part: over 1001 source voltages one rounding apart, DNa moves by up
        // to 2.0 ns.
        let instants = if switching == "grid" { 1e-12 } else { 3e-9 };
        for (a, b) in whole.stats.events.iter().zip(&joint.stats.events) {
            assert!((a.time_s - b.time_s).abs() < instants, "{a:?} {b:?}");
        }
        if switching == "interpolated" {
            assert!(joint.stats.split_steps > 10);
            assert!(divided.stats.split_steps > 10);
        }
        // With the parts on their own, the switch that closes in the third
        // part no longer settles the diodes of the bridge, nor splits its
        // step: the bridge commutes at its own instants. The runs are then
        // 7.1e-2 (grid; a diode turns at another grid point) and 8.8e-2
        // apart, far less than either is from the solution at a tenth of the
        // step (up to 0.5, at the fronts of the waves on the lines), and the
        // division takes it no further from there, but at one front under
        // grid (below).
        let mut fine = rectifier("interpolated");
        fine["simulation"]["time_step_s"] = json!(2e-6);
        let fine = run(&fine, "off", 1);
        // The largest error lies at the fronts of the waves; the root mean
        // square over the run sees the rest of it (both: within 2 % and 5 %
        // of the undivided run's but the one column under grid below; the
        // largest otherwise is 1.010 times the undivided one at I(LINE2.1.b),
        // grid, and the largest rms 1.049: the parts on their own act at other
        // instants, and a line reads by the remap for good after its eighth
        // action, at another time than in the undivided run).
        for c in 0..whole.columns.len() {
            let errors = |r: &Run| -> (f64, f64) {
                let reference = |k: usize| fine.rows[10 * k][c];
                let rows = r.rows.len();
                let largest = (0..rows).fold(0.0_f64, |m, k| m.max(reference(k).abs()));
                let apart = |k: usize| r.rows[k][c] - reference(k);
                let max = (0..rows).fold(0.0_f64, |m, k| m.max(apart(k).abs()));
                let square = (0..rows).map(|k| apart(k) * apart(k)).sum::<f64>();
                (max / largest, (square / rows as f64).sqrt() / largest)
            };
            let ((undivided, undivided_rms), (own, own_rms)) = (errors(&whole), errors(&divided));
            // Grid: the largest error of I(LINE2.1.c) is 3.27 times the
            // undivided one with the remap (within 1.02 up to 0.36.0), at a
            // front that the parts on their own read through other cells;
            // its rms is 1.049 times. The other 29 checks stay at 0.98 to
            // 1.01 and keep the bound 1.02.
            let largest = if switching == "grid" && whole.columns[c] == "I(LINE2.1.c)" {
                3.5
            } else {
                1.02
            };
            assert!(
                own <= largest * undivided,
                "{switching} {}: {own:e} against {undivided:e}",
                whole.columns[c]
            );
            assert!(
                own_rms <= 1.05 * undivided_rms,
                "{switching} {} (rms): {own_rms:e} against {undivided_rms:e}",
                whole.columns[c]
            );
        }
    }
}

#[test]
fn events_of_one_instant_keep_the_order_of_the_model() {
    // A fault of two phases and three switches that close at the same
    // instant, the fault and the first and third switch in one part, the
    // second switch in the other: the events keep the order of the model
    // (the phases of the fault, which are named after them, in the place of
    // the fault), whether the parts take the instant each on its own or the
    // circuit takes it as a whole, at grid points and within steps.
    for (switching, at) in [("grid", 1e-3), ("interpolated", 1.0005e-3)] {
        let line = |name: &str, a: &str, b: &str| {
            json!({"type": "bergeron_line", "name": name, "buses": [a, b], "length_km": 20.0,
                   "per_km": per_km()})
        };
        let mut c = vec![
            json!({"type": "three_phase_source", "name": "G", "bus": "a", "line_voltage_rms_v": 6600.0,
                   "frequency_hz": 50.0}),
            line("L1", "a", "b"),
            json!({"type": "fault", "name": "FB", "bus": "b", "phases": ["a", "b"], "ground": true,
                   "start_time_s": at, "clear_time_s": 1.0}),
        ];
        for (name, bus) in [("SB1", "b"), ("SA1", "a"), ("SB2", "b")] {
            c.push(json!({"type": "switch", "name": name, "nodes": [format!("{bus}.a"), format!("{name}x")],
                          "close_time_s": at}));
            c.push(json!({"type": "resistor", "name": format!("R{name}"), "nodes": [format!("{name}x"), "gnd"],
                          "resistance_ohm": 100.0}));
        }
        c.push(json!({"type": "coupled_rl", "name": "LD", "buses": ["b", "gnd"],
                      "impedance": {"type": "sequence", "r1_ohm": 100.0, "l1_h": 0.05, "r0_ohm": 100.0, "l0_h": 0.05}}));
        let model = json!({
            "format": "openkeito-model", "version": "0.5",
            "simulation": {"time_step_s": 10e-6, "end_time_s": 2e-3, "switching": switching},
            "components": c,
            "outputs": [{"type": "bus_voltage", "bus": "b"}],
        });
        let names = |r: &Run| -> Vec<String> {
            r.stats.events.iter().map(|e| e.component.clone()).collect()
        };
        let divided = run(&model, "every_line", 1);
        assert_eq!(divided.stats.parts, 2);
        assert!(divided.stats.switching_by_parts);
        assert_eq!(
            names(&divided),
            ["FB.a", "FB.b", "SB1", "SA1", "SB2"],
            "{switching}"
        );
        assert_eq!(
            names(&run(&model, "off", 1)),
            names(&divided),
            "{switching}"
        );
        assert_eq!(
            names(&run_joint(&model, "every_line", 1)),
            names(&divided),
            "{switching}"
        );
    }
}

#[test]
fn stage_iterations_stay_within_their_part() {
    // The matrices are well conditioned (estimate 4e2), so the bound of one
    // solution is 9e-14. The run has 3000 steps, each iterated to the
    // tolerance of the machine (1e-10 relative), and the swing of the
    // machine after the fault carries a difference on: 1e-9 for the run
    // (found: 2.8e-13 on Windows, 1.7e-12 on Linux). The parts on their own
    // take the same steps here and differ by as much: also 1e-9.
    let model = machine_and_arrester();
    let (whole, divided, _) = check(&model, 2, Some(1e-9), 1e-9);
    same_events(&whole, &divided);
    // Both parts iterate: the machine (right-hand sides) and the arresters
    // (matrix).
    assert!(divided.stats.operating_point_iterations > 0);
    assert!(divided.stats.max_operating_point_iterations >= 1);
    // An iteration solves one part again, not the circuit: fewer
    // additional solutions than iterations of the undivided run would need
    // for both parts is not required, but no more.
    assert!(
        divided.stats.operating_point_iterations <= 2 * whole.stats.operating_point_iterations + 2
    );
}

#[test]
fn a_machine_and_a_converter_in_two_parts_do_not_depend_on_the_threads() {
    // The controls are evaluated for the whole circuit at the grid points;
    // the sources of the converter follow them in one part while the
    // machine iterates its stages in the other. The condition estimate is
    // 7e2 (bound of one solution 2e-13); over the 6000 steps with the
    // fault, the swing of the machine and the control loops, 1e-8 is
    // allowed for the run (found: 3e-13).
    let model = machine_and_converter();
    // With the parts on their own, the part of the machine does not take
    // the step after the fault as one after an action: 1.8e-5.
    let (whole, divided, _) = check(&model, 2, Some(1e-8), 3e-5);
    same_events(&whole, &divided);
    assert!(divided.stats.operating_point_iterations > 0);
    // The fault closes in three phases; two of them have opened at a
    // current zero by the end of the run.
    assert_eq!(divided.stats.events.len(), 5, "{:?}", divided.stats.events);
}

#[test]
fn a_circuit_that_other_elements_hold_together_stays_one_part() {
    // A pi line beside one of the Bergeron lines of a ring of four buses:
    // its two buses are one part, the other buses one each.
    let mut model = ring(4, "2s-dirk", true);
    let components = model["components"].as_array_mut().unwrap();
    components.push(
        json!({"type": "pi_line", "name": "P0", "buses": ["b0", "b1"], "length_km": 10.0,
        "per_km": per_km()}),
    );
    let (_, divided, _) = check(&model, 3, None, 1e-12);
    // L0 lies within the part, the other three lines join the parts.
    assert_eq!(divided.stats.links, 3);
    // A circuit without such lines is one part, and the result is the one
    // of "off" to the last bit.
    for c in model["components"].as_array_mut().unwrap() {
        if c["type"] == "bergeron_line" {
            c["type"] = "pi_line".into();
        }
    }
    let (whole, divided) = (run(&model, "off", 1), run(&model, "every_line", 4));
    assert_eq!((divided.stats.parts, divided.stats.threads), (1, 1));
    assert!(fingerprint(&whole) == fingerprint(&divided));
}

#[test]
fn the_default_divides_into_parts_that_are_not_small() {
    // "auto", the default: parts that a line joins stay together up to 48
    // named nodes (16 buses). A ring of 12 buses (with the 3 buses of its
    // sources, 45 nodes) is one part; one of 40 buses (150 nodes) is four
    // parts. One thread solves them.
    let small = simulator(&ring(12, "2s-dirk", false), None);
    assert_eq!(small.parts(), [small.unknowns()]);
    let large = simulator(&ring(40, "2s-dirk", false), None);
    assert_eq!(large.parts().len(), 4);
    assert_eq!(large.parts().iter().sum::<usize>(), large.unknowns());
    let stats = large.run(|_, _| Ok(())).unwrap();
    assert_eq!((stats.parts, stats.links, stats.threads), (4, 4, 1));
    // "every_line" and "off".
    let fine = simulator(&ring(40, "2s-dirk", false), Some("every_line"));
    assert_eq!(fine.parts().len(), 40);
    let off = simulator(&ring(40, "2s-dirk", false), Some("off"));
    assert_eq!(off.parts(), [off.unknowns()]);
    // The three agree to rounding, with the fault.
    let model = ring(40, "2s-dirk", true);
    let whole = run(&model, "off", 1);
    let bound = whole.stats.max_condition_estimate * f64::EPSILON;
    for (partitioning, parts) in [("auto", 4), ("every_line", 40)] {
        let divided = run(&model, partitioning, 2);
        assert_eq!(divided.stats.parts, parts);
        same_events(&whole, &divided);
        let apart = difference(&whole, &divided);
        assert!(
            apart <= bound,
            "{partitioning}: {apart:e} against {bound:e}"
        );
    }
}

#[test]
fn a_singular_part_is_named_by_its_unknown() {
    // A node of the last bus that only a current source feeds, once the
    // switch that holds it has opened at the first step (from the start,
    // validation would reject the model with E143): the equations of that
    // part are singular, and the error names the node whether the circuit
    // is divided or not.
    let mut model = ring(4, "2s-dirk", false);
    model["simulation"]["initialization"] = "none".into();
    let components = model["components"].as_array_mut().unwrap();
    components.push(
        json!({"type": "current_source", "name": "J1", "nodes": ["b3.a", "loose"],
        "waveform": {"type": "dc", "value": 1.0}}),
    );
    components.push(
        json!({"type": "switch", "name": "HOLD", "nodes": ["loose", "gnd"],
        "initially_closed": true, "open_time_s": 10e-6, "open_at_current_zero": false}),
    );
    for partitioning in ["off", "every_line"] {
        let sim = simulator(&model, Some(partitioning));
        match sim.run(|_, _| Ok(())) {
            Err(SimError::Singular { unknown, .. }) => assert_eq!(unknown, "V(loose)"),
            other => panic!("{partitioning}: {other:?}"),
        }
    }
}

#[test]
fn threads_do_not_change_the_rows_of_a_model_that_asks_for_them() {
    // `simulation.threads` of the model: the solver may use fewer (small
    // parts, few cores), and the rows are those of one thread either way.
    let mut model = ring(12, "2s-dirk", true);
    let one = run(&model, "every_line", 1);
    model["simulation"]["threads"] = 4.into();
    let sim = simulator(&model, Some("every_line"));
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    let asked = run_sim(sim, h);
    assert!((1..=4).contains(&asked.stats.threads));
    assert!(fingerprint(&asked).0 == fingerprint(&one).0);
}

#[test]
fn switching_steps_with_and_without_the_threads_in_turn_change_nothing() {
    // With `simulation.threads` the run measures whether the steps whose
    // parts take their own switching actions gain from the threads: blocks
    // of steps with and without them take turns. The rows, events and
    // counts are those of one thread.
    let mut model = rectifier("interpolated");
    let one = run(&model, "every_line", 1);
    model["simulation"]["threads"] = 3.into();
    let sim = simulator(&model, Some("every_line"));
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    let asked = run_sim(sim, h);
    let cores = openkeito_core::available_threads();
    // The warm-up is on the most threads of the candidates, which leave out a
    // number that does not relieve the heaviest part (the three parts are
    // very different in size).
    if cores >= 2 {
        let choice = asked.stats.thread_choice.as_ref().expect("a search");
        assert_eq!(asked.stats.threads, *choice.candidates.last().unwrap());
        assert!(asked.stats.threads >= 2 && asked.stats.threads <= cores.min(3));
    } else {
        assert_eq!(asked.stats.threads, 1);
    }
    assert!(fingerprint(&asked) == fingerprint(&one));
    same_events(&asked, &one);
}

#[test]
fn a_reversal_at_the_start_of_a_step_is_cancelled_whatever_the_order_of_the_parts() {
    // In part b a gate closes S at the grid point t0, and D closes with it;
    // the gate opens S again 1e-12 s later, within the shortest part of a
    // step, so part b takes that instant at t0 and D opens again. Part a,
    // solved first, has an event (SA) within the same step. The two changes
    // of D at one instant are none (`cancel_reversals`): with the parts on
    // their own as over the whole circuit, in either order of the parts.
    let (h, t0) = (10e-6, 1e-3);
    let model = json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": 1.2e-3, "switching": "interpolated"},
        "components": [
            {"type": "three_phase_source", "name": "G", "bus": "a", "line_voltage_rms_v": 6600.0,
             "frequency_hz": 50.0},
            {"type": "switch", "name": "SA", "nodes": ["a.a", "xa"], "close_time_s": t0 + h / 2.0},
            {"type": "resistor", "name": "RSA", "nodes": ["xa", "gnd"], "resistance_ohm": 100.0},
            {"type": "bergeron_line", "name": "L1", "buses": ["a", "b"], "length_km": 20.0,
             "per_km": per_km()},
            {"type": "coupled_rl", "name": "LD", "buses": ["b", "gnd"],
             "impedance": {"type": "sequence", "r1_ohm": 100.0, "l1_h": 0.05, "r0_ohm": 100.0, "l0_h": 0.05}},
            {"type": "controlled_switch", "name": "S", "nodes": ["b.a", "n"], "gate": "g"},
            {"type": "resistor", "name": "RN", "nodes": ["n", "gnd"], "resistance_ohm": 1000.0},
            {"type": "diode", "name": "D", "nodes": ["n", "m"]},
            {"type": "resistor", "name": "RD", "nodes": ["m", "vb"], "resistance_ohm": 50.0},
            {"type": "voltage_source", "name": "EB", "nodes": ["vb", "gnd"],
             "waveform": {"type": "sine", "amplitude": 0.0, "frequency_hz": 50.0, "offset": 100.0,
                          "phase_deg": 0.0}},
        ],
        "controls": [
            {"type": "ramp", "name": "r", "slope_per_s": 1.0},
            {"type": "constant", "name": "ca", "value": t0 - 1e-12},
            {"type": "constant", "name": "cb", "value": t0 + 1e-12},
            {"type": "comparator", "name": "g1", "inputs": ["r", "ca"]},
            {"type": "comparator", "name": "g2", "inputs": ["cb", "r"]},
            {"type": "product", "name": "g", "inputs": ["g1", "g2"]},
        ],
        "outputs": [{"type": "branch_current", "component": "D"}],
    });
    let events = |r: &Run| -> Vec<(String, &'static str)> {
        r.stats
            .events
            .iter()
            .map(|e| (e.component.clone(), e.action))
            .collect()
    };
    let expected = [("S", "close"), ("S", "open"), ("SA", "close")];
    let expected: Vec<(String, &str)> = expected.iter().map(|(c, a)| (c.to_string(), *a)).collect();
    let divided = run(&model, "every_line", 1);
    assert_eq!(divided.stats.parts, 2);
    assert!(divided.stats.switching_by_parts);
    assert_eq!(events(&divided), expected);
    assert_eq!(events(&run_in_order(&model, "every_line", 1, 1)), expected);
    assert_eq!(events(&run_joint(&model, "every_line", 1)), expected);
}
