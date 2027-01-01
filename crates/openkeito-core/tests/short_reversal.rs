//! W278: a thyristor that a reversal of its current for less than 5 us puts out (#487).
//! The ideal thyristor goes out in it, a real one would not.

mod common;

use common::{run_model, run_sim, run_whole_switching, Run};
use openkeito_core::Simulator;
use serde_json::{json, Value};

const H: f64 = 1e-5;
const METHODS: [&str; 2] = ["2s-dirk", "trapezoidal"];

fn resistor(name: &str, a: &str, b: &str, r: f64) -> Value {
    json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": r})
}

fn coil(name: &str, a: &str, b: &str, h: f64, i: f64) -> Value {
    json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": h, "initial_current_a": i})
}

fn capacitor(name: &str, a: &str, b: &str, c: f64, v: f64) -> Value {
    json!({"type": "capacitor", "name": name, "nodes": [a, b], "capacitance_f": c, "initial_voltage_v": v})
}

fn source(name: &str, a: &str, v: f64) -> Value {
    json!({"type": "voltage_source", "name": name, "nodes": [a, "gnd"], "waveform": {"type": "dc", "value": v}})
}

fn thyristor(name: &str, a: &str, b: &str, gate: &str, turn_off_s: Option<f64>) -> Value {
    let mut t = json!({"type": "thyristor", "name": name, "nodes": [a, b], "gate": gate});
    if let Some(s) = turn_off_s {
        t["turn_off_time_s"] = s.into();
    }
    t
}

fn line(name: &str, a: &str, b: &str) -> Value {
    json!({"type": "bergeron_line", "name": name, "nodes": [[a], [b]], "length_km": 60.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0]],
            "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}})
}

/// `components` over 20 steps; g1 is on up to `upper_off`, g2 from `lower_on` on, in steps.
fn model(components: &[Value], [upper_off, lower_on]: [f64; 2], method: &str) -> Value {
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 20.0 * H, "method": method,
            "switching": "interpolated", "partitioning": "every_line"},
        "components": components,
        "controls": [
            {"type": "step", "name": "g1", "time_s": upper_off * H, "before": 1.0, "after": 0.0},
            {"type": "step", "name": "g2", "time_s": lower_on * H, "before": 0.0, "after": 1.0},
        ],
        "outputs": [{"type": "branch_current", "component": "T1"}]})
}

fn run_threads(model: &Value, threads: usize) -> Run {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("a valid model");
    let mut sim = Simulator::from_model(&loaded.model).expect("circuit builds");
    sim.use_threads(threads);
    run_sim(sim, loaded.model.simulation.time_step_s)
}

/// The path and the message of the W278 of a run.
fn w278(run: &Run) -> Option<(String, String)> {
    let mut found = run.stats.warnings.iter().filter(|w| w.code == "W278");
    let first = found.next().map(|w| (w.path.clone(), w.message.clone()));
    assert!(found.next().is_none(), "one warning at most");
    first
}

/// The hint names the field to set and says that a smaller step is no remedy.
#[test]
fn the_hint_says_what_to_change() {
    let run = run_model(&model(&commutation(None), [4.3, 4.3], "2s-dirk"));
    let mut warnings = run.stats.warnings.iter();
    let hint = &warnings.find(|w| w.code == "W278").expect("W278").hint;
    for part in [
        "Set turn_off_time_s ",
        "data sheet",
        "5e-6 or more",
        "smaller time step can make this warning go away, but not its cause",
    ] {
        assert!(hint.contains(part), "{part}: {hint}");
    }
}

/// The runs with both methods, over the whole circuit, in parts, and in parts with the
/// steps that have actions solved over the whole circuit.
fn runs(components: &[Value], gates: [f64; 2]) -> Vec<(String, Run)> {
    runs_with_step(components, gates, H)
}

