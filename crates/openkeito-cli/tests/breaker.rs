//! The switch as a circuit breaker (format 0.16, issues #82 and #88): a
//! control signal `command` opens it at the first current zero after the
//! signal falls below 0.5 and closes it when the signal rises again;
//! `close_at_voltage_zero` closes it at the zero of its voltage; and
//! `three_phase_switch` is three switches written by hand.
//!
//! Checked against closed forms (the current zero of an R-L circuit, the
//! inrush of an L-C circuit closed at a voltage zero), against the same
//! switch commanded by times (byte for byte), against three switches written
//! by hand (byte for byte), and in a circuit divided at a line (issue #51)
//! on one and two threads.

use std::f64::consts::PI;

use openkeito_cli::{load_text, run_texts};
use serde_json::{json, Value};

const PHASES: [&str; 3] = ["a", "b", "c"];
const F: f64 = 50.0;

fn model(
    simulation: Value,
    components: Vec<Value>,
    controls: Vec<Value>,
    outputs: Vec<Value>,
) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.16",
        "simulation": simulation,
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

/// The text of `result.csv` and `events.csv` of a run, and the summary.
fn files(model: &Value) -> (String, String, Value) {
    let (loaded, sha256) = load_text(&model.to_string()).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = run_texts("<inline>", &loaded, &sha256, None);
    assert_eq!(out.code, 0, "{}", out.summary);
    assert_eq!(out.summary["status"], "completed", "{}", out.summary);
    let text = |name: &str| {
        out.texts
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
            .clone()
    };
    (text("result.csv"), text("events.csv"), out.summary)
}

/// The codes of the warnings of a run (W183: the controls start on their
/// own, which a step and a constant do in their steady state).
fn codes(summary: &Value) -> Vec<String> {
    summary["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect()
}

/// The events as (time, component, action).
fn events(text: &str) -> Vec<(f64, String, String)> {
    text.lines()
        .skip(1)
        .map(|l| {
            let f: Vec<&str> = l.split(',').collect();
            (f[0].parse().unwrap(), f[1].to_string(), f[2].to_string())
        })
        .collect()
}

/// The columns of `result.csv` by their names.
fn column(result: &str, name: &str) -> Vec<f64> {
    let mut lines = result.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let k = header
        .iter()
        .position(|h| *h == name)
        .unwrap_or_else(|| panic!("no {name} in {header:?}"));
    lines
        .map(|l| l.split(',').nth(k).unwrap().parse().unwrap())
        .collect()
}

// ---------------------------------------------------------------------------
// Opening at a current zero on a signal (#82).

const VM: f64 = 100.0;
const THETA_DEG: f64 = 20.0;
const R: f64 = 1.0;
const L: f64 = 0.01;

/// An R-L load behind the breaker `CB`, in its steady state at t = 0. The
/// breaker is `breaker` (its nodes are filled in).
fn rl_circuit(h: f64, switching: &str, end: f64, breaker: Value, controls: Vec<Value>) -> Value {
    let mut cb = breaker;
    cb["name"] = json!("CB");
    cb["nodes"] = json!(["n1", "n2"]);
    model(
        json!({"time_step_s": h, "end_time_s": end, "switching": switching, "initialization": "steady_state"}),
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["n1", "gnd"],
                "waveform": {"type": "sine", "amplitude": VM, "frequency_hz": F, "phase_deg": THETA_DEG}}),
            cb,
            json!({"type": "resistor", "name": "R", "nodes": ["n2", "n3"], "resistance_ohm": R}),
            json!({"type": "inductor", "name": "L", "nodes": ["n3", "gnd"], "inductance_h": L}),
        ],
        controls,
        vec![
            json!({"type": "branch_current", "component": "CB"}),
            json!({"type": "node_voltage", "node": "n2"}),
        ],
    )
}

