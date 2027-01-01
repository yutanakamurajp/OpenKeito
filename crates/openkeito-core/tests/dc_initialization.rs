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

fn capacitor(name: &str, node: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"], "capacitance_f": farads})
}

/// In some orders of the components the diode settles at once as a blocking
/// one. That solution is not refined, and what hangs behind the resistance of
/// the blocking diode is off by its rounding: up to 2.2e-6 of the voltage in
/// the circuits below, a current of less than 1e-11 A.
const UNREFINED: f64 = 1e-5;

/// Runs the model with both solvers, with its components in both orders, and
/// hands the runs, which must have no warning, to `check`.
fn in_every_order(model: &Value, check: impl Fn(&str, &Run)) {
    for reversed in [false, true] {
        for solver in ["dense", "sparse"] {
            let mut m = model.clone();
            if reversed {
                m["components"].as_array_mut().unwrap().reverse();
            }
            m["simulation"]["linear_solver"] = solver.into();
            let r = run(&m);
            assert!(r.codes().is_empty(), "{:?}", r.codes());
            check(&format!("reversed {reversed}, {solver}"), &r);
        }
    }
}

#[test]
fn a_supply_behind_a_diode_starts_without_a_load() {
    // Without a current the capacitor is at the voltage of the source. One
    // rounding of that voltage across the 1 mohm of the diode was a reverse
    // current, and the diode went back and forth to E206 (#387). No nonlinear
    // resistor is there, so no path either: only refined solutions end it.
    for volts in [12.0, 24.0, 48.0] {
        let circuit = model(
            "0.24",
            1e-6,
            1e-5,
            vec![
                dc_source("E", "s", "gnd", volts),
                resistor("R1", "s", "a", 0.05),
                json!({"type": "diode", "name": "D", "nodes": ["a", "k"],
                    "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e8}),
                resistor("R2", "k", "o", 0.01),
                capacitor("C", "o", 1e-3),
            ],
            vec![node("o")],
        );
        in_every_order(&circuit, |what, r| {
            for v in r.values("V(o)") {
                assert!(
                    (v - volts).abs() <= UNREFINED * volts,
                    "{volts} V, {what}: {v}"
                );
            }
        });
    }
}

#[test]
fn a_diode_without_a_load_settles_on_the_path() {
    // Behind the diode a nonlinear resistor that conducts from 1.5 V on, so
    // the solution is followed along a path (#358). No current flows where q
    // is at most 1.5 V below o, and through the diode only at 0 V.
    let circuit = model(
        "0.24",
        1e-5,
        3e-5,
        vec![
            dc_source("E", "s", "gnd", 12.0),
            resistor("R1", "s", "a", 0.08556),
            json!({"type": "diode", "name": "D", "nodes": ["a", "o"],
                "on_resistance_ohm": 1e-3, "off_resistance_ohm": 6.024e6}),
            capacitor("C1", "o", 1e-4),
            json!({"type": "nonlinear_resistor", "name": "N", "nodes": ["o", "q"],
                "characteristic": {"type": "table", "symmetric": false,
                    "voltage_v": [-1.0, 0.0, 1.5, 2.0], "current_a": [0.0, 0.0, 0.0, 3793.0]}}),
            capacitor("C2", "q", 1e-4),
        ],
        vec![node("o"), node("q")],
    );
    in_every_order(&circuit, |what, r| {
        for (o, q) in r.values("V(o)").iter().zip(r.values("V(q)")) {
            assert!((o - 12.0).abs() <= UNREFINED * 12.0, "{what}: {o}");
            assert!(q >= 10.5 - 1e-9, "{what}: {q}");
        }
        assert!(r.drift("V(q)") <= 1e-9, "{what}: {}", r.drift("V(q)"));
    });
}

#[test]
fn a_dc_system_at_a_voltage_on_the_breakpoints_starts() {
    // 500 kV without a connection to gnd: each pole at 250 kV, on a breakpoint
    // of its arrester, and held by 10 Gohm and by 100 Mohm to a node m, which
    // is at 0 V by symmetry. Not refined, the solutions on the path were off
    // by more than its width, and the arresters moved to and fro to E206
    // (#387).
    let (half, r, leak) = (250e3, 1e-3, 1.0 / 1e10 + 1.0 / 1e8);
    let arrester = |name: &str, node: &str| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [node, "gnd"],
            "characteristic": {"type": "table", "symmetric": true,
                "voltage_v": [240e3, 250e3, 260e3], "current_a": [1e-6, 1e-5, 1e-4]}})
    };
    let circuit = model(
        "0.24",
        1e-6,
        2e-5,
        vec![
            dc_source("E", "s", "t", 2.0 * half),
            resistor("R1", "s", "p", r),
            resistor("R2", "t", "n", r),
            resistor("R3", "p", "gnd", 1e10),
            arrester("Ap", "p"),
            capacitor("C1", "p", 1e-7),
            resistor("R4", "n", "gnd", 1e10),
            arrester("An", "n"),
            capacitor("C2", "n", 1e-7),
            resistor("R5", "p", "m", 1e8),
            resistor("R6", "m", "n", 1e8),
        ],
        vec![node("p"), node("n"), current("Ap"), current("An")],
    );
    // The pole is d below 250 kV, on the segment that ends there:
    // d / r = (250 kV - d) leak + 1e-5 A - g d.
    let g = 9e-6 / 10e3;
    let d = (half * leak + 1e-5) / (1.0 / r + leak + g);
    in_every_order(&circuit, |what, run| {
        for (volts, amperes, sign) in [("V(p)", "I(Ap)", 1.0), ("V(n)", "I(An)", -1.0)] {
            for v in run.values(volts) {
                assert!(
                    (sign * v - (half - d)).abs() <= 1e-10 * half,
                    "{what}: {volts} {v}"
                );
            }
            for i in run.values(amperes) {
                assert!(
                    (sign * i - (1e-5 - g * d)).abs() <= 1e-11,
                    "{what}: {amperes} {i}"
                );
            }
        }
    });
}