/// As `runs`, with the step `h` and all times as they are.
fn runs_with_step(components: &[Value], gates: [f64; 2], h: f64) -> Vec<(String, Run)> {
    let model = |components: &[Value], method| {
        let mut m = model(components, gates, method);
        m["simulation"]["time_step_s"] = h.into();
        m
    };
    let mut divided = components.to_vec();
    divided.extend([
        source("EX", "x1", 1.0),
        line("LX", "x1", "x2"),
        resistor("RX", "x2", "gnd", 300.0),
    ]);
    let mut all = Vec::new();
    for method in METHODS {
        let whole = run_model(&model(components, method));
        all.push((format!("{method}, whole"), whole));
        let m = model(&divided, method);
        let parts = run_model(&m);
        assert!(parts.stats.switching_by_parts);
        all.push((format!("{method}, parts"), parts));
        all.push((format!("{method}, together"), run_whole_switching(&m)));
    }
    all
}

/// The times at which `name` stopped conducting, in steps.
fn opened(run: &Run, name: &str) -> Vec<f64> {
    let events = run.stats.events.iter().filter(|e| e.component == name);
    let opens = events.filter(|e| e.action == "open");
    opens.map(|e| e.time_s / H).collect()
}

/// A commutation from T1 to T2 between the phases `a` (100 V) and `b` (500 V), each behind
/// 0.8 mH, with 18 A drawn from `p` and an RC snubber (10 ohm, 0.1 uF, 0.1 of a step) from
/// each phase to gnd.
///
/// While both conduct, the phases and `p` are one node, halfway between the two voltages, and
/// the coils hand the current over at V/(2 L), V = 400 V: T1 goes out after 2 L I/V = 7.2
/// steps. The snubbers were at the voltages of their phases; that of `a` takes V/(2 R) = 20 A
/// at first. So
///
///   i(T1) = I - V t/(2 L) - V/(2 R) exp(-t/(R C)),
///
/// which is negative for the first 0.01 of a step (0.1 us).
fn commutation(turn_off_s: Option<f64>) -> Vec<Value> {
    vec![
        source("EA", "a0", 100.0),
        source("EB", "b0", 500.0),
        coil("LA", "a0", "a", 8e-4, 18.0),
        coil("LB", "b0", "b", 8e-4, 0.0),
        resistor("RA", "a", "xa", 10.0),
        capacitor("CA", "xa", "gnd", 1e-7, 100.0),
        resistor("RB", "b", "xb", 10.0),
        capacitor("CB", "xb", "gnd", 1e-7, 500.0),
        thyristor("T1", "a", "p", "g1", turn_off_s),
        thyristor("T2", "b", "p", "g2", turn_off_s),
        json!({"type": "current_source", "name": "I", "nodes": ["p", "gnd"],
            "waveform": {"type": "dc", "value": 18.0}}),
    ]
}

/// Without a turn-off time T1 goes out at the firing of T2, and the run says so. So it does
/// with a turn-off time shorter than the reversal. T3, whose gate ends as well and which carries
/// a steady 10 A, conducts on and is not named.
#[test]
fn a_thyristor_that_the_snubbers_put_out_is_reported() {
    for turn_off_s in [None, Some(1e-9)] {
        let mut components = commutation(turn_off_s);
        components.extend([
            thyristor("T3", "a0", "o3", "g1", turn_off_s),
            resistor("R3", "o3", "gnd", 10.0),
        ]);
        for (what, run) in runs(&components, [4.3, 4.3]) {
            assert!(opened(&run, "T3").is_empty(), "{what}");
            assert!((opened(&run, "T1")[0] - 4.3).abs() < 1e-6, "{what}");
            let (path, message) = w278(&run).unwrap_or_else(|| panic!("{what}: no W278"));
            assert_eq!(path, "T1", "{what}");
            assert_eq!(
                message,
                "1 thyristor went out although the current was in reverse for less than 5 us, \
                 which is too short for most real thyristors to turn off: T1 (1 time, first at \
                 t = 4.300000e-5 s)",
                "{what}"
            );
        }
    }
}

/// The times at which `name` began to conduct, in steps.
fn closed(run: &Run, name: &str) -> Vec<f64> {
    let events = run.stats.events.iter().filter(|e| e.component == name);
    let closes = events.filter(|e| e.action == "close");
    closes.map(|e| e.time_s / H).collect()
}

