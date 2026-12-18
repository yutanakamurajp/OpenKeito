//! The electrolyzer stack (format 0.16): the empirical voltage of a cell as
//! a function of its current density and temperature (the form of Ulleberg
//! 2003), scaled to a stack of cells in series, with an optional double
//! layer capacitance across the overvoltage of activation. From format 0.22
//! the temperature may be a control signal, and the cell may be given in the
//! physical Tafel form of PEM cells (`tafel`) instead of the coefficients of
//! Ulleberg.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{p, with, ComponentInfo, COMMON_SIGN};
use crate::check::{order_error, positive, range_error};
use crate::controls::{Constant, Control, Gain, Measurement, Product, Quantity};
use crate::diagnostic::Diagnostic;
use crate::version::FormatVersion;

/// The Faraday constant in C/mol (CODATA 2018, exact).
pub const FARADAY_C_PER_MOL: f64 = 96485.33212;
/// The molar gas constant in J/(mol K) (CODATA 2018, exact).
pub const GAS_J_PER_MOL_K: f64 = 8.314462618;

fn default_faraday_efficiency() -> f64 {
    1.0
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// One electrode of the Tafel form (format 0.22).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TafelElectrode {
    /// Exchange current density at `temperature_c`, in A/m2 (> 0).
    pub exchange_current_density_a_per_m2: f64,
    /// Charge transfer coefficient (> 0).
    pub charge_transfer_coefficient: f64,
    /// Activation energy of the exchange current density in J/mol (>= 0):
    /// i0(T) = i0(T0) exp(-E_a / R_g (1/T - 1/T0)), T in kelvin, T0 =
    /// `temperature_c`. Default 0 (no dependence on the temperature).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub activation_energy_j_per_mol: f64,
}

/// The physical Tafel form of a PEM cell (format 0.22): in place of the
/// coefficients of Ulleberg, the electrodes and the resistance of the cell,
/// with the temperature in kelvin.
///
/// The cell voltage is u_rev(T) + r(T) j + (R_g T / (n F)) [ln(j / i0,a) /
/// alpha_a + ln(j / i0,c) / alpha_c], which the component writes as the
/// resistance N r(T) / A, the reversible voltage N u_rev(T) and the
/// overvoltage N s(T) log10(b j + 1) with s = ln 10 (R_g T / (n F)) (1 /
/// alpha_a + 1 / alpha_c) and 1 / b = i0,eff the weighted mean of i0,a and
/// i0,c (ln i0,eff = (ln i0,a / alpha_a + ln i0,c / alpha_c) / (1 / alpha_a +
/// 1 / alpha_c)): the "+ 1" is the only difference from the Tafel form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TafelParameters {
    /// Number of electrons of the reaction, n (2 for water), >= 1.
    pub electrons: u32,
    /// The anode.
    pub anode: TafelElectrode,
    /// The cathode.
    pub cathode: TafelElectrode,
    /// Area resistance of the membrane at `temperature_c`, in ohm m2 (>= 0).
    pub membrane_area_resistance_ohm_m2: f64,
    /// B of r_m(T) = r_m(T0) exp(B (1/T - 1/T0)), in kelvin (the Arrhenius
    /// form of the conductivity of the membrane; T0 = `temperature_c`).
    /// Default 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub membrane_arrhenius_k: f64,
    /// Area resistance of the plates and collectors, in ohm m2 (>= 0),
    /// independent of the temperature. Default 0. The membrane and this one
    /// together must be > 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub other_area_resistance_ohm_m2: f64,
}

impl TafelParameters {
    /// 1/T - 1/T0 (kelvin) for the temperatures `t_c` and `t0_c` (degrees
    /// Celsius).
    fn inverse_difference(t_c: f64, t0_c: f64) -> f64 {
        1.0 / (t_c + 273.15) - 1.0 / (t0_c + 273.15)
    }

    /// The area resistance (r_m(T) + r_o) in ohm m2 at `t_c`, with the
    /// parameters given at `t0_c`.
    fn area_resistance_at(&self, t_c: f64, t0_c: f64) -> f64 {
        let x = Self::inverse_difference(t_c, t0_c);
        self.membrane_area_resistance_ohm_m2 * (self.membrane_arrhenius_k * x).exp()
            + self.other_area_resistance_ohm_m2
    }

    /// (s, 1 / i0_eff) in volt and m2/A at `t_c`.
    fn activation_at(&self, t_c: f64, t0_c: f64) -> (f64, f64) {
        let x = Self::inverse_difference(t_c, t0_c);
        let kelvin = t_c + 273.15;
        let weights = [
            1.0 / self.anode.charge_transfer_coefficient,
            1.0 / self.cathode.charge_transfer_coefficient,
        ];
        let ln_i0 = |e: &TafelElectrode| {
            e.exchange_current_density_a_per_m2.ln()
                - e.activation_energy_j_per_mol / GAS_J_PER_MOL_K * x
        };
        let sum = weights[0] + weights[1];
        let s = std::f64::consts::LN_10 * GAS_J_PER_MOL_K * kelvin
            / (f64::from(self.electrons) * FARADAY_C_PER_MOL)
            * sum;
        let ln_i0_eff = (weights[0] * ln_i0(&self.anode) + weights[1] * ln_i0(&self.cathode)) / sum;
        (s, 1.0 / ln_i0_eff.exp())
    }
}

