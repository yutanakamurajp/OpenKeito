//! The partial initialization (format 0.19): components that start from zero
//! state in a network that starts from its steady state with them, and
//! synchronous machines that start from their operating point.
//!
//! - A series R-L load of zero state on an ideal source: the closed form of
//!   its energization.
//! - The circuit of a machine (a source behind the subtransient
//!   impedance, a nominal pi line with its capacitances, a series R-L load
//!   of zero state): the stator current at t = 0 is that of the steady
//!   state, and the peak of the bus voltage does not depend on the time
//!   step. Without the capacitances of the line the step of the load current
//!   has no path (W187), also behind a breaker that opens at t = 0 (#179).
//! - A capacitive load of zero state beside a capacitance at the bus: the
//!   charge moves at once, and the row at t = 0 under 2S-DIRK grows as 1/h
//!   (W188, #181).
//! - Under the trapezoidal rule, a load of zero state on the circuit of #181
//!   and a capacitor of zero state beside a mode far faster than the step:
//!   no swing from row to row after the start (#195), in every row; the same
//!   circuit without zero state is not touched.
//! - Machines that start from their operating point: the field voltage and
//!   the mechanical torque at t = 0 are those of the operating point, also
//!   beside machines that start from the phasor solution.

mod common;

use std::f64::consts::{PI, SQRT_2};

use common::phasors::{c, Complex64, F, METHODS, W};
use common::{diagnostics, run_model, Run};
use serde_json::{json, Value};

const V_LL: f64 = 20e3;
const S_BASE: f64 = 100e6;
const Z_BASE: f64 = V_LL * V_LL / S_BASE;
/// Peak of the rated phase voltage.
const V_PEAK: f64 = 16329.931618554521; // sqrt(2/3) * 20 kV

fn column(r: &Run, name: &str) -> Vec<f64> {
    let k = r.col(name);
    r.rows.iter().map(|row| row[k]).collect()
}

fn model(h: f64, end: f64, method: &str, components: Vec<Value>, controls: Vec<Value>) -> Value {
    let mut outputs = vec![
        json!({"type": "bus_voltage", "bus": "b2"}),
        json!({"type": "branch_current", "component": "LD"}),
    ];
    outputs.extend(
        (components.iter())
            .filter(|c| c["type"] == "three_phase_source" || c["type"] == "synchronous_machine")
            .map(|c| json!({"type": "branch_current", "component": c["name"]})),
    );
    outputs.extend(
        controls
            .iter()
            .map(|c| json!({"type": "signal", "signal": c["name"]})),
    );
    json!({"format": "openkeito-model", "version": "0.19",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                       "initialization": "steady_state"},
        "components": components, "controls": controls, "outputs": outputs})
}

