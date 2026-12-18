//! The inductors of the dc part of the steady-state initialization (#139): in
//! the dc solution an inductor is an exact short circuit whose current is an
//! unknown. Every circuit here has a closed form, or a solution it was made
//! from, and the order of its components must not matter.

mod common;

use common::{diagnostics, run_model as run, try_run, Run};
use serde_json::{json, Value};

/// The error of a current at t = 0, relative to its value: rounding. (A
/// conductance in place of the short would leave 1e-8.)
const EXACT: f64 = 1e-11;

impl Run {
    fn values(&self, name: &str) -> Vec<f64> {
        let k = self.col(name);
        self.rows.iter().map(|r| r[k]).collect()
    }

    fn first(&self, name: &str) -> f64 {
        self.values(name)[0]
    }

    fn codes(&self) -> Vec<&str> {
        self.stats.warnings.iter().map(|d| d.code).collect()
    }
}

fn model(h: f64, end: f64, components: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state"},
        "components": components})
}

fn dc_source(name: &str, a: &str, b: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": volts}})
}

fn sine_source(name: &str, a: &str, phase_deg: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"],
        "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0, "phase_deg": phase_deg}})
}

fn dc_current(name: &str, a: &str, amperes: f64) -> Value {
    json!({"type": "current_source", "name": name, "nodes": ["gnd", a],
        "waveform": {"type": "dc", "value": amperes}})
}

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn inductor(name: &str, a: &str, b: &str, henries: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries})
}

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

/// Runs the circuit for two periods with both methods and compares the
/// currents at t = 0 with `exact`. Returns the runs.
fn check_start(
    what: &str,
    components: &[Value],
    exact: &[(&str, f64)],
    tolerance: f64,
) -> Vec<Run> {
    METHODS
        .map(|method| {
            let mut m = model(1e-5, 0.04, components.to_vec());
            m["simulation"]["method"] = method.into();
            let r = run(&m);
            for (name, i) in exact {
                let x = r.first(&format!("I({name})"));
                println!(
                    "{what}, {method}: I({name}) = {x}, {:.1e}",
                    (x - i).abs() / i.abs()
                );
                assert!(
                    (x - i).abs() <= tolerance * i.abs(),
                    "{what}, {method}: I({name}) {x} {i}"
                );
            }
            r
        })
        .into()
}

/// The value at t = 0 of 100 sin(w t + phase) V over r + j w l.
fn sine_at_0(r: f64, l: f64, phase_deg: f64) -> f64 {
    let x = 2.0 * std::f64::consts::PI * 50.0 * l;
    100.0 * (phase_deg.to_radians() - x.atan2(r)).sin() / r.hypot(x)
}

/// What a circuit is, its components, and its currents at t = 0.
type Case = (String, Vec<Value>, Vec<(&'static str, f64)>);

#[test]
fn an_inductor_with_both_nodes_at_0_v_dc_starts_at_its_current() {
    let (l, s) = (1e-3, |r| sine_at_0(r, 1e-3, 0.0));
    let mut cases: Vec<Case> = vec![
        (
            "dc source - R - L - gnd".into(),
            vec![
                dc_source("E", "s", "gnd", 100.0),
                resistor("R", "s", "n", 10.0),
                inductor("L", "n", "gnd", l),
            ],
            vec![("L", 10.0)],
        ),
        (
            "dc current source, R and L in parallel".into(),
            vec![
                dc_current("J", "n", 5.0),
                resistor("R", "n", "gnd", 10.0),
                inductor("L", "n", "gnd", l),
            ],
            vec![("L", 5.0)],
        ),
        (
            "sine source - L - R, dc current source".into(),
            vec![
                sine_source("E", "s", 0.0),
                inductor("L", "s", "n", l),
                resistor("R", "n", "gnd", 10.0),
                dc_current("J", "n", 5.0),
            ],
            vec![("L", s(10.0) - 5.0)],
        ),
        (
            "dc source - L - R - gnd".into(),
            vec![
                dc_source("E", "s", "gnd", 100.0),
                inductor("L", "s", "n", l),
                resistor("R", "n", "gnd", 10.0),
            ],
            vec![("L", 10.0)],
        ),
        (
            "two inductors to gnd behind resistors".into(),
            vec![
                dc_source("E", "s", "gnd", 100.0),
                resistor("R1", "s", "n", 10.0),
                inductor("L1", "n", "gnd", l),
                resistor("R2", "s", "k", 4.0),
                inductor("L2", "k", "gnd", 2.0 * l),
            ],
            vec![("L1", 10.0), ("L2", 25.0)],
        ),
        (
            "an inductor between two nodes that an inductor holds at 0 V".into(),
            vec![
                dc_source("E", "s", "gnd", 100.0),
                resistor("R1", "s", "m", 10.0),
                inductor("L1", "m", "n", l),
                resistor("R2", "n", "gnd", 10.0),
                inductor("L2", "n", "gnd", l),
            ],
            vec![("L1", 10.0), ("L2", 10.0)],
        ),
        (
            "an inductor between the midpoints of +5 kV and -5 kV".into(),
            vec![
                dc_source("EP", "p", "gnd", 5e3),
                dc_source("EN", "gnd", "q", 5e3),
                resistor("R1", "p", "m", 10.0),
                inductor("L", "m", "n", l),
                resistor("R2", "n", "q", 10.0),
            ],
            vec![("L", 500.0)],
        ),
    ];
    for rs in [1.0, 1e-3, 1e-6] {
        cases.push((
            format!("sine source - {rs} ohm - L - R, dc current source"),
            vec![
                sine_source("E", "s", 0.0),
                resistor("RS", "s", "m", rs),
                inductor("L", "m", "n", l),
                resistor("R", "n", "gnd", 10.0),
                dc_current("J", "n", 5.0),
            ],
            vec![("L", s(10.0 + rs) - 5.0 * 10.0 / (10.0 + rs))],
        ));
    }
    for r in [1e-3, 1e6] {
        cases.push((
            format!("dc source - {r} ohm - L - gnd"),
            vec![
                dc_source("E", "s", "gnd", 100.0),
                resistor("R", "s", "n", r),
                inductor("L", "n", "gnd", l),
            ],
            vec![("L", 100.0 / r)],
        ));
    }
    // Three phases: sine sources with a dc current of their own in each
    // phase, and dc voltages on a star of inductors.
    let mut phases = Vec::new();
    let mut star = vec![resistor("RG", "star", "gnd", 1e3)];
    let angles = [("a", 0.0, 5.0), ("b", -120.0, -2.0), ("c", 120.0, 1.0)];
    for (p, phase, j) in angles {
        let n = |x: &str| format!("{x}{p}");
        phases.extend([
            sine_source(&n("E"), &n("s"), phase),
            inductor(&n("L"), &n("s"), &n("n"), l),
            resistor(&n("R"), &n("n"), "gnd", 10.0),
            dc_current(&n("J"), &n("n"), j),
        ]);
        let e = if p == "a" { 100.0 } else { -50.0 };
        star.extend([
            dc_source(&n("E"), &n("s"), "gnd", e),
            resistor(&n("R"), &n("s"), &n("n"), 10.0),
            inductor(&n("L"), &n("n"), "star", l),
        ]);
    }
    let currents = |k: usize| sine_at_0(10.0, l, angles[k].1) - angles[k].2;
    cases.push((
        "three phases, sine - L - R and a dc current".into(),
        phases,
        vec![
            ("La", currents(0)),
            ("Lb", currents(1)),
            ("Lc", currents(2)),
        ],
    ));
    cases.push((
        "three phases, dc - R - L to a star point".into(),
        star,
        vec![("La", 10.0), ("Lb", -5.0), ("Lc", -5.0)],
    ));
    for (what, components, exact) in &cases {
        // The row of t = 0 is solved 1e-11 s later under 2S-DIRK, which moves a
        // sine by a little.
        let sine = what.contains("sine");
        let tolerance = if sine { 2e-8 } else { EXACT };
        for r in check_start(what, components, exact, tolerance) {
            assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
            let init = r.stats.initialization.as_ref().unwrap();
            assert!(init.relative_dc_voltage_deviation.unwrap() < 1e-4, "{what}");
        }
    }
}

fn diode(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "diode", "name": name, "nodes": [a, b]})
}

/// The orders of the components: all of them up to four components, else 24.
fn orders(components: &[Value]) -> Vec<Vec<Value>> {
    let n = components.len();
    let count = (1..=n).product::<usize>().min(24);
    let mut orders: Vec<Vec<usize>> = Vec::new();
    let mut random = Random(1);
    while orders.len() < count {
        let mut order: Vec<usize> = (0..n).collect();
        for k in (1..n).rev() {
            order.swap(k, (random.next() * (k + 1) as f64) as usize);
        }
        if !orders.contains(&order) {
            orders.push(order);
        }
    }
    orders
        .into_iter()
        .map(|o| o.into_iter().map(|k| components[k].clone()).collect())
        .collect()
}

/// Numbers from 0 to 1 that are the same in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
}

/// In every order, the currents start at `exact` and nothing is reported.
fn starts_in_every_order(what: &str, components: &[Value], exact: &[(&str, f64)]) {
    for (k, order) in orders(components).into_iter().enumerate() {
        let mut m = model(1e-5, 2e-4, order);
        m["simulation"]["method"] = METHODS[k % 2].into();
        m["simulation"]["linear_solver"] = ["dense", "sparse"][k / 2 % 2].into();
        let r = match try_run(&m) {
            Ok(r) => r,
            Err(e) => panic!("{what}, order {k}: {:?}", e.to_diagnostic()),
        };
        for (name, i) in exact {
            let x = r.first(&format!("I({name})"));
            assert!(
                (x - i).abs() <= EXACT * i.abs().max(1e-3),
                "{what}, order {k}: I({name}) {x} {i}"
            );
        }
        assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
    }
}

/// In every order, the run stops with E206 and its message has `part`.
fn has_no_steady_state(what: &str, components: &[Value], part: &str) {
    for order in orders(components) {
        let e = try_run(&model(1e-5, 1e-4, order))
            .err()
            .unwrap_or_else(|| panic!("{what}: started"))
            .to_diagnostic();
        assert_eq!(e.code, "E206", "{what}: {e:?}");
        assert!(e.message.contains(part), "{what}: {e:?}");
    }
}

