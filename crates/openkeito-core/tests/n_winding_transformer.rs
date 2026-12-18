//! The single-phase `transformer` of three to eight windings (format 0.22)
//! against closed forms: the short-circuit test of every pair of windings
//! gives back the impedance of the pair; the steady state of the windings
//! with loads, open windings, the magnetizing branch and the leakage in
//! front of it is that of the reduced matrix of the windings referred to
//! winding 0 (Dommel); the waveforms of both integration methods approach
//! it as (w h)^2; a tap change sets the ratios; and the saturation of the
//! magnetizing branch behind half of the leakage of a pair is that of the
//! two-winding T circuit of that pair.
//!
//! In per unit of the rated power and of the rated voltage of each winding,
//! with i_k the current into the dotted end of winding k:
//! v_k - v_m = sum_j B[k][j] i_j for k >= 1, B = Z_red - c 11^T, where
//! Z_red[k][k] = z_0k and Z_red[j][k] = (z_0j + z_0k - z_jk) / 2,
//! v_m = v_0 - c i_0 is the voltage across the magnetizing admittance y
//! (c = 0 without `magnetizing_leakage`) and i_0 = y v_m - sum_k i_k.
//!
//! Phasors are rms with a cosine reference.

mod common;

use common::phasors::*;
use common::{diagnostics, run_model as run, Run};
use serde_json::{json, Value};

type C = Complex64;

/// A transformer: rated voltages in kV, rated power in MVA and the pairs
/// (i, j, r + jx in percent on `base` MVA, base when given).
struct Spec {
    kv: Vec<f64>,
    s_mva: f64,
    pairs: Vec<(usize, usize, C, Option<f64>)>,
}

impl Spec {
    fn n(&self) -> usize {
        self.kv.len()
    }

    /// The `short_circuit` of the model.
    fn short_circuit(&self) -> Value {
        Value::Array(
            self.pairs
                .iter()
                .map(|&(i, j, z, base)| {
                    let mut p = json!({"windings": [i, j], "impedance_percent": z.norm(),
                                        "resistance_percent": z.re});
                    if let Some(base) = base {
                        p["base_power_mva"] = base.into();
                    }
                    p
                })
                .collect(),
        )
    }

    /// The impedance of the pair (i, j) in per unit of the rated power,
    /// as the model writes it (|z| and its resistive part).
    fn pair(&self, i: usize, j: usize) -> C {
        let &(_, _, z, base) = self
            .pairs
            .iter()
            .find(|p| (p.0, p.1) == (i.min(j), i.max(j)))
            .unwrap();
        let (abs, r) = (z.norm() / 100.0, z.re / 100.0);
        c(r, (abs * abs - r * r).sqrt()) * (self.s_mva / base.unwrap_or(self.s_mva))
    }

    /// Z_red, (N - 1) x (N - 1).
    fn reduced(&self) -> Vec<Vec<C>> {
        let n = self.n();
        let mut m = vec![vec![c(0.0, 0.0); n - 1]; n - 1];
        for j in 1..n {
            for k in 1..n {
                m[j - 1][k - 1] = if j == k {
                    self.pair(0, j)
                } else {
                    (self.pair(0, j) + self.pair(0, k) - self.pair(j, k)) * 0.5
                };
            }
        }
        m
    }

    /// The `transformer` with the dotted ends `d0`, `d1`, ... and the other
    /// ends at gnd, and the fields `extra`.
    fn component(&self, extra: Value) -> Value {
        let windings: Vec<Value> = (0..self.n())
            .map(|k| json!([format!("d{k}"), "gnd"]))
            .collect();
        let mut t = json!({"type": "transformer", "name": "T1", "windings": windings,
            "rated_voltage_kv": self.kv, "rated_power_mva": self.s_mva, "rated_frequency_hz": F,
            "short_circuit": self.short_circuit()});
        for (k, v) in extra.as_object().unwrap() {
            t[k] = v.clone();
        }
        t
    }
}

