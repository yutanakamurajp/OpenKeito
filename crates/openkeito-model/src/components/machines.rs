//! Rotating machines: the synchronous machine and the induction machine in
//! the dq axes of their rotors.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::three_phase::BusRef;
use super::{ComponentInitialization, ComponentSpec, SteadyState};
use crate::catalog::{self, p, ComponentInfo, BUS};
use crate::check::{self, positive, range_error};
use crate::diagnostic::Diagnostic;
use crate::model::{Simulation, GROUND};
use crate::version::FormatVersion;

/// Connection of the star point of the stator winding.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MachineNeutral {
    /// Connected to gnd through an impedance (solidly when both values are
    /// 0, the default). The zero-sequence current flows through
    /// ra + 3 resistance_ohm and x0 + 3 w inductance_h.
    Grounded {
        /// Must be >= 0. Default 0.
        #[serde(default)]
        resistance_ohm: f64,
        /// Must be >= 0. Default 0.
        #[serde(default)]
        inductance_h: f64,
    },
    /// Not connected: the machine carries no zero-sequence current.
    Ungrounded,
}

impl Default for MachineNeutral {
    fn default() -> Self {
        MachineNeutral::Grounded {
            resistance_ohm: 0.0,
            inductance_h: 0.0,
        }
    }
}

/// Operating point at the terminals of a machine at t = 0, as a power flow
/// gives it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineOperatingPoint {
    /// Active power delivered to the bus, in MW (negative for a motor).
    #[serde(default)]
    pub active_power_mw: f64,
    /// Reactive power delivered to the bus, in Mvar.
    #[serde(default)]
    pub reactive_power_mvar: f64,
    /// Magnitude of the terminal voltage, in per unit of rated_voltage_kv.
    /// Must be > 0. Default 1.
    #[serde(default = "one")]
    pub voltage_pu: f64,
    /// Angle of the phase-a terminal voltage phasor (cosine reference), as
    /// a power-flow voltage angle. Default 0.
    #[serde(default)]
    pub angle_deg: f64,
}

fn one() -> f64 {
    1.0
}

/// The most masses a shaft may have (its signals have fixed names).
pub const MAX_SHAFT_MASSES: usize = 8;

/// Highest torsional natural frequency times the time step above which
/// W281 is given: the trapezoidal rule shortens a frequency f by about
/// (2 pi f h)^2 / 12, 0.13 % at f h = 0.02.
pub const SHAFT_FREQUENCY_STEP: f64 = 0.02;

/// One mass of a shaft.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShaftMass {
    /// Free text: the turbine section, the generator, the exciter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Inertia constant H of the mass in MW s / MVA of the machine, positive.
    /// Omitted on exactly one mass: the generator rotor, whose inertia
    /// is inertia_h_s of the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia_h_s: Option<f64>,
    /// Part of the mechanical torque that acts on this mass, >= 0. The parts
    /// of all masses add up to 1. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torque_share: Option<f64>,
    /// Self damping D of the mass, in per unit torque per per unit speed
    /// deviation, >= 0. Default 0. Not on the generator mass, whose damping
    /// is damping_pu of the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damping_pu: Option<f64>,
}

/// A shaft of several masses joined by torsional springs (format "0.20"),
/// in the order along the shaft. Mass i moves by
/// 2 H_i d(w_i)/dt = s_i Tm + T_(i-1) - T_i - D_i (w_i - 1) [- Te on the
/// generator], d(theta_i)/dt = w0 (w_i - 1), with the torque of the shaft
/// between masses i and i+1 T_i = K_i (theta_i - theta_(i+1)) +
/// Dm_i (w_i - w_(i+1)); the angles theta are electrical radians.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shaft {
    /// The masses in the order along the shaft, 2 to 8. Exactly one has no
    /// inertia_h_s: the generator rotor.
    pub masses: Vec<ShaftMass>,
    /// Stiffness K of each section of the shaft between two neighbouring
    /// masses (one fewer than the masses), in per unit torque per
    /// electrical radian, > 0.
    pub stiffness_pu_per_electrical_rad: Vec<f64>,
    /// Mutual damping Dm of each section, in per unit torque per per unit
    /// speed difference, >= 0 (one fewer than the masses). Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutual_damping_pu: Option<Vec<f64>>,
}

impl Shaft {
    /// The index of the generator mass: the only one without inertia_h_s.
    pub fn generator(&self) -> Option<usize> {
        let mut found = self
            .masses
            .iter()
            .enumerate()
            .filter(|(_, m)| m.inertia_h_s.is_none());
        match (found.next(), found.next()) {
            (Some((k, _)), None) => Some(k),
            _ => None,
        }
    }

    /// The inertia constants of the masses, with `generator_h_s` for the
    /// generator.
    pub fn inertias(&self, generator_h_s: f64) -> Vec<f64> {
        self.masses
            .iter()
            .map(|m| m.inertia_h_s.unwrap_or(generator_h_s))
            .collect()
    }

    /// The parts of the mechanical torque, mass by mass.
    pub fn shares(&self) -> Vec<f64> {
        self.masses
            .iter()
            .map(|m| m.torque_share.unwrap_or(0.0))
            .collect()
    }

    /// The mutual damping of the sections.
    pub fn mutual_damping(&self) -> Vec<f64> {
        let n = self.masses.len().saturating_sub(1);
        self.mutual_damping_pu
            .clone()
            .unwrap_or_else(|| vec![0.0; n])
    }

    /// The torsional natural frequencies in Hz, ascending, without the
    /// mode of the rigid shaft: f = sqrt(w0 lambda) / (2 pi) for the
    /// eigenvalues lambda of (2H)^-1 K. `None` for a shaft that does not
    /// validate.
    pub fn natural_frequencies_hz(
        &self,
        frequency_hz: f64,
        generator_h_s: f64,
    ) -> Option<Vec<f64>> {
        let n = self.masses.len();
        let h = self.inertias(generator_h_s);
        let k = &self.stiffness_pu_per_electrical_rad;
        let valid = (2..=MAX_SHAFT_MASSES).contains(&n)
            && self.generator().is_some()
            && k.len() == n - 1
            && h.iter().chain(k).all(|v| v.is_finite() && *v > 0.0)
            && frequency_hz.is_finite()
            && frequency_hz > 0.0;
        if !valid {
            return None;
        }
        // M^(-1/2) K M^(-1/2) with M = diag(2 H): symmetric, the same
        // eigenvalues as M^-1 K.
        let mut s = crate::matrix::zeros(n);
        for i in 0..n - 1 {
            s[i][i] += k[i];
            s[i + 1][i + 1] += k[i];
            s[i][i + 1] -= k[i];
            s[i + 1][i] -= k[i];
        }
        let scale: Vec<f64> = h.iter().map(|h| 1.0 / (2.0 * h).sqrt()).collect();
        for i in 0..n {
            for j in 0..n {
                s[i][j] *= scale[i] * scale[j];
            }
        }
        let (mut lambda, _) = crate::matrix::jacobi(&s);
        lambda.sort_by(f64::total_cmp);
        let omega0 = 2.0 * std::f64::consts::PI * frequency_hz;
        // The smallest eigenvalue is that of the rigid shaft (0).
        Some(
            lambda[1..]
                .iter()
                .map(|l| (omega0 * l.max(0.0)).sqrt() / (2.0 * std::f64::consts::PI))
                .collect(),
        )
    }

