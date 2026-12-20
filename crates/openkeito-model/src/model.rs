use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::components::*;
pub use crate::controls::*;
use crate::version::SUPPORTED;
pub use crate::version::{FormatVersion, ParseVersionError, VersionRule};

/// Value of the `format` field.
pub const FORMAT: &str = "openkeito-model";
/// Current value of the `version` field ([`FormatVersion::CURRENT`]). What a
/// model of this version may use beyond the previous one is listed in
/// `VERSION_ADDITIONS` (validation).
pub const VERSION: &str = FormatVersion::CURRENT.name();
/// Every `version` this crate reads, as text ([`crate::version::SUPPORTED`]).
/// A model of an older version is also a valid model of every newer one.
pub const SUPPORTED_VERSIONS: [&str; SUPPORTED.len()] = crate::version::NAMES;
/// The first version whose models have "switching": "interpolated" when
/// `simulation.switching` is not given ([`VersionRule::InterpolatedSwitching`]).
pub const INTERPOLATED_BY_DEFAULT: &str = VersionRule::InterpolatedSwitching.since().name();
/// The first version whose grid-forming converters take max(1, the current
/// of the operating point) as the threshold of the virtual impedance of
/// their current limit when `threshold_pu` is not given (1 before it;
/// [`VersionRule::ThresholdFromOperatingPoint`]).
pub const THRESHOLD_FROM_OPERATING_POINT: &str =
    VersionRule::ThresholdFromOperatingPoint.since().name();

/// True when `version` is a supported version not older than `min` (both
/// as text; [`FormatVersion`] compares the values).
pub fn version_at_least(version: &str, min: &str) -> bool {
    matches!(
        (FormatVersion::supported(version), FormatVersion::supported(min)),
        (Some(v), Some(m)) if v >= m
    )
}

/// Name of the reference node (0 V).
pub const GROUND: &str = "gnd";

