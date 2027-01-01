//! The induction machine (format "0.20"): the steady state against the
//! slip of its equivalent circuit, also behind a source impedance and as a
//! generator; the locked rotor against the impedance at slip 1; the free
//! acceleration against an accurate solution of the same equations in the
//! frame of the synchronous speed and in that of the rotor; the bits of a
//! divided circuit, of a frequency scan and of t = 0+; the diagnostics.
//!
//! The machine is one chosen for the tests (0.5 MVA, 0.4 kV, 50 Hz; rs 0.03,
//! xls 0.1, xm 3.0, rr 0.025, xlr 0.1 per unit, H 0.5 s): a motor of some
//! hundred kW with a breakdown torque of 2.06 pu at slip 0.126.

mod common;

use std::f64::consts::PI;

use common::{diagnostics, run_model, try_run, Run};
use openkeito_core::{Complex64, FrequencyScanner, Simulator};
use openkeito_model::Severity;
use serde_json::{json, Value};

const RS: f64 = 0.03;
const XLS: f64 = 0.1;
const XM: f64 = 3.0;
const RR: f64 = 0.025;
const XLR: f64 = 0.1;
const H: f64 = 0.5;
const FREQUENCY_HZ: f64 = 50.0;
const POWER_MVA: f64 = 0.5;
const VOLTAGE_KV: f64 = 0.4;
/// The base impedance in ohm.
const Z_BASE: f64 = VOLTAGE_KV * VOLTAGE_KV / POWER_MVA;

