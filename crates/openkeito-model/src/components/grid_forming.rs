//! The averaged model of a grid-forming converter.
//!
//! Like the grid-following converter (`converters.rs`), the component is a
//! three-phase voltage source behind its reactor and the control blocks that
//! drive it, named `<component>.<...>`. Its angle comes from a frequency
//! droop or a virtual synchronous machine instead of a phase-locked loop:
//! the two are one first-order lag on the error of the active power
//! [D'Arco and Suul 2014]. The current reference is the current of the
//! internal voltage behind the reactor and a virtual impedance, solved as
//! that circuit within the controls (a dynamic virtual impedance); it is
//! limited (current saturation, [Qoria et al. 2020a]) and followed by the
//! current control of the grid-following converter. The frequency loop
//! takes the power of the current reference before the limit (the virtual
//! power feedback of [Kkuni and Yang 2024]), with its gain scaled by the
//! share of the current that the converter can give (a continuous form of
//! the droop gain cut to a tenth during an overcurrent in [Qoria et al.
//! 2020b]), and the voltage integral is held while the limit acts: the loop
//! has no stable equilibrium within the limit, and after a fault that it
//! survives the converter returns to a voltage source when the limit
//! releases. After longer faults, with less inertia and damping or at a
//! higher power it can lose synchronism or keep swinging without settling
//! instead (W296).
//!
//! From format 0.13 the reactor can be the inner reactor of an LC filter
//! whose capacitor voltage a PI control holds at E (the cascaded voltage
//! and current control of [Pogaku et al. 2007] and [D'Arco, Suul and Fosso
//! 2015]); the frequency loop then takes the virtual current of E behind
//! the grid-side reactor. The current can also be limited by a virtual
//! impedance above a threshold ([Paquette and Divan 2015], in the form of
//! [Qoria et al. 2020b], eqs. (3a) and (3b)), and a virtual synchronous
//! machine can damp its frequency against that of a phase-locked loop
//! ([D'Arco, Suul and Fosso 2015]).

use std::f64::consts::{PI, SQRT_2, TAU};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::converters::{
    default_current_limit, default_current_time_constant, default_modulation_limit,
    default_reactor_reactance, default_reactor_resistance, injection, ConverterOperatingPoint,
    CurrentPriority, Setpoint, DEAD_TIME_RATIO, ZERO_SEQUENCE_RATIO,
};
use super::three_phase::{
    bus_and_neutral, check_bus_and_neutral, ground, neutral_pairs, sequence_matrix, square, BusRef,
    PhaseMatrix, SquareMatrix, PHASES,
};
use super::{Branch, ComponentInitialization, ComponentSpec, SteadyState, Terminal};
use crate::catalog::{p, ComponentInfo, BUS};
use crate::check::{self, positive, range_error};
use crate::controls::{
    AbcToDq0, Constant, Control, Delay, Dq0ToAbc, DqLimiter, DqPriority, Expression, Function,
    FunctionKind, Gain, InitialValue, Integrator, Lag, LimitValue, Limiter, Measurement, PiDq, Pll,
    Product, Quantity, Quotient, Selector, StartValue, Sum, ThreePhaseMeasurement,
    ThreePhaseQuantity,
};
use crate::diagnostic::Diagnostic;
use crate::model::{Initialization, Simulation, GROUND};
use crate::version::FormatVersion;

/// How the converter makes its frequency from its active power.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActivePowerControl {
    /// Frequency droop with a first-order lag on the measured power:
    /// omega = omega_ref + droop_pu (p_ref - p) / (1 + s filter_time_constant_s).
    Droop {
        /// Change of the frequency per change of the active power, both in
        /// per unit (0.05: 5 % of the rated frequency for the rated power).
        /// Must be > 0. Default 0.05.
        #[serde(default = "default_droop")]
        droop_pu: f64,
        /// Time constant of the lag of the measured power in seconds. Must
        /// be > 0. Default 0.02.
        #[serde(default = "default_filter")]
        filter_time_constant_s: f64,
    },
    /// Virtual synchronous machine: 2 H d(omega)/dt = p_ref - p -
    /// D (omega - omega_ref), the damping against the reference frequency;
    /// with damping_reference "pll", 2 H d(omega)/dt = p_ref - p -
    /// D (omega - omega_pll) - k (omega - omega_ref), the damping against
    /// the frequency of the grid that a phase-locked loop measures at the
    /// bus and a droop k of the power on the frequency.
    VirtualSynchronousMachine {
        /// Inertia constant H in seconds (the kinetic energy at the rated
        /// frequency per rated power). Must be > 0.
        inertia_constant_s: f64,
        /// Damping D: per unit power per per unit frequency deviation. Must
        /// be > 0.
        damping_pu: f64,
        /// What the damping acts against: "reference" (default, the
        /// reference frequency) or "pll" (the frequency of the bus
        /// voltage, from a phase-locked loop).
        #[serde(default, skip_serializing_if = "DampingReference::is_reference")]
        damping_reference: DampingReference,
        /// With "pll": the droop k of the power on the frequency, per unit
        /// power per per unit frequency deviation, >= 0. In the steady
        /// state p = p_ref - k (f - f_ref) / f_rated. Default damping_pu
        /// (the steady state of "reference").
        #[serde(default, skip_serializing_if = "Option::is_none")]
        droop_gain_pu: Option<f64>,
        /// With "pll": natural frequency of the phase-locked loop in Hz,
        /// > 0. Default 20 (as for the grid-following converter).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pll_natural_frequency_hz: Option<f64>,
        /// With "pll": damping of the phase-locked loop, > 0. Default
        /// 0.707.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pll_damping: Option<f64>,
    },
}

/// What the damping of a virtual synchronous machine acts against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DampingReference {
    /// The reference frequency: the machine is the droop 1/D with the lag
    /// 2H/D.
    #[default]
    Reference,
    /// The frequency of the bus voltage from a phase-locked loop.
    Pll,
}

impl DampingReference {
    fn is_reference(&self) -> bool {
        *self == DampingReference::Reference
    }
}

impl ActivePowerControl {
    /// Gain K and time constant T of the lag K / (1 + s T) from the error of
    /// the power to the deviation of the frequency, both in per unit. With
    /// the damping against a phase-locked loop the input of the lag also
    /// holds D (omega_pll - omega_ref) and the lag has D + k in place of D.
    pub fn lag(&self) -> (f64, f64) {
        match *self {
            ActivePowerControl::Droop {
                droop_pu,
                filter_time_constant_s,
            } => (droop_pu, filter_time_constant_s),
            ActivePowerControl::VirtualSynchronousMachine {
                inertia_constant_s,
                damping_pu,
                ..
            } => {
                let total = damping_pu + self.pll_droop().unwrap_or(0.0);
                (1.0 / total, 2.0 * inertia_constant_s / total)
            }
        }
    }

    /// The droop k of a machine damped against a phase-locked loop; `None`
    /// for the other controls.
    pub fn pll_droop(&self) -> Option<f64> {
        match *self {
            ActivePowerControl::VirtualSynchronousMachine {
                damping_pu,
                damping_reference: DampingReference::Pll,
                droop_gain_pu,
                ..
            } => Some(droop_gain_pu.unwrap_or(damping_pu)),
            _ => None,
        }
    }

    /// Natural frequency in Hz and damping of the phase-locked loop of a
    /// machine damped against it.
    pub fn pll(&self) -> Option<(f64, f64)> {
        match *self {
            ActivePowerControl::VirtualSynchronousMachine {
                damping_reference: DampingReference::Pll,
                pll_natural_frequency_hz,
                pll_damping,
                ..
            } => Some((
                pll_natural_frequency_hz.unwrap_or(20.0),
                pll_damping.unwrap_or(0.707),
            )),
            _ => None,
        }
    }
}

/// An LC filter between the converter and its bus, whose capacitor voltage
/// the converter controls: the reactor of the converter (its inner side),
/// a capacitor from the filter node to the star point (with a damping
/// resistance in series) and a grid-side reactor to the bus. A PI control
/// of the capacitor voltage (d and q, the grid-side current and the
/// capacitor current fed forward) gives the reference of the current
/// control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Filter {
    Lc {
        /// Susceptance of the capacitor at the rated frequency in per unit
        /// (its reactive power at 1 per unit of voltage). Must be > 0.
        /// Default 0.05.
        #[serde(default = "default_capacitor_susceptance")]
        capacitor_susceptance_pu: f64,
        /// Resistance in series with the capacitor in per unit, >= 0
        /// (passive damping of the resonance of the filter). Default 0.5.
        #[serde(default = "default_damping_resistance")]
        damping_resistance_pu: f64,
        /// Resistance of the grid-side reactor in per unit. Must be > 0.
        /// Default 0.005.
        #[serde(default = "default_grid_side_resistance")]
        grid_side_resistance_pu: f64,
        /// Reactance of the grid-side reactor at the rated frequency in
        /// per unit. Must be > 0. Default 0.15.
        #[serde(default = "default_grid_side_reactance")]
        grid_side_reactance_pu: f64,
        /// Proportional gain of the control of the capacitor voltage, per
        /// unit current per per unit voltage. Must be > 0. Default 3.
        #[serde(default = "default_voltage_control_proportional")]
        voltage_control_proportional_gain_pu: f64,
        /// Integral gain of the control of the capacitor voltage, per unit
        /// current per per unit voltage and second. Must be > 0. Default
        /// 200.
        #[serde(default = "default_voltage_control_integral")]
        voltage_control_integral_gain_per_s: f64,
        /// Gain of the grid-side current fed forward to the current
        /// reference, >= 0 (0: none, 1: all of it). Default 0.75.
        #[serde(default = "default_current_feedforward")]
        current_feedforward_gain: f64,
    },
}

/// The constants of an LC filter, in per unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LcFilter {
    pub b_c: f64,
    pub r_d: f64,
    pub r_g: f64,
    pub x_g: f64,
    pub k_p: f64,
    pub k_i: f64,
    pub f: f64,
}

impl Filter {
    pub fn lc(&self) -> LcFilter {
        match *self {
            Filter::Lc {
                capacitor_susceptance_pu,
                damping_resistance_pu,
                grid_side_resistance_pu,
                grid_side_reactance_pu,
                voltage_control_proportional_gain_pu,
                voltage_control_integral_gain_per_s,
                current_feedforward_gain,
            } => LcFilter {
                b_c: capacitor_susceptance_pu,
                r_d: damping_resistance_pu,
                r_g: grid_side_resistance_pu,
                x_g: grid_side_reactance_pu,
                k_p: voltage_control_proportional_gain_pu,
                k_i: voltage_control_integral_gain_per_s,
                f: current_feedforward_gain,
            },
        }
    }
}

fn default_capacitor_susceptance() -> f64 {
    0.05
}
fn default_damping_resistance() -> f64 {
    0.5
}
fn default_grid_side_resistance() -> f64 {
    0.005
}
fn default_grid_side_reactance() -> f64 {
    0.15
}
fn default_voltage_control_proportional() -> f64 {
    3.0
}
fn default_voltage_control_integral() -> f64 {
    200.0
}
fn default_current_feedforward() -> f64 {
    0.75
}

/// The LC filter of a grid-forming converter as the solver builds it.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterCircuit {
    /// Capacitance of each phase in farad.
    pub capacitance_f: f64,
    /// Resistance in series with each capacitor in ohm (0: none).
    pub damping_resistance_ohm: f64,
    /// (R, L) phase matrices of the grid-side reactor in ohm and henry.
    pub grid_side: (PhaseMatrix, PhaseMatrix),
}

/// How the current of a grid-forming converter is limited.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CurrentLimitMethod {
    /// The current reference is limited to current_limit_pu with the
    /// priority (current saturation).
    #[default]
    Saturation,
    /// Needs an LC filter. A virtual impedance that grows with the
    /// grid-side current above a threshold is subtracted from the
    /// reference of the capacitor voltage: R = k max(0, |i| - threshold),
    /// X = x_over_r R. The saturation at current_limit_pu stays behind it.
    VirtualImpedance {
        /// Current above which the virtual impedance acts, in per unit.
        /// Must be > 0 and below current_limit_pu. Default (format 0.18 on):
        /// max(1, the current of the operating point, |S| / V; 1e-6 of it
        /// above), so that the converter starts below it; 1 without an operating point or when
        /// that current is at or above current_limit_pu. Before format
        /// 0.18 the default is 1 (reading fills it in).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        threshold_pu: Option<f64>,
        /// k: virtual resistance in per unit per per unit of current above
        /// the threshold, >= 0. Default: the gain with which a fault at the
        /// terminals settles at current_limit_pu for an internal voltage of
        /// 1 per unit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resistance_gain_pu: Option<f64>,
        /// X / R of the virtual impedance, >= 0. Default 5.
        #[serde(default = "default_x_over_r")]
        x_over_r: f64,
        /// Time constant of the lag of the magnitude of the grid-side
        /// current that the virtual impedance follows, in seconds. Must be
        /// > 0. Default 0.02.
        #[serde(default = "default_vi_filter")]
        filter_time_constant_s: f64,
    },
}

impl CurrentLimitMethod {
    fn is_saturation(&self) -> bool {
        *self == CurrentLimitMethod::Saturation
    }

    /// Gives an omitted `threshold_pu` the value 1, the default before
    /// format 0.18 (reading does this for a model of an older version).
    pub fn fill_threshold(&mut self) {
        if let CurrentLimitMethod::VirtualImpedance { threshold_pu, .. } = self {
            threshold_pu.get_or_insert(1.0);
        }
    }
}

