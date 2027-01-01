//! Floating islands at long steps (#310): the balance of their charge stands in
//! the matrix in place of one node equation, so that neither the common
//! potential drifts nor the matrix becomes singular as C / h falls.

mod common;

use common::*;
use serde_json::{json, Value};

/// Adds `more` to a list of components.
fn extend(components: &mut Value, more: [Value; 2]) {
    components.as_array_mut().unwrap().extend(more);
}

/// Three sources of 200 V (their sum 0) in a delta, each behind `r` and 1 uH,
/// with `c` from every corner to gnd; `held`: corner b is tied to gnd through
/// 1 ohm and a switch that opens at 5 ms.
fn delta(c: f64, r: f64, h: f64, method: &str, solver: &str, held: bool) -> Value {
    let corners = ["a", "b", "c"];
    let mut components = Vec::new();
    for (i, phase) in [90.0, -30.0, -150.0].into_iter().enumerate() {
        let (p, q) = (corners[i], corners[(i + 1) % 3]);
        let (m, k) = (format!("m{i}"), format!("k{i}"));
        components.push(json!({"type": "voltage_source", "name": format!("E{i}"),
            "nodes": [p, m], "waveform": {"type": "sine", "amplitude": 200.0,
            "frequency_hz": 50.0, "phase_deg": phase}}));
        components.push(json!({"type": "resistor", "name": format!("R{i}"),
            "nodes": [m, k], "resistance_ohm": r}));
        components.push(json!({"type": "inductor", "name": format!("L{i}"),
            "nodes": [k, q], "inductance_h": 1e-6}));
        components.push(json!({"type": "capacitor", "name": format!("C{i}"),
            "nodes": [p, "gnd"], "capacitance_f": c}));
    }
    if held {
        components.push(json!({"type": "switch", "name": "S", "nodes": ["b", "w"],
            "initially_closed": true, "open_time_s": 5e-3, "open_at_current_zero": false}));
        components.push(
            json!({"type": "resistor", "name": "RW", "nodes": ["w", "gnd"],
            "resistance_ohm": 1.0}),
        );
    }
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 0.02, "initialization": "none",
            "method": method, "linear_solver": solver},
        "components": components,
        "outputs": corners.iter().map(|n| json!({"type": "node_voltage", "node": n}))
            .collect::<Vec<_>>(),
    })
}

/// The time and the common potential (V(a) + V(b) + V(c)) / 3 of every row.
fn common_potential(r: &Run) -> Vec<(f64, f64)> {
    let cols = ["V(a)", "V(b)", "V(c)"].map(|c| r.col(c));
    r.t.iter()
        .zip(&r.rows)
        .map(|(&t, r)| (t, cols.iter().map(|&k| r[k]).sum::<f64>() / 3.0))
        .collect()
}

#[test]
fn the_common_potential_stays_at_zero_at_long_steps() {
    // C / h is 1e-15 to 1e-16 of the conductance of 1e6 S: E200 before #310.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for h in [5e-5, 1e-4] {
                let out = run_model(&delta(1e-14, 1e-6, h, method, solver, false));
                let u = common_potential(&out);
                let largest = u.iter().fold(0.0_f64, |m, u| m.max(u.1.abs()));
                println!("{method} {solver} {h:e}: {largest:e} V");
                assert!(largest < 1e-8, "{method} {solver} {h:e}: {largest:e}");
            }
        }
    }
}

#[test]
fn an_island_that_a_switch_makes_keeps_its_charge() {
    // From the opening on no charge leaves the delta: its common potential
    // stays that of the opening. Before #310 nothing refined this part (its
    // islands are not those of t = 0) and it moved without a warning.
    for method in ["2s-dirk", "trapezoidal"] {
        let out = run_model(&delta(1e-13, 1e-5, 5e-5, method, "auto", true));
        let after: Vec<f64> = common_potential(&out)
            .into_iter()
            .filter(|u| u.0 > 5.1e-3)
            .map(|u| u.1)
            .collect();
        let (least, most) = after
            .iter()
            .fold((f64::MAX, f64::MIN), |m, &u| (m.0.min(u), m.1.max(u)));
        println!("{method}: {least} V to {most} V");
        assert!(most - least < 1e-8, "{method}: {:e}", most - least);
    }
}

fn model(components: Value, method: &str, solver: &str, h: f64, steps: f64, node: &str) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": steps * h, "initialization": "none",
            "method": method, "linear_solver": solver},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": node}],
    })
}

#[test]
fn an_island_that_is_held_again_is_still_refined() {
    // The switch S lets go of (a, b) after 2 steps and K holds b with 1 Mohm from 5
    // steps on. Then no set floats, but 1 uS to gnd beside 1e5 S within is lost in the
    // rounding: without the refinement V(b) was off by 0.014 to 0.022 V. No current
    // has a way to b, so V(b) is 0.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let h = 1e-5;
            let switch = |name: &str, node: &str, closed: bool, key: &str, time_s: f64| {
                json!({"type": "switch", "name": name, "nodes": ["b", node], key: time_s,
                    "initially_closed": closed, "open_at_current_zero": false})
            };
            let m = model(
                json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["c", "b"],
                        "waveform": {"type": "dc", "value": 1000.0}},
                    {"type": "resistor", "name": "RM", "nodes": ["c", "a"], "resistance_ohm": 1e-5},
                    {"type": "resistor", "name": "RL", "nodes": ["a", "b"], "resistance_ohm": 0.3},
                    {"type": "capacitor", "name": "CA", "nodes": ["a", "gnd"], "capacitance_f": 1e-13},
                    {"type": "capacitor", "name": "CB", "nodes": ["b", "gnd"], "capacitance_f": 1e-13},
                    switch("S", "gnd", true, "open_time_s", 2.0 * h),
                    switch("K", "q", false, "close_time_s", 5.0 * h),
                    {"type": "resistor", "name": "H", "nodes": ["q", "gnd"], "resistance_ohm": 1e6},
                ]),
                method,
                solver,
                h,
                100.0,
                "b",
            );
            let off = |r: &Vec<f64>| r[0].abs();
            let worst = run_model(&m).rows.iter().map(off).fold(0.0, f64::max);
            assert!(worst < 1e-9, "{method} {solver}: {worst:e} V");
        }
    }
}

