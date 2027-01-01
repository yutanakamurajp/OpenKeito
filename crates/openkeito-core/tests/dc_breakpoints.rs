//! Elements at their breakpoints in the dc solution of the start: the way of the solution
//! past them (ADR 0060). The expected values are by hand.

mod common;

use common::{run_model, try_run, Run};
use serde_json::{json, Value};

fn dc_source(name: &str, a: &str, b: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": volts}})
}

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn capacitor(name: &str, node: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [node, "gnd"], "capacitance_f": farads})
}

fn table(name: &str, a: &str, b: &str, volts: &[f64], amperes: &[f64]) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
        "characteristic": {"type": "table", "symmetric": true,
            "voltage_v": volts, "current_a": amperes}})
}

/// A converter that takes `p_mw` from the dc nodes `a` and `b` into its ac bus, with the
/// dc power that it draws: the losses of its resistance of 0.005 per unit come on top.
fn converter(a: &str, b: &str, p_mw: f64, mva: f64, kv: f64, dc_kv: f64) -> ([Value; 2], f64) {
    let ac = json!({"type": "three_phase_source", "name": "AC", "bus": "ac",
        "line_voltage_rms_v": kv * 1e3, "frequency_hz": 50.0});
    let dc = json!({"type": "grid_following_converter", "name": "PV", "bus": "ac",
        "rated_power_mva": mva, "rated_voltage_kv": kv, "rated_frequency_hz": 50.0,
        "dc_voltage_kv": dc_kv, "modulation_limit": 1.155, "dc_nodes": [a, b],
        "reference": {"type": "power", "active_power_mw": p_mw}});
    ([ac, dc], p_mw * 1e6 * (1.0 + 0.005 * p_mw / mva))
}

/// `components` in a run of a few steps from the steady state, with all node voltages.
fn model(components: Vec<Value>) -> Value {
    let mut nodes: Vec<Value> = Vec::new();
    for c in &components {
        for n in c["nodes"].as_array().into_iter().flatten() {
            if n != "gnd" && !nodes.contains(n) {
                nodes.push(n.clone());
            }
        }
    }
    let outputs: Vec<Value> = (nodes.iter())
        .map(|n| json!({"type": "node_voltage", "node": n}))
        .collect();
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-6, "end_time_s": 3e-6, "initialization": "steady_state"},
        "components": components, "outputs": outputs})
}

/// `components` in both orders, with both solvers and with and without a circuit of
/// 1e12 V that does not touch them.
fn in_every_form(components: &[Value], mut look: impl FnMut(&str, &Value)) {
    for reversed in [false, true] {
        for solver in ["dense", "sparse"] {
            for far in [false, true] {
                let mut c = components.to_vec();
                if far {
                    c.insert(0, dc_source("Efar", "far", "gnd", 1e12));
                    c.insert(1, resistor("Rfar", "far", "gnd", 1e6));
                }
                if reversed {
                    c.reverse();
                }
                let mut m = model(c);
                m["simulation"]["linear_solver"] = solver.into();
                look(&format!("reversed {reversed}, {solver}, far {far}"), &m);
            }
        }
    }
}

fn first(r: &Run, node: &str) -> f64 {
    r.rows[0][r.col(&format!("V({node})"))]
}

fn codes(r: &Run) -> Vec<&str> {
    r.stats.warnings.iter().map(|w| w.code).collect()
}

/// The start of `components` in every form, without a warning.
fn starts(components: &[Value], exact: &[(&str, f64)], within: f64) {
    in_every_form(components, |what, m| {
        let r = run_model(m);
        assert!(codes(&r).is_empty(), "{what}: {:?}", codes(&r));
        for &(node, v) in exact {
            let x = first(&r, node);
            assert!((x - v).abs() < within, "{what} V({node}): {x}, not {v}");
        }
    });
}

