//! What a stage leaves behind, and goes on with, when an element was in doubt
//! about its segment (`OperatingPoint::Doubtful`), in the probe of a start
//! (`Simulator::common_search`): there a stage goes on after 50 solutions, or
//! at t = 0+ after a second solution without an answer, only for a doubt. An
//! element that answers by a script takes the place of a resistor.

use super::operating_point::MAX_OPERATING_POINT_ITERATIONS;
use super::parts::{Counts, PartError};
use super::*;
use crate::element::{phasor, volt, NonlinearResistor, OperatingPoint, Segmented};
use crate::linalg::{Complex64, Keeping, Stamp};

/// What an element answers to its n-th check, from 1 on.
type Script = fn(usize) -> OperatingPoint;

/// 1 ohm from unknown 1 to gnd that answers by `script`.
struct Scripted {
    checks: usize,
    script: Script,
}

impl Element for Scripted {
    fn name(&self) -> &str {
        "R2"
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        m.add(1, 1, 1.0);
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        volt(x, Some(1))
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        phasor(x, Some(1))
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, _t: f64, _stage: &Stage, _x: &[f64]) -> OperatingPoint {
        self.checks += 1;
        (self.script)(self.checks)
    }
}

/// A piecewise-linear resistor from unknown 1 to gnd that is in doubt at its
/// first check, whatever the solution is.
struct DoubtsFirst {
    checked: bool,
    r: NonlinearResistor,
}

impl Element for DoubtsFirst {
    fn name(&self) -> &str {
        "R2"
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        self.r.stamp(alpha, m);
    }
    fn structure(&self, m: &mut dyn Stamp) {
        self.r.structure(m);
    }
    fn rhs(&self, t: f64, stage: &Stage, b: &mut [f64]) {
        self.r.rhs(t, stage, b);
    }
    fn rhs_keeping(&self, t: f64, stage: &Stage, b: &mut Keeping) {
        self.r.rhs_keeping(t, stage, b);
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.r.current(k, t, stage, x)
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.r.current_phasor(k, omega, x)
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        if std::mem::replace(&mut self.checked, true) {
            self.r.update_operating_point(t, stage, x)
        } else {
            OperatingPoint::Doubtful
        }
    }
    fn segmented(&self) -> Option<&dyn Segmented> {
        self.r.segmented()
    }
    fn segmented_mut(&mut self) -> Option<&mut dyn Segmented> {
        self.r.segmented_mut()
    }
}

/// `stage_of` with a `Scripted` load.
fn stage(start: bool, script: Script) -> (Result<(), PartError>, f64, Lu) {
    let (result, volts, lu, _) = stage_of(start, Box::new(Scripted { checks: 0, script }));
    (result, volts, lu)
}

/// One stage of 6 V behind 1 ohm with `load`, in a probe: how it ends, the
/// voltage at the load, the factors and the counts.
fn stage_of(start: bool, load: Box<dyn Element>) -> (Result<(), PartError>, f64, Lu, Counts) {
    let text = r#"{"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5, "method": "trapezoidal"},
        "components": [
          {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 6.0}},
          {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1.0},
          {"type": "resistor", "name": "R2", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0}]}"#;
    let model = openkeito_model::load_str(text).unwrap().model;
    let mut sim = Simulator::from_model(&model).unwrap();
    sim.elements[2] = load;
    sim.refresh_roles();
    let alpha = 2e6;
    sim.alpha_regular = alpha;
    let boundary = sim.layout.boundary(&sim.elements, alpha);
    sim.boundary_regular = boundary.clone();
    let mut lu = if start {
        Lu::nodal_start(1, &parts::RunStart::First)
    } else {
        Lu::new(1)
    };
    let mut stats = RunStats::default();
    sim.refresh(&mut lu, alpha, 0.0, &mut stats).unwrap();
    let n = sim.labels.len();
    let (mut b, mut x) = (vec![0.0; n], vec![0.0; n]);
    let part = &sim.layout.parts[0];
    let mut run = PartRun {
        part,
        elements: &mut sim.elements,
        lu: &mut lu.parts[0],
        version: &mut sim.versions[0].0,
        boundary: &boundary[0],
        alpha_regular: alpha,
        ports: &part.ports,
        index: 0,
        together: false,
    };
    let stage = Stage {
        alpha,
        c: 0.0,
        time_fraction: 1.0,
        commit: true,
    };
    let mut counts = Counts::default();
    let result = if start {
        run.start_stage(&stage, 0.0, &[], &mut b, &mut x, &mut counts)
    } else {
        run.stage(&stage, 0.0, &[], &mut b, &mut x, &mut counts)
    };
    (result.map(|_| ()), x[1], lu, counts)
}

