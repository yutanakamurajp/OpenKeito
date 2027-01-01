//! The compiled evaluation (`ir.rs`) against the evaluation by the blocks
//! alone (`Controls::evaluate_reference`, `preview_reference`): the values,
//! the errors, the passes of the loops and the previews must be the same to
//! the last bit (`f64::to_bits`; two NaNs count as one), on the examples of the repository, on a
//! control system the size of the benchmark, on random graphs of every type
//! of block and on the order of the calls of the solver.

use super::*;
use serde_json::{json, Value};

/// A small generator of numbers (a linear congruential one with a fixed
/// seed), so that every run of the tests draws the same graphs.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    /// In `[0, 1)`.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 53) as f64
    }
    /// In `0..n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

/// The same bits, except that two NaNs are the same: the sign and payload of
/// a NaN that an operation makes depend on the order of the operands that the
/// compiler chose (they differ between compilers), and a NaN stops the run
/// (E251), so nothing reads them.
fn same_bits(x: f64, y: f64) -> bool {
    x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())
}

/// A measured quantity at the step `k`: a wave with noise, and now and then a
/// value that is not finite, huge, of the other sign or zero.
fn measured_value(rng: &mut Lcg, slot: usize, t: f64, wild: f64) -> f64 {
    if rng.chance(wild) {
        return match rng.below(8) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => 1e300,
            4 => -1e300,
            5 => 0.0,
            6 => -0.0,
            _ => -(1.0 + slot as f64),
        };
    }
    let w = 2.0 * std::f64::consts::PI * 50.0 * t + slot as f64;
    (1.0 + 0.3 * slot as f64) * w.sin() + 0.05 * rng.range(-1.0, 1.0)
}

/// The controls with the blocks (the compiled program) and the same without
/// it, and what is needed to compare them.
struct Pair {
    label: String,
    compiled: Controls,
    reference: Controls,
    h: f64,
    slots: usize,
    out_compiled: Vec<f64>,
    out_reference: Vec<f64>,
    /// Counts of what the comparison went through, for the tests that want
    /// to know that it was not empty.
    errors: usize,
    steps: usize,
    pv_ok: bool,
}

impl Pair {
    fn new(label: &str, make: impl Fn() -> Controls, h: f64, slots: usize) -> Pair {
        let (compiled, reference) = (make(), make());
        let n = compiled.values.len();
        let pv_ok = compiled.ir.pv_ok;
        Pair {
            label: label.to_string(),
            compiled,
            reference,
            h,
            slots,
            out_compiled: vec![0.0; n],
            out_reference: vec![0.0; n],
            errors: 0,
            steps: 0,
            pv_ok,
        }
    }

    fn same_values(&self, what: &str) {
        let (a, b) = (&self.compiled, &self.reference);
        assert_eq!(a.values.len(), b.values.len());
        for (k, (x, y)) in a.values.iter().zip(&b.values).enumerate() {
            assert!(
                same_bits(*x, *y),
                "{}: {what}: signal {} ({}): {x:e} against {y:e} at step {}",
                self.label,
                k,
                a.names[k],
                self.steps
            );
        }
        assert_eq!(
            a.loop_iterations, b.loop_iterations,
            "{}: {what}",
            self.label
        );
        assert_eq!(a.started, b.started, "{}: {what}", self.label);
    }

    fn same_result(
        &mut self,
        what: &str,
        a: Result<(), ControlError>,
        b: Result<(), ControlError>,
    ) {
        assert_eq!(a, b, "{}: {what} at step {}", self.label, self.steps);
        if a.is_err() {
            self.errors += 1;
        }
        self.same_values(what);
    }

    /// One grid point, as the solver calls: now and then the evaluation
    /// without committing first (the controller of Python), the evaluation,
    /// and previews at times within the step.
    fn step(&mut self, rng: &mut Lcg, wild: f64, overrides_chance: f64, signal_count: usize) {
        let t = self.steps as f64 * self.h;
        let measured: Vec<f64> = (0..self.slots)
            .map(|s| measured_value(rng, s, t, wild))
            .collect();
        let mut overrides = Vec::new();
        if signal_count > 0 && rng.chance(overrides_chance) {
            for _ in 0..1 + rng.below(3) {
                overrides.push((rng.below(signal_count), rng.range(-2.0, 2.0)));
            }
        }
        if rng.chance(0.3) {
            let a = self
                .compiled
                .evaluate_preview_state(t, &measured, &overrides);
            let b = self
                .reference
                .evaluate_reference(t, &measured, &overrides, false);
            self.same_result("evaluate_preview_state", a, b);
        }
        let a = if overrides.is_empty() && rng.chance(0.5) {
            self.compiled.evaluate(t, &measured)
        } else {
            self.compiled
                .evaluate_with_overrides(t, &measured, &overrides)
        };
        let b = self
            .reference
            .evaluate_reference(t, &measured, &overrides, true);
        self.same_result("evaluate", a, b);
        for fraction in [0.37, 0.999] {
            let tp = t + fraction * self.h;
            // What the last call left in `out` is not the same for each of
            // them, and arbitrary.
            let garbage: Vec<f64> = (0..self.out_compiled.len())
                .map(|_| rng.range(-5.0, 5.0))
                .collect();
            self.out_compiled.copy_from_slice(&garbage);
            self.out_reference.copy_from_slice(&garbage);
            let held = if rng.chance(0.2) { &overrides[..] } else { &[] };
            self.compiled
                .preview_with_overrides(tp, &mut self.out_compiled, held);
            self.reference
                .preview_reference(tp, &mut self.out_reference, held);
            for (k, (x, y)) in self
                .out_compiled
                .iter()
                .zip(&self.out_reference)
                .enumerate()
            {
                assert!(
                    same_bits(*x, *y),
                    "{}: preview at {tp:e}: signal {k} ({}): {x:e} against {y:e} at step {}",
                    self.label,
                    self.compiled.names[k],
                    self.steps
                );
            }
        }
        self.steps += 1;
    }

