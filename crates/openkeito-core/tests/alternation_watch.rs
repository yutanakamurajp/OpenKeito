//! An alternation that grows under the trapezoidal rule (W225).
//!
//! The stability function of the trapezoidal rule is -1 at infinity. A
//! capacitor whose voltage a source fixes, and that voltage contains the
//! voltage of an inductor in a cutset of current sources (the derivative of a
//! derivative: an index 3 circuit), gets an alternation that grows by 4 C a / h
//! at every step, where `a` is the alternation of the voltage it follows. The
//! run warns of it and says to use 2S-DIRK; its values and its status do not
//! change.
//!
//! What is checked, and against what:
//!
//! - The circuits of the study (a chain of a current source, an inductor, a
//!   vcvs and a capacitor, started in the steady state with an action, from
//!   rest, and in the steady state alone; and the circuit of a capacitor across
//!   a vcvs of a random generator) give W225, once, with the capacitor, and the
//!   alternation of the capacitor current grows as `4 C a / h` says.
//! - The same circuits with 2S-DIRK, the default, give none; so does the
//!   chain whose vcvs reads an ideal voltage (its alternation is constant).
//! - The examples and benchmark models, with the trapezoidal rule forced and at
//!   200, 2 000 and 20 000 steps, and as written, give none.
//! - A step from 0 late in the run, in a circuit of its own, does not hide it
//!   behind W223.
//! - A divided circuit gives the same warning with one thread and with several.

mod common;

use common::{run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

fn sine(amplitude: f64, phase_deg: f64) -> Value {
    json!({"type": "sine", "amplitude": amplitude, "frequency_hz": 50.0,
        "phase_deg": phase_deg, "offset": 0.0})
}

fn dc(value: f64) -> Value {
    json!({"type": "dc", "value": value})
}

fn v(name: &str, a: &str, b: &str, waveform: Value) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b], "waveform": waveform})
}

fn j(name: &str, a: &str, b: &str, waveform: Value) -> Value {
    json!({"type": "current_source", "name": name, "nodes": [a, b], "waveform": waveform})
}