/// How the gain of the frequency loop is scaled while the current is
/// limited (format 0.18).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimitGainScaling {
    /// The share of the current that the converter can give,
    /// min(1, current_limit_pu / |i|) of the current before the limit.
    #[default]
    CurrentShare,
    /// From the voltage of the virtual impedance of the current limit,
    /// min(1, |1 - z_l i|) (eq. (25) of Qoria et al. 2020b, with the min
    /// added); needs current_limit_method virtual_impedance.
    VoltageReference,
}

impl LimitGainScaling {
    fn is_current_share(&self) -> bool {
        *self == LimitGainScaling::CurrentShare
    }
}
/// The relative margin of the default threshold above the current of the
/// operating point (`GridFormingConverter::default_threshold`).
pub const THRESHOLD_MARGIN: f64 = 1e-6;

fn default_x_over_r() -> f64 {
    5.0
}
fn default_vi_filter() -> f64 {
    0.02
}

/// The set points of a grid-forming converter. Each is a number or the name
/// of a control signal; when omitted, the value of the operating point.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GridFormingReference {
    /// Active power injected into the bus at the reference frequency, in
    /// MW. Default: that of operating_point, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_power_mw: Option<Setpoint>,
    /// Reactive power injected into the bus at the reference voltage, in
    /// Mvar. Default: that of operating_point, else 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reactive_power_mvar: Option<Setpoint>,
    /// Line-to-line voltage, rms, in kV, at the reactive power of the
    /// reference. Default: that of operating_point, else rated_voltage_kv.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage_kv: Option<Setpoint>,
    /// Frequency at the active power of the reference, in Hz. Default:
    /// rated_frequency_hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_hz: Option<Setpoint>,
}

impl GridFormingReference {
    fn is_empty(&self) -> bool {
        *self == GridFormingReference::default()
    }
}

fn default_droop() -> f64 {
    0.05
}
fn default_filter() -> f64 {
    0.02
}
fn default_reactive_droop() -> f64 {
    0.05
}