#[test]
fn a_circuit_that_does_not_touch_moves_no_breakpoint() {
    // #453. Only `Cp` holds p and n: without a current V(p) = 0 and V(n) = -400 V. That is
    // above the 200 V of A1, which carries the charge away until V(n) = -200 V. A2 then has
    // 200 V with V(x) = 0 on `Cx` and carries nothing. The grid behind the diode is dead: no
    // current can flow in it.
    let c = [
        dc_source("E1", "p", "n", 400.0),
        capacitor("Cp", "p", 1e-8),
        table("A1", "gnd", "n", &[200.0, 245.0], &[0.0, 10.0]),
        table("A2", "x", "n", &[200.0, 220.0], &[0.0, 6e5]),
        capacitor("Cx", "x", 1e-8),
        resistor("R1", "k", "o", 2e-5),
        resistor("R2", "m", "q", 2e-4),
        dc_source("E2", "a", "m", 2000.0),
        json!({"type": "diode", "name": "D", "nodes": ["a", "k"],
            "on_resistance_ohm": 2e-4, "off_resistance_ohm": 1e6}),
        capacitor("Cq", "q", 1e-8),
    ];
    starts(&c, &[("p", 200.0), ("n", -200.0), ("x", 0.0)], 1e-6);
}

/// The charge of `C` holds a at 0 and b at -800 V, above the 690 V at which `to_gnd` begins to
/// conduct: b goes to -690 V. The solutions on its two sides are more than 1e-9 of the
/// voltage apart, and the run stopped with E206.
fn back_and_forth() -> Vec<Value> {
    back_and_forth_with(5e4)
}

/// The same with `amperes` in `across` at 880 V. It decides how far the two solutions are apart.
fn back_and_forth_with(amperes: f64) -> Vec<Value> {
    vec![
        dc_source("E", "a", "b", 800.0),
        table("across", "a", "b", &[742.0, 880.0], &[0.0, amperes]),
        capacitor("C", "a", 3e-6),
        table(
            "to_gnd",
            "b",
            "gnd",
            &[690.0, 1400.0, 2000.0],
            &[0.0, 0.01391, 1e4],
        ),
    ]
}

#[test]
fn an_arrester_that_goes_back_and_forth_over_its_breakpoint_starts() {
    starts(&back_and_forth(), &[("a", 110.0), ("b", -690.0)], 1e-5);
}

#[test]
fn no_start_is_farther_off_than_a_wide_point() {
    // With a steeper `across` the two solutions are farther apart than a wide point, 1e-8 of
    // the 800 V. The run stops then (ADR 0060). With points of 1e-7 it starts, off by more.
    in_every_form(&back_and_forth_with(1e6), |what, m| match try_run(m) {
        Ok(r) => {
            for (node, v) in [("a", 110.0), ("b", -690.0)] {
                let x = first(&r, node);
                assert!((x - v).abs() <= 8e-6, "{what} V({node}): {x}, not {v}");
            }
        }
        Err(e) => assert_eq!(e.to_diagnostic().code, "E206", "{what}"),
    });
}

#[test]
fn nothing_is_looked_for_again_beside_a_dependent_source() {
    // The circuit that only wide points start, with a source that measures it: whether a
    // start lasts cannot be told there (ADR 0060, 4.), so the run stops as with narrow points.
    let mut c = back_and_forth();
    c.push(json!({"type": "vccs", "name": "G", "control": ["b", "gnd"],
        "output": ["gnd", "g"], "transconductance_s": 1e-3}));
    c.push(resistor("Rg", "g", "gnd", 1.0));
    in_every_form(&c, |what, m| {
        let error = try_run(m).err().expect(what).to_diagnostic();
        assert_eq!(error.code, "E206", "{what}: {}", error.message);
    });
}

