//! Lines: the pi line, the travelling-wave (Bergeron) line and the line
//! parameters per km. A line has three phases (`buses`) or, from format
//! "0.14", N conductors (`nodes`) with N x N matrices.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::conductors::Ends;
use super::three_phase::{sequence_matrix, square, BusRef, Impedance, SquareMatrix};
use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{self, p, ComponentInfo};
use crate::check::{check_matrix, positive, range_error, sequence_of_three, sequence_values};
use crate::diagnostic::Diagnostic;
use crate::matrix::{cholesky, jacobi, lower_inverse, mat_mul, transposed, zeros};
use crate::model::{Simulation, GROUND};
use crate::version::FormatVersion;

/// Parameters of a line per km of length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum LineParameters {
    /// Positive- and zero-sequence values of a transposed line: resistances
    /// at least 0, inductances and capacitances above 0. The capacitances are
    /// those of the sequence networks (phase to ground for zero sequence).
    Sequence {
        r1_ohm_per_km: f64,
        l1_h_per_km: f64,
        c1_f_per_km: f64,
        r0_ohm_per_km: f64,
        l0_h_per_km: f64,
        c0_f_per_km: f64,
    },
    /// Matrices of the conductors, all symmetric: 3 x 3 in the order a, b, c
    /// of `buses`, N x N in the order of `nodes`. The capacitance matrix is
    /// the nodal (Maxwell) matrix: i = C dv/dt with v the voltages to
    /// ground, so its diagonal is positive and its off-diagonal entries are
    /// negative or zero. L and C positive definite, R positive semidefinite.
    Matrix {
        resistance_ohm_per_km: SquareMatrix,
        inductance_h_per_km: SquareMatrix,
        capacitance_f_per_km: SquareMatrix,
    },
}

impl LineParameters {
    /// (R, L, C) matrices per km.
    pub fn matrices(&self) -> (SquareMatrix, SquareMatrix, SquareMatrix) {
        match self {
            LineParameters::Sequence {
                r1_ohm_per_km,
                l1_h_per_km,
                c1_f_per_km,
                r0_ohm_per_km,
                l0_h_per_km,
                c0_f_per_km,
            } => (
                square(&sequence_matrix(*r1_ohm_per_km, *r0_ohm_per_km)),
                square(&sequence_matrix(*l1_h_per_km, *l0_h_per_km)),
                square(&sequence_matrix(*c1_f_per_km, *c0_f_per_km)),
            ),
            LineParameters::Matrix {
                resistance_ohm_per_km,
                inductance_h_per_km,
                capacitance_f_per_km,
            } => (
                resistance_ohm_per_km.clone(),
                inductance_h_per_km.clone(),
                capacitance_f_per_km.clone(),
            ),
        }
    }
}

/// The parameters of a line of `n` conductors.
pub(crate) fn check_line_parameters(
    l: &LineParameters,
    path: &str,
    name: &str,
    n: usize,
    d: &mut Vec<Diagnostic>,
) {
    match l {
        LineParameters::Sequence { .. } if n != 3 => sequence_of_three(d, path, name, n),
        LineParameters::Sequence {
            r1_ohm_per_km,
            l1_h_per_km,
            c1_f_per_km,
            r0_ohm_per_km,
            l0_h_per_km,
            c0_f_per_km,
        } => {
            sequence_values(
                path,
                name,
                &[
                    ("r1_ohm_per_km", *r1_ohm_per_km),
                    ("r0_ohm_per_km", *r0_ohm_per_km),
                ],
                false,
                d,
            );
            sequence_values(
                path,
                name,
                &[
                    ("l1_h_per_km", *l1_h_per_km),
                    ("l0_h_per_km", *l0_h_per_km),
                    ("c1_f_per_km", *c1_f_per_km),
                    ("c0_f_per_km", *c0_f_per_km),
                ],
                true,
                d,
            );
        }
        LineParameters::Matrix {
            resistance_ohm_per_km,
            inductance_h_per_km,
            capacitance_f_per_km,
        } => {
            check_matrix(
                path,
                name,
                "resistance_ohm_per_km",
                resistance_ohm_per_km,
                n,
                false,
                d,
            );
            check_matrix(
                path,
                name,
                "inductance_h_per_km",
                inductance_h_per_km,
                n,
                true,
                d,
            );
            check_matrix(
                path,
                name,
                "capacitance_f_per_km",
                capacitance_f_per_km,
                n,
                true,
                d,
            );
        }
    }
}

fn one_section() -> u32 {
    1
}

/// Line of three phases or N conductors as `sections` cascaded pi sections.
/// Each section has the series coupled R and L of length_km/sections and
/// half of its shunt capacitance to ground at each end; the half
/// capacitances of adjacent sections add up.
///
/// The terminal currents I(<name>.0.a) and I(<name>.1.a) (I(<name>.0.1) ...
/// for conductors written with `nodes`) flow into the line at the first and
/// the second end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiLine {
    pub name: String,
    /// [from, to] of three phases: each a bus or three node names. Give
    /// `buses` or `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<[BusRef; 2]>,
    /// [from, to] of N conductors (format "0.14"): each a list of N node
    /// names, one per conductor; the matrices of `per_km` are N x N.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<[Vec<String>; 2]>,
    /// Must be > 0.
    pub length_km: f64,
    /// Number of pi sections, >= 1. Default 1.
    #[serde(default = "one_section")]
    pub sections: u32,
    pub per_km: LineParameters,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

/// Largest number of pi sections of one line.
const MAX_SECTIONS: u32 = 10_000;

impl PiLine {
    /// The ends of the line as written.
    pub fn ends(&self) -> Ends<'_> {
        Ends {
            buses: self.buses.as_ref(),
            nodes: self.nodes.as_ref(),
        }
    }
}