/// Averaged model of a grid-forming converter (an inverter of a battery,
/// a STATCOM with storage, a converter of a microgrid): a three-phase
/// voltage source behind its reactor that sets its own frequency and
/// voltage. Its internal voltage E at the angle theta comes from the active
/// power through a frequency droop or a virtual synchronous machine and
/// from the reactive power through a voltage droop; the current reference
/// is the current of E behind the reactor and a virtual impedance, limited
/// to current_limit_pu, and a current control in the frame of theta follows
/// it. The sources follow their signals within a step as sines of the rated
/// frequency. The switching is
/// not represented; the dc side is a constant voltage that only limits the
/// voltage the converter can produce, or two nodes of the circuit.
///
/// Per unit, the phase currents and the dc side are those of the
/// grid-following converter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GridFormingConverter {
    pub name: String,
    pub bus: BusRef,
    /// Star point of the source behind the reactor. Default "gnd". The
    /// converter carries no zero-sequence current.
    #[serde(default = "ground")]
    pub neutral: String,
    /// Rated apparent power in MVA. Must be > 0.
    pub rated_power_mva: f64,
    /// Rated line-to-line voltage, rms, in kV. Must be > 0.
    pub rated_voltage_kv: f64,
    /// Rated frequency in Hz. Must be > 0.
    pub rated_frequency_hz: f64,
    /// Resistance of the reactor in per unit. Must be > 0. Default 0.005.
    #[serde(default = "default_reactor_resistance")]
    pub reactor_resistance_pu: f64,
    /// Reactance of the reactor at the rated frequency in per unit. Must be
    /// > 0. Default 0.15.
    #[serde(default = "default_reactor_reactance")]
    pub reactor_reactance_pu: f64,
    /// How the frequency follows the active power: a droop or a virtual
    /// synchronous machine.
    pub active_power_control: ActivePowerControl,
    /// Change of the voltage per change of the reactive power, both in per
    /// unit. Must be >= 0. Default 0.05.
    #[serde(default = "default_reactive_droop")]
    pub reactive_power_droop_pu: f64,
    /// Time constant of the lag of the measured reactive power in seconds;
    /// 0 for none. Default 0.02.
    #[serde(default = "default_filter")]
    pub reactive_power_filter_time_constant_s: f64,
    /// Gain of the integral of the error of the terminal voltage, in 1/s.
    /// 0 (default): the droop acts on the internal voltage. Above 0 the
    /// terminal voltage reaches the voltage of the droop in the steady state.
    #[serde(default)]
    pub voltage_integral_gain_per_s: f64,
    /// Resistance of the virtual impedance in per unit, in series with the
    /// reactor. Must be >= 0. Default 0.
    #[serde(default)]
    pub virtual_resistance_pu: f64,
    /// Reactance of the virtual impedance in per unit, in series with the
    /// reactor. Must be >= 0. Default 0.
    #[serde(default)]
    pub virtual_reactance_pu: f64,
    /// An LC filter whose capacitor voltage the converter controls. When
    /// omitted: the reactor alone, and the current reference is the
    /// current of the internal voltage behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
    /// How the current is limited: {"type": "saturation"} (default) or
    /// {"type": "virtual_impedance", ...} (needs an LC filter).
    #[serde(default, skip_serializing_if = "CurrentLimitMethod::is_saturation")]
    pub current_limit_method: CurrentLimitMethod,
    /// How the gain of the frequency loop is scaled while the current is
    /// limited: "current_share" (default) or "voltage_reference" (needs
    /// the virtual impedance of current_limit_method). Format 0.18.
    #[serde(default, skip_serializing_if = "LimitGainScaling::is_current_share")]
    pub limit_gain_scaling: LimitGainScaling,
    /// The set points; each defaults to the value of operating_point.
    #[serde(default, skip_serializing_if = "GridFormingReference::is_empty")]
    pub reference: GridFormingReference,
    /// Largest magnitude of the current reference in per unit. Must be > 0.
    /// Default 1.1.
    #[serde(default = "default_current_limit")]
    pub current_limit_pu: f64,
    /// The current that keeps its value at the limit: "active" (d, along
    /// the internal voltage) or "reactive" (q, default).
    #[serde(default)]
    pub priority: CurrentPriority,
    /// Time constant tau of the closed current loop in seconds. Must be > 0.
    /// Default 1e-3.
    #[serde(default = "default_current_time_constant")]
    pub current_time_constant_s: f64,
    /// Voltage of the dc side in kV (as for the grid-following converter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dc_voltage_kv: Option<f64>,
    /// Largest peak phase voltage as a multiple of the dc voltage / 2. Must
    /// be > 0. Default 1.
    #[serde(default = "default_modulation_limit")]
    pub modulation_limit: f64,
    /// [+, -] of the dc side (as for the grid-following converter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dc_nodes: Option<[String; 2]>,
    /// The operating point in the steady-state initialization, as a power
    /// flow gives it. When omitted: the references, if they are numbers, at
    /// their voltage and the angle 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_point: Option<ConverterOperatingPoint>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl GridFormingConverter {
    /// Peak phase voltage at the rated voltage, in volt: 1 per unit.
    pub fn voltage_base_v(&self) -> f64 {
        (2.0_f64 / 3.0).sqrt() * self.rated_voltage_kv * 1e3
    }

    /// Peak phase current at the rated power and voltage, in ampere.
    pub fn current_base_a(&self) -> f64 {
        SQRT_2 * self.rated_power_mva * 1e6 / (3.0_f64.sqrt() * self.rated_voltage_kv * 1e3)
    }

    fn omega(&self) -> f64 {
        2.0 * PI * self.rated_frequency_hz
    }

    /// (R, L) phase matrices of the reactor in ohm and henry.
    pub fn reactor_matrices(&self) -> (PhaseMatrix, PhaseMatrix) {
        let z_base = self.rated_voltage_kv * self.rated_voltage_kv / self.rated_power_mva;
        let (r, l) = (
            self.reactor_resistance_pu * z_base,
            self.reactor_reactance_pu * z_base / self.omega(),
        );
        (
            sequence_matrix(r, ZERO_SEQUENCE_RATIO * r),
            sequence_matrix(l, ZERO_SEQUENCE_RATIO * l),
        )
    }

    /// The constants of the LC filter, if there is one.
    pub fn lc(&self) -> Option<LcFilter> {
        self.filter.as_ref().map(Filter::lc)
    }

    /// The circuit of the LC filter in ohm, henry and farad: the capacitance
    /// of each phase, its series resistance, and the (R, L) phase matrices
    /// of the grid-side reactor.
    pub fn filter_circuit(&self) -> Option<FilterCircuit> {
        let lc = self.lc()?;
        let z_base = self.rated_voltage_kv * self.rated_voltage_kv / self.rated_power_mva;
        let (r, l) = (lc.r_g * z_base, lc.x_g * z_base / self.omega());
        Some(FilterCircuit {
            capacitance_f: lc.b_c / (self.omega() * z_base),
            damping_resistance_ohm: lc.r_d * z_base,
            grid_side: (
                sequence_matrix(r, ZERO_SEQUENCE_RATIO * r),
                sequence_matrix(l, ZERO_SEQUENCE_RATIO * l),
            ),
        })
    }

    /// The current of the operating point, |S| / V in per unit of the
    /// ratings; `None` without an operating point.
    pub fn operating_point_current(&self) -> Option<f64> {
        let op = self.operating_point.as_ref()?;
        let v_kv = op.voltage_kv.unwrap_or(self.rated_voltage_kv);
        Some(
            op.active_power_mw.hypot(op.reactive_power_mvar) / self.rated_power_mva
                * self.rated_voltage_kv
                / v_kv,
        )
    }

    /// The threshold of the virtual impedance of the current limit when
    /// `threshold_pu` is omitted (format 0.18 on): max(1, the current of the
    /// operating point), so that the converter stays at its operating point;
    /// 1 without one or when that current is at or above current_limit_pu.
    /// Above 1 it is the current times 1 + `THRESHOLD_MARGIN` (at most
    /// current_limit_pu), so that the current of the steady state, which
    /// rounding can put 1e-16 above |S| / V, does not make the virtual
    /// impedance act (R of about 1e-16) at t = 0.
    pub fn default_threshold(&self) -> f64 {
        match self.operating_point_current() {
            Some(i) if i.is_finite() && i < self.current_limit_pu && i > 1.0 => {
                (i * (1.0 + THRESHOLD_MARGIN)).min(0.5 * (i + self.current_limit_pu))
            }
            _ => 1.0,
        }
    }

    /// The threshold, the gain k of the virtual impedance of the current
    /// limit (in per unit resistance per per unit current above the
    /// threshold), its X / R and the lag of the current magnitude; `None`
    /// for current saturation. By default k is the gain with which a fault
    /// at the terminals settles at current_limit_pu for an internal voltage
    /// of 1 per unit: |z_0 + k (I_max - I_th) (1 + j sigma)| I_max = 1, with
    /// z_0 the grid-side reactor and the virtual impedance.
    pub fn virtual_impedance(&self) -> Option<(f64, f64, f64, f64)> {
        let CurrentLimitMethod::VirtualImpedance {
            threshold_pu,
            resistance_gain_pu,
            x_over_r,
            filter_time_constant_s,
        } = self.current_limit_method
        else {
            return None;
        };
        let threshold_pu = threshold_pu.unwrap_or_else(|| self.default_threshold());
        let gain = resistance_gain_pu.unwrap_or_else(|| {
            let lc = self.lc().map_or((0.0, 0.0), |lc| (lc.r_g, lc.x_g));
            let (r0, x0) = (
                lc.0 + self.virtual_resistance_pu,
                lc.1 + self.virtual_reactance_pu,
            );
            let current = self.current_limit_pu;
            let target = 1.0 / current;
            // (r0 + R)^2 + (x0 + sigma R)^2 = target^2, the larger root.
            let s = x_over_r;
            let (a, b, c) = (
                1.0 + s * s,
                2.0 * (r0 + s * x0),
                r0 * r0 + x0 * x0 - target * target,
            );
            let added = ((-b + (b * b - 4.0 * a * c).max(0.0).sqrt()) / (2.0 * a)).max(0.0);
            let span = current - threshold_pu;
            if span > 0.0 {
                added / span
            } else {
                0.0
            }
        });
        Some((threshold_pu, gain, x_over_r, filter_time_constant_s))
    }

    /// The current of the sources in the steady-state initialization: with
    /// an LC filter that of the bus and of the capacitor, else that of the
    /// bus (`steady_current`).
    pub fn source_steady_current(&self) -> Option<(f64, f64)> {
        let (rms, angle) = self.steady_current()?;
        let Some(lc) = self.lc() else {
            return Some((rms, angle));
        };
        // Per unit of the ratings (rms phase quantities on the rated phase
        // voltage and current), from the operating point.
        let (v_kv, v_angle) = self.operating_point.as_ref().map_or_else(
            || {
                let [_, _, v, _] = self.setpoints();
                (v.value().unwrap_or(self.rated_voltage_kv), 0.0)
            },
            |o| (o.voltage_kv.unwrap_or(self.rated_voltage_kv), o.angle_deg),
        );
        let i_rated = self.rated_power_mva * 1e6 / (3.0_f64.sqrt() * self.rated_voltage_kv * 1e3);
        let polar = |m: f64, deg: f64| (m * deg.to_radians().cos(), m * deg.to_radians().sin());
        let v = polar(v_kv / self.rated_voltage_kv, v_angle);
        let i = polar(rms / i_rated, angle);
        let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        // v_c = v + z_g i, i_c = v_c / (r_d - j / b_c).
        let z_g = mul((lc.r_g, lc.x_g), i);
        let vc = (v.0 + z_g.0, v.1 + z_g.1);
        let zc = (lc.r_d, -1.0 / lc.b_c);
        let m = zc.0 * zc.0 + zc.1 * zc.1;
        let ic = mul(vc, (zc.0 / m, -zc.1 / m));
        let il = (i.0 + ic.0, i.1 + ic.1);
        Some((il.0.hypot(il.1) * i_rated, il.1.atan2(il.0).to_degrees()))
    }

    /// The voltage of the dc side in volt (as for the grid-following
    /// converter).
    pub fn rated_dc_voltage_v(&self) -> f64 {
        match self.dc_voltage_kv {
            Some(dc) => dc * 1e3,
            None => 2.4 * self.voltage_base_v(),
        }
    }

    /// Largest magnitude of the voltage of the source in per unit.
    pub fn voltage_limit_pu(&self) -> f64 {
        self.modulation_limit * self.rated_dc_voltage_v() / 2.0 / self.voltage_base_v()
    }

    /// The set points [P in MW, Q in Mvar, V in kV, f in Hz], each the
    /// reference, or the value of the operating point, or the default.
    pub fn setpoints(&self) -> [Setpoint; 4] {
        let op = self.operating_point.as_ref();
        let or = |s: &Option<Setpoint>, v: f64| s.clone().unwrap_or(Setpoint::Value(v));
        let r = &self.reference;
        [
            or(&r.active_power_mw, op.map_or(0.0, |o| o.active_power_mw)),
            or(
                &r.reactive_power_mvar,
                op.map_or(0.0, |o| o.reactive_power_mvar),
            ),
            or(
                &r.voltage_kv,
                op.and_then(|o| o.voltage_kv)
                    .unwrap_or(self.rated_voltage_kv),
            ),
            or(&r.frequency_hz, self.rated_frequency_hz),
        ]
    }

    /// The current the converter injects in the steady-state
    /// initialization: rms value in ampere and angle in degrees of phase a.
    /// `None` when there is no operating point and a set point of the
    /// powers or the voltage is a signal.
    pub fn steady_current(&self) -> Option<(f64, f64)> {
        if let Some(op) = &self.operating_point {
            let v_kv = op.voltage_kv.unwrap_or(self.rated_voltage_kv);
            return Some(injection(
                op.active_power_mw,
                op.reactive_power_mvar,
                v_kv,
                op.angle_deg,
            ));
        }
        let [p, q, v, _] = self.setpoints();
        Some(injection(p.value()?, q.value()?, v.value()?, 0.0))
    }

    /// Whether the run starts from the phasor solution.
    fn starts_steady(&self, sim: &Simulation) -> bool {
        sim.initialization == Initialization::SteadyState && self.initialization.in_steady_state()
    }

    /// Name of the signal of the current drawn from the dc side, in ampere.
    pub fn dc_current_signal(&self) -> Option<String> {
        self.dc_nodes
            .as_ref()
            .map(|_| format!("{}.i_dc", self.name))
    }

    /// Names of the signals of the phases that the source follows, in volt.
    pub fn source_signals(&self) -> [String; 3] {
        PHASES.map(|ph| format!("{}.e_abc.{ph}", self.name))
    }

    /// The control blocks of the converter for the run `sim`. Every block is
    /// named `<name>.<...>`.
    pub fn controls(&self, sim: &Simulation) -> Vec<Control> {
        let time_step_s = sim.time_step_s;
        let n = |suffix: &str| format!("{}.{suffix}", self.name);
        let gain = |name: &str, input: &str, gain: f64| {
            Control::Gain(Gain {
                name: n(name),
                input: n(input),
                gain,
            })
        };
        let sum = |name: &str, inputs: &[&str], signs: &[f64]| {
            Control::Sum(Sum {
                name: n(name),
                inputs: inputs.iter().map(|s| n(s)).collect(),
                signs: signs.to_vec(),
            })
        };
        let product = |name: &str, inputs: [&str; 2]| {
            Control::Product(Product {
                name: n(name),
                inputs: inputs.iter().map(|s| n(s)).collect(),
            })
        };
        let constant = |name: &str, value: f64| {
            Control::Constant(Constant {
                name: n(name),
                value,
            })
        };
        let expression = |name: &str, variables: &[(&str, &str)], text: String| {
            Control::Expression(Expression {
                name: n(name),
                inputs: Vec::new(),
                variables: variables
                    .iter()
                    .map(|(k, s)| (k.to_string(), n(s)))
                    .collect(),
                expression: text,
            })
        };
        let (v_base, i_base) = (self.voltage_base_v(), self.current_base_a());
        let omega = self.omega();
        let steady = self.starts_steady(sim);
        let mut c = Vec::with_capacity(80);

        // The terminal quantities, in the stationary frame (angle 0) for the
        // powers, which do not depend on the frame, and the initial angle.
        for ph in PHASES {
            c.push(Control::Measurement(Measurement {
                name: n(&format!("v_{ph}")),
                quantity: Quantity::BranchVoltage {
                    component: self.name.clone(),
                    phase: Some(ph.to_string()),
                },
            }));
        }
        c.push(Control::ThreePhaseMeasurement(ThreePhaseMeasurement {
            name: n("i_abc"),
            quantity: ThreePhaseQuantity::BranchCurrent {
                component: self.name.clone(),
                terminal: None,
            },
        }));
        c.push(constant("angle_zero", 0.0));
        c.push(Control::AbcToDq0(AbcToDq0 {
            name: n("v_alpha_beta"),
            inputs: PHASES.map(|ph| n(&format!("v_{ph}"))),
            angle: n("angle_zero"),
        }));
        c.push(Control::AbcToDq0(AbcToDq0 {
            name: n("i_alpha_beta"),
            inputs: PHASES.map(|ph| n(&format!("i_abc.{ph}"))),
            angle: n("angle_zero"),
        }));
        c.push(gain("v_alpha", "v_alpha_beta.d", 1.0 / v_base));
        c.push(gain("v_beta", "v_alpha_beta.q", 1.0 / v_base));
        c.push(gain("i_alpha", "i_alpha_beta.d", 1.0 / i_base));
        c.push(gain("i_beta", "i_alpha_beta.q", 1.0 / i_base));
        let stationary = [
            ("va", "v_alpha"),
            ("vb", "v_beta"),
            ("ia", "i_alpha"),
            ("ib", "i_beta"),
        ];
        c.push(expression("p", &stationary, "va*ia + vb*ib".to_string()));
        c.push(expression("q", &stationary, "vb*ia - va*ib".to_string()));
        c.push(Control::Function(Function {
            name: n("v_magnitude"),
            function: FunctionKind::Hypot,
            inputs: vec![n("v_alpha"), n("v_beta")],
        }));

        // With an LC filter: the voltage of its capacitor and the current of
        // the sources (through the reactor).
        let lc = self.lc();
        if lc.is_some() {
            for ph in PHASES {
                c.push(Control::Measurement(Measurement {
                    name: n(&format!("vc_{ph}")),
                    quantity: Quantity::BranchVoltage {
                        component: self.name.clone(),
                        phase: Some(format!("filter.{ph}")),
                    },
                }));
                c.push(Control::Measurement(Measurement {
                    name: n(&format!("il_{ph}")),
                    quantity: Quantity::BranchCurrent {
                        component: self.name.clone(),
                        terminal: None,
                        phase: Some(format!("source.{ph}")),
                    },
                }));
            }
        }

        // The internal voltage at t = 0: E e^{j theta} = v + z i, with z the
        // reactor and the virtual impedance (from the phasor solution); with
        // an LC filter E e^{j theta} = v_c + (z_v + z_l) i, v_c of the
        // capacitor, z_v the virtual impedance and z_l that of the current
        // limit at the current of the operating point (0 below its
        // threshold; the lag of the current starts at that current).
        let (rv, xv) = (self.virtual_resistance_pu, self.virtual_reactance_pu);
        let (r, x) = (self.reactor_resistance_pu, self.reactor_reactance_pu);
        let (rt, xt) = (r + rv, x + xv);
        let (e_alpha, e_beta) = if lc.is_some() {
            let (mut a, mut b) = (
                format!("va + ({rv:e})*ia - ({xv:e})*ib"),
                format!("vb + ({rv:e})*ib + ({xv:e})*ia"),
            );
            if let Some((threshold, k, sigma, _)) = self.virtual_impedance() {
                let dr = format!("max(0, ({k:e})*(hypot(ia, ib) - ({threshold:e})))");
                let dx = format!("(({sigma:e})*{dr})");
                a.push_str(&format!(" + {dr}*ia - {dx}*ib"));
                b.push_str(&format!(" + {dr}*ib + {dx}*ia"));
            }
            (a, b)
        } else {
            (
                format!("va + ({rt:e})*ia - ({xt:e})*ib"),
                format!("vb + ({rt:e})*ib + ({xt:e})*ia"),
            )
        };
        if steady {
            let start = if lc.is_some() {
                c.push(Control::AbcToDq0(AbcToDq0 {
                    name: n("vc_alpha_beta"),
                    inputs: PHASES.map(|ph| n(&format!("vc_{ph}"))),
                    angle: n("angle_zero"),
                }));
                c.push(gain("vc_alpha", "vc_alpha_beta.d", 1.0 / v_base));
                c.push(gain("vc_beta", "vc_alpha_beta.q", 1.0 / v_base));
                [
                    ("va", "vc_alpha"),
                    ("vb", "vc_beta"),
                    ("ia", "i_alpha"),
                    ("ib", "i_beta"),
                ]
            } else {
                stationary
            };
            c.push(expression(
                "theta_start",
                &start,
                format!("atan2({e_beta}, {e_alpha})"),
            ));
            c.push(expression(
                "emf_start",
                &start,
                format!("hypot({e_alpha}, {e_beta})"),
            ));
        }

        // The set points in per unit.
        let [p_set, q_set, v_set, f_set] = self.setpoints();
        c.push(p_set.block(n("p_ref"), 1.0 / self.rated_power_mva));
        c.push(q_set.block(n("q_ref"), 1.0 / self.rated_power_mva));
        c.push(v_set.block(n("v_ref"), 1.0 / self.rated_voltage_kv));
        c.push(f_set.block(n("omega_ref"), 1.0 / self.rated_frequency_hz));

        // The power of the frequency loop is the power of the current
        // reference before the limit at the terminal voltage, v_d i_d_cmd +
        // v_q i_q_cmd of the last grid point (the virtual power of [Kkuni
        // and Yang 2024]): without the limit it is the measured power less
        // the lag of the current control, and while the current is limited
        // it still follows the angle, so the stable equilibrium of the loop
        // is that of the converter without a limit (within the limit p_v
        // meets p_ref only beyond the top of its curve, an unstable
        // crossing). Its gain is scaled by the share of the current that the
        // converter can give, min(1, limit / |i_cmd|) of the last grid point,
        // so the frequency moves less while the converter cannot follow its
        // angle (a continuous form of the droop gain cut to a tenth during an
        // overcurrent in [Qoria et al. 2020b]). The voltage integral is held
        // while the current was limited at the last grid point.
        c.push(Control::Delay(Delay {
            name: n("limited_last"),
            input: n("limited"),
            delay_s: time_step_s,
            initial_output: Some(0.0),
        }));
        c.push(Control::Delay(Delay {
            name: n("limit_ratio_last"),
            input: n("limit_ratio"),
            delay_s: time_step_s,
            initial_output: Some(1.0),
        }));
        c.push(Control::Delay(Delay {
            name: n("p_virtual_last"),
            input: n("p_virtual"),
            delay_s: time_step_s,
            initial_output: None,
        }));
        let selector = |name: &str, held: &str, free: &str| {
            Control::Selector(Selector {
                name: n(name),
                condition: n("limited_last"),
                inputs: [n(held), n(free)],
            })
        };

        // The frequency: a lag on the error of the power (droop with its
        // filter, or the swing equation with damping), starting at 0, and
        // the angle.
        c.push(sum("p_error", &["p_ref", "p_virtual_last"], &[1.0, -1.0]));
        // With "voltage_reference" the gain is scaled instead by the
        // magnitude of the reference of the capacitor voltage that the
        // virtual impedance of the limit leaves of 1 per unit, min(1, |1 -
        // z_l i|) of the last grid point (eq. (25) of [Qoria et al. 2020b];
        // the min keeps a leading current from raising the gain), so it acts
        // only while that virtual impedance does.
        let scale = if self.limit_gain_scaling == LimitGainScaling::VoltageReference
            && self.virtual_impedance().is_some()
        {
            c.push(expression(
                "limit_gain",
                &[
                    ("dr", "vi_resistance"),
                    ("dx", "vi_reactance"),
                    ("id", "i_d"),
                    ("iq", "i_q"),
                ],
                "min(1, hypot(1 - (dr*id - dx*iq), dr*iq + dx*id))".to_string(),
            ));
            c.push(Control::Delay(Delay {
                name: n("limit_gain_last"),
                input: n("limit_gain"),
                delay_s: time_step_s,
                initial_output: Some(1.0),
            }));
            "limit_gain_last"
        } else {
            "limit_ratio_last"
        };
        c.push(product("p_error_used", ["p_error", scale]));
        // A machine damped against the frequency of the bus: 2H dw/dt =
        // e - D (w - w_pll) - k (w - w_ref) is the lag of D + k on the error
        // and D (w_pll - w_ref).
        let lag_input = if let (
            Some((f_n, zeta)),
            ActivePowerControl::VirtualSynchronousMachine { damping_pu, .. },
        ) = (self.active_power_control.pll(), &self.active_power_control)
        {
            let omega_n = 2.0 * PI * f_n;
            c.push(Control::Pll(Pll {
                name: n("pll"),
                inputs: PHASES.map(|ph| n(&format!("v_{ph}"))),
                nominal_frequency_hz: self.rated_frequency_hz,
                rated_amplitude: v_base,
                proportional_gain: 2.0 * zeta * omega_n,
                integral_gain_per_s: omega_n * omega_n,
                initial_angle_rad: None,
                hold: None,
                hold_angle_inputs: None,
                hold_angle_minimum_pu: None,
            }));
            c.push(gain(
                "omega_pll",
                "pll.frequency_hz",
                1.0 / self.rated_frequency_hz,
            ));
            c.push(expression(
                "p_damping",
                &[("w", "omega_pll"), ("r", "omega_ref")],
                format!("({damping_pu:e})*(w - r)"),
            ));
            c.push(sum(
                "p_error_damped",
                &["p_error_used", "p_damping"],
                &[1.0, 1.0],
            ));
            "p_error_damped"
        } else {
            "p_error_used"
        };
        let (k, t) = self.active_power_control.lag();
        c.push(Control::Lag(Lag {
            name: n("delta_omega"),
            input: n(lag_input),
            gain: k,
            time_constant_s: t,
            minimum: None,
            maximum: None,
            initial_input: Some(0.0),
        }));
        c.push(sum("omega", &["omega_ref", "delta_omega"], &[1.0, 1.0]));
        c.push(gain("frequency_hz", "omega", self.rated_frequency_hz));
        c.push(Control::Integrator(Integrator {
            name: n("theta"),
            input: n("omega"),
            gain_per_s: omega,
            initial_value: if steady {
                StartValue::Signal(n("theta_start"))
            } else {
                StartValue::Value(
                    self.operating_point
                        .as_ref()
                        .map_or(0.0, |o| o.angle_deg.to_radians()),
                )
            },
            minimum: Some(LimitValue::Value(0.0)),
            maximum: Some(LimitValue::Value(TAU)),
            wrap: true,
        }));

        // The terminal quantities in the frame of the internal voltage.
        c.push(Control::AbcToDq0(AbcToDq0 {
            name: n("v_dq"),
            inputs: PHASES.map(|ph| n(&format!("v_{ph}"))),
            angle: n("theta"),
        }));
        c.push(Control::AbcToDq0(AbcToDq0 {
            name: n("i_dq"),
            inputs: PHASES.map(|ph| n(&format!("i_abc.{ph}"))),
            angle: n("theta"),
        }));
        c.push(gain("v_d", "v_dq.d", 1.0 / v_base));
        c.push(gain("v_q", "v_dq.q", 1.0 / v_base));
        c.push(gain("i_d", "i_dq.d", 1.0 / i_base));
        c.push(gain("i_q", "i_dq.q", 1.0 / i_base));
        c.push(Control::Function(Function {
            name: n("i_magnitude"),
            function: FunctionKind::Hypot,
            inputs: vec![n("i_d"), n("i_q")],
        }));
        if lc.is_some() {
            c.push(Control::AbcToDq0(AbcToDq0 {
                name: n("vc_dq"),
                inputs: PHASES.map(|ph| n(&format!("vc_{ph}"))),
                angle: n("theta"),
            }));
            c.push(Control::AbcToDq0(AbcToDq0 {
                name: n("il_dq"),
                inputs: PHASES.map(|ph| n(&format!("il_{ph}"))),
                angle: n("theta"),
            }));
            c.push(gain("vc_d", "vc_dq.d", 1.0 / v_base));
            c.push(gain("vc_q", "vc_dq.q", 1.0 / v_base));
            c.push(gain("il_d", "il_dq.d", 1.0 / i_base));
            c.push(gain("il_q", "il_dq.q", 1.0 / i_base));
            // The magnitude of the current of the sources (the converter
            // side), which the saturation limits; i_magnitude is that of
            // the grid side.
            c.push(Control::Function(Function {
                name: n("il_magnitude"),
                function: FunctionKind::Hypot,
                inputs: vec![n("il_d"), n("il_q")],
            }));
        }

        // The magnitude of the internal voltage: the voltage droop, and the
        // integral of the error of the terminal voltage or the offset that
        // makes the start the operating point.
        let t_q = self.reactive_power_filter_time_constant_s;
        let q_measured = if t_q > 0.0 {
            c.push(Control::Lag(Lag {
                name: n("q_filtered"),
                input: n("q"),
                gain: 1.0,
                time_constant_s: t_q,
                minimum: None,
                maximum: None,
                initial_input: None,
            }));
            "q_filtered"
        } else {
            "q"
        };
        c.push(sum("q_error", &["q_ref", q_measured], &[1.0, -1.0]));
        c.push(gain("q_droop", "q_error", self.reactive_power_droop_pu));
        c.push(sum("v_droop", &["v_ref", "q_droop"], &[1.0, 1.0]));
        if steady {
            c.push(sum("emf_offset", &["emf_start", "v_droop"], &[1.0, -1.0]));
        }
        let k_v = self.voltage_integral_gain_per_s;
        let integral = if k_v > 0.0 {
            c.push(sum("v_error", &["v_droop", "v_magnitude"], &[1.0, -1.0]));
            c.push(gain("v_integral_rate", "v_error", k_v));
            c.push(constant("zero", 0.0));
            c.push(selector("v_integral_input", "zero", "v_integral_rate"));
            c.push(Control::Integrator(Integrator {
                name: n("v_integral"),
                input: n("v_integral_input"),
                gain_per_s: 1.0,
                initial_value: if steady {
                    StartValue::Signal(n("emf_offset"))
                } else {
                    StartValue::Value(0.0)
                },
                minimum: None,
                maximum: None,
                wrap: false,
            }));
            true
        } else if steady {
            c.push(Control::InitialValue(InitialValue {
                name: n("v_integral"),
                input: n("emf_offset"),
            }));
            true
        } else {
            false
        };
        if integral {
            c.push(sum("emf", &["v_droop", "v_integral"], &[1.0, 1.0]));
        } else {
            c.push(sum("emf", &["v_droop"], &[1.0]));
        }

        let kp = x / (omega * self.current_time_constant_s);
        // Without a filter the current reference is the current of E behind
        // the reactor and the virtual impedance. With an LC filter it is the
        // output of the control of the capacitor voltage, and the circuit of
        // E behind the grid-side reactor and the virtual impedance gives the
        // virtual current that the frequency loop takes (its power and its
        // share of the limit) in its place.
        //
        // With a virtual impedance as the current limit, the virtual circuit
        // takes its impedance z_l at most at its value at t = 0 (0 when the
        // operating point is below the threshold): an operating point above
        // the threshold is a steady state, and during a fault the frequency
        // loop still takes the current of the circuit without the impedance
        // of the overcurrent.
        let virtual_current = if let Some(lc) = lc {
            self.virtual_circuit(&mut c, time_step_s, &lc);
            self.lc_reference(&mut c, &lc, steady);
            [("d", "i_d_virtual"), ("q", "i_q_virtual")]
        } else {
            self.reference_circuit(&mut c, time_step_s, (rt, xt), "cmd");
            [("d", "i_d_cmd"), ("q", "i_q_cmd")]
        };
        let command = [("d", "i_d_cmd"), ("q", "i_q_cmd")];
        let limit = self.current_limit_pu;
        c.push(expression(
            "limited",
            &command,
            format!("hypot(d, q) > {limit:e}"),
        ));
        if self.virtual_impedance().is_some() {
            // Either limit acts: the saturation or the virtual impedance
            // (W296 reads it).
            c.push(expression(
                "limit_active",
                &[("l", "limited"), ("r", "vi_resistance")],
                "max(l, r > 0)".to_string(),
            ));
        }
        // The share of that current that the converter can give, and the
        // power of that reference at the terminal voltage (the frequency
        // loop takes both).
        c.push(expression(
            "limit_ratio",
            &virtual_current,
            format!("min(1, {limit:e} / hypot(d, q))"),
        ));
        c.push(expression(
            "p_virtual",
            &[
                ("vd", "v_d"),
                ("vq", "v_q"),
                ("d", virtual_current[0].1),
                ("q", virtual_current[1].1),
            ],
            "vd*d + vq*q".to_string(),
        ));
        c.push(Control::DqLimiter(DqLimiter {
            name: n("i_ref"),
            d: n("i_d_cmd"),
            q: n("i_q_cmd"),
            maximum: LimitValue::Value(limit),
            priority: match self.priority {
                CurrentPriority::Active => DqPriority::D,
                CurrentPriority::Reactive => DqPriority::Q,
            },
            priority_signal: None,
        }));

        // The dc side: its voltage and the limit of the source it gives.
        if let Some([plus, minus]) = &self.dc_nodes {
            let mut terms = Vec::new();
            let mut signs = Vec::new();
            for (k, (dc, sign)) in [(plus, 1.0), (minus, -1.0)].into_iter().enumerate() {
                if dc != GROUND {
                    c.push(Control::Measurement(Measurement {
                        name: n(&format!("v_dc_{k}")),
                        quantity: Quantity::NodeVoltage { node: dc.clone() },
                    }));
                    terms.push(n(&format!("v_dc_{k}")));
                    signs.push(sign);
                }
            }
            c.push(Control::Sum(Sum {
                name: n("v_dc"),
                inputs: terms,
                signs,
            }));
            c.push(gain(
                "e_max_unlimited",
                "v_dc",
                self.modulation_limit / 2.0 / v_base,
            ));
            c.push(Control::Limiter(Limiter {
                name: n("e_max"),
                input: n("e_max_unlimited"),
                minimum: Some(LimitValue::Value(0.0)),
                maximum: None,
            }));
        }

        // The current control of the grid-following converter (PI on each
        // axis, the terminal voltage fed forward, the axes decoupled), which
        // the current follows with 1 / (tau s + 1). Within the limit of the
        // dc side. With an LC filter the current of the sources and the
        // voltage of the capacitor, at the two ends of the reactor.
        let (cur_d, cur_q, volt_d, volt_q) = if lc.is_some() {
            ("il_d", "il_q", "vc_d", "vc_q")
        } else {
            ("i_d", "i_q", "v_d", "v_q")
        };
        c.push(sum("i_error_d", &["i_ref.d", cur_d], &[1.0, -1.0]));
        c.push(sum("i_error_q", &["i_ref.q", cur_q], &[1.0, -1.0]));
        c.push(gain("decoupling_d", cur_q, -x));
        c.push(gain("decoupling_q", cur_d, x));
        c.push(sum("ff_d", &[volt_d, "decoupling_d"], &[1.0, 1.0]));
        c.push(sum("ff_q", &[volt_q, "decoupling_q"], &[1.0, 1.0]));
        c.push(gain("r_i_d", cur_d, r));
        c.push(gain("r_i_q", cur_q, r));
        c.push(Control::PiDq(PiDq {
            name: n("e"),
            inputs: [n("i_error_d"), n("i_error_q")],
            feedforward: Some([n("ff_d"), n("ff_q")]),
            proportional_gain: kp,
            integral_gain_per_s: r / self.current_time_constant_s,
            initial_integral: [
                StartValue::Signal(n("r_i_d")),
                StartValue::Signal(n("r_i_q")),
            ],
            output_max: Some(match self.dc_nodes {
                Some(_) => LimitValue::Signal(n("e_max")),
                None => LimitValue::Value(self.voltage_limit_pu()),
            }),
            hold: None,
        }));

        // The power the dc side gives.
        if self.dc_nodes.is_some() {
            c.push(product("e_d_i_d", ["e.d", cur_d]));
            c.push(product("e_q_i_q", ["e.q", cur_q]));
            c.push(sum("p_dc", &["e_d_i_d", "e_q_i_q"], &[1.0, 1.0]));
            c.push(gain("p_dc_w", "p_dc", self.rated_power_mva * 1e6));
            c.push(Control::Limiter(Limiter {
                name: n("v_dc_divisor"),
                input: n("v_dc"),
                minimum: Some(LimitValue::Value(0.1 * self.rated_dc_voltage_v())),
                maximum: None,
            }));
            c.push(Control::Quotient(Quotient {
                name: n("i_dc"),
                inputs: [n("p_dc_w"), n("v_dc_divisor")],
                minimum_denominator: None,
            }));
        }

        // Back to phase voltages in volt, with the angle of the next grid
        // point: the source follows its signals one time step late.
        c.push(gain("e_d_v", "e.d", v_base));
        c.push(gain("e_q_v", "e.q", v_base));
        c.push(gain("one_step", "omega", omega * time_step_s));
        c.push(sum("theta_e", &["theta", "one_step"], &[1.0, 1.0]));
        c.push(Control::Dq0ToAbc(Dq0ToAbc {
            name: n("e_abc"),
            d: n("e_d_v"),
            q: n("e_q_v"),
            zero: None,
            angle: n("theta_e"),
        }));
        c
    }

    /// The current reference without a filter: the current that the
    /// internal voltage E (on the d axis) drives through the reactor and the
    /// virtual impedance, z = r + j x, solved as that circuit in the frame
    /// of theta, (x / omega0) di/dt = E - v - z i, with the trapezoidal rule
    /// from one grid point to the next (a dynamic virtual impedance). At
    /// t = 0 it starts at its steady state (E - v) / z. It is limited to
    /// current_limit_pu with the priority, and the current control follows
    /// it.
    fn reference_circuit(
        &self,
        c: &mut Vec<Control>,
        time_step_s: f64,
        (rt, xt): (f64, f64),
        stem: &str,
    ) {
        let n = |suffix: &str| format!("{}.{suffix}", self.name);
        let expression = |name: &str, variables: &[(&str, &str)], text: String| {
            Control::Expression(Expression {
                name: n(name),
                inputs: Vec::new(),
                variables: variables
                    .iter()
                    .map(|(k, s)| (k.to_string(), n(s)))
                    .collect(),
                expression: text,
            })
        };
        let sum = |name: &str, inputs: &[&str], signs: &[f64]| {
            Control::Sum(Sum {
                name: n(name),
                inputs: inputs.iter().map(|s| n(s)).collect(),
                signs: signs.to_vec(),
            })
        };
        let gain = |name: &str, input: &str, gain: f64| {
            Control::Gain(Gain {
                name: n(name),
                input: n(input),
                gain,
            })
        };
        let constant = |name: &str, value: f64| {
            Control::Constant(Constant {
                name: n(name),
                value,
            })
        };
        let omega = self.omega();
        // The names of the signals: those of the current reference without a
        // filter (stem "cmd"), else of the virtual current.
        let steady = |axis: &str| match stem {
            "cmd" => format!("i_{axis}_steady"),
            _ => format!("i_{axis}_{stem}_steady"),
        };
        let own = |name: &str| match stem {
            "cmd" => name.to_string(),
            _ => format!("{name}_{stem}"),
        };
        let z2 = rt * rt + xt * xt;
        let (g, b) = (rt / z2, xt / z2);
        let terms = [("e", "emf"), ("vd", "v_d"), ("vq", "v_q")];
        c.push(expression(
            &steady("d"),
            &terms,
            format!("({g:e})*(e - vd) - ({b:e})*vq"),
        ));
        c.push(expression(
            &steady("q"),
            &terms,
            format!("-({g:e})*vq - ({b:e})*(e - vd)"),
        ));
        // d + j q of the circuit: d/dt i = a i + k u, a = -omega0 (r + j x)
        // / x, k = omega0 / x, u = (E - v_d) + j (-v_q); the trapezoidal
        // rule gives i_n = c1 i_{n-1} + c2 (u_{n-1} + u_n).
        let (half, k) = (time_step_s / 2.0, omega / xt);
        let a = (-k * rt, -k * xt);
        let num = (1.0 + half * a.0, half * a.1);
        let den = (1.0 - half * a.0, -half * a.1);
        let den2 = den.0 * den.0 + den.1 * den.1;
        let c1 = (
            (num.0 * den.0 + num.1 * den.1) / den2,
            (num.1 * den.0 - num.0 * den.1) / den2,
        );
        let c2 = (half * k * den.0 / den2, -half * k * den.1 / den2);
        c.push(sum(&own("u_d"), &["emf", "v_d"], &[1.0, -1.0]));
        c.push(gain(&own("u_q"), "v_q", -1.0));
        c.push(constant(&own("one"), 1.0));
        c.push(Control::Delay(Delay {
            name: n(&own("started")),
            input: n(&own("one")),
            delay_s: time_step_s,
            initial_output: Some(0.0),
        }));
        for axis in ["d", "q"] {
            c.push(Control::Delay(Delay {
                name: n(&own(&format!("u_{axis}_last"))),
                input: n(&own(&format!("u_{axis}"))),
                delay_s: time_step_s,
                initial_output: None,
            }));
            c.push(Control::Delay(Delay {
                name: n(&format!("i_{axis}_{stem}_delayed")),
                input: n(&format!("i_{axis}_{stem}")),
                delay_s: time_step_s,
                initial_output: Some(0.0),
            }));
            c.push(Control::Selector(Selector {
                name: n(&format!("i_{axis}_{stem}_last")),
                condition: n(&own("started")),
                inputs: [n(&format!("i_{axis}_{stem}_delayed")), n(&steady(axis))],
            }));
        }
        let (last_d, last_q) = (format!("i_d_{stem}_last"), format!("i_q_{stem}_last"));
        let (ud, uq, pd, pq) = (own("u_d"), own("u_q"), own("u_d_last"), own("u_q_last"));
        let circuit = [
            ("id", last_d.as_str()),
            ("iq", last_q.as_str()),
            ("ud", ud.as_str()),
            ("uq", uq.as_str()),
            ("pd", pd.as_str()),
            ("pq", pq.as_str()),
        ];
        c.push(expression(
            &format!("i_d_{stem}"),
            &circuit,
            format!(
                "({:e})*id - ({:e})*iq + ({:e})*(pd + ud) - ({:e})*(pq + uq)",
                c1.0, c1.1, c2.0, c2.1
            ),
        ));
        c.push(expression(
            &format!("i_q_{stem}"),
            &circuit,
            format!(
                "({:e})*id + ({:e})*iq + ({:e})*(pd + ud) + ({:e})*(pq + uq)",
                c1.1, c1.0, c2.1, c2.0
            ),
        ));
    }

    /// With an LC filter, the virtual current that the frequency loop takes:
    /// the current of E behind the grid-side reactor at the frequency of
    /// theta and the virtual impedance, (x_t / omega0) di/dt = E - v - (r_t +
    /// j (x_g omega + x_v)) i with x_t = x_g + x_v, solved with the
    /// trapezoidal rule from one grid point to the next at the frequency
    /// omega of the grid point. In a steady state it is the grid-side
    /// current of the converter at any frequency (v_c = E - z_v i), so its
    /// power is the measured power, and it still follows the angle while
    /// the current is limited. With a virtual impedance as the current
    /// limit, its impedance z_l = R (1 + j sigma) is added at most at its
    /// value at t = 0, min(R, R(0)): an operating point above the threshold
    /// is then a steady state too (v_c = E - (z_v + z_l) i), and while a
    /// fault raises z_l the circuit keeps that of the operating point, so
    /// the frequency loop takes the current before the limit as without
    /// it. At t = 0 it starts at its steady state.
    fn virtual_circuit(&self, c: &mut Vec<Control>, time_step_s: f64, lc: &LcFilter) {
        let n = |suffix: &str| format!("{}.{suffix}", self.name);
        let expression = |name: &str, variables: &[(&str, &str)], text: String| {
            Control::Expression(Expression {
                name: n(name),
                inputs: Vec::new(),
                variables: variables
                    .iter()
                    .map(|(k, s)| (k.to_string(), n(s)))
                    .collect(),
                expression: text,
            })
        };
        let (rv, xv) = (self.virtual_resistance_pu, self.virtual_reactance_pu);
        let (rt, xg) = (lc.r_g + rv, lc.x_g);
        let alpha = self.omega() * time_step_s / (2.0 * (xg + xv));
        // u = E - v, and the impedance r_t + j x with x = x_g omega + x_v,
        // and with the limit its virtual impedance dr + j dx on top (taken
        // as quasi-static: the inductance of the circuit stays x_g + x_v).
        let limit = self.virtual_impedance();
        let (r, x) = if limit.is_some() {
            (
                format!("(({rt:e}) + dr)"),
                format!("(({xg:e})*w + ({xv:e}) + dx)"),
            )
        } else {
            (format!("({rt:e})"), format!("(({xg:e})*w + ({xv:e}))"))
        };
        let mut terms = vec![("e", "emf"), ("vd", "v_d"), ("vq", "v_q"), ("w", "omega")];
        let limit_terms = [
            ("dr", "vi_resistance_virtual"),
            ("dx", "vi_reactance_virtual"),
        ];
        if let Some((_, _, sigma, _)) = limit {
            // The resistance of the limit at most at its value at t = 0
            // (that of the operating point), and its reactance.
            c.push(Control::InitialValue(InitialValue {
                name: n("vi_resistance_start"),
                input: n("vi_resistance"),
            }));
            c.push(expression(
                "vi_resistance_virtual",
                &[("r", "vi_resistance"), ("s", "vi_resistance_start")],
                "min(r, s)".to_string(),
            ));
            c.push(Control::Gain(Gain {
                name: n("vi_reactance_virtual"),
                input: n("vi_resistance_virtual"),
                gain: sigma,
            }));
            terms.extend(limit_terms);
        }
        let m = format!("({r}*{r} + {x}*{x})");
        c.push(expression(
            "i_d_virtual_steady",
            &terms,
            format!("({r}*(e - vd) - {x}*vq) / {m}"),
        ));
        c.push(expression(
            "i_q_virtual_steady",
            &terms,
            format!("(-{r}*vq - {x}*(e - vd)) / {m}"),
        ));
        c.push(Control::Sum(Sum {
            name: n("u_d_virtual"),
            inputs: vec![n("emf"), n("v_d")],
            signs: vec![1.0, -1.0],
        }));
        c.push(Control::Gain(Gain {
            name: n("u_q_virtual"),
            input: n("v_q"),
            gain: -1.0,
        }));
        c.push(Control::Constant(Constant {
            name: n("one_virtual"),
            value: 1.0,
        }));
        c.push(Control::Delay(Delay {
            name: n("started_virtual"),
            input: n("one_virtual"),
            delay_s: time_step_s,
            initial_output: Some(0.0),
        }));
        for axis in ["d", "q"] {
            c.push(Control::Delay(Delay {
                name: n(&format!("u_{axis}_virtual_last")),
                input: n(&format!("u_{axis}_virtual")),
                delay_s: time_step_s,
                initial_output: None,
            }));
            c.push(Control::Delay(Delay {
                name: n(&format!("i_{axis}_virtual_delayed")),
                input: n(&format!("i_{axis}_virtual")),
                delay_s: time_step_s,
                initial_output: Some(0.0),
            }));
            c.push(Control::Selector(Selector {
                name: n(&format!("i_{axis}_virtual_last")),
                condition: n("started_virtual"),
                inputs: [
                    n(&format!("i_{axis}_virtual_delayed")),
                    n(&format!("i_{axis}_virtual_steady")),
                ],
            }));
        }
        // i_n = (B i_{n-1} + alpha (u_n + u_{n-1})) / A, A = 1 + alpha (r_t
        // + j x), B = 2 - A.
        let mut circuit = vec![
            ("id", "i_d_virtual_last"),
            ("iq", "i_q_virtual_last"),
            ("ud", "u_d_virtual"),
            ("uq", "u_q_virtual"),
            ("pd", "u_d_virtual_last"),
            ("pq", "u_q_virtual_last"),
            ("w", "omega"),
        ];
        let ar = if limit.is_some() {
            circuit.extend(limit_terms);
            format!("(1 + ({alpha:e})*{r})")
        } else {
            format!("(1 + ({:e}))", alpha * rt)
        };
        let ai = format!("(({alpha:e})*{x})");
        let nd = format!("((2 - {ar})*id + {ai}*iq + ({alpha:e})*(ud + pd))");
        let nq = format!("((2 - {ar})*iq - {ai}*id + ({alpha:e})*(uq + pq))");
        let a2 = format!("({ar}*{ar} + {ai}*{ai})");
        c.push(expression(
            "i_d_virtual",
            &circuit,
            format!("({nd}*{ar} + {nq}*{ai}) / {a2}"),
        ));
        c.push(expression(
            "i_q_virtual",
            &circuit,
            format!("({nq}*{ar} - {nd}*{ai}) / {a2}"),
        ));
    }

    /// The current reference with an LC filter: a PI control of the
    /// capacitor voltage v_c in the frame of theta toward v* = E - (z_v +
    /// z_l) i, with i the grid-side current, z_v the virtual impedance and
    /// z_l that of the current limit (0 below its threshold):
    /// i_cmd = k_p (v* - v_c) + phi + F i + j b_c v_c,
    /// dphi/dt = k_i (v* - v_c), held while the current was limited at the
    /// last grid point. At t = 0 v* = v_c, and phi starts at the current of
    /// the sources less the feedforward.
    fn lc_reference(&self, c: &mut Vec<Control>, lc: &LcFilter, steady: bool) {
        let n = |suffix: &str| format!("{}.{suffix}", self.name);
        let expression = |name: &str, variables: &[(&str, &str)], text: String| {
            Control::Expression(Expression {
                name: n(name),
                inputs: Vec::new(),
                variables: variables
                    .iter()
                    .map(|(k, s)| (k.to_string(), n(s)))
                    .collect(),
                expression: text,
            })
        };
        let (rv, xv) = (self.virtual_resistance_pu, self.virtual_reactance_pu);
        let mut terms = vec![("e", "emf"), ("id", "i_d"), ("iq", "i_q")];
        let (mut d_ref, mut q_ref) = (
            format!("e - ({rv:e})*id + ({xv:e})*iq"),
            format!("-({rv:e})*iq - ({xv:e})*id"),
        );
        if let Some((threshold, k, sigma, t_vi)) = self.virtual_impedance() {
            c.push(Control::Lag(Lag {
                name: n("i_magnitude_filtered"),
                input: n("i_magnitude"),
                gain: 1.0,
                time_constant_s: t_vi,
                minimum: None,
                maximum: None,
                initial_input: None,
            }));
            c.push(expression(
                "vi_resistance",
                &[("m", "i_magnitude_filtered")],
                format!("max(0, ({k:e})*(m - ({threshold:e})))"),
            ));
            c.push(Control::Gain(Gain {
                name: n("vi_reactance"),
                input: n("vi_resistance"),
                gain: sigma,
            }));
            terms.extend([("dr", "vi_resistance"), ("dx", "vi_reactance")]);
            d_ref.push_str(" - dr*id + dx*iq");
            q_ref.push_str(" - dr*iq - dx*id");
        }
        c.push(expression("v_d_ref", &terms, d_ref));
        c.push(expression("v_q_ref", &terms, q_ref));
        c.push(Control::Constant(Constant {
            name: n("v_control_zero"),
            value: 0.0,
        }));
        let LcFilter { b_c, f, .. } = *lc;
        for axis in ["d", "q"] {
            c.push(Control::Sum(Sum {
                name: n(&format!("v_error_{axis}")),
                inputs: vec![n(&format!("v_{axis}_ref")), n(&format!("vc_{axis}"))],
                signs: vec![1.0, -1.0],
            }));
        }
        // The integrals are held while the reference was limited at the last
        // grid point (as the integral of the voltage magnitude).
        for axis in ["d", "q"] {
            c.push(Control::Selector(Selector {
                name: n(&format!("v_control_input_{axis}")),
                condition: n("limited_last"),
                inputs: [n("v_control_zero"), n(&format!("v_error_{axis}"))],
            }));
        }
        let state = [
            ("ld", "il_d"),
            ("lq", "il_q"),
            ("id", "i_d"),
            ("iq", "i_q"),
            ("vd", "vc_d"),
            ("vq", "vc_q"),
        ];
        if steady {
            c.push(expression(
                "v_control_start_d",
                &state,
                format!("ld - ({f:e})*id + ({b_c:e})*vq"),
            ));
            c.push(expression(
                "v_control_start_q",
                &state,
                format!("lq - ({f:e})*iq - ({b_c:e})*vd"),
            ));
        }
        for axis in ["d", "q"] {
            c.push(Control::Integrator(Integrator {
                name: n(&format!("v_control_{axis}")),
                input: n(&format!("v_control_input_{axis}")),
                gain_per_s: lc.k_i,
                initial_value: if steady {
                    StartValue::Signal(n(&format!("v_control_start_{axis}")))
                } else {
                    StartValue::Value(0.0)
                },
                minimum: None,
                maximum: None,
                wrap: false,
            }));
        }
        let k_p = lc.k_p;
        let command = [
            ("ed", "v_error_d"),
            ("eq", "v_error_q"),
            ("pd", "v_control_d"),
            ("pq", "v_control_q"),
            ("id", "i_d"),
            ("iq", "i_q"),
            ("vd", "vc_d"),
            ("vq", "vc_q"),
        ];
        c.push(expression(
            "i_d_cmd",
            &command,
            format!("({k_p:e})*ed + pd + ({f:e})*id - ({b_c:e})*vq"),
        ));
        c.push(expression(
            "i_q_cmd",
            &command,
            format!("({k_p:e})*eq + pq + ({f:e})*iq + ({b_c:e})*vd"),
        ));
    }
}

