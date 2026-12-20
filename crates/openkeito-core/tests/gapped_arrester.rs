//! An arrester with a series gap (`sparkover_voltage_v` of
//! `nonlinear_resistor`, format "0.15"): the gap is open until the voltage
//! reaches the sparkover voltage, then the resistor follows its
//! characteristic until its current comes to zero, where the gap clears.
//! The circuits have closed forms: a constant current into a capacitor
//! (a ramp of the voltage) and a sine voltage behind a resistor.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, run_whole_switching, Run};
use openkeito_model::Severity;
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn column(run: &Run, name: &str) -> Vec<f64> {
    let k = run.col(name);
    run.rows.iter().map(|r| r[k]).collect()
}

/// The instants of the events `action` ("close": sparkover, "open":
/// clearing) of A1.
fn events(run: &Run, action: &str) -> Vec<f64> {
    run.stats
        .events
        .iter()
        .filter(|e| e.component == "A1" && e.action == action)
        .map(|e| e.time_s)
        .collect()
}

/// i(v) of the characteristic below, symmetric: 1 mA at 800 V, 10 A at
/// 1000 V, 1 kA at 1200 V (and the straight lines between, through the
/// origin below 800 V, continued beyond 1200 V).
const VOLTAGE: [f64; 3] = [800.0, 1000.0, 1200.0];
const CURRENT: [f64; 3] = [1e-3, 10.0, 1000.0];

fn characteristic() -> Value {
    json!({"type": "table", "voltage_v": VOLTAGE, "current_a": CURRENT, "symmetric": true})
}

/// The characteristic evaluated here, from its points.
fn arrester_current(v: f64) -> f64 {
    let (x, y) = (v.abs(), &CURRENT);
    let k = if x <= VOLTAGE[0] {
        return v * y[0] / VOLTAGE[0];
    } else if x <= VOLTAGE[1] {
        0
    } else {
        1
    };
    let g = (y[k + 1] - y[k]) / (VOLTAGE[k + 1] - VOLTAGE[k]);
    v.signum() * (y[k] + g * (x - VOLTAGE[k]))
}

/// The voltage v of the arrester fed by a source e behind a resistance r:
/// v + r i(v) = e, solved segment by segment.
fn behind_resistance(e: f64, r: f64) -> f64 {
    let x = e.abs();
    let lines = [
        (CURRENT[0] / VOLTAGE[0], 0.0, 0.0, VOLTAGE[0]),
        {
            let g = (CURRENT[1] - CURRENT[0]) / (VOLTAGE[1] - VOLTAGE[0]);
            (g, CURRENT[0] - g * VOLTAGE[0], VOLTAGE[0], VOLTAGE[1])
        },
        {
            let g = (CURRENT[2] - CURRENT[1]) / (VOLTAGE[2] - VOLTAGE[1]);
            (g, CURRENT[1] - g * VOLTAGE[1], VOLTAGE[1], f64::INFINITY)
        },
    ];
    for (g, j, lo, hi) in lines {
        let v = (x - r * j) / (1.0 + r * g);
        if v >= lo && v <= hi {
            return e.signum() * v;
        }
    }
    unreachable!("a monotonic characteristic has a solution")
}

fn model(
    version: &str,
    h: f64,
    end: f64,
    switching: &str,
    method: &str,
    components: Value,
) -> Value {
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                       "switching": switching, "initialization": "none"},
        "components": components,
        "outputs": [
            {"type": "node_voltage", "node": "n1"},
            {"type": "branch_current", "component": "A1"},
        ],
    })
}

// ---------------------------------------------------------------------------
// A ramp: a constant current I into a capacitor C, v = I t / C until the
// sparkover at t_s = C V_s / I.

const RAMP_I: f64 = 2.0;
const RAMP_C: f64 = 1e-6;
const SPARKOVER: f64 = 900.0;

fn ramp_t_s() -> f64 {
    RAMP_C * SPARKOVER / RAMP_I
}

/// The ramp with the gapped arrester A1 (`gap`: its sparkover voltage, or
/// none: a plain nonlinear resistor; `arrester` false: no arrester).
fn ramp(gap: Option<f64>, arrester: bool, h: f64, switching: &str, method: &str) -> Value {
    let mut components = vec![
        json!({"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"],
               "waveform": {"type": "dc", "value": RAMP_I}}),
        json!({"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": RAMP_C}),
    ];
    if arrester {
        let mut a1 = json!({"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
                            "characteristic": characteristic()});
        if let Some(v) = gap {
            a1["sparkover_voltage_v"] = json!(v);
        }
        components.push(a1);
    }
    let mut m = model("0.15", h, 1.5e-3, switching, method, json!(components));
    if !arrester {
        m["outputs"] = json!([{"type": "node_voltage", "node": "n1"}]);
    }
    m
}

