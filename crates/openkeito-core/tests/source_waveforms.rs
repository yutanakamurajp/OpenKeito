//! The continuous waveforms of the independent sources (table, ramp, double
//! exponential, Heidler): against their closed forms, and against the same
//! waveform made by control blocks one time step ahead behind a controlled
//! source, which follows its signal one step late.

mod common;

use common::{diagnostics, propagate, run_model, Run};
use serde_json::{json, Value};

const H: f64 = 1e-7;

fn column(r: &Run, name: &str) -> Vec<f64> {
    let k = r.col(name);
    r.rows.iter().map(|row| row[k]).collect()
}

/// A waveform, its closed form and the expression of a control block with
/// the time x.
struct Case {
    waveform: Value,
    exact: fn(f64) -> f64,
    expression: &'static str,
}

/// Times that are whole numbers of steps: the corners lie on grid points.
fn cases() -> Vec<Case> {
    vec![
        Case {
            waveform: json!({"type": "table", "times_s": [2e-6, 3e-6, 7e-6, 2e-5],
                "values": [0.0, 8.0, -3.0, 1.0]}),
            exact: |t| {
                if t <= 2e-6 {
                    0.0
                } else if t <= 3e-6 {
                    8.0 * (t - 2e-6) / 1e-6
                } else if t <= 7e-6 {
                    8.0 - 11.0 * (t - 3e-6) / 4e-6
                } else if t <= 2e-5 {
                    -3.0 + 4.0 * (t - 7e-6) / 1.3e-5
                } else {
                    1.0
                }
            },
            expression: "8e6*max(x - 2e-6, 0) - 1.075e7*max(x - 3e-6, 0) \
                + (2.75e6 + 4/1.3e-5)*max(x - 7e-6, 0) - 4/1.3e-5*max(x - 2e-5, 0)",
        },
        Case {
            waveform: json!({"type": "ramp", "peak": 10.0, "front_time_s": 2e-6,
                "half_value_time_s": 1.2e-5, "start_time_s": 1e-6}),
            exact: |t| {
                let x = t - 1e-6;
                if x <= 0.0 {
                    0.0
                } else if x <= 2e-6 {
                    10.0 * x / 2e-6
                } else {
                    (10.0 - 5.0 * (x - 2e-6) / 1e-5).max(0.0)
                }
            },
            expression: "min(10*max(x - 1e-6, 0)/2e-6, max(10 - 5*(x - 3e-6)/1e-5, 0))",
        },
        Case {
            waveform: json!({"type": "double_exponential", "amplitude": 10.4, "alpha_per_s": 1.4e5,
                "beta_per_s": 5e6, "start_time_s": 1e-6}),
            exact: |t| {
                let x = t - 1e-6;
                if x <= 0.0 {
                    0.0
                } else {
                    10.4 * ((-1.4e5 * x).exp() - (-5e6 * x).exp())
                }
            },
            expression: "10.4*(exp(-1.4e5*max(x - 1e-6, 0)) - exp(-5e6*max(x - 1e-6, 0)))",
        },
        Case {
            waveform: json!({"type": "heidler", "peak": 10.0, "front_time_constant_s": 1.8e-6,
                "decay_time_constant_s": 9e-6, "exponent": 4.0, "start_time_s": 1e-6}),
            exact: |t| {
                let x = t - 1e-6;
                if x <= 0.0 {
                    return 0.0;
                }
                let eta = (-(1.8_f64 / 9.0) * (4.0_f64 * 9.0 / 1.8).powf(0.25)).exp();
                let k = (x / 1.8e-6).powi(4);
                10.0 / eta * k / (1.0 + k) * (-x / 9e-6).exp()
            },
            expression: "10/exp(-0.2*20^0.25)*(max(x - 1e-6, 0)/1.8e-6)^4 \
                /(1 + (max(x - 1e-6, 0)/1.8e-6)^4)*exp(-max(x - 1e-6, 0)/9e-6)",
        },
    ]
}

