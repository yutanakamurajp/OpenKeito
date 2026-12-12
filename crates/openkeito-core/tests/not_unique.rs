//! Circuits whose equations rounding errors alone solve (#2): entries that
//! cancel to a rounding error, which the factorization took for a value. The
//! run used to complete with a solution that changed with the order of the
//! components and the solver; it must now stop, with E208 (or with E200
//! where the cancellation happens to be exact in that order). Most values
//! come from the random families of the study of #2, where the run
//! completed. Close to them, but unique, a circuit still runs to the last
//! bit as before (`gains_off_by_1e_10_*`).

mod common;

use common::try_run;
use openkeito_core::SimError;
use serde_json::{json, Value};

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn vccs(name: &str, node: &str, siemens: f64) -> Value {
    json!({"type": "vccs", "name": name, "control": [node, "gnd"], "output": ["gnd", node],
        "transconductance_s": siemens})
}

fn dc_current(name: &str, from: &str, to: &str, amperes: f64) -> Value {
    json!({"type": "current_source", "name": name, "nodes": [from, to],
        "waveform": {"type": "dc", "value": amperes}})
}

fn sine_current(name: &str, from: &str, to: &str) -> Value {
    json!({"type": "current_source", "name": name, "nodes": [from, to],
        "waveform": {"type": "sine", "amplitude": 1.0, "frequency_hz": 50.0, "phase_deg": 30.0}})
}

fn inductor(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

fn capacitor(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn model(components: &[Value], nodes: &[&str], initialization: &str, solver: &str) -> Value {
    let outputs: Vec<Value> = nodes
        .iter()
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    json!({
        "format": "openkeito-model", "version": "0.21",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 1e-3, "method": "trapezoidal",
            "initialization": initialization, "linear_solver": solver},
        "components": components,
        "outputs": outputs
    })
}

/// The components in their order, reversed, and in `count - 2` orders of a
/// fixed pseudo-random shuffle.
fn orders(components: &[Value], count: usize) -> Vec<Vec<Value>> {
    let mut all = vec![components.to_vec()];
    all.push(components.iter().rev().cloned().collect());
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    while all.len() < count {
        let mut p = components.to_vec();
        for i in (1..p.len()).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            p.swap(i, (state % (i as u64 + 1)) as usize);
        }
        all.push(p);
    }
    all
}

/// Every order of `orders` (or all of them) with both solvers must fail with
/// E200 or E208. Returns the errors of the runs.
fn never_completes(
    what: &str,
    components: &[Value],
    nodes: &[&str],
    initialization: &str,
    count: usize,
) -> Vec<SimError> {
    let mut errors = Vec::new();
    for (k, order) in orders(components, count).iter().enumerate() {
        for solver in ["dense", "sparse"] {
            match try_run(&model(order, nodes, initialization, solver)) {
                Ok(run) => panic!(
                    "{what}: order {k} with the {solver} solver completed: {:?}",
                    run.rows.first()
                ),
                Err(e) => {
                    let code = e.to_diagnostic().code;
                    assert!(
                        code == "E200" || code == "E208",
                        "{what}: order {k}, {solver}: {:?}",
                        e.to_diagnostic()
                    );
                    errors.push(e);
                }
            }
        }
    }
    errors
}

/// The errors E208 among `errors`; there must be one.
fn not_unique(what: &str, errors: &[SimError]) -> Vec<openkeito_model::Diagnostic> {
    let found: Vec<_> = errors
        .iter()
        .map(SimError::to_diagnostic)
        .filter(|d| d.code == "E208")
        .collect();
    assert!(!found.is_empty(), "{what}: no E208");
    found
}

/// All orders of `items`.
fn permutations(items: &[Value]) -> Vec<Vec<Value>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut all = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut p in permutations(&rest) {
            p.insert(0, first.clone());
            all.push(p);
        }
    }
    all
}