const SIGNALS: [&str; 9] = [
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

/// The machine with the fields `extra`.
fn motor(extra: Value) -> Value {
    let mut c = json!({
        "type": "induction_machine", "name": "M1", "bus": "b1",
        "rated_power_mva": POWER_MVA, "rated_voltage_kv": VOLTAGE_KV, "frequency_hz": FREQUENCY_HZ,
        "rs_pu": RS, "xls_pu": XLS, "xm_pu": XM, "rr_pu": RR, "xlr_pu": XLR, "inertia_h_s": H,
    });
    for (k, v) in extra.as_object().expect("an object") {
        c[k] = v.clone();
    }
    c
}

/// The machine on the bus b1 of a source of `voltage_pu` behind the
/// impedance `z_pu` (per unit of the machine; none for 0), with the
/// signals of the machine, its phase currents and the bus voltages as
/// outputs.
fn circuit(
    simulation: Value,
    machine: Value,
    voltage_pu: f64,
    z_pu: Complex64,
    more: Vec<Value>,
) -> Value {
    let omega0 = 2.0 * PI * FREQUENCY_HZ;
    let mut source = json!({"type": "three_phase_source", "name": "S1", "bus": "b1",
        "line_voltage_rms_v": VOLTAGE_KV * 1e3 * voltage_pu, "frequency_hz": FREQUENCY_HZ});
    if z_pu.norm() > 0.0 {
        let (r, l) = (z_pu.re * Z_BASE, z_pu.im * Z_BASE / omega0);
        source["impedance"] =
            json!({"type": "sequence", "r1_ohm": r, "l1_h": l, "r0_ohm": r, "l0_h": l});
    }
    let mut controls: Vec<Value> = SIGNALS
        .iter()
        .map(|n| {
            json!({"type": "measurement", "name": n,
                   "quantity": {"type": "component_signal", "component": "M1", "signal": n}})
        })
        .collect();
    let mut outputs: Vec<Value> = SIGNALS
        .iter()
        .map(|n| json!({"type": "signal", "signal": n}))
        .collect();
    let is_component = |c: &Value| {
        ["bus", "buses", "nodes"]
            .iter()
            .any(|k| c.get(*k).is_some())
    };
    let (components, extra): (Vec<Value>, Vec<Value>) = more.into_iter().partition(is_component);
    controls.extend(extra);
    outputs.push(json!({"type": "branch_current", "component": "M1"}));
    outputs.push(json!({"type": "bus_voltage", "bus": "b1"}));
    let mut all = vec![source, machine];
    all.extend(components);
    json!({
        "format": "openkeito-model", "version": "0.20",
        "simulation": simulation,
        "components": all,
        "controls": controls,
        "outputs": outputs,
    })
}

// ---------------------------------------------------------------------------
// The equivalent circuit.

/// rs + j xls + (j xm) || (rr / s + j xlr), written without dividing by s.
fn impedance(s: f64) -> Complex64 {
    let rotor = Complex64::new(RR, s * XLR) / Complex64::new(RR, s * (XM + XLR));
    Complex64::new(RS, XLS) + Complex64::new(0.0, XM) * rotor
}

/// The electrical torque (motor) of the equivalent circuit at the slip `s`
/// behind a source of `v` and the impedance `z`: the air-gap power
/// |I_r|^2 rr / s, with I_r = I j xm s / (rr + j s (xm + xlr)).
fn torque(s: f64, v: f64, z: Complex64) -> f64 {
    let i = v / (impedance(s) + z);
    let rotor = i * Complex64::new(0.0, XM * s) / Complex64::new(RR, s * (XM + XLR));
    if s == 0.0 {
        0.0
    } else {
        rotor.norm_sqr() * RR / s
    }
}

/// The slip of the steady state at the load torque `load` (coefficients of
/// 1, w, w^2): the root of Te(s) = T_load(1 - s) between the slips of the
/// largest torques as a generator and as a motor, by bisection on a
/// sampled bracket (independent of the closed form the machine uses).
fn slip(load: [f64; 3], v: f64, z: Complex64) -> f64 {
    let balance = |s: f64| {
        let w = 1.0 - s;
        torque(s, v, z) - (load[0] + load[1] * w + load[2] * w * w)
    };
    // The slips of the extreme torques, sampled finely, then refined.
    let n = 20000;
    let samples: Vec<f64> = (0..=n).map(|k| -1.0 + 2.0 * k as f64 / n as f64).collect();
    let best = |sign: f64| {
        samples
            .iter()
            .copied()
            .max_by(|a, b| (sign * torque(*a, v, z)).total_cmp(&(sign * torque(*b, v, z))))
            .unwrap()
    };
    let (mut lo, mut hi) = (best(-1.0), best(1.0));
    assert!(
        balance(lo) < 0.0 && balance(hi) > 0.0,
        "no slip in [{lo}, {hi}]"
    );
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        if balance(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

// ---------------------------------------------------------------------------
// The steady state.

/// The machine at the load torque `load` on a source behind `z` from the
/// steady state, with the method `method`, the time step `h` and the end
/// `end`.
fn steady_run(method: &str, h: f64, end: f64, load: [f64; 3], v: f64, z: Complex64) -> Run {
    let model = circuit(
        json!({"time_step_s": h, "end_time_s": end, "method": method,
               "initialization": "steady_state"}),
        motor(
            json!({"load_torque": {"constant_pu": load[0], "linear_pu": load[1],
                                     "quadratic_pu": load[2]}}),
        ),
        v,
        z,
        vec![],
    );
    run_model(&model)
}

/// The difference of the slip at the end of a run from the steady state,
/// and that at t = 0.
fn slip_drift(run: &Run, exact: f64) -> (f64, f64) {
    let s = column(run, "slip");
    ((s[s.len() - 1] - exact).abs(), (s[0] - exact).abs())
}

#[test]
fn the_steady_slip_is_that_of_the_equivalent_circuit() {
    // On an infinite bus, the slip at t = 0 is the root of the
    // equivalent circuit (the phasor solution iterates to it), and after a
    // second it has moved by the difference of the steady state of the
    // stage formula, of second order in the time step.
    for load in [0.0, 0.25, 0.5, 0.78, 1.0] {
        let exact = slip([load, 0.0, 0.0], 1.0, Complex64::ZERO);
        for method in ["trapezoidal", "2s-dirk"] {
            let coarse = steady_run(method, 1e-4, 1.0, [load, 0.0, 0.0], 1.0, Complex64::ZERO);
            let fine = steady_run(method, 5e-5, 1.0, [load, 0.0, 0.0], 1.0, Complex64::ZERO);
            let (d1, at0) = slip_drift(&coarse, exact);
            let (d2, _) = slip_drift(&fine, exact);
            let solutions = coarse
                .stats
                .initialization
                .as_ref()
                .unwrap()
                .phasor_solutions;
            println!(
                "K1 load {load} {method}: slip {exact:.10}, t = 0 {at0:.1e}, 1 s {d1:.2e} (100 us) \
                 {d2:.2e} (50 us), ratio {:.2}, phasor solutions {solutions:?}",
                d1 / d2
            );
            assert!(at0 < 1e-9, "{load} {method}: {at0:e}");
            assert!(d1 < 2e-6, "{load} {method}: {d1:e}");
            if d1 > 1e-11 {
                assert!(d1 / d2 >= 3.5, "{load} {method}: {d1:e} {d2:e}");
            }
            assert!(!coarse.stats.warnings.iter().any(|w| w.code == "W220"));
        }
    }
}

// ---------------------------------------------------------------------------
// The free acceleration.

/// The state of the reference: the stator and rotor fluxes (complex, in
/// a frame at the angle `frame` from the synchronous one: the rotor or the
/// synchronous frame), the speed and the angle of the rotor delta
/// (theta = w0 t + delta - pi/2 of its d axis).
#[derive(Clone, Copy)]
struct State {
    stator: Complex64,
    rotor: Complex64,
    w: f64,
    delta: f64,
}

/// The currents (motor convention) of the fluxes of a state:
/// psi_s = xs i_s + xm i_r, psi_r = xm i_s + xr i_r.
fn currents(y: &State) -> (Complex64, Complex64) {
    let (xs, xr) = (XLS + XM, XLR + XM);
    let det = xs * xr - XM * XM;
    (
        (xr * y.stator - XM * y.rotor) / det,
        (xs * y.rotor - XM * y.stator) / det,
    )
}

/// The derivatives of the fifth-order model (motor convention, per unit),
/// in the frame of the rotor (`rotor_frame`) or of the synchronous speed,
/// on the voltage of phase a cos(w0 t), whose dq value in the frame at the
/// angle delta_f (theta_f = w0 t + delta_f - pi/2) is j e^(-j delta_f):
/// d(psi_s)/dt = w0 (v - rs i_s - j w_f psi_s), d(psi_r)/dt = w0 (-rr i_r -
/// j (w_f - w) psi_r), 2 H dw/dt = Te - T_load(w), Te = Im(conj(psi_s) i_s).
fn derivative(y: &State, rotor_frame: bool, load: [f64; 3]) -> State {
    let omega0 = 2.0 * PI * FREQUENCY_HZ;
    let (is, ir) = currents(y);
    let (w_frame, delta_frame) = if rotor_frame {
        (y.w, y.delta)
    } else {
        (1.0, 0.0)
    };
    let v = Complex64::new(0.0, 1.0) * Complex64::from_polar(1.0, -delta_frame);
    let j = Complex64::new(0.0, 1.0);
    let te = (y.stator.conj() * is).im;
    State {
        stator: omega0 * (v - RS * is - j * w_frame * y.stator),
        rotor: omega0 * (-RR * ir - j * (w_frame - y.w) * y.rotor),
        w: (te - (load[0] + load[1] * y.w + load[2] * y.w * y.w)) / (2.0 * H),
        delta: omega0 * (y.w - 1.0),
    }
}

fn step(y: &State, k: &State, c: f64) -> State {
    State {
        stator: y.stator + c * k.stator,
        rotor: y.rotor + c * k.rotor,
        w: y.w + c * k.w,
        delta: y.delta + c * k.delta,
    }
}

/// The phase currents (motor convention), the torque and the speed of a
/// state at the time `t`, with the stator current in the frame at the
/// angle delta_f.
fn outputs(y: &State, t: f64, rotor_frame: bool) -> [f64; 5] {
    let omega0 = 2.0 * PI * FREQUENCY_HZ;
    let (is, _) = currents(y);
    let delta_frame = if rotor_frame { y.delta } else { 0.0 };
    let theta = omega0 * t + delta_frame - PI / 2.0;
    let phase = |shift: f64| {
        let (s, c) = (theta + shift).sin_cos();
        is.re * c - is.im * s
    };
    [
        phase(0.0),
        phase(-2.0 * PI / 3.0),
        phase(2.0 * PI / 3.0),
        (y.stator.conj() * is).im,
        y.w,
    ]
}

/// The free acceleration from standstill without flux on 1 pu at t = 0,
/// at the grid points of the step `h` up to `end`: classical Runge-Kutta
/// with `substeps` steps per grid step. Its error, (lambda dt)^4 of the
/// fastest mode (some hundred 1/s), is far below that of the run.
fn free_acceleration_reference(
    h: f64,
    end: f64,
    rotor_frame: bool,
    substeps: usize,
) -> Vec<[f64; 5]> {
    let load = [0.0; 3];
    let mut y = State {
        stator: Complex64::ZERO,
        rotor: Complex64::ZERO,
        w: 0.0,
        delta: 0.0,
    };
    let n = (end / h).round() as usize;
    let dt = h / substeps as f64;
    let mut out = vec![outputs(&y, 0.0, rotor_frame)];
    for k in 0..n {
        for _ in 0..substeps {
            let k1 = derivative(&y, rotor_frame, load);
            let k2 = derivative(&step(&y, &k1, 0.5 * dt), rotor_frame, load);
            let k3 = derivative(&step(&y, &k2, 0.5 * dt), rotor_frame, load);
            let k4 = derivative(&step(&y, &k3, dt), rotor_frame, load);
            y = State {
                stator: y.stator
                    + dt / 6.0 * (k1.stator + 2.0 * k2.stator + 2.0 * k3.stator + k4.stator),
                rotor: y.rotor + dt / 6.0 * (k1.rotor + 2.0 * k2.rotor + 2.0 * k3.rotor + k4.rotor),
                w: y.w + dt / 6.0 * (k1.w + 2.0 * k2.w + 2.0 * k3.w + k4.w),
                delta: y.delta + dt / 6.0 * (k1.delta + 2.0 * k2.delta + 2.0 * k3.delta + k4.delta),
            };
        }
        out.push(outputs(&y, (k + 1) as f64 * h, rotor_frame));
    }
    out
}

/// A free acceleration of the machine: standstill without flux
/// (`"initialization": "none"`, initial_slip 1) on 1 pu from t = 0, no load.
fn free_acceleration(method: &str, h: f64, end: f64) -> Run {
    let model = circuit(
        json!({"time_step_s": h, "end_time_s": end, "method": method, "initialization": "none"}),
        motor(json!({"initial_slip": 1.0})),
        1.0,
        Complex64::ZERO,
        vec![],
    );
    run_model(&model)
}

/// The largest errors of the phase currents (per unit), of the torque and
/// of the speed of a free acceleration against the reference.
fn free_acceleration_errors(run: &Run, reference: &[[f64; 5]]) -> [f64; 3] {
    let i_base = (2.0_f64 / 3.0).sqrt() * POWER_MVA * 1e6 / (VOLTAGE_KV * 1e3);
    let got: Vec<[f64; 5]> = (0..run.t.len())
        .map(|n| {
            let i = |p: &str| run.rows[n][run.col(&format!("I(M1.{p})"))] / i_base;
            [
                i("a"),
                i("b"),
                i("c"),
                column(run, "electrical_torque_pu")[n],
                column(run, "speed_pu")[n],
            ]
        })
        .collect();
    assert_eq!(got.len(), reference.len());
    let mut e = [0.0_f64; 3];
    for (g, r) in got.iter().zip(reference) {
        for p in 0..3 {
            e[0] = e[0].max((g[p] - r[p]).abs());
        }
        e[1] = e[1].max((g[3] - r[3]).abs());
        e[2] = e[2].max((g[4] - r[4]).abs());
    }
    e
}

#[test]
fn the_two_frames_of_the_reference_agree() {
    // The reference in the frame of the rotor (the states of the
    // machine) and in the synchronous frame (that of the equivalent circuit)
    // are the same solution.
    let rotor = free_acceleration_reference(1e-4, 0.6, true, 40);
    let synchronous = free_acceleration_reference(1e-4, 0.6, false, 40);
    let mut worst = 0.0_f64;
    for (a, b) in rotor.iter().zip(&synchronous) {
        for k in 0..5 {
            worst = worst.max((a[k] - b[k]).abs());
        }
    }
    println!("K5: the two frames differ by {worst:.1e}");
    assert!(worst < 1e-10, "{worst:e}");
}

#[test]
fn the_free_acceleration_follows_the_accurate_solution_to_second_order() {
    // From standstill without flux on 1 pu. The stator currents swing
    // at 50 Hz in the frame of the rotor at the start, which the guess of
    // the dq currents extrapolates; the iterations per stage are counted.
    let end = 0.6;
    for method in ["trapezoidal", "2s-dirk"] {
        let mut errors = Vec::new();
        for h in [1e-4, 5e-5, 2e-5] {
            let run = free_acceleration(method, h, end);
            let reference =
                free_acceleration_reference(h, end, true, (h / 2.5e-6).round() as usize);
            let e = free_acceleration_errors(&run, &reference);
            let stages = run.t.len() as f64 * if method == "2s-dirk" { 2.0 } else { 1.0 };
            println!(
                "K4 {method} {:.0} us: current {:.2e}, torque {:.2e}, speed {:.2e}; solutions per \
                 stage {:.2}, speed at {end} s {:.6}",
                h * 1e6,
                e[0],
                e[1],
                e[2],
                run.stats.solves as f64 / stages,
                column(&run, "speed_pu").last().unwrap()
            );
            errors.push(e);
        }
        assert!(errors[0][0] < 2e-3, "{method}: {:e}", errors[0][0]);
        assert!(errors[2][0] < 1e-4, "{method}: {:e}", errors[2][0]);
        assert!(errors[0][2] < 3e-4, "{method}: {:e}", errors[0][2]);
        for k in [0, 2] {
            assert!(
                errors[0][k] / errors[1][k] >= 3.5,
                "{method} {k}: {:?}",
                errors
            );
        }
    }
}

#[test]
fn behind_a_source_impedance_the_phasor_solution_iterates_to_the_slip() {
    // The slip of the steady state behind a source impedance, with a
    // constant load and one with the square of the speed (a fan), and on a
    // weak source at 0.9 of the largest torque it can bring: the phasor
    // solution repeats until the voltage behind x' settles (from the second
    // solution on with the response of the network). The number of
    // solutions is recorded. Near the largest torque of the weak source the
    // slip responds most to the error of the steady state of the stage
    // formula: there 1e-5 (measured 3.8e-6 with the trapezoidal rule).
    let strong = Complex64::new(0.005, 0.05);
    let weak = Complex64::new(0.05, 0.5);
    let largest = |z: Complex64| {
        (1..20000)
            .map(|k| torque(k as f64 * 5e-5, 1.0, z))
            .fold(0.0, f64::max)
    };
    let weak_load = 0.9 * largest(weak);
    let cases = [
        (strong, [0.78, 0.0, 0.0], 60, 2e-6),
        (strong, [0.0, 0.0, 0.78], 60, 2e-6),
        (weak, [weak_load, 0.0, 0.0], 400, 1e-5),
    ];
    for (z, load, most, bound) in cases {
        let exact = slip(load, 1.0, z);
        for method in ["trapezoidal", "2s-dirk"] {
            let coarse = steady_run(method, 1e-4, 1.0, load, 1.0, z);
            let fine = steady_run(method, 5e-5, 1.0, load, 1.0, z);
            let (d1, at0) = slip_drift(&coarse, exact);
            let (d2, _) = slip_drift(&fine, exact);
            let solutions = coarse
                .stats
                .initialization
                .as_ref()
                .unwrap()
                .phasor_solutions
                .unwrap();
            let v = column(&coarse, "terminal_voltage_pu");
            println!(
                "K2 z {z} load {load:?} {method}: slip {exact:.10}, terminal voltage {:.6}, t = 0 \
                 {at0:.1e}, 1 s {d1:.2e} (100 us) {d2:.2e} (50 us), ratio {:.2}, phasor solutions \
                 {solutions}",
                v[0],
                d1 / d2
            );
            assert!(at0 < 1e-9, "{z} {method}: {at0:e}");
            assert!(d1 < bound, "{z} {method}: {d1:e}");
            assert!(d1 / d2 >= 3.5, "{z} {method}: {d1:e} {d2:e}");
            assert!(solutions <= most, "{z}: {solutions}");
            assert!(!coarse.stats.warnings.iter().any(|w| w.code == "W220"));
        }
    }
}

#[test]
fn several_machines_on_a_weak_source_find_their_slips() {
    // Four machines of different loads on the weak source: the phasor
    // solution moves the four voltages behind x' together.
    let weak = Complex64::new(0.005, 0.05);
    let loads = [0.2, 0.4, 0.6, 0.78];
    let mut model = circuit(
        json!({"time_step_s": 1e-4, "end_time_s": 0.2, "initialization": "steady_state"}),
        motor(json!({"load_torque": {"constant_pu": loads[0]}})),
        1.0,
        weak,
        vec![],
    );
    for (k, load) in loads.iter().enumerate().skip(1) {
        let mut m = motor(json!({"load_torque": {"constant_pu": load}}));
        m["name"] = json!(format!("M{}", k + 1));
        model["components"].as_array_mut().unwrap().push(m);
    }
    let run = run_model(&model);
    let solutions = run
        .stats
        .initialization
        .as_ref()
        .unwrap()
        .phasor_solutions
        .unwrap();
    let v = column(&run, "terminal_voltage_pu")[0];
    // The machines see the same voltage; the first one's slip is that of
    // its load at that voltage.
    let exact = slip([loads[0], 0.0, 0.0], v, Complex64::ZERO);
    let s0 = column(&run, "slip")[0];
    println!("four machines on {weak}: voltage {v:.6}, slip {s0:.10} ({exact:.10}), phasor solutions {solutions}");
    assert!((s0 - exact).abs() < 1e-9, "{s0} {exact}");
    assert!(solutions < 500);
}

#[test]
fn a_negative_load_torque_makes_a_generator() {
    // A load that drives the machine above synchronous speed: the slip is
    // negative, on the stable part of the curve as a generator; and no load
    // gives slip 0 without losses on the rotor side.
    for load in [-0.5, -1.0] {
        let exact = slip([load, 0.0, 0.0], 1.0, Complex64::ZERO);
        let run = steady_run("2s-dirk", 1e-4, 1.0, [load, 0.0, 0.0], 1.0, Complex64::ZERO);
        let (d, at0) = slip_drift(&run, exact);
        let p = column(&run, "active_power_pu")[0];
        println!(
            "generator load {load}: slip {exact:.10}, t = 0 {at0:.1e}, 1 s {d:.2e}, power {p:.6}"
        );
        assert!(exact < 0.0);
        assert!(at0 < 1e-9 && d < 2e-6, "{at0:e} {d:e}");
        assert!(p < 0.0, "{p}");
    }
}

#[test]
fn a_load_beyond_the_breakdown_torque_has_no_steady_state() {
    // E331: no slip balances the torques, as a motor and as a generator, on
    // an infinite bus and behind weak sources (0.05 + j0.5 pu brings at most
    // 0.526 pu; behind 0.5 + j5 pu the voltage at the largest torque is
    // 0.13 pu). Behind a weak source the first step of the secant moves E
    // more than the probe at E = 0 did; the steady state must end at the
    // largest torque with E331, not alternate with slip 0 (E207).
    let weak = Complex64::new(0.05, 0.5);
    let weaker = Complex64::new(0.5, 5.0);
    for (load, z) in [
        (2.5, Complex64::ZERO),
        (-3.5, Complex64::ZERO),
        (0.6, weak),
        (0.78, weaker),
    ] {
        let model = circuit(
            json!({"time_step_s": 1e-4, "end_time_s": 0.1, "initialization": "steady_state"}),
            motor(json!({"load_torque": {"constant_pu": load}})),
            1.0,
            z,
            vec![],
        );
        let e = try_run(&model)
            .err()
            .expect("no steady state")
            .to_diagnostic();
        println!("{load}: {}", e.message);
        assert_eq!(e.code, "E331");
        if z == weak {
            // The largest torque the weak source lets the machine bring.
            assert!(e.message.contains("and 0.5264 pu"), "{}", e.message);
        }
    }
}

#[test]
fn the_locked_rotor_draws_the_current_of_slip_one() {
    // The rotor held (H = 1e6) at slip 1. From the steady state (a
    // signal of the load torque: the steady state starts at initial_slip)
    // the current at t = 0 is V / |Z(1)|; the run keeps it to the error of
    // the stage formula at 50 Hz, of second order. From rest, after the
    // slow mode of the rotor flux (-1.40 1/s) has decayed in 10 s, the run
    // reaches the same discrete steady state.
    let exact = 1.0 / impedance(1.0).norm();
    let held = torque(1.0, 1.0, Complex64::ZERO);
    let locked = |h: f64, end: f64, initialization: &str| {
        let model = circuit(
            json!({"time_step_s": h, "end_time_s": end, "initialization": initialization}),
            motor(json!({"inertia_h_s": 1e6, "initial_slip": 1.0, "load_torque_signal": "tl"})),
            1.0,
            Complex64::ZERO,
            vec![json!({"type": "constant", "name": "tl", "value": held})],
        );
        run_model(&model)
    };
    let mut errors = Vec::new();
    for h in [1e-4, 5e-5] {
        let run = locked(h, 0.2, "steady_state");
        let i = column(&run, "stator_current_pu");
        let e = i.iter().fold(0.0_f64, |m, x| m.max((x - exact).abs())) / exact;
        println!(
            "K3 steady {:.0} us: |Z(1)| current {exact:.9}, t = 0 {:.1e}, largest relative \
             error {e:.2e}, initial load {:.6} ({held:.6})",
            h * 1e6,
            (i[0] - exact).abs(),
            column(&run, "initial_load_torque_pu")[0]
        );
        assert!((i[0] - exact).abs() < 1e-9);
        assert!((column(&run, "initial_load_torque_pu")[0] - held).abs() < 1e-9);
        errors.push(e);
    }
    assert!(
        errors[0] < 1e-4 && errors[0] / errors[1] >= 3.5,
        "{errors:?}"
    );
    let h = 1e-3;
    let settled = column(&locked(h, 10.0, "steady_state"), "stator_current_pu");
    let from_rest = column(&locked(h, 10.0, "none"), "stator_current_pu");
    let (a, b) = (from_rest[from_rest.len() - 1], settled[settled.len() - 1]);
    println!("K3 from rest 1 ms 10 s: {a:.9}, from the steady state {b:.9}, |Z(1)| {exact:.9}");
    assert!((a - b).abs() < 1e-6 * exact, "{a} {b}");
}

#[test]
fn a_signal_of_the_load_starts_at_the_initial_slip() {
    // With load_torque_signal the steady state is at initial_slip, and
    // initial_load_torque_pu is the torque that holds it; a signal of that
    // value keeps the machine there.
    let s0 = 0.02;
    let held = torque(s0, 1.0, Complex64::ZERO);
    let model = circuit(
        json!({"time_step_s": 1e-4, "end_time_s": 1.0, "initialization": "steady_state"}),
        motor(json!({"initial_slip": s0, "load_torque_signal": "tl"})),
        1.0,
        Complex64::ZERO,
        vec![json!({"type": "constant", "name": "tl", "value": held})],
    );
    let run = run_model(&model);
    let (d, at0) = slip_drift(&run, s0);
    println!("signal: initial load {held:.9}, t = 0 {at0:.1e}, 1 s {d:.2e}");
    assert!(at0 < 1e-12 && d < 2e-6, "{at0:e} {d:e}");
    assert!((column(&run, "initial_load_torque_pu")[0] - held).abs() < 1e-9);
}

#[test]
fn behind_an_open_breaker_the_machine_starts_at_rest_with_w330() {
    // W330: no voltage in the steady state; the machine starts at
    // initial_slip without flux and accelerates when the breaker closes.
    let mut model = circuit(
        json!({"time_step_s": 1e-4, "end_time_s": 0.5, "initialization": "steady_state"}),
        motor(json!({"initial_slip": 1.0, "bus": "m", "neutral": {"type": "grounded"}})),
        1.0,
        Complex64::ZERO,
        vec![
            json!({"type": "three_phase_switch", "name": "CB", "buses": ["b1", "m"],
                    "initially_closed": false, "close_time_s": 0.05}),
        ],
    );
    model["outputs"][SIGNALS.len()] = json!({"type": "branch_current", "component": "M1"});
    let run = run_model(&model);
    let warnings: Vec<&str> = run.stats.warnings.iter().map(|w| w.code).collect();
    let w = column(&run, "speed_pu");
    println!(
        "open breaker: warnings {warnings:?}, speed at 0.5 s {:.4}",
        w[w.len() - 1]
    );
    assert!(warnings.contains(&"W330"), "{warnings:?}");
    assert_eq!(w[0], 0.0);
    assert_eq!(w[(0.04 / 1e-4) as usize], 0.0);
    assert!(w[w.len() - 1] > 0.1);
}

#[test]
fn behind_an_open_breaker_with_a_leakage_resistance_the_machine_starts_at_rest_with_w330() {
    // The ungrounded machine behind an open breaker that has an
    // off_resistance_ohm (what E143 advises): the leakage leaves a small
    // voltage at the terminals (some 1e-4 to 0.07 pu here), with which the
    // machine must neither look for a slip (E331 under load) nor start at
    // synchronous speed (no load), but start at rest (W330), at 0.4 kV and
    // at 3.3 kV, with and without load.
    for kv in [0.4, 3.3] {
        for leakage in [1e3, 1e6, 1e9] {
            for load in [Some(json!({"quadratic_pu": 0.5})), None] {
                let mut machine = motor(json!({"initial_slip": 1.0, "bus": "m",
                                               "rated_voltage_kv": kv}));
                if let Some(load) = &load {
                    machine["load_torque"] = load.clone();
                }
                let mut model = circuit(
                    json!({"time_step_s": 1e-4, "end_time_s": 0.3,
                           "initialization": "steady_state"}),
                    machine,
                    1.0,
                    Complex64::new(0.005, 0.05),
                    vec![json!({"type": "three_phase_switch", "name": "CB",
                                "buses": ["b1", "m"], "initially_closed": false,
                                "close_time_s": 0.05, "off_resistance_ohm": leakage})],
                );
                let z = Complex64::new(0.005, 0.05) * kv * kv / POWER_MVA;
                let omega0 = 2.0 * PI * FREQUENCY_HZ;
                model["components"][0]["line_voltage_rms_v"] = json!(kv * 1e3);
                model["components"][0]["impedance"] = json!({"type": "sequence",
                    "r1_ohm": z.re, "l1_h": z.im / omega0, "r0_ohm": z.re, "l0_h": z.im / omega0});
                let run = run_model(&model);
                let warnings: Vec<&str> = run.stats.warnings.iter().map(|w| w.code).collect();
                let w = column(&run, "speed_pu");
                println!(
                    "{kv} kV, off {leakage:e} ohm, load {}: warnings {warnings:?}, speed at 0.3 s \
                     {:.4}",
                    load.is_some(),
                    w[w.len() - 1]
                );
                assert!(warnings.contains(&"W330"), "{warnings:?}");
                assert!(w[0].abs() < 1e-12, "{}", w[0]);
                assert!(w[w.len() - 1] > 0.05);
            }
        }
    }
}

#[test]
fn a_load_that_turns_the_rotor_backwards_gives_w331() {
    // A constant load above the torque at standstill on a low voltage.
    let model = circuit(
        json!({"time_step_s": 1e-4, "end_time_s": 0.5, "initialization": "none"}),
        motor(json!({"initial_slip": 1.0, "load_torque": {"constant_pu": 0.5}})),
        0.3,
        Complex64::ZERO,
        vec![],
    );
    let run = run_model(&model);
    let warnings: Vec<&str> = run.stats.warnings.iter().map(|w| w.code).collect();
    assert!(warnings.contains(&"W331"), "{warnings:?}");
    assert!(*column(&run, "speed_pu").last().unwrap() < 0.0);
}

#[test]
fn the_small_backward_swing_of_a_start_gives_no_w331() {
    // Switched on at standstill under a constant load of a part of the
    // starting torque, the rotor first turns slightly backwards in the
    // pulsating torque of the first periods, then accelerates: no W331.
    let starting = torque(1.0, 1.0, Complex64::ZERO);
    for share in [0.05, 0.2, 0.5] {
        let model = circuit(
            json!({"time_step_s": 1e-4, "end_time_s": 0.3, "initialization": "none"}),
            motor(json!({"initial_slip": 1.0,
                         "load_torque": {"constant_pu": share * starting}})),
            1.0,
            Complex64::ZERO,
            vec![],
        );
        let run = run_model(&model);
        let warnings: Vec<&str> = run.stats.warnings.iter().map(|w| w.code).collect();
        let w = column(&run, "speed_pu");
        let least = w.iter().fold(f64::INFINITY, |m, x| m.min(*x));
        println!(
            "start under {share} of the starting torque: least speed {least:.2e}, end {:.3}",
            w[w.len() - 1]
        );
        assert!(!warnings.contains(&"W331"), "{warnings:?}");
        assert!(w[w.len() - 1] > 0.0);
    }
}

#[test]
fn the_fields_of_an_induction_machine_are_checked() {
    let model = |extra: Value| {
        circuit(
            json!({"time_step_s": 1e-4, "end_time_s": 0.1}),
            motor(extra),
            1.0,
            Complex64::ZERO,
            vec![json!({"type": "constant", "name": "tl", "value": 0.0})],
        )
    };
    assert!(codes(&model(json!({})), Severity::Error).is_empty());
    let mut old = model(json!({}));
    old["version"] = json!("0.19");
    assert_eq!(codes(&old, Severity::Error), ["E102"]);
    assert_eq!(
        codes(
            &model(json!({"load_torque": {"constant_pu": 0.1}, "load_torque_signal": "tl"})),
            Severity::Error
        ),
        ["E330"]
    );
    for (field, value) in [
        ("rr_pu", 0.0),
        ("xm_pu", -1.0),
        ("xls_pu", 0.0),
        ("rs_pu", -0.1),
        ("inertia_h_s", 0.0),
    ] {
        assert_eq!(
            codes(&model(json!({field: value})), Severity::Error),
            ["E130"],
            "{field}"
        );
    }
}

#[test]
fn the_signals_of_the_steady_state_hold_their_relations() {
    // At t = 0 on an infinite bus: the powers of the equivalent circuit,
    // the load torque, and the electrical torque equal to it.
    let load = [0.2, 0.0, 0.5];
    let run = steady_run("2s-dirk", 1e-4, 0.01, load, 1.0, Complex64::ZERO);
    let s = slip(load, 1.0, Complex64::ZERO);
    let s_power = 1.0 / impedance(s).conj();
    let w = 1.0 - s;
    let tl = load[0] + load[2] * w * w;
    let at0 = |n: &str| column(&run, n)[0];
    println!(
        "signals at t = 0: P {:.9} ({:.9}), Q {:.9} ({:.9}), Te {:.9}, T_load {:.9} ({tl:.9})",
        at0("active_power_pu"),
        s_power.re,
        at0("reactive_power_pu"),
        s_power.im,
        at0("electrical_torque_pu"),
        at0("load_torque_pu")
    );
    assert!((at0("active_power_pu") - s_power.re).abs() < 1e-9);
    assert!((at0("reactive_power_pu") - s_power.im).abs() < 1e-9);
    assert!((at0("electrical_torque_pu") - tl).abs() < 1e-9);
    assert!((at0("load_torque_pu") - tl).abs() < 1e-12);
    assert!((at0("initial_load_torque_pu") - tl).abs() < 1e-12);
    assert!((at0("stator_current_pu") - 1.0 / impedance(s).norm()).abs() < 1e-9);
    assert!((at0("terminal_voltage_pu") - 1.0).abs() < 1e-9);
}

// ---------------------------------------------------------------------------
// Divided circuits, the frequency scan, t = 0+.

/// The machine at the end of a line from a source, with a fault at `fault`
/// on its bus (none for a negative time).
fn on_a_line(method: &str, h: f64, end: f64, fault: f64) -> Value {
    let mut more = vec![json!({"type": "bergeron_line", "name": "LINE",
        "buses": ["src", "b1"], "length_km": 50.0,
        "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                   "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3,
                   "c0_f_per_km": 7e-9}})];
    if fault >= 0.0 {
        more.push(
            json!({"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"],
                         "ground": true, "fault_resistance_ohm": 0.01, "start_time_s": fault,
                         "clear_time_s": fault + 0.05}),
        );
    }
    let mut model = circuit(
        json!({"time_step_s": h, "end_time_s": end, "method": method,
               "initialization": "steady_state"}),
        motor(json!({"load_torque": {"quadratic_pu": 0.78}})),
        1.0,
        Complex64::ZERO,
        more,
    );
    // At 20 kV, so that the line (0.02 pu) leaves the machine its steady
    // state: at 0.4 kV it would be 44 pu, beyond its largest torque (E331).
    model["components"][0]["bus"] = json!("src");
    model["components"][0]["line_voltage_rms_v"] = json!(20e3);
    model["components"][1]["rated_voltage_kv"] = json!(20.0);
    model
}

#[test]
fn a_divided_circuit_gives_the_same_bits_on_one_thread_and_on_three() {
    for method in ["2s-dirk", "trapezoidal"] {
        let mut model = on_a_line(method, 5e-5, 0.3, 0.1);
        model["simulation"]["partitioning"] = json!("every_line");
        let run = |threads: usize| {
            let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            common::run_sim(sim, loaded.model.simulation.time_step_s)
        };
        let (one, three) = (run(1), run(3));
        assert!(one.stats.parts > 1);
        assert!(three.stats.threads > 1, "{}", three.stats.threads);
        assert_eq!(one.rows, three.rows, "{method}");
    }
}

#[test]
fn a_model_with_a_shaft_saturation_and_an_induction_machine_gives_the_same_bits_on_three_threads() {
    // The example of the shaft and the saturation, with an induction motor
    // of 5 MVA behind a line of 50 km from the infinite bus: the three
    // fields of format 0.20 in one model, divided at the line. (A motor of
    // 20 MVA or more there has no steady state at this load: E331.)
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/torsional_shaft.json"
    );
    let mut model: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("example")).expect("json");
    model["simulation"]["end_time_s"] = json!(0.3);
    model["simulation"]["partitioning"] = json!("every_line");
    let components = model["components"].as_array_mut().expect("components");
    components.push(json!({"type": "bergeron_line", "name": "LINE_M",
        "buses": ["inf", "mb"], "length_km": 50.0,
        "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
                   "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3,
                   "c0_f_per_km": 7e-9}}));
    components.push(
        json!({"type": "induction_machine", "name": "M1", "bus": "mb",
        "rated_power_mva": 5.0, "rated_voltage_kv": 25.0, "frequency_hz": 60.0,
        "rs_pu": RS, "xls_pu": XLS, "xm_pu": XM, "rr_pu": RR, "xlr_pu": XLR, "inertia_h_s": H,
        "load_torque": {"quadratic_pu": 0.78}}),
    );
    model["outputs"]
        .as_array_mut()
        .expect("outputs")
        .push(json!({"type": "branch_current", "component": "M1"}));
    for method in ["2s-dirk", "trapezoidal"] {
        model["simulation"]["method"] = json!(method);
        let run = |threads: usize| {
            let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
            // The example gives W183 for its controls, as without the motor.
            assert!(
                loaded.warnings.iter().all(|w| w.code == "W183"),
                "{:?}",
                loaded.warnings
            );
            let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
            sim.use_threads(threads);
            common::run_sim(sim, loaded.model.simulation.time_step_s)
        };
        let (one, three) = (run(1), run(3));
        assert!(one.stats.parts > 1);
        assert!(three.stats.threads > 1, "{}", three.stats.threads);
        assert_eq!(one.rows, three.rows, "{method}");
        let i = column(&one, "I(M1.a)");
        assert!(i.iter().all(|v| v.is_finite()) && i.iter().any(|v| v.abs() > 50.0));
    }
}