/// A dc source E between `s` and `m`, a cable of `rp` to `p`, 100 ohm between
/// the poles, 100 nF from both to gnd, and the insulations of `p` and `m`.
fn ungrounded(rp: f64, insulation: [Option<f64>; 2], coil: bool) -> Value {
    let end = if coil { "q" } else { "p" };
    let mut c = vec![
        dc_source("E", "s", "m", 1500.0),
        resistor("Rp", "s", end, rp),
        resistor("Rl", "p", "m", 100.0),
        capacitor("Cp", "p", 1e-7),
        capacitor("Cm", "m", 1e-7),
    ];
    if coil {
        c.push(inductor("L", "q", "p", 1e-6));
    }
    for (node, r) in ["p", "m"].iter().zip(insulation) {
        c.extend(r.map(|r| resistor(&format!("I{node}"), node, "gnd", r)));
    }
    model("0.24", 1e-5, 1e-4, c, vec![node("p"), node("m")])
}

#[test]
fn the_insulation_holds_the_poles_beside_small_resistances() {
    // Without a connection to gnd but the insulations, their currents add up to
    // 0: V(p) / Rip = - V(m) / Rim, and V(p) - V(m) = E Rl / (Rl + Rp) but for
    // their current in the cable (#433).
    for (rp, plus, minus) in [
        // Off by 0.118 V: the solution of a circuit without an inductor.
        (1e-3, Some(1e10), Some(2e10)),
        // The insulations are 4e-14, 1e-14 and 1e-16 of the cable.
        (1e-3, Some(1e11), Some(2e11)),
        (1e-5, Some(5e10), Some(1e11)),
        (1e-5, Some(1e12), Some(3e12)),
        // One pole alone.
        (1e-3, None, Some(1e11)),
        (1e-5, Some(1e12), None),
    ] {
        let between = 1500.0 * 100.0 / (100.0 + rp);
        let p = match (plus, minus) {
            (Some(p), Some(m)) => between * p / (p + m),
            (None, _) => between,
            _ => 0.0,
        };
        for coil in [false, true] {
            in_every_order(&ungrounded(rp, [plus, minus], coil), |what, r| {
                for (name, exact) in [("V(p)", p), ("V(m)", p - between)] {
                    let x = r.first(name);
                    assert!(
                        (x - exact).abs() < 1e-5 && r.drift(name) < 1e-5,
                        "{rp} {plus:?} {minus:?} {coil} {what} {name}: {x} {exact}"
                    );
                }
                assert!(r.codes().is_empty(), "{what}: {:?}", r.codes());
            });
        }
    }
}

#[test]
fn grids_that_a_very_large_resistance_joins_keep_their_charge() {
    // Nothing joins two grids to gnd but capacitors: 100 nF at every pole. No
    // current flows in the resistance between them, so m and w have one
    // voltage v: 2 v + 1500 V + 2 v + 300 V = 0.
    for join in [1e6, 1e11, 1e14] {
        let mut m = ungrounded(1e-5, [None, None], false);
        let components = m["components"].as_array_mut().unwrap();
        components.extend([
            dc_source("E2", "t", "w", 300.0),
            resistor("R2", "t", "u", 1e-5),
            resistor("Rl2", "u", "w", 1e6),
            resistor("J", "m", "w", join),
            capacitor("Cu", "u", 1e-7),
            capacitor("Cw", "w", 1e-7),
        ]);
        let between = 1500.0 * 100.0 / (100.0 + 1e-5) + 300.0;
        in_every_order(&m, |what, r| {
            let x = r.first("V(m)");
            let exact = -between / 4.0;
            assert!((x - exact).abs() < 1e-5, "{join} {what}: {x} {exact}");
        });
    }
}

#[test]
fn sources_of_current_within_the_poles_leave_nothing_to_the_insulation() {
    // 701.3 A into p, and 0.1 A and 55.2 A into q and w, 1 mohm beside it,
    // return through 1 ohm to m. Their sum at m is rounded, by an amount that
    // depends on their order: 1e-13 A, 1e-2 of what the insulations carry
    // (#433).
    let (jp, jq, jw) = (701.3, 0.1, 55.2);
    let source = |name: &str, to: &str, amperes: f64| {
        json!({"type": "current_source", "name": name, "nodes": ["m", to],
            "waveform": {"type": "dc", "value": amperes}})
    };
    let c = vec![
        source("Jp", "p", jp),
        source("Jq", "q", jq),
        source("Jw", "w", jw),
        resistor("Rw", "w", "p", 1e-3),
        resistor("Rq", "q", "p", 1e-3),
        resistor("Rl", "p", "m", 1.0),
        resistor("Ip", "p", "gnd", 1e13),
        resistor("Im", "m", "gnd", 3e13),
        capacitor("Cp", "p", 1e-7),
        capacitor("Cm", "m", 1e-7),
    ];
    let m = model("0.24", 1e-5, 1e-4, c, vec![node("p"), node("m")]);
    in_every_order(&m, |what, r| {
        let (x, exact) = (r.first("V(p)"), (jp + jq + jw) / 4.0);
        assert!((x - exact).abs() < 1e-5, "{what}: {x} {exact}");
    });
}

