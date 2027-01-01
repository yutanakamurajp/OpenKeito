//! Stages in which the searches of the piecewise-linear elements for
//! themselves do not end (E205 before the common search, `sim/segments.rs`).

mod common;

use common::run_model;
use openkeito_core::Simulator;
use openkeito_model::Diagnostic;
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

/// 1 mohm above 0 V, 10 Mohm below.
fn kink(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
        "characteristic": {"type": "table", "voltage_v": [-1.0, 0.0, 1.0],
            "current_a": [-1e-7, 0.0, 1e3]}})
}

fn dc(name: &str, a: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"],
        "waveform": {"type": "dc", "value": volts}})
}

fn model(method: &str, solver: &str, h: f64, components: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.19",
        "simulation": {"time_step_s": h, "end_time_s": 20.0 * h, "method": method,
            "initialization": "none", "linear_solver": solver},
        "components": components})
}

/// The circuit of `three_coupled_elements_settle_where_moving_all_of_them_goes_around`.
fn coupled_kinks() -> Vec<Value> {
    let (rg, e) = ([5.0, 10.0, 20.0], [-100.0, 35.0, -30.0]);
    let loops = [(20.0, [4.0, -2.0, 0.2]), (1.0, [-10.0, 1.0, -5.0])];
    let mut c = Vec::new();
    for k in 0..3 {
        let (s, n) = (format!("s{k}"), format!("n{k}"));
        c.push(dc(&format!("E{k}"), &s, e[k]));
        c.push(resistor(&format!("Rg{k}"), &s, &n, rg[k]));
        c.push(kink(&format!("D{k}"), &n, "gnd"));
    }
    for (j, (r, w)) in loops.iter().enumerate() {
        let mut last = "gnd".to_string();
        for (k, w) in w.iter().enumerate() {
            let next = format!("t{j}_{k}");
            c.push(json!({"type": "vcvs", "name": format!("T{j}_{k}"),
                "control": [format!("n{k}"), "gnd"], "output": [next, last],
                "gain_v_per_v": w}));
            last = next;
        }
        for (k, w) in w.iter().enumerate() {
            let next = format!("x{j}_{k}");
            c.push(
                json!({"type": "cccs", "name": format!("F{j}_{k}"), "sense": [last, next],
                "output": [format!("n{k}"), "gnd"], "gain_a_per_a": w}),
            );
            last = next;
        }
        c.push(resistor(&format!("RL{j}"), &last, "gnd", *r));
    }
    c
}

/// Three nodes, each with a source behind a resistance and a kink to gnd,
/// coupled by two loops of ideal transformers (a vcvs and a cccs each). Seen
/// from the kinks the rest is the conductance matrix diag(1/Rg) + sum of
/// w w^T / R, symmetric and positive definite, so the solution is unique.
/// Moving every kink to the segment of the solution goes around three sets
/// for ever, without any rounding. The expected values are those of the one
/// set of the eight that agrees with its own solution, in rational numbers.
#[test]
fn three_coupled_elements_settle_where_moving_all_of_them_goes_around() {
    let c = coupled_kinks();
    let expected = [
        ("V(n0)", -2.020365925052e-01),
        ("V(n1)", 1.439149349999e-03),
        ("V(n2)", 8.406535101340e-03),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let r = run_model(&model(method, solver, 1e-5, c.clone()));
            for (name, value) in expected {
                let k = r.col(name);
                for row in &r.rows {
                    assert!(
                        (row[k] - value).abs() <= 1e-9 * f64::abs(value),
                        "{method}, {solver}: {name} = {} for {value}",
                        row[k]
                    );
                }
            }
        }
    }
}

