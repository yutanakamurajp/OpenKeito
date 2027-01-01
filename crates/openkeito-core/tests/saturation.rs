//! Magnetic saturation of a synchronous machine (format "0.20"): a curve on
//! the air-gap line against the unsaturated machine, the open-circuit
//! voltage and the no-load field current against the curve, the operating
//! point against its closed form, the order of convergence through a fault
//! and a load rejection, and the bits of a divided circuit and of a
//! frequency scan.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, run_sim, Run};
use openkeito_core::{FrequencyScanner, Simulator};
use openkeito_model::Severity;
use serde_json::{json, Value};

fn column(run: &Run, name: &str) -> Vec<f64> {
    let signal = format!("S({name})");
    let k = run
        .columns
        .iter()
        .position(|n| n == name || *n == signal)
        .unwrap_or_else(|| panic!("no column {name} among {:?}", run.columns));
    run.rows.iter().map(|r| r[k]).collect()
}

fn codes(model: &Value, severity: Severity) -> Vec<&'static str> {
    diagnostics(model)
        .iter()
        .filter(|d| d.severity == severity)
        .map(|d| d.code)
        .collect()
}

const F0: f64 = 60.0;
const S_MVA: f64 = 555.0;
const V_KV: f64 = 24.0;

/// The generator of Kundur's examples 3.1 and 3.2 (555 MVA, 24 kV, 60 Hz),
/// as in `shaft.rs`.
const XD: f64 = 1.81;
const XQ: f64 = 1.76;
const XL: f64 = 0.15;

fn ra() -> f64 {
    0.003
}

/// The open-circuit curve chosen for the tests: the air-gap line up to 0.8,
/// then psi_I = 0.031 (exp(6.93 (V - 0.8)) - 1) (the exponential form of
/// Kundur, section 3.8; the book is not checked), at the voltages 0, 0.8,
/// 0.9, .., 1.3.
fn curve() -> Vec<[f64; 2]> {
    [0.0_f64, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3]
        .iter()
        .map(|&v| {
            let excess = if v > 0.8 {
                0.031 * ((6.93 * (v - 0.8)).exp() - 1.0)
            } else {
                0.0
            };
            [v + excess, v]
        })
        .collect()
}

/// Ks of `curve` at the air-gap flux `psi`: with `cubic`, as the machine
/// joins the points (the monotone cubic of psi_I / V); without, with psi_I
/// on straight lines between them (for comparison).
fn factor(curve: &[[f64; 2]], psi: f64, cubic: bool) -> f64 {
    let voltage: Vec<f64> = curve.iter().map(|p| p[1]).collect();
    let excess: Vec<f64> = curve.iter().map(|p| p[0] - p[1]).collect();
    if cubic {
        let (r, slope) = openkeito_model::saturation_cubic(&voltage, &excess);
        let (r, _) = openkeito_model::saturation_ratio(&voltage, &r, &slope, psi);
        return 1.0 / (1.0 + r);
    }
    if psi <= voltage[0] {
        return 1.0;
    }
    let n = voltage.len();
    let k = (1..n).find(|&k| psi <= voltage[k]).unwrap_or(n - 1);
    let s = (excess[k] - excess[k - 1]) / (voltage[k] - voltage[k - 1]);
    psi / (psi + excess[k - 1] + s * (psi - voltage[k - 1]))
}

fn saturation(q_axis: &str) -> Value {
    json!({"open_circuit_curve": curve(), "q_axis": q_axis})
}

fn machine(extra: Value) -> Value {
    let mut c = json!({
        "type": "synchronous_machine", "name": "G1", "bus": "b1",
        "rated_power_mva": S_MVA, "rated_voltage_kv": V_KV, "frequency_hz": F0,
        "xd_pu": XD, "xq_pu": XQ, "xd_transient_pu": 0.3, "xq_transient_pu": 0.65,
        "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": XL, "ra_pu": ra(),
        "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
        "tq0_subtransient_s": 0.07, "inertia_h_s": 3.5,
    });
    for (k, v) in extra.as_object().expect("an object") {
        c[k] = v.clone();
    }
    c
}

