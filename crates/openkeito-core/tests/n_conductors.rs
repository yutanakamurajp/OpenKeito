//! Lines and coupled branches of N conductors (format "0.14", written with
//! `nodes`): the same three phases written with `buses` to the bit, the
//! lattice diagram of every mode of lossless lines of 1, 4 and 6 conductors
//! with an open, a matched and a shorted far end, pi sections against the
//! travelling-wave line (orthonormal modes, and three phases and a ground
//! wire whose transformation to the modes is not orthogonal), and the
//! phasors of a coupled branch.
//!
//! Tolerances as in `bergeron.rs`: a lossless line between ideal sources
//! with travel times of a whole number of steps has nothing integrated or
//! interpolated, so it agrees with the lattice diagram to rounding (1e-12
//! of the source voltage).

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

fn model(method: &str, h: f64, end: f64, init: &str, components: Value, outputs: Value) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method, "initialization": init},
        "components": components,
        "outputs": outputs,
    })
}

fn series(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|row| row[k]).collect()
}

fn dc(name: &str, node: &str, value: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
        "waveform": {"type": "dc", "value": value}})
}

fn sine(name: &str, node: &str, amplitude: f64, phase_deg: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
        "waveform": {"type": "sine", "amplitude": amplitude, "frequency_hz": F, "phase_deg": phase_deg}})
}

fn rows(m: &[Vec<f64>]) -> Value {
    json!(m)
}

// ------------------------------------------------ three conductors, bits

/// The flat formation of `bergeron.rs`: an untransposed line.
fn untransposed(r: [[f64; 3]; 3]) -> Value {
    json!({"type": "matrix",
        "resistance_ohm_per_km": r,
        "inductance_h_per_km": [[1.6e-3, 0.6e-3, 0.4e-3], [0.6e-3, 1.6e-3, 0.6e-3], [0.4e-3, 0.6e-3, 1.6e-3]],
        "capacitance_f_per_km": [[10.0e-9, -2.0e-9, -0.8e-9], [-2.0e-9, 10.5e-9, -2.0e-9], [-0.8e-9, -2.0e-9, 10.0e-9]]})
}

const PHASES: [&str; 3] = ["a", "b", "c"];

/// The component `kind` between buses m and r, written with `buses` or
/// with the same nodes as `nodes`.
fn three_phase(kind: &str, by_nodes: bool) -> Value {
    let mut c = match kind {
        "bergeron_line" => json!({"type": kind, "name": "X", "length_km": 30.0,
            "per_km": untransposed([[0.0; 3]; 3])}),
        "pi_line" => json!({"type": kind, "name": "X", "length_km": 30.0, "sections": 4,
            "per_km": untransposed([[0.05, 0.01, 0.01], [0.01, 0.06, 0.01], [0.01, 0.01, 0.05]])}),
        _ => json!({"type": kind, "name": "X",
            "impedance": {"type": "matrix",
                "resistance_ohm": [[2.0, 0.4, 0.3], [0.4, 2.2, 0.4], [0.3, 0.4, 2.0]],
                "inductance_h": [[0.05, 0.02, 0.01], [0.02, 0.05, 0.02], [0.01, 0.02, 0.05]]},
            "impedance_changes": [{"time_s": 2e-3, "impedance": {"type": "sequence",
                "r1_ohm": 1.0, "l1_h": 0.03, "r0_ohm": 3.0, "l0_h": 0.09}}]}),
    };
    if by_nodes {
        c["nodes"] = json!([
            PHASES.map(|p| format!("m.{p}")),
            PHASES.map(|p| format!("r.{p}"))
        ]);
    } else {
        c["buses"] = json!(["m", "r"]);
    }
    c
}

