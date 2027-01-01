//! Switching elements: the contact that opens at a current zero, the
//! time-controlled switch, the fault and the resistor with two values (diode,
//! controlled switch and thyristor).

use super::{
    add, instant, phasor, stamp_branch_current, stamp_conductance, volt, DcBranch, DcState,
    Element, Node, OperatingPoint, SignalResponse, Stage, SwitchAction, Tolerance,
};
use crate::linalg::{Complex64, Stamp};
use crate::sim::SHORT_REVERSAL_S;

/// State of an ideal contact that opens either at once or at the first
/// current zero after the command, and closes either at once or at the first
/// zero of the voltage across it after the command.
#[derive(Debug, Clone, Default)]
pub(crate) struct Breaker {
    pub closed: bool,
    /// Current at the end of the last completed step.
    pub i_last: f64,
    /// Largest |current| since the contact closed.
    pub i_peak: f64,
    /// Sign of the current when the opening command was first seen.
    pub pending_sign: Option<f64>,
    /// (i_last, i_peak, v_last, v_peak) stored by `save`.
    pub saved: (f64, f64, f64, f64),
    /// Voltage across the contact at the end of the last completed step
    /// (kept only by a contact that closes at a voltage zero).
    pub v_last: f64,
    /// Largest |voltage| since the contact opened.
    pub v_peak: f64,
    /// Sign of the voltage when the closing command was first seen, while a
    /// contact that closes at a voltage zero waits for it.
    pub pending_close_sign: Option<f64>,
    /// No part of a step has ended since the start of the run or since the
    /// contact last moved: `i_last` and `v_last` do not say where the current
    /// and the voltage are going.
    pub fresh: bool,
    /// `fresh`, stored by `save`.
    pub saved_fresh: bool,
    /// A command to wait for a zero came while the contact was `fresh`; it is
    /// judged at the next grid point.
    pub held: bool,
}

impl Breaker {
    pub fn new(closed: bool) -> Self {
        Breaker {
            closed,
            ..Breaker::default()
        }
    }

    /// Moves towards the commanded state at a grid point; returns the action
    /// taken. An opening waits for a current zero when `at_current_zero`:
    /// the current has changed sign since the command, or is negligible
    /// (below 1e-9 of its peak since closing, or 1e-12 A). A contact that is
    /// `fresh` has no such current yet: the 0 it starts from is no zero
    /// crossing, and the command is held until the next grid point (#352).
    pub fn command(&mut self, closed: bool, at_current_zero: bool) -> Option<SwitchAction> {
        self.command_both(closed, at_current_zero, false)
    }

    /// `command`, where a closing waits for a zero of the voltage across the
    /// contact when `at_voltage_zero`: the voltage has changed sign since
    /// the command, or is negligible (below 1e-9 of its peak since opening,
    /// or 1e-12 V).
    pub fn command_both(
        &mut self,
        closed: bool,
        at_current_zero: bool,
        at_voltage_zero: bool,
    ) -> Option<SwitchAction> {
        self.held = false;
        if closed == self.closed {
            self.pending_sign = None;
            self.pending_close_sign = None;
            return None;
        }
        if closed {
            if at_voltage_zero {
                let v = self.v_last;
                let negligible = (1e-9 * self.v_peak).max(1e-12);
                if self.unknown(self.pending_close_sign, v, self.v_peak) {
                    self.held = true;
                    return None;
                }
                let close_now =
                    v.abs() <= negligible || self.pending_close_sign.is_some_and(|s| s * v < 0.0);
                if !close_now {
                    if self.pending_close_sign.is_none() {
                        self.pending_close_sign = Some(v.signum());
                    }
                    return None;
                }
            }
            return Some(self.close());
        }
        let i = self.i_last;
        if at_current_zero && self.unknown(self.pending_sign, i, self.i_peak) {
            self.held = true;
            return None;
        }
        let open_now = if at_current_zero {
            let negligible = (1e-9 * self.i_peak).max(1e-12);
            i.abs() <= negligible || self.pending_sign.is_some_and(|s| s * i < 0.0)
        } else {
            true
        };
        if open_now {
            Some(self.open())
        } else {
            if self.pending_sign.is_none() {
                self.pending_sign = Some(i.signum());
            }
            None
        }
    }

    /// True when a command that is not `pending` yet cannot be judged by
    /// `value`: the contact is `fresh`, and the steady state the run starts
    /// from (the only one that gives a fresh contact a peak) does not give
    /// the value a sign.
    fn unknown(&self, pending: Option<f64>, value: f64, peak: f64) -> bool {
        self.fresh && pending.is_none() && (peak == 0.0 || value.abs() <= 1e-9 * peak)
    }

    /// The solution at t = 0+ is complete, with the commands of t = 0 in it:
    /// the commands after it wait for a step.
    pub fn started(&mut self) {
        self.fresh = true;
    }

    /// Records the current at the end of a step. `record_peak` is false at
    /// `t = 0+` so an impulse spike from inconsistent initial conditions does
    /// not inflate `i_peak` and cause early current-zero opening (#73).
    pub fn commit(&mut self, i: f64, record_peak: bool) {
        self.i_last = i;
        if record_peak {
            self.fresh = false;
            self.i_peak = self.i_peak.max(i.abs());
        }
    }

    /// Records the voltage across the contact at the end of a step, for a
    /// closing at a voltage zero (as `commit`).
    pub fn commit_voltage(&mut self, v: f64, record_peak: bool) {
        self.v_last = v;
        if record_peak && !self.closed {
            self.v_peak = self.v_peak.max(v.abs());
        }
    }

    /// The contact was told to open and waits for a current zero.
    pub fn waiting_to_open(&self) -> bool {
        self.pending_sign.is_some() || (self.held && self.closed)
    }

    pub fn save(&mut self) {
        self.saved = (self.i_last, self.i_peak, self.v_last, self.v_peak);
        self.saved_fresh = self.fresh;
    }

    pub fn restore(&mut self) {
        (self.i_last, self.i_peak, self.v_last, self.v_peak) = self.saved;
        self.fresh = self.saved_fresh;
    }

    fn close(&mut self) -> SwitchAction {
        self.closed = true;
        self.fresh = true;
        self.pending_sign = None;
        self.pending_close_sign = None;
        self.i_last = 0.0;
        self.i_peak = 0.0;
        SwitchAction::Close
    }

    fn open(&mut self) -> SwitchAction {
        self.closed = false;
        self.fresh = true;
        self.pending_sign = None;
        self.v_peak = 0.0;
        SwitchAction::Open(self.i_last)
    }

    /// The zero-crossing function of a contact that waits for a current
    /// zero: the current `i`, counted in the direction it had when the
    /// opening was commanded. Infinity for a contact that is not waiting.
    pub fn event_function(&self, i: f64) -> [f64; 2] {
        match self.pending_sign {
            Some(sign) if self.closed => [sign * i, 0.0],
            _ => [f64::INFINITY, 0.0],
        }
    }

