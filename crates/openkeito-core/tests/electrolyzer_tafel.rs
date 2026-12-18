//! The physical Tafel form of a PEM cell in an `electrolyzer_stack` (`tafel`,
//! format 0.22), against the equation written out in kelvin: the current of
//! the stack at a voltage at constant temperatures from -10 to 90 degC, a
//! step of the temperature signal from 20 to 80 degC, a range through 0
//! degC, the very same run for a signal that equals `temperature_c`, the
//! steady-state start, and the checks of the new fields.

mod common;

use common::{diagnostics, run_model, Run};
use serde_json::{json, Value};

const GAS: f64 = 8.314462618;
const FARADAY: f64 = 96485.33212;

/// The cell of the physical form, written out from its equation (the values
/// are those of Pfennig et al. 2025, Tables 2 and 6, at 60 degC; the
/// exchange current densities in A/m2).
#[derive(Clone, Copy)]
struct Pem {
    n: f64,
    area: f64,
    t0: f64,
    u_rev: f64,
    slope: f64,
    i0: [f64; 2],
    alpha: [f64; 2],
    ea: [f64; 2],
    electrons: f64,
    r_membrane: f64,
    arrhenius: f64,
    r_other: f64,
}

const PEM: Pem = Pem {
    n: 25.0,
    area: 0.6,
    t0: 60.0,
    u_rev: 1.1991225,
    slope: -8.5e-4,
    i0: [0.10000001, 2780.0],
    alpha: [0.5, 0.5],
    ea: [0.0, 0.0],
    electrons: 2.0,
    r_membrane: 1.1101e-5,
    arrhenius: 1268.0,
    r_other: 1.0381e-6,
};

/// The same with activation energies and other coefficients.
const PEM_ARRHENIUS: Pem = Pem {
    alpha: [0.7, 0.4],
    ea: [40e3, 20e3],
    ..PEM
};

impl Pem {
    /// (E, R, a, b) of the stack at `t` degrees Celsius.
    fn coefficients(&self, t: f64) -> (f64, f64, f64, f64) {
        let (k, k0) = (t + 273.15, self.t0 + 273.15);
        let x = 1.0 / k - 1.0 / k0;
        let r = self.r_membrane * (self.arrhenius * x).exp() + self.r_other;
        let w = [1.0 / self.alpha[0], 1.0 / self.alpha[1]];
        let ln_i0 = |s: usize| self.i0[s].ln() - self.ea[s] / GAS * x;
        let i0 = ((w[0] * ln_i0(0) + w[1] * ln_i0(1)) / (w[0] + w[1])).exp();
        let s = std::f64::consts::LN_10 * GAS * k / (self.electrons * FARADAY) * (w[0] + w[1]);
        (
            self.n * (self.u_rev + self.slope * (t - self.t0)),
            self.n * r / self.area,
            self.n * s,
            1.0 / (i0 * self.area),
        )
    }

    fn voltage(&self, t: f64, i: f64) -> f64 {
        let (e, r, a, b) = self.coefficients(t);
        e + r * i + a * (b * i + 1.0).log10()
    }

    /// The current at the voltage `v`, by bisection to the last bits.
    fn current(&self, t: f64, v: f64) -> f64 {
        let (e, r, ..) = self.coefficients(t);
        let (mut lo, mut hi) = (0.0, (v - e) / r);
        for _ in 0..300 {
            let mid = 0.5 * (lo + hi);
            if self.voltage(t, mid) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    /// The component, with a temperature signal in [lo, hi] when given.
    fn json(&self, signal: Option<(&str, f64, f64)>, c_per_m2: Option<f64>) -> Value {
        let mut anode = json!({"exchange_current_density_a_per_m2": self.i0[0],
            "charge_transfer_coefficient": self.alpha[0]});
        let mut cathode = json!({"exchange_current_density_a_per_m2": self.i0[1],
            "charge_transfer_coefficient": self.alpha[1]});
        if self.ea[0] != 0.0 {
            anode["activation_energy_j_per_mol"] = self.ea[0].into();
        }
        if self.ea[1] != 0.0 {
            cathode["activation_energy_j_per_mol"] = self.ea[1].into();
        }
        let mut v = json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
            "cells_in_series": self.n as u32, "electrode_area_m2": self.area,
            "temperature_c": self.t0, "reversible_voltage_v": self.u_rev,
            "reversible_voltage_slope_v_per_c": self.slope,
            "tafel": {"electrons": self.electrons as u32, "anode": anode, "cathode": cathode,
                "membrane_area_resistance_ohm_m2": self.r_membrane,
                "membrane_arrhenius_k": self.arrhenius,
                "other_area_resistance_ohm_m2": self.r_other}});
        if let Some((name, lo, hi)) = signal {
            v["temperature_signal"] = name.into();
            v["minimum_temperature_c"] = lo.into();
            v["maximum_temperature_c"] = hi.into();
        }
        if let Some(c) = c_per_m2 {
            v["double_layer_capacitance_f_per_m2"] = c.into();
        }
        v
    }
}

