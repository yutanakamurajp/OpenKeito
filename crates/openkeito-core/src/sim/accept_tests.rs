//! The two promises of the gate (`accept.rs`) watched from outside, over
//! random circuits, whatever route the matrices take:
//!
//! - where the run without the sums ends with E200 or E208, the run with them
//!   has bound the part by the time it gets past that instant (its solutions
//!   themselves are watched by the `debug_assert` of `PartRun::solve`);
//! - the charge of an island that a switch let go stays, however near to a
//!   grid point that was.

use serde_json::{json, Value};

use super::accept::nodal_only;
use super::*;

/// A sequence of numbers of its own (xorshift), so that a circuit stays the
/// one of its seed.
struct Draw(u64);

impl Draw {
    fn new(seed: u64) -> Draw {
        let mut d = Draw(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for _ in 0..8 {
            d.unit();
        }
        d
    }

    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    /// 10^a to 10^b.
    fn power(&mut self, a: f64, b: f64) -> f64 {
        10f64.powf(a + (b - a) * self.unit())
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

const STEPS: f64 = 24.0;

/// The nodes a and b behind a small resistance (a `coupled_rl` in some, which
/// W145 does not measure), a capacitance `c` from a to gnd, and a switch to a
/// source of `v` behind a resistance that opens at `open`; in some a large
/// resistance that a control lays on the pair at t = 0 or later, and a diode
/// elsewhere, for which the states are settled at t = 0.
fn circuit(seed: u64) -> (Value, f64, bool) {
    let mut d = Draw::new(seed);
    let h = [1e-5, 5e-5, 1e-4][(d.unit() * 3.0) as usize];
    let (r, c) = (d.power(-6.0, -4.0), d.power(-15.0, -12.0));
    let inner = if d.chance(0.5) {
        json!({"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": r})
    } else {
        json!({"type": "coupled_rl", "name": "R", "nodes": [["a"], ["b"]], "impedance":
            {"type": "matrix", "resistance_ohm": [[r]], "inductance_h": [[1e-13]]}})
    };
    let from_start = d.chance(0.4);
    let rest = if d.chance(0.5) {
        d.power(-5.5, -0.5)
    } else {
        0.5
    };
    let open = (3.0 + (d.unit() * 5.0).floor() - rest) * h;
    let held = d.chance(0.6);
    let lay = if d.chance(0.5) { 0.0 } else { 14.0 * h };
    let mut components = vec![
        inner,
        json!({"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": c,
            "initial_voltage_v": if from_start { 0.0 } else { 100.0 }}),
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 100.0}}),
        json!({"type": "resistor", "name": "RS", "nodes": ["s", "w"],
            "resistance_ohm": d.power(-1.0, 3.0)}),
    ];
    if !from_start {
        components.push(json!({"type": "switch", "name": "S1", "nodes": ["w", "b"],
            "initially_closed": true, "open_at_current_zero": false, "open_time_s": open}));
    }
    if held {
        let large = d.power(6.0, 10.0);
        components.push(json!({"type": "switch", "name": "S2", "nodes": ["a", "g"],
            "initially_closed": false, "open_at_current_zero": false, "command": "lay"}));
        components.push(
            json!({"type": "resistor", "name": "RH", "nodes": ["g", "gnd"],
            "resistance_ohm": large}),
        );
        components.push(
            json!({"type": "resistor", "name": "RT", "nodes": ["g", "s"],
            "resistance_ohm": large}),
        );
    }
    if d.chance(0.5) {
        components.push(json!({"type": "diode", "name": "D", "nodes": ["gnd", "q"]}));
        components.push(
            json!({"type": "resistor", "name": "RQ", "nodes": ["q", "s"],
            "resistance_ohm": 1.0}),
        );
    }
    let mut m = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": STEPS * h, "initialization": "none",
            "switching": if d.chance(0.7) { "interpolated" } else { "grid" },
            "method": if d.chance(0.6) { "trapezoidal" } else { "2s-dirk" },
            "linear_solver": if d.chance(0.5) { "dense" } else { "sparse" }},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": "a"}],
    });
    if held {
        m["controls"] = json!([if lay == 0.0 {
            json!({"type": "constant", "name": "lay", "value": 1.0})
        } else {
            json!({"type": "step", "name": "lay", "time_s": lay, "before": 0.0, "after": 1.0})
        }]);
    }
    (m, open, held || from_start)
}