    /// E283 for each way the shaft of machine `name` at path `p` is not
    /// valid.
    fn check(&self, p: &str, name: &str, d: &mut Vec<Diagnostic>) {
        let p = format!("{p}.shaft");
        let mut error = |path: String, message: String, hint: &str| {
            d.push(Diagnostic::error("E283", path, message, hint.to_string()));
        };
        let n = self.masses.len();
        if !(2..=MAX_SHAFT_MASSES).contains(&n) {
            error(
                format!("{p}.masses"),
                format!("the shaft of \"{name}\" has {n} masses"),
                "A shaft has 2 to 8 masses, in the order along the shaft; one of them, without \
                 inertia_h_s, is the generator rotor. Lump neighbouring masses for a longer \
                 shaft, or omit shaft for a rigid one.",
            );
        }
        let generators = self
            .masses
            .iter()
            .filter(|m| m.inertia_h_s.is_none())
            .count();
        if generators != 1 {
            error(
                format!("{p}.masses"),
                format!(
                    "the shaft of \"{name}\" has {generators} masses without inertia_h_s, not one"
                ),
                "Exactly one mass, the generator rotor, has no inertia_h_s: its inertia is \
                 inertia_h_s of the machine and its damping damping_pu of the machine. Give \
                 every other mass its inertia_h_s.",
            );
        }
        for (k, m) in self.masses.iter().enumerate() {
            let at = format!("{p}.masses[{k}]");
            if let Some(h) = m.inertia_h_s {
                if !positive(h) {
                    error(
                        format!("{at}.inertia_h_s"),
                        format!(
                            "inertia_h_s of mass {} of the shaft of \"{name}\" is {h}",
                            k + 1
                        ),
                        "The inertia constant of a mass must be > 0 s, on the rating of the \
                         machine (rated_power_mva). A table that gives M = 2 H gives twice it.",
                    );
                }
            } else if m.damping_pu.is_some() {
                error(
                    format!("{at}.damping_pu"),
                    format!(
                        "the generator mass of the shaft of \"{name}\" (mass {}) has damping_pu",
                        k + 1
                    ),
                    "The generator mass takes its damping from damping_pu of the machine. Omit \
                     damping_pu on the mass without inertia_h_s.",
                );
            }
            for (field, v) in [
                ("torque_share", m.torque_share),
                ("damping_pu", m.damping_pu),
            ] {
                if let Some(v) = v {
                    if !v.is_finite() || v < 0.0 {
                        error(
                            format!("{at}.{field}"),
                            format!(
                                "{field} of mass {} of the shaft of \"{name}\" is {v}",
                                k + 1
                            ),
                            "Use a finite value >= 0.",
                        );
                    }
                }
            }
        }
        let sections = n.saturating_sub(1);
        let lists = [
            (
                "stiffness_pu_per_electrical_rad",
                Some(&self.stiffness_pu_per_electrical_rad),
                true,
            ),
            ("mutual_damping_pu", self.mutual_damping_pu.as_ref(), false),
        ];
        for (field, values, strictly) in lists {
            let Some(values) = values else { continue };
            if values.len() != sections {
                error(
                    format!("{p}.{field}"),
                    format!(
                        "the shaft of \"{name}\" has {n} masses and {} values of {field}",
                        values.len()
                    ),
                    "Give one value per section of the shaft between two neighbouring masses, in \
                     the order of the masses: one fewer than the masses.",
                );
            }
            for (k, v) in values.iter().enumerate() {
                let ok = v.is_finite() && (*v > 0.0 || (!strictly && *v == 0.0));
                if !ok {
                    error(
                        format!("{p}.{field}[{k}]"),
                        format!("{field}[{k}] of the shaft of \"{name}\" is {v}"),
                        if strictly {
                            "The stiffness of a section must be > 0, in per unit torque (on \
                             rated_power_mva) per electrical radian: a value per mechanical \
                             radian is divided by the number of pole pairs."
                        } else {
                            "Use a finite value >= 0."
                        },
                    );
                }
            }
        }
        let total: f64 = self.shares().iter().sum();
        if total.is_finite() && (total - 1.0).abs() > 1e-9 {
            error(
                format!("{p}.masses"),
                format!("the torque shares of the shaft of \"{name}\" add up to {total}, not 1"),
                "torque_share is the part of the mechanical torque on each mass (the turbine \
                 sections; 0 when omitted); the parts add up to 1 within 1e-9.",
            );
        }
    }
}

/// How the q axis of a machine with `saturation` saturates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SaturationQAxis {
    /// L_aq is reduced by the same factor as L_ad (a round rotor: the iron
    /// of both axes carries the air-gap flux).
    Same,
    /// L_aq is not reduced (a salient-pole machine: the q-axis path is
    /// mostly air).
    None,
}

/// Air-gap flux above which W282 is given, as a multiple of the voltage
/// of the last point of the open-circuit curve: beyond it the run uses the
/// extension of the last segment.
pub const SATURATION_EXTENSION_WARNING: f64 = 1.2;

/// Distance of the first point of an open-circuit curve from the air-gap
/// line (field current = voltage) within which it counts as on it.
pub const AIR_GAP_LINE_TOLERANCE: f64 = 1e-9;

/// Magnetic saturation of a synchronous machine (format "0.20"): the
/// magnetizing inductances L_ad (and, with `q_axis` "same", L_aq) are
/// multiplied by Ks = psi_at / (psi_at + psi_I(psi_at)), where psi_at is the
/// magnitude of the air-gap flux (behind the leakage reactance of the
/// stator) and psi_I(V) = i_fd(V) - V the field current beyond the air-gap
/// line that the open-circuit curve needs at the voltage V. Between the
/// points, r = psi_I / V follows a monotone cubic through them
/// (`saturation_cubic`), so that the slope of Ks is continuous.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineSaturation {
    /// The open-circuit curve at rated speed: points [field current, terminal
    /// voltage] in per unit (field current 1 gives 1 per unit on the air-gap
    /// line, as the signal field_current_pu), at least 2, in increasing
    /// voltage. The first point lies on the air-gap line (field current =
    /// voltage within 1e-9). psi_I / V joins the points by a monotone cubic
    /// (Fritsch and Butland), psi_I is 0 below the first point and a
    /// straight line with the slope at the last point beyond the last.
    pub open_circuit_curve: Vec<[f64; 2]>,
    /// "same" or "none" (required): whether L_aq saturates with L_ad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q_axis: Option<SaturationQAxis>,
}

impl MachineSaturation {
    /// psi_I of each point: 0 for the first (on the air-gap line), field
    /// current - voltage for the others.
    pub fn excess(&self) -> Vec<f64> {
        self.open_circuit_curve
            .iter()
            .enumerate()
            .map(|(k, [i, v])| if k == 0 { 0.0 } else { i - v })
            .collect()
    }

    /// E284 for each way the saturation of machine `name` at path `p` is not
    /// valid.
    fn check(&self, p: &str, name: &str, d: &mut Vec<Diagnostic>) {
        let p = format!("{p}.saturation");
        let mut error = |path: String, message: String, hint: &str| {
            d.push(Diagnostic::error("E284", path, message, hint.to_string()));
        };
        if self.q_axis.is_none() {
            error(
                format!("{p}.q_axis"),
                format!("the saturation of \"{name}\" has no q_axis"),
                "Give \"q_axis\": \"same\" for a round rotor (L_aq saturates with L_ad) or \
                 \"none\" for a salient-pole machine (L_aq does not saturate).",
            );
        }
        let curve = &self.open_circuit_curve;
        let at = format!("{p}.open_circuit_curve");
        if curve.len() < 2 {
            error(
                at,
                format!(
                    "the open-circuit curve of \"{name}\" has {} points",
                    curve.len()
                ),
                "Give at least 2 points [field current, voltage] in per unit: the first on the \
                 air-gap line, the others where the curve bends away from it. A curve given by \
                 two saturation factors or by Asat, Bsat and psi_T1 becomes points with \
                 openkeito.dynamics.saturation_curve.",
            );
            return;
        }
        if curve.iter().flatten().any(|v| !v.is_finite()) {
            error(
                at,
                format!("the open-circuit curve of \"{name}\" has a value that is not finite"),
                "Use finite numbers.",
            );
            return;
        }
        let [i0, v0] = curve[0];
        if v0 < 0.0 || (i0 - v0).abs() > AIR_GAP_LINE_TOLERANCE {
            error(
                format!("{at}[0]"),
                format!(
                    "the first point of the open-circuit curve of \"{name}\" is not on the \
                     air-gap line: field current {i0}, voltage {v0}"
                ),
                "The field current is in per unit of the field current that gives 1 per unit \
                 on the air-gap line (the straight line of the unsaturated curve): divide the \
                 measured field currents by that current. Then the first point, below the \
                 knee, has field current = voltage (within 1e-9); start the curve with that \
                 point, for example [0.5, 0.5].",
            );
        }
        let excess = self.excess();
        let mut ordered = true;
        for k in 1..curve.len() {
            let (v_before, v) = (curve[k - 1][1], curve[k][1]);
            if v <= v_before {
                ordered = false;
                error(
                    format!("{at}[{k}]"),
                    format!(
                        "the voltages of the open-circuit curve of \"{name}\" do not increase: \
                         {v_before} then {v}"
                    ),
                    "Give the points in order of increasing voltage, each voltage once.",
                );
            }
        }
        if !ordered {
            return;
        }
        for k in 1..curve.len() {
            let [i, v] = curve[k];
            if excess[k] < excess[k - 1] {
                error(
                    format!("{at}[{k}]"),
                    format!(
                        "the open-circuit curve of \"{name}\" comes closer to the air-gap line \
                         at point {k} (field current {i}, voltage {v}): the field current beyond \
                         the air-gap line falls from {} to {}",
                        excess[k - 1],
                        excess[k]
                    ),
                    "A saturating machine needs more field current beyond the air-gap line as \
                     the voltage rises (field current - voltage does not decrease), and no \
                     point lies left of the air-gap line. Check the order of the pair \
                     [field current, voltage] and the per unit of the field current.",
                );
            } else if excess[k] * curve[k - 1][1] < excess[k - 1] * v * (1.0 - 1e-12) {
                error(
                    format!("{at}[{k}]"),
                    format!(
                        "the saturation factor of \"{name}\" would increase between voltage {} \
                         and {v}: (field current - voltage) / voltage falls from {} to {}",
                        curve[k - 1][1],
                        excess[k - 1] / curve[k - 1][1],
                        excess[k] / v
                    ),
                    "Ks = V / field current must not increase with the voltage V (the machine \
                     must not saturate less at a higher flux), so (field current - voltage) / \
                     voltage must not decrease from point to point: a segment that bends back \
                     towards the air-gap line makes the air-gap flux of a time step ambiguous. \
                     Smooth the curve there, or add points.",
                );
            }
        }
    }
}