#[test]
fn a_set_held_by_large_resistances_keeps_its_voltage_beside_an_island() {
    // 10 kV over 1e9 + 1e9 ohm with 1e-6 ohm between them: V(b0) = 5 kV. The
    // island (a0, a1) lies in the same part. Without the refinement of the
    // solutions V(b0) is off by up to 280 V.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let components = json!([
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 1e4}},
                {"type": "resistor", "name": "RB1", "nodes": ["s", "b0"], "resistance_ohm": 1e9},
                {"type": "resistor", "name": "RB", "nodes": ["b0", "b1"], "resistance_ohm": 1e-6},
                {"type": "resistor", "name": "RB2", "nodes": ["b1", "gnd"], "resistance_ohm": 1e9},
                {"type": "capacitor", "name": "CB", "nodes": ["b1", "gnd"],
                    "capacitance_f": 1e-12, "initial_voltage_v": 5e3},
                {"type": "voltage_source", "name": "EA", "nodes": ["a0", "am"],
                    "waveform": {"type": "sine", "amplitude": 200.0, "frequency_hz": 50.0}},
                {"type": "resistor", "name": "RA", "nodes": ["am", "a1"], "resistance_ohm": 1e-6},
                {"type": "resistor", "name": "RL", "nodes": ["a0", "a1"], "resistance_ohm": 0.1},
                {"type": "capacitor", "name": "CA0", "nodes": ["a0", "gnd"], "capacitance_f": 1e-12},
                {"type": "capacitor", "name": "CA1", "nodes": ["a1", "s"], "capacitance_f": 1e-12},
            ]);
            let r = run_model(&model(components, method, solver, 1e-5, 200.0, "b0"));
            let k = r.col("V(b0)");
            let worst = r
                .rows
                .iter()
                .fold(0.0_f64, |m, r| m.max((r[k] - 5e3).abs()));
            println!("{method} {solver}: {worst:e} V");
            assert!(worst < 1e-2, "{method} {solver}: {worst:e}");
        }
    }
}

#[test]
fn a_source_that_takes_the_current_of_a_resistance_back_still_stops_the_run() {
    // The last digit of the gain moves V(a) from 0.006 V to 4e19 V: nothing
    // but rounding fixes it.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let components = json!([
                {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                    "capacitance_f": 1e-15, "initial_voltage_v": 100.0},
                {"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-5},
                {"type": "capacitor", "name": "Cb", "nodes": ["b", "gnd"],
                    "capacitance_f": 1e-15, "initial_voltage_v": 100.0},
                {"type": "resistor", "name": "RX", "nodes": ["a", "gnd"], "resistance_ohm": 1e-6},
                {"type": "vccs", "name": "GX", "control": ["a", "gnd"], "output": ["a", "gnd"],
                    "transconductance_s": -1e6},
                {"type": "current_source", "name": "J", "nodes": ["gnd", "b"],
                    "waveform": {"type": "dc", "value": 1e-12}},
            ]);
            let m = model(components, method, solver, 5e-5, 20.0, "a");
            let e = try_run(&m).err().expect("the run stops");
            println!("{method} {solver}: {e:?}");
        }
    }
}

#[test]
fn the_stricter_limit_holds_after_an_island_is_held_again() {
    // The charge carries the run through the steps in which (a, b) floats.
    // Then 1e9 ohm alone hold it beside 1e-5 ohm (condition 1e14): what the
    // rounding leaves of that matrix is wrong by up to some percent.
    for method in ["2s-dirk", "trapezoidal"] {
        let mut components = json!([
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                "waveform": {"type": "dc", "value": 1e3}},
            {"type": "switch", "name": "S1", "nodes": ["s", "a"], "initially_closed": true,
                "open_time_s": 1.5e-4, "open_at_current_zero": false},
            {"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-5},
            {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 1e-15},
            {"type": "switch", "name": "S2", "nodes": ["b", "h"], "initially_closed": false,
                "close_time_s": 5e-4, "open_at_current_zero": false},
            {"type": "resistor", "name": "RH", "nodes": ["h", "gnd"], "resistance_ohm": 1e9},
        ]);
        extend(&mut components, taken_back("h", 1e5));
        let mut m = model(components, method, "dense", 5e-5, 20.0, "a");
        let e = try_run(&m).err().expect("the run stops");
        println!("{method}: {e:?}");
        // It ends before the second switch closes: the island itself is solved.
        m["simulation"]["end_time_s"] = 4.5e-4.into();
        let r = run_model(&m);
        let v = r.rows.last().unwrap()[r.col("V(a)")];
        assert!((v - 1e3).abs() < 1e-6, "{method}: {v}");
    }
}

#[test]
fn a_constant_current_out_of_an_island_moves_its_potential() {
    // A winding of 200 V, 50 Hz from b to c, a contact of 1 mohm to a, and 1 pF from a
    // and from b to gnd, at 500 V at the start. A current I out of a or b takes I t / 2
    // pF from the common potential, whatever element carries it: the segment of a
    // characteristic where the current is constant has a slope of 0, a source no entry
    // at all. The sum of the equations had lost that of the characteristic: 10 V after
    // 20 ms at 1 nA, without a warning.
    let flat = |i: f64| {
        json!({"type": "table", "voltage_v": [1.0, 1e6], "current_a": [i, i],
            "symmetric": true})
    };
    let i = 1e-9;
    let leaks = [
        (
            json!({"type": "nonlinear_resistor", "characteristic": flat(i)}),
            i,
        ),
        (
            json!({"type": "nonlinear_resistor", "characteristic": flat(i), "sparkover_voltage_v": 50.0}),
            i,
        ),
        (
            json!({"type": "current_source", "waveform": {"type": "dc", "value": i}}),
            i,
        ),
        (
            json!({"type": "current_source", "waveform": {"type": "dc", "value": 0.0}}),
            0.0,
        ),
        (
            json!({"type": "controlled_current_source", "signal": "i"}),
            i,
        ),
    ];
    let h = 1e-5;
    for (method, solver) in [
        ("2s-dirk", "dense"),
        ("trapezoidal", "dense"),
        ("2s-dirk", "sparse"),
    ] {
        for (leak, amperes) in &leaks {
            // Out of a, into b, and from a to b: the last stays within the island.
            for (nodes, share) in [(["a", "gnd"], 1.0), (["gnd", "b"], -1.0), (["a", "b"], 0.0)] {
                let mut leak = leak.clone();
                leak["name"] = json!("LK");
                leak["nodes"] = json!(nodes);
                // The characteristic follows its voltage: out of b too.
                let odd = leak["type"] == "nonlinear_resistor" && share < 0.0;
                let share = if odd { 1.0 } else { share };
                let c = |name: &str, node: &str| {
                    json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"],
                        "capacitance_f": 1e-12, "initial_voltage_v": 500.0})
                };
                let components = json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["c", "b"],
                        "waveform": {"type": "sine", "amplitude": 200.0, "frequency_hz": 50.0}},
                    {"type": "resistor", "name": "RM", "nodes": ["c", "a"], "resistance_ohm": 1e-3},
                    {"type": "resistor", "name": "RL", "nodes": ["a", "b"], "resistance_ohm": 1e3},
                    c("CA", "a"), c("CB", "b"), leak
                ]);
                let mut m = model(components, method, solver, h, 2000.0, "a");
                m["outputs"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"type": "node_voltage", "node": "b"}));
                m["controls"] = json!([{"type": "constant", "name": "i", "value": i}]);
                let out = run_model(&m);
                for (t, row) in out.t.iter().zip(&out.rows) {
                    let exact = 500.0 - share * amperes * t / 2e-12;
                    let v = 0.5 * (row[0] + row[1]);
                    let what = format!("{method}, {solver}, {nodes:?}, {leak}");
                    assert!(
                        (v - exact).abs() < 1e-6,
                        "{what}, {t:e} s: {v} V, not {exact} V"
                    );
                }
            }
        }
    }
}

