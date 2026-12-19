//! A timer with `count_from` "instant" under switching "interpolated" counts
//! its delay from the instant within a step at which its input changed, also
//! where no element switches at that instant: pulses of the
//! input shorter than the delay, a lower gate offset by the user, a chain of
//! timers and an off-delay that alone holds a switch. The instants of the
//! switches are compared with the instants of the input computed here from
//! the same carrier and reference, to 1e-12 s at a step of 5 us and a delay
//! of 2 us. A part of a step that a zero crossing of a diode cuts short does
//! not keep a change of the input that the timer took in after the crossing,
//! and a two-level bridge with pulses shorter than its dead time still gives
//! the files of the same bridge written by hand.

use openkeito_cli::{load_text, run_texts};
use serde_json::{json, Value};

/// Step of the half bridges, s.
const H: f64 = 5e-6;
/// Delay of the timers, s.
const D: f64 = 2e-6;
/// End of the runs of the half bridges, s.
const END: f64 = 0.02;
/// Frequency of the carrier of the half bridges, Hz.
const F_C: f64 = 5000.0;
/// Largest error allowed for an instant, s.
const TOL: f64 = 1e-12;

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

/// The triangle carrier from -1 to 1 at `f` Hz, -1 at t = 0 (`triangle_wave`).
fn carrier(f: f64, t: f64) -> f64 {
    let c = f * t;
    let x = c - c.floor();
    -1.0 + 2.0 * if x < 0.5 { 2.0 * x } else { 2.0 - 2.0 * x }
}

/// The sine reference of amplitude `m` at 50 Hz (`sine_wave`).
fn reference(m: f64, t: f64) -> f64 {
    m * (2.0 * std::f64::consts::PI * 50.0 * t).sin()
}

/// The instants in (0, end] at which the logical function `f` changes, with
/// its new value, found by a scan of 25 ns and 80 bisections.
fn changes(f: impl Fn(f64) -> bool, end: f64) -> Vec<(f64, bool)> {
    let scan = 2.5e-8;
    let mut out = Vec::new();
    let (mut t, mut v) = (0.0, f(0.0));
    for k in 1..=(end / scan) as usize {
        let t2 = k as f64 * scan;
        let v2 = f(t2);
        if v2 != v {
            let (mut lo, mut hi) = (t, t2);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                if f(mid) == v {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            out.push((hi, v2));
        }
        t = t2;
        v = v2;
    }
    out
}

/// The instants at which a delay `d` after the input of `f` became `to` runs
/// out with the input still `to` (the start counts when the input is `to`
/// there), up to `end`: when an on-delay timer rises (`to` true) or an
/// off-delay timer falls (`to` false).
fn delayed(f: impl Fn(f64) -> bool, d: f64, to: bool, end: f64) -> Vec<f64> {
    let ch = changes(&f, end);
    let mut starts: Vec<(f64, Option<f64>)> = Vec::new();
    if f(0.0) == to {
        starts.push((0.0, ch.first().map(|c| c.0)));
    }
    for (k, &(t, v)) in ch.iter().enumerate() {
        if v == to {
            starts.push((t, ch.get(k + 1).map(|c| c.0)));
        }
    }
    starts
        .into_iter()
        .filter(|&(t, next)| next.is_none_or(|n| n - t >= d) && t + d < end)
        .map(|(t, _)| t + d)
        .collect()
}

/// The instants of `action` ("open" or "close") of `component` in
/// `events.csv`.
fn actions(events: &str, component: &str, action: &str) -> Vec<f64> {
    events
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            (f[1] == component && f[2] == action).then(|| f[0].parse().unwrap())
        })
        .collect()
}

/// The switch acts at each expected instant to `TOL`, and at no other.
fn at_instants(what: &str, got: &[f64], expected: &[f64]) {
    assert!(expected.len() > 50, "{what}: {} instants", expected.len());
    assert_eq!(got.len(), expected.len(), "{what}: {got:?}");
    let worst = got
        .iter()
        .zip(expected)
        .map(|(g, e)| (g - e).abs())
        .fold(0.0, f64::max);
    assert!(worst < TOL, "{what}: error {worst} s");
}

fn timer(name: &str, input: &str, delay_s: f64, mode: &str) -> Value {
    json!({"type": "timer", "name": name, "input": input, "delay_s": delay_s, "mode": mode,
        "count_from": "instant"})
}

