//! Switching instants within time steps (`simulation.switching` =
//! "interpolated") against solutions for ideal switching instants: the exact
//! solution of the buck converter and of the diode bridge, the textbook
//! average of the six-pulse rectifier, and the closed forms of circuits with
//! time-controlled switches. With switching at grid points an instant moves
//! by up to one time step, an error of first order; here the instants are
//! placed within the step and the error is that of the integration method,
//! second order.

mod common;

use common::*;
use serde_json::{json, Value};

/// Largest deviation of i_L and v_C from the exact solution for ideal
/// instants.
fn buck_error(
    b: &Buck,
    method: &str,
    h: f64,
    end: f64,
    x0: [f64; 2],
    switching: &str,
) -> (f64, f64, Run) {
    let out = run_with(&b.model(method, h, end, x0), switching);
    let exact = b.ideal(h, out.t.len() - 1, x0);
    let (mut ei, mut ev): (f64, f64) = (0.0, 0.0);
    for (row, x) in out.rows.iter().zip(&exact) {
        ei = ei.max((row[0] - x[0]).abs());
        ev = ev.max((row[1] - x[1]).abs());
    }
    (ei, ev, out)
}

#[test]
fn buck_in_continuous_conduction_follows_the_ideal_instants_to_second_order() {
    // The duty 0.405 puts the comparator crossings at 20.25 and 79.75 us of
    // every 100 us period: between grid points for every step used here.
    let b = &Buck { duty: 0.405, ..CCM };
    let x0 = [2.89, 40.5];
    let end = 2e-3;
    // 2S-DIRK: the local errors C3 h^3 |i_L'''| summed over the steps, with
    // |i_L'''| <= (E/L)/(L C), as in `power_electronics.rs`. Nothing is added
    // for the switching: every part of a split step is a step of the method.
    let di3 = (b.e / b.l) / (b.l * b.c);
    let dirk_bound = |h: f64| end / h * dirk_error_constant() * h.powi(3) * di3;
    // Trapezoidal rule: the part after each of the 40 gate instants is two
    // backward-Euler half steps, local error (h^2/4) |i_L''| at most, with
    // |i_L''| = |i_C|/(L C) <= 1.2 A/(L C).
    let be_bound = |h: f64| 40.0 * h * h / 4.0 * 1.2 / (b.l * b.c);
    for method in ["2s-dirk", "trapezoidal"] {
        let bound = |h: f64| {
            dirk_bound(h)
                + if method == "trapezoidal" {
                    be_bound(h)
                } else {
                    0.0
                }
        };
        let (h1, h2) = (2e-6, 1e-6);
        let (ei1, ev1, out) = buck_error(b, method, h1, end, x0, "interpolated");
        let (ei2, ev2, _) = buck_error(b, method, h2, end, x0, "interpolated");
        let (eg, _, grid) = buck_error(b, method, h2, end, x0, "grid");
        println!(
            "{method}: i_L error {ei1:.3e} -> {ei2:.3e} A (bounds {:.1e}, {:.1e}), v_C error {ev1:.3e} -> {ev2:.3e} V; \
             at grid points {eg:.3e} A; {} instants within steps, {} factorizations ({} at grid points)",
            bound(h1),
            bound(h2),
            out.stats.instants_within_steps,
            out.stats.factorizations,
            grid.stats.factorizations
        );
        assert!(ei1 < bound(h1) && ei2 < bound(h2), "{method}: {ei1}, {ei2}");
        // Second order, across the gate instants too. Under the trapezoidal
        // rule the backward-Euler half steps cover what is left of the step
        // after an instant, (1 - theta) h, and the place theta of the
        // instant within its step changes with h (0.125 and 0.875 at 2 us,
        // 0.25 and 0.75 at 1 us): the ratio is between 4 and
        // 4 (0.875/0.75)^2 (0.875/0.25)^2.
        if method == "2s-dirk" {
            assert!(
                (3.5..4.5).contains(&(ei1 / ei2)),
                "{method}: ratio {}",
                ei1 / ei2
            );
            assert!(
                (3.5..4.5).contains(&(ev1 / ev2)),
                "{method}: ratio {}",
                ev1 / ev2
            );
        } else {
            assert!(
                ei1 / ei2 > 3.5 && ev1 / ev2 > 3.5,
                "{method}: {}",
                ei1 / ei2
            );
        }
        // With switching at grid points the on-time is 41 steps instead of
        // 40.5: the current is off by (E/L) h/2 after every period and the
        // error grows to several times that within the run.
        assert!(eg > 0.5 * (b.e / b.l) * h2, "{method}: {eg}");
        assert!(ei2 < 1e-3 * eg, "{method}: {ei2} vs {eg}");
        // Two gate instants per period, each one instant within a step. The
        // diode follows the switch at the same instant.
        assert_eq!(out.stats.instants_within_steps, 40);
        assert_eq!(out.stats.instant_limit_steps, 0);
        assert_eq!(out.stats.cycle_fallbacks, 0);
        assert!(out.stats.max_resolves_per_step <= 2);
    }
}

#[test]
fn a_ten_times_wider_step_keeps_the_accuracy_of_switching_at_grid_points() {
    // What the interpolation is for: the same or a better accuracy with a
    // wider step. At 10 us (10 steps per carrier period) the error of the
    // split steps is the integration error, C3 h^2 (end) |i_L'''| = 8e-3 A at
    // most; at grid points with 1 us it is the switching-time error of
    // first order, about 0.2 A.
    let b = &Buck { duty: 0.405, ..CCM };
    let x0 = [2.89, 40.5];
    let end = 2e-3;
    let (wide, _, _) = buck_error(b, "2s-dirk", 1e-5, end, x0, "interpolated");
    let (narrow, _, _) = buck_error(b, "2s-dirk", 1e-6, end, x0, "grid");
    println!("i_L error: {wide:.3e} A at 10 us with instants within steps, {narrow:.3e} A at 1 us at grid points");
    assert!(wide < end / 1e-5 * dirk_error_constant() * 1e-15 * (b.e / b.l) / (b.l * b.c));
    assert!(wide < narrow / 100.0);
}

#[test]
fn the_duty_is_the_reference_and_the_average_output_converges_with_second_order() {
    let b = &Buck { duty: 0.405, ..CCM };
    let x0 = [2.89, 40.5];
    let end = 0.02;
    let (t0, t1) = (0.019, 0.02);
    let mut errors = Vec::new();
    for h in [2e-5, 1e-5, 5e-6] {
        let out = run_with(&b.model("2s-dirk", h, end, x0), "interpolated");
        let grid = run_with(&b.model("2s-dirk", h, end, x0), "grid");
        let exact = b.ideal(h, out.t.len() - 1, x0);
        let k0 = (t0 / h).round() as usize;
        let k1 = (t1 / h).round() as usize;
        let v_exact = exact[k0..k1].iter().map(|x| x[1]).sum::<f64>() / (k1 - k0) as f64;
        let v = mean(&out, 1, t0, t1);
        let vg = mean(&grid, 1, t0, t1);
        let d = on_time_fraction(&out.stats, "S1", t0, t1);
        let dg = on_time_fraction(&grid.stats, "S1", t0, t1);
        println!(
            "h = {h:e}: duty {d:.9} (at grid points {dg}), average {v:.7} V, exact {v_exact:.7} V, \
             difference {:+.3e} V (at grid points {:+.3e} V, E h f = {:.2e} V)",
            v - v_exact,
            vg - v_exact,
            b.e * h * b.f
        );
        // The gate instants are the crossings of reference and carrier, found
        // by bisection to 2^-40 of a step: the on-time over 10 periods is
        // exact to rounding.
        assert!((d - b.duty).abs() < 1e-9, "duty {d}");
        // At grid points the duty is quantized to h f and the average moves
        // by up to E h f; here it does, by more than half of that.
        assert!((dg - b.duty).abs() > 0.2 * h * b.f);
        assert!((vg - v_exact).abs() > 0.2 * b.e * h * b.f);
        // What is left is the integration error, three orders below E h f.
        assert!(
            (v - v_exact).abs() < 1e-3 * b.e * h * b.f,
            "{v} vs {v_exact}"
        );
        errors.push((v - v_exact).abs());
    }
    // It falls with h^2 (the first-order error E h f would halve).
    for k in 1..errors.len() {
        let ratio = errors[k - 1] / errors[k];
        assert!((3.0..5.5).contains(&ratio), "ratio {ratio}");
    }
}

#[test]
fn buck_in_discontinuous_conduction_has_no_reverse_current_after_the_turn_off() {
    let b = &DCM;
    let x0 = [0.0, 80.0];
    let end = 0.01;
    let periods = end * b.f;
    // The blocking resistances of S1 (to 100 V) and D1 (to gnd) carry
    // (v_out - E/2)/(R_off/2) through the inductor while both are off: the
    // only negative current of the ideal solution.
    let leak = (80.2 - b.e / 2.0) / (ROFF / 2.0);
    let mut errors = Vec::new();
    for h in [2e-6, 1e-6] {
        let (ei, ev, out) = buck_error(b, "2s-dirk", h, end, x0, "interpolated");
        let (eg, _, grid) = buck_error(b, "2s-dirk", h, end, x0, "grid");
        let lowest = out.rows.iter().map(|r| r[0]).fold(f64::MAX, f64::min);
        let lowest_grid = grid.rows.iter().map(|r| r[0]).fold(f64::MAX, f64::min);
        println!(
            "DCM h = {h:e}: i_L error {ei:.3e} A (at grid points {eg:.3e} A), v_C error {ev:.3e} V, \
             lowest i_L {lowest:.3e} A (at grid points {lowest_grid:.3e} A); {} re-solutions, {} instants",
            out.stats.resolves, out.stats.instants_within_steps
        );
        // At grid points the diode opens up to one step late: the row after
        // shows up to (v/L) h of reverse current (first order). Here it
        // opens at the zero crossing, which the current reaches on a
        // straight line: nothing but the leak is left.
        assert!(lowest_grid < -0.5 * 80.0 / b.l * h);
        assert!(lowest > -1.05 * leak, "{lowest}");
        // The integration error over the run: C3 h^2 (end) |i_L'''| with
        // |i_L'''| <= (v/L)/(L C) = 3.2e13 A/s^3.
        let bound = end / h * dirk_error_constant() * h.powi(3) * (80.0 / b.l) / (b.l * b.c);
        assert!(ei < bound, "{ei} vs {bound}");
        assert!(ei < 1e-4 * eg);
        // Three instants per period (two gate crossings, one current zero)
        // and the settling solutions of the gate instants: no chattering.
        assert_eq!(out.stats.instants_within_steps as f64, 3.0 * periods);
        assert!(out.stats.resolves as f64 <= 5.0 * periods);
        assert!(out.stats.max_resolves_per_step <= 2);
        assert_eq!(out.stats.cycle_fallbacks, 0);
        assert_eq!(out.stats.instant_limit_steps, 0);
        errors.push(ei);
    }
    let ratio = errors[0] / errors[1];
    assert!((3.5..4.5).contains(&ratio), "second order: ratio {ratio}");
}

#[test]
fn bridge_rectifier_changes_at_the_zero_crossing_of_the_source() {
    let (r, h) = (10.0, 2e-5);
    let vp = V_RMS * 2f64.sqrt();
    let w = 2.0 * std::f64::consts::PI * F_AC;
    // The source starts 6.1 us after a zero crossing: no crossing on a grid
    // point.
    let shift = 6.1e-6;
    let mut m = bridge(h, 0.04, r, None, RON);
    m["components"][0]["waveform"]["phase_deg"] = json!(360.0 * F_AC * shift);
    let (g, gl, goff) = (1.0 / RON, 1.0 / r, 1.0 / ROFF);
    let ideal = |t: f64| {
        // p = x and n = |v_s| - x by symmetry; KCL at p with two conducting
        // and two blocking diodes.
        let vs = (vp * (w * (t + shift)).sin()).abs();
        2.0 * vs * (g + gl) / (g + goff + 2.0 * gl) - vs
    };
    let error = |out: &Run| {
        out.t
            .iter()
            .zip(&out.rows)
            .skip(1)
            .map(|(t, row)| (row[0] - ideal(*t)).abs())
            .fold(0.0, f64::max)
    };
    let out = run_with(&m, "interpolated");
    let grid = run_with(&m, "grid");
    let (e, eg) = (error(&out), error(&grid));
    println!(
        "R load: deviation from the ideal rectifier {e:.2e} V (at grid points {eg:.2e} V); {} events, {} instants",
        out.stats.events.len(),
        out.stats.instants_within_steps
    );
    // No states: only rounding is left (values up to 141 V). At grid points
    // the row after a crossing still has the old states, up to
    // 2 w Vp h = 1.8 V off.
    assert!(e < 1e-9, "{e}");
    assert!(eg > 0.1);
    // The four diodes change together at each of the four crossings within
    // the run (0.04 s; the last one 6.1 us before its end).
    assert_eq!(out.stats.instants_within_steps, 4);
    assert_eq!(out.stats.events.len(), 2 + 4 * 4);
    for e in out.stats.events.iter().skip(2) {
        let crossing = ((e.time_s + shift) * 2.0 * F_AC).round() / (2.0 * F_AC) - shift;
        // Linear interpolation of a current that is a sine: the crossing is
        // off by at most (1/8) h^2 w^2 / w of time, 1.6e-10 s.
        assert!(
            (e.time_s - crossing).abs() < h * h * w / 8.0 + 1e-12,
            "{} at {}",
            e.component,
            e.time_s
        );
    }
    assert!(out.stats.max_resolves_per_step <= 2);
    assert_eq!(out.stats.cycle_fallbacks, 0);
}

#[test]
fn a_diode_that_is_opened_too_early_leaves_one_event() {
    // The bridge of `examples/rectifier.json` (on-resistance 1 mohm) at
    // h = 50 us. The zero of the diode current comes w h/(2 sqrt 2) early
    // under 2S-DIRK (see the next test): 7 us before the ideal instant the
    // diodes are opened, the trial solution over the next 1.7 us agrees
    // (0.07 mV of forward voltage, below the threshold of 0.14 mV), and the
    // rest of the step then shows 0.17 mV from its start: the diodes are
    // closed again at the same instant and opened 11 us later, for good.
    // The events used to list an opening and a closing at one instant.
    let (r, c, ron, h) = (100.0, 1e-3, 1e-3, 5e-5);
    let w = 2.0 * std::f64::consts::PI * F_AC;
    let (off, _, _) = capacitor_input_angles(w, r, c);
    let out = run_with(&bridge(h, 0.1, r, Some(c), ron), "interpolated");
    let events = &out.stats.events;
    for (k, e) in events.iter().enumerate() {
        let again = events[..k]
            .iter()
            .find(|o| o.time_s == e.time_s && o.component == e.component);
        assert!(
            again.is_none(),
            "{} changes twice at t = {:e} s: {} after {}",
            e.component,
            e.time_s,
            e.action,
            again.map_or("", |o| o.action)
        );
    }
    // Every diode closes and opens once per period, in turn.
    for d in ["D1", "D2", "D3", "D4"] {
        let actions: Vec<&str> = events
            .iter()
            .filter(|e| e.component == d)
            .map(|e| e.action)
            .collect();
        assert_eq!(actions.len(), 10, "{d}: {actions:?}");
        assert!(actions.chunks(2).all(|p| p == ["close", "open"]), "{d}");
    }
    // The opening that is left is the later one, within the bound of the
    // next test of the ideal angle.
    let bound = w * h / (2.0 * 2f64.sqrt()) + 4e-5;
    for e in events.iter().filter(|e| e.action == "open") {
        let angle = (w * e.time_s) % std::f64::consts::PI;
        assert!(
            (angle - off).abs() < bound,
            "{} at {angle} vs {off}",
            e.component
        );
    }
    assert_eq!(out.stats.cycle_fallbacks, 0);
    assert!(out.stats.warnings.is_empty(), "{:?}", out.stats.warnings);
}

#[test]
fn capacitor_input_rectifier_turns_on_and_off_at_the_ideal_angles() {
    let (r, c, ron) = (100.0, 1e-3, 1e-5);
    let w = 2.0 * std::f64::consts::PI * F_AC;
    let (off, on, _) = capacitor_input_angles(w, r, c);
    for (method, h) in [("2s-dirk", 5e-6), ("2s-dirk", 2e-5), ("trapezoidal", 2e-5)] {
        let mut m = bridge(h, 0.1, r, Some(c), ron);
        m["simulation"]["method"] = method.into();
        let out = run_with(&m, "interpolated");
        let last = 0.08;
        let of = |action: &str| -> Vec<f64> {
            out.stats
                .events
                .iter()
                .filter(|e| e.time_s >= last && e.action == action)
                .filter(|e| e.component == "D1" || e.component == "D2")
                .map(|e| (w * e.time_s) % std::f64::consts::PI)
                .collect()
        };
        let (opens, closes) = (of("open"), of("close"));
        println!(
            "C input, {method}, h = {h:e}: turn-off {:?} rad, turn-on {:?} rad from the ideal angles (w h = {:.2e})",
            opens.iter().map(|a| format!("{:+.3e}", a - off)).collect::<Vec<_>>(),
            closes.iter().map(|a| format!("{:+.3e}", a - on)).collect::<Vec<_>>(),
            w * h
        );
        assert_eq!((opens.len(), closes.len()), (2, 2));
        // Turn-on: the source reaches the capacitor voltage, both known to
        // second order. The blocking diodes leak, which speeds the decay of
        // the capacitor by R/R_off = 1e-4 of the droop of 11.7 V: the
        // crossing comes 1.2e-3 V/(Vp w cos(on)) = 2e-5 rad early.
        for a in &closes {
            assert!((a - on).abs() < 4e-5, "{method}: turn-on {a} vs {on}");
        }
        // Turn-off: the zero of the diode current, which here is C dv/dt of
        // a voltage that the source dictates. 2S-DIRK gives such a current
        // to first order only (numerical-method, "Currents that a source
        // dictates"): it is h i'/(2 sqrt 2) early, and so is its zero, by
        // w h/(2 sqrt 2). The trapezoidal rule gives it to second order, but
        // keeps what the two backward-Euler half steps after the turn-on
        // leave in this current ((h/4) i' at most) as an oscillation from
        // step to step, which moves the zero by less than that.
        let bound = w * h / (2.0 * 2f64.sqrt()) + 4e-5;
        for a in &opens {
            assert!(
                (a - off).abs() < bound,
                "{method}: turn-off {a} vs {off}, bound {bound}"
            );
        }
        assert!(out.stats.max_resolves_per_step <= 2);
        assert_eq!(out.stats.cycle_fallbacks, 0);
        assert_eq!(out.stats.instant_limit_steps, 0);
    }
}

#[test]
fn pi_controlled_buck_has_no_limit_cycle_of_the_quantized_duty() {
    let b = &CCM;
    let h = 2e-6;
    let model = |switching: &str| {
        let mut m = b.model("2s-dirk", h, 0.15, [0.0, 0.0]);
        m["controls"] = json!([
            {"type": "constant", "name": "v_ref", "value": 30.0},
            {"type": "measurement", "name": "v_out", "quantity": {"type": "node_voltage", "node": "out"}},
            {"type": "sum", "name": "error", "inputs": ["v_ref", "v_out"], "signs": [1.0, -1.0]},
            {"type": "pi", "name": "duty", "input": "error", "proportional_gain": 0.001,
             "integral_gain_per_s": 3.0, "output_min": 0.0, "output_max": 0.95},
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": b.f},
            {"type": "comparator", "name": "pwm", "inputs": ["duty", "carrier"]},
        ]);
        m["outputs"] = json!([
            {"type": "node_voltage", "node": "out"},
            {"type": "signal", "signal": "duty"},
        ]);
        with_switching(m, switching)
    };
    let out = run_with(&model("interpolated"), "interpolated");
    let (t0, t1) = (0.1, 0.15);
    let v = mean(&out, 0, t0, t1);
    let d = mean(&out, 1, t0, t1);
    // Averages over single carrier periods.
    let per = (1.0 / (b.f * h)).round() as usize;
    let mut k = (t0 / h).round() as usize;
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    while k + per < out.rows.len() {
        let a = out.rows[k..k + per].iter().map(|r| r[0]).sum::<f64>() / per as f64;
        lo = lo.min(a);
        hi = hi.max(a);
        k += per;
    }
    let realized = on_time_fraction(&out.stats, "S1", t0, t1);
    println!("PI: average v_out {v:.6} V, duty signal {d:.6}, on-time {realized:.6}, period averages {lo:.5}..{hi:.5} V");
    // With switching at grid points the comparator realizes whole steps
    // only (15 or 16 of 50 near D = 0.3), and the integrator moves the duty
    // across that boundary for ever (`power_electronics.rs`: levels 2 V
    // apart at 1 us). Here the on-time follows the duty signal
    // continuously, and the loop settles: after 30 time constants of
    // 1/(E K_i) = 3.3 ms the period averages agree to 1e-4 V.
    assert!((v - 30.0).abs() < 1e-4, "{v}");
    assert!(hi - lo < 1e-4, "{lo}..{hi}");
    // The average of v_sw is D E less the drop on the conducting switch or
    // diode (R_on times the load current of 3 A): the on-time is
    // 30/100 + 3 A * 1 mohm / 100 V.
    assert!((realized - 0.30003).abs() < 2e-6, "{realized}");
    // The duty signal is sampled at grid points and held for a step, so the
    // edge it gives is that of the value one step before at most: with a
    // ripple of the duty signal of K_p * 0.12 V the two differ by 1e-4.
    assert!((d - realized).abs() < 2e-4, "{d} vs {realized}");
}

// ---------------------------------------------------------------------------
// Time-controlled elements.

fn rl_model(method: &str, h: f64, end: f64, switching: &str, components: Value) -> Value {
    with_switching(
        json!({
            "format": "openkeito-model",
            "version": "0.2",
            "simulation": {"time_step_s": h, "end_time_s": end, "method": method},
            "components": components,
            "outputs": [{"type": "branch_current", "component": "L1"}],
        }),
        switching,
    )
}

#[test]
fn a_switch_and_a_step_source_act_at_their_times_within_a_step() {
    // 10 V on R = 2 ohm and L = 10 mH from t_c, which is 0.37 of a step
    // after a grid point: i = 5 (1 - exp(-200 (t - t_c))).
    let (h, tc) = (1e-5, 1.2337e-3);
    let exact = |t: f64| {
        if t < tc {
            0.0
        } else {
            5.0 * (1.0 - (-200.0 * (t - tc)).exp())
        }
    };
    let by_switch = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 10.0}},
        {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "close_time_s": tc},
        {"type": "resistor", "name": "R1", "nodes": ["n2", "n3"], "resistance_ohm": 2.0},
        {"type": "inductor", "name": "L1", "nodes": ["n3", "gnd"], "inductance_h": 0.01},
    ]);
    let by_step = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["n2", "gnd"], "waveform": {"type": "step", "time_s": tc, "before": 0.0, "after": 10.0}},
        {"type": "resistor", "name": "R1", "nodes": ["n2", "n3"], "resistance_ohm": 2.0},
        {"type": "inductor", "name": "L1", "nodes": ["n3", "gnd"], "inductance_h": 0.01},
    ]);
    for (name, components) in [("switch", by_switch), ("step", by_step)] {
        for method in ["2s-dirk", "trapezoidal"] {
            let error = |switching: &str| {
                let out = run_model(&rl_model(method, h, 0.02, switching, components.clone()));
                let e = out
                    .t
                    .iter()
                    .zip(&out.rows)
                    .map(|(t, r)| (r[0] - exact(*t)).abs())
                    .fold(0.0, f64::max);
                (e, out)
            };
            let (e, out) = error("interpolated");
            let (eg, grid) = error("grid");
            println!("{name}, {method}: current error {e:.3e} A (at grid points {eg:.3e} A)");
            // The action is at its time, not at the grid point after it.
            assert_eq!(out.stats.events.len(), 1);
            assert_eq!(out.stats.events[0].time_s, tc);
            assert!((grid.stats.events[0].time_s - 1.24e-3).abs() < 1e-12);
            // At the grid point the response starts 0.63 h late:
            // i' (0.63 h) = 1000 A/s * 6.3 us. Here the error is that of the
            // method for the exponential, (1/12)(h/tau)^2 of 5 A/e at most
            // for the trapezoidal rule (6e-7 A), plus for it the two
            // backward-Euler half steps after the action, (h^2/4) i'' = 5e-6 A.
            assert!(eg > 4e-3, "{eg}");
            assert!(e < 1e-5, "{name}, {method}: {e}");
        }
    }
}

#[test]
fn a_contact_opens_at_its_current_zero_within_a_step() {
    // Sine source on R = 1 ohm and L = 10 mH, closed from t = 0:
    // i = (Vp/|Z|) (sin(w t - phi) + sin(phi) exp(-t R/L)).
    let h = 2e-5;
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let (r, l, vp) = (1.0, 0.01, 100.0);
    let z = (r * r + w * w * l * l).sqrt();
    let phi = (w * l / r).atan();
    let exact = |t: f64| vp / z * ((w * t - phi).sin() + phi.sin() * (-t * r / l).exp());
    let command = 0.0123;
    // The first zero of the exact current after the command.
    let (mut lo, mut hi) = (command, command + 0.011);
    assert!(exact(lo) * exact(hi) < 0.0);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if exact(lo) * exact(mid) <= 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let zero = lo;
    for method in ["2s-dirk", "trapezoidal"] {
        let components = json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "sine", "amplitude": vp, "frequency_hz": 50.0}},
            {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": true, "open_time_s": command},
            {"type": "resistor", "name": "R1", "nodes": ["n2", "n3"], "resistance_ohm": r},
            {"type": "inductor", "name": "L1", "nodes": ["n3", "gnd"], "inductance_h": l},
        ]);
        let out = run_model(&rl_model(
            method,
            h,
            0.03,
            "interpolated",
            components.clone(),
        ));
        let grid = run_model(&rl_model(method, h, 0.03, "grid", components));
        assert_eq!(out.stats.events.len(), 1, "{method}");
        let e = &out.stats.events[0];
        let chopped = e.interrupted_current_a.unwrap();
        let chopped_grid = grid.stats.events[0].interrupted_current_a.unwrap();
        println!(
            "{method}: opens at {:.9} s (exact zero {zero:.9} s, at grid points {:.9} s), interrupts {chopped:.3e} A (at grid points {chopped_grid:.3e} A)",
            e.time_s, grid.stats.events[0].time_s
        );
        assert_eq!(e.action, "open");
        // The zero is placed by linear interpolation between two points of
        // a sine at most h apart: (1/8) h^2 w^2 Ip of current, or h^2 w/8 of
        // time (1.6e-8 s). The current itself is off by the error of the
        // method, 1e-5 of its peak at most, or 1e-5/w of time.
        let ip = vp / z;
        assert!(
            (e.time_s - zero).abs() < h * h * w / 8.0 + 1e-5 / w,
            "{method}: {}",
            e.time_s - zero
        );
        assert!(
            chopped.abs() < h * h * w * w * ip / 4.0,
            "{method}: {chopped}"
        );
        // At the grid point: up to one step late, w Ip h of current.
        assert!(grid.stats.events[0].time_s - zero > 0.0);
        assert!(chopped_grid.abs() > 100.0 * chopped.abs());
        // Before the opening the run follows the exact current; afterwards
        // the current is zero.
        for (t, row) in out.t.iter().zip(&out.rows) {
            if *t < e.time_s {
                assert!((row[0] - exact(*t)).abs() < 1e-3, "{method} at {t}");
            } else if *t > e.time_s + h {
                assert!(row[0].abs() < 1e-9, "{method} at {t}: {}", row[0]);
            }
        }
    }
}