#[test]
fn a_refused_matrix_of_a_short_part_does_not_bind_where_a_longer_one_passes() {
    // 20 pF at q and all that contacts and capacitances join to it, at 1 kV; a winding
    // hangs on it through 5.8 Gohm. SU opens 0.001 to 0.0028 of a step after a grid
    // point, and the nodal matrix of the part up to there is refused where that of a
    // longer part is not: the run went on with it (W276) before the sums. They carried
    // the part past that matrix, and the run then stopped (E208) when SU closed again
    // on the winding that only the 5.8 Gohm hold. No current flows in them: a, b and c
    // follow q, which 1.4 Mohm discharge from 50.3 us on.
    let h = 1e-6;
    let resistor = |name: &str, a: &str, b: &str, r: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r});
    let capacitor = |name: &str, a: &str, b: &str, c: f64, v: f64| {
        json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": c,
            "initial_voltage_v": v})
    };
    for (method, within) in [("2s-dirk", 0.05), ("trapezoidal", 0.5)] {
        for solver in ["dense", "sparse"] {
            for after in [0.001, 0.0028] {
                let components = json!([
                    capacitor("CS", "q", "gnd", 2e-11, 1e3),
                    {"type": "switch", "name": "SU", "nodes": ["q", "u"], "initially_closed": true,
                        "open_at_current_zero": false, "open_time_s": (38.0 + after) * h,
                        "close_time_s": 84.8 * h},
                    resistor("RU", "u", "p", 3.0),
                    resistor("KP", "p", "m", 1e-3),
                    resistor("RL", "m", "a", 3.0),
                    capacitor("CD", "a", "s", 6e-7, 0.0),
                    resistor("RD", "s", "q", 10.0),
                    capacitor("CJ", "q", "b", 1e-12, 0.0),
                    resistor("RJ", "b", "c", 5.8e9),
                    resistor("KC", "w", "c", 2.3e-3),
                    resistor("RV", "c", "v", 3.0),
                    resistor("KV", "x", "v", 1.3e-4),
                    {"type": "transformer", "name": "T", "windings": [["e", "gnd"], ["w", "x"]],
                        "rated_power_mva": 1500.0, "rated_voltage_kv": [16.0, 16.0],
                        "rated_frequency_hz": 50.0, "impedance_percent": 8.0,
                        "resistance_percent": 0.4, "no_load_current_percent": 1.6},
                    {"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                        "waveform": {"type": "sine", "amplitude": 2e4, "frequency_hz": 50.0}},
                    {"type": "switch", "name": "SH", "nodes": ["q", "j"],
                        "open_at_current_zero": false, "close_time_s": 50.3 * h},
                    resistor("RH", "j", "gnd", 1.4e6),
                    {"type": "switch", "name": "SN", "nodes": ["a", "b"],
                        "open_at_current_zero": false, "close_time_s": 51.2 * h}
                ]);
                let mut m = model(components, method, solver, h, 200.0, "q");
                m["simulation"]["switching"] = json!("interpolated");
                m["outputs"] = ["q", "a", "b", "c"]
                    .map(|n| json!({"type": "node_voltage", "node": n}))
                    .into();
                let out = run_model(&m);
                for (t, row) in out.t.iter().zip(&out.rows) {
                    let exact = 1e3 * (-(t - 50.3 * h).max(0.0) / (1.4e6 * 2e-11)).exp();
                    for v in row {
                        assert!(
                            (v - exact).abs() < within,
                            "{method}, {solver}, {after}, {t:e} s: {v} V, not {exact} V"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_refused_matrix_of_a_part_of_a_step_does_not_bind_where_the_regular_one_passes() {
    // The whole loop of E, D and RL floats at 1 kV on 0.16 to 0.18 pF. The matrix of the
    // regular stages passes without the sums, but not that of the half steps over the
    // 0.85 of a step after D opens at its zero (15.15 h), whose coefficient is smaller.
    // S2 then lays the loop on 500 V through 1e8 ohm, beside 10 uohm (condition 2e13):
    // the run stopped there with E208, held to 1e12 by that one matrix.
    let h = 5e-5;
    for solver in ["dense", "sparse"] {
        for c in [1.6e-13, 1.8e-13] {
            let components = json!([
                {"type": "voltage_source", "name": "E", "nodes": ["s", "n"],
                    "waveform": {"type": "sine", "amplitude": 100.0,
                        "frequency_hz": 1.0 / (20.2 * h), "phase_deg": -90.0}},
                {"type": "diode", "name": "D", "nodes": ["s", "d"]},
                {"type": "resistor", "name": "RL", "nodes": ["d", "b"], "resistance_ohm": 10.0},
                {"type": "resistor", "name": "R", "nodes": ["n", "b"], "resistance_ohm": 1e-5},
                {"type": "capacitor", "name": "C", "nodes": ["n", "gnd"], "capacitance_f": c,
                    "initial_voltage_v": 1e3},
                {"type": "voltage_source", "name": "F", "nodes": ["f", "gnd"],
                    "waveform": {"type": "dc", "value": 500.0}},
                {"type": "switch", "name": "S2", "nodes": ["b", "h"], "initially_closed": false,
                    "close_time_s": 20.0 * h, "open_at_current_zero": false},
                {"type": "resistor", "name": "RH", "nodes": ["h", "f"], "resistance_ohm": 1e8},
            ]);
            let mut m = switched(components, "2s-dirk", solver, h, 25.0);
            m["outputs"][0]["node"] = "n".into();
            let out = run_model(&m);
            for (t, row) in out.t.iter().zip(&out.rows) {
                let k = (t / h).round();
                // RH and C have a time constant of a third of a step.
                let (exact, within) = match k {
                    ..=20.0 => (1e3, 1e-6),
                    24.0.. => (500.0, 0.1),
                    _ => continue,
                };
                assert!(
                    (row[0] - exact).abs() < within,
                    "{solver}, {c:e} F, step {k}: {} V, not {exact} V",
                    row[0]
                );
            }
        }
    }
}

#[test]
fn a_refused_matrix_of_a_short_part_binds_where_the_regular_one_is_refused_too() {
    // As in `the_stricter_limit_holds_after_an_island_is_held_again`, but the island is
    // there within one step only: S1 lets go of it at
    // 0.4 of the step and S2 lays it on 1e9 ohm at 0.8. The matrix of the part between
    // them is refused without the sums, and so is that of the regular stages: that run
    // ends there. The part is held to the stricter limit, which the 1e9 ohm beside
    // 1e-5 ohm (condition 1e14) do not meet.
    let h = 5e-5;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut components = json!([
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 1e3}},
                {"type": "switch", "name": "S1", "nodes": ["s", "a"], "initially_closed": true,
                    "open_time_s": 3.4 * h, "open_at_current_zero": false},
                {"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-5},
                {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                    "capacitance_f": 1e-15},
                {"type": "switch", "name": "S2", "nodes": ["b", "h"], "initially_closed": false,
                    "close_time_s": 3.8 * h, "open_at_current_zero": false},
                {"type": "resistor", "name": "RH", "nodes": ["h", "gnd"], "resistance_ohm": 1e9},
            ]);
            extend(&mut components, taken_back("h", 1e5));
            let m = switched(components, method, solver, h, 20.0);
            let e = format!("{:?}", try_run(&m).err().expect("the run stops"));
            // The sparse factorization already finds it singular.
            assert!(
                e.contains("NotUnique") || solver == "sparse",
                "{method}, {solver}: {e}"
            );
        }
    }
}

/// What the charge carried over is let go through 1e9 ohm, beside which the
/// pair is held 1e15 times weaker than it is joined (R C = 1 us). The nodal equations
/// stopped the run there.
#[test]
fn an_island_that_a_large_resistance_discharges_goes_to_zero() {
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let components = json!([
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 1e3}},
                {"type": "switch", "name": "S1", "nodes": ["s", "a"], "initially_closed": true,
                    "open_time_s": 1.5e-6, "open_at_current_zero": false},
                {"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-6},
                {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 1e-15},
                {"type": "switch", "name": "S2", "nodes": ["b", "h"], "initially_closed": false,
                    "close_time_s": 5e-6, "open_at_current_zero": false},
                {"type": "resistor", "name": "RH", "nodes": ["h", "gnd"], "resistance_ohm": 1e9},
            ]);
            let out = run_model(&model(components, method, solver, 5e-8, 200.0, "a"));
            for (t, row) in out.t.iter().zip(&out.rows) {
                let exact = 1e3 * (-(t - 5e-6).max(0.0) / 1e-6).exp();
                let off = (row[0] - exact).abs();
                assert!(off < 1.0, "{method} {solver} {t:e}: {row:?} {exact}");
            }
        }
    }
}

/// 10 kV over 1e9 + 3e9 ohm with 1e-6 ohm at the tap, and no island. Once S
/// takes 1 kohm to gnd away, the tap is held 1e15 times weaker than it is
/// joined: V(b0) = 7.5 kV, where the nodal equations stopped the run. A signal
/// can give the 1e-6 ohm as well: no bound of what that element writes is known.
#[test]
fn a_tap_between_large_resistances_keeps_its_voltage() {
    let h = 1e-5;
    let fixed =
        json!({"type": "resistor", "name": "R", "nodes": ["b0", "b1"], "resistance_ohm": 1e-6});
    let signal = json!({"type": "controlled_resistor", "name": "R", "nodes": ["b0", "b1"],
        "signal": "r", "minimum_resistance_ohm": 1e-6});
    for (method, joint) in [
        ("2s-dirk", &fixed),
        ("2s-dirk", &signal),
        ("trapezoidal", &fixed),
        ("trapezoidal", &signal),
    ] {
        for solver in ["dense", "sparse"] {
            let components = json!([
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 1e4}},
                {"type": "resistor", "name": "R1", "nodes": ["s", "b0"], "resistance_ohm": 1e9},
                joint,
                {"type": "resistor", "name": "R2", "nodes": ["b1", "gnd"], "resistance_ohm": 3e9},
                {"type": "switch", "name": "S", "nodes": ["b1", "k"], "initially_closed": true,
                    "open_time_s": 5.0 * h, "open_at_current_zero": false},
                {"type": "resistor", "name": "RK", "nodes": ["k", "gnd"], "resistance_ohm": 1e3},
            ]);
            let mut m = model(components, method, solver, h, 50.0, "b0");
            m["controls"] = json!([{"type": "constant", "name": "r", "value": 1e-6}]);
            let out = run_model(&m);
            for (t, row) in out.t.iter().zip(&out.rows).filter(|r| *r.0 > 5.5 * h) {
                let off = (row[0] - 7.5e3).abs();
                assert!(off < 1e-6, "{method} {solver} {joint} {t:e}: {row:?}");
            }
        }
    }
}

