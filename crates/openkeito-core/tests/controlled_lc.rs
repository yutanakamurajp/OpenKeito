//! `controlled_inductor` and `controlled_capacitor` (format "0.19"): values
//! that a control signal gives at the grid points and that move in a straight
//! line within the step, one step late. Against closed forms for both kept
//! quantities, the energy each one exchanges with the controls, the bits of
//! the fixed elements for a constant signal, steps of a thousand, the phasor
//! solutions, divided circuits and the checks.

mod common;

use common::{diagnostics, run_model, run_sim, Run};
use openkeito_core::{Complex64, FrequencyScanner, Simulator};
use openkeito_model::Severity;
use serde_json::{json, Value};

fn column(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|r| r[k]).collect()
}

fn largest(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |m, x| m.max(x.abs()))
}

/// A value joined by straight lines between the points `(t, value)`, held
/// before the first and after the last.
#[derive(Clone)]
struct Joined(Vec<(f64, f64)>);

impl Joined {
    fn at(&self, t: f64) -> f64 {
        let p = &self.0;
        if t <= p[0].0 {
            return p[0].1;
        }
        for w in p.windows(2) {
            if t <= w[1].0 {
                let f = (t - w[0].0) / (w[1].0 - w[0].0);
                return w[0].1 + f * (w[1].1 - w[0].1);
            }
        }
        p[p.len() - 1].1
    }

    /// What the circuit sees of a signal with these points: its values at
    /// the grid points k h, joined by straight lines and one step late.
    fn delayed(&self, h: f64, end: f64) -> Joined {
        let n = (end / h).round() as usize + 1;
        let mut points = vec![(0.0, self.at(0.0))];
        points.extend((0..n).map(|k| ((k + 1) as f64 * h, self.at(k as f64 * h))));
        Joined(points)
    }
}

/// The exact solution of a source `e` (V) behind `r` (ohm) across the
/// controlled element, whose value moves along `value` (straight pieces):
/// the current of an inductor or the voltage of a capacitor at the times
/// `at`, from 0 at t = 0. With straight pieces the equations have closed
/// forms. For the inductor the quantity kept is y = e - r i (current) or the
/// flux psi = L i; for the capacitor y = e - v (voltage) or the charge q = C v.
/// Over a piece from a to b of length T in which the value goes from x_a to
/// x_b (with tau = T x_a / (x_b - x_a), so that x / x_a = 1 + s / tau):
///
/// - kept current or voltage: y_b = y_a (x_b / x_a)^(-k) with k = tau / (r x_a)
///   for a capacitor and r tau / x_a for an inductor; for a constant value
///   y_b = y_a exp(-T / (r x)) or exp(-r T / x);
/// - kept flux or charge: z (x/x_a)^k = z_a + g tau / (k + 1) ((x/x_a)^(k+1) - 1)
///   with g = e for the flux and e / r for the charge, and the same k.
fn exact(inductor: bool, kept_state: bool, e: f64, r: f64, value: &Joined, at: &[f64]) -> Vec<f64> {
    // The state: y (kept current / voltage) or z (flux / charge).
    let rate = |x: f64| if inductor { r / x } else { 1.0 / (r * x) };
    let g = if inductor { e } else { e / r };
    let advance = |state: f64, xa: f64, xb: f64, t: f64| -> f64 {
        if xa == xb {
            let decay = (-rate(xa) * t).exp();
            return if kept_state {
                state * decay
            } else {
                // dz/dt = g - z rate(x): to g / rate.
                let end = g / rate(xa);
                end + (state - end) * decay
            };
        }
        // Over a duration t of a piece whose value moves at the slope given
        // by xa and xb over T: the caller passes the value at t as xb.
        let x = xb / xa;
        let tau = t / (x - 1.0);
        let k = rate(xa) * tau;
        if kept_state {
            state * x.powf(-k)
        } else {
            (state + g * tau / (k + 1.0) * (x.powf(k + 1.0) - 1.0)) / x.powf(k)
        }
    };
    // y starts at e (no current, no voltage) for the kept current or
    // voltage; z at 0.
    let start = if kept_state { e } else { 0.0 };
    let output = |state: f64, x: f64| match (inductor, kept_state) {
        (true, true) => (e - state) / r,
        (true, false) => state / x,
        (false, true) => e - state,
        (false, false) => state / x,
    };
    let points = &value.0;
    let mut out = Vec::with_capacity(at.len());
    let (mut state, mut t0, mut piece): (f64, f64, usize) = (start, 0.0, 0);
    for &t in at {
        // Through the whole pieces up to t.
        while piece + 1 < points.len() && points[piece + 1].0 <= t {
            let (ta, xa) = (t0.max(points[piece].0), value.at(t0.max(points[piece].0)));
            let (tb, xb) = points[piece + 1];
            if tb > ta {
                state = advance(state, xa, xb, tb - ta);
            }
            t0 = tb;
            piece += 1;
        }
        let (xa, xb) = (value.at(t0), value.at(t));
        out.push(output(advance(state, xa, xb, t - t0), xb));
    }
    out
}

/// A dc source `e` behind `r` across a controlled inductor (or capacitor)
/// whose signal is the table `signal`.
#[allow(clippy::too_many_arguments)]
fn dc_model(
    inductor: bool,
    keep: &str,
    method: &str,
    h: f64,
    end: f64,
    e: f64,
    r: f64,
    signal: &Joined,
) -> Value {
    let element = if inductor {
        json!({"type": "controlled_inductor", "name": "X", "nodes": ["b", "gnd"], "signal": "x",
               "minimum_inductance_h": 1e-6, "initial_inductance_h": signal.0[0].1, "keep": keep})
    } else {
        json!({"type": "controlled_capacitor", "name": "X", "nodes": ["b", "gnd"], "signal": "x",
               "minimum_capacitance_f": 1e-12, "initial_capacitance_f": signal.0[0].1, "keep": keep})
    };
    let (times, values): (Vec<f64>, Vec<f64>) = signal.0.iter().copied().unzip();
    json!({
        "format": "openkeito-model",
        "version": "0.19",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": e}},
            {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": r},
            element,
        ],
        "controls": [{"type": "time_series", "name": "x", "interpolation": "linear",
                      "times_s": times, "values": values}],
        "outputs": [{"type": "branch_current", "component": "X"}, {"type": "node_voltage", "node": "b"}],
    })
}