fn model(method: &str, h: f64, end: f64, components: Vec<Value>, outputs: Value) -> Value {
    json!({"format": "openkeito-model", "version": "0.22",
           "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                          "initialization": "steady_state"},
           "components": components, "outputs": outputs})
}

/// The negative star of a three-winding transformer: x 2, 8 and 3 percent
/// for the pairs (0, 1), (0, 2) and (1, 2) give the star branches 3.5, -1.5
/// and 4.5 percent, and a reduced matrix with the eigenvalues 0.39 and 9.61.
fn negative_star() -> Spec {
    Spec {
        kv: vec![12.47, 4.16, 0.48],
        s_mva: 3.0,
        pairs: vec![
            (0, 1, c(0.4, 2.0), None),
            (0, 2, c(0.5, 8.0), None),
            (1, 2, c(0.3, 3.0), None),
        ],
    }
}

/// Four windings, x of the pairs 7, 9, 12, 6, 10 and 8 percent, the
/// resistances those of the windings 0.3, 0.3, 0.4 and 0.5 percent; the pair
/// (1, 3) on half the rated power, and the pair (0, 1) on it written out.
fn four_windings() -> Spec {
    let r = [0.3, 0.3, 0.4, 0.5];
    let x = [
        ((0, 1), 7.0),
        ((0, 2), 9.0),
        ((0, 3), 12.0),
        ((1, 2), 6.0),
        ((1, 3), 10.0),
        ((2, 3), 8.0),
    ];
    Spec {
        kv: vec![7.2, 2.4, 2.4, 0.277],
        s_mva: 3.0,
        pairs: x
            .iter()
            .map(|&((i, j), x)| {
                let z = c(r[i] + r[j], x);
                match (i, j) {
                    (1, 3) => (i, j, z * 0.5, Some(1.5)),
                    (0, 1) => (i, j, z, Some(3.0)),
                    _ => (i, j, z, None),
                }
            })
            .collect(),
    }
}

/// Eight windings: x_ij = 8 + 4 (j - i) percent (a reduced matrix of
/// condition 24), r_ij = r_i + r_j with r_i = 0.1 + 0.05 i percent.
fn eight_windings() -> Spec {
    let kv = vec![132.0, 33.0, 11.0, 6.6, 3.3, 0.69, 0.4, 0.23];
    let mut pairs = Vec::new();
    for i in 0..8 {
        for j in i + 1..8 {
            let r = 0.2 + 0.05 * (i + j) as f64;
            pairs.push((i, j, c(r, 8.0 + 4.0 * (j - i) as f64), None));
        }
    }
    Spec {
        kv,
        s_mva: 50.0,
        pairs,
    }
}

/// The steady-state phasor of the column `name`.
fn steady(r: &Run, name: &str) -> C {
    r.steady(name)
}

fn relative(got: C, expected: C) -> f64 {
    (got - expected).norm() / expected.norm()
}

#[test]
fn the_short_circuit_test_of_every_pair_gives_back_its_impedance() {
    for (label, spec) in [
        ("negative star", negative_star()),
        ("four windings", four_windings()),
        ("eight windings", eight_windings()),
    ] {
        let n = spec.n();
        let mut worst: f64 = 0.0;
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                // Winding i driven, winding j short-circuited by a source of
                // no voltage, the others open.
                let v = spec.kv[i] * 1e3;
                let comps = vec![
                    json!({"type": "voltage_source", "name": "E", "nodes": [format!("d{i}"), "gnd"],
                           "waveform": {"type": "sine", "amplitude": 0.05 * v, "frequency_hz": F, "phase_deg": 30.0}}),
                    json!({"type": "voltage_source", "name": "S", "nodes": [format!("d{j}"), "gnd"],
                           "waveform": {"type": "sine", "amplitude": 0.0, "frequency_hz": F}}),
                    spec.component(json!({})),
                ];
                let r = run(&model(
                    "2s-dirk",
                    1e-5,
                    2e-5,
                    comps,
                    json!([{"type": "node_voltage", "node": format!("d{i}")},
                           {"type": "branch_current", "component": "T1"}]),
                ));
                let z_ohm = steady(&r, &format!("V(d{i})")) / steady(&r, &format!("I(T1.{i})"));
                let z_pu = z_ohm / (v * v / (spec.s_mva * 1e6));
                let e = relative(z_pu, spec.pair(i, j));
                worst = worst.max(e);
                assert!(
                    e < 1e-12,
                    "{label}: pair ({i}, {j}): {z_pu} against {} ({e:.1e})",
                    spec.pair(i, j)
                );
                // The current of the short-circuited winding: the same
                // power on the other side, as no current magnetizes.
                let i_j = steady(&r, &format!("I(T1.{j})")) * spec.kv[j];
                let i_i = steady(&r, &format!("I(T1.{i})")) * spec.kv[i];
                assert!(relative(-i_j, i_i) < 1e-12, "{label}: pair ({i}, {j})");
            }
        }
        eprintln!("{label}: worst relative error of the pairs {worst:.1e}");
    }
}

