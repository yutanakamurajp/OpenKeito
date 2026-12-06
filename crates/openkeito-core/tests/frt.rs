//! The fault ride-through hooks of the grid-following converter (format
//! 0.16, #84): the block (`block`) with the diodes of the bridge or with the
//! sources cut at their current zeros, the priority and the current limit
//! from signals, and the hold of the phase-locked loop
//! (`pll_freeze_voltage_pu`).

mod common;

use common::{diagnostics, run_model as run, run_sim, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(name);
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }

    fn bits(&self) -> Vec<Vec<u64>> {
        self.rows
            .iter()
            .map(|r| r.iter().map(|v| v.to_bits()).collect())
            .collect()
    }
}

fn codes(model: &Value) -> Vec<&'static str> {
    diagnostics(model).iter().map(|d| d.code).collect()
}

/// Ratings: 1 MVA, 0.69 kV, 50 Hz, the default reactor.
const V_LL: f64 = 690.0;
const S_MVA: f64 = 1.0;
const R_LOAD: f64 = 2.0;

fn reactor() -> (f64, f64) {
    let z = 0.69 * 0.69 / S_MVA;
    (0.005 * z, 0.15 * z / (2.0 * std::f64::consts::PI * 50.0))
}

/// A rectifier on an ideal source of 690 V with a floating dc side: C,
/// R_LOAD across it, and 1 Mohm from its negative node to gnd. `extra`
/// fields go into the converter.
fn rectifier(h: f64, end: f64, extra: Value, controls: Value) -> Value {
    let mut converter = json!({"type": "grid_following_converter", "name": "REC", "bus": "b1",
        "rated_power_mva": S_MVA, "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
        "dc_voltage_kv": 1.2, "modulation_limit": 1.155, "dc_nodes": ["dcp", "dcn"],
        "reference": {"type": "power", "active_power_mw": -0.5}});
    for (k, v) in extra.as_object().unwrap() {
        converter[k] = v.clone();
    }
    json!({"format": "openkeito-model", "version": "0.16",
    "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "none"},
    "components": [
        {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
        converter,
        {"type": "capacitor", "name": "CDC", "nodes": ["dcp", "dcn"], "capacitance_f": 0.01, "initial_voltage_v": 1000.0},
        {"type": "resistor", "name": "RL", "nodes": ["dcp", "dcn"], "resistance_ohm": R_LOAD},
        {"type": "resistor", "name": "RG", "nodes": ["dcn", "gnd"], "resistance_ohm": 1e6}
    ],
    "controls": controls,
    "outputs": [
        {"type": "node_voltage", "node": "dcp"}, {"type": "node_voltage", "node": "dcn"},
        {"type": "branch_current", "component": "REC"}
    ]})
}

fn dc_voltage(r: &Run) -> Vec<f64> {
    let (p, n) = (r.values("V(dcp)"), r.values("V(dcn)"));
    p.iter().zip(&n).map(|(a, b)| a - b).collect()
}

#[test]
fn a_blocked_converter_is_the_bridge_with_its_switches_off() {
    // Blocked from t = 0, the converter is its reactor and six diodes: the
    // antiparallel diodes of a bridge whose switches are off, written by
    // hand behind a coupled_rl of the reactor. (A two_level_bridge with its
    // gates at 0 also has its switches, whose blocking resistance of 1e6
    // ohm leaks beside each diode: about 1e-3 A here.)
    let (r, l) = reactor();
    let blocked = rectifier(
        1e-5,
        0.1,
        json!({"block": "one"}),
        json!([{"type": "constant", "name": "one", "value": 1.0}]),
    );
    let mut bridge = blocked.clone();
    bridge["components"][1] = json!({"type": "resistor", "name": "RX", "nodes": ["dcp", "x"],
        "resistance_ohm": 1e9});
    for ph in ["a", "b", "c"] {
        let node = format!("inv.{ph}");
        let c = bridge["components"].as_array_mut().unwrap();
        c.push(json!({"type": "diode", "name": format!("DU{ph}"), "nodes": [node, "dcp"]}));
        c.push(json!({"type": "diode", "name": format!("DL{ph}"), "nodes": ["dcn", node]}));
    }
    bridge["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "coupled_rl", "name": "LR",
        "buses": ["b1", "inv"], "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": l,
            "r0_ohm": 1e3 * r, "l0_h": 1e3 * l}}));
    bridge["controls"] = json!([]);
    bridge["outputs"][2] = json!({"type": "branch_current", "component": "LR"});
    let (a, b) = (run(&blocked), run(&bridge));
    let (va, vb) = (dc_voltage(&a), dc_voltage(&b));
    let worst = va
        .iter()
        .zip(&vb)
        .fold(0.0_f64, |w, (x, y)| w.max((x - y).abs()));
    eprintln!("dc voltage: worst difference {:e} of {:e}", worst, va[0]);
    // The block at t = 0 is a switching action, after which the first step
    // takes backward-Euler half steps; the circuit by hand has none.
    assert!(worst <= 2e-6 * va[0], "{worst}");
    // The current into the bus is minus that of the reactor from the bus.
    // At a grid point right after a diode turns off, an instant placed a
    // rounding apart moves the current by its slope: those rows are
    // compared apart.
    let (ia, ib) = (a.values("I(REC.a)"), b.values("I(LR.a)"));
    let peak = ib.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let h = 1e-5;
    let near_event = |t: f64| {
        a.stats
            .events
            .iter()
            .any(|e| e.time_s > t - h - 1e-12 && e.time_s <= t + 1e-12)
    };
    let (mut worst, mut at_events) = (0.0_f64, 0.0_f64);
    for (k, (x, y)) in ia.iter().zip(&ib).enumerate() {
        let d = (x + y).abs();
        if near_event(a.t[k]) {
            at_events = at_events.max(d);
        } else {
            worst = worst.max(d);
        }
    }
    eprintln!(
        "phase a: worst difference {worst:e} of {peak:e}, at the steps of an instant {at_events:e}"
    );
    assert!(peak > 100.0 && worst <= 1e-5 * peak, "{worst} {peak}");
    assert!(at_events <= 1e-3 * peak, "{at_events}");
    // The dc side of the converter draws nothing while it is blocked.
    assert!(a.values("I(REC.dc)").iter().all(|&i| i == 0.0));
}

