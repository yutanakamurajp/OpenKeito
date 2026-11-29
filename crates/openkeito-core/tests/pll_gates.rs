//! Gates made from the angle of a `pll` under `"switching": "interpolated"`
//! (#85): within a step the angle advances at the frequency of the last grid
//! point, so that a gate made from it through blocks without a state switches
//! within the step.
//!
//! - A PWM: the phase a of `dq0_to_abc` at the angle of a locked loop against
//!   a triangular carrier switches a half bridge at the same instants as the
//!   same reference made by a `sine_wave` (with the angle held over the step,
//!   extra short pulses appeared at grid points and the current departed by
//!   up to the size of its ripple).
//! - A loop that pulls in (inputs at 55 Hz, nominal 50 Hz): the frequency
//!   moves, the angle previewed within a step is theta_k + omega_k (t - t_k)
//!   while the angle at the next grid point is the trapezoidal theta_k +
//!   h/2 (omega_k + omega_k+1); they differ by h^2/2 |d omega/dt|. The gates
//!   switch once per edge (no pulse of a step or less) and each instant lies
//!   within h^2/2 |d omega/dt|/omega of the one the grid angles give.

mod common;

use std::f64::consts::PI;

use common::*;
use serde_json::{json, Value};

const F: f64 = 50.0;
const AMPLITUDE: f64 = 100.0;

/// Three sine waves of frequency `f` (phase a a cosine) and a `pll` on them
/// with the nominal frequency `F`.
fn loop_on(f: f64) -> Vec<Value> {
    vec![
        json!({"type": "sine_wave", "name": "va", "amplitude": AMPLITUDE, "frequency_hz": f, "phase_deg": 90.0}),
        json!({"type": "sine_wave", "name": "vb", "amplitude": AMPLITUDE, "frequency_hz": f, "phase_deg": -30.0}),
        json!({"type": "sine_wave", "name": "vc", "amplitude": AMPLITUDE, "frequency_hz": f, "phase_deg": 210.0}),
        json!({"type": "pll", "name": "pll", "inputs": ["va", "vb", "vc"], "nominal_frequency_hz": F,
        "rated_amplitude": AMPLITUDE, "proportional_gain": 180.0, "integral_gain_per_s": 15800.0}),
    ]
}

/// A half bridge on 100 V (upper switch while `g` >= 0.5, lower one while
/// `n` >= 0.5) into 1 ohm and 1 mH, 0.1 s at `h`.
fn half_bridge(h: f64, controls: Vec<Value>) -> Value {
    json!({
        "format": "openkeito-model", "version": "0.10",
        "simulation": {"time_step_s": h, "end_time_s": 0.1, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
            {"type": "controlled_switch", "name": "S1", "nodes": ["p", "x"], "gate": "g"},
            {"type": "controlled_switch", "name": "S2", "nodes": ["x", "gnd"], "gate": "n"},
            {"type": "resistor", "name": "R", "nodes": ["x", "y"], "resistance_ohm": 1.0},
            {"type": "inductor", "name": "L", "nodes": ["y", "gnd"], "inductance_h": 1e-3}
        ],
        "controls": controls,
        "outputs": [{"type": "branch_current", "component": "L"}],
    })
}

/// The modulating wave 0.8 cos(2 pi F t), the carrier of 1 kHz and the two
/// gates; `reference` is the name of the block that gives the wave.
fn pwm(reference: &str) -> Vec<Value> {
    vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 1000.0, "minimum": -1.0, "maximum": 1.0}),
        json!({"type": "comparator", "name": "g", "inputs": [reference, "carrier"]}),
        json!({"type": "comparator", "name": "n", "inputs": ["carrier", reference]}),
    ]
}

fn closings(r: &Run, name: &str) -> Vec<f64> {
    r.stats
        .events
        .iter()
        .filter(|e| e.component == name && e.action == "close")
        .map(|e| e.time_s)
        .collect()
}