/// `model` for V(a) and V(b) with the switches at instants within the steps.
fn switched(components: Value, method: &str, solver: &str, h: f64, steps: f64) -> Value {
    let mut m = model(components, method, solver, h, steps, "a");
    m["simulation"]["switching"] = "interpolated".into();
    m
}

#[test]
fn a_refused_regular_matrix_does_not_bind_where_that_of_the_part_passes() {
    // (a, b) floats between the opening of S and the closing of P alone, for a
    // part of one step. The matrix of the regular stages would be refused there
    // without the sum (1.6e-17 F beside 1e-5 ohm), but it is not used: over
    // 0.005 of a step that of the part passes, and the sum carried the part past
    // nothing. From 30.6 steps on 1e8 ohm hold the pair at 40 V beside 1e-5 ohm
    // (condition 4e13), which the stricter limit would refuse. Over 0.3 of a step
    // the matrix of the part is refused, too, and the run stops there.
    let h = 1e-6;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for (gap, stops) in [(0.005, false), (0.3, true)] {
                let mut m = switched(
                    json!([
                        {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                            "waveform": {"type": "dc", "value": 100.0}},
                        {"type": "resistor", "name": "RS", "nodes": ["s", "k"], "resistance_ohm": 1.0},
                        {"type": "switch", "name": "S", "nodes": ["k", "a"], "initially_closed": true,
                            "open_at_current_zero": false, "open_time_s": 10.3 * h},
                        {"type": "switch", "name": "P", "nodes": ["k", "a"], "initially_closed": false,
                            "open_at_current_zero": false, "close_time_s": (10.3 + gap) * h,
                            "open_time_s": 30.6 * h},
                        {"type": "resistor", "name": "K", "nodes": ["a", "b"], "resistance_ohm": 1e-5},
                        {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                            "capacitance_f": 1.6e-17, "initial_voltage_v": 100.0},
                        {"type": "capacitor", "name": "Cb", "nodes": ["b", "gnd"],
                            "capacitance_f": 1.6e-17, "initial_voltage_v": 100.0},
                        {"type": "voltage_source", "name": "F", "nodes": ["f", "gnd"],
                            "waveform": {"type": "dc", "value": 40.0}},
                        {"type": "resistor", "name": "RF", "nodes": ["f", "g"], "resistance_ohm": 1e8},
                        {"type": "switch", "name": "H", "nodes": ["g", "b"], "initially_closed": false,
                            "open_at_current_zero": false, "close_time_s": 20.4 * h},
                    ]),
                    method,
                    solver,
                    h,
                    60.0,
                );
                extend(&mut m["components"], taken_back("g", 1e5));
                match try_run(&m) {
                    Err(e) => assert!(
                        stops && format!("{e:?}").contains("NotUnique"),
                        "{method} {solver} {gap}: {e:?}"
                    ),
                    Ok(out) => {
                        assert!(!stops, "{method} {solver} {gap}");
                        let a = out.col("V(a)");
                        for (t, row) in out.t.iter().zip(&out.rows) {
                            // R C is 3e-9 s: at 40 V within the step of the opening,
                            // but for what the trapezoidal rule leaves of it.
                            let v = if *t < 30.6 * h { 100.0 } else { 40.0 };
                            if *t < 30.6 * h || *t > 50.5 * h {
                                let off = (row[a] - v).abs();
                                assert!(off < 1e-2, "{method} {solver} t = {t:e}: {off:e} V");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_part_that_the_charge_carried_through_the_settling_at_t_0_is_held_to_the_limit() {
    // Without the switch, which a control closes at t = 0, (a, b) floats, and
    // the states of the diode are settled with the matrix of the steps there.
    // Then 2e8 and 6e8 ohm hold the pair beside 1.5e-6 ohm (condition 4e14):
    // V(a) was off by 0.9 % without a warning. With 1.5e-2 ohm the divider holds.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for (r, stops) in [(1.5e-6, true), (1.5e-2, false)] {
                let mut m = model(
                    json!([
                        {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                            "waveform": {"type": "dc", "value": 400.0}},
                        {"type": "resistor", "name": "RS", "nodes": ["s", "h"], "resistance_ohm": 2e8},
                        {"type": "resistor", "name": "RH", "nodes": ["h", "gnd"], "resistance_ohm": 6e8},
                        {"type": "switch", "name": "S", "nodes": ["h", "a"], "initially_closed": false,
                            "open_at_current_zero": false, "command": "on"},
                        {"type": "coupled_rl", "name": "Z", "nodes": [["a"], ["b"]], "impedance":
                            {"type": "matrix", "resistance_ohm": [[r]], "inductance_h": [[1e-13]]}},
                        {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 2e-15},
                        {"type": "resistor", "name": "RD", "nodes": ["s", "q"], "resistance_ohm": 1.0},
                        {"type": "diode", "name": "D", "nodes": ["gnd", "q"]},
                    ]),
                    method,
                    solver,
                    1e-5,
                    200.0,
                    "a",
                );
                extend(&mut m["components"], taken_back("h", 5e4));
                m["controls"] = json!([{"type": "constant", "name": "on", "value": 1.0}]);
                match try_run(&m) {
                    Err(e) => assert!(stops, "{method} {solver}: {e:?}"),
                    Ok(out) => {
                        let v = out.rows.last().unwrap()[0];
                        println!("{method} {solver}: {v}");
                        assert!(!stops && (v - 300.0).abs() < 1e-3, "{method} {solver}: {v}");
                    }
                }
            }
        }
    }
}

#[test]
fn an_island_made_just_before_a_grid_point_keeps_its_charge() {
    // The rest of the step after the opening is short: the capacitance looks
    // 1e2 to 2e5 times stiffer there, and the trapezoidal rule hands the
    // rounding of that solution on, as many times larger.
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for rest in [5e-6, 1e-4, 1e-2] {
                let (h, open) = (1e-5, 1e-5 * (6.0 - rest));
                let components = json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["b", "m"],
                        "waveform": {"type": "sine", "amplitude": 400.0, "frequency_hz": 50.0,
                        "phase_deg": -20.0}},
                    {"type": "resistor", "name": "RE", "nodes": ["m", "k"], "resistance_ohm": 0.4},
                    {"type": "inductor", "name": "LE", "nodes": ["k", "a"], "inductance_h": 1e-4},
                    {"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-5},
                    {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                        "capacitance_f": 5e-15, "initial_voltage_v": 1000.0},
                    {"type": "switch", "name": "S", "nodes": ["a", "g"], "initially_closed": true,
                        "open_at_current_zero": false, "open_time_s": open},
                    {"type": "resistor", "name": "RG", "nodes": ["g", "n"], "resistance_ohm": 0.1},
                    {"type": "voltage_source", "name": "EG", "nodes": ["n", "gnd"],
                        "waveform": {"type": "dc", "value": 1000.0}},
                ]);
                let out = run_model(&switched(components, method, solver, h, 40.0));
                let after = out.t.iter().zip(&out.rows).filter(|(t, _)| **t > open);
                let worst = after.fold(0.0_f64, |m, (_, r)| m.max((r[0] - 1000.0).abs()));
                println!("{method} {solver} {rest:e}: {worst:e} V");
                assert!(worst < 1e-6, "{method} {solver} {rest:e}: {worst:e} V");
            }
        }
    }
}

