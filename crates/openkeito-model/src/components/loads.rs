//! Loads and injections: the constant-impedance load, the load whose powers
//! depend on its voltage, and the three-phase current source.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::three_phase::{bus_and_neutral, check_bus_and_neutral, ground, neutral_pairs, BusRef};
use super::{Branch, ComponentInitialization, ComponentSpec, Setpoint, SteadyState};
use crate::catalog::{self, p, ComponentInfo, BUS};
use crate::check::{positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::model::Simulation;
use crate::version::FormatVersion;

/// A balanced constant-impedance load (or shunt compensator) in star: at its
/// rated line-to-line voltage it takes `active_power_mw` and
/// `reactive_power_mvar` (negative for a capacitive one). Each phase is a
/// resistance in parallel with an inductance (or a capacitance) from the bus
/// to `neutral`.
///
/// The phase currents I(<name>.a) etc. flow from the bus into the load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseLoad {
    pub name: String,
    pub bus: BusRef,
    /// Star point. Default "gnd".
    #[serde(default = "ground")]
    pub neutral: String,
    /// Line-to-line voltage, rms, at which the load takes its powers. Must
    /// be > 0.
    pub rated_voltage_kv: f64,
    /// Frequency at which the reactive power holds. Must be > 0.
    pub rated_frequency_hz: f64,
    /// Three-phase active power at the rated voltage, >= 0.
    pub active_power_mw: f64,
    /// Three-phase reactive power at the rated voltage: positive inductive,
    /// negative capacitive.
    pub reactive_power_mvar: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for ThreePhaseLoad {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "three_phase_load"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_4
    }
    fn node_names(&self) -> Vec<String> {
        bus_and_neutral(&self.bus, &self.neutral)
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        super::bus_and_neutral_terminals(&self.bus, &self.neutral)
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_bus_and_neutral(&self.name, &self.bus, &self.neutral, p, d);
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let (l, name) = (self, self.name.as_str());
        let positive_field = |d: &mut Vec<Diagnostic>, field: &str, v: f64, hint: &str| {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        };
        positive_field(
            d,
            "rated_voltage_kv",
            l.rated_voltage_kv,
            "The line-to-line voltage at which the powers hold must be > 0 kV.",
        );
        positive_field(
            d,
            "rated_frequency_hz",
            l.rated_frequency_hz,
            "The frequency at which the reactive power holds, such as 50 or 60.",
        );
        if !l.active_power_mw.is_finite() || l.active_power_mw < 0.0 {
            range_error(
                d,
                p,
                name,
                "active_power_mw",
                l.active_power_mw,
                "A load takes active power >= 0. For a generation, use three_phase_current_source \
             or three_phase_source.",
            );
        }
        if !l.reactive_power_mvar.is_finite() {
            range_error(
                d,
                p,
                name,
                "reactive_power_mvar",
                l.reactive_power_mvar,
                "Use a finite value: positive inductive, negative capacitive.",
            );
        } else if l.active_power_mw == 0.0 && l.reactive_power_mvar == 0.0 {
            range_error(
                d,
                p,
                name,
                "active_power_mw",
                0.0,
                "The load takes no power: give active_power_mw or reactive_power_mvar, or \
             remove it.",
            );
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        neutral_pairs(&self.bus, &self.neutral)
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "three_phase_load",
            category: "circuit",
            summary: "Balanced constant-impedance load or shunt compensator in star: at rated_voltage_kv it takes active_power_mw and reactive_power_mvar. Each phase is R in parallel with L (or C for negative reactive power) from the bus to the neutral.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the bus into the load; branch voltages U(<name>.a) are V(bus.p) - V(neutral). Reactive power: positive inductive, negative capacitive.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("neutral", "", false, "Node of the star point. Default \"gnd\"."),
                p("rated_voltage_kv", "kV", true, "Line-to-line voltage, rms, at which the powers hold, > 0."),
                p("rated_frequency_hz", "Hz", true, "Frequency at which the reactive power holds, > 0."),
                p("active_power_mw", "MW", true, "Three-phase active power at the rated voltage, >= 0."),
                p("reactive_power_mvar", "Mvar", true, "Three-phase reactive power at the rated voltage: positive inductive, negative capacitive."),
            ],
            example: json!({"type": "three_phase_load", "name": "LD1", "bus": "b3", "neutral": "gnd", "rated_voltage_kv": 6.6,
                "rated_frequency_hz": 50.0, "active_power_mw": 5.0, "reactive_power_mvar": 1.5}),
        }
    }
}