/// A three-phase series R-L branch from `from` to `to` of r + j x ohm at
/// 50 Hz.
fn rl(name: &str, from: &str, to: &str, r: f64, x: f64) -> Value {
    json!({"type": "coupled_rl", "name": name, "buses": [from, to],
        "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / W, "r0_ohm": r, "l0_h": x / W}})
}

fn codes(r: &Run) -> Vec<&str> {
    r.stats.warnings.iter().map(|d| d.code).collect()
}

// ---------------------------------------------------------------------------
// 119-4: the energization of a series R-L load

#[test]
fn a_series_rl_load_of_zero_state_is_energized_as_the_closed_form_says() {
    // tau = L / R = 9.5 ms.
    let (r, x) = (1.0, 3.0);
    let (h, end) = (5e-5, 0.1);
    let z = c(r, x);
    let (theta, tau) = (z.arg(), x / W / r);
    let amplitude = V_PEAK / z.norm();
    let angle = 20.0_f64;
    for method in METHODS {
        let mut load = rl("LD", "b2", "gnd", r, x);
        load["initialization"] = "zero_state".into();
        let source = json!({"type": "three_phase_source", "name": "E", "bus": "b2",
            "line_voltage_rms_v": V_LL, "frequency_hz": F, "angle_deg": angle});
        let run = run_model(&model(h, end, method, vec![source, load], vec![]));
        assert!(!codes(&run).contains(&"W220"), "{:?}", codes(&run));
        let init = run.stats.initialization.as_ref().expect("steady state");
        assert_eq!(init.zero_state_components, ["LD"]);
        let mut worst = 0.0_f64;
        for (k, ph) in ["a", "b", "c"].iter().enumerate() {
            let phi = angle.to_radians() - 2.0 * PI / 3.0 * k as f64;
            let i = column(&run, &format!("I(LD.{ph})"));
            for (t, i) in run.t.iter().zip(&i) {
                let exact = amplitude
                    * ((W * t + phi - theta).cos() - (phi - theta).cos() * (-t / tau).exp());
                worst = worst.max((i - exact).abs());
            }
        }
        eprintln!(
            "119-4 {method}: largest error {:.2e} of the peak",
            worst / amplitude
        );
        assert!(worst < 1e-4 * amplitude, "{method}: {}", worst / amplitude);
    }
}

// ---------------------------------------------------------------------------
// 119-5, 119-6: the circuit of a machine

/// Load S = 0.9 + j0.3 per unit at 1 per unit, series R + L; the line
/// 0.02 + j0.3 with B/2 = 0.1 per unit at both ends; the source behind
/// ra + j x'' = 0.003 + j0.2. The power flow of the circuit: the internal
/// voltage, the current of the source and the impedance of the load, per
/// unit.
fn power_flow(shunt: bool) -> (Complex64, Complex64, Complex64) {
    let v = c(1.0, 0.0);
    let z = v * v.conj() / c(0.9, 0.3).conj();
    let yc = if shunt { c(0.0, 0.1) } else { c(0.0, 0.0) };
    let i_line = v / z + yc * v;
    let v_send = v + c(0.02, 0.3) * i_line;
    let i_source = i_line + yc * v_send;
    (v_send + c(0.003, 0.2) * i_source, i_source, z)
}

fn prototype(h: f64, end: f64, shunt: bool, load_initialization: &str) -> Value {
    let (e, _, z) = power_flow(shunt);
    let source = json!({"type": "three_phase_source", "name": "E", "bus": "b1",
        "line_voltage_rms_v": e.norm() * V_LL, "frequency_hz": F,
        "angle_deg": e.arg().to_degrees(),
        "impedance": {"type": "sequence", "r1_ohm": 0.003 * Z_BASE, "l1_h": 0.2 * Z_BASE / W,
                      "r0_ohm": 0.003 * Z_BASE, "l0_h": 0.2 * Z_BASE / W}});
    let line = if shunt {
        let c1 = 0.2 / (W * Z_BASE);
        json!({"type": "pi_line", "name": "L1", "buses": ["b1", "b2"], "length_km": 1.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.02 * Z_BASE,
                "l1_h_per_km": 0.3 * Z_BASE / W, "c1_f_per_km": c1,
                "r0_ohm_per_km": 0.02 * Z_BASE, "l0_h_per_km": 0.3 * Z_BASE / W,
                "c0_f_per_km": c1}})
    } else {
        rl("L1", "b1", "b2", 0.02 * Z_BASE, 0.3 * Z_BASE)
    };
    let mut load = rl("LD", "b2", "gnd", z.re * Z_BASE, z.im * Z_BASE);
    load["initialization"] = load_initialization.into();
    model(h, end, "2s-dirk", vec![source, line, load], vec![])
}

#[test]
fn the_network_starts_on_the_steady_state_with_the_load_of_zero_state() {
    let (_, i_source, _) = power_flow(true);
    let i_peak = (2.0_f64 / 3.0).sqrt() * S_BASE / V_LL;
    let mut peaks = Vec::new();
    for h in [1e-5, 5e-5, 1e-4] {
        let run = run_model(&prototype(h, 0.02, true, "zero_state"));
        assert!(!codes(&run).contains(&"W220"));
        // t = 0: the source current is that of the steady state, the load
        // takes nothing (the first row is solved over a negligible
        // interval, `Stages::initial`).
        for (k, ph) in ["a", "b", "c"].iter().enumerate() {
            let at = (i_source * Complex64::from_polar(i_peak, -2.0 * PI / 3.0 * k as f64)).re;
            let first = column(&run, &format!("I(E.{ph})"))[0];
            // The current of the source flows into it.
            eprintln!("   {ph}: {:.1e}", (first + at).abs() / i_peak);
            assert!((first + at).abs() < 1e-7 * i_peak, "{h} {ph}: {first} {at}");
            let load = column(&run, &format!("I(LD.{ph})"))[0];
            assert!(load.abs() < 1e-7 * i_peak, "{h} {ph}: {load}");
        }
        let peak = ["a", "b", "c"]
            .iter()
            .flat_map(|ph| column(&run, &format!("V(b2.{ph})")))
            .fold(0.0_f64, |a, v| a.max(v.abs()))
            / V_PEAK;
        eprintln!("119-5 h = {h:e}: largest bus voltage {peak:.4} per unit");
        peaks.push(peak);
    }
    let (low, high) = (
        peaks.iter().cloned().fold(f64::INFINITY, f64::min),
        peaks.iter().cloned().fold(0.0, f64::max),
    );
    assert!(high / low - 1.0 < 0.01, "{peaks:?}");
    // The voltage jumps above the steady state, as measured before the implementation (1.84).
    assert!(low > 1.5 && high < 2.0, "{peaks:?}");
}

#[test]
fn without_the_capacitances_of_the_line_the_step_has_no_path() {
    let warned = |m: &Value| diagnostics(m).iter().any(|d| d.code == "W187");
    assert!(warned(&prototype(5e-5, 0.02, false, "zero_state")));
    assert!(!warned(&prototype(5e-5, 0.02, true, "zero_state")));
    assert!(!warned(&prototype(5e-5, 0.02, false, "include")));
    // There it grows as 1/h.
    let peak = |h: f64| {
        let run = run_model(&prototype(h, 0.002, false, "zero_state"));
        column(&run, "V(b2.a)")
            .iter()
            .fold(0.0_f64, |a, v| a.max(v.abs()))
            / V_PEAK
    };
    let (coarse, fine) = (peak(5e-5), peak(1e-5));
    eprintln!("119-6 without C: largest bus voltage {coarse:.1} (50 us), {fine:.1} (10 us)");
    assert!(fine > 3.0 * coarse && coarse > 10.0, "{coarse} {fine}");
}

#[test]
fn a_capacitance_behind_an_open_switch_gives_the_step_no_path() {
    // Without the capacitances of the line, and a capacitor at the bus
    // behind a breaker: open at t = 0, its off resistance is no path.
    let with_breaker = |closed: bool, h: f64, end: f64| {
        let mut m = prototype(h, end, false, "zero_state");
        let comps = m["components"].as_array_mut().unwrap();
        comps.push(
            json!({"type": "three_phase_switch", "name": "S", "buses": ["b2", "b3"],
            "initially_closed": closed}),
        );
        for ph in ["a", "b", "c"] {
            comps.push(json!({"type": "capacitor", "name": format!("C{ph}"),
                "nodes": [format!("b3.{ph}"), "gnd"], "capacitance_f": 2e-6}));
        }
        m
    };
    let warned = |m: &Value| diagnostics(m).iter().any(|d| d.code == "W187");
    assert!(warned(&with_breaker(false, 5e-5, 0.002)));
    assert!(!warned(&with_breaker(true, 5e-5, 0.002)));
    // Open, the voltage at t = 0+ grows as 1/h; closed, it does not.
    let peak = |closed: bool, h: f64| {
        let run = run_model(&with_breaker(closed, h, 0.002));
        column(&run, "V(b2.a)")
            .iter()
            .fold(0.0_f64, |a, v| a.max(v.abs()))
            / V_PEAK
    };
    let (open_coarse, open_fine) = (peak(false, 5e-5), peak(false, 1e-5));
    let (closed_coarse, closed_fine) = (peak(true, 5e-5), peak(true, 1e-5));
    eprintln!(
        "open breaker: {open_coarse:.1e} (50 us), {open_fine:.1e} (10 us); \
         closed: {closed_coarse:.3} (50 us), {closed_fine:.3} (10 us)"
    );
    assert!(open_fine > 3.0 * open_coarse && open_coarse > 10.0);
    assert!((closed_fine / closed_coarse - 1.0).abs() < 0.02);
}

/// The circuit of `a_capacitance_behind_an_open_switch_gives_the_step_no_path`
/// with a breaker of the fields `switch`, commanded by a constant signal
/// `cmd` of the value `command` where it is given.
fn behind_a_breaker(switch: &Value, command: Option<f64>, h: f64, end: f64) -> Value {
    let mut m = prototype(h, end, false, "zero_state");
    let mut breaker = json!({"type": "three_phase_switch", "name": "S", "buses": ["b2", "b3"]});
    for (k, v) in switch.as_object().unwrap() {
        breaker[k] = v.clone();
    }
    let comps = m["components"].as_array_mut().unwrap();
    comps.push(breaker);
    for ph in ["a", "b", "c"] {
        comps.push(json!({"type": "capacitor", "name": format!("C{ph}"),
            "nodes": [format!("b3.{ph}"), "gnd"], "capacitance_f": 2e-6}));
    }
    if let Some(value) = command {
        m["controls"] = json!([{"type": "constant", "name": "cmd", "value": value}]);
    }
    m
}

#[test]
fn a_switch_is_taken_in_its_state_at_t_0_plus() {
    // #179: the actions at t = 0 are in effect when the steps of zero state
    // are taken. Each case: the fields of the breaker, the value of a
    // constant command, whether W187 is given, and whether the voltage at
    // t = 0+ grows as 1/h (`None`: not checked).
    let cases = [
        (json!({"close_time_s": 0.0}), None, false, Some(false)),
        (json!({"command": "cmd"}), Some(1.0), false, Some(false)),
        (
            json!({"initially_closed": true, "command": "cmd", "open_at_current_zero": false}),
            Some(0.0),
            true,
            Some(true),
        ),
        (
            json!({"initially_closed": true, "open_time_s": 0.0, "open_at_current_zero": false}),
            None,
            true,
            Some(true),
        ),
        // An opening at a current zero is taken as done: the current of
        // phase a is near its zero at t = 0, and the step of the load turns
        // it. Whether the phase opens at t = 0 then rests on the last bits
        // (in the circuit of the issue it did, and the bus reached 43 and
        // 217 times its amplitude at 50 and 10 us).
        (
            json!({"initially_closed": true, "command": "cmd"}),
            Some(0.0),
            true,
            None,
        ),
        (
            json!({"initially_closed": true, "open_time_s": 0.0}),
            None,
            true,
            None,
        ),
        // A closing at a voltage zero waits for it.
        (
            json!({"close_time_s": 0.0, "close_at_voltage_zero": true}),
            None,
            true,
            Some(true),
        ),
        // Actions after t = 0 do not count.
        (
            json!({"initially_closed": true, "open_time_s": 1e-3}),
            None,
            false,
            Some(false),
        ),
    ];
    for (switch, command, warned, grows) in cases {
        let m = behind_a_breaker(&switch, command, 5e-5, 0.002);
        let w187 = diagnostics(&m).iter().any(|d| d.code == "W187");
        assert_eq!(w187, warned, "{switch} {command:?}");
        let peak = |h: f64| {
            let run = run_model(&behind_a_breaker(&switch, command, h, 0.002));
            column(&run, "V(b2.a)")
                .iter()
                .fold(0.0_f64, |a, v| a.max(v.abs()))
                / V_PEAK
        };
        let (coarse, fine) = (peak(5e-5), peak(1e-5));
        eprintln!("#179 {switch} {command:?}: {coarse:.3e} (50 us), {fine:.3e} (10 us)");
        match grows {
            Some(true) => assert!(
                fine > 3.0 * coarse && coarse > 10.0,
                "{switch} {coarse} {fine}"
            ),
            Some(false) => assert!(
                fine < 1.1 * coarse && fine < 20.0,
                "{switch} {coarse} {fine}"
            ),
            None => {}
        }
    }
}

/// The circuit of #181: the source and the line without capacitances of
/// `prototype`, a load of `include` that is nearly a resistance at b2, the
/// component `zero`, and capacitances of 0.1 uF from b2 to gnd where `shunt`.
fn beside_a_capacitance(zero: Value, shunt: bool, method: &str, h: f64) -> Value {
    let mut m = prototype(h, 0.002, false, "include");
    m["simulation"]["method"] = method.into();
    let name = zero["name"].clone();
    let comps = m["components"].as_array_mut().unwrap();
    comps.pop();
    comps.push(rl("LD", "b2", "gnd", Z_BASE, 1e-4 * Z_BASE));
    comps.push(zero);
    if shunt {
        for ph in ["a", "b", "c"] {
            comps.push(json!({"type": "capacitor", "name": format!("CS{ph}"),
                "nodes": [format!("b2.{ph}"), "gnd"], "capacitance_f": 1e-7}));
        }
    }
    let outputs = m["outputs"].as_array_mut().unwrap();
    outputs.push(json!({"type": "branch_current", "component": name}));
    m
}

#[test]
fn a_capacitance_of_zero_state_held_by_capacitances_takes_an_impulse() {
    // #181: the voltage of a capacitive load of zero state steps to 0 at
    // t = 0, and a capacitance at the bus holds it. The charge moves at
    // once: the row at t = 0 (2S-DIRK) shows C dv / (1e-6 h). W188.
    let loads = [
        json!({"type": "three_phase_load", "name": "Q", "bus": "b2", "rated_voltage_kv": 20.0,
            "rated_frequency_hz": F, "active_power_mw": 10.0, "reactive_power_mvar": -30.0,
            "initialization": "zero_state"}),
        json!({"type": "voltage_dependent_load", "name": "Q", "bus": "b2",
            "rated_voltage_kv": 20.0, "rated_frequency_hz": F, "active_power_mw": 10.0,
            "reactive_power_mvar": -30.0,
            "voltage_dependence": {"type": "exponential", "active_exponent": 2.0,
                                   "reactive_exponent": 2.0},
            "initialization": "zero_state"}),
        json!({"type": "capacitor", "name": "Q", "nodes": ["b2.a", "gnd"],
            "capacitance_f": 2e-4, "initialization": "zero_state"}),
    ];
    for load in loads {
        let kind = load["type"].as_str().unwrap().to_string();
        let column_name = if kind == "capacitor" {
            "I(Q)"
        } else {
            "I(Q.a)"
        };
        for shunt in [false, true] {
            let w188 = |method: &str| {
                let m = beside_a_capacitance(load.clone(), shunt, method, 5e-5);
                diagnostics(&m).iter().any(|d| d.code == "W188")
            };
            assert_eq!(w188("2s-dirk"), shunt, "{kind} {shunt}");
            // The trapezoidal rule takes up the step in its first negligible
            // step at t = 0+, and the row at t = 0 is the solution after it.
            assert!(!w188("trapezoidal"), "{kind} {shunt}");
            let rows = |method: &str, h: f64| {
                let run = run_model(&beside_a_capacitance(load.clone(), shunt, method, h));
                let i = column(&run, column_name);
                let rest = i[1..].iter().fold(0.0_f64, |a, v| a.max(v.abs()));
                (i[0].abs(), rest)
            };
            let (coarse, rest) = rows("2s-dirk", 5e-5);
            let (fine, _) = rows("2s-dirk", 1e-5);
            let (trapezoidal, _) = rows("trapezoidal", 5e-5);
            eprintln!(
                "#181 {kind} shunt {shunt}: I(t = 0) {coarse:.3e} (50 us), {fine:.3e} (10 us), \
                 {trapezoidal:.3e} (trapezoidal); later rows up to {rest:.3e}"
            );
            if shunt {
                assert!(coarse > 1e3 * rest && fine > 4.0 * coarse, "{kind}");
            } else {
                assert!(coarse < rest && fine < 1.01 * coarse, "{kind}");
            }
            assert!(trapezoidal < rest, "{kind}");
        }
    }
}

/// The largest error of the rows 1.. of `coarse` against every `every`-th
/// row of `fine`, and of its last ten rows, relative to the largest value of
/// the column in `fine`.
fn error(coarse: &Run, fine: &Run, every: usize, name: &str) -> (f64, f64) {
    let (c, f) = (column(coarse, name), column(fine, name));
    let largest = f.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let e: Vec<f64> = (1..c.len())
        .map(|j| (c[j] - f[every * j]).abs() / largest)
        .collect();
    let max = |e: &[f64]| e.iter().fold(0.0_f64, |m, &v| m.max(v));
    (max(&e), max(&e[e.len() - 10..]))
}

#[test]
fn a_load_of_zero_state_does_not_swing_under_the_trapezoidal_rule() {
    // #195: the circuit of #181 without the capacitances at the bus. The
    // load starts from zero state; the shunt R-L of the bus (L / R = 3e-7 s)
    // is a mode far faster than the step, and under the trapezoidal rule the
    // current of the load swung from row to row: 8132, 259, 7656, 168 A of
    // the capacitor for 4217, 4076, 3935 A, an error of 0.82 to 1.17 of the
    // largest current to the end (2 ms). The step after t = 0 now takes two
    // half steps of backward Euler: 1.0e-4 to 3.0e-4. The reference is the
    // trapezoidal rule at h / 100.
    let loads = [
        (
            json!({"type": "three_phase_load", "name": "Q", "bus": "b2", "rated_voltage_kv": 20.0,
            "rated_frequency_hz": F, "active_power_mw": 10.0, "reactive_power_mvar": -30.0,
            "initialization": "zero_state"}),
            vec!["I(Q.a)", "I(Q.b)", "I(Q.c)"],
        ),
        (
            json!({"type": "voltage_dependent_load", "name": "Q", "bus": "b2",
            "rated_voltage_kv": 20.0, "rated_frequency_hz": F, "active_power_mw": 10.0,
            "reactive_power_mvar": -30.0,
            "voltage_dependence": {"type": "exponential", "active_exponent": 2.0,
                                   "reactive_exponent": 2.0},
            "initialization": "zero_state"}),
            vec!["I(Q.a)", "I(Q.b)", "I(Q.c)"],
        ),
        (
            json!({"type": "capacitor", "name": "Q", "nodes": ["b2.a", "gnd"],
            "capacitance_f": 2e-4, "initialization": "zero_state"}),
            vec!["I(Q)"],
        ),
    ];
    let h = 5e-5;
    for (load, columns) in loads {
        let kind = load["type"].as_str().unwrap().to_string();
        let coarse = run_model(&beside_a_capacitance(load.clone(), false, "trapezoidal", h));
        let fine = run_model(&beside_a_capacitance(load, false, "trapezoidal", h / 100.0));
        for name in columns {
            let (all, last) = error(&coarse, &fine, 100, name);
            eprintln!("#195 {kind} {name}: {all:.2e}, last rows {last:.2e}");
            assert!(
                all < 1e-3 && last < 1e-3,
                "{kind} {name}: {all:.3e} {last:.3e}"
            );
        }
    }
}

/// A sine source, a resistor and an inductor to `b`, a capacitor of 200 uF
/// from `b` to gnd, of zero state where `zero`, and from `b` to gnd a shunt
/// R-L of L / R = 3e-7 s, far below the step.
fn beside_a_fast_mode(zero: bool, method: &str, h: f64) -> Value {
    let mut capacitor = json!({"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"],
        "capacitance_f": 2e-4});
    if zero {
        capacitor["initialization"] = "zero_state".into();
    }
    json!({"format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": 0.01, "method": method,
                       "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "V1", "nodes": ["s", "gnd"],
             "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": F, "phase_deg": 60.0}},
            {"type": "resistor", "name": "R1", "nodes": ["s", "m"], "resistance_ohm": 0.5},
            {"type": "inductor", "name": "L1", "nodes": ["m", "b"], "inductance_h": 5e-3},
            capacitor,
            {"type": "resistor", "name": "RL", "nodes": ["b", "x"], "resistance_ohm": 50.0},
            {"type": "inductor", "name": "LL", "nodes": ["x", "gnd"], "inductance_h": 1.5e-5}]})
}

