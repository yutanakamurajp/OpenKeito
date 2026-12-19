//! The control block `positive_sequence` (format 0.23) against closed-form
//! solutions: delayed-signal cancellation y = (s(t) + j s(t - T/4)) / 2.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model as run, Run};
use serde_json::{json, Value};

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(&format!("S({name})"));
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

/// One component of the three phase quantities: peak value, frequency,
/// phase of phase a in degrees (sine) and sequence.
#[derive(Clone, Copy)]
struct Part {
    amplitude: f64,
    frequency_hz: f64,
    phase_deg: f64,
    positive: bool,
}

fn positive(amplitude: f64, frequency_hz: f64, phase_deg: f64) -> Part {
    Part {
        amplitude,
        frequency_hz,
        phase_deg,
        positive: true,
    }
}

fn negative(amplitude: f64, frequency_hz: f64, phase_deg: f64) -> Part {
    Part {
        amplitude,
        frequency_hz,
        phase_deg,
        positive: false,
    }
}

/// The blocks that make the phases `<prefix>a`, `<prefix>b` and `<prefix>c`
/// of the sum of `parts`: phase k of a positive part lags phase a by
/// k 120 degrees, of a negative part it leads by that.
fn phases(prefix: &str, parts: &[Part]) -> Vec<Value> {
    let mut blocks = Vec::new();
    for (k, phase) in ["a", "b", "c"].iter().enumerate() {
        let mut inputs = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            let shift = if p.positive { -120.0 } else { 120.0 } * k as f64;
            let name = format!("{prefix}{phase}{i}");
            blocks.push(
                json!({"type": "sine_wave", "name": name, "amplitude": p.amplitude,
                "frequency_hz": p.frequency_hz, "phase_deg": p.phase_deg + shift}),
            );
            inputs.push(name);
        }
        let signs = vec![1.0; parts.len()];
        blocks.push(json!({"type": "sum", "name": format!("{prefix}{phase}"),
            "inputs": inputs, "signs": signs}));
    }
    blocks
}

/// A model of the blocks alone (a source across a resistor that they do not
/// touch) with the phases `x` of `parts`, the block `pos` at `f0` and the
/// signals `signals` recorded.
fn model(h: f64, end: f64, f0: f64, parts: &[Part], signals: &[&str]) -> Value {
    let mut controls = phases("x", parts);
    controls.push(json!({"type": "positive_sequence", "name": "pos",
        "inputs": ["xa", "xb", "xc"], "nominal_frequency_hz": f0}));
    json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": h, "end_time_s": end},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": controls,
        "outputs": signals.iter().map(|s| json!({"type": "signal", "signal": s})).collect::<Vec<_>>(),
    })
}

fn degrees(x: f64) -> f64 {
    x * 180.0 / PI
}

/// The angle in (-pi, pi] of `x`.
fn wrap(x: f64) -> f64 {
    let y = (x + PI).rem_euclid(2.0 * PI) - PI;
    if y <= -PI {
        y + 2.0 * PI
    } else {
        y
    }
}

const POS: [&str; 5] = ["pos.a", "pos.b", "pos.c", "pos.magnitude", "pos.angle"];

/// The largest |pos.a/b/c - exact| over the rows from `from` on, where the
/// exact positive sequence is that of the positive part `p`.
fn error_of_positive_part(r: &Run, p: Part, from: f64) -> f64 {
    let w = 2.0 * PI * p.frequency_hz;
    let mut worst: f64 = 0.0;
    for (name, shift) in [("pos.a", 0.0), ("pos.b", -120.0), ("pos.c", -240.0)] {
        for (t, v) in r.t.iter().zip(r.values(name)) {
            if *t >= from {
                let exact = p.amplitude * (w * t + (p.phase_deg + shift).to_radians()).sin();
                worst = worst.max((v - exact).abs());
            }
        }
    }
    worst
}