#[test]
fn a_blocked_converter_rectifies_as_a_diode_bridge() {
    // Blocked at 0.1 s into R_LOAD: the mean dc voltage of a six-pulse
    // bridge with the overlap of the commutation, (3 sqrt 2 / pi) V_LL
    // - (3 w L / pi) I_d, with I_d = V_d / R_LOAD.
    let m = rectifier(
        1e-5,
        0.4,
        json!({"block": "blk"}),
        json!([{"type": "step", "name": "blk", "time_s": 0.1, "before": 0.0, "after": 1.0}]),
    );
    let r = run(&m);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    let v = dc_voltage(&r);
    let window: Vec<f64> =
        r.t.iter()
            .zip(&v)
            .filter(|(t, _)| **t >= 0.3)
            .map(|(_, v)| *v)
            .collect();
    let mean = window.iter().sum::<f64>() / window.len() as f64;
    let (_, l) = reactor();
    let x = 2.0 * std::f64::consts::PI * 50.0 * l;
    let ideal = 3.0 * 2.0_f64.sqrt() / std::f64::consts::PI * V_LL;
    let exact = ideal / (1.0 + 3.0 * x / (std::f64::consts::PI * R_LOAD));
    eprintln!("diode bridge: mean {mean:e} V, closed form {exact:e} V");
    assert!((mean - exact).abs() <= 0.01 * exact, "{mean} {exact}");
    // Blocked, the block opens the sources and closes the bridge.
    let actions: Vec<(&str, &str)> = r
        .stats
        .events
        .iter()
        .filter(|e| e.time_s == r.t[(0.1 / 1e-5) as usize])
        .map(|e| (e.component.as_str(), e.action))
        .collect();
    for ph in ["a", "b", "c"] {
        assert!(
            actions.contains(&(&*format!("REC.source.{ph}"), "open")),
            "{actions:?}"
        );
        assert!(
            actions.contains(&(&*format!("REC.bridge.{ph}"), "close")),
            "{actions:?}"
        );
    }
}