/// The remedy of the hint: with a turn-off time of 5 us T1 carries the current through the
/// overlap, as in the closed form, and there is no W278. Where the reversal of 0.01 of a step is
/// followed (in the short parts of #334), T1 goes out in it and conducts again at its end.
#[test]
fn with_a_turn_off_time_of_5_us_the_overlap_is_right_and_nothing_is_reported() {
    for (what, run) in runs(&commutation(Some(5e-6)), [4.3, 4.3]) {
        assert!(w278(&run).is_none(), "{what}: {:?}", run.stats.warnings);
        let off = opened(&run, "T1");
        let (last, before) = off.split_last().expect("T1 goes out");
        assert!((last - 11.5).abs() < 0.02, "{what}: {off:?}");
        let on = closed(&run, "T1");
        for t in before {
            let again = on.iter().any(|c| (0.0..0.02).contains(&(c - t)));
            assert!(again, "{what}: out at {off:?}, on at {on:?}");
        }
        // 16.23 A in the first row after the firing. Not with the trapezoidal rule: it has no short
        // parts yet (#334) and is 1 A off there.
        if what.starts_with("2s-dirk") {
            let i = 18.0 * (1.0 - 0.7 / 7.2) - 20.0 * f64::exp(-7.0);
            let row = run.rows[5][0];
            assert!((row - i).abs() < 0.3, "{what}, 5: {row} {i}");
        }
        // The snubbers are at rest then, but for some ringing with the trapezoidal rule.
        for (k, row) in run.rows.iter().enumerate().take(12).skip(8) {
            let i = 18.0 * (1.0 - (k as f64 - 4.3) / 7.2);
            assert!((row[0] - i).abs() < 0.3, "{what}, {k}: {} {i}", row[0]);
        }
    }
}

/// A capacitor of `c` charged to 200 V takes 20 A from T1 within 0.2 us and holds it in
/// reverse for about c 200 V / 20 A.
fn forced(c: f64) -> Vec<Value> {
    vec![
        source("E", "s", 200.0),
        resistor("RE", "s", "s1", 0.02),
        coil("LE", "s1", "p", 2e-8, 0.0),
        thyristor("T1", "p", "o", "g1", None),
        json!({"type": "diode", "name": "D", "nodes": ["gnd", "o"]}),
        resistor("RO", "o", "l", 10.0),
        coil("LO", "l", "gnd", 2e-3, 20.0),
        capacitor("CC", "cx", "p", c, 200.0),
        coil("LC", "cx", "cy", 2e-6, 0.0),
        resistor("RC", "cy", "cz", 0.01),
        json!({"type": "switch", "name": "S1", "nodes": ["cz", "o"], "close_time_s": 10.114 * H}),
    ]
}

/// A commutation by a capacitor that holds the thyristor in reverse for 10, 30 and 100 us is
/// not reported. One of 1 us is: the real device would not have turned off.
#[test]
fn a_commutation_with_a_long_reversal_is_not_reported() {
    for (c, told) in [(1e-7, true), (1e-6, false), (3e-6, false), (1e-5, false)] {
        for (what, run) in runs(&forced(c), [9.0, 30.0]) {
            let off = opened(&run, "T1");
            assert!(off.len() == 1 && off[0] < 10.2, "{what}, {c}: {off:?}");
            assert_eq!(w278(&run).is_some(), told, "{what}, {c}");
        }
    }
}

/// With a step of 100 us the longest trial step of some 29 us (that of the first stage) and the
/// next of 7 us do not end the current, and the third of 1.8 us does. A reversal of 6 us is
/// told from one of 3 us by the current at the end of the second.
#[test]
fn a_reversal_between_two_trial_steps_is_measured() {
    for (c, told) in [(3e-7, true), (6e-7, false)] {
        for (what, run) in runs_with_step(&forced(c), [9.0, 30.0], 10.0 * H) {
            let off = opened(&run, "T1");
            assert!(off.len() == 1 && off[0] < 10.2, "{what}, {c}: {off:?}");
            assert_eq!(w278(&run).is_some(), told, "{what}, {c}");
        }
    }
}