impl ComponentSpec for PiLine {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[".0", ".1"]))
    }
    fn voltage_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "pi_line"
    }
    fn since(&self) -> FormatVersion {
        self.ends().format_version().unwrap_or(FormatVersion::V0_3)
    }
    fn node_names(&self) -> Vec<String> {
        self.ends().node_lists().concat()
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        self.ends().terminals()
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        self.ends().check(&self.name, p, d);
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let (l, name) = (self, self.name.as_str());
        if !positive(l.length_km) {
            range_error(
                d,
                p,
                name,
                "length_km",
                l.length_km,
                "Length must be > 0 km.",
            );
        }
        if l.sections == 0 || l.sections > MAX_SECTIONS {
            range_error(
                d,
                p,
                name,
                "sections",
                l.sections as f64,
                &format!(
                "Use 1 to {MAX_SECTIONS} sections. More sections approach the distributed line; \
                 for long lines a section per 10 to 30 km is common."
            ),
            );
        }
        let n = l.ends().count();
        if n > 0 {
            check_line_parameters(&l.per_km, &format!("{p}.per_km"), name, n, d);
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        // Series branches and the shunt capacitances to ground.
        let ends = self.ends();
        let mut v = ends.pairs();
        v.extend(
            ends.node_lists()[0]
                .iter()
                .map(|n| (n.clone(), GROUND.to_string())),
        );
        v
    }
    // A pi line is connected to gnd through its capacitances without naming
    // it.
    fn grounds_implicitly(&self) -> bool {
        true
    }
    fn series_impedance(&self) -> Option<(SquareMatrix, SquareMatrix, &'static str)> {
        let (r, l, _) = self.per_km.matrices();
        Some((r, l, "per_km"))
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "pi_line",
            category: "circuit",
            summary: "Line of three phases (buses) or N conductors (nodes, format 0.14) as cascaded pi sections: each section has the coupled series R and L of length_km/sections and half its shunt capacitance to ground at each end.",
            sign_convention: "Terminal currents I(<name>.0.a) etc. flow from the bus into the line at buses[0], I(<name>.1.a) etc. at buses[1]; with nodes, I(<name>.0.1) ... I(<name>.0.N) at nodes[0] and I(<name>.1.k) at nodes[1]. Branch voltages U(<name>.a) are V(buses[0].p) - V(buses[1].p), U(<name>.k) V(nodes[0][k-1]) - V(nodes[1][k-1]).",
            parameters: vec![
                catalog::name(),
                p("buses", "", false, "[from, to] of three phases; each a bus or three node names. See bus. Give buses or nodes."),
                p("nodes", "", false, "[[from nodes], [to nodes]] of N conductors (format 0.14): one node per conductor at each end, 1 to 12 conductors; the per_km matrices are N x N in this order. Give buses or nodes."),
                p("length_km", "km", true, "Length, > 0."),
                p("sections", "", false, "Number of pi sections, 1 to 10000. Default 1."),
                p("per_km", "ohm/km, H/km, F/km", true, "{\"type\":\"sequence\",\"r1_ohm_per_km\",\"l1_h_per_km\",\"c1_f_per_km\",\"r0_ohm_per_km\",\"l0_h_per_km\",\"c0_f_per_km\"} (three phases; sequence capacitances, zero sequence phase to ground) | {\"type\":\"matrix\",\"resistance_ohm_per_km\":[[3x3 or NxN]],\"inductance_h_per_km\":[[...]],\"capacitance_f_per_km\":[[...]]} (nodal capacitance matrix: positive diagonal, negative off-diagonal)."),
            ],
            example: json!({"type": "pi_line", "name": "LINE1", "buses": ["src", "b2"], "length_km": 50.0, "sections": 2,
                "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.0009, "c1_f_per_km": 1.25e-8, "r0_ohm_per_km": 0.2, "l0_h_per_km": 0.003, "c0_f_per_km": 6.0e-9}}),
        }
    }
}

/// One travelling-wave mode of a line of a given length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineMode {
    /// Characteristic impedance sqrt(L/C) of the mode in ohm.
    pub surge_impedance_ohm: f64,
    /// Travel time length * sqrt(L C) of the mode in seconds.
    pub travel_time_s: f64,
    /// Series resistance of the mode over the whole length in ohm.
    pub resistance_ohm: f64,
}

/// The decomposition of a line into modes that travel independently of
/// each other: three for three phases, N for N conductors.
#[derive(Debug, Clone, PartialEq)]
pub struct LineModes {
    /// The modes, the slowest first.
    pub modes: Vec<LineMode>,
    /// Row k gives the voltage of mode k from the voltages of the
    /// conductors: v_mode = W v. The currents of the conductors follow from
    /// the mode currents with the transpose, i = W^T i_mode, so power is the
    /// same in both descriptions. The rows have length 1.
    pub transform: SquareMatrix,
    /// What the modes leave out: the largest |R_jk| / sqrt(R_jj R_kk) of the
    /// resistance matrix in modal quantities, 0 for a balanced line.
    pub resistance_coupling: f64,
}

/// Modes with travel times closer than this (relative) count as one
/// eigenvalue: within their subspace the modes are chosen so that the
/// resistance matrix is diagonal too.
const SAME_VELOCITY: f64 = 1e-9;

/// The Clarke transformation with rows of length 1: the zero-sequence mode
/// and two line modes [Clarke].
fn clarke() -> SquareMatrix {
    let (r3, r6, r2) = (3.0_f64.sqrt(), 6.0_f64.sqrt(), 2.0_f64.sqrt());
    vec![
        vec![1.0 / r3, 1.0 / r3, 1.0 / r3],
        vec![2.0 / r6, -1.0 / r6, -1.0 / r6],
        vec![0.0, 1.0 / r2, -1.0 / r2],
    ]
}

