//! Decisions of diodes and gaps in a badly conditioned circuit (#391). The
//! condition estimate of the matrix grows with every weakly held potential of
//! the circuit, also with those that have nothing to do with the element. 1e-14
//! of it times the potential of the terminals can be volts where the voltage of
//! the element is right to 1e-10 V.

mod common;

use common::*;
use serde_json::{json, Value};

/// How the load of `series_gap` takes its 20 A.
#[derive(Clone, Copy, Debug)]
enum Load {
    /// For good.
    Resistor,
    /// Only at first: a capacitance behind it charges within two steps, and at
    /// the next grid point the voltage across the gap is below the sparkover
    /// voltage again. Only the trial solution at the action is beyond it.
    Charging,
    /// Slowly, behind an inductance: 14 A in the end, and the voltage passes the
    /// sparkover voltage steps after the action.
    Rising,
}

/// 40 kV dc feed a load through 0.15 ohm. At `close` the load takes 20 A, and
/// the voltage across the 0.15 ohm goes from 0.1 V to 3.1 V, 1.5 times the
/// sparkover voltage of the gap across it. Beside it, two inductances joined by
/// `small` ohm end in 1e5 ohm; without it (`None`) their nodes are one. The
/// condition estimate follows the pivots and so the order of the components:
/// in about half of the orders it stays low.
fn series_gap(small: Option<f64>, load: Load, close: f64, method: &str, switching: &str) -> Value {
    let y = if small.is_some() { "y" } else { "x" };
    let resistor = |ohm: f64, to: &str| {
        json!({"type": "resistor", "name": "R2", "nodes": ["b", to],
            "resistance_ohm": ohm})
    };
    let (first, second) = match load {
        Load::Resistor => (resistor(2e3, "gnd"), None),
        Load::Charging => (
            json!({"type": "capacitor", "name": "C2", "nodes": ["c", "gnd"],
                "capacitance_f": 9.5e-9}),
            Some(resistor(2e3, "c")),
        ),
        Load::Rising => (
            json!({"type": "inductor", "name": "L2", "nodes": ["c", "gnd"],
                "inductance_h": 0.1}),
            Some(resistor(2.9e3, "c")),
        ),
    };
    let mut components = vec![
        json!({"type": "resistor", "name": "Zs", "nodes": ["s", "a"], "resistance_ohm": 0.15}),
        json!({"type": "resistor", "name": "RL", "nodes": ["a", "gnd"], "resistance_ohm": 6e4}),
        first,
        json!({"type": "inductor", "name": "Lb", "nodes": [y, "z"], "inductance_h": 2e-4}),
        json!({"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 4e4}}),
    ];
    if let Some(r) = small {
        components.push(
            json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"],
            "resistance_ohm": r}),
        );
    }
    components.extend([
        json!({"type": "nonlinear_resistor", "name": "G1", "nodes": ["s", "a"],
            "sparkover_voltage_v": 2.0, "characteristic": {"type": "table", "symmetric": true,
            "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0]}}),
        json!({"type": "resistor", "name": "Rz", "nodes": ["z", "gnd"], "resistance_ohm": 1e5}),
        json!({"type": "inductor", "name": "La", "nodes": ["s", "x"], "inductance_h": 0.01}),
    ]);
    components.extend(second);
    components
        .push(json!({"type": "switch", "name": "S1", "nodes": ["a", "b"], "close_time_s": close}));
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "initialization": "none",
            "method": method, "switching": switching, "linear_solver": "sparse"},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": "a"},
            {"type": "branch_current", "component": "G1"}],
    })
}