/// Eight commutations, each on a source of its own, joined by lines: one warning in the order
/// of the model, that names six and counts the others, and the same to the letter
/// for 1, 2 and 4 threads and over the whole circuit.
#[test]
fn many_thyristors_give_one_warning_whatever_the_parts_and_the_threads() {
    let mut components = Vec::new();
    for k in 0..8 {
        for mut c in commutation(None) {
            c["name"] = format!("{}_{k}", c["name"].as_str().unwrap()).into();
            for n in c["nodes"].as_array_mut().unwrap() {
                if n != "gnd" {
                    *n = format!("{}_{k}", n.as_str().unwrap()).into();
                }
            }
            components.push(c);
        }
        if k > 0 {
            let (a, b) = (format!("a0_{}", k - 1), format!("a0_{k}"));
            components.push(line(&format!("L_{k}"), &a, &b));
        }
    }
    // Not in the order of the parts along the lines.
    components.reverse();
    for method in METHODS {
        let mut m = model(&components, [4.3, 4.3], method);
        m["outputs"][0]["component"] = "T1_0".into();
        let whole = run_whole_switching(&m);
        let (path, message) = w278(&whole).expect("W278");
        assert_eq!(
            path, "T1_7, T1_6, T1_5, T1_4, T1_3, T1_2, and 2 more",
            "{method}"
        );
        assert!(message.starts_with("8 thyristors went out"), "{message}");
        assert!(message.ends_with("T1_2 (1 time, first at t = 4.300000e-5 s), and 2 more"));
        for threads in [1, 2, 4] {
            let run = run_threads(&m, threads);
            assert!(run.stats.switching_by_parts && run.stats.parts == 8);
            assert_eq!(w278(&run), w278(&whole), "{method}, {threads}");
        }
    }
}

/// A six-pulse rectifier of 3.3 kV with snubbers of 50 ohm and 0.1 uF, from pulses of
/// 120 degrees that start 30 degrees after the natural commutation. The discharge of the snubbers
/// at a firing, V/(3 R) = 15.6 A (V: the voltage between the phases), is about the current of
/// 15 A, as in the circuit in which #487 was found.
fn rectifier(h: f64, method: &str, turn_off_s: Option<f64>) -> Value {
    let mut components = Vec::new();
    let mut controls = vec![json!({"type": "constant", "name": "half", "value": 0.5})];
    for (k, p) in ["a", "b", "c"].iter().enumerate() {
        components.extend([
            json!({"type": "voltage_source", "name": format!("E{p}"), "nodes": [format!("e{p}"), "gnd"],
                "waveform": {"type": "sine", "amplitude": 2694.4, "frequency_hz": 50.0,
                    "phase_deg": -120.0 * k as f64}}),
            resistor(&format!("R{p}"), &format!("e{p}"), &format!("f{p}"), 0.5),
            coil(&format!("L{p}"), &format!("f{p}"), p, 0.028, 0.0),
        ]);
    }
    for (k, (a, b)) in [
        ("a", "p"),
        ("n", "c"),
        ("b", "p"),
        ("n", "a"),
        ("c", "p"),
        ("n", "b"),
    ]
    .iter()
    .enumerate()
    {
        let gate = format!("g{k}");
        components.extend([
            thyristor(&format!("T{k}"), a, b, &gate, turn_off_s),
            resistor(&format!("RS{k}"), a, &format!("x{k}"), 50.0),
            capacitor(&format!("CS{k}"), &format!("x{k}"), b, 1e-7, 0.0),
        ]);
        // On for 120 degrees from 30 degrees after the natural commutation.
        controls.extend([
            json!({"type": "sine_wave", "name": format!("s{k}"), "amplitude": 1.0,
                "frequency_hz": 50.0, "phase_deg": -30.0 - 60.0 * k as f64}),
            json!({"type": "comparator", "name": gate, "inputs": [format!("s{k}"), "half"]}),
        ]);
    }
    components.extend([
        coil("LD", "p", "d", 0.2, 0.0),
        resistor("RD", "d", "n", 250.0),
        resistor("RN", "n", "gnd", 1e6),
    ]);
    json!({"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": h, "end_time_s": 0.04, "method": method,
            "switching": "interpolated", "initialization": "none",
            "output_interval_steps": (5e-5 / h).round() as u64},
        "components": components,
        "controls": controls,
        "outputs": [{"type": "branch_current", "component": "LD"}, {"type": "branch_current", "component": "La"}]})
}