/// How the power of a voltage-dependent load follows its voltage u, in per
/// unit of rated_voltage_kv, above minimum_voltage_pu.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum VoltageDependence {
    /// P = P0 u^active_exponent, Q = Q0 u^reactive_exponent: 0 is constant
    /// power, 1 constant current, 2 constant impedance.
    Exponential {
        /// Exponent of the active power, -2 to 10. Default 0.
        #[serde(default)]
        active_exponent: f64,
        /// Exponent of the reactive power, -2 to 10. Default 0.
        #[serde(default)]
        reactive_exponent: f64,
    },
    /// P = P0 (z u^2 + i u + p) with the shares z, i and p of `active`, and
    /// Q = Q0 (z u^2 + i u + p) with those of `reactive`.
    Zip {
        active: ZipShares,
        reactive: ZipShares,
    },
}

/// The shares of constant impedance, constant current and constant power
/// of a load. Their sum must be 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZipShares {
    /// Share of constant impedance (u^2). Default 0.
    #[serde(default)]
    pub impedance: f64,
    /// Share of constant current (u). Default 0.
    #[serde(default)]
    pub current: f64,
    /// Share of constant power. Default 0.
    #[serde(default)]
    pub power: f64,
}

/// The powers P0 and Q0 of a voltage-dependent load in the steady-state
/// initialization and in a frequency scan, for those that are signals. A
/// power that is a number needs no value here; one that differs from it by
/// more than 1e-6 of it and 1e-9 MW is an error (E311).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadOperatingPoint {
    /// P0 at t = 0, in MW, >= 0. When omitted: the active_power_mw of the
    /// load, 0 for a signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_power_mw: Option<f64>,
    /// Q0 at t = 0, in Mvar. When omitted: the reactive_power_mvar of the
    /// load, 0 for a signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactive_power_mvar: Option<f64>,
}

/// How the powers of a voltage-dependent load follow the frequency (format
/// 0.19): P = P0 p(u) (1 + Kpf df) and Q = Q0 q(u) (1 + Kqf df), with df =
/// (f - f0) / f0 the deviation of the frequency in per unit of
/// rated_frequency_hz.
///
/// The frequency is that of the positive sequence of the phase voltages: the
/// mean of their space vector turned back at the rated frequency over the last
/// period, whose angle advances by 2 pi (f - f0) T0 over a period T0. Its
/// deviation is held within maximum_deviation_hz and then passes a lag of
/// time_constant_s. With frequency_signal the frequency is that signal (Hz)
/// instead, held and lagged in the same way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrequencyDependence {
    /// Kpf: change of the active power in per unit of P0 p(u) per unit of
    /// frequency deviation. Default 0.
    #[serde(default)]
    pub active_per_pu_frequency: f64,
    /// Kqf: the same for the reactive power. Default 0.
    #[serde(default)]
    pub reactive_per_pu_frequency: f64,
    /// Name of a control signal of the frequency in Hz (a pll, a
    /// frequency_meter, the speed of a machine) that the load takes in place
    /// of the one it measures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_signal: Option<String>,
    /// Time constant of a lag on the deviation, in s, >= 0. Default 0 (none).
    #[serde(default)]
    pub time_constant_s: f64,
    /// Largest deviation of the frequency, in Hz: the deviation is held
    /// within it. Greater than 0 and less than rated_frequency_hz. Default
    /// 0.1 rated_frequency_hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum_deviation_hz: Option<f64>,
}

