//! The averaged grid-forming converter against closed-form solutions: a
//! power flow, the droop and the swing equation with their linearization,
//! the sharing of two converters, and the current limit during a fault.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model as run, Run};
use serde_json::{json, Value};

impl Run {
    /// The values of the column `name`, or of the signal `G1.<name>`.
    fn column(&self, name: &str) -> Vec<f64> {
        let signal = format!("S(G1.{name})");
        let k = self
            .columns
            .iter()
            .position(|n| n == name || *n == signal || *n == format!("S({name})"))
            .unwrap_or_else(|| panic!("no column {name} among {:?}", self.columns));
        self.rows.iter().map(|r| r[k]).collect()
    }

    /// Largest |column - value| over the rows with from <= t <= to.
    fn departure(&self, name: &str, (from, to): (f64, f64), value: f64) -> f64 {
        self.t
            .iter()
            .zip(self.column(name))
            .filter(|(t, _)| **t >= from - 1e-12 && **t <= to + 1e-12)
            .map(|(_, v)| (v - value).abs())
            .fold(0.0, f64::max)
    }

    /// The value of the column at the row closest to the time `t`.
    fn at(&self, name: &str, t: f64) -> f64 {
        let k = (0..self.t.len())
            .min_by(|&a, &b| (self.t[a] - t).abs().total_cmp(&(self.t[b] - t).abs()))
            .unwrap();
        self.column(name)[k]
    }