/// Only the positive sequence of a balanced and a negative input comes out:
/// 1e-9 where a quarter period is a whole number of steps (50 Hz), the
/// error of the linear interpolation (3e-5 pu) where it is not (60 Hz,
/// 50 us).
#[test]
fn a_positive_sequence_comes_out_and_a_negative_one_does_not() {
    let parts = [positive(1.0, 50.0, 25.0), negative(0.5, 50.0, -70.0)];
    let r = run(&model(1e-5, 0.06, 50.0, &parts, &POS));
    let e = error_of_positive_part(&r, parts[0], 0.005);
    assert!(e < 1e-9, "50 Hz: {e:e}");
    let m = r.values("pos.magnitude");
    let t_quarter = r.t.iter().position(|t| *t >= 0.005).unwrap();
    for v in &m[t_quarter..] {
        assert!((v - 1.0).abs() < 1e-9, "{v}");
    }

    let parts = [positive(1.0, 60.0, 25.0), negative(0.5, 60.0, -70.0)];
    let r = run(&model(5e-5, 0.06, 60.0, &parts, &POS));
    let e = error_of_positive_part(&r, parts[0], 1.0 / 240.0 + 1e-9);
    assert!(e < 4e-5 && e > 1e-6, "60 Hz, 50 us: {e:e}");
    // The error follows (omega h)^2: a quarter of it at half the step.
    let fine = run(&model(2.5e-5, 0.06, 60.0, &parts, &POS));
    let e_fine = error_of_positive_part(&fine, parts[0], 1.0 / 240.0 + 1e-9);
    assert!((3.5..4.5).contains(&(e / e_fine)), "{e:e} {e_fine:e}");
}

/// A balanced steady state is followed from the first grid point: the
/// history before t = 0 is the vector of t = 0 turned back at the nominal
/// frequency (a constant history is wrong by up to 0.29 pu and 45 degrees
/// for the first quarter period).
#[test]
fn a_balanced_steady_state_is_followed_from_the_first_grid_point() {
    let part = positive(1.0, 60.0, 40.0);
    let r = run(&model(5e-5, 0.02, 60.0, &[part], &POS));
    assert!(r.t[0] == 0.0);
    let e = error_of_positive_part(&r, part, 0.0);
    assert!(e < 2e-5, "{e:e}");
    for (t, a) in r.t.iter().zip(r.values("pos.angle")) {
        let exact = wrap(2.0 * PI * 60.0 * t + 40.0_f64.to_radians() - PI / 2.0);
        let d = wrap(a - exact).abs();
        assert!(d < 3e-5, "t = {t}: {d:e}");
    }
    // At 50 Hz and whole steps it is exact.
    let part = positive(1.0, 50.0, 40.0);
    let r = run(&model(1e-5, 0.02, 50.0, &[part], &POS));
    assert!(error_of_positive_part(&r, part, 0.0) < 1e-9);

    // In the steady state of a circuit: no departure from it (W220).
    let model = json!({
        "format": "openkeito-model", "version": "0.23",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.05, "initialization": "steady_state"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": 690.0, "frequency_hz": 60.0},
            {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": 0.69,
             "rated_frequency_hz": 60.0, "active_power_mw": 0.5, "reactive_power_mvar": 0.1}
        ],
        "controls": [
            {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "b1"}},
            {"type": "positive_sequence", "name": "pos", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 60.0}
        ],
        "outputs": [
            {"type": "signal", "signal": "v.a"}, {"type": "signal", "signal": "pos.a"},
            {"type": "signal", "signal": "pos.magnitude"}
        ]
    });
    let r = run(&model);
    assert!(!r.codes().contains(&"W220"), "{:?}", r.codes());
    let peak = 690.0 * (2.0_f64 / 3.0).sqrt();
    let (va, pa) = (r.values("v.a"), r.values("pos.a"));
    let worst = va
        .iter()
        .zip(&pa)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(worst < 2e-5 * peak, "{worst:e}");
    for m in r.values("pos.magnitude") {
        assert!((m - peak).abs() < 2e-5 * peak, "{m}");
    }
}