/// The monotone cubic of r = psi_I / V through the points of an
/// open-circuit curve (`voltage` increasing, `excess` = psi_I there, 0 at
/// the first point): r at the points (0 at the first) and dr/dV there.
/// The inner slopes are the weighted harmonic means of the neighbouring
/// secants (Fritsch and Butland, 1984; 0 where a secant is 0), the first is
/// 0 (r is 0 below the first point) and the last is the last secant. For r
/// that does not decrease at the points (E284), the cubic does not decrease
/// between them, so Ks = 1 / (1 + r) does not increase with the flux.
pub fn saturation_cubic(voltage: &[f64], excess: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let n = voltage.len();
    let r: Vec<f64> = (0..n)
        .map(|k| {
            if k == 0 || voltage[k] <= 0.0 {
                0.0
            } else {
                excess[k] / voltage[k]
            }
        })
        .collect();
    let secant: Vec<f64> = (0..n - 1)
        .map(|k| (r[k + 1] - r[k]) / (voltage[k + 1] - voltage[k]))
        .collect();
    let mut slope = vec![0.0; n];
    for k in 1..n - 1 {
        let (before, after) = (voltage[k] - voltage[k - 1], voltage[k + 1] - voltage[k]);
        let (s0, s1) = (secant[k - 1], secant[k]);
        if s0 > 0.0 && s1 > 0.0 {
            let (w0, w1) = (2.0 * after + before, after + 2.0 * before);
            slope[k] = (w0 + w1) / (w0 / s0 + w1 / s1);
        }
    }
    slope[n - 1] = secant[n - 2];
    (r, slope)
}

/// r = psi_I / V of `saturation_cubic` at the air-gap flux `psi` and dr/dpsi:
/// 0 below the first point, the cubic between the points, and beyond the
/// last point psi_I on the straight line with its slope there.
pub fn saturation_ratio(voltage: &[f64], r: &[f64], slope: &[f64], psi: f64) -> (f64, f64) {
    let n = voltage.len();
    if psi <= voltage[0] {
        return (0.0, 0.0);
    }
    if psi >= voltage[n - 1] {
        let (v, rv, dv) = (voltage[n - 1], r[n - 1], slope[n - 1]);
        // psi_I = rv v + (rv + v dv) (psi - v).
        let s = rv + v * dv;
        let excess = rv * v + s * (psi - v);
        return (excess / psi, (s * psi - excess) / (psi * psi));
    }
    let k = (1..n).find(|&k| psi <= voltage[k]).unwrap_or(n - 1);
    let h = voltage[k] - voltage[k - 1];
    let t = (psi - voltage[k - 1]) / h;
    let (y0, y1, d0, d1) = (r[k - 1], r[k], h * slope[k - 1], h * slope[k]);
    let (t2, t3) = (t * t, t * t * t);
    let value = (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * d0
        + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * d1;
    let derivative = ((6.0 * t2 - 6.0 * t) * (y0 - y1)
        + (3.0 * t2 - 4.0 * t + 1.0) * d0
        + (3.0 * t2 - 2.0 * t) * d1)
        / h;
    (value, derivative)
}

/// Names of the signals of the masses of a shaft: speed and angle of masses
/// 1 to 8, torque of sections 1 to 7 (between masses k and k + 1).
pub const SHAFT_SPEED_SIGNALS: [&str; MAX_SHAFT_MASSES] = [
    "shaft_speed_1_pu",
    "shaft_speed_2_pu",
    "shaft_speed_3_pu",
    "shaft_speed_4_pu",
    "shaft_speed_5_pu",
    "shaft_speed_6_pu",
    "shaft_speed_7_pu",
    "shaft_speed_8_pu",
];
pub const SHAFT_ANGLE_SIGNALS: [&str; MAX_SHAFT_MASSES] = [
    "shaft_angle_1_rad",
    "shaft_angle_2_rad",
    "shaft_angle_3_rad",
    "shaft_angle_4_rad",
    "shaft_angle_5_rad",
    "shaft_angle_6_rad",
    "shaft_angle_7_rad",
    "shaft_angle_8_rad",
];
pub const SHAFT_TORQUE_SIGNALS: [&str; MAX_SHAFT_MASSES - 1] = [
    "shaft_torque_1_pu",
    "shaft_torque_2_pu",
    "shaft_torque_3_pu",
    "shaft_torque_4_pu",
    "shaft_torque_5_pu",
    "shaft_torque_6_pu",
    "shaft_torque_7_pu",
];

impl Default for MachineOperatingPoint {
    fn default() -> Self {
        MachineOperatingPoint {
            active_power_mw: 0.0,
            reactive_power_mvar: 0.0,
            voltage_pu: 1.0,
            angle_deg: 0.0,
        }
    }
}

/// Synchronous machine in the dq axes of its rotor (Park's equations): on
/// the d axis the field winding and one damper winding, on the q axis two
/// damper windings (model 2.2 of IEEE Std 1110), or one when
/// `xq_transient_pu` and `tq0_transient_s` are omitted (model 2.1, a
/// salient-pole machine). With the swing equation
/// 2 H d(speed)/dt = Tm - Te - D (speed - 1), d(angle)/dt = w0 (speed - 1).
///
/// The parameters are the standard ones, in per unit of the machine ratings
/// (rated_power_mva, rated_voltage_kv), with open-circuit time constants in
/// seconds. Magnetic saturation is not modelled unless `saturation` is
/// given (format "0.20").
///
/// The phase currents I(<name>.a) etc. flow from the bus into the machine,
/// as those of a three_phase_source: a generator has currents opposite to
/// its voltages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SynchronousMachine {
    pub name: String,
    pub bus: BusRef,
    /// Star point of the stator winding. Solidly grounded when omitted.
    #[serde(default)]
    pub neutral: MachineNeutral,
    /// Rated apparent power in MVA: the base of every per-unit value.
    pub rated_power_mva: f64,
    /// Rated line-to-line voltage, rms, in kV.
    pub rated_voltage_kv: f64,
    /// Rated frequency in Hz. Must be > 0.
    pub frequency_hz: f64,
    /// Synchronous reactance of the d axis, Xd.
    pub xd_pu: f64,
    /// Synchronous reactance of the q axis, Xq.
    pub xq_pu: f64,
    /// Transient reactance of the d axis, Xd'.
    pub xd_transient_pu: f64,
    /// Transient reactance of the q axis, Xq'. Omit it together with
    /// tq0_transient_s for a machine with one damper winding on the q axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xq_transient_pu: Option<f64>,
    /// Subtransient reactance of the d axis, Xd''.
    pub xd_subtransient_pu: f64,
    /// Subtransient reactance of the q axis, Xq''.
    pub xq_subtransient_pu: f64,
    /// Leakage reactance of the stator, Xl.
    pub xl_pu: f64,
    /// Resistance of the stator, Ra. Must be >= 0. Default 0.
    #[serde(default)]
    pub ra_pu: f64,
    /// Zero-sequence reactance, X0. Must be > 0. Default xl_pu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x0_pu: Option<f64>,
    /// Open-circuit transient time constant of the d axis, Td0'.
    pub td0_transient_s: f64,
    /// Open-circuit subtransient time constant of the d axis, Td0''.
    pub td0_subtransient_s: f64,
    /// Open-circuit transient time constant of the q axis, Tq0'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tq0_transient_s: Option<f64>,
    /// Open-circuit subtransient time constant of the q axis, Tq0''.
    pub tq0_subtransient_s: f64,
    /// Inertia constant H in MW s / MVA (seconds). Must be > 0.
    pub inertia_h_s: f64,
    /// Damping torque coefficient D, in per unit torque per per unit speed
    /// deviation. Must be >= 0. Default 0.
    #[serde(default)]
    pub damping_pu: f64,
    /// Control signal of the field voltage Efd in per unit: 1 gives rated
    /// voltage at no load and rated speed. Without it the field voltage
    /// keeps its value at t = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_voltage_signal: Option<String>,
    /// Control signal of the mechanical torque Tm in per unit of
    /// rated_power_mva at rated speed, positive for a generator. Without it
    /// the torque keeps its value at t = 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mechanical_torque_signal: Option<String>,
    /// Operating point at the terminals at t = 0. No load at rated voltage
    /// and angle 0 when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operating_point: Option<MachineOperatingPoint>,
    /// A shaft of several masses (format "0.20"): the turbine sections, the
    /// generator rotor and the exciter joined by torsional springs. The
    /// shaft is rigid when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shaft: Option<Shaft>,
    /// Magnetic saturation (format "0.20"): the open-circuit curve and the
    /// saturation of the q axis. Unsaturated when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<MachineSaturation>,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

/// The windings of one axis of the rotor in per unit (reciprocal system,
/// base inductance and resistance of the stator), in the generator
/// convention of the stator currents:
/// flux_s = -(l_m + l_leak_s) i_s + l_m (i_1 + i_2),
/// flux_k = (l_m + leakage[k]) i_k + l_m i_other - l_m i_s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisWindings {
    /// Mutual (magnetizing) inductance L_ad or L_aq.
    pub mutual_pu: f64,
    /// Number of rotor windings on the axis: 1 or 2.
    pub count: usize,
    /// Leakage inductances of the rotor windings; on the d axis the field
    /// first.
    pub leakage_pu: [f64; 2],
    /// Resistances of the rotor windings.
    pub resistance_pu: [f64; 2],
}

