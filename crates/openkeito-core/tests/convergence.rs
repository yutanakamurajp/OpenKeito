//! Orders of convergence (#11): representative cases of the families of
//! components run at h, h/2 and h/4 (h/8 where the orders scatter), their
//! errors against a closed form, the steady state of the phasors or a run
//! at a much smaller step, and the orders that the halvings show
//! (`common::convergence`).
//!
//! Both methods (2S-DIRK and the trapezoidal rule) are of second order where
//! the solution is smooth: halving the step divides the error by 4. An
//! action at its instant within the step, a breakpoint of a piecewise-linear
//! characteristic, the steady state of a line read between its samples keep
//! that order. Two cases lose it on purpose and expect order 1: an action
//! moved to the next grid point (`switching` "grid"), and a control loop
//! closed through the circuit, whose source acts one step late.
//!
//! The range allowed around each order is given with the case: the
//! departure of the observed order from p is about D h / (2 ln 2), with D
//! of the size of the fastest rate of the case (see `common::convergence`),
//! plus what the reference adds. The measured orders are in the comments.

mod common;

use std::path::Path;

use common::convergence::{
    assert_order, difference_at_coarse_points, error_against, halvings, peak, Order,
};
use common::{run_model, with_switching, Run, CCM};
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn example(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `model` with the step `h`, the method `method` and the end `end`, every
/// step recorded.
fn at_step(model: &Value, method: &str, h: f64, end: f64) -> Value {
    let mut m = model.clone();
    let s = &mut m["simulation"];
    s["time_step_s"] = h.into();
    s["end_time_s"] = end.into();
    s["method"] = method.into();
    if let Some(o) = s.as_object_mut() {
        o.remove("output_interval_steps");
    }
    m
}

/// The steps h0, h0/2, h0/4 and the errors of `model` at them in the
/// column `column` from `from` on, against a run at h0 / `refine`; and the
/// peak of the column.
fn self_convergence(
    model: &Value,
    method: &str,
    (h0, refine): (f64, f64),
    end: f64,
    column: &str,
    from: f64,
) -> (Vec<f64>, Vec<f64>, f64) {
    let steps = halvings(h0, 3);
    let reference = run_model(&at_step(model, method, h0 / refine, end));
    let col = reference.col(column);
    let errors = steps
        .iter()
        .map(|&h| {
            let run = run_model(&at_step(model, method, h, end));
            difference_at_coarse_points(&run, &reference, col, h0, from)
        })
        .collect();
    (steps, errors, peak(&reference, col))
}

/// The rounding floor of a quantity of size `scale`.
fn floor(scale: f64) -> f64 {
    1e-13 * scale
}

// ---------------------------------------------------------------- linear RLC

#[test]
fn a_series_rlc_circuit_converges_with_the_second_order() {
    // 1 V onto 10 ohm, 10 mH and 1 uF: v_C = 1 - e^{-a t}(cos wd t + a/wd
    // sin wd t), a = 500 1/s, wd = 9987 rad/s. From h = 4 us, wd h = 0.04:
    // within 0.05 of 2 (measured 2.000 and 2.000 with both methods).
    let (r, l, c): (f64, f64, f64) = (10.0, 0.01, 1e-6);
    let a = r / (2.0 * l);
    let wd = (1.0 / (l * c) - a * a).sqrt();
    let exact = |t: f64| 1.0 - (-a * t).exp() * ((wd * t).cos() + a / wd * (wd * t).sin());
    let model = |method: &str, h: f64| {
        json!({
            "format": "openkeito-model", "version": "0.21",
            "simulation": {"time_step_s": h, "end_time_s": 2e-3, "method": method},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": r},
                {"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": l},
                {"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": c},
            ],
            "outputs": [{"type": "node_voltage", "node": "n3"}],
        })
    };
    let h0 = 4e-6;
    for method in METHODS {
        let steps = halvings(h0, 3);
        let errors: Vec<f64> = steps
            .iter()
            .map(|&h| error_against(&run_model(&model(method, h)), 0, h0, 0.0, exact))
            .collect();
        let what = format!("RLC, {method}");
        assert_order(&what, &steps, &errors, Order::within(2.0, 0.05), floor(2.0));
    }
}

// --------------------------------------------------------- controlled source

