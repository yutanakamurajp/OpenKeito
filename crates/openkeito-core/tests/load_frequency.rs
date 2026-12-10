//! The dependence of a voltage-dependent load on the frequency (format 0.19)
//! and the block frequency_meter: the powers at a frequency off the rated
//! one, the measured frequency against the one given, through harmonics, a
//! negative sequence and faults, an island whose frequency the load
//! supports, and the block against the measurement in the load.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, Run};
use serde_json::{json, Value};

const V0: f64 = 6600.0;
const F0: f64 = 50.0;
const H: f64 = 5e-5;

fn column(r: &Run, name: &str) -> Vec<f64> {
    let k = r.col(name);
    r.rows.iter().map(|row| row[k]).collect()
}

/// Peak phase voltage at V0.
fn peak() -> f64 {
    V0 * (2.0_f64 / 3.0).sqrt()
}

/// A piecewise constant signal `name`: `before` until `t1`, `during` until
/// `t2`, then `before` again.
fn pulse(name: &str, before: f64, during: f64, t1: f64, t2: f64) -> Vec<Value> {
    vec![
        json!({"type": "step", "name": format!("{name}_on"), "time_s": t1, "before": before, "after": during}),
        json!({"type": "step", "name": format!("{name}_off"), "time_s": t2, "before": 0.0, "after": before - during}),
        json!({"type": "sum", "name": name, "inputs": [format!("{name}_on"), format!("{name}_off")], "signs": [1.0, 1.0]}),
    ]
}

/// A sequence or a harmonic of the ideal sources: the phases
/// `amplitude` cos(k theta + offset) for phase a, with b and c 120 degrees
/// behind (k > 0) or ahead (k < 0) of it at the angle k theta.
fn component(name: &str, amplitude: &str, k: f64, offset: &str) -> Vec<Value> {
    vec![
        json!({"type": "gain", "name": format!("{name}_k"), "input": "theta", "gain": k}),
        json!({"type": "sum", "name": format!("{name}_angle"), "inputs": [format!("{name}_k"), offset], "signs": [1.0, 1.0]}),
        json!({"type": "constant", "name": format!("{name}_q"), "value": 0.0}),
        json!({"type": "dq0_to_abc", "name": name, "d": amplitude, "q": format!("{name}_q"), "angle": format!("{name}_angle")}),
    ]
}

/// Ideal sources on bus "b" (per unit of `peak()`): the angle theta of the
/// frequency 50 Hz + `deviation` (a signal in Hz), and the components
/// [(name, amplitude signal, k, offset signal)].
fn sources(deviation: &str, parts: &[(&str, &str, f64, &str)]) -> (Vec<Value>, Vec<Value>) {
    let mut controls = vec![
        json!({"type": "constant", "name": "f_rated", "value": F0}),
        json!({"type": "sum", "name": "f_source", "inputs": ["f_rated", deviation], "signs": [1.0, 1.0]}),
        json!({"type": "gain", "name": "w_source", "input": "f_source", "gain": 2.0 * PI}),
        json!({"type": "integrator", "name": "theta", "input": "w_source"}),
        json!({"type": "constant", "name": "zero", "value": 0.0}),
    ];
    for (name, amplitude, k, offset) in parts {
        controls.extend(component(name, amplitude, *k, offset));
    }
    let mut components = Vec::new();
    for p in ["a", "b", "c"] {
        let inputs: Vec<String> = parts.iter().map(|(n, ..)| format!("{n}.{p}")).collect();
        let signs = vec![1.0; inputs.len()];
        controls.push(
            json!({"type": "sum", "name": format!("u_{p}"), "inputs": inputs, "signs": signs}),
        );
        controls.push(json!({"type": "gain", "name": format!("v_{p}"), "input": format!("u_{p}"), "gain": peak()}));
        components.push(
            json!({"type": "controlled_voltage_source", "name": format!("E{p}"),
            "nodes": [format!("b.{p}"), "gnd"], "signal": format!("v_{p}")}),
        );
    }
    (components, controls)
}

/// The model of ideal sources that start in the steady state of their
/// positive sequence at 1 per unit and 50 Hz: their phasors are those of the
/// signals one time step late (the sources follow them so), and a source of
/// 50 Hz apart from the circuit gives the frequency of the steady state.
fn from_steady(mut m: Value) -> Value {
    m["simulation"]["initialization"] = json!("steady_state");
    let components = m["components"].as_array_mut().expect("components");
    for c in components.iter_mut() {
        let shift = match c["name"].as_str() {
            Some("Ea") => 0.0,
            Some("Eb") => -120.0,
            Some("Ec") => 120.0,
            _ => continue,
        };
        c["steady_state"] = json!({"voltage_rms_v": V0 / 3.0_f64.sqrt(),
            "angle_deg": shift - 360.0 * F0 * H});
    }
    components.push(
        json!({"type": "voltage_source", "name": "E0", "nodes": ["x0", "gnd"],
        "waveform": {"type": "sine", "amplitude": 1.0, "frequency_hz": F0}}),
    );
    components.push(
        json!({"type": "resistor", "name": "R0", "nodes": ["x0", "gnd"], "resistance_ohm": 1.0}),
    );
    m
}

