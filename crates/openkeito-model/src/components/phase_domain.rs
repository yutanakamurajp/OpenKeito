//! The frequency-dependent line in the phase domain (`phase_domain_line`,
//! format "0.18"): travelling waves in the quantities of the conductors,
//! without a transformation to modes, with the characteristic admittance
//! and the propagation function as matrices of rational functions of s with
//! common poles, fitted beforehand [Morched, Gustavsen and Tartibi 1999;
//! Gustavsen and Nordstrom 2008].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::conductors::Ends;
use super::frequency_dependent::PoleValue;
use super::three_phase::{BusRef, SquareMatrix};
use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{self, p, ComponentInfo};
use crate::check::{positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::model::{Method, Simulation, GROUND};

use super::lines::{short_travel_time_warning, TRAVEL_TIME_TOLERANCE};
use crate::version::FormatVersion;

/// The format version that added the component.
const SINCE: FormatVersion = FormatVersion::V0_18;

/// The largest recorded error of the characteristic admittance (relative)
/// and of the propagation function (absolute) without a warning (W236).
pub const PHASE_DOMAIN_FIT_TOLERANCE: f64 = 1e-3;
/// The largest recorded error of the two-port at dc and at the fundamental
/// (relative, in the 2-norm) without a warning (W236).
pub const TWO_PORT_TOLERANCE: f64 = 3e-3;
/// The largest recorded passivity correction, as a part of the norm of the
/// characteristic admittance at infinite frequency, without a warning (W236).
pub const CORRECTION_TOLERANCE: f64 = 1e-5;
/// The largest recorded departure of the trapped charge from the leakage
/// (between 0.1 s and 1 s after the line is opened) without a warning (W236).
pub const TRAPPED_CHARGE_TOLERANCE: f64 = 1e-2;
/// The largest |residue| / |pole| of the propagation function without a
/// warning (W239).
pub const RESIDUE_OVER_POLE_LIMIT: f64 = 10.0;
/// A Hermitian part of a half of the two-port with an eigenvalue below
/// minus this times the largest diagonal entry of the characteristic
/// admittance at infinite frequency is not passive (W237).
pub const PASSIVITY_TOLERANCE: f64 = 1e-9;

/// The residues of one pole: an N x N matrix whose entries are numbers
/// for a real pole and [re, im] for a pair.
pub type ResidueMatrix = Vec<Vec<PoleValue>>;

/// A matrix of rational functions of s with common poles: constant_s +
/// sum residue / (s - pole) (and the conjugate of a pair), in S.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdmittanceMatrix {
    /// The value at infinite frequency, N x N, symmetric, in S. Required for
    /// the characteristic admittance; 0 when omitted in the correction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constant_s: SquareMatrix,
    /// Poles in 1/s, in the left half plane.
    #[serde(default)]
    pub poles_per_s: Vec<PoleValue>,
    /// One symmetric N x N matrix per pole, in S/s.
    #[serde(default)]
    pub residues_s_per_s: Vec<ResidueMatrix>,
}

/// One group of the propagation function: the delay tau and the matrix of
/// rational functions P(s) = constant + sum residue / (s - pole) that goes
/// with it, applied to the current wave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PropagationGroup {
    /// The delay in seconds; at least one time step (E230).
    pub travel_time_s: f64,
    /// The value at infinite frequency, N x N (0 when omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant: Option<SquareMatrix>,
    /// Poles in 1/s, in the left half plane.
    #[serde(default)]
    pub poles_per_s: Vec<PoleValue>,
    /// One N x N matrix per pole, in 1/s.
    #[serde(default)]
    pub residues_per_s: Vec<ResidueMatrix>,
}

/// How the line was fitted: written by the fitting program, not used by the
/// solver. Copied to the summary; values outside the rule of the fit give
/// W236.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhaseDomainFit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_range_hz: Option<[f64; 2]>,
    /// The largest error of Yc over the band, relative to the diagonal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characteristic_admittance_error: Option<f64>,
    /// The largest absolute error of H over the band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub propagation_error: Option<f64>,
    /// The largest relative error (2-norm) of the open and the shorted
    /// two-port at dc and at the fundamental.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub two_port_error: Option<f64>,
    /// The largest |residue| / |pole| of the propagation function.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest_residue_over_pole: Option<f64>,
    /// T of the shunt conductance G = C/T added for dc, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leakage_time_constant_s: Option<f64>,
    /// The least eigenvalue of the Hermitian parts of the two-port before
    /// the passivity correction, in S.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub least_eigenvalue_before_s: Option<f64>,
    /// The same after it, in S.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub least_eigenvalue_after_s: Option<f64>,
    /// The norm of the correction over that of Yc at infinite frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction_over_characteristic_admittance: Option<f64>,
    /// The largest departure, over all directions of the charge, of what is
    /// left of a trapped charge 1 s after opening from what is left 0.1 s
    /// after it and the leakage alone takes (a fraction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trapped_charge_departure: Option<f64>,
}

/// Line of three phases or N conductors whose parameters depend on the
/// frequency, in the phase domain (format "0.18"). With currents into the
/// line, at end k whose other end is m:
///
/// ```text
/// i_k(t) = (yc * v_k)(t) + (yp * v_k)(t) - sum_g g_m,g(t - tau_g)
/// f_m    = (yc * v_m) + (i_m - yp * v_m)     the current wave that enters at m
/// g_m,g  = p_g * f_m
/// ```
///
/// Yc(s) and the passivity correction Yp(s) (a shunt admittance at each end,
/// not part of the wave) are symmetric matrices of rational functions with
/// common poles; H(s) = sum_g P_g(s) exp(-s tau_g) acts on the current
/// waves. The terminal currents are named as those of a `bergeron_line`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhaseDomainLine {
    pub name: String,
    /// [from, to] of three phases: each a bus or three node names. Give
    /// `buses` or `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<[BusRef; 2]>,
    /// [from, to] of N conductors: each a list of N node names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<[Vec<String>; 2]>,
    pub characteristic_admittance: AdmittanceMatrix,
    /// The groups of the propagation function, at least one.
    pub propagation: Vec<PropagationGroup>,
    /// The shunt admittance added at each end to make the line passive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passivity_correction: Option<AdmittanceMatrix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<PhaseDomainFit>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

