//! The shaft of several masses of a synchronous machine (format "0.20"):
//! the free shaft against the exact solution of its linear equations, its
//! natural frequencies against the closed form and against the first
//! benchmark of subsynchronous resonance, the steady state that the shares of
//! the torque twist, a stiff shaft against a rigid one, and the bits of a
//! divided circuit, of a frequency scan and of a model without a shaft.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, run_sim, Run};
use openkeito_core::{FrequencyScanner, Simulator};
use openkeito_model::Severity;
use serde_json::{json, Value};

fn column(run: &Run, name: &str) -> Vec<f64> {
    let signal = format!("S({name})");
    let k = run
        .columns
        .iter()
        .position(|n| n == name || *n == signal)
        .unwrap_or_else(|| panic!("no column {name} among {:?}", run.columns));
    run.rows.iter().map(|r| r[k]).collect()
}

fn largest(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |m, x| m.max(x.abs()))
}

fn codes(model: &Value, severity: Severity) -> Vec<&'static str> {
    diagnostics(model)
        .iter()
        .filter(|d| d.severity == severity)
        .map(|d| d.code)
        .collect()
}

/// The shaft of the first benchmark model of subsynchronous resonance (IEEE
/// SSR Task Force, 1977, Table III): six masses HP, IP, LPA, LPB, the
/// generator and the exciter, H in s, K in per unit torque per radian on
/// 377 rad, that is per electrical radian at 60 Hz, and the shares of the
/// torque of the turbines 0.30, 0.26, 0.22 and 0.22. The H of the generator
/// mass is that of the machine (0.868495 s).
fn benchmark_shaft() -> Value {
    json!({
        "masses": [
            {"name": "HP", "inertia_h_s": 0.092897, "torque_share": 0.30},
            {"name": "IP", "inertia_h_s": 0.155589, "torque_share": 0.26},
            {"name": "LPA", "inertia_h_s": 0.858670, "torque_share": 0.22},
            {"name": "LPB", "inertia_h_s": 0.884215, "torque_share": 0.22},
            {"name": "GEN"},
            {"name": "EXC", "inertia_h_s": 0.0342165}
        ],
        "stiffness_pu_per_electrical_rad": [19.303, 34.929, 52.038, 70.858, 2.822]
    })
}
/// The rated frequency of the runs with that shaft.
const FREQUENCY_HZ: f64 = 60.0;
const GENERATOR_H: f64 = 0.868495;
/// The masses, the generator among them (the fifth).
const MASSES: usize = 6;
const GENERATOR: usize = 4;
const INERTIA: [f64; MASSES] = [
    0.092897,
    0.155589,
    0.858670,
    0.884215,
    GENERATOR_H,
    0.0342165,
];
const SHARE: [f64; MASSES] = [0.30, 0.26, 0.22, 0.22, 0.0, 0.0];
const STIFFNESS: [f64; MASSES - 1] = [19.303, 34.929, 52.038, 70.858, 2.822];
/// Its natural frequencies at 60 Hz (an independent computation of the
/// eigenvalues, to five digits); modes 1 to 4 of Table IV of the benchmark are
/// 15.71, 20.21, 25.55 and 32.28 Hz.
const MODES_HZ: [f64; MASSES - 1] = [15.712, 20.211, 25.547, 32.285, 47.456];

/// The generator of Kundur's examples 3.1 and 3.2 (555 MVA, 24 kV) at
/// `frequency_hz` with the inertia `h` and the fields `extra`.
fn machine(frequency_hz: f64, h: f64, extra: Value) -> Value {
    let mut c = json!({
        "type": "synchronous_machine", "name": "G1", "bus": "b1",
        "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": frequency_hz,
        "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.3, "xq_transient_pu": 0.65,
        "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.003,
        "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
        "tq0_subtransient_s": 0.07, "inertia_h_s": h, "damping_pu": 0.0,
    });
    for (k, v) in extra.as_object().expect("an object") {
        c[k] = v.clone();
    }
    c
}