#[test]
fn a_ramp_sparks_the_gap_over_at_the_sparkover_voltage() {
    // h = 3.7 us does not divide t_s = 450 us: the sparkover lies within a
    // step.
    let h = 3.7e-6;
    let t_s = ramp_t_s();
    for method in METHODS {
        let run = run_model(&ramp(Some(SPARKOVER), true, h, "interpolated", method));
        let closes = events(&run, "close");
        assert_eq!(closes.len(), 1, "{method}: {closes:?}");
        let error = (closes[0] - t_s).abs();
        println!(
            "{method}: sparkover at {:.15e} s, error {error:.1e} s",
            closes[0]
        );
        assert!(error < 1e-9, "{method}: {} against {t_s}", closes[0]);
        assert!(events(&run, "open").is_empty());
        // Before it the ramp, open gap; after it the characteristic.
        let v = column(&run, "V(n1)");
        let i = column(&run, "I(A1)");
        // Row 0 is the solution at t = 0+, ε = 1e-6 h; the trapezoidal rule
        // commits it, which moves the ramp (and the sparkover) by ε.
        let shift = RAMP_I / RAMP_C * 1e-6 * h;
        for (k, &t) in run.t.iter().enumerate().skip(1) {
            if t < t_s {
                let error = (v[k] - RAMP_I * t / RAMP_C).abs();
                assert!(error < shift + 1e-9 * SPARKOVER, "{method} {t}: {error}");
                assert_eq!(i[k], 0.0, "{t}: {} {}", i[k], v[k]);
            } else {
                let expected = arrester_current(v[k]);
                assert!(
                    (i[k] - expected).abs() < 1e-9 * CURRENT[2],
                    "{method} {t}: {} {expected}",
                    i[k]
                );
            }
        }
        // The capacitor discharges into the arrester down to where the
        // arrester takes the source current: 2 A, between 800 and 1000 V.
        let end = *v.last().unwrap();
        let g = (CURRENT[1] - CURRENT[0]) / (VOLTAGE[1] - VOLTAGE[0]);
        let v_end = VOLTAGE[0] + (RAMP_I - CURRENT[0]) / g;
        assert!(
            (end - v_end).abs() < 1e-6 * v_end,
            "{method}: {end} against {v_end}"
        );

        // On the grid the sparkover is the grid point after the step in
        // which the ramp crossed the sparkover voltage.
        let run = run_model(&ramp(Some(SPARKOVER), true, h, "grid", method));
        let closes = events(&run, "close");
        let grid = (t_s / h).ceil() * h;
        assert_eq!(closes.len(), 1, "{method}: {closes:?}");
        assert!(
            (closes[0] - grid).abs() < 1e-12,
            "{method}: {} against {grid}",
            closes[0]
        );
    }
}

#[test]
fn after_the_sparkover_the_arrester_is_the_nonlinear_resistor_alone() {
    // The same circuit with A1 without a gap in series with a switch that
    // closes at the instant of the sparkover. Before it the same solution,
    // to rounding. After it the gap is followed by backward Euler for a time
    // step (`Simulator::damping`), the switch by the stages that follow any
    // action: the first-order step differs from them by a fraction of a
    // volt, which decays with the discharge of the capacitor into the
    // arrester (time constant C / g = 20 us in the segment of 800 to
    // 1000 V).
    let h = 3.7e-6;
    for method in METHODS {
        let gapped = run_model(&ramp(Some(SPARKOVER), true, h, "interpolated", method));
        let t_s = events(&gapped, "close")[0];
        let mut switched = ramp(None, true, h, "interpolated", method);
        switched["components"][2]["nodes"] = json!(["m", "gnd"]);
        switched["components"].as_array_mut().unwrap().push(
            json!({"type": "switch", "name": "S1", "nodes": ["n1", "m"], "close_time_s": t_s}),
        );
        let switched = run_model(&switched);
        let (va, vb) = (column(&gapped, "V(n1)"), column(&switched, "V(n1)"));
        let (ia, ib) = (column(&gapped, "I(A1)"), column(&switched, "I(A1)"));
        assert_eq!(gapped.t, switched.t);
        let mut worst = (0.0_f64, 0.0_f64);
        for k in 0..va.len() {
            let (dv, di) = ((va[k] - vb[k]).abs(), (ia[k] - ib[k]).abs());
            if gapped.t[k] < t_s {
                assert!(dv < 1e-9 * SPARKOVER && di == 0.0, "{method}: {dv} V");
            } else {
                worst.0 = worst.0.max(dv);
                worst.1 = worst.1.max(di);
            }
        }
        let end = (va.last().unwrap() - vb.last().unwrap()).abs();
        println!(
            "{method}: after the sparkover largest differences {:.2e} V, {:.2e} A; \
             at the end {end:.1e} V",
            worst.0, worst.1
        );
        assert!(worst.0 < 1e-3 * SPARKOVER, "{method}: {} V", worst.0);
        assert!(worst.1 < 1e-3 * RAMP_I * 100.0, "{method}: {} A", worst.1);
        assert!(end < 1e-9 * SPARKOVER, "{method}: {end} V");
    }
}

