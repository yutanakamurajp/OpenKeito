//! Switching components: the switch (one phase and three), the diode, the
//! switch driven by a control signal, the thyristor and the fault.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::three_phase::{BusRef, Phase, PHASES};
use super::{Branch, ComponentInitialization, ComponentSpec, SteadyState};
use crate::catalog::{self, p, resistances, with, ComponentInfo, BUS, COMMON_SIGN, TWO_STATE};
use crate::check::{bus_ref as bus, order_error, positive, range_error, same_node as same};
use crate::diagnostic::Diagnostic;
use crate::model::GROUND;
use crate::version::FormatVersion;

/// Switch commanded by times or by a control signal (`command`, format
/// `"0.16"`): ideal by default (0 ohm closed, open circuit when open), or
/// with finite `on_resistance_ohm` and/or `off_resistance_ohm` (format
/// `"0.13"`). It opens at the first current zero after the command unless
/// `open_at_current_zero` is false, and closes at the command, or with
/// `close_at_voltage_zero` (format `"0.16"`) at the first zero of the
/// voltage across it after the command.
///
/// A switching action takes effect at the first time grid point at or after
/// its time, right after the output of that grid point; with
/// `simulation.switching` = "interpolated", at its time within the step, and
/// a current or voltage zero at its instant within the step. The signal
/// `command` is read like the gate of a controlled switch: at grid points,
/// and with "interpolated" at the instant within a step at which its preview
/// crosses 0.5.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    pub name: String,
    pub nodes: [String; 2],
    /// State at t = 0 before any action. Default false (open).
    #[serde(default)]
    pub initially_closed: bool,
    /// Time of the closing action in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_time_s: Option<f64>,
    /// Time of the opening command in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_time_s: Option<f64>,
    /// When true (default), the switch opens at the first grid point after
    /// the opening command at which its current has crossed zero. When false
    /// it opens at the command, chopping the current.
    #[serde(default = "default_true")]
    pub open_at_current_zero: bool,
    /// Name of a control signal that commands the switch: closed while it
    /// is at least 0.5, open while it is below. Not together with `close_time_s` or
    /// `open_time_s`; `initially_closed` is the state before the first grid
    /// point and in the steady-state initialization. Added in format
    /// `"0.16"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// When true, a closing command waits for the first zero of the voltage
    /// across the switch, V(nodes[0]) - V(nodes[1]) (a sign change since the
    /// command, or a voltage below 1e-9 of its peak since the switch opened).
    /// Default false: the switch closes at the command. Added in format
    /// `"0.16"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub close_at_voltage_zero: bool,
    /// Resistance while closed, in ohm (>= 0). Default 0 (ideal short circuit).
    /// Added in format `"0.13"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_resistance_ohm: Option<f64>,
    /// Resistance while open, in ohm (> on_resistance_ohm, finite). Omit for
    /// an ideal open circuit (infinite resistance). Added in format `"0.13"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_resistance_ohm: Option<f64>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl Switch {
    /// The state the switch is commanded to at time `t`: the last of its
    /// actions at or before `t` (the opening when both are at one time),
    /// `initially_closed` before them. A switch commanded by a signal is
    /// taken in `initially_closed` (the signal is known only in the run).
    pub fn commanded_closed(&self, t: f64) -> bool {
        let mut events = [(self.close_time_s, true), (self.open_time_s, false)];
        events.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut state = self.initially_closed;
        for (time, closed) in events {
            if time.is_some_and(|time| time <= t) {
                state = closed;
            }
        }
        state
    }
}

