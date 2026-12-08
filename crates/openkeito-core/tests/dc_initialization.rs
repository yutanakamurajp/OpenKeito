//! The dc part of the steady-state initialization (format 0.16, #79): the
//! dc sources, the dc sides of the converters, the segments of nonlinear
//! resistors and the states of diodes, solved at zero frequency and added to
//! the phasor solution.

mod common;

use common::{diagnostics, run_model as run, run_sim, try_run, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(name);
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn first(&self, name: &str) -> f64 {
        self.values(name)[0]
    }

    /// Largest |x(t) - x(0)| of the column over the run.
    fn drift(&self, name: &str) -> f64 {
        let v = self.values(name);
        v.iter().fold(0.0_f64, |m, x| m.max((x - v[0]).abs()))
    }

    fn codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

fn codes(model: &Value) -> Vec<&'static str> {
    diagnostics(model).iter().map(|d| d.code).collect()
}

fn model(version: &str, h: f64, end: f64, components: Vec<Value>, outputs: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": version,
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": components, "outputs": outputs})
}

fn node(n: &str) -> Value {
    json!({"type": "node_voltage", "node": n})
}

fn current(c: &str) -> Value {
    json!({"type": "branch_current", "component": c})
}

/// E = 100 V - R1 10 ohm - a nonlinear resistor - C 1 mF parallel to R2 20 ohm.
/// The characteristic has the segment i = 0.1 + 0.1225 (v - 10) from 10 V
/// to 50 V, in which the operating point lies.
fn nonlinear_circuit(method: &str, h: f64, end: f64) -> Value {
    let mut m = model(
        "0.16",
        h,
        end,
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                "waveform": {"type": "dc", "value": 100.0}}),
            json!({"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": 10.0}),
            json!({"type": "nonlinear_resistor", "name": "NL", "nodes": ["b", "c"],
                "characteristic": {"type": "table", "voltage_v": [-100.0, 0.0, 10.0, 50.0, 100.0],
                    "current_a": [-1.0, 0.0, 0.1, 5.0, 20.0]}}),
            json!({"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": 1e-3}),
            json!({"type": "resistor", "name": "R2", "nodes": ["c", "gnd"], "resistance_ohm": 20.0}),
        ],
        vec![node("b"), node("c"), current("R1"), current("NL")],
    );
    m["simulation"]["method"] = method.into();
    m
}

#[test]
fn a_dc_circuit_with_a_nonlinear_resistor_starts_at_its_operating_point_and_stays() {
    // On the segment: v_nl = 100 - 30 i and i = 0.1 + 0.1225 (v_nl - 10),
    // so 4.675 i = 11.125.
    let i = 11.125 / 4.675;
    let (vc, vb) = (20.0 * i, 100.0 - 10.0 * i);
    for method in ["2s-dirk", "trapezoidal"] {
        for h in [1e-5, 1e-4] {
            let r = run(&nonlinear_circuit(method, h, 10.0));
            assert!(r.codes().is_empty(), "{method} {h}: {:?}", r.codes());
            for (name, exact) in [("V(b)", vb), ("V(c)", vc), ("I(R1)", i), ("I(NL)", i)] {
                let x = r.first(name);
                assert!(
                    (x - exact).abs() <= 1e-9 * exact.abs(),
                    "{method} {h} {name}: {x} {exact}"
                );
                assert!(
                    r.drift(name) <= 1e-9 * exact.abs(),
                    "{method} {h} {name}: {}",
                    r.drift(name)
                );
            }
            let init = r.stats.initialization.as_ref().unwrap();
            assert!(init.relative_dc_voltage_deviation.unwrap() < 1e-9);
            assert_eq!(init.max_current_deviation_a, None);
        }
    }
}

#[test]
fn before_format_0_16_a_dc_source_is_not_a_steady_state() {
    let mut m = nonlinear_circuit("2s-dirk", 1e-4, 0.01);
    m["version"] = "0.15".into();
    assert_eq!(codes(&m), ["E180", "W184"]);
    // A sine with an offset is not one from 0.16 on either.
    let mut m = nonlinear_circuit("2s-dirk", 1e-4, 0.01);
    m["components"][0]["waveform"] =
        json!({"type": "sine", "amplitude": 10.0, "frequency_hz": 50.0, "offset": 100.0});
    assert_eq!(codes(&m), ["E180", "W184"]);
}

