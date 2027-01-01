//! Tests of what the solver offers to elements beyond a linear stamp: the
//! iteration of the operating point within a stage, the conditions of the
//! run in `prepare`, and signals read and offered. No component uses them
//! yet, so mock elements take the place of ordinary ones.

use std::sync::{Arc, Mutex};

use super::*;
use crate::element::both_rhs;
use crate::element::{inject, phasor, volt, Node, OperatingPoint, SignalResponse};
use crate::linalg::{Complex64, Stamp};

/// A source E1 of `volts` behind R1 = 1 ohm, feeding R2 from n2 to gnd.
/// Unknowns: V(n1) = 0, V(n2) = 1. R2 is element 2.
fn divider(method: &str, volts: f64) -> Simulator {
    let text = format!(
        r#"{{"format": "openkeito-model", "version": "0.1",
            "simulation": {{"time_step_s": 1e-6, "end_time_s": 1e-5, "method": "{method}"}},
            "components": [
              {{"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {{"type": "dc", "value": {volts}}}}},
              {{"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0}},
              {{"type": "resistor", "name": "R2", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0}}
            ]}}"#
    );
    let model = openkeito_model::load_str(&text).unwrap().model;
    Simulator::from_model(&model).unwrap()
}

/// A resistor R1 = 2 ohm from n1 to gnd and a current source J1 of 0 A into
/// n1, with the control blocks `controls`. Unknown: V(n1) = 0. J1 is
/// element 1.
fn injection(controls: &str) -> Simulator {
    let text = format!(
        r#"{{"format": "openkeito-model", "version": "0.2",
            "simulation": {{"time_step_s": 0.01, "end_time_s": 0.05}},
            "components": [
              {{"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 2.0}},
              {{"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"], "waveform": {{"type": "dc", "value": 0.0}}}}
            ],
            "controls": {controls}}}"#
    );
    let model = openkeito_model::load_str(&text).unwrap().model;
    Simulator::from_model(&model).unwrap()
}

/// The rows of a run and its statistics.
fn run_rows(sim: Simulator) -> (Vec<Vec<f64>>, RunStats) {
    let mut rows = Vec::new();
    let stats = sim
        .run(|_, row| {
            rows.push(row.to_vec());
            Ok(())
        })
        .unwrap();
    (rows, stats)
}

/// A resistor to gnd with a piecewise-linear characteristic: in segment k,
/// which ends at the voltage `segments[k].0`, i = g v + j with
/// (g, j) = (`segments[k].1`, `segments[k].2`). It moves to the segment of
/// the voltage it sees.
struct Piecewise {
    name: String,
    a: Node,
    segments: Vec<(f64, f64, f64)>,
    segment: usize,
}

impl Element for Piecewise {
    fn name(&self) -> &str {
        &self.name
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        let i = self.a.unwrap();
        m.add(i, i, self.segments[self.segment].1);
    }
    both_rhs! {
        fn rhs(&self, _t, _stage, b) {
            inject(b, self.a, None, self.segments[self.segment].2);
        }
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        let (_, g, j) = self.segments[self.segment];
        g * volt(x, self.a) + j
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        phasor(x, self.a)
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, _t: f64, _stage: &Stage, x: &[f64]) -> OperatingPoint {
        let v = volt(x, self.a);
        let k = self.segments.iter().position(|s| v < s.0).unwrap();
        if k == self.segment {
            return OperatingPoint::Consistent;
        }
        let same_slope = self.segments[k].1 == self.segments[self.segment].1;
        self.segment = k;
        if same_slope {
            OperatingPoint::RhsChanged
        } else {
            OperatingPoint::MatrixChanged
        }
    }
}

/// The divider with R2 replaced by a piecewise-linear resistor that starts
/// in `segment`.
fn with_piecewise(volts: f64, segments: &[(f64, f64, f64)], segment: usize) -> Simulator {
    let mut sim = divider("2s-dirk", volts);
    sim.elements[2] = Box::new(Piecewise {
        name: "R2".to_string(),
        a: Some(1),
        segments: segments.to_vec(),
        segment,
    });
    sim.refresh_roles();
    sim
}

/// Continuous characteristic: i = v below 1 V, i = 4 v - 3 from 1 V to 2 V,
/// i = 0.1 v + 4.8 above 2 V.
const THREE_SEGMENTS: [(f64, f64, f64); 3] =
    [(1.0, 1.0, 0.0), (2.0, 4.0, -3.0), (f64::INFINITY, 0.1, 4.8)];

#[test]
fn a_piecewise_linear_resistor_finds_its_segment_in_two_iterations() {
    // With 6 V behind 1 ohm, v = (6 - j) / (1 + g) in segment (g, j):
    // segment 0 gives 3 V, which belongs to segment 2; segment 2 gives
    // 1.2 / 1.1 = 1.09 V, which belongs to segment 1; segment 1 gives
    // 9 / 5 = 1.8 V, which is in it. The exact solution is v = 1.8 V and
    // i = 4 * 1.8 - 3 = 4.2 A = (6 - 1.8) / 1.
    let (rows, stats) = run_rows(with_piecewise(6.0, &THREE_SEGMENTS, 0));
    assert_eq!(rows.len(), 11);
    for row in &rows {
        // Columns: V(n1), V(n2), I(E1), I(R1), I(R2). Rounding only.
        assert!((row[1] - 1.8).abs() < 1e-14, "{row:?}");
        assert!((row[4] - 4.2).abs() < 1e-14, "{row:?}");
        assert!((row[3] - 4.2).abs() < 1e-14, "{row:?}");
    }
    // Both changes happen in the first solution (t = 0+); every later stage
    // starts in the right segment.
    assert_eq!(stats.operating_point_iterations, 2);
    assert_eq!(stats.max_operating_point_iterations, 2);
    // Each change of a slope costs one factorization and one solution more
    // than a run that starts in the right segment.
    let (reference_rows, reference) = rows_of_reference();
    assert_eq!(rows, reference_rows);
    assert_eq!(reference.operating_point_iterations, 0);
    assert_eq!(stats.factorizations, reference.factorizations + 2);
    assert_eq!(stats.solves, reference.solves + 2);
}

fn rows_of_reference() -> (Vec<Vec<f64>>, RunStats) {
    run_rows(with_piecewise(6.0, &THREE_SEGMENTS, 1))
}

#[test]
fn a_change_of_the_right_hand_side_alone_does_not_factorize_again() {
    // Two segments of the same slope: i = v below 1 V, i = v + 1 above.
    // Segment 0 gives 6 / 2 = 3 V, segment 1 gives (6 - 1) / 2 = 2.5 V.
    let segments = [(1.0, 1.0, 0.0), (f64::INFINITY, 1.0, 1.0)];
    let (rows, stats) = run_rows(with_piecewise(6.0, &segments, 0));
    for row in &rows {
        assert!((row[1] - 2.5).abs() < 1e-14, "{row:?}");
    }
    let (_, reference) = run_rows(with_piecewise(6.0, &segments, 1));
    assert_eq!(stats.operating_point_iterations, 1);
    assert_eq!(stats.factorizations, reference.factorizations);
    assert_eq!(stats.solves, reference.solves + 1);
}

#[test]
fn operating_points_that_do_not_converge_end_in_e205() {
    // With 5 V, segment 0 gives 2.5 V (segment 2) and segment 2 gives
    // 0.2 / 1.1 = 0.18 V (segment 0): moving to the segment of the solution
    // goes back and forth for ever.
    let sim = with_piecewise(5.0, &THREE_SEGMENTS, 0);
    let (stats, result) = sim.run_with_stats(|_, _| Ok(()));
    let err = result.unwrap_err();
    match &err {
        SimError::OperatingPointNotConverged {
            time_s,
            components,
            iterations,
        } => {
            // The first solution, at t = 0+.
            assert!(*time_s < 1e-6);
            assert_eq!(components, &["R2"]);
            assert_eq!(*iterations, MAX_OPERATING_POINT_ITERATIONS);
        }
        other => panic!("unexpected error {other:?}"),
    }
    // One solution, and one more for every iteration; then as many iterations
    // from the second solution at t = 0+, each refined at least once.
    let first = 1 + MAX_OPERATING_POINT_ITERATIONS;
    assert!(stats.solves >= first + 2 * first, "{}", stats.solves);
    let d = err.to_diagnostic();
    assert_eq!(d.code, "E205");
    assert_eq!(d.path, "R2");
    assert!(d.message.contains("R2"));
    assert!(d.hint.contains("time_step_s"));
}

#[test]
fn no_factors_are_left_where_the_operating_points_did_not_settle() {
    // The circuit of the test above. Whoever drops its E205 gets it again with
    // the next solution, not the factors of a segment that was left; a matrix
    // that is asked for ends that.
    let mut sim = with_piecewise(5.0, &THREE_SEGMENTS, 0);
    let stage = Stages::new(sim.method, sim.h).regular[0];
    sim.boundary_regular = sim.layout.boundary(&sim.elements, stage.alpha);
    let mut lu = parts::Lu::new(1);
    let mut counts = Counts::default();
    let n = sim.labels.len();
    let (mut b, mut x) = (vec![0.0; n], vec![0.0; n]);
    let mut run = parts::PartRun {
        part: &sim.layout.parts[0],
        elements: &mut sim.elements[..],
        lu: &mut lu.parts[0],
        version: &mut sim.versions[0].0,
        boundary: &sim.boundary_regular[0],
        alpha_regular: sim.alpha_regular,
        index: 0,
        ports: &sim.layout.parts[0].ports,
        together: true,
    };
    run.refresh(stage.alpha, 0.0, &mut counts).unwrap();
    let unsettled = |e| matches!(e, Some(parts::PartError::NotConverged { .. }));
    let first = run.stage(&stage, 0.0, &[], &mut b, &mut x, &mut counts);
    assert!(unsettled(first.err()));
    let solves = counts.solves;
    let next = run.stage(&stage, 0.0, &[], &mut b, &mut x, &mut counts);
    assert!(unsettled(next.err()));
    assert_eq!(counts.solves, solves);
    run.refresh(stage.alpha, 0.0, &mut counts).unwrap();
    assert!(run.lu.active().is_ok());
}

/// 100 V - 1 ohm - La - x - 1 mohm - y - Lb - 50 ohm: at t = 0+ no current
/// has built up, and V(x) = 100 Lb / (La + Lb) = 70 V. A vccs of 0.1 S takes
/// V(x) to R2, from z to gnd, as a current of 7 A. The interval of t = 0+ is
/// 1e-15 s: the conductances eps / L beside the 1000 S of the resistance are
/// 0.6 and 1.4 times the last digit of 1000, and only the sums of the node
/// equations (ADR 0017) give V(x).
fn weak_pair(method: &str, solver: &str, r2: &str) -> Simulator {
    let digit = 1000.0 * f64::EPSILON / 2.0;
    let (la, lb) = (1e-15 / (1.4 * digit), 1e-15 / (0.6 * digit));
    let text = format!(
        r#"{{"format": "openkeito-model", "version": "0.24",
            "simulation": {{"time_step_s": 1e-9, "end_time_s": 1e-8, "method": "{method}", "linear_solver": "{solver}"}},
            "components": [
              {{"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"], "waveform": {{"type": "dc", "value": 100.0}}}},
              {{"type": "resistor", "name": "Rs", "nodes": ["s", "a"], "resistance_ohm": 1.0}},
              {{"type": "inductor", "name": "La", "nodes": ["a", "x"], "inductance_h": {la}}},
              {{"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-3}},
              {{"type": "inductor", "name": "Lb", "nodes": ["y", "b"], "inductance_h": {lb}}},
              {{"type": "resistor", "name": "Rl", "nodes": ["b", "gnd"], "resistance_ohm": 50.0}},
              {{"type": "vccs", "name": "G", "control": ["x", "gnd"], "output": ["gnd", "z"], "transconductance_s": 0.1}},
              {{"name": "R2", "nodes": ["z", "gnd"], {r2}}}
            ],
            "outputs": [{{"type": "node_voltage", "node": "x"}}, {{"type": "node_voltage", "node": "z"}}]}}"#
    );
    let model = openkeito_model::load_str(&text).unwrap().model;
    Simulator::from_model(&model).unwrap()
}