/// A step of the phase and magnitude of the positive sequence: for the first
/// quarter period the output is (s_new + s_old) / 2 with s_old continued,
/// then s_new.
#[test]
fn a_phase_step_gives_the_mean_of_the_old_and_the_new_for_a_quarter_period() {
    let (h, f0) = (1e-5, 50.0);
    let (old, new) = (positive(1.0, f0, 10.0), positive(0.43, f0, 10.0 - 66.0));
    let mut controls = phases("o", &[old]);
    controls.extend(phases("n", &[new]));
    controls
        .push(json!({"type": "step", "name": "u", "time_s": 0.02, "before": 0.0, "after": 1.0}));
    for p in ["a", "b", "c"] {
        controls.push(json!({"type": "expression", "name": format!("x{p}"),
            "inputs": [format!("o{p}"), format!("n{p}"), "u"],
            "expression": format!("(1 - u) * o{p} + u * n{p}")}));
    }
    controls.push(json!({"type": "positive_sequence", "name": "pos",
        "inputs": ["xa", "xb", "xc"], "nominal_frequency_hz": f0}));
    let mut m = model(h, 0.05, f0, &[old], &[]);
    m["controls"] = Value::Array(controls);
    m["outputs"] = json!(["pos.a", "pos.b", "pos.c", "u"]
        .iter()
        .map(|s| json!({"type": "signal", "signal": s}))
        .collect::<Vec<_>>());
    let r = run(&m);
    let u = r.values("u");
    let n0 = u.iter().position(|v| *v > 0.5).unwrap();
    let steps = (0.25 / f0 / h).round() as usize;
    assert_eq!(steps, 500);
    let w = 2.0 * PI * f0;
    let mut worst_blend: f64 = 0.0;
    let mut worst_new: f64 = 0.0;
    for (name, shift) in [("pos.a", 0.0), ("pos.b", -120.0), ("pos.c", -240.0)] {
        let v = r.values(name);
        for n in n0.saturating_sub(10)..v.len() {
            let t = r.t[n];
            let s_old = old.amplitude * (w * t + (old.phase_deg + shift).to_radians()).sin();
            let s_new = new.amplitude * (w * t + (new.phase_deg + shift).to_radians()).sin();
            if n < n0 {
                worst_blend = worst_blend.max((v[n] - s_old).abs());
            } else if n < n0 + steps {
                worst_blend = worst_blend.max((v[n] - 0.5 * (s_old + s_new)).abs());
            } else {
                worst_new = worst_new.max((v[n] - s_new).abs());
            }
        }
    }
    assert!(worst_blend < 1e-12, "{worst_blend:e}");
    assert!(worst_new < 1e-12, "{worst_new:e}");
}

/// Off the nominal frequency: the angle of the positive sequence is off by
/// (pi/4)(1 - f/f0), its magnitude cos of that, and a negative sequence
/// leaks with sin((pi/4)|1 - f/f0|) (+0.75 degrees and 1.31 % at 59 Hz).
#[test]
fn off_the_nominal_frequency_the_angle_and_the_leak_follow_their_formulas() {
    let f0 = 60.0;
    // A quarter period of 200 whole steps.
    let h = 1.0 / (4.0 * f0 * 200.0);
    for f in [59.0, 61.0, 57.0] {
        let eps = PI / 2.0 * (1.0 - f / f0);
        let part = positive(1.0, f, 15.0);
        let r = run(&model(h, 0.1, f0, &[part], &POS));
        let (angle, magnitude) = (r.values("pos.angle"), r.values("pos.magnitude"));
        for n in 300..r.t.len() {
            let w = 2.0 * PI * f;
            let input = wrap(w * r.t[n] + 15.0_f64.to_radians() - PI / 2.0);
            let off = wrap(angle[n] - input);
            assert!(
                ((off - eps / 2.0) / (eps / 2.0)).abs() < 1e-3,
                "{f} Hz: {} deg, expected {}",
                degrees(off),
                degrees(eps / 2.0)
            );
            assert!((magnitude[n] - (eps / 2.0).cos()).abs() < 1e-9);
        }
        if f == 59.0 {
            let input = wrap(2.0 * PI * f * r.t[400] + 15.0_f64.to_radians() - PI / 2.0);
            assert!((degrees(wrap(angle[400] - input)) - 0.75).abs() < 1e-3);
        }
        // The negative sequence of the same frequency.
        let leak = (PI / 4.0 * (1.0 - f / f0)).abs().sin();
        let part = negative(1.0, f, 15.0);
        let r = run(&model(h, 0.1, f0, &[part], &POS));
        let magnitude = r.values("pos.magnitude");
        for v in &magnitude[300..] {
            assert!(
                ((v - leak) / leak).abs() < 1e-3,
                "{f} Hz: {v} against {leak}"
            );
        }
        if f == 59.0 || f == 61.0 {
            assert!((leak - 0.0131).abs() < 1e-4, "{leak}");
        }
    }
}