    /// Opens the contact at the current zero it waited for; the solver has
    /// brought the circuit there.
    pub fn open_at_zero(&mut self) -> SwitchAction {
        self.open()
    }

    /// The zero-crossing function of a contact that waits for a voltage
    /// zero to close: the voltage `v` across it, counted in the direction it
    /// had when the closing was commanded. Infinity for a contact that is not
    /// waiting.
    pub fn close_event_function(&self, v: f64) -> [f64; 2] {
        match self.pending_close_sign {
            Some(sign) if !self.closed => [sign * v, 0.0],
            _ => [f64::INFINITY, 0.0],
        }
    }

    /// Closes the contact at the voltage zero it waited for.
    pub fn close_at_zero(&mut self) -> SwitchAction {
        self.close()
    }
}

/// Switch commanded by times or by a control signal (`command`): ideal by
/// default (V(a) - V(b) = 0 when closed,
/// i = 0 when open), or with finite conductances `g_on = 1 / on_resistance_ohm`
/// and/or `g_off = 1 / off_resistance_ohm`.
///
/// When `g_on` is `None` (0 ohm closed), the switch keeps one branch-current
/// unknown `k`: closed stamps an ideal short, open stamps `x[k] = 0` plus
/// `g_off` (if given). When `g_on` is `Some`, no auxiliary unknown is needed
/// and the switch stamps a conductance in closed (and in open if `g_off` is
/// given).
///
/// With `command`, the signal is read at the start of every step (and at an
/// instant within a step at which its preview crosses 0.5) and the times
/// are not used. With `close_at_voltage_zero`, a closing waits for the zero
/// of V(a) - V(b), which is then its zero-crossing function after the one of
/// the current.
pub(crate) struct Switch {
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub k: usize,
    pub initially_closed: bool,
    pub close_time: Option<f64>,
    pub open_time: Option<f64>,
    pub open_at_current_zero: bool,
    /// Index of the control signal that commands the switch.
    pub command: Option<usize>,
    pub close_at_voltage_zero: bool,
    /// The state the signal last commanded (`initially_closed` before it is
    /// read).
    pub signal_closed: bool,
    /// Conductance when closed (`None` for 0 ohm ideal short).
    pub g_on: Option<f64>,
    /// Conductance when open (`None` for infinite-resistance ideal open).
    pub g_off: Option<f64>,
    pub breaker: Breaker,
}

impl Switch {
    fn commanded(&self, t: f64) -> bool {
        let mut events = [(self.close_time, true), (self.open_time, false)];
        events.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut state = self.initially_closed;
        for (time, closed) in events {
            if let Some(time) = time {
                if time <= t {
                    state = closed;
                }
            }
        }
        state
    }

    /// Moves the breaker towards the state `closed`.
    fn act(&mut self, closed: bool) -> Option<SwitchAction> {
        self.breaker.command_both(
            closed,
            self.open_at_current_zero,
            self.close_at_voltage_zero,
        )
    }

    #[inline]
    fn branch_current(&self, x: &[f64]) -> f64 {
        if self.breaker.closed {
            match self.g_on {
                Some(g) => g * (volt(x, self.a) - volt(x, self.b)),
                None => x[self.k],
            }
        } else {
            match self.g_off {
                Some(g) => g * (volt(x, self.a) - volt(x, self.b)),
                None => {
                    if self.g_on.is_none() {
                        x[self.k]
                    } else {
                        0.0
                    }
                }
            }
        }
    }
}

impl Element for Switch {
    fn name(&self) -> &str {
        &self.name
    }
    fn aux_count(&self) -> usize {
        usize::from(self.g_on.is_none())
    }
    fn set_aux(&mut self, index: usize) {
        self.k = index;
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        if let Some(g_on) = self.g_on {
            if self.breaker.closed {
                stamp_conductance(m, self.a, self.b, g_on);
            } else if let Some(g_off) = self.g_off {
                stamp_conductance(m, self.a, self.b, g_off);
            }
        } else {
            stamp_branch_current(m, self.a, self.b, self.k, self.breaker.closed);
            if !self.breaker.closed {
                m.add(self.k, self.k, 1.0);
                if let Some(g_off) = self.g_off {
                    stamp_conductance(m, self.a, self.b, g_off);
                }
            }
        }
    }
    fn conductance_range(&self) -> Option<super::Range> {
        // The entry of the current of an ideal short is 1.
        let (on, off) = (self.g_on.unwrap_or(1.0), self.g_off.unwrap_or(0.0));
        Some(super::Range {
            a: self.a,
            b: self.b,
            least: self.g_on.map_or(off, |g| g.min(off)),
            most: on.max(off),
        })
    }
    fn structure(&self, m: &mut dyn Stamp) {
        if self.g_on.is_some() {
            stamp_conductance(m, self.a, self.b, 1.0);
        } else {
            stamp_branch_current(m, self.a, self.b, self.k, true);
            m.add(self.k, self.k, 1.0);
            if self.g_off.is_some() {
                stamp_conductance(m, self.a, self.b, 1.0);
            }
        }
    }
    fn dc_branch(&self) -> Option<(Node, Node, DcBranch)> {
        (self.breaker.closed && self.g_on.is_none()).then_some((
            self.a,
            self.b,
            DcBranch::Voltage(0.0),
        ))
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        self.branch_current(x)
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        if stage.commit {
            self.breaker
                .commit(self.branch_current(x), !stage.is_initial());
            if self.close_at_voltage_zero {
                self.breaker
                    .commit_voltage(volt(x, self.a) - volt(x, self.b), !stage.is_initial());
            }
        }
    }
    fn save(&mut self) {
        self.breaker.save();
    }
    fn restore(&mut self) {
        self.breaker.restore();
    }
    fn started(&mut self) {
        self.breaker.started();
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        if self.breaker.closed {
            match self.g_on {
                Some(g) => Complex64::new(g, 0.0) * (phasor(x, self.a) - phasor(x, self.b)),
                None => x[self.k],
            }
        } else {
            match self.g_off {
                Some(g) => Complex64::new(g, 0.0) * (phasor(x, self.a) - phasor(x, self.b)),
                None => {
                    if self.g_on.is_none() {
                        x[self.k]
                    } else {
                        Complex64::ZERO
                    }
                }
            }
        }
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        // The current at t = 0 and its peak, for an opening at a current zero.
        let i = self.current_phasor(0, omega, x);
        self.breaker.i_last = instant(i);
        self.breaker.i_peak = std::f64::consts::SQRT_2 * i.norm();
        if self.close_at_voltage_zero {
            // The voltage at t = 0 and its peak, for a closing at its zero.
            let v = phasor(x, self.a) - phasor(x, self.b);
            self.breaker.v_last = instant(v);
            self.breaker.v_peak = if self.breaker.closed {
                0.0
            } else {
                std::f64::consts::SQRT_2 * v.norm()
            };
        }
    }
    fn pre_step(&mut self, t: f64, tol: f64, actions: &mut Vec<(String, SwitchAction)>) {
        let command = if self.command.is_some() {
            self.signal_closed
        } else {
            self.commanded(t + tol)
        };
        if let Some(a) = self.act(command) {
            actions.push((self.name.clone(), a));
        }
    }
    fn waiting_to_open(&self) -> bool {
        self.breaker.waiting_to_open()
    }
    fn waiting_for_a_zero(&self) -> bool {
        self.breaker.held || self.waiting_to_open() || self.breaker.pending_close_sign.is_some()
    }
    fn reads_signals(&self) -> bool {
        self.command.is_some()
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        if let Some(c) = self.command {
            out.push(c);
        }
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let Some(command) = self.command else {
            return SignalResponse::Unchanged;
        };
        self.signal_closed = signals[command] >= 0.5;
        match self.act(self.signal_closed) {
            Some(a) => SignalResponse::Switched(a),
            None => SignalResponse::Unchanged,
        }
    }
    fn would_switch(&self, signals: &[f64]) -> bool {
        self.command
            .is_some_and(|c| (signals[c] >= 0.5) != self.signal_closed)
    }
    fn preview_signals(&self, out: &mut Vec<usize>) -> bool {
        if let Some(c) = self.command {
            out.push(c);
        }
        true
    }
    fn action_times(&self) -> Vec<f64> {
        if self.command.is_some() {
            return Vec::new();
        }
        self.close_time.into_iter().chain(self.open_time).collect()
    }
    fn event_count(&self) -> usize {
        usize::from(self.open_at_current_zero) + usize::from(self.close_at_voltage_zero)
    }
    fn watching_events(&self) -> bool {
        (self.open_at_current_zero && self.breaker.closed && self.breaker.pending_sign.is_some())
            || (self.close_at_voltage_zero
                && !self.breaker.closed
                && self.breaker.pending_close_sign.is_some())
    }
    fn always_watching_events(&self) -> bool {
        false
    }
    fn event_functions(&self, x: &[f64], _tol: &Tolerance, g: &mut [[f64; 2]]) {
        let mut k = 0;
        if self.open_at_current_zero {
            g[0] = self.breaker.event_function(self.branch_current(x));
            k = 1;
        }
        if self.close_at_voltage_zero {
            g[k] = self
                .breaker
                .close_event_function(volt(x, self.a) - volt(x, self.b));
        }
    }
    fn take_event(&mut self, k: usize, actions: &mut Vec<(String, SwitchAction)>) {
        let action = if self.open_at_current_zero && k == 0 {
            self.breaker.open_at_zero()
        } else {
            self.breaker.close_at_zero()
        };
        actions.push((self.name.clone(), action));
    }
}

