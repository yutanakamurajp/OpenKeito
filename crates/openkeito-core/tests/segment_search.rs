//! Circuits with one solution in which the iteration for the segments of the
//! piecewise-linear elements does not end by itself: in the dc initialization
//! (E206, #387) and in a stage (E205, #388).

mod common;

use common::run_model;
use serde_json::Value;

/// The value in row `k`: one for all rows, or one for each.
fn in_row(value: &Value, k: usize) -> f64 {
    value.as_f64().unwrap_or_else(|| value[k].as_f64().unwrap())
}

/// Runs a circuit of `data/search_cases.json` with both solvers, or with those
/// that the case names (the rounding differs with the other). Its sources
/// are constant and it starts in its steady state, or it has no capacitance
/// and no inductance, so every row must agree with the one solution of the
/// circuit (over all sets of segments, in rational numbers) to 1e-6 of its
/// largest current, or what the case allows.
fn stays_at_its_solution(name: &str) {
    let cases: Value = serde_json::from_str(include_str!("data/search_cases.json")).unwrap();
    let mut model = cases[name]["model"].clone();
    let currents = cases[name]["currents"].as_object().expect("a case");
    let rows = (currents.values()).map(|i| i.as_array().map_or(1, Vec::len));
    let rows = rows.max().unwrap();
    let all = currents
        .values()
        .flat_map(|i| (0..rows).map(|k| in_row(i, k)));
    let top = all.fold(0.0_f64, |m, i| m.max(i.abs()));
    let within = cases[name]["within"].as_f64().unwrap_or(1e-6);
    let named = cases[name]["solvers"].as_array();
    let solvers = named.map_or(vec!["dense", "sparse"], |s| {
        s.iter().map(|s| s.as_str().unwrap()).collect()
    });
    for solver in solvers {
        model["simulation"]["linear_solver"] = solver.into();
        let r = run_model(&model);
        for (column, value) in currents {
            let k = r.col(column);
            assert!(rows == 1 || rows == r.rows.len());
            for (n, (t, row)) in r.t.iter().zip(&r.rows).enumerate() {
                let value = in_row(value, n);
                assert!(
                    (row[k] - value).abs() <= within * top,
                    "{name}, {solver}, {t:e} s: {column} = {} for {value}",
                    row[k]
                );
            }
        }
    }
}

/// The rated voltage lies on breakpoints of the arresters. The path of the dc
/// initialization goes to and fro over one of them where its solutions are not
/// refined: large resistances hold the poles, and the rounding of the
/// equations moves them by more than the width of the path.
#[test]
fn a_dc_system_at_a_voltage_on_the_breakpoints_starts() {
    stays_at_its_solution("rated_voltage_on_breakpoints");
}

/// The run starts from the last solution of the path. Not refined, it was off
/// by 7e-6 of the largest current here.
#[test]
fn the_solutions_of_the_dc_path_are_refined() {
    stays_at_its_solution("dc_path");
}

/// No segment is ever in doubt, so the bounds do not take in the rounding: it
/// keeps two elements moving for ever, held only by large resistances.
#[test]
fn a_search_without_a_doubt_takes_in_the_rounding_before_it_gives_up() {
    stays_at_its_solution("rounding_without_a_doubt");
}

/// The segments decide which numbers the right-hand side of a node adds up,
/// and its rounding moves a node that large resistances hold: each of two sets
/// of segments gives a solution that lies in the other.
#[test]
fn the_search_keeps_the_rounding_of_the_right_hand_side() {
    stays_at_its_solution("rounding_of_the_right_hand_side");
    stays_at_its_solution("rounding_of_the_right_hand_side_2");
}

/// The nodal equations at t = 0+ are refined too after so many solutions,
/// although no segment was in doubt.
#[test]
fn a_long_search_refines_the_nodal_equations_at_the_start_without_a_doubt() {
    stays_at_its_solution("start_without_a_doubt");
}

/// The bounds still take in the estimate of the rounding where every solution
/// is refined until it settles: without it neither circuit settles. In the
/// second one, wider bounds alone or the refinement alone do not do either.
#[test]
fn a_long_search_keeps_the_estimate_of_the_rounding() {
    stays_at_its_solution("estimate_in_a_long_search");
    stays_at_its_solution("estimate_and_refinement");
}

/// The estimate of the rounding of the equations has a limit, so it can be less
/// than the rounding of the two node voltages, here at 7e12 V: the bounds take
/// in that one too.
#[test]
fn a_long_search_takes_in_the_rounding_of_the_node_voltages() {
    stays_at_its_solution("rounding_of_the_node_voltages");
}

/// One or two steps of refinement, as before the 100th solution, are not
/// enough here.
#[test]
fn a_long_search_refines_until_the_solution_settles() {
    stays_at_its_solution("refined_until_it_settles");
}

/// 12 V behind a diode, and behind that a nonlinear resistor that conducts from
/// 1.5 V on, without a load: no current flows. In solutions that are not
/// refined, rounding sent the diode back and forth between its two states to
/// the end of the path. The nonlinear resistor carries nothing from 0 V to 1.5 V,
/// so the voltage behind it is only known to lie from 10.5 V to 12 V.
#[test]
fn a_diode_without_a_load_settles_on_the_dc_path() {
    let cases: Value = serde_json::from_str(include_str!("data/search_cases.json")).unwrap();
    let r = run_model(&cases["diodes_without_a_load"]["model"]);
    for (column, least, most) in [("V(o)", 12.0, 12.0), ("V(q)", 10.5, 12.0)] {
        let k = r.col(column);
        for row in &r.rows {
            let held = (least - 1e-9..=most + 1e-9).contains(&row[k]);
            assert!(held, "{column} = {}", row[k]);
        }
    }
}
