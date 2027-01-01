//! The load whose powers depend on its voltage.
//!
//! Each phase k is a conductance g in parallel with an inductance (b > 0) or
//! a capacitance (b < 0), with v_k = V(bus.k) - V(neutral):
//!
//! ```text
//! i_k = g v_k + w0 max(b, 0) flux_k + (max(-b, 0) / w0) d(v_k)/dt
//! d(flux_k)/dt = v_k
//! g = P0 p(u) / (u^2 V0^2),  b = Q0 q(u) / (u^2 V0^2)
//! ```
//!
//! p and q are the dependence of the powers on the voltage u (per unit of
//! V0), with u held at `minimum_voltage_pu` in g and b below that voltage.
//! u^2 V0^2 is the mean of v_a^2 + v_b^2 + v_c^2 over the last period, so
//! the active power over a period is P0 p(u) whatever the balance of the
//! phases. With the exponents 2, g and b are the constants of a
//! three_phase_load.
//!
//! g and b follow the measured voltage and the signals one time step late,
//! along straight lines between grid points (`Followed`). Within a stage
//! they are known, and the load is a positive conductance to the circuit:
//! a constant power solved with the voltage of the instant would be a
//! negative one, which no node held only by inductances can carry.
//!
//! The matrix holds g, b at the values `stamped`. While the present values
//! are within `RESTAMP` of them, the difference is a current at a guess of
//! the voltages that `update_operating_point` iterates (it shrinks by at
//! least that factor per solution); beyond it the matrix takes the present
//! values.
//!
//! With `frequency_dependence`, g and b take the factors 1 + Kpf df and
//! 1 + Kqf df of the deviation df of the frequency in per unit, measured
//! (`crate::frequency`) or a signal, held and lagged, at every grid point;
//! they follow it as they follow u. The reactive power then holds at the
//! frequency f: the inductance is 1/(w0 r b) and the capacitance |b|/(w0 r)
//! with r = f/f0, which also follows one time step late.

use std::f64::consts::{PI, SQRT_2};

use openkeito_model::{self as model, Diagnostic, VoltageDependence};

use super::{
    all_part_way, both_rhs, inject, instant, phasor, stamp_branch_current, stamp_conductance, volt,
    Element, Followed, Node, OperatingPoint, SignalResponse, Stage,
};
use crate::frequency::{held, Lag, PositiveSequenceFrequency, Window};
use crate::linalg::{Complex64, Stamp};
use crate::sim::Stages;

/// Relative change of a value against the one in the matrix above which the
/// matrix takes it.
const RESTAMP: f64 = 1e-3;
/// Change of a phase current by a better guess of the voltage, relative to
/// the current of the load, below which a stage counts as solved.
const TOLERANCE: f64 = 1e-10;
/// The same in the phasor solution of the steady state.
const PHASOR_TOLERANCE: f64 = 1e-11;
/// Change of the admittance in the phasor matrix, relative to that of the
/// load, above which the matrix takes it.
const PHASOR_RESTAMP: f64 = 0.1;

/// P0 or Q0.
#[derive(Debug, Clone, Copy)]
pub(crate) enum LoadPower {
    /// In watt or var.
    Constant(f64),
    /// Index of the signal, in MW or Mvar.
    Signal(usize),
}

impl LoadPower {
    fn read(&self, signals: &[f64]) -> f64 {
        match *self {
            LoadPower::Constant(v) => v,
            LoadPower::Signal(k) => 1e6 * signals[k],
        }
    }
}

/// g, 1/L and C of a phase.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Branches {
    g: f64,
    gamma: f64,
    c: f64,
}

impl Branches {
    #[inline]
    fn of(g: f64, b: f64, omega0: f64) -> Branches {
        Branches {
            g,
            gamma: omega0 * b.max(0.0),
            c: (-b).max(0.0) / omega0,
        }
    }

    /// The same at the frequency `ratio` f0, where the reactive power holds
    /// at that frequency.
    #[inline]
    fn at_ratio(g: f64, b: f64, omega0: f64, ratio: Option<f64>) -> Branches {
        match ratio {
            None => Branches::of(g, b, omega0),
            Some(r) => {
                let omega = omega0 * r;
                Branches {
                    g,
                    gamma: omega * b.max(0.0),
                    c: (-b).max(0.0) / omega,
                }
            }
        }
    }