/// A fault on a bus: each faulted phase is a contact in series with
/// `r_f` from its node to the fault point; the fault point is gnd (`point`
/// is `None`), or an inner node connected to gnd through `g_ground`, or a
/// floating star point (no ground). Unknowns: one current per phase.
///
/// Closed phase: V(p) - V(F) - r_f i = 0. Open phase: i = 0. While every
/// phase of an ungrounded fault is open, the fault point is held at 0 V, as
/// nothing else determines its voltage.
pub(crate) struct Fault {
    pub name: String,
    /// Event name ("F1.a") and node of each faulted phase.
    pub phases: Vec<(String, Node)>,
    pub point: Node,
    pub r_f: f64,
    /// Conductance from the fault point to gnd (ground through a resistance).
    pub g_ground: Option<f64>,
    pub grounded: bool,
    pub k: usize,
    pub start: f64,
    pub clear: Option<f64>,
    pub clear_at_current_zero: bool,
    pub breakers: Vec<Breaker>,
}

impl Fault {
    fn commanded(&self, t: f64) -> bool {
        t >= self.start && self.clear.is_none_or(|c| t < c)
    }
}

impl Element for Fault {
    fn name(&self) -> &str {
        &self.name
    }
    fn aux_count(&self) -> usize {
        self.phases.len()
    }
    fn set_aux(&mut self, index: usize) {
        self.k = index;
    }
    fn aux_label(&self, k: usize) -> String {
        format!("I({})", self.phases[k].0)
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        for (i, ((_, p), b)) in self.phases.iter().zip(&self.breakers).enumerate() {
            let k = self.k + i;
            stamp_branch_current(m, *p, self.point, k, b.closed);
            if !b.closed {
                m.add(k, k, 1.0);
            } else if self.r_f > 0.0 {
                m.add(k, k, -self.r_f);
            }
        }
        if let Some(g) = self.g_ground {
            add(m, self.point, self.point, g);
        }
        if !self.grounded && self.breakers.iter().all(|b| !b.closed) {
            add(m, self.point, self.point, 1.0);
        }
    }
    fn structure(&self, m: &mut dyn Stamp) {
        for (i, (_, p)) in self.phases.iter().enumerate() {
            let k = self.k + i;
            stamp_branch_current(m, *p, self.point, k, true);
            m.add(k, k, 1.0);
        }
        add(m, self.point, self.point, 1.0);
    }
    fn current(&self, k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        x[self.k + k]
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        if stage.commit {
            let record_peak = !stage.is_initial();
            for (i, b) in self.breakers.iter_mut().enumerate() {
                b.commit(x[self.k + i], record_peak);
            }
        }
    }
    fn save(&mut self) {
        self.breakers.iter_mut().for_each(Breaker::save);
    }
    fn restore(&mut self) {
        self.breakers.iter_mut().for_each(Breaker::restore);
    }
    fn started(&mut self) {
        self.breakers.iter_mut().for_each(Breaker::started);
    }
    fn current_phasor(&self, k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        x[self.k + k]
    }
    fn pre_step(&mut self, t: f64, tol: f64, actions: &mut Vec<(String, SwitchAction)>) {
        let command = self.commanded(t + tol);
        for ((name, _), b) in self.phases.iter().zip(self.breakers.iter_mut()) {
            if let Some(a) = b.command(command, self.clear_at_current_zero) {
                actions.push((name.clone(), a));
            }
        }
    }
    fn waiting_to_open(&self) -> bool {
        self.breakers.iter().any(Breaker::waiting_to_open)
    }
    fn action_times(&self) -> Vec<f64> {
        std::iter::once(self.start).chain(self.clear).collect()
    }
    fn event_count(&self) -> usize {
        if self.clear_at_current_zero && self.clear.is_some() {
            self.breakers.len()
        } else {
            0
        }
    }
    fn watching_events(&self) -> bool {
        self.clear_at_current_zero
            && self.clear.is_some()
            && self
                .breakers
                .iter()
                .any(|b| b.closed && b.pending_sign.is_some())
    }
    fn always_watching_events(&self) -> bool {
        false
    }
    fn event_functions(&self, x: &[f64], _tol: &Tolerance, g: &mut [[f64; 2]]) {
        for (i, (b, g)) in self.breakers.iter().zip(g.iter_mut()).enumerate() {
            *g = b.event_function(x[self.k + i]);
        }
    }
    fn take_event(&mut self, k: usize, actions: &mut Vec<(String, SwitchAction)>) {
        actions.push((self.phases[k].0.clone(), self.breakers[k].open_at_zero()));
    }
}