/// (L, C, R) per km of the modes of the matrices of n conductors, the rows
/// of the transformation and the coupling that the modes leave out.
///
/// With L = S S^T (Cholesky) and S^T C S = Q diag(lambda) Q^T, the rows of
/// W = Q^T S^-1 are left eigenvectors of L C: W L W^T = 1 and
/// W^-T C W^-1 = diag(lambda) [Wedepohl; Dommel]. L and C are symmetric and
/// positive definite, so the eigenvalues are real and positive whatever the
/// line. The modes are then scaled to rows of length 1 and ordered by
/// travel time, the slowest first.
#[allow(clippy::type_complexity)]
fn matrix_modes(
    r: &[Vec<f64>],
    l: &[Vec<f64>],
    c: &[Vec<f64>],
) -> Option<(Vec<(f64, f64, f64)>, SquareMatrix, f64)> {
    let n = l.len();
    let s = cholesky(l)?;
    let s_inv = lower_inverse(&s);
    let m = mat_mul(&mat_mul(&transposed(&s), c), &s);
    // Rounding leaves m symmetric to a few ulp only; make it exact.
    let mut symmetric = m.clone();
    for i in 0..n {
        for j in 0..i {
            symmetric[i][j] = 0.5 * (m[i][j] + m[j][i]);
            symmetric[j][i] = symmetric[i][j];
        }
    }
    let (lambda, mut q) = jacobi(&symmetric);
    if !lambda.iter().all(|v| v.is_finite() && *v > 0.0) {
        return None;
    }
    let largest = lambda.iter().fold(0.0_f64, |a, v| a.max(*v));
    // R in the quantities of S: B = S^-1 R S^-T.
    let b = mat_mul(&mat_mul(&s_inv, r), &transposed(&s_inv));
    let modal = |q: &[Vec<f64>]| mat_mul(&mat_mul(&transposed(q), &b), q);
    // Within modes of one velocity any basis diagonalizes L C: take the one
    // that diagonalizes R there as well.
    let present = modal(&q);
    let mut block = zeros(n);
    let mut degenerate = false;
    for i in 0..n {
        block[i][i] = present[i][i];
        for j in 0..i {
            if (lambda[i] - lambda[j]).abs() <= SAME_VELOCITY * largest {
                degenerate = true;
                block[i][j] = 0.5 * (present[i][j] + present[j][i]);
                block[j][i] = block[i][j];
            }
        }
    }
    if degenerate {
        let (_, u) = jacobi(&block);
        q = mat_mul(&q, &u);
    }
    let r_modal = modal(&q);
    let r_scale = (1..n).fold(r_modal[0][0], |a, i| a.max(r_modal[i][i]));
    let mut coupling = 0.0_f64;
    for i in 0..n {
        for j in 0..i {
            let own = (r_modal[i][i] * r_modal[j][j]).max(0.0).sqrt();
            let off = r_modal[i][j].abs();
            if own > 1e-12 * r_scale {
                coupling = coupling.max(off / own);
            } else if off > 1e-12 * r_scale {
                coupling = 1.0;
            }
        }
    }
    // v_mode = Q^T S^-1 v, each row scaled to length 1: a row divided by its
    // length k has L = 1/k^2, C = lambda k^2 and R = r/k^2.
    let w = mat_mul(&transposed(&q), &s_inv);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| lambda[j].total_cmp(&lambda[i]));
    let mut values = Vec::with_capacity(n);
    let mut transform = Vec::with_capacity(n);
    for &i in &order {
        let k2: f64 = w[i].iter().map(|v| v * v).sum();
        let k = k2.sqrt();
        values.push((1.0 / k2, lambda[i] * k2, r_modal[i][i].max(0.0) / k2));
        transform.push(w[i].iter().map(|v| v / k).collect());
    }
    Some((values, transform, coupling))
}

/// The modes of a line of `length_km`. `None` when the parameters are not
/// those of a line (they are reported by the checks of the parameters).
///
/// Sequence values: the Clarke transformation; the zero-sequence mode comes
/// first, then two line modes with the positive-sequence values. Matrices:
/// the modes of L C (`matrix_modes`), as many as the matrices have rows. The
/// resistance in modal quantities, W R W^T, is diagonal only for some
/// lines; `resistance_coupling` says how far it is from that.
pub fn line_modes(per_km: &LineParameters, length_km: f64) -> Option<LineModes> {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !ok(length_km) {
        return None;
    }
    let (values, transform, resistance_coupling) = match per_km {
        LineParameters::Sequence {
            r1_ohm_per_km,
            l1_h_per_km,
            c1_f_per_km,
            r0_ohm_per_km,
            l0_h_per_km,
            c0_f_per_km,
        } => {
            let zero = (*l0_h_per_km, *c0_f_per_km, *r0_ohm_per_km);
            let line = (*l1_h_per_km, *c1_f_per_km, *r1_ohm_per_km);
            (vec![zero, line, line], clarke(), 0.0)
        }
        LineParameters::Matrix {
            resistance_ohm_per_km,
            inductance_h_per_km,
            capacitance_f_per_km,
        } => {
            let n = inductance_h_per_km.len();
            let square = |m: &[Vec<f64>]| crate::matrix::is_square(m, n);
            if n == 0
                || !square(resistance_ohm_per_km)
                || !square(inductance_h_per_km)
                || !square(capacitance_f_per_km)
            {
                return None;
            }
            matrix_modes(
                resistance_ohm_per_km,
                inductance_h_per_km,
                capacitance_f_per_km,
            )?
        }
    };
    let mut modes = Vec::with_capacity(values.len());
    for (l, c, r) in values {
        if !(ok(l) && ok(c) && r.is_finite() && r >= 0.0) {
            return None;
        }
        let mode = LineMode {
            surge_impedance_ohm: (l / c).sqrt(),
            travel_time_s: length_km * (l * c).sqrt(),
            resistance_ohm: r * length_km,
        };
        if !(ok(mode.surge_impedance_ohm) && ok(mode.travel_time_s)) {
            return None;
        }
        modes.push(mode);
    }
    Some(LineModes {
        modes,
        transform,
        resistance_coupling,
    })
}