/// The same beside 1 mohm between two inductances, which the source E0 joins
/// to the kinks: E208 refuses the matrix of t = 0+, whose solution then comes
/// from the sums of node equations (ADR 0017). The common search looks for the
/// segments in the nodal equations; the solution with them has to be that of
/// the sums again. The ideal source keeps the two apart: the kinks have the
/// values of above, and the pair divides -100 V by 3 mH and 2 mH, less what the
/// current of at most 100 V x 20 ns / 5 mH = 0.4 mA makes in 50 ohm.
#[test]
fn coupled_elements_settle_beside_nodes_that_need_the_sums() {
    let inductor = |name: &str, a: &str, b: &str, henries: f64| json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries});
    let mut c = coupled_kinks();
    c.extend([
        inductor("La", "s0", "x", 3e-3),
        resistor("Rm", "x", "y", 1e-3),
        inductor("Lb", "y", "b", 2e-3),
        resistor("Rl", "b", "gnd", 50.0),
    ]);
    let expected = [
        ("V(n0)", -2.020365925052e-01),
        ("V(n1)", 1.439149349999e-03),
        ("V(n2)", 8.406535101340e-03),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let r = run_model(&model(method, solver, 1e-9, c.clone()));
            for (name, value) in expected {
                let k = r.col(name);
                for row in &r.rows {
                    assert!(
                        (row[k] - value).abs() <= 1e-9 * f64::abs(value),
                        "{method}, {solver}: {name} = {} for {value}",
                        row[k]
                    );
                }
            }
            for row in &r.rows {
                let v = row[r.col("V(x)")];
                assert!((v + 40.0).abs() < 0.013, "{method}, {solver}: V(x) = {v}");
            }
        }
    }
}

/// The same with a machine: its phase a hangs on n0 and its phase b on the pair
/// x, y. The kinks go around, so neither the nodal equations nor the sums settle
/// before the common search has found the segments, and that search leaves the
/// machine with what rounding alone fixed in the nodal equations. The machine
/// has to forget it: the last move of its guess, tiny there, would otherwise
/// pass the first change that the sums ask for (below 1e-6 per unit) as
/// rounding, and at t = 0+ the difference of its subtransient inductances makes
/// a voltage of 23 mV of it.
///
/// At t = 0 the machine is unloaded, the rotor stands with its q axis on phase
/// a, and no inductance carries a current. So V(b1.a) = V(n0) (the kinks as
/// above), V(b1.c) = 0, and V(x) follows from the derivatives of the currents
/// into x: (E - V(x)) / La = V(x) / Lb + di_b/dt, with di_b/dt from the voltages
/// across Lq'' (along phase a), Ld'' (across it) and L0 = Ll.
#[test]
fn a_machine_forgets_what_the_common_search_told_it() {
    let (line_volts, va, omega) = (1.0_f64, 0.01, 100.0 * std::f64::consts::PI);
    let (e, la, lb) = (100.0, 0.03, 0.02);
    let mut c = coupled_kinks();
    c.extend([
        json!({"type": "synchronous_machine", "name": "M", "bus": "b1",
            "rated_power_mva": va * 1e-6, "rated_voltage_kv": line_volts * 1e-3,
            "frequency_hz": 50.0, "xd_pu": 1.8, "xq_pu": 1.7, "xd_transient_pu": 0.3,
            "xq_transient_pu": 0.55, "xd_subtransient_pu": 0.2, "xq_subtransient_pu": 0.25,
            "xl_pu": 0.15, "ra_pu": 0.003, "td0_transient_s": 8.0, "td0_subtransient_s": 0.03,
            "tq0_transient_s": 1.0, "tq0_subtransient_s": 0.07, "inertia_h_s": 4.0,
            "operating_point": {"active_power_mw": 0.0, "reactive_power_mvar": 0.0,
                "voltage_pu": 1.0, "angle_deg": 0.0},
            "initialization": "operating_point"}),
        resistor("Ra", "b1.a", "n0", 1.0),
        resistor("Rc", "b1.c", "gnd", 10.0),
        dc("E", "s", e),
        resistor("Rs", "s", "a", 1.0),
        json!({"type": "inductor", "name": "La", "nodes": ["a", "b1.b"], "inductance_h": la}),
        resistor("Rm", "b1.b", "y", 1e-7),
        json!({"type": "inductor", "name": "Lb", "nodes": ["y", "z"], "inductance_h": lb}),
        resistor("Rl", "z", "gnd", 50.0),
    ]);
    let henries = |x_pu: f64| x_pu * line_volts * line_volts / va / omega;
    let (ld, lq, l0) = (henries(0.2), henries(0.25), henries(0.15));
    let (v_a, peak) = (-2.020365925052e-01, line_volts * (2.0_f64 / 3.0).sqrt());
    // di_b/dt = -1/2 ((2 v_a - v) / 3 - peak) / lq + v / (2 ld) + (v_a + v) / (3 l0)
    let known = e / la + (2.0 * v_a / 3.0 - peak) / (2.0 * lq) - v_a / (3.0 * l0);
    let per_volt = 1.0 / la + 1.0 / lb + 1.0 / (6.0 * lq) + 1.0 / (2.0 * ld) + 1.0 / (3.0 * l0);
    let expected = known / per_volt;
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let mut m = model(method, solver, 1e-4, c.clone());
            m["version"] = json!("0.24");
            let r = run_model(&m);
            let v = r.rows[0][r.col("V(b1.b)")];
            assert!(
                (v - expected).abs() < 1e-4,
                "{method}, {solver}: V(b1.b) = {v} for {expected}"
            );
        }
    }
}