#[test]
fn a_gap_that_never_sparks_over_is_an_open_circuit_to_the_bit() {
    let h = 3.7e-6;
    for method in METHODS {
        for switching in ["interpolated", "grid"] {
            let gapped = run_model(&ramp(Some(1e9), true, h, switching, method));
            let open = run_model(&ramp(None, false, h, switching, method));
            assert_eq!(gapped.t, open.t);
            let v = column(&gapped, "V(n1)");
            let reference = column(&open, "V(n1)");
            for k in 0..v.len() {
                assert_eq!(
                    v[k].to_bits(),
                    reference[k].to_bits(),
                    "{method} {switching}"
                );
            }
            assert!(column(&gapped, "I(A1)").iter().all(|i| *i == 0.0));
            assert!(gapped.stats.events.is_empty());
        }
    }
}

// ---------------------------------------------------------------------------
// A sine voltage E sin(ωt) behind R: the gap sparks over where |e| reaches
// V_s (no current flows before), the arrester then holds the voltage of
// `behind_resistance`, and its current comes to zero with e.

const E: f64 = 1500.0;
const R: f64 = 20.0;
const F: f64 = 50.0;

fn sine(h: f64, switching: &str, method: &str) -> Value {
    model(
        "0.15",
        h,
        0.045,
        switching,
        method,
        json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
             "waveform": {"type": "sine", "amplitude": E, "frequency_hz": F}},
            {"type": "resistor", "name": "R1", "nodes": ["s", "n1"], "resistance_ohm": R},
            {"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
             "characteristic": characteristic(), "sparkover_voltage_v": SPARKOVER},
        ]),
    )
}

/// The sparkovers and clearings up to `end`: each half cycle n sparks over
/// where |e| = V_s and clears at its end, e = 0.
fn sine_instants(end: f64) -> (Vec<f64>, Vec<f64>) {
    let w = 2.0 * PI * F;
    let first = (SPARKOVER / E).asin() / w;
    let half = 0.5 / F;
    let (mut closes, mut opens) = (Vec::new(), Vec::new());
    for n in 0.. {
        let t = n as f64 * half + first;
        if t > end {
            break;
        }
        closes.push(t);
        if (n + 1) as f64 * half <= end {
            opens.push((n + 1) as f64 * half);
        }
    }
    (closes, opens)
}

#[test]
fn a_sine_voltage_sparks_the_gap_over_each_half_cycle_and_it_clears_at_the_current_zero() {
    // h = 30 us: neither the sparkovers nor the zeros lie on grid points.
    let h = 30e-6;
    let w = 2.0 * PI * F;
    let (closes, opens) = sine_instants(0.045);
    for method in METHODS {
        let run = run_model(&sine(h, "interpolated", method));
        let (c, o) = (events(&run, "close"), events(&run, "open"));
        assert_eq!(c.len(), closes.len(), "{method}: {c:?}");
        assert_eq!(o.len(), opens.len(), "{method}: {o:?}");
        let mut worst = (0.0_f64, 0.0_f64);
        for (a, b) in c.iter().zip(&closes) {
            worst.0 = worst.0.max((a - b).abs());
        }
        for (a, b) in o.iter().zip(&opens) {
            worst.1 = worst.1.max((a - b).abs());
        }
        println!(
            "{method}: sparkovers within {:.1e} s, clearings within {:.1e} s",
            worst.0, worst.1
        );
        // The sparkover of a curved voltage is placed by the straight line
        // through the values in the step: an error of about
        // h^2/8 |v''| / |v'| (2.6e-8 s here).
        assert!(worst.0 < 3e-8, "{method}: {c:?} against {closes:?}");
        assert!(worst.1 < 1e-9, "{method}: {o:?} against {opens:?}");
        // Every row: the open gap carries no current and has the source
        // voltage; the conducting one is on the characteristic.
        let v = column(&run, "V(n1)");
        let i = column(&run, "I(A1)");
        let mut largest = 0.0_f64;
        for (k, &t) in run.t.iter().enumerate().skip(1) {
            let e = E * (w * t).sin();
            let conducting = closes
                .iter()
                .zip(opens.iter().chain(std::iter::once(&f64::INFINITY)))
                .any(|(a, b)| t > *a + 1e-12 && t < *b - 1e-12);
            let (v_ref, i_ref) = if conducting {
                let v = behind_resistance(e, R);
                (v, arrester_current(v))
            } else {
                (e, 0.0)
            };
            largest = largest.max((v[k] - v_ref).abs());
            assert!(
                (v[k] - v_ref).abs() < 1e-9 * E,
                "{method} {t}: {} {v_ref}",
                v[k]
            );
            assert!(
                (i[k] - i_ref).abs() < 1e-9 * E / R,
                "{method} {t}: {} {i_ref}",
                i[k]
            );
        }
        println!("{method}: rows within {largest:.1e} V");

        // On the grid both lie at the grid point after their instant.
        let run = run_model(&sine(h, "grid", method));
        let (c, o) = (events(&run, "close"), events(&run, "open"));
        assert_eq!(c.len(), closes.len(), "{method}: {c:?}");
        assert_eq!(o.len(), opens.len(), "{method}: {o:?}");
        for (a, b) in c.iter().zip(&closes).chain(o.iter().zip(&opens)) {
            assert!(*a >= *b && *a < *b + h + 1e-12, "{method}: {a} after {b}");
        }
    }
}