/// A constant-power load "LD" on bus "b" with Kpf 2.0 and Kqf -1.0 (per
/// unit: 0.04 and -0.02 per Hz at 50 Hz) and the fields of `extra` in its
/// frequency_dependence.
fn load(p_mw: f64, q_mvar: f64, extra: Value) -> Value {
    let mut fd = json!({"active_per_pu_frequency": 2.0, "reactive_per_pu_frequency": -1.0});
    for (k, v) in extra.as_object().expect("an object") {
        fd[k] = v.clone();
    }
    json!({"type": "voltage_dependent_load", "name": "LD", "bus": "b",
        "rated_voltage_kv": V0 / 1e3, "rated_frequency_hz": F0, "active_power_mw": p_mw,
        "reactive_power_mvar": q_mvar,
        "voltage_dependence": {"type": "exponential", "active_exponent": 0.0, "reactive_exponent": 0.0},
        "frequency_dependence": fd})
}

fn signal_of(name: &str, component: &str, signal: &str) -> Value {
    json!({"type": "measurement", "name": name,
        "quantity": {"type": "component_signal", "component": component, "signal": signal}})
}

fn model(method: &str, end: f64, components: Vec<Value>, mut controls: Vec<Value>) -> Value {
    controls.push(signal_of("f_ld", "LD", "frequency_hz"));
    json!({"format": "openkeito-model", "version": "0.19",
        "simulation": {"time_step_s": H, "end_time_s": end, "method": method},
        "components": components, "controls": controls})
}

/// P and Q of the load over the period that ends at row `end`.
fn powers(r: &Run, end: usize) -> (f64, f64) {
    let n = (1.0 / (F0 * r.h)).round() as usize;
    let v: Vec<Vec<f64>> = ["a", "b", "c"]
        .iter()
        .map(|p| column(r, &format!("V(b.{p})")))
        .collect();
    let i: Vec<Vec<f64>> = ["a", "b", "c"]
        .iter()
        .map(|p| column(r, &format!("I(LD.{p})")))
        .collect();
    let (mut p, mut q) = (0.0, 0.0);
    for k in end + 1 - n..=end {
        p += (0..3).map(|m| v[m][k] * i[m][k]).sum::<f64>();
        q += ((v[1][k] - v[2][k]) * i[0][k]
            + (v[2][k] - v[0][k]) * i[1][k]
            + (v[0][k] - v[1][k]) * i[2][k])
            / 3.0_f64.sqrt();
    }
    (p / n as f64, q / n as f64)
}

#[test]
fn off_the_rated_frequency_the_powers_follow_the_coefficients() {
    // 76-2: the frequency of the sources moves from 50 to 50.5 Hz (0.1 to
    // 0.6 s); from 0.5 s after it P = P0 (1 + 2.0 x 0.01) and Q = Q0 (1 - 1.0
    // x 0.01). The sources follow their signals along straight lines between
    // the grid points, whose slope is that of the middle of the step: the
    // current of a capacitance would lead by w h / 2 too little, and P take
    // 0.4 % of Q. A capacitive load is taken on a sine below.
    for method in ["2s-dirk", "trapezoidal"] {
        let q0 = 0.5;
        let (mut components, mut controls) = sources("df", &[("pos", "one", 1.0, "zero")]);
        controls.push(json!({"type": "constant", "name": "one", "value": 1.0}));
        controls.push(
            json!({"type": "ramp", "name": "df_ramp", "start_time_s": 0.1, "slope_per_s": 1.0}),
        );
        controls.push(json!({"type": "limiter", "name": "df", "input": "df_ramp", "minimum": 0.0, "maximum": 0.5}));
        components.push(load(1.0, q0, json!({})));
        let r = run_model(&from_steady(model(method, 1.2, components, controls)));
        let (p, q) = powers(&r, r.rows.len() - 1);
        let (ep, eq) = ((p / 1.02e6 - 1.0).abs(), (q / (0.99e6 * q0) - 1.0).abs());
        println!("{method} Q0 {q0}: P {p:.3} W, Q {q:.3} var, errors {ep:.2e} {eq:.2e}");
        assert!(ep < 1e-3 && eq < 1e-3, "{method} {q0}: {ep} {eq}");
        let f = column(&r, "S(f_ld)");
        assert!(
            (f.last().unwrap() - 50.5).abs() < 1e-9,
            "{}",
            f.last().unwrap()
        );
    }
}

