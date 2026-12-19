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

// ---------------------------------------------------------------------------
// The angle of the held loop (format 0.23, `pll_hold_angle`).

/// What the loop does below `pll_freeze_voltage_pu`.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    /// No hold at all.
    Free,
    /// The hold that was there: the angle advances at omega0 + I.
    Advance,
    /// The angle of the positive sequence of the voltage.
    Positive,
}

/// The converter of examples/frt_positive_sequence.json (1 MVA, 690 V,
/// 50 Hz, on a grid of about 7.5 MVA) with a current reference of
/// `d_pu`, `q_pu`, a fault of `phases` through `rf` ohm from 0.1 s to 0.2 s,
/// and the hold `hold` below 0.5 pu (released above 0.6 pu).
fn ride(
    hold: Hold,
    phases: &[&str],
    ground: bool,
    rf: f64,
    (freeze, release): (f64, f64),
    reference: (f64, f64),
) -> Value {
    let mut m: Value =
        serde_json::from_str(include_str!("../../../examples/frt_positive_sequence.json")).unwrap();
    let components = m["components"].as_array_mut().unwrap();
    components.retain(|c| c["name"] != "F2");
    for c in components.iter_mut() {
        if c["name"] == "F1" {
            c["phases"] = json!(phases);
            c["ground"] = ground.into();
            c["fault_resistance_ohm"] = rf.into();
        }
        if c["name"] == "PV" {
            let pv = c.as_object_mut().unwrap();
            pv.remove("block");
            pv.insert("priority".into(), "reactive".into());
            pv.remove("pll_hold_angle");
            match hold {
                Hold::Free => {
                    pv.remove("pll_freeze_voltage_pu");
                    pv.remove("pll_release_voltage_pu");
                }
                Hold::Advance | Hold::Positive => {
                    pv.insert("pll_freeze_voltage_pu".into(), freeze.into());
                    pv.insert("pll_release_voltage_pu".into(), release.into());
                    let word = if hold == Hold::Advance {
                        "advance"
                    } else {
                        "positive_sequence"
                    };
                    pv.insert("pll_hold_angle".into(), word.into());
                }
            }
            // The converter of the example has one of the fields at most
            // once more: keep the reference as numbers.
            pv.insert(
                "reference".into(),
                json!({"type": "current", "d_pu": reference.0, "q_pu": reference.1}),
            );
        }
    }
    m["controls"] = json!([]);
    m["simulation"]["end_time_s"] = 0.3.into();
    m["outputs"] = json!([
        {"type": "signal", "signal": "PV.pll.d"},
        {"type": "signal", "signal": "PV.pll.q"},
        {"type": "signal", "signal": "PV.pll.theta"},
        {"type": "signal", "signal": "PV.pll.frequency_hz"},
        {"type": "signal", "signal": "PV.p"},
        {"type": "signal", "signal": "PV.q"}
    ]);
    m
}

/// A reactive current of 0.8 pu in the frame of the loop: on the voltage's
/// own frame no active power.
const REACTIVE: (f64, f64) = (0.0, -0.8);
const THREE_PHASES: [&str; 3] = ["a", "b", "c"];
/// 0.03 ohm on the grid of 0.063 ohm: 0.47 pu and a jump of the angle
/// of about 60 degrees.
const RESISTIVE: f64 = 0.03;

impl Run {
    /// The mean of a column over [t0, t1).
    fn window_mean(&self, name: &str, t0: f64, t1: f64) -> f64 {
        let k = self.col(name);
        let (mut sum, mut n) = (0.0, 0.0);
        for (t, r) in self.t.iter().zip(&self.rows) {
            if *t >= t0 && *t < t1 {
                sum += r[k];
                n += 1.0;
            }
        }
        sum / n
    }

    /// The error in degrees of the angle of the loop against the positive
    /// sequence of the voltage over whole periods: the angle of the mean of
    /// d + j q, in which a negative sequence averages out.
    fn angle_error_deg(&self, t0: f64, t1: f64) -> f64 {
        let d = self.window_mean("S(PV.pll.d)", t0, t1);
        let q = self.window_mean("S(PV.pll.q)", t0, t1);
        q.atan2(d).to_degrees()
    }

    /// The largest |f - 50 Hz| of the loop from `t0` on.
    fn frequency_swing(&self, t0: f64) -> f64 {
        let k = self.col("S(PV.pll.frequency_hz)");
        self.t
            .iter()
            .zip(&self.rows)
            .filter(|(t, _)| **t >= t0)
            .fold(0.0_f64, |m, (_, r)| m.max((r[k] - 50.0).abs()))
    }

