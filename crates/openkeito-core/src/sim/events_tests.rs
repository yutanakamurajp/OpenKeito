//! Tests of the switching events sent during a run (`send_events_to`)
//! against those that a run keeps in `RunStats::events`: the same events in
//! the same order, whatever the number of events that wait.

use std::sync::{Arc, Mutex};

use super::*;

fn simulator(text: &str) -> Simulator {
    let model = openkeito_model::load_str(text).unwrap().model;
    Simulator::from_model(&model).unwrap()
}

fn kept(text: &str, threads: usize) -> RunStats {
    let mut sim = simulator(text);
    sim.use_threads(threads);
    sim.run(|_, _| Ok(())).unwrap()
}

/// The batches that a run hands over with `buffer` waiting events, what is
/// left in its statistics, and the steps it solved in windows.
fn sent(text: &str, threads: usize, buffer: usize) -> (Vec<Vec<SwitchEvent>>, RunStats, u64) {
    let batches: Arc<Mutex<Vec<Vec<SwitchEvent>>>> = Arc::default();
    let mut sim = simulator(text);
    sim.use_threads(threads);
    let receiver = Arc::clone(&batches);
    sim.send_events_by(buffer, move |events| {
        receiver.lock().unwrap().push(events);
        Ok(())
    });
    let mut stats = RunStats::default();
    sim.run_loop(&mut |_, _| Ok(()), &mut stats).unwrap();
    let windowed = sim.each.as_ref().map_or(0, |e| e.chunk_steps_run);
    drop(sim);
    let batches = Arc::try_unwrap(batches).unwrap().into_inner().unwrap();
    (batches, stats, windowed)
}

/// Checks the events sent with `buffer` against those `kept`; the largest
/// batch.
fn assert_same(kept: &RunStats, text: &str, threads: usize, buffer: usize) -> usize {
    let (batches, stats, _) = sent(text, threads, buffer);
    let largest = batches.iter().map(Vec::len).max().unwrap_or(0);
    for pair in batches.windows(2) {
        // A batch ends with an instant that is over.
        let last = pair[0].last().unwrap().time_s;
        assert!(pair[1].iter().all(|e| e.time_s != last));
    }
    let mut all: Vec<SwitchEvent> = batches.into_iter().flatten().collect();
    all.extend(stats.events.iter().cloned());
    assert_eq!(all, kept.events, "{threads} threads, buffer {buffer}");
    assert_eq!(stats.factorizations, kept.factorizations);
    assert_eq!(stats.solves, kept.solves);
    assert_eq!(stats.steps, kept.steps);
    largest
}

/// At t = 0 the gap G and the thyristor T beside it are closed for the
/// voltage half a step later, and both are open again at the start of the
/// first step, also t = 0: they have not switched, and their closings, noted
/// before the step, must still be there to be taken back. What is left of
/// t = 0 is the closing of the diode D, which the 30 V of the source E drive.
/// (The source E0 only ends the first part of the step early.)
#[test]
fn an_event_at_t0_that_the_first_step_takes_back_is_not_sent() {
    let text = r#"{"format": "openkeito-model", "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 3e-5, "method": "trapezoidal",
                       "switching": "interpolated", "partitioning": "off"},
        "components": [
          {"type": "voltage_source", "name": "E0", "nodes": ["a0", "gnd"], "waveform":
            {"type": "table", "times_s": [0.0, 2e-7], "values": [9.0, 6.0]}},
          {"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"], "waveform":
            {"type": "table", "times_s": [0.0, 5e-6], "values": [30.0, -78.0]}},
          {"type": "resistor", "name": "RS", "nodes": ["a", "b"], "resistance_ohm": 1.0},
          {"type": "diode", "name": "D", "nodes": ["b", "gnd"]},
          {"type": "thyristor", "name": "T", "nodes": ["d", "b"], "gate": "g"},
          {"type": "nonlinear_resistor", "name": "G", "nodes": ["d", "b"],
            "sparkover_voltage_v": 50.0, "characteristic":
              {"type": "table", "voltage_v": [30.0, 70.0], "current_a": [3.0, 10.0], "symmetric": true}},
          {"type": "resistor", "name": "RL", "nodes": ["d", "gnd"], "resistance_ohm": 100.0}],
        "controls": [
          {"type": "triangle_wave", "name": "tri", "frequency_hz": 2500.0},
          {"type": "constant", "name": "level", "value": 0.4},
          {"type": "comparator", "name": "g", "inputs": ["level", "tri"]}]}"#;
    let kept = kept(text, 1);
    let of_t0: Vec<(&str, &str)> = kept
        .events
        .iter()
        .filter(|e| e.time_s == 0.0)
        .map(|e| (e.component.as_str(), e.action))
        .collect();
    assert_eq!(of_t0, [("D", "close")]);
    // The two events before the first step fill a buffer of one or two.
    for buffer in [1, 2] {
        assert_same(&kept, text, 1, buffer);
    }
}