#[test]
fn a_source_off_the_rated_frequency_gives_the_powers_from_the_steady_state_on() {
    // 76-2: a source of 50.5 Hz; the load starts in the steady state at that
    // frequency, inductive and capacitive. (Behind 1e-7 H in place of 1e-4 H
    // the capacitance and the source ring above the frequency of the grid
    // points, and the rows give 2.3e-3 less P, without a frequency
    // dependence and at 50 Hz alike.)
    for method in ["2s-dirk", "trapezoidal"] {
        for q0 in [0.5, -0.5] {
            let components = vec![
                json!({"type": "three_phase_source", "name": "G1", "bus": "b", "line_voltage_rms_v": V0,
                    "frequency_hz": F0 + 0.5, "impedance": {"type": "sequence", "r1_ohm": 0.01,
                    "l1_h": 1e-4, "r0_ohm": 0.01, "l0_h": 1e-4}}),
                load(1.0, q0, json!({})),
            ];
            let mut m = model(method, 0.2, components, Vec::new());
            m["simulation"]["initialization"] = json!("steady_state");
            let r = run_model(&m);
            let n = (1.0 / (F0 * H)) as usize;
            let f = column(&r, "S(f_ld)");
            for end in [n, r.rows.len() - 1] {
                let (p, q) = powers(&r, end);
                let (ep, eq) = ((p / 1.02e6 - 1.0).abs(), (q / (0.99e6 * q0) - 1.0).abs());
                println!(
                    "{method} Q0 {q0}, 50.5 Hz to {:.2} s: P {p:.3} W, Q {q:.3} var, errors \
                     {ep:.2e} {eq:.2e}, f {:.9} Hz",
                    r.t[end], f[end]
                );
                assert!(ep < 1e-3 && eq < 1e-3, "{method} {q0}: {ep} {eq}");
            }
            let off = f.iter().fold(0.0_f64, |m, f| m.max((f - 50.5).abs()));
            println!("{method} Q0 {q0}: the measured frequency within {off:.1e} Hz of 50.5 Hz");
            assert!(off < 1e-6, "{off}");
            assert!(!r.stats.warnings.iter().any(|w| w.code == "W220"));
        }
    }
}

#[test]
fn without_coefficients_and_at_the_rated_frequency_the_bits_are_those_of_the_load_without_the_field(
) {
    // 76-1: factors of exactly 1 change no value: the same bits as a load
    // without frequency_dependence, through a fault.
    let run = |fd: Option<Value>| {
        let mut l = load(1.0, 0.5, json!({}));
        match fd {
            Some(fd) => l["frequency_dependence"] = fd,
            None => {
                l.as_object_mut().unwrap().remove("frequency_dependence");
            }
        }
        let components = vec![
            json!({"type": "three_phase_source", "name": "G1", "bus": "s", "line_voltage_rms_v": V0,
                "frequency_hz": F0, "impedance": {"type": "sequence", "r1_ohm": 0.4, "l1_h": 0.01,
                "r0_ohm": 0.4, "l0_h": 0.01}}),
            json!({"type": "coupled_rl", "name": "Z1", "buses": ["s", "b"],
                "impedance": {"type": "sequence", "r1_ohm": 0.1, "l1_h": 0.003, "r0_ohm": 0.3, "l0_h": 0.009}}),
            l,
            json!({"type": "fault", "name": "F1", "bus": "b", "phases": ["b", "c"], "ground": false,
                "fault_resistance_ohm": 0.5, "start_time_s": 0.05, "clear_time_s": 0.1}),
        ];
        let controls = vec![json!({"type": "constant", "name": "f_set", "value": F0})];
        let m = json!({"format": "openkeito-model", "version": "0.19",
            "simulation": {"time_step_s": H, "end_time_s": 0.2, "initialization": "steady_state"},
            "components": components, "controls": controls});
        run_model(&m).rows
    };
    let plain = run(None);
    let with = run(Some(
        json!({"active_per_pu_frequency": 0.0, "reactive_per_pu_frequency": 0.0,
        "frequency_signal": "f_set"}),
    ));
    assert_eq!(plain.len(), with.len());
    for (a, b) in plain.iter().zip(&with) {
        for (x, y) in a.iter().zip(b) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
    }
}