#[test]
fn a_step_starts_from_its_value_before_the_step() {
    let mut m = nonlinear_circuit("2s-dirk", 1e-4, 0.01);
    m["components"][0]["waveform"] =
        json!({"type": "step", "time_s": 1.0, "before": 100.0, "after": 50.0});
    let r = run(&m);
    let i = 11.125 / 4.675;
    assert!((r.first("I(R1)") - i).abs() <= 1e-9 * i);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
}

#[test]
fn an_inductor_of_the_dc_part_is_a_short_circuit() {
    let m = model(
        "0.16",
        1e-4,
        1.0,
        vec![
            json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                "waveform": {"type": "dc", "value": 100.0}}),
            json!({"type": "inductor", "name": "L", "nodes": ["a", "b"], "inductance_h": 0.1}),
            json!({"type": "resistor", "name": "R", "nodes": ["b", "gnd"], "resistance_ohm": 10.0}),
        ],
        vec![node("b"), current("L")],
    );
    let r = run(&m);
    assert!(
        (r.first("I(L)") - 10.0).abs() <= 1e-12 * 10.0,
        "{}",
        r.first("I(L)")
    );
    assert!((r.first("V(b)") - 100.0).abs() <= 1e-12 * 100.0);
    assert!(r.drift("I(L)") <= 1e-11 * 10.0, "{}", r.drift("I(L)"));
    assert!(r.codes().is_empty(), "{:?}", r.codes());
}

#[test]
fn dc_and_sine_sources_on_a_linear_network_add_up() {
    // A sine source and a dc source in series feed R - L; a capacitor with a
    // resistor sits across R. i(t) = E/R_total(dc) + the phasor current.
    let (r1, l, rc, c) = (2.0, 0.01, 50.0, 1e-4);
    let (e_dc, vm, f) = (40.0, 100.0, 50.0);
    let m = model(
        "0.16",
        1e-5,
        0.1,
        vec![
            json!({"type": "voltage_source", "name": "VS", "nodes": ["a", "m"],
                "waveform": {"type": "sine", "amplitude": vm, "frequency_hz": f}}),
            json!({"type": "voltage_source", "name": "VD", "nodes": ["m", "gnd"],
                "waveform": {"type": "dc", "value": e_dc}}),
            json!({"type": "resistor", "name": "R1", "nodes": ["a", "b"], "resistance_ohm": r1}),
            json!({"type": "inductor", "name": "L", "nodes": ["b", "c"], "inductance_h": l}),
            json!({"type": "resistor", "name": "RC", "nodes": ["c", "gnd"], "resistance_ohm": rc}),
            json!({"type": "capacitor", "name": "C", "nodes": ["c", "gnd"], "capacitance_f": c}),
        ],
        vec![node("c"), current("L")],
    );
    let r = run(&m);
    let w = 2.0 * std::f64::consts::PI * f;
    // Phasor of the sine (peak, sine reference): i = V / (R1 + jwL + RC || 1/(jwC)).
    let (zr, zi) = {
        let (yr, yi) = (1.0 / rc, w * c);
        let d = yr * yr + yi * yi;
        (r1 + yr / d, w * l - yi / d)
    };
    let d = zr * zr + zi * zi;
    // V = vm (sin): at t = 0 the current is Im(V/Z) with V = vm.
    let i0_ac = vm * (-zi) / d;
    let i_dc = e_dc / (r1 + rc);
    let i0 = r.first("I(L)");
    assert!(
        (i0 - (i_dc + i0_ac)).abs() <= 1e-8 * (i_dc.abs() + vm / d.sqrt()),
        "{i0} {}",
        i_dc + i0_ac
    );
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    let init = r.stats.initialization.as_ref().unwrap();
    assert!(init.relative_dc_voltage_deviation.unwrap() < 1e-3);
}