#[test]
fn an_inductor_beside_a_diode_or_a_nonlinear_resistor_starts_at_its_current() {
    let l = || inductor("L", "n", "gnd", 1e-3);
    let mut open = diode("D", "m", "n");
    open["off_resistance_ohm"] = 1e9.into();
    let knee = json!({"type": "nonlinear_resistor", "name": "N", "nodes": ["s", "n"],
        "characteristic": {"type": "table", "symmetric": true, "voltage_v": [50.0, 60.0],
            "current_a": [1e-3, 1000.0]}});
    let e = || dc_source("E", "s", "gnd", 100.0);
    let cases: Vec<Case> = vec![
        (
            "E - D - L".into(),
            vec![e(), diode("D", "s", "n"), l()],
            vec![("L", 1e5)],
        ),
        (
            "E - 0.1 ohm - D - L".into(),
            vec![e(), resistor("R", "s", "m", 0.1), diode("D", "m", "n"), l()],
            vec![("L", 100.0 / 0.101)],
        ),
        (
            "E - 1 ohm - D (1 Gohm) - L".into(),
            vec![e(), resistor("R", "s", "m", 1.0), open, l()],
            vec![("L", 100.0 / 1.001)],
        ),
        (
            "E - 10 ohm - D - L".into(),
            vec![
                e(),
                resistor("R", "s", "m", 10.0),
                diode("D", "m", "n"),
                l(),
            ],
            vec![("L", 100.0 / 10.001)],
        ),
        (
            "a load of 10 ohm, L parallel to D in the return".into(),
            vec![
                dc_source("E", "p", "m", 100.0),
                resistor("R", "p", "gnd", 10.0),
                inductor("L", "gnd", "m", 1e-3),
                diode("D", "gnd", "m"),
            ],
            vec![("L", 10.0)],
        ),
        (
            "E - 1 ohm - L parallel to D".into(),
            vec![
                e(),
                resistor("R", "s", "n", 1.0),
                l(),
                diode("D", "n", "gnd"),
            ],
            vec![("L", 100.0)],
        ),
        (
            "E - a nonlinear resistor with a knee at 50 V - L".into(),
            vec![e(), knee, l()],
            vec![("L", 1000.0 + 40.0 * (1000.0 - 1e-3) / 10.0)],
        ),
        (
            // Blocking, D holds the nodes of L at 100 V with 0.1 mA in it.
            "L between +100 V and -100 V with a diode".into(),
            vec![
                dc_source("EP", "p", "gnd", 100.0),
                dc_source("EN", "gnd", "q", 100.0),
                resistor("R1", "p", "m", 10.0),
                inductor("L", "m", "n", 1e-3),
                resistor("R2", "n", "d", 9.999),
                diode("D", "d", "q"),
            ],
            vec![("L", 10.0)],
        ),
        (
            // Blocking, D holds 0.5 mV, 5e-10 of the voltage of the source: it
            // conducts all the same.
            "L behind a diode at a shunt of a high voltage".into(),
            vec![
                dc_source("E", "s", "gnd", 1e6),
                resistor("R", "s", "m", 2e6),
                resistor("RS", "m", "gnd", 1e-3),
                diode("D", "m", "n"),
                l(),
            ],
            vec![("L", 1e6 / (2e6 + 0.5e-3) / 2.0)],
        ),
    ];
    for (what, components, exact) in &cases {
        starts_in_every_order(what, components, exact);
    }
}

#[test]
fn an_inductor_in_a_return_path_starts_at_its_current() {
    // A loop E - R - L that a resistance holds at gnd: it carries no current.
    for r in [0.1, 1.0, 10.0] {
        for rg in [10.0, 1e3, 1e4, 1e6] {
            let components = [
                dc_source("E", "p", "m", 100.0),
                resistor("R", "p", "n", r),
                inductor("L", "n", "m", 1e-3),
                resistor("RG", "m", "gnd", rg),
            ];
            let exact = [("L", 100.0 / r)];
            starts_in_every_order(&format!("{r} ohm, gnd by {rg} ohm"), &components, &exact);
        }
    }
    // 0 V across the inductor and a small resistance in parallel.
    for (e, load, rp) in [(1500.0, 10.0, 5e-3), (5e5, 250.0, 0.1)] {
        let components = [
            dc_source("E", "p", "m", e),
            resistor("R", "p", "gnd", load),
            inductor("L", "gnd", "m", 1e-3),
            resistor("RP", "gnd", "m", rp),
        ];
        let exact = [("L", e / load)];
        starts_in_every_order(&format!("{e} V, L in the return"), &components, &exact);
    }
    // The current of a source, whatever the ratio of the resistances.
    for (r1, r0) in [(10.0, 1e-4), (1e4, 1e-4), (1e6, 1e-4)] {
        let components = [
            dc_current("J", "s", 11.0),
            resistor("R1", "s", "n", r1),
            resistor("R0", "n", "gnd", r0),
            inductor("L", "n", "gnd", 1e-3),
        ];
        let what = format!("11 A, {r1} ohm, {r0} ohm");
        starts_in_every_order(&what, &components, &[("L", 11.0)]);
    }
}

#[test]
fn a_high_voltage_beside_it_does_not_change_the_current_of_an_inductor() {
    for r in [1e-3, 0.1, 1.0, 10.0] {
        let components = [
            dc_source("E", "s", "gnd", 100.0),
            resistor("R", "s", "n", r),
            inductor("L", "n", "gnd", 1e-3),
            dc_source("E2", "b", "gnd", 2e5),
            resistor("R2", "b", "gnd", 1e4),
        ];
        starts_in_every_order(&format!("{r} ohm"), &components, &[("L", 100.0 / r)]);
    }
}

#[test]
fn a_small_resistance_parallel_to_an_inductor_carries_no_direct_current() {
    for (volts, load, rp) in [
        (1500.0, 100.0, 1e-4),
        (1500.0, 1000.0, 1e-4),
        (5e5, 5e3, 1e-3),
        (100.0, 10.0, 1e-6),
    ] {
        let components = [
            dc_source("E", "s", "gnd", volts),
            inductor("L", "s", "n", 1e-3),
            resistor("RP", "s", "n", rp),
            resistor("RL", "n", "gnd", load),
        ];
        let exact = [("L", volts / load)];
        starts_in_every_order(&format!("{volts} V, {rp} ohm"), &components, &exact);
    }
}

#[test]
fn small_resistances_at_a_high_voltage_share_a_small_current() {
    // 1 A from 1 MV through 1 uohm and 2 uohm: the drops, 0.67 uV, are 3000
    // times the rounding of the node voltages.
    let components = [
        dc_source("E", "s", "gnd", 1e6),
        resistor("R1", "s", "a", 1e-6),
        inductor("L1", "a", "m", 1e-3),
        resistor("R2", "s", "b", 2e-6),
        inductor("L2", "b", "m", 1e-3),
        resistor("RL", "m", "gnd", 1e6),
    ];
    let i = 1e6 / (1e6 + 2e-6 / 3.0);
    let exact = [("L1", 2.0 * i / 3.0), ("L2", i / 3.0)];
    starts_in_every_order("1 MV", &components, &exact);
}

#[test]
fn an_inductor_across_a_dc_voltage_has_no_steady_state() {
    let e = |volts| dc_source("E", "s", "gnd", volts);
    has_no_steady_state(
        "across the source",
        &[
            e(100.0),
            resistor("R", "s", "gnd", 10.0),
            inductor("L", "s", "gnd", 1e-3),
        ],
        "L and E form a loop",
    );
    has_no_steady_state(
        "two in series across the source",
        &[
            e(100.0),
            inductor("L1", "s", "m", 1e-3),
            inductor("L2", "m", "gnd", 1e-3),
        ],
        "dc voltage of 1e2 V",
    );
    let mut switch = json!({"type": "switch", "name": "SW", "nodes": ["s", "t"],
        "initially_closed": true});
    has_no_steady_state(
        "behind a closed switch",
        &[
            e(100.0),
            switch.clone(),
            inductor("L", "t", "gnd", 1e-3),
            resistor("R", "s", "gnd", 10.0),
        ],
        "SW",
    );
    // The same with a resistance of the switch.
    switch["on_resistance_ohm"] = 1e-3.into();
    starts_in_every_order(
        "behind a switch of 1 mohm",
        &[e(100.0), switch, inductor("L", "t", "gnd", 1e-3)],
        &[("L", 1e5)],
    );
    // A second source feeds the node between the inductors through a diode.
    has_no_steady_state(
        "beside a diode",
        &[
            e(-62.0),
            inductor("L1", "s", "n", 1e-3),
            inductor("L2", "n", "gnd", 1e-3),
            dc_source("E2", "p", "s", 100.0),
            diode("D", "p", "n"),
        ],
        "dc voltage of 6.2e1 V",
    );
    // Two sources that differ by little, down to the digits they are given
    // with; equal ones have a steady state.
    for volts in [1.0, 5e5] {
        for difference in [1e-6, 1.9e-8, 6e-9, 1e-10, 1e-13] {
            has_no_steady_state(
                &format!("{volts} V, {difference}"),
                &[
                    dc_source("E1", "a", "gnd", volts),
                    inductor("L", "a", "b", 1e-3),
                    dc_source("E2", "b", "gnd", volts * (1.0 + difference)),
                    resistor("R", "a", "gnd", 10.0),
                ],
                "form a loop",
            );
        }
    }
    starts_in_every_order(
        "0.1 V + 0.2 V against 0.3 V",
        &[
            dc_source("E1", "a", "gnd", 0.1),
            dc_source("E2", "b", "a", 0.2),
            inductor("L", "b", "c", 1e-3),
            dc_source("E3", "c", "gnd", 0.3),
            resistor("R", "a", "gnd", 10.0),
        ],
        &[("L", 0.0)],
    );
}