/// The first zero after `t` of the steady current Vm/|Z| sin(wt + theta - phi).
fn current_zero_after(t: f64) -> f64 {
    let w = 2.0 * PI * F;
    let phi = (w * L / R).atan();
    let shift = THETA_DEG.to_radians() - phi;
    let k = ((w * t + shift) / PI).floor() + 1.0;
    (k * PI - shift) / w
}

/// A signal 1 that falls to 0 at `t_open` (and, when given, rises to 1 at
/// `t_close`): the sum of two steps.
fn command(t_open: f64, t_close: Option<f64>) -> Vec<Value> {
    let mut v = vec![
        json!({"type": "step", "name": "down", "time_s": t_open, "before": 1.0, "after": 0.0}),
    ];
    match t_close {
        Some(t) => {
            v.push(json!({"type": "step", "name": "up", "time_s": t, "before": 0.0, "after": 1.0}));
            v.push(json!({"type": "sum", "name": "cmd", "inputs": ["down", "up"], "signs": [1.0, 1.0]}));
        }
        None => v.push(json!({"type": "gain", "name": "cmd", "input": "down", "gain": 1.0})),
    }
    v
}

#[test]
fn a_signal_opens_the_breaker_at_the_first_current_zero_after_it() {
    for (switching, h) in [
        ("interpolated", 1e-6),
        ("interpolated", 1e-5),
        ("interpolated", 5e-5),
        ("grid", 1e-6),
        ("grid", 1e-5),
        ("grid", 5e-5),
    ] {
        // The command falls at a grid point (2000 h of 10 us = 20.2 ms is not
        // a zero of the current).
        let t_c = 0.0202;
        let m = rl_circuit(
            h,
            switching,
            0.04,
            json!({"type": "switch", "initially_closed": true, "command": "cmd"}),
            command(t_c, None),
        );
        let (_, ev, summary) = files(&m);
        let ev = events(&ev);
        assert_eq!(ev.len(), 1, "{ev:?}");
        let (t, name, action) = &ev[0];
        assert_eq!((name.as_str(), action.as_str()), ("CB", "open"));
        let expected = current_zero_after(t_c);
        if switching == "interpolated" {
            // At the zero of the computed current: within 1e-9 s, or the
            // phase error of the method, (w h)^2 / 12 / w (6.5e-8 s at
            // 50 us), of the zero of the exact one.
            let w = 2.0 * PI * F;
            let tolerance = 1e-9_f64.max((w * h).powi(2) / 12.0 / w);
            assert!(
                (t - expected).abs() < tolerance,
                "{switching} {h}: {t} vs {expected}"
            );
            eprintln!("{switching} {h}: {:.3e} s from the zero", t - expected);
        } else {
            // The first grid point at which the current has changed sign.
            assert!(
                *t >= expected && *t < expected + h * (1.0 + 1e-9),
                "{switching} {h}: {t} vs {expected}"
            );
        }
        assert_eq!(codes(&summary), ["W183"], "{summary}");
    }
}

#[test]
fn a_breaker_commanded_by_a_signal_is_the_one_commanded_by_times() {
    // Times at grid points: the signal of a step block changes there, and the
    // switch commanded by times acts there.
    for switching in ["grid", "interpolated"] {
        for at_zero in [true, false] {
            // Opening.
            let by_signal = rl_circuit(
                1e-5,
                switching,
                0.06,
                json!({"type": "switch", "initially_closed": true, "command": "cmd", "open_at_current_zero": at_zero}),
                command(0.0202, None),
            );
            let by_time = rl_circuit(
                1e-5,
                switching,
                0.06,
                json!({"type": "switch", "initially_closed": true, "open_time_s": 0.0202, "open_at_current_zero": at_zero}),
                command(0.0202, None),
            );
            let (a, ea, _) = files(&by_signal);
            let (b, eb, _) = files(&by_time);
            assert!(a == b, "{switching} {at_zero}: result.csv differs");
            assert!(
                ea == eb,
                "{switching} {at_zero}: events.csv differs\n{ea}\n{eb}"
            );
            // Closing (from open, without the steady state of the load).
            let close = |breaker: Value| {
                let mut m = rl_circuit(1e-5, switching, 0.06, breaker, command(0.0, Some(0.0153)));
                m["simulation"]["initialization"] = json!("none");
                m
            };
            let (a, ea, _) = files(&close(
                json!({"type": "switch", "command": "up", "open_at_current_zero": at_zero}),
            ));
            let (b, eb, _) = files(&close(
                json!({"type": "switch", "close_time_s": 0.0153, "open_at_current_zero": at_zero}),
            ));
            assert!(
                a == b,
                "{switching} {at_zero}: result.csv differs (closing)"
            );
            assert!(
                ea == eb,
                "{switching} {at_zero}: events.csv differs (closing)\n{ea}\n{eb}"
            );
        }
    }
}