/// V(a) of every row, the diagnostic that ended the run and whether a part is
/// bound.
fn run(model: &Value) -> (Vec<(f64, f64)>, Option<Diagnostic>, bool) {
    let loaded = openkeito_model::load_str(&model.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
    let mut sim = Simulator::from_model(&loaded.model).unwrap();
    sim.use_threads(1);
    let mut rows = Vec::new();
    let mut sink = |t: f64, row: &[f64]| {
        rows.push((t, row[0]));
        Ok(())
    };
    let end = sim.run_loop(&mut sink, &mut RunStats::default());
    let bound = sim.layout.parts.iter().any(|p| p.guard.refused());
    (rows, end.err().map(|e| e.to_diagnostic()), bound)
}

#[test]
fn a_part_that_passes_a_refused_matrix_is_bound_on_every_route() {
    let (mut refused, mut passed, mut kept) = (0, 0, 0);
    for seed in 0..600 {
        let (model, open, held) = circuit(seed);
        let (before, without, _) = nodal_only(|| run(&model));
        let (rows, with, bound) = run(&model);
        if let Some(e) = without.filter(|e| e.code == "E200" || e.code == "E208") {
            refused += 1;
            if with.is_none() || rows.len() > before.len() + 1 {
                passed += 1;
                assert!(bound, "seed {seed}: past {} without a mark", e.message);
            }
        } else {
            assert!(with.is_none(), "seed {seed}: {with:?}");
        }
        if !held && with.is_none() {
            // Nothing leaves the capacitance after the opening. Until then the
            // source holds it through a join up to 1e9 times as stiff as the
            // way to the source, so that 100 V is known to about 1e-7 of it.
            let after: Vec<f64> = rows.iter().filter(|r| r.0 > open).map(|r| r.1).collect();
            let far = |from: f64| after.iter().fold(0.0_f64, |m, v| m.max((v - from).abs()));
            assert!(far(100.0) < 1e-4, "seed {seed}: {:e} V", far(100.0));
            assert!(far(after[0]) < 1e-9, "seed {seed}: {:e} V", far(after[0]));
            kept += 1;
        }
    }
    println!("{refused} refused without the sums, {passed} passed, {kept} kept their charge");
    assert!(refused > 100 && passed > 50 && kept > 50);
}

/// A pair of nodes behind 1 uohm with a stray capacitance that only the end of
/// a line, which divides the circuit there, joins to gnd: the search counts
/// what the links write, and no set floats.
#[test]
fn the_end_of_a_line_that_divides_the_circuit_holds_its_nodes() {
    for solver in ["dense", "sparse"] {
        let mut components = vec![
            json!({"type": "three_phase_source", "name": "G", "bus": "s",
                "line_voltage_rms_v": 66e3, "frequency_hz": 50.0, "impedance":
                {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.016, "r0_ohm": 1.0, "l0_h": 0.048}}),
            json!({"type": "bergeron_line", "name": "L", "buses": ["s", "e"], "length_km": 10.0,
                "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3,
                "c0_f_per_km": 7e-9}}),
        ];
        for p in ["a", "b", "c"] {
            components.push(json!({"type": "resistor", "name": format!("R{p}"),
                "nodes": [format!("e.{p}"), format!("k.{p}")], "resistance_ohm": 1e-6}));
            components.push(json!({"type": "capacitor", "name": format!("C{p}"),
                "nodes": [format!("k.{p}"), "gnd"], "capacitance_f": 1e-14}));
        }
        let model = json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "initialization": "none",
                "partitioning": "every_line", "linear_solver": solver},
            "components": components,
            "outputs": [{"type": "node_voltage", "node": "k.a"}],
        });
        let loaded = openkeito_model::load_str(&model.to_string()).unwrap();
        let mut sim = Simulator::from_model(&loaded.model).unwrap();
        sim.use_threads(1);
        let mut sink = |_: f64, _: &[f64]| Ok(());
        sim.run_loop(&mut sink, &mut RunStats::default()).unwrap();
        assert_eq!(sim.layout.parts.len(), 2);
        for part in &sim.layout.parts {
            assert!(!part.guard.floated(), "{solver}: a held part floated");
        }
    }
}