#[test]
fn inductors_in_a_loop_share_their_current_as_from_rest() {
    let e = |n: &str| dc_source(&format!("E{n}"), &format!("s{n}"), "gnd", 100.0);
    let cases: Vec<Case> = vec![
        (
            // L1 i1 = L2 i2.
            "two in parallel".into(),
            vec![
                e("1"),
                resistor("R", "s1", "n", 10.0),
                inductor("L1", "n", "gnd", 1e-3),
                inductor("L2", "n", "gnd", 4e-3),
            ],
            vec![("L1", 8.0), ("L2", 2.0)],
        ),
        (
            "the same with the second reversed, at a voltage".into(),
            vec![
                e("1"),
                inductor("L1", "s1", "n", 1e-3),
                inductor("L2", "n", "s1", 4e-3),
                resistor("R", "n", "gnd", 10.0),
            ],
            vec![("L1", 8.0), ("L2", -2.0)],
        ),
        (
            "one parallel to two in series".into(),
            vec![
                e("1"),
                resistor("R", "s1", "n", 10.0),
                inductor("L1", "n", "gnd", 1e-3),
                inductor("L2", "n", "k", 1e-3),
                inductor("L3", "k", "gnd", 3e-3),
            ],
            vec![("L1", 8.0), ("L2", 2.0), ("L3", 2.0)],
        ),
        (
            // 5 A from a to b, and 1 i1 = (2 + 3) i2 with i2 = i3.
            "a triangle".into(),
            vec![
                e("1"),
                resistor("R1", "s1", "a", 10.0),
                inductor("L1", "a", "b", 1e-3),
                inductor("L2", "a", "c", 2e-3),
                inductor("L3", "c", "b", 3e-3),
                resistor("R2", "b", "gnd", 10.0),
            ],
            vec![("L1", 25.0 / 6.0), ("L2", 5.0 / 6.0), ("L3", 5.0 / 6.0)],
        ),
        (
            "two equal sources feed one load".into(),
            vec![
                e("1"),
                inductor("L1", "s1", "n", 1e-3),
                resistor("R", "n", "gnd", 10.0),
                inductor("L2", "n", "s2", 4e-3),
                e("2"),
            ],
            vec![("L1", 8.0), ("L2", -2.0)],
        ),
    ];
    for (what, components, exact) in &cases {
        starts_in_every_order(what, components, exact);
        // From rest the circuit arrives at the same currents.
        let mut m = model(1e-5, 0.02, components.clone());
        m["simulation"]["initialization"] = "none".into();
        let r = run(&m);
        for (name, i) in exact {
            let x = *r.values(&format!("I({name})")).last().unwrap();
            assert!((x - i).abs() < 1e-9, "{what}, from rest: I({name}) {x} {i}");
        }
    }
}

#[test]
fn the_rounding_of_a_set_without_a_voltage_is_no_departure() {
    // Current sources and inductors alone, beside a circuit with a voltage:
    // the rounding of the currents is all the voltage there is.
    let components = [
        inductor("L0", "gnd", "n1", 1e-3),
        inductor("L2", "n1", "n3", 1e-3),
        json!({"type": "current_source", "name": "J3", "nodes": ["n3", "n1"],
            "waveform": {"type": "dc", "value": 70.0}}),
        json!({"type": "current_source", "name": "J4", "nodes": ["n3", "n2"],
            "waveform": {"type": "dc", "value": 0.84}}),
        resistor("R1", "n2", "gnd", 42.0),
    ];
    starts_in_every_order("no resistance", &components, &[("L0", 0.84), ("L2", 70.84)]);
    // A set that a dependent source reads and nothing drives.
    let components = [
        dc_current("J", "a", 0.59),
        json!({"type": "vcvs", "name": "A", "control": ["gnd", "n"], "output": ["b", "a"],
            "gain_v_per_v": 2.1}),
        resistor("R6", "b", "gnd", 0.052),
        resistor("R1", "n", "gnd", 0.69),
        inductor("L", "n", "k", 0.37),
        resistor("R4", "n", "k", 0.012),
        resistor("R5", "k", "gnd", 54.0),
    ];
    starts_in_every_order("an input at rest", &components, &[("L", 0.0)]);
    // Two sources read another one, beside 100 V.
    let components = [
        dc_source("E", "n1", "gnd", 100.0),
        resistor("R0", "n1", "gnd", 0.11),
        resistor("R1", "n2", "n1", 42.0),
        json!({"type": "vcvs", "name": "A", "control": ["n4", "n3"], "output": ["n1", "n3"],
            "gain_v_per_v": -0.25}),
        inductor("L", "gnd", "n4", 0.12),
        resistor("R4", "gnd", "n3", 1.3),
        json!({"type": "vccs", "name": "G", "control": ["n4", "n2"], "output": ["n2", "n3"],
            "transconductance_s": 0.28}),
    ];
    starts_in_every_order("two inputs at rest", &components, &[("L", 0.0)]);
    // A source that reads the 0 V of a balanced bridge.
    let components = [
        dc_source("E", "s", "gnd", 1.1e5),
        resistor("R1", "s", "a", 0.3),
        resistor("R2", "a", "gnd", 0.7),
        resistor("R3", "s", "b", 0.9),
        resistor("R4", "b", "gnd", 2.1),
        json!({"type": "vcvs", "name": "A", "control": ["a", "b"], "output": ["o", "gnd"],
            "gain_v_per_v": 3.0}),
        resistor("R5", "o", "n", 5.0),
        inductor("L", "n", "gnd", 1e-3),
    ];
    starts_in_every_order("a balanced bridge", &components, &[]);
    // Dead ends: no current flows in them, or none in the whole set.
    for (what, components) in [
        (
            "a dead end behind an inductor",
            vec![
                dc_current("J", "n", 5.4),
                resistor("R1", "n", "gnd", 0.81),
                resistor("R2", "n", "gnd", 770.0),
                resistor("R3", "n", "k", 50.0),
                inductor("L", "k", "n", 1e-3),
            ],
        ),
        (
            "a source that feeds nothing",
            vec![
                inductor("L", "gnd", "n1", 1e-3),
                resistor("R1", "n2", "n1", 2.7),
                resistor("R2", "n3", "n2", 0.35),
                dc_source("E", "n1", "n4", 100.0),
                inductor("L4", "n5", "n1", 1e-3),
                resistor("R5", "n1", "n2", 32.0),
            ],
        ),
        (
            "the same with other values",
            vec![
                resistor("R0", "n1", "gnd", 2.6),
                resistor("R1", "n1", "n2", 0.16),
                inductor("L", "n3", "n1", 1e-3),
                resistor("R3", "n2", "n4", 7.6),
                dc_source("E", "n5", "n1", 100.0),
                resistor("R5", "gnd", "n2", 59.0),
                resistor("R6", "gnd", "n3", 0.26),
                inductor("L7", "n4", "n1", 1e-3),
            ],
        ),
    ] {
        starts_in_every_order(what, &components, &[("L", 0.0)]);
    }
}

#[test]
fn inductors_in_series_start_with_the_voltage_between_them() {
    // The node between them has no other branch: an error of their currents
    // would be a voltage there in the row of t = 0.
    let components = [
        dc_source("E", "s", "gnd", 100.0),
        inductor("L1", "s", "m", 1e-3),
        inductor("L2", "m", "n", 1e-3),
        resistor("R", "n", "gnd", 10.0),
    ];
    let exact = [("L1", 10.0), ("L2", 10.0)];
    for r in check_start("series", &components, &exact, EXACT) {
        assert!(r.codes().is_empty(), "{:?}", r.stats.warnings);
        let v = r.values("V(m)");
        assert!(v.iter().all(|x| (x - 100.0).abs() < 1e-6), "{}", v[0]);
    }
}

#[test]
fn a_large_circuit_starts_at_the_currents_it_was_made_from() {
    // A grid of 14 x 14 nodes with chosen voltages and inductor currents: a
    // current source at every node closes its balance. The inductors form no
    // loop, so these currents are the only ones.
    const SIDE: usize = 14;
    let mut random = Random(7);
    let name = |r: usize, c: usize| format!("n{r}_{c}");
    // Columns 3 k and 3 k + 1 of a row are joined by an inductor.
    let mut volts = vec![[0.0; SIDE]; SIDE];
    for row in volts.iter_mut() {
        for c in 0..SIDE {
            row[c] = if c % 3 == 1 {
                row[c - 1]
            } else {
                1e3 * (2.0 * random.next() - 1.0)
            };
        }
    }
    let mut balance = vec![[0.0; SIDE]; SIDE];
    let mut components = Vec::new();
    let mut currents = Vec::new();
    for r in 0..SIDE {
        for c in 0..SIDE {
            for (r2, c2) in [(r, c + 1), (r + 1, c)] {
                if r2 == SIDE || c2 == SIDE {
                    continue;
                }
                let k = components.len();
                let (a, b) = (name(r, c), name(r2, c2));
                let v = volts[r][c] - volts[r2][c2];
                let i = if r2 == r && c % 3 == 0 {
                    let henries = 1e-3 * (1.0 + random.next());
                    components.push(inductor(&format!("L{k}"), &a, &b, henries));
                    let i = 200.0 * (2.0 * random.next() - 1.0);
                    currents.push((format!("I(L{k})"), i));
                    i
                } else if k % 7 == 0 {
                    components.push(diode(&format!("D{k}"), &a, &b));
                    v / if v > 0.0 { 1e-3 } else { 1e6 }
                } else {
                    let ohms = 10.0_f64.powf(4.0 * random.next() - 2.0);
                    components.push(resistor(&format!("R{k}"), &a, &b, ohms));
                    v / ohms
                };
                balance[r][c] += i;
                balance[r2][c2] -= i;
            }
            components.push(resistor(&format!("G{r}_{c}"), &name(r, c), "gnd", 1e3));
            balance[r][c] += volts[r][c] / 1e3;
        }
    }
    for (r, row) in balance.iter().enumerate() {
        for (c, i) in row.iter().enumerate() {
            components.push(dc_current(&format!("J{r}_{c}"), &name(r, c), *i));
        }
    }
    for solver in ["auto", "dense"] {
        let mut m = model(1e-5, 2e-5, components.clone());
        m["simulation"]["linear_solver"] = solver.into();
        let r = run(&m);
        // The balances are sums of up to 1e6 A, rounded.
        let worst = currents
            .iter()
            .fold(0.0_f64, |m, (name, i)| m.max((r.first(name) - i).abs()));
        println!("{solver}: {} inductors, {worst:e} A", currents.len());
        assert!(worst < 1e-6, "{solver}: {worst}");
        assert!(r.codes().is_empty(), "{solver}: {:?}", r.stats.warnings);
    }
}