/// `count` switches beside each other that close at the times of `at`.
fn switches(count: usize, at: impl Fn(usize) -> f64) -> String {
    let switches: Vec<String> = (0..count)
        .map(|k| {
            format!(
                r#"{{"type": "switch", "name": "S{k}", "nodes": ["b", "gnd"], "close_time_s": {:e},
                    "on_resistance_ohm": 1.0}}"#,
                at(k)
            )
        })
        .collect();
    format!(
        r#"{{"format": "openkeito-model", "version": "0.24",
            "simulation": {{"time_step_s": 1e-5, "end_time_s": 1e-3}},
            "components": [
              {{"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                "waveform": {{"type": "dc", "value": 100.0}}}},
              {{"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 10.0}},
              {{"type": "switch", "name": "LAST", "nodes": ["a", "gnd"], "close_time_s": 9e-4,
                "on_resistance_ohm": 1.0}},
              {}]}}"#,
        switches.join(",")
    )
}

/// The buffer of `send_events_to`, 4,096: one event less than it, as many
/// and one more, spread over 50 instants, at one instant and at t = 0.
#[test]
fn the_events_around_the_size_of_the_buffer_are_all_sent_or_left() {
    let buffer = report::EVENT_BUFFER;
    for count in [buffer - 1, buffer, buffer + 1] {
        let spread = switches(count - 1, |k| 1e-5 * (1 + k % 50) as f64);
        let all = kept(&spread, 1);
        assert_eq!(all.events.len(), count);
        // With LAST, at the end, the buffer is full: all but it are sent.
        let largest = assert_same(&all, &spread, 1, buffer);
        assert_eq!(largest > 0, count >= buffer);
        assert!(largest < count);

        for at in [0.0, 5e-4] {
            let together = switches(count, |_| at);
            let all = kept(&together, 1);
            assert_eq!(all.events.len(), count + 1);
            // The events of one instant wait, however many they are, until
            // another follows them.
            assert_eq!(assert_same(&all, &together, 1, buffer), count);
        }
    }
}

/// A chain of three parts with a diode and a switch that acts in every step
/// (steps with `grid` are solved at once only when most have actions), joined by
/// lossless lines, or the same circuit in one piece.
fn chain(switching: &str, partitioning: &str) -> String {
    let mut parts = Vec::new();
    for k in 0..3 {
        parts.push(format!(
            r#"{{"type": "voltage_source", "name": "E{k}", "nodes": ["a{k}", "gnd"], "waveform":
                {{"type": "sine", "amplitude": 100.0, "frequency_hz": 3000.0, "phase_deg": {}}}}},
               {{"type": "resistor", "name": "R{k}", "nodes": ["a{k}", "b{k}"], "resistance_ohm": 20.0}},
               {{"type": "resistor", "name": "Q{k}", "nodes": ["b{k}", "s{k}"], "resistance_ohm": 50.0}},
               {{"type": "controlled_switch", "name": "S{k}", "nodes": ["s{k}", "gnd"], "gate": "g"}},
               {{"type": "diode", "name": "D{k}", "nodes": ["b{k}", "d{k}"]}},
               {{"type": "resistor", "name": "L{k}", "nodes": ["d{k}", "gnd"], "resistance_ohm": 30.0}}"#,
            40 * k
        ));
    }
    for k in 0..2 {
        parts.push(format!(
            r#"{{"type": "bergeron_line", "name": "T{k}", "nodes": [["b{k}"], ["b{}"]], "length_km": 60.0,
                "per_km": {{"type": "matrix", "resistance_ohm_per_km": [[0.0]],
                  "inductance_h_per_km": [[1e-3]], "capacitance_f_per_km": [[1e-8]]}}}}"#,
            k + 1
        ));
    }
    format!(
        r#"{{"format": "openkeito-model", "version": "0.24",
            "simulation": {{"time_step_s": 1e-5, "end_time_s": 0.01, "switching": "{switching}",
                            "partitioning": "{partitioning}"}},
            "components": [{}],
            "controls": [
              {{"type": "triangle_wave", "name": "tri", "frequency_hz": 50000.0}},
              {{"type": "constant", "name": "level", "value": 0.137}},
              {{"type": "comparator", "name": "g", "inputs": ["tri", "level"]}}],
            "outputs": [{{"type": "node_voltage", "node": "b1"}}]}}"#,
        parts.join(",")
    )
}