#[test]
fn a_pwm_from_the_angle_of_a_pll_switches_as_one_from_a_sine_wave() {
    let h = 5e-5;
    // The wave from the loop: d = 0.8, q = 0 at its angle.
    let mut from_pll = loop_on(F);
    from_pll.push(json!({"type": "constant", "name": "d", "value": 0.8}));
    from_pll.push(json!({"type": "constant", "name": "zero", "value": 0.0}));
    from_pll.push(
        json!({"type": "dq0_to_abc", "name": "m", "d": "d", "q": "zero", "angle": "pll.theta"}),
    );
    from_pll.extend(pwm("m.a"));
    // The same wave as a sine wave.
    let mut from_sine = vec![
        json!({"type": "sine_wave", "name": "w", "amplitude": 0.8, "frequency_hz": F, "phase_deg": 90.0}),
    ];
    from_sine.extend(pwm("w"));
    let a = run_model(&half_bridge(h, from_pll));
    let b = run_model(&half_bridge(h, from_sine));
    let (ta, tb) = (closings(&a, "S1"), closings(&b, "S1"));
    let worst = ta
        .iter()
        .zip(&tb)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max);
    let k = a.col("I(L)");
    let current = a
        .rows
        .iter()
        .zip(&b.rows)
        .map(|(x, y)| (x[k] - y[k]).abs())
        .fold(0.0, f64::max);
    println!(
        "pwm: {} and {} events, {} closings of S1; instants differ by {worst:.1e} s, current by {current:.1e} A",
        a.stats.events.len(),
        b.stats.events.len(),
        ta.len()
    );
    assert_eq!(a.stats.events.len(), b.stats.events.len());
    assert_eq!(ta.len(), tb.len());
    assert!(ta.len() >= 90, "{}", ta.len());
    assert!(worst < 1e-9, "{worst}");
    assert!(current < 1e-6, "{current}");
}

#[test]
fn gates_from_a_loop_whose_frequency_moves_switch_once_near_the_grid_angle() {
    // Inputs at 55 Hz: the loop (20 Hz natural frequency) pulls in over the
    // first tens of ms, so its frequency moves by up to hundreds of Hz/s.
    let h = 5e-5;
    let mut c = loop_on(55.0);
    // A sector of 120 deg of the angle: on while theta lies in [0, 2 pi/3).
    c.push(
        json!({"type": "expression", "name": "g", "inputs": [], "variables": {"th": "pll.theta"},
    "expression": "(th - 2*pi*floor(th/(2*pi))) < 2*pi/3"}),
    );
    c.push(json!({"type": "expression", "name": "n", "inputs": ["g"], "expression": "1 - g"}));
    let mut model = half_bridge(h, c);
    model["simulation"]["end_time_s"] = json!(0.3);
    model["outputs"] = json!([{"type": "signal", "signal": "pll.theta"}, {"type": "signal", "signal": "pll.frequency_hz"}]);
    let r = run_model(&model);
    let (kt, kf) = (r.col("S(pll.theta)"), r.col("S(pll.frequency_hz)"));
    // The largest change of omega over a step, |d omega/dt| h.
    let domega = r
        .rows
        .windows(2)
        .map(|w| 2.0 * PI * (w[1][kf] - w[0][kf]).abs())
        .fold(0.0, f64::max);
    // Each edge of S1 against the instant at which the angles of the grid
    // points, joined by a straight line, cross the edge of the sector.
    let mut worst: f64 = 0.0;
    let mut shortest = f64::INFINITY;
    let mut last: Option<f64> = None;
    for e in r.stats.events.iter().filter(|e| e.component == "S1") {
        let edge = if e.action == "close" {
            0.0
        } else {
            2.0 * PI / 3.0
        };
        // The step that ends at or after the instant (an instant on a grid
        // point belongs to the step before it).
        let j = (((e.time_s / h - 1e-6).ceil() as usize).max(1) - 1).min(r.t.len() - 2);
        // Unwrapped angles at the ends of the step.
        let (t0, th0) = (r.t[j], r.rows[j][kt]);
        let mut th1 = r.rows[j + 1][kt];
        if th1 < th0 {
            th1 += 2.0 * PI;
        }
        let target = if edge < th0 { edge + 2.0 * PI } else { edge };
        let t_line = t0 + h * (target - th0) / (th1 - th0);
        if e.time_s > 0.0 {
            worst = worst.max((e.time_s - t_line).abs());
        }
        if let Some(t) = last {
            shortest = shortest.min(e.time_s - t);
        }
        last = Some(e.time_s);
    }
    let omega = 2.0 * PI * F;
    // theta_k + omega_k (t - t_k) against the straight line between the
    // trapezoidal angles: at most h/2 times the change of omega over the step
    // in angle, divided by omega for time (with omega >= 40 Hz in the pull-in).
    let bound = 0.5 * h * domega / (0.8 * omega);
    println!(
        "pull-in: {} events of S1, shortest interval {shortest:.2e} s, largest change of omega in a step \
         {domega:.2e} rad/s, instants off the grid line by {worst:.2e} s (bound {bound:.2e} s)",
        r.stats.events.iter().filter(|e| e.component == "S1").count()
    );
    // No pulse of a step or less: every edge is one switching.
    assert!(shortest > 20.0 * h, "{shortest}");
    assert!(worst <= bound + 1e-12, "{worst} vs {bound}");
}