/// The largest difference of the current (inductor) or voltage (capacitor)
/// to the closed form, relative to its value at the end.
fn dc_error(inductor: bool, keep: &str, method: &str, h: f64, signal: &Joined) -> f64 {
    dc_error_from(inductor, keep, method, h, signal, 0.0)
}

/// The same, over the rows from `from` on.
fn dc_error_from(
    inductor: bool,
    keep: &str,
    method: &str,
    h: f64,
    signal: &Joined,
    from: f64,
) -> f64 {
    let (e, r, end) = if inductor {
        (100.0, 10.0, 20e-3)
    } else {
        (100.0, 100.0, 20e-3)
    };
    let run = run_model(&dc_model(inductor, keep, method, h, end, e, r, signal));
    let kept_state = matches!(keep, "current" | "voltage");
    let got = column(&run, if inductor { "I(X)" } else { "V(b)" });
    let want = exact(inductor, kept_state, e, r, &signal.delayed(h, end), &run.t);
    let scale = want[want.len() - 1].abs();
    got.iter()
        .zip(&want)
        .zip(&run.t)
        .filter(|(_, t)| **t >= from - 1e-12)
        .fold(0.0_f64, |m, ((a, b), _)| m.max((a - b).abs()))
        / scale
}

#[test]
fn the_closed_forms_hold_where_the_value_is_constant() {
    // The helper itself: a constant value is the RL and RC exponential.
    let at = [0.0, 1e-3, 3e-3];
    let flat = Joined(vec![(0.0, 10e-3)]);
    for kept in [true, false] {
        let i = exact(true, kept, 100.0, 10.0, &flat, &at);
        for (t, i) in at.iter().zip(i) {
            let want = 10.0 * (1.0 - (-t / 1e-3_f64).exp());
            assert!((i - want).abs() < 1e-12, "{kept} {t} {i} {want}");
        }
        let c = Joined(vec![(0.0, 10e-6)]);
        let v = exact(false, kept, 100.0, 100.0, &c, &at);
        for (t, v) in at.iter().zip(v) {
            let want = 100.0 * (1.0 - (-t / 1e-3_f64).exp());
            assert!((v - want).abs() < 1e-10, "{kept} {t} {v} {want}");
        }
    }
    // A ramp split into two pieces gives the same as one piece.
    let one = Joined(vec![(0.0, 10e-3), (4e-3, 20e-3)]);
    let two = Joined(vec![(0.0, 10e-3), (1e-3, 12.5e-3), (4e-3, 20e-3)]);
    for kept in [true, false] {
        for inductor in [true, false] {
            let (a, b) = (
                exact(inductor, kept, 100.0, 10.0, &one, &[2e-3, 5e-3]),
                exact(inductor, kept, 100.0, 10.0, &two, &[2e-3, 5e-3]),
            );
            for (a, b) in a.iter().zip(&b) {
                assert!((a - b).abs() < 1e-11 * a.abs().max(1.0), "{a} {b}");
            }
        }
    }
}

#[test]
fn a_ramp_of_the_value_follows_the_closed_forms_to_second_order() {
    // 118-2: 100 V behind 10 ohm across 10 mH that doubles in 5 ms (time
    // constant 1 ms), and 100 V behind 100 ohm across 10 uF the same way.
    // The closed forms take the value that the circuit sees, the signal one
    // step late.
    let joined = |base: f64, start: f64| {
        let mut points = vec![(0.0, base)];
        if start > 0.0 {
            points.push((start, base));
        }
        points.push((start + 5e-3, 2.0 * base));
        Joined(points)
    };
    for method in ["2s-dirk", "trapezoidal"] {
        for (inductor, keep) in [
            (true, "current"),
            (true, "flux"),
            (false, "voltage"),
            (false, "charge"),
        ] {
            let base = if inductor { 10e-3 } else { 10e-6 };
            // From t = 0: the error is mostly that of the
            // fixed element, of the exponential of the start at t = 0
            // (2S-DIRK 3.74e-5, trapezoidal 7.67e-5 at 50 us, the largest at
            // 1 ms), which the ramp raises (2S-DIRK 1.11, trapezoidal 1.39
            // times); the run stays of second order.
            let ramp = joined(base, 0.0);
            let e: Vec<f64> = [50e-6, 25e-6, 12.5e-6]
                .iter()
                .map(|&h| dc_error(inductor, keep, method, h, &ramp))
                .collect();
            let fixed = dc_error(inductor, keep, method, 50e-6, &Joined(vec![(0.0, base)]));
            eprintln!(
                "118-2 {method} {keep} from 0: {e:?}, fixed {fixed:e}, {}",
                e[0] / fixed
            );
            for k in 0..2 {
                let ratio = e[k] / e[k + 1];
                assert!((3.6..4.4).contains(&ratio), "{method} {keep}: {e:?}");
            }
            let bound = if method == "2s-dirk" { 1.15 } else { 1.45 };
            assert!(
                e[0] <= bound * fixed,
                "{method} {keep}: {e:?} against {fixed:e}"
            );
            // From 10 ms, after the start has died away: the error of the ramp
            // alone, from 10 ms on. With the current (the voltage) kept the dc
            // steady state does not move, so the ramp matters only with the
            // flux (the charge) kept.
            if matches!(keep, "flux" | "charge") {
                let late = joined(base, 10e-3);
                let e: Vec<f64> = [50e-6, 25e-6, 12.5e-6]
                    .iter()
                    .map(|&h| dc_error_from(inductor, keep, method, h, &late, 10e-3))
                    .collect();
                eprintln!("118-2 {method} {keep} from 10 ms: {e:?}");
                for k in 0..2 {
                    let ratio = e[k] / e[k + 1];
                    assert!((3.6..4.4).contains(&ratio), "{method} {keep}: {e:?}");
                }
                assert!(e[0] < 2e-5, "{method} {keep}: {e:?}");
            }
        }
    }
}

