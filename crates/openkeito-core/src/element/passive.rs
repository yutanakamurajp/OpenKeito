//! Passive elements: resistor, inductor, capacitor, those whose value a
//! control signal gives, coupled RL branches and the capacitance matrix.

use super::{
    all_part_way, both_rhs, branch_voltages, inject, instant, matrix_currents, part_way, phasor,
    stamp_branch_current, stamp_conductance, stamp_conductance_matrix, volt, DcBranch, Element,
    Followed, Hold, LimitedSignal, Node, OperatingPoint, SignalResponse, Stage, State,
    SwitchAction,
};
use crate::linalg::{Complex64, Scalar, Stamp};
use crate::sim::Stages;

pub(crate) struct Resistor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub g: f64,
    pub changes: Vec<(f64, f64)>,
    pub next_change: usize,
}

impl Element for Resistor {
    fn acts_at_steps(&self) -> bool {
        // Acts only at the times of its schedule.
        !self.changes.is_empty()
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn pre_step_changed(
        &mut self,
        t: f64,
        tol: f64,
        _actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let mut changed = false;
        while self.next_change < self.changes.len() && self.changes[self.next_change].0 <= t + tol {
            self.g = self.changes[self.next_change].1;
            self.next_change += 1;
            changed = true;
        }
        changed
    }
    fn action_times(&self) -> Vec<f64> {
        self.changes.iter().map(|c| c.0).collect()
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, self.g);
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        self.g * (volt(x, self.a) - volt(x, self.b))
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        self.g * (phasor(x, self.a) - phasor(x, self.b))
    }
    fn holds(&self) -> Option<(Node, Node, Hold)> {
        Some((self.a, self.b, Hold::Resistor(self.g)))
    }
}

/// Resistor whose value follows a control signal: the signal at a grid point,
/// limited to [r_min, r_max], gives the conductance over the next time step.
pub(crate) struct ControlledResistor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    /// Index of the signal, in ohm.
    pub signal: usize,
    pub r_min: f64,
    /// Infinity when the model gives no upper limit.
    pub r_max: f64,
    /// The conductance in use: 1 / initial_resistance_ohm until the
    /// controls are first read.
    pub g: f64,
    /// Grid points at which the signal was below r_min or above r_max.
    pub limited: LimitedSignal,
}

impl Element for ControlledResistor {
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
        self.g * (phasor(x, self.a) - phasor(x, self.b))
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.signal);
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let v = signals[self.signal];
        let r = if v < self.r_min {
            self.limited.below += 1;
            self.r_min
        } else if v > self.r_max {
            self.limited.above += 1;
            self.r_max
        } else {
            v
        };
        let g = 1.0 / r;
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

/// v = L di/dt. State: current. Derivative: di/dt = v / L.
pub(crate) struct Inductor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub l: f64,
    /// Current at the start of the step.
    pub i_start: f64,
    /// di/dt of the previous stage.
    pub f_prev: f64,
    /// (i_start, f_prev) stored by `save`.
    pub saved: (f64, f64),
    /// Scheduled (time_s, new_l, current_scale).
    pub changes: Vec<(f64, f64, f64)>,
    pub next_change: usize,
}

impl Inductor {
    fn history(&self, stage: &Stage) -> f64 {
        self.i_start + stage.c / stage.alpha * self.f_prev
    }
}

impl Element for Inductor {
    fn acts_at_steps(&self) -> bool {
        // Acts only at the times of its schedule.
        !self.changes.is_empty()
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn pre_step_changed(
        &mut self,
        t: f64,
        tol: f64,
        _actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let mut changed = false;
        while self.next_change < self.changes.len() && self.changes[self.next_change].0 <= t + tol {
            let (_, new_l, scale) = self.changes[self.next_change];
            self.l = new_l;
            self.i_start *= scale;
            self.f_prev *= scale;
            self.next_change += 1;
            changed = true;
        }
        changed
    }
    fn action_times(&self) -> Vec<f64> {
        self.changes.iter().map(|c| c.0).collect()
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, 1.0 / (alpha * self.l));
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            inject(b, self.a, self.b, self.history(stage));
        }
    }
    fn current(&self, _k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        (volt(x, self.a) - volt(x, self.b)) / (stage.alpha * self.l) + self.history(stage)
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        give(true, self.i_start, self.f_prev);
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        give(State {
            is_current: true,
            start: self.i_start,
            end: self.current(0, 0.0, stage, x),
            f_prev: self.f_prev,
            f: (volt(x, self.a) - volt(x, self.b)) / self.l,
        });
    }
    fn derivative_count(&self) -> usize {
        1
    }
    fn derivative_is_current(&self) -> bool {
        false
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        out[0] = self.l;
        self.i_start.abs()
    }
    fn derivatives(&self, out: &mut [f64]) {
        out[0] = self.derivative();
    }
    fn derivative(&self) -> f64 {
        self.l * self.f_prev
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let i = self.current(0, 0.0, stage, x);
        self.f_prev = (volt(x, self.a) - volt(x, self.b)) / self.l;
        if stage.commit {
            self.i_start = i;
        }
    }
    fn save(&mut self) {
        self.saved = (self.i_start, self.f_prev);
    }
    fn restore(&mut self) {
        (self.i_start, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        self.i_start = part_way(self.saved.0, self.i_start, share);
    }
    fn share_of_current(&self, _k: usize, i: f64, share: f64) -> f64 {
        part_way(self.i_start, i, share)
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance(m, self.a, self.b, 1.0 / Complex64::new(0.0, omega * self.l));
    }
    fn current_phasor(&self, _k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        (phasor(x, self.a) - phasor(x, self.b)) / Complex64::new(0.0, omega * self.l)
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        self.i_start = instant(self.current_phasor(0, omega, x));
    }
    fn zero_state(&mut self) {
        (self.i_start, self.f_prev) = (0.0, 0.0);
    }
    // In the dc solution the inductor is a short circuit whose current is an
    // unknown of that solution (`sim/dc.rs`).
    fn stamp_dc(&self, _m: &mut dyn Stamp) {}
    fn dc_branch(&self) -> Option<(Node, Node, DcBranch)> {
        Some((self.a, self.b, DcBranch::Inductance(self.l)))
    }
    fn add_dc_current(&mut self, i: f64) {
        self.i_start += i;
    }
}