/// `weak_pair` with a piecewise-linear R2 that starts in segment 0.
fn fed_by_a_weak_pair(method: &str, solver: &str, segments: &[(f64, f64, f64)]) -> Simulator {
    let mut sim = weak_pair(
        method,
        solver,
        r#""type": "resistor", "resistance_ohm": 1.0"#,
    );
    let z = sim.labels.iter().position(|l| l == "V(z)").unwrap();
    let r2 = sim.elements.iter().position(|e| e.name() == "R2").unwrap();
    sim.elements[r2] = Box::new(Piecewise {
        name: "R2".to_string(),
        a: Some(z),
        segments: segments.to_vec(),
        segment: 0,
    });
    sim.refresh_roles();
    sim
}

#[test]
fn a_part_solved_by_sums_does_not_settle_on_the_nodal_equations() {
    // i = v below `end`, i = v + 0.2 above: no voltage gives a current
    // between `end` and `end` + 0.2. With 7 A and `end` = 6.9 V segment 0
    // gives 7 V (segment 1), and segment 1 gives 6.8 V (segment 0), for ever:
    // nothing agrees with the solution, and the run has to stop at t = 0+. The
    // nodal equations settle, on a V(x) that rounding alone fixes, and must
    // not end the stage.
    let gap = |end: f64| [(end, 1.0, 0.0), (f64::INFINITY, 1.0, 0.2)];
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut rows = Vec::new();
            let result = fed_by_a_weak_pair(method, solver, &gap(6.9)).run(|_, row| {
                rows.push(row.to_vec());
                Ok(())
            });
            assert!(rows.is_empty(), "{method}, {solver}: {rows:?}");
            match result.unwrap_err() {
                SimError::OperatingPointNotConverged {
                    time_s, components, ..
                } => {
                    assert!(time_s < 1e-12, "{method}, {solver}: {time_s}");
                    assert_eq!(components, ["R2"], "{method}, {solver}");
                }
                other => panic!("{method}, {solver}: {other:?}"),
            }
            // With the gap elsewhere the same circuit has a solution, 7 A in
            // segment 1. The currents stay below 100 V x 10 ns / 21 mH = 0.05 mA:
            // the resistances take less than 5 mV.
            let (rows, _) = run_rows(fed_by_a_weak_pair(method, solver, &gap(5.0)));
            for row in &rows {
                assert!((row[0] - 70.0).abs() < 5e-3, "{method}, {solver}: {row:?}");
                assert!((row[1] - 6.8).abs() < 5e-4, "{method}, {solver}: {row:?}");
            }
        }
    }
}