/// A source of `kind` ("voltage" or "current") with the waveform, and beside
/// it the same circuit with a controlled source of the expression one time
/// step ahead. The circuit: 5 ohm, and with `storage` 2 uH and 0.2 uF.
fn pair(kind: &str, case: &Case, method: &str, storage: bool) -> Run {
    let circuit = |suffix: &str| {
        let n = |s: &str| format!("{s}{suffix}");
        let mut v = vec![
            json!({"type": "resistor", "name": n("R"), "nodes": [n("in"), n("out")],
            "resistance_ohm": 5.0}),
        ];
        if storage {
            v.push(
                json!({"type": "inductor", "name": n("L"), "nodes": [n("out"), n("c")],
                "inductance_h": 2e-6}),
            );
            v.push(
                json!({"type": "capacitor", "name": n("C"), "nodes": [n("c"), "gnd"],
                "capacitance_f": 2e-7}),
            );
            v.push(
                json!({"type": "resistor", "name": n("RP"), "nodes": [n("c"), "gnd"],
                "resistance_ohm": 50.0}),
            );
        } else {
            v.push(
                json!({"type": "resistor", "name": n("RP"), "nodes": [n("out"), "gnd"],
                "resistance_ohm": 7.0}),
            );
        }
        v
    };
    // A voltage source holds [in, gnd], a current source feeds in.
    let nodes = |n: &str| {
        if kind == "voltage" {
            json!([n, "gnd"])
        } else {
            json!(["gnd", n])
        }
    };
    let mut components = vec![
        json!({"type": format!("{kind}_source"), "name": "S", "nodes": nodes("in"),
            "waveform": case.waveform}),
        json!({"type": format!("controlled_{kind}_source"), "name": "S2", "nodes": nodes("in2"),
            "signal": "ahead"}),
    ];
    components.extend(circuit(""));
    components.extend(circuit("2"));
    // One part: the steps of the trapezoidal rule after a corner of the source
    // are then those of both circuits.
    run_model(&json!({"format": "openkeito-model", "version": "0.17",
    "simulation": {"time_step_s": H, "end_time_s": 3e-5, "method": method,
        "partitioning": if storage && method == "trapezoidal" { "off" } else { "auto" }},
    "components": components,
    "controls": [
        // The time of the next grid point.
        {"type": "ramp", "name": "x", "slope_per_s": 1.0, "initial": H},
        {"type": "expression", "name": "ahead", "inputs": ["x"], "expression": case.expression}
    ]}))
}

#[test]
fn the_waveforms_are_their_closed_forms_at_the_grid_points() {
    let mut worst = 0.0_f64;
    for case in cases() {
        for (kind, name) in [("voltage", "V(in)"), ("current", "I(S)")] {
            for method in ["2s-dirk", "trapezoidal"] {
                let r = pair(kind, &case, method, true);
                let got = column(&r, name);
                // The row of t = 0 is the solution over a negligible interval.
                for (t, v) in r.t.iter().zip(&got) {
                    worst = worst.max((v - (case.exact)(*t)).abs());
                }
                assert!(got.iter().any(|v| v.abs() > 5.0));
            }
        }
    }
    println!("largest difference to the closed forms (of a peak of 10): {worst:e}");
    assert!(worst < 1e-12, "{worst:e}");
}