/// A half bridge (split dc side, R-L load) at a step of 5 us whose switches
/// take the gates `gu` and `gl` of `controls` (with the carrier).
fn half_bridge(controls: Vec<Value>) -> Value {
    let mut all = vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": F_C, "minimum": -1.0, "maximum": 1.0}),
    ];
    all.extend(controls);
    json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": H, "end_time_s": END, "switching": "interpolated"},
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
        "controls": all,
        "outputs": [{"type": "branch_current", "component": "L"}]
    })
}

/// The gate `g` = ref > carrier of amplitude `m` and its complement `gn`.
fn gates(m: f64) -> Vec<Value> {
    vec![
        json!({"type": "sine_wave", "name": "ref", "amplitude": m, "frequency_hz": 50.0}),
        json!({"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]}),
        json!({"type": "comparator", "name": "gn", "inputs": ["carrier", "ref"]}),
    ]
}

/// L1: at a modulation index of 0.995 the low pulses of the gate near the
/// peaks of the reference last 0.55 us, less than the dead time. Where such
/// a pulse ends, nothing switches (the lower switch never turned on): the
/// upper switch still turns on 2 us after the end of the pulse.
#[test]
fn a_pulse_shorter_than_the_delay_counts_from_its_end() {
    let m = 0.995;
    let mut controls = gates(m);
    controls.push(timer("gu", "g", D, "on_delay"));
    controls.push(timer("gl", "gn", D, "on_delay"));
    let (_, events, _) = files(&half_bridge(controls));
    let g = |t: f64| reference(m, t) > carrier(F_C, t);
    let ch = changes(g, END);
    let short = ch
        .windows(2)
        .filter(|w| !w[0].1 && w[1].0 - w[0].0 < D)
        .count();
    assert!(short >= 4, "{short} low pulses shorter than the delay");
    at_instants(
        "upper",
        &actions(&events, "SU", "close"),
        &delayed(g, D, true, END),
    );
    at_instants(
        "lower",
        &actions(&events, "SL", "close"),
        &delayed(|t| !g(t), D, true, END),
    );
}

/// L2: the lower gate compares the carrier with the reference raised by
/// 0.02 (a dead band of the user's own): the lower gate rises where no
/// element switches, and its timer counts from there.
#[test]
fn a_lower_gate_offset_by_the_user_counts_from_its_own_change() {
    let mut controls = vec![
        json!({"type": "sine_wave", "name": "ref", "amplitude": 0.8, "frequency_hz": 50.0}),
        json!({"type": "constant", "name": "delta", "value": 0.02}),
        json!({"type": "sum", "name": "ref_hi", "inputs": ["ref", "delta"], "signs": [1.0, 1.0]}),
        json!({"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]}),
        json!({"type": "comparator", "name": "gn", "inputs": ["carrier", "ref_hi"]}),
    ];
    controls.push(timer("gu", "g", D, "on_delay"));
    controls.push(timer("gl", "gn", D, "on_delay"));
    let (_, events, _) = files(&half_bridge(controls));
    let g = |t: f64| reference(0.8, t) > carrier(F_C, t);
    let gn = |t: f64| carrier(F_C, t) > reference(0.8, t) + 0.02;
    at_instants(
        "upper",
        &actions(&events, "SU", "close"),
        &delayed(g, D, true, END),
    );
    at_instants(
        "lower",
        &actions(&events, "SL", "close"),
        &delayed(gn, D, true, END),
    );
}

/// L4: two timers of 1 us in a chain: the signal between them drives
/// nothing, and the second counts from the instant at which the first rose.
#[test]
fn a_chain_of_timers_counts_from_the_instants_within_the_step() {
    let mut controls = gates(0.8);
    controls.push(timer("gu1", "g", 1e-6, "on_delay"));
    controls.push(timer("gu", "gu1", 1e-6, "on_delay"));
    controls.push(timer("gl1", "gn", 1e-6, "on_delay"));
    controls.push(timer("gl", "gl1", 1e-6, "on_delay"));
    let (_, events, _) = files(&half_bridge(controls));
    let g = |t: f64| reference(0.8, t) > carrier(F_C, t);
    at_instants(
        "upper",
        &actions(&events, "SU", "close"),
        &delayed(g, D, true, END),
    );
    at_instants(
        "lower",
        &actions(&events, "SL", "close"),
        &delayed(|t| !g(t), D, true, END),
    );
}

/// L5: an off-delay timer alone holds a switch: where its input falls
/// nothing switches, and the switch opens 2 us later.
#[test]
fn an_off_delay_that_alone_holds_a_switch_counts_from_the_fall() {
    let m = json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": H, "end_time_s": END, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
            {"type": "controlled_switch", "name": "S", "nodes": ["p", "o"], "gate": "go"},
            {"type": "resistor", "name": "R", "nodes": ["o", "gnd"], "resistance_ohm": 10.0}
        ],
        "controls": [
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": F_C, "minimum": -1.0, "maximum": 1.0},
            {"type": "sine_wave", "name": "ref", "amplitude": 0.8, "frequency_hz": 50.0},
            {"type": "comparator", "name": "g", "inputs": ["ref", "carrier"]},
            timer("go", "g", D, "off_delay")
        ],
        "outputs": [{"type": "branch_current", "component": "R"}]
    });
    let (_, events, _) = files(&m);
    let g = |t: f64| reference(0.8, t) > carrier(F_C, t);
    at_instants(
        "open",
        &actions(&events, "S", "open"),
        &delayed(g, D, false, END),
    );
}

/// An off-delay timer `go` whose input fell at 900 us has run out (0) when
/// its input rises again at 1008 us; a switch takes `go` times a narrow
/// pulse `k` of a carrier around 1005 us, so it stays open there, and
/// nothing switches at 1008 us (the pulse is over). The timer takes the
/// rise at 1008 us in while the end of the step at 1010 us is searched; a
/// diode of another circuit then stops conducting at 1003.5 us, and the
/// part up to 1010 us is solved again up to it. The timer must forget the
/// rise (it is later than 1003.5 us): kept, it would hold `go` at 1 before
/// 1008 us and close the switch with the pulse at 1004.5 us. At the next
/// pulse, around 3015 us, `go` is 1 and the switch follows the pulse.
#[test]
fn a_part_cut_short_by_a_diode_forgets_the_later_change_of_an_off_delay_input() {
    let f_c = 0.5 / 1005e-6;
    let m = json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": 10e-6, "end_time_s": 4e-3, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 1.0 / (2.0 * 1003.5e-6)}},
            {"type": "diode", "name": "D1", "nodes": ["a", "b"]},
            {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            {"type": "voltage_source", "name": "E2", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
            {"type": "controlled_switch", "name": "S", "nodes": ["p", "o"], "gate": "gate"},
            {"type": "resistor", "name": "R2", "nodes": ["o", "gnd"], "resistance_ohm": 10.0}
        ],
        "controls": [
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": f_c, "minimum": -1.0, "maximum": 1.0},
            {"type": "constant", "name": "k_level", "value": 0.999},
            {"type": "comparator", "name": "k", "inputs": ["carrier", "k_level"]},
            {"type": "step", "name": "g_fall", "time_s": 900e-6, "before": 1.0, "after": 0.0},
            {"type": "step", "name": "g_rise", "time_s": 1008e-6, "before": 0.0, "after": 1.0},
            {"type": "sum", "name": "g", "inputs": ["g_fall", "g_rise"], "signs": [1.0, 1.0]},
            timer("go", "g", D, "off_delay"),
            {"type": "product", "name": "gate", "inputs": ["go", "k"]}
        ],
        "outputs": [{"type": "branch_current", "component": "R2"}, {"type": "branch_current", "component": "R1"}]
    });
    let (_, events, _) = files(&m);
    // The diode stops conducting within the step from 1000 to 1010 us.
    let diode = actions(&events, "D1", "open");
    assert!(
        diode.iter().any(|&t| (1.0e-3..1.01e-3).contains(&t)),
        "{events}"
    );
    let k = changes(|t| carrier(f_c, t) > 0.999, 4e-3);
    let pulse = k.iter().find(|c| c.1 && c.0 > 3e-3).map(|c| c.0).unwrap();
    let end = k.iter().find(|c| !c.1 && c.0 > pulse).map(|c| c.0).unwrap();
    let close = actions(&events, "S", "close");
    let open = actions(&events, "S", "open");
    assert_eq!(close.len(), 1, "{events}");
    assert_eq!(open.len(), 1, "{events}");
    assert!((close[0] - pulse).abs() < TOL, "{events}");
    assert!((open[0] - end).abs() < TOL, "{events}");
}