/// i = C dv/dt. State: voltage. Derivative: dv/dt = i / C.
pub(crate) struct Capacitor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub c: f64,
    /// Voltage at the start of the step.
    pub v_start: f64,
    /// dv/dt of the previous stage.
    pub f_prev: f64,
    /// (v_start, f_prev) stored by `save`.
    pub saved: (f64, f64),
    /// The current at t = 0+ where it is an unknown of the solution.
    pub i_start: Option<f64>,
}

impl Capacitor {
    /// The branch current is alpha*C*v - equivalent(stage).
    fn equivalent(&self, stage: &Stage) -> f64 {
        self.c * (stage.alpha * self.v_start + stage.c * self.f_prev)
    }
}

impl Element for Capacitor {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, alpha * self.c);
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            inject(b, self.a, self.b, -self.equivalent(stage));
        }
    }
    fn current(&self, _k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        if let Some(i) = self.i_start.filter(|_| stage.is_initial()) {
            return i;
        }
        stage.alpha * self.c * (volt(x, self.a) - volt(x, self.b)) - self.equivalent(stage)
    }
    fn holds(&self) -> Option<(Node, Node, Hold)> {
        Some((self.a, self.b, Hold::Capacitor))
    }
    fn is_capacitive(&self) -> bool {
        true
    }
    fn capacitances(&self) -> usize {
        1
    }
    fn stamp_start(&self, _t: f64, stage: &Stage, first: usize, m: &mut dyn Stamp, b: &mut [f64]) {
        stamp_branch_current(m, self.a, self.b, first, true);
        m.add(first, first, -1.0 / (stage.alpha * self.c));
        b[first] = self.v_start;
    }
    fn set_start_currents(&mut self, i: Option<&[f64]>) {
        self.i_start = i.map(|i| i[0]);
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        give(false, self.v_start, self.f_prev);
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        give(State {
            is_current: false,
            start: self.v_start,
            end: volt(x, self.a) - volt(x, self.b),
            f_prev: self.f_prev,
            f: self.current(0, 0.0, stage, x) / self.c,
        });
    }
    fn derivative_count(&self) -> usize {
        1
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        out[0] = self.c;
        0.0
    }
    fn derivatives(&self, out: &mut [f64]) {
        out[0] = self.derivative();
    }
    fn derivative(&self) -> f64 {
        self.c * self.f_prev
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let i = self.current(0, 0.0, stage, x);
        self.f_prev = i / self.c;
        if stage.commit {
            self.v_start = volt(x, self.a) - volt(x, self.b);
        }
    }
    fn save(&mut self) {
        self.saved = (self.v_start, self.f_prev);
    }
    fn restore(&mut self) {
        (self.v_start, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        self.v_start = part_way(self.saved.0, self.v_start, share);
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance(m, self.a, self.b, Complex64::new(0.0, omega * self.c));
    }
    fn current_phasor(&self, _k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        Complex64::new(0.0, omega * self.c) * (phasor(x, self.a) - phasor(x, self.b))
    }
    fn init_from_phasor(&mut self, _omega: f64, x: &[Complex64]) {
        self.v_start = instant(phasor(x, self.a) - phasor(x, self.b));
    }
    fn zero_state(&mut self) {
        (self.v_start, self.f_prev) = (0.0, 0.0);
    }
    fn stamp_dc(&self, _m: &mut dyn Stamp) {
        // Open: no direct current.
    }
    fn dc_open(&self) -> Option<(Node, Node, f64)> {
        Some((self.a, self.b, self.c))
    }
    fn init_from_dc(&mut self, x: &[f64]) {
        self.v_start += volt(x, self.a) - volt(x, self.b);
    }
}

/// Relative change of the value of a controlled inductor or capacitor
/// against the one in the matrix above which the matrix takes it.
const VALUE_RESTAMP: f64 = 1e-3;
/// Change of the current by a better guess of the voltage, relative to the
/// current of the element, below which a stage counts as solved.
const VALUE_TOLERANCE: f64 = 1e-10;

/// The value of a controlled inductor or capacitor: the signal at the grid
/// points, limited, and joined by straight lines one step late
/// (`Followed`).
struct SignalValue {
    signal: usize,
    min: f64,
    max: f64,
    /// The value before the controls and in the phasor solutions.
    initial: f64,
    value: Followed,
    /// The value in the matrix.
    stamped: f64,
    /// The branch voltage at which the difference of the present value to
    /// `stamped` is a current.
    guess: f64,
    /// The time of the last stage, for `advance`.
    t: f64,
    limited: LimitedSignal,
}

impl SignalValue {
    fn new(signal: usize, min: f64, max: f64, initial: f64) -> Self {
        SignalValue {
            signal,
            min,
            max,
            initial,
            value: Followed::value(initial),
            stamped: initial,
            guess: 0.0,
            t: 0.0,
            limited: LimitedSignal::default(),
        }
    }

    fn read(&mut self, signals: &[f64]) -> SignalResponse {
        let v = signals[self.signal];
        let v = if v < self.min {
            self.limited.below += 1;
            self.min
        } else if v > self.max {
            self.limited.above += 1;
            self.max
        } else {
            v
        };
        if self.value.take(v) {
            SignalResponse::ValueChanged
        } else {
            SignalResponse::Unchanged
        }
    }

    /// The steady state the run starts from has the initial value.
    fn preset(&mut self) {
        self.value.set(self.initial);
        self.stamped = self.initial;
    }

    /// Compares the value at `t` and the conductances `of` it (in the stage)
    /// with those in the matrix, for the branch voltage `v` of the solution
    /// and a current of the size `current`. At t = 0+ the matrix always takes
    /// the present value: the equations with the currents of the
    /// capacitances as unknowns (`sim/start.rs`) hold it in their matrix.
    fn update(
        &mut self,
        t: f64,
        stage: &Stage,
        v: f64,
        current: f64,
        of: impl Fn(f64) -> f64,
    ) -> OperatingPoint {
        self.t = t;
        let now = self.value.at(t);
        if now == self.stamped {
            return OperatingPoint::Consistent;
        }
        if stage.is_initial() || (now - self.stamped).abs() > VALUE_RESTAMP * self.stamped {
            self.stamped = now;
            self.guess = v;
            return OperatingPoint::MatrixChanged;
        }
        let difference = (of(now) - of(self.stamped)).abs();
        let scale = (of(self.stamped) * v).abs().max(current.abs());
        if difference * (v - self.guess).abs() <= VALUE_TOLERANCE * scale {
            return OperatingPoint::Consistent;
        }
        self.guess = v;
        OperatingPoint::RhsChanged
    }
}