#[test]
fn three_conductors_written_with_nodes_are_the_three_phases_to_the_bit() {
    // Sources behind resistors, the component, resistors to gnd. Every
    // column, the steady state and the events agree to the last bit; the
    // currents are called I(X.0.1) for I(X.0.a) and so on.
    for kind in ["bergeron_line", "pi_line", "coupled_rl"] {
        for method in METHODS {
            for init in ["none", "steady_state"] {
                let runs = [false, true].map(|by_nodes| {
                    let mut components = Vec::new();
                    for (k, p) in PHASES.iter().enumerate() {
                        components.push(sine(&format!("E{p}"), &format!("s.{p}"), 100.0, -120.0 * k as f64));
                        components.push(json!({"type": "resistor", "name": format!("Rs{p}"),
                            "nodes": [format!("s.{p}"), format!("m.{p}")], "resistance_ohm": 50.0 + 10.0 * k as f64}));
                        components.push(json!({"type": "resistor", "name": format!("Rl{p}"),
                            "nodes": [format!("r.{p}"), "gnd"], "resistance_ohm": 400.0 + 100.0 * k as f64}));
                    }
                    components.push(three_phase(kind, by_nodes));
                    let mut outputs: Vec<Value> = ["m", "r"]
                        .iter()
                        .flat_map(|b| PHASES.map(|p| json!({"type": "node_voltage", "node": format!("{b}.{p}")})))
                        .collect();
                    outputs.push(json!({"type": "branch_current", "component": "X"}));
                    run(&model(method, 10e-6, 5e-3, init, json!(components), json!(outputs)))
                });
                let [buses, nodes] = &runs;
                assert_eq!(buses.columns.len(), nodes.columns.len());
                assert!(
                    nodes.columns.iter().any(|n| n.ends_with(".1)")),
                    "{:?}",
                    nodes.columns
                );
                let bits = |r: &Run| -> Vec<Vec<u64>> {
                    r.rows
                        .iter()
                        .map(|row| row.iter().map(|v| v.to_bits()).collect())
                        .collect()
                };
                assert_eq!(bits(buses), bits(nodes), "{kind}, {method}, {init}");
                assert_eq!(buses.stats.events.len(), nodes.stats.events.len());
                if init == "steady_state" {
                    for p in PHASES {
                        let name = format!("V(r.{p})");
                        assert_eq!(buses.steady(&name), nodes.steady(&name), "{kind}");
                    }
                }
            }
        }
    }
}

// --------------------------------------------- lossless, the lattice

/// Orthonormal rows: the discrete cosine transform of size n.
fn orthonormal(n: usize) -> Vec<Vec<f64>> {
    (0..n)
        .map(|k| {
            let scale = if k == 0 {
                (1.0 / n as f64).sqrt()
            } else {
                (2.0 / n as f64).sqrt()
            };
            (0..n)
                .map(|j| {
                    scale * (std::f64::consts::PI * (j as f64 + 0.5) * k as f64 / n as f64).cos()
                })
                .collect()
        })
        .collect()
}

/// U^T diag(d) U.
fn from_modes(u: &[Vec<f64>], d: &[f64]) -> Vec<Vec<f64>> {
    let n = u.len();
    (0..n)
        .map(|i| {
            (0..n)
                .map(|j| (0..n).map(|k| u[k][i] * d[k] * u[k][j]).sum())
                .collect()
        })
        .collect()
}

/// A lossless line per km whose modes are the rows of `orthonormal(n)`
/// with the characteristic impedances `zc` and the travel times per km
/// `tau`: L = U^T diag(zc tau) U, C = U^T diag(tau / zc) U.
fn lossless(zc: &[f64], tau: &[f64]) -> LineParameters {
    let n = zc.len();
    let u = orthonormal(n);
    let l: Vec<f64> = zc.iter().zip(tau).map(|(z, t)| z * t).collect();
    let cap: Vec<f64> = zc.iter().zip(tau).map(|(z, t)| t / z).collect();
    LineParameters::Matrix {
        resistance_ohm_per_km: vec![vec![0.0; n]; n],
        inductance_h_per_km: from_modes(&u, &l),
        capacitance_f_per_km: from_modes(&u, &cap),
    }
}

fn nodes(prefix: &str, n: usize) -> Vec<String> {
    (1..=n).map(|k| format!("{prefix}{k}")).collect()
}

fn line(
    name: &str,
    from: &[String],
    to: &[String],
    length_km: f64,
    per_km: &LineParameters,
) -> Value {
    json!({"type": "bergeron_line", "name": name, "nodes": [from, to],
        "length_km": length_km, "per_km": per_km})
}

/// Number of travel times `tau` that have passed at `t`, where a front that
/// arrives at a grid point is in its row.
fn passed(t: f64, tau: f64) -> i64 {
    (t / tau + 1e-9).floor() as i64
}