#[test]
fn a_fault_at_the_start_keeps_the_initial_signals_and_runs() {
    // The stages of negligible length at t = 0+ keep the signals of the
    // initial state; the run through a fault from t = 0 completes.
    let (a, b) = (
        run_model(&on_a_line("2s-dirk", 1e-4, 0.3, 0.0)),
        run_model(&on_a_line("2s-dirk", 1e-4, 0.3, -1.0)),
    );
    for name in SIGNALS {
        assert_eq!(column(&a, name)[0], column(&b, name)[0], "{name}");
    }
    let i = column(&a, "stator_current_pu");
    assert!(i.iter().fold(0.0_f64, |m, x| m.max(*x)) > 2.0 * i[0]);
}

#[test]
fn a_frequency_scan_sees_rs_and_x_transient() {
    // The scan takes the machine as rs + j x' (no source), as the
    // synchronous machine takes ra + j x'': what it sees does not depend
    // on the slip of the steady state.
    let scan = |load: f64| {
        let mut m = on_a_line("2s-dirk", 1e-4, 0.1, -1.0);
        m["components"][1]["load_torque"] = json!({"constant_pu": load});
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
    let (a, b) = (scan(0.0), scan(0.78));
    println!("scan: {a:?}");
    assert_eq!(a.len(), 3);
    assert!(a.iter().all(|(_, v)| v
        .iter()
        .all(|x| x.is_some_and(|x| x.is_finite() && x != 0.0))));
    assert_eq!(format!("{a:?}"), format!("{b:?}"));
}

#[test]
fn w331_gives_no_time_of_a_discarded_part() {
    // A light motor at standstill under a load of 0.8 pu, turned backwards. A
    // resistance on phase a opens at 0.974 ms and a diode takes over; S2
    // closes at 1.024 ms. The part from there commits its first half (1.262
    // ms) under the trapezoidal rule, with the speed below -0.01 pu, and is
    // discarded for the end of the diode's current (#316). The reference has a
    // switch in place of the diode, closed and opened at the instants of the
    // diode: nothing is discarded there.
    let run = |valve: Value| {
        let out = run_model(&circuit(
            json!({"time_step_s": 5e-4, "end_time_s": 2e-3, "method": "trapezoidal",
                   "switching": "interpolated", "initialization": "none"}),
            motor(
                json!({"initial_slip": 1.0, "inertia_h_s": 0.05, "load_torque": {"constant_pu": 0.8}}),
            ),
            0.3,
            Complex64::new(0.02, 0.4),
            vec![
                json!({"type": "switch", "name": "SA", "nodes": ["b1.a", "s1"], "initially_closed": true,
                       "open_time_s": 9.7396e-4, "open_at_current_zero": false}),
                json!({"type": "resistor", "name": "RA", "nodes": ["s1", "gnd"], "resistance_ohm": 0.016}),
                json!({"type": "switch", "name": "SB", "nodes": ["b1.a", "s2"], "close_time_s": 1.02388e-3}),
                json!({"type": "resistor", "name": "RB", "nodes": ["s2", "gnd"], "resistance_ohm": 32.0}),
                json!({"type": "voltage_source", "name": "EC", "nodes": ["c1", "gnd"], "waveform": {"type": "dc", "value": 96.2}}),
                json!({"type": "resistor", "name": "RC", "nodes": ["c1", "c2"], "resistance_ohm": 0.064}),
                valve,
            ],
        ));
        let w: Vec<String> = out
            .stats
            .warnings
            .iter()
            .filter(|w| w.code == "W331")
            .map(|w| w.message.clone())
            .collect();
        assert_eq!(w.len(), 1, "{:?}", out.stats.warnings);
        (w[0].clone(), out)
    };
    let (of_diode, out) = run(
        json!({"type": "diode", "name": "D1", "nodes": ["b1.a", "c2"],
                                     "on_resistance_ohm": 3e-4, "off_resistance_ohm": 3e4}),
    );
    let at = |action: &str| {
        let t: Vec<f64> = out
            .stats
            .events
            .iter()
            .filter(|e| e.component == "D1" && e.action == action)
            .map(|e| e.time_s)
            .collect();
        assert_eq!(t.len(), 1, "{:?}", out.stats.events);
        t[0]
    };
    let (of_switch, reference) = run(
        json!({"type": "switch", "name": "D1", "nodes": ["b1.a", "c2"],
        "on_resistance_ohm": 3e-4, "off_resistance_ohm": 3e4, "open_at_current_zero": false,
        "close_time_s": at("close"), "open_time_s": at("open")}),
    );
    let (a, b) = (column(&out, "speed_pu"), column(&reference, "speed_pu"));
    assert!(
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-12),
        "{a:?} {b:?}"
    );
    // The instant of the switch went through JSON: a unit in the last place.
    let parts = |w: &str| {
        let (before, rest) = w.split_once("t = ").unwrap();
        let (t, after) = rest.split_once(' ').unwrap();
        (format!("{before}{after}"), t.parse::<f64>().unwrap())
    };
    let ((a, ta), (b, tb)) = (parts(&of_diode), parts(&of_switch));
    assert_eq!(a, b);
    assert!((ta - tb).abs() < 1e-18, "{ta} {tb}");
}