/// Inductor whose inductance a control signal gives (`SignalValue`). With
/// `keep_flux` false the state is the current and v = L(t) di/dt; with it,
/// the state is the flux linkage psi, v = d psi/dt and i = psi / L(t).
///
/// In a stage, with l = L(t) and the derivative f of the state:
/// current: i = v / (alpha l) + i_start + (c / alpha) f_prev;
/// flux: i = v / (alpha l) + (psi_start + (c / alpha) f_prev) / l.
/// The matrix holds 1 / (alpha L) at the value `stamped`; the difference to
/// the present one is a current at a guess of the voltage, which the
/// operating point iterates. While the value is that of the matrix, the
/// current mode computes what `Inductor` computes, in the same order.
pub(crate) struct ControlledInductor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    value: SignalValue,
    keep_flux: bool,
    /// Current or flux at the start of the step.
    state: f64,
    /// Its derivative in the previous stage.
    f_prev: f64,
    saved: (f64, f64),
}

impl ControlledInductor {
    pub fn new(
        name: String,
        (a, b): (Node, Node),
        signal: usize,
        (min, max, initial): (f64, f64, f64),
        keep_flux: bool,
    ) -> Self {
        ControlledInductor {
            name,
            a,
            b,
            value: SignalValue::new(signal, min, max, initial),
            keep_flux,
            state: 0.0,
            f_prev: 0.0,
            saved: (0.0, 0.0),
        }
    }

    /// The current that does not depend on the voltage of the stage, with
    /// the inductance `l`: what the state brings and the difference to the
    /// matrix at the guess.
    #[inline]
    fn known(&self, l: f64, stage: &Stage) -> f64 {
        let mut known = if self.keep_flux {
            (self.state + stage.c / stage.alpha * self.f_prev) / l
        } else {
            self.state + stage.c / stage.alpha * self.f_prev
        };
        let stamped = self.value.stamped;
        if l != stamped {
            known += (1.0 / (stage.alpha * l) - 1.0 / (stage.alpha * stamped)) * self.value.guess;
        }
        known
    }

    #[inline]
    fn voltage(&self, x: &[f64]) -> f64 {
        volt(x, self.a) - volt(x, self.b)
    }

    fn phasor_current(&self, omega: f64, x: &[Complex64]) -> Complex64 {
        (phasor(x, self.a) - phasor(x, self.b)) / Complex64::new(0.0, omega * self.value.initial)
    }
}

impl Element for ControlledInductor {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.value.value.prepare(stages);
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, 1.0 / (alpha * self.value.stamped));
    }
    both_rhs! {
        fn rhs(&self, t, stage, b) {
            inject(b, self.a, self.b, self.known(self.value.value.at(t), stage));
        }
    }
    fn current(&self, _k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.voltage(x) / (stage.alpha * self.value.stamped)
            + self.known(self.value.value.at(t), stage)
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        let v = self.voltage(x);
        let i = self.current(0, t, stage, x);
        self.value
            .update(t, stage, v, i, |l| 1.0 / (stage.alpha * l))
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        let l = self.value.value.at(self.value.t);
        let scale = if self.keep_flux { 1.0 / l } else { 1.0 };
        give(true, scale * self.state, scale * self.f_prev);
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        // The flux mode has the flux as its state: over L, a current.
        let l = self.value.value.at(self.value.t);
        let scale = if self.keep_flux { 1.0 / l } else { 1.0 };
        give(State {
            is_current: true,
            start: scale * self.state,
            end: self.current(0, self.value.t, stage, x),
            f_prev: scale * self.f_prev,
            f: self.voltage(x) / l,
        });
    }
    fn derivative_count(&self) -> usize {
        1
    }
    fn derivative_is_current(&self) -> bool {
        false
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        let l = self.value.value.at(self.value.t);
        out[0] = l;
        if self.keep_flux {
            (self.state / l).abs()
        } else {
            self.state.abs()
        }
    }
    fn derivatives(&self, out: &mut [f64]) {
        out[0] = self.derivative();
    }
    fn derivative(&self) -> f64 {
        // The flux mode carries the voltage itself; the current mode, di/dt.
        if self.keep_flux {
            self.f_prev
        } else {
            self.f_prev * self.value.value.at(self.value.t)
        }
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let v = self.voltage(x);
        if self.keep_flux {
            let flux = self.state + (v + stage.c * self.f_prev) / stage.alpha;
            self.f_prev = v;
            if stage.commit {
                self.state = flux;
            }
        } else {
            let i = self.current(0, self.value.t, stage, x);
            self.f_prev = v / self.value.value.at(self.value.t);
            if stage.commit {
                self.state = i;
            }
        }
        self.value.guess = v;
    }
    fn save(&mut self) {
        self.saved = (self.state, self.f_prev);
    }
    fn restore(&mut self) {
        (self.state, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        self.state = part_way(self.saved.0, self.state, share);
    }
    fn share_of_current(&self, _k: usize, i: f64, share: f64) -> f64 {
        // The state is the current, or the flux of the inductance of this time.
        let start = if self.keep_flux {
            self.state / self.value.value.at(self.value.t)
        } else {
            self.state
        };
        part_way(start, i, share)
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.value.signal);
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        self.value.read(signals)
    }
    fn limited_signal(&self) -> Option<LimitedSignal> {
        Some(self.value.limited)
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance(
            m,
            self.a,
            self.b,
            1.0 / Complex64::new(0.0, omega * self.value.initial),
        );
    }
    fn current_phasor(&self, _k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.phasor_current(omega, x)
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        self.value.preset();
        let i = instant(self.phasor_current(omega, x));
        self.state = if self.keep_flux {
            self.value.initial * i
        } else {
            i
        };
    }
    // In the dc solution the inductor is a short circuit whose current is an
    // unknown of that solution (`sim/dc.rs`).
    fn stamp_dc(&self, _m: &mut dyn Stamp) {}
    fn dc_branch(&self) -> Option<(Node, Node, DcBranch)> {
        Some((self.a, self.b, DcBranch::Inductance(self.value.initial)))
    }
    fn add_dc_current(&mut self, i: f64) {
        self.state += if self.keep_flux {
            self.value.initial * i
        } else {
            i
        };
    }
    fn zero_state(&mut self) {
        // The current (or the flux) and its derivative; the value stays
        // that of the signal at t = 0.
        (self.state, self.f_prev) = (0.0, 0.0);
    }
}