/// Measurement blocks and outputs of the signals `names` of "G1".
fn signals(names: &[String]) -> (Vec<Value>, Vec<Value>) {
    let controls = names
        .iter()
        .map(|n| {
            json!({"type": "measurement", "name": n,
                   "quantity": {"type": "component_signal", "component": "G1", "signal": n}})
        })
        .collect();
    let outputs = names
        .iter()
        .map(|n| json!({"type": "signal", "signal": n}))
        .collect();
    (controls, outputs)
}

fn shaft_signals(masses: usize) -> Vec<String> {
    let mut v: Vec<String> = (1..=masses)
        .map(|k| format!("shaft_speed_{k}_pu"))
        .collect();
    v.extend((1..=masses).map(|k| format!("shaft_angle_{k}_rad")));
    v.extend((1..masses).map(|k| format!("shaft_torque_{k}_pu")));
    v
}

// ---------------------------------------------------------------------------
// The free shaft.

/// The machine without field and without load (its terminals on 1e9 ohm),
/// so Te = 0 to rounding, with the shaft of the benchmark and the mechanical
/// torque stepped from 0 to 0.5 at 0.1 s.
fn free_shaft(method: &str, h: f64, end: f64) -> Run {
    let mut names = shaft_signals(MASSES);
    names.push("mechanical_torque_pu".into());
    names.push("electrical_torque_pu".into());
    let (mut controls, outputs) = signals(&names);
    controls.push(json!({"type": "constant", "name": "efd", "value": 0.0}));
    controls
        .push(json!({"type": "step", "name": "tm", "time_s": 0.1, "before": 0.0, "after": 0.5}));
    let mut components = vec![machine(
        FREQUENCY_HZ,
        GENERATOR_H,
        json!({"shaft": benchmark_shaft(), "field_voltage_signal": "efd", "mechanical_torque_signal": "tm",
               "operating_point": {"voltage_pu": 1e-9}}),
    )];
    for p in ["a", "b", "c"] {
        components.push(json!({"type": "resistor", "name": format!("R{p}"),
                               "nodes": [format!("b1.{p}"), "gnd"], "resistance_ohm": 1e9}));
    }
    run_model(&json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method},
        "components": components,
        "controls": controls,
        "outputs": outputs,
    }))
}

/// The derivatives of the speeds and the angles of a free shaft.
type State = [f64; 2 * MASSES];

fn shaft_derivative(y: &State, tm: f64, omega0: f64) -> State {
    let mut f = [0.0; 2 * MASSES];
    let torque = |k: usize| STIFFNESS[k] * (y[MASSES + k] - y[MASSES + k + 1]);
    for i in 0..MASSES {
        let left = if i > 0 { torque(i - 1) } else { 0.0 };
        let right = if i < MASSES - 1 { torque(i) } else { 0.0 };
        f[i] = (SHARE[i] * tm + left - right) / (2.0 * INERTIA[i]);
        f[MASSES + i] = omega0 * (y[i] - 1.0);
    }
    f
}

/// The exact solution of the free shaft for the mechanical torque that the
/// run applied: a straight line between its values at the grid points (the
/// machine follows a signal so). Classical Runge-Kutta with 40 steps per
/// time step: its error, (w h / 40)^4 of the fastest mode, is below 1e-14.
fn free_shaft_reference(run: &Run) -> Vec<State> {
    let omega0 = 2.0 * PI * FREQUENCY_HZ;
    let tm = column(run, "mechanical_torque_pu");
    let mut y = [0.0; 2 * MASSES];
    y[..MASSES].fill(1.0);
    let mut out = vec![y];
    let substeps = 40;
    for n in 1..run.t.len() {
        let (t0, t1) = (run.t[n - 1], run.t[n]);
        let dt = (t1 - t0) / substeps as f64;
        let input = |t: f64| tm[n - 1] + (tm[n] - tm[n - 1]) * (t - t0) / (t1 - t0);
        for s in 0..substeps {
            let t = t0 + s as f64 * dt;
            let add = |y: &State, k: &State, c: f64| {
                let mut z = *y;
                for i in 0..2 * MASSES {
                    z[i] += c * k[i];
                }
                z
            };
            let k1 = shaft_derivative(&y, input(t), omega0);
            let k2 = shaft_derivative(&add(&y, &k1, 0.5 * dt), input(t + 0.5 * dt), omega0);
            let k3 = shaft_derivative(&add(&y, &k2, 0.5 * dt), input(t + 0.5 * dt), omega0);
            let k4 = shaft_derivative(&add(&y, &k3, dt), input(t + dt), omega0);
            for i in 0..2 * MASSES {
                y[i] += dt / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
            }
        }
        out.push(y);
    }
    out
}

