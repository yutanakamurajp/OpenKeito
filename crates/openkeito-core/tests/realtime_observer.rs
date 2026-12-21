//! Integration tests for zero-cost `StepObserver` and `Simulator::with_max_chunk`.
//!
//! Verifies that `run_with_step_observer` (both with default windowed chunking
//! and with `with_max_chunk(Some(1))` / `Some(0)` / `Some(4)`) produces
//! bit-identical output rows, switching events, and solver counts compared to
//! the uninstrumented `run_with_stats` path across:
//! 1. Undivided circuits (`pi_line` ring and interpolated buck converter).
//! 2. Bergeron travelling-wave divided circuits.
//! 3. Windowed multi-step (Stage B) PWM inverter divided circuits (`interpolated`
//!    and `grid`).

use std::time::Duration;

use openkeito_core::{RunStats, Simulator, StepTimingRecord};
use serde_json::{json, Value};

const F: f64 = 50.0;

#[derive(Debug, PartialEq, Eq)]
struct RunSignature {
    rows: Vec<Vec<u64>>,
    events: Vec<(u64, String, &'static str)>,
    unknowns: usize,
    parts: usize,
    largest_part_unknowns: usize,
    links: usize,
    steps: u64,
    factorizations: u64,
    solves: u64,
    resolves: u64,
    instants_within_steps: u64,
    split_steps: u64,
    instant_limit_steps: u64,
    steps_solved_by_parts: u64,
    steps_with_actions: u64,
    operating_point_iterations: u64,
    control_loop_iterations: u64,
    cycle_fallbacks: u64,
    warnings: Vec<(String, String, String)>,
}

fn signature(rows: &[Vec<f64>], stats: &RunStats) -> RunSignature {
    RunSignature {
        rows: rows
            .iter()
            .map(|r| r.iter().map(|v| v.to_bits()).collect())
            .collect(),
        events: stats
            .events
            .iter()
            .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
            .collect(),
        unknowns: stats.unknowns,
        parts: stats.parts,
        largest_part_unknowns: stats.largest_part_unknowns,
        links: stats.links,
        steps: stats.steps,
        factorizations: stats.factorizations,
        solves: stats.solves,
        resolves: stats.resolves,
        instants_within_steps: stats.instants_within_steps,
        split_steps: stats.split_steps,
        instant_limit_steps: stats.instant_limit_steps,
        steps_solved_by_parts: stats.steps_solved_by_parts,
        steps_with_actions: stats.steps_with_actions,
        operating_point_iterations: stats.operating_point_iterations,
        control_loop_iterations: stats.control_loop_iterations,
        cycle_fallbacks: stats.cycle_fallbacks,
        warnings: stats
            .warnings
            .iter()
            .map(|w| (w.code.to_string(), w.path.clone(), w.message.clone()))
            .collect(),
    }
}

fn run_normal(model: &Value, threads: usize) -> (RunSignature, RunStats) {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let mut sim = Simulator::from_model(&loaded.model).expect("builds");
    sim.use_threads(threads);
    let mut rows = Vec::new();
    let (stats, res) = sim.run_with_stats(|t, vals| {
        let mut r = Vec::with_capacity(1 + vals.len());
        r.push(t);
        r.extend_from_slice(vals);
        rows.push(r);
        Ok(())
    });
    res.expect("normal run completed");
    (signature(&rows, &stats), stats)
}

fn run_observed(
    model: &Value,
    threads: usize,
    max_chunk: Option<u64>,
) -> (RunSignature, RunStats, Vec<StepTimingRecord>) {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let expected = openkeito_model::step_count(&loaded.model.simulation) as usize;
    let mut sim = Simulator::from_model(&loaded.model)
        .expect("builds")
        .with_max_chunk(max_chunk);
    sim.use_threads(threads);
    let mut rows = Vec::new();
    let mut records = Vec::with_capacity(expected);
    let (stats, res) = sim.run_with_step_observer(
        |t, vals| {
            let mut r = Vec::with_capacity(1 + vals.len());
            r.push(t);
            r.extend_from_slice(vals);
            rows.push(r);
            Ok(())
        },
        |rec| records.push(rec),
    );
    res.expect("observed run completed");
    assert_record_invariants(&records, stats.steps);
    (signature(&rows, &stats), stats, records)
}

fn assert_record_invariants(records: &[StepTimingRecord], expected_steps: u64) {
    assert!(!records.is_empty(), "expected at least one timing record");
    assert_eq!(records[0].step, 0, "first record must start at step 0");
    let mut expected_step = 0u64;
    let mut total_count = 0u64;
    for (idx, rec) in records.iter().enumerate() {
        assert!(
            rec.count >= 1,
            "record {idx} has count == 0 (step {})",
            rec.step
        );
        assert_eq!(
            rec.step, expected_step,
            "record {idx} step {} is not contiguous with previous step + count ({expected_step})",
            rec.step
        );
        assert!(
            rec.total_ns >= rec.compute_ns,
            "record {idx} (step {}): total_ns ({}) < compute_ns ({})",
            rec.step,
            rec.total_ns,
            rec.compute_ns
        );
        expected_step += rec.count;
        total_count += rec.count;
    }
    assert_eq!(
        total_count, expected_steps,
        "sum(rec.count) must equal stats.steps"
    );
}

fn ring_model(n: usize, line_type: &str, partitioning: &str, h: f64, end: f64) -> Value {
    let w = 2.0 * std::f64::consts::PI * F;
    let length_km = if line_type == "bergeron_line" {
        50.0
    } else {
        10.0
    };
    let mut c = Vec::new();
    for k in 0..n {
        let next = (k + 1) % n;
        c.push(json!({
            "type": line_type,
            "name": format!("L{k}"),
            "buses": [format!("b{k}"), format!("b{next}")],
            "length_km": length_km,
            "per_km": {
                "type": "sequence",
                "r1_ohm_per_km": 0.03,
                "l1_h_per_km": 0.9e-3,
                "c1_f_per_km": 12.7e-9,
                "r0_ohm_per_km": 0.2,
                "l0_h_per_km": 3.0e-3,
                "c0_f_per_km": 7.0e-9
            }
        }));
        let (p, q, v) = (10e6, 3e6, 66e3);
        let s2 = p * p + q * q;
        let (r, x) = (v * v * p / s2, v * v * q / s2);
        c.push(json!({
            "type": "coupled_rl",
            "name": format!("LD{k}"),
            "buses": [format!("b{k}"), "gnd"],
            "impedance": {
                "type": "sequence",
                "r1_ohm": r,
                "l1_h": x / w,
                "r0_ohm": r,
                "l0_h": x / w
            }
        }));
        if k == 0 {
            c.push(json!({
                "type": "three_phase_source",
                "name": "G0",
                "bus": "g0",
                "line_voltage_rms_v": 11e3,
                "frequency_hz": F,
                "impedance": {
                    "type": "sequence",
                    "r1_ohm": 0.01,
                    "l1_h": 0.1 / w,
                    "r0_ohm": 0.01,
                    "l0_h": 0.1 / w
                }
            }));
            c.push(json!({
                "type": "three_phase_transformer",
                "name": "T0",
                "buses": ["b0", "g0"],
                "vector_group": "YNd11",
                "rated_voltage_kv": [66.0, 11.0],
                "rated_power_mva": 100.0,
                "rated_frequency_hz": F,
                "impedance_percent": 12.0,
                "resistance_percent": 0.3,
                "no_load_current_percent": 0.2,
                "no_load_loss_kw": 50.0
            }));
        }
    }
    let faulted = n / 2;
    c.push(json!({
        "type": "fault",
        "name": "F1",
        "bus": format!("b{faulted}"),
        "phases": ["a", "b", "c"],
        "ground": true,
        "start_time_s": 0.002,
        "clear_time_s": 0.004
    }));
    json!({
        "format": "openkeito-model",
        "version": "0.10",
        "name": format!("{line_type} ring of {n} buses"),
        "simulation": {
            "time_step_s": h,
            "end_time_s": end,
            "initialization": "steady_state",
            "partitioning": partitioning,
            "switching": "interpolated",
            "output_interval_steps": 1
        },
        "components": c,
        "outputs": [
            {"type": "bus_voltage", "bus": format!("b{faulted}")},
            {"type": "branch_current", "component": "F1"}
        ]
    })
}

fn pwm_inverters_model(
    n: usize,
    h: f64,
    end: f64,
    switching: &str,
    output_interval_steps: u64,
) -> Value {
    let seq = |r: f64, l: f64| {
        json!({
            "type": "sequence",
            "r1_ohm": r,
            "l1_h": l,
            "r0_ohm": r,
            "l0_h": l
        })
    };
    let mut c = vec![
        json!({
            "type": "three_phase_source",
            "name": "G0",
            "bus": "g",
            "line_voltage_rms_v": 400.0,
            "frequency_hz": F
        }),
        json!({
            "type": "coupled_rl",
            "name": "ZG",
            "buses": ["g", "b0"],
            "impedance": seq(0.02, 0.2e-3)
        }),
    ];
    let mut controls = Vec::new();
    for (ph, angle) in [("a", 0.0), ("b", -120.0), ("c", 120.0)] {
        controls.push(json!({
            "type": "sine_wave",
            "name": format!("m_{ph}"),
            "amplitude": 0.89,
            "frequency_hz": F,
            "phase_deg": 90.0 + 11.9 + angle
        }));
    }
    let phase_step = 360.0 / n as f64;
    for k in 0..n {
        let (dcp, dcn, sw, b) = (
            format!("dcp{k}"),
            format!("dcn{k}"),
            format!("sw{k}"),
            format!("b{k}"),
        );
        c.push(json!({
            "type": "voltage_source",
            "name": format!("EP{k}"),
            "nodes": [dcp, "gnd"],
            "waveform": {"type": "dc", "value": 375.0}
        }));
        c.push(json!({
            "type": "voltage_source",
            "name": format!("EN{k}"),
            "nodes": [dcn, "gnd"],
            "waveform": {"type": "dc", "value": -375.0}
        }));
        c.push(json!({
            "type": "coupled_rl",
            "name": format!("LF{k}"),
            "buses": [sw, b],
            "impedance": seq(0.2, 2e-3)
        }));
        c.push(json!({
            "type": "coupled_rl",
            "name": format!("LD{k}"),
            "buses": [b, "gnd"],
            "impedance": seq(3.2, 1e-3)
        }));
        c.push(json!({
            "type": "bergeron_line",
            "name": format!("L{k}"),
            "buses": [b, format!("b{}", (k + 1) % n)],
            "length_km": 50.0,
            "per_km": {
                "type": "sequence",
                "r1_ohm_per_km": 0.03,
                "l1_h_per_km": 0.9e-3,
                "c1_f_per_km": 12.7e-9,
                "r0_ohm_per_km": 0.2,
                "l0_h_per_km": 3.0e-3,
                "c0_f_per_km": 7.0e-9
            }
        }));
        let carrier = format!("carrier{k}");
        controls.push(json!({
            "type": "triangle_wave",
            "name": carrier,
            "frequency_hz": 2450.0,
            "minimum": -1.0,
            "maximum": 1.0,
            "phase_deg": phase_step * k as f64
        }));
        for ph in ["a", "b", "c"] {
            let node = format!("{sw}.{ph}");
            let (gp, gn) = (format!("gp{k}{ph}"), format!("gn{k}{ph}"));
            c.push(json!({
                "type": "controlled_switch",
                "name": format!("SP{k}{ph}"),
                "nodes": [dcp, node],
                "gate": gp
            }));
            c.push(json!({
                "type": "controlled_switch",
                "name": format!("SN{k}{ph}"),
                "nodes": [node, dcn],
                "gate": gn
            }));
            c.push(json!({
                "type": "diode",
                "name": format!("DP{k}{ph}"),
                "nodes": [node, dcp]
            }));
            c.push(json!({
                "type": "diode",
                "name": format!("DN{k}{ph}"),
                "nodes": [dcn, node]
            }));
            controls.push(json!({
                "type": "comparator",
                "name": gp,
                "inputs": [format!("m_{ph}"), carrier]
            }));
            controls.push(json!({
                "type": "comparator",
                "name": gn,
                "inputs": [carrier, format!("m_{ph}")]
            }));
        }
    }
    json!({
        "format": "openkeito-model",
        "version": "0.10",
        "name": format!("{n} PWM inverters on 50 km Bergeron lines"),
        "simulation": {
            "time_step_s": h,
            "end_time_s": end,
            "switching": switching,
            "partitioning": "every_line",
            "output_interval_steps": output_interval_steps
        },
        "components": c,
        "controls": controls,
        "outputs": [
            {"type": "branch_current", "component": "LF0"},
            {"type": "bus_voltage", "bus": format!("b{}", n / 2)}
        ]
    })
}

#[test]
fn undivided_circuits_match_bit_for_bit_with_observer() {
    // 1) Passive pi-line ring with fault (undivided).
    let pi_ring = ring_model(4, "pi_line", "off", 10e-6, 0.006);
    let (base_sig, base_stats) = run_normal(&pi_ring, 1);
    assert_eq!(base_stats.parts, 1);

    let (obs_none_sig, _, rec_none) = run_observed(&pi_ring, 1, None);
    let (obs_one_sig, _, rec_one) = run_observed(&pi_ring, 1, Some(1));
    let (obs_zero_sig, _, rec_zero) = run_observed(&pi_ring, 1, Some(0));

    assert_eq!(base_sig, obs_none_sig);
    assert_eq!(base_sig, obs_one_sig);
    assert_eq!(base_sig, obs_zero_sig);
    assert!(rec_none.iter().all(|r| r.count == 1));
    assert!(rec_one.iter().all(|r| r.count == 1));
    assert!(rec_zero.iter().all(|r| r.count == 1));

    // 2) Interpolated buck converter (undivided, > 256 steps so OUTPUT_BATCH flushes).
    let buck_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/buck_interpolated.json");
    let buck_text = std::fs::read_to_string(buck_path).expect("reads buck_interpolated.json");
    let mut buck: Value = serde_json::from_str(&buck_text).expect("parses JSON");
    buck["simulation"]["end_time_s"] = json!(0.004);

    let (buck_base, _) = run_normal(&buck, 1);
    let (buck_obs, _, buck_recs) = run_observed(&buck, 1, None);
    let (buck_obs_1, _, buck_recs_1) = run_observed(&buck, 1, Some(1));
    assert_eq!(buck_base, buck_obs);
    assert_eq!(buck_base, buck_obs_1);
    assert_eq!(buck_recs.len() as u64, buck_base.steps);
    assert_eq!(buck_recs_1.len() as u64, buck_base.steps);
}

#[test]
fn bergeron_divided_circuit_matches_bit_for_bit_with_observer() {
    let model = ring_model(4, "bergeron_line", "every_line", 10e-6, 0.006);
    let (base_1t, base_stats_1t) = run_normal(&model, 1);
    let (base_2t, base_stats_2t) = run_normal(&model, 2);
    assert_eq!(base_stats_1t.parts, 4);
    assert_eq!(base_stats_2t.parts, 4);
    assert_eq!(base_1t, base_2t);

    let (obs_none_sig, _, _) = run_observed(&model, 2, None);
    let (obs_one_sig, _, rec_one) = run_observed(&model, 2, Some(1));
    let (obs_zero_sig, _, rec_zero) = run_observed(&model, 2, Some(0));

    assert_eq!(base_1t, obs_none_sig);
    assert_eq!(base_1t, obs_one_sig);
    assert_eq!(base_1t, obs_zero_sig);
    assert!(rec_one.iter().all(|r| r.count == 1));
    assert!(rec_zero.iter().all(|r| r.count == 1));
}

#[test]
fn windowed_pwm_inverters_chunking_control_and_bit_identity() {
    for (switching, interval) in [
        ("interpolated", 1u64),
        ("grid", 1u64),
        ("interpolated", 5u64),
    ] {
        let model = pwm_inverters_model(4, 10e-6, 0.005, switching, interval);

        let (base_1t, stats_1t) = run_normal(&model, 1);
        let (base_2t, stats_2t) = run_normal(&model, 2);
        assert_eq!(stats_1t.parts, 4, "{switching} interval={interval}");
        assert_eq!(stats_2t.parts, 4, "{switching} interval={interval}");
        assert_eq!(base_1t, base_2t, "{switching} interval={interval} 1T vs 2T");

        let (obs_default_sig, _, recs_default) = run_observed(&model, 2, None);
        let (obs_one_sig, _, recs_one) = run_observed(&model, 2, Some(1));
        let (obs_zero_sig, _, recs_zero) = run_observed(&model, 2, Some(0));
        let (obs_four_sig, _, recs_four) = run_observed(&model, 2, Some(4));

        // Windowed Stage B activates under default (max_chunk = None) on 2 threads.
        assert!(
            recs_default.iter().any(|r| r.count >= 2),
            "{switching} interval={interval}: expected windowed chunk (count >= 2) with max_chunk = None"
        );
        // max_chunk = Some(1) and Some(0) force L = 1 on every single step.
        assert!(
            recs_one.iter().all(|r| r.count == 1),
            "{switching} interval={interval}: expected all count == 1 with max_chunk = Some(1)"
        );
        assert!(
            recs_zero.iter().all(|r| r.count == 1),
            "{switching} interval={interval}: expected all count == 1 with max_chunk = Some(0)"
        );
        // max_chunk = Some(4) caps chunks to at most 4 while still allowing chunks >= 2.
        assert!(
            recs_four.iter().all(|r| r.count <= 4) && recs_four.iter().any(|r| r.count >= 2),
            "{switching} interval={interval}: expected 2 <= max(count) <= 4 with max_chunk = Some(4)"
        );

        // Bit-identical rows, events, and solver counts across every mode.
        assert_eq!(
            base_1t, obs_default_sig,
            "{switching} interval={interval}: base vs observed(None)"
        );
        assert_eq!(
            base_1t, obs_one_sig,
            "{switching} interval={interval}: base vs observed(Some(1))"
        );
        assert_eq!(
            base_1t, obs_zero_sig,
            "{switching} interval={interval}: base vs observed(Some(0))"
        );
        assert_eq!(
            base_1t, obs_four_sig,
            "{switching} interval={interval}: base vs observed(Some(4))"
        );
    }
}

#[test]
fn total_ns_captures_output_flush_delay_beyond_compute_ns() {
    // OUTPUT_BATCH = 256: with output_interval_steps = 1, t = 0 takes slot 0 and
    // step 254 completes the 256th row, triggering flush_output inside run_steps.
    // Sleeping once inside the sink during that flush must show up in total_ns
    // but not in compute_ns on both the single-step (L = 1) and windowed-chunk
    // (L >= 2) paths.
    const SLEEP_MS: u64 = 5;
    const MIN_OVERHEAD_NS: u64 = 1_000_000;

    // 1) Single-step path (undivided buck converter, 400 steps).
    let buck_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/buck_interpolated.json");
    let buck_text = std::fs::read_to_string(buck_path).expect("reads buck_interpolated.json");
    let mut buck: Value = serde_json::from_str(&buck_text).expect("parses JSON");
    buck["simulation"]["end_time_s"] = json!(0.004);
    buck["simulation"]["output_interval_steps"] = json!(1);
    let loaded = openkeito_model::load_str(&buck.to_string()).expect("valid buck model");
    let sim = Simulator::from_model(&loaded.model).expect("builds buck");
    let mut rows_seen = 0u64;
    let mut records = Vec::new();
    let (stats, res) = sim.run_with_step_observer(
        |_, _| {
            rows_seen += 1;
            if rows_seen == 256 {
                std::thread::sleep(Duration::from_millis(SLEEP_MS));
            }
            Ok(())
        },
        |rec| records.push(rec),
    );
    res.expect("single-step run with slow sink completed");
    assert_record_invariants(&records, stats.steps);
    let max_overhead = records
        .iter()
        .map(|r| r.total_ns - r.compute_ns)
        .max()
        .unwrap_or(0);
    assert!(
        max_overhead >= MIN_OVERHEAD_NS,
        "single-step path must include sink flush delay in total_ns (max total_ns - compute_ns = {max_overhead} ns, expected >= {MIN_OVERHEAD_NS} ns)"
    );

    // 2) Windowed multi-step chunk path (4 PWM inverters on 2 threads, 500 steps).
    let pwm = pwm_inverters_model(4, 10e-6, 0.005, "interpolated", 1);
    let loaded = openkeito_model::load_str(&pwm.to_string()).expect("valid pwm model");
    let mut sim = Simulator::from_model(&loaded.model).expect("builds pwm");
    sim.use_threads(2);
    let mut rows_seen = 0u64;
    let mut chunk_records = Vec::new();
    let (stats, res) = sim.run_with_step_observer(
        |_, _| {
            rows_seen += 1;
            if rows_seen == 256 {
                std::thread::sleep(Duration::from_millis(SLEEP_MS));
            }
            Ok(())
        },
        |rec| chunk_records.push(rec),
    );
    res.expect("windowed-chunk run with slow sink completed");
    assert_record_invariants(&chunk_records, stats.steps);
    assert!(
        chunk_records.iter().any(|r| r.count >= 2),
        "expected windowed multi-step chunks to run on 2 threads"
    );
    let max_chunk_overhead = chunk_records
        .iter()
        .filter(|r| r.count >= 2)
        .map(|r| r.total_ns - r.compute_ns)
        .max()
        .unwrap_or(0);
    assert!(
        max_chunk_overhead >= MIN_OVERHEAD_NS,
        "windowed-chunk path must include sink flush delay in total_ns (max total_ns - compute_ns = {max_chunk_overhead} ns, expected >= {MIN_OVERHEAD_NS} ns)"
    );
}