#[test]
fn a_controlled_source_one_step_ahead_gives_the_same_rows() {
    // The controlled source follows its signal one step late along straight
    // lines between grid points. With the expression one step ahead it has
    // the values of the waveform at every grid point. The whole circuit has
    // the same rows where only these values count: without storage, under
    // the trapezoidal rule (its stages lie at the grid points), and under
    // 2S-DIRK for waveforms of straight lines. Curved ones differ within the
    // step by the chord, which the stage of 2S-DIRK at 0.29 h sees, and so do
    // the stages of the trapezoidal rule after a corner: the double
    // exponential is left out there, with its corner at the start, and held
    // against its closed form below.
    let mut rounding = 0.0_f64;
    let mut chord = 0.0_f64;
    for (k, case) in cases().iter().enumerate() {
        for kind in ["voltage", "current"] {
            for (method, storage) in [
                ("2s-dirk", false),
                ("trapezoidal", false),
                ("trapezoidal", true),
                ("2s-dirk", true),
            ] {
                if storage && method == "trapezoidal" && k == 2 {
                    continue;
                }
                let r = pair(kind, case, method, storage);
                let mut worst = 0.0_f64;
                let names = if storage {
                    vec!["V(in)", "V(out)", "V(c)", "I(R)", "I(L)"]
                } else {
                    vec!["V(in)", "V(out)", "I(R)"]
                };
                for name in names {
                    let twin = format!("{}2)", name.trim_end_matches(')'));
                    let (a, b) = (column(&r, name), column(&r, &twin));
                    let scale = a.iter().fold(0.0_f64, |s, v| s.max(v.abs()));
                    // At t = 0 the controlled source already has the value
                    // of the next grid point (0 in these cases).
                    for (x, y) in a.iter().zip(&b) {
                        worst = worst.max((x - y).abs() / scale);
                    }
                }
                let straight = k < 2;
                if storage && method == "2s-dirk" && !straight {
                    // A current source in series with the inductor is left
                    // out: the voltage it forces there is L di/dt, which
                    // sees the chord itself and not its square.
                    if kind == "voltage" {
                        chord = chord.max(worst);
                    }
                } else {
                    rounding = rounding.max(worst);
                }
            }
        }
    }
    println!("rows apart by {rounding:e} (rounding), {chord:e} with the chords under 2S-DIRK");
    assert!(rounding < 1e-11, "{rounding:e}");
    assert!(chord > 1e-6 && chord < 2e-2, "{chord:e}");
}

#[test]
fn a_double_exponential_on_storage_is_its_closed_form_under_the_trapezoidal_rule() {
    // x' = A x + b e^(-a t) is z' = (A + a) z + b with z = x e^(a t), for each
    // of the two exponentials. As a voltage it drives 5 ohm and 2 uH into
    // 0.2 uF beside 50 ohm (x: current, voltage of the capacitance); as a
    // current it is the current of the inductance.
    let (r, l, c, rp) = (5.0, 2e-6, 2e-7, 50.0);
    let case = &cases()[2];
    let terms = [(10.4, 1.4e5), (-10.4, 5e6)];
    let sum = |f: &dyn Fn(f64, f64) -> f64| terms.iter().map(|&(p, a)| f(p, a)).sum::<f64>();
    for (kind, limit) in [("voltage", 5e-3), ("current", 2e-2)] {
        let run = pair(kind, case, "trapezoidal", true);
        let mut worst = 0.0_f64;
        for (name, of) in [("V(in)", 0), ("V(c)", 1), ("I(L)", 2)] {
            let exact = |t: f64| {
                let x = t - 1e-6;
                if x <= 0.0 {
                    return 0.0;
                }
                let (input, i, v) = if kind == "voltage" {
                    let state = |k: usize| {
                        sum(&|p, a| {
                            let m = [[a - r / l, -1.0 / l], [1.0 / c, a - 1.0 / (rp * c)]];
                            propagate(m, [p / l, 0.0], [0.0; 2], x)[k] * (-a * x).exp()
                        })
                    };
                    (sum(&|p, a| p * (-a * x).exp()), state(0), state(1))
                } else {
                    let d = 1.0 / (rp * c);
                    let i = sum(&|p, a| p * (-a * x).exp());
                    let slope = sum(&|p, a| -a * p * (-a * x).exp());
                    let v = sum(&|p, a| p / c * ((-a * x).exp() - (-d * x).exp()) / (d - a));
                    (r * i + l * slope + v, i, v)
                };
                [input, v, i][of]
            };
            let got = column(&run, name);
            let scale = got.iter().fold(0.0_f64, |s, v| s.max(v.abs()));
            // The row at the corner itself shows either side of the jump.
            for (t, v) in run.t.iter().zip(&got) {
                if (t - 1e-6).abs() > 0.5 * H {
                    worst = worst.max((v - exact(*t)).abs() / scale);
                }
            }
        }
        println!("{kind}: {worst:e}");
        assert!(worst < limit, "{kind}: {worst:e}");
    }
}

