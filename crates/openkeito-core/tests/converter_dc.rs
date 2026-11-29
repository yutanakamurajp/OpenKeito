//! The dc side of the averaged grid-following converter (`dc_nodes`, format
//! 0.11): the power balance between its ac and dc sides, the same converter
//! with its dc current built from blocks and a controlled current source,
//! and the limit of its voltage that follows the dc voltage.

mod common;

use common::{diagnostics, run_model as run, Run};
use serde_json::{json, Value};

/// Ratings of the converter: 2 MVA, 6.6 kV, 50 Hz, the default reactor.
const S_MVA: f64 = 2.0;
const V_KV: f64 = 6.6;
const F_HZ: f64 = 50.0;
const R_PU: f64 = 0.005;
/// The rated dc voltage and the limit of the modulation.
const VDC_V: f64 = 12e3;
const M: f64 = 1.155;

/// Peak phase voltage at the rated voltage: 1 per unit.
fn v_base() -> f64 {
    (2.0_f64 / 3.0).sqrt() * V_KV * 1e3
}

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(name);
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn at(&self, name: &str, t: f64) -> f64 {
        let k = (0..self.t.len())
            .min_by(|&a, &b| (self.t[a] - t).abs().total_cmp(&(self.t[b] - t).abs()))
            .unwrap();
        self.values(name)[k]
    }

    /// The rows with from <= t <= to.
    fn window(&self, (from, to): (f64, f64)) -> impl Iterator<Item = usize> + '_ {
        (0..self.t.len()).filter(move |&k| self.t[k] >= from - 1e-12 && self.t[k] <= to + 1e-12)
    }

    fn warning_codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

/// A model of format 0.11 with the converter PV1 at the bus b1 of an ideal
/// source of its rated voltage.
fn model(h: f64, end: f64, converter: Value, more: Vec<Value>, controls: Value) -> Value {
    let mut pv = json!({"type": "grid_following_converter", "name": "PV1", "bus": "b1",
        "rated_power_mva": S_MVA, "rated_voltage_kv": V_KV, "rated_frequency_hz": F_HZ,
        "dc_voltage_kv": VDC_V / 1e3, "modulation_limit": M});
    for (k, v) in converter.as_object().unwrap() {
        pv[k] = v.clone();
    }
    let mut components = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_KV * 1e3, "frequency_hz": F_HZ}),
        pv,
    ];
    components.extend(more);
    json!({"format": "openkeito-model", "version": "0.11",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": components,
        "controls": controls})
}

/// The signals of PV1 as outputs, besides the circuit columns.
fn with_outputs(mut m: Value, signals: &[&str]) -> Value {
    let mut outputs: Vec<Value> = ["V(b1.a)", "V(b1.b)", "V(b1.c)"]
        .iter()
        .zip(["b1.a", "b1.b", "b1.c"])
        .map(|(_, n)| json!({"type": "node_voltage", "node": n}))
        .collect();
    outputs.push(json!({"type": "branch_current", "component": "PV1"}));
    for s in signals {
        outputs.push(json!({"type": "signal", "signal": s}));
    }
    m["outputs"] = Value::Array(outputs);
    m
}

/// Largest |V_dc I(PV1.dc) - (P at the bus + R |i|^2)| over 0.1 <= t <= 0.2 s,
/// in per unit of the rating.
fn worst_balance(r: &Run) -> f64 {
    let (va, vb, vc) = (
        r.values("V(b1.a)"),
        r.values("V(b1.b)"),
        r.values("V(b1.c)"),
    );
    let (ia, ib, ic) = (
        r.values("I(PV1.a)"),
        r.values("I(PV1.b)"),
        r.values("I(PV1.c)"),
    );
    let (idc, vdc) = (r.values("I(PV1.dc)"), r.values("S(PV1.v_dc)"));
    let r_ohm = r_ohm();
    let s = S_MVA * 1e6;
    let mut worst: f64 = 0.0;
    for k in r.window((0.1, 0.2)) {
        let p_bus = va[k] * ia[k] + vb[k] * ib[k] + vc[k] * ic[k];
        let loss = r_ohm * (ia[k] * ia[k] + ib[k] * ib[k] + ic[k] * ic[k]);
        let p_dc = vdc[k] * idc[k];
        worst = worst.max((p_dc - (p_bus + loss)).abs() / s);
    }
    worst
}

