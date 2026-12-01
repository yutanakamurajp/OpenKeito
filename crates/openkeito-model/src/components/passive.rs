//! Passive components: resistor, inductor, capacitor and coupled RL
//! branches.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::conductors::Ends;
use super::three_phase::{BusRef, Impedance, SquareMatrix};
use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{self, p, with, ComponentInfo, COMMON_SIGN, IMPEDANCE};
use crate::check::{check_impedance, order_error, positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::model::Simulation;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resistor {
    pub name: String,
    pub nodes: [String; 2],
    /// Resistance in ohm. Must be > 0.
    pub resistance_ohm: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for Resistor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "resistor"
    }
    fn since(&self) -> &'static str {
        "0.1"
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        if !positive(self.resistance_ohm) {
            range_error(
                d,
                p,
                &self.name,
                "resistance_ohm",
                self.resistance_ohm,
                "Resistance must be > 0. For a short circuit, join the two nodes or use a closed switch.",
            );
        }
    }
    fn check_simulation(&self, _sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        if positive(self.resistance_ohm) && !positive(1.0 / self.resistance_ohm) {
            range_error(
                d,
                p,
                &self.name,
                "resistance_ohm",
                self.resistance_ohm,
                "Its conductance (1 / resistance_ohm) is not finite in double precision. Use a \
                 larger resistance or a closed switch.",
            );
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "resistor",
            category: "circuit",
            summary: "Linear resistor.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![p("resistance_ohm", "ohm", true, "Resistance, > 0.")]),
            example: json!({"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 10.0}),
        }
    }
}

/// Resistor whose value in ohm is a control signal (format "0.14"): an arc,
/// the channel of a leader, a resistance computed by the controls.
///
/// The value is the signal at a grid point, limited to
/// [minimum_resistance_ohm, maximum_resistance_ohm], and it holds over the
/// next time step (as the gate of a `controlled_switch`): the resistance is
/// constant within a step and changes at grid points. A change is handled
/// as a switching action without an event: a new matrix, the diode states
/// settled, and the stages that follow an action (those of a regular step
/// under 2S-DIRK, two backward-Euler half steps under the trapezoidal rule).
/// Before the controls are first
/// evaluated at t = 0, and in the phasor solutions of the steady-state
/// initialization and of the frequency scan, the resistance is
/// initial_resistance_ohm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlledResistor {
    pub name: String,
    pub nodes: [String; 2],
    /// Name of the control signal, in ohm.
    pub signal: String,
    /// Lower limit of the resistance in ohm. Must be > 0.
    pub minimum_resistance_ohm: f64,
    /// Upper limit of the resistance in ohm. Must be greater than
    /// minimum_resistance_ohm. No upper limit when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum_resistance_ohm: Option<f64>,
    /// Resistance before the controls are evaluated at t = 0 and in the
    /// phasor solutions, within the limits. Default minimum_resistance_ohm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_resistance_ohm: Option<f64>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ControlledResistor {
    /// The resistance before the controls and in the phasor solutions.
    pub fn initial_resistance(&self) -> f64 {
        self.initial_resistance_ohm
            .unwrap_or(self.minimum_resistance_ohm)
    }
}