#[test]
fn a_vcvs_between_two_rc_stages_converges_with_the_second_order() {
    // 1 V onto R1 C1 (tau1 = 1 ms); a vcvs of gain 2 copies V(n1) onto R2
    // C2 (tau2 = 0.5 ms): v3 = 2 [1 - (tau1 e^{-t/tau1} - tau2
    // e^{-t/tau2}) / (tau1 - tau2)]. From h = 20 us, h / tau2 = 0.04:
    // within 0.05 of 2 (measured 2.001 to 2.004).
    let (tau1, tau2) = (1e-3, 0.5e-3);
    let exact = |t: f64| {
        2.0 * (1.0 - (tau1 * (-t / tau1).exp() - tau2 * (-t / tau2).exp()) / (tau1 - tau2))
    };
    let model = |method: &str, h: f64| {
        json!({
            "format": "openkeito-model", "version": "0.21",
            "simulation": {"time_step_s": h, "end_time_s": 5e-3, "method": method},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["n0", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "resistor", "name": "R1", "nodes": ["n0", "n1"], "resistance_ohm": 1000.0},
                {"type": "capacitor", "name": "C1", "nodes": ["n1", "gnd"], "capacitance_f": tau1 / 1000.0},
                {"type": "vcvs", "name": "A1", "control": ["n1", "gnd"], "output": ["n2", "gnd"], "gain_v_per_v": 2.0},
                {"type": "resistor", "name": "R2", "nodes": ["n2", "n3"], "resistance_ohm": 1000.0},
                {"type": "capacitor", "name": "C2", "nodes": ["n3", "gnd"], "capacitance_f": tau2 / 1000.0},
            ],
            "outputs": [{"type": "node_voltage", "node": "n3"}],
        })
    };
    let h0 = 20e-6;
    for method in METHODS {
        let steps = halvings(h0, 3);
        let errors: Vec<f64> = steps
            .iter()
            .map(|&h| error_against(&run_model(&model(method, h)), 0, h0, 0.0, exact))
            .collect();
        let what = format!("vcvs, {method}");
        assert_order(&what, &steps, &errors, Order::within(2.0, 0.05), floor(2.0));
    }
}

// ------------------------------------------------- transformer, line, fault

#[test]
fn a_fault_behind_a_transformer_converges_with_the_second_order() {
    // examples/three_phase_fault.json: a source, a three-phase transformer,
    // a pi line and a load from the steady state, a fault at 0.1 s (an
    // action at a grid point). The fault discharges the capacitance of the
    // line through 1 ohm in tens of ns, far within every step; the errors
    // of the fault current are taken from 1 ms after it, against a run at
    // h/32. At 20 us the oscillation of the line is not resolved yet
    // (orders 1.80 and 1.91); from 10 us within 0.1 of 2 (measured 1.983 to
    // 2.019).
    let model = example("three_phase_fault.json");
    for method in METHODS {
        let (steps, errors, scale) =
            self_convergence(&model, method, (10e-6, 32.0), 0.11, "I(F1.a)", 0.101);
        let what = format!("fault behind a transformer, {method}");
        assert_order(
            &what,
            &steps,
            &errors,
            Order::within(2.0, 0.1),
            floor(scale),
        );
    }
}

// ----------------------------------------------------------------- machine

#[test]
fn a_synchronous_machine_converges_with_the_second_order() {
    // examples/synchronous_machine.json (with its exciter and governor) up
    // to 20 ms into its fault at 0.1 s, the phase current of the machine
    // against a run at h/32. w0 h = 0.038 at 100 us: within 0.1 of 2
    // (measured 1.99 to 2.03).
    let model = example("synchronous_machine.json");
    for method in METHODS {
        let (steps, errors, scale) =
            self_convergence(&model, method, (100e-6, 32.0), 0.12, "I(G1.a)", 0.0);
        let what = format!("synchronous machine, {method}");
        assert_order(
            &what,
            &steps,
            &errors,
            Order::within(2.0, 0.1),
            floor(scale),
        );
    }
}

// --------------------------------------------------------------- nonlinear

#[test]
fn a_saturable_reactor_behind_a_diode_converges_with_the_second_order_on_average() {
    // examples/saturable_reactor.json with the instants within the steps:
    // a nonlinear inductor of three segments and a diode, against a run at
    // h/32. The step in which a breakpoint or the zero of the diode falls
    // makes an error of second order whose constant depends on where in
    // the step it falls, another place at every step: the halvings scatter
    // around 4 (measured orders 1.55 to 2.82 down to h/64), their mean
    // stays near 2 (1.85 and 1.94 from 50 us to 12.5 us).
    let model = with_switching(example("saturable_reactor.json"), "interpolated");
    for method in METHODS {
        let (steps, errors, scale) =
            self_convergence(&model, method, (50e-6, 32.0), 0.04, "I(L1)", 0.0);
        let what = format!("saturable reactor, {method}");
        let order = Order::scattered(2.0, 0.3, 0.6);
        assert_order(&what, &steps, &errors, order, floor(scale));
    }
}