/// The circuit in one piece, and part by part on one thread (step by step)
/// and on two and four (several steps at once).
#[test]
fn the_events_of_parts_are_sent_in_their_order() {
    for switching in ["grid", "interpolated"] {
        for (partitioning, threads) in [
            ("off", 1),
            ("every_line", 1),
            ("every_line", 2),
            ("every_line", 4),
        ] {
            let text = chain(switching, partitioning);
            let all = kept(&text, threads);
            let n = all.events.len();
            assert!(n > 500, "{n} events");
            assert_eq!(all.switching_by_parts, partitioning == "every_line");
            for buffer in [1, 2, 3, 100, n - 1, n, n + 1] {
                let largest = assert_same(&all, &text, threads, buffer);
                // The buffer, and at most the events of the steps solved at
                // once (16, of 6 elements that act at most twice in each).
                assert!(largest < buffer + 16 * 12, "{largest} with {buffer}");
            }
            let (_, _, windowed) = sent(&text, threads, 1);
            assert_eq!(windowed > 0, threads > 1, "{switching}, {threads} threads");
        }
    }
}

/// An error of the receiver ends the run at once, as one of the sink of the
/// rows does.
#[test]
fn an_error_of_the_receiver_ends_the_run() {
    for partitioning in ["off", "every_line"] {
        let text = chain("interpolated", partitioning);
        let all = kept(&text, 1);
        let mut sim = simulator(&text);
        let mut batches = 0;
        sim.send_events_by(10, move |_| {
            batches += 1;
            if batches == 3 {
                return Err(std::io::Error::other("disk full"));
            }
            assert!(batches < 3, "called again after an error");
            Ok(())
        });
        let (stats, result) = sim.run_with_stats(|_, _| Ok(()));
        assert!(
            matches!(&result, Err(SimError::Output(e)) if e.to_string() == "disk full"),
            "{result:?}"
        );
        assert!(
            stats.steps > 0 && stats.steps < all.steps / 4,
            "{}",
            stats.steps
        );
    }
}

/// The time of the receiver is output: in `Timing::output_s`, and in
/// `total_ns` but not in `compute_ns` of the observed steps, also of those
/// that give no row (with one row for 40 steps, whole windows of them).
#[test]
fn the_time_of_the_receiver_is_output() {
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(5);
    let cases = [("off", 1), ("every_line", 1), ("every_line", 2)];
    for ((partitioning, threads), interval) in cases.into_iter().flat_map(|c| [(c, 1), (c, 40)]) {
        let text = chain("interpolated", partitioning).replace(
            r#""partitioning":"#,
            &format!(r#""output_interval_steps": {interval}, "partitioning":"#),
        );
        let mut sim = simulator(&text);
        sim.use_threads(threads);
        let calls = Arc::new(Mutex::new(0u32));
        let counter = Arc::clone(&calls);
        sim.send_events_by(100, move |_| {
            *counter.lock().unwrap() += 1;
            std::thread::sleep(PAUSE);
            Ok(())
        });
        let (mut output_ns, mut steps) = (0, 0);
        let (stats, result) = sim.run_with_step_observer(
            |_, _| Ok(()),
            |r| {
                output_ns += r.total_ns - r.compute_ns;
                steps += r.count;
            },
        );
        result.unwrap();
        let paused = PAUSE * *calls.lock().unwrap();
        assert!(paused > 4 * PAUSE);
        assert!(stats.timing.output_s >= paused.as_secs_f64());
        assert!(
            u128::from(output_ns) >= paused.as_nanos(),
            "{partitioning}, {threads} threads, a row for {interval} steps"
        );
        assert_eq!(steps, stats.steps);
    }
}