impl ComponentSpec for ControlledResistor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "controlled_resistor"
    }
    fn since(&self) -> &'static str {
        "0.14"
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        let low = self.minimum_resistance_ohm;
        let low_ok = positive(low) && positive(1.0 / low);
        if !low_ok {
            range_error(
                d,
                p,
                name,
                "minimum_resistance_ohm",
                low,
                "The lower limit must be > 0 and its conductance (1 / minimum_resistance_ohm) \
                 finite. For a short circuit, use a closed switch.",
            );
        }
        if let Some(high) = self.maximum_resistance_ohm {
            if !positive(high) {
                range_error(
                    d,
                    p,
                    name,
                    "maximum_resistance_ohm",
                    high,
                    "The upper limit must be > 0 and finite, or omitted for none.",
                );
            } else if low_ok && high <= low {
                order_error(
                    d,
                    format!("{p}.maximum_resistance_ohm"),
                    format!(
                        "maximum_resistance_ohm ({high}) of \"{name}\" is not greater than \
                         minimum_resistance_ohm ({low})"
                    ),
                    "Use maximum_resistance_ohm > minimum_resistance_ohm, or omit it.",
                );
            }
        }
        if let Some(r) = self.initial_resistance_ohm {
            let high = self.maximum_resistance_ohm.unwrap_or(f64::INFINITY);
            if !r.is_finite() || (low_ok && r < low) || r > high {
                range_error(
                    d,
                    p,
                    name,
                    "initial_resistance_ohm",
                    r,
                    "The initial resistance must be finite and within minimum_resistance_ohm \
                     and maximum_resistance_ohm.",
                );
            }
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        vec![("signal", self.signal.as_str())]
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "controlled_resistor",
            category: "circuit",
            summary: "Resistor whose value in ohm is a control signal, limited to [minimum_resistance_ohm, maximum_resistance_ohm]. The value at a grid point holds over the next time step (as the gate of a controlled_switch); a change is handled as a switching action without an event (new matrix, diode states settled; under the trapezoidal rule two backward-Euler half steps follow). Before the controls at t = 0 and in phasor solutions the resistance is initial_resistance_ohm.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("signal", "ohm", true, "Name of the control signal that gives the resistance."),
                p("minimum_resistance_ohm", "ohm", true, "Lower limit of the resistance, > 0."),
                p("maximum_resistance_ohm", "ohm", false, "Upper limit, > minimum_resistance_ohm. None when omitted."),
                p("initial_resistance_ohm", "ohm", false, "Resistance before the controls are evaluated at t = 0 and in the phasor solutions (steady-state initialization, frequency scan), within the limits. Default minimum_resistance_ohm."),
            ]),
            example: json!({"type": "controlled_resistor", "name": "Rarc", "nodes": ["n1", "n2"], "signal": "r_arc", "minimum_resistance_ohm": 1e-3, "maximum_resistance_ohm": 1e6, "initial_resistance_ohm": 1e-3}),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inductor {
    pub name: String,
    pub nodes: [String; 2],
    /// Inductance in henry. Must be > 0.
    pub inductance_h: f64,
    /// Current at t = 0 from nodes[0] to nodes[1], in ampere. Default 0.
    #[serde(default)]
    pub initial_current_a: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for Inductor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "inductor"
    }
    fn since(&self) -> &'static str {
        "0.1"
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        if !positive(self.inductance_h) {
            range_error(
                d,
                p,
                &self.name,
                "inductance_h",
                self.inductance_h,
                "Inductance must be > 0.",
            );
        }
        if !self.initial_current_a.is_finite() {
            range_error(
                d,
                p,
                &self.name,
                "initial_current_a",
                self.initial_current_a,
                "Use a finite value.",
            );
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        if !positive(self.inductance_h) {
            return;
        }
        if sim
            .stage_coefficients()
            .into_iter()
            .any(|alpha| !positive(1.0 / (alpha * self.inductance_h)))
        {
            range_error(
                d,
                p,
                &self.name,
                "inductance_h",
                self.inductance_h,
                "Its step conductance (1 / (alpha * inductance_h)) is zero or not finite in \
                 double precision for this time_step_s. Use a value within the solvable range or \
                 adjust time_step_s.",
            );
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "inductor",
            category: "circuit",
            summary: "Linear inductor.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("inductance_h", "H", true, "Inductance, > 0."),
                p(
                    "initial_current_a",
                    "A",
                    false,
                    "Current at t = 0. Default 0.",
                ),
            ]),
            example: json!({"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": 0.01, "initial_current_a": 0.0}),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capacitor {
    pub name: String,
    pub nodes: [String; 2],
    /// Capacitance in farad. Must be > 0.
    pub capacitance_f: f64,
    /// Voltage V(nodes[0]) - V(nodes[1]) at t = 0, in volt. Default 0.
    #[serde(default)]
    pub initial_voltage_v: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for Capacitor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "capacitor"
    }
    fn since(&self) -> &'static str {
        "0.1"
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        if !positive(self.capacitance_f) {
            range_error(
                d,
                p,
                &self.name,
                "capacitance_f",
                self.capacitance_f,
                "Capacitance must be > 0.",
            );
        }
        if !self.initial_voltage_v.is_finite() {
            range_error(
                d,
                p,
                &self.name,
                "initial_voltage_v",
                self.initial_voltage_v,
                "Use a finite value.",
            );
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        if !positive(self.capacitance_f) {
            return;
        }
        if sim
            .stage_coefficients()
            .into_iter()
            .any(|alpha| !positive(alpha * self.capacitance_f))
        {
            range_error(
                d,
                p,
                &self.name,
                "capacitance_f",
                self.capacitance_f,
                "Its step admittance (alpha * capacitance_f) is zero or not finite in double \
                 precision for this time_step_s. Use a value within the solvable range or adjust \
                 time_step_s.",
            );
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "capacitor",
            category: "circuit",
            summary: "Linear capacitor.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("capacitance_f", "F", true, "Capacitance, > 0."),
                p(
                    "initial_voltage_v",
                    "V",
                    false,
                    "Voltage at t = 0. Default 0.",
                ),
            ]),
            example: json!({"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": 1e-6, "initial_voltage_v": 0.0}),
        }
    }
}

/// A scheduled change of the impedance of a `coupled_rl` branch (format 0.6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoupledRlChange {
    /// Time at which the branch takes this impedance, in seconds (>= 0).
    pub time_s: f64,
    pub impedance: Impedance,
}

