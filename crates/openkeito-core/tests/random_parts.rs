//! Random divided circuits whose parts take their own switching actions: the
//! rows, events and counts do not depend on the order in which the parts of
//! a step are solved, on the number of threads, or on whether the run
//! measures how many threads to use (and so switches between the threads and
//! one thread during the run), to the last bit.
//!
//! The circuits (`common/random_rings.rs`) are rings of two to five
//! three-phase PWM inverters (the bridge of `pwm_inverter.rs`) joined by
//! travelling-wave lines, some of them one to two steps long, with random
//! carriers, modulation, time step, method, switching (`grid` or
//! `interpolated`), partitioning and a fault. The tests of `sim/each.rs` run
//! the first 40 again with the groups of parts on the threads made anew
//! every two steps (`PartBalance`).
//! On `grid` circuits a cache of the history terms of the lines once gave
//! the rows of one thread in the order of the model to the second line end
//! that read them, after the first end's history had changed at a switching
//! action (#51).

mod common;

use common::metamorphic::fingerprint;
use common::random_rings::circuit;
use common::{run_sim, Run};
use openkeito_core::Simulator;
use serde_json::Value;

/// How a run solves the parts of its steps.
#[derive(Clone, Copy, Debug)]
enum Way {
    /// Exactly this many threads (`use_threads`), the parts in this order
    /// (`with_part_order`: 0 the model, 1 the reverse, more a shuffle).
    Exact(usize, u64),
    /// Up to this many threads, as many as the run measures to be fastest.
    Measured(usize),
}

fn run(model: &Value, way: Way) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let mut sim = Simulator::from_model(&loaded.model).expect("builds");
    match way {
        Way::Exact(threads, order) => {
            sim = sim.with_part_order(order);
            sim.use_threads(threads);
        }
        Way::Measured(threads) => sim.set_threads(threads),
    }
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    run_sim(sim, h)
}

/// Runs the circuits of `seeds` in every way and returns the number of
/// divided ones and of those with `grid` switching.
fn check(seeds: std::ops::Range<u64>) -> (usize, usize) {
    let ways = [
        Way::Exact(1, 1),
        Way::Exact(3, 7),
        Way::Exact(2, 0),
        Way::Measured(3),
    ];
    let (mut divided, mut grid) = (0, 0);
    for seed in seeds {
        let model = circuit(seed);
        let reference = run(&model, Way::Exact(1, 0));
        if reference.stats.parts < 2 {
            continue;
        }
        divided += 1;
        grid += usize::from(model["simulation"]["switching"] == "grid");
        let expected = fingerprint(&reference);
        for way in ways {
            let found = fingerprint(&run(&model, way));
            assert!(
                found.0 == expected.0,
                "seed {seed} ({}, {}): the rows differ with {way:?}",
                model["simulation"]["switching"],
                model["simulation"]["partitioning"]
            );
            assert!(
                found.1 == expected.1,
                "seed {seed}: events or counts differ with {way:?}:\n{}\n{}",
                found.1,
                expected.1
            );
        }
    }
    (divided, grid)
}

// Eight sets of 60 circuits (more than 300 divided, of which more than 90 with
// `grid` switching), run side by side by the test harness.

#[test]
fn random_divided_circuits_0() {
    let (divided, grid) = check(0..60);
    eprintln!("set 0: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_1() {
    let (divided, grid) = check(60..120);
    eprintln!("set 1: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_2() {
    let (divided, grid) = check(120..180);
    eprintln!("set 2: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_3() {
    let (divided, grid) = check(180..240);
    eprintln!("set 3: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_4() {
    let (divided, grid) = check(240..300);
    eprintln!("set 4: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_5() {
    let (divided, grid) = check(300..360);
    eprintln!("set 5: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_6() {
    let (divided, grid) = check(360..420);
    eprintln!("set 6: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}

#[test]
fn random_divided_circuits_7() {
    let (divided, grid) = check(420..480);
    eprintln!("set 7: {divided} divided, {grid} grid");
    assert!(divided >= 35 && grid >= 8, "{divided} divided, {grid} grid");
}