/// A stack of electrolysis cells in series between two dc nodes.
///
/// The voltage of a cell at the current density j = I / A (I the current of
/// the stack, A the electrode area) and the temperature T in degrees
/// Celsius is
///
/// u(j) = u_rev + (r1 + r2 T) j + (s1 + s2 T + s3 T^2) log10((t1 + t2/T + t3/T^2) j + 1),
///
/// and the stack of N cells has N u(j). The circuit is the resistance
/// N (r1 + r2 T) / A, the overvoltage of activation N s log10(t I / A + 1)
/// (in parallel with the double layer capacitance c A / N when given) and
/// the reversible voltage N u_rev, in series from nodes[0] to nodes[1]. For
/// a current below 0 the overvoltage is continued as an odd function, which
/// keeps its slope at 0: a stack does not run backwards, so put a diode in
/// front of it where its voltage can fall below N u_rev.
///
/// With `temperature_signal` (format 0.22) the temperature T is the signal
/// at a grid point, limited to [minimum_temperature_c, maximum_temperature_c]
/// and held over the next time step; `temperature_c` is then the temperature
/// before the controls are evaluated at t = 0, in the steady-state
/// initialization and the dc solution, and the reference of the slope of the
/// reversible voltage u_rev(T) = u_rev + k (T - temperature_c).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ElectrolyzerStack {
    pub name: String,
    /// [+, -]: the current of the stack flows from nodes[0] to nodes[1].
    pub nodes: [String; 2],
    /// Number of cells in series, >= 1.
    pub cells_in_series: u32,
    /// Electrode area of the stack in m2 (the area of a cell times the
    /// number of cells in parallel), > 0.
    pub electrode_area_m2: f64,
    /// Reversible voltage of a cell, u_rev, in volt.
    pub reversible_voltage_v: f64,
    /// [r1, r2] in ohm m2 and ohm m2 per degree Celsius: the resistance of
    /// a cell times its area is r1 + r2 T (> 0). The three coefficient
    /// fields (the form of Ulleberg) are all needed without `tafel` and
    /// not allowed with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ohmic_coefficients: Option<[f64; 2]>,
    /// [s1, s2, s3] in volt, volt per degree Celsius and volt per degree
    /// Celsius squared: s = s1 + s2 T + s3 T^2 (>= 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overvoltage_coefficients: Option<[f64; 3]>,
    /// [t1, t2, t3] in m2/A, m2 degC/A and m2 degC2/A: t = t1 + t2/T +
    /// t3/T^2 (>= 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_density_coefficients: Option<[f64; 3]>,
    /// The cell in the physical Tafel form of PEM cells (format 0.22), in
    /// place of the three coefficient fields of the form of Ulleberg.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tafel: Option<TafelParameters>,
    /// Temperature of the stack in degrees Celsius (not 0 in the form of
    /// Ulleberg; above -273.15 in the Tafel form, in which the values of
    /// `tafel` are those at this temperature). With
    /// `temperature_signal`: the temperature before the controls are
    /// evaluated at t = 0 and in the dc and phasor solutions (within the
    /// limits), and the reference of `reversible_voltage_slope_v_per_c`.
    pub temperature_c: f64,
    /// Name of the control signal that gives the temperature of the stack, in
    /// degrees Celsius (format 0.22). It needs `minimum_temperature_c` and
    /// `maximum_temperature_c`. When omitted: the temperature is
    /// `temperature_c` throughout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_signal: Option<String>,
    /// Lower limit of the temperature signal in degrees Celsius (format
    /// 0.22). Only with `temperature_signal`; < `maximum_temperature_c`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_temperature_c: Option<f64>,
    /// Upper limit of the temperature signal in degrees Celsius (format
    /// 0.22). Only with `temperature_signal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum_temperature_c: Option<f64>,
    /// Slope k of the reversible voltage of a cell with the temperature, in
    /// volt per degree Celsius: u_rev(T) = reversible_voltage_v + k (T -
    /// temperature_c) (format 0.22). Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversible_voltage_slope_v_per_c: Option<f64>,
    /// Double layer capacitance per electrode area of a cell, in F/m2 (> 0),
    /// across the overvoltage of activation. When omitted: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_layer_capacitance_f_per_m2: Option<f64>,
    /// Faraday efficiency, the share of the current that makes hydrogen,
    /// 0 < efficiency <= 1. Default 1.
    #[serde(default = "default_faraday_efficiency")]
    pub faraday_efficiency: f64,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

/// The smaller of two numbers, a NaN if either is one (`f64::min` drops it).
fn min_keeping_nan(m: f64, v: f64) -> f64 {
    if m.is_nan() || v.is_nan() {
        f64::NAN
    } else {
        m.min(v)
    }
}

impl ElectrolyzerStack {
    fn n(&self) -> f64 {
        f64::from(self.cells_in_series)
    }

    /// r1 + r2 T in ohm m2 at the temperature `t_c`.
    fn area_resistance_at(&self, t_c: f64) -> f64 {
        let [r1, r2] = self.ohmic_coefficients.unwrap_or_default();
        r1 + r2 * t_c
    }

    /// s in volt at the temperature `t_c`.
    fn s_at(&self, t_c: f64) -> f64 {
        let [s1, s2, s3] = self.overvoltage_coefficients.unwrap_or_default();
        s1 + s2 * t_c + s3 * t_c * t_c
    }

    /// t in m2/A at the temperature `t_c`.
    fn t_at(&self, t_c: f64) -> f64 {
        let [t1, t2, t3] = self.current_density_coefficients.unwrap_or_default();
        // Without t2 and t3 the range may contain 0 degrees Celsius, where
        // 0 / T would be NaN: t is t1 (the same number the sum gives).
        let mut t = t1;
        if t2 != 0.0 {
            t += t2 / t_c;
        }
        if t3 != 0.0 {
            t += t3 / (t_c * t_c);
        }
        t
    }

    /// r1 + r2 T in ohm m2.
    fn area_resistance(&self) -> f64 {
        self.area_resistance_at(self.temperature_c)
    }

    /// s in volt.
    fn s(&self) -> f64 {
        self.s_at(self.temperature_c)
    }

    /// t in m2/A.
    fn t(&self) -> f64 {
        self.t_at(self.temperature_c)
    }

    /// The reversible voltage of a cell at the temperature `t_c`, in volt.
    fn cell_reversible_voltage_at(&self, t_c: f64) -> f64 {
        match self.reversible_voltage_slope_v_per_c {
            Some(k) if k != 0.0 => self.reversible_voltage_v + k * (t_c - self.temperature_c),
            _ => self.reversible_voltage_v,
        }
    }