/// Modes of an artificial transmission line approximating series R, L with
/// travel time `tau_s` (one time step): `C_phase = tau_s^2 * L^{-1}`, so every
/// mode has travel time `tau_s` and characteristic impedance `Z_c,k = L_k / tau_s`.
///
/// Simultaneously diagonalizes any symmetric positive-definite `L` and
/// positive-semidefinite `R` by congruence (`L = S S^T`,
/// `S^{-1} R S^{-T} = Q Lambda Q^T`, `W = Q^T S^{-1}` with unit-norm rows),
/// giving zero modal resistance coupling (`resistance_coupling == 0.0`).
pub fn artificial_line_modes(r: &[Vec<f64>], l: &[Vec<f64>], tau_s: f64) -> Option<LineModes> {
    let n = l.len();
    if n == 0
        || !crate::matrix::is_square(l, n)
        || !crate::matrix::is_square(r, n)
        || !positive(tau_s)
    {
        return None;
    }
    let make_mode = |r_k: f64, l_k: f64| -> Option<LineMode> {
        if !(positive(l_k) && r_k.is_finite() && r_k >= 0.0) {
            return None;
        }
        let zc = l_k / tau_s;
        let z_eff = zc + 0.25 * r_k;
        let c_k = tau_s / zc;
        if !(positive(zc) && positive(z_eff) && positive(1.0 / z_eff) && positive(c_k)) {
            return None;
        }
        Some(LineMode {
            surge_impedance_ohm: zc,
            travel_time_s: tau_s,
            resistance_ohm: r_k,
        })
    };
    if n == 1 {
        let mode = make_mode(r[0][0], l[0][0])?;
        return Some(LineModes {
            modes: vec![mode],
            transform: vec![vec![1.0]],
            resistance_coupling: 0.0,
        });
    }
    let r_scale = r.iter().flatten().fold(0.0_f64, |acc, v| {
        if v.is_finite() {
            acc.max(v.abs())
        } else {
            f64::INFINITY
        }
    });
    if !r_scale.is_finite() {
        return None;
    }
    let s = cholesky(l)?;
    let si = lower_inverse(&s);
    if !si.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let a = mat_mul(&mat_mul(&si, r), &transposed(&si));
    let mut symmetric = zeros(n);
    for i in 0..n {
        if !a[i][i].is_finite() {
            return None;
        }
        symmetric[i][i] = a[i][i];
        for j in 0..i {
            let v = 0.5 * (a[i][j] + a[j][i]);
            if !v.is_finite() {
                return None;
            }
            symmetric[i][j] = v;
            symmetric[j][i] = v;
        }
    }
    let a_scale = symmetric
        .iter()
        .flatten()
        .fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let r_tol = crate::check::MATRIX_TOLERANCE * r_scale;
    let lambda_tol = 1e-12 * a_scale;
    let (lambda, q) = jacobi(&symmetric);
    let w_tilde = mat_mul(&transposed(&q), &si);
    let mut transform = zeros(n);
    let mut modes = Vec::with_capacity(n);
    for k in 0..n {
        if !lambda[k].is_finite() {
            return None;
        }
        let norm2: f64 = w_tilde[k].iter().map(|v| v * v).sum();
        let norm = norm2.sqrt();
        if !positive(norm) {
            return None;
        }
        for j in 0..n {
            let entry = w_tilde[k][j] / norm;
            if !entry.is_finite() {
                return None;
            }
            transform[k][j] = entry;
        }
        let l_k = 1.0 / norm2;
        let raw_r_k = lambda[k] * l_k;
        // Clamp only tiny negative eigenvalues from floating-point roundoff
        // (or matrix-tolerance noise accepted by `definiteness_ok`); reject
        // genuinely indefinite resistance matrices.
        if raw_r_k < -r_tol && lambda[k] < -lambda_tol {
            return None;
        }
        let r_k = raw_r_k.max(0.0);
        modes.push(make_mode(r_k, l_k)?);
    }
    Some(LineModes {
        modes,
        transform,
        resistance_coupling: 0.0,
    })
}

/// Modes of an artificial one-step line built from a `coupled_rl` [`Impedance`].
/// Sequence parameters use the Clarke transformation (mode 0 zero-sequence,
/// modes 1 and 2 positive-sequence); general matrices use congruence
/// diagonalization ([`artificial_line_modes`]).
pub fn artificial_line_modes_of_impedance(imp: &Impedance, tau_s: f64) -> Option<LineModes> {
    if !positive(tau_s) {
        return None;
    }
    match imp {
        Impedance::Sequence {
            r1_ohm,
            l1_h,
            r0_ohm,
            l0_h,
        } => {
            let mut modes = Vec::with_capacity(3);
            for (r_k, l_k) in [(*r0_ohm, *l0_h), (*r1_ohm, *l1_h), (*r1_ohm, *l1_h)] {
                if !(positive(l_k) && r_k.is_finite() && r_k >= 0.0) {
                    return None;
                }
                let zc = l_k / tau_s;
                let z_eff = zc + 0.25 * r_k;
                let c_k = tau_s / zc;
                if !(positive(zc) && positive(z_eff) && positive(1.0 / z_eff) && positive(c_k)) {
                    return None;
                }
                modes.push(LineMode {
                    surge_impedance_ohm: zc,
                    travel_time_s: tau_s,
                    resistance_ohm: r_k,
                });
            }
            Some(LineModes {
                modes,
                transform: clarke(),
                resistance_coupling: 0.0,
            })
        }
        Impedance::Matrix {
            resistance_ohm,
            inductance_h,
        } => artificial_line_modes(resistance_ohm, inductance_h, tau_s),
    }
}

/// How far the travel time of a mode may be below the time step and still
/// count as one step (the two are decimal numbers, their quotient is
/// rounded). The solver takes a quotient this close to a whole number as
/// that number.
pub const TRAVEL_TIME_TOLERANCE: f64 = 1e-9;