#[test]
fn a_capacitor_of_zero_state_beside_a_fast_mode_does_not_swing() {
    // The capacitor of zero state alone does not swing: its current at 0+ is
    // that of the inductor. With the fast shunt R-L the trapezoidal rule kept
    // an error of 0.98 of the largest V(x) with a change of sign at every
    // row (0.010 in the last ten of 200 rows); with the half steps after
    // t = 0, 8.5e-4 at most in every column. Without zero state the start is
    // consistent, and the run is that of v0.28.0 to the last bit (3.3e-5).
    let h = 5e-5;
    let columns = ["V(x)", "V(b)", "I(C1)", "I(LL)", "I(L1)"];
    for zero in [true, false] {
        let coarse = run_model(&beside_a_fast_mode(zero, "trapezoidal", h));
        let fine = run_model(&beside_a_fast_mode(zero, "trapezoidal", h / 100.0));
        for name in columns {
            let (all, last) = error(&coarse, &fine, 100, name);
            eprintln!("zero state {zero} {name}: {all:.2e}, last rows {last:.2e}");
            let allowed = if zero { 1e-3 } else { 5e-5 };
            assert!(
                all < allowed && last < allowed,
                "{zero} {name}: {all:.3e} {last:.3e}"
            );
        }
    }
}

#[test]
fn a_capacitance_of_zero_state_on_an_ideal_source_is_held() {
    // The dual of W187: a capacitor of zero state at
    // the terminals of an ideal source.
    let circuit = |between: Option<Value>| {
        let mut comps = vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": F}}),
            json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"], "capacitance_f": 2e-6,
                "initialization": "zero_state"}),
            json!({"type": "resistor", "name": "R", "nodes": ["b", "gnd"], "resistance_ohm": 100.0}),
        ];
        comps.push(between.unwrap_or_else(|| {
            json!({"type": "switch", "name": "S", "nodes": ["e", "b"], "initially_closed": true})
        }));
        json!({"format": "openkeito-model", "version": "0.19",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 0.002,
                           "initialization": "steady_state"},
            "components": comps, "outputs": [{"type": "branch_current", "component": "E"}]})
    };
    let codes =
        |m: &Value| -> Vec<&'static str> { diagnostics(m).iter().map(|d| d.code).collect() };
    assert!(codes(&circuit(None)).contains(&"W188"));
    // A resistance between them lets the voltage step; an open switch, too.
    let resistor =
        json!({"type": "resistor", "name": "S", "nodes": ["e", "b"], "resistance_ohm": 1.0});
    assert!(!codes(&circuit(Some(resistor))).contains(&"W188"));
    let opened = json!({"type": "switch", "name": "S", "nodes": ["e", "b"], "initially_closed": true,
        "open_time_s": 0.0, "open_at_current_zero": false});
    assert!(!codes(&circuit(Some(opened))).contains(&"W188"));
    let resistive = json!({"type": "switch", "name": "S", "nodes": ["e", "b"],
        "initially_closed": true, "on_resistance_ohm": 1.0});
    assert!(!codes(&circuit(Some(resistive))).contains(&"W188"));
}

