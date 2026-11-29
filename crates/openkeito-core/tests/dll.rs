//! Control DLLs with the IEEE/Cigre DLL interface (the block `dll`), with
//! the test DLL of `openkeito-test-dll` (a PLL and a current control in dq).
//!
//! The closed loop: a three-phase controlled voltage source behind its
//! filter (0.15 pu) feeds a 6.6 kV grid of short-circuit ratio 3 (X/R 10);
//! the DLL measures the voltages of the point of connection and the
//! currents, and gives the voltages of the source. 50 us, 2 s, a step of the
//! d current reference from 0.5 to 1 pu at 0.5 s and a three-phase fault
//! (3 ohm) from 1.0 to 1.15 s.
//!
//! - With the sample time of the DLL equal to the time step, the run equals
//!   the run of the same control built from the blocks pll, abc_to_dq0, sum,
//!   gain, pi_dq and dq0_to_abc (phase currents within 1e-9 of the rated
//!   peak current).
//! - With 4 time steps, the DLL is called 1 + steps / 4 times and the run
//!   equals the same control (the Rust code of the DLL) called by the
//!   controller hook every 4 steps, which holds its outputs as
//!   `control_period_s` of the Python package does.
//! - A DLL that cannot be loaded, lacks a function, has another version,
//!   other ports, parameters or a sample time that does not fit is a
//!   diagnostic of the validation (E323–E327); an error that the DLL returns
//!   stops the run (E328).
#![cfg(all(feature = "dll", windows, target_arch = "x86_64"))]

mod common;

use std::f64::consts::PI;
use std::path::{Path, PathBuf};

use common::Run;
use openkeito_core::{SimError, Simulator};
use openkeito_test_dll::control::{self, Gains, Inputs, DOUBLE_STATES, INT_STATES};
use openkeito_test_dll::{build, Variant};
use serde_json::{json, Value};

const H: f64 = 5e-5;
const END: f64 = 2.0;
const F0: f64 = 50.0;
const V_LL: f64 = 6600.0;
const S: f64 = 2e6;

/// The folder of the DLLs and models of this test.
fn folder() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("core-dll")
}

fn dll(name: &str, v: Variant) -> PathBuf {
    build(&folder(), name, v)
}

/// Rated peak phase voltage and current.
fn vpk() -> f64 {
    V_LL * (2.0f64 / 3.0).sqrt()
}
fn ipk() -> f64 {
    S / (1.5 * vpk())
}

fn gains() -> Gains {
    let zb = V_LL * V_LL / S;
    let lf = 0.15 * zb / (2.0 * PI * F0);
    let alpha = 2.0 * PI * 150.0;
    Gains {
        vpk: vpk(),
        f0: F0,
        kp_pll: 2.0 * 0.7 * 2.0 * PI * 20.0,
        ki_pll: (2.0 * PI * 20.0) * (2.0 * PI * 20.0),
        kp: alpha * lf,
        ki: 2000.0,
        lf,
    }
}

/// The gains of the dll block of a model, as the model is read.
fn gains_of(m: &Value) -> Gains {
    let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
    let p = loaded
        .model
        .controls
        .iter()
        .find_map(|c| match c {
            openkeito_model::Control::Dll(d) => Some(d.parameters.clone()),
            _ => None,
        })
        .expect("a dll block");
    Gains {
        vpk: p["Vpk"],
        f0: p["F0"],
        kp_pll: p["KpPll"],
        ki_pll: p["KiPll"],
        kp: p["Kp"],
        ki: p["Ki"],
        lf: p["Lf"],
    }
}

fn parameters(g: &Gains) -> Value {
    json!({"Vpk": g.vpk, "F0": g.f0, "KpPll": g.kp_pll, "KiPll": g.ki_pll,
           "Kp": g.kp, "Ki": g.ki, "Lf": g.lf})
}