#[test]
fn the_peak_of_heidler_is_close_to_peak_for_a_short_front() {
    // (n, T1 / T2, the peak over `peak`): the numbers of docs/model.md.
    for (exponent, ratio, expected) in [
        (10.0, 19.0 / 485.0, 0.997),
        (10.0, 0.1, 0.9915),
        (10.0, 0.5, 0.956),
        (10.0, 0.999, 0.915),
        (2.0, 1.8 / 95.0, 1.063),
        (2.0, 0.039, 1.067),
        (2.0, 0.1, 1.05),
        (2.0, 0.5, 0.894),
        (2.0, 0.999, 0.757),
    ] {
        let w = openkeito_model::Waveform::Heidler {
            peak: 1.0,
            front_time_constant_s: ratio,
            decay_time_constant_s: 1.0,
            exponent,
            start_time_s: 0.0,
        };
        let peak = (1..=20000).fold(0.0_f64, |a, k| {
            a.max(w.value_at(ratio * 20.0 * k as f64 / 20000.0))
        });
        assert!(
            (peak - expected).abs() < 1e-3,
            "n = {exponent}, T1/T2 = {ratio}: {peak}"
        );
    }
}

/// Largest error of the voltage of an R-C circuit (tau = 3 us) driven by a
/// ramp whose corners lie within time steps, against the exact solution.
fn corner_error(h: f64, switching: &str) -> (f64, u64) {
    let (tau, start, front, half) = (3e-6, 1.037e-6, 2.011e-6, 9.02e-6);
    let r = run_model(&json!({"format": "openkeito-model", "version": "0.17",
    "simulation": {"time_step_s": h, "end_time_s": 3e-5, "switching": switching},
    "components": [
        {"type": "voltage_source", "name": "E", "nodes": ["in", "gnd"], "waveform":
            {"type": "ramp", "peak": 1.0, "front_time_s": front, "half_value_time_s": half,
             "start_time_s": start}},
        {"type": "resistor", "name": "R", "nodes": ["in", "c"], "resistance_ohm": 30.0},
        {"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": tau / 30.0}
    ]}));
    // A ramp of slope 1 from 0 gives x - tau (1 - exp(-x / tau)); the
    // waveform is a sum of three of them.
    let unit = |x: f64| {
        if x <= 0.0 {
            0.0
        } else {
            x + tau * (-x / tau).exp_m1()
        }
    };
    let (up, down) = (1.0 / front, 0.5 / (half - front));
    let exact = |t: f64| {
        let x = t - start;
        up * unit(x) - (up + down) * unit(x - front) + down * unit(x - (2.0 * half - front))
    };
    let worst =
        r.t.iter()
            .zip(column(&r, "V(c)"))
            .fold(0.0_f64, |a, (t, v)| a.max((v - exact(*t)).abs()));
    (worst, r.stats.split_steps)
}

#[test]
fn a_step_is_split_at_the_corners_of_a_waveform() {
    let (grid, none) = corner_error(1e-7, "grid");
    let (split, steps) = corner_error(1e-7, "interpolated");
    let (fine, _) = corner_error(5e-8, "interpolated");
    println!("error {grid:e} across the corners, {split:e} split there, {fine:e} at half the step");
    assert_eq!((none, steps), (0, 3));
    assert!(split < 0.5 * grid, "{split:e} {grid:e}");
    // Second order.
    assert!((3.6..4.4).contains(&(split / fine)), "{}", split / fine);
}