#[test]
fn a_grid_just_inside_the_ratio_is_refined_beside_a_weak_one() {
    // The insulation of the first grid is 1.1e-9 of its cable: no sum of its
    // equations, and the rounding of the cable leaves 0.5 mV. The second is
    // weakly held, and its sum turns the refinement on for both. By hand:
    // the insulation currents of p and m add up to 0, V(p) / Rip = - V(m) / Rim.
    let (e, cable, load, rip, rim) = (4080.0, 4.32e-4, 7420.0, 5.7e7, 3.96e5);
    let c = vec![
        dc_source("E", "s", "m", e),
        resistor("Rp", "s", "p", cable),
        resistor("Rl", "p", "m", load),
        resistor("Ip", "p", "gnd", rip),
        resistor("Im", "m", "gnd", rim),
        capacitor("Cm", "m", 4.3e-7),
        dc_source("E2", "t", "w", 3310.0),
        resistor("R2", "t", "u", 1e-4),
        resistor("Rl2", "u", "w", 200.0),
        resistor("Iw", "w", "gnd", 7.82e5),
    ];
    let m = model("0.24", 1e-5, 1e-4, c, vec![node("p"), node("m")]);
    // The load and the insulations in parallel take their current through the cable.
    let outside = 1.0 / (1.0 / load + 1.0 / (rip + rim));
    let between = e * outside / (outside + cable);
    let exact = -between * rim / (rip + rim);
    in_every_order(&m, |what, r| {
        let x = r.first("V(m)");
        assert!((x - exact).abs() < 1e-6, "{what}: {x} {exact}");
    });
}

#[test]
fn a_dependent_source_in_an_island_reads_another_grid() {
    // Nothing but capacitors joins u and w to gnd. A vccs between them reads
    // the grounded grid: 1500 V x 1 mS through 100 ohm, 150 V, and equal
    // capacitors share it, +75 V and -75 V.
    let c = vec![
        dc_source("E", "p", "gnd", 1500.0),
        resistor("Rl", "p", "gnd", 100.0),
        json!({"type": "vccs", "name": "G", "control": ["p", "gnd"], "output": ["w", "u"],
            "transconductance_s": 1e-3}),
        resistor("Ru", "u", "w", 100.0),
        capacitor("Cu", "u", 1e-7),
        capacitor("Cw", "w", 1e-7),
    ];
    let m = model("0.24", 1e-5, 1e-4, c, vec![node("u"), node("w")]);
    in_every_order(&m, |what, r| {
        for (name, exact) in [("V(u)", 75.0), ("V(w)", -75.0)] {
            let x = r.first(name);
            assert!(
                (x - exact).abs() < 1e-9 && r.drift(name) < 1e-9,
                "{what} {name}: {x}"
            );
        }
    });
}

#[test]
fn an_ac_circuit_beside_a_weakly_held_grid_does_not_stop_the_start() {
    // The nodes of the ac circuit have no dc equation. The sums of the grid
    // beside it must leave their rows as they are: V(p) = 1500 V x 100 /
    // (100 + 1e-3) / 3 with insulations of 10 and 20 Gohm, and at t = 0 the
    // divider of the sine of phase 90 deg is at 10 V / 2.
    let mut m = ungrounded(1e-3, [Some(1e10), Some(2e10)], false);
    m["components"].as_array_mut().unwrap().extend([
        json!({"type": "voltage_source", "name": "U", "nodes": ["a", "gnd"], "waveform":
            {"type": "sine", "amplitude": 10.0, "frequency_hz": 50.0, "phase_deg": 90.0}}),
        resistor("Ra", "a", "b", 5.0),
        resistor("Rb", "b", "gnd", 5.0),
    ]);
    m["outputs"].as_array_mut().unwrap().push(node("b"));
    in_every_order(&m, |what, r| {
        let exact = 1500.0 * 100.0 / (100.0 + 1e-3) / 3.0;
        let (p, b) = (r.first("V(p)"), r.first("V(b)"));
        assert!((p - exact).abs() < 1e-5, "{what}: {p} {exact}");
        assert!((b - 5.0).abs() < 1e-12, "{what}: {b}");
    });
}

/// A current of 5.05 A into p out of n, a load that takes it at 15 V (0.1 A at
/// 10 V, 10 A at 20 V), a very large insulation from p to `held`, and an arrester
/// from n to gnd: no current up to 20 V, then `steep` A in 5 V. The first
/// solution has some 500 V across the load and puts the arrester into its
/// conducting segment.
fn beside_a_dead_band(insulation: f64, steep: f64, held: &str) -> Value {
    let table = |name: &str, a: &str, b: &str, v: Value, i: Value| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": v, "current_a": i}})
    };
    let c = vec![
        json!({"type": "current_source", "name": "J", "nodes": ["n", "p"],
            "waveform": {"type": "dc", "value": 5.05}}),
        table("load", "p", "n", json!([10.0, 20.0]), json!([0.1, 10.0])),
        resistor("insulation", "p", held, insulation),
        table(
            "arrester",
            "n",
            "gnd",
            json!([20.0, 25.0]),
            json!([0.0, steep]),
        ),
        capacitor("Cp", "p", 1e-8),
        capacitor("Cn", "n", 1e-8),
        dc_source("Eq", "q", "gnd", 50.0),
    ];
    model("0.24", 1e-5, 1e-4, c, vec![node("p"), node("n")])
}