/// The measured frequency of a load fed by ideal sources with the
/// components `parts` and the deviation of the source signal "df"
/// (`controls` give it and what the parts read).
fn measured(parts: &[(&str, &str, f64, &str)], controls: Vec<Value>, end: f64) -> (Run, Vec<f64>) {
    let (mut components, mut c) = sources("df", parts);
    c.extend(controls);
    components.push(load(1e-3, 0.0, json!({})));
    let r = run_model(&model("2s-dirk", end, components, c));
    let f = column(&r, "S(f_ld)");
    (r, f)
}

/// The same from the steady state.
fn measured_from_steady(
    parts: &[(&str, &str, f64, &str)],
    controls: Vec<Value>,
    end: f64,
) -> (Run, Vec<f64>) {
    let (mut components, mut c) = sources("df", parts);
    c.extend(controls);
    components.push(load(1e-3, 0.0, json!({})));
    let r = run_model(&from_steady(model("2s-dirk", end, components, c)));
    let f = column(&r, "S(f_ld)");
    (r, f)
}

fn constant(name: &str, value: f64) -> Value {
    json!({"type": "constant", "name": name, "value": value})
}

#[test]
fn the_measured_frequency_follows_a_ramp_twenty_milliseconds_late() {
    // 76-3: a ramp of 1 Hz/s from 0.1 to 0.6 s. The measured frequency is
    // the mean over the last period of the angle of the mean over the
    // period before: half a period and half a period late; the source
    // follows its signal one step late, and the signal of the load is what
    // it measured at the grid point before.
    let (r, f) = measured_from_steady(
        &[("pos", "one", 1.0, "zero")],
        vec![
            constant("one", 1.0),
            json!({"type": "ramp", "name": "df_ramp", "start_time_s": 0.1, "slope_per_s": 1.0}),
            json!({"type": "limiter", "name": "df", "input": "df_ramp", "minimum": 0.0, "maximum": 0.5}),
        ],
        0.8,
    );
    let given = |t: f64| F0 + (t - 0.1).clamp(0.0, 0.5);
    let mut worst = 0.0_f64;
    for (k, &t) in r.t.iter().enumerate() {
        // Away from the corners of the ramp, which the mean rounds.
        if (0.15..0.6).contains(&t) || t > 0.65 || t < 0.1 {
            worst = worst.max((f[k] - given(t - 0.02 - 2.0 * H)).abs());
        }
    }
    println!("ramp of 1 Hz/s: largest error {worst:.2e} Hz behind 20 ms");
    assert!(worst < 1e-3, "{worst}");
}

#[test]
fn harmonics_and_a_negative_sequence_leave_no_error_at_the_rated_frequency_only() {
    // 76-3: 5 % of the 5th, 3 % of the 7th harmonic and 30 % of a negative
    // sequence, at 50 and at 49.5 Hz (from the start: the first periods
    // after t = 0 are left out).
    let case = |df: f64, harmonics: bool, negative: bool| {
        let mut parts = vec![("pos", "one", 1.0, "zero")];
        let mut c = vec![
            constant("one", 1.0),
            constant("df", df),
            constant("h5", if harmonics { 0.05 } else { 0.0 }),
            constant("h7", if harmonics { 0.03 } else { 0.0 }),
            constant("neg", if negative { 0.3 } else { 0.0 }),
            constant("neg_offset", 0.3),
        ];
        parts.push(("fifth", "h5", -5.0, "zero"));
        parts.push(("seventh", "h7", 7.0, "zero"));
        parts.push(("negative", "neg", -1.0, "neg_offset"));
        c.push(constant("unused", 0.0));
        let (r, f) = measured(&parts, c, 0.3);
        let mut worst = 0.0_f64;
        for (k, &t) in r.t.iter().enumerate() {
            if t > 0.06 {
                worst = worst.max((f[k] - (F0 + df)).abs());
            }
        }
        worst
    };
    let at_50 = [case(0.0, true, false), case(0.0, false, true)];
    let at_49_5 = [case(-0.5, true, false), case(-0.5, false, true)];
    println!(
        "harmonics, negative sequence: {:.1e}, {:.1e} Hz at 50 Hz; {:.1e}, {:.1e} Hz at 49.5 Hz",
        at_50[0], at_50[1], at_49_5[0], at_49_5[1]
    );
    assert!(at_50[0] < 1e-10 && at_50[1] < 1e-10, "{at_50:?}");
    assert!(at_49_5[0] < 5e-4 && at_49_5[1] < 3e-3, "{at_49_5:?}");
}