/// A sine given as a table of `points` points per time step of 1 us behind
/// 10 ohm on 0.1 uF, by `sources` such sources side by side: the voltage of
/// the capacitor, the steps that were divided and the codes of the warnings.
fn table_run(points: usize, sources: usize, switching: &str) -> (Vec<f64>, u64, Vec<&'static str>) {
    let h = 1e-6;
    // Off the grid points, and in motion before t = 0.
    let times: Vec<f64> = (0..=102 * points)
        .map(|k| h * (k as f64 / points as f64 - 0.9967))
        .collect();
    let values: Vec<f64> = times.iter().map(|t| (2e5 * t).sin()).collect();
    let mut components = vec![
        json!({"type": "capacitor", "name": "C", "nodes": ["c", "gnd"],
        "capacitance_f": 1e-7}),
    ];
    for k in 0..sources {
        components.extend([
            json!({"type": "voltage_source", "name": format!("E{k}"), "nodes": [format!("n{k}"), "gnd"],
                "waveform": {"type": "table", "times_s": times, "values": values}}),
            json!({"type": "resistor", "name": format!("R{k}"), "nodes": [format!("n{k}"), "c"],
                "resistance_ohm": 10.0}),
        ]);
    }
    let r = run_model(&json!({"format": "openkeito-model", "version": "0.17",
        "simulation": {"time_step_s": h, "end_time_s": 1e-4, "switching": switching},
        "components": components}));
    let codes = r.stats.warnings.iter().map(|d| d.code).collect();
    (column(&r, "V(c)"), r.stats.split_steps, codes)
}

#[test]
fn a_table_finer_than_the_steps_does_not_divide_them() {
    // Up to 10 points in a step divide it. With more the stages take the
    // table, which has no sharp corner, at their own times: the rows of
    // switching at grid points. No warning speaks of elements that keep
    // switching.
    for (points, sources, divided) in [
        (10, 1, true),
        (10, 3, true),
        (11, 1, false),
        (200, 1, false),
    ] {
        let (v, split, codes) = table_run(points, sources, "interpolated");
        assert!(codes.is_empty(), "{points} points: {codes:?}");
        assert_eq!(split, if divided { 100 } else { 0 }, "{points} points");
        let (grid, _, _) = table_run(points, sources, "grid");
        assert_eq!(v == grid, !divided, "{points} points");
    }
}

/// Largest error, relative to the largest value, of the voltage of an R-C
/// circuit of time constant `tau` driven by the function `surge` as a table
/// of `points` points per time step of 1 us, against the exact solution for
/// the table; and the number of steps that were divided.
fn surge_error(surge: fn(f64) -> f64, points: usize, tau: f64, switching: &str) -> (f64, u64) {
    let h = 1e-6;
    let d = h / points as f64;
    // Off the grid points.
    let times: Vec<f64> = (0..60 * points + 2)
        .map(|k| (k as f64 + 0.13) * d)
        .collect();
    let values: Vec<f64> = times.iter().map(|t| surge(t - 2.3e-6)).collect();
    let r = run_model(&json!({"format": "openkeito-model", "version": "0.17",
    "simulation": {"time_step_s": h, "end_time_s": 6e-5, "switching": switching},
    "components": [
        {"type": "voltage_source", "name": "E", "nodes": ["in", "gnd"],
            "waveform": {"type": "table", "times_s": times, "values": values}},
        {"type": "resistor", "name": "R", "nodes": ["in", "c"], "resistance_ohm": 10.0},
        {"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": tau / 10.0}
    ]}));
    assert!(r.stats.warnings.is_empty(), "{:?}", r.stats.warnings);
    // Along a straight line from a to b within x the voltage goes to
    // v e + (a - s tau) (1 - e) + s x, with s = (b - a) / x, e = exp(-x / tau).
    let follow = |v: f64, a: f64, b: f64, x: f64| {
        let (s, e) = ((b - a) / x, (-x / tau).exp());
        v * e + (a - s * tau) * (1.0 - e) + s * x
    };
    let (mut v, mut k) = (values[0], 0);
    let (mut worst, mut largest) = (0.0_f64, 0.0_f64);
    for (t, x) in r.t.iter().zip(column(&r, "V(c)")) {
        // `v` is the voltage at times[k], the last point before t.
        while k + 1 < times.len() && times[k + 1] <= *t {
            v = follow(v, values[k], values[k + 1], times[k + 1] - times[k]);
            k += 1;
        }
        let exact = if *t <= times[0] {
            values[0]
        } else {
            let share = (t - times[k]) / (times[k + 1] - times[k]);
            let end = values[k] + share * (values[k + 1] - values[k]);
            follow(v, values[k], end, t - times[k])
        };
        worst = worst.max((x - exact).abs());
        largest = largest.max(exact.abs());
    }
    (worst / largest, r.stats.split_steps)
}