/// The circuit and the signals the control reads; `control` are the blocks
/// that give `e.a`, `e.b` and `e.c`.
fn model(control: Vec<Value>, h: f64) -> Value {
    let g = gains();
    let zb = V_LL * V_LL / S;
    let rf = 0.005 * zb;
    // Short-circuit ratio 3, X/R 10.
    let z = V_LL * V_LL / (3.0 * S);
    let r = z / 101f64.sqrt();
    let l = 10.0 * r / (2.0 * PI * F0);
    let mut controls = vec![
        json!({"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "pcc"}}),
        json!({"type": "three_phase_measurement", "name": "i_in", "quantity": {"type": "branch_current", "component": "VSC"}}),
        // The currents into the grid (those of a source flow into it).
        json!({"type": "gain", "name": "ia", "input": "i_in.a", "gain": -1.0}),
        json!({"type": "gain", "name": "ib", "input": "i_in.b", "gain": -1.0}),
        json!({"type": "gain", "name": "ic", "input": "i_in.c", "gain": -1.0}),
        json!({"type": "step", "name": "id_ref", "time_s": 0.5, "before": 0.5 * ipk(), "after": ipk()}),
        json!({"type": "constant", "name": "iq_ref", "value": 0.0}),
        json!({"type": "constant", "name": "enable", "value": 1.0}),
    ];
    controls.extend(control);
    json!({
        "format": "openkeito-model", "version": "0.11", "name": "dll closed loop",
        "simulation": {"time_step_s": h, "end_time_s": END},
        "components": [
            {"type": "three_phase_source", "name": "G", "bus": "pcc", "line_voltage_rms_v": V_LL,
             "frequency_hz": F0,
             "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": l, "r0_ohm": r, "l0_h": l}},
            {"type": "three_phase_controlled_source", "name": "VSC", "bus": "pcc",
             "signals": ["e.a", "e.b", "e.c"],
             "impedance": {"type": "sequence", "r1_ohm": rf, "l1_h": g.lf, "r0_ohm": rf, "l0_h": g.lf}},
            {"type": "fault", "name": "F", "bus": "pcc", "phases": ["a", "b", "c"],
             "fault_resistance_ohm": 3.0, "start_time_s": 1.0, "clear_time_s": 1.15}
        ],
        "controls": controls,
        "outputs": [
            {"type": "branch_current", "component": "VSC"},
            {"type": "bus_voltage", "bus": "pcc"},
            {"type": "signal", "signal": "e.a"}
        ]
    })
}

/// The dll block, with the names of its outputs `ea`, `eb`, `ec`, `theta`,
/// `calls`, and the blocks that pass them on as `e.a`, ...
fn dll_controls(path: &str, extra: Value) -> Vec<Value> {
    let mut p = parameters(&gains());
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    vec![
        json!({"type": "dll", "name": "ctl", "path": path,
               "inputs": ["v.a", "v.b", "v.c", "enable", "ia", "ib", "ic", "id_ref", "iq_ref"],
               "outputs": ["ea", "eb", "ec", "theta", "calls"], "parameters": p}),
        json!({"type": "gain", "name": "e.a", "input": "ctl.ea", "gain": 1.0}),
        json!({"type": "gain", "name": "e.b", "input": "ctl.eb", "gain": 1.0}),
        json!({"type": "gain", "name": "e.c", "input": "ctl.ec", "gain": 1.0}),
    ]
}

/// The same control from the blocks of OpenKeito.
fn block_controls() -> Vec<Value> {
    let g = gains();
    let wl = 2.0 * PI * g.f0 * g.lf;
    vec![
        json!({"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": g.f0,
               "rated_amplitude": g.vpk, "proportional_gain": g.kp_pll, "integral_gain_per_s": g.ki_pll}),
        json!({"type": "abc_to_dq0", "name": "idq", "inputs": ["ia", "ib", "ic"], "angle": "pll.theta"}),
        json!({"type": "sum", "name": "err_d", "inputs": ["id_ref", "idq.d"], "signs": [1.0, -1.0]}),
        json!({"type": "sum", "name": "err_q", "inputs": ["iq_ref", "idq.q"], "signs": [1.0, -1.0]}),
        json!({"type": "gain", "name": "wl_iq", "input": "idq.q", "gain": wl}),
        json!({"type": "gain", "name": "wl_id", "input": "idq.d", "gain": wl}),
        json!({"type": "sum", "name": "ff_d", "inputs": ["pll.d", "wl_iq"], "signs": [1.0, -1.0]}),
        json!({"type": "sum", "name": "ff_q", "inputs": ["pll.q", "wl_id"], "signs": [1.0, 1.0]}),
        json!({"type": "pi_dq", "name": "u", "inputs": ["err_d", "err_q"], "feedforward": ["ff_d", "ff_q"],
               "proportional_gain": g.kp, "integral_gain_per_s": g.ki}),
        json!({"type": "dq0_to_abc", "name": "e", "d": "u.d", "q": "u.q", "angle": "pll.theta"}),
    ]
}

/// The constants that the controller hook overrides.
fn hook_controls() -> Vec<Value> {
    vec![
        json!({"type": "constant", "name": "e.a", "value": 0.0}),
        json!({"type": "constant", "name": "e.b", "value": 0.0}),
        json!({"type": "constant", "name": "e.c", "value": 0.0}),
    ]
}

fn simulator(model: &Value) -> Result<Simulator, Vec<openkeito_model::Diagnostic>> {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("model is valid: {e:#?}"));
    Simulator::from_model_in(&loaded.model, &folder())
}

