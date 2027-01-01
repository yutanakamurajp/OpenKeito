//! End-to-end checks of the `openkeito` command.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn openkeito(args: &[&str]) -> (Value, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(args)
        .output()
        .expect("openkeito starts");
    let text = String::from_utf8(out.stdout).expect("output is UTF-8");
    let json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"));
    (json, out.status.code().expect("exit code"))
}

fn example(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
        .display()
        .to_string()
}

/// A fresh directory under the build's temporary folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn run_writes_a_csv_that_matches_the_analytic_solution() {
    let dir = scratch("run_rlc");
    let out = dir.join("out");
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    assert_eq!(summary["result"]["rows"], 10001);
    assert_eq!(summary["result"]["columns"][0]["name"], "V(n3)");
    assert_eq!(summary["result"]["columns"][1]["unit"], "A");
    // The steps, t = 0+ and its second solution.
    assert_eq!(summary["solver"]["factorizations"], 3);
    assert_eq!(summary["model"]["sha256"].as_str().unwrap().len(), 64);
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("summary.json")).unwrap()).unwrap();
    assert_eq!(on_disk, summary);

    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("time_s,V(n3),I(L1)"));
    let (r, l, c): (f64, f64, f64) = (10.0, 0.01, 1e-6);
    let a = r / (2.0 * l);
    let wd = (1.0 / (l * c) - a * a).sqrt();
    let mut rows = 0;
    let mut worst: f64 = 0.0;
    for line in lines {
        let v: Vec<f64> = line.split(',').map(|s| s.parse().unwrap()).collect();
        assert_eq!(v.len(), 3);
        let t = v[0];
        let exact = 1.0 - (-a * t).exp() * ((wd * t).cos() + a / wd * (wd * t).sin());
        worst = worst.max((v[1] - exact).abs());
        rows += 1;
    }
    assert_eq!(rows, 10001);
    assert!(worst < 5e-4, "largest deviation {worst}");

    // A second run into the same directory is refused.
    let (again, code) = openkeito(&["run", &example("rlc.json"), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert_eq!(again["errors"][0]["code"], "E300");
}

#[test]
fn run_reports_switch_events() {
    let dir = scratch("run_breaker");
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        &example("rl_breaker.json"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    let events = summary["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["action"], "close");
    assert_eq!(events[0]["component"], "CB1");
    assert_eq!(events[1]["action"], "open");
    let opened = events[1]["time_s"].as_f64().unwrap();
    assert!(opened > 0.052 && opened < 0.063, "{opened}");
}

#[test]
fn validate_explains_what_to_fix() {
    let dir = scratch("validate");
    let bad = dir.join("bad.json");
    let text = std::fs::read_to_string(example("rlc.json"))
        .unwrap()
        .replace("\"capacitance_f\": 1e-6", "\"capacitance_f\": 1.1141-6");
    std::fs::write(&bad, text).unwrap();
    let (report, code) = openkeito(&["validate", bad.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert_eq!(report["valid"], false);
    assert_eq!(report["errors"][0]["code"], "E001");
    assert!(report["errors"][0]["hint"]
        .as_str()
        .unwrap()
        .contains("exponent letter"));

    let (report, code) = openkeito(&["validate", &example("rlc.json")]);
    assert_eq!(code, 0);
    assert_eq!(report["valid"], true);
    assert_eq!(report["steps"], 10000);
}

#[test]
fn validate_finds_a_measurement_of_a_current_the_component_does_not_have() {
    // Found without building the circuit: the same report as that of a run.
    let dir = scratch("validate_measurement");
    let mut model: Value =
        serde_json::from_str(&std::fs::read_to_string(example("three_phase_fault.json")).unwrap())
            .unwrap();
    model["version"] = "0.5".into();
    model["controls"] = serde_json::json!([
        {"type": "measurement", "name": "m",
         "quantity": {"type": "branch_current", "component": "LINE1", "phase": "a"}},
    ]);
    let path = dir.join("model.json");
    std::fs::write(&path, model.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", path.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert_eq!(report["valid"], false);
    // The report lists the warnings with the errors.
    let errors: Vec<&Value> = report["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["severity"] == "error")
        .collect();
    assert_eq!(errors.len(), 1, "{report}");
    assert_eq!(errors[0]["code"], "E173");
    assert_eq!(errors[0]["path"], "controls[0].quantity");
    let hint = errors[0]["hint"].as_str().unwrap();
    assert!(
        hint.contains("I(LINE1.0.a)") && !hint.contains("  "),
        "{hint}"
    );
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    assert_eq!(summary["errors"], report["errors"]);
}

#[test]
fn the_summary_counts_the_passes_of_closed_control_loops() {
    let dir = scratch("control_loops");
    let run = |name: &str| {
        let out = dir.join(name);
        let (summary, code) = openkeito(&[
            "run",
            &example(&format!("{name}.json")),
            "--out",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "{summary}");
        let solver = &summary["solver"];
        (
            solver["steps"].as_u64().unwrap(),
            solver["control_loop_iterations"].as_u64().unwrap(),
        )
    };
    // The loop of the PLL (phase detector, PI, integrator) settles in two
    // or three further passes at every grid point.
    let (steps, passes) = run("pll");
    assert!(
        passes >= steps && passes <= 4 * steps,
        "{passes} in {steps}"
    );
    // Blocks in a chain are evaluated once.
    assert_eq!(run("control_blocks").1, 0);
}

#[test]
fn a_failed_run_keeps_a_summary_with_the_cause() {
    let dir = scratch("failed");
    let model = dir.join("hanging.json");
    std::fs::write(
        &model,
        r#"{"format": "openkeito-model", "version": "0.1",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
            "components": [
              {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": true,
               "open_time_s": 1e-5, "open_at_current_zero": false},
              {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0}
            ]}"#,
    )
    .unwrap();
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    // Validation only warns of a node that floats after an opening (W143);
    // one that floats from the start is rejected before the run (E143).
    assert_eq!(code, 1);
    assert_eq!(summary["status"], "failed");
    assert_eq!(summary["errors"][0]["code"], "E200");
    assert_eq!(summary["errors"][0]["path"], "V(n1)");
    assert_eq!(summary["warnings"][0]["code"], "W143");
    assert!(out.join("summary.json").exists());
}

#[test]
fn schema_and_components_are_machine_readable() {
    let (schema, code) = openkeito(&["schema"]);
    assert_eq!(code, 0);
    assert!(schema["properties"]["simulation"].is_object());
    let (components, code) = openkeito(&["components"]);
    assert_eq!(code, 0);
    let of = |category: &str| -> Vec<String> {
        components
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["category"] == category)
            .map(|c| c["type"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        of("circuit"),
        [
            "resistor",
            "inductor",
            "capacitor",
            "voltage_source",
            "current_source",
            "switch",
            "diode",
            "controlled_switch",
            "thyristor",
            "three_phase_source",
            "coupled_rl",
            "pi_line",
            "transformer",
            "three_phase_transformer",
            "fault",
            "three_phase_load",
            "three_phase_current_source",
            "three_phase_ideal_transformer",
            "nonlinear_resistor",
            "nonlinear_inductor",
            "bergeron_line",
            "controlled_voltage_source",
            "controlled_current_source",
            "three_phase_controlled_source",
            "three_phase_controlled_current_source",
            "synchronous_machine",
            "grid_following_converter",
            "vcvs",
            "vccs",
            "cccs",
            "ccvs",
            "grid_forming_converter",
            "controlled_resistor",
            "frequency_dependent_line",
            "two_level_bridge",
            "three_phase_switch",
            "electrolyzer_stack",
            "voltage_dependent_load",
            "phase_domain_line",
            "controlled_inductor",
            "controlled_capacitor",
            "induction_machine"
        ]
    );
    assert_eq!(
        of("control"),
        [
            "constant",
            "gain",
            "sum",
            "triangle_wave",
            "comparator",
            "pi",
            "measurement",
            "transfer_function",
            "integrator",
            "lag",
            "lead_lag",
            "delay",
            "limiter",
            "rate_limiter",
            "dead_band",
            "piecewise_linear",
            "product",
            "quotient",
            "function",
            "expression",
            "selector",
            "initial_value",
            "step",
            "ramp",
            "sine_wave",
            "time_series",
            "abc_to_dq0",
            "dq0_to_abc",
            "pll",
            "three_phase_measurement",
            "dq_limiter",
            "pi_dq",
            "dll",
            "timer",
            "flip_flop",
            "hysteresis",
            "sample_hold",
            "sampler",
            "derivative",
            "table_2d",
            "frequency_meter",
            "positive_sequence"
        ]
    );
}

#[test]
fn a_switching_run_writes_all_events_to_a_csv_and_a_summary_of_them() {
    let dir = scratch("run_buck");
    let out = dir.join("out");
    let (summary, code) =
        openkeito(&["run", &example("buck.json"), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    assert_eq!(summary["warnings"].as_array().unwrap().len(), 0);
    // 200 periods: S1 and D1 change twice in each.
    let count = summary["event_count"].as_u64().unwrap();
    assert!(count >= 800, "{count}");
    assert_eq!(summary["events"].as_array().unwrap().len(), 100);
    assert_eq!(summary["events_truncated"], true);
    assert!(summary["event_counts"]["S1"]["close"].as_u64().unwrap() >= 200);
    assert!(summary["event_counts"]["D1"]["open"].as_u64().unwrap() >= 199);
    let solver = &summary["solver"];
    assert!(solver["resolves"].as_u64().unwrap() > 0);
    assert!(solver["max_resolves_per_step"].as_u64().unwrap() <= 2);
    assert_eq!(solver["cycle_fallbacks"], 0);
    for key in ["build_s", "factorize_s", "solve_s", "output_s", "run_s"] {
        assert!(summary["timing"][key].as_f64().unwrap() >= 0.0, "{key}");
    }
    let csv = std::fs::read_to_string(out.join("events.csv")).unwrap();
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("time_s,component,action,interrupted_current_a")
    );
    assert_eq!(lines.count() as u64, count);
    assert_eq!(summary["result"]["columns"][4]["name"], "S(pwm)");
    assert_eq!(summary["result"]["columns"][4]["kind"], "signal");
}

#[test]
fn output_interval_steps_thins_the_rows() {
    let dir = scratch("run_buck_pi");
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        &example("buck_pi.json"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["simulation"]["output_interval_steps"], 10);
    // 1e5 steps, one row every 10 steps and the row at t = 0.
    assert_eq!(summary["result"]["rows"], 10001);
    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    let second: Vec<f64> = csv
        .lines()
        .nth(2)
        .unwrap()
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    assert!((second[0] - 1e-5).abs() < 1e-15);
    // The PI holds 30 V: the average over the last 20 ms.
    let tail: Vec<f64> = csv
        .lines()
        .skip(1)
        .map(|l| {
            l.split(',')
                .map(|s| s.parse::<f64>().unwrap())
                .collect::<Vec<_>>()
        })
        .filter(|v| v[0] >= 0.08 - 1e-12 && v[0] < 0.1 - 1e-12)
        .map(|v| v[1])
        .collect();
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    assert!((mean - 30.0).abs() < 0.1, "{mean}");
}

#[test]
fn a_three_phase_run_names_the_phase_columns_and_fault_events() {
    let dir = scratch("run_three_phase");
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        &example("three_phase_fault.json"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    let columns: Vec<&str> = summary["result"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        columns,
        [
            "V(b2.a)",
            "V(b2.b)",
            "V(b2.c)",
            "V(b3.a)",
            "V(b3.b)",
            "V(b3.c)",
            "I(F1.a)",
            "I(F1.g)",
            "I(T1.0.a)",
            "I(T1.0.b)",
            "I(T1.0.c)",
            "I(T1.1.a)",
            "I(T1.1.b)",
            "I(T1.1.c)"
        ]
    );
    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    assert!(csv.starts_with("time_s,V(b2.a),V(b2.b),V(b2.c),V(b3.a)"));
    // The fault phase closes at 0.1 s and opens at its first current zero
    // after the command at 0.2 s, within half a period.
    let events = summary["events"].as_array().unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(
        (
            events[0]["component"].as_str(),
            events[0]["action"].as_str()
        ),
        (Some("F1.a"), Some("close"))
    );
    assert_eq!(events[0]["time_s"].as_f64(), Some(0.1));
    assert_eq!(events[1]["action"], "open");
    let opened = events[1]["time_s"].as_f64().unwrap();
    assert!(opened > 0.2 && opened < 0.211, "{opened}");
}

#[test]
fn a_run_from_the_steady_state_reports_it_and_writes_the_phasors() {
    let dir = scratch("run_steady_state");
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        &example("three_phase_fault.json"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["simulation"]["initialization"], "steady_state");
    let init = &summary["initialization"];
    assert_eq!(init["frequency_hz"], 50.0);
    // Compared until the fault starts at 0.1 s.
    assert_eq!(init["checked_until_s"], 0.1);
    assert!(init["relative_voltage_deviation"].as_f64().unwrap() < 1e-4);
    assert!(init["relative_current_deviation"].as_f64().unwrap() < 1e-4);
    let phasors = std::fs::read_to_string(out.join("phasors.csv")).unwrap();
    let mut lines = phasors.lines();
    assert_eq!(lines.next(), Some("quantity,unit,rms,angle_deg,real,imag"));
    assert!(phasors.contains("\nV(b2.a),V,"));
    assert!(phasors.contains("\nI(T1.0.a),A,"));
}

#[test]
fn scan_writes_the_impedances_over_frequency() {
    let dir = scratch("scan");
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "scan",
        &example("three_phase_fault.json"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    assert_eq!(summary["command"], "scan");
    assert_eq!(summary["result"]["rows"], 250);
    assert_eq!(summary["frequency_scan"]["first_hz"], 10.0);
    assert_eq!(summary["frequency_scan"]["last_hz"], 2500.0);
    let columns: Vec<&str> = summary["result"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        columns[..4],
        ["Zmag(b2.a)", "Zdeg(b2.a)", "Zmag(b3.a)", "Zdeg(b3.a)"]
    );
    assert!(columns.contains(&"Z0mag(b2)"));
    assert_eq!(summary["result"]["columns"][0]["unit"], "ohm");
    assert_eq!(summary["result"]["columns"][1]["unit"], "deg");
    assert!(columns.contains(&"Zmag(b2.a;b3.a)"));
    let csv = std::fs::read_to_string(out.join("scan.csv")).unwrap();
    assert!(csv.starts_with("frequency_hz,Zmag(b2.a),Zdeg(b2.a),"));
    assert_eq!(csv.lines().count(), 251);
    // The header splits into as many fields as every row.
    let fields: Vec<usize> = csv.lines().map(|l| l.split(',').count()).collect();
    assert!(
        fields.iter().all(|&n| n == columns.len() + 1),
        "{:?}",
        &fields[..3]
    );

    // A model without frequency_scan cannot be scanned.
    let (summary, code) = openkeito(&[
        "scan",
        &example("rlc.json"),
        "--out",
        dir.join("none").to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    assert_eq!(summary["errors"][0]["code"], "E190");
}

/// A batch of three cases: a model file, the same model written out with
/// another end time, and a case whose model is invalid.
fn write_batch(dir: &Path) -> PathBuf {
    let rlc: Value =
        serde_json::from_str(&std::fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
    let mut short = rlc.clone();
    short["simulation"]["end_time_s"] = serde_json::json!(0.005);
    let mut broken = rlc.clone();
    broken["components"][1]["resistance_ohm"] = serde_json::json!(-1.0);
    std::fs::copy(example("rlc.json"), dir.join("rlc.json")).unwrap();
    let batch = serde_json::json!({
        "format": "openkeito-batch", "version": "0.1", "name": "three cases",
        "cases": [
            {"name": "from_file", "model": "rlc.json"},
            {"name": "inline", "model": short},
            {"name": "broken", "model": broken}
        ]
    });
    let path = dir.join("batch.json");
    std::fs::write(&path, batch.to_string()).unwrap();
    path
}

#[test]
fn batch_runs_every_case_into_its_own_directory() {
    let dir = scratch("batch");
    let batch = write_batch(&dir);
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "batch",
        batch.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--jobs",
        "2",
    ]);
    // One invalid case: the batch fails, the other cases complete.
    assert_eq!(code, 1, "{summary}");
    assert_eq!(summary["status"], "failed");
    assert_eq!(summary["jobs"], 2);
    assert_eq!(
        summary["counts"],
        serde_json::json!({"completed": 2, "failed": 0, "invalid": 1})
    );
    let cases = summary["cases"].as_array().unwrap();
    assert_eq!(cases[0]["name"], "from_file");
    assert_eq!(cases[0]["status"], "completed");
    assert_eq!(cases[2]["status"], "invalid");
    assert_eq!(cases[2]["errors"][0]["code"], "E130");
    for case in ["from_file", "inline"] {
        let s: Value = serde_json::from_str(
            &std::fs::read_to_string(out.join(case).join("summary.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(s["status"], "completed");
        let model_json: Value = serde_json::from_str(
            &std::fs::read_to_string(out.join(case).join("model.json")).unwrap(),
        )
        .unwrap();
        assert!(model_json["components"].is_array());
    }
    // The inline case ran to 5 ms at 1 us steps: 5001 rows.
    let inline: Value = serde_json::from_str(
        &std::fs::read_to_string(out.join("inline").join("summary.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(inline["result"]["rows"], 5001);
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("batch-summary.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk, summary);
    // Metrics: one row per case and column; the invalid case has none.
    let metrics = std::fs::read_to_string(out.join("batch-metrics.csv")).unwrap();
    let mut lines = metrics.lines();
    assert_eq!(
        lines.next(),
        Some("case,status,column,unit,min,max,max_abs,last")
    );
    let rows: Vec<&str> = lines.collect();
    assert_eq!(rows.len(), 2 + 2 + 1, "{metrics}");
    assert!(rows[0].starts_with("from_file,completed,V(n3),V,"));
    assert_eq!(rows[4], "broken,invalid,,,,,,");
    // The capacitor of the RLC step response overshoots 1 V.
    let max: f64 = rows[0].split(',').nth(5).unwrap().parse().unwrap();
    assert!(max > 1.0 && max < 2.0, "{max}");

    // A second batch into the same directory is refused.
    let (again, code) = openkeito(&[
        "batch",
        batch.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    assert_eq!(again["errors"][0]["code"], "E300");
}

#[test]
fn parallel_and_sequential_batches_give_the_same_bits() {
    let dir = scratch("batch_parallel");
    let batch = write_batch(&dir);
    let run = |jobs: &str| {
        let out = dir.join(format!("jobs{jobs}"));
        let (summary, _) = openkeito(&[
            "batch",
            batch.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--jobs",
            jobs,
        ]);
        assert_eq!(summary["jobs"].as_u64().unwrap().to_string(), jobs);
        out
    };
    let (one, four) = (run("1"), run("4"));
    for case in ["from_file", "inline"] {
        for file in ["result.csv", "events.csv"] {
            let a = std::fs::read(one.join(case).join(file)).unwrap();
            let b = std::fs::read(four.join(case).join(file)).unwrap();
            assert!(a == b, "{case}/{file} differs");
        }
    }
    assert_eq!(
        std::fs::read(one.join("batch-metrics.csv")).unwrap(),
        std::fs::read(four.join("batch-metrics.csv")).unwrap()
    );
}

#[test]
fn a_batch_with_more_jobs_than_cases_runs_on_one_thread_per_case() {
    // The largest --jobs that clap reads: the batch starts one thread per
    // case, not as many as it is asked for (up to 0.30.0, 65535 threads,
    // the most that the thread pool takes; a system that refused one of
    // them stopped the command with a panic, #8). The pool itself is
    // checked in the unit tests of batch.rs.
    let dir = scratch("batch_many_jobs");
    let batch = write_batch(&dir);
    let out = dir.join("out");
    let jobs = usize::MAX.to_string();
    let (summary, code) = openkeito(&[
        "batch",
        batch.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--jobs",
        &jobs,
    ]);
    assert_eq!(code, 1, "{summary}");
    assert_eq!(summary["jobs"].as_u64(), Some(usize::MAX as u64));
    assert_eq!(
        summary["counts"],
        serde_json::json!({"completed": 2, "failed": 0, "invalid": 1})
    );
}

#[test]
fn a_batch_file_is_checked_and_described() {
    let dir = scratch("batch_invalid");
    let path = dir.join("batch.json");
    std::fs::write(
        &path,
        r#"{"format": "openkeito-batch", "version": "0.1", "cases": [
            {"name": "a b", "model": "x.json"}, {"name": "c", "model": "x.json"}, {"name": "c", "model": "x.json"}]}"#,
    )
    .unwrap();
    let (summary, code) = openkeito(&[
        "batch",
        path.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    let codes: Vec<&str> = summary["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["E402", "E402"]);
    let (schema, code) = openkeito(&["schema", "--batch"]);
    assert_eq!(code, 0);
    assert!(
        schema.to_string().contains("openkeito-batch") || schema["properties"]["cases"].is_object()
    );
}

#[test]
fn run_summaries_carry_column_statistics() {
    let dir = scratch("statistics");
    let out = dir.join("out");
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 0);
    let stats = &summary["result"]["statistics"];
    assert_eq!(stats[0]["name"], "V(n3)");
    // The first row is t = 0+ (see docs/numerical-method.md).
    assert!(stats[0]["min"].as_f64().unwrap().abs() < 1e-12);
    let last = stats[0]["last"].as_f64().unwrap();
    assert!((last - 1.0).abs() < 0.05, "{last}");
}

#[test]
fn validate_checks_schedule_files() {
    let dir = scratch("schedule");
    let path = dir.join("day.json");
    let schedule = serde_json::json!({
        "format": "openkeito-schedule", "version": "0.1",
        "times": ["2026-11-21T00:00:00+09:00", "2026-11-21T01:00:00+09:00"],
        "series": [{"target": "gen/0", "quantity": "active_power_mw", "values": [250.0, 230.0]}]
    });
    std::fs::write(&path, schedule.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", path.to_str().unwrap()]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["valid"], true);
    assert_eq!(
        (report["times"].as_u64(), report["series"].as_u64()),
        (Some(2), Some(1))
    );

    let mut bad = schedule.clone();
    bad["times"][1] = Value::from("2026-11-21T01:00:00");
    std::fs::write(&path, bad.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", path.to_str().unwrap()]);
    assert_eq!(code, 2, "{report}");
    assert_eq!(report["errors"][0]["code"], "E502");
    assert_eq!(report["errors"][0]["path"], "times[1]");

    let (schema, code) = openkeito(&["schema", "--schedule"]);
    assert_eq!(code, 0);
    assert!(schema["properties"]["series"].is_object(), "{schema}");
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn force_replaces_the_whole_result_and_nothing_else() {
    let dir = scratch("force");
    let out = dir.join("out");
    let out_arg = out.to_str().unwrap();
    // A run from the steady state leaves phasors.csv.
    let (summary, code) = openkeito(&["run", &example("three_phase_fault.json"), "--out", out_arg]);
    assert_eq!(code, 0, "{summary}");
    assert!(out.join("phasors.csv").exists());
    std::fs::write(out.join("notes.txt"), "mine").unwrap();

    // Without --force nothing is touched.
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out_arg]);
    assert_eq!(code, 2);
    assert_eq!(summary["errors"][0]["code"], "E300");
    assert_eq!(summary["errors"][0]["path"], out_arg);
    assert!(out.join("phasors.csv").exists());

    // With --force the old result goes, also the files the new one lacks.
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out_arg, "--force"]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(
        file_names(&out),
        ["events.csv", "notes.txt", "result.csv", "summary.json"]
    );
    assert_eq!(
        std::fs::read_to_string(out.join("notes.txt")).unwrap(),
        "mine"
    );
}

#[test]
fn a_failed_run_reports_the_events_before_the_failure() {
    let dir = scratch("failed_events");
    let model = dir.join("opens.json");
    std::fs::write(
        &model,
        r#"{"format": "openkeito-model", "version": "0.1",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3},
            "components": [
              {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": true,
               "open_time_s": 5e-4, "open_at_current_zero": false},
              {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0}
            ]}"#,
    )
    .unwrap();
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    assert_eq!(summary["status"], "failed");
    assert_eq!(summary["errors"][0]["code"], "E200");
    assert_eq!(summary["event_count"], 1);
    assert_eq!(summary["events"][0]["component"], "SW1");
    assert_eq!(summary["solver"]["steps"], 5);
    let events = std::fs::read_to_string(out.join("events.csv")).unwrap();
    assert_eq!(events.lines().count(), 2);
}

#[test]
fn a_mistake_in_a_written_out_model_stays_with_its_case() {
    let dir = scratch("batch_inline_mistake");
    let rlc: Value =
        serde_json::from_str(&std::fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
    let mut misspelled = rlc.clone();
    misspelled["simulation"]["time_step"] = serde_json::json!(1e-6);
    let batch = serde_json::json!({
        "format": "openkeito-batch", "version": "0.1",
        "cases": [{"name": "good", "model": rlc}, {"name": "misspelled", "model": misspelled}]
    });
    let path = dir.join("batch.json");
    std::fs::write(&path, batch.to_string()).unwrap();
    let (path_arg, out) = (path.to_str().unwrap(), dir.join("out"));
    let out_arg = out.to_str().unwrap();
    let (summary, code) = openkeito(&["batch", path_arg, "--out", out_arg, "--jobs", "0"]);
    assert_eq!(code, 1, "{summary}");
    // --jobs 0 runs on one thread and says so.
    assert_eq!(summary["jobs"], 1);
    assert_eq!(summary["counts"]["completed"], 1);
    assert_eq!(summary["counts"]["invalid"], 1);
    let error = &summary["cases"][1]["errors"][0];
    assert_eq!(error["code"], "E001");
    assert!(
        error["message"].as_str().unwrap().contains("time_step"),
        "{error}"
    );

    // `validate` reads a batch file as one, with the models of its cases.
    let (report, code) = openkeito(&["validate", path_arg]);
    assert_eq!(code, 2);
    assert_eq!(report["valid"], false);
    assert_eq!(report["errors"][0]["code"], "E001");
    let at = report["errors"][0]["path"].as_str().unwrap();
    assert!(at.starts_with("case \"misspelled\": "), "{at}");
    let good = serde_json::json!({
        "format": "openkeito-batch", "version": "0.1", "name": "one",
        "cases": [{"name": "good", "model": rlc}]
    });
    std::fs::write(&path, good.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", path_arg]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["valid"], true);
    assert_eq!(report["cases"], 1);
    assert_eq!(report["batch"]["name"], "one");

    // A second batch into the same directory needs --force.
    let (summary, code) = openkeito(&["batch", path_arg, "--out", out_arg]);
    assert_eq!(code, 2);
    assert_eq!(summary["errors"][0]["code"], "E300");
    let (summary, code) = openkeito(&["batch", path_arg, "--out", out_arg, "--force"]);
    assert_eq!(code, 0, "{summary}");
}

#[test]
fn case_names_that_would_share_a_directory_are_refused() {
    let dir = scratch("batch_names");
    let path = dir.join("batch.json");
    std::fs::write(
        &path,
        r#"{"format": "openkeito-batch", "version": "0.1", "cases": [
            {"name": "Case", "model": "x.json"}, {"name": "case", "model": "x.json"},
            {"name": "batch-summary.json", "model": "x.json"}, {"name": "ok", "model": 3}]}"#,
    )
    .unwrap();
    let (summary, code) = openkeito(&[
        "batch",
        path.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    let found: Vec<(&str, &str)> = summary["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["code"].as_str().unwrap(), e["path"].as_str().unwrap()))
        .collect();
    assert_eq!(
        found,
        [
            ("E403", "cases[3].model"),
            ("E402", "cases[1].name"),
            ("E402", "cases[2].name")
        ]
    );
    assert!(!dir.join("out").exists());
}

#[test]
fn a_step_source_is_an_event() {
    let dir = scratch("step_event");
    let model = dir.join("step.json");
    std::fs::write(
        &model,
        r#"{"format": "openkeito-model", "version": "0.1",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3},
            "components": [
              {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
               "waveform": {"type": "step", "time_s": 1e-3, "before": 0.0, "after": 100.0}},
              {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
            ],
            "outputs": [{"type": "node_voltage", "node": "n1"}]}"#,
    )
    .unwrap();
    let out = dir.join("out");
    let (summary, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["events"][0]["action"], "step");
    assert_eq!(summary["events"][0]["component"], "E1");
    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    let value_at = |row: usize| -> f64 {
        let line = csv.lines().nth(row + 1).unwrap();
        line.split(',').nth(1).unwrap().parse().unwrap()
    };
    // The row at the time of the step still holds the value before it.
    assert_eq!((value_at(10), value_at(11)), (0.0, 100.0));
}

/// On Windows `"auto"` counts the processors of the affinity mask of the
/// process (`start /affinity`), not every processor of the machine, and the
/// rows stay the same. Inside a job that limits the processors, `start
/// /affinity` cannot give a process its mask (it runs it on the mask of the
/// job, or does not start it); the test then skips that mask.
#[cfg(windows)]
#[test]
fn auto_threads_follow_the_affinity_mask_of_the_process() {
    use std::os::windows::process::CommandExt;
    let dir = scratch("affinity");
    let exe = env!("CARGO_BIN_EXE_openkeito");
    let model = example("line_areas.json");
    // The window title first: `start` takes a quoted first argument for one.
    let start = |mask: u32, command: &str| {
        let mut cmd = Command::new("cmd");
        cmd.raw_arg(format!(
            "/c start \"openkeito\" /b /wait /affinity {mask:x} {command}"
        ))
        .stdin(Stdio::null());
        cmd
    };
    // Whether `start` gives a process the mask, as the process itself reads
    // it (PowerShell, not the code under test).
    let start_gives = |mask: u32| {
        let out = start(
            mask,
            "powershell -NoProfile -NonInteractive -Command [Diagnostics.Process]::GetCurrentProcess().ProcessorAffinity",
        )
        .output()
        .expect("cmd starts");
        let read = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if read != mask.to_string() {
            eprintln!("skipped: start /affinity {mask:x} gave the process the mask {read:?}");
        }
        read == mask.to_string()
    };
    let run = |name: &str, mask: Option<u32>| {
        let out = dir.join(name);
        let out_text = out.to_str().unwrap();
        let status = match mask {
            Some(mask) => start(
                mask,
                &format!("\"{exe}\" run \"{model}\" --threads auto --out \"{out_text}\""),
            )
            .stdout(Stdio::null())
            .status(),
            None => Command::new(exe)
                .args(["run", &model, "--threads", "auto", "--out", out_text])
                .stdout(Stdio::null())
                .status(),
        }
        .expect("openkeito starts");
        assert_eq!(status.code(), Some(0));
        let summary: Value =
            serde_json::from_str(&std::fs::read_to_string(out.join("summary.json")).unwrap())
                .unwrap();
        assert_eq!(summary["status"], "completed", "{summary}");
        // Passive parts skip `grid_point` and `plain_step` uses one thread for
        // parts this small, so `solver.threads` may stay 1 even when multiple
        // cores are in the affinity mask; `timing.thread_choice.candidates`
        // still caps at `available_threads().min(parts)`.
        let used = summary["solver"]["threads"].as_u64().unwrap();
        let max_threads = summary["timing"]
            .get("thread_choice")
            .and_then(|c| c["candidates"].as_array())
            .and_then(|a| a.last())
            .and_then(Value::as_u64)
            .unwrap_or(used);
        assert!((1..=max_threads).contains(&used), "{summary}");
        (max_threads, std::fs::read(out.join("result.csv")).unwrap())
    };
    let (threads, rows) = run("all", None);
    assert_eq!(threads as usize, openkeito_core::available_threads().min(3));
    // Processor 0 only: one thread, which the circuit of three parts would
    // otherwise get three of on a machine with three processors or more.
    if start_gives(1) {
        let (threads, one) = run("one", Some(1));
        assert_eq!(threads, 1);
        assert!(one == rows);
    }
    if std::thread::available_parallelism().map_or(1, |n| n.get()) >= 2 && start_gives(3) {
        let (threads, two) = run("two", Some(3));
        assert_eq!(threads, 2);
        assert!(two == rows);
    }
}

#[test]
fn the_summary_reports_the_parts_and_the_threads_of_a_divided_circuit() {
    let dir = scratch("line_areas");
    let run = |out: &str, more: &[&str]| {
        let out = dir.join(out);
        let mut args = vec!["run".to_string(), example("line_areas.json")];
        args.extend(["--out".to_string(), out.to_str().unwrap().to_string()]);
        args.extend(more.iter().map(|a| a.to_string()));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (summary, code) = openkeito(&args);
        assert_eq!(code, 0, "{summary}");
        (summary, std::fs::read(out.join("result.csv")).unwrap())
    };
    // Three areas joined by two lines; the model asks for two threads.
    // Passive parts skip `grid_point` and `plain_step` takes one thread for
    // parts this small, so `solver.threads` lies in `1..=cores.min(2)` and
    // follows `timing.thread_choice`, whose candidates are `[1, 2]` on a
    // machine with two cores or more.
    let (summary, rows) = run("model", &[]);
    assert_eq!(summary["simulation"]["partitioning"], "every_line");
    assert_eq!(summary["simulation"]["threads"], 2);
    assert_eq!(summary["solver"]["parts"], 3);
    assert_eq!(summary["solver"]["links"], 2);
    let cores = openkeito_core::available_threads() as u64;
    let used = summary["solver"]["threads"].as_u64().unwrap();
    assert!((1..=cores.min(2)).contains(&used), "{summary}");
    if cores >= 2 {
        let choice = &summary["timing"]["thread_choice"];
        assert_eq!(choice["candidates"], serde_json::json!([1, 2]));
        let chosen = choice["threads"].as_u64().unwrap();
        assert!(
            choice["candidates"]
                .as_array()
                .unwrap()
                .contains(&choice["threads"]),
            "{summary}"
        );
        if choice["searches"].as_u64() == Some(1) {
            assert_eq!(used, chosen, "{summary}");
        }
    } else {
        assert!(summary["timing"].get("thread_choice").is_none());
    }
    let unknowns = summary["solver"]["unknowns"].as_u64().unwrap();
    assert!(summary["solver"]["largest_part_unknowns"].as_u64().unwrap() < unknowns);
    assert_eq!(
        summary["warnings"].as_array().unwrap().len(),
        0,
        "{summary}"
    );
    // --threads replaces the number of the model; the rows do not change.
    let (summary, with_one) = run("one", &["--threads", "1"]);
    assert_eq!(summary["simulation"]["threads"], 1);
    assert!(rows == with_one);
    let (_, with_eight) = run("eight", &["--threads", "8"]);
    assert!(rows == with_eight);
    // "auto": as many as the machine offers, at most one per part.
    let (summary, with_auto) = run("auto", &["--threads", "auto"]);
    assert_eq!(summary["simulation"]["threads"], "auto");
    assert!(summary["solver"]["threads"].as_u64().unwrap() <= 3);
    assert!(rows == with_auto);

    // Threads for a circuit that is one part: a warning that says why.
    let model = dir.join("one_part.json");
    let text = std::fs::read_to_string(example("three_phase_fault.json")).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    m["version"] = "0.5".into();
    m["simulation"]["threads"] = 4.into();
    std::fs::write(&model, m.to_string()).unwrap();
    let out = dir.join("one_part");
    let (summary, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["solver"]["parts"], 1);
    assert_eq!(summary["solver"]["threads"], 1);
    let codes: Vec<&str> = summary["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"W301"), "{summary}");
    // threads: 0 is refused.
    m["simulation"]["threads"] = 0.into();
    std::fs::write(&model, m.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert_eq!(report["errors"][0]["code"], "E301");
    // "auto" is of format version 0.21.
    m["simulation"]["threads"] = "auto".into();
    std::fs::write(&model, m.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 2, "{report}");
    assert_eq!(report["errors"][0]["code"], "E102");
    assert_eq!(report["errors"][0]["path"], "simulation.threads");
    m["version"] = "0.21".into();
    std::fs::write(&model, m.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 0, "{report}");
}

/// `openkeito run` of a divided example with the given arguments and
/// environment variables: the summary.
fn thread_run(out: &Path, more: &[&str], envs: &[(&str, &str)]) -> Value {
    let mut args = vec!["run".to_string(), example("line_areas.json")];
    args.extend(["--out".to_string(), out.to_str().unwrap().to_string()]);
    args.extend(more.iter().map(|a| a.to_string()));
    let result = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(&args)
        .envs(envs.iter().copied())
        .output()
        .expect("openkeito starts");
    let summary: Value = serde_json::from_slice(&result.stdout).expect("a summary");
    assert_eq!(result.status.code(), Some(0), "{summary}");
    assert_eq!(summary["status"], "completed", "{summary}");
    summary
}

#[test]
fn the_summary_tells_how_the_threads_of_a_divided_run_were_chosen() {
    let dir = scratch("thread_choice");
    let summary = thread_run(&dir.join("auto"), &["--threads", "auto"], &[]);
    let steps = summary["solver"]["steps"].as_u64().unwrap();
    if openkeito_core::available_threads() >= 2 {
        let choice = &summary["timing"]["thread_choice"];
        let candidates: Vec<u64> = choice["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .map(|c| c.as_u64().unwrap())
            .collect();
        assert!(candidates.len() >= 2 && candidates[0] == 1, "{choice}");
        assert!(candidates.windows(2).all(|w| w[0] < w[1]));
        assert!(candidates.contains(&choice["threads"].as_u64().unwrap()));
        assert!(candidates.contains(&choice["guess"].as_u64().unwrap()));
        let searches = choice["searches"].as_u64().unwrap();
        let decisions = choice["decisions"].as_array().unwrap();
        assert!(searches >= 1 && decisions.len() as u64 == searches.min(8));
        assert_eq!(choice["decisions_truncated"], searches > 8);
        assert!(choice["measured_steps"].as_u64().unwrap() <= steps);
        let first = &decisions[0];
        assert!(first["step"].as_u64().unwrap() <= steps);
        let times = first["us_per_step"].as_object().unwrap();
        assert!(!times.is_empty());
        for (n, us) in times {
            assert!(candidates.contains(&n.parse::<u64>().unwrap()));
            assert!(us.as_f64().unwrap() > 0.0);
        }
        // `solver.threads` is still the most that solved a step.
        assert!(summary["solver"]["threads"].as_u64().unwrap() <= *candidates.last().unwrap());
    } else {
        assert!(summary["timing"].get("thread_choice").is_none());
    }
    // A run that does not search has no key (not null): one thread, the
    // threads of the run exactly, one part.
    let one = thread_run(&dir.join("one"), &["--threads", "1"], &[]);
    assert!(one["timing"].get("thread_choice").is_none(), "{one}");
    let exact = thread_run(
        &dir.join("exact"),
        &["--threads", "auto"],
        &[("OPENKEITO_EXACT_THREADS", "1")],
    );
    assert!(exact["timing"].get("thread_choice").is_none(), "{exact}");
    let whole = thread_run(
        &dir.join("whole"),
        &["--threads", "auto"],
        &[("OPENKEITO_WHOLE_SWITCHING", "1")],
    );
    assert!(whole["timing"].get("thread_choice").is_none(), "{whole}");
    let out = dir.join("rlc");
    let (rlc, code) = openkeito(&["run", &example("rlc.json"), "--out", out.to_str().unwrap()]);
    assert_eq!(code, 0, "{rlc}");
    assert!(rlc["timing"].get("thread_choice").is_none(), "{rlc}");
    // The rows do not depend on it.
    let rows = |name: &str| std::fs::read(dir.join(name).join("result.csv")).unwrap();
    assert!(rows("auto") == rows("one"));
}

#[test]
fn the_search_for_the_threads_can_be_made_once_or_not_at_all() {
    let dir = scratch("thread_search");
    // 35,000 steps: long enough for a second search after 16,384.
    let model = dir.join("long.json");
    let mut m: Value =
        serde_json::from_str(&std::fs::read_to_string(example("line_areas.json")).unwrap())
            .unwrap();
    m["simulation"]["end_time_s"] = 0.7.into();
    std::fs::write(&model, m.to_string()).unwrap();
    let run = |search: Option<&str>| {
        let out = dir.join(search.unwrap_or("default"));
        let mut args = vec!["run", model.to_str().unwrap(), "--threads", "2"];
        args.extend(["--out", out.to_str().unwrap()]);
        args.extend(search.iter().flat_map(|s| ["--thread-search", s]));
        let (summary, code) = openkeito(&args);
        assert_eq!(code, 0, "{summary}");
        let files = ["result.csv", "events.csv"].map(|f| std::fs::read(out.join(f)).unwrap());
        (summary, files)
    };
    let (default, files) = run(None);
    assert!(default["simulation"].get("thread_search").is_none());
    let mut counts = default["solver"].clone();
    counts["threads"] = Value::Null;
    for search in ["repeat", "once", "off"] {
        let (summary, same) = run(Some(search));
        assert!(same == files, "{search}");
        // The summary says what was asked for, when it is not the default.
        let asked = summary["simulation"].get("thread_search");
        assert_eq!(
            asked.and_then(Value::as_str),
            Some(search).filter(|s| *s != "repeat")
        );
        let mut solver = summary["solver"].clone();
        solver["threads"] = Value::Null;
        assert_eq!(solver, counts, "{search}");
        let searches = summary["timing"]
            .get("thread_choice")
            .map(|c| &c["searches"]);
        if openkeito_core::available_threads() < 2 || search == "off" {
            assert_eq!(searches, None, "{summary}");
        } else if search == "once" {
            assert_eq!(searches, Some(&1.into()), "{summary}");
        } else {
            assert!(searches.unwrap().as_u64().unwrap() >= 2, "{summary}");
        }
        if search == "off" {
            let cores = openkeito_core::available_threads();
            assert_eq!(summary["solver"]["threads"], cores.min(2), "{summary}");
        }
    }
    // Another word is refused by the command line, before anything is made.
    let out = dir.join("never");
    let result = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(["run", model.to_str().unwrap(), "--thread-search", "never"])
        .args(["--out", out.to_str().unwrap()])
        .output()
        .expect("openkeito starts");
    assert_eq!(result.status.code(), Some(2));
    assert!(!out.exists());
}

#[test]
fn a_run_with_an_output_thread_writes_the_same_files() {
    let dir = scratch("output_thread");
    for format in ["csv", "binary"] {
        let run = |name: &str, more: &[&str]| {
            let out = dir.join(format!("{name}-{format}"));
            let mut args = vec!["run".to_string(), example("rectifier.json")];
            args.extend(["--out".to_string(), out.to_str().unwrap().to_string()]);
            args.extend(["--result-format".to_string(), format.to_string()]);
            args.extend(more.iter().map(|a| a.to_string()));
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let (summary, code) = openkeito(&args);
            assert_eq!(code, 0, "{summary}");
            let file = if format == "csv" {
                "result.csv"
            } else {
                "result.okbin"
            };
            let files = [file, "events.csv"].map(|f| std::fs::read(out.join(f)).unwrap());
            (summary, files)
        };
        let (without, files) = run("without", &[]);
        let (with, same) = run("with", &["--output-thread"]);
        assert!(files == same, "{format}");
        assert_eq!(without["result"]["rows"], with["result"]["rows"]);
        assert_eq!(without["solver"], with["solver"]);
        assert!(without["timing"].get("output_thread").is_none());
        let report = with["timing"].get("output_thread");
        assert_eq!(report.is_some(), openkeito_core::available_threads() > 1);
        if let Some(report) = report {
            assert_eq!(report["rows_per_block"], 256);
            for key in ["waits", "wait_s", "write_s"] {
                assert!(report[key].as_f64().unwrap() >= 0.0, "{report}");
            }
        }
    }
}

/// A run that is killed while its output thread writes leaves no
/// summary.json, so what is there does not pass for a result.
#[test]
fn a_killed_run_with_an_output_thread_leaves_no_summary() {
    let dir = scratch("output_thread_killed");
    let model = dir.join("long.json");
    let mut m: Value =
        serde_json::from_str(&std::fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
    // Hours of computing.
    m["simulation"]["end_time_s"] =
        (m["simulation"]["time_step_s"].as_f64().unwrap() * 1e10).into();
    std::fs::write(&model, m.to_string()).unwrap();
    let out = dir.join("out");
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(["run", model.to_str().unwrap(), "--output-thread"])
        .args(["--out", out.to_str().unwrap()])
        .stdout(Stdio::null())
        .spawn()
        .expect("openkeito starts");
    let started = std::time::Instant::now();
    let written = || std::fs::metadata(out.join("result.csv")).map_or(0, |f| f.len());
    while written() < 100_000 && started.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let bytes = written();
    child.kill().expect("the run is still going on");
    child.wait().unwrap();
    assert!(bytes >= 100_000, "{bytes} bytes");
    assert!(!out.join("summary.json").exists());
}

#[test]
fn the_log_of_the_thread_choice_does_not_stop_a_run_whose_stderr_is_closed() {
    let dir = scratch("thread_log");
    // On the standard error stream while it is read.
    let out = dir.join("read");
    let result = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args([
            "run",
            &example("line_areas.json"),
            "--threads",
            "auto",
            "--out",
        ])
        .arg(&out)
        .env("OPENKEITO_THREAD_LOG", "1")
        .output()
        .expect("openkeito starts");
    assert_eq!(result.status.code(), Some(0));
    let log = String::from_utf8_lossy(&result.stderr);
    if openkeito_core::available_threads() >= 2 {
        assert!(log.contains("thread choice: candidates"), "{log}");
        assert!(log.contains("-> "), "{log}");
    }
    // Without a reader of the pipe: writing fails, the run goes on.
    let out = dir.join("closed");
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args([
            "run",
            &example("line_areas.json"),
            "--threads",
            "auto",
            "--out",
        ])
        .arg(&out)
        .env("OPENKEITO_THREAD_LOG", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("openkeito starts");
    drop(child.stderr.take());
    let mut text = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "{text}");
    let summary: Value = serde_json::from_str(&text).expect("a summary");
    assert_eq!(summary["status"], "completed");
    // Not set: nothing is written.
    let result = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args([
            "run",
            &example("line_areas.json"),
            "--threads",
            "auto",
            "--out",
        ])
        .arg(dir.join("quiet"))
        .env("OPENKEITO_THREAD_LOG", "0")
        .output()
        .expect("openkeito starts");
    assert!(!String::from_utf8_lossy(&result.stderr).contains("thread choice"));
}

/// The model of `benchmarks/` with eight PWM inverters on lines (a part
/// each) for 1100 steps, the carriers of inverters 1, 2, 4 and 6 four times
/// as fast: their parts are one group by work on two threads. The file in
/// `dir`.
fn fast_inverters(dir: &Path) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../benchmarks/models/pwm_inverters_8_divided.json");
    let mut model: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("the model")).expect("JSON");
    model["simulation"]["end_time_s"] = 0.011.into();
    for c in model["controls"].as_array_mut().expect("controls") {
        let name = c["name"].as_str().unwrap_or_default().to_string();
        if ["carrier1", "carrier2", "carrier4", "carrier6"].contains(&name.as_str()) {
            c["frequency_hz"] = 9800.0.into();
        }
    }
    let file = dir.join("fast_inverters.json");
    std::fs::write(&file, model.to_string()).unwrap();
    file.to_str().unwrap().to_string()
}

/// `openkeito run` of `model` into `out` with the given arguments and
/// environment variables: the summary and the standard error stream.
fn run_model(model: &str, out: &Path, more: &[&str], envs: &[(&str, &str)]) -> (Value, String) {
    let result = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(["run", model, "--out"])
        .arg(out)
        .args(more)
        .envs(envs.iter().copied())
        .output()
        .expect("openkeito starts");
    let summary: Value = serde_json::from_slice(&result.stdout).expect("a summary");
    assert_eq!(result.status.code(), Some(0), "{summary}");
    assert_eq!(summary["status"], "completed", "{summary}");
    let log = String::from_utf8_lossy(&result.stderr).into_owned();
    (summary, log)
}

#[test]
fn the_summary_tells_how_the_parts_were_grouped_on_the_threads() {
    let dir = scratch("part_balance");
    let model = fast_inverters(&dir);
    let exact = ("OPENKEITO_EXACT_THREADS", "1");
    let (two, log) = run_model(
        &model,
        &dir.join("two"),
        &["--threads", "2"],
        &[exact, ("OPENKEITO_THREAD_LOG", "1")],
    );
    let balance = &two["timing"]["part_balance"];
    assert_eq!(balance["weights"], "events", "{balance}");
    assert_eq!(balance["windows"], 2, "{balance}");
    assert!(balance["regroups"].as_u64().unwrap() >= 1, "{balance}");
    let loads = balance["last_group_loads"].as_array().expect("loads");
    assert_eq!(loads.len(), 2, "{balance}");
    assert!(loads.iter().all(|l| l.as_f64().unwrap() > 0.0));
    assert!(log.contains("part balance: step "), "{log}");
    assert!(two["solver"].get("part_balance").is_none());
    // A run that does not group parts by their events has no key (not
    // null): one thread, fewer than three parts per thread, the steps with
    // actions over the whole circuit, one part.
    let (one, _) = run_model(&model, &dir.join("one"), &["--threads", "1"], &[]);
    assert!(one["timing"].get("part_balance").is_none(), "{one}");
    let (four, _) = run_model(&model, &dir.join("four"), &["--threads", "4"], &[exact]);
    assert_eq!(four["solver"]["threads"], 4);
    assert!(four["timing"].get("part_balance").is_none(), "{four}");
    let (whole, _) = run_model(
        &model,
        &dir.join("whole"),
        &["--threads", "2"],
        &[exact, ("OPENKEITO_WHOLE_SWITCHING", "1")],
    );
    assert!(whole["timing"].get("part_balance").is_none(), "{whole}");
    let (rlc, _) = run_model(&example("rlc.json"), &dir.join("rlc"), &[], &[]);
    assert!(rlc["timing"].get("part_balance").is_none(), "{rlc}");
    // The rows do not depend on it.
    let rows = |name: &str| std::fs::read(dir.join(name).join("result.csv")).unwrap();
    assert!(rows("two") == rows("one"));
    assert!(rows("four") == rows("one"));
    // The log goes on while the standard error stream cannot be written.
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(["run", &model, "--threads", "2", "--out"])
        .arg(dir.join("closed"))
        .env(exact.0, exact.1)
        .env("OPENKEITO_THREAD_LOG", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("openkeito starts");
    drop(child.stderr.take());
    let mut text = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "{text}");
    let closed: Value = serde_json::from_str(&text).expect("a summary");
    assert_eq!(closed["status"], "completed");
    assert_eq!(closed["timing"]["part_balance"], *balance);
    assert!(rows("closed") == rows("one"));
}

/// A run in memory (for hosts without files, such as the browser) returns
/// the files of a run into a directory, byte for byte.
#[test]
fn a_run_in_memory_returns_the_text_of_the_files() {
    let dir = scratch("run_texts");
    // With events, with phasors (started from the steady state) and a scan.
    for name in ["buck.json", "three_phase_fault.json"] {
        let path = example(name);
        let (loaded, sha256) = openkeito_cli::load_file(Path::new(&path)).expect("valid");

        let out = dir.join(name);
        let (summary, code) = openkeito(&["run", &path, "--out", out.to_str().unwrap()]);
        assert_eq!(code, 0, "{summary}");
        let memory = openkeito_cli::run_texts(&path, &loaded, &sha256, None);
        assert_eq!(memory.code, 0);
        assert_eq!(memory.summary["result"]["csv_path"], Value::Null);
        assert_eq!(memory.summary["event_count"], summary["event_count"]);
        let mut expected = vec!["result.csv"];
        if summary["initialization"].is_object() {
            expected.push("phasors.csv");
        }
        expected.push("events.csv");
        let names: Vec<&str> = memory.texts.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, expected, "{name}");
        for (file, text) in &memory.texts {
            let written = std::fs::read_to_string(out.join(file)).unwrap();
            assert!(*text == written, "{name}: {file} differs");
        }

        if loaded.model.frequency_scan.is_some() {
            let out = dir.join(format!("{name}-scan"));
            let (summary, code) = openkeito(&["scan", &path, "--out", out.to_str().unwrap()]);
            assert_eq!(code, 0, "{summary}");
            let memory = openkeito_cli::scan_texts(&path, &loaded, &sha256);
            assert_eq!(memory.texts.len(), 1);
            assert_eq!(memory.texts[0].0, "scan.csv");
            let written = std::fs::read_to_string(out.join("scan.csv")).unwrap();
            assert!(memory.texts[0].1 == written, "{name}: scan.csv differs");
        }
    }
    // Into a directory, nothing is kept as text.
    let (loaded, sha256) = openkeito_cli::load_file(Path::new(&example("rlc.json"))).unwrap();
    let opts = openkeito_cli::RunOptions {
        out: Some(dir.join("files")),
        ..Default::default()
    };
    let output = openkeito_cli::run_loaded("rlc", &loaded, &sha256, &opts);
    assert!(output.texts.is_empty());
}

#[test]
fn validate_run_and_scan_warn_alike_of_a_scan_with_diodes() {
    let dir = scratch("same_warning");
    // A scan of a circuit with a diode: the scan takes the diode as off.
    // `validate` says so before the scan is run (W192), and `run` and `scan`
    // repeat the warning of the validation, once.
    let model = dir.join("diode_scan.json");
    let text = std::fs::read_to_string(example("rectifier.json")).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    m["version"] = "0.5".into();
    m["frequency_scan"] = serde_json::json!({"frequencies_hz": [50.0, 150.0], "nodes": ["p"]});
    std::fs::write(&model, m.to_string()).unwrap();
    let w192 = |document: &Value| -> Vec<Value> {
        document["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["code"] == "W192")
            .cloned()
            .collect()
    };
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 0, "{report}");
    let of_validate = w192(&report);
    assert_eq!(of_validate.len(), 1, "{report}");
    for command in ["run", "scan"] {
        let out = dir.join(command);
        let (summary, code) = openkeito(&[
            command,
            model.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "{summary}");
        assert_eq!(summary["status"], "completed");
        assert_eq!(w192(&summary), of_validate, "{command}: {summary}");
    }
}

#[test]
fn validate_and_run_refuse_alike_an_impedance_that_cannot_be_solved() {
    let dir = scratch("same_error");
    // A series impedance that the stage coefficient at t = 0+ cannot
    // invert: `validate` and `run` give the same error (E139), and the run
    // does not start and stop with E204.
    let model = dir.join("uneven.json");
    let text = std::fs::read_to_string(example("three_phase_fault.json")).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    let source = m["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["type"] == "three_phase_source")
        .expect("the example has a source");
    source["impedance"] = serde_json::json!({"type": "sequence", "r1_ohm": 1.0, "l1_h": 1e-12,
                                             "r0_ohm": 1.0, "l0_h": 1e5});
    std::fs::write(&model, m.to_string()).unwrap();
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 2, "{report}");
    assert_eq!(report["errors"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["errors"][0]["code"], "E139");
    let out = dir.join("uneven");
    let (summary, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{summary}");
    assert_eq!(summary["errors"], report["errors"], "{summary}");
}

#[test]
fn a_model_that_is_not_valid_keeps_errors_and_warnings_apart() {
    let dir = scratch("errors_and_warnings");
    // A converter with controls that starts from the steady state (W183, a
    // warning) and an output of a component that does not exist (E151).
    let model = dir.join("both.json");
    let text = std::fs::read_to_string(example("converter.json")).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    m["outputs"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"type": "branch_current", "component": "NO_SUCH"}));
    std::fs::write(&model, m.to_string()).unwrap();
    let codes = |list: &Value| -> Vec<(String, String)> {
        list.as_array()
            .unwrap_or_else(|| panic!("a list: {list}"))
            .iter()
            .map(|d| {
                let text = |k: &str| d[k].as_str().unwrap().to_string();
                (text("code"), text("severity"))
            })
            .collect()
    };
    let check = |document: &Value| {
        let errors = codes(&document["errors"]);
        let warnings = codes(&document["warnings"]);
        assert!(!errors.is_empty(), "{document}");
        assert!(errors.iter().all(|(_, s)| s == "error"), "{document}");
        assert!(warnings.iter().all(|(_, s)| s == "warning"), "{document}");
        assert!(warnings.iter().any(|(c, _)| c == "W183"), "{document}");
        (errors, warnings)
    };
    // The warnings are those of the model without the mistake.
    let (valid, code) = openkeito(&["validate", &example("converter.json")]);
    assert_eq!(code, 0);
    let (report, code) = openkeito(&["validate", model.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert_eq!(report["valid"], false);
    let of_validate = check(&report);
    assert_eq!(of_validate.1, codes(&valid["warnings"]));
    for command in ["run", "scan"] {
        let out = dir.join(command);
        let (summary, code) = openkeito(&[
            command,
            model.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ]);
        assert_eq!(code, 2, "{summary}");
        assert_eq!(summary["status"], "failed");
        let (errors, warnings) = check(&summary);
        if command == "run" {
            assert_eq!((errors, warnings), of_validate, "{summary}");
        }
    }
    // A batch: the case carries its errors, and counts its warnings.
    let batch = dir.join("batch.json");
    std::fs::write(
        &batch,
        serde_json::json!({"format": "openkeito-batch", "version": "0.1",
            "cases": [{"name": "both", "model": "both.json"}]})
        .to_string(),
    )
    .unwrap();
    let (report, code) = openkeito(&["validate", batch.to_str().unwrap()]);
    assert_eq!(code, 2, "{report}");
    check(&report);
    let (summary, _) = openkeito(&[
        "batch",
        batch.to_str().unwrap(),
        "--out",
        dir.join("batch").to_str().unwrap(),
    ]);
    let case = &summary["cases"][0];
    assert!(
        codes(&case["errors"]).iter().all(|(_, s)| s == "error"),
        "{summary}"
    );
    assert_eq!(case["warnings"], of_validate.1.len(), "{summary}");
}

#[test]
fn broken_pipe_on_stdout_exits_cleanly_without_panicking() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .arg("components")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("openkeito starts");
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = [0u8; 1];
    assert_eq!(stdout.read(&mut buf).unwrap(), 1);
    drop(stdout);
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn force_removes_stale_results_even_when_model_is_invalid() {
    let dir = scratch("force_invalid");
    let out = dir.join("out");
    let out_arg = out.to_str().unwrap();
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out_arg]);
    assert_eq!(code, 0, "{summary}");
    std::fs::write(out.join("notes.txt"), "keep").unwrap();

    let bad = dir.join("bad.json");
    std::fs::write(&bad, r#"{"format": "openkeito-model"}"#).unwrap();

    // Without --force, existing results are untouched.
    let (_, code) = openkeito(&["run", bad.to_str().unwrap(), "--out", out_arg]);
    assert_eq!(code, 2);
    assert!(out.join("summary.json").exists());

    // With --force, stale result files are removed while other files stay.
    let (summary, code) = openkeito(&["run", bad.to_str().unwrap(), "--out", out_arg, "--force"]);
    assert_eq!(code, 2, "{summary}");
    assert_eq!(summary["status"], "failed");
    assert_eq!(file_names(&out), ["notes.txt"]);

    // Also when scan fails after loading (no frequency_scan -> E190).
    let scan_out = dir.join("scan_out");
    let scan_arg = scan_out.to_str().unwrap();
    let (_, code) = openkeito(&[
        "scan",
        &example("three_phase_fault.json"),
        "--out",
        scan_arg,
    ]);
    assert_eq!(code, 0);
    assert!(scan_out.join("summary.json").exists());
    assert!(scan_out.join("scan.csv").exists());
    let (summary, code) = openkeito(&["scan", &example("rlc.json"), "--out", scan_arg, "--force"]);
    assert_eq!(code, 2, "{summary}");
    assert_eq!(summary["errors"][0]["code"], "E190");
    assert!(!scan_out.join("summary.json").exists());
    assert!(!scan_out.join("scan.csv").exists());
}

#[test]
fn passing_batch_or_schedule_to_run_or_scan_gives_e300() {
    let dir = scratch("wrong_format");
    let batch = dir.join("batch.json");
    std::fs::write(
        &batch,
        r#"{"format": "openkeito-batch", "version": "0.1", "cases": []}"#,
    )
    .unwrap();
    let schedule = dir.join("schedule.json");
    std::fs::write(
        &schedule,
        r#"{"format": "openkeito-schedule", "version": "0.1", "times": [], "series": []}"#,
    )
    .unwrap();

    for (cmd, file, expected_hint) in [
        ("run", &batch, "openkeito batch"),
        ("scan", &batch, "openkeito batch"),
        ("run", &schedule, "openkeito validate"),
        ("scan", &schedule, "openkeito validate"),
    ] {
        let out = dir.join(format!(
            "{cmd}_{}",
            file.file_stem().unwrap().to_str().unwrap()
        ));
        let (summary, code) =
            openkeito(&[cmd, file.to_str().unwrap(), "--out", out.to_str().unwrap()]);
        assert_eq!(code, 2, "{summary}");
        assert_eq!(summary["errors"][0]["code"], "E300", "{summary}");
        assert!(
            summary["errors"][0]["hint"]
                .as_str()
                .unwrap()
                .contains(expected_hint),
            "{summary}"
        );
    }
}

#[test]
fn failed_batch_document_has_batch_shape_and_inline_catches_duplicate_keys() {
    let dir = scratch("batch_shape_dup");
    let empty_batch = dir.join("empty.json");
    std::fs::write(
        &empty_batch,
        r#"{"format": "openkeito-batch", "version": "0.1", "cases": []}"#,
    )
    .unwrap();
    let (summary, code) = openkeito(&[
        "batch",
        empty_batch.to_str().unwrap(),
        "--out",
        dir.join("out_empty").to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{summary}");
    assert_eq!(summary["command"], "batch");
    assert_eq!(summary["status"], "failed");
    assert_eq!(summary["batch"]["path"], empty_batch.to_str().unwrap());
    assert!(summary.get("model").is_none(), "{summary}");
    assert_eq!(summary["errors"][0]["code"], "E401");

    // Inline model with duplicate keys must fail with E001 just like a file model.
    let dup_batch = dir.join("dup.json");
    std::fs::write(
        &dup_batch,
        r#"{"format": "openkeito-batch", "version": "0.1", "cases": [{
            "name": "dup",
            "model": {
                "format": "openkeito-model", "version": "0.1",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "end_time_s": 2e-3},
                "components": [
                    {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
                    {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
                ]
            }
        }]}"#,
    )
    .unwrap();
    let (summary, code) = openkeito(&[
        "batch",
        dup_batch.to_str().unwrap(),
        "--out",
        dir.join("out_dup").to_str().unwrap(),
    ]);
    assert_eq!(code, 1, "{summary}");
    assert_eq!(summary["cases"][0]["status"], "invalid");
    assert_eq!(summary["cases"][0]["errors"][0]["code"], "E001");
    assert!(summary["cases"][0]["errors"][0]["message"]
        .as_str()
        .unwrap()
        .contains("duplicate field"));
}

#[test]
fn topology_prints_the_connections_and_writes_them_with_out() {
    let (document, code) = openkeito(&["topology", &example("three_phase_fault.json")]);
    assert_eq!(code, 0, "{document}");
    assert_eq!(document["command"], "topology");
    assert_eq!(document["valid"], true);
    assert_eq!(document["buses"].as_array().unwrap().len(), 3);
    let text = std::fs::read_to_string(example("three_phase_fault.json")).unwrap();
    assert_eq!(document, openkeito_cli::topology_report(&text).0);

    let dir = scratch("topology");
    let out = dir.join("out");
    let args = [
        "topology",
        &example("rlc.json"),
        "--out",
        out.to_str().unwrap(),
    ];
    let (document, code) = openkeito(&args);
    assert_eq!(code, 0, "{document}");
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("topology.json")).unwrap()).unwrap();
    assert_eq!(on_disk, document);
    // The file is not overwritten unless asked.
    let (refused, code) = openkeito(&args);
    assert_eq!(code, 2);
    assert_eq!(refused["errors"][0]["code"], "E300");
    assert!(refused.get("components").is_none());
    let mut forced = args.to_vec();
    forced.push("--force");
    assert_eq!(openkeito(&forced), (document, 0));

    // A model that is not valid: exit code 2, and still its connections.
    let bad = dir.join("bad.json");
    std::fs::write(
        &bad,
        text.replace("\"length_km\": 50.0", "\"length_km\": -1.0"),
    )
    .unwrap();
    let (document, code) = openkeito(&["topology", bad.to_str().unwrap()]);
    assert_eq!(code, 2, "{document}");
    assert_eq!(document["valid"], false);
    assert_eq!(document["diagnostics"][0]["components"][0], "LINE1");
    let (missing, code) = openkeito(&["topology", dir.join("none.json").to_str().unwrap()]);
    assert_eq!(
        (code, &missing["errors"][0]["code"]),
        (2, &serde_json::json!("E300"))
    );
}

#[test]
fn validate_topology_and_run_support_v07_piecewise_linear_and_signal_limits() {
    let dir = scratch("v07_controls");
    let model_path = dir.join("v07.json");
    let out = dir.join("out");
    let model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.7",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": [
            {"type": "ramp", "name": "u", "slope_per_s": 1000.0},
            {"type": "piecewise_linear", "name": "lut", "input": "u", "x": [0.0, 1.0, 2.0], "y": [0.0, 2.0, 1.0]},
            {"type": "constant", "name": "hi", "value": 1.5},
            {"type": "limiter", "name": "lim", "input": "lut", "maximum": "hi"},
            {"type": "lag", "name": "lag", "input": "lim", "gain": 1.0, "time_constant_s": 1e-3, "maximum": "hi", "initial_input": 0.0},
            {"type": "pi", "name": "pi", "input": "lim", "proportional_gain": 1.0, "integral_gain_per_s": 100.0, "output_max": "hi"},
        ],
        "outputs": [
            {"type": "signal", "signal": "lut"},
            {"type": "signal", "signal": "lim"},
            {"type": "signal", "signal": "lag"},
            {"type": "signal", "signal": "pi"},
        ],
    });
    std::fs::write(&model_path, serde_json::to_string_pretty(&model).unwrap()).unwrap();

    let (val, code) = openkeito(&["validate", model_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{val}");
    assert_eq!(val["valid"], true);

    let (topo, code) = openkeito(&["topology", model_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{topo}");
    assert_eq!(topo["valid"], true);

    let (summary, code) = openkeito(&[
        "run",
        model_path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    assert_eq!(summary["result"]["rows"], 21);
}

#[test]
fn initialization_exclude_checks_connectivity_and_runs_cleanly() {
    let dir = scratch("init_exclude");

    // 1) Excluding the only path to ground leaves an E183 connectivity error.
    let bad_path = dir.join("bad_exclude.json");
    let bad_model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.7",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 10.0, "initialization": "exclude"},
            {"type": "resistor", "name": "R2", "nodes": ["n2", "n3"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "R3", "nodes": ["n3", "gnd"], "resistance_ohm": 10.0, "initialization": "exclude"}
        ]
    });
    std::fs::write(&bad_path, serde_json::to_string_pretty(&bad_model).unwrap()).unwrap();
    let (val_bad, code_bad) = openkeito(&["validate", bad_path.to_str().unwrap()]);
    assert_ne!(code_bad, 0);
    assert_eq!(val_bad["valid"], false);
    assert!(
        val_bad["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "E183"),
        "{val_bad}"
    );

    // 2) Valid "exclude" model passes validate and run cleanly, with 0 A in phasors.csv.
    let good_path = dir.join("good_exclude.json");
    let out = dir.join("out");
    let good_model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.7",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "L_ex", "nodes": ["n1", "gnd"], "inductance_h": 0.05, "initialization": "exclude"}
        ],
        "outputs": [
            {"type": "branch_current", "component": "L_ex"}
        ]
    });
    std::fs::write(
        &good_path,
        serde_json::to_string_pretty(&good_model).unwrap(),
    )
    .unwrap();

    let (val_good, code_val) = openkeito(&["validate", good_path.to_str().unwrap()]);
    assert_eq!(code_val, 0, "{val_good}");
    assert_eq!(val_good["valid"], true);

    let (summary, code_run) = openkeito(&[
        "run",
        good_path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code_run, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    let phasors = std::fs::read_to_string(out.join("phasors.csv")).unwrap();
    assert!(phasors.contains("I(L_ex),A,0e0,0e0,0e0,0e0"), "{phasors}");
}

#[test]
fn validate_warns_w185_on_excluded_series_component_but_not_grounded_shunt() {
    let dir = scratch("validate_w185");

    // Excluded series resistor between n1 and n2 -> valid=true, W185 warning.
    let series_path = dir.join("series_exclude.json");
    let series_model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.7",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 1e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "voltage_source", "name": "E2", "nodes": ["n2", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "R_ser", "nodes": ["n1", "n2"], "resistance_ohm": 10.0, "initialization": "exclude"}
        ]
    });
    std::fs::write(
        &series_path,
        serde_json::to_string_pretty(&series_model).unwrap(),
    )
    .unwrap();
    let (val_series, code_series) = openkeito(&["validate", series_path.to_str().unwrap()]);
    assert_eq!(code_series, 0, "{val_series}");
    assert_eq!(val_series["valid"], true);
    let warnings = val_series["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w["code"] == "W185" && w["path"] == "components[2]"),
        "{val_series}"
    );

    // Excluded grounded shunt inductor -> valid=true, no W185 warning.
    let shunt_path = dir.join("shunt_exclude.json");
    let shunt_model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.7",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 1e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 10.0},
            {"type": "inductor", "name": "L_shunt", "nodes": ["n1", "gnd"], "inductance_h": 0.05, "initialization": "exclude"}
        ]
    });
    std::fs::write(
        &shunt_path,
        serde_json::to_string_pretty(&shunt_model).unwrap(),
    )
    .unwrap();
    let (val_shunt, code_shunt) = openkeito(&["validate", shunt_path.to_str().unwrap()]);
    assert_eq!(code_shunt, 0, "{val_shunt}");
    assert_eq!(val_shunt["valid"], true);
    assert!(
        !val_shunt["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "W185"),
        "{val_shunt}"
    );
}

#[test]
fn expression_block_validates_maps_topology_runs_and_reports_e251() {
    let dir = scratch("expression_cli");
    let model_path = dir.join("expr.json");
    let out = dir.join("out");
    let model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.8",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 5e-4},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": [
            {"type": "ramp", "name": "x", "slope_per_s": 1000.0},
            {"type": "constant", "name": "va", "value": 1.0},
            {"type": "constant", "name": "vb", "value": -0.5},
            {"type": "constant", "name": "vc", "value": -0.5},
            {"type": "constant", "name": "theta", "value": 0.0},
            {"type": "abc_to_dq0", "name": "v", "inputs": ["va", "vb", "vc"], "angle": "theta"},
            {"type": "expression", "name": "expr_out", "inputs": ["x"], "variables": {"vd": "v.d"}, "expression": "2*u0^2 + sin(x) + vd"},
        ],
        "outputs": [
            {"type": "signal", "signal": "x"},
            {"type": "signal", "signal": "v.d"},
            {"type": "signal", "signal": "expr_out"},
        ],
    });
    std::fs::write(&model_path, serde_json::to_string_pretty(&model).unwrap()).unwrap();

    let (val, code) = openkeito(&["validate", model_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{val}");
    assert_eq!(val["valid"], true);

    let (topo, code) = openkeito(&["topology", model_path.to_str().unwrap()]);
    assert_eq!(code, 0, "{topo}");
    assert_eq!(topo["valid"], true);
    let expr_topo = topo["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "expr_out")
        .unwrap();
    assert_eq!(expr_topo["type"], "expression");

    let (summary, code) = openkeito(&[
        "run",
        model_path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{summary}");
    assert_eq!(summary["status"], "completed");
    assert_eq!(summary["result"]["rows"], 6);

    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("time_s,S(x),S(v.d),S(expr_out)"));
    for line in lines {
        let cols: Vec<f64> = line.split(',').map(|s| s.parse().unwrap()).collect();
        let (x, vd, expr_out) = (cols[1], cols[2], cols[3]);
        let expected = 2.0 * x * x + x.sin() + vd;
        assert!(
            (expr_out - expected).abs() < 1e-12,
            "{expr_out} vs {expected}"
        );
    }

    // Runtime non-finite stops with exit code 1 and E251 diagnostic.
    let bad_path = dir.join("expr_e251.json");
    let bad_out = dir.join("bad_out");
    let bad_model = serde_json::json!({
        "format": "openkeito-model",
        "version": "0.8",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 5e-4},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0},
        ],
        "controls": [
            {"type": "constant", "name": "zero", "value": 0.0},
            {"type": "expression", "name": "inv_zero", "inputs": ["zero"], "expression": "1 / zero"},
        ],
        "outputs": [{"type": "signal", "signal": "inv_zero"}],
    });
    std::fs::write(&bad_path, serde_json::to_string_pretty(&bad_model).unwrap()).unwrap();
    let (bad_summary, bad_code) = openkeito(&[
        "run",
        bad_path.to_str().unwrap(),
        "--out",
        bad_out.to_str().unwrap(),
    ]);
    assert_eq!(bad_code, 1, "{bad_summary}");
    assert_eq!(bad_summary["status"], "failed");
    assert_eq!(bad_summary["errors"][0]["code"], "E251");
    assert_eq!(bad_summary["errors"][0]["path"], "inv_zero");
}

/// What every structured document carries (docs/model.md, "Output formats").
fn assert_header(document: &Value, format: &str) {
    assert_eq!(document["format"], format, "{document}");
    assert_eq!(document["format_version"], "1", "{document}");
    assert_eq!(document["tool"], "openkeito", "{document}");
    assert_eq!(document["version"], env!("CARGO_PKG_VERSION"), "{document}");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn every_document_of_the_command_names_its_format() {
    let dir = scratch("formats");
    let rlc = example("rlc.json");
    let scan_model = example("three_phase_fault.json");
    let batch = write_batch(&dir);
    let batch = batch.to_str().unwrap();
    let schedule = dir.join("day.json");
    std::fs::write(
        &schedule,
        r#"{"format": "openkeito-schedule", "version": "0.1",
            "times": ["2026-11-21T00:00:00+09:00"],
            "series": [{"target": "gen/0", "quantity": "active_power_mw", "values": [250.0]}]}"#,
    )
    .unwrap();
    let schedule = schedule.to_str().unwrap();
    let broken = dir.join("broken.json");
    std::fs::write(&broken, "{").unwrap();
    let broken = broken.to_str().unwrap();
    let out = |name: &str| dir.join(name).display().to_string();

    // validate: a model, a schedule, a batch, and what is not valid.
    for (file, valid) in [(rlc.as_str(), true), (schedule, true), (broken, false)] {
        let (report, _) = openkeito(&["validate", file]);
        assert_header(&report, "openkeito-validate");
        assert_eq!(report["valid"], valid);
    }
    // The batch has an invalid case.
    let (report, code) = openkeito(&["validate", batch]);
    assert_eq!(code, 2);
    assert_header(&report, "openkeito-validate");

    // run and scan: completed (printed and written alike) and refused.
    for (command, model, format) in [
        ("run", rlc.as_str(), "openkeito-run-summary"),
        ("scan", scan_model.as_str(), "openkeito-scan-summary"),
    ] {
        let (summary, code) = openkeito(&[command, model, "--out", &out(command)]);
        assert_eq!(code, 0, "{summary}");
        assert_header(&summary, format);
        assert_eq!(read_json(&dir.join(command).join("summary.json")), summary);
        // The fields from before are there.
        for field in ["model", "result", "status", "errors", "warnings"] {
            assert!(!summary[field].is_null(), "{field}: {summary}");
        }
        // Refused: an unreadable model, and a directory that holds a result.
        for (model, to) in [(broken, out("new")), (model, out(command))] {
            let (summary, code) = openkeito(&[command, model, "--out", &to]);
            assert_eq!(code, 2);
            assert_header(&summary, format);
            assert_eq!(summary["status"], "failed");
        }
    }
    // A model without frequency_scan.
    let (summary, code) = openkeito(&["scan", &rlc, "--out", &out("no_scan")]);
    assert_eq!(code, 2);
    assert_header(&summary, "openkeito-scan-summary");

    // batch: the summary, the cases' summaries, and a refused request.
    let (summary, code) = openkeito(&["batch", batch, "--out", &out("batch")]);
    assert_eq!(code, 1);
    assert_header(&summary, "openkeito-batch-summary");
    assert_eq!(summary["command"], "batch");
    let written = read_json(&dir.join("batch/batch-summary.json"));
    assert_eq!(written, summary);
    assert_header(
        &read_json(&dir.join("batch/from_file/summary.json")),
        "openkeito-run-summary",
    );
    let (refused, code) = openkeito(&["batch", batch, "--out", &out("batch")]);
    assert_eq!(code, 2);
    assert_header(&refused, "openkeito-batch-summary");

    // topology: printed, written, and of a text that is not a model.
    let (document, code) = openkeito(&["topology", &rlc, "--out", &out("topology")]);
    assert_eq!(code, 0);
    assert_header(&document, "openkeito-topology");
    assert_eq!(document["command"], "topology");
    assert_eq!(read_json(&dir.join("topology/topology.json")), document);
    for file in [broken, batch] {
        let (document, code) = openkeito(&["topology", file]);
        assert_eq!(code, 2);
        assert_header(&document, "openkeito-topology");
    }
}

#[test]
fn force_puts_new_records_in_place_and_leaves_no_temporary_file() {
    let dir = scratch("atomic");
    let rlc = example("rlc.json");
    let out = dir.join("out");
    let out_arg = out.to_str().unwrap();
    for force in [false, true] {
        let mut args = vec!["run", &rlc, "--out", out_arg];
        if force {
            args.push("--force");
        }
        let (summary, code) = openkeito(&args);
        assert_eq!(code, 0, "{summary}");
        assert_eq!(read_json(&out.join("summary.json")), summary);
        assert_eq!(
            file_names(&out),
            ["events.csv", "result.csv", "summary.json"]
        );
    }

    // topology.json is replaced in place: it is not removed first.
    let topology = dir.join("topology");
    let topology_arg = topology.to_str().unwrap();
    std::fs::create_dir_all(&topology).unwrap();
    std::fs::write(topology.join("topology.json"), "an old file").unwrap();
    let (document, code) = openkeito(&["topology", &rlc, "--out", topology_arg, "--force"]);
    assert_eq!(code, 0, "{document}");
    assert_eq!(read_json(&topology.join("topology.json")), document);
    assert_eq!(file_names(&topology), ["topology.json"]);

    let batch = write_batch(&dir);
    let batch = batch.to_str().unwrap();
    let cases = dir.join("batch");
    let cases_arg = cases.to_str().unwrap();
    for _ in 0..2 {
        let (summary, code) = openkeito(&["batch", batch, "--out", cases_arg, "--force"]);
        assert_eq!(code, 1, "{summary}");
        assert_eq!(read_json(&cases.join("batch-summary.json")), summary);
        assert_eq!(
            file_names(&cases),
            [
                "batch-metrics.csv",
                "batch-summary.json",
                "from_file",
                "inline"
            ]
        );
        assert_eq!(
            file_names(&cases.join("inline")),
            ["events.csv", "model.json", "result.csv", "summary.json"]
        );
    }

    // A case that is invalid now does not keep the result it had before.
    std::fs::create_dir_all(cases.join("broken")).unwrap();
    std::fs::write(cases.join("broken/summary.json"), "an old result").unwrap();
    let (summary, code) = openkeito(&["batch", batch, "--out", cases_arg, "--force"]);
    assert_eq!(code, 1, "{summary}");
    assert!(file_names(&cases.join("broken")).is_empty());

    // A run that fails over a completed result: the rows up to the failure
    // stay, and the new summary says that it failed.
    let model = dir.join("opens.json");
    std::fs::write(
        &model,
        r#"{"format": "openkeito-model", "version": "0.1",
            "simulation": {"time_step_s": 1e-4, "end_time_s": 2e-3},
            "components": [
              {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"], "waveform": {"type": "dc", "value": 1.0}},
              {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": true,
               "open_time_s": 5e-4, "open_at_current_zero": false},
              {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0}
            ]}"#,
    )
    .unwrap();
    let (summary, code) = openkeito(&["run", model.to_str().unwrap(), "--out", out_arg, "--force"]);
    assert_eq!(code, 1, "{summary}");
    assert_header(&summary, "openkeito-run-summary");
    assert_eq!(summary["status"], "failed");
    assert_eq!(read_json(&out.join("summary.json")), summary);
    let rows = summary["result"]["rows"].as_u64().unwrap();
    assert!(rows > 0 && rows < 21, "{rows}");
    let csv = std::fs::read_to_string(out.join("result.csv")).unwrap();
    assert_eq!(csv.lines().count() as u64, rows + 1);
    assert_eq!(
        file_names(&out),
        ["events.csv", "result.csv", "summary.json"]
    );
}

#[test]
fn a_topology_that_cannot_be_written_is_refused() {
    let dir = scratch("unwritable_summary");
    let out = dir.join("out");
    // A directory in the place of the file: the rename fails.
    std::fs::create_dir_all(out.join("topology.json")).unwrap();
    let (document, code) = openkeito(&[
        "topology",
        &example("rlc.json"),
        "--out",
        out.to_str().unwrap(),
        "--force",
    ]);
    assert_eq!(code, 2, "{document}");
    assert_header(&document, "openkeito-topology");
    assert_eq!(document["errors"][0]["code"], "E300");
    assert_eq!(file_names(&out), ["topology.json"]);
}

#[test]
fn a_forced_batch_keeps_no_old_model_of_a_case_that_did_not_run() {
    let dir = scratch("stale_model");
    let rlc: Value =
        serde_json::from_str(&std::fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
    // Not valid when it is read, and not when the circuit is built (a DLL
    // that cannot be loaded).
    let mut unreadable = rlc.clone();
    unreadable["components"][1]["resistance_ohm"] = serde_json::json!(-1.0);
    let mut unbuildable = rlc.clone();
    unbuildable["version"] = serde_json::json!("0.11");
    unbuildable["controls"] = serde_json::json!([
        {"type": "constant", "name": "one", "value": 1.0},
        {"type": "dll", "name": "ctl", "path": "no-such.dll", "inputs": ["one"], "outputs": ["y"]}
    ]);
    // A case whose model is the file in its own directory: the input stays.
    let out = dir.join("out");
    for case in ["unreadable", "unbuildable", "own"] {
        std::fs::create_dir_all(out.join(case)).unwrap();
        std::fs::write(out.join(case).join("model.json"), "an old model").unwrap();
    }
    std::fs::write(out.join("own/model.json"), unreadable.to_string()).unwrap();
    let batch = serde_json::json!({
        "format": "openkeito-batch", "version": "0.1",
        "cases": [
            {"name": "unreadable", "model": unreadable},
            {"name": "unbuildable", "model": unbuildable},
            {"name": "own", "model": "out/own/model.json"}
        ]
    });
    let path = dir.join("batch.json");
    std::fs::write(&path, batch.to_string()).unwrap();
    let (summary, code) = openkeito(&[
        "batch",
        path.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--force",
    ]);
    assert_eq!(code, 1, "{summary}");
    assert_eq!(summary["counts"]["invalid"], 3, "{summary}");
    assert!(!out.join("unreadable/model.json").exists());
    assert!(!out.join("unbuildable/model.json").exists());
    assert!(out.join("own/model.json").exists());
}

/// Input files cut short, empty, not UTF-8 or missing: every command
/// answers with its JSON document, the error and exit code 2, and makes no
/// output directory.
#[test]
fn inputs_that_cannot_be_read_give_a_document_and_exit_code_2() {
    let dir = scratch("unreadable_inputs");
    let text = std::fs::read(example("rlc.json")).unwrap();
    let inputs: [(&str, Option<Vec<u8>>, &str); 4] = [
        ("cut.json", Some(text[..text.len() / 2].to_vec()), "E001"),
        ("empty.json", Some(Vec::new()), "E001"),
        (
            "latin1.json",
            Some(b"{\"name\": \"caf\xe9\"}".to_vec()),
            "E300",
        ),
        ("missing.json", None, "E300"),
    ];
    for (name, bytes, expected) in inputs {
        let file = dir.join(name);
        if let Some(bytes) = bytes {
            std::fs::write(&file, bytes).unwrap();
        }
        let file = file.to_str().unwrap();
        let out = dir.join(format!("out-{name}"));
        let out_arg = out.to_str().unwrap();
        for (command, format) in [
            ("run", "openkeito-run-summary"),
            ("scan", "openkeito-scan-summary"),
            ("batch", "openkeito-batch-summary"),
        ] {
            let (document, code) = openkeito(&[command, file, "--out", out_arg]);
            assert_eq!(code, 2, "{command} {name}: {document}");
            assert_header(&document, format);
            assert_eq!(document["status"], "failed", "{command} {name}");
            assert_eq!(document["errors"][0]["code"], expected, "{command} {name}");
            assert!(!out.exists(), "{command} {name}");
        }
        for (command, format) in [
            ("validate", "openkeito-validate"),
            ("topology", "openkeito-topology"),
        ] {
            let (document, code) = openkeito(&[command, file]);
            assert_eq!(code, 2, "{command} {name}: {document}");
            assert_header(&document, format);
            assert_eq!(document["valid"], false, "{command} {name}");
            assert_eq!(document["errors"][0]["code"], expected, "{command} {name}");
        }
    }

    // A case whose model file is cut short is invalid; the others run.
    let batch = dir.join("batch.json");
    std::fs::write(
        &batch,
        serde_json::json!({
            "format": "openkeito-batch", "version": "0.1",
            "cases": [
                {"name": "cut", "model": "cut.json"},
                {"name": "rlc", "model": example("rlc.json")}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let out = dir.join("batch-out");
    let (summary, code) = openkeito(&[
        "batch",
        batch.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(code, 1, "{summary}");
    assert_eq!(summary["counts"]["invalid"], 1, "{summary}");
    assert_eq!(summary["counts"]["completed"], 1, "{summary}");
    assert_eq!(summary["cases"][0]["errors"][0]["code"], "E001");
    assert!(!out.join("cut").join("summary.json").exists());
}

/// An output path that names a file: every command that writes answers
/// E300 and exit code 2, and the file stays as it was.
#[test]
fn an_output_path_that_is_a_file_gives_e300_and_exit_code_2() {
    let dir = scratch("out_is_a_file");
    let out = dir.join("out");
    std::fs::write(&out, "a file").unwrap();
    let out_arg = out.to_str().unwrap();
    let batch = write_batch(&dir);
    for args in [
        vec!["run", &example("rlc.json"), "--out", out_arg],
        vec!["scan", &example("three_phase_fault.json"), "--out", out_arg],
        vec!["topology", &example("rlc.json"), "--out", out_arg],
        vec!["batch", batch.to_str().unwrap(), "--out", out_arg],
        vec![
            "batch",
            batch.to_str().unwrap(),
            "--out",
            out_arg,
            "--jobs",
            "1",
        ],
    ] {
        let (document, code) = openkeito(&args);
        assert_eq!(code, 2, "{args:?}: {document}");
        let errors = document["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{args:?}: {document}");
        assert_eq!(errors[0]["code"], "E300", "{args:?}");
        assert!(
            errors[0]["message"].as_str().unwrap().contains("cannot be"),
            "{args:?}: {document}"
        );
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "a file");
    }
}

/// `run --force` over a result one of whose files cannot be removed (a
/// directory in its place): E300 and exit code 2, nothing runs, and the
/// files removed before it (summary.json first) do not come back.
#[test]
fn a_forced_run_over_a_file_it_cannot_remove_gives_e300() {
    let dir = scratch("force_cannot_remove");
    let out = dir.join("out");
    let out_arg = out.to_str().unwrap();
    let (summary, code) = openkeito(&["run", &example("rlc.json"), "--out", out_arg]);
    assert_eq!(code, 0, "{summary}");
    std::fs::remove_file(out.join("events.csv")).unwrap();
    std::fs::create_dir(out.join("events.csv")).unwrap();
    for model in [
        example("rlc.json"),
        dir.join("missing.json").display().to_string(),
    ] {
        let (summary, code) = openkeito(&["run", &model, "--out", out_arg, "--force"]);
        assert_eq!(code, 2, "{summary}");
        assert_eq!(summary["status"], "failed");
        let errors = summary["errors"].as_array().unwrap();
        let last = errors.last().unwrap();
        assert_eq!(last["code"], "E300", "{summary}");
        assert!(last["message"]
            .as_str()
            .unwrap()
            .contains("the old result cannot be removed"));
        assert_eq!(file_names(&out), ["events.csv"]);
    }
}