/// Below this many time steps of travel time a line reads its delayed
/// values by a straight line between two steps instead of the cubic through
/// four (W235).
pub const CUBIC_READING_STEPS: f64 = 2.0;

/// W235 for the modes (name, travel time) of a line whose travel time is
/// between one and `CUBIC_READING_STEPS` time steps, or nothing. One whole
/// step (to `TRAVEL_TIME_TOLERANCE`) is read exactly and is not reported.
pub(crate) fn short_travel_time_warning(
    line: &str,
    kind: &str,
    path: String,
    modes: &[(String, f64)],
    h: f64,
) -> Option<Diagnostic> {
    let short: Vec<String> = modes
        .iter()
        .filter(|(_, tau)| {
            let q = tau / h;
            q < CUBIC_READING_STEPS * (1.0 - TRAVEL_TIME_TOLERANCE)
                && (q - 1.0).abs() > TRAVEL_TIME_TOLERANCE
        })
        .map(|(name, tau)| format!("{name} {tau:e} s ({:.3} steps)", tau / h))
        .collect();
    if short.is_empty() {
        return None;
    }
    let shortest = modes.iter().fold(f64::INFINITY, |a, (_, t)| a.min(*t));
    Some(Diagnostic::warning(
        "W235",
        path,
        format!(
            "\"{line}\" has a travel time below two time steps of {h:e} s: {}",
            short.join(", ")
        ),
        format!(
            "Below two steps a {kind} reads its delayed values by a straight line between \
             two steps instead of the cubic through four, which spreads and damps the fronts \
             (errors of more than 10 % are possible). Set time_step_s to {:e} or less.",
            shortest / CUBIC_READING_STEPS
        ),
    ))
}

/// Above this coupling between two modes of the resistance matrix a line
/// cannot be a `bergeron_line` (E231), and above `COUPLING_WARNING` the
/// model gets a warning (W231).
const COUPLING_LIMIT: f64 = 0.1;
const COUPLING_WARNING: f64 = 0.01;

/// Line of three phases or N conductors with distributed, constant
/// parameters: travelling waves (Bergeron's method). The line is split into
/// as many modes as it has conductors; each is a lossless line with the
/// characteristic impedance sqrt(L/C) and the travel time length * sqrt(L C),
/// with its series resistance lumped as R/4 at each end and R/2 in the
/// middle. Sequence values give the zero-sequence mode and two line modes;
/// matrices give the modes of L C.
///
/// What happens at one end reaches the other end one travel time later, so
/// every mode needs a travel time of at least one time step; a shorter line
/// is a `pi_line`.
///
/// The terminal currents I(<name>.0.a) and I(<name>.1.a) (I(<name>.0.1) ...
/// for conductors written with `nodes`) flow into the line at the first and
/// the second end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BergeronLine {
    pub name: String,
    /// [from, to] of three phases: each a bus or three node names. Give
    /// `buses` or `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<[BusRef; 2]>,
    /// [from, to] of N conductors (format "0.14"): each a list of N node
    /// names, one per conductor; the matrices of `per_km` are N x N.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<[Vec<String>; 2]>,
    /// Must be > 0.
    pub length_km: f64,
    pub per_km: LineParameters,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl BergeronLine {
    /// The modes of the line; `None` when its parameters are not valid.
    pub fn modes(&self) -> Option<LineModes> {
        line_modes(&self.per_km, self.length_km)
    }

    /// The ends of the line as written.
    pub fn ends(&self) -> Ends<'_> {
        Ends {
            buses: self.buses.as_ref(),
            nodes: self.nodes.as_ref(),
        }
    }

    /// What the modes are called in messages.
    fn mode_names(&self, n: usize) -> Vec<String> {
        match self.per_km {
            LineParameters::Sequence { .. } => ["zero-sequence mode", "line modes", "line modes"]
                .map(str::to_string)
                .to_vec(),
            LineParameters::Matrix { .. } => (1..=n).map(|k| format!("mode {k}")).collect(),
        }
    }

    /// The modes to name in a message: the two line modes of sequence values
    /// are one.
    fn distinct_modes(&self, n: usize) -> Vec<usize> {
        match self.per_km {
            LineParameters::Sequence { .. } => vec![0, 1],
            LineParameters::Matrix { .. } => (0..n).collect(),
        }
    }
}