#[test]
fn the_wide_points_begin_again_with_the_whole_power_of_the_converters() {
    // Beside a converter that does not touch it: the search that raises its power from 0 finds
    // no start for the arrester and ends on the way.
    let (e, r) = (4000.0, 100.0);
    let (pair, power) = converter("d", "gnd", 0.013, 0.03, 2.0, 4.0);
    let mut c = back_and_forth();
    c.extend([dc_source("Ed", "s", "gnd", e), resistor("Rd", "s", "d", r)]);
    c.push(capacitor("Cd", "d", 1e-4));
    c.extend(pair);
    let d = (e + (e * e - 4.0 * power * r).sqrt()) / 2.0;
    starts(&c, &[("a", 110.0), ("b", -690.0), ("d", d)], 1e-5);
}

#[test]
fn a_start_that_a_narrow_point_finds_is_not_looked_for_with_a_wide_one() {
    // The converter draws P at V(a) - V(b) = 2700 V beside E behind R, and the rest of the
    // current of R goes through `b` and `a` from pole to pole. With points of 1e-8 of the
    // largest voltage, that of `top`, both arresters stay at the ends of their dead bands and
    // the converter leaves the start.
    let (pair, power) = converter("a", "b", 0.013, 0.03, 2.0, 4.0);
    let mut c = vec![
        dc_source("E", "s", "b", 9000.0),
        resistor("R", "s", "a", 1000.0),
        table("at_b", "gnd", "b", &[2000.0, 3000.0], &[0.0, 2e7]),
        table("at_a", "a", "gnd", &[700.0, 900.0], &[0.0, 3e6]),
        dc_source("E1", "m", "a", 7000.0),
        dc_source("E2", "top", "m", 1e4),
        resistor("insulation", "top", "gnd", 9e12),
        capacitor("C", "b", 5e-7),
    ];
    c.extend(pair);
    // The 1e-4 V beyond the breakpoints do not change this current.
    let i = (9000.0 - 2700.0) / 1000.0 - power / 2700.0;
    let (a, b) = (700.0 + i * 200.0 / 3e6, -2000.0 - i * 1000.0 / 2e7);
    in_every_form(&c, |what, m| {
        let r = run_model(m);
        for (node, v) in [("a", a), ("b", b)] {
            let x = first(&r, node);
            assert!((x - v).abs() < 1e-7, "{what} V({node}): {x}, not {v}");
        }
    });
}

#[test]
fn a_wide_point_makes_no_start_where_there_is_no_steady_state() {
    // Behind E and R the converter finds its power P only between the two roots of
    // V (E - V) / R = P. The arresters hold V at 2937.91 V at most, which is below the lower
    // root: more is drawn than comes, and V falls.
    let (e, r) = (7410.0, 8039.0);
    let (pair, power) = converter("a", "b", 0.0016303, 0.00326, 2.13, 4.0);
    let lower = (e - (e * e - 4.0 * power * r).sqrt()) / 2.0;
    assert!(lower > 2937.95 && lower < 2938.05, "{lower}");
    let mut c = vec![
        dc_source("E", "s", "b", e),
        resistor("R", "s", "a", r),
        table("at_b", "gnd", "b", &[1500.0, 3000.0], &[0.0, 800.0]),
        table("at_a", "a", "gnd", &[1437.91, 2000.0], &[0.0, 3e4]),
        capacitor("C", "b", 1e-6),
    ];
    c.extend(pair);
    in_every_form(&c, |what, m| {
        let error = try_run(m).err().expect(what).to_diagnostic();
        assert_eq!(error.code, "E206", "{what}: {}", error.message);
    });
}

/// The voltage v at which E behind R meets the arrester that begins to conduct at `end`
/// with the conductance g: (E - v) / R = g (v - end).
fn arrester_behind(e: f64, r: f64, end: f64, g: f64) -> f64 {
    (e / r + g * end) / (1.0 / r + g)
}