// ------------------------------------------------------------------- lines

/// The departure of a run from the steady state of the phasors, relative
/// to the largest node voltage.
fn departure(r: &Run) -> f64 {
    r.stats
        .initialization
        .as_ref()
        .expect("initialized run")
        .relative_voltage_deviation
}

#[test]
fn the_steady_state_of_a_bergeron_line_converges_with_the_second_order() {
    // A lossless open line whose travel time is 100 1/3 steps of h: 200 2/3
    // steps of h/2, 401 1/3 of h/4. A reading between two samples at the
    // place w has w (1 - w) = 2/9 at each of them, so the error of the
    // interpolation, (W h)^2 / 9 of the sine (bergeron.rs), falls by 4 with
    // every halving: within 0.05 of 2 (measured 2.000 and 2.000).
    let h0 = 10e-6;
    let length = (100.0 + 1.0 / 3.0) * h0 / 4e-6;
    let model = |h: f64| {
        json!({
            "format": "openkeito-model", "version": "0.21",
            "simulation": {"time_step_s": h, "end_time_s": 0.04, "method": "trapezoidal",
                "initialization": "steady_state"},
            "components": [
                {"type": "three_phase_source", "name": "G", "bus": "s", "line_voltage_rms_v": 66e3, "frequency_hz": 50.0},
                {"type": "bergeron_line", "name": "L1", "buses": ["s", "r"], "length_km": length,
                 "per_km": {"type": "sequence", "r1_ohm_per_km": 0.0, "l1_h_per_km": 1.6e-3, "c1_f_per_km": 1e-8,
                    "r0_ohm_per_km": 0.0, "l0_h_per_km": 1.6e-3, "c0_f_per_km": 1e-8}},
            ],
            "outputs": [{"type": "bus_voltage", "bus": "r"}],
        })
    };
    let steps = halvings(h0, 3);
    let errors: Vec<f64> = steps
        .iter()
        .map(|&h| departure(&run_model(&model(h))))
        .collect();
    let what = "Bergeron line, trapezoidal";
    assert_order(what, &steps, &errors, Order::within(2.0, 0.05), 1e-15);
}

#[test]
fn the_steady_state_of_a_frequency_dependent_line_converges_with_the_second_order_on_average() {
    // The fitted 50 km line of examples/frequency_dependent_line.json, open
    // at the far end, fed on phase a by a 50 Hz sine behind 100 ohm and
    // 0.5 mH from its steady state. The three modes are read between their
    // samples at places that change with the step: the factor w (1 - w) of
    // each scatters the halvings around 4 (measured orders 1.66 to 2.51),
    // while their mean over h to h/8 stays near 2 (1.99 and 1.97).
    let ex = example("frequency_dependent_line.json");
    let mut components: Vec<Value> = ex["components"].as_array().unwrap()[..6].to_vec();
    assert_eq!(components[5]["type"], "frequency_dependent_line");
    components[0]["waveform"] = json!({"type": "sine", "amplitude": 1.0, "frequency_hz": 50.0});
    let model = |method: &str, h: f64| {
        json!({
            "format": "openkeito-model", "version": "0.21",
            "simulation": {"time_step_s": h, "end_time_s": 0.02, "method": method,
                "initialization": "steady_state"},
            "components": components,
            "outputs": [{"type": "node_voltage", "node": "f2.a"}],
        })
    };
    for method in METHODS {
        let steps = halvings(20e-6, 4);
        let errors: Vec<f64> = steps
            .iter()
            .map(|&h| departure(&run_model(&model(method, h))))
            .collect();
        let what = format!("frequency-dependent line, {method}");
        let order = Order::scattered(2.0, 0.15, 0.75);
        assert_order(&what, &steps, &errors, order, 1e-15);
    }
}

// --------------------------------------------------------------- switching