/// Solves a x = b by Gaussian elimination with partial pivoting.
fn solve(mut a: Vec<Vec<C>>, mut b: Vec<C>) -> Vec<C> {
    let n = b.len();
    for col in 0..n {
        let p = (col..n)
            .max_by(|&x, &y| a[x][col].norm().total_cmp(&a[y][col].norm()))
            .unwrap();
        a.swap(col, p);
        b.swap(col, p);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            for k in col..n {
                let v = a[col][k];
                a[row][k] -= f * v;
            }
            let v = b[col];
            b[row] -= f * v;
        }
    }
    let mut x = vec![c(0.0, 0.0); n];
    for row in (0..n).rev() {
        let s: C = (row + 1..n).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - s) / a[row][row];
    }
    x
}

/// The per-unit steady state of the windings with winding 0 at `v0`: the
/// load `loads[k]` (per unit, `None` for an open winding) on winding k >= 1,
/// the magnetizing admittance `y` behind `cz` of the leakage of winding 0.
/// Returns (i_0, v_1.., i_1..).
fn windings_steady(spec: &Spec, v0: C, loads: &[Option<C>], y: C, cz: C) -> (C, Vec<C>, Vec<C>) {
    let n = spec.n() - 1;
    let mut b = spec.reduced();
    for row in b.iter_mut() {
        for v in row.iter_mut() {
            *v -= cz;
        }
    }
    // Unknowns: v_m, i_1 .. i_n.
    let mut a = vec![vec![c(0.0, 0.0); n + 1]; n + 1];
    let mut rhs = vec![c(0.0, 0.0); n + 1];
    a[0][0] = c(1.0, 0.0) + cz * y;
    for v in a[0].iter_mut().skip(1) {
        *v = -cz;
    }
    rhs[0] = v0;
    for k in 1..=n {
        match loads[k - 1] {
            Some(z) => {
                a[k][0] = c(1.0, 0.0);
                for j in 1..=n {
                    a[k][j] = b[k - 1][j - 1];
                }
                a[k][k] += z;
            }
            None => a[k][k] = c(1.0, 0.0),
        }
    }
    let x = solve(a, rhs);
    let vm = x[0];
    let i: Vec<C> = x[1..].to_vec();
    let v: Vec<C> = (0..n)
        .map(|k| vm + (0..n).map(|j| b[k][j] * i[j]).sum::<C>())
        .collect();
    let i0 = y * vm - i.iter().sum::<C>();
    (i0, v, i)
}