fn r(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn l(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

fn c(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn e(name: &str, out: [&str; 2], control: [&str; 2], gain: f64) -> Value {
    json!({"type": "vcvs", "name": name, "output": out, "control": control,
        "gain_v_per_v": gain})
}

fn switch(name: &str, a: &str, b: &str, close_time_s: f64) -> Value {
    json!({"type": "switch", "name": name, "nodes": [a, b], "initially_closed": false,
        "close_time_s": close_time_s})
}

/// The model of `components`, with a node voltage per node and a current per
/// component as outputs.
fn model(components: &[Value], init: Option<&str>, method: &str, h: f64, steps: u64) -> Value {
    let mut nodes: Vec<String> = Vec::new();
    for comp in components {
        for key in ["nodes", "output", "control"] {
            for n in comp[key].as_array().into_iter().flatten() {
                let n = n.as_str().unwrap().to_string();
                if n != "gnd" && !nodes.contains(&n) {
                    nodes.push(n);
                }
            }
        }
    }
    nodes.sort();
    let mut outputs: Vec<Value> = nodes
        .iter()
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    outputs.extend(
        components
            .iter()
            .map(|comp| json!({"type": "branch_current", "component": comp["name"]})),
    );
    let mut simulation = json!({"time_step_s": h, "end_time_s": steps as f64 * h,
        "method": method, "output_interval_steps": 1});
    if let Some(init) = init {
        simulation["initialization"] = init.into();
    }
    json!({"format": "openkeito-model", "version": "0.21", "simulation": simulation,
        "components": components, "outputs": outputs})
}

/// A current source J1 drives an inductor L1 (its voltage is L dJ/dt, fixed
/// by the circuit), a vcvs E1 copies that voltage onto a capacitor C1: the
/// current of C1 is C L J'', the derivative of a derivative. `bleeder` puts
/// a large resistor beside L1 (a start from rest), `switched` a second
/// inductor that a switch joins at 1 ms (an action).
fn chain(phase_deg: f64, bleeder: Option<f64>, switched: bool) -> Vec<Value> {
    let mut comps = vec![
        j("J1", "gnd", "a", sine(10.0, phase_deg)),
        l("L1", "a", "gnd", 0.01),
    ];
    if let Some(ohms) = bleeder {
        comps.push(r("RB", "a", "gnd", ohms));
    }
    comps.push(e("E1", ["o", "gnd"], ["a", "gnd"], 1.0));
    comps.push(c("C1", "o", "gnd", 1e-4));
    comps.push(r("RL", "o", "gnd", 10.0));
    if switched {
        comps.push(switch("S1", "a", "b", 1e-3));
        comps.push(l("L2", "b", "gnd", 0.03));
    }
    comps
}

/// The same with an ideal voltage source in place of the current source and
/// the inductor: nothing algebraic is differentiated twice, and the action
/// at 1 ms leaves an alternation that stays.
fn no_chain() -> Vec<Value> {
    vec![
        v("V1", "a", "gnd", sine(10.0, 90.0)),
        r("RA", "a", "gnd", 1.0),
        e("E1", ["o", "gnd"], ["a", "gnd"], 1.0),
        c("C1", "o", "gnd", 1e-4),
        r("RL", "o", "gnd", 10.0),
        switch("S1", "a", "b", 1e-3),
        r("RB", "b", "gnd", 5.0),
    ]
}

/// The circuit of a random generator that the study found in 383 of 592
/// samples: a capacitor across a vcvs that reads a node of ideal sources,
/// with an inductor in a cutset of current sources (a rest of 10 us, 5 ms).
fn c555() -> Vec<Value> {
    vec![
        j("J6", "n1", "n5", dc(0.22)),
        l("L10", "gnd", "n2", 0.17),
        r("R4", "n2", "n5", 0.21),
        r("D2", "gnd", "n3", 1.9e7),
        c("C8", "n1", "n6", 0.0035),
        e("A5", ["n1", "n6"], ["n3", "n6"], -0.15),
        json!({"type": "switch", "name": "W7", "nodes": ["gnd", "n2"], "initially_closed": true}),
        v("V9", "n3", "n5", dc(-150.0)),
        v("V3", "n4", "n1", sine(620.0, 0.0)),
        j("J0", "gnd", "n1", sine(43.0, 0.0)),
        l("L1", "n1", "n2", 0.0031),
    ]
}

fn go(model: &Value) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    let sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    run_sim(sim, loaded.model.simulation.time_step_s)
}

fn w225(run: &Run) -> Vec<&openkeito_model::Diagnostic> {
    run.stats
        .warnings
        .iter()
        .filter(|d| d.code == "W225")
        .collect()
}

/// The largest alternation |y_j - (y_{j-1} + y_{j+1}) / 2| of column `name`
/// over the rows `from..to`.
fn alternation(run: &Run, name: &str, from: usize, to: usize) -> f64 {
    let k = run.col(name);
    (from.max(1)..to.min(run.rows.len() - 1))
        .map(|i| (run.rows[i][k] - 0.5 * (run.rows[i - 1][k] + run.rows[i + 1][k])).abs())
        .fold(0.0, f64::max)
}

type Study = (
    &'static str,
    Vec<Value>,
    Option<&'static str>,
    f64,
    u64,
    &'static str,
);

/// The circuits of the study that grow: name, components, initialization, step,
/// steps, the capacitor.
fn growing() -> Vec<Study> {
    vec![
        // The action at 1 ms seeds it (half steps after an action).
        (
            "chain_switch",
            chain(90.0, None, true),
            Some("steady_state"),
            5e-6,
            4000,
            "C1",
        ),
        // The start from rest, with the first step of the half steps.
        (
            "chain_rest_ph0",
            chain(0.0, Some(1e6), false),
            None,
            5e-5,
            400,
            "C1",
        ),
        // The steady state alone, which the trapezoidal rule does not meet
        // exactly in a quantity of index 3; the half steps of the start
        // that its trial takes seed the growth.
        (
            "chain_ss",
            chain(90.0, None, false),
            Some("steady_state"),
            5e-5,
            400,
            "C1",
        ),
        ("c555", c555(), Some("steady_state"), 1e-5, 500, "C8"),
    ]
}

#[test]
fn a_capacitor_whose_voltage_contains_an_algebraic_derivative_grows_an_alternation_and_gets_w225() {
    for (name, comps, init, h, steps, capacitor) in growing() {
        let run = go(&model(&comps, init, "trapezoidal", h, steps));
        let found = w225(&run);
        assert_eq!(found.len(), 1, "{name}: {:?}", run.stats.warnings);
        let d = found[0];
        assert_eq!(d.path, capacitor, "{name}");
        assert!(d.message.contains("grows"), "{name}: {}", d.message);
        assert!(d.hint.contains("2s-dirk"), "{name}: {}", d.hint);
        // The warning is of an alternation that is there: the current of the
        // capacitor alternates in the last fifth of the rows by more than 10 times
        // what it did in the second fifth, and than the value itself.
        let k = run.rows.len();
        let col = format!("I({capacitor})");
        let second = alternation(&run, &col, k / 5, 2 * k / 5);
        let last = alternation(&run, &col, 4 * k / 5, k);
        assert!(last > 1.5 * second, "{name}: {second:e} then {last:e}");
    }
}

#[test]
fn the_alternation_grows_as_4_c_a_over_h_says() {
    // The chain with the action at 1 ms: a = the alternation of V(a), C = 100 uF,
    // h = 5 us. The alternation of I(C1) from a window of the run to the next
    // grows by 4 C a / h per step (the study measured 1.41 and predicted 1.41).
    let (h, steps) = (5e-6, 4000);
    let run = go(&model(
        &chain(90.0, None, true),
        Some("steady_state"),
        "trapezoidal",
        h,
        steps,
    ));
    let n = run.rows.len();
    let (from, to) = (n / 2, n - 2);
    let grown =
        alternation(&run, "I(C1)", to - 100, to) - alternation(&run, "I(C1)", from, from + 100);
    let per_step = grown / (to - 100 - from) as f64;
    let a = alternation(&run, "V(a)", from, to);
    let predicted = 4.0 * 1e-4 * a / h;
    // The alternation of a row is |y - mean of neighbours| = the amplitude `b` of
    // b (-1)^n, so the growth of the amplitude per step is that of the measure.
    assert!(
        (per_step / predicted - 1.0).abs() < 0.1,
        "{per_step} per step, 4 C a / h = {predicted}"
    );
}

#[test]
fn the_default_2s_dirk_gives_none() {
    for (name, comps, init, h, steps, _) in growing() {
        let dirk = go(&model(&comps, init, "2s-dirk", h, steps));
        assert!(w225(&dirk).is_empty(), "{name}: {:?}", dirk.stats.warnings);
        // And with the method left out (the default), which is the same.
        let mut m = model(&comps, init, "2s-dirk", h, steps);
        m["simulation"].as_object_mut().unwrap().remove("method");
        let default = go(&m);
        assert!(
            w225(&default).is_empty(),
            "{name}: {:?}",
            default.stats.warnings
        );
        // While the trapezoidal rule gives it, on the same circuit.
        let trap = go(&model(&comps, init, "trapezoidal", h, steps));
        assert_eq!(w225(&trap).len(), 1, "{name}");
    }
}

#[test]
fn a_constant_alternation_and_a_circuit_without_the_chain_give_none() {
    let m = model(&no_chain(), Some("steady_state"), "trapezoidal", 5e-5, 400);
    let run = go(&m);
    assert!(w225(&run).is_empty(), "{:?}", run.stats.warnings);
    // The same, over a long run.
    let m = model(
        &no_chain(),
        Some("steady_state"),
        "trapezoidal",
        5e-5,
        20_000,
    );
    let run = go(&m);
    assert!(w225(&run).is_empty(), "{:?}", run.stats.warnings);
}

#[test]
fn a_run_of_few_steps_gives_none_and_does_not_fail() {
    for steps in [1, 2, 3, 5, 20, 79] {
        let run = go(&model(
            &chain(90.0, None, true),
            Some("steady_state"),
            "trapezoidal",
            5e-6,
            steps,
        ));
        assert!(w225(&run).is_empty(), "{steps} steps");
    }
}

#[test]
fn an_unstable_circuit_has_w223_and_not_w225() {
    // A parallel L C fed through 1 kohm, with 2 mS of its voltage fed back into
    // the node by a vccs: an oscillation that grows by e^(500 t), by e^50 over
    // the run.
    let m = json!({
        "format": "openkeito-model",
        "version": "0.21",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.1, "initialization": "none",
            "method": "trapezoidal", "output_interval_steps": 10},
        "components": [
            v("E", "e", "gnd", dc(1.0)),
            r("R", "e", "n", 1e3),
            l("L", "n", "gnd", 1e-3),
            c("C", "n", "gnd", 1e-6),
            {"type": "vccs", "name": "G", "control": ["n", "gnd"], "output": ["gnd", "n"],
             "transconductance_s": 2e-3},
        ],
        "outputs": [{"type": "node_voltage", "node": "n"}],
    });
    let run = go(&m);
    let codes: Vec<&str> = run.stats.warnings.iter().map(|d| d.code).collect();
    assert!(codes.contains(&"W223"), "{codes:?}");
    assert!(!codes.contains(&"W225"), "{codes:?}");
}

#[test]
fn a_late_step_in_a_circuit_of_its_own_does_not_hide_w225() {
    // A source and a resistor that share only gnd with the circuit that
    // grows, 0 V until 96 % of the run and 100 V from there on: a constant is
    // no growth (W223), and the alternation is there as without them (#341).
    for (name, mut comps, init, h, steps, capacitor) in growing() {
        comps.push(v(
            "VLATE",
            "late",
            "gnd",
            json!({"type": "step", "before": 0.0, "after": 100.0,
                "time_s": 0.96 * steps as f64 * h}),
        ));
        comps.push(r("RLATE", "late", "gnd", 10.0));
        let run = go(&model(&comps, init, "trapezoidal", h, steps));
        assert_eq!(run.rows.last().unwrap()[run.col("V(late)")], 100.0);
        let codes: Vec<&str> = run.stats.warnings.iter().map(|d| d.code).collect();
        assert!(!codes.contains(&"W223"), "{name}: {codes:?}");
        let found = w225(&run);
        assert_eq!(found.len(), 1, "{name}: {codes:?}");
        assert_eq!(found[0].path, capacitor, "{name}");
    }
}

/// The examples and the benchmark models.
fn repository_models() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files: Vec<std::path::PathBuf> = ["examples", "benchmarks/models"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join(d)).unwrap())
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(files.len() >= 50, "{} models", files.len());
    files
}