#[test]
fn a_resistance_in_series_does_not_give_the_step_a_path() {
    // The load as a resistor and an inductor of zero state: the step meets
    // the resistor, then only the inductances of the line.
    let mut m = prototype(5e-5, 0.02, false, "include");
    let (_, _, z) = power_flow(false);
    let comps = m["components"].as_array_mut().unwrap();
    comps.pop();
    for (k, ph) in ["a", "b", "c"].iter().enumerate() {
        comps.push(json!({"type": "resistor", "name": format!("R{k}"),
            "nodes": [format!("b2.{ph}"), format!("m.{ph}")], "resistance_ohm": z.re * Z_BASE}));
        comps.push(json!({"type": "inductor", "name": format!("X{k}"),
            "nodes": [format!("m.{ph}"), "gnd"], "inductance_h": z.im * Z_BASE / W,
            "initialization": "zero_state"}));
    }
    comps.push(rl("LD", "b2", "gnd", 1e3, 1.0));
    let d = diagnostics(&m);
    assert_eq!(d.iter().filter(|d| d.code == "W187").count(), 3, "{d:#?}");
    // A capacitor at the bus gives it one.
    let comps = m["components"].as_array_mut().unwrap();
    for ph in ["a", "b", "c"] {
        comps.push(json!({"type": "capacitor", "name": format!("C{ph}"),
            "nodes": [format!("b2.{ph}"), "gnd"], "capacitance_f": 1e-6}));
    }
    assert!(!diagnostics(&m).iter().any(|d| d.code == "W187"));
}