    fn warning_codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

/// Ratings of the converter of every test: 2 MVA, 6.6 kV, 50 Hz.
const S_MVA: f64 = 2.0;
const V_KV: f64 = 6.6;
const F_HZ: f64 = 50.0;

fn omega() -> f64 {
    2.0 * PI * F_HZ
}

fn z_base() -> f64 {
    V_KV * V_KV / S_MVA
}

/// `{"type": "signal", ...}` for the signals `names` of the converter G1
/// (or a full name with a dot of another one).
fn signals(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .map(|n| {
            let s = if n.contains(':') {
                n.replace(':', ".")
            } else {
                format!("G1.{n}")
            };
            json!({"type": "signal", "signal": s})
        })
        .collect()
}

/// The converter `name` at the bus `bus` with `fields` beyond its ratings.
fn converter_named(name: &str, bus: &str, fields: Value) -> Value {
    let mut c = json!({"type": "grid_forming_converter", "name": name, "bus": bus,
        "rated_power_mva": S_MVA, "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
        "active_power_control": {"type": "droop"}});
    for (k, v) in fields.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn converter(fields: Value) -> Value {
    converter_named("G1", "b1", fields)
}

/// A sequence impedance of `z_pu` per unit of the ratings with X/R = 10.
fn impedance(z_pu: f64) -> Value {
    let x = z_pu * z_base() / (1.0_f64 + 0.01).sqrt();
    let (r, l) = (x / 10.0, x / omega());
    json!({"type": "sequence", "r1_ohm": r, "l1_h": l, "r0_ohm": r, "l0_h": l})
}

type C = (f64, f64);

fn mul(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn add(a: C, b: C) -> C {
    (a.0 + b.0, a.1 + b.1)
}
fn scale(a: C, k: f64) -> C {
    (a.0 * k, a.1 * k)
}

/// The reactive power and the angle (degrees) at a bus held at 1 per unit
/// behind `z_pu` (X/R = 10) from a source of 1 per unit when p per unit is
/// injected: the angle by bisection on p = Re(v conj((v - 1) / z)).
fn voltage_flow(z_pu: f64, p: f64) -> (f64, f64) {
    let x = z_pu / (1.0_f64 + 0.01).sqrt();
    let z = (x / 10.0, x);
    let m = z.0 * z.0 + z.1 * z.1;
    let power = |delta: f64| {
        let v = (delta.cos(), delta.sin());
        let i = scale(mul(add(v, (-1.0, 0.0)), (z.0, -z.1)), 1.0 / m);
        mul(v, (i.0, -i.1))
    };
    let (mut lo, mut hi) = (0.0, PI / 2.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if power(mid).0 < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (power(lo).1, lo.to_degrees())
}

/// The model of the converter behind a grid impedance of 1 / scr per unit
/// from an ideal source of the rated voltage, with more components.
fn behind_grid(
    simulation: Value,
    scr: f64,
    fields: Value,
    more: Value,
    controls: Value,
    outputs: &[&str],
) -> Value {
    let mut components = vec![
        json!({"type": "three_phase_source", "name": "S1", "bus": "b0", "line_voltage_rms_v": V_KV * 1e3, "frequency_hz": F_HZ}),
        json!({"type": "coupled_rl", "name": "Z1", "buses": ["b0", "b1"], "impedance": impedance(1.0 / scr)}),
        converter(fields),
    ];
    components.extend(more.as_array().unwrap().iter().cloned());
    json!({"format": "openkeito-model", "version": "0.12", "simulation": simulation,
        "components": components, "controls": controls, "outputs": signals(outputs)})
}

/// The operating point of p per unit at 1 per unit of voltage behind a grid
/// of `scr`, and its reactive power.
fn voltage_point(scr: f64, p: f64) -> (Value, f64) {
    let (q, angle) = voltage_flow(1.0 / scr, p);
    (
        json!({"active_power_mw": p * S_MVA, "reactive_power_mvar": q * S_MVA,
            "voltage_kv": V_KV, "angle_deg": angle}),
        q,
    )
}

fn droop() -> Value {
    json!({"type": "droop", "droop_pu": 0.05, "filter_time_constant_s": 0.02})
}

fn machine(h: f64, d: f64) -> Value {
    json!({"type": "virtual_synchronous_machine", "inertia_constant_s": h, "damping_pu": d})
}

// ---------------------------------------------------------------------
// Closed forms of the circuits of the tests, in per unit of the ratings.

fn cdiv(a: C, b: C) -> C {
    let m = b.0 * b.0 + b.1 * b.1;
    scale(mul(a, (b.0, -b.1)), 1.0 / m)
}
fn conj(a: C) -> C {
    (a.0, -a.1)
}
fn abs(a: C) -> f64 {
    a.0.hypot(a.1)
}

/// The reactor and the virtual impedance of the defaults (0).
const ZV: C = (0.005, 0.15);

/// The impedance of `z_pu` with X/R = 10, as `impedance` gives it.
fn grid_z(z_pu: f64) -> C {
    let x = z_pu / (1.0_f64 + 0.01).sqrt();
    (x / 10.0, x)
}

/// Rows of `name` within [from, to].
fn window(r: &Run, name: &str, (from, to): (f64, f64)) -> Vec<(f64, f64)> {
    r.t.iter()
        .zip(r.column(name))
        .filter(|(t, _)| **t >= from - 1e-12 && **t <= to + 1e-12)
        .map(|(t, v)| (*t, v))
        .collect()
}

/// Slope of the least-squares line through the points.
fn slope(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    let (mt, mv) = points
        .iter()
        .fold((0.0, 0.0), |(a, b), (t, v)| (a + t / n, b + v / n));
    let (num, den) = points.iter().fold((0.0, 0.0), |(a, b), (t, v)| {
        (a + (t - mt) * (v - mv), b + (t - mt) * (t - mt))
    });
    num / den
}

/// The converter alone on a resistive load of p0 per unit at 1 per unit of
/// voltage, and a resistive load of dp per unit (at 1 per unit) switched on
/// at 0.1 s (a three-phase fault through its resistance that stays).
fn island(h: f64, end: f64, control: Value, p0: f64, dp: f64, outputs: &[&str]) -> Value {
    json!({"format": "openkeito-model", "version": "0.12",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": [
            converter(json!({"active_power_control": control,
                "operating_point": {"active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0, "voltage_kv": V_KV, "angle_deg": 0.0}})),
            {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
             "active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0},
            {"type": "fault", "name": "LD2", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
             "fault_resistance_ohm": z_base() / dp, "start_time_s": 0.1},
        ],
        "outputs": signals(outputs)})
}

/// The power of the island after the step, with the internal voltage of
/// the start: i = E / (z + R), p = |i|^2 R. The current control makes the
/// current that of z at the rated frequency, whatever the frequency.
fn island_power(p0: f64, dp: f64, f: f64) -> f64 {
    let e = abs(add((1.0, 0.0), mul(ZV, (p0, 0.0))));
    let r = 1.0 / (p0 + dp);
    let _ = f;
    let z = (ZV.0 + r, ZV.1);
    let i = e / abs(z);
    i * i * r
}

#[test]
fn a_run_from_a_power_flow_stays_at_its_operating_point() {
    // The converter delivers 0.8 per unit at 1 per unit of voltage behind
    // grids of short-circuit ratio 20, 3 and 1.2 (X/R 10), with a droop and
    // with a virtual synchronous machine. It starts at the operating point
    // of the power flow and stays there: what moves it is the chord of the
    // source within a step, as for the grid-following converter.
    for scr in [20.0, 3.0, 1.2] {
        let (op, q) = voltage_point(scr, 0.8);
        for control in [droop(), machine(2.0, 20.0)] {
            let model = behind_grid(
                json!({"time_step_s": 5e-5, "end_time_s": 1.0, "initialization": "steady_state"}),
                scr,
                json!({"active_power_control": control, "operating_point": op}),
                json!([]),
                json!([]),
                &["p", "q", "frequency_hz"],
            );
            assert!(diagnostics(&model).is_empty(), "{:?}", diagnostics(&model));
            let r = run(&model);
            assert!(
                r.warning_codes().is_empty(),
                "scr {scr}: {:?}",
                r.stats.warnings
            );
            let dp = r.departure("p", (0.0, 1.0), 0.8);
            let dq = r.departure("q", (0.0, 1.0), q);
            let df = r.departure("frequency_hz", (0.0, 1.0), F_HZ);
            println!(
                "scr {scr} {}: p {dp:.2e} q {dq:.2e} f {df:.2e}",
                control["type"]
            );
            // Within 1e-5 (measured 3.2e-6); with straight lines instead of
            // the sines of the rated frequency within the steps up to 4.4e-5
            // (q, scr 3), and the first case fails at 4.1e-5 (p, scr 20).
            assert!(dp < 1e-5 && dq < 1e-5, "scr {scr}: {dp:e} {dq:e}");
            // The loop of the converter is the one through the delays of
            // the limit and the virtual power, which a second pass confirms
            // at every grid point, and once more at t = 0, where the delay of
            // the virtual power gives its input.
            assert_eq!(r.stats.control_loop_iterations, 20_002);
        }
    }
}

#[test]
fn a_load_step_in_an_island_moves_the_frequency_by_the_droop() {
    // 0.5 per unit of load, 0.3 more at 0.1 s. In the steady state the
    // frequency is f0 (1 + m (p_ref - p)): it falls by m dp f0.
    let (p0, dp, m) = (0.5, 0.3, 0.05);
    let r = run(&island(5e-5, 1.0, droop(), p0, dp, &["p", "frequency_hz"]));
    let p = r.at("p", 1.0);
    let closed = island_power(p0, dp, r.at("frequency_hz", 1.0));
    // The circuit at 50 us: within 2e-5 (measured 1.5e-5 relative).
    assert!((p / closed - 1.0).abs() < 2e-5, "{p} {closed}");
    let df = r.at("frequency_hz", 1.0) - F_HZ;
    let expected = -m * (p - p0) * F_HZ;
    println!("droop: df {df} expected {expected}, p {p} closed {closed}");
    assert!((df / expected - 1.0).abs() < 1e-3, "{df} {expected}");
    let before = (r.at("frequency_hz", 0.099) - F_HZ).abs();
    assert!(before < 1e-4, "{before}");
}

#[test]
fn a_virtual_machine_starts_with_the_rate_of_change_of_its_inertia() {
    // H = 5 s, D = 1: right after the step of the load by dp the frequency
    // falls with dp f0 / (2 H), and that slope decays with 2 H / D = 10 s.
    // The slope is fitted over 50 to 150 ms after the step, when the
    // current has followed the voltage (its lag of 10 ms).
    let (p0, dp, h, d) = (0.5, 0.1, 5.0, 1.0);
    let r = run(&island(
        5e-5,
        0.3,
        machine(h, d),
        p0,
        dp,
        &["p", "frequency_hz"],
    ));
    let step = island_power(p0, dp, F_HZ) - p0;
    let t = 2.0 * h / d;
    let (t1, t2) = (0.05, 0.15);
    let expected = -step * F_HZ / (2.0 * h) * t * ((-t1 / t).exp() - (-t2 / t).exp()) / (t2 - t1);
    let measured = slope(&window(&r, "frequency_hz", (0.1 + t1, 0.1 + t2)));
    println!(
        "rocof {measured} expected {expected} (dp f0 / 2H = {})",
        -step * F_HZ / (2.0 * h)
    );
    assert!(
        (measured / expected - 1.0).abs() < 1e-2,
        "{measured} {expected}"
    );
}

/// The converter behind a grid of `scr` at p0 per unit and 1 per unit of
/// voltage, with its power reference stepped by dp at 0.1 s.
fn reference_step(
    h: f64,
    end: f64,
    scr: f64,
    p0: f64,
    dp: f64,
    fields: Value,
    outputs: &[&str],
) -> Value {
    let (op, _) = voltage_point(scr, p0);
    let mut fields = fields;
    fields["operating_point"] = op;
    fields["reference"] = json!({"active_power_mw": "p_set"});
    behind_grid(
        json!({"time_step_s": h, "end_time_s": end, "initialization": "steady_state"}),
        scr,
        fields,
        json!([]),
        json!([{"type": "step", "name": "p_set", "time_s": 0.1, "before": p0 * S_MVA, "after": (p0 + dp) * S_MVA}]),
        outputs,
    )
}

/// The power delivered at the bus behind `z_grid` from an internal voltage
/// e at the angle delta behind `ZV` (the grid source 1 per unit at 0), in
/// the steady state.
fn delivered(e: f64, delta: f64, z_grid: C) -> f64 {
    let ie = cdiv((e * delta.cos(), e * delta.sin()), add(ZV, z_grid));
    let ig = cdiv((-1.0, 0.0), add(ZV, z_grid));
    let v = add(add((1.0, 0.0), mul(z_grid, ie)), mul(z_grid, ig));
    mul(v, conj(add(ie, ig))).0
}

/// The equations of the converter behind `z_grid` without its limit and
/// with E fixed, in the frame of theta and per unit: the angle delta to the
/// grid source and the deviation dw of the frequency, the current i (the
/// reactor at the frequency of theta, with the current control of gains
/// x / (omega0 tau) and r / tau, the terminal voltage and x i fed forward)
/// and the integral z of its control, and the current i_c of the circuit
/// of the reference. The terminal voltage is that of the grid inductance at
/// the frequency of theta. They give the rates and the virtual power
/// Re(v conj(i_c)) that the frequency loop takes.
struct Linear {
    e: f64,
    p_ref: f64,
    k: f64,
    t: f64,
    z_grid: C,
}

impl Linear {
    fn rates(&self, s: &[f64; 8], p_virtual: Option<f64>) -> ([f64; 8], f64) {
        let (r, x, tau) = (ZV.0, ZV.1, 1e-3);
        let (kp, ki, w0) = (x / (omega() * tau), r / tau, omega());
        let (delta, dw) = (s[0], s[1]);
        let (i, z, ic) = ((s[2], s[3]), (s[4], s[5]), (s[6], s[7]));
        let error = add(ic, scale(i, -1.0));
        let drive = add(
            add(scale(error, kp), z),
            add(scale(i, -r), mul((0.0, -x * dw), i)),
        );
        let di = scale(drive, w0 / x);
        let dz = scale(error, ki);
        let (rg, xg) = self.z_grid;
        let v = add(
            add((delta.cos(), -delta.sin()), scale(i, rg)),
            add(scale(di, xg / w0), mul((0.0, xg * (1.0 + dw)), i)),
        );
        let dic = scale(
            add(add((self.e, 0.0), scale(v, -1.0)), scale(mul(ZV, ic), -1.0)),
            w0 / x,
        );
        let p = mul(v, conj(ic)).0;
        let ddw = (self.k * (self.p_ref - p_virtual.unwrap_or(p)) - dw) / self.t;
        ([w0 * dw, ddw, di.0, di.1, dz.0, dz.1, dic.0, dic.1], p)
    }

    /// The Jacobian of the rates, without the path through the virtual
    /// power (a), and the path through it (b).
    fn jacobians(&self, s: &[f64; 8]) -> ([[f64; 8]; 8], [[f64; 8]; 8]) {
        let (mut a, mut b) = ([[0.0; 8]; 8], [[0.0; 8]; 8]);
        let p0 = self.rates(s, None).1;
        for k in 0..8 {
            let (mut up, mut down) = (*s, *s);
            up[k] += 1e-7;
            down[k] -= 1e-7;
            let (fu, pu) = self.rates(&up, Some(p0));
            let (fd, pd) = self.rates(&down, Some(p0));
            for j in 0..8 {
                a[j][k] = (fu[j] - fd[j]) / 2e-7;
            }
            b[1][k] = -self.k / self.t * (pu - pd) / 2e-7;
        }
        (a, b)
    }

    /// The equilibrium from the state `s` (Newton's method).
    fn equilibrium(&self, mut s: [f64; 8]) -> [f64; 8] {
        for _ in 0..30 {
            let (f, _) = self.rates(&s, None);
            let (a, b) = self.jacobians(&s);
            let mut m: Vec<Vec<C>> = (0..8)
                .map(|j| (0..8).map(|k| (a[j][k] + b[j][k], 0.0)).collect())
                .collect();
            let mut rhs: Vec<C> = f.iter().map(|v| (*v, 0.0)).collect();
            solve(&mut m, &mut rhs);
            for k in 0..8 {
                s[k] -= rhs[k].0;
            }
        }
        s
    }

    /// The root of det(s I - a - e^{-s h} b) = 0 near `start` (Newton's
    /// method): the delay h of one step is that of the virtual power.
    fn root(&self, s: &[f64; 8], h: f64, start: C) -> C {
        let (a, b) = self.jacobians(s);
        let det = |z: C| {
            let delay = scale((((-z.1 * h).cos()), (-z.1 * h).sin()), (-z.0 * h).exp());
            let mut m: Vec<Vec<C>> = (0..8)
                .map(|j| {
                    (0..8)
                        .map(|k| {
                            let ab = add((-a[j][k], 0.0), scale(delay, -b[j][k]));
                            if j == k {
                                add(z, ab)
                            } else {
                                ab
                            }
                        })
                        .collect()
                })
                .collect();
            determinant(&mut m)
        };
        let mut z = start;
        for _ in 0..50 {
            let d = det(z);
            let slope = scale(
                add(
                    det(add(z, (1e-6, 0.0))),
                    scale(det(add(z, (-1e-6, 0.0))), -1.0),
                ),
                5e5,
            );
            z = add(z, scale(cdiv(d, slope), -1.0));
        }
        z
    }
}

/// Gaussian elimination with partial pivoting: m x = rhs, x into rhs.
fn solve(m: &mut [Vec<C>], rhs: &mut [C]) {
    let n = rhs.len();
    for c in 0..n {
        let p = (c..n)
            .max_by(|&i, &j| abs(m[i][c]).total_cmp(&abs(m[j][c])))
            .unwrap();
        m.swap(c, p);
        rhs.swap(c, p);
        for r in c + 1..n {
            let f = cdiv(m[r][c], m[c][c]);
            for k in c..n {
                m[r][k] = add(m[r][k], scale(mul(f, m[c][k]), -1.0));
            }
            rhs[r] = add(rhs[r], scale(mul(f, rhs[c]), -1.0));
        }
    }
    for c in (0..n).rev() {
        let mut v = rhs[c];
        for k in c + 1..n {
            v = add(v, scale(mul(m[c][k], rhs[k]), -1.0));
        }
        rhs[c] = cdiv(v, m[c][c]);
    }
}

/// The determinant by Gaussian elimination with partial pivoting.
fn determinant(m: &mut [Vec<C>]) -> C {
    let n = m.len();
    let mut det = (1.0, 0.0);
    for c in 0..n {
        let p = (c..n)
            .max_by(|&i, &j| abs(m[i][c]).total_cmp(&abs(m[j][c])))
            .unwrap();
        if p != c {
            m.swap(c, p);
            det = scale(det, -1.0);
        }
        det = mul(det, m[c][c]);
        for r in c + 1..n {
            let f = cdiv(m[r][c], m[c][c]);
            for k in c..n {
                m[r][k] = add(m[r][k], scale(mul(f, m[c][k]), -1.0));
            }
        }
    }
    det
}

/// The extrema (time, value) of the column after `from`, as the vertices
/// of the parabolas through three rows.
fn extrema(r: &Run, name: &str, from: f64) -> Vec<(f64, f64)> {
    let x = r.column(name);
    let mut out = Vec::new();
    for k in 1..x.len() - 1 {
        if r.t[k] < from {
            continue;
        }
        let (a, b, c) = (x[k - 1], x[k], x[k + 1]);
        if (b - a) * (c - b) < 0.0 {
            let d = a - 2.0 * b + c;
            let s = 0.5 * (a - c) / d;
            out.push((r.t[k] + s * r.h, b - 0.25 * (a - c) * s));
        }
    }
    out
}

#[test]
fn a_virtual_machine_swings_like_its_linearized_swing_equation() {
    // H = 2 s, D = 20 behind a grid of short-circuit ratio 5, without the
    // voltage droop (n_q = 0: E stays). After a step of the power reference
    // by 0.05 per unit the power swings as the root of the equations of the
    // converter linearized at the new operating point (`Linear`: the swing,
    // the circuit of the reference, the current control and the grid
    // inductance, with the delay of one step of the virtual power). The
    // classical 2 H s^2 + D s + omega0 K = 0, K = dP/d(delta) of the power
    // delivered from E behind the reactor and the grid impedance, leaves out
    // the electrical part and is printed for comparison.
    let (scr, p0, dp, h_s, d) = (5.0, 0.5, 0.05, 2.0, 20.0);
    let h = 5e-5;
    let model = reference_step(
        h,
        3.0,
        scr,
        p0,
        dp,
        json!({"active_power_control": machine(h_s, d), "reactive_power_droop_pu": 0.0}),
        &["p", "emf", "theta"],
    );
    let r = run(&model);
    let zg = grid_z(1.0 / scr);
    // The internal voltage and its angle at the start, from the power flow.
    let (q0, angle) = voltage_flow(1.0 / scr, p0);
    let v = (angle.to_radians().cos(), angle.to_radians().sin());
    let i = conj(cdiv((p0, q0), v));
    let e = add(v, mul(ZV, i));
    assert!(
        (abs(e) - r.at("emf", 0.0)).abs() < 1e-8,
        "{} {}",
        abs(e),
        r.at("emf", 0.0)
    );
    let target = p0 + dp;
    // The classical estimate.
    let e = abs(e);
    let mut delta = r.at("theta", 0.0);
    let slope_delta = |d: f64| (delivered(e, d + 1e-7, zg) - delivered(e, d - 1e-7, zg)) / 2e-7;
    for _ in 0..50 {
        delta -= (delivered(e, delta, zg) - target) / slope_delta(delta);
    }
    let k = slope_delta(delta);
    let classical_sigma = d / (4.0 * h_s);
    let classical_omega = (omega() * k / (2.0 * h_s) - classical_sigma.powi(2)).sqrt();
    // The linearized equations of the converter.
    let linear = Linear {
        e,
        p_ref: target,
        k: 1.0 / d,
        t: 2.0 * h_s / d,
        z_grid: zg,
    };
    let start = [delta, 0.0, i.0, i.1, ZV.0 * i.0, ZV.0 * i.1, i.0, i.1];
    let s = linear.equilibrium(start);
    assert!(linear.rates(&s, None).0.iter().all(|f| f.abs() < 1e-9));
    let root = linear.root(&s, h, (-classical_sigma, classical_omega));
    let (sigma, omega_d) = (-root.0, root.1);
    let undelayed = linear.root(&s, 0.0, root);
    // Period and decay from the extrema of p.
    let peaks = extrema(&r, "p", 0.12);
    let final_p = r.at("p", 3.0);
    assert!((final_p - target).abs() < 1e-4, "{final_p}");
    let n = 6.min(peaks.len());
    let period = 2.0 * (peaks[n - 1].0 - peaks[0].0) / (n - 1) as f64;
    let measured_omega = 2.0 * PI / period;
    let amplitude = |k: usize| (peaks[k].1 - target).abs();
    let measured_sigma = (amplitude(0) / amplitude(n - 1)).ln() / (peaks[n - 1].0 - peaks[0].0);
    println!(
        "swing: omega_d {measured_omega:.4} linear {omega_d:.4} (classical {classical_omega:.4}); \
         sigma {measured_sigma:.4} linear {sigma:.4} (without the delay {:.4}, classical \
         {classical_sigma:.4}); K {k:.4}",
        -undelayed.0
    );
    assert!(
        (measured_omega / omega_d - 1.0).abs() < 2e-3,
        "{measured_omega} {omega_d}"
    );
    assert!(
        (measured_sigma / sigma - 1.0).abs() < 2e-3,
        "{measured_sigma} {sigma}"
    );
}

#[test]
fn a_droop_with_its_filter_is_a_virtual_machine() {
    // D'Arco and Suul: a droop m with the lag T of the measured power is the
    // machine H = T / (2 m), D = 1 / m.
    let outputs = ["p", "q", "frequency_hz", "i_d", "i_q"];
    let case = |control: Value| {
        run(&reference_step(
            5e-5,
            1.0,
            3.0,
            0.6,
            0.2,
            json!({"active_power_control": control}),
            &outputs,
        ))
    };
    let (a, b) = (case(droop()), case(machine(0.02 / 0.1, 20.0)));
    for name in outputs {
        let worst = a
            .column(name)
            .iter()
            .zip(b.column(name))
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max);
        println!("equivalence {name}: {worst:e}");
        assert!(worst < 1e-12, "{name}: {worst:e}");
    }
    // And it moved.
    assert!((a.at("p", 1.0) - 0.8).abs() < 1e-3);
}

#[test]
fn two_converters_share_a_load_step_in_the_ratio_of_their_droops() {
    // G1 (m = 0.05) and G2 (m = 0.025) feed the bus b3 through equal lines
    // of 0.05 per unit, 1 per unit of load at first; 0.4 per unit more at
    // 0.1 s. In the steady state both have the frequency f0 (1 - m dp), so
    // m1 dp1 = m2 dp2.
    let zl = grid_z(0.05);
    let load = 1.0;
    let i = (load / 2.0, 0.0);
    let v1 = add((1.0, 0.0), mul(zl, i));
    let s1 = mul(v1, conj(i));
    let op = json!({"active_power_mw": s1.0 * S_MVA, "reactive_power_mvar": s1.1 * S_MVA,
        "voltage_kv": abs(v1) * V_KV, "angle_deg": v1.1.atan2(v1.0).to_degrees()});
    let gfm = |name: &str, bus: &str, m: f64| {
        converter_named(
            name,
            bus,
            json!({"active_power_control": {"type": "droop", "droop_pu": m},
            "operating_point": op}),
        )
    };
    let model = json!({"format": "openkeito-model", "version": "0.12",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 2.0, "initialization": "steady_state"},
        "components": [
            gfm("G1", "b1", 0.05), gfm("G2", "b2", 0.025),
            {"type": "coupled_rl", "name": "L1", "buses": ["b1", "b3"], "impedance": impedance(0.05)},
            {"type": "coupled_rl", "name": "L2", "buses": ["b2", "b3"], "impedance": impedance(0.05)},
            {"type": "three_phase_load", "name": "LD1", "bus": "b3", "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
             "active_power_mw": load * S_MVA, "reactive_power_mvar": 0.0},
            {"type": "fault", "name": "LD2", "bus": "b3", "phases": ["a", "b", "c"], "ground": true,
             "fault_resistance_ohm": z_base() / 0.4, "start_time_s": 0.1},
        ],
        "outputs": signals(&["p", "frequency_hz", "G2:p", "G2:frequency_hz"])});
    let r = run(&model);
    assert!(r.warning_codes().is_empty(), "{:?}", r.stats.warnings);
    let (p1, p2) = (r.at("p", 0.0), r.at("S(G2.p)", 0.0));
    assert!(
        (p1 - s1.0).abs() < 1e-5 && (p2 - s1.0).abs() < 1e-5,
        "{p1} {p2}"
    );
    let dp1 = r.at("p", 2.0) - p1;
    let dp2 = r.at("S(G2.p)", 2.0) - p2;
    let (f1, f2) = (r.at("frequency_hz", 2.0), r.at("S(G2.frequency_hz)", 2.0));
    println!(
        "sharing: dp1 {dp1} dp2 {dp2} ratio {} f {f1} {f2}",
        dp1 / dp2
    );
    assert!((dp1 / dp2 / 0.5 - 1.0).abs() < 1e-3, "{dp1} {dp2}");
    assert!((f1 - f2).abs() < 1e-9 && (f1 - F_HZ * (1.0 - 0.05 * dp1)).abs() < 1e-6);
}

const FAULT_OUTPUTS: [&str; 15] = [
    "p",
    "q",
    "frequency_hz",
    "theta",
    "i_d",
    "i_q",
    "i_d_cmd",
    "i_q_cmd",
    "i_ref.d",
    "i_ref.q",
    "limited",
    "limit_ratio",
    "p_virtual",
    "emf",
    "v_magnitude",
];

/// The converter at 0.8 per unit and 1 per unit of voltage behind a grid of
/// short-circuit ratio 10, with a three-phase fault at `bus` through
/// `r_pu` per unit from 0.1 to 0.25 s (opening at the current zeros).
/// `b2` is behind 0.2 per unit more.
fn fault_case(h: f64, switching: &str, fields: Value, bus: &str, r_pu: f64) -> Run {
    let scr = 10.0;
    let (op, _) = voltage_point(scr, 0.8);
    let mut fields = fields;
    fields["operating_point"] = op;
    let model = behind_grid(
        json!({"time_step_s": h, "end_time_s": 1.4, "initialization": "steady_state", "switching": switching}),
        scr,
        fields,
        json!([
            {"type": "coupled_rl", "name": "Z2", "buses": ["b1", "b2"], "impedance": impedance(0.2)},
            {"type": "fault", "name": "F1", "bus": bus, "phases": ["a", "b", "c"], "ground": true,
             "fault_resistance_ohm": r_pu * z_base(), "start_time_s": 0.1, "clear_time_s": 0.25},
        ]),
        json!([]),
        &FAULT_OUTPUTS,
    );
    run(&model)
}

/// The angle of the internal voltage less that of the grid source (the
/// angle 0 at t = 0, turning at omega0), unwrapped, in radians.
fn angle_to_grid(r: &Run) -> Vec<f64> {
    let theta = r.column("theta");
    let mut out = Vec::with_capacity(theta.len());
    let mut last = f64::NAN;
    let mut turns = 0.0;
    for (t, x) in r.t.iter().zip(theta) {
        let d = (x - omega() * t).rem_euclid(2.0 * PI);
        if last.is_finite() {
            if d - last > PI {
                turns -= 2.0 * PI;
            } else if last - d > PI {
                turns += 2.0 * PI;
            }
        }
        last = d;
        out.push(d + turns);
    }
    out
}

/// Time of the clearing of the fault: the last opening of its phases.
fn cleared(r: &Run) -> f64 {
    r.stats
        .events
        .iter()
        .filter(|e| e.action == "open")
        .map(|e| e.time_s)
        .fold(0.0, f64::max)
}

#[test]
fn a_fault_at_the_terminals_holds_the_current_and_the_converter_returns() {
    // A three-phase fault through 0.01 per unit at the terminals for 150 ms:
    // the current reference is limited to 1.1 per unit and the current
    // follows it; after the clearing the converter is a voltage source again
    // and comes back to 0.8 per unit within 1 s, its angle never more than
    // 180 degrees from that of the grid.
    let limit = 1.1;
    for (name, control) in [("droop", droop()), ("machine", machine(1.0, 50.0))] {
        let r = fault_case(
            5e-5,
            "interpolated",
            json!({"active_power_control": control}),
            "b1",
            0.01,
        );
        let magnitude: Vec<f64> = r
            .column("i_d")
            .iter()
            .zip(r.column("i_q"))
            .map(|(d, q)| d.hypot(q))
            .collect();
        let highest = magnitude.iter().cloned().fold(0.0, f64::max);
        let after_first_cycle =
            r.t.iter()
                .zip(&magnitude)
                .filter(|(t, _)| !(0.1..0.12).contains(*t))
                .map(|(_, m)| *m)
                .fold(0.0, f64::max);
        let end_of_fault = cleared(&r);
        let back =
            r.t.iter()
                .zip(r.column("p"))
                .filter(|(t, p)| **t > end_of_fault && (*p - 0.8).abs() > 0.008)
                .map(|(t, _)| *t)
                .fold(end_of_fault, f64::max);
        let angle = angle_to_grid(&r);
        let widest = angle
            .iter()
            .map(|a| (a - angle[0]).abs())
            .fold(0.0, f64::max);
        let limited: f64 = r.column("limited").iter().sum::<f64>() * r.h;
        println!(
            "{name}: |i| max {highest:.4} (after the first cycle {after_first_cycle:.4}), cleared {end_of_fault:.4}, \
             back within 1 % {:.3} s later, angle {:.1} deg at most from its start, limited {limited:.3} s",
            back - end_of_fault,
            widest.to_degrees()
        );
        assert!(highest < 1.02 * limit, "{name}: {highest}");
        assert!(back - end_of_fault < 1.0, "{name}: {back}");
        assert!(widest < PI, "{name}: {widest}");
        // During the fault the reference is at the limit, and the current
        // with it.
        let during = window(&r, "i_q", (0.15, 0.25));
        assert!(
            during.iter().all(|(_, q)| (q + limit).abs() < 5e-3),
            "{name}"
        );
    }
}

#[test]
fn after_a_long_fault_the_converter_leaves_its_limit_and_returns() {
    // Behind a short-circuit ratio of 1.2 at 0.8 per unit (as the example
    // grid_forming.json), a three-phase fault through 1e-3 per unit at the
    // terminals for 0.1 to 2 s. While the current is limited, the frequency
    // loop takes the virtual power with its gain scaled by the share of the
    // current: the loop has no stable equilibrium within the limit, so after
    // the clearing the converter leaves the limit and comes back to its
    // operating point (its angle to the grid the same up to whole turns;
    // after the fault of 2 s both have turned once more than the grid).
    // With these constants only: for converters that do not come back see
    // `a_converter_that_loses_synchronism_after_a_fault_is_reported`.
    // With the measured power instead it stayed at the limit to the end for
    // faults of 0.5 s and more (droop) and 1 s and more (machine), at 0.09
    // per unit and 50 Hz; without the scaling the machine slipped on without
    // end after faults of 0.5 s and more.
    let scr = 1.2;
    let (op, _) = voltage_point(scr, 0.8);
    let mut failed = Vec::new();
    for (name, control) in [("droop", droop()), ("machine", machine(2.0, 20.0))] {
        for length in [0.1, 0.5, 1.0, 2.0] {
            let end = 0.2 + length + 4.0;
            let model = behind_grid(
                json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
                scr,
                json!({"active_power_control": control, "operating_point": op}),
                json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
                    "fault_resistance_ohm": 1e-3 * z_base(), "start_time_s": 0.2, "clear_time_s": 0.2 + length}]),
                json!([]),
                &["p", "frequency_hz", "theta", "limited"],
            );
            let r = run(&model);
            let end_of_fault = cleared(&r);
            let released =
                r.t.iter()
                    .zip(r.column("limited"))
                    .filter(|(_, l)| *l > 0.5)
                    .map(|(t, _)| *t)
                    .fold(0.0, f64::max);
            let back =
                r.t.iter()
                    .zip(r.column("p"))
                    .filter(|(t, p)| **t > end_of_fault && (*p - 0.8).abs() > 0.008)
                    .map(|(t, _)| *t)
                    .fold(end_of_fault, f64::max);
            let angle = angle_to_grid(&r);
            let moved = angle[angle.len() - 1] - angle[0];
            let turns = (moved / (2.0 * PI)).round();
            let left = (moved - 2.0 * PI * turns).abs();
            let (p, f) = (r.at("p", end), r.at("frequency_hz", end));
            println!(
                "{name}, fault {length} s: limit released {:.3} s and p within 1 % {:.3} s after the \
                 clearing, {} turns, at the end p {p:.5} f {f:.5}, angle off by {:.1e} deg; warnings {:?}",
                released - end_of_fault,
                back - end_of_fault,
                turns as i64,
                left.to_degrees(),
                r.warning_codes()
            );
            if !(released < end_of_fault + 3.0
                && back < end - 0.5
                && (p - 0.8).abs() < 1e-3
                && (f - F_HZ).abs() < 1e-3
                && left < 1e-3
                && !r.warning_codes().contains(&"W296"))
            {
                failed.push(format!("{name} {length}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn a_converter_that_ends_at_its_limit_is_reported() {
    // A power reference beyond what the converter can give within its limit
    // (1.2 per unit for a limit of 1.1): it stays limited, and the run says
    // so (W296).
    let model = reference_step(5e-5, 0.4, 10.0, 0.8, 0.4, json!({}), &["p", "limited"]);
    let r = run(&model);
    assert_eq!(r.at("limited", 0.4), 1.0);
    let w: Vec<_> = r
        .stats
        .warnings
        .iter()
        .filter(|d| d.code == "W296")
        .collect();
    assert_eq!(w.len(), 1, "{:?}", r.stats.warnings);
    assert_eq!(w[0].path, "G1");
}

#[test]
fn a_converter_that_loses_synchronism_after_a_fault_is_reported() {
    // Behind a short-circuit ratio of 1.2, a fault through 1e-3 per unit at
    // the terminals, as in the test of long faults, but outside the
    // constants with which the converter comes back: a machine with less
    // inertia and damping (H = 1 s, D = 10), the active current first at the
    // limit, or 1 per unit of power. After the clearing the converter goes
    // in and out of its limit to the end of the run, 15 s later, a limit of
    // transient stability. W296 looks at the whole last 0.5 s of the run:
    // the first run is out of the limit at its last point.
    let scr = 1.2;
    let mut failed = Vec::new();
    for (name, h, d, p0, priority, length) in [
        ("H = 1 s, D = 10", 1.0, 10.0, 0.8, "reactive", 0.5),
        ("priority active", 2.0, 20.0, 0.8, "active", 1.0),
        ("1 per unit", 2.0, 20.0, 1.0, "reactive", 0.5),
    ] {
        let (op, _) = voltage_point(scr, p0);
        let end = 0.2 + length + 15.0;
        let model = behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
            scr,
            json!({"active_power_control": machine(h, d), "operating_point": op,
                "priority": priority}),
            json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
                "fault_resistance_ohm": 1e-3 * z_base(), "start_time_s": 0.2, "clear_time_s": 0.2 + length}]),
            json!([]),
            &["p", "theta", "limited"],
        );
        let r = run(&model);
        let limited = r.column("limited");
        let last =
            r.t.iter()
                .zip(&limited)
                .filter(|(_, l)| **l > 0.5)
                .map(|(t, _)| *t)
                .fold(0.0, f64::max);
        let tail: Vec<f64> =
            r.t.iter()
                .zip(&limited)
                .filter(|(t, _)| **t > end - 3.0)
                .map(|(_, l)| *l)
                .collect();
        let share = tail.iter().sum::<f64>() / tail.len() as f64;
        let angle = angle_to_grid(&r);
        let back = angle.len() - 1 - (5.0 / r.h).round() as usize;
        let turns = (angle[angle.len() - 1] - angle[back]) / (2.0 * PI);
        let w: Vec<_> = r
            .stats
            .warnings
            .iter()
            .filter(|d| d.code == "W296")
            .map(|d| d.path.as_str())
            .collect();
        println!(
            "{name}, fault {length} s: at the limit {:.0} % of the last 3 s, last {:.3} s before \
             the end; {turns:.2} turns against the grid in the last 5 s; W296 {w:?}",
            100.0 * share,
            end - last,
        );
        if !(share > 0.3 && share < 0.99 && w == ["G1"]) {
            failed.push(name);
        }
        if name.starts_with("H = 1") {
            // The last point alone would not have shown it.
            assert_eq!(limited[limited.len() - 1], 0.0, "{name}");
            assert!(end - last > 0.05, "{name}: {last}");
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn a_fault_that_does_not_reach_the_limit_runs_as_without_it() {
    // A fault behind 0.2 per unit through 2 per unit: the converter stays
    // within its limit, and the run equals one with a limit of 10.
    let fields = |limit: f64| json!({"current_limit_pu": limit});
    let (a, b) = (
        fault_case(5e-5, "interpolated", fields(1.1), "b2", 2.0),
        fault_case(5e-5, "interpolated", fields(10.0), "b2", 2.0),
    );
    let highest = a
        .column("i_d_cmd")
        .iter()
        .zip(a.column("i_q_cmd"))
        .map(|(d, q)| d.hypot(q))
        .fold(0.0, f64::max);
    println!("far fault: |i_cmd| at most {highest}");
    assert_eq!(a.column("limited").iter().sum::<f64>(), 0.0);
    assert!(a
        .column("i_d")
        .iter()
        .zip(a.column("i_q"))
        .all(|(d, q)| d.hypot(q) < 1.1));
    let dip = a.column("p").iter().cloned().fold(f64::INFINITY, f64::min);
    assert!(dip < 0.6, "the fault is felt: {dip}");
    let mut worst = 0.0_f64;
    for name in FAULT_OUTPUTS {
        for (x, y) in a.column(name).iter().zip(b.column(name)) {
            worst = worst.max((x - y).abs());
        }
    }
    println!("far fault: {worst:e}");
    assert!(worst <= 1e-12, "{worst:e}");
}

#[test]
fn the_priority_decides_what_is_left_during_a_fault() {
    // During the fault the reference asks for the current of E behind the
    // reactor into the fault, mostly reactive (-q) with some active part
    // through the resistance. With the reactive current first it takes the
    // limit; with the active current first that keeps its value up to the
    // limit and the reactive current gets what is left.
    let limit = 1.1_f64;
    let r = fault_case(5e-5, "grid", json!({"priority": "reactive"}), "b1", 0.01);
    let (d, q) = (r.at("i_d_cmd", 0.2), r.at("i_q_cmd", 0.2));
    assert!(q < -limit && d.abs() < q.abs(), "{d} {q}");
    assert!((r.at("i_ref.q", 0.2) + limit).abs() < 1e-12);
    assert!(r.at("i_ref.d", 0.2).abs() < 1e-12);
    // The current of the circuit of the reference carries the transient (dc)
    // part of a voltage source behind its reactor, which turns at f0 in the
    // frame and decays with x / (omega0 r): 95 ms without a virtual
    // resistance. With the active current first the limit follows it; a
    // virtual resistance of 0.05 per unit makes that 8.7 ms.
    let r = fault_case(
        5e-5,
        "grid",
        json!({"priority": "active", "virtual_resistance_pu": 0.05}),
        "b1",
        0.01,
    );
    let (d, q) = (r.at("i_d_cmd", 0.2), r.at("i_ref.q", 0.2));
    let kept = d.clamp(-limit, limit);
    assert!((r.at("i_ref.d", 0.2) - kept).abs() < 1e-12, "{d}");
    assert!(
        (q + (limit * limit - kept * kept).sqrt()).abs() < 1e-12,
        "{q}"
    );
    // The current follows the reference.
    println!(
        "active priority: i_d {} i_ref.d {} i_q {} i_ref.q {}",
        r.at("i_d", 0.2),
        r.at("i_ref.d", 0.2),
        r.at("i_q", 0.2),
        q
    );
    assert!((r.at("i_d", 0.2) - kept).abs() < 5e-3);
}

#[test]
fn the_voltage_integral_is_held_while_the_current_is_limited() {
    // With the integral of the terminal voltage (10 1/s) the internal
    // voltage would wind up during the fault, when the terminal voltage is
    // near 0; it is held instead, and after the clearing the converter
    // comes back to its operating point.
    let r = fault_case(
        5e-5,
        "interpolated",
        json!({"voltage_integral_gain_per_s": 10.0}),
        "b1",
        0.01,
    );
    let held = window(&r, "emf", (0.11, 0.25));
    let (lo, hi) = held
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (_, v)| {
            (a.min(*v), b.max(*v))
        });
    let before = r.at("emf", 0.099);
    println!("voltage integral: emf {before:.5} before, {lo:.5}..{hi:.5} during the fault");
    assert!(
        hi - lo < 0.02 && (hi - before).abs() < 0.02,
        "{lo} {hi} {before}"
    );
    let end_of_fault = cleared(&r);
    let back = window(&r, "p", (end_of_fault, 1.4))
        .iter()
        .filter(|(_, p)| (p - 0.8).abs() > 0.008)
        .map(|(t, _)| *t)
        .fold(end_of_fault, f64::max);
    assert!(back - end_of_fault < 1.0, "{back}");
}

#[test]
fn a_step_of_the_reference_converges_with_the_time_step() {
    // A step of the power reference by 0.2 per unit behind a grid of
    // short-circuit ratio 3, at 100, 50 and 25 us against 12.5 us, at the
    // grid points of each: the largest differences of p and q.
    let outputs = ["p", "q"];
    let case = |h: f64| run(&reference_step(h, 0.6, 3.0, 0.6, 0.2, json!({}), &outputs));
    let reference = case(1.25e-5);
    let difference = |h: f64| {
        let r = case(h);
        let every = (h / 1.25e-5).round() as usize;
        outputs
            .iter()
            .flat_map(|name| {
                let (a, b) = (r.column(name), reference.column(name));
                (0..a.len()).map(move |k| (a[k] - b[k * every]).abs())
            })
            .fold(0.0, f64::max)
    };
    let d = [difference(1e-4), difference(5e-5), difference(2.5e-5)];
    println!(
        "step at 100, 50, 25 us: {:.3e} {:.3e} {:.3e}, ratios {:.3} {:.3}",
        d[0],
        d[1],
        d[2],
        d[1] / d[0],
        d[2] / d[1]
    );
    assert!(d[1] < 0.5 * d[0] && d[2] < 0.5 * d[1], "{d:?}");
}

#[test]
fn the_fault_response_converges_with_the_time_step() {
    // The terminal fault at 50 and 25 us against 12.5 us, with the
    // switching instants within the steps; away from the start of the
    // fault (5 ms) and its clearing (25 ms), and the mean over the run.
    let reference = fault_case(1.25e-5, "interpolated", json!({}), "b1", 0.01);
    let difference = |h: f64| {
        let r = fault_case(h, "interpolated", json!({}), "b1", 0.01);
        let every = (h / 1.25e-5).round() as usize;
        let (mut away, mut sum, mut count) = (0.0_f64, 0.0, 0);
        for name in ["p", "i_d", "i_q"] {
            let (a, b) = (r.column(name), reference.column(name));
            for k in 0..a.len() {
                let (t, d) = (r.t[k], (a[k] - b[k * every]).abs());
                if !((0.0995..0.105).contains(&t) || (0.2495..0.275).contains(&t)) {
                    away = away.max(d);
                }
                sum += d;
                count += 1;
            }
        }
        (away, sum / count as f64)
    };
    let (coarse, fine) = (difference(5e-5), difference(2.5e-5));
    println!(
        "fault at 50, 25 us: away {:.3e} {:.3e}, mean {:.3e} {:.3e}",
        coarse.0, fine.0, coarse.1, fine.1
    );
    assert!(
        fine.0 < 0.5 * coarse.0 && fine.1 < 0.5 * coarse.1,
        "{coarse:?} {fine:?}"
    );
}

fn codes(model: &Value) -> Vec<&'static str> {
    diagnostics(model).iter().map(|d| d.code).collect()
}

#[test]
fn the_parameters_and_names_of_a_grid_forming_converter_are_checked() {
    let model = |fields: Value, controls: Value, initialization: &str, h: f64| {
        json!({"format": "openkeito-model", "version": "0.12",
            "simulation": {"time_step_s": h, "end_time_s": 0.01, "initialization": initialization},
            "components": [
                {"type": "three_phase_source", "name": "S1", "bus": "b1", "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0},
                converter(fields),
            ],
            "controls": controls})
    };
    let base = json!({"operating_point": {"active_power_mw": 1.0}});
    // The defaults are a valid model, also from the steady state.
    assert!(codes(&model(base.clone(), json!([]), "steady_state", 5e-5)).is_empty());
    assert!(codes(&model(json!({}), json!([]), "steady_state", 5e-5)).is_empty());

    // Values out of range.
    for (field, value) in [
        ("rated_power_mva", json!(0.0)),
        ("reactor_resistance_pu", json!(0.0)),
        ("current_limit_pu", json!(0.0)),
        ("current_time_constant_s", json!(0.0)),
        ("reactive_power_droop_pu", json!(-0.05)),
        ("reactive_power_filter_time_constant_s", json!(-1.0)),
        ("voltage_integral_gain_per_s", json!(-1.0)),
        ("virtual_resistance_pu", json!(-0.1)),
        ("virtual_reactance_pu", json!(-0.1)),
        (
            "active_power_control",
            json!({"type": "droop", "droop_pu": 0.0}),
        ),
        (
            "active_power_control",
            json!({"type": "droop", "filter_time_constant_s": 0.0}),
        ),
        ("active_power_control", machine(0.0, 20.0)),
        ("active_power_control", machine(2.0, -1.0)),
        ("reference", json!({"voltage_kv": 0.0})),
        ("reference", json!({"frequency_hz": -50.0})),
        (
            "operating_point",
            json!({"active_power_mw": 1.0, "voltage_kv": 0.0}),
        ),
    ] {
        let mut fields = base.clone();
        fields[field] = value;
        let d = diagnostics(&model(fields, json!([]), "none", 5e-5));
        assert_eq!(d.len(), 1, "{field}: {d:#?}");
        assert_eq!(d[0].code, "E130", "{field}");
        assert!(
            d[0].path.starts_with(&format!("components[1].{field}")),
            "{}",
            d[0].path
        );
    }

    // A set point names a signal that must exist.
    let by_signal = json!({"reference": {"active_power_mw": "p_cmd"}, "operating_point": {"active_power_mw": 1.0}});
    let d = diagnostics(&model(by_signal.clone(), json!([]), "none", 5e-5));
    assert_eq!(d[0].code, "E170");
    assert_eq!(d[0].path, "components[1].reference.active_power_mw");
    let controls =
        json!([{"type": "gain", "name": "p_cmd", "input": "G1.frequency_hz", "gain": 0.0}]);
    assert!(codes(&model(by_signal, controls, "none", 5e-5)).is_empty());
    // A block of the model must not take a name of the blocks of the
    // converter.
    let d = diagnostics(&model(
        base.clone(),
        json!([{"type": "constant", "name": "G1.x", "value": 1.0}]),
        "none",
        5e-5,
    ));
    assert_eq!(d[0].code, "E290");
    // A time step too long for the current control.
    assert_eq!(
        codes(&model(base.clone(), json!([]), "none", 5e-4)),
        ["W290"]
    );
    // No operating point and a set point that is a signal.
    let d = codes(&model(
        json!({"reference": {"voltage_kv": "v_cmd"}}),
        json!([{"type": "constant", "name": "v_cmd", "value": 6.6}]),
        "steady_state",
        5e-5,
    ));
    assert!(d.contains(&"W291"), "{d:?}");
    // A reference that is not the operating point.
    let mut fields = base.clone();
    fields["reference"] = json!({"active_power_mw": 0.5});
    assert_eq!(
        codes(&model(fields, json!([]), "steady_state", 5e-5)),
        ["W292"]
    );
    // An operating point beyond the current limit.
    let fields = json!({"operating_point": {"active_power_mw": 2.0, "reactive_power_mvar": 1.0}});
    assert_eq!(
        codes(&model(fields, json!([]), "steady_state", 5e-5)),
        ["W295"]
    );
    // A dc voltage below the voltage of the bus.
    let mut fields = base.clone();
    fields["dc_voltage_kv"] = json!(9.0);
    assert_eq!(codes(&model(fields, json!([]), "none", 5e-5)), ["W293"]);
    // An older version does not have the converter.
    let mut old = model(base, json!([]), "none", 5e-5);
    old["version"] = json!("0.11");
    assert_eq!(codes(&old), ["E102"]);
}

#[test]
fn a_converter_started_from_rest_builds_its_voltage() {
    // Without the steady-state initialization the converter starts from
    // rest at its reference voltage (E = 1 per unit) and the angle of its
    // operating point: on a resistive load of 2 per unit (0.5 at 1 per unit)
    // it settles at |1 / (z + 2)|^2 2.
    // Its frequency starts at the reference, with a droop and with a
    // machine (H = 5 s, D = 20): the lag of the frequency starts at 0, not
    // at the steady state of its first error p_ref - p = 0.5, which would be
    // a step of K (p_ref - p) at t = 0 (1.25 Hz for the machine).
    for control in [droop(), machine(5.0, 20.0)] {
        let mut model = island(5e-5, 0.5, control, 0.5, 0.3, &["p", "emf", "frequency_hz"]);
        model["simulation"]["initialization"] = json!("none");
        model["components"].as_array_mut().unwrap().truncate(2);
        let r = run(&model);
        assert!((r.at("emf", 0.0) - 1.0).abs() < 1e-12);
        assert_eq!(r.at("frequency_hz", 0.0), F_HZ);
        let p = r.at("p", 0.5);
        let closed = 2.0 / (abs(add(ZV, (2.0, 0.0))).powi(2));
        assert!((p / closed - 1.0).abs() < 1e-4, "{p} {closed}");
    }
    // From the steady state with a power reference that is not that of the
    // operating point (W292), the frequency also starts at the reference.
    let mut model = island(5e-5, 0.2, machine(5.0, 20.0), 0.5, 0.3, &["frequency_hz"]);
    model["components"][0]["reference"] = json!({"active_power_mw": 0.6 * S_MVA});
    assert_eq!(codes(&model), ["W292"]);
    assert_eq!(run(&model).at("frequency_hz", 0.0), F_HZ);
}

#[test]
fn the_dc_side_of_a_grid_forming_converter_gives_its_power() {
    // The island of 0.5 per unit fed from a dc source of 12 kV through dc
    // nodes: in the steady state the dc side gives what the bus takes plus
    // R |i|^2 of the reactor, as for the grid-following converter.
    let mut model = island(
        5e-5,
        0.2,
        droop(),
        0.5,
        0.3,
        &["p", "v_dc", "i_dc", "e_max"],
    );
    model["components"].as_array_mut().unwrap().truncate(2);
    let gfm = &mut model["components"][0];
    gfm["dc_nodes"] = json!(["dcp", "gnd"]);
    gfm["dc_voltage_kv"] = json!(12.0);
    model["components"].as_array_mut().unwrap().push(
        json!({"type": "voltage_source", "name": "VDC", "nodes": ["dcp", "gnd"],
            "waveform": {"type": "dc", "value": 12e3}, "initialization": "exclude"}),
    );
    model["outputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "branch_current", "component": "G1"}));
    assert!(codes(&model).is_empty(), "{:?}", diagnostics(&model));
    let r = run(&model);
    let r_ohm = 0.005 * z_base();
    let mut worst = 0.0_f64;
    let (p, vdc, idc) = (r.column("p"), r.column("v_dc"), r.column("I(G1.dc)"));
    let currents: Vec<Vec<f64>> = ["a", "b", "c"]
        .iter()
        .map(|ph| r.column(&format!("I(G1.{ph})")))
        .collect();
    for k in 0..r.t.len() {
        if r.t[k] < 0.1 {
            continue;
        }
        let loss: f64 = currents.iter().map(|i| r_ohm * i[k] * i[k]).sum();
        let balance = vdc[k] * idc[k] - (p[k] * S_MVA * 1e6 + loss);
        worst = worst.max(balance.abs() / (S_MVA * 1e6));
    }
    println!("dc balance: {worst:e}");
    assert!(worst < 1e-4, "{worst:e}");
    assert!((r.at("e_max", 0.2) - 1.2 * 12.0 / (2.4 * (2.0_f64 / 3.0).sqrt() * 6.6)).abs() < 1e-9);
}
