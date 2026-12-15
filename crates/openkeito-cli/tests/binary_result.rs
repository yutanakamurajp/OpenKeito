//! The binary result files (`--result-format binary`): what they hold against
//! the CSV files of the same run, the summary that names them, and what a
//! switch between the two formats leaves in a directory.

use std::path::{Path, PathBuf};
use std::process::Command;

use openkeito_cli::binary::{self, Parsed};
use serde_json::{json, Value};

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

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("binary_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The rows of a CSV file as numbers (an empty cell is NaN).
fn csv_rows(path: &Path) -> (Vec<String>, Vec<Vec<f64>>) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines();
    let header = lines
        .next()
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let rows = lines
        .map(|l| {
            l.split(',')
                .map(|c| {
                    if c.is_empty() {
                        f64::NAN
                    } else {
                        c.parse().unwrap()
                    }
                })
                .collect()
        })
        .collect();
    (header, rows)
}

/// The two files hold the same numbers, bit for bit (a NaN is a NaN).
fn assert_same_rows(csv: &Path, okbin: &Path) -> Parsed {
    let (header, rows) = csv_rows(csv);
    let bytes = std::fs::read(okbin).unwrap();
    let parsed = binary::parse(&bytes).unwrap();
    assert_eq!(parsed.trailing_bytes, 0);
    assert_eq!(parsed.complete_rows, rows.len());
    assert_eq!(parsed.column_count, header.len());
    let names: Vec<&str> = parsed.header["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, header[1..]);
    assert_eq!(parsed.header["axis"]["name"], header[0]);
    for (r, row) in rows.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            let w = parsed.value(&bytes, r, c);
            if v.is_nan() {
                assert_eq!(w.to_bits(), 0x7ff8_0000_0000_0000, "row {r} column {c}");
            } else {
                assert_eq!(v.to_bits(), w.to_bits(), "row {r} column {c}");
            }
        }
    }
    parsed
}

