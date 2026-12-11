//! The load whose powers depend on its voltage: against the constant
//! impedance load it becomes with the exponents 2, the closed form of the
//! voltage behind an impedance, its characteristic over a range of voltages
//! that passes the threshold of the constant impedance, and the frequency of
//! a machine after a load step.

mod common;

use common::phasors::{c, check, polar, Complex64, F, METHODS, W};
use common::{diagnostics, run_model, Run};
use serde_json::{json, Value};

const V0: f64 = 6600.0;
const H: f64 = 5e-5;

fn column(r: &Run, name: &str) -> Vec<f64> {
    let k = r.col(name);
    r.rows.iter().map(|row| row[k]).collect()
}

/// A source of `volts` (line-to-line, rms) behind r + j x at 50 Hz.
fn source(volts: f64, r: f64, x: f64) -> Value {
    json!({"type": "three_phase_source", "name": "G1", "bus": "b", "line_voltage_rms_v": volts,
        "frequency_hz": F, "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / W,
        "r0_ohm": r, "l0_h": x / W}})
}

/// A load on bus "b" with the fields of `extra`.
fn load(p: Value, q: Value, dependence: Value, extra: Value) -> Value {
    let mut l = json!({"type": "voltage_dependent_load", "name": "LD", "bus": "b",
        "rated_voltage_kv": V0 / 1e3, "rated_frequency_hz": F, "active_power_mw": p,
        "reactive_power_mvar": q, "voltage_dependence": dependence});
    for (k, v) in extra.as_object().expect("an object") {
        l[k] = v.clone();
    }
    l
}

fn exponents(np: f64, nq: f64) -> Value {
    json!({"type": "exponential", "active_exponent": np, "reactive_exponent": nq})
}

fn model(simulation: Value, components: Vec<Value>, controls: Vec<Value>) -> Value {
    let mut s = json!({"time_step_s": H, "initialization": "steady_state"});
    for (k, v) in simulation.as_object().expect("an object") {
        s[k] = v.clone();
    }
    let mut controls = controls;
    controls.extend(
        ["voltage_pu", "active_power_mw", "reactive_power_mvar"].map(|s| {
            json!({"type": "measurement", "name": format!("LD_{s}"),
               "quantity": {"type": "component_signal", "component": "LD", "signal": s}})
        }),
    );
    json!({"format": "openkeito-model", "version": "0.17", "simulation": s,
        "components": components, "controls": controls})
}

fn codes(stats: &openkeito_core::RunStats) -> Vec<&str> {
    stats.warnings.iter().map(|d| d.code).collect()
}

/// Sum over the phases of v i, at every row.
fn instantaneous_power(r: &Run, component: &str) -> Vec<f64> {
    let mut p = vec![0.0; r.rows.len()];
    for ph in ["a", "b", "c"] {
        let (v, i) = (
            column(r, &format!("V(b.{ph})")),
            column(r, &format!("I({component}.{ph})")),
        );
        for (k, p) in p.iter_mut().enumerate() {
            *p += v[k] * i[k];
        }
    }
    p
}

#[test]
fn with_the_exponents_2_it_is_the_constant_impedance_load() {
    // The same circuit with both loads: from rest and from the steady state,
    // with a fault that the voltage window sees and the values do not.
    let mut worst = 0.0_f64;
    for method in METHODS {
        for initialization in ["none", "steady_state"] {
            for q in [1.5, -1.5] {
                let mut constant = json!({"type": "three_phase_load", "name": "LD", "bus": "b",
                    "rated_voltage_kv": V0 / 1e3, "rated_frequency_hz": F, "active_power_mw": 5.0,
                    "reactive_power_mvar": q});
                let fault = json!({"type": "fault", "name": "F1", "bus": "b", "phases": ["a", "b"],
                    "fault_resistance_ohm": 0.2, "start_time_s": 0.05, "clear_time_s": 0.1});
                let simulation = json!({"end_time_s": 0.2, "method": method,
                    "initialization": initialization});
                let run = |l: Value| {
                    let mut m = model(
                        simulation.clone(),
                        vec![source(V0, 0.1, 1.0), l, fault.clone()],
                        vec![],
                    );
                    m["controls"] = json!([]);
                    run_model(&m)
                };
                let a = run(load(json!(5.0), json!(q), exponents(2.0, 2.0), json!({})));
                constant["neutral"] = json!("gnd");
                let b = run(constant);
                assert_eq!(a.columns, b.columns);
                let before = std::mem::take(&mut worst);
                for (x, y) in a.rows.iter().zip(&b.rows) {
                    for (k, (x, y)) in x.iter().zip(y).enumerate() {
                        let scale = if a.columns[k].starts_with('V') {
                            V0
                        } else {
                            620.0
                        };
                        worst = worst.max((x - y).abs() / scale);
                    }
                }
                println!("{method} {initialization} Q {q}: {worst:e}");
                worst = worst.max(before);
            }
        }
    }
    println!("largest difference to three_phase_load: {worst:e}");
    // Rounding: 1e-13, but for the current of the capacitances in the steady
    // state, which the solution over the negligible interval at t = 0+ takes
    // from a difference of voltages (some 1e-9, for both loads).
    assert!(worst < 1e-8, "{worst:e}");
}

/// The higher voltage (line-to-line, rms) at which a source `e` behind
/// `z` brings the power `s`: |V|^4 + (2 (R P + X Q) - E^2) |V|^2 +
/// |Z|^2 |S|^2 = 0.
fn voltage_of_constant_power(e: f64, z: Complex64, s: Complex64) -> f64 {
    let b = 2.0 * (z.re * s.re + z.im * s.im) - e * e;
    let d = b * b - 4.0 * z.norm_sqr() * s.norm_sqr();
    ((-b + d.sqrt()) / 2.0).sqrt()
}