/// The largest error of the shaft torques and the speeds of a run of the
/// free shaft, over the largest absolute value of each column of the
/// reference.
fn free_shaft_error(run: &Run) -> f64 {
    assert!(largest(&column(run, "electrical_torque_pu")) < 1e-12);
    let reference = free_shaft_reference(run);
    let mut worst = 0.0_f64;
    for k in 0..MASSES - 1 {
        let got = column(run, &format!("shaft_torque_{}_pu", k + 1));
        let exact: Vec<f64> = reference
            .iter()
            .map(|y| STIFFNESS[k] * (y[MASSES + k] - y[MASSES + k + 1]))
            .collect();
        let e = got
            .iter()
            .zip(&exact)
            .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
        worst = worst.max(e / largest(&exact));
    }
    for i in 0..MASSES {
        let got = column(run, &format!("shaft_speed_{}_pu", i + 1));
        let exact: Vec<f64> = reference.iter().map(|y| y[i]).collect();
        let e = got
            .iter()
            .zip(&exact)
            .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
        worst = worst.max(e / largest(&exact));
    }
    worst
}

#[test]
fn a_free_shaft_follows_the_exact_solution_to_second_order() {
    // The torsional oscillations that a step of Tm excites. The shortening
    // of the frequencies accumulates as a phase error over the second, of
    // second order in the time step.
    for (method, bound) in [("trapezoidal", 3e-3), ("2s-dirk", 1.5e-3)] {
        let coarse = free_shaft_error(&free_shaft(method, 1e-4, 1.0));
        let fine = free_shaft_error(&free_shaft(method, 5e-5, 1.0));
        println!(
            "free shaft {method}: {coarse:.3e} (100 us), {fine:.3e} (50 us), ratio {:.2}",
            coarse / fine
        );
        assert!(coarse < bound, "{method}: {coarse:e}");
        assert!(coarse / fine >= 3.5, "{method}: {coarse:e} {fine:e}");
    }
}

/// Solves the n x n system a x = b by Gaussian elimination with pivoting.
fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n)
            .max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))
            .unwrap();
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            for k in c..n {
                a[r][k] -= f * a[c][k];
            }
            b[r] -= f * b[c];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    x
}

/// The sum of the squared residuals of the least-squares fit of the series
/// `data` (each over the times `t`) by a constant and sines of the angular
/// frequencies `omega`, each series with its own coefficients.
fn residual(t: &[f64], data: &[Vec<f64>], omega: &[f64]) -> f64 {
    let m = 1 + 2 * omega.len();
    let basis = |t: f64| {
        let mut v = vec![1.0];
        for w in omega {
            v.push((w * t).cos());
            v.push((w * t).sin());
        }
        v
    };
    let rows: Vec<Vec<f64>> = t.iter().map(|t| basis(*t)).collect();
    let mut normal = vec![vec![0.0; m]; m];
    for r in &rows {
        for i in 0..m {
            for j in 0..m {
                normal[i][j] += r[i] * r[j];
            }
        }
    }
    let mut total = 0.0;
    for y in data {
        let mut rhs = vec![0.0; m];
        for (r, v) in rows.iter().zip(y) {
            for i in 0..m {
                rhs[i] += r[i] * v;
            }
        }
        let c = solve_linear(normal.clone(), rhs);
        for (r, v) in rows.iter().zip(y) {
            let fit: f64 = r.iter().zip(&c).map(|(a, b)| a * b).sum();
            total += (v - fit) * (v - fit);
        }
    }
    total
}