#[test]
fn a_binary_run_holds_the_numbers_of_the_csv_run() {
    let dir = scratch("run");
    let (csv, okbin) = (dir.join("csv"), dir.join("bin"));
    let model = example("rlc.json");
    let (a, code) = openkeito(&["run", &model, "--out", csv.to_str().unwrap()]);
    assert_eq!(code, 0, "{a}");
    let (b, code) = openkeito(&[
        "run",
        &model,
        "--out",
        okbin.to_str().unwrap(),
        "--result-format",
        "binary",
    ]);
    assert_eq!(code, 0, "{b}");
    assert_eq!(names(&csv), ["events.csv", "result.csv", "summary.json"]);
    assert_eq!(
        names(&okbin),
        ["events.csv", "result.okbin", "summary.json"]
    );

    // The summary names the file and the format; the other path is null.
    assert_eq!(a["result"]["result_format"], "csv");
    assert_eq!(a["result"]["binary_path"], Value::Null);
    assert!(a["result"]["csv_path"]
        .as_str()
        .unwrap()
        .ends_with("result.csv"));
    assert_eq!(b["result"]["result_format"], "binary");
    assert_eq!(b["result"]["csv_path"], Value::Null);
    assert!(b["result"]["binary_path"]
        .as_str()
        .unwrap()
        .ends_with("result.okbin"));
    for key in [
        "rows",
        "last_time_s",
        "time_column",
        "columns",
        "statistics",
    ] {
        assert_eq!(a["result"][key], b["result"][key], "{key}");
    }
    assert_eq!(a["format_version"], "1");
    assert_eq!(b["format_version"], "1");
    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(okbin.join("summary.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk, b);

    let parsed = assert_same_rows(&csv.join("result.csv"), &okbin.join("result.okbin"));
    assert_eq!(
        parsed.complete_rows as u64,
        b["result"]["rows"].as_u64().unwrap()
    );
    assert_eq!(parsed.header["kind"], "run");
    assert_eq!(
        parsed.header["axis"],
        json!({"name": "time_s", "unit": "s"})
    );
    assert_eq!(parsed.header["columns"], b["result"]["columns"]);
    assert_eq!(parsed.header["version"], env!("CARGO_PKG_VERSION"));
    // 8 bytes per value after a header of less than a kilobyte.
    let size = std::fs::metadata(okbin.join("result.okbin")).unwrap().len() as usize;
    assert_eq!(size, parsed.data_offset + parsed.complete_rows * 3 * 8);
    assert!(parsed.data_offset < 1024);
}

#[test]
fn a_binary_scan_holds_the_numbers_of_the_csv_scan() {
    let dir = scratch("scan");
    let (csv, okbin) = (dir.join("csv"), dir.join("bin"));
    let model = example("three_phase_fault.json");
    let (_, code) = openkeito(&["scan", &model, "--out", csv.to_str().unwrap()]);
    assert_eq!(code, 0);
    let (b, code) = openkeito(&[
        "scan",
        &model,
        "--out",
        okbin.to_str().unwrap(),
        "--result-format",
        "binary",
    ]);
    assert_eq!(code, 0, "{b}");
    assert_eq!(names(&okbin), ["scan.okbin", "summary.json"]);
    assert_eq!(b["result"]["result_format"], "binary");
    assert_eq!(b["result"]["csv_path"], Value::Null);
    assert!(b["result"]["binary_path"]
        .as_str()
        .unwrap()
        .ends_with("scan.okbin"));
    let parsed = assert_same_rows(&csv.join("scan.csv"), &okbin.join("scan.okbin"));
    assert_eq!(parsed.complete_rows, 250);
    assert_eq!(parsed.header["kind"], "scan");
    assert_eq!(
        parsed.header["axis"],
        json!({"name": "frequency_hz", "unit": "Hz"})
    );
}

/// A run that fails (E200) leaves the rows before the failure, whole, in the
/// binary file as in the CSV file.
#[test]
fn a_failed_binary_run_keeps_the_rows_before_the_failure() {
    let dir = scratch("failed");
    let model = dir.join("floating.json");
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
    let (csv, okbin) = (dir.join("csv"), dir.join("bin"));
    let (_, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        csv.to_str().unwrap(),
    ]);
    assert_eq!(code, 1);
    let (b, code) = openkeito(&[
        "run",
        model.to_str().unwrap(),
        "--out",
        okbin.to_str().unwrap(),
        "--result-format",
        "binary",
    ]);
    assert_eq!(code, 1);
    assert_eq!(b["status"], "failed");
    assert_eq!(b["errors"][0]["code"], "E200");
    let parsed = assert_same_rows(&csv.join("result.csv"), &okbin.join("result.okbin"));
    assert_eq!(
        parsed.complete_rows as u64,
        b["result"]["rows"].as_u64().unwrap()
    );
    assert!(parsed.complete_rows >= 1);
}

#[test]
fn a_forced_run_in_the_other_format_leaves_no_file_of_the_first() {
    let dir = scratch("switch");
    let out = dir.join("out");
    let model = example("rlc.json");
    let run = |format: &str, force: bool| {
        let mut args = vec!["run", model.as_str(), "--out", out.to_str().unwrap()];
        args.extend(["--result-format", format]);
        if force {
            args.push("--force");
        }
        openkeito(&args)
    };
    assert_eq!(run("csv", false).1, 0);
    assert_eq!(names(&out), ["events.csv", "result.csv", "summary.json"]);
    // Without --force the directory is refused, whichever format is asked.
    let (refused, code) = run("binary", false);
    assert_eq!(code, 2);
    assert_eq!(refused["errors"][0]["code"], "E300");
    assert_eq!(names(&out), ["events.csv", "result.csv", "summary.json"]);
    assert_eq!(run("binary", true).1, 0);
    assert_eq!(names(&out), ["events.csv", "result.okbin", "summary.json"]);
    // A directory that holds only a binary result is a result too.
    assert_eq!(run("csv", false).1, 2);
    assert_eq!(run("csv", true).1, 0);
    assert_eq!(names(&out), ["events.csv", "result.csv", "summary.json"]);

    // The same for a scan, and a scan over a run.
    let scan_model = example("three_phase_fault.json");
    let scan = |format: &str| {
        openkeito(&[
            "scan",
            &scan_model,
            "--out",
            out.to_str().unwrap(),
            "--result-format",
            format,
            "--force",
        ])
        .1
    };
    assert_eq!(scan("binary"), 0);
    assert_eq!(names(&out), ["scan.okbin", "summary.json"]);
    assert_eq!(scan("csv"), 0);
    assert_eq!(names(&out), ["scan.csv", "summary.json"]);
}

#[test]
fn a_batch_writes_every_case_in_the_format_asked_for() {
    let dir = scratch("batch");
    let rlc: Value =
        serde_json::from_str(&std::fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
    let mut short = rlc.clone();
    short["simulation"]["end_time_s"] = json!(0.005);
    let batch = json!({
        "format": "openkeito-batch", "version": "0.1", "name": "two",
        "cases": [{"name": "long", "model": rlc}, {"name": "short", "model": short}]
    });
    let file = dir.join("batch.json");
    std::fs::write(&file, batch.to_string()).unwrap();
    let run = |out: &str, format: &str| {
        openkeito(&[
            "batch",
            file.to_str().unwrap(),
            "--out",
            dir.join(out).to_str().unwrap(),
            "--result-format",
            format,
        ])
    };
    let (_, code) = run("csv", "csv");
    assert_eq!(code, 0);
    let (summary, code) = run("bin", "binary");
    assert_eq!(code, 0, "{summary}");
    assert_eq!(
        names(&dir.join("bin")),
        ["batch-metrics.csv", "batch-summary.json", "long", "short"]
    );
    for case in ["long", "short"] {
        assert_eq!(
            names(&dir.join("bin").join(case)),
            ["events.csv", "model.json", "result.okbin", "summary.json"]
        );
        let parsed = assert_same_rows(
            &dir.join("csv").join(case).join("result.csv"),
            &dir.join("bin").join(case).join("result.okbin"),
        );
        assert!(parsed.complete_rows > 0);
    }
    // The metrics do not depend on the format.
    assert_eq!(
        std::fs::read_to_string(dir.join("csv").join("batch-metrics.csv")).unwrap(),
        std::fs::read_to_string(dir.join("bin").join("batch-metrics.csv")).unwrap(),
    );
}

#[test]
fn a_format_that_does_not_exist_is_refused_before_anything_runs() {
    let dir = scratch("unknown");
    let out = dir.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(["run", &example("rlc.json"), "--out", out.to_str().unwrap()])
        .args(["--result-format", "parquet"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("\"csv\" or \"binary\""));
    assert!(!out.exists());
}