/// Two nodes joined by a capacitance of 9e4 S (alpha C) and held by
/// resistances of some 10 Mohm alone: the rounding of the solution moves their
/// potential by some 10 mV, and the kinks lie closer than that to their
/// breakpoints. No set of segments agrees with its rounded solution. The
/// capacitor keeps its voltage (some uV in the run), so the potential follows
/// from one equation of the currents into the two nodes, solved in rational
/// numbers. (Where the rounding of another machine lets the searches end, the
/// test holds all the same.)
#[test]
fn kinks_closer_to_their_breakpoints_than_the_rounding_settle() {
    let circuit = |volts: f64,
                   ra: f64,
                   rb: f64,
                   farads: f64,
                   charged: f64,
                   kinks: [Value; 2],
                   at: [f64; 2]| {
        let [k0, k1] = kinks;
        vec![
            dc("E1", "a", volts),
            resistor("Ra", "a", "p0", ra),
            resistor("Rb", "p1", "gnd", rb),
            json!({"type": "capacitor", "name": "C0", "nodes": ["p0", "p1"],
                "capacitance_f": farads, "initial_voltage_v": charged}),
            dc("Er0", "r0", at[0]),
            k0,
            dc("Er1", "r1", at[1]),
            k1,
        ]
    };
    let cases = [
        (
            circuit(
                12218.7,
                13177500.0,
                15828600.0,
                0.0399239,
                2165.22,
                [kink("D0", "p0", "r0"), kink("D1", "p0", "r1")],
                [7651.366563, 7651.37209],
            ),
            [7651.366563, 5486.146563],
        ),
        (
            circuit(
                7918.06,
                7448350.0,
                21980000.0,
                0.0312799,
                2515.19,
                [kink("D0", "r0", "p0"), kink("D1", "r1", "p1")],
                [6550.598828, 4035.370872],
            ),
            [6550.598828, 4035.408828],
        ),
    ];
    for (components, expected) in cases {
        for method in METHODS {
            for solver in ["dense", "sparse"] {
                let r = run_model(&model(method, solver, 2e-6, components.clone()));
                let (p0, p1) = (r.col("V(p0)"), r.col("V(p1)"));
                for row in &r.rows[1..] {
                    for (k, value) in [(p0, expected[0]), (p1, expected[1])] {
                        assert!(
                            (row[k] - value).abs() <= 0.2,
                            "{method}, {solver}: {} for {value}",
                            row[k]
                        );
                    }
                }
            }
        }
    }
}

/// The coupled kinks at t = 0, with a charged capacitance between n0 and gnd
/// that resistances of some Mohm hold. No iteration settles: neither with the
/// nodal equations nor with the second solution, so the common search finds
/// the segments. The nodal equations hold the capacitance as a conductance far
/// above all others, and under 2S-DIRK their rounding moves the potential of
/// its two nodes by volts: the row must be the second solution, solved with the
/// segments found. The expected values are those of the circuit with a source
/// of 1234.5 V in place of the capacitance, in rational numbers (one of the
/// eight sets of segments agrees with its own solution). In a whole step 0.3 mA would move the voltage
/// of 10 mF by 0.3 uV, and the interval of t = 0+ is shorter.
#[test]
fn the_first_row_is_the_second_solution_with_the_segments_of_the_common_search() {
    let mut c = coupled_kinks();
    c.push(resistor("Ra", "n0", "p0", 1e6));
    c.push(
        json!({"type": "capacitor", "name": "C", "nodes": ["p0", "p1"],
        "capacitance_f": 0.01, "initial_voltage_v": 1234.5}),
    );
    c.push(resistor("Rb", "p1", "gnd", 3e6));
    let expected = [
        ("V(n0)", -2.0203345728605e-1),
        ("V(n1)", 1.4391811474023e-3),
        ("V(n2)", 8.4063822049555e-3),
        ("V(p0)", 3.0847347490704e2),
        ("V(p1)", -9.2602652509296e2),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let r = run_model(&model(method, solver, 1e-5, c.clone()));
            assert_eq!(r.t[0], 0.0);
            for (name, value) in expected {
                let v = r.rows[0][r.col(name)];
                assert!(
                    (v - value).abs() <= 1e-6,
                    "{method}, {solver}: {name} = {v} for {value}"
                );
            }
        }
    }
}