#[test]
fn an_arrester_leaves_the_end_of_its_dead_band_whatever_the_insulation() {
    // The arrester carries nothing below 20 V, so neither does the insulation:
    // V(p) = 0 and V(n) = -15 V. With its steeper segment the arrester is at
    // -20 V within 1e-12 of its table (#446).
    for insulation in [1e6, 1e9, 1e12, 1e15, 1e18] {
        for steep in [1.0, 1e3, 1e6] {
            let m = beside_a_dead_band(insulation, steep, "gnd");
            // The arrester written from gnd to n is at its other breakpoint.
            let mut mirrored = m.clone();
            mirrored["components"][3]["nodes"] = json!(["gnd", "n"]);
            for m in [m, mirrored] {
                in_every_order(&m, |what, r| {
                    for (name, exact) in [("V(p)", 0.0), ("V(n)", -15.0)] {
                        let x = r.first(name);
                        assert!(
                            (x - exact).abs() < 1e-9 && r.drift(name) < 1e-9,
                            "{what} {insulation:e} {steep:e} {name}: {x}"
                        );
                    }
                });
            }
        }
    }
}

#[test]
fn an_arrester_leaves_its_dead_band_where_only_capacitors_hold_the_circuit() {
    // Without the insulation the charge of the capacitors to gnd is 0: 3 V(p) + V(n) = 0 and
    // V(p) - V(n) = 15 V, in every order of the components.
    for steep in [1.0, 1e3, 1e6] {
        let mut m = beside_a_dead_band(1e12, steep, "gnd");
        let c = m["components"].as_array_mut().unwrap();
        c.retain(|c| c["name"] != "insulation" && c["name"] != "Eq");
        c[3]["capacitance_f"] = json!(3e-8);
        in_every_order(&m, |what, r| {
            for (name, exact) in [("V(p)", 3.75), ("V(n)", -11.25)] {
                let x = r.first(name);
                assert!(
                    (x - exact).abs() < 1e-9 && r.drift(name) < 1e-9,
                    "{what} {steep:e} {name}: {x}"
                );
            }
        });
    }
}

#[test]
fn an_arrester_from_gnd_leaves_its_dead_band_where_only_capacitors_hold_the_circuit() {
    // The circuit of the test before this one with the arrester written from gnd to n: the 1 A of
    // the look at the sign flows out of the nodes that only capacitors hold, not into them.
    let mut m = beside_a_dead_band(1e12, 1e3, "gnd");
    let c = m["components"].as_array_mut().unwrap();
    c.retain(|c| c["name"] != "insulation" && c["name"] != "Eq");
    c[2]["nodes"] = json!(["gnd", "n"]);
    c[3]["capacitance_f"] = json!(3e-8);
    in_every_order(&m, |what, r| {
        for (name, exact) in [("V(p)", 3.75), ("V(n)", -11.25)] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-9, "{what} {name}: {x}");
        }
    });
}

#[test]
fn an_arrester_goes_through_its_dead_band_to_the_other_end() {
    // The insulation goes to 50 V: without the arrester V(n) = 35 V. So it
    // conducts at the other end, V(n) = 20 V and V(p) = 35 V.
    in_every_order(&beside_a_dead_band(1e12, 1e3, "q"), |what, r| {
        for (name, exact) in [("V(p)", 35.0), ("V(n)", 20.0)] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-9, "{what} {name}: {x}");
        }
    });
}

#[test]
fn an_arrester_at_its_breakpoint_stays_there() {
    // 20 V behind 1 ohm on an arrester that begins to conduct at 20 V: rounding
    // decides on which side the solution lies, and both give 20 V.
    let mut m = beside_a_dead_band(1e12, 1e3, "gnd");
    let c = m["components"].as_array_mut().unwrap();
    c.push(dc_source("Ea", "a", "gnd", 20.0));
    c.push(resistor("Ra", "a", "b", 1.0));
    c.push(
        json!({"type": "nonlinear_resistor", "name": "at", "nodes": ["b", "gnd"],
        "characteristic": {"type": "table", "symmetric": true, "voltage_v": [20.0, 25.0],
            "current_a": [0.0, 1e3]}}),
    );
    m["outputs"].as_array_mut().unwrap().push(node("b"));
    in_every_order(&m, |what, r| {
        for (name, exact) in [("V(p)", 0.0), ("V(n)", -15.0), ("V(b)", 20.0)] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-9, "{what} {name}: {x}");
        }
    });
}

/// `count` systems of `beside_a_dead_band` side by side.
fn beside_dead_bands(count: usize) -> Value {
    let one = beside_a_dead_band(1e12, 1e3, "gnd");
    let mut all = one.clone();
    for k in 1..count {
        for c in one["components"].as_array().unwrap() {
            let mut c = c.clone();
            c["name"] = json!(format!("{}{k}", c["name"].as_str().unwrap()));
            for n in c["nodes"].as_array_mut().unwrap() {
                if n != "gnd" {
                    *n = json!(format!("{}{k}", n.as_str().unwrap()));
                }
            }
            all["components"].as_array_mut().unwrap().push(c);
        }
        let outputs = all["outputs"].as_array_mut().unwrap();
        outputs.push(node(&format!("n{k}")));
    }
    all
}

#[test]
fn several_arresters_leave_their_dead_bands_one_after_the_other() {
    let r = run(&beside_dead_bands(3));
    for name in ["V(n)", "V(n1)", "V(n2)"] {
        let x = r.first(name);
        assert!((x + 15.0).abs() < 1e-9, "{name}: {x}");
    }
}

