//! The electrolyzer stack (format 0.16): the empirical voltage of a cell as
//! a function of its current density and temperature (the form of Ulleberg
//! 2003), scaled to a stack of cells in series, with an optional double
//! layer capacitance across the overvoltage of activation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{ComponentInitialization, ComponentSpec};
use crate::catalog::{p, with, ComponentInfo, COMMON_SIGN};
use crate::check::{positive, range_error};
use crate::controls::{Control, Gain, Measurement, Product, Quantity};
use crate::diagnostic::Diagnostic;
use crate::version::FormatVersion;

/// The Faraday constant in C/mol (CODATA 2018, exact).
pub const FARADAY_C_PER_MOL: f64 = 96485.33212;

fn default_faraday_efficiency() -> f64 {
    1.0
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
    /// a cell times its area is r1 + r2 T (> 0).
    pub ohmic_coefficients: [f64; 2],
    /// [s1, s2, s3] in volt, volt per degree Celsius and volt per degree
    /// Celsius squared: s = s1 + s2 T + s3 T^2 (>= 0).
    pub overvoltage_coefficients: [f64; 3],
    /// [t1, t2, t3] in m2/A, m2 degC/A and m2 degC2/A: t = t1 + t2/T +
    /// t3/T^2 (>= 0).
    pub current_density_coefficients: [f64; 3],
    /// Temperature of the stack in degrees Celsius (not 0).
    pub temperature_c: f64,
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

impl ElectrolyzerStack {
    fn n(&self) -> f64 {
        f64::from(self.cells_in_series)
    }

    /// r1 + r2 T in ohm m2.
    fn area_resistance(&self) -> f64 {
        let [r1, r2] = self.ohmic_coefficients;
        r1 + r2 * self.temperature_c
    }

    /// s in volt.
    fn s(&self) -> f64 {
        let [s1, s2, s3] = self.overvoltage_coefficients;
        let t = self.temperature_c;
        s1 + s2 * t + s3 * t * t
    }

    /// t in m2/A.
    fn t(&self) -> f64 {
        let [t1, t2, t3] = self.current_density_coefficients;
        let t = self.temperature_c;
        t1 + t2 / t + t3 / (t * t)
    }

    /// The ohmic resistance of the stack in ohm.
    pub fn resistance_ohm(&self) -> f64 {
        self.n() * self.area_resistance() / self.electrode_area_m2
    }

    /// The reversible voltage of the stack in volt.
    pub fn stack_reversible_voltage_v(&self) -> f64 {
        self.n() * self.reversible_voltage_v
    }

    /// (a, b) of the overvoltage of activation of the stack, a log10(b |I|
    /// + 1) with the sign of I: a = N s in volt, b = t / A in 1/A.
    pub fn activation(&self) -> (f64, f64) {
        (self.n() * self.s(), self.t() / self.electrode_area_m2)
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
    /// (V), <name>.p (W) and <name>.h2_mol_per_s.
    pub fn controls(&self) -> Vec<Control> {
        let n = |s: &str| format!("{}.{s}", self.name);
        vec![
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
        ]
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
        let all = [
            ("reversible_voltage_v", self.reversible_voltage_v),
            ("ohmic_coefficients[0]", self.ohmic_coefficients[0]),
            ("ohmic_coefficients[1]", self.ohmic_coefficients[1]),
            (
                "overvoltage_coefficients[0]",
                self.overvoltage_coefficients[0],
            ),
            (
                "overvoltage_coefficients[1]",
                self.overvoltage_coefficients[1],
            ),
            (
                "overvoltage_coefficients[2]",
                self.overvoltage_coefficients[2],
            ),
            (
                "current_density_coefficients[0]",
                self.current_density_coefficients[0],
            ),
            (
                "current_density_coefficients[1]",
                self.current_density_coefficients[1],
            ),
            (
                "current_density_coefficients[2]",
                self.current_density_coefficients[2],
            ),
        ];
        for (field, v) in all {
            if !v.is_finite() {
                range_error(d, p, name, field, v, "Use a finite number.");
            }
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
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "electrolyzer_stack",
            category: "circuit",
            summary: "Stack of electrolysis cells in series (version 0.16): the cell voltage u(j) = u_rev + (r1 + r2 T) j + (s1 + s2 T + s3 T^2) log10((t1 + t2/T + t3/T^2) j + 1) of the current density j = I/A at the temperature T (degrees Celsius, the form of Ulleberg 2003), times cells_in_series. Circuit: the ohmic resistance, the overvoltage of activation (solved within each stage, no table) in parallel with the optional double layer capacitance, and the reversible voltage, in series from nodes[0] to nodes[1]. The steady-state initialization solves its dc operating point (with the dc side of a converter, at the power of its operating point). Signals <name>.i (A), <name>.v (V), <name>.p (W) and <name>.h2_mol_per_s (faraday_efficiency * cells_in_series * I / (2 F)). A negative current continues the overvoltage as an odd function: put a diode in front where the voltage can fall below the reversible voltage.",
            sign_convention: COMMON_SIGN,
            parameters: with(vec![
                p("cells_in_series", "", true, "Number of cells in series, >= 1."),
                p("electrode_area_m2", "m2", true, "Electrode area of the stack, > 0: the area of a cell times the number of cells in parallel. The current density is I / electrode_area_m2."),
                p("reversible_voltage_v", "V", true, "Reversible voltage of a cell, u_rev."),
                p("ohmic_coefficients", "ohm m2, ohm m2/degC", true, "[r1, r2]: r1 + r2 T > 0."),
                p("overvoltage_coefficients", "V, V/degC, V/degC2", true, "[s1, s2, s3]: s = s1 + s2 T + s3 T^2 >= 0, the factor of the base-10 logarithm."),
                p("current_density_coefficients", "m2/A, m2 degC/A, m2 degC2/A", true, "[t1, t2, t3]: t = t1 + t2/T + t3/T^2 >= 0."),
                p("temperature_c", "degC", true, "Temperature of the stack, a number other than 0."),
                p("double_layer_capacitance_f_per_m2", "F/m2", false, "Double layer capacitance per electrode area of a cell, > 0, across the overvoltage of activation (the stack has c A / cells_in_series). When omitted: none."),
                p("faraday_efficiency", "", false, "Share of the current that makes hydrogen, 0 < eta <= 1. Default 1."),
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
}
