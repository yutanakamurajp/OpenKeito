//! The frequency-dependent line (`frequency_dependent_line`, format "0.15"):
//! travelling waves in modes of one constant real transformation, with the
//! characteristic admittance and the propagation function of every mode as
//! rational functions of s fitted beforehand [J. Marti 1982; Gustavsen and
//! Semlyen 1998].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::conductors::Ends;
use super::three_phase::{BusRef, SquareMatrix};
use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{self, p, ComponentInfo};
use crate::check::{positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::model::{Method, Simulation, GROUND};

use super::lines::{short_travel_time_warning, TRAVEL_TIME_TOLERANCE};
use crate::version::FormatVersion;

/// The format version that added the component.
const SINCE: FormatVersion = FormatVersion::V0_15;

/// The largest recorded error of a fit that is accepted without a warning
/// (W232): relative for the characteristic admittance, absolute for the
/// propagation function.
pub const FIT_TOLERANCE: f64 = 1e-3;

/// A pole or a residue: a real number, or `[re, im]` for one member of a
/// conjugate pair (the one with the positive imaginary part for a pole; the
/// other member has the conjugates).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PoleValue {
    Real(f64),
    Pair([f64; 2]),
}

impl PoleValue {
    /// (re, im) with im = 0 for a real value.
    pub fn parts(&self) -> (f64, f64) {
        match *self {
            PoleValue::Real(v) => (v, 0.0),
            PoleValue::Pair([re, im]) => (re, im),
        }
    }

    pub fn is_pair(&self) -> bool {
        matches!(self, PoleValue::Pair(_))
    }
}

/// Yc(s) = constant_s + sum residue / (s - pole), in S.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacteristicAdmittance {
    /// The value at infinite frequency in S, >= 0.
    pub constant_s: f64,
    /// Poles in 1/s, in the left half plane.
    #[serde(default)]
    pub poles_per_s: Vec<PoleValue>,
    /// One residue per pole, in S/s.
    #[serde(default)]
    pub residues_s_per_s: Vec<PoleValue>,
}

/// P(s) = A(s) exp(s tau) = constant + sum residue / (s - pole).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Propagation {
    /// The value at infinite frequency (0 when omitted).
    #[serde(default)]
    pub constant: f64,
    /// Poles in 1/s, in the left half plane.
    #[serde(default)]
    pub poles_per_s: Vec<PoleValue>,
    /// One residue per pole, in 1/s.
    #[serde(default)]
    pub residues_per_s: Vec<PoleValue>,
}

/// One mode of a fitted line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FittedMode {
    /// The delay tau taken out of the propagation function, in seconds; at
    /// least one time step (E230).
    pub travel_time_s: f64,
    pub characteristic_admittance: CharacteristicAdmittance,
    pub propagation: Propagation,
}

/// How the line was fitted: written by the fitting program
/// (`openkeito.line_constants.fit_line`), not used by the solver. The errors
/// go to the summary, and one above `FIT_TOLERANCE` gives W232.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FitRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_km: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_range_hz: Option<[f64; 2]>,
    /// The frequency of the inductance and capacitance whose modes give the
    /// transformation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_frequency_hz: Option<f64>,
    /// Per mode: the largest relative error of Yc over the band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characteristic_admittance_error: Option<Vec<f64>>,
    /// Per mode: the largest absolute error of A over the band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub propagation_error: Option<Vec<f64>>,
    /// What the constant transformation leaves out: the largest
    /// |M_jk| / sqrt(|M_jj M_kk|) of the impedance and admittance in modal
    /// quantities over the band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform_error: Option<f64>,
    /// The frequency fitted with a larger weight (the fundamental).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fundamental_frequency_hz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characteristic_admittance_error_at_fundamental: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub propagation_error_at_fundamental: Option<Vec<f64>>,
}