#[test]
fn through_faults_the_deviation_stays_within_its_bounds_and_returns() {
    // 76-5: for 100 ms from 0.1 s the voltages of the bus have the positive
    // and negative sequences of a fault (per unit, the angle of the positive
    // one jumps by `jump` degrees): 0 V; 0.3 pu at -30 degrees; a fault of
    // one line to ground; of two lines, V+ = V- = 0.5 and V+ 0.45, V- 0.55.
    let cases = [
        ("three phases, 0 V", 0.0, 0.0, 0.0_f64, false),
        ("three phases, 0.3 pu, -30 degrees", 0.3, 0.0, -30.0, false),
        ("one line to ground", 0.67, 0.33, 0.0, false),
        ("two lines, V+ = V- = 0.5", 0.5, 0.5, 0.0, true),
        ("two lines, V+ 0.45, V- 0.55", 0.45, 0.55, 0.0, true),
    ];
    let (t1, t2, end) = (0.1, 0.2, 0.4);
    for (name, positive, negative, jump, two_lines) in cases {
        let mut c = vec![constant("df", 0.0)];
        c.extend(pulse("pos_amp", 1.0, positive, t1, t2));
        c.extend(pulse("pos_offset", 0.0, jump.to_radians(), t1, t2));
        c.extend(pulse("neg_amp", 0.0, negative, t1, t2));
        let parts = [
            ("pos", "pos_amp", 1.0, "pos_offset"),
            // The negative sequence of a fault between b and c, or of b and c
            // to ground, has the angle of the positive one at phase a.
            ("neg", "neg_amp", -1.0, "pos_offset"),
        ];
        let (mut components, mut controls) = sources("df", &parts);
        controls.extend(c);
        components.push(load(1.0, 0.5, json!({})));
        let r = run_model(&from_steady(model("2s-dirk", end, components, controls)));
        let f = column(&r, "S(f_ld)");
        let deviation: Vec<f64> = f.iter().map(|f| f - F0).collect();
        let largest = deviation.iter().fold(0.0_f64, |a, d| a.max(d.abs()));
        let lowest_factor = deviation
            .iter()
            .fold(f64::INFINITY, |a, d| a.min(1.0 + 0.04 * d));
        let after =
            r.t.iter()
                .zip(&deviation)
                .filter(|(t, _)| **t >= t2 + 0.05)
                .fold(0.0_f64, |a, (_, d)| a.max(d.abs()));
        let back =
            r.t.iter()
                .zip(&deviation)
                .filter(|(t, d)| **t > t2 && d.abs() > 0.01)
                .map(|(t, _)| t - t2)
                .fold(0.0_f64, f64::max);
        println!(
            "{name}: largest {largest:.3} Hz, 1 + Kpf df >= {lowest_factor:.3}, within 0.01 Hz \
             {back:.4} s after the clearing"
        );
        assert!(deviation.iter().all(|d| d.is_finite()));
        assert!(largest <= 5.0 + 1e-12, "{name}: {largest}");
        if two_lines {
            assert!(largest <= 3.0, "{name}: {largest}");
        }
        if two_lines {
            assert!(lowest_factor >= 0.85, "{name}: {lowest_factor}");
        }
        // f / f0 of the reactive power stays within 0.9 to 1.1.
        assert!(f.iter().all(|f| (0.9..=1.1).contains(&(f / F0))));
        assert!(after <= 0.01, "{name}: {after}");
        for p in ["a", "b", "c"] {
            assert!(column(&r, &format!("I(LD.{p})"))
                .iter()
                .all(|i| i.is_finite()));
        }
    }
}