/// Resistance of a phase of the reactor in ohm.
fn r_ohm() -> f64 {
    R_PU * V_KV * V_KV / S_MVA
}

#[test]
fn the_dc_side_gives_the_power_of_the_ac_side_and_the_losses_of_the_reactor() {
    // A rectifier on a dc voltage source: 1.5 MW drawn from the bus. In the
    // steady state the dc side gives what the bus takes plus R |i|^2 of the
    // reactor (the energy of its inductance does not change in a balanced
    // steady state). Both sides are measured in the circuit: the bus from its
    // voltages and the phase currents, the dc side from I(PV1.dc).
    let h = 5e-5;
    let m = model(
        h,
        0.2,
        json!({"dc_nodes": ["dc", "gnd"],
            "reference": {"type": "power", "active_power_mw": -1.5, "reactive_power_mvar": 0.3}}),
        vec![
            json!({"type": "voltage_source", "name": "EDC", "nodes": ["dc", "gnd"],
                "waveform": {"type": "dc", "value": VDC_V}, "initialization": "exclude"}),
        ],
        json!([]),
    );
    assert!(diagnostics(&m).is_empty(), "{:?}", diagnostics(&m));
    let balance = |method: &str| {
        let mut m = m.clone();
        m["simulation"]["method"] = json!(method);
        let r = run(&with_outputs(m, &["PV1.p_dc", "PV1.i_dc", "PV1.v_dc"]));
        let worst = worst_balance(&r);
        (r, worst)
    };
    // The trapezoidal rule keeps the energy of the inductance of the
    // reactor; the L-stable 2s-dirk damps it a little, which shows as a
    // loss of 1.4e-5 of the rating at 50 us (27 W of 2 MVA).
    let (_, dirk) = balance("2s-dirk");
    assert!(dirk < 3e-5, "{dirk:e}");
    let (r, worst) = balance("trapezoidal");
    assert!(worst < 1e-6, "{worst:e}");
    // The dc node is not in the phasor solution, so its 12 kV are no
    // departure from the steady state (W220), nor is the dc current.
    assert!(r.warning_codes().is_empty(), "{:?}", r.warning_codes());
    let init = r.stats.initialization.as_ref().unwrap();
    assert!(
        init.relative_voltage_deviation < 1e-4,
        "{}",
        init.relative_voltage_deviation
    );
    // The power drawn: 1.5 MW at the bus, so the dc side gives a negative
    // power (it is charged) of 1.5 MW less the losses.
    let s = S_MVA * 1e6;
    let r_ohm = r_ohm();
    let p_dc = r.at("S(PV1.p_dc)", 0.2) * s;
    let i = 1.5_f64.hypot(0.3) * 1e6 / (3.0_f64.sqrt() * V_KV * 1e3);
    let expected = -1.5e6 + 3.0 * r_ohm * i * i;
    assert!((p_dc - expected).abs() < 1e-5 * s, "{p_dc} {expected}");
    assert!((r.at("I(PV1.dc)", 0.2) - p_dc / VDC_V).abs() < 1e-6, "i_dc");
    // The dc voltage signal is the voltage of the node.
    assert!((r.at("S(PV1.v_dc)", 0.2) - VDC_V).abs() < 1e-9);
}

