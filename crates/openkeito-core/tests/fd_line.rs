//! The frequency-dependent line (`frequency_dependent_line`, format
//! "0.15").
//!
//! - Without losses (Yc = 1/Zc, P = 1) it is the `bergeron_line` without
//!   resistance: the same modes of 1, 3 and 4 conductors give the same
//!   waveforms to rounding, with and without the steady state, under both
//!   methods, with travel times of whole and of broken numbers of steps,
//!   with a switch that closes within a step, and divided into parts.
//! - With rational Yc(s) and P(s) (real poles and a pair) the open-end and
//!   loaded energization agrees with the frequency-domain solution of the
//!   same functions (a Fourier series of a long period, computed here), and
//!   the error falls with the time step.
//! - The steady state is the two-port of the fitted functions, and a run
//!   that starts on it stays there.
//! - A divided circuit gives the bits of the undivided one.

mod common;

use common::phasors::{c, Complex64, F, METHODS, W};
use common::{run_sim, Run};
use openkeito_core::Simulator;
use openkeito_model::{line_modes, LineParameters};
use serde_json::{json, Value};

fn run(model: &Value) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    let out = run_sim(sim, loaded.model.simulation.time_step_s);
    assert!(out.stats.warnings.is_empty(), "{:?}", out.stats.warnings);
    out
}

fn model(simulation: Value, components: Vec<Value>, outputs: Vec<Value>) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.15",
        "simulation": simulation,
        "components": components,
        "outputs": outputs,
    })
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (1..=n).map(|k| format!("{prefix}{k}")).collect()
}

fn series(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|row| row[k]).collect()
}

// ------------------------------------------------- lossless: bergeron_line

/// L and C per km of n conductors over the earth: an untransposed line
/// (and, for 4, a ground wire above the middle).
fn lossless_line(n: usize) -> LineParameters {
    let x: [f64; 4] = [-5.0, 0.0, 5.0, 0.0];
    let y: [f64; 4] = [14.0, 14.0, 14.0, 20.0];
    let r = [0.0125, 0.0125, 0.0125, 0.0045];
    // ln(D'/d) of the images: L = mu0/2pi P, C = 2 pi eps0 P^-1, per km.
    let mut p = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..n {
            let d = if i == j {
                r[i]
            } else {
                ((x[i] - x[j]).powi(2) + (y[i] - y[j]).powi(2)).sqrt()
            };
            let image = ((x[i] - x[j]).powi(2) + (y[i] + y[j]).powi(2)).sqrt();
            p[i][j] = (image / d).ln();
        }
    }
    let l: Vec<Vec<f64>> = p
        .iter()
        .map(|row| row.iter().map(|v| 2e-7 * v * 1000.0).collect())
        .collect();
    let eps0 = 8.854_187_8e-12;
    let c = invert(&p)
        .iter()
        .map(|row| {
            row.iter()
                .map(|v| 2.0 * std::f64::consts::PI * eps0 * v * 1000.0)
                .collect()
        })
        .collect();
    LineParameters::Matrix {
        resistance_ohm_per_km: vec![vec![0.0; n]; n],
        inductance_h_per_km: l,
        capacitance_f_per_km: c,
    }
}

fn invert(a: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let n = a.len();
    let mut m: Vec<Vec<f64>> = a.to_vec();
    let mut inv: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect())
        .collect();
    for col in 0..n {
        let p = m[col][col];
        for j in 0..n {
            m[col][j] /= p;
            inv[col][j] /= p;
        }
        for i in 0..n {
            if i != col {
                let f = m[i][col];
                for j in 0..n {
                    m[i][j] -= f * m[col][j];
                    inv[i][j] -= f * inv[col][j];
                }
            }
        }
    }
    inv
}

fn per_km_json(p: &LineParameters) -> Value {
    serde_json::to_value(p).unwrap()
}

