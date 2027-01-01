//! From which steady state of a dc grid with converters a run starts (ADR
//! 0045, #439). Constant powers have steady states at several voltages: the
//! start that the iteration from the rated voltages finds stays, with a warning
//! where it does not last or is far too high, and where that iteration finds
//! none (E206) a second search takes one that lasts.

mod common;

use common::{run_model as run, try_run, Run};
use serde_json::{json, Value};

const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn first(r: &Run, node: &str) -> f64 {
    r.rows[0][r.col(&format!("V({node})"))]
}

fn codes(r: &Run) -> Vec<&str> {
    r.stats.warnings.iter().map(|d| d.code).collect()
}

fn error_code(m: &Value) -> &'static str {
    let error = try_run(m).err().expect("an error");
    error.to_diagnostic().code
}

fn dc_source(name: &str, a: &str, b: &str, volts: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, b],
        "waveform": {"type": "dc", "value": volts}})
}

fn resistor(name: &str, a: &str, b: &str, ohms: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms})
}

fn capacitor(name: &str, a: &str, b: &str, farads: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": farads})
}

fn table(name: &str, a: &str, b: &str, volts: &[f64], amperes: &[f64]) -> Value {
    json!({"type": "nonlinear_resistor", "name": name, "nodes": [a, b],
        "characteristic": {"type": "table", "symmetric": true,
            "voltage_v": volts, "current_a": amperes}})
}

/// A dc grid: diodes of 1 mohm and 1 Mohm, and converters of (node, node of
/// the negative pole, power in MW, rated dc voltage in kV).
#[derive(Clone)]
struct Grid<'a> {
    sources: &'a [(&'a str, f64)],
    currents: &'a [(&'a str, f64)],
    resistors: &'a [(&'a str, &'a str, f64)],
    diodes: &'a [(&'a str, &'a str)],
    converters: &'a [(&'a str, &'a str, f64, f64)],
    /// At each converter, in farad.
    capacitance: f64,
    end_s: f64,
    others: Vec<Value>,
}

const GRID: Grid = Grid {
    sources: &[],
    currents: &[],
    resistors: &[],
    diodes: &[],
    converters: &[],
    capacitance: 1e-4,
    end_s: 1e-4,
    others: Vec::new(),
};

/// The rating of a converter of `mw` in MVA.
fn rating(mw: f64) -> f64 {
    1.3 * mw.abs()
}

/// The power in watt that a converter of `mw` draws from its dc side: with the
/// loss in the 0.005 per unit of its reactor.
fn drawn(mw: f64) -> f64 {
    1e6 * (mw + 0.005 * mw * mw / rating(mw))
}

/// The inverse of `drawn`.
fn power_mw(watts: f64) -> f64 {
    watts * 1e-6 / (1.0 + watts.signum() * 0.005 / 1.3)
}

