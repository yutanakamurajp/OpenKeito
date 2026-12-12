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
use crate::version::FormatVersion;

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
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_1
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
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_14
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
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_1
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
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_1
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

/// What a `controlled_inductor` keeps when its inductance changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InductorKeeps {
    /// The current: v = L(t) di/dt. A change of L changes di/dt, not i.
    #[default]
    Current,
    /// The flux linkage: v = d(L(t) i)/dt. A change of L changes i = flux / L.
    Flux,
}

impl InductorKeeps {
    pub fn is_default(&self) -> bool {
        *self == InductorKeeps::Current
    }
}

/// What a `controlled_capacitor` keeps when its capacitance changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapacitorKeeps {
    /// The voltage: i = C(t) dv/dt. A change of C changes dv/dt, not v.
    #[default]
    Voltage,
    /// The charge: i = d(C(t) v)/dt. A change of C changes v = charge / C.
    Charge,
}

impl CapacitorKeeps {
    pub fn is_default(&self) -> bool {
        *self == CapacitorKeeps::Voltage
    }
}

/// E130 and the order of the limits of a component whose value a control
/// signal gives: `quantity` is "inductance" or "capacitance", `unit` the
/// suffix of the fields ("h", "f").
fn check_value_limits(
    d: &mut Vec<Diagnostic>,
    p: &str,
    name: &str,
    (quantity, unit): (&str, &str),
    low: f64,
    high: Option<f64>,
    initial: Option<f64>,
) {
    let field = |kind: &str| format!("{kind}_{quantity}_{unit}");
    let low_ok = positive(low);
    if !low_ok {
        range_error(
            d,
            p,
            name,
            &field("minimum"),
            low,
            "The lower limit must be > 0 and finite: the value is divided by it in every step.",
        );
    }
    if let Some(high) = high {
        if !positive(high) {
            range_error(
                d,
                p,
                name,
                &field("maximum"),
                high,
                "The upper limit must be > 0 and finite, or omitted for none.",
            );
        } else if low_ok && high <= low {
            let (max, min) = (field("maximum"), field("minimum"));
            order_error(
                d,
                format!("{p}.{max}"),
                format!("{max} ({high}) of \"{name}\" is not greater than {min} ({low})"),
                &format!("Use {max} > {min}, or omit it."),
            );
        }
    }
    if let Some(v) = initial {
        let top = high.unwrap_or(f64::INFINITY);
        if !v.is_finite() || (low_ok && v < low) || v > top {
            range_error(
                d,
                p,
                name,
                &field("initial"),
                v,
                &format!(
                    "The initial {quantity} must be finite and within {} and {}.",
                    field("minimum"),
                    field("maximum")
                ),
            );
        }
    }
}

/// Inductor whose value in henry is a control signal (format "0.19"): a
/// reactor whose inductance the controls compute (a load that keeps its
/// reactive power, a saturation that a table gives).
///
/// The value is the signal at a grid point, limited to
/// [minimum_inductance_h, maximum_inductance_h]. Like the value of a
/// controlled source it reaches the circuit one time step late and moves in
/// a straight line within the step, from the value of the grid point before
/// to this one, so that both methods keep their order. `keep` chooses what a
/// change of the inductance leaves unchanged: the current (v = L(t) di/dt,
/// the default) or the flux linkage (v = d(L(t) i)/dt). Before the controls
/// are first evaluated at t = 0, and in the steady-state initialization and
/// the frequency scan, the inductance is initial_inductance_h.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlledInductor {
    pub name: String,
    pub nodes: [String; 2],
    /// Name of the control signal, in henry.
    pub signal: String,
    /// Lower limit of the inductance in henry. Must be > 0.
    pub minimum_inductance_h: f64,
    /// Upper limit of the inductance in henry. Must be greater than
    /// minimum_inductance_h. No upper limit when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum_inductance_h: Option<f64>,
    /// Inductance before the controls are evaluated at t = 0 and in the
    /// phasor solutions, within the limits. Default minimum_inductance_h.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_inductance_h: Option<f64>,
    /// What a change of the inductance keeps: "current" (default) or "flux".
    #[serde(default, skip_serializing_if = "InductorKeeps::is_default")]
    pub keep: InductorKeeps,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ControlledInductor {
    /// The inductance before the controls and in the phasor solutions.
    pub fn initial_inductance(&self) -> f64 {
        self.initial_inductance_h
            .unwrap_or(self.minimum_inductance_h)
    }
}