/// The source sqrt(2) sin(w t + 0.3) behind 0.01 + j0.1, and in series 0.8
/// and an inductance of 0.6 at 50 Hz that grows to twice that from 30 to 50
/// ms along a cosine (the circuit measured before the implementation).
const PROTO: (f64, f64, f64, f64, f64) = (0.01, 0.1, 0.8, 0.6, 0.3);

fn proto_ramp(t: f64) -> f64 {
    if t < 0.03 {
        1.0
    } else if t > 0.05 {
        2.0
    } else {
        1.5 - 0.5 * (std::f64::consts::PI * (t - 0.03) / 0.02).cos()
    }
}

fn proto_model(keep: &str, method: &str, h: f64) -> Value {
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let (rs, xs, r0, x0, phi) = PROTO;
    // The signal at every 25 us: at the grid points of the runs it is the
    // cosine.
    let times: Vec<f64> = (0..=800).map(|k| 0.03 + k as f64 * 25e-6).collect();
    let values: Vec<f64> = times.iter().map(|&t| x0 / w * proto_ramp(t)).collect();
    json!({
        "format": "openkeito-model",
        "version": "0.19",
        "simulation": {"time_step_s": h, "end_time_s": 0.08, "method": method, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"],
             "waveform": {"type": "sine", "amplitude": 2f64.sqrt(), "frequency_hz": 50.0, "phase_deg": phi.to_degrees()}},
            {"type": "resistor", "name": "Rs", "nodes": ["e", "s"], "resistance_ohm": rs},
            {"type": "inductor", "name": "Ls", "nodes": ["s", "b"], "inductance_h": xs / w},
            {"type": "resistor", "name": "R0", "nodes": ["b", "m"], "resistance_ohm": r0},
            {"type": "controlled_inductor", "name": "Lx", "nodes": ["m", "gnd"], "signal": "l",
             "minimum_inductance_h": 1e-4, "initial_inductance_h": x0 / w, "keep": keep},
        ],
        "controls": [{"type": "time_series", "name": "l", "interpolation": "linear",
                      "times_s": times, "values": values}],
        "outputs": [{"type": "branch_current", "component": "Lx"}],
    })
}

/// The current of the prototype by the classical Runge-Kutta method with
/// `sub` steps per time step h, on the inductance that the circuit sees
/// (straight within each step): the loop current with v = L(t) di/dt, or
/// the loop flux (Ls + L) i with v = d(L i)/dt.
fn proto_reference(keep_flux: bool, h: f64, steps: usize, sub: usize) -> Vec<f64> {
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let (rs, xs, r0, x0, phi) = PROTO;
    let (ls, l0, r) = (xs / w, x0 / w, rs + r0);
    let grid = |k: i64| l0 * proto_ramp((k.max(0)) as f64 * h);
    // Within step k (from k h) the inductance moves from the signal at
    // (k - 1) h to that at k h.
    let l_at = |k: usize, f: f64| {
        let (a, b) = (grid(k as i64 - 1), grid(k as i64));
        a + f * (b - a)
    };
    let e = |t: f64| 2f64.sqrt() * (w * t + phi).sin();
    // The steady state: I = E / (r + j w (Ls + L0)), E = sqrt(2) at phi - 90 deg.
    let big_e = Complex64::from_polar(2f64.sqrt(), phi - std::f64::consts::FRAC_PI_2);
    let i0 = (big_e / Complex64::new(r, w * (ls + l0))).re;
    let rate = |t: f64, y: f64, l: f64| {
        if keep_flux {
            e(t) - r * y / (ls + l)
        } else {
            (e(t) - r * y) / (ls + l)
        }
    };
    let mut y = if keep_flux { (ls + l0) * i0 } else { i0 };
    let current = |y: f64, l: f64| if keep_flux { y / (ls + l) } else { y };
    let mut out = vec![current(y, l0)];
    let dt = h / sub as f64;
    for k in 0..steps {
        for j in 0..sub {
            let (f0, f1) = (j as f64 / sub as f64, (j as f64 + 0.5) / sub as f64);
            let f2 = (j as f64 + 1.0) / sub as f64;
            let t = k as f64 * h + j as f64 * dt;
            let (la, lm, lb) = (l_at(k, f0), l_at(k, f1), l_at(k, f2));
            let k1 = rate(t, y, la);
            let k2 = rate(t + dt / 2.0, y + dt / 2.0 * k1, lm);
            let k3 = rate(t + dt / 2.0, y + dt / 2.0 * k2, lm);
            let k4 = rate(t + dt, y + dt * k3, lb);
            y += dt / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
        }
        out.push(current(y, l_at(k, 1.0)));
    }
    out
}

#[test]
fn a_smooth_ramp_in_a_sine_circuit_has_the_errors_of_the_prototype() {
    // Measured before: 2.4e-5 (2S-DIRK) and 5.4e-5 (trapezoidal) of the
    // peak current at 100 us, against the same value moving one step late,
    // for both kept quantities, and a fourth of that per halving.
    for (method, at_100us) in [("2s-dirk", 2.5e-5), ("trapezoidal", 5.5e-5)] {
        for keep in ["current", "flux"] {
            let e: Vec<f64> = [100e-6, 50e-6, 25e-6]
                .iter()
                .map(|&h| {
                    let run = run_model(&proto_model(keep, method, h));
                    let got = column(&run, "I(Lx)");
                    let want = proto_reference(keep == "flux", h, got.len() - 1, 64);
                    got.iter()
                        .zip(&want)
                        .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()))
                        / largest(&want)
                })
                .collect();
            eprintln!("proto {method} {keep}: {e:?}");
            assert!(e[0] < at_100us, "{method} {keep}: {e:?}");
            for k in 0..2 {
                let ratio = e[k] / e[k + 1];
                assert!((3.6..4.4).contains(&ratio), "{method} {keep}: {e:?}");
            }
        }
    }
}