impl Grid<'_> {
    fn model(&self) -> Value {
        let mut c = self.others.clone();
        for (k, &(a, v)) in self.sources.iter().enumerate() {
            c.push(dc_source(&format!("V{k}"), a, "gnd", v));
        }
        for (k, &(a, i)) in self.currents.iter().enumerate() {
            c.push(
                json!({"type": "current_source", "name": format!("J{k}"), "nodes": ["gnd", a],
                "waveform": {"type": "dc", "value": i}}),
            );
        }
        for (k, &(a, b, r)) in self.resistors.iter().enumerate() {
            c.push(resistor(&format!("R{k}"), a, b, r));
        }
        for (k, &(a, b)) in self.diodes.iter().enumerate() {
            c.push(
                json!({"type": "diode", "name": format!("D{k}"), "nodes": [a, b],
                "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
            );
        }
        let mut nodes = Vec::new();
        for (k, &(a, b, mw, kv)) in self.converters.iter().enumerate() {
            let (bus, ac) = (format!("b{k}"), kv / 2.0);
            c.push(
                json!({"type": "three_phase_source", "name": format!("G{k}"), "bus": bus,
                "line_voltage_rms_v": ac * 1e3, "frequency_hz": 50.0}),
            );
            c.push(
                json!({"type": "grid_following_converter", "name": format!("P{k}"), "bus": bus,
                "rated_power_mva": rating(mw), "rated_voltage_kv": ac,
                "rated_frequency_hz": 50.0, "dc_voltage_kv": kv, "modulation_limit": 1.155,
                "dc_nodes": [a, b], "reference": {"type": "power", "active_power_mw": mw}}),
            );
            c.push(capacitor(&format!("C{k}"), a, b, self.capacitance));
            nodes.extend([a, b]);
        }
        for e in &self.others {
            let of = e["nodes"].as_array().into_iter().flatten();
            nodes.extend(of.filter_map(Value::as_str));
        }
        nodes.sort_unstable();
        nodes.dedup();
        let outputs: Vec<Value> = (nodes.iter().filter(|&&n| n != "gnd"))
            .map(|n| json!({"type": "node_voltage", "node": n}))
            .collect();
        json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": self.end_s,
                "initialization": "steady_state"},
            "components": c, "outputs": outputs})
    }

    /// The second search finds the start, with these voltages of the
    /// converters to gnd, whatever the method, the solver and the order of the
    /// components; its warning is the only one.
    fn searched(&self, expected: &[f64]) {
        for method in METHODS {
            for (solver, reversed) in [("dense", false), ("sparse", false), ("dense", true)] {
                let mut m = self.model();
                m["simulation"]["method"] = method.into();
                m["simulation"]["linear_solver"] = solver.into();
                if reversed {
                    m["components"].as_array_mut().unwrap().reverse();
                }
                let r = run(&m);
                for ((a, ..), v) in self.converters.iter().zip(expected) {
                    let x = first(&r, a);
                    let what = format!("{method} {solver} {reversed} V({a})");
                    assert!((x - v).abs() < 2e-6 * v, "{what}: {x} {v}");
                }
                assert_eq!(codes(&r), ["W228"], "{method} {solver} {reversed}");
            }
        }
    }
}

// Starts that stay ------------------------------------------------------------

/// A link of two converters: P1 feeds d1, which it holds at the rated voltage,
/// with a resistance of `bleeder` across it, and P2 takes `watts` at d2 behind
/// a cable of `cable`. Without a source of voltage: at constant powers a second
/// steady state lies above, and this one leaves by itself, but slowly.
fn link(volts: f64, watts: f64, cable: f64, bleeder: f64, end_s: f64) -> Run {
    let mw = power_mw(watts);
    let taken = drawn(mw);
    let current = (volts - (volts * volts - 4.0 * cable * taken).sqrt()) / (2.0 * cable);
    let fed = volts * current + volts * volts / bleeder;
    let resistors = [("d1", "d2", cable), ("d1", "gnd", bleeder)];
    let converters = [
        ("d1", "gnd", power_mw(-fed), volts * 1e-3),
        ("d2", "gnd", mw, volts * 1e-3),
    ];
    let grid = Grid {
        resistors: &resistors,
        converters: &converters,
        // 20 ms of the power in each capacitor.
        capacitance: 2.0 * 0.02 * watts / (volts * volts),
        end_s,
        ..GRID
    };
    let mut m = grid.model();
    m["simulation"]["time_step_s"] = 1e-4.into();
    run(&m)
}

#[test]
fn a_link_that_a_converter_holds_starts_at_its_rated_voltage() {
    // Its other steady state is at 1.564, 1.139, 1.881 and 1.798 times that
    // voltage: a start there would be far from the operating point.
    for (volts, watts, cable, bleeder) in [
        (380.0, 5e4, 0.02, 1e3),
        (750.0, 2e5, 0.02, 500.0),
        (320e3, 3e8, 4.0, 1e5),
        (500e3, 2e8, 5.0, 1e6),
    ] {
        let r = link(volts, watts, cable, bleeder, 1.0);
        let x = first(&r, "d1");
        assert!((x - volts).abs() < 1e-9 * volts, "{volts}: {x}");
        // A disturbance needs 40 s and more to grow by a factor of e.
        assert!(codes(&r).is_empty(), "{volts}: {:?}", codes(&r));
        let end = r.rows.last().unwrap()[r.col("V(d1)")];
        assert!((end - volts).abs() < 1e-3 * volts, "{volts}: {end}");
    }
}