/// A rectifier with a dc link: C and a resistive load on its dc nodes, a PI
/// of the dc voltage that sets the d current, and a step of the reference
/// of the dc voltage. `blocks` builds the dc current from the converter's
/// signals and a controlled current source instead of `dc_nodes`.
fn dc_link(blocks: bool, step: bool) -> Run {
    let (c_f, r_load) = (2e-4, VDC_V * VDC_V / 1.5e6);
    // MW injected at the bus: the load of 1.5 MW and the loss of the reactor
    // (fixed point of P = 1.5 MW + 3 R (P / (sqrt(3) V))^2).
    let p_load = VDC_V * VDC_V / r_load;
    let mut p_bus = p_load;
    for _ in 0..5 {
        let i = p_bus / (3.0_f64.sqrt() * V_KV * 1e3);
        p_bus = p_load + 3.0 * r_ohm() * i * i;
    }
    let p0 = -p_bus / 1e6;
    let mut converter = json!({
        "reference": {"type": "current", "d_pu": "id_ref", "q_pu": 0.0},
        "operating_point": {"active_power_mw": p0}});
    let mut more = vec![
        json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": c_f,
            "initial_voltage_v": VDC_V, "initialization": "exclude"}),
        json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": r_load,
            "initialization": "exclude"}),
    ];
    let mut controls = vec![
        json!({"type": "step", "name": "vdc_ref", "time_s": 0.05, "before": VDC_V,
            "after": if step { 0.9 * VDC_V } else { VDC_V }}),
        json!({"type": "measurement", "name": "vdc", "quantity": {"type": "node_voltage", "node": "dc"}}),
        json!({"type": "sum", "name": "vdc_err", "inputs": ["vdc_ref", "vdc"], "signs": [1.0, -1.0]}),
        json!({"type": "gain", "name": "u0", "input": "PV1.i_d", "gain": -1.0}),
        json!({"type": "pi", "name": "u", "input": "vdc_err", "proportional_gain": 2e-4,
            "integral_gain_per_s": 2e-2, "initial_integral": "u0", "output_min": -1.1, "output_max": 1.1}),
        json!({"type": "gain", "name": "id_ref", "input": "u", "gain": -1.0}),
    ];
    if blocks {
        // What the case of a rectifier did before dc_nodes: the power of the
        // source from its signals, divided by the measured dc voltage, into a
        // controlled current source (one time step late, like dc_nodes).
        more.push(
            json!({"type": "controlled_current_source", "name": "JDC", "nodes": ["dc", "gnd"],
            "signal": "i_dc", "initialization": "exclude"}),
        );
        controls.push(json!({"type": "expression", "name": "i_dc", "inputs": [],
            "variables": {"ed": "PV1.e.d", "eq": "PV1.e.q", "id": "PV1.i_d", "iq": "PV1.i_q", "v": "vdc"},
            "expression": format!("(ed * id + eq * iq) * {} / max(v, {})", S_MVA * 1e6, 0.1 * VDC_V)}));
    } else {
        converter["dc_nodes"] = json!(["dc", "gnd"]);
    }
    let m = model(5e-5, 0.15, converter, more, Value::Array(controls));
    let codes: Vec<&str> = diagnostics(&m).iter().map(|d| d.code).collect();
    assert!(codes.iter().all(|c| c.starts_with('W')), "{codes:?}");
    let mut m = with_outputs(m, &["vdc", "PV1.p", "PV1.i_d"]);
    m["outputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "branch_current", "component": "RL"}));
    run(&m)
}