#[test]
fn a_diode_of_the_dc_part_takes_its_state_from_the_dc_solution() {
    for (forward, exact) in [(true, 100.0 / (10.0 + 0.01)), (false, 0.0)] {
        let nodes = if forward { ["a", "b"] } else { ["b", "a"] };
        let m = model(
            "0.16",
            1e-4,
            0.01,
            vec![
                json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                    "waveform": {"type": "dc", "value": 100.0}}),
                json!({"type": "diode", "name": "D", "nodes": nodes,
                    "on_resistance_ohm": 0.01, "off_resistance_ohm": 1e6}),
                json!({"type": "resistor", "name": "R", "nodes": ["b", "gnd"], "resistance_ohm": 10.0}),
                json!({"type": "capacitor", "name": "C", "nodes": ["b", "gnd"], "capacitance_f": 1e-4}),
            ],
            vec![current("R")],
        );
        let r = run(&m);
        let i = r.first("I(R)");
        if forward {
            assert!((i - exact).abs() <= 1e-9 * exact, "{i} {exact}");
        } else {
            // The blocking resistance lets 100 V / 1e6 ohm through.
            assert!(i.abs() <= 1e-4, "{i}");
        }
        assert!(r.stats.events.is_empty(), "{:?}", r.stats.events);
        assert!(r.codes().is_empty(), "{:?}", r.codes());
    }
}

#[test]
fn what_the_dc_part_cannot_hold_is_reported() {
    // A diode with a sine source on its set of nodes keeps E182; a nonlinear
    // resistor there is W186; a component without a dc model is E184.
    let mut m = nonlinear_circuit("2s-dirk", 1e-4, 0.01);
    m["components"].as_array_mut().unwrap().push(
        json!({"type": "voltage_source", "name": "VS", "nodes": ["c", "s"],
            "waveform": {"type": "sine", "amplitude": 1.0, "frequency_hz": 50.0}}),
    );
    m["components"].as_array_mut().unwrap().push(
        json!({"type": "resistor", "name": "RS", "nodes": ["s", "gnd"], "resistance_ohm": 1e3}),
    );
    assert_eq!(codes(&m), ["W186"]);
    m["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "diode", "name": "D", "nodes": ["s", "gnd"]}));
    assert!(codes(&m).contains(&"E182"), "{:?}", codes(&m));
    let mut m = nonlinear_circuit("2s-dirk", 1e-4, 0.01);
    m["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "nonlinear_inductor",
        "name": "LN", "nodes": ["c", "gnd"],
        "current_a": [1.0, 10.0], "flux_linkage_wb": [1.0, 1.5]}));
    assert_eq!(codes(&m), ["E184"]);
    // Excluded, the component is not on the dc part.
    m["components"][5]["initialization"] = "exclude".into();
    assert!(!codes(&m).contains(&"E184"), "{:?}", codes(&m));
}

/// Ratings of the converter: 2 MVA, 6.6 kV, 50 Hz, the default reactor.
const S_MVA: f64 = 2.0;
const V_KV: f64 = 6.6;
const VDC_V: f64 = 12e3;

/// The converter PV1 at the bus b1 of an ideal source of its rated voltage,
/// with its dc side `dc`.
fn converter(version: &str, h: f64, end: f64, reference: Value, dc: Vec<Value>) -> Value {
    let mut c = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "b1", "line_voltage_rms_v": V_KV * 1e3, "frequency_hz": 50.0}),
        json!({"type": "grid_following_converter", "name": "PV1", "bus": "b1",
            "rated_power_mva": S_MVA, "rated_voltage_kv": V_KV, "rated_frequency_hz": 50.0,
            "dc_voltage_kv": VDC_V / 1e3, "modulation_limit": 1.155, "dc_nodes": ["dc", "gnd"],
            "reference": reference}),
    ];
    c.extend(dc);
    model(
        version,
        h,
        end,
        c,
        vec![
            node("dc"),
            current("PV1"),
            json!({"type": "signal", "signal": "PV1.p"}),
            json!({"type": "signal", "signal": "PV1.q"}),
            json!({"type": "signal", "signal": "PV1.i_dc"}),
        ],
    )
}

/// The power the dc side gives: P at the bus plus R |i|^2 of the reactor.
fn dc_power(p_mw: f64) -> f64 {
    let i = p_mw.abs() * 1e6 / (3.0_f64.sqrt() * V_KV * 1e3);
    let r = 0.005 * V_KV * V_KV / S_MVA;
    p_mw * 1e6 + 3.0 * i * i * r
}