/// The frequencies in Hz that fit `data` best in the least-squares sense,
/// from `start` (Gauss-Newton on the residual, by its gradient and Hessian
/// from differences).
fn fitted_frequencies(t: &[f64], data: &[Vec<f64>], start: &[f64]) -> Vec<f64> {
    let mut w: Vec<f64> = start.iter().map(|f| 2.0 * PI * f).collect();
    let n = w.len();
    for _ in 0..8 {
        let d = 1e-4;
        let base = residual(t, data, &w);
        let shifted = |i: usize, a: f64, j: usize, b: f64| {
            let mut v = w.clone();
            v[i] += a;
            v[j] += b;
            residual(t, data, &v)
        };
        let mut gradient = vec![0.0; n];
        let mut hessian = vec![vec![0.0; n]; n];
        for i in 0..n {
            let (plus, minus) = (shifted(i, d, i, 0.0), shifted(i, -d, i, 0.0));
            gradient[i] = (plus - minus) / (2.0 * d);
            hessian[i][i] = (plus - 2.0 * base + minus) / (d * d);
            for j in 0..i {
                let v = (shifted(i, d, j, d) - shifted(i, d, j, -d) - shifted(i, -d, j, d)
                    + shifted(i, -d, j, -d))
                    / (4.0 * d * d);
                hessian[i][j] = v;
                hessian[j][i] = v;
            }
        }
        let step = solve_linear(hessian, gradient);
        for i in 0..n {
            w[i] -= step[i];
        }
        if step.iter().all(|s| s.abs() < 1e-9) {
            break;
        }
    }
    w.iter().map(|w| w / (2.0 * PI)).collect()
}

#[test]
fn the_natural_frequencies_are_the_closed_form() {
    // The closed form f = sqrt(w0 eig((2H)^-1 K)) / (2 pi), and the
    // frequencies of the oscillations of the run fitted by least squares to
    // the five shaft torques after the step, against it within 0.1 % (each
    // method shortens them by the phase of its stability function on the
    // imaginary axis: the trapezoidal rule by (2/h) atan(w h / 2)).
    let shaft: openkeito_model::Shaft = serde_json::from_value(benchmark_shaft()).unwrap();
    let closed = shaft
        .natural_frequencies_hz(FREQUENCY_HZ, GENERATOR_H)
        .unwrap();
    println!("closed form {closed:?}");
    assert_eq!(closed.len(), MODES_HZ.len());
    for (f, p) in closed.iter().zip(MODES_HZ) {
        assert!((f / p - 1.0).abs() < 1e-4, "{f} {p}");
    }
    // The phase of the stability function R(i w h) of each method over w h,
    // less 1: the relative shortening of an undamped oscillation.
    let shortening = |method: &str, f: f64| {
        let x = 2.0 * PI * f * 1e-4;
        let phase = if method == "trapezoidal" {
            2.0 * (x / 2.0).atan()
        } else {
            let g = 1.0 - 1.0 / 2.0_f64.sqrt();
            ((1.0 - 2.0 * g) * x).atan() + 2.0 * (g * x).atan()
        };
        phase / x - 1.0
    };
    for method in ["trapezoidal", "2s-dirk"] {
        let run = free_shaft(method, 1e-4, 2.0);
        let keep: Vec<usize> = (0..run.t.len())
            .filter(|&n| run.t[n] >= 0.2 && n % 4 == 0)
            .collect();
        let t: Vec<f64> = keep.iter().map(|&n| run.t[n]).collect();
        let data: Vec<Vec<f64>> = (1..MASSES)
            .map(|k| {
                let c = column(&run, &format!("shaft_torque_{k}_pu"));
                keep.iter().map(|&n| c[n]).collect()
            })
            .collect();
        let fitted = fitted_frequencies(&t, &data, &closed);
        for (f, c) in fitted.iter().zip(&closed) {
            let e = f / c - 1.0;
            println!(
                "{method}: {f:.6} Hz against {c:.6}: {e:.3e} (shortening of the {method} {:.3e})",
                shortening(method, *c)
            );
            assert!(e.abs() < 1e-3, "{method}: {f} {c}");
        }
    }
}