/// A model on which nothing but `components` stands, solved to its end: the
/// factorizations, and how many sets each search of its part found afloat.
fn remembered(components: Value, controls: Value, steps: f64) -> (u64, Vec<usize>) {
    let model = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": steps * 1e-5, "initialization": "none",
            "switching": "interpolated"},
        "components": components,
        "controls": controls,
        "outputs": [{"type": "node_voltage", "node": "a"}],
    });
    let loaded = openkeito_model::load_str(&model.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
    let mut sim = Simulator::from_model(&loaded.model).unwrap();
    sim.use_threads(1);
    let mut stats = RunStats::default();
    let mut sink = |_: f64, _: &[f64]| Ok(());
    sim.run_loop(&mut sink, &mut stats).unwrap();
    let searches = sim.layout.parts[0].guard.searches.lock().unwrap().clone();
    (stats.factorizations, searches)
}

/// A diode bridge on a floating winding goes through the same few states in
/// every period. The matrix of the node equations beside the sums is asked for
/// once in each of them, not at every factorization. (With debug assertions,
/// as here, every search that is spared is made and compared.)
#[test]
fn the_node_equations_of_a_floating_bridge_are_asked_once_in_every_state() {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["e", "n"], "waveform":
            {"type": "sine", "amplitude": 100.0, "frequency_hz": 500.0, "phase_deg": 20.0}}),
        json!({"type": "resistor", "name": "R", "nodes": ["e", "a"], "resistance_ohm": 0.1}),
        json!({"type": "resistor", "name": "RD", "nodes": ["p", "q"], "resistance_ohm": 10.0}),
        json!({"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": 1e-13}),
        json!({"type": "capacitor", "name": "CP", "nodes": ["p", "gnd"], "capacitance_f": 1e-13}),
    ];
    for (name, from, to) in [
        ("D1", "a", "p"),
        ("D2", "n", "p"),
        ("D3", "q", "a"),
        ("D4", "q", "n"),
    ] {
        components.push(json!({"type": "diode", "name": name, "nodes": [from, to],
            "on_resistance_ohm": 1e-3}));
    }
    let model = json!(components);
    let (with, states) = remembered(model.clone(), json!([]), 4000.0);
    let (without, none) = nodal_only(|| remembered(model, json!([]), 4000.0));
    println!("{with} factorizations with the sums, {without} without, {states:?}");
    assert!(none.is_empty() && without > 100);
    assert!(states.iter().filter(|&&sets| sets > 0).count() >= 2 && states.len() <= 8);
    assert!(with <= without + states.len() as u64);
}

/// The value alone, not the place, of what a control writes decides whether
/// one half of a floating pair floats within it.
#[test]
fn a_resistance_that_a_control_changes_gives_a_state_of_its_own() {
    let small = |name: &str, from: &str, to: &str| json!({"type": "resistor", "name": name, "nodes": [from, to], "resistance_ohm": 1e-3});
    let stray = |name: &str, node: &str| json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"], "capacitance_f": 1e-13});
    let components = json!([
        small("R1", "a", "b"),
        small("R2", "c", "d"),
        stray("CA", "a"),
        stray("CC", "c"),
        {"type": "controlled_resistor", "name": "RC", "nodes": ["b", "c"], "signal": "r",
            "initial_resistance_ohm": 1.0, "minimum_resistance_ohm": 1e-3},
    ]);
    let controls = json!([{"type": "time_series", "name": "r", "interpolation": "step",
        "times_s": [0.0, 1.05e-4, 2.05e-4], "values": [1.0, 1e8, 1.0]}]);
    let (_, states) = remembered(components, controls, 40.0);
    println!("{states:?}");
    // One state at t = 0+, whose factors are its own, and two in the steps.
    assert_eq!(states, [1, 1, 2]);
}

/// A thyristor or diode conducts a little where it blocks, too: a bridge that
/// they join to a source at gnd is never searched, whatever its state.
#[test]
fn a_bridge_on_a_grounded_source_is_not_searched() {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"], "waveform":
            {"type": "sine", "amplitude": 100.0, "frequency_hz": 500.0, "phase_deg": 20.0}}),
        json!({"type": "resistor", "name": "R", "nodes": ["p", "q"], "resistance_ohm": 10.0}),
    ];
    for (name, from, to) in [("D1", "a", "p"), ("D2", "q", "a")] {
        components.push(json!({"type": "diode", "name": name, "nodes": [from, to]}));
    }
    let (factorizations, searches) = remembered(json!(components), json!([]), 1000.0);
    assert!(factorizations > 3 && searches.is_empty(), "{searches:?}");
}