/// The frequency-dependent line of the modes of `bergeron_line` without
/// resistance: Yc = 1/Zc, P = 1.
fn lossless_fd(
    name: &str,
    ends: [Vec<String>; 2],
    per_km: &LineParameters,
    length_km: f64,
) -> Value {
    let modes = line_modes(per_km, length_km).unwrap();
    json!({"type": "frequency_dependent_line", "name": name, "nodes": ends,
        "transform": modes.transform,
        "modes": modes.modes.iter().map(|m| json!({
            "travel_time_s": m.travel_time_s,
            "characteristic_admittance": {"constant_s": 1.0 / m.surge_impedance_ohm},
            "propagation": {"constant": 1.0}})).collect::<Vec<_>>()})
}

/// Sine sources behind resistors at the first end, a switch that closes
/// within a step to a load at the second end, the line in between.
fn lossless_circuit(n: usize, line: Value) -> Vec<Value> {
    let mut c = Vec::new();
    for k in 1..=n {
        c.push(json!({"type": "voltage_source", "name": format!("E{k}"), "nodes": [format!("e{k}"), "gnd"],
            "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F, "phase_deg": -120.0 * (k - 1) as f64}}));
        c.push(json!({"type": "resistor", "name": format!("RS{k}"), "nodes": [format!("e{k}"), format!("s{k}")],
            "resistance_ohm": 40.0 + 7.0 * k as f64}));
        c.push(
            json!({"type": "resistor", "name": format!("RL{k}"), "nodes": [format!("q{k}"), "gnd"],
            "resistance_ohm": 150.0 + 30.0 * k as f64}),
        );
        c.push(json!({"type": "switch", "name": format!("S{k}"), "nodes": [format!("r{k}"), format!("q{k}")],
            "close_time_s": 1.2345e-3 + 1e-5 * k as f64}));
    }
    c.push(line);
    c
}

fn voltages(n: usize) -> Vec<Value> {
    let mut o: Vec<Value> = names("s", n)
        .into_iter()
        .chain(names("r", n))
        .map(|node| json!({"type": "node_voltage", "node": node}))
        .collect();
    o.push(json!({"type": "branch_current", "component": "L"}));
    o
}

/// The largest difference of the voltage columns and of the current
/// columns, each relative to the largest value of its kind.
fn difference(a: &Run, b: &Run) -> (f64, f64) {
    assert_eq!(a.columns, b.columns);
    assert_eq!(a.rows.len(), b.rows.len());
    let worst = |prefix: &str| {
        let columns: Vec<usize> = (0..a.columns.len())
            .filter(|&k| a.columns[k].starts_with(prefix))
            .collect();
        assert!(!columns.is_empty(), "{:?}", a.columns);
        let scale = a
            .rows
            .iter()
            .flat_map(|r| columns.iter().map(move |&k| r[k].abs()))
            .fold(0.0, f64::max);
        a.rows
            .iter()
            .zip(&b.rows)
            .flat_map(|(ra, rb)| columns.iter().map(move |&k| (ra[k] - rb[k]).abs() / scale))
            .fold(0.0, f64::max)
    };
    (worst("V("), worst("I("))
}

#[test]
fn without_losses_it_is_the_bergeron_line() {
    for n in [1, 3, 4] {
        let per_km = lossless_line(n);
        // 30 km: travel times of about 100 us; 10 us steps (broken
        // numbers of steps) and the step that makes the slowest mode whole.
        let length = 30.0;
        let modes = line_modes(&per_km, length).unwrap();
        let slowest = modes.modes[0].travel_time_s;
        for h in [10e-6, slowest / 9.0] {
            for method in METHODS {
                for init in ["none", "steady_state"] {
                    let ends = [names("s", n), names("r", n)];
                    let simulation = json!({"time_step_s": h, "end_time_s": h * (4e-3 / h).round(), "method": method,
                        "initialization": init});
                    let bergeron = json!({"type": "bergeron_line", "name": "L", "nodes": ends,
                        "length_km": length, "per_km": per_km_json(&per_km)});
                    let fd = lossless_fd("L", ends.clone(), &per_km, length);
                    let a = run(&model(
                        simulation.clone(),
                        lossless_circuit(n, bergeron),
                        voltages(n),
                    ));
                    let b = run(&model(simulation, lossless_circuit(n, fd), voltages(n)));
                    let (v, i) = difference(&a, &b);
                    eprintln!("lossless {n} h {h:e} {method} {init}: {v:.1e} {i:.1e}");
                    assert!(
                        v < 1e-12 && i < 1e-12,
                        "{n} conductors, h {h:e}, {method}, {init}: {v:e} {i:e}"
                    );
                    assert_eq!(a.stats.events.len(), b.stats.events.len());
                }
            }
        }
    }
}

// ---------------------------------------- rational functions, the spectrum

/// Yc(s) with two real poles and a pair; P(s) with a real pole and a pair.
fn rational_mode(tau: f64) -> Value {
    json!({"travel_time_s": tau,
        "characteristic_admittance": {"constant_s": 2.5e-3,
            "poles_per_s": [-2.0e3, -1.0e5, [-5.0e4, 2.0e5]],
            "residues_s_per_s": [-0.3, -40.0, [-1.0, 0.5]]},
        "propagation": {"poles_per_s": [-3.0e5, [-3.0e5, 4.0e5]],
            "residues_per_s": [2.85e5, [1.0e4, -2.0e3]]}})
}

/// d + sum r/(s - p) (and the conjugate of a pair) of the JSON of a mode.
fn rational_at(f: &Value, constant: &str, residues: &str, s: Complex64) -> Complex64 {
    let mut v = c(f[constant].as_f64().unwrap_or(0.0), 0.0);
    let poles = f["poles_per_s"].as_array().unwrap();
    let res = f[residues].as_array().unwrap();
    for (p, r) in poles.iter().zip(res) {
        match (p.as_f64(), r.as_f64()) {
            (Some(p), Some(r)) => v += c(r, 0.0) / (s - c(p, 0.0)),
            _ => {
                let p = c(p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
                let r = c(r[0].as_f64().unwrap(), r[1].as_f64().unwrap());
                v += r / (s - p) + r.conj() / (s - p.conj());
            }
        }
    }
    v
}

const RS: f64 = 300.0;
const RL: f64 = 1000.0;
/// The source steps from 1 V to 0 at T1.
const T1: f64 = 200e-6;

fn pulse_circuit(mode: &Value, h: f64, method: &str) -> Value {
    model(
        json!({"time_step_s": h, "end_time_s": 1e-3, "method": method}),
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                "waveform": {"type": "step", "time_s": T1, "before": 1.0, "after": 0.0}}),
            json!({"type": "resistor", "name": "RS", "nodes": ["e", "s"], "resistance_ohm": RS}),
            json!({"type": "frequency_dependent_line", "name": "L", "nodes": [["s"], ["r"]],
                "transform": [[1.0]], "modes": [mode]}),
            json!({"type": "resistor", "name": "RL", "nodes": ["r", "gnd"], "resistance_ohm": RL}),
        ],
        vec![
            json!({"type": "node_voltage", "node": "r"}),
            json!({"type": "node_voltage", "node": "s"}),
        ],
    )
}

/// V(r) of `pulse_circuit` at the times `t` from the Fourier series of
/// period `period` up to `top` Hz (a Hann taper over its upper half): the
/// two-port of Yc and A = exp(-s tau) P between the source and the load.
fn spectrum_solution(mode: &Value, t: &[f64], period: f64, top: f64) -> Vec<f64> {
    pulse_solution(mode, t, period, top, 0.0, T1)
}

/// As `spectrum_solution` for a pulse of 1 V from `on` to `off`.
fn pulse_solution(mode: &Value, t: &[f64], period: f64, top: f64, on: f64, off: f64) -> Vec<f64> {
    let tau = mode["travel_time_s"].as_f64().unwrap();
    let yc_json = &mode["characteristic_admittance"];
    let p_json = &mode["propagation"];
    let count = (top * period) as usize;
    let dw = 2.0 * std::f64::consts::PI / period;
    let mut coefficients = Vec::with_capacity(count);
    for k in 1..=count {
        let w = dw * k as f64;
        let s = c(0.0, w);
        let yc = rational_at(yc_json, "constant_s", "residues_s_per_s", s);
        let a = rational_at(p_json, "constant", "residues_per_s", s)
            * Complex64::from_polar(1.0, -w * tau);
        let d = c(1.0, 0.0) - a * a;
        let (y11, y12) = (yc * (c(1.0, 0.0) + a * a) / d, -(yc * a * 2.0) / d);
        let e = (Complex64::from_polar(1.0, -w * on) - Complex64::from_polar(1.0, -w * off)) / s;
        let v0 = e / (c(1.0, 0.0) + (y11 - y12 * y12 / (y11 + 1.0 / RL)) * RS);
        let v1 = -y12 * v0 / (y11 + 1.0 / RL);
        let f = w / (2.0 * std::f64::consts::PI);
        let taper = if f < top / 2.0 {
            1.0
        } else {
            0.5 * (1.0 + (std::f64::consts::PI * (f - top / 2.0) / (top / 2.0)).cos())
        };
        coefficients.push(v1 * taper);
    }
    // The mean: the dc gain of the two-port times the area of the pulse.
    let s0 = c(0.0, 0.0);
    let yc0 = rational_at(yc_json, "constant_s", "residues_s_per_s", s0);
    let a0 = rational_at(p_json, "constant", "residues_per_s", s0);
    let d0 = c(1.0, 0.0) - a0 * a0;
    let (y11, y12) = (yc0 * (c(1.0, 0.0) + a0 * a0) / d0, -(yc0 * a0 * 2.0) / d0);
    let v0 = (off - on) / (1.0 + ((y11 - y12 * y12 / (y11 + 1.0 / RL)) * RS).re);
    let mean = (-y12 * v0 / (y11 + 1.0 / RL)).re;
    t.iter()
        .map(|&t| {
            let step = Complex64::from_polar(1.0, dw * t);
            let mut turn = step;
            let mut sum = 0.0;
            for v in &coefficients {
                sum += (v * turn).re;
                turn *= step;
            }
            (mean + 2.0 * sum) / period
        })
        .collect()
}

/// The largest difference of `got` (rows at `t`) from `expected`, over the
/// rows at the times `fronts` (to 1 ns) and over the others.
fn row_errors(got: &[f64], t: &[f64], expected: &[f64], fronts: &[f64]) -> (f64, f64) {
    let (mut at_fronts, mut rest) = (0.0_f64, 0.0_f64);
    for ((a, b), &t) in got.iter().zip(expected).zip(t) {
        let e = (a - b).abs();
        if fronts.iter().any(|f| (t - f).abs() < 1e-9) {
            at_fronts = at_fronts.max(e);
        } else {
            rest = rest.max(e);
        }
    }
    (at_fronts, rest)
}

#[test]
fn rational_functions_follow_the_frequency_domain_solution() {
    // tau = 50 us and 50.3 us (a broken number of steps); open-circuit
    // voltage of the far end about 0.45 V. Every row is compared. The
    // fronts (the step of the source at t = 0, and its switching action at
    // 200 us) reach the far end at a row when tau is whole: there the taper
    // of the reference rounds the corner (4.3e-4, whatever the step). Of
    // the other rows the error is largest next to the fronts, where the
    // delay is interpolated when tau is broken, and falls with the step.
    let steps: [f64; 3] = [1e-6, 0.5e-6, 0.25e-6];
    let finest = steps[2];
    let rows = (1e-3_f64 / finest).round() as usize;
    let times: Vec<f64> = (0..=rows).map(|k| k as f64 * finest).collect();
    // The largest error of the rows off the fronts, per step (measured:
    // 1.6e-4, 4.1e-5, 1.0e-5 whole; 6.6e-3, 2.1e-3, 3.5e-4 broken; the
    // trapezoidal rule the larger).
    for (tau, limits) in [(50e-6, [3e-4, 8e-5, 2e-5]), (50.3e-6, [1e-2, 4e-3, 7e-4])] {
        let mode = rational_mode(tau);
        let expected = spectrum_solution(&mode, &times, 4e-3, 40e6);
        let mut errors = Vec::new();
        for (h, limit) in steps.into_iter().zip(limits) {
            for method in METHODS {
                let out = run(&pulse_circuit(&mode, h, method));
                let v = series(&out, "V(r)");
                let every = (h / finest).round() as usize;
                assert_eq!(v.len(), rows / every + 1);
                let expected: Vec<f64> = expected.iter().step_by(every).copied().collect();
                for (t, s) in out.t.iter().zip(times.iter().step_by(every)) {
                    assert!((t - s).abs() < 1e-12, "{t} {s}");
                }
                let (fronts, rest) = row_errors(&v, &out.t, &expected, &[tau, T1 + tau]);
                eprintln!("tau {tau:e} h {h:e} {method}: fronts {fronts:.3e}, rest {rest:.3e}");
                if method == "2s-dirk" {
                    errors.push(rest);
                }
                // 1 % of the source voltage is the condition of #60.
                assert!(fronts < 1e-3, "tau {tau:e}, h {h:e}, {method}: {fronts:e}");
                assert!(rest < limit, "tau {tau:e}, h {h:e}, {method}: {rest:e}");
            }
        }
        // Halving the step reduces the error.
        assert!(
            errors[1] < 0.7 * errors[0] && errors[2] < 0.7 * errors[1],
            "tau {tau:e}: {errors:?}"
        );
    }
}

#[test]
fn a_switch_that_closes_within_a_step_starts_the_pulse_there() {
    // The source behind a switch that closes at 20.37 us (within a step of
    // 1 us), the pulse ends at 200 us: the solution of a pulse from 20.37 us
    // to 200 us, compared at every row. The value of f just after the
    // closing is taken back from the two solutions after it; g just after
    // it follows from that f and the states of P at the closing.
    let on = 20.37e-6;
    let tau = 50e-6;
    let mode = rational_mode(tau);
    for method in METHODS {
        let mut m = pulse_circuit(&mode, 1e-6, method);
        m["components"][1]["nodes"] = json!(["e2", "s"]);
        m["components"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "switch", "name": "S", "nodes": ["e", "e2"], "close_time_s": on}));
        let out = run(&m);
        let v = series(&out, "V(r)");
        let expected = pulse_solution(&mode, &out.t, 4e-3, 40e6, on, T1);
        let (fronts, rest) = row_errors(&v, &out.t, &expected, &[T1 + tau]);
        eprintln!("switch {method}: fronts {fronts:.3e}, rest {rest:.3e}");
        assert!(fronts < 1e-3, "{method}: {fronts:e}");
        // Measured: 6.1e-5 and 2.8e-4 (the trapezoidal rule).
        assert!(rest < 6e-4, "{method}: {rest:e}");
    }
}