#[test]
fn the_steady_state_of_a_constant_power_is_the_closed_form() {
    let z = c(0.2, 1.5);
    for (p, q) in [(5.0, 1.5), (5.0, -1.0), (0.0, 3.0), (8.0, 2.0)] {
        let m = model(
            json!({"end_time_s": 0.1}),
            vec![
                source(V0, z.re, z.im),
                load(json!(p), json!(q), exponents(0.0, 0.0), json!({})),
            ],
            vec![],
        );
        let r = run_model(&m);
        let s = c(p * 1e6, q * 1e6);
        let v = voltage_of_constant_power(V0, z, s);
        let (vp, ip) = (r.steady("V(b.a)"), r.steady("I(LD.a)"));
        println!(
            "P {p} Q {q}: {:.4} pu, {} solutions",
            v / V0,
            r.stats.solves
        );
        assert!((vp.norm() * 3.0_f64.sqrt() / v - 1.0).abs() < 1e-10);
        check("S of the phasors", 3.0 * vp * ip.conj(), s, 1e-10);
        let (vw, iw) = (r.phasor("V(b.a)", 1), r.phasor("I(LD.a)", 1));
        check("S of the waveforms", 3.0 * vw * iw.conj(), s, 2e-4);
        assert!(!codes(&r.stats).contains(&"W220"), "{:?}", r.stats.warnings);
        assert!((column(&r, "S(LD_voltage_pu)")[100] - v / V0).abs() < 1e-4);
        assert!((column(&r, "S(LD_active_power_mw)")[100] - p).abs() < 1e-3);
        assert!((column(&r, "S(LD_reactive_power_mvar)")[100] - q).abs() < 1e-3);
    }
}

#[test]
fn a_constant_power_with_a_neutral_of_its_own_settles() {
    // #154: the star point a node, grounded through a resistor. Balanced, it
    // stays at 0 V and the closed form is that of a neutral at gnd. Before,
    // the solutions did not settle (E207) from about 84 ohm at 1 MW.
    let z = c(0.2, 1.5);
    for rn in [1.0, 1e3, 1e6] {
        for (p, q) in [(5.0, 1.5), (5.0, -1.0), (1.0, 0.0), (0.0, 3.0)] {
            let m = model(
                json!({"end_time_s": 0.1}),
                vec![
                    source(V0, z.re, z.im),
                    load(
                        json!(p),
                        json!(q),
                        exponents(0.0, 0.0),
                        json!({"neutral": "nn"}),
                    ),
                    json!({"type": "resistor", "name": "RN", "nodes": ["nn", "gnd"],
                        "resistance_ohm": rn}),
                ],
                vec![],
            );
            let r = run_model(&m);
            let s = c(p * 1e6, q * 1e6);
            let v = voltage_of_constant_power(V0, z, s);
            let (vp, ip) = (r.steady("V(b.a)"), r.steady("I(LD.a)"));
            println!(
                "Rn {rn} P {p} Q {q}: {:.4} pu, {} solutions",
                v / V0,
                r.stats.solves
            );
            assert!((vp.norm() * 3.0_f64.sqrt() / v - 1.0).abs() < 1e-10);
            check("S of the phasors", 3.0 * vp * ip.conj(), s, 1e-10);
            assert!(!codes(&r.stats).contains(&"W220"), "{:?}", r.stats.warnings);
            assert!((column(&r, "S(LD_active_power_mw)")[100] - p).abs() < 1e-3);
        }
    }
}

#[test]
fn a_power_that_the_network_cannot_bring_has_no_steady_state() {
    // Over a reactance x at unity power factor the largest power is
    // E^2 / (2 x), at the voltage E / sqrt(2).
    let x = 2.0;
    let largest = V0 * V0 / (2.0 * x) / 1e6;
    let with = |p: f64| {
        model(
            json!({"end_time_s": 0.02}),
            vec![
                source(V0, 0.0, x),
                load(
                    json!(p),
                    json!(0.0),
                    exponents(0.0, 0.0),
                    json!({"minimum_voltage_pu": 0.1}),
                ),
            ],
            vec![],
        )
    };
    let r = run_model(&with(0.98 * largest));
    let v = r.steady("V(b.a)").norm() * 3.0_f64.sqrt();
    let exact = voltage_of_constant_power(V0, c(0.0, x), c(0.98e6 * largest, 0.0));
    assert!((v / exact - 1.0).abs() < 1e-9, "{v} {exact}");
    // Beyond it only the constant impedance below the minimum voltage has a
    // steady state, which is reported.
    let r = run_model(&with(1.02 * largest));
    let u = r.steady("V(b.a)").norm() * 3.0_f64.sqrt() / V0;
    let resistance = 0.01 * V0 * V0 / (1.02e6 * largest);
    let exact = resistance / c(resistance, x).norm();
    assert!((u / exact - 1.0).abs() < 1e-9, "{u} {exact}");
    assert!(codes(&r.stats).contains(&"W311"), "{:?}", r.stats.warnings);
}

#[test]
fn the_steady_state_follows_every_characteristic() {
    // At the voltage u the load has, its power is that of the definition.
    let zip = json!({"type": "zip", "active": {"impedance": 0.5, "current": 0.3, "power": 0.2},
        "reactive": {"impedance": 1.2, "current": -0.7, "power": 0.5}});
    type Law = fn(f64) -> (f64, f64);
    let cases: [(Value, Law); 4] = [
        (exponents(1.0, 1.0), |u| (u, u)),
        (exponents(1.4, 4.0), |u| (u.powf(1.4), u.powi(4))),
        (exponents(-0.5, 2.0), |u| (u.powf(-0.5), u * u)),
        (zip, |u| {
            (0.5 * u * u + 0.3 * u + 0.2, 1.2 * u * u - 0.7 * u + 0.5)
        }),
    ];
    for (dependence, law) in cases {
        let m = model(
            json!({"end_time_s": 0.1}),
            vec![
                source(V0, 0.2, 1.0),
                load(json!(5.0), json!(2.0), dependence.clone(), json!({})),
            ],
            vec![],
        );
        let r = run_model(&m);
        let (v, i) = (r.steady("V(b.a)"), r.steady("I(LD.a)"));
        let u = v.norm() * 3.0_f64.sqrt() / V0;
        assert!(u < 0.96, "the voltage moved: {u}");
        let (p, q) = law(u);
        let s = c(5e6 * p, 2e6 * q);
        check(&format!("{dependence}"), 3.0 * v * i.conj(), s, 1e-10);
        let (vw, iw) = (r.phasor("V(b.a)", 1), r.phasor("I(LD.a)", 1));
        check("waveforms", 3.0 * vw * iw.conj(), s, 2e-4);
        assert!(!codes(&r.stats).contains(&"W220"));
    }
}