/// A switch that is closed from `on` to `off`, both in steps of `h`.
fn closed(name: String, nodes: [&str; 2], on: f64, off: f64, h: f64) -> Value {
    json!({"type": "switch", "name": name, "nodes": nodes, "initially_closed": false,
        "open_at_current_zero": false, "close_time_s": on * h, "open_time_s": off * h})
}

#[test]
fn an_island_laid_on_a_source_and_let_go_again_and_again_keeps_the_last_voltage() {
    // Every time it is laid on 1 kV or on gnd behind 10 ohm (a time constant of
    // 1e-13 s); between them it keeps what it had.
    let h = 5e-5;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut components = vec![
                json!({"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 1e-6}),
                json!({"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 1e-14}),
                json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                    "waveform": {"type": "dc", "value": 1e3}}),
                json!({"type": "resistor", "name": "R1", "nodes": ["s", "u"], "resistance_ohm": 10.0}),
                json!({"type": "resistor", "name": "R0", "nodes": ["gnd", "z"], "resistance_ohm": 10.0}),
            ];
            // On u at 10, 30, .. and on z at 20, 40, ..: for 3.3 steps each.
            for k in 1..=8 {
                let on = 10.0 * k as f64 + 0.13 * k as f64;
                let to = if k % 2 == 1 { "u" } else { "z" };
                components.push(closed(format!("S{k}"), [to, "b"], on, on + 3.3, h));
            }
            let out = run_model(&switched(json!(components), method, solver, h, 95.0));
            for (t, r) in out.t.iter().zip(&out.rows) {
                let k = ((t / h - 5.0) / 10.13).floor();
                // Well after the opening, before the next closing.
                if k >= 1.0 && t / h > 10.13 * k + 5.0 && t / h < 10.13 * (k + 1.0) - 1.0 {
                    let v = if k as i64 % 2 == 1 { 1e3 } else { 0.0 };
                    assert!(
                        (r[0] - v).abs() < 1e-6,
                        "{method} {solver} {t:e}: {} {v}",
                        r[0]
                    );
                }
            }
        }
    }
}