    fn all_finite(&self) -> bool {
        self.rows.iter().all(|r| r.iter().all(|v| v.is_finite()))
    }
}

#[test]
fn in_a_resistive_fault_the_frame_stays_on_the_voltage_and_the_reactive_current_is_reactive() {
    // 0.47 pu and a jump of the angle of about 60 degrees at the start: the
    // loop that holds the old angle keeps the frame off the voltage by it
    // for the whole fault, and the current the reference makes reactive
    // is active in the voltage's frame. Following the positive sequence
    // puts the frame on the voltage from a quarter period after the start.
    let r = |hold| {
        run(&ride(
            hold,
            &THREE_PHASES,
            true,
            RESISTIVE,
            (0.5, 0.6),
            REACTIVE,
        ))
    };
    let (free, advance, positive) = (r(Hold::Free), r(Hold::Advance), r(Hold::Positive));
    // Three whole periods in the fault, long after the quarter period of
    // the start.
    let window = (0.13, 0.19);
    let errors = [&free, &advance, &positive].map(|r| r.angle_error_deg(window.0, window.1));
    let powers = [&free, &advance, &positive].map(|r| r.window_mean("S(PV.p)", window.0, window.1));
    eprintln!("frame error {errors:?} deg, active power {powers:?} pu");
    assert!(errors[2].abs() <= 1.0, "{errors:?}");
    assert!(errors[1].abs() > 30.0, "{errors:?}");
    assert!(powers[2].abs() <= 0.01, "{powers:?}");
    assert!(powers[1].abs() > 0.2, "{powers:?}");
    // Long after the clearing the loop is locked again.
    assert!((positive.window_mean("S(PV.pll.frequency_hz)", 0.28, 0.3) - 50.0).abs() < 1e-3);
    assert!(positive.angle_error_deg(0.28, 0.3).abs() < 0.1);
}

#[test]
fn the_dc_voltage_of_an_electrolyzer_falls_least_with_the_positive_sequence_angle() {
    // examples-scale case: a 60 MW electrolyzer behind a rectifier of 100 MVA
    // on a 230 kV grid (60 Hz, 50 us), a three-phase fault of 30 ohm at the
    // PCC from 1.0 s to 1.1 s. Without the hold the minimum of the dc
    // voltage is 1743 V (3050 V before the fault), with the hold of the old
    // angle 1113 V, and with the positive sequence 2095 V.
    let run_with = |hold| run(&electrolyzer(hold, 30.0));
    let min_vdc = |r: &Run| {
        let k = r.col("S(vdc)");
        r.t.iter()
            .zip(&r.rows)
            .filter(|(t, _)| **t >= 0.9)
            .fold(f64::INFINITY, |m, (_, row)| m.min(row[k]))
    };
    let (free, advance, positive) = (
        run_with(Hold::Free),
        run_with(Hold::Advance),
        run_with(Hold::Positive),
    );
    let (vf, va, vp) = (min_vdc(&free), min_vdc(&advance), min_vdc(&positive));
    eprintln!("minimum dc voltage: free {vf:.0} V, held {va:.0} V, positive sequence {vp:.0} V");
    assert!(vp >= 2000.0, "{vp}");
    assert!(vp > vf + 200.0, "{vp} {vf}");
    assert!(vp > va + 800.0, "{vp} {va}");
    // The frame is on the voltage in the fault, and the frequency does not
    // swing as it does without the hold.
    let error = |r: &Run| {
        let (d, q) = (
            r.window_mean("S(EL.v_d)", 1.02, 1.07),
            r.window_mean("S(EL.v_q)", 1.02, 1.07),
        );
        q.atan2(d).to_degrees()
    };
    let (ea, ep) = (error(&advance), error(&positive));
    eprintln!("frame error: held {ea:.1} deg, positive sequence {ep:.2} deg");
    assert!(ep.abs() <= 1.0 && ea.abs() > 20.0, "{ea} {ep}");
    let swing = |r: &Run| {
        let k = r.col("S(EL.pll.frequency_hz)");
        r.t.iter()
            .zip(&r.rows)
            .filter(|(t, _)| **t >= 1.1)
            .fold(0.0_f64, |m, (_, row)| m.max((row[k] - 60.0).abs()))
    };
    let (sf, sp) = (swing(&free), swing(&positive));
    eprintln!("swing of the frequency after the clearing: free {sf:.1} Hz, positive {sp:.1} Hz");
    assert!(sp < 0.2 * sf, "{sp} {sf}");
}