#[test]
fn a_parallel_load_of_zero_state_needs_no_other_path() {
    // R in parallel with L: the step of the inductance goes through the
    // resistance of the same load.
    let mut m = prototype(5e-5, 0.02, false, "include");
    let comps = m["components"].as_array_mut().unwrap();
    comps.pop();
    comps.push(
        json!({"type": "three_phase_load", "name": "LD", "bus": "b2",
        "rated_voltage_kv": 20.0, "rated_frequency_hz": F, "active_power_mw": 90.0,
        "reactive_power_mvar": 30.0, "initialization": "zero_state"}),
    );
    assert!(!diagnostics(&m).iter().any(|d| d.code == "W187"));
    let run = run_model(&m);
    for ph in ["a", "b", "c"] {
        assert!(column(&run, &format!("V(b2.{ph})"))
            .iter()
            .all(|v| v.is_finite()));
    }
    // Without its resistance it has none.
    let comps = m["components"].as_array_mut().unwrap();
    comps.last_mut().unwrap()["active_power_mw"] = 0.0.into();
    assert!(diagnostics(&m).iter().any(|d| d.code == "W187"));
}

#[test]
fn zero_state_and_operating_point_are_errors_on_other_components() {
    let mut m = prototype(5e-5, 0.02, true, "include");
    m["components"][0]["initialization"] = "zero_state".into();
    m["components"][1]["initialization"] = "operating_point".into();
    let d = diagnostics(&m);
    let e185: Vec<&str> = (d.iter())
        .filter(|d| d.code == "E185")
        .map(|d| d.path.as_str())
        .collect();
    assert_eq!(
        e185,
        [
            "components[0].initialization",
            "components[1].initialization"
        ]
    );
    // Before 0.19: E102 for the version.
    let mut m = prototype(5e-5, 0.02, true, "zero_state");
    m["version"] = "0.18".into();
    assert!(
        diagnostics(&m).iter().any(|d| d.code == "E102"),
        "{:#?}",
        diagnostics(&m)
    );
}

// ---------------------------------------------------------------------------
// 119-2, 119-3: machines from their operating point

#[derive(Clone, Copy)]
struct Machine {
    xd: f64,
    xq: f64,
    xd2: f64,
    xq2: f64,
    ra: f64,
}

/// The generator of Kundur's examples (x''d 0.23, x''q 0.25).
const KUNDUR: Machine = Machine {
    xd: 1.81,
    xq: 1.76,
    xd2: 0.23,
    xq2: 0.25,
    ra: 0.003,
};
/// The same with x''q = x''d.
const ROUND: Machine = Machine {
    xq2: 0.23,
    ..KUNDUR
};

impl Machine {
    fn component(&self, name: &str, bus: &str, point: [f64; 4], initialization: &str) -> Value {
        json!({"type": "synchronous_machine", "name": name, "bus": bus,
            "rated_power_mva": S_BASE / 1e6, "rated_voltage_kv": V_LL / 1e3, "frequency_hz": F,
            "xd_pu": self.xd, "xq_pu": self.xq, "xd_transient_pu": 0.30,
            "xq_transient_pu": 0.65, "xd_subtransient_pu": self.xd2,
            "xq_subtransient_pu": self.xq2, "xl_pu": 0.15, "ra_pu": self.ra,
            "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
            "tq0_subtransient_s": 0.07, "inertia_h_s": 3.5, "damping_pu": 0.0,
            "operating_point": {"active_power_mw": point[0], "reactive_power_mvar": point[1],
                                "voltage_pu": point[2], "angle_deg": point[3]},
            "initialization": initialization})
    }

    /// The field voltage and the mechanical torque that hold the machine at
    /// `point` (the expressions of `openkeito.transition.machine_inputs`).
    fn inputs(&self, point: [f64; 4]) -> (f64, f64) {
        let s = c(point[0], point[1]) / (S_BASE / 1e6);
        let v = c(point[2], 0.0);
        let i = (s / v).conj();
        let e_q = v + c(self.ra, self.xq) * i;
        let turn = Complex64::from_polar(1.0, -e_q.arg());
        let (v_q, i_q, i_d) = ((v * turn).re, (i * turn).re, -(i * turn).im);
        (
            v_q + self.ra * i_q + self.xd * i_d,
            s.re + self.ra * i.norm_sqr(),
        )
    }
}

fn measured(machine: &str) -> Vec<Value> {
    [
        "initial_field_voltage_pu",
        "initial_mechanical_torque_pu",
        "speed_pu",
    ]
    .iter()
    .map(|s| {
        json!({"type": "measurement", "name": format!("{machine}_{s}"),
                "quantity": {"type": "component_signal", "component": machine, "signal": s}})
    })
    .collect()
}