// ------------------------------------------------------------ steady state

#[test]
fn the_steady_state_is_the_two_port_of_the_fitted_functions() {
    let mode = rational_mode(50.3e-6);
    for method in METHODS {
        let m = model(
            json!({"time_step_s": 1e-6, "end_time_s": 40e-3, "method": method, "initialization": "steady_state"}),
            vec![
                json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F}}),
                json!({"type": "resistor", "name": "RS", "nodes": ["e", "s"], "resistance_ohm": RS}),
                json!({"type": "frequency_dependent_line", "name": "L", "nodes": [["s"], ["r"]],
                    "transform": [[1.0]], "modes": [mode]}),
                json!({"type": "resistor", "name": "RL", "nodes": ["r", "gnd"], "resistance_ohm": RL}),
            ],
            vec![
                json!({"type": "node_voltage", "node": "r"}),
                json!({"type": "node_voltage", "node": "s"}),
                json!({"type": "branch_current", "component": "L"}),
            ],
        );
        let out = run(&m);
        // The two-port at 50 Hz, by hand.
        let s = c(0.0, W);
        let yc = rational_at(
            &mode["characteristic_admittance"],
            "constant_s",
            "residues_s_per_s",
            s,
        );
        let a = rational_at(&mode["propagation"], "constant", "residues_per_s", s)
            * Complex64::from_polar(1.0, -W * 50.3e-6);
        let d = c(1.0, 0.0) - a * a;
        let (y11, y12) = (yc * (c(1.0, 0.0) + a * a) / d, -(yc * a * 2.0) / d);
        // Sine source of amplitude 100 = cosine reference phasor at -90 deg.
        let e = Complex64::from_polar(100.0 / 2f64.sqrt(), -std::f64::consts::FRAC_PI_2);
        let v0 = e / (c(1.0, 0.0) + (y11 - y12 * y12 / (y11 + 1.0 / RL)) * RS);
        let v1 = -y12 * v0 / (y11 + 1.0 / RL);
        for (name, expected) in [("V(s)", v0), ("V(r)", v1)] {
            let got = out.steady(name);
            assert!(
                (got - expected).norm() < 1e-12 * expected.norm(),
                "{name}: {got} {expected}"
            );
        }
        let i0 = out.steady("I(L.0.1)");
        assert!((i0 - (e - v0) / RS).norm() < 1e-12 * i0.norm(), "{i0}");
        // The run stays on the steady state.
        for (name, phasor) in [("V(s)", v0), ("V(r)", v1)] {
            let k = out.col(name);
            let worst = out
                .rows
                .iter()
                .zip(&out.t)
                .map(|(row, &t)| {
                    let expected = (phasor * Complex64::from_polar(2f64.sqrt(), W * t)).re;
                    (row[k] - expected).abs()
                })
                .fold(0.0, f64::max);
            eprintln!("steady {method} {name}: {:.3e}", worst / phasor.norm());
            // Measured: up to 2.23e-8 (V(r), the trapezoidal rule).
            assert!(worst < 5e-8 * phasor.norm(), "{method} {name}: {worst:e}");
        }
    }
}