/// Fundamental parameters of a machine, in per unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineWindings {
    /// Leakage inductance of the stator.
    pub leakage_pu: f64,
    /// Resistance of the stator.
    pub resistance_pu: f64,
    /// d axis: the field winding (index 0) and the damper winding.
    pub d: AxisWindings,
    /// q axis: one or two damper windings.
    pub q: AxisWindings,
}

/// The rotor windings of an axis from its reactances and open-circuit time
/// constants, by the classical expressions (Kundur, section 4.2): the
/// transient values are those of the first winding alone, the subtransient
/// values those of the second winding with the first one short-circuited
/// and without resistance.
///
/// X' = Xl + Lm L1 / (Lm + L1), T0' = (Lm + L1) / (w0 R1),
/// X'' = Xl + 1 / (1/Lm + 1/L1 + 1/L2), T0'' = (L2 + Lm L1 / (Lm + L1)) / (w0 R2).
fn two_windings(
    x: f64,
    x_transient: f64,
    x_subtransient: f64,
    xl: f64,
    t0_transient: f64,
    t0_subtransient: f64,
    omega: f64,
) -> AxisWindings {
    let lm = x - xl;
    let l1 = lm * (x_transient - xl) / (x - x_transient);
    let l2 = (x_transient - xl) * (x_subtransient - xl) / (x_transient - x_subtransient);
    AxisWindings {
        mutual_pu: lm,
        count: 2,
        leakage_pu: [l1, l2],
        resistance_pu: [
            (lm + l1) / (omega * t0_transient),
            (l2 + x_transient - xl) / (omega * t0_subtransient),
        ],
    }
}

/// One rotor winding: X'' = Xl + Lm L1 / (Lm + L1), T0'' = (Lm + L1) / (w0 R1).
fn one_winding(x: f64, x_subtransient: f64, xl: f64, t0: f64, omega: f64) -> AxisWindings {
    let lm = x - xl;
    let l1 = lm * (x_subtransient - xl) / (x - x_subtransient);
    AxisWindings {
        mutual_pu: lm,
        count: 1,
        leakage_pu: [l1, 0.0],
        resistance_pu: [(lm + l1) / (omega * t0), 0.0],
    }
}

impl SynchronousMachine {
    /// Names of the signals the machine offers, in the order of its
    /// element.
    pub const SIGNALS: [&'static str; 15] = [
        "speed_pu",
        "angle_rad",
        "electrical_torque_pu",
        "active_power_pu",
        "reactive_power_pu",
        "terminal_voltage_pu",
        "vd_pu",
        "vq_pu",
        "id_pu",
        "iq_pu",
        "field_current_pu",
        "field_voltage_pu",
        "mechanical_torque_pu",
        "initial_field_voltage_pu",
        "initial_mechanical_torque_pu",
    ];

    /// True for a machine with two damper windings on the q axis.
    pub fn has_two_q_windings(&self) -> bool {
        self.xq_transient_pu.is_some()
    }

    /// The windings of a validated machine.
    pub fn windings(&self) -> MachineWindings {
        let omega = 2.0 * std::f64::consts::PI * self.frequency_hz;
        let d = two_windings(
            self.xd_pu,
            self.xd_transient_pu,
            self.xd_subtransient_pu,
            self.xl_pu,
            self.td0_transient_s,
            self.td0_subtransient_s,
            omega,
        );
        let q = match (self.xq_transient_pu, self.tq0_transient_s) {
            (Some(x), Some(t)) => two_windings(
                self.xq_pu,
                x,
                self.xq_subtransient_pu,
                self.xl_pu,
                t,
                self.tq0_subtransient_s,
                omega,
            ),
            _ => one_winding(
                self.xq_pu,
                self.xq_subtransient_pu,
                self.xl_pu,
                self.tq0_subtransient_s,
                omega,
            ),
        };
        MachineWindings {
            leakage_pu: self.xl_pu,
            resistance_pu: self.ra_pu,
            d,
            q,
        }
    }

    /// The operating point at t = 0.
    pub fn initial_operating_point(&self) -> MachineOperatingPoint {
        self.operating_point.unwrap_or_default()
    }

    /// Number of masses of the shaft (1 for a rigid shaft), at most
    /// `MAX_SHAFT_MASSES`.
    pub fn shaft_masses(&self) -> usize {
        self.shaft
            .as_ref()
            .map_or(1, |s| s.masses.len().clamp(1, MAX_SHAFT_MASSES))
    }

    /// The names of the signals of the machine, in the order of its
    /// element: `SIGNALS`, then with a shaft the speeds and the angles of its
    /// masses and the torques of its sections.
    pub fn all_signals(&self) -> Vec<&'static str> {
        let mut v = Self::SIGNALS.to_vec();
        if self.shaft.is_some() {
            let n = self.shaft_masses();
            v.extend_from_slice(&SHAFT_SPEED_SIGNALS[..n]);
            v.extend_from_slice(&SHAFT_ANGLE_SIGNALS[..n]);
            v.extend_from_slice(&SHAFT_TORQUE_SIGNALS[..n - 1]);
        }
        v
    }
}

/// E280 unless the reactances `values` (name, value) decrease strictly in
/// the order given and the last is > 0.
fn check_reactance_order(
    values: &[(&str, f64)],
    axis: &str,
    name: &str,
    p: &str,
    d: &mut Vec<Diagnostic>,
) {
    if values.iter().any(|(_, v)| !v.is_finite()) {
        return;
    }
    let ordered = values.windows(2).all(|w| w[0].1 > w[1].1) && values[values.len() - 1].1 > 0.0;
    if !ordered {
        let order: Vec<&str> = values.iter().map(|(f, _)| *f).collect();
        let given: Vec<String> = values.iter().map(|(f, v)| format!("{f} = {v}")).collect();
        d.push(Diagnostic::error(
            "E280",
            format!("{p}.{}", values[0].0),
            format!(
                "the {axis}-axis reactances of \"{name}\" are not in the order {} > 0: {}",
                order.join(" > "),
                given.join(", ")
            ),
            "Each reactance is that of the windings of the one before with one more rotor winding \
             short-circuited, so it is smaller; the leakage reactance is the smallest. Check the \
             values and that all are on the machine base (rated_power_mva, rated_voltage_kv), \
             unsaturated. For a machine without a second q-axis damper winding, omit \
             xq_transient_pu and tq0_transient_s.",
        ));
    }
}