#[test]
fn a_constant_power_takes_its_signal_at_0_9_to_1_1_per_unit() {
    // Completion condition of the issue: a strong source (short-circuit
    // power 4.36 GVA against 5 MW) at 0.9, 1 and 1.1 per unit, P0 stepped
    // from 5 to 8 MW and Q0 from 1 to 2 Mvar. From 1 ms after the step on the
    // power is P0 at every instant: the phases are balanced and the voltage
    // does not move. (Before that, the current of the inductance of the
    // source has to follow, with a time constant far below the time step: it
    // settles within some steps under both methods.)
    let mut worst = [0.0_f64; 3];
    for method in METHODS {
        for u in [0.9, 1.0, 1.1] {
            let t_step = 0.04;
            let m = model(
                json!({"end_time_s": 0.12, "method": method}),
                vec![
                    source(u * V0, 1e-4, 1e-2),
                    load(
                        json!("p"),
                        json!("q"),
                        exponents(0.0, 0.0),
                        json!({"operating_point": {"active_power_mw": 5.0, "reactive_power_mvar": 1.0}}),
                    ),
                ],
                vec![
                    json!({"type": "step", "name": "p", "time_s": t_step, "before": 5.0, "after": 8.0}),
                    json!({"type": "step", "name": "q", "time_s": t_step, "before": 1.0, "after": 2.0}),
                ],
            );
            let r = run_model(&m);
            let p = instantaneous_power(&r, "LD");
            for (t, p) in r.t.iter().zip(&p) {
                if *t > t_step + 1e-3 {
                    worst[0] = worst[0].max((p / 8e6 - 1.0).abs());
                } else if *t < t_step {
                    worst[0] = worst[0].max((p / 5e6 - 1.0).abs());
                }
            }
            let (v, i) = (r.phasor("V(b.a)", 1), r.phasor("I(LD.a)", 1));
            let s = 3.0 * v * i.conj();
            worst[1] = worst[1].max((s.re / 8e6 - 1.0).abs());
            worst[2] = worst[2].max((s.im / 2e6 - 1.0).abs());
        }
    }
    println!("P at every instant, P and Q of the last period: {worst:?}");
    assert!(worst.iter().all(|w| *w < 1e-3), "{worst:?}");
}

#[test]
fn the_current_passes_the_threshold_without_a_jump() {
    // The voltage of a source falls from 1 to 0.4 per unit in 2 s and rises
    // again. Above 0.7 per unit the amplitude of the current is that of the
    // constant power, S / u, below it that of the impedance at 0.7, S u /
    // 0.49: the same at the threshold. The measured voltage is that of the
    // last period, half a period late on a ramp: du = 0.3 / s x 0.01 s.
    let m = model(
        json!({"end_time_s": 4.0, "initialization": "none"}),
        vec![
            json!({"type": "three_phase_controlled_source", "name": "G1", "bus": "b",
                "signals": ["v.a", "v.b", "v.c"]}),
            load(json!(5.0), json!(0.0), exponents(0.0, 0.0), json!({})),
        ],
        vec![
            json!({"type": "time_series", "name": "u", "times_s": [0.0, 2.0, 4.0],
                "values": [1.0, 0.4, 1.0], "interpolation": "linear"}),
            json!({"type": "gain", "name": "d", "input": "u", "gain": V0 * (2.0_f64 / 3.0).sqrt()}),
            json!({"type": "constant", "name": "zero", "value": 0.0}),
            json!({"type": "ramp", "name": "theta", "slope_per_s": W}),
            json!({"type": "dq0_to_abc", "name": "v", "d": "d", "q": "zero", "angle": "theta"}),
        ],
    );
    let r = run_model(&m);
    // Amplitude of the currents: sqrt(2/3 sum i^2), a smooth quantity.
    let i: Vec<f64> = (0..r.rows.len())
        .map(|k| {
            let s: f64 = ["a", "b", "c"]
                .iter()
                .map(|ph| r.rows[k][r.col(&format!("I(LD.{ph})"))].powi(2))
                .sum();
            (2.0 / 3.0 * s).sqrt()
        })
        .collect();
    let rated = (2.0_f64 / 3.0).sqrt() * 5e6 / V0;
    let (mut worst, mut jump, mut crossings) = (0.0_f64, 0.0_f64, 0);
    for k in 1..i.len() {
        let t = r.t[k];
        if !(0.05..3.95).contains(&t) || (t - 2.0).abs() < 0.05 {
            continue;
        }
        // The voltage one step late, the measured one half a period later.
        let at = |t: f64| 1.0 - 0.3 * if t < 2.0 { t } else { 4.0 - t };
        let (u, seen): (f64, f64) = (at(t - H), at(t - H - 0.01));
        let exact = rated * u / seen.max(0.7).powi(2);
        worst = worst.max((i[k] / exact - 1.0).abs());
        // 0.3 per unit per second moves the current by at most
        // (2 - 1) 0.3 / 0.7 H / u of itself in a step.
        jump = jump.max((i[k] - i[k - 1]).abs() / rated);
        if (at(t) - 0.7) * (at(t - H) - 0.7) <= 0.0 {
            crossings += 1;
        }
    }
    println!("against the characteristic {worst:e}, largest change in a step {jump:e}");
    assert!(crossings >= 2);
    assert!(worst < 1e-4, "{worst:e}");
    assert!(jump < 0.3 * H / 0.49 * 1.1, "{jump:e}");
}