#[test]
fn a_current_that_the_intercept_of_a_steep_segment_hides_tells_the_side() {
    // #448. One loop of 40270 V and 80 Mohm drives 0.5 mA through `steep`, and the source of
    // 440.1 V takes away its voltage. The two insulations carry no current together, V(n1) / 8e13
    // + V(p0) / 5e15 = 0. So `to_gnd` is far within its dead band of 440.1 V, where it was held at.
    let i = 40270.0 / (8e7 + 2.0 + 3e-5 + 88.0 / 244400.0);
    let v = 440.1 + i * 88.0 / 244400.0;
    let n1 = -v / (1.0 + 5e15 / 8e13);
    let c = [
        resistor("Rn", "n1", "gnd", 8e13),
        table(
            "steep",
            "p0",
            "n1",
            &[440.1, 528.1, 660.1],
            &[0.0, 244400.0, 4888000.0],
        ),
        resistor("R0", "x0", "p0", 3e-5),
        dc_source("E1", "x1", "n1", 440.1),
        table(
            "to_gnd",
            "n1",
            "gnd",
            &[440.1, 528.1, 660.1],
            &[0.0, 0.04518, 0.9036],
        ),
        dc_source("E0", "x0", "n0", 40270.0),
        resistor("Rlow", "n0", "p1", 8e7),
        resistor("R1", "x1", "p1", 2.0),
        resistor("Rp", "p0", "gnd", 5e15),
        capacitor("Cp1", "p1", 1e-9),
    ];
    let exact = [("n1", n1), ("p0", n1 + v), ("n0", n1 + v - 40270.0)];
    starts(&c, &exact, 1e-6);
}

#[test]
fn an_insulation_moves_the_poles_beside_a_very_steep_arrester() {
    // `between` holds the poles apart, and the insulations leave V(p) / 2e14 + V(n) / 2e13 = 0.
    let v = arrester_behind(1000.0, 0.002, 550.0, 2e6 / 120.0);
    let c = insulated_poles();
    starts(&c, &[("p", v / 1.1), ("n", v / 1.1 - v)], 1e-6);
}

fn insulated_poles() -> Vec<Value> {
    vec![
        table(
            "to_gnd",
            "p",
            "gnd",
            &[554.0, 665.4, 800.0],
            &[0.0, 0.004046, 0.08],
        ),
        resistor("Rp", "gnd", "p", 2e14),
        resistor("R", "x", "p", 0.002),
        resistor("Rn", "n", "gnd", 2e13),
        dc_source("E", "x", "n", 1000.0),
        table(
            "between",
            "p",
            "n",
            &[550.0, 670.0, 800.0],
            &[0.0, 2e6, 4e7],
        ),
        capacitor("C", "p", 7e-8),
    ]
}

#[test]
fn an_arrester_that_came_back_is_tried_again_among_other_segments() {
    // #452. 1500 V over two arresters of 750 V: V(p) = 750 V, V(n) = -750 V. The charge of
    // `Cm` holds V(m) = 0 and V(t) = 750 V. So `across` has 0 V. Written in this order, it
    // stayed at the end of its dead band of 500 V, and right in the reverse one.
    let c = [
        dc_source("E1", "p", "n", 1500.0),
        dc_source("E2", "t", "m", 750.0),
        table("at_p", "gnd", "p", &[750.0, 1072.06], &[0.0, 18010000.0]),
        table("at_m", "m", "gnd", &[400.0, 700.0], &[0.0, 100.0]),
        resistor("R", "q", "p", 2.3492e-6),
        capacitor("Cm", "m", 9e-6),
        table(
            "at_n",
            "n",
            "gnd",
            &[750.0, 900.0, 1000.0],
            &[0.0, 0.01, 10.0],
        ),
        table("across", "q", "t", &[500.0, 930.0], &[0.0, 1.4e6]),
        capacitor("Cn", "n", 5e-6),
    ];
    starts(
        &c,
        &[("p", 750.0), ("n", -750.0), ("m", 0.0), ("t", 750.0)],
        1e-5,
    );
}