#[test]
fn inductors_in_every_part_of_a_divided_circuit_start_at_their_currents() {
    // A line divides the circuit; a dc circuit of its own stands between the
    // components of either side.
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3,
        "c1_f_per_km": 12.7e-9, "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let load =
        json!({"type": "sequence", "r1_ohm": 40.0, "l1_h": 0.02, "r0_ohm": 40.0, "l0_h": 0.02});
    let components = [
        dc_source("E1", "s1", "gnd", 100.0),
        json!({"type": "three_phase_source", "name": "G", "bus": "b1",
            "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0}),
        resistor("R1", "s1", "n1", 10.0),
        inductor("L1", "n1", "gnd", 1e-3),
        inductor("L2", "gnd", "n1", 4e-3),
        json!({"type": "bergeron_line", "name": "LINE", "buses": ["b1", "b2"], "length_km": 20.0,
            "per_km": per_km}),
        json!({"type": "coupled_rl", "name": "LD", "buses": ["b2", "gnd"], "impedance": load}),
        dc_source("E2", "s2", "gnd", -60.0),
        resistor("R2", "s2", "m2", 5.0),
        diode("D2", "n2", "m2"),
        inductor("L3", "n2", "gnd", 1e-3),
    ];
    let exact = [("L1", 8.0), ("L2", -2.0), ("L3", -60.0 / 5.001)];
    for (partitioning, parts) in [("off", 1), ("every_line", 2)] {
        for order in orders(&components) {
            let mut m = model(1e-5, 1e-3, order);
            m["simulation"]["partitioning"] = partitioning.into();
            let r = run(&m);
            assert!(r.stats.parts >= parts, "{}", r.stats.parts);
            for (name, i) in exact {
                let x = r.first(&format!("I({name})"));
                assert!((x - i).abs() <= EXACT * i.abs(), "I({name}) {x} {i}");
            }
            assert!(r.codes().is_empty(), "{:?}", r.stats.warnings);
        }
    }
}

#[test]
fn an_electrolyzer_stack_between_inductors_starts_at_its_current() {
    let stack = json!({"type": "electrolyzer_stack", "name": "EL", "nodes": ["n", "k"],
        "cells_in_series": 200, "electrode_area_m2": 2.5, "temperature_c": 70.0,
        "reversible_voltage_v": 1.18, "ohmic_coefficients": [0.000218, -4.25e-07],
        "overvoltage_coefficients": [0.11793, 0.0, 0.0],
        "current_density_coefficients": [-0.14529, 11.794, 395.68]});
    let voltage = |i: f64| {
        let r = 0.000218 - 4.25e-7 * 70.0;
        let t = -0.14529 + 11.794 / 70.0 + 395.68 / 4900.0;
        200.0 * (1.18 + r * i / 2.5 + 0.11793 * (t * i / 2.5 + 1.0).log10())
    };
    // E = R i + U(i).
    let ohms = 0.01;
    let (mut lo, mut hi) = (0.0, 1e5);
    for _ in 0..200 {
        let i = 0.5 * (lo + hi);
        if ohms * i + voltage(i) < 400.0 {
            lo = i
        } else {
            hi = i
        }
    }
    let components = [
        dc_source("E", "s", "gnd", 400.0),
        resistor("R", "s", "m", ohms),
        inductor("L1", "m", "n", 1e-3),
        stack,
        inductor("L2", "k", "gnd", 1e-3),
    ];
    for order in orders(&components) {
        let r = run(&model(1e-5, 1e-3, order));
        for name in ["I(L1)", "I(L2)", "I(EL)"] {
            let i = r.first(name);
            assert!((i - lo).abs() < 1e-9 * lo, "{name} {i} {lo}");
        }
        assert!(r.codes().is_empty(), "{:?}", r.stats.warnings);
    }
}

#[test]
fn what_a_dependent_source_drives_belongs_to_the_dc_part() {
    // 50 V at the node c.
    let with = |more: Vec<Value>| {
        let mut c = vec![
            dc_source("E", "s", "gnd", 100.0),
            resistor("R1", "s", "c", 10.0),
            resistor("R2", "c", "gnd", 10.0),
        ];
        c.extend(more);
        c
    };
    let vcvs = || {
        json!({"type": "vcvs", "name": "A", "control": ["c", "gnd"],
            "output": ["o", "gnd"], "gain_v_per_v": 2.0})
    };
    starts_in_every_order(
        "vcvs",
        &with(vec![
            vcvs(),
            resistor("R3", "o", "n", 5.0),
            inductor("L", "n", "gnd", 1e-3),
        ]),
        &[("L", 20.0)],
    );
    starts_in_every_order(
        "vccs behind a vcvs",
        &with(vec![
            vcvs(),
            json!({"type": "vccs", "name": "G", "control": ["o", "gnd"],
                "output": ["gnd", "q"], "transconductance_s": 0.2}),
            resistor("R3", "q", "gnd", 5.0),
            inductor("L", "q", "gnd", 1e-3),
        ]),
        &[("L", 20.0)],
    );
    starts_in_every_order(
        "ccvs",
        &[
            dc_current("J", "x", 3.0),
            json!({"type": "ccvs", "name": "H", "sense": ["x", "gnd"],
                "output": ["o", "gnd"], "transresistance_ohm": 10.0}),
            resistor("R3", "o", "n", 5.0),
            inductor("L", "n", "gnd", 1e-3),
        ],
        &[("L", 6.0)],
    );
    // The source reads a circuit that nothing drives: 0 V.
    starts_in_every_order(
        "an input at rest",
        &with(vec![
            json!({"type": "vccs", "name": "G", "control": ["z", "gnd"],
                "output": ["s", "c"], "transconductance_s": 0.2}),
            resistor("RZ", "z", "gnd", 5.0),
            inductor("LZ", "z", "gnd", 1e-3),
        ]),
        &[("LZ", 0.0)],
    );
    // The voltage of the source lies across the inductor.
    has_no_steady_state(
        "a vcvs across an inductor",
        &with(vec![vcvs(), inductor("L", "o", "gnd", 1e-3)]),
        "L and the output of A form a loop",
    );
    // A component without a dc model on the driven set.
    let codes = |components: Vec<Value>| -> Vec<&'static str> {
        let m = model(1e-5, 1e-3, components);
        diagnostics(&m).iter().map(|d| d.code).collect()
    };
    let with_saturation = with(vec![
        vcvs(),
        resistor("R3", "o", "gnd", 5.0),
        json!({"type": "nonlinear_inductor", "name": "LS", "nodes": ["o", "gnd"],
            "current_a": [1.0, 10.0], "flux_linkage_wb": [0.1, 0.2]}),
    ]);
    assert!(codes(with_saturation).contains(&"E184"));
}

#[test]
fn what_a_dependent_source_reads_is_at_rest_where_no_dc_source_reaches_it() {
    // A current or a voltage of a circuit with a transformer, which has no dc
    // model, measured and added to 5 V dc at the node k.
    let transformer = json!({"type": "transformer", "name": "T", "rated_power_mva": 0.1,
        "rated_frequency_hz": 50.0, "rated_voltage_kv": [0.2, 0.2], "impedance_percent": 4.0,
        "resistance_percent": 1.0, "no_load_current_percent": 1.0, "no_load_loss_kw": 0.2,
        "windings": [["x", "gnd"], ["s", "gnd"]]});
    let ccvs = |sense: [&str; 2]| {
        json!({"type": "ccvs", "name": "M", "sense": sense, "output": ["m", "gnd"],
            "transresistance_ohm": 0.1})
    };
    let vcvs = |control: [&str; 2]| {
        json!({"type": "vcvs", "name": "M", "control": control, "output": ["m", "gnd"],
            "gain_v_per_v": 0.01})
    };
    let cccs = json!({"type": "cccs", "name": "M", "sense": ["n", "gnd"],
        "output": ["gnd", "k"], "gain_a_per_a": 1e-3});
    let to_gnd = resistor("RL", "n", "gnd", 10.0);
    let through = || resistor("RM", "m", "k", 1000.0);
    let blocking = || diode("D", "m", "k");
    let with_diode = 5.0 * 1e6 / (1e6 + 1e3);
    for (what, measured, dc) in [
        ("ccvs to gnd", vec![ccvs(["n", "gnd"]), through()], 2.5),
        (
            "ccvs between two nodes",
            vec![ccvs(["n", "p"]), resistor("RP", "p", "gnd", 1.0), through()],
            2.5,
        ),
        ("cccs", vec![cccs], 5.0),
        (
            "vcvs",
            vec![to_gnd.clone(), vcvs(["n", "s"]), through()],
            2.5,
        ),
        // One of its two nodes is on the dc part: 5 V there.
        (
            "vcvs between the two circuits",
            vec![to_gnd, vcvs(["w", "s"]), through()],
            2.525,
        ),
        (
            "a blocking diode",
            vec![ccvs(["n", "gnd"]), blocking()],
            with_diode,
        ),
    ] {
        let mut components = vec![
            sine_source("S", "x", 30.0),
            transformer.clone(),
            resistor("RS", "s", "n", 10.0),
            dc_source("EB", "w", "gnd", 5.0),
            resistor("RB", "w", "k", 1000.0),
            json!({"type": "capacitor", "name": "CF", "nodes": ["k", "gnd"],
                "capacitance_f": 1e-7}),
        ];
        components.extend(measured);
        for (k, order) in orders(&components).into_iter().enumerate() {
            let mut m = model(2e-5, 0.04, order);
            m["simulation"]["method"] = METHODS[k % 2].into();
            m["simulation"]["linear_solver"] = ["dense", "sparse"][k / 2 % 2].into();
            m["outputs"] = json!([{"type": "node_voltage", "node": "k"}]);
            let r = match try_run(&m) {
                Ok(r) => r,
                Err(e) => panic!("{what}, order {k}: {:?}", e.to_diagnostic()),
            };
            let v = r.values("V(k)");
            // The second period repeats the first, and half the sum of two
            // values half a period apart is the dc value.
            for j in 0..1000 {
                let (repeated, mean) = (v[j + 1000] - v[j], (v[j] + v[j + 500]) / 2.0);
                assert!(repeated.abs() < 1e-5, "{what}, order {k}: {repeated}");
                assert!((mean - dc).abs() < 1e-5, "{what}, order {k}: {mean}");
            }
            assert!(
                !r.codes().contains(&"W220"),
                "{what}: {:?}",
                r.stats.warnings
            );
        }
    }
}

#[test]
fn a_sine_that_a_dependent_source_brings_to_a_diode_must_not_switch_it() {
    // The anode of the diode at 1 V peak, its cathode at `bias` behind 1 kohm,
    // and the other way round.
    let circuit = |bias: f64, [a, b]: [&str; 2]| {
        vec![
            sine_source("S", "x", 0.0),
            resistor("RX", "x", "n", 10.0),
            json!({"type": "ccvs", "name": "M", "sense": ["n", "gnd"], "output": ["m", "gnd"],
                "transresistance_ohm": 0.1}),
            diode("D", a, b),
            dc_source("EB", "w", "gnd", bias),
            resistor("RB", "w", "k", 1000.0),
        ]
    };
    for (bias, nodes) in [(1.01, ["m", "k"]), (-1.01, ["k", "m"])] {
        // 1 mohm and 1 Mohm: the bias is at the cathode but for 1e-3 of it.
        starts_in_every_order("a diode that blocks", &circuit(bias, nodes), &[]);
    }
    // A conducting diode, and a source that reads the 0 V of a balanced
    // bridge behind the sine: its rounding is no sine.
    let balanced = [
        sine_source("S", "x", 30.0),
        resistor("R1", "x", "a", 0.3),
        resistor("R2", "a", "gnd", 0.7),
        resistor("R3", "x", "b", 0.9),
        resistor("R4", "b", "gnd", 2.1),
        json!({"type": "vcvs", "name": "M", "control": ["a", "b"], "output": ["m", "gnd"],
            "gain_v_per_v": 3.0}),
        diode("D", "k", "m"),
        inductor("L", "l", "k", 1e-3),
        resistor("RB", "w", "l", 1e6),
        dc_source("EB", "w", "gnd", 1e-3),
    ];
    starts_in_every_order("no sine", &balanced, &[]);
    for (what, bias, nodes) in [
        ("a diode that the peaks turn on", 0.99, ["m", "k"]),
        ("a diode that conducts", 5.0, ["k", "m"]),
        ("a diode that the peaks turn off", 0.99, ["k", "m"]),
    ] {
        has_no_steady_state(what, &circuit(bias, nodes), "diode D");
    }
}

#[test]
fn a_branch_behind_a_capacitor_moves_with_its_circuit() {
    // No direct current reaches what only a capacitor joins to the 1500 V:
    // it is at 0 V, and the rounding of the 1500 V is no departure there.
    let capacitor = |name: &str, a: &str, b: &str, farads: f64| json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads});
    let bus = |more: Vec<Value>| {
        let mut c = vec![
            dc_source("E", "s", "gnd", 1500.0),
            resistor("R1", "s", "p", 0.1),
            capacitor("C1", "p", "gnd", 1e-3),
            resistor("RL", "p", "gnd", 10.0),
        ];
        c.extend(more);
        c
    };
    let snubber = |at: &str, farads: f64| {
        vec![
            capacitor("CS", at, "x", farads),
            resistor("RS", "x", "gnd", 10.0),
        ]
    };
    let mut reactor = snubber("o", 1e-6);
    reactor.extend([
        inductor("LF", "p", "o", 1e-3),
        resistor("RO", "o", "gnd", 20.0),
    ]);
    let mut filter = snubber("o", 4e-4);
    filter.extend([
        inductor("LF", "p", "o", 1e-3),
        capacitor("CF", "o", "gnd", 1e-4),
        resistor("RO", "o", "gnd", 20.0),
    ]);
    let trap = vec![
        capacitor("CS", "p", "x", 1e-5),
        inductor("LS", "x", "gnd", 1e-4),
    ];
    let two_capacitors = vec![
        capacitor("CS", "p", "y", 1e-6),
        capacitor("CT", "y", "x", 1e-6),
        resistor("RS", "x", "gnd", 10.0),
    ];
    // The resistance of the loads, RL alone or with RO.
    let (one, two) = (10.0, 20.0 / 3.0);
    for (what, branch, load) in [
        ("a snubber", snubber("p", 1e-6), one),
        ("a trap", trap, one),
        ("a reactor with a snubber", reactor, two),
        ("a filter with a damping branch", filter, two),
        ("two capacitors in series", two_capacitors, one),
    ] {
        let source = -1500.0 / (0.1 + load);
        starts_in_every_order(what, &bus(branch), &[("E", source)]);
    }
    // A snubber at inductors and current sources alone, which have no voltage
    // but the rounding of their currents.
    let mut held = snubber("n1", 1e-5);
    held.extend([
        inductor("L0", "gnd", "n1", 1e-3),
        inductor("L2", "n1", "n3", 1e-3),
        json!({"type": "current_source", "name": "J3", "nodes": ["n3", "n1"],
            "waveform": {"type": "dc", "value": 70.0}}),
        json!({"type": "current_source", "name": "J4", "nodes": ["n3", "n2"],
            "waveform": {"type": "dc", "value": 0.84}}),
        resistor("R1", "n2", "gnd", 42.0),
    ]);
    starts_in_every_order("a snubber at 0 V", &held, &[("L0", 0.84), ("L2", 70.84)]);
    // The same at steps of 1 us: with a capacitor of 5 mF behind a reactor,
    // whose rounding moves the node x by 2e-6 of the voltage, and with 0.8 mV
    // of a sine on the 800 V, of which x has 3 uV.
    let mut sine = sine_source("S", "s", 0.0);
    sine["nodes"] = json!(["s", "t"]);
    sine["waveform"]["amplitude"] = 8e-4.into();
    for (what, method, components) in [
        (
            "5 mF",
            "trapezoidal",
            vec![
                resistor("RO", "o", "gnd", 20.0),
                capacitor("C1", "p", "gnd", 1e-3),
                resistor("RS", "x", "gnd", 10.0),
                dc_source("E", "s", "gnd", 800.0),
                resistor("RL", "p", "gnd", 10.0),
                capacitor("CS", "o", "x", 5e-3),
                inductor("LF", "p", "o", 1e-6),
                resistor("R1", "s", "p", 0.1),
            ],
        ),
        (
            "a small sine",
            "2s-dirk",
            vec![
                dc_source("E", "t", "gnd", 800.0),
                capacitor("C1", "p", "gnd", 1e-3),
                resistor("RL", "p", "gnd", 10.0),
                resistor("R1", "s", "p", 0.1),
                inductor("LF", "p", "o", 1e-3),
                resistor("RO", "o", "gnd", 20.0),
                capacitor("CS", "o", "x", 1e-6),
                resistor("RS", "x", "gnd", 10.0),
                sine,
            ],
        ),
    ] {
        let mut m = model(1e-6, 2e-4, components);
        m["simulation"]["method"] = method.into();
        let r = run(&m);
        assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
    }
    // What does depart is reported: a capacitor charged to `volts` behind 1
    // ohm, which the steady state leaves out, at the node x of the snubber,
    // and at 5 V in a circuit of 10 V that 1 nF joins to the 1500 V.
    let excluded = |volts: f64| {
        let mut r = resistor("RX", "x", "z", 1.0);
        r["initialization"] = "exclude".into();
        let mut c = capacitor("CX", "z", "gnd", 1e-3);
        c["initial_voltage_v"] = volts.into();
        c["initialization"] = "exclude".into();
        [r, c]
    };
    let small = vec![
        capacitor("CY", "p", "x", 1e-9),
        dc_source("E2", "t", "gnd", 10.0),
        resistor("R3", "t", "x", 10.0),
        resistor("R4", "x", "gnd", 10.0),
    ];
    // The same 10 V, and an inductor with 100 A across 1 Mohm on the other side
    // of the capacitor: the 100 MV that they could give are no voltage.
    let mut beside_a_current = small.clone();
    beside_a_current[0] = capacitor("CY", "y", "x", 1e-9);
    beside_a_current.extend([
        dc_current("JY", "y", 100.0),
        inductor("LY", "y", "gnd", 1e-3),
        resistor("RY", "y", "gnd", 1e6),
    ]);
    for (what, branch, volts, reported) in [
        (
            "beside a current at rest",
            beside_a_current.clone(),
            5.0,
            false,
        ),
        ("beside a current", beside_a_current, 5.1, true),
        ("the snubber at rest", snubber("p", 1e-6), 0.0, false),
        ("the snubber", snubber("p", 1e-6), 3.0, true),
        ("10 V at rest", small.clone(), 5.0, false),
        ("10 V", small, 5.1, true),
    ] {
        for method in METHODS {
            let mut components = bus(branch.clone());
            components.extend(excluded(volts));
            let mut m = model(1e-5, 1e-3, components);
            m["simulation"]["method"] = method.into();
            let r = run(&m);
            assert_eq!(
                r.codes().contains(&"W220"),
                reported,
                "{what}, {method}: {:?}",
                r.stats.initialization
            );
        }
    }
}