#[test]
fn each_phase_of_a_fault_clears_at_its_current_zero_within_a_step() {
    // The network of `three_phase.rs`: a 66 kV source and a coupled line,
    // with a three-phase fault without ground. Z1 = 1.5 + j9 ohm.
    let (f, v_ll) = (50.0, 66_000.0);
    let w = 2.0 * std::f64::consts::PI * f;
    let h = 2e-5;
    let model = |switching: &str| {
        with_switching(
            json!({
                "format": "openkeito-model",
                "version": "0.3",
                "simulation": {"time_step_s": h, "end_time_s": 0.34},
                "components": [
                    {"type": "three_phase_source", "name": "G1", "bus": "s", "line_voltage_rms_v": v_ll,
                     "frequency_hz": f, "angle_deg": 20.0,
                     "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 5.0 / w, "r0_ohm": 1.0, "l0_h": 15.0 / w}},
                    {"type": "coupled_rl", "name": "LINE", "buses": ["s", "f"],
                     "impedance": {"type": "sequence", "r1_ohm": 1.0, "l1_h": 4.0 / w, "r0_ohm": 3.0, "l0_h": 12.0 / w}},
                    {"type": "fault", "name": "F1", "bus": "f", "phases": ["a", "b", "c"],
                     "start_time_s": 0.0, "clear_time_s": 0.3},
                ],
                "outputs": [{"type": "branch_current", "component": "F1"}],
            }),
            switching,
        )
    };
    let out = run_model(&model("interpolated"));
    let grid = run_model(&model("grid"));
    let opens = |r: &Run| -> Vec<(f64, f64)> {
        r.stats
            .events
            .iter()
            .filter(|e| e.action == "open")
            .map(|e| (e.time_s, e.interrupted_current_a.unwrap()))
            .collect()
    };
    let (o, og) = (opens(&out), opens(&grid));
    println!("fault clearing: {o:?}; at grid points {og:?}");
    assert_eq!(o.len(), 3);
    let peak = 2f64.sqrt() * (v_ll / 3f64.sqrt()) / (1.5f64 * 1.5 + 81.0).sqrt();
    // Every pole interrupts what linear interpolation of a sine leaves,
    // (1/8) h^2 w^2 Ip at most (twice that allowed here); at grid points up
    // to w Ip h.
    for (t, i) in &o {
        assert!(*t > 0.3);
        assert!(
            i.abs() < h * h * w * w * peak / 4.0,
            "interrupts {i} A at {t}"
        );
    }
    assert!(og.iter().any(|(_, i)| i.abs() > 0.1 * w * peak * h));
    // The first pole clears alone; the other two then carry one current,
    // which for a symmetrical fault reaches zero a quarter period later.
    // The dc components of the fault current have decayed by
    // exp(-0.3 R/L) = 1.5e-7 of the peak.
    assert_eq!(o[1].0, o[2].0);
    let delay = o[1].0 - o[0].0;
    assert!((delay - 0.25 / f).abs() < h * h * w / 4.0 + 1e-8, "{delay}");
    // No fault current after the last opening.
    for (t, row) in out.t.iter().zip(&out.rows) {
        if *t > o[2].0 + h {
            assert!(row.iter().all(|i| *i == 0.0), "at {t}: {row:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Six-pulse diode rectifier with a source inductance and a smoothed load
// current.

/// The rectifier: a three-phase source with the inductance `ls` per phase,
/// six diodes, and a load of `rd` in series with a smoothing inductor `ld`
/// that starts at `id`. Output: the load current.
fn six_pulse(h: f64, end: f64, v_ll: f64, ls: f64, rd: f64, ld: f64, id: f64) -> Value {
    let diode =
        |name: &str, a: &str, k: &str| json!({"type": "diode", "name": name, "nodes": [a, k]});
    json!({
        "format": "openkeito-model",
        "version": "0.3",
        "simulation": {"time_step_s": h, "end_time_s": end},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "ac", "line_voltage_rms_v": v_ll, "frequency_hz": 50.0,
             "impedance": {"type": "sequence", "r1_ohm": 0.0, "l1_h": ls, "r0_ohm": 0.0, "l0_h": ls}},
            diode("D1", "ac.a", "p"), diode("D3", "ac.b", "p"), diode("D5", "ac.c", "p"),
            diode("D4", "n", "ac.a"), diode("D6", "n", "ac.b"), diode("D2", "n", "ac.c"),
            {"type": "resistor", "name": "RD", "nodes": ["p", "m"], "resistance_ohm": rd},
            {"type": "inductor", "name": "LD", "nodes": ["m", "n"], "inductance_h": ld, "initial_current_a": id},
        ],
        "outputs": [{"type": "branch_current", "component": "LD"}],
    })
}

#[test]
fn six_pulse_rectifier_has_the_textbook_average_with_commutation_overlap() {
    // V_d = (3 sqrt 2/pi) V_LL - (3/pi) w L_s I_d for a constant load
    // current (Mohan, Undeland, Robbins, ch. 5): the second term is the
    // voltage lost while two diodes commutate through the source
    // inductances. 400 V, 1 mH, 50 A: 540.2 - 15.0 V, overlap angle
    // acos(1 - 2 w Ls Id/(sqrt 2 V_LL)) = 19.2 deg.
    let (v_ll, ls, id) = (400.0, 1e-3, 50.0);
    let w = 2.0 * std::f64::consts::PI * 50.0;
    let formula = |i: f64| {
        3.0 * 2f64.sqrt() / std::f64::consts::PI * v_ll
            - 3.0 / std::f64::consts::PI * w * ls * i
            // Two conducting diodes of 1 mohm (three during the overlap,
            // which changes this drop by less than a quarter of it).
            - 2.0 * 1e-3 * i
    };
    // The load holds the current: 1 H against the ripple of the rectified
    // voltage (sixth harmonic, 30 V at most) leaves 30/(6 w L) = 0.016 A.
    // The average of the load voltage over whole periods is then
    // R mean(i) + L (i(t1) - i(t0))/(t1 - t0), from the current alone, which
    // is continuous (the voltage jumps at every commutation, and the mean
    // of its samples would be off by a jump times h f).
    let (rd, ld) = (formula(id) / id, 1.0);
    let h = 2e-5;
    let (t0, t1) = (0.04, 0.06);
    let average = |switching: &str| {
        let model = with_switching(six_pulse(h, t1, v_ll, ls, rd, ld, id), switching);
        let out = run_model(&model);
        let i = mean(&out, 0, t0, t1);
        let k0 = (t0 / h).round() as usize;
        let di = out.rows[out.rows.len() - 1][0] - out.rows[k0][0];
        (rd * i + ld * di / (t1 - t0), i, out)
    };
    let (v, i, out) = average("interpolated");
    let (vg, ig, grid) = average("grid");
    println!(
        "six-pulse: average {v:.4} V at {i:.4} A, formula {:.4} V (at grid points {vg:.4} V at {ig:.4} A, formula {:.4} V); \
         {} instants within steps, {} re-solutions (at most {}), {} at grid points",
        formula(i),
        formula(ig),
        out.stats.instants_within_steps,
        out.stats.resolves,
        out.stats.max_resolves_per_step,
        grid.stats.resolves
    );
    // What is left: the drop on a third conducting diode during the overlap
    // (below 0.025 V) and the ripple of the load current.
    assert!((v - formula(i)).abs() < 0.03, "{v} vs {}", formula(i));
    // The average hardly shows where the commutations end (at grid points
    // the outgoing diode carries a reverse current for up to a step, which
    // the source inductances give back).
    assert!((vg - formula(ig)).abs() < 0.03);
    // The overlap does: from the turn-on of a diode of the upper half to
    // the turn-off of the one it takes over from,
    // u = acos(1 - 2 w Ls Id/(sqrt 2 V_LL)).
    let overlaps = |r: &Run| -> Vec<f64> {
        let upper = ["D1", "D3", "D5"];
        let events: Vec<_> = r
            .stats
            .events
            .iter()
            .filter(|e| e.time_s > t0 && upper.contains(&e.component.as_str()))
            .collect();
        events
            .windows(2)
            .filter(|p| p[0].action == "close" && p[1].action == "open")
            .map(|p| p[1].time_s - p[0].time_s)
            .collect()
    };
    let u = (1.0 - 2.0 * w * ls * i / (2f64.sqrt() * v_ll)).acos() / w;
    let worst = |v: &[f64]| v.iter().map(|x| (x - u).abs()).fold(0.0, f64::max);
    let (o, og) = (overlaps(&out), overlaps(&grid));
    println!(
        "six-pulse: overlap {:.4e} s by the formula; largest deviation {:.2e} s over {} commutations (at grid points {:.2e} s)",
        u,
        worst(&o),
        o.len(),
        worst(&og)
    );
    assert_eq!(o.len(), 3);
    // The ripple of the load current (0.02 A) moves the overlap by
    // 2 w Ls dI/(sqrt 2 V_LL sin u)/w = 2e-7 s; the zero of the outgoing
    // current is placed by linear interpolation of a current that ends as
    // (1 - cos): (1/8) h^2 i''/i' <= h^2 w/(8 tan u) = 5e-8 s.
    assert!(worst(&o) < 5e-7, "{o:?} vs {u}");
    // At grid points both ends are grid points: the overlap is a whole
    // number of steps, off by 6.7 us or more here.
    assert!(worst(&og) > 5e-6, "{og:?} vs {u}");
    assert_eq!(out.stats.cycle_fallbacks, 0);
    assert_eq!(out.stats.instant_limit_steps, 0);
    assert!(out.stats.max_resolves_per_step <= 3);
}

// ---------------------------------------------------------------------------
// An element with a history: the travelling-wave line.

#[test]
fn a_line_energized_within_a_step_carries_the_front_from_that_instant() {
    // 100 V through a switch onto phase a of a lossless line (400 ohm, 25 km
    // at 4 us/km: 100 us) that ends in 400 ohm: no reflection. The far end
    // is at 0 until t_c + tau and at 100 V from then on.
    let (h, tau, tc) = (1e-5, 1e-4, 1.237e-4);
    let model = |switching: &str| {
        with_switching(
            json!({
                "format": "openkeito-model",
                "version": "0.5",
                "simulation": {"time_step_s": h, "end_time_s": 5e-4},
                "components": [
                    {"type": "voltage_source", "name": "E1", "nodes": ["e", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
                    {"type": "switch", "name": "SW1", "nodes": ["e", "s.a"], "close_time_s": tc},
                    {"type": "resistor", "name": "RB", "nodes": ["s.b", "gnd"], "resistance_ohm": 400.0},
                    {"type": "resistor", "name": "RC", "nodes": ["s.c", "gnd"], "resistance_ohm": 400.0},
                    {"type": "bergeron_line", "name": "LINE", "buses": ["s", "r"], "length_km": 25.0,
                     "per_km": {"type": "sequence",
                        "r1_ohm_per_km": 0.0, "l1_h_per_km": 1.6e-3, "c1_f_per_km": 1e-8,
                        "r0_ohm_per_km": 0.0, "l0_h_per_km": 1.6e-3, "c0_f_per_km": 1e-8}},
                    {"type": "resistor", "name": "TA", "nodes": ["r.a", "gnd"], "resistance_ohm": 400.0},
                    {"type": "resistor", "name": "TB", "nodes": ["r.b", "gnd"], "resistance_ohm": 400.0},
                    {"type": "resistor", "name": "TC", "nodes": ["r.c", "gnd"], "resistance_ohm": 400.0},
                ],
                "outputs": [
                    {"type": "node_voltage", "node": "r.a"},
                    {"type": "node_voltage", "node": "s.a"},
                ],
            }),
            switching,
        )
    };
    let out = run_model(&model("interpolated"));
    let grid = run_model(&model("grid"));
    assert_eq!(out.stats.events[0].time_s, tc);
    let arrival = tc + tau;
    let first_full = |r: &Run| {
        r.t.iter()
            .zip(&r.rows)
            .find(|(_, row)| (row[0] - 100.0).abs() < 1e-9)
            .map(|(t, _)| *t)
            .unwrap()
    };
    println!(
        "line: front due at {arrival:.4e} s; the far end is at 100 V from {:.4e} s (at grid points from {:.4e} s)",
        first_full(&out),
        first_full(&grid)
    );
    for (t, row) in out.t.iter().zip(&out.rows) {
        // The line keeps the value before and the one after the closing at
        // its place in the step: rows up to the arrival read the first,
        // later ones the second.
        if *t <= arrival {
            assert!(row[0].abs() < 1e-9, "at {t}: {}", row[0]);
        } else if *t >= arrival + h {
            assert!((row[0] - 100.0).abs() < 1e-9, "at {t}: {}", row[0]);
        }
        // The sending end is at 100 V from the first grid point after t_c.
        if *t > tc {
            assert!((row[1] - 100.0).abs() < 1e-9, "at {t}");
        }
    }
    // At grid points the switch closes at 130 us. A travel time of whole
    // steps reads, under 2S-DIRK, the value before an action at a grid point
    // there (the end of the step, which the stages of the next step take
    // the jump from, docs/numerical-method.md): the far end is at 0 at
    // 230 us and complete from the next row, 240 us.
    assert!(first_full(&out) < arrival + h);
    let at = grid
        .t
        .iter()
        .position(|t| (t - (1.3e-4 + tau)).abs() < 1e-12)
        .unwrap();
    assert!(grid.rows[at][0].abs() < 1e-9, "{}", grid.rows[at][0]);
    assert!((first_full(&grid) - (1.3e-4 + tau + h)).abs() < 1e-12);
}

// ---------------------------------------------------------------------------
// Default resistances at high voltage (W271).

fn codes(run: &Run) -> Vec<String> {
    run.stats
        .warnings
        .iter()
        .map(|d| d.code.to_string())
        .collect()
}

#[test]
fn default_resistances_above_the_voltage_of_one_device_give_one_warning() {
    // The six-pulse rectifier at 200 kV and 2 kA (13.6 mH for an overlap of
    // 20 degrees): every diode blocks the peak of the line voltage, 283 kV,
    // far more than one device does (8.5 kV in published data sheets;
    // the warning starts at 10 kV).
    let (v_ll, ls, id) = (200e3, 13.6e-3, 2e3);
    let rd = (3.0 * 2f64.sqrt() / std::f64::consts::PI * v_ll) / id;
    let model = six_pulse(2e-5, 0.03, v_ll, ls, rd, 1.0, id);
    let out = run_with(&model, "interpolated");
    assert_eq!(codes(&out), ["W271"]);
    let w = &out.stats.warnings[0];
    println!("{}\n{}", w.message, w.hint);
    // One warning names all six diodes, with what each blocked and carried.
    assert_eq!(w.path, "D1, D3, D5, D4, D6, D2");
    assert!(w
        .message
        .starts_with("6 elements with default resistances blocked more than 10.000 kV"));
    // The peak of the line voltage less the commutation notches: between
    // 270 and 283 kV; V^2/R_off is then 73 to 80 kW. The load current
    // starts at 2 kA and falls towards 1.94 kA (the load resistance is that
    // of the voltage without the commutation drop of 3 %): a diode carries
    // 1.9 to 2.0 kA, which drops 1.9 to 2.0 V on 1 mohm.
    let d1 = w.message.split("; ").collect::<Vec<_>>().join(" ");
    let number = |text: &str, before: &str, after: &str| -> f64 {
        let a = text
            .find(before)
            .unwrap_or_else(|| panic!("{before} in {text}"))
            + before.len();
        let b = a + text[a..].find(after).unwrap();
        text[a..b].trim().parse().unwrap()
    };
    let blocked = number(
        &d1,
        "D1 (default on_resistance_ohm and off_resistance_ohm blocked ",
        " kV",
    );
    let leak = number(&d1, "V^2/R_off = ", " kW");
    let drop = number(&d1, "R_on I = ", " V)");
    assert!((270.0..283.0).contains(&blocked), "{blocked}");
    assert!(
        (leak - blocked * blocked / 1e3).abs() < 0.01 * leak,
        "{leak}"
    );
    assert!((1.9..2.0).contains(&drop), "{drop}");
    assert!(w.hint.contains("(V_T0 + r_T I)/I") && w.hint.contains("write them in the model"));

    // The same values written in the model are a decision: no warning.
    let mut written = model.clone();
    for c in written["components"].as_array_mut().unwrap() {
        if c["type"] == "diode" {
            c["on_resistance_ohm"] = json!(1e-3);
            c["off_resistance_ohm"] = json!(1e6);
        }
    }
    let quiet = run_with(&written, "interpolated");
    assert!(codes(&quiet).is_empty(), "{:?}", quiet.stats.warnings);
    // The results are the same to the last bit.
    assert_eq!(quiet.rows, out.rows);
    // One resistance left to its default still warns, and says which.
    written["components"][1]
        .as_object_mut()
        .unwrap()
        .remove("on_resistance_ohm");
    let one = run_with(&written, "grid");
    assert_eq!(codes(&one), ["W271"]);
    assert_eq!(one.stats.warnings[0].path, "D1");
    assert!(one.stats.warnings[0]
        .message
        .contains("D1 (default on_resistance_ohm;"));

    // At 400 V the defaults are those of one device: no warning.
    let low = run_with(
        &six_pulse(2e-5, 0.03, 400.0, 1e-3, 10.5, 1.0, 50.0),
        "interpolated",
    );
    assert!(codes(&low).is_empty());
}

#[test]
fn the_examples_do_not_block_more_than_one_device_with_default_resistances() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let model: Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let out = run_model(&model);
            assert!(
                !codes(&out).contains(&"W271".to_string()),
                "{}",
                path.display()
            );
            seen += 1;
        }
    }
    assert!(seen >= 11);
}

#[test]
fn from_format_0_10_on_the_instants_are_interpolated_by_default() {
    // The buck converter without "switching": a model of 0.10 runs as with
    // "interpolated", one of 0.9 as with "grid", to the last bit.
    let bits = |r: &Run| -> (Vec<Vec<u64>>, Vec<(String, u64)>) {
        let rows = r
            .rows
            .iter()
            .map(|row| row.iter().map(|x| x.to_bits()).collect())
            .collect();
        let events = r
            .stats
            .events
            .iter()
            .map(|e| (e.component.clone(), e.time_s.to_bits()))
            .collect();
        (rows, events)
    };
    let base = CCM.model("trapezoidal", 2e-6, 1e-3, [0.0, 0.0]);
    let of = |version: &str, switching: Option<&str>| {
        let mut m = base.clone();
        m["version"] = json!(version);
        if let Some(s) = switching {
            m["simulation"]["switching"] = json!(s);
        }
        run_model(&m)
    };
    let (default_new, interpolated) = (of("0.10", None), of("0.10", Some("interpolated")));
    let (default_old, grid) = (of("0.9", None), of("0.9", Some("grid")));
    assert_eq!(bits(&default_new), bits(&interpolated));
    assert_eq!(bits(&default_old), bits(&grid));
    assert!(default_new.stats.instants_within_steps > 0);
    assert_eq!(default_old.stats.instants_within_steps, 0);
}

/// `components` alone (one part: `sim/split.rs`), or beside a line between
/// two buses (several parts: `sim/each.rs`).
fn run_both_paths(
    method: &str,
    h: f64,
    end: f64,
    components: &Value,
    controls: &Value,
) -> [Run; 2] {
    let outputs = json!([{"type": "branch_current", "component": "D1"}]);
    run_both_paths_with(method, h, end, components, controls, &outputs)
}

/// A line of its own, by which a circuit is divided.
fn line_apart() -> Vec<Value> {
    vec![
        json!({"type": "voltage_source", "name": "EX", "nodes": ["x1", "gnd"], "waveform": {"type": "dc", "value": 1.0}}),
        json!({"type": "bergeron_line", "name": "LX", "nodes": [["x1"], ["x2"]], "length_km": 60.0,
               "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                          "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}),
        json!({"type": "resistor", "name": "RX", "nodes": ["x2", "gnd"], "resistance_ohm": 300.0}),
    ]
}

/// `run_both_paths` with the given outputs.
fn run_both_paths_with(
    method: &str,
    h: f64,
    end: f64,
    components: &Value,
    controls: &Value,
    outputs: &Value,
) -> [Run; 2] {
    [false, true].map(|divided| {
        let mut all = components.as_array().unwrap().clone();
        if divided {
            all.extend(line_apart());
        }
        let out = run_model(&json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                           "switching": "interpolated", "partitioning": "every_line"},
            "components": all, "controls": controls, "outputs": outputs,
        }));
        assert_eq!(out.stats.switching_by_parts, divided);
        out
    })
}

/// Time and current of the only opening of D1.
fn opening_of_d1(out: &Run) -> (f64, f64) {
    let e: Vec<_> = out
        .stats
        .events
        .iter()
        .filter(|e| e.component == "D1" && e.action == "open")
        .collect();
    assert_eq!(e.len(), 1, "{:?}", out.stats.events);
    (e[0].time_s, e[0].interrupted_current_a.unwrap())
}

// The current of an "open" event is that of the last solution kept before the
// instant, not that of a discarded or a trial solution (#315).

#[test]
fn a_current_zero_at_a_grid_point_interrupts_no_current() {
    // 100 V sin(100 pi t) on 10 ohm: the current (10 A at its peak) is zero at
    // 10 ms, grid point 200. The step after it, which is discarded, ends at
    // -10 A sin(100 pi 50 us) = -0.157 A.
    // The gap has 10 ohm of its own: half of these currents.
    let e1 = json!({"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
                    "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}});
    let r1 =
        json!({"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 10.0});
    let fire = json!([{"type": "constant", "name": "g", "value": 1.0}]);
    let elements = [
        (
            json!({"type": "diode", "name": "D1", "nodes": ["n1", "n2"]}),
            json!([]),
        ),
        (
            json!({"type": "thyristor", "name": "D1", "nodes": ["n1", "n2"], "gate": "g"}),
            fire,
        ),
        (
            json!({"type": "nonlinear_resistor", "name": "D1", "nodes": ["n1", "n2"], "sparkover_voltage_v": 50.0,
                   "characteristic": {"type": "table", "voltage_v": [-100.0, 0.0, 100.0], "current_a": [-10.0, 0.0, 10.0]}}),
            json!([]),
        ),
    ];
    for method in ["2s-dirk", "trapezoidal"] {
        for (d1, controls) in &elements {
            let components = json!([e1, d1, r1]);
            for out in run_both_paths(method, 5e-5, 0.011, &components, controls) {
                let (t, i) = opening_of_d1(&out);
                println!("{method} {}: {t:e} s, {i:e} A", d1["type"]);
                assert!((t - 0.01).abs() < 1e-9, "{method}: {t:e}");
                // The threshold of a current zero: 1e-6 of the peak.
                assert!(i.abs() <= 1e-5, "{method} {}: {i:e} A", d1["type"]);
            }
        }
    }
}

#[test]
fn a_current_zero_at_a_corner_within_a_step_interrupts_no_current() {
    // R-L behind a diode: 10 V up to 5 ms, then -v, chosen so that the current
    // is zero at 10.02 ms, where the voltage has a corner (the part of the
    // step ends there).
    let (r, r_on, l, h) = (1.0, 1e-3, 0.01, 5e-5);
    let (t1, tz) = (5e-3, 0.01 + 0.4 * h);
    let decay = |t: f64| (-t * (r + r_on) / l).exp();
    let i1 = 10.0 / (r + r_on) * (1.0 - decay(t1));
    let v = (r + r_on) * i1 * decay(tz - t1) / (1.0 - decay(tz - t1));
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "table",
         "times_s": [0.0, t1, t1 + 1e-12, tz, tz + 3e-3], "values": [10.0, 10.0, -v, -v, -v - 30.0]}},
        {"type": "diode", "name": "D1", "nodes": ["n1", "n2"], "on_resistance_ohm": r_on},
        {"type": "resistor", "name": "R1", "nodes": ["n2", "n3"], "resistance_ohm": r},
        {"type": "inductor", "name": "L1", "nodes": ["n3", "gnd"], "inductance_h": l},
    ]);
    for out in run_both_paths("2s-dirk", h, 0.011, &components, &json!([])) {
        let (t, i) = opening_of_d1(&out);
        println!("{t:e} s, {i:e} A");
        assert!((t - tz).abs() < 1e-9, "{t:e}");
        // The error of the method up to there, beside the threshold.
        assert!(i.abs() <= 1e-5, "{i:e} A");
    }
}

#[test]
fn a_diode_blocked_by_the_second_of_two_gates_at_one_instant_opens_the_current_before_it() {
    // D1 carries i_L(t) + 2 A when S2 cuts the 2 A at 202.5 us; S1 closes
    // 5 ps later, which is the same instant to the solver, and blocks D1. The
    // current before the instant: 10 A (1 - e^(-t / 0.1 ms)) + 2 A.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
        {"type": "voltage_source", "name": "E2", "nodes": ["gnd", "n3"], "waveform": {"type": "dc", "value": 10.0}},
        {"type": "controlled_switch", "name": "S1", "nodes": ["n1", "n2"], "gate": "g1", "on_resistance_ohm": 1e-6},
        {"type": "diode", "name": "D1", "nodes": ["gnd", "n2"], "on_resistance_ohm": 1e-6},
        {"type": "resistor", "name": "R1", "nodes": ["n2", "n4"], "resistance_ohm": 1.0},
        {"type": "inductor", "name": "L1", "nodes": ["n4", "n3"], "inductance_h": 1e-4},
        {"type": "controlled_switch", "name": "S2", "nodes": ["n2", "n5"], "gate": "g2", "on_resistance_ohm": 1e-6},
        {"type": "resistor", "name": "R2", "nodes": ["n5", "n3"], "resistance_ohm": 5.0},
    ]);
    let controls = json!([
        {"type": "constant", "name": "d1", "value": 0.405 + 1e-8},
        {"type": "constant", "name": "d2", "value": 0.405},
        {"type": "triangle_wave", "name": "c", "frequency_hz": 1000.0},
        {"type": "comparator", "name": "g1", "inputs": ["c", "d1"]},
        {"type": "comparator", "name": "g2", "inputs": ["d2", "c"]},
    ]);
    for out in run_both_paths("2s-dirk", 1e-5, 3e-4, &components, &controls) {
        let (t, i) = opening_of_d1(&out);
        let exact = 10.0 * (1.0 - (-t / 1e-4_f64).exp()) + 2.0;
        println!("{t:e} s, {i} A, exact {exact} A");
        assert!((t - 2.025e-4).abs() < 1e-9);
        // The error of 2S-DIRK over the rise, h^2 / tau^2 of 10 A at most.
        assert!((i - exact).abs() < 0.01 * exact, "{i} vs {exact}");
    }
}

