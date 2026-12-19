//! The two-level bridge (`two_level_bridge`, format 0.16) is the twelve
//! elements of a bridge written by hand: a PWM inverter built with it gives
//! byte for byte the `result.csv` and `events.csv` of the same inverter
//! with the controlled switches, the diodes and the gate blocks written
//! out, in the order the bridge documents. This holds with switching
//! "grid" and "interpolated", with and without a dead time, with the lower
//! gates given or the complement, and in a circuit divided at a line
//! (`partitioning` "every_line", issue #51) on one thread and on two.

use openkeito_cli::{load_text, run_texts};
use serde_json::{json, Value};

const PHASES: [&str; 3] = ["a", "b", "c"];

/// What a case varies.
#[derive(Debug, Clone, Copy)]
struct Case {
    switching: &'static str,
    dead_time_s: Option<f64>,
    lower_gates: bool,
    /// The load lies behind a travelling-wave line and the circuit is
    /// divided there.
    line: bool,
    threads: usize,
}

/// The gate blocks of the model: a sine reference per phase and a carrier,
/// compared; the lower gates, when given, compare the other way.
fn gate_blocks(case: Case) -> Vec<Value> {
    let mut v = vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 2930.0, "minimum": -1.0, "maximum": 1.0}),
    ];
    for (k, ph) in PHASES.iter().enumerate() {
        v.push(json!({"type": "sine_wave", "name": format!("ref_{ph}"), "amplitude": 0.8, "frequency_hz": 50.0, "phase_deg": 90.0 - 120.0 * k as f64}));
        v.push(json!({"type": "comparator", "name": format!("g_{ph}"), "inputs": [format!("ref_{ph}"), "carrier"]}));
        if case.lower_gates {
            v.push(json!({"type": "comparator", "name": format!("gl_{ph}"), "inputs": ["carrier", format!("ref_{ph}")]}));
        }
    }
    v
}