    fn run(&mut self, steps: usize, rng: &mut Lcg, wild: f64, overrides_chance: f64) {
        let n = self.compiled.values.len();
        for _ in 0..steps {
            self.step(rng, wild, overrides_chance, n);
        }
    }
}

fn controls_of(blocks: &Value, h: f64, slots: &[usize]) -> Controls {
    let blocks: Vec<model::Control> = serde_json::from_value(blocks.clone()).unwrap();
    let slots = slots.to_vec();
    Controls::new(&blocks, h, model::FormatVersion::CURRENT, move |i| slots[i])
}

/// The first measured value of every block (a quantity is one value, a
/// three-phase one three).
fn slots_of(controls: &[model::Control]) -> (Vec<usize>, usize) {
    let (mut slots, mut k) = (Vec::new(), 0);
    for c in controls {
        slots.push(k);
        match c {
            model::Control::Measurement(_) => k += 1,
            model::Control::ThreePhaseMeasurement(_) => k += 3,
            _ => {}
        }
    }
    (slots, k)
}

// ---- the examples and the benchmark models ----

fn model_files() -> Vec<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["examples", "examples/grid_test", "benchmarks/models"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn examples_and_benchmark_models_give_the_same_bits() {
    let (mut with_controls, mut loops, mut not_previewed) = (0, 0, 0);
    for file in model_files() {
        let text = std::fs::read_to_string(&file).unwrap();
        // Files that are not models, or that need what is beside them.
        let Ok(loaded) = openkeito_model::load_str(&text) else {
            continue;
        };
        let v = loaded.model;
        let expanded = v.expanded();
        if expanded.controls.is_empty()
            || expanded
                .controls
                .iter()
                .any(|c| matches!(c, model::Control::Dll(_)))
        {
            continue;
        }
        with_controls += 1;
        let (slots, count) = slots_of(&expanded.controls);
        let make = || {
            let slots = slots.clone();
            Controls::with_dlls(&v, move |i| slots[i], Vec::new())
        };
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let h = expanded.simulation.time_step_s;
        let mut pair = Pair::new(&name, make, h, count.max(1));
        loops += pair.compiled.plan.iter().filter(|g| g.iterate).count();
        not_previewed += usize::from(!pair.pv_ok);
        let mut rng = Lcg(0x1234_5678 ^ name.len() as u64);
        // Without anything wild, then with it.
        pair.run(300, &mut rng, 0.0, 0.0);
        pair.run(300, &mut rng, 0.02, 0.1);
    }
    assert!(
        with_controls >= 15,
        "only {with_controls} models with controls"
    );
    assert!(loops > 0, "no loop among the models");
    // The example models do not read a previewed signal that is written
    // after: all of them use the compiled preview.
    assert_eq!(not_previewed, 0);
}

// ---- a control system of the size of the benchmark ----

/// Four machines with an AVR and a governor and five converters with the
/// controls of the benchmark `blocks_with_controls` (tests/benchmark.rs): the
/// quantities that come from the circuit and the converters are measurements
/// here.
fn benchmark_like_controls() -> Value {
    let mut controls = vec![
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "constant", "name": "f_nom", "value": 50.0}),
    ];
    for g in 1..5 {
        let m = |n: String| json!({"type": "measurement", "name": n, "quantity": {"type": "node_voltage", "node": "n1"}});
        controls.extend([
            m(format!("vt_{g}")),
            m(format!("speed_{g}")),
            m(format!("efd0_{g}")),
            m(format!("tm0_{g}")),
            json!({"type": "gain", "name": format!("efd0_over_ka_{g}"), "input": format!("efd0_{g}"), "gain": 0.005}),
            json!({"type": "sum", "name": format!("vref_now_{g}"), "inputs": [format!("vt_{g}"), format!("efd0_over_ka_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "initial_value", "name": format!("vref_{g}"), "input": format!("vref_now_{g}")}),
            json!({"type": "sum", "name": format!("v_error_{g}"), "inputs": [format!("vref_{g}"), format!("vt_{g}")], "signs": [1.0, -1.0]}),
            json!({"type": "lag", "name": format!("efd_{g}"), "input": format!("v_error_{g}"), "gain": 200.0, "time_constant_s": 0.02, "minimum": -6.4, "maximum": 7.0}),
            json!({"type": "initial_value", "name": format!("pref_{g}"), "input": format!("tm0_{g}")}),
            json!({"type": "sum", "name": format!("speed_error_{g}"), "inputs": ["one", format!("speed_{g}")], "signs": [1.0, -1.0]}),
            json!({"type": "gain", "name": format!("droop_{g}"), "input": format!("speed_error_{g}"), "gain": 20.0}),
            json!({"type": "sum", "name": format!("p_command_{g}"), "inputs": [format!("pref_{g}"), format!("droop_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("pm_{g}"), "input": format!("p_command_{g}"), "gain": 1.0, "time_constant_s": 0.5, "minimum": 0.0, "maximum": 1.1}),
            json!({"type": "quotient", "name": format!("tm_{g}"), "inputs": [format!("pm_{g}"), format!("speed_{g}")], "minimum_denominator": 0.1}),
        ]);
    }
    for g in 0..5 {
        let ibr = format!("IBR{g}");
        let m = |n: String| json!({"type": "measurement", "name": n, "quantity": {"type": "node_voltage", "node": "n1"}});
        controls.extend([
            m(format!("{ibr}.v_d")),
            m(format!("{ibr}.pll.frequency_hz")),
            json!({"type": "constant", "name": format!("ibr_q0_{g}"), "value": 2.0}),
            json!({"type": "initial_value", "name": format!("ibr_vref_base_{g}"), "input": format!("{ibr}.v_d")}),
            json!({"type": "gain", "name": format!("ibr_q_droop0_{g}"), "input": format!("ibr_q0_{g}"), "gain": 0.01}),
            json!({"type": "sum", "name": format!("ibr_vref_{g}"), "inputs": [format!("ibr_vref_base_{g}"), format!("ibr_q_droop0_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "gain", "name": format!("ibr_q_droop_{g}"), "input": format!("ibr_q_cmd_{g}"), "gain": 0.01}),
            json!({"type": "sum", "name": format!("ibr_verr_{g}"), "inputs": [format!("ibr_vref_{g}"), format!("{ibr}.v_d"), format!("ibr_q_droop_{g}")], "signs": [1.0, -1.0, -1.0]}),
            json!({"type": "dead_band", "name": format!("ibr_vdb_{g}"), "input": format!("ibr_verr_{g}"), "lower": -0.005, "upper": 0.005}),
            json!({"type": "gain", "name": format!("ibr_vq_{g}"), "input": format!("ibr_vdb_{g}"), "gain": 40.0}),
            json!({"type": "sum", "name": format!("ibr_q_sum_{g}"), "inputs": [format!("ibr_q0_{g}"), format!("ibr_vq_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("ibr_q_cmd_{g}"), "input": format!("ibr_q_sum_{g}"), "time_constant_s": 0.02, "minimum": -8.0, "maximum": 8.0}),
            json!({"type": "sum", "name": format!("ibr_ferr_{g}"), "inputs": ["f_nom", format!("{ibr}.pll.frequency_hz")], "signs": [1.0, -1.0]}),
            json!({"type": "dead_band", "name": format!("ibr_fdb_{g}"), "input": format!("ibr_ferr_{g}"), "lower": -0.015, "upper": 0.015}),
            json!({"type": "gain", "name": format!("ibr_fp_{g}"), "input": format!("ibr_fdb_{g}"), "gain": 8.0}),
            json!({"type": "constant", "name": format!("ibr_p0_{g}"), "value": 10.0}),
            json!({"type": "sum", "name": format!("ibr_p_sum_{g}"), "inputs": [format!("ibr_p0_{g}"), format!("ibr_fp_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("ibr_p_cmd_{g}"), "input": format!("ibr_p_sum_{g}"), "time_constant_s": 0.02, "minimum": 0.0, "maximum": 20.0}),
        ]);
    }
    Value::Array(controls)
}

#[test]
fn a_control_system_of_the_benchmark_gives_the_same_bits() {
    let blocks = benchmark_like_controls();
    let parsed: Vec<model::Control> = serde_json::from_value(blocks.clone()).unwrap();
    let (slots, count) = slots_of(&parsed);
    for h in [10e-6, 50e-6] {
        let mut pair = Pair::new("benchmark", || controls_of(&blocks, h, &slots), h, count);
        assert!(pair.compiled.plan.iter().filter(|g| g.iterate).count() >= 5);
        assert!(pair.pv_ok);
        let mut rng = Lcg(332);
        pair.run(400, &mut rng, 0.0, 0.0);
        pair.run(400, &mut rng, 0.01, 0.2);
        assert!(pair.compiled.loop_iterations > 0);
    }
}

// ---- random graphs of every type of block ----

/// The type names of the blocks that are built without outside files: every
/// type but `dll`.
fn types() -> Vec<(&'static str, Value)> {
    openkeito_model::component_catalog()
        .into_iter()
        .filter(|c| c.category == "control" && c.type_name != "dll")
        .map(|c| (c.type_name, c.example))
        .collect()
}

/// `pool[k]` replaces the signal names of the example `example`.
fn with_inputs(example: &Value, names: &std::collections::HashMap<String, String>) -> Value {
    match example {
        Value::String(s) => names.get(s).map_or_else(|| example.clone(), |n| json!(n)),
        Value::Array(a) => Value::Array(a.iter().map(|v| with_inputs(v, names)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let v = if k == "name" || k == "type" {
                        v.clone()
                    } else {
                        with_inputs(v, names)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        _ => example.clone(),
    }
}

/// A random graph of `n` blocks of random types, or `None` when the draw has
/// a loop that is not allowed. The inputs of a block come from the blocks
/// before it; those that do not act on the output within a step (the input
/// of a lag, an integrator, ...) may come from any block, which makes loops.
fn random_graph(rng: &mut Lcg, n: usize, h: f64) -> Option<Vec<model::Control>> {
    let types = types();
    // First the types and the names of the signals, with the examples.
    let mut kinds = Vec::new();
    let mut signals: Vec<Vec<String>> = Vec::new();
    for k in 0..n {
        let (kind, example) = &types[if k < 2 {
            // Sources first.
            let sources = [
                "constant",
                "measurement",
                "three_phase_measurement",
                "sine_wave",
            ];
            let want = sources[rng.below(sources.len())];
            types.iter().position(|t| t.0 == want).unwrap()
        } else {
            rng.below(types.len())
        }];
        let mut ex = example.clone();
        ex["name"] = json!(format!("b{k}"));
        let c: model::Control = serde_json::from_value(ex.clone()).unwrap();
        signals.push(c.signal_names());
        kinds.push((*kind, ex));
    }
    let all: Vec<String> = signals.iter().flatten().cloned().collect();
    let mut blocks = Vec::new();
    for (k, (kind, ex)) in kinds.iter().enumerate() {
        let earlier: Vec<&String> = signals[..k].iter().flatten().collect();
        let parsed: model::Control = serde_json::from_value(ex.clone()).unwrap();
        let mut names = std::collections::HashMap::new();
        for (field, signal) in parsed.inputs() {
            if names.contains_key(signal) {
                continue;
            }
            let delayed = !parsed.is_direct(field.as_str(), h);
            let pick = if delayed && rng.chance(0.6) || earlier.is_empty() {
                all[rng.below(all.len())].clone()
            } else {
                earlier[rng.below(earlier.len())].clone()
            };
            names.insert(signal.to_string(), pick);
        }
        let mut j = with_inputs(ex, &names);
        let pool = |rng: &mut Lcg| -> String {
            if earlier.is_empty() {
                all[rng.below(all.len())].clone()
            } else {
                earlier[rng.below(earlier.len())].clone()
            }
        };
        match *kind {
            "sum" => {
                let len = [1, 2, 2, 3, 4, 5, 6, 8][rng.below(8)];
                j["inputs"] = json!((0..len).map(|_| pool(rng)).collect::<Vec<_>>());
                j["signs"] = json!((0..len)
                    .map(|_| if rng.chance(0.5) {
                        1.0
                    } else {
                        rng.range(-2.0, 2.0)
                    })
                    .collect::<Vec<_>>());
            }
            "product" => {
                let len = [1, 2, 2, 3, 4, 5, 6, 8][rng.below(8)];
                j["inputs"] = json!((0..len).map(|_| pool(rng)).collect::<Vec<_>>());
            }
            "quotient" => {
                if rng.chance(0.5) {
                    j.as_object_mut().unwrap().remove("minimum_denominator");
                } else {
                    j["minimum_denominator"] = json!(rng.range(1e-3, 0.5));
                }
            }
            "limiter" => {
                // Numbers, signals, or one of them missing; the signals may
                // be inverted (minimum above maximum).
                let bound = |rng: &mut Lcg| match rng.below(3) {
                    0 => Some(json!(rng.range(-3.0, 3.0))),
                    1 => Some(json!(pool(rng))),
                    _ => None,
                };
                for key in ["minimum", "maximum"] {
                    match bound(rng) {
                        Some(v) => j[key] = v,
                        None => {
                            j.as_object_mut().unwrap().remove(key);
                        }
                    }
                }
                // The limits of a number: ordered, or on the boundary of
                // the input at times.
                if let (Some(lo), Some(hi)) = (j["minimum"].as_f64(), j["maximum"].as_f64()) {
                    if lo > hi {
                        j["minimum"] = json!(hi);
                        j["maximum"] = json!(lo);
                    }
                }
            }
            "expression" => {
                let first = pool(rng);
                let second = (0..20).map(|_| pool(rng)).find(|s| *s != first);
                j = match second {
                    Some(second) => json!({"type": "expression", "name": format!("b{k}"),
                        "inputs": [first, second],
                        "expression": "u0 * 2 - sin(u1) / (1.5 + u0 * u0)"}),
                    None => json!({"type": "expression", "name": format!("b{k}"),
                        "inputs": [first], "expression": "u0 * 2 - sin(u0)"}),
                };
            }
            _ => {}
        }
        blocks.push(serde_json::from_value::<model::Control>(j).ok()?);
    }
    model::evaluation_plan(&blocks, h).ok()?;
    Some(blocks)
}

#[test]
fn random_graphs_of_every_type_of_block_give_the_same_bits() {
    let h = 5e-5;
    let (mut graphs, mut seen_types) = (0, std::collections::BTreeSet::new());
    let (mut loops, mut not_ok, mut errors, mut compared) = (0, 0, 0, 0);
    for seed in 0..400u64 {
        let mut rng = Lcg(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xabcdef);
        let n = 4 + rng.below(30);
        let Some(blocks) = random_graph(&mut rng, n, h) else {
            continue;
        };
        graphs += 1;
        for c in &blocks {
            seen_types.insert(c.type_name());
        }
        let (slots, count) = slots_of(&blocks);
        let make = || Controls::new(&blocks, h, model::FormatVersion::CURRENT, |i| slots[i]);
        let mut pair = Pair::new(&format!("seed {seed}"), make, h, count.max(1));
        loops += pair.compiled.plan.iter().filter(|g| g.iterate).count();
        not_ok += usize::from(!pair.pv_ok);
        pair.run(60, &mut rng, 0.0, 0.0);
        pair.run(60, &mut rng, 0.05, 0.3);
        errors += pair.errors;
        compared += pair.steps;
    }
    // Every type but the dll block was drawn, with loops and with errors.
    assert_eq!(seen_types.len(), 41, "types drawn: {seen_types:?}");
    assert!(graphs > 100, "{graphs} graphs");
    assert!(loops > 20, "{loops} loops");
    // The blocks with a preview read only inputs that are direct, which the
    // plan puts before them: no graph needs the walk over the plan.
    assert_eq!(not_ok, 0);
    assert!(
        errors > 0 && errors < compared,
        "{errors} errors in {compared}"
    );
}

// ---- the errors, in names and in order ----

#[test]
fn errors_name_the_same_blocks_and_signals() {
    let h = 1e-4;
    // A quotient by zero without a guard, two of them (the first one in the
    // order of the blocks is named), and a loop of gain 1.5 that does not
    // settle.
    let divide = json!([
        {"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n"}},
        {"type": "constant", "name": "one", "value": 1.0},
        {"type": "quotient", "name": "q2", "inputs": ["one", "m"]},
        {"type": "quotient", "name": "q1", "inputs": ["one", "m"]},
        {"type": "gain", "name": "after", "input": "q1", "gain": 2.0},
    ]);
    let mut pair = Pair::new(
        "quotient",
        || controls_of(&divide, h, &[0, 0, 0, 0, 0]),
        h,
        1,
    );
    let a = pair.compiled.evaluate(0.0, &[0.0]);
    let b = pair.reference.evaluate_reference(0.0, &[0.0], &[], true);
    assert!(
        matches!(&a, Err(ControlError::NotFinite { signal, block_type })
        if signal == "q2" && *block_type == "quotient")
    );
    pair.same_result("quotient", a, b);

    let unstable = json!([
        {"type": "constant", "name": "c", "value": 1.0},
        {"type": "sum", "name": "s", "inputs": ["c", "g"], "signs": [1.0, 1.0]},
        {"type": "lag", "name": "x", "input": "s", "time_constant_s": 1e-9, "gain": 1.0},
        {"type": "gain", "name": "g", "input": "x", "gain": -1.5},
    ]);
    let mut pair = Pair::new("loop", || controls_of(&unstable, h, &[0; 4]), h, 1);
    for k in 0..4 {
        let t = k as f64 * h;
        let a = pair.compiled.evaluate(t, &[0.0]);
        let b = pair.reference.evaluate_reference(t, &[0.0], &[], true);
        if k > 0 {
            assert!(
                matches!(&a, Err(ControlError::LoopNotConverged { blocks }) if blocks.len() == 3),
                "{a:?}"
            );
        }
        pair.same_result("loop", a, b);
    }
}

// ---- the order of the calls of the solver ----

#[test]
fn evaluating_without_committing_then_committing_gives_the_same_bits() {
    let h = 1e-4;
    let blocks = json!([
        {"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n"}},
        {"type": "initial_value", "name": "m0", "input": "m"},
        {"type": "sum", "name": "e", "inputs": ["m0", "m"], "signs": [1.0, -1.0]},
        {"type": "pi", "name": "pi", "input": "e", "proportional_gain": 2.0, "integral_gain_per_s": 50.0},
        {"type": "lag", "name": "lag", "input": "pi", "time_constant_s": 0.001},
        {"type": "step", "name": "s", "time_s": 2e-4, "before": 0.0, "after": 1.0},
        {"type": "timer", "name": "tm", "input": "s", "delay_s": 1e-4},
    ]);
    let mut pair = Pair::new("order", || controls_of(&blocks, h, &[0; 7]), h, 1);
    assert!(!pair.compiled.started && !pair.reference.started);
    // The first grid point: evaluated without committing twice (the value at
    // t = 0 is taken again), then with committing; started turns once.
    for measured in [[0.7], [0.9]] {
        let a = pair.compiled.evaluate_preview_state(0.0, &measured, &[]);
        let b = pair
            .reference
            .evaluate_reference(0.0, &measured, &[], false);
        pair.same_result("preview state", a, b);
        assert!(!pair.compiled.started);
    }
    let a = pair.compiled.evaluate(0.0, &[1.1]);
    let b = pair.reference.evaluate_reference(0.0, &[1.1], &[], true);
    pair.same_result("t = 0", a, b);
    assert!(pair.compiled.started);
    // The value at t = 0 is the last one that was evaluated at it.
    let k = pair.compiled.names.iter().position(|n| n == "m0").unwrap();
    assert_eq!(pair.compiled.values[k], 1.1);
    for step in 1..6 {
        let t = step as f64 * h;
        let m = [1.1 - 0.05 * step as f64];
        let a = pair.compiled.evaluate_preview_state(t, &m, &[]);
        let b = pair.reference.evaluate_reference(t, &m, &[], false);
        pair.same_result("preview state", a, b);
        let a = pair.compiled.evaluate(t, &m);
        let b = pair.reference.evaluate_reference(t, &m, &[], true);
        pair.same_result("evaluate", a, b);
    }
}

#[test]
fn the_walk_over_the_plan_is_taken_when_the_program_cannot_be_used() {
    // No block type of today needs it (see `random_graphs...`); the guard
    // is for one that reads an input that is not direct. It is the
    // reference by construction, and is taken with overrides as well.
    let h = 5e-5;
    let blocks = benchmark_like_controls();
    let parsed: Vec<model::Control> = serde_json::from_value(blocks.clone()).unwrap();
    let (slots, count) = slots_of(&parsed);
    let mut pair = Pair::new("fallback", || controls_of(&blocks, h, &slots), h, count);
    pair.compiled.ir.pv_ok = false;
    let mut rng = Lcg(5);
    pair.run(100, &mut rng, 0.01, 0.5);
}

#[test]
fn every_block_with_a_preview_says_so() {
    // A block that overrides `preview` but not `has_preview` would be left
    // out of the compiled preview. A signal graph that previews each type
    // after an evaluation shows it: the previews differ from the plan's.
    // The random graphs above draw each type, with every input an earlier
    // signal here, so that the compiled preview is taken.
    let h = 5e-5;
    let mut checked = std::collections::BTreeSet::new();
    for (kind, example) in types() {
        // The block after a source that gives it values that differ.
        let mut ex = example.clone();
        ex["name"] = json!("b");
        let probe: model::Control = serde_json::from_value(ex.clone()).unwrap();
        let mut blocks = vec![
            json!({"type": "sine_wave", "name": "src", "amplitude": 1.0, "frequency_hz": 50.0}),
            json!({"type": "ramp", "name": "src2", "slope_per_s": 40.0}),
        ];
        let names: std::collections::HashMap<String, String> = probe
            .inputs()
            .into_iter()
            .enumerate()
            .map(|(k, (_, s))| {
                (
                    s.to_string(),
                    if k % 2 == 0 { "src" } else { "src2" }.to_string(),
                )
            })
            .collect();
        let mut j = with_inputs(&ex, &names);
        if kind == "expression" {
            j = json!({"type": "expression", "name": "b", "inputs": ["src", "src2"], "expression": "u0 - u1"});
        }
        if kind == "pi" || kind == "lag" || kind == "integrator" {
            // Nothing to preview: has_preview stays false below.
        }
        blocks.push(j);
        let Ok(blocks) = blocks
            .into_iter()
            .map(serde_json::from_value::<model::Control>)
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        if model::evaluation_plan(&blocks, h).is_err() {
            continue;
        }
        let (slots, count) = slots_of(&blocks);
        let make = || Controls::new(&blocks, h, model::FormatVersion::CURRENT, |i| slots[i]);
        let mut pair = Pair::new(kind, make, h, count.max(1));
        assert!(pair.pv_ok, "{kind}");
        let mut rng = Lcg(7);
        pair.run(40, &mut rng, 0.0, 0.0);
        checked.insert(kind);
    }
    assert!(checked.len() >= 38, "{checked:?}");
}

#[test]
fn a_step_turns_within_the_grid_tolerance_of_a_grid_point_and_not_beyond() {
    use super::time::GRID_TOLERANCE;
    let h = 1e-4;
    let time_s = 5e-4;
    let blocks = json!([
        {"type": "step", "name": "s", "time_s": time_s, "before": 2.0, "after": 7.0},
        {"type": "gain", "name": "g", "input": "s", "gain": 1.0},
    ]);
    let mut pair = Pair::new("step", || controls_of(&blocks, h, &[0, 0]), h, 1);
    // At the grid points: just inside the tolerance (the step has turned),
    // just outside it (it has not), exactly at the time, and after.
    for (offset, after) in [
        (-0.5 * GRID_TOLERANCE * h, true),
        (-0.9 * GRID_TOLERANCE * h, true),
        (-2.0 * GRID_TOLERANCE * h, false),
        (-1e-3 * h, false),
        (0.0, true),
        (h, true),
    ] {
        let t = time_s + offset;
        let a = pair.compiled.evaluate(t, &[0.0]);
        let b = pair.reference.evaluate_reference(t, &[0.0], &[], true);
        pair.same_result("step", a, b);
        assert_eq!(
            pair.compiled.values[0],
            if after { 7.0 } else { 2.0 },
            "offset {offset:e}"
        );
        // The previews allow for no rounding: only from `time_s` on.
        let mut out = vec![0.0; 2];
        let mut out_ref = vec![0.0; 2];
        pair.compiled.preview_with_overrides(t, &mut out, &[]);
        pair.reference.preview_reference(t, &mut out_ref, &[]);
        assert_eq!(out, out_ref);
        assert_eq!(
            out[0],
            if t >= time_s { 7.0 } else { 2.0 },
            "offset {offset:e}"
        );
    }
}

#[test]
fn the_compiled_preview_is_taken_for_a_plan_that_reads_forward_only() {
    let h = 1e-4;
    let blocks = json!([
        {"type": "measurement", "name": "m", "quantity": {"type": "node_voltage", "node": "n"}},
        {"type": "constant", "name": "k", "value": 0.5},
        {"type": "comparator", "name": "c", "inputs": ["m", "k"]},
        {"type": "gain", "name": "g", "input": "c", "gain": 3.0},
    ]);
    let parsed: Vec<model::Control> = serde_json::from_value(blocks.clone()).unwrap();
    let c = controls_of(&blocks, h, &[0; 4]);
    assert!(
        c.ir.pv_ok,
        "every previewed block reads what is written before it"
    );
    // The same blocks in a plan that puts the gain before the comparator it
    // reads: the previewed gain would read a signal written after it.
    let group = |blocks: Vec<usize>| model::EvaluationGroup {
        blocks,
        iterate: false,
    };
    let wrong = vec![
        group(vec![3]),
        group(vec![0]),
        group(vec![1]),
        group(vec![2]),
    ];
    let program = ir::compile(
        &parsed,
        &c.blocks,
        &c.ranges,
        &wrong,
        &c.names,
        &|_| 0,
        &vec![None; parsed.len()],
    );
    assert!(!program.pv_ok);
    // A block that is not previewed may read forward: a lag of the gain
    // placed first does not count.
    let lag = json!([
        {"type": "lag", "name": "x", "input": "g", "time_constant_s": 1e-3},
        {"type": "gain", "name": "g", "input": "x", "gain": 0.5},
    ]);
    assert!(controls_of(&lag, h, &[0, 0]).ir.pv_ok);
}

#[test]
fn part_preview_matches_full_preview_bit_for_bit_across_block_types() {
    // Two independent part control chains plus a shared measurement/PLL/PI/
    // Expression/Lookup/Limiter/Dq0ToAbc/Timer mix. Each part's `PartPreview`
    // must match `preview_with_overrides` bit-for-bit on every target signal
    // at every intra-step time (even when `out` starts filled with NaNs), while
    // excluding unrelated blocks from the other part.
    let h = 2e-5;
    let blocks = json!([
        {"type": "measurement", "name": "v_a", "quantity": {"type": "node_voltage", "node": "a"}},
        {"type": "measurement", "name": "v_b", "quantity": {"type": "node_voltage", "node": "b"}},
        {"type": "measurement", "name": "v_c", "quantity": {"type": "node_voltage", "node": "c"}},
        {"type": "constant", "name": "k_one", "value": 1.0},
        {"type": "constant", "name": "k_lim", "value": 0.9},
        {"type": "pll", "name": "pll_a", "inputs": ["v_a", "v_b", "v_c"], "nominal_frequency_hz": 50.0, "rated_amplitude": 1.0, "proportional_gain": 50.0, "integral_gain_per_s": 500.0},
        {"type": "pi", "name": "pi_a", "input": "v_a", "proportional_gain": 0.4, "integral_gain_per_s": 10.0},
        {"type": "dq0_to_abc", "name": "ref_abc", "d": "pi_a", "q": "k_one", "angle": "pll_a.theta"},
        {"type": "piecewise_linear", "name": "lut_a", "input": "ref_abc.a", "x": [-2.0, 0.0, 2.0], "y": [-0.8, 0.1, 0.8]},
        {"type": "limiter", "name": "lim_a", "input": "lut_a", "minimum": -0.95, "maximum": "k_lim"},
        {"type": "expression", "name": "expr_a", "inputs": ["lim_a", "pll_a.d"], "expression": "0.5 * lim_a + 0.1 * u1"},
        {"type": "triangle_wave", "name": "tri_a", "frequency_hz": 2000.0, "minimum": -1.0, "maximum": 1.0, "phase_deg": 15.0},
        {"type": "comparator", "name": "gate_a", "inputs": ["expr_a", "tri_a"]},
        // Part B chain: separate carrier, sine wave, sum, gain, comparator, timer.
        {"type": "sine_wave", "name": "ref_b", "amplitude": 0.7, "frequency_hz": 50.0, "phase_deg": 40.0},
        {"type": "gain", "name": "gain_b", "input": "ref_b", "gain": 0.8},
        {"type": "sum", "name": "sum_b", "inputs": ["gain_b", "v_b"], "signs": [1.0, -1.0]},
        {"type": "triangle_wave", "name": "tri_b", "frequency_hz": 3700.0, "minimum": -1.0, "maximum": 1.0, "phase_deg": 60.0},
        {"type": "comparator", "name": "raw_b", "inputs": ["sum_b", "tri_b"]},
        {"type": "timer", "name": "gate_b", "input": "raw_b", "delay_s": 5e-6},
        // Non-previewed target signal directly (PI output).
        {"type": "pi", "name": "pi_only", "input": "v_c", "proportional_gain": 1.0, "integral_gain_per_s": 20.0},
    ]);
    let parsed: Vec<model::Control> = serde_json::from_value(blocks.clone()).unwrap();
    let (slots, n_meas) = slots_of(&parsed);
    let mut c = controls_of(&blocks, h, &slots);
    let idx = |name: &str| c.names.iter().position(|n| n == name).expect(name);

    let gate_a = idx("gate_a");
    let gate_b = idx("gate_b");
    let pi_only = idx("pi_only");
    let lim_a = idx("lim_a");
    let sum_b = idx("sum_b");
    let plan_a = c.part_preview(&[gate_a]).expect("plan A");
    let plan_b = c.part_preview(&[gate_b]).expect("plan B");
    let plan_pi = c.part_preview(&[pi_only]).expect("plan PI");
    let plan_empty = c.part_preview(&[]).expect("empty plan");

    assert!(plan_a.pv.len() < c.ir.pv.len());
    assert!(plan_b.pv.len() < c.ir.pv.len());
    assert!(plan_pi.pv.is_empty());
    assert_eq!(plan_pi.copy_sigs, [pi_only as u32]);
    assert!(plan_empty.pv.is_empty() && plan_empty.copy_sigs.is_empty());
    assert!(!plan_pi.has_vertices());
    assert!(!plan_empty.has_vertices());

    let mut rng = Lcg(0x51a1_cafe_1234_5678);
    let n_sig = c.values.len();
    let mut full = vec![0.0; n_sig];
    let mut part = vec![0.0; n_sig];

    for step in 0..12 {
        let t = step as f64 * h;
        let measured: Vec<f64> = (0..n_meas)
            .map(|s| measured_value(&mut rng, s, t, 0.0))
            .collect();
        c.evaluate(t, &measured).expect("evaluate succeeds");
        for frac in [0.0, 0.25, 0.5, 0.73, 1.0] {
            let tp = t + frac * h;
            full.fill(f64::NAN);
            c.preview_with_overrides(tp, &mut full, &[]);

            for &(sig, plan, label) in &[
                (gate_a, &plan_a, "A"),
                (gate_b, &plan_b, "B"),
                (pi_only, &plan_pi, "PI"),
            ] {
                part.fill(f64::NAN);
                c.preview_part_with_overrides(tp, &mut part, &[], plan);
                assert_eq!(
                    part[sig].to_bits(),
                    full[sig].to_bits(),
                    "step {step} frac {frac} part {label}: {} vs {}",
                    part[sig],
                    full[sig]
                );
            }

            // With non-empty external overrides, `preview_part_with_overrides`
            // falls back to full preview and matches bit-for-bit on all signals.
            let ov = [(lim_a, 0.25), (sum_b, -0.35)];
            full.fill(f64::NAN);
            part.fill(f64::NAN);
            c.preview_with_overrides(tp, &mut full, &ov);
            c.preview_part_with_overrides(tp, &mut part, &ov, &plan_a);
            for k in 0..n_sig {
                assert_eq!(
                    part[k].to_bits(),
                    full[k].to_bits(),
                    "override step {step} frac {frac} sig {k}"
                );
            }
        }
    }
}

#[test]
fn vertices_part_returns_only_turning_blocks_feeding_the_part() {
    let h = 1e-4;
    let blocks = json!([
        {"type": "constant", "name": "ref_a", "value": 0.2},
        {"type": "constant", "name": "ref_b", "value": -0.3},
        {"type": "triangle_wave", "name": "tri_a", "frequency_hz": 2000.0, "minimum": -1.0, "maximum": 1.0, "phase_deg": 0.0},
        {"type": "triangle_wave", "name": "tri_b", "frequency_hz": 3700.0, "minimum": -1.0, "maximum": 1.0, "phase_deg": 45.0},
        {"type": "comparator", "name": "gate_a", "inputs": ["ref_a", "tri_a"]},
        {"type": "comparator", "name": "gate_b", "inputs": ["ref_b", "tri_b"]},
        {"type": "comparator", "name": "gate_const", "inputs": ["ref_a", "ref_b"]},
    ]);
    let mut c = controls_of(&blocks, h, &[0; 7]);
    c.evaluate(0.0, &[]).expect("eval");
    let idx = |name: &str| c.names.iter().position(|n| n == name).expect(name);

    let plan_a = c.part_preview(&[idx("gate_a")]).expect("plan A");
    let plan_b = c.part_preview(&[idx("gate_b")]).expect("plan B");
    let plan_both = c
        .part_preview(&[idx("gate_a"), idx("gate_b")])
        .expect("plan both");
    let plan_const = c.part_preview(&[idx("gate_const")]).expect("plan const");

    assert_eq!(plan_a.turning.len(), 1);
    assert_eq!(plan_b.turning.len(), 1);
    assert_ne!(plan_a.turning[0], plan_b.turning[0]);
    assert_eq!(plan_both.turning.len(), 2);
    assert!(plan_const.turning.is_empty());
    assert!(!plan_const.has_vertices());

    // Over [0, 1 ms], tri_a (2 kHz -> half-period 0.25 ms) has vertices at
    // 0.25, 0.50, 0.75 ms; tri_b (3.7 kHz) has distinct vertices.
    let (ta, tb) = (0.0, 1e-3);
    let mut va = Vec::new();
    let mut vb = Vec::new();
    let mut vboth = Vec::new();
    let mut vall = Vec::new();
    let mut vconst = Vec::new();
    c.vertices_part(ta, tb, &mut va, &plan_a);
    c.vertices_part(ta, tb, &mut vb, &plan_b);
    c.vertices_part(ta, tb, &mut vboth, &plan_both);
    c.vertices(ta, tb, &mut vall);
    c.vertices_part(ta, tb, &mut vconst, &plan_const);

    assert_eq!(va.len(), 3, "tri_a vertices in (0, 1ms): {va:?}");
    assert!(!vb.is_empty());
    for &t in &vb {
        assert!(
            va.iter().all(|&x| (x - t).abs() > 1e-9),
            "plan A must exclude tri_b vertex {t}: {va:?}"
        );
    }
    assert_eq!(vboth, vall);
    assert!(vconst.is_empty());
}