#[test]
fn a_voltage_blocked_only_in_a_discarded_part_does_not_count_for_the_default_resistances() {
    // -1 kV on D1 (default resistances) up to 203 us, then a rise to 50 kV at
    // 204.5 us, back to -1 kV at 206 us and up again to 50 kV at 208 us. S1
    // closes at 202.5 us and S2 at 204.5 us; under the trapezoidal rule the
    // part between them commits its first half, where D1 still blocks 11.7 kV,
    // and is discarded because D1 conducts from its voltage zero on (#316). In
    // the solution that is kept D1 blocks 1 kV, far below the 10 kV of W271.
    let smooth = |t: f64, (a, b): (f64, f64), (from, to): (f64, f64)| {
        let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
        from + (to - from) * 0.5 * (1.0 - (std::f64::consts::PI * x).cos())
    };
    let voltage = |us: f64| {
        if us < 204.55 {
            smooth(us, (203.0, 204.5), (-1e3, 5e4))
        } else if us < 206.1 {
            smooth(us, (204.6, 206.0), (5e4, -1e3))
        } else {
            smooth(us, (206.3, 208.0), (-1e3, 5e4))
        }
    };
    let us: Vec<f64> = std::iter::once(0.0)
        .chain((2000..=2100).map(|k| f64::from(k) / 10.0))
        .collect();
    let times: Vec<f64> = us.iter().map(|t| t * 1e-6).collect();
    let values: Vec<f64> = us.iter().map(|t| voltage(*t)).collect();
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": times, "values": values}},
        {"type": "diode", "name": "D1", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 1000.0},
        {"type": "switch", "name": "S1", "nodes": ["a", "c"], "close_time_s": 202.5e-6},
        {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 1e5},
        {"type": "switch", "name": "S2", "nodes": ["a", "d"], "close_time_s": 204.5e-6},
        {"type": "resistor", "name": "R3", "nodes": ["d", "gnd"], "resistance_ohm": 1e5},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            assert!(codes(&out).is_empty(), "{method}: {:?}", out.stats.warnings);
        }
    }
}

#[test]
fn a_current_zero_after_a_discarded_part_that_commits_its_first_half_interrupts_no_current() {
    // 600 V falling to -600 V in 120 us on 10 ohm: the current of D1 is zero
    // at 60 us, a grid point. The gap G sparks over just before 52 us, on its
    // way up to 520 V; the step after that is damped, so the step from 60 us
    // is taken in two halves, and the first is committed (65 us, a reverse
    // current of some ampere) before the step is discarded: the current must
    // come back with it. RC only puts D1 and G into one part.
    let curve = json!({"type": "table", "voltage_v": [-100.0, 0.0, 100.0], "current_a": [-10.0, 0.0, 10.0]});
    let elements = [
        json!({"type": "diode", "name": "D1", "nodes": ["a", "b"], "on_resistance_ohm": 1e-6}),
        json!({"type": "nonlinear_resistor", "name": "D1", "nodes": ["a", "b"],
               "sparkover_voltage_v": 200.0, "characteristic": curve}),
    ];
    for d1 in &elements {
        let components = json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
             "waveform": {"type": "table", "times_s": [0.0, 120e-6], "values": [600.0, -600.0]}},
            d1,
            {"type": "resistor", "name": "RL", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            {"type": "voltage_source", "name": "EG", "nodes": ["g", "gnd"],
             "waveform": {"type": "table", "times_s": [0.0, 52e-6, 1e-3], "values": [0.0, 520.0, 520.0]}},
            {"type": "resistor", "name": "RG", "nodes": ["g", "k"], "resistance_ohm": 1.0},
            {"type": "nonlinear_resistor", "name": "G", "nodes": ["k", "gnd"],
             "sparkover_voltage_v": 519.99948, "characteristic": curve},
            {"type": "resistor", "name": "RC", "nodes": ["a", "g"], "resistance_ohm": 100.0},
        ]);
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_both_paths(method, 1e-5, 8e-5, &components, &json!([])) {
                let (t, i) = opening_of_d1(&out);
                println!("{method} {}: {t:e} s, {i:e} A", d1["type"]);
                assert!((t - 60e-6).abs() < 1e-12, "{method}: {t:e}");
                // 1e-6 of the 60 A at t = 0.
                assert!(i.abs() <= 6e-5, "{method} {}: {i:e} A", d1["type"]);
            }
        }
    }
}

#[test]
fn a_gap_that_a_step_of_the_voltage_clears_interrupts_the_current_before_it() {
    // 300 V behind 10 ohm on a gap of 10 ohm that has sparked over: 15 A. At
    // 52 us, within a step, the voltage steps to -100 V, less than the 200 V
    // of the sparkover: the gap clears and stays open.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "step", "time_s": 52e-6, "before": 300.0, "after": -100.0}},
        {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [-100.0, 0.0, 100.0], "current_a": [-10.0, 0.0, 10.0]}},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 8e-5, &components, &json!([])) {
            let (t, i) = opening_of_d1(&out);
            println!("{method}: {t:e} s, {i} A");
            assert!((t - 52e-6).abs() < 1e-12, "{method}: {t:e}");
            assert!((i - 15.0).abs() < 1e-9, "{method}: {i} A");
        }
    }
}

/// The message of the only W271 of a run.
fn w271(run: &Run) -> String {
    assert_eq!(codes(run), ["W271"], "{:?}", run.stats.warnings);
    run.stats.warnings[0].message.clone()
}

#[test]
fn a_discarded_part_does_not_erase_the_voltage_blocked_before_it() {
    // D1 blocks 12 kV up to 100 us and 1 kV from then on. S1 closes at 202.5
    // us and S2 at 204.5 us; the part between them is discarded for the
    // voltage zero of D1, as in the test above. What D1 blocked before stays:
    // 12 kV over its blocking resistance (1e6 ohm) and 1 kohm.
    let rise = |us: f64| 0.5 * (1.0 - (std::f64::consts::PI * (us - 203.0) / 1.5).cos());
    let fall = |us: f64| 0.5 * (1.0 + (std::f64::consts::PI * (us - 204.6) / 1.4).cos());
    let voltage = |us: f64| match us {
        t if t <= 203.0 => -1e3,
        t if t <= 204.5 => -1e3 + 51e3 * rise(t),
        t if t <= 204.6 => 5e4,
        t if t <= 206.0 => -1e3 + 51e3 * fall(t),
        t if t <= 206.3 => -1e3,
        t if t <= 208.0 => {
            -1e3 + 51e3 * 0.5 * (1.0 - (std::f64::consts::PI * (t - 206.3) / 1.7).cos())
        }
        _ => 5e4,
    };
    let mut times = vec![0.0, 100e-6, 101e-6];
    let mut values = vec![-12e3, -12e3, -1e3];
    for k in 2000..=2100 {
        let us = f64::from(k) / 10.0;
        times.push(us * 1e-6);
        values.push(voltage(us));
    }
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": times, "values": values}},
        {"type": "diode", "name": "D1", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 1000.0},
        {"type": "switch", "name": "S1", "nodes": ["a", "c"], "close_time_s": 202.5e-6},
        {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 1e5},
        {"type": "switch", "name": "S2", "nodes": ["a", "d"], "close_time_s": 204.5e-6},
        {"type": "resistor", "name": "R3", "nodes": ["d", "gnd"], "resistance_ohm": 1e5},
    ]);
    let blocked: f64 = 12.0 * 1e6 / (1e6 + 1e3);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            let message = w271(&out);
            assert!(
                message.contains(&format!("blocked {blocked:.3} kV")),
                "{method}: {message}"
            );
        }
    }
}

#[test]
fn a_current_carried_only_in_a_discarded_part_does_not_count_for_the_default_resistances() {
    // -10 kV up to 203.5 us and 20 kV from 204.5 us on, across T1 and 10 ohm.
    // S1 closes at 202.5 us and the gate of T1 falls at the same instant. The
    // solution that settles the states looks ahead to the forward voltage and
    // closes T1; the part that follows starts with 1 kA in reverse and is
    // discarded (#316). T1 never conducts: it blocks 20 kV and carries nothing.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 203.5e-6, 204.5e-6], "values": [-1e4, -1e4, 2e4]}},
        {"type": "thyristor", "name": "D1", "nodes": ["a", "k"], "gate": "gt"},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        {"type": "controlled_switch", "name": "S1", "nodes": ["a", "c"], "gate": "gs",
         "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6},
        {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 1000.0},
    ]);
    let controls = json!([
        {"type": "constant", "name": "d1", "value": 0.405},
        {"type": "constant", "name": "d2", "value": 0.405 + 1e-8},
        {"type": "triangle_wave", "name": "tri", "frequency_hz": 1000.0},
        {"type": "comparator", "name": "gs", "inputs": ["tri", "d1"]},
        {"type": "comparator", "name": "gt", "inputs": ["d2", "tri"]},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 6e-4, &components, &controls) {
            let message = w271(&out);
            assert!(
                message.contains("blocked 20.000 kV") && message.contains("carried 0.000 A"),
                "{method}: {message}"
            );
        }
    }
}

/// E1 across a thyristor D1 and 10 ohm (with `beside` between k and gnd), and
/// the switch S1 with 10 ohm from the same node: its action at `ts_us` settles
/// the states while the voltage of D1 reverses in the same step. The gate of
/// D1 fires it until `tg_us`.
fn a_switch_beside_a_thyristor(
    wave: (&[f64], &[f64]),
    ts_us: f64,
    tg_us: f64,
    beside: Option<Value>,
) -> [Value; 2] {
    let times: Vec<f64> = wave.0.iter().map(|t| t * 1e-6).collect();
    let mut components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": times, "values": wave.1}},
        {"type": "thyristor", "name": "D1", "nodes": ["a", "k"], "gate": "gt"},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        {"type": "controlled_switch", "name": "S1", "nodes": ["a", "c"], "gate": "gs"},
        {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 10.0},
    ]);
    components.as_array_mut().unwrap().extend(beside);
    // The triangle rises from 0 to 1 in the first 500 us.
    let controls = json!([
        {"type": "constant", "name": "ds", "value": 2000.0 * ts_us * 1e-6},
        {"type": "constant", "name": "dt", "value": 2000.0 * tg_us * 1e-6},
        {"type": "triangle_wave", "name": "tri", "frequency_hz": 1000.0},
        {"type": "comparator", "name": "gs", "inputs": ["tri", "ds"]},
        {"type": "comparator", "name": "gt", "inputs": ["dt", "tri"]},
    ]);
    [components, controls]
}

fn times_of(out: &Run, name: &str, action: &str) -> Vec<f64> {
    let of = |e: &&openkeito_core::SwitchEvent| e.component == name && e.action == action;
    out.stats
        .events
        .iter()
        .filter(of)
        .map(|e| e.time_s)
        .collect()
}

#[test]
fn a_thyristor_is_not_fired_by_a_voltage_that_comes_after_its_gate() {
    // The gate ends before the voltage of D1 turns forward (#318): it never
    // conducts and carries the current of its blocking resistance, 1 Mohm.
    // The solution that settles the states when S1 closes looks ahead to the
    // forward voltage.
    for (wave, ts, tg, peak) in [
        (
            ([0.0, 203.5, 204.5], [-10.0, -10.0, 100.0]),
            202.5,
            203.0,
            100.0,
        ),
        (
            ([0.0, 202.25, 203.69], [-19.0, -19.0, 105.0]),
            201.31,
            202.31,
            105.0,
        ),
    ] {
        let [components, controls] = a_switch_beside_a_thyristor((&wave.0, &wave.1), ts, tg, None);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 5e-6] {
                for out in run_both_paths(method, h, 4e-4, &components, &controls) {
                    assert_eq!(times_of(&out, "D1", "close"), [0.0; 0], "{method} {h}");
                    let i = out.rows.last().unwrap()[0];
                    let leak = peak / (1e6 + 10.0);
                    assert!((i - leak).abs() < 1e-3 * leak, "{method} {h}: {i} A");
                }
            }
        }
    }
}

#[test]
fn a_thyristor_fires_at_the_voltage_zero_and_carries_the_current_beside_a_capacitance() {
    // -20 V up to 203 us, 40 V from 207 us on: with the gate on until 208 us,
    // D1 fires at the zero, 203 + 4/3 us, and carries 40 V / 10 ohm from then
    // on. The time constant of the capacitance over the on-state resistance is
    // far shorter than the step, and its current ends at the corner at 207 us:
    // without the half steps after it the trapezoidal rule rings (5.5 A and
    // 2.5 A in turn with 0.1 uF).
    let wave = ([0.0, 203.0, 207.0], [-20.0, -20.0, 40.0]);
    for capacitance in [1e-8, 1e-7, 1e-6] {
        let beside = json!({"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": capacitance});
        let [components, controls] =
            a_switch_beside_a_thyristor((&wave.0, &wave.1), 202.0, 208.0, Some(beside));
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_both_paths(method, 1e-5, 4e-4, &components, &controls) {
                let closed = times_of(&out, "D1", "close");
                assert_eq!(closed.len(), 1, "{method} {capacitance}: {closed:?}");
                if method == "trapezoidal" {
                    // 2S-DIRK looks ahead to 204.34 us, just past the zero, and
                    // can fire D1 with S1: its first stage finds the voltage
                    // forward too, and nothing contradicts it.
                    let zero = 203e-6 + 4e-6 / 3.0;
                    assert!((closed[0] - zero).abs() < 1e-8, "{}", closed[0]);
                }
                assert_eq!(times_of(&out, "D1", "open"), [0.0; 0]);
                for row in &out.rows[out.rows.len() - 2..] {
                    let i = row[0];
                    assert!((i - 4.0).abs() < 0.04, "{method} {capacitance}: {i} A");
                }
            }
        }
    }
}

#[test]
fn a_gap_below_its_sparkover_voltage_does_not_spark_over_after_a_corner() {
    // A pulse of 1100 V on -200 V, then -800 V for good. The diode holds the
    // pulse at 1100 * 95/252 = 415 V. The circuit has one real pole, so after
    // the pulse |v(b)| stays below the 800 V of the source: the gap, with a
    // higher sparkover voltage, never sparks over. Without the half steps the
    // voltage overshoots after the last corner: in the first circuit under the
    // trapezoidal rule, in the second in the step after that of the corner, in
    // the third under 2S-DIRK.
    for (start, width, vs, capacitance, steps) in [
        (100.0, 1.0, 900.0, 1.8e-9, &[1e-5, 5e-6][..]),
        (103.0, 1.0, 850.0, 20e-9, &[1e-5][..]),
        (103.2, 1.2, 885.0, 4.5e-9, &[1e-5][..]),
    ] {
        let t = [
            0.0,
            start,
            start + 0.2,
            start + 0.2 + width,
            start + 1.2 + width,
        ];
        let components = json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
             "waveform": {"type": "table", "times_s": t.map(|t| t * 1e-6),
                          "values": [-200.0, -200.0, 1100.0, 1100.0, -800.0]}},
            {"type": "resistor", "name": "RS", "nodes": ["s", "b"], "resistance_ohm": 157.0},
            {"type": "capacitor", "name": "CP", "nodes": ["b", "gnd"], "capacitance_f": capacitance},
            {"type": "resistor", "name": "RD", "nodes": ["b", "d"], "resistance_ohm": 95.0},
            {"type": "diode", "name": "D1", "nodes": ["d", "gnd"]},
            {"type": "nonlinear_resistor", "name": "G1", "nodes": ["b", "gnd"], "sparkover_voltage_v": vs,
             "characteristic": {"type": "table", "voltage_v": [400.0, 800.0], "current_a": [10.0, 20.0], "symmetric": true}},
        ]);
        for method in ["trapezoidal", "2s-dirk"] {
            for &h in steps {
                for out in run_both_paths(method, h, 2e-4, &components, &json!([])) {
                    assert_eq!(times_of(&out, "G1", "close"), [0.0; 0], "{method} {h} {vs}");
                }
            }
        }
    }
}

#[test]
fn a_gap_that_sparks_over_at_the_start_of_a_discarded_part_clears_at_the_voltage_zero() {
    // A sine of 23 us across 10 ohm and the gap, in steps of 10 us: the gap
    // sparks over at the grid point 20 us, where the voltage is negative, and
    // the voltage reverses at 24.917 us, within the same step. With the direction
    // of the later voltage the gap would conduct through that zero (#318). The
    // instant is off by the straight line through the values in the step.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "sine", "amplitude": 300.0, "frequency_hz": 1.0 / 23e-6, "phase_deg": -30.0}},
        {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 292.259722,
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    for out in run_both_paths("trapezoidal", 1e-5, 5e-5, &components, &json!([])) {
        let events = &out.stats.events;
        let k = events
            .iter()
            .position(|e| e.action == "close" && (e.time_s - 20e-6).abs() < 1e-9)
            .unwrap();
        assert_eq!(events[k + 1].action, "open");
        assert!(
            (events[k + 1].time_s - 24.917e-6).abs() < 0.5e-6,
            "{events:?}"
        );
    }
}

#[test]
fn a_gap_sparks_over_in_the_direction_of_the_voltage_at_the_action() {
    // S1 puts -240 V through 1 ohm beside 180 V through 1 kohm: at 202.5 us the
    // voltage of the gap jumps from 180 V to beyond -200 V, and it conducts in
    // that direction to the end, with -180 V behind 1 ohm from 204 us on.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 180.0}},
        {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 1000.0},
        {"type": "voltage_source", "name": "E2", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 203.5e-6, 204e-6], "values": [-240.0, -240.0, -180.0]}},
        {"type": "resistor", "name": "R2", "nodes": ["d", "c"], "resistance_ohm": 1.0},
        {"type": "switch", "name": "S1", "nodes": ["b", "c"], "close_time_s": 202.5e-6},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    // The divider of the three conductances; the gap is a line of 10 ohm.
    let end = (180.0 / 1000.0 - 180.0 / 1.001) / (1.0 / 1000.0 + 1.0 / 1.001 + 0.1) / 10.0;
    for method in ["trapezoidal", "2s-dirk"] {
        for h in [1e-5, 5e-6] {
            for out in run_both_paths(method, h, 3e-4, &components, &json!([])) {
                let closed = times_of(&out, "D1", "close");
                assert_eq!(closed.len(), 1, "{method} {h}");
                assert!((closed[0] - 202.5e-6).abs() < 1e-9, "{method} {h}");
                let i = out.rows.last().unwrap()[0];
                assert!(
                    (i - end).abs() < 1e-3 * end.abs(),
                    "{method} {h}: {i} A, not {end}"
                );
            }
        }
    }
}

/// The factor of a mode z' = lambda z over `time`: two backward-Euler half
/// steps ("half steps"), the three stages after a corner ("corner"), or one
/// step of the method. Complex numbers as (re, im); `w` is lambda / j, for a
/// mode without damping.
fn mode_factor(kind: &str, w: f64, time: f64) -> (f64, f64) {
    let mul = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
    let inv = |a: (f64, f64)| {
        let d = a.0 * a.0 + a.1 * a.1;
        (a.0 / d, -a.1 / d)
    };
    let x = w * time;
    if kind == "half steps" {
        let half = inv((1.0, -x / 2.0));
        mul(half, half)
    } else if kind == "corner" {
        // Order 2, three equal coefficients and zero at infinity leave
        // R(z) = (1 + (1 - 3 g) z + (1/2 - 3 g + 3 g^2) z^2) / (1 - g z)^3.
        let g = 0.185_547_626_761_475_7;
        let stage = inv((1.0, -g * x));
        let top = (
            1.0 - (0.5 - 3.0 * g + 3.0 * g * g) * x * x,
            (1.0 - 3.0 * g) * x,
        );
        mul(top, mul(stage, mul(stage, stage)))
    } else if kind == "trapezoidal" {
        mul((1.0, x / 2.0), inv((1.0, -x / 2.0)))
    } else {
        // R(z) = (1 + (1 - 2 g) z) / (1 - g z)^2 with g = 1 - 1/sqrt(2).
        let g = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
        let stage = inv((1.0, -g * x));
        mul((1.0, (1.0 - 2.0 * g) * x), mul(stage, stage))
    }
}

#[test]
fn the_half_steps_after_a_corner_last_to_the_end_of_the_step_or_of_the_next_one() {
    // A diode from a source that goes from -20 V at 203 us to 40 V at 207 us,
    // and a switch that closes at 202 us beside it: the settling at 202 us
    // looks ahead to the forward voltage and is taken again, the corner at
    // 203 us starts the half steps, the diode closes at the zero, 203 + 4/3 us.
    // In the same matrix, through 1 Gohm, a 5 kHz resonance without damping:
    // every kind of step multiplies v + j Z i by its stability function, so
    // the resonance after the event counts the kinds of step. Under 2S-DIRK
    // the half steps last to the end of the step; under the trapezoidal rule
    // the parts that start within two steps of a corner take the three stages
    // in their place, except after an action.
    let (h, f, l) = (1e-5, 5000.0, 1e-3);
    let w = 2.0 * std::f64::consts::PI * f;
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 203e-6, 207e-6], "values": [-20.0, -20.0, 40.0]}},
        {"type": "diode", "name": "D1", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        {"type": "switch", "name": "S1", "nodes": ["a", "c"], "close_time_s": 202e-6},
        {"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RT", "nodes": ["k", "t"], "resistance_ohm": 1e9},
        {"type": "inductor", "name": "LT", "nodes": ["t", "gnd"], "inductance_h": l},
        {"type": "capacitor", "name": "CT", "nodes": ["t", "gnd"], "capacitance_f": 1.0 / (w * w * l), "initial_voltage_v": 1.0},
    ]);
    let outputs = json!([
        {"type": "branch_current", "component": "D1"},
        {"type": "node_voltage", "node": "t"},
        {"type": "branch_current", "component": "LT"},
    ]);
    let zero = 203e-6 + 4e-6 / 3.0;
    for method in ["trapezoidal", "2s-dirk"] {
        // The ends of the parts from 200 us on, and how they are solved. The
        // parts after 202 us and after the zero follow an action (that of
        // 202 us opened a diode, so 2S-DIRK takes half steps too).
        let of = |trapezoidal: &'static str, dirk: &'static str| {
            if method == "trapezoidal" {
                trapezoidal
            } else {
                dirk
            }
        };
        let parts = [
            (202e-6, method),
            (203e-6, "half steps"),
            (zero, of("corner", "half steps")),
            (207e-6, "half steps"),
            (210e-6, of("corner", "half steps")),
            (220e-6, of("corner", method)),
            (230e-6, of("corner", method)),
            (240e-6, method),
        ];
        let (mut start, mut factor) = (200e-6, (1.0, 0.0));
        for (end, kind) in parts {
            let r = mode_factor(kind, w, end - start);
            factor = (
                factor.0 * r.0 - factor.1 * r.1,
                factor.0 * r.1 + factor.1 * r.0,
            );
            start = end;
        }
        for out in run_both_paths_with(method, h, 3e-4, &components, &json!([]), &outputs) {
            let closed = times_of(&out, "D1", "close");
            assert_eq!(closed.len(), 1, "{method}: {closed:?}");
            assert!((closed[0] - zero).abs() < 1e-8, "{method}: {}", closed[0]);
            let z = |k: usize| (out.rows[k][1], w * l * out.rows[k][2]);
            let (a, b) = (z(20), z(24));
            let expected = (
                a.0 * factor.0 - a.1 * factor.1,
                a.0 * factor.1 + a.1 * factor.0,
            );
            // One step more or less of the three stages is off by 2e-3, half
            // steps in their place, or one step more or less of them, by more
            // than 1e-2. How the 1 us before the corner is taken makes 2.5e-4
            // and is not what this test holds.
            let off = (b.0 - expected.0).hypot(b.1 - expected.1);
            assert!(off < 1e-3, "{method}: {b:?}, not {expected:?}");
        }
    }
}

#[test]
fn a_diode_that_the_settling_opened_again_closes_at_the_voltage_zero() {
    // -60 V up to 208 us, 2 V at 211 us, -100 V from 214 us on, across D1 and
    // 10 ohm beside 10 nF. D1 closes at the zero, 208 + 3 * 60/62 us, and opens
    // at the corner at 213 us, where the current of the capacitance outgrows
    // the 0.2 A of the resistance. The settling at the zero looks ahead to the
    // reverse voltage at the end of the step. If what the start of the next
    // part contradicts were not kept closed until time moves on (ADR 0016,
    // decision 2), D1 would open and close in turn at the zero until W270, and
    // the conduction would be missed.
    let wave = (
        [0.0, 208.0, 211.0, 213.0, 214.0],
        [-60.0, -60.0, 2.0, 2.0, -100.0],
    );
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": wave.0.map(|t| t * 1e-6), "values": wave.1}},
        {"type": "diode", "name": "D1", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R1", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 1e-8},
    ]);
    let zero = 208e-6 + 3e-6 * 60.0 / 62.0;
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 2.6e-4, &components, &json!([])) {
            let closed = times_of(&out, "D1", "close");
            assert_eq!(closed.len(), 1, "{method}: {closed:?}");
            assert!((closed[0] - zero).abs() < 1e-8, "{method}: {}", closed[0]);
            let opened = times_of(&out, "D1", "open");
            assert_eq!(opened.len(), 1, "{method}: {opened:?}");
            // Off by the straight line through the values in the part.
            assert!((opened[0] - 213e-6).abs() < 5e-8, "{method}: {}", opened[0]);
        }
    }
}

#[test]
fn a_second_settling_at_an_instant_takes_the_sources_at_the_instant() {
    // D0 holds k at the source over 10 ohm, D1 charges 1 uF beside 10 ohm from
    // it. The source falls from 100 V to 97 V within 0.1 us at 201.3 us: D1
    // opens, the capacitance discharges with 10 us, and D1 closes when its
    // voltage has come down to 97 V. The source falls to 30 V at 202.4 us, and
    // D1 opens again. The settling at the closing looks ahead to the 30 V; if
    // the one that follows it at the same instant did so too (ADR 0016,
    // decision 1), D1 would stay open to the end, with W270.
    let wave = (
        [0.0, 201.3, 201.4, 202.4, 202.5],
        [100.0, 100.0, 97.0, 97.0, 30.0],
    );
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": wave.0.map(|t| t * 1e-6), "values": wave.1}},
        {"type": "diode", "name": "D0", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R0", "nodes": ["k", "gnd"], "resistance_ohm": 10.0},
        {"type": "diode", "name": "D1", "nodes": ["k", "m"]},
        {"type": "resistor", "name": "R1", "nodes": ["m", "gnd"], "resistance_ohm": 10.0},
        {"type": "capacitor", "name": "C1", "nodes": ["m", "gnd"], "capacitance_f": 1e-6},
    ]);
    let again = 201.3e-6 + 10e-6 * (100.0f64 / 97.0).ln();
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 2.1e-4, &components, &json!([])) {
            // The steady state closes D1 at t = 0.
            for (action, expected) in [("close", [0.0, again]), ("open", [201.3e-6, 202.4e-6])] {
                let times = times_of(&out, "D1", action);
                assert_eq!(times.len(), 2, "{method} {action}: {times:?}");
                for (t, e) in times.iter().zip(expected) {
                    assert!((t - e).abs() < 5e-8, "{method} {action}: {times:?}");
                }
            }
        }
    }
}