#[test]
fn an_unbalanced_constant_power_takes_its_power_in_total() {
    // Phase a behind 2 ohm more than the others: the voltages differ by some
    // percent, the sum of the powers is P0 all the same.
    let m = model(
        json!({"end_time_s": 0.1}),
        vec![
            source(V0, 0.1, 1.0),
            load(
                json!(5.0),
                json!(1.0),
                exponents(0.0, 0.0),
                json!({"bus": "c"}),
            ),
            json!({"type": "resistor", "name": "RA", "nodes": ["b.a", "c.a"], "resistance_ohm": 1.0}),
            json!({"type": "resistor", "name": "RB", "nodes": ["b.b", "c.b"], "resistance_ohm": 0.01}),
            json!({"type": "resistor", "name": "RC", "nodes": ["b.c", "c.c"], "resistance_ohm": 0.01}),
        ],
        vec![],
    );
    let r = run_model(&m);
    let total = |v: &dyn Fn(&str) -> Complex64| {
        ["a", "b", "c"]
            .iter()
            .map(|ph| v(&format!("V(c.{ph})")) * v(&format!("I(LD.{ph})")).conj())
            .fold(c(0.0, 0.0), |a, b| a + b)
    };
    check("phasors", total(&|n| r.steady(n)), c(5e6, 1e6), 1e-10);
    check("waveforms", total(&|n| r.phasor(n, 1)), c(5e6, 1e6), 2e-4);
    let (a, b) = (r.steady("V(c.a)").norm(), r.steady("V(c.b)").norm());
    assert!(b / a > 1.05, "unbalanced: {a} {b}");
    assert!(!codes(&r.stats).contains(&"W220"), "{:?}", r.stats.warnings);
}

#[test]
fn a_step_of_constant_power_behind_an_inductance_settles() {
    // The bus is held by the inductance of the source only, short-circuit
    // ratio 4 at the new power: a constant power solved with the voltage of
    // the instant would run away. Here the load is a conductance that
    // follows the voltage over a period, and the run settles at the closed
    // form. Capacitive and inductive, under both methods.
    let z = c(0.05, 1.0);
    for method in METHODS {
        for (q0, q1) in [(1.0, 3.0), (-1.0, -3.0), (-2.0, 2.0)] {
            let m = model(
                json!({"end_time_s": 0.6, "method": method}),
                vec![
                    source(V0, z.re, z.im),
                    load(
                        json!("p"),
                        json!("q"),
                        exponents(0.0, 0.0),
                        json!({"operating_point": {"active_power_mw": 2.0, "reactive_power_mvar": q0}}),
                    ),
                ],
                vec![
                    json!({"type": "step", "name": "p", "time_s": 0.1, "before": 2.0, "after": 10.0}),
                    json!({"type": "step", "name": "q", "time_s": 0.1, "before": q0, "after": q1}),
                ],
            );
            let r = run_model(&m);
            let s = c(10e6, q1 * 1e6);
            let (v, i) = (r.phasor("V(b.a)", 1), r.phasor("I(LD.a)", 1));
            let exact = voltage_of_constant_power(V0, z, s);
            println!("{method} Q {q0} to {q1}: {:.4} pu", exact / V0);
            assert!(
                (v.norm() * 3.0_f64.sqrt() / exact - 1.0).abs() < 2e-4,
                "{v:?} {exact}"
            );
            check("S", 3.0 * v * i.conj(), s, 1e-3);
            // No value of the run leaves a band of 1.5 times the voltage.
            let peak = column(&r, "V(b.a)")
                .iter()
                .fold(0.0_f64, |a, v| a.max(v.abs()));
            assert!(peak < 1.5 * V0 * (2.0_f64 / 3.0).sqrt(), "{peak}");
        }
    }
}

#[test]
fn a_reactive_power_that_sets_in_brings_no_direct_current() {
    // Q0 from 0 to 3 Mvar at an instant at which an inductance switched on
    // would keep a direct current of its full amplitude in phase a. The run
    // starts from rest: the integral of the voltage from t = 0 on has a
    // constant part.
    for t_step in [0.04, 0.045] {
        let m = model(
            json!({"end_time_s": 0.1, "initialization": "none"}),
            vec![
                source(V0, 1e-4, 1e-2),
                load(json!(0.0), json!("q"), exponents(0.0, 0.0), json!({})),
            ],
            vec![
                json!({"type": "step", "name": "q", "time_s": t_step, "before": 0.0, "after": 3.0}),
            ],
        );
        let r = run_model(&m);
        let n = (1.0 / (F * H)).round() as usize;
        let amplitude = (2.0_f64 / 3.0).sqrt() * 3e6 / V0;
        for ph in ["a", "b", "c"] {
            let i = column(&r, &format!("I(LD.{ph})"));
            let mean = i[i.len() - n..].iter().sum::<f64>() / n as f64;
            assert!(mean.abs() < 1e-3 * amplitude, "{ph} {mean} of {amplitude}");
        }
        let s = 3.0 * r.phasor("V(b.a)", 1) * r.phasor("I(LD.a)", 1).conj();
        assert!((s.im / 3e6 - 1.0).abs() < 1e-3, "{s:?}");
    }
}

#[test]
fn the_frequency_falls_further_with_a_constant_power() {
    // A 555 MVA machine with a regulator of its terminal voltage, a droop of
    // 5 % and a turbine of 0.5 s, alone on 300 MW and 50 Mvar behind a
    // transformer of 0.2 per unit; +55.5 MW and +40 Mvar at 0.5 s by the
    // signals of the load. The voltage of the load falls, and a constant
    // impedance gives back part of the step.
    let run = |exponent: f64| {
        let mut l = load(
            json!("p"),
            json!("q"),
            exponents(exponent, exponent),
            json!({"operating_point": {"active_power_mw": 300.0, "reactive_power_mvar": 50.0}}),
        );
        l["rated_voltage_kv"] = json!(24.0);
        l["rated_frequency_hz"] = json!(60.0);
        let x_h = 0.2 * 24.0_f64.powi(2) / 555.0 / (2.0 * std::f64::consts::PI * 60.0);
        let transformer = json!({"type": "coupled_rl", "name": "XT", "buses": ["g", "b"],
            "impedance": {"type": "sequence", "r1_ohm": 1e-3, "l1_h": x_h, "r0_ohm": 1e-3, "l0_h": x_h}});
        let machine = json!({"type": "synchronous_machine", "name": "G1", "bus": "g",
            "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
            "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.30, "xq_transient_pu": 0.65,
            "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.003,
            "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
            "tq0_subtransient_s": 0.07, "inertia_h_s": 3.5, "mechanical_torque_signal": "tm",
            "field_voltage_signal": "efd",
            "operating_point": {"active_power_mw": 300.0, "reactive_power_mvar": 80.0}});
        let signal = |name: &str, signal: &str| {
            json!({"type": "measurement", "name": name,
                "quantity": {"type": "component_signal", "component": "G1", "signal": signal}})
        };
        let m = model(
            json!({"time_step_s": 1e-4, "end_time_s": 4.0}),
            vec![machine, transformer, l],
            vec![
                signal("speed", "speed_pu"),
                signal("vt", "terminal_voltage_pu"),
                signal("tm0", "initial_mechanical_torque_pu"),
                signal("efd0", "initial_field_voltage_pu"),
                json!({"type": "step", "name": "p", "time_s": 0.5, "before": 300.0, "after": 355.5}),
                json!({"type": "step", "name": "q", "time_s": 0.5, "before": 50.0, "after": 90.0}),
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
            ],
        );
        let r = run_model(&m);
        let speed = column(&r, "S(speed)");
        assert!(
            (speed[4999] - 1.0).abs() < 1e-5,
            "steady before the step: {}",
            speed[4999] - 1.0
        );
        let last = |name: &str| *column(&r, name).last().unwrap();
        (
            60.0 * (1.0 - speed.iter().fold(1.0_f64, |a, s| a.min(*s))),
            last("S(LD_active_power_mw)"),
            last("S(LD_voltage_pu)"),
        )
    };
    let (constant_power, p, up) = run(0.0);
    let (constant_impedance, z, uz) = run(2.0);
    println!(
        "lowest frequency: {constant_power:.4} Hz below 60 at constant power (takes {p:.2} MW at \
         {up:.4} pu), {constant_impedance:.4} Hz at constant impedance ({z:.2} MW at {uz:.4} pu)"
    );
    assert!((p - 355.5).abs() < 0.36, "{p}");
    assert!(
        constant_power > 1.2 * constant_impedance,
        "{constant_power} {constant_impedance}"
    );
}

