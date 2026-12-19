//! The blocks with a discrete state (format "0.14"): timer, flip-flop,
//! hysteresis, sample and hold, periodic sampler and derivative. They follow
//! the general definitions of these blocks (IEC 61131-3 for the timers and
//! bistables; a zero-order hold for the sampler; a backward difference for
//! the derivative), evaluated at the grid points of the run. A logical input
//! is true while it is >= 0.5; a logical output is 0 or 1.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{one_input, ControlSpec, Scope};
use crate::catalog::{control, p, ComponentInfo, SIGNAL};
use crate::check::{finite, order_error, positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::version::FormatVersion;

const SINCE: FormatVersion = FormatVersion::V0_14;

const LOGICAL: &str = "Name of the input signal; true while it is >= 0.5.";

/// A delay of fewer time steps than this that counts from the grid point
/// after its input changed, or that is rounded up to whole steps, is warned
/// of (W273): its error, up to one step, is then more than a tenth of it.
pub(crate) const SHORT_DELAY_STEPS: f64 = 10.0;

/// E130 unless `v` is 0 or 1.
fn zero_or_one(d: &mut Vec<Diagnostic>, p: &str, name: &str, field: &str, v: f64) {
    if v != 0.0 && v != 1.0 {
        range_error(d, p, name, field, v, "A logical output starts at 0 or 1.");
    }
}

/// What a timer does with its input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimerMode {
    /// 1 once the input has been true for delay_s without a break (default).
    #[default]
    OnDelay,
    /// 1 while the input is true and for delay_s after it last became false.
    OffDelay,
}

impl TimerMode {
    pub fn is_on_delay(&self) -> bool {
        *self == TimerMode::OnDelay
    }
}

/// Where a timer counts its delay from (format "0.16").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimerStart {
    /// From the first grid point at which the input has changed (default).
    #[default]
    Grid,
    /// With switching "interpolated", from the instant within a step at which
    /// the input changed: where the solver switches an element on a control
    /// signal (a gate) that the input changed with, or, where nothing
    /// switches, where the solver finds the change by the bisection of the
    /// preview that finds the instants of gates. An input that changes only
    /// at grid points counts from the grid point.
    Instant,
}

impl TimerStart {
    pub fn is_grid(&self) -> bool {
        *self == TimerStart::Grid
    }
}

/// Timer on a logical input (IEC 61131-3 TON and TOF). "on_delay": the
/// output is 1 at a grid point when the input has been true (>= 0.5) at every
/// grid point since a grid point at least delay_s earlier, otherwise 0; a
/// false input resets it at once. "off_delay": the output is 1 while the
/// input is true and until delay_s after the first grid point at which it is
/// false again. With switching "interpolated" the instant at which the time
/// runs out within a step drives a gate there; with `count_from` "instant"
/// the delay also starts at the instant within a step at which the input
/// changed (a dead time between two gates).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub name: String,
    pub input: String,
    /// The delay in seconds. Must be >= 0.
    pub delay_s: f64,
    /// "on_delay" (default) or "off_delay".
    #[serde(default, skip_serializing_if = "TimerMode::is_on_delay")]
    pub mode: TimerMode,
    /// "grid" (default) or "instant" (format "0.16"): where the delay starts
    /// when the input changes within a step.
    #[serde(default, skip_serializing_if = "TimerStart::is_grid")]
    pub count_from: TimerStart,
}

impl ControlSpec for Timer {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "timer"
    }
    fn since(&self) -> FormatVersion {
        if self.count_from.is_grid() {
            SINCE
        } else {
            FormatVersion::V0_16
        }
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        one_input(&self.input)
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        if !self.delay_s.is_finite() || self.delay_s < 0.0 {
            range_error(
                d,
                p,
                &self.name,
                "delay_s",
                self.delay_s,
                "The delay of a timer must be >= 0 s.",
            );
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "timer",
            category: "control",
            summary: "Timer on a logical input (true while >= 0.5), output 0 or 1. \"on_delay\": 1 once the input has been true at every grid point for at least delay_s, 0 as soon as it is false. \"off_delay\": 1 while the input is true and until delay_s after it became false. With switching \"interpolated\" the instant at which the delay runs out lies within the step.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("input", "", true, LOGICAL),
                p("delay_s", "s", true, "Delay, >= 0."),
                p("mode", "", false, "\"on_delay\" (default) or \"off_delay\"."),
                p("count_from", "", false, "\"grid\" (default): a change of the input within a step starts the delay at the next grid point. \"instant\" (format 0.16): with switching \"interpolated\", at the instant within the step at which the input changed (a dead time between gates; also where nothing switches at that instant, found as the instant of a gate is); an input that changes only at grid points counts from the grid point. A model with such a timer switches over the whole circuit (as with a latch). A timer that counts from grid points under \"interpolated\", whose input changes within steps and whose delay is shorter than 10 steps, gives warning W273."),
            ]),
            example: json!({"type": "timer", "name": "trip_uv", "input": "undervoltage", "delay_s": 0.3}),
        }
    }
}