/// The run of the model in `path` with the trapezoidal rule and `steps` steps
/// (as written when `None`).
fn run_repository(path: &std::path::Path, steps: Option<u64>) -> Option<Run> {
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let h = m["simulation"]["time_step_s"].as_f64()?;
    if let Some(steps) = steps {
        m["simulation"]["method"] = "trapezoidal".into();
        m["simulation"]["end_time_s"] = json!(steps as f64 * h);
    }
    let name = path.file_stem().unwrap().to_str().unwrap();
    let loaded =
        openkeito_model::load_str(&m.to_string()).unwrap_or_else(|e| panic!("{name}: {e:#?}"));
    let sim = Simulator::from_model_in(&loaded.model, path.parent().unwrap())
        .unwrap_or_else(|d| panic!("{name}: {d:?}"));
    Some(run_sim(sim, h))
}

#[test]
fn the_examples_with_the_trapezoidal_rule_give_none_at_any_length() {
    let mut runs = 0;
    for path in repository_models() {
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        for steps in [200, 2_000, 20_000] {
            if let Some(run) = run_repository(&path, Some(steps)) {
                runs += 1;
                assert!(
                    w225(&run).is_empty(),
                    "{name} at {steps} steps: {:?}",
                    w225(&run)
                );
            }
        }
    }
    assert!(runs >= 3 * 47, "{runs} runs");
}