#[test]
fn dc_nodes_match_the_same_dc_side_built_from_blocks() {
    // The two give the same dc voltage and power: the current of dc_nodes is
    // the one the blocks compute, and the limit of the voltage (1.155 * V_dc
    // / 2, 1.09 per unit at 0.9 V_dc) is not reached by this step.
    let (a, b) = (dc_link(false, true), dc_link(true, true));
    assert_eq!(a.t.len(), b.t.len());
    let (va, vb) = (a.values("S(vdc)"), b.values("S(vdc)"));
    let (pa, pb) = (a.values("S(PV1.p)"), b.values("S(PV1.p)"));
    let dv = va
        .iter()
        .zip(&vb)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max);
    let dp = pa
        .iter()
        .zip(&pb)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max);
    assert!(dv / VDC_V < 1e-9, "{dv:e}");
    assert!(dp < 1e-9, "{dp:e}");
    // The step is followed: 0.9 V_dc after 0.1 s, the load power with it.
    let v_end = a.at("S(vdc)", 0.15);
    assert!((v_end - 0.9 * VDC_V).abs() < 1e-3 * VDC_V, "{v_end}");
    let (lo, hi) = a
        .values("S(vdc)")
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
            (l.min(*v), h.max(*v))
        });
    assert!(lo > 0.85 * VDC_V && hi < 1.01 * VDC_V, "{lo} {hi}");
    // The step moves the operating point, which both report as the same
    // departure from the steady state (W220).
    let dev = |r: &Run| {
        r.stats
            .initialization
            .as_ref()
            .unwrap()
            .relative_voltage_deviation
    };
    assert!((dev(&a) - dev(&b)).abs() < 1e-9, "{} {}", dev(&a), dev(&b));
    // Without the step the dc side starts from its own initial values and
    // stays there: no departure is reported. The dc nodes, held by excluded
    // components only, are not compared with the phasor solution.
    for blocks in [false, true] {
        let r = dc_link(blocks, false);
        assert!(
            r.warning_codes().is_empty(),
            "{blocks}: {:?}",
            r.warning_codes()
        );
        assert!(dev(&r) < 1e-4, "{blocks}: {}", dev(&r));
    }
}

/// The converter on a dc voltage source that steps from VDC_V to `after` at
/// 20 ms; it injects 1 per unit of active current.
fn dc_step(after: f64, with_dc_nodes: bool) -> Run {
    let mut converter = json!({"reference": {"type": "current", "d_pu": 1.0, "q_pu": 0.0}});
    let mut more = Vec::new();
    if with_dc_nodes {
        converter["dc_nodes"] = json!(["dc", "gnd"]);
        more.push(
            json!({"type": "voltage_source", "name": "EDC", "nodes": ["dc", "gnd"],
            "waveform": {"type": "step", "time_s": 0.02, "before": VDC_V, "after": after},
            "initialization": "exclude"}),
        );
    }
    let m = model(5e-5, 0.08, converter, more, json!([]));
    let signals: &[&str] = if with_dc_nodes {
        &["PV1.i_d", "PV1.i_q", "PV1.e.d", "PV1.e.q", "PV1.e_max"]
    } else {
        &["PV1.i_d", "PV1.i_q", "PV1.e.d", "PV1.e.q"]
    };
    run(&with_outputs(m, signals))
}

#[test]
fn the_limit_of_the_voltage_follows_the_dc_voltage() {
    // 1 per unit of active current needs a source voltage of about
    // |1 + r + j x| = 1.016 per unit. At V_dc = 12 kV the limit is 1.155 *
    // 6000 / 5389 = 1.286 per unit, at 9 kV 0.964: below the voltage of the
    // bus, so the current cannot follow its reference. With a constant
    // dc_voltage_kv the same converter keeps the current.
    let low = 0.75 * VDC_V;
    let limit = |v: f64| M * v / 2.0 / v_base();
    let r = dc_step(low, true);
    // The limit signal is that of the voltage of the node, before and after.
    assert!((r.at("S(PV1.e_max)", 0.015) - limit(VDC_V)).abs() < 1e-12);
    assert!((r.at("S(PV1.e_max)", 0.06) - limit(low)).abs() < 1e-12);
    // Before the step the current is at its reference.
    assert!((r.at("S(PV1.i_d)", 0.019) - 1.0).abs() < 1e-3);
    // After it the source stays at its limit and the current misses its
    // reference by far.
    for t in [0.04, 0.06, 0.08] {
        let e = r.at("S(PV1.e.d)", t).hypot(r.at("S(PV1.e.q)", t));
        assert!((e - limit(low)).abs() < 1e-9, "{t}: {e}");
    }
    let i_d = r.at("S(PV1.i_d)", 0.08);
    assert!((i_d - 1.0).abs() > 0.2, "{i_d}");
    // Without dc_nodes the limit stays at 1.286 per unit and the current at
    // its reference.
    let c = dc_step(low, false);
    assert!((c.at("S(PV1.i_d)", 0.08) - 1.0).abs() < 1e-3);
    let e = c.at("S(PV1.e.d)", 0.08).hypot(c.at("S(PV1.e.q)", 0.08));
    assert!(e < limit(VDC_V) && e > 1.0, "{e}");
}

