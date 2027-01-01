//! Piecewise-linear elements in doubt about their segments (#324) in circuits in
//! which rounding alone fixes the node voltages of the nodal equations at
//! t = 0+ (E208). The circuits are in `data/doubt_beside_sums.json`.

mod common;

use common::{run_model, try_run};
use serde_json::Value;

fn circuit(name: &str) -> Value {
    let all: Value = serde_json::from_str(include_str!("data/doubt_beside_sums.json")).unwrap();
    all[name].clone()
}

/// 20.1161 V on two inductors in series with 7 nohm between them, solved by
/// sums at t = 0+. Without a load the voltage between them would be a little
/// above 2.67296 V, the breakpoint of two elements that block below it, and the
/// two hold it there. The current through them is that of the inductors over
/// 1e-6 of a step, some 1e-12 A. Their searches contradict each other; taken for
/// rounding, that gave -36 nA through the first one, at a positive voltage.
#[test]
fn a_doubt_in_a_set_solved_by_sums_does_not_leave_a_wrong_segment() {
    let mut m = circuit("contradicted_in_a_set");
    for method in ["2s-dirk", "trapezoidal"] {
        m["simulation"]["method"] = method.into();
        let r = run_model(&m);
        let row = &r.rows[0];
        let v = row[r.col("V(x0_0)")];
        assert!((v - 2.67296).abs() < 1e-4, "{method}: {v}");
        for name in ["I(DX0_0)", "I(DX0_1)"] {
            let i = row[r.col(name)];
            assert!((0.0..4e-12).contains(&i), "{method}: {name} = {i}");
        }
    }
}

/// Nodes that only large resistances hold at 10 kV, joined by an inductor to a
/// set that sums solve at t = 0+. The search over the nodal equations gives
/// the sums segments to begin with, by bounds that take in all the rounding of
/// these equations: rounding alone fixes the voltages of the set in them. With
/// bounds as narrow as elsewhere it stopped (E205) in about every third order of
/// the components, and so did the run before elements could be in doubt in every
/// fifth.
#[test]
fn the_sums_get_segments_to_begin_with_in_every_order_of_the_components() {
    let mut m = circuit("on_breakpoints_beside_a_set");
    let count = m["components"].as_array().unwrap().len();
    for order in 0..count {
        m["components"].as_array_mut().unwrap().rotate_left(1);
        if let Err(e) = try_run(&m) {
            panic!("order {order}: {e:?}");
        }
    }
}

/// Where only inductances hold a set of nodes, the rounding of the nodal
/// equations at t = 0+ is estimated at up to 1e47 V. A bound of that size let any
/// segments pass, and the first row held 1e35 V. The estimate is good for no more
/// than the distance from a breakpoint at which a search is in doubt.
#[test]
fn an_estimate_of_the_rounding_beyond_any_voltage_lets_no_segment_pass() {
    for name in ["estimate_star_1481", "estimate_star_1045"] {
        match try_run(&circuit(name)) {
            Err(e) => assert_eq!(e.to_diagnostic().code, "E205", "{name}"),
            Ok(r) => {
                let largest = r.rows[0].iter().fold(0.0_f64, |m, v| m.max(v.abs()));
                assert!(largest < 1e6, "{name}: {largest:e}");
            }
        }
    }
}