    /// The coefficients of the circuit at the temperature `t_c` (degrees
    /// Celsius): (E, R, a, b), the reversible voltage N u_rev(T) in volt,
    /// the ohmic resistance in ohm, and (a, b) of the overvoltage of
    /// activation. At `temperature_c` they are the very numbers (the same
    /// operations in the same order) of [`Self::stack_reversible_voltage_v`],
    /// [`Self::resistance_ohm`] and [`Self::activation`].
    pub fn at(&self, t_c: f64) -> (f64, f64, f64, f64) {
        if let Some(tafel) = &self.tafel {
            let t0 = self.temperature_c;
            let (s, inverse_i0) = tafel.activation_at(t_c, t0);
            return (
                self.n() * self.cell_reversible_voltage_at(t_c),
                self.n() * tafel.area_resistance_at(t_c, t0) / self.electrode_area_m2,
                self.n() * s,
                inverse_i0 / self.electrode_area_m2,
            );
        }
        (
            self.n() * self.cell_reversible_voltage_at(t_c),
            self.n() * self.area_resistance_at(t_c) / self.electrode_area_m2,
            self.n() * self.s_at(t_c),
            self.t_at(t_c) / self.electrode_area_m2,
        )
    }

    /// The limits of the temperature signal, (minimum, maximum), when the
    /// stack has a signal and both limits (which validation requires).
    pub fn temperature_limits(&self) -> Option<(f64, f64)> {
        match (
            &self.temperature_signal,
            self.minimum_temperature_c,
            self.maximum_temperature_c,
        ) {
            (Some(_), Some(lo), Some(hi)) => Some((lo, hi)),
            _ => None,
        }
    }

    /// The ohmic resistance of the stack in ohm.
    pub fn resistance_ohm(&self) -> f64 {
        if self.tafel.is_some() {
            return self.at(self.temperature_c).1;
        }
        self.n() * self.area_resistance() / self.electrode_area_m2
    }

    /// The reversible voltage of the stack in volt.
    pub fn stack_reversible_voltage_v(&self) -> f64 {
        self.n() * self.reversible_voltage_v
    }

    /// Whether the cell is given in the physical Tafel form (`tafel`).
    pub fn is_tafel(&self) -> bool {
        self.tafel.is_some()
    }

    /// (a, b) of the overvoltage of activation of the stack, a log10(b |I|
    /// + 1) with the sign of I: a = N s in volt, b = t / A in 1/A.
    pub fn activation(&self) -> (f64, f64) {
        if self.tafel.is_some() {
            let (_, _, a, b) = self.at(self.temperature_c);
            return (a, b);
        }
        (self.n() * self.s(), self.t() / self.electrode_area_m2)
    }

    /// The checks of `temperature_signal`, its limits and the slope of the
    /// reversible voltage, and of the coefficients over the whole range of the
    /// signal (r is linear in T, s a parabola in T, t a parabola in 1/T, so the
    /// ends and the vertex are enough).
    fn check_temperature_range(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = &self.name;
        if let Some(k) = self.reversible_voltage_slope_v_per_c {
            if !k.is_finite() {
                range_error(
                    d,
                    p,
                    name,
                    "reversible_voltage_slope_v_per_c",
                    k,
                    "Use a finite slope in volt per degree Celsius (about -8.5e-4 for water at \
                     room temperature).",
                );
            }
        }
        if self.temperature_signal.is_none() {
            for (field, v) in [
                ("minimum_temperature_c", self.minimum_temperature_c),
                ("maximum_temperature_c", self.maximum_temperature_c),
            ] {
                if v.is_some() {
                    order_error(
                        d,
                        format!("{p}.{field}"),
                        format!("\"{name}\" has {field} without temperature_signal"),
                        "Give the stack a temperature_signal, or remove the limits: without a \
                         signal the temperature is temperature_c.",
                    );
                }
            }
            return;
        }
        let (lo, hi) = match (self.minimum_temperature_c, self.maximum_temperature_c) {
            (Some(lo), Some(hi)) => (lo, hi),
            (lo, hi) => {
                for (field, v) in [("minimum_temperature_c", lo), ("maximum_temperature_c", hi)] {
                    if v.is_none() {
                        order_error(
                            d,
                            format!("{p}.{field}"),
                            format!("\"{name}\" has temperature_signal without {field}"),
                            "Give both minimum_temperature_c and maximum_temperature_c: the \
                             range over which the coefficients are checked, and to which the \
                             signal is limited.",
                        );
                    }
                }
                return;
            }
        };
        let mut ok = true;
        for (field, v) in [("minimum_temperature_c", lo), ("maximum_temperature_c", hi)] {
            if !v.is_finite() || v <= -273.15 {
                range_error(
                    d,
                    p,
                    name,
                    field,
                    v,
                    "Use a finite temperature above -273.15 degrees Celsius.",
                );
                ok = false;
            }
        }
        if !ok {
            return;
        }
        if lo >= hi {
            order_error(
                d,
                format!("{p}.maximum_temperature_c"),
                format!(
                    "maximum_temperature_c ({hi}) of \"{name}\" is not greater than \
                     minimum_temperature_c ({lo})"
                ),
                "Use maximum_temperature_c > minimum_temperature_c.",
            );
            return;
        }
        let t0 = self.temperature_c;
        if t0.is_finite() && (t0 < lo || t0 > hi) {
            range_error(
                d,
                p,
                name,
                "temperature_c",
                t0,
                "temperature_c is the temperature before the controls are evaluated: it must \
                 lie within minimum_temperature_c and maximum_temperature_c.",
            );
        }
        if self.tafel.is_some() {
            // A value of the block that is wrong has been named already.
            if d.iter().any(|x| x.path.starts_with(&format!("{p}.tafel"))) {
                return;
            }
            // In kelvin: a range through 0 degrees Celsius is fine; r, s and
            // t are positive at every temperature, and monotone in 1/T, so
            // the ends are enough to see a number that is not finite.
            for t in [lo, hi] {
                let (e, r, a, b) = self.at(t);
                if ![e, r, a, b].iter().all(|v| v.is_finite()) || r <= 0.0 || a <= 0.0 || b <= 0.0 {
                    range_error(
                        d,
                        p,
                        name,
                        "tafel",
                        t,
                        "The coefficients of the Tafel form must be finite and positive over the \
                         whole range from minimum_temperature_c to maximum_temperature_c: check \
                         the activation energies and membrane_arrhenius_k, or narrow the range.",
                    );
                    return;
                }
            }
            return;
        }
        let [_, t2, t3] = self.current_density_coefficients.unwrap_or_default();
        let divides = t2 != 0.0 || t3 != 0.0;
        if divides && lo <= 0.0 && 0.0 <= hi {
            range_error(
                d,
                p,
                name,
                "minimum_temperature_c",
                lo,
                "t2/T and t3/T^2 divide by the temperature: the range must not contain 0 degrees \
                 Celsius. Move the limits to one side of 0, or set t2 and t3 to 0.",
            );
            return;
        }
        let r_ends = [self.area_resistance_at(lo), self.area_resistance_at(hi)];
        if r_ends.iter().any(|r| !positive(*r)) {
            range_error(
                d,
                p,
                name,
                "ohmic_coefficients",
                r_ends[0].min(r_ends[1]),
                "r1 + r2 T, the resistance of a cell times its area, must be > 0 over the whole \
                 range from minimum_temperature_c to maximum_temperature_c.",
            );
        }
        let [_, s2, s3] = self.overvoltage_coefficients.unwrap_or_default();
        let mut s_points = vec![lo, hi];
        if s3 != 0.0 {
            let vertex = -s2 / (2.0 * s3);
            if vertex > lo && vertex < hi {
                s_points.push(vertex);
            }
        }
        let s_min = s_points
            .iter()
            .map(|&t| self.s_at(t))
            .fold(f64::INFINITY, min_keeping_nan);
        if s_min < 0.0 || s_min.is_nan() {
            range_error(
                d,
                p,
                name,
                "overvoltage_coefficients",
                s_min,
                "s1 + s2 T + s3 T^2 must be >= 0 over the whole range from \
                 minimum_temperature_c to maximum_temperature_c.",
            );
        }
        let t_min = if divides {
            // t is a parabola in x = 1/T; the range does not contain 0, so x
            // runs between 1/hi and 1/lo.
            let (x0, x1) = (1.0 / hi, 1.0 / lo);
            let (xa, xb) = (x0.min(x1), x0.max(x1));
            let mut points = vec![xa, xb];
            if t3 != 0.0 {
                let vertex = -t2 / (2.0 * t3);
                if vertex > xa && vertex < xb {
                    points.push(vertex);
                }
            }
            let [t1, _, _] = self.current_density_coefficients.unwrap_or_default();
            points
                .iter()
                .map(|&x| t1 + t2 * x + t3 * x * x)
                .fold(f64::INFINITY, min_keeping_nan)
        } else {
            self.current_density_coefficients.unwrap_or_default()[0]
        };
        if t_min < 0.0 || t_min.is_nan() {
            range_error(
                d,
                p,
                name,
                "current_density_coefficients",
                t_min,
                "t1 + t2/T + t3/T^2 must be >= 0 over the whole range from \
                 minimum_temperature_c to maximum_temperature_c, so that the argument of the \
                 logarithm stays above 1. Narrow the range.",
            );
        }
    }