// ------------------------------------------------- complex numbers, matrices

/// A complex number, for the checks of the frequency response.
#[derive(Debug, Clone, Copy, PartialEq)]
struct C {
    re: f64,
    im: f64,
}

const ZERO: C = C { re: 0.0, im: 0.0 };
const ONE: C = C { re: 1.0, im: 0.0 };

impl C {
    fn new(re: f64, im: f64) -> C {
        C { re, im }
    }
    fn conj(self) -> C {
        C::new(self.re, -self.im)
    }
    fn norm(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn exp(self) -> C {
        let m = self.re.exp();
        C::new(m * self.im.cos(), m * self.im.sin())
    }
}

impl std::ops::Add for C {
    type Output = C;
    fn add(self, o: C) -> C {
        C::new(self.re + o.re, self.im + o.im)
    }
}
impl std::ops::Sub for C {
    type Output = C;
    fn sub(self, o: C) -> C {
        C::new(self.re - o.re, self.im - o.im)
    }
}
impl std::ops::Mul for C {
    type Output = C;
    fn mul(self, o: C) -> C {
        C::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}
impl std::ops::Div for C {
    type Output = C;
    fn div(self, o: C) -> C {
        let d = o.re * o.re + o.im * o.im;
        C::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
}

/// A complex N x N matrix, row by row.
type CMat = Vec<Vec<C>>;

fn cmat_zero(n: usize) -> CMat {
    vec![vec![ZERO; n]; n]
}

fn cmat_identity(n: usize) -> CMat {
    let mut m = cmat_zero(n);
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = ONE;
    }
    m
}

fn cmat_mul(a: &CMat, b: &CMat) -> CMat {
    let n = a.len();
    let mut m = cmat_zero(n);
    for i in 0..n {
        for k in 0..n {
            let x = a[i][k];
            for j in 0..n {
                m[i][j] = m[i][j] + x * b[k][j];
            }
        }
    }
    m
}

fn cmat_add(a: &CMat, b: &CMat, sign: f64) -> CMat {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            x.iter()
                .zip(y)
                .map(|(p, q)| C::new(p.re + sign * q.re, p.im + sign * q.im))
                .collect()
        })
        .collect()
}

/// a^-1 b by elimination with partial pivoting; `None` when a is singular
/// to rounding.
fn cmat_solve(a: &CMat, b: &CMat) -> Option<CMat> {
    let n = a.len();
    let (mut a, mut b) = (a.clone(), b.clone());
    let scale = a
        .iter()
        .flatten()
        .fold(0.0_f64, |s, x| s.max(x.norm()))
        .max(f64::MIN_POSITIVE);
    for col in 0..n {
        let pivot = (col..n).max_by(|&i, &j| a[i][col].norm().total_cmp(&a[j][col].norm()))?;
        if a[pivot][col].norm() <= 1e-13 * scale {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for i in col + 1..n {
            let f = a[i][col] / a[col][col];
            for j in col..n {
                a[i][j] = a[i][j] - f * a[col][j];
            }
            for j in 0..n {
                b[i][j] = b[i][j] - f * b[col][j];
            }
        }
    }
    for col in (0..n).rev() {
        for j in 0..n {
            let mut v = b[col][j];
            for k in col + 1..n {
                v = v - a[col][k] * b[k][j];
            }
            b[col][j] = v / a[col][col];
        }
    }
    Some(b)
}

/// The least eigenvalue of the Hermitian part (m + m^H)/2 when it is below
/// `-tolerance`; `None` when the matrix plus `tolerance` I is positive
/// definite (a Cholesky factorization, which most points pass).
fn hermitian_below(m: &CMat, tolerance: f64) -> Option<f64> {
    let n = m.len();
    let h: CMat = (0..n)
        .map(|i| {
            (0..n)
                .map(|j| {
                    let (a, b) = (m[i][j], m[j][i].conj());
                    C::new(0.5 * (a.re + b.re), 0.5 * (a.im + b.im))
                })
                .collect()
        })
        .collect();
    // Cholesky of h + tolerance I.
    let mut l = cmat_zero(n);
    let mut positive = true;
    'outer: for j in 0..n {
        let d = h[j][j].re + tolerance - l[j][..j].iter().map(|x| x.norm().powi(2)).sum::<f64>();
        // Not positive, or not a number.
        if d.is_nan() || d <= 0.0 {
            positive = false;
            break 'outer;
        }
        let d = d.sqrt();
        l[j][j] = C::new(d, 0.0);
        for i in j + 1..n {
            let mut v = h[i][j];
            for k in 0..j {
                v = v - l[i][k] * l[j][k].conj();
            }
            l[i][j] = C::new(v.re / d, v.im / d);
        }
    }
    if positive {
        return None;
    }
    // The real symmetric matrix [[Re, -Im], [Im, Re]] has the eigenvalues
    // of h, each twice.
    let mut r = vec![vec![0.0; 2 * n]; 2 * n];
    for i in 0..n {
        for j in 0..n {
            r[i][j] = h[i][j].re;
            r[i + n][j + n] = h[i][j].re;
            r[i][j + n] = -h[i][j].im;
            r[i + n][j] = h[i][j].im;
        }
    }
    let (values, _) = crate::matrix::jacobi(&r);
    Some(values.into_iter().fold(f64::INFINITY, f64::min))
}