#[test]
fn dc_nodes_need_format_0_11_and_two_nodes_off_the_bus() {
    let converter = json!({"dc_nodes": ["dc", "gnd"],
        "reference": {"type": "power", "active_power_mw": 1.0}});
    let dc = vec![
        json!({"type": "voltage_source", "name": "EDC", "nodes": ["dc", "gnd"],
        "waveform": {"type": "dc", "value": VDC_V}, "initialization": "exclude"}),
    ];
    let codes =
        |m: &Value| -> Vec<&'static str> { diagnostics(m).iter().map(|d| d.code).collect() };
    let ok = model(5e-5, 0.01, converter.clone(), dc.clone(), json!([]));
    assert!(codes(&ok).is_empty(), "{:?}", codes(&ok));
    let mut old = ok.clone();
    old["version"] = json!("0.10");
    assert_eq!(codes(&old), ["E102"]);
    // The same dc node twice, and a phase of the bus.
    for nodes in [json!(["dc", "dc"]), json!(["b1.a", "gnd"])] {
        let mut c = converter.clone();
        c["dc_nodes"] = nodes.clone();
        assert_eq!(
            codes(&model(5e-5, 0.01, c, dc.clone(), json!([]))),
            ["E123"],
            "{nodes}"
        );
    }
    // A dc node that nothing else holds: only the current source of the
    // converter is at it.
    let m = model(5e-5, 0.01, converter.clone(), vec![], json!([]));
    assert_eq!(codes(&m), ["E143"]);
    // A signal as the limit of pi_dq needs 0.11 too.
    let pi = json!([{"type": "constant", "name": "lim", "value": 1.0},
        {"type": "constant", "name": "e0", "value": 0.0},
        {"type": "pi_dq", "name": "e", "inputs": ["e0", "e0"], "proportional_gain": 1.0,
            "integral_gain_per_s": 1.0, "output_max": "lim"}]);
    let mut m = model(
        5e-5,
        0.01,
        json!({"reference": {"type": "power", "active_power_mw": 1.0}}),
        vec![],
        pi,
    );
    assert_eq!(codes(&m), ["W183"]);
    m["version"] = json!("0.10");
    assert_eq!(codes(&m), ["E102", "W183"]);
}

/// The rectifier of the power balance with its dc side between `nodes`, fed
/// by sources that give V(nodes[0]) - V(nodes[1]) = VDC_V; trapezoidal rule.
fn wired(nodes: [&str; 2], vdc_after: Option<f64>) -> Run {
    let waveform = match vdc_after {
        Some(after) => json!({"type": "step", "time_s": 0.05, "before": VDC_V, "after": after}),
        None => json!({"type": "dc", "value": VDC_V}),
    };
    let mut more = vec![
        json!({"type": "voltage_source", "name": "EDC", "nodes": nodes,
        "waveform": waveform, "initialization": "exclude"}),
    ];
    // Two nodes off gnd: the negative one held by a resistor to gnd.
    if !nodes.contains(&"gnd") {
        more.push(
            json!({"type": "resistor", "name": "RN", "nodes": [nodes[1], "gnd"],
            "resistance_ohm": 1e3, "initialization": "exclude"}),
        );
    }
    let mut m = model(
        5e-5,
        0.1,
        json!({"dc_nodes": nodes,
            "reference": {"type": "power", "active_power_mw": -1.5, "reactive_power_mvar": 0.3}}),
        more,
        json!([]),
    );
    m["simulation"]["method"] = json!("trapezoidal");
    run(&with_outputs(
        m,
        &["PV1.p_dc", "PV1.i_dc", "PV1.v_dc", "PV1.e_max"],
    ))
}