// ---------------------------------------------------------------------------
// A sine voltage behind an inductance: the follow current lags the voltage,
// so at its zero the source voltage is near its peak and the gap sparks over
// again, the other way. The characteristic is steep (10 A at 100 V, 1 kA at
// 200 V), so the arrester holds the voltage low and the follow current is
// nearly that of the inductance alone.

const L_E: f64 = 1500.0;
const L_L: f64 = 0.05;
const L_SPARKOVER: f64 = 1000.0;

/// The gapped arrester A1 behind 50 mH, with `c` beside it. With `close`
/// the gap is replaced by a switch that closes at that time in series with
/// the arrester without a gap.
fn inductive(h: f64, end: f64, method: &str, c: Option<f64>, close: Option<f64>) -> Value {
    let mut a1 = json!({"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
                        "characteristic": {"type": "table", "voltage_v": [100.0, 200.0],
                                           "current_a": [10.0, 1000.0], "symmetric": true}});
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
               "waveform": {"type": "sine", "amplitude": L_E, "frequency_hz": F}}),
        json!({"type": "inductor", "name": "L1", "nodes": ["s", "n1"], "inductance_h": L_L}),
    ];
    match close {
        Some(t) => {
            a1["nodes"] = json!(["m", "gnd"]);
            components.push(
                json!({"type": "switch", "name": "S1", "nodes": ["n1", "m"], "close_time_s": t}),
            );
        }
        None => a1["sparkover_voltage_v"] = json!(L_SPARKOVER),
    }
    components.push(a1);
    if let Some(c) = c {
        components.push(
            json!({"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": c}),
        );
    }
    model("0.15", h, end, "interpolated", method, json!(components))
}

#[test]
fn a_capacitor_beside_the_gap_does_not_clear_it_after_the_sparkover() {
    // 1 nF beside the gap: the sparkover discharges it into the arrester
    // within C / g = 1e-8 s, far less than the step. Before the damping of
    // `Simulator::damping` the 2S-DIRK step after the sparkover left the
    // voltage at -97 V (h = 2 us; it is +0.11 V, and the damped step gives
    // +1.2 V, the rest of the discharge that backward Euler leaves), the
    // trapezoidal rule rang about zero, and the gap cleared and sparked over
    // again and again (151 events up to 16 ms instead of 1, 685 in 60 ms).
    for method in METHODS {
        for h in [2e-6, 2e-5] {
            let end = 0.06;
            let run = run_model(&inductive(h, end, method, Some(1e-9), None));
            let (closes, opens) = (events(&run, "close"), events(&run, "open"));
            // The first sparkover near 2.32 ms, then, at each zero of the
            // follow current, a clearing and a sparkover the other way once
            // the capacitor has charged to the sparkover voltage (about 10
            // us later).
            assert!(closes[0] > 2.3e-3 && closes[0] < 2.34e-3, "{closes:?}");
            assert!(opens[0] > 0.016, "{method} {h}: {opens:?}");
            assert_eq!((closes.len(), opens.len()), (6, 5), "{method} {h}");
            for (k, open) in opens.iter().enumerate() {
                let gap = closes[k + 1] - open;
                assert!(gap > 0.0 && gap < 3e-5, "{method} {h}: {open} {gap}");
            }
            let cut = run
                .stats
                .events
                .iter()
                .filter_map(|e| e.interrupted_current_a)
                .fold(0.0_f64, |m, i| m.max(i.abs()));
            assert!(cut < 2e-3, "{method} {h}: {cut} A");

            // Up to the first clearing the gap conducts forwards: the
            // reference is the arrester without a gap behind a switch that
            // closes at the sparkover, solved with a twentieth of the step.
            let t_s = closes[0];
            let mut fine = inductive(h / 20.0, 0.016, method, Some(1e-9), Some(t_s));
            fine["simulation"]["output_interval_steps"] = json!(20);
            let fine = run_model(&fine);
            let v = column(&run, "V(n1)");
            let i = column(&run, "I(A1)");
            let reference = column(&fine, "V(n1)");
            let mut worst = 0.0_f64;
            for (k, &t) in run.t.iter().enumerate() {
                if t <= t_s || t > 0.016 {
                    continue;
                }
                assert!(v[k] > 0.0 && i[k] > 0.0, "{method} {h} {t}: {} V", v[k]);
                assert!((fine.t[k] - t).abs() < 1e-12);
                if t > t_s + 3.0 * h {
                    worst = worst.max((v[k] - reference[k]).abs());
                }
            }
            println!(
                "{method} h = {h:e}: {} events, from three steps after the sparkover \
                 within {worst:.1e} V of the reference",
                run.stats.events.len()
            );
            assert!(worst < 5e-5 * L_SPARKOVER, "{method} {h}: {worst} V");
        }
    }
}