/// The time of W299, and the number of its digits that the text gives.
fn time_of_w299(r: &Run) -> Option<f64> {
    let w = r.stats.warnings.iter().find(|w| w.code == "W299")?;
    let (_, rest) = w.message.split_once("in about ").unwrap();
    Some(rest.split_once(" s").unwrap().0.parse().unwrap())
}

/// 128 A into 10 kohm, and a converter that draws its power at 12 kV or so.
fn on_a_current(end_s: f64, others: Vec<Value>) -> Grid<'static> {
    Grid {
        currents: &[("dc", 128.0)],
        resistors: &[("dc", "gnd", 1e4)],
        converters: &[("dc", "gnd", 1.5, 12.0)],
        end_s,
        others,
        ..GRID
    }
}

/// The time constant with which its voltage leaves: C / (P/V^2 - 1/R).
fn leaves_in(r: &Run, farads: f64) -> f64 {
    farads / (drawn(1.5) / first(r, "dc").powi(2) - 1e-4)
}

#[test]
fn a_start_that_leaves_within_the_run_is_reported_with_its_time() {
    let short = run(&on_a_current(1e-3, Vec::new()).model());
    let long = run(&on_a_current(0.06, Vec::new()).model());
    // The start does not depend on the length of the run, only the warning.
    assert_eq!(short.rows[0], long.rows[0]);
    assert!(!codes(&short).contains(&"W299"), "{:?}", codes(&short));
    let (time, exact) = (time_of_w299(&long).unwrap(), leaves_in(&long, 1e-4));
    assert!((time / exact - 1.0).abs() < 0.02, "{time} {exact}");
    // It is what the run does, once the start of the controls is behind it.
    let k = long.col("V(dc)");
    let d = |t: f64| (long.rows[(t / 1e-5).round() as usize][k] - long.rows[0][k]).abs();
    let grows = 0.02 / (d(0.05) / d(0.03)).ln();
    assert!((grows / exact - 1.0).abs() < 0.05, "{grows} {exact}");
}

#[test]
fn a_start_that_leaves_faster_than_a_step_has_no_time() {
    let grid = Grid {
        capacitance: 1e-8,
        ..on_a_current(1e-4, Vec::new())
    };
    let r = run(&grid.model());
    assert!(leaves_in(&r, 1e-8) < 1e-6);
    let w = r.stats.warnings.iter().find(|w| w.code == "W299").unwrap();
    let text = "grows by a factor of e in less than a time step, and the run is 1.00e-4 s long";
    assert!(w.message.contains(text), "{}", w.message);
}

#[test]
fn the_time_counts_the_capacitors_that_only_others_join() {
    // Two in series beside that of the converter, their node held by nothing
    // else: 1e-4 + 1e-4 F.
    let others = vec![
        capacitor("Ca", "dc", "m", 2e-4),
        capacitor("Cb", "m", "gnd", 2e-4),
    ];
    let r = run(&on_a_current(0.03, others).model());
    let (time, exact) = (time_of_w299(&r).unwrap(), leaves_in(&r, 2e-4));
    assert!((time / exact - 1.0).abs() < 0.02, "{time} {exact}");
}

#[test]
fn the_time_is_that_of_a_grid_without_a_ground() {
    // The same between two poles, each with an insulation and a capacitor to
    // gnd, or with the capacitors alone (an island). Those of 200 and
    // 300 uF are 120 uF in series, beside the 100 uF.
    for insulation in [Some(1e6), Some(1e15), None] {
        let mut others = vec![
            json!({"type": "current_source", "name": "J", "nodes": ["n", "dc"],
                "waveform": {"type": "dc", "value": 128.0}}),
            resistor("R", "dc", "n", 1e4),
            capacitor("Cp", "dc", "gnd", 2e-4),
            capacitor("Cn", "n", "gnd", 3e-4),
        ];
        for pole in ["dc", "n"] {
            others.extend(insulation.map(|r| resistor(&format!("I{pole}"), pole, "gnd", r)));
        }
        let grid = Grid {
            converters: &[("dc", "n", 1.5, 12.0)],
            end_s: 0.06,
            others,
            ..GRID
        };
        let r = run(&grid.model());
        let v = first(&r, "dc") - first(&r, "n");
        let leak = 1e-4 + insulation.map_or(0.0, |r| 0.5 / r);
        let exact = 2.2e-4 / (drawn(1.5) / (v * v) - leak);
        let time = time_of_w299(&r).unwrap();
        assert!(
            (time / exact - 1.0).abs() < 0.02,
            "{insulation:?} {time} {exact}"
        );
    }
}