/// The negative star with a resistive load of 1.2 and 2 per unit on
/// windings 1 and 2 (winding 2 the other way round, its dot at gnd), the
/// source at winding 0, a magnetizing branch of 1 percent with 0.2 percent
/// of loss, and `extra` fields.
fn loaded_negative_star(method: &str, h: f64, end: f64, extra: Value) -> (Spec, Value) {
    let spec = negative_star();
    let base = |k: usize| (spec.kv[k] * 1e3).powi(2) / (spec.s_mva * 1e6);
    let mut t = spec.component(json!({"no_load_current_percent": 1.0, "no_load_loss_kw": 6.0}));
    t["windings"][2] = json!(["gnd", "d2"]);
    for (k, v) in extra.as_object().unwrap() {
        t[k] = v.clone();
    }
    let comps = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": 12.47e3 * 2.0_f64.sqrt(), "frequency_hz": F, "phase_deg": 90.0}}),
        t,
        json!({"type": "resistor", "name": "R1", "nodes": ["d1", "gnd"], "resistance_ohm": 1.2 * base(1)}),
        json!({"type": "resistor", "name": "R2", "nodes": ["d2", "gnd"], "resistance_ohm": 2.0 * base(2)}),
    ];
    let outputs = json!([{"type": "node_voltage", "node": "d1"}, {"type": "node_voltage", "node": "d2"},
                         {"type": "branch_current", "component": "T1"}]);
    (spec, model(method, h, end, comps, outputs))
}

/// Magnetizing admittance of 1 percent with 0.2 percent of loss.
fn y_mag() -> C {
    c(0.002, -(1e-4_f64 - 4e-6).sqrt())
}

/// The expected phasors V(d1), V(d2), I(T1.0), I(T1.1), I(T1.2) of
/// `loaded_negative_star` with `cz` in front of the magnetizing branch.
fn expected_loaded(spec: &Spec, cz: C) -> Vec<(String, C)> {
    let s = spec.s_mva * 1e6;
    let w: Vec<f64> = spec.kv.iter().map(|v| v * 1e3).collect();
    let (i0, v, i) = windings_steady(
        spec,
        c(1.0, 0.0),
        &[Some(c(1.2, 0.0)), Some(c(2.0, 0.0))],
        y_mag(),
        cz,
    );
    vec![
        ("V(d1)".into(), v[0] * w[1]),
        // Winding 2 has its dot at gnd: V(d2) = -v_2.
        ("V(d2)".into(), -v[1] * w[2]),
        ("I(T1.0)".into(), i0 * (s / w[0])),
        ("I(T1.1)".into(), i[0] * (s / w[1])),
        ("I(T1.2)".into(), i[1] * (s / w[2])),
    ]
}

#[test]
fn the_steady_state_of_loaded_windings_is_that_of_the_reduced_matrix() {
    // Without leakage in front of the magnetizing branch, with a resistance
    // there only (a resistor), and with both (a coupled branch).
    for (extra, cz) in [
        (json!({}), c(0.0, 0.0)),
        (
            json!({"magnetizing_leakage": {"resistance_percent": 0.1, "reactance_percent": 0.0}}),
            c(0.001, 0.0),
        ),
        (
            json!({"magnetizing_leakage": {"resistance_percent": 0.1, "reactance_percent": 1.0}}),
            c(0.001, 0.01),
        ),
    ] {
        let (spec, m) = loaded_negative_star("2s-dirk", 2e-5, 4e-5, extra.clone());
        let r = run(&m);
        for (name, expected) in expected_loaded(&spec, cz) {
            let got = steady(&r, &name);
            let e = relative(got, expected);
            assert!(
                e < 1e-12,
                "{extra}: {name}: {got} against {expected} ({e:.1e})"
            );
        }
    }
}

