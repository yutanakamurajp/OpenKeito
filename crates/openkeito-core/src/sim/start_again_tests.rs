//! The second start of a run from the steady state (`Simulator::built_again`)
//! is that of a circuit built anew: nothing of the first start is left.

use serde_json::{json, Value};

use super::*;

/// 1000 V, 50 Hz - 1 ohm - 36.4 mH - x - 0.3 uohm - y - 23.4 mH - 50 ohm. S
/// joins x to gnd through 20 ohm: `closed` before t = 0, then by the signal
/// `cmd`.
fn pair(method: &str, closed: bool, cmd: f64) -> Value {
    let r = |name: &str, a: &str, b: &str, ohms: f64| json!({"type": "resistor", "name": name, "nodes": [a, b], "resistance_ohm": ohms});
    let l = |name: &str, a: &str, b: &str, henries: f64| json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries});
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 5e-5, "end_time_s": 1e-3, "method": method,
            "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform":
                {"type": "sine", "amplitude": 1000.0, "frequency_hz": 50.0, "phase_deg": 30.0}},
            r("Rs", "s", "a", 1.0), l("La", "a", "x", 36.4e-3), r("Rm", "x", "y", 3e-7),
            l("Lb", "y", "c", 23.4e-3), r("Rl", "c", "gnd", 50.0),
            {"type": "switch", "name": "S", "nodes": ["x", "k"], "initially_closed": closed,
                "open_at_current_zero": false, "command": "cmd"},
            r("Rk", "k", "gnd", 20.0)
        ],
        "controls": [{"type": "constant", "name": "cmd", "value": cmd}],
        "outputs": [{"type": "node_voltage", "node": "x"},
            {"type": "branch_current", "component": "Lb"}]
    })
}

/// The generator of an example with the pair on its bus: operating points of
/// the machine, control blocks with a state.
fn beside_a_machine(method: &str) -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/machine_avr_governor.json"
    );
    let mut m: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    m["simulation"]["end_time_s"] = json!(2e-3);
    m["simulation"]["output_interval_steps"] = json!(1);
    m["simulation"]["method"] = json!(method);
    let l = |name: &str, a: &str, b: &str, henries: f64| json!({"type": "inductor", "name": name, "nodes": [a, b], "inductance_h": henries});
    m["components"].as_array_mut().unwrap().extend([
        l("La", "b1.a", "x", 0.0117),
        json!({"type": "resistor", "name": "Rm", "nodes": ["x", "y"], "resistance_ohm": 1e-7}),
        l("Lb", "y", "z", 0.0304),
        json!({"type": "resistor", "name": "Rl", "nodes": ["z", "gnd"], "resistance_ohm": 200.0}),
    ]);
    m
}

/// Why a first start could have been refused.
fn refusal() -> Box<parts::NotUnique> {
    Box::new(parts::NotUnique {
        unknown: 0,
        name: Some("V(first)".to_string()),
        condition: 1e20,
        components: Vec::new(),
        cancelled: false,
    })
}

fn built(model: &Value) -> Simulator {
    let model = openkeito_model::load_str(&model.to_string()).unwrap().model;
    Simulator::from_model(&model).unwrap()
}

/// The bits of the rows of a run, all that it counted and warned of but the
/// wall-clock times, and its error.
fn outcome(sim: Simulator) -> (Vec<Vec<u64>>, String, Option<String>) {
    let mut rows = Vec::new();
    let (mut stats, result) = sim.run_with_stats(|t, row| {
        rows.push([t].iter().chain(row).map(|v| v.to_bits()).collect());
        Ok(())
    });
    stats.timing = Default::default();
    let error = result.err().map(|e| e.to_diagnostic().message);
    (rows, format!("{stats:?}"), error)
}

#[test]
fn the_second_start_is_that_of_a_circuit_built_anew() {
    for method in ["2s-dirk", "trapezoidal"] {
        for model in [
            pair(method, false, 0.0),
            pair(method, true, 0.0),
            beside_a_machine(method),
        ] {
            // The first start alone is refused.
            let mut first = built(&model);
            first.trial_model = None;
            let (rows, _, error) = outcome(first);
            assert!(rows.is_empty(), "{method}");
            assert!(error.unwrap().contains("not unique"), "{method}");
            let mut refined = built(&model);
            refined.refused_before = Some(refusal());
            let expected = outcome(refined);
            assert_eq!(expected.2, None, "{method}");
            assert!(expected.0.len() > 20, "{method}");
            assert!(outcome(built(&model)) == expected, "{method}");
        }
    }
}