#[test]
fn the_time_is_that_of_a_grid_that_nothing_discharges() {
    // V = P / I, and only the capacitor carries the difference: C V^2 / P.
    let mut grid = on_a_current(0.03, Vec::new());
    grid.resistors = &[];
    let r = run(&grid.model());
    let v = first(&r, "dc");
    assert!((v * 128.0 / drawn(1.5) - 1.0).abs() < 1e-9, "{v}");
    let (time, exact) = (time_of_w299(&r).unwrap(), 1e-4 * v * v / drawn(1.5));
    assert!((time / exact - 1.0).abs() < 0.02, "{time} {exact}");
}

#[test]
fn a_start_too_high_is_judged_with_its_own_segments_all_the_same() {
    // Four times the rated 4 kV, on the flat second segment of a load.
    // The look at what the sources alone give, 0 V, leaves it on its first.
    let grid = Grid {
        resistors: &[],
        converters: &[("dc", "gnd", 1.5, 4.0)],
        others: vec![table("N", "dc", "gnd", &[5e3, 20e3], &[40.0, 41.5])],
        ..on_a_current(0.03, Vec::new())
    };
    let r = run(&grid.model());
    assert!(codes(&r).contains(&"W298"), "{:?}", codes(&r));
    let (time, exact) = (time_of_w299(&r).unwrap(), leaves_in(&r, 1e-4));
    assert!((time / exact - 1.0).abs() < 0.02, "{time} {exact}");
}

#[test]
fn a_start_at_the_edge_of_what_the_source_gives_is_judged_by_both_sides() {
    // E behind R gives P at V = E/2 + sqrt(E^2/4 - P R), which lasts, however
    // near P is to E^2/(4R).
    let resistors = [("e", "dc", 5.0)];
    let volts = (4.0 * 5.0 * drawn(1.5) * 1.001).sqrt();
    let sources = [("e", volts)];
    let grid = Grid {
        sources: &sources,
        resistors: &resistors,
        converters: &[("dc", "gnd", 1.5, 6.0)],
        end_s: 0.05,
        ..GRID
    };
    let r = run(&grid.model());
    let exact = volts / 2.0 * (1.0 + (1.0 - 1.0 / 1.001_f64).sqrt());
    assert!((first(&r, "dc") / exact - 1.0).abs() < 1e-9);
    assert!(!codes(&r).contains(&"W299"), "{:?}", codes(&r));
}

#[test]
fn a_start_far_above_the_range_is_reported() {
    // A train gives back 0.7 MW to a feeder whose rectifier takes none: only
    // 100 ohm are left, V = sqrt(P R).
    let grid = Grid {
        sources: &[("e", 1550.0)],
        resistors: &[("e", "x", 0.03), ("dc", "gnd", 100.0)],
        diodes: &[("x", "dc")],
        converters: &[("dc", "gnd", -0.7, 1.5)],
        ..GRID
    };
    let r = run(&grid.model());
    let v = (-drawn(-0.7) * 100.0).sqrt();
    assert!(
        (first(&r, "dc") / v - 1.0).abs() < 1e-4,
        "{}",
        first(&r, "dc")
    );
    assert!(codes(&r).contains(&"W298"), "{:?}", codes(&r));
}

#[test]
fn a_source_above_twice_the_rated_voltage_is_no_reason_to_warn() {
    // 12.5 kV at a converter rated for 5 kV: V = E/2 + sqrt(E^2/4 - P R).
    let grid = Grid {
        sources: &[("e", 12.5e3)],
        resistors: &[("e", "dc", 1.0)],
        converters: &[("dc", "gnd", 1.5, 5.0)],
        ..GRID
    };
    let r = run(&grid.model());
    let exact = 6.25e3 + (6.25e3_f64.powi(2) - drawn(1.5)).sqrt();
    assert!((first(&r, "dc") / exact - 1.0).abs() < 1e-9);
    assert!(codes(&r).is_empty(), "{:?}", codes(&r));
}