/// A source behind an impedance, the load "LD" that measures, the load "LD2"
/// that takes the frequency of the block "fm", and a fault between two
/// lines.
fn measured_and_block(method: &str, initialization: &str) -> Value {
    let mut ld2 = load(1.0, 0.5, json!({"frequency_signal": "fm"}));
    ld2["name"] = json!("LD2");
    let components = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "s", "line_voltage_rms_v": V0,
            "frequency_hz": F0, "impedance": {"type": "sequence", "r1_ohm": 0.4, "l1_h": 0.01,
            "r0_ohm": 0.4, "l0_h": 0.01}}),
        json!({"type": "coupled_rl", "name": "Z1", "buses": ["s", "b"],
            "impedance": {"type": "sequence", "r1_ohm": 0.1, "l1_h": 0.003, "r0_ohm": 0.3, "l0_h": 0.009}}),
        load(1.0, 0.5, json!({})),
        ld2,
        json!({"type": "fault", "name": "F1", "bus": "b", "phases": ["b", "c"], "ground": false,
            "fault_resistance_ohm": 0.2, "start_time_s": 0.05, "clear_time_s": 0.15}),
    ];
    let controls = vec![
        json!({"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "b"}}),
        json!({"type": "frequency_meter", "name": "fm", "inputs": ["v.a", "v.b", "v.c"],
            "rated_frequency_hz": F0, "rated_amplitude": peak()}),
        signal_of("f_ld", "LD", "frequency_hz"),
        signal_of("f_ld2", "LD2", "frequency_hz"),
    ];
    json!({"format": "openkeito-model", "version": "0.19",
        "simulation": {"time_step_s": H, "end_time_s": 0.3, "method": method,
            "initialization": initialization},
        "components": components, "controls": controls})
}

#[test]
fn the_block_measures_what_the_load_measures() {
    // 76-6: the block on the voltages of the bus gives the frequency that
    // the load measures at the same grid point (its signal is the value it
    // takes at the next one), and a load that takes the block as its signal
    // the same currents. From rest the two start alike; from the steady state
    // the load knows the past of its voltages and the block takes them as
    // balanced, which differs for two periods.
    for method in ["2s-dirk", "trapezoidal"] {
        for (initialization, from) in [("none", 0.0), ("steady_state", 0.041)] {
            let r = run_model(&measured_and_block(method, initialization));
            let (block, own, taken) = (
                column(&r, "S(fm)"),
                column(&r, "S(f_ld)"),
                column(&r, "S(f_ld2)"),
            );
            let rows: Vec<usize> = (1..r.rows.len()).filter(|&k| r.t[k] >= from).collect();
            let largest =
                |d: &dyn Fn(usize) -> f64| rows.iter().fold(0.0_f64, |m, &k| m.max(d(k).abs()));
            let swing = largest(&|k| own[k] - F0);
            let d_block = largest(&|k| block[k - 1] - own[k]);
            let d_taken = largest(&|k| taken[k] - own[k]);
            let mut d_current = 0.0_f64;
            let mut size = 0.0_f64;
            for p in ["a", "b", "c"] {
                let (i1, i2) = (
                    column(&r, &format!("I(LD.{p})")),
                    column(&r, &format!("I(LD2.{p})")),
                );
                d_current = d_current.max(largest(&|k| i1[k] - i2[k]));
                size = i1.iter().fold(size, |m, i| m.max(i.abs()));
            }
            let start = (0..r.rows.len()).fold(0.0_f64, |m, k| m.max((taken[k] - own[k]).abs()));
            println!(
                "{method}, {initialization}: the frequency swings by {swing:.3} Hz; block - load \
                 {d_block:.1e} Hz, the two loads {d_taken:.1e} Hz and {:.1e} of the largest \
                 current (before {from} s {start:.1e} Hz)",
                d_current / size
            );
            assert!(swing > 0.5, "{swing}");
            assert!(d_block < 1e-12 && d_taken < 1e-12, "{d_block} {d_taken}");
            assert!(d_current < 1e-12 * size, "{d_current} {size}");
            assert!(start < 1e-6, "{start}");
        }
    }
}

#[test]
fn a_frequency_signal_sets_the_powers() {
    // 76-6: the frequency of the sources as the signal, in place of the
    // measured one, from 50 to 50.5 Hz as in 76-2.
    let (mut components, mut controls) = sources("df", &[("pos", "one", 1.0, "zero")]);
    controls.push(constant("one", 1.0));
    controls
        .push(json!({"type": "ramp", "name": "df_ramp", "start_time_s": 0.1, "slope_per_s": 1.0}));
    controls.push(json!({"type": "limiter", "name": "df", "input": "df_ramp", "minimum": 0.0, "maximum": 0.5}));
    components.push(load(1.0, 0.5, json!({"frequency_signal": "f_source"})));
    let r = run_model(&from_steady(model("2s-dirk", 1.2, components, controls)));
    let (p, q) = powers(&r, r.rows.len() - 1);
    let (ep, eq) = ((p / 1.02e6 - 1.0).abs(), (q / 0.495e6 - 1.0).abs());
    println!("signal of the frequency: P {p:.3} W, Q {q:.3} var, errors {ep:.2e} {eq:.2e}");
    assert!(ep < 1e-3 && eq < 1e-3, "{ep} {eq}");
    assert_eq!(*column(&r, "S(f_ld)").last().unwrap(), 50.5);
}

/// A machine of 555 MVA with a governor of 5 % droop (a lag of 0.5 s) and a
/// regulator of its voltage alone on 300 MW of constant power behind a
/// transformer, without losses; the load steps to 355.5 MW at 0.5 s. The
/// speed and its lowest value, for Kpf `kpf`.
fn island(kpf: f64, end: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut l = load(
        0.0,
        0.0,
        json!({"active_per_pu_frequency": kpf, "reactive_per_pu_frequency": 0.0}),
    );
    l["active_power_mw"] = json!("p");
    l["reactive_power_mvar"] = json!(50.0);
    l["operating_point"] = json!({"active_power_mw": 300.0});
    l["rated_voltage_kv"] = json!(24.0);
    l["rated_frequency_hz"] = json!(60.0);
    let x_h = 0.2 * 24.0_f64.powi(2) / 555.0 / (2.0 * PI * 60.0);
    let transformer = json!({"type": "coupled_rl", "name": "XT", "buses": ["g", "b"],
        "impedance": {"type": "sequence", "r1_ohm": 1e-6, "l1_h": x_h, "r0_ohm": 1e-6, "l0_h": x_h}});
    let machine = json!({"type": "synchronous_machine", "name": "G1", "bus": "g",
        "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
        "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.30, "xq_transient_pu": 0.65,
        "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.0,
        "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
        "tq0_subtransient_s": 0.07, "inertia_h_s": 3.5, "mechanical_torque_signal": "tm",
        "field_voltage_signal": "efd",
        "operating_point": {"active_power_mw": 300.0, "reactive_power_mvar": 80.0}});
    let signal = |name: &str, signal: &str| signal_of(name, "G1", signal);
    let m = json!({"format": "openkeito-model", "version": "0.19",
    "simulation": {"time_step_s": 1e-4, "end_time_s": end, "initialization": "steady_state"},
    "components": [machine, transformer, l],
    "controls": [
        signal("speed", "speed_pu"),
        signal("vt", "terminal_voltage_pu"),
        signal("tm0", "initial_mechanical_torque_pu"),
        signal("efd0", "initial_field_voltage_pu"),
        signal_of("f_ld", "LD", "frequency_hz"),
        json!({"type": "step", "name": "p", "time_s": 0.5, "before": 300.0, "after": 355.5}),
        json!({"type": "initial_value", "name": "vref", "input": "vt"}),
        json!({"type": "sum", "name": "ve", "inputs": ["vref", "vt"], "signs": [1.0, -1.0]}),
        json!({"type": "gain", "name": "regulator", "input": "ve", "gain": 100.0}),
        json!({"type": "sum", "name": "efd", "inputs": ["efd0", "regulator"], "signs": [1.0, 1.0]}),
        json!({"type": "initial_value", "name": "pref", "input": "tm0"}),
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "sum", "name": "e", "inputs": ["one", "speed"], "signs": [1.0, -1.0]}),
        json!({"type": "gain", "name": "droop", "input": "e", "gain": 20.0}),
        json!({"type": "sum", "name": "command", "inputs": ["pref", "droop"], "signs": [1.0, 1.0]}),
        json!({"type": "lag", "name": "tm", "input": "command", "gain": 1.0, "time_constant_s": 0.5}),
    ]});
    let r = run_model(&m);
    (
        column(&r, "S(speed)"),
        column(&r, "S(f_ld)"),
        column(&r, "S(tm0)"),
    )
}