#[test]
fn a_run_that_leaves_a_steady_state_of_0_v_dc_is_reported() {
    // A branch that the steady state leaves out, a capacitor of 1 mF charged
    // to `volts` behind 1 ohm, moves the node n. The departure is relative to
    // what the node can move by, not to the 0 V of the dc solution, and a
    // small one still counts.
    let excluded = |volts: f64| {
        let mut r = resistor("RX", "n", "x", 1.0);
        r["initialization"] = "exclude".into();
        let c = json!({"type": "capacitor", "name": "CX", "nodes": ["x", "gnd"],
            "capacitance_f": 1e-3, "initial_voltage_v": volts, "initialization": "exclude"});
        [r, c]
    };
    let parallel = || {
        vec![
            dc_current("J", "n", 5.0),
            resistor("R", "n", "gnd", 10.0),
            inductor("L", "n", "gnd", 1e-3),
        ]
    };
    let behind_a_sine = || {
        vec![
            sine_source("E", "s", 0.0),
            inductor("L", "s", "n", 1e-3),
            resistor("R", "n", "gnd", 10.0),
            dc_current("J", "n", 5.0),
        ]
    };
    // 10 V dc beside a circuit of its own at a high voltage, which is no scale
    // for the 10 V: a sine alone, a sine with a small direct current (that
    // circuit then belongs to the dc part too), and a dc voltage.
    let beside = |other: Vec<Value>| {
        let mut circuit = vec![
            dc_source("E", "s", "gnd", 10.0),
            resistor("R", "s", "n", 10.0),
            resistor("R2", "n", "gnd", 10.0),
        ];
        circuit.extend(other);
        circuit
    };
    let mut large = sine_source("EL", "l", 0.0);
    large["waveform"]["amplitude"] = 1e4.into();
    let sine = vec![large.clone(), resistor("RL", "l", "gnd", 100.0)];
    let sine_and_dc = vec![
        large,
        resistor("RL", "l", "k", 10.0),
        resistor("RK", "k", "gnd", 100.0),
        dc_current("JL", "k", 1e-3),
    ];
    let dc = vec![
        dc_source("EL", "l", "gnd", 5e5),
        resistor("RL", "l", "gnd", 1e4),
    ];
    // The 10 V again, from a dependent source that reads the 500 kV.
    let mut read = dc.clone();
    read.extend([
        json!({"type": "vcvs", "name": "A", "control": ["l", "gnd"], "output": ["s", "gnd"],
            "gain_v_per_v": 2e-5}),
        resistor("R", "s", "n", 10.0),
        resistor("R2", "n", "gnd", 10.0),
    ]);
    for (what, circuit, volts, start) in [
        // 1 mV in place of the 50 V of J through R.
        ("J, R and L", parallel(), 1e-3, 0.0),
        ("J, R and L", parallel(), 1.0, 0.0),
        ("behind a sine", behind_a_sine(), 1.0, 0.0),
        ("beside a large sine", beside(sine), 5.1, 5.0),
        ("beside a sine with dc", beside(sine_and_dc), 5.1, 5.0),
        ("beside 500 kV dc", beside(dc), 5.1, 5.0),
        ("read from 500 kV dc", read, 5.1, 5.0),
    ] {
        for method in METHODS {
            let run_with = |volts: f64| {
                let mut components = circuit.clone();
                components.extend(excluded(volts));
                let mut m = model(1e-5, 0.04, components);
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                let init = r.stats.initialization.clone().unwrap();
                println!(
                    "{what}, {method}, {volts} V: {:?}",
                    init.relative_dc_voltage_deviation
                );
                r.codes().contains(&"W220")
            };
            assert!(run_with(volts), "{what}, {method}");
            // The branch at the dc voltage of the node moves nothing but the
            // sine, which charges the capacitor.
            if what != "behind a sine" {
                assert!(!run_with(start), "{what}, {method}");
            }
        }
    }
}