#[test]
fn islands_at_different_voltages_share_their_charge_when_they_are_joined() {
    // 1e-14 F at 5 kV and 3e-14 F at -1 kV: 500 V once joined, and each keeps
    // them when they are parted and joined again.
    let h = 5e-5;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            for shift in [0.0, 0.37, 1.0 - 1e-4] {
                let components = json!([
                    {"type": "resistor", "name": "RA", "nodes": ["a", "a1"], "resistance_ohm": 1e-6},
                    {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                        "capacitance_f": 1e-14, "initial_voltage_v": 5e3},
                    {"type": "resistor", "name": "RB", "nodes": ["b", "b1"], "resistance_ohm": 1e-5},
                    {"type": "capacitor", "name": "Cb", "nodes": ["b1", "gnd"],
                        "capacitance_f": 3e-14, "initial_voltage_v": -1e3},
                    {"type": "resistor", "name": "RJ", "nodes": ["a1", "j"], "resistance_ohm": 1e-3},
                    closed("J1".into(), ["j", "b"], 5.0 + shift, 10.0 + shift, h),
                    closed("J2".into(), ["j", "b"], 15.0 + shift, 20.0 + shift, h),
                ]);
                let mut m = switched(components, method, solver, h, 30.0);
                m["outputs"] =
                    json!(["a", "b"].map(|n| json!({"type": "node_voltage", "node": n})));
                let out = run_model(&m);
                for (t, r) in out.t.iter().zip(&out.rows) {
                    let v = match t / h {
                        s if s < 5.0 + shift - 1e-6 => [5e3, -1e3],
                        s if s > 9.0 => [500.0; 2],
                        _ => continue,
                    };
                    let off = (r[0] - v[0]).abs().max((r[1] - v[1]).abs());
                    assert!(off < 1e-6, "{method} {solver} {shift} {t:e}: {r:?}");
                }
            }
        }
    }
}

/// The first interval at t = 0+ is 1e-6 of a step, so the trapezoidal rule
/// passes its rounding on 1e6 times larger. A loop with 726 kV floats beside
/// a set that 7.1 Gohm holds: the sum of its equations is refined there, too
/// (unrefined, the set lay 14 mV off).
#[test]
fn the_sums_of_the_first_interval_at_t_0_leave_no_rounding_to_the_steps() {
    let (c, r, v0) = (1.7e-13, 7.1e9, 1370.0);
    let h = 1e-6;
    for solver in ["dense", "sparse"] {
        let model = model(
            json!([
                {"type": "voltage_source", "name": "E", "nodes": ["a1", "am"],
                    "waveform": {"type": "dc", "value": 726540.0}},
                {"type": "resistor", "name": "R1", "nodes": ["am", "ak"], "resistance_ohm": 3.5e-3},
                {"type": "inductor", "name": "L", "nodes": ["ak", "a0"], "inductance_h": 1.6e-4},
                {"type": "resistor", "name": "R2", "nodes": ["a0", "a1"], "resistance_ohm": 5.7e-6},
                {"type": "capacitor", "name": "C1", "nodes": ["a1", "u1"], "capacitance_f": 7.2e-15},
                {"type": "resistor", "name": "R3", "nodes": ["u1", "u2"], "resistance_ohm": 6.8e-5},
                {"type": "resistor", "name": "RG", "nodes": ["u2", "gnd"], "resistance_ohm": r},
                {"type": "capacitor", "name": "C2", "nodes": ["u2", "gnd"], "capacitance_f": c,
                    "initial_voltage_v": v0},
            ]),
            "trapezoidal",
            solver,
            h,
            24.0,
            "u2",
        );
        let out = run_model(&model);
        for (t, row) in out.t.iter().zip(&out.rows) {
            let exact = v0 * (-t / (r * c)).exp();
            let off = (row[0] - exact).abs();
            assert!(off < 1e-3, "{solver}, {t:e} s: {off:e} V");
        }
    }
}