#[test]
fn a_gap_that_clears_and_sparks_over_the_other_way_at_one_instant_records_both() {
    // Without a capacitor the voltage across the cleared gap is that of the
    // source at once, above the sparkover voltage: the gap sparks over the
    // other way at the instant of its clearing. Each such instant is an
    // open and a close in events.csv, and the arrester is the arrester
    // without a gap from its first sparkover on.
    for method in METHODS {
        for h in [2e-6, 2e-5] {
            let end = 0.06;
            let run = run_model(&inductive(h, end, method, None, None));
            let (closes, opens) = (events(&run, "close"), events(&run, "open"));
            assert_eq!((closes.len(), opens.len()), (6, 5), "{method} {h}");
            assert_eq!(&closes[1..], &opens[..], "{method} {h}");
            let i = column(&run, "I(A1)");
            let reversals = i.windows(2).filter(|w| w[0] * w[1] < 0.0).count();
            assert_eq!(reversals, opens.len(), "{method} {h}");
            assert!(run.stats.warnings.is_empty(), "{:?}", run.stats.warnings);

            let reference = run_model(&inductive(h, end, method, None, Some(closes[0])));
            let (va, vb) = (column(&run, "V(n1)"), column(&reference, "V(n1)"));
            let worst = va
                .iter()
                .zip(&vb)
                .fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
            println!("{method} h = {h:e}: within {worst:.1e} V of the arrester without a gap");
            // Each sparkover is followed by a step of backward Euler, a
            // first-order step: the rows differ by a little more than the
            // error of the methods.
            assert!(worst < 5e-5 * L_E, "{method} {h}: {worst} V");
        }
    }
}

// ---------------------------------------------------------------------------
// The example: a surge on a line sparks the gap over, and the follow current
// of the system clears at its zero.

fn example_model(partitioning: &str) -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/gapped_arrester.json"
    );
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    m["simulation"]["partitioning"] = json!(partitioning);
    m
}

fn example(partitioning: &str) -> Run {
    run_model(&example_model(partitioning))
}

fn example_whole(partitioning: &str) -> Run {
    run_whole_switching(&example_model(partitioning))
}

#[test]
fn the_example_clears_the_follow_current_at_its_zero_and_divides() {
    let (on, off) = (example("every_line"), example("off"));
    assert!(on.stats.parts > 1 && off.stats.parts == 1);
    let (closes, opens) = (events(&off, "close"), events(&off, "open"));
    assert_eq!(
        (closes.len(), opens.len()),
        (1, 1),
        "{:?}",
        off.stats.events
    );
    // The surge arrives 6.84 us after 3 ms and charges the substation to
    // the sparkover voltage within a fraction of a microsecond; the follow
    // current of the 50 Hz system comes to zero near 10 ms.
    assert!(closes[0] > 3.0068e-3 && closes[0] < 3.008e-3, "{closes:?}");
    assert!((opens[0] - 0.01).abs() < 1e-5, "{opens:?}");
    assert_eq!(events(&on, "close"), closes);
    // The opening is found at the zero of the follow current, which the
    // parts on their own reach by other half steps and readings of the
    // lines (below): its instant agrees to rounding (1 unit in the last
    // place since the lines read the old way near the actions of their
    // part).
    let on_opens = events(&on, "open");
    assert_eq!(on_opens.len(), opens.len());
    for (a, b) in on_opens.iter().zip(&opens) {
        assert!(
            (a - b).abs() <= 4.0 * f64::EPSILON * b.abs(),
            "{on_opens:?} {opens:?}"
        );
    }
    // Solved over the whole circuit at every action, the divided circuit
    // gives the undivided one to rounding. When the parts take their own
    // actions, the parts without the gap no longer take the half steps of
    // backward Euler that follow its sparkover, nor the second value of
    // the lines at its instant: 3.1e-6, 1.6e-6 and 3.3e-6 of the largest
    // value.
    let whole = example_whole("every_line");
    assert!(on.stats.switching_by_parts && !whole.stats.switching_by_parts);
    for (name, bound) in [("V(bus)", 5e-6), ("V(sub)", 3e-6), ("I(A1)", 5e-6)] {
        let b = column(&off, name);
        let scale = b.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let diff = |a: Vec<f64>| {
            a.iter()
                .zip(&b)
                .fold(0.0_f64, |m, (x, y)| m.max((x - y).abs()))
                / scale
        };
        let (by_parts, over_whole) = (diff(column(&on, name)), diff(column(&whole, name)));
        assert!(over_whole <= 1e-9, "{name}: {over_whole:e}");
        assert!(by_parts <= bound, "{name}: {by_parts:e}");
    }
}

// ---------------------------------------------------------------------------
// Validation and the steady state.

fn codes(model: &Value) -> Vec<(&'static str, Severity)> {
    diagnostics(model)
        .into_iter()
        .map(|d| (d.code, d.severity))
        .collect()
}