/// The largest difference of the currents of two runs over the largest current.
fn apart(run: &Run, exact: &Run) -> f64 {
    assert_eq!(run.rows.len(), exact.rows.len());
    let pairs = || run.rows.iter().flatten().zip(exact.rows.iter().flatten());
    let largest = pairs().fold(0.0, |m: f64, (_, b)| m.max(b.abs()));
    pairs().fold(0.0, |m: f64, (a, b)| m.max((a - b).abs())) / largest
}

#[test]
fn a_rectifier_whose_snubbers_put_its_thyristors_out_is_reported_and_put_right() {
    let exact = run_model(&rectifier(1e-6, "2s-dirk", Some(5e-6)));
    for method in METHODS {
        // With 50 us the trapezoidal rule does not find the reversal at 3.3 ms, of 2.4 us, to be
        // short.
        let h = if method == "2s-dirk" { 5e-5 } else { 2.5e-5 };
        let ideal = run_model(&rectifier(h, method, None));
        let device = run_model(&rectifier(h, method, Some(5e-6)));
        // T4 goes out at the firing of T0, 60 degrees into each of the two periods. In the
        // first one the current is still small, and the length that is taken for the
        // reversal can be above 5 us.
        let off = opened(&ideal, "T4");
        for k in 0..2 {
            let fired = (f64::from(k) + 1.0 / 6.0) * 0.02 / H;
            assert!(
                off.iter().any(|t| (t - fired).abs() < 1e-4),
                "{method}: {off:?}"
            );
        }
        // The reversal in the second period, at 23.3 ms, takes 6.7 us.
        let expected = "T4 (1 time, first at t = 3.333333e-3 s)";
        let (path, message) = w278(&ideal).expect("W278");
        assert_eq!(path, "T4", "{method}");
        assert!(message.ends_with(expected), "{method}: {message}");
        assert!(w278(&device).is_none(), "{method}");
        let (wrong, right) = (apart(&ideal, &exact), apart(&device, &exact));
        assert!(wrong > 0.2 && right < 0.08, "{method}: {wrong} {right}");
    }
}

/// Two thyristors that put each other out through a capacitor of 0.144 uF, which holds T1 in
/// reverse for R C ln 2 = 0.15 us when T2 is fired. With a turn-off time of about that or longer,
/// T1 can go out and conduct again at the same instant: the run has no event of it then, and
/// nothing to report. With one that is a little shorter its current ends 22 ns later, and it stays out
/// (#493). It is reported where it stays out, and not where it conducts again or never goes out.
#[test]
fn a_thyristor_that_conducts_again_at_the_instant_is_not_reported() {
    let mut seen = [false; 2];
    for turn_off_s in [1e-9, 5e-8, 1e-7, 1.2e-7, 2e-7, 5e-7, 1e-6] {
        let components = [
            source("E", "s", 100.0),
            resistor("R1", "s", "a1", 1.5),
            resistor("R2", "s", "b2", 2.0),
            coil("L2", "b2", "a2", 8e-8, 0.0),
            coil("LA", "a1", "b1", 3e-8, 100.0 / 1.5),
            thyristor("T1", "b1", "gnd", "g1", Some(turn_off_s)),
            thyristor("T2", "a2", "gnd", "g2", Some(turn_off_s)),
            resistor("RC", "a1", "c1", 0.015),
            capacitor("C1", "a2", "c1", 1.44e-7, 100.0),
            resistor("RP", "a2", "gnd", 1e5),
            resistor("RB", "b1", "gnd", 1e5),
        ];
        for (what, run) in runs(&components, [4.19, 4.19]) {
            // Conducting from the start, it stays out when it opened more often than it closed since.
            let again = closed(&run, "T1").iter().filter(|&&t| t > 0.0).count();
            let stays_out = opened(&run, "T1").len() > again;
            assert_eq!(w278(&run).is_some(), stays_out, "{what}, {turn_off_s}");
            seen[usize::from(stays_out)] = true;
            if turn_off_s >= 2e-7 {
                assert!(!stays_out, "{what}, {turn_off_s}");
            }
        }
    }
    assert_eq!(seen, [true, true]);
}