#[test]
fn a_rectifier_into_a_resistance_starts_at_the_voltage_of_its_power() {
    // The converter draws 1.5 MW from the bus into C || 96 ohm: V = sqrt(-P_dc R).
    let dc = || {
        vec![
            json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}),
            json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": 96.0}),
        ]
    };
    let reference = json!({"type": "power", "active_power_mw": -1.5});
    let m = converter("0.16", 1e-5, 1.0, reference.clone(), dc());
    assert!(codes(&m).is_empty(), "{:?}", codes(&m));
    let r = run(&m);
    let p = dc_power(-1.5);
    let v = (-p * 96.0).sqrt();
    let vdc = r.first("V(dc)");
    assert!((vdc - v).abs() <= 1e-9 * v, "{vdc} {v}");
    assert!((r.first("I(PV1.dc)") - p / v).abs() <= 1e-9 * (p / v).abs());
    assert!((r.first("S(PV1.i_dc)") - p / v).abs() <= 1e-9 * (p / v).abs());
    assert!((r.first("S(PV1.p)") + 0.75).abs() <= 1e-9);
    // The run stays: the voltage moves by the error of the source that
    // follows its signal, (w h)^2.
    assert!(r.drift("V(dc)") <= 2e-6 * v, "{}", r.drift("V(dc)") / v);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    // In format 0.15 the same dc side is in the phasor solution at 0 V
    // (W294), as before.
    let old = converter("0.15", 1e-5, 0.01, reference, dc());
    assert_eq!(codes(&old), ["W294"]);
    let r = run(&old);
    assert!(r.first("V(dc)").abs() < 1e-6);
}

#[test]
fn an_inverter_on_a_source_behind_a_resistance_takes_the_higher_voltage() {
    // E = 12.5 kV behind 2 ohm; the converter delivers 1.6 MW to the bus:
    // V (E - V) / R = P_dc has two roots, of which the run takes the higher.
    let (e, rs) = (12.5e3, 2.0);
    let dc = vec![
        json!({"type": "voltage_source", "name": "EB", "nodes": ["e", "gnd"],
            "waveform": {"type": "dc", "value": e}}),
        json!({"type": "resistor", "name": "RB", "nodes": ["e", "dc"], "resistance_ohm": rs}),
        json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}),
    ];
    let m = converter(
        "0.16",
        1e-5,
        0.5,
        json!({"type": "power", "active_power_mw": 1.6}),
        dc,
    );
    let r = run(&m);
    let p = dc_power(1.6);
    let v = (e + (e * e - 4.0 * p * rs).sqrt()) / 2.0;
    assert!(
        (r.first("V(dc)") - v).abs() <= 1e-9 * v,
        "{} {v}",
        r.first("V(dc)")
    );
    assert!(r.drift("V(dc)") <= 1e-6 * v, "{}", r.drift("V(dc)") / v);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    // 25 MW is more than E^2 / (4 R) = 19.5 MW can give.
    let dc = vec![
        json!({"type": "voltage_source", "name": "EB", "nodes": ["e", "gnd"],
            "waveform": {"type": "dc", "value": e}}),
        json!({"type": "resistor", "name": "RB", "nodes": ["e", "dc"], "resistance_ohm": rs}),
    ];
    let mut m = converter(
        "0.16",
        1e-5,
        0.01,
        json!({"type": "power", "active_power_mw": 25.0}),
        dc,
    );
    m["components"][1]["rated_power_mva"] = 30.0.into();
    let err = try_run(&m)
        .err()
        .expect("no operating point")
        .to_diagnostic();
    assert_eq!(err.code, "E206", "{err:?}");
}

#[test]
fn the_dc_part_solved_equals_the_same_circuit_started_by_hand() {
    // The dc side excluded with the initial voltage of the closed form
    // starts where the dc solution starts.
    let p = dc_power(-1.5);
    let v = (-p * 96.0).sqrt();
    let reference = json!({"type": "power", "active_power_mw": -1.5});
    let solved = converter(
        "0.16",
        1e-5,
        0.05,
        reference.clone(),
        vec![
            json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}),
            json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": 96.0}),
        ],
    );
    let by_hand = converter(
        "0.16",
        1e-5,
        0.05,
        reference,
        vec![
            json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4,
                "initial_voltage_v": v, "initialization": "exclude"}),
            json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": 96.0,
                "initialization": "exclude"}),
        ],
    );
    let (a, b) = (run(&solved), run(&by_hand));
    for name in ["V(dc)", "I(PV1.a)", "S(PV1.p)", "S(PV1.i_dc)"] {
        let (x, y) = (a.values(name), b.values(name));
        let scale = x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let worst = x
            .iter()
            .zip(&y)
            .skip(1)
            .fold(0.0_f64, |m, (p, q)| m.max((p - q).abs()));
        assert!(worst <= 1e-9 * scale, "{name}: {}", worst / scale);
    }
}

