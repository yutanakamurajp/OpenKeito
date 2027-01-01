//! Iterations that go round (`sim/operating_point.rs`): the start from the steady
//! state and the stages leave out the rounds that come again, and end as they do with
//! all of their solutions (#479).

mod common;

use common::{run_model, try_run, Run};
use serde_json::Value;

fn case(name: &str, solver: &str) -> Value {
    let cases: Value = serde_json::from_str(include_str!("data/rounds_left_out.json")).unwrap();
    let mut model = cases[name].clone();
    model["simulation"]["linear_solver"] = solver.into();
    model
}

/// The voltages of the first row, to 1e-9 of them.
fn starts(r: &Run, expected: &[(&str, f64)]) {
    for (node, value) in expected {
        let k = r.col(&format!("V({node})"));
        let v = r.rows[0][k];
        assert!((v - value).abs() <= 1e-9 * value.abs(), "V({node}) = {v}");
    }
}

/// The iteration starts anew after its 50th and 100th solution, and comes by solutions
/// of before. Taken for a round, they changed where the search on the path began, and
/// this start, which ends without a solution, went on with 758.6 V at n0.
#[test]
fn a_round_does_not_reach_back_over_a_new_start() {
    for solver in ["dense", "sparse"] {
        let error = try_run(&case("restarted", solver)).err().expect("no start");
        let d = error.to_diagnostic();
        assert_eq!(d.code, "E206", "{solver}");
        let end = "the operating points of Z12 did not settle after 177 solutions";
        assert!(d.message.ends_with(end), "{solver}: {}", d.message);
    }
}

/// H holds the loop of L12 and its sense port until the 8th solution, and the iteration
/// goes on without that loop. Its 13th solution and the states after it are those after
/// the 4th, but the equations are others: taken for a round, that ended this start
/// (with the sparse solver) after 109 solutions.
#[test]
fn a_round_does_not_reach_back_over_the_release_of_a_loop() {
    for solver in ["dense", "sparse"] {
        let error = try_run(&case("released", solver)).err().expect("no start");
        let d = error.to_diagnostic();
        assert_eq!(d.code, "E206", "{solver}");
        let end = "the operating points of Z13 did not settle after 159 solutions";
        assert!(d.message.ends_with(end), "{solver}: {}", d.message);
    }
}

/// This start does not settle either, but goes on along the path from breakpoint to
/// breakpoint. Where it is on the path is not among the states compared, so nothing is
/// left out there: with rounds left out it named D9.
#[test]
fn no_round_is_left_out_on_the_path() {
    for solver in ["dense", "sparse"] {
        let error = try_run(&case("path", solver)).err().expect("no start");
        let d = error.to_diagnostic();
        assert_eq!(d.code, "E206", "{solver}");
        let end = "the operating points of Z11 did not settle after 159 solutions";
        assert!(d.message.ends_with(end), "{solver}: {}", d.message);
    }
}

/// Converters on an ungrounded chain of dc sources, whose arrester to gnd holds the
/// pole a0y at the end of its dead band. It goes round in 3 solutions, up to the 50th;
/// all of them took 59 factorizations.
#[test]
fn a_start_leaves_out_the_rounds_of_an_arrester_at_its_breakpoint() {
    for solver in ["dense", "sparse"] {
        let r = run_model(&case("start", solver));
        starts(&r, &[("a0y", -5355.25)]);
        let n = r.stats.factorizations;
        assert!(n <= 30, "{solver}: {n} factorizations");
    }
}

/// Two arresters at their breakpoints: N18 holds an1 at -463.5 V, and N43 holds bn2
/// 2521 V below ap1, which E5 keeps at 0 V. A stage goes round until the common search
/// takes over at the 50th solution; that took 62 factorizations with the dense solver. The solutions left
/// out count as iterations of the stage: they tell how far its search went.
#[test]
fn a_stage_leaves_out_the_rounds_before_the_common_search() {
    for solver in ["dense", "sparse"] {
        let r = run_model(&case("stage", solver));
        starts(
            &r,
            &[("an1_0", -463.5), ("bn2_0", -2521.0), ("bp2_0", 1688.0)],
        );
        let n = r.stats.factorizations;
        assert!(n <= 35, "{solver}: {n} factorizations");
        // With the rounding of the sparse solver the stage settles at once.
        let solved = r.stats.operating_point_iterations;
        let counted = r.stats.max_operating_point_iterations;
        assert!(solved < 40, "{solver}: {solved}");
        assert!(solved < 5 || counted > 50, "{solver}: {counted}");
    }
}