/// E281 unless transient > subtransient > 0.
fn check_time_constants(
    transient: Option<(&str, f64)>,
    subtransient: (&str, f64),
    name: &str,
    p: &str,
    d: &mut Vec<Diagnostic>,
) {
    let (field, t2) = subtransient;
    let ok = match transient {
        Some((_, t1)) => positive(t2) && t1.is_finite() && t1 > t2,
        None => positive(t2),
    };
    if !ok {
        d.push(Diagnostic::error(
            "E281",
            format!("{p}.{field}"),
            match transient {
                Some((f1, t1)) => format!(
                    "the time constants of \"{name}\" are not in the order {f1} > {field} > 0: \
                     {f1} = {t1}, {field} = {t2}"
                ),
                None => format!("{field} of \"{name}\" is {t2}"),
            },
            "Give open-circuit time constants in seconds: the transient one (seconds) is longer \
             than the subtransient one (some hundredths of a second). Short-circuit time \
             constants are converted first: Td0' = Td' Xd / Xd', Td0'' = Td'' Xd' / Xd''.",
        ));
    }
}

impl ComponentSpec for SynchronousMachine {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "synchronous_machine"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_5
    }
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn node_names(&self) -> Vec<String> {
        let mut v = Vec::from(self.bus.nodes());
        if matches!(self.neutral, MachineNeutral::Grounded { .. }) {
            v.push(GROUND.to_string());
        }
        v
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        let mut v = vec![super::Terminal::bus("bus", &self.bus)];
        if matches!(self.neutral, MachineNeutral::Grounded { .. }) {
            v.push(super::Terminal::node("neutral", GROUND));
        }
        v
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check::bus_ref(d, &self.bus, format!("{p}.bus"));
        let nodes = self.bus.nodes();
        if nodes.iter().any(|n| n == GROUND) || nodes[0] == nodes[1] || nodes[1] == nodes[2] {
            check::same_node(
                d,
                format!("{p}.bus"),
                format!(
                    "the phases of \"{}\" are not three nodes other than gnd",
                    self.name
                ),
            );
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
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
                "frequency_hz",
                self.frequency_hz,
                "Frequency must be > 0 Hz, for example 50 or 60.",
            ),
            (
                "inertia_h_s",
                self.inertia_h_s,
                "The inertia constant H must be > 0 s (2 to 9 s for most generators). For a \
                 machine that should hold its speed, use a large value such as 1e6.",
            ),
        ] {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        }
        for (field, v) in [("ra_pu", self.ra_pu), ("damping_pu", self.damping_pu)] {
            if !v.is_finite() || v < 0.0 {
                range_error(d, p, name, field, v, "Use a finite value >= 0.");
            }
        }
        for (field, v) in [
            ("xd_pu", self.xd_pu),
            ("xq_pu", self.xq_pu),
            ("xd_transient_pu", self.xd_transient_pu),
            ("xd_subtransient_pu", self.xd_subtransient_pu),
            ("xq_subtransient_pu", self.xq_subtransient_pu),
            ("xl_pu", self.xl_pu),
            ("x0_pu", self.x0_pu.unwrap_or(1.0)),
            ("xq_transient_pu", self.xq_transient_pu.unwrap_or(1.0)),
        ] {
            if !positive(v) {
                range_error(d, p, name, field, v, "Reactances must be > 0 per unit.");
            }
        }
        check_reactance_order(
            &[
                ("xd_pu", self.xd_pu),
                ("xd_transient_pu", self.xd_transient_pu),
                ("xd_subtransient_pu", self.xd_subtransient_pu),
                ("xl_pu", self.xl_pu),
            ],
            "d",
            name,
            p,
            d,
        );
        check_time_constants(
            Some(("td0_transient_s", self.td0_transient_s)),
            ("td0_subtransient_s", self.td0_subtransient_s),
            name,
            p,
            d,
        );
        match (self.xq_transient_pu, self.tq0_transient_s) {
            (Some(x), Some(t)) => {
                check_reactance_order(
                    &[
                        ("xq_pu", self.xq_pu),
                        ("xq_transient_pu", x),
                        ("xq_subtransient_pu", self.xq_subtransient_pu),
                        ("xl_pu", self.xl_pu),
                    ],
                    "q",
                    name,
                    p,
                    d,
                );
                check_time_constants(
                    Some(("tq0_transient_s", t)),
                    ("tq0_subtransient_s", self.tq0_subtransient_s),
                    name,
                    p,
                    d,
                );
            }
            (None, None) => {
                check_reactance_order(
                    &[
                        ("xq_pu", self.xq_pu),
                        ("xq_subtransient_pu", self.xq_subtransient_pu),
                        ("xl_pu", self.xl_pu),
                    ],
                    "q",
                    name,
                    p,
                    d,
                );
                check_time_constants(
                    None,
                    ("tq0_subtransient_s", self.tq0_subtransient_s),
                    name,
                    p,
                    d,
                );
            }
            (x, _) => {
                let (given, missing) = if x.is_some() {
                    ("xq_transient_pu", "tq0_transient_s")
                } else {
                    ("tq0_transient_s", "xq_transient_pu")
                };
                d.push(Diagnostic::error(
                    "E282",
                    format!("{p}.{given}"),
                    format!("\"{name}\" has {given} but not {missing}"),
                    "Give both xq_transient_pu and tq0_transient_s for a machine with two damper \
                     windings on the q axis (a round rotor), or neither for a machine with one (a \
                     salient-pole machine: xq_subtransient_pu and tq0_subtransient_s describe \
                     it).",
                ));
            }
        }
        if let MachineNeutral::Grounded {
            resistance_ohm,
            inductance_h,
        } = self.neutral
        {
            for (field, v) in [
                ("neutral.resistance_ohm", resistance_ohm),
                ("neutral.inductance_h", inductance_h),
            ] {
                if !v.is_finite() || v < 0.0 {
                    range_error(d, p, name, field, v, "Use a finite value >= 0.");
                }
            }
        }
        if let Some(o) = &self.operating_point {
            if !positive(o.voltage_pu) {
                range_error(
                    d,
                    p,
                    name,
                    "operating_point.voltage_pu",
                    o.voltage_pu,
                    "The terminal voltage must be > 0 per unit of rated_voltage_kv.",
                );
            }
            for (field, v) in [
                ("operating_point.active_power_mw", o.active_power_mw),
                ("operating_point.reactive_power_mvar", o.reactive_power_mvar),
                ("operating_point.angle_deg", o.angle_deg),
            ] {
                if !v.is_finite() {
                    range_error(d, p, name, field, v, "Use a finite value.");
                }
            }
        }
        if let Some(shaft) = &self.shaft {
            shaft.check(p, name, d);
        }
        if let Some(saturation) = &self.saturation {
            saturation.check(p, name, d);
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        let Some(shaft) = &self.shaft else { return };
        let h = sim.time_step_s;
        let Some(f) = shaft.natural_frequencies_hz(self.frequency_hz, self.inertia_h_s) else {
            return;
        };
        let highest = f.last().copied().unwrap_or(0.0);
        if positive(h) && highest * h > SHAFT_FREQUENCY_STEP {
            let name = self.name.as_str();
            d.push(Diagnostic::warning(
                "W281",
                format!("{p}.shaft"),
                format!(
                    "the highest torsional natural frequency of the shaft of \"{name}\" is \
                     {highest:.4e} Hz, and the time step ({h:e} s) is {:.3} of its period",
                    highest * h
                ),
                "The trapezoidal rule shortens a torsional frequency f by about \
                 (2 pi f time_step_s)^2 / 12: 0.13 % at f time_step_s = 0.02, 0.8 % at 0.05; the \
                 2S-DIRK method by about half as much. The error accumulates as a phase error of \
                 the torsional oscillations. Reduce time_step_s below 0.02 / f, or check the \
                 stiffness and the inertias (per unit torque per electrical radian, H on \
                 rated_power_mva).",
            ));
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        let [a, b, c] = self.bus.nodes();
        match self.neutral {
            MachineNeutral::Grounded { .. } => [a, b, c]
                .into_iter()
                .map(|n| (n, GROUND.to_string()))
                .collect(),
            // The windings join the phases, not the phases and gnd.
            MachineNeutral::Ungrounded => vec![(a, b.clone()), (b, c)],
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        let mut v = Vec::new();
        if let Some(s) = &self.field_voltage_signal {
            v.push(("field_voltage_signal", s.as_str()));
        }
        if let Some(s) = &self.mechanical_torque_signal {
            v.push(("mechanical_torque_signal", s.as_str()));
        }
        v
    }
    fn signal_names(&self) -> Vec<&'static str> {
        self.all_signals()
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::Sine(self.frequency_hz)
    }
    fn sine_frequency(&self) -> Option<f64> {
        Some(self.frequency_hz)
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "synchronous_machine",
            category: "circuit",
            summary: "Synchronous machine in the dq axes of its rotor: field and one damper winding on the d axis, two damper windings on the q axis (IEEE Std 1110 model 2.2), or one (model 2.1) when xq_transient_pu and tq0_transient_s are omitted; swing equation 2 H d(speed)/dt = Tm - Te - D (speed - 1), or a shaft of several masses joined by torsional springs (shaft, format \"0.20\"). Standard parameters in per unit of the machine ratings, unsaturated; magnetic saturation from the open-circuit curve (saturation, format \"0.20\"), none when omitted. Inputs: the signals of the field voltage and the mechanical torque (constant at their values at t = 0 without a signal). Starts from operating_point: with \"initialization\": \"steady_state\" the phasor solution takes the machine as a source behind ra + j (xd'' + xq'')/2 that gives operating_point in the network of the power flow, and the rotor angle, fluxes, field voltage and torque follow from the solved terminal voltage and current, so the run starts in an exact steady state; with \"none\" the machine starts with the fluxes of operating_point at rated speed. Signals <name>.<signal>, read by a measurement of component_signal: speed_pu, angle_rad (q axis against the reference cos(w0 t), the power-flow angle of the internal voltage), electrical_torque_pu, active_power_pu and reactive_power_pu (delivered to the bus, on rated_power_mva), terminal_voltage_pu, vd_pu, vq_pu, id_pu, iq_pu (currents out of the machine), field_current_pu (1 gives rated voltage at no load), field_voltage_pu, mechanical_torque_pu, initial_field_voltage_pu and initial_mechanical_torque_pu (the values at t = 0 that hold the initial operating point: references of an AVR and a governor).",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the bus into the machine (as those of a three_phase_source), so a generator has currents opposite to its voltages. U(<name>.a) etc. are the phase voltages against gnd. The signals use the generator convention: powers delivered to the bus and id_pu, iq_pu out of the machine are positive. dq axes: the q axis leads the d axis by 90 degrees, amplitude-invariant, as abc_to_dq0 with theta = w0 t + angle_rad - pi/2.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("neutral", "ohm, H", false, "{\"type\":\"grounded\",\"resistance_ohm\":..,\"inductance_h\":..} (star point to gnd through this impedance; both default 0) | {\"type\":\"ungrounded\"} (no zero-sequence current). Default: solidly grounded."),
                p("rated_power_mva", "MVA", true, "Rated apparent power, > 0: the base of the per-unit values."),
                p("rated_voltage_kv", "kV", true, "Rated line-to-line voltage, rms, > 0."),
                p("frequency_hz", "Hz", true, "Rated frequency, > 0."),
                p("xd_pu", "pu", true, "Synchronous reactance Xd. xd_pu > xd_transient_pu > xd_subtransient_pu > xl_pu > 0 (E280)."),
                p("xq_pu", "pu", true, "Synchronous reactance Xq. xq_pu > [xq_transient_pu >] xq_subtransient_pu > xl_pu."),
                p("xd_transient_pu", "pu", true, "Transient reactance Xd'."),
                p("xq_transient_pu", "pu", false, "Transient reactance Xq'. Omit with tq0_transient_s for one damper winding on the q axis (salient-pole machine)."),
                p("xd_subtransient_pu", "pu", true, "Subtransient reactance Xd''."),
                p("xq_subtransient_pu", "pu", true, "Subtransient reactance Xq''. It may differ from Xd''."),
                p("xl_pu", "pu", true, "Stator leakage reactance Xl."),
                p("ra_pu", "pu", false, "Stator resistance Ra, >= 0. Default 0."),
                p("x0_pu", "pu", false, "Zero-sequence reactance X0, > 0. Default xl_pu."),
                p("td0_transient_s", "s", true, "Open-circuit transient time constant Td0'. td0_transient_s > td0_subtransient_s > 0 (E281). From short-circuit values: Td0' = Td' Xd / Xd'."),
                p("td0_subtransient_s", "s", true, "Open-circuit subtransient time constant Td0''. From short-circuit values: Td0'' = Td'' Xd' / Xd''."),
                p("tq0_transient_s", "s", false, "Open-circuit transient time constant Tq0'. With xq_transient_pu (E282 when only one is given)."),
                p("tq0_subtransient_s", "s", true, "Open-circuit subtransient time constant Tq0''."),
                p("inertia_h_s", "s", true, "Inertia constant H = stored energy at rated speed / rated_power_mva, > 0."),
                p("damping_pu", "pu", false, "Damping torque coefficient D, >= 0: torque D (speed - 1). Default 0."),
                p("field_voltage_signal", "pu", false, "Signal of the field voltage Efd; 1 pu gives rated voltage at no load and rated speed (the base of an AVR). The machine follows it one time step late, as a controlled source. Without it Efd stays at <name>.initial_field_voltage_pu."),
                p("mechanical_torque_signal", "pu", false, "Signal of the mechanical torque Tm on rated_power_mva at rated speed, positive for a generator (a governor that gives power divides it by the speed). Without it Tm stays at <name>.initial_mechanical_torque_pu."),
                p("shaft", "s, pu", false, "Format \"0.20\": a shaft of 2 to 8 masses joined by torsional springs, in the order along the shaft. {\"masses\":[{\"name\":\"HP\",\"inertia_h_s\":0.0929,\"torque_share\":0.3,\"damping_pu\":0},..,{\"name\":\"GEN\"},{\"name\":\"EXC\",\"inertia_h_s\":0.0342}],\"stiffness_pu_per_electrical_rad\":[19.3,..],\"mutual_damping_pu\":[0,..]}. Exactly one mass has no inertia_h_s: the generator rotor (inertia_h_s and damping_pu of the machine; speed_pu and angle_rad are its own). torque_share: the part of Tm on each mass (>= 0, default 0, they add up to 1); damping_pu: self damping on the speed deviation; one stiffness (> 0, pu torque per electrical radian) and one mutual damping (default 0) per section between neighbouring masses (E283). The run starts with every mass at rated speed and the shaft twisted by the torques it carries. Adds the signals shaft_speed_<k>_pu and shaft_angle_<k>_rad of mass k and shaft_torque_<k>_pu, the torque that the section between masses k and k + 1 carries from k to k + 1. W281 when the highest torsional frequency times time_step_s exceeds 0.02. Rigid when omitted."),
                p("saturation", "pu", false, "Format \"0.20\": magnetic saturation from the open-circuit curve. {\"open_circuit_curve\":[[0.8,0.8],[1.0,1.05],[1.2,1.4]],\"q_axis\":\"same\"}: points [field current, terminal voltage] at no load and rated speed, in per unit (field current 1 gives 1 pu on the air-gap line, as field_current_pu), in increasing voltage, the first on the air-gap line (field current = voltage within 1e-9). With psi_I = field current - voltage, psi_I / V joins the points by a monotone cubic (Fritsch-Butland: the slope of the saturation is continuous); psi_I is 0 below the first point and a straight line with the slope at the last point beyond it; L_ad, and with q_axis \"same\" also L_aq (\"none\": L_aq unsaturated, a salient-pole machine; required), are multiplied by Ks = psi_at / (psi_at + psi_I(psi_at)) of the air-gap flux psi_at behind xl_pu. E284 when psi_I or psi_I / V decreases (Ks must not increase with the flux). W282 when the air-gap flux exceeds 1.2 times the voltage of the last point. A curve given by two saturation factors or by Asat, Bsat, psi_T1 becomes points with openkeito.dynamics.saturation_curve. The steady state (phasor solution, operating_point, none) includes the saturation; the phasor solution and the frequency scan keep the unsaturated ra + j (xd'' + xq'')/2. Unsaturated when omitted."),
                p("operating_point", "MW, Mvar, pu, deg", false, "{\"active_power_mw\":..,\"reactive_power_mvar\":..,\"voltage_pu\":..,\"angle_deg\":..}: powers delivered to the bus and the terminal voltage (magnitude on rated_voltage_kv, angle of phase a) at t = 0, as a power flow gives them. Default: no load, 1 pu, 0 degrees."),
            ],
            example: json!({"type": "synchronous_machine", "name": "G1", "bus": "b1", "neutral": {"type": "grounded", "resistance_ohm": 0.0, "inductance_h": 0.0},
                "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
                "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.3, "xq_transient_pu": 0.65, "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25,
                "xl_pu": 0.15, "ra_pu": 0.003, "x0_pu": 0.15,
                "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0, "tq0_subtransient_s": 0.07,
                "inertia_h_s": 3.5, "damping_pu": 0.0,
                "field_voltage_signal": "efd", "mechanical_torque_signal": "tm",
                "operating_point": {"active_power_mw": 499.5, "reactive_power_mvar": 241.9, "voltage_pu": 1.0, "angle_deg": 0.0}}),
        }
    }
}