/// One node with -2 S from a dependent source, 5 ohm to a source of 20 V and
/// two resistors whose tables face each other. The currents out of the node
/// add up to -4 A + 18.2 S v below 0 V (steeper still below -50 V) and to
/// -4 A - 1.13 S v from there to 150 V: no solution. Above, 40 S of the first
/// table give the only one, (1/5 - 2 + 40 + 1e-7) S v = 4 A - 100 A + 6000 A.
/// On the way there the co-content still falls beyond a solution of the search:
/// one that never goes farther than its solutions does not settle in 200.
#[test]
fn the_search_goes_beyond_its_solutions_down_the_co_content() {
    let table = |name: &str, a: &str, b: &str, volts: Value, amps: Value| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
            "characteristic": {"type": "table", "voltage_v": volts, "current_a": amps}})
    };
    let c = vec![
        dc("E", "s", 20.0),
        resistor("R", "s", "n", 5.0),
        json!({"type": "vccs", "name": "G", "control": ["n", "gnd"], "output": ["n", "gnd"],
            "transconductance_s": -2.0}),
        table(
            "D0",
            "n",
            "gnd",
            json!([-1.0, 0.0, 150.0, 155.0]),
            json!([-1e-7, 0.0, 100.0, 300.0]),
        ),
        table(
            "D1",
            "gnd",
            "n",
            json!([-1.0, 0.0, 50.0, 60.0]),
            json!([-1e-7, 0.0, 1000.0, 2000.0]),
        ),
    ];
    let value = (4.0 - 100.0 + 6000.0) / (0.2 - 2.0 + 40.0 + 1e-7);
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let r = run_model(&model(method, solver, 1e-5, c.clone()));
            let k = r.col("V(n)");
            for row in &r.rows {
                assert!(
                    (row[k] - value).abs() <= 1e-9 * value,
                    "{method}, {solver}: {} for {value}",
                    row[k]
                );
            }
        }
    }
}

/// -1 S from a dependent source beside a kink, and -1 A into the node:
/// -v + f(v) = -1 has no solution (v = 1 V in the segment below 0 V, about
/// -1 mV in the one above). The run stops; the common search must not leave
/// segments behind that make an earlier solution look settled.
#[test]
fn a_stage_without_a_solution_still_stops() {
    let c = vec![
        dc("E", "s", -1.0),
        resistor("R", "s", "n", 1.0),
        json!({"type": "vccs", "name": "G", "control": ["n", "gnd"], "output": ["n", "gnd"],
            "transconductance_s": -2.0}),
        kink("D", "n", "gnd"),
    ];
    for method in METHODS {
        for solver in ["dense", "sparse"] {
            let error = common::try_run(&model(method, solver, 1e-5, c.clone()))
                .err()
                .expect("no solution");
            assert_eq!(error.to_diagnostic().code, "E205", "{method}, {solver}");
        }
    }
}

/// A run that may stop: the names of its columns, the time and the values of
/// every row, and what stopped it.
struct Stopped {
    columns: Vec<String>,
    rows: Vec<(f64, Vec<f64>)>,
    by: Option<Diagnostic>,
}

fn rows_until_stop(model: &Value) -> Stopped {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
    let sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    let columns = sim.columns().iter().map(|c| c.name.clone()).collect();
    let mut rows = Vec::new();
    let by = sim
        .run(|t, row| {
            rows.push((t, row.to_vec()));
            Ok(())
        })
        .err()
        .map(|e| e.to_diagnostic());
    Stopped { columns, rows, by }
}