#[test]
fn a_start_that_does_not_last_stays_where_another_would() {
    // At 348 V the battery carries the load with the array, at 410 V the array
    // alone: both last. The run starts at 376 V, between them, and says so.
    let grid = |end_s| Grid {
        sources: &[("b", 353.0)],
        currents: &[("s", 14.2)],
        resistors: &[
            ("s", "y", 0.161),
            ("y", "dc", 0.001),
            ("b", "x", 1.66),
            ("dc", "l", 0.238),
        ],
        diodes: &[("x", "dc")],
        converters: &[("l", "gnd", 0.005, 0.42)],
        end_s,
        others: vec![
            table(
                "Ns",
                "s",
                "gnd",
                &[409.0, 489.0, 518.0],
                &[0.921, 14.2, 32.6],
            ),
            table(
                "Nd",
                "dc",
                "gnd",
                &[692.0, 775.0, 865.0],
                &[1.04e-5, 0.274, 378.0],
            ),
        ],
        ..GRID
    };
    let [short, long] = [1e-4, 0.1].map(|end_s| run(&grid(end_s).model()));
    assert_eq!(short.rows[0], long.rows[0]);
    let x = first(&long, "l");
    assert!((x / 376.2334 - 1.0).abs() < 1e-6, "{x}");
    assert_eq!(codes(&short), Vec::<&str>::new());
    assert!(codes(&long).contains(&"W299"), "{:?}", codes(&long));
}

// The second search -----------------------------------------------------------
//
// The iteration from the rated voltages ends nowhere in these circuits. The
// expected voltages are those of an enumeration of all steady states of the
// circuit, one linear system for each choice of segments.

/// An array of 1.1 kV with a converter of 31 kW.
fn array(others: Vec<Value>) -> Grid<'static> {
    let mut all = vec![table(
        "Na",
        "a",
        "gnd",
        &[880.0, 1008.0, 1101.0, 1159.0, 1333.0],
        &[4.6, 15.3, 38.6, 69.6, 417.0],
    )];
    all.extend(others);
    Grid {
        currents: &[("a", 68.6)],
        resistors: &[("a", "dc", 0.02)],
        converters: &[("dc", "gnd", 0.0313, 0.974)],
        others: all,
        ..GRID
    }
}
const ARRAY: f64 = 1103.27583;

#[test]
fn an_array_that_gives_its_voltage_by_its_characteristic_starts() {
    array(Vec::new()).searched(&[ARRAY]);
}

#[test]
fn a_grid_that_a_converter_alone_feeds_rises_from_0() {
    // 50 kW into 10 ohm beside the array: 0 V without the power.
    let mut grid = array(Vec::new());
    grid.resistors = &[("a", "dc", 0.02), ("f", "gnd", 10.0)];
    grid.converters = &[("dc", "gnd", 0.0313, 0.974), ("f", "gnd", -0.05, 0.75)];
    grid.searched(&[ARRAY, (-drawn(-0.05) * 10.0).sqrt()]);
}

#[test]
fn the_powers_rise_together_where_the_sources_cannot_carry_the_first_ones() {
    // 1500 V behind 18 ohm give 31 kW at most, less than dc takes; d2 feeds
    // 44 kW, and the diode of the source blocks.
    Grid {
        sources: &[("e", 1500.0)],
        resistors: &[
            ("e", "x", 18.06),
            ("dc", "d2", 4.711),
            ("dc", "gnd", 1129.0),
        ],
        diodes: &[("x", "dc")],
        converters: &[("dc", "gnd", 0.03805, 1.5), ("d2", "gnd", -0.0439, 1.5)],
        ..GRID
    }
    .searched(&[1965.40157, 2065.16016]);
}

#[test]
fn a_battery_behind_a_diode_leaves_the_load_to_the_array() {
    Grid {
        sources: &[("e", 398.8)],
        currents: &[("a", 1.665)],
        resistors: &[("a", "dc", 2.9), ("e", "b", 1.209)],
        diodes: &[("b", "dc")],
        converters: &[("dc", "gnd", 4.62e-4, 0.4466)],
        others: vec![table(
            "Na",
            "a",
            "gnd",
            &[549.0, 609.0, 636.0, 669.0, 770.0],
            &[0.121, 0.432, 0.787, 1.69, 17.3],
        )],
        ..GRID
    }
    .searched(&[639.4694]);
}