#[test]
fn a_blocked_converter_above_its_peak_voltage_carries_no_current() {
    // The dc side held at 1200 V, above the peak of the line voltage (976
    // V): the diodes block, and only their blocking resistance leaks.
    let mut m = rectifier(
        1e-5,
        0.1,
        json!({"block": "one"}),
        json!([{"type": "constant", "name": "one", "value": 1.0}]),
    );
    m["components"][2] = json!({"type": "voltage_source", "name": "EDC", "nodes": ["dcp", "dcn"],
        "waveform": {"type": "dc", "value": 1200.0}});
    let r = run(&m);
    let worst = r
        .values("I(REC.a)")
        .iter()
        .fold(0.0_f64, |w, x| w.max(x.abs()));
    eprintln!("blocked above the peak: largest phase current {worst:e} A");
    assert!(worst <= 1200.0 / 1e6 * 2.0, "{worst}");
}

#[test]
fn without_dc_nodes_a_blocked_converter_opens_each_phase_at_its_current_zero() {
    let m = json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.2, "initialization": "steady_state"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
            {"type": "grid_following_converter", "name": "PV", "bus": "b1", "rated_power_mva": S_MVA,
                "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
                "reference": {"type": "power", "active_power_mw": 0.8}, "block": "blk"}
        ],
        "controls": [{"type": "step", "name": "blk", "time_s": 0.1, "before": 0.0, "after": 1.0}],
        "outputs": [{"type": "branch_current", "component": "PV"}]});
    assert!(codes(&m).iter().all(|c| *c == "W183"), "{:?}", codes(&m));
    let r = run(&m);
    let opens: Vec<_> = r
        .stats
        .events
        .iter()
        .filter(|e| e.component.starts_with("PV.source.") && e.action == "open")
        .collect();
    assert_eq!(opens.len(), 3, "{:?}", r.stats.events);
    let peak = 0.8e6 * 2.0_f64.sqrt() / (3.0_f64.sqrt() * V_LL);
    for e in &opens {
        // At the zero of the current, within the half cycle after 0.1 s.
        // The third phase, alone, carries a current of the zero sequence
        // of the reactor (1000 times its positive sequence), which comes to
        // zero later.
        assert!(e.time_s >= 0.1 && e.time_s <= 0.1 + 0.02, "{e:?}");
        let i = e.interrupted_current_a.unwrap().abs();
        assert!(i <= 1e-6 * peak, "{e:?}");
    }
    let last = opens.iter().fold(0.0_f64, |t, e| t.max(e.time_s));
    for (t, row) in r.t.iter().zip(&r.rows) {
        if *t > last + 1e-5 {
            assert!(row.iter().all(|i| i.abs() <= 1e-9 * peak), "{t}: {row:?}");
        }
    }
}

#[test]
fn a_block_that_never_comes_leaves_the_converter_as_it_was() {
    // A block signal that stays 0 adds an ideal closed switch in series
    // with each source, and the diodes of the bridge, which leak through
    // their blocking resistance (two of 1 Mohm in series per phase across
    // the dc side, 1.5 mA at 1000 V). Past the start from rest (whose first
    // solution sees the switches), the waveforms stay within 1e-4.
    let base = rectifier(1e-5, 0.1, json!({}), json!([]));
    let with = rectifier(
        1e-5,
        0.1,
        json!({"block": "zero"}),
        json!([{"type": "constant", "name": "zero", "value": 0.0}]),
    );
    let (a, b) = (run(&base), run(&with));
    for name in ["dc", "I(REC.a)", "I(REC.dc)"] {
        let (x, y) = if name == "dc" {
            (dc_voltage(&a), dc_voltage(&b))
        } else {
            (a.values(name), b.values(name))
        };
        let from = (0.01 / 1e-5) as usize;
        let (x, y) = (&x[from..], &y[from..]);
        let scale = x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let worst = x
            .iter()
            .zip(y)
            .fold(0.0_f64, |m, (p, q)| m.max((p - q).abs()));
        eprintln!("{name}: {:e}", worst / scale);
        assert!(worst <= 1e-4 * scale, "{name}: {}", worst / scale);
    }
}

