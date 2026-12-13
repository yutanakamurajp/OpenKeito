//! Metamorphic tests (#10): representative models run as they are and
//! under changes that must not change the physics (`common::metamorphic`):
//! the components reversed and shuffled, the components renamed, the nodes
//! and buses renamed, the dense and the sparse solver; for a divided
//! circuit, other numbers of threads, other orders of the parts and the
//! undivided circuit. A circuit whose solution is not unique (#2) must stop
//! with its diagnosis under every one of them.
//!
//! The examples run for a part of their time, which keeps every family of
//! components and an event of each: what a transform could change shows
//! from the first steps on.
//!
//! Renaming, the threads and the order of the parts must leave every bit.
//! Reordering, the solvers and the undivided circuit may change the
//! rounding; the bound of `Contract::Rounding`, (100 + N) kappa eps, is far
//! too loose where diodes and thyristors make kappa 1e9 or more. Each case
//! states instead the largest difference recorded under these transforms
//! (relative to the largest peak of the columns of each kind, the larger of
//! the runs on Windows and on Linux, x86-64) and allows 100 times it: the
//! rounding moves with the order of the operations of the factorization,
//! which another processor or version of the linear algebra may change by
//! a few times, not by a hundred.

mod common;

use std::path::Path;

use common::metamorphic::{
    assert_metamorphic, check, Case, Contract, Outcome, Transform, Transform::*,
};
use serde_json::{json, Value};