impl ComponentSpec for Switch {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "switch"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_1
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn conductance(&self, _h: f64) -> Option<f64> {
        self.on_resistance_ohm.filter(|r| *r > 0.0).map(|r| 1.0 / r)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let s = self;
        if s.command.is_some() {
            if let Some(field) = [
                ("close_time_s", s.close_time_s),
                ("open_time_s", s.open_time_s),
            ]
            .into_iter()
            .find_map(|(f, t)| t.is_some().then_some(f))
            {
                d.push(Diagnostic::error(
                    "E270",
                    format!("{p}.{field}"),
                    format!("\"{}\" has both a command signal and {field}", s.name),
                    "Command a switch by times or by a signal, not both: remove close_time_s and open_time_s, or command.",
                ));
            }
        }
        for (field, t) in [
            ("close_time_s", s.close_time_s),
            ("open_time_s", s.open_time_s),
        ] {
            if let Some(t) = t {
                if !t.is_finite() || t < 0.0 {
                    range_error(d, p, &s.name, field, t, "Switching times must be >= 0 s.");
                }
            }
        }
        if let (Some(a), Some(b)) = (s.close_time_s, s.open_time_s) {
            if a == b {
                d.push(Diagnostic::error(
                    "E131",
                    format!("{p}.open_time_s"),
                    format!(
                        "close_time_s and open_time_s of \"{}\" are both {a}",
                        s.name
                    ),
                    "Use different times for closing and opening.",
                ));
            }
        }
        let on_ok = match s.on_resistance_ohm {
            Some(on) if !on.is_finite() || on < 0.0 || (on > 0.0 && !(1.0 / on).is_finite()) => {
                range_error(
                    d,
                    p,
                    &s.name,
                    "on_resistance_ohm",
                    on,
                    "The closed resistance must be finite, >= 0, and (if > 0) large enough for a finite conductance (default 0, ideal short circuit).",
                );
                false
            }
            _ => true,
        };
        if let Some(off) = s.off_resistance_ohm {
            if !positive(off) || !(1.0 / off).is_finite() {
                range_error(
                    d,
                    p,
                    &s.name,
                    "off_resistance_ohm",
                    off,
                    "The open resistance must be > 0, finite, and large enough for a finite conductance (omit for an ideal open circuit).",
                );
            } else if on_ok {
                let on = s.on_resistance_ohm.unwrap_or(0.0);
                if off <= on {
                    d.push(Diagnostic::error(
                        "E132",
                        format!("{p}.off_resistance_ohm"),
                        format!(
                            "off_resistance_ohm ({off}) of \"{}\" is not greater than on_resistance_ohm ({on})",
                            s.name
                        ),
                        "The open resistance must be greater than the closed one (or omit off_resistance_ohm for an ideal open circuit).",
                    ));
                }
            }
        }
    }
    // Closed: ideal branch when on_resistance_ohm is 0 (default), conductance
    // when > 0. Open: conductance when off_resistance_ohm is given, no branch
    // otherwise.
    fn branches(&self, t: f64) -> Vec<Branch> {
        let [a, b] = &self.nodes;
        if self.commanded_closed(t) {
            if self.on_resistance_ohm.is_some_and(|r| r > 0.0) {
                vec![Branch::Conductance(a.clone(), b.clone())]
            } else {
                vec![Branch::Voltage(a.clone(), b.clone())]
            }
        } else if self.off_resistance_ohm.is_some() {
            vec![Branch::Conductance(a.clone(), b.clone())]
        } else {
            Vec::new()
        }
    }
    fn switching_times(&self) -> Vec<f64> {
        let times = self.close_time_s.into_iter().chain(self.open_time_s);
        times.collect()
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        self.command
            .iter()
            .map(|c| ("command", c.as_str()))
            .collect()
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "switch",
            category: "circuit",
            summary: "Switch (circuit breaker) commanded by times or, from format 0.16, by a control signal (ideal by default: 0 ohm closed, open circuit when open; optional on_resistance_ohm and off_resistance_ohm from format 0.13). It opens at the first current zero after the command (open_at_current_zero) and closes at the command, or at the first zero of its voltage (close_at_voltage_zero, format 0.16). An action takes effect at the first time grid point at or after its time, right after the output of that grid point; with switching \"interpolated\" at its instant within the step.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("initially_closed", "", false, "State at t = 0. Default false."),
                p("close_time_s", "s", false, "Time of the closing action."),
                p("open_time_s", "s", false, "Time of the opening command."),
                p(
                    "open_at_current_zero",
                    "",
                    false,
                    "true (default): open at the first current zero after the command (the first grid point after it, or its instant within the step with switching \"interpolated\"). false: open at the command.",
                ),
                p(
                    "command",
                    "",
                    false,
                    "Name of a control signal: closed while >= 0.5, open while below (read as the gate of a controlled switch). Not with close_time_s or open_time_s (E270); initially_closed is the state in the steady-state initialization. Format 0.16.",
                ),
                p(
                    "close_at_voltage_zero",
                    "",
                    false,
                    "true: a closing command waits for the first zero of the voltage across the switch (synchronous closing). Default false: close at the command. Format 0.16.",
                ),
                p(
                    "on_resistance_ohm",
                    "ohm",
                    false,
                    "Resistance while closed, >= 0. Default 0 (ideal short circuit). Format 0.13.",
                ),
                p(
                    "off_resistance_ohm",
                    "ohm",
                    false,
                    "Resistance while open, > on_resistance_ohm and finite. Omit for an ideal open circuit. Format 0.13.",
                ),
            ]),
            example: json!({"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": false, "close_time_s": 0.001, "open_time_s": 0.05, "open_at_current_zero": true}),
        }
    }
}