#[test]
fn a_step_of_the_value_keeps_the_current_or_the_flux() {
    // 118-3: 10 mH to 15 mH at 5 ms (the circuit sees the step as a straight
    // line over the step after it). The kept quantity changes over that step
    // as over the steps before; the other one jumps by the ratio 2/3.
    let (h, t_s, end) = (10e-6, 5e-3, 8e-3);
    for method in ["2s-dirk", "trapezoidal"] {
        for keep in ["current", "flux"] {
            let mut model = dc_model(
                true,
                keep,
                method,
                h,
                end,
                100.0,
                10.0,
                &Joined(vec![(0.0, 10e-3)]),
            );
            model["controls"] = json!([{"type": "step", "name": "x", "time_s": t_s, "before": 10e-3, "after": 15e-3}]);
            let run = run_model(&model);
            let i = column(&run, "I(X)");
            let seen = Joined(vec![(0.0, 10e-3), (t_s, 10e-3), (t_s + h, 15e-3)]);
            let want = exact(true, keep == "current", 100.0, 10.0, &seen, &run.t);
            let error = i
                .iter()
                .zip(&want)
                .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()))
                / 10.0;
            let k = (t_s / h).round() as usize;
            let flux = |i: &[f64]| -> Vec<f64> {
                (0..i.len()).map(|j| seen.at(run.t[j]) * i[j]).collect()
            };
            let (got_flux, want_flux) = (flux(&i), flux(&want));
            let (kept, kept_want, other, other_want) = if keep == "current" {
                (&i, &want, &got_flux, &want_flux)
            } else {
                (&got_flux, &want_flux, &i, &want)
            };
            // Over the step of the change: the kept quantity changes by what
            // the circuit drives (0.5 % of it at 10 us), the other one jumps
            // by the ratio of the values (1.5 or 1/1.5).
            let change = kept[k + 1] - kept[k];
            let change_want = kept_want[k + 1] - kept_want[k];
            let jump = other[k + 1] / other[k];
            let jump_want = other_want[k + 1] / other_want[k];
            eprintln!(
                "118-3 {method} {keep}: error {error:e}, kept {:e} of {:e}, change {change:e} \
                 ({change_want:e}), jump {jump} ({jump_want})",
                change.abs() / kept[k].abs(),
                change_want
            );
            // The trapezoidal rule takes the corner of the flux less well:
            // 1.5e-4 of the current against 8e-6 under 2S-DIRK.
            let (bound, corner) = match (method, keep) {
                ("trapezoidal", "flux") => (3e-4, 5e-4),
                _ => (2e-5, 1e-4),
            };
            assert!(error < bound, "{method} {keep}: {error:e}");
            assert!(
                (change - change_want).abs() < corner * kept[k].abs(),
                "{method} {keep}: {change:e} {change_want:e}"
            );
            assert!(
                change.abs() < 2e-2 * kept[k].abs(),
                "{method} {keep}: {change:e}"
            );
            assert!(
                (jump - jump_want).abs() < corner,
                "{method} {keep}: {jump} {jump_want}"
            );
            let ratio = if keep == "current" { 1.5 } else { 1.0 / 1.5 };
            assert!((jump / ratio - 1.0).abs() < 5e-3, "{method} {keep}: {jump}");
        }
    }
}

#[test]
fn the_energy_given_to_the_controls_is_half_the_integral_of_the_square_times_the_change() {
    // 118-3: the power taken from the circuit minus the change of the stored
    // energy is -1/2 int i^2 dL with the current kept, +1/2 int i^2 dL with
    // the flux kept (v i = d(L i^2 / 2)/dt -+ i^2 / 2 dL/dt); the same for a
    // capacitance with v^2 dC. The ramp of the 118-2 circuits at 10 us, the
    // integrals by the trapezoidal rule over the output rows.
    let h = 10e-6;
    let inductance = Joined(vec![(0.0, 10e-3), (1e-3, 10e-3), (6e-3, 20e-3)]);
    let capacitance = Joined(vec![(0.0, 10e-6), (1e-3, 10e-6), (6e-3, 20e-6)]);
    for method in ["2s-dirk", "trapezoidal"] {
        for (inductor, keep, signal, r, sign) in [
            (true, "current", &inductance, 10.0, -1.0),
            (true, "flux", &inductance, 10.0, 1.0),
            (false, "voltage", &capacitance, 100.0, -1.0),
            (false, "charge", &capacitance, 100.0, 1.0),
        ] {
            let end = 20e-3;
            let run = run_model(&dc_model(inductor, keep, method, h, end, 100.0, r, signal));
            let (i, v) = (column(&run, "I(X)"), column(&run, "V(b)"));
            let seen = signal.delayed(h, end);
            let x: Vec<f64> = run.t.iter().map(|&t| seen.at(t)).collect();
            // The quantity whose square goes with the value.
            let q = if inductor { &i } else { &v };
            let n = i.len() - 1;
            let mut absorbed = 0.0;
            let mut exchanged = 0.0;
            for k in 0..n {
                absorbed += 0.5 * h * (v[k] * i[k] + v[k + 1] * i[k + 1]);
                exchanged += 0.25 * (q[k] * q[k] + q[k + 1] * q[k + 1]) * (x[k + 1] - x[k]);
            }
            let stored = 0.5 * (x[n] * q[n] * q[n] - x[0] * q[0] * q[0]);
            let balance = absorbed - stored;
            eprintln!(
                "energy {method} {keep}: absorbed - stored {balance:e}, 1/2 int q^2 dx {exchanged:e}"
            );
            assert!(
                (balance - sign * exchanged).abs() < 1e-3 * exchanged.abs(),
                "{method} {keep}: {balance:e} {exchanged:e}"
            );
        }
    }
}