#[test]
fn four_windings_with_one_open_and_leakage_in_front_of_the_magnetizing_branch() {
    let spec = four_windings();
    let s = spec.s_mva * 1e6;
    let w: Vec<f64> = spec.kv.iter().map(|v| v * 1e3).collect();
    let base = |k: usize| w[k] * w[k] / s;
    let t = spec.component(
        json!({"no_load_current_percent": 1.0, "no_load_loss_kw": 6.0,
        "magnetizing_leakage": {"resistance_percent": 0.15, "reactance_percent": 2.0}}),
    );
    let comps = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": w[0] * 2.0_f64.sqrt(), "frequency_hz": F, "phase_deg": 90.0}}),
        t,
        json!({"type": "resistor", "name": "R1", "nodes": ["d1", "gnd"], "resistance_ohm": 1.5 * base(1)}),
        json!({"type": "inductor", "name": "L2", "nodes": ["d2", "gnd"], "inductance_h": 3.0 * base(2) / W}),
    ];
    let outputs = json!([{"type": "node_voltage", "node": "d1"}, {"type": "node_voltage", "node": "d2"},
                         {"type": "node_voltage", "node": "d3"}, {"type": "branch_current", "component": "T1"}]);
    let r = run(&model("trapezoidal", 2e-5, 4e-5, comps, outputs));
    let (i0, v, i) = windings_steady(
        &spec,
        c(1.0, 0.0),
        &[Some(c(1.5, 0.0)), Some(c(0.0, 3.0)), None],
        y_mag(),
        c(0.0015, 0.02),
    );
    let expected = [
        ("V(d1)", v[0] * w[1]),
        ("V(d2)", v[1] * w[2]),
        ("V(d3)", v[2] * w[3]),
        ("I(T1.0)", i0 * (s / w[0])),
        ("I(T1.1)", i[0] * (s / w[1])),
        ("I(T1.2)", i[1] * (s / w[2])),
    ];
    for (name, expected) in expected {
        let got = steady(&r, name);
        let e = relative(got, expected);
        assert!(e < 1e-12, "{name}: {got} against {expected} ({e:.1e})");
    }
    // The open winding carries no current.
    assert!(steady(&r, "I(T1.3)").norm() < 1e-12 * steady(&r, "I(T1.1)").norm());
}

#[test]
fn the_waveforms_of_the_negative_star_approach_the_steady_state_as_the_square_of_the_step() {
    let h = 2e-5;
    for method in METHODS {
        let (spec, m) = loaded_negative_star(
            method,
            h,
            0.1,
            json!({"magnetizing_leakage": {"resistance_percent": 0.1, "reactance_percent": 1.0}}),
        );
        let r = run(&m);
        assert!(
            r.stats.warnings.is_empty(),
            "{method}: {:?}",
            r.stats.warnings
        );
        for (name, expected) in expected_loaded(&spec, c(0.001, 0.01)) {
            check(
                &format!("{method} {name}"),
                r.phasor(&name, 2),
                expected,
                (W * h).powi(2),
            );
        }
    }
}

#[test]
fn a_tap_change_sets_the_ratio_of_every_winding() {
    let spec = negative_star();
    let taps = [12.47, 4.16 * 1.05, 0.48 * 0.95];
    let t = spec.component(
        json!({"no_load_current_percent": 1.0, "no_load_loss_kw": 6.0,
        "tap_changes": [{"time_s": 0.0203, "rated_voltage_kv": taps}]}),
    );
    let comps = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": 12.47e3 * 2.0_f64.sqrt(), "frequency_hz": F}}),
        t,
    ];
    let outputs = json!([{"type": "node_voltage", "node": "d0"}, {"type": "node_voltage", "node": "d1"},
                         {"type": "node_voltage", "node": "d2"}]);
    let r = run(&model("2s-dirk", 1e-4, 0.04, comps, outputs));
    // Open windings: no current in the leakage, the ratio at every instant.
    let (c0, c1, c2) = (r.col("V(d0)"), r.col("V(d1)"), r.col("V(d2)"));
    let mut after = 0;
    // From the first step on: the row at t = 0 is solved over a short
    // interval after it, in which the open windings are not tied to the
    // ratio to rounding.
    for (t, row) in r.t.iter().zip(&r.rows).skip(1) {
        // The row at the time of the change is the last of the old tap.
        let kv = if *t > 0.0203 + 1e-9 {
            after += 1;
            taps
        } else {
            [12.47, 4.16, 0.48]
        };
        let v0 = row[c0];
        for (k, col) in [(1, c1), (2, c2)] {
            let expected = v0 * kv[k] / kv[0];
            assert!(
                (row[col] - expected).abs() <= 1e-12 * 12.47e3 * kv[k] / kv[0],
                "t = {t}: V(d{k}) {} against {expected}",
                row[col]
            );
        }
    }
    assert!(after > 100);
    // One event for the transformer.
    let events: Vec<_> = r
        .stats
        .events
        .iter()
        .map(|e| (e.component.as_str(), e.action))
        .collect();
    assert_eq!(events, [("T1", "step")]);
}