#[test]
fn a_divided_circuit_with_a_dc_part_gives_the_same_bits_on_any_number_of_threads() {
    // A 20 km Bergeron line from the bus of the converter to a load: two
    // parts, the dc part in the first.
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let m = converter(
        "0.16",
        1e-5,
        0.05,
        json!({"type": "power", "active_power_mw": -1.5}),
        vec![
            json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}),
            json!({"type": "resistor", "name": "RL", "nodes": ["dc", "gnd"], "resistance_ohm": 96.0}),
            json!({"type": "bergeron_line", "name": "LINE", "buses": ["b1", "b2"], "length_km": 20.0,
                "per_km": per_km}),
            json!({"type": "coupled_rl", "name": "LD", "buses": ["b2", "gnd"],
                "impedance": {"type": "sequence", "r1_ohm": 40.0, "l1_h": 0.02, "r0_ohm": 40.0, "l0_h": 0.02}}),
        ],
    );
    let run_on = |partitioning: &str, threads: usize| {
        let mut m = m.clone();
        m["simulation"]["partitioning"] = partitioning.into();
        let loaded = openkeito_model::load_str(&m.to_string()).expect("valid model");
        let mut sim = Simulator::from_model(&loaded.model).expect("builds");
        sim.use_threads(threads);
        run_sim(sim, 1e-5)
    };
    let bits = |r: &Run| -> Vec<Vec<u64>> {
        r.rows
            .iter()
            .map(|row| row.iter().map(|v| v.to_bits()).collect())
            .collect()
    };
    let (one, two) = (run_on("every_line", 1), run_on("every_line", 2));
    assert_eq!(one.stats.parts, 2);
    assert_eq!(bits(&one), bits(&two));
    let whole = run_on("off", 1);
    assert_eq!(whole.stats.parts, 1);
    for r in [&one, &whole] {
        let codes: Vec<&str> = r.stats.warnings.iter().map(|d| d.code).collect();
        assert!(codes.is_empty(), "{codes:?} {:?}", r.stats.warnings);
    }
    let (x, y) = (one.values("V(dc)"), whole.values("V(dc)"));
    let worst = x
        .iter()
        .zip(&y)
        .fold(0.0_f64, |m, (p, q)| m.max((p - q).abs()));
    assert!(worst <= 1e-9 * x[0], "{}", worst / x[0]);
}

#[test]
fn a_direct_current_into_a_node_that_only_capacitors_reach_is_e206() {
    let m = model(
        "0.16",
        1e-4,
        0.01,
        vec![
            json!({"type": "current_source", "name": "J", "nodes": ["gnd", "a"],
                "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "capacitor", "name": "C", "nodes": ["a", "gnd"], "capacitance_f": 1e-3}),
        ],
        vec![node("a")],
    );
    let err = try_run(&m).err().expect("no steady state").to_diagnostic();
    assert_eq!(err.code, "E206", "{err:?}");
    assert!(err.message.contains("V(a)"), "{}", err.message);
}

#[test]
fn a_dc_voltage_that_the_source_cannot_use_is_reported() {
    // 19 MW from 12.5 kV behind 2 ohm: the higher root is 7.2 kV, at which
    // the limit of the source, 1.155 * 7.2 kV / 2, is below the 5.4 kV it
    // needs. W293 says so at the start.
    let (e, rs) = (12.5e3, 2.0);
    let dc = vec![
        json!({"type": "voltage_source", "name": "EB", "nodes": ["e", "gnd"],
            "waveform": {"type": "dc", "value": e}}),
        json!({"type": "resistor", "name": "RB", "nodes": ["e", "dc"], "resistance_ohm": rs}),
        json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}),
    ];
    let mut m = converter(
        "0.16",
        1e-5,
        0.001,
        json!({"type": "power", "active_power_mw": 19.0}),
        dc,
    );
    m["components"][1]["rated_power_mva"] = 20.0.into();
    m["components"][0]["line_voltage_rms_v"] = 6600.0.into();
    let r = run(&m);
    assert!(r.codes().contains(&"W293"), "{:?}", r.codes());
    // With the rated dc voltage far below the operating point, Newton's
    // method may not reach it, and the hint says where it starts.
    let dc = vec![
        json!({"type": "voltage_source", "name": "EB", "nodes": ["e", "gnd"],
            "waveform": {"type": "dc", "value": e}}),
        json!({"type": "resistor", "name": "RB", "nodes": ["e", "dc"], "resistance_ohm": rs}),
    ];
    let mut m = converter(
        "0.16",
        1e-5,
        0.001,
        json!({"type": "power", "active_power_mw": 1.6}),
        dc,
    );
    m["components"][1]["dc_voltage_kv"] = 1.0.into();
    if let Err(err) = try_run(&m) {
        let d = err.to_diagnostic();
        assert_eq!(d.code, "E206");
        assert!(d.hint.contains("dc_voltage_kv"), "{}", d.hint);
    }
}