/// 1.2/50 us.
fn lightning(t: f64) -> f64 {
    if t <= 0.0 {
        0.0
    } else {
        1.037 * ((-t / 68.2e-6).exp() - (-t / 0.405e-6).exp())
    }
}

/// A front with the time constant 5 us.
fn slow_front(t: f64) -> f64 {
    if t <= 0.0 {
        0.0
    } else {
        (-t / 7e-5).exp() - (-t / 5e-6).exp()
    }
}

/// A triangle that turns at 3.4 us.
fn triangle(t: f64) -> f64 {
    (1.0 - (t / 3.4e-6 - 1.0).abs()).max(0.0)
}

#[test]
fn a_fine_table_divides_a_step_where_the_waveform_starts_and_turns() {
    // (surge, time constant of the circuit, largest error with 10 points per
    // step and with more, steps divided with more): the numbers of
    // docs/model.md. Not divided, with more points, the errors are those of
    // "grid": 1e-1, 2e-3 and 1.6e-2.
    for (name, surge, tau, few, many, divided) in [
        (
            "1.2/50 us",
            lightning as fn(f64) -> f64,
            1e-6,
            2e-4,
            2e-2,
            1,
        ),
        ("a front of 5 us", slow_front, 5e-6, 1e-5, 1e-3, 1),
        // Its start, peak and end.
        ("a triangle", triangle, 5e-6, 3e-5, 3e-3, 3),
    ] {
        for points in [10, 11, 20, 50, 200] {
            let (split, steps) = surge_error(surge, points, tau, "interpolated");
            let (grid, _) = surge_error(surge, points, tau, "grid");
            println!(
                "{name}, {points} points: {split:.1e} in {steps} divided steps, grid {grid:.1e}"
            );
            if points == 10 {
                assert!(split < few, "{name}: {split:e}");
            } else {
                assert!(
                    split < many && split < 0.35 * grid,
                    "{name}, {points}: {split:e} {grid:e}"
                );
                assert_eq!(steps, divided, "{name}, {points}");
            }
        }
    }
}

#[test]
fn a_surge_on_an_energized_circuit_starts_from_the_steady_state() {
    // The surge is 0 at t = 0: the steady state is that of the sine, and the
    // comparison with it ends when the surge sets in (no W220).
    let model = |waveform: Value| {
        json!({"format": "openkeito-model", "version": "0.17",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 2e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform":
                {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "RS", "nodes": ["s", "m"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "L", "nodes": ["m", "n"], "inductance_h": 1e-3},
            {"type": "resistor", "name": "R", "nodes": ["n", "gnd"], "resistance_ohm": 10.0},
            {"type": "current_source", "name": "J", "nodes": ["gnd", "n"], "waveform": waveform}
        ]})
    };
    for waveform in [
        json!({"type": "heidler", "peak": 50.0, "front_time_constant_s": 1e-5,
            "decay_time_constant_s": 1e-4, "start_time_s": 1e-3}),
        json!({"type": "table", "times_s": [0.0, 1e-3, 1.1e-3], "values": [0.0, 0.0, 50.0]}),
        json!({"type": "ramp", "peak": 50.0, "front_time_s": 1e-5, "start_time_s": 1e-3}),
        json!({"type": "double_exponential", "amplitude": 50.0, "alpha_per_s": 1e4, "beta_per_s": 1e6,
            "start_time_s": 1e-3}),
    ] {
        let r = run_model(&model(waveform.clone()));
        let codes: Vec<_> = r.stats.warnings.iter().map(|d| d.code).collect();
        assert!(
            !codes.contains(&"W220"),
            "{waveform}: {:?}",
            r.stats.warnings
        );
        let until = r.stats.initialization.as_ref().unwrap().checked_until_s;
        assert!((until - 1e-3).abs() < 1.5e-6, "{waveform}: {until}");
        let v = column(&r, "V(n)");
        assert!(v.iter().fold(0.0_f64, |a, v| a.max(*v)) > 200.0);
    }
    // A table with another value than 0 at t = 0 is a dc source there.
    let r = run_model(&model(
        json!({"type": "table", "times_s": [0.0, 1.0], "values": [5.0, 5.0]}),
    ));
    let i = column(&r, "I(L)");
    let w = 2.0 * std::f64::consts::PI * 50.0;
    // Of the 5 A, half returns through the inductor; the sine of the current
    // is 100 sin(w t) over 20 ohm + j w L, at t = 0 -100 w L / |Z|^2.
    let sine = -100.0 * w * 1e-3 / (400.0 + (w * 1e-3).powi(2));
    assert!(
        (i[0] - (sine - 2.5)).abs() < 1e-6,
        "{} {}",
        i[0],
        sine - 2.5
    );
}

