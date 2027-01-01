//! An alternation that stays under the trapezoidal rule (W277).
//!
//! A controlled voltage source steps from 0 to 100 V at t = 1 ms into R and C
//! with R C = h / 50. The trapezoidal rule multiplies what is left of the
//! capacitor current by (1 - h / 2RC) / (1 + h / 2RC) = -24 / 26 at every
//! step: an alternation that the circuit does not have. The warning names the
//! capacitor, from the step on; 2S-DIRK gives none, and neither does a time
//! step that resolves R C. Circuits at rest, where a current or a voltage is
//! rounding alone, give none whatever the size of C, L and the source.

mod common;

use common::{run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

fn model(method: &str, h: f64) -> Value {
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 5e-3, "method": method},
        "components": [
            {"type": "controlled_voltage_source", "name": "E", "nodes": ["s", "gnd"], "signal": "u"},
            {"type": "resistor", "name": "R", "nodes": ["s", "a"], "resistance_ohm": 1.0},
            {"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": 2e-7}],
        "controls": [{"type": "step", "name": "u", "time_s": 1e-3, "before": 0.0, "after": 100.0}],
        "outputs": [{"type": "node_voltage", "node": "a"}]})
}

fn go(model: &Value) -> Run {
    let m = openkeito_model::load_str(&model.to_string())
        .expect("model is valid")
        .model;
    run_sim(
        Simulator::from_model(&m).expect("circuit builds"),
        m.simulation.time_step_s,
    )
}

fn w277(model: &Value) -> Vec<openkeito_model::Diagnostic> {
    let mut found = go(model).stats.warnings;
    found.retain(|d| d.code == "W277");
    found
}

#[test]
fn the_current_of_a_fast_capacitor_after_a_controlled_step_is_reported_once() {
    let found = w277(&model("trapezoidal", 1e-5));
    assert_eq!(found.len(), 1);
    let text = format!("{:?}", found[0]);
    assert!(
        text.contains("current C dv/dt of C ") && text.contains("2s-dirk"),
        "{text}"
    );
}

/// The number that follows `before` in `text`.
fn number_after(text: &str, before: &str) -> f64 {
    let rest = &text[text.find(before).expect(before) + before.len()..];
    rest[..rest.find(' ').unwrap()].parse().unwrap()
}

#[test]
fn the_text_gives_the_time_the_amplitude_and_the_part_either_way_round() {
    // The source follows the signal one step late, so the current starts with
    // 100 / 26 A at 1.01 ms, the step `start` = 101, and goes on with the factor
    // -q = -24/26. The fourth difference over 16 of that is ((1 + 1/q) / 2)^4 of its
    // value. Blocks of 16 steps start at the steps 1, 7, ..; the first one with 12
    // whole differences starts at `block`, and its last step holds the least.
    let q: f64 = 24.0 / 26.0;
    for (time, start, block) in [(1e-3, 101, 103), (1.01e-3, 102, 103), (1.02e-3, 103, 103)] {
        for volts in [100.0, -100.0] {
            let mut m = model("trapezoidal", 1e-5);
            m["controls"][0]["time_s"] = time.into();
            m["controls"][0]["after"] = volts.into();
            let found = w277(&m);
            assert_eq!(found.len(), 1, "{time} {volts}");
            let text = &found[0].message;
            let part = q.powi(block + 15 - start) * ((1.0 + 1.0 / q) / 2.0).powi(4);
            let amplitude = 100.0 / 26.0 * part;
            assert!(
                (number_after(text, "t = ") - f64::from(block) * 1e-5).abs() < 1e-9,
                "{text}"
            );
            assert!(
                (number_after(text, "+-") / amplitude - 1.0).abs() < 1e-3,
                "{text}"
            );
            let per_cent = format!(
                "A, {:.0} % of its largest value in the steps watched",
                100.0 * part
            );
            assert!(text.contains(&per_cent), "{per_cent}: {text}");
        }
    }
}