#[test]
fn a_loop_through_the_output_of_a_dependent_source_takes_the_flux_linkage_0() {
    // #144: L3 closes a loop with the output of A5 and the sense port of G2.
    // The output is at 0 V dc (its control is), so the loop has a steady
    // state, and J9 flows round it through the output: I(L3) = 0. Before,
    // the matrix was singular, and the rounding gave -10 A in 21 of 40
    // orders (dense).
    starts_in_every_order(
        "#144",
        &[
            json!({"name": "J9", "nodes": ["n4", "n1"], "type": "current_source",
                "waveform": {"type": "dc", "value": 10.0}}),
            inductor("L7", "gnd", "n2", 0.1),
            resistor("R1", "n2", "n1", 1000.0),
            json!({"name": "A5", "type": "vcvs", "output": ["n3", "n1"],
                "control": ["n4", "n5"], "gain_v_per_v": -0.62}),
            inductor("L3", "n4", "n1", 0.1),
            json!({"name": "G2", "type": "cccs", "output": ["n3", "n2"],
                "sense": ["n4", "n3"], "gain_a_per_a": -6.3}),
            inductor("L6", "n3", "n5", 0.1),
        ],
        &[("L3", 0.0), ("L6", 0.0)],
    );
    // With a ccvs in place of the vcvs, the sense port of H5 (the current of
    // L6) decides the current of the loop: the flux linkage 0 would leave the
    // output at 38.6 V, and the loop takes v = 0 for L3 as the other
    // inductors do. I(L3) = -10 A is the unique solution, which v0.27.0 had.
    starts_in_every_order(
        "#144 with a ccvs",
        &[
            json!({"name": "J9", "nodes": ["n4", "n1"], "type": "current_source",
                "waveform": {"type": "dc", "value": 10.0}}),
            inductor("L7", "gnd", "n2", 0.1),
            resistor("R1", "n2", "n1", 1000.0),
            inductor("L3", "n4", "n1", 0.1),
            json!({"name": "G2", "type": "cccs", "output": ["n3", "n2"],
                "sense": ["n4", "n3"], "gain_a_per_a": -6.3}),
            inductor("L6", "n3", "n5", 0.1),
            json!({"name": "H5", "type": "ccvs", "output": ["n3", "n1"],
                "sense": ["n5", "n6"], "transresistance_ohm": -0.62}),
            resistor("R6", "n6", "gnd", 10.0),
        ],
        &[("L3", -10.0), ("L6", 0.0)],
    );
    // An output at 100 V across an inductor: no steady state.
    has_no_steady_state(
        "a vcvs at 100 V across L",
        &[
            dc_source("E", "s", "gnd", 100.0),
            resistor("R1", "s", "c", 10.0),
            resistor("R2", "c", "gnd", 10.0),
            json!({"type": "vcvs", "name": "A", "control": ["c", "gnd"],
                "output": ["o", "gnd"], "gain_v_per_v": 2.0}),
            inductor("L", "o", "gnd", 1e-3),
        ],
        "the output of A",
    );
}

fn capacitor(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn open_switch(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "switch", "name": name, "nodes": [a, b], "initially_closed": false,
        "close_time_s": 1.0})
}