/// Capacitor whose capacitance a control signal gives (`SignalValue`). With
/// `keep_charge` false the state is the voltage and i = C(t) dv/dt; with it,
/// the state is the charge q, i = dq/dt and v = q / C(t).
///
/// In a stage, with k = C(t) and the derivative f of the state:
/// voltage: i = alpha k v - k (alpha v_start + c f_prev);
/// charge: i = alpha k v - (alpha q_start + c f_prev).
/// The matrix holds alpha C at the value `stamped`, as `ControlledInductor`
/// does; while the value is that of the matrix, the voltage mode computes
/// what `Capacitor` computes, in the same order.
pub(crate) struct ControlledCapacitor {
    pub name: String,
    pub a: Node,
    pub b: Node,
    value: SignalValue,
    keep_charge: bool,
    /// Voltage or charge at the start of the step.
    state: f64,
    /// Its derivative in the previous stage.
    f_prev: f64,
    saved: (f64, f64),
    /// The current at t = 0+ where it is an unknown of the solution.
    i_start: Option<f64>,
}

impl ControlledCapacitor {
    pub fn new(
        name: String,
        (a, b): (Node, Node),
        signal: usize,
        (min, max, initial): (f64, f64, f64),
        keep_charge: bool,
    ) -> Self {
        ControlledCapacitor {
            name,
            a,
            b,
            value: SignalValue::new(signal, min, max, initial),
            keep_charge,
            state: 0.0,
            f_prev: 0.0,
            saved: (0.0, 0.0),
            i_start: None,
        }
    }

    /// The current that does not depend on the voltage of the stage, with
    /// the capacitance `k` (the current is alpha C v minus it).
    #[inline]
    fn equivalent(&self, k: f64, stage: &Stage) -> f64 {
        let mut equivalent = if self.keep_charge {
            stage.alpha * self.state + stage.c * self.f_prev
        } else {
            k * (stage.alpha * self.state + stage.c * self.f_prev)
        };
        let stamped = self.value.stamped;
        if k != stamped {
            equivalent -= stage.alpha * (k - stamped) * self.value.guess;
        }
        equivalent
    }

    #[inline]
    fn voltage(&self, x: &[f64]) -> f64 {
        volt(x, self.a) - volt(x, self.b)
    }

    /// The voltage that the state gives at the capacitance `k`.
    fn state_voltage(&self, k: f64) -> f64 {
        if self.keep_charge {
            self.state / k
        } else {
            self.state
        }
    }

    fn admittance(&self, omega: f64) -> Complex64 {
        Complex64::new(0.0, omega * self.value.initial)
    }
}

impl Element for ControlledCapacitor {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.value.value.prepare(stages);
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, alpha * self.value.stamped);
    }
    both_rhs! {
        fn rhs(&self, t, stage, b) {
            inject(
                b,
                self.a,
                self.b,
                -self.equivalent(self.value.value.at(t), stage),
            );
        }
    }
    fn current(&self, _k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        if let Some(i) = self.i_start.filter(|_| stage.is_initial()) {
            return i;
        }
        stage.alpha * self.value.stamped * self.voltage(x)
            - self.equivalent(self.value.value.at(t), stage)
    }
    fn holds(&self) -> Option<(Node, Node, Hold)> {
        Some((self.a, self.b, Hold::Capacitor))
    }
    fn is_capacitive(&self) -> bool {
        true
    }
    fn capacitances(&self) -> usize {
        1
    }
    // The stage at t = 0+ has the present value in the matrix
    // (`SignalValue::update`).
    fn stamp_start(&self, _t: f64, stage: &Stage, first: usize, m: &mut dyn Stamp, b: &mut [f64]) {
        let k = self.value.stamped;
        stamp_branch_current(m, self.a, self.b, first, true);
        m.add(first, first, -1.0 / (stage.alpha * k));
        b[first] = self.state_voltage(k);
    }
    fn set_start_currents(&mut self, i: Option<&[f64]>) {
        self.i_start = i.map(|i| i[0]);
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        let v = self.voltage(x);
        let i =
            stage.alpha * self.value.stamped * v - self.equivalent(self.value.value.at(t), stage);
        self.value.update(t, stage, v, i, |k| stage.alpha * k)
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        let c = self.value.value.at(self.value.t);
        let scale = if self.keep_charge { 1.0 / c } else { 1.0 };
        give(false, scale * self.state, scale * self.f_prev);
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        // The charge mode has the charge as its state: over C, a voltage.
        let c = self.value.value.at(self.value.t);
        let scale = if self.keep_charge { 1.0 / c } else { 1.0 };
        give(State {
            is_current: false,
            start: scale * self.state,
            end: self.voltage(x),
            f_prev: scale * self.f_prev,
            f: self.current(0, self.value.t, stage, x) / c,
        });
    }
    fn derivative_count(&self) -> usize {
        1
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        out[0] = self.value.value.at(self.value.t);
        0.0
    }
    fn derivatives(&self, out: &mut [f64]) {
        out[0] = self.derivative();
    }
    fn derivative(&self) -> f64 {
        // The charge mode carries the current itself; the voltage mode, dv/dt.
        if self.keep_charge {
            self.f_prev
        } else {
            self.f_prev * self.value.value.at(self.value.t)
        }
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let i = self.current(0, self.value.t, stage, x);
        let v = self.voltage(x);
        if self.keep_charge {
            let charge = self.state + (i + stage.c * self.f_prev) / stage.alpha;
            self.f_prev = i;
            if stage.commit {
                self.state = charge;
            }
        } else {
            self.f_prev = i / self.value.value.at(self.value.t);
            if stage.commit {
                self.state = v;
            }
        }
        self.value.guess = v;
    }
    fn save(&mut self) {
        self.saved = (self.state, self.f_prev);
    }
    fn restore(&mut self) {
        (self.state, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        self.state = part_way(self.saved.0, self.state, share);
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        out.push(self.value.signal);
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        self.value.read(signals)
    }
    fn limited_signal(&self) -> Option<LimitedSignal> {
        Some(self.value.limited)
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance(m, self.a, self.b, self.admittance(omega));
    }
    fn current_phasor(&self, _k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.admittance(omega) * (phasor(x, self.a) - phasor(x, self.b))
    }
    fn init_from_phasor(&mut self, _omega: f64, x: &[Complex64]) {
        self.value.preset();
        let v = instant(phasor(x, self.a) - phasor(x, self.b));
        self.state = if self.keep_charge {
            self.value.initial * v
        } else {
            v
        };
    }
    fn zero_state(&mut self) {
        // The voltage (or the charge) and its derivative.
        (self.state, self.f_prev) = (0.0, 0.0);
    }
    fn stamp_dc(&self, _m: &mut dyn Stamp) {
        // Open: no direct current.
    }
    fn dc_open(&self) -> Option<(Node, Node, f64)> {
        Some((self.a, self.b, self.value.initial))
    }
    fn init_from_dc(&mut self, x: &[f64]) {
        let v = volt(x, self.a) - volt(x, self.b);
        self.state += if self.keep_charge {
            self.value.initial * v
        } else {
            v
        };
    }
}