/// Three-phase switch (circuit breaker) between two buses (format
/// `"0.16"`): one `switch` per phase, `<name>.a` etc. from `buses[0].p` to
/// `buses[1].p`, all with the fields below. Each phase opens at its own
/// current zero and, with `close_at_voltage_zero`, closes at the zero of its
/// own voltage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseSwitch {
    pub name: String,
    /// [from, to]: each a bus or three node names.
    pub buses: [BusRef; 2],
    /// State at t = 0 before any action. Default false (open).
    #[serde(default)]
    pub initially_closed: bool,
    /// Time of the closing command in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_time_s: Option<f64>,
    /// Time of the opening command in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_time_s: Option<f64>,
    /// As `switch.open_at_current_zero`, for each phase. Default true.
    #[serde(default = "default_true")]
    pub open_at_current_zero: bool,
    /// As `switch.command`: a control signal that commands all three phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// As `switch.close_at_voltage_zero`, for each phase. Default false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub close_at_voltage_zero: bool,
    /// As `switch.on_resistance_ohm`. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_resistance_ohm: Option<f64>,
    /// As `switch.off_resistance_ohm`. Default: an ideal open circuit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_resistance_ohm: Option<f64>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ThreePhaseSwitch {
    /// The `switch` of each phase, `<name>.a` to `<name>.c`, as the solver
    /// builds them.
    pub fn phases(&self) -> [Switch; 3] {
        let (from, to) = (self.buses[0].nodes(), self.buses[1].nodes());
        let mut k = 0;
        [0, 1, 2].map(|_| {
            let s = Switch {
                name: format!("{}.{}", self.name, PHASES[k]),
                nodes: [from[k].clone(), to[k].clone()],
                ..self.like_a_switch()
            };
            k += 1;
            s
        })
    }

    /// One switch with the name and parameters of this one (for the checks
    /// of the parameters and the catalog of what a phase is).
    fn like_a_switch(&self) -> Switch {
        Switch {
            name: self.name.clone(),
            nodes: [String::new(), String::new()],
            initially_closed: self.initially_closed,
            close_time_s: self.close_time_s,
            open_time_s: self.open_time_s,
            open_at_current_zero: self.open_at_current_zero,
            command: self.command.clone(),
            close_at_voltage_zero: self.close_at_voltage_zero,
            on_resistance_ohm: self.on_resistance_ohm,
            off_resistance_ohm: self.off_resistance_ohm,
            initialization: self.initialization,
        }
    }
}