#[test]
fn what_the_hint_says_takes_it_away() {
    assert!(w277(&model("2s-dirk", 1e-5)).is_empty());
    assert!(w277(&model("trapezoidal", 1e-7)).is_empty());
}

#[test]
fn the_watch_changes_neither_the_values_nor_the_solves() {
    // The rows follow the recursion of the rule itself, and the run takes as many
    // solves as one of a slow R C, in which nothing alternates.
    let mut m = model("trapezoidal", 1e-5);
    m["outputs"] = json!([{"type": "branch_current", "component": "C"}]);
    let fast = go(&m);
    let i: Vec<f64> = fast.rows.iter().map(|row| row[0]).collect();
    let first = i.iter().position(|i| i.abs() > 1.0).expect("a step") + 1;
    for k in first..first + 40 {
        let next = -24.0 / 26.0 * i[k];
        assert!((i[k + 1] - next).abs() < 1e-9 * i[first].abs(), "{k}");
    }
    m["components"][2]["capacitance_f"] = 2e-3.into();
    let slow = go(&m);
    let codes = |run: &Run| run.stats.warnings.iter().any(|d| d.code == "W277");
    assert_eq!((codes(&fast), codes(&slow)), (true, false));
    assert_eq!(fast.stats.solves, slow.stats.solves);
    assert_eq!(fast.stats.factorizations, slow.stats.factorizations);
}

#[test]
fn an_alternation_that_grows_is_reported_as_growing_alone() {
    // Index 3: a vcvs copies the voltage of an inductor in series with a current
    // source onto a capacitor (`tests/alternation_watch.rs`). W225 says that a
    // shorter step does not help; W277 beside it would say less.
    let m = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.02, "method": "trapezoidal"},
        "components": [
            {"type": "current_source", "name": "J1", "nodes": ["gnd", "a"], "waveform":
                {"type": "sine", "amplitude": 10.0, "frequency_hz": 50.0, "phase_deg": 0.0}},
            {"type": "inductor", "name": "L1", "nodes": ["a", "gnd"], "inductance_h": 0.01},
            {"type": "vcvs", "name": "E1", "output": ["o", "gnd"], "control": ["a", "gnd"],
                "gain_v_per_v": 1.0},
            {"type": "capacitor", "name": "C1", "nodes": ["o", "gnd"], "capacitance_f": 1e-4},
            r("RL", "o", "gnd", 10.0),
            {"type": "switch", "name": "S1", "nodes": ["a", "b"], "close_time_s": 1e-3},
            {"type": "inductor", "name": "L2", "nodes": ["b", "gnd"], "inductance_h": 0.03}],
        "outputs": [{"type": "node_voltage", "node": "o"}]});
    let warnings = go(&m).stats.warnings;
    let count = |code: &str| warnings.iter().filter(|d| d.code == code).count();
    assert_eq!((count("W225"), count("W277")), (1, 0));
}

fn at_rest(components: Value, h: f64, steps: u64) -> Value {
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": steps as f64 * h, "method": "trapezoidal"},
        "components": components, "outputs": [{"type": "node_voltage", "node": "n1"}]})
}