    /// The checks of the fields that both forms share.
    fn check_common(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = &self.name;
        if let Some(c) = self.double_layer_capacitance_f_per_m2 {
            if !positive(c) {
                range_error(
                    d,
                    p,
                    name,
                    "double_layer_capacitance_f_per_m2",
                    c,
                    "The double layer capacitance must be > 0 F/m2. Omit the field for none.",
                );
            }
        }
        let eta = self.faraday_efficiency;
        if eta.is_nan() || eta <= 0.0 || eta > 1.0 {
            range_error(
                d,
                p,
                name,
                "faraday_efficiency",
                eta,
                "The Faraday efficiency is a share: 0 < faraday_efficiency <= 1.",
            );
        }
    }

    /// The checks of the Tafel form (format 0.22).
    fn check_tafel(&self, t: &TafelParameters, p: &str, d: &mut Vec<Diagnostic>) {
        let name = &self.name;
        if t.electrons == 0 {
            range_error(
                d,
                p,
                name,
                "tafel.electrons",
                0.0,
                "Give the number of electrons of the reaction, 2 for water.",
            );
        }
        for (side, e) in [("anode", &t.anode), ("cathode", &t.cathode)] {
            let i0 = e.exchange_current_density_a_per_m2;
            if !positive(i0) {
                range_error(
                    d,
                    p,
                    name,
                    &format!("tafel.{side}.exchange_current_density_a_per_m2"),
                    i0,
                    "The exchange current density must be a finite number > 0 A/m2.",
                );
            }
            let alpha = e.charge_transfer_coefficient;
            if !positive(alpha) {
                range_error(
                    d,
                    p,
                    name,
                    &format!("tafel.{side}.charge_transfer_coefficient"),
                    alpha,
                    "The charge transfer coefficient must be a finite number > 0 (0.5 is usual).",
                );
            }
            let ea = e.activation_energy_j_per_mol;
            if !ea.is_finite() || ea < 0.0 {
                range_error(
                    d,
                    p,
                    name,
                    &format!("tafel.{side}.activation_energy_j_per_mol"),
                    ea,
                    "The activation energy must be a finite number >= 0 J/mol. Omit the field \
                     for an exchange current density that does not depend on the temperature.",
                );
            }
        }
        for (field, v) in [
            (
                "membrane_area_resistance_ohm_m2",
                t.membrane_area_resistance_ohm_m2,
            ),
            (
                "other_area_resistance_ohm_m2",
                t.other_area_resistance_ohm_m2,
            ),
        ] {
            if !v.is_finite() || v < 0.0 {
                range_error(
                    d,
                    p,
                    name,
                    &format!("tafel.{field}"),
                    v,
                    "An area resistance must be a finite number >= 0 ohm m2.",
                );
            }
        }
        if !t.membrane_arrhenius_k.is_finite() {
            range_error(
                d,
                p,
                name,
                "tafel.membrane_arrhenius_k",
                t.membrane_arrhenius_k,
                "Use a finite number in kelvin (0 for a membrane that does not depend on the \
                 temperature).",
            );
        }
        if t.membrane_area_resistance_ohm_m2 + t.other_area_resistance_ohm_m2 <= 0.0 {
            range_error(
                d,
                p,
                name,
                "tafel.membrane_area_resistance_ohm_m2",
                t.membrane_area_resistance_ohm_m2,
                "The membrane and the other area resistance together must be > 0 ohm m2: a \
                 cell without a resistance has no ohmic branch.",
            );
        }
        // The coefficients at temperature_c must be numbers (the ends of the
        // range of a temperature signal are checked by the range).
        if d.iter().all(|x| !x.path.starts_with(&format!("{p}.tafel"))) {
            let (e, r, a, b) = self.at(self.temperature_c);
            if ![e, r, a, b].iter().all(|v| v.is_finite()) || r <= 0.0 || a <= 0.0 || b <= 0.0 {
                range_error(
                    d,
                    p,
                    name,
                    "tafel",
                    self.temperature_c,
                    "The coefficients of the Tafel form must be finite and positive at \
                     temperature_c.",
                );
            }
        }
    }