impl ComponentSpec for ThreePhaseSwitch {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "three_phase_switch"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_16
    }
    fn node_names(&self) -> Vec<String> {
        self.buses.iter().flat_map(BusRef::nodes).collect()
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        super::three_phase::series_terminals(&self.buses)
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        for (k, b) in self.buses.iter().enumerate() {
            bus(d, b, format!("{p}.buses[{k}]"));
        }
        let [a, b] = [self.buses[0].nodes(), self.buses[1].nodes()];
        if let Some(k) = (0..3).find(|&k| a[k] == b[k]) {
            same(
                d,
                format!("{p}.buses[1]"),
                format!(
                    "phase {} of \"{}\" connects node \"{}\" to itself",
                    PHASES[k], self.name, a[k]
                ),
            );
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        self.like_a_switch().check_parameters(p, d);
    }
    fn connections(&self) -> Vec<(String, String)> {
        super::three_phase::phase_pairs(&self.buses)
    }
    fn branches(&self, t: f64) -> Vec<Branch> {
        self.phases().iter().flat_map(|s| s.branches(t)).collect()
    }
    fn switching_times(&self) -> Vec<f64> {
        self.like_a_switch().switching_times()
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        self.command
            .iter()
            .map(|c| ("command", c.as_str()))
            .collect()
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "three_phase_switch",
            category: "circuit",
            summary: "Three-phase switch (circuit breaker) between two buses (format 0.16): one switch per phase, <name>.a to <name>.c, with the fields of switch. Each phase opens at its own current zero after the command and, with close_at_voltage_zero, closes at the zero of its own voltage.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from buses[0] to buses[1]; branch voltages U(<name>.a) are V(buses[0].p) - V(buses[1].p). Events are named <name>.a etc.",
            parameters: vec![
                catalog::name(),
                p("buses", "", true, "[from, to]; each a bus or three node names. See bus."),
                p("initially_closed", "", false, "State at t = 0. Default false."),
                p("close_time_s", "s", false, "Time of the closing command."),
                p("open_time_s", "s", false, "Time of the opening command."),
                p("command", "", false, "Name of a control signal: closed while >= 0.5, open while below; commands all three phases. Not with close_time_s or open_time_s (E270)."),
                p("open_at_current_zero", "", false, "true (default): each phase opens at its first current zero after the command. false: at the command."),
                p("close_at_voltage_zero", "", false, "true: each phase closes at the first zero of its voltage after the closing command (synchronous closing). Default false."),
                p("on_resistance_ohm", "ohm", false, "Resistance while closed, >= 0. Default 0 (ideal short circuit)."),
                p("off_resistance_ohm", "ohm", false, "Resistance while open, > on_resistance_ohm and finite. Omit for an ideal open circuit."),
            ],
            example: json!({"type": "three_phase_switch", "name": "CB1", "buses": ["b1", "b2"], "initially_closed": true, "open_time_s": 0.05, "close_time_s": 0.1, "open_at_current_zero": true, "close_at_voltage_zero": true}),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Default conducting resistance of a diode or controlled switch, in ohm.
pub const DEFAULT_ON_RESISTANCE_OHM: f64 = 1e-3;
/// Default blocking resistance of a diode or controlled switch, in ohm.
pub const DEFAULT_OFF_RESISTANCE_OHM: f64 = 1e6;

/// A resistance of a diode or controlled switch: its value in ohm, and
/// whether the model gives it or leaves it to the default. In JSON it is a
/// number, as before; a model that writes the default value has given it.
/// The run warns when an element with a default resistance blocks more
/// than one device can (W271).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwoStateResistance {
    ohm: f64,
    given: bool,
}

impl TwoStateResistance {
    /// A value that the model gives.
    pub fn given(ohm: f64) -> Self {
        TwoStateResistance { ohm, given: true }
    }

    /// The value in ohm.
    pub fn ohm(self) -> f64 {
        self.ohm
    }

    /// True when the model does not give the value.
    pub fn is_default(self) -> bool {
        !self.given
    }
}

impl PartialEq<f64> for TwoStateResistance {
    fn eq(&self, other: &f64) -> bool {
        self.ohm == *other
    }
}

impl Serialize for TwoStateResistance {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.ohm)
    }
}

impl<'de> Deserialize<'de> for TwoStateResistance {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        f64::deserialize(deserializer).map(TwoStateResistance::given)
    }
}

pub fn default_on_resistance() -> TwoStateResistance {
    TwoStateResistance {
        ohm: DEFAULT_ON_RESISTANCE_OHM,
        given: false,
    }
}

pub fn default_off_resistance() -> TwoStateResistance {
    TwoStateResistance {
        ohm: DEFAULT_OFF_RESISTANCE_OHM,
        given: false,
    }
}