fn r(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

#[test]
fn rounding_in_a_circuit_at_rest_is_not_an_alternation() {
    // Large capacitances at the voltage of their source: 2 C / h = 1e7 S, and
    // the rounding of 100 kV leaves 6e-5 A.
    let v = 100552.85995761803;
    let c = |name: &str, node: &str, farads: f64| {
        json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"],
        "capacitance_f": farads, "initial_voltage_v": v})
    };
    let m = json!([
        {"type": "voltage_source", "name": "E", "nodes": ["n0", "gnd"],
            "waveform": {"type": "dc", "value": v}},
        r("R0", "n0", "n1", 2.7402196952078464e-9),
        c("C0", "n1", 8.86657126658249),
        r("R1", "n1", "n2", 2.4597436660828485e-8),
        c("C1", "n2", 19.792609946889613),
        r("M1", "n1", "n0", 3.861200957245549e-9)]);
    let h = 2.1080686704234083e-6;
    assert!(w277(&at_rest(m.clone(), h, 1000)).is_empty());
    // The same with a capacitance that a signal gives, from the steady state.
    for keep in ["voltage", "charge"] {
        let mut m = at_rest(m.clone(), h, 1000);
        m["simulation"]["initialization"] = "steady_state".into();
        for (place, signal) in [(2, "c0"), (4, "c1")] {
            let c = &mut m["components"][place];
            let farads = c["capacitance_f"].take();
            for field in ["capacitance_f", "initial_voltage_v"] {
                c.as_object_mut().unwrap().remove(field);
            }
            c["type"] = "controlled_capacitor".into();
            c["signal"] = signal.into();
            c["minimum_capacitance_f"] = 1e-3.into();
            c["initial_capacitance_f"] = farads.clone();
            c["keep"] = keep.into();
            let block = json!({"type": "constant", "name": signal, "value": farads});
            match m["controls"].as_array_mut() {
                Some(blocks) => blocks.push(block),
                None => m["controls"] = json!([block]),
            }
        }
        assert!(w277(&m).is_empty(), "{keep}");
    }
    // The dual: a direct current through inductances, every voltage 0. No
    // unknown of the solution is a current.
    let i = 0.00026327395536793045;
    let l = |name: &str, a: &str, b: &str, henries: f64, amperes: f64| {
        json!({"type": "inductor", "name": name, "nodes": [a, b],
        "inductance_h": henries, "initial_current_a": amperes})
    };
    let m = json!([
        {"type": "current_source", "name": "J", "nodes": ["gnd", "n0"],
            "waveform": {"type": "dc", "value": i}},
        l("L0", "n0", "n1", 0.0008099120232107893, i),
        r("R0", "n0", "gnd", 62.6690379177946),
        l("L1", "n1", "gnd", 0.0011937806674839088, 2.209309911888892e-6),
        l("L2", "n1", "gnd", 0.000652786426195994, 0.0001240276494080897),
        l("L3", "n1", "gnd", 0.0017590528427744191, 0.00013703699604795185),
        r("R1", "n1", "gnd", 385.5768277040398),
        r("RG", "n0", "gnd", 111470.1934021658)]);
    assert!(w277(&at_rest(m, 4.967527629050591e-6, 5000)).is_empty());
}

#[test]
fn the_size_of_the_circuit_does_not_matter() {
    // R C stays h / 50; 1 uV to 500 kV, 1 mohm to 100 Mohm.
    for volts in [1e-6, 1.0, 5e5] {
        for ohms in [1e-3, 1.0, 1e6, 1e8] {
            let mut m = model("trapezoidal", 1e-5);
            m["controls"][0]["after"] = volts.into();
            m["components"][1]["resistance_ohm"] = ohms.into();
            m["components"][2]["capacitance_f"] = (2e-7 / ohms).into();
            assert_eq!(w277(&m).len(), 1, "{volts} V, {ohms} ohm");
        }
    }
}

#[test]
fn straight_across_a_source_a_shorter_step_does_not_help() {
    // The current of C is fixed by the source: the alternation after the step
    // stays at every time step, which is why the hint says 2S-DIRK first.
    for h in [1e-5, 1e-6, 1e-7] {
        let mut m = model("trapezoidal", h);
        m["components"][2]["nodes"] = json!(["s", "gnd"]);
        assert_eq!(w277(&m).len(), 1, "h = {h}");
        m["simulation"]["method"] = "2s-dirk".into();
        assert!(w277(&m).is_empty(), "h = {h}");
    }
}