const H: f64 = 1e-6;
const SOURCE: [f64; 6] = [100.0, -40.0, 25.0, 60.0, -10.0, 5.0];

/// The far end of the line from s to r: open, matched by a long line of
/// the same parameters, or shorted to gnd.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Open,
    Matched,
    Shorted,
}

#[test]
fn lossless_lines_of_one_four_and_six_conductors_follow_the_lattice_diagram() {
    // 1 km with mode k taking steps[k] time steps: every mode is a single
    // line between the ideal sources and the far end. In modal quantities
    // (v_mode = W v, i = W^T i_mode, W from `line_modes`), with V the mode
    // voltage of the sources:
    //   open:    v_r = 2 V from tau to 3 tau, 0 from 3 tau to 5 tau, ...
    //   matched: v_r = V from tau on (a line of ten times the length
    //            behind it, whose reflection is not back within the run);
    //   shorted: the current out of the line 2 V / Zc from tau, 4 V / Zc
    //            from 3 tau, ...
    let steps = [13.0, 11.0, 9.0, 7.0, 5.0, 3.0];
    for n in [1, 4, 6] {
        let zc: Vec<f64> = (0..n).map(|k| 300.0 + 70.0 * k as f64).collect();
        let tau: Vec<f64> = steps[6 - n..].iter().map(|s| s * H).collect();
        let per_km = lossless(&zc, &tau);
        let modes = line_modes(&per_km, 1.0).unwrap();
        // The decomposition finds the modes that the matrices were made of,
        // the slowest first.
        let u = orthonormal(n);
        for (k, mode) in modes.modes.iter().enumerate() {
            assert!((mode.travel_time_s - tau[k]).abs() < 1e-15, "{n}: {mode:?}");
            assert!(
                (mode.surge_impedance_ohm - zc[k]).abs() < 1e-9 * zc[k],
                "{n}: {mode:?}"
            );
            let dot: f64 = (0..n).map(|j| modes.transform[k][j] * u[k][j]).sum();
            assert!((dot.abs() - 1.0).abs() < 1e-12, "{n}: mode {k}");
        }
        let w = &modes.transform;
        let v_mode: Vec<f64> = (0..n)
            .map(|k| (0..n).map(|p| w[k][p] * SOURCE[p]).sum())
            .collect();
        let (s, r) = (nodes("s", n), nodes("r", n));
        for end in [End::Open, End::Matched, End::Shorted] {
            for method in METHODS {
                let mut components: Vec<Value> = (0..n)
                    .map(|p| dc(&format!("E{}", p + 1), &s[p], SOURCE[p]))
                    .collect();
                let far = if end == End::Shorted {
                    vec!["gnd".to_string(); n]
                } else {
                    r.clone()
                };
                components.push(line("L1", &s, &far, 1.0, &per_km));
                if end == End::Matched {
                    components.push(line("L2", &r, &nodes("x", n), 10.0, &per_km));
                }
                let outputs = json!([{"type": "branch_current", "component": "L1"}]);
                let mut outputs = outputs.as_array().unwrap().clone();
                if end != End::Shorted {
                    outputs.extend(
                        r.iter()
                            .map(|node| json!({"type": "node_voltage", "node": node})),
                    );
                }
                let run = run(&model(
                    method,
                    H,
                    3.0 * tau[0],
                    "none",
                    json!(components),
                    json!(outputs),
                ));
                let mut worst = 0.0_f64;
                for (row, t) in run.t.iter().enumerate() {
                    // The modal value at the far end.
                    let modal: Vec<f64> = (0..n)
                        .map(|k| {
                            let m = passed(*t, tau[k]);
                            match end {
                                End::Open => {
                                    if m >= 1 && ((m + 1) / 2) % 2 == 1 {
                                        2.0 * v_mode[k]
                                    } else {
                                        0.0
                                    }
                                }
                                End::Matched => {
                                    if m >= 1 {
                                        v_mode[k]
                                    } else {
                                        0.0
                                    }
                                }
                                End::Shorted => 2.0 * v_mode[k] / zc[k] * ((m + 1) / 2) as f64,
                            }
                        })
                        .collect();
                    for p in 0..n {
                        let in_phase: f64 = (0..n).map(|k| w[k][p] * modal[k]).sum();
                        let (got, expected, scale) = match end {
                            End::Shorted => {
                                // I(L1.1.p) flows into the line.
                                let i = series(&run, &format!("I(L1.1.{})", p + 1))[row];
                                (i, -in_phase, 100.0 / zc[0])
                            }
                            _ => (series(&run, &format!("V({})", r[p]))[row], in_phase, 100.0),
                        };
                        worst = worst.max((got - expected).abs() / scale);
                    }
                }
                eprintln!("{n} conductors, {end:?}, {method}: largest error {worst:.1e}");
                assert!(
                    worst < 1e-12,
                    "{n} conductors, {end:?}, {method}: {worst:e}"
                );
            }
        }
    }
}