/// constant + sum residue/(s - pole) (and the conjugate of a pair) at s.
fn matrix_at(
    constant: Option<&SquareMatrix>,
    poles: &[PoleValue],
    residues: &[ResidueMatrix],
    n: usize,
    s: C,
) -> CMat {
    let mut m = cmat_zero(n);
    if let Some(c) = constant {
        for i in 0..n {
            for j in 0..n {
                m[i][j] = C::new(c[i][j], 0.0);
            }
        }
    }
    for (p, r) in poles.iter().zip(residues) {
        let (pr, pi) = p.parts();
        let q = C::new(pr, pi);
        let (a, b) = (ONE / (s - q), ONE / (s - q.conj()));
        for i in 0..n {
            for j in 0..n {
                let (rr, ri) = r[i][j].parts();
                let x = C::new(rr, ri);
                m[i][j] = m[i][j] + x * a;
                if p.is_pair() {
                    m[i][j] = m[i][j] + x.conj() * b;
                }
            }
        }
    }
    m
}

/// constant + sum residue/(alpha - pole), real, at the real s = alpha.
fn matrix_at_real(
    constant: &SquareMatrix,
    poles: &[PoleValue],
    residues: &[ResidueMatrix],
    n: usize,
    alpha: f64,
) -> SquareMatrix {
    let m = matrix_at(Some(constant), poles, residues, n, C::new(alpha, 0.0));
    m.into_iter()
        .map(|row| row.into_iter().map(|x| x.re).collect())
        .collect()
}

impl AdmittanceMatrix {
    fn at(&self, n: usize, s: C) -> CMat {
        let c = (!self.constant_s.is_empty()).then_some(&self.constant_s);
        matrix_at(c, &self.poles_per_s, &self.residues_s_per_s, n, s)
    }

    fn at_real(&self, n: usize, alpha: f64) -> SquareMatrix {
        let zero = crate::matrix::zeros(n);
        let c = if self.constant_s.is_empty() {
            &zero
        } else {
            &self.constant_s
        };
        matrix_at_real(c, &self.poles_per_s, &self.residues_s_per_s, n, alpha)
    }
}