fn model(
    method: &str,
    h: f64,
    end: f64,
    components: Vec<Value>,
    controls: Vec<Value>,
    outputs: Vec<Value>,
) -> Value {
    json!({"format": "openkeito-model", "version": "0.22",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method},
        "components": components, "controls": controls, "outputs": outputs})
}

fn column(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|r| r[k]).collect()
}

fn dc(v: f64) -> Value {
    json!({"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
        "waveform": {"type": "dc", "value": v}})
}

fn current_output() -> Vec<Value> {
    vec![json!({"type": "branch_current", "component": "EL1"})]
}

#[test]
fn the_current_at_a_constant_temperature_is_that_of_the_equation_in_kelvin() {
    let mut worst: f64 = 0.0;
    for pem in [PEM, PEM_ARRHENIUS] {
        for t in [-10.0, 0.0, 20.0, 40.0, 60.0, 80.0, 90.0] {
            // The voltage that draws 1.5 A/cm2 at that temperature.
            let v = pem.voltage(t, 1.5e4 * pem.area);
            let m = model(
                "2s-dirk",
                1e-5,
                2e-4,
                vec![dc(v), pem.json(Some(("T", -10.0, 95.0)), None)],
                vec![json!({"type": "constant", "name": "T", "value": t})],
                current_output(),
            );
            let run = run_model(&m);
            let i = *column(&run, "I(EL1)").last().unwrap();
            let exact = pem.current(t, v);
            assert!((exact - 1.5e4 * pem.area).abs() <= 1e-9 * exact);
            worst = worst.max((i - exact).abs() / exact);
            assert!((i - exact).abs() <= 1e-9 * exact, "{t}: {i} {exact}");
        }
    }
    eprintln!("worst relative current error {worst:e}");
}

#[test]
fn a_step_of_the_temperature_from_20_to_80_degc_follows_the_equation() {
    let (h, t_s, end) = (1e-5, 5e-4, 1e-3);
    for pem in [PEM, PEM_ARRHENIUS] {
        for method in ["2s-dirk", "trapezoidal"] {
            let v = pem.voltage(20.0, 1.0e4 * pem.area);
            let m = model(
                method,
                h,
                end,
                vec![dc(v), pem.json(Some(("T", -10.0, 95.0)), None)],
                vec![
                    json!({"type": "step", "name": "T", "time_s": t_s, "before": 20.0, "after": 80.0}),
                ],
                current_output(),
            );
            let run = run_model(&m);
            let i = column(&run, "I(EL1)");
            let (before, after) = (pem.current(20.0, v), pem.current(80.0, v));
            assert!(
                (after - before).abs() > 0.05 * before,
                "the step must matter: {before} {after}"
            );
            let mut worst: f64 = 0.0;
            for (t, i) in run.t.iter().zip(&i) {
                // The signal at a grid point holds over the next step.
                let exact = if *t <= t_s + 0.5 * h { before } else { after };
                worst = worst.max((i - exact).abs() / exact);
            }
            eprintln!("{method}: worst relative current error {worst:e}");
            assert!(worst <= 1e-9, "{method}: {worst}");
            assert!(run.stats.warnings.is_empty(), "{:?}", run.stats.warnings);
        }
    }
}

#[test]
fn a_temperature_that_crosses_0_degc_needs_no_special_care() {
    let pem = PEM_ARRHENIUS;
    let v = pem.voltage(-5.0, 0.8e4 * pem.area);
    let m = model(
        "2s-dirk",
        1e-5,
        2e-3,
        vec![dc(v), pem.json(Some(("T", -10.0, 95.0)), None)],
        vec![json!({"type": "ramp", "name": "T", "initial": -5.0, "slope_per_s": 20000.0})],
        current_output(),
    );
    let run = run_model(&m);
    let i = column(&run, "I(EL1)");
    for (k, (t, i)) in run.t.iter().zip(&i).enumerate().skip(1) {
        // The signal at the grid point before holds over this step.
        let temperature = (-5.0 + 20000.0 * run.t[k - 1]).clamp(-10.0, 95.0);
        let exact = pem.current(temperature, v);
        assert!(
            (i - exact).abs() <= 1e-9 * exact,
            "t = {t}, T = {temperature}: {i} {exact}"
        );
    }
    // The ramp passes 0 degC at 0.25 ms and ends at 35 degC.
    assert!(run.t.iter().any(|t| (*t - 2.5e-4).abs() < 1e-9));
    assert!(run.stats.warnings.is_empty(), "{:?}", run.stats.warnings);
}