    /// The conductance in a stage with the coefficient `alpha`.
    #[inline]
    fn conductance(&self, alpha: f64) -> f64 {
        self.g + self.gamma / alpha + self.c * alpha
    }

    /// Without the capacitance.
    fn rest(self) -> Branches {
        Branches { c: 0.0, ..self }
    }

    fn admittance(&self, omega: f64) -> Complex64 {
        Complex64::new(self.g, omega * self.c - self.gamma / omega)
    }

    fn far_from(&self, stamped: &Branches) -> bool {
        let far = |now: f64, then: f64| (now - then).abs() > RESTAMP * then;
        far(self.g, stamped.g) || far(self.gamma, stamped.gamma) || far(self.c, stamped.c)
    }
}

/// The states of the three phases.
#[derive(Debug, Clone, Copy, Default)]
struct States {
    /// Flux and voltage at the start of the step.
    flux: [f64; 3],
    v: [f64; 3],
    /// Their derivatives in the previous stage.
    flux_rate: [f64; 3],
    v_rate: [f64; 3],
}

/// Where the frequency of a load comes from.
pub(crate) enum FrequencySource {
    /// Measured at its terminals.
    Measured,
    /// Index of the signal, in Hz.
    Signal(usize),
}

/// The dependence of a load on the frequency.
struct Frequency {
    /// Kpf and Kqf, per unit of the frequency.
    active: f64,
    reactive: f64,
    f0: f64,
    /// Largest deviation (Hz).
    largest: f64,
    time_constant: f64,
    source: FrequencySource,
    meter: Option<PositiveSequenceFrequency>,
    lag: Lag,
    /// The deviation of the last grid point, after the lag (Hz).
    deviation: f64,
    /// f / f0, followed as g and b.
    ratio: Followed,
    /// Grid points at which the deviation was held at the largest one.
    limited: u64,
}

impl Frequency {
    /// The factors of g and b, and f/f0, for the deviation `df` in Hz.
    #[inline]
    fn factors(&self, df: f64) -> (f64, f64, f64) {
        let x = df / self.f0;
        (1.0 + self.active * x, 1.0 + self.reactive * x, 1.0 + x)
    }
}

pub(crate) struct VoltageDependentLoad {
    name: String,
    bus: [Node; 3],
    neutral: Node,
    /// Square of the rated line-to-line voltage (rms).
    v2: f64,
    omega0: f64,
    dependence: VoltageDependence,
    u_min: f64,
    powers: [LoadPower; 2],
    /// P0 and Q0 in the steady state, in watt and var.
    initial: (f64, f64),
    window: Window,
    h: f64,
    /// The phase voltages of the last solution and its time.
    seen: [f64; 3],
    t: f64,
    g: Followed,
    b: Followed,
    stamped: Branches,
    /// The voltages at which the difference to `stamped` is a current.
    guess: [f64; 3],
    y: States,
    saved: States,
    /// The currents of the capacitances at t = 0+ where they are unknowns of
    /// the solution.
    i_start: Option<[f64; 3]>,
    /// Grid points at which the signal of P0 was below 0.
    negative: u64,
    /// The phasor solution: what the matrix holds, and the rest as currents
    /// from the bus to the neutral.
    phasor_stamped: Branches,
    phasor_rest: [Complex64; 3],
    /// Voltage of the steady state, per unit.
    steady_voltage: Option<f64>,
    frequency: Option<Frequency>,
    signal_names: Vec<String>,
}