impl FrequencyDependence {
    /// The largest deviation in Hz for the rated frequency `f0`.
    pub fn maximum_deviation(&self, f0: f64) -> f64 {
        self.maximum_deviation_hz.unwrap_or(0.1 * f0)
    }
}

/// E130 for a time constant and a largest deviation of the frequency out of
/// range, shared by the load and the block frequency_meter. `prefix` is the
/// path of the fields within the component, such as "frequency_dependence.".
pub(crate) fn check_frequency_measurement(
    d: &mut Vec<Diagnostic>,
    p: &str,
    name: &str,
    prefix: &str,
    f0: f64,
    time_constant_s: f64,
    maximum_deviation_hz: Option<f64>,
) {
    if !time_constant_s.is_finite() || time_constant_s < 0.0 {
        range_error(
            d,
            p,
            name,
            &format!("{prefix}time_constant_s"),
            time_constant_s,
            "The time constant of the lag on the measured frequency is >= 0 s; 0 (the default) \
             is no lag.",
        );
    }
    if let Some(m) = maximum_deviation_hz {
        if !(m > 0.0 && (!positive(f0) || m < f0)) {
            range_error(
                d,
                p,
                name,
                &format!("{prefix}maximum_deviation_hz"),
                m,
                "The largest deviation of the frequency is > 0 Hz and below the rated frequency; \
                 leave it out for 0.1 times the rated frequency.",
            );
        }
    }
}

/// Two powers of a load that differ by no more than this many MW or Mvar (1
/// mW) are the same: a power of 0 that was calculated is often a rounding.
const SAME_POWER_MW: f64 = 1e-9;

fn default_minimum_load_voltage() -> f64 {
    0.7
}

/// A balanced load in star whose powers depend on its voltage (constant
/// power, constant current, constant impedance, any exponent, or a ZIP mix)
/// and whose rated powers P0 and Q0 can be control signals.
///
/// Each phase is a conductance in parallel with an inductance (Q0 > 0) or a
/// capacitance (Q0 < 0) from the bus to `neutral`, as in a three_phase_load,
/// whose values follow the voltage measured over the last period: the load
/// takes P(u) and Q(u) at the voltage u. Below minimum_voltage_pu the values
/// stay as they are at that voltage: the load is a constant impedance there.
///
/// The phase currents I(<name>.a) etc. flow from the bus into the load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoltageDependentLoad {
    pub name: String,
    pub bus: BusRef,
    /// Star point. Default "gnd".
    #[serde(default = "ground")]
    pub neutral: String,
    /// Line-to-line voltage, rms, at which the load takes P0 and Q0. Must be
    /// > 0.
    pub rated_voltage_kv: f64,
    /// Frequency at which the reactive power holds; its period is the window
    /// of the voltage measurement. Must be > 0.
    pub rated_frequency_hz: f64,
    /// P0, the three-phase active power at the rated voltage, in MW: a
    /// number >= 0 or the name of a control signal (a value below 0 acts as
    /// 0).
    pub active_power_mw: Setpoint,
    /// Q0, the three-phase reactive power at the rated voltage, in Mvar,
    /// positive inductive, negative capacitive: a number or the name of a
    /// control signal. Default 0.
    #[serde(default)]
    pub reactive_power_mvar: Setpoint,
    /// How the powers follow the voltage.
    pub voltage_dependence: VoltageDependence,
    /// Voltage in per unit of rated_voltage_kv below which the load is a
    /// constant impedance. Greater than 0, at most 1. Default 0.7.
    #[serde(default = "default_minimum_load_voltage")]
    pub minimum_voltage_pu: f64,
    /// P0 and Q0 in the steady-state initialization and in a frequency scan,
    /// for powers that are signals. A power without a value here is its
    /// number, or 0 for a signal (warning W312).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_point: Option<LoadOperatingPoint>,
    /// How the powers follow the frequency (format 0.19). When omitted they
    /// do not, apart from the reactive power of the inductances and
    /// capacitances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_dependence: Option<FrequencyDependence>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl VoltageDependentLoad {
    /// Names of the signals the load offers, in the order of its element.
    pub const SIGNALS: [&'static str; 3] = ["voltage_pu", "active_power_mw", "reactive_power_mvar"];
    /// The signal a load with `frequency_dependence` offers after them.
    pub const FREQUENCY_SIGNAL: &'static str = "frequency_hz";

    /// The names of the signals of this load, in the order of its element.
    pub fn signal_list(&self) -> Vec<&'static str> {
        let mut v = Self::SIGNALS.to_vec();
        if self.frequency_dependence.is_some() {
            v.push(Self::FREQUENCY_SIGNAL);
        }
        v
    }

    /// P0 and Q0 with the names of their fields, as the component and as its
    /// operating_point give them.
    fn powers(&self) -> [(&'static str, &Setpoint, Option<f64>); 2] {
        let o = self.operating_point.as_ref();
        [
            (
                "active_power_mw",
                &self.active_power_mw,
                o.and_then(|o| o.active_power_mw),
            ),
            (
                "reactive_power_mvar",
                &self.reactive_power_mvar,
                o.and_then(|o| o.reactive_power_mvar),
            ),
        ]
    }

    /// P0 in MW and Q0 in Mvar in the steady-state initialization and in a
    /// frequency scan: the number of the component, for a signal that of the
    /// operating_point, or 0.
    pub fn initial_powers(&self) -> (f64, f64) {
        let [p, q] = self
            .powers()
            .map(|(_, power, start)| power.value().or(start).unwrap_or(0.0));
        (p, q)
    }

    /// The powers that are signals and have no value in the operating_point.
    pub(crate) fn powers_without_start(&self) -> Vec<&'static str> {
        self.powers()
            .into_iter()
            .filter(|(_, power, start)| power.signal().is_some() && start.is_none())
            .map(|(field, ..)| field)
            .collect()
    }
}