/// Two machines on buses b1 and b3, pi lines to the load bus b2.
fn two_machines(
    g1: (Machine, [f64; 4], &str),
    g2: (Machine, [f64; 4], &str),
    load_initialization: &str,
    end: f64,
) -> Value {
    let line = |name: &str, from: &str| {
        let c1 = 0.2 / (W * Z_BASE);
        json!({"type": "pi_line", "name": name, "buses": [from, "b2"], "length_km": 1.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.01 * Z_BASE,
                "l1_h_per_km": 0.15 * Z_BASE / W, "c1_f_per_km": c1,
                "r0_ohm_per_km": 0.01 * Z_BASE, "l0_h_per_km": 0.15 * Z_BASE / W,
                "c0_f_per_km": c1}})
    };
    let mut load = rl("LD", "b2", "gnd", 0.8 * Z_BASE, 0.3 * Z_BASE);
    load["initialization"] = load_initialization.into();
    let components = vec![
        g1.0.component("G1", "b1", g1.1, g1.2),
        g2.0.component("G2", "b3", g2.1, g2.2),
        line("L1", "b1"),
        line("L2", "b3"),
        load,
    ];
    let mut controls = measured("G1");
    controls.extend(measured("G2"));
    let mut m = model(5e-5, end, "2s-dirk", components, controls);
    for bus in ["b1", "b3"] {
        m["outputs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "bus_voltage", "bus": bus}));
    }
    m
}

/// The operating points of the two machines that agree with the phasor
/// solution of `two_machines` (with every machine "include"), rounded to
/// three digits as a table of a power flow gives them.
fn operating_points(g1: Machine, g2: Machine) -> [[f64; 4]; 2] {
    let mut points = [[120.0, 30.0, 1.0, 10.0], [100.0, 20.0, 1.0, 5.0]];
    for _ in 0..30 {
        let m = two_machines(
            (g1, points[0], "include"),
            (g2, points[1], "include"),
            "include",
            5e-5,
        );
        let run = run_model(&m);
        for (k, (name, bus)) in [("G1", "b1"), ("G2", "b3")].iter().enumerate() {
            let v = run.steady(&format!("V({bus}.a)"));
            let i = -run.steady(&format!("I({name}.a)"));
            let s = 3.0 * v * i.conj() / 1e6;
            let next = [
                s.re,
                s.im,
                v.norm() / (V_LL / 3.0_f64.sqrt()),
                v.arg().to_degrees(),
            ];
            points[k] = next;
        }
    }
    points.map(|p| p.map(|x| (x * 1e3).round() / 1e3))
}

fn first(r: &Run, signal: &str) -> f64 {
    column(r, &format!("S({signal})"))[0]
}

/// The form of the start of a power system whose loads start from zero
/// state: at t = 0 the stator currents are those of the steady state (the
/// machines deliver the power of the operating point), then the terminal
/// voltages rise within some milliseconds, as the currents of the
/// loads are taken from the capacitances of the lines.
fn the_start_is_that_of_a_load_switched_on(run: &Run) {
    let i_peak = (2.0_f64 / 3.0).sqrt() * S_BASE / V_LL;
    for (g, bus) in [("G1", "b1"), ("G2", "b3")] {
        let mut current = 0.0_f64;
        let mut voltage = (0.0_f64, 0.0);
        for ph in ["a", "b", "c"] {
            let name = format!("I({g}.{ph})");
            let at = SQRT_2 * run.steady(&name).re;
            current = current.max((column(run, &name)[0] - at).abs() / i_peak);
            let name = format!("V({bus}.{ph})");
            let amplitude = SQRT_2 * run.steady(&name).norm();
            let v = column(run, &name);
            for (t, v) in run.t.iter().zip(&v).take_while(|(t, _)| **t <= 5e-3) {
                if v.abs() / amplitude > voltage.0 {
                    voltage = (v.abs() / amplitude, *t);
                }
            }
        }
        eprintln!(
            "   {g}: stator current at t = 0 off the steady state by {current:.1e} per unit, \
             terminal voltage {:.3} times its amplitude at {:.2} ms",
            voltage.0,
            voltage.1 * 1e3
        );
        assert!(current < 1e-6, "{g} {current}");
        assert!(voltage.0 > 1.2 && voltage.1 < 5e-3, "{g} {voltage:?}");
    }
}

#[test]
fn machines_of_operating_point_start_with_its_field_voltage_and_torque() {
    let points = operating_points(KUNDUR, KUNDUR);
    for (g2_initialization, load) in [
        ("operating_point", "zero_state"),
        ("operating_point", "include"),
        ("include", "include"),
    ] {
        let m = two_machines(
            (KUNDUR, points[0], "operating_point"),
            (KUNDUR, points[1], g2_initialization),
            load,
            0.5,
        );
        let run = run_model(&m);
        assert!(!codes(&run).contains(&"W220"), "{:?}", codes(&run));
        let init = run.stats.initialization.as_ref().unwrap();
        let departure = init.operating_point_current_difference_pu.unwrap();
        let (efd, tm) = KUNDUR.inputs(points[0]);
        let (e, t) = (
            first(&run, "G1_initial_field_voltage_pu"),
            first(&run, "G1_initial_mechanical_torque_pu"),
        );
        eprintln!(
            "119-2/3 G2 {g2_initialization}, load {load}: Efd {e} ({:.1e}), Tm {t} ({:.1e}), \
             stator departure {departure:.1e} pu",
            e - efd,
            t - tm
        );
        assert!((e - efd).abs() < 1e-6 * efd && (t - tm).abs() < 1e-6 * tm);
        let (efd2, tm2) = KUNDUR.inputs(points[1]);
        let (e2, t2) = (
            first(&run, "G2_initial_field_voltage_pu"),
            first(&run, "G2_initial_mechanical_torque_pu"),
        );
        if g2_initialization == "operating_point" {
            assert!((e2 - efd2).abs() < 1e-6 * efd2 && (t2 - tm2).abs() < 1e-6 * tm2);
        } else {
            // From the phasor solution: the rounding of the power flow.
            eprintln!(
                "   G2 from the phasor solution: Efd {:.1e}, Tm {:.1e}",
                e2 - efd2,
                t2 - tm2
            );
            assert!((e2 - efd2).abs() < 1e-2 * efd2 && (e2 - efd2).abs() > 1e-9);
        }
        // The rounding of the power flow, not more.
        assert!(departure > 0.0 && departure < 1e-3, "{departure}");
        if load == "zero_state" {
            the_start_is_that_of_a_load_switched_on(&run);
        }
        for g in ["G1", "G2"] {
            let speed = column(&run, &format!("S({g}_speed_pu)"));
            let off = speed.iter().fold(0.0_f64, |a, w| a.max((w - 1.0).abs()));
            assert!(off < 2e-2, "{g} {off}");
        }
    }
}

#[test]
fn the_terminals_start_on_the_phasor_solution_whatever_the_subtransient_reactances() {
    for g1 in [ROUND, KUNDUR] {
        terminals_start_on_the_phasor_solution(g1);
    }
}