#[test]
fn the_number_of_arresters_tried_in_their_dead_band_has_a_limit() {
    // By hand: the load carries 5.05 A at 10 V + (5.05 - 0.1) A / 0.99 S = 15 V. Within its dead
    // band of 20 V the arrester carries nothing, so neither does the insulation: V(p) = 0 and
    // V(n) = -15 V. That takes one of the 50 tries for each system (ADR 0050). An arrester that is
    // not tried starts in its segment of 200 S, with V(p) = -5 V and the 5 pA of the insulation:
    // V(n) = -20 V, less 2.5e-14 V.
    for (count, tried) in [(40, 40), (50, 50), (60, 50)] {
        let r = run(&beside_dead_bands(count));
        let names = (0..count).map(|k| {
            if k == 0 {
                "V(n)".into()
            } else {
                format!("V(n{k})")
            }
        });
        let start: Vec<f64> = names.map(|n: String| r.first(&n)).collect();
        let at = |v: f64| start.iter().filter(|x| (*x - v).abs() < 1e-9).count();
        assert_eq!((at(-15.0), at(-20.0)), (tried, count - tried), "{count}");
    }
    // The others are named, and only where there are some.
    assert!(run(&beside_dead_bands(50)).codes().is_empty());
    let r = run(&beside_dead_bands(60));
    assert_eq!(r.codes(), ["W227"]);
    let told = &r.stats.warnings[0].message;
    assert!(told.contains("up to 9 more"), "{told}");
    let r = run(&beside_dead_bands(51));
    let told = &r.stats.warnings[0].message;
    assert!(!told.contains("more"), "{told}");
}

#[test]
fn arresters_at_their_breakpoint_do_not_take_the_tries_of_the_others() {
    // 7 arresters 1 nA above their breakpoint, written before 7 that leave theirs: tried again
    // after each of these, they would take 56 of the 50 tries.
    let mut m = beside_dead_bands(7);
    let c = m["components"].as_array_mut().unwrap();
    for k in 0..7 {
        let at = json!([format!("b{k}"), "gnd"]);
        c.insert(
            0,
            dc_source(&format!("Ea{k}"), &format!("a{k}"), "gnd", 20.0 + 1e-9),
        );
        c.insert(
            0,
            resistor(&format!("Ra{k}"), &format!("a{k}"), &format!("b{k}"), 1.0),
        );
        c.insert(
            0,
            json!({"type": "nonlinear_resistor", "name": format!("at{k}"), "nodes": at,
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": [20.0, 25.0],
                "current_a": [0.0, 1e3]}}),
        );
    }
    let r = run(&m);
    assert!(r.codes().is_empty(), "{:?}", r.codes());
    for name in ["V(n)", "V(n1)", "V(n2)", "V(n3)", "V(n4)", "V(n5)", "V(n6)"] {
        let x = r.first(name);
        assert!((x + 15.0).abs() < 1e-9, "{name}: {x}");
    }
}

#[test]
fn a_try_is_refined_from_its_first_solution() {
    // 30 A through the limiter and `across`, 3e11 ohm from `low` to gnd. The arrester `a` ends
    // at 700 V with the 16 nA of the insulation (0.04 S): V(q) = 2000 V. On the way there the
    // rounding of the solutions is above what tells the segments apart.
    let table = |name: &str, a: &str, b: &str, v: Value, i: Value| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": v, "current_a": i}})
    };
    let c = vec![
        resistor("R", "q", "end", 4.879e-6),
        dc_source("E", "q", "p", 1300.0),
        table("a", "gnd", "p", json!([700.0, 800.0]), json!([0.0, 4.0])),
        json!({"type": "current_source", "name": "J", "nodes": ["n", "q"],
            "waveform": {"type": "dc", "value": 30.0}}),
        table(
            "limiter",
            "q",
            "n",
            json!([60.0, 2997.0]),
            json!([8.946, 9.07]),
        ),
        table("b", "n", "gnd", json!([1500.0, 1800.0]), json!([0.0, 37.0])),
        table(
            "across",
            "q",
            "n",
            json!([1797.0, 2093.35]),
            json!([0.0, 3274.0]),
        ),
        dc_source("El", "n", "low", 5000.0),
        resistor("insulation", "low", "gnd", 3e11),
        table("c", "n", "gnd", json!([5000.0, 6000.0]), json!([0.0, 2e6])),
        capacitor("Cp", "p", 1e-8),
        capacitor("Cq", "q", 1e-8),
        capacitor("Cn", "n", 1e-8),
        capacitor("Cl", "low", 1e-8),
    ];
    in_every_order(
        &model("0.24", 1e-5, 1e-4, c, vec![node("p"), node("q")]),
        |what, r| {
            for (name, exact) in [("V(p)", 700.0), ("V(q)", 2000.0)] {
                let x = r.first(name);
                assert!((x - exact).abs() < 1e-5, "{what} {name}: {x}");
            }
        },
    );
}

#[test]
fn nothing_is_tried_beside_a_dependent_source() {
    // Each system more takes the factorizations of its run alone, below the limit of 50 and
    // above it (ADR 0050), and there is nothing for W227 to tell. The arresters stay at the ends of their
    // dead bands, 5 V from the steady state: W229 says so.
    let [a, b, c] = [40, 50, 60].map(|n| {
        let mut m = beside_dead_bands(n);
        let c = m["components"].as_array_mut().unwrap();
        c.push(json!({"type": "vccs", "name": "G", "control": ["n", "gnd"],
            "output": ["gnd", "g"], "transconductance_s": 1e-3}));
        c.push(resistor("Rg", "g", "gnd", 1.0));
        let r = run(&m);
        assert_eq!(r.codes(), ["W229"], "{n}");
        r.stats.factorizations
    });
    assert_eq!(b - a, c - b, "{a} {b} {c}");
}

#[test]
fn an_arrester_at_its_breakpoint_in_the_dead_band_costs_nothing() {
    // The flatter segment is accepted at once: only the steeper one is in doubt.
    let count = |volts: f64| {
        let c = vec![
            dc_source("E", "a", "gnd", volts),
            resistor("R", "a", "b", 1.0),
            json!({"type": "nonlinear_resistor", "name": "at", "nodes": ["b", "gnd"],
                "characteristic": {"type": "table", "symmetric": true, "voltage_v": [20.0, 25.0],
                    "current_a": [0.0, 1e3]}}),
            capacitor("C", "b", 1e-8),
        ];
        let r = run(&model("0.24", 1e-5, 1e-4, c, vec![node("b")]));
        assert_eq!(r.first("V(b)"), volts);
        r.stats.factorizations
    };
    assert_eq!(count(20.0), count(19.0));
}