#[test]
fn a_divided_long_run_gives_the_same_warning_with_any_threads() {
    // Two circuits at the ends of a line. Their switches act in most steps
    // until 9 ms: only a line whose ends have seen many actions lets several
    // steps be solved per hand-over to the threads. The parts then collect
    // the steps that a burst may still need, and `takes_next` decides (a
    // step too many fails its assertion). After 9 ms no action damps the
    // alternations that the corners of the sources start.
    let c = |name: &str, node: &str, farads: f64| {
        json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"],
        "capacitance_f": farads})
    };
    let source = |name: &str, node: &str, times: [f64; 3], values: [f64; 3]| {
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
        "waveform": {"type": "table", "times_s": times, "values": values}})
    };
    let switch = |name: &str, a: &str, b: &str| {
        json!({"type": "controlled_switch", "name": name, "nodes": [a, b],
        "gate": "g"})
    };
    let m = json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.045, "method": "trapezoidal",
            "switching": "interpolated", "partitioning": "every_line"},
        "components": [
            source("E0", "s0", [0.0, 0.0124157, 0.01243781], [42.7528, 42.7528, -36.62165]),
            r("RS0", "s0", "e0", 35.30464),
            switch("S0", "e0", "d0"),
            r("RD0", "d0", "gnd", 386.0487),
            r("Q0", "e0", "z0", 65.07757),
            c("C0", "z0", 1.700671e-10),
            source("E1", "s1", [0.0, 0.03932329, 0.03935256], [-0.1639736, -0.1639736, -95.1008]),
            r("RS1", "s1", "e1", 19.39527),
            switch("S1", "e1", "d1"),
            r("RD1", "d1", "gnd", 4882.565),
            r("Q1", "e1", "z1", 179.1042),
            c("C1", "z1", 1.741497e-8),
            {"type": "bergeron_line", "name": "LN1", "nodes": [["e0"], ["e1"]],
                "length_km": 33.21673, "per_km": {"type": "matrix",
                    "resistance_ohm_per_km": [[0.07153035]], "inductance_h_per_km": [[1e-3]],
                    "capacitance_f_per_km": [[1.1e-8]]}}],
        "controls": [
            {"type": "triangle_wave", "name": "tri", "frequency_hz": 9787.597},
            {"type": "step", "name": "half", "time_s": 0.009, "before": 0.3498489, "after": 5.0},
            {"type": "comparator", "name": "g", "inputs": ["tri", "half"]}],
        "outputs": [{"type": "branch_current", "component": "RS0"},
            {"type": "branch_current", "component": "RS1"}]});
    let loaded = openkeito_model::load_str(&m.to_string()).expect("valid");
    let go = |threads: usize| {
        let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
        sim.use_threads(threads);
        let run = run_sim(sim, 1e-5);
        let found: Vec<String> = (run.stats.warnings.iter())
            .filter(|d| d.code == "W277")
            .map(|d| format!("{d:?}"))
            .collect();
        (run.stats.parts, run.rows, found)
    };
    let one = go(1);
    assert!(one.0 >= 2);
    assert_eq!(one.2.len(), 1);
    for threads in [2, 4] {
        assert!(go(threads) == one, "{threads} threads");
    }
}

#[test]
fn a_capacitance_that_changes_counts_with_its_larger_value() {
    // The circuit of large capacitances at rest again, where a signal takes both
    // from 0.1 nF to their value or back in the middle of the run: the
    // rounding is measured with the larger one, that of the end or of the start.
    let v = 100552.85995761803;
    let h = 2.1080686704234083e-6;
    let small = 1e-10;
    for grows in [true, false] {
        let c = |name: &str, node: &str, signal: &str, farads: f64| {
            json!({"type": "controlled_capacitor", "name": name, "nodes": [node, "gnd"],
                "signal": signal, "minimum_capacitance_f": 1e-12,
                "initial_capacitance_f": if grows { small } else { farads }, "keep": "voltage"})
        };
        let step = |name: &str, farads: f64| {
            let (before, after) = if grows {
                (small, farads)
            } else {
                (farads, small)
            };
            json!({"type": "step", "name": name, "time_s": 500.0 * h,
                "before": before, "after": after})
        };
        let (c0, c1) = (8.86657126658249, 19.792609946889613);
        let mut m = at_rest(
            json!([
                {"type": "voltage_source", "name": "E", "nodes": ["n0", "gnd"],
                    "waveform": {"type": "dc", "value": v}},
                r("R0", "n0", "n1", 2.7402196952078464e-9),
                c("C0", "n1", "c0", c0),
                r("R1", "n1", "n2", 2.4597436660828485e-8),
                c("C1", "n2", "c1", c1),
                r("M1", "n1", "n0", 3.861200957245549e-9)]),
            h,
            1000,
        );
        m["simulation"]["initialization"] = "steady_state".into();
        m["controls"] = json!([step("c0", c0), step("c1", c1)]);
        let found = w277(&m);
        assert!(found.is_empty(), "grows: {grows}: {found:?}");
    }
}