#[test]
fn a_breaker_opened_and_closed_again_by_its_signal() {
    // Opens at the zero after 20.2 ms, closes at 45.3 ms: the current then
    // follows the closed form of an R-L circuit switched on, with its dc
    // term.
    let h = 1e-6;
    let (t_open, t_close) = (0.0202, 0.0453);
    let m = rl_circuit(
        h,
        "interpolated",
        0.08,
        json!({"type": "switch", "initially_closed": true, "command": "cmd"}),
        command(t_open, Some(t_close)),
    );
    let (result, ev, _) = files(&m);
    let ev = events(&ev);
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert!((ev[0].0 - current_zero_after(t_open)).abs() < 1e-9);
    assert_eq!(ev[1].2, "close");
    assert!((ev[1].0 - t_close).abs() < 1e-12, "{ev:?}");
    let (time, i) = (column(&result, "time_s"), column(&result, "I(CB)"));
    let w = 2.0 * PI * F;
    let z = (R * R + (w * L).powi(2)).sqrt();
    let phi = (w * L / R).atan();
    let tau = L / R;
    let theta = THETA_DEG.to_radians();
    let mut worst: f64 = 0.0;
    for (t, i) in time.iter().zip(&i) {
        if *t > t_close {
            let s = t - t_close;
            let a = w * t_close + theta - phi;
            let exact = VM / z * ((w * s + a).sin() - a.sin() * (-s / tau).exp());
            worst = worst.max((i - exact).abs());
        }
    }
    // The trapezoidal rule at 1 us: (w h)^2 / 12 of the amplitude, 31.4 A.
    assert!(worst < 1e-4 * VM / z, "{worst}");
}

#[test]
fn a_breaker_closed_by_its_signal_stays_in_the_steady_state_for_ten_seconds() {
    let m = rl_circuit(
        1e-4,
        "interpolated",
        10.0,
        json!({"type": "switch", "initially_closed": true, "command": "cmd"}),
        vec![json!({"type": "constant", "name": "cmd", "value": 1.0})],
    );
    let (result, ev, summary) = files(&m);
    assert_eq!(ev.lines().count(), 1, "{ev}");
    assert_eq!(codes(&summary), ["W183"], "{summary}");
    let (time, i) = (column(&result, "time_s"), column(&result, "I(CB)"));
    let w = 2.0 * PI * F;
    let z = (R * R + (w * L).powi(2)).sqrt();
    let phi = (w * L / R).atan();
    let theta = THETA_DEG.to_radians();
    let worst = time
        .iter()
        .zip(&i)
        .map(|(t, i)| (i - VM / z * (w * t + theta - phi).sin()).abs())
        .fold(0.0, f64::max);
    // The trapezoidal rule at 100 us: (w h)^2 / 12 = 8e-5 of the amplitude in
    // phase, which does not grow.
    assert!(worst < 1e-3 * VM / z, "{worst}");
}

// ---------------------------------------------------------------------------
// Closing at a voltage zero (#88).

const LS: f64 = 1e-3;
const C: f64 = 100e-6;