// --------------------------------------------- pi sections, the phasors

/// The voltages at the open far end of `length_km` of a line of four
/// conductors with a sine on every conductor at the sending end: the
/// steady state of the Bergeron line is the distributed line, and n pi
/// sections differ from it by a term in 1/n^2 (the ratio of the
/// differences of 2n and n sections is 4 from 8 sections on).
fn pi_sections_approach_the_travelling_wave_line(per_km: &LineParameters, length_km: f64) {
    let (s, r) = (nodes("s", 4), nodes("r", 4));
    let open_end = |component: Value| {
        let mut components: Vec<Value> = (0..4)
            .map(|p| sine(&format!("E{}", p + 1), &s[p], SOURCE[p], -90.0 * p as f64))
            .collect();
        components.push(component);
        let outputs: Vec<Value> = r
            .iter()
            .map(|n| json!({"type": "node_voltage", "node": n}))
            .collect();
        let run = run(&model(
            "2s-dirk",
            50e-6,
            1e-3,
            "steady_state",
            json!(components),
            json!(outputs),
        ));
        r.iter()
            .map(|n| run.steady(&format!("V({n})")))
            .collect::<Vec<Complex64>>()
    };
    let difference = |a: &[Complex64], b: &[Complex64]| {
        let norm = |v: &[Complex64]| v.iter().map(|x| x.norm_sqr()).sum::<f64>().sqrt();
        let d: Vec<Complex64> = a.iter().zip(b).map(|(x, y)| x - y).collect();
        norm(&d) / norm(b)
    };
    let reference = open_end(line("L1", &s, &r, length_km, per_km));
    let mut previous = f64::NAN;
    for sections in [2, 4, 8, 16, 32] {
        let pi = open_end(json!({"type": "pi_line", "name": "L1", "nodes": [s, r],
            "length_km": length_km, "sections": sections, "per_km": per_km}));
        let d = difference(&pi, &reference);
        eprintln!(
            "{sections} sections: difference {d:.3e}, ratio {:.3}",
            previous / d
        );
        if sections >= 8 {
            assert!((3.95..4.05).contains(&(previous / d)), "{sections}: {d:e}");
        }
        previous = d;
    }
}

#[test]
fn pi_sections_of_four_conductors_approach_the_travelling_wave_line() {
    // 300 km of a lossless line of four conductors (3.4 to 4.6 us/km) whose
    // modes are orthonormal.
    let per_km = lossless(
        &[650.0, 420.0, 380.0, 300.0],
        &[4.6e-6, 3.9e-6, 3.6e-6, 3.4e-6],
    );
    pi_sections_approach_the_travelling_wave_line(&per_km, 300.0);
}