#[test]
fn a_priority_and_a_limit_from_constant_signals_are_the_numbers() {
    // A fault drives the current reference to its limit, where the
    // priority decides. Written as signals of constant value, the run is
    // the same to the last bit.
    let fault = json!({"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"],
        "ground": true, "fault_resistance_ohm": 0.0, "ground_resistance_ohm": 0.05,
        "start_time_s": 0.05, "clear_time_s": 0.15});
    let model = |extra: Value, controls: Value| {
        let mut m = json!({"format": "openkeito-model", "version": "0.16",
            "simulation": {"time_step_s": 2e-5, "end_time_s": 0.25, "initialization": "steady_state",
                "switching": "interpolated"},
            "components": [
                {"type": "three_phase_source", "name": "G1", "bus": "g", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
                {"type": "coupled_rl", "name": "ZG", "buses": ["g", "b1"],
                    "impedance": {"type": "sequence", "r1_ohm": 0.005, "l1_h": 2e-4, "r0_ohm": 0.01, "l0_h": 4e-4}},
                {"type": "grid_following_converter", "name": "PV", "bus": "b1", "rated_power_mva": S_MVA,
                    "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
                    "reference": {"type": "power", "active_power_mw": 0.9, "reactive_power_mvar": 0.3}},
                fault
            ],
            "controls": controls,
            "outputs": [{"type": "branch_current", "component": "PV"},
                {"type": "signal", "signal": "PV.i_ref.d"}, {"type": "signal", "signal": "PV.i_ref.q"}]});
        for (k, v) in extra.as_object().unwrap() {
            m["components"][2][k] = v.clone();
        }
        m
    };
    for (word, value) in [("reactive", 1.0), ("active", 0.0)] {
        let fixed = model(
            json!({"priority": word, "current_limit_pu": 1.1}),
            json!([]),
        );
        let signals = model(
            json!({"priority": "prio", "current_limit_pu": "limit"}),
            json!([{"type": "constant", "name": "prio", "value": value},
                {"type": "constant", "name": "limit", "value": 1.1}]),
        );
        let (a, b) = (run(&fixed), run(&signals));
        assert_eq!(a.bits(), b.bits(), "{word}");
        // The limit was reached.
        let (d, q) = (a.values("S(PV.i_ref.d)"), a.values("S(PV.i_ref.q)"));
        let largest = d
            .iter()
            .zip(&q)
            .fold(0.0_f64, |m, (x, y)| m.max(x.hypot(*y)));
        assert!((largest - 1.1).abs() < 1e-12, "{word}: {largest}");
    }
    // A model of 0.15 does not have them.
    let mut old = model(
        json!({"priority": "prio"}),
        json!([{"type": "constant", "name": "prio", "value": 1.0}]),
    );
    old["version"] = "0.15".into();
    assert!(codes(&old).contains(&"E102"), "{:?}", codes(&old));
}