#[test]
fn an_arrester_that_comes_back_does_not_end_the_search_for_the_others() {
    // `at` conducts 1 nA at 20 V + 5e-12 V, within the allowance: in the dead band it would
    // be at 20 V + 1 nV, so it comes back. The other arrester is still tried, before or after.
    let mut m = beside_a_dead_band(1e12, 1e3, "gnd");
    let c = m["components"].as_array_mut().unwrap();
    c.push(dc_source("Ea", "a", "gnd", 20.0 + 1e-9));
    c.push(resistor("Ra", "a", "b", 1.0));
    c.push(
        json!({"type": "nonlinear_resistor", "name": "at", "nodes": ["b", "gnd"],
        "characteristic": {"type": "table", "symmetric": true, "voltage_v": [20.0, 25.0],
            "current_a": [0.0, 1e3]}}),
    );
    m["outputs"].as_array_mut().unwrap().push(current("at"));
    in_every_order(&m, |what, r| {
        let (n, i) = (r.first("V(n)"), r.first("I(at)"));
        assert!((n + 15.0).abs() < 1e-9, "{what}: {n}");
        // Nothing in the dead band. The rounding of 20 V times 200 S is 7e-13 A.
        assert!(
            (i - 1e-9 / (1.0 + 1.0 / 200.0)).abs() < 1e-11,
            "{what}: {i}"
        );
    });
}

#[test]
fn the_breakpoint_of_an_arrester_is_judged_by_a_refined_solution() {
    // The load takes 97.93 A at 22040 + 39.17 (2200 / 332.94) V and the insulation nothing. The
    // rounding of the first solution (7 uohm beside 3e14 ohm) is above the allowance: the
    // arrester seems to be within its steep segment, away from its end.
    let table = |name: &str, to: &str, v: Value, i: Value| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": ["q", to],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": v, "current_a": i}})
    };
    let c = vec![
        resistor("R", "p", "q", 7e-6),
        json!({"type": "current_source", "name": "J", "nodes": ["n", "p"],
            "waveform": {"type": "dc", "value": 97.93}}),
        table(
            "load",
            "n",
            json!([17630.0, 20280.0, 22040.0, 24240.0]),
            json!([0.9793, 9.793, 58.76, 391.7]),
        ),
        resistor("insulation", "n", "gnd", 3e14),
        table(
            "arrester",
            "gnd",
            json!([45630.0, 62151.5]),
            json!([0.0, 17440.0]),
        ),
        capacitor("Cp", "p", 1e-8),
        capacitor("Cq", "q", 1e-8),
        capacitor("Cn", "n", 1e-8),
    ];
    let r = run(&model("0.24", 1e-5, 1e-4, c, vec![node("q"), node("n")]));
    let load = 22040.0 + 39.17 * (2200.0 / 332.94);
    let (q, n) = (r.first("V(q)"), r.first("V(n)"));
    assert!((q - n - load).abs() < 1e-6, "{q} {n}");
    assert!(n.abs() < 1e-3, "{n}");
}

#[test]
fn a_dependent_source_that_cancels_an_insulation_keeps_the_start() {
    // 2e-12 S from p to gnd as a source take more than the insulation gives back. In the
    // dead band V(n) = -15 V is a steady state that is not stable; with 0.1 nA more it is
    // none, and the line of the dead band leads to 20 V. -20 V is stable in both.
    for current in [0.0, 1e-10] {
        let mut m = beside_a_dead_band(1e12, 1e3, "gnd");
        let c = m["components"].as_array_mut().unwrap();
        c.push(json!({"type": "vccs", "name": "G", "control": ["p", "gnd"],
            "output": ["gnd", "p"], "transconductance_s": 2e-12}));
        if current > 0.0 {
            c.push(
                json!({"type": "current_source", "name": "Jp", "nodes": ["p", "gnd"],
                "waveform": {"type": "dc", "value": current}}),
            );
        }
        in_every_order(&m, |what, r| {
            let x = r.first("V(n)");
            assert!((x + 20.0).abs() < 1e-9, "{what} {current:e}: {x}");
        });
    }
}

#[test]
fn a_converter_at_a_breakpoint_keeps_its_stable_start() {
    // 212 W from 8227 V behind 78.3 kohm, held by the arrester at the end of its dead band. In
    // the dead band the circuit has a steady state too, at 3562.3 V: there the converter takes
    // more away than the resistor gives back (-P/V^2 + 1/R < 0), and it is not stable.
    let c = vec![
        json!({"type": "three_phase_source", "name": "AC", "bus": "b1",
            "line_voltage_rms_v": 2880.0, "frequency_hz": 50.0}),
        json!({"type": "grid_following_converter", "name": "PV1", "bus": "b1",
            "rated_power_mva": 0.163, "rated_voltage_kv": 2.88, "rated_frequency_hz": 50.0,
            "dc_voltage_kv": 5.76, "modulation_limit": 1.155, "dc_nodes": ["dc", "gnd"],
            "reference": {"type": "power", "active_power_mw": 2.122e-4}}),
        capacitor("C", "dc", 1.035e-4),
        dc_source("E", "s", "gnd", 8227.124440471256),
        resistor("R", "s", "dc", 78310.0),
        json!({"type": "nonlinear_resistor", "name": "arrester", "nodes": ["dc", "gnd"],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": [3567.0, 4458.75],
                "current_a": [0.0, 5734000.0]}}),
    ];
    let r = run(&model("0.24", 1e-5, 1e-4, c, vec![node("dc")]));
    let v = r.first("V(dc)");
    assert!((v - 3567.0).abs() < 1e-6, "{v}");
}