#[test]
fn a_step_that_fails_leaves_the_next_one_the_states_before_it() {
    // Two parts of an array in unlike light, each with a bypass diode, and a
    // converter that takes 95 % of what both can give.
    let volts = [
        49.05, 66.71, 74.56, 80.45, 85.35, 89.28, 93.2, 98.11, 104.0, 112.8,
    ];
    let shaded = [
        0.055214, 0.13996, 0.29954, 0.6035, 1.1426, 1.946, 3.3543, 6.6928, 15.458, 54.658,
    ];
    let lit = [
        0.096374, 0.2443, 0.52283, 1.0534, 1.9943, 3.3966, 5.8549, 11.682, 26.981, 95.405,
    ];
    let light = |name: &str, a: &str, b: &str, amperes: f64| {
        json!({"type": "current_source", "name": name, "nodes": [a, b],
            "waveform": {"type": "dc", "value": amperes}})
    };
    Grid {
        resistors: &[("top", "dc", 0.2991)],
        diodes: &[("mid", "top"), ("gnd", "mid")],
        converters: &[("dc", "gnd", 0.000976736, 0.1816)],
        capacitance: 7.321e-4,
        others: vec![
            light("Ja", "mid", "top", 6.59385),
            light("Jb", "gnd", "mid", 11.5094),
            table("Na", "top", "mid", &volts, &shaded),
            table("Nb", "mid", "gnd", &volts, &lit),
        ],
        ..GRID
    }
    .searched(&[175.800469]);
}

#[test]
fn diodes_across_an_array_do_not_keep_its_converters_from_starting() {
    // Without the powers they block, and so do those in front of the converters,
    // which conduct as soon as something is drawn.
    Grid {
        currents: &[("s", 6.72)],
        resistors: &[("s", "x", 0.215), ("dc", "y", 0.182), ("dc", "z", 0.0515)],
        diodes: &[
            ("x", "dc"),
            ("gnd", "dc"),
            ("gnd", "s"),
            ("y", "l"),
            ("z", "m"),
        ],
        converters: &[("l", "gnd", 7.42e-5, 0.048), ("m", "gnd", 7.42e-5, 0.048)],
        others: vec![
            table("Ns", "s", "gnd", &[43.5, 50.6, 53.7], &[0.637, 6.72, 25.6]),
            table(
                "Nd",
                "dc",
                "gnd",
                &[76.3, 85.5, 95.4],
                &[1.05e-5, 0.144, 242.0],
            ),
        ],
        ..GRID
    }
    .searched(&[45.81523, 46.02778]);
}

#[test]
fn beside_the_second_search_an_arrester_leaves_the_end_of_its_dead_band() {
    // The arrester carries nothing below 20 V, so neither does the insulation:
    // V(p) = 0 and V(n) = -15 V (#446).
    let r = array(vec![
        json!({"type": "current_source", "name": "Jn", "nodes": ["n", "p"],
            "waveform": {"type": "dc", "value": 5.05}}),
        table("load", "p", "n", &[10.0, 20.0], &[0.1, 10.0]),
        resistor("insulation", "p", "gnd", 1e12),
        table("arrester", "n", "gnd", &[20.0, 25.0], &[0.0, 1e3]),
        capacitor("Cp", "p", "gnd", 1e-8),
        capacitor("Cn", "n", "gnd", 1e-8),
    ]);
    r.searched(&[ARRAY]);
    let r = run(&r.model());
    assert!((first(&r, "n") + 15.0).abs() < 1e-9, "{}", first(&r, "n"));
}

#[test]
fn beside_the_second_search_the_insulation_holds_the_poles() {
    // V(p) / Rp = - V(m) / Rm, with 1500 V between them behind 10 uohm (#433).
    let g = array(vec![
        dc_source("E", "w", "m", 1500.0),
        resistor("Rw", "w", "p", 1e-5),
        resistor("Rl", "p", "m", 100.0),
        resistor("Ip", "p", "gnd", 1e12),
        resistor("Im", "m", "gnd", 3e12),
        capacitor("Cp", "p", "gnd", 1e-7),
        capacitor("Cm", "m", "gnd", 1e-7),
    ]);
    g.searched(&[ARRAY]);
    let r = run(&g.model());
    let exact = 0.25 * 1500.0 * 100.0 / (100.0 + 1e-5);
    assert!((first(&r, "p") - exact).abs() < 1e-5, "{}", first(&r, "p"));
}