#[test]
fn the_zero_of_an_element_settled_again_is_placed_from_its_value_at_the_instant() {
    // 300 V at 40 kHz across 10 ohm and a gap of 200 V, in steps of 10 us: the
    // current of the gap is zero at every 12.5 us, and the gap sparks over
    // again asin(200/300) after it. The look-ahead at a zero sparks the gap over
    // at once, the part that follows contradicts it, and the gap is held open
    // for the instant. Its voltage is then beyond 200 V both at the first stage
    // and at the end, and the line through the two reaches 200 V before the
    // part starts: placed without the value at the instant (ADR 0016), the
    // sparkover falls on the zero again, until W270, and the first zero is
    // missed.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "sine", "amplitude": 300.0, "frequency_hz": 40e3}},
        {"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    let rise = (200.0f64 / 300.0).asin() / (2.0 * std::f64::consts::PI * 40e3);
    for out in run_both_paths("2s-dirk", 1e-5, 4e-5, &components, &json!([])) {
        let opened = times_of(&out, "D1", "open");
        assert_eq!(opened.len(), 3, "{opened:?}");
        for (t, e) in opened.iter().zip([12.5e-6, 25e-6, 37.5e-6]) {
            assert!((t - e).abs() < 5e-8, "{opened:?}");
        }
        // The first sparkover is taken at t = 0, which looks ahead.
        let closed = times_of(&out, "D1", "close");
        assert_eq!(closed.len(), 3, "{closed:?}");
        for (t, e) in closed[1..].iter().zip([12.5e-6 + rise, 25e-6 + rise]) {
            assert!((t - e).abs() < 3e-7, "{closed:?}");
        }
    }
}

#[test]
fn an_element_that_was_not_settled_again_keeps_its_own_zero() {
    // 3.5 V up to 20 ns before the grid point at 200 us, then a line to -1.4 V
    // over 0.1 us. D0 feeds 19 ohm and, through D1, 0.43 uF beside 10 ohm. At
    // the corner the capacitance would give 21 A back, and D1 opens. D0 goes on
    // carrying the current of the 19 ohm until the source is zero, 0.1 us *
    // 3.5 / 4.9 later. The part that is discarded at the corner tells nothing of
    // D0: if its crossing were placed from its value in the solution that
    // settled D1 (ADR 0016 keeps that to the pinned elements), D0 would open
    // near the corner too, with W270.
    let corner = 199.98e-6;
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, corner, corner + 1e-7], "values": [3.5, 3.5, -1.4]}},
        {"type": "diode", "name": "D0", "nodes": ["a", "k"]},
        {"type": "resistor", "name": "R0", "nodes": ["k", "gnd"], "resistance_ohm": 19.0},
        {"type": "diode", "name": "D1", "nodes": ["k", "m"]},
        {"type": "resistor", "name": "R1", "nodes": ["m", "gnd"], "resistance_ohm": 10.0},
        {"type": "capacitor", "name": "C1", "nodes": ["m", "gnd"], "capacitance_f": 4.3e-7},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 2.1e-4, &components, &json!([])) {
            for (name, expected) in [("D1", corner), ("D0", corner + 1e-7 * 3.5 / 4.9)] {
                let opened = times_of(&out, name, "open");
                assert_eq!(opened.len(), 1, "{method} {name}: {opened:?}");
                assert!(
                    (opened[0] - expected).abs() < 5e-9,
                    "{method} {name}: {opened:?}"
                );
            }
        }
    }
}

/// `components` with switching at grid points and with exact instants, each
/// undivided and divided (`run_both_paths`).
fn run_all_ways(method: &str, h: f64, end: f64, components: &Value) -> Vec<Run> {
    let mut all = Vec::from(run_both_paths(method, h, end, components, &json!([])));
    for divided in [false, true] {
        let mut components = components.as_array().unwrap().clone();
        if divided {
            components.extend(line_apart());
        }
        let out = run_model(&json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": h, "end_time_s": end, "method": method,
                           "switching": "grid", "partitioning": "every_line"},
            "components": components,
            "outputs": [{"type": "branch_current", "component": "D1"}],
        }));
        assert_eq!(out.stats.switching_by_parts, divided);
        all.push(out);
    }
    all
}

/// A gap of `sparkover` volts with a line of 1 ohm.
fn gap(name: &str, a: &str, b: &str, sparkover: f64) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b], "sparkover_voltage_v": sparkover,
           "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0], "symmetric": true}})
}

/// S1 puts `volts` behind `ohms` on bus b at 202 us, with 1 kohm and `beside`.
fn put_on_bus(volts: f64, ohms: f64, beside: &[Value]) -> Value {
    let mut all = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["d", "gnd"], "waveform": {"type": "dc", "value": volts}}),
        json!({"type": "resistor", "name": "R1", "nodes": ["d", "c"], "resistance_ohm": ohms}),
        json!({"type": "switch", "name": "S1", "nodes": ["c", "b"], "close_time_s": 202e-6}),
        json!({"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0}),
    ];
    all.extend(beside.iter().cloned());
    json!(all)
}

fn dc(name: &str, node: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"], "waveform": {"type": "dc", "value": volts}})
}

#[test]
fn a_gap_beside_a_diode_that_clamps_its_bus_stays_open() {
    // 300 V behind 1 ohm on a bus that a diode holds at 100 V: the gap of 200 V
    // never sees its sparkover voltage. Nothing stores energy, so the states
    // before the diode conducts give 300 V to the gap, too (#359). Then the
    // same with the signs the other way round.
    for sign in [1.0, -1.0] {
        let nodes = if sign > 0.0 { ["b", "x"] } else { ["x", "b"] };
        let beside = [
            json!({"type": "diode", "name": "DC", "nodes": nodes}),
            dc("EX2", "x", sign * 100.0),
            gap("D1", "b", "gnd", 200.0),
        ];
        let components = put_on_bus(sign * 300.0, 1.0, &beside);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 1e-6] {
                for out in run_all_ways(method, h, 3e-4, &components) {
                    assert_eq!(times_of(&out, "DC", "close").len(), 1, "{method} {h}");
                    assert_eq!(times_of(&out, "D1", "close"), [0.0; 0], "{method} {h}");
                }
            }
        }
    }
}

#[test]
fn a_gap_sparks_over_that_the_diode_beside_it_does_not_protect() {
    // As above with the diode at 250 V: the bus passes the 200 V of the gap.
    // 300 V across 1 ohm and the 1 ohm of the gap: the diode carries nothing.
    let beside = [
        json!({"type": "diode", "name": "DC", "nodes": ["b", "x"]}),
        dc("EX2", "x", 250.0),
        gap("D1", "b", "gnd", 200.0),
    ];
    let components = put_on_bus(300.0, 1.0, &beside);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_all_ways(method, 1e-5, 3e-4, &components) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            let i = out.rows.last().unwrap()[0];
            assert!((i - 150.0).abs() < 0.2, "{method}: {i} A");
        }
    }
}

#[test]
fn of_two_gaps_side_by_side_the_one_reached_first_protects_the_other() {
    // 300 V behind 10 ohm. D1 (200 V) is reached before G2 (250 V), and takes
    // the bus down to 27 V. In the second pair G2 stands against -900 V behind
    // 50 ohm: its 1000 V are reached at 100 V of the bus, before the 200 V of
    // D1, although 1200 V are nearer to 1000 V than 300 V to 200 V; the bus
    // stays at 102 V then.
    let bias = [
        dc("EN", "n0", -900.0),
        json!({"type": "resistor", "name": "RN", "nodes": ["n0", "n"], "resistance_ohm": 50.0}),
    ];
    let plain = [gap("G2", "b", "gnd", 250.0), gap("D1", "b", "gnd", 200.0)];
    let mut biased = bias.to_vec();
    biased.extend([gap("D1", "b", "gnd", 200.0), gap("G2", "b", "n", 1000.0)]);
    for (beside, first, second) in [(&plain[..], "D1", "G2"), (&biased[..], "G2", "D1")] {
        let components = put_on_bus(300.0, 10.0, beside);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 1e-6] {
                for out in run_all_ways(method, h, 3e-4, &components) {
                    assert_eq!(times_of(&out, first, "close").len(), 1, "{method} {h}");
                    assert_eq!(times_of(&out, second, "close"), [0.0; 0], "{method} {h}");
                }
            }
        }
    }
}

#[test]
fn of_two_gaps_passed_in_one_step_the_first_protects_the_other() {
    // The source rises from 0 V to 300 V in one step. With switching at grid
    // points both gaps are found beyond their voltages at its end.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 2e-4, 2.1e-4], "values": [0.0, 0.0, 300.0]}},
        {"type": "resistor", "name": "R1", "nodes": ["d", "b"], "resistance_ohm": 10.0},
        gap("G2", "b", "gnd", 250.0),
        gap("D1", "b", "gnd", 200.0),
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_all_ways(method, 1e-5, 3e-4, &components) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            assert_eq!(times_of(&out, "G2", "close"), [0.0; 0], "{method}");
        }
    }
}

#[test]
fn of_two_gaps_reached_at_one_instant_but_for_rounding_the_first_protects_the_other() {
    // As above, but 200 V and 200.0001 V: 3 ps apart, one instant for the
    // placement within the step.
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 2e-4, 2.1e-4], "values": [0.0, 0.0, 300.0]}},
        {"type": "resistor", "name": "R1", "nodes": ["d", "b"], "resistance_ohm": 10.0},
        gap("G2", "b", "gnd", 200.0001),
        gap("D1", "b", "gnd", 200.0),
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            assert_eq!(times_of(&out, "G2", "close"), [0.0; 0], "{method}");
        }
    }
}

#[test]
fn a_gap_sparks_over_before_the_diode_has_charged_the_capacitor_behind_it() {
    // S1 puts 250 V behind 1 ohm and a diode on 0.1 uF, S2 at the same instant
    // 300 V behind 10 ohm on D1 (200 V) to the same capacitor. Its voltage does
    // not jump, so D1 has 300 V however fast the diode charges it (0.1 us, a
    // hundredth of the step): it sparks over and feeds the 100 ohm there,
    // 300 V across 111 ohm, and the diode blocks.
    let components = json!([
        dc("E1", "d1", 250.0),
        {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": 202e-6},
        {"type": "resistor", "name": "R1", "nodes": ["c1", "a"], "resistance_ohm": 1.0},
        {"type": "resistor", "name": "RA", "nodes": ["a", "gnd"], "resistance_ohm": 1e6},
        {"type": "diode", "name": "DC", "nodes": ["a", "k"]},
        {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 1e-7},
        {"type": "resistor", "name": "RL", "nodes": ["k", "gnd"], "resistance_ohm": 100.0},
        dc("E2", "d2", 300.0),
        {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": 202e-6},
        {"type": "resistor", "name": "R2", "nodes": ["c2", "e"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 1e6},
        gap("D1", "e", "k", 200.0),
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for h in [1e-5, 1e-6] {
            for out in run_all_ways(method, h, 3e-4, &components) {
                assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method} {h}");
                let i = out.rows.last().unwrap()[0];
                assert!((i - 300.0 / 111.0).abs() < 1e-3, "{method} {h}: {i} A");
            }
        }
    }
}

#[test]
fn an_order_without_states_that_hold_gives_way_to_all_at_once() {
    // 153 V behind 2.74 ohm on bus a with a source of -0.53 S: without the gap
    // GA the bus is at -330 V, and the diode to bus b blocks; with GA (5 ohm)
    // it is far above zero, and the diode conducts. While the gaps wait for the
    // diode it goes back and forth, so no states hold. All at once they do:
    // both gaps and the diode conduct. At the start of the run and at a closing.
    let mut components = json!([
        dc("E1", "s0", 153.0),
        {"type": "switch", "name": "S1", "nodes": ["s0", "s"], "close_time_s": 0.0},
        {"type": "resistor", "name": "R1", "nodes": ["s", "a"], "resistance_ohm": 2.74},
        {"type": "resistor", "name": "RA", "nodes": ["a", "gnd"], "resistance_ohm": 31e3},
        {"type": "vccs", "name": "G1", "control": ["a", "gnd"], "output": ["a", "gnd"], "transconductance_s": -0.532},
        {"type": "diode", "name": "D1", "nodes": ["b", "a"]},
        {"type": "resistor", "name": "RB", "nodes": ["b", "gnd"], "resistance_ohm": 17e3},
        {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["b", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [0.83, 1.41, 1.75, 44.4], "current_a": [0.869, 0.879, 0.8805, 2.22], "symmetric": true}},
        {"type": "nonlinear_resistor", "name": "GB", "nodes": ["b", "gnd"], "sparkover_voltage_v": 37.7,
         "characteristic": {"type": "table", "voltage_v": [59.7, 119.4], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "nonlinear_resistor", "name": "GA", "nodes": ["a", "gnd"], "sparkover_voltage_v": 105.0,
         "characteristic": {"type": "table", "voltage_v": [50.0, 100.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    for closing in [0.0, 5.2e-5] {
        components[1]["close_time_s"] = json!(closing);
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_all_ways(method, 1e-5, 1e-4, &components) {
                for name in ["GA", "GB"] {
                    assert_eq!(times_of(&out, name, "close").len(), 1, "{method} {name}");
                }
            }
        }
    }
}

#[test]
fn a_gap_that_takes_the_voltage_of_the_one_before_it_sparks_over_too() {
    // Two gaps of 150 V in series with 2 kohm and 1 kohm beside them share 300 V
    // as 200 V and 100 V; when the first has sparked over the second has 300 V.
    // The two of 150 V side by side with it act together, neither before the
    // other: both spark over.
    let grading = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let series = [
        grading("RA", "b", "m", 2000.0),
        grading("RB", "m", "gnd", 1000.0),
        gap("G2", "m", "gnd", 150.0),
        gap("D1", "b", "m", 150.0),
    ];
    let twins = [gap("G2", "b", "gnd", 150.0), gap("D1", "gnd", "b", 150.0)];
    for beside in [&series[..], &twins[..]] {
        let components = put_on_bus(300.0, 1.0, beside);
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_all_ways(method, 1e-5, 3e-4, &components) {
                for name in ["D1", "G2"] {
                    let closed = times_of(&out, name, "close");
                    assert_eq!(closed.len(), 1, "{method} {name}");
                    assert!((closed[0] - 2.1e-4).abs() < 1.1e-5, "{closed:?}");
                }
            }
        }
    }
}

#[test]
fn a_gap_beyond_its_sparkover_voltage_at_a_grid_point_does_not_lose_it_to_what_acts_elsewhere() {
    // 300 V at the grid point 200 us and 0 V 2 us later, on D1 (200 V): it sparks
    // over, whatever acts at the same grid point in a circuit that 1 Mohm alone
    // connects with it: a diode that starts to conduct, or a gap reached earlier.
    let wave = |name: &str, node: &str, times: &[f64], volts: &[f64]| {
        let times: Vec<f64> = times.iter().map(|t| t * 1e-6).collect();
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
               "waveform": {"type": "table", "times_s": times, "values": volts}})
    };
    let ohms = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let own = [
        wave(
            "E1",
            "a",
            &[0.0, 192.0, 200.0, 202.0],
            &[0.0, 0.0, 300.0, 0.0],
        ),
        ohms("R1", "a", "b", 10.0),
        ohms("R2", "b", "gnd", 1e4),
        ohms("RW", "b", "e", 1e6),
        gap("D1", "b", "gnd", 200.0),
    ];
    let diode = [
        wave("E2", "c", &[0.0, 192.0, 200.0], &[-50.0, -50.0, 50.0]),
        json!({"type": "diode", "name": "D2", "nodes": ["c", "e"]}),
        ohms("R3", "e", "gnd", 10.0),
    ];
    let other = [
        wave("E2", "c", &[0.0, 191.0, 200.0], &[0.0, 0.0, 900.0]),
        ohms("R4", "c", "e", 10.0),
        ohms("R3", "e", "gnd", 1e4),
        gap("G2", "e", "gnd", 200.0),
    ];
    for beside in [&diode[..], &other[..]] {
        let components = json!([&own[..], beside].concat());
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_all_ways(method, 1e-5, 3e-4, &components) {
                assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            }
        }
    }
}

#[test]
fn shorter_trial_steps_give_back_the_direction_of_a_gap() {
    // D1 (260 V, 7 ohm) sparks over at the closing and leaves b1 at 222 V; G2
    // (165 V) behind 34 ohm and 11 nF is reached 2.2 us later (170 V in the end),
    // and the same with the signs the other way round. The diode carries nothing,
    // and G3 (480 V) waits and is not reached: the shorter trial steps that ask it
    // must leave D1 conducting in its own direction.
    let ohm = |name: &str, nodes: [&str; 2], sparkover: f64, r: f64| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": nodes, "sparkover_voltage_v": sparkover,
               "characteristic": {"type": "table", "voltage_v": [10.0 * r, 20.0 * r], "current_a": [10.0, 20.0], "symmetric": true}})
    };
    for sign in [1.0, -1.0] {
        let components = json!([
            dc("E1", "s", sign * 540.0),
            {"type": "switch", "name": "S1", "nodes": ["s", "c"], "close_time_s": 1e-4},
            {"type": "resistor", "name": "R1", "nodes": ["c", "b1"], "resistance_ohm": 10.0},
            ohm("D1", ["b1", "gnd"], 260.0, 7.0),
            {"type": "resistor", "name": "R2", "nodes": ["b1", "b2"], "resistance_ohm": 34.0},
            {"type": "resistor", "name": "R3", "nodes": ["b2", "gnd"], "resistance_ohm": 110.0},
            {"type": "capacitor", "name": "C1", "nodes": ["b2", "gnd"], "capacitance_f": 1.1e-8},
            ohm("G2", ["b2", "gnd"], 165.0, 0.12),
            ohm("G3", ["b2", "gnd"], 480.0, 1.2),
            {"type": "diode", "name": "DC", "nodes": ["q", "b1"]},
            dc("EQ", "q", -270.0),
        ]);
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_both_paths(method, 1e-5, 1.5e-4, &components, &json!([])) {
                let closed = times_of(&out, "G2", "close");
                assert_eq!(closed.len(), 1, "{method} {sign}");
                assert!(
                    (closed[0] - 1.022e-4).abs() < 3e-6,
                    "{method} {sign}: {closed:?}"
                );
            }
        }
    }
}