/// A load that still moves after 50 solutions ends the stage with E205. When
/// it is in doubt only at the last check, that is known after the error, and
/// the run whose probe it was takes half steps (ADR 0023); without a doubt the
/// probe has no answer.
#[test]
fn a_doubt_at_the_last_check_is_known_after_the_error() {
    let moves = |_: usize| OperatingPoint::RhsChanged;
    let last = |check: usize| {
        if check as u64 > MAX_OPERATING_POINT_ITERATIONS {
            OperatingPoint::Doubtful
        } else {
            OperatingPoint::RhsChanged
        }
    };
    let scripts: [(Script, bool); 2] = [(moves, false), (last, true)];
    for (script, doubt) in scripts {
        let (result, _, lu) = stage(false, script);
        let error = result.unwrap_err();
        assert!(matches!(error, PartError::NotConverged { .. }), "{error:?}");
        let sim_error = SimError::NonFinite {
            time_s: 0.0,
            unknown: "the error of the stage".into(),
        };
        let text = r#"{"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-5}, "components": [
            {"type": "resistor", "name": "R", "nodes": ["n", "gnd"], "resistance_ohm": 1.0}]}"#;
        let sim = Simulator::from_model(&openkeito_model::load_str(text).unwrap().model).unwrap();
        match sim.ratio_of_failure(0, &lu.parts[0], sim_error, 0.0) {
            Ok(ratio) => assert!(doubt && ratio == f64::INFINITY),
            Err(_) => assert!(!doubt),
        }
    }
}

/// At t = 0+, where the second solution gives no answer, the stage is solved
/// again after a doubt: the load agrees from its second check on, and half of
/// 6 V lie across it. Without a doubt the stage stops where the run did before
/// (E205).
#[test]
fn a_doubt_at_the_start_goes_on_without_a_second_solution() {
    let doubt_once = |check: usize| match check {
        1 => OperatingPoint::Doubtful,
        _ => OperatingPoint::Consistent,
    };
    let moves_long = |check: usize| {
        if check as u64 > MAX_OPERATING_POINT_ITERATIONS + 1 {
            OperatingPoint::Consistent
        } else {
            OperatingPoint::RhsChanged
        }
    };
    let scripts: [(Script, bool); 2] = [(doubt_once, true), (moves_long, false)];
    for (script, goes_on) in scripts {
        start::tests::give_none(0..usize::MAX);
        start::tests::second_start();
        let (result, volts, _) = stage(true, script);
        let calls = start::tests::calls();
        start::tests::give_none(0..0);
        assert_eq!(calls, 1);
        match result {
            Ok(()) => assert!(goes_on && (volts - 3.0).abs() < 1e-14, "{volts}"),
            Err(e) => {
                assert!(
                    !goes_on && matches!(e, PartError::NotConverged { .. }),
                    "{e:?}"
                )
            }
        }
    }
}

/// Every solution of a stage beyond the first is an iteration, those of the
/// common search after a doubt too. The load takes v below 1 V, 4 v - 3 up to
/// 2 V and 0.1 v + 4.8 above. The first solution, 6 / 2 = 3 V with the line of
/// the first segment, is in doubt, and the search solves three times:
/// 1. the same line again: 3 V, above 2 V, so the last segment is next;
/// 2. (6 - 4.8) / 1.1 = 1.09 V, below 2 V. On the way there from 3 V the
///    co-content is smallest where the load takes the 6 - v of the source, at
///    1.8 V, so the middle segment is next;
/// 3. (6 + 3) / 5 = 1.8 V, inside it.
#[test]
fn the_solutions_of_the_search_after_a_doubt_are_iterations() {
    let points = [[0.0, 0.0], [1.0, 1.0], [2.0, 5.0], [3.0, 5.1]];
    let r = NonlinearResistor::new("R2".into(), Some(1), None, &points);
    let (result, volts, _, counts) = stage_of(false, Box::new(DoubtsFirst { checked: false, r }));
    result.unwrap();
    assert!((volts - 1.8).abs() < 1e-14, "{volts}");
    assert_eq!(counts.iterations, 3);
    assert_eq!(counts.max_iterations, 3);
}