#[test]
fn an_unconnected_part_on_capacitors_does_not_move_a_converter_from_its_stable_start() {
    // The circuit of the test before this one, beside a part that no resistance joins to gnd:
    // the sign of the conductance at the arrester still counts. In the dead band the converter is at
    // V^2 - E V + P R = 0, V = 3562.3 V, which is not stable.
    let c = vec![
        json!({"type": "three_phase_source", "name": "AC", "bus": "b1",
            "line_voltage_rms_v": 2880.0, "frequency_hz": 50.0}),
        json!({"type": "grid_following_converter", "name": "PV1", "bus": "b1",
            "rated_power_mva": 0.163, "rated_voltage_kv": 2.88, "rated_frequency_hz": 50.0,
            "dc_voltage_kv": 5.76, "modulation_limit": 1.155, "dc_nodes": ["dc", "gnd"],
            "reference": {"type": "power", "active_power_mw": 2.122e-4}}),
        capacitor("C", "dc", 1.035e-4),
        dc_source("E", "s", "gnd", 8227.124440471256),
        resistor("R", "s", "dc", 78310.0),
        json!({"type": "nonlinear_resistor", "name": "arrester", "nodes": ["dc", "gnd"],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": [3567.0, 4458.75],
                "current_a": [0.0, 5734000.0]}}),
        dc_source("Eu", "u", "w", 10.0),
        resistor("Ru", "u", "w", 5.0),
        capacitor("Cu", "u", 1e-8),
        capacitor("Cw", "w", 1e-8),
    ];
    let mut m = model("0.24", 1e-5, 1e-4, c, vec![node("dc"), node("u")]);
    for what in ["as written", "reversed"] {
        let r = run(&m);
        for (name, exact) in [("V(dc)", 3567.0), ("V(u)", 5.0)] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-6, "{what} {name}: {x}");
        }
        m["components"].as_array_mut().unwrap().reverse();
    }
}

#[test]
fn an_arrester_leaves_one_end_of_its_dead_band_and_then_the_other() {
    // A second system, 10 times the voltages and the other way round, holds the insulation of
    // the first: V(p) = V(p2). It starts at the end of its dead band too, V(n2) = 200 V and V(p2) = 50 V. So
    // the first arrester, tried first, goes from -20 V through its dead band to 20 V. When the
    // second has left, V(p2) = 0 and the first has to leave that end as well.
    let mut m = beside_a_dead_band(1e12, 1e3, "p2");
    let c = m["components"].as_array_mut().unwrap();
    c.retain(|c| c["name"] != "Eq");
    let table = |name: &str, a: &str, b: &str, v: Value, i: Value| {
        json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
            "characteristic": {"type": "table", "symmetric": true, "voltage_v": v, "current_a": i}})
    };
    c.extend([
        json!({"type": "current_source", "name": "J2", "nodes": ["p2", "n2"],
            "waveform": {"type": "dc", "value": 5.05}}),
        table(
            "load2",
            "n2",
            "p2",
            json!([100.0, 200.0]),
            json!([0.1, 10.0]),
        ),
        resistor("insulation2", "p2", "gnd", 1e11),
        table(
            "arrester2",
            "n2",
            "gnd",
            json!([200.0, 250.0]),
            json!([0.0, 1e3]),
        ),
        capacitor("Cp2", "p2", 1e-8),
        capacitor("Cn2", "n2", 1e-8),
    ]);
    let outputs = m["outputs"].as_array_mut().unwrap();
    outputs.extend([node("p2"), node("n2")]);
    in_every_order(&m, |what, r| {
        for (name, exact) in [
            ("V(p)", 0.0),
            ("V(n)", -15.0),
            ("V(p2)", 0.0),
            ("V(n2)", 150.0),
        ] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-8, "{what} {name}: {x}");
        }
    });
}

#[test]
fn arresters_leave_their_dead_bands_in_two_parts_on_capacitors() {
    // Two parts without an insulation, so two sets of nodes that only capacitors hold: in each
    // the charge is 0, 3 V(p) + V(n) = 0 with V(p) - V(n) = 15 V.
    let mut m = beside_dead_bands(2);
    let c = m["components"].as_array_mut().unwrap();
    c.retain(|c| {
        let name = c["name"].as_str().unwrap();
        !name.starts_with("insulation") && !name.starts_with("Eq")
    });
    for c in c
        .iter_mut()
        .filter(|c| c["name"] == "Cp" || c["name"] == "Cp1")
    {
        c["capacitance_f"] = json!(3e-8);
    }
    in_every_order(&m, |what, r| {
        for (name, exact) in [("V(p)", 3.75), ("V(n)", -11.25), ("V(n1)", -11.25)] {
            let x = r.first(name);
            assert!((x - exact).abs() < 1e-9, "{what} {name}: {x}");
        }
    });
}

/// `component` with the initial value `value` in `field`.
fn from(mut component: Value, field: &str, value: f64) -> Value {
    component[field] = value.into();
    component
}

fn sine_circuit() -> Vec<Value> {
    vec![
        json!({"type": "voltage_source", "name": "EAC", "nodes": ["s", "gnd"],
            "waveform": {"type": "sine", "amplitude": 10.0, "frequency_hz": 50.0}}),
        resistor("RAC1", "s", "t", 1.0),
        resistor("RAC2", "t", "gnd", 1.0),
    ]
}