#[test]
fn parameters_out_of_range_are_reported() {
    let with = |version: &str, waveform: Value| {
        json!({"format": "openkeito-model", "version": version,
        "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-4},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["n", "gnd"], "waveform": waveform},
            {"type": "resistor", "name": "R", "nodes": ["n", "gnd"], "resistance_ohm": 10.0}
        ]})
    };
    for (code, field, waveform) in [
        (
            "E242",
            "values",
            json!({"type": "table", "times_s": [0.0, 1.0], "values": [1.0]}),
        ),
        (
            "E242",
            "times_s[1]",
            json!({"type": "table", "times_s": [1.0, 1.0], "values": [1.0, 2.0]}),
        ),
        (
            "E242",
            "values",
            json!({"type": "table", "times_s": [], "values": []}),
        ),
        (
            "E130",
            "front_time_s",
            json!({"type": "ramp", "peak": 1.0, "front_time_s": 0.0}),
        ),
        (
            "E130",
            "half_value_time_s",
            json!({"type": "ramp", "peak": 1.0, "front_time_s": 1e-6, "half_value_time_s": 1e-6}),
        ),
        (
            "E130",
            "alpha_per_s",
            json!({"type": "double_exponential", "amplitude": 1.0, "alpha_per_s": 0.0, "beta_per_s": 1.0}),
        ),
        (
            "E130",
            "beta_per_s",
            json!({"type": "double_exponential", "amplitude": 1.0, "alpha_per_s": 2.0, "beta_per_s": 1.0}),
        ),
        (
            "E130",
            "front_time_constant_s",
            json!({"type": "heidler", "peak": 1.0, "front_time_constant_s": 0.0, "decay_time_constant_s": 1.0}),
        ),
        // T1 and T2 exchanged: a peak of 7e7 times `peak`.
        (
            "E130",
            "decay_time_constant_s",
            json!({"type": "heidler", "peak": 1.0, "front_time_constant_s": 95e-6,
            "decay_time_constant_s": 1.8e-6}),
        ),
        (
            "E130",
            "decay_time_constant_s",
            json!({"type": "heidler", "peak": 1.0, "front_time_constant_s": 1e-5,
            "decay_time_constant_s": 1e-5}),
        ),
        (
            "E130",
            "exponent",
            json!({"type": "heidler", "peak": 1.0, "front_time_constant_s": 1e-6,
            "decay_time_constant_s": 1e-4, "exponent": 1.0}),
        ),
    ] {
        let found: Vec<_> = diagnostics(&with("0.17", waveform))
            .iter()
            .map(|d| (d.code, d.path.clone()))
            .collect();
        assert_eq!(found, [(code, format!("components[0].waveform.{field}"))]);
    }
    let old = diagnostics(&with(
        "0.16",
        json!({"type": "ramp", "peak": 1.0, "front_time_s": 1e-6}),
    ));
    assert_eq!(old[0].code, "E102");
}