/// An off-delay timer `go` whose input fell at 990 us (delay 25 us, so its
/// countdown is still running through the step 1000..1010 us and `go` stays
/// high) sees its input rise again at 1008 us while the end of the step is
/// searched, which clears `since` (`take_instant`). A diode of another
/// circuit then opens at 1003.5 us and cuts the part short. `rewind` must
/// restore `since` as well as `on`: with `on` restored to false but `since`
/// left `None`, `go` would drop to 0 at the carrier vertex around 1005 us
/// and its complement times the pulse `k` would falsely close `S`.
#[test]
fn a_part_cut_short_by_a_diode_restores_the_running_delay_start_of_a_timer() {
    let f_c = 0.5 / 1005e-6;
    let m = json!({
        "format": "openkeito-model",
        "version": "0.23",
        "simulation": {"time_step_s": 10e-6, "end_time_s": 1.5e-3, "switching": "interpolated"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 1.0 / (2.0 * 1003.5e-6)}},
            {"type": "diode", "name": "D1", "nodes": ["a", "b"]},
            {"type": "resistor", "name": "R1", "nodes": ["b", "gnd"], "resistance_ohm": 10.0},
            {"type": "voltage_source", "name": "E2", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 100.0}},
            {"type": "controlled_switch", "name": "S", "nodes": ["p", "o"], "gate": "gate"},
            {"type": "resistor", "name": "R2", "nodes": ["o", "gnd"], "resistance_ohm": 10.0}
        ],
        "controls": [
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": f_c, "minimum": -1.0, "maximum": 1.0},
            {"type": "constant", "name": "k_level", "value": 0.999},
            {"type": "comparator", "name": "k", "inputs": ["carrier", "k_level"]},
            {"type": "step", "name": "g_fall", "time_s": 990e-6, "before": 1.0, "after": 0.0},
            {"type": "step", "name": "g_rise", "time_s": 1008e-6, "before": 0.0, "after": 1.0},
            {"type": "sum", "name": "g", "inputs": ["g_fall", "g_rise"], "signs": [1.0, 1.0]},
            timer("go", "g", 25e-6, "off_delay"),
            {"type": "constant", "name": "half", "value": 0.5},
            {"type": "comparator", "name": "not_go", "inputs": ["half", "go"]},
            {"type": "product", "name": "gate", "inputs": ["not_go", "k"]}
        ],
        "outputs": [{"type": "branch_current", "component": "R2"}, {"type": "branch_current", "component": "R1"}]
    });
    let (_, events, _) = files(&m);
    let diode = actions(&events, "D1", "open");
    assert!(
        diode.iter().any(|&t| (1.0e-3..1.01e-3).contains(&t)),
        "{events}"
    );
    assert!(actions(&events, "S", "close").is_empty(), "{events}");
    assert!(actions(&events, "S", "open").is_empty(), "{events}");
}