/// Diode, modelled as a resistor with two values: `on_resistance_ohm` while
/// conducting and `off_resistance_ohm` while blocking. `nodes` is
/// [anode, cathode], so the forward current is a positive branch current.
///
/// A blocking diode turns on when its voltage is positive, a conducting one
/// turns off when its current is negative. The states are chosen so that
/// they hold at the end of every time step, and a change takes effect from
/// the start of that step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Diode {
    pub name: String,
    /// [anode, cathode].
    pub nodes: [String; 2],
    /// Resistance while conducting, in ohm. Must be > 0. Default 1e-3.
    #[serde(default = "default_on_resistance")]
    #[schemars(with = "f64")]
    pub on_resistance_ohm: TwoStateResistance,
    /// Resistance while blocking, in ohm. Must be greater than
    /// on_resistance_ohm. Default 1e6.
    #[serde(default = "default_off_resistance")]
    #[schemars(with = "f64")]
    pub off_resistance_ohm: TwoStateResistance,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for Diode {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "diode"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_2
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn conductance(&self, _h: f64) -> Option<f64> {
        Some(1.0 / self.on_resistance_ohm.ohm())
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_resistances(
            &self.name,
            self.on_resistance_ohm.ohm(),
            self.off_resistance_ohm.ohm(),
            p,
            d,
        );
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::NoPhasor
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "diode",
            category: "circuit",
            summary: "Diode as a resistor with two values. It turns on when its voltage is positive and off when its current is negative; the states are chosen so that they hold at the end of every time step, and a change takes effect from the start of that step.",
            sign_convention: "nodes is [anode, cathode]; the forward current is a positive branch current. The element is a resistor of on_resistance_ohm or off_resistance_ohm.",
            parameters: with(resistances()),
            example: json!({"type": "diode", "name": "D1", "nodes": ["gnd", "sw"], "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
        }
    }
}

/// Switch driven by a control signal; it conducts in both directions while
/// on. Modelled as a resistor with two values, like the diode.
///
/// The switch is on while its gate signal is >= 0.5. The signal computed at
/// a grid point decides the state over the following time step. Before the
/// first step the switch is off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlledSwitch {
    pub name: String,
    pub nodes: [String; 2],
    /// Name of the control signal that drives the switch.
    pub gate: String,
    /// Resistance while on, in ohm. Must be > 0. Default 1e-3.
    #[serde(default = "default_on_resistance")]
    #[schemars(with = "f64")]
    pub on_resistance_ohm: TwoStateResistance,
    /// Resistance while off, in ohm. Must be greater than on_resistance_ohm.
    /// Default 1e6.
    #[serde(default = "default_off_resistance")]
    #[schemars(with = "f64")]
    pub off_resistance_ohm: TwoStateResistance,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for ControlledSwitch {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "controlled_switch"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_2
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn conductance(&self, _h: f64) -> Option<f64> {
        Some(1.0 / self.on_resistance_ohm.ohm())
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_resistances(
            &self.name,
            self.on_resistance_ohm.ohm(),
            self.off_resistance_ohm.ohm(),
            p,
            d,
        );
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        vec![("gate", self.gate.as_str())]
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::NoPhasor
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "controlled_switch",
            category: "circuit",
            summary: "Switch driven by a control signal, conducting in both directions while on (gate signal >= 0.5). The signal at a grid point decides the state over the next time step; before the first step the switch is off.",
            sign_convention: TWO_STATE,
            parameters: with({
                let mut v = vec![p("gate", "", true, "Name of the control signal (a control block) that drives the switch.")];
                v.extend(resistances());
                v
            }),
            example: json!({"type": "controlled_switch", "name": "S1", "nodes": ["n1", "sw"], "gate": "pwm", "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
        }
    }
}

/// Thyristor: a diode that turns on only while its gate signal fires it.
/// Modelled as a resistor with two values, like the diode. `nodes` is
/// [anode, cathode], so the forward current is a positive branch current.
///
/// A blocking thyristor turns on when its voltage is positive while the
/// gate signal is >= 0.5; a gate that fires during a reverse voltage turns
/// it on when the voltage becomes positive, if the gate still fires it
/// then. A conducting thyristor stays on, whatever the gate, until its
/// current is negative (as a diode). The signal computed at a grid point
/// fires the thyristor over the following time step; with
/// `simulation.switching` = "interpolated" the instant at which the gate
/// starts or stops firing is placed within the step.
///
/// With `turn_off_time_s` t_q > 0 (format "0.14"), a thyristor whose current
/// has just fallen to zero cannot block a forward voltage at once: a forward
/// voltage within t_q after the instant it stopped conducting turns it on
/// again, whatever the gate (a commutation failure). After t_q it needs its
/// gate again. No holding current and no reverse recovery current.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Thyristor {
    pub name: String,
    /// [anode, cathode].
    pub nodes: [String; 2],
    /// Name of the control signal that fires the thyristor (>= 0.5).
    pub gate: String,
    /// Resistance while conducting, in ohm. Must be > 0. Default 1e-3.
    #[serde(default = "default_on_resistance")]
    #[schemars(with = "f64")]
    pub on_resistance_ohm: TwoStateResistance,
    /// Resistance while blocking, in ohm. Must be greater than
    /// on_resistance_ohm. Default 1e6.
    #[serde(default = "default_off_resistance")]
    #[schemars(with = "f64")]
    pub off_resistance_ohm: TwoStateResistance,
    /// Turn-off time t_q in seconds (>= 0, format "0.14"): a forward voltage
    /// within t_q after the thyristor stopped conducting turns it on again,
    /// whatever the gate. 0 when omitted (it blocks at once).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_off_time_s: Option<f64>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl Thyristor {
    /// The turn-off time in seconds, 0 when omitted.
    pub fn turn_off_time(&self) -> f64 {
        self.turn_off_time_s.unwrap_or(0.0)
    }
}

impl ComponentSpec for Thyristor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "thyristor"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_9
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn conductance(&self, _h: f64) -> Option<f64> {
        Some(1.0 / self.on_resistance_ohm.ohm())
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_resistances(
            &self.name,
            self.on_resistance_ohm.ohm(),
            self.off_resistance_ohm.ohm(),
            p,
            d,
        );
        if let Some(t) = self.turn_off_time_s {
            if !t.is_finite() || t < 0.0 {
                range_error(
                    d,
                    p,
                    &self.name,
                    "turn_off_time_s",
                    t,
                    "The turn-off time must be >= 0 s (0 or omitted: the thyristor blocks a \
                     forward voltage at once after its current fell to zero).",
                );
            }
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        vec![("gate", self.gate.as_str())]
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::NoPhasor
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "thyristor",
            category: "circuit",
            summary: "Thyristor as a resistor with two values: a diode that turns on only while its gate signal is >= 0.5. It turns on when its voltage is positive and the gate fires it, and stays on, whatever the gate, until its current is negative. The signal at a grid point fires it over the next time step; with switching \"interpolated\" the instant at which the gate starts or stops firing lies within the step. With turn_off_time_s t_q (version 0.14), a forward voltage within t_q after it stopped conducting turns it on again whatever the gate (commutation failure). No holding current.",
            sign_convention: "nodes is [anode, cathode]; the forward current is a positive branch current. The element is a resistor of on_resistance_ohm or off_resistance_ohm.",
            parameters: with({
                let mut v = vec![p("gate", "", true, "Name of the control signal (a control block) that fires the thyristor while >= 0.5.")];
                v.extend(resistances());
                v.push(p("turn_off_time_s", "s", false, "Turn-off time t_q, >= 0 (version 0.14): a forward voltage within t_q after the thyristor stopped conducting turns it on again, whatever the gate. 0 when omitted."));
                v
            }),
            example: json!({"type": "thyristor", "name": "T1", "nodes": ["n1", "sw"], "gate": "fire", "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
        }
    }
}

/// The two resistances of a diode, controlled switch or thyristor.
pub(super) fn check_resistances(name: &str, on: f64, off: f64, p: &str, d: &mut Vec<Diagnostic>) {
    let mut range =
        |field: &str, value: f64, what: &str| range_error(d, p, name, field, value, what);
    if !positive(on) {
        range(
            "on_resistance_ohm",
            on,
            "The conducting resistance must be > 0 (default 1e-3). An ideal 0 ohm would make \
             the equations singular when a conducting diode and a switch short a source.",
        );
    }
    if !positive(off) {
        range(
            "off_resistance_ohm",
            off,
            "The blocking resistance must be > 0 and finite (default 1e6).",
        );
    }
    if positive(on) && positive(off) && off <= on {
        d.push(Diagnostic::error(
            "E132",
            format!("{p}.off_resistance_ohm"),
            format!(
                "off_resistance_ohm ({off}) of \"{name}\" is not greater than on_resistance_ohm ({on})"
            ),
            "The blocking resistance must be greater than the conducting one, \
             typically by many orders (defaults 1e6 and 1e-3).",
        ));
    }
}

/// A fault on a bus: each phase in `phases` is connected to the fault point
/// through `fault_resistance_ohm`; with `ground`, the fault point is
/// connected to gnd through `ground_resistance_ohm`. The fault starts in all
/// phases at the first grid point at or after start_time_s (right after its
/// output, as a switch). After clear_time_s each phase opens at the first
/// grid point at which its own current has crossed zero (or at once, with
/// clear_at_current_zero false).
///
/// Currents: I(<name>.a) etc. from the bus into the fault, and with ground
/// I(<name>.g) from the fault point to gnd.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub name: String,
    pub bus: BusRef,
    /// Faulted phases, such as ["a"] (with ground: single line to ground),
    /// ["b", "c"] (line to line, or double line to ground) or ["a", "b", "c"].
    pub phases: Vec<Phase>,
    /// Whether the fault point is connected to ground. Default false.
    #[serde(default)]
    pub ground: bool,
    /// Resistance between each faulted phase and the fault point, in ohm
    /// (at least 0). Default 0.
    #[serde(default)]
    pub fault_resistance_ohm: f64,
    /// Resistance between the fault point and gnd, in ohm, >= 0. Default 0.
    #[serde(default)]
    pub ground_resistance_ohm: f64,
    /// Time at which the fault starts, in seconds, >= 0.
    pub start_time_s: f64,
    /// Time of the clearing command, in seconds, after start_time_s. The
    /// fault stays when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_time_s: Option<f64>,
    /// true (default): each phase opens at its first current zero after
    /// the command. false: all phases open at the command.
    #[serde(default = "default_true")]
    pub clear_at_current_zero: bool,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for Fault {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        let phases = self.phases.iter().map(|ph| format!(".{}", ph.as_str()));
        Some(
            phases
                .chain(self.ground.then(|| ".g".to_string()))
                .collect(),
        )
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "fault"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_3
    }
    fn node_names(&self) -> Vec<String> {
        let nodes = self.bus.nodes();
        self.phases
            .iter()
            .map(|p| nodes[p.index()].clone())
            .collect()
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        let phases: Vec<usize> = self.phases.iter().map(|p| p.index()).collect();
        let mut v = vec![super::Terminal::bus("bus", &self.bus).only(&phases)];
        // The fault point of a fault to ground: at gnd inside the component.
        if self.ground {
            v.push(super::Terminal::node("ground", GROUND));
        }
        v
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let (f, name) = (self, self.name.as_str());
        bus(d, &f.bus, format!("{p}.bus"));
        if f.bus == BusRef::Bus(GROUND.into()) {
            d.push(Diagnostic::error(
                "E124",
                format!("{p}.bus"),
                format!("fault \"{name}\" is on gnd"),
                "Name the bus whose phases are faulted.",
            ));
        } else {
            // The nodes of the faulted phases, each phase once.
            let nodes = f.bus.nodes();
            let mut faulted: Vec<&str> = Vec::new();
            let mut seen = [false; 3];
            for ph in &f.phases {
                if !std::mem::replace(&mut seen[ph.index()], true) {
                    faulted.push(nodes[ph.index()].as_str());
                }
            }
            let distinct: BTreeSet<&str> = faulted.iter().copied().collect();
            if faulted.contains(&GROUND) {
                same(
                    d,
                    format!("{p}.bus"),
                    format!("a faulted phase of \"{name}\" is the node \"gnd\""),
                );
            } else if distinct.len() < faulted.len() {
                same(
                    d,
                    format!("{p}.bus"),
                    format!(
                        "the faulted phases of \"{name}\" are not different nodes: {}",
                        faulted.join(", ")
                    ),
                );
            }
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let (f, name) = (self, self.name.as_str());
        let non_negative = |d: &mut Vec<Diagnostic>, field: &str, v: f64| {
            if !v.is_finite() || v < 0.0 {
                range_error(d, p, name, field, v, "Use a finite value >= 0.");
            }
        };
        let mut seen = [false; 3];
        for (k, ph) in f.phases.iter().enumerate() {
            if std::mem::replace(&mut seen[ph.index()], true) {
                d.push(Diagnostic::error(
                    "E138",
                    format!("{p}.phases[{k}]"),
                    format!("phase {} of \"{name}\" is listed twice", ph.as_str()),
                    "List each faulted phase once.",
                ));
            }
        }
        if f.phases.is_empty() || (f.phases.len() == 1 && !f.ground) {
            d.push(Diagnostic::error(
                "E138",
                format!("{p}.phases"),
                format!(
                    "fault \"{name}\" has {} phase(s) and no ground: nothing is short-circuited",
                    f.phases.len()
                ),
                "A single phase needs \"ground\": true (single line to ground). A fault between \
             phases lists two or three phases.",
            ));
        }
        non_negative(d, "fault_resistance_ohm", f.fault_resistance_ohm);
        non_negative(d, "ground_resistance_ohm", f.ground_resistance_ohm);
        non_negative(d, "start_time_s", f.start_time_s);
        if let Some(clear) = f.clear_time_s {
            if !clear.is_finite() {
                range_error(
                    d,
                    p,
                    name,
                    "clear_time_s",
                    clear,
                    "Use a finite time in seconds.",
                );
            } else if f.start_time_s.is_finite() && clear <= f.start_time_s {
                order_error(
                    d,
                    format!("{p}.clear_time_s"),
                    format!(
                        "clear_time_s ({clear}) of \"{name}\" is not after start_time_s ({})",
                        f.start_time_s
                    ),
                    "The clearing command must come after the start of the fault. Omit \
                 clear_time_s for a fault that stays.",
                );
            }
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        let nodes = self.node_names();
        let mut v: Vec<(String, String)> = nodes
            .windows(2)
            .map(|w| (w[0].clone(), w[1].clone()))
            .collect();
        // No phase at all is an error of its own (E138).
        if let (true, Some(first)) = (self.ground, nodes.first()) {
            v.push((first.clone(), GROUND.to_string()));
        }
        v
    }
    fn has_branch_voltage(&self) -> bool {
        false
    }
    // Before it starts and after it is cleared the fault is no branch. While
    // it lasts, each phase is a resistance to the fault point, or an ideal
    // branch when fault_resistance_ohm is 0. The fault point is gnd, a node
    // with a resistance to gnd, or a node of its own that the solver holds
    // only while every phase is open.
    fn branches(&self, t: f64) -> Vec<Branch> {
        let closed = t >= self.start_time_s && self.clear_time_s.is_none_or(|clear| t < clear);
        let solid = self.ground && self.ground_resistance_ohm == 0.0;
        let point = if solid {
            GROUND.to_string()
        } else {
            format!("{}:f", self.name)
        };
        let mut v = Vec::new();
        if !solid && (self.ground || !closed) {
            v.push(Branch::Conductance(point.clone(), GROUND.to_string()));
        }
        if closed {
            for node in self.node_names() {
                v.push(if self.fault_resistance_ohm > 0.0 {
                    Branch::Conductance(node, point.clone())
                } else {
                    Branch::Voltage(node, point.clone())
                });
            }
        }
        v
    }
    fn switching_times(&self) -> Vec<f64> {
        let times = std::iter::once(self.start_time_s).chain(self.clear_time_s);
        times.collect()
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "fault",
            category: "circuit",
            summary: "Fault on a bus: each listed phase is connected to the fault point through fault_resistance_ohm; with ground, the fault point is connected to gnd through ground_resistance_ohm. Starts in all phases at the first grid point at or after start_time_s; after clear_time_s each phase opens at its own first current zero.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the bus into the fault; with ground, I(<name>.g) flows from the fault point to gnd. Opening and closing of each phase is a switching event of <name>.a etc.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("phases", "", true, "Faulted phases: [\"a\"] with ground (single line to ground), [\"b\", \"c\"] (line to line, or double line to ground), [\"a\", \"b\", \"c\"]."),
                p("ground", "", false, "true: the fault point is connected to gnd. Default false."),
                p("fault_resistance_ohm", "ohm", false, "Resistance of each phase to the fault point, >= 0. Default 0."),
                p("ground_resistance_ohm", "ohm", false, "Resistance of the fault point to gnd, >= 0. Default 0."),
                p("start_time_s", "s", true, "Start of the fault, >= 0."),
                p("clear_time_s", "s", false, "Clearing command, after start_time_s. The fault stays when omitted."),
                p("clear_at_current_zero", "", false, "true (default): each phase opens at its first current zero after the command. false: at the command."),
            ],
            example: json!({"type": "fault", "name": "F1", "bus": "b2", "phases": ["b", "c"], "ground": true, "fault_resistance_ohm": 0.0, "ground_resistance_ohm": 1.0,
                "start_time_s": 0.1, "clear_time_s": 0.2, "clear_at_current_zero": true}),
        }
    }
}