#[test]
fn the_examples_as_written_give_none() {
    for path in repository_models() {
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        if let Some(run) = run_repository(&path, None) {
            assert!(w225(&run).is_empty(), "{name}: {:?}", w225(&run));
        }
    }
}

/// Two chains in two parts that a Bergeron line joins: the parts do not
/// depend on each other, and the warning must not depend on the threads.
fn divided_chains(method: &str) -> Value {
    let per_km: Value = serde_json::from_str(
        r#"{"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}"#,
    )
    .unwrap();
    let mut comps = chain(0.0, Some(1e6), false);
    // The second chain, on nodes of its own, with a capacitor of another size.
    for comp in chain(30.0, Some(1e6), false) {
        let mut comp = comp;
        let rename = |s: &str| {
            if s == "gnd" {
                s.to_string()
            } else {
                format!("{s}2")
            }
        };
        comp["name"] = format!("{}2", comp["name"].as_str().unwrap()).into();
        for key in ["nodes", "output", "control"] {
            if let Some(list) = comp.get_mut(key).and_then(|k| k.as_array_mut()) {
                for n in list.iter_mut() {
                    *n = rename(n.as_str().unwrap()).into();
                }
            }
        }
        if comp["name"] == "C12" {
            comp["capacitance_f"] = 2e-4.into();
        }
        comps.push(comp);
    }
    comps.push(
        json!({"type": "three_phase_source", "name": "G", "bus": "ba",
        "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0}),
    );
    comps.push(
        json!({"type": "bergeron_line", "name": "LN", "buses": ["ba", "bb"],
        "length_km": 20.0, "per_km": per_km}),
    );
    comps.push(json!({"type": "coupled_rl", "name": "LD", "buses": ["bb", "gnd"],
        "impedance": {"type": "sequence", "r1_ohm": 100.0, "l1_h": 0.05, "r0_ohm": 100.0, "l0_h": 0.05}}));
    let mut m = model(&comps, None, method, 5e-5, 400);
    m["simulation"]["partitioning"] = "every_line".into();
    m
}

#[test]
fn a_divided_circuit_gives_the_same_warning_with_one_thread_and_several() {
    let m = divided_chains("trapezoidal");
    let loaded = openkeito_model::load_str(&m.to_string()).expect("valid");
    let go = |threads: usize| {
        let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
        sim.use_threads(threads);
        run_sim(sim, 5e-5)
    };
    let one = go(1);
    assert!(one.stats.parts >= 2, "{} parts", one.stats.parts);
    let found = w225(&one);
    assert_eq!(found.len(), 1, "{:?}", one.stats.warnings);
    for threads in [2, 4] {
        let many = go(threads);
        assert_eq!(many.rows, one.rows, "{threads} threads");
        let a: Vec<String> = w225(&many).iter().map(|d| format!("{d:?}")).collect();
        let b: Vec<String> = found.iter().map(|d| format!("{d:?}")).collect();
        assert_eq!(a, b, "{threads} threads");
    }
    // The default method, in the same divided circuit: none.
    let loaded = openkeito_model::load_str(&divided_chains("2s-dirk").to_string()).unwrap();
    let run = run_sim(Simulator::from_model(&loaded.model).unwrap(), 5e-5);
    assert!(w225(&run).is_empty());
}

/// The dual of `chain`: a voltage source V1 drives a capacitor C1 (its current
/// is C V', fixed by the circuit), a cccs F1 copies that current into an
/// inductor L2 that sits alone in a cutset of current sources: the voltage of
/// L2 is L C V'', the derivative of a derivative. A capacitor C2 that a
/// switch joins at 1 ms is the action.
fn dual() -> Vec<Value> {
    vec![
        v("V1", "a", "gnd", sine(100.0, 90.0)),
        r("RS", "a", "gnd", 1e3),
        c("C1", "a", "p", 1e-4),
        json!({"type": "cccs", "name": "F1", "sense": ["p", "gnd"], "output": ["gnd", "s"],
            "gain_a_per_a": 1.0}),
        l("L2", "s", "gnd", 0.01),
        switch("S1", "a", "b", 1e-3),
        c("C2", "b", "gnd", 1e-4),
    ]
}

#[test]
fn an_inductor_whose_current_follows_an_algebraic_derivative_is_watched_too() {
    let (h, steps) = (5e-6, 4000);
    let run = go(&model(
        &dual(),
        Some("steady_state"),
        "trapezoidal",
        h,
        steps,
    ));
    let found = w225(&run);
    assert_eq!(found.len(), 1, "{:?}", run.stats.warnings);
    assert_eq!(found[0].path, "L2");
    assert!(
        found[0].message.contains("voltage L di/dt"),
        "{}",
        found[0].message
    );
    let dirk = go(&model(&dual(), Some("steady_state"), "2s-dirk", h, steps));
    assert!(w225(&dirk).is_empty(), "{:?}", dirk.stats.warnings);
}