/// The electrolyzer case: the file's loop of EL as it is written (held
/// below 0.5 pu), without the hold, or with `pll_hold_angle`, for a fault
/// of `rf` ohm.
fn electrolyzer(hold: Hold, rf: f64) -> Value {
    let mut m: Value =
        serde_json::from_str(include_str!("data/electrolyzer_frt_3lg_30ohm.json")).unwrap();
    for c in m["components"].as_array_mut().unwrap() {
        match c["name"].as_str() {
            Some("F1") => c["fault_resistance_ohm"] = rf.into(),
            Some("EL") => {
                let el = c.as_object_mut().unwrap();
                match hold {
                    Hold::Free => {
                        el.remove("pll_freeze_voltage_pu");
                        el.remove("pll_release_voltage_pu");
                    }
                    Hold::Advance => {
                        el.insert("pll_hold_angle".into(), "advance".into());
                    }
                    Hold::Positive => {
                        el.insert("pll_hold_angle".into(), "positive_sequence".into());
                    }
                }
            }
            _ => {}
        }
    }
    if hold == Hold::Free {
        m["outputs"]
            .as_array_mut()
            .unwrap()
            .retain(|o| o["signal"] != "EL.pll_hold");
    }
    m
}

#[test]
fn unbalanced_faults_keep_the_frame_on_the_positive_sequence() {
    // Two phases to ground, two phases, one phase to ground (held below
    // 0.9 pu, as the voltage of the phases does not go below 0.5 pu): the
    // positive-sequence angle follows the voltage with a mean error of
    // under 1 degree, where the held old angle is off by degrees and the
    // frequency swings by tens of Hz when the fault is cleared.
    type Case<'a> = (&'a str, &'a [&'a str], bool, f64, (f64, f64));
    let cases: [Case; 3] = [
        ("2LG", &["b", "c"], true, RESISTIVE, (0.5, 0.6)),
        ("2LL", &["b", "c"], false, RESISTIVE, (0.5, 0.6)),
        ("1LG", &["a"], true, RESISTIVE, (0.9, 0.95)),
    ];
    for (name, phases, ground, rf, thresholds) in cases {
        let r = |hold| run(&ride(hold, phases, ground, rf, thresholds, REACTIVE));
        let (advance, positive) = (r(Hold::Advance), r(Hold::Positive));
        let (ea, ep) = (
            advance.angle_error_deg(0.12, 0.14),
            positive.angle_error_deg(0.12, 0.14),
        );
        let (sa, sp) = (advance.frequency_swing(0.2), positive.frequency_swing(0.2));
        eprintln!(
            "{name}: frame error {ea:.2} -> {ep:.2} deg, swing after it {sa:.1} -> {sp:.1} Hz"
        );
        assert!(ep.abs() <= 1.0, "{name}: {ep}");
        assert!(positive.all_finite(), "{name}");
        // After the clearing the swing is smaller than that of the old
        // hold (by a factor of ten in the 2-phase faults, where the old
        // angle has run on at the held frequency); never larger by more
        // than the noise where the hold is barely entered (1 phase).
        if name == "1LG" {
            assert!(sp <= sa + 0.5, "{name}: {sp} {sa}");
        } else {
            assert!(sp < 0.25 * sa && sp < 5.0, "{name}: {sp} {sa}");
        }
    }
}