/// A stack, a kinked resistor and -162 S on one node. At 10 us alone the
/// source leaves one solution, far from where the iteration goes to and fro;
/// the common search does not end either. While it runs, the line of the
/// overvoltage of the stack moves on, and after its 200 solutions it is again
/// one that agrees with the last solution before the search. That solution is
/// none of the circuit (1.116 V, 56 % off in the equation of the stack): the
/// run stops, and does not look at it again.
#[test]
fn a_failed_search_does_not_pass_the_solution_from_before_it() {
    let m = json!({"format": "openkeito-model", "version": "0.22",
    "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-5, "method": "trapezoidal",
        "initialization": "none"},
    "components": [
        {"type": "voltage_source", "name": "E0", "nodes": ["s0", "gnd"], "waveform":
            {"type": "sine", "offset": -19.73, "amplitude": 14.52, "frequency_hz": 25000.0,
             "phase_deg": 0.0}},
        resistor("R0", "s0", "n0", 0.0275),
        {"type": "electrolyzer_stack", "name": "EL0", "nodes": ["n0", "gnd"],
         "cells_in_series": 10, "electrode_area_m2": 0.1, "reversible_voltage_v": 0.479,
         "ohmic_coefficients": [3.889e-5, 0.0],
         "overvoltage_coefficients": [0.1328, 0.0, 0.0],
         "current_density_coefficients": [0.06726, 0.0, 0.0], "temperature_c": 70.0},
        {"type": "nonlinear_resistor", "name": "D0", "nodes": ["n0", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [-1.0, 0.0, 6.587, 20.0],
             "current_a": [-0.001, 0.0, 3.569, 122.3]}},
        {"type": "vccs", "name": "G00", "control": ["n0", "gnd"], "output": ["n0", "gnd"],
         "transconductance_s": -162.0}
    ]});
    let Stopped { rows, by, .. } = rows_until_stop(&m);
    let stopped = by.expect("no solution is found at 10 us");
    assert_eq!(stopped.code, "E205", "{}", stopped.message);
    // 50 of the iteration and 200 of the search.
    assert!(
        stopped.message.contains("after 250 solutions"),
        "{}",
        stopped.message
    );
    assert_eq!(rows.len(), 1, "the row of t = 0 alone");
}

/// Sixteen kinked resistors that settle with the last of the 50 solutions at
/// one stage: the common search must not begin before that solution is
/// checked (it would settle too, with other last digits).
#[test]
fn a_stage_that_settles_with_the_last_solution_is_left_alone() {
    let m: Value = serde_json::from_str(include_str!("data/segments_settled_at_fifty.json"))
        .expect("valid JSON");
    let r = run_model(&m);
    assert_eq!(r.stats.max_operating_point_iterations, 50);
}

/// A resistance `r` to the source, -g S and a kinked resistor at node `n`:
/// below 0 V the conductance of the node is negative, above it positive. The
/// node has two solutions while the currents into it are positive, and none
/// when the source has turned negative.
fn without_solution(phase: &str, volts: Value, r: f64, g: f64) -> Vec<Value> {
    let (s, n) = (format!("s.{phase}"), format!("b.{phase}"));
    vec![
        json!({"type": "voltage_source", "name": format!("E{phase}"), "nodes": [s, "gnd"],
            "waveform": volts}),
        resistor(&format!("R{phase}"), &s, &n, r),
        json!({"type": "nonlinear_resistor", "name": format!("D{phase}"), "nodes": [n, "gnd"],
            "characteristic": {"type": "table", "voltage_v": [-1.0, 0.0, 150.0],
                "current_a": [-1e-3, 0.0, 3e4]}}),
        json!({"type": "vccs", "name": format!("G{phase}"), "control": [n, "gnd"],
            "output": [n, "gnd"], "transconductance_s": -g}),
    ]
}