/// A 3x3 matrix of which the leading n x n block is used.
pub(crate) type Mat3 = [[f64; 3]; 3];

/// An M x M matrix of which the leading n x n block is used: the matrices
/// of a coupled element of up to M branches (M = 3 for three phases).
pub(crate) type Mat<const M: usize> = [[f64; M]; M];

/// Inverse of the leading n x n block of `m` (Gauss-Jordan with partial
/// pivoting); `None` when it is singular.
pub(crate) fn invert<T: Scalar, const M: usize>(m: &[[T; M]; M], n: usize) -> Option<[[T; M]; M]> {
    let mut a = *m;
    let mut inv = [[T::ZERO; M]; M];
    for (k, row) in inv.iter_mut().enumerate().take(n) {
        row[k] = T::ONE;
    }
    let scale = a
        .iter()
        .take(n)
        .flat_map(|r| r.iter().take(n))
        .fold(0.0_f64, |s, v| s.max(v.magnitude()));
    for col in 0..n {
        let p =
            (col..n).max_by(|&i, &j| a[i][col].magnitude().total_cmp(&a[j][col].magnitude()))?;
        // Also rejects NaN.
        if a[p][col].magnitude().partial_cmp(&(1e-14 * scale)) != Some(std::cmp::Ordering::Greater)
        {
            return None;
        }
        a.swap(col, p);
        inv.swap(col, p);
        let pivot = a[col][col];
        for k in 0..n {
            a[col][k] = a[col][k] / pivot;
            inv[col][k] = inv[col][k] / pivot;
        }
        for r in 0..n {
            if r != col {
                let f = a[r][col];
                if f != T::ZERO {
                    for k in 0..n {
                        a[r][k] = a[r][k] - f * a[col][k];
                        inv[r][k] = inv[r][k] - f * inv[col][k];
                    }
                }
            }
        }
    }
    Some(inv)
}