impl ZipShares {
    /// (z u^2 + i u + p) / u^2 as a function of w = 1 / u.
    fn admittance(&self, w: f64) -> f64 {
        self.impedance + w * (self.current + w * self.power)
    }

    /// The smallest value of `admittance` for voltages of `u_min` to 2 per
    /// unit.
    fn smallest_admittance(&self, u_min: f64) -> f64 {
        let (lo, hi) = (0.5, 1.0 / u_min);
        let mut least = self.admittance(lo).min(self.admittance(hi));
        if self.power > 0.0 {
            let vertex = -self.current / (2.0 * self.power);
            if vertex > lo && vertex < hi {
                least = least.min(self.admittance(vertex));
            }
        }
        least
    }
}

impl ComponentSpec for VoltageDependentLoad {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "voltage_dependent_load"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_17
    }
    fn node_names(&self) -> Vec<String> {
        bus_and_neutral(&self.bus, &self.neutral)
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        super::bus_and_neutral_terminals(&self.bus, &self.neutral)
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_bus_and_neutral(&self.name, &self.bus, &self.neutral, p, d);
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        for (field, v, hint) in [
            (
                "rated_voltage_kv",
                self.rated_voltage_kv,
                "The line-to-line voltage at which the powers hold must be > 0 kV.",
            ),
            (
                "rated_frequency_hz",
                self.rated_frequency_hz,
                "The frequency at which the reactive power holds, such as 50 or 60.",
            ),
        ] {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        }
        const ACTIVE: &str = "A load takes active power >= 0. For a generation, use \
             grid_following_converter or three_phase_current_source.";
        const REACTIVE: &str = "Use a finite value: positive inductive, negative capacitive.";
        for (field, power, start) in self.powers() {
            let active = field == "active_power_mw";
            let start_field = format!("operating_point.{field}");
            let mut valid = true;
            for (field, v) in [(field, power.value()), (start_field.as_str(), start)] {
                let Some(v) = v else { continue };
                if !v.is_finite() || (active && v < 0.0) {
                    let hint = if active { ACTIVE } else { REACTIVE };
                    range_error(d, p, name, field, v, hint);
                    valid = false;
                }
            }
            let (Some(number), Some(start), true) = (power.value(), start, valid) else {
                continue;
            };
            let tolerance = SAME_POWER_MW.max(1e-6 * number.abs().max(start.abs()));
            if (number - start).abs() > tolerance {
                d.push(
                    Diagnostic::error(
                        "E311",
                        format!("{p}.{start_field}"),
                        format!(
                            "\"{name}\" has the {field} {number} and {start} in its \
                             operating_point"
                        ),
                        "A power that is a number (0 when omitted) is that from the start on: \
                         leave it out of operating_point, which gives the values at t = 0 of \
                         powers that are signals. For a load that starts with another power, \
                         make the power a signal (a step block).",
                    )
                    .about_components([name]),
                );
            }
        }
        let u_min = self.minimum_voltage_pu;
        let valid_minimum = positive(u_min) && u_min <= 1.0;
        if !valid_minimum {
            range_error(
                d,
                p,
                name,
                "minimum_voltage_pu",
                u_min,
                "The voltage below which the load is a constant impedance is > 0 and <= 1, for \
                 example 0.7.",
            );
        }
        match &self.voltage_dependence {
            VoltageDependence::Exponential {
                active_exponent,
                reactive_exponent,
            } => {
                for (field, v) in [
                    ("active_exponent", *active_exponent),
                    ("reactive_exponent", *reactive_exponent),
                ] {
                    if !(-2.0..=10.0).contains(&v) {
                        range_error(
                            d,
                            p,
                            name,
                            &format!("voltage_dependence.{field}"),
                            v,
                            "An exponent is -2 to 10: 0 for constant power, 1 for constant \
                             current, 2 for constant impedance.",
                        );
                    }
                }
            }
            VoltageDependence::Zip { active, reactive } => {
                for (field, s) in [("active", active), ("reactive", reactive)] {
                    let sum = s.impedance + s.current + s.power;
                    let path = format!("{p}.voltage_dependence.{field}");
                    // Also rejects NaN and infinity.
                    if !matches!((sum - 1.0).abs(), e if e <= 1e-6) {
                        d.push(
                            Diagnostic::error(
                                "E310",
                                path,
                                format!("the {field} shares of \"{name}\" add up to {sum}, not 1"),
                                "The shares of constant impedance, current and power are parts \
                                 of the power at the rated voltage: impedance + current + power \
                                 = 1, for example 0.5, 0.3 and 0.2.",
                            )
                            .about_components([name]),
                        );
                    } else if field == "active"
                        && valid_minimum
                        && s.smallest_admittance(u_min) < 0.0
                    {
                        d.push(
                            Diagnostic::error(
                                "E310",
                                path,
                                format!(
                                    "with its active shares, \"{name}\" would deliver active \
                                     power at a voltage between minimum_voltage_pu and 2 per unit"
                                ),
                                "Negative shares are allowed while z u^2 + i u + p stays >= 0 in \
                                 that range. Raise minimum_voltage_pu, or fit the shares again \
                                 with values >= 0.",
                            )
                            .about_components([name]),
                        );
                    }
                }
            }
        }
        if let Some(fd) = &self.frequency_dependence {
            let f0 = self.rated_frequency_hz;
            check_frequency_measurement(
                d,
                p,
                name,
                "frequency_dependence.",
                f0,
                fd.time_constant_s,
                fd.maximum_deviation_hz,
            );
            let largest = fd.maximum_deviation(f0) / f0;
            for (field, k) in [
                ("active_per_pu_frequency", fd.active_per_pu_frequency),
                ("reactive_per_pu_frequency", fd.reactive_per_pu_frequency),
            ] {
                // Where the deviation is valid, 1 + K df stays above 0.
                let valid_largest = largest.is_finite() && largest > 0.0 && largest < 1.0;
                if !k.is_finite() || (valid_largest && k.abs() * largest >= 1.0) {
                    range_error(
                        d,
                        p,
                        name,
                        &format!("frequency_dependence.{field}"),
                        k,
                        "The change of the power per unit of frequency deviation is a finite \
                         number whose size times maximum_deviation_hz / rated_frequency_hz is \
                         below 1, so that 1 + K df stays > 0: with the default largest \
                         deviation of 0.1 per unit, |K| < 10. Values of loads are about 0 to 6.",
                    );
                }
            }
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        if positive(self.rated_frequency_hz)
            && sim.time_step_s * self.rated_frequency_hz > 0.05 * (1.0 + 1e-9)
        {
            range_error(
                d,
                p,
                &self.name,
                "rated_frequency_hz",
                self.rated_frequency_hz,
                "The load measures its voltage over one period, which must hold at least 20 time \
                 steps. Reduce time_step_s, and check the unit of the frequency (Hz).",
            );
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        neutral_pairs(&self.bus, &self.neutral)
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        [
            ("active_power_mw", self.active_power_mw.signal()),
            ("reactive_power_mvar", self.reactive_power_mvar.signal()),
            (
                "frequency_dependence.frequency_signal",
                self.frequency_dependence
                    .as_ref()
                    .and_then(|f| f.frequency_signal.as_deref()),
            ),
        ]
        .into_iter()
        .filter_map(|(field, s)| s.map(|s| (field, s)))
        .collect()
    }
    fn signal_names(&self) -> Vec<&'static str> {
        self.signal_list()
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "voltage_dependent_load",
            category: "circuit",
            summary: "Balanced load in star whose powers follow its voltage (constant power, current or impedance, any exponent, or a ZIP mix) and whose P0 and Q0 can be control signals. Each phase is G in parallel with L (or C for negative reactive power) whose values follow the rms voltage over the last period; below minimum_voltage_pu the load is a constant impedance.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the bus into the load; branch voltages U(<name>.a) are V(bus.p) - V(neutral). Reactive power: positive inductive, negative capacitive.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("neutral", "", false, "Node of the star point. Default \"gnd\"."),
                p("rated_voltage_kv", "kV", true, "Line-to-line voltage, rms, at which the load takes P0 and Q0, > 0."),
                p("rated_frequency_hz", "Hz", true, "Frequency at which the reactive power holds, > 0. Its period is the window of the voltage measurement."),
                p("active_power_mw", "MW", true, "P0, the three-phase active power at the rated voltage: a number >= 0 or the name of a control signal (a value below 0 acts as 0, warning W310)."),
                p("reactive_power_mvar", "Mvar", false, "Q0, the three-phase reactive power at the rated voltage, positive inductive, negative capacitive: a number or the name of a control signal. Default 0."),
                p("voltage_dependence", "", true, "{\"type\":\"exponential\",\"active_exponent\":..,\"reactive_exponent\":..}: P = P0 u^np and Q = Q0 u^nq with u the voltage in per unit (0, the default: constant power; 1: constant current; 2: constant impedance). Or {\"type\":\"zip\",\"active\":{\"impedance\":z,\"current\":i,\"power\":p},\"reactive\":{..}}: P = P0 (z u^2 + i u + p), z + i + p = 1."),
                p("minimum_voltage_pu", "pu", false, "Voltage below which the load is a constant impedance, the one it has at that voltage, > 0 and <= 1. Default 0.7."),
                p("operating_point", "MW, Mvar", false, "{\"active_power_mw\":..,\"reactive_power_mvar\":..}: P0 and Q0 in the steady-state initialization and in a frequency scan, for powers that are signals (their values at t = 0). A power without a value here is its number, or 0 for a signal (warning W312); a value that differs from the number is an error (E311)."),
                p("frequency_dependence", "pu/pu, Hz, s", false, "{\"active_per_pu_frequency\":Kpf,\"reactive_per_pu_frequency\":Kqf} (version 0.19): P = P0 p(u) (1 + Kpf df), Q = Q0 q(u) (1 + Kqf df), df = (f - f0)/f0, and the reactive power holds at f (not only at f0). f is the frequency of the positive sequence of the phase voltages over the last period, its deviation held within maximum_deviation_hz (default 0.1 f0) and lagged by time_constant_s (default 0); with frequency_signal, the signal in Hz in its place. Adds the signal <name>.frequency_hz. |K| * maximum_deviation_hz / f0 < 1 (E130)."),
            ],
            example: json!({"type": "voltage_dependent_load", "name": "LD2", "bus": "b3", "neutral": "gnd", "rated_voltage_kv": 6.6,
                "rated_frequency_hz": 50.0, "active_power_mw": 5.0, "reactive_power_mvar": 1.5,
                "operating_point": {"active_power_mw": 5.0, "reactive_power_mvar": 1.5},
                "voltage_dependence": {"type": "exponential", "active_exponent": 0.0, "reactive_exponent": 0.0},
                "minimum_voltage_pu": 0.7}),
        }
    }
}