#[test]
fn a_value_that_falls_or_rises_a_thousandfold_in_a_step_stays_bounded() {
    // 10 mH to 10 uH at 5 ms and back at 10 ms, behind 10 ohm: h R / L goes
    // from 0.05 to 50 at 50 us. With the current kept the current follows
    // the closed form. With the flux kept the current would be 740 times
    // larger within the step of the fall and decays with 1 us: the step
    // cannot follow that, but neither method lets it grow, and after the
    // rise the run is that of a step of 1 us.
    let end = 15e-3;
    let run = |keep: &str, method: &str, h: f64| {
        let mut model = dc_model(
            true,
            keep,
            method,
            h,
            end,
            100.0,
            10.0,
            &Joined(vec![(0.0, 10e-3)]),
        );
        model["controls"] = json!([{"type": "time_series", "name": "x", "interpolation": "step",
                                    "times_s": [0.0, 5e-3, 10e-3], "values": [10e-3, 10e-6, 10e-3]}]);
        run_model(&model)
    };
    let h = 50e-6;
    let seen = Joined(vec![
        (0.0, 10e-3),
        (5e-3, 10e-3),
        (5e-3 + h, 10e-6),
        (10e-3, 10e-6),
        (10e-3 + h, 10e-3),
    ]);
    for method in ["2s-dirk", "trapezoidal"] {
        let coarse = run("current", method, h);
        let i = column(&coarse, "I(X)");
        let want = exact(true, true, 100.0, 10.0, &seen, &coarse.t);
        let error = i
            .iter()
            .zip(&want)
            .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()))
            / largest(&want);
        eprintln!("1000x {method} current: error {error:e}");
        assert!(error < 1e-2, "{method}: {error:e}");
        let coarse = run("flux", method, h);
        let i = column(&coarse, "I(X)");
        // The largest current the step can show: the flux of 10 mH at 10 A
        // in 10 uH.
        assert!(
            i.iter().all(|v| v.is_finite() && v.abs() <= 1e4),
            "{method}"
        );
        let fine = run("flux", "2s-dirk", 1e-6);
        let reference = column(&fine, "I(X)");
        let after = (11e-3 / h) as usize;
        let difference = (after..i.len())
            .map(|k| (i[k] - reference[50 * k]).abs())
            .fold(0.0_f64, f64::max)
            / 10.0;
        eprintln!(
            "1000x {method} flux: largest {:e}, after the rise {difference:e}",
            largest(&i)
        );
        // The trapezoidal rule takes the stiff start of the rise less well
        // (9.7e-3 of the current; 2S-DIRK 4.6e-4).
        let bound = if method == "2s-dirk" { 1e-3 } else { 2e-2 };
        assert!(difference < bound, "{method}: {difference:e}");
    }
}

