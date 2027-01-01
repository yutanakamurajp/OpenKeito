//! A secondary winding that floats: its terminals reach gnd only through
//! small stray capacitances (#309). The circuit equations fix the common
//! potential of such a winding only through those capacitances, so the
//! condition estimate of the matrix grows as time_step_s / C. The rounding
//! that it measures is relative to the potentials of the secondary, not to
//! the 100 kV of the primary: a thyristor on the secondary must still see its
//! forward voltage of a few volts and fire.

mod common;

use common::*;
use serde_json::{json, Value};

/// 100 kV, 50 Hz behind 0.1 ohm and 10 mH, an ideal transformer 1/20000 (a
/// `cccs` and a `vcvs`), and on the secondary a thyristor fired from 2 ms
/// into 0.01 ohm and 10 uH. The secondary (a, q, r) reaches gnd only through
/// a capacitance `c` at each of its three nodes; with `grounded` the
/// secondary is held at q instead and the capacitances are left out.
fn secondary(c: f64, grounded: bool, method: &str, switching: &str) -> Value {
    let n = 5e-5;
    let q = if grounded { "gnd" } else { "q" };
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
            "waveform": {"type": "sine", "amplitude": 1e5, "frequency_hz": 50.0}}),
        json!({"type": "resistor", "name": "R1", "nodes": ["s", "s1"], "resistance_ohm": 0.1}),
        json!({"type": "inductor", "name": "L1", "nodes": ["s1", "p"], "inductance_h": 0.01}),
        json!({"type": "cccs", "name": "K1", "sense": ["x", "xs"], "output": ["p", "gnd"],
            "gain_a_per_a": -n}),
        json!({"type": "vcvs", "name": "K2", "control": ["p", "gnd"], "output": ["xs", q],
            "gain_v_per_v": n}),
        json!({"type": "resistor", "name": "R2", "nodes": ["x", "k"], "resistance_ohm": 1e-5}),
        json!({"type": "inductor", "name": "L2", "nodes": ["k", "a"], "inductance_h": 1e-6}),
        json!({"type": "thyristor", "name": "T1", "nodes": ["a", "r"], "gate": "g"}),
        json!({"type": "resistor", "name": "Rd", "nodes": ["r", "d"], "resistance_ohm": 0.01}),
        json!({"type": "inductor", "name": "Ld", "nodes": ["d", q], "inductance_h": 1e-5}),
    ];
    if !grounded {
        for (name, node) in [("Ca", "a"), ("Cq", "q"), ("Cr", "r")] {
            components.push(
                json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"],
                "capacitance_f": c}),
            );
        }
    }
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.02, "initialization": "none",
            "method": method, "switching": switching},
        "components": components,
        "controls": [{"type": "step", "name": "g", "time_s": 2e-3, "before": 0.0, "after": 1.0}],
        "outputs": [{"type": "branch_current", "component": "T1"}],
    })
}

/// The same circuit with the inductance of the primary split by a line of
/// 20 km (a travel time of 68 us), so that the secondary is a part of its
/// own that takes its own switching actions.
fn divided(model: Value) -> Value {
    let mut m = model;
    for c in m["components"].as_array_mut().unwrap() {
        if c["name"] == "L1" {
            c["nodes"] = json!(["s1", "m"]);
        }
    }
    m["components"].as_array_mut().unwrap().push(json!({
        "type": "bergeron_line", "name": "LN", "nodes": [["m"], ["p"]], "length_km": 20.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.02]],
            "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}}));
    m["simulation"]["partitioning"] = "every_line".into();
    m
}

fn closings(r: &Run) -> Vec<f64> {
    r.stats
        .events
        .iter()
        .filter(|e| e.component == "T1" && e.action == "close")
        .map(|e| e.time_s)
        .collect()
}

/// The largest difference of the thyristor current from the run with the
/// secondary held at gnd, relative to the largest current of that run.
fn difference(floating: &Run, grounded: &Run) -> f64 {
    let k = floating.col("I(T1)");
    let peak = grounded.rows.iter().fold(0.0_f64, |m, r| m.max(r[k].abs()));
    let diff = floating
        .rows
        .iter()
        .zip(&grounded.rows)
        .fold(0.0_f64, |m, (a, b)| m.max((a[k] - b[k]).abs()));
    diff / peak
}

#[test]
fn a_thyristor_on_a_floating_secondary_fires_at_its_gate() {
    // With 2e-14 F the condition estimate at the gate is 7.3e9 (2s-dirk) and
    // 1.26e10 (trapezoidal): 1e-14 of it times the 59 kV that the primary
    // had reached was 4.3 V and 7.4 V, above the forward voltage of 2.9 V,
    // and the thyristor never fired. The rounding of the potentials of its
    // own terminals (a few volts) is below 1 mV.
    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            for divide in [false, true] {
                let build = |grounded| {
                    let m = secondary(2e-14, grounded, method, switching);
                    if divide {
                        divided(m)
                    } else {
                        m
                    }
                };
                let floating = run_model(&build(false));
                let grounded = run_model(&build(true));
                let c = closings(&floating);
                let d = difference(&floating, &grounded);
                println!(
                    "{method} {switching} divided {divide}: closes at {c:?}, difference {d:e}"
                );
                assert_eq!(
                    floating.stats.switching_by_parts, divide,
                    "{method} {switching}"
                );
                assert!(
                    !c.is_empty(),
                    "{method} {switching} {divide}: T1 never fires"
                );
                assert!(
                    (c[0] - 2e-3).abs() < 1e-9,
                    "{method} {switching} {divide}: {c:?}"
                );
                assert!(d < 1e-6, "{method} {switching} {divide}: {d:e}");
                assert!(
                    floating.stats.warnings.iter().all(|w| w.code != "W274"),
                    "{method} {switching} {divide}: {:?}",
                    floating.stats.warnings
                );
            }
        }
    }
}

