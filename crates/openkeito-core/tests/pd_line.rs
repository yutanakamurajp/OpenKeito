//! The frequency-dependent line in the phase domain (`phase_domain_line`,
//! format "0.18").
//!
//! - Without losses (Yc and every P_g constant: the modes of
//!   `bergeron_line` without resistance as matrices of the conductors) it is
//!   the `bergeron_line`: 1, 3 and 4 conductors give the same waveforms to
//!   rounding, with and without the steady state, under both methods, with
//!   travel times of whole and of broken numbers of steps and with a switch
//!   that closes within a step.
//! - With rational functions it is the `frequency_dependent_line` of the
//!   same modes written as matrices (two conductors, a transformation that
//!   is not orthogonal, so the P_g are not symmetric): the same waveforms to
//!   rounding, the same steady state.
//! - Two conductors with a propagation function that no constant
//!   transformation makes diagonal (two groups, residue matrices that are
//!   not symmetric, a constant term) follow the frequency-domain solution
//!   of the same functions, with an error of the second order in the time
//!   step; the steady state is their two-port.
//! - A fit of a prototype of the line (3 conductors, 50 km) follows the exact
//!   solution of its line constants (numerical Laplace inversion), with a
//!   1 V step and with the step switched on within a step.
//! - A divided circuit gives the bits of the undivided one, on one thread
//!   and on three; a ring of twelve lines with a fault divided at every
//!   line gives the same bits on one thread and on four, and under 2S-DIRK
//!   the result of the undivided ring to rounding.
//! - A two-port that is not passive is W237; the fit with its correction
//!   is not. The line has no dc model (E184).

mod common;

use common::phasors::{c, Complex64, F, METHODS, W};
use common::{diagnostics, run_sim, Run};
use openkeito_core::Simulator;
use openkeito_model::{line_modes, LineParameters};
use serde_json::{json, Value};

const FLAT3_50KM: &str = include_str!("data/pd_line_flat3_50km.json");
const FLAT3_50KM_STEP: &str = include_str!("data/pd_line_flat3_50km_step.csv");
const DOUBLE6_20KM: &str = include_str!("data/pd_line_double6_20km.json");
const DOUBLE6_20KM_FAULT: &str = include_str!("data/pd_line_double6_20km_fault.csv");

fn load(model: &Value) -> openkeito_model::Loaded {
    openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"))
}

fn run(model: &Value) -> Run {
    run_allowing(model, &[])
}

/// As `run`, with the warnings of the model `allowed`.
fn run_allowing(model: &Value, allowed: &[&str]) -> Run {
    let loaded = load(model);
    assert!(
        loaded.warnings.iter().all(|w| allowed.contains(&w.code)),
        "{:?}",
        loaded.warnings
    );
    let sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    let out = run_sim(sim, loaded.model.simulation.time_step_s);
    assert!(out.stats.warnings.is_empty(), "{:?}", out.stats.warnings);
    out
}

fn model(version: &str, simulation: Value, components: Vec<Value>, outputs: Vec<Value>) -> Value {
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": simulation,
        "components": components,
        "outputs": outputs,
    })
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (1..=n).map(|k| format!("{prefix}{k}")).collect()
}