/// Line of three phases or N conductors whose parameters depend on the
/// frequency (format "0.15"): the modes of one constant real transformation
/// W (v_mode = W v, i = W^T i_mode), each with its characteristic
/// admittance Yc(s) and its propagation function A(s) = exp(-s tau) P(s)
/// as fitted rational functions. With currents into the line, at end k of
/// a mode whose other end is m:
///
/// ```text
/// i_k(t) = (yc * v_k)(t) - g_m(t - tau)
/// g_m    = p * (yc * v_m + i_m)
/// ```
///
/// The terminal currents are named as those of a `bergeron_line`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrequencyDependentLine {
    pub name: String,
    /// [from, to] of three phases: each a bus or three node names. Give
    /// `buses` or `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<[BusRef; 2]>,
    /// [from, to] of N conductors: each a list of N node names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<[Vec<String>; 2]>,
    /// W (N x N): row k gives the voltage of mode k from those of the
    /// conductors.
    pub transform: SquareMatrix,
    /// One per conductor, in the order of the rows of `transform`.
    pub modes: Vec<FittedMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitRecord>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

/// sum residue / (s - pole) + its conjugate for pairs, at s = j omega:
/// (re, im).
pub fn rational_at(
    constant: f64,
    poles: &[PoleValue],
    residues: &[PoleValue],
    omega: f64,
) -> (f64, f64) {
    let (mut re, mut im) = (constant, 0.0);
    for (p, r) in poles.iter().zip(residues) {
        let ((pr, pi), (rr, ri)) = (p.parts(), r.parts());
        let mut add = |pi: f64, rr: f64, ri: f64| {
            // r / (j omega - p) = r (-pr - j (omega - pi)) / (pr^2 + (omega - pi)^2)
            let (a, b) = (-pr, omega - pi);
            let d = a * a + b * b;
            re += (rr * a + ri * b) / d;
            im += (ri * a - rr * b) / d;
        };
        if p.is_pair() {
            add(pi, rr, ri);
            add(-pi, rr, -ri);
        } else {
            add(0.0, rr, 0.0);
        }
    }
    (re, im)
}

/// constant + sum residue / (alpha - pole), real: what a function of s is
/// at the real s = alpha.
pub fn rational_at_real(
    constant: f64,
    poles: &[PoleValue],
    residues: &[PoleValue],
    alpha: f64,
) -> f64 {
    let mut v = constant;
    for (p, r) in poles.iter().zip(residues) {
        let ((pr, pi), (rr, ri)) = (p.parts(), r.parts());
        if p.is_pair() {
            // 2 Re(r / (alpha - p))
            let (a, b) = (alpha - pr, -pi);
            v += 2.0 * (rr * a + ri * b) / (a * a + b * b);
        } else {
            v += rr / (alpha - pr);
        }
    }
    v
}