impl ComponentSpec for GridFormingConverter {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "grid_forming_converter"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_12
    }
    fn node_names(&self) -> Vec<String> {
        let mut v = bus_and_neutral(&self.bus, &self.neutral);
        if let Some(dc) = &self.dc_nodes {
            v.extend(dc.iter().cloned());
        }
        v
    }
    fn terminals(&self) -> Vec<Terminal> {
        let mut v = super::bus_and_neutral_terminals(&self.bus, &self.neutral);
        if let Some(dc) = &self.dc_nodes {
            v.push(Terminal::node("dc_nodes[0]", &dc[0]));
            v.push(Terminal::node("dc_nodes[1]", &dc[1]));
        }
        v
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_bus_and_neutral(&self.name, &self.bus, &self.neutral, p, d);
        if let Some(dc) = &self.dc_nodes {
            for (k, n) in dc.iter().enumerate() {
                check::node_name(d, n, format!("{p}.dc_nodes[{k}]"));
            }
            let name = &self.name;
            if dc[0] == dc[1] {
                check::same_node(
                    d,
                    format!("{p}.dc_nodes"),
                    format!("both dc terminals of \"{name}\" are node \"{}\"", dc[0]),
                );
            } else if let Some(n) = dc.iter().find(|n| self.bus.nodes().contains(*n)) {
                check::same_node(
                    d,
                    format!("{p}.dc_nodes"),
                    format!("a dc terminal of \"{name}\" is the phase node \"{n}\" of its bus"),
                );
            }
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        let must_be_positive = |d: &mut Vec<Diagnostic>, field: &str, v: f64, hint: &str| {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        };
        let not_negative = |d: &mut Vec<Diagnostic>, field: &str, v: f64, hint: &str| {
            if !v.is_finite() || v < 0.0 {
                range_error(d, p, name, field, v, hint);
            }
        };
        for (field, v, hint) in [
            (
                "rated_power_mva",
                self.rated_power_mva,
                "The rated apparent power must be > 0 MVA.",
            ),
            (
                "rated_voltage_kv",
                self.rated_voltage_kv,
                "The rated line-to-line voltage must be > 0 kV.",
            ),
            (
                "rated_frequency_hz",
                self.rated_frequency_hz,
                "Frequency must be > 0 Hz, for example 50 or 60.",
            ),
            (
                "reactor_resistance_pu",
                self.reactor_resistance_pu,
                "The resistance of the reactor must be > 0 per unit (it sets the integral gain \
                 R / tau of the current control), for example 0.005.",
            ),
            (
                "reactor_reactance_pu",
                self.reactor_reactance_pu,
                "The reactance of the reactor must be > 0 per unit, for example 0.15.",
            ),
            (
                "current_limit_pu",
                self.current_limit_pu,
                "The current limit must be > 0 per unit, for example 1.1.",
            ),
            (
                "current_time_constant_s",
                self.current_time_constant_s,
                "The time constant of the current control must be > 0 s, for example 1e-3.",
            ),
            (
                "modulation_limit",
                self.modulation_limit,
                "Use 1 for sinusoidal modulation or 1.155 with third-harmonic injection.",
            ),
        ] {
            must_be_positive(d, field, v, hint);
        }
        if let Some(dc) = self.dc_voltage_kv {
            must_be_positive(
                d,
                "dc_voltage_kv",
                dc,
                "The dc voltage must be > 0 kV; omit the field for a voltage limit of 1.2 per unit.",
            );
        }
        match self.active_power_control {
            ActivePowerControl::Droop {
                droop_pu,
                filter_time_constant_s,
            } => {
                must_be_positive(
                    d,
                    "active_power_control.droop_pu",
                    droop_pu,
                    "The droop must be > 0 per unit of frequency per unit of power, for example \
                     0.05 (5 %).",
                );
                must_be_positive(
                    d,
                    "active_power_control.filter_time_constant_s",
                    filter_time_constant_s,
                    "The lag of the measured power must be > 0 s, for example 0.02: it is the \
                     state that holds the frequency while the current is limited.",
                );
            }
            ActivePowerControl::VirtualSynchronousMachine {
                inertia_constant_s,
                damping_pu,
                damping_reference,
                droop_gain_pu,
                pll_natural_frequency_hz,
                pll_damping,
            } => {
                must_be_positive(
                    d,
                    "active_power_control.inertia_constant_s",
                    inertia_constant_s,
                    "The inertia constant must be > 0 s, for example 2.",
                );
                must_be_positive(
                    d,
                    "active_power_control.damping_pu",
                    damping_pu,
                    "The damping must be > 0 per unit of power per unit of frequency, for \
                     example 20 (the droop 1 / D = 5 %).",
                );
                if let Some(k) = droop_gain_pu {
                    not_negative(
                        d,
                        "active_power_control.droop_gain_pu",
                        k,
                        "The droop must be >= 0 per unit of power per unit of frequency, for \
                         example 20 (5 %); 0 brings the power back to its reference.",
                    );
                }
                if let Some(f) = pll_natural_frequency_hz {
                    must_be_positive(
                        d,
                        "active_power_control.pll_natural_frequency_hz",
                        f,
                        "The natural frequency of the phase-locked loop must be > 0 Hz, for \
                         example 20.",
                    );
                }
                if let Some(z) = pll_damping {
                    must_be_positive(
                        d,
                        "active_power_control.pll_damping",
                        z,
                        "The damping of the phase-locked loop must be > 0, for example 0.707.",
                    );
                }
                if damping_reference == DampingReference::Reference {
                    for (field, given) in [
                        ("droop_gain_pu", droop_gain_pu.is_some()),
                        (
                            "pll_natural_frequency_hz",
                            pll_natural_frequency_hz.is_some(),
                        ),
                        ("pll_damping", pll_damping.is_some()),
                    ] {
                        if given {
                            d.push(Diagnostic::error(
                                "E291",
                                format!("{p}.active_power_control.{field}"),
                                format!(
                                    "\"{name}\" damps its frequency against the reference \
                                     frequency: {field} has no effect"
                                ),
                                "Set \"damping_reference\": \"pll\" to damp against the \
                                 frequency of the bus from a phase-locked loop, or remove the \
                                 field.",
                            ));
                        }
                    }
                }
            }
        }
        if let Some(lc) = self.lc() {
            let f = |k: &str| format!("filter.{k}");
            for (field, v, hint) in [
                (
                    "capacitor_susceptance_pu",
                    lc.b_c,
                    "The susceptance of the filter capacitor must be > 0 per unit, for example \
                     0.05.",
                ),
                (
                    "grid_side_resistance_pu",
                    lc.r_g,
                    "The resistance of the grid-side reactor must be > 0 per unit, for example \
                     0.005.",
                ),
                (
                    "grid_side_reactance_pu",
                    lc.x_g,
                    "The reactance of the grid-side reactor must be > 0 per unit, for example \
                     0.15.",
                ),
                (
                    "voltage_control_proportional_gain_pu",
                    lc.k_p,
                    "The proportional gain of the voltage control must be > 0 per unit, for \
                     example 3.",
                ),
                (
                    "voltage_control_integral_gain_per_s",
                    lc.k_i,
                    "The integral gain of the voltage control must be > 0 per unit per second, \
                     for example 200.",
                ),
            ] {
                must_be_positive(d, &f(field), v, hint);
            }
            not_negative(
                d,
                &f("damping_resistance_pu"),
                lc.r_d,
                "The damping resistance must be >= 0 per unit; for example 0.5; 0 leaves it out.",
            );
            not_negative(
                d,
                &f("current_feedforward_gain"),
                lc.f,
                "The gain of the current fed forward must be >= 0, for example 0.75; 0 leaves \
                 it out.",
            );
        }
        if let CurrentLimitMethod::VirtualImpedance {
            threshold_pu,
            resistance_gain_pu,
            x_over_r,
            filter_time_constant_s,
        } = self.current_limit_method
        {
            must_be_positive(
                d,
                "current_limit_method.filter_time_constant_s",
                filter_time_constant_s,
                "The lag of the current magnitude must be > 0 s, for example 0.02.",
            );
            if self.filter.is_none() {
                d.push(Diagnostic::error(
                    "E291",
                    format!("{p}.current_limit_method"),
                    format!(
                        "\"{name}\" limits its current by a virtual impedance but has no LC \
                         filter: the virtual impedance acts on the reference of the capacitor \
                         voltage"
                    ),
                    "Give the converter \"filter\": {\"type\": \"lc\"}, or use \
                     {\"type\": \"saturation\"}.",
                ));
            }
            let threshold_pu = threshold_pu.unwrap_or_else(|| self.default_threshold());
            if !positive(threshold_pu) || threshold_pu >= self.current_limit_pu {
                range_error(
                    d,
                    p,
                    name,
                    "current_limit_method.threshold_pu",
                    threshold_pu,
                    "The threshold must be > 0 and below current_limit_pu, for example 1 with a \
                     limit of 1.1.",
                );
            }
            if let Some(k) = resistance_gain_pu {
                not_negative(
                    d,
                    "current_limit_method.resistance_gain_pu",
                    k,
                    "The gain must be >= 0 per unit of resistance per unit of current; omit it \
                     for the gain with which a fault at the terminals settles at the limit.",
                );
            }
            not_negative(
                d,
                "current_limit_method.x_over_r",
                x_over_r,
                "X / R of the virtual impedance must be >= 0, for example 5.",
            );
        }
        if self.limit_gain_scaling == LimitGainScaling::VoltageReference
            && self.current_limit_method.is_saturation()
        {
            d.push(Diagnostic::error(
                "E293",
                format!("{p}.limit_gain_scaling"),
                format!(
                    "\"{name}\" scales the gain of its frequency loop by the voltage of the \
                     virtual impedance of its current limit, but limits its current by \
                     saturation: the gain would never be scaled"
                ),
                "Give the converter \"current_limit_method\": {\"type\": \
                 \"virtual_impedance\"} (with \"filter\": {\"type\": \"lc\"}), or omit \
                 limit_gain_scaling (\"current_share\": the share of the current that the \
                 converter can give).",
            ));
        }
        not_negative(
            d,
            "reactive_power_droop_pu",
            self.reactive_power_droop_pu,
            "The voltage droop must be >= 0 per unit, for example 0.05; 0 holds the voltage.",
        );
        not_negative(
            d,
            "reactive_power_filter_time_constant_s",
            self.reactive_power_filter_time_constant_s,
            "A time constant must be >= 0 s; 0 leaves the lag out.",
        );
        not_negative(
            d,
            "voltage_integral_gain_per_s",
            self.voltage_integral_gain_per_s,
            "The gain must be >= 0 1/s; 0 lets the droop act on the internal voltage.",
        );
        not_negative(
            d,
            "virtual_resistance_pu",
            self.virtual_resistance_pu,
            "The resistance of the virtual impedance must be >= 0 per unit; 0 leaves it out.",
        );
        not_negative(
            d,
            "virtual_reactance_pu",
            self.virtual_reactance_pu,
            "The reactance of the virtual impedance must be >= 0 per unit; 0 leaves it out.",
        );
        let number = |d: &mut Vec<Diagnostic>, field: &str, v: Option<f64>| {
            if v.is_some_and(|v| !v.is_finite()) {
                range_error(
                    d,
                    p,
                    name,
                    field,
                    v.unwrap_or(f64::NAN),
                    "Use a finite number, or the name of a control signal.",
                );
            }
        };
        let r = &self.reference;
        number(
            d,
            "reference.active_power_mw",
            r.active_power_mw.as_ref().and_then(Setpoint::value),
        );
        number(
            d,
            "reference.reactive_power_mvar",
            r.reactive_power_mvar.as_ref().and_then(Setpoint::value),
        );
        for (field, s, hint) in [
            (
                "reference.voltage_kv",
                &r.voltage_kv,
                "The voltage of the reference must be > 0 kV, or the name of a control signal.",
            ),
            (
                "reference.frequency_hz",
                &r.frequency_hz,
                "The frequency of the reference must be > 0 Hz, or the name of a control signal.",
            ),
        ] {
            if let Some(v) = s.as_ref().and_then(Setpoint::value) {
                must_be_positive(d, field, v, hint);
            }
        }
        if let Some(op) = &self.operating_point {
            number(
                d,
                "operating_point.active_power_mw",
                Some(op.active_power_mw),
            );
            number(
                d,
                "operating_point.reactive_power_mvar",
                Some(op.reactive_power_mvar),
            );
            number(d, "operating_point.angle_deg", Some(op.angle_deg));
            if let Some(v) = op.voltage_kv {
                must_be_positive(
                    d,
                    "operating_point.voltage_kv",
                    v,
                    "The line-to-line voltage of the bus at the operating point must be > 0 kV.",
                );
            }
        }
        if d.iter().any(|e| e.path.starts_with(p)) {
            return;
        }
        let limit = self.voltage_limit_pu();
        if limit < 1.0 {
            d.push(Diagnostic::warning(
                "W293",
                format!("{p}.dc_voltage_kv"),
                format!(
                    "\"{name}\" can produce at most {limit:.3} per unit of its rated voltage: \
                     the dc voltage limits it below the voltage of the bus"
                ),
                format!(
                    "The peak phase voltage is limited to modulation_limit * dc_voltage_kv / 2. \
                     For a limit of 1.2 per unit use dc_voltage_kv = {:.4} (or omit the field).",
                    2.4 * self.voltage_base_v() / 1e3 / self.modulation_limit
                ),
            ));
        }
        if let Some(op) = &self.operating_point {
            // Set points that are numbers and differ from the operating
            // point: the run leaves it at once.
            let differs = |s: &Option<Setpoint>, v: f64| {
                s.as_ref()
                    .and_then(Setpoint::value)
                    .is_some_and(|s| (s - v).abs() > 0.01 * self.rated_power_mva)
            };
            if differs(&r.active_power_mw, op.active_power_mw)
                || differs(&r.reactive_power_mvar, op.reactive_power_mvar)
            {
                d.push(Diagnostic::warning(
                    "W292",
                    format!("{p}.operating_point"),
                    format!(
                        "the operating point of \"{name}\" ({} MW, {} Mvar) is not its reference: \
                         the converter moves to the reference from t = 0 on",
                        op.active_power_mw, op.reactive_power_mvar
                    ),
                    "Omit the powers of the reference (they then are those of the operating \
                     point), or give the operating point the powers of the reference. For a \
                     change during the run, make the reference a signal (a step block).",
                ));
            }
            // A current above the limit at the start.
            let current = self.operating_point_current().unwrap_or(0.0);
            if current > self.current_limit_pu {
                d.push(Diagnostic::warning(
                    "W295",
                    format!("{p}.operating_point"),
                    format!(
                        "the operating point of \"{name}\" needs {current:.3} per unit of \
                         current, above current_limit_pu = {}: the converter starts at its \
                         limit, holds its frequency and leaves the operating point",
                        self.current_limit_pu
                    ),
                    "Raise current_limit_pu above the current of the operating point, or give \
                     an operating point within the rating (|S| / V in per unit). With an LC \
                     filter the limit acts on the current of the sources (the converter side), \
                     which also carries the current of the capacitor: leave a margin of about \
                     capacitor_susceptance_pu.",
                ));
            } else if let Some((threshold, gain, sigma, _)) = self.virtual_impedance() {
                // Above the threshold the virtual impedance of the limit acts
                // in the steady state: the converter starts in it (E and the
                // virtual circuit take that impedance), but a steep virtual
                // impedance makes that steady state unstable.
                if current > threshold {
                    let r = gain * (current - threshold);
                    d.push(Diagnostic::warning(
                        "W297",
                        format!("{p}.operating_point"),
                        format!(
                            "the operating point of \"{name}\" needs {current:.3} per unit of \
                             current, above threshold_pu = {threshold} of its virtual impedance: \
                             it starts in a steady state with the virtual impedance acting (R = \
                             {r:.4} per unit), which is unstable when the virtual impedance is \
                             steep (gain {gain:.3} per unit with x_over_r = {sigma}; with the \
                             defaults behind a short-circuit ratio of 10 it swings near 100 Hz \
                             with filter_time_constant_s = 0.02 s, and its reactive power drifts \
                             away with 0.05 to 0.2 s)"
                        ),
                        "Omit current_limit_method.threshold_pu: from format \"0.18\" on its \
                         default is just above the current of the operating point (in a model of \
                         an older version also set \"version\" to \"0.18\", which changes that \
                         default for every grid-forming converter of the model). Or raise \
                         threshold_pu above the current of the operating point (|S| / V in per \
                         unit) and current_limit_pu above the threshold (without resistance_gain_pu the default gain grows as 1 / \
                         (current_limit_pu - threshold_pu)), or give an operating point below \
                         the threshold. A smaller resistance_gain_pu (0.1 per unit stayed at the \
                         operating point behind short-circuit ratios of 10 and 3) also keeps the \
                         steady state, but then the saturation at current_limit_pu holds most of \
                         the current of a fault.",
                    ));
                }
            }
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        let (h, tau) = (sim.time_step_s, self.current_time_constant_s);
        if positive(tau) && h / tau > DEAD_TIME_RATIO {
            d.push(Diagnostic::warning(
                "W290",
                format!("{p}.current_time_constant_s"),
                format!(
                    "the time step ({h:e} s) is {:.2} of the time constant of the current \
                     control of \"{name}\" ({tau:e} s): the dead time of one step makes the \
                     current overshoot",
                    h / tau
                ),
                "The controls reach the circuit one time step late. Keep time_step_s below 0.2 \
                 current_time_constant_s for a response close to the first-order lag; above \
                 0.37 it overshoots, and from 1.57 on the loop is unstable. Reduce time_step_s \
                 or raise current_time_constant_s.",
            ));
        }
        if self.starts_steady(sim) && self.steady_current().is_none() {
            d.push(Diagnostic::warning(
                "W291",
                p.to_string(),
                format!(
                    "\"{name}\" has no operating_point and its references are signals: it \
                     injects no current in the phasor solution"
                ),
                "Give \"operating_point\" the powers the converter injects at t = 0 and the \
                 voltage and angle of its bus, as a power flow gives them. If the converter \
                 starts without current, the warning can be ignored.",
            ));
        }
    }
    fn current_suffixes(&self) -> Option<Vec<String>> {
        let mut v = super::phase_suffixes(&[""]);
        if self.dc_nodes.is_some() {
            v.push(".dc".to_string());
        }
        if self.filter.is_some() {
            v.extend(super::phase_suffixes(&[".source"]));
        }
        Some(v)
    }
    fn voltage_suffixes(&self) -> Option<Vec<String>> {
        self.filter
            .as_ref()
            .map(|_| super::phase_suffixes(&["", ".filter"]))
    }
    fn connections(&self) -> Vec<(String, String)> {
        let mut v = neutral_pairs(&self.bus, &self.neutral);
        if let Some([a, b]) = &self.dc_nodes {
            v.push((a.clone(), b.clone()));
        }
        v
    }
    fn branches(&self, _t: f64) -> Vec<Branch> {
        neutral_pairs(&self.bus, &self.neutral)
            .into_iter()
            .map(|(a, b)| Branch::Conductance(a, b))
            .collect()
    }
    fn series_impedance(&self) -> Option<(SquareMatrix, SquareMatrix, &'static str)> {
        let ratings = [
            self.rated_power_mva,
            self.rated_voltage_kv,
            self.rated_frequency_hz,
            self.reactor_resistance_pu,
        ];
        if !ratings.into_iter().all(positive) {
            return None;
        }
        let (r, l) = self.reactor_matrices();
        Some((square(&r), square(&l), "reactor_reactance_pu"))
    }
    fn series_impedances(&self) -> Vec<(SquareMatrix, SquareMatrix, String)> {
        let mut v: Vec<_> = self
            .series_impedance()
            .into_iter()
            .map(|(r, l, f)| (r, l, f.to_string()))
            .collect();
        if let (false, Some(fc)) = (v.is_empty(), self.filter_circuit()) {
            let lc = self.lc().expect("a filter");
            if positive(lc.r_g) && positive(lc.x_g) {
                let (r, l) = fc.grid_side;
                v.push((
                    square(&r),
                    square(&l),
                    "filter.grid_side_reactance_pu".to_string(),
                ));
            }
        }
        v
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        let r = &self.reference;
        [
            ("reference.active_power_mw", &r.active_power_mw),
            ("reference.reactive_power_mvar", &r.reactive_power_mvar),
            ("reference.voltage_kv", &r.voltage_kv),
            ("reference.frequency_hz", &r.frequency_hz),
        ]
        .into_iter()
        .filter_map(|(field, s)| s.as_ref().and_then(Setpoint::signal).map(|s| (field, s)))
        .collect()
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::Sine(self.rated_frequency_hz)
    }
    fn sine_frequency(&self) -> Option<f64> {
        Some(self.rated_frequency_hz)
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "grid_forming_converter",
            category: "circuit",
            summary: "Averaged grid-forming converter (version 0.12; inverter of a battery, a converter of a microgrid): a three-phase voltage source behind its reactor that sets its own frequency and voltage. The internal voltage E at the angle theta follows the active power through a frequency droop with a lag of the measured power or a virtual synchronous machine (the same first-order lag: H = T/(2 m), D = 1/m), and the reactive power through a voltage droop with an optional integral of the terminal voltage. The current reference is the current of E behind the reactor and a virtual impedance (that circuit solved within the controls), limited to current_limit_pu with priority (current saturation), and a PI current control in the frame of theta follows it; the frequency loop takes the power of the reference before the limit (the virtual power) with its gain scaled by limit/|i_cmd| (version 0.18: or by eq. (25) of Qoria et al. 2020b, limit_gain_scaling), and while the limit acts the voltage integral is held. Version 0.13 adds an LC filter with a PI control of its capacitor voltage (filter), a current limit by a virtual impedance (current_limit_method) and the damping of the machine against the frequency of a phase-locked loop (damping_reference). No switching; the dc side is constant, or two nodes of the circuit (as for the grid-following converter). In the steady-state initialization it starts from the operating point of a power flow. Its control blocks are the signals <name>.<...>: theta, frequency_hz, omega, delta_omega, p, q, v_d, v_q, i_d, i_q, emf, v_droop, i_d_cmd, i_q_cmd, limited, limit_ratio, p_virtual, i_ref.d, i_ref.q, e.d, e.q (per unit of the ratings) and more.",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the converter into the bus; branch voltages U(<name>.a) are V(bus.p) - V(neutral). Powers are injected into the bus; positive reactive power is that of a capacitor. Per unit: voltages on the peak phase voltage sqrt(2/3) rated_voltage_kv, currents on the peak rated current. The d axis is the internal voltage (angle theta, cosine of phase a), the q axis 90 degrees ahead; a positive i_q absorbs reactive power.",
            parameters: vec![
                p("name", "", true, "Unique name: letters, digits, '_', '-', '.'. Also the prefix of the names of its control signals."),
                p("bus", "", true, BUS),
                p("neutral", "", false, "Node of the star point of the source behind the reactor. Default \"gnd\"."),
                p("rated_power_mva", "MVA", true, "Rated apparent power, > 0: the base of the per-unit values."),
                p("rated_voltage_kv", "kV", true, "Rated line-to-line voltage, rms, > 0."),
                p("rated_frequency_hz", "Hz", true, "Rated frequency, > 0."),
                p("reactor_resistance_pu", "pu", false, "Resistance of the reactor, > 0. Default 0.005."),
                p("reactor_reactance_pu", "pu", false, "Reactance of the reactor at the rated frequency, > 0. Default 0.15."),
                p("active_power_control", "pu, s", true, "{\"type\":\"droop\",\"droop_pu\":..,\"filter_time_constant_s\":..} (omega = omega_ref + m (p_ref - p) / (1 + s T); defaults 0.05 and 0.02 s, both > 0) | {\"type\":\"virtual_synchronous_machine\",\"inertia_constant_s\":..,\"damping_pu\":..} (2 H d(omega)/dt = p_ref - p - D (omega - omega_ref); both > 0). Version 0.13: with \"damping_reference\": \"pll\" the damping acts against the frequency of the bus from a phase-locked loop and a droop k is added, 2 H d(omega)/dt = p_ref - p - D (omega - omega_pll) - k (omega - omega_ref), with \"droop_gain_pu\" k (>= 0, default D), \"pll_natural_frequency_hz\" (default 20) and \"pll_damping\" (default 0.707); in the steady state p = p_ref - k (f - f_ref) / f_rated."),
                p("reactive_power_droop_pu", "pu", false, "Voltage droop n_q, >= 0: v = v_ref + n_q (q_ref - q). Default 0.05."),
                p("reactive_power_filter_time_constant_s", "s", false, "Time constant of the lag of the measured reactive power, >= 0 (0: none). Default 0.02."),
                p("voltage_integral_gain_per_s", "1/s", false, "Gain of the integral of (v_ref + n_q (q_ref - q)) - |v_terminal| added to the internal voltage, >= 0. 0 (default): the droop acts on the internal voltage."),
                p("virtual_resistance_pu", "pu", false, "Resistance of the virtual impedance in series with the reactor, >= 0. Default 0."),
                p("virtual_reactance_pu", "pu", false, "Reactance of the virtual impedance in series with the reactor, >= 0. Default 0."),
                p("filter", "pu, 1/s", false, "Version 0.13. {\"type\":\"lc\",\"capacitor_susceptance_pu\":..,\"damping_resistance_pu\":..,\"grid_side_resistance_pu\":..,\"grid_side_reactance_pu\":..,\"voltage_control_proportional_gain_pu\":..,\"voltage_control_integral_gain_per_s\":..,\"current_feedforward_gain\":..}: an LC filter (the reactor, a capacitor to the star point behind its damping resistance, a grid-side reactor to the bus; defaults 0.05, 0.5, 0.005, 0.15, 3, 200 and 0.75) whose capacitor voltage v_c a PI control holds at E - z_v i (i the grid-side current): i_ref = k_p (v* - v_c) + k_i integral + F i + j b_c v_c, followed by the current control of the sources. Omitted: the reactor alone, the current reference the current of E behind it. Signals vc_d, vc_q, il_d, il_q, il_magnitude (the magnitude of the current of the sources, which the saturation limits; i_magnitude is the grid-side current), v_d_ref, v_q_ref, v_control_d, v_control_q, i_d_virtual, i_q_virtual; columns I(<name>.source.a) and U(<name>.filter.a)."),
                p("current_limit_method", "pu, s", false, "Version 0.13. {\"type\":\"saturation\"} (default) | {\"type\":\"virtual_impedance\",\"threshold_pu\":..,\"resistance_gain_pu\":..,\"x_over_r\":..,\"filter_time_constant_s\":..} (needs filter): R = k max(0, |i|_f - threshold), X = x_over_r R subtracted from the reference of the capacitor voltage, |i|_f the grid-side current behind a lag; defaults: threshold_pu max(1, the current |S|/V of operating_point, times 1 + 1e-6) from version 0.18 (1 without an operating point, when that current is at or above current_limit_pu, and before version 0.18), the gain with which a fault at the terminals settles at current_limit_pu for E = 1, 5 and 0.02 s. The saturation at current_limit_pu stays behind it (signals vi_resistance, vi_reactance, limit_active)."),
                p("limit_gain_scaling", "", false, "Version 0.18. How the gain of the frequency loop is scaled while the current is limited: current_share (default): min(1, current_limit_pu / |i|) of the current before the limit (signal limit_ratio); voltage_reference: min(1, |1 - z_l i|), z_l the virtual impedance of current_limit_method (needs it, else E293; eq. (25) of Qoria et al. 2020b, signal limit_gain)."),
                p("reference", "MW, Mvar, kV, Hz", false, "{\"active_power_mw\":..,\"reactive_power_mvar\":..,\"voltage_kv\":..,\"frequency_hz\":..}: each a number or the name of a control signal. Omitted ones are those of operating_point (else 0 MW, 0 Mvar, rated_voltage_kv), and rated_frequency_hz."),
                p("current_limit_pu", "pu", false, "Largest magnitude of the current reference, > 0. Default 1.1."),
                p("priority", "", false, "active | reactive: the current (along the internal voltage, or 90 degrees ahead) that keeps its value at the limit. Default reactive."),
                p("current_time_constant_s", "s", false, "Time constant tau of the closed current loop, > 0. Keep time_step_s below 0.2 tau. Default 1e-3."),
                p("dc_voltage_kv", "kV", false, "Voltage of the dc side, > 0 (as for grid_following_converter)."),
                p("modulation_limit", "", false, "Largest peak phase voltage as a multiple of the dc voltage / 2. Default 1."),
                p("dc_nodes", "", false, "[+, -] of the dc side (as for grid_following_converter): the converter draws i_dc = P/V_dc from dc_nodes[0] through itself to dc_nodes[1]."),
                p("operating_point", "MW, Mvar, kV, deg", false, "{\"active_power_mw\":..,\"reactive_power_mvar\":..,\"voltage_kv\":..,\"angle_deg\":..}, as a power flow gives them. In the steady-state initialization the converter injects conj(S / (3 V)), and its angle and internal voltage start from the phasor solution (E e^{j theta} = v + z i). Without the steady-state initialization it starts from rest at angle_deg with E = v_ref."),
            ],
            example: json!({"type": "grid_forming_converter", "name": "BESS1", "bus": "b3", "neutral": "gnd",
                "rated_power_mva": 2.0, "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
                "reactor_resistance_pu": 0.005, "reactor_reactance_pu": 0.15,
                "active_power_control": {"type": "virtual_synchronous_machine", "inertia_constant_s": 2.0, "damping_pu": 20.0},
                "reactive_power_droop_pu": 0.05, "reactive_power_filter_time_constant_s": 0.02,
                "voltage_integral_gain_per_s": 0.0, "virtual_resistance_pu": 0.0, "virtual_reactance_pu": 0.05,
                "reference": {"active_power_mw": 1.5, "reactive_power_mvar": "q_command", "voltage_kv": 6.6, "frequency_hz": 50.0},
                "current_limit_pu": 1.1, "priority": "reactive", "current_time_constant_s": 0.001,
                "dc_voltage_kv": 12.0, "modulation_limit": 1.155,
                "operating_point": {"active_power_mw": 1.5, "reactive_power_mvar": 0.2, "voltage_kv": 6.55, "angle_deg": -3.2}}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{evaluation_plan, signal_names};

    fn converter(extra: serde_json::Value) -> GridFormingConverter {
        let mut v = json!({"name": "G1", "bus": "b1", "rated_power_mva": 2.0, "rated_voltage_kv": 6.6,
            "rated_frequency_hz": 50.0, "active_power_control": {"type": "droop"},
            "operating_point": {"active_power_mw": 1.0, "reactive_power_mvar": 0.2, "voltage_kv": 6.5, "angle_deg": 5.0}});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_default_threshold_follows_the_operating_point_and_the_version() {
        // 2 MVA at 6.6 kV; (P, Q) in MW and Mvar at 6.5 kV: |S| / V in per
        // unit of the ratings.
        let at = |p: f64, q: f64, limit: f64| {
            let mut g = converter(json!({"current_limit_pu": limit,
                "current_limit_method": {"type": "virtual_impedance"}}));
            g.operating_point = Some(
                serde_json::from_value(json!({"active_power_mw": p, "reactive_power_mvar": q,
                    "voltage_kv": 6.5, "angle_deg": 5.0}))
                .unwrap(),
            );
            g
        };
        let current = |p: f64, q: f64| p.hypot(q) / 2.0 * 6.6 / 6.5;
        assert_eq!(at(1.6, 0.2, 1.1).default_threshold(), 1.0);
        let i = current(2.1, 0.3);
        assert!(i > 1.0 && i < 1.1);
        let th = i * (1.0 + THRESHOLD_MARGIN);
        assert_eq!(at(2.1, 0.3, 1.1).default_threshold(), th);
        assert_eq!(at(2.1, 0.3, 1.1).virtual_impedance().unwrap().0, th);
        // At or above the limit (W295), and without an operating point: 1.
        assert_eq!(at(2.3, 0.0, 1.1).default_threshold(), 1.0);
        let mut g = at(2.1, 0.3, 1.1);
        g.operating_point = None;
        assert_eq!(g.default_threshold(), 1.0);
        // A threshold written out is kept.
        let mut g = at(2.1, 0.3, 1.1);
        g.current_limit_method =
            serde_json::from_value(json!({"type": "virtual_impedance", "threshold_pu": 0.9}))
                .unwrap();
        assert_eq!(g.virtual_impedance().unwrap().0, 0.9);

        // Reading fills in 1 before format 0.18 and leaves it out from it on.
        let model = |version: &str| {
            json!({"format": "openkeito-model", "version": version,
                "simulation": {"time_step_s": 5e-5, "end_time_s": 0.1},
                "components": [{"type": "grid_forming_converter", "name": "G1", "bus": "b1",
                    "rated_power_mva": 2.0, "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
                    "active_power_control": {"type": "droop"}, "filter": {"type": "lc"},
                    "current_limit_method": {"type": "virtual_impedance"},
                    "operating_point": {"active_power_mw": 2.1, "reactive_power_mvar": 0.3,
                        "voltage_kv": 6.5}}]})
            .to_string()
        };
        let threshold = |version: &str| {
            let m = crate::parse_str(&model(version)).unwrap().0;
            let crate::components::Component::GridFormingConverter(g) = &m.components[0] else {
                unreachable!()
            };
            match g.current_limit_method {
                CurrentLimitMethod::VirtualImpedance { threshold_pu, .. } => {
                    (threshold_pu, g.virtual_impedance().unwrap().0)
                }
                CurrentLimitMethod::Saturation => unreachable!(),
            }
        };
        assert_eq!(threshold("0.13"), (Some(1.0), 1.0));
        assert_eq!(threshold("0.17"), (Some(1.0), 1.0));
        assert_eq!(threshold("0.18"), (None, th));
    }

    fn simulation(steady: bool) -> Simulation {
        let mut s: Simulation =
            serde_json::from_value(json!({"time_step_s": 5e-5, "end_time_s": 0.1})).unwrap();
        if steady {
            s.initialization = Initialization::SteadyState;
        }
        s
    }

    #[test]
    fn droop_and_virtual_machine_are_one_lag() {
        let c = converter(json!({}));
        assert_eq!(c.active_power_control.lag(), (0.05, 0.02));
        let c = converter(json!({"active_power_control":
            {"type": "virtual_synchronous_machine", "inertia_constant_s": 0.2, "damping_pu": 20.0}}));
        let (k, t) = c.active_power_control.lag();
        assert!((k - 0.05).abs() < 1e-15 && (t - 0.02).abs() < 1e-15);
    }

    #[test]
    fn the_set_points_default_to_the_operating_point() {
        let c = converter(json!({}));
        let [p, q, v, f] = c.setpoints();
        assert_eq!([p, q, v, f], [1.0, 0.2, 6.5, 50.0].map(Setpoint::Value),);
        let c = converter(json!({"reference": {"active_power_mw": "p_cmd", "frequency_hz": 49.0}}));
        let [p, _, _, f] = c.setpoints();
        assert_eq!(p, Setpoint::Signal("p_cmd".into()));
        assert_eq!(f, Setpoint::Value(49.0));
        // The current of the operating point.
        let (rms, angle) = c.steady_current().unwrap();
        assert!((rms - 1.0198039e6 / (3.0_f64.sqrt() * 6500.0)).abs() < 1e-3);
        assert!((angle - 5.0 + (0.2_f64).atan().to_degrees()).abs() < 1e-12);
        // Without one, the references at their voltage.
        let mut c = converter(json!({"reference": {"active_power_mw": 1.0, "voltage_kv": 6.0}}));
        c.operating_point = None;
        let (rms, _) = c.steady_current().unwrap();
        assert!((rms - 1e6 / (3.0_f64.sqrt() * 6000.0)).abs() < 1e-9);
        c.reference.voltage_kv = Some(Setpoint::Signal("v".into()));
        assert_eq!(c.steady_current(), None);
    }

    #[test]
    fn the_blocks_carry_the_name_and_close_their_loop_through_delays() {
        for (extra, steady) in [
            (json!({}), true),
            (json!({}), false),
            (
                json!({"voltage_integral_gain_per_s": 5.0, "reactive_power_filter_time_constant_s": 0.0}),
                true,
            ),
            (
                json!({"voltage_integral_gain_per_s": 5.0, "dc_nodes": ["dcp", "gnd"]}),
                false,
            ),
            (json!({"filter": {"type": "lc"}}), true),
            (json!({"filter": {"type": "lc"}}), false),
            (
                json!({"filter": {"type": "lc"}, "current_limit_method": {"type": "virtual_impedance"},
                    "virtual_reactance_pu": 0.05, "dc_nodes": ["dcp", "gnd"]}),
                true,
            ),
            (
                json!({"active_power_control": {"type": "virtual_synchronous_machine",
                    "inertia_constant_s": 2.0, "damping_pu": 20.0, "damping_reference": "pll"}}),
                true,
            ),
        ] {
            let c = converter(extra);
            let blocks = c.controls(&simulation(steady));
            assert!(blocks.iter().all(|b| b.name().starts_with("G1.")));
            let names = signal_names(&blocks);
            for b in &blocks {
                for (_, input) in b.inputs() {
                    assert!(names.iter().any(|n| n == input), "{input} of {}", b.name());
                }
            }
            for s in [
                "G1.theta",
                "G1.frequency_hz",
                "G1.omega",
                "G1.delta_omega",
                "G1.p",
                "G1.q",
                "G1.v_d",
                "G1.v_q",
                "G1.i_d",
                "G1.i_q",
                "G1.emf",
                "G1.v_droop",
                "G1.i_d_cmd",
                "G1.i_q_cmd",
                "G1.limited",
                "G1.i_ref.d",
                "G1.i_ref.q",
                "G1.e.d",
                "G1.e.q",
            ] {
                assert!(names.iter().any(|n| n == s), "{s} is missing");
            }
            for s in c.source_signals() {
                assert!(names.contains(&s), "{s} is missing");
            }
            // The loops of blocks close through delays of one step (the
            // limit of the last grid point, the circuit of the reference or
            // of the virtual current, which with an LC filter reads the
            // frequency): the first block of each is a delay, so one pass
            // gives its values and a second confirms them. Without a filter
            // there is one. The powers do not depend on the angle.
            let plan = evaluation_plan(&blocks, 5e-5).unwrap();
            let loops: Vec<_> = plan.iter().filter(|g| g.iterate).collect();
            assert_eq!(loops.len(), if c.filter.is_some() { 2 } else { 1 });
            for l in &loops {
                let first = &blocks[l.blocks[0]];
                assert_eq!(first.type_name(), "delay", "{}", first.name());
                for s in ["G1.p", "G1.q", "G1.v_magnitude"] {
                    let k = blocks.iter().position(|b| b.name() == s).unwrap();
                    assert!(!l.blocks.contains(&k), "{s}");
                }
            }
        }
    }
}