#[test]
fn the_first_benchmark_has_the_frequencies_of_its_table() {
    // The constants of Table III of the first benchmark model give the
    // natural frequencies of modes 1 to 4 of its Table IV within 0.1 % (mode
    // 5 is not in the table).
    let shaft: openkeito_model::Shaft = serde_json::from_value(benchmark_shaft()).unwrap();
    let f = shaft
        .natural_frequencies_hz(FREQUENCY_HZ, GENERATOR_H)
        .unwrap();
    println!("first benchmark: {f:?}");
    for (f, table) in f.iter().zip([15.71, 20.21, 25.55, 32.28]) {
        assert!((f / table - 1.0).abs() < 1e-3, "{f} {table}");
    }
    assert_eq!(f.len(), 5);
}

// ---------------------------------------------------------------------------
// The machine on a network.

/// The machine of rating 555 MVA, 24 kV at 60 Hz against an infinite bus
/// through 0.003 + j0.3 per unit, delivering 0.9 + j0.18 per unit at 1 per
/// unit (the voltage of the infinite bus is that of this power flow), with
/// the components `more` and the outputs of `names`.
fn on_infinite_bus(
    method: &str,
    h: f64,
    end: f64,
    machine_extra: Value,
    more: Vec<Value>,
    names: &[String],
) -> Value {
    let z_base = 24.0 * 24.0 / 555.0;
    let (controls, mut outputs) = signals(names);
    outputs.push(json!({"type": "branch_current", "component": "G1"}));
    let mut extra = json!({"operating_point": {"active_power_mw": 499.5,
        "reactive_power_mvar": 99.9, "voltage_pu": 1.0, "angle_deg": 0.0}});
    for (k, v) in machine_extra.as_object().expect("an object") {
        extra[k] = v.clone();
    }
    // V_inf = V - Z I with V = 1, I = 0.9 - j0.18 per unit.
    let (r, x, p, q) = (0.003, 0.3, 0.9, 0.18);
    let (re, im) = (1.0 - (r * p + x * q), -(x * p - r * q));
    let mut components = vec![
        machine(FREQUENCY_HZ, GENERATOR_H, extra),
        json!({"type": "coupled_rl", "name": "LINE", "buses": ["b1", "inf"],
               "impedance": {"type": "sequence", "r1_ohm": 0.003 * z_base,
                             "l1_h": 0.3 * z_base / (2.0 * PI * FREQUENCY_HZ),
                             "r0_ohm": 0.009 * z_base, "l0_h": 0.9 * z_base / (2.0 * PI * FREQUENCY_HZ)}}),
        json!({"type": "three_phase_source", "name": "INF", "bus": "inf",
               "line_voltage_rms_v": 24000.0 * f64::hypot(re, im), "frequency_hz": FREQUENCY_HZ,
               "angle_deg": im.atan2(re).to_degrees()}),
    ];
    components.extend(more);
    json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                       "initialization": "steady_state"},
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

