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
    bus_and_neutral, check_bus_and_neutral, ground, neutral_pairs, sequence_matrix, BusRef,
    PhaseMatrix, PHASES,
};
use super::{Branch, ComponentInitialization, ComponentSpec, SteadyState, Terminal};
use crate::catalog::{p, ComponentInfo, BUS};
use crate::check::{self, positive, range_error};
use crate::controls::{
    AbcToDq0, Constant, Control, Delay, Dq0ToAbc, DqLimiter, DqPriority, Expression, Function,
    FunctionKind, Gain, InitialValue, Integrator, Lag, LimitValue, Limiter, Measurement, PiDq,
    Product, Quantity, Quotient, Selector, StartValue, Sum, ThreePhaseMeasurement,
    ThreePhaseQuantity,
};
use crate::diagnostic::Diagnostic;
use crate::model::{Initialization, Simulation, GROUND};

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
    /// D (omega - omega_ref), the damping against the reference frequency.
    VirtualSynchronousMachine {
        /// Inertia constant H in seconds (the kinetic energy at the rated
        /// frequency per rated power). Must be > 0.
        inertia_constant_s: f64,
        /// Damping D: per unit power per per unit frequency deviation. Must
        /// be > 0.
        damping_pu: f64,
    },
}

impl ActivePowerControl {
    /// Gain K and time constant T of the lag K / (1 + s T) from the error of
    /// the power to the deviation of the frequency, both in per unit.
    pub fn lag(&self) -> (f64, f64) {
        match *self {
            ActivePowerControl::Droop {
                droop_pu,
                filter_time_constant_s,
            } => (droop_pu, filter_time_constant_s),
            ActivePowerControl::VirtualSynchronousMachine {
                inertia_constant_s,
                damping_pu,
            } => (1.0 / damping_pu, 2.0 * inertia_constant_s / damping_pu),
        }
    }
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
        sim.initialization == Initialization::SteadyState && self.initialization.is_include()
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