fn run(model: &Value) -> Run {
    let sim = simulator(model).unwrap_or_else(|d| panic!("builds: {d:#?}"));
    common::run_sim(sim, model["simulation"]["time_step_s"].as_f64().unwrap())
}

/// The largest difference of the phase currents of two runs.
fn largest_difference(a: &Run, b: &Run) -> f64 {
    assert_eq!(a.t.len(), b.t.len());
    let mut worst = 0.0f64;
    for ph in ["a", "b", "c"] {
        let (ka, kb) = (
            a.col(&format!("I(VSC.{ph})")),
            b.col(&format!("I(VSC.{ph})")),
        );
        for (ra, rb) in a.rows.iter().zip(&b.rows) {
            worst = worst.max((ra[ka] - rb[kb]).abs());
        }
    }
    worst
}

/// The current reaches its reference and the run is a closed loop that
/// goes through the step and the fault.
fn check_response(r: &Run) {
    let k = r.col("I(VSC.a)");
    let peak_between = |t0: f64, t1: f64| {
        r.t.iter()
            .zip(&r.rows)
            .filter(|(t, _)| **t >= t0 && **t < t1)
            .map(|(_, row)| row[k].abs())
            .fold(0.0, f64::max)
    };
    // Into the grid: I(VSC) is minus the current that the control sets.
    let before = peak_between(0.4, 0.5);
    let after = peak_between(0.9, 1.0);
    let end = peak_between(1.9, 2.0);
    assert!((before / (0.5 * ipk()) - 1.0).abs() < 0.02, "{before}");
    assert!((after / ipk() - 1.0).abs() < 0.02, "{after}");
    assert!((end / ipk() - 1.0).abs() < 0.02, "{end}");
}

#[test]
fn the_dll_gives_what_the_same_control_of_blocks_gives() {
    let path = dll("pll_cc", Variant::default());
    assert!(path.is_file());
    let with_dll = run(&model(dll_controls("pll_cc.dll", json!({})), H));
    let with_blocks = run(&model(block_controls(), H));
    let diff = largest_difference(&with_dll, &with_blocks);
    println!(
        "DLL vs blocks: largest difference {diff:e} A, {:e} of the rated peak",
        diff / ipk()
    );
    assert!(diff <= 1e-9 * ipk(), "{diff}");
    check_response(&with_dll);
    // Called at every grid point, and the report says so.
    let steps = (END / H).round() as u64;
    let r = &with_dll.stats.dlls[0];
    assert_eq!((r.calls, r.every_steps), (steps + 1, 1));
    assert_eq!(r.model_name, "OpenKeito test control");
    assert_eq!(r.interface_version, "1.1.0.0");
    assert_eq!((r.messages, r.terminate_error.as_deref()), (0, None));
}