fn openings(r: &Run) -> Vec<f64> {
    r.stats
        .events
        .iter()
        .filter(|e| e.component == "T1" && e.action == "open")
        .map(|e| e.time_s)
        .collect()
}

#[test]
fn a_thyristor_on_a_floating_secondary_opens_at_its_current_zero() {
    // With 2e-15 F the condition estimate is 1.26e11 (2s-dirk) and 2.1e11
    // (trapezoidal) at 10 us. A current threshold of 1e-14 of it times the
    // largest current kept the thyristor conducting past its current zero
    // (#313): with "grid" until the next grid point (-1.6 A), with
    // "interpolated" until the grid point that ends the step of the zero
    // (-0.28 A), later than with the secondary held at gnd. The rounding of
    // that condition lies in the common potential of the secondary, not in
    // its currents: the current threshold stays 1e-6 of the largest current.
    // Before #313, 6 of these 8 runs failed; the two of 2s-dirk in the
    // divided circuit ("grid" and "interpolated") opened at the same instant
    // as the grounded secondary already.
    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            for divide in [false, true] {
                let build = |grounded| {
                    let mut m = secondary(2e-15, grounded, method, switching);
                    m["simulation"]["end_time_s"] = 0.03.into();
                    if divide {
                        divided(m)
                    } else {
                        m
                    }
                };
                let floating = run_model(&build(false));
                let grounded = run_model(&build(true));
                let (f, g) = (openings(&floating), openings(&grounded));
                let d = difference(&floating, &grounded);
                println!(
                    "{method} {switching} divided {divide}: opens at {f:?} ({g:?} held at gnd), \
                     difference {d:e}"
                );
                assert!(!g.is_empty(), "{method} {switching} {divide}");
                assert_eq!(
                    f.len(),
                    g.len(),
                    "{method} {switching} {divide}: {f:?} {g:?}"
                );
                for (a, b) in f.iter().zip(&g) {
                    assert!(
                        (a - b).abs() < 1e-9,
                        "{method} {switching} {divide}: {f:?} {g:?}"
                    );
                }
                assert!(d < 1e-6, "{method} {switching} {divide}: {d:e}");
            }
        }
    }
}

/// `secondary` with every stray capacitance charged to 1e5 V.
fn charged(c: f64, method: &str) -> Value {
    let mut model = secondary(c, false, method, "grid");
    for c in model["components"].as_array_mut().unwrap() {
        if c["type"] == "capacitor" {
            c["initial_voltage_v"] = 1e5.into();
        }
    }
    model
}