#[test]
fn a_divided_circuit_gives_the_same_bits_on_any_number_of_threads() {
    // Two loads at the ends of a travelling-wave line, each in a part.
    let mut far = load(
        json!(3.0),
        json!(1.0),
        exponents(0.0, 1.0),
        json!({"bus": "c"}),
    );
    far["name"] = json!("LD2");
    let mut m = model(
        json!({"end_time_s": 0.2, "partitioning": "every_line"}),
        vec![
            source(V0, 0.05, 0.5),
            load(
                json!("p"),
                json!(1.0),
                exponents(0.0, 0.0),
                json!({"operating_point": {"active_power_mw": 2.0, "reactive_power_mvar": 1.0}}),
            ),
            json!({"type": "bergeron_line", "name": "LINE", "buses": ["b", "c"], "length_km": 30.0,
                "per_km": {"type": "sequence", "r1_ohm_per_km": 0.02, "l1_h_per_km": 1e-3,
                "c1_f_per_km": 1.2e-8, "r0_ohm_per_km": 0.1, "l0_h_per_km": 3e-3,
                "c0_f_per_km": 6e-9}}),
            far,
        ],
        vec![json!({"type": "step", "name": "p", "time_s": 0.05, "before": 2.0, "after": 4.0})],
    );
    let mut runs = Vec::new();
    for threads in [1, 3] {
        m["simulation"]["threads"] = json!(threads);
        let r = run_model(&m);
        assert_eq!(r.stats.parts, 2);
        runs.push(r);
    }
    let bits = |r: &Run| -> Vec<Vec<u64>> {
        r.rows
            .iter()
            .map(|r| r.iter().map(|v| v.to_bits()).collect())
            .collect()
    };
    assert_eq!(bits(&runs[0]), bits(&runs[1]));
    m["simulation"].as_object_mut().unwrap().remove("threads");
    m["simulation"]["partitioning"] = json!("off");
    let whole = run_model(&m);
    let k = whole.col("V(c.a)");
    let worst = whole
        .rows
        .iter()
        .zip(&runs[0].rows)
        .fold(0.0_f64, |a, (x, y)| a.max((x[k] - y[k]).abs()));
    println!("one part against two: {:e}", worst / V0);
    assert!(worst < 1e-7 * V0, "{worst}");
}

#[test]
fn what_the_load_cannot_take_is_reported() {
    let with = |l: Value| {
        model(
            json!({"end_time_s": 0.02}),
            vec![source(V0, 0.1, 1.0), l],
            vec![json!({"type": "constant", "name": "negative", "value": -1.0})],
        )
    };
    let find = |m: &Value| -> Vec<(String, String)> {
        diagnostics(m)
            .iter()
            .map(|d| (d.code.to_string(), d.path.clone()))
            .collect()
    };
    let has = |m: &Value, code: &str, path: &str| {
        let found = find(m);
        assert!(
            found.contains(&(code.to_string(), path.to_string())),
            "{code} {path}: {found:?}"
        );
    };
    let p = "components[1]";
    has(
        &with(load(
            json!(-1.0),
            json!(0.0),
            exponents(0.0, 0.0),
            json!({}),
        )),
        "E130",
        &format!("{p}.active_power_mw"),
    );
    has(
        &with(load(
            json!(1.0),
            json!(0.0),
            exponents(11.0, 0.0),
            json!({}),
        )),
        "E130",
        &format!("{p}.voltage_dependence.active_exponent"),
    );
    has(
        &with(load(
            json!(1.0),
            json!(0.0),
            exponents(0.0, 0.0),
            json!({"minimum_voltage_pu": 0.0}),
        )),
        "E130",
        &format!("{p}.minimum_voltage_pu"),
    );
    has(
        &with(load(
            json!(1.0),
            json!(0.0),
            exponents(0.0, 0.0),
            json!({"rated_frequency_hz": 5000.0}),
        )),
        "E130",
        &format!("{p}.rated_frequency_hz"),
    );
    let zip = |z: f64, i: f64, pw: f64| {
        json!({"type": "zip",
        "active": {"impedance": z, "current": i, "power": pw}, "reactive": {"power": 1.0}})
    };
    has(
        &with(load(json!(1.0), json!(0.0), zip(0.5, 0.5, 0.5), json!({}))),
        "E310",
        &format!("{p}.voltage_dependence.active"),
    );
    has(
        &with(load(json!(1.0), json!(0.0), zip(2.0, 1.0, -2.0), json!({}))),
        "E310",
        &format!("{p}.voltage_dependence.active"),
    );
    assert!(!find(&with(load(
        json!(1.0),
        json!(0.0),
        zip(1.5, -1.0, 0.5),
        json!({})
    )))
    .iter()
    .any(|(c, _)| c.starts_with('E')));
    has(
        &with(load(
            json!("nothing"),
            json!(0.0),
            exponents(0.0, 0.0),
            json!({}),
        )),
        "E170",
        &format!("{p}.active_power_mw"),
    );
    // A signal without an operating point, and one below 0.
    let m = with(load(
        json!("negative"),
        json!(0.0),
        exponents(0.0, 0.0),
        json!({}),
    ));
    has(&m, "W312", p);
    let r = run_model(&m);
    assert!(codes(&r.stats).contains(&"W310"), "{:?}", r.stats.warnings);
    assert!(column(&r, "I(LD.a)").iter().all(|i| *i == 0.0));
    // A steady state below the threshold.
    let r = run_model(&with(load(
        json!(1.0),
        json!(0.0),
        exponents(0.0, 0.0),
        json!({"rated_voltage_kv": 11.0}),
    )));
    assert!(codes(&r.stats).contains(&"W311"), "{:?}", r.stats.warnings);
    // An older version.
    let mut m = with(load(json!(1.0), json!(0.0), exponents(0.0, 0.0), json!({})));
    m["version"] = json!("0.16");
    has(&m, "E102", "components[1] (voltage_dependent_load)");
}