impl FrequencyDependentLine {
    /// The ends of the line as written.
    pub fn ends(&self) -> Ends<'_> {
        Ends {
            buses: self.buses.as_ref(),
            nodes: self.nodes.as_ref(),
        }
    }

    /// The angular frequencies of the check of passivity: 50 per decade
    /// from 1e-3 times the slowest to 1e3 times the fastest pole (and the
    /// band of the fit).
    fn check_frequencies(&self) -> Vec<f64> {
        let mut lo = f64::INFINITY;
        let mut hi = 0.0_f64;
        for m in &self.modes {
            let poles = m
                .characteristic_admittance
                .poles_per_s
                .iter()
                .chain(&m.propagation.poles_per_s);
            for p in poles {
                let (re, im) = p.parts();
                let r = re.hypot(im);
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        if let Some([f0, f1]) = self.fit.as_ref().and_then(|f| f.frequency_range_hz) {
            lo = lo.min(2.0 * std::f64::consts::PI * f0);
            hi = hi.max(2.0 * std::f64::consts::PI * f1);
        }
        if !(lo.is_finite() && hi > 0.0 && lo > 0.0) {
            return Vec::new();
        }
        let (a, b) = ((lo * 1e-3).log10(), (hi * 1e3).log10());
        let count = ((b - a) * 50.0).ceil().max(1.0) as usize;
        (0..=count)
            .map(|k| 10f64.powf(a + (b - a) * k as f64 / count as f64))
            .collect()
    }

    /// E233 for poles and residues that do not fit together or a pole that
    /// is not in the left half plane.
    fn check_rational(
        &self,
        path: &str,
        poles: &[PoleValue],
        residues: &[PoleValue],
        d: &mut Vec<Diagnostic>,
    ) -> bool {
        let name = &self.name;
        if poles.len() != residues.len() {
            d.push(Diagnostic::error(
                "E233",
                path.to_string(),
                format!(
                    "\"{name}\" has {} poles and {} residues at {path}",
                    poles.len(),
                    residues.len()
                ),
                "Give one residue per pole, a number for a real pole and [re, im] for a pair. \
                 Write the line with openkeito.line_constants.fit_line.",
            ));
            return false;
        }
        for (k, (p, r)) in poles.iter().zip(residues).enumerate() {
            let ((pr, pi), (rr, ri)) = (p.parts(), r.parts());
            let finite = [pr, pi, rr, ri].iter().all(|v| v.is_finite());
            let stable = pr < 0.0 && (!p.is_pair() || pi > 0.0);
            if !finite || !stable || p.is_pair() != r.is_pair() {
                d.push(Diagnostic::error(
                    "E233",
                    format!("{path}[{k}]"),
                    format!(
                        "pole {} of \"{name}\" at {path} is ({pr}, {pi}) with the residue \
                         ({rr}, {ri})",
                        k + 1
                    ),
                    "Every pole needs a negative real part (a stable function); a pair is \
                     written once as [re, im] with im > 0, and its residue as [re, im] too. \
                     A real pole and its residue are numbers.",
                ));
                return false;
            }
        }
        true
    }
}

impl ComponentSpec for FrequencyDependentLine {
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
        "frequency_dependent_line"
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
        if !crate::matrix::is_square(&self.transform, n) {
            d.push(Diagnostic::error(
                "E232",
                format!("{p}.transform"),
                format!(
                    "transform of \"{name}\" has {} rows; its {n} conductors need {n} rows of {n}",
                    self.transform.len()
                ),
                "Write W as N rows of N (row k gives the voltage of mode k from those of the \
                 conductors), in the order of the conductors.",
            ));
        } else if self.transform.iter().flatten().any(|v| !v.is_finite())
            || crate::matrix::inverse(&self.transform).is_none()
        {
            d.push(Diagnostic::error(
                "E233",
                format!("{p}.transform"),
                format!("transform of \"{name}\" is not finite or not invertible"),
                "W must be an invertible matrix of finite numbers. Write the line with \
                 openkeito.line_constants.fit_line.",
            ));
        }
        if self.modes.len() != n {
            d.push(Diagnostic::error(
                "E233",
                format!("{p}.modes"),
                format!(
                    "\"{name}\" has {} modes for its {n} conductors",
                    self.modes.len()
                ),
                "Give one mode per conductor, in the order of the rows of transform.",
            ));
        }
        for (k, m) in self.modes.iter().enumerate() {
            let at = format!("{p}.modes[{k}]");
            if !positive(m.travel_time_s) {
                range_error(
                    d,
                    &at,
                    name,
                    "travel_time_s",
                    m.travel_time_s,
                    "The delay of a mode must be > 0 s.",
                );
            }
            let yc = &m.characteristic_admittance;
            if !(yc.constant_s.is_finite() && yc.constant_s >= 0.0) {
                range_error(
                    d,
                    &format!("{at}.characteristic_admittance"),
                    name,
                    "constant_s",
                    yc.constant_s,
                    "The characteristic admittance at infinite frequency must be >= 0 S.",
                );
            }
            if !m.propagation.constant.is_finite() {
                range_error(
                    d,
                    &format!("{at}.propagation"),
                    name,
                    "constant",
                    m.propagation.constant,
                    "Use a finite number.",
                );
            }
            self.check_rational(
                &format!("{at}.characteristic_admittance.poles_per_s"),
                &yc.poles_per_s,
                &yc.residues_s_per_s,
                d,
            );
            self.check_rational(
                &format!("{at}.propagation.poles_per_s"),
                &m.propagation.poles_per_s,
                &m.propagation.residues_per_s,
                d,
            );
        }
        if d.len() > before {
            return;
        }
        // Passivity of the fitted functions: Re Yc > 0 and |A| <= 1.
        let omegas = self.check_frequencies();
        let mut broken = Vec::new();
        for (k, m) in self.modes.iter().enumerate() {
            let yc = &m.characteristic_admittance;
            let pr = &m.propagation;
            let least = omegas
                .iter()
                .map(|&w| {
                    let (re, im) =
                        rational_at(yc.constant_s, &yc.poles_per_s, &yc.residues_s_per_s, w);
                    re / re.hypot(im)
                })
                .chain([if yc.constant_s > 0.0 {
                    1.0
                } else {
                    f64::INFINITY
                }])
                .fold(f64::INFINITY, f64::min);
            let largest = omegas
                .iter()
                .map(|&w| {
                    let (re, im) = rational_at(pr.constant, &pr.poles_per_s, &pr.residues_per_s, w);
                    re.hypot(im)
                })
                .chain([pr.constant.abs()])
                .fold(0.0, f64::max);
            if least <= 0.0 || largest > 1.0 + 1e-9 {
                broken.push(format!(
                    "mode {} (least Re Yc/|Yc| {least:.3e}, largest |A| {largest:.6})",
                    k + 1
                ));
            }
        }
        if !broken.is_empty() {
            d.push(Diagnostic::warning(
                "W233",
                format!("{p}.modes"),
                format!(
                    "the fitted functions of \"{name}\" are not passive: {}",
                    broken.join(", ")
                ),
                "A characteristic admittance with a negative real part or a propagation \
                 function above 1 can make a run grow without bound. Fit the line again with \
                 more points or a wider band (openkeito.line_constants.fit_line).",
            ));
        }
        if let Some(fit) = &self.fit {
            let mut over = Vec::new();
            for (what, errors) in [
                ("Yc", &fit.characteristic_admittance_error),
                ("A", &fit.propagation_error),
            ] {
                for (k, e) in errors.iter().flatten().enumerate() {
                    if e.is_nan() || *e > FIT_TOLERANCE {
                        over.push(format!("{what} of mode {} {e:.2e}", k + 1));
                    }
                }
            }
            if !over.is_empty() {
                d.push(Diagnostic::warning(
                    "W232",
                    format!("{p}.fit"),
                    format!(
                        "the recorded fit of \"{name}\" misses the tolerance {FIT_TOLERANCE:e}: {}",
                        over.join(", ")
                    ),
                    "The waveforms are off by about that much. Fit the line with more poles \
                     (max_poles of openkeito.line_constants.fit_line) or more points.",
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
        let h = sim.time_step_s;
        let short: Vec<String> = self
            .modes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.travel_time_s < h * (1.0 - TRAVEL_TIME_TOLERANCE))
            .map(|(k, m)| format!("mode {} {:e} s", k + 1, m.travel_time_s))
            .collect();
        if !short.is_empty() {
            let shortest = self
                .modes
                .iter()
                .fold(f64::INFINITY, |a, m| a.min(m.travel_time_s));
            d.push(Diagnostic::error(
                "E230",
                format!("{p}.modes"),
                format!(
                    "\"{}\" is too short for time_step_s = {h:e} s: travel time of the {}",
                    self.name,
                    short.join(", of the ")
                ),
                format!(
                    "A frequency_dependent_line needs a travel time of at least one time step \
                     in every mode. Set time_step_s to {shortest:e} or less, or model the line \
                     as a pi_line."
                ),
            ));
        } else {
            let travel: Vec<(String, f64)> = self
                .modes
                .iter()
                .enumerate()
                .map(|(k, m)| (format!("mode {}", k + 1), m.travel_time_s))
                .collect();
            d.extend(short_travel_time_warning(
                &self.name,
                "frequency_dependent_line",
                format!("{p}.modes"),
                &travel,
                h,
            ));
        }
        // The conductance of every mode at every stage coefficient, and
        // between them where the parts of a split step lie (it need not be
        // monotonic in alpha).
        for alpha in sim.stage_coefficient_samples(20) {
            for (k, m) in self.modes.iter().enumerate() {
                let yc = &m.characteristic_admittance;
                let g =
                    rational_at_real(yc.constant_s, &yc.poles_per_s, &yc.residues_s_per_s, alpha);
                if g.is_nan() || g <= 0.0 {
                    d.push(Diagnostic::error(
                        "E233",
                        format!("{p}.modes[{k}].characteristic_admittance"),
                        format!(
                            "the characteristic admittance of mode {} of \"{}\" gives the \
                             conductance {g:e} S at the stage coefficient {alpha:e} 1/s",
                            k + 1,
                            self.name
                        ),
                        "The conductance d + sum r / (alpha - p) of every mode must be > 0 \
                         at every stage coefficient of the run. Fit the line again.",
                    ));
                    return;
                }
            }
        }
        if sim.method == Method::Trapezoidal {
            let fastest = self
                .modes
                .iter()
                .flat_map(|m| &m.characteristic_admittance.poles_per_s)
                .map(|p| {
                    let (re, im) = p.parts();
                    re.hypot(im)
                })
                .fold(0.0, f64::max);
            if fastest * h > 2.0 {
                d.push(Diagnostic::warning(
                    "W234",
                    format!("{p}.modes"),
                    format!(
                        "the fastest pole of the characteristic admittances of \"{}\" is \
                         {fastest:.3e} 1/s, {:.3} times 2/time_step_s",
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
        // Every end is a conductance matrix to gnd and a current source, as
        // for a bergeron_line.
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
            type_name: "frequency_dependent_line",
            category: "circuit",
            summary: "Line of three phases (buses) or N conductors (nodes) whose parameters depend on the frequency (format 0.15): travelling waves in the modes of one constant real transformation W (v_mode = W v, i = W^T i_mode), each mode with its characteristic admittance Yc(s) and its propagation function A(s) = exp(-s tau) P(s) as rational functions fitted beforehand (openkeito.line_constants.fit_line: vector fitting of the impedance and admittance per km at many frequencies). Yc is solved with the stages of the method, P by recursive convolution, the delay as in a bergeron_line (the cubic through four steps, at least one time step, E230; W235 below two steps). The record fit (errors of the fit, what the constant transformation leaves out) is not used by the solver; it goes to the summary and gives W232 above 1e-3.",
            sign_convention: "As bergeron_line: I(<name>.0.a) etc. (I(<name>.0.k) with nodes) flow into the line at the first end, I(<name>.1.a) at the second; U(<name>.a) is V(from) - V(to).",
            parameters: vec![
                catalog::name(),
                p("buses", "", false, "[from, to] of three phases; each a bus or three node names. Give buses or nodes."),
                p("nodes", "", false, "[[from nodes], [to nodes]] of N conductors: one node per conductor at each end, 1 to 12 conductors. Give buses or nodes."),
                p("transform", "", true, "W, N x N: row k gives the voltage of mode k from those of the conductors (v_mode = W v); the currents are i = W^T i_mode."),
                p("modes", "s, S, 1/s", true, "One per conductor: {\"travel_time_s\", \"characteristic_admittance\": {\"constant_s\", \"poles_per_s\", \"residues_s_per_s\"}, \"propagation\": {\"constant\", \"poles_per_s\", \"residues_per_s\"}}. A pole or residue is a number, or [re, im] for one member of a conjugate pair (im > 0 for the pole). Poles in the left half plane (E233); travel_time_s >= time_step_s (E230)."),
                p("fit", "", false, "Record of the fit: length_km, frequency_range_hz, reference_frequency_hz, characteristic_admittance_error and propagation_error (per mode), transform_error, fundamental_frequency_hz and the errors there. Copied to the summary; not used by the solver."),
            ],
            example: json!({"type": "frequency_dependent_line", "name": "L1", "nodes": [["s"], ["r"]],
                "transform": [[1.0]],
                "modes": [{"travel_time_s": 1.7e-4,
                    "characteristic_admittance": {"constant_s": 0.0025, "poles_per_s": [-30.0, -2000.0], "residues_s_per_s": [-0.02, -0.5]},
                    "propagation": {"poles_per_s": [-3.0e5], "residues_per_s": [2.9e5]}}],
                "fit": {"length_km": 50.0, "frequency_range_hz": [0.1, 1.0e6]}}),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::load_str;

    /// A line of one conductor between "s" and "r" behind a source, with
    /// `mode` and `fit`.
    fn model(version: &str, h: f64, method: &str, line: Value) -> String {
        json!({"format": "openkeito-model", "version": version,
            "simulation": {"time_step_s": h, "end_time_s": 1e-3, "method": method},
            "components": [
                {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                line]})
        .to_string()
    }

    fn line() -> Value {
        json!({"type": "frequency_dependent_line", "name": "L1", "nodes": [["s"], ["r"]],
            "transform": [[1.0]],
            "modes": [{"travel_time_s": 1e-4,
                "characteristic_admittance": {"constant_s": 2.5e-3,
                    "poles_per_s": [-2.0e3, [-5.0e4, 2.0e5]], "residues_s_per_s": [-0.3, [-1.0, 0.5]]},
                "propagation": {"poles_per_s": [-3.0e5], "residues_per_s": [2.9e5]}}],
            "fit": {"length_km": 30.0, "characteristic_admittance_error": [4e-4], "propagation_error": [2e-4]}})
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
    fn a_fitted_line_is_valid_from_version_0_15() {
        assert!(codes(&model("0.15", 1e-6, "2s-dirk", line())).is_empty());
        let d = codes(&model("0.14", 1e-6, "2s-dirk", line()));
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].0, "E102");
        // Three phases by buses.
        let mut l = line();
        l.as_object_mut().unwrap().remove("nodes");
        l["buses"] = json!(["s", "r"]);
        l["transform"] = json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let mode = l["modes"][0].clone();
        l["modes"] = json!([mode, mode, mode]);
        let text = model("0.15", 1e-6, "2s-dirk", l).replace(
            r#"{"type":"voltage_source","name":"E","nodes":["s","gnd"],"waveform":{"type":"dc","value":1.0}}"#,
            r#"{"type":"three_phase_source","name":"E","bus":"s","line_voltage_rms_v":1.0,"frequency_hz":50.0}"#,
        );
        assert!(codes(&text).is_empty(), "{:?}", codes(&text));
    }

    #[test]
    fn poles_residues_and_transformations_that_do_not_fit_are_e233_or_e232() {
        let cases: Vec<(Value, &str, &str)> = vec![
            (json!([[1.0, 0.0], [0.0, 1.0]]), "transform", "E232"),
            (json!([[0.0]]), "transform", "E233"),
        ];
        for (transform, field, code) in cases {
            let mut l = line();
            l["transform"] = transform;
            let d = codes(&model("0.15", 1e-6, "2s-dirk", l));
            assert_eq!(d, [(code.to_string(), format!("components[1].{field}"))]);
        }
        let set = |path: &[&str], v: Value| {
            let mut l = line();
            let mut x = &mut l["modes"][0];
            for p in path {
                x = &mut x[*p];
            }
            *x = v;
            codes(&model("0.15", 1e-6, "2s-dirk", l))
        };
        let a = "components[1].modes[0].characteristic_admittance.poles_per_s";
        let p = "components[1].modes[0].propagation.poles_per_s";
        // An unstable pole, a residue missing, a pair with a real residue,
        // a pair written with im < 0.
        assert_eq!(
            set(&["propagation", "poles_per_s"], json!([3.0e5])),
            [("E233".into(), format!("{p}[0]"))]
        );
        assert_eq!(
            set(&["propagation", "residues_per_s"], json!([])),
            [("E233".into(), p.to_string())]
        );
        assert_eq!(
            set(
                &["characteristic_admittance", "residues_s_per_s"],
                json!([-0.3, -1.0])
            ),
            [("E233".into(), format!("{a}[1]"))]
        );
        assert_eq!(
            set(
                &["characteristic_admittance", "poles_per_s"],
                json!([-2.0e3, [-5.0e4, -2.0e5]])
            ),
            [("E233".into(), format!("{a}[1]"))]
        );
        assert_eq!(
            set(&["characteristic_admittance", "constant_s"], json!(-1.0)),
            [(
                "E130".into(),
                "components[1].modes[0].characteristic_admittance.constant_s".into()
            )]
        );
        assert_eq!(
            set(&["travel_time_s"], json!(0.0)),
            [("E130".into(), "components[1].modes[0].travel_time_s".into())]
        );
        let mut l = line();
        l["modes"] = json!([]);
        assert_eq!(
            codes(&model("0.15", 1e-6, "2s-dirk", l)),
            [("E233".into(), "components[1].modes".into())]
        );
    }

    #[test]
    fn a_travel_time_below_the_time_step_is_e230() {
        let d = load_str(&model("0.15", 2e-4, "2s-dirk", line())).unwrap_err();
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].code, "E230");
        assert!(d[0].message.contains("mode 1 1e-4 s"), "{}", d[0].message);
        assert!(d[0].hint.contains("time_step_s to 1e-4"), "{}", d[0].hint);
    }

    #[test]
    fn a_travel_time_below_two_steps_is_w235() {
        // tau = 1e-4 s: 1.67 steps of 6e-5 s, 2 of 5e-5 s (the end of the
        // run, 1e-3 s, is few steps: W112 as well).
        let w235 = |h: f64| {
            codes(&model("0.15", h, "2s-dirk", line()))
                .into_iter()
                .filter(|c| c.0 != "W112")
                .collect::<Vec<_>>()
        };
        assert_eq!(w235(6e-5), [("W235".into(), "components[1].modes".into())]);
        assert!(w235(5e-5).is_empty());
    }

    #[test]
    fn a_conductance_that_is_not_positive_at_a_stage_coefficient_is_e233() {
        // Yc(alpha) = 1e-3 - 1/(alpha + 1e3): negative for alpha below 0.
        // 2S-DIRK at 1 ms: alpha = 3414 1/s, 1e-3 - 1/4414 > 0; with a
        // larger residue it is not.
        let mut l = line();
        l["modes"][0]["travel_time_s"] = json!(2e-3);
        l["modes"][0]["characteristic_admittance"] =
            json!({"constant_s": 1e-3, "poles_per_s": [-1.0e3], "residues_s_per_s": [-5.0]});
        let d = codes(&model("0.15", 1e-3, "2s-dirk", l));
        assert!(
            d.contains(&(
                "E233".into(),
                "components[1].modes[0].characteristic_admittance".into()
            )),
            "{d:?}"
        );
    }

    #[test]
    fn a_conductance_that_is_not_positive_between_the_stage_coefficients_is_e233() {
        // Yc(alpha) = 1 + 1e7/(alpha + 1e3) - 2e10/(alpha + 1e10): positive
        // at the stage coefficients of 2S-DIRK at 1 us (2e6, 3.4e6, 1e12 and
        // 3.4e12 1/s), about -0.9 at 1e8 1/s, which a part of a split step
        // of "switching": "interpolated" can have; on the grid no part has.
        let mut l = line();
        l["modes"][0]["characteristic_admittance"] = json!({"constant_s": 1.0,
            "poles_per_s": [-1.0e3, -1.0e10], "residues_s_per_s": [1.0e7, -2.0e10]});
        let e233 = (
            "E233".to_string(),
            "components[1].modes[0].characteristic_admittance".to_string(),
        );
        let text = model("0.15", 1e-6, "2s-dirk", l);
        assert!(codes(&text).contains(&e233), "{:?}", codes(&text));
        let grid = text.replace(
            r#""method":"2s-dirk""#,
            r#""method":"2s-dirk","switching":"grid""#,
        );
        assert_ne!(grid, text);
        assert!(!codes(&grid).contains(&e233), "{:?}", codes(&grid));
    }

    #[test]
    fn a_recorded_error_above_the_tolerance_is_w232() {
        let mut l = line();
        l["fit"]["propagation_error"] = json!([2e-3]);
        assert_eq!(
            codes(&model("0.15", 1e-6, "2s-dirk", l)),
            [("W232".into(), "components[1].fit".into())]
        );
    }

    #[test]
    fn a_function_that_is_not_passive_is_w233() {
        // P(0) = 2.9e5 / 2e5 = 1.45 > 1.
        let mut l = line();
        l["modes"][0]["propagation"] = json!({"poles_per_s": [-2.0e5], "residues_per_s": [2.9e5]});
        assert_eq!(
            codes(&model("0.15", 1e-6, "2s-dirk", l)),
            [("W233".into(), "components[1].modes".into())]
        );
        // Re Yc < 0 at low frequencies: Yc(0) = 2.5e-3 - 0.3/2e3 * 20.
        let mut l = line();
        l["modes"][0]["characteristic_admittance"]["residues_s_per_s"] = json!([-6.0, [-1.0, 0.5]]);
        let d = codes(&model("0.15", 1e-6, "2s-dirk", l));
        assert!(
            d.contains(&("W233".into(), "components[1].modes".into())),
            "{d:?}"
        );
    }

    #[test]
    fn fast_poles_under_the_trapezoidal_rule_are_w234() {
        // The pair has |p| = 2.06e5: |p| h = 2.06 at h = 10 us.
        let mut l = line();
        l["modes"][0]["travel_time_s"] = json!(1e-3);
        assert!(codes(&model("0.15", 1e-5, "2s-dirk", l.clone())).is_empty());
        assert_eq!(
            codes(&model("0.15", 1e-5, "trapezoidal", l)),
            [("W234".into(), "components[1].modes".into())]
        );
    }
}