/// The operating points that are no segments (the value of a controlled
/// inductor or capacitor, the voltages of a load, the currents of a machine)
/// move in a search that fails too. The run stops at the first stage without
/// a solution, and every row before it is a solution: the recorded currents
/// add up to 0 at the node, and that of the kinked resistor is the one of its
/// table.
#[test]
fn a_failed_search_beside_machines_loads_and_controlled_values_stops_the_run() {
    let values = |a: f64, b: f64| {
        json!([{"type": "time_series", "name": "x", "interpolation": "linear",
            "times_s": [0.0, 1e-3, 2e-3, 3e-3], "values": [a, b, a, b]}])
    };
    let cases = [
        (
            json!({"type": "controlled_capacitor", "name": "X", "nodes": ["b.a", "gnd"],
                "signal": "x", "minimum_capacitance_f": 1e-9, "initial_capacitance_f": 1e-6,
                "keep": "charge"}),
            values(1e-6, 2.5e-6),
        ),
        (
            json!({"type": "controlled_inductor", "name": "X", "nodes": ["b.a", "gnd"],
                "signal": "x", "minimum_inductance_h": 1e-6, "initial_inductance_h": 1e-3,
                "keep": "flux"}),
            values(1e-3, 3e-3),
        ),
        (
            json!({"type": "voltage_dependent_load", "name": "X", "bus": "b",
                "rated_voltage_kv": 0.4, "rated_frequency_hz": 50.0, "active_power_mw": 0.12,
                "reactive_power_mvar": 0.05, "voltage_dependence": {"type": "exponential",
                    "active_exponent": 0.0, "reactive_exponent": 1.0}}),
            json!([]),
        ),
        (
            json!({"type": "induction_machine", "name": "X", "bus": "b", "rated_power_mva": 0.5,
                "rated_voltage_kv": 0.4, "frequency_hz": 50.0, "rs_pu": 0.03, "xls_pu": 0.1,
                "xm_pu": 3.0, "rr_pu": 0.025, "xlr_pu": 0.1, "inertia_h_s": 0.5}),
            json!([]),
        ),
        (
            json!({"type": "synchronous_machine", "name": "X", "bus": "b",
                "rated_power_mva": 0.02, "rated_voltage_kv": 0.4, "frequency_hz": 50.0,
                "xd_pu": 1.1, "xq_pu": 0.7, "xd_transient_pu": 0.35, "xd_subtransient_pu": 0.2,
                "xq_subtransient_pu": 0.3, "xl_pu": 0.12, "ra_pu": 0.004,
                "td0_transient_s": 5.0, "td0_subtransient_s": 0.04, "tq0_subtransient_s": 0.08,
                "inertia_h_s": 4.0, "damping_pu": 0.0}),
            json!([]),
        ),
    ];
    for (element, controls) in cases {
        let three_phase = element.get("bus").is_some();
        let sine = |phase: f64| json!({"type": "sine", "amplitude": 326.0, "frequency_hz": 50.0, "phase_deg": phase});
        // Phase a turns negative at 1.5 ms.
        let mut c = without_solution("a", sine(153.0), 0.5, 40.0);
        if three_phase {
            for (p, phase) in [("b", 33.0), ("c", -87.0)] {
                let (s, n) = (format!("s.{p}"), format!("b.{p}"));
                c.push(json!({"type": "voltage_source", "name": format!("E{p}"),
                    "nodes": [s, "gnd"], "waveform": sine(phase)}));
                c.push(resistor(&format!("R{p}"), &s, &n, 0.5));
            }
        }
        let kind = element["type"].as_str().unwrap_or_default().to_string();
        c.push(element);
        let current = if three_phase { "I(X.a)" } else { "I(X)" };
        for method in METHODS {
            let mut m = model(method, "dense", 5e-5, c.clone());
            m["version"] = "0.24".into();
            m["simulation"]["end_time_s"] = 5e-3.into();
            m["controls"] = controls.clone();
            m["outputs"] = json!([
                {"type": "node_voltage", "node": "b.a"},
                {"type": "branch_current", "component": "Ra"},
                {"type": "branch_current", "component": "Da"},
                {"type": "branch_current", "component": "Ga"},
                {"type": "branch_current", "component": "X"},
            ]);
            let Stopped { columns, rows, by } = rows_until_stop(&m);
            let stopped = by.unwrap_or_else(|| panic!("{kind}, {method}: completed"));
            assert_eq!(
                stopped.code, "E205",
                "{kind}, {method}: {}",
                stopped.message
            );
            assert!(
                stopped.message.contains("after 250 solutions"),
                "{kind}, {method}: {}",
                stopped.message
            );
            let last = rows.last().expect("rows").0;
            assert!(rows.len() >= 2 && last < 2.5e-3, "{kind}, {method}: {last}");
            let at = |name: &str| columns.iter().position(|c| c == name).expect("a column");
            let [v, ra, da, ga, x] = ["V(b.a)", "I(Ra)", "I(Da)", "I(Ga)", current].map(at);
            for (t, row) in &rows {
                let largest = row[ra].abs().max(row[da].abs()).max(row[ga].abs());
                let sum = -row[ra] + row[da] + row[ga] + row[x];
                assert!(
                    sum.abs() <= 1e-7 * largest,
                    "{kind}, {method}: {sum} A at {t}"
                );
                let table = row[v] * if row[v] > 0.0 { 200.0 } else { 1e-3 };
                assert!(
                    (row[da] - table).abs() <= 1e-7 * largest,
                    "{kind}, {method}: {} A for {table} at {t}",
                    row[da]
                );
            }
        }
    }
}