/// A run in which the calls `none` of the second solution at t = 0+ give no
/// solution: its rows, how it ended, and the number of calls.
#[allow(clippy::type_complexity)]
fn without_second(
    sim: Simulator,
    none: std::ops::Range<usize>,
) -> (Vec<Vec<f64>>, Result<(), SimError>, usize) {
    super::start::tests::give_none(none);
    let mut rows = Vec::new();
    let result = sim.run(|_, row| {
        rows.push(row.to_vec());
        Ok(())
    });
    let calls = super::start::tests::calls();
    super::start::tests::give_none(0..0);
    (rows, result.map(|_| ()), calls)
}

#[test]
fn a_part_solved_by_sums_never_ends_a_stage_with_the_nodal_equations() {
    // V(x) = 70 V whatever R2 does, and R2 takes 7 A. Once sums have solved the
    // part, any one call of the second solution gives nothing, or all from one
    // on: the run has these values or stops at t = 0+, because rounding alone
    // fixes V(x) in the nodal equations.
    type Build = fn(&str, &str) -> Simulator;
    let circuits: [(Build, f64); 3] = [
        (
            |m, s| fed_by_a_weak_pair(m, s, &[(f64::INFINITY, 1.0, 0.0)]),
            7.0,
        ),
        (
            |m, s| fed_by_a_weak_pair(m, s, &[(5.0, 1.0, 0.0), (f64::INFINITY, 1.0, 0.2)]),
            6.8,
        ),
        // 1 A at 1 V, 9 A at 2 V, 9.1 A at 3 V: from the segment at 0 V to the last (7 V)
        // and back (-18 V) for ever, until the common search finds the solution
        // between them, 1 V + 6 A / 8 S.
        (
            |m, s| {
                let table = r#""type": "nonlinear_resistor", "characteristic": {"type": "table",
                    "voltage_v": [0.0, 1.0, 2.0, 3.0], "current_a": [0.0, 1.0, 9.0, 9.1]}"#;
                weak_pair(m, s, table)
            },
            1.75,
        ),
    ];
    for (build, volts) in circuits {
        for method in ["2s-dirk", "trapezoidal"] {
            for solver in ["dense", "sparse"] {
                let check = |none: std::ops::Range<usize>| {
                    let what = format!("{method}, {solver}, {volts} V, {none:?}");
                    let (rows, result, calls) = without_second(build(method, solver), none);
                    for row in &rows {
                        assert!((row[0] - 70.0).abs() < 5e-3, "{what}: {row:?}");
                        assert!((row[1] - volts).abs() < 5e-4, "{what}: {row:?}");
                    }
                    if let Err(e) = &result {
                        assert!(rows.is_empty(), "{what}: {rows:?}");
                        let e = e.to_diagnostic();
                        assert!(e.code == "E205" || e.code == "E208", "{what}: {e:?}");
                    }
                    (result.is_ok(), calls)
                };
                let (completed, calls) = check(0..0);
                assert!(completed && calls > 0, "{method}, {solver}, {volts} V");
                assert!(!check(0..usize::MAX).0, "{method}, {solver}, {volts} V");
                // The last calls can be those of the trial of the start, a run
                // of its own that may fail.
                for from in 0..calls {
                    check(from..from + 1);
                    check(from..usize::MAX);
                }
            }
        }
    }
}

