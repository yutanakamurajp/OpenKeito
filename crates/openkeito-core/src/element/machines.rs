//! The synchronous machine in the dq axes of its rotor.
//!
//! Machine quantities are in per unit (reciprocal system of Kundur,
//! chapter 3; stator currents of the dq axes in the generator convention,
//! out of the machine), time in seconds:
//!
//! ```text
//! v_d = d(psi_d)/dt / w0 - w psi_q - ra i_d
//! v_q = d(psi_q)/dt / w0 + w psi_d - ra i_q
//! d(psi_r)/dt = w0 (e_r - R_r i_r)                    per axis, rotor windings
//! psi_s = -(l_m + l_l) i_s + m' i_r,  psi_r = L_rr i_r - m i_s
//! Te = psi_d i_q - psi_q i_d
//! 2 H dw/dt = Tm - Te - D (w - 1),  d(delta)/dt = w0 (w - 1)
//! theta = w0 t + delta - pi/2        angle of the d axis from the axis of phase a
//! ```
//!
//! To the circuit the machine is a voltage behind its subtransient
//! reactance. With the rotor currents eliminated, psi_s = k' psi_r - l_sub i_s
//! per axis; with x the mean of the subtransient inductances of the two axes
//! and psi~ = k' psi_r - (l_sub - x) i_s, the stator equations are, in the
//! phases and for the currents into the machine,
//!
//! ```text
//! v_abc = ra i_abc + (x / w0) d(i_abc)/dt + e_abc,
//! e_dq  = d(psi~_dq)/dt / w0 + w J psi~_dq          (J turns by 90 degrees)
//! ```
//!
//! d(psi~)/dt is k' d(psi_r)/dt - (l_sub - x) d(i_s)/dt, with the derivatives
//! of the rotor fluxes and of the phase currents that the stage formula
//! gives for these states (those of the dq currents follow from the phase
//! currents and the speed). They are derivatives of states of differential
//! equations, so the trapezoidal rule does not make them oscillate.
//!
//! The branch ra, x is a constant coupled RL branch in the phases, integrated
//! with the stage formula like every other inductance of the circuit (its
//! zero sequence has x0 and the neutral impedance): a constant conductance
//! and a history current. The rotor fluxes, psi~, the speed and the angle
//! are integrated with the same stage formula in the rotor frame. The
//! voltage e of a stage depends on the dq currents of that stage (through the
//! rotor windings, the difference of the two axes and the torque), so it is
//! evaluated at a guess of them; `update_operating_point` compares the guess
//! with the solution and moves it, and the stage is solved until the machine
//! and the circuit agree (`docs/numerical-method.md`).
//!
//! With a shaft of several masses (format 0.20) the swing equation is that of
//! each mass; their speeds of a stage solve a tridiagonal system (`Shaft`),
//! and that of the generator mass takes the place of the speed of the rigid
//! rotor. Without a shaft the rigid rotor keeps its own expression.

use std::cell::Cell;
use std::f64::consts::PI;

use openkeito_model::{self as model, Diagnostic};

use super::{
    all_part_way, both_rhs, inject, part_way, phasor, volt, Element, Followed, Node,
    OperatingPoint, SignalResponse, Stage, State,
};
use crate::linalg::{Complex64, Stamp};
use crate::sim::{SimError, Stages};

/// Change of the guess of the dq currents, in per unit, below which a stage
/// counts as solved. It is far below the error of the integration.
const TOLERANCE: f64 = 1e-9;
/// The same as a voltage across the subtransient reactance: a change of the
/// currents by d moves the terminal voltages by about (alpha x / w0) d, which
/// is what counts in the short stages at t = 0+.
const VOLTAGE_TOLERANCE: f64 = 1e-7;
/// Below this change, a stage whose change no longer shrinks has reached
/// the rounding of the circuit solution and counts as solved.
const STALL: f64 = 1e-6;
/// The smallest move of the guess from which the sensitivity is learned.
const LEARN: f64 = 1e-7;
/// Unbalance of the steady-state terminal voltages or currents (negative
/// and zero sequence against rated) above which W280 is given.
const UNBALANCE_WARNING: f64 = 1e-4;

const FD: usize = 0;
const D1: usize = 1;
const Q1: usize = 2;
const Q2: usize = 3;
const W: usize = 4;
const DELTA: usize = 5;
/// Phase currents into the machine.
const IA: usize = 6;
const STATES: usize = 9;
const SIGNALS: usize = model::SynchronousMachine::SIGNALS.len();

/// Phase angles of the phases against phase a.
const SHIFT: [f64; 3] = [0.0, -2.0 * PI / 3.0, 2.0 * PI / 3.0];

type Vec2 = [f64; 2];
type Mat2 = [[f64; 2]; 2];