// Inductors at the dc side of a converter (others: dc_inductors.rs) ------------

fn dc_source(name: &str, a: &str, b: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": volts}})
}

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn inductor(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

/// The converter of `converter`, delivering `p_mw`, with a capacitor (or
/// not) and `dc` at its dc side, without outputs of its own.
fn converter_at(p_mw: f64, s_mva: f64, capacitor: bool, dc: Vec<Value>) -> Value {
    let mut dc = dc;
    if capacitor {
        dc.push(json!({"type": "capacitor", "name": "CDC", "nodes": ["dc", "gnd"], "capacitance_f": 2e-4}));
    }
    let reference = json!({"type": "power", "active_power_mw": p_mw});
    let mut m = converter("0.16", 1e-5, 0.04, reference, dc);
    m["components"][1]["rated_power_mva"] = s_mva.into();
    m.as_object_mut().unwrap().remove("outputs");
    m
}

/// `dc_power` at the rating `s_mva`.
fn dc_power_at(p_mw: f64, s_mva: f64) -> f64 {
    p_mw * 1e6 + (dc_power(p_mw) - p_mw * 1e6) * S_MVA / s_mva
}

#[test]
fn a_converter_with_inductors_at_its_dc_side_starts_at_its_operating_point() {
    let l = 1e-2;
    let (e, rb, rl) = (12.5e3, 2.0, 96.0);
    // Rectifier: V = sqrt(-P R); inverter: the higher root of V (E - V) / R = P.
    let p = dc_power(-1.5);
    let rectifier = ((-p * rl).sqrt(), (-p / rl).sqrt());
    let p = dc_power(1.6);
    let v = (e + (e * e - 4.0 * p * rb).sqrt()) / 2.0;
    let inverter = (v, p / v);
    for (what, p_mw, dc, (v, i)) in [
        (
            "rectifier, L at the dc node",
            -1.5,
            vec![inductor("L", "dc", "y", l), resistor("RL", "y", "gnd", rl)],
            rectifier,
        ),
        (
            "rectifier, L to gnd",
            -1.5,
            vec![resistor("RL", "dc", "y", rl), inductor("L", "y", "gnd", l)],
            rectifier,
        ),
        (
            "inverter, L at the dc node",
            1.6,
            vec![
                dc_source("EB", "e", "gnd", e),
                resistor("RB", "e", "k", rb),
                inductor("L", "k", "dc", l),
            ],
            inverter,
        ),
        (
            "inverter, L at the source",
            1.6,
            vec![
                dc_source("EB", "e", "gnd", e),
                inductor("L", "e", "k", l),
                resistor("RB", "k", "dc", rb),
            ],
            inverter,
        ),
        (
            "inverter, L to gnd",
            1.6,
            vec![
                dc_source("EB", "e", "f", e),
                resistor("RB", "e", "dc", rb),
                inductor("L", "gnd", "f", l),
            ],
            inverter,
        ),
    ] {
        for method in METHODS {
            for capacitor in [true, false] {
                let mut m = converter_at(p_mw, S_MVA, capacitor, dc.clone());
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                let errors = [
                    (r.first("V(dc)") - v).abs() / v,
                    (r.first("I(L)") - i).abs() / i,
                ];
                println!(
                    "{what}, {method}, C {capacitor}: V {:.1e}, I {:.1e}",
                    errors[0], errors[1]
                );
                assert!(errors[1] < 1e-9, "{what}: {errors:?}");
                // Without a capacitor the converter, a source of current one
                // step behind its power, acts on the inductor alone, which no
                // run can hold (W220 is right there).
                if capacitor {
                    assert!(errors[0] < 1e-9, "{what}: {errors:?}");
                    assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
                    assert!(r.drift("V(dc)") <= 3e-6 * v, "{}", r.drift("V(dc)") / v);
                }
            }
        }
    }
    // Without both, the dc side is the resistance and holds.
    let r = run(&converter_at(
        -1.5,
        S_MVA,
        false,
        vec![resistor("RL", "dc", "gnd", rl)],
    ));
    assert!((r.first("V(dc)") - rectifier.0).abs() < 1e-9 * rectifier.0);
    assert!(r.codes().is_empty(), "{:?}", r.stats.warnings);
}

#[test]
fn the_dc_voltage_of_a_converter_settles_only_where_its_power_can_be_drawn() {
    // 12.5 kV behind 2 ohm gives at most E^2 / (4 R) = 19.5 MW. Close to it
    // Newton's method comes nearer by half per solution, and the run must not
    // take one on the way; beyond it the voltages jump about.
    let (e, rb, s) = (12.5e3, 2.0, 60.0);
    let largest = e * e / (4.0 * rb);
    let dc = |l: bool| {
        let mut dc = vec![dc_source("EB", "e", "gnd", e), resistor("RB", "e", "k", rb)];
        if l {
            dc.push(inductor("L", "k", "dc", 1e-2));
        } else {
            dc[1] = resistor("RB", "e", "dc", rb);
        }
        dc
    };
    // The power at the bus for the power `p` of the dc side.
    let at_bus = |p: f64| {
        let (mut lo, mut hi) = (0.0, 60.0);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if dc_power_at(mid, s) < p {
                lo = mid
            } else {
                hi = mid
            }
        }
        lo
    };
    for with_l in [true, false] {
        for share in [0.5, 0.9, 0.99, 0.999999] {
            let mut m = converter_at(at_bus(share * largest), s, true, dc(with_l));
            m["simulation"]["end_time_s"] = 1e-4.into();
            let v = 0.5 * e * (1.0 + (1.0 - share).sqrt());
            let got = run(&m).first("V(dc)");
            println!(
                "{share} of the largest power, L {with_l}: {:.1e}",
                (got - v) / v
            );
            assert!((got - v).abs() < 1e-9 * v, "{share}: {got} {v}");
        }
        for share in [1.0001, 1.01, 1.28, 2.0, 2.6] {
            let m = converter_at(at_bus(share * largest), s, true, dc(with_l));
            let err = try_run(&m)
                .err()
                .expect("no operating point")
                .to_diagnostic();
            assert_eq!(err.code, "E206", "{share}: {err:?}");
        }
    }
}