/// T1 carries the 20 A that a current source draws from `o`, until S1 connects a capacitor in
/// parallel to it, 10.114 steps of 10 us from the start. That is charged to `V0` against it, with 0.01 ohm in
/// series. The current of T1 is taken over at once, and the capacitor gives the 20 A:
///
///   v(T1) = -(V0 - 0.01 ohm 20 A) + 20 A t/C.
///
/// So T1 is in reverse for C (V0 - 0.2 V)/20 A, which is `reversal`. The diode takes the current
/// over when the capacitor is charged to the voltage of the source the other way round.
fn exact_reversal(reversal: f64, turn_off_s: Option<f64>) -> Vec<Value> {
    const V0: f64 = 100.0;
    vec![
        source("E", "s", 200.0),
        thyristor("T1", "s", "o", "g1", turn_off_s),
        capacitor("CC", "x", "s", reversal * 20.0 / (V0 - 0.2), V0),
        json!({"type": "switch", "name": "S1", "nodes": ["x", "y"], "close_time_s": 10.114 * H}),
        resistor("RC", "y", "o", 0.01),
        json!({"type": "diode", "name": "D", "nodes": ["gnd", "o"]}),
        json!({"type": "current_source", "name": "I", "nodes": ["o", "gnd"],
            "waveform": {"type": "dc", "value": 20.0}}),
        // A line at the source changes nothing of this.
        line("LS", "s", "far"),
        resistor("RF", "far", "gnd", 300.0),
    ]
}

/// The message for T1 alone, put out once at `t`.
fn once(t: f64) -> String {
    format!(
        "1 thyristor went out although the current was in reverse for less than 5 us, which is too \
         short for most real thyristors to turn off: T1 (1 time, first at t = {t:.6e} s)"
    )
}

/// Reversals whose length is known in closed form, with steps up to 5 us: those below 5 us are
/// reported and longer ones are not, and each once (#493).
#[test]
fn a_reversal_of_known_length_is_reported_below_5_us_only() {
    for h in [1e-6, 2e-6, 5e-6] {
        for reversal in [1.5e-6, 3e-6, 4.5e-6, 5.5e-6, 8e-6, 2e-5] {
            for (what, run) in runs_with_step(&exact_reversal(reversal, None), [9.0, 30.0], h) {
                let what = format!("{what}, step {h}, {reversal} s");
                let off = opened(&run, "T1");
                assert!(
                    off.len() == 1 && (off[0] - 10.114).abs() < 1e-6,
                    "{what}: {off:?}"
                );
                let told = w278(&run).map(|(_, message)| message);
                assert_eq!(told, (reversal < 5e-6).then(|| once(10.114 * H)), "{what}");
            }
        }
    }
}

/// The promise of the hint: with a turn-off time of 5 us or more there is no W278, whether the
/// thyristor conducts again (it is in reverse for less) or not. A shorter one is reported
/// only where the reversal is longer than it, so that the thyristor stays out.
#[test]
fn a_turn_off_time_of_5_us_or_more_ends_the_warning() {
    for h in [1e-6, 2e-6, 5e-6] {
        for reversal in [1.5e-6, 3e-6, 4.5e-6, 8e-6] {
            for turn_off_s in [1e-6, 2e-6, 4e-6, 5e-6, 5e-5] {
                let components = exact_reversal(reversal, Some(turn_off_s));
                for (what, run) in runs_with_step(&components, [9.0, 30.0], h) {
                    let what = format!("{what}, step {h}, {reversal} s, {turn_off_s} s");
                    let told = reversal < 5e-6 && turn_off_s < reversal;
                    assert_eq!(w278(&run).is_some(), told, "{what}");
                }
            }
        }
    }
}

