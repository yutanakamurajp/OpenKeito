//! The positive sequence of three phase quantities by delayed-signal
//! cancellation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{input_list, ControlSpec, Scope};
use crate::catalog::{control, p, ComponentInfo};
use crate::check::{positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::version::FormatVersion;

const SIGN: &str = "The block's name is the prefix of its output signals. <name>.a, <name>.b and <name>.c are the phase quantities of the positive sequence (the same unit as the inputs, phase a first); <name>.magnitude is their peak value and <name>.angle the angle of phase a (rad, in [-pi, pi]; 0 when the magnitude is 0), so that <name>.a = <name>.magnitude cos(<name>.angle). The angle is that of a pll that is locked on the input.";

/// More samples than this in the history of the quarter period cannot be
/// meant (the same limit as for `delay`).
const MAX_HISTORY_STEPS: f64 = 1e8;

/// The quarter period must hold at least this many time steps, or the linear
/// interpolation of the delayed signal is coarse (W241).
const COARSE_STEPS: f64 = 10.0;

/// W241: the quarter period of `f0` holds fewer than `COARSE_STEPS` time
/// steps of `h`. Also given for the block that a converter makes
/// (`pll_hold_angle`), at `path`.
pub(crate) fn coarse_step_warning(path: &str, name: &str, f0: f64, h: f64) -> Option<Diagnostic> {
    let quarter = 0.25 / f0;
    (positive(f0) && positive(h) && quarter < COARSE_STEPS * h).then(|| {
        Diagnostic::warning(
            "W241",
            path.to_string(),
            format!(
                "a quarter period of {name} ({:.4e} s at {f0} Hz) holds only {:.2} time steps",
                quarter,
                quarter / h
            ),
            format!(
                "The delayed signal is interpolated linearly, with an error that grows as \
                 the square of the step (2.8e-5 pu at 50 µs and 60 Hz with a negative sequence of 0.5 pu, about 7.4e-3 pu at 1 ms; none where the quarter period is a whole number of steps). Even then a coarse step resolves the transients after a step of the inputs badly. Use a time step of at most {:.4e} s (1/40 of a period), or accept \
                 the error.",
                1.0 / (40.0 * f0)
            ),
        )
    })
}

/// Positive sequence of three phase quantities by delayed-signal
/// cancellation (DSC): with s = alpha + j beta = 2/3 (a + e^{j 2 pi/3} b +
/// e^{j 4 pi/3} c) the vector of the inputs, the block gives
///
/// ```text
/// y(t) = (s(t) + j s(t - T/4)) / 2,   T = 1 / nominal_frequency_hz
/// ```
///
/// For a positive sequence at the nominal frequency, s(t - T/4) = -j s(t) and
/// y = s; a negative sequence has s(t - T/4) = j s(t) and gives 0, as do the
/// 5th, 7th, 17th and 19th harmonics (the 11th and 13th pass with a gain of
/// 1). The delayed vector is the one of the grid point at t - T/4, joined
/// linearly between grid points as in `delay` (second order in the time
/// step). Before t = 0 the vector is s(0) turned back at the nominal
/// frequency, s(-m h) = s(0) e^{-j 2 pi f0 m h}, so that a balanced steady
/// state is followed exactly from the first grid point; an unbalanced start
/// has an error for a quarter period.
///
/// For a quarter period after a step of the inputs the output is the mean of
/// the old and the new vector. The output depends on the inputs at the same
/// grid point: a loop of blocks must pass through a block with a state.
///
/// Outputs: `<name>.a`, `<name>.b`, `<name>.c`, `<name>.magnitude`,
/// `<name>.angle`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PositiveSequence {
    pub name: String,
    /// The signals of the phases [a, b, c].
    pub inputs: [String; 3],
    /// The frequency f0 for which the quarter period is T/4 = 1/(4 f0), in
    /// Hz. Must be > 0. It is the rated frequency, not the measured one.
    pub nominal_frequency_hz: f64,
}

impl ControlSpec for PositiveSequence {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "positive_sequence"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_23
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        input_list(&self.inputs)
    }
    fn outputs(&self) -> Vec<&str> {
        vec!["a", "b", "c", "magnitude", "angle"]
    }
    fn check(&self, p: &str, scope: &Scope, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        let f0 = self.nominal_frequency_hz;
        if !positive(f0) {
            range_error(
                d,
                p,
                name,
                "nominal_frequency_hz",
                f0,
                "Frequency must be > 0 Hz, for example 50 or 60: the rated frequency of the \
                 system.",
            );
            return;
        }
        let h = scope.time_step_s;
        if !positive(h) {
            return;
        }
        let quarter = 0.25 / f0;
        if quarter / h > MAX_HISTORY_STEPS {
            range_error(
                d,
                p,
                name,
                "nominal_frequency_hz",
                f0,
                "The block keeps one vector per time step over a quarter period: at most 1e8 time \
                 steps. Check the units (Hz).",
            );
        } else if let Some(w) =
            coarse_step_warning(&format!("{p}.nominal_frequency_hz"), name, f0, h)
        {
            d.push(w);
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "positive_sequence",
            category: "control",
            summary: "Positive sequence of three phase quantities by delayed-signal cancellation: y = (s(t) + j s(t - T/4)) / 2 with s = alpha + j beta and T = 1/nominal_frequency_hz (version 0.23). Outputs <name>.a, <name>.b, <name>.c (positive-sequence phase quantities), <name>.magnitude (peak value) and <name>.angle (rad, 0 when the magnitude is 0). Exact for the nominal frequency, 0 for the negative sequence and the 5th and 7th harmonics, 1 for the 11th and 13th; the history before t = 0 is the vector at t = 0 turned back at the nominal frequency.",
            sign_convention: SIGN,
            parameters: control(vec![
                p("inputs", "", true, "Three signal names [a, b, c]."),
                p("nominal_frequency_hz", "Hz", true, "Frequency f0 of the quarter-period delay T/4 = 1/(4 f0), > 0: the rated frequency."),
            ]),
            example: json!({"type": "positive_sequence", "name": "v_pos", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 60.0}),
        }
    }
}