#[test]
fn a_part_solved_by_sums_is_known_in_a_trial_over_a_wider_interval() {
    // Behind a line from s, a vccs cancels 10 ohm, 5 ohm and C / eps of a
    // capacitor at the first interval of t = 0+ only, down to the rounding of
    // the three: its second solution is singular there for some C, after the
    // sums have solved the weak pair, and t = 0+ is solved again over a wider
    // interval (W222). Under 2S-DIRK each trial asks once for the second
    // solution of the pair, and only the first of all comes before the part is
    // known. Where the next gives nothing the run stops.
    let build = |farads: f64| {
        let siemens = 0.1 + 0.2 + farads / 1e-15;
        let line = r#""length_km": 60.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}"#;
        let more = format!(
            r#""type": "resistor", "resistance_ohm": 1.0}},
              {{"type": "bergeron_line", "name": "T", "nodes": [["s"], ["p"]], {line}}},
              {{"type": "resistor", "name": "Rp", "nodes": ["p", "gnd"], "resistance_ohm": 300.0}},
              {{"type": "resistor", "name": "Ra", "nodes": ["n", "gnd"], "resistance_ohm": 10.0}},
              {{"type": "resistor", "name": "Rb", "nodes": ["n", "gnd"], "resistance_ohm": 5.0}},
              {{"type": "vccs", "name": "Gn", "control": ["n", "gnd"], "output": ["gnd", "n"],
                "transconductance_s": {siemens}}},
              {{"type": "capacitor", "name": "C", "nodes": ["n", "gnd"], "capacitance_f": {farads}"#
        );
        weak_pair("2s-dirk", "dense", &more)
    };
    let mut known = 0;
    for k in 1..=40 {
        let farads = 7e-17 * k as f64;
        let (rows, result, calls) = without_second(build(farads), 0..0);
        if result.is_err() || calls == 0 {
            continue;
        }
        known += 1;
        assert!((rows[0][0] - 70.0).abs() < 5e-3, "{farads} F");
        let (rows, result, _) = without_second(build(farads), 0..usize::MAX);
        assert!(rows.is_empty(), "{farads} F: {:?}", rows[0]);
        assert_eq!(result.unwrap_err().to_diagnostic().code, "E208");
    }
    assert!(known > 0);
}

#[test]
fn a_dropped_trial_of_the_start_leaves_no_warning_of_its_solution() {
    // Two circuits of their own. In the second, as above, the second solution is
    // singular at the first interval of t = 0+ for some C, and t = 0+ is solved again
    // over a wider one (W222). In that first trial nothing confirms the solution of the
    // first circuit; in the trial that is taken the second solution does. W226 told of the
    // dropped trial. Where nothing confirms the solution that is taken, it does so.
    let run = |farads: f64, none: std::ops::Range<usize>| {
        let siemens = 0.1 + 0.2 + farads / 1e-15;
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.24",
                "simulation": {{"time_step_s": 1e-9, "end_time_s": 1e-8, "method": "2s-dirk", "linear_solver": "dense"}},
                "components": [
                  {{"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {{"type": "dc", "value": 1.0}}}},
                  {{"type": "resistor", "name": "R", "nodes": ["s", "gnd"], "resistance_ohm": 1.0}},
                  {{"type": "resistor", "name": "Ra", "nodes": ["n", "gnd"], "resistance_ohm": 10.0}},
                  {{"type": "resistor", "name": "Rb", "nodes": ["n", "gnd"], "resistance_ohm": 5.0}},
                  {{"type": "vccs", "name": "Gn", "control": ["n", "gnd"], "output": ["gnd", "n"],
                    "transconductance_s": {siemens}}},
                  {{"type": "capacitor", "name": "C", "nodes": ["n", "gnd"], "capacitance_f": {farads}}}
                ],
                "outputs": [{{"type": "node_voltage", "node": "s"}}]}}"#
        );
        let model = openkeito_model::load_str(&text).unwrap().model;
        let sim = Simulator::from_model(&model).unwrap();
        super::start::tests::give_none(none);
        super::start::tests::second_start();
        let result = sim.run(|_, _| Ok(()));
        let calls = super::start::tests::calls();
        super::start::tests::give_none(0..0);
        let codes = |stats: RunStats| stats.warnings.iter().map(|w| w.code).collect::<Vec<_>>();
        (result.map(codes).unwrap(), calls)
    };
    let mut widened = 0;
    for k in 1..=40 {
        let farads = 7e-17 * k as f64;
        // Four calls: both circuits in the first trial and in the one that is taken.
        if run(farads, 0..0) != (vec!["W222"], 4) {
            continue;
        }
        widened += 1;
        assert_eq!(run(farads, 0..1).0, ["W222"], "{farads} F");
        let taken = run(farads, 2..3).0;
        assert_eq!(taken, ["W222", "W226"], "{farads} F");
    }
    assert!(widened > 0);
}

#[test]
fn a_circuit_without_such_elements_is_not_iterated() {
    let sim = divider("2s-dirk", 6.0);
    assert!(sim.operating_points.is_empty());
    assert!(sim.signal_readers.is_empty());
    assert_eq!(sim.element_signals().count(), 0);
    let (_, stats) = run_rows(sim);
    assert_eq!(stats.operating_point_iterations, 0);
    assert_eq!(stats.max_operating_point_iterations, 0);
    // t = 0+, its second solution, the regular matrix; t = 0+, the second
    // solution with one refinement, and two stages for each of 10 steps.
    assert_eq!(stats.factorizations, 3);
    assert_eq!(stats.solves, 23);
}

/// A 1 S conductance to gnd that keeps what `prepare` received.
struct Recorder {
    a: Node,
    seen: Arc<Mutex<Option<Stages>>>,
}

impl Element for Recorder {
    fn name(&self) -> &str {
        "R2"
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        *self.seen.lock().unwrap() = Some(stages.clone());
        Ok(())
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        let i = self.a.unwrap();
        m.add(i, i, 1.0);
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        volt(x, self.a)
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        phasor(x, self.a)
    }
}

#[test]
fn prepare_receives_the_time_step_and_the_stages_of_the_method() {
    let seen = |method: &str| {
        let seen = Arc::new(Mutex::new(None));
        let mut sim = divider(method, 6.0);
        sim.elements[2] = Box::new(Recorder {
            a: Some(1),
            seen: seen.clone(),
        });
        sim.run(|_, _| Ok(())).unwrap();
        let stages: Stages = seen.lock().unwrap().take().expect("prepare was called");
        stages
    };
    let fractions =
        |stages: &[Stage]| -> Vec<f64> { stages.iter().map(|s| s.time_fraction).collect() };
    let gamma = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

    let dirk = seen("2s-dirk");
    assert_eq!(dirk.time_step_s, 1e-6);
    assert_eq!(dirk.method, Method::TwoStageDirk);
    assert_eq!(fractions(&dirk.regular), [gamma, 1.0]);
    assert_eq!(fractions(&dirk.after_event), [gamma, 1.0]);
    assert_eq!(fractions(&dirk.half_steps), [0.5, 1.0]);
    assert_eq!(dirk.alphas()[0], 1.0 / (gamma * 1e-6));

    let trapezoidal = seen("trapezoidal");
    assert_eq!(trapezoidal.method, Method::Trapezoidal);
    assert_eq!(fractions(&trapezoidal.regular), [1.0]);
    assert_eq!(fractions(&trapezoidal.after_event), [0.5, 1.0]);
    assert_eq!(trapezoidal.alphas()[0], 2.0 / 1e-6);
    // The solutions at t = 0+ cover a negligible interval.
    assert_eq!(trapezoidal.initial.len(), 2);
    assert!((trapezoidal.initial_interval - 1e-12).abs() < 1e-24);
}

/// A current source into `b` whose value is the signal `signal`, held over
/// each step.
struct Controlled {
    b: Node,
    signal: usize,
    held: f64,
}

impl Element for Controlled {
    fn name(&self) -> &str {
        "J1"
    }
    fn stamp(&self, _alpha: f64, _m: &mut dyn Stamp) {}
    both_rhs! {
        fn rhs(&self, _t, _stage, b) {
            inject(b, None, self.b, self.held);
        }
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, _x: &[f64]) -> f64 {
        self.held
    }
    fn current_phasor(&self, _k: usize, _omega: f64, _x: &[Complex64]) -> Complex64 {
        Complex64::ZERO
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        if signals[self.signal] == self.held {
            return SignalResponse::Unchanged;
        }
        self.held = signals[self.signal];
        SignalResponse::ValueChanged
    }
}

fn with_controlled(controls: &str) -> Simulator {
    let mut sim = injection(controls);
    sim.elements[1] = Box::new(Controlled {
        b: Some(0),
        signal: 0,
        held: 0.0,
    });
    sim.refresh_roles();
    assert_eq!(sim.signal_readers, [1]);
    sim
}

#[test]
fn a_signal_read_by_an_element_acts_over_the_next_step() {
    // The carrier is u(t) = 2 t for t < 0.5 s. The value read at grid point
    // k holds over step k, so the row at t_k shows 2 ohm * u(t_k - h).
    let controls = r#"[{"type": "triangle_wave", "name": "u", "frequency_hz": 1.0}]"#;
    let (rows, stats) = run_rows(with_controlled(controls));
    let h = 0.01;
    assert_eq!(rows.len(), 6);
    for (k, row) in rows.iter().enumerate() {
        // Columns: V(n1), I(R1), I(J1), S(u).
        let held = if k == 0 {
            0.0
        } else {
            2.0 * (k - 1) as f64 * h
        };
        assert!((row[0] - 2.0 * held).abs() < 1e-14, "row {k}: {row:?}");
        assert!((row[2] - held).abs() < 1e-14, "row {k}: {row:?}");
        assert!(
            (row[3] - 2.0 * k as f64 * h).abs() < 1e-14,
            "row {k}: {row:?}"
        );
    }
    // A change of a value is not a switching action.
    assert!(stats.events.is_empty());
}

#[test]
fn a_value_read_at_t_0_is_in_the_first_row() {
    // The controls give u = 3 at t = 0; t = 0+ is solved again with it.
    let controls = r#"[{"type": "constant", "name": "u", "value": 3.0}]"#;
    let (rows, stats) = run_rows(with_controlled(controls));
    for row in &rows {
        assert!((row[0] - 6.0).abs() < 1e-14, "{row:?}");
    }
    // t = 0+ twice, each with a second solution and one refinement, then two
    // stages for each of 5 steps.
    assert_eq!(stats.solves, 16);
    assert!(stats.events.is_empty());
}

/// An element without a stamp that counts the steps it was advanced by and
/// offers the count as signals.
struct Counter {
    steps: u32,
}

impl Element for Counter {
    fn name(&self) -> &str {
        "J1"
    }
    fn stamp(&self, _alpha: f64, _m: &mut dyn Stamp) {}
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, _x: &[f64]) -> f64 {
        0.0
    }
    fn current_phasor(&self, _k: usize, _omega: f64, _x: &[Complex64]) -> Complex64 {
        Complex64::ZERO
    }
    fn advance(&mut self, stage: &Stage, _x: &[f64]) {
        if stage.commit {
            self.steps += 1;
        }
    }
    fn signal_names(&self) -> Vec<String> {
        vec!["count".to_string(), "negative".to_string()]
    }
    fn signal(&self, k: usize) -> f64 {
        [1.0, -1.0][k] * self.steps as f64
    }
}