#[test]
fn a_shorter_trial_step_that_fails_gives_back_the_states_before_it() {
    // At the closing of S1, D2 clamps bus a and G1 (20 V) waits; asked again
    // with shorter trial steps, the two sources of the other bus leave no states
    // that hold. The run goes on with those found before, in which D1 conducts
    // and G1 is open, as with a step of 20 ns.
    let components = json!([
        dc("E1", "s", 30.0),
        {"type": "resistor", "name": "R1", "nodes": ["s", "c"], "resistance_ohm": 3.0},
        {"type": "switch", "name": "S1", "nodes": ["c", "a"], "close_time_s": 1.006e-4},
        {"type": "diode", "name": "D2", "nodes": ["a", "gnd"]},
        {"type": "voltage_source", "name": "E2", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 1.006e-4, 1.012e-4], "values": [-300.0, -300.0, 200.0]}},
        {"type": "resistor", "name": "R2", "nodes": ["d", "b"], "resistance_ohm": 4.1},
        {"type": "diode", "name": "D1", "nodes": ["b", "a"]},
        {"type": "vccs", "name": "GA", "control": ["b", "gnd"], "output": ["a", "gnd"], "transconductance_s": 0.2},
        {"type": "vccs", "name": "GB", "control": ["a", "gnd"], "output": ["b", "gnd"], "transconductance_s": 0.45},
        {"type": "nonlinear_resistor", "name": "G1", "nodes": ["a", "gnd"], "sparkover_voltage_v": 20.0,
         "characteristic": {"type": "table", "voltage_v": [20.0, 30.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            assert_eq!(times_of(&out, "G1", "close"), [0.0; 0], "{method}");
        }
    }
}

/// Two circuits as in `a_gap_sparks_over_before_the_diode_has_charged_the_capacitor_behind_it`,
/// D1 beside `farads[0]` and G2 beside `farads[1]`, tied by `tie` ohm alone.
fn two_gaps_behind_capacitors(farads: [f64; 2], tie: f64) -> Value {
    let mut all = vec![
        json!({"type": "resistor", "name": "RW", "nodes": ["k0", "k1"], "resistance_ohm": tie}),
    ];
    for (i, name) in ["D1", "G2"].into_iter().enumerate() {
        let n = |node: &str| format!("{node}{i}");
        let ohms = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": n(name), "nodes": [a, b], "resistance_ohm": ohms});
        let closing = |name: &str, a: &str, b: &str| json!({"type": "switch", "name": n(name), "nodes": [n(a), n(b)], "close_time_s": 202e-6});
        all.extend([
            dc(&n("E1"), &n("d1"), 250.0),
            closing("S1", "d1", "c1"),
            ohms("R1", &n("c1"), &n("a"), 1.0),
            ohms("RA", &n("a"), "gnd", 1e6),
            json!({"type": "diode", "name": n("DC"), "nodes": [n("a"), n("k")]}),
            json!({"type": "capacitor", "name": n("C1"), "nodes": [n("k"), "gnd"], "capacitance_f": farads[i]}),
            ohms("RL", &n("k"), "gnd", 100.0),
            dc(&n("E2"), &n("d2"), 300.0),
            closing("S2", "d2", "c2"),
            ohms("R2", &n("c2"), &n("e"), 10.0),
            ohms("RE", &n("e"), "gnd", 1e6),
            gap(name, &n("e"), &n("k"), 200.0),
        ]);
    }
    json!(all)
}

#[test]
fn a_gap_that_sparks_over_does_not_end_the_search_for_the_others() {
    // At the closing both capacitors are at 0 V, so each gap (200 V) has the
    // 300 V of its source, whatever the capacitors are. The smaller one is
    // charged ten or twenty times faster, so its gap is found with a shorter
    // trial step than the other. 1 Mohm or 10 ohm between the circuits.
    for (farads, tie) in [
        ([1e-7, 1e-8], 1e6),
        ([1e-8, 1e-7], 1e6),
        ([1e-7, 1e-8], 10.0),
        ([2e-6, 1e-7], 1e6),
    ] {
        let components = two_gaps_behind_capacitors(farads, tie);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 1e-6] {
                for out in run_all_ways(method, h, 2.6e-4, &components) {
                    for name in ["D1", "G2"] {
                        let closed = times_of(&out, name, "close");
                        assert_eq!(closed.len(), 1, "{method} {h} {farads:?} {tie}: {name}");
                        assert!((closed[0] - 2.02e-4).abs() < h, "{method} {h}: {closed:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_shorter_trial_step_does_not_take_back_a_sparkover_found_before() {
    // The source of D1 (200 V) passes from -200 V to 240 V in 90 ns after the
    // closing. The capacitor behind D1 is at 14 V then (200 V behind 6 ohm,
    // 0.2 uF), so D1 is passed. G2 (320 V) has the 370 V of its source only
    // until its capacitor is charged (0.4 ohm, 0.1 uF: 40 ns), so it is found
    // with a shorter trial step, at whose end the source of D1 is still negative.
    let components = json!([
        dc("E1", "d1", 200.0),
        {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R1", "nodes": ["c1", "a1"], "resistance_ohm": 6.0},
        {"type": "diode", "name": "DA", "nodes": ["a1", "k1"]},
        {"type": "capacitor", "name": "C1", "nodes": ["k1", "gnd"], "capacitance_f": 2e-7},
        {"type": "voltage_source", "name": "E2", "nodes": ["d2", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 2e-4, 2.0009e-4], "values": [-200.0, -200.0, 240.0]}},
        {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R2", "nodes": ["c2", "e1"], "resistance_ohm": 9.0},
        {"type": "resistor", "name": "RE", "nodes": ["e1", "gnd"], "resistance_ohm": 1000.0},
        gap("D1", "e1", "k1", 200.0),
        dc("E3", "d3", 100.0),
        {"type": "switch", "name": "S3", "nodes": ["d3", "c3"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R3", "nodes": ["c3", "a2"], "resistance_ohm": 0.4},
        {"type": "diode", "name": "DB", "nodes": ["a2", "k2"]},
        {"type": "capacitor", "name": "C2", "nodes": ["k2", "gnd"], "capacitance_f": 1e-7},
        dc("E4", "d4", 370.0),
        {"type": "switch", "name": "S4", "nodes": ["d4", "c4"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R4", "nodes": ["c4", "e2"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RF", "nodes": ["e2", "gnd"], "resistance_ohm": 3e5},
        gap("G2", "e2", "k2", 320.0),
        {"type": "resistor", "name": "RW", "nodes": ["k1", "k2"], "resistance_ohm": 6e4},
    ]);
    for out in run_all_ways("2s-dirk", 1e-5, 2.3e-4, &components) {
        for name in ["D1", "G2"] {
            assert_eq!(times_of(&out, name, "close").len(), 1, "{name}");
        }
    }
}

#[test]
fn a_gap_that_opens_within_the_settling_gives_way_to_all_at_once_too() {
    // All gaps conduct when the settling begins, and one that opens in it has to
    // wait. The vccs gives energy to the circuit: in that order no states hold,
    // and all at once they do.
    let components = json!([
        {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform": {"type": "dc", "value": 496.0}},
        {"type": "switch", "name": "S", "nodes": ["s", "t"], "close_time_s": 4.2e-05},
        {"type": "resistor", "name": "R", "nodes": ["t", "n0"], "resistance_ohm": 0.59},
        {"type": "resistor", "name": "RT1", "nodes": ["n0", "n1"], "resistance_ohm": 3.51},
        {"type": "resistor", "name": "RG1", "nodes": ["n1", "gnd"], "resistance_ohm": 25500.0},
        {"type": "resistor", "name": "RT2", "nodes": ["n0", "n2"], "resistance_ohm": 192.0},
        {"type": "resistor", "name": "RG2", "nodes": ["n2", "gnd"], "resistance_ohm": 15500.0},
        {"type": "resistor", "name": "RT3", "nodes": ["n0", "n3"], "resistance_ohm": 3.35},
        {"type": "resistor", "name": "RG3", "nodes": ["n3", "gnd"], "resistance_ohm": 2530.0},
        {"type": "capacitor", "name": "C3", "nodes": ["n3", "gnd"], "capacitance_f": 1.99e-09},
        {"type": "resistor", "name": "RT4", "nodes": ["n3", "n4"], "resistance_ohm": 18.5},
        {"type": "resistor", "name": "RG4", "nodes": ["n4", "gnd"], "resistance_ohm": 1730.0},
        {"type": "capacitor", "name": "C4", "nodes": ["n4", "gnd"], "capacitance_f": 2.37e-06},
        {"type": "resistor", "name": "RT5", "nodes": ["n1", "n5"], "resistance_ohm": 52.9},
        {"type": "resistor", "name": "RG5", "nodes": ["n5", "gnd"], "resistance_ohm": 59200.0},
        {"type": "capacitor", "name": "C5", "nodes": ["n5", "gnd"], "capacitance_f": 6.31e-08},
        {"type": "voltage_source", "name": "EB", "nodes": ["x", "gnd"], "waveform": {"type": "dc", "value": -64.7}},
        {"type": "diode", "name": "DB", "nodes": ["n4", "x"]},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["n0", "n5"], "sparkover_voltage_v": 287.68, "characteristic": {"type": "table", "voltage_v": [118.0, 236.0], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n3", "n0"], "sparkover_voltage_v": 179.056, "characteristic": {"type": "table", "voltage_v": [1.72, 3.44], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n1", "n3"], "sparkover_voltage_v": 137.392, "characteristic": {"type": "table", "voltage_v": [11.7, 23.4], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "thyristor", "name": "T1", "nodes": ["n2", "n0"], "gate": "g"},
        {"type": "vccs", "name": "GM", "control": ["n5", "gnd"], "output": ["n1", "gnd"], "transconductance_s": -0.1627120054558362},
    ]);
    let controls = json!([{"type": "constant", "name": "g", "value": 1.0}]);
    for (method, h) in [("2s-dirk", 1e-5), ("trapezoidal", 5e-6)] {
        for out in run_both_paths(method, h, 9e-5, &components, &controls) {
            let steps = (9e-5 / h).round() as usize;
            assert_eq!(out.rows.len(), steps + 1, "{method}");
        }
    }
}

#[test]
fn the_states_after_a_sparkover_are_those_of_the_trial_step_that_found_it() {
    // D1 (200 V) is found with a trial step of some 20 to 50 ns: it has 300 V
    // until the diode DC has charged the 0.1 uF. The search goes on for G3
    // (500 V), which is not reached. The source of DR passes from -100 V to 100 V
    // in 10 ns: DR blocks in the last, much shorter trial steps, but conducts
    // from the closing on for the solution that follows.
    let components = json!([
        dc("E1", "d1", 250.0),
        {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R1", "nodes": ["c1", "a"], "resistance_ohm": 1.0},
        {"type": "diode", "name": "DC", "nodes": ["a", "k"]},
        {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 1e-7},
        {"type": "resistor", "name": "RL", "nodes": ["k", "gnd"], "resistance_ohm": 100.0},
        dc("E2", "d2", 300.0),
        {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R2", "nodes": ["c2", "e"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 1e6},
        gap("D1", "e", "k", 200.0),
        gap("G3", "e", "gnd", 500.0),
        {"type": "voltage_source", "name": "E3", "nodes": ["d3", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 2e-4, 2.0001e-4], "values": [-100.0, -100.0, 100.0]}},
        {"type": "diode", "name": "DR", "nodes": ["d3", "r"]},
        {"type": "resistor", "name": "RR", "nodes": ["r", "gnd"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RW", "nodes": ["r", "k"], "resistance_ohm": 1e6},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_all_ways(method, 1e-5, 2.6e-4, &components) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            assert_eq!(times_of(&out, "G3", "close"), [0.0; 0], "{method}");
            let closed = times_of(&out, "DR", "close");
            assert_eq!(closed.len(), 1, "{method}");
            assert!((closed[0] - 2e-4).abs() < 1e-7, "{method}: {closed:?}");
        }
    }
}

#[test]
fn a_gap_found_with_a_shorter_trial_step_stays_over_for_the_instant() {
    // The capacitor is at 0 V at the closing, so D1 (200 V) has the 300 V of its
    // source; the diode charges it (0.6 ohm, 2 uF) to 400 V and takes the current
    // of D1 to zero 1.6 us later. The first stage after the closing already lies
    // behind that zero. The clearing must not be placed at the closing itself,
    // where it would take the sparkover back.
    let components = json!([
        dc("E1", "d1", 400.0),
        {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R1", "nodes": ["c1", "a"], "resistance_ohm": 0.6},
        {"type": "diode", "name": "DA", "nodes": ["a", "k"]},
        {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 2e-6},
        dc("E2", "d2", 300.0),
        {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R2", "nodes": ["c2", "e"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 3e4},
        gap("D1", "e", "k", 200.0),
        dc("E3", "d3", 200.0),
        {"type": "switch", "name": "S3", "nodes": ["d3", "c3"], "close_time_s": 2e-4},
        {"type": "resistor", "name": "R3", "nodes": ["c3", "b"], "resistance_ohm": 2.0},
        {"type": "diode", "name": "DB", "nodes": ["b", "m"]},
        {"type": "resistor", "name": "RW", "nodes": ["m", "k"], "resistance_ohm": 20.0},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_all_ways(method, 1e-5, 2.6e-4, &components) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
        }
    }
}

#[test]
fn a_gap_that_waited_at_a_grid_point_is_settled_with_the_sources_there_to_the_end() {
    // Sx and Sy act at 30 us on sources of 9 kHz and 5 kHz. At the grid point
    // 40 us G1 waits for a diode and then sparks over. D1 (220 V) is asked with
    // shorter trial steps and stays open: with steps of 20 ns it is reached at
    // 41.7 us, so at 50 us with switching at grid points. The states found first
    // come back with the sources at 40 us, not with those of the trial step 2.9 us
    // later, which would spark D1 over at once.
    let components = json!([
        {"type": "resistor", "name": "RKy", "nodes": ["ys", "yt"], "resistance_ohm": 9.0},
        {"type": "resistor", "name": "RDy2", "nodes": ["y0", "y2d"], "resistance_ohm": 20.0},
        {"type": "resistor", "name": "RSy", "nodes": ["yt", "y0"], "resistance_ohm": 20.0},
        {"type": "resistor", "name": "RTx1", "nodes": ["x0", "x1t"], "resistance_ohm": 10.0},
        {"type": "nonlinear_resistor", "name": "G1", "nodes": ["x1k", "x1t"], "sparkover_voltage_v": 100.0, "characteristic": {"type": "table", "voltage_v": [20.0, 40.0], "current_a": [100.0, 200.0], "symmetric": true}},
        {"type": "resistor", "name": "RSx", "nodes": ["xt", "x0"], "resistance_ohm": 0.05},
        {"type": "voltage_source", "name": "Ex", "nodes": ["xs", "gnd"], "waveform": {"type": "sine", "amplitude": 310.0, "frequency_hz": 9000.0, "phase_deg": 90.0}},
        {"type": "voltage_source", "name": "Ey", "nodes": ["ys", "gnd"], "waveform": {"type": "sine", "amplitude": 300.0, "frequency_hz": 5000.0, "phase_deg": 90.0}},
        {"type": "resistor", "name": "RDGx3", "nodes": ["x3d", "gnd"], "resistance_ohm": 1000000.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["x3k", "x3t"], "sparkover_voltage_v": 220.0, "characteristic": {"type": "table", "voltage_v": [500.0, 1000.0], "current_a": [100.0, 200.0], "symmetric": true}},
        {"type": "capacitor", "name": "Cx1", "nodes": ["x1k", "gnd"], "capacitance_f": 3e-10},
        {"type": "resistor", "name": "RTx3", "nodes": ["x0", "x3t"], "resistance_ohm": 20.0},
        {"type": "switch", "name": "Sy", "nodes": ["y0", "gnd"], "open_at_current_zero": false, "on_resistance_ohm": 0.001, "off_resistance_ohm": 1000000000.0, "initially_closed": true, "open_time_s": 3e-05},
        {"type": "resistor", "name": "RLy2", "nodes": ["y2k", "gnd"], "resistance_ohm": 800.0},
        {"type": "switch", "name": "Sx", "nodes": ["xs", "xt"], "open_at_current_zero": false, "on_resistance_ohm": 0.001, "off_resistance_ohm": 1000000000.0, "close_time_s": 3e-05},
        {"type": "capacitor", "name": "Cy2", "nodes": ["y2k", "gnd"], "capacitance_f": 2e-09},
        {"type": "diode", "name": "Dy2", "nodes": ["y2d", "y2k"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "diode", "name": "Dx3", "nodes": ["x3d", "x3k"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "resistor", "name": "RW", "nodes": ["x0", "y0"], "resistance_ohm": 1e6},
    ]);
    for out in &run_all_ways("2s-dirk", 1e-5, 9e-5, &components)[2..] {
        let closed = times_of(out, "D1", "close");
        assert_eq!(closed.len(), 1, "{closed:?}");
        // Where the step is solved again in short parts (ADR 0028) at the instant
        // itself, and otherwise at the grid point after it.
        assert!((4.16e-5..5e-5 + 1e-9).contains(&closed[0]), "{closed:?}");
    }
}

#[test]
fn a_gap_that_waited_at_a_grid_point_without_an_action_is_settled_with_the_sources_there() {
    // The circuit of the test above without its switches, and other sources. D1
    // (150 V) sparks over at the start and clears; with steps of 20 ns it
    // sparks over again at 22 us, so at 30 us with switching at grid points. With
    // the sources of the trial step it did so at 20 us. Nothing acts by a
    // command here, so no step is solved again in short parts.
    let components = json!([
        {"type": "resistor", "name": "RKy", "nodes": ["ys", "yt"], "resistance_ohm": 9.0},
        {"type": "resistor", "name": "RDy2", "nodes": ["y0", "y2d"], "resistance_ohm": 20.0},
        {"type": "resistor", "name": "RSy", "nodes": ["yt", "y0"], "resistance_ohm": 20.0},
        {"type": "resistor", "name": "RTx1", "nodes": ["x0", "x1t"], "resistance_ohm": 10.0},
        {"type": "nonlinear_resistor", "name": "G1", "nodes": ["x1k", "x1t"], "sparkover_voltage_v": 150.0, "characteristic": {"type": "table", "voltage_v": [20.0, 40.0], "current_a": [100.0, 200.0], "symmetric": true}},
        {"type": "resistor", "name": "RSx", "nodes": ["xs", "x0"], "resistance_ohm": 0.05},
        {"type": "voltage_source", "name": "Ex", "nodes": ["xs", "gnd"], "waveform": {"type": "sine", "amplitude": 413.0, "frequency_hz": 9000.0, "phase_deg": 130.0}},
        {"type": "voltage_source", "name": "Ey", "nodes": ["ys", "gnd"], "waveform": {"type": "sine", "amplitude": 344.0, "frequency_hz": 4900.0, "phase_deg": -80.0}},
        {"type": "resistor", "name": "RDGx3", "nodes": ["x3d", "gnd"], "resistance_ohm": 1000000.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["x3k", "x3t"], "sparkover_voltage_v": 150.0, "characteristic": {"type": "table", "voltage_v": [500.0, 1000.0], "current_a": [100.0, 200.0], "symmetric": true}},
        {"type": "capacitor", "name": "Cx1", "nodes": ["x1k", "gnd"], "capacitance_f": 3e-10},
        {"type": "resistor", "name": "RTx3", "nodes": ["x0", "x3t"], "resistance_ohm": 20.0},
        {"type": "resistor", "name": "RLy2", "nodes": ["y2k", "gnd"], "resistance_ohm": 800.0},
        {"type": "capacitor", "name": "Cy2", "nodes": ["y2k", "gnd"], "capacitance_f": 6e-10},
        {"type": "diode", "name": "Dy2", "nodes": ["y2d", "y2k"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "diode", "name": "Dx3", "nodes": ["x3d", "x3k"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "resistor", "name": "RW", "nodes": ["x0", "y0"], "resistance_ohm": 1e6},
    ]);
    for out in &run_all_ways("2s-dirk", 1e-5, 9e-5, &components)[2..] {
        let closed = times_of(out, "D1", "close");
        assert!((closed[1] - 3e-5).abs() < 1e-9, "{closed:?}");
    }
}

#[test]
fn all_at_once_starts_from_the_states_before_the_order_that_failed() {
    // First at the start of the run, which is settled over the whole circuit: -400 V behind 20 ohm and 80 V behind 2 ohm stand on D1 (100 V),
    // which sparks over. The two vccs leave no states that hold while the gap
    // waits, and all at once finds them from the states of the start only, not
    // from those that the failed order left.
    let mut components = json!([
        {"type": "resistor", "name": "RFx", "nodes": ["ft", "f"], "resistance_ohm": 20.0},
        {"type": "diode", "name": "Dxb1", "nodes": ["p1", "y1"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["f", "y1"], "sparkover_voltage_v": 100.0, "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [100.0, 200.0], "symmetric": true}},
        {"type": "voltage_source", "name": "Exb1", "nodes": ["y1e", "gnd"], "waveform": {"type": "dc", "value": 80.0}},
        {"type": "voltage_source", "name": "EL", "nodes": ["ls", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
        {"type": "switch", "name": "SL", "nodes": ["ls", "lt"], "open_at_current_zero": false, "on_resistance_ohm": 0.001, "off_resistance_ohm": 1000000000.0, "initially_closed": true, "open_time_s": 4e-05},
        {"type": "resistor", "name": "RLW", "nodes": ["l0", "p1"], "resistance_ohm": 2000000.0},
        {"type": "switch", "name": "SFx", "nodes": ["fs", "ft"], "open_at_current_zero": false, "on_resistance_ohm": 0.001, "off_resistance_ohm": 1000000000.0, "initially_closed": true, "open_time_s": 4e-05},
        {"type": "resistor", "name": "RTx1", "nodes": ["p0", "p1"], "resistance_ohm": 10.0},
        {"type": "resistor", "name": "RGxb0", "nodes": ["y0", "gnd"], "resistance_ohm": 20000.0},
        {"type": "voltage_source", "name": "Fx", "nodes": ["fs", "gnd"], "waveform": {"type": "dc", "value": -400.0}},
        {"type": "resistor", "name": "RL", "nodes": ["lt", "l0"], "resistance_ohm": 8.0},
        {"type": "resistor", "name": "RExb1", "nodes": ["y1e", "y1"], "resistance_ohm": 2.0},
        {"type": "diode", "name": "Dxb0", "nodes": ["y0", "p0"], "on_resistance_ohm": 0.001, "off_resistance_ohm": 10000000.0},
        {"type": "vccs", "name": "GM0", "control": ["y1", "lt"], "output": ["y1", "lt"], "transconductance_s": -0.7},
        {"type": "vccs", "name": "GM1", "control": ["f", "l0"], "output": ["p0", "gnd"], "transconductance_s": 0.6},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_all_ways(method, 1e-5, 6e-5, &components) {
            assert_eq!(times_of(&out, "D1", "close"), [0.0], "{method}");
        }
    }
    // Then at 22 us, where a part of a divided circuit settles its own states: the
    // switches close, and the source steps to -400 V. The gap conducts from the
    // start on the other way round, and with steps of 10 ns, too, clears and sparks
    // over again there.
    for c in components.as_array_mut().unwrap() {
        if ["SL", "SFx"].contains(&c["name"].as_str().unwrap()) {
            c["initially_closed"] = json!(false);
            c["close_time_s"] = json!(2.2e-5);
            c.as_object_mut().unwrap().remove("open_time_s");
        }
        if c["name"] == "Fx" {
            c["waveform"] = json!({"type": "table", "times_s": [0.0, 2.2e-5, 2.2001e-5], "values": [0.0, 0.0, -400.0]});
        }
    }
    for method in ["trapezoidal", "2s-dirk"] {
        for (n, out) in run_all_ways(method, 1e-5, 6e-5, &components)
            .iter()
            .enumerate()
        {
            let at = if n < 2 { 2.2e-5 } else { 3e-5 };
            let closed = times_of(out, "D1", "close");
            assert_eq!(closed.len(), 2, "{method} {n}: {closed:?}");
            assert!((closed[1] - at).abs() < 1e-9, "{method} {n}: {closed:?}");
        }
    }
}

#[test]
fn a_contact_of_micro_ohms_elsewhere_does_not_hide_a_sparkover() {
    // At the closing the capacitor is at 0 V, so D1 (200 V) has the 300 V of its
    // source; the diode charges it (1 ohm) to 100 V within 5 ns or 51 ns. SC, 1
    // uohm and 50 kohm, 1 Mohm away, make the matrix of the steps so poorly
    // conditioned that no part of a step may be shorter than 5 % of it (0.5 us).
    // The trial steps that ask the gap are not bound to that. D1 then feeds the
    // 100 ohm: 300 V across 111 ohm.
    for farads in [1e-7, 1e-8] {
        let components = json!([
            dc("E1", "d1", 250.0),
            {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": 2.02e-4},
            {"type": "resistor", "name": "R1", "nodes": ["c1", "a"], "resistance_ohm": 1.0},
            {"type": "resistor", "name": "RA", "nodes": ["a", "gnd"], "resistance_ohm": 1e6},
            {"type": "diode", "name": "DC", "nodes": ["a", "k"]},
            {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": farads},
            {"type": "resistor", "name": "RL", "nodes": ["k", "gnd"], "resistance_ohm": 100.0},
            dc("E2", "d2", 300.0),
            {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": 2.02e-4},
            {"type": "resistor", "name": "R2", "nodes": ["c2", "e"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 1e6},
            gap("D1", "e", "k", 200.0),
            dc("E3", "s", 100.0),
            {"type": "resistor", "name": "RS", "nodes": ["s", "p"], "resistance_ohm": 10.0},
            {"type": "switch", "name": "SC", "nodes": ["p", "q"], "close_time_s": 1e-4},
            {"type": "resistor", "name": "RQ", "nodes": ["q", "r"], "resistance_ohm": 1e-6},
            {"type": "resistor", "name": "RR", "nodes": ["r", "gnd"], "resistance_ohm": 5e4},
            {"type": "resistor", "name": "RW", "nodes": ["p", "k"], "resistance_ohm": 1e6},
        ]);
        for method in ["trapezoidal", "2s-dirk"] {
            for out in run_all_ways(method, 1e-5, 4e-4, &components) {
                assert!(out.stats.max_condition_estimate > 1e10, "{method}");
                let closed = times_of(&out, "D1", "close");
                assert_eq!(closed.len(), 1, "{method} {farads}");
                assert!((closed[0] - 2.02e-4).abs() < 1e-5, "{closed:?}");
                let i = out.rows.last().unwrap()[0];
                assert!((i - 300.0 / 111.0).abs() < 1e-3, "{method} {farads}: {i} A");
            }
        }
    }
}

/// A source of `from` volts that falls to `to` volts from `start` on within
/// `fall`, behind S1, which closes at `start`; 1 ohm, then bus b with the gap
/// D1 (200 V, a line of 10 ohm). `beside` are the components beside the gap.
fn falling_source(start: f64, fall: f64, (from, to): (f64, f64), beside: &Value) -> Value {
    let mut all = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, start, start + fall], "values": [from, from, to]}},
        {"type": "resistor", "name": "R1", "nodes": ["d", "c"], "resistance_ohm": 1.0},
        {"type": "switch", "name": "S1", "nodes": ["c", "b"], "close_time_s": start},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    let list = all.as_array_mut().unwrap();
    list.extend(beside.as_array().unwrap().clone());
    all
}

#[test]
fn a_gap_beyond_its_sparkover_voltage_at_the_instant_of_an_action_alone_sparks_over() {
    // The closing puts 300 V on the gap; 2 us later, within the trial step that
    // settles the states, the source is down to 150 V, below the 200 V of the
    // gap (#326). It has sparked over and conducts on: 150 V across 1 ohm and
    // 10 ohm beside 1 kohm. The second circuit has a stray capacitance of
    // 0.1 ns with the 1 ohm.
    let current = 150.0 / (1.0 + 1.0 / (0.1 + 1e-3)) / 1.01;
    let load =
        json!({"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0});
    let stray =
        json!({"type": "capacitor", "name": "CS", "nodes": ["b", "gnd"], "capacitance_f": 1e-10});
    for beside in [json!([load]), json!([load, stray])] {
        for start in [202e-6, 200e-6] {
            let components = falling_source(start, 2e-6, (300.0, 150.0), &beside);
            for method in ["trapezoidal", "2s-dirk"] {
                for h in [1e-5, 5e-6] {
                    for out in run_both_paths(method, h, 3e-4, &components, &json!([])) {
                        let closed = times_of(&out, "D1", "close");
                        assert_eq!(closed.len(), 1, "{method} {h} {start}");
                        assert!((closed[0] - start).abs() < 1e-8, "{method} {h}: {closed:?}");
                        assert_eq!(times_of(&out, "D1", "open"), [0.0; 0]);
                        let i = out.rows.last().unwrap()[0];
                        assert!(
                            (i - current).abs() < 1e-6 * current,
                            "{method} {h} {start}: {i} A, not {current}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_gap_beyond_its_sparkover_voltage_at_t0_alone_sparks_over() {
    // The circuit above without the switch: the source starts at 300 V.
    let current = 150.0 / (1.0 + 1.0 / (0.1 + 1e-3)) / 1.01;
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["d", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 2e-6], "values": [300.0, 150.0]}},
        {"type": "resistor", "name": "R1", "nodes": ["d", "b"], "resistance_ohm": 1.0},
        {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0},
        {"type": "nonlinear_resistor", "name": "D1", "nodes": ["b", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [100.0, 200.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for h in [1e-5, 5e-6] {
            for out in run_both_paths(method, h, 1e-4, &components, &json!([])) {
                let i = out.rows.last().unwrap()[0];
                assert!(
                    (i - current).abs() < 1e-6 * current,
                    "{method} {h}: {i} A, not {current}"
                );
            }
        }
    }
}

#[test]
fn a_gap_whose_voltage_a_capacitor_holds_back_does_not_spark_over_at_an_action() {
    // The source falls from 300 V to 100 V behind a time constant tau, in 2 tau
    // or in 1.5 tau: v = a - m (t - tau) - (a + m tau) exp(-t / tau) with the
    // slope m has its largest value, 161 V or 143 V, where the source has come
    // down to it. The solution with the sources at the instant itself lies
    // beyond 200 V in the first trial step, for the second circuit also in the
    // next shorter one, and must not decide.
    for (capacitance, fall) in [(1e-6, 2e-6), (2e-7, 3e-7)] {
        let beside = json!([
            {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": capacitance},
        ]);
        let components = falling_source(202e-6, fall, (300.0, 100.0), &beside);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 5e-6] {
                for out in run_both_paths(method, h, 3e-4, &components, &json!([])) {
                    let closed = times_of(&out, "D1", "close");
                    assert_eq!(closed, [0.0; 0], "{method} {h} {capacitance}");
                }
            }
        }
    }
}

#[test]
fn a_gap_whose_voltage_a_diode_clamps_does_not_spark_over_at_an_action() {
    // The diode holds bus b at 100 V while the source falls from 300 V to 50 V
    // (10 nF, 10 ns with 1 ohm, make the voltage rise from zero): the gap never
    // sees its 200 V, though it would without the diode. The source falls within
    // the trial step: at its end the diode blocks, and after a quarter of it the
    // source is still at 237 V, where both the diode and the gap would act.
    let beside = json!([
        {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": 1e-8},
        {"type": "diode", "name": "DC", "nodes": ["b", "x"]},
        {"type": "voltage_source", "name": "EX2", "nodes": ["x", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
    ]);
    for (method, trial) in [("trapezoidal", 0.5), ("2s-dirk", 1.0 - 0.5_f64.sqrt())] {
        for h in [1e-5, 5e-6] {
            for (start, rest) in [(200e-6, h), (200e-6 + 0.2 * h, 0.8 * h)] {
                let components = falling_source(start, trial * rest, (300.0, 50.0), &beside);
                for out in run_both_paths(method, h, 3e-4, &components, &json!([])) {
                    assert_eq!(
                        times_of(&out, "D1", "close"),
                        [0.0; 0],
                        "{method} {h} {start}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_current_after_a_sparkover_at_the_instant_alone_is_that_of_the_half_steps() {
    // 0.1 mH behind the gap. The closing is on a grid point, and the source falls
    // from 300 V to 50 V over the whole step: under the trapezoidal rule it is
    // down to 175 V at the end of the trial step. The step after the sparkover is
    // two backward-Euler half steps of the 11 ohm and the coil, from 0 A.
    let mut components = falling_source(
        200e-6,
        1e-5,
        (300.0, 50.0),
        &json!([
            {"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1e6},
            {"type": "inductor", "name": "L1", "nodes": ["m", "gnd"], "inductance_h": 1e-4},
        ]),
    );
    components[3]["nodes"] = json!(["b", "m"]);
    let half = |i: f64, e: f64| (i + 0.05 * e) / (1.0 + 0.05 * 11.0);
    let current = half(half(0.0, 175.0), 50.0);
    for out in run_both_paths("trapezoidal", 1e-5, 2.1e-4, &components, &json!([])) {
        assert_eq!(times_of(&out, "D1", "close").len(), 1);
        let i = out.rows.last().unwrap()[0];
        assert!((i - current).abs() < 1e-4 * current, "{i} A, not {current}");
    }
}

#[test]
fn a_gap_that_stays_open_does_not_change_the_diode_beside_it() {
    // The voltage of the gap lies beyond 200 V in the solution at the instant,
    // but the diode clamps it at 100 V: the shorter trial steps leave nothing
    // behind, and the run is that of a gap nothing here comes near.
    let beside = json!([
        {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": 1e-7},
        {"type": "diode", "name": "DC", "nodes": ["b", "x"]},
        {"type": "voltage_source", "name": "EX2", "nodes": ["x", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
    ]);
    let outputs = json!([{"type": "branch_current", "component": "DC"}, {"type": "node_voltage", "node": "b"}]);
    for method in ["trapezoidal", "2s-dirk"] {
        let near = falling_source(202e-6, 2e-6, (300.0, 50.0), &beside);
        let mut far = near.clone();
        far[3]["sparkover_voltage_v"] = json!(1e6);
        let run = |c: &Value| run_both_paths_with(method, 1e-5, 3e-4, c, &json!([]), &outputs);
        for (a, b) in run(&near).iter().zip(&run(&far)) {
            assert_eq!(a.rows, b.rows, "{method}");
            let events = |r: &Run| -> Vec<_> {
                let all = r.stats.events.iter();
                all.map(|e| (e.time_s, e.component.clone(), e.action))
                    .collect()
            };
            assert_eq!(events(a), events(b), "{method}");
        }
    }
}

#[test]
fn a_gap_is_not_judged_at_a_mere_zero_crossing() {
    // A surge into short lines with three gaps; steps of 20 ns. Another gap is
    // cut at a current zero that is placed before the front that brings it: the
    // voltage of HB is beyond its sparkover voltage in the solution at that
    // instant, but not in the circuit (steps of 1 ns and 2 ns, both methods).
    // At a zero crossing nothing jumps, so no gap is asked there again.
    let line = |name: &str, a: &str, b: &str, l: f64, c: f64| {
        json!({"type": "bergeron_line", "name": name, "nodes": [[a], [b]], "length_km": 1.0,
               "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                          "inductance_h_per_km": [[l]], "capacitance_f_per_km": [[c]]}})
    };
    let gap = |name: &str, a: &str, b: &str, vs: f64, v: [f64; 2], i: [f64; 2]| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b], "sparkover_voltage_v": vs,
               "characteristic": {"type": "table", "voltage_v": v, "current_a": i, "symmetric": true}})
    };
    let components = json!([
        {"type": "current_source", "name": "JL", "nodes": ["top", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 1.085e-6, 2.655e-6, 3.648e-5], "values": [0.0, 0.0, -23540.0, 0.0]}},
        {"type": "resistor", "name": "RC", "nodes": ["top", "gnd"], "resistance_ohm": 400.0},
        line("GWL", "top", "gwl", 3.306e-4, 3.143e-9),
        line("GWR", "top", "gwr", 4.257e-4, 3.455e-9),
        line("TW1", "top", "arm", 1.592e-5, 1.444e-9),
        line("TW2", "arm", "foot", 3.439e-5, 1.761e-9),
        gap("HA", "arm", "a", 205000.0, [205.0, 2461.0], [410.1, 2050.0]),
        {"type": "capacitor", "name": "CSA", "nodes": ["a", "gnd"], "capacitance_f": 1.461e-10},
        {"type": "nonlinear_resistor", "name": "ZA", "nodes": ["a", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [98720.0, 141000.0, 169200.0, 211500.0],
                            "current_a": [0.001, 1.0, 1000.0, 20000.0], "symmetric": true}},
        line("LNB", "wb", "b", 6.345e-4, 3.185e-9),
        gap("HB", "arm", "b", 352800.0, [352.8, 4233.0], [705.5, 3528.0]),
        {"type": "voltage_source", "name": "EC", "nodes": ["ec", "gnd"], "waveform": {"type": "dc", "value": -9468.0}},
        {"type": "resistor", "name": "REC", "nodes": ["ec", "wc"], "resistance_ohm": 270.4},
        line("LNC", "wc", "c", 3.005e-4, 4.109e-9),
        gap("HC", "top", "c", 374600.0, [374.6, 4495.0], [749.2, 3746.0]),
        {"type": "capacitor", "name": "CSC", "nodes": ["c", "gnd"], "capacitance_f": 6.432e-10},
    ]);
    for partitioning in ["every_line", "off"] {
        let out = run_model(&json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 2e-8, "end_time_s": 1.2e-5, "method": "trapezoidal",
                           "switching": "interpolated", "partitioning": partitioning},
            "components": components, "outputs": [{"type": "node_voltage", "node": "arm"}],
        }));
        assert!(!times_of(&out, "HA", "close").is_empty());
        assert!(!times_of(&out, "HC", "close").is_empty());
        assert_eq!(times_of(&out, "HB", "close"), [0.0; 0], "{partitioning}");
    }
}

/// The greatest voltage (absolute) of a capacitor that the source `times`,
/// `values` charges from 0 V with the time constant `tau` from `times[1]` on:
/// the closed form on each straight piece of the source.
fn peak_behind_resistor(times: &[f64], values: &[f64], tau: f64) -> f64 {
    let (mut v, mut peak) = (0.0_f64, 0.0_f64);
    for k in 1..times.len() {
        let end = times.get(k + 1).copied().unwrap_or(times[k] + 10.0 * tau);
        let next = values.get(k + 1).copied().unwrap_or(values[k]);
        let slope = (next - values[k]) / (end - times[k]);
        let decay = v - values[k] + slope * tau;
        for n in 1..=1000 {
            let s = (end - times[k]) * f64::from(n) / 1000.0;
            v = values[k] + slope * (s - tau) + decay * (-s / tau).exp();
            peak = peak.max(v.abs());
        }
    }
    peak
}

#[test]
fn a_gap_does_not_spark_over_against_its_voltage_at_an_action() {
    // A source that swings within the step, behind a resistor on a capacitor
    // with D1 (200 V) beside it. The closing of S1 puts a voltage beyond the
    // sparkover voltage on the trial solution at the instant; at the end of a
    // shorter trial step the source has the other sign. A gap that sparked over
    // there would do so against its voltage at the closing. In the first three
    // the capacitor never comes to 200 V; in the last two it does, and a sparkover
    // the wrong way, taken back at once, must not leave the gap fixed open. In the
    // last one the voltage is over before the source has its first corner (100.25
    // us), so only a shorter trial step at the closing finds it: a gap held open
    // there stays open.
    type Case<'a> = (&'a str, f64, f64, &'a [f64], &'a [f64]);
    let cases: [Case; 5] = [
        (
            "trapezoidal",
            6.0,
            1e-7,
            &[
                0.0,
                103.95645e-6,
                104e-6,
                104.5e-6,
                104.7e-6,
                105e-6,
                106.7e-6,
                107e-6,
            ],
            &[-300.0, -300.0, 400.0, -500.0, 400.0, 200.0, -300.0, 90.0],
        ),
        (
            "2s-dirk",
            10.0,
            3e-8,
            &[
                0.0, 100.3e-6, 100.6e-6, 100.9e-6, 101e-6, 101.4e-6, 101.8e-6, 102e-6,
            ],
            &[-600.0, -600.0, 300.0, -400.0, 400.0, 100.0, -400.0, -70.0],
        ),
        (
            "trapezoidal",
            7.2,
            8e-8,
            &[0.0, 100e-6, 101.3e-6, 101.5e-6, 102e-6],
            &[-500.0, -500.0, 400.0, -300.0, -60.0],
        ),
        (
            "2s-dirk",
            1.4,
            6e-8,
            &[0.0, 100e-6, 100.3e-6, 100.4e-6, 102e-6],
            &[400.0, 400.0, 200.0, -400.0, -170.0],
        ),
        (
            "trapezoidal",
            1.4,
            2e-8,
            &[0.0, 100e-6, 100.25e-6, 100.27e-6, 103e-6],
            &[450.0, 450.0, 100.0, -300.0, 50.0],
        ),
    ];
    for (n, (method, ohms, farads, times, values)) in cases.into_iter().enumerate() {
        let peak = peak_behind_resistor(times, values, ohms * farads);
        assert_eq!(peak > 200.0, n >= 3, "case {n}: {peak} V");
        assert!((peak - 200.0).abs() > 20.0);
        let components = json!([
            {"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
             "waveform": {"type": "table", "times_s": times, "values": values}},
            {"type": "resistor", "name": "R1", "nodes": ["s", "c"], "resistance_ohm": ohms},
            {"type": "switch", "name": "S1", "nodes": ["c", "b"], "close_time_s": times[1]},
            {"type": "capacitor", "name": "C1", "nodes": ["b", "gnd"], "capacitance_f": farads},
            gap("D1", "b", "gnd", 200.0),
        ]);
        for out in run_both_paths(method, 1e-5, 1.6e-4, &components, &json!([])) {
            let sparked = !times_of(&out, "D1", "close").is_empty();
            assert_eq!(sparked, peak > 200.0, "case {n}, peak {peak} V");
        }
    }
}

#[test]
fn a_gap_is_asked_with_shorter_and_shorter_trial_steps() {
    // The source falls from 300 V to 150 V within 0.5 us of the closing: at the
    // end of the first shorter trial step (more than 0.6 us) it is still below
    // the 200 V of the gap, at the end of the second (0.32 us or less) not.
    let current = 150.0 / (1.0 + 1.0 / (0.1 + 1e-3)) / 1.01;
    let load = json!([{"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0}]);
    let components = falling_source(202e-6, 0.5e-6, (300.0, 150.0), &load);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            assert_eq!(times_of(&out, "D1", "close").len(), 1, "{method}");
            let i = out.rows.last().unwrap()[0];
            assert!((i - current).abs() < 1e-6 * current, "{method}: {i} A");
        }
    }
}

#[test]
fn in_grid_mode_no_gap_is_asked_at_the_instant_alone() {
    // The circuit of #326 with the closing on a grid point: in this mode the
    // sparkover at the instant alone is missed at 10 us, as before, and found
    // at 1 us (docs/numerical-method.md, "Limits").
    let current = 150.0 / (1.0 + 1.0 / (0.1 + 1e-3)) / 1.01;
    let load = json!([{"type": "resistor", "name": "R2", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0}]);
    let components = falling_source(200e-6, 2e-6, (300.0, 150.0), &load);
    for method in ["trapezoidal", "2s-dirk"] {
        for (h, expected) in [(1e-5, 0.0), (1e-6, current)] {
            for out in &run_all_ways(method, h, 3e-4, &components)[2..] {
                let i = out.rows.last().unwrap()[0];
                assert!((i - expected).abs() < 1e-6 * current, "{method} {h}: {i} A");
            }
        }
    }
}

#[test]
fn a_trial_that_fails_leaves_the_states_found_before() {
    // Two buses with sources of -2.8 S and -2 S, a diode between them and the
    // gaps GA and GB. S0 closes while both sources fall fast. The states settle
    // with D2 and GA conducting, but not in the shorter trial steps in which GB
    // is asked at the instant: the run goes on with the states found before.
    let components = json!([
        {"type": "voltage_source", "name": "E0", "nodes": ["s0", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 100e-6, 102e-6], "values": [100.0, 100.0, -200.0]}},
        {"type": "resistor", "name": "R0", "nodes": ["s0", "m0"], "resistance_ohm": 7.0},
        {"type": "switch", "name": "S0", "nodes": ["m0", "a"], "close_time_s": 100e-6},
        {"type": "diode", "name": "D1", "nodes": ["b", "a"]},
        {"type": "voltage_source", "name": "E2", "nodes": ["s2", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 100e-6, 101e-6], "values": [200.0, 200.0, -200.0]}},
        {"type": "resistor", "name": "R2", "nodes": ["s2", "c"], "resistance_ohm": 0.8},
        {"type": "diode", "name": "D2", "nodes": ["gnd", "c"]},
        {"type": "vccs", "name": "G1", "control": ["a", "gnd"], "output": ["a", "gnd"], "transconductance_s": -2.8},
        {"type": "vccs", "name": "G2", "control": ["b", "gnd"], "output": ["b", "gnd"], "transconductance_s": -2.0},
        {"type": "vccs", "name": "G3", "control": ["a", "gnd"], "output": ["c", "gnd"], "transconductance_s": 2.0},
        {"type": "nonlinear_resistor", "name": "GA", "nodes": ["a", "gnd"], "sparkover_voltage_v": 10.0,
         "characteristic": {"type": "table", "voltage_v": [100.0, 300.0], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "nonlinear_resistor", "name": "GB", "nodes": ["b", "gnd"], "sparkover_voltage_v": 90.0,
         "characteristic": {"type": "table", "voltage_v": [70.0, 100.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 3e-4, &components, &json!([])) {
            assert_eq!(times_of(&out, "GA", "close").len(), 1, "{method}");
            assert_eq!(times_of(&out, "GB", "close"), [0.0; 0], "{method}");
        }
    }
}

#[test]
fn a_solution_at_the_instant_that_fails_leaves_the_states_found_before() {
    // Z0 holds bus a, with a source of -1.6 S, far below the 200 V of the gap GA.
    // The states settle when S0 closes, but the solution with the sources at the
    // instant itself, -300 V, does not converge: GA is not asked, the run goes on.
    let components = json!([
        {"type": "voltage_source", "name": "E0", "nodes": ["s0", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 104.6e-6, 104.78e-6], "values": [-300.0, -300.0, -100.0]}},
        {"type": "resistor", "name": "R0", "nodes": ["s0", "m0"], "resistance_ohm": 8.0},
        {"type": "switch", "name": "S0", "nodes": ["m0", "a"], "close_time_s": 104.6e-6},
        {"type": "nonlinear_resistor", "name": "Z0", "nodes": ["a", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [30.0, 35.0, 36.0, 40.0], "current_a": [0.01, 1.0, 2.0, 50.0], "symmetric": true}},
        {"type": "capacitor", "name": "C0", "nodes": ["a", "gnd"], "capacitance_f": 1e-6},
        {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["b", "gnd"],
         "characteristic": {"type": "table", "voltage_v": [0.2, 2.0], "current_a": [40.0, 42.0], "symmetric": true}},
        {"type": "vccs", "name": "G1", "control": ["a", "gnd"], "output": ["a", "gnd"], "transconductance_s": -1.6},
        {"type": "vccs", "name": "G2", "control": ["a", "gnd"], "output": ["b", "gnd"], "transconductance_s": 2.0},
        {"type": "nonlinear_resistor", "name": "GA", "nodes": ["a", "gnd"], "sparkover_voltage_v": 200.0,
         "characteristic": {"type": "table", "voltage_v": [20.0, 50.0], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "resistor", "name": "D1", "nodes": ["a", "gnd"], "resistance_ohm": 1e9},
    ]);
    for out in run_both_paths("2s-dirk", 1e-5, 3e-4, &components, &json!([])) {
        assert_eq!(times_of(&out, "S0", "close").len(), 1);
        assert_eq!(times_of(&out, "GA", "close"), [0.0; 0]);
    }
}

/// S1 puts E1 (`times_us`, `volts`) at `ts_us` on 10 mohm, 1 mH and the thyristor
/// D1, whose gate is on or off throughout, with `beside`.
fn put_on_thyristor(
    ts_us: f64,
    times_us: &[f64],
    volts: &[f64],
    gate: f64,
    beside: &[Value],
) -> (Value, Value) {
    let times: Vec<f64> = times_us.iter().map(|t| t * 1e-6).collect();
    let mut all = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["s", "gnd"],
               "waveform": {"type": "table", "times_s": times, "values": volts}}),
        json!({"type": "switch", "name": "S1", "nodes": ["s", "a"], "close_time_s": ts_us * 1e-6}),
        json!({"type": "thyristor", "name": "D1", "nodes": ["a", "k"], "gate": "g"}),
        json!({"type": "resistor", "name": "R1", "nodes": ["k", "m"], "resistance_ohm": 0.01}),
        json!({"type": "inductor", "name": "L1", "nodes": ["m", "gnd"], "inductance_h": 1e-3}),
    ];
    all.extend(beside.iter().cloned());
    (
        json!(all),
        json!([{"type": "constant", "name": "g", "value": gate}]),
    )
}

#[test]
fn a_thyristor_fires_on_a_forward_voltage_at_the_instant_of_an_action_alone() {
    // 300 V when S1 closes, -5 V 2 us later, within the trial step that settles
    // the states: D1 is fired at the closing and conducts on, for the 0.295 mVs
    // of the 2 us outlast the 0.04 mVs in reverse until the source goes to
    // 100 V (#360).
    for ts in [202.0, 200.0] {
        let times = [0.0, ts, ts + 2.0, ts + 10.0, ts + 12.0];
        let volts = [300.0, 300.0, -5.0, -5.0, 100.0];
        let (components, gate) = put_on_thyristor(ts, &times, &volts, 1.0, &[]);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 5e-6] {
                for out in run_both_paths(method, h, ts * 1e-6 + 3e-5, &components, &gate) {
                    let closed = times_of(&out, "D1", "close");
                    assert_eq!(closed.len(), 1, "{method} {h} {ts}");
                    assert!((closed[0] - ts * 1e-6).abs() < 1e-8, "{closed:?}");
                    assert_eq!(times_of(&out, "D1", "open"), [0.0; 0], "{method} {h} {ts}");
                }
            }
        }
    }
}

#[test]
fn a_thyristor_without_gate_or_forward_voltage_does_not_fire_at_an_action() {
    // The circuit above without a gate; with a voltage that rises from -300 V to
    // -5 V; and with a cathode at 100 V while a diode holds the anode at 50 V.
    let clamp = [
        json!({"type": "diode", "name": "DC", "nodes": ["a", "x"]}),
        dc("EX2", "x", 50.0),
    ];
    let times = [0.0, 202.0, 204.0];
    let (mut held, on) = put_on_thyristor(202.0, &times, &[300.0, 300.0, 20.0], 1.0, &clamp);
    held[4]["nodes"] = json!(["m", "x3"]);
    held.as_array_mut().unwrap().push(dc("EX3", "x3", 100.0));
    held[1]["on_resistance_ohm"] = json!(1.0);
    for (components, gate) in [
        put_on_thyristor(202.0, &times, &[300.0, 300.0, -20.0], 0.0, &[]),
        put_on_thyristor(202.0, &times, &[-300.0, -300.0, -5.0], 1.0, &[]),
        (held, on),
    ] {
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 5e-6] {
                for out in run_both_paths(method, h, 3e-4, &components, &gate) {
                    assert_eq!(times_of(&out, "D1", "close"), [0.0; 0], "{method} {h}");
                }
            }
        }
    }
}

#[test]
fn a_thyristor_that_recovers_fires_on_a_forward_voltage_at_an_action_alone() {
    // D1 conducts from 0 and goes out at about 105 us, when E0 has turned its
    // current back; its gate has ended at 20 us. S1 puts 300 V on it at 202 us,
    // gone 2 us later: within the turn-off time it conducts again, after it not.
    for (turn_off_us, fires) in [(300.0, true), (50.0, false)] {
        let (mut components, _) = put_on_thyristor(
            202.0,
            &[0.0, 202.0, 204.0],
            &[300.0, 300.0, -5.0],
            1.0,
            &[
                json!({"type": "voltage_source", "name": "E0", "nodes": ["s0", "gnd"],
                       "waveform": {"type": "table", "times_s": [0.0, 5e-5, 5.1e-5],
                                    "values": [100.0, 100.0, -100.0]}}),
                json!({"type": "controlled_switch", "name": "S0", "nodes": ["s0", "a"], "gate": "g0"}),
            ],
        );
        components[2]["turn_off_time_s"] = json!(turn_off_us * 1e-6);
        // The triangle rises from 0 to 1 in the first 500 us.
        let gate = json!([
            {"type": "constant", "name": "d", "value": 0.04},
            {"type": "triangle_wave", "name": "tri", "frequency_hz": 1000.0},
            {"type": "comparator", "name": "g", "inputs": ["d", "tri"]},
            {"type": "constant", "name": "d0", "value": 0.3},
            {"type": "comparator", "name": "g0", "inputs": ["d0", "tri"]},
        ]);
        for method in ["trapezoidal", "2s-dirk"] {
            for h in [1e-5, 5e-6] {
                for out in run_both_paths(method, h, 2.2e-4, &components, &gate) {
                    let mut closed = times_of(&out, "D1", "close");
                    closed.retain(|&t| t > 1.5e-4);
                    assert_eq!(closed.len(), usize::from(fires), "{method} {h}: {closed:?}");
                    assert!(closed.iter().all(|t| (t - 2.02e-4).abs() < 1e-8));
                }
            }
        }
    }
}

#[test]
fn a_thyristor_that_fired_is_held_while_the_gaps_are_asked() {
    // The diode DC, the gap GA and the thyristor T1 on one node: T1 is forward at
    // 207.165 us when the switches close, but no more once GA has sparked over
    // and holds its cathode up. Both do at once (steps of 10 ns: T1 at 207.165
    // for 3 ns, GA at 207.165), and T1 is not taken back for GA (#360).
    let ts = 2.07165e-4;
    let components = json!([
        {"type": "voltage_source", "name": "E1", "nodes": ["d1", "gnd"], "waveform": {"type": "dc", "value": 227.07}},
        {"type": "switch", "name": "S1", "nodes": ["d1", "c1"], "close_time_s": ts},
        {"type": "resistor", "name": "R1", "nodes": ["c1", "a"], "resistance_ohm": 5.699},
        {"type": "resistor", "name": "RA", "nodes": ["a", "gnd"], "resistance_ohm": 1e6},
        {"type": "diode", "name": "DC", "nodes": ["a", "k"]},
        {"type": "capacitor", "name": "C1", "nodes": ["k", "gnd"], "capacitance_f": 1.2317e-9},
        {"type": "resistor", "name": "RL", "nodes": ["k", "gnd"], "resistance_ohm": 879.32},
        {"type": "voltage_source", "name": "E2", "nodes": ["d2", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, ts, ts + 4.0415e-6], "values": [350.46, 350.46, 11.741]}},
        {"type": "switch", "name": "S2", "nodes": ["d2", "c2"], "close_time_s": ts},
        {"type": "resistor", "name": "R2", "nodes": ["c2", "e"], "resistance_ohm": 2.2363},
        {"type": "resistor", "name": "RE", "nodes": ["e", "gnd"], "resistance_ohm": 13107.0},
        {"type": "nonlinear_resistor", "name": "GA", "nodes": ["e", "k"], "sparkover_voltage_v": 252.25,
         "characteristic": {"type": "table", "voltage_v": [8.9427, 17.885], "current_a": [10.0, 20.0], "symmetric": true}},
        {"type": "voltage_source", "name": "E3", "nodes": ["d3", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, ts, ts + 1.4205e-6, ts + 18.395e-6], "values": [158.31, 158.31, -1.9641, -1.9641]}},
        {"type": "switch", "name": "S3", "nodes": ["d3", "c3"], "close_time_s": ts},
        {"type": "resistor", "name": "R3", "nodes": ["c3", "ta"], "resistance_ohm": 1.2602},
        {"type": "resistor", "name": "RTA", "nodes": ["ta", "gnd"], "resistance_ohm": 1000.0},
        {"type": "thyristor", "name": "T1", "nodes": ["ta", "tk"], "gate": "g"},
        {"type": "resistor", "name": "RT", "nodes": ["tk", "tm"], "resistance_ohm": 0.23186},
        {"type": "inductor", "name": "LT", "nodes": ["tm", "gnd"], "inductance_h": 1.5776e-5},
        {"type": "resistor", "name": "RW", "nodes": ["tk", "k"], "resistance_ohm": 40.905},
    ]);
    let gate = json!([{"type": "constant", "name": "g", "value": 1.0}]);
    let outputs = json!([{"type": "branch_current", "component": "T1"}]);
    for out in run_both_paths_with("2s-dirk", 1e-5, 2.4e-4, &components, &gate, &outputs) {
        for name in ["T1", "GA"] {
            let closed = times_of(&out, name, "close");
            assert!((closed[0] - ts).abs() < 1e-8, "{name}: {closed:?}");
        }
    }
}

#[test]
fn a_thyristor_is_not_fired_by_a_voltage_that_turns_forward_after_the_instant() {
    // D1 is forward at the closing and no more 2 us later; D2 beside it is in
    // reverse at the closing, forward from 0.5 to 1.5 us later, in reverse at the end
    // of the trial step. D1 is fired at the closing, D2 not (#360).
    let ts = 202.0;
    let times = [0.0, ts, ts + 2.0, ts + 10.0];
    let at = [0.0, ts, ts + 1.0, ts + 2.0].map(|t| t * 1e-6);
    let beside = [
        json!({"type": "voltage_source", "name": "E2", "nodes": ["s2", "gnd"],
               "waveform": {"type": "table", "times_s": at, "values": [-300.0, -300.0, 300.0, -300.0]}}),
        json!({"type": "switch", "name": "S2", "nodes": ["s2", "a2"], "close_time_s": ts * 1e-6}),
        json!({"type": "thyristor", "name": "D2", "nodes": ["a2", "k2"], "gate": "g"}),
        json!({"type": "resistor", "name": "R2", "nodes": ["k2", "m2"], "resistance_ohm": 0.01}),
        json!({"type": "inductor", "name": "L2", "nodes": ["m2", "gnd"], "inductance_h": 1e-3}),
        json!({"type": "resistor", "name": "RW", "nodes": ["a", "a2"], "resistance_ohm": 1e6}),
    ];
    let (components, gate) =
        put_on_thyristor(ts, &times, &[300.0, 300.0, -5.0, -5.0], 1.0, &beside);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths(method, 1e-5, 2.3e-4, &components, &gate) {
            let closed = times_of(&out, "D1", "close");
            assert!((closed[0] - ts * 1e-6).abs() < 1e-8, "{closed:?}");
            for t in times_of(&out, "D2", "close") {
                assert!(t > (ts + 0.4) * 1e-6, "{method}: {t}");
            }
        }
    }
}

/// S1 puts E (`times_us`, `volts`) at `ts_us` over R0 on node n: RL to gnd and the
/// dividers RA, RB (tap p) and RC, RD (tap q). Gap G1 lies across RB, G2 between
/// the taps; `gaps` has their sparkover voltages and the voltages at 10 A.
fn gaps_between_dividers(
    ts_us: f64,
    [times_us, volts]: [&[f64]; 2],
    [r0, rl, ra, rb, rc, rd]: [f64; 6],
    gaps: [(f64, f64); 2],
) -> Value {
    let times: Vec<f64> = times_us.iter().map(|t| t * 1e-6).collect();
    let r = |name: &str, a: &str, b: &str, ohm: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohm});
    let gap = |name: &str, b: &str, (vs, v10): (f64, f64)| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": ["p", b], "sparkover_voltage_v": vs,
               "characteristic": {"type": "table", "voltage_v": [v10, 2.0 * v10], "current_a": [10.0, 20.0], "symmetric": true}})
    };
    json!([
        {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
         "waveform": {"type": "table", "times_s": times, "values": volts}},
        r("R0", "s", "c", r0),
        {"type": "switch", "name": "S1", "nodes": ["c", "n"], "close_time_s": ts_us * 1e-6},
        r("RL", "n", "gnd", rl),
        r("RA", "n", "p", ra),
        r("RB", "p", "gnd", rb),
        r("RC", "n", "q", rc),
        r("RD", "q", "gnd", rd),
        gap("G1", "gnd", gaps[0]),
        gap("G2", "q", gaps[1]),
    ])
}

#[test]
fn a_gap_put_in_reverse_by_the_sparkover_of_another_does_not_undo_it() {
    // At the closing G1 is beyond its 138.9 V, and G2 below its 81.0 V. The
    // sparkover of G1 puts more than that on G2, against its voltage before. Both
    // spark over at the closing with steps of 10 ns, under both methods; the
    // trial steps that found it were passed over for the direction of G2.
    let components = gaps_between_dividers(
        100.0,
        [&[0.0, 100.0, 101.452], &[-378.7, -378.7, -129.168]],
        [1.14267, 95.5281, 7.49441, 6.55993, 13.6116, 6.59767],
        [(138.855, 1.07562), (80.9538, 2.15781)],
    );
    let outputs = json!([{"type": "branch_current", "component": "G1"}]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths_with(method, 1e-5, 3e-4, &components, &json!([]), &outputs) {
            for name in ["G1", "G2"] {
                let closed = times_of(&out, name, "close");
                assert_eq!(closed.len(), 1, "{method} {name}");
                assert!(
                    (closed[0] - 1e-4).abs() < 1e-8,
                    "{method} {name}: {closed:?}"
                );
            }
        }
    }
}

#[test]
fn the_solution_at_the_instant_takes_the_factors_of_the_present_states() {
    // G2 sparks over at the closing with steps of 10 ns, under both methods, and
    // clears 57 ns later. With the factors of other states than those of the trial
    // step, the solution at the instant missed it.
    let ts = 102.1163986158899;
    let components = gaps_between_dividers(
        ts,
        [
            &[0.0, 102.116, 102.218, 102.474],
            &[111.488, 111.488, -87.1743, -21.7944],
        ],
        [6.20492, 40.9787, 2.97116, 4.62524, 37.114, 17.4495],
        [(43.3609, 0.18373), (6.3429, 30.1823)],
    );
    let outputs = json!([{"type": "branch_current", "component": "G2"}]);
    for method in ["trapezoidal", "2s-dirk"] {
        for out in run_both_paths_with(method, 1e-5, 3e-4, &components, &json!([]), &outputs) {
            let closed = times_of(&out, "G2", "close");
            assert!((closed[0] - ts * 1e-6).abs() < 1e-8, "{method}: {closed:?}");
        }
    }
}

#[test]
fn with_grid_a_thyristor_is_not_fired_by_a_voltage_that_is_over_within_the_step() {
    // S1 puts 200 V on the antiparallel T1 and T2 and on the gap G1 at 100 us; the
    // source is at -100 V 50 ns later. T1 conducts for 0.17 us then (steps of 1
    // ns, both methods). Fired with `grid` it would hold off T2 and G1 for a whole
    // step; so it is asked with `interpolated` only (#360).
    //
    // At 110 us the circuit has been at rest for 80 of its time constants (60 uH
    // over 50 ohm, 2 nF behind 15 ohm): -100 V behind 15 ohm lie on T2 with 50 ohm
    // and on G1 with 1 ohm, and T1 blocks. The two half steps of backward Euler
    // that follow the closing leave (1 + 5 us/1.2 us)^-2 = 3.7 % of the change.
    let components = json!([
        {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
         "waveform": {"type": "table", "times_s": [0.0, 1e-4, 1.0005e-4], "values": [200.0, 200.0, -100.0]}},
        {"type": "resistor", "name": "R0", "nodes": ["s", "c"], "resistance_ohm": 15.0},
        {"type": "switch", "name": "S1", "nodes": ["c", "n"], "close_time_s": 1e-4},
        {"type": "thyristor", "name": "T1", "nodes": ["n", "k"], "gate": "g"},
        {"type": "thyristor", "name": "T2", "nodes": ["k", "n"], "gate": "g"},
        {"type": "resistor", "name": "R1", "nodes": ["k", "m"], "resistance_ohm": 50.0},
        {"type": "inductor", "name": "L1", "nodes": ["m", "gnd"], "inductance_h": 6e-5},
        {"type": "capacitor", "name": "CN", "nodes": ["n", "gnd"], "capacitance_f": 2e-9},
        {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n", "gnd"], "sparkover_voltage_v": 70.0,
         "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0], "symmetric": true}},
    ]);
    let v = -100.0 / 15.0 / (1.0 / 15.0 + 1.0 / 50.0 + 1.0);
    let expected = [0.0, -v / 50.0, v];
    let names = ["T1", "T2", "G1"];
    for method in ["trapezoidal", "2s-dirk"] {
        for divided in [false, true] {
            let mut all = components.as_array().unwrap().clone();
            if divided {
                all.extend(line_apart());
            }
            let out = run_model(&json!({
                "format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 2.2e-4, "method": method,
                               "switching": "grid", "partitioning": "every_line"},
                "components": all,
                "controls": [{"type": "constant", "name": "g", "value": 1.0}],
                "outputs": names.map(|n| json!({"type": "branch_current", "component": n})),
            }));
            assert_eq!(out.stats.switching_by_parts, divided);
            assert_eq!(
                times_of(&out, "T1", "close"),
                [0.0; 0],
                "{method} {divided}"
            );
            let row = out
                .t
                .iter()
                .position(|t| (t - 1.1e-4).abs() < 1e-9)
                .unwrap();
            for (k, expected) in expected.iter().enumerate() {
                let i = out.rows[row][k];
                let close = (i - expected).abs() < 0.05 * expected.abs().max(0.01);
                assert!(
                    close,
                    "{method} {divided} {}: {i}, not {expected}",
                    names[k]
                );
            }
        }
    }
}

#[test]
fn factors_of_states_before_a_refused_matrix_are_not_used() {
    // S0 lets go of x while E2 is still 0 V: with the sources at that instant,
    // where the open gap (or the gated thyristor) is asked, the arrester Z
    // leaves its steep segment, and the matrix of the flat one (Rm beside about
    // 1e-6 S) is not unique to working precision. The run went on with the
    // factors of the steep segment and the currents of the flat one: 1 V where
    // Z holds 101 V. (The sparse solver finds the matrix of t = 0+ singular.) An
    // action within a step leaves a shorter rest of it, whose coefficient is not
    // that of the regular stages: the factors in use are then the other ones.
    // At the instant the inductor pulls x to the lower knee of Z, beyond the
    // sparkover voltage of the gap and forward for the thyristor: where neither
    // can turn on, the run goes on
    // (`a_gap_that_cannot_be_asked_at_the_instant_is_asked_by_sums`).
    let gap = json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
        "sparkover_voltage_v": 550.0,
        "characteristic": {"type": "table", "voltage_v": [10.0, 20.0], "current_a": [10.0, 20.0],
            "symmetric": true}});
    let thyristor = json!({"type": "thyristor", "name": "T", "nodes": ["gnd", "x"], "gate": "on"});
    for method in ["2s-dirk", "trapezoidal"] {
        for (kind, latch) in [("gap", &gap), ("thyristor", &thyristor)] {
            for (divided, at) in [(false, 5e-5), (true, 5e-5), (false, 5.3e-5), (true, 5.3e-5)] {
                let mut c = vec![
                    json!({"type": "voltage_source", "name": "E2", "nodes": ["s", "gnd"],
                            "waveform": {"type": "table", "times_s": [0.0, at, at + 1e-3],
                                "values": [0.0, 0.0, 1e8]}}),
                    json!({"type": "resistor", "name": "R2", "nodes": ["s", "x"],
                            "resistance_ohm": 1e6}),
                    json!({"type": "controlled_switch", "name": "S0", "nodes": ["x", "e0"],
                            "gate": "hold"}),
                    json!({"type": "voltage_source", "name": "E0", "nodes": ["e0", "gnd"],
                            "waveform": {"type": "dc", "value": 500.0}}),
                    json!({"type": "inductor", "name": "Lb", "nodes": ["y", "gnd"],
                            "inductance_h": 10.0}),
                    json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                            "characteristic": {"type": "table",
                                "voltage_v": [-601.0, -600.0, 0.0, 100.0, 101.0],
                                "current_a": [-1.0, -1e-4, 0.0, 1e-4, 1.0], "symmetric": false}}),
                    json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"],
                            "resistance_ohm": 1e-9}),
                    latch.clone(),
                ];
                c.extend(common::taken_back("y", 50.0));
                if divided {
                    c.extend(line_apart());
                }
                let m = json!({
                    "format": "openkeito-model", "version": "0.24",
                    "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "method": method,
                        "linear_solver": "dense", "switching": "interpolated",
                        "partitioning": if divided { "every_line" } else { "off" }},
                    "components": c,
                    "controls": [
                        {"type": "step", "name": "hold", "time_s": at, "before": 1.0,
                         "after": 0.0},
                        {"type": "constant", "name": "on", "value": 1.0}],
                    "outputs": [{"type": "node_voltage", "node": "x"}],
                });
                let what = format!("{method}, {kind}, divided {divided}, at {at}");
                let e = try_run(&m)
                    .err()
                    .unwrap_or_else(|| panic!("{what}: completed"));
                let e = e.to_diagnostic();
                assert_eq!(e.code, "E208", "{what}: {e:?}");
                // Before the end of the step that follows the action.
                let time_s = e
                    .message
                    .split("t = ")
                    .nth(1)
                    .and_then(|m| m.split(' ').next());
                let time_s: f64 = time_s.and_then(|v| v.parse().ok()).expect("a time");
                assert!((at..6e-5).contains(&time_s), "{what}: {e:?}");
            }
        }
    }
}

#[test]
fn hints_of_refused_matrices_name_a_very_small_resistance_as_a_cause() {
    // Z lies on its flat segment from the opening of S0 until E2 rises, so the
    // steps themselves need the refused matrix. Rm is the cause, and the hints of E208
    // (dense) and E200 (sparse) must not only ask for one more small resistance.
    // The run completes once Rm is larger, or left out and its nodes joined.
    let run = |solver: &str, rm: Option<f64>| {
        let y = if rm.is_some() { "y" } else { "x" };
        let mut c = vec![
            json!({"type": "voltage_source", "name": "E2", "nodes": ["s", "gnd"],
                "waveform": {"type": "table", "times_s": [0.0, 8e-5, 1.08e-3],
                    "values": [0.0, 0.0, 1.75e8]}}),
            json!({"type": "resistor", "name": "R2", "nodes": ["s", "x"], "resistance_ohm": 1e6}),
            json!({"type": "controlled_switch", "name": "S0", "nodes": ["x", "e0"], "gate": "hold"}),
            json!({"type": "voltage_source", "name": "E0", "nodes": ["e0", "gnd"],
                "waveform": {"type": "dc", "value": 0.0}}),
            json!({"type": "inductor", "name": "Lb", "nodes": [y, "gnd"], "inductance_h": 10.0}),
            json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                "characteristic": {"type": "table", "voltage_v": [100.0, 101.0],
                    "current_a": [1e-4, 1.0], "symmetric": true}}),
            json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
                "sparkover_voltage_v": 5000.0,
                "characteristic": {"type": "table", "voltage_v": [10.0, 20.0],
                    "current_a": [10.0, 20.0], "symmetric": true}}),
        ];
        c.extend(common::taken_back(y, 50.0));
        if let Some(rm) = rm {
            c.push(
                json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"],
                "resistance_ohm": rm}),
            );
        }
        try_run(&json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1.2e-4, "method": "2s-dirk",
                "linear_solver": solver, "switching": "interpolated", "partitioning": "off"},
            "components": c,
            "controls": [{"type": "step", "name": "hold", "time_s": 5e-5, "before": 1.0,
                "after": 0.0}],
            "outputs": [{"type": "node_voltage", "node": "x"}],
        }))
    };
    for (solver, code) in [("dense", "E208"), ("sparse", "E200")] {
        let e = run(solver, Some(1e-9)).err().expect("a refused matrix");
        let e = e.to_diagnostic();
        assert_eq!(e.code, code, "{e:?}");
        assert!(e.hint.contains("very small resistance"), "{e:?}");
        assert!(
            e.hint.contains("make that one larger, or leave it out"),
            "{e:?}"
        );
        for rm in [Some(1e-6), None] {
            let out = run(solver, rm).unwrap_or_else(|e| panic!("{rm:?}: {:?}", e.to_diagnostic()));
            let v = out.rows.last().unwrap()[0];
            // E2 has reached 7 MV and drives 7 A through R2 into Z, whose last
            // segment (1 ohm) goes on from 1 A at 101 V.
            assert!((v - 107.0).abs() < 0.01, "{solver}, {rm:?}: {v}");
        }
    }
}

/// The circuit of `factors_of_states_before_a_refused_matrix_are_not_used` with
/// the arrester table `z` and a gap of `sparkover_v`: at `at` the inductor pulls x
/// down to the lower knee of the arrester, and at the end of the step the source
/// holds it at the upper one.
fn arrester_lets_go(
    (method, divided, at): (&str, bool, f64),
    z: (&[f64], &[f64]),
    sparkover_v: f64,
) -> Value {
    let mut c = vec![
        json!({"type": "voltage_source", "name": "E2", "nodes": ["s", "gnd"],
                "waveform": {"type": "table", "times_s": [0.0, at, at + 1e-3],
                    "values": [0.0, 0.0, 1e8]}}),
        json!({"type": "resistor", "name": "R2", "nodes": ["s", "x"], "resistance_ohm": 1e6}),
        json!({"type": "controlled_switch", "name": "S0", "nodes": ["x", "e0"], "gate": "hold"}),
        json!({"type": "voltage_source", "name": "E0", "nodes": ["e0", "gnd"],
                "waveform": {"type": "dc", "value": 500.0}}),
        json!({"type": "inductor", "name": "Lb", "nodes": ["y", "gnd"], "inductance_h": 10.0}),
        json!({"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                "characteristic": {"type": "table", "voltage_v": z.0, "current_a": z.1,
                    "symmetric": false}}),
        json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-9}),
        json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
                "sparkover_voltage_v": sparkover_v,
                "characteristic": {"type": "table", "voltage_v": [10.0, 20.0],
                    "current_a": [10.0, 20.0], "symmetric": true}}),
    ];
    c.extend(common::taken_back("y", 50.0));
    if divided {
        c.extend(line_apart());
    }
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "method": method,
            "linear_solver": "dense", "switching": "interpolated",
            "partitioning": if divided { "every_line" } else { "off" }},
        "components": c,
        "controls": [{"type": "step", "name": "hold", "time_s": at, "before": 1.0, "after": 0.0}],
        "outputs": [{"type": "node_voltage", "node": "x"}],
    })
}

#[test]
fn a_gap_that_cannot_be_asked_at_the_instant_is_asked_by_sums() {
    // The matrix with the sources at the instant is refused (E208), because the
    // arrester lies on its flat segment there. The gap is still found below its
    // sparkover voltage, and the run goes on with the segment of the settled
    // solution: at the end the current of the source, less that of the inductor,
    // flows through the upper knee of the arrester (#407).
    let symmetric = [-101.0, -100.0, 0.0, 100.0, 101.0];
    let current = [-1.0, -1e-4, 0.0, 1e-4, 1.0];
    for method in ["2s-dirk", "trapezoidal"] {
        for divided in [false, true] {
            for at in [5e-5, 5.3e-5] {
                let what = format!("{method}, divided {divided}, at {at}");
                let run = (method, divided, at);
                let m = arrester_lets_go(run, (&symmetric, &current), 5000.0);
                let result = try_run(&m).unwrap_or_else(|e| panic!("{what}: {e:?}"));
                let source_a = 1e8 * (2e-4 - at) / 1e-3 / 1e6;
                let expected = 100.0 + source_a;
                let last = result.rows.last().unwrap()[0];
                // The inductor and R2 take about 1e-3 A at a slope of about 1 ohm.
                assert!((last - expected).abs() < 5e-3, "{what}: {last}, {expected}");
                let codes: Vec<_> = result.stats.warnings.iter().map(|w| w.code).collect();
                assert_eq!(codes, ["W226"], "{what}: {:?}", result.stats.warnings);
                let message = &result.stats.warnings[0].message;
                assert!(
                    message.contains(&format!("at t = {at:e} s is not unique")),
                    "{message}"
                );

                // Its lower knee at -600 V, x falls beyond the 550 V of the gap at
                // the instant. The trial step does not show it, so the run may not
                // go on.
                let below = [-601.0, -600.0, 0.0, 100.0, 101.0];
                let m = arrester_lets_go(run, (&below, &current), 550.0);
                let e = try_run(&m).err();
                let e = e
                    .unwrap_or_else(|| panic!("{what}: completed"))
                    .to_diagnostic();
                assert_eq!(e.code, "E208", "{what}: {e:?}");
            }
        }
    }
}

#[test]
fn a_gap_that_cannot_be_asked_over_a_short_time_is_reported() {
    // S lets go of x. With the sources at that instant the gap G is beyond its
    // sparkover voltage, and shorter and shorter trial steps look for it. The
    // shorter the step, the less the inductor holds x and y: with a tiny Rm between
    // them the matrix is refused (E208) before a step finds the gap. The run went on
    // with G open, without a word (#411). With 1e-3 ohm G sparks over.
    // In the first circuit the next look at the instant is refused too, in the
    // second, whose arrester stands on a diode, only the trial steps are.
    let circuit = |diode: bool, rm: f64| {
        let (at, slope, r, held_v, l, sparkover_v) = if diode {
            (3e-5, 1.04e12, 5.497e6, 329.95, 3.048, 243.12)
        } else {
            (4e-5, 2e10, 5.6e6, 39.65, 0.63, 25.255)
        };
        let (z, gap_a) = if diode {
            let v = json!([223.6, 238.80256, 258.24906]);
            let i = json!([0.006538064, 0.40693806, 15.516938]);
            ((v, i), [9.855, 137.0])
        } else {
            (
                (json!([16.65, 17.19]), json!([7.2e-6, 1.081])),
                [0.757, 410.1],
            )
        };
        let mut c = vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                "waveform": {"type": "table", "times_s": [0.0, at, at + 1e-3],
                    "values": [0.0, 0.0, slope * 1e-3]}}),
            json!({"type": "resistor", "name": "R", "nodes": ["s", "x"], "resistance_ohm": r}),
            json!({"type": "voltage_source", "name": "H", "nodes": ["e", "gnd"],
                "waveform": {"type": "dc", "value": held_v}}),
            json!({"type": "switch", "name": "S", "nodes": ["x", "e"], "initially_closed": true,
                "open_at_current_zero": false, "open_time_s": at}),
            json!({"type": "nonlinear_resistor", "name": "Z",
                "nodes": ["x", if diode { "m" } else { "gnd" }],
                "characteristic": {"type": "table", "voltage_v": z.0, "current_a": z.1,
                    "symmetric": true}}),
            json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": rm}),
            json!({"type": "inductor", "name": "L", "nodes": ["y", "gnd"], "inductance_h": l}),
            json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "e"],
                "sparkover_voltage_v": sparkover_v,
                "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                    "current_a": gap_a, "symmetric": true}}),
            // A part of its own.
            json!({"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
                "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "resistor", "name": "R9", "nodes": ["s9", "gnd"],
                "resistance_ohm": 1.0}),
        ];
        c.extend(common::taken_back("y", 50.0));
        if diode {
            c.push(json!({"type": "diode", "name": "D", "nodes": ["m", "gnd"],
                "off_resistance_ohm": 1.711e6}));
        }
        json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-4, "method": "2s-dirk",
                "linear_solver": "dense", "switching": "interpolated",
                "partitioning": "every_line"},
            "components": c,
            "outputs": [{"type": "node_voltage", "node": "x"}],
        })
    };
    for (diode, whole) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("diode {diode}, whole {whole}");
        let run = |rm: f64| {
            let text = circuit(diode, rm).to_string();
            let loaded = openkeito_model::load_str(&text).expect("model is valid");
            let sim = openkeito_core::Simulator::from_model(&loaded.model).expect("circuit builds");
            let result = try_run_sim(sim.with_whole_switching(whole), 1e-5);
            result.unwrap_or_else(|e| panic!("{what}, {rm}: {:?}", e.to_diagnostic()))
        };
        let sound = run(1e-3).stats;
        assert!(sound.warnings.is_empty(), "{what}: {:?}", sound.warnings);
        assert!(sound.events.iter().any(|e| e.component == "G"), "{what}");
        let warnings = run(if diode { 9e-10 } else { 2e-9 }).stats.warnings;
        let codes: Vec<_> = warnings.iter().map(|w| w.code).collect();
        assert_eq!(codes, ["W226"], "{what}: {warnings:?}");
        let message = &warnings[0].message;
        assert!(message.contains("is not known"), "{message}");
    }
}

