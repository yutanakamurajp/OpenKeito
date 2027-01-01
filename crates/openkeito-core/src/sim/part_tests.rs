//! The parts that `begin_part` gives the elements (#33): a part has a
//! length and lies in one time step, and the last part of a step ends at
//! its grid point. The trap is an instant at a grid point `t0 = k h` with
//! `t0 / h` rounding below `k`: the end of the step taken from `t0` alone,
//! `((t0 / h).floor() + 1) h`, is `t0` itself. `act` gave that part of
//! length zero to the trial solution; with the step after the instant not
//! given again as a part, a line solved the step with it (V(r.a) off by
//! 4.6 V in the circuit below; 3.4 mV solved by parts, `each.rs`). Giving
//! the step again (`step_split`) is not seen here: `act` has given the same
//! part where it settles diode states, and elsewhere (no diodes) a step
//! read whole or as one part differs by rounding only (6.4e-14 V).

use std::sync::{Arc, Mutex};

use super::*;
use crate::linalg::{Complex64, Stamp};

type Parts = Arc<Mutex<Vec<(f64, f64, bool)>>>;

/// An element that passes everything on to `inner` and keeps the parts it
/// is given.
struct Recorder {
    inner: Box<dyn Element>,
    parts: Parts,
}

impl Element for Recorder {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        self.inner.stamp(alpha, m)
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.inner.current(k, t, stage, x)
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.inner.current_phasor(k, omega, x)
    }
    fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.parts
            .lock()
            .unwrap()
            .push((t_start, t_end, ends_at_grid_point));
    }
}

/// A 100 V, 2 kHz source behind 100 ohm, a lossless line of 400 ohm with a
/// travel time of 25 us (2.5 steps of 10 us), a diode and a load of 400
/// ohm (tests/bergeron.rs, #33). The phase puts the zero crossing of the
/// wave at the load, and so of the diode current, 1e-13 s after `t0`:
/// within the shortest part, so the instant is placed at `t0`. `partitioning`
/// "every_line" solves the ends of the line apart (`each.rs`).
fn parts(method: &str, t0: f64, partitioning: &str) -> Parts {
    let (f, tau) = (2000.0, 25e-6);
    // sin(w (t - tau) + p) crosses zero downwards where its argument is pi.
    let phase_deg = 180.0 - 360.0 * f * (t0 + 1e-13 - tau);
    let text = format!(
        r#"{{"format": "openkeito-model", "version": "0.24",
        "simulation": {{"time_step_s": 1e-5, "end_time_s": 4e-4, "method": "{method}",
            "initialization": "none", "switching": "interpolated",
            "partitioning": "{partitioning}"}},
        "components": [
          {{"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"],
            "waveform": {{"type": "sine", "amplitude": 100.0, "frequency_hz": {f},
                "phase_deg": {phase_deg}}}}},
          {{"type": "resistor", "name": "Rs", "nodes": ["e", "s.a"], "resistance_ohm": 100.0}},
          {{"type": "bergeron_line", "name": "L1", "buses": ["s", "r"], "length_km": 6.25,
            "per_km": {{"type": "sequence", "r1_ohm_per_km": 0.0, "l1_h_per_km": 1.6e-3,
                "c1_f_per_km": 1e-8, "r0_ohm_per_km": 0.0, "l0_h_per_km": 1.6e-3,
                "c0_f_per_km": 1e-8}}}},
          {{"type": "diode", "name": "D1", "nodes": ["r.a", "load"],
            "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}},
          {{"type": "resistor", "name": "Rl", "nodes": ["load", "gnd"], "resistance_ohm": 400.0}}
        ]}}"#
    );
    let model = openkeito_model::load_str(&text).unwrap().model;
    let mut sim = Simulator::from_model(&model).unwrap();
    let parts = Parts::default();
    let k = sim.elements.iter().position(|e| e.name() == "Rl").unwrap();
    let inner = sim.elements.remove(k);
    let recorder = Recorder {
        inner,
        parts: parts.clone(),
    };
    sim.elements.insert(k, Box::new(recorder));
    let stats = sim.run(|_, _| Ok(())).unwrap();
    assert!(
        stats.warnings.is_empty(),
        "{method}, {partitioning}: {:?}",
        stats.warnings
    );
    // Without it the run of "every_line" proves nothing about `each.rs`.
    assert_eq!(stats.switching_by_parts, partitioning == "every_line");
    parts
}

#[test]
fn an_instant_at_a_grid_point_that_rounds_down_starts_a_part_of_the_whole_step() {
    let h = 1e-5;
    let k = 27;
    let t0 = k as f64 * h;
    // The condition of the trap. Products and quotients of f64 are rounded
    // correctly (IEEE 754), so it holds on every platform.
    assert_eq!((t0 / h).floor() as i64, k - 1);
    for partitioning in ["auto", "every_line"] {
        for method in ["trapezoidal", "2s-dirk"] {
            let case = format!("{method}, {partitioning}");
            let parts = parts(method, t0, partitioning).lock().unwrap().clone();
            // The instant was placed at t0: the step after it is given as a
            // part, which a step without an instant is not. Without this the
            // rest proves nothing.
            let whole = (t0, (k + 1) as f64 * h, true);
            assert!(parts.contains(&whole), "{case}: {parts:?}");
            for &(start, end, at_grid) in &parts {
                // The step of the part, from the grid points as the solver
                // computes them (`step as f64 * h`), not from start / h.
                let mut n = (start / h).floor() as i64;
                if (n + 1) as f64 * h <= start {
                    n += 1;
                }
                let t1 = (n + 1) as f64 * h;
                let part = format!("{case}: part [{start:e}, {end:e}] of step {n}");
                assert!(n as f64 * h <= start && start < end && end <= t1, "{part}");
                // `ends_at_grid_point` says that the part ends at t1.
                assert_eq!(at_grid, end == t1, "{part}");
            }
        }
    }
}