#[test]
fn the_default_guard_avoids_the_noise_of_a_zero_voltage_and_the_old_angle_of_a_weak_one() {
    // The resistance of a three-phase fault leaves the converter from 0
    // to 0.1 pu (0 to 5 ohm at the PCC of a 230 kV case): the guard of
    // 0.02 pu is below every voltage that still has an angle, so the frame
    // follows it, and below the noise of zero voltage, so it does not
    // follow that.
    let ohms = [0.0, 0.00126, 0.0015, 0.0019, 0.0032, 0.0062];
    for rf in ohms {
        let r = |hold| run(&ride(hold, &THREE_PHASES, true, rf, (0.5, 0.6), REACTIVE));
        let (advance, positive) = (r(Hold::Advance), r(Hold::Positive));
        assert!(positive.all_finite(), "{rf}");
        let e = positive.angle_error_deg(0.13, 0.19);
        let power = positive.window_mean("S(PV.p)", 0.13, 0.19);
        let old = advance.angle_error_deg(0.13, 0.19);
        eprintln!("{rf} ohm: frame error {old:.1} -> {e:.2} deg, active power {power:.4} pu");
        assert!(e.abs() <= 5.0, "{rf}: {e}");
        assert!(power.abs() <= 0.01, "{rf}: {power}");
        if rf > 0.0 {
            assert!(old.abs() > 30.0, "{rf}: {old}");
        }
    }
    // The case of the electrolyzer: 0, 0.5, 1, 2 and 5 ohm at 230 kV leave
    // 0.02, 0.024, 0.03, 0.051 and 0.098 pu at the converter. The minimum
    // of the dc voltage is not below that without the hold (2228, 1941,
    // 1786, 1680, 1385 V in the recorded study) and not below that of the
    // old hold (2219, 1866, 1409, 273, 223 V); the dc voltage does not go
    // above the chopper's threshold (the noise of a guard of 0 makes the
    // chopper act at 3500 V).
    for rf in [0.0, 0.5, 1.0, 2.0, 5.0] {
        let vdc = |hold| {
            let r = run(&electrolyzer(hold, rf));
            let k = r.col("S(vdc)");
            let post = r.t.iter().zip(&r.rows).filter(|(t, _)| **t >= 0.9);
            post.fold((f64::INFINITY, 0.0_f64), |(lo, hi), (_, row)| {
                (lo.min(row[k]), hi.max(row[k]))
            })
        };
        let (free, advance, positive) = (vdc(Hold::Free), vdc(Hold::Advance), vdc(Hold::Positive));
        eprintln!(
            "{rf} ohm: minimum dc voltage free {:.0}, held {:.0}, positive {:.0} V (maximum {:.0})",
            free.0, advance.0, positive.0, positive.1
        );
        assert!(positive.0 >= free.0 - 10.0, "{rf}: {positive:?} {free:?}");
        assert!(
            positive.0 >= advance.0 - 10.0,
            "{rf}: {positive:?} {advance:?}"
        );
        assert!(positive.1 < 3300.0, "{rf}: {positive:?}");
    }
}

/// Three phases of an amplitude that follows the table `times_s` /
/// `values` (per unit) at 50 Hz, a loop that holds all along and takes
/// the angle of their positive sequence, and the outputs of both.
fn sweep_model(times_s: &[f64], values: &[f64], end: f64) -> Value {
    let mut controls = vec![
        json!({"type": "time_series", "name": "amp", "times_s": times_s, "values": values,
            "interpolation": "linear"}),
        json!({"type": "constant", "name": "hold", "value": 1.0}),
    ];
    for (k, ph) in ["a", "b", "c"].iter().enumerate() {
        controls.push(
            json!({"type": "sine_wave", "name": format!("s{ph}"), "amplitude": 1.0,
            "frequency_hz": 50.0, "phase_deg": -120.0 * k as f64}),
        );
        controls.push(json!({"type": "product", "name": format!("x{ph}"),
            "inputs": ["amp", format!("s{ph}")]}));
    }
    controls.push(json!({"type": "positive_sequence", "name": "pos",
        "inputs": ["xa", "xb", "xc"], "nominal_frequency_hz": 50.0}));
    controls.push(
        json!({"type": "pll", "name": "pll", "inputs": ["xa", "xb", "xc"],
        "nominal_frequency_hz": 50.0, "rated_amplitude": 1.0, "proportional_gain": 177.7,
        "integral_gain_per_s": 15791.0, "hold": "hold",
        "hold_angle_inputs": ["pos.a", "pos.b", "pos.c"]}),
    );
    json!({"format": "openkeito-model", "version": "0.23",
        "simulation": {"time_step_s": 1e-5, "end_time_s": end},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
        ],
        "controls": controls,
        "outputs": [{"type": "signal", "signal": "pll.theta"},
            {"type": "signal", "signal": "pll.frequency_hz"},
            {"type": "signal", "signal": "pos.magnitude"},
            {"type": "signal", "signal": "pos.angle"}]})
}