/// The warnings of `components` with the resistance `rm` between a and b, or with
/// the two as one node, with a part of its own beside them.
fn warnings_with(
    components: &[Value],
    rm: Option<f64>,
    (h, solver, gate): (f64, &str, Value),
    whole: bool,
) -> Vec<(&'static str, String)> {
    let mut c = components.to_vec();
    match rm {
        Some(ohm) => c.push(
            json!({"type": "resistor", "name": "Rm", "nodes": ["a", "b"],
            "resistance_ohm": ohm}),
        ),
        None => {
            for e in &mut c {
                for key in ["nodes", "control", "output"] {
                    let nodes = e.get_mut(key).and_then(Value::as_array_mut);
                    for node in nodes.into_iter().flatten() {
                        if node == "b" {
                            *node = json!("a");
                        }
                    }
                }
            }
        }
    }
    warnings_of(
        &json!({
            "simulation": {"time_step_s": h, "end_time_s": 25.0 * h, "method": "2s-dirk",
                "linear_solver": solver, "switching": "interpolated",
                "partitioning": "every_line"},
            "components": c, "controls": [gate],
            "outputs": [{"type": "node_voltage", "node": "a"}],
        }),
        whole,
    )
}

/// The warnings of `model`, with a part of its own beside it: without one the part
/// path is not taken.
fn warnings_of(model: &Value, whole: bool) -> Vec<(&'static str, String)> {
    let mut model = model.clone();
    model["format"] = "openkeito-model".into();
    model["version"] = "0.24".into();
    let c = model["components"].as_array_mut().unwrap();
    c.push(
        json!({"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
        "waveform": {"type": "dc", "value": 1.0}}),
    );
    c.push(
        json!({"type": "resistor", "name": "R9", "nodes": ["s9", "gnd"], "resistance_ohm": 1.0}),
    );
    let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
    let sim = openkeito_core::Simulator::from_model(&loaded.model).expect("circuit builds");
    let h = model["simulation"]["time_step_s"].as_f64().unwrap();
    let result = try_run_sim(sim.with_whole_switching(whole), h);
    let result = result.unwrap_or_else(|e| panic!("{:?}", e.to_diagnostic()));
    let warnings = result.stats.warnings.iter();
    warnings.map(|w| (w.code, w.message.clone())).collect()
}