#[test]
fn a_thyristor_on_a_charged_floating_secondary_fires_at_its_gate() {
    // The secondary starts at 1e5 V. The equation of its charge (#310) keeps
    // the rounding of that potential out of the voltage of the thyristor:
    // before it, about 7 V of rounding hid the forward voltage of 3 V.
    for method in ["2s-dirk", "trapezoidal"] {
        let out = run_model(&charged(2e-14, method));
        let c = closings(&out);
        assert!((c[0] - 2e-3).abs() < 1e-9, "{method}: {c:?}");
        let w = &out.stats.warnings;
        assert!(w.iter().all(|w| w.code != "W274"), "{method}: {w:?}");
        let grounded = run_model(&secondary(0.0, true, method, "grid"));
        let k = out.col("I(T1)");
        let peak = grounded.rows.iter().fold(0.0_f64, |m, r| m.max(r[k].abs()));
        for (a, b) in out.rows.iter().zip(&grounded.rows) {
            assert!((a[k] - b[k]).abs() < 1e-6 * peak, "{method}");
        }
    }
}

#[test]
fn a_thyristor_on_a_secondary_held_at_a_high_potential_fires_at_its_gate() {
    // 1e10 ohm hold the secondary at 1e5 V, so that it does not float and no
    // equation is replaced (#310). At 2 ms the forward voltage is 5 V times
    // sin(36 deg), 2.94 V, below 1e-14 times the condition times 1e5 V, but the
    // rounding of that voltage itself is far below it (#391), and the thyristor
    // fires as on the secondary held at gnd.
    //
    // Its current, 5 V / 2 ohm at the most, is the voltage across its 1e-3 ohm.
    // Each of the two potentials is known to 1e5 V times the epsilon of a double:
    // 4.4e-8 A. The 1e10 ohm take at most 5 V / 1e10 ohm, 5e-10 A.
    let peak = 5.0 / 2.0;
    let tolerance = 2.0 * 1e5 * f64::EPSILON / 1e-3 + 5.0 / 1e10;
    for method in ["2s-dirk", "trapezoidal"] {
        let one_ohm = |mut model: Value| {
            for c in model["components"].as_array_mut().unwrap() {
                if c["name"] == "R2" || c["name"] == "Rd" {
                    c["resistance_ohm"] = 1.0.into();
                }
            }
            model
        };
        let mut held = one_ohm(charged(2e-16, method));
        let components = held["components"].as_array_mut().unwrap();
        components.push(
            json!({"type": "voltage_source", "name": "EG", "nodes": ["h", "gnd"],
            "waveform": {"type": "dc", "value": 1e5}}),
        );
        components.push(
            json!({"type": "resistor", "name": "RG", "nodes": ["h", "q"],
            "resistance_ohm": 1e10}),
        );
        let held = run_model(&held);
        let grounded = run_model(&one_ohm(secondary(0.0, true, method, "grid")));
        // The rounding from the condition would hide the 3 V.
        assert!(1e-14 * held.stats.max_condition_estimate * 1e5 > 5.0);
        assert_eq!(closings(&held), [2e-3], "{method}");
        assert_eq!(closings(&grounded), [2e-3], "{method}");
        assert_eq!(openings(&held), openings(&grounded), "{method}");
        let w = &held.stats.warnings;
        assert!(w.iter().all(|w| w.code != "W274"), "{method}: {w:?}");
        let d = difference(&held, &grounded);
        assert!(d * peak < tolerance, "{method}: {d:e}");
    }
}

#[test]
fn a_thyristor_on_a_secondary_at_a_high_potential_fires_at_its_gate() {
    // The secondary starts at 1e5 V (every stray capacitance charged to it):
    // 1e-14 times the condition estimate of 7.3e9 times 1e5 V is about 7 V, above
    // the forward voltage of 2.94 V, and the thyristor stayed blocking (#309). The
    // rounding of that voltage itself is far below it (#391, ADR 0032), and the
    // thyristor fires at 2 ms, as on the secondary held at gnd.
    for divide in [false, true] {
        let build = |grounded| {
            let mut m = secondary(2e-14, grounded, "2s-dirk", "grid");
            for c in m["components"].as_array_mut().unwrap() {
                if c["type"] == "capacitor" {
                    c["initial_voltage_v"] = 1e5.into();
                }
            }
            if divide {
                divided(m)
            } else {
                m
            }
        };
        let (floating, grounded) = (run_model(&build(false)), run_model(&build(true)));
        assert_eq!(closings(&floating), [2e-3], "divided {divide}");
        assert_eq!(closings(&grounded), [2e-3], "divided {divide}");
        assert_eq!(openings(&floating), openings(&grounded), "divided {divide}");
        let d = difference(&floating, &grounded);
        assert!(d < 1e-9, "divided {divide}: {d:e}");
        let warnings = &floating.stats.warnings;
        assert!(warnings.iter().all(|w| w.code != "W274"), "{warnings:?}");
    }
}

