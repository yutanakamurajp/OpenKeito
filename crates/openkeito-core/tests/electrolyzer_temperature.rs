//! The temperature of an electrolyzer stack as a control signal
//! (`temperature_signal`, format 0.22): the coefficients E, R, a and b that
//! follow it against the equation of the cell at that temperature, the
//! very same run as without a signal when the signal is `temperature_c`, the
//! limits of the signal, the signal `<name>.initial_temperature_c` and the
//! checks of the range.

mod common;

use common::{diagnostics, run_model, try_run, Run};
use serde_json::{json, Value};

/// The cell and the stack, written out from the equation of the model
/// (r1 + r2 T) j + (s1 + s2 T + s3 T^2) log10((t1 + t2/T + t3/T^2) j + 1).
#[derive(Clone, Copy)]
struct Stack {
    n: f64,
    area: f64,
    u_rev: f64,
    slope: f64,
    t0: f64,
    r: [f64; 2],
    s: [f64; 3],
    t: [f64; 3],
}

/// Two sets: the alkaline one of Cantisani et al. (arXiv:2311.09882, Table
/// I), and one with every term of r, s and t in use.
const SETS: [Stack; 2] = [
    Stack {
        n: 200.0,
        area: 2.5,
        u_rev: 1.18,
        slope: -8.5e-4,
        t0: 40.0,
        r: [2.18e-4, -4.25e-7],
        s: [0.11793, 0.0, 0.0],
        t: [-0.14529, 11.794, 395.68],
    },
    Stack {
        n: 120.0,
        area: 0.8,
        u_rev: 1.23,
        slope: -8.5e-4,
        t0: 40.0,
        r: [1.5e-4, -3e-7],
        s: [0.08, 1e-4, 2e-6],
        t: [0.01, 2.0, 30.0],
    },
];