/// A balanced current injection: phase a is
/// i_a(t) = sqrt(2) * current_rms_a * cos(2*pi*frequency_hz*t + angle_deg),
/// phase b lags by 120 degrees and phase c leads by 120 degrees. The current
/// flows from `neutral` through the source into the bus (an injection, as a
/// current_source with nodes [neutral, bus]).
///
/// The phase currents I(<name>.a) etc. are these injections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreePhaseCurrentSource {
    pub name: String,
    pub bus: BusRef,
    /// Star point. Default "gnd".
    #[serde(default = "ground")]
    pub neutral: String,
    /// Phase current, rms, >= 0.
    pub current_rms_a: f64,
    /// Must be > 0.
    pub frequency_hz: f64,
    /// Angle of the phase-a current phasor (cosine reference). Default 0.
    #[serde(default)]
    pub angle_deg: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl ComponentSpec for ThreePhaseCurrentSource {
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "three_phase_current_source"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_4
    }
    fn node_names(&self) -> Vec<String> {
        bus_and_neutral(&self.bus, &self.neutral)
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        super::bus_and_neutral_terminals(&self.bus, &self.neutral)
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_bus_and_neutral(&self.name, &self.bus, &self.neutral, p, d);
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let (s, name) = (self, self.name.as_str());
        let positive_field = |d: &mut Vec<Diagnostic>, field: &str, v: f64, hint: &str| {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        };
        let non_negative = |d: &mut Vec<Diagnostic>, field: &str, v: f64| {
            if !v.is_finite() || v < 0.0 {
                range_error(d, p, name, field, v, "Use a finite value >= 0.");
            }
        };
        non_negative(d, "current_rms_a", s.current_rms_a);
        positive_field(
            d,
            "frequency_hz",
            s.frequency_hz,
            "Frequency must be > 0 Hz, for example 50 or 60.",
        );
        if !s.angle_deg.is_finite() {
            range_error(
                d,
                p,
                name,
                "angle_deg",
                s.angle_deg,
                "Use a finite angle in degrees.",
            );
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        neutral_pairs(&self.bus, &self.neutral)
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::Sine(self.frequency_hz)
    }
    fn sine_frequency(&self) -> Option<f64> {
        Some(self.frequency_hz)
    }
    // A current source holds no voltage.
    fn branches(&self, _t: f64) -> Vec<Branch> {
        Vec::new()
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "three_phase_current_source",
            category: "circuit",
            summary: "Balanced current injection into a bus: phase a is sqrt(2)*current_rms_a*cos(2*pi*f*t + angle_deg); b lags by 120 degrees, c leads by 120 degrees. For renewable generation, storage or a boundary injection from a power flow.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the neutral through the source into the bus (as a current_source with nodes [neutral, bus]). Phasors are rms with a cosine reference.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("neutral", "", false, "Node of the star point. Default \"gnd\"."),
                p("current_rms_a", "A", true, "Phase current, rms, >= 0."),
                p("frequency_hz", "Hz", true, "Frequency, > 0."),
                p("angle_deg", "deg", false, "Angle of the phase-a current phasor (cosine reference). Default 0."),
            ],
            example: json!({"type": "three_phase_current_source", "name": "PV1", "bus": "b3", "neutral": "gnd",
                "current_rms_a": 400.0, "frequency_hz": 50.0, "angle_deg": -10.0}),
        }
    }
}