/// A large capacitance inside an island writes + and - alpha C v into the
/// right-hand sides of its two nodes. Laid on 0.5 Mohm, the island takes no
/// current and lies at 0 V; rounded each on its own, the two moved it by the
/// condition of the matrix (up to 7e11) times the rounding of 500 V.
#[test]
fn a_large_capacitance_in_an_island_does_not_move_it_by_the_rounding_of_its_current() {
    let h = 1e-6;
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let model = model(
                json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["e", "n"],
                        "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 50.0}},
                    {"type": "resistor", "name": "RS", "nodes": ["e", "x"], "resistance_ohm": 1.0},
                    {"type": "inductor", "name": "L", "nodes": ["x", "p"], "inductance_h": 1e-3},
                    {"type": "capacitor", "name": "CD", "nodes": ["p", "n"], "capacitance_f": 0.1,
                        "initial_voltage_v": 500.0},
                    {"type": "resistor", "name": "RD", "nodes": ["p", "n"], "resistance_ohm": 100.0},
                    {"type": "capacitor", "name": "CG", "nodes": ["n", "gnd"], "capacitance_f": 1e-16},
                    {"type": "switch", "name": "S", "nodes": ["p", "g"], "initially_closed": false,
                        "open_at_current_zero": false, "close_time_s": 10.0 * h},
                    {"type": "resistor", "name": "RG", "nodes": ["g", "gnd"], "resistance_ohm": 5e5},
                ]),
                method,
                solver,
                h,
                500.0,
                "g",
            );
            let out = run_model(&model);
            // From five steps after the closing on.
            let late = out.t.iter().zip(&out.rows).filter(|r| *r.0 > 15.5 * h);
            let largest = late.fold(0.0_f64, |m, r| m.max(r.1[0].abs()));
            println!("{method} {solver}: {largest:e} V");
            assert!(largest < 1e-5, "{method} {solver}: {largest:e} V");
        }
    }
}

/// Two dependent sources take the currents of two resistances to gnd back, up
/// to the last digit of their gains: that digit alone would hold (a0, a1). The
/// sums of the island beside it have a condition between 1e12 and the usual
/// limit of 5.6e14. They must not carry the part past the refused matrix.
#[test]
fn sums_above_the_stricter_limit_do_not_pass_a_refused_matrix() {
    let vccs = |name: &str, s: f64| {
        json!({"type": "vccs", "name": name, "control": ["a1", "gnd"],
            "output": ["a1", "gnd"], "transconductance_s": s})
    };
    let r = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let c = |name: &str, a: &str, b: &str, farads: f64| json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads});
    let components = json!([
        vccs("G1", -1477.563202780774),
        r("RX1", "a1", "gnd", 0.00067679),
        {"type": "inductor", "name": "L", "nodes": ["t", "gnd"], "inductance_h": 0.000126613},
        r("RX0", "a1", "gnd", 2.16633e-5),
        c("C1", "a0", "b2", 4.9641e-13),
        r("R1", "a0", "a1", 1.759e-6),
        c("C2", "t", "b1", 1.22125e-13),
        vccs("G0", -46161.01886600842),
        r("R2", "s", "t", 0.209035),
        r("R3", "b1", "b2", 1.19708e-6),
    ]);
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let m = model(components.clone(), method, solver, 5e-5, 24.0, "a0");
            let e = try_run(&m).map(|r| r.rows).expect_err("the run stops");
            let e = e.to_diagnostic();
            assert_eq!(e.code, "E200", "{method} {solver}: {e:?}");
        }
    }
}

/// Nodes that inductances alone join have singular nodal equations over the
/// first interval at t = 0+, which is then widened (W222). The sums make them
/// regular, but the second solution is refused there (E208): the interval is
/// widened as before #310, and the part is not bound for it. It was, and the
/// switch, which a control closes at t = 0, then stopped the run.
#[test]
fn a_second_solution_that_is_refused_widens_the_first_interval() {
    let rl = |name: &str, nodes: [[&str; 2]; 2], r: [f64; 2], l: [f64; 3]| {
        json!({"type": "coupled_rl", "name": name, "nodes": nodes, "impedance":
            {"type": "matrix", "resistance_ohm": [[r[0], 0.0], [0.0, r[1]]],
                "inductance_h": [[l[0], l[1]], [l[1], l[2]]]}})
    };
    let r = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let mut m = model(
        json!([
            r("RG", "g", "gnd", 814141.0),
            {"type": "capacitor", "name": "C", "nodes": ["a0", "gnd"], "capacitance_f": 1.63993e-14},
            r("RS2", "a2", "s2", 4.24681e-6),
            r("R1", "p1", "a0", 1.1595e-5),
            r("RS1", "a1", "s1", 2.40903e-5),
            rl("Z1", [["a0", "q1"], ["a1", "p1"]], [0.00570305, 7.93192],
                [0.0135355, -9.675848856075241e-5, 4.7143e-5]),
            rl("Z3", [["a2", "q3"], ["a3", "p3"]], [2.79714e-5, 1.1708],
                [6.6777e-6, -0.00010903630331458566, 0.0158021]),
            {"type": "voltage_source", "name": "E", "nodes": ["a2", "m"],
                "waveform": {"type": "dc", "value": 10.3889}},
            r("RS0", "a0", "s0", 2.12904e-5),
            r("R3", "p3", "gnd", 0.0250381),
            {"type": "inductor", "name": "L2", "nodes": ["a1", "a2"], "inductance_h": 8.07282e-6},
            {"type": "switch", "name": "S", "nodes": ["s2", "g"], "initially_closed": false,
                "open_at_current_zero": false, "command": "on"},
        ]),
        "trapezoidal",
        "sparse",
        1e-6,
        40.0,
        "g",
    );
    m["controls"] = json!([{"type": "constant", "name": "on", "value": 1.0}]);
    let out = run_model(&m);
    // Nothing drives a current through RG but the 1.6e-14 F.
    for (t, row) in out.t.iter().zip(&out.rows).skip(1) {
        assert!(row[0].abs() < 1e-6, "{t:e} s: {row:?}");
    }
}