#[test]
fn the_sparkover_voltage_and_its_version_are_checked() {
    let mut m = sine(30e-6, "interpolated", "2s-dirk");
    m["components"][2]["sparkover_voltage_v"] = json!(0.0);
    assert!(codes(&m).contains(&("E130", Severity::Error)));
    m["components"][2]["sparkover_voltage_v"] = json!(-5.0);
    assert!(codes(&m).contains(&("E130", Severity::Error)));
    let mut m = sine(30e-6, "interpolated", "2s-dirk");
    m["version"] = json!("0.14");
    assert!(codes(&m).iter().any(|c| c.1 == Severity::Error));
}

fn w262(run: &Run) -> Vec<String> {
    run.stats
        .warnings
        .iter()
        .filter(|w| w.code == "W262")
        .map(|w| format!("{}: {}", w.path, w.message))
        .collect()
}

#[test]
fn a_steady_state_above_the_sparkover_voltage_gives_w262() {
    let mut m = sine(30e-6, "interpolated", "2s-dirk");
    m["simulation"]["initialization"] = json!("steady_state");
    let w = w262(&run_model(&m));
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(
        w[0].starts_with("A1: ") && w[0].contains("sparkover"),
        "{w:?}"
    );
    // Below it the steady state is that of the open gap, without a warning.
    m["components"][2]["sparkover_voltage_v"] = json!(2000.0);
    let run = run_model(&m);
    assert!(w262(&run).is_empty());
    let v = column(&run, "V(n1)");
    let w = 2.0 * PI * F;
    for (k, &t) in run.t.iter().enumerate().skip(1) {
        assert!((v[k] - E * (w * t).sin()).abs() < 1e-9 * E, "{t}: {}", v[k]);
    }
}

// ---------------------------------------------------------------------------
// A characteristic of high conductance about the origin (10 A at 100 V:
// g = 0.1 S) beside a capacitor of C/g a fraction of the step: the
// sparkover discharges the capacitor from V_s = 1000 V down to the voltage
// I/g at which the arrester takes the source current I, far below V_s.

const STEEP_SPARKOVER: f64 = 1000.0;
const STEEP_G: f64 = 0.1;

/// A dc current `i` into `c` beside A1, from `v0` (the gap sparks over at
/// (V_s - v0) C / i), up to 100 steps after the sparkover.
fn steep(c: f64, i: f64, v0: f64, h: f64, switching: &str, method: &str) -> Value {
    let components = json!([
        {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"],
         "waveform": {"type": "dc", "value": i}},
        {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": c,
         "initial_voltage_v": v0},
        {"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0],
                            "current_a": [10.0, 1000.0], "symmetric": true},
         "sparkover_voltage_v": STEEP_SPARKOVER},
    ]);
    let t_s = c * (STEEP_SPARKOVER - v0) / i;
    model("0.15", h, t_s + 100.0 * h, switching, method, components)
}

/// Runs `steep` and checks that the gap sparks over once and, unless it
/// cleared, ends at I/g. Returns whether it cleared.
fn steep_clears(c: f64, i: f64, v0: f64, h: f64, switching: &str, method: &str) -> bool {
    let run = run_model(&steep(c, i, v0, h, switching, method));
    if !events(&run, "open").is_empty() {
        return true;
    }
    assert_eq!(
        events(&run, "close").len(),
        1,
        "{c} {i} {switching} {method}"
    );
    // The trapezoidal rule leaves a little of the fast mode ringing (its
    // stability function is -0.99 at C/g = h/200).
    let end = *column(&run, "V(n1)").last().unwrap();
    let expected = i / STEEP_G;
    assert!(
        (end - expected).abs() < 1e-2 * expected,
        "{c} {i} {switching} {method}: {end} against {expected}"
    );
    false
}