/// The dc side (split, midpoint at gnd) and the load: a star of R-L to gnd
/// at the ac bus, or behind a line of 15 km.
fn circuit(case: Case) -> (Vec<Value>, Vec<Value>) {
    let mut before = vec![
        json!({"type": "voltage_source", "name": "EP", "nodes": ["dcp", "gnd"], "waveform": {"type": "dc", "value": 400.0}}),
        json!({"type": "voltage_source", "name": "EN", "nodes": ["gnd", "dcn"], "waveform": {"type": "dc", "value": 400.0}}),
    ];
    let mut after = Vec::new();
    let load_bus = if case.line { "far" } else { "ac" };
    if case.line {
        // The line is not the first component, so the bridge has its own part.
        before.push(json!({"type": "capacitor", "name": "CDC", "nodes": ["dcp", "dcn"], "capacitance_f": 1e-3}));
        after.push(json!({"type": "bergeron_line", "name": "LINE", "buses": ["ac", "far"], "length_km": 15.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                       "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
    }
    for ph in PHASES {
        after.push(json!({"type": "resistor", "name": format!("R{ph}"), "nodes": [format!("{load_bus}.{ph}"), format!("m.{ph}")], "resistance_ohm": 10.0}));
        after.push(json!({"type": "inductor", "name": format!("L{ph}"), "nodes": [format!("m.{ph}"), "gnd"], "inductance_h": 5e-3}));
    }
    (before, after)
}

fn simulation(case: Case) -> Value {
    let mut s = json!({"time_step_s": 1e-5, "end_time_s": 0.03, "switching": case.switching});
    if case.line {
        s["partitioning"] = json!("every_line");
        s["threads"] = json!(case.threads);
    }
    s
}

/// The outputs: the ac voltages, the load currents, and the currents and
/// voltages of the twelve elements (`elements` writes them).
fn outputs(elements: impl Fn(&str) -> Vec<Value>) -> Vec<Value> {
    let mut v = vec![json!({"type": "bus_voltage", "bus": "ac"})];
    for ph in PHASES {
        v.push(json!({"type": "branch_current", "component": format!("L{ph}")}));
    }
    v.extend(elements("branch_current"));
    v.extend(elements("branch_voltage"));
    v
}

fn model(
    name: &str,
    case: Case,
    components: Vec<Value>,
    controls: Vec<Value>,
    outputs: Vec<Value>,
) -> Value {
    json!({
        "format": "openkeito-model",
        "version": "0.16",
        "name": name,
        "simulation": simulation(case),
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

/// The inverter with the bridge.
fn with_bridge(case: Case) -> Value {
    let (mut components, after) = circuit(case);
    let mut bridge = json!({"type": "two_level_bridge", "name": "VSC", "bus": "ac", "dc_nodes": ["dcp", "dcn"],
        "gates": ["g_a", "g_b", "g_c"]});
    if case.lower_gates {
        bridge["lower_gates"] = json!(["gl_a", "gl_b", "gl_c"]);
    }
    if let Some(t) = case.dead_time_s {
        bridge["dead_time_s"] = json!(t);
    }
    components.push(bridge);
    components.extend(after);
    let outputs = outputs(|kind| vec![json!({"type": kind, "component": "VSC"})]);
    model("bridge", case, components, gate_blocks(case), outputs)
}

/// The same inverter written out: the elements in the order upper
/// switches, upper diodes, lower switches, lower diodes, each over the
/// phases a, b, c; the blocks of the bridge after those of the model.
fn by_hand(case: Case) -> Value {
    let (mut components, after) = circuit(case);
    let dead = case.dead_time_s.filter(|t| *t > 0.0);
    let lower_input = |ph: &str| {
        if case.lower_gates {
            format!("gl_{ph}")
        } else {
            format!("VSC.complement.{ph}")
        }
    };
    let gate = |arm: &str, ph: &str| match (dead, arm) {
        (Some(_), _) => format!("VSC.{arm}_gate.{ph}"),
        (None, "upper") => format!("g_{ph}"),
        (None, _) => lower_input(ph),
    };
    for ph in PHASES {
        components.push(json!({"type": "controlled_switch", "name": format!("VSC.upper_switch.{ph}"), "nodes": ["dcp", format!("ac.{ph}")], "gate": gate("upper", ph)}));
    }
    for ph in PHASES {
        components.push(json!({"type": "diode", "name": format!("VSC.upper_diode.{ph}"), "nodes": [format!("ac.{ph}"), "dcp"]}));
    }
    for ph in PHASES {
        components.push(json!({"type": "controlled_switch", "name": format!("VSC.lower_switch.{ph}"), "nodes": [format!("ac.{ph}"), "dcn"], "gate": gate("lower", ph)}));
    }
    for ph in PHASES {
        components.push(json!({"type": "diode", "name": format!("VSC.lower_diode.{ph}"), "nodes": ["dcn", format!("ac.{ph}")]}));
    }
    components.extend(after);

    let mut controls = gate_blocks(case);
    if !case.lower_gates {
        controls.push(json!({"type": "constant", "name": "VSC.threshold", "value": 0.5}));
        for ph in PHASES {
            controls.push(json!({"type": "comparator", "name": format!("VSC.complement.{ph}"), "inputs": ["VSC.threshold", format!("g_{ph}")]}));
        }
    }
    if let Some(t) = dead {
        for ph in PHASES {
            controls.push(json!({"type": "timer", "name": format!("VSC.upper_gate.{ph}"), "input": format!("g_{ph}"), "delay_s": t, "count_from": "instant"}));
        }
        for ph in PHASES {
            controls.push(json!({"type": "timer", "name": format!("VSC.lower_gate.{ph}"), "input": lower_input(ph), "delay_s": t, "count_from": "instant"}));
        }
    }
    let outputs = outputs(|kind| {
        ["upper_switch", "upper_diode", "lower_switch", "lower_diode"]
            .iter()
            .flat_map(|d| {
                PHASES.map(|ph| json!({"type": kind, "component": format!("VSC.{d}.{ph}")}))
            })
            .collect()
    });
    model("bridge", case, components, controls, outputs)
}

/// The text of `result.csv` and `events.csv` of a run, and the summary.
fn files(model: &Value) -> (String, String, Value) {
    let (loaded, sha256) = load_text(&model.to_string()).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = run_texts("<inline>", &loaded, &sha256, None);
    assert_eq!(out.code, 0, "{}", out.summary);
    assert_eq!(out.summary["status"], "completed");
    let text = |name: &str| {
        out.texts
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
            .clone()
    };
    (text("result.csv"), text("events.csv"), out.summary)
}

/// The bridge and the hand-built inverter give the same files, and the
/// switches act often enough for the comparison to mean something.
fn same_files(case: Case) {
    let (result, events, summary) = files(&with_bridge(case));
    let (result_hand, events_hand, summary_hand) = files(&by_hand(case));
    assert!(result == result_hand, "result.csv differs: {case:?}");
    assert!(events == events_hand, "events.csv differs: {case:?}");
    assert_eq!(
        summary["events"], summary_hand["events"],
        "events: {case:?}"
    );
    // The same warnings, except W273 of a dead time that switching "grid"
    // rounds up to whole steps: the bridge gives it at its dead_time_s, and
    // the timers written by hand are not checked for it.
    let rounded = case.switching == "grid"
        && case
            .dead_time_s
            .is_some_and(|t| t > 0.0 && (t / 1e-5 - (t / 1e-5).round()).abs() > 1e-9);
    let mut warnings = summary["warnings"].as_array().unwrap().clone();
    let w273: Vec<Value> = warnings
        .iter()
        .filter(|w| w["code"] == "W273")
        .cloned()
        .collect();
    warnings.retain(|w| w["code"] != "W273");
    assert_eq!(
        json!(warnings),
        summary_hand["warnings"],
        "warnings: {case:?}"
    );
    assert_eq!(w273.len(), usize::from(rounded), "W273: {case:?}");
    for w in &w273 {
        assert!(
            w["path"].as_str().unwrap().ends_with("].dead_time_s"),
            "{w}"
        );
    }
    let header = result.lines().next().unwrap();
    assert!(header.contains("I(VSC.upper_switch.a)"), "{header}");
    assert!(header.contains("U(VSC.lower_diode.c)"), "{header}");
    // 30 ms at a carrier of 2.93 kHz: about 88 periods, two actions of a
    // switch in each, and the diodes that take over the current.
    let actions = events.lines().count() - 1;
    assert!(actions > 500, "{actions} events: {case:?}");
    assert!(events.contains("VSC.upper_diode.a"), "{case:?}");
    let solver = &summary["solver"];
    if case.line {
        // Two parts, each taking its own switching actions (issue #51),
        // unless the timers of a dead time count from instants within steps
        // (issue #129): those steps are then solved over the whole circuit.
        assert_eq!(solver["parts"], 2, "{solver}");
        let instants =
            case.switching == "interpolated" && case.dead_time_s.is_some_and(|t| t > 0.0);
        assert_eq!(solver["switching_by_parts"], !instants, "{solver}");
        if instants {
            assert_eq!(solver["switching_whole_reason"], "a latch", "{solver}");
        }
    } else {
        assert_eq!(solver["parts"], 1, "{solver}");
    }
}

fn case(switching: &'static str, dead_time_s: Option<f64>, lower_gates: bool) -> Case {
    Case {
        switching,
        dead_time_s,
        lower_gates,
        line: false,
        threads: 1,
    }
}

#[test]
fn the_bridge_is_the_twelve_elements_with_grid_switching() {
    for dead in [None, Some(0.0), Some(4e-6), Some(25e-6)] {
        for lower in [false, true] {
            same_files(case("grid", dead, lower));
        }
    }
}

#[test]
fn the_bridge_is_the_twelve_elements_with_interpolated_switching() {
    for dead in [None, Some(0.0), Some(4e-6), Some(25e-6)] {
        for lower in [false, true] {
            same_files(case("interpolated", dead, lower));
        }
    }
}

#[test]
fn the_bridge_is_the_twelve_elements_in_a_divided_circuit() {
    for switching in ["grid", "interpolated"] {
        for dead in [None, Some(4e-6)] {
            for threads in [1, 2] {
                same_files(Case {
                    switching,
                    dead_time_s: dead,
                    lower_gates: false,
                    line: true,
                    threads,
                });
            }
        }
    }
}

/// The dead time delays the turn-on of each switch and not the turn-off:
/// with 25 us (2.5 steps) on the grid, no switch of a leg turns on less
/// than 25 us after the other switch of the leg turned off.
#[test]
fn the_dead_time_keeps_both_switches_of_a_leg_off() {
    let mut m = with_bridge(case("grid", Some(25e-6), false));
    m["outputs"] = json!([
        {"type": "branch_current", "component": "VSC"},
        {"type": "signal", "signal": "g_a"}
    ]);
    let (_, events, _) = files(&m);
    // time, component, action: the turn-on and turn-off of the switches of
    // phase a.
    let mut off: Option<f64> = None;
    let mut gaps = Vec::new();
    for line in events.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if !f[1].ends_with("_switch.a") {
            continue;
        }
        let t: f64 = f[0].parse().unwrap();
        match f[2] {
            "open" => off = Some(t),
            "close" => {
                if let Some(t_off) = off {
                    gaps.push(t - t_off);
                }
            }
            _ => {}
        }
    }
    assert!(gaps.len() > 100, "{} gaps", gaps.len());
    let shortest = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(shortest >= 25e-6 - 1e-12, "shortest gap {shortest}");
}

/// The gaps between the turn-off of a switch of phase `ph` and the turn-on
/// of the other switch of its leg, from `events.csv`.
fn dead_gaps(events: &str, ph: &str) -> Vec<f64> {
    let mut off: Option<f64> = None;
    let mut gaps = Vec::new();
    for line in events.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if !f[1].ends_with(&format!("_switch.{ph}")) {
            continue;
        }
        let t: f64 = f[0].parse().unwrap();
        match f[2] {
            "open" => off = Some(t),
            "close" => {
                if let Some(t_off) = off.take() {
                    gaps.push(t - t_off);
                }
            }
            _ => {}
        }
    }
    gaps
}

/// With switching "interpolated" the dead time counts from the instant at
/// which the gate changed within the step (issue #129): in the example the
/// gap between the turn-off of one switch of a leg and the turn-on of the
/// other is dead_time_s to 1e-12 s at steps of 1, 5 and 10 us, where the
/// timers counting from the grid point gave 2 to 7 us at 5 us.
#[test]
fn the_dead_time_counts_from_the_instant_of_the_gate() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/two_level_bridge.json"
    ))
    .unwrap();
    for h in [1e-6, 5e-6, 10e-6] {
        let mut m: Value = serde_json::from_str(&text).unwrap();
        m["simulation"]["time_step_s"] = json!(h);
        m["simulation"]["end_time_s"] = json!(0.02);
        let (_, events, _) = files(&m);
        for ph in PHASES {
            let gaps = dead_gaps(&events, ph);
            assert!(gaps.len() > 100, "{h} {ph}: {} gaps", gaps.len());
            let (lo, hi) = gaps
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &g| {
                    (a.min(g), b.max(g))
                });
            assert!(
                (lo - 2e-6).abs() < 1e-12 && (hi - 2e-6).abs() < 1e-12,
                "{h} {ph}: gaps {lo} to {hi}"
            );
        }
    }
}