#[test]
fn a_start_that_main_takes_is_not_made_again() {
    // S stays closed and holds the pair: the run keeps the phasors as they
    // are, and `refused_before` would change them.
    for method in ["2s-dirk", "trapezoidal"] {
        let model = pair(method, true, 1.0);
        let mut first = built(&model);
        let probe = first.trial_model.clone();
        first.trial_model = None;
        let alone = outcome(first);
        assert!(alone.2.is_none() && probe.is_some(), "{method}");
        if method == "2s-dirk" {
            assert!(outcome(built(&model)) == alone);
        }
        let mut refined = built(&model);
        refined.refused_before = Some(refusal());
        assert!(outcome(refined).0 != alone.0, "{method}");
    }
}

#[test]
fn a_controller_is_called_once_for_the_start() {
    for opens in [false, true] {
        let mut calls = Vec::new();
        let (_, result) = built(&pair("2s-dirk", opens, f64::from(opens)))
            .run_with_stats_and_controller(
                |_, _| Ok(()),
                1,
                |t, _, _, updates| {
                    calls.push(t);
                    if opens {
                        updates.push((0, 0.0));
                    }
                    Ok(())
                },
            );
        assert_eq!(calls.iter().filter(|&&t| t == 0.0).count(), 1);
        // Where the controller itself opens S, t = 0+ is refused after its
        // call, and the run stays with E208.
        match result {
            Ok(()) => assert!(!opens),
            Err(e) => assert!(opens && e.to_diagnostic().code == "E208"),
        }
    }
}

#[test]
fn the_probe_of_a_second_start_is_refined_too() {
    // The trial of the first two steps of a trapezoidal run solves t = 0+ on
    // its own. From phasors that are not refined it is refused, and would
    // leave the second start without an answer.
    let model = openkeito_model::load_str(&pair("trapezoidal", false, 0.0).to_string());
    let model = model.unwrap().model;
    let ratio = |before| Simulator::probed(&model, before, false).ok()?.ratios;
    assert_eq!(ratio(None), None);
    assert!(ratio(Some(refusal())).is_some());
    // The run hands it over: S opens at t = 0 onto 100 kohm, and only a probe
    // that starts as the run does sees the alternation and damps the start.
    let mut opens = pair("trapezoidal", true, 0.0);
    opens["components"][5]["resistance_ohm"] = json!(1e5);
    let (stats, result) = built(&opens).run_with_stats(|_, _| Ok(()));
    result.unwrap();
    assert_eq!(stats.start_trial, Some(true));
    // Nor does it end t = 0+ with what nothing confirms.
    super::start::tests::give_none(0..usize::MAX);
    super::start::tests::second_start();
    let ratio = ratio(Some(refusal()));
    super::start::tests::give_none(0..0);
    assert_eq!(ratio, None);
}

#[test]
fn a_second_start_sends_its_events_where_the_first_was_told_to() {
    // S closes at 0.2 ms and T, beside Rk, at 0.4 ms: the first is handed over
    // during the run, the last instant stays in the counts of the run.
    let mut model = pair("2s-dirk", false, 0.0);
    model["controls"] = json!([
        {"type": "step", "name": "cmd", "before": 0.0, "after": 1.0, "time_s": 2e-4}]);
    (model["components"].as_array_mut().unwrap()).push(
        json!({"type": "switch", "name": "T", "nodes": ["k", "gnd"], "initially_closed": false,
            "close_time_s": 4e-4}),
    );
    let (stats, result) = built(&model).run_with_stats(|_, _| Ok(()));
    result.unwrap();
    assert!(stats.events.len() == 2, "{:?}", stats.events);
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut sim = built(&model);
    let to = sent.clone();
    sim.send_events_by(1, move |events| {
        to.lock().unwrap().extend(events);
        Ok(())
    });
    let (left, result) = sim.run_with_stats(|_, _| Ok(()));
    result.unwrap();
    let mut all = std::mem::take(&mut *sent.lock().unwrap());
    assert!(!all.is_empty());
    all.extend(left.events);
    assert_eq!(format!("{all:?}"), format!("{:?}", stats.events));
}