#[test]
fn a_conductance_that_a_vccs_cancels_is_not_unique() {
    // 10 ohm and 5 ohm from n to gnd and a vccs that draws 0.3 S of V(n)
    // back: 0.1 + 0.2 - 0.3 is a rounding error. The run gave 3.6e16 V.
    let components = [
        resistor("Ra", "n", "gnd", 10.0),
        resistor("Rb", "n", "gnd", 5.0),
        vccs("G", "n", 0.3),
        dc_current("J", "gnd", "n", 1.0),
    ];
    let mut errors = Vec::new();
    for order in permutations(&components) {
        for solver in ["dense", "sparse"] {
            match try_run(&model(&order, &["n"], "none", solver)) {
                Ok(_) => panic!("completed with the {solver} solver"),
                Err(e) => errors.push(e),
            }
        }
    }
    assert_eq!(errors.len(), 48);
    for d in not_unique("one node", &errors) {
        assert_eq!(d.path, "V(n)");
        assert!(
            d.message
                .starts_with("the solution at t = 0e0 s is not unique to working precision"),
            "{}",
            d.message
        );
        assert!(d.message.contains("limit 5.6e14"), "{}", d.message);
        // The order of the names follows the entries; all three are named.
        assert!(
            d.hint
                .starts_with("Contributions to the equations of V(n) cancel: "),
            "{}",
            d.hint
        );
        for name in ["\"Ra\"", "\"Rb\"", "\"G\""] {
            assert!(d.hint.contains(name), "{}", d.hint);
        }
        assert_eq!(d.about.len(), 3, "{:?}", d.about);
    }
}

/// Two nodes, each with conductances to gnd that a vccs cancels, joined by
/// `between` ohm and driven across by 1 A: their difference is fixed, their
/// common mode only by rounding (family f2 of #2).
fn common_mode() -> Vec<Value> {
    vec![
        resistor("Rn_0", "n", "gnd", 2900.0),
        resistor("Rn_1", "n", "gnd", 4.9),
        resistor("Rn_2", "n", "gnd", 0.0012),
        resistor("Rn_3", "n", "gnd", 2.3),
        vccs("Gn", "n", 833.9725424022683),
        resistor("Rm_0", "m", "gnd", 0.0016),
        resistor("Rm_1", "m", "gnd", 84.0),
        vccs("Gm", "m", 625.0119047619048),
        resistor("Rnm", "n", "m", 13.0),
        dc_current("J", "m", "n", 1.0),
    ]
}

#[test]
fn a_common_mode_that_vccs_cancel_is_not_unique() {
    let errors = never_completes("common mode", &common_mode(), &["n", "m"], "none", 8);
    not_unique("common mode", &errors);
    // Through a chain of resistors between the two nodes (f7).
    let mut chain = common_mode();
    chain.retain(|c| c["name"] != "Rnm");
    chain.extend([
        resistor("Rc0", "n", "k0", 22.0),
        resistor("Rc1", "k0", "k1", 100.0),
        resistor("Rend", "k1", "m", 40.0),
    ]);
    never_completes("chain", &chain, &["n", "m"], "none", 8);
}

#[test]
fn a_vcvs_with_a_loop_gain_of_one_is_not_unique() {
    // The vcvs A amplifies the divider R1-R2 of its own output by exactly
    // its inverse (f4).
    let components = [
        resistor("Rs", "s", "o", 11.0),
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 100.0}}),
        resistor("Rp", "p", "gnd", 0.22),
        resistor("Ro", "o", "p", 0.00015),
        resistor("R2", "m", "gnd", 220.0),
        resistor("R1", "o", "m", 0.96),
        json!({"type": "vcvs", "name": "A", "control": ["m", "gnd"], "output": ["o", "gnd"],
            "gain_v_per_v": 1.0043636363636363}),
    ];
    let errors = never_completes("vcvs", &components, &["o", "m"], "none", 8);
    not_unique("vcvs", &errors);
}

#[test]
fn a_lossless_resonance_at_the_frequency_of_the_steady_state_is_not_unique() {
    // Two nodes at parallel resonance at 50 Hz, driven across (f5), and
    // one node at resonance driven by a current (f6): the phasor solution.
    let across = [
        inductor("L1", "n", "gnd", 9e-05),
        capacitor("C2", "m", "gnd", 1.1013172135036716e-06),
        resistor("Rnm", "n", "m", 46.0),
        inductor("L2", "m", "gnd", 9.2),
        capacitor("C1", "n", "gnd", 0.11257909293593084),
        sine_current("J", "m", "n"),
    ];
    let one = [
        inductor("L1", "n", "gnd", 1.1),
        capacitor("C1", "n", "gnd", 9.211016694757978e-06),
        sine_current("J", "gnd", "n"),
    ];
    for (what, components, nodes) in [
        ("across", &across[..], &["n", "m"][..]),
        ("one node", &one[..], &["n"][..]),
    ] {
        let errors = never_completes(what, components, nodes, "steady_state", 6);
        for d in not_unique(what, &errors) {
            assert!(
                d.message
                    .starts_with("the steady-state (phasor) solution at 50 Hz is not unique"),
                "{what}: {}",
                d.message
            );
        }
    }
}