/// A source behind an impedance, a line to a bus r, and at r: a series R and
/// inductance on phase a, a capacitance on phase b, an inductance on phase c
/// (whose flux is kept when controlled, with `flux`), a switch that closes
/// at 3.33 ms and a fault of phases a and b from 6.1 ms to its clearing at
/// the current zeros. The values are fixed elements, or controlled ones
/// whose signals are `signals` (constants equal to the initial values when
/// `None`).
#[allow(clippy::too_many_arguments)]
fn network(
    controlled: bool,
    flux: bool,
    method: &str,
    switching: &str,
    initialization: &str,
    partitioning: &str,
    threads: usize,
    signals: Option<Value>,
) -> Value {
    let (l, c, lc) = (0.2, 4e-6, 0.3);
    let mut components = vec![
        json!({"type": "three_phase_source", "name": "G", "bus": "s", "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0,
               "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.01, "r0_ohm": 1.0, "l0_h": 0.03}}),
        json!({"type": "bergeron_line", "name": "Ln", "buses": ["s", "r"], "length_km": 30.0,
               "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                          "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}),
        json!({"type": "resistor", "name": "Ra", "nodes": ["r.a", "m"], "resistance_ohm": 20.0}),
        json!({"type": "resistor", "name": "Rb", "nodes": ["r.b", "gnd"], "resistance_ohm": 200.0}),
        json!({"type": "resistor", "name": "Rc", "nodes": ["r.c", "gnd"], "resistance_ohm": 300.0}),
        json!({"type": "switch", "name": "S1", "nodes": ["r.c", "k"], "close_time_s": 3.33e-3, "initially_closed": false}),
        json!({"type": "resistor", "name": "Rk", "nodes": ["k", "gnd"], "resistance_ohm": 50.0}),
        json!({"type": "fault", "name": "F1", "bus": "r", "phases": ["a", "b"], "start_time_s": 6.1e-3,
               "clear_time_s": 8e-3, "clear_at_current_zero": true, "fault_resistance_ohm": 0.5, "ground": false}),
    ];
    let mut controls = vec![];
    if controlled {
        components.push(json!({"type": "controlled_inductor", "name": "La", "nodes": ["m", "gnd"], "signal": "la",
                               "minimum_inductance_h": 1e-3, "maximum_inductance_h": 1.0, "initial_inductance_h": l}));
        components.push(json!({"type": "controlled_capacitor", "name": "Cb", "nodes": ["r.b", "gnd"], "signal": "cb",
                               "minimum_capacitance_f": 1e-7, "initial_capacitance_f": c}));
        controls.push(json!({"type": "constant", "name": "la", "value": l}));
        controls.push(json!({"type": "constant", "name": "cb", "value": c}));
    } else {
        components.push(
            json!({"type": "inductor", "name": "La", "nodes": ["m", "gnd"], "inductance_h": l}),
        );
        components.push(
            json!({"type": "capacitor", "name": "Cb", "nodes": ["r.b", "gnd"], "capacitance_f": c}),
        );
    }
    if controlled && flux {
        components.push(json!({"type": "controlled_inductor", "name": "Lc", "nodes": ["r.c", "gnd"], "signal": "lc",
                               "minimum_inductance_h": 1e-3, "initial_inductance_h": lc, "keep": "flux"}));
        controls.push(json!({"type": "constant", "name": "lc", "value": lc}));
    } else {
        components.push(
            json!({"type": "inductor", "name": "Lc", "nodes": ["r.c", "gnd"], "inductance_h": lc}),
        );
    }
    json!({
        "format": "openkeito-model",
        "version": "0.19",
        "simulation": {"time_step_s": 2e-5, "end_time_s": 0.02, "method": method, "switching": switching,
                       "initialization": initialization, "partitioning": partitioning, "threads": threads},
        "components": components,
        "controls": signals.unwrap_or(Value::Array(controls)),
        "outputs": [
            {"type": "branch_current", "component": "La"}, {"type": "branch_current", "component": "Cb"},
            {"type": "branch_current", "component": "Lc"}, {"type": "node_voltage", "node": "r.a"},
            {"type": "node_voltage", "node": "r.b"}, {"type": "node_voltage", "node": "s.c"},
            {"type": "branch_current", "component": "F1"},
        ],
    })
}

#[test]
fn a_constant_signal_gives_the_bits_of_the_fixed_elements() {
    // 118-1: with the current and the voltage kept, every row and every
    // event, through the switch, the fault, its clearing at current zeros,
    // the line, the parts and the solution at t = 0+. With the flux kept the
    // current is psi / L instead of the current itself: the same to
    // rounding.
    let mut cases = 0;
    for method in ["2s-dirk", "trapezoidal"] {
        for switching in ["grid", "interpolated"] {
            for initialization in ["none", "steady_state"] {
                for partitioning in ["off", "every_line"] {
                    let case = format!("{method} {switching} {initialization} {partitioning}");
                    let run = |controlled, flux| {
                        run_model(&network(
                            controlled,
                            flux,
                            method,
                            switching,
                            initialization,
                            partitioning,
                            1,
                            None,
                        ))
                    };
                    let (controlled, fixed) = (run(true, false), run(false, false));
                    assert_eq!(controlled.t, fixed.t, "{case}");
                    assert_eq!(controlled.columns, fixed.columns, "{case}");
                    assert_eq!(controlled.rows, fixed.rows, "{case}");
                    assert_eq!(
                        format!("{:?}", controlled.stats.events),
                        format!("{:?}", fixed.stats.events),
                        "{case}"
                    );
                    assert!(fixed.stats.events.len() >= 3, "{case}");
                    let codes =
                        |r: &Run| r.stats.warnings.iter().map(|w| w.code).collect::<Vec<_>>();
                    assert_eq!(codes(&controlled), codes(&fixed), "{case}");
                    let flux = run(true, true);
                    assert_eq!(flux.stats.events.len(), fixed.stats.events.len(), "{case}");
                    for (a, b) in flux.stats.events.iter().zip(&fixed.stats.events) {
                        // A current zero within a step is placed by the currents.
                        assert!((a.time_s - b.time_s).abs() < 1e-12, "{case}");
                        assert_eq!(
                            (&a.component, &a.action),
                            (&b.component, &b.action),
                            "{case}"
                        );
                        if let (Some(x), Some(y)) =
                            (a.interrupted_current_a, b.interrupted_current_a)
                        {
                            assert!((x - y).abs() < 1e-9, "{case}: {x} {y}");
                        }
                    }
                    for name in &fixed.columns {
                        let (a, b) = (column(&flux, name), column(&fixed, name));
                        let scale = largest(&b);
                        let d = a
                            .iter()
                            .zip(&b)
                            .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()));
                        assert!(d <= 1e-9 * scale, "{case} {name}: {d:e} of {scale:e}");
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 16);
}

#[test]
fn the_phasor_solutions_and_the_dc_solution_use_the_initial_values() {
    // 118-4: a sine source across R, a controlled L and a controlled C in
    // series: I = V / (R + j w L0 + 1 / (j w C0)) for both kept quantities,
    // and the run stays in that steady state (no W220).
    let (r, l, c, w) = (8.0, 0.02, 200e-6, 2.0 * std::f64::consts::PI * 50.0);
    for (keep_l, keep_c) in [("current", "voltage"), ("flux", "charge")] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.19",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 0.1, "initialization": "steady_state"},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                 "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
                {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": r},
                {"type": "controlled_inductor", "name": "L1", "nodes": ["b", "c"], "signal": "l",
                 "minimum_inductance_h": 1e-3, "initial_inductance_h": l, "keep": keep_l},
                {"type": "controlled_capacitor", "name": "C1", "nodes": ["c", "gnd"], "signal": "c",
                 "minimum_capacitance_f": 1e-6, "initial_capacitance_f": c, "keep": keep_c},
            ],
            "controls": [{"type": "constant", "name": "l", "value": l}, {"type": "constant", "name": "c", "value": c}],
            "outputs": [{"type": "branch_current", "component": "L1"}, {"type": "node_voltage", "node": "c"}],
        });
        let run = run_model(&model);
        let v = Complex64::new(0.0, -100.0 / 2f64.sqrt());
        let i = v / Complex64::new(r, w * l - 1.0 / (w * c));
        let got = run.steady("I(L1)");
        assert!((got - i).norm() < 1e-9 * i.norm(), "{keep_l}: {got} vs {i}");
        assert!(
            run.stats.warnings.is_empty(),
            "{keep_l}: {:?}",
            run.stats.warnings
        );
        // The run is that of the fixed elements: their bits with the
        // current and the voltage kept, to rounding otherwise.
        let mut fixed = model.clone();
        fixed["components"][2] =
            json!({"type": "inductor", "name": "L1", "nodes": ["b", "c"], "inductance_h": l});
        fixed["components"][3] =
            json!({"type": "capacitor", "name": "C1", "nodes": ["c", "gnd"], "capacitance_f": c});
        fixed["controls"] = json!([]);
        let fixed = run_model(&fixed);
        if keep_l == "current" {
            assert_eq!(run.rows, fixed.rows);
        } else {
            for name in ["I(L1)", "V(c)"] {
                let (a, b) = (column(&run, name), column(&fixed, name));
                let d = a
                    .iter()
                    .zip(&b)
                    .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()));
                assert!(d < 1e-12 * largest(&b), "{keep_l} {name}: {d:e}");
            }
        }
        // The scan sees L0 and C0 in series with R from node a (the source is
        // shorted in a scan): at b, R in parallel with j w L0 + 1 / (j w C0).
        let mut scan = model.clone();
        scan["frequency_scan"] = json!({"frequencies_hz": [50.0], "nodes": ["b"]});
        let loaded = openkeito_model::load_str(&scan.to_string()).unwrap();
        let scanner = FrequencyScanner::from_model(&loaded.model).expect("scan builds");
        let cols: Vec<String> = scanner.columns().iter().map(|c| c.name.clone()).collect();
        let mag = cols.iter().position(|c| c == "Zmag(b)").expect("Zmag(b)");
        let mut rows = Vec::new();
        scanner
            .run(|f, v| {
                rows.push((f, v.to_vec()));
                Ok(())
            })
            .unwrap();
        let branch = Complex64::new(0.0, w * l - 1.0 / (w * c));
        let z = 1.0 / (1.0 / Complex64::new(r, 0.0) + 1.0 / branch);
        let got = rows[0].1[mag].expect("a value at 50 Hz");
        assert!(
            (got - z.norm()).abs() < 1e-9 * z.norm(),
            "{keep_l}: {rows:?}"
        );
    }
    // The dc part (#79): 100 V behind 10 ohm, the inductance a short circuit
    // to 10 ohm across the capacitance: 5 A and 50 V from t = 0 on.
    for (keep_l, keep_c) in [("current", "voltage"), ("flux", "charge")] {
        let model = json!({
            "format": "openkeito-model",
            "version": "0.19",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 0.01, "initialization": "steady_state"},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0},
                {"type": "controlled_inductor", "name": "L1", "nodes": ["b", "c"], "signal": "l",
                 "minimum_inductance_h": 1e-3, "initial_inductance_h": 0.05, "keep": keep_l},
                {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 10.0},
                {"type": "controlled_capacitor", "name": "C1", "nodes": ["c", "gnd"], "signal": "c",
                 "minimum_capacitance_f": 1e-6, "initial_capacitance_f": 1e-4, "keep": keep_c},
            ],
            "controls": [{"type": "constant", "name": "l", "value": 0.05}, {"type": "constant", "name": "c", "value": 1e-4}],
            "outputs": [{"type": "branch_current", "component": "L1"}, {"type": "node_voltage", "node": "c"}],
        });
        let run = run_model(&model);
        for (name, want) in [("I(L1)", 5.0), ("V(c)", 50.0)] {
            for value in column(&run, name) {
                assert!(
                    (value - want).abs() < 1e-9 * want,
                    "{keep_l} {name}: {value}"
                );
            }
        }
        assert!(
            run.stats.warnings.is_empty(),
            "{keep_l}: {:?}",
            run.stats.warnings
        );
    }
}