impl VoltageDependentLoad {
    pub fn new(
        l: &model::VoltageDependentLoad,
        bus: [Node; 3],
        neutral: Node,
        powers: [LoadPower; 2],
        source: FrequencySource,
    ) -> Self {
        let (p, q) = l.initial_powers();
        let omega0 = 2.0 * PI * l.rated_frequency_hz;
        let mut load = VoltageDependentLoad {
            name: l.name.clone(),
            bus,
            neutral,
            v2: (l.rated_voltage_kv * 1e3).powi(2),
            omega0,
            dependence: l.voltage_dependence,
            u_min: l.minimum_voltage_pu,
            powers,
            initial: (1e6 * p, 1e6 * q),
            window: Window::new(2.0),
            h: 1.0,
            seen: [0.0; 3],
            t: 0.0,
            g: Followed::value(0.0),
            b: Followed::value(0.0),
            stamped: Branches::default(),
            guess: [0.0; 3],
            y: States::default(),
            saved: States::default(),
            i_start: None,
            negative: 0,
            phasor_stamped: Branches::default(),
            phasor_rest: [Complex64::ZERO; 3],
            steady_voltage: None,
            frequency: l.frequency_dependence.as_ref().map(|f| Frequency {
                active: f.active_per_pu_frequency,
                reactive: f.reactive_per_pu_frequency,
                f0: l.rated_frequency_hz,
                largest: f.maximum_deviation(l.rated_frequency_hz),
                time_constant: f.time_constant_s,
                source,
                meter: None,
                lag: Lag::new(f.time_constant_s, 1.0),
                deviation: 0.0,
                ratio: Followed::value(1.0),
                limited: 0,
            }),
            signal_names: l.signal_list().into_iter().map(String::from).collect(),
        };
        // Until a voltage is known, the load is the impedance that takes its
        // powers at the rated voltage.
        let (g, b) = load.values(load.initial.0, load.initial.1, 1.0);
        load.g = Followed::value(g);
        load.b = Followed::value(b);
        load.stamped = Branches::of(g, b, omega0);
        load.phasor_stamped = load.stamped;
        load
    }

    /// p(u) / u^2 and q(u) / u^2, with u held at the minimum voltage.
    fn admittance_factors(&self, u: f64) -> (f64, f64) {
        let u = u.max(self.u_min);
        match self.dependence {
            VoltageDependence::Exponential {
                active_exponent,
                reactive_exponent,
            } => (
                u.powf(active_exponent - 2.0),
                u.powf(reactive_exponent - 2.0),
            ),
            VoltageDependence::Zip { active, reactive } => {
                let of = |s: model::ZipShares| s.impedance + (s.current + s.power / u) / u;
                (of(active), of(reactive))
            }
        }
    }

    /// The exponents of p and q at the voltage u: d ln p / d ln u.
    fn local_exponents(&self, u: f64) -> (f64, f64) {
        if u <= self.u_min {
            return (2.0, 2.0);
        }
        match self.dependence {
            VoltageDependence::Exponential {
                active_exponent,
                reactive_exponent,
            } => (active_exponent, reactive_exponent),
            VoltageDependence::Zip { active, reactive } => {
                let of = |s: model::ZipShares| {
                    let power = (s.impedance * u + s.current) * u + s.power;
                    let slope = (2.0 * s.impedance * u + s.current) * u;
                    // Near a zero of the power its exponent has no meaning.
                    (slope / power).clamp(-2.0, 10.0)
                };
                (of(active), of(reactive))
            }
        }
    }

    /// g and b for the powers `p0`, `q0` at the voltage u.
    fn values(&self, p0: f64, q0: f64, u: f64) -> (f64, f64) {
        let (fp, fq) = self.admittance_factors(u);
        (p0 / self.v2 * fp, q0 / self.v2 * fq)
    }

    #[inline]
    fn branches_at(&self, t: f64) -> Branches {
        let ratio = self.frequency.as_ref().map(|f| f.ratio.at(t));
        Branches::at_ratio(self.g.at(t), self.b.at(t), self.omega0, ratio)
    }

    /// g, b and f/f0 of the steady state at `omega` for the powers of the
    /// steady state at the voltage u.
    fn steady_values(&self, u: f64, omega: f64) -> (f64, f64, Option<f64>) {
        let (g, b) = self.values(self.initial.0, self.initial.1, u);
        match &self.frequency {
            None => (g, b, None),
            Some(f) => {
                let (df, _) = held(omega / (2.0 * PI) - f.f0, f.largest);
                let (fp, fq, r) = f.factors(df);
                (g * fp, b * fq, Some(r))
            }
        }
    }

    #[inline]
    fn voltages(&self, x: &[f64]) -> [f64; 3] {
        let n = volt(x, self.neutral);
        self.bus.map(|p| volt(x, p) - n)
    }