#[test]
fn a_gap_that_sparks_over_with_all_diodes_at_once_is_reported() {
    // At t = 0 the matrix is singular on the way to the states with the gap decided
    // last. It is then decided together with the thyristor beside it, and sparks over,
    // which it does not without Rm. That was passed over without a word (#411).
    let thyristor = |name: &str, nodes: [&str; 2], off_ohm: f64| {
        json!({"type": "thyristor", "name": name, "nodes": nodes, "gate": "k",
               "off_resistance_ohm": off_ohm})
    };
    let components = [
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "sine", "amplitude": 100327.5365903918, "frequency_hz": 50.0,
                "phase_deg": 8.668641423015572}}),
        json!({"type": "resistor", "name": "R", "nodes": ["s", "n"], "resistance_ohm": 0.1087}),
        json!({"type": "capacitor", "name": "C", "nodes": ["m", "n"], "capacitance_f": 8.451e-10}),
        thyristor("T1", ["a", "gnd"], 84620000.0),
        thyristor("T2", ["b", "m"], 264100000.0),
        json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["b", "m"],
            "sparkover_voltage_v": 5673.1,
            "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                "current_a": [0.01931, 265.4], "symmetric": true}}),
        json!({"type": "diode", "name": "D", "nodes": ["m", "gnd"]}),
    ];
    let gate = json!({"type": "constant", "name": "k", "value": 1.0});
    for whole in [false, true] {
        let run = |rm| warnings_with(&components, rm, (1e-5, "dense", gate.clone()), whole);
        assert_eq!(run(None), [], "whole {whole}");
        let found = run(Some(4.6e-6));
        assert_eq!(found.len(), 1, "whole {whole}: {found:?}");
        assert_eq!(found[0].0, "W226", "whole {whole}: {found:?}");
        assert!(found[0].1.contains("settled all at once"), "{found:?}");
    }
}

#[test]
fn a_gap_that_sparks_over_with_all_diodes_at_once_is_reported_after_an_action() {
    // As above, where S opens: an instant after t = 0, on the path of the parts too.
    let source = |name: &str, node: &str, waveform: Value| {
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
               "waveform": waveform})
    };
    let resistor = |name: &str, nodes: [&str; 2], ohm: f64| json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm});
    let gap = |name: &str, nodes: [&str; 2], sparkover_v: f64, current_a: [f64; 2]| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": nodes,
               "sparkover_voltage_v": sparkover_v,
               "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                   "current_a": current_a, "symmetric": true}})
    };
    let mut components = vec![
        source(
            "E1",
            "s0",
            json!({"type": "table", "times_s": [0.0, 4e-4, 4.25e-4],
            "values": [0.0, 0.0, -55.340716250788574]}),
        ),
        resistor("R1", ["s0", "n"], 110.2),
        source(
            "E2",
            "s1",
            json!({"type": "dc", "value": 72.74220502234252}),
        ),
        resistor("R2", ["s1", "n"], 153.7),
        json!({"type": "switch", "name": "S", "nodes": ["a", "gnd"], "initially_closed": true,
            "open_time_s": 5.5e-4, "open_at_current_zero": false}),
        json!({"type": "inductor", "name": "L", "nodes": ["m", "n_"], "inductance_h": 0.008624}),
        gap("G1", ["n_", "a"], 59.988, [0.3144, 523.5]),
        gap("G2", ["b", "n"], 61.623, [0.08029, 436.8]),
        json!({"type": "diode", "name": "D", "nodes": ["m", "a"],
            "off_resistance_ohm": 404900000.0}),
        resistor("Rn", ["n_", "n"], 7.749e-9),
    ];
    components.extend(common::taken_back("b", 20.0));
    let gate = json!({"type": "constant", "name": "k", "value": 1.0});
    for whole in [false, true] {
        let run = (5e-5, "dense", gate.clone());
        let found = warnings_with(&components, Some(4.243e-10), run, whole);
        let found: Vec<_> = found.iter().filter(|w| w.0 == "W226").collect();
        assert_eq!(found.len(), 1, "whole {whole}");
        assert!(found[0].1.contains("settled all at once"), "{found:?}");
    }
}

#[test]
fn a_start_that_no_second_solution_confirms_is_reported() {
    // The matrix of the second solution at t = 0+ is singular over every interval
    // (W222), and the run starts from the nodal equations, which nothing confirms
    // (`Answer::nodal`). It is a long way off, and did not say so (#411).
    let diode = |name: &str, nodes: [&str; 2], off_ohm: f64| json!({"type": "diode", "name": name, "nodes": nodes, "off_resistance_ohm": off_ohm});
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
            "waveform": {"type": "dc", "value": 4666.578025792129}}),
        json!({"type": "resistor", "name": "R", "nodes": ["s", "n"], "resistance_ohm": 181200.0}),
        diode("D1", ["m", "gnd"], 647700000.0),
        diode("D2", ["n", "m"], 22300000.0),
        json!({"type": "inductor", "name": "L", "nodes": ["b", "gnd"], "inductance_h": 2.113}),
        json!({"type": "nonlinear_resistor", "name": "G", "nodes": ["m", "a"],
            "sparkover_voltage_v": 496.96,
            "characteristic": {"type": "table", "voltage_v": [1.0, 2.0],
                "current_a": [1.48, 59.01], "symmetric": true}}),
        json!({"type": "thyristor", "name": "T", "nodes": ["n", "b"], "gate": "k",
            "off_resistance_ohm": 61990000.0}),
    ];
    components.extend(common::taken_back("b", 100.0));
    let gate = json!({"type": "step", "name": "k", "time_s": 1e-9, "before": 0.0, "after": 1.0});
    for whole in [false, true] {
        let run = |rm| warnings_with(&components, rm, (5e-5, "sparse", gate.clone()), whole);
        assert_eq!(run(None), [], "whole {whole}");
        let found = run(Some(5.966e-9));
        let codes: Vec<_> = found.iter().map(|w| w.0).collect();
        // The gate acts at its own time, 2e-5 of a step after t = 0 (ADR 0034): the
        // matrix of the part up to it is refused, which W276 tells.
        assert_eq!(codes, ["W222", "W226", "W276"], "whole {whole}: {found:?}");
        let message = &found[1].1;
        assert!(message.contains("could not be confirmed"), "{found:?}");
        // It names what is at the node that cannot be determined.
        assert!(
            message.contains("singular at ") && message.contains("Rm"),
            "{found:?}"
        );
    }
}

#[test]
fn failures_that_leave_nothing_open_have_no_warning() {
    // Random circuits, made smaller. Each meets one of the failures of W226, but not what
    // makes it worth a warning (#411, ADR 0039).
    for (what, text) in [
        (
            // At 2e-6 s, on the path of the parts too.
            "settled all at once, and no gap sparks over by it",
            r#"{"simulation": {"time_step_s": 1e-06, "end_time_s": 2.5e-05, "method": "trapezoidal", "switching": "interpolated", "linear_solver": "dense", "partitioning": "every_line"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "table", "times_s": [0.0, 1e-06, 4e-06], "values": [0.0, 0.0, -1531.3088698797255]}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 470700.0},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "sine", "amplitude": 647.1696713259798, "frequency_hz": 50.0, "phase_deg": 303.59403156768275}},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n4"], "resistance_ohm": 6265.0},
  {"type": "capacitor", "name": "C1", "nodes": ["n0", "n1"], "capacitance_f": 1.785e-14, "initial_voltage_v": 0.0},
  {"type": "switch", "name": "S1", "nodes": ["n3", "gnd"], "initially_closed": false, "close_time_s": 2e-06},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n3", "n4"], "characteristic": {"type": "table", "voltage_v": [1087.4955, 1105.8742, 1117.3089, 1184.0569], "current_a": [0.016479701, 1.8457266, 232.00783, 5674.9115], "symmetric": true}},
  {"type": "controlled_switch", "name": "S2", "nodes": ["n5", "n1_"], "gate": "g1", "off_resistance_ohm": 2034000000.0},
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n1", "n3"], "sparkover_voltage_v": 449.36, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.4989, 25.87], "symmetric": true}},
  {"type": "thyristor", "name": "T1", "nodes": ["n5", "n4"], "gate": "g2", "off_resistance_ohm": 697800000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n1_", "n1"], "resistance_ohm": 1.211e-08}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}, {"type": "step", "name": "g2", "time_s": 1e-09, "before": 0.0, "after": 1.0}],
 "outputs": [{"type": "branch_current", "component": "T1"}]}"#,
        ),
        (
            "the same at t = 0, after operating points that do not settle",
            r#"{"simulation": {"time_step_s": 5e-05, "end_time_s": 0.00125, "method": "2s-dirk", "switching": "interpolated", "linear_solver": "dense", "partitioning": "every_line"},
 "components": [
  {"type": "nonlinear_resistor", "name": "Z3", "nodes": ["n3", "n1_"], "characteristic": {"type": "table", "voltage_v": [1310.309, 1402.083, 1413.5955, 1568.9497, 1572.3276], "current_a": [0.0010882965, 0.0059736596, 0.009674939, 0.025861112, 3.7317585], "symmetric": true}},
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": -19304.48190655579}},
  {"type": "nonlinear_resistor", "name": "Z4", "nodes": ["n4", "n1"], "characteristic": {"type": "table", "voltage_v": [2998.71, 3132.8723, 3186.695, 3274.9665], "current_a": [5.0036876e-05, 0.00037267466, 0.070211905, 0.31230255], "symmetric": true}},
  {"type": "inductor", "name": "L2", "nodes": ["n0", "n1"], "inductance_h": 0.975},
  {"type": "resistor", "name": "R2", "nodes": ["s1", "n4"], "resistance_ohm": 39700000.0},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 1059000.0},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n1_", "n2"], "characteristic": {"type": "table", "voltage_v": [1678.82, 2490.6974, 2496.3637, 2517.9547], "current_a": [0.052743324, 0.084362947, 0.093018585, 0.26705636], "symmetric": true}},
  {"type": "resistor", "name": "Rm1", "nodes": ["n1_", "n1"], "resistance_ohm": 9.753e-12},
  {"type": "nonlinear_resistor", "name": "Z2", "nodes": ["n4", "n0"], "characteristic": {"type": "table", "voltage_v": [8876.01, 8974.2674, 9376.8531], "current_a": [0.00011061827, 0.0083870772, 0.01453816], "symmetric": true}},
  {"type": "voltage_source", "name": "E2", "nodes": ["s1", "gnd"], "waveform": {"type": "dc", "value": -17880.161863168687}},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n2", "n4"], "sparkover_voltage_v": 19319.0, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.03332, 135.2], "symmetric": true}},
  {"type": "controlled_switch", "name": "S2", "nodes": ["n1", "gnd"], "gate": "g2", "off_resistance_ohm": 29900000.0}],
 "controls": [{"type": "constant", "name": "g2", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G1"}]}"#,
        ),
        (
            "a short time refused at t = 0, and every gap sparks over at another",
            r#"{"simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "trapezoidal", "switching": "grid", "linear_solver": "dense", "partitioning": "every_line"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": -138566.45638795698}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 194.5},
  {"type": "inductor", "name": "L1", "nodes": ["gnd", "n1"], "inductance_h": 0.2344},
  {"type": "capacitor", "name": "C1", "nodes": ["n0", "n1"], "capacitance_f": 1.164e-11, "initial_voltage_v": 95425.57902092098},
  {"type": "diode", "name": "D1", "nodes": ["gnd", "n2"], "off_resistance_ohm": 1707000000.0},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n1_", "n2"], "sparkover_voltage_v": 11365.0, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [2.297, 154.4], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "G2", "nodes": ["n0", "n2"], "sparkover_voltage_v": 35789.0, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.2218, 22.92], "symmetric": true}},
  {"type": "resistor", "name": "Rm1", "nodes": ["n1_", "n1"], "resistance_ohm": 5.884e-12}],
 "controls": [],
 "outputs": [{"type": "branch_current", "component": "G2"}]}"#,
        ),
        (
            "operating points that do not settle over a short time at t = 0 (E205)",
            r#"{"simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "trapezoidal", "switching": "interpolated", "linear_solver": "dense", "partitioning": "every_line"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": -3292.0191581816316}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 222600.0},
  {"type": "controlled_switch", "name": "S1", "nodes": ["gnd", "n1"], "gate": "g1", "off_resistance_ohm": 4896000000.0},
  {"type": "nonlinear_resistor", "name": "G1", "nodes": ["n1", "n3"], "sparkover_voltage_v": 2581.0, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.02729, 36.04], "symmetric": true}},
  {"type": "resistor", "name": "R3", "nodes": ["n2", "n4"], "resistance_ohm": 19840000.0},
  {"type": "capacitor", "name": "C2", "nodes": ["n5", "n4"], "capacitance_f": 5.183e-14, "initial_voltage_v": 0.0},
  {"type": "resistor", "name": "R4", "nodes": ["n3", "n0"], "resistance_ohm": 12340000.0},
  {"type": "inductor", "name": "L2", "nodes": ["n5", "n4"], "inductance_h": 88.34},
  {"type": "nonlinear_resistor", "name": "G3", "nodes": ["n1", "n5_"], "sparkover_voltage_v": 1920.3, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.06583, 779.1], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "G5", "nodes": ["gnd", "n0"], "sparkover_voltage_v": 9105.2, "characteristic": {"type": "table", "voltage_v": [1.0, 2.0], "current_a": [0.7622, 43.76], "symmetric": true}},
  {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["n3", "n4"], "characteristic": {"type": "table", "voltage_v": [198.8084, 297.55653, 307.34614, 309.6202], "current_a": [1.7814373e-05, 6.8834736e-05, 0.00012260155, 0.019076801], "symmetric": true}},
  {"type": "resistor", "name": "Rm1", "nodes": ["n5_", "n5"], "resistance_ohm": 6.861e-09}],
 "controls": [{"type": "constant", "name": "g1", "value": 1.0}],
 "outputs": [{"type": "branch_current", "component": "G5"}]}"#,
        ),
    ] {
        let model = serde_json::from_str(text).unwrap();
        for whole in [false, true] {
            assert_eq!(warnings_of(&model, whole), [], "{what}, whole {whole}");
        }
    }
}