    /// The double layer capacitance of the stack in farad, when given.
    pub fn capacitance_f(&self) -> Option<f64> {
        self.double_layer_capacitance_f_per_m2
            .map(|c| c * self.electrode_area_m2 / self.n())
    }

    /// The voltage of the stack at the current `i` in the steady state.
    pub fn voltage_v(&self, i: f64) -> f64 {
        let (a, b) = self.activation();
        self.stack_reversible_voltage_v()
            + self.resistance_ohm() * i
            + i.signum() * a * (b * i.abs() + 1.0).log10()
    }

    /// Hydrogen made per ampere of the stack, in mol/s/A: eta N / (2 F).
    pub fn hydrogen_per_ampere(&self) -> f64 {
        self.faraday_efficiency * self.n() / (2.0 * FARADAY_C_PER_MOL)
    }

    /// The control blocks that give its signals: <name>.i (A), <name>.v
    /// (V), <name>.p (W) and <name>.h2_mol_per_s; with a temperature signal
    /// also <name>.initial_temperature_c (degrees Celsius, the constant
    /// `temperature_c`, which an integrator that makes the temperature takes
    /// as its start value).
    pub fn controls(&self) -> Vec<Control> {
        let n = |s: &str| format!("{}.{s}", self.name);
        let mut controls = vec![
            Control::Measurement(Measurement {
                name: n("i"),
                quantity: Quantity::BranchCurrent {
                    component: self.name.clone(),
                    terminal: None,
                    phase: None,
                },
            }),
            Control::Measurement(Measurement {
                name: n("v"),
                quantity: Quantity::BranchVoltage {
                    component: self.name.clone(),
                    phase: None,
                },
            }),
            Control::Product(Product {
                name: n("p"),
                inputs: vec![n("v"), n("i")],
            }),
            Control::Gain(Gain {
                name: n("h2_mol_per_s"),
                input: n("i"),
                gain: self.hydrogen_per_ampere(),
            }),
        ];
        if self.temperature_signal.is_some() {
            controls.push(Control::Constant(Constant {
                name: n("initial_temperature_c"),
                value: self.temperature_c,
            }));
        }
        controls
    }
}