/// T1 between a source and a resistor. The voltage falls from 100 V at 90 us to -`dip` at 100 us and
/// is back at 100 V at 110 us, on straight lines: it is below zero for 20 us dip/(100 V + dip).
/// The current passes through zero within a step, where no action asks the thyristor.
fn dip(dip: f64, turn_off_s: Option<f64>) -> Vec<Value> {
    dip_from("1", 9e-5, dip, turn_off_s)
}

/// `dip` with the thyristor T`k` and nodes of its own; the voltage begins to fall at `start`.
fn dip_from(k: &str, start: f64, dip: f64, turn_off_s: Option<f64>) -> Vec<Value> {
    let (s, o) = (format!("s{k}"), format!("o{k}"));
    let (mut times, mut values) = (
        vec![start, start + 1e-5, start + 2e-5],
        vec![100.0, -dip, 100.0],
    );
    if start > 0.0 {
        times.insert(0, 0.0);
        values.insert(0, 100.0);
    }
    vec![
        json!({"type": "voltage_source", "name": format!("E{k}"), "nodes": [s, "gnd"],
            "waveform": {"type": "table", "times_s": times, "values": values}}),
        thyristor(&format!("T{k}"), &s, &o, "g1", turn_off_s),
        resistor(&format!("R{k}"), &o, "gnd", 10.0),
    ]
}

/// A current that comes to zero by itself: 1.8 and 4 us of reverse voltage are reported, 6.7 us are
/// not (#493).
#[test]
fn a_voltage_that_dips_below_zero_is_measured() {
    for h in [1e-6, 2e-6, 5e-6, 1e-5] {
        for (volt, told) in [(10.0, true), (25.0, true), (50.0, false)] {
            for (what, run) in runs_with_step(&dip(volt, None), [5.0, 30.0], h) {
                let zero = 9e-5 + 1e-5 * 100.0 / (100.0 + volt);
                let off = opened(&run, "T1");
                assert!(
                    off.len() == 1 && (off[0] - zero / H).abs() < 1e-3,
                    "{what}, {h}: {off:?}"
                );
                let message = w278(&run).map(|(_, message)| message);
                assert_eq!(message, told.then(|| once(zero)), "{what}, {h}, {volt}");
            }
            for (what, run) in runs_with_step(&dip(volt, Some(5e-6)), [5.0, 30.0], h) {
                assert!(w278(&run).is_none(), "{what}, {h}, {volt}");
            }
        }
    }
}

/// A gate signal that is back before the forward voltage fires the thyristor: it need not block
/// that voltage.
#[test]
fn a_thyristor_that_is_fired_again_is_not_reported() {
    for h in [1e-6, 2e-6, 5e-6] {
        for (what, run) in runs_with_step(&dip(10.0, None), [30.0, 30.0], h) {
            assert!(!opened(&run, "T1").is_empty(), "{what}, {h}");
            assert!(w278(&run).is_none(), "{what}, {h}");
        }
    }
}

/// The instant at which the capacitor is connected does not matter, nor where it lies in the
/// step, and what both a trial step and the voltage tell of counts once. With a step longer than
/// 5 us a reversal that begins and ends within one part of it can go unreported, and one of 5.5 us
/// or more is not reported either.
#[test]
fn a_reversal_is_counted_once_wherever_it_lies_in_the_step() {
    for h in [2e-6, 5e-6, 1e-5, 2e-5, 5e-5] {
        for close in [10.0, 10.3, 10.49, 10.6, 10.9, 10.98, 11.5] {
            for reversal in [2e-7, 1e-6, 3e-6, 5.5e-6, 2e-5] {
                let mut components = exact_reversal(reversal, None);
                components[3]["close_time_s"] = (close * H).into();
                for (what, run) in runs_with_step(&components, [9.0, 30.0], h) {
                    let what = format!("{what}, step {h}, at {close}, {reversal} s");
                    let told = w278(&run).map(|(_, message)| message);
                    if reversal < 5e-6 && (h <= 5e-6 || told.is_some()) {
                        assert_eq!(told, Some(once(close * H)), "{what}");
                    } else {
                        assert_eq!(told, None, "{what}");
                    }
                }
            }
        }
    }
}