        // The internal voltage at t = 0: E e^{j theta} = v + z i, with z the
        // reactor and the virtual impedance (from the phasor solution).
        let (rv, xv) = (self.virtual_resistance_pu, self.virtual_reactance_pu);
        let (r, x) = (self.reactor_resistance_pu, self.reactor_reactance_pu);
        let (rt, xt) = (r + rv, x + xv);
        let (e_alpha, e_beta) = (
            format!("va + ({rt:e})*ia - ({xt:e})*ib"),
            format!("vb + ({rt:e})*ib + ({xt:e})*ia"),
        );
        if steady {
            c.push(expression(
                "theta_start",
                &stationary,
                format!("atan2({e_beta}, {e_alpha})"),
            ));
            c.push(expression(
                "emf_start",
                &stationary,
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
        c.push(product("p_error_used", ["p_error", "limit_ratio_last"]));
        let (k, t) = self.active_power_control.lag();
        c.push(Control::Lag(Lag {
            name: n("delta_omega"),
            input: n("p_error_used"),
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

        // The current reference: the current that the internal voltage E (on
        // the d axis) drives through the reactor and the virtual impedance,
        // z = r + j x, solved as that circuit in the frame of theta,
        // (x / omega0) di/dt = E - v - z i, with the trapezoidal rule from
        // one grid point to the next (a dynamic virtual impedance). At
        // t = 0 it starts at its steady state (E - v) / z. It is limited to
        // current_limit_pu with the priority, and the current control
        // follows it.
        let kp = x / (omega * self.current_time_constant_s);
        let z2 = rt * rt + xt * xt;
        let (g, b) = (rt / z2, xt / z2);
        let terms = [("e", "emf"), ("vd", "v_d"), ("vq", "v_q")];
        c.push(expression(
            "i_d_steady",
            &terms,
            format!("({g:e})*(e - vd) - ({b:e})*vq"),
        ));
        c.push(expression(
            "i_q_steady",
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
        c.push(sum("u_d", &["emf", "v_d"], &[1.0, -1.0]));
        c.push(gain("u_q", "v_q", -1.0));
        c.push(constant("one", 1.0));
        c.push(Control::Delay(Delay {
            name: n("started"),
            input: n("one"),
            delay_s: time_step_s,
            initial_output: Some(0.0),
        }));
        for axis in ["d", "q"] {
            c.push(Control::Delay(Delay {
                name: n(&format!("u_{axis}_last")),
                input: n(&format!("u_{axis}")),
                delay_s: time_step_s,
                initial_output: None,
            }));
            c.push(Control::Delay(Delay {
                name: n(&format!("i_{axis}_cmd_delayed")),
                input: n(&format!("i_{axis}_cmd")),
                delay_s: time_step_s,
                initial_output: Some(0.0),
            }));
            c.push(Control::Selector(Selector {
                name: n(&format!("i_{axis}_cmd_last")),
                condition: n("started"),
                inputs: [
                    n(&format!("i_{axis}_cmd_delayed")),
                    n(&format!("i_{axis}_steady")),
                ],
            }));
        }
        let circuit = [
            ("id", "i_d_cmd_last"),
            ("iq", "i_q_cmd_last"),
            ("ud", "u_d"),
            ("uq", "u_q"),
            ("pd", "u_d_last"),
            ("pq", "u_q_last"),
        ];
        c.push(expression(
            "i_d_cmd",
            &circuit,
            format!(
                "({:e})*id - ({:e})*iq + ({:e})*(pd + ud) - ({:e})*(pq + uq)",
                c1.0, c1.1, c2.0, c2.1
            ),
        ));
        c.push(expression(
            "i_q_cmd",
            &circuit,
            format!(
                "({:e})*id + ({:e})*iq + ({:e})*(pd + ud) + ({:e})*(pq + uq)",
                c1.1, c1.0, c2.1, c2.0
            ),
        ));
        let command = [("d", "i_d_cmd"), ("q", "i_q_cmd")];
        let limit = self.current_limit_pu;
        c.push(expression(
            "limited",
            &command,
            format!("hypot(d, q) > {limit:e}"),
        ));
        // The share of that current that the converter can give, and the
        // power of that reference at the terminal voltage (the frequency
        // loop takes both).
        c.push(expression(
            "limit_ratio",
            &command,
            format!("min(1, {limit:e} / hypot(d, q))"),
        ));
        c.push(expression(
            "p_virtual",
            &[
                ("vd", "v_d"),
                ("vq", "v_q"),
                ("d", "i_d_cmd"),
                ("q", "i_q_cmd"),
            ],
            "vd*d + vq*q".to_string(),
        ));
        c.push(Control::DqLimiter(DqLimiter {
            name: n("i_ref"),
            d: n("i_d_cmd"),
            q: n("i_q_cmd"),
            maximum: limit,
            priority: match self.priority {
                CurrentPriority::Active => DqPriority::D,
                CurrentPriority::Reactive => DqPriority::Q,
            },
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
        // dc side.
        c.push(sum("i_error_d", &["i_ref.d", "i_d"], &[1.0, -1.0]));
        c.push(sum("i_error_q", &["i_ref.q", "i_q"], &[1.0, -1.0]));
        c.push(gain("decoupling_d", "i_q", -x));
        c.push(gain("decoupling_q", "i_d", x));
        c.push(sum("ff_d", &["v_d", "decoupling_d"], &[1.0, 1.0]));
        c.push(sum("ff_q", &["v_q", "decoupling_q"], &[1.0, 1.0]));
        c.push(gain("r_i_d", "i_d", r));
        c.push(gain("r_i_q", "i_q", r));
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
        }));

        // The power the dc side gives.
        if self.dc_nodes.is_some() {
            c.push(product("e_d_i_d", ["e.d", "i_d"]));
            c.push(product("e_q_i_q", ["e.q", "i_q"]));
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
}

impl ComponentSpec for GridFormingConverter {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "grid_forming_converter"
    }
    fn since(&self) -> &'static str {
        "0.12"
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
            }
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
            let v_kv = op.voltage_kv.unwrap_or(self.rated_voltage_kv);
            let current = op.active_power_mw.hypot(op.reactive_power_mvar) / self.rated_power_mva
                * self.rated_voltage_kv
                / v_kv;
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
                     an operating point within the rating (|S| / V in per unit).",
                ));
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
        Some(v)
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
    fn series_impedance(&self) -> Option<(PhaseMatrix, PhaseMatrix, &'static str)> {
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
        Some((r, l, "reactor_reactance_pu"))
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
            summary: "Averaged grid-forming converter (version 0.12; inverter of a battery, a converter of a microgrid): a three-phase voltage source behind its reactor that sets its own frequency and voltage. The internal voltage E at the angle theta follows the active power through a frequency droop with a lag of the measured power or a virtual synchronous machine (the same first-order lag: H = T/(2 m), D = 1/m), and the reactive power through a voltage droop with an optional integral of the terminal voltage. The current reference is the current of E behind the reactor and a virtual impedance (that circuit solved within the controls), limited to current_limit_pu with priority (current saturation), and a PI current control in the frame of theta follows it; the frequency loop takes the power of the reference before the limit (the virtual power) with its gain scaled by limit/|i_cmd|, and while the limit acts the voltage integral is held. No switching; the dc side is constant, or two nodes of the circuit (as for the grid-following converter). In the steady-state initialization it starts from the operating point of a power flow. Its control blocks are the signals <name>.<...>: theta, frequency_hz, omega, delta_omega, p, q, v_d, v_q, i_d, i_q, emf, v_droop, i_d_cmd, i_q_cmd, limited, limit_ratio, p_virtual, i_ref.d, i_ref.q, e.d, e.q (per unit of the ratings) and more.",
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
                p("active_power_control", "pu, s", true, "{\"type\":\"droop\",\"droop_pu\":..,\"filter_time_constant_s\":..} (omega = omega_ref + m (p_ref - p) / (1 + s T); defaults 0.05 and 0.02 s, both > 0) | {\"type\":\"virtual_synchronous_machine\",\"inertia_constant_s\":..,\"damping_pu\":..} (2 H d(omega)/dt = p_ref - p - D (omega - omega_ref); both > 0)."),
                p("reactive_power_droop_pu", "pu", false, "Voltage droop n_q, >= 0: v = v_ref + n_q (q_ref - q). Default 0.05."),
                p("reactive_power_filter_time_constant_s", "s", false, "Time constant of the lag of the measured reactive power, >= 0 (0: none). Default 0.02."),
                p("voltage_integral_gain_per_s", "1/s", false, "Gain of the integral of (v_ref + n_q (q_ref - q)) - |v_terminal| added to the internal voltage, >= 0. 0 (default): the droop acts on the internal voltage."),
                p("virtual_resistance_pu", "pu", false, "Resistance of the virtual impedance in series with the reactor, >= 0. Default 0."),
                p("virtual_reactance_pu", "pu", false, "Reactance of the virtual impedance in series with the reactor, >= 0. Default 0."),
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
            // The only loop of blocks closes through delays of one step (the
            // limit of the last grid point, the circuit of the reference):
            // its first block is a delay, so one pass gives its values and
            // a second confirms them. The powers do not depend on the angle.
            let plan = evaluation_plan(&blocks, 5e-5).unwrap();
            let loops: Vec<_> = plan.iter().filter(|g| g.iterate).collect();
            assert_eq!(loops.len(), 1);
            let first = &blocks[loops[0].blocks[0]];
            assert_eq!(first.type_name(), "delay", "{}", first.name());
            for s in ["G1.p", "G1.q", "G1.v_magnitude"] {
                let k = blocks.iter().position(|b| b.name() == s).unwrap();
                assert!(!loops[0].blocks.contains(&k), "{s}");
            }
        }
    }
}