/// A half bridge written by hand in format 0.15: two controlled switches
/// with their diodes, a gate and its complement from a carrier, each delayed
/// by an on-delay timer of 2 us, with switching "interpolated" at 5 us.
/// `count_from` is the field of the timers (None: not written).
fn half_bridge(version: &str, count_from: Option<&str>) -> Value {
    let timer = |name: &str, input: &str| {
        let mut t = json!({"type": "timer", "name": name, "input": input, "delay_s": 2e-6});
        if let Some(c) = count_from {
            t["count_from"] = json!(c);
        }
        t
    };
    json!({
        "format": "openkeito-model",
        "version": version,
        "simulation": {"time_step_s": 5e-6, "end_time_s": 0.02, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "EP", "nodes": ["dcp", "gnd"], "waveform": {"type": "dc", "value": 350.0}},
            {"type": "voltage_source", "name": "EN", "nodes": ["gnd", "dcn"], "waveform": {"type": "dc", "value": 350.0}},
            {"type": "controlled_switch", "name": "SU", "nodes": ["dcp", "out"], "gate": "gu"},
            {"type": "diode", "name": "DU", "nodes": ["out", "dcp"]},
            {"type": "controlled_switch", "name": "SL", "nodes": ["out", "dcn"], "gate": "gl"},
            {"type": "diode", "name": "DL", "nodes": ["dcn", "out"]},
            {"type": "resistor", "name": "R", "nodes": ["out", "m"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "L", "nodes": ["m", "gnd"], "inductance_h": 5e-3}
        ],
        "controls": [
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": 5000.0, "minimum": -1.0, "maximum": 1.0},
            {"type": "sine_wave", "name": "ref", "amplitude": 0.8, "frequency_hz": 50.0},
            {"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]},
            {"type": "comparator", "name": "gn", "inputs": ["carrier", "ref"]},
            timer("gu", "g"),
            timer("gl", "gn")
        ],
        "outputs": [{"type": "branch_current", "component": "L"}, {"type": "node_voltage", "node": "out"}]
    })
}

/// The gaps between the turn-off of one switch of the half bridge and the
/// turn-on of the other.
fn half_bridge_gaps(events: &str) -> Vec<f64> {
    let renamed = events
        .replace(",SU,", ",upper_switch.a,")
        .replace(",SL,", ",lower_switch.a,");
    dead_gaps(&renamed, "a")
}

/// A timer that does not write `count_from` counts from the grid point after
/// its input changed, as before format 0.16, also when the solver switches
/// on a gate within the step (review of PR #131): in a half bridge written by
/// hand in format 0.15 the turn-on comes 2 to 7 us after the turn-off, and
/// writing `"count_from": "grid"` in 0.16 changes nothing. Only "instant"
/// makes the dead time 2 us.
#[test]
fn a_timer_without_count_from_still_counts_from_the_grid_point() {
    let (result_old, events_old, _) = files(&half_bridge("0.15", None));
    let (result_grid, events_grid, _) = files(&half_bridge("0.16", Some("grid")));
    assert!(result_old == result_grid, "result.csv differs");
    assert!(events_old == events_grid, "events.csv differs");
    let gaps = half_bridge_gaps(&events_old);
    assert!(gaps.len() > 100, "{} gaps", gaps.len());
    let (lo, hi) = gaps
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &g| {
            (a.min(g), b.max(g))
        });
    assert!(
        lo >= 2e-6 - 1e-12 && hi <= 7e-6 + 1e-12,
        "gaps {lo} to {hi}"
    );
    assert!(hi > 4e-6, "gaps {lo} to {hi}: counted from the instant");
    let (result_instant, events_instant, _) = files(&half_bridge("0.16", Some("instant")));
    assert!(result_instant != result_grid);
    for g in half_bridge_gaps(&events_instant) {
        assert!((g - 2e-6).abs() < 1e-12, "{g}");
    }
}