#[test]
fn pi_sections_approach_the_line_of_three_phases_and_a_ground_wire() {
    // The L and C of examples/ground_wire_line.json (from
    // openkeito.line_constants: three phases in flat formation and a ground
    // wire above them), without resistance: L C is not symmetric, so the
    // transformation to the modes is not orthogonal (W^-1 != W^T).
    let l = [
        [2.298869e-3, 1.050720e-3, 9.120963e-4, 9.626163e-4],
        [1.050720e-3, 2.298869e-3, 1.050720e-3, 1.015350e-3],
        [9.120963e-4, 1.050720e-3, 2.298869e-3, 9.626163e-4],
        [9.626163e-4, 1.015350e-3, 9.626163e-4, 2.505526e-3],
    ];
    let cap = [
        [7.789563e-9, -1.415966e-9, -6.083187e-10, -9.000492e-10],
        [-1.415966e-9, 8.093279e-9, -1.415966e-9, -1.082507e-9],
        [-6.083187e-10, -1.415966e-9, 7.789563e-9, -9.000492e-10],
        [-9.000492e-10, -1.082507e-9, -9.000492e-10, 6.618301e-9],
    ];
    let per_km = LineParameters::Matrix {
        resistance_ohm_per_km: vec![vec![0.0; 4]; 4],
        inductance_h_per_km: l.iter().map(|r| r.to_vec()).collect(),
        capacitance_f_per_km: cap.iter().map(|r| r.to_vec()).collect(),
    };
    // L C is far from symmetric.
    let lc: Vec<Vec<f64>> = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| (0..4).map(|k| l[i][k] * cap[k][j]).sum())
                .collect()
        })
        .collect();
    let asymmetry = (0..4)
        .flat_map(|i| (0..4).map(move |j| (i, j)))
        .map(|(i, j)| (lc[i][j] - lc[j][i]).abs())
        .fold(0.0, f64::max);
    assert!(asymmetry > 1e-3 * lc[0][0], "{asymmetry:e}");
    pi_sections_approach_the_travelling_wave_line(&per_km, 300.0);
}

/// x of (a) x = b for a small complex matrix (Gauss with partial pivoting).
fn solve(mut a: Vec<Vec<Complex64>>, mut b: Vec<Complex64>) -> Vec<Complex64> {
    let n = b.len();
    for col in 0..n {
        let p = (col..n)
            .max_by(|&i, &j| a[i][col].norm().total_cmp(&a[j][col].norm()))
            .unwrap();
        a.swap(col, p);
        b.swap(col, p);
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            for k in col..n {
                let x = a[col][k];
                a[r][k] -= f * x;
            }
            let x = b[col];
            b[r] -= f * x;
        }
    }
    let mut x = vec![Complex64::ZERO; n];
    for i in (0..n).rev() {
        let s = (i + 1..n).fold(b[i], |s, k| s - a[i][k] * x[k]);
        x[i] = s / a[i][i];
    }
    x
}

#[test]
fn a_coupled_branch_of_five_conductors_has_the_phasors_of_its_matrices() {
    // Sines on five nodes, a coupled_rl from them to gnd: I = (R + j w L)^-1 V
    // in the steady state, and a run from it stays on it.
    let n = 5;
    let u = orthonormal(n);
    let r = from_modes(&u, &[1.0, 2.0, 3.0, 4.0, 5.0]);
    let l = from_modes(&u, &[0.02, 0.03, 0.05, 0.08, 0.1]);
    let s = nodes("s", n);
    let mut components: Vec<Value> = (0..n)
        .map(|p| sine(&format!("E{}", p + 1), &s[p], SOURCE[p], -72.0 * p as f64))
        .collect();
    components.push(
        json!({"type": "coupled_rl", "name": "Z", "nodes": [s, vec!["gnd"; n]],
        "impedance": {"type": "matrix", "resistance_ohm": rows(&r), "inductance_h": rows(&l)}}),
    );
    for method in METHODS {
        let run = run(&model(
            method,
            20e-6,
            40e-3,
            "steady_state",
            json!(components),
            json!([{"type": "branch_current", "component": "Z"}]),
        ));
        let z: Vec<Vec<Complex64>> = (0..n)
            .map(|i| (0..n).map(|j| c(r[i][j], W * l[i][j])).collect())
            .collect();
        let v: Vec<Complex64> = (0..n)
            // A sine is the cosine 90 degrees later.
            .map(|p| {
                Complex64::from_polar(
                    SOURCE[p] / 2.0_f64.sqrt(),
                    (-72.0 * p as f64 - 90.0).to_radians(),
                )
            })
            .collect();
        let expected = solve(z, v);
        for (p, e) in expected.iter().enumerate() {
            let name = format!("I(Z.{})", p + 1);
            let got = run.steady(&name);
            assert!(
                (got - e).norm() < 1e-12 * e.norm().max(1.0),
                "{p}: {got} {e}"
            );
            // The run stays on the sine: the phasor of its last two cycles.
            let measured = run.phasor(&name, 2);
            assert!(
                (measured - e).norm() < 1e-3 * e.norm(),
                "{method} {p}: {measured} {e}"
            );
        }
    }
}