#[test]
fn the_dc_side_has_the_same_polarity_whichever_dc_node_is_gnd() {
    // ["dc", "gnd"] measures one node, ["gnd", "n"] one node with the sign
    // reversed, ["p", "n"] two: the same dc voltage, limit and current.
    let base = wired(["dc", "gnd"], None);
    for nodes in [["gnd", "n"], ["p", "n"]] {
        let r = wired(nodes, None);
        for col in [
            "S(PV1.v_dc)",
            "S(PV1.e_max)",
            "S(PV1.i_dc)",
            "S(PV1.p_dc)",
            "I(PV1.dc)",
        ] {
            let (x, y) = (base.values(col), r.values(col));
            let scale = x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            let d = x
                .iter()
                .zip(&y)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(d <= 1e-12 * scale, "{nodes:?} {col}: {d:e} of {scale:e}");
        }
        assert!(r.warning_codes().is_empty(), "{:?}", r.warning_codes());
    }
    assert!((base.at("S(PV1.v_dc)", 0.1) - VDC_V).abs() < 1e-9);
    assert!(
        base.at("I(PV1.dc)", 0.1) < 0.0,
        "a rectifier charges the dc side"
    );
}

#[test]
fn the_dc_current_is_divided_by_at_least_a_tenth_of_the_rated_dc_voltage() {
    // The dc voltage steps to 500 V, below dc_voltage_kv / 10 = 1200 V: the
    // power is divided by 1200 V, so the dc power no longer balances the
    // power of the source (as the documentation says).
    let r = wired(["dc", "gnd"], Some(500.0));
    let s = S_MVA * 1e6;
    let floor = 0.1 * VDC_V;
    let (p, i) = (r.values("S(PV1.p_dc)"), r.values("S(PV1.i_dc)"));
    let mut checked = 0;
    for k in r.window((0.06, 0.1)) {
        assert!((i[k] - p[k] * s / floor).abs() <= 1e-9 * (p[k] * s / floor).abs().max(1.0));
        checked += 1;
    }
    assert!(checked > 100);
    // Above the floor the division is by the dc voltage itself.
    for k in r.window((0.01, 0.04)) {
        assert!((i[k] - p[k] * s / VDC_V).abs() <= 1e-9 * (p[k] * s / VDC_V).abs());
    }
}

#[test]
fn dc_components_in_the_phasor_solution_are_reported() {
    // A dc link left in the steady-state initialization starts at 0 V: the
    // limit of the converter is then 0 and the dc side never charges.
    let converter = json!({"dc_nodes": ["dc", "gnd"],
        "reference": {"type": "power", "active_power_mw": -1.5}});
    let link = |initialization: &str| {
        vec![
            json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4,
                "initial_voltage_v": VDC_V, "initialization": initialization}),
            json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": 96.0,
                "initialization": initialization}),
        ]
    };
    let included = model(5e-5, 0.05, converter.clone(), link("include"), json!([]));
    let d = diagnostics(&included);
    let codes: Vec<&str> = d.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["W294"]);
    assert!(d[0].hint.contains("\"exclude\""), "{}", d[0].hint);
    assert!(d[0].message.contains("\"CDC\"") && d[0].message.contains("\"RL\""));
    let r = run(&with_outputs(included, &["PV1.v_dc"]));
    assert!(r.values("S(PV1.v_dc)").iter().all(|v| v.abs() < 1e-6));
    // Excluded, they keep their initial values: no warning.
    let excluded = model(5e-5, 0.05, converter.clone(), link("exclude"), json!([]));
    assert!(diagnostics(&excluded).is_empty());
    let r = run(&with_outputs(excluded, &["PV1.v_dc"]));
    assert!((r.at("S(PV1.v_dc)", 0.0) - VDC_V).abs() < 1e-3);
    assert!(r.warning_codes().is_empty(), "{:?}", r.warning_codes());
    // Without the steady-state initialization nothing is reported.
    let mut none = model(5e-5, 0.05, converter, link("include"), json!([]));
    none["simulation"]["initialization"] = json!("none");
    assert!(diagnostics(&none).iter().all(|d| d.code != "W294"));
}