fn invert(a: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let n = a.len();
    let mut m: Vec<Vec<f64>> = a.to_vec();
    let mut inv: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect())
        .collect();
    for col in 0..n {
        let p = (col..n)
            .max_by(|&i, &j| m[i][col].abs().total_cmp(&m[j][col].abs()))
            .unwrap();
        m.swap(col, p);
        inv.swap(col, p);
        let d = m[col][col];
        for j in 0..n {
            m[col][j] /= d;
            inv[col][j] /= d;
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

/// Mode k as matrices of the conductors, for the transformation `w`
/// (v_mode = W v, i = W^T i_mode): the admittance W^T e_k e_k^T W and the
/// projector of the current waves W^T e_k e_k^T W^-T.
fn mode_matrices(w: &[Vec<f64>], k: usize) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let n = w.len();
    let wi = invert(w);
    let admittance = (0..n)
        .map(|i| (0..n).map(|j| w[k][i] * w[k][j]).collect())
        .collect();
    let projector = (0..n)
        .map(|i| (0..n).map(|j| w[k][i] * wi[j][k]).collect())
        .collect();
    (admittance, projector)
}

fn scaled(m: &[Vec<f64>], s: f64) -> Vec<Vec<f64>> {
    m.iter()
        .map(|r| r.iter().map(|v| v * s).collect())
        .collect()
}

fn sum(a: &mut [Vec<f64>], b: &[Vec<f64>]) {
    for (a, b) in a.iter_mut().zip(b) {
        for (a, b) in a.iter_mut().zip(b) {
            *a += b;
        }
    }
}

/// The residue matrix of `m` times the residue `r` of a mode (a number,
/// or [re, im] of a pair).
fn residue_matrix(m: &[Vec<f64>], r: &Value) -> Value {
    match r.as_f64() {
        Some(r) => json!(scaled(m, r)),
        None => {
            let (re, im) = (r[0].as_f64().unwrap(), r[1].as_f64().unwrap());
            json!(m
                .iter()
                .map(|row| row
                    .iter()
                    .map(|v| json!([v * re, v * im]))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>())
        }
    }
}

/// The `phase_domain_line` of the modes of a `frequency_dependent_line`
/// (`transform` W and `modes`, the JSON of that component): Yc =
/// sum_k W^T e_k e_k^T W Yc_k(s) with the poles of all modes, and one group
/// per mode, P_k(s) W^T e_k e_k^T W^-T.
fn phase_domain_of(name: &str, ends: &Value, w: &[Vec<f64>], modes: &[Value]) -> Value {
    let n = w.len();
    let mut constant = vec![vec![0.0; n]; n];
    let (mut poles, mut residues) = (Vec::new(), Vec::new());
    let mut groups = Vec::new();
    for (k, mode) in modes.iter().enumerate() {
        let (a, p) = mode_matrices(w, k);
        let yc = &mode["characteristic_admittance"];
        sum(
            &mut constant,
            &scaled(&a, yc["constant_s"].as_f64().unwrap_or(0.0)),
        );
        for (q, r) in yc["poles_per_s"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(yc["residues_s_per_s"].as_array().into_iter().flatten())
        {
            poles.push(q.clone());
            residues.push(residue_matrix(&a, r));
        }
        let h = &mode["propagation"];
        let mut group = json!({"travel_time_s": mode["travel_time_s"],
            "poles_per_s": h["poles_per_s"].as_array().cloned().unwrap_or_default(),
            "residues_per_s": h["residues_per_s"].as_array().into_iter().flatten()
                .map(|r| residue_matrix(&p, r)).collect::<Vec<_>>()});
        if let Some(d) = h["constant"].as_f64() {
            group["constant"] = json!(scaled(&p, d));
        }
        groups.push(group);
    }
    json!({"type": "phase_domain_line", "name": name, "nodes": ends,
        "characteristic_admittance": {"constant_s": constant, "poles_per_s": poles,
            "residues_s_per_s": residues},
        "propagation": groups})
}

/// Sine sources behind resistors at the first end, a switch that closes
/// within a step to a load at the second end, the line in between.
fn switched_circuit(n: usize, line: Value) -> Vec<Value> {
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

fn outputs(n: usize) -> Vec<Value> {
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

// ------------------------------------------------- lossless: bergeron_line

/// L and C per km of n conductors over the earth (as in `fd_line.rs`).
fn lossless_line(n: usize) -> LineParameters {
    let x: [f64; 4] = [-5.0, 0.0, 5.0, 0.0];
    let y: [f64; 4] = [14.0, 14.0, 14.0, 20.0];
    let r = [0.0125, 0.0125, 0.0125, 0.0045];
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
    let l: Vec<Vec<f64>> = scaled(&p, 2e-7 * 1000.0);
    let eps0 = 8.854_187_8e-12;
    let c = scaled(&invert(&p), 2.0 * std::f64::consts::PI * eps0 * 1000.0);
    LineParameters::Matrix {
        resistance_ohm_per_km: vec![vec![0.0; n]; n],
        inductance_h_per_km: l,
        capacitance_f_per_km: c,
    }
}

#[test]
fn without_losses_it_is_the_bergeron_line() {
    for n in [1, 3, 4] {
        let per_km = lossless_line(n);
        let length = 30.0;
        let lm = line_modes(&per_km, length).unwrap();
        let slowest = lm.modes[0].travel_time_s;
        let modes: Vec<Value> = lm
            .modes
            .iter()
            .map(|m| {
                json!({"travel_time_s": m.travel_time_s,
                    "characteristic_admittance": {"constant_s": 1.0 / m.surge_impedance_ohm},
                    "propagation": {"constant": 1.0}})
            })
            .collect();
        let ends = json!([names("s", n), names("r", n)]);
        let pd = phase_domain_of("L", &ends, &lm.transform, &modes);
        for h in [10e-6, slowest / 9.0] {
            for method in METHODS {
                for init in ["none", "steady_state"] {
                    let simulation = json!({"time_step_s": h, "end_time_s": h * (4e-3 / h).round(),
                        "method": method, "initialization": init});
                    let bergeron = json!({"type": "bergeron_line", "name": "L", "nodes": ends,
                        "length_km": length, "per_km": serde_json::to_value(&per_km).unwrap()});
                    let a = run(&model(
                        "0.18",
                        simulation.clone(),
                        switched_circuit(n, bergeron),
                        outputs(n),
                    ));
                    let b = run(&model(
                        "0.18",
                        simulation,
                        switched_circuit(n, pd.clone()),
                        outputs(n),
                    ));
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

// ------------------------------------- rational: frequency_dependent_line

/// Two modes of rational functions (real poles and pairs) and a
/// transformation that is not orthogonal. The two-port of these functions
/// is not passive near 7 kHz (W237, which the `frequency_dependent_line`
/// does not check): the runs here are short and do not grow.
fn two_modes() -> (Vec<Vec<f64>>, Vec<Value>) {
    let w = vec![
        vec![
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
        ],
        vec![0.6, -0.8],
    ];
    let modes = vec![
        json!({"travel_time_s": 50.3e-6,
            "characteristic_admittance": {"constant_s": 2.5e-3,
                "poles_per_s": [-2.0e3, -1.0e5, [-5.0e4, 2.0e5]],
                "residues_s_per_s": [-0.3, -40.0, [-1.0, 0.5]]},
            "propagation": {"poles_per_s": [-3.0e5, [-3.0e5, 4.0e5]],
                "residues_per_s": [2.85e5, [1.0e4, -2.0e3]]}}),
        json!({"travel_time_s": 47.1e-6,
            "characteristic_admittance": {"constant_s": 3.3e-3,
                "poles_per_s": [-5.0e3, [-8.0e4, 1.0e5]],
                "residues_s_per_s": [-0.5, [-2.0, -1.0]]},
            "propagation": {"poles_per_s": [-5.0e5, [-6.0e5, 2.0e5]],
                "residues_per_s": [4.8e5, [5.0e3, 1.0e3]]}}),
    ];
    (w, modes)
}

#[test]
fn rational_functions_are_the_frequency_dependent_line_of_the_same_modes() {
    let (w, modes) = two_modes();
    let ends = json!([names("s", 2), names("r", 2)]);
    let fd = json!({"type": "frequency_dependent_line", "name": "L", "nodes": ends,
        "transform": w, "modes": modes});
    let pd = phase_domain_of("L", &ends, &w, &modes);
    for h in [1e-6_f64, 0.37e-6] {
        for method in METHODS {
            for init in ["none", "steady_state"] {
                let simulation = json!({"time_step_s": h, "end_time_s": h * (3e-3 / h).round(),
                    "method": method, "initialization": init});
                let a = run(&model(
                    "0.18",
                    simulation.clone(),
                    switched_circuit(2, fd.clone()),
                    outputs(2),
                ));
                let b = run_allowing(
                    &model(
                        "0.18",
                        simulation,
                        switched_circuit(2, pd.clone()),
                        outputs(2),
                    ),
                    &["W237"],
                );
                let (v, i) = difference(&a, &b);
                eprintln!("rational h {h:e} {method} {init}: {v:.1e} {i:.1e}");
                assert!(
                    v < 1e-11 && i < 1e-11,
                    "h {h:e}, {method}, {init}: {v:e} {i:e}"
                );
                if init == "steady_state" {
                    for name in ["V(s1)", "V(s2)", "V(r1)", "V(r2)", "I(L.0.1)", "I(L.1.2)"] {
                        let (x, y) = (a.steady(name), b.steady(name));
                        // The current into the open far end is 0 to rounding.
                        assert!((x - y).norm() < 1e-12 * x.norm() + 1e-14, "{name}: {x} {y}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_steady_state_is_the_two_port_and_a_run_stays_on_it() {
    // An open far end: V(r) = -y12 / y11 V(s), with the two-port of the
    // matrices (by hand, for the modes of `two_modes`).
    let (w, modes) = two_modes();
    let ends = json!([names("s", 2), names("r", 2)]);
    let pd = phase_domain_of("L", &ends, &w, &modes);
    let s = c(0.0, W);
    let at = |f: &Value, constant: &str, residues: &str| -> Complex64 {
        let mut v = c(f[constant].as_f64().unwrap_or(0.0), 0.0);
        for (p, r) in f["poles_per_s"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(f[residues].as_array().into_iter().flatten())
        {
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
    };
    for method in METHODS {
        let m = model(
            "0.18",
            json!({"time_step_s": 1e-6, "end_time_s": 20e-3, "method": method,
                "initialization": "steady_state"}),
            vec![
                json!({"type": "voltage_source", "name": "E1", "nodes": ["s1", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F}}),
                json!({"type": "voltage_source", "name": "E2", "nodes": ["s2", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 60.0, "frequency_hz": F, "phase_deg": -120.0}}),
                pd.clone(),
            ],
            outputs(2),
        );
        let out = run_allowing(&m, &["W237"]);
        // In modes: v_mode = W v; the open end of mode k is v_r = 2 a / (1 + a^2) v_s
        // with a = P_k exp(-s tau).
        let vs = [out.steady("V(s1)"), out.steady("V(s2)")];
        let wi = invert(&w);
        let mut vr = [c(0.0, 0.0); 2];
        for (k, mode) in modes.iter().enumerate() {
            let a = at(&mode["propagation"], "constant", "residues_per_s")
                * Complex64::from_polar(1.0, -W * mode["travel_time_s"].as_f64().unwrap());
            let vm = vs[0] * w[k][0] + vs[1] * w[k][1];
            let rm = vm * a * 2.0 / (c(1.0, 0.0) + a * a);
            for (i, vr) in vr.iter_mut().enumerate() {
                *vr += rm * wi[i][k];
            }
        }
        for (name, expected) in [("V(r1)", vr[0]), ("V(r2)", vr[1])] {
            let got = out.steady(name);
            assert!(
                (got - expected).norm() < 1e-12 * expected.norm(),
                "{name}: {got} {expected}"
            );
            let k = out.col(name);
            let worst = out
                .rows
                .iter()
                .zip(&out.t)
                .map(|(row, &t)| {
                    let x = (expected * Complex64::from_polar(2f64.sqrt(), W * t)).re;
                    (row[k] - x).abs()
                })
                .fold(0.0, f64::max);
            eprintln!("steady {method} {name}: {:.3e}", worst / expected.norm());
            assert!(worst < 5e-8 * expected.norm(), "{method} {name}: {worst:e}");
        }
    }
}

// ------------------------------ two conductors: the frequency domain

/// Yc and two groups of H of two conductors: residue matrices that are not
/// symmetric and do not commute, a constant term in the second group.
fn coupled_line(ends: Value) -> Value {
    json!({"type": "phase_domain_line", "name": "L", "nodes": ends,
        "characteristic_admittance": {"constant_s": [[2.5e-3, -0.4e-3], [-0.4e-3, 2.2e-3]],
            "poles_per_s": [-2.0e3, -1.0e5],
            "residues_s_per_s": [[[-0.3, 0.05], [0.05, -0.25]], [[-40.0, 5.0], [5.0, -30.0]]]},
        "propagation": [
            {"travel_time_s": 50.3e-6, "poles_per_s": [-3.0e5, [-3.0e5, 4.0e5]],
                "residues_per_s": [[[1.8e5, 3.6e4], [1.8e4, 1.62e5]],
                    [[[1.0e4, -2.0e3], [2.0e3, 0.0]], [[-1.0e3, 5.0e2], [8.0e3, -1.0e3]]]]},
            {"travel_time_s": 53.7e-6, "constant": [[0.02, 0.0], [0.01, 0.02]],
                "poles_per_s": [-6.0e5], "residues_per_s": [[[1.35e5, -4.5e4], [3.0e4, 1.5e5]]]}]})
}

type C2 = [[Complex64; 2]; 2];

/// The matrix of `f` (constant `constant`, residue matrices `residues`) at s.
fn matrix_at(f: &Value, constant: &str, residues: &str, s: Complex64) -> C2 {
    let mut m = [[c(0.0, 0.0); 2]; 2];
    let entry = |v: &Value| match v.as_f64() {
        Some(x) => c(x, 0.0),
        None => c(v[0].as_f64().unwrap(), v[1].as_f64().unwrap()),
    };
    if let Some(d) = f.get(constant).and_then(|d| d.as_array()) {
        for i in 0..2 {
            for j in 0..2 {
                m[i][j] = c(d[i][j].as_f64().unwrap(), 0.0);
            }
        }
    }
    for (p, r) in f["poles_per_s"]
        .as_array()
        .unwrap()
        .iter()
        .zip(f[residues].as_array().unwrap())
    {
        let (q, pair) = match p.as_f64() {
            Some(q) => (c(q, 0.0), false),
            None => (c(p[0].as_f64().unwrap(), p[1].as_f64().unwrap()), true),
        };
        for i in 0..2 {
            for j in 0..2 {
                let r = entry(&r[i][j]);
                m[i][j] += r / (s - q);
                if pair {
                    m[i][j] += r.conj() / (s - q.conj());
                }
            }
        }
    }
    m
}

fn mul2(a: &C2, b: &C2) -> C2 {
    let mut m = [[c(0.0, 0.0); 2]; 2];
    for i in 0..2 {
        for j in 0..2 {
            m[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j];
        }
    }
    m
}

fn inv2(a: &C2) -> C2 {
    let d = a[0][0] * a[1][1] - a[0][1] * a[1][0];
    [[a[1][1] / d, -a[0][1] / d], [-a[1][0] / d, a[0][0] / d]]
}

/// The two-port of `line` at s: own = (I - H^2)^-1 (I + H^2) Yc and
/// transfer = -2 (I - H^2)^-1 H Yc, H = sum_g P_g exp(-s tau_g).
fn two_port(line: &Value, s: Complex64) -> (C2, C2) {
    let yc = matrix_at(
        &line["characteristic_admittance"],
        "constant_s",
        "residues_s_per_s",
        s,
    );
    let mut h = [[c(0.0, 0.0); 2]; 2];
    for g in line["propagation"].as_array().unwrap() {
        let p = matrix_at(g, "constant", "residues_per_s", s);
        let delay = (-s * g["travel_time_s"].as_f64().unwrap()).exp();
        for i in 0..2 {
            for j in 0..2 {
                h[i][j] += p[i][j] * delay;
            }
        }
    }
    let h2 = mul2(&h, &h);
    let one = |i: usize, j: usize| if i == j { c(1.0, 0.0) } else { c(0.0, 0.0) };
    let minus: C2 = [
        [one(0, 0) - h2[0][0], -h2[0][1]],
        [-h2[1][0], one(1, 1) - h2[1][1]],
    ];
    let plus: C2 = [
        [one(0, 0) + h2[0][0], h2[0][1]],
        [h2[1][0], one(1, 1) + h2[1][1]],
    ];
    let m = inv2(&minus);
    let own = mul2(&m, &mul2(&plus, &yc));
    let mut transfer = mul2(&m, &mul2(&h, &yc));
    for row in &mut transfer {
        for v in row {
            *v *= -2.0;
        }
    }
    (own, transfer)
}

/// Solves the 4 x 4 system a x = b by elimination.
fn solve4(mut a: [[Complex64; 4]; 4], mut b: [Complex64; 4]) -> [Complex64; 4] {
    for col in 0..4 {
        let p = (col..4)
            .max_by(|&i, &j| a[i][col].norm().total_cmp(&a[j][col].norm()))
            .unwrap();
        a.swap(col, p);
        b.swap(col, p);
        for i in col + 1..4 {
            let f = a[i][col] / a[col][col];
            for j in col..4 {
                let x = a[col][j];
                a[i][j] -= f * x;
            }
            let x = b[col];
            b[i] -= f * x;
        }
    }
    let mut x = [c(0.0, 0.0); 4];
    for i in (0..4).rev() {
        let mut v = b[i];
        for j in i + 1..4 {
            v -= a[i][j] * x[j];
        }
        x[i] = v / a[i][i];
    }
    x
}

const RS: f64 = 300.0;
const RL: f64 = 1000.0;
/// The source steps from 1 V to 0 at T1.
const T1: f64 = 200e-6;

/// The voltages of both ends at s for the source phasor `e` on conductor 1
/// behind RS (conductor 2 behind RS to gnd), RL from every far end to gnd.
fn port_solution(line: &Value, s: Complex64, e: Complex64) -> [Complex64; 4] {
    let (own, transfer) = two_port(line, s);
    let mut a = [[c(0.0, 0.0); 4]; 4];
    for i in 0..2 {
        for j in 0..2 {
            a[i][j] = own[i][j];
            a[i][j + 2] = transfer[i][j];
            a[i + 2][j] = transfer[i][j];
            a[i + 2][j + 2] = own[i][j];
        }
        a[i][i] += c(1.0 / RS, 0.0);
        a[i + 2][i + 2] += c(1.0 / RL, 0.0);
    }
    solve4(a, [e / RS, c(0.0, 0.0), c(0.0, 0.0), c(0.0, 0.0)])
}

fn coupled_circuit(h: f64, method: &str, waveform: Value, init: &str, end: f64) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"], "waveform": waveform}),
        json!({"type": "resistor", "name": "RS1", "nodes": ["e", "s1"], "resistance_ohm": RS}),
        json!({"type": "resistor", "name": "RS2", "nodes": ["s2", "gnd"], "resistance_ohm": RS}),
        coupled_line(json!([["s1", "s2"], ["r1", "r2"]])),
    ];
    for k in 1..=2 {
        components.push(json!({"type": "resistor", "name": format!("RL{k}"),
            "nodes": [format!("r{k}"), "gnd"], "resistance_ohm": RL}));
    }
    model(
        "0.18",
        json!({"time_step_s": h, "end_time_s": end, "method": method, "initialization": init}),
        components,
        ["s1", "s2", "r1", "r2"]
            .iter()
            .map(|n| json!({"type": "node_voltage", "node": n}))
            .collect(),
    )
}

/// V(r1) and V(r2) at the times `t` for a pulse of 1 V from 0 to T1, from
/// the Fourier series of period `period` up to `top` Hz (a Hann taper over
/// its upper half), as `fd_line.rs` does for one mode.
fn coupled_pulse(line: &Value, t: &[f64], period: f64, top: f64) -> [Vec<f64>; 2] {
    let count = (top * period) as usize;
    let dw = 2.0 * std::f64::consts::PI / period;
    let mut coefficients = Vec::with_capacity(count);
    for k in 1..=count {
        let w = dw * k as f64;
        let s = c(0.0, w);
        let e = (c(1.0, 0.0) - Complex64::from_polar(1.0, -w * T1)) / s;
        let v = port_solution(line, s, e);
        let f = w / (2.0 * std::f64::consts::PI);
        let taper = if f < top / 2.0 {
            1.0
        } else {
            0.5 * (1.0 + (std::f64::consts::PI * (f - top / 2.0) / (top / 2.0)).cos())
        };
        coefficients.push([v[2] * taper, v[3] * taper]);
    }
    // The mean: the dc solution times the area of the pulse.
    let v0 = port_solution(line, c(0.0, 0.0), c(T1, 0.0));
    let mut out = [Vec::with_capacity(t.len()), Vec::with_capacity(t.len())];
    for &t in t {
        let step = Complex64::from_polar(1.0, dw * t);
        let mut turn = step;
        let mut sum = [0.0, 0.0];
        for v in &coefficients {
            sum[0] += (v[0] * turn).re;
            sum[1] += (v[1] * turn).re;
            turn *= step;
        }
        for k in 0..2 {
            out[k].push((v0[2 + k].re + 2.0 * sum[k]) / period);
        }
    }
    out
}

#[test]
fn coupled_rational_functions_follow_the_frequency_domain_solution() {
    // Every row is compared; the fronts (the source steps at 0 and T1, the
    // groups arrive 50.3 and 53.7 us later) are rounded by the taper of the
    // reference and left out of the second measure.
    let line = coupled_line(json!([["s1", "s2"], ["r1", "r2"]]));
    let steps: [f64; 3] = [1e-6, 0.5e-6, 0.25e-6];
    let finest = steps[2];
    let rows = (1e-3_f64 / finest).round() as usize;
    let times: Vec<f64> = (0..=rows).map(|k| k as f64 * finest).collect();
    let expected = coupled_pulse(&line, &times, 4e-3, 40e6);
    let fronts: Vec<f64> = [0.0, T1]
        .iter()
        .flat_map(|t0| [t0 + 50.3e-6, t0 + 53.7e-6])
        .collect();
    for method in METHODS {
        let mut errors = Vec::new();
        for h in steps {
            let out = run_allowing(
                &coupled_circuit(
                    h,
                    method,
                    json!({"type": "step", "time_s": T1, "before": 1.0, "after": 0.0}),
                    "none",
                    1e-3,
                ),
                &["W237"],
            );
            let every = (h / finest).round() as usize;
            let (mut at_fronts, mut rest) = (0.0_f64, 0.0_f64);
            for (k, name) in ["V(r1)", "V(r2)"].iter().enumerate() {
                let col = out.col(name);
                for (r, (row, &t)) in out.rows.iter().zip(&out.t).enumerate() {
                    let e = (row[col] - expected[k][r * every]).abs();
                    if fronts.iter().any(|f| (t - f).abs() < 1.5 * h) {
                        at_fronts = at_fronts.max(e);
                    } else {
                        rest = rest.max(e);
                    }
                }
            }
            eprintln!("coupled h {h:e} {method}: fronts {at_fronts:.3e}, rest {rest:.3e}");
            errors.push(rest);
        }
        // Halving the step reduces the error by about four (measured:
        // 2.0e-3, 6.9e-4, 1.4e-4 under 2S-DIRK; 3.4e-3, 1.3e-3, 2.3e-4 under the
        // trapezoidal rule). The rows next to the fronts, where the delays are read
        // between the samples, keep it from four exactly.
        eprintln!(
            "coupled {method}: ratios {:.2} {:.2}",
            errors[0] / errors[1],
            errors[1] / errors[2]
        );
        assert!(
            errors[0] / errors[1] > 2.5
                && errors[1] / errors[2] > 2.5
                && errors[0] / errors[2] > 9.0,
            "{method}: {errors:?}"
        );
        let limits = if method == "2s-dirk" {
            [3e-3, 1e-3, 2.5e-4]
        } else {
            [5e-3, 2e-3, 4e-4]
        };
        for (e, limit) in errors.iter().zip(limits) {
            assert!(*e < limit, "{method}: {errors:?}");
        }
    }
}

#[test]
fn the_steady_state_of_coupled_functions_is_their_two_port() {
    let line = coupled_line(json!([["s1", "s2"], ["r1", "r2"]]));
    // Sine source of amplitude 100 = cosine reference phasor at -90 deg.
    let e = Complex64::from_polar(100.0 / 2f64.sqrt(), -std::f64::consts::FRAC_PI_2);
    let v = port_solution(&line, c(0.0, W), e);
    for method in METHODS {
        let out = run_allowing(
            &coupled_circuit(
                1e-6,
                method,
                json!({"type": "sine", "amplitude": 100.0, "frequency_hz": F}),
                "steady_state",
                20e-3,
            ),
            &["W237"],
        );
        for (name, expected) in ["V(s1)", "V(s2)", "V(r1)", "V(r2)"].iter().zip(v) {
            let got = out.steady(name);
            assert!(
                (got - expected).norm() < 1e-12 * expected.norm(),
                "{name}: {got} {expected}"
            );
            let k = out.col(name);
            let worst = out
                .rows
                .iter()
                .zip(&out.t)
                .map(|(row, &t)| {
                    (row[k] - (expected * Complex64::from_polar(2f64.sqrt(), W * t)).re).abs()
                })
                .fold(0.0, f64::max);
            eprintln!(
                "coupled steady {method} {name}: {:.3e}",
                worst / expected.norm()
            );
            assert!(worst < 5e-8 * expected.norm(), "{method} {name}: {worst:e}");
        }
    }
}

// -------------------------------------------- a fit: the exact solution

/// The fit, its conductors a, b, c at nodes a1, b1, c1 and a2, b2, c2.
fn flat3_50km() -> Value {
    let mut line: Value = serde_json::from_str(FLAT3_50KM).unwrap();
    line["nodes"] = json!([["a1", "b1", "c1"], ["a2", "b2", "c2"]]);
    line
}

/// The exact voltages of both ends, every 0.5 us from 0 to 1 ms.
fn exact_step() -> (Vec<f64>, Vec<Vec<f64>>) {
    let mut t = Vec::new();
    let mut rows = Vec::new();
    for line in FLAT3_50KM_STEP.lines().skip(1) {
        let v: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        t.push(v[0]);
        rows.push(v[1..].to_vec());
    }
    (t, rows)
}

/// 1 V behind 300 ohm on the first conductor from `on` (0: from the start),
/// the other conductors and the far end open.
fn step_circuit(h: f64, method: &str, on: f64) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["src", "gnd"],
            "waveform": {"type": "dc", "value": 1.0}}),
        json!({"type": "resistor", "name": "RS", "nodes": [if on > 0.0 { "src2" } else { "src" }, "a1"],
            "resistance_ohm": 300.0}),
        flat3_50km(),
    ];
    if on > 0.0 {
        components.push(
            json!({"type": "switch", "name": "S", "nodes": ["src", "src2"],
            "close_time_s": on}),
        );
    }
    let outputs: Vec<Value> = ["a1", "b1", "c1", "a2", "b2", "c2"]
        .iter()
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    model(
        "0.18",
        json!({"time_step_s": h, "end_time_s": 1e-3, "method": method, "initialization": "none"}),
        components,
        outputs,
    )
}

/// The rms over the rows at the times of the reference (after the first)
/// of the difference from the reference shifted by `on`, per column, in %
/// of the largest value of the column of the reference.
fn rms_percent(out: &Run, on: f64) -> Vec<f64> {
    let (t, exact) = exact_step();
    let columns = ["V(a1)", "V(b1)", "V(c1)", "V(a2)", "V(b2)", "V(c2)"];
    let mut result = Vec::new();
    for (j, name) in columns.iter().enumerate() {
        let k = out.col(name);
        let scale = exact.iter().fold(0.0_f64, |m, r| m.max(r[j].abs()));
        let (mut sum, mut count) = (0.0, 0);
        for (row, &time) in out.rows.iter().zip(&out.t) {
            let shifted = time - on;
            if shifted < 0.5e-6 - 1e-12 {
                continue;
            }
            // The reference between its samples, by a straight line.
            let p = shifted / 0.5e-6;
            let i = (p.floor() as usize).min(t.len() - 2);
            let f = p - i as f64;
            if f > 1e-6 && f < 1.0 - 1e-6 {
                // Rows between the samples of the reference are left out.
                assert!(on == 0.0, "{time} {on}");
                continue;
            }
            let x = exact[i][j] * (1.0 - f) + exact[i + 1][j] * f;
            sum += (row[k] - x).powi(2);
            count += 1;
        }
        result.push(100.0 * (sum / count as f64).sqrt() / scale);
    }
    result
}

#[test]
fn a_fit_of_three_conductors_follows_the_exact_solution() {
    // 3 conductors, 50 km, a step of 1 V behind 300 ohm
    // at one conductor; rms in % of the largest value of each column, the
    // limits of the table (here 0.078 and 0.700 under 2S-DIRK; with the
    // outputs of the command, its rows every 0.2 us, 0.171 and 0.700, and
    // 0.209 and 1.441 under the trapezoidal rule, which warns W238).
    for (h, method, limit) in [(0.2e-6, "2s-dirk", 0.5), (1e-6, "2s-dirk", 1.5)] {
        let out = run(&step_circuit(h, method, 0.0));
        let r = rms_percent(&out, 0.0);
        let worst = r.iter().fold(0.0_f64, |m, v| m.max(*v));
        eprintln!("step h {h:e} {method}: {r:.3?}");
        assert!(worst <= limit, "h {h:e} {method}: {r:?}");
    }
}

#[test]
fn a_step_switched_on_within_a_step_follows_the_exact_solution() {
    // The source switched on at 3.5 h, h = 1 us, so that the rows fall on
    // the samples of the reference shifted to the closing (condition: at most
    // 1.5 % for theta of 0.1 to 0.9 on average; measured with the command
    // 0.696 on average and 0.755 at most over the nine).
    for method in METHODS {
        let on = 3.5e-6;
        // The trapezoidal rule warns of the fast poles of Yc (W238).
        let out = run_allowing(&step_circuit(1e-6, method, on), &["W238"]);
        let r = rms_percent(&out, on);
        let worst = r.iter().fold(0.0_f64, |m, v| m.max(*v));
        eprintln!("closing at {on:e} {method}: {r:.3?}");
        let limit = if method == "2s-dirk" { 1.5 } else { 2.5 };
        assert!(worst <= limit, "{method}: {r:?}");
    }
}

/// The fault: the fit of an untransposed double circuit
/// of 20 km (6 conductors), circuit 1 (a, b, c) fed by sines of 1 V behind
/// 0.5 ohm and 40 mH with 500 ohm at its far end, circuit 2 (d, e, f) open
/// at both ends; from the steady state, conductor a grounded at the far end
/// through 0.1 ohm at 20 ms, at a zero of its source voltage, h = 5 us. The
/// reference is the exact solution of the line constants (numerical Laplace
/// inversion, cT = 16), every 100 us from 20.1 to
/// 120 ms.
fn fault_circuit() -> Value {
    let mut line: Value = serde_json::from_str(DOUBLE6_20KM).unwrap();
    line["name"] = json!("L");
    let mut components = vec![
        line,
        json!({"type": "switch", "name": "SF", "nodes": ["a2", "fa"], "close_time_s": 0.02}),
        json!({"type": "resistor", "name": "RF", "nodes": ["fa", "gnd"], "resistance_ohm": 0.1}),
    ];
    for (k, x) in ["a", "b", "c"].iter().enumerate() {
        components.extend([
            json!({"type": "voltage_source", "name": format!("E{x}"), "nodes": [format!("s{x}"), "gnd"],
                "waveform": {"type": "sine", "amplitude": 1.0, "frequency_hz": 50.0,
                    "phase_deg": -120.0 * k as f64}}),
            json!({"type": "resistor", "name": format!("R{x}"), "nodes": [format!("s{x}"), format!("m{x}")],
                "resistance_ohm": 0.5}),
            json!({"type": "inductor", "name": format!("X{x}"), "nodes": [format!("m{x}"), format!("{x}1")],
                "inductance_h": 0.04}),
            json!({"type": "resistor", "name": format!("RL{x}"), "nodes": [format!("{x}2"), "gnd"],
                "resistance_ohm": 500.0}),
        ]);
    }
    let mut outputs: Vec<Value> = ["1", "2"]
        .iter()
        .flat_map(|e| {
            ["a", "b", "c", "d", "e", "f"]
                .map(|x| json!({"type": "node_voltage", "node": format!("{x}{e}")}))
        })
        .collect();
    outputs.extend(
        ["RF", "Ra", "Rb", "Rc"].map(|r| json!({"type": "branch_current", "component": r})),
    );
    model(
        "0.18",
        json!({"time_step_s": 5e-6, "end_time_s": 0.12, "method": "2s-dirk",
            "initialization": "steady_state"}),
        components,
        outputs,
    )
}

#[test]
fn a_fault_on_a_double_circuit_follows_the_exact_solution() {
    // Condition: voltages and currents at most 0.5 % (also those of the floating
    // circuit). Here 0.168 at most (V(f1), the floating circuit), the fault
    // current 0.003; a separate run measured 0.175 with the rows of the command
    // every 5 us. A fault at the peak of the voltage leaves more in the
    // floating circuit (docs/numerical-method.md, phase-domain lines).
    let out = run(&fault_circuit());
    let mut lines = DOUBLE6_20KM_FAULT.lines();
    let columns: Vec<&str> = lines.next().unwrap().split(',').skip(1).collect();
    let reference: Vec<Vec<f64>> = lines
        .map(|l| l.split(',').map(|x| x.parse().unwrap()).collect())
        .collect();
    let mut worst: (f64, &str) = (0.0, "");
    let mut all = Vec::new();
    for (j, name) in columns.iter().enumerate() {
        let k = out.col(name);
        let scale = reference.iter().fold(0.0_f64, |m, r| m.max(r[j + 1].abs()));
        let mut sum = 0.0;
        for r in &reference {
            // The row of the run at the time of the reference (5 us steps).
            let i = (r[0] / 5e-6).round() as usize;
            assert!((out.t[i] - r[0]).abs() < 1e-9, "{} {}", out.t[i], r[0]);
            sum += (out.rows[i][k] - r[j + 1]).powi(2);
        }
        let rms = 100.0 * (sum / reference.len() as f64).sqrt() / scale;
        all.push(format!("{name} {rms:.3}"));
        if rms > worst.0 {
            worst = (rms, name);
        }
    }
    eprintln!("fault: {all:?}");
    assert!(worst.0 <= 0.5, "{worst:?} {all:?}");
}

// ------------------------------------------------------------------ parts

#[test]
fn a_divided_circuit_gives_the_bits_of_the_undivided_one() {
    // Two lines in series, a source and loads, a switch within a step:
    // divided at the lines into three parts, on one thread and on three.
    let (w, modes) = two_modes();
    let line = |name: &str, from: &str, to: &str| {
        let ends = json!([
            [format!("{from}1"), format!("{from}2")],
            [format!("{to}1"), format!("{to}2")]
        ]);
        phase_domain_of(name, &ends, &w, &modes)
    };
    for method in METHODS {
        let runs: Vec<Run> = [("off", 1), ("every_line", 1), ("every_line", 3)]
            .iter()
            .map(|(partitioning, threads)| {
                let mut components = vec![line("L1", "a", "b"), line("L2", "x", "c")];
                for k in 1..=2 {
                    components.push(json!({"type": "voltage_source", "name": format!("E{k}"),
                        "nodes": [format!("e{k}"), "gnd"],
                        "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F,
                            "phase_deg": -120.0 * k as f64}}));
                    components.push(json!({"type": "resistor", "name": format!("RS{k}"),
                        "nodes": [format!("e{k}"), format!("a{k}")], "resistance_ohm": 300.0}));
                    components.push(json!({"type": "resistor", "name": format!("RB{k}"),
                        "nodes": [format!("b{k}"), "gnd"], "resistance_ohm": 2000.0}));
                    components.push(json!({"type": "switch", "name": format!("S{k}"),
                        "nodes": [format!("b{k}"), format!("x{k}")], "close_time_s": 0.3333e-3 + 1e-7 * k as f64}));
                    components.push(json!({"type": "resistor", "name": format!("RL{k}"),
                        "nodes": [format!("c{k}"), "gnd"], "resistance_ohm": 1000.0}));
                }
                run_allowing(&model(
                    "0.18",
                    json!({"time_step_s": 1e-6, "end_time_s": 2e-3, "method": method,
                        "partitioning": partitioning, "threads": threads}),
                    components,
                    vec![json!({"type": "node_voltage", "node": "c1"}),
                        json!({"type": "node_voltage", "node": "b2"}),
                        json!({"type": "branch_current", "component": "L1"}),
                        json!({"type": "branch_current", "component": "L2"})],
                ), &["W237"])
            })
            .collect();
        let bits = |r: &Run| -> Vec<u64> { r.rows.iter().flatten().map(|v| v.to_bits()).collect() };
        assert!(runs[1].stats.parts > 1, "divided: {}", runs[1].stats.parts);
        assert_eq!(bits(&runs[0]), bits(&runs[1]), "{method}");
        assert_eq!(bits(&runs[0]), bits(&runs[2]), "{method}");
    }
}

/// A ring of 12 buses joined by the fit of 50 km (travel times about 167
/// us), a load on every bus, a source on every fourth; a three-phase fault
/// on bus 6 from 2.0037 ms (within a step) to the current zeros after 6 ms.
fn ring(method: &str, partitioning: &str, threads: usize) -> Run {
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let mut c = Vec::new();
    for k in 0..12 {
        let mut line = flat3_50km();
        line.as_object_mut().unwrap().remove("nodes");
        line["name"] = json!(format!("L{k}"));
        line["buses"] = json!([format!("b{k}"), format!("b{}", (k + 1) % 12)]);
        c.push(line);
        let (p, q, v) = (10e6, 3e6, 66e3);
        let s2: f64 = p * p + q * q;
        let (r, x) = (v * v * p / s2, v * v * q / s2);
        c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [format!("b{k}"), "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / w, "r0_ohm": r, "l0_h": x / w}}));
        if k % 4 == 0 {
            c.push(json!({"type": "three_phase_source", "name": format!("G{k}"), "bus": format!("b{k}"),
                "line_voltage_rms_v": 66e3, "frequency_hz": 50.0,
                "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 5.0 / w, "r0_ohm": 0.5, "l0_h": 5.0 / w}}));
        }
    }
    c.push(
        json!({"type": "fault", "name": "F1", "bus": "b6", "phases": ["a", "b", "c"],
        "ground": true, "start_time_s": 2.0037e-3, "clear_time_s": 6e-3}),
    );
    let m = model(
        "0.18",
        json!({"time_step_s": 10e-6, "end_time_s": 0.02, "method": method,
            "initialization": "steady_state", "partitioning": partitioning, "threads": threads}),
        c,
        vec![
            json!({"type": "bus_voltage", "bus": "b6"}),
            json!({"type": "bus_voltage", "bus": "b1"}),
            json!({"type": "branch_current", "component": "L0"}),
            json!({"type": "branch_current", "component": "L5"}),
        ],
    );
    // The trapezoidal rule warns of the fast poles of Yc (W238).
    run_allowing(&m, &["W238"])
}

#[test]
fn a_ring_of_twelve_lines_gives_the_same_bits_on_any_number_of_threads() {
    for method in METHODS {
        let whole = ring(method, "off", 1);
        let one = ring(method, "every_line", 1);
        let four = ring(method, "every_line", 4);
        assert_eq!(one.stats.parts, 12);
        assert_eq!(one.stats.events.len(), 6);
        let bits = |r: &Run| -> Vec<u64> { r.rows.iter().flatten().map(|v| v.to_bits()).collect() };
        assert_eq!(bits(&one), bits(&four), "{method}");
        let (v, i) = difference(&whole, &one);
        eprintln!("ring {method}: divided {v:.1e} {i:.1e}");
        if method == "2s-dirk" {
            assert!(v < 1e-12 && i < 1e-12, "{v:e} {i:e}");
        }
    }
}

// ------------------------------------------------------------- passivity

#[test]
fn a_fit_without_its_correction_is_w237_and_with_it_is_not() {
    let codes = |line: Value| -> Vec<String> {
        load(&model(
            "0.18",
            json!({"time_step_s": 1e-6, "end_time_s": 1e-3}),
            vec![
                json!({"type": "resistor", "name": "R", "nodes": ["a1", "gnd"], "resistance_ohm": 300.0}),
                line,
            ],
            vec![json!({"type": "node_voltage", "node": "a1"})],
        ))
        .warnings
        .iter()
        .map(|w| w.code.to_string())
        .collect()
    };
    let with = flat3_50km();
    assert!(with.get("passivity_correction").is_some());
    let mut without = with.clone();
    without
        .as_object_mut()
        .unwrap()
        .remove("passivity_correction");
    assert_eq!(codes(with), Vec::<String>::new());
    assert_eq!(codes(without), vec!["W237".to_string()]);
}

#[test]
fn a_line_on_the_dc_part_of_the_steady_state_is_e184() {
    // A dc source reaches the line: it has no dc model.
    let m = model(
        "0.18",
        json!({"time_step_s": 1e-6, "end_time_s": 1e-3, "initialization": "steady_state"}),
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "resistor", "name": "R", "nodes": ["e", "a1"], "resistance_ohm": 300.0}),
            flat3_50km(),
        ],
        vec![json!({"type": "node_voltage", "node": "a2"})],
    );
    let codes: Vec<&str> = diagnostics(&m).iter().map(|d| d.code).collect();
    assert!(codes.contains(&"E184"), "{codes:?}");
}