impl PhaseDomainLine {
    /// The ends of the line as written.
    pub fn ends(&self) -> Ends<'_> {
        Ends {
            buses: self.buses.as_ref(),
            nodes: self.nodes.as_ref(),
        }
    }

    /// H(s) = sum_g P_g(s) exp(-s tau_g).
    fn propagation_at(&self, n: usize, s: C) -> CMat {
        let mut h = cmat_zero(n);
        for g in &self.propagation {
            let p = matrix_at(g.constant.as_ref(), &g.poles_per_s, &g.residues_per_s, n, s);
            let delay = C::new(-s.re * g.travel_time_s, -s.im * g.travel_time_s).exp();
            for i in 0..n {
                for j in 0..n {
                    h[i][j] = h[i][j] + p[i][j] * delay;
                }
            }
        }
        h
    }

    /// The halves of the two-port at s: the admittance of the line seen
    /// from one end with both ends at the same voltages (open: (I + H)^-1
    /// (I - H) Yc) and with opposite ones (shorted: (I - H)^-1 (I + H) Yc),
    /// each with the correction; `None` at a resonance of a line without
    /// losses.
    fn halves(&self, n: usize, s: C) -> Option<[CMat; 2]> {
        let yc = self.characteristic_admittance.at(n, s);
        let h = self.propagation_at(n, s);
        let i = cmat_identity(n);
        let (plus, minus) = (cmat_add(&i, &h, 1.0), cmat_add(&i, &h, -1.0));
        let open = cmat_solve(&plus, &cmat_mul(&minus, &yc))?;
        let shorted = cmat_solve(&minus, &cmat_mul(&plus, &yc))?;
        Some(match &self.passivity_correction {
            Some(c) => {
                let yp = c.at(n, s);
                [cmat_add(&open, &yp, 1.0), cmat_add(&shorted, &yp, 1.0)]
            }
            None => [open, shorted],
        })
    }

    /// The angular frequencies of the check of passivity: 0, 20 per decade
    /// from 1e-2 times the slowest to 1e2 times the fastest pole (and the
    /// band of the fit), and 16 points across each of the first 20
    /// resonances of the longest delay.
    fn check_frequencies(&self) -> Vec<f64> {
        let mut lo = f64::INFINITY;
        let mut hi = 0.0_f64;
        let mut poles: Vec<&PoleValue> =
            self.characteristic_admittance.poles_per_s.iter().collect();
        for g in &self.propagation {
            poles.extend(&g.poles_per_s);
        }
        if let Some(c) = &self.passivity_correction {
            poles.extend(&c.poles_per_s);
        }
        for p in poles {
            let (re, im) = p.parts();
            let r = re.hypot(im);
            lo = lo.min(r);
            hi = hi.max(r);
        }
        if let Some([f0, f1]) = self.fit.as_ref().and_then(|f| f.frequency_range_hz) {
            if f0 > 0.0 {
                lo = lo.min(2.0 * std::f64::consts::PI * f0);
            }
            hi = hi.max(2.0 * std::f64::consts::PI * f1);
        }
        let mut omegas = vec![0.0];
        if lo.is_finite() && hi > 0.0 && lo > 0.0 {
            let (a, b) = ((lo * 1e-2).log10(), (hi * 1e2).log10());
            let count = ((b - a) * 20.0).ceil().max(1.0) as usize;
            omegas.extend((0..=count).map(|k| 10f64.powf(a + (b - a) * k as f64 / count as f64)));
        }
        let tau = self
            .propagation
            .iter()
            .fold(0.0_f64, |t, g| t.max(g.travel_time_s));
        if tau > 0.0 {
            // H^2 turns once every pi / tau: the resonances of the line.
            let spacing = std::f64::consts::PI / tau;
            for k in 0..20 {
                for j in 0..16 {
                    omegas.push(spacing * (k as f64 + (j as f64 + 0.5) / 16.0));
                }
            }
        }
        omegas
    }

    /// E234 for a matrix that is not N x N of finite numbers.
    fn check_matrix(
        &self,
        path: &str,
        m: &SquareMatrix,
        n: usize,
        symmetric: bool,
        d: &mut Vec<Diagnostic>,
    ) -> bool {
        let name = &self.name;
        if !crate::matrix::is_square(m, n) || m.iter().flatten().any(|v| !v.is_finite()) {
            d.push(Diagnostic::error(
                "E234",
                path.to_string(),
                format!("{path} of \"{name}\" is not an {n} x {n} matrix of finite numbers"),
                "Write the matrix as N rows of N numbers, one row and column per conductor, in \
                 the order of the conductors.",
            ));
            return false;
        }
        if symmetric
            && !is_symmetric(
                m.iter()
                    .map(|row| row.iter().map(|v| (*v, 0.0)).collect())
                    .collect(),
            )
        {
            d.push(Diagnostic::error(
                "E234",
                path.to_string(),
                format!("{path} of \"{name}\" is not symmetric"),
                "The characteristic admittance and the passivity correction of a line are \
                 symmetric matrices: fit their upper triangle and write it in both halves.",
            ));
            return false;
        }
        true
    }

    /// E234 for poles and residues that do not fit together, a pole outside
    /// the left half plane, or (with `symmetric`) residues that are not
    /// symmetric. `field` is the name of the residues in the model.
    #[allow(clippy::too_many_arguments)]
    fn check_poles(
        &self,
        path: &str,
        poles: &[PoleValue],
        residues: &[ResidueMatrix],
        field: &str,
        n: usize,
        symmetric: bool,
        d: &mut Vec<Diagnostic>,
    ) -> bool {
        let name = &self.name;
        if poles.len() != residues.len() {
            d.push(Diagnostic::error(
                "E234",
                format!("{path}.poles_per_s"),
                format!(
                    "\"{name}\" has {} poles and {} residue matrices at {path}",
                    poles.len(),
                    residues.len()
                ),
                "Give one N x N residue matrix per pole: its entries are numbers for a real pole \
                 and [re, im] for a pair.",
            ));
            return false;
        }
        for (k, (p, r)) in poles.iter().zip(residues).enumerate() {
            let (pr, pi) = p.parts();
            let stable = pr.is_finite() && pi.is_finite() && pr < 0.0 && (!p.is_pair() || pi > 0.0);
            if !stable {
                d.push(Diagnostic::error(
                    "E234",
                    format!("{path}.poles_per_s[{k}]"),
                    format!("pole {} of \"{name}\" at {path} is ({pr}, {pi})", k + 1),
                    "Every pole needs a negative real part (a stable function); a pair is \
                     written once as [re, im] with im > 0.",
                ));
                return false;
            }
            let shape = r.len() == n && r.iter().all(|row| row.len() == n);
            let kinds = shape
                && r.iter().flatten().all(|v| {
                    let (a, b) = v.parts();
                    v.is_pair() == p.is_pair() && a.is_finite() && b.is_finite()
                });
            if !kinds {
                d.push(Diagnostic::error(
                    "E234",
                    format!("{path}.{field}[{k}]"),
                    format!(
                        "the residues of pole {} of \"{name}\" at {path} are not an {n} x {n} \
                         matrix of {}",
                        k + 1,
                        if p.is_pair() {
                            "pairs [re, im]"
                        } else {
                            "numbers"
                        }
                    ),
                    "Write the residues of a pole as N rows of N entries: numbers for a real \
                     pole, [re, im] for a pair (the residues of the member with im > 0).",
                ));
                return false;
            }
            if symmetric
                && !is_symmetric(
                    r.iter()
                        .map(|row| row.iter().map(|v| v.parts()).collect())
                        .collect(),
                )
            {
                d.push(Diagnostic::error(
                    "E234",
                    format!("{path}.{field}[{k}]"),
                    format!(
                        "the residues of pole {} of \"{name}\" at {path} are not symmetric",
                        k + 1
                    ),
                    "The characteristic admittance and the passivity correction of a line are \
                     symmetric matrices: fit their upper triangle and write it in both halves.",
                ));
                return false;
            }
        }
        true
    }
}

/// True when the matrix of (re, im) is symmetric to rounding (1e-9 of its
/// largest entry).
fn is_symmetric(m: Vec<Vec<(f64, f64)>>) -> bool {
    let scale = m
        .iter()
        .flatten()
        .fold(0.0_f64, |s, (a, b)| s.max(a.hypot(*b)));
    let n = m.len();
    (0..n).all(|i| {
        (0..i).all(|j| {
            let (a, b) = (m[i][j], m[j][i]);
            (a.0 - b.0).hypot(a.1 - b.1) <= 1e-9 * scale
        })
    })
}