#[test]
fn a_discharge_far_below_the_sparkover_voltage_does_not_clear_the_gap() {
    // 40 nF with I = 0.1 A and 10 nF with I = 0.01 A (C/g = 0.4 and 0.1 us,
    // h = 2 us), from 0 V: the voltage after the sparkover is 1 V and 0.1 V,
    // 1e-3 and 1e-4 of V_s. A single step of backward Euler after the
    // sparkover left most of the discharge (82 V of 999 V with 40 nF), and
    // the stages of the method took the gap through zero 2 to 3 steps after
    // the sparkover: with the trapezoidal rule at 20 of 20 positions of the
    // sparkover within the step (40 nF) and 11 of 20 (10 nF), with 2S-DIRK
    // at 5 and 1, and on the grid at all of them with both methods. The
    // damping now lasts while the voltage of the gap still falls by more
    // than half its value in a step.
    let h = 2e-6;
    let mut runs = 0;
    for (c, i0) in [(40e-9, 0.1), (10e-9, 0.01)] {
        for switching in ["interpolated", "grid"] {
            for method in METHODS {
                let mut cleared = Vec::new();
                for k in 0..20 {
                    let frac = 0.025 + 0.05 * k as f64;
                    let steps = (c * STEEP_SPARKOVER / i0 / h).floor() + frac;
                    let i = c * STEEP_SPARKOVER / (steps * h);
                    if steep_clears(c, i, 0.0, h, switching, method) {
                        cleared.push(frac);
                    }
                    runs += 1;
                }
                assert!(cleared.is_empty(), "{c} {switching} {method}: {cleared:?}");
            }
        }
    }
    // Beyond: C from 1 nF to 1 uF (C/g from 0.005 to 5 steps) and I/g from
    // 1e-6 to 5e-2 of V_s, the sparkover up to 5 steps after the start (from
    // an initial voltage) at 10 positions within the step.
    for c in [1e-9, 1e-8, 4e-8, 7e-8, 4e-7, 1e-6] {
        for v_end in [1e-3, 3e-3, 1e-2, 1.0, 50.0] {
            let i = STEEP_G * v_end;
            for switching in ["interpolated", "grid"] {
                for method in METHODS {
                    let mut cleared = Vec::new();
                    for k in 0..10 {
                        let frac = 0.05 + 0.1 * k as f64;
                        let per_step = i / c * h;
                        let steps = (STEEP_SPARKOVER / per_step).floor().min(5.0);
                        let v0 = STEEP_SPARKOVER - per_step * (steps + frac);
                        if v0 < 0.0 {
                            // A step of the ramp beyond V_s: no ramp to place.
                            continue;
                        }
                        if steep_clears(c, i, v0, h, switching, method) {
                            cleared.push(frac);
                        }
                        runs += 1;
                    }
                    assert!(
                        cleared.is_empty(),
                        "{c} {v_end} V {switching} {method}: {cleared:?}"
                    );
                }
            }
        }
    }
    println!("{runs} runs, none cleared");
}

// ---------------------------------------------------------------------------
// A discharge to zero: C1 charged above the sparkover voltage, no source,
// so the gap sparks over at t = 0 and the voltage decays to zero by the
// same part in every step. Beside it, not connected, an LC circuit rings
// with 100 V; the backward-Euler steps after the sparkover damp it too
// (about 1e-3 a step at 2 us), so they must end.

/// C1 = `c` from 1100 V beside A1 (`characteristic`, V_s = 1000 V), and
/// L2 = 1 mH with C2 = 1 uF from 100 V, for `end` s.
fn decay(c: f64, characteristic: Value, h: f64, end: f64, method: &str) -> Value {
    let components = json!([
        {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": c,
         "initial_voltage_v": 1100.0},
        {"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
         "characteristic": characteristic, "sparkover_voltage_v": STEEP_SPARKOVER},
        {"type": "inductor", "name": "L2", "nodes": ["n2", "gnd"], "inductance_h": 1e-3},
        {"type": "capacitor", "name": "C2", "nodes": ["n2", "gnd"], "capacitance_f": 1e-6,
         "initial_voltage_v": 100.0},
    ]);
    let mut m = model("0.15", h, end, "interpolated", method, components);
    // Keep both subcircuits in one undivided circuit so the gap's post-sparkover
    // backward-Euler steps actually act on the LC beside it (testing that damping
    // ends) and diode-threshold peaks are shared as before ADR 0009.
    m["simulation"]["partitioning"] = json!("off");
    m["outputs"] = json!([
        {"type": "node_voltage", "node": "n1"},
        {"type": "node_voltage", "node": "n2"},
    ]);
    m
}