#[test]
fn the_steady_state_twists_the_shaft_by_the_shares_of_the_torque() {
    // Every mass at rated speed, section k carrying Tm (s_1 + .. + s_k),
    // less Te = Tm past the generator (the section to the exciter carries
    // nothing), and the run stays there, with the operating point taken from
    // the phasor solution and from the operating point of the machine.
    let mut names = shaft_signals(MASSES);
    names.extend(["initial_mechanical_torque_pu", "speed_pu", "angle_rad"].map(String::from));
    for (init, extra) in [
        ("phasor", json!({"shaft": benchmark_shaft()})),
        (
            "operating_point",
            json!({"shaft": benchmark_shaft(), "initialization": "operating_point"}),
        ),
    ] {
        for method in ["2s-dirk", "trapezoidal"] {
            let run = run_model(&on_infinite_bus(
                method,
                1e-4,
                1.0,
                extra.clone(),
                vec![],
                &names,
            ));
            assert!(
                run.stats.warnings.iter().all(|w| w.code != "W220"),
                "{init} {method}: {:?}",
                run.stats.warnings
            );
            let tm = column(&run, "initial_mechanical_torque_pu")[0];
            assert!(tm > 0.85 && tm < 0.95, "{tm}");
            let mut carried = 0.0;
            let mut worst = 0.0_f64;
            for (k, share) in SHARE.iter().take(MASSES - 1).enumerate() {
                carried += share;
                let expected = if k < GENERATOR {
                    carried * tm
                } else {
                    (carried - 1.0) * tm
                };
                let c = column(&run, &format!("shaft_torque_{}_pu", k + 1));
                assert!(
                    (c[0] - expected).abs() < 1e-12,
                    "{init} {method} {k}: {} {expected}",
                    c[0]
                );
                worst = worst.max(c.iter().fold(0.0_f64, |m, v| m.max((v - c[0]).abs())));
            }
            let mut speed = 0.0_f64;
            for i in 1..=MASSES {
                let c = column(&run, &format!("shaft_speed_{i}_pu"));
                speed = speed.max(c.iter().fold(0.0_f64, |m, v| m.max((v - 1.0).abs())));
            }
            let generator = GENERATOR + 1;
            assert_eq!(
                column(&run, "speed_pu"),
                column(&run, &format!("shaft_speed_{generator}_pu")),
                "the generator mass"
            );
            assert_eq!(
                column(&run, "angle_rad"),
                column(&run, &format!("shaft_angle_{generator}_rad"))
            );
            println!(
                "steady {init} {method}: shaft torques move by {worst:.3e}, speeds by {speed:.3e}"
            );
            // What is left is the error of the integration of the stator and
            // the line, of the order (w0 h)^2, as for the rigid shaft
            // (`synchronous_machine.rs`).
            let order = (2.0 * PI * FREQUENCY_HZ * 1e-4_f64).powi(2);
            assert!(
                worst < 0.5 * order * tm && speed < 0.01 * order,
                "{init} {method}: {worst:e} {speed:e}"
            );
        }
    }
}

/// A three-phase fault at the terminals of the machine at 0.1 s, cleared at
/// 0.17 s.
fn fault(start: f64) -> Value {
    json!({"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
           "fault_resistance_ohm": 1e-3, "start_time_s": start, "clear_time_s": start + 0.07})
}

#[test]
fn a_stiff_shaft_moves_as_the_rigid_one() {
    // Two masses joined by K = 1e4 per unit per electrical radian (a
    // spring mode near 295 Hz) and the rigid shaft of the same total inertia
    // through a fault: they differ by what the spring mode adds.
    let names: Vec<String> = ["speed_pu", "angle_rad"].map(String::from).to_vec();
    let total = 1.5 + GENERATOR_H;
    let stiff = json!({"shaft": {"masses": [{"inertia_h_s": 1.5, "torque_share": 1.0}, {}],
                                 "stiffness_pu_per_electrical_rad": [1e4]}});
    let rigid_model = |extra: Value| {
        let mut m = on_infinite_bus("2s-dirk", 5e-5, 1.0, extra, vec![fault(0.1)], &names);
        m["components"][0]["inertia_h_s"] = json!(total);
        m
    };
    let rigid = run_model(&rigid_model(json!({})));
    let mut shafted = on_infinite_bus("2s-dirk", 5e-5, 1.0, stiff, vec![fault(0.1)], &names);
    shafted["components"][0]["inertia_h_s"] = json!(GENERATOR_H);
    assert!(
        !codes(&shafted, Severity::Warning).contains(&"W281"),
        "{:?}",
        codes(&shafted, Severity::Warning)
    );
    let stiff = run_model(&shafted);
    let i_base = (2.0_f64 / 3.0).sqrt() * 555e6 / 24e3;
    for name in ["speed_pu", "angle_rad", "I(G1.a)", "I(G1.b)", "I(G1.c)"] {
        let scale = if name.starts_with('I') { i_base } else { 1.0 };
        let (a, b) = (column(&stiff, name), column(&rigid, name));
        let d = a
            .iter()
            .zip(&b)
            .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()))
            / scale;
        println!("stiff against rigid: {name} {d:.3e}");
        assert!(d < 1e-3, "{name}: {d:e}");
    }
}