#[test]
fn a_divided_circuit_gives_the_same_bits_on_one_thread_and_on_two() {
    // 118-5: the network with ramps of all three values (from 2 ms to 12 ms)
    // through the switch and the fault: the line divides it, the values
    // are in the part of bus r.
    let ramps = json!([
        {"type": "time_series", "name": "la", "interpolation": "linear", "times_s": [2e-3, 12e-3], "values": [0.2, 0.05]},
        {"type": "time_series", "name": "cb", "interpolation": "linear", "times_s": [2e-3, 12e-3], "values": [4e-6, 1e-5]},
        {"type": "time_series", "name": "lc", "interpolation": "linear", "times_s": [2e-3, 12e-3], "values": [0.3, 0.6]},
    ]);
    for (method, switching, flux) in [
        ("2s-dirk", "grid", false),
        ("2s-dirk", "grid", true),
        ("2s-dirk", "interpolated", false),
        ("2s-dirk", "interpolated", true),
        ("trapezoidal", "grid", false),
        ("trapezoidal", "grid", true),
        ("trapezoidal", "interpolated", false),
        ("trapezoidal", "interpolated", true),
    ] {
        let model = |partitioning: &str| {
            network(
                true,
                flux,
                method,
                switching,
                "steady_state",
                partitioning,
                1,
                Some(ramps.clone()),
            )
        };
        // On exactly that many threads (at most one per part: two here), not
        // on the number that the run chooses for a small circuit (one).
        let run = |partitioning: &str, threads: usize| {
            let model = model(partitioning);
            let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            run_sim(sim, loaded.model.simulation.time_step_s)
        };
        {
            let one = run("every_line", 1);
            let three = run("every_line", 3);
            assert!(one.stats.parts > 1, "{method} {switching}");
            assert_eq!(one.stats.threads, 1, "{method} {switching}");
            assert!(
                three.stats.threads > 1,
                "{method} {switching}: {}",
                three.stats.threads
            );
            assert_eq!(one.rows, three.rows, "{method} {switching} {flux}");
            assert_eq!(
                format!("{:?}", one.stats.events),
                format!("{:?}", three.stats.events),
                "{method} {switching}"
            );
            // The undivided circuit: under 2S-DIRK on the grid the same to
            // rounding. With switching instants within steps each part takes
            // its own, and under the trapezoidal rule the parts take their own
            // half steps after an action: that changes the fixed elements of
            // this circuit as much (1.3e-3 and 5.3e-3 of a voltage).
            if (method, switching) == ("2s-dirk", "grid") {
                let whole = run("off", 1);
                for name in &one.columns {
                    let (a, b) = (column(&one, name), column(&whole, name));
                    let d = a
                        .iter()
                        .zip(&b)
                        .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()));
                    assert!(d <= 1e-12 * largest(&b), "{method} {name}: {d:e}");
                }
            }
            // The ramps act: the current of La grows by the fall of L.
            let i = column(&one, "I(La)");
            let early = largest(&i[..100]);
            let late = largest(&i[i.len() - 300..]);
            assert!(late > 2.0 * early, "{method} {switching}: {early} {late}");
        }
    }
}