#[test]
fn a_sample_time_of_four_steps_is_called_and_held_as_the_hook_with_four_steps() {
    dll(
        "pll_cc_4",
        Variant {
            sample_time_s: "2e-4",
            ..Variant::default()
        },
    );
    let mut m = model(dll_controls("pll_cc_4.dll", json!({})), H);
    m["outputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "signal", "signal": "ctl.calls"}));
    let with_dll = run(&m);
    let steps = (END / H).round() as u64;
    let r = &with_dll.stats.dlls[0];
    assert_eq!(r.every_steps, 4);
    assert_eq!(r.calls, 1 + steps / 4);
    // The count of the DLL itself, held between calls.
    let k = with_dll.col("S(ctl.calls)");
    assert_eq!(with_dll.rows.last().unwrap()[k], (1 + steps / 4) as f64);
    assert_eq!(with_dll.rows[3][k], 1.0);
    assert_eq!(with_dll.rows[4][k], 2.0);

    // The same Rust code, called by the controller hook every 4 steps.
    let hooked = model(hook_controls(), H);
    let sim = simulator(&hooked).unwrap();
    let names = sim.signal_names().to_vec();
    let at = |n: &str| names.iter().position(|s| s == n).unwrap();
    let (v, i) = (
        [at("v.a"), at("v.b"), at("v.c")],
        [at("ia"), at("ib"), at("ic")],
    );
    let (id_ref, iq_ref) = (at("id_ref"), at("iq_ref"));
    let e = [at("e.a"), at("e.b"), at("e.c")];
    let columns: Vec<String> = sim.columns().iter().map(|c| c.name.clone()).collect();
    // The gains as the DLL gets them: read from the model (the reading of
    // a number can differ from the literal in the last bit).
    let g = gains_of(&m);
    let mut d = vec![0.0; DOUBLE_STATES];
    let mut n = vec![0; INT_STATES];
    let mut calls = 0u64;
    let (mut t, mut rows) = (Vec::new(), Vec::new());
    let stats = sim
        .run_with_controller(
            |time, row| {
                t.push(time);
                rows.push(row.to_vec());
                Ok(())
            },
            4,
            |time, _columns, signals, updates| {
                calls += 1;
                let x = Inputs {
                    v: v.map(|k| signals[k]),
                    i: i.map(|k| signals[k]),
                    i_ref: [signals[id_ref], signals[iq_ref]],
                    enable: true,
                };
                let y = control::step(&g, 2e-4, time, &x, &mut d, &mut n);
                for (k, value) in e.iter().zip(y.e) {
                    updates.push((*k, value));
                }
                Ok(())
            },
        )
        .unwrap();
    let with_hook = Run {
        t,
        rows,
        columns,
        stats,
        h: H,
    };
    assert_eq!(calls, 1 + steps / 4);
    let diff = largest_difference(&with_dll, &with_hook);
    println!("DLL every 4 steps vs hook: largest difference {diff:e} A");
    assert!(diff <= 1e-9 * ipk(), "{diff}");
    check_response(&with_dll);
}

#[test]
fn an_input_of_another_type_between_arrays_is_laid_out_with_its_padding() {
    // Enable = 0: the outputs are the measured voltages, which needs every
    // input at its place (Enable is a uint8_T between two double arrays).
    dll("pll_cc", Variant::default());
    let mut controls = dll_controls("pll_cc.dll", json!({}));
    controls[0]["inputs"][3] = "off".into();
    controls.push(json!({"type": "constant", "name": "off", "value": 0.0}));
    let mut m = model(controls, H);
    m["simulation"]["end_time_s"] = 0.01.into();
    m["outputs"] = json!([
        {"type": "signal", "signal": "ctl.ea"}, {"type": "signal", "signal": "v.a"},
        {"type": "signal", "signal": "ctl.ec"}, {"type": "signal", "signal": "v.c"}
    ]);
    let r = run(&m);
    for row in &r.rows {
        assert_eq!(row[0], row[1]);
        assert_eq!(row[2], row[3]);
    }
    assert!(r.rows.iter().any(|row| row[0].abs() > 1000.0));
}

fn codes(d: &[openkeito_model::Diagnostic]) -> Vec<&str> {
    d.iter().map(|d| d.code).collect()
}

/// The diagnostics of the validation of a model with the DLL `path`, as
/// `openkeito validate` gives them.
fn check(path: &str, extra: Value, h: f64) -> Vec<openkeito_model::Diagnostic> {
    let m = model(dll_controls(path, extra), h);
    let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
    let d = openkeito_core::dll::check(&loaded.model, &folder());
    // A run says the same before anything runs.
    let built = Simulator::from_model_in(&loaded.model, &folder());
    assert_eq!(
        built
            .err()
            .map(|e| codes(&e).iter().map(|c| c.to_string()).collect::<Vec<_>>()),
        (!d.is_empty()).then(|| codes(&d).iter().map(|c| c.to_string()).collect())
    );
    d
}

#[test]
fn a_dll_that_cannot_be_used_is_a_diagnostic_of_the_validation() {
    dll("pll_cc", Variant::default());
    assert!(check("pll_cc.dll", json!({}), H).is_empty());
    // No file, a file that is not a DLL, a DLL without Model_Outputs.
    let d = check("missing.dll", json!({}), H);
    assert_eq!(codes(&d), ["E323"]);
    assert!(d[0].message.contains("does not exist"), "{}", d[0].message);
    std::fs::create_dir_all(folder()).unwrap();
    std::fs::write(folder().join("not_a_dll.dll"), "not a DLL").unwrap();
    let d = check("not_a_dll.dll", json!({}), H);
    assert_eq!(codes(&d), ["E323"]);
    assert!(d[0].message.contains("error 193"), "{}", d[0].message);
    dll(
        "no_outputs",
        Variant {
            without_outputs: true,
            ..Variant::default()
        },
    );
    let d = check("no_outputs.dll", json!({}), H);
    assert_eq!(codes(&d), ["E323"]);
    assert!(d[0].message.contains("Model_Outputs"), "{}", d[0].message);
    // Another version of the interface.
    dll(
        "version2",
        Variant {
            interface_major: 2,
            ..Variant::default()
        },
    );
    let d = check("version2.dll", json!({}), H);
    assert_eq!(codes(&d), ["E324"]);
    assert!(d[0].message.contains("2.1.0.0"), "{}", d[0].message);
    // A parameter of a type that the interface does not define, before a
    // string: refused whether the block gives it or not, before the
    // structure of the parameters is laid out.
    dll(
        "unknown_type",
        Variant {
            unknown_parameter_type: true,
            ..Variant::default()
        },
    );
    for extra in [json!({}), json!({"FailMode": 1})] {
        let d = check("unknown_type.dll", extra, H);
        assert_eq!(codes(&d), ["E326"]);
        assert_eq!(d[0].path, "controls[8].path");
        let m = &d[0].message;
        assert!(
            m.contains("\"FailMode\"") && m.contains("unknown data type 11"),
            "{m}"
        );
    }
    // Parameters: an unknown name, a value beyond the maximum, a fraction
    // for an int32_T, a string.
    let d = check(
        "pll_cc.dll",
        json!({"kp": 1.0, "F0": 2000.0, "FailMode": 0.5, "Label": 1.0}),
        H,
    );
    assert_eq!(codes(&d), ["E326", "E326", "E326", "E326"]);
    // A sample time of 5e-5 s against a time step of 2e-5 s.
    let d = check("pll_cc.dll", json!({}), 2e-5);
    assert_eq!(codes(&d), ["E327"]);
    assert!(d[0].message.contains("2.5"), "{}", d[0].message);
}

#[test]
fn ports_that_the_block_does_not_fill_are_a_diagnostic() {
    dll("pll_cc", Variant::default());
    let mut controls = dll_controls("pll_cc.dll", json!({}));
    controls[0]["inputs"].as_array_mut().unwrap().pop();
    controls[0]["outputs"]
        .as_array_mut()
        .unwrap()
        .push("extra".into());
    let m = model(controls, H);
    let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
    let d = openkeito_core::dll::check(&loaded.model, &folder());
    assert_eq!(codes(&d), ["E325", "E325"]);
    assert!(
        d[0].message
            .contains("Vabc[3], Enable, Iabc[3], Iref_dq[2]"),
        "{}",
        d[0].message
    );
    assert!(d[0].message.contains("8 signals") && d[0].message.contains("carry 9"));
    assert!(
        d[1].message.contains("Eabc[3], Theta, Calls"),
        "{}",
        d[1].message
    );
}

/// Runs a model of `dll_controls` and returns its rows or its error.
fn try_run(extra: Value) -> (Run, Option<SimError>) {
    dll("pll_cc", Variant::default());
    let m = model(dll_controls("pll_cc.dll", extra), H);
    let sim = simulator(&m).unwrap();
    let columns = sim.columns().iter().map(|c| c.name.clone()).collect();
    let (mut t, mut rows) = (Vec::new(), Vec::new());
    let (stats, result) = sim.run_with_stats(|time, row| {
        t.push(time);
        rows.push(row.to_vec());
        Ok(())
    });
    (
        Run {
            t,
            rows,
            columns,
            stats,
            h: H,
        },
        result.err(),
    )
}

#[test]
fn an_error_of_the_dll_stops_the_run_with_its_message() {
    // From Model_Outputs at t = 0.3 s: the rows before it are kept.
    let (r, e) = try_run(json!({"FailAt": 0.3}));
    let d = e.expect("stops").to_diagnostic();
    assert_eq!((d.code, d.path.as_str()), ("E328", "ctl"));
    assert!(
        d.message.contains("Model_Outputs at t = ")
            && d.message
                .contains(": FailAt: the control fails at this time"),
        "{}",
        d.message
    );
    let last = *r.t.last().unwrap();
    assert!(last > 0.3 - 2.5 * H && last < 0.3, "{last}");
    // The DLL was ended and counted: one call for every row, and the one
    // that failed.
    assert_eq!(r.stats.dlls[0].calls, r.t.len() as u64 + 1);
    // From Model_CheckParameters and Model_Initialize: before the first row.
    for (mode, function) in [(1, "Model_CheckParameters"), (2, "Model_Initialize")] {
        let (r, e) = try_run(json!({"FailMode": mode}));
        let d = e.expect("stops").to_diagnostic();
        assert_eq!(d.code, "E328");
        assert!(d.message.contains(function), "{}", d.message);
        assert!(
            d.message.contains(&format!("FailMode {mode}")),
            "{}",
            d.message
        );
        assert!(r.t.is_empty());
        assert_eq!(r.stats.dlls[0].calls, 0);
    }
}

#[test]
fn a_message_of_the_dll_is_a_warning() {
    let (r, e) = try_run(json!({"FailMode": 3}));
    assert!(e.is_none());
    let w: Vec<_> = r
        .stats
        .warnings
        .iter()
        .filter(|w| w.code == "W320")
        .collect();
    assert_eq!(w.len(), 1);
    assert!(w[0].message.contains("1 times") && w[0].message.contains("FailMode 3"));
}