#[test]
fn a_fault_at_the_start_keeps_the_initial_signals_and_runs() {
    // The stages of negligible length at t = 0+ keep the signals of the
    // initial state, and the run through a fault from t = 0 completes.
    let names = shaft_signals(MASSES);
    let model = on_infinite_bus(
        "2s-dirk",
        1e-4,
        0.3,
        json!({"shaft": benchmark_shaft()}),
        vec![fault(0.0)],
        &names,
    );
    let mut quiet = model.clone();
    quiet["components"].as_array_mut().unwrap().pop();
    let (a, b) = (run_model(&model), run_model(&quiet));
    for name in &names {
        assert_eq!(column(&a, name)[0], column(&b, name)[0], "{name}");
    }
    let torque = column(&a, "shaft_torque_4_pu");
    assert!(
        largest(&torque) > 2.0 * torque[0].abs(),
        "{}",
        largest(&torque)
    );
}

#[test]
fn a_divided_circuit_gives_the_same_bits_on_one_thread_and_on_three() {
    // The machine and its shaft in one part, the source in the other.
    let names = shaft_signals(MASSES);
    for method in ["2s-dirk", "trapezoidal"] {
        let mut model = on_infinite_bus(
            method,
            5e-5,
            0.3,
            json!({"shaft": benchmark_shaft()}),
            vec![fault(0.1)],
            &names,
        );
        model["components"][1] = json!({"type": "bergeron_line", "name": "LINE",
            "buses": ["b1", "inf"], "length_km": 50.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                       "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3,
                       "c0_f_per_km": 7e-9}});
        model["simulation"]["partitioning"] = json!("every_line");
        let run = |threads: usize| {
            let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            run_sim(sim, loaded.model.simulation.time_step_s)
        };
        let (one, three) = (run(1), run(3));
        assert!(one.stats.parts > 1);
        assert!(three.stats.threads > 1, "{}", three.stats.threads);
        assert_eq!(one.rows, three.rows, "{method}");
    }
}

#[test]
fn a_frequency_scan_does_not_see_the_shaft() {
    // The scan takes the machine as ra + j x'' with or without a shaft.
    let scan = |extra: Value| {
        let mut m = on_infinite_bus("2s-dirk", 1e-4, 0.1, extra, vec![], &[]);
        m["frequency_scan"] = json!({"frequencies_hz": [10.0, 50.0, 120.0], "nodes": ["b1.a"]});
        let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
        let scanner = FrequencyScanner::from_model(&loaded.model).expect("scan builds");
        let mut rows = Vec::new();
        scanner
            .run(|f, v| {
                rows.push((f, v.to_vec()));
                Ok(())
            })
            .unwrap();
        rows
    };
    let with = scan(json!({"shaft": benchmark_shaft()}));
    assert_eq!(with.len(), 3);
    assert_eq!(format!("{with:?}"), format!("{:?}", scan(json!({}))));
}

// ---------------------------------------------------------------------------
// Validation and signals.

fn with_shaft(shaft: Value, version: &str, h: f64) -> Value {
    let mut m = on_infinite_bus("2s-dirk", h, 0.1, json!({"shaft": shaft}), vec![], &[]);
    m["version"] = json!(version);
    m
}