/// The first interval at t = 0+ is one for the whole circuit. The nodal
/// equations of the island are singular over the default one, those of the
/// other circuit, which shares only gnd with it, are refused there (E208): the
/// wider interval, which the island needs without the sums, serves both, in
/// either order. When S opens 1e-3 of a step before a grid point, the condition
/// is above 1e12, which a part bound at t = 0+ would not pass.
#[test]
fn the_first_interval_widens_for_every_part() {
    let (h, two) = (1e-9, |kind: &str, name: &str, a: &str, b: &str, v: f64| {
        let key = match kind {
            "resistor" => "resistance_ohm",
            "inductor" => "inductance_h",
            _ => "capacitance_f",
        };
        json!({"type": kind, "name": name, "nodes": [a, b], key: v})
    });
    let source = |name: &str, a: &str, b: &str| {
        json!({"type": "voltage_source", "name": name, "nodes": [a, b],
            "waveform": {"type": "dc", "value": 100.0}})
    };
    let pair = vec![
        source("E", "s", "gnd"),
        two("resistor", "Rs", "s", "a", 1.0),
        two("inductor", "L1", "a", "x", 3e-3),
        two("resistor", "Rm", "x", "y", 1e-3),
        two("inductor", "L2", "y", "c", 2e-3),
        two("resistor", "Rl", "c", "gnd", 50.0),
        json!({"type": "switch", "name": "S", "nodes": ["c", "k"], "initially_closed": true,
            "open_at_current_zero": false, "open_time_s": (3.0 - 1e-3) * h}),
        two("resistor", "Rk", "k", "gnd", 50.0),
    ];
    let island = vec![
        source("EI", "p", "m"),
        two("resistor", "RI1", "m", "q", 1.0),
        two("inductor", "LI1", "q", "u", 3e-3),
        two("resistor", "RI2", "u", "v", 1e-3),
        two("inductor", "LI2", "v", "p", 2e-3),
        two("capacitor", "CI", "p", "gnd", 1e-14),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        for order in [[&pair, &island], [&island, &pair]] {
            let components = json!(order.into_iter().flatten().collect::<Vec<_>>());
            let mut m = switched(components, method, "sparse", h, 20.0);
            m["outputs"] = json!([{"type": "node_voltage", "node": "x"}]);
            for row in run_model(&m).rows {
                assert!((row[0] - 40.0).abs() < 0.05, "{method}: {row:?}");
            }
        }
    }
}

/// Two pairs of nodes behind 1 uohm that only 10 Gohm and, with 100 V in
/// series, 30 Gohm join: a divider that holds 25 V between the pairs. The
/// stray capacitances to gnd are 50 times weaker still: each pair floats
/// within the set of both, which floats itself.
#[test]
fn islands_within_an_island_keep_the_voltage_between_them() {
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut m = model(
                json!([
                    {"type": "resistor", "name": "RA", "nodes": ["a", "a1"], "resistance_ohm": 1e-6},
                    {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"],
                        "capacitance_f": 1e-16, "initial_voltage_v": 2012.5},
                    {"type": "resistor", "name": "RB", "nodes": ["b", "b1"], "resistance_ohm": 1e-6},
                    {"type": "capacitor", "name": "Cb", "nodes": ["b1", "gnd"],
                        "capacitance_f": 1e-16, "initial_voltage_v": 1987.5},
                    {"type": "resistor", "name": "R1", "nodes": ["a1", "b"], "resistance_ohm": 1e10},
                    {"type": "voltage_source", "name": "E", "nodes": ["a", "e"],
                        "waveform": {"type": "dc", "value": 100.0}},
                    {"type": "resistor", "name": "R2", "nodes": ["e", "b1"], "resistance_ohm": 3e10},
                ]),
                method,
                solver,
                5e-5,
                200.0,
                "a",
            );
            m["outputs"] = json!(["a", "b"].map(|n| json!({"type": "node_voltage", "node": n})));
            let out = run_model(&m);
            for (t, row) in out.t.iter().zip(&out.rows) {
                let off = (row[0] - 2012.5).abs().max((row[1] - 1987.5).abs());
                assert!(off < 1e-6, "{method} {solver} {t:e}: {row:?}");
            }
        }
    }
}

/// The secondary of a transformer 1:1 reaches gnd only through 1e-14 F at
/// either end. The ideal transformer writes the same coefficients for either
/// winding; its ports alone say that they are not joined.
#[test]
fn the_secondary_of_a_transformer_one_to_one_keeps_its_common_potential_at_long_steps() {
    for method in ["2s-dirk", "trapezoidal"] {
        for solver in ["dense", "sparse"] {
            let mut m = model(
                json!([
                    {"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"],
                        "waveform": {"type": "sine", "amplitude": 200.0, "frequency_hz": 50.0}},
                    {"type": "transformer", "name": "T", "windings": [["p", "gnd"], ["x", "y"]],
                        "rated_voltage_kv": [0.2, 0.2], "rated_power_mva": 0.1,
                        "rated_frequency_hz": 50.0, "impedance_percent": 4.0,
                        "resistance_percent": 1.0},
                    {"type": "resistor", "name": "RL", "nodes": ["x", "y"], "resistance_ohm": 1e-5},
                    {"type": "capacitor", "name": "Cx", "nodes": ["x", "gnd"], "capacitance_f": 1e-15},
                    {"type": "capacitor", "name": "Cy", "nodes": ["y", "gnd"], "capacitance_f": 1e-15},
                ]),
                method,
                solver,
                1e-4,
                500.0,
                "x",
            );
            m["outputs"] = json!(["x", "y"].map(|n| json!({"type": "node_voltage", "node": n})));
            let out = run_model(&m);
            for (t, row) in out.t.iter().zip(&out.rows) {
                let common = (row[0] + row[1]) / 2.0;
                assert!(common.abs() < 1e-9, "{method} {solver} {t:e}: {common:e} V");
            }
        }
    }
}