/// 10 V behind 1 ohm: the steady state is 10 V across a capacitor and, with 1
/// ohm more, 5 A in an inductor; two equal inductors in parallel share 10 A,
/// and the node between two capacitors is at 0 V. A value written there
/// changes none of it (#512), be it that of the steady state.
#[test]
fn initial_values_do_not_add_to_the_dc_solution() {
    let supply = || {
        vec![
            dc_source("E", "a", "gnd", 10.0),
            resistor("R", "a", "b", 1.0),
        ]
    };
    let volts =
        |n: &str, node: &str, v: f64| from(capacitor(n, node, 1e-3), "initial_voltage_v", v);
    let amps =
        |n: &str, a: &str, b: &str, i: f64| from(inductor(n, a, b, 1e-3), "initial_current_a", i);
    let mut between = volts("CU", "b", 3.0);
    between["nodes"] = json!(["b", "m"]);
    for (what, components, output, steady) in [
        ("capacitor", vec![volts("C", "b", 3.0)], node("b"), 10.0),
        (
            "steady capacitor",
            vec![volts("C", "b", 10.0)],
            node("b"),
            10.0,
        ),
        (
            "inductor",
            vec![amps("L", "b", "c", 3.0), resistor("RL", "c", "gnd", 1.0)],
            current("L"),
            5.0,
        ),
        (
            "ring of inductors",
            vec![amps("L", "b", "gnd", 3.0), amps("LP", "b", "gnd", -3.0)],
            current("L"),
            5.0,
        ),
        (
            "capacitors in series",
            vec![between, volts("CM", "m", -3.0)],
            node("m"),
            0.0,
        ),
    ] {
        for beside_a_sine in [false, true] {
            for method in ["2s-dirk", "trapezoidal"] {
                let mut all = supply();
                all.extend(components.clone());
                if beside_a_sine {
                    all.extend(sine_circuit());
                }
                let mut m = model("0.24", 1e-5, 1e-3, all, vec![output.clone()]);
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                let largest = (r.rows.iter()).fold(0.0_f64, |a, x| a.max((x[0] - steady).abs()));
                assert!(
                    largest < 1e-6,
                    "{what}, {method}, {beside_a_sine}: {largest}"
                );
                assert_eq!(codes(&m), ["W242"], "{what}, {beside_a_sine}");
                assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
            }
        }
    }
}

/// A capacitor of 1 mF across 1 ohm, joined to no source, that starts from 3 V.
#[test]
fn w242_tells_of_the_initial_values_that_are_not_used() {
    let apart = |initialization: &str| {
        let mut c = from(capacitor("C", "f", 1e-3), "initial_voltage_v", 3.0);
        c["initialization"] = initialization.into();
        let mut r = resistor("RF", "f", "gnd", 1.0);
        if initialization == "exclude" {
            r["initialization"] = initialization.into();
        }
        vec![c, r]
    };
    let dc = vec![
        dc_source("E", "a", "gnd", 10.0),
        resistor("R", "a", "gnd", 1.0),
    ];
    for (what, source, initialization, start) in [
        ("dc", &dc, "include", 3.0),
        ("dc", &dc, "exclude", 3.0),
        ("dc", &dc, "zero_state", 0.0),
        ("sine", &sine_circuit(), "include", 0.0),
        ("sine", &sine_circuit(), "exclude", 3.0),
        ("sine", &sine_circuit(), "zero_state", 0.0),
    ] {
        let mut all = source.clone();
        all.extend(apart(initialization));
        let m = model("0.24", 1e-5, 1e-4, all, vec![node("f")]);
        let r = run(&m);
        // The row of t = 0 lies 1e-11 s after the start.
        assert!(
            (r.first("V(f)") - start).abs() < 1e-6,
            "{what}, {initialization}"
        );
        let reported = codes(&m).contains(&"W242");
        assert_eq!(reported, start == 0.0, "{what}, {initialization}");
    }

    // With a sine alone the phasor solution sets the current and the flux.
    let written = |i: f64, flux: f64| {
        let mut all = sine_circuit();
        all.push(from(inductor("L", "t", "gnd", 0.1), "initial_current_a", i));
        all.push(
            json!({"type": "nonlinear_inductor", "name": "LS", "nodes": ["t", "gnd"],
            "current_a": [0.1, 10.0], "flux_linkage_wb": [0.1, 0.13],
            "initial_flux_linkage_wb": flux}),
        );
        model("0.24", 1e-5, 1e-3, all, vec![current("L"), current("LS")])
    };
    let (with, without) = (written(3.0, 0.05), written(0.0, 0.0));
    assert_eq!(run(&with).rows, run(&without).rows);
    assert!(codes(&without).is_empty());
    let found = diagnostics(&with);
    assert_eq!(found.len(), 1);
    assert!(found[0].message.ends_with(
        "initial values: initial_current_a of \"L\", initial_flux_linkage_wb of \"LS\""
    ));
    assert!(found[0].hint.contains("\"exclude\"") && found[0].hint.contains("\"none\""));

    // One warning for all, with six names; none before the dc part (format 0.16).
    let many = |version: &str, count: usize| {
        let mut all = sine_circuit();
        all.extend((0..count).map(|k| {
            from(
                capacitor(&format!("C{k}"), "t", 1e-6),
                "initial_voltage_v",
                1.0,
            )
        }));
        model(version, 1e-5, 1e-4, all, vec![node("t")])
    };
    for (count, end) in [
        (6, "of \"C4\", initial_voltage_v of \"C5\""),
        (8, "of \"C5\", 2 more"),
    ] {
        let found = diagnostics(&many("0.16", count));
        assert_eq!(found.len(), 1);
        assert!(found[0].message.ends_with(end), "{}", found[0].message);
    }
    assert!(codes(&many("0.15", 8)).is_empty());
}