#[test]
fn a_converter_behind_a_blocking_diode_starts_at_its_operating_point() {
    // While the diode blocks, the converter cannot draw its power through it:
    // from 5 ohm on, the iteration settles only from a conducting diode.
    let (e, p_mw) = (12.5e3, 1.5);
    let p = dc_power(p_mw);
    let diode = || json!({"type": "diode", "name": "D", "nodes": ["x", "dc"]});
    for r in [2.0, 5.0, 10.0] {
        let v = (e + (e * e - 4.0 * p * (r + 1e-3)).sqrt()) / 2.0;
        for dc in [
            vec![
                dc_source("EB", "e", "gnd", e),
                resistor("RB", "e", "x", r),
                diode(),
            ],
            vec![
                dc_source("EB", "e", "f", e),
                resistor("RB", "e", "x", r),
                diode(),
                inductor("L", "gnd", "f", 1e-2),
            ],
        ] {
            let got = run(&converter_at(p_mw, S_MVA, true, dc));
            assert!((got.first("V(dc)") - v).abs() < 1e-9 * v, "{r}");
            assert!(got.codes().is_empty(), "{r}: {:?}", got.stats.warnings);
        }
    }
    // Beyond the largest power E^2 / (4 R) it settles from neither state.
    let dc = vec![
        dc_source("EB", "e", "gnd", e),
        resistor("RB", "e", "x", 30.0),
        diode(),
    ];
    let err = try_run(&converter_at(p_mw, S_MVA, true, dc)).err().unwrap();
    assert_eq!(err.to_diagnostic().code, "E206");
}