/// The same circuit with a line of 60 km at the source, so that it is a part
/// that takes its own switching actions.
fn divided(mut m: Value) -> Value {
    let c = m["components"].as_array_mut().unwrap();
    c.push(
        json!({"type": "bergeron_line", "name": "LN", "nodes": [["s"], ["f"]],
        "length_km": 60.0, "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
    );
    c.push(
        json!({"type": "resistor", "name": "Rf", "nodes": ["f", "gnd"],
        "resistance_ohm": 300.0}),
    );
    m["simulation"]["partitioning"] = "every_line".into();
    m
}

/// `check` gets the resistances to try: with 5e-7 ohm the circuit is solved as
/// every other, with 5e-8 ohm t = 0+ is solved by sums (ADR 0017).
fn each_way(mut check: impl FnMut(&str, &[f64], &dyn Fn(Option<f64>) -> Value)) {
    for load in [Load::Resistor, Load::Charging, Load::Rising] {
        let small: &[f64] = match load {
            Load::Resistor => &[5e-7, 5e-8],
            // Beyond the limit of the sums in the shorter trials (E208).
            _ => &[5e-7],
        };
        for method in ["2s-dirk", "trapezoidal"] {
            for switching in ["grid", "interpolated"] {
                for close in [0.0, 5e-5, 5.3e-5] {
                    for divide in [false, true] {
                        let build = |small| {
                            let m = series_gap(small, load, close, method, switching);
                            if divide {
                                divided(m)
                            } else {
                                m
                            }
                        };
                        let what =
                            format!("{load:?} {method} {switching} {close} divided {divide}");
                        check(&what, small, &build);
                    }
                }
            }
        }
    }
}

fn events(r: &Run) -> Vec<(f64, String, &'static str)> {
    let events = r.stats.events.iter();
    events
        .map(|e| (e.time_s, e.component.clone(), e.action))
        .collect()
}

/// The run has the events of the `right` one at the same times, its rows to 1e-6,
/// and no W274, although 1e-14 of its condition estimate is far above 1e-6.
fn assert_same(r: &Run, right: &Run, what: &str) {
    assert!(r.stats.max_condition_estimate > 1e10, "{what}");
    assert_eq!(events(r), events(right), "{what}");
    for i in 0..r.columns.len() {
        let largest = right.rows.iter().fold(0.0_f64, |m, r| m.max(r[i].abs()));
        for (a, b) in r.rows.iter().zip(&right.rows) {
            assert!((a[i] - b[i]).abs() < 1e-6 * largest, "{what}");
        }
    }
    assert!(r.stats.warnings.iter().all(|w| w.code != "W274"), "{what}");
}

#[test]
fn a_gap_sparks_over_whatever_the_condition_of_the_rest_of_the_circuit() {
    // The reference has no small resistance.
    each_way(|what, smalls, build| {
        let right = run_model(&build(None));
        assert!(events(&right).iter().any(|e| e.1 == "G1"), "{what}");
        for &small in smalls {
            assert_same(&run_model(&build(Some(small))), &right, what);
        }
    });
}

/// `series_gap` with a load at which the gap sparks over
/// at a voltage that no threshold hides (60 A in 0.15 ohm, 9 V), and at `back`
/// a current of 67 A from another source, which leaves -7 A, about -1 V, in the
/// 0.15 ohm: the gap clears there.
fn turned_back(small: Option<f64>, back: f64, method: &str, switching: &str) -> Value {
    let mut m = series_gap(small, Load::Resistor, 5e-5, method, switching);
    let c = m["components"].as_array_mut().unwrap();
    for q in c.iter_mut().filter(|q| q["name"] == "R2") {
        q["resistance_ohm"] = (4e4 / 60.0).into();
    }
    c.extend([
        json!({"type": "voltage_source", "name": "E2", "nodes": ["e", "gnd"],
            "waveform": {"type": "dc", "value": 5e4}}),
        json!({"type": "resistor", "name": "R3", "nodes": ["e", "g"],
            "resistance_ohm": 1e4 / 67.0}),
        json!({"type": "switch", "name": "S3", "nodes": ["g", "a"], "close_time_s": back}),
    ]);
    m
}

/// Under both methods and both kinds of switching, undivided and divided, the
/// model of `build` with a small resistance gives the run without it. `acts` says
/// whether that run has the events it is meant to have.
fn assert_as_without(
    build: impl Fn(Option<f64>, &str, &str) -> Value,
    acts: impl Fn(&Run) -> bool,
) {
    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            for divide in [false, true] {
                let built = |small| {
                    let m = build(small, method, switching);
                    if divide {
                        divided(m)
                    } else {
                        m
                    }
                };
                let what = format!("{method} {switching} divided {divide}");
                let right = run_model(&built(None));
                assert!(acts(&right), "{what}: {:?}", events(&right));
                assert_same(&run_model(&built(Some(5e-7))), &right, &what);
            }
        }
    }
}

#[test]
fn a_gap_clears_whatever_the_condition_of_the_rest_of_the_circuit() {
    assert_as_without(
        |small, method, switching| turned_back(small, 1.2e-4, method, switching),
        |r| events(r).iter().filter(|e| e.1 == "G1").count() == 2,
    );
}

#[test]
fn a_diode_turns_on_whatever_the_condition_of_the_rest_of_the_circuit() {
    // In the place of the gap a diode in series with 2 V: 1.1 V forward.
    let build = |small, method: &str, switching: &str| {
        let mut m = series_gap(small, Load::Resistor, 5e-5, method, switching);
        let c = m["components"].as_array_mut().unwrap();
        c.retain(|q| q["name"] != "G1");
        c.extend([
            json!({"type": "diode", "name": "G1", "nodes": ["s", "m"]}),
            json!({"type": "voltage_source", "name": "E2", "nodes": ["m", "a"],
                "waveform": {"type": "dc", "value": 2.0}}),
        ]);
        m
    };
    assert_as_without(build, |r| events(r).iter().any(|e| e.1 == "G1"));
}