#[test]
fn the_loop_holds_its_frequency_while_the_voltage_is_low() {
    // A fault leaves 0.1 pu at the terminal from 0.05 s to 0.15 s. Below
    // 0.5 pu the loop holds the frequency it had, and its angle advances at
    // it: theta(t + h) - theta(t) = 2 pi f h at every step of the hold.
    let model = |freeze: Option<(f64, f64)>| {
        let mut pv = json!({"type": "grid_following_converter", "name": "PV", "bus": "b1",
            "rated_power_mva": S_MVA, "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
            "reference": {"type": "power", "active_power_mw": 0.5}});
        if let Some((f, r)) = freeze {
            pv["pll_freeze_voltage_pu"] = f.into();
            pv["pll_release_voltage_pu"] = r.into();
        }
        json!({"format": "openkeito-model", "version": "0.16",
            "simulation": {"time_step_s": 2e-5, "end_time_s": 0.3, "initialization": "steady_state"},
            "components": [
                {"type": "three_phase_source", "name": "G1", "bus": "g", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
                {"type": "coupled_rl", "name": "ZG", "buses": ["g", "b1"],
                    "impedance": {"type": "sequence", "r1_ohm": 0.005, "l1_h": 2e-4, "r0_ohm": 0.01, "l0_h": 4e-4}},
                pv,
                {"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": true,
                    "fault_resistance_ohm": 0.006, "ground_resistance_ohm": 0.0,
                    "start_time_s": 0.05, "clear_time_s": 0.15}
            ],
            "outputs": [{"type": "signal", "signal": "PV.pll.theta"},
                {"type": "signal", "signal": "PV.pll.frequency_hz"},
                {"type": "signal", "signal": "PV.v_d"}]})
    };
    let held = run(&model(Some((0.5, 0.6))));
    let free = run(&model(None));
    let (theta, f) = (
        held.values("S(PV.pll.theta)"),
        held.values("S(PV.pll.frequency_hz)"),
    );
    let h = 2e-5;
    let k0 = (0.06 / h) as usize;
    let k1 = (0.14 / h) as usize;
    let f_held = f[k0];
    let mut worst: f64 = 0.0;
    for k in k0..k1 {
        assert_eq!(f[k].to_bits(), f_held.to_bits(), "{k}");
        let step = (theta[k + 1] - theta[k]).rem_euclid(2.0 * std::f64::consts::PI);
        worst = worst.max((step - 2.0 * std::f64::consts::PI * f_held * h).abs());
    }
    eprintln!("held frequency {f_held} Hz, worst angle step error {worst:e} rad");
    assert!(worst <= 1e-12, "{worst}");
    // Without the hold the loop wanders in the fault.
    let ff = free.values("S(PV.pll.frequency_hz)");
    let swing = ff[k0..k1]
        .iter()
        .fold(0.0_f64, |m, x| m.max((x - 50.0).abs()));
    let held_swing = f[k0..k1]
        .iter()
        .fold(0.0_f64, |m, x| m.max((x - 50.0).abs()));
    let after = f[k1..].iter().fold(0.0_f64, |m, x| m.max((x - 50.0).abs()));
    eprintln!(
        "frequency swing in the fault: free {swing:e} Hz, held {held_swing:e} Hz; after it: {after:e} Hz"
    );
    assert!(held_swing < 1e-2 && swing > 1.0, "{held_swing} {swing}");
    // Released after the fault, the loop locks again.
    let end = *f.last().unwrap();
    assert!((end - 50.0).abs() < 1e-3, "{end}");
}

#[test]
fn what_the_fields_need_is_reported() {
    let mut m = json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.01},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
            {"type": "grid_following_converter", "name": "PV", "bus": "b1", "rated_power_mva": S_MVA,
                "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
                "reference": {"type": "power", "active_power_mw": 0.5},
                "block": "blk", "blocked_behavior": "diodes"}
        ],
        "controls": [{"type": "constant", "name": "blk", "value": 0.0}]});
    assert_eq!(codes(&m), ["E291"]);
    m["components"][1]["blocked_behavior"] = "open".into();
    m["components"][1]["pll_release_voltage_pu"] = 0.5.into();
    assert_eq!(codes(&m), ["E291"]);
    m["components"][1]["pll_freeze_voltage_pu"] = 0.6.into();
    assert_eq!(codes(&m), ["E130"]);
    m["components"][1]["pll_freeze_voltage_pu"] = 0.4.into();
    assert!(codes(&m).is_empty(), "{:?}", codes(&m));
    // A block named like a fixed priority cannot be meant as the signal.
    m["controls"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "constant", "name": "reactive", "value": 1.0}));
    m["components"][1]["priority"] = "reactive".into();
    assert_eq!(codes(&m), ["E292"]);
}