#[test]
fn the_issue_452_starts_in_both_orders() {
    // `at_p` and `at_n` hold 50 V and -50 V. Without a current in `across` those of the
    // insulations are equal: V(p1) / 150 = (550 - V(p1)) / 440.
    let p1 = 550.0 * 150.0 / 590.0;
    let c = [
        json!({"type": "diode", "name": "D", "nodes": ["f", "p2"],
            "on_resistance_ohm": 0.0001526, "off_resistance_ohm": 15120000.0}),
        table("across", "p1", "n2", &[200.0, 270.0], &[0.0, 0.11]),
        dc_source("E2", "s", "n2", 100.0),
        resistor("Rs", "s", "f", 0.01),
        resistor("Ri2", "n1", "p2", 4.4e14),
        table("at_p", "p2", "gnd", &[50.0, 60.0], &[0.0, 0.4]),
        resistor("Ri1", "p1", "gnd", 1.5e14),
        table("at_n", "n2", "gnd", &[50.0, 60.0], &[0.0, 0.413]),
        capacitor("C1", "n1", 1e-8),
        dc_source("E1", "p1", "n1", 500.0),
    ];
    let exact = [("p1", p1), ("n1", p1 - 500.0), ("p2", 50.0), ("n2", -50.0)];
    starts(&c, &exact, 1e-6);
}

#[test]
fn an_arrester_within_the_rounding_of_its_end_is_tried_too() {
    // The charge of `Cb` would hold V(b) = 4000 V: `at_b` keeps it at 800 V. That of `Ca` holds
    // V(a) = 0 and so V(low) = -30 V. `between` has 830 V, within its dead band of 1000 V.
    let (pair, _) = converter("dc", "a", 8.9e-6, 2e-5, 0.014, 0.03);
    let mut c = vec![
        table(
            "at_dc",
            "gnd",
            "dc",
            &[50.0, 60.0, 80.0],
            &[0.0, 0.5, 500.0],
        ),
        capacitor("Cb", "end", 7e-6),
        dc_source("E1", "b", "m", 2000.0),
        resistor("R", "s", "dc", 0.2),
        table("across", "a", "low", &[27.0, 50.0], &[0.0, 4e7]),
        json!({"type": "nonlinear_resistor", "name": "between", "nodes": ["low", "b"],
            "characteristic": {"type": "table",
                "voltage_v": [-2000.0, -1000.0, 0.0, 1000.0, 2000.0],
                "current_a": [-700000.0, 0.0, 0.0, 0.0, 900.0]}}),
        dc_source("E", "s", "a", 27.0),
        table(
            "at_b",
            "gnd",
            "b",
            &[800.0, 2000.0, 2300.0],
            &[0.0, 3e-6, 3.0],
        ),
        dc_source("E2", "m", "end", 2000.0),
        capacitor("Ca", "a", 3e-9),
        dc_source("E3", "a", "low", 30.0),
    ];
    c.extend(pair);
    starts(&c, &[("a", 0.0), ("low", -30.0), ("b", 800.0)], 1e-6);
}

#[test]
fn arresters_at_their_breakpoints_leave_the_tries_to_those_that_are_not() {
    // 60 arresters that hold a charge at their breakpoints, written first: only rounding tells
    // their side, and the start makes 50 tries. The poles of `insulated_poles` get the first, and
    // W227 tells of those left over.
    let mut c = Vec::new();
    for k in 0..60 {
        let (p, n) = (format!("p{k}"), format!("n{k}"));
        c.push(dc_source(&format!("E{k}"), &p, &n, 700.0));
        c.push(table(
            &format!("A{k}"),
            &n,
            "gnd",
            &[400.0, 510.0],
            &[0.0, 3e6],
        ));
        c.push(capacitor(&format!("C{k}"), &p, 3e-8));
    }
    c.extend(insulated_poles());
    let v = arrester_behind(1000.0, 0.002, 550.0, 2e6 / 120.0);
    in_every_form(&c, |what, m| {
        let r = run_model(m);
        assert_eq!(codes(&r), ["W227"], "{what}");
        let x = first(&r, "p");
        assert!((x - v / 1.1).abs() < 1e-6, "{what}: {x}");
    });
}