/// A source, an inductance, the switch and an uncharged capacitor.
fn lc_circuit(h: f64, switching: &str, breaker: Value) -> Value {
    let mut cb = breaker;
    cb["name"] = json!("CB");
    cb["nodes"] = json!(["n2", "n3"]);
    model(
        json!({"time_step_s": h, "end_time_s": 0.03, "switching": switching}),
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["n1", "gnd"],
                "waveform": {"type": "sine", "amplitude": VM, "frequency_hz": F}}),
            json!({"type": "inductor", "name": "L", "nodes": ["n1", "n2"], "inductance_h": LS}),
            cb,
            json!({"type": "capacitor", "name": "C", "nodes": ["n3", "gnd"], "capacitance_f": C}),
        ],
        vec![],
        vec![json!({"type": "branch_current", "component": "CB"})],
    )
}

/// The current of the circuit closed at time `t0` at which the source is
/// zero: s Vm w C / (1 - w^2 L C) (cos w(t - t0) - cos w0 (t - t0)).
fn inrush_at_zero(t: f64, t0: f64) -> f64 {
    let w = 2.0 * PI * F;
    let w0 = 1.0 / (LS * C).sqrt();
    let s = (w * t0).cos().signum();
    let tau = t - t0;
    s * VM * w * C / (1.0 - w * w * LS * C) * ((w * tau).cos() - (w0 * tau).cos())
}

#[test]
fn a_breaker_closes_at_the_voltage_zero_after_its_command() {
    // Commanded at 12.6 ms (near the peak of -Vm at 15 ms); the source
    // crosses zero at 20 ms.
    let t_cmd = 0.0126;
    let t_zero = 0.02;
    let peak = |i: &[f64]| i.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let mut synchronous = Vec::new();
    for (switching, h, tolerance) in [
        ("interpolated", 1e-6, 2e-3),
        ("interpolated", 1e-5, 2e-2),
        ("grid", 1e-6, 2e-2),
    ] {
        let m = lc_circuit(
            h,
            switching,
            json!({"type": "switch", "close_time_s": t_cmd, "close_at_voltage_zero": true}),
        );
        let (result, ev, _) = files(&m);
        let ev = events(&ev);
        assert_eq!(ev.len(), 1, "{ev:?}");
        let t0 = ev[0].0;
        if switching == "interpolated" {
            assert!((t0 - t_zero).abs() < 1e-9, "{switching} {h}: {t0}");
        } else {
            assert!(
                t0 >= t_zero && t0 < t_zero + h * (1.0 + 1e-9),
                "{switching} {h}: {t0}"
            );
        }
        let (time, i) = (column(&result, "time_s"), column(&result, "I(CB)"));
        let scale = peak(
            &time
                .iter()
                .map(|&t| {
                    if t > t_zero {
                        inrush_at_zero(t, t_zero)
                    } else {
                        0.0
                    }
                })
                .collect::<Vec<_>>(),
        );
        let worst = time
            .iter()
            .zip(&i)
            .map(|(&t, i)| {
                (i - if t > t0 {
                    inrush_at_zero(t, t_zero)
                } else {
                    0.0
                })
                .abs()
            })
            .fold(0.0, f64::max);
        assert!(
            worst < tolerance * scale,
            "{switching} {h}: {worst} of {scale}"
        );
        synchronous.push(peak(&i));
    }
    // Closed at the command, near the peak of the voltage: the inrush is
    // about Vm sqrt(C / L), several times that of the closing at the zero.
    let (result, ev, _) = files(&lc_circuit(
        1e-6,
        "interpolated",
        json!({"type": "switch", "close_time_s": t_cmd}),
    ));
    assert!((events(&ev)[0].0 - t_cmd).abs() < 1e-12);
    let at_command = peak(&column(&result, "I(CB)"));
    let ratio = at_command / synchronous[0];
    assert!(ratio > 3.0, "{at_command} / {} = {ratio}", synchronous[0]);
    eprintln!(
        "inrush: at the voltage zero {:.3} A, at the command {:.3} A, ratio {ratio:.2}",
        synchronous[0], at_command
    );
}

// ---------------------------------------------------------------------------
// The three-phase switch (#82) is three switches.