impl ComponentSpec for PhaseDomainLine {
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
        "phase_domain_line"
    }
    fn since(&self) -> FormatVersion {
        SINCE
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
        let n = self.ends().count();
        if n == 0 {
            return;
        }
        let before = d.len();
        let yc = &self.characteristic_admittance;
        let at = format!("{p}.characteristic_admittance");
        if yc.constant_s.is_empty() {
            d.push(Diagnostic::error(
                "E234",
                format!("{at}.constant_s"),
                format!("\"{name}\" has no characteristic admittance at infinite frequency"),
                "Give constant_s, the N x N value of Yc at infinite frequency in S (symmetric \
                 and positive definite).",
            ));
        } else {
            self.check_matrix(&format!("{at}.constant_s"), &yc.constant_s, n, true, d);
        }
        self.check_poles(
            &at,
            &yc.poles_per_s,
            &yc.residues_s_per_s,
            "residues_s_per_s",
            n,
            true,
            d,
        );
        if self.propagation.is_empty() {
            d.push(Diagnostic::error(
                "E234",
                format!("{p}.propagation"),
                format!("\"{name}\" has no group of the propagation function"),
                "Give at least one group {\"travel_time_s\", \"poles_per_s\", \"residues_per_s\"} \
                 (and \"constant\" for a line without losses).",
            ));
        }
        for (k, g) in self.propagation.iter().enumerate() {
            let at = format!("{p}.propagation[{k}]");
            if !positive(g.travel_time_s) {
                range_error(
                    d,
                    &at,
                    name,
                    "travel_time_s",
                    g.travel_time_s,
                    "The delay of a group must be > 0 s.",
                );
            }
            if let Some(c) = &g.constant {
                self.check_matrix(&format!("{at}.constant"), c, n, false, d);
            }
            self.check_poles(
                &at,
                &g.poles_per_s,
                &g.residues_per_s,
                "residues_per_s",
                n,
                false,
                d,
            );
        }
        if let Some(c) = &self.passivity_correction {
            let at = format!("{p}.passivity_correction");
            if !c.constant_s.is_empty() {
                self.check_matrix(&format!("{at}.constant_s"), &c.constant_s, n, true, d);
            }
            self.check_poles(
                &at,
                &c.poles_per_s,
                &c.residues_s_per_s,
                "residues_s_per_s",
                n,
                true,
                d,
            );
        }
        if d.len() > before {
            return;
        }
        // Passivity of the two-port of the fitted functions, at the check
        // frequencies (the resonances of the longest delay only up to the
        // 20th): the Hermitian parts of both halves.
        let scale = (0..n).fold(0.0_f64, |s, i| s.max(yc.constant_s[i][i].abs()));
        let tolerance = PASSIVITY_TOLERANCE * scale;
        let mut worst: Option<(f64, f64)> = None;
        for omega in self.check_frequencies() {
            let Some(halves) = self.halves(n, C::new(0.0, omega)) else {
                continue;
            };
            for m in &halves {
                if let Some(e) = hermitian_below(m, tolerance) {
                    if worst.is_none_or(|(w, _)| e < w) {
                        worst = Some((e, omega));
                    }
                }
            }
        }
        if let Some((e, omega)) = worst {
            d.push(Diagnostic::warning(
                "W237",
                p.to_string(),
                format!(
                    "the fitted functions of \"{name}\" are not passive: the two-port has the \
                     eigenvalue {e:.3e} S at {:.4e} Hz",
                    omega / (2.0 * std::f64::consts::PI)
                ),
                "A line that is not passive can make a run grow without bound. Fit the line \
                 again with the passivity correction (openkeito.line_constants).",
            ));
        }
        let largest = self
            .propagation
            .iter()
            .flat_map(|g| g.poles_per_s.iter().zip(&g.residues_per_s))
            .map(|(p, r)| {
                let (pr, pi) = p.parts();
                let q = pr.hypot(pi);
                r.iter().flatten().fold(0.0_f64, |m, v| {
                    let (a, b) = v.parts();
                    m.max(a.hypot(b) / q)
                })
            })
            .fold(0.0_f64, f64::max);
        if largest > RESIDUE_OVER_POLE_LIMIT {
            d.push(Diagnostic::warning(
                "W239",
                format!("{p}.propagation"),
                format!(
                    "the propagation function of \"{name}\" has a residue {largest:.3e} times \
                     its pole"
                ),
                format!(
                    "Groups that cancel each other with large residues magnify the error of \
                     reading their delays and can make a run grow. Fit the line again with \
                     fewer groups (delays closer than the grouping merged) or by discarding \
                     small singular values; the rule keeps |residue| / |pole| <= \
                     {RESIDUE_OVER_POLE_LIMIT}."
                ),
            ));
        }
        if let Some(fit) = &self.fit {
            let mut over = Vec::new();
            for (what, value, limit) in [
                (
                    "Yc",
                    fit.characteristic_admittance_error,
                    PHASE_DOMAIN_FIT_TOLERANCE,
                ),
                ("H", fit.propagation_error, PHASE_DOMAIN_FIT_TOLERANCE),
                ("the two-port", fit.two_port_error, TWO_PORT_TOLERANCE),
                (
                    "the correction",
                    fit.correction_over_characteristic_admittance,
                    CORRECTION_TOLERANCE,
                ),
                (
                    "the trapped charge",
                    fit.trapped_charge_departure,
                    TRAPPED_CHARGE_TOLERANCE,
                ),
            ] {
                if let Some(e) = value {
                    if e.is_nan() || e > limit {
                        over.push(format!("{what} {e:.2e} (limit {limit:e})"));
                    }
                }
            }
            if !over.is_empty() {
                d.push(Diagnostic::warning(
                    "W236",
                    format!("{p}.fit"),
                    format!(
                        "the recorded fit of \"{name}\" misses the rule of the fit: {}",
                        over.join(", ")
                    ),
                    "The waveforms are off by about the error, and a correction or a loss of \
                     trapped charge above the limit changes slow events (a line that stays \
                     charged after it is opened). Fit the line again with more poles or more \
                     points.",
                ));
            }
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        let own = format!("{p}.");
        if d.iter()
            .any(|e| e.path.starts_with(&own) && e.severity == crate::diagnostic::Severity::Error)
        {
            return;
        }
        let n = self.ends().count();
        if n == 0 {
            return;
        }
        let h = sim.time_step_s;
        let short: Vec<String> = self
            .propagation
            .iter()
            .enumerate()
            .filter(|(_, g)| g.travel_time_s < h * (1.0 - TRAVEL_TIME_TOLERANCE))
            .map(|(k, g)| format!("group {} {:e} s", k + 1, g.travel_time_s))
            .collect();
        if !short.is_empty() {
            let shortest = self
                .propagation
                .iter()
                .fold(f64::INFINITY, |a, g| a.min(g.travel_time_s));
            d.push(Diagnostic::error(
                "E230",
                format!("{p}.propagation"),
                format!(
                    "\"{}\" is too short for time_step_s = {h:e} s: travel time of the {}",
                    self.name,
                    short.join(", of the ")
                ),
                format!(
                    "A phase_domain_line needs a travel time of at least one time step in \
                     every group. Set time_step_s to {shortest:e} or less, or model the line \
                     as a pi_line."
                ),
            ));
        } else {
            let travel: Vec<(String, f64)> = self
                .propagation
                .iter()
                .enumerate()
                .map(|(k, g)| (format!("group {}", k + 1), g.travel_time_s))
                .collect();
            d.extend(short_travel_time_warning(
                &self.name,
                "phase_domain_line",
                format!("{p}.propagation"),
                &travel,
                h,
            ));
        }
        // The conductance matrix at every stage coefficient, and between them
        // where the parts of a split step lie: symmetric, so positive
        // definite by Cholesky.
        let yc = &self.characteristic_admittance;
        for alpha in sim.stage_coefficient_samples(20) {
            let mut g = yc.at_real(n, alpha);
            if let Some(c) = &self.passivity_correction {
                let y = c.at_real(n, alpha);
                for i in 0..n {
                    for j in 0..n {
                        g[i][j] += y[i][j];
                    }
                }
            }
            if g.iter().flatten().any(|v| !v.is_finite()) || crate::matrix::cholesky(&g).is_none() {
                d.push(Diagnostic::error(
                    "E234",
                    format!("{p}.characteristic_admittance"),
                    format!(
                        "the characteristic admittance of \"{}\" (with the correction) gives a \
                         conductance matrix that is not positive definite at the stage \
                         coefficient {alpha:e} 1/s",
                        self.name
                    ),
                    "The conductance D + sum R / (alpha - p) must be positive definite at every \
                     stage coefficient of the run. Fit the line again.",
                ));
                return;
            }
        }
        if sim.method == Method::Trapezoidal {
            let mut poles: Vec<&PoleValue> = yc.poles_per_s.iter().collect();
            if let Some(c) = &self.passivity_correction {
                poles.extend(&c.poles_per_s);
            }
            let fastest = poles
                .into_iter()
                .map(|p| {
                    let (re, im) = p.parts();
                    re.hypot(im)
                })
                .fold(0.0, f64::max);
            if fastest * h > 2.0 {
                d.push(Diagnostic::warning(
                    "W238",
                    format!("{p}.characteristic_admittance"),
                    format!(
                        "the fastest pole of the characteristic admittance (or the correction) \
                         of \"{}\" is {fastest:.3e} 1/s, {:.3} times 2/time_step_s",
                        self.name,
                        fastest * h / 2.0
                    ),
                    "The trapezoidal rule leaves the states of such poles oscillating from \
                     step to step after a jump. Use \"method\": \"2s-dirk\" (the default), \
                     or a smaller time step.",
                ));
            }
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        // Every end is a conductance matrix to gnd and a current source.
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
            type_name: "phase_domain_line",
            category: "circuit",
            summary: "Line of three phases (buses) or N conductors (nodes) whose parameters depend on the frequency, in the phase domain (format 0.18): no transformation to modes; the characteristic admittance Yc(s) is a symmetric N x N matrix of rational functions with common poles, and the propagation function of the current waves H(s) = sum_g P_g(s) exp(-s tau_g) has groups g, each a delay and an N x N matrix of rational functions with common poles [Morched, Gustavsen and Tartibi 1999; Gustavsen and Nordstrom 2008], fitted beforehand. An optional passivity_correction (a symmetric shunt admittance at each end, outside the travelling waves) makes the fit passive. Yc and the correction are solved with the stages of the method, each P_g by recursive convolution per stage, the delays as in a bergeron_line (the cubic through four steps, at least one time step, E230; W235 below two steps). The record fit is not used by the solver; it goes to the summary and gives W236 outside the rule of the fit. No dc model (E184 on the dc part of the steady state).",
            sign_convention: "As bergeron_line: I(<name>.0.a) etc. (I(<name>.0.k) with nodes) flow into the line at the first end, the correction included, I(<name>.1.a) at the second; U(<name>.a) is V(from) - V(to).",
            parameters: vec![
                catalog::name(),
                p("buses", "", false, "[from, to] of three phases; each a bus or three node names. Give buses or nodes."),
                p("nodes", "", false, "[[from nodes], [to nodes]] of N conductors: one node per conductor at each end, 1 to 12 conductors. Give buses or nodes."),
                p("characteristic_admittance", "S, 1/s, S/s", true, "Yc(s) = constant_s + sum residues_s_per_s[k] / (s - poles_per_s[k]): constant_s N x N, symmetric; one symmetric N x N residue matrix per pole. A pole is a number, or [re, im] for one member of a conjugate pair (im > 0); the entries of its residue matrix are numbers for a real pole, [re, im] for a pair. Poles in the left half plane (E234); the conductance D + sum R / (alpha - p) is positive definite at every stage coefficient (E234)."),
                p("propagation", "s, 1/s", true, "The groups of H(s), at least one: {\"travel_time_s\", \"constant\" (N x N, optional, 0 when omitted), \"poles_per_s\", \"residues_per_s\" (one N x N matrix per pole)}. H acts on the current waves: the wave that arrives at an end is sum_g P_g * f of the other end, tau_g later. travel_time_s >= time_step_s (E230)."),
                p("passivity_correction", "S, 1/s, S/s", false, "A symmetric shunt admittance at each end, written as characteristic_admittance (constant_s optional): added to the conductance and the currents of each end, not to the travelling waves."),
                p("fit", "", false, "Record of the fit: length_km, frequency_range_hz, characteristic_admittance_error, propagation_error, two_port_error (dc and fundamental), largest_residue_over_pole, leakage_time_constant_s, least_eigenvalue_before_s, least_eigenvalue_after_s, correction_over_characteristic_admittance, trapped_charge_departure. Copied to the summary; not used by the solver."),
            ],
            example: json!({"type": "phase_domain_line", "name": "L1", "buses": ["b1", "b2"],
                "characteristic_admittance": {
                    "constant_s": [[0.0025, -0.0004, -0.0002], [-0.0004, 0.0025, -0.0004], [-0.0002, -0.0004, 0.0025]],
                    "poles_per_s": [-2000.0],
                    "residues_s_per_s": [[[-0.3, 0.05, 0.02], [0.05, -0.3, 0.05], [0.02, 0.05, -0.3]]]},
                "propagation": [{"travel_time_s": 1.7e-4, "poles_per_s": [-3.0e5],
                    "residues_per_s": [[[2.9e5, 0.0, 0.0], [0.0, 2.9e5, 0.0], [0.0, 0.0, 2.9e5]]]}],
                "passivity_correction": {"constant_s": [[1.0e-6, 0.0, 0.0], [0.0, 1.0e-6, 0.0], [0.0, 0.0, 1.0e-6]]},
                "fit": {"length_km": 50.0, "frequency_range_hz": [0.0, 1.0e6]}}),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::load_str;

    /// A line of two conductors between "s1", "s2" and "r1", "r2" behind
    /// sources.
    fn model(version: &str, h: f64, method: &str, line: Value) -> String {
        json!({"format": "openkeito-model", "version": version,
            "simulation": {"time_step_s": h, "end_time_s": 1e-3, "method": method},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["s1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "voltage_source", "name": "E2", "nodes": ["s2", "gnd"], "waveform": {"type": "dc", "value": 0.0}},
                line]})
        .to_string()
    }

    fn line() -> Value {
        json!({"type": "phase_domain_line", "name": "L1", "nodes": [["s1", "s2"], ["r1", "r2"]],
            "characteristic_admittance": {"constant_s": [[2.5e-3, -4e-4], [-4e-4, 2.5e-3]],
                "poles_per_s": [-2.0e3, [-5.0e4, 2.0e5]],
                "residues_s_per_s": [[[-0.3, 0.05], [0.05, -0.3]],
                    [[[-1.0, 0.5], [0.1, 0.0]], [[0.1, 0.0], [-1.0, 0.5]]]]},
            "propagation": [
                {"travel_time_s": 1e-4, "poles_per_s": [-3.0e5],
                    "residues_per_s": [[[2.0e5, 3.0e4], [2.0e4, 2.0e5]]]},
                {"travel_time_s": 1.1e-4, "poles_per_s": [-2.0e5],
                    "residues_per_s": [[[3.0e4, -1.0e4], [-1.0e4, 3.0e4]]]}],
            "fit": {"length_km": 30.0, "characteristic_admittance_error": 4e-4, "propagation_error": 2e-4}})
    }

    fn codes(text: &str) -> Vec<(String, String)> {
        match load_str(text) {
            Ok(l) => l.warnings,
            Err(d) => d,
        }
        .into_iter()
        .map(|d| (d.code.to_string(), d.path))
        .collect()
    }

    #[test]
    fn a_fitted_line_is_valid_from_version_0_18() {
        assert!(codes(&model("0.18", 1e-6, "2s-dirk", line())).is_empty());
        let d = codes(&model("0.17", 1e-6, "2s-dirk", line()));
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].0, "E102");
    }

    #[test]
    fn matrices_poles_and_residues_that_do_not_fit_are_e234() {
        let set = |path: &[&str], v: Value| {
            let mut l = line();
            let mut x = &mut l;
            for p in path {
                x = match p.parse::<usize>() {
                    Ok(k) => &mut x[k],
                    Err(_) => &mut x[*p],
                };
            }
            *x = v;
            codes(&model("0.18", 1e-6, "2s-dirk", l))
        };
        let yc = "components[2].characteristic_admittance";
        let h = "components[2].propagation[0]";
        // Not symmetric, not 2 x 2, missing.
        assert_eq!(
            set(
                &["characteristic_admittance", "constant_s"],
                json!([[2.5e-3, -4e-4], [-3e-4, 2.5e-3]])
            ),
            [("E234".into(), format!("{yc}.constant_s"))]
        );
        assert_eq!(
            set(
                &["characteristic_admittance", "constant_s"],
                json!([[2.5e-3]])
            ),
            [("E234".into(), format!("{yc}.constant_s"))]
        );
        assert_eq!(
            set(&["characteristic_admittance", "constant_s"], json!([])),
            [("E234".into(), format!("{yc}.constant_s"))]
        );
        // Residues not symmetric, a residue matrix missing, a real entry for
        // a pair, an unstable pole, a pair written with im < 0.
        assert_eq!(
            set(
                &[
                    "characteristic_admittance",
                    "residues_s_per_s",
                    "0",
                    "0",
                    "1"
                ],
                json!(0.06)
            ),
            [("E234".into(), format!("{yc}.residues_s_per_s[0]"))]
        );
        assert_eq!(
            set(&["propagation", "0", "residues_per_s"], json!([])),
            [("E234".into(), format!("{h}.poles_per_s"))]
        );
        assert_eq!(
            set(
                &[
                    "characteristic_admittance",
                    "residues_s_per_s",
                    "1",
                    "0",
                    "1"
                ],
                json!(0.1)
            ),
            [("E234".into(), format!("{yc}.residues_s_per_s[1]"))]
        );
        assert_eq!(
            set(&["propagation", "0", "poles_per_s"], json!([3.0e5])),
            [("E234".into(), format!("{h}.poles_per_s[0]"))]
        );
        assert_eq!(
            set(
                &["characteristic_admittance", "poles_per_s", "1"],
                json!([-5.0e4, -2.0e5])
            ),
            [("E234".into(), format!("{yc}.poles_per_s[1]"))]
        );
        // The propagation function is not symmetric: that is allowed.
        assert!(set(
            &["propagation", "0", "residues_per_s", "0", "0", "1"],
            json!(2.5e4)
        )
        .is_empty());
        // No group; a delay of 0.
        assert_eq!(
            set(&["propagation"], json!([])),
            [("E234".into(), "components[2].propagation".into())]
        );
        assert_eq!(
            set(&["propagation", "0", "travel_time_s"], json!(0.0)),
            [("E130".into(), format!("{h}.travel_time_s"))]
        );
        // A constant of the wrong size.
        assert_eq!(
            set(&["propagation", "0", "constant"], json!([[1.0]])),
            [("E234".into(), format!("{h}.constant"))]
        );
    }

    #[test]
    fn a_travel_time_below_the_time_step_is_e230_and_below_two_steps_w235() {
        let d = load_str(&model("0.18", 2e-4, "2s-dirk", line())).unwrap_err();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "E230");
        assert!(d[0].message.contains("group 1 1e-4 s"), "{}", d[0].message);
        assert!(d[0].hint.contains("time_step_s to 1e-4"), "{}", d[0].hint);
        let w = |h: f64| {
            codes(&model("0.18", h, "2s-dirk", line()))
                .into_iter()
                .filter(|c| c.0 != "W112")
                .collect::<Vec<_>>()
        };
        assert_eq!(
            w(6e-5),
            [("W235".into(), "components[2].propagation".into())]
        );
        assert!(w(5e-5).is_empty());
    }

    #[test]
    fn a_conductance_that_is_not_positive_definite_is_e234() {
        // At 1 ms, 2S-DIRK has alpha = 3414 1/s: the residue -15 takes the
        // diagonal to 2.5e-3 - 15/5414 < 0.
        let mut l = line();
        l["propagation"][0]["travel_time_s"] = json!(2e-3);
        l["propagation"][1]["travel_time_s"] = json!(2.1e-3);
        l["characteristic_admittance"]["residues_s_per_s"][0] = json!([[-15.0, 0.0], [0.0, -15.0]]);
        let d = codes(&model("0.18", 1e-3, "2s-dirk", l));
        assert!(
            d.contains(&(
                "E234".into(),
                "components[2].characteristic_admittance".into()
            )),
            "{d:?}"
        );
    }

    #[test]
    fn a_recorded_fit_outside_the_rule_is_w236() {
        let mut l = line();
        l["fit"]["propagation_error"] = json!(2e-3);
        l["fit"]["trapped_charge_departure"] = json!(0.02);
        assert_eq!(
            codes(&model("0.18", 1e-6, "2s-dirk", l)),
            [("W236".into(), "components[2].fit".into())]
        );
    }

    #[test]
    fn a_two_port_that_is_not_passive_is_w237_and_a_correction_mends_it() {
        // H(0) = 2.9e5 / 2e5 I = 1.45 I: the open half (I + H)^-1 (I - H) Yc
        // is negative at low frequencies.
        let mut l = line();
        l["propagation"] = json!([{"travel_time_s": 1e-4, "poles_per_s": [-2.0e5],
            "residues_per_s": [[[2.9e5, 0.0], [0.0, 2.9e5]]]}]);
        assert_eq!(
            codes(&model("0.18", 1e-6, "2s-dirk", l.clone())),
            [("W237".into(), "components[2]".into())]
        );
        // Re Yc < 0 at low frequencies: Yc(0) = 2.5e-3 - 6/2e3 on the
        // diagonal, with H = 0.1 I, which leaves the halves between 0.82 Yc
        // and 1.22 Yc; a shunt conductance of 1e-2 S mends them.
        let mut l = line();
        l["characteristic_admittance"]["residues_s_per_s"][0] = json!([[-6.0, 0.05], [0.05, -6.0]]);
        l["propagation"] = json!([{"travel_time_s": 1e-4, "constant": [[0.1, 0.0], [0.0, 0.1]]}]);
        let d = codes(&model("0.18", 1e-6, "2s-dirk", l.clone()));
        assert!(
            d.contains(&("W237".into(), "components[2]".into())),
            "{d:?}"
        );
        l["passivity_correction"] = json!({"constant_s": [[1e-2, 0.0], [0.0, 1e-2]]});
        let d = codes(&model("0.18", 1e-6, "2s-dirk", l));
        assert!(!d.iter().any(|c| c.0 == "W237"), "{d:?}");
    }

    #[test]
    fn large_residues_of_the_propagation_function_are_w239() {
        let mut l = line();
        l["propagation"][1]["residues_per_s"] = json!([[[3.0e6, -1.0e4], [-1.0e4, 3.0e4]]]);
        let d = codes(&model("0.18", 1e-6, "2s-dirk", l));
        assert!(
            d.contains(&("W239".into(), "components[2].propagation".into())),
            "{d:?}"
        );
    }

    #[test]
    fn fast_poles_under_the_trapezoidal_rule_are_w238() {
        // The pair has |p| = 2.06e5: |p| h = 2.06 at h = 10 us.
        let mut l = line();
        l["propagation"][0]["travel_time_s"] = json!(1e-3);
        l["propagation"][1]["travel_time_s"] = json!(1.1e-3);
        assert!(codes(&model("0.18", 1e-5, "2s-dirk", l.clone())).is_empty());
        assert_eq!(
            codes(&model("0.18", 1e-5, "trapezoidal", l)),
            [(
                "W238".into(),
                "components[2].characteristic_admittance".into()
            )]
        );
    }
}