/// Three sources of 200 V (their sum 0) in a delta, each behind 1e-5 ohm and
/// 1 uH, with a capacitance `c` from every corner to gnd: the common
/// potential (V(a) + V(b) + V(c)) / 3 is 0 exactly, since no current leaves
/// the delta.
fn delta(c: f64, method: &str) -> Value {
    let corners = ["a", "b", "c"];
    let mut components = Vec::new();
    for (i, phase) in [90.0, -30.0, -150.0].into_iter().enumerate() {
        let (p, q) = (corners[i], corners[(i + 1) % 3]);
        let (m, k) = (format!("m{i}"), format!("k{i}"));
        components.push(json!({"type": "voltage_source", "name": format!("E{i}"),
            "nodes": [p, m], "waveform": {"type": "sine", "amplitude": 200.0,
            "frequency_hz": 50.0, "phase_deg": phase}}));
        components.push(
            json!({"type": "resistor", "name": format!("R{i}"), "nodes": [m, k],
            "resistance_ohm": 1e-5}),
        );
        components.push(
            json!({"type": "inductor", "name": format!("L{i}"), "nodes": [k, q],
            "inductance_h": 1e-6}),
        );
        components.push(
            json!({"type": "capacitor", "name": format!("C{i}"), "nodes": [p, "gnd"],
            "capacitance_f": c}),
        );
    }
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.02, "initialization": "none",
            "method": method},
        "components": components,
        "outputs": corners.iter().map(|n| json!({"type": "node_voltage", "node": n}))
            .collect::<Vec<_>>(),
    })
}

#[test]
fn the_common_potential_of_a_floating_delta_stays_at_zero() {
    // Against the 1e5 S of the resistors, each capacitance holds the common
    // potential of the delta with 3.4e-7 S (2s-dirk) or 2e-7 S (trapezoidal).
    // The rounding of the factors and of the sums of the matrix moved it by
    // 1.2 V (2s-dirk) and 0.99 V (trapezoidal) in 20 ms; the refinement of
    // the solutions keeps it below 2e-5 V.
    for method in ["2s-dirk", "trapezoidal"] {
        let model = delta(1e-12, method);
        let out = run_model(&model);
        let cols = ["V(a)", "V(b)", "V(c)"].map(|c| out.col(c));
        let common = out.rows.iter().fold(0.0_f64, |m, r| {
            m.max((cols.iter().map(|&k| r[k]).sum::<f64>() / 3.0).abs())
        });
        let corner = out
            .rows
            .iter()
            .fold(0.0_f64, |m, r| m.max(r[cols[0]].abs()));
        println!("{method}: common potential up to {common:e} V, V(a) up to {corner} V");
        assert!(common < 1e-2, "{method}: {common:e}");
        assert!(corner > 50.0, "{method}: {corner}");
        let w = diagnostics(&model);
        assert!(w.iter().any(|d| d.code == "W145"), "{w:?}");
    }
}