/// A tap change of every winding, winding 0 included, with loads and the
/// leakage in front of the magnetizing branch (a coupled branch, or a
/// resistor alone): once its transients have decayed, the transformer is the
/// one rated at the voltages of the new tap, in the phasors of the last
/// period (within 2.5e-10). The coupled leakage at the new voltages, the
/// magnetizing branch and the leakage in front of it all follow the tap; any
/// one of them left at the old voltages moves a phasor by 8e-6 (the
/// magnetizing branch) to 1e-3.
#[test]
fn a_loaded_tap_change_of_every_winding_is_the_transformer_rated_at_the_new_tap() {
    let taps = json!([12.47 * 1.04, 4.16 * 1.05, 0.48 * 0.95]);
    let h = 1e-4;
    for leakage in [
        json!({"resistance_percent": 0.1, "reactance_percent": 1.0}),
        json!({"resistance_percent": 0.1, "reactance_percent": 0.0}),
    ] {
        let (_, tapped) = loaded_negative_star(
            "2s-dirk",
            h,
            1.0,
            json!({"magnetizing_leakage": leakage,
                   "tap_changes": [{"time_s": 0.0201, "rated_voltage_kv": taps}]}),
        );
        let (_, rated) = loaded_negative_star(
            "2s-dirk",
            h,
            1.0,
            json!({"magnetizing_leakage": leakage, "rated_voltage_kv": taps}),
        );
        let (a, b) = (run(&tapped), run(&rated));
        assert_eq!(a.columns, b.columns);
        // The fundamental of the last period: the magnetizing current keeps
        // a dc part that decays over seconds through the small resistance in
        // front of it, and the phasor does not see it.
        for name in &a.columns {
            let (got, expected) = (a.phasor(name, 1), b.phasor(name, 1));
            let e = relative(got, expected);
            eprintln!("{leakage}: {name}: {e:.2e}");
            assert!(
                e < 1e-8,
                "{leakage}: {name}: {got} against {expected} ({e:.1e})"
            );
        }
    }
}