/// One simulation case: settings, circuit and recorded quantities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// Must be "openkeito-model".
    pub format: String,
    /// Format version: "0.24"; "0.23" for a model without the additions of
    /// 0.24 (artificial_line on inductor and coupled_rl); "0.22" for a model without the additions of
    /// 0.23 (positive_sequence); "0.21" for a model without the additions of
    /// 0.22 (transformer of three to eight windings, short_circuit and
    /// magnetizing_leakage on transformer; temperature_signal,
    /// minimum_temperature_c, maximum_temperature_c and
    /// reversible_voltage_slope_v_per_c on electrolyzer_stack); "0.20" for a model without the additions of
    /// 0.21 ("auto" as simulation.threads); "0.19" for a model without the additions of
    /// 0.20 (shaft and saturation on synchronous_machine); "0.18" for a model without the
    /// additions of
    /// 0.19 (controlled_inductor, controlled_capacitor, frequency_meter,
    /// frequency_dependence of voltage_dependent_load, initialization
    /// "zero_state" and "operating_point" on components); "0.17" for a model
    /// without the additions of
    /// 0.18 (phase_domain_line); "0.16" for a model without the additions of
    /// 0.17 (voltage_dependent_load, the waveforms table, ramp,
    /// double_exponential and heidler); "0.15" for a model without the additions of
    /// 0.16 (two_level_bridge); "0.14" for a model without the additions of
    /// 0.15 (frequency_dependent_line, sparkover_voltage_v on nonlinear_resistor);
    /// "0.13" for a model without the additions of
    /// 0.14 (controlled_resistor, turn_off_time_s on thyristor, the control
    /// blocks timer, flip_flop, hysteresis, sample_hold, sampler and
    /// derivative); "0.12" for a model without the additions of
    /// 0.13 (on_resistance_ohm and off_resistance_ohm on switch); "0.11" for a
    /// model without the additions of 0.12 (grid_forming_converter); "0.10" for
    /// a model without the additions of
    /// 0.11 (dc_nodes on grid_following_converter, a signal as output_max of
    /// pi_dq, the control block dll); "0.9" for a model without the additions of
    /// 0.10 (vcvs, vccs, cccs, ccvs, the comparison and logical operators and
    /// the functions acos, asin, floor, ceil, round and trunc of expression;
    /// from 0.10 on, simulation.switching defaults to "interpolated"); "0.8"
    /// for a model without the additions of 0.9 (thyristor); "0.7" for a
    /// model without the additions of
    /// 0.8 (expression); "0.6" for a model without the additions of
    /// 0.7 (piecewise_linear, signal limits on lag, pi, integrator and
    /// limiter, pi.anti_windup, initialization on components);
    /// "0.5" for a model without those of 0.6 (zero_sequence_inverted,
    /// tap_changes, impedance_changes);
    /// "0.4" for a model without those of 0.5 (simulation.switching);
    /// "0.3" for a model also without those of 0.4 (three_phase_load,
    /// three_phase_current_source, three_phase_ideal_transformer); "0.2" for
    /// a model also without those of 0.3 (three-phase components,
    /// bus_voltage outputs, initialization, linear_solver, frequency_scan);
    /// "0.1" for a model also without those of 0.2 (diode,
    /// controlled_switch, controls, signal outputs, output_interval_steps).
    pub version: String,
    /// Short name of the case.
    #[serde(default)]
    pub name: String,
    /// Free text.
    #[serde(default)]
    pub description: String,
    pub simulation: Simulation,
    /// Circuit components. The reference node is named "gnd".
    pub components: Vec<Component>,
    /// Control blocks. The name of a block is the name of its output signal.
    /// Names are unique across components and control blocks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<Control>,
    /// Recorded quantities. When omitted, every node voltage and every branch
    /// current is recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<Output>>,
    /// Settings of `openkeito scan` (impedances seen from nodes and buses
    /// over frequency). `openkeito run` does not use them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_scan: Option<FrequencyScan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Simulation {
    /// Fixed time step in seconds.
    pub time_step_s: f64,
    /// End time in seconds. The run covers t = 0 .. end_time_s.
    pub end_time_s: f64,
    /// Integration method. Default "2s-dirk".
    #[serde(default)]
    pub method: Method,
    /// Record one output row every this many time steps (the row at t = 0
    /// is always recorded). Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub output_interval_steps: Option<u64>,
    /// State at t = 0. Default "none": inductor currents and capacitor
    /// voltages as given (0 unless set). "steady_state": the sinusoidal
    /// steady state of the sources, from a phasor solution at their common
    /// frequency.
    #[serde(default, skip_serializing_if = "Initialization::is_none")]
    pub initialization: Initialization,
    /// Linear solver of the circuit equations. Default "auto": dense LU for
    /// small circuits, sparse LU from AUTO_SPARSE_UNKNOWNS unknowns on.
    #[serde(default, skip_serializing_if = "LinearSolver::is_auto")]
    pub linear_solver: LinearSolver,
    /// Where switching instants lie. "grid": at grid points (an instant
    /// moves to the next grid point). "interpolated": within the time step,
    /// which is split there. Default "interpolated" for a model of version
    /// "0.10" or later, "grid" for an older one: reading a model of a later
    /// version without the field sets it to "interpolated".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switching: Option<Switching>,
    /// Whether the circuit is divided at its travelling-wave lines
    /// (`bergeron_line`) into parts that are solved on their own, each with
    /// its own matrix. "auto" (default): divided where only such lines join
    /// two parts, except that small parts stay together. "every_line":
    /// divided at every such line. "off": one matrix for the whole circuit.
    /// The results agree to rounding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partitioning: Option<Partitioning>,
    /// Largest number of threads that solve the parts of a divided circuit
    /// side by side: a whole number (default 1), or "auto" (format "0.21")
    /// for as many as the machine offers. The solver uses fewer when the
    /// parts are too few, and measures during the run whether the threads
    /// gain; the results do not depend on the number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Threads>,
}

/// `simulation.threads`: a largest number of threads, or "auto".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "a whole number >= 1 or \"auto\"")]
pub enum Threads {
    /// At most this many threads (1 or more).
    Count(u32),
    /// "auto": as many as the machine offers (format "0.21").
    Word(ThreadsWord),
}

/// The word of `Threads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadsWord {
    Auto,
}

/// Whether a circuit is divided into parts at its travelling-wave lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Partitioning {
    /// Divided where only travelling-wave lines join two parts of the
    /// circuit; parts that such a line joins stay together while they have
    /// no more than 48 named nodes between them (16 three-phase buses),
    /// because a part costs a little in every step. A circuit without such
    /// a line is one part.
    #[default]
    Auto,
    /// Divided wherever only travelling-wave lines join two parts, however
    /// small the parts.
    EveryLine,
    /// Not divided: one matrix for the whole circuit.
    Off,
}

impl Partitioning {
    pub fn as_str(self) -> &'static str {
        match self {
            Partitioning::Auto => "auto",
            Partitioning::EveryLine => "every_line",
            Partitioning::Off => "off",
        }
    }
}

/// Where the switching instants of a run lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Switching {
    /// At grid points. A switch acts at the first grid point at or after its
    /// time, a diode changes at the first grid point after its zero
    /// crossing, a gate signal acts at the grid point that follows its
    /// change.
    #[default]
    Grid,
    /// At the instant itself: the given time of a switch, a fault or a step
    /// source, the zero crossing of a diode or of a contact that opens at a
    /// current zero (by linear interpolation within the step), the instant
    /// at which a gate signal crosses its threshold. The time step is split
    /// there; the output stays on the grid.
    Interpolated,
}