impl Stack {
    /// (E, R, a, b) at the temperature `t`.
    fn coefficients(&self, t: f64) -> (f64, f64, f64, f64) {
        (
            self.n * (self.u_rev + self.slope * (t - self.t0)),
            self.n * (self.r[0] + self.r[1] * t) / self.area,
            self.n * (self.s[0] + self.s[1] * t + self.s[2] * t * t),
            (self.t[0] + self.t[1] / t + self.t[2] / (t * t)) / self.area,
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

    /// The component, with its temperature from `signal` within [lo, hi]
    /// when given.
    fn json(&self, signal: Option<(&str, f64, f64)>, c_per_m2: Option<f64>) -> Value {
        let mut v = json!({"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
            "cells_in_series": self.n as u32, "electrode_area_m2": self.area,
            "reversible_voltage_v": self.u_rev, "ohmic_coefficients": self.r,
            "overvoltage_coefficients": self.s, "current_density_coefficients": self.t,
            "temperature_c": self.t0});
        if let Some((name, lo, hi)) = signal {
            v["temperature_signal"] = name.into();
            v["minimum_temperature_c"] = lo.into();
            v["maximum_temperature_c"] = hi.into();
            v["reversible_voltage_slope_v_per_c"] = self.slope.into();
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

fn warning_codes(run: &Run) -> Vec<&str> {
    run.stats.warnings.iter().map(|d| d.code).collect()
}

fn current_output() -> Vec<Value> {
    vec![json!({"type": "branch_current", "component": "EL1"})]
}

#[test]
fn a_step_of_the_temperature_moves_e_r_a_and_b_to_the_equation_at_the_new_temperature() {
    let (h, t_s, end) = (1e-5, 5e-4, 1e-3);
    for stack in SETS {
        for method in ["2s-dirk", "trapezoidal"] {
            // The voltage that draws 0.2 A/cm2 at 40 degC, held through the step.
            let v = stack.voltage(40.0, 0.2e4 * stack.area);
            let m = model(
                method,
                h,
                end,
                vec![dc(v), stack.json(Some(("T", 20.0, 95.0)), None)],
                vec![
                    json!({"type": "step", "name": "T", "time_s": t_s, "before": 40.0, "after": 80.0}),
                ],
                current_output(),
            );
            let run = run_model(&m);
            let i = column(&run, "I(EL1)");
            let (before, after) = (stack.current(40.0, v), stack.current(80.0, v));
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
            assert!(warning_codes(&run).is_empty(), "{:?}", run.stats.warnings);
        }
    }
}

#[test]
fn the_stack_with_its_capacitance_settles_to_the_equation_at_the_new_temperature() {
    let stack = SETS[1];
    let v = stack.voltage(40.0, 0.2e4 * stack.area);
    for method in ["2s-dirk", "trapezoidal"] {
        let m = model(
            method,
            2e-6,
            4e-3,
            vec![dc(v), stack.json(Some(("T", 20.0, 95.0)), Some(2.0))],
            vec![
                json!({"type": "step", "name": "T", "time_s": 1e-3, "before": 40.0, "after": 70.0}),
            ],
            current_output(),
        );
        let run = run_model(&m);
        let i = column(&run, "I(EL1)");
        let exact = stack.current(70.0, v);
        let last = *i.last().unwrap();
        assert!(
            (last - exact).abs() <= 1e-8 * exact,
            "{method}: {last} {exact}"
        );
        // Settled at the first temperature before the step (the capacitance
        // starts uncharged).
        let k = run.t.iter().position(|t| *t >= 1e-3).unwrap();
        let start = stack.current(40.0, v);
        assert!(
            (i[k] - start).abs() <= 1e-8 * start,
            "{method}: {} {start}",
            i[k]
        );
    }
}

#[test]
fn a_signal_equal_to_temperature_c_gives_the_very_same_run_as_none() {
    let stack = SETS[0];
    let v1 = stack.voltage(40.0, 0.1e4 * stack.area);
    let v2 = stack.voltage(40.0, 0.4e4 * stack.area);
    for (method, h) in [("2s-dirk", 2e-5), ("trapezoidal", 2e-5)] {
        let run = |signal: bool| {
            let mut plain = stack.json(None, Some(2.0));
            if signal {
                plain = stack.json(Some(("T", 20.0, 95.0)), Some(2.0));
                // The slope is 0 in the plain stack: leave it out here too.
                plain
                    .as_object_mut()
                    .unwrap()
                    .remove("reversible_voltage_slope_v_per_c");
            }
            let m = model(
                method,
                h,
                0.02,
                vec![
                    json!({"type": "voltage_source", "name": "V", "nodes": ["e", "gnd"],
                        "waveform": {"type": "step", "time_s": 0.01, "before": v1, "after": v2}}),
                    json!({"type": "resistor", "name": "R", "nodes": ["e", "dc"], "resistance_ohm": 1e-2}),
                    plain,
                ],
                if signal {
                    vec![json!({"type": "constant", "name": "T", "value": 40.0})]
                } else {
                    vec![]
                },
                vec![
                    json!({"type": "branch_current", "component": "EL1"}),
                    json!({"type": "node_voltage", "node": "dc"}),
                ],
            );
            run_model(&m)
        };
        let (with, without) = (run(true), run(false));
        assert_eq!(with.columns, without.columns);
        assert_eq!(with.t, without.t);
        assert_eq!(with.rows, without.rows, "{method}");
        let s = |r: &Run| {
            (
                r.stats.factorizations,
                r.stats.solves,
                r.stats.operating_point_iterations,
                r.stats.max_operating_point_iterations,
                r.stats.resolves,
                r.stats.steps,
                format!("{:?}", r.stats.events),
                format!("{:?}", r.stats.warnings),
            )
        };
        assert_eq!(s(&with), s(&without), "{method}");
        assert!(with.stats.operating_point_iterations > 0);
    }
}

#[test]
fn a_signal_outside_its_limits_is_held_at_the_limit_with_w272() {
    let stack = SETS[0];
    let v = stack.voltage(40.0, 0.2e4 * stack.area);
    let run = |signal: Value, lo: f64, hi: f64| {
        let m = model(
            "2s-dirk",
            1e-5,
            2e-3,
            vec![dc(v), stack.json(Some(("T", lo, hi)), None)],
            vec![signal],
            current_output(),
        );
        run_model(&m)
    };
    // Above the maximum from 1 ms on: the same as the maximum itself.
    let above = run(
        json!({"type": "step", "name": "T", "time_s": 1e-3, "before": 40.0, "after": 120.0}),
        20.0,
        95.0,
    );
    let at_max = run(
        json!({"type": "step", "name": "T", "time_s": 1e-3, "before": 40.0, "after": 95.0}),
        20.0,
        95.0,
    );
    assert_eq!(column(&above, "I(EL1)"), column(&at_max, "I(EL1)"));
    assert!(at_max.stats.warnings.is_empty());
    let w: Vec<_> = above
        .stats
        .warnings
        .iter()
        .filter(|d| d.code == "W272")
        .collect();
    assert_eq!(w.len(), 1, "{:?}", above.stats.warnings);
    // Read at the start of each step from 1 ms to 1.99 ms: 100 grid points
    // (the three elements of the stack count once).
    assert!(
        w[0].message
            .contains("EL1:r (below the minimum at 0 and above the maximum at 100 grid points)"),
        "{}",
        w[0].message
    );
    assert!(w[0].message.contains("electrolyzer stack"));
    // Below the minimum.
    let below = run(
        json!({"type": "step", "name": "T", "time_s": 1e-3, "before": 40.0, "after": -50.0}),
        20.0,
        95.0,
    );
    let at_min = run(
        json!({"type": "step", "name": "T", "time_s": 1e-3, "before": 40.0, "after": 20.0}),
        20.0,
        95.0,
    );
    assert_eq!(column(&below, "I(EL1)"), column(&at_min, "I(EL1)"));
    assert!(below.stats.warnings.iter().any(|d| d.code == "W272"
        && d.message
            .contains("below the minimum at 100 and above the maximum at 0")));
}

#[test]
fn a_signal_that_is_not_a_number_stops_the_run_with_e251() {
    let stack = SETS[0];
    let v = stack.voltage(40.0, 0.2e4 * stack.area);
    for (name, controls) in [
        (
            "NaN",
            json!([{"type": "constant", "name": "m", "value": -1.0},
                {"type": "function", "name": "T", "inputs": ["m"], "function": "sqrt"}]),
        ),
        (
            "Inf",
            json!([{"type": "constant", "name": "m", "value": 1e308},
                {"type": "gain", "name": "T", "input": "m", "gain": 1e10}]),
        ),
    ] {
        let m = model(
            "2s-dirk",
            1e-5,
            1e-3,
            vec![dc(v), stack.json(Some(("T", 20.0, 95.0)), None)],
            controls.as_array().unwrap().clone(),
            current_output(),
        );
        let err = try_run(&m).err().expect(name);
        assert_eq!(err.to_diagnostic().code, "E251", "{name}");
    }
}

#[test]
fn the_start_temperature_signal_starts_an_integrator_without_a_jump() {
    // dT/dt = 4000 K/s per kA of the stack current, from temperature_c: no
    // jump of the coefficients at t = 0 (no W220, no E171), and the
    // temperature follows the integral of the current it heats with.
    let stack = SETS[1];
    let v = stack.voltage(40.0, 0.2e4 * stack.area);
    for method in ["2s-dirk", "trapezoidal"] {
        let m = model(
            method,
            1e-5,
            5e-3,
            vec![dc(v), stack.json(Some(("T", 20.0, 95.0)), None)],
            vec![
                json!({"type": "gain", "name": "heat", "input": "EL1.i", "gain": 4.0}),
                json!({"type": "integrator", "name": "T", "input": "heat",
                    "initial_value": "EL1.initial_temperature_c"}),
            ],
            vec![
                json!({"type": "branch_current", "component": "EL1"}),
                json!({"type": "signal", "signal": "T"}),
                json!({"type": "signal", "signal": "EL1.initial_temperature_c"}),
            ],
        );
        let run = run_model(&m);
        assert!(
            warning_codes(&run).is_empty(),
            "{method}: {:?}",
            run.stats.warnings
        );
        let (t, i0) = (column(&run, "S(T)"), column(&run, "I(EL1)"));
        assert_eq!(column(&run, "S(EL1.initial_temperature_c)")[0], 40.0);
        assert_eq!(t[0], 40.0);
        // The first row is the steady state of the equation at 40 degC.
        let start = stack.current(40.0, v);
        assert!((i0[0] - start).abs() <= 1e-9 * start, "{method}");
        // The stack warms up and draws more current at a constant voltage.
        assert!(*t.last().unwrap() > 45.0, "{method}: {}", t.last().unwrap());
        assert!(i0.last().unwrap() > &i0[0]);
        // The last current is the equation at the last temperature held (the
        // signal of the grid point before): within the temperature of one step.
        let n = t.len();
        let exact = stack.current(t[n - 2], v);
        assert!(
            (i0[n - 1] - exact).abs() <= 1e-8 * exact,
            "{method}: {} {exact}",
            i0[n - 1]
        );
    }
}

#[test]
fn a_model_without_the_signal_has_no_initial_temperature_signal() {
    let stack = SETS[0];
    let mut m = model(
        "2s-dirk",
        1e-5,
        1e-4,
        vec![dc(1500.0), stack.json(None, None)],
        vec![],
        vec![json!({"type": "signal", "signal": "EL1.initial_temperature_c"})],
    );
    let d = diagnostics(&m);
    assert!(d.iter().any(|d| d.code == "E170"), "{d:#?}");
    m["outputs"] = json!([{"type": "signal", "signal": "EL1.i"}]);
    assert!(diagnostics(&m).is_empty());
}

fn checked(f: impl FnOnce(&mut Value)) -> Vec<(String, String)> {
    let stack = SETS[0];
    let mut s = stack.json(Some(("T", 20.0, 95.0)), None);
    f(&mut s);
    let m = model(
        "2s-dirk",
        1e-5,
        1e-4,
        vec![dc(1500.0), s],
        vec![json!({"type": "constant", "name": "T", "value": 40.0})],
        current_output(),
    );
    diagnostics(&m)
        .into_iter()
        .filter(|d| d.severity == openkeito_model::Severity::Error)
        .map(|d| (d.code.to_string(), d.path))
        .collect()
}

#[test]
fn the_limits_of_the_signal_are_checked() {
    assert!(checked(|_| {}).is_empty());
    let one = |code: &str, path: &str| vec![(code.to_string(), format!("components[1].{path}"))];
    // minimum >= maximum.
    assert_eq!(
        checked(|s| s["minimum_temperature_c"] = 95.0.into()),
        one("E132", "maximum_temperature_c")
    );
    // temperature_c outside the range.
    assert_eq!(
        checked(|s| s["temperature_c"] = 99.0.into()),
        one("E130", "temperature_c")
    );
    // Not above absolute zero.
    assert_eq!(
        checked(|s| s["minimum_temperature_c"] = (-273.15).into()),
        one("E130", "minimum_temperature_c")
    );
    // Both limits are needed, and only with a signal.
    assert_eq!(
        checked(|s| {
            s.as_object_mut().unwrap().remove("maximum_temperature_c");
        }),
        one("E132", "maximum_temperature_c")
    );
    assert_eq!(
        checked(|s| {
            let o = s.as_object_mut().unwrap();
            o.remove("temperature_signal");
            o.remove("minimum_temperature_c");
        }),
        one("E132", "maximum_temperature_c")
    );
    // The signal must exist.
    let missing = checked(|s| s["temperature_signal"] = "nothing".into());
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(missing[0].0, "E170");
}

#[test]
fn the_range_may_not_contain_0_degrees_when_t_divides_by_the_temperature() {
    // t2 and t3 of the set divide by T.
    assert_eq!(
        checked(|s| {
            s["minimum_temperature_c"] = (-10.0).into();
        }),
        vec![(
            "E130".to_string(),
            "components[1].minimum_temperature_c".to_string()
        )]
    );
    // Without them a range through 0 is fine as far as r, s and t are.
    assert!(checked(|s| {
        s["minimum_temperature_c"] = (-10.0).into();
        s["current_density_coefficients"] = json!([0.3, 0.0, 0.0]);
    })
    .is_empty());
}

#[test]
fn the_coefficients_must_hold_over_the_whole_range() {
    let one = |code: &str, path: &str| vec![(code.to_string(), format!("components[1].{path}"))];
    // The catalog set has t < 0 above 106.7 degC.
    assert_eq!(
        checked(|s| s["maximum_temperature_c"] = 110.0.into()),
        one("E130", "current_density_coefficients")
    );
    // r1 + r2 T <= 0 within the range, positive at temperature_c.
    assert_eq!(
        checked(|s| {
            s["ohmic_coefficients"] = json!([2e-4, -4e-6]);
            s["temperature_c"] = 30.0.into();
            s["maximum_temperature_c"] = 60.0.into();
        }),
        one("E130", "ohmic_coefficients")
    );
    // s < 0 at the end of the range.
    assert_eq!(
        checked(|s| {
            s["overvoltage_coefficients"] = json!([0.1, -1e-3, 0.0]);
            s["current_density_coefficients"] = json!([0.3, 0.0, 0.0]);
            s["maximum_temperature_c"] = 120.0.into();
        }),
        one("E130", "overvoltage_coefficients")
    );
    // s < 0 at the vertex of the parabola only: s = 0.01 - 0.001 T + 1e-5 T^2
    // is positive at 10 and 200 degC and -0.015 V at 50.
    assert_eq!(
        checked(|s| {
            s["overvoltage_coefficients"] = json!([0.01, -1e-3, 1e-5]);
            s["current_density_coefficients"] = json!([0.3, 0.0, 0.0]);
            s["minimum_temperature_c"] = 10.0.into();
            s["maximum_temperature_c"] = 200.0.into();
            s["temperature_c"] = 10.0.into();
        }),
        one("E130", "overvoltage_coefficients")
    );
    // t < 0 at the vertex in 1/T only: t = 0.9 - 200 x + 1e4 x^2 is 0.15 and
    // 0.9 at 200 and 50 degC and -0.1 at 100.
    assert_eq!(
        checked(|s| {
            s["current_density_coefficients"] = json!([0.9, -200.0, 1e4]);
            s["minimum_temperature_c"] = 50.0.into();
            s["maximum_temperature_c"] = 200.0.into();
            s["temperature_c"] = 50.0.into();
        }),
        one("E130", "current_density_coefficients")
    );
}

#[test]
fn the_new_fields_need_format_0_22() {
    let stack = SETS[0];
    let with = |version: &str, edit: &dyn Fn(&mut Value)| {
        let mut e = stack.json(None, None);
        edit(&mut e);
        let mut m = model(
            "2s-dirk",
            1e-5,
            1e-4,
            vec![dc(1500.0), e],
            vec![json!({"type": "constant", "name": "T", "value": 40.0})],
            current_output(),
        );
        m["version"] = version.into();
        diagnostics(&m)
    };
    // Each field alone, where the rest of the model is valid without the
    // others (the limits only beside the signal, which is checked first).
    let slope = with("0.21", &|e| {
        e["reversible_voltage_slope_v_per_c"] = (-8.5e-4).into()
    });
    assert_eq!(slope.len(), 1, "{slope:#?}");
    assert_eq!(
        (slope[0].code, slope[0].path.as_str()),
        ("E102", "components[1].reversible_voltage_slope_v_per_c")
    );
    let signal = |e: &mut Value| {
        *e = stack.json(Some(("T", 20.0, 95.0)), None);
    };
    let old = with("0.21", &signal);
    assert_eq!(old.len(), 1, "{old:#?}");
    assert_eq!(old[0].code, "E102");
    for field in [
        "temperature_signal",
        "minimum_temperature_c",
        "maximum_temperature_c",
        "reversible_voltage_slope_v_per_c",
    ] {
        assert!(
            old[0].message.contains(field),
            "{field}: {}",
            old[0].message
        );
    }
    assert!(old[0].hint.starts_with("Set \"version\": \"0.22\"."));
    assert!(with("0.22", &signal).is_empty());
}

/// The cost of a temperature that changes at every step (a resistance that
/// is factorized again at every step) against the same temperature through a
/// `sampler` (here every 0.1 s): `cargo test --release -p openkeito-core
/// --test electrolyzer_temperature -- --ignored --nocapture`. A measurement,
/// not a check: it only requires that both runs complete and that the
/// factorizations are those of a matrix that changes at every step and
/// rarely.
#[test]
#[ignore]
fn timing_of_a_temperature_that_changes_at_every_step() {
    let stack = SETS[1];
    let v = stack.voltage(40.0, 0.2e4 * stack.area);
    let end = 1.0;
    for method in ["2s-dirk", "trapezoidal"] {
        let build = |sampled: bool| {
            let mut controls =
                vec![json!({"type": "ramp", "name": "ramp", "initial": 40.0, "slope_per_s": 20.0})];
            let signal = if sampled {
                controls.push(
                    json!({"type": "sampler", "name": "T", "input": "ramp", "period_s": 0.1,
                    "initial_output": 40.0}),
                );
                "T"
            } else {
                "ramp"
            };
            model(
                method,
                1e-5,
                end,
                vec![dc(v), stack.json(Some((signal, 20.0, 95.0)), Some(2.0))],
                controls,
                current_output(),
            )
        };
        let time = |m: &Value| {
            let t = std::time::Instant::now();
            let run = run_model(m);
            (t.elapsed().as_secs_f64(), run.stats)
        };
        let (every, e) = time(&build(false));
        let (sampled, s) = time(&build(true));
        let (constant, c) = {
            let mut m = build(false);
            m["components"][1] = stack.json(None, Some(2.0));
            m["controls"] = json!([]);
            time(&m)
        };
        eprintln!(
            "{method}: {} steps; constant {constant:.3} s ({} factorizations), sampler 0.1 s {sampled:.3} s ({}), every step {every:.3} s ({})",
            e.steps, c.factorizations, s.factorizations, e.factorizations
        );
        assert!(e.factorizations > 10 * s.factorizations);
    }
}

#[test]
fn a_range_through_0_degrees_without_t2_and_t3_runs_at_0_degrees() {
    // t = t1 does not divide by T: the signal may be 0, -0 or tiny.
    let stack = SETS[0];
    let n = stack.n;
    let mut e = stack.json(Some(("T", -10.0, 90.0)), None);
    e["current_density_coefficients"] = json!([0.3, 0.0, 0.0]);
    let v = 1500.0;
    for temperature in [0.0, -0.0, 1e-170] {
        let m = model(
            "2s-dirk",
            1e-5,
            1e-3,
            vec![dc(v), e.clone()],
            vec![
                json!({"type": "step", "name": "T", "time_s": 2e-4, "before": 40.0, "after": temperature}),
            ],
            current_output(),
        );
        assert!(diagnostics(&m).is_empty(), "{temperature}");
        let run = run_model(&m);
        assert!(warning_codes(&run).is_empty(), "{temperature}");
        // The equation at 0 degC: E, R, a and b without a division.
        let (u, k, area) = (stack.u_rev, stack.slope, stack.area);
        let (e0, r, a, b) = (
            n * (u + k * (0.0 - stack.t0)),
            n * stack.r[0] / area,
            n * stack.s[0],
            0.3 / area,
        );
        let f = |i: f64| e0 + r * i + a * (b * i + 1.0).log10();
        let (mut lo, mut hi) = (0.0, (v - e0) / r);
        for _ in 0..300 {
            let mid = 0.5 * (lo + hi);
            if f(mid) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let exact = 0.5 * (lo + hi);
        let last = *column(&run, "I(EL1)").last().unwrap();
        assert!(
            last.is_finite() && (last - exact).abs() <= 1e-9 * exact,
            "{temperature}: {last} {exact}"
        );
    }
}