#[test]
fn an_element_that_the_measured_rounding_holds_is_reported() {
    // Two nodes at 1e5 V on 3e-15 F, joined by 0.01 ohm. The element lies between
    // one of them and a potential that is fixed: its voltage is known only to
    // within the rounding of the floating potential, and is about 2 V beyond the one
    // at which its state changes.
    let gap = json!({"type": "nonlinear_resistor", "name": "X1", "nodes": ["q", "gnd"],
        "sparkover_voltage_v": 1e5 - 2.0, "characteristic": {"type": "table", "symmetric": true,
        "voltage_v": [1e5, 2e5], "current_a": [1e-9, 2e-9]}});
    let diode = json!({"type": "diode", "name": "X1", "nodes": ["q", "h"],
        "off_resistance_ohm": 1e12});
    for (element, start) in [
        (
            gap,
            "the gap of X1 stayed open from t = 0e0 s, at 15 solutions in all: ",
        ),
        (
            diode,
            "X1 was held blocking at 10 grid points in a row from t = 1e-5 s (",
        ),
    ] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1.5e-4, "initialization": "none"},
            "components": [
                {"type": "capacitor", "name": "Cp", "nodes": ["p", "gnd"], "capacitance_f": 3e-15,
                    "initial_voltage_v": 1e5},
                {"type": "capacitor", "name": "Cq", "nodes": ["q", "gnd"], "capacitance_f": 3e-15,
                    "initial_voltage_v": 1e5},
                {"type": "resistor", "name": "R", "nodes": ["p", "q"], "resistance_ohm": 0.01},
                // They do not float: the balance of the charge would solve them.
                {"type": "voltage_source", "name": "EG", "nodes": ["g", "gnd"],
                    "waveform": {"type": "dc", "value": 1e5}},
                {"type": "resistor", "name": "RG", "nodes": ["g", "p"], "resistance_ohm": 1e11},
                {"type": "voltage_source", "name": "E", "nodes": ["h", "gnd"],
                    "waveform": {"type": "dc", "value": 1e5 - 2.0}},
                element],
            "outputs": [{"type": "node_voltage", "node": "q"}],
        });
        let r = run_model(&model);
        let w: Vec<_> = (r.stats.warnings.iter())
            .filter(|w| w.code == "W274")
            .collect();
        println!(
            "{:e} {:?} {:?}",
            r.stats.max_condition_estimate, r.stats.warnings, r.stats.events
        );
        assert_eq!(w.len(), 1, "{:?}", r.stats.warnings);
        assert_eq!(w[0].path, "X1");
        assert!(w[0].message.starts_with(start), "{}", w[0].message);
        assert!(w[0].hint.contains("resistance to gnd"), "{}", w[0].hint);
    }
}

#[test]
fn a_gap_that_the_measured_rounding_holds_in_a_trial_alone_is_reported() {
    // The gap lies between the floating pair at 1e5 V and z, at 100 V. At 50 us a
    // capacitance pulls z down: by 79 V in the trial solution of the action, by
    // 63 V at the next grid point. 71 V would spark the gap over.
    let mut model = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "initialization": "none",
            "method": "trapezoidal", "switching": "grid"},
        "components": [
            {"type": "capacitor", "name": "Cp", "nodes": ["p", "gnd"], "capacitance_f": 3e-15,
                "initial_voltage_v": 1e5},
            {"type": "capacitor", "name": "Cq", "nodes": ["q", "gnd"], "capacitance_f": 3e-15,
                "initial_voltage_v": 1e5},
            {"type": "resistor", "name": "R", "nodes": ["p", "q"], "resistance_ohm": 0.01},
            // They do not float: the balance of the charge would solve them.
            {"type": "voltage_source", "name": "EG", "nodes": ["g", "gnd"],
                "waveform": {"type": "dc", "value": 1e5}},
            {"type": "resistor", "name": "RG", "nodes": ["g", "p"], "resistance_ohm": 1e11},
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                "waveform": {"type": "dc", "value": 100.0}},
            {"type": "resistor", "name": "Rz", "nodes": ["s", "z"], "resistance_ohm": 1.0},
            {"type": "switch", "name": "S1", "nodes": ["z", "c"], "close_time_s": 5e-5},
            {"type": "capacitor", "name": "C1", "nodes": ["c", "gnd"], "capacitance_f": 1.9e-5},
            {"type": "nonlinear_resistor", "name": "G1", "nodes": ["q", "z"],
                "sparkover_voltage_v": 1e5 - 100.0 + 71.0,
                "characteristic": {"type": "table", "symmetric": true,
                "voltage_v": [1e5, 2e5], "current_a": [1e-9, 2e-9]}}],
        "outputs": [{"type": "node_voltage", "node": "z"}],
    });
    let components = model["components"].as_array_mut().unwrap();
    components.extend(taken_back("p", 1e8));
    for (what, model) in [("whole", model.clone()), ("divided", divided(model))] {
        let r = run_model(&model);
        assert!(events(&r).iter().all(|e| e.1 != "G1"), "{what}");
        let warnings = &r.stats.warnings;
        let w = warnings.iter().find(|w| w.code == "W274");
        let w = w.unwrap_or_else(|| panic!("{what}: {warnings:?}"));
        let start = "the gap of G1 stayed open from t = 5e-5 s, at 1 solutions in all";
        assert!(w.message.starts_with(start), "{what}: {}", w.message);
    }
}