/// Three choppers behind lines, each a part of its own with a load that a signal changes at
/// every step (`controlled_resistor`), solved with the sparse factors.
fn choppers(method: &str) -> openkeito_model::ValidatedModel {
    let mut components = Vec::new();
    let mut controls = vec![serde_json::json!({"type": "constant", "name": "duty", "value": 0.4})];
    for k in 0..3 {
        let n = |s: &str| format!("{s}{k}");
        components.extend([
            serde_json::json!({"type": "voltage_source", "name": n("E"), "nodes": [n("e"), "gnd"],
                "waveform": {"type": "dc", "value": 100.0 + 10.0 * k as f64}}),
            serde_json::json!({"type": "resistor", "name": n("RE"), "nodes": [n("e"), n("d")],
                "resistance_ohm": 0.1}),
            serde_json::json!({"type": "controlled_switch", "name": n("S"),
                "nodes": [n("d"), n("m")], "gate": n("gate")}),
            serde_json::json!({"type": "diode", "name": n("D"), "nodes": ["gnd", n("m")]}),
            serde_json::json!({"type": "inductor", "name": n("L"), "nodes": [n("m"), n("a")],
                "inductance_h": 2e-3}),
            serde_json::json!({"type": "capacitor", "name": n("C"), "nodes": [n("a"), "gnd"],
                "capacitance_f": 1e-5}),
            serde_json::json!({"type": "controlled_resistor", "name": n("RL"),
                "nodes": [n("a"), "gnd"], "signal": n("ohm"), "minimum_resistance_ohm": 1.0,
                "maximum_resistance_ohm": 100.0, "initial_resistance_ohm": 20.0}),
        ]);
        controls.extend([
            serde_json::json!({"type": "triangle_wave", "name": n("carrier"),
                "frequency_hz": 3100.0 + 170.0 * k as f64, "minimum": 0.0, "maximum": 1.0}),
            serde_json::json!({"type": "comparator", "name": n("gate"),
                "inputs": ["duty", n("carrier")]}),
            serde_json::json!({"type": "sine_wave", "name": n("ohm"), "amplitude": 8.0,
                "offset": 20.0, "frequency_hz": 400.0, "phase_deg": 40.0 * k as f64}),
        ]);
    }
    for k in 0..2 {
        components.push(
            serde_json::json!({"type": "bergeron_line", "name": format!("LN{k}"),
            "nodes": [[format!("a{k}")], [format!("a{}", k + 1)]], "length_km": 10.0,
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.01]],
                "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}}),
        );
    }
    let outputs: Vec<_> = (0..3)
        .map(|k| serde_json::json!({"type": "node_voltage", "node": format!("a{k}")}))
        .collect();
    let model = serde_json::json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 4e-3, "method": method,
            "switching": "interpolated", "partitioning": "every_line",
            "linear_solver": "sparse"},
        "components": components, "controls": controls, "outputs": outputs});
    openkeito_model::load_str(&model.to_string()).unwrap().model
}

/// Every factorization is compared with one that reuses nothing (`sparse.rs`,
/// `compare_with_new`), on the thread that makes it. Here the parts have to do so, and the
/// rows, the events and the counts are the same on any number of threads.
#[test]
fn sparse_parts_reuse_their_factorizations_on_any_number_of_threads() {
    for method in ["2s-dirk", "trapezoidal"] {
        let model = choppers(method);
        let mut first = None;
        for threads in [1, 2, 4] {
            let mut sim = Simulator::from_model(&model).unwrap();
            sim.use_threads(threads);
            let parts = sim.layout.parts.iter();
            let solvers = parts.map(|part| match &part.solver {
                crate::linalg::Solver::Sparse(solver) => solver.reused.clone(),
                crate::linalg::Solver::Dense(_) => panic!("{method}: a dense part"),
            });
            let reused: Vec<_> = solvers.collect();
            let mut rows: Vec<Vec<u64>> = Vec::new();
            let stats = sim
                .run(|t, row| {
                    let row = std::iter::once(&t).chain(row);
                    rows.push(row.map(|v| v.to_bits()).collect());
                    Ok(())
                })
                .unwrap();
            assert_eq!((stats.parts, reused.len()), (3, 3));
            for reused in reused {
                // The load alone asks for a new matrix at each of the 400 steps.
                let (orders, vectors) = reused.counts();
                assert!(
                    orders > 350 && vectors > 350,
                    "{method}: {orders}, {vectors}"
                );
            }
            let events: Vec<_> = (stats.events.iter())
                .map(|e| (e.time_s.to_bits(), e.component.clone()))
                .collect();
            assert!(events.len() > 60, "{method}: {}", events.len());
            let all = (rows, events, stats.factorizations, stats.solves);
            let first = first.get_or_insert_with(|| all.clone());
            assert!(*first == all, "{method}, {threads} threads");
        }
    }
}