#[test]
fn a_common_mode_in_the_steady_state_is_not_unique() {
    // The common mode of `common_mode` with the steady state at dc (f8),
    // and with an inductor between the nodes (f9).
    let errors = never_completes("dc", &common_mode(), &["n", "m"], "steady_state", 8);
    not_unique("dc", &errors);
    let components = [
        resistor("Rn_2", "n", "gnd", 0.002),
        resistor("Rx", "x", "m", 120.0),
        inductor("Lx", "n", "x", 0.01),
        resistor("Rn_3", "n", "gnd", 20.0),
        dc_current("J", "m", "n", 1.0),
        resistor("Rm_0", "m", "gnd", 0.059),
        vccs("Gm", "m", 311.0667996011964),
        vccs("Gn", "n", 500.821452991453),
        resistor("Rm_1", "m", "gnd", 0.0034),
        resistor("Rnm", "n", "m", 2500.0),
        resistor("Rn_1", "n", "gnd", 450.0),
        resistor("Rn_0", "n", "gnd", 1.3),
    ];
    let errors = never_completes(
        "dc with an inductor",
        &components,
        &["n", "m"],
        "steady_state",
        8,
    );
    not_unique("dc with an inductor", &errors);
}

#[test]
fn a_common_mode_beside_a_capacitor_is_not_unique_at_t_0() {
    // A capacitor across the common mode (f10): the default interval at
    // t = 0+ is singular, and a widened one (W222) used to pass.
    let components = [
        resistor("Rm_2", "m", "gnd", 2.1),
        resistor("Ry", "y", "m", 3300.0),
        vccs("Gm", "m", 6.280112044817927),
        resistor("Rn_2", "n", "gnd", 0.71),
        resistor("Rn_0", "n", "gnd", 360.0),
        resistor("Rnm", "n", "m", 3500.0),
        capacitor("Cx", "n", "y", 2.1e-07),
        vccs("Gn", "n", 626.4737284820031),
        resistor("Rn_1", "n", "gnd", 16.0),
        resistor("Rm_0", "m", "gnd", 3.0),
        resistor("Rm_3", "m", "gnd", 0.25),
        dc_current("J", "m", "n", 1.0),
        resistor("Rn_3", "n", "gnd", 0.0016),
        resistor("Rm_1", "m", "gnd", 0.68),
    ];
    let errors = never_completes("capacitor", &components, &["n", "m"], "none", 8);
    not_unique("capacitor", &errors);
}

#[test]
fn gains_off_by_1e_10_are_unique_and_solved() {
    // One node: the vccs draws (1 - 1e-10) 0.3 S, 3e-11 S less than the
    // resistors give: V(n) = 1 A / 3e-11 S. The value of the vccs is
    // rounded to 1e-16 of 0.3 S, 2e-6 of the 3e-11 S.
    let delta = 1e-10;
    let one = [
        resistor("Ra", "n", "gnd", 10.0),
        resistor("Rb", "n", "gnd", 5.0),
        vccs("G", "n", 0.3 * (1.0 - delta)),
        dc_current("J", "gnd", "n", 1.0),
    ];
    for order in orders(&one, 6) {
        for solver in ["dense", "sparse"] {
            let run = try_run(&model(&order, &["n"], "none", solver))
                .unwrap_or_else(|e| panic!("{:?}", e.to_diagnostic()));
            let exact = 1.0 / (0.3 * delta);
            for row in &run.rows {
                assert!((row[0] - exact).abs() < 1e-4 * exact, "{row:?}");
            }
        }
    }
    // The common mode of `common_mode` with both vccs 1e-10 below the sums
    // of their conductances: (a + g) Vn - g Vm = J, -g Vn + (b + g) Vm = -J
    // with a = 1e-10 Gn, b = 1e-10 Gm and g = 1 / 13 S.
    let mut near = common_mode();
    for c in near.iter_mut() {
        if c["type"] == "vccs" {
            let g = c["transconductance_s"].as_f64().unwrap();
            c["transconductance_s"] = json!(g * (1.0 - delta));
        }
    }
    let (a, b, g) = (
        delta * 833.9725424022683,
        delta * 625.0119047619048,
        1.0 / 13.0,
    );
    let det = a * b + g * (a + b);
    let (vn, vm) = (b / det, -a / det);
    for order in orders(&near, 8) {
        for solver in ["dense", "sparse"] {
            let run = try_run(&model(&order, &["n", "m"], "none", solver))
                .unwrap_or_else(|e| panic!("{:?}", e.to_diagnostic()));
            for row in &run.rows {
                assert!((row[0] - vn).abs() < 1e-4 * vn.abs(), "{row:?} {vn} {vm}");
                assert!((row[1] - vm).abs() < 1e-4 * vm.abs(), "{row:?} {vn} {vm}");
            }
        }
    }
}