    fn phasor_voltages(&self, x: &[Complex64]) -> [Complex64; 3] {
        let n = phasor(x, self.neutral);
        self.bus.map(|p| phasor(x, p) - n)
    }

    /// The voltage over the period that ends at the last solution, per unit.
    fn voltage_pu(&self) -> f64 {
        (self.window.mean(square_sum(self.seen)) / self.v2).sqrt()
    }

    /// The current of phase `k` that does not depend on its voltage in the
    /// stage: what the flux and the charge bring from the start of the step,
    /// and the difference of the values `now` to the `stamped` ones at the
    /// guess.
    #[inline]
    fn known_current(&self, k: usize, now: &Branches, stamped: &Branches, stage: &Stage) -> f64 {
        let (alpha, c) = (stage.alpha, stage.c);
        let difference = now.conductance(alpha) - stamped.conductance(alpha);
        difference * self.guess[k] + now.gamma * (self.y.flux[k] + c / alpha * self.y.flux_rate[k])
            - now.c * (alpha * self.y.v[k] + c * self.y.v_rate[k])
    }
}

#[inline]
fn square_sum(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

impl Element for VoltageDependentLoad {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.h = stages.time_step_s;
        self.g.prepare(stages);
        self.b.prepare(stages);
        self.window = Window::new(2.0 * PI / (self.omega0 * self.h));
        let (h, amplitude) = (self.h, (2.0 / 3.0 * self.v2).sqrt());
        if let Some(f) = self.frequency.as_mut() {
            f.ratio.prepare(stages);
            f.lag = Lag::new(f.time_constant, h);
            if matches!(f.source, FrequencySource::Measured) {
                f.meter = Some(PositiveSequenceFrequency::new(
                    f.f0, h, f.largest, amplitude,
                ));
            }
        }
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let y = self.stamped.conductance(alpha);
        for p in self.bus {
            stamp_conductance(m, p, self.neutral, y);
        }
    }
    both_rhs! {
        fn rhs(&self, t, stage, b) {
            let now = self.branches_at(t);
            for k in 0..3 {
                inject(
                    b,
                    self.bus[k],
                    self.neutral,
                    self.known_current(k, &now, &self.stamped, stage),
                );
            }
        }
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let v = volt(x, self.bus[k]) - volt(x, self.neutral);
        let now = self.branches_at(t);
        if let Some(i) = self.i_start.filter(|_| stage.is_initial()) {
            let stamped = self.stamped.rest();
            return stamped.conductance(stage.alpha) * v
                + self.known_current(k, &now.rest(), &stamped, stage)
                + i[k];
        }
        self.stamped.conductance(stage.alpha) * v
            + self.known_current(k, &now, &self.stamped, stage)
    }
    fn capacitances(&self) -> usize {
        if self.stamped.c > 0.0 {
            3
        } else {
            0
        }
    }
    fn stamp_start(&self, t: f64, stage: &Stage, first: usize, m: &mut dyn Stamp, b: &mut [f64]) {
        let (now, stamped) = (self.branches_at(t), self.stamped.rest());
        for k in 0..3 {
            let (p, row) = (self.bus[k], first + k);
            stamp_conductance(m, p, self.neutral, stamped.conductance(stage.alpha));
            let known = self.known_current(k, &now.rest(), &stamped, stage);
            inject(b, p, self.neutral, known);
            // Until the operating point follows, the capacitance may be 0.
            let holds = now.c > 0.0;
            stamp_branch_current(m, p, self.neutral, row, holds);
            if holds {
                m.add(row, row, -1.0 / (stage.alpha * now.c));
                b[row] = self.y.v[k];
            } else {
                m.add(row, row, 1.0);
            }
        }
    }
    fn capacitance_current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let v = volt(x, self.bus[k]) - volt(x, self.neutral);
        stage.alpha * self.branches_at(t).c * (v - self.y.v[k])
    }
    fn set_start_currents(&mut self, i: Option<&[f64]>) {
        self.i_start = i.map(|i| [i[0], i[1], i[2]]);
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        let v = self.voltages(x);
        self.seen = v;
        self.t = t;
        let now = self.branches_at(t);
        if now.far_from(&self.stamped) {
            self.stamped = now;
            self.guess = v;
            return OperatingPoint::MatrixChanged;
        }
        let stamped = self.stamped.conductance(stage.alpha);
        let difference = (now.conductance(stage.alpha) - stamped).abs();
        let largest = |v: [f64; 3]| v.iter().fold(0.0_f64, |a, x| a.max(x.abs()));
        let moved = largest([0, 1, 2].map(|k| v[k] - self.guess[k]));
        let scale = largest(v).max(1e-3 * self.v2.sqrt());
        if difference * moved <= TOLERANCE * stamped * scale {
            return OperatingPoint::Consistent;
        }
        self.guess = v;
        OperatingPoint::RhsChanged
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let v = self.voltages(x);
        let now = self.branches_at(self.t);
        let (alpha, c) = (stage.alpha, stage.c);
        let y = &mut self.y;
        for k in 0..3 {
            let flux = y.flux[k] + (v[k] + c * y.flux_rate[k]) / alpha;
            // Without a capacitance the voltage is no state: its rate is the
            // mean over the interval, which a jump does not leave ringing
            // under the trapezoidal rule.
            let rate = alpha * (v[k] - y.v[k]);
            y.v_rate[k] = if now.c == 0.0 {
                rate / (1.0 + c)
            } else {
                rate - c * y.v_rate[k]
            };
            y.flux_rate[k] = v[k];
            if stage.commit {
                y.flux[k] = flux;
                y.v[k] = v[k];
            }
        }
        if stage.commit && now.gamma == 0.0 {
            // Without an inductance the flux is no state either: it is kept
            // at that of balanced voltages of the rated frequency, so that a
            // reactive power that sets in later brings no direct current.
            let w = 3.0_f64.sqrt() * self.omega0;
            y.flux = [(v[1] - v[2]) / w, (v[2] - v[0]) / w, (v[0] - v[1]) / w];
        }
        self.guess = v;
    }
    fn save(&mut self) {
        self.saved = self.y;
    }
    fn restore(&mut self) {
        self.y = self.saved;
    }
    fn keep_share(&mut self, share: f64) {
        all_part_way(&self.saved.flux, &mut self.y.flux, share);
        all_part_way(&self.saved.v, &mut self.y.v, share);
    }
    fn reads_signals(&self) -> bool {
        true
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        for p in &self.powers {
            if let LoadPower::Signal(k) = *p {
                out.push(k);
            }
        }
        if let Some(f) = &self.frequency {
            if let FrequencySource::Signal(k) = f.source {
                out.push(k);
            }
        }
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let u = self.voltage_pu();
        self.window.push(square_sum(self.seen));
        let mut p0 = self.powers[0].read(signals);
        if p0 < 0.0 {
            self.negative += 1;
            p0 = 0.0;
        }
        let (mut g, mut b) = self.values(p0, self.powers[1].read(signals), u);
        let mut ratio_changed = false;
        if let Some(f) = self.frequency.as_mut() {
            let (raw, limited) = match (&f.source, f.meter.as_mut()) {
                (_, Some(m)) => {
                    let r = m.peek(self.seen);
                    m.take(&r);
                    (r.deviation, r.limited)
                }
                (FrequencySource::Signal(k), None) => held(signals[*k] - f.f0, f.largest),
                (FrequencySource::Measured, None) => unreachable!("prepared"),
            };
            f.limited += limited as u64;
            let df = f.lag.peek(raw);
            f.lag.take(raw, df);
            f.deviation = df;
            let (fp, fq, r) = f.factors(df);
            g *= fp;
            b *= fq;
            ratio_changed = f.ratio.take(r);
        }
        let changed = [self.g.take(g), self.b.take(b), ratio_changed];
        if changed.contains(&true) {
            SignalResponse::ValueChanged
        } else {
            SignalResponse::Unchanged
        }
    }
    fn negative_power_points(&self) -> u64 {
        self.negative
    }
    fn signal_names(&self) -> Vec<String> {
        self.signal_names.clone()
    }
    fn frequency_limited_points(&self) -> Option<u64> {
        self.frequency
            .as_ref()
            .filter(|f| matches!(f.source, FrequencySource::Measured))
            .map(|f| f.limited)
    }
    fn signal(&self, k: usize) -> f64 {
        let u = self.voltage_pu();
        let power = |y: &Followed| 1e-6 * y.at(self.t) * u * u * self.v2;
        match k {
            0 => u,
            1 => power(&self.g),
            2 => power(&self.b),
            _ => self.frequency.as_ref().map_or(0.0, |f| f.f0 + f.deviation),
        }
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let y = self.phasor_stamped.admittance(omega);
        for p in self.bus {
            stamp_conductance(m, p, self.neutral, y);
        }
    }
    fn rhs_phasor(&self, _omega: f64, b: &mut [Complex64]) {
        for k in 0..3 {
            inject(b, self.bus[k], self.neutral, self.phasor_rest[k]);
        }
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let v = phasor(x, self.bus[k]) - phasor(x, self.neutral);
        self.phasor_stamped.admittance(omega) * v + self.phasor_rest[k]
    }
    fn has_phasor_operating_point(&self) -> bool {
        true
    }
    /// The current of the load is I = Y(|V|) V. With the local exponent n of
    /// a power, dI = Y [(n/2) dV + (n/2 - 1) (V / V*) dV*]: the matrix takes
    /// the first term, (n/2) Y, and the rest is a current at the voltages of
    /// the solution before. The error then shrinks by |1 - n/2| |Y Z| per
    /// solution, Z the impedance of the network at the load: 0 for a
    /// constant impedance, and for a constant power less than 1 up to the
    /// largest power that the network can bring.
    fn update_phasor(&mut self, omega: f64, x: &[Complex64]) -> OperatingPoint {
        let v = self.phasor_voltages(x);
        let u = (v.iter().map(|v| v.norm_sqr()).sum::<f64>() / self.v2).sqrt();
        let (g, b, ratio) = self.steady_values(u, omega);
        let y = Branches::at_ratio(g, b, self.omega0, ratio).admittance(omega);
        let largest = v.iter().fold(0.0_f64, |a, v| a.max(v.norm()));
        let error = (0..3).fold(0.0_f64, |a, k| {
            a.max((y * v[k] - self.current_phasor(k, omega, x)).norm())
        });
        if error <= PHASOR_TOLERANCE * y.norm() * largest {
            return OperatingPoint::Consistent;
        }
        let (np, nq) = self.local_exponents(u);
        // A neutral of its own (not gnd) sees the impedance of what joins it
        // to gnd, often a large resistor, and a constant power (n = 0) left
        // it to that alone: the solutions did not settle (E207) with 1 kohm
        // at a 1 MW load (#154). The matrix then takes at least Y / 2.
        let floor = if self.neutral.is_some() {
            1.0
        } else {
            f64::MIN
        };
        let (gs, bs) = (0.5 * np.max(floor) * g, 0.5 * nq.max(floor) * b);
        let wanted = Branches::at_ratio(gs, bs, self.omega0, ratio);
        let change = (wanted.admittance(omega) - self.phasor_stamped.admittance(omega)).norm();
        let restamp = change > PHASOR_RESTAMP * y.norm();
        if restamp {
            self.phasor_stamped = wanted;
        }
        let rest = y - self.phasor_stamped.admittance(omega);
        self.phasor_rest = v.map(|v| rest * v);
        if restamp {
            OperatingPoint::MatrixChanged
        } else {
            OperatingPoint::RhsChanged
        }
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let v = self.phasor_voltages(x);
        let u = (v.iter().map(|v| v.norm_sqr()).sum::<f64>() / self.v2).sqrt();
        self.steady_voltage = Some(u);
        let (g, b, ratio) = self.steady_values(u, omega);
        self.g.set(g);
        self.b.set(b);
        self.stamped = Branches::at_ratio(g, b, self.omega0, ratio);
        self.y = States {
            flux: v.map(|v| instant(v / Complex64::new(0.0, omega))),
            v: v.map(instant),
            ..States::default()
        };
        self.guess = self.y.v;
        self.seen = self.y.v;
        let h = self.h;
        self.window.fill(|k| {
            let turn = Complex64::from_polar(SQRT_2, -omega * k as f64 * h);
            square_sum(v.map(|v| (v * turn).re))
        });
        if let Some(f) = self.frequency.as_mut() {
            f.ratio.set(ratio.expect("with a frequency dependence"));
            f.deviation = held(omega / (2.0 * PI) - f.f0, f.largest).0;
            if let Some(m) = f.meter.as_mut() {
                m.fill(|k| {
                    let turn = Complex64::from_polar(SQRT_2, -omega * k as f64 * h);
                    v.map(|v| (v * turn).re)
                });
            }
        }
    }
    // The fluxes and the voltages of the capacitances; the window of the
    // voltage keeps the steady state of the terminals.
    fn zero_state(&mut self) {
        self.y = States::default();
    }
    fn steady_state_warning(&self) -> Option<Diagnostic> {
        let u = self.steady_voltage?;
        if u >= self.u_min || self.initial == (0.0, 0.0) {
            return None;
        }
        Some(
            Diagnostic::warning(
                "W311",
                "simulation.initialization",
                format!(
                    "\"{}\" has {u:.4} per unit of its rated voltage in the steady state, below \
                     its minimum_voltage_pu {}: it starts as a constant impedance and takes less \
                     than its characteristic asks for",
                    self.name, self.u_min
                ),
                "Check rated_voltage_kv against the voltage of the bus, and the voltages and \
                 impedances between the sources and the load. If the load is meant to start \
                 there, the warning can be ignored.",
            )
            .about_components([self.name.as_str()]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The equations with the currents of the capacitances as unknowns hold for
    /// any node voltages and the currents that follow from them, also where the
    /// values differ from the ones in the matrix.
    #[test]
    fn the_start_equations_of_a_capacitive_load_are_those_of_the_stage() {
        use crate::sparse::Triplets;
        let model = serde_json::from_value(serde_json::json!({
            "name": "LD", "bus": "b", "neutral": "m", "rated_voltage_kv": 6.6,
            "rated_frequency_hz": 50.0, "active_power_mw": 1.0, "reactive_power_mvar": -5.0,
            "voltage_dependence": {"type": "exponential",
                "active_exponent": 1.0, "reactive_exponent": 1.0}}))
        .unwrap();
        let powers = [LoadPower::Constant(1e6), LoadPower::Constant(-5e6)];
        let bus = [Some(0), Some(1), Some(2)];
        let mut e =
            VoltageDependentLoad::new(&model, bus, Some(3), powers, FrequencySource::Measured);
        e.y.v = [5.0, -7.0, 2.0];
        e.guess = [1.0, 2.0, 3.0];
        e.stamped.g *= 1.0005;
        e.stamped.c *= 0.9995;
        let stage = Stage {
            alpha: 1e6,
            c: 0.0,
            time_fraction: 1.0,
            commit: false,
        };
        let mut x = vec![11.0, 3.0, -8.0, 2.0];
        let total = [0, 1, 2].map(|k| e.current(k, 0.0, &stage, &x));
        let own = [0, 1, 2].map(|k| e.capacitance_current(k, 0.0, &stage, &x));
        // The stage takes the difference to the matrix at the guess.
        let difference = stage.alpha * (e.branches_at(0.0).c - e.stamped.c);
        let guessed = [0, 1, 2].map(|k| difference * (x[k] - x[3] - e.guess[k]));
        x.extend(own);
        let mut m = Triplets {
            entries: Vec::new(),
        };
        assert_eq!(e.capacitances(), 3);
        let mut b = vec![0.0; 7];
        e.stamp_start(0.0, &stage, 4, &mut m, &mut b);
        // What leaves every node, and the equations of the capacitances.
        let mut sum: Vec<f64> = b.iter().map(|b| -b).collect();
        for (row, col, value) in m.entries {
            sum[row] += value * x[col];
        }
        let size = total.iter().fold(0.0_f64, |a, i| a.max(i.abs()));
        for k in 0..3 {
            assert!(
                (sum[k] - total[k] - guessed[k]).abs() < 1e-12 * size,
                "{sum:?} {total:?}"
            );
            assert!(sum[4 + k].abs() < 1e-12, "{sum:?}");
        }
        e.set_start_currents(Some(&own));
        for k in 0..3 {
            let i = e.current(k, 0.0, &stage, &x);
            assert!(
                (i - total[k] - guessed[k]).abs() < 1e-12 * size,
                "{i} {total:?}"
            );
        }
    }
}