#[test]
fn the_held_angle_is_finite_across_the_guard_and_at_zero_voltage() {
    // The amplitude goes from 1 pu down through the guard (0.02 pu) to
    // exactly 0, stays there, comes back across the guard to 0.04, falls
    // below it again and returns to 1. Over the whole run the loop holds.
    // Above the guard its angle is that of the positive sequence; below it,
    // and at 0 V where atan2(0, 0) would have no meaning, it advances at the
    // held frequency, which stays omega0 + I = 50 Hz.
    let times = [0.0, 0.02, 0.04, 0.06, 0.08, 0.10, 0.12, 0.14];
    let values = [1.0, 1.0, 0.0, 0.0, 0.04, 0.01, 0.03, 1.0];
    let r = run(&sweep_model(&times, &values, 0.16));
    assert!(r.all_finite());
    let (theta, f) = (r.values("S(pll.theta)"), r.values("S(pll.frequency_hz)"));
    let (magnitude, angle) = (r.values("S(pos.magnitude)"), r.values("S(pos.angle)"));
    let two_pi = 2.0 * std::f64::consts::PI;
    let wrap = |x: f64| x.rem_euclid(two_pi);
    let (mut zero, mut below, mut above, mut crossings) = (0, 0, 0, 0);
    let mut worst_follow: f64 = 0.0;
    let mut worst_advance: f64 = 0.0;
    for k in 1..r.t.len() {
        assert!((0.0..two_pi).contains(&theta[k]), "{k}: {}", theta[k]);
        assert!((f[k] - 50.0).abs() < 1e-9, "{k}: {}", f[k]);
        let (m, m_before) = (magnitude[k], magnitude[k - 1]);
        if (m >= 0.02) != (m_before >= 0.02) {
            crossings += 1;
        }
        // The ramps of the amplitude land on the guard to rounding: those
        // rows may fall on either side of it.
        if (m - 0.02).abs() < 1e-9 || (m_before - 0.02).abs() < 1e-9 {
            continue;
        }
        if m >= 0.02 {
            above += 1;
            // The angle of the positive sequence at the grid point itself.
            let e = wrap(theta[k] - angle[k] + std::f64::consts::PI) - std::f64::consts::PI;
            worst_follow = worst_follow.max(e.abs());
        } else {
            if m == 0.0 {
                zero += 1;
            } else {
                below += 1;
            }
            // From the angle of the grid point before, the step of the
            // held frequency, unless that one followed the inputs (its
            // angle is wrapped to [0, 2 pi) in either case).
            if m_before < 0.02 {
                let step =
                    wrap(theta[k] - theta[k - 1] + std::f64::consts::PI) - std::f64::consts::PI;
                worst_advance = worst_advance.max((step - two_pi * f[k] * 1e-5).abs());
            }
        }
    }
    eprintln!(
        "rows above the guard {above}, below {below}, at 0 V {zero}, crossings {crossings}; \
         follows to {worst_follow:e} rad, advances to {worst_advance:e} rad"
    );
    assert!(
        zero > 1000 && below > 1000 && above > 1000,
        "{zero} {below} {above}"
    );
    assert_eq!(crossings, 4);
    assert!(worst_follow < 1e-9, "{worst_follow}");
    assert!(worst_advance < 1e-9, "{worst_advance}");
}

