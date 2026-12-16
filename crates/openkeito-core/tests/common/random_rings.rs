//! The random circuits of `random_parts.rs`, also run by the tests of
//! `sim/each.rs` that make the groups of parts change at every window: rings
//! of two to five three-phase PWM inverters (the bridge of
//! `pwm_inverter.rs`) joined by travelling-wave lines, some of them one to
//! two steps long, with random carriers, modulation, time step, method,
//! switching (`grid` or `interpolated`), partitioning and a fault.

use serde_json::{json, Value};

/// Numbers from a seed (SplitMix64).
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in [lo, hi).
    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

/// Rounds to `digits` decimals, so that the model is the same on every
/// machine.
fn round(x: f64, digits: i32) -> f64 {
    let s = 10f64.powi(digits);
    (x * s).round() / s
}

/// The random circuit of `seed`.
pub fn circuit(seed: u64) -> Value {
    let mut r = Draw(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ 0x51);
    let n = 2 + r.below(4);
    let h = r.pick(&[5e-6, 1e-5, 1.3e-5, 2e-5, 2.7e-5]);
    let switching = r.pick(&[
        "grid",
        "grid",
        "interpolated",
        "interpolated",
        "interpolated",
    ]);
    let partitioning = r.pick(&["every_line", "every_line", "auto"]);
    let method = r.pick(&["2s-dirk", "2s-dirk", "trapezoidal"]);
    let steps = 220 + r.below(120);
    let seq = |r: f64, l: f64| json!({"type": "sequence", "r1_ohm": r, "l1_h": l, "r0_ohm": r, "l0_h": l});
    let mut c = vec![
        json!({"type": "three_phase_source", "name": "G0", "bus": "g", "line_voltage_rms_v": 400.0, "frequency_hz": 50.0}),
        json!({"type": "coupled_rl", "name": "ZG", "buses": ["g", "b0"], "impedance": seq(0.02, 0.2e-3)}),
    ];
    let modulation = round(r.uniform(0.4, 0.97), 3);
    let mut controls = Vec::new();
    for (ph, angle) in [("a", 0.0), ("b", -120.0), ("c", 120.0)] {
        controls.push(
            json!({"type": "sine_wave", "name": format!("m_{ph}"), "amplitude": modulation,
            "frequency_hz": 50.0, "phase_deg": 101.9 + angle}),
        );
    }
    // The fastest mode of the line travels about 2.97e5 km/s.
    let one_step_km = h * 2.97e5;
    for k in 0..n {
        let (dcp, dcn, sw, b) = (
            format!("dcp{k}"),
            format!("dcn{k}"),
            format!("sw{k}"),
            format!("b{k}"),
        );
        c.push(json!({"type": "voltage_source", "name": format!("EP{k}"), "nodes": [dcp, "gnd"], "waveform": {"type": "dc", "value": 375.0}}));
        c.push(json!({"type": "voltage_source", "name": format!("EN{k}"), "nodes": [dcn, "gnd"], "waveform": {"type": "dc", "value": -375.0}}));
        c.push(json!({"type": "coupled_rl", "name": format!("LF{k}"), "buses": [sw, b], "impedance": seq(0.2, 2e-3)}));
        c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [b, "gnd"], "impedance": seq(3.2, 1e-3)}));
        if n > 2 || k == 0 {
            let length = if r.below(3) == 0 {
                one_step_km * r.uniform(1.02, 1.95)
            } else {
                (one_step_km * 2.1).max(r.uniform(8.0, 150.0))
            };
            c.push(json!({"type": "bergeron_line", "name": format!("L{k}"), "buses": [b, format!("b{}", (k + 1) % n)],
                "length_km": round(length, 3),
                "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                           "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
        }
        let carrier = format!("carrier{k}");
        controls.push(json!({"type": "triangle_wave", "name": carrier, "frequency_hz": round(r.uniform(1200.0, 6000.0), 1),
            "minimum": -1.0, "maximum": 1.0, "phase_deg": round(r.uniform(0.0, 360.0), 2)}));
        for ph in ["a", "b", "c"] {
            let node = format!("{sw}.{ph}");
            let (gp, gn) = (format!("gp{k}{ph}"), format!("gn{k}{ph}"));
            c.push(json!({"type": "controlled_switch", "name": format!("SP{k}{ph}"), "nodes": [dcp, node], "gate": gp}));
            c.push(json!({"type": "controlled_switch", "name": format!("SN{k}{ph}"), "nodes": [node, dcn], "gate": gn}));
            c.push(json!({"type": "diode", "name": format!("DP{k}{ph}"), "nodes": [node, dcp]}));
            c.push(json!({"type": "diode", "name": format!("DN{k}{ph}"), "nodes": [dcn, node]}));
            controls.push(
                json!({"type": "comparator", "name": gp, "inputs": [format!("m_{ph}"), carrier]}),
            );
            controls.push(
                json!({"type": "comparator", "name": gn, "inputs": [carrier, format!("m_{ph}")]}),
            );
        }
    }
    if r.below(5) < 3 {
        let start = round(r.uniform(0.1, 0.6) * steps as f64 * h, 9);
        c.push(json!({"type": "fault", "name": "F1", "bus": format!("b{}", r.below(n)), "ground": true,
            "phases": r.pick(&[&["a"][..], &["a", "b"][..], &["a", "b", "c"][..]]),
            "start_time_s": start, "clear_time_s": round(start + r.uniform(0.1, 0.3) * steps as f64 * h, 9)}));
    }
    let mut outputs: Vec<Value> = (0..n)
        .map(|k| json!({"type": "bus_voltage", "bus": format!("b{k}")}))
        .collect();
    outputs
        .extend((0..n).map(|k| json!({"type": "branch_current", "component": format!("LF{k}")})));
    json!({"format": "openkeito-model", "version": "0.21",
        "simulation": {"time_step_s": h, "end_time_s": round(steps as f64 * h, 9), "switching": switching,
                       "partitioning": partitioning, "method": method},
        "components": c, "controls": controls, "outputs": outputs})
}