/// What a case of the three-phase switch varies.
#[derive(Debug, Clone, Copy)]
struct Case {
    switching: &'static str,
    by_signal: bool,
    at_voltage_zero: bool,
    /// The breaker lies behind a travelling-wave line and the circuit is
    /// divided there (issue #51).
    line: bool,
    threads: usize,
}

const T_OPEN: f64 = 0.0213;
const T_CLOSE: f64 = 0.0427;

fn three_phase(case: Case, breaker: impl Fn(Value) -> Vec<Value>) -> Value {
    let mut sim = json!({"time_step_s": 1e-5, "end_time_s": 0.07, "switching": case.switching, "initialization": "steady_state"});
    if case.line {
        sim["partitioning"] = json!("every_line");
        sim["threads"] = json!(case.threads);
    }
    let mut components = vec![
        json!({"type": "three_phase_source", "name": "G", "bus": "src",
        "line_voltage_rms_v": 6600.0, "frequency_hz": F,
        "impedance": {"type": "sequence", "r1_ohm": 0.05, "l1_h": 2e-3, "r0_ohm": 0.1, "l0_h": 4e-3}}),
    ];
    let from = if case.line {
        components.push(json!({"type": "bergeron_line", "name": "LINE", "buses": ["src", "b1"], "length_km": 15.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                       "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
        "b1"
    } else {
        "src"
    };
    let mut fields = json!({"initially_closed": true});
    if case.by_signal {
        fields["command"] = json!("cmd");
    } else {
        fields["open_time_s"] = json!(T_OPEN);
        fields["close_time_s"] = json!(T_CLOSE);
    }
    if case.at_voltage_zero {
        fields["close_at_voltage_zero"] = json!(true);
    }
    let _ = from;
    components.extend(breaker(fields));
    for ph in PHASES {
        components.push(json!({"type": "resistor", "name": format!("R{ph}"), "nodes": [format!("load.{ph}"), format!("m.{ph}")], "resistance_ohm": 20.0}));
        components.push(json!({"type": "inductor", "name": format!("L{ph}"), "nodes": [format!("m.{ph}"), "gnd"], "inductance_h": 0.05}));
        components.push(json!({"type": "capacitor", "name": format!("C{ph}"), "nodes": [format!("load.{ph}"), "gnd"], "capacitance_f": 2e-6}));
    }
    let controls = if case.by_signal {
        command(T_OPEN, Some(T_CLOSE))
    } else {
        vec![]
    };
    let mut outputs = vec![json!({"type": "bus_voltage", "bus": "load"})];
    for ph in PHASES {
        outputs.push(json!({"type": "branch_current", "component": format!("L{ph}")}));
    }
    model(sim, components, controls, outputs)
}

fn from_bus(case: Case) -> &'static str {
    if case.line {
        "b1"
    } else {
        "src"
    }
}

fn with_component(case: Case) -> Value {
    three_phase(case, |mut f| {
        f["type"] = json!("three_phase_switch");
        f["name"] = json!("CB");
        f["buses"] = json!([from_bus(case), "load"]);
        vec![f]
    })
}

fn by_hand(case: Case) -> Value {
    three_phase(case, |f| {
        PHASES
            .iter()
            .map(|ph| {
                let mut s = f.clone();
                s["type"] = json!("switch");
                s["name"] = json!(format!("CB.{ph}"));
                s["nodes"] = json!([format!("{}.{ph}", from_bus(case)), format!("load.{ph}")]);
                s
            })
            .collect()
    })
}

fn same_files(case: Case) {
    let (result, events_text, summary) = files(&with_component(case));
    let (result_hand, events_hand, summary_hand) = files(&by_hand(case));
    assert!(result == result_hand, "result.csv differs: {case:?}");
    assert!(
        events_text == events_hand,
        "events.csv differs: {case:?}\n{events_text}\n{events_hand}"
    );
    for key in ["warnings", "events"] {
        assert_eq!(summary[key], summary_hand[key], "{key}: {case:?}");
    }
    // Each phase opens at its own current zero after the command, and closes
    // again: six events at six different times.
    let ev = events(&events_text);
    assert_eq!(ev.len(), 6, "{case:?}: {ev:?}");
    for ph in PHASES {
        let name = format!("CB.{ph}");
        let of: Vec<_> = ev.iter().filter(|e| e.1 == name).collect();
        assert_eq!(of.len(), 2, "{case:?}: {ev:?}");
        assert!(
            of[0].2 == "open" && of[0].0 > T_OPEN && of[0].0 < T_OPEN + 0.01,
            "{case:?}: {ev:?}"
        );
        assert!(
            of[1].2 == "close" && of[1].0 >= T_CLOSE - 1e-12,
            "{case:?}: {ev:?}"
        );
    }
    if case.line {
        assert_eq!(summary["solver"]["parts"], 2, "{}", summary["solver"]);
        assert_eq!(
            summary["solver"]["switching_by_parts"], true,
            "{}",
            summary["solver"]
        );
    }
}

#[test]
fn the_three_phase_switch_is_three_switches() {
    for switching in ["grid", "interpolated"] {
        for by_signal in [false, true] {
            for at_voltage_zero in [false, true] {
                same_files(Case {
                    switching,
                    by_signal,
                    at_voltage_zero,
                    line: false,
                    threads: 1,
                });
            }
        }
    }
}

#[test]
fn the_three_phase_switch_in_a_divided_circuit_on_one_and_two_threads() {
    for switching in ["grid", "interpolated"] {
        let mut one = None;
        for threads in [1, 2] {
            let case = Case {
                switching,
                by_signal: true,
                at_voltage_zero: true,
                line: true,
                threads,
            };
            same_files(case);
            let (result, ev, _) = files(&with_component(case));
            match &one {
                None => one = Some((result, ev)),
                Some((r, e)) => {
                    assert!(*r == result, "{switching}: rows differ between threads");
                    assert!(*e == ev, "{switching}: events differ between threads");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// A protection trip with the breaker delay in one run is the two-run
// workaround: find the time of the trip in a first run, open the
// breaker at that time plus its delay in a second.

/// A 6.6 kV feeder with a three-phase fault at the load from 40 ms on that
/// is not removed, behind the breaker `CB` (its fields are `breaker`).
fn feeder(switching: &str, breaker: Value, controls: Vec<Value>) -> Value {
    let mut cb = json!({"type": "three_phase_switch", "name": "CB", "buses": ["src", "b1"],
        "initially_closed": true});
    for (k, v) in breaker.as_object().unwrap() {
        cb[k] = v.clone();
    }
    model(
        json!({"time_step_s": 2e-5, "end_time_s": 0.2, "switching": switching,
            "initialization": "steady_state"}),
        vec![
            json!({"type": "three_phase_source", "name": "G", "bus": "src",
                "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0,
                "impedance": {"type": "sequence", "r1_ohm": 0.1, "l1_h": 0.004,
                    "r0_ohm": 0.2, "l0_h": 0.008}}),
            cb,
            json!({"type": "three_phase_load", "name": "LD", "bus": "b1", "neutral": "gnd",
                "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
                "active_power_mw": 1.0, "reactive_power_mvar": 0.3}),
            json!({"type": "fault", "name": "F", "bus": "b1", "phases": ["a", "b", "c"],
                "ground": true, "fault_resistance_ohm": 0.5, "start_time_s": 0.04}),
        ],
        controls,
        vec![
            json!({"type": "bus_voltage", "bus": "b1"}),
            json!({"type": "branch_current", "component": "CB"}),
            json!({"type": "signal", "signal": "tripped"}),
        ],
    )
}

/// The relay: the current of phase a against 400 A, held over its zeros for
/// 10 ms, latched; `cb_command` is its trip after the delay `delay_s` of the
/// breaker, or 1 (never tripped) when `trip` is false.
fn relay(delay_s: f64, trip: bool) -> Vec<Value> {
    let mut c = vec![
        json!({"type": "measurement", "name": "i_a",
            "quantity": {"type": "branch_current", "component": "CB", "phase": "a"}}),
        json!({"type": "expression", "name": "over", "inputs": ["i_a"], "expression": "abs(i_a) > 400"}),
        json!({"type": "timer", "name": "pickup", "input": "over", "delay_s": 0.01, "mode": "off_delay"}),
        json!({"type": "flip_flop", "name": "tripped", "set": "pickup", "dominant": "set"}),
        json!({"type": "timer", "name": "open_cmd", "input": "tripped", "delay_s": delay_s}),
    ];
    c.push(if trip {
        json!({"type": "expression", "name": "cb_command", "inputs": ["open_cmd"], "expression": "1 - open_cmd"})
    } else {
        json!({"type": "constant", "name": "cb_command", "value": 1.0})
    });
    c
}

#[test]
fn a_protection_trip_in_one_run_is_the_two_run_workaround() {
    for switching in ["interpolated", "grid"] {
        // 2500 steps of 20 us, and a delay that ends within a step.
        for (delay_s, whole_steps) in [(0.05, true), (0.050007, false)] {
            // One run: the breaker follows the trip of the relay.
            let one = feeder(
                switching,
                json!({"command": "cb_command"}),
                relay(delay_s, true),
            );
            let (result_one, events_one, summary) = files(&one);
            assert_eq!(
                codes(&summary),
                ["W183"],
                "{switching} {delay_s}: {summary}"
            );
            // Two runs: the first (the breaker never commanded) gives the
            // time of the trip, the second opens the breaker at that time
            // plus the delay.
            let (first, _, _) = files(&feeder(
                switching,
                json!({"command": "cb_command"}),
                relay(delay_s, false),
            ));
            let t_trip = column(&first, "time_s")
                .into_iter()
                .zip(column(&first, "S(tripped)"))
                .find(|(_, tripped)| *tripped >= 0.5)
                .unwrap_or_else(|| panic!("{switching} {delay_s}: no trip"))
                .0;
            let (result_two, events_two, _) = files(&feeder(
                switching,
                json!({"open_time_s": t_trip + delay_s}),
                relay(delay_s, true),
            ));
            let opened = |text: &str| -> Vec<(f64, String, String)> {
                events(text)
                    .into_iter()
                    .filter(|(_, name, _)| name.starts_with("CB."))
                    .collect()
            };
            let (a, b) = (opened(&events_one), opened(&events_two));
            // Each phase opens, at its own current zero, after the delay.
            assert_eq!(a.len(), 3, "{switching} {delay_s}: {events_one}");
            assert!(a.iter().all(|(_, _, action)| action == "open"));
            assert!(
                a.iter().all(|(t, _, _)| *t > t_trip + delay_s),
                "{switching} {delay_s}: {a:?}"
            );
            // Each phase opens at the first zero of its own current after the
            // command: its current keeps its sign from the command up to the
            // opening, and is nil after it.
            let time = column(&result_one, "time_s");
            for (t_open, name, _) in &a {
                let i = column(&result_one, &format!("I({name})"));
                let peak = i.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
                let before: Vec<f64> = time
                    .iter()
                    .zip(&i)
                    .filter(|(t, _)| **t >= t_trip + delay_s && *t < t_open)
                    .map(|(_, v)| *v)
                    .collect();
                assert!(!before.is_empty(), "{switching} {delay_s} {name}");
                assert!(
                    before.iter().all(|v| *v * before[0] > 0.0),
                    "{switching} {delay_s} {name}: the current crosses zero before it opens"
                );
                assert!(
                    time.iter()
                        .zip(&i)
                        .filter(|(t, _)| **t > *t_open)
                        .all(|(_, v)| v.abs() <= 1e-9 * peak),
                    "{switching} {delay_s} {name}: current after the opening"
                );
            }
            if whole_steps {
                assert!(
                    result_one == result_two,
                    "{switching} {delay_s}: result.csv differs"
                );
                assert!(
                    events_one == events_two,
                    "{switching} {delay_s}: events.csv differs\n{events_one}\n{events_two}"
                );
            } else {
                assert_eq!(a.len(), b.len(), "{switching} {delay_s}: {a:?} {b:?}");
                for (x, y) in a.iter().zip(&b) {
                    assert_eq!((&x.1, &x.2), (&y.1, &y.2));
                    assert!((x.0 - y.0).abs() <= 1e-12, "{switching}: {x:?} vs {y:?}");
                }
                let header = result_one.lines().next().unwrap();
                assert_eq!(header, result_two.lines().next().unwrap());
                for name in header.split(',').skip(1) {
                    let (x, y) = (column(&result_one, name), column(&result_two, name));
                    assert_eq!(x.len(), y.len(), "{name}");
                    let scale = x.iter().fold(0.0_f64, |m, v| m.max(v.abs())).max(1e-300);
                    let worst = x
                        .iter()
                        .zip(&y)
                        .fold(0.0_f64, |m, (u, v)| m.max((u - v).abs()));
                    assert!(
                        worst <= 1e-12 * scale,
                        "{switching} {delay_s} {name}: {worst:e} of {scale:e}"
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The command is a level.

/// The command of a trip pulse that starts 1 ms after a current zero and
/// lasts 2 ms, and the time at which it falls. The next current zero is 10 ms
/// after the one before, so the pulse ends while the breaker waits for it.
fn pulse() -> (f64, Vec<Value>) {
    let t_fall = ((current_zero_after(0.02) + 1e-3) / 1e-5).ceil() * 1e-5;
    (t_fall, command(t_fall, Some(t_fall + 0.002)))
}

#[test]
fn a_command_that_returns_while_the_breaker_waits_for_the_zero_cancels_the_opening() {
    for switching in ["interpolated", "grid"] {
        let (t_fall, controls) = pulse();
        let m = rl_circuit(
            1e-5,
            switching,
            0.06,
            json!({"type": "switch", "initially_closed": true, "command": "cmd"}),
            controls,
        );
        let (_, ev, _) = files(&m);
        // The command is back before the zero (32.9 ms) and nothing opens.
        assert!(current_zero_after(t_fall) > t_fall + 0.002);
        assert_eq!(events(&ev), [], "{switching}: {ev}");
    }
}

#[test]
fn a_command_that_a_latch_holds_opens_the_breaker_at_the_zero() {
    for switching in ["interpolated", "grid"] {
        let (t_fall, _) = pulse();
        // The same pulse, held by a flip-flop that the pulse sets.
        let controls = vec![
            json!({"type": "step", "name": "on", "time_s": t_fall, "before": 0.0, "after": 1.0}),
            json!({"type": "step", "name": "off", "time_s": t_fall + 0.002, "before": 0.0, "after": -1.0}),
            json!({"type": "sum", "name": "pulse", "inputs": ["on", "off"], "signs": [1.0, 1.0]}),
            json!({"type": "flip_flop", "name": "tripped", "set": "pulse", "dominant": "set"}),
            json!({"type": "expression", "name": "cmd", "inputs": ["tripped"], "expression": "1 - tripped"}),
        ];
        let m = rl_circuit(
            1e-5,
            switching,
            0.06,
            json!({"type": "switch", "initially_closed": true, "command": "cmd"}),
            controls,
        );
        let (_, ev, _) = files(&m);
        let ev = events(&ev);
        assert_eq!(ev.len(), 1, "{switching}: {ev:?}");
        assert_eq!((ev[0].1.as_str(), ev[0].2.as_str()), ("CB", "open"));
        let zero = current_zero_after(t_fall);
        if switching == "interpolated" {
            assert!((ev[0].0 - zero).abs() < 1e-9, "{ev:?} vs {zero}");
        } else {
            assert!(
                ev[0].0 >= zero && ev[0].0 < zero + 1e-5 * (1.0 + 1e-9),
                "{ev:?}"
            );
        }
    }
}