#[test]
fn a_signal_that_equals_temperature_c_gives_the_very_same_run() {
    for pem in [PEM, PEM_ARRHENIUS] {
        for method in ["2s-dirk", "trapezoidal"] {
            let v = pem.voltage(60.0, 1.5e4 * pem.area);
            let build = |signal: bool| {
                let stack = if signal {
                    pem.json(Some(("T", 20.0, 95.0)), Some(2.0))
                } else {
                    pem.json(None, Some(2.0))
                };
                let controls = if signal {
                    vec![json!({"type": "constant", "name": "T", "value": 60.0})]
                } else {
                    vec![]
                };
                let source = json!({"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
                    "waveform": {"type": "step", "time_s": 5e-4, "before": v, "after": 0.97 * v}});
                model(
                    method,
                    1e-5,
                    1e-3,
                    vec![source, stack],
                    controls,
                    current_output(),
                )
            };
            let plain = run_model(&build(false));
            let signal = run_model(&build(true));
            assert_eq!(plain.rows.len(), signal.rows.len());
            for (a, b) in plain.rows.iter().zip(&signal.rows) {
                let bits = |r: &Vec<f64>| r.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(a), bits(b), "{method}");
            }
            assert_eq!(plain.stats.warnings.len(), signal.stats.warnings.len());
        }
    }
}

#[test]
fn the_steady_state_start_solves_the_dc_point_of_the_physical_form() {
    let pem = PEM;
    let v = pem.voltage(60.0, 1.2e4 * pem.area);
    let mut m = model(
        "2s-dirk",
        1e-5,
        1e-4,
        vec![dc(v), pem.json(None, Some(2.0))],
        vec![],
        current_output(),
    );
    m["simulation"]["initialization"] = "steady_state".into();
    let run = run_model(&m);
    let i = column(&run, "I(EL1)");
    let exact = pem.current(60.0, v);
    assert!((i[0] - exact).abs() <= 1e-9 * exact, "{} {exact}", i[0]);
    assert!((i[i.len() - 1] - exact).abs() <= 1e-9 * exact);
}

fn checked(f: impl FnOnce(&mut Value)) -> Vec<(String, String)> {
    let mut s = PEM.json(Some(("T", -10.0, 95.0)), None);
    f(&mut s);
    let m = model(
        "2s-dirk",
        1e-5,
        1e-4,
        vec![dc(40.0), s],
        vec![json!({"type": "constant", "name": "T", "value": 60.0})],
        current_output(),
    );
    diagnostics(&m)
        .into_iter()
        .filter(|d| d.severity == openkeito_model::Severity::Error)
        .map(|d| (d.code.to_string(), d.path))
        .collect()
}

#[test]
fn the_two_forms_are_exclusive_and_one_is_needed() {
    assert!(checked(|_| {}).is_empty());
    let at = |f: &str| format!("components[1].{f}");
    // Both forms.
    assert_eq!(
        checked(|s| {
            s["ohmic_coefficients"] = json!([2.18e-4, -4.25e-7]);
            s["overvoltage_coefficients"] = json!([0.11793, 0.0, 0.0]);
            s["current_density_coefficients"] = json!([0.3, 0.0, 0.0]);
        }),
        vec![
            ("E291".to_string(), at("ohmic_coefficients")),
            ("E291".to_string(), at("overvoltage_coefficients")),
            ("E291".to_string(), at("current_density_coefficients")),
        ]
    );
    // One coefficient field beside tafel.
    assert_eq!(
        checked(|s| s["ohmic_coefficients"] = json!([2.18e-4, -4.25e-7])),
        vec![("E291".to_string(), at("ohmic_coefficients"))]
    );
    // Neither.
    assert_eq!(
        checked(|s| {
            s.as_object_mut().unwrap().remove("tafel");
        }),
        vec![("E291".to_string(), at("tafel"))]
    );
    // Some of the coefficients of Ulleberg, without tafel.
    assert_eq!(
        checked(|s| {
            let o = s.as_object_mut().unwrap();
            o.remove("tafel");
            o.insert("ohmic_coefficients".into(), json!([2.18e-4, -4.25e-7]));
        }),
        vec![
            ("E291".to_string(), at("overvoltage_coefficients")),
            ("E291".to_string(), at("current_density_coefficients")),
        ]
    );
}