#[test]
fn a_divided_circuit_with_a_blocked_converter_gives_the_same_bits_on_any_number_of_threads() {
    // The rectifier is blocked at 20 ms; a 20 km line to a load divides
    // the circuit into two parts.
    let mut m = rectifier(
        1e-5,
        0.06,
        json!({"block": "blk"}),
        json!([{"type": "step", "name": "blk", "time_s": 0.02, "before": 0.0, "after": 1.0}]),
    );
    m["simulation"]["switching"] = "interpolated".into();
    let c = m["components"].as_array_mut().unwrap();
    c.push(json!({"type": "bergeron_line", "name": "LINE", "buses": ["b1", "b2"], "length_km": 20.0,
        "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
            "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
    c.push(json!({"type": "coupled_rl", "name": "LD", "buses": ["b2", "gnd"],
        "impedance": {"type": "sequence", "r1_ohm": 2.0, "l1_h": 0.002, "r0_ohm": 2.0, "l0_h": 0.002}}));
    let run_on = |threads: usize| {
        let mut m = m.clone();
        m["simulation"]["partitioning"] = "every_line".into();
        let loaded = openkeito_model::load_str(&m.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model).expect("builds");
        sim.use_threads(threads);
        run_sim(sim, 1e-5)
    };
    let (one, two) = (run_on(1), run_on(2));
    assert_eq!(one.stats.parts, 2);
    assert_eq!(one.bits(), two.bits());
    assert!(one.stats.events.len() > 6);
}

#[test]
fn a_converter_that_can_be_blocked_starts_at_its_dc_operating_point() {
    // The dc part of the steady state (#79) with the circuit of the block:
    // the power of the sources behind their switches is drawn from C || R.
    let mut m = rectifier(
        1e-5,
        0.2,
        json!({"block": "zero"}),
        json!([{"type": "constant", "name": "zero", "value": 0.0}]),
    );
    m["simulation"]["initialization"] = "steady_state".into();
    // The floating dc side grounded through 1 kohm, not 1 Mohm: at t = 0+,
    // solved over 1e-6 of a step, the capacitor is a conductance of 1e9 S,
    // against which 1 uS leaves its common mode to the rounding.
    m["components"][4]["resistance_ohm"] = 1e3.into();
    m["outputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "signal", "signal": "REC.p"}));
    let r = run(&m);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    let i = 0.5e6 / (3.0_f64.sqrt() * V_LL);
    let p_dc = -0.5e6 + 3.0 * i * i * reactor().0;
    // The diodes of the three phases, two of 1 Mohm in series each, leak
    // beside R_LOAD.
    let r_eff = 1.0 / (1.0 / R_LOAD + 3.0 / 2e6);
    let exact = (-p_dc * r_eff).sqrt();
    let v = dc_voltage(&r);
    eprintln!(
        "blockable rectifier: V_dc {:e} V, closed form {exact:e} V",
        v[0]
    );
    assert!((v[0] - exact).abs() <= 1e-9 * exact, "{} {exact}", v[0]);
    let drift = v.iter().fold(0.0_f64, |m, x| m.max((x - v[0]).abs()));
    assert!(drift <= 1e-4 * exact, "{drift}");
}

#[test]
fn blocked_to_open_with_dc_nodes_the_dc_side_gives_the_power_until_each_phase_opens() {
    // "open" with dc nodes: the sources carry their currents to the zero of
    // each phase, and the dc side gives their power until then; after the
    // last opening it draws nothing.
    let m = rectifier(
        1e-5,
        0.2,
        json!({"block": "blk", "blocked_behavior": "open"}),
        json!([{"type": "step", "name": "blk", "time_s": 0.1, "before": 0.0, "after": 1.0}]),
    );
    let r = run(&m);
    let opens: Vec<f64> = r
        .stats
        .events
        .iter()
        .filter(|e| e.component.starts_with("REC.source.") && e.action == "open")
        .map(|e| e.time_s)
        .collect();
    assert_eq!(opens.len(), 3, "{:?}", r.stats.events);
    let last = opens.iter().fold(0.0_f64, |m, t| m.max(*t));
    let idc = r.values("I(REC.dc)");
    let (ia, ib, ic) = (
        r.values("I(REC.source.a)"),
        r.values("I(REC.source.b)"),
        r.values("I(REC.source.c)"),
    );
    // While the sources carry current the dc side gives their power: its
    // current falls with theirs, not at the instant of the block.
    let (mut largest, mut sources) = (0.0_f64, 0.0_f64);
    for (k, t) in r.t.iter().enumerate() {
        if *t > 0.1 + 2e-5 && *t < last - 2e-5 {
            largest = largest.max(idc[k].abs());
            sources = sources.max(ia[k].abs() + ib[k].abs() + ic[k].abs());
        }
        if *t > last + 2e-5 {
            assert!(idc[k].abs() <= 1e-9, "{t}: {}", idc[k]);
        }
    }
    eprintln!(
        "open: after the block the dc current reaches {largest:e} A, the sources {sources:e} A"
    );
    assert!(largest > 50.0 && sources > 100.0, "{largest} {sources}");
}

#[test]
fn older_models_keep_their_priority_words() {
    // A block named "reactive" in a model of 0.5: the priority could not be
    // a signal there, so nothing is mistaken.
    let mut m = json!({"format": "openkeito-model", "version": "0.5",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 0.01},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
            {"type": "grid_following_converter", "name": "PV", "bus": "b1", "rated_power_mva": S_MVA,
                "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
                "reference": {"type": "power", "active_power_mw": 0.5}}
        ],
        "controls": [{"type": "constant", "name": "reactive", "value": 1.0}]});
    assert!(codes(&m).is_empty(), "{:?}", codes(&m));
    // A fixed priority in other letters is told how to write it, not to
    // raise the version.
    m["components"][1]["priority"] = "Active".into();
    let d = diagnostics(&m);
    assert_eq!(
        d.iter().map(|d| d.code).collect::<Vec<_>>(),
        ["E292"],
        "{d:?}"
    );
    assert!(d[0].hint.contains("\"active\""), "{}", d[0].hint);
    // In 0.16 a block named "reactive" is no mistake while the priority is
    // not written.
    let mut unwritten = m.clone();
    unwritten["version"] = "0.16".into();
    unwritten["components"][1]
        .as_object_mut()
        .unwrap()
        .remove("priority");
    assert!(codes(&unwritten).is_empty(), "{:?}", codes(&unwritten));
    // In 0.16 a block of that name makes it a signal.
    m["version"] = "0.16".into();
    m["controls"][0]["name"] = "Active".into();
    assert!(codes(&m).is_empty(), "{:?}", codes(&m));
}

#[test]
fn in_an_unbalanced_fault_the_loop_stays_held() {
    // A fault of two phases to ground: the magnitude of the phases swings at
    // twice the frequency between almost 0 and 1 pu. The hold starts once
    // and ends once, a period after the voltage has come back.
    let m = json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": 2e-5, "end_time_s": 0.4, "initialization": "steady_state"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "g", "line_voltage_rms_v": V_LL, "frequency_hz": 50.0},
            {"type": "coupled_rl", "name": "ZG", "buses": ["g", "b1"],
                "impedance": {"type": "sequence", "r1_ohm": 0.005, "l1_h": 2e-4, "r0_ohm": 0.01, "l0_h": 4e-4}},
            {"type": "grid_following_converter", "name": "PV", "bus": "b1", "rated_power_mva": S_MVA,
                "rated_voltage_kv": 0.69, "rated_frequency_hz": 50.0,
                "reference": {"type": "power", "active_power_mw": 0.5},
                "pll_freeze_voltage_pu": 0.6, "pll_release_voltage_pu": 0.7},
            {"type": "fault", "name": "F1", "bus": "b1", "phases": ["b", "c"], "ground": true,
                "fault_resistance_ohm": 0.002, "ground_resistance_ohm": 0.0,
                "start_time_s": 0.1, "clear_time_s": 0.25}
        ],
        "outputs": [{"type": "signal", "signal": "PV.pll_hold"},
            {"type": "signal", "signal": "PV.v_magnitude"}]});
    let r = run(&m);
    let (hold, v) = (r.values("S(PV.pll_hold)"), r.values("S(PV.v_magnitude)"));
    let changes = hold.windows(2).filter(|w| w[0] != w[1]).count();
    let low = v
        .iter()
        .zip(&r.t)
        .filter(|(_, t)| **t > 0.11 && **t < 0.24)
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), (x, _)| {
            (lo.min(*x), hi.max(*x))
        });
    eprintln!(
        "magnitude in the fault {:e} to {:e} pu, {changes} changes of the hold",
        low.0, low.1
    );
    assert!(
        low.1 > 0.7,
        "the magnitude swings above the release: {low:?}"
    );
    assert_eq!(changes, 2);
    let held: f64 = hold
        .iter()
        .zip(&r.t)
        .filter(|(_, t)| **t > 0.11 && **t < 0.25)
        .map(|(h, _)| *h)
        .sum::<f64>()
        / ((0.25 - 0.11) / 2e-5);
    assert!(held > 0.99, "{held}");
}