#[test]
fn the_load_supports_the_frequency_of_an_island() {
    // 76-4: in the steady state after the step the torque of the governor
    // T0 - 20 x times the speed 1 + x is the power of the load (no losses),
    // P1 (1 + Kpf x) / S: -20 x^2 + (T0 - 20 - a Kpf) x + T0 - a = 0 with
    // a = P1 / S. The lowest frequency is higher than without Kpf.
    let (s, p0, p1) = (555.0, 300.0, 355.5);
    let mut lowest = Vec::new();
    for kpf in [0.0, 2.0] {
        let (speed, f_load, tm0) = island(kpf, 10.0);
        let t0 = tm0[0];
        assert!((t0 - p0 / s).abs() < 1e-6, "{t0}");
        let a = p1 / s;
        let (qa, qb, qc) = (-20.0, t0 - 20.0 - a * kpf, t0 - a);
        let x = (-qb - (qb * qb - 4.0 * qa * qc).sqrt()) / (2.0 * qa);
        let last = *speed.last().unwrap() - 1.0;
        let measured = *f_load.last().unwrap() / 60.0 - 1.0;
        let low = 60.0 * (1.0 - speed.iter().fold(1.0_f64, |a, s| a.min(*s)));
        println!(
            "Kpf {kpf}: deviation {:.5} Hz (closed form {:.5} Hz, error {:.1e}), measured by the \
             load {:.5} Hz, lowest {low:.4} Hz below 60",
            60.0 * last,
            60.0 * x,
            (last / x - 1.0).abs(),
            60.0 * measured
        );
        assert!((last / x - 1.0).abs() < 1e-3, "{last} {x}");
        assert!((measured / x - 1.0).abs() < 1e-3, "{measured} {x}");
        lowest.push(low);
    }
    assert!(lowest[1] < lowest[0], "{lowest:?}");
}