#[test]
fn a_divergence_is_reported_alone() {
    // Beside the alternation a circuit of its own whose voltage doubles in every
    // 0.17 ms (1 uF and -250 ohm, from 10 nV): W223, and no W277 beside it.
    let mut m = model("trapezoidal", 1e-5);
    assert_eq!(w277(&m).len(), 1);
    let more = json!([
        {"type": "capacitor", "name": "CX", "nodes": ["p", "gnd"], "capacitance_f": 1e-6,
            "initial_voltage_v": 1e-8},
        {"type": "vccs", "name": "GX", "control": ["p", "gnd"], "output": ["p", "gnd"],
            "transconductance_s": -4e-3}]);
    let components = m["components"].as_array_mut().unwrap();
    components.extend(more.as_array().unwrap().iter().cloned());
    let outputs = m["outputs"].as_array_mut().unwrap();
    outputs.push(json!({"type": "node_voltage", "node": "p"}));
    let warnings = go(&m).stats.warnings;
    let count = |code: &str| warnings.iter().filter(|d| d.code == code).count();
    assert_eq!((count("W223"), count("W277")), (1, 0), "{warnings:?}");
}

#[test]
fn the_component_of_the_name_can_be_an_output_as_the_hint_says() {
    // The four models of the repository that give W277 with the trapezoidal
    // rule. The name is one of a component (ZG) or of a part of it (T1.0).
    for (file, part) in [
        ("examples/transformer_inrush.json", true),
        ("examples/data_center.json", true),
        ("examples/artificial_line_two_area.json", true),
        ("benchmarks/models/pwm_inverters_8_divided.json", false),
    ] {
        let path = format!("{}/../../{file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect(file);
        let mut m: Value = serde_json::from_str(&text).expect(file);
        m["simulation"]["method"] = "trapezoidal".into();
        let found = w277(&m);
        assert_eq!(found.len(), 1, "{file}");
        assert!(found[0].hint.contains("branch_current") && found[0].hint.contains("node_voltage"));
        let name = found[0].path.clone();
        let component = name.split(['.', ':']).next().unwrap().to_string();
        assert_eq!(name != component, part, "{file}: {name}");
        let place = |c: &&Value| c["name"] == component.as_str();
        let node = m["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(place)
            .expect(file)["nodes"]
            .as_array()
            .and_then(|nodes| {
                nodes
                    .iter()
                    .find_map(|n| n.as_str().filter(|n| *n != "gnd"))
            })
            .map(str::to_string);
        let mut loads = |outputs: Value| {
            m["outputs"] = outputs;
            openkeito_model::load_str(&m.to_string()).is_ok()
        };
        let current = |name: &str| json!([{"type": "branch_current", "component": name}]);
        assert!(loads(current(&component)), "{file}: {component}");
        assert_eq!(loads(current(&name)), !part, "{file}: {name}");
        if let Some(node) = node {
            assert!(
                loads(json!([{"type": "node_voltage", "node": node}])),
                "{file}: {node}"
            );
        }
    }
}
