//! The source of an averaged converter.

use super::{
    phasor, DcSide, DcState, Element, Node, OperatingPoint, SignalResponse, Stage, Tolerance,
};
use crate::element::sources::{ControlledCurrentSource, ControlledVoltageSource};
use crate::linalg::{AddTo, Complex64, Keeping, Stamp};
use crate::sim::Stages;
use openkeito_model::Diagnostic;

/// One phase of the source behind the reactor of an averaged converter.
///
/// In the run it is a voltage source that follows a control signal, like
/// `ControlledVoltageSource`. In a phasor solution it is a current source:
/// the controls of a converter hold its current, not its voltage, so the
/// steady state is the one in which the converter injects the current of its
/// operating point, whatever voltage the network then has at its terminals.
/// (A voltage phasor computed beforehand from an assumed terminal voltage
/// would turn every error of that assumption into a current through the
/// small reactance.) The voltage the source has in that steady state follows
/// from the solution and is where the run starts. With every source at zero
/// (a frequency scan) the converter is an open circuit.
pub(crate) struct ConverterSource {
    pub source: ControlledVoltageSource,
    /// Phasor of the current injected into `a` in the steady-state
    /// initialization (rms, cosine reference).
    pub injection: Complex64,
}

impl Element for ConverterSource {
    fn acts_at_steps(&self) -> bool {
        false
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
    fn structure(&self, m: &mut dyn Stamp) {
        self.source.stamp(1.0, m);
        // The phasor equation of the branch current.
        m.add(self.source.k, self.source.k, 1.0);
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.source.prepare(stages)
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
    fn reads_signals(&self) -> bool {
        self.source.reads_signals()
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        self.source.read_signals(signals)
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        self.source.signal_indices(out)
    }
    fn stamp_phasor(&self, _omega: f64, m: &mut dyn Stamp<Complex64>) {
        // The branch current flows from `a` to `b` through the source: it
        // leaves `a`, so it is minus the injection.
        let k = self.source.k;
        super::add(m, self.source.a, Some(k), Complex64::ONE);
        super::add(m, self.source.b, Some(k), -Complex64::ONE);
        m.add(k, k, Complex64::ONE);
    }
    fn rhs_phasor(&self, _omega: f64, b: &mut [Complex64]) {
        b[self.source.k] -= self.injection;
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.source.current_phasor(k, omega, x)
    }
    fn init_from_phasor(&mut self, _omega: f64, x: &[Complex64]) {
        let v = phasor(x, self.source.a) - phasor(x, self.source.b);
        self.source.value.set(super::instant(v));
    }
}

/// The dc side of an averaged converter: a current source from dc_nodes[0]
/// to dc_nodes[1] that follows the signal of the current the converter
/// draws, i_dc = P / max(V_dc, V_floor).
///
/// In the dc solution of the steady state it draws the power P that the
/// sources of the converter deliver in the phasor solution, which is the
/// value of the signal at t = 0: a constant power, linearized by Newton's
/// method at the voltage of the previous solution, i = 2 P / v0 - (P / v0^2)
/// v, from the rated dc voltage on. Below V_floor the signal divides by
/// V_floor, and so does the dc solution on its way, but an operating point
/// there is not taken (E206). Where the power can be drawn at two
/// voltages (from a source behind a resistance), the iteration from the
/// rated voltage usually ends at the higher one, which lasts
/// (`sim/dc/lasting.rs`).
pub(crate) struct ConverterDcSource {
    pub source: ControlledCurrentSource,
    /// The sources of the phases in the part: (inner node, star point,
    /// branch current).
    pub phases: [(Node, Node, usize); 3],
    /// The smallest voltage the power is divided by.
    pub floor_v: f64,
    /// The power drawn in the dc solution, in watt.
    pub power_w: f64,
    /// The part of it that is drawn (`Element::dc_share`).
    pub share: f64,
    /// The rated dc voltage, where the linearization starts, and its present
    /// voltage.
    pub rated_v: f64,
    pub v_guess: f64,
    /// The largest peak phase voltage as a multiple of the dc voltage / 2.
    pub modulation_limit: f64,
    /// The largest peak voltage of the sources in the phasor solution.
    pub source_peak_v: f64,
}

impl ConverterDcSource {
    /// Conductance and current (from `a` to `b`) of the linearized source.
    fn linearized(&self) -> (f64, f64) {
        let (p, v0) = (self.share * self.power_w, self.v_guess);
        if v0 > self.floor_v {
            (-p / (v0 * v0), 2.0 * p / v0)
        } else {
            (0.0, p / self.floor_v)
        }
    }
}

impl Element for ConverterDcSource {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        self.source.name()
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        self.source.stamp(alpha, m);
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.source.prepare(stages)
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
    fn reads_signals(&self) -> bool {
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        self.source.read_signals(signals)
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        self.source.signal_indices(out)
    }
    fn rhs_phasor(&self, omega: f64, b: &mut [Complex64]) {
        self.source.rhs_phasor(omega, b);
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.source.current_phasor(k, omega, x)
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        self.source.init_from_phasor(omega, x);
    }
    fn take_dc_power(&mut self, x: &[Complex64]) {
        // The branch current of a source flows from its inner node to the
        // star point: the source delivers -I into the circuit at the inner
        // node.
        self.power_w = self
            .phases
            .iter()
            .map(|&(a, b, k)| ((phasor(x, a) - phasor(x, b)) * (-x[k]).conj()).re)
            .sum();
        self.source_peak_v = self
            .phases
            .iter()
            .map(|&(a, b, _)| std::f64::consts::SQRT_2 * (phasor(x, a) - phasor(x, b)).norm())
            .fold(0.0, f64::max);
    }
    fn stamp_dc(&self, m: &mut dyn Stamp) {
        let (g, _) = self.linearized();
        super::stamp_conductance(m, self.source.a, self.source.b, g);
    }
    fn rhs_dc(&self, b: &mut dyn AddTo<f64>) {
        let (_, i) = self.linearized();
        super::inject(b, self.source.a, self.source.b, i);
    }
    fn update_dc(&mut self, x: &[f64], _tol: &Tolerance) -> OperatingPoint {
        // A voltage at or below the floor is no operating point: the dc
        // side cannot give the power at a voltage the converter works at,
        // and the iteration does not settle there (E206).
        let v = super::volt(x, self.source.a) - super::volt(x, self.source.b);
        if self.share == 0.0 {
            // Without a power any voltage will do.
            self.v_guess = v;
            return OperatingPoint::Consistent;
        }
        if v > self.floor_v && (v - self.v_guess).abs() <= 1e-13 * v {
            return OperatingPoint::Consistent;
        }
        self.v_guess = v;
        OperatingPoint::MatrixChanged
    }
    fn restart_dc(&mut self) {
        self.v_guess = self.rated_v;
    }
    fn dc_state(&self) -> DcState {
        DcState::Converter(self.v_guess)
    }
    fn set_dc_state(&mut self, state: &DcState) {
        if let DcState::Converter(v) = *state {
            self.v_guess = v;
        }
    }
    fn init_from_dc(&mut self, x: &[f64]) {
        let v = super::volt(x, self.source.a) - super::volt(x, self.source.b);
        self.source.value.set(self.power_w / v.max(self.floor_v));
    }
    fn dc_side(&self) -> Option<DcSide> {
        Some(DcSide {
            a: self.source.a,
            b: self.source.b,
            power_w: self.power_w,
            rated_v: self.rated_v,
        })
    }
    fn dc_share(&mut self) -> Option<&mut f64> {
        Some(&mut self.share)
    }
    fn dc_power(&self) -> Option<f64> {
        Some(self.power_w)
    }
    fn dc_warning(&self, x: &[f64]) -> Option<Diagnostic> {
        let v = super::volt(x, self.source.a) - super::volt(x, self.source.b);
        let limit = self.modulation_limit * v / 2.0;
        if limit >= self.source_peak_v {
            return None;
        }
        let converter = self.source.name().trim_end_matches(".dc");
        Some(Diagnostic::warning(
            "W293",
            "simulation.initialization",
            format!(
                "\"{converter}\" starts at the dc voltage {v:e} V of the dc solution, which \
                 limits the peak phase voltage of its source to {limit:e} V, below the \
                 {:e} V that its operating point needs",
                self.source_peak_v
            ),
            "The source is at its limit from t = 0 and the run leaves the steady state. Lower \
             the power of the operating point (the dc side gives it at a lower voltage the \
             more it gives), raise the voltage of the dc side, or raise modulation_limit.",
        ))
    }
}