/// Which input wins when both are true.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Dominant {
    /// Reset wins: the output is 0 (default; IEC 61131-3 RS).
    #[default]
    Reset,
    /// Set wins: the output is 1 (IEC 61131-3 SR).
    Set,
}

impl Dominant {
    pub fn is_reset(&self) -> bool {
        *self == Dominant::Reset
    }
}

/// Set-reset flip-flop (bistable, IEC 61131-3 RS and SR). At every grid
/// point: set true and reset false gives 1, reset true and set false gives 0,
/// both false keeps the output of the grid point before, both true gives
/// the `dominant` one. Without `reset` it is a latch: once set, 1 for the
/// rest of the run. `initial_output` is the output before t = 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlipFlop {
    pub name: String,
    /// Name of the signal that sets the output to 1 (true while >= 0.5).
    pub set: String,
    /// Name of the signal that resets the output to 0. None: a latch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
    /// "reset" (default) or "set": which wins when both are true.
    #[serde(default, skip_serializing_if = "Dominant::is_reset")]
    pub dominant: Dominant,
    /// Output before t = 0: 0 (default) or 1.
    #[serde(default)]
    pub initial_output: f64,
}

impl ControlSpec for FlipFlop {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "flip_flop"
    }
    fn since(&self) -> FormatVersion {
        SINCE
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        let mut v = vec![("set".to_string(), self.set.as_str())];
        if let Some(r) = &self.reset {
            v.push(("reset".to_string(), r.as_str()));
        }
        v
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        zero_or_one(d, p, &self.name, "initial_output", self.initial_output);
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "flip_flop",
            category: "control",
            summary: "Set-reset flip-flop, output 0 or 1 (inputs true while >= 0.5): set alone gives 1, reset alone 0, neither keeps the output of the grid point before, both give the dominant one (reset by default). Without reset it is a latch. initial_output is the output before t = 0.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("set", "", true, "Name of the signal that sets the output to 1 (true while >= 0.5)."),
                p("reset", "", false, "Name of the signal that resets the output to 0. None when omitted: a latch."),
                p("dominant", "", false, "\"reset\" (default) or \"set\": which wins when both are true."),
                p("initial_output", "", false, "Output before t = 0: 0 (default) or 1."),
            ]),
            example: json!({"type": "flip_flop", "name": "tripped", "set": "trip", "reset": "reclose", "initial_output": 0.0}),
        }
    }
}

/// Two-threshold switch (hysteresis, Schmitt trigger): the output becomes
/// 1 when the input is above `upper`, 0 when it is below `lower`, and keeps
/// its value of the grid point before in between. `initial_output` is the
/// output before t = 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hysteresis {
    pub name: String,
    pub input: String,
    /// The output turns 0 when the input is below this.
    pub lower: f64,
    /// The output turns 1 when the input is above this. Must be greater than
    /// lower.
    pub upper: f64,
    /// Output before t = 0: 0 (default) or 1.
    #[serde(default)]
    pub initial_output: f64,
}

impl ControlSpec for Hysteresis {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "hysteresis"
    }
    fn since(&self) -> FormatVersion {
        SINCE
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        one_input(&self.input)
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        finite(d, p, name, "lower", self.lower);
        finite(d, p, name, "upper", self.upper);
        if self.lower.is_finite() && self.upper.is_finite() && self.upper <= self.lower {
            order_error(
                d,
                format!("{p}.upper"),
                format!(
                    "upper ({}) of \"{name}\" is not greater than lower ({})",
                    self.upper, self.lower
                ),
                "Use upper > lower: the output turns 1 above upper and 0 below lower. For one \
                 threshold, use a comparator.",
            );
        }
        zero_or_one(d, p, name, "initial_output", self.initial_output);
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "hysteresis",
            category: "control",
            summary: "Two-threshold switch, output 0 or 1: 1 when the input is above upper, 0 when it is below lower, unchanged in between. initial_output is the output before t = 0.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("input", "", true, "Name of the input signal."),
                p("lower", "", true, "The output turns 0 below this."),
                p("upper", "", true, "The output turns 1 above this, > lower."),
                p("initial_output", "", false, "Output before t = 0: 0 (default) or 1."),
            ]),
            example: json!({"type": "hysteresis", "name": "fault_mode", "input": "v_low", "lower": -0.9, "upper": -0.85, "initial_output": 0.0}),
        }
    }
}