fn example(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// An example that ends at `end` s; versions before 0.3, which have no
/// `linear_solver`, are taken as 0.3 (which changes nothing else of these
/// models).
fn shortened(name: &str, end: f64) -> Value {
    let mut m = example(name);
    if ["0.1", "0.2"].contains(&m["version"].as_str().unwrap()) {
        m["version"] = "0.3".into();
    }
    m["simulation"]["end_time_s"] = end.into();
    m
}

/// What every case is run under: the order and the names of its
/// components, the names of its nodes and both solvers.
const EVERY_CASE: &[Transform] = &[
    ReverseComponents,
    ShuffleComponents(1),
    ShuffleComponents(2),
    RenameComponents,
    RenameNodes,
    LinearSolver("dense"),
    LinearSolver("sparse"),
];

/// The margin over the recorded largest difference.
const MARGIN: f64 = 100.0;

/// Runs `case` under `transforms`: those that promise the same bits keep
/// them, the others stay within `MARGIN` times `recorded`.
fn check_recorded(case: &Case, transforms: &[Transform], recorded: f64) -> Outcome {
    let with: Vec<_> = transforms
        .iter()
        .map(|t| match t.contract() {
            Contract::Identical => (*t, Contract::Identical),
            _ => (*t, Contract::Tolerance(MARGIN * recorded)),
        })
        .collect();
    let outcome = check(case, &with).unwrap_or_else(|report| panic!("{report}"));
    eprintln!(
        "{}: largest difference {:.2e} (recorded {recorded:.2e}): {:?}",
        case.name, outcome.largest_difference, outcome.differences
    );
    outcome
}

fn check_example(name: &str, end: f64, recorded: f64) {
    check_recorded(&Case::new(name, shortened(name, end)), EVERY_CASE, recorded);
}

#[test]
fn a_linear_circuit_keeps_its_run() {
    // Recorded: 1.59e-13 on Windows and on Linux.
    check_example("rlc.json", 2e-3, 1.6e-13);
}

#[test]
fn a_converter_switching_within_steps_keeps_its_run() {
    // PWM and a diode, with the instants found within the steps.
    // Recorded: 1.61e-14 on Windows and on Linux.
    check_example("buck_interpolated.json", 5e-3, 1.7e-14);
}

#[test]
fn a_diode_rectifier_keeps_its_run() {
    // Recorded: 5.12e-12 on Windows, 4.48e-12 on Linux.
    check_example("rectifier.json", 5e-3, 5.2e-12);
}

#[test]
fn a_thyristor_bridge_with_its_controls_keeps_its_run() {
    // Recorded: 3.64e-10 on Windows and on Linux.
    check_example("thyristor_rectifier.json", 0.03, 3.7e-10);
}

#[test]
fn dependent_sources_keep_their_run() {
    // Recorded: 5.42e-16 on Windows and on Linux.
    check_example("dependent_sources.json", 1e-3, 5.5e-16);
}

#[test]
fn a_saturable_reactor_keeps_its_run() {
    // Recorded: 2.75e-13 on Windows and on Linux.
    check_example("saturable_reactor.json", 0.03, 2.8e-13);
}

#[test]
fn a_fault_behind_a_transformer_and_a_line_keeps_its_run() {
    // Buses, a three-phase transformer, a pi line, the fault from 0.1 s on.
    // Recorded: 4.02e-8 on Windows and on Linux, dense against the sparse solver of the case.
    check_example("three_phase_fault.json", 0.12, 4.1e-8);
}

#[test]
fn a_synchronous_machine_with_its_controls_keeps_its_run() {
    // The fault from 0.1 s on.
    // Recorded: 5.29e-9 on Windows and on Linux.
    check_example("synchronous_machine.json", 0.15, 5.3e-9);
}

#[test]
fn expression_controls_keep_their_run() {
    // Recorded: 2.99e-15 on Windows and on Linux.
    check_example("expression_control.json", 0.05, 3.0e-15);
}

#[test]
fn a_divided_circuit_keeps_its_run_on_any_threads_in_any_order() {
    // Areas joined by Bergeron lines, divided at every line, the fault at
    // 40 ms. The threads and the order of the parts must leave every bit
    // (partition.rs); solved over the whole circuit at the switching
    // actions, the undivided circuit is the same equations reordered.
    let mut m = shortened("line_areas.json", 0.05);
    m["simulation"]["partitioning"] = "every_line".into();
    let mut transforms = vec![Threads(2), Threads(3), PartOrder(1), PartOrder(7)];
    transforms.extend_from_slice(EVERY_CASE);
    let case = Case::new("line_areas.json", m.clone());
    // Recorded: 2.25e-14 on Windows, 2.30e-14 on Linux.
    check_recorded(&case, &transforms, 2.3e-14);
    let joint = Case::new("line_areas.json solved whole at actions", m).with_whole_switching();
    let mut transforms = vec![Threads(3), PartOrder(1), Partitioning("off")];
    transforms.extend_from_slice(EVERY_CASE);
    // Recorded: 2.25e-14 on Windows, 2.30e-14 on Linux.
    check_recorded(&joint, &transforms, 2.3e-14);
}

/// The circuit of #2: 10 ohm and 5 ohm from n to gnd and a vccs that draws
/// 0.3 S of V(n) back, fed by 1 A. 0.1 + 0.2 - 0.3 is a rounding error; the
/// run used to complete with 3.6e16 V, another value in another order of
/// the components.
fn cancelled_conductance() -> Value {
    json!({
        "format": "openkeito-model", "version": "0.21",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 1e-3, "method": "trapezoidal",
            "initialization": "none", "linear_solver": "dense"},
        "components": [
            {"type": "resistor", "name": "Ra", "nodes": ["n", "gnd"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "Rb", "nodes": ["n", "gnd"], "resistance_ohm": 5.0},
            {"type": "vccs", "name": "G", "control": ["n", "gnd"], "output": ["gnd", "n"],
                "transconductance_s": 0.3},
            {"type": "current_source", "name": "J", "nodes": ["gnd", "n"],
                "waveform": {"type": "dc", "value": 1.0}},
        ],
        "outputs": [{"type": "node_voltage", "node": "n"}]
    })
}

#[test]
fn a_solution_that_is_not_unique_is_diagnosed_under_every_transform() {
    // Every order, name and solver must stop with E208 (not unique) or,
    // where the cancellation happens to be exact in that order, E200
    // (singular): never complete with an arbitrary solution.
    let case = Case::new("#2, cancelled conductance", cancelled_conductance())
        .failing_with(&["E200", "E208"]);
    let mut transforms = EVERY_CASE.to_vec();
    transforms.extend([ShuffleComponents(3), ShuffleComponents(4)]);
    let outcome = assert_metamorphic(&case, &transforms);
    eprintln!("#2: codes {:?}", outcome.codes);
    assert_eq!(outcome.codes.len(), transforms.len() + 1);
    assert!(outcome.codes.contains(&"E208"), "{:?}", outcome.codes);
}

#[test]
fn the_report_names_the_transform_and_what_it_changed() {
    // A change that does change the physics must be reported with the
    // transform, the column under both names and where it differs.
    fn larger_resistor(m: &mut Value) {
        m["components"][1]["resistance_ohm"] = 10.1.into();
    }
    let case = Case::new("rlc", shortened("rlc.json", 1e-3));
    let report = check(
        &case,
        &[
            (RenameNodes, Contract::Identical),
            (Custom("R1 + 1 %", larger_resistor), Contract::Rounding(1.0)),
        ],
    )
    .expect_err("R1 changes the run");
    eprintln!("{report}");
    assert!(report.contains("1 of 2 transforms"), "{report}");
    assert!(report.contains("R1 + 1 %"), "{report}");
    assert!(report.contains("differs by"), "{report}");
    // A renamed run that does change is reported under both names.
    let report = check(
        &case,
        &[(Custom("R1 + 1 %", larger_resistor), Contract::Identical)],
    )
    .expect_err("R1 changes the run");
    assert!(report.contains("differs first in row"), "{report}");
}