#[test]
fn the_example_shows_the_shallower_fall_of_the_load_that_follows_the_frequency() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/load_frequency.json"
    );
    let text = std::fs::read_to_string(path).expect("the example");
    let r = run_model(&serde_json::from_str(&text).expect("JSON"));
    let lowest =
        |name: &str| 60.0 * (1.0 - column(&r, name).iter().fold(1.0_f64, |a, s| a.min(*s)));
    let (one, two) = (lowest("S(G1_speed)"), lowest("S(G2_speed)"));
    println!("lowest frequency: {one:.4} Hz below 60 without Kpf, {two:.4} Hz with it");
    assert!(
        (one - 0.802).abs() < 5e-4 && (two - 0.699).abs() < 5e-4,
        "{one} {two}"
    );
    let k = column(&r, "S(G2_speed)")
        .iter()
        .enumerate()
        .fold(
            (0, f64::INFINITY),
            |m, (k, s)| if *s < m.1 { (k, *s) } else { m },
        )
        .0;
    let p = column(&r, "S(LD2_p)")[k];
    assert!((p - 347.3).abs() < 0.05, "{p}");
    assert_eq!(
        r.stats.load_frequency_limits,
        [("LD1".to_string(), 0), ("LD2".to_string(), 0)]
    );
}

#[test]
fn the_coefficients_and_the_measurement_are_checked() {
    let codes = |fd: Value, version: &str| {
        let (mut components, mut controls) = sources("df", &[("pos", "one", 1.0, "zero")]);
        controls.push(constant("one", 1.0));
        controls.push(constant("df", 0.0));
        let mut l = load(1.0, 0.5, json!({}));
        l["frequency_dependence"] = fd;
        components.push(l);
        let mut m = model("2s-dirk", 0.1, components, controls);
        m["version"] = json!(version);
        let d = diagnostics(&m);
        let mut v: Vec<(String, String)> = d
            .iter()
            .filter(|d| d.severity == openkeito_model::Severity::Error)
            .map(|d| (d.code.to_string(), d.path.clone()))
            .collect();
        v.sort();
        v
    };
    assert!(codes(json!({"active_per_pu_frequency": 9.9}), "0.19").is_empty());
    let e = codes(json!({"active_per_pu_frequency": 10.0}), "0.19");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].0, "E130");
    assert!(e[0]
        .1
        .ends_with("frequency_dependence.active_per_pu_frequency"));
    // A smaller largest deviation allows a larger coefficient.
    assert!(codes(
        json!({"reactive_per_pu_frequency": -15.0, "maximum_deviation_hz": 2.5}),
        "0.19"
    )
    .is_empty());
    for (fd, field) in [
        (json!({"time_constant_s": -0.1}), "time_constant_s"),
        (json!({"maximum_deviation_hz": 0.0}), "maximum_deviation_hz"),
        (
            json!({"maximum_deviation_hz": 50.0}),
            "maximum_deviation_hz",
        ),
    ] {
        let e = codes(fd, "0.19");
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].1.ends_with(field), "{e:?}");
    }
    let e = codes(json!({"frequency_signal": "nowhere"}), "0.19");
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].1.ends_with("frequency_dependence.frequency_signal"),
        "{e:?}"
    );
    let e = codes(json!({}), "0.18");
    assert_eq!(e[0].0, "E102", "{e:?}");
}

#[test]
fn the_block_is_checked() {
    let codes = |block: Value| {
        let (components, mut controls) = sources("df", &[("pos", "one", 1.0, "zero")]);
        controls.push(constant("one", 1.0));
        controls.push(constant("df", 0.0));
        controls.push(block);
        let m = json!({"format": "openkeito-model", "version": "0.19",
            "simulation": {"time_step_s": H, "end_time_s": 0.1},
            "components": components, "controls": controls});
        diagnostics(&m)
            .iter()
            .filter(|d| d.severity == openkeito_model::Severity::Error)
            .map(|d| d.path.clone())
            .collect::<Vec<_>>()
    };
    let block = |extra: Value| {
        let mut b = json!({"type": "frequency_meter", "name": "fm", "inputs": ["v_a", "v_b", "v_c"],
            "rated_frequency_hz": F0, "rated_amplitude": peak()});
        for (k, v) in extra.as_object().unwrap() {
            b[k] = v.clone();
        }
        b
    };
    assert!(codes(block(json!({}))).is_empty());
    for (extra, field) in [
        (json!({"rated_frequency_hz": 0.0}), "rated_frequency_hz"),
        // A period of fewer than 20 steps.
        (json!({"rated_frequency_hz": 1001.0}), "rated_frequency_hz"),
        (json!({"rated_amplitude": -1.0}), "rated_amplitude"),
        (json!({"time_constant_s": -1.0}), "time_constant_s"),
        (
            json!({"maximum_deviation_hz": 60.0}),
            "maximum_deviation_hz",
        ),
    ] {
        let e = codes(block(extra));
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].ends_with(field), "{e:?}");
    }
}