#[test]
fn each_power_of_the_operating_point_stands_for_a_signal_only() {
    // 5 MW and 3 Mvar behind 0.02 + j0.2 per unit of 6.6 kV and 10 MVA.
    let z = V0 * V0 / 10e6;
    let constants = vec![
        json!({"type": "constant", "name": "p", "value": 5.0}),
        json!({"type": "constant", "name": "q", "value": 3.0}),
    ];
    let with = |p: Value, q: Value, extra: Value| {
        model(
            json!({"end_time_s": 0.1}),
            vec![
                source(V0, 0.02 * z, 0.2 * z),
                load(p, q, exponents(0.0, 0.0), extra),
            ],
            constants.clone(),
        )
    };
    let start = |o: Value| json!({ "operating_point": o });
    let found = |m: &Value| -> Vec<(String, String, String)> {
        diagnostics(m)
            .iter()
            .filter(|d| d.code != "W183")
            .map(|d| (d.code.to_string(), d.path.clone(), d.message.clone()))
            .collect()
    };
    let exact = {
        // u^2 of E = 1 behind z with the power s: the higher root.
        let (p, q) = (0.5, 0.3);
        let b = 2.0 * (0.02 * p + 0.2 * q) - 1.0;
        let c = (0.02_f64.powi(2) + 0.2_f64.powi(2)) * (p * p + q * q);
        (0.5 * (-b + (b * b - 4.0 * c).sqrt())).sqrt()
    };
    // A power that is a number needs no value in the operating point.
    for (p, q, o) in [
        (json!(5.0), json!(3.0), json!({})),
        (json!("p"), json!(3.0), json!({"active_power_mw": 5.0})),
        (json!(5.0), json!("q"), json!({"reactive_power_mvar": 3.0})),
        (
            json!("p"),
            json!(3.0),
            json!({"active_power_mw": 5.0, "reactive_power_mvar": 3.0}),
        ),
        (
            json!("p"),
            json!("q"),
            json!({"active_power_mw": 5.0, "reactive_power_mvar": 3.0}),
        ),
    ] {
        let m = with(p, q, start(o.clone()));
        assert!(found(&m).is_empty(), "{o}: {:?}", found(&m));
        let r = run_model(&m);
        assert!(!codes(&r.stats).contains(&"W220"), "{o}");
        let u = column(&r, "S(LD_voltage_pu)");
        assert!((u[0] - exact).abs() < 1e-9, "{o}: {} {exact}", u[0]);
        assert!(u.iter().all(|x| (x - u[0]).abs() < 1e-4), "{o}");
    }
    // A signal without its value is 0 at the start, and the warning names it.
    for (o, missing) in [
        (json!({"active_power_mw": 5.0}), "reactive_power_mvar"),
        (json!({"reactive_power_mvar": 3.0}), "active_power_mw"),
        (json!({}), "active_power_mw and reactive_power_mvar"),
    ] {
        let f = found(&with(json!("p"), json!("q"), start(o.clone())));
        assert_eq!(f.len(), 1, "{o}: {f:?}");
        assert_eq!(
            (f[0].0.as_str(), f[0].1.as_str()),
            ("W312", "components[1]")
        );
        assert!(
            f[0].2.contains(&format!("does not give {missing}:")),
            "{}",
            f[0].2
        );
    }
    // A number and another value at the start: which one was meant is open.
    for (p, q, o, field) in [
        (
            json!("p"),
            json!(3.0),
            json!({"active_power_mw": 5.0, "reactive_power_mvar": 0.0}),
            "reactive_power_mvar",
        ),
        (
            json!(5.0),
            json!(3.0),
            json!({"active_power_mw": 4.0}),
            "active_power_mw",
        ),
    ] {
        let f = found(&with(p, q, start(o.clone())));
        assert_eq!(f.len(), 1, "{o}: {f:?}");
        assert_eq!(
            (f[0].0.as_str(), f[0].1.clone()),
            ("E311", format!("components[1].operating_point.{field}"))
        );
    }
    // The same power but for a rounding, of the number or of a 0.
    for (q, start_q, same) in [
        (3.0, 3.0 * (1.0 + 1e-7), true),
        (1e-15, 0.0, true),
        (0.0, -1e-15, true),
        (0.0, 9e-10, true),
        (0.0, 2e-9, false),
        (1e-3, 1.1e-3, false),
    ] {
        let o = json!({"active_power_mw": 5.0, "reactive_power_mvar": start_q});
        let f = found(&with(json!("p"), json!(q), start(o)));
        assert_eq!(f.is_empty(), same, "{q} {start_q}: {f:?}");
    }
}