fn terminals_start_on_the_phasor_solution(g1: Machine) {
    let points = operating_points(g1, KUNDUR);
    let offset = |initialization: &str| {
        let m = two_machines(
            (g1, points[0], initialization),
            (KUNDUR, points[1], "include"),
            "include",
            0.01,
        );
        let run = run_model(&m);
        ["a", "b", "c"].map(|ph| {
            let name = format!("V(b1.{ph})");
            (column(&run, &name)[0], SQRT_2 * run.steady(&name).re)
        })
    };
    let (point, steady) = (offset("operating_point"), offset("include"));
    let largest = |f: &dyn Fn(usize) -> f64| (0..3).map(f).fold(0.0, f64::max) / V_PEAK;
    // The first row is solved over a negligible interval: both starts leave
    // the phasor solution by the same small amount there.
    let (off, off_steady, apart) = (
        largest(&|k| (point[k].0 - point[k].1).abs()),
        largest(&|k| (steady[k].0 - steady[k].1).abs()),
        largest(&|k| (point[k].0 - steady[k].0).abs()),
    );
    eprintln!(
        "119-3 x''q - x''d = {:.2}: terminal voltage at t = 0 off the phasor solution by \
         {off:.1e} ({off_steady:.1e} from it), {apart:.1e} apart",
        g1.xq2 - g1.xd2
    );
    assert!(apart < 1e-8 && off < 1e-7, "{off} {apart}");
}

// ---------------------------------------------------------------------------
// controlled_inductor and controlled_capacitor of zero state

/// A sine source, a resistor and `element` from `b` to gnd, of zero state.
fn series(element: Value, controls: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.19",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 0.04, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": 30.0}},
            {"type": "resistor", "name": "R1", "nodes": ["e", "b"], "resistance_ohm": 1.0},
            element],
        "controls": controls,
        "outputs": [{"type": "branch_current", "component": "X"},
                    {"type": "node_voltage", "node": "b"}]})
}

#[test]
fn controlled_inductances_and_capacitances_of_zero_state_are_the_fixed_ones_under_a_constant_signal(
) {
    let constant = |v: f64| vec![json!({"type": "constant", "name": "x", "value": v})];
    let pairs = [
        (
            json!({"type": "inductor", "name": "X", "nodes": ["b", "gnd"], "inductance_h": 0.01,
                   "initialization": "zero_state"}),
            json!({"type": "controlled_inductor", "name": "X", "nodes": ["b", "gnd"], "signal": "x",
                   "minimum_inductance_h": 1e-4, "initial_inductance_h": 0.01,
                   "initialization": "zero_state"}),
            0.01,
        ),
        (
            json!({"type": "capacitor", "name": "X", "nodes": ["b", "gnd"], "capacitance_f": 1e-4,
                   "initialization": "zero_state"}),
            json!({"type": "controlled_capacitor", "name": "X", "nodes": ["b", "gnd"], "signal": "x",
                   "minimum_capacitance_f": 1e-6, "initial_capacitance_f": 1e-4,
                   "initialization": "zero_state"}),
            1e-4,
        ),
    ];
    for (fixed, controlled, value) in pairs {
        let fixed = run_model(&series(fixed, constant(value)));
        let controlled = run_model(&series(controlled, constant(value)));
        assert!(!codes(&controlled).contains(&"W220"));
        let (a, b) = (column(&fixed, "I(X)"), column(&controlled, "I(X)"));
        let apart = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max);
        let peak = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        eprintln!("controlled of zero state: {apart:.1e} apart (peak {peak:.1} A)");
        assert!(apart <= 1e-12 * peak, "{apart} {peak}");
    }
    // An inductance of zero state behind the resistor only: W187 is not
    // given (the resistor and the source are its path).
    let m = series(
        json!({"type": "controlled_inductor", "name": "X", "nodes": ["b", "gnd"], "signal": "x",
               "minimum_inductance_h": 1e-4, "initial_inductance_h": 0.01,
               "initialization": "zero_state"}),
        constant(0.01),
    );
    assert!(!diagnostics(&m).iter().any(|d| d.code == "W187"));
}

/// W188 on closed paths of ideal branches: each circuit is judged by the impulse of the
/// row at t = 0 (2S-DIRK), which grows as 1/h, against the warning.
mod w188_loops {
    use super::{diagnostics, json, run_model, Value};