#[test]
fn the_values_of_the_tafel_form_are_checked() {
    let one = |path: &str| vec![("E130".to_string(), format!("components[1].tafel.{path}"))];
    assert_eq!(
        checked(|s| s["tafel"]["electrons"] = 0.into()),
        one("electrons")
    );
    assert_eq!(
        checked(|s| s["tafel"]["anode"]["exchange_current_density_a_per_m2"] = 0.0.into()),
        one("anode.exchange_current_density_a_per_m2")
    );
    assert_eq!(
        checked(|s| s["tafel"]["cathode"]["exchange_current_density_a_per_m2"] = (-1.0).into()),
        one("cathode.exchange_current_density_a_per_m2")
    );
    assert_eq!(
        checked(|s| s["tafel"]["anode"]["charge_transfer_coefficient"] = 0.0.into()),
        one("anode.charge_transfer_coefficient")
    );
    assert_eq!(
        checked(|s| s["tafel"]["cathode"]["charge_transfer_coefficient"] = (-0.5).into()),
        one("cathode.charge_transfer_coefficient")
    );
    assert_eq!(
        checked(|s| s["tafel"]["membrane_area_resistance_ohm_m2"] = (-1e-6).into()),
        one("membrane_area_resistance_ohm_m2")
    );
    assert_eq!(
        checked(|s| s["tafel"]["other_area_resistance_ohm_m2"] = (-1e-6).into()),
        one("other_area_resistance_ohm_m2")
    );
    assert_eq!(
        checked(|s| {
            s["tafel"]["membrane_area_resistance_ohm_m2"] = 0.0.into();
            s["tafel"]["other_area_resistance_ohm_m2"] = 0.0.into();
        }),
        one("membrane_area_resistance_ohm_m2")
    );
    // A membrane alone and a plate alone are resistances.
    assert!(checked(|s| s["tafel"]["other_area_resistance_ohm_m2"] = 0.0.into()).is_empty());
    assert!(checked(|s| s["tafel"]["membrane_area_resistance_ohm_m2"] = 0.0.into()).is_empty());
    // An unknown field of the block.
    let m = {
        let mut s = PEM.json(None, None);
        s["tafel"]["anode"]["exchange_current"] = 1.0.into();
        model(
            "2s-dirk",
            1e-5,
            1e-4,
            vec![dc(40.0), s],
            vec![],
            current_output(),
        )
    };
    assert!(!diagnostics(&m).is_empty());
}

#[test]
fn a_range_through_0_degc_and_a_temperature_of_0_are_valid_in_kelvin() {
    assert!(checked(|s| s["minimum_temperature_c"] = (-100.0).into()).is_empty());
    assert!(checked(|s| {
        s["temperature_c"] = 0.0.into();
        s["tafel"]["membrane_area_resistance_ohm_m2"] = 2e-5.into();
    })
    .is_empty());
    // Not above absolute zero.
    assert_eq!(
        checked(|s| s["minimum_temperature_c"] = (-273.15).into()),
        vec![(
            "E130".to_string(),
            "components[1].minimum_temperature_c".to_string()
        )]
    );
    // An activation energy that overflows at the end of the range.
    assert_eq!(
        checked(|s| {
            s["tafel"]["anode"]["activation_energy_j_per_mol"] = 1e30.into();
            s["minimum_temperature_c"] = (-100.0).into();
        }),
        vec![("E130".to_string(), "components[1].tafel".to_string())]
    );
}

#[test]
fn tafel_needs_format_0_22() {
    let with = |version: &str| {
        let mut m = model(
            "2s-dirk",
            1e-5,
            1e-4,
            vec![dc(40.0), PEM.json(None, None)],
            vec![],
            current_output(),
        );
        // The slope of the reversible voltage is of 0.22, too: leave it out.
        m["components"][1]
            .as_object_mut()
            .unwrap()
            .remove("reversible_voltage_slope_v_per_c");
        m["version"] = version.into();
        diagnostics(&m)
    };
    let old = with("0.21");
    assert_eq!(old.len(), 1, "{old:#?}");
    assert_eq!(
        (old[0].code, old[0].path.as_str()),
        ("E102", "components[1].tafel")
    );
    assert!(old[0].hint.starts_with("Set \"version\": \"0.22\"."));
    assert!(with("0.22").is_empty());
}
