//! The grid-forming converter with an LC filter and the control of its
//! capacitor voltage (#96), its current limited by a virtual impedance
//! (#97), and a virtual synchronous machine damped against the frequency of
//! the grid from a phase-locked loop (#98), against closed-form solutions
//! and the equations of the converter linearized.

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

    /// The mean of the column over from <= t <= to.
    fn mean(&self, name: &str, (from, to): (f64, f64)) -> f64 {
        let v: Vec<f64> = self
            .t
            .iter()
            .zip(self.column(name))
            .filter(|(t, _)| **t >= from - 1e-12 && **t <= to + 1e-12)
            .map(|(_, v)| v)
            .collect();
        v.iter().sum::<f64>() / v.len() as f64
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

/// `{"type": "signal", ...}` for the signals `names` of the converter G1.
fn signals(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .map(|n| json!({"type": "signal", "signal": format!("G1.{n}")}))
        .collect()
}

/// The LC filter of the defaults, with `fields` changed.
fn lc(fields: Value) -> Value {
    let mut f = json!({"type": "lc"});
    for (k, v) in fields.as_object().unwrap() {
        f[k] = v.clone();
    }
    f
}

/// The converter G1 at the bus b1 with `fields` beyond its ratings.
fn converter(fields: Value) -> Value {
    let mut c = json!({"type": "grid_forming_converter", "name": "G1", "bus": "b1",
        "rated_power_mva": S_MVA, "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
        "active_power_control": {"type": "droop"}});
    for (k, v) in fields.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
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

/// The impedance of `z_pu` with X/R = 10, as `impedance` gives it.
fn grid_z(z_pu: f64) -> C {
    let x = z_pu / (1.0_f64 + 0.01).sqrt();
    (x / 10.0, x)
}

/// The reactive power and the angle (degrees) at a bus held at 1 per unit
/// behind `z_pu` (X/R = 10) from a source of 1 per unit when p per unit is
/// injected: the angle by bisection on p = Re(v conj((v - 1) / z)).
fn voltage_flow(z_pu: f64, p: f64) -> (f64, f64) {
    let z = grid_z(z_pu);
    let power = |delta: f64| {
        let v = (delta.cos(), delta.sin());
        let i = cdiv(add(v, (-1.0, 0.0)), z);
        mul(v, conj(i))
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
    json!({"format": "openkeito-model", "version": "0.13", "simulation": simulation,
        "components": components, "controls": controls, "outputs": signals(outputs)})
}

fn droop() -> Value {
    json!({"type": "droop", "droop_pu": 0.05, "filter_time_constant_s": 0.02})
}

fn machine(h: f64, d: f64) -> Value {
    json!({"type": "virtual_synchronous_machine", "inertia_constant_s": h, "damping_pu": d})
}

/// The time of the clearing of the fault: the last opening of its phases.
fn cleared(r: &Run) -> f64 {
    r.stats
        .events
        .iter()
        .filter(|e| e.action == "open")
        .map(|e| e.time_s)
        .fold(0.0, f64::max)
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

/// |(d, q)| of the columns `<d>` and `<q>`, row by row.
fn magnitude(r: &Run, d: &str, q: &str) -> Vec<f64> {
    r.column(d)
        .iter()
        .zip(r.column(q))
        .map(|(d, q)| d.hypot(q))
        .collect()
}

// ---------------------------------------------------------------------
// The equations of the converter with its LC filter in an island on a
// resistance, linearized.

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

/// The constants of the converter with its LC filter, in per unit.
#[derive(Clone, Copy)]
struct Filter {
    x_f: f64,
    r_f: f64,
    b_c: f64,
    r_d: f64,
    x_g: f64,
    r_g: f64,
    tau: f64,
    k_pv: f64,
    k_iv: f64,
    f: f64,
}

const N: usize = 13;

/// The converter in an island on a resistance r, in the frame of theta: the
/// current i_l of the sources through the reactor x_f (at the frequency of
/// theta) with its control (gains x_f / (omega0 tau) and r_f / tau, v_c
/// and x_f i_l fed forward) and the integral g of that control, the
/// voltage of the capacitor (behind r_d), the grid-side current i (x_g)
/// into r, the integral phi of the control of the capacitor voltage, the
/// deviation dw of the frequency (a droop with its lag) and the virtual
/// current i_v of E behind the grid-side reactor that the frequency loop
/// takes. They give the rates, the voltage e of the sources and the virtual
/// power, both of which reach the rest one step late.
struct Island {
    lc: Filter,
    e: f64,
    r: f64,
    p_ref: f64,
    k: f64,
    t: f64,
}

impl Island {
    fn rates(&self, s: &[f64; N], held: Option<(C, f64)>) -> ([f64; N], C, f64) {
        let Filter {
            x_f,
            r_f,
            b_c,
            r_d,
            x_g,
            r_g,
            tau,
            k_pv,
            k_iv,
            f,
        } = self.lc;
        let w0 = omega();
        let (kpc, kic) = (x_f / (w0 * tau), r_f / tau);
        let (il, vcap, io, g, phi) = (
            (s[0], s[1]),
            (s[2], s[3]),
            (s[4], s[5]),
            (s[6], s[7]),
            (s[8], s[9]),
        );
        let (dw, iv) = (s[10], (s[11], s[12]));
        let w = 1.0 + dw;
        let ic = add(il, scale(io, -1.0));
        let vc = add(vcap, scale(ic, r_d));
        let error = add((self.e, 0.0), scale(vc, -1.0));
        let iref = add(
            add(scale(error, k_pv), phi),
            add(scale(io, f), mul((0.0, b_c), vc)),
        );
        let e_now = add(
            add(scale(add(iref, scale(il, -1.0)), kpc), g),
            add(vc, mul((0.0, x_f), il)),
        );
        let v = scale(io, self.r);
        let p_now = mul(v, conj(iv)).0;
        let (e, p_v) = held.unwrap_or((e_now, p_now));
        let dil = scale(
            add(
                add(e, scale(vc, -1.0)),
                add(scale(il, -r_f), mul((0.0, -x_f * w), il)),
            ),
            w0 / x_f,
        );
        let dvcap = scale(add(ic, mul((0.0, -b_c * w), vcap)), w0 / b_c);
        let dio = scale(
            add(
                add(vc, scale(v, -1.0)),
                add(scale(io, -r_g), mul((0.0, -x_g * w), io)),
            ),
            w0 / x_g,
        );
        let dg = scale(add(iref, scale(il, -1.0)), kic);
        let dphi = scale(error, k_iv);
        let ddw = (self.k * (self.p_ref - p_v) - dw) / self.t;
        let div = scale(
            add(
                add((self.e, 0.0), scale(v, -1.0)),
                scale(mul((r_g, x_g), iv), -1.0),
            ),
            w0 / x_g,
        );
        (
            [
                dil.0, dil.1, dvcap.0, dvcap.1, dio.0, dio.1, dg.0, dg.1, dphi.0, dphi.1, ddw,
                div.0, div.1,
            ],
            e_now,
            p_now,
        )
    }

    /// The Jacobian of the rates with e and the virtual power held (a), and
    /// the paths through e (b) and through the virtual power (c).
    #[allow(clippy::type_complexity)]
    fn jacobians(&self, s: &[f64; N]) -> ([[f64; N]; N], [[f64; N]; N], [[f64; N]; N]) {
        let (mut a, mut b, mut c) = ([[0.0; N]; N], [[0.0; N]; N], [[0.0; N]; N]);
        let (_, e0, p0) = self.rates(s, None);
        for k in 0..N {
            let (mut up, mut down) = (*s, *s);
            up[k] += 1e-7;
            down[k] -= 1e-7;
            let (fu, eu, pu) = self.rates(&up, Some((e0, p0)));
            let (fd, ed, pd) = self.rates(&down, Some((e0, p0)));
            let (gu, _, _) = self.rates(&up, Some((eu, p0)));
            let (gd, _, _) = self.rates(&down, Some((ed, p0)));
            let (hu, _, _) = self.rates(&up, Some((e0, pu)));
            let (hd, _, _) = self.rates(&down, Some((e0, pd)));
            for j in 0..N {
                a[j][k] = (fu[j] - fd[j]) / 2e-7;
                b[j][k] = (gu[j] - gd[j]) / 2e-7 - a[j][k];
                c[j][k] = (hu[j] - hd[j]) / 2e-7 - a[j][k];
            }
        }
        (a, b, c)
    }

    /// The equilibrium from the state `s` (Newton's method).
    fn equilibrium(&self, mut s: [f64; N]) -> [f64; N] {
        for _ in 0..40 {
            let (f, _, _) = self.rates(&s, None);
            let (a, b, c) = self.jacobians(&s);
            let mut m: Vec<Vec<C>> = (0..N)
                .map(|j| (0..N).map(|k| (a[j][k] + b[j][k] + c[j][k], 0.0)).collect())
                .collect();
            let mut rhs: Vec<C> = f.iter().map(|v| (*v, 0.0)).collect();
            solve(&mut m, &mut rhs);
            for k in 0..N {
                s[k] -= rhs[k].0;
            }
        }
        s
    }

    /// The root of det(s I - a - e^{-s h} b - e^{-s h_p} c) = 0 near
    /// `start`: the voltage of the sources reaches the circuit one step
    /// late, and the frequency loop takes the virtual power of the grid
    /// point before.
    fn root(&self, s: &[f64; N], h: f64, h_p: f64, start: C) -> C {
        let (a, b, c) = self.jacobians(s);
        let delay = |z: C, h: f64| scale(((-z.1 * h).cos(), (-z.1 * h).sin()), (-z.0 * h).exp());
        let det = |z: C| {
            let (de, dp) = (delay(z, h), delay(z, h_p));
            let mut m: Vec<Vec<C>> = (0..N)
                .map(|j| {
                    (0..N)
                        .map(|k| {
                            let ab = add(
                                add((-a[j][k], 0.0), scale(de, -b[j][k])),
                                scale(dp, -c[j][k]),
                            );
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
        for _ in 0..60 {
            let d = det(z);
            let slope = scale(
                add(
                    det(add(z, (1e-5, 0.0))),
                    scale(det(add(z, (-1e-5, 0.0))), -1.0),
                ),
                5e4,
            );
            z = add(z, scale(cdiv(d, slope), -1.0));
        }
        z
    }
}

/// The best fit of z(t) = c_0 + sum_k (a_k e^{l_k t} + b_k e^{conj(l_k) t}) plus
/// sum_j d_j e^{r_j t} to the complex samples (t, z) of the d and q
/// components (z = d + j q): every oscillating mode of the real system
/// shows in z at +omega and -omega with the same rate. From the starting
/// rates; the coefficients by least squares, the rates by Gauss-Newton on
/// the residuals.
fn fit_modes(samples: &[(f64, C)], mut pairs: Vec<C>, mut reals: Vec<f64>) -> (Vec<C>, Vec<f64>) {
    let (np, nr) = (pairs.len(), reals.len());
    let n = 1 + 2 * np + nr;
    let residuals = |pairs: &[C], reals: &[f64]| -> Vec<f64> {
        let column = |k: usize, t: f64| -> C {
            let ex = |l: C| {
                let m = (l.0 * t).exp();
                (m * (l.1 * t).cos(), m * (l.1 * t).sin())
            };
            match k {
                0 => (1.0, 0.0),
                k if k <= 2 * np => {
                    let l = pairs[(k - 1) / 2];
                    if k % 2 == 1 {
                        ex(l)
                    } else {
                        ex(conj(l))
                    }
                }
                k => ((reals[k - 1 - 2 * np] * t).exp(), 0.0),
            }
        };
        // The normal equations of the complex least squares.
        let mut g = vec![vec![(0.0, 0.0); n]; n];
        let mut rhs = vec![(0.0, 0.0); n];
        for (t, z) in samples {
            let e: Vec<C> = (0..n).map(|k| column(k, *t)).collect();
            for j in 0..n {
                for k in 0..n {
                    g[j][k] = add(g[j][k], mul(conj(e[j]), e[k]));
                }
                rhs[j] = add(rhs[j], mul(conj(e[j]), *z));
            }
        }
        solve(&mut g, &mut rhs);
        let mut out = Vec::with_capacity(2 * samples.len());
        for (t, z) in samples {
            let mut model = (0.0, 0.0);
            for (k, c) in rhs.iter().enumerate() {
                model = add(model, mul(*c, column(k, *t)));
            }
            let r = add(*z, scale(model, -1.0));
            out.push(r.0);
            out.push(r.1);
        }
        out
    };
    let unknowns = 2 * np + nr;
    let moved = |pairs: &[C], reals: &[f64], p: usize, d: f64| {
        let (mut pairs, mut reals) = (pairs.to_vec(), reals.to_vec());
        if p < 2 * np {
            if p % 2 == 0 {
                pairs[p / 2].0 += d;
            } else {
                pairs[p / 2].1 += d;
            }
        } else {
            reals[p - 2 * np] += d;
        }
        (pairs, reals)
    };
    for _ in 0..40 {
        let r0 = residuals(&pairs, &reals);
        let jac: Vec<Vec<f64>> = (0..unknowns)
            .map(|p| {
                let (lp, rp) = moved(&pairs, &reals, p, 1e-4);
                residuals(&lp, &rp)
                    .iter()
                    .zip(&r0)
                    .map(|(a, b)| (a - b) / 1e-4)
                    .collect()
            })
            .collect();
        let mut m = vec![vec![(0.0, 0.0); unknowns]; unknowns];
        let mut rhs = vec![(0.0, 0.0); unknowns];
        for i in 0..unknowns {
            for j in 0..unknowns {
                m[i][j].0 = jac[i].iter().zip(&jac[j]).map(|(a, b)| a * b).sum();
            }
            rhs[i].0 = -jac[i].iter().zip(&r0).map(|(a, b)| a * b).sum::<f64>();
        }
        solve(&mut m, &mut rhs);
        for (p, step) in rhs.iter().enumerate() {
            let (lp, rp) = moved(&pairs, &reals, p, step.0);
            pairs = lp;
            reals = rp;
        }
    }
    (pairs, reals)
}

/// The converter with its LC filter alone on a resistive load of p0 per
/// unit (at 1 per unit of voltage), its voltage reference stepped by dv per
/// unit at 0.1 s, without the voltage droop (n_q = 0, so E steps with it).
fn island_step(h: f64, lc_test: Filter, p0: f64, dv: f64) -> Value {
    json!({"format": "openkeito-model", "version": "0.13",
        "simulation": {"time_step_s": h, "end_time_s": 0.25, "initialization": "steady_state"},
        "components": [
            converter(json!({"active_power_control": droop(), "reactive_power_droop_pu": 0.0,
                "filter": lc(json!({"capacitor_susceptance_pu": lc_test.b_c,
                    "damping_resistance_pu": lc_test.r_d,
                    "grid_side_resistance_pu": lc_test.r_g, "grid_side_reactance_pu": lc_test.x_g,
                    "voltage_control_proportional_gain_pu": lc_test.k_pv,
                    "voltage_control_integral_gain_per_s": lc_test.k_iv,
                    "current_feedforward_gain": lc_test.f})),
                "reference": {"voltage_kv": "v_set"},
                "operating_point": {"active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0, "voltage_kv": V_KV, "angle_deg": 0.0}})),
            {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
             "active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0},
        ],
        "controls": [{"type": "step", "name": "v_set", "time_s": 0.1, "before": V_KV, "after": V_KV * (1.0 + dv)}],
        "outputs": signals(&["vc_d", "vc_q", "emf"])})
}

#[test]
fn a_step_of_the_voltage_in_an_island_swings_as_the_linearized_converter() {
    // The converter with its LC filter on a resistance of 2 per unit (0.5
    // per unit of power), the voltage control tuned slower than the
    // defaults (k_p = 0.1, k_i = 300 1/s, the current fed forward with 1)
    // so that it swings: the step of 1 % of its voltage reference moves the
    // capacitor voltage with the roots of the equations of the converter
    // linearized after the step (`Island`, the form of Pogaku et al.: the
    // reactor with the current control, the capacitor behind its damping
    // resistance, the grid-side reactor and the load, the control of the
    // capacitor voltage, the droop with its lag and the circuit of the
    // virtual current, the voltage of the sources and the virtual power one
    // step late). Two pairs of roots near 660 rad/s (the d and q axes,
    // split by the turning frame) are fitted to the capacitor voltage over
    // 3 to 150 ms after the step, with the slower modes of the virtual
    // circuit (the dc part of its current, near omega0), of the current
    // control and of the droop.
    let lc_test = Filter {
        x_f: 0.15,
        r_f: 0.005,
        b_c: 0.05,
        r_d: 0.5,
        x_g: 0.15,
        r_g: 0.005,
        tau: 1e-3,
        k_pv: 0.1,
        k_iv: 300.0,
        f: 1.0,
    };
    let (p0, dv) = (0.5, 0.01);
    for (h, guess) in [
        (5e-5, [(-45.8, 636.0), (-57.8, 625.7)]),
        (2.5e-5, [(-54.4, 658.7), (-64.0, 647.9)]),
    ] {
        // The step leaves the steady state of the start (W220).
        let r = run(&island_step(h, lc_test, p0, dv));
        let e = r.at("emf", 0.2);
        assert!((e / r.at("emf", 0.0) - 1.0 - dv * 0.985).abs() < 1e-3);
        let island = Island {
            lc: lc_test,
            e,
            r: 1.0 / p0,
            p_ref: p0,
            k: 0.05,
            t: 0.02,
        };
        let mut start = [0.0; N];
        start[0] = p0;
        start[2] = e;
        start[4] = p0;
        start[11] = p0;
        let s = island.equilibrium(start);
        assert!(island.rates(&s, None).0.iter().all(|f| f.abs() < 1e-9));
        let roots = guess.map(|g| island.root(&s, h, h, g));
        let undelayed = roots.map(|z| island.root(&s, 0.0, 0.0, z));
        let samples: Vec<(f64, C)> =
            r.t.iter()
                .zip(r.column("vc_d"))
                .zip(r.column("vc_q"))
                .filter(|((t, _), _)| **t >= 0.103 && **t <= 0.25)
                .map(|((t, d), q)| (*t - 0.1, (d, q)))
                .collect();
        let slow = island.root(&s, h, h, (-8.0, 320.0));
        let (fitted, _) = fit_modes(&samples, vec![roots[0], roots[1], slow], vec![-10.5, -50.0]);
        for k in 0..2 {
            let (lin, fit) = (roots[k], fitted[k]);
            println!(
                "h {h}: mode {k}: fitted sigma {:.3} omega {:.3}, linearized {:.3} {:.3} \
                 (without the delay {:.3} {:.3})",
                -fit.0, fit.1, -lin.0, lin.1, -undelayed[k].0, undelayed[k].1
            );
            assert!(
                (fit.0 / lin.0 - 1.0).abs() < 1e-2,
                "{h} {k}: {fit:?} {lin:?}"
            );
            assert!(
                (fit.1 / lin.1 - 1.0).abs() < 1e-2,
                "{h} {k}: {fit:?} {lin:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------
// The damping against the frequency of the grid (#98).

/// The converter behind a grid of `scr` whose source steps its frequency by
/// df Hz at t0 (its angle is omega0 t plus 2 pi df (t - t0) from t0 on,
/// written one step ahead as the source follows its signals one step late).
#[allow(clippy::too_many_arguments)]
fn frequency_step(
    h: f64,
    end: f64,
    scr: f64,
    p0: f64,
    df: f64,
    t0: f64,
    fields: Value,
    outputs: &[&str],
) -> Value {
    let (op, _) = voltage_point(scr, p0);
    let mut fields = fields;
    fields["operating_point"] = op;
    let w0 = omega();
    json!({"format": "openkeito-model", "version": "0.13",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": [
            {"type": "three_phase_controlled_source", "name": "S1", "bus": "b0",
             "signals": ["S1_e.a", "S1_e.b", "S1_e.c"],
             "steady_state": {"line_voltage_rms_v": V_KV * 1e3, "angle_deg": 0.0}},
            {"type": "coupled_rl", "name": "Z1", "buses": ["b0", "b1"], "impedance": impedance(1.0 / scr)},
            converter(fields),
        ],
        "controls": [
            {"type": "ramp", "name": "S1_theta", "start_time_s": 0.0, "slope_per_s": w0, "initial": w0 * h},
            {"type": "ramp", "name": "S1_df", "start_time_s": t0 - h, "slope_per_s": 2.0 * PI * df, "initial": 0.0},
            {"type": "sum", "name": "S1_angle", "inputs": ["S1_theta", "S1_df"], "signs": [1.0, 1.0]},
            {"type": "constant", "name": "S1_ed", "value": (2.0_f64 / 3.0).sqrt() * V_KV * 1e3},
            {"type": "constant", "name": "S1_eq", "value": 0.0},
            {"type": "dq0_to_abc", "name": "S1_e", "d": "S1_ed", "q": "S1_eq", "angle": "S1_angle"},
        ],
        "outputs": signals(outputs)})
}

/// A machine of H and D damped against the frequency of a phase-locked loop
/// (natural frequency f_n), with the droop k (`None`: the default, D).
fn pll_machine(h: f64, d: f64, k: Option<f64>, f_n: f64) -> Value {
    let mut m = json!({"type": "virtual_synchronous_machine", "inertia_constant_s": h, "damping_pu": d,
        "damping_reference": "pll", "pll_natural_frequency_hz": f_n});
    if let Some(k) = k {
        m["droop_gain_pu"] = json!(k);
    }
    m
}

// ---------------------------------------------------------------------
// The LC filter (#96).

#[test]
fn a_run_with_an_lc_filter_from_a_power_flow_stays_at_its_operating_point() {
    // The converter with the LC filter of the defaults delivers 0.8 per
    // unit at 1 per unit of voltage behind grids of short-circuit ratio 20,
    // 3 and 1.2 (X/R 10), with a droop and with a virtual synchronous
    // machine. In the phasor solution its sources inject the current of
    // the bus and of the capacitor; at t = 0 the angle and E come from the
    // capacitor voltage, the integral of the voltage control from the
    // current of the sources: the powers and the capacitor voltage stay at
    // the operating point. What moves them is of second order in the time
    // step (the numerical damping of 2S-DIRK of the reactive energy of the
    // filter, which the integrals take up).
    let mut worst = [0.0_f64; 2];
    for (h, k) in [(5e-5, 0), (2.5e-5, 1)] {
        for scr in [20.0, 3.0, 1.2] {
            let (op, q) = voltage_point(scr, 0.8);
            for control in [droop(), machine(2.0, 20.0)] {
                let model = behind_grid(
                    json!({"time_step_s": h, "end_time_s": 1.0, "initialization": "steady_state"}),
                    scr,
                    json!({"active_power_control": control, "operating_point": op, "filter": lc(json!({}))}),
                    json!([]),
                    json!([]),
                    &["p", "q", "frequency_hz", "vc_d", "vc_q"],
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
                let dv = r.departure("vc_d", (0.0, 1.0), r.at("vc_d", 0.0));
                let df = r.departure("frequency_hz", (0.0, 1.0), F_HZ);
                println!(
                    "h {h} scr {scr} {}: p {dp:.2e} q {dq:.2e} v_c {dv:.2e} f {df:.2e}",
                    control["type"]
                );
                assert!(
                    dp < 5e-5 && dq < 5e-5 && dv < 2e-5,
                    "scr {scr}: {dp:e} {dq:e} {dv:e}"
                );
                worst[k] = worst[k].max(dp).max(dq);
            }
        }
    }
    // Halving the step takes a quarter of the departure.
    println!(
        "largest departure {:.2e} at 50 us, {:.2e} at 25 us",
        worst[0], worst[1]
    );
    assert!(worst[1] < 0.3 * worst[0], "{worst:?}");
}

/// The converter with the LC filter `filter` at 0.8 per unit behind a grid
/// of `scr` (`None`: alone on a resistance of 2 per unit, 0.5 per unit of
/// power), from the steady state, with its power reference raised by 0.05
/// per unit and its voltage reference by 1 % at 0.1 s, for 1.5 s.
fn reference_step(scr: Option<f64>, control: Value, filter: Value, h: f64) -> Value {
    let p0 = if scr.is_some() { 0.8 } else { 0.5 };
    let op = match scr {
        Some(scr) => voltage_point(scr, p0).0,
        None => json!({"active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0,
            "voltage_kv": V_KV, "angle_deg": 0.0}),
    };
    let fields = json!({"active_power_control": control, "operating_point": op, "filter": filter,
        "reference": {"active_power_mw": "p_set", "voltage_kv": "v_set"}});
    let controls = json!([
        {"type": "step", "name": "p_set", "time_s": 0.1, "before": p0 * S_MVA, "after": (p0 + 0.05) * S_MVA},
        {"type": "step", "name": "v_set", "time_s": 0.1, "before": V_KV, "after": 1.01 * V_KV},
    ]);
    let simulation = json!({"time_step_s": h, "end_time_s": 1.5, "initialization": "steady_state"});
    let outputs = ["p", "vc_d", "limited"];
    match scr {
        Some(scr) => behind_grid(simulation, scr, fields, json!([]), controls, &outputs),
        None => json!({"format": "openkeito-model", "version": "0.13", "simulation": simulation,
            "components": [
                converter(fields),
                {"type": "three_phase_load", "name": "LD1", "bus": "b1", "rated_voltage_kv": V_KV,
                 "rated_frequency_hz": F_HZ, "active_power_mw": p0 * S_MVA, "reactive_power_mvar": 0.0},
            ],
            "controls": controls, "outputs": signals(&outputs)}),
    }
}

/// How the response to the steps decays: the largest departure of p and of
/// v_c,d from their means over the last 0.3 s (1.2 to 1.5 s), over that
/// from 0.6 to 0.9 s (0 when what is left is below 1e-5 per unit, infinite
/// when the run fails or a value is not finite), and whether the current
/// reference was limited in the last 0.3 s. Below 0.5 the slowest mode
/// decays faster than ln 2 / 0.6 s = 1.2 1/s; a mode that grows gives more
/// than 1, and one that grows into the limit swings there with about 1.
fn decay(model: &Value) -> (f64, bool) {
    let Ok(r) = common::try_run(model) else {
        return (f64::INFINITY, false);
    };
    let mut ratio = 0.0_f64;
    for name in ["p", "vc_d"] {
        let last = r.mean(name, (1.2, 1.5));
        if !last.is_finite() {
            return (f64::INFINITY, false);
        }
        let end = r.departure(name, (1.2, 1.5), last);
        let before = r.departure(name, (0.6, 0.9), last);
        if end >= 1e-5 {
            ratio = ratio.max(end / before);
        }
    }
    (ratio, window_sum(&r, "limited", (1.2, 1.5)) > 0.0)
}

/// The cases of the choice of the defaults of the filter: behind
/// short-circuit ratios of 50, 20, 10, 3 and 1.2 and in an island, with a
/// droop of 5 % (20 ms) and machines of H = 2 s, D = 20 and H = 1 s, D = 10.
fn gain_cases() -> Vec<(Option<f64>, Value)> {
    let mut cases = Vec::new();
    for scr in [
        Some(50.0),
        Some(20.0),
        Some(10.0),
        Some(3.0),
        Some(1.2),
        None,
    ] {
        for control in [droop(), machine(2.0, 20.0), machine(1.0, 10.0)] {
            cases.push((scr, control));
        }
    }
    cases
}

#[test]
fn the_defaults_of_the_filter_are_stable_behind_a_strong_grid_and_in_an_island() {
    // The LC filter of the defaults (k_p = 3, k_i = 200 1/s, F = 0.75)
    // behind a short-circuit ratio of 50 and alone on a resistance, with a
    // droop and with the two machines: the response to a step of the power
    // and the voltage references decays (`decay` below 0.5), at 50 and 20
    // us. The sweep of the gains (`a_sweep_of_the_gains_of_the_voltage_control`)
    // runs these cases, the weaker grids and other gains.
    for h in [5e-5, 2e-5] {
        for (scr, control) in gain_cases() {
            if scr.is_some_and(|s| s < 50.0) {
                continue;
            }
            let (ratio, limited) = decay(&reference_step(scr, control.clone(), lc(json!({})), h));
            println!("h {h} scr {scr:?} {control}: decay {ratio:.3}, limited {limited}");
            assert!(
                ratio < 0.5 && !limited,
                "h {h} scr {scr:?} {control}: {ratio}"
            );
        }
    }
}

#[test]
#[ignore = "takes a few minutes; run by hand with --release"]
fn a_sweep_of_the_gains_of_the_voltage_control() {
    // The gains of the control of the capacitor voltage over a grid of 105
    // sets, k_p in {0.5, 1, 1.5, 2, 3, 4, 6}, k_i in {50, 100, 200, 400,
    // 800} 1/s and F in {0.5, 0.75, 1}, the other constants those of the
    // defaults, in the 18 cases of `gain_cases` at 50 us. A case is unstable
    // when its response grows (`decay` above 1.02) or swings at the current
    // limit to the end, slow when it decays slower than 1.2 1/s (`decay`
    // from 0.5 on). It prints the sets with an unstable or a slow case, and
    // the number of sets without one.
    let mut sets = Vec::new();
    for k_p in [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0] {
        for k_i in [50.0, 100.0, 200.0, 400.0, 800.0] {
            for f in [0.5, 0.75, 1.0] {
                sets.push((k_p, k_i, f));
            }
        }
    }
    let cases = gain_cases();
    let jobs: Vec<_> = sets
        .iter()
        .flat_map(|s| cases.iter().map(move |c| (*s, c.clone())))
        .collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let ratios = std::sync::Mutex::new(vec![(0.0, false); jobs.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(((k_p, k_i, f), (scr, control))) = jobs.get(k) else {
                    break;
                };
                let filter = lc(json!({"voltage_control_proportional_gain_pu": k_p,
                    "voltage_control_integral_gain_per_s": k_i, "current_feedforward_gain": f}));
                let value = decay(&reference_step(*scr, control.clone(), filter, 5e-5));
                ratios.lock().unwrap()[k] = value;
            });
        }
    });
    let ratios = ratios.into_inner().unwrap();
    let outcome = |set: usize, case: usize| {
        let (ratio, limited) = ratios[set * cases.len() + case];
        if ratio > 1.02 || limited {
            "unstable"
        } else if ratio >= 0.5 {
            "slow"
        } else {
            "fast"
        }
    };
    let (mut stable, mut fast) = (0, 0);
    let mut unstable_by_f = [0; 3];
    for (n, (k_p, k_i, f)) in sets.iter().enumerate() {
        let failed: Vec<String> = (0..cases.len())
            .filter(|&c| outcome(n, c) != "fast")
            .map(|c| {
                let (scr, control) = &cases[c];
                let control = match control["type"].as_str().unwrap() {
                    "droop" => "droop".to_string(),
                    _ => format!(
                        "machine H {} D {}",
                        control["inertia_constant_s"], control["damping_pu"]
                    ),
                };
                let at = scr.map_or("island".to_string(), |s| format!("scr {s}"));
                let (ratio, _) = ratios[n * cases.len() + c];
                format!("{at} {control}: {} {ratio:.2}", outcome(n, c))
            })
            .collect();
        let unstable = (0..cases.len()).any(|c| outcome(n, c) == "unstable");
        if !unstable {
            stable += 1;
        } else {
            unstable_by_f[[0.5, 0.75, 1.0].iter().position(|x| x == f).unwrap()] += 1;
        }
        if failed.is_empty() {
            fast += 1;
        } else {
            println!("k_p {k_p} k_i {k_i} F {f}: {failed:?}");
        }
    }
    println!(
        "of {} sets {stable} are stable in all {} cases and {fast} decay faster than 1.2 1/s in \
         all; sets with an unstable case for F = 0.5, 0.75, 1: {unstable_by_f:?}",
        sets.len(),
        cases.len()
    );
    let defaults = sets.iter().position(|s| *s == (3.0, 200.0, 0.75)).unwrap();
    assert!((0..cases.len()).all(|c| outcome(defaults, c) == "fast"));
}

/// The converter with the LC filter of the defaults at 0.8 per unit behind
/// a grid of `scr`, with a three-phase fault through 1e-3 per unit at its
/// bus from 0.2 s on for `length` s.
fn lc_fault(scr: f64, length: f64, end: f64, fields: Value, outputs: &[&str]) -> Run {
    let (op, _) = voltage_point(scr, 0.8);
    let mut fields = fields;
    fields["operating_point"] = op;
    if fields.get("filter").is_none() {
        fields["filter"] = lc(json!({}));
    }
    run(&behind_grid(
        json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
        scr,
        fields,
        json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
            "fault_resistance_ohm": 1e-3 * z_base(), "start_time_s": 0.2, "clear_time_s": 0.2 + length}]),
        json!([]),
        outputs,
    ))
}

/// The time after the clearing at which p was last more than 1 % away
/// from 0.8 per unit.
fn back_after(r: &Run) -> f64 {
    let end_of_fault = cleared(r);
    r.t.iter()
        .zip(r.column("p"))
        .filter(|(t, p)| **t > end_of_fault && (*p - 0.8).abs() > 0.008)
        .map(|(t, _)| *t)
        .fold(end_of_fault, f64::max)
        - end_of_fault
}

#[test]
fn a_fault_at_the_terminals_holds_the_current_of_the_sources_and_the_converter_returns() {
    // Behind a short-circuit ratio of 10, a fault at the terminals for 150
    // ms. The reference of the current of the sources is limited to 1.1 per
    // unit and the current of the sources stays within 2 % of it; the
    // grid-side current also carries the discharge of the capacitor into
    // the fault (a resonance of the capacitor and the grid-side reactor that
    // the converter does not limit), and during the fault the capacitor
    // current through the voltage left. After the clearing the converter is
    // a voltage source again and comes back to 0.8 per unit.
    let limit = 1.1;
    for (name, control) in [("droop", droop()), ("machine", machine(2.0, 20.0))] {
        let r = lc_fault(
            10.0,
            0.15,
            3.0,
            json!({"active_power_control": control}),
            &[
                "p",
                "theta",
                "i_d",
                "i_q",
                "il_d",
                "il_q",
                "il_magnitude",
                "limited",
            ],
        );
        let sources = magnitude(&r, "il_d", "il_q");
        // The signal of the magnitude of the current of the sources.
        assert!(sources
            .iter()
            .zip(r.column("il_magnitude"))
            .all(|(a, b)| (a - b).abs() < 1e-12));
        let grid = magnitude(&r, "i_d", "i_q");
        let highest = sources.iter().cloned().fold(0.0, f64::max);
        let grid_highest = grid.iter().cloned().fold(0.0, f64::max);
        let held: Vec<f64> =
            r.t.iter()
                .zip(&sources)
                .filter(|(t, _)| (0.25..0.35).contains(*t))
                .map(|(_, m)| *m)
                .collect();
        let held = held.iter().sum::<f64>() / held.len() as f64;
        let back = back_after(&r);
        let angle = angle_to_grid(&r);
        let widest = angle
            .iter()
            .map(|a| (a - angle[0]).abs())
            .fold(0.0, f64::max);
        println!(
            "{name}: |i| of the sources at most {highest:.4}, {held:.4} during the fault; grid side at \
             most {grid_highest:.4}; back within 1 % {back:.3} s after the clearing; angle {:.1} deg \
             at most from its start; {:?}",
            widest.to_degrees(),
            r.warning_codes()
        );
        assert!(highest < 1.02 * limit, "{name}: {highest}");
        assert!((held / limit - 1.0).abs() < 1e-2, "{name}: {held}");
        assert!(back < 2.5, "{name}: {back}");
        assert!(widest < PI, "{name}: {widest}");
        assert!(r.warning_codes().is_empty(), "{name}");
    }
}

#[test]
fn without_damping_the_resonance_of_the_filter_rings_while_the_current_is_limited() {
    // The same fault with the damping resistance 0: while the current of
    // the sources is held at its limit nothing damps the resonance of the
    // capacitor with the grid-side reactor (about 580 Hz, the time
    // constant of the grid-side reactor alone), and the current that
    // reaches the fault is not that of the limit. The default 0.5 per unit
    // in series with the capacitor damps it.
    let held = |rd: f64| {
        let r = lc_fault(
            10.0,
            0.15,
            0.4,
            json!({"active_power_control": droop(), "filter": lc(json!({"damping_resistance_pu": rd}))}),
            &["p", "i_d", "i_q"],
        );
        let grid = magnitude(&r, "i_d", "i_q");
        let window: Vec<f64> =
            r.t.iter()
                .zip(&grid)
                .filter(|(t, _)| (0.3..0.35).contains(*t))
                .map(|(_, m)| *m)
                .collect();
        let mean = window.iter().sum::<f64>() / window.len() as f64;
        let spread = window.iter().map(|m| (m - mean).abs()).fold(0.0, f64::max);
        (mean, spread)
    };
    let (undamped, damped) = (held(0.0), held(0.5));
    println!("grid-side current during the fault: r_d 0 {undamped:?}, r_d 0.5 {damped:?}");
    assert!(
        undamped.1 > 0.1 && damped.1 < 0.01,
        "{undamped:?} {damped:?}"
    );
    assert!((damped.0 - 1.1).abs() < 0.02, "{damped:?}");
}

/// The quasi-steady current of a fault at the terminals with the virtual
/// impedance of the limit: E = |z_g + r_f + k (I - I_th) (1 + j sigma)| I,
/// solved for I by bisection.
fn virtual_impedance_current(
    e: f64,
    z_g: C,
    r_f: f64,
    (threshold, k, sigma): (f64, f64, f64),
) -> f64 {
    let f = |i: f64| {
        let added = k * (i - threshold).max(0.0);
        abs(add(add(z_g, (r_f, 0.0)), (added, sigma * added))) * i - e
    };
    let (mut lo, mut hi) = (0.0, 20.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

// ---------------------------------------------------------------------
// The current limited by a virtual impedance (#97).

#[test]
fn a_virtual_impedance_holds_the_fault_current_at_its_algebraic_solution() {
    // Behind a short-circuit ratio of 10 and of 1.2, a fault at the
    // terminals for 0.5 s: the voltage control holds the capacitor voltage
    // at E - z_l i, so the grid-side current is that of E behind the
    // grid-side reactor, the fault resistance and the virtual impedance of
    // the limit at that current, E = |z_g + r_f + k (I - I_th) (1 + j
    // sigma)| I. With constants for which that current is below the limit
    // of 1.1 the saturation behind it does not act once the transient of
    // the fault is over. With those of the defaults (I_th = 1, sigma = 5 and
    // the gain with which the fault settles at the limit for E = 1) the
    // current is at the limit.
    for (scr, threshold, gain, sigma) in [
        (10.0, 0.95, 1.5, 5.0),
        (1.2, 0.95, 1.5, 5.0),
        (10.0, 0.9, 2.0, 3.0),
        (10.0, 1.0, f64::NAN, 5.0),
    ] {
        let method = if gain.is_nan() {
            json!({"type": "virtual_impedance"})
        } else {
            json!({"type": "virtual_impedance", "threshold_pu": threshold, "resistance_gain_pu": gain,
                "x_over_r": sigma})
        };
        let r = lc_fault(
            scr,
            0.5,
            3.0,
            json!({"active_power_control": droop(), "current_limit_method": method}),
            &[
                "p",
                "i_d",
                "i_q",
                "il_d",
                "il_q",
                "emf",
                "limited",
                "limit_active",
                "vi_resistance",
            ],
        );
        let window = (0.6, 0.7);
        let measured = r.mean_magnitude(window);
        let e = r.mean("emf", window);
        let saturated = window_sum(&r, "limited", window);
        let sources = magnitude(&r, "il_d", "il_q")
            .iter()
            .cloned()
            .fold(0.0, f64::max);
        let back = back_after(&r);
        assert_eq!(r.mean("limit_active", window), 1.0);
        if gain.is_nan() {
            println!(
                "scr {scr} defaults: |i| {measured:.5} at the limit 1.1 ({:+.2e}); saturated rows \
                 {saturated}; |i| of the sources at most {sources:.4}; back {back:.3} s after",
                measured / 1.1 - 1.0
            );
            assert!((measured / 1.1 - 1.0).abs() < 1e-2, "{measured}");
            continue;
        }
        let closed = virtual_impedance_current(e, (0.005, 0.15), 1e-3, (threshold, gain, sigma));
        println!(
            "scr {scr} threshold {threshold} k {gain} sigma {sigma}: |i| {measured:.5} closed form \
             {closed:.5} ({:+.2e}), E {e:.4}; saturated rows {saturated}; |i| of the sources at most \
             {sources:.4}; back within 1 % {back:.3} s after; {:?}",
            measured / closed - 1.0,
            r.warning_codes()
        );
        assert!(
            (measured / closed - 1.0).abs() < 1e-2,
            "{measured} {closed}"
        );
        assert_eq!(saturated, 0.0);
    }
}

/// The sum of the column over from <= t <= to.
fn window_sum(r: &Run, name: &str, (from, to): (f64, f64)) -> f64 {
    r.t.iter()
        .zip(r.column(name))
        .filter(|(t, _)| **t >= from && **t <= to)
        .map(|(_, v)| v)
        .sum()
}

impl Run {
    /// |(i_d, i_q)| of the grid-side current, or the column `name`.
    fn mean_magnitude(&self, (from, to): (f64, f64)) -> f64 {
        let m = magnitude(self, "i_d", "i_q");
        let v: Vec<f64> = self
            .t
            .iter()
            .zip(m)
            .filter(|(t, _)| **t >= from && **t <= to)
            .map(|(_, v)| v)
            .collect();
        v.iter().sum::<f64>() / v.len() as f64
    }
}

#[test]
fn below_its_threshold_the_virtual_impedance_runs_as_saturation() {
    // A fault behind 0.2 per unit through 2 per unit: the grid-side current
    // stays below the threshold of 1.05 per unit, the virtual impedance is 0,
    // and the run equals the one limited by saturation bit for bit.
    let outputs = [
        "p",
        "q",
        "frequency_hz",
        "theta",
        "i_d",
        "i_q",
        "il_d",
        "il_q",
        "vc_d",
        "vc_q",
        "emf",
    ];
    let case = |method: Value| {
        let (op, _) = voltage_point(10.0, 0.8);
        run(&behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": 1.0, "initialization": "steady_state"}),
            10.0,
            json!({"active_power_control": droop(), "operating_point": op, "filter": lc(json!({})),
                "current_limit_method": method}),
            json!([
                {"type": "coupled_rl", "name": "Z2", "buses": ["b1", "b2"], "impedance": impedance(0.2)},
                {"type": "fault", "name": "F1", "bus": "b2", "phases": ["a", "b", "c"], "ground": true,
                 "fault_resistance_ohm": 2.0 * z_base(), "start_time_s": 0.1, "clear_time_s": 0.25},
            ]),
            json!([]),
            &outputs,
        ))
    };
    let (a, b) = (
        case(json!({"type": "virtual_impedance", "threshold_pu": 1.05})),
        case(json!({"type": "saturation"})),
    );
    let highest = magnitude(&a, "i_d", "i_q")
        .iter()
        .cloned()
        .fold(0.0, f64::max);
    let dip = a.column("p").iter().cloned().fold(f64::INFINITY, f64::min);
    println!("far fault: |i| at most {highest:.4}, p down to {dip:.3}");
    assert!(highest < 1.05 && dip < 0.7, "{highest} {dip}");
    for name in outputs {
        assert_eq!(a.column(name), b.column(name), "{name}");
    }
}

#[test]
fn saturation_and_virtual_impedance_after_faults_of_several_lengths() {
    // Behind a short-circuit ratio of 1.2 at 0.8 per unit, faults at the
    // terminals of 0.1, 0.5 and 1 s: the largest currents of the sources
    // and of the grid side, and whether and when the converter comes back
    // (p within 1 % for good; W296 if it is still at a limit within the last
    // 0.5 s). The droop (5 %, 20 ms) comes back after all of them, with one
    // turn more than the grid after the fault of 1 s. The machine (H = 2 s,
    // D = 20) limited by saturation comes back after 0.1 and 0.5 s and not
    // after 1 s (with the reactor alone it came back after 2 s: with the LC
    // filter and its voltage control the limit of transient stability is
    // another one); limited by the virtual impedance it comes back after all
    // three.
    let mut table = Vec::new();
    for (name, control) in [("droop", droop()), ("machine", machine(2.0, 20.0))] {
        for method in ["saturation", "virtual_impedance"] {
            for length in [0.1, 0.5, 1.0] {
                let end = 0.2 + length + 4.0;
                let r = lc_fault(
                    1.2,
                    length,
                    end,
                    json!({"active_power_control": control, "current_limit_method": {"type": method}}),
                    &["p", "theta", "i_d", "i_q", "il_d", "il_q"],
                );
                let sources = magnitude(&r, "il_d", "il_q")
                    .iter()
                    .cloned()
                    .fold(0.0, f64::max);
                let grid = magnitude(&r, "i_d", "i_q")
                    .iter()
                    .cloned()
                    .fold(0.0, f64::max);
                let back = back_after(&r);
                let angle = angle_to_grid(&r);
                let turns = ((angle[angle.len() - 1] - angle[0]) / (2.0 * PI)).round();
                let returned =
                    !r.warning_codes().contains(&"W296") && back < end - 0.2 - length - 1.0;
                println!(
                    "{name} {method} {length} s: |i| sources {sources:.4} grid {grid:.4}; back {back:.3} s; \
                     turns {turns}; {:?}",
                    r.warning_codes()
                );
                table.push((name, method, length, returned));
            }
        }
    }
    let expected = |name: &str, method: &str, length: f64| {
        name == "droop" || method == "virtual_impedance" || length < 0.9
    };
    for (name, method, length, returned) in table {
        assert_eq!(
            returned,
            expected(name, method, length),
            "{name} {method} {length}"
        );
    }
}

#[test]
fn a_converter_with_an_lc_filter_that_ends_at_its_limit_is_reported() {
    // A power reference beyond what the converter can give within its limit
    // (1.2 per unit for a limit of 1.1): with saturation it stays limited,
    // with the virtual impedance the impedance acts to the end (the signal
    // limit_active); W296 either way (both converters lose synchronism).
    // At 0.9 per unit with a threshold of 0.85 the virtual impedance acts to
    // the end and the saturation does not: W296 from limit_active alone. A
    // converter at 0.8 per unit below the threshold of 1 is not reported.
    for (method, p, threshold) in [
        ("saturation", 1.2, 1.0),
        ("virtual_impedance", 1.2, 1.0),
        ("virtual_impedance", 0.9, 0.85),
        ("virtual_impedance", 0.8, 1.0),
    ] {
        let (op, _) = voltage_point(10.0, 0.8);
        let r = run(&behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": 1.5, "initialization": "steady_state"}),
            10.0,
            json!({"active_power_control": droop(), "operating_point": op, "filter": lc(json!({})),
                "current_limit_method": if method == "saturation" { json!({"type": method}) }
                    else { json!({"type": method, "threshold_pu": threshold}) },
                "reference": {"active_power_mw": "p_set"}}),
            json!([]),
            json!([{"type": "step", "name": "p_set", "time_s": 0.1, "before": 0.8 * S_MVA, "after": p * S_MVA}]),
            &["p", "limited"],
        ));
        let w: Vec<_> = r
            .stats
            .warnings
            .iter()
            .filter(|d| d.code == "W296")
            .collect();
        let limited = window_sum(&r, "limited", (1.0, 1.5));
        println!(
            "{method} {p}: p at the end {:.4}, saturated rows in the last 0.5 s {limited}, {:?}",
            r.at("p", 1.5),
            r.warning_codes()
        );
        assert_eq!(
            w.len(),
            usize::from(p > 0.85),
            "{method} {p}: {:?}",
            r.stats.warnings
        );
        if p == 0.9 {
            assert_eq!(limited, 0.0);
        }
    }
}

/// A run behind a short-circuit ratio of 10 from the steady state of a power
/// flow at p per unit, limited by the virtual impedance of the defaults
/// with the gain `gain` (None: that of the defaults, 1.49) and the lag of
/// the current `lag`, with the reference `p_set` stepping to `after` per
/// unit at 0.5 s (none when it is p), and the diagnostics of validation and the reactive power
/// of the operating point.
fn above_threshold(
    control: Value,
    (p, after): (f64, f64),
    gain: Option<f64>,
    lag: f64,
    end: f64,
) -> (Vec<&'static str>, Run, f64) {
    let (op, q) = voltage_point(10.0, p);
    let mut method = json!({"type": "virtual_impedance", "filter_time_constant_s": lag});
    if let Some(k) = gain {
        method["resistance_gain_pu"] = json!(k);
    }
    let mut fields = json!({"active_power_control": control, "operating_point": op,
        "filter": lc(json!({})), "current_limit_method": method});
    let mut controls = json!([]);
    if after != p {
        fields["reference"] = json!({"active_power_mw": "p_set"});
        controls = json!([{"type": "step", "name": "p_set", "time_s": 0.5, "before": p * S_MVA,
            "after": after * S_MVA}]);
    }
    let model = behind_grid(
        json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
        10.0,
        fields,
        json!([]),
        controls,
        &["p", "q", "i_magnitude", "vi_resistance", "p_virtual"],
    );
    let codes: Vec<_> = diagnostics(&model).iter().map(|d| d.code).collect();
    (codes, run(&model), q)
}

#[test]
fn an_operating_point_above_the_threshold_of_the_virtual_impedance_starts_in_its_steady_state() {
    // From 1.05 per unit (a current of 1.051, above the threshold of 1). E
    // starts with the virtual impedance of the limit at that current in it,
    // E e^{j theta} = v_c + (z_v + z_l) i, and the virtual circuit of the
    // frequency loop takes z_l at most at that value, so the operating
    // point is a steady state. With a gain of 0.1 the droop and the machine
    // stay at it for 5 s (the virtual impedance acts to the end: W296;
    // validation says the operating point is above the threshold: W297).
    // With the gain of the defaults (1.49, a slope d(|z_l| I)/dI =
    // k |1 + j sigma| (2I - I_th) of 8.4 per unit) the run starts at the
    // operating point too, but that steady state is unstable: with the lag
    // of the defaults (20 ms) it swings near 100 Hz, the loop of the lag of
    // |i| and the slope of the reactance of z_l through the grid-side
    // inductance (not the voltage control: a stiffer voltage control does
    // not remove it, sigma <= 1 damps it), and the converter leaves the
    // operating point within 0.2 s; with a lag of 50 ms a slow instability
    // that involves the frequency control (the angle) is left, the reactive
    // power drifting away (by 5e-4 per unit over 3 s and 9e-3 over 8 s; it
    // stays with the voltage droop at 0). Below the
    // threshold (0.95 per unit) nothing is reported and the run stays at its
    // operating point.
    for (name, control) in [("droop", droop()), ("machine", machine(2.0, 20.0))] {
        let (codes, r, q) = above_threshold(control.clone(), (1.05, 1.05), Some(0.1), 0.02, 5.0);
        let (dp, dq) = (
            r.departure("p", (0.0, 5.0), 1.05),
            r.departure("q", (0.0, 5.0), q),
        );
        println!(
            "{name} 1.05, gain 0.1: {codes:?}; R {:.4}; p within {dp:.2e}, q within {dq:.2e}; {:?}",
            r.at("vi_resistance", 5.0),
            r.warning_codes()
        );
        assert_eq!(codes, ["W297"]);
        assert!(r.at("vi_resistance", 5.0) > 0.004);
        assert!(dp < 5e-5 && dq < 5e-5, "{dp} {dq}");
        assert_eq!(r.warning_codes(), ["W296"], "{:?}", r.stats.warnings);

        let (_, r, _) = above_threshold(control.clone(), (1.05, 1.05), None, 0.02, 0.4);
        let early = r.departure("p", (0.0, 0.01), 1.05);
        let late = r.departure("p", (0.0, 0.4), 1.05);
        // The frequency of the swing from the upward crossings of |i|
        // through its mean over 0.2-0.4 s (with a band of 0.01 per unit).
        let m = r.column("i_magnitude");
        let window: Vec<usize> = (0..m.len()).filter(|&k| r.t[k] > 0.2).collect();
        let mean = window.iter().map(|&k| m[k]).sum::<f64>() / window.len() as f64;
        let (mut below, mut ups) = (false, Vec::new());
        for &k in &window {
            if m[k] < mean - 0.01 {
                below = true;
            } else if below && m[k] > mean + 0.01 {
                below = false;
                ups.push(r.t[k]);
            }
        }
        let frequency = (ups.len() - 1) as f64 / (ups[ups.len() - 1] - ups[0]);
        println!(
            "{name} 1.05, defaults: p within {early:.2e} over 10 ms, then {late:.3}; swing \
             {frequency:.0} Hz; {:?}",
            r.warning_codes()
        );
        assert!(early < 1e-5, "{early}");
        assert!(late > 0.05, "{late}");
        assert!((80.0..120.0).contains(&frequency), "{frequency}");
        assert!(r.warning_codes().contains(&"W220"));

        let (_, r, q) = above_threshold(control.clone(), (1.05, 1.05), None, 0.05, 8.0);
        let (dp, early, late) = (
            r.departure("p", (0.0, 3.0), 1.05),
            r.departure("q", (0.0, 3.0), q),
            r.departure("q", (0.0, 8.0), q),
        );
        println!(
            "{name} 1.05, defaults, lag 50 ms: p within {dp:.2e}, q {early:.2e} over 3 s, \
             {late:.2e} over 8 s"
        );
        assert!(
            dp < 5e-5 && early < 1e-3 && late > 5e-3,
            "{dp} {early} {late}"
        );

        let (codes, r, q) = above_threshold(control, (0.95, 0.95), None, 0.02, 1.0);
        let (dp, dq) = (
            r.departure("p", (0.0, 1.0), 0.95),
            r.departure("q", (0.0, 1.0), q),
        );
        println!("{name} 0.95: {codes:?}; p within {dp:.2e}, q within {dq:.2e}");
        assert!(codes.is_empty(), "{codes:?}");
        assert!(dp < 5e-5 && dq < 5e-5, "{dp} {dq}");
        assert!(r.warning_codes().is_empty(), "{:?}", r.stats.warnings);
    }
}

#[test]
fn from_above_the_threshold_the_virtual_circuit_follows_the_limit_down_only() {
    // From 1.05 per unit (gain 0.15, lag 50 ms) the reference steps at
    // 0.5 s. Down to 0.95 per unit, below the threshold, the virtual
    // impedance of the limit vanishes and so does that of the virtual
    // circuit: the power settles at its reference. Up to 1.08 per unit the
    // virtual circuit keeps the impedance of the start while that of the
    // limit grows, so its power is the reference and the converter delivers
    // less.
    for after in [0.95, 1.08] {
        let (_, r, _) = above_threshold(droop(), (1.05, after), Some(0.15), 0.05, 3.0);
        let (p, pv) = (r.mean("p", (2.5, 3.0)), r.mean("p_virtual", (2.5, 3.0)));
        println!(
            "1.05 to {after}: p {p:.5}, p_virtual {pv:.5}, R {:.4} (at the start {:.4}); {:?}",
            r.at("vi_resistance", 3.0),
            r.at("vi_resistance", 0.0),
            r.warning_codes()
        );
        assert!((pv - after).abs() < 1e-4, "{pv}");
        if after < 1.0 {
            assert!((p - after).abs() < 1e-4, "{p}");
        } else {
            assert!(p < after - 1e-3 && p > 1.0, "{p}");
        }
    }
}

// ---------------------------------------------------------------------
// The damping against the frequency of the grid (#98).

#[test]
fn a_machine_damped_against_the_frequency_of_the_grid_keeps_only_its_droop() {
    // Behind a short-circuit ratio of 10 at 0.5 per unit, the frequency of
    // the grid steps by -0.2 Hz at 0.5 s. Damped against the reference
    // frequency the machine takes dP = -D df / f0 (the droop 1 / D); damped
    // against the frequency of a phase-locked loop the damping term vanishes
    // in the steady state and the droop k is left: dP = -k df / f0, the
    // same for D = 20 and D = 40, and 0 for k = 0 (the power returns to its
    // reference). With the reactor alone and with the LC filter.
    let (scr, p0, df) = (10.0, 0.5, -0.2);
    for filter in [Value::Null, lc(json!({}))] {
        let mut results = Vec::new();
        for (name, control, k) in [
            ("reference, D = 20", machine(2.0, 20.0), 20.0),
            (
                "pll, D = 20, k = D",
                pll_machine(2.0, 20.0, None, 20.0),
                20.0,
            ),
            (
                "pll, D = 20, k = 5",
                pll_machine(2.0, 20.0, Some(5.0), 20.0),
                5.0,
            ),
            (
                "pll, D = 40, k = 5",
                pll_machine(2.0, 40.0, Some(5.0), 20.0),
                5.0,
            ),
            (
                "pll, D = 20, k = 0",
                pll_machine(2.0, 20.0, Some(0.0), 20.0),
                0.0,
            ),
        ] {
            let mut fields = json!({"active_power_control": control});
            if !filter.is_null() {
                fields["filter"] = filter.clone();
            }
            let r = run(&frequency_step(
                5e-5,
                8.0,
                scr,
                p0,
                df,
                0.5,
                fields,
                &["p", "frequency_hz"],
            ));
            let dp = r.mean("p", (7.5, 8.0)) - p0;
            let expected = -k * df / F_HZ;
            let f = r.mean("frequency_hz", (7.5, 8.0));
            println!(
                "{} {name}: dP {dp:.6} expected {expected:.6} ({:.1e}), f {f:.5}",
                if filter.is_null() { "reactor" } else { "lc" },
                (dp - expected) / expected.abs().max(1e-3)
            );
            // Within 0.1 % (of 0.02 for k = 0).
            assert!(
                (dp - expected).abs() < 1e-3 * expected.abs().max(0.02),
                "{name}: {dp} {expected}"
            );
            assert!((f - F_HZ - df).abs() < 1e-3, "{name}: {f}");
            results.push(dp);
        }
        // D does not move the quasi-steady power with the damping against
        // the phase-locked loop.
        assert!((results[2] - results[3]).abs() < 1e-3 * 0.02, "{results:?}");
    }
}

#[test]
fn damping_against_the_reference_is_the_default() {
    // "damping_reference": "reference" written out runs as omitted, bit for
    // bit.
    let outputs = ["p", "q", "frequency_hz", "theta"];
    let (a, b) = (
        run(&frequency_step(
            5e-5,
            1.0,
            10.0,
            0.5,
            -0.2,
            0.5,
            json!({"active_power_control": machine(2.0, 20.0)}),
            &outputs,
        )),
        run(&frequency_step(
            5e-5,
            1.0,
            10.0,
            0.5,
            -0.2,
            0.5,
            json!({"active_power_control": {"type": "virtual_synchronous_machine", "inertia_constant_s": 2.0,
                "damping_pu": 20.0, "damping_reference": "reference"}}),
            &outputs,
        )),
    );
    for name in outputs {
        assert_eq!(a.column(name), b.column(name), "{name}");
    }
}

/// The reactor of the defaults.
const ZR: C = (0.005, 0.15);

/// The equations of the converter without a filter behind `z_grid`, damped
/// against a phase-locked loop on its terminal voltage, linearized as in
/// `a_virtual_machine_swings_like_its_linearized_swing_equation` of
/// `grid_forming.rs` (the angle delta to the grid source and the deviation
/// dw of the frequency, the current i with its control and the integral z of
/// that control, the current i_c of the circuit of the reference), with the
/// angle phi of the loop against theta and its integral x: d(phi)/dt = k_p q plus
/// x - omega0 dw, dx/dt = k_i q, q of the terminal voltage in the frame
/// of the loop, and omega_pll = 1 + (k_p q + x) / omega0. The swing is the
/// lag of D + k on the error of the virtual power and D (omega_pll - 1).
struct Swing {
    e: f64,
    p_ref: f64,
    h: f64,
    d: f64,
    k: f64,
    f_n: f64,
    z_grid: C,
}

const M: usize = 10;

impl Swing {
    fn rates(&self, s: &[f64; M], p_virtual: Option<f64>) -> ([f64; M], f64) {
        let (r, x, tau) = (ZR.0, ZR.1, 1e-3);
        let (kp, ki, w0) = (x / (omega() * tau), r / tau, omega());
        let (delta, dw) = (s[0], s[1]);
        let (i, z, ic) = ((s[2], s[3]), (s[4], s[5]), (s[6], s[7]));
        let (phi, xp) = (s[8], s[9]);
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
            add(add((self.e, 0.0), scale(v, -1.0)), scale(mul(ZR, ic), -1.0)),
            w0 / x,
        );
        let p = mul(v, conj(ic)).0;
        let omega_n = 2.0 * PI * self.f_n;
        let (pll_kp, pll_ki) = (2.0 * 0.707 * omega_n, omega_n * omega_n);
        let q = -v.0 * phi.sin() + v.1 * phi.cos();
        let w_pll = 1.0 + (pll_kp * q + xp) / w0;
        let total = self.d + self.k;
        let input = self.p_ref - p_virtual.unwrap_or(p) + self.d * (w_pll - 1.0);
        let ddw = (input / total - dw) / (2.0 * self.h / total);
        (
            [
                w0 * dw,
                ddw,
                di.0,
                di.1,
                dz.0,
                dz.1,
                dic.0,
                dic.1,
                pll_kp * q + xp - w0 * dw,
                pll_ki * q,
            ],
            p,
        )
    }

    /// The Jacobian of the rates without the path through the virtual power
    /// (a), and the path through it (b).
    fn jacobians(&self, s: &[f64; M]) -> ([[f64; M]; M], [[f64; M]; M]) {
        let (mut a, mut b) = ([[0.0; M]; M], [[0.0; M]; M]);
        let p0 = self.rates(s, None).1;
        for k in 0..M {
            let (mut up, mut down) = (*s, *s);
            up[k] += 1e-7;
            down[k] -= 1e-7;
            let (fu, pu) = self.rates(&up, Some(p0));
            let (fd, pd) = self.rates(&down, Some(p0));
            for j in 0..M {
                a[j][k] = (fu[j] - fd[j]) / 2e-7;
            }
            b[1][k] = -1.0 / (2.0 * self.h) * (pu - pd) / 2e-7;
        }
        (a, b)
    }

    fn equilibrium(&self, mut s: [f64; M]) -> [f64; M] {
        for _ in 0..40 {
            let (f, _) = self.rates(&s, None);
            let (a, b) = self.jacobians(&s);
            let mut m: Vec<Vec<C>> = (0..M)
                .map(|j| (0..M).map(|k| (a[j][k] + b[j][k], 0.0)).collect())
                .collect();
            let mut rhs: Vec<C> = f.iter().map(|v| (*v, 0.0)).collect();
            solve(&mut m, &mut rhs);
            for k in 0..M {
                s[k] -= rhs[k].0;
            }
        }
        s
    }

    /// The root of det(s I - a - e^{-s h} b) = 0 near `start`.
    fn root(&self, s: &[f64; M], h: f64, start: C) -> C {
        let (a, b) = self.jacobians(s);
        let det = |z: C| {
            let delay = scale(((-z.1 * h).cos(), (-z.1 * h).sin()), (-z.0 * h).exp());
            let mut m: Vec<Vec<C>> = (0..M)
                .map(|j| {
                    (0..M)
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
        for _ in 0..60 {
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
fn the_swing_of_a_machine_damped_against_a_pll_follows_its_linearized_equations() {
    // H = 2 s, D = 20, k = 5 behind a grid of short-circuit ratio 5, without
    // the voltage droop (E stays), the reactor alone: a step of the power
    // reference by 0.05 per unit at 0.1 s. The swing of p (period and decay
    // from its extrema) against the root of the linearized equations
    // (`Swing`) for phase-locked loops of 5, 10 and 20 Hz. Damped against
    // the frequency of its bus, which swings with it, the machine swings
    // with less damping than D / (4 H) = 2.5 1/s against the reference, and
    // the slower the loop the less.
    let (scr, p0, dp, h_s, d, k) = (5.0, 0.5, 0.05, 2.0, 20.0, 5.0);
    let h = 5e-5;
    for f_n in [5.0, 10.0, 20.0] {
        let (op, _) = voltage_point(scr, p0);
        let model = behind_grid(
            json!({"time_step_s": h, "end_time_s": 3.0, "initialization": "steady_state"}),
            scr,
            json!({"active_power_control": pll_machine(h_s, d, Some(k), f_n), "reactive_power_droop_pu": 0.0,
                "operating_point": op, "reference": {"active_power_mw": "p_set"}}),
            json!([]),
            json!([{"type": "step", "name": "p_set", "time_s": 0.1, "before": p0 * S_MVA, "after": (p0 + dp) * S_MVA}]),
            &["p", "emf", "theta"],
        );
        let r = run(&model);
        let zg = grid_z(1.0 / scr);
        let (q0, angle) = voltage_flow(1.0 / scr, p0);
        let v = (angle.to_radians().cos(), angle.to_radians().sin());
        let i = conj(cdiv((p0, q0), v));
        let e = abs(add(v, mul(ZR, i)));
        let target = p0 + dp;
        let swing = Swing {
            e,
            p_ref: target,
            h: h_s,
            d,
            k,
            f_n,
            z_grid: zg,
        };
        let delta = r.at("theta", 0.0);
        let mut start = [0.0; M];
        start[0] = delta;
        start[2] = i.0;
        start[3] = i.1;
        start[4] = ZR.0 * i.0;
        start[5] = ZR.0 * i.1;
        start[6] = i.0;
        start[7] = i.1;
        start[8] = -delta;
        let s = swing.equilibrium(start);
        assert!(swing.rates(&s, None).0.iter().all(|f| f.abs() < 1e-9));
        let peaks = extrema(&r, "p", 0.12);
        assert!((r.at("p", 3.0) - target).abs() < 2e-3, "{}", r.at("p", 3.0));
        let n = 6.min(peaks.len());
        let period = 2.0 * (peaks[n - 1].0 - peaks[0].0) / (n - 1) as f64;
        let measured_omega = 2.0 * PI / period;
        let amplitude = |j: usize| (peaks[j].1 - target).abs();
        let measured_sigma = (amplitude(0) / amplitude(n - 1)).ln() / (peaks[n - 1].0 - peaks[0].0);
        let root = swing.root(&s, h, (-measured_sigma, measured_omega));
        println!(
            "pll {f_n} Hz: omega_d {measured_omega:.4} linear {:.4}; sigma {measured_sigma:.4} linear {:.4}",
            root.1, -root.0
        );
        assert!(
            (measured_omega / root.1 - 1.0).abs() < 1e-2,
            "{measured_omega} {root:?}"
        );
        assert!(
            (measured_sigma / -root.0 - 1.0).abs() < 1e-2,
            "{measured_sigma} {root:?}"
        );
    }
}

#[test]
fn the_fault_response_with_an_lc_filter_converges_with_the_time_step() {
    // The fault at the terminals behind a short-circuit ratio of 10 (150 ms)
    // at 100, 50 and 25 us against 12.5 us, at the grid points of each,
    // away from the switching instants of the fault (the first 2 ms after
    // its start and its clearing): the largest difference of the current of
    // the sources and of p.
    let case = |h: f64| {
        let (op, _) = voltage_point(10.0, 0.8);
        run(&behind_grid(
            json!({"time_step_s": h, "end_time_s": 0.6, "initialization": "steady_state", "switching": "interpolated"}),
            10.0,
            json!({"active_power_control": droop(), "operating_point": op, "filter": lc(json!({}))}),
            json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
                "fault_resistance_ohm": 1e-3 * z_base(), "start_time_s": 0.2, "clear_time_s": 0.35}]),
            json!([]),
            &["p", "il_d", "il_q"],
        ))
    };
    let reference = case(1.25e-5);
    let end_of_fault = cleared(&reference);
    let difference = |h: f64| {
        let r = case(h);
        let every = (h / 1.25e-5).round() as usize;
        ["p", "il_d", "il_q"]
            .iter()
            .flat_map(|name| {
                let (a, b) = (r.column(name), reference.column(name));
                let t = r.t.clone();
                (0..a.len())
                    .filter(move |&k| {
                        !(0.2..0.202).contains(&t[k])
                            && !(end_of_fault - 0.01..end_of_fault + 0.002).contains(&t[k])
                    })
                    .map(move |k| (a[k] - b[k * every]).abs())
            })
            .fold(0.0, f64::max)
    };
    let d = [difference(1e-4), difference(5e-5), difference(2.5e-5)];
    println!(
        "fault at 100, 50, 25 us: {:.3e} {:.3e} {:.3e}, ratios {:.3} {:.3}",
        d[0],
        d[1],
        d[2],
        d[1] / d[0],
        d[2] / d[1]
    );
    assert!(d[1] < 0.6 * d[0] && d[2] < 0.6 * d[1], "{d:?}");
}

#[test]
fn the_fields_of_the_lc_filter_and_the_limit_are_checked() {
    let codes = |fields: Value, version: &str| -> Vec<&'static str> {
        let mut model = behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": 0.01}),
            10.0,
            fields,
            json!([]),
            json!([]),
            &[],
        );
        model["version"] = json!(version);
        diagnostics(&model).iter().map(|d| d.code).collect()
    };
    // Version 0.12 has none of them.
    for fields in [
        json!({"filter": lc(json!({}))}),
        json!({"current_limit_method": {"type": "virtual_impedance"}, "filter": lc(json!({}))}),
        json!({"active_power_control": pll_machine(2.0, 20.0, None, 20.0)}),
    ] {
        assert!(codes(fields.clone(), "0.12").contains(&"E102"), "{fields}");
        assert!(
            !codes(fields.clone(), "0.13")
                .iter()
                .any(|c| c.starts_with('E')),
            "{fields}"
        );
    }
    // A virtual impedance without the filter, and the constants of the loop
    // of a machine damped against the reference.
    assert_eq!(
        codes(
            json!({"current_limit_method": {"type": "virtual_impedance"}}),
            "0.13"
        ),
        ["E291"]
    );
    assert_eq!(
        codes(
            json!({"active_power_control": {"type": "virtual_synchronous_machine", "inertia_constant_s": 2.0,
            "damping_pu": 20.0, "droop_gain_pu": 5.0}}),
            "0.13"
        ),
        ["E291"]
    );
    // Ranges.
    for fields in [
        json!({"filter": lc(json!({"capacitor_susceptance_pu": 0.0}))}),
        json!({"filter": lc(json!({"damping_resistance_pu": -1.0}))}),
        json!({"filter": lc(json!({"grid_side_reactance_pu": 0.0}))}),
        json!({"filter": lc(json!({"voltage_control_integral_gain_per_s": 0.0}))}),
        json!({"filter": lc(json!({"current_feedforward_gain": -0.1}))}),
        json!({"filter": lc(json!({})), "current_limit_method": {"type": "virtual_impedance", "threshold_pu": 1.2}}),
        json!({"filter": lc(json!({})), "current_limit_method": {"type": "virtual_impedance", "x_over_r": -1.0}}),
        json!({"filter": lc(json!({})), "current_limit_method": {"type": "virtual_impedance", "filter_time_constant_s": 0.0}}),
        json!({"active_power_control": pll_machine(2.0, 20.0, Some(-1.0), 20.0)}),
        json!({"active_power_control": pll_machine(2.0, 20.0, None, 0.0)}),
    ] {
        assert_eq!(codes(fields.clone(), "0.13"), ["E130"], "{fields}");
    }
}

// ---------------------------------------------------------------------
// The scaling of the gain of the frequency loop by the voltage of the
// virtual impedance, and the default threshold from the operating point
// (#123, format 0.18).

/// The model at the format `version`.
fn at_version(mut model: Value, version: &str) -> Value {
    model["version"] = json!(version);
    model
}

/// The operating point of p per unit at `v` per unit of voltage behind a
/// grid of `scr` from a source of 1 per unit at the angle 0, and its
/// reactive power: the angle by bisection on p = Re(v conj((v - 1) / z)).
fn voltage_point_at(scr: f64, p: f64, v: f64) -> (Value, f64) {
    let z = grid_z(1.0 / scr);
    let power = |delta: f64| {
        let u = (v * delta.cos(), v * delta.sin());
        mul(u, conj(cdiv(add(u, (-1.0, 0.0)), z)))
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
    let q = power(lo).1;
    (
        json!({"active_power_mw": p * S_MVA, "reactive_power_mvar": q * S_MVA,
            "voltage_kv": v * V_KV, "angle_deg": lo.to_degrees()}),
        q,
    )
}

/// `lc_fault` at format 0.18, through `r_f` per unit.
fn lc_fault_018(scr: f64, r_f: f64, length: f64, end: f64, fields: Value, outputs: &[&str]) -> Run {
    let (op, _) = voltage_point(scr, 0.8);
    let mut fields = fields;
    fields["operating_point"] = op;
    fields["filter"] = lc(json!({}));
    run(&at_version(
        behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
            scr,
            fields,
            json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
                "fault_resistance_ohm": r_f * z_base(), "start_time_s": 0.2, "clear_time_s": 0.2 + length}]),
            json!([]),
            outputs,
        ),
        "0.18",
    ))
}

#[test]
fn scaled_by_the_voltage_reference_the_gain_in_a_fault_is_that_of_eq_25() {
    // A fault at the terminals for 0.5 s behind short-circuit ratios of 10
    // and 1.2, with a virtual impedance whose quasi-steady current is below
    // the limit (as in the test of its algebraic solution). The capacitor
    // voltage is held at E - z_l i and v_c = (z_g + r_f) i, so i = E / (z_g +
    // r_f + z_l(I)) in the frame of theta with I from E = |z_g + r_f +
    // z_l(I)| I, and the gain is scaled by rho = min(1, |1 - z_l i|) (eq.
    // (25) of Qoria et al. 2020b). The frequency loop then takes rho (p_ref -
    // p_v). The fault resistance is small enough that the voltage the
    // current of the grid leaves on it can be neglected (through 1e-3 per
    // unit behind a ratio of 10 that voltage, about 0.01 per unit beating
    // against the frequency of the converter, puts rho 5 % below its closed
    // form). In a fault at the terminals rho is near |z_g + r_f| I, close
    // to the share of the virtual current that the converter can give
    // ("current_share", the default).
    let (threshold, gain, sigma) = (0.95, 1.5, 5.0);
    let method = json!({"type": "virtual_impedance", "threshold_pu": threshold,
        "resistance_gain_pu": gain, "x_over_r": sigma});
    let outputs = [
        "p",
        "i_d",
        "i_q",
        "emf",
        "limit_gain",
        "limit_ratio",
        "p_error",
        "p_error_used",
        "limit_gain_last",
        "vi_resistance",
    ];
    for (scr, r_f) in [(10.0, 1e-4), (1.2, 1e-3)] {
        let r = lc_fault_018(
            scr,
            r_f,
            0.5,
            1.0,
            json!({"active_power_control": droop(), "current_limit_method": method,
                "limit_gain_scaling": "voltage_reference"}),
            &outputs,
        );
        let window = (0.6, 0.7);
        let e = r.mean("emf", window);
        let current = virtual_impedance_current(e, (0.005, 0.15), r_f, (threshold, gain, sigma));
        let added = gain * (current - threshold);
        let z_l = (added, sigma * added);
        let z = add(add((0.005, 0.15), (r_f, 0.0)), z_l);
        let i = cdiv((e, 0.0), z);
        let closed = abs(add((1.0, 0.0), scale(mul(z_l, i), -1.0))).min(1.0);
        let measured = r.mean("limit_gain", window);
        // Row by row from the signals of the same row.
        let rows = r.t.iter().enumerate().filter(|(_, t)| **t > 0.0);
        let (dr, id, iq, g) = (
            r.column("vi_resistance"),
            r.column("i_d"),
            r.column("i_q"),
            r.column("limit_gain"),
        );
        let worst = rows
            .map(|(k, _)| {
                let (a, b) = (dr[k], sigma * dr[k]);
                let rho = (1.0 - (a * id[k] - b * iq[k]))
                    .hypot(a * iq[k] + b * id[k])
                    .min(1.0);
                (g[k] - rho).abs()
            })
            .fold(0.0, f64::max);
        // p_error_used is p_error times rho of the last grid point.
        let (pe, pu, last) = (
            r.column("p_error"),
            r.column("p_error_used"),
            r.column("limit_gain_last"),
        );
        let product = (0..r.t.len())
            .map(|k| (pu[k] - pe[k] * last[k]).abs())
            .fold(0.0, f64::max);
        let share = r.mean("limit_ratio", window);
        println!(
            "scr {scr} r_f {r_f}: rho {measured:.5}, eq. (25) at the algebraic current {closed:.5} \
             ({:+.2e}); |i| {current:.4}, E {e:.4}; rows within {worst:.1e}; product within \
             {product:.1e}; current share {share:.4}; {:?}",
            measured / closed - 1.0,
            r.warning_codes()
        );
        assert!(
            (measured / closed - 1.0).abs() < 1e-2,
            "{measured} {closed}"
        );
        assert!(measured < 0.2 && share < 0.2, "{measured} {share}");
        assert!(worst < 1e-12, "{worst}");
        assert!(product < 1e-12, "{product}");
        // Before the fault and long after it, the virtual impedance does not
        // act and rho is 1.
        assert_eq!(r.at("limit_gain", 0.15), 1.0);
    }
}

#[test]
fn the_scaling_of_the_current_share_is_the_default_bit_for_bit() {
    // "current_share" written out runs as the field left out, row for row,
    // with saturation and with a virtual impedance.
    let outputs = [
        "p",
        "q",
        "frequency_hz",
        "theta",
        "i_d",
        "i_q",
        "il_d",
        "il_q",
        "limit_ratio",
    ];
    for method in [
        json!({"type": "saturation"}),
        json!({"type": "virtual_impedance", "threshold_pu": 1.0}),
    ] {
        let case = |scaling: Option<&str>| {
            let mut fields =
                json!({"active_power_control": droop(), "current_limit_method": method});
            if let Some(s) = scaling {
                fields["limit_gain_scaling"] = json!(s);
            }
            lc_fault_018(10.0, 1e-3, 0.15, 0.6, fields, &outputs)
        };
        let (a, b) = (case(None), case(Some("current_share")));
        for name in outputs {
            assert_eq!(a.column(name), b.column(name), "{name}");
        }
        assert!(a.column("limit_ratio").iter().any(|v| *v < 0.5));
    }
}

#[test]
fn the_scaling_by_the_voltage_reference_needs_a_virtual_impedance_and_format_0_18() {
    let model = |fields: Value, version: &str| {
        let (op, _) = voltage_point(10.0, 0.8);
        let mut fields = fields;
        fields["operating_point"] = op;
        fields["active_power_control"] = droop();
        at_version(
            behind_grid(
                json!({"time_step_s": 5e-5, "end_time_s": 0.1, "initialization": "steady_state"}),
                10.0,
                fields,
                json!([]),
                json!([]),
                &["p"],
            ),
            version,
        )
    };
    let codes = |fields: Value, version: &str| -> Vec<&'static str> {
        diagnostics(&model(fields, version))
            .iter()
            .map(|d| d.code)
            .collect()
    };
    let vi = json!({"filter": lc(json!({})), "current_limit_method": {"type": "virtual_impedance"},
        "limit_gain_scaling": "voltage_reference"});
    assert!(codes(vi.clone(), "0.18").is_empty());
    assert_eq!(codes(vi, "0.17"), ["E102"]);
    let d = diagnostics(&model(
        json!({"filter": lc(json!({})), "limit_gain_scaling": "voltage_reference"}),
        "0.18",
    ));
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].code, "E293");
    assert_eq!(d[0].path, "components[2].limit_gain_scaling");
    assert!(d[0].hint.contains("virtual_impedance"), "{}", d[0].hint);
    assert_eq!(
        codes(json!({"limit_gain_scaling": "voltage_reference"}), "0.18"),
        ["E293"]
    );
    assert!(codes(json!({"limit_gain_scaling": "current_share"}), "0.18").is_empty());
}

/// The converter at (p, its limit) behind `scr` with the current limited
/// by a virtual impedance of the defaults at the format `version`, for `end`
/// s, and the codes of its validation and the reactive power of the
/// operating point.
fn default_threshold_case(
    control: Value,
    scr: f64,
    (p, limit): (f64, f64),
    version: &str,
    end: f64,
) -> (Vec<&'static str>, Run, f64) {
    default_threshold_case_at(control, scr, (p, 1.0, limit), version, end)
}

/// `default_threshold_case` at `v` per unit of voltage.
fn default_threshold_case_at(
    control: Value,
    scr: f64,
    (p, v, limit): (f64, f64, f64),
    version: &str,
    end: f64,
) -> (Vec<&'static str>, Run, f64) {
    let (op, q) = voltage_point_at(scr, p, v);
    let model = at_version(
        behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": end, "initialization": "steady_state"}),
            scr,
            json!({"active_power_control": control, "operating_point": op, "filter": lc(json!({})),
                "current_limit_pu": limit, "current_limit_method": {"type": "virtual_impedance"}}),
            json!([]),
            json!([]),
            &["p", "q", "i_magnitude", "vi_resistance", "limit_active"],
        ),
        version,
    );
    let codes: Vec<_> = diagnostics(&model).iter().map(|d| d.code).collect();
    (codes, run(&model), q)
}

#[test]
fn from_format_0_18_the_default_threshold_keeps_an_operating_point_above_1() {
    // Operating points above 1 per unit with the defaults of the virtual
    // impedance, behind short-circuit ratios of 10 and 3, with a droop and
    // a machine, at (p, current_limit_pu) = (1.05, 1.1), (1.05, 1.2), (1.1,
    // 1.2) and (1.15, 1.5): 16 cases. Before format 0.18 the threshold is 1
    // and the converter starts with the virtual impedance acting (W297),
    // with the default gain a steady state that is unstable in most of
    // them; from 0.18 on the threshold is the current of the operating
    // point, the converter starts below it, nothing is reported and all 16
    // stay at the operating point for 5 s. Whether the converter comes back
    // after a fault is not part of the default (it depends on the fault and
    // the grid) and is not tested.
    let (mut stayed_before, mut stayed) = (0, 0);
    for (name, control) in [("droop", droop()), ("machine", machine(2.0, 20.0))] {
        for scr in [10.0, 3.0] {
            for point in [(1.05, 1.1), (1.05, 1.2), (1.1, 1.2), (1.15, 1.5)] {
                let (codes, r, q) =
                    default_threshold_case(control.clone(), scr, point, "0.18", 5.0);
                let (dp, dq) = (
                    r.departure("p", (0.0, 5.0), point.0),
                    r.departure("q", (0.0, 5.0), q),
                );
                let (before, r_before, _) =
                    default_threshold_case(control.clone(), scr, point, "0.17", 5.0);
                let dp_before = r_before.departure("p", (0.0, 5.0), point.0);
                println!(
                    "{name} scr {scr} {point:?}: 0.18 {codes:?} p within {dp:.2e}, q within \
                     {dq:.2e}, R at most {:.1e}, {:?}; 0.17 {before:?} p within {dp_before:.2e}",
                    r.column("vi_resistance")
                        .iter()
                        .cloned()
                        .fold(0.0, f64::max),
                    r.warning_codes()
                );
                assert!(codes.is_empty(), "{codes:?}");
                assert_eq!(before, ["W297"]);
                assert!(r.warning_codes().is_empty(), "{:?}", r.stats.warnings);
                assert_eq!(window_sum(&r, "limit_active", (0.0, 5.0)), 0.0);
                if dp < 1e-3 && dq < 1e-3 {
                    stayed += 1;
                }
                if dp_before < 1e-3 {
                    stayed_before += 1;
                }
            }
        }
    }
    println!("at the operating point for 5 s: {stayed_before} of 16 before 0.18, {stayed} from it");
    assert_eq!(stayed, 16);
    assert!(stayed_before < 16);
}

#[test]
fn the_default_threshold_keeps_the_virtual_impedance_off_at_t_0() {
    // At 1.02 per unit and 0.95 per unit of voltage behind a short-circuit
    // ratio of 2 (a current of 1.078), the current of the steady state came
    // out 1e-16 above |S| / V, and with the threshold at |S| / V itself the
    // virtual impedance acted in the first row (R = 2.4e-16, limit_active
    // 1). The default threshold lies 1e-6 of the current above it: R is 0
    // in every row. A threshold written below the current is still W297,
    // whose hint says to omit it.
    // The circuit in which that came out: 2 MVA at 6.6 kV behind 1.0836 ohm
    // and 34.49 mH (X/R 10, short-circuit ratio 2) from a source at -31.96
    // degrees, the bus at 0.95 per unit and the angle 0.
    for control in [droop(), machine(2.0, 20.0)] {
        let model = json!({"format": "openkeito-model", "version": "0.18",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 1.0, "initialization": "steady_state"},
            "components": [
                {"type": "three_phase_source", "name": "S1", "bus": "b0", "line_voltage_rms_v": 6600.0,
                 "frequency_hz": 50.0, "angle_deg": -31.962182707340087},
                {"type": "coupled_rl", "name": "Z1", "buses": ["b0", "b1"],
                 "impedance": {"type": "sequence", "r1_ohm": 1.0835955001386781,
                    "l1_h": 0.034491916031841034, "r0_ohm": 1.0835955001386781,
                    "l0_h": 0.034491916031841034}},
                {"type": "grid_forming_converter", "name": "G1", "bus": "b1", "rated_power_mva": 2.0,
                 "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0, "active_power_control": control,
                 "operating_point": {"active_power_mw": 2.04, "reactive_power_mvar": 0.184014468105135,
                    "voltage_kv": 6.27, "angle_deg": 0.0},
                 "filter": {"type": "lc"}, "current_limit_method": {"type": "virtual_impedance"},
                 "current_limit_pu": 1.2}],
            "outputs": signals(&["p", "q", "i_magnitude", "vi_resistance", "limit_active"])});
        let codes: Vec<_> = diagnostics(&model).iter().map(|d| d.code).collect();
        let r = run(&model);
        let (dp, dq) = (
            r.departure("p", (0.0, 1.0), 1.02),
            r.departure("q", (0.0, 1.0), 0.184014468105135 / 2.0),
        );
        let largest = r
            .column("vi_resistance")
            .iter()
            .cloned()
            .fold(0.0, f64::max);
        println!(
            "1.02 at 0.95: |i| {:.6}, R at most {largest:e}, limit_active in the first row {}; \
             p within {dp:.2e}, q within {dq:.2e}; {:?}",
            r.column("i_magnitude")[0],
            r.column("limit_active")[0],
            r.warning_codes()
        );
        assert!(codes.is_empty(), "{codes:?}");
        assert_eq!(largest, 0.0);
        assert_eq!(window_sum(&r, "limit_active", (0.0, 1.0)), 0.0);
        assert!(dp < 5e-5 && dq < 5e-5, "{dp} {dq}");
    }
    let (op, _) = voltage_point(10.0, 1.05);
    let model = at_version(
        behind_grid(
            json!({"time_step_s": 5e-5, "end_time_s": 0.1, "initialization": "steady_state"}),
            10.0,
            json!({"active_power_control": droop(), "operating_point": op, "filter": lc(json!({})),
                "current_limit_method": {"type": "virtual_impedance", "threshold_pu": 1.0}}),
            json!([]),
            json!([]),
            &["p"],
        ),
        "0.18",
    );
    let d = diagnostics(&model);
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].code, "W297");
    assert!(
        d[0].hint
            .starts_with("Omit current_limit_method.threshold_pu"),
        "{}",
        d[0].hint
    );
}

#[test]
fn below_1_per_unit_the_default_threshold_is_1_bit_for_bit() {
    // At 0.8 per unit the default threshold of 0.18 is 1, as before: a
    // fault runs as with "threshold_pu": 1 at 0.17, row for row.
    let outputs = [
        "p",
        "q",
        "frequency_hz",
        "i_d",
        "i_q",
        "il_d",
        "il_q",
        "vi_resistance",
    ];
    let model = |version: &str, threshold: Option<f64>| {
        let (op, _) = voltage_point(10.0, 0.8);
        let mut method = json!({"type": "virtual_impedance"});
        if let Some(t) = threshold {
            method["threshold_pu"] = json!(t);
        }
        at_version(
            behind_grid(
                json!({"time_step_s": 5e-5, "end_time_s": 0.6, "initialization": "steady_state"}),
                10.0,
                json!({"active_power_control": droop(), "operating_point": op,
                    "filter": lc(json!({})), "current_limit_method": method}),
                json!([{"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"],
                    "ground": true, "fault_resistance_ohm": 1e-3 * z_base(), "start_time_s": 0.2,
                    "clear_time_s": 0.35}]),
                json!([]),
                &outputs,
            ),
            version,
        )
    };
    let (a, b, c) = (
        run(&model("0.18", None)),
        run(&model("0.17", None)),
        run(&model("0.18", Some(1.0))),
    );
    assert!(a.column("vi_resistance").iter().any(|r| *r > 0.1));
    for name in outputs {
        assert_eq!(a.column(name), b.column(name), "{name}");
        assert_eq!(a.column(name), c.column(name), "{name}");
    }
}