#[test]
fn a_hold_from_the_start_in_the_steady_state_has_the_positive_sequence_exact() {
    // The loop holds from t = 0 (pll_freeze_voltage_pu 1.5, above the
    // 1 pu of the steady state) in the steady-state initialization. The
    // block of the positive sequence fills its history with the vector of
    // t = 0 turned back at the rated frequency, so the angle is that of the
    // voltage from the first grid point: no jump of 54 degrees for a quarter
    // period, and no W220 for a control that does not start in its steady
    // state.
    let mut m = ride(
        Hold::Positive,
        &THREE_PHASES,
        true,
        RESISTIVE,
        (1.5, 1.5),
        (0.8, 0.0),
    );
    m["simulation"]["initialization"] = "steady_state".into();
    m["simulation"]["end_time_s"] = 0.08.into();
    m["outputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "signal", "signal": "PV.pll_hold"}));
    let r = run(&m);
    // The loop holds at every grid point, from t = 0.
    assert!(r.values("S(PV.pll_hold)").iter().all(|h| *h == 1.0));
    assert!(!r.codes().contains(&"W220"), "{:?}", r.codes());
    let worst =
        r.t.iter()
            .zip(&r.rows)
            .filter(|(t, _)| **t <= 0.02)
            .fold(0.0_f64, |w, (_, row)| {
                let (d, q) = (row[r.col("S(PV.pll.d)")], row[r.col("S(PV.pll.q)")]);
                w.max(q.atan2(d).to_degrees().abs())
            });
    eprintln!("largest frame error in the first 20 ms: {worst:.4} deg");
    assert!(worst < 1e-3, "{worst}");
}

#[test]
fn advance_is_the_hold_that_was_there_to_the_last_bit() {
    // Writing "advance" is writing nothing: the same blocks, the same bits.
    let mut with_word = ride(
        Hold::Advance,
        &THREE_PHASES,
        true,
        RESISTIVE,
        (0.5, 0.6),
        REACTIVE,
    );
    let without = {
        let mut m = with_word.clone();
        m["version"] = "0.16".into();
        for c in m["components"].as_array_mut().unwrap() {
            if c["name"] == "PV" {
                c.as_object_mut().unwrap().remove("pll_hold_angle");
            }
        }
        m
    };
    with_word["version"] = "0.23".into();
    let (a, b) = (run(&with_word), run(&without));
    assert_eq!(a.columns, b.columns);
    assert_eq!(a.bits(), b.bits());
    // The positive sequence is another loop.
    let positive = run(&ride(
        Hold::Positive,
        &THREE_PHASES,
        true,
        RESISTIVE,
        (0.5, 0.6),
        REACTIVE,
    ));
    assert_ne!(positive.bits(), a.bits());
}

#[test]
fn what_the_hold_angle_needs_is_reported() {
    let mut m = ride(
        Hold::Positive,
        &THREE_PHASES,
        true,
        RESISTIVE,
        (0.5, 0.6),
        REACTIVE,
    );
    assert!(codes(&m).iter().all(|c| *c != "E291"), "{:?}", codes(&m));
    // Without the voltage that starts the hold there is no hold to choose
    // the angle of.
    let pv = |m: &mut Value| -> serde_json::Map<String, Value> {
        let all = m["components"].as_array_mut().unwrap();
        all.iter_mut()
            .find(|c| c["name"] == "PV")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .clone()
    };
    let mut converter = pv(&mut m);
    converter.remove("pll_freeze_voltage_pu");
    converter.remove("pll_release_voltage_pu");
    let mut without = m.clone();
    for c in without["components"].as_array_mut().unwrap() {
        if c["name"] == "PV" {
            *c = Value::Object(converter.clone());
        }
    }
    assert_eq!(codes(&without), ["E291"]);
    // The format before the field has no such word.
    m["version"] = "0.22".into();
    assert_eq!(codes(&m), ["E102"]);
}

#[test]
fn a_zero_minimum_still_never_takes_the_angle_of_nothing() {
    // With hold_angle_minimum_pu 0 every magnitude passes the guard, but
    // not 0 itself: at exactly 0 V (and at -0.0, whose atan2 would be -pi
    // or pi) the angle goes on at the held frequency, 50 Hz, from 0.3 rad.
    for zero in [0.0, -0.0] {
        let mut controls = vec![json!({"type": "constant", "name": "hold", "value": 1.0})];
        for ph in ["xa", "xb", "xc"] {
            controls.push(json!({"type": "constant", "name": ph, "value": zero}));
        }
        controls.push(json!({"type": "positive_sequence", "name": "pos",
            "inputs": ["xa", "xb", "xc"], "nominal_frequency_hz": 50.0}));
        controls.push(
            json!({"type": "pll", "name": "pll", "inputs": ["xa", "xb", "xc"],
            "nominal_frequency_hz": 50.0, "rated_amplitude": 1.0, "proportional_gain": 177.7,
            "integral_gain_per_s": 15791.0, "initial_angle_rad": 0.3, "hold": "hold",
            "hold_angle_inputs": ["pos.a", "pos.b", "pos.c"], "hold_angle_minimum_pu": 0.0}),
        );
        let m = json!({"format": "openkeito-model", "version": "0.23",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 0.03},
            "components": [
                {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
            ],
            "controls": controls,
            "outputs": [{"type": "signal", "signal": "pll.theta"}]});
        let r = run(&m);
        assert!(r.all_finite());
        let theta = r.values("S(pll.theta)");
        let two_pi = 2.0 * std::f64::consts::PI;
        for (k, th) in theta.iter().enumerate().skip(1) {
            let expected = (0.3 + two_pi * 50.0 * 1e-5 * k as f64).rem_euclid(two_pi);
            assert!(
                (th - expected).abs() < 1e-9,
                "{zero} row {k}: {th} {expected}"
            );
        }
    }
}