/// The load torque of an induction machine on rated_power_mva, in the
/// direction of a motor: T = constant_pu + linear_pu w + quadratic_pu w^2
/// of the speed w in per unit.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoadTorque {
    /// Constant part, per unit torque. Default 0.
    #[serde(default)]
    pub constant_pu: f64,
    /// Part proportional to the speed (friction), per unit torque per per
    /// unit speed. Default 0.
    #[serde(default)]
    pub linear_pu: f64,
    /// Part proportional to the square of the speed (a fan, a pump), per
    /// unit torque per per unit speed squared. Default 0.
    #[serde(default)]
    pub quadratic_pu: f64,
}

impl LoadTorque {
    /// The coefficients [constant, linear, quadratic].
    pub fn coefficients(&self) -> [f64; 3] {
        [self.constant_pu, self.linear_pu, self.quadratic_pu]
    }

    /// The torque at the speed `w` in per unit.
    pub fn at(&self, w: f64) -> f64 {
        self.constant_pu + self.linear_pu * w + self.quadratic_pu * w * w
    }
}

fn ungrounded() -> MachineNeutral {
    MachineNeutral::Ungrounded
}

/// Squirrel-cage induction machine (format "0.20") in the dq axes of its
/// rotor: one short-circuited rotor winding on each axis, the fifth-order
/// model with constant parameters (Krause et al. 2013, chapter 6; the book
/// is not checked). In the motor convention,
/// 2 H d(speed)/dt = Te - T_load(speed), slip = 1 - speed.
///
/// The parameters are those of the equivalent circuit, in per unit of the
/// machine ratings (rated_power_mva, rated_voltage_kv). The phase currents
/// I(<name>.a) etc. flow from the bus into the machine, as those of a
/// synchronous_machine: a motor has currents along its voltages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InductionMachine {
    pub name: String,
    pub bus: BusRef,
    /// Star point of the stator winding. Ungrounded when omitted.
    #[serde(default = "ungrounded")]
    pub neutral: MachineNeutral,
    /// Rated apparent power in MVA: the base of every per-unit value.
    pub rated_power_mva: f64,
    /// Rated line-to-line voltage, rms, in kV.
    pub rated_voltage_kv: f64,
    /// Rated frequency in Hz (the synchronous speed is 1 per unit). Must
    /// be > 0.
    pub frequency_hz: f64,
    /// Resistance of the stator, rs, >= 0.
    pub rs_pu: f64,
    /// Leakage reactance of the stator, xls, > 0.
    pub xls_pu: f64,
    /// Magnetizing reactance, xm, > 0.
    pub xm_pu: f64,
    /// Resistance of the rotor referred to the stator, rr, > 0.
    pub rr_pu: f64,
    /// Leakage reactance of the rotor referred to the stator, xlr, > 0.
    pub xlr_pu: f64,
    /// Inertia constant H of the machine and its load in MW s / MVA
    /// (seconds) at synchronous speed. Must be > 0.
    pub inertia_h_s: f64,
    /// The load torque as a polynomial of the speed. Not together with
    /// load_torque_signal (E330). No load torque when both are omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_torque: Option<LoadTorque>,
    /// Control signal of the load torque in per unit of rated_power_mva,
    /// in the direction of a motor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_torque_signal: Option<String>,
    /// The slip at t = 0 when the steady state does not give it: with
    /// `"initialization": "none"`, out of the steady state ("exclude"), with
    /// no voltage at the terminals in the steady state, and with
    /// load_torque_signal. Default 0.
    #[serde(default)]
    pub initial_slip: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