/// The 5th and 7th harmonics (and the 17th and 19th) are cancelled, the 11th
/// (negative) and 13th (positive) pass with a gain of 1.
#[test]
fn the_fifth_and_seventh_harmonics_are_cancelled_and_the_eleventh_and_thirteenth_pass() {
    let f0 = 50.0;
    // (order, in the positive sequence, gain)
    for (n, positive_sequence, gain) in [
        (5.0, false, 0.0),
        (7.0, true, 0.0),
        (11.0, false, 1.0),
        (13.0, true, 1.0),
        (17.0, false, 0.0),
        (19.0, true, 0.0),
    ] {
        let part = Part {
            amplitude: 1.0,
            frequency_hz: n * f0,
            phase_deg: 33.0,
            positive: positive_sequence,
        };
        let r = run(&model(5e-6, 0.04, f0, &[part], &POS));
        let m = r.values("pos.magnitude");
        for v in &m[1100..] {
            assert!((v - gain).abs() < 1e-9, "order {n}: {v}");
        }
    }
}

/// With zero inputs the angle is exactly 0 and nothing is NaN; the angle
/// stays within [-pi, pi].
#[test]
fn zero_inputs_give_an_angle_of_zero_and_never_nan() {
    let mut m = model(1e-4, 0.01, 60.0, &[], &[]);
    m["controls"] = json!([
        {"type": "constant", "name": "z", "value": 0.0},
        {"type": "positive_sequence", "name": "pos", "inputs": ["z", "z", "z"], "nominal_frequency_hz": 60.0}
    ]);
    m["outputs"] = json!(POS
        .iter()
        .map(|s| json!({"type": "signal", "signal": s}))
        .collect::<Vec<_>>());
    let r = run(&m);
    for name in POS {
        for v in r.values(name) {
            assert!(v == 0.0, "{name}: {v}");
        }
    }
    // Negative zeros: atan2(-0, -0) is -pi, the angle must stay 0.0.
    m["controls"][0]["value"] = json!(-0.0);
    let r = run(&m);
    for name in POS {
        for v in r.values(name) {
            assert!(v == 0.0 && !v.is_nan(), "{name}: {v}");
        }
    }
    for v in r.values("pos.angle") {
        assert!(v.abs() < 1e-300, "angle {v}");
    }
    let part = positive(1.0, 60.0, 0.0);
    let r = run(&model(5e-5, 0.1, 60.0, &[part], &POS));
    for v in r.values("pos.angle") {
        assert!(v.is_finite() && (-PI..=PI).contains(&v), "{v}");
    }
}

fn codes(model: &Value) -> Vec<&'static str> {
    diagnostics(model).iter().map(|d| d.code).collect()
}

/// A loop through the block closes on its direct input: E171 unless it passes
/// a block with a state.
#[test]
fn a_loop_through_the_block_needs_a_state() {
    let looped = |through: Value| {
        let mut m = model(5e-5, 0.01, 60.0, &[positive(1.0, 60.0, 0.0)], &[]);
        let mut controls = phases("x", &[positive(1.0, 60.0, 0.0)]);
        for p in ["a", "b", "c"] {
            // The input of the block is the source plus a part of its output.
            controls.push(json!({"type": "sum", "name": format!("y{p}"),
                "inputs": [format!("x{p}"), format!("f{p}")], "signs": [1.0, 1.0]}));
            let mut feedback = through.clone();
            feedback["name"] = json!(format!("f{p}"));
            feedback["input"] = json!(format!("g{p}"));
            controls.push(json!({"type": "gain", "name": format!("g{p}"), "input": format!("pos.{p}"), "gain": 0.05}));
            controls.push(feedback);
        }
        controls.push(json!({"type": "positive_sequence", "name": "pos",
            "inputs": ["ya", "yb", "yc"], "nominal_frequency_hz": 60.0}));
        m["controls"] = Value::Array(controls);
        m
    };
    // Through a gain: the loop is direct.
    let direct = looped(json!({"type": "gain", "gain": 1.0}));
    assert_eq!(codes(&direct), ["E171"]);
    // Through a lag: its state carries the loop.
    let lagged = looped(json!({"type": "lag", "time_constant_s": 1e-3}));
    assert!(codes(&lagged).is_empty(), "{:?}", codes(&lagged));
    run(&lagged);
}