/// Resistor with two values: a diode (state follows from the solution), a
/// switch driven by a gate signal, or a thyristor (a diode that may only
/// turn on while its gate signal fires it).
pub(crate) struct TwoState {
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub g_on: f64,
    pub g_off: f64,
    pub on: bool,
    /// Index of the gate signal; `None` for a diode.
    pub gate: Option<usize>,
    /// A thyristor: the gate only allows the turn-on (`fired`); otherwise
    /// the state follows from the solution as that of a diode.
    pub latching: bool,
    /// For a thyristor: the gate signal last read was >= 0.5.
    pub fired: bool,
    /// Current at the end of the last completed step.
    pub i_last: f64,
    /// Stored by `save`.
    pub saved: SavedTwoState,
    /// What the element blocked and carried, kept when the model leaves a
    /// resistance to its default.
    pub stress: Option<DefaultStress>,
    /// For a thyristor with a turn-off time.
    pub recovery: Option<Recovery>,
    /// The grid points at which the rounding part of the voltage threshold
    /// held the element blocking (W274).
    pub hold: super::RoundingWatch,
    /// For a thyristor: the short reversals of its current that put it out (W278).
    pub short_reversals: ShortReversals,
    /// For a thyristor: the time from the end of its current until its forward voltage
    /// is back (W278).
    pub reversal: Reversal,
}

/// What a thyristor knows of the reverse voltage after the end of its current
/// (`Element::reversal_over`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum Reversal {
    /// It blocks, and there is nothing to measure.
    #[default]
    Over,
    /// It conducted at the end of the last part.
    Conducts,
    /// It blocks since `out_s`, and no forward voltage was found yet.
    Blocks {
        out_s: f64,
        /// The end of the first part since then.
        first_s: f64,
        /// The voltage at the end of the last part.
        last_v: f64,
        /// The voltage was in reverse at the end of a part.
        reversed: bool,
    },
}

/// How often a reversal of its current that lasted for less than
/// `SHORT_REVERSAL_S` put a thyristor out, and when first (W278).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ShortReversals {
    pub count: u32,
    pub first_s: f64,
    /// The last one, which `Element::closed_again` can take back.
    last_s: f64,
}

/// What a stage that commits changes in a `TwoState` (`advance`), stored by
/// `save`: a part that is solved and discarded must leave none of it (#316).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SavedTwoState {
    i_last: f64,
    /// `Recovery::committed_on`.
    committed_on: bool,
    /// `DefaultStress::blocked_v` and `DefaultStress::carried_a`.
    stress: (f64, f64),
}

/// The turn-off time t_q of a thyristor: within t_q after it stopped
/// conducting, a forward voltage turns it on again whatever its gate (a
/// commutation failure). This is the textbook meaning of the turn-off time
/// (Mohan, Undeland and Robbins, "Power Electronics: Converters,
/// Applications, and Design", 3rd ed., Wiley 2003, ch. 23 "Thyristors";
/// Rashid, "Power Electronics: Circuits, Devices, and Applications", 4th
/// ed., Pearson 2014, ch. 9 "Thyristors"): the device regains its
/// forward blocking only t_q after its current has fallen to zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Recovery {
    /// t_q in seconds, > 0.
    pub turn_off_time: f64,
    /// The time the solver told last (`set_time`).
    pub now: f64,
    /// The instant at which the thyristor last stopped conducting after
    /// it had conducted at the end of a committed stage.
    pub off_at: f64,
    /// Conducting at the end of the last committed stage.
    pub committed_on: bool,
}

impl Recovery {
    pub fn new(turn_off_time: f64) -> Recovery {
        Recovery {
            turn_off_time,
            now: 0.0,
            off_at: f64::NEG_INFINITY,
            committed_on: false,
        }
    }

    /// Within t_q after the last turn-off.
    #[inline]
    fn recovering(&self) -> bool {
        self.now - self.off_at < self.turn_off_time
    }
}

/// The largest voltage blocked and the largest current carried by a diode or
/// controlled switch whose resistances are (in part) the defaults, at the
/// ends of the steps of the run so far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DefaultStress {
    /// The model does not give on_resistance_ohm.
    pub default_on: bool,
    /// The model does not give off_resistance_ohm.
    pub default_off: bool,
    pub on_resistance_ohm: f64,
    pub off_resistance_ohm: f64,
    /// Largest |voltage| while blocking, in volt.
    pub blocked_v: f64,
    /// Largest |current| while conducting, in ampere.
    pub carried_a: f64,
}

impl DefaultStress {
    /// `None` when the model gives both resistances.
    pub(crate) fn of(
        on: openkeito_model::TwoStateResistance,
        off: openkeito_model::TwoStateResistance,
    ) -> Option<DefaultStress> {
        (on.is_default() || off.is_default()).then(|| DefaultStress {
            default_on: on.is_default(),
            default_off: off.is_default(),
            on_resistance_ohm: on.ohm(),
            off_resistance_ohm: off.ohm(),
            blocked_v: 0.0,
            carried_a: 0.0,
        })
    }
}

impl TwoState {
    /// A thyristor within its turn-off time: a forward voltage turns it on
    /// whatever its gate.
    #[inline]
    fn recovering(&self) -> bool {
        self.recovery.is_some_and(|r| r.recovering())
    }

    fn g(&self) -> f64 {
        if self.on {
            self.g_on
        } else {
            self.g_off
        }
    }
}