/// The three-phase inverter of `bridge.rs` at a modulation index of 0.995
/// (pulses shorter than the dead time of 2 us) with switching
/// "interpolated" at 10 us, with the bridge (`hand` false) or written by
/// hand, and with the lower gates given or the complement.
fn inverter(hand: bool, lower_gates: bool) -> Value {
    let phases = ["a", "b", "c"];
    let mut controls = vec![
        json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 2930.0, "minimum": -1.0, "maximum": 1.0}),
    ];
    for (k, ph) in phases.iter().enumerate() {
        controls.push(json!({"type": "sine_wave", "name": format!("ref_{ph}"), "amplitude": 0.995, "frequency_hz": 50.0, "phase_deg": -120.0 * k as f64}));
        controls.push(json!({"type": "comparator", "name": format!("g_{ph}"), "inputs": [format!("ref_{ph}"), "carrier"]}));
        if lower_gates {
            controls.push(json!({"type": "comparator", "name": format!("gl_{ph}"), "inputs": ["carrier", format!("ref_{ph}")]}));
        }
    }
    let mut components = vec![
        json!({"type": "voltage_source", "name": "EP", "nodes": ["dcp", "gnd"], "waveform": {"type": "dc", "value": 400.0}}),
        json!({"type": "voltage_source", "name": "EN", "nodes": ["gnd", "dcn"], "waveform": {"type": "dc", "value": 400.0}}),
    ];
    let lower_input = |ph: &str| {
        if lower_gates {
            format!("gl_{ph}")
        } else {
            format!("VSC.complement.{ph}")
        }
    };
    let mut outputs = vec![json!({"type": "bus_voltage", "bus": "ac"})];
    if hand {
        let arms = [
            ("upper_switch", "controlled_switch"),
            ("upper_diode", "diode"),
            ("lower_switch", "controlled_switch"),
            ("lower_diode", "diode"),
        ];
        for (arm, kind) in arms {
            for ph in phases {
                let ac = format!("ac.{ph}");
                let nodes = match arm {
                    "upper_switch" => json!(["dcp", ac]),
                    "upper_diode" => json!([ac, "dcp"]),
                    "lower_switch" => json!([ac, "dcn"]),
                    _ => json!(["dcn", ac]),
                };
                let mut e =
                    json!({"type": kind, "name": format!("VSC.{arm}.{ph}"), "nodes": nodes});
                if kind == "controlled_switch" {
                    let side = &arm[..5];
                    e["gate"] = json!(format!("VSC.{side}_gate.{ph}"));
                }
                components.push(e);
            }
        }
        if !lower_gates {
            controls.push(json!({"type": "constant", "name": "VSC.threshold", "value": 0.5}));
            for ph in phases {
                controls.push(json!({"type": "comparator", "name": format!("VSC.complement.{ph}"), "inputs": ["VSC.threshold", format!("g_{ph}")]}));
            }
        }
        for ph in phases {
            controls.push(json!({"type": "timer", "name": format!("VSC.upper_gate.{ph}"), "input": format!("g_{ph}"), "delay_s": D, "count_from": "instant"}));
        }
        for ph in phases {
            controls.push(json!({"type": "timer", "name": format!("VSC.lower_gate.{ph}"), "input": lower_input(ph), "delay_s": D, "count_from": "instant"}));
        }
        for kind in ["branch_current", "branch_voltage"] {
            for (arm, _) in arms {
                for ph in phases {
                    outputs.push(json!({"type": kind, "component": format!("VSC.{arm}.{ph}")}));
                }
            }
        }
    } else {
        let mut bridge = json!({"type": "two_level_bridge", "name": "VSC", "bus": "ac", "dc_nodes": ["dcp", "dcn"],
            "gates": ["g_a", "g_b", "g_c"], "dead_time_s": D});
        if lower_gates {
            bridge["lower_gates"] = json!(["gl_a", "gl_b", "gl_c"]);
        }
        components.push(bridge);
        for kind in ["branch_current", "branch_voltage"] {
            outputs.push(json!({"type": kind, "component": "VSC"}));
        }
    }
    for ph in phases {
        components.push(json!({"type": "resistor", "name": format!("R{ph}"), "nodes": [format!("ac.{ph}"), format!("m.{ph}")], "resistance_ohm": 10.0}));
        components.push(json!({"type": "inductor", "name": format!("L{ph}"), "nodes": [format!("m.{ph}"), "gnd"], "inductance_h": 5e-3}));
    }
    json!({
        "format": "openkeito-model",
        "version": "0.16",
        "name": "bridge",
        "simulation": {"time_step_s": 10e-6, "end_time_s": 0.03, "switching": "interpolated"},
        "components": components,
        "controls": controls,
        "outputs": outputs,
    })
}