/// Measurement blocks and outputs of the signals `names` of "G1".
fn signals(names: &[&str]) -> (Vec<Value>, Vec<Value>) {
    let controls = names
        .iter()
        .map(|n| {
            json!({"type": "measurement", "name": n,
                   "quantity": {"type": "component_signal", "component": "G1", "signal": n}})
        })
        .collect();
    let outputs = names
        .iter()
        .map(|n| json!({"type": "signal", "signal": n}))
        .collect();
    (controls, outputs)
}

const ALL: [&str; 15] = [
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

fn z_base() -> f64 {
    V_KV * V_KV / S_MVA
}

// ---------------------------------------------------------------------------
// The machine alone.

/// The machine on 1e6 per unit of resistance per phase (open circuit),
/// starting at no load from `voltage_pu`, with the field voltage `field`
/// (its value at t = 0 when `None`).
fn open_circuit(voltage_pu: f64, field: Option<f64>, h: f64, end: f64, extra: Value) -> Value {
    let (mut controls, outputs) = signals(&ALL);
    let mut m = json!({"operating_point": {"voltage_pu": voltage_pu}});
    if let Some(efd) = field {
        controls.push(json!({"type": "constant", "name": "efd", "value": efd}));
        m["field_voltage_signal"] = json!("efd");
    }
    for (k, v) in extra.as_object().expect("an object") {
        m[k] = v.clone();
    }
    let mut components = vec![machine(m)];
    for p in ["a", "b", "c"] {
        components.push(json!({"type": "resistor", "name": format!("R{p}"),
                               "nodes": [format!("b1.{p}"), "gnd"], "resistance_ohm": 1e6 * z_base()}));
    }
    json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

#[test]
fn the_open_circuit_voltage_is_that_of_the_curve() {
    // With the field voltage Efd of a point of the curve held, the
    // open-circuit voltage settles at the voltage of that point: the
    // saturated points 0.9, 1.1 and 1.3 (not the knee at 0.8, on the
    // air-gap line). Each run starts 0.002 per unit below it at no load,
    // and the transient (Td0' = 8 s, shorter where the machine saturates)
    // has decayed after 90 s to some 5e-8.
    for [efd, v] in curve().into_iter().skip(2).step_by(2) {
        let run = run_model(&open_circuit(
            v - 0.002,
            Some(efd),
            1e-3,
            90.0,
            json!({"saturation": saturation("same")}),
        ));
        let vt = column(&run, "terminal_voltage_pu");
        let last = *vt.last().unwrap();
        println!(
            "open circuit Efd {efd}: {last:.9} against the curve {v:.9}: {:.2e}",
            last - v
        );
        assert!((last - v).abs() < 1e-6, "{efd}: {last} {v}");
    }
}

#[test]
fn no_load_starts_on_the_curve() {
    // The field voltage that holds the open-circuit voltage V of a
    // point of the curve is the field current of that point, and the run
    // stays there.
    for [field, v] in curve().into_iter().skip(2).take(4) {
        for q_axis in ["same", "none"] {
            let run = run_model(&open_circuit(
                v,
                None,
                1e-4,
                1.0,
                json!({"saturation": saturation(q_axis)}),
            ));
            assert!(
                run.stats.warnings.iter().all(|w| w.code != "W220"),
                "{:?}",
                run.stats.warnings
            );
            let efd = column(&run, "initial_field_voltage_pu")[0];
            let expected = field;
            println!("no load {v} {q_axis}: Efd {efd:.12} against {expected:.12}");
            assert!((efd - expected).abs() < 1e-9, "{v}: {efd} {expected}");
            // The resistors of the open circuit take 1e-6 per unit, which
            // the operating point does not have: the terminal voltage moves
            // by some 1e-9 as it does without saturation.
            let moves = |run: &Run| {
                let vt = column(run, "terminal_voltage_pu");
                vt.iter().fold(0.0_f64, |m, x| m.max((x - vt[0]).abs()))
            };
            let unsaturated = run_model(&open_circuit(v, None, 1e-4, 1.0, json!({})));
            let (moved, before) = (moves(&run), moves(&unsaturated));
            let field = column(&run, "field_current_pu");
            let field_moved = field.iter().fold(0.0_f64, |m, x| m.max((x - efd).abs()));
            println!(
                "  the voltage moves by {moved:.2e} (unsaturated {before:.2e}), the field \
                 current by {field_moved:.2e}"
            );
            assert!(
                moved <= 2.0 * before + 1e-12 && field_moved < 1e-9,
                "{moved} {field_moved}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The machine on an infinite bus.

/// The line to the infinite bus in per unit.
const LINE: (f64, f64) = (0.003, 0.3);
/// The terminal voltage of the operating point.
const VT: f64 = 1.0;

/// The operating point: `VT` per unit at the terminals, P = 0.9, and the
/// reactive power with which the infinite bus behind `LINE` has 1 per unit.
fn operating_point() -> (f64, f64) {
    let v = VT;
    let (r, x) = LINE;
    let inf = |q: f64| {
        // I = (P - jQ) / V; V_inf = V - (r + jx) I.
        let (ir, ii) = (0.9 / v, -q / v);
        f64::hypot(v - (r * ir - x * ii), -(r * ii + x * ir)) - 1.0
    };
    let (mut lo, mut hi) = (-2.0, 2.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if inf(lo) * inf(mid) <= 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    (0.9, 0.5 * (lo + hi))
}

/// The machine at `operating_point` against the infinite bus, through the
/// breaker CB (opening at `open_at`, at the current zeros) and the line,
/// with `more`.
fn on_infinite_bus(
    method: &str,
    h: f64,
    end: f64,
    extra: Value,
    more: Vec<Value>,
    open_at: Option<f64>,
) -> Value {
    let (p, q) = operating_point();
    let v = VT;
    let (r, x) = LINE;
    let (ir, ii) = (p / v, -q / v);
    let (re, im) = (v - (r * ir - x * ii), -(r * ii + x * ir));
    let mut m = json!({"operating_point": {"active_power_mw": p * S_MVA,
        "reactive_power_mvar": q * S_MVA, "voltage_pu": v, "angle_deg": 0.0}});
    for (k, value) in extra.as_object().expect("an object") {
        m[k] = value.clone();
    }
    let (controls, mut outputs) = signals(&ALL);
    outputs.push(json!({"type": "branch_current", "component": "G1"}));
    let mut breaker = json!({"type": "three_phase_switch", "name": "CB", "buses": ["b1", "m"],
                             "initially_closed": true});
    if let Some(t) = open_at {
        breaker["open_time_s"] = json!(t);
    }
    let w = 2.0 * PI * F0;
    let mut components = vec![
        machine(m),
        breaker,
        json!({"type": "coupled_rl", "name": "LINE", "buses": ["m", "inf"],
               "impedance": {"type": "sequence", "r1_ohm": r * z_base(), "l1_h": x * z_base() / w,
                             "r0_ohm": 3.0 * r * z_base(), "l0_h": 3.0 * x * z_base() / w}}),
        json!({"type": "three_phase_source", "name": "INF", "bus": "inf",
               "line_voltage_rms_v": V_KV * 1e3 * f64::hypot(re, im), "frequency_hz": F0,
               "angle_deg": im.atan2(re).to_degrees()}),
    ];
    components.extend(more);
    json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                       "initialization": "steady_state"},
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

/// A three-phase fault at the terminals of the machine at `start`, cleared
/// 70 ms later at the current zeros.
fn fault(start: f64) -> Value {
    json!({"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
           "fault_resistance_ohm": 1e-3, "start_time_s": start, "clear_time_s": start + 0.07})
}

/// The field voltage that holds the terminal voltage V and the current I
/// (out of the machine, per unit, phase a) at rated speed with `curve`,
/// written out apart from the machine: the air-gap flux |V + (ra + j xl) I|,
/// Ks, the q axis along V + (ra + j (xl + Ks (xq - xl))) I, and
/// Efd = (xd - xl) (psi_ad / (Ks (xd - xl)) + i_d).
fn closed_form_field(v: (f64, f64), i: (f64, f64), ks: &dyn Fn(f64) -> f64) -> f64 {
    let ra = ra();
    let air = f64::hypot(v.0 + ra * i.0 - XL * i.1, v.1 + ra * i.1 + XL * i.0);
    let ks = ks(air);
    let xq = XL + ks * (XQ - XL);
    let e = (v.0 + ra * i.0 - xq * i.1, v.1 + ra * i.1 + xq * i.0);
    let delta = e.1.atan2(e.0);
    // The d axis is at delta - pi/2: x_dq = x e^(-j (delta - pi/2)).
    let (s, c) = (-(delta - PI / 2.0)).sin_cos();
    let rot = |z: (f64, f64)| (z.0 * c - z.1 * s, z.0 * s + z.1 * c);
    let ((_, vq), (id, iq)) = (rot(v), rot(i));
    let psi_ad = vq + ra * iq + XL * id;
    (XD - XL) * (psi_ad / (ks * (XD - XL)) + id)
}

#[test]
fn the_operating_point_needs_the_field_of_its_closed_form() {
    // The field voltage at t = 0 is that of the closed form, and the
    // run stays in the steady state about as well as the unsaturated
    // machine does. For the record, the closed form with the points joined
    // by straight lines and with the exponential the points come from.
    let (p, q) = operating_point();
    let v = (VT, 0.0);
    let i = (p / VT, -q / VT);
    let c = curve();
    let none = |_: f64| 1.0;
    let cubic = |psi: f64| factor(&c, psi, true);
    let lines = |psi: f64| factor(&c, psi, false);
    let exponential = |psi: f64| {
        let excess = if psi > 0.8 {
            0.031 * ((6.93 * (psi - 0.8)).exp() - 1.0)
        } else {
            0.0
        };
        psi / (psi + excess)
    };
    let mut moved = Vec::new();
    for (name, extra, expected) in [
        ("unsaturated", json!({}), closed_form_field(v, i, &none)),
        (
            "saturated",
            json!({"saturation": saturation("same")}),
            closed_form_field(v, i, &cubic),
        ),
        (
            "saturated, operating_point",
            json!({"saturation": saturation("same"), "initialization": "operating_point"}),
            closed_form_field(v, i, &cubic),
        ),
    ] {
        let run = run_model(&on_infinite_bus("2s-dirk", 1e-4, 1.0, extra, vec![], None));
        assert!(
            run.stats.warnings.iter().all(|w| w.code != "W220"),
            "{:?}",
            run.stats.warnings
        );
        let efd = column(&run, "initial_field_voltage_pu")[0];
        let speed = column(&run, "speed_pu");
        let deviation = speed.iter().fold(0.0_f64, |m, x| m.max((x - 1.0).abs()));
        println!(
            "{name}: Q {q:.4}, Efd {efd:.10} against {expected:.10}, speed moves by {deviation:.2e}"
        );
        assert!((efd - expected).abs() < 1e-9, "{name}: {efd} {expected}");
        moved.push(deviation);
    }
    let (a, b, c) = (
        closed_form_field(v, i, &cubic),
        closed_form_field(v, i, &lines),
        closed_form_field(v, i, &exponential),
    );
    println!("Efd: cubic {a:.6}, straight lines {b:.6}, exponential {c:.6}");
    assert!(a > closed_form_field(v, i, &none) + 0.05);
    assert!((a - c).abs() < (b - c).abs());
    // Starting from the phasor solution moves a machine by (w0 h)^2.
    for d in &moved[1..] {
        assert!(*d <= 2.0 * moved[0], "{moved:?}");
    }
}

/// The largest difference of `name` between two runs at the grid points of
/// the coarser one (the last row of each time).
fn difference(coarse: &Run, fine: &Run, name: &str) -> f64 {
    let (a, b) = (column(coarse, name), column(fine, name));
    let last = |run: &Run, k: usize| k + 1 == run.t.len() || run.t[k + 1] > run.t[k];
    let mut j = 0;
    let mut worst = 0.0_f64;
    for k in (0..a.len()).filter(|&k| last(coarse, k)) {
        while j < b.len() && (fine.t[j] < coarse.t[k] - 1e-12 || !last(fine, j)) {
            j += 1;
        }
        assert!(
            (fine.t[j] - coarse.t[k]).abs() < 1e-12,
            "{} {}",
            fine.t[j],
            coarse.t[k]
        );
        worst = worst.max((a[k] - b[j]).abs());
    }
    worst
}

#[test]
fn a_fault_and_a_load_rejection_converge_to_second_order() {
    // A three-phase fault of 70 ms, and the opening of the breaker
    // (the machine at Efd 2.2 is left at no load), q axis "same" and
    // "none": the differences between 100 and 50 us and between 50 and
    // 25 us shrink by 3.5 or more, for the field current with both methods
    // and for the terminal voltage with the trapezoidal rule. With 2S-DIRK
    // the terminal voltage does not shrink so even without saturation
    // (ratios 5.45 for the fault and 0.69 for the load rejection here): the
    // breakers and the fault open at the current zeros, within the steps.
    // The unsaturated machine is run for the record.
    for (event, more, open_at) in [
        ("fault", vec![fault(0.1)], None),
        ("load rejection", vec![], Some(0.1)),
    ] {
        for q_axis in ["same", "none", "unsaturated"] {
            for method in ["2s-dirk", "trapezoidal"] {
                let runs: Vec<Run> = [1e-4, 5e-5, 2.5e-5]
                    .iter()
                    .map(|&h| {
                        run_model(&on_infinite_bus(
                            method,
                            h,
                            0.4,
                            if q_axis == "unsaturated" {
                                json!({})
                            } else {
                                json!({"saturation": saturation(q_axis)})
                            },
                            more.clone(),
                            open_at,
                        ))
                    })
                    .collect();
                for name in ["terminal_voltage_pu", "field_current_pu"] {
                    let d1 = difference(&runs[0], &runs[1], name);
                    let d2 = difference(&runs[1], &runs[2], name);
                    println!(
                        "{event} q {q_axis} {method} {name}: {d1:.3e} {d2:.3e} ratio {:.2}; \
                         iterations at most {} {} {} per step",
                        d1 / d2,
                        runs[0].stats.max_operating_point_iterations,
                        runs[1].stats.max_operating_point_iterations,
                        runs[2].stats.max_operating_point_iterations
                    );
                    let judged = q_axis != "unsaturated"
                        && (name == "field_current_pu" || method == "trapezoidal");
                    if judged {
                        assert!(
                            d1 / d2 >= 3.5,
                            "{event} {q_axis} {method} {name}: {d1} {d2}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_curve_on_the_air_gap_line_is_the_unsaturated_machine() {
    // psi_I = 0 everywhere gives Ks = 1, through a fault.
    let on_line = json!({"saturation": {"open_circuit_curve": [[0.5, 0.5], [1.5, 1.5]],
                                         "q_axis": "same"}});
    let a = run_model(&on_infinite_bus(
        "2s-dirk",
        1e-4,
        1.0,
        on_line,
        vec![fault(0.1)],
        None,
    ));
    let b = run_model(&on_infinite_bus(
        "2s-dirk",
        1e-4,
        1.0,
        json!({}),
        vec![fault(0.1)],
        None,
    ));
    assert_eq!(a.columns, b.columns);
    let mut worst = 0.0_f64;
    for k in 0..a.columns.len() {
        let scale = b
            .rows
            .iter()
            .fold(0.0_f64, |m, r| m.max(r[k].abs()))
            .max(1e-300);
        let d = a
            .rows
            .iter()
            .zip(&b.rows)
            .fold(0.0_f64, |m, (x, y)| m.max((x[k] - y[k]).abs()));
        worst = worst.max(d / scale);
    }
    // The fault clears at the current zeros: rounding moves those instants
    // and the run after them a little.
    println!("on the air-gap line against unsaturated: {worst:.2e}");
    assert!(worst < 1e-11, "{worst:e}");
}

#[test]
fn a_fault_at_the_start_keeps_the_initial_signals_and_runs() {
    // The stages of negligible length at t = 0+ keep the signals of the
    // initial state, and the run through a fault from t = 0 completes.
    let extra = json!({"saturation": saturation("same")});
    let model = on_infinite_bus("2s-dirk", 1e-4, 0.3, extra, vec![fault(0.0)], None);
    let mut quiet = model.clone();
    quiet["components"].as_array_mut().unwrap().pop();
    let (a, b) = (run_model(&model), run_model(&quiet));
    // The phasor solutions of the two circuits differ by rounding.
    for name in ALL {
        let (x, y) = (column(&a, name)[0], column(&b, name)[0]);
        assert!((x - y).abs() <= 1e-14 * x.abs().max(1.0), "{name}: {x} {y}");
    }
    let field = column(&a, "field_current_pu");
    assert!(field.iter().fold(0.0_f64, |m, x| m.max(*x)) > 1.5 * field[0]);
}

#[test]
fn a_divided_circuit_gives_the_same_bits_on_one_thread_and_on_three() {
    // The machine in one part, the source in the other.
    for method in ["2s-dirk", "trapezoidal"] {
        let mut model = on_infinite_bus(
            method,
            5e-5,
            0.3,
            json!({"saturation": saturation("same")}),
            vec![fault(0.1)],
            None,
        );
        model["components"][2] = json!({"type": "bergeron_line", "name": "LINE",
            "buses": ["m", "inf"], "length_km": 50.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                       "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3,
                       "c0_f_per_km": 7e-9}});
        model["simulation"]["partitioning"] = json!("every_line");
        let run = |threads: usize| {
            let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            run_sim(sim, loaded.model.simulation.time_step_s)
        };
        let (one, three) = (run(1), run(3));
        assert!(one.stats.parts > 1);
        assert!(three.stats.threads > 1, "{}", three.stats.threads);
        assert_eq!(one.rows, three.rows, "{method}");
    }
}

#[test]
fn a_frequency_scan_does_not_see_the_saturation() {
    // The scan takes the machine as ra + j x'' with or without saturation.
    let scan = |extra: Value| {
        let mut m = on_infinite_bus("2s-dirk", 1e-4, 0.1, extra, vec![], None);
        m["frequency_scan"] = json!({"frequencies_hz": [10.0, 50.0, 120.0], "nodes": ["b1.a"]});
        let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
        let scanner = FrequencyScanner::from_model(&loaded.model).expect("scan builds");
        let mut rows = Vec::new();
        scanner
            .run(|f, v| {
                rows.push((f, v.to_vec()));
                Ok(())
            })
            .unwrap();
        rows
    };
    let with = scan(json!({"saturation": saturation("same")}));
    assert_eq!(with.len(), 3);
    assert_eq!(format!("{with:?}"), format!("{:?}", scan(json!({}))));
}

#[test]
fn w282_warns_beyond_the_last_point() {
    // The air-gap flux of the operating point is about 1.067: beyond 1.2
    // times the last voltage of a curve that ends at 0.85, within that of
    // `curve` (1.3).
    let short = json!([[0.7, 0.7], [0.86, 0.85]]);
    let run = run_model(&on_infinite_bus(
        "2s-dirk",
        1e-4,
        0.05,
        json!({"saturation": {"open_circuit_curve": short, "q_axis": "same"}}),
        vec![],
        None,
    ));
    let w: Vec<_> = run
        .stats
        .warnings
        .iter()
        .filter(|w| w.code == "W282")
        .collect();
    assert_eq!(w.len(), 1, "{:?}", run.stats.warnings);
    println!("{}", w[0].message);
    let run = run_model(&on_infinite_bus(
        "2s-dirk",
        1e-4,
        0.05,
        json!({"saturation": saturation("same")}),
        vec![],
        None,
    ));
    assert!(run.stats.warnings.iter().all(|w| w.code != "W282"));
}

// ---------------------------------------------------------------------------
// Validation.

fn with_saturation(s: Value, version: &str) -> Value {
    let mut m = on_infinite_bus("2s-dirk", 1e-4, 0.1, json!({"saturation": s}), vec![], None);
    m["version"] = json!(version);
    m
}

#[test]
fn a_saturation_that_does_not_validate_gives_e284() {
    let ok = saturation("same");
    assert!(codes(&with_saturation(ok.clone(), "0.20"), Severity::Error).is_empty());
    assert_eq!(
        codes(&with_saturation(ok.clone(), "0.19"), Severity::Error),
        ["E102"]
    );
    let curve = |points: Value| {
        codes(
            &with_saturation(
                json!({"open_circuit_curve": points, "q_axis": "none"}),
                "0.20",
            ),
            Severity::Error,
        )
    };
    // Valid: two points, a straight segment through the origin.
    assert!(curve(json!([[0.8, 0.8], [1.3, 1.2]])).is_empty());
    assert!(curve(json!([[0.0, 0.0], [1.0, 0.9]])).is_empty());
    // No q_axis.
    let mut s = ok.clone();
    s.as_object_mut().unwrap().remove("q_axis");
    assert_eq!(
        codes(&with_saturation(s, "0.20"), Severity::Error),
        ["E284"]
    );
    // One point.
    assert_eq!(curve(json!([[0.8, 0.8]])), ["E284"]);
    // The first point off the air-gap line.
    assert_eq!(curve(json!([[0.81, 0.8], [1.3, 1.2]])), ["E284"]);
    assert!(curve(json!([[0.8 + 5e-10, 0.8], [1.3, 1.2]])).is_empty());
    // Voltages that do not increase.
    assert_eq!(curve(json!([[0.8, 0.8], [1.3, 1.2], [1.2, 1.1]])), ["E284"]);
    // psi_I that falls: a point left of the air-gap line.
    assert_eq!(curve(json!([[0.8, 0.8], [0.95, 1.0]])), ["E284"]);
    // psi_I that does not fall, but psi_I / V that does: Ks would increase
    // from 0.909 to 0.923 (psi_I 0, 0.1, 0.1).
    assert_eq!(curve(json!([[0.8, 0.8], [1.1, 1.0], [1.3, 1.2]])), ["E284"]);
    assert!(curve(json!([[0.8, 0.8], [1.1, 1.0], [1.34, 1.2]])).is_empty());
}

#[test]
fn a_machine_with_saturation_offers_the_same_signals() {
    let offers = |m: &Value| {
        let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
        loaded.model.components[0].signal_names().len()
    };
    assert_eq!(offers(&with_saturation(saturation("same"), "0.20")), 15);
}

#[test]
fn w282_does_not_count_a_discarded_part() {
    // The generator with a diode from a fast source (150 kV, 970 Hz) on
    // phase a. S2 closes at 0.28 ms and S1 at 0.30 ms, where the diode opens. Under
    // the trapezoidal rule the first half of a part is committed before the
    // part is discarded for the diode (#316): counted, it gave 1.0792 per unit in
    // place of 1.0764. The reference has a switch in place of the diode,
    // closed and opened at the instants of the diode: nothing is discarded
    // there, and the largest air-gap flux is that of the same solution. (No step
    // of this circuit overshoots, so that the diode does not ask for short parts.)
    let components = |diode: Vec<Value>| {
        let rl = |l: f64| json!({"type": "sequence", "r1_ohm": 0.010378, "l1_h": l, "r0_ohm": 0.010378, "l0_h": l});
        let mut all = vec![
            json!({"type": "three_phase_source", "name": "E1", "bus": "b0", "line_voltage_rms_v": 24e3,
                   "frequency_hz": F0, "impedance": rl(2.753e-3)}),
            json!({"type": "coupled_rl", "name": "Z1", "buses": ["b0", "b1"], "impedance": rl(2.753e-4)}),
            machine(json!({
                "operating_point": {"voltage_pu": 1.0, "active_power_mw": 300.0, "reactive_power_mvar": 50.0},
                "saturation": {"open_circuit_curve": [[0.5, 0.5], [0.62, 0.6]], "q_axis": "same"},
            })),
            json!({"type": "switch", "name": "S1", "nodes": ["b1.a", "s1"], "close_time_s": 3.0e-4}),
            json!({"type": "resistor", "name": "R1", "nodes": ["s1", "gnd"], "resistance_ohm": 2.0}),
            json!({"type": "switch", "name": "S2", "nodes": ["b1.a", "s2"], "close_time_s": 2.8e-4}),
            json!({"type": "resistor", "name": "R2", "nodes": ["s2", "gnd"], "resistance_ohm": 15.0}),
            json!({"type": "voltage_source", "name": "EF", "nodes": ["f1", "gnd"],
                   "waveform": {"type": "sine", "amplitude": 150e3, "frequency_hz": 970.0, "phase_deg": 69.0}}),
            json!({"type": "resistor", "name": "RF", "nodes": ["f1", "f2"], "resistance_ohm": 0.66}),
        ];
        all.extend(diode);
        all
    };
    let run = |diode: Vec<Value>| {
        let out = run_model(&json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 5e-4, "end_time_s": 1.5e-3, "method": "trapezoidal",
                           "switching": "interpolated", "initialization": "none"},
            "components": components(diode),
            "outputs": [{"type": "branch_current", "component": "G1"}],
        }));
        let w: Vec<String> = out
            .stats
            .warnings
            .iter()
            .filter(|w| w.code == "W282")
            .map(|w| w.message.clone())
            .collect();
        assert_eq!(w.len(), 1, "{:?}", out.stats.warnings);
        (w[0].clone(), out)
    };
    let (of_diode, out) = run(vec![
        json!({"type": "diode", "name": "D1", "nodes": ["f2", "b1.a"],
        "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e5}),
    ]);
    let times = |action: &str| -> Vec<f64> {
        out.stats
            .events
            .iter()
            .filter(|e| e.component == "D1" && e.action == action)
            .map(|e| e.time_s)
            .collect()
    };
    // It conducts from t = 0 to the instant of S1, and once more.
    let (close, open) = (times("close"), times("open"));
    assert_eq!((close.len(), open.len()), (2, 2), "{:?}", out.stats.events);
    assert_eq!(close[0], 0.0);
    let switch = |name: &str| {
        json!({"type": "switch", "name": name, "nodes": ["f2", "b1.a"],
               "on_resistance_ohm": 1e-3, "off_resistance_ohm": 2e5, "open_at_current_zero": false})
    };
    let (mut first, mut second) = (switch("D1"), switch("D2"));
    first["initially_closed"] = json!(true);
    first["open_time_s"] = json!(open[0]);
    second["close_time_s"] = json!(close[1]);
    second["open_time_s"] = json!(open[1]);
    let (of_switches, reference) = run(vec![first, second]);
    for (a, b) in out.rows.iter().zip(&reference.rows).skip(1) {
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() < 1e-9 * 1e4, "{a} vs {b}");
        }
    }
    assert_eq!(of_diode, of_switches);
}