    fn sine(name: &str, a: &str, phase_deg: f64) -> Value {
        json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"],
            "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 50.0, "phase_deg": phase_deg}})
    }
    fn r(name: &str, a: &str, b: &str, ohm: f64) -> Value {
        json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohm})
    }
    fn cap(name: &str, a: &str, b: &str, f: f64, init: &str) -> Value {
        let mut c = json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": f});
        if init != "include" {
            c["initialization"] = init.into();
        }
        c
    }

    /// Three nodes a, b, c fed from three sources 120 degrees apart through 1 ohm + 5 mH, each
    /// with a 50 ohm load, and `extra`.
    fn circuit(h: f64, extra: &[Value], outputs: &[&str]) -> Value {
        let mut comps = vec![];
        for (k, p) in ["a", "b", "c"].iter().enumerate() {
            comps.push(sine(
                &format!("V{p}"),
                &format!("s{p}"),
                30.0 - 120.0 * k as f64,
            ));
            comps.push(r(&format!("R{p}"), &format!("s{p}"), &format!("m{p}"), 1.0));
            comps.push(json!({"type": "inductor", "name": format!("L{p}"), "nodes": [format!("m{p}"), p], "inductance_h": 5e-3}));
            comps.push(r(&format!("RL{p}"), p, "gnd", 50.0));
        }
        comps.extend(extra.iter().cloned());
        let outs: Vec<Value> = outputs
            .iter()
            .map(|n| json!({"type": "branch_current", "component": n}))
            .collect();
        json!({"format": "openkeito-model", "version": "0.19",
            "simulation": {"time_step_s": h, "end_time_s": 2e-3, "method": "2s-dirk",
                           "initialization": "steady_state"},
            "components": comps, "outputs": outs})
    }

    /// The largest current of the row at t = 0.
    fn t0(h: f64, extra: &[Value], outputs: &[&str]) -> f64 {
        let run = run_model(&circuit(h, extra, outputs));
        run.rows[0].iter().fold(0.0_f64, |a, v| a.max(v.abs()))
    }

    #[test]
    fn w188_follows_the_impulse_of_the_row_at_t_0() {
        let z = |n: &str, a: &str, b: &str| cap(n, a, b, 2e-4, "zero_state");
        let h = |n: &str, a: &str, b: &str| cap(n, a, b, 1e-7, "include");
        let x = |n: &str, a: &str, b: &str| cap(n, a, b, 1e-7, "exclude");
        let mut xv = x("X", "a", "gnd");
        xv["initial_voltage_v"] = 100.0.into();
        let mut sw =
            json!({"type": "switch", "name": "S", "nodes": ["a", "gnd"], "initially_closed": true});
        sw["on_resistance_ohm"] = 0.0.into();
        let xs = json!({"type": "voltage_source", "name": "XS", "nodes": ["a", "gnd"],
            "waveform": {"type": "dc", "value": 50.0}, "initialization": "exclude"});
        let cccs = json!({"type": "cccs", "name": "G", "sense": ["m", "gnd"],
            "output": ["gnd", "k"], "gain_a_per_a": 1e-3});
        let ccvs = json!({"type": "ccvs", "name": "G2", "sense": ["m", "gnd"],
            "output": ["k", "gnd"], "transresistance_ohm": 0.1});
        // A capacitive load of `exclude` on a bus of its own, p, grounded by a resistance.
        let xload = json!({"type": "three_phase_load", "name": "XL", "bus": "p",
            "rated_voltage_kv": 20.0, "rated_frequency_hz": 50.0, "active_power_mw": 1.0,
            "reactive_power_mvar": -30.0, "initialization": "exclude"});
        let pg = |ph: &str| r(&format!("RP{ph}"), &format!("p.{ph}"), "gnd", 50.0);
        // A pi_line of `exclude`: its shunt capacitances start from 0 V.
        let xline = json!({"type": "pi_line", "name": "XP", "nodes": [["a"], ["pm"]],
            "length_km": 1.0, "sections": 1, "initialization": "exclude",
            "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.1]],
                "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-7]]}});
        // (what, components, outputs, impulse)
        let cases: Vec<(&str, Vec<Value>, Vec<&str>, bool)> = vec![
            (
                "a zero C beside a capacitor (the old rule)",
                vec![z("Z", "a", "gnd"), h("H", "a", "gnd")],
                vec!["Z"],
                true,
            ),
            (
                "two zero C in series, a capacitor across",
                vec![z("Z1", "a", "m"), z("Z2", "m", "gnd"), h("H", "a", "gnd")],
                vec!["Z1"],
                true,
            ),
            (
                "three zero C in series, a capacitor across",
                vec![
                    z("Z1", "a", "m"),
                    z("Z2", "m", "n"),
                    z("Z3", "n", "gnd"),
                    h("H", "a", "gnd"),
                ],
                vec!["Z1"],
                true,
            ),
            (
                "a star of zero C with a node n grounded by 100 ohm, capacitors on a and b",
                vec![
                    z("Z1", "a", "n"),
                    z("Z2", "b", "n"),
                    z("Z3", "c", "n"),
                    r("RN", "n", "gnd", 100.0),
                    h("H1", "a", "gnd"),
                    h("H2", "b", "gnd"),
                ],
                vec!["Z1"],
                true,
            ),
            (
                "the same star, a capacitor on a only",
                vec![
                    z("Z1", "a", "n"),
                    z("Z2", "b", "n"),
                    z("Z3", "c", "n"),
                    r("RN", "n", "gnd", 100.0),
                    h("H1", "a", "gnd"),
                ],
                vec!["Z1"],
                false,
            ),
            (
                "a delta of zero C with capacitors on a and b",
                vec![
                    z("Z1", "a", "b"),
                    z("Z2", "b", "c"),
                    z("Z3", "c", "a"),
                    h("H1", "a", "gnd"),
                    h("H2", "b", "gnd"),
                ],
                vec!["Z1"],
                true,
            ),
            (
                "a delta of zero C with a capacitor on a only",
                vec![
                    z("Z1", "a", "b"),
                    z("Z2", "b", "c"),
                    z("Z3", "c", "a"),
                    h("H1", "a", "gnd"),
                ],
                vec!["Z1"],
                false,
            ),
            (
                "a zero C beside a capacitor `exclude` from 0 V only",
                vec![z("Z", "a", "gnd"), x("X", "a", "gnd")],
                vec!["Z"],
                false,
            ),
            (
                "a zero C beside a capacitor `exclude` from 100 V",
                vec![z("Z", "a", "gnd"), xv.clone()],
                vec!["Z"],
                true,
            ),
            (
                "a zero C, a capacitor `exclude` in series, a capacitor across",
                vec![z("Z", "a", "m"), x("X", "m", "gnd"), h("H", "a", "gnd")],
                vec!["Z"],
                true,
            ),
            (
                "a zero C across a closed switch without a resistance",
                vec![z("Z", "a", "gnd"), sw.clone()],
                vec!["Z"],
                false,
            ),
            (
                "a star and a delta of zero C, capacitors on a and b",
                vec![
                    z("Z1", "a", "n"),
                    z("Z2", "b", "n"),
                    z("Z3", "c", "n"),
                    r("RN", "n", "gnd", 100.0),
                    z("D1", "a", "b"),
                    z("D2", "b", "c"),
                    z("D3", "c", "a"),
                    h("H1", "a", "gnd"),
                    h("H2", "b", "gnd"),
                ],
                vec!["Z1"],
                true,
            ),
            (
                "a zero C beside a source `exclude` of 50 V",
                vec![z("Z", "a", "gnd"), xs.clone()],
                vec!["Z"],
                true,
            ),
            (
                "a zero C, the sense port of a cccs in series, a capacitor across",
                vec![
                    z("Z", "a", "m"),
                    cccs.clone(),
                    r("RK", "k", "gnd", 1.0),
                    h("H", "a", "gnd"),
                ],
                vec!["Z"],
                true,
            ),
            (
                "a zero C, the sense port of a ccvs in series, a capacitor across",
                vec![
                    z("Z", "a", "m"),
                    ccvs.clone(),
                    r("RK", "k", "gnd", 1.0),
                    h("H", "a", "gnd"),
                ],
                vec!["Z"],
                true,
            ),
            (
                "a zero C beside the capacitive load of a component `exclude`",
                vec![
                    z("Z", "p.a", "gnd"),
                    xload.clone(),
                    pg("a"),
                    pg("b"),
                    pg("c"),
                ],
                vec!["Z"],
                false,
            ),
            (
                "a zero C beside the shunt capacitances of a pi_line `exclude`",
                vec![
                    z("Z", "a", "gnd"),
                    xline.clone(),
                    r("RM", "pm", "gnd", 50.0),
                ],
                vec!["Z"],
                false,
            ),
        ];
        for (what, extra, outputs, impulse) in cases {
            let w188 = |h: f64| {
                diagnostics(&circuit(h, &extra, &outputs))
                    .iter()
                    .any(|d| d.code == "W188")
            };
            let (coarse, fine) = (t0(5e-5, &extra, &outputs), t0(1e-5, &extra, &outputs));
            // An impulse grows as 1/h: 5 times from 50 to 10 us.
            assert_eq!(
                fine > 3.0 * coarse && fine > 1e3,
                impulse,
                "{what}: {coarse:.3e} {fine:.3e}"
            );
            assert_eq!(w188(5e-5), impulse, "{what}");
        }
    }
}