/// A two-level bridge whose gates have pulses shorter than its dead time is
/// still the twelve elements and six timers written by hand, byte for byte,
/// and its switches turn on `dead_time_s` after their gates rose and stayed.
#[test]
fn a_bridge_with_pulses_shorter_than_its_dead_time_is_the_elements_by_hand() {
    for lower_gates in [false, true] {
        let (result, events, summary) = files(&inverter(false, lower_gates));
        let (result_hand, events_hand, summary_hand) = files(&inverter(true, lower_gates));
        assert!(result == result_hand, "result.csv differs: {lower_gates}");
        assert!(events == events_hand, "events.csv differs: {lower_gates}");
        for key in ["warnings", "events"] {
            assert_eq!(summary[key], summary_hand[key], "{key}: {lower_gates}");
        }
        let g = |t: f64| reference(0.995, t) > carrier(2930.0, t);
        let short = changes(g, 0.03)
            .windows(2)
            .filter(|w| !w[0].1 && w[1].0 - w[0].0 < D)
            .count();
        assert!(short >= 4, "{short} pulses shorter than the dead time");
        at_instants(
            "upper a",
            &actions(&events, "VSC.upper_switch.a", "close"),
            &delayed(g, D, true, 0.03),
        );
        at_instants(
            "lower a",
            &actions(&events, "VSC.lower_switch.a", "close"),
            &delayed(|t| !g(t), D, true, 0.03),
        );
    }
}