#[test]
fn an_element_offers_internal_quantities_as_named_signals() {
    let mut sim = injection("[]");
    sim.elements[1] = Box::new(Counter { steps: 0 });
    sim.refresh_roles();
    let names: Vec<&str> = sim.element_signals().collect();
    assert_eq!(names, ["J1.count", "J1.negative"]);
    // At t = 0 the signals have their initial values.
    assert_eq!(sim.element_signal(0), 0.0);
    let mut stats = RunStats::default();
    let mut sink = |_: f64, _: &[f64]| Ok(());
    sim.run_loop(&mut sink, &mut stats).unwrap();
    // After the run they belong to the last grid point: 5 steps.
    assert_eq!(stats.steps, 5);
    assert_eq!(sim.element_signal(0), 5.0);
    assert_eq!(sim.element_signal(1), -5.0);
}

#[test]
fn the_trial_solution_for_the_diode_states_is_iterated_too() {
    // The divider with a blocking diode across the piecewise-linear
    // resistor (cathode at n2). A diode makes the run settle the diode
    // states at t = 0 with a trial solution; the segment is found there, so
    // the diode is judged on 1.8 V and not on the 3 V of the first guess.
    let text = r#"{"format": "openkeito-model", "version": "0.2",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5},
        "components": [
          {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 6.0}},
          {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0},
          {"type": "resistor", "name": "R2", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0},
          {"type": "diode", "name": "D1", "nodes": ["gnd", "n2"]}
        ]}"#;
    let model = openkeito_model::load_str(text).unwrap().model;
    let mut sim = Simulator::from_model(&model).unwrap();
    sim.elements[2] = Box::new(Piecewise {
        name: "R2".to_string(),
        a: Some(1),
        segments: THREE_SEGMENTS.to_vec(),
        segment: 0,
    });
    sim.refresh_roles();
    let (rows, stats) = run_rows(sim);
    for row in &rows {
        // The blocking resistance of 1e6 ohm takes 1.8 uA: v moves by
        // 1.8e-6 / 5 S.
        assert!((row[1] - 1.8).abs() < 1e-6, "{row:?}");
    }
    assert!(stats.events.is_empty());
    // One trial solution, in which both changes of the segment happen.
    assert_eq!(stats.resolves, 1);
    assert_eq!(stats.operating_point_iterations, 2);
}