#[test]
fn the_second_search_does_not_look_at_the_inductance_of_a_cable() {
    // 1000 V behind 1 ohm and 10 mH, 1 mF, and 200 kW: V (1000 - V) = 2e5 at
    // 723.6 V, where V^2/P = 2.6 ohm is above the 1 ohm. A limit: with the
    // inductance the start does not last, as R/L = 100 /s is below P/(C V^2) =
    // 382 /s. The hint says that nothing looks at that; that the run leaves is
    // not wanted, and not checked here.
    let volts = 500.0 + 5e4_f64.sqrt();
    let grid = Grid {
        sources: &[("e", 1000.0)],
        resistors: &[("e", "q", 1.0)],
        converters: &[("p", "gnd", power_mw(2e5), 0.4)],
        capacitance: 1e-3,
        others: vec![
            json!({"type": "inductor", "name": "L", "nodes": ["q", "p"], "inductance_h": 0.01}),
        ],
        ..GRID
    };
    grid.searched(&[volts]);
    let r = run(&grid.model());
    let hint = &r.stats.warnings[0].hint;
    for part in [
        "Without the inductances",
        "R/L < P/(C V^2)",
        "other steady states",
    ] {
        assert!(hint.contains(part), "{part}: {hint}");
    }
}

#[test]
fn without_a_state_that_lasts_the_run_does_not_start() {
    let stops = |grid: Grid| {
        for reversed in [false, true] {
            let mut m = grid.model();
            if reversed {
                m["components"].as_array_mut().unwrap().reverse();
            }
            assert_eq!(error_code(&m), "E206");
        }
    };
    // 60 kW from 1500 V behind 10 ohm, which give 56.25 kW at most.
    stops(Grid {
        sources: &[("e", 1500.0)],
        resistors: &[("e", "dc", 10.0)],
        converters: &[("dc", "gnd", 0.06, 1.5)],
        ..GRID
    });
    // Loads on both halves of a supply of 2 times 180 V: with all of the
    // powers there is a state, but it does not last.
    stops(Grid {
        resistors: &[
            ("ps", "gnd", 142.8),
            ("ns", "gnd", 142.8),
            ("ps", "p", 0.04816),
            ("ns", "n", 0.00294),
            ("p", "n", 120.6),
            ("ms", "m", 0.2137),
            ("p", "m", 103.1),
            ("a", "ps", 0.06493),
            ("b", "ms", 0.06493),
        ],
        converters: &[
            ("p", "n", -0.01321885, 0.3012),
            ("m", "n", 0.02084374, 0.1506),
            ("p", "m", 0.02790955, 0.1506),
            ("m", "n", 0.01866178, 0.1506),
        ],
        others: vec![
            dc_source("Ep", "a", "ms", 179.5),
            dc_source("En", "b", "ns", 179.5),
        ],
        ..GRID
    });
    // Trains that give back 0.06 MW more than they take, to rectifiers that
    // block: a state that lasts, but at 137 kV on a feeder of 750 V.
    stops(Grid {
        sources: &[("x0", 798.7), ("x1", 806.2)],
        resistors: &[
            ("x0", "y0", 0.0396),
            ("x1", "y1", 0.02669),
            ("s0", "t0", 0.01103),
            ("t0", "s1", 0.01009),
            ("s1", "t1", 0.03639),
        ],
        diodes: &[("y0", "s0"), ("y1", "s1")],
        converters: &[
            ("t0", "gnd", -0.6166744, 0.75),
            ("t1", "gnd", 0.5558242, 0.75),
        ],
        ..GRID
    });
}

#[test]
fn beside_a_dependent_source_there_is_no_second_search() {
    let others = vec![
        json!({"type": "vccs", "name": "G", "control": ["dc", "gnd"], "output": ["gnd", "w"],
            "transconductance_s": 1e-5}),
        resistor("Rw", "w", "gnd", 10.0),
    ];
    assert_eq!(error_code(&array(others).model()), "E206");
}