impl InductionMachine {
    /// Names of the signals the machine offers, in the order of its
    /// element.
    pub const SIGNALS: [&'static str; 9] = [
        "speed_pu",
        "slip",
        "electrical_torque_pu",
        "load_torque_pu",
        "active_power_pu",
        "reactive_power_pu",
        "terminal_voltage_pu",
        "stator_current_pu",
        "initial_load_torque_pu",
    ];

    /// The windings of a validated machine: on each axis one rotor winding
    /// with the mutual inductance xm, the leakage xlr and the resistance rr.
    pub fn windings(&self) -> MachineWindings {
        let axis = AxisWindings {
            mutual_pu: self.xm_pu,
            count: 1,
            leakage_pu: [self.xlr_pu, 0.0],
            resistance_pu: [self.rr_pu, 0.0],
        };
        MachineWindings {
            leakage_pu: self.xls_pu,
            resistance_pu: self.rs_pu,
            d: axis,
            q: axis,
        }
    }

    /// The transient reactance x' = xls + xm xlr / (xm + xlr): the
    /// reactance of the machine to the circuit.
    pub fn transient_reactance_pu(&self) -> f64 {
        self.xls_pu + self.xm_pu * self.xlr_pu / (self.xm_pu + self.xlr_pu)
    }
}