#[test]
fn a_frequency_scan_takes_the_powers_of_the_operating_point() {
    // The impedance at the bus: the source in parallel with the load, which
    // is R and X of its powers at the rated voltage.
    let (r, x, z) = (0.1, 1.0, V0 * V0);
    let f = 1000.0;
    let with = |p: Value, extra: Value, simulation: Value| {
        let mut m = model(
            simulation,
            vec![
                source(V0, r, x),
                load(p, json!(3.0), exponents(0.0, 0.0), extra),
            ],
            vec![json!({"type": "constant", "name": "p", "value": 10.0})],
        );
        m["frequency_scan"] = json!({"frequencies_hz": [f], "buses": ["b"]});
        m
    };
    let scan = |m: &Value| {
        let loaded = openkeito_model::load_str(&m.to_string()).expect("a valid model");
        let warned = loaded.warnings.iter().any(|d| d.code == "W312");
        let s = openkeito_core::FrequencyScanner::from_model(&loaded.model).unwrap();
        let column = |name: &str| s.columns().iter().position(|c| c.name == name).unwrap();
        let (magnitude, angle) = (column("Z1mag(b)"), column("Z1deg(b)"));
        let mut row = Vec::new();
        s.run(|_, values| {
            row = values.to_vec();
            Ok(())
        })
        .unwrap();
        let value = |k: usize| row[k].expect("a value at this frequency");
        (polar(value(magnitude), value(angle)), warned)
    };
    let exact = |p_mw: f64| {
        let n = f / F;
        let one = c(1.0, 0.0);
        one / (one / c(r, n * x) + c(1e6 * p_mw / z, -1e6 * 3.0 / z / n))
    };
    let none = || json!({"end_time_s": 0.02, "initialization": "none"});
    let given = json!({"operating_point": {"active_power_mw": 10.0}});
    for (p, extra, simulation, p_mw, warns) in [
        (json!(10.0), json!({}), none(), 10.0, false),
        (json!("p"), given, none(), 10.0, false),
        // Without it the load has no active power, which the model says
        // before the scan does, also without a steady state and for a load
        // that the steady state leaves out.
        (json!("p"), json!({}), none(), 0.0, true),
        (
            json!("p"),
            json!({}),
            json!({"end_time_s": 0.02}),
            0.0,
            true,
        ),
        (
            json!("p"),
            json!({"initialization": "exclude"}),
            json!({"end_time_s": 0.02}),
            0.0,
            true,
        ),
    ] {
        let (got, warned) = scan(&with(p, extra.clone(), simulation));
        let want = exact(p_mw);
        assert!(
            (got - want).norm() < 1e-9 * want.norm(),
            "{extra}: {got} {want}"
        );
        assert_eq!(warned, warns, "{extra}");
    }
}

#[test]
fn a_steady_state_that_the_iteration_does_not_reach_is_an_error() {
    // Per unit of 6.6 kV and 10 MVA: 0.414 + j0.146 behind 0.279 + j0.549,
    // with an active power that rises as the voltage falls (exponent -0.5)
    // down to 0.3 per unit.
    let z = V0 * V0 / 10e6;
    let m = model(
        json!({"end_time_s": 0.02}),
        vec![
            source(V0, 0.2787 * z, 0.549 * z),
            load(
                json!(4.139),
                json!(1.46),
                exponents(-0.5, 0.0),
                json!({"minimum_voltage_pu": 0.3}),
            ),
        ],
        vec![],
    );
    let Err(e) = common::try_run(&m) else {
        panic!("the run has no steady state");
    };
    let d = e.to_diagnostic();
    assert_eq!((d.code, d.path.as_str()), ("E207", "LD"));
    // There is one all the same, below the minimum voltage, where the load is
    // a constant impedance: a run from rest settles there. The text must not
    // say that no voltage carries the load.
    assert!(d.hint.contains("did not reach it"), "{}", d.hint);
    let (p, q) = (0.4139 * 0.3_f64.powf(-2.5), 0.146 / 0.09);
    let exact = 1.0 / (c(1.0, 0.0) + c(0.2787, 0.549) * c(p, -q)).norm();
    let mut m = m;
    m["simulation"]["initialization"] = json!("none");
    m["simulation"]["end_time_s"] = json!(0.5);
    let u = column(&run_model(&m), "S(LD_voltage_pu)");
    let last = u[u.len() - 1];
    println!("settles at {last:.6} per unit, {exact:.6} in closed form");
    assert!(exact < 0.3 && (last - exact).abs() < 1e-4, "{last} {exact}");
}