#[test]
fn a_short_time_without_operating_points_has_no_warning() {
    // As in `an_instant_without_a_solution_is_not_asked_by_sums_by_parts_either`, no
    // voltage of x satisfies the circuit below -10 A, and the source passes that value within
    // 0.3 us of t1. The gap waits for the diode, which holds y at 50 V, and is asked again over
    // shorter and shorter times. Over the shortest ones nothing settles (E205). That is no
    // refused matrix: there is no W226 (#413 is to decide on it), on either path.
    for method in ["2s-dirk", "trapezoidal"] {
        for t1 in [5e-5, 5.3e-5] {
            let resistor = |name: &str, a: &str, b: &str, ohm: f64| {
                let nodes = [a, b];
                json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm})
            };
            let held = |name: &str, nodes: [&str; 2]| json!({"type": "controlled_switch", "name": name, "nodes": nodes, "gate": "hold"});
            let dc = |name: &str, node: &str, volts: f64| {
                json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
                       "waveform": {"type": "dc", "value": volts}})
            };
            let model = json!({
                "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "method": method,
                    "linear_solver": "dense", "switching": "interpolated",
                    "partitioning": "every_line"},
                "components": [
                    {"type": "current_source", "name": "J", "nodes": ["gnd", "x"],
                     "waveform": {"type": "table", "times_s": [0.0, 1e-5, t1, t1 + 1e-6],
                                  "values": [0.0, -12.0, -12.0, -5.0]}},
                    resistor("RJ", "x", "gnd", 1e7),
                    {"type": "vccs", "name": "N", "control": ["x", "gnd"], "output": ["gnd", "x"],
                     "transconductance_s": 0.1},
                    held("S0", ["x", "e0"]),
                    dc("E0", "e0", 150.0),
                    {"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                     "characteristic": {"type": "table", "symmetric": false,
                        "voltage_v": [-101.0, -100.0, 0.0, 100.0, 101.0],
                        "current_a": [-1.1e-4, -1e-4, 0.0, 1e-4, 1.0]}},
                    resistor("RC", "x", "y", 1e6),
                    {"type": "current_source", "name": "J2", "nodes": ["gnd", "y"],
                     "waveform": {"type": "dc", "value": 1.0}},
                    resistor("R2", "y", "gnd", 1e3),
                    held("S2", ["y", "gnd"]),
                    {"type": "diode", "name": "D", "nodes": ["y", "e2"]},
                    dc("E2", "e2", 50.0),
                    {"type": "nonlinear_resistor", "name": "G", "nodes": ["y", "gnd"],
                     "sparkover_voltage_v": 100.0,
                     "characteristic": {"type": "table", "symmetric": true,
                        "voltage_v": [1.0, 2.0], "current_a": [1.0, 2.0]}}],
                "controls": [{"type": "step", "name": "hold", "time_s": t1, "before": 1.0,
                              "after": 0.0}],
                "outputs": [{"type": "node_voltage", "node": "y"}],
            });
            for whole in [false, true] {
                let found = warnings_of(&model, whole);
                assert_eq!(found, [], "{method}, t1 = {t1}, whole {whole}");
            }
        }
    }
}

#[test]
fn a_start_whose_second_solution_does_not_settle_is_reported() {
    // Random circuits, made smaller. The second solution at t = 0+ is not singular here:
    // its refinement does not converge, or its operating points do not settle. The run
    // starts from the nodal equations, which can be far off, and did not say so (#411).
    for (why, text) in [
        (
            "its refinement does not converge",
            r#"{"simulation": {"time_step_s": 1e-05, "end_time_s": 0.0002, "method": "2s-dirk", "initialization": "none", "linear_solver": "dense", "switching": "interpolated", "partitioning": "every_line"},
 "components": [
  {"type": "resistor", "name": "Rt1", "nodes": ["b1", "x"], "resistance_ohm": 2.64373e-08},
  {"type": "nonlinear_inductor", "name": "M18", "nodes": ["b3", "n"], "current_a": [8.98061e-11, 6.73546e-10], "flux_linkage_wb": [3.4994629531e-10, 5.24919e-10]},
  {"type": "nonlinear_inductor", "name": "M14", "nodes": ["b1", "n"], "current_a": [4.56964e-11, 2.28482e-06], "flux_linkage_wb": [2.55815e-12, 2.55815e-08]},
  {"type": "nonlinear_inductor", "name": "M17", "nodes": ["b2", "b3"], "current_a": [0.00956562, 0.478281], "flux_linkage_wb": [0.000270141860765, 0.00270142]},
  {"type": "voltage_source", "name": "E1", "nodes": ["s1", "gnd"], "waveform": {"type": "sine", "amplitude": 25.5726, "frequency_hz": 60.0, "phase_deg": 111.934}},
  {"type": "inductor", "name": "L3", "nodes": ["s3", "b3"], "inductance_h": 5.77423e-05},
  {"type": "voltage_source", "name": "E3", "nodes": ["s3", "gnd"], "waveform": {"type": "sine", "amplitude": 29.1475, "frequency_hz": 60.0, "phase_deg": -68.0657}},
  {"type": "inductor", "name": "L1", "nodes": ["s1", "b1"], "inductance_h": 0.0537765}],
 "controls": [],
 "outputs": [{"type": "node_voltage", "node": "x"}]}"#,
        ),
        (
            "its operating points do not settle",
            r#"{"simulation": {"time_step_s": 1e-05, "end_time_s": 0.00025, "method": "trapezoidal", "switching": "grid", "linear_solver": "sparse", "partitioning": "every_line"},
 "components": [
  {"type": "voltage_source", "name": "E1", "nodes": ["s0", "gnd"], "waveform": {"type": "dc", "value": 58004.153291968156}},
  {"type": "resistor", "name": "R1", "nodes": ["s0", "n0"], "resistance_ohm": 2.0},
  {"type": "capacitor", "name": "C1", "nodes": ["n0", "n3"], "capacitance_f": 6e-11, "initial_voltage_v": 0.0},
  {"type": "nonlinear_resistor", "name": "YG2", "nodes": ["n2_", "n3"], "characteristic": {"type": "table", "voltage_v": [232.17173, 234.05928, 240.2993], "current_a": [0.0011275946, 0.0027569688, 0.014041242], "symmetric": true}},
  {"type": "resistor", "name": "R3", "nodes": ["n2", "n0"], "resistance_ohm": 4000000.0},
  {"type": "nonlinear_resistor", "name": "YG3", "nodes": ["n0", "n4"], "characteristic": {"type": "table", "voltage_v": [49.485364, 49.951318, 51.803513, 52.402361, 53.177392], "current_a": [1.931513e-05, 9.570647e-05, 0.0049776935, 0.063415815, 4.4613026], "symmetric": true}},
  {"type": "resistor", "name": "R8", "nodes": ["n3", "gnd"], "resistance_ohm": 2000.0},
  {"type": "resistor", "name": "Rm1", "nodes": ["n2_", "n2"], "resistance_ohm": 5e-10}],
 "controls": [],
 "outputs": [{"type": "node_voltage", "node": "n4"}]}"#,
        ),
    ] {
        let model = serde_json::from_str(text).unwrap();
        for whole in [false, true] {
            let mut found = warnings_of(&model, whole);
            // Under the trapezoidal rule the current of C1 (0.12 us beside a step of 10 us)
            // alternates, too (#385).
            found.retain(|w| w.0 != "W277");
            let codes: Vec<_> = found.iter().map(|w| w.0).collect();
            assert_eq!(codes, ["W226"], "{why}, whole {whole}: {found:?}");
            let message = &found[0].1;
            assert!(message.contains("could not be confirmed"), "{message}");
            assert!(message.contains(why), "{message}");
        }
    }
}

#[test]
fn parts_solved_before_the_one_that_fails_get_their_factors_again() {
    // Two circuits of their own, taken through the instant together
    // (`run_whole_switching`). S2 opens at 4e-5 s: with the sources at that
    // instant Z2 lies on its flat segment, and the matrix of its part is refused.
    // The part of the gap was solved before it, with other factors. Both go on
    // from the segments and the versions of before (#407).
    let arrester = |name: &str, node: &str, v: [f64; 2], i: [f64; 2]| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [node, "gnd"],
               "characteristic": {"type": "table", "voltage_v": v, "current_a": i,
                                  "symmetric": true}})
    };
    let ramp = |name: &str, node: &str, from: f64, to: f64, value: f64| {
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
               "waveform": {"type": "table", "times_s": [0.0, from, to],
                            "values": [0.0, 0.0, value]}})
    };
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| {
        let nodes = [a, b];
        json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm})
    };
    let mut gap = arrester("G1", "y1", [1.0, 2.0], [0.3515, 20.65]);
    gap["sparkover_voltage_v"] = 3686.8.into();
    let (z1, z2) = ([273.0, 348.621], [456.8, 464.41029]);
    let (i1, i2) = ([0.0677313, 15.077731], [0.1836336, 16.663634]);
    let model = json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-4, "method": "trapezoidal",
            "linear_solver": "dense", "switching": "interpolated",
            "partitioning": "every_line"},
        "components": [
            ramp("E1", "s1", 3e-5, 6e-5, 526116.96),
            resistor("R1", "s1", "x1", 3144000.0),
            arrester("Z1", "x1", z1, i1),
            resistor("Rm1", "x1", "y1", 2.28e-9),
            gap,
            ramp("E2", "s2", 4e-5, 7e-5, -23315985.0),
            resistor("R2", "s2", "x2", 3465000.0),
            {"type": "voltage_source", "name": "H2", "nodes": ["e2", "gnd"],
             "waveform": {"type": "dc", "value": -1775.710946649635}},
            {"type": "switch", "name": "S2", "nodes": ["x2", "e2"], "initially_closed": true,
             "open_at_current_zero": false, "open_time_s": 4e-5},
            arrester("Z2", "x2", z2, i2),
            resistor("Rm2", "x2", "y2", 4.41e-12)],
        "outputs": [{"type": "node_voltage", "node": "x1"},
                    {"type": "node_voltage", "node": "x2"}],
    });
    // The current of the source through the segment of the arrester.
    let held = |v: [f64; 2], i: [f64; 2], source: f64| {
        let slope = (v[1] - v[0]) / (i[1] - i[0]);
        v[0] + (source - i[0]) * slope
    };
    let expected = [
        held(z1, i1, 526116.96 / 3144000.0),
        -held(z2, i2, 23315985.0 / 3465000.0),
    ];
    for (path, result) in [
        ("by parts", run_model(&model)),
        ("whole", run_whole_switching(&model)),
    ] {
        for (v, e) in result.rows.last().unwrap().iter().zip(expected) {
            // Rm2 (2e11 S) lets rounding move the voltage by some millivolts.
            assert!((v - e).abs() < 2e-2, "{path}: {v}, {e}");
        }
    }
}

#[test]
fn operating_points_that_do_not_settle_at_the_instant_are_not_asked_by_sums() {
    // The arrester Z beside a synchronous machine: with the sources at t = 0 its
    // segment does not settle in some of these runs (E205), because the tiny Rm
    // lets rounding move x. That is no refused matrix, so the voltages are not
    // computed by sums (#407): a run that would have ended there completed with a
    // wrong row. Which of the runs meet it is up to rounding, so there are many of
    // them: without the condition several complete with W226, on both paths.
    let phase = |name: &str, node: &str, amplitude: f64, phase_deg: f64| {
        json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"],
               "waveform": {"type": "sine", "amplitude": amplitude, "frequency_hz": 60.0,
                            "phase_deg": phase_deg}})
    };
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| {
        let nodes = [a, b];
        json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm})
    };
    let mut completed = 0;
    for (k, whole) in (0..40).flat_map(|k| [(k, false), (k, true)]) {
        let model = json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-5, "method": "2s-dirk",
                "linear_solver": "dense", "switching": "interpolated",
                "partitioning": "every_line"},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["b1.c", "gnd"],
                 "waveform": {"type": "table", "times_s": [0.0, 3e-5], "values": [0.0, 3e5]}},
                resistor("R1", "b1.c", "x", 1.4e5),
                {"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                 "characteristic": {"type": "table", "symmetric": true,
                    "voltage_v": [11.17, 11.395857, 11.5, 12.0, 20.0],
                    "current_a": [0.001, 0.6, 10.0, 10.0, 40.0]}},
                resistor("Rm", "x", "y", 4.4e-12 * (1.0 + f64::from(k) / 200.0)),
                {"type": "nonlinear_resistor", "name": "G", "nodes": ["gnd", "x"],
                 "sparkover_voltage_v": 80.0,
                 "characteristic": {"type": "table", "symmetric": true,
                    "voltage_v": [1.0, 2.0], "current_a": [3.0, 100.0]}},
                {"type": "thyristor", "name": "T", "nodes": ["gnd", "x"], "gate": "off",
                 "off_resistance_ohm": 3e10},
                {"type": "synchronous_machine", "name": "SM", "bus": "b1",
                 "rated_power_mva": 600.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
                 "inertia_h_s": 4.0, "damping_pu": 0.0, "ra_pu": 0.003, "xl_pu": 0.1,
                 "x0_pu": 0.15, "xd_pu": 2.0, "xq_pu": 1.8, "xd_transient_pu": 0.3,
                 "xq_transient_pu": 0.7, "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.2,
                 "td0_transient_s": 8.0, "tq0_transient_s": 1.0, "td0_subtransient_s": 0.03,
                 "tq0_subtransient_s": 0.07,
                 "neutral": {"type": "grounded", "resistance_ohm": 0.0, "inductance_h": 0.0},
                 "operating_point": {"active_power_mw": 500.0, "reactive_power_mvar": 200.0,
                                     "voltage_pu": 1.0, "angle_deg": 0.0},
                 "field_voltage_signal": "efd", "mechanical_torque_signal": "tm"},
                phase("EB", "b1.b", 2e4, 0.0),
                resistor("RB", "b1.b", "b1.a", 0.86),
                phase("EA", "ea", 2e4, -100.0),
                resistor("RA", "ea", "b1.b", 0.02),
                phase("EC", "ec", 19600.0, -240.0),
                resistor("RC", "ec", "b1.c", 0.42),
                resistor("J", "b1.a", "x", 7e6),
                // A part of its own.
                {"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
                 "waveform": {"type": "dc", "value": 1.0}},
                resistor("R9", "s9", "gnd", 1.0)],
            "controls": [{"type": "constant", "name": "off", "value": 0.0},
                         {"type": "constant", "name": "efd", "value": 2.0},
                         {"type": "constant", "name": "tm", "value": 0.1}],
            "outputs": [{"type": "node_voltage", "node": "x"}],
        });
        let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
        let sim = openkeito_core::Simulator::from_model(&loaded.model).expect("circuit builds");
        // Where the next solution needs the refused matrix, the run ends as before.
        let Ok(result) = try_run_sim(sim.with_whole_switching(whole), 1e-5) else {
            continue;
        };
        completed += 1;
        let mut warnings = result.stats.warnings.iter();
        let found = warnings.find(|w| w.message.contains("did not converge"));
        assert!(found.is_none(), "run {k}, whole {whole}: {found:?}");
    }
    assert!(completed > 40, "{completed} of 80 runs completed");
}

#[test]
fn an_instant_without_a_solution_is_not_asked_by_sums_by_parts_either() {
    // A negative conductance beside an arrester that bends on one side only: below
    // -10 A no voltage of x satisfies the circuit. S0 holds x until t1, where the
    // source still gives -12 A; it passes -10 A within the trial step. So the states
    // settle, but the solution with the sources at t1 does not (E205), on the path of
    // the parts at an instant after t = 0. It is no refused matrix: the sums, which go
    // through all their iterations in vain, are not asked (#407).
    let resistor = |name: &str, node: &str, ohm: f64| {
        let nodes = [node, "gnd"];
        json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm})
    };
    for method in ["2s-dirk", "trapezoidal"] {
        for t1 in [5e-5, 5.3e-5] {
            let model = json!({
                "format": "openkeito-model", "version": "0.24",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 2e-4, "method": method,
                    "linear_solver": "dense", "switching": "interpolated",
                    "partitioning": "every_line"},
                "components": [
                    {"type": "current_source", "name": "J", "nodes": ["gnd", "x"],
                     "waveform": {"type": "table", "times_s": [0.0, 1e-5, t1, t1 + 1e-6],
                                  "values": [0.0, -12.0, -12.0, -5.0]}},
                    resistor("RJ", "x", 1e7),
                    {"type": "vccs", "name": "N", "control": ["x", "gnd"], "output": ["gnd", "x"],
                     "transconductance_s": 0.1},
                    {"type": "controlled_switch", "name": "S0", "nodes": ["x", "e0"], "gate": "hold"},
                    {"type": "voltage_source", "name": "E0", "nodes": ["e0", "gnd"],
                     "waveform": {"type": "dc", "value": 150.0}},
                    {"type": "nonlinear_resistor", "name": "Z", "nodes": ["x", "gnd"],
                     "characteristic": {"type": "table", "symmetric": false,
                        "voltage_v": [-101.0, -100.0, 0.0, 100.0, 101.0],
                        "current_a": [-1.1e-4, -1e-4, 0.0, 1e-4, 1.0]}},
                    {"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "gnd"],
                     "sparkover_voltage_v": 5000.0,
                     "characteristic": {"type": "table", "symmetric": true,
                        "voltage_v": [1.0, 2.0], "current_a": [1.0, 2.0]}},
                    // A part of its own.
                    {"type": "voltage_source", "name": "E9", "nodes": ["s9", "gnd"],
                     "waveform": {"type": "dc", "value": 1.0}},
                    resistor("R9", "s9", 1.0)],
                "controls": [{"type": "step", "name": "hold", "time_s": t1, "before": 1.0,
                              "after": 0.0}],
                "outputs": [{"type": "node_voltage", "node": "x"}],
            });
            for (path, result) in [
                ("by parts", run_model(&model)),
                ("whole", run_whole_switching(&model)),
            ] {
                let what = format!("{method}, t1 = {t1}, {path}");
                // -5 A through -0.1 S.
                let last = result.rows.last().unwrap()[0];
                assert!((last - 50.0).abs() < 1e-2, "{what}: {last}");
                // The solution that did not settle takes 250; the sums would take 300 more.
                let solves = result.stats.solves;
                assert!((250..450).contains(&solves), "{what}: {solves} solutions");
            }
        }
    }
}

#[test]
fn a_gap_known_to_spark_over_is_not_passed_over_when_the_second_try_is_solved() {
    // At t1 S1 opens and the arrester lets x fall to 5.1 kV below e1, far beyond the
    // 2.45 kV of the gap; at the end of the step the source holds x within it. The matrix with
    // the sources at t1 is singular (Rm), and the sums find the gap beyond. The run ends
    // there. It was left to a repetition of the failed solution to end it, but the
    // operating point of the machine has followed the sums, and in some of these runs the
    // repeated one is solved: they completed without a warning, with 0 A for the 2.2 A of
    // the gap (#407).
    let voltage = |name: &str, node: &str, waveform: Value| json!({"type": "voltage_source", "name": name, "nodes": [node, "gnd"], "waveform": waveform});
    let sine = |phase_deg: f64| {
        json!({"type": "sine", "amplitude": 19595.917942265423, "frequency_hz": 60.0,
               "phase_deg": phase_deg})
    };
    let resistor = |name: &str, a: &str, b: &str, ohm: f64| {
        let nodes = [a, b];
        json!({"type": "resistor", "name": name, "nodes": nodes, "resistance_ohm": ohm})
    };
    let t1 = 3e-5;
    let mut ended = 0;
    for (k, whole) in (0..40).flat_map(|k| [(k, false), (k, true)]) {
        let model = json!({
            "format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-4, "method": "trapezoidal",
                "linear_solver": "dense", "switching": "interpolated",
                "partitioning": "every_line"},
            "components": [
                voltage("E1", "s1", json!({"type": "table", "times_s": [0.0, t1, t1 + 3e-6],
                                           "values": [0.0, 0.0, 98490000.0]})),
                resistor("R1", "s1", "x", 28140000.0),
                voltage("H1", "e1", json!({"type": "dc", "value": 6758.314832086921})),
                resistor("Q1", "e1", "f1", 5.891),
                {"type": "switch", "name": "S1", "nodes": ["x", "f1"], "initially_closed": true,
                 "open_at_current_zero": false, "open_time_s": t1},
                {"type": "nonlinear_resistor", "name": "Z1", "nodes": ["x", "gnd"],
                 "characteristic": {"type": "table", "symmetric": true,
                    "voltage_v": [1662.0, 1784.5891], "current_a": [0.001700226, 0.13870023]}},
                resistor("Rm", "x", "y", 1.228e-11 * (1.0 + f64::from(k) / 300.0)),
                {"type": "capacitor", "name": "B1", "nodes": ["y", "gnd"],
                 "capacitance_f": 1.981e-14, "initial_voltage_v": 0.0},
                {"type": "resistor", "name": "Ztb", "nodes": ["y", "gnd"], "resistance_ohm": 0.5},
                {"type": "vccs", "name": "Gtb", "control": ["y", "gnd"], "output": ["y", "gnd"],
                 "transconductance_s": -2.0},
                {"type": "nonlinear_resistor", "name": "G", "nodes": ["x", "e1"],
                 "sparkover_voltage_v": 2451.3,
                 "characteristic": {"type": "table", "symmetric": true,
                    "voltage_v": [1.0, 2.0], "current_a": [0.1589, 182.2]}},
                {"bus": "b1", "damping_pu": 0.0, "field_voltage_signal": "efd", "frequency_hz": 60.0, "inertia_h_s": 3.5, "mechanical_torque_signal": "tm", "name": "XX", "neutral": {"inductance_h": 0.0, "resistance_ohm": 0.0, "type": "grounded"}, "operating_point": {"active_power_mw": 499.5, "angle_deg": 0.0, "reactive_power_mvar": 241.9, "voltage_pu": 1.0}, "ra_pu": 0.003, "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "td0_subtransient_s": 0.03, "td0_transient_s": 8.0, "tq0_subtransient_s": 0.07, "tq0_transient_s": 1.0, "type": "synchronous_machine", "x0_pu": 0.15, "xd_pu": 1.81, "xd_subtransient_pu": 0.23, "xd_transient_pu": 0.3, "xl_pu": 0.15, "xq_pu": 1.76, "xq_subtransient_pu": 0.25, "xq_transient_pu": 0.65},
                voltage("EX0", "ex0", sine(0.0)),
                resistor("RX0", "ex0", "b1.a", 0.1123),
                voltage("EX1", "ex1", sine(-120.0)),
                resistor("RX1", "ex1", "b1.b", 1.284),
                voltage("EX2", "ex2", sine(-240.0)),
                resistor("RX2", "ex2", "b1.c", 1.468),
                resistor("JX", "b1.a", "x", 728100000.0),
                // A part of its own.
                voltage("E9", "s9", json!({"type": "dc", "value": 1.0})),
                resistor("R9", "s9", "gnd", 1.0)],
            "controls": [{"type": "constant", "name": "efd", "value": 2.114},
                         {"type": "constant", "name": "tm", "value": 0.22932368208619516}],
            "outputs": [{"type": "branch_current", "component": "G"}],
        });
        let loaded = openkeito_model::load_str(&model.to_string()).expect("model is valid");
        let sim = openkeito_core::Simulator::from_model(&loaded.model).expect("circuit builds");
        match try_run_sim(sim.with_whole_switching(whole), 1e-5) {
            Ok(result) => {
                // What E1 lacks to hold x against the arrester. (Rm lets rounding move it by
                // some hundredths.)
                let last = result.rows.last().unwrap()[0];
                assert!((last + 2.2).abs() < 0.1, "run {k}, whole {whole}: {last} A");
            }
            Err(_) => ended += 1,
        }
    }
    assert!(ended > 0, "no run met the refused matrix");
}