impl Switching {
    pub fn as_str(self) -> &'static str {
        match self {
            Switching::Grid => "grid",
            Switching::Interpolated => "interpolated",
        }
    }
}

/// Number of unknowns from which "auto" uses the sparse LU.
pub const AUTO_SPARSE_UNKNOWNS: usize = 16;

/// Linear solver of the circuit equations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinearSolver {
    /// Dense below AUTO_SPARSE_UNKNOWNS unknowns, sparse from there on.
    #[default]
    Auto,
    /// Dense LU with scaled partial pivoting.
    Dense,
    /// Sparse LU (column order computed once, partial pivoting with row
    /// equilibration).
    Sparse,
}

impl LinearSolver {
    pub fn is_auto(&self) -> bool {
        *self == LinearSolver::Auto
    }

    /// True when a circuit with `unknowns` unknowns uses the sparse LU.
    pub fn is_sparse(self, unknowns: usize) -> bool {
        match self {
            LinearSolver::Auto => unknowns >= AUTO_SPARSE_UNKNOWNS,
            LinearSolver::Dense => false,
            LinearSolver::Sparse => true,
        }
    }
}

/// How the run starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Initialization {
    /// From the initial values of the components (0 unless given).
    #[default]
    None,
    /// From the sinusoidal steady state: every source is a sine of one
    /// frequency; switches are in their state before t = 0, faults have not
    /// started. Not for diodes, controlled switches and thyristors.
    SteadyState,
}

impl Initialization {
    pub fn is_none(&self) -> bool {
        *self == Initialization::None
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Initialization::None => "none",
            Initialization::SteadyState => "steady_state",
        }
    }
}

/// Spacing of the frequencies of a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    /// Equal differences.
    #[default]
    Linear,
    /// Equal ratios.
    Log,
}

/// Impedances over frequency: the network with every source set to zero
/// (voltage sources shorted, current sources open, three-phase sources
/// reduced to their internal impedance), switches in their state before
/// t = 0, faults not started, diodes, controlled switches and thyristors
/// off. Each
/// impedance is the voltage at a node per ampere injected into a node.
///
/// Give either start_hz, stop_hz and points, or frequencies_hz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrequencyScan {
    /// First frequency, > 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_hz: Option<f64>,
    /// Last frequency, >= start_hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_hz: Option<f64>,
    /// Number of frequencies including both ends, >= 2 (1 when start_hz
    /// equals stop_hz).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<u32>,
    /// "linear" (default) or "log".
    #[serde(default)]
    pub spacing: Spacing,
    /// The frequencies, each > 0, instead of start_hz, stop_hz and points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequencies_hz: Option<Vec<f64>>,
    /// Nodes whose self impedances and mutual impedances (every pair) are
    /// computed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<String>,
    /// Buses whose positive-, negative- and zero-sequence impedances are
    /// computed (the diagonal of the 3x3 phase impedance matrix of the bus
    /// transformed to symmetrical components).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<String>,
}

/// Largest number of frequencies of a scan.
pub const MAX_SCAN_POINTS: u32 = 1_000_000;

impl FrequencyScan {
    /// The frequencies of a validated scan, in Hz.
    pub fn frequencies(&self) -> Vec<f64> {
        if let Some(f) = &self.frequencies_hz {
            return f.clone();
        }
        let (a, b) = (self.start_hz.unwrap_or(1.0), self.stop_hz.unwrap_or(1.0));
        let n = self.points.unwrap_or(1).max(1) as usize;
        if n == 1 {
            return vec![a];
        }
        (0..n)
            .map(|k| {
                let x = k as f64 / (n - 1) as f64;
                if k == n - 1 {
                    b
                } else {
                    match self.spacing {
                        Spacing::Linear => a + (b - a) * x,
                        Spacing::Log => a * (b / a).powf(x),
                    }
                }
            })
            .collect()
    }
}

/// Shortest part of a time step that a run with "switching":
/// "interpolated" solves, as a fraction of the step: an instant closer than
/// that to a grid point, or to the instant before it, is moved there.
pub const SHORTEST_STEP_PART: f64 = 1e-6;

impl Model {
    /// The version the model declares, when it is a supported one.
    pub fn format_version(&self) -> Option<FormatVersion> {
        FormatVersion::supported(&self.version)
    }

    /// The version whose rules the model is read by: the one it declares, or
    /// the first one for a version that is not supported (such a model gets
    /// E101).
    pub fn effective_version(&self) -> FormatVersion {
        self.format_version().unwrap_or(FormatVersion::FIRST)
    }