#[test]
fn one_arrester_alone_on_the_wrong_side_is_named() {
    // At the 1500 V where `only` begins to conduct, E gives 2.5 A through R and the converter
    // draws 1 mA more. Below, it draws still more: V falls, and there is no steady state. In
    // the steep segment the 1 mA is 1e-10 V, which rounding hides. In the dead band the
    // converter, a negative conductance larger than 1/R, brings the solution back.
    let (e, r, end, mva) = (4000.0, 1000.0, 1500.0, 0.01_f64);
    let watts = end * ((e - end) / r + 1e-3);
    // The losses are 0.005 p^2 / mva.
    let k = 0.005 / mva;
    let p_mw = ((1.0 + 4.0 * k * watts * 1e-6).sqrt() - 1.0) / (2.0 * k);
    let (pair, power) = converter("a", "gnd", p_mw, mva, 2.0, 4.0);
    assert!((power - watts).abs() < 1e-9 && power / (end * end) > 1.0 / r);
    let mut c = vec![
        dc_source("E", "s", "gnd", e),
        resistor("R", "s", "a", r),
        table("only", "a", "gnd", &[end, 1600.0], &[0.0, 1e9]),
        capacitor("C", "a", 1e-6),
    ];
    c.extend(pair);
    in_every_form(&c, |what, m| {
        let r = run_model(m);
        // The run leaves this start, and further warnings say so.
        let mut told = r.stats.warnings.iter().filter(|w| w.code == "W229");
        let message = &told.next().expect(what).message;
        assert!(message.contains("holds only at"), "{what}: {message}");
        assert!(told.next().is_none(), "{what}");
    });
}

#[test]
fn a_start_held_on_the_wrong_side_says_so() {
    // Two arresters with the same end at n, a steep and a flat one: neither leaves its segment
    // alone. The insulations put n at -465.4 V, within the dead band of both.
    let v = arrester_behind(700.0, 0.02, 470.0, 25e6 / 130.0);
    let right = -v / (1.0 + 2e11 / 2e13);
    let c = [
        table(
            "between",
            "p",
            "n",
            &[470.0, 600.0, 700.0],
            &[0.0, 25e6, 5e8],
        ),
        dc_source("E", "x", "n", 700.0),
        resistor("R", "x", "p", 0.02),
        table(
            "steep",
            "n",
            "gnd",
            &[474.0, 600.0, 700.0],
            &[0.0, 9e6, 2e8],
        ),
        resistor("Rn", "n", "gnd", 2e13),
        resistor("Rp", "p", "gnd", 2e11),
        table(
            "flat",
            "n",
            "gnd",
            &[474.0, 569.0, 700.0],
            &[0.0, 0.1532, 3.0],
        ),
    ];
    in_every_form(&c, |what, m| {
        let r = run_model(m);
        let x = first(&r, "n");
        assert!((x - right).abs() > 1.0, "{what}: right now, {x}");
        assert_eq!(codes(&r), ["W229"], "{what}");
        let w = &r.stats.warnings[0];
        assert!(w.message.contains("1 more"), "{what}: {}", w.message);
    });
    // Its hint: a smaller insulation shows a current that the voltages can tell.
    let mut c = c.to_vec();
    c[4] = resistor("Rn", "n", "gnd", 2e9);
    c[5] = resistor("Rp", "p", "gnd", 2e7);
    starts(&c, &[("n", right)], 1e-3);
}

