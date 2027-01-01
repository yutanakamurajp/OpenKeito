//! The three elements of an electrolyzer stack whose temperature is a
//! control signal (`temperature_signal`, format 0.22): the ohmic resistance,
//! the reversible voltage and the overvoltage of activation. Each reads the
//! same signal at a grid point, limits it to the range of the stack and
//! takes its coefficient from `ElectrolyzerStack::at`, which holds over the
//! next time step. A stack without a temperature signal does not use them
//! (`netlist::nonlinear`).
//!
//! Before the controls are first read (and in the dc and phasor solutions)
//! the coefficients are those of `temperature_c`; a signal that equals it
//! gives the very same coefficients, so the three answer `Unchanged`.

use openkeito_model::{self as model, Waveform};

use super::{
    stamp_conductance, volt, Activation, DcBranch, DcState, Element, LimitedSignal, Node,
    OperatingPoint, SignalResponse, Stage, Tolerance, VoltageSource,
};
use crate::linalg::{AddTo, Complex64, Keeping, Stamp};

/// What the three elements share: the stack (for its coefficients at a
/// temperature), the signal and its limits.
#[derive(Clone)]
pub(crate) struct StackTemperature {
    stack: model::ElectrolyzerStack,
    signal: usize,
    t_min: f64,
    t_max: f64,
}

impl StackTemperature {
    pub(crate) fn new(stack: &model::ElectrolyzerStack, signal: usize, limits: (f64, f64)) -> Self {
        StackTemperature {
            stack: stack.clone(),
            signal,
            t_min: limits.0,
            t_max: limits.1,
        }
    }

    /// The temperature the signal `signals[signal]` gives, limited; `below`
    /// and `above` say which limit held it. A NaN is not limited (the
    /// controls stop on it before an element reads it).
    fn read(&self, signals: &[f64]) -> (f64, bool, bool) {
        let v = signals[self.signal];
        if v < self.t_min {
            (self.t_min, true, false)
        } else if v > self.t_max {
            (self.t_max, false, true)
        } else {
            (v, false, false)
        }
    }
}

/// The ohmic resistance N r(T) / A.
pub(crate) struct StackResistor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    /// The conductance in use: 1 / R(temperature_c) until the controls are
    /// first read.
    pub g: f64,
    pub temperature: StackTemperature,
    /// Grid points at which the signal was below the minimum or above the
    /// maximum (this element counts them for the three).
    pub limited: LimitedSignal,
}

impl Element for StackResistor {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, self.g);
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        self.g * (volt(x, self.a) - volt(x, self.b))
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        self.g * (super::phasor(x, self.a) - super::phasor(x, self.b))
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.temperature.signal);
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let (t, below, above) = self.temperature.read(signals);
        self.limited.below += u64::from(below);
        self.limited.above += u64::from(above);
        let g = 1.0 / self.temperature.stack.at(t).1;
        if g == self.g {
            SignalResponse::Unchanged
        } else {
            self.g = g;
            self.limited.restamped += 1;
            SignalResponse::Restamped
        }
    }
    fn limited_signal(&self) -> Option<LimitedSignal> {
        Some(self.limited)
    }
}

/// The reversible voltage N u_rev(T): a direct voltage source whose value
/// follows the temperature.
pub(crate) struct StackSource {
    pub source: VoltageSource,
    pub temperature: StackTemperature,
}

impl StackSource {
    pub(crate) fn new(source: VoltageSource, temperature: StackTemperature) -> Self {
        StackSource {
            source,
            temperature,
        }
    }

    fn value(&self) -> f64 {
        match self.source.waveform {
            Waveform::Dc { value } => value,
            _ => unreachable!("the reversible voltage of a stack is a direct voltage"),
        }
    }
}

impl Element for StackSource {
    fn acts_at_steps(&self) -> bool {
        self.source.acts_at_steps()
    }
    fn name(&self) -> &str {
        self.source.name()
    }
    fn aux_count(&self) -> usize {
        self.source.aux_count()
    }
    fn set_aux(&mut self, index: usize) {
        self.source.set_aux(index);
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        self.source.stamp(alpha, m);
    }
    fn rhs(&self, t: f64, stage: &Stage, b: &mut [f64]) {
        self.source.rhs(t, stage, b);
    }
    fn rhs_keeping(&self, t: f64, stage: &Stage, b: &mut Keeping) {
        self.source.rhs_keeping(t, stage, b);
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.source.current(k, t, stage, x)
    }
    fn rhs_phasor(&self, omega: f64, b: &mut [Complex64]) {
        self.source.rhs_phasor(omega, b);
    }
    fn rhs_dc(&self, b: &mut dyn AddTo<f64>) {
        self.source.rhs_dc(b);
    }
    fn dc_branch(&self) -> Option<(Node, Node, DcBranch)> {
        self.source.dc_branch()
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.source.current_phasor(k, omega, x)
    }
    fn steady_until(&self) -> f64 {
        self.source.steady_until()
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.temperature.signal);
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let (t, _, _) = self.temperature.read(signals);
        let e = self.temperature.stack.at(t).0;
        if e == self.value() {
            SignalResponse::Unchanged
        } else {
            self.source.waveform = Waveform::Dc { value: e };
            SignalResponse::ValueChanged
        }
    }
}

/// The overvoltage of activation with (a, b) of the temperature.
pub(crate) struct StackActivation {
    pub activation: Activation,
    pub temperature: StackTemperature,
}

impl Element for StackActivation {
    fn acts_at_steps(&self) -> bool {
        self.activation.acts_at_steps()
    }
    fn name(&self) -> &str {
        self.activation.name()
    }
    fn aux_count(&self) -> usize {
        self.activation.aux_count()
    }
    fn set_aux(&mut self, index: usize) {
        self.activation.set_aux(index);
    }
    fn aux_label(&self, k: usize) -> String {
        self.activation.aux_label(k)
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        self.activation.stamp(alpha, m);
    }
    fn rhs(&self, t: f64, stage: &Stage, b: &mut [f64]) {
        self.activation.rhs(t, stage, b);
    }
    fn rhs_keeping(&self, t: f64, stage: &Stage, b: &mut Keeping) {
        self.activation.rhs_keeping(t, stage, b);
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.activation.current(k, t, stage, x)
    }
    fn has_operating_point(&self) -> bool {
        self.activation.has_operating_point()
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        self.activation.update_operating_point(t, stage, x)
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.activation.current_phasor(k, omega, x)
    }
    fn rhs_dc(&self, b: &mut dyn AddTo<f64>) {
        self.activation.rhs_dc(b);
    }
    fn update_dc(&mut self, x: &[f64], tol: &Tolerance) -> OperatingPoint {
        self.activation.update_dc(x, tol)
    }
    fn dc_state(&self) -> DcState {
        self.activation.dc_state()
    }
    fn set_dc_state(&mut self, state: &DcState) {
        self.activation.set_dc_state(state);
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.temperature.signal);
        true
    }
    /// A new (a, b) moves the right-hand side only: the line through the
    /// operating point keeps its slope, and the iteration of the stage moves
    /// it to the new curve.
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let (t, _, _) = self.temperature.read(signals);
        let (_, _, a, b) = self.temperature.stack.at(t);
        if (a, b) == self.activation.coefficients {
            SignalResponse::Unchanged
        } else {
            self.activation.coefficients = (a, b);
            SignalResponse::ValueChanged
        }
    }
}