impl ComponentSpec for ElectrolyzerStack {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "electrolyzer_stack"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_16
    }
    fn two_nodes(&self) -> Option<&[String; 2]> {
        Some(&self.nodes)
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        match &self.temperature_signal {
            Some(s) => vec![("temperature_signal", s.as_str())],
            None => Vec::new(),
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = &self.name;
        if self.cells_in_series == 0 {
            range_error(
                d,
                p,
                name,
                "cells_in_series",
                0.0,
                "Give at least one cell.",
            );
        }
        if !positive(self.electrode_area_m2) {
            range_error(
                d,
                p,
                name,
                "electrode_area_m2",
                self.electrode_area_m2,
                "The electrode area of the stack must be > 0 m2: the area of a cell times the \
                 number of cells in parallel.",
            );
        }
        if !self.reversible_voltage_v.is_finite() {
            range_error(
                d,
                p,
                name,
                "reversible_voltage_v",
                self.reversible_voltage_v,
                "Use a finite number.",
            );
        }
        let ulleberg = [
            (
                "ohmic_coefficients",
                self.ohmic_coefficients.map(|c| c.to_vec()),
            ),
            (
                "overvoltage_coefficients",
                self.overvoltage_coefficients.map(|c| c.to_vec()),
            ),
            (
                "current_density_coefficients",
                self.current_density_coefficients.map(|c| c.to_vec()),
            ),
        ];
        for (field, values) in &ulleberg {
            for (k, v) in values.iter().flatten().enumerate() {
                if !v.is_finite() {
                    range_error(
                        d,
                        p,
                        name,
                        &format!("{field}[{k}]"),
                        *v,
                        "Use a finite number.",
                    );
                }
            }
        }
        let written: Vec<&str> = ulleberg
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(f, _)| *f)
            .collect();
        match (&self.tafel, written.len()) {
            (Some(_), 0) | (None, 3) => {}
            (Some(_), _) => {
                for field in &written {
                    d.push(Diagnostic::error(
                        "E291",
                        format!("{p}.{field}"),
                        format!(
                            "\"{name}\" has both \"tafel\" and \"{field}\": the cell is in the \
                             physical Tafel form or in the form of Ulleberg, not both"
                        ),
                        "Remove \"tafel\", or remove ohmic_coefficients, overvoltage_coefficients \
                         and current_density_coefficients.",
                    ));
                }
            }
            (None, 0) => d.push(Diagnostic::error(
                "E291",
                format!("{p}.tafel"),
                format!(
                    "\"{name}\" has neither \"tafel\" nor the coefficients of the form of Ulleberg"
                ),
                "Give the physical Tafel form in \"tafel\", or all of ohmic_coefficients, \
                 overvoltage_coefficients and current_density_coefficients.",
            )),
            (None, _) => {
                for (field, v) in &ulleberg {
                    if v.is_none() {
                        d.push(Diagnostic::error(
                            "E291",
                            format!("{p}.{field}"),
                            format!(
                                "\"{name}\" has some coefficients of the form of Ulleberg but not \
                                 \"{field}\""
                            ),
                            "Give all of ohmic_coefficients, overvoltage_coefficients and \
                             current_density_coefficients, or the physical Tafel form in \"tafel\".",
                        ));
                    }
                }
            }
        }
        let t_ok = self.temperature_c.is_finite() && self.temperature_c > -273.15;
        if let Some(tafel) = &self.tafel {
            if !t_ok {
                range_error(
                    d,
                    p,
                    name,
                    "temperature_c",
                    self.temperature_c,
                    "Use a finite temperature above -273.15 degrees Celsius.",
                );
                return;
            }
            self.check_tafel(tafel, p, d);
            self.check_temperature_range(p, d);
            self.check_common(p, d);
            return;
        }
        if written.len() != 3 {
            self.check_common(p, d);
            return;
        }
        if !self.temperature_c.is_finite() || self.temperature_c == 0.0 {
            range_error(
                d,
                p,
                name,
                "temperature_c",
                self.temperature_c,
                "Use a finite temperature in degrees Celsius other than 0 (t2/T and t3/T^2 \
                 divide by it).",
            );
            return;
        }
        if !positive(self.area_resistance()) {
            range_error(
                d,
                p,
                name,
                "ohmic_coefficients",
                self.area_resistance(),
                "r1 + r2 T, the resistance of a cell times its area, must be > 0 at \
                 temperature_c.",
            );
        }
        if self.s() < 0.0 || self.s().is_nan() {
            range_error(
                d,
                p,
                name,
                "overvoltage_coefficients",
                self.s(),
                "s1 + s2 T + s3 T^2 must be >= 0 at temperature_c.",
            );
        }
        if self.t() < 0.0 || self.t().is_nan() {
            range_error(
                d,
                p,
                name,
                "current_density_coefficients",
                self.t(),
                "t1 + t2/T + t3/T^2 must be >= 0 at temperature_c, so that the argument of \
                 the logarithm stays above 1.",
            );
        }
        self.check_temperature_range(p, d);
        self.check_common(p, d);
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "electrolyzer_stack",
            category: "circuit",
            summary: "Stack of electrolysis cells in series (version 0.16): the cell voltage u(j) = u_rev + (r1 + r2 T) j + (s1 + s2 T + s3 T^2) log10((t1 + t2/T + t3/T^2) j + 1) of the current density j = I/A at the temperature T (degrees Celsius, the form of Ulleberg 2003), times cells_in_series. From version 0.22 the cell may instead be given in the physical Tafel form of PEM cells with `tafel` (electrodes with exchange current densities and charge transfer coefficients, the area resistance of the membrane with an Arrhenius dependence, the temperature in kelvin; not together with the three coefficient fields). Circuit: the ohmic resistance, the overvoltage of activation (solved within each stage, no table) in parallel with the optional double layer capacitance, and the reversible voltage, in series from nodes[0] to nodes[1]. The steady-state initialization solves its dc operating point (with the dc side of a converter, at the power of its operating point). Signals <name>.i (A), <name>.v (V), <name>.p (W) and <name>.h2_mol_per_s (faraday_efficiency * cells_in_series * I / (2 F)), and with temperature_signal <name>.initial_temperature_c (degC, the constant temperature_c, for the start value of the integrator that makes the temperature). Before the controls at t = 0 and in the dc and phasor solutions the temperature is temperature_c. A negative current continues the overvoltage as an odd function: put a diode in front where the voltage can fall below the reversible voltage.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("cells_in_series", "", true, "Number of cells in series, >= 1."),
                p("electrode_area_m2", "m2", true, "Electrode area of the stack, > 0: the area of a cell times the number of cells in parallel. The current density is I / electrode_area_m2."),
                p("reversible_voltage_v", "V", true, "Reversible voltage of a cell, u_rev."),
                p("ohmic_coefficients", "ohm m2, ohm m2/degC", false, "[r1, r2]: r1 + r2 T > 0. The form of Ulleberg: this and the next two fields are needed together, without tafel, and not allowed with it (E291)."),
                p("overvoltage_coefficients", "V, V/degC, V/degC2", false, "[s1, s2, s3]: s = s1 + s2 T + s3 T^2 >= 0, the factor of the base-10 logarithm."),
                p("current_density_coefficients", "m2/A, m2 degC/A, m2 degC2/A", false, "[t1, t2, t3]: t = t1 + t2/T + t3/T^2 >= 0."),
                p("tafel", "", false, "The physical Tafel form of a PEM cell (version 0.22), in place of the three coefficient fields: {electrons (n, >= 1), anode and cathode: {exchange_current_density_a_per_m2 (> 0, at temperature_c), charge_transfer_coefficient (> 0), activation_energy_j_per_mol (>= 0, default 0)}, membrane_area_resistance_ohm_m2 (>= 0, at temperature_c), membrane_arrhenius_k (K, default 0), other_area_resistance_ohm_m2 (>= 0, default 0)}. The membrane and the other resistance together are > 0. With the temperature in kelvin: s = ln10 R_g T/(n F) (1/alpha_a + 1/alpha_c), 1/b = i0,eff (the mean of the two exchange current densities weighted by 1/alpha), r = r_m(T) + r_o, r_m(T) = r_m(T0) exp(B (1/T - 1/T0)), i0(T) = i0(T0) exp(-E_a/R_g (1/T - 1/T0)), T0 = temperature_c; the range of a temperature signal may contain 0 degC."),
                p("temperature_c", "degC", true, "Temperature of the stack, a number other than 0 (above -273.15 with tafel, whose values are those at this temperature). With temperature_signal: the temperature before the controls are evaluated at t = 0 and in the dc and phasor solutions (within the limits), and the reference of reversible_voltage_slope_v_per_c."),
                p("double_layer_capacitance_f_per_m2", "F/m2", false, "Double layer capacitance per electrode area of a cell, > 0, across the overvoltage of activation (the stack has c A / cells_in_series). When omitted: none."),
                p("faraday_efficiency", "", false, "Share of the current that makes hydrogen, 0 < eta <= 1. Default 1."),
                p("temperature_signal", "degC", false, "Name of the control signal that gives the temperature (version 0.22). It is read at a grid point, limited to [minimum_temperature_c, maximum_temperature_c] (warning W272 counts the grid points outside) and held over the next step; a change of the resistance is handled as a switching action without an event. Needs both limits. When omitted: the temperature is temperature_c."),
                p("minimum_temperature_c", "degC", false, "Lower limit of the temperature signal (version 0.22), > -273.15. Needed with temperature_signal, and only then. The coefficients are checked over the whole range."),
                p("maximum_temperature_c", "degC", false, "Upper limit of the temperature signal (version 0.22), > minimum_temperature_c. Needed with temperature_signal, and only then."),
                p("reversible_voltage_slope_v_per_c", "V/degC", false, "Slope k of the reversible voltage of a cell: u_rev(T) = reversible_voltage_v + k (T - temperature_c) (version 0.22). Default 0."),
            ]),
            example: json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
                "cells_in_series": 200, "electrode_area_m2": 2.5, "reversible_voltage_v": 1.18,
                "ohmic_coefficients": [2.18e-4, -4.25e-7], "overvoltage_coefficients": [0.11793, 0.0, 0.0],
                "current_density_coefficients": [-0.14529, 11.794, 395.68], "temperature_c": 70.0,
                "double_layer_capacitance_f_per_m2": 2.0, "faraday_efficiency": 0.98}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack() -> ElectrolyzerStack {
        let mut example = ElectrolyzerStack::info().example;
        example.as_object_mut().unwrap().remove("type");
        serde_json::from_value(example).expect("the example reads")
    }

    #[test]
    fn the_stack_scales_the_cell_by_its_cells_and_area() {
        let s = stack();
        let (n, a, t) = (200.0, 2.5, 70.0);
        let j: f64 = 3000.0;
        let cell = 1.18
            + (2.18e-4 - 4.25e-7 * t) * j
            + 0.11793 * ((-0.14529 + 11.794 / t + 395.68 / (t * t)) * j + 1.0).log10();
        let v = s.voltage_v(j * a);
        assert!((v - n * cell).abs() <= 1e-12 * v, "{v} {}", n * cell);
        assert!((s.capacitance_f().unwrap() - 2.0 * a / n).abs() < 1e-15);
        assert!(
            (s.hydrogen_per_ampere() * 2.0 * FARADAY_C_PER_MOL - 0.98 * n).abs() < 1e-9,
            "{}",
            s.hydrogen_per_ampere()
        );
        // Odd below 0.
        assert!(
            (s.voltage_v(-10.0) - 2.0 * s.stack_reversible_voltage_v() + s.voltage_v(10.0)).abs()
                < 1e-9
        );
    }

    #[test]
    fn at_temperature_c_the_coefficients_are_those_of_the_constant_stack_to_the_bit() {
        for slope in [None, Some(0.0), Some(-8.5e-4)] {
            let mut s = stack();
            s.reversible_voltage_slope_v_per_c = slope;
            let (e, r, a, b) = s.at(s.temperature_c);
            assert_eq!(e.to_bits(), s.stack_reversible_voltage_v().to_bits());
            assert_eq!(r.to_bits(), s.resistance_ohm().to_bits());
            let (ca, cb) = s.activation();
            assert_eq!((a.to_bits(), b.to_bits()), (ca.to_bits(), cb.to_bits()));
        }
    }

    #[test]
    fn the_reversible_voltage_follows_its_slope_from_temperature_c() {
        let mut s = stack();
        s.reversible_voltage_slope_v_per_c = Some(-8.5e-4);
        let (e, ..) = s.at(80.0);
        assert!((e - 200.0 * (1.18 - 8.5e-4 * 10.0)).abs() < 1e-12);
        // The other coefficients are the equation at 80 degC.
        let (_, r, a, b) = s.at(80.0);
        assert!((r - 200.0 * (2.18e-4 - 4.25e-7 * 80.0) / 2.5).abs() < 1e-15);
        assert!((a - 200.0 * 0.11793).abs() < 1e-12);
        assert!((b - (-0.14529 + 11.794 / 80.0 + 395.68 / 6400.0) / 2.5).abs() < 1e-15);
    }

    #[test]
    fn the_initial_temperature_signal_exists_only_with_a_temperature_signal() {
        let mut s = stack();
        s.temperature_signal = None;
        assert!(s
            .controls()
            .iter()
            .all(|c| c.name() != "EL1.initial_temperature_c"));
        s.temperature_signal = Some("T".to_string());
        assert!(s
            .controls()
            .iter()
            .any(|c| c.name() == "EL1.initial_temperature_c"));
    }

    /// The PEM cell of the literature (25 cells of 0.6 m2 at 60 degC).
    fn pem() -> ElectrolyzerStack {
        serde_json::from_value(json!({"name": "PEM1", "nodes": ["dc", "gnd"],
            "cells_in_series": 25, "electrode_area_m2": 0.6, "temperature_c": 60.0,
            "reversible_voltage_v": 1.19912, "reversible_voltage_slope_v_per_c": -8.5e-4,
            "tafel": {"electrons": 2,
                "anode": {"exchange_current_density_a_per_m2": 0.10000001, "charge_transfer_coefficient": 0.5},
                "cathode": {"exchange_current_density_a_per_m2": 2780.0, "charge_transfer_coefficient": 0.5},
                "membrane_area_resistance_ohm_m2": 1.1101e-5, "membrane_arrhenius_k": 1268.0,
                "other_area_resistance_ohm_m2": 1.0381e-6}}))
        .expect("the PEM stack reads")
    }

    /// The Tafel cell written out from its equation, with the "+ 1" of the
    /// component: (E, R, a, b) of the stack at `t` degrees Celsius.
    fn pem_by_hand(s: &ElectrolyzerStack, t: f64) -> (f64, f64, f64, f64) {
        let tafel = s.tafel.as_ref().unwrap();
        let (k, k0) = (t + 273.15, s.temperature_c + 273.15);
        let x = 1.0 / k - 1.0 / k0;
        let n = f64::from(s.cells_in_series);
        let r = tafel.membrane_area_resistance_ohm_m2 * (tafel.membrane_arrhenius_k * x).exp()
            + tafel.other_area_resistance_ohm_m2;
        let ln_i0 = |e: &TafelElectrode| {
            e.exchange_current_density_a_per_m2.ln()
                - e.activation_energy_j_per_mol / GAS_J_PER_MOL_K * x
        };
        let (wa, wc) = (
            1.0 / tafel.anode.charge_transfer_coefficient,
            1.0 / tafel.cathode.charge_transfer_coefficient,
        );
        let i0 = ((wa * ln_i0(&tafel.anode) + wc * ln_i0(&tafel.cathode)) / (wa + wc)).exp();
        let slope = std::f64::consts::LN_10 * GAS_J_PER_MOL_K * k
            / (f64::from(tafel.electrons) * FARADAY_C_PER_MOL)
            * (wa + wc);
        (
            n * (s.reversible_voltage_v - 8.5e-4 * (t - s.temperature_c)),
            n * r / s.electrode_area_m2,
            n * slope,
            1.0 / (i0 * s.electrode_area_m2),
        )
    }

    fn validate_one(s: &ElectrolyzerStack) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        s.check_parameters("components[0]", &mut d);
        d
    }

    #[test]
    fn the_tafel_coefficients_follow_the_temperature_in_kelvin() {
        let mut s = pem();
        // An exchange current density with an activation energy as well.
        {
            let t = s.tafel.as_mut().unwrap();
            t.anode.activation_energy_j_per_mol = 40e3;
            t.cathode.activation_energy_j_per_mol = 20e3;
        }
        for t in [-10.0, 0.0, 20.0, 60.0, 90.0, 95.0] {
            let (e, r, a, b) = s.at(t);
            let (he, hr, ha, hb) = pem_by_hand(&s, t);
            for (x, y) in [(e, he), (r, hr), (a, ha), (b, hb)] {
                assert!((x - y).abs() <= 1e-13 * y.abs(), "{t}: {x} {y}");
            }
        }
        // i0 grows with the temperature by the Arrhenius law: b falls.
        assert!(s.at(80.0).3 < s.at(60.0).3 && s.at(60.0).3 < s.at(40.0).3);
        // Without an activation energy b does not depend on T.
        let s = pem();
        assert_eq!(s.at(20.0).3.to_bits(), s.at(90.0).3.to_bits());
    }

    #[test]
    fn at_temperature_c_the_tafel_coefficients_are_those_of_the_constant_stack_to_the_bit() {
        let s = pem();
        let (e, r, a, b) = s.at(s.temperature_c);
        assert_eq!(e.to_bits(), s.stack_reversible_voltage_v().to_bits());
        assert_eq!(r.to_bits(), s.resistance_ohm().to_bits());
        let (ca, cb) = s.activation();
        assert_eq!((a.to_bits(), b.to_bits()), (ca.to_bits(), cb.to_bits()));
    }

    #[test]
    fn a_tafel_stack_in_a_range_through_0_degrees_is_valid() {
        let mut s = pem();
        s.temperature_signal = Some("T".to_string());
        s.minimum_temperature_c = Some(-10.0);
        s.maximum_temperature_c = Some(95.0);
        assert!(validate_one(&s).is_empty(), "{:?}", validate_one(&s));
        let (_, r, a, b) = s.at(0.0);
        assert!(r.is_finite() && a > 0.0 && b > 0.0);
        s.temperature_c = 0.0;
        assert!(validate_one(&s).is_empty());
    }

    #[test]
    fn the_two_forms_exclude_each_other() {
        let codes = |s: &ElectrolyzerStack| -> Vec<(String, String)> {
            validate_one(s)
                .into_iter()
                .map(|d| (d.code.to_string(), d.path))
                .collect()
        };
        assert!(codes(&stack()).is_empty());
        assert!(codes(&pem()).is_empty());
        // Both.
        let mut both = pem();
        both.ohmic_coefficients = Some([1e-4, 0.0]);
        both.overvoltage_coefficients = Some([0.1, 0.0, 0.0]);
        both.current_density_coefficients = Some([0.1, 0.0, 0.0]);
        assert_eq!(
            codes(&both),
            [
                "ohmic_coefficients",
                "overvoltage_coefficients",
                "current_density_coefficients"
            ]
            .map(|f| ("E291".to_string(), format!("components[0].{f}")))
        );
        // Neither.
        let mut neither = pem();
        neither.tafel = None;
        neither.temperature_c = 70.0;
        assert_eq!(
            codes(&neither),
            [("E291".to_string(), "components[0].tafel".to_string())]
        );
        // One of the three missing.
        let mut part = stack();
        part.overvoltage_coefficients = None;
        assert_eq!(
            codes(&part),
            [(
                "E291".to_string(),
                "components[0].overvoltage_coefficients".to_string()
            )]
        );
    }

    #[test]
    fn the_tafel_values_are_checked() {
        let bad = |edit: &dyn Fn(&mut TafelParameters), path: &str| {
            let mut s = pem();
            edit(s.tafel.as_mut().unwrap());
            let d = validate_one(&s);
            assert_eq!(d.len(), 1, "{path}: {d:?}");
            assert_eq!((d[0].code, d[0].path.as_str()), ("E130", path));
        };
        bad(&|t| t.electrons = 0, "components[0].tafel.electrons");
        bad(
            &|t| t.anode.exchange_current_density_a_per_m2 = 0.0,
            "components[0].tafel.anode.exchange_current_density_a_per_m2",
        );
        bad(
            &|t| t.cathode.exchange_current_density_a_per_m2 = -1.0,
            "components[0].tafel.cathode.exchange_current_density_a_per_m2",
        );
        bad(
            &|t| t.anode.charge_transfer_coefficient = 0.0,
            "components[0].tafel.anode.charge_transfer_coefficient",
        );
        bad(
            &|t| t.cathode.charge_transfer_coefficient = f64::NAN,
            "components[0].tafel.cathode.charge_transfer_coefficient",
        );
        bad(
            &|t| t.cathode.activation_energy_j_per_mol = -1.0,
            "components[0].tafel.cathode.activation_energy_j_per_mol",
        );
        bad(
            &|t| t.membrane_area_resistance_ohm_m2 = -1e-6,
            "components[0].tafel.membrane_area_resistance_ohm_m2",
        );
        bad(
            &|t| t.other_area_resistance_ohm_m2 = -1e-6,
            "components[0].tafel.other_area_resistance_ohm_m2",
        );
        bad(
            &|t| t.membrane_arrhenius_k = f64::INFINITY,
            "components[0].tafel.membrane_arrhenius_k",
        );
        bad(
            &|t| {
                t.membrane_area_resistance_ohm_m2 = 0.0;
                t.other_area_resistance_ohm_m2 = 0.0;
            },
            "components[0].tafel.membrane_area_resistance_ohm_m2",
        );
        // A membrane alone, or the other resistance alone, is a resistance.
        let mut s = pem();
        s.tafel.as_mut().unwrap().other_area_resistance_ohm_m2 = 0.0;
        assert!(validate_one(&s).is_empty());
        let mut s = pem();
        s.tafel.as_mut().unwrap().membrane_area_resistance_ohm_m2 = 0.0;
        assert!(validate_one(&s).is_empty());
        // Not above absolute zero.
        let mut s = pem();
        s.temperature_c = -273.15;
        assert_eq!(validate_one(&s)[0].path, "components[0].temperature_c");
    }
}