#[test]
fn a_discharge_to_zero_ends_its_damping_and_leaves_an_lc_beside_it_ringing() {
    let steep = json!({"type": "table", "voltage_v": [100.0, 200.0],
                       "current_a": [10.0, 1000.0], "symmetric": true});
    // 1 ohm: g = 1 S.
    let linear = json!({"type": "table", "voltage_v": [1000.0, 2000.0], "current_a": [1000.0, 2000.0],
                        "symmetric": true});
    // (C1, characteristic, h, W263): C/g = 0.4, 1, 2, 4 and 8 us at 2 us,
    // and 1 us at 1 us. The first step takes the voltage below 100 V (55 V
    // with 100 nF), where g = 0.1 S; a step of backward Euler then leaves
    // (1 + h/(2 C/g))^-2 of it. At 0.4 us the voltage falls below 1e-6 of
    // V_s within the limit, at 1 us (1/4 a step) just at it (0.8 mV after
    // nine steps: no assertion); at 2 us (4/9), 4 us (0.64 < 2/3) and 1 us
    // at 1 us (4/9) it reaches the limit; at 8 us (0.79) it no longer falls
    // fast and the damping ends after one step.
    let cases = [
        (40e-9, &steep, 2e-6, Some(false)),
        (100e-9, &steep, 2e-6, None),
        (200e-9, &steep, 2e-6, Some(true)),
        (400e-9, &steep, 2e-6, Some(true)),
        (800e-9, &steep, 2e-6, Some(false)),
        (1e-6, &linear, 1e-6, Some(true)),
    ];
    // The LC rings at 1/(2 pi sqrt(LC)) = 5.03 kHz; the last period of 20 ms.
    let end = 20e-3;
    let period = 2.0 * PI * (1e-3_f64 * 1e-6).sqrt();
    for (c, characteristic, h, capped) in cases {
        for method in METHODS {
            let run = run_model(&decay(c, characteristic.clone(), h, end, method));
            let v2 = column(&run, "V(n2)");
            let amplitude = run
                .t
                .iter()
                .zip(&v2)
                .filter(|(&t, _)| t > end - period)
                .map(|(_, v)| v.abs())
                .fold(0.0, f64::max);
            let v1 = *column(&run, "V(n1)").last().unwrap();
            let w263: Vec<&str> = run
                .stats
                .warnings
                .iter()
                .filter(|w| w.code == "W263")
                .map(|w| w.path.as_str())
                .collect();
            println!(
                "{c} F, h = {h} s, {method}: LC amplitude {amplitude:.3} V, V(n1) {v1:e} V, \
                 W263 {w263:?}, {} closes, {} opens",
                events(&run, "close").len(),
                events(&run, "open").len()
            );
            assert_eq!(events(&run, "close").len(), 1, "{c} {method}");
            assert!(events(&run, "open").is_empty(), "{c} {h} {method}");
            assert!(amplitude > 99.0, "{c} {h} {method}: {amplitude}");
            assert!(v1.abs() < 1e-3, "{c} {h} {method}: {v1}");
            match capped {
                Some(true) => assert_eq!(w263, ["A1"], "{c} {h} {method}"),
                Some(false) => assert!(w263.is_empty(), "{c} {h} {method}: {w263:?}"),
                None => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// A sparkover at a grid point after the start, followed by a discharge to
// zero: J1 charges C1 = 400 nF (C/g = 4 us) at 5 V a step of 2 us from
// 947.5 V, so with switching at grid points the gap sparks over at the grid
// point of 22 us (1002.5 V), and J1 is cut off at that grid point or at the
// next one. An action at a grid point (the sparkover, the cut) leaves the
// trial solution of `settle` there, which depends on the method; the
// damping follows the solutions at the ends of the steps.

const CUT_H: f64 = 2e-6;
const CUT_SPARKOVER_S: f64 = 22e-6;

/// The circuit above with J1 cut off at `cut` s.
fn cut(cut: f64, method: &str) -> Value {
    let components = json!([
        {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"],
         "waveform": {"type": "step", "time_s": cut, "before": 1.0, "after": 0.0}},
        {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": 400e-9,
         "initial_voltage_v": 947.5},
        {"type": "nonlinear_resistor", "name": "A1", "nodes": ["n1", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0],
                            "current_a": [10.0, 1000.0], "symmetric": true},
         "sparkover_voltage_v": STEEP_SPARKOVER},
    ]);
    model("0.15", CUT_H, 100.0 * CUT_H, "grid", method, components)
}

#[test]
fn a_sparkover_at_a_later_grid_point_is_damped_alike_by_both_methods() {
    // The voltage falls by the factor 0.64 (C/g = 2 h; with the source on in
    // the first step, from 100 V) in every step of backward Euler, and the
    // damping reaches its limit (W263) with both methods: nine steps of
    // backward Euler after the sparkover. Before, the first comparison was
    // with the trial solution of the sparkover (with the cut a step later,
    // 134 V with the trapezoidal rule and 157 V with 2S-DIRK): with the cut
    // at the sparkover, the damping ended after one step with the
    // trapezoidal rule and reached the limit with 2S-DIRK; with the cut a
    // step later, it ended after two steps (one extension) with both.
    for t_cut in [CUT_SPARKOVER_S, CUT_SPARKOVER_S + CUT_H] {
        let mut rows = Vec::new();
        for method in METHODS {
            let run = run_model(&cut(t_cut, method));
            let w263: Vec<&str> = run
                .stats
                .warnings
                .iter()
                .filter(|w| w.code == "W263")
                .map(|w| w.path.as_str())
                .collect();
            let close = events(&run, "close");
            assert_eq!(close.len(), 1, "{t_cut} {method}");
            assert!(
                (close[0] - CUT_SPARKOVER_S).abs() < 1e-12,
                "{t_cut} {method}: {close:?}"
            );
            assert!(events(&run, "open").is_empty(), "{t_cut} {method}");
            assert_eq!(w263, ["A1"], "{t_cut} {method}");
            let v = column(&run, "V(n1)");
            assert!(v.last().unwrap().abs() < 1e-6, "{t_cut} {method}: {v:?}");
            rows.push(run.t.iter().copied().zip(v).collect::<Vec<_>>());
        }
        // The rows of the nine steps of backward Euler are those of the same
        // steps from the same state, under both methods.
        let mut damped = 0;
        for (a, b) in rows[0].iter().zip(&rows[1]) {
            let t = a.0;
            if t > CUT_SPARKOVER_S + 1e-12 && t < CUT_SPARKOVER_S + 9.5 * CUT_H {
                assert!(
                    (a.1 - b.1).abs() < 1e-7,
                    "{t_cut}, {t}: {} against {}",
                    a.1,
                    b.1
                );
                damped += 1;
            }
        }
        assert_eq!(damped, 9);
    }
}