#[inline]
fn dot(a: Vec2, b: Vec2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[inline]
fn mul(m: &Mat2, v: Vec2) -> Vec2 {
    [
        m[0][0] * v[0] + m[0][1] * v[1],
        m[1][0] * v[0] + m[1][1] * v[1],
    ]
}

#[inline]
fn inverse(m: &Mat2) -> Mat2 {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    [
        [m[1][1] / det, -m[0][1] / det],
        [-m[1][0] / det, m[0][0] / det],
    ]
}

/// `(sin, cos)` of `theta + SHIFT[p]` for the three phases.
#[inline]
fn sin_cos_phases(theta: f64) -> [(f64, f64); 3] {
    SHIFT.map(|shift| (theta + shift).sin_cos())
}

/// The dq components of the phase values `v` for precomputed phase `(sin, cos)`
/// pairs (amplitude-invariant, q leading d).
#[inline]
fn park_sc(sc: [(f64, f64); 3], v: [f64; 3]) -> Vec2 {
    let (mut d, mut q) = (0.0, 0.0);
    for p in 0..3 {
        let (s, c) = sc[p];
        d += v[p] * c;
        q -= v[p] * s;
    }
    [2.0 / 3.0 * d, 2.0 / 3.0 * q]
}

/// The phase values of the dq components `x` for precomputed phase `(sin, cos)`
/// pairs.
#[inline]
fn unpark_sc(sc: [(f64, f64); 3], x: Vec2) -> [f64; 3] {
    [0, 1, 2].map(|p| {
        let (s, c) = sc[p];
        x[0] * c - x[1] * s
    })
}

/// The phase values of the dq components `x`.
#[inline]
fn unpark(theta: f64, x: Vec2) -> [f64; 3] {
    unpark_sc(sin_cos_phases(theta), x)
}

#[inline]
fn mean(v: [f64; 3]) -> f64 {
    (v[0] + v[1] + v[2]) / 3.0
}

/// The rotor windings of one axis.
#[derive(Debug, Clone, Copy)]
struct Axis {
    /// Inductance matrix of the rotor windings and its inverse (zero for a
    /// winding that does not exist).
    l_rr: Mat2,
    gamma: Mat2,
    /// Resistances of the rotor windings.
    r: Vec2,
    /// Mutual inductance of each rotor winding with the stator.
    m: Vec2,
    /// gamma m: psi_s = -l_sub i_s + k' psi_r.
    k: Vec2,
    /// Subtransient inductance.
    l_sub: f64,
    /// Synchronous inductance.
    l_sync: f64,
}

impl Axis {
    fn new(w: &model::AxisWindings, leakage: f64) -> Axis {
        let lm = w.mutual_pu;
        let (l_rr, gamma, m) = if w.count == 2 {
            let l = [[lm + w.leakage_pu[0], lm], [lm, lm + w.leakage_pu[1]]];
            (l, inverse(&l), [lm, lm])
        } else {
            let l = lm + w.leakage_pu[0];
            (
                [[l, 0.0], [0.0, 0.0]],
                [[1.0 / l, 0.0], [0.0, 0.0]],
                [lm, 0.0],
            )
        };
        let k = mul(&gamma, m);
        Axis {
            l_rr,
            gamma,
            r: w.resistance_pu,
            m,
            k,
            l_sub: lm + leakage - dot(m, k),
            l_sync: lm + leakage,
        }
    }

    /// The currents of the rotor windings.
    #[inline]
    fn currents(&self, psi_r: Vec2, i_s: f64) -> Vec2 {
        mul(
            &self.gamma,
            [psi_r[0] + self.m[0] * i_s, psi_r[1] + self.m[1] * i_s],
        )
    }

    /// psi_r = L_rr i_r - m i_s.
    #[inline]
    fn fluxes(&self, i_r: Vec2, i_s: f64) -> Vec2 {
        let psi = mul(&self.l_rr, i_r);
        [psi[0] - self.m[0] * i_s, psi[1] - self.m[1] * i_s]
    }

    /// The rotor fluxes of a stage with kappa = w0 / alpha are
    /// psi_r = n (psi_bar + kappa e_r) - b i_s, from
    /// psi_r = psi_bar + kappa (e_r - R gamma (psi_r + m i_s)).
    fn reduced(&self, kappa: f64) -> ReducedAxis {
        let a = [
            [
                1.0 + kappa * self.r[0] * self.gamma[0][0],
                kappa * self.r[0] * self.gamma[0][1],
            ],
            [
                kappa * self.r[1] * self.gamma[1][0],
                1.0 + kappa * self.r[1] * self.gamma[1][1],
            ],
        ];
        let n = inverse(&a);
        let b = mul(
            &n,
            [kappa * self.r[0] * self.k[0], kappa * self.r[1] * self.k[1]],
        );
        ReducedAxis { n, b }
    }
}

#[derive(Debug, Clone, Copy)]
struct ReducedAxis {
    n: Mat2,
    b: Vec2,
}

/// What belongs to a stage coefficient.
#[derive(Debug, Clone, Copy)]
struct Reduced {
    alpha: f64,
    d: ReducedAxis,
    q: ReducedAxis,
    /// The branch ra, x: i = g (v - e) + h i_bar, per unit.
    g: f64,
    h: f64,
    /// The same for the zero sequence (0 for an ungrounded star point).
    g0: f64,
    h0: f64,
}

/// The solution of the machine equations of a stage for a guess of the dq
/// currents.
#[derive(Debug, Clone, Copy)]
struct Eval {
    t: f64,
    alpha: f64,
    c: f64,
    /// The guess: stator currents in dq, generator convention.
    i: Vec2,
    /// The states of the stage, without the phase currents.
    y: [f64; 6],
    torque: f64,
    sc: [(f64, f64); 3],
    field_voltage: f64,
    mechanical_torque: f64,
    /// The voltage behind the branch ra, x in the phases, per unit.
    e: [f64; 3],
    /// With a shaft: the speeds and the angles of its masses.
    shaft: [f64; 2 * MASSES],
    /// With saturation: the air-gap flux and the field current (that of
    /// the reciprocal system); 0 without.
    air_gap: f64,
    field_current: f64,
}

/// The most masses of a shaft.
const MASSES: usize = model::MAX_SHAFT_MASSES;

/// A shaft of several masses (format 0.20). Its states are the speeds
/// (`y[..MASSES]`) and the electrical angles (`y[MASSES..]`) of the masses;
/// those of the generator mass are also `W` and `DELTA` of the machine.
///
/// With the stage formula w_i = w_bar_i + f_i / alpha and theta_i =
/// theta_bar_i + kappa (w_i - 1), the torque of section k is
/// tau_bar_k + c_k (w_k - w_(k+1)) with tau_bar_k = K_k (theta_bar_k -
/// theta_bar_(k+1)) and c_k = kappa K_k + Dm_k, and the speeds of a stage
/// solve the tridiagonal system
///
/// ```text
/// (2 H_i alpha + c_(i-1) + c_i + D_i) w_i - c_(i-1) w_(i-1) - c_i w_(i+1)
///     = 2 H_i alpha w_bar_i + s_i Tm + tau_bar_(i-1) - tau_bar_i + D_i [- Te],
/// ```
///
/// Te on the generator mass only: w = A^-1 b - Te A^-1 e_gen.
#[derive(Debug, Clone)]
struct Shaft {
    n: usize,
    generator: usize,
    inertia_2h: [f64; MASSES],
    share: [f64; MASSES],
    damping: [f64; MASSES],
    stiffness: [f64; MASSES - 1],
    mutual: [f64; MASSES - 1],
    y: [f64; 2 * MASSES],
    f_prev: [f64; 2 * MASSES],
    saved: ([f64; 2 * MASSES], [f64; 2 * MASSES], [f64; 3 * MASSES]),
    /// Speeds, angles and section torques at the last grid point.
    out: [f64; 3 * MASSES],
    factor: Cell<Option<ShaftFactor>>,
}

/// The tridiagonal matrix of a stage coefficient, factored (Thomas), and
/// the speeds that a unit electrical torque gives.
#[derive(Debug, Clone, Copy)]
struct ShaftFactor {
    alpha: f64,
    /// c_k of the sections.
    coupling: [f64; MASSES - 1],
    /// Pivots and the multipliers of the elimination.
    pivot: [f64; MASSES],
    upper: [f64; MASSES],
    /// A^-1 e_gen.
    unit: [f64; MASSES],
}

impl Shaft {
    /// `generator`: the index of the generator mass
    /// (`ValidatedModel::shaft`).
    fn new(
        s: &model::Shaft,
        generator: usize,
        generator_h_s: f64,
        generator_damping: f64,
    ) -> Shaft {
        let n = s.masses.len();
        let mut shaft = Shaft {
            n,
            generator,
            inertia_2h: [0.0; MASSES],
            share: [0.0; MASSES],
            damping: [0.0; MASSES],
            stiffness: [0.0; MASSES - 1],
            mutual: [0.0; MASSES - 1],
            y: [0.0; 2 * MASSES],
            f_prev: [0.0; 2 * MASSES],
            saved: ([0.0; 2 * MASSES], [0.0; 2 * MASSES], [0.0; 3 * MASSES]),
            out: [0.0; 3 * MASSES],
            factor: Cell::new(None),
        };
        for (k, h) in s.inertias(generator_h_s).into_iter().enumerate() {
            shaft.inertia_2h[k] = 2.0 * h;
        }
        for (k, v) in s.shares().into_iter().enumerate() {
            shaft.share[k] = v;
        }
        for (k, m) in s.masses.iter().enumerate() {
            shaft.damping[k] = if k == generator {
                generator_damping
            } else {
                m.damping_pu.unwrap_or(0.0)
            };
        }
        shaft.stiffness[..n - 1].copy_from_slice(&s.stiffness_pu_per_electrical_rad);
        shaft.mutual[..n - 1].copy_from_slice(&s.mutual_damping());
        shaft
    }

    /// The factored matrix of the stage coefficient `alpha`.
    fn factor(&self, alpha: f64, omega0: f64) -> ShaftFactor {
        if let Some(f) = self.factor.get() {
            if f.alpha == alpha {
                return f;
            }
        }
        let n = self.n;
        let kappa = omega0 / alpha;
        let mut coupling = [0.0; MASSES - 1];
        for k in 0..n - 1 {
            coupling[k] = kappa * self.stiffness[k] + self.mutual[k];
        }
        let mut pivot = [0.0; MASSES];
        let mut upper = [0.0; MASSES];
        for i in 0..n {
            let left = if i > 0 { coupling[i - 1] } else { 0.0 };
            let right = if i + 1 < n { coupling[i] } else { 0.0 };
            let diagonal = self.inertia_2h[i] * alpha + left + right + self.damping[i];
            // Row i: -c_(i-1) w_(i-1) + diagonal w_i - c_i w_(i+1). After
            // the elimination w_i = z_i + upper_i w_(i+1).
            pivot[i] = if i > 0 {
                diagonal - left * upper[i - 1]
            } else {
                diagonal
            };
            upper[i] = right / pivot[i];
        }
        let mut f = ShaftFactor {
            alpha,
            coupling,
            pivot,
            upper,
            unit: [0.0; MASSES],
        };
        let mut e = [0.0; MASSES];
        e[self.generator] = 1.0;
        f.unit = self.solve(&f, e);
        self.factor.set(Some(f));
        f
    }

    /// A^-1 b.
    fn solve(&self, f: &ShaftFactor, b: [f64; MASSES]) -> [f64; MASSES] {
        let n = self.n;
        let mut z = [0.0; MASSES];
        for i in 0..n {
            let carried = if i > 0 {
                f.coupling[i - 1] * z[i - 1]
            } else {
                0.0
            };
            z[i] = (b[i] + carried) / f.pivot[i];
        }
        for i in (0..n - 1).rev() {
            z[i] += f.upper[i] * z[i + 1];
        }
        z
    }

    /// The speeds and the angles of a stage, for the electrical torque
    /// `torque` and the mechanical torque `mechanical_torque`; `bar` gives
    /// the known part of a state of the stage.
    fn stage(
        &self,
        alpha: f64,
        omega0: f64,
        bar: impl Fn(usize) -> f64,
        mechanical_torque: f64,
        torque: f64,
    ) -> [f64; 2 * MASSES] {
        let n = self.n;
        let f = self.factor(alpha, omega0);
        let kappa = omega0 / alpha;
        let mut tau = [0.0; MASSES - 1];
        for k in 0..n - 1 {
            tau[k] = self.stiffness[k] * (bar(MASSES + k) - bar(MASSES + k + 1));
        }
        let mut b = [0.0; MASSES];
        for i in 0..n {
            let left = if i > 0 { tau[i - 1] } else { 0.0 };
            let right = if i + 1 < n { tau[i] } else { 0.0 };
            b[i] = self.inertia_2h[i] * alpha * bar(i) + self.share[i] * mechanical_torque + left
                - right
                + self.damping[i];
        }
        let free = self.solve(&f, b);
        let mut y = [0.0; 2 * MASSES];
        for i in 0..n {
            let w = free[i] - torque * f.unit[i];
            y[i] = w;
            y[MASSES + i] = bar(MASSES + i) + kappa * (w - 1.0);
        }
        y
    }

    /// The torque of each section from the states `y`.
    fn torques(&self, y: &[f64; 2 * MASSES]) -> [f64; MASSES - 1] {
        let mut t = [0.0; MASSES - 1];
        for k in 0..self.n - 1 {
            t[k] = self.stiffness[k] * (y[MASSES + k] - y[MASSES + k + 1])
                + self.mutual[k] * (y[k] - y[k + 1]);
        }
        t
    }

    /// The signals of the states `y`: the speeds, the angles and the torques.
    fn record(&mut self, y: &[f64; 2 * MASSES]) {
        let n = self.n;
        let t = self.torques(y);
        self.out[..n].copy_from_slice(&y[..n]);
        self.out[n..2 * n].copy_from_slice(&y[MASSES..MASSES + n]);
        self.out[2 * n..3 * n - 1].copy_from_slice(&t[..n - 1]);
    }

    /// The steady state at rated speed with the mechanical and the
    /// electrical torque `torque` and the generator at the angle `delta`:
    /// section k carries Tm (s_1 + .. + s_k), less Te beyond the generator,
    /// and twists by that over its stiffness.
    fn initialize(&mut self, delta: f64, torque: f64) {
        let (n, g) = (self.n, self.generator);
        let mut carried = [0.0; MASSES - 1];
        let mut sum = 0.0;
        for k in 0..n - 1 {
            sum += self.share[k];
            carried[k] = if k >= g {
                torque * sum - torque
            } else {
                torque * sum
            };
        }
        let mut y = [0.0; 2 * MASSES];
        y[..n].fill(1.0);
        y[MASSES + g] = delta;
        for k in (0..g).rev() {
            y[MASSES + k] = y[MASSES + k + 1] + carried[k] / self.stiffness[k];
        }
        for k in g..n - 1 {
            y[MASSES + k + 1] = y[MASSES + k] - carried[k] / self.stiffness[k];
        }
        self.y = y;
        self.f_prev = [0.0; 2 * MASSES];
        self.record(&y);
    }
}

/// Air-gap flux below which the machine counts as unsaturated (Ks = 1).
const NO_FLUX: f64 = 1e-12;
/// The air-gap flux of a stage is solved to this residual.
const AIR_GAP_TOLERANCE: f64 = 1e-15;
/// A Newton step of the air-gap flux below this (relative) ends its
/// iteration.
const AIR_GAP_STEP: f64 = 1e-14;
/// The most iterations of the root of the air-gap flux (and of widening
/// its bracket); it takes a few with the safeguarded Newton.
const AIR_GAP_ITERATIONS: usize = 60;

/// Magnetic saturation (format 0.20): the magnetizing inductances times
/// Ks = psi_at / (psi_at + psi_I(psi_at)) = 1 / (1 + r(psi_at)), with
/// r = psi_I / V of the open-circuit curve joined between its points by a
/// monotone cubic (Fritsch and Butland), and the air-gap flux
/// psi_at = |psi_ad + j psi_aq|.
///
/// With Ks given, an axis is the unsaturated one with l_m times Ks, and
/// psi_a = L'' A with A = sum psi_k / l_k - i_s and 1/L'' = 1/(Ks l_m) +
/// sum 1/l_k (Kundur, section 3.8; the book is not checked). In a stage
/// the rotor fluxes follow from the stage formula with that axis, so the
/// one unknown is psi_at: the root of |psi_a(psi_at)| - psi_at, which
/// decreases. Its derivative follows by the chain rule from those of the
/// states: d(psi_at)/dt = N / (1 - Ks' M), M >= 0 (`derivatives`).
///
/// The cubic makes Ks' continuous. With straight lines between the points
/// Ks' jumps at each point, and with it the voltage e: a step across a
/// point has an error of first order, and in an earlier fault test (a
/// three-phase fault at the terminals of another machine) the iteration of
/// a stage that ended near a point moved the solution from one side of it
/// to the other and back (E205).
#[derive(Debug, Clone)]
struct Saturation {
    /// The voltages of the open-circuit curve, r = psi_I / V there (0 at
    /// the first point, on the air-gap line) and dr/dV of the cubic.
    voltage: Vec<f64>,
    ratio: Vec<f64>,
    tangent: Vec<f64>,
    /// True when L_aq saturates with L_ad.
    q: bool,
    /// The unsaturated windings and the stator leakage.
    d: model::AxisWindings,
    q_windings: model::AxisWindings,
    leakage: f64,
    /// W282 above this air-gap flux.
    warn_above: f64,
    /// The largest air-gap flux at a grid point of the run.
    largest: f64,
}

/// The air-gap flux of a stage and what follows from it.
#[derive(Debug, Clone, Copy)]
struct AirGap {
    rotor_d: Vec2,
    rotor_q: Vec2,
    psi_ad: f64,
    psi_aq: f64,
    /// The saturated axes.
    d: Axis,
    q: Axis,
    /// Ks and dKs/d(psi_at).
    ks: f64,
    slope: f64,
}

impl Saturation {
    fn new(s: &model::MachineSaturation, w: &model::MachineWindings) -> Saturation {
        let voltage: Vec<f64> = s.open_circuit_curve.iter().map(|p| p[1]).collect();
        let (ratio, tangent) = model::saturation_cubic(&voltage, &s.excess());
        Saturation {
            warn_above: model::SATURATION_EXTENSION_WARNING * voltage[voltage.len() - 1],
            voltage,
            ratio,
            tangent,
            q: s.q_axis == Some(model::SaturationQAxis::Same),
            d: w.d,
            q_windings: w.q,
            leakage: w.leakage_pu,
            largest: 0.0,
        }
    }

    /// Ks and dKs/d(psi_at) at the air-gap flux `psi`.
    fn factor(&self, psi: f64) -> (f64, f64) {
        if psi <= NO_FLUX {
            return (1.0, 0.0);
        }
        let (r, dr) = model::saturation_ratio(&self.voltage, &self.ratio, &self.tangent, psi);
        let sum = 1.0 + r;
        (1.0 / sum, -dr / (sum * sum))
    }

    /// The axes with the magnetizing inductances times `ks` (on the q axis
    /// only when it saturates).
    fn axes(&self, ks: f64) -> (Axis, Axis) {
        let mut d = self.d;
        d.mutual_pu *= ks;
        let mut q = self.q_windings;
        if self.q {
            q.mutual_pu *= ks;
        }
        (Axis::new(&d, self.leakage), Axis::new(&q, self.leakage))
    }

    /// The rotor fluxes and the air-gap fluxes of a stage at the air-gap
    /// flux `psi`: with kappa = w0 / alpha, `known` the known parts of the
    /// rotor fluxes (with the field voltage) and `i` the dq currents.
    fn at(&self, psi: f64, kappa: f64, known: [Vec2; 2], i: Vec2) -> AirGap {
        let (ks, slope) = self.factor(psi);
        let (d, q) = self.axes(ks);
        let (red_d, red_q) = (d.reduced(kappa), q.reduced(kappa));
        let a_d = mul(&red_d.n, known[0]);
        let a_q = mul(&red_q.n, known[1]);
        let rotor_d = [a_d[0] - red_d.b[0] * i[0], a_d[1] - red_d.b[1] * i[0]];
        let rotor_q = [a_q[0] - red_q.b[0] * i[1], a_q[1] - red_q.b[1] * i[1]];
        // psi_s = k' psi_r - l_sub i_s and psi_a = psi_s + l_l i_s.
        let psi_ad = dot(d.k, rotor_d) - (d.l_sub - self.leakage) * i[0];
        let psi_aq = dot(q.k, rotor_q) - (q.l_sub - self.leakage) * i[1];
        AirGap {
            rotor_d,
            rotor_q,
            psi_ad,
            psi_aq,
            d,
            q,
            ks,
            slope,
        }
    }

    /// The air-gap flux of a stage: the root of |psi_a(psi)| - psi on
    /// [0, its value unsaturated], by Newton's method with a slope from a
    /// small step, kept inside the bracket by bisection.
    fn stage(&self, kappa: f64, known: [Vec2; 2], i: Vec2) -> AirGap {
        let residual = |a: &AirGap, psi: f64| a.psi_ad.hypot(a.psi_aq) - psi;
        let unsaturated = self.at(0.0, kappa, known, i);
        let mut lo = 0.0;
        let mut hi = unsaturated.psi_ad.hypot(unsaturated.psi_aq);
        if hi <= NO_FLUX {
            return unsaturated;
        }
        // The residual decreases; should it not be below 0 there, widen.
        let mut psi = hi;
        let mut a = self.at(psi, kappa, known, i);
        let mut r = residual(&a, psi);
        let mut widen = 0;
        while r > 0.0 && widen < AIR_GAP_ITERATIONS {
            lo = hi;
            hi *= 2.0;
            psi = hi;
            a = self.at(psi, kappa, known, i);
            r = residual(&a, psi);
            widen += 1;
        }
        for _ in 0..AIR_GAP_ITERATIONS {
            if r.abs() <= AIR_GAP_TOLERANCE * psi.max(1.0) {
                break;
            }
            if r > 0.0 {
                lo = psi;
            } else {
                hi = psi;
            }
            if hi - lo <= AIR_GAP_TOLERANCE * hi {
                break;
            }
            let step = 1e-7 * psi.max(1e-3);
            let ahead = self.at(psi + step, kappa, known, i);
            let slope = (residual(&ahead, psi + step) - r) / step;
            let next = if slope < 0.0 { psi - r / slope } else { lo };
            // A Newton step at the rounding of the residual ends it.
            let done = (next - psi).abs() <= AIR_GAP_STEP * psi;
            psi = if lo < next && next < hi {
                next
            } else {
                0.5 * (lo + hi)
            };
            a = self.at(psi, kappa, known, i);
            r = residual(&a, psi);
            if done {
                break;
            }
        }
        a
    }

    /// d(psi_ad)/dt and d(psi_aq)/dt over w0 for those of the rotor fluxes
    /// (`dr`, per axis) and of the dq currents (`di`), all over w0.
    fn derivatives(&self, a: &AirGap, dr: [Vec2; 2], di: Vec2) -> Vec2 {
        // L'' dA/dt: what the derivative would be at a constant Ks.
        let (lpp_d, lpp_q) = (a.d.l_sub - self.leakage, a.q.l_sub - self.leakage);
        let fixed = [
            dot(a.d.k, dr[0]) - lpp_d * di[0],
            dot(a.q.k, dr[1]) - lpp_q * di[1],
        ];
        let psi_at = a.psi_ad.hypot(a.psi_aq);
        if psi_at <= NO_FLUX || a.slope == 0.0 {
            return fixed;
        }
        // d(psi_a)/dKs = A dL''/dKs = psi_a L'' / (Ks^2 l_m).
        let ks2 = a.ks * a.ks;
        let by_ks_d = a.psi_ad * lpp_d / (ks2 * self.d.mutual_pu);
        let by_ks_q = if self.q {
            a.psi_aq * lpp_q / (ks2 * self.q_windings.mutual_pu)
        } else {
            0.0
        };
        let n = (a.psi_ad * fixed[0] + a.psi_aq * fixed[1]) / psi_at;
        let m = (a.psi_ad * by_ks_d + a.psi_aq * by_ks_q) / psi_at;
        let d_at = n / (1.0 - a.slope * m);
        [
            fixed[0] + by_ks_d * a.slope * d_at,
            fixed[1] + by_ks_q * a.slope * d_at,
        ]
    }
}

/// Below this positive-sequence voltage at its terminals, per unit, an
/// induction machine has no voltage in the steady state (W330).
const NO_VOLTAGE: f64 = 1e-6;
/// An induction machine also has no voltage in the steady state (W330)
/// when the network at its terminals cannot drive this share of its no-load
/// current |1 / Z(0)| into a short circuit there: it cannot magnetize the
/// machine. An open breaker with a leakage resistance (off_resistance_ohm)
/// leaves some 1e-4 to 0.1 pu at the terminals, at which the machine would
/// otherwise find no slip under load (E331) or run at synchronous speed.
const NO_SUPPLY: f64 = 0.1;
/// W331 when the speed of an induction machine falls below the negative of
/// this, per unit. Switched on at standstill, the pulsating torque of the
/// first periods turns the rotor slightly backwards (to some -2e-3 pu under
/// a constant load of half the starting torque) before it accelerates.
const REVERSED_SPEED: f64 = 1e-2;
/// Change of the voltage behind x' of an induction machine between two
/// phasor solutions, per unit, below which the steady state is found. The
/// slip follows it to about the same relative precision.
const PHASOR_TOLERANCE: f64 = 1e-13;
/// The same where no slip balances the torques and the steady state ends
/// with E331: the machine is then at its largest torque, whose slip is
/// found only to about the square root of the rounding (the torque is flat
/// there), so that E moves by some 1e-9 from one solution to the next.
const NO_SLIP_TOLERANCE: f64 = 1e-6;

/// What makes an induction machine of the element (format 0.20) other than
/// a synchronous machine: in the rotor frame it is a synchronous machine
/// without field voltage, one short-circuited winding on each axis, whose
/// mechanical torque is the load torque of a motor, -T_load(w). Its steady
/// state is the slip that balances the torques at the terminal voltage of
/// the phasor solution.
#[derive(Debug, Clone)]
struct Induction {
    /// The coefficients of T_load = c0 + c1 w + c2 w^2, or `None` for a
    /// signal (the input `mechanical_torque` of the element).
    load: Option<[f64; 3]>,
    initial_slip: f64,
    /// The equivalent circuit, per unit.
    rs: f64,
    xls: f64,
    xm: f64,
    rr: f64,
    xlr: f64,
    /// The slip of the steady state.
    slip: f64,
    /// Without a slip that balances the torques at the last phasor
    /// solution: the voltage, the least and the largest torque of the
    /// stable part of the torque-slip curve and the load torque at
    /// synchronous speed.
    no_slip: Option<[f64; 4]>,
    /// No voltage at the terminals in the steady state (W330).
    no_voltage: bool,
    /// The first time of a grid point with a negative speed (W331).
    reversed: Option<f64>,
    /// The load torque at t = 0.
    initial_load: f64,
    /// The phasor solutions the steady state took.
    phasor_solutions: u64,
    /// The voltage behind x' and the positive-sequence terminal voltage of
    /// the last phasor solution, per unit, and b = dV/dE of the network
    /// learned from the last two (secant).
    last: Option<(Complex64, Complex64)>,
    response: Option<Complex64>,
    /// The change of E of the last phasor solution, whether that solution
    /// took the secant, and whether the secant has been given up (two
    /// steps of it in a row grew the change: other machines move V too)
    /// for plain substitution.
    last_change: f64,
    last_secant: bool,
    plain: bool,
}

impl Induction {
    fn new(m: &model::InductionMachine) -> Induction {
        Induction {
            load: if m.load_torque_signal.is_some() {
                None
            } else {
                Some(m.load_torque.unwrap_or_default().coefficients())
            },
            initial_slip: m.initial_slip,
            rs: m.rs_pu,
            xls: m.xls_pu,
            xm: m.xm_pu,
            rr: m.rr_pu,
            xlr: m.xlr_pu,
            slip: m.initial_slip,
            no_slip: None,
            no_voltage: false,
            reversed: None,
            initial_load: 0.0,
            phasor_solutions: 0,
            last: None,
            response: None,
            last_change: f64::INFINITY,
            last_secant: false,
            plain: false,
        }
    }

    /// The coefficients of the load torque, with `signal` the value of the
    /// signal.
    #[inline]
    fn coefficients(&self, signal: f64) -> [f64; 3] {
        self.load.unwrap_or([signal, 0.0, 0.0])
    }

    /// The speed of a stage and the load torque there: with
    /// w = w_bar + f / alpha, 2 H alpha (w - w_bar) = -Te - T_load(w), a
    /// quadratic in w whose root near w_bar is taken (`inertia` is
    /// 2 H alpha, `torque` the electrical torque of the generator
    /// convention).
    #[inline]
    fn speed(&self, inertia: f64, bar: f64, torque: f64, signal: f64) -> (f64, f64) {
        let c = self.coefficients(signal);
        let b = inertia + c[1];
        let q = c[0] + torque - inertia * bar;
        let discriminant = b * b - 4.0 * c[2] * q;
        let w = if c[2] == 0.0 || discriminant < 0.0 {
            -q / b
        } else {
            -2.0 * q / (b + discriminant.sqrt())
        };
        (w, c[0] + c[1] * w + c[2] * w * w)
    }

    /// The impedance of the equivalent circuit at the slip `s`, per unit:
    /// rs + j xls + j xm (rr + j s xlr) / (rr + j s (xm + xlr)); at s = 0
    /// rs + j (xls + xm).
    fn impedance(&self, s: f64) -> Complex64 {
        let rotor = Complex64::new(self.rr, s * self.xlr)
            / Complex64::new(self.rr, s * (self.xm + self.xlr));
        Complex64::new(self.rs, self.xls) + Complex64::new(0.0, self.xm) * rotor
    }

    /// The Thevenin equivalent of the stator and the magnetizing reactance
    /// seen from the rotor: |Zm / (Zs + Zm)|^2, Rth and Xth + xlr.
    fn thevenin(&self) -> (f64, f64, f64) {
        let zs = Complex64::new(self.rs, self.xls);
        let zm = Complex64::new(0.0, self.xm);
        let zth = zs * zm / (zs + zm);
        ((zm / (zs + zm)).norm_sqr(), zth.re, zth.im + self.xlr)
    }

    /// The electrical torque (motor) at the slip `s` and the terminal
    /// voltage `v`: Te = Vth^2 rr s / ((Rth s + rr)^2 + s^2 (Xth + xlr)^2),
    /// the air-gap power |I_r|^2 rr / s written without dividing by s.
    fn torque_at(&self, s: f64, v: f64) -> f64 {
        let (k, rth, xt) = self.thevenin();
        k * v * v * self.rr * s / ((rth * s + self.rr).powi(2) + (s * xt).powi(2))
    }

    /// The slip whose electrical torque equals the load torque, on the
    /// stable part of the torque-slip curve between `bracket`, the slips of
    /// the largest torques as a generator and as a motor, where the torque
    /// increases with the slip. `voltage` gives the terminal voltage at a
    /// slip. Without a root, the slip of the largest torque on the side of
    /// the load and [least, largest torque].
    fn balance_slip(
        &self,
        load: [f64; 3],
        voltage: impl Fn(f64) -> f64,
        bracket: (f64, f64),
    ) -> Result<f64, (f64, [f64; 2])> {
        let torque = |s: f64| self.torque_at(s, voltage(s));
        let balance = |s: f64| {
            let w = 1.0 - s;
            torque(s) - (load[0] + load[1] * w + load[2] * w * w)
        };
        let (mut lo, mut hi) = bracket;
        let range = [torque(lo), torque(hi)];
        if balance(lo) > 0.0 {
            return Err((lo, range));
        }
        if balance(hi) < 0.0 {
            return Err((hi, range));
        }
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if mid <= lo || mid >= hi {
                break;
            }
            if balance(mid) < 0.0 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(0.5 * (lo + hi))
    }

    /// `balance_slip` at the terminal voltage `v`, whatever the slip: the
    /// slips of the largest torques are -s_m and s_m, s_m = rr / |Rth + j
    /// (Xth + xlr)|.
    fn steady_slip(&self, v: f64, load: [f64; 3]) -> Result<f64, (f64, [f64; 2])> {
        let (_, rth, xt) = self.thevenin();
        let s_m = self.rr / rth.hypot(xt);
        self.balance_slip(load, |_| v, (-s_m, s_m))
    }

    /// The slip that maximizes `f` on [lo, hi] (golden section; the torque
    /// of the machine behind an impedance has one maximum on each side of
    /// slip 0).
    fn largest(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> f64 {
        let r = 0.5 * (5.0_f64.sqrt() - 1.0);
        let (mut a, mut b) = (lo, hi);
        let mut c = b - r * (b - a);
        let mut d = a + r * (b - a);
        let (mut fc, mut fd) = (f(c), f(d));
        while b - a > 1e-13 {
            if fc > fd {
                b = d;
                d = c;
                fd = fc;
                c = b - r * (b - a);
                fc = f(c);
            } else {
                a = c;
                c = d;
                fc = fd;
                d = a + r * (b - a);
                fd = f(d);
            }
        }
        0.5 * (a + b)
    }

    /// The slip and the voltage behind x' of the steady state when the
    /// positive-sequence terminal voltage responds to it as V = a + b E (the
    /// network around the machine, learned from two phasor solutions):
    /// with E = V (1 - Z' / Z(s)), V(s) = a / (1 - b (1 - Z' / Z(s))). The
    /// slip solves the balance of the torques at |V(s)| between the slips of
    /// the largest torques of that curve. `None` when the response gives no
    /// finite voltage.
    fn behind(
        &self,
        a: Complex64,
        b: Complex64,
        branch: Complex64,
    ) -> Option<(f64, Complex64, Option<[f64; 2]>)> {
        let at = |s: f64| a / (1.0 - b * (1.0 - branch / self.impedance(s)));
        let magnitude = |s: f64| at(s).norm();
        let (slip, failed) = match self.load {
            None => (self.initial_slip, None),
            Some(load) => {
                let torque = |s: f64| self.torque_at(s, magnitude(s));
                let motor = Self::largest(torque, 0.0, SLIP_SEARCH);
                let generator = Self::largest(|s| -torque(s), -SLIP_SEARCH, 0.0);
                match self.balance_slip(load, magnitude, (generator, motor)) {
                    Ok(s) => (s, None),
                    Err((s, range)) => (s, Some(range)),
                }
            }
        };
        let v = at(slip);
        if !v.is_finite() {
            return None;
        }
        Some((slip, v - branch * v / self.impedance(slip), failed))
    }
}

/// The slips within which the largest torques of an induction machine
/// behind the impedance of its network are sought.
const SLIP_SEARCH: f64 = 2.0;

/// An input of the machine: a control signal, or its value at t = 0.
enum Input {
    Constant(f64),
    Signal(Followed),
}

impl Input {
    #[inline]
    fn at(&self, t: f64) -> f64 {
        match self {
            Input::Constant(v) => *v,
            Input::Signal(f) => f.at(t),
        }
    }

    /// The value at t = 0.
    fn set(&mut self, value: f64) {
        match self {
            Input::Constant(v) => *v = value,
            Input::Signal(f) => f.set(value),
        }
    }
}

/// How many of the last solutions of a stage are kept.
const MEMORY: usize = 8;

/// The highest order of the extrapolation of the first guess. An order `p`
/// needs `p + 1` points to extrapolate and two more to check itself against
/// the newest two, so with [`MEMORY`] points the highest one is `MEMORY - 3`.
const MAX_ORDER: usize = MEMORY - 3;

/// An order whose extrapolation of the newest point was off by less than
/// this is kept without looking at the others (dq currents, per unit).
const KEEP_ORDER: f64 = 2e-10;

/// The dq currents of the last solutions of one stage of the step (the
/// newest first), for the first guess of the same stage of the next step.
#[derive(Debug, Clone, Copy, Default)]
struct Memory {
    points: [Option<(f64, Vec2)>; MEMORY],
}

/// `EXTRAPOLATION[p]` are the weights of the polynomial of order `p`
/// through the `p + 1` newest of points one step apart, evaluated one step
/// after the newest: the binomial coefficients with alternating signs.
const EXTRAPOLATION: [[f64; MEMORY]; MAX_ORDER + 1] = [
    [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [2.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [3.0, -3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [4.0, -6.0, 4.0, -1.0, 0.0, 0.0, 0.0, 0.0],
    [5.0, -10.0, 10.0, -5.0, 1.0, 0.0, 0.0, 0.0],
    [6.0, -15.0, 20.0, -15.0, 6.0, -1.0, 0.0, 0.0],
];

/// The polynomial of order `p` through the `p + 1` newest of the points
/// `u` (one step apart, the newest first), one step after the newest.
#[inline]
fn extrapolate(u: &[Vec2], p: usize) -> Vec2 {
    let mut out = [0.0; 2];
    for (w, v) in EXTRAPOLATION[p].iter().zip(u).take(p + 1) {
        out[0] += w * v[0];
        out[1] += w * v[1];
    }
    out
}

/// How far the order `p` is from the newest point of `u`, which it would
/// have predicted from the ones before.
#[inline]
fn backward_error(u: &[Vec2], p: usize) -> f64 {
    let e = extrapolate(&u[1..], p);
    (u[0][0] - e[0]).abs().max((u[0][1] - e[1]).abs())
}

/// The first guess of the dq currents at time `t` from the solutions of
/// the stages of the steps before, and the order it used.
///
/// The points one step apart that end at the newest are fitted by a
/// polynomial and continued one step. The order is the one that would have
/// predicted the newest two points best from the ones before them (the
/// lower on a tie): a smooth swing takes a high order, the noise left in
/// the solutions (which a high order amplifies, by 7, 31 and 63 times for
/// orders 2, 4 and 5) or a jump that an event leaves takes a low one. When
/// the order of the last guess still predicted the newest point to
/// [`KEEP_ORDER`], that is kept without the search. Without a point one
/// step before `t` the newest is held. A chain of one point holds it, one of
/// two points gives a line, and one of three, which cannot check an order
/// above 0 against two points, holds the newest; from four points on the
/// search runs from order 0 to `n - 3`.
///
/// `None` without any point.
fn predict(
    points: &[Option<(f64, Vec2)>; MEMORY],
    t: f64,
    h: f64,
    last_order: usize,
) -> Option<(Vec2, usize)> {
    let (t_newest, newest) = points[0]?;
    // One step apart, without a division.
    let step = |a: f64, b: f64| (a - b - h).abs() < 1e-6 * h;
    if !step(t, t_newest) {
        return Some((newest, last_order));
    }
    let mut u = [[0.0; 2]; MEMORY];
    u[0] = newest;
    let mut n = 1;
    let mut t_before = t_newest;
    while n < MEMORY {
        match points[n] {
            Some((t_n, u_n)) if step(t_before, t_n) => {
                u[n] = u_n;
                t_before = t_n;
                n += 1;
            }
            _ => break,
        }
    }
    let u = &u[..n];
    if n < 3 {
        return Some((extrapolate(u, n - 1), n - 1));
    }
    let highest = (n - 3).min(MAX_ORDER);
    let last = last_order.min(highest);
    if backward_error(u, last) < KEEP_ORDER {
        return Some((extrapolate(u, last), last));
    }
    let mut best = (f64::INFINITY, 0);
    for p in 0..=highest {
        let e = backward_error(u, p).max(backward_error(&u[1..], p));
        if e < best.0 {
            best = (e, p);
        }
    }
    Some((extrapolate(u, best.1), best.1))
}

pub(crate) struct SynchronousMachine {
    name: String,
    bus: [Node; 3],
    /// Rated angular frequency.
    omega0: f64,
    /// Peak of the rated phase voltage, peak of the rated current, and
    /// their ratio.
    v_base: f64,
    i_base: f64,
    z_base: f64,
    ra: f64,
    /// Mean of the subtransient inductances of the two axes.
    x: f64,
    d: Axis,
    q: Axis,
    /// Field voltage of the reciprocal system per unit of the input (1 pu
    /// of the input gives rated voltage at no load): r_fd / l_ad.
    field_scale: f64,
    inertia_2h: f64,
    damping: f64,
    /// Resistance and reactance of the zero-sequence path, with three times
    /// the neutral impedance; `None` for an ungrounded star point.
    zero: Option<(f64, f64)>,
    /// Internal voltage of phase a (rms, cosine reference) behind ra + j x
    /// in the phasor solution.
    internal: Complex64,
    field_voltage: Input,
    mechanical_torque: Input,
    /// The states at the start of the step and the derivatives of the
    /// previous stage.
    y: [f64; STATES],
    f_prev: [f64; STATES],
    saved: ([f64; STATES], [f64; STATES], [f64; SIGNALS]),
    /// `Saturation::largest` and `Induction::reversed` stored by `save`: the
    /// warnings W282 and W331 count no part that is discarded.
    saved_records: (f64, Option<f64>),
    /// The guess of the dq currents of the stage `pinned` (time, alpha, c).
    guess: Vec2,
    pinned: (f64, f64, f64),
    /// The last change of the guess of that stage.
    last_change: f64,
    /// The dq currents of the last solution with that guess. They are
    /// closer to the solution of the stage than the guess they agree with.
    found: Vec2,
    /// The guess before this one and the dq currents its solution gave.
    tried: Option<(Vec2, Vec2)>,
    /// Estimate of how the dq currents of a solution change with the guess
    /// (2 x 2, learned from the iterations by Broyden's update). It belongs
    /// to the circuit around the machine and the stage coefficient, so it
    /// is kept from stage to stage.
    sensitivity: Mat2,
    /// By the kind of stage: the first of a step (c = 0) and the others.
    memory: [Memory; 2],
    /// The order of the extrapolation of the last first guess, by the kind
    /// of stage.
    order: Cell<[usize; 2]>,
    h: f64,
    /// The values of the signals at the last grid point.
    out: [f64; SIGNALS],
    /// Unbalance of the phasor solution the run started from.
    unbalance: Option<f64>,
    /// `"initialization": "operating_point"` (format 0.19): the rotor, the
    /// field voltage and the mechanical torque start from the operating
    /// point, the stator currents from the phasor solution.
    pub from_operating_point: bool,
    /// The current of phase a out of the machine at the operating point, per
    /// unit (rms).
    operating_current: Complex64,
    /// With `from_operating_point`: the largest difference of a stator
    /// current of the phasor solution to that of the operating point, per
    /// unit.
    departure: Option<f64>,
    /// A shaft of several masses; `None` for a rigid shaft.
    shaft: Option<Shaft>,
    /// Magnetic saturation; `None` for an unsaturated machine.
    saturation: Option<Saturation>,
    /// The names of the signals, in the order of `signal`.
    signal_names: Vec<&'static str>,
    /// An induction machine (format 0.20); `None` for a synchronous one.
    induction: Option<Induction>,
    reduced: Cell<Option<Reduced>>,
    eval: Cell<Option<Eval>>,
}

impl SynchronousMachine {
    /// `shaft`: the shaft of `m` with the index of its generator mass
    /// (`ValidatedModel::shaft`).
    pub fn new(
        m: &model::SynchronousMachine,
        bus: [Node; 3],
        signals: [Option<usize>; 2],
        shaft: Option<(&model::Shaft, usize)>,
    ) -> Self {
        let w = m.windings();
        let omega0 = 2.0 * PI * m.frequency_hz;
        let v_ll = m.rated_voltage_kv * 1e3;
        let s = m.rated_power_mva * 1e6;
        let z_base = v_ll * v_ll / s;
        let zero = match m.neutral {
            model::MachineNeutral::Grounded {
                resistance_ohm,
                inductance_h,
            } => Some((
                w.resistance_pu + 3.0 * resistance_ohm / z_base,
                m.x0_pu.unwrap_or(m.xl_pu) + 3.0 * omega0 * inductance_h / z_base,
            )),
            model::MachineNeutral::Ungrounded => None,
        };
        let input = |signal: Option<usize>| match signal {
            Some(k) => Input::Signal(Followed::new(k)),
            None => Input::Constant(0.0),
        };
        let d = Axis::new(&w.d, w.leakage_pu);
        let q = Axis::new(&w.q, w.leakage_pu);
        let mut machine = SynchronousMachine {
            name: m.name.clone(),
            bus,
            omega0,
            v_base: (2.0_f64 / 3.0).sqrt() * v_ll,
            i_base: (2.0_f64 / 3.0).sqrt() * s / v_ll,
            z_base,
            ra: w.resistance_pu,
            x: 0.5 * (d.l_sub + q.l_sub),
            d,
            q,
            field_scale: w.d.resistance_pu[0] / w.d.mutual_pu,
            inertia_2h: 2.0 * m.inertia_h_s,
            damping: m.damping_pu,
            zero,
            internal: Complex64::ZERO,
            field_voltage: input(signals[0]),
            mechanical_torque: input(signals[1]),
            y: [0.0; STATES],
            f_prev: [0.0; STATES],
            saved: ([0.0; STATES], [0.0; STATES], [0.0; SIGNALS]),
            saved_records: (0.0, None),
            guess: [0.0; 2],
            pinned: (f64::NAN, 0.0, 0.0),
            last_change: f64::INFINITY,
            found: [0.0; 2],
            tried: None,
            sensitivity: [[0.0; 2]; 2],
            memory: [Memory::default(); 2],
            order: Cell::new([2; 2]),
            h: 1.0,
            out: [0.0; SIGNALS],
            unbalance: None,
            from_operating_point: false,
            operating_current: Complex64::ZERO,
            departure: None,
            shaft: shaft
                .map(|(s, generator)| Shaft::new(s, generator, m.inertia_h_s, m.damping_pu)),
            saturation: m.saturation.as_ref().map(|s| Saturation::new(s, &w)),
            signal_names: m.all_signals(),
            induction: None,
            reduced: Cell::new(None),
            eval: Cell::new(None),
        };
        // The operating point of the model: the source of the phasor
        // solution, and the state at t = 0 of a run that does not start
        // from one.
        let o = m.initial_operating_point();
        let v = Complex64::from_polar(o.voltage_pu, o.angle_deg.to_radians());
        let power = Complex64::new(o.active_power_mw, o.reactive_power_mvar) / m.rated_power_mva;
        let i = (power / v).conj();
        machine.internal =
            (v + machine.subtransient_impedance(omega0) * i) * (v_ll / 3.0_f64.sqrt());
        machine.operating_current = i;
        machine.initialize(v, i);
        machine
    }

    /// An induction machine (format 0.20): the element of a synchronous
    /// machine in the frame of the rotor, with one short-circuited winding
    /// on each axis (`model::InductionMachine::windings`), no field voltage
    /// and the load torque in place of the mechanical torque. `signal` is
    /// that of the load torque. It starts at its initial slip without flux,
    /// which the steady state replaces.
    pub fn induction(m: &model::InductionMachine, bus: [Node; 3], signal: Option<usize>) -> Self {
        let w = m.windings();
        let omega0 = 2.0 * PI * m.frequency_hz;
        let v_ll = m.rated_voltage_kv * 1e3;
        let s = m.rated_power_mva * 1e6;
        let z_base = v_ll * v_ll / s;
        let zero = match m.neutral {
            model::MachineNeutral::Grounded {
                resistance_ohm,
                inductance_h,
            } => Some((
                w.resistance_pu + 3.0 * resistance_ohm / z_base,
                w.leakage_pu + 3.0 * omega0 * inductance_h / z_base,
            )),
            model::MachineNeutral::Ungrounded => None,
        };
        let d = Axis::new(&w.d, w.leakage_pu);
        let q = Axis::new(&w.q, w.leakage_pu);
        let mut machine = SynchronousMachine {
            name: m.name.clone(),
            bus,
            omega0,
            v_base: (2.0_f64 / 3.0).sqrt() * v_ll,
            i_base: (2.0_f64 / 3.0).sqrt() * s / v_ll,
            z_base,
            ra: w.resistance_pu,
            x: 0.5 * (d.l_sub + q.l_sub),
            d,
            q,
            field_scale: 0.0,
            inertia_2h: 2.0 * m.inertia_h_s,
            damping: 0.0,
            zero,
            internal: Complex64::ZERO,
            field_voltage: Input::Constant(0.0),
            mechanical_torque: match signal {
                Some(k) => Input::Signal(Followed::new(k)),
                None => Input::Constant(0.0),
            },
            y: [0.0; STATES],
            f_prev: [0.0; STATES],
            saved: ([0.0; STATES], [0.0; STATES], [0.0; SIGNALS]),
            saved_records: (0.0, None),
            guess: [0.0; 2],
            pinned: (f64::NAN, 0.0, 0.0),
            last_change: f64::INFINITY,
            found: [0.0; 2],
            tried: None,
            sensitivity: [[0.0; 2]; 2],
            memory: [Memory::default(); 2],
            order: Cell::new([2; 2]),
            h: 1.0,
            out: [0.0; SIGNALS],
            unbalance: None,
            from_operating_point: false,
            operating_current: Complex64::ZERO,
            departure: None,
            shaft: None,
            saturation: None,
            signal_names: model::InductionMachine::SIGNALS.to_vec(),
            induction: Some(Induction::new(m)),
            reduced: Cell::new(None),
            eval: Cell::new(None),
        };
        machine.initialize_at_rest();
        machine
    }

    /// An induction machine at its initial slip without flux and current.
    fn initialize_at_rest(&mut self) {
        let m = self.induction.as_mut().expect("an induction machine");
        let s = m.initial_slip;
        let w = 1.0 - s;
        // The load torque that a signal gives is not known before the run.
        m.initial_load = m.load.map_or(0.0, |c| c[0] + c[1] * w + c[2] * w * w);
        m.slip = s;
        self.y = [0.0; STATES];
        self.y[W] = w;
        self.f_prev = [0.0; STATES];
        self.f_prev[DELTA] = self.omega0 * (w - 1.0);
        self.internal = Complex64::ZERO;
        self.guess = [0.0; 2];
        self.found = [0.0; 2];
        self.pinned = (f64::NAN, 0.0, 0.0);
        self.memory = [Memory::default(); 2];
        self.eval.set(None);
        self.out = [0.0; SIGNALS];
        self.out[..9].copy_from_slice(&[
            w,
            s,
            0.0,
            m.initial_load,
            0.0,
            0.0,
            0.0,
            0.0,
            m.initial_load,
        ]);
    }

    /// Sets the states of an induction machine to its steady state at the
    /// slip of the phasor solution, with the terminal voltage phasor `v` and
    /// the current phasor `i` out of the machine, per unit. With the angle
    /// 0 of the rotor at t = 0 the dq values are those of the phasors in the
    /// frame at -pi/2, and they turn at the slip frequency: the rotor fluxes
    /// have the derivative j s w0 psi_r. From rr i_r + j s psi_r = 0 and
    /// psi_r = (xm + xlr) i_r - xm i, psi_r = -xm rr i / (rr + j s (xm + xlr)).
    fn initialize_induction(&mut self, v: Complex64, i: Complex64) {
        let m = self.induction.as_mut().expect("an induction machine");
        if m.no_voltage {
            self.initialize_at_rest();
            return;
        }
        let s = m.slip;
        let w = 1.0 - s;
        let theta = -PI / 2.0;
        let frame = Complex64::from_polar(1.0, -theta);
        let (vdq, idq) = (v * frame, i * frame);
        let lr = m.xm + m.xlr;
        let rotor = -m.xm * m.rr * idq / Complex64::new(m.rr, s * lr);
        let rotor_derivative = Complex64::new(0.0, s * self.omega0) * rotor;
        // psi_s = -(xm + xls) i + xm i_r, i_r = (psi_r + xm i) / (xm + xlr).
        let i_r = (rotor + m.xm * idq) / lr;
        let stator = -(m.xm + m.xls) * idq + m.xm * i_r;
        let torque = (stator.conj() * idq).im;
        let power = vdq * idq.conj();
        m.initial_load = match m.load {
            Some(c) => c[0] + c[1] * w + c[2] * w * w,
            None => -torque,
        };
        let initial_load = m.initial_load;
        let signal = m.load.is_none();
        let i_abc = unpark(theta, [-idq.re, -idq.im]);
        let di_abc = unpark(theta, [idq.im, -idq.re]).map(|x| self.omega0 * x);
        self.y = [
            rotor.re, 0.0, rotor.im, 0.0, w, 0.0, i_abc[0], i_abc[1], i_abc[2],
        ];
        self.f_prev = [0.0; STATES];
        self.f_prev[FD] = rotor_derivative.re;
        self.f_prev[Q1] = rotor_derivative.im;
        self.f_prev[DELTA] = self.omega0 * (w - 1.0);
        self.f_prev[IA..].copy_from_slice(&di_abc);
        if signal {
            self.mechanical_torque.set(initial_load);
        }
        self.guess = [idq.re, idq.im];
        self.found = self.guess;
        self.pinned = (f64::NAN, 0.0, 0.0);
        self.memory = [Memory::default(); 2];
        self.eval.set(None);
        self.out = [0.0; SIGNALS];
        self.out[..9].copy_from_slice(&[
            w,
            s,
            -torque,
            initial_load,
            -power.re,
            -power.im,
            vdq.norm(),
            idq.norm(),
            initial_load,
        ]);
    }

    /// ra + j x at the angular frequency `omega`, per unit.
    #[inline]
    fn subtransient_impedance(&self, omega: f64) -> Complex64 {
        Complex64::new(self.ra, self.x * omega / self.omega0)
    }

    /// Positive- and zero-sequence admittances of the phasor solution, in
    /// siemens.
    fn phasor_admittances(&self, omega: f64) -> (Complex64, Complex64) {
        let y1 = (self.subtransient_impedance(omega) * self.z_base).inv();
        let y0 = self.zero.map_or(Complex64::ZERO, |(r, x)| {
            (Complex64::new(r, x * omega / self.omega0) * self.z_base).inv()
        });
        (y1, y0)
    }

    /// True for the frequency of the machine: only there it is a source.
    #[inline]
    fn is_rated(&self, omega: f64) -> bool {
        (omega - self.omega0).abs() <= 1e-9 * self.omega0
    }

    /// Internal voltage of phase `p` of the phasor solution.
    #[inline]
    fn internal_phase(&self, p: usize) -> Complex64 {
        self.internal * Complex64::from_polar(1.0, SHIFT[p])
    }

    /// Sets every state to the balanced steady state at rated speed with
    /// the terminal voltage phasor `v` and the current phasor `i` out of
    /// the machine, both per unit (Kundur, section 3.6).
    fn initialize(&mut self, v: Complex64, i: Complex64) {
        if self.saturation.is_some() {
            self.initialize_saturated(v, i);
            return;
        }
        // The q axis lies along E = V + (ra + j xq) I.
        let e = v + Complex64::new(self.ra, self.q.l_sync) * i;
        let delta = if e.norm() > 1e-12 { e.arg() } else { v.arg() };
        let theta = delta - PI / 2.0;
        let frame = Complex64::from_polar(1.0, -theta);
        let (vdq, idq) = (v * frame, i * frame);
        let (vd, vq, id, iq) = (vdq.re, vdq.im, idq.re, idq.im);
        let psi_d = vq + self.ra * iq;
        let psi_q = -vd - self.ra * id;
        // Without damper currents, psi_d = -l_d i_d + l_ad i_fd.
        let i_fd = (psi_d + self.d.l_sync * id) / self.d.m[0];
        let field_voltage = self.d.m[0] * i_fd;
        let torque = psi_d * iq - psi_q * id;
        let rotor_d = self.d.fluxes([i_fd, 0.0], id);
        let rotor_q = self.q.fluxes([0.0, 0.0], iq);
        // The currents into the machine and their derivatives: the phases
        // of the dq values (-id, -iq) turning at rated speed.
        let i_abc = unpark(theta, [-id, -iq]);
        let di_abc = unpark(theta, [iq, -id]).map(|x| self.omega0 * x);
        self.y = [
            rotor_d[0], rotor_d[1], rotor_q[0], rotor_q[1], 1.0, delta, i_abc[0], i_abc[1],
            i_abc[2],
        ];
        self.f_prev = [0.0; STATES];
        self.f_prev[IA..].copy_from_slice(&di_abc);
        self.field_voltage.set(field_voltage);
        self.mechanical_torque.set(torque);
        self.guess = [id, iq];
        self.found = [id, iq];
        self.pinned = (f64::NAN, 0.0, 0.0);
        self.memory = [Memory::default(); 2];
        self.eval.set(None);
        self.out = [
            1.0,
            delta,
            torque,
            vd * id + vq * iq,
            vq * id - vd * iq,
            vd.hypot(vq),
            vd,
            vq,
            id,
            iq,
            field_voltage,
            field_voltage,
            torque,
            field_voltage,
            torque,
        ];
        if let Some(shaft) = &mut self.shaft {
            shaft.initialize(delta, torque);
        }
    }

    /// `initialize` of a saturated machine (Kundur, section 3.8; the book is
    /// not checked), in closed form: the air-gap flux is |V + (ra + j xl) I|,
    /// its Ks gives the saturated synchronous reactance of the q axis and
    /// with it the q axis, and the field current is psi_ad / (Ks l_ad) + i_d.
    fn initialize_saturated(&mut self, v: Complex64, i: Complex64) {
        let s = self.saturation.as_ref().expect("a saturated machine");
        let air_gap = (v + Complex64::new(self.ra, s.leakage) * i).norm();
        let (ks, _) = s.factor(air_gap);
        let (d, q) = s.axes(ks);
        let e = v + Complex64::new(self.ra, q.l_sync) * i;
        let delta = if e.norm() > 1e-12 { e.arg() } else { v.arg() };
        let theta = delta - PI / 2.0;
        let frame = Complex64::from_polar(1.0, -theta);
        let (vdq, idq) = (v * frame, i * frame);
        let (vd, vq, id, iq) = (vdq.re, vdq.im, idq.re, idq.im);
        let psi_d = vq + self.ra * iq;
        let psi_q = -vd - self.ra * id;
        // Without damper currents, psi_ad = Ks l_ad (i_fd - i_d).
        let psi_ad = psi_d + s.leakage * id;
        let i_fd = psi_ad / d.m[0] + id;
        // The field voltage on the unsaturated base: 1 pu on the air-gap line.
        let field_voltage = self.d.m[0] * i_fd;
        let torque = psi_d * iq - psi_q * id;
        let rotor_d = d.fluxes([i_fd, 0.0], id);
        let rotor_q = q.fluxes([0.0, 0.0], iq);
        let i_abc = unpark(theta, [-id, -iq]);
        let di_abc = unpark(theta, [iq, -id]).map(|x| self.omega0 * x);
        self.y = [
            rotor_d[0], rotor_d[1], rotor_q[0], rotor_q[1], 1.0, delta, i_abc[0], i_abc[1],
            i_abc[2],
        ];
        self.f_prev = [0.0; STATES];
        self.f_prev[IA..].copy_from_slice(&di_abc);
        self.field_voltage.set(field_voltage);
        self.mechanical_torque.set(torque);
        self.guess = [id, iq];
        self.found = [id, iq];
        self.pinned = (f64::NAN, 0.0, 0.0);
        self.memory = [Memory::default(); 2];
        self.eval.set(None);
        self.out = [
            1.0,
            delta,
            torque,
            vd * id + vq * iq,
            vq * id - vd * iq,
            vd.hypot(vq),
            vd,
            vq,
            id,
            iq,
            field_voltage,
            field_voltage,
            torque,
            field_voltage,
            torque,
        ];
        if let Some(s) = &mut self.saturation {
            s.largest = air_gap;
        }
        if let Some(shaft) = &mut self.shaft {
            shaft.initialize(delta, torque);
        }
    }

    /// What belongs to the stage coefficient `alpha`.
    #[inline]
    fn reduced(&self, alpha: f64) -> Reduced {
        if let Some(r) = self.reduced.get() {
            if r.alpha == alpha {
                return r;
            }
        }
        let kappa = self.omega0 / alpha;
        // (l / w0) (alpha (i - i_start) - c f_prev) = v - e - r i gives
        // i = (kappa (v - e) + l i_bar) / (l + kappa r).
        let branch = |r: f64, l: f64| (kappa / (l + kappa * r), l / (l + kappa * r));
        let (g, h) = branch(self.ra, self.x);
        let (g0, h0) = self.zero.map_or((0.0, 0.0), |(r, x)| branch(r, x));
        let r = Reduced {
            alpha,
            d: self.d.reduced(kappa),
            q: self.q.reduced(kappa),
            g,
            h,
            g0,
            h0,
        };
        self.reduced.set(Some(r));
        r
    }

    #[inline]
    fn slot(stage: &Stage) -> usize {
        usize::from(stage.c != 0.0)
    }

    /// The guess of the dq currents for a stage at time `t`: the one the
    /// iteration of this stage has reached, or the currents of the same
    /// stage of the steps before, continued by a polynomial ([`predict`]).
    #[inline]
    fn guess(&self, t: f64, stage: &Stage) -> Vec2 {
        if self.pinned == (t, stage.alpha, stage.c) {
            return self.guess;
        }
        let slot = Self::slot(stage);
        let mut order = self.order.get();
        let Some((guess, p)) = predict(&self.memory[slot].points, t, self.h, order[slot]) else {
            return self.guess;
        };
        order[slot] = p;
        self.order.set(order);
        guess
    }

    /// Solves the machine equations of a stage at time `t` for the dq
    /// currents `i` (generator convention).
    fn solve(&self, t: f64, stage: &Stage, red: &Reduced, i: Vec2) -> Eval {
        if let Some(e) = self.eval.get() {
            if e.t == t && e.alpha == stage.alpha && e.c == stage.c && e.i == i {
                return e;
            }
        }
        let kappa = self.omega0 / stage.alpha;
        let ca = stage.c / stage.alpha;
        let bar = |k: usize| self.y[k] + ca * self.f_prev[k];
        let field_voltage = self.field_voltage.at(t);
        let mechanical_torque = self.mechanical_torque.at(t);
        if let Some(s) = &self.saturation {
            return self.solve_saturated(s, t, stage, i, field_voltage, mechanical_torque);
        }
        let [id, iq] = i;
        let a_d = mul(
            &red.d.n,
            [bar(FD) + kappa * field_voltage * self.field_scale, bar(D1)],
        );
        let a_q = mul(&red.q.n, [bar(Q1), bar(Q2)]);
        let rotor_d = [a_d[0] - red.d.b[0] * id, a_d[1] - red.d.b[1] * id];
        let rotor_q = [a_q[0] - red.q.b[0] * iq, a_q[1] - red.q.b[1] * iq];
        let (salient_d, salient_q) = (self.d.l_sub - self.x, self.q.l_sub - self.x);
        let pt_d = dot(self.d.k, rotor_d) - salient_d * id;
        let pt_q = dot(self.q.k, rotor_q) - salient_q * iq;
        let torque = pt_d * iq - pt_q * id;
        let mut masses = [0.0; 2 * MASSES];
        // Of an induction machine: the load torque at the speed of the stage.
        let mut mechanical_torque = mechanical_torque;
        let (w, delta) = match (&self.shaft, &self.induction) {
            (None, None) => {
                let inertia = self.inertia_2h * stage.alpha;
                let w = (bar(W) + (mechanical_torque - torque + self.damping) / inertia)
                    / (1.0 + self.damping / inertia);
                (w, bar(DELTA) + kappa * (w - 1.0))
            }
            (_, Some(m)) => {
                let inertia = self.inertia_2h * stage.alpha;
                let (w, load) = m.speed(inertia, bar(W), torque, mechanical_torque);
                mechanical_torque = load;
                (w, bar(DELTA) + kappa * (w - 1.0))
            }
            (Some(shaft), None) => {
                let bar = |k: usize| shaft.y[k] + ca * shaft.f_prev[k];
                masses = shaft.stage(stage.alpha, self.omega0, bar, mechanical_torque, torque);
                let g = shaft.generator;
                (masses[g], masses[MASSES + g])
            }
        };
        let theta = self.omega0 * t + delta - PI / 2.0;
        let sc = sin_cos_phases(theta);
        // d(psi~)/dt / w0: the rotor fluxes by the stage formula, and the dq
        // currents from the phase currents of the stage, -i in the rotor
        // frame, whose derivative the stage formula gives in the phases.
        let before = park_sc(sc, [bar(IA), bar(IA + 1), bar(IA + 2)]);
        let did = (id + before[0]) / kappa + w * iq;
        let diq = (iq + before[1]) / kappa - w * id;
        let f_d =
            (dot(self.d.k, [rotor_d[0] - bar(FD), rotor_d[1] - bar(D1)])) / kappa - salient_d * did;
        let f_q =
            (dot(self.q.k, [rotor_q[0] - bar(Q1), rotor_q[1] - bar(Q2)])) / kappa - salient_q * diq;
        let e = Eval {
            t,
            alpha: stage.alpha,
            c: stage.c,
            i,
            y: [rotor_d[0], rotor_d[1], rotor_q[0], rotor_q[1], w, delta],
            torque,
            sc,
            field_voltage,
            mechanical_torque,
            e: unpark_sc(sc, [f_d - w * pt_q, f_q + w * pt_d]),
            shaft: masses,
            air_gap: 0.0,
            field_current: 0.0,
        };
        self.eval.set(Some(e));
        e
    }

    /// The speed and the angle of a stage (of the rigid rotor or the
    /// generator mass of the shaft) for the electrical torque `torque`, and
    /// the states of the shaft.
    fn swing(
        &self,
        stage: &Stage,
        mechanical_torque: f64,
        torque: f64,
    ) -> (f64, f64, [f64; 2 * MASSES]) {
        let kappa = self.omega0 / stage.alpha;
        let ca = stage.c / stage.alpha;
        let bar = |k: usize| self.y[k] + ca * self.f_prev[k];
        let mut masses = [0.0; 2 * MASSES];
        let (w, delta) = match &self.shaft {
            None => {
                let inertia = self.inertia_2h * stage.alpha;
                let w = (bar(W) + (mechanical_torque - torque + self.damping) / inertia)
                    / (1.0 + self.damping / inertia);
                (w, bar(DELTA) + kappa * (w - 1.0))
            }
            Some(shaft) => {
                let bar = |k: usize| shaft.y[k] + ca * shaft.f_prev[k];
                masses = shaft.stage(stage.alpha, self.omega0, bar, mechanical_torque, torque);
                let g = shaft.generator;
                (masses[g], masses[MASSES + g])
            }
        };
        (w, delta, masses)
    }

    /// `solve` of a saturated machine: the air-gap flux of the stage first
    /// (`Saturation::stage`), then the rotor as in `solve` with the axes it
    /// saturates, and d(psi~)/dt by the chain rule.
    fn solve_saturated(
        &self,
        s: &Saturation,
        t: f64,
        stage: &Stage,
        i: Vec2,
        field_voltage: f64,
        mechanical_torque: f64,
    ) -> Eval {
        let kappa = self.omega0 / stage.alpha;
        let ca = stage.c / stage.alpha;
        let bar = |k: usize| self.y[k] + ca * self.f_prev[k];
        let [id, iq] = i;
        let known = [
            [bar(FD) + kappa * field_voltage * self.field_scale, bar(D1)],
            [bar(Q1), bar(Q2)],
        ];
        let a = s.stage(kappa, known, i);
        // psi~ = psi_s + x i_s = psi_a + (x - l_l) i_s.
        let extra = self.x - s.leakage;
        let pt_d = a.psi_ad + extra * id;
        let pt_q = a.psi_aq + extra * iq;
        let torque = pt_d * iq - pt_q * id;
        let (w, delta, masses) = self.swing(stage, mechanical_torque, torque);
        let theta = self.omega0 * t + delta - PI / 2.0;
        let sc = sin_cos_phases(theta);
        let before = park_sc(sc, [bar(IA), bar(IA + 1), bar(IA + 2)]);
        let did = (id + before[0]) / kappa + w * iq;
        let diq = (iq + before[1]) / kappa - w * id;
        let dr = [
            [
                (a.rotor_d[0] - bar(FD)) / kappa,
                (a.rotor_d[1] - bar(D1)) / kappa,
            ],
            [
                (a.rotor_q[0] - bar(Q1)) / kappa,
                (a.rotor_q[1] - bar(Q2)) / kappa,
            ],
        ];
        let [da_d, da_q] = s.derivatives(&a, dr, [did, diq]);
        let f_d = da_d + extra * did;
        let f_q = da_q + extra * diq;
        let e = Eval {
            t,
            alpha: stage.alpha,
            c: stage.c,
            i,
            y: [
                a.rotor_d[0],
                a.rotor_d[1],
                a.rotor_q[0],
                a.rotor_q[1],
                w,
                delta,
            ],
            torque,
            sc,
            field_voltage,
            mechanical_torque,
            e: unpark_sc(sc, [f_d - w * pt_q, f_q + w * pt_d]),
            shaft: masses,
            air_gap: a.psi_ad.hypot(a.psi_aq),
            field_current: a.d.currents(a.rotor_d, id)[0],
        };
        self.eval.set(Some(e));
        e
    }

    /// The phase voltages in per unit.
    #[inline]
    fn voltages(&self, x: &[f64]) -> [f64; 3] {
        self.bus.map(|n| volt(x, n) / self.v_base)
    }

    /// The current sources of the phases, per unit: what the currents of a
    /// stage are besides g (v - mean v) + g0 mean v.
    #[inline]
    fn sources(&self, red: &Reduced, e: &Eval, stage: &Stage) -> [f64; 3] {
        let ca = stage.c / stage.alpha;
        let bar = [0, 1, 2].map(|p| self.y[IA + p] + ca * self.f_prev[IA + p]);
        let zero = mean(bar);
        [0, 1, 2].map(|p| red.h * (bar[p] - zero) + red.h0 * zero - red.g * e.e[p])
    }

    /// The phase currents into the machine in the solution `x`, per unit.
    #[inline]
    fn currents(&self, red: &Reduced, e: &Eval, stage: &Stage, x: &[f64]) -> [f64; 3] {
        let v = self.voltages(x);
        let zero = mean(v);
        let j = self.sources(red, e, stage);
        [0, 1, 2].map(|p| red.g * (v[p] - zero) + red.g0 * zero + j[p])
    }
}

/// Adds y1 (I - 1/3) + y0 / 3 between the phases and gnd.
fn stamp_sequences<T: crate::linalg::Scalar>(m: &mut dyn Stamp<T>, bus: &[Node; 3], y1: T, y0: T) {
    let mutual = (y0 - y1).scale(1.0 / 3.0);
    for j in 0..3 {
        for k in 0..3 {
            let v = if j == k { y1 + mutual } else { mutual };
            super::add(m, bus[j], bus[k], v);
        }
    }
}

impl Element for SynchronousMachine {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.h = stages.time_step_s;
        for input in [&mut self.field_voltage, &mut self.mechanical_torque] {
            if let Input::Signal(f) = input {
                f.prepare(stages);
            }
        }
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let red = self.reduced(alpha);
        stamp_sequences(m, &self.bus, red.g / self.z_base, red.g0 / self.z_base);
    }
    fn structure(&self, m: &mut dyn Stamp) {
        stamp_sequences(m, &self.bus, 2.0, 1.0);
    }
    both_rhs! {
        fn rhs(&self, t, stage, b) {
            let red = self.reduced(stage.alpha);
            let e = self.solve(t, stage, &red, self.guess(t, stage));
            let j = self.sources(&red, &e, stage);
            for p in 0..3 {
                inject(b, self.bus[p], None, self.i_base * j[p]);
            }
        }
    }
    fn current(&self, k: usize, t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let red = self.reduced(stage.alpha);
        let e = self.solve(t, stage, &red, self.guess(t, stage));
        self.i_base * self.currents(&red, &e, stage, x)[k]
    }
    fn has_operating_point(&self) -> bool {
        true
    }
    fn forget_operating_point(&mut self) {
        self.pinned = (f64::NAN, 0.0, 0.0);
        self.sensitivity = [[0.0; 2]; 2];
    }
    fn update_operating_point(&mut self, t: f64, stage: &Stage, x: &[f64]) -> OperatingPoint {
        let guess = self.guess(t, stage);
        let key = (t, stage.alpha, stage.c);
        if self.pinned != key {
            // The guess now belongs to this stage.
            self.pinned = key;
            self.guess = guess;
            self.last_change = f64::INFINITY;
            self.tried = None;
        }
        let red = self.reduced(stage.alpha);
        let e = self.solve(t, stage, &red, guess);
        let i = park_sc(e.sc, self.currents(&red, &e, stage, x));
        let found = [-i[0], -i[1]];
        self.found = found;
        let residual = [found[0] - guess[0], found[1] - guess[1]];
        let change = residual[0].abs().max(residual[1].abs());
        // What the last move of the guess did to the solution corrects the
        // estimate of the sensitivity (when the move is above rounding).
        if let Some((x0, f0)) = self.tried {
            let dx = [guess[0] - x0[0], guess[1] - x0[1]];
            let df = [found[0] - f0[0], found[1] - f0[1]];
            let norm = dot(dx, dx);
            if norm > LEARN * LEARN {
                let predicted = mul(&self.sensitivity, dx);
                for (r, row) in self.sensitivity.iter_mut().enumerate() {
                    let miss = (df[r] - predicted[r]) / norm;
                    row[0] += miss * dx[0];
                    row[1] += miss * dx[1];
                }
            }
        }
        let stalled = change < STALL && change >= 0.5 * self.last_change;
        let kappa = self.omega0 / stage.alpha;
        if change <= TOLERANCE.min(VOLTAGE_TOLERANCE * kappa / self.x) || stalled {
            return OperatingPoint::Consistent;
        }
        if change > self.last_change {
            // The estimate misled: start again from plain substitution.
            self.sensitivity = [[0.0; 2]; 2];
        }
        // The solution is found + B (next - guess) to first order; the next
        // guess is where it equals the guess: (1 - B) (next - guess) =
        // found - guess. Without an estimate (B = 0) it is `found`.
        let b = &self.sensitivity;
        let m = [[1.0 - b[0][0], -b[0][1]], [-b[1][0], 1.0 - b[1][1]]];
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        let step = if det > 0.25 {
            mul(&inverse(&m), residual)
        } else {
            self.sensitivity = [[0.0; 2]; 2];
            residual
        };
        self.tried = Some((guess, found));
        self.last_change = change;
        self.guess = [guess[0] + step[0], guess[1] + step[1]];
        OperatingPoint::RhsChanged
    }
    fn has_states(&self) -> bool {
        true
    }
    /// The phase currents of the stator.
    fn starts(&self, give: &mut dyn FnMut(bool, f64, f64)) {
        for k in 0..STATES - IA {
            let (start, f_prev) = (self.y[IA + k], self.f_prev[IA + k]);
            give(true, self.i_base * start, self.i_base * f_prev);
        }
    }
    fn states(&self, stage: &Stage, x: &[f64], give: &mut dyn FnMut(State)) {
        // As in `advance`.
        let red = self.reduced(stage.alpha);
        let e = self.solve(self.pinned.0, stage, &red, self.guess);
        let i = self.currents(&red, &e, stage, x);
        for (k, end) in i.into_iter().enumerate() {
            let (start, f_prev) = (self.y[IA + k], self.f_prev[IA + k]);
            give(State {
                is_current: true,
                start: self.i_base * start,
                end: self.i_base * end,
                f_prev: self.i_base * f_prev,
                f: self.i_base * (stage.alpha * (end - start) - stage.c * f_prev),
            });
        }
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        // `update_operating_point` precedes every `advance`: the guess and
        // its time are those of this stage.
        let t = self.pinned.0;
        let red = self.reduced(stage.alpha);
        let e = self.solve(t, stage, &red, self.guess);
        let i = self.currents(&red, &e, stage, x);
        let ca = stage.c / stage.alpha;
        let mut y = [0.0; STATES];
        y[..6].copy_from_slice(&e.y);
        y[IA..].copy_from_slice(&i);
        for k in 0..STATES {
            self.f_prev[k] = stage.alpha * (y[k] - self.y[k] - ca * self.f_prev[k]);
        }
        if stage.commit {
            self.y = y;
        }
        if let Some(shaft) = &mut self.shaft {
            for k in 0..2 * MASSES {
                shaft.f_prev[k] = stage.alpha * (e.shaft[k] - shaft.y[k] - ca * shaft.f_prev[k]);
            }
            if stage.commit {
                shaft.y = e.shaft;
                if !stage.is_initial() {
                    shaft.record(&e.shaft);
                }
            }
        }
        // The signals belong to grid points: not to the stages of negligible
        // length at t = 0+, where they keep the values of the initial state.
        let grid_point = stage.commit && !stage.is_initial();
        let [vd, vq] = if grid_point && self.induction.is_some() {
            park_sc(e.sc, self.voltages(x))
        } else {
            [0.0; 2]
        };
        if let Some(m) = self.induction.as_mut().filter(|_| grid_point) {
            let [id, iq] = e.i;
            let w = y[W];
            if w < -REVERSED_SPEED && m.reversed.is_none() {
                m.reversed = Some(t);
            }
            self.out[..9].copy_from_slice(&[
                w,
                1.0 - w,
                -e.torque,
                e.mechanical_torque,
                -(vd * id + vq * iq),
                -(vq * id - vd * iq),
                vd.hypot(vq),
                id.hypot(iq),
                m.initial_load,
            ]);
        } else if stage.commit && !stage.is_initial() {
            let [vd, vq] = park_sc(e.sc, self.voltages(x));
            let [id, iq] = e.i;
            let i_fd = if self.saturation.is_some() {
                e.field_current
            } else {
                self.d.currents([y[FD], y[D1]], id)[0]
            };
            if let Some(s) = &mut self.saturation {
                s.largest = s.largest.max(e.air_gap);
            }
            self.out[..13].copy_from_slice(&[
                y[W],
                y[DELTA],
                e.torque,
                vd * id + vq * iq,
                vq * id - vd * iq,
                vd.hypot(vq),
                vd,
                vq,
                id,
                iq,
                self.d.m[0] * i_fd,
                e.field_voltage,
                e.mechanical_torque,
            ]);
        }
        let points = &mut self.memory[Self::slot(stage)].points;
        if points[0].is_none_or(|(last, _)| t != last) {
            points.rotate_right(1);
        }
        points[0] = Some((t, self.found));
        self.eval.set(None);
    }
    fn reads_signals(&self) -> bool {
        matches!(self.field_voltage, Input::Signal(_))
            || matches!(self.mechanical_torque, Input::Signal(_))
    }
    fn signal_indices(&self, out: &mut Vec<usize>) -> bool {
        for input in [&self.field_voltage, &self.mechanical_torque] {
            if let Input::Signal(f) = input {
                out.push(f.signal);
            }
        }
        true
    }
    fn read_signals(&mut self, signals: &[f64]) -> SignalResponse {
        let mut changed = false;
        for input in [&mut self.field_voltage, &mut self.mechanical_torque] {
            if let Input::Signal(f) = input {
                changed |= f.follow(signals);
            }
        }
        self.eval.set(None);
        if changed {
            SignalResponse::ValueChanged
        } else {
            SignalResponse::Unchanged
        }
    }
    fn signal_names(&self) -> Vec<String> {
        self.signal_names.iter().map(|s| s.to_string()).collect()
    }
    fn signal(&self, k: usize) -> f64 {
        match &self.shaft {
            Some(shaft) if k >= SIGNALS => shaft.out[k - SIGNALS],
            _ => self.out[k],
        }
    }
    fn save(&mut self) {
        self.saved = (self.y, self.f_prev, self.out);
        self.saved_records = (
            self.saturation.as_ref().map_or(0.0, |s| s.largest),
            self.induction.as_ref().and_then(|m| m.reversed),
        );
        if let Some(shaft) = &mut self.shaft {
            shaft.saved = (shaft.y, shaft.f_prev, shaft.out);
        }
    }
    fn keep_share(&mut self, share: f64) {
        all_part_way(&self.saved.0, &mut self.y, share);
        if let Some(shaft) = &mut self.shaft {
            all_part_way(&shaft.saved.0, &mut shaft.y, share);
        }
    }
    fn share_of_current(&self, k: usize, i: f64, share: f64) -> f64 {
        part_way(self.i_base * self.y[IA + k], i, share)
    }
    fn restore(&mut self) {
        (self.y, self.f_prev, self.out) = self.saved;
        if let Some(s) = &mut self.saturation {
            s.largest = self.saved_records.0;
        }
        if let Some(m) = &mut self.induction {
            m.reversed = self.saved_records.1;
        }
        if let Some(shaft) = &mut self.shaft {
            (shaft.y, shaft.f_prev, shaft.out) = shaft.saved;
        }
        self.eval.set(None);
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let (y1, y0) = self.phasor_admittances(omega);
        stamp_sequences(m, &self.bus, y1, y0);
    }
    fn rhs_phasor(&self, omega: f64, b: &mut [Complex64]) {
        if !self.is_rated(omega) {
            return;
        }
        let (y1, _) = self.phasor_admittances(omega);
        for p in 0..3 {
            inject(b, self.bus[p], None, -y1 * self.internal_phase(p));
        }
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let (y1, y0) = self.phasor_admittances(omega);
        let v = self.bus.map(|n| phasor(x, n));
        let mean = (v[0] + v[1] + v[2]) / 3.0;
        let source = if self.is_rated(omega) {
            y1 * self.internal_phase(k)
        } else {
            Complex64::ZERO
        };
        y1 * (v[k] - mean) + y0 * mean - source
    }
    fn has_phasor_operating_point(&self) -> bool {
        self.induction.is_some()
    }
    /// Of an induction machine: the slip that balances the torques at the
    /// positive-sequence voltage V of the solution, and the voltage behind
    /// rs + j x' that draws the current of the equivalent circuit at that
    /// slip, E = V - (rs + j x') V / Z(s). The matrix stays; the solution
    /// is repeated until E no longer moves. The first solution (E = 0)
    /// gives V at the slip of its voltage (or at slip 0 when the load
    /// exceeds what that voltage holds); from the second on, the response of
    /// the network V = a + b E, with b from the last two solutions (secant),
    /// joins the equivalent circuit in the balance of the torques. Plain
    /// substitution of V would need some hundred solutions on a weak network
    /// and can settle at the largest torque from E = 0.
    fn update_phasor(&mut self, omega: f64, x: &[Complex64]) -> OperatingPoint {
        if self.induction.is_none() || !self.is_rated(omega) {
            return OperatingPoint::Consistent;
        }
        let v = self.bus.map(|n| phasor(x, n));
        let a = Complex64::from_polar(1.0, 2.0 * PI / 3.0);
        let rms = self.v_base / std::f64::consts::SQRT_2;
        let positive = (v[0] + a * v[1] + a * a * v[2]) / (3.0 * rms);
        let branch = Complex64::new(self.ra, self.x);
        let used = self.internal / rms;
        let m = self.induction.as_mut().expect("an induction machine");
        m.phasor_solutions += 1;
        if let Some((e0, v0)) = m.last {
            let moved = used - e0;
            if moved.norm() > 1e-9 * used.norm().max(1e-3) {
                m.response = Some((positive - v0) / moved);
            }
        }
        m.last = Some((used, positive));
        m.no_slip = None;
        // The short-circuit current of the network at the terminals: with
        // V = a + b E, Voc = a / (1 - b) and Zth = b (rs + j x') / (1 - b).
        let unsupplied = m.response.is_some_and(|b| {
            let z = (b * branch).norm();
            z > 0.0 && (positive - b * used).norm() / z < NO_SUPPLY / m.impedance(0.0).norm()
        });
        let behind = m
            .response
            .filter(|_| !m.plain)
            .and_then(|b| m.behind(positive - b * used, b, branch));
        let secant = behind.is_some();
        let internal = if positive.norm() <= NO_VOLTAGE || unsupplied {
            m.no_voltage = true;
            m.slip = m.initial_slip;
            Complex64::ZERO
        } else if let Some((s, e, failed)) = behind {
            m.no_voltage = false;
            m.slip = s;
            if let (Some([least, largest]), Some(load)) = (failed, m.load) {
                m.no_slip = Some([positive.norm(), least, largest, load.iter().sum()]);
            }
            e
        } else {
            m.no_voltage = false;
            m.slip = match m.load {
                None => m.initial_slip,
                Some(load) => match m.steady_slip(positive.norm(), load) {
                    Ok(s) => s,
                    // The first solution (E = 0) probes at slip 0; later
                    // ones stay at the largest torque, where the steady
                    // state ends with E331 when the load still exceeds it.
                    Err(_) if m.phasor_solutions == 1 => 0.0,
                    Err((s, [least, largest])) => {
                        m.no_slip = Some([positive.norm(), least, largest, load.iter().sum()]);
                        s
                    }
                },
            };
            positive - branch * positive / m.impedance(m.slip)
        };
        let change = (internal - used).norm();
        if secant && m.last_secant && change > m.last_change {
            m.plain = true;
        }
        m.last_change = change;
        m.last_secant = secant;
        self.internal = internal * rms;
        let tolerance = if m.no_slip.is_some() {
            NO_SLIP_TOLERANCE
        } else {
            PHASOR_TOLERANCE
        };
        if change <= tolerance {
            OperatingPoint::Consistent
        } else {
            OperatingPoint::RhsChanged
        }
    }
    fn iterates_slip(&self) -> bool {
        self.induction.is_some()
    }
    fn phasor_failure(&self) -> Option<SimError> {
        let m = self.induction.as_ref()?;
        let [voltage, least, largest, load] = m.no_slip?;
        Some(SimError::NoSlip {
            component: self.name.clone(),
            voltage_pu: voltage,
            least_torque_pu: least,
            largest_torque_pu: largest,
            load_torque_pu: load,
        })
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let v = self.bus.map(|n| phasor(x, n));
        let i = [0, 1, 2].map(|k| self.current_phasor(k, omega, x));
        let a = Complex64::from_polar(1.0, 2.0 * PI / 3.0);
        // Zero, positive and negative sequence.
        let sequences = |x: &[Complex64; 3]| {
            [
                (x[0] + x[1] + x[2]) / 3.0,
                (x[0] + a * x[1] + a * a * x[2]) / 3.0,
                (x[0] + a * a * x[1] + a * x[2]) / 3.0,
            ]
        };
        // Rms values of the bases.
        let (v_base, i_base) = (
            self.v_base / std::f64::consts::SQRT_2,
            self.i_base / std::f64::consts::SQRT_2,
        );
        let (vs, is) = (sequences(&v), sequences(&i));
        if self.from_operating_point {
            // The rotor, Efd and Tm stay those of the operating point
            // (`new`); the guess of the dq currents follows the stator.
            let frame = Complex64::from_polar(1.0, PI / 2.0 - self.y[DELTA]);
            let idq = -is[1] / i_base * frame;
            self.guess = [idq.re, idq.im];
            self.found = self.guess;
            self.pinned = (f64::NAN, 0.0, 0.0);
            self.memory = [Memory::default(); 2];
            self.eval.set(None);
            let departure = (0..3).map(|p| {
                let at_point = self.operating_current * Complex64::from_polar(1.0, SHIFT[p]);
                (-i[p] / i_base - at_point).norm()
            });
            self.departure = Some(departure.fold(0.0, f64::max));
        } else if self.induction.is_some() {
            self.initialize_induction(vs[1] / v_base, -is[1] / i_base);
        } else {
            self.initialize(vs[1] / v_base, -is[1] / i_base);
        }
        // The branch ra, x is linear: its currents start on their phasors,
        // whatever their sequences.
        for p in 0..3 {
            let phase = i[p] / i_base;
            self.y[IA + p] = phase.re;
            self.f_prev[IA + p] = (Complex64::new(0.0, omega) * phase).re;
        }
        self.unbalance = Some(
            ((vs[0].norm() + vs[2].norm()) / v_base).max((is[0].norm() + is[2].norm()) / i_base),
        );
    }
    fn operating_point_departure(&self) -> Option<f64> {
        self.departure
    }
    fn run_warning(&self) -> Option<Diagnostic> {
        if let Some(m) = &self.induction {
            let t = m.reversed?;
            return Some(Diagnostic::warning(
                "W331",
                self.name.clone(),
                format!(
                    "the speed of \"{}\" fell below -{REVERSED_SPEED} pu at t = {t:e} s: the \
                     rotor turned backwards",
                    self.name
                ),
                "The load torque exceeded the electrical torque at standstill. A load torque \
                 that does not depend on the speed (constant_pu) also drives the rotor backwards \
                 at standstill, which a real load (a lift, a hoist) may do but a fan or a pump \
                 does not: give the load torque that the load has at each speed (linear_pu, \
                 quadratic_pu), lower it, or check the voltage at the terminals during the \
                 start.",
            ));
        }
        let s = self.saturation.as_ref()?;
        if s.largest <= s.warn_above {
            return None;
        }
        let last = s.voltage[s.voltage.len() - 1];
        Some(Diagnostic::warning(
            "W282",
            self.name.clone(),
            format!(
                "the air-gap flux of \"{}\" reached {:.4} per unit, beyond {} times the \
                 voltage of the last point of its open-circuit curve ({last})",
                self.name,
                s.largest,
                model::SATURATION_EXTENSION_WARNING
            ),
            "Beyond the last point of open_circuit_curve the field current beyond the air-gap \
             line follows a straight line with its slope at that point, which the data do not \
             support. Add points of the \
             open-circuit curve up to the highest voltage the run reaches (an overvoltage, a \
             load rejection), or check the field voltage and the operating point.",
        ))
    }
    fn steady_state_warning(&self) -> Option<Diagnostic> {
        if let Some(m) = self.induction.as_ref().filter(|m| m.no_voltage) {
            return Some(Diagnostic::warning(
                "W330",
                self.name.clone(),
                format!(
                    "the steady state has no voltage at the terminals of \"{}\": it starts at \
                     initial_slip {} without flux",
                    self.name, m.initial_slip
                ),
                "A machine behind an open breaker has no steady state of its own; it starts at \
                 the speed 1 - initial_slip (1 at standstill) and enters when the breaker \
                 closes. Set initial_slip to the speed it has then, or close the breaker at \
                 t = 0 for a start from the steady state.",
            ));
        }
        let unbalance = self.unbalance.filter(|u| *u > UNBALANCE_WARNING)?;
        Some(Diagnostic::warning(
            "W280",
            self.name.clone(),
            format!(
                "the steady state at the terminals of \"{}\" is unbalanced: negative- and \
                 zero-sequence components of {:.2e} per unit",
                self.name, unbalance
            ),
            "The rotor starts from the positive-sequence voltage and current alone. Its \
             response to the negative sequence (currents of twice the frequency in the rotor) \
             is not part of the phasor solution, which takes the machine as a source behind its \
             subtransient impedance, so the run does not start in its steady state. Run until \
             the transient has decayed, or balance the loads and lines around the machine.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 5e-5;

    type Points = [Option<(f64, Vec2)>; MEMORY];

    /// A polynomial of order `p` in the step index `k`, per unit, a
    /// different one for each of the two axes.
    fn polynomial(p: usize, k: f64) -> Vec2 {
        let x = k / 10.0;
        let mut u = [0.0; 2];
        for j in 0..=p {
            let j_f = j as f64;
            u[0] += (0.5 + 0.1 * j_f) * x.powi(j as i32);
            u[1] -= (0.7 - 0.05 * j_f) * x.powi(j as i32);
        }
        u
    }

    /// Records the solution `u` at the step `k`, as `advance` does.
    fn push(points: &mut Points, k: usize, u: Vec2) {
        points.rotate_right(1);
        points[0] = Some((k as f64 * H, u));
    }

    fn worst(a: Vec2, b: Vec2) -> f64 {
        (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
    }

    #[test]
    fn every_order_continues_its_polynomial_exactly() {
        for p in 0..=MAX_ORDER {
            // The newest first: the steps 7, 6, ... 0.
            let u: Vec<Vec2> = (0..MEMORY).map(|j| polynomial(p, (7 - j) as f64)).collect();
            let guess = extrapolate(&u, p);
            let next = polynomial(p, 8.0);
            assert!(worst(guess, next) < 1e-12, "order {p}: {guess:?} {next:?}");
        }
    }

    #[test]
    fn the_search_finds_the_order_of_a_smooth_sequence() {
        // With eight points an order up to 5 can check itself on the newest two.
        for p in 0..=5 {
            let mut points = Points::default();
            let mut order = 2;
            for k in 0..MEMORY {
                push(&mut points, k, polynomial(p, k as f64));
            }
            let t = MEMORY as f64 * H;
            let (guess, chosen) = predict(&points, t, H, order).unwrap();
            order = chosen;
            let next = polynomial(p, MEMORY as f64);
            assert!(worst(guess, next) < 1e-12, "order {p}: {guess:?} {next:?}");
            assert!(order >= p, "order {p} chosen {order}");
        }
    }

    #[test]
    fn a_jump_lowers_the_order_and_it_recovers() {
        let p = 3;
        let jump = 1.0;
        let at = 20;
        let mut points = Points::default();
        let mut order = 2;
        let mut first_exact_after = None;
        let mut lowest = usize::MAX;
        for k in 0..at + 12 {
            if k >= 8 {
                let (guess, chosen) = predict(&points, k as f64 * H, H, order).unwrap();
                order = chosen;
                let mut truth = polynomial(p, k as f64);
                if k >= at {
                    truth[0] += jump;
                }
                if k < at {
                    assert!(order >= p, "step {k}: order {order}");
                    assert!(worst(guess, truth) < 1e-12);
                } else {
                    lowest = lowest.min(order);
                    if first_exact_after.is_none() && worst(guess, truth) < 1e-12 {
                        first_exact_after = Some(k - at);
                    }
                }
            }
            let mut u = polynomial(p, k as f64);
            if k >= at {
                u[0] += jump;
            }
            push(&mut points, k, u);
        }
        assert!(lowest <= 1, "lowest order after the jump {lowest}");
        // The jump has left the points that the order needs (p + 1) and
        // checks itself against (2 more).
        let after = first_exact_after.expect("the guess never recovered");
        assert!(after <= p + 3, "recovered {after} steps after the jump");
        assert!(order >= p, "order {order}");
    }

    #[test]
    fn noise_does_not_lead_to_a_high_order() {
        // A quadratic with 1e-10 of noise on each value: the order that
        // fits the noise would amplify it past 1e-9 (31 times for order 4).
        let mut seed = 12345_u64;
        let mut noise = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * 1e-10
        };
        let mut points = Points::default();
        let mut order = 2;
        let mut worst_error = 0.0_f64;
        let mut highest = 0;
        for k in 0..400 {
            if k >= MEMORY {
                let (guess, chosen) = predict(&points, k as f64 * H, H, order).unwrap();
                order = chosen;
                highest = highest.max(order);
                worst_error = worst_error.max(worst(guess, polynomial(2, k as f64)));
            }
            let mut u = polynomial(2, k as f64);
            u[0] += noise();
            u[1] += noise();
            push(&mut points, k, u);
        }
        println!("highest order {highest}, worst error {worst_error:e}");
        assert!(highest <= 3, "order {highest}");
        assert!(worst_error < 1e-9, "{worst_error:e}");
    }

    #[test]
    fn points_that_are_not_one_step_apart_give_a_low_order() {
        let mut points = Points::default();
        for k in 0..MEMORY {
            push(&mut points, k, polynomial(5, k as f64));
        }
        // A smooth sequence takes the highest order.
        let t = MEMORY as f64 * H;
        let (_, full) = predict(&points, t, H, 2).unwrap();
        assert_eq!(full, 5);
        // An event leaves a gap: the point three before the newest is half
        // a step off, so only the newest three are in a chain.
        let mut gap = points;
        gap[3] = gap[3].map(|(t, u)| (t + 0.5 * H, u));
        let (guess, order) = predict(&gap, t, H, 5).unwrap();
        assert_eq!(order, 0);
        assert_eq!(guess, polynomial(5, 7.0));
        // Two points in a chain make a line, one point a hold.
        gap[2] = gap[2].map(|(t, u)| (t + 0.5 * H, u));
        let (guess, order) = predict(&gap, t, H, 5).unwrap();
        assert_eq!(order, 1);
        let [a, b] = [polynomial(5, 7.0), polynomial(5, 6.0)];
        assert!(worst(guess, [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]]) < 1e-15);
        gap[1] = gap[1].map(|(t, u)| (t + 0.5 * H, u));
        assert_eq!(predict(&gap, t, H, 5).unwrap().0, polynomial(5, 7.0));
        // The step the guess is for is not one after the newest: hold the
        // newest, and keep the order the last guess used.
        let (guess, order) = predict(&points, t + 3.0 * H, H, 4).unwrap();
        assert_eq!((guess, order), (polynomial(5, 7.0), 4));
        // Without any point there is no guess.
        assert!(predict(&Points::default(), t, H, 2).is_none());
    }

    #[test]
    fn a_share_of_a_part_is_kept_of_the_machine_and_its_shaft() {
        // From y0 to y1 over the longer part: y0 + share (y1 - y0) is kept of
        // every state, of the windings and of the masses of the shaft.
        let catalog = model::component_catalog();
        let info = catalog
            .iter()
            .find(|c| c.type_name == "synchronous_machine");
        let mut example = info.unwrap().example.clone();
        example.as_object_mut().unwrap().remove("type");
        let m: model::SynchronousMachine = serde_json::from_value(example).unwrap();
        let shaft: model::Shaft = serde_json::from_value(serde_json::json!({
            "masses": [{"inertia_h_s": 1.5, "torque_share": 1.0}, {}],
            "stiffness_pu_per_electrical_rad": [50.0],
        }))
        .unwrap();
        let mut machine = SynchronousMachine::new(
            &m,
            [Some(0), Some(1), Some(2)],
            [None; 2],
            Some((&shaft, 1)),
        );
        let (y0, y1) = (
            |k: usize| 1.0 + 0.25 * k as f64,
            |k: usize| 3.0 - 0.5 * k as f64,
        );
        let share = 0.3;
        let set = |machine: &mut SynchronousMachine, y: &dyn Fn(usize) -> f64| {
            let shaft = machine.shaft.as_mut().unwrap();
            let all = machine.y.iter_mut().chain(shaft.y.iter_mut());
            all.enumerate().for_each(|(k, v)| *v = y(k));
        };
        set(&mut machine, &y0);
        machine.save();
        set(&mut machine, &y1);
        machine.keep_share(share);
        let shaft = machine.shaft.as_ref().unwrap();
        for (k, &y) in machine.y.iter().chain(&shaft.y).enumerate() {
            let expected = (1.0 - share) * y0(k) + share * y1(k);
            assert!((y - expected).abs() < 1e-12, "state {k}: {y} {expected}");
        }
    }
}