impl Element for TwoState {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        stamp_conductance(m, self.a, self.b, self.g());
    }
    fn conductance_range(&self) -> Option<super::Range> {
        Some(super::Range {
            a: self.a,
            b: self.b,
            least: self.g_on.min(self.g_off),
            most: self.g_on.max(self.g_off),
        })
    }
    fn current(&self, _k: usize, _t: f64, _stage: &Stage, x: &[f64]) -> f64 {
        self.conduction_current(x)
    }
    fn conduction_current(&self, x: &[f64]) -> f64 {
        self.g() * (volt(x, self.a) - volt(x, self.b))
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        if stage.commit {
            self.i_last = self.conduction_current(x);
            if let Some(r) = self.recovery.as_mut() {
                r.committed_on = self.on;
            }
            if !stage.is_initial() {
                if let Some(s) = self.stress.as_mut() {
                    if self.on {
                        s.carried_a = s.carried_a.max(self.i_last.abs());
                    } else {
                        s.blocked_v = s.blocked_v.max((self.i_last / self.g_off).abs());
                    }
                }
            }
        }
    }
    fn last_current(&self) -> f64 {
        self.i_last
    }
    fn default_stress(&self) -> Option<DefaultStress> {
        self.stress
    }
    fn save(&mut self) {
        self.saved = SavedTwoState {
            i_last: self.i_last,
            committed_on: self.recovery.is_some_and(|r| r.committed_on),
            stress: self
                .stress
                .map_or((0.0, 0.0), |s| (s.blocked_v, s.carried_a)),
        };
    }
    fn restore(&mut self) {
        self.i_last = self.saved.i_last;
        if let Some(r) = self.recovery.as_mut() {
            r.committed_on = self.saved.committed_on;
        }
        if let Some(s) = self.stress.as_mut() {
            (s.blocked_v, s.carried_a) = self.saved.stress;
        }
    }
    fn current_phasor(&self, _k: usize, _omega: f64, x: &[Complex64]) -> Complex64 {
        self.g() * (phasor(x, self.a) - phasor(x, self.b))
    }
    fn reads_signals(&self) -> bool {
        self.gate.is_some()
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        if let Some(g) = self.gate {
            out.push(g);
        }
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let Some(gate) = self.gate else {
            return SignalResponse::Unchanged;
        };
        let on = signals[gate] >= 0.5;
        if self.latching {
            // A thyristor fired while it blocks a forward voltage turns on
            // now: the diode logic (`settle`, `inconsistent`) turns it on
            // and records the event. Fired while reverse-biased, it turns on
            // when its voltage becomes positive while the gate still fires
            // it. A change of the gate alone is a changed value: at t = 0,
            // where the voltage before the gate is not known, the states are
            // then settled again.
            let changed = on != self.fired;
            self.fired = on;
            if on && !self.on && self.i_last > 0.0 {
                return SignalResponse::Fired;
            }
            return if changed {
                SignalResponse::ValueChanged
            } else {
                SignalResponse::Unchanged
            };
        }
        if on == self.on {
            return SignalResponse::Unchanged;
        }
        self.on = on;
        SignalResponse::Switched(if on {
            SwitchAction::Close
        } else {
            SwitchAction::Open(self.i_last)
        })
    }
    fn inconsistent(&self, x: &[f64], tol: &Tolerance) -> bool {
        if self.gate.is_some() && !self.latching {
            return false;
        }
        let (va, vb) = (volt(x, self.a), volt(x, self.b));
        let v = va - vb;
        if self.on {
            self.g_on * v < -tol.current
        } else {
            // A thyristor that its gate does not fire keeps blocking, unless
            // it is within its turn-off time.
            (!self.latching || self.fired || self.recovering()) && v > tol.voltage_between(va, vb)
        }
    }
    fn may_fire(&self) -> bool {
        self.latching && !self.on && (self.fired || self.recovering())
    }
    fn may_go_out(&self) -> bool {
        self.latching && self.on && !self.fired
    }
    fn turn_off_time(&self) -> f64 {
        self.recovery.map_or(0.0, |r| r.turn_off_time)
    }
    fn stopped_at(&mut self, t: f64) {
        if let Some(r) = self.recovery.as_mut().filter(|r| r.off_at == r.now) {
            r.off_at = t;
        }
    }
    fn note_short_reversal(&mut self, t: f64) {
        let s = &mut self.short_reversals;
        if s.count == 0 {
            s.first_s = t;
        }
        s.last_s = t;
        s.count = s.count.saturating_add(1);
        // Counted once, whether a trial step or the voltage told of it.
        self.reversal = Reversal::Over;
    }
    fn closed_again(&mut self, t: f64) {
        let s = &mut self.short_reversals;
        if s.count > 0 && s.last_s == t {
            s.last_s = f64::NEG_INFINITY;
            s.count -= 1;
            self.reversal = Reversal::Conducts;
        }
    }
    fn measures_reversals(&self) -> bool {
        self.latching && self.turn_off_time() < SHORT_REVERSAL_S
    }
    fn reversal_over(&mut self, ta: f64, te: f64, x: &[f64], forward_v: f64) -> Option<(f64, f64)> {
        if self.on {
            self.reversal = Reversal::Conducts;
            return None;
        }
        let (out_s, first_s, last_v, was_reversed) = match self.reversal {
            Reversal::Over => return None,
            Reversal::Conducts => (ta, te, 0.0, false),
            Reversal::Blocks {
                out_s,
                first_s,
                last_v,
                reversed,
            } => (out_s, first_s, last_v, reversed),
        };
        self.reversal = Reversal::Over;
        // A gate signal fires it: it need not block a forward voltage.
        if self.fired {
            return None;
        }
        // A capacitor can end the current some time after the instant (`stopped_at`).
        let zero = self.recovery.map_or(out_s, |r| r.off_at.max(out_s));
        let v = volt(x, self.a) - volt(x, self.b);
        let forward = v > forward_v;
        if forward && was_reversed {
            // On the line between the ends of the part.
            let back = ta + (te - ta) * (last_v / (last_v - v)).max(0.0);
            return Some((out_s, back - zero));
        }
        if te - zero >= SHORT_REVERSAL_S {
            // Forward at the end of every part: the reversal lay within the first. The
            // voltage has to stay for as long as a short reversal lasts, because rounding
            // gives it its sign in the parts of some nanoseconds after the zero.
            return forward.then_some((out_s, first_s - zero));
        }
        self.reversal = Reversal::Blocks {
            out_s,
            first_s,
            last_v: v,
            reversed: was_reversed || v < 0.0,
        };
        None
    }
    fn awaits_reversal(&self) -> bool {
        match self.reversal {
            Reversal::Over => self.on,
            Reversal::Conducts => !self.on,
            Reversal::Blocks { .. } => true,
        }
    }
    fn short_reversals(&self) -> ShortReversals {
        self.short_reversals
    }
    fn gap_voltage(&self, x: &[f64]) -> f64 {
        volt(x, self.a) - volt(x, self.b)
    }
    fn terminals(&self) -> Option<(Node, Node)> {
        Some((self.a, self.b))
    }
    fn note_rounding_hold(&mut self, t: f64, x: &[f64], tol: &Tolerance) {
        if self.gate.is_some() && !self.latching {
            return;
        }
        let allowed = !self.on && (!self.latching || self.fired || self.recovering());
        self.hold
            .note(t, allowed, volt(x, self.a), volt(x, self.b), tol);
    }
    fn rounding_hold(&self) -> Option<super::RoundingHold> {
        self.hold.hold()
    }
    fn update_dc(&mut self, x: &[f64], tol: &Tolerance) -> OperatingPoint {
        // Validation lets only diodes into the dc part.
        if self.inconsistent(x, tol) {
            self.on = !self.on;
            OperatingPoint::MatrixChanged
        } else {
            OperatingPoint::Consistent
        }
    }
    fn restart_dc(&mut self) {
        self.on = true;
    }
    fn dc_state(&self) -> DcState {
        DcState::Diode(self.on)
    }
    fn set_dc_state(&mut self, state: &DcState) {
        if let DcState::Diode(on) = *state {
            self.on = on;
        }
    }
    fn sine_switches(&self, ac: &[Complex64], x: &[f64], tol: &Tolerance) -> bool {
        let sine = std::f64::consts::SQRT_2 * (phasor(ac, self.a) - phasor(ac, self.b)).norm();
        let (va, vb) = (volt(x, self.a), volt(x, self.b));
        let dc = va - vb;
        let threshold = tol.voltage_between(va, vb);
        sine > threshold && (self.on || dc + sine > threshold)
    }
    fn init_from_dc(&mut self, x: &[f64]) {
        self.i_last = self.conduction_current(x);
    }
    fn flip(&mut self) {
        if self.on {
            if let Some(r) = self.recovery.as_mut() {
                if r.committed_on {
                    r.off_at = r.now;
                }
            }
        }
        self.on = !self.on;
    }
    fn needs_time(&self) -> bool {
        self.recovery.is_some()
    }
    fn set_time(&mut self, t: f64) {
        if let Some(r) = self.recovery.as_mut() {
            r.now = t;
        }
    }
    fn would_switch(&self, signals: &[f64]) -> bool {
        self.gate.is_some_and(|gate| {
            let on = signals[gate] >= 0.5;
            if self.latching {
                // The instants at which the gate starts or stops firing,
                // also while the thyristor conducts: one that turns off
                // later in the same step must find `fired` up to date.
                on != self.fired
            } else {
                on != self.on
            }
        })
    }
    fn preview_signals(&self, out: &mut Vec<usize>) -> bool {
        if let Some(g) = self.gate {
            out.push(g);
        }
        true
    }
    fn event_count(&self) -> usize {
        usize::from(self.gate.is_none() || self.latching)
    }
    fn event_functions(&self, x: &[f64], tol: &Tolerance, g: &mut [[f64; 2]]) {
        // As `inconsistent`: the current while conducting, the reverse
        // voltage while blocking (never crossed by a thyristor that its gate
        // does not fire).
        let (va, vb) = (volt(x, self.a), volt(x, self.b));
        let v = va - vb;
        g[0] = if self.on {
            [self.g_on * v, tol.current]
        } else if self.latching && !self.fired && !self.recovering() {
            [f64::INFINITY, 0.0]
        } else {
            [-v, tol.voltage_between(va, vb)]
        };
    }
    fn take_event(&mut self, _k: usize, _actions: &mut Vec<(String, SwitchAction)>) {
        // A forward voltage found within the turn-off time of a thyristor
        // that its gate does not fire, at an instant after that time: it
        // keeps blocking.
        if !self.on && self.latching && !self.fired && !self.recovering() {
            return;
        }
        self.flip();
    }
    fn conducting(&self) -> Option<bool> {
        Some(self.on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thyristor from node 0 (anode) to gnd with a turn-off time of 1 ms,
    /// not fired by its gate.
    fn thyristor() -> TwoState {
        TwoState {
            name: "T1".to_string(),
            a: Some(0),
            b: None,
            g_on: 1e3,
            g_off: 1e-6,
            on: false,
            gate: Some(0),
            latching: true,
            fired: false,
            i_last: 0.0,
            saved: SavedTwoState::default(),
            stress: None,
            recovery: Some(Recovery::new(1e-3)),
            hold: Default::default(),
            short_reversals: Default::default(),
            reversal: Default::default(),
        }
    }

    const TOL: Tolerance = Tolerance {
        voltage: 1e-9,
        current: 1e-9,
        rounding: 0.0,
    };

    /// A committed step at which the thyristor has the voltage `v`.
    fn commit(t: &mut TwoState, v: f64) {
        let stage = Stage {
            alpha: 1.0,
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        t.advance(&stage, &[v]);
    }

    #[test]
    fn the_turn_off_time_counts_from_a_turn_off_after_a_committed_conduction() {
        let mut t = thyristor();
        // Turned on and off again within one settling at 1 ms, never
        // committed as conducting: no turn-off time follows.
        t.set_time(1e-3);
        t.flip();
        t.flip();
        assert!(!t.recovering());
        assert!(!t.inconsistent(&[1.0], &TOL));
        // Conducting at the end of a step, then off at 2 ms: a forward
        // voltage turns it on again up to 3 ms (not at 3 ms).
        t.flip();
        commit(&mut t, 1.0);
        t.set_time(2e-3);
        t.flip();
        for (now, again) in [(2.5e-3, true), (3e-3 - 1e-12, true), (3e-3, false)] {
            t.set_time(now);
            assert_eq!(t.inconsistent(&[1.0], &TOL), again, "{now}");
            let mut g = [[0.0; 2]];
            t.event_functions(&[1.0], &TOL, &mut g);
            assert_eq!(g[0][0] == f64::INFINITY, !again, "{now}");
        }
        // A reverse voltage is not a reason to conduct.
        t.set_time(2.5e-3);
        assert!(!t.inconsistent(&[-1.0], &TOL));
        // A crossing taken after the time is over leaves it blocking.
        t.set_time(3.5e-3);
        t.take_event(0, &mut Vec::new());
        assert!(!t.on);
    }

    /// What `reversal_over` says after parts that end at the times and with the voltages
    /// `ends`, from t = 0 on. The thyristor conducts in the first one.
    fn reversals(t: &mut TwoState, ends: &[(f64, f64)]) -> Vec<(f64, f64)> {
        let mut found = Vec::new();
        let mut ta = 0.0;
        t.on = true;
        for (k, &(te, v)) in ends.iter().enumerate() {
            if k == 1 {
                t.flip();
            }
            found.extend(t.reversal_over(ta, te, &[v], 1e-6));
            ta = te;
        }
        found
    }

    #[test]
    fn the_length_of_a_reversal_ends_where_the_voltage_is_forward() {
        let ideal = || TwoState {
            recovery: None,
            ..thyristor()
        };
        let us = |ends: &[(f64, f64)]| {
            let ends: Vec<(f64, f64)> = ends.iter().map(|&(t, v)| (t * 1e-6, v)).collect();
            let found = reversals(&mut ideal(), &ends);
            assert!(found.len() < 2, "{found:?}");
            found.first().map(|(out, length)| (out * 1e6, length * 1e6))
        };
        let near = |found: Option<(f64, f64)>, length: f64| {
            let (out, found) = found.expect("a reversal");
            assert!(
                (out - 1.0).abs() < 1e-9 && (found - length).abs() < 1e-9,
                "{found}"
            );
        };
        // Out at 1 us. On the line from -10 V at 3 us to 30 V at 5 us.
        near(
            us(&[(1.0, 1.0), (2.0, -5.0), (3.0, -10.0), (5.0, 30.0)]),
            2.5,
        );
        // Forward from the first end on, for 5 us: no longer than the first part.
        near(
            us(&[(1.0, 1.0), (2.0, 5.0), (5.0, 9.0), (6.0, 9.0), (7.0, 9.0)]),
            1.0,
        );
        assert_eq!(us(&[(1.0, 1.0), (2.0, 5.0), (5.0, 9.0)]), None);
        // Not so where that is the sign of the rounding.
        near(
            us(&[(1.0, 1.0), (1.001, 5.0), (2.0, -5.0), (4.0, 5.0)]),
            2.0,
        );
        // In reverse for 5 us: nothing to tell, whatever comes later.
        assert_eq!(
            us(&[(1.0, 1.0), (2.0, -5.0), (6.0, -5.0), (6.1, 5.0)]),
            None
        );
        // A voltage of rounding is no forward voltage.
        assert_eq!(
            us(&[(1.0, 1.0), (2.0, -1e-9), (3.0, 1e-9), (7.0, 1e-9)]),
            None
        );
    }

    /// The turn-off time counts from the zero that `stopped_at` gave, and so does the reversal.
    #[test]
    fn a_reversal_begins_where_the_current_ends() {
        let mut t = thyristor();
        t.recovery = Some(Recovery::new(1e-6));
        assert!(t.measures_reversals() && !thyristor().measures_reversals());
        t.recovery.as_mut().unwrap().off_at = 1.5e-6;
        let found = reversals(&mut t, &[(1e-6, 1.0), (2e-6, -5.0), (4e-6, 5.0)]);
        assert!(found.len() == 1 && found[0].0 == 1e-6, "{found:?}");
        assert!((found[0].1 - 1.5e-6).abs() < 1e-15, "{found:?}");
    }

    /// A gate signal that is back while the voltage is in reverse ends the watch, also when it is over
    /// before the forward voltage comes.
    #[test]
    fn a_thyristor_that_its_gate_fires_need_not_block() {
        for fired in [false, true] {
            let mut t = thyristor();
            t.recovery = None;
            t.on = true;
            let mut found = vec![t.reversal_over(0.0, 1e-6, &[1.0], 1e-6)];
            t.flip();
            for (k, v) in [(1, -5.0), (2, -5.0), (3, 5.0)] {
                t.fired = fired && k == 2;
                let ta = f64::from(k) * 1e-6;
                found.push(t.reversal_over(ta, ta + 1e-6, &[v], 1e-6));
            }
            assert_eq!(found.iter().flatten().count(), usize::from(!fired));
        }
    }

    /// A thyristor that awaits no reversal has nothing to do when it is told of a part, whatever
    /// its voltage and its gate, so that it need not be told (`Simulator::watch_reversals`).
    #[test]
    fn a_thyristor_that_awaits_no_reversal_need_not_be_told() {
        let blocks = |reversed| Reversal::Blocks {
            out_s: 1e-6,
            first_s: 2e-6,
            last_v: -5.0,
            reversed,
        };
        let mut awaited = Vec::new();
        for reversal in [
            Reversal::Over,
            Reversal::Conducts,
            blocks(false),
            blocks(true),
        ] {
            for on in [false, true] {
                let mut t = thyristor();
                (t.on, t.reversal) = (on, reversal);
                awaited.push(t.awaits_reversal());
                if t.awaits_reversal() {
                    continue;
                }
                for (fired, v) in [(false, -5.0), (false, 5.0), (true, -5.0), (true, 5.0)] {
                    t.fired = fired;
                    assert_eq!(t.reversal_over(2e-6, 3e-6, &[v], 1e-6), None);
                    assert_eq!(t.reversal, reversal);
                }
            }
        }
        let (idle, due) = (false, true);
        assert_eq!(awaited, [idle, due, due, idle, due, due, due, due]);
    }

    /// What a trial step counted is not measured again, unless it is taken back.
    #[test]
    fn a_reversal_that_a_trial_step_counted_is_over() {
        for again in [false, true] {
            let mut t = thyristor();
            t.recovery = None;
            t.on = true;
            assert_eq!(t.reversal_over(0.0, 1e-6, &[1.0], 1e-6), None);
            t.flip();
            t.note_short_reversal(1e-6);
            if again {
                t.closed_again(1e-6);
            }
            assert_eq!(t.reversal_over(1e-6, 2e-6, &[-5.0], 1e-6), None);
            let found = t.reversal_over(2e-6, 3e-6, &[5.0], 1e-6);
            assert_eq!(found.is_some(), again);
        }
    }

    #[test]
    fn the_range_of_a_switch_holds_open_and_closed() {
        // The entry of an ideal short is 1; an ideal open joins nothing.
        for (g_on, g_off, least, most) in [
            (Some(1e3), Some(1e-6), 1e-6, 1e3),
            (Some(1e3), None, 0.0, 1e3),
            (None, Some(1e-6), 1e-6, 1.0),
            (None, None, 0.0, 1.0),
            (Some(1e-9), Some(1e-6), 1e-9, 1e-6),
        ] {
            let switch = Switch {
                name: "S".to_string(),
                a: Some(0),
                b: None,
                k: 1,
                initially_closed: false,
                close_time: None,
                open_time: None,
                open_at_current_zero: false,
                command: None,
                close_at_voltage_zero: false,
                signal_closed: false,
                g_on,
                g_off,
                breaker: Breaker::new(false),
            };
            let r = switch.conductance_range().unwrap();
            assert_eq!((r.a, r.b), (Some(0), None));
            assert_eq!((r.least, r.most), (least, most), "{g_on:?} {g_off:?}");
        }
        let r = thyristor().conductance_range().unwrap();
        assert_eq!((r.least, r.most), (1e-6, 1e3));
    }

    #[test]
    fn switch_watching_events_transitions_with_zero_crossing_commands() {
        let mut sw = Switch {
            name: "SW1".to_string(),
            a: Some(0),
            b: Some(1),
            k: 2,
            initially_closed: false,
            close_time: Some(0.005),
            open_time: Some(0.020),
            open_at_current_zero: true,
            command: None,
            close_at_voltage_zero: true,
            signal_closed: false,
            g_on: None,
            g_off: None,
            breaker: Breaker::new(false),
        };
        assert_eq!(sw.event_count(), 2);
        assert!(!sw.always_watching_events());
        assert!(!sw.watching_events());

        let mut g = [[0.0; 2]; 2];
        let x_open = [100.0, 0.0, 0.0];
        sw.event_functions(&x_open, &TOL, &mut g);
        assert!(g.iter().all(|v| v[0] == f64::INFINITY));

        // Commit a non-zero voltage while open, then command closing at t = 5 ms.
        let stage = Stage {
            alpha: 1.0,
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        sw.advance(&stage, &x_open);
        let mut actions = Vec::new();
        sw.pre_step(0.004, 1e-9, &mut actions);
        assert!(actions.is_empty());
        assert!(!sw.watching_events());

        sw.pre_step(0.005, 1e-9, &mut actions);
        assert!(actions.is_empty());
        assert!(sw.watching_events());
        sw.event_functions(&x_open, &TOL, &mut g);
        assert_eq!(g[0][0], f64::INFINITY);
        assert!(g[1][0].is_finite() && g[1][0] > 0.0);

        // Voltage zero closes the switch and stops watching.
        sw.take_event(1, &mut actions);
        assert_eq!(actions.len(), 1);
        assert!(sw.breaker.closed);
        assert!(!sw.watching_events());

        // Commit a non-zero current while closed, then command opening at t = 20 ms.
        let x_closed = [0.0, 0.0, 15.0];
        sw.advance(&stage, &x_closed);
        actions.clear();
        sw.pre_step(0.019, 1e-9, &mut actions);
        assert!(!sw.watching_events());

        sw.pre_step(0.020, 1e-9, &mut actions);
        assert!(actions.is_empty());
        assert!(sw.watching_events());
        sw.event_functions(&x_closed, &TOL, &mut g);
        assert!(g[0][0].is_finite() && g[0][0] > 0.0);
        assert_eq!(g[1][0], f64::INFINITY);

        // Current zero opens the switch and stops watching.
        sw.take_event(0, &mut actions);
        assert_eq!(actions.len(), 1);
        assert!(!sw.breaker.closed);
        assert!(!sw.watching_events());
        sw.event_functions(&x_open, &TOL, &mut g);
        assert!(g.iter().all(|v| v[0] == f64::INFINITY));
    }

    #[test]
    fn fault_watching_events_transitions_until_last_phase_clears() {
        let mut fault = Fault {
            name: "F1".to_string(),
            phases: vec![("F1.a".to_string(), Some(0)), ("F1.b".to_string(), Some(1))],
            point: None,
            r_f: 0.01,
            g_ground: None,
            grounded: true,
            k: 2,
            start: 0.010,
            clear: Some(0.020),
            clear_at_current_zero: true,
            breakers: vec![Breaker::new(false), Breaker::new(false)],
        };
        assert_eq!(fault.event_count(), 2);
        assert!(!fault.always_watching_events());
        assert!(!fault.watching_events());

        let mut actions = Vec::new();
        // Fault starts at t = 10 ms: closed, not yet commanded to clear.
        fault.pre_step(0.010, 1e-9, &mut actions);
        assert_eq!(actions.len(), 2);
        assert!(!fault.watching_events());

        let stage = Stage {
            alpha: 1.0,
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        let x = [0.0, 0.0, 50.0, -40.0];
        fault.advance(&stage, &x);

        // Clear commanded at t = 20 ms: both phases wait for current zero.
        actions.clear();
        fault.pre_step(0.020, 1e-9, &mut actions);
        assert!(actions.is_empty());
        assert!(fault.watching_events());

        // Clearing phase a leaves phase b watching.
        fault.take_event(0, &mut actions);
        assert_eq!(actions.len(), 1);
        assert!(fault.watching_events());

        // Clearing phase b ends watching.
        fault.take_event(1, &mut actions);
        assert_eq!(actions.len(), 2);
        assert!(!fault.watching_events());
        let mut g = [[0.0; 2]; 2];
        fault.event_functions(&x, &TOL, &mut g);
        assert!(g.iter().all(|v| v[0] == f64::INFINITY));
    }

    #[test]
    fn two_state_always_watching_matches_event_count() {
        let th = thyristor();
        assert_eq!(th.event_count(), 1);
        assert!(th.always_watching_events());
        assert!(th.watching_events());

        let diode = TwoState {
            gate: None,
            latching: false,
            recovery: None,
            ..thyristor()
        };
        assert_eq!(diode.event_count(), 1);
        assert!(diode.always_watching_events());
        assert!(diode.watching_events());

        let controlled = TwoState {
            gate: Some(0),
            latching: false,
            recovery: None,
            ..thyristor()
        };
        assert_eq!(controlled.event_count(), 0);
        assert!(!controlled.always_watching_events());
        assert!(!controlled.watching_events());
    }

    /// A contact closed from the start of the run, with the current and the
    /// peak that the state at t = 0 gives it.
    fn closed(i: f64, peak: f64) -> Breaker {
        let mut b = Breaker::new(true);
        (b.i_last, b.i_peak) = (i, peak);
        b.started();
        b
    }

    #[test]
    fn a_fresh_contact_holds_a_command_that_waits_for_a_zero() {
        // From rest: no current is known until a part of a step has ended.
        let mut b = closed(0.0, 0.0);
        assert_eq!(b.command(false, true), None);
        assert!(b.held && b.waiting_to_open() && b.pending_sign.is_none());
        // A part that is discarded leaves the contact fresh.
        b.save();
        b.commit(3.0, true);
        b.restore();
        assert_eq!(b.command(false, true), None);
        assert!(b.held && b.pending_sign.is_none());
        b.commit(3.0, true);
        assert_eq!(b.command(false, true), None);
        assert!(!b.held && b.pending_sign == Some(1.0));
        b.commit(-1.0, true);
        assert_eq!(b.command(false, true), Some(SwitchAction::Open(-1.0)));
        // Without a zero to wait for it opens at once.
        assert!(closed(0.0, 0.0).command(false, false).is_some());
    }

    #[test]
    fn a_steady_state_gives_a_fresh_contact_the_sign_of_its_current() {
        // The zero within the first step is then not missed.
        let mut b = closed(0.1, 5.0);
        assert_eq!(b.command(false, true), None);
        assert!(!b.held && b.pending_sign == Some(1.0));
        // A command that already waits is judged as before.
        b.i_last = -0.1;
        assert!(b.command(false, true).is_some());
        // At a zero of the steady state the sign is not known.
        let mut b = closed(1e-12, 5.0);
        assert_eq!(b.command(false, true), None);
        assert!(b.held);
    }
}