#[test]
fn a_measurement_reads_the_signal_of_an_element_at_the_grid_point() {
    // No component offers signals yet, so a measurement of a node voltage
    // is pointed at the first signal of the mock element by hand: the block
    // then gives the count of the steps taken up to each grid point.
    let controls = r#"[{"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n1"}}]"#;
    let mut sim = injection(controls);
    sim.elements[1] = Box::new(Counter { steps: 0 });
    sim.refresh_roles();
    sim.measurements[0].clear();
    sim.measured_signals = vec![(0, 0)];
    let (rows, _) = run_rows(sim);
    for (k, row) in rows.iter().enumerate() {
        // Columns: V(n1), I(R1), I(J1), S(m).
        assert_eq!(row[3], k as f64, "row {k}");
    }
}

/// In place of a line: a capacitance to gnd at either end, at 0 V. Its entries
/// in the matrices of the parts depend on the stage coefficient.
struct Shunts(f64);

impl Element for Shunts {
    fn name(&self) -> &str {
        "LINE"
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        m.add(0, 0, alpha * self.0);
        m.add(1, 1, alpha * self.0);
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, _x: &[f64]) -> f64 {
        0.0
    }
    fn current_phasor(&self, _k: usize, _omega: f64, _x: &[Complex64]) -> Complex64 {
        Complex64::ZERO
    }
    fn decoupled_ends(&self) -> Option<[Vec<usize>; 2]> {
        Some([vec![0], vec![1]])
    }
}