#[test]
fn a_shaft_that_does_not_validate_gives_e283() {
    let ok = benchmark_shaft();
    assert!(codes(&with_shaft(ok.clone(), "0.20", 1e-4), Severity::Error).is_empty());
    assert_eq!(
        codes(&with_shaft(ok.clone(), "0.19", 1e-4), Severity::Error),
        ["E102"]
    );
    let changed = |f: &dyn Fn(&mut Value)| {
        let mut s = ok.clone();
        f(&mut s);
        codes(&with_shaft(s, "0.20", 1e-4), Severity::Error)
    };
    // No generator mass, two of them; one mass; nine masses.
    assert_eq!(
        changed(&|s| s["masses"][4]["inertia_h_s"] = json!(1.0)),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["masses"][0] = json!({"name": "HP"})),
        ["E283", "E283"]
    );
    assert_eq!(
        changed(&|s| {
            s["masses"] = json!([{}]);
            s["stiffness_pu_per_electrical_rad"] = json!([]);
        }),
        // and its shares add up to 0
        ["E283", "E283"]
    );
    assert!(changed(&|s| {
        let mut masses = vec![json!({"inertia_h_s": 0.1, "torque_share": 0.125}); 8];
        masses.push(json!({}));
        s["masses"] = json!(masses);
        s["stiffness_pu_per_electrical_rad"] = json!(vec![10.0; 8]);
    })
    .contains(&"E283"));
    // Values out of range, counts of sections, shares that do not add up.
    assert_eq!(
        changed(&|s| s["masses"][1]["inertia_h_s"] = json!(0.0)),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["masses"][1]["damping_pu"] = json!(-1.0)),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["masses"][4]["damping_pu"] = json!(0.1)),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["stiffness_pu_per_electrical_rad"][2] = json!(0.0)),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["stiffness_pu_per_electrical_rad"] = json!([1.0, 2.0])),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["mutual_damping_pu"] = json!([0.0, 0.0])),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["mutual_damping_pu"] = json!([0.0, 0.1, -0.1, 0.0, 0.0])),
        ["E283"]
    );
    assert_eq!(
        changed(&|s| s["masses"][0]["torque_share"] = json!(0.31)),
        ["E283"]
    );
    assert!(changed(&|s| s["masses"][0]["torque_share"] = json!(0.30 + 5e-10)).is_empty());
    // A generator mass with a share, mutual damping: valid.
    assert!(changed(&|s| {
        s["masses"][0]["torque_share"] = json!(0.25);
        s["masses"][4]["torque_share"] = json!(0.05);
        s["mutual_damping_pu"] = json!([0.1, 0.1, 0.1, 0.1, 0.1]);
    })
    .is_empty());
}

#[test]
fn w281_warns_of_a_time_step_long_for_the_torsional_modes() {
    // The highest mode of the shaft of the benchmark is 47.46 Hz: f h = 0.0047 at
    // 100 us, 0.024 at 500 us.
    assert!(!codes(
        &with_shaft(benchmark_shaft(), "0.20", 1e-4),
        Severity::Warning
    )
    .contains(&"W281"));
    assert!(codes(
        &with_shaft(benchmark_shaft(), "0.20", 5e-4),
        Severity::Warning
    )
    .contains(&"W281"));
}

#[test]
fn the_signals_of_a_shaft_are_those_of_its_masses() {
    // A machine without a shaft offers its 15 signals as before; one with a
    // shaft of n masses also n speeds, n angles and n - 1 torques, and a
    // signal of a mass that it does not have is E244.
    let offers = |m: &Value| {
        let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
        loaded.model.components[0].signal_names().len()
    };
    let rigid = on_infinite_bus("2s-dirk", 1e-4, 0.1, json!({}), vec![], &[]);
    assert_eq!(offers(&rigid), 15);
    assert_eq!(
        offers(&with_shaft(benchmark_shaft(), "0.20", 1e-4)),
        15 + 6 + 6 + 5
    );
    let names = vec!["shaft_speed_7_pu".to_string()];
    let m = on_infinite_bus(
        "2s-dirk",
        1e-4,
        0.1,
        json!({"shaft": benchmark_shaft()}),
        vec![],
        &names,
    );
    assert_eq!(codes(&m, Severity::Error), ["E244"]);
    let m = on_infinite_bus("2s-dirk", 1e-4, 0.1, json!({}), vec![], &names);
    assert_eq!(codes(&m, Severity::Error), ["E244"]);
}