#[test]
fn a_switch_converges_with_the_second_order_at_its_instant_and_the_first_at_grid_points() {
    // 10 V onto R = 2 ohm and L = 10 mH through a switch that closes 1 ns
    // after a grid point of every step used: i = 5 (1 - e^{-200 (t - tc)}).
    // Within the step ("interpolated") the action is at tc and the error is
    // that of the method: second order (measured 2.000). At grid points the
    // action moves to the next one, h - 1 ns late, and the current lags by
    // i'(0) (h - 1 ns) = 1000 A/s (h - 1 ns): first order, a ratio of
    // 2 (1 + 1 ns / h) / (1 + 2 ns / h) and the next term in h / tau = 0.004
    // (measured 1.001 and 1.002).
    let tc = 1e-3 + 1e-9;
    let exact = |t: f64| {
        if t < tc {
            0.0
        } else {
            5.0 * (1.0 - (-200.0 * (t - tc)).exp())
        }
    };
    let model = |method: &str, h: f64, switching: &str| {
        with_switching(
            json!({
                "format": "openkeito-model", "version": "0.5",
                "simulation": {"time_step_s": h, "end_time_s": 0.01, "method": method},
                "components": [
                    {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
                    {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "close_time_s": tc},
                    {"type": "resistor", "name": "R1", "nodes": ["n2", "n3"], "resistance_ohm": 2.0},
                    {"type": "inductor", "name": "L1", "nodes": ["n3", "gnd"], "inductance_h": 0.01},
                ],
                "outputs": [{"type": "branch_current", "component": "L1"}],
            }),
            switching,
        )
    };
    let h0 = 20e-6;
    for method in METHODS {
        for (switching, order) in [
            ("interpolated", Order::within(2.0, 0.05)),
            ("grid", Order::within(1.0, 0.01)),
        ] {
            let steps = halvings(h0, 3);
            let errors: Vec<f64> = steps
                .iter()
                .map(|&h| {
                    let run = run_model(&model(method, h, switching));
                    error_against(&run, 0, h0, 0.0, exact)
                })
                .collect();
            let what = format!("switch, {method}, {switching}");
            assert_order(&what, &steps, &errors, order, floor(5.0));
        }
    }
}

#[test]
fn a_pwm_buck_converter_converges_with_the_second_order_at_its_instants() {
    // The buck converter of common (CCM, 10 kHz) with the duty 0.40002:
    // the gate opens 1 ns after the grid points at 20 us of every period
    // and closes 1 ns before those at 80 us, against the exact solution for
    // ideal instants (`Buck::ideal`). The trapezoidal rule takes the rest
    // of a step split at an action as two backward-Euler half steps, whose
    // error (r h)^2 / 4 |i_L''| for the rest r h dominates its error: the
    // instants are placed where r is the same at every step (with the duty
    // 0.405 of switching.rs, r is 7/8, 3/4 and 1/2 of 2, 1 and 0.5 us and
    // the ratios 6.5 and 9.6). Within 0.05 of 2 (measured 2.000 to 2.003).
    let b = common::Buck {
        duty: 0.40002,
        ..CCM
    };
    let x0 = [2.89, 40.0];
    let end = 1e-3;
    let h0 = 2e-6;
    for method in METHODS {
        let steps = halvings(h0, 3);
        let errors: Vec<f64> = steps
            .iter()
            .map(|&h| {
                let out = run_model(&with_switching(b.model(method, h, end, x0), "interpolated"));
                let exact = b.ideal(h, out.t.len() - 1, x0);
                let every = (h0 / h).round() as usize;
                out.rows
                    .iter()
                    .zip(&exact)
                    .step_by(every)
                    .map(|(r, x)| (r[0] - x[0]).abs())
                    .fold(0.0, f64::max)
            })
            .collect();
        let what = format!("buck converter, {method}");
        assert_order(&what, &steps, &errors, Order::within(2.0, 0.05), floor(5.0));
    }
}

// ---------------------------------------------------- controls and circuit

#[test]
fn a_current_loop_through_the_circuit_converges_with_the_first_order() {
    // examples/current_control.json: a PI controller of the current of an
    // RL circuit through a controlled voltage source, which follows its
    // signal one step late: a delay of h in a loop of 500 rad/s, an error of
    // first order. Against a run at h/256 (the reference adds up to 0.04 to
    // the last order); the term of second order adds about 2 wc h / (2 ln 2)
    // = 0.07 at 100 us. Within 0.1 of 1 (measured 1.062 and 1.059).
    let model = example("current_control.json");
    for method in METHODS {
        let (steps, errors, scale) =
            self_convergence(&model, method, (100e-6, 256.0), 0.02, "I(L1)", 0.0);
        let what = format!("current loop, {method}");
        assert_order(
            &what,
            &steps,
            &errors,
            Order::within(1.0, 0.1),
            floor(scale),
        );
    }
}