/// Inrush of a 10 kV / 1 kV / 0.4 kV transformer switched in at a voltage
/// zero with its windings 1 and 2 open: the magnetizing branch behind half
/// of the leakage of the pair (0, 1) is the T circuit of the two-winding
/// transformer of that pair, and its other windings carry no current.
#[test]
fn the_inrush_behind_half_of_a_pair_is_that_of_the_two_winding_transformer() {
    let saturation = json!({"current_pu": [0.006, 0.756], "flux_pu": [1.2, 1.5]});
    let source = json!({"type": "voltage_source", "name": "E1", "nodes": ["n0", "gnd"],
                        "waveform": {"type": "sine", "amplitude": 14142.13562373095, "frequency_hz": F}});
    let rs =
        json!({"type": "resistor", "name": "RS", "nodes": ["n0", "d0"], "resistance_ohm": 0.5});
    // The flux linkage of the magnetizing branch, which the component offers
    // as a signal.
    let outputs = json!([{"type": "branch_current", "component": "T1"},
                         {"type": "signal", "signal": "flux"}]);
    let two = json!({"type": "transformer", "name": "T1", "windings": [["d0", "gnd"], ["d1", "gnd"]],
        "rated_voltage_kv": [10.0, 1.0], "rated_power_mva": 1.0, "rated_frequency_hz": F,
        "impedance_percent": 6.0, "resistance_percent": 1.0, "no_load_current_percent": 0.5,
        "saturation": saturation});
    let three = json!({"type": "transformer", "name": "T1", "windings": [["d0", "gnd"], ["d1", "gnd"], ["d2", "gnd"]],
        "rated_voltage_kv": [10.0, 1.0, 0.4], "rated_power_mva": 1.0, "rated_frequency_hz": F,
        "short_circuit": [
            {"windings": [0, 1], "impedance_percent": 6.0, "resistance_percent": 1.0},
            {"windings": [0, 2], "impedance_percent": 9.0, "resistance_percent": 1.2},
            {"windings": [1, 2], "impedance_percent": 4.0, "resistance_percent": 0.8}],
        "magnetizing_leakage": {"resistance_percent": 0.5, "reactance_percent": (36.0_f64 - 1.0).sqrt() / 2.0},
        "no_load_current_percent": 0.5, "saturation": saturation});
    let go = |t: &Value| {
        let mut m = model(
            "2s-dirk",
            5e-5,
            0.1,
            vec![source.clone(), rs.clone(), t.clone()],
            outputs.clone(),
        );
        m["simulation"]["initialization"] = "none".into();
        m["controls"] = json!([{"type": "measurement", "name": "flux",
            "quantity": {"type": "component_signal", "component": "T1", "signal": "mag.flux_wb"}}]);
        run(&m)
    };
    let (a, b) = (go(&two), go(&three));
    let peak = |r: &Run, name: &str| {
        let k = r.col(name);
        r.rows.iter().map(|row| row[k].abs()).fold(0.0, f64::max)
    };
    // The first peak: 1.85 times the rated peak current (141 A).
    let i_peak = peak(&a, "I(T1.0)");
    assert!(i_peak > 1.8 * 141.4, "{i_peak}");
    // The flux reaches twice its rated peak, 2 sqrt(2) 10 kV / (2 pi 50 Hz).
    let flux_peak = peak(&a, "S(flux)");
    assert!(
        flux_peak > 1.9 * 45.0 && flux_peak < 2.0 * 45.1,
        "{flux_peak}"
    );
    for name in ["I(T1.0)", "S(flux)"] {
        let (ka, kb) = (a.col(name), b.col(name));
        let scale = peak(&a, name);
        let worst = a
            .rows
            .iter()
            .zip(&b.rows)
            .map(|(x, y)| (x[ka] - y[kb]).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-9 * scale, "{name}: {worst:.3e} of {scale:.3e}");
    }
    for name in ["I(T1.1)", "I(T1.2)"] {
        assert!(peak(&b, name) < 1e-12 * i_peak, "{name}");
    }
}

#[test]
fn the_columns_of_eight_windings_are_named_by_winding() {
    let spec = eight_windings();
    let comps = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": 132e3, "frequency_hz": F}}),
        spec.component(json!({"no_load_current_percent": 0.5})),
    ];
    let r = run(&model(
        "2s-dirk",
        1e-4,
        1e-3,
        comps,
        json!([{"type": "branch_current", "component": "T1"}]),
    ));
    let expected: Vec<String> = (0..8).map(|k| format!("I(T1.{k})")).collect();
    assert_eq!(r.columns, expected);
    assert!(r.stats.warnings.is_empty(), "{:?}", r.stats.warnings);
}

#[test]
fn a_set_of_pairs_that_is_not_passive_is_refused_before_the_run() {
    // x 2, 8 and 11 percent: sqrt(2) + sqrt(8) = 4.24 > sqrt(11) = 3.32 but
    // x 2, 8 and 18: sqrt(18) = 4.24 is the sum, not less.
    let mut spec = negative_star();
    spec.pairs[2].2 = c(0.3, 18.0);
    let comps = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["d0", "gnd"],
               "waveform": {"type": "sine", "amplitude": 1e3, "frequency_hz": F}}),
        spec.component(json!({})),
    ];
    let d = diagnostics(&model("2s-dirk", 1e-4, 1e-3, comps, json!([])));
    let codes: Vec<&str> = d.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["E342"], "{d:#?}");
}