/// With `grid` the voltage is not measured: the current ends, and the forward voltage is back, up to
/// a step late.
#[test]
fn nothing_is_measured_with_grid() {
    for components in [exact_reversal(3e-6, None), dip(25.0, None)] {
        for method in METHODS {
            for h in [1e-6, 5e-6] {
                let mut m = model(&components, [5.0, 30.0], method);
                m["simulation"]["time_step_s"] = h.into();
                m["simulation"]["switching"] = "grid".into();
                assert!(w278(&run_model(&m)).is_none(), "{method}, {h}");
            }
        }
    }
}

/// Only the parts after a change of a state, and those in which a reversal is under way, look at the
/// thyristors. T1 and T4 are found among others that conduct all the time, in the model before,
/// between and after them, with reversals of 4 us that follow each other, or lie the one over
/// the other, or begin in the first steps of the run.
#[test]
fn reversals_are_found_among_thyristors_that_conduct() {
    let steady = |k: &str| {
        [
            thyristor(&format!("T{k}"), "s", &format!("o{k}"), "g1", None),
            resistor(&format!("R{k}"), &format!("o{k}"), "gnd", 10.0),
        ]
    };
    for h in [1e-6, 2e-6, 5e-6] {
        for [first, second] in [
            [0.0, 0.0],
            [0.0, 1e-6],
            [3e-6, 0.0],
            [0.0, 9e-5],
            [9e-5, 9.2e-5],
        ] {
            let mut components = vec![source("E", "s", 100.0)];
            components.extend(steady("0"));
            components.extend(dip_from("1", first, 25.0, None));
            components.extend(steady("2"));
            components.extend(dip_from("4", second, 25.0, None));
            components.extend(steady("5"));
            for (what, run) in runs_with_step(&components, [0.05, 30.0], h) {
                let what = format!("{what}, step {h}, from {first} and {second}");
                let (path, message) = w278(&run).unwrap_or_else(|| panic!("{what}: no W278"));
                assert_eq!(path, "T1, T4", "{what}");
                for (name, start) in [("T1", first), ("T4", second)] {
                    let told = format!("{name} (1 time, first at t = {:.6e} s)", start + 8e-6);
                    assert!(message.contains(&told), "{what}: {message}");
                }
            }
        }
    }
}

/// T1 goes out in a trial step at the firing of T2 and conducts again at the same instant, as in
/// `a_thyristor_that_conducts_again_at_the_instant_is_not_reported`. When its source dips below zero
/// for 4 us later, that reversal is reported, and it alone.
#[test]
fn a_reversal_after_one_that_was_taken_back_is_reported() {
    for turn_off_s in [2e-7, 5e-7, 1e-6] {
        let components = [
            json!({"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"],
                "waveform": {"type": "table", "times_s": [0.0, 9e-5, 1e-4, 1.1e-4],
                    "values": [100.0, 100.0, -25.0, 100.0]}}),
            resistor("R1", "s", "a1", 1.5),
            source("E2", "s2", 100.0),
            resistor("R2", "s2", "b2", 2.0),
            coil("L2", "b2", "a2", 8e-8, 0.0),
            coil("LA", "a1", "b1", 3e-8, 100.0 / 1.5),
            thyristor("T1", "b1", "gnd", "g1", Some(turn_off_s)),
            thyristor("T2", "a2", "gnd", "g2", Some(turn_off_s)),
            resistor("RC", "a1", "c1", 0.015),
            capacitor("C1", "a2", "c1", 1.44e-7, 100.0),
            resistor("RP", "a2", "gnd", 1e5),
            resistor("RB", "b1", "gnd", 1e5),
        ];
        for h in [1e-6, 5e-6] {
            for (what, run) in runs_with_step(&components, [4.19, 4.19], h) {
                let what = format!("{what}, step {h}, {turn_off_s} s");
                let off = opened(&run, "T1");
                let last = off.last().expect("T1 goes out");
                assert!((9.7..9.9).contains(last), "{what}: {off:?}");
                let (path, message) = w278(&run).unwrap_or_else(|| panic!("{what}: no W278"));
                assert_eq!(path, "T1", "{what}");
                assert_eq!(message, once(last * H), "{what}");
            }
        }
    }
}