// ------------------------------------------------------------------ parts

#[test]
fn a_divided_circuit_gives_the_bits_of_the_undivided_one() {
    // Two lines in series, a source and loads: divided at the lines into
    // three parts, on one thread and on three.
    let mode = rational_mode(50.3e-6);
    let line = |name: &str, from: &str, to: &str| {
        json!({"type": "frequency_dependent_line", "name": name, "nodes": [[from], [to]],
            "transform": [[1.0]], "modes": [mode]})
    };
    for method in METHODS {
        let runs: Vec<Run> = [("off", 1), ("every_line", 1), ("every_line", 3)]
            .iter()
            .map(|(partitioning, threads)| {
                run(&model(
                    json!({"time_step_s": 1e-6, "end_time_s": 2e-3, "method": method,
                        "partitioning": partitioning, "threads": threads}),
                    vec![
                        json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                            "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F}}),
                        json!({"type": "resistor", "name": "RS", "nodes": ["e", "a"], "resistance_ohm": RS}),
                        line("L1", "a", "b"),
                        json!({"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 2000.0}),
                        json!({"type": "switch", "name": "S", "nodes": ["b", "b2"], "close_time_s": 0.3333e-3}),
                        line("L2", "b2", "c"),
                        json!({"type": "resistor", "name": "RL", "nodes": ["c", "gnd"], "resistance_ohm": RL}),
                    ],
                    vec![json!({"type": "node_voltage", "node": "c"}), json!({"type": "node_voltage", "node": "b"}),
                        json!({"type": "branch_current", "component": "L1"}),
                        json!({"type": "branch_current", "component": "L2"})],
                ))
            })
            .collect();
        let bits = |r: &Run| -> Vec<u64> { r.rows.iter().flatten().map(|v| v.to_bits()).collect() };
        assert!(runs[1].stats.parts > 1, "divided: {}", runs[1].stats.parts);
        assert_eq!(bits(&runs[0]), bits(&runs[1]), "{method}");
        assert_eq!(bits(&runs[0]), bits(&runs[2]), "{method}");
    }
}