#[test]
fn what_only_capacitors_join_to_the_rest_starts_without_charge() {
    // #145: a set of nodes that only capacitors and open switches join to
    // the rest takes the voltage at which the charge of those capacitors is
    // 0. Before, its equations were singular (E206).
    let bus = || {
        vec![
            dc_source("E", "bus", "gnd", 1000.0),
            resistor("R", "bus", "gnd", 10.0),
        ]
    };
    let with = |more: Vec<Value>| [bus(), more].concat();
    /// A name, the components and the voltages expected at t = 0.
    type Case<'a> = (&'a str, Vec<Value>, Vec<(&'a str, f64)>);
    let cases: Vec<Case> = vec![
        (
            "breaker, L, C",
            with(vec![
                open_switch("S", "bus", "a"),
                inductor("L", "a", "b", 1e-3),
                capacitor("C", "b", "gnd", 1e-4),
            ]),
            vec![("a", 0.0), ("b", 0.0)],
        ),
        (
            "C, L, breaker",
            with(vec![
                capacitor("C", "bus", "a", 1e-4),
                inductor("L", "a", "b", 1e-3),
                open_switch("S", "b", "gnd"),
            ]),
            vec![("a", 1000.0), ("b", 1000.0)],
        ),
        (
            "breaker, C",
            with(vec![
                open_switch("S", "bus", "a"),
                capacitor("C", "a", "gnd", 1e-4),
            ]),
            vec![("a", 0.0)],
        ),
        (
            "C, breaker",
            with(vec![
                capacitor("C", "bus", "a", 1e-4),
                open_switch("S", "a", "gnd"),
            ]),
            vec![("a", 1000.0)],
        ),
        (
            "breaker, C, C",
            with(vec![
                open_switch("S", "bus", "a"),
                capacitor("C1", "a", "b", 1e-4),
                capacitor("C2", "b", "gnd", 1e-4),
            ]),
            vec![("a", 0.0), ("b", 0.0)],
        ),
        (
            "a divider of C and L, C",
            with(vec![
                capacitor("C1", "bus", "a", 1e-4),
                inductor("L", "a", "b", 1e-3),
                capacitor("C2", "b", "gnd", 3e-4),
            ]),
            vec![("a", 250.0), ("b", 250.0)],
        ),
        (
            "an isolated output of a vcvs with a Y capacitor",
            with(vec![
                json!({"type": "vcvs", "name": "A", "control": ["bus", "gnd"],
                    "output": ["o", "m"], "gain_v_per_v": 0.1}),
                resistor("R3", "o", "m", 5.0),
                capacitor("CY", "m", "gnd", 1e-6),
            ]),
            vec![("o", 100.0), ("m", 0.0)],
        ),
    ];
    for (what, components, exact) in cases {
        for (k, order) in orders(&components).into_iter().enumerate() {
            let mut m = model(1e-5, 2e-4, order);
            m["simulation"]["method"] = METHODS[k % 2].into();
            m["simulation"]["linear_solver"] = ["dense", "sparse"][k / 2 % 2].into();
            let r = match try_run(&m) {
                Ok(r) => r,
                Err(e) => panic!("{what}, order {k}: {:?}", e.to_diagnostic()),
            };
            for &(node, v) in &exact {
                let x = r.first(&format!("V({node})"));
                assert!(
                    (x - v).abs() <= 1e-9 * 1000.0,
                    "{what}, order {k}: V({node}) {x} {v}"
                );
            }
            assert!(r.codes().is_empty(), "{what}: {:?}", r.stats.warnings);
        }
    }
    // A direct current into such a set has no steady state.
    has_no_steady_state(
        "a current into C and L",
        &with(vec![
            dc_current("J", "a", 1.0),
            inductor("L", "a", "b", 1e-3),
            capacitor("C", "b", "gnd", 1e-4),
        ]),
        "only capacitors join to the rest",
    );
}

#[test]
fn a_link_without_a_small_resistance_that_departs_is_reported() {
    // 400 V through two reactors to a link with a load of 2000 A (#155). Left
    // out of the steady state, its capacitor lets the poles swing from 0 to
    // 800 V. The current of the reactors would give 2e9 V across the discharge
    // resistor of 1 Mohm, which is no scale for the 400 V that the link has.
    let link = |ohms: f64, excluded: bool| {
        let mut c = json!({"type": "capacitor", "name": "CL", "nodes": ["p", "n"],
            "capacitance_f": 1e-4});
        if excluded {
            c["initialization"] = "exclude".into();
        }
        vec![
            dc_source("E", "s", "gnd", 400.0),
            inductor("L1", "s", "p", 1e-4),
            inductor("L2", "gnd", "n", 1e-4),
            c,
            json!({"type": "current_source", "name": "J", "nodes": ["p", "n"],
                "waveform": {"type": "dc", "value": 2000.0}}),
            resistor("RD", "p", "n", ohms),
        ]
    };
    for ohms in [1e6, 1e3, 10.0] {
        for method in METHODS {
            for excluded in [true, false] {
                let mut m = model(1e-6, 2e-3, link(ohms, excluded));
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                assert_eq!(
                    r.codes().contains(&"W220"),
                    excluded,
                    "{ohms} ohm, {method}, excluded {excluded}: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
}

#[test]
fn what_a_dependent_source_drives_from_0_v_or_0_a_is_relative_to_its_gain() {
    // A source that reads the current of a capacitor, or the voltage behind
    // one, on a 1500 V bus (#147): its output is 0 dc, and the rounding of what
    // it reads moves it by up to 1.5e-7 V. That is no departure next to what
    // its gain gives from the bus (10 V, 100 V and 15 mV here).
    let capacitor = |name: &str, a: &str, b: &str, farads: f64| json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads});
    let bus = |more: Vec<Value>| {
        let mut c = vec![
            dc_source("E", "s", "gnd", 1500.0),
            resistor("RS", "s", "b", 0.05),
            inductor("LS", "b", "c", 1e-3),
            resistor("RL", "c", "gnd", 15.0),
        ];
        c.extend(more);
        c
    };
    let ccvs = vec![
        capacitor("CL", "c", "k", 1e-3),
        json!({"type": "ccvs", "name": "H", "sense": ["k", "gnd"], "output": ["m", "gnd"],
            "transresistance_ohm": 0.1}),
        resistor("RM", "m", "gnd", 1000.0),
    ];
    let cccs = vec![
        capacitor("CL", "c", "k", 1e-3),
        json!({"type": "cccs", "name": "F", "sense": ["k", "gnd"], "output": ["m", "gnd"],
            "gain_a_per_a": 1e-3}),
        resistor("RM", "m", "gnd", 1000.0),
    ];
    let vcvs = vec![
        capacitor("CD", "c", "k", 1e-6),
        resistor("RD", "k", "gnd", 1e4),
        json!({"type": "vcvs", "name": "A", "control": ["k", "gnd"], "output": ["m", "gnd"],
            "gain_v_per_v": 1.0}),
        resistor("RM", "m", "gnd", 1000.0),
    ];
    for (what, more) in [("ccvs", &ccvs), ("cccs", &cccs), ("vcvs", &vcvs)] {
        for h in [1e-6, 1e-5, 5e-5] {
            for method in METHODS {
                let mut m = model(h, 0.01, bus(more.clone()));
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                assert!(
                    !r.codes().contains(&"W220"),
                    "{what}, {h} s, {method}: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
    // What does depart is reported: a capacitor charged to `volts` behind 1
    // ohm, which the steady state leaves out, at the output of the cccs.
    let excluded = |volts: f64| {
        let mut r = resistor("RX", "m", "z", 1.0);
        r["initialization"] = "exclude".into();
        let mut c = capacitor("CX", "z", "gnd", 1e-3);
        c["initial_voltage_v"] = volts.into();
        c["initialization"] = "exclude".into();
        [r, c]
    };
    for (volts, reported) in [(0.0, false), (0.01, true), (1.0, true)] {
        for method in METHODS {
            let mut components = bus(cccs.clone());
            components.extend(excluded(volts));
            let mut m = model(1e-5, 0.01, components);
            m["simulation"]["method"] = method.into();
            let r = run(&m);
            assert_eq!(
                r.codes().contains(&"W220"),
                reported,
                "{volts} V, {method}: {:?}",
                r.stats.initialization
            );
        }
    }
}

#[test]
fn what_a_source_reads_beside_a_large_value_departs_by_its_own_output() {
    // A source that reads a small value beside a large one: 10 V across 0.1
    // ohm of a 500 kV line, or 10 mA beside the 2 kA of a reactor. Its output
    // (about 10 V) is compared with itself, not with what its gain would give
    // from the 500 kV or the 2 kA: a departure of 0.3 % of the output is
    // reported.
    let line = vec![
        dc_source("E", "s", "gnd", 500e3),
        resistor("RS", "s", "a", 0.1),
        inductor("LS", "a", "b", 1e-2),
        resistor("RL", "b", "gnd", 5000.0),
        json!({"type": "vcvs", "name": "A", "control": ["s", "a"], "output": ["m", "gnd"],
            "gain_v_per_v": 1.0}),
    ];
    let reactor = vec![
        dc_source("E", "s", "gnd", 400.0),
        inductor("L1", "s", "a", 1e-3),
        resistor("RL", "a", "gnd", 0.2),
        resistor("R2", "s", "bb", 4e4),
        json!({"type": "ccvs", "name": "H", "sense": ["bb", "gnd"], "output": ["m", "gnd"],
            "transresistance_ohm": 1000.0}),
    ];
    // The output: 10 ohm and 1 kohm, and a capacitor that the steady state
    // leaves out behind 1 ohm, charged `rel` above the dc voltage of the output.
    let output = |volts: f64, rel: Option<f64>| {
        let mut c = vec![
            resistor("ROUT", "m", "o", 10.0),
            resistor("RO", "o", "gnd", 1000.0),
        ];
        if let Some(rel) = rel {
            let mut r = resistor("RX", "o", "z", 1.0);
            r["initialization"] = "exclude".into();
            let mut x = json!({"type": "capacitor", "name": "CX", "nodes": ["z", "gnd"],
                "capacitance_f": 1e-3});
            x["initial_voltage_v"] = (volts * (1.0 + rel)).into();
            x["initialization"] = "exclude".into();
            c.extend([r, x]);
        }
        c
    };
    // The dc voltage at o: 10 V (500e3 * 0.1 / 5000.1, or 10 mA * 1 kohm)
    // across 10 ohm and 1 kohm.
    let line_volts = 500e3 * 0.1 / 5000.1 * 1000.0 / 1010.0;
    let reactor_volts = 400.0 / 4e4 * 1000.0 * 1000.0 / 1010.0;
    for (what, read, volts) in [
        ("vcvs", &line, line_volts),
        ("ccvs", &reactor, reactor_volts),
    ] {
        for (rel, reported) in [(None, false), (Some(3e-3), true), (Some(3e-2), true)] {
            for method in METHODS {
                let mut components = read.clone();
                components.extend(output(volts, rel));
                let mut m = model(1e-5, 0.01, components);
                m["simulation"]["method"] = method.into();
                let r = run(&m);
                assert_eq!(
                    r.codes().contains(&"W220"),
                    reported,
                    "{what}, {rel:?}, {method}: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
}

/// Random dc circuits with dependent sources whose loops through the output
/// of a `vcvs` or `ccvs` have their currents decided by sense ports: each
/// with its values at t = 0 and its warnings in v0.27.0, where the matrix
/// decided them alone (the same in 6 orders with both solvers, and the run
/// stays there). The flux linkage 0 of those loops made them E206.
const DEPENDENT_LOOPS: &str = include_str!("data/dc_dependent_loops.json");

#[test]
fn loops_whose_currents_sense_ports_decide_keep_them() {
    let cases: Vec<Value> = serde_json::from_str(DEPENDENT_LOOPS).expect("the data are JSON");
    assert_eq!(cases.len(), 53);
    for case in &cases {
        let seed = &case["seed"];
        let values = case["values"].as_object().expect("values");
        let scale = values
            .values()
            .fold(1.0_f64, |m, v| m.max(v.as_f64().expect("a number").abs()));
        // Those of the run; the data have those of the validation too (W144).
        let warnings: Vec<&str> = (case["warnings"].as_array().expect("warnings").iter())
            .map(|w| w.as_str().expect("a code"))
            .filter(|w| *w >= "W200")
            .collect();
        let components = case["model"]["components"].as_array().expect("components");
        let reversed: Vec<Value> = components.iter().rev().cloned().collect();
        for (k, order) in [components.clone(), reversed].into_iter().enumerate() {
            for (j, solver) in ["dense", "sparse"].into_iter().enumerate() {
                let mut m = case["model"].clone();
                m["components"] = Value::Array(order.clone());
                m["simulation"]["linear_solver"] = solver.into();
                m["simulation"]["method"] = METHODS[(k + j) % 2].into();
                let r = match try_run(&m) {
                    Ok(r) => r,
                    Err(e) => panic!("seed {seed}, {solver}: {:?}", e.to_diagnostic()),
                };
                for (name, v) in values {
                    let (x, v) = (r.first(name), v.as_f64().expect("a number"));
                    assert!(
                        (x - v).abs() <= 1e-6 * scale,
                        "seed {seed}, order {k}, {solver}: {name} {x} {v}"
                    );
                }
                let mut codes = r.codes();
                codes.sort_unstable();
                codes.dedup();
                assert_eq!(codes, warnings, "seed {seed}");
            }
        }
    }
}

// A chain of dependent sources whose later stage reads a current. A current that the scale of
// the stage before drives through the resistances at the sense port is what the rounding of
// the set can carry, so the rounding is no departure; what departs must still be reported.

fn chain_model(h: f64, method: &str, components: Vec<Value>) -> Value {
    json!({"format": "openkeito-model", "version": "0.16",
        "simulation": {"time_step_s": h, "end_time_s": 0.01, "method": method,
                       "initialization": "steady_state"},
        "components": components})
}

/// A bus of 1500 V, 0.05 ohm, 1 mH and 15 ohm.
fn chain_bus() -> Vec<Value> {
    vec![
        dc_source("E", "s", "gnd", 1500.0),
        resistor("RS", "s", "b", 0.05),
        inductor("LS", "b", "c", 1e-3),
        resistor("RL", "c", "gnd", 15.0),
    ]
}

/// A dependent source of `kind` reading `read` (a node: its voltage to gnd, or the sense node
/// of a port to gnd) and driving `out`.
fn chain_source(kind: &str, name: &str, read: &str, out: &str, gain: f64) -> Value {
    match kind {
        "vcvs" => {
            json!({"type": "vcvs", "name": name, "control": [read, "gnd"], "output": [out, "gnd"], "gain_v_per_v": gain})
        }
        "vccs" => {
            json!({"type": "vccs", "name": name, "control": [read, "gnd"], "output": [out, "gnd"], "transconductance_s": gain})
        }
        "ccvs" => {
            json!({"type": "ccvs", "name": name, "sense": [read, "gnd"], "output": [out, "gnd"], "transresistance_ohm": gain})
        }
        _ => {
            json!({"type": "cccs", "name": name, "sense": [read, "gnd"], "output": [out, "gnd"], "gain_a_per_a": gain})
        }
    }
}

/// Stage 1 reads the bus (a capacitor to a resistor for a voltage, in series for a current);
/// stage k > 1 reads the output node of the stage before (a current through `link` ohm).
fn source_chain(kinds: &[&str], link: f64) -> Vec<Value> {
    let reads_current = |k: &str| k == "ccvs" || k == "cccs";
    let first = |k: &str| match k {
        "vcvs" => 1.0,
        "vccs" => 1e-3,
        "ccvs" => 0.1,
        _ => 1e-3,
    };
    let later = |k: &str| match k {
        "vcvs" => 100.0,
        "vccs" => 1e-2,
        "ccvs" => 100.0,
        _ => 1.0,
    };
    let mut c = chain_bus();
    for (i, kind) in kinds.iter().enumerate() {
        let out = format!("m{}", i + 1);
        let gain = if i == 0 { first(kind) } else { later(kind) };
        if i == 0 && reads_current(kind) {
            c.extend([
                capacitor("CL", "c", "k1", 1e-3),
                chain_source(kind, "S1", "k1", &out, gain),
            ]);
        } else if i == 0 {
            c.extend([
                capacitor("CD", "c", "k1", 1e-6),
                resistor("RD", "k1", "gnd", 1e4),
                chain_source(kind, "S1", "k1", &out, gain),
            ]);
        } else if reads_current(kind) {
            let (prev, k) = (format!("m{i}"), format!("k{}", i + 1));
            c.extend([
                resistor(&format!("RK{}", i + 1), &prev, &k, link),
                chain_source(kind, &format!("S{}", i + 1), &k, &out, gain),
            ]);
        } else {
            c.push(chain_source(
                kind,
                &format!("S{}", i + 1),
                &format!("m{i}"),
                &out,
                gain,
            ));
        }
        c.push(resistor(&format!("RM{}", i + 1), &out, "gnd", 1000.0));
    }
    c
}

#[test]
fn a_stage_that_reads_a_current_behind_another_stage_adds_no_departure() {
    let kinds = ["vcvs", "vccs", "ccvs", "cccs"];
    for first in kinds {
        for second in kinds {
            for link in [1.0, 1000.0] {
                for h in [1e-6, 1e-5, 5e-5] {
                    for method in METHODS {
                        let r = run(&chain_model(
                            h,
                            method,
                            source_chain(&[first, second], link),
                        ));
                        assert!(
                            !r.codes().contains(&"W220"),
                            "{first} -> {second} ({link} ohm), {h} s, {method}: {:?}",
                            r.stats.initialization
                        );
                    }
                }
            }
        }
    }
    // Three stages, every combination.
    for a in kinds {
        for b in kinds {
            for c in kinds {
                let r = run(&chain_model(1e-5, "2s-dirk", source_chain(&[a, b, c], 1.0)));
                assert!(
                    !r.codes().contains(&"W220"),
                    "{a} -> {b} -> {c}: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
}

/// A reactor of 2 kA with a tap of 10 mA read by a `ccvs` of 1 kohm (10 V), a link and a `cccs`
/// of gain 1 into 1 kohm: the dc voltage of the last output is 10 V (1e4 V behind 1 ohm). A
/// capacitor that the steady state leaves out, charged `rel` above it, behind 1 ohm. `small`
/// is a resistor to gnd at a node (1 mohm at `m1`, in the set of the sense port but not at it).
fn reactor_chain(link: f64, rel: Option<f64>, small: Option<(&str, f64)>) -> Vec<Value> {
    let mut c = vec![
        dc_source("E", "s", "gnd", 400.0),
        inductor("L1", "s", "a", 1e-3),
        resistor("RL", "a", "gnd", 0.2),
        resistor("R2", "s", "bb", 4e4),
        json!({"type": "ccvs", "name": "H", "sense": ["bb", "gnd"], "output": ["m1", "gnd"], "transresistance_ohm": 1000.0}),
        resistor("RLK", "m1", "k2", link),
        json!({"type": "cccs", "name": "F", "sense": ["k2", "gnd"], "output": ["gnd", "o"], "gain_a_per_a": 1.0}),
        resistor("RO", "o", "gnd", 1000.0),
    ];
    if let Some((node, ohm)) = small {
        c.push(resistor("RSMALL", node, "gnd", ohm));
    }
    if let Some(rel) = rel {
        let dc = if link == 1.0 { 1e4 } else { 10.0 };
        let mut rx = resistor("RX", "o", "z", 1.0);
        rx["initialization"] = "exclude".into();
        let mut cx = capacitor("CX", "z", "gnd", 1e-3);
        cx["initial_voltage_v"] = (dc * (1.0 + rel)).into();
        cx["initialization"] = "exclude".into();
        c.extend([rx, cx]);
    }
    c
}

#[test]
fn a_departure_behind_a_stage_that_reads_a_current_is_still_reported() {
    for link in [1.0, 1000.0] {
        for (rel, reported) in [
            (None, false),
            (Some(3e-3), true),
            (Some(3e-2), true),
            (Some(0.3), true),
        ] {
            for method in METHODS {
                // A small resistance at `m1` (in the set, not at the sense port) must not
                // raise the scale: the largest conductance of the set would hide every one.
                for small in [None, Some(("m1", 1e-3))] {
                    let r = run(&chain_model(1e-5, method, reactor_chain(link, rel, small)));
                    assert_eq!(
                        r.codes().contains(&"W220"),
                        reported,
                        "link {link}, {rel:?}, {method}, {small:?}: {:?}",
                        r.stats.initialization
                    );
                }
            }
        }
    }
}

/// The reactor of `reactor_chain` with the sense port floating in series: `m1 -1 ohm- x`, the
/// port from `x` to `y` (or from `y` to `x`), `y -1 mohm- gnd`. The current of the port is that
/// of both sides, so the 1 mohm side must not set the scale. `rel` as in `reactor_chain`.
fn series_port_chain(reversed: bool, dc: f64, rel: Option<f64>) -> Vec<Value> {
    let sense = if reversed { ["y", "x"] } else { ["x", "y"] };
    let mut c = vec![
        dc_source("E", "s", "gnd", 400.0),
        inductor("L1", "s", "a", 1e-3),
        resistor("RL", "a", "gnd", 0.2),
        resistor("R2", "s", "bb", 4e4),
        json!({"type": "ccvs", "name": "H", "sense": ["bb", "gnd"], "output": ["m1", "gnd"], "transresistance_ohm": 1000.0}),
        resistor("RLK", "m1", "x", 1.0),
        resistor("RY", "y", "gnd", 1e-3),
        json!({"type": "cccs", "name": "F", "sense": sense, "output": ["gnd", "o"], "gain_a_per_a": if reversed { -1e-3 } else { 1e-3 }}),
        resistor("RO", "o", "gnd", 1000.0),
    ];
    if let Some(rel) = rel {
        let mut rx = resistor("RX", "o", "z", 1.0);
        rx["initialization"] = "exclude".into();
        let mut cx = capacitor("CX", "z", "gnd", 1e-3);
        cx["initial_voltage_v"] = (dc * (1.0 + rel)).into();
        cx["initialization"] = "exclude".into();
        c.extend([rx, cx]);
    }
    c
}

#[test]
fn a_departure_behind_a_floating_sense_port_is_still_reported() {
    for reversed in [false, true] {
        for method in METHODS {
            let base = run(&chain_model(
                1e-5,
                method,
                series_port_chain(reversed, 0.0, None),
            ));
            assert!(!base.codes().contains(&"W220"), "{reversed}, {method}");
            let dc = base.first("V(o)");
            assert!(dc > 9.0 && dc < 11.0, "{reversed}, {method}: {dc}");
            for (rel, reported) in [(3e-3, true), (3e-2, true), (0.3, true)] {
                let r = run(&chain_model(
                    1e-5,
                    method,
                    series_port_chain(reversed, dc, Some(rel)),
                ));
                assert_eq!(
                    r.codes().contains(&"W220"),
                    reported,
                    "reversed {reversed}, {rel}, {method}: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
}

#[test]
fn a_chain_in_the_reverse_order_of_its_components_adds_no_departure() {
    let kinds = ["vcvs", "vccs", "ccvs", "cccs"];
    for a in kinds {
        for b in kinds {
            for c in kinds {
                let mut components = source_chain(&[a, b, c], 1.0);
                components.reverse();
                let r = run(&chain_model(1e-5, "2s-dirk", components));
                assert!(
                    !r.codes().contains(&"W220"),
                    "{a} -> {b} -> {c} reversed: {:?}",
                    r.stats.initialization
                );
            }
        }
    }
}