impl ComponentSpec for InductionMachine {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "induction_machine"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_20
    }
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(super::phase_suffixes(&[""]))
    }
    fn node_names(&self) -> Vec<String> {
        let mut v = Vec::from(self.bus.nodes());
        if matches!(self.neutral, MachineNeutral::Grounded { .. }) {
            v.push(GROUND.to_string());
        }
        v
    }
    fn terminals(&self) -> Vec<super::Terminal> {
        let mut v = vec![super::Terminal::bus("bus", &self.bus)];
        if matches!(self.neutral, MachineNeutral::Grounded { .. }) {
            v.push(super::Terminal::node("neutral", GROUND));
        }
        v
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check::bus_ref(d, &self.bus, format!("{p}.bus"));
        let nodes = self.bus.nodes();
        if nodes.iter().any(|n| n == GROUND) || nodes[0] == nodes[1] || nodes[1] == nodes[2] {
            check::same_node(
                d,
                format!("{p}.bus"),
                format!(
                    "the phases of \"{}\" are not three nodes other than gnd",
                    self.name
                ),
            );
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = self.name.as_str();
        for (field, v, hint) in [
            (
                "rated_power_mva",
                self.rated_power_mva,
                "The rated apparent power must be > 0 MVA (a motor of 38 kVA has 0.038).",
            ),
            (
                "rated_voltage_kv",
                self.rated_voltage_kv,
                "The rated line-to-line voltage must be > 0 kV.",
            ),
            (
                "frequency_hz",
                self.frequency_hz,
                "Frequency must be > 0 Hz, for example 50 or 60.",
            ),
            (
                "inertia_h_s",
                self.inertia_h_s,
                "The inertia constant H of the machine and its load must be > 0 s (0.1 to 2 s \
                 for most motors). For a rotor that should hold its speed (a locked rotor), use \
                 a large value such as 1e6.",
            ),
            (
                "xls_pu",
                self.xls_pu,
                "Reactances must be > 0 per unit of the machine ratings.",
            ),
            (
                "xm_pu",
                self.xm_pu,
                "Reactances must be > 0 per unit of the machine ratings.",
            ),
            (
                "xlr_pu",
                self.xlr_pu,
                "Reactances must be > 0 per unit of the machine ratings.",
            ),
            (
                "rr_pu",
                self.rr_pu,
                "The rotor resistance must be > 0 per unit: without it the rotor carries no \
                 torque. Values in ohm are divided by the base impedance rated_voltage_kv^2 / \
                 rated_power_mva.",
            ),
        ] {
            if !positive(v) {
                range_error(d, p, name, field, v, hint);
            }
        }
        if !self.rs_pu.is_finite() || self.rs_pu < 0.0 {
            range_error(d, p, name, "rs_pu", self.rs_pu, "Use a finite value >= 0.");
        }
        if !self.initial_slip.is_finite() {
            range_error(
                d,
                p,
                name,
                "initial_slip",
                self.initial_slip,
                "Use a finite slip: 0 at synchronous speed, 1 at standstill.",
            );
        }
        if let Some(l) = &self.load_torque {
            for (field, v) in [
                ("load_torque.constant_pu", l.constant_pu),
                ("load_torque.linear_pu", l.linear_pu),
                ("load_torque.quadratic_pu", l.quadratic_pu),
            ] {
                if !v.is_finite() {
                    range_error(d, p, name, field, v, "Use a finite value.");
                }
            }
        }
        if self.load_torque.is_some() && self.load_torque_signal.is_some() {
            d.push(Diagnostic::error(
                "E330",
                format!("{p}.load_torque_signal"),
                format!("\"{name}\" has both load_torque and load_torque_signal"),
                "Give the load torque either as a polynomial of the speed (load_torque) or as a \
                 control signal (load_torque_signal), not both. A signal can include the \
                 polynomial: read speed_pu of the machine with component_signal and compute the \
                 torque with control blocks.",
            ));
        }
        if let MachineNeutral::Grounded {
            resistance_ohm,
            inductance_h,
        } = self.neutral
        {
            for (field, v) in [
                ("neutral.resistance_ohm", resistance_ohm),
                ("neutral.inductance_h", inductance_h),
            ] {
                if !v.is_finite() || v < 0.0 {
                    range_error(d, p, name, field, v, "Use a finite value >= 0.");
                }
            }
        }
    }
    fn connections(&self) -> Vec<(String, String)> {
        let [a, b, c] = self.bus.nodes();
        match self.neutral {
            MachineNeutral::Grounded { .. } => [a, b, c]
                .into_iter()
                .map(|n| (n, GROUND.to_string()))
                .collect(),
            // The windings join the phases, not the phases and gnd.
            MachineNeutral::Ungrounded => vec![(a, b.clone()), (b, c)],
        }
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        match &self.load_torque_signal {
            Some(s) => vec![("load_torque_signal", s.as_str())],
            None => Vec::new(),
        }
    }
    fn signal_names(&self) -> Vec<&'static str> {
        Self::SIGNALS.to_vec()
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::Sine(self.frequency_hz)
    }
    fn sine_frequency(&self) -> Option<f64> {
        Some(self.frequency_hz)
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "induction_machine",
            category: "circuit",
            summary: "Format \"0.20\": squirrel-cage induction machine in the dq axes of its rotor (fifth order: the stator and one short-circuited rotor winding on each axis, constant parameters; no double cage, saturation or skin effect). Parameters of the equivalent circuit in per unit of the machine ratings; motor convention, 2 H d(speed)/dt = Te - T_load(speed), slip = 1 - speed. The load torque is a polynomial of the speed (load_torque) or a control signal (load_torque_signal). To the circuit it is a voltage behind rs + j x', x' = xls + xm xlr / (xm + xlr). With \"initialization\": \"steady_state\" the slip of the steady state solves Te(s) = T_load(1 - s) on the stable part of the torque-slip curve from the solved terminal voltage (the phasor solution iterates on the voltage behind x'), so the run starts in its steady state; with \"none\" (or \"exclude\") the machine starts at initial_slip with no flux. Signals <name>.<signal>, read by a measurement of component_signal: speed_pu, slip, electrical_torque_pu, load_torque_pu (motor direction), active_power_pu and reactive_power_pu (taken from the bus, on rated_power_mva), terminal_voltage_pu, stator_current_pu (amplitude of the stator current), initial_load_torque_pu (the load torque at t = 0).",
            sign_convention: "Phase currents I(<name>.a) etc. flow from the bus into the machine (as those of a synchronous_machine), so a motor has currents along its voltages. U(<name>.a) etc. are the phase voltages against gnd. The signals use the motor convention: torques that drive the rotor and powers taken from the bus are positive.",
            parameters: vec![
                catalog::name(),
                p("bus", "", true, BUS),
                p("neutral", "ohm, H", false, "{\"type\":\"ungrounded\"} (no zero-sequence current, the default) | {\"type\":\"grounded\",\"resistance_ohm\":..,\"inductance_h\":..} (star point to gnd through this impedance; zero-sequence path rs + 3 R, xls + 3 w L). Default: ungrounded."),
                p("rated_power_mva", "MVA", true, "Rated apparent power, > 0: the base of the per-unit values."),
                p("rated_voltage_kv", "kV", true, "Rated line-to-line voltage, rms, > 0."),
                p("frequency_hz", "Hz", true, "Rated frequency, > 0: synchronous speed is 1 pu."),
                p("rs_pu", "pu", true, "Stator resistance rs, >= 0."),
                p("xls_pu", "pu", true, "Stator leakage reactance xls, > 0."),
                p("xm_pu", "pu", true, "Magnetizing reactance xm, > 0."),
                p("rr_pu", "pu", true, "Rotor resistance referred to the stator rr, > 0. Ohm values (per phase of the star) are divided by rated_voltage_kv^2 / rated_power_mva."),
                p("xlr_pu", "pu", true, "Rotor leakage reactance referred to the stator xlr, > 0."),
                p("inertia_h_s", "s", true, "Inertia constant H of the machine and its load = stored energy at synchronous speed / rated_power_mva, > 0."),
                p("load_torque", "pu", false, "{\"constant_pu\":..,\"linear_pu\":..,\"quadratic_pu\":..}: T_load = c0 + c1 speed + c2 speed^2 on rated_power_mva, in the direction of a motor (each default 0; negative for a load that drives the machine as a generator). Not with load_torque_signal (E330)."),
                p("load_torque_signal", "pu", false, "Signal of the load torque on rated_power_mva, in the direction of a motor. The machine follows it one time step late, as a controlled source. The steady state then starts at initial_slip, and the torque that holds it is <name>.initial_load_torque_pu."),
                p("initial_slip", "", false, "Slip at t = 0 (0 at synchronous speed, 1 at standstill) where the steady state does not give it: with \"initialization\": \"none\" or \"exclude\" (no flux), with no voltage at the terminals in the steady state (W330), and with load_torque_signal. Default 0."),
            ],
            example: json!({"type": "induction_machine", "name": "M1", "bus": "b1", "neutral": {"type": "ungrounded"},
                "rated_power_mva": 0.5, "rated_voltage_kv": 0.4, "frequency_hz": 50.0,
                "rs_pu": 0.03, "xls_pu": 0.1, "xm_pu": 3.0, "rr_pu": 0.025, "xlr_pu": 0.1,
                "inertia_h_s": 0.5, "load_torque": {"constant_pu": 0.0, "linear_pu": 0.0, "quadratic_pu": 0.78},
                "initial_slip": 1.0}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{saturation_cubic, saturation_ratio};

    #[test]
    fn the_cubic_of_the_saturation_goes_through_the_points_and_keeps_ks_falling() {
        // Points of r = psi_I / V that do not decrease: the cubic goes
        // through them, its slope is continuous at them, and r does not
        // decrease between them (Ks = 1 / (1 + r) does not increase).
        let cases: [(&[f64], &[f64]); 3] = [
            (
                &[0.8, 0.9, 1.0, 1.1, 1.2, 1.3],
                &[0.0, 0.031, 0.093, 0.19, 0.35, 0.6],
            ),
            (&[0.0, 1.0, 1.2], &[0.0, 0.1, 0.12]),
            (&[0.5, 0.7, 1.0, 1.5], &[0.0, 0.0, 0.05, 0.075]),
        ];
        for (voltage, excess) in cases {
            let (r, slope) = saturation_cubic(voltage, excess);
            for k in 1..voltage.len() {
                let (at, _) = saturation_ratio(voltage, &r, &slope, voltage[k]);
                assert!((at * voltage[k] - excess[k]).abs() < 1e-14, "{k}: {at}");
            }
            let mut last = 0.0;
            let n = 4000;
            let top = voltage[voltage.len() - 1] * 1.5;
            for j in 1..=n {
                let psi = top * j as f64 / n as f64;
                let (value, derivative) = saturation_ratio(voltage, &r, &slope, psi);
                assert!(
                    value >= last - 1e-15 && derivative >= -1e-12,
                    "{psi}: {value} {derivative}"
                );
                last = value;
                // The derivative is that of the value, and continuous.
                let d = 1e-7;
                let (a, _) = saturation_ratio(voltage, &r, &slope, psi - d);
                let (b, _) = saturation_ratio(voltage, &r, &slope, psi + d);
                assert!(((b - a) / (2.0 * d) - derivative).abs() < 1e-6, "{psi}");
            }
        }
    }
}