impl ComponentSpec for BergeronLine {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[".0", ".1"]))
    }
    fn voltage_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "bergeron_line"
    }
    fn since(&self) -> FormatVersion {
        self.ends().format_version().unwrap_or(FormatVersion::V0_5)
    }
    fn node_names(&self) -> Vec<String> {
        self.ends().node_lists().concat()
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        self.ends().terminals()
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        self.ends().check(&self.name, p, d);
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        let before = d.len();
        if !positive(self.length_km) {
            range_error(
                d,
                p,
                name,
                "length_km",
                self.length_km,
                "Length must be > 0 km.",
            );
        }
        let n = self.ends().count();
        if n == 0 {
            return;
        }
        check_line_parameters(&self.per_km, &format!("{p}.per_km"), name, n, d);
        if d.len() > before {
            return;
        }
        let Some(modes) = self.modes() else {
            return;
        };
        let coupling = modes.resistance_coupling;
        if coupling > COUPLING_WARNING {
            let message = format!(
                "the resistance matrix of \"{name}\" couples the modes of its inductance and \
                 capacitance matrices: the largest mutual resistance between two modes is \
                 {coupling:.3} of their own resistances (geometric mean)"
            );
            if coupling > COUPLING_LIMIT {
                d.push(Diagnostic::error(
                    "E231",
                    format!("{p}.per_km.resistance_ohm_per_km"),
                    message,
                    if n == 3 {
                        format!(
                            "A bergeron_line lets every mode travel on its own and would drop \
                             this coupling; it accepts up to {COUPLING_LIMIT}. Give the line by \
                             its positive- and zero-sequence values ({{\"type\": \"sequence\", \
                             ...}}, a transposed line), or use a pi_line, which keeps the full \
                             matrices."
                        )
                    } else {
                        format!(
                            "A bergeron_line lets every mode travel on its own and would drop \
                             this coupling; it accepts up to {COUPLING_LIMIT}. Use a pi_line, \
                             which keeps the full matrices."
                        )
                    },
                ));
                return;
            }
            d.push(Diagnostic::warning(
                "W231",
                format!("{p}.per_km.resistance_ohm_per_km"),
                message,
                "The bergeron_line drops this coupling: the damping of the waves is off by about \
                 that fraction. Give the line by its positive- and zero-sequence values, or use \
                 a pi_line, if that matters.",
            ));
        }
        let names = self.mode_names(n);
        let lossy: Vec<String> = self
            .distinct_modes(n)
            .iter()
            .filter(|&&k| modes.modes[k].resistance_ohm > modes.modes[k].surge_impedance_ohm)
            .map(|&k| {
                format!(
                    "{} ({:.4e} ohm against {:.4e} ohm)",
                    names[k], modes.modes[k].resistance_ohm, modes.modes[k].surge_impedance_ohm
                )
            })
            .collect();
        if !lossy.is_empty() {
            d.push(Diagnostic::warning(
                "W230",
                format!("{p}.length_km"),
                format!(
                    "the series resistance of \"{name}\" over its length is above the \
                     characteristic impedance: {}",
                    lossy.join(", ")
                ),
                "The bergeron_line lumps the resistance at the ends and in the middle, which is \
                 accurate to about (R/Zc)^2/8. Split the line into several bergeron_line \
                 components in series (the error falls with their number), or use a pi_line \
                 with sections.",
            ));
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        // Parameters that are wrong are reported on their own.
        let own = format!("{p}.");
        if d.iter().any(|e| e.path.starts_with(&own)) {
            return;
        }
        let Some(modes) = self.modes() else {
            return;
        };
        let h = sim.time_step_s;
        let n = modes.modes.len();
        let names = self.mode_names(n);
        let short: Vec<String> = self
            .distinct_modes(n)
            .iter()
            .filter(|&&k| modes.modes[k].travel_time_s < h * (1.0 - TRAVEL_TIME_TOLERANCE))
            .map(|&k| format!("{} {:e} s", names[k], modes.modes[k].travel_time_s))
            .collect();
        if short.is_empty() {
            let travel: Vec<(String, f64)> = self
                .distinct_modes(n)
                .iter()
                .map(|&k| (names[k].clone(), modes.modes[k].travel_time_s))
                .collect();
            d.extend(short_travel_time_warning(
                &self.name,
                "bergeron_line",
                format!("{p}.length_km"),
                &travel,
                h,
            ));
            return;
        }
        let shortest = modes
            .modes
            .iter()
            .fold(f64::INFINITY, |a, m| a.min(m.travel_time_s));
        d.push(Diagnostic::error(
            "E230",
            format!("{p}.length_km"),
            format!(
                "\"{}\" is too short for time_step_s = {h:e} s: travel time of the {}",
                self.name,
                short.join(", of the ")
            ),
            format!(
                "A bergeron_line needs a travel time of at least one time step in every mode. \
                 Model this line as a pi_line (same ends, length_km and per_km), or set \
                 time_step_s to {shortest:e} or less."
            ),
        ));
    }
    fn connections(&self) -> Vec<(String, String)> {
        // In the equations of a time step every end is a conductance matrix
        // to gnd (the characteristic impedances) and a current source; the
        // two ends are not connected to each other. With phasors the line
        // has an admittance to gnd at every frequency above 0 as well.
        self.node_names()
            .into_iter()
            .map(|n| (n, GROUND.to_string()))
            .collect()
    }
    fn grounds_implicitly(&self) -> bool {
        true
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "bergeron_line",
            category: "circuit",
            summary: "Line of three phases (buses) or N conductors (nodes, format 0.14) with distributed constant parameters (travelling waves, Bergeron's method): one mode per conductor, each a lossless line with Zc = sqrt(L/C) and travel time length*sqrt(L*C), its resistance lumped as R/4 at each end and R/2 in the middle. Every mode needs a travel time of at least one time step (E230); a shorter line is a pi_line. A travel time that is not a whole number of time steps is read at the same place of the step by the cubic through four stored steps (a straight line between two below two steps, W235), which spreads steep fronts over about three steps.",
            sign_convention: "Terminal currents I(<name>.0.a) etc. flow from the bus into the line at buses[0], I(<name>.1.a) etc. at buses[1]; with nodes, I(<name>.0.1) ... I(<name>.0.N) at nodes[0] and I(<name>.1.k) at nodes[1]. Branch voltages U(<name>.a) are V(buses[0].p) - V(buses[1].p), U(<name>.k) V(nodes[0][k-1]) - V(nodes[1][k-1]).",
            parameters: vec![
                catalog::name(),
                p("buses", "", false, "[from, to] of three phases; each a bus or three node names. See bus. Give buses or nodes."),
                p("nodes", "", false, "[[from nodes], [to nodes]] of N conductors (format 0.14): one node per conductor at each end, 1 to 12 conductors; the per_km matrices are N x N in this order. Give buses or nodes."),
                p("length_km", "km", true, "Length, > 0."),
                p("per_km", "ohm/km, H/km, F/km", true, "As for pi_line: {\"type\":\"sequence\",\"r1_ohm_per_km\",\"l1_h_per_km\",\"c1_f_per_km\",\"r0_ohm_per_km\",\"l0_h_per_km\",\"c0_f_per_km\"} (three phases: zero-sequence mode and two line modes by the Clarke transformation) | {\"type\":\"matrix\",\"resistance_ohm_per_km\":[[3x3 or NxN]],\"inductance_h_per_km\":[[...]],\"capacitance_f_per_km\":[[...]]} (modes of L*C; the resistance matrix must be nearly diagonal in them, E231)."),
            ],
            example: json!({"type": "bergeron_line", "name": "LINE1", "buses": ["b1", "b2"], "length_km": 100.0,
                "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.0009, "c1_f_per_km": 1.27e-8, "r0_ohm_per_km": 0.2, "l0_h_per_km": 0.003, "c0_f_per_km": 7.0e-9}}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::PhaseMatrix;
    use crate::{load_str, Severity};

    fn balanced(x1: f64, x0: f64) -> SquareMatrix {
        square(&sequence_matrix(x1, x0))
    }

    fn sequence() -> LineParameters {
        LineParameters::Sequence {
            r1_ohm_per_km: 0.03,
            l1_h_per_km: 0.9e-3,
            c1_f_per_km: 12.7e-9,
            r0_ohm_per_km: 0.2,
            l0_h_per_km: 3e-3,
            c0_f_per_km: 7e-9,
        }
    }

    /// W^T diag(d) W.
    fn in_phases(w: &[Vec<f64>], d: &[f64]) -> SquareMatrix {
        let n = w.len();
        let mut m = zeros(n);
        for i in 0..n {
            for j in 0..n {
                m[i][j] = (0..n).map(|k| w[k][i] * d[k] * w[k][j]).sum();
            }
        }
        m
    }

    #[test]
    fn balanced_matrices_have_the_modes_of_the_clarke_transformation() {
        // The same line written both ways. The modes of the matrices are any
        // basis of the line-mode plane, so the transformations may differ,
        // but the values of the modes and everything in phase quantities
        // (W^T diag W) agree to rounding.
        let by_sequence = line_modes(&sequence(), 80.0).unwrap();
        let by_matrix = line_modes(
            &LineParameters::Matrix {
                resistance_ohm_per_km: balanced(0.03, 0.2),
                inductance_h_per_km: balanced(0.9e-3, 3e-3),
                capacitance_f_per_km: balanced(12.7e-9, 7e-9),
            },
            80.0,
        )
        .unwrap();
        assert!(by_matrix.resistance_coupling < 1e-12);
        for (a, b) in by_sequence.modes.iter().zip(&by_matrix.modes) {
            let close = |x: f64, y: f64| (x - y).abs() < 1e-12 * y.abs();
            assert!(
                close(a.surge_impedance_ohm, b.surge_impedance_ohm),
                "{a:?} {b:?}"
            );
            assert!(close(a.travel_time_s, b.travel_time_s), "{a:?} {b:?}");
            assert!(close(a.resistance_ohm, b.resistance_ohm), "{a:?} {b:?}");
        }
        // The zero-sequence mode is the slowest and comes first in both.
        for v in &by_matrix.transform[0] {
            assert!((v.abs() - 1.0 / 3.0_f64.sqrt()).abs() < 1e-12);
        }
        let z = |m: &LineModes| -> Vec<f64> {
            m.modes
                .iter()
                .map(|k| 1.0 / k.surge_impedance_ohm)
                .collect()
        };
        let (ga, gb) = (
            in_phases(&by_sequence.transform, &z(&by_sequence)),
            in_phases(&by_matrix.transform, &z(&by_matrix)),
        );
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (ga[i][j] - gb[i][j]).abs() < 1e-12 * ga[0][0],
                    "{ga:?} {gb:?}"
                );
            }
        }
    }

    /// An untransposed line: flat formation, the outer phases alike.
    fn untransposed(r: PhaseMatrix) -> LineParameters {
        LineParameters::Matrix {
            resistance_ohm_per_km: square(&r),
            inductance_h_per_km: square(&[
                [1.6e-3, 0.6e-3, 0.4e-3],
                [0.6e-3, 1.6e-3, 0.6e-3],
                [0.4e-3, 0.6e-3, 1.6e-3],
            ]),
            capacitance_f_per_km: square(&[
                [10.0e-9, -2.0e-9, -0.8e-9],
                [-2.0e-9, 10.5e-9, -2.0e-9],
                [-0.8e-9, -2.0e-9, 10.0e-9],
            ]),
        }
    }

    #[test]
    fn the_modes_of_an_untransposed_line_diagonalize_its_matrices() {
        let per_km = untransposed([[0.0; 3]; 3]);
        let m = line_modes(&per_km, 1.0).unwrap();
        let (_, l, c) = per_km.matrices();
        let w = m.transform;
        // W L W^T and W^-T C W^-1 are diagonal, with Zc^2 = L/C and
        // tau^2 = L C on the diagonal: check L = W^-1 diag(L_k) W^-T through
        // W L W^T, and C through its inverse relation C = W^T diag(C_k) W.
        let wl = mat_mul(&mat_mul(&w, &l), &transposed(&w));
        let c_modes: Vec<f64> = m
            .modes
            .iter()
            .map(|k| k.travel_time_s / k.surge_impedance_ohm)
            .collect();
        let c_back = in_phases(&w, &c_modes);
        for i in 0..3 {
            let l_mode = m.modes[i].travel_time_s * m.modes[i].surge_impedance_ohm;
            for j in 0..3 {
                let expected = if i == j { l_mode } else { 0.0 };
                assert!((wl[i][j] - expected).abs() < 1e-12 * l[0][0], "{wl:?}");
                assert!(
                    (c_back[i][j] - c[i][j]).abs() < 1e-12 * c[0][0],
                    "{c_back:?}"
                );
            }
        }
        // Three different velocities, the slowest first.
        assert!(m.modes[0].travel_time_s > m.modes[1].travel_time_s);
        assert!(m.modes[1].travel_time_s > m.modes[2].travel_time_s);
        assert_eq!(m.resistance_coupling, 0.0);
    }

    fn model(line: &str, h: f64) -> String {
        format!(
            r#"{{"format": "openkeito-model", "version": "0.5",
            "simulation": {{"time_step_s": {h:e}, "end_time_s": 1e-2}},
            "components": [
              {{"type": "three_phase_source", "name": "G", "bus": "b1", "line_voltage_rms_v": 66e3, "frequency_hz": 50.0}},
              {line}
            ]}}"#
        )
    }

    const LINE: &str = r#"{"type": "bergeron_line", "name": "L1", "buses": ["b1", "b2"], "length_km": 10.0,
        "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                   "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}"#;

    #[test]
    fn a_line_with_an_open_end_is_a_valid_model() {
        // Every node of the line reaches gnd through the line itself.
        let loaded = load_str(&model(LINE, 10e-6)).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    #[test]
    fn a_travel_time_below_the_time_step_is_e230() {
        // 10 km: 33.8 us in the line modes, 45.8 us in the zero sequence.
        let d = load_str(&model(LINE, 40e-6)).unwrap_err();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "E230");
        assert_eq!(d[0].path, "components[1].length_km");
        assert!(d[0].message.contains("line modes 3.38"), "{}", d[0].message);
        assert!(!d[0].message.contains("zero"), "{}", d[0].message);
        assert!(d[0].hint.contains("pi_line"), "{}", d[0].hint);
        assert!(d[0].hint.contains("time_step_s to 3.38"), "{}", d[0].hint);
        let d = load_str(&model(LINE, 50e-6)).unwrap_err();
        assert!(
            d[0].message.contains("zero-sequence mode 4.58"),
            "{}",
            d[0].message
        );
    }

    #[test]
    fn a_travel_time_of_one_step_to_rounding_is_accepted() {
        // Zc = 400 ohm and 4 us/km in every mode: 2.5 km is one step of
        // 10 us, whatever the rounding of the square root.
        let line = r#"{"type": "bergeron_line", "name": "L1", "buses": ["b1", "b2"], "length_km": 2.5,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.0, "l1_h_per_km": 1.6e-3, "c1_f_per_km": 1e-8,
                       "r0_ohm_per_km": 0.0, "l0_h_per_km": 1.6e-3, "c0_f_per_km": 1e-8}}"#;
        assert!(load_str(&model(line, 10e-6)).is_ok());
    }

    #[test]
    fn a_travel_time_below_two_steps_is_w235() {
        // 10 km: 33.8 us in the line modes, 45.8 us in the zero sequence.
        // At 20 us the line modes are 1.69 steps, the zero sequence 2.29.
        let d = load_str(&model(LINE, 20e-6)).unwrap();
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        let w = &d.warnings[0];
        assert_eq!(
            (w.code, w.path.as_str()),
            ("W235", "components[1].length_km")
        );
        assert!(w.message.contains("line modes 3.38"), "{}", w.message);
        assert!(!w.message.contains("zero"), "{}", w.message);
        assert!(w.hint.contains("time_step_s to 1.69"), "{}", w.hint);
        // Two steps and more: no warning.
        assert!(load_str(&model(LINE, 16e-6)).unwrap().warnings.is_empty());
        // One whole step is read exactly: no warning either (Zc = 400 ohm and
        // 4 us/km in every mode, 2.5 km).
        let line = r#"{"type": "bergeron_line", "name": "L1", "buses": ["b1", "b2"], "length_km": 2.5,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.0, "l1_h_per_km": 1.6e-3, "c1_f_per_km": 1e-8,
                       "r0_ohm_per_km": 0.0, "l0_h_per_km": 1.6e-3, "c0_f_per_km": 1e-8}}"#;
        assert!(load_str(&model(line, 10e-6)).unwrap().warnings.is_empty());
    }

    #[test]
    fn a_resistance_that_couples_the_modes_is_w231_or_e231() {
        let line = |r: PhaseMatrix| {
            serde_json::json!({"type": "bergeron_line", "name": "L1", "buses": ["b1", "b2"],
                "length_km": 30.0, "per_km": untransposed(r)})
            .to_string()
        };
        // Equal conductors and an earth return common to all phases: the
        // earth return couples the ground mode a little with a line mode.
        let d = load_str(&model(&line(sequence_matrix(0.05, 0.2)), 10e-6)).unwrap();
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert_eq!(d.warnings[0].code, "W231");
        // Very different conductors: the modes of L C are far from those of R.
        let unequal = [[0.02, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 0.02]];
        let d = load_str(&model(&line(unequal), 10e-6)).unwrap_err();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "E231");
        assert_eq!(d[0].severity, Severity::Error);
        assert!(d[0].hint.contains("sequence"), "{}", d[0].hint);
        assert!(d[0].hint.contains("pi_line"), "{}", d[0].hint);
    }

    #[test]
    fn a_resistance_above_the_characteristic_impedance_is_w230() {
        // Z1 = 266 ohm; 3 ohm/km over 100 km is 300 ohm.
        let line = LINE
            .replace("\"length_km\": 10.0", "\"length_km\": 100.0")
            .replace("\"r1_ohm_per_km\": 0.03", "\"r1_ohm_per_km\": 3.0");
        let d = load_str(&model(&line, 10e-6)).unwrap();
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert_eq!(d.warnings[0].code, "W230");
        assert!(d.warnings[0].message.contains("line modes"));
        assert!(!d.warnings[0].message.contains("zero"));
    }

    #[test]
    fn wrong_parameters_are_reported_once_and_unknown_fields_are_errors() {
        let line = LINE.replace("\"l0_h_per_km\": 3e-3", "\"l0_h_per_km\": 0.0");
        let d = load_str(&model(&line, 10e-6)).unwrap_err();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "E130");
        let line = LINE.replace(
            "\"length_km\": 10.0",
            "\"length_km\": 10.0, \"sections\": 2",
        );
        let d = load_str(&model(&line, 10e-6)).unwrap_err();
        assert!(d[0].message.contains("sections"), "{d:?}");
        // The format version that has the line.
        let d = load_str(&model(LINE, 10e-6).replace("\"0.5\"", "\"0.4\"")).unwrap_err();
        assert_eq!(d[0].code, "E102");
        assert!(d[0].hint.contains("bergeron_line"), "{}", d[0].hint);
    }
}