#[test]
fn the_second_solution_at_t_0_reads_the_links_of_its_own_interval() {
    // 1 V behind 1 ohm onto 1 uF: 1e-6 V at t = 0+, over eps = 1e-12 s. With
    // the entries of the regular stages it would be 0.2 to 0.3 V.
    for method in ["2s-dirk", "trapezoidal"] {
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.16",
                "simulation": {{"time_step_s": 1e-6, "end_time_s": 1e-6, "method": "{method}",
                    "partitioning": "every_line"}},
                "components": [
                  {{"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {{"type": "dc", "value": 1.0}}}},
                  {{"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0}},
                  {{"type": "bergeron_line", "name": "LINE", "nodes": [["n2"], ["n3"]], "length_km": 1.0,
                    "per_km": {{"type": "matrix", "resistance_ohm_per_km": [[0.1]],
                      "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[12e-9]]}}}},
                  {{"type": "resistor", "name": "R2", "nodes": ["n3", "gnd"], "resistance_ohm": 1.0}}
                ],
                "outputs": [{{"type": "node_voltage", "node": "n2"}}]}}"#
        );
        let model = openkeito_model::load_str(&text).unwrap().model;
        let mut sim = Simulator::from_model(&model).unwrap();
        let link = sim.layout.links_from;
        assert_eq!(sim.layout.links.len(), 1);
        sim.elements[link] = Box::new(Shunts(1e-6));
        let (rows, _) = run_rows(sim);
        assert!((rows[0][0] - 1e-6).abs() < 1e-11, "{method}: {:?}", rows[0]);
    }
}