#[test]
fn a_second_start_keeps_the_number_of_threads() {
    // The circuit is one part: W301 names the number that a caller gave, and
    // says nothing of one that the caller insists on.
    let mut model = pair("2s-dirk", false, 0.0);
    model["simulation"]["threads"] = json!(2);
    let w301 = |sim: Simulator| -> Vec<String> {
        let (stats, result) = sim.run_with_stats(|_, _| Ok(()));
        result.unwrap();
        let found = stats.warnings.into_iter().filter(|w| w.code == "W301");
        found.map(|w| w.message).collect()
    };
    let said = w301(built(&model));
    assert!(said.len() == 1 && said[0].contains("threads is 2"));
    let mut sim = built(&model);
    sim.set_threads(3);
    let said = w301(sim);
    assert!(
        said.len() == 1 && said[0].contains("threads is 3"),
        "{said:?}"
    );
    let mut sim = built(&model);
    sim.use_threads(3);
    assert!(w301(sim).is_empty());
    // How often the run searches for a better number is an option as well.
    let mut sim = built(&model);
    sim.set_thread_search(ThreadSearch::Off);
    sim.start_again = Some(refusal());
    assert_eq!(sim.built_again().unwrap().thread_search, ThreadSearch::Off);
}

#[test]
fn a_line_that_feeds_the_set_counts_in_the_steps_after_the_start() {
    // S opens at t = 0 and cuts the current of La, Rm and Lb: some kV at t =
    // 0+, and no current is left. What the next step has is the wave that comes
    // in through the line, 200 km from the source: without it the step would
    // have no voltage, and those kV would be above 1e10 times that.
    for method in ["2s-dirk", "trapezoidal"] {
        let mut model = pair(method, true, 0.0);
        let c = model["components"].as_array_mut().unwrap();
        c[2]["nodes"] = json!(["u.a", "x"]);
        c[1]["nodes"] = json!(["s", "t.a"]);
        c[6]["nodes"] = json!(["c", "k"]);
        c.remove(5);
        for node in ["t.b", "t.c", "u.b", "u.c"] {
            c.push(json!({"type": "resistor", "name": format!("Rg_{node}"),
                "nodes": [node, "gnd"], "resistance_ohm": 300.0}));
        }
        c.push(
            json!({"type": "bergeron_line", "name": "LN", "buses": ["t", "u"], "length_km": 200.0,
            "per_km": {"type": "sequence",
                "r1_ohm_per_km": 0.03, "l1_h_per_km": 9e-4, "c1_f_per_km": 1.27e-8,
                "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}),
        );
        let mut whole = None;
        for partitioning in ["off", "every_line"] {
            let what = format!("{method}, {partitioning}");
            model["simulation"]["partitioning"] = json!(partitioning);
            let mut rows = Vec::new();
            let (stats, result) = built(&model).run_with_stats(|_, row| {
                rows.push(row.to_vec());
                Ok(())
            });
            result.unwrap_or_else(|e| panic!("{what}: {:?}", e.to_diagnostic()));
            assert_eq!(stats.parts > 1, partitioning == "every_line", "{what}");
            assert!(rows[0][0].abs() > 1.5e3, "{what}: {:?}", rows[0]);
            let whole = whole.get_or_insert_with(|| rows.clone());
            for (k, (row, one)) in rows.iter().zip(whole.iter()).enumerate().skip(2) {
                assert!(
                    (row[0] - one[0]).abs() < 1e-3,
                    "{what}, {k}: {row:?} {one:?}"
                );
                assert!(row[0].abs() < 1e4, "{what}, {k}: {row:?}");
            }
        }
    }
}

/// The rows of a run in which the calls `none` of the second solution in the
/// second start give no solution, its error, and the number of calls.
fn without_second(
    model: &Value,
    none: std::ops::Range<usize>,
) -> (Vec<Vec<f64>>, Option<Diagnostic>, usize) {
    super::start::tests::give_none(none);
    let mut rows = Vec::new();
    let result = built(model).run(|_, row| {
        rows.push(row.to_vec());
        Ok(())
    });
    let calls = super::start::tests::calls();
    super::start::tests::give_none(0..0);
    (rows, result.err().map(|e| e.to_diagnostic()), calls)
}

#[test]
fn a_second_start_never_ends_with_what_nothing_confirms() {
    // Any one call of the second solution in the second start gives nothing,
    // or all from one on. In the first call no matrix of this start has been
    // refused, and only the refusal of the first start says that the nodal
    // equations are no answer. Of two pairs, one at each end of a line, the
    // first start stops at the first: nothing is known of the other.
    for method in ["2s-dirk", "trapezoidal"] {
        let mut two = pair(method, false, 0.0);
        let c = two["components"].as_array_mut().unwrap();
        c.push(
            json!({"type": "resistor", "name": "Rj", "nodes": ["c", "t.a"], "resistance_ohm": 1.0}),
        );
        for node in ["t.a", "t.b", "t.c", "u.b", "u.c"] {
            c.push(json!({"type": "resistor", "name": format!("Rg_{node}"),
                "nodes": [node, "gnd"], "resistance_ohm": 300.0}));
        }
        c.push(
            json!({"type": "bergeron_line", "name": "LN", "buses": ["t", "u"], "length_km": 200.0,
            "per_km": {"type": "sequence",
                "r1_ohm_per_km": 0.03, "l1_h_per_km": 9e-4, "c1_f_per_km": 1.27e-8,
                "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}),
        );
        c.push(json!({"type": "inductor", "name": "Lc", "nodes": ["u.a", "v"], "inductance_h": 36.4e-3}));
        c.push(
            json!({"type": "resistor", "name": "Rn", "nodes": ["v", "w"], "resistance_ohm": 3e-7}),
        );
        c.push(
            json!({"type": "inductor", "name": "Ld", "nodes": ["w", "d"], "inductance_h": 23.4e-3}),
        );
        c.push(json!({"type": "resistor", "name": "Rd", "nodes": ["d", "gnd"], "resistance_ohm": 50.0}));
        (two["outputs"].as_array_mut().unwrap()).push(json!({"type": "node_voltage", "node": "v"}));
        two["simulation"]["partitioning"] = json!("every_line");
        assert!(built(&two).layout.parts.len() > 1);
        for (what, model) in [
            ("a pair", pair(method, false, 0.0)),
            ("two pairs", two),
            ("a machine", beside_a_machine(method)),
        ] {
            let (expected, error, calls) = without_second(&model, 0..0);
            assert!(error.is_none() && calls > 0, "{method}, {what}: {error:?}");
            // Every voltage and current is there to be wrong.
            assert!(
                expected[0].iter().all(|v| v.abs() > 1e-3),
                "{method}, {what}: {:?}",
                expected[0]
            );
            let largest = (expected.iter().flatten()).fold(0.0, |m: f64, v| m.max(v.abs()));
            let check = |none: std::ops::Range<usize>| {
                let what = format!("{method}, {what}, {none:?} of {calls}");
                let (rows, error, _) = without_second(&model, none);
                if let Some(e) = error {
                    assert!(rows.is_empty(), "{what}: {rows:?}");
                    assert!(e.code == "E205" || e.code == "E208", "{what}: {e:?}");
                    return Some(e);
                }
                for (row, right) in rows.iter().zip(&expected) {
                    for (v, r) in row.iter().zip(right) {
                        assert!((v - r).abs() < 1e-6 * largest, "{what}: {row:?}, {right:?}");
                    }
                }
                None
            };
            let first = check(0..usize::MAX).expect(what);
            assert_eq!(first.code, "E208", "{method}, {what}");
            for from in 0..calls {
                check(from..from + 1);
                check(from..usize::MAX);
            }
        }
    }
}

#[test]
fn a_second_start_that_stops_says_why_the_first_was_refused() {
    for method in ["2s-dirk", "trapezoidal"] {
        let model = pair(method, false, 0.0);
        let mut first = built(&model);
        first.trial_model = None;
        let refused = outcome(first).2.unwrap();
        let (_, error, _) = without_second(&model, 0..usize::MAX);
        assert_eq!(error.unwrap().message, refused, "{method}");
    }
}

/// 126 kV, 50 Hz - 0.1 ohm - 5 mH - 0.1 H - x - 10 uohm - y - 1 Gohm. The rounding of the
/// current through the 10 uohm is some nA, and t = 0+ makes about 1 % of the voltage of it (#515).
fn small_resistance(method: &str) -> Value {
    json!({
        "format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "method": method,
            "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["s", "gnd"], "waveform":
                {"type": "sine", "amplitude": 1.26e5, "frequency_hz": 50.0, "phase_deg": 90.0}},
            {"type": "resistor", "name": "Rs", "nodes": ["s", "a"], "resistance_ohm": 0.1},
            {"type": "inductor", "name": "Ls", "nodes": ["a", "b"], "inductance_h": 5e-3},
            {"type": "inductor", "name": "L", "nodes": ["b", "x"], "inductance_h": 0.1},
            {"type": "resistor", "name": "R", "nodes": ["x", "y"], "resistance_ohm": 1e-5},
            {"type": "resistor", "name": "Rl", "nodes": ["y", "gnd"], "resistance_ohm": 1e9}
        ],
        "outputs": [{"type": "node_voltage", "node": "x"}, {"type": "node_voltage", "node": "y"}]
    })
}

/// The first row and the warnings of a run.
fn first_row(sim: Simulator) -> (Vec<f64>, Vec<&'static str>) {
    let mut first = None;
    let (stats, result) = sim.run_with_stats(|_, row| {
        first.get_or_insert_with(|| row.to_vec());
        Ok(())
    });
    result.unwrap();
    let codes = stats.warnings.iter().map(|w| w.code).collect();
    (first.unwrap(), codes)
}

#[test]
fn a_start_that_departs_from_the_steady_state_is_made_again() {
    for method in ["2s-dirk", "trapezoidal"] {
        let model = small_resistance(method);
        let mut alone = built(&model);
        alone.trial_model = None;
        let (row, codes) = first_row(alone);
        assert!(
            (row[0] - 1.26e5).abs() > 100.0 && codes.contains(&"W220"),
            "{method}: {row:?}"
        );
        let mut refined = built(&model);
        refined.refined = true;
        let expected = outcome(refined);
        assert!(expected.0.len() == 101 && expected.2.is_none(), "{method}");
        assert!(outcome(built(&model)) == expected, "{method}");
    }
}

#[test]
fn a_start_is_made_again_beside_a_dc_source_too() {
    // 1 kV dc in series with the sine: the nodes are on the dc part, where the
    // departure is that from the sum of the two.
    let mut model = small_resistance("2s-dirk");
    model["components"][0]["nodes"] = json!(["s", "d"]);
    (model["components"].as_array_mut().unwrap()).push(json!({"type": "voltage_source",
        "name": "D", "nodes": ["d", "gnd"], "waveform": {"type": "dc", "value": 1e3}}));
    let mut refined = built(&model);
    refined.refined = true;
    let expected = outcome(refined);
    let mut alone = built(&model);
    alone.trial_model = None;
    assert!(expected.2.is_none() && outcome(alone).0 != expected.0);
    assert!(outcome(built(&model)) == expected);
}

#[test]
fn a_start_that_departs_with_refined_phasors_as_well_is_made_again_once() {
    // A load that the steady state leaves out takes current from t = 0 on, and
    // no phasors change that: the second start stays.
    let mut model = small_resistance("2s-dirk");
    (model["components"].as_array_mut().unwrap()).push(json!({"type": "resistor", "name": "RX",
        "nodes": ["b", "gnd"], "resistance_ohm": 100.0, "initialization": "exclude"}));
    let mut refined = built(&model);
    refined.refined = true;
    let expected = outcome(refined);
    assert!(expected.2.is_none() && expected.1.contains("W220"));
    assert!(outcome(built(&model)) == expected);
}

#[test]
fn the_probe_starts_from_refined_phasors_where_the_run_does() {
    let model = openkeito_model::load_str(&small_resistance("trapezoidal").to_string());
    let model = model.unwrap().model;
    let ratios = |refined| Simulator::probed(&model, None, refined).unwrap().ratios;
    assert!(ratios(true).is_some() && ratios(true) != ratios(false));
}

#[test]
fn a_start_that_leaves_the_steady_state_on_purpose_is_not_made_again() {
    // A capacitor of zero state at the source end, which the 5 mH hides from x
    // at t = 0+: the first start stays, with the rounding of its phasors.
    let mut model = small_resistance("2s-dirk");
    (model["components"].as_array_mut().unwrap()).push(json!({"type": "capacitor", "name": "C",
        "nodes": ["a", "gnd"], "capacitance_f": 1e-9, "initialization": "zero_state"}));
    let mut alone = built(&model);
    alone.trial_model = None;
    let alone = outcome(alone);
    let mut refined = built(&model);
    refined.refined = true;
    assert!(alone.2.is_none() && outcome(refined).0 != alone.0);
    assert!(outcome(built(&model)) == alone);
}

#[test]
fn a_controller_is_not_called_again_where_the_start_departs() {
    let model = small_resistance("2s-dirk");
    let (mut at_start, mut first) = (0, None);
    let (_, result) = built(&model).run_with_stats_and_controller(
        |_, row| {
            first.get_or_insert_with(|| row.to_vec());
            Ok(())
        },
        1,
        |t, _, _, _| {
            at_start += usize::from(t == 0.0);
            Ok(())
        },
    );
    result.unwrap();
    let mut alone = built(&model);
    alone.trial_model = None;
    assert_eq!((at_start, first.unwrap()), (1, first_row(alone).0));
}