#[test]
fn an_arrester_that_holds_its_charge_at_its_breakpoint_gets_no_warning() {
    // The charge would put n at -E: the arrester keeps it at the end of its dead band. The
    // rounding of its steep segment is no current that puts it elsewhere.
    for (e, end, next, i) in [
        (700.0, 400.0, 510.0, 3e6),
        (2200.0, 1800.0, 2132.0, 19760.0),
    ] {
        let c = [
            dc_source("E", "p", "n", e),
            resistor("R", "p", "n", 0.03763),
            table("A", "n", "gnd", &[end, next], &[0.0, i]),
            capacitor("C", "p", 3e-8),
        ];
        starts(&c, &[("n", -end), ("p", e - end)], 1e-6);
    } // The same with a current source beside R, which moves nothing but the voltage of R.
    let mut c = vec![
        table("A", "gnd", "n", &[800.0, 1000.0], &[0.0, 4e3]),
        dc_source("E", "p", "n", 1500.0),
        json!({"type": "current_source", "name": "J", "nodes": ["y", "n"],
            "waveform": {"type": "dc", "value": 1.75}}),
        resistor("R", "p", "x", 1.65097),
        capacitor("C", "x", 3e-6),
        resistor("R1", "y", "x", 0.000487),
        resistor("R2", "x", "z", 1e-5),
    ];
    let x = 700.0 - 1.75 * 1.65097;
    starts(&c, &[("n", -800.0), ("p", 700.0), ("x", x)], 1e-6);
    // Beside a converter behind 0.11 ohm, whose dc solution takes more iterations.
    let (pair, power) = converter("a", "b", 0.3, 0.68, 4.03, 8.0);
    c = vec![
        dc_source("E", "s", "b", 8000.0),
        capacitor("Cb", "b", 4.7e-9),
        dc_source("E1", "p", "n", 3000.0),
        resistor("Ra", "s", "a", 0.11),
        table(
            "A",
            "gnd",
            "n",
            &[1299.09, 2598.17, 4000.0],
            &[0.0, 3.6173e-5, 40.0],
        ),
        capacitor("Cp", "p", 7e-7),
        resistor("Rz", "y", "z", 3e-5),
        dc_source("E2", "z", "p", 3000.0),
        json!({"type": "current_source", "name": "J", "nodes": ["z", "p"],
            "waveform": {"type": "dc", "value": 0.4}}),
    ];
    c.extend(pair);
    let a = (8000.0 + (8000.0f64.powi(2) - 4.0 * 0.11 * power).sqrt()) / 2.0;
    let exact = [("n", -1299.09), ("p", 1700.91), ("b", 0.0), ("a", a)];
    starts(&c, &exact, 1e-5);
}

#[test]
fn an_arrester_with_a_flat_middle_segment_that_holds_a_charge_gets_no_warning() {
    // The equation of the node of the arrester is a sum: what it leaves out by rounding goes
    // with it.
    let c = [
        resistor("R", "n", "m", 2e-5),
        table("A", "gnd", "n", &[4e3, 8e3, 1e4], &[0.0, 6e-4, 600.0]),
        dc_source("E", "p", "m", 1e4),
        capacitor("C", "p", 3e-8),
    ];
    starts(&c, &[("n", -4000.0), ("p", 6000.0)], 1e-6);
}

#[test]
fn two_arresters_that_share_a_source_exactly_end_the_tries() {
    // 400 V over two dead bands of 200 V leave one solution, with both at their ends. The
    // tries go from one to the other and back: they end there, and not at the 50th with W227.
    let c = [
        dc_source("E", "a", "b", 20.0),
        capacitor("Cp", "p", 5e-9),
        table("at_p", "p", "gnd", &[200.0, 300.0], &[0.0, 2e6]),
        table("load", "a", "b", &[0.5, 30.0], &[0.876, 0.88]),
        capacitor("Ca", "a", 2e-9),
        dc_source("E1", "p", "n", 400.0),
        table("at_n", "n", "gnd", &[200.0, 300.0], &[0.0, 0.105]),
        table("between", "b", "n", &[200.0, 400.0], &[0.0, 3e6]),
    ];
    let exact = [("p", 200.0), ("n", -200.0), ("a", 0.0), ("b", -20.0)];
    starts(&c, &exact, 1e-6);
}