/// Three (or, from format "0.14", N) coupled series branches with
/// resistance and inductance: v = R i + L di/dt, with v = V(buses[0].p) -
/// V(buses[1].p) and i the phase currents from buses[0] to buses[1] (with
/// `nodes`: V(nodes[0][k]) - V(nodes[1][k]) and the currents from nodes[0]
/// to nodes[1]). A shunt load is a coupled_rl to "gnd" (grounded star) or to
/// ["n", "n", "n"] (star point n).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoupledRl {
    pub name: String,
    /// [from, to] of three phases: each a bus or three node names. Give
    /// `buses` or `nodes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<[BusRef; 2]>,
    /// [from, to] of N branches (format "0.14"): each a list of N node
    /// names; the matrices of `impedance` are N x N.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<[Vec<String>; 2]>,
    pub impedance: Impedance,
    /// Scheduled impedance changes at times >= 0 s, in strictly ascending
    /// order (format 0.6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impedance_changes: Vec<CoupledRlChange>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl CoupledRl {
    /// The ends of the branches as written.
    pub fn ends(&self) -> Ends<'_> {
        Ends {
            buses: self.buses.as_ref(),
            nodes: self.nodes.as_ref(),
        }
    }
}

impl ComponentSpec for CoupledRl {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[""]))
    }
    fn voltage_suffixes(&self) -> Option<Vec<String>> {
        Some(self.ends().suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "coupled_rl"
    }
    fn since(&self) -> &'static str {
        if let Some(v) = self.ends().since() {
            v
        } else if self.impedance_changes.is_empty() {
            "0.3"
        } else {
            "0.6"
        }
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
        let n = self.ends().count();
        if n == 0 {
            return;
        }
        check_impedance(&self.impedance, &format!("{p}.impedance"), &self.name, n, d);
        let mut prev = None;
        for (k, ch) in self.impedance_changes.iter().enumerate() {
            let cp = format!("{p}.impedance_changes[{k}]");
            if !ch.time_s.is_finite() || ch.time_s < 0.0 {
                range_error(
                    d,
                    &cp,
                    &self.name,
                    "time_s",
                    ch.time_s,
                    "Change times must be >= 0 s.",
                );
            } else if let Some(last) = prev {
                if ch.time_s <= last {
                    crate::check::order_error(
                        d,
                        format!("{cp}.time_s"),
                        format!(
                            "impedance_changes[{k}].time_s ({}) of \"{}\" is not after the previous time ({last})",
                            ch.time_s, self.name
                        ),
                        "List impedance_changes in strictly ascending order of time_s.",
                    );
                }
            }
            if ch.time_s.is_finite() && ch.time_s >= 0.0 {
                prev = Some(ch.time_s);
            }
            check_impedance(&ch.impedance, &format!("{cp}.impedance"), &self.name, n, d);
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        self.ends().pairs()
    }
    fn series_impedance(&self) -> Option<(SquareMatrix, SquareMatrix, &'static str)> {
        let (r, l) = self.impedance.square_matrices();
        Some((r, l, "impedance"))
    }
    fn series_impedances(&self) -> Vec<(SquareMatrix, SquareMatrix, String)> {
        let mut out = vec![{
            let (r, l) = self.impedance.square_matrices();
            (r, l, "impedance".to_string())
        }];
        for (k, ch) in self.impedance_changes.iter().enumerate() {
            let (r, l) = ch.impedance.square_matrices();
            out.push((r, l, format!("impedance_changes[{k}].impedance")));
        }
        out
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "coupled_rl",
            category: "circuit",
            summary: "Three coupled series branches (buses), or N (nodes, format 0.14): v = R i + L di/dt with 3x3 (NxN) matrices. A shunt load is a coupled_rl to \"gnd\" or to a star point [\"n\", \"n\", \"n\"].",
            sign_convention: "Phase currents I(<name>.a), I(<name>.b), I(<name>.c) are positive from buses[0] to buses[1]; branch voltages U(<name>.a) etc. are V(buses[0].p) - V(buses[1].p). With nodes, I(<name>.1) ... I(<name>.N) from nodes[0][k-1] to nodes[1][k-1] and U(<name>.k) = V(nodes[0][k-1]) - V(nodes[1][k-1]).",
            parameters: vec![
                catalog::name(),
                p("buses", "", false, "[from, to] of three phases; each a bus or three node names. See bus. Give buses or nodes."),
                p("nodes", "", false, "[[from nodes], [to nodes]] of N branches (format 0.14): one node per branch at each end, 1 to 12 branches; the impedance matrices are N x N in this order. Give buses or nodes."),
                p("impedance", "ohm, H", true, IMPEDANCE),
                p("impedance_changes", "s, ohm, H", false, "Scheduled impedance changes (format 0.6): [{\"time_s\": .., \"impedance\": ..}] in strictly ascending order of time_s."),
            ],
            example: json!({"type": "coupled_rl", "name": "LOAD1", "buses": ["b2", "gnd"],
                "impedance": {"type": "matrix", "resistance_ohm": [[40.0, 0.0, 0.0], [0.0, 40.0, 0.0], [0.0, 0.0, 40.0]], "inductance_h": [[0.05, 0.0, 0.0], [0.0, 0.05, 0.0], [0.0, 0.0, 0.05]]},
                "impedance_changes": [{"time_s": 0.1, "impedance": {"type": "matrix", "resistance_ohm": [[50.0, 0.0, 0.0], [0.0, 50.0, 0.0], [0.0, 0.0, 50.0]], "inductance_h": [[0.05, 0.0, 0.0], [0.0, 0.05, 0.0], [0.0, 0.0, 0.05]]}}]}),
        }
    }
}