impl ComponentSpec for ControlledInductor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "controlled_inductor"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_19
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_value_limits(
            d,
            p,
            &self.name,
            ("inductance", "h"),
            self.minimum_inductance_h,
            self.maximum_inductance_h,
            self.initial_inductance_h,
        );
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        let limits = [
            ("minimum_inductance_h", Some(self.minimum_inductance_h)),
            ("maximum_inductance_h", self.maximum_inductance_h),
        ];
        for (field, value) in limits {
            let Some(l) = value.filter(|l| positive(*l)) else {
                continue;
            };
            if sim
                .stage_coefficients()
                .into_iter()
                .any(|alpha| !positive(1.0 / (alpha * l)))
            {
                range_error(
                    d,
                    p,
                    &self.name,
                    field,
                    l,
                    "Its step conductance (1 / (alpha * inductance)) is zero or not finite in \
                     double precision for this time_step_s. Use a limit within the solvable \
                     range or adjust time_step_s.",
                );
            }
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        vec![("signal", self.signal.as_str())]
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "controlled_inductor",
            category: "circuit",
            summary: "Inductor whose value in henry is a control signal, limited to [minimum_inductance_h, maximum_inductance_h]. The value reaches the circuit one time step late and moves in a straight line within the step (as a controlled source). keep: \"current\" (default, v = L(t) di/dt) or \"flux\" (v = d(L(t) i)/dt). Before the controls at t = 0 and in phasor solutions the inductance is initial_inductance_h.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("signal", "H", true, "Name of the control signal that gives the inductance."),
                p("minimum_inductance_h", "H", true, "Lower limit of the inductance, > 0."),
                p("maximum_inductance_h", "H", false, "Upper limit, > minimum_inductance_h. None when omitted."),
                p("initial_inductance_h", "H", false, "Inductance before the controls are evaluated at t = 0 and in the phasor solutions (steady-state initialization, frequency scan), within the limits. Default minimum_inductance_h."),
                p("keep", "", false, "What a change of the inductance keeps: \"current\" (default; v = L(t) di/dt) or \"flux\" (the flux linkage L i; v = d(L(t) i)/dt)."),
            ]),
            example: json!({"type": "controlled_inductor", "name": "Lx", "nodes": ["n1", "n2"], "signal": "l_set", "minimum_inductance_h": 1e-4, "maximum_inductance_h": 1.0, "initial_inductance_h": 0.05, "keep": "flux"}),
        }
    }
}

/// Capacitor whose value in farad is a control signal (format "0.19"): the
/// counterpart of `controlled_inductor`. `keep` chooses what a change of the
/// capacitance leaves unchanged: the voltage (i = C(t) dv/dt, the default)
/// or the charge (i = d(C(t) v)/dt).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlledCapacitor {
    pub name: String,
    pub nodes: [String; 2],
    /// Name of the control signal, in farad.
    pub signal: String,
    /// Lower limit of the capacitance in farad. Must be > 0.
    pub minimum_capacitance_f: f64,
    /// Upper limit of the capacitance in farad. Must be greater than
    /// minimum_capacitance_f. No upper limit when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum_capacitance_f: Option<f64>,
    /// Capacitance before the controls are evaluated at t = 0 and in the
    /// phasor solutions, within the limits. Default minimum_capacitance_f.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_capacitance_f: Option<f64>,
    /// What a change of the capacitance keeps: "voltage" (default) or
    /// "charge".
    #[serde(default, skip_serializing_if = "CapacitorKeeps::is_default")]
    pub keep: CapacitorKeeps,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ControlledCapacitor {
    /// The capacitance before the controls and in the phasor solutions.
    pub fn initial_capacitance(&self) -> f64 {
        self.initial_capacitance_f
            .unwrap_or(self.minimum_capacitance_f)
    }
}

impl ComponentSpec for ControlledCapacitor {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "controlled_capacitor"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_19
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_value_limits(
            d,
            p,
            &self.name,
            ("capacitance", "f"),
            self.minimum_capacitance_f,
            self.maximum_capacitance_f,
            self.initial_capacitance_f,
        );
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        let limits = [
            ("minimum_capacitance_f", Some(self.minimum_capacitance_f)),
            ("maximum_capacitance_f", self.maximum_capacitance_f),
        ];
        for (field, value) in limits {
            let Some(c) = value.filter(|c| positive(*c)) else {
                continue;
            };
            if sim
                .stage_coefficients()
                .into_iter()
                .any(|alpha| !positive(alpha * c))
            {
                range_error(
                    d,
                    p,
                    &self.name,
                    field,
                    c,
                    "Its step admittance (alpha * capacitance) is zero or not finite in double \
                     precision for this time_step_s. Use a limit within the solvable range or \
                     adjust time_step_s.",
                );
            }
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        vec![("signal", self.signal.as_str())]
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "controlled_capacitor",
            category: "circuit",
            summary: "Capacitor whose value in farad is a control signal, limited to [minimum_capacitance_f, maximum_capacitance_f]. The value reaches the circuit one time step late and moves in a straight line within the step (as a controlled source). keep: \"voltage\" (default, i = C(t) dv/dt) or \"charge\" (i = d(C(t) v)/dt). Before the controls at t = 0 and in phasor solutions the capacitance is initial_capacitance_f.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("signal", "F", true, "Name of the control signal that gives the capacitance."),
                p("minimum_capacitance_f", "F", true, "Lower limit of the capacitance, > 0."),
                p("maximum_capacitance_f", "F", false, "Upper limit, > minimum_capacitance_f. None when omitted."),
                p("initial_capacitance_f", "F", false, "Capacitance before the controls are evaluated at t = 0 and in the phasor solutions (steady-state initialization, frequency scan), within the limits. Default minimum_capacitance_f."),
                p("keep", "", false, "What a change of the capacitance keeps: \"voltage\" (default; i = C(t) dv/dt) or \"charge\" (C v; i = d(C(t) v)/dt)."),
            ]),
            example: json!({"type": "controlled_capacitor", "name": "Cx", "nodes": ["n1", "gnd"], "signal": "c_set", "minimum_capacitance_f": 1e-9, "maximum_capacitance_f": 1e-3, "initial_capacitance_f": 1e-5, "keep": "charge"}),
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
    fn since(&self) -> FormatVersion {
        if let Some(v) = self.ends().format_version() {
            v
        } else if self.impedance_changes.is_empty() {
            FormatVersion::V0_3
        } else {
            FormatVersion::V0_6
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