fn mat_mul<const M: usize>(a: &Mat<M>, b: &Mat<M>, n: usize) -> Mat<M> {
    let mut c = [[0.0; M]; M];
    for i in 0..n {
        for j in 0..n {
            c[i][j] = (0..n).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    c
}

/// G = (R + alpha L)^-1 and H = G L of a `CoupledRl` for one `alpha`.
#[derive(Clone, Copy)]
struct RlConductance<const M: usize> {
    alpha: f64,
    g: Mat<M>,
    h: Mat<M>,
}

/// n coupled series branches (n <= M) with resistance and inductance
/// matrices: v = R i + L di/dt, where v[k] = V(a[k]) - V(b[k]) and i[k]
/// flows from a[k] to b[k]. State: the currents.
///
/// With the stage formula di/dt = alpha (i - i_start) - c f_prev the branch
/// equation becomes (R + alpha L) i = v + L (alpha i_start + c f_prev), so
/// i = G v + h with G = (R + alpha L)^-1 and h = G L (alpha i_start + c f_prev).
pub(crate) struct CoupledRl<const M: usize = 3> {
    pub name: String,
    pub n: usize,
    pub a: [Node; M],
    pub b: [Node; M],
    pub r: Mat<M>,
    pub l: Mat<M>,
    pub i_start: [f64; M],
    pub f_prev: [f64; M],
    saved: ([f64; M], [f64; M]),
    /// Initial (r, l) followed by scheduled changes.
    states: Vec<(Mat<M>, Mat<M>)>,
    change_times: Vec<f64>,
    active: usize,
    /// Cached conductance sets per state: the stage coefficients of `prepare`,
    /// followed by at most one for the part of a split step (`prepare_alpha`).
    caches: Vec<Vec<RlConductance<M>>>,
    /// Number of entries of `caches[k]` that `prepare` computed.
    prepared: usize,
    event_name: Option<String>,
}

impl<const M: usize> CoupledRl<M> {
    pub fn new(name: String, n: usize, a: [Node; M], b: [Node; M], r: Mat<M>, l: Mat<M>) -> Self {
        Self::with_changes(name, n, a, b, r, l, Vec::new(), None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_changes(
        name: String,
        n: usize,
        a: [Node; M],
        b: [Node; M],
        r: Mat<M>,
        l: Mat<M>,
        changes: Vec<(f64, Mat<M>, Mat<M>)>,
        event_name: Option<String>,
    ) -> Self {
        let mut states = Vec::with_capacity(1 + changes.len());
        states.push((r, l));
        let mut change_times = Vec::with_capacity(changes.len());
        for (t, cr, cl) in changes {
            change_times.push(t);
            states.push((cr, cl));
        }
        let caches = vec![Vec::new(); states.len()];
        CoupledRl {
            name,
            n,
            a,
            b,
            r,
            l,
            i_start: [0.0; M],
            f_prev: [0.0; M],
            saved: ([0.0; M], [0.0; M]),
            states,
            change_times,
            active: 0,
            caches,
            prepared: 0,
            event_name,
        }
    }

    /// `None` when R + alpha L is singular to rounding: L is positive
    /// definite (validated), but a zero-sequence value many orders of
    /// magnitude above the positive-sequence one leaves no digits for the
    /// difference between the phases.
    fn compute_for(n: usize, r: &Mat<M>, l: &Mat<M>, alpha: f64) -> Option<RlConductance<M>> {
        let mut m = [[0.0; M]; M];
        for i in 0..n {
            for j in 0..n {
                m[i][j] = r[i][j] + alpha * l[i][j];
            }
        }
        let g = invert(&m, n)?;
        // H = G L = (I - G R) / alpha. Where the sequences differ by a factor
        // k, the entries of G times those of L are k times the entries of H,
        // and the product loses that many digits. The second form loses them
        // of G R only, which is the small part of I - G R where alpha L is
        // far above R: in the first part of the first step (alpha of 1e6
        // steps), where what is lost in h is a voltage error 1 / G larger.
        // It is used where the product loses more than two digits.
        const LOST: f64 = 100.0;
        let largest = |a: &Mat<M>| a.iter().flatten().fold(0.0_f64, |m, x| m.max(x.abs()));
        let mut h = mat_mul(&g, l, n);
        let mut terms = 0.0_f64;
        for gi in g.iter().take(n) {
            // L is symmetric: its row j is its column j.
            for lj in l.iter().take(n) {
                terms = terms.max((0..n).map(|k| (gi[k] * lj[k]).abs()).sum());
            }
        }
        if terms > LOST * largest(&h) && alpha * largest(l) > largest(r) {
            h = mat_mul(&g, r, n);
            for (i, row) in h.iter_mut().enumerate().take(n) {
                for (j, x) in row.iter_mut().enumerate().take(n) {
                    *x = (f64::from(u8::from(i == j)) - *x) / alpha;
                }
            }
        }
        Some(RlConductance { alpha, g, h })
    }

    /// (R + j omega L)^-1, or `None` when it is singular to rounding.
    fn try_admittance(&self, omega: f64) -> Option<[[Complex64; M]; M]> {
        let mut z = [[Complex64::ZERO; M]; M];
        for i in 0..self.n {
            for j in 0..self.n {
                z[i][j] = Complex64::new(self.r[i][j], omega * self.l[i][j]);
            }
        }
        invert(&z, self.n)
    }

    /// (R + j omega L)^-1. A phasor solution is only computed after
    /// `phasor_singular` returned `None` for every element.
    fn admittance(&self, omega: f64) -> [[Complex64; M]; M] {
        self.try_admittance(omega)
            .expect("phasor_singular was checked before the phasor solution")
    }

    /// The values for a stage coefficient given to `prepare` or
    /// `prepare_alpha`.
    fn conductance(&self, alpha: f64) -> RlConductance<M> {
        self.caches[self.active]
            .iter()
            .find(|c| c.alpha == alpha)
            .copied()
            .expect("prepare or prepare_alpha computed the stage coefficient")
    }

    fn history(&self, cd: &RlConductance<M>, stage: &Stage) -> [f64; M] {
        let n = self.n;
        let mut y = [0.0; M];
        for (j, yj) in y.iter_mut().enumerate().take(n) {
            *yj = stage.alpha * self.i_start[j] + stage.c * self.f_prev[j];
        }
        let mut h = [0.0; M];
        for (k, hk) in h.iter_mut().enumerate().take(n) {
            *hk = (0..n).map(|j| cd.h[k][j] * y[j]).sum();
        }
        h
    }

    fn currents(&self, stage: &Stage, x: &[f64]) -> [f64; M] {
        let cd = self.conductance(stage.alpha);
        let h = self.history(&cd, stage);
        let v = branch_voltages(x, &self.a, &self.b, self.n);
        let mut i = [0.0; M];
        for k in 0..self.n {
            i[k] = (0..self.n).map(|j| cd.g[k][j] * v[j]).sum::<f64>() + h[k];
        }
        i
    }
}

impl<const M: usize> Element for CoupledRl<M> {
    fn acts_at_steps(&self) -> bool {
        // Acts only at the times of its schedule.
        !self.change_times.is_empty()
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn pre_step_changed(
        &mut self,
        t: f64,
        tol: f64,
        actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let mut changed = false;
        while self.active < self.change_times.len() && self.change_times[self.active] <= t + tol {
            self.active += 1;
            let (r, l) = self.states[self.active];
            self.r = r;
            self.l = l;
            changed = true;
        }
        if changed {
            if let Some(name) = &self.event_name {
                actions.push((name.clone(), SwitchAction::Step));
            }
        }
        changed
    }
    fn action_times(&self) -> Vec<f64> {
        self.change_times.clone()
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        let alphas = stages.alphas();
        for (cache, (r, l)) in self.caches.iter_mut().zip(&self.states) {
            cache.clear();
            for &alpha in &alphas {
                let cd = Self::compute_for(self.n, r, l, alpha).ok_or_else(|| {
                    "its resistance and inductance matrices differ by too many orders of magnitude \
                     between the phases to be inverted in floating point"
                        .to_string()
                })?;
                cache.push(cd);
            }
        }
        self.prepared = alphas.len();
        Ok(())
    }
    fn prepare_alpha(&mut self, alpha: f64) -> Result<(), String> {
        let cache = &mut self.caches[self.active];
        if cache.iter().any(|c| c.alpha == alpha) {
            return Ok(());
        }
        let (r, l) = &self.states[self.active];
        let cd = Self::compute_for(self.n, r, l, alpha).ok_or_else(|| {
            "its resistance and inductance matrices differ by too many orders of magnitude \
             between the phases to be inverted in floating point for a part of a time step"
                .to_string()
        })?;
        cache.truncate(self.prepared);
        cache.push(cd);
        Ok(())
    }
    fn structure(&self, m: &mut dyn Stamp) {
        // Every entry of the conductance matrix; asked for before `prepare`.
        stamp_conductance_matrix(m, &self.a, &self.b, &[[1.0; M]; M], self.n);
    }
    fn phasor_singular(&self, omega: f64) -> Option<usize> {
        if self.try_admittance(omega).is_some() {
            return None;
        }
        // Any of its nodes names the place; gnd has no unknown.
        Some(
            self.a
                .iter()
                .chain(&self.b)
                .take(2 * self.n)
                .find_map(|n| *n)
                .unwrap_or(0),
        )
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let cd = self.conductance(alpha);
        stamp_conductance_matrix(m, &self.a, &self.b, &cd.g, self.n);
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            let cd = self.conductance(stage.alpha);
            let h = self.history(&cd, stage);
            for (k, hk) in h.iter().enumerate().take(self.n) {
                inject(b, self.a[k], self.b[k], *hk);
            }
        }
    }
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        self.currents(stage, x)[k]
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        for k in 0..self.n {
            give(true, self.i_start[k], self.f_prev[k]);
        }
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        let i = self.currents(stage, x);
        for (k, end) in i.into_iter().enumerate().take(self.n) {
            let (start, f_prev) = (self.i_start[k], self.f_prev[k]);
            give(State {
                is_current: true,
                start,
                end,
                f_prev,
                f: stage.alpha * (end - start) - stage.c * f_prev,
            });
        }
    }
    fn derivative_count(&self) -> usize {
        self.n
    }
    fn derivative_is_current(&self) -> bool {
        false
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        for (k, o) in out.iter_mut().enumerate().take(self.n) {
            *o = (0..self.n).map(|j| self.l[k][j].abs()).sum();
        }
        (0..self.n).fold(0.0, |m, k| self.i_start[k].abs().max(m))
    }
    fn derivatives(&self, out: &mut [f64]) {
        for (k, o) in out.iter_mut().enumerate().take(self.n) {
            *o = (0..self.n).map(|j| self.l[k][j] * self.f_prev[j]).sum();
        }
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let i = self.currents(stage, x);
        for k in 0..self.n {
            self.f_prev[k] = stage.alpha * (i[k] - self.i_start[k]) - stage.c * self.f_prev[k];
        }
        if stage.commit {
            self.i_start = i;
        }
    }
    fn save(&mut self) {
        self.saved = (self.i_start, self.f_prev);
    }
    fn restore(&mut self) {
        (self.i_start, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        all_part_way(&self.saved.0, &mut self.i_start, share);
    }
    fn share_of_current(&self, k: usize, i: f64, share: f64) -> f64 {
        part_way(self.i_start[k], i, share)
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance_matrix(m, &self.a, &self.b, &self.admittance(omega), self.n);
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        matrix_currents(&self.admittance(omega), &self.a, &self.b, self.n, x)[k]
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let i = matrix_currents(&self.admittance(omega), &self.a, &self.b, self.n, x);
        for k in 0..self.n {
            self.i_start[k] = instant(i[k]);
        }
    }
    fn zero_state(&mut self) {
        (self.i_start, self.f_prev) = ([0.0; M], [0.0; M]);
    }
}

/// n coupled capacitances (n <= M): i = C dv/dt with a nodal capacitance
/// matrix C, v[k] = V(a[k]) - V(b[k]). State: the voltages.
///
/// With dv/dt = alpha (v - v_start) - c f_prev, i = alpha C v - q with
/// q = C (alpha v_start + c f_prev).
pub(crate) struct CapacitanceMatrix<const M: usize = 3> {
    pub name: String,
    pub n: usize,
    pub a: [Node; M],
    pub b: [Node; M],
    pub c: Mat<M>,
    pub v_start: [f64; M],
    pub f_prev: [f64; M],
    saved: ([f64; M], [f64; M]),
    /// The currents at t = 0+ where they are unknowns of the solution.
    i_start: Option<[f64; M]>,
}

impl<const M: usize> CapacitanceMatrix<M> {
    pub fn new(name: String, n: usize, a: [Node; M], b: [Node; M], c: Mat<M>) -> Self {
        CapacitanceMatrix {
            name,
            n,
            a,
            b,
            c,
            v_start: [0.0; M],
            f_prev: [0.0; M],
            saved: ([0.0; M], [0.0; M]),
            i_start: None,
        }
    }

    /// j omega C.
    fn admittance(&self, omega: f64) -> [[Complex64; M]; M] {
        self.c
            .map(|row| row.map(|c| Complex64::new(0.0, omega * c)))
    }

    fn equivalent(&self, stage: &Stage) -> [f64; M] {
        let n = self.n;
        let mut q = [0.0; M];
        for (k, qk) in q.iter_mut().enumerate().take(n) {
            *qk = (0..n)
                .map(|j| self.c[k][j] * (stage.alpha * self.v_start[j] + stage.c * self.f_prev[j]))
                .sum();
        }
        q
    }

    fn currents(&self, stage: &Stage, x: &[f64]) -> [f64; M] {
        let v = branch_voltages(x, &self.a, &self.b, self.n);
        let q = self.equivalent(stage);
        let mut i = [0.0; M];
        for k in 0..self.n {
            i[k] = stage.alpha * (0..self.n).map(|j| self.c[k][j] * v[j]).sum::<f64>() - q[k];
        }
        i
    }
}

impl<const M: usize> Element for CapacitanceMatrix<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let mut g = [[0.0; M]; M];
        for (gj, cj) in g.iter_mut().zip(&self.c) {
            for (gjk, cjk) in gj.iter_mut().zip(cj) {
                *gjk = alpha * cjk;
            }
        }
        stamp_conductance_matrix(m, &self.a, &self.b, &g, self.n);
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            let q = self.equivalent(stage);
            for (k, qk) in q.iter().enumerate().take(self.n) {
                inject(b, self.a[k], self.b[k], -qk);
            }
        }
    }
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        match self.i_start {
            Some(i) if stage.is_initial() => i[k],
            _ => self.currents(stage, x)[k],
        }
    }
    fn is_capacitive(&self) -> bool {
        true
    }
    fn capacitances(&self) -> usize {
        self.n
    }
    fn set_start_currents(&mut self, i: Option<&[f64]>) {
        self.i_start = i.map(|i| std::array::from_fn(|k| i.get(k).copied().unwrap_or(0.0)));
    }
    // Every equation divided by its own capacitance.
    fn stamp_start(&self, _t: f64, stage: &Stage, first: usize, m: &mut dyn Stamp, b: &mut [f64]) {
        for k in 0..self.n {
            let row = first + k;
            stamp_branch_current(m, self.a[k], self.b[k], row, false);
            m.add(row, row, -1.0 / (stage.alpha * self.c[k][k]));
            for j in 0..self.n {
                let share = self.c[k][j] / self.c[k][k];
                if let Some(a) = self.a[j] {
                    m.add(row, a, share);
                }
                if let Some(b) = self.b[j] {
                    m.add(row, b, -share);
                }
                b[row] += share * self.v_start[j];
            }
        }
    }
    fn has_states(&self) -> bool {
        true
    }
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        for k in 0..self.n {
            give(false, self.v_start[k], self.f_prev[k]);
        }
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        let v = branch_voltages(x, &self.a, &self.b, self.n);
        for (k, end) in v.into_iter().enumerate().take(self.n) {
            let (start, f_prev) = (self.v_start[k], self.f_prev[k]);
            give(State {
                is_current: false,
                start,
                end,
                f_prev,
                f: stage.alpha * (end - start) - stage.c * f_prev,
            });
        }
    }
    fn derivative_count(&self) -> usize {
        self.n
    }
    fn rounding_terms(&self, out: &mut [f64]) -> f64 {
        for (k, o) in out.iter_mut().enumerate().take(self.n) {
            *o = (0..self.n).map(|j| self.c[k][j].abs()).sum();
        }
        0.0
    }
    fn derivatives(&self, out: &mut [f64]) {
        for (k, o) in out.iter_mut().enumerate().take(self.n) {
            *o = (0..self.n).map(|j| self.c[k][j] * self.f_prev[j]).sum();
        }
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let v = branch_voltages(x, &self.a, &self.b, self.n);
        for k in 0..self.n {
            self.f_prev[k] = stage.alpha * (v[k] - self.v_start[k]) - stage.c * self.f_prev[k];
        }
        if stage.commit {
            self.v_start = v;
        }
    }
    fn save(&mut self) {
        self.saved = (self.v_start, self.f_prev);
    }
    fn restore(&mut self) {
        (self.v_start, self.f_prev) = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        all_part_way(&self.saved.0, &mut self.v_start, share);
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        stamp_conductance_matrix(m, &self.a, &self.b, &self.admittance(omega), self.n);
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        matrix_currents(&self.admittance(omega), &self.a, &self.b, self.n, x)[k]
    }
    fn init_from_phasor(&mut self, _omega: f64, x: &[Complex64]) {
        for k in 0..self.n {
            self.v_start[k] = instant(phasor(x, self.a[k]) - phasor(x, self.b[k]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_of_a_coupled_matrix() {
        let m = [[2.0, 0.5, 0.1], [0.5, 3.0, 0.2], [0.1, 0.2, 4.0]];
        let inv = invert(&m, 3).unwrap();
        let p = mat_mul(&m, &inv, 3);
        for (i, row) in p.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                let e = if i == j { 1.0 } else { 0.0 };
                assert!((v - e).abs() < 1e-14, "{p:?}");
            }
        }
        assert!(invert(&[[1.0, 2.0, 0.0], [2.0, 4.0, 0.0], [0.0, 0.0, 1.0]], 3).is_none());
        assert_eq!(
            invert(&[[4.0, 0.0, 0.0], [0.0; 3], [0.0; 3]], 1).unwrap()[0][0],
            0.25
        );
    }

    /// The same for a controlled capacitor with either kept quantity, also
    /// where the value at the time of the stage differs from the one in the
    /// matrix: the stage at t = 0+ takes the present value first.
    #[test]
    fn the_start_equations_of_a_controlled_capacitor_are_those_of_the_stage() {
        use crate::sparse::Triplets;
        for keep_charge in [false, true] {
            let mut e = ControlledCapacitor::new(
                "C".into(),
                (Some(0), Some(1)),
                0,
                (1e-7, f64::INFINITY, 2e-6),
                keep_charge,
            );
            e.state = if keep_charge { 2e-6 * 5.0 } else { 5.0 };
            assert_eq!(e.read(&[3e-6]), SignalResponse::ValueChanged);
            let stage = Stage {
                alpha: 1e9,
                c: 0.0,
                time_fraction: 1.0,
                commit: false,
            };
            assert!(stage.is_initial());
            let mut x = vec![11.0, 3.0];
            assert_eq!(
                e.update_operating_point(0.0, &stage, &x),
                OperatingPoint::MatrixChanged
            );
            assert_eq!(e.value.stamped, 3e-6);
            assert_eq!(
                e.update_operating_point(0.0, &stage, &x),
                OperatingPoint::Consistent
            );
            let i = e.current(0, 0.0, &stage, &x);
            x.push(e.capacitance_current(0, 0.0, &stage, &x));
            let mut m = Triplets {
                entries: Vec::new(),
            };
            let mut b = vec![0.0; 3];
            e.stamp_start(0.0, &stage, 2, &mut m, &mut b);
            let mut sum = vec![0.0; 3];
            for (row, col, value) in m.entries {
                sum[row] += value * x[col];
            }
            let expected = [x[2], -x[2], b[2]];
            for (a, e) in sum.iter().zip(expected) {
                assert!(
                    (a - e).abs() < 1e-9 * e.abs().max(1.0),
                    "{sum:?} {expected:?}"
                );
            }
            assert!((x[2] - i).abs() < 1e-12 * i.abs(), "{} {i}", x[2]);
            // The voltage the state gives: 5 V kept, or the charge of 5 V
            // at 2 uF in 3 uF.
            let v = if keep_charge { 5.0 * 2.0 / 3.0 } else { 5.0 };
            assert!((b[2] - v).abs() < 1e-12, "{} {v}", b[2]);
        }
    }

    impl ControlledCapacitor {
        fn read(&mut self, signals: &[f64]) -> SignalResponse {
            self.read_signals(signals)
        }
    }

    /// The equations with the currents of the capacitances as unknowns hold
    /// for any node voltages and the currents that follow from them.
    #[test]
    fn the_start_equations_of_coupled_capacitances_are_those_of_the_stage() {
        use crate::sparse::Triplets;
        let c = [[3e-6, -1e-6, 0.0], [-1e-6, 2e-6, 0.0], [0.0; 3]];
        let nodes = ([Some(0), Some(1), None], [Some(2), None, None]);
        let mut e = CapacitanceMatrix::new("C".into(), 2, nodes.0, nodes.1, c);
        e.v_start = [5.0, -7.0, 0.0];
        let stage = Stage {
            alpha: 1e3,
            c: 0.0,
            time_fraction: 1.0,
            commit: false,
        };
        let mut x = vec![11.0, 3.0, 2.0];
        x.extend([e.current(0, 0.0, &stage, &x), e.current(1, 0.0, &stage, &x)]);
        let mut m = Triplets {
            entries: Vec::new(),
        };
        let mut b = vec![0.0; 5];
        e.stamp_start(0.0, &stage, 3, &mut m, &mut b);
        let mut sum = vec![0.0; 5];
        for (row, col, value) in m.entries {
            sum[row] += value * x[col];
        }
        let expected = [x[3], x[4], -x[3], b[3], b[4]];
        for (a, e) in sum.iter().zip(expected) {
            assert!((a - e).abs() < 1e-12, "{sum:?} {expected:?}");
        }
        // The currents of the solution at t = 0+ hold in its stages only.
        e.set_start_currents(Some(&[0.25, -0.5]));
        let regular = Stage {
            commit: true,
            ..stage
        };
        assert_eq!(e.current(1, 0.0, &stage, &x), -0.5);
        assert_eq!(e.current(1, 0.0, &regular, &x), x[4]);
        e.set_start_currents(None);
        assert_eq!(e.current(1, 0.0, &stage, &x), x[4]);
    }
}