#[test]
fn a_switching_instant_within_a_step_keeps_the_ramp_of_second_order() {
    // The 118-2 circuit with 10 ohm switched across the inductance at 2.537
    // ms, within a step, while the inductance grows: from then on 50 V behind
    // 5 ohm. The reference integrates L(t) di/dt = e - r i on the value the
    // circuit sees (one step late) by the classical Runge-Kutta method, with
    // the switching instant at its place. The parts of the split step take
    // the value of their own time, and the error falls with
    // the square of the step.
    let t_sw = 2.537e-3;
    let inductance = Joined(vec![(0.0, 10e-3), (1e-3, 10e-3), (6e-3, 20e-3)]);
    let model = |switching: &str, h: f64| {
        let mut m = dc_model(
            true,
            "current",
            "2s-dirk",
            h,
            8e-3,
            100.0,
            10.0,
            &inductance,
        );
        m["simulation"]["switching"] = json!(switching);
        let components = m["components"].as_array_mut().unwrap();
        components.push(json!({"type": "switch", "name": "S1", "nodes": ["b", "k"], "close_time_s": t_sw, "initially_closed": false}));
        components.push(json!({"type": "resistor", "name": "R2", "nodes": ["k", "gnd"], "resistance_ohm": 10.0}));
        m
    };
    let reference = |h: f64, at: &[f64], closes: f64| -> Vec<f64> {
        // Below `closes` 100 V behind 10 ohm, from it on 50 V behind 5 ohm.
        let seen = inductance.delayed(h, 8e-3);
        let rate = |t: f64, i: f64| {
            let (e, r) = if t < closes {
                (100.0, 10.0)
            } else {
                (50.0, 5.0)
            };
            (e - r * i) / seen.at(t)
        };
        let mut out = Vec::with_capacity(at.len());
        let (mut t, mut i) = (0.0, 0.0);
        for &target in at {
            // Pieces that end at the grid points, the switching instant and
            // the target.
            while t < target - 1e-15 {
                let mut next = target.min(t + h / 200.0);
                if t < closes && next > closes {
                    next = closes;
                }
                let dt = next - t;
                let k1 = rate(t, i);
                let k2 = rate(t + dt / 2.0, i + dt / 2.0 * k1);
                let k3 = rate(t + dt / 2.0, i + dt / 2.0 * k2);
                let k4 = rate(next - 1e-18, i + dt * k3);
                i += dt / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
                t = next;
            }
            out.push(i);
        }
        out
    };
    let errors: Vec<f64> = [40e-6, 20e-6, 10e-6]
        .iter()
        .map(|&h| {
            let run = run_model(&model("interpolated", h));
            let want = reference(h, &run.t, t_sw);
            column(&run, "I(X)")
                .iter()
                .zip(&want)
                .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()))
        })
        .collect();
    eprintln!("within a step: {errors:?}");
    // 2.4e-4, 6.1e-5 and 1.5e-5 of 10 A.
    assert!(errors[0] < 3e-4, "{errors:?}");
    for k in 0..2 {
        let ratio = errors[k] / errors[k + 1];
        assert!((3.6..4.4).contains(&ratio), "{errors:?}");
    }
}

fn error_codes(model: &Value) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = diagnostics(model)
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect();
    codes.sort_unstable();
    codes
}

#[test]
fn the_limits_the_step_and_the_version_are_checked() {
    let model = |kind: &str, fields: Value, version: &str| {
        let mut e = json!({"type": kind, "name": "X1", "nodes": ["n1", "gnd"], "signal": "x"});
        for (k, v) in fields.as_object().unwrap() {
            e[k] = v.clone();
        }
        json!({
            "format": "openkeito-model",
            "version": version,
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["n0", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "resistor", "name": "R1", "nodes": ["n0", "n1"], "resistance_ohm": 1.0},
                e,
            ],
            "controls": [{"type": "constant", "name": "x", "value": 1e-3}],
        })
    };
    for (kind, unit) in [
        ("controlled_inductor", "inductance_h"),
        ("controlled_capacitor", "capacitance_f"),
    ] {
        let f = |pairs: &[(&str, f64)]| {
            let mut v = json!({});
            for (k, x) in pairs {
                v[format!("{k}_{unit}")] = json!(x);
            }
            v
        };
        assert!(error_codes(&model(kind, f(&[("minimum", 1e-4)]), "0.19")).is_empty());
        for (fields, code) in [
            (f(&[("minimum", 0.0)]), "E130"),
            (f(&[("minimum", -1.0)]), "E130"),
            (f(&[("minimum", 1e-4), ("maximum", 1e-4)]), "E132"),
            (f(&[("minimum", 1e-4), ("maximum", -2.0)]), "E130"),
            (f(&[("minimum", 1e-4), ("initial", 0.5e-4)]), "E130"),
            (
                f(&[("minimum", 1e-4), ("maximum", 1e-2), ("initial", 0.1)]),
                "E130",
            ),
        ] {
            assert_eq!(
                error_codes(&model(kind, fields.clone(), "0.19")),
                [code],
                "{kind} {fields}"
            );
        }
        // A limit whose conductance of the step is not finite.
        let extreme = if kind == "controlled_inductor" {
            f(&[("minimum", 1e-320)])
        } else {
            f(&[("minimum", 1e-4), ("maximum", 1e305)])
        };
        assert_eq!(
            error_codes(&model(kind, extreme.clone(), "0.19")),
            ["E130"],
            "{kind} {extreme}"
        );
        assert_eq!(
            error_codes(&model(kind, f(&[("minimum", 1e-4)]), "0.18")),
            ["E102"],
            "{kind}"
        );
        let mut keep = f(&[("minimum", 1e-4)]);
        keep["keep"] = json!("charge_and_flux");
        assert!(
            openkeito_model::load_str(&model(kind, keep, "0.19").to_string()).is_err(),
            "{kind}"
        );
    }
}

#[test]
fn a_signal_outside_the_limits_is_held_at_the_limit_with_a_warning() {
    // The signal falls from 0.2 H through 0 to -1: the inductance stops at
    // 10 mH, as with the signal held there; W272 counts the grid points.
    let model = |signal: Value| {
        json!({
            "format": "openkeito-model",
            "version": "0.19",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-3},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0},
                {"type": "controlled_inductor", "name": "L1", "nodes": ["b", "gnd"], "signal": "l",
                 "minimum_inductance_h": 10e-3, "maximum_inductance_h": 0.1, "initial_inductance_h": 0.1},
            ],
            "controls": [signal],
            "outputs": [{"type": "branch_current", "component": "L1"}],
        })
    };
    let limited = run_model(&model(
        json!({"type": "step", "name": "l", "time_s": 1e-3, "before": 0.2, "after": -1.0}),
    ));
    let within = run_model(&model(
        json!({"type": "step", "name": "l", "time_s": 1e-3, "before": 0.1, "after": 10e-3}),
    ));
    assert_eq!(column(&limited, "I(L1)"), column(&within, "I(L1)"));
    assert!(within.stats.warnings.is_empty());
    let w: Vec<_> = limited
        .stats
        .warnings
        .iter()
        .filter(|d| d.code == "W272")
        .collect();
    assert_eq!(w.len(), 1, "{:?}", limited.stats.warnings);
    assert!(
        w[0].message
            .contains("L1 (below the minimum at 200 and above the maximum at 100 grid points)"),
        "{}",
        w[0].message
    );
}