/// Track and hold: the output is the input while `hold` is false (< 0.5).
/// At the first grid point at which `hold` is true the output takes the
/// input there and keeps it while `hold` stays true. With `hold` true at
/// t = 0 it keeps `initial_output`, or the input at t = 0 when that is
/// omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SampleHold {
    pub name: String,
    pub input: String,
    /// Name of the signal that holds the output while it is >= 0.5.
    pub hold: String,
    /// Output kept when `hold` is true at t = 0. When omitted: the input at
    /// t = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_output: Option<f64>,
}

impl ControlSpec for SampleHold {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "sample_hold"
    }
    fn since(&self) -> FormatVersion {
        SINCE
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        vec![
            ("input".to_string(), self.input.as_str()),
            ("hold".to_string(), self.hold.as_str()),
        ]
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        if let Some(v) = self.initial_output {
            finite(d, p, &self.name, "initial_output", v);
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "sample_hold",
            category: "control",
            summary: "Track and hold: output = input while hold is false (< 0.5); at the first grid point at which hold is true the output takes the input there and keeps it while hold stays true.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("input", "", true, "Name of the input signal."),
                p("hold", "", true, "Name of the signal that holds the output while >= 0.5."),
                p("initial_output", "", false, "Output kept when hold is true at t = 0. When omitted: the input at t = 0."),
            ]),
            example: json!({"type": "sample_hold", "name": "i_at_trip", "input": "i_line", "hold": "tripped", "initial_output": 0.0}),
        }
    }
}

/// Periodic sampler with a zero-order hold. The sampling instants are
/// offset_s + n period_s (n = 0, 1, ...); at a grid point the output is the
/// input at the last instant at or before it, the input taken in a straight
/// line between the grid points around the instant (exact at an instant on
/// a grid point). Before the first instant the output is initial_output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sampler {
    pub name: String,
    pub input: String,
    /// Sampling period in seconds. Must be > 0.
    pub period_s: f64,
    /// Time of the first sample in seconds (the phase of the sampling).
    /// Must be >= 0. Default 0.
    #[serde(default)]
    pub offset_s: f64,
    /// Output before the first sample. Default 0.
    #[serde(default)]
    pub initial_output: f64,
}

impl ControlSpec for Sampler {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "sampler"
    }
    fn since(&self) -> FormatVersion {
        SINCE
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        one_input(&self.input)
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        if !positive(self.period_s) {
            range_error(
                d,
                p,
                name,
                "period_s",
                self.period_s,
                "The sampling period must be > 0 s.",
            );
        }
        if !self.offset_s.is_finite() || self.offset_s < 0.0 {
            range_error(
                d,
                p,
                name,
                "offset_s",
                self.offset_s,
                "The time of the first sample must be >= 0 s.",
            );
        }
        finite(d, p, name, "initial_output", self.initial_output);
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "sampler",
            category: "control",
            summary: "Periodic sampler with zero-order hold: the samples are taken at offset_s + n period_s; at a grid point the output is the input at the last sampling instant at or before it (interpolated linearly between grid points). initial_output before the first sample.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("input", "", true, "Name of the input signal."),
                p("period_s", "s", true, "Sampling period, > 0."),
                p("offset_s", "s", false, "Time of the first sample, >= 0. Default 0."),
                p("initial_output", "", false, "Output before the first sample. Default 0."),
            ]),
            example: json!({"type": "sampler", "name": "v_sampled", "input": "v_meas", "period_s": 0.000625, "offset_s": 0.0, "initial_output": 0.0}),
        }
    }
}

/// Time derivative by a backward difference: at a grid point, (input now -
/// input at the grid point before) / time_step_s. It is exact for an input
/// that changes linearly, and for a smooth input it is the derivative half
/// a step earlier, within a term of the order of the square of the step.
/// The output at t = 0 is initial_output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Derivative {
    pub name: String,
    pub input: String,
    /// Output at t = 0. Default 0.
    #[serde(default)]
    pub initial_output: f64,
}

impl ControlSpec for Derivative {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "derivative"
    }
    fn since(&self) -> FormatVersion {
        SINCE
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        one_input(&self.input)
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        finite(d, p, &self.name, "initial_output", self.initial_output);
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "derivative",
            category: "control",
            summary: "Time derivative by a backward difference: (input - input at the grid point before) / time_step_s. Exact for a ramp; for a smooth input, the derivative half a step earlier. initial_output at t = 0.",
            sign_convention: SIGNAL,
            parameters: control(vec![
                p("input", "", true, "Name of the input signal."),
                p("initial_output", "", false, "Output at t = 0. Default 0."),
            ]),
            example: json!({"type": "derivative", "name": "di_dt", "input": "i_arc", "initial_output": 0.0}),
        }
    }
}