    /// True when the model follows `rule` ([`FormatVersion::follows`] of
    /// [`Model::effective_version`]).
    pub fn follows(&self, rule: VersionRule) -> bool {
        self.effective_version().follows(rule)
    }
}

impl Simulation {
    /// The stage coefficients alpha (1/s) of the run. In a stage, the
    /// derivative of a state x is alpha (x - x_start) minus a term of the
    /// stage before, so an inductance L is solved as the resistance alpha L
    /// and a capacitance C as the conductance alpha C. In this order: the
    /// regular stages (2 / time_step_s for the trapezoidal rule,
    /// 3.41 / time_step_s for 2S-DIRK), the backward-Euler half steps after
    /// a switching action (2 / time_step_s), the solution at t = 0+
    /// (1e6 / time_step_s) and, with "switching": "interpolated", the
    /// largest of a part of a split step (the larger of the first two,
    /// divided by `SHORTEST_STEP_PART`; a part has any value between). The
    /// solver computes the same values (`Stages` of openkeito-core, which a
    /// test compares with these).
    pub fn stage_coefficients(&self) -> Vec<f64> {
        let h = self.time_step_s;
        let regular = match self.method {
            Method::TwoStageDirk => 1.0 / ((1.0 - std::f64::consts::FRAC_1_SQRT_2) * h),
            Method::Trapezoidal => 2.0 / h,
        };
        let half_step = 2.0 / h;
        let initial = 1.0 / (1e-6 * h);
        let mut alphas = vec![regular, half_step, initial];
        if self.switching() == Switching::Interpolated {
            alphas.push(regular.max(half_step) / SHORTEST_STEP_PART);
        }
        alphas
    }

    /// `stage_coefficients` and, with "switching": "interpolated", values
    /// spaced logarithmically, `per_decade` to a decade, over the range of
    /// the parts of a split step (from the smaller of the first two to the
    /// largest): a part can have any value in it, so a quantity that is not
    /// monotonic in alpha is checked between the ends too.
    pub fn stage_coefficient_samples(&self, per_decade: usize) -> Vec<f64> {
        let mut alphas = self.stage_coefficients();
        if let [regular, half_step, _, largest] = alphas[..] {
            let low = regular.min(half_step);
            let count = ((largest / low).log10() * per_decade as f64).ceil() as usize;
            alphas.extend((1..count).map(|i| low * (largest / low).powf(i as f64 / count as f64)));
        }
        alphas
    }

    /// Where the switching instants lie: the field, and `Switching::Grid`
    /// when it is `None`. This does not know the version of the model: the
    /// default by version ("interpolated" from `INTERPOLATED_BY_DEFAULT` on)
    /// is put into the field by `crate::migrate::normalize` (behind
    /// `parse_str` and `load_str`), so a `Simulation` made in code without the field gives
    /// "grid" whatever the version of its model.
    pub fn switching(&self) -> Switching {
        self.switching.unwrap_or_default()
    }

    /// Whether the circuit is divided at its travelling-wave lines (the
    /// default when not given).
    pub fn partitioning(&self) -> Partitioning {
        self.partitioning.unwrap_or_default()
    }

    /// Largest number of threads of a run (1 when not given); `usize::MAX`
    /// for "auto" (as many as the machine offers).
    pub fn threads(&self) -> usize {
        match self.threads {
            None => 1,
            Some(Threads::Count(n)) => n.max(1) as usize,
            Some(Threads::Word(ThreadsWord::Auto)) => usize::MAX,
        }
    }

    /// Steps between output rows (1 when not given).
    pub fn output_interval(&self) -> u64 {
        self.output_interval_steps.unwrap_or(1).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum Method {
    /// Two-stage diagonally implicit Runge-Kutta, order 2, L-stable.
    #[default]
    #[serde(rename = "2s-dirk")]
    TwoStageDirk,
    /// Trapezoidal rule. The step after a switching action is replaced by two
    /// backward-Euler half steps to suppress numerical oscillation.
    #[serde(rename = "trapezoidal")]
    Trapezoidal,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::TwoStageDirk => "2s-dirk",
            Method::Trapezoidal => "trapezoidal",
        }
    }
}

/// A recorded quantity, one CSV column.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Output {
    /// Voltage of a node against gnd, column `V(<node>)`.
    NodeVoltage { node: String },
    /// Current through a component from nodes[0] to nodes[1], column `I(<component>)`.
    BranchCurrent { component: String },
    /// V(nodes[0]) - V(nodes[1]) of a component, column `U(<component>)`.
    BranchVoltage { component: String },
    /// A control signal, column `S(<signal>)`.
    Signal { signal: String },
    /// The three phase voltages of a bus against gnd, columns `V(<bus>.a)`,
    /// `V(<bus>.b)` and `V(<bus>.c)`.
    BusVoltage { bus: String },
}