/// An example of the repository.
fn example(name: &str) -> Value {
    let path = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_data_center_follows_its_command_and_leaves_at_the_dip() {
    // With the voltages and currents of the grid, for the power it loses.
    let mut m = example("data_center.json");
    let outputs = m["outputs"].as_array_mut().unwrap();
    outputs.push(json!({"type": "bus_voltage", "bus": "src"}));
    outputs.push(json!({"type": "branch_current", "component": "TR"}));
    let r = run_model(&m);
    let h = r.h;
    let (u, command, p) = (
        column(&r, "S(voltage_pu)"),
        column(&r, "S(p_command)"),
        column(&r, "S(p_mw)"),
    );
    // The power at every instant, from one period after a change of the
    // command on.
    let (mut changed, mut worst) = (f64::NEG_INFINITY, 0.0_f64);
    for k in 1..r.t.len() {
        if command[k] != command[k - 1] {
            changed = r.t[k];
        }
        if r.t[k] < 0.33 && r.t[k] - changed >= 0.02 {
            worst = worst.max((p[k] / command[k] - 1.0).abs());
        }
    }
    // The fault acts after the row of 0.33 s.
    let fault = (0.33 / h).round() as usize;
    let low = (fault..).find(|&k| u[k] < 0.7).unwrap();
    let zero = |k: usize| {
        ["a", "b", "c"]
            .iter()
            .all(|ph| r.rows[k][r.col(&format!("I(IT.{ph})"))] == 0.0)
    };
    let out = (low..).find(|&k| zero(k)).unwrap();
    let late = r.t[out] - r.t[low] - 3e-3;
    assert!((out..r.t.len()).all(zero), "the load does not come back");
    // Means over a period before the fault and at the end.
    let n = (0.02 / h).round() as usize;
    let mean = |p: &[f64], end: usize| p[end - n..end].iter().sum::<f64>() / n as f64;
    let lost = mean(&p, fault) - mean(&p, p.len());
    let of_grid: Vec<f64> = (0..r.t.len())
        .map(|k| {
            ["a", "b", "c"]
                .iter()
                .map(|ph| {
                    r.rows[k][r.col(&format!("V(src.{ph})"))]
                        * r.rows[k][r.col(&format!("I(TR.0.{ph})"))]
                })
                .sum::<f64>()
                * 1e-6
        })
        .collect();
    let lost_by_grid = mean(&of_grid, fault) - mean(&of_grid, p.len());
    println!(
        "power against command {worst:.2e}; current 0 {:.2} steps after the delay; lost {lost:.4} MW \
         of {:.4} MW, {lost_by_grid:.4} MW at the grid",
        late / h,
        mean(&p, fault)
    );
    assert!(worst < 0.01, "{worst}");
    assert!((-1e-9..1.001 * h).contains(&late), "{late}");
    assert!((lost / 100.0 - 1.0).abs() < 0.01, "{lost}");
    assert!((lost_by_grid / 100.0 - 1.0).abs() < 0.01, "{lost_by_grid}");
}

#[test]
fn the_example_of_a_load_step_shows_the_lower_frequency_of_the_constant_power() {
    let r = run_model(&example("load_step.json"));
    let lowest = |name: &str| 60.0 * column(&r, name).iter().fold(0.0_f64, |a, s| a.max(1.0 - s));
    let (power, impedance) = (lowest("S(G1_speed)"), lowest("S(G2_speed)"));
    println!("{power:.4} Hz and {impedance:.4} Hz below 60");
    assert!((power - 0.802).abs() < 2e-3 && (impedance - 0.550).abs() < 2e-3);
}

#[test]
fn a_constant_power_is_stable_up_to_the_largest_power_of_the_network() {
    // Over a reactance alone, P0 steps from 85.5 % to 95 % of E^2 / (2 x):
    // the run settles at the higher voltage of the closed form. A step to
    // 105 % ends below the minimum voltage, where the load is an impedance.
    let x = 2.0;
    let largest = V0 * V0 / (2.0 * x) / 1e6;
    for method in METHODS {
        for (share, collapses) in [(0.95, false), (1.05, true)] {
            let before = 0.9 * share * largest;
            let m = model(
                json!({"end_time_s": 2.0, "method": method}),
                vec![
                    source(V0, 0.0, x),
                    load(
                        json!("p"),
                        json!(0.0),
                        exponents(0.0, 0.0),
                        json!({"minimum_voltage_pu": 0.3, "operating_point": {"active_power_mw": before}}),
                    ),
                ],
                vec![
                    json!({"type": "step", "name": "p", "time_s": 0.1, "before": before,
                    "after": share * largest}),
                ],
            );
            let r = run_model(&m);
            let u = column(&r, "S(LD_voltage_pu)");
            let (end, earlier) = (u[u.len() - 1], u[u.len() - 4000]);
            println!("{method} {share}: {end:.5} pu");
            assert!((end - earlier).abs() < 1e-6, "{end} {earlier}");
            if collapses {
                assert!(end < 0.3, "{end}");
            } else {
                let s = c(share * 1e6 * largest, 0.0);
                let exact = voltage_of_constant_power(V0, c(0.0, x), s) / V0;
                assert!((end - exact).abs() < 1e-4, "{end} {exact}");
            }
        }
    }
}

#[test]
fn the_current_of_every_row_is_that_of_the_conductance_at_its_voltage() {
    // While P0 and the voltage move, the matrix holds an earlier value of the
    // conductance and the stage is iterated: the rows do not show it. The
    // signals give the conductance, P / (u^2 V0^2).
    let m = model(
        json!({"end_time_s": 0.3}),
        vec![
            source(V0, 0.1, 1.0),
            load(
                json!("p"),
                json!(0.0),
                exponents(0.0, 0.0),
                json!({"operating_point": {"active_power_mw": 4.0}}),
            ),
        ],
        vec![
            json!({"type": "time_series", "name": "p", "times_s": [0.05, 0.25], "values": [4.0, 8.0],
            "interpolation": "linear"}),
        ],
    );
    let r = run_model(&m);
    let (u, p) = (
        column(&r, "S(LD_voltage_pu)"),
        column(&r, "S(LD_active_power_mw)"),
    );
    let mut worst = 0.0_f64;
    for ph in ["a", "b", "c"] {
        let (v, i) = (
            column(&r, &format!("V(b.{ph})")),
            column(&r, &format!("I(LD.{ph})")),
        );
        for k in 1..v.len() {
            let g = 1e6 * p[k] / (u[k] * V0).powi(2);
            worst = worst.max((i[k] - g * v[k]).abs() / (g * V0));
        }
    }
    println!("current against the conductance: {worst:e}");
    assert!(worst < 1e-9, "{worst:e}");
}

#[test]
fn in_a_frequency_scan_it_is_its_impedance_at_the_rated_voltage() {
    let scan = |l: Value| {
        let mut m = model(
            json!({"end_time_s": 0.02}),
            vec![source(V0, 0.1, 1.0), l],
            vec![],
        );
        m["controls"] = json!([]);
        m["frequency_scan"] =
            json!({"start_hz": 10.0, "stop_hz": 1000.0, "points": 12, "buses": ["b"]});
        let model = openkeito_model::load_str(&m.to_string()).unwrap().model;
        let mut rows: Vec<Vec<f64>> = Vec::new();
        openkeito_core::FrequencyScanner::from_model(&model)
            .unwrap()
            .run(|_, row| {
                rows.push(row.iter().map(|v| v.unwrap()).collect());
                Ok(())
            })
            .unwrap();
        rows
    };
    for q in [1.5, -1.5] {
        let a = scan(load(json!(5.0), json!(q), exponents(0.0, 0.0), json!({})));
        let b = scan(json!({"type": "three_phase_load", "name": "LD", "bus": "b",
            "rated_voltage_kv": V0 / 1e3, "rated_frequency_hz": F, "active_power_mw": 5.0,
            "reactive_power_mvar": q}));
        assert_eq!(a.len(), 12);
        for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((x - y).abs() <= 1e-10 * y.abs().max(1.0), "{x} {y}");
        }
    }
}