#[test]
fn a_floating_secondary_does_not_grow_at_short_steps() {
    // With 2e-15 F at 1 us, the rounding of the sums of the matrix acts as a
    // conductance of the size of the rounding of 1e5 S from the secondary to
    // gnd, against the 7e-9 S of each capacitance: under 2s-dirk the
    // potential of the secondary grew to 9.8e7 V (W223). Refined, it stays
    // at the few volts of the secondary.
    for method in ["2s-dirk", "trapezoidal"] {
        let mut model = secondary(2e-15, false, method, "grid");
        model["simulation"]["time_step_s"] = 1e-6.into();
        model["outputs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "node_voltage", "node": "q"}));
        let out = run_model(&model);
        let k = out.col("V(q)");
        let largest = out.rows.iter().fold(0.0_f64, |m, r| m.max(r[k].abs()));
        let c = closings(&out);
        let codes: Vec<&str> = out.stats.warnings.iter().map(|w| w.code).collect();
        println!("{method}: V(q) up to {largest:e} V, closes at {c:?}, {codes:?}");
        assert!(!codes.contains(&"W223"), "{method}: {codes:?}");
        assert!(largest < 10.0, "{method}: {largest:e}");
        assert!((c[0] - 2e-3).abs() < 1e-9, "{method}: {c:?}");
    }
}

#[test]
fn the_common_potential_of_a_transformer_secondary_stays() {
    // A transformer 0.2/0.2 kV whose secondary feeds 0.1 ohm and reaches gnd
    // only through 2e-15 F at either end: its ideal transformer holds only
    // the voltage across the winding, so the secondary is a floating island.
    // Without the refinement its common potential moved by 0.28 V
    // (trapezoidal) and 0.23 V (2s-dirk) in 0.1 s; refined, by 3e-3 V.
    for method in ["2s-dirk", "trapezoidal"] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 0.1, "initialization": "none",
                "method": method},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["p", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
                {"type": "transformer", "name": "T1", "windings": [["p", "gnd"], ["a", "q"]],
                 "rated_voltage_kv": [0.2, 0.2], "rated_power_mva": 0.1,
                 "rated_frequency_hz": 50.0, "impedance_percent": 4.0, "resistance_percent": 1.0},
                {"type": "resistor", "name": "RL", "nodes": ["a", "q"], "resistance_ohm": 0.1},
                {"type": "capacitor", "name": "CA", "nodes": ["a", "gnd"], "capacitance_f": 2e-15},
                {"type": "capacitor", "name": "CQ", "nodes": ["q", "gnd"], "capacitance_f": 2e-15},
            ],
            "outputs": [{"type": "node_voltage", "node": "a"}, {"type": "node_voltage", "node": "q"}],
        });
        let out = run_model(&model);
        let (a, q) = (out.col("V(a)"), out.col("V(q)"));
        let common = out
            .rows
            .iter()
            .fold(0.0_f64, |m, r| m.max(((r[a] + r[q]) / 2.0).abs()));
        let across = out
            .rows
            .iter()
            .fold(0.0_f64, |m, r| m.max((r[a] - r[q]).abs()));
        println!("{method}: common potential up to {common:e} V, V(a) - V(q) up to {across} V");
        assert!(common < 2e-2, "{method}: {common:e}");
        assert!(across > 90.0, "{method}: {across}");
        let w = diagnostics(&model);
        assert!(w.iter().any(|d| d.code == "W145"), "{w:?}");
    }
}

#[test]
fn a_secondary_beside_a_large_conductance_takes_two_steps_of_refinement() {
    // An ideal transformer 1:1 (a `cccs` and a `vcvs`) of 200 V behind 1e-5
    // ohm and 1 uH, 0.1 ohm across the secondary and 2e-15 F from either end
    // to gnd: a step of refinement shrinks the error only by 2.7e-3
    // (2s-dirk) and 4.7e-3 (trapezoidal). One step left the common potential
    // (exactly 0) at 1.8 V and 3.6 V; the second step that this contraction
    // asks for leaves 7e-3 V and 1.6e-2 V. Unrefined it grew to 5.7e9 V.
    for method in ["2s-dirk", "trapezoidal"] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 0.02, "initialization": "none",
                "method": method},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["p", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 200.0, "frequency_hz": 50.0}},
                {"type": "cccs", "name": "K1", "sense": ["x", "xs"], "output": ["p", "gnd"],
                 "gain_a_per_a": -1.0},
                {"type": "vcvs", "name": "K2", "control": ["p", "gnd"], "output": ["xs", "q"],
                 "gain_v_per_v": 1.0},
                {"type": "resistor", "name": "R2", "nodes": ["x", "k"], "resistance_ohm": 1e-5},
                {"type": "inductor", "name": "L2", "nodes": ["k", "a"], "inductance_h": 1e-6},
                {"type": "resistor", "name": "RL", "nodes": ["a", "q"], "resistance_ohm": 0.1},
                {"type": "capacitor", "name": "Ca", "nodes": ["a", "gnd"], "capacitance_f": 2e-15},
                {"type": "capacitor", "name": "Cq", "nodes": ["q", "gnd"], "capacitance_f": 2e-15},
            ],
            "outputs": [{"type": "node_voltage", "node": "a"}, {"type": "node_voltage", "node": "q"}],
        });
        let out = run_model(&model);
        let (a, q) = (out.col("V(a)"), out.col("V(q)"));
        let common = out
            .rows
            .iter()
            .fold(0.0_f64, |m, r| m.max(((r[a] + r[q]) / 2.0).abs()));
        println!("{method}: common potential up to {common:e} V");
        assert!(common < 0.1, "{method}: {common:e}");
    }
}