#[test]
fn a_common_mode_that_a_closing_switch_makes_is_not_unique_from_then_on() {
    // Each node gets a third resistor to gnd through a switch that closes at
    // 0.5 ms; the vccs cancel the three (f12). Before, the solution is unique.
    let mut components = Vec::new();
    for t in ["n", "m"] {
        let s = format!("s{t}");
        components.extend([
            resistor(&format!("Ra{t}"), t, "gnd", 5000.0),
            resistor(&format!("Rb{t}"), t, "gnd", 0.0011),
            resistor(&format!("Rc{t}"), t, &s, 2000.0),
            json!({"type": "switch", "name": format!("S{t}"), "nodes": [s, "gnd"],
                "initially_closed": false, "close_time_s": 5e-4}),
            vccs(&format!("G{t}"), t, 909.0916090909091),
        ]);
    }
    components.extend([
        resistor("Rnm", "n", "m", 0.4),
        dc_current("J", "m", "n", 1.0),
    ]);
    let errors = never_completes("switch", &components, &["n", "m"], "none", 8);
    for e in &errors {
        match e {
            SimError::NotUnique { equations, .. } => match equations {
                openkeito_core::Equations::Run { time_s } => {
                    assert!(*time_s >= 5e-4 - 1e-12, "{time_s}")
                }
                other => panic!("{other:?}"),
            },
            SimError::Singular { time_s, .. } => assert!(*time_s >= 5e-4 - 1e-12, "{time_s}"),
            other => panic!("{:?}", other.to_diagnostic()),
        }
    }
    not_unique("switch", &errors);
}

#[test]
fn a_ccvs_whose_transresistance_is_the_resistance_of_its_loop_is_not_unique() {
    // The ccvs H reads the current of its own loop through R1 and R2, whose
    // resistances add up to its transresistance (f3); two equal sources
    // drive the loop.
    let components = [
        json!({"type": "ccvs", "name": "H", "sense": ["c", "gnd"], "output": ["a", "gnd"],
            "transresistance_ohm": 6.3000039}),
        resistor("R1", "a", "b", 3.9e-06),
        resistor("R2", "b", "d", 6.3),
        json!({"type": "voltage_source", "name": "E1", "nodes": ["d", "e"],
            "waveform": {"type": "dc", "value": 100.0}}),
        json!({"type": "voltage_source", "name": "E2", "nodes": ["c", "e"],
            "waveform": {"type": "dc", "value": 100.0}}),
    ];
    never_completes("ccvs", &components, &["a", "b"], "none", 16);
}

#[test]
fn a_cancellation_of_c_over_eps_at_t_0_widens_the_interval() {
    // The vccs cancels 10 ohm, 5 ohm and C / eps of the capacitor at the
    // default interval of t = 0+ (eps = 1e-6 h) only: there the nodal and the
    // second matrix are both singular to rounding, and the nodal solution used
    // to stay, 1e16 to 1e32 V in the row of t = 0. A wider interval (W222)
    // is regular.
    let h: f64 = 1e-4;
    let eps = 1e-6 * h;
    let mut runs = 0;
    for c in [7e-12, 1.3e-11, 2.7e-11, 4.4e-11] {
        let components = [
            resistor("Ra", "n", "gnd", 10.0),
            resistor("Rb", "n", "gnd", 5.0),
            capacitor("C", "n", "gnd", c),
            vccs("G", "n", 0.1 + 0.2 + c / eps),
            dc_current("J", "gnd", "n", 1.0),
        ];
        for method in ["trapezoidal", "2s-dirk"] {
            for order in orders(&components, 6) {
                for solver in ["dense", "sparse"] {
                    let mut m = model(&order, &["n"], "none", solver);
                    m["simulation"]["method"] = method.into();
                    runs += 1;
                    match try_run(&m) {
                        Ok(run) => {
                            let what = format!("{c} F, {method}, {solver}");
                            assert!(
                                run.stats.warnings.iter().any(|w| w.code == "W222"),
                                "{what}"
                            );
                            // Within the interval the capacitor moves by at most
                            // J eps' / C with the widest eps' of 1 / alpha.
                            let v0 = run.rows[0][0];
                            assert!(v0.is_finite() && v0.abs() < 1.0 * h / c, "{what}: {v0}");
                        }
                        Err(e) => {
                            let code = e.to_diagnostic().code;
                            assert!(code == "E200" || code == "E208", "{:?}", e.to_diagnostic());
                        }
                    }
                }
            }
        }
    }
    assert_eq!(runs, 96);
}
