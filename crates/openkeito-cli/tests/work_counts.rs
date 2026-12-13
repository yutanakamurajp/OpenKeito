//! The work of the solver on the representative models, against the record
//! in `benchmarks/work_counts.json` (docs/benchmarks.md).
//!
//! Every example (`examples/*.json`) and every benchmark model
//! (`benchmarks/models/*.json`) is run with `openkeito run`, and the counts of
//! its summary (the `solver` section without `threads` and
//! `max_condition_estimate`, and `event_count`) must be those of the record:
//! factorizations, solutions, additional solutions, iterations, split steps
//! and the rest. They do not depend on the machine, the build or the number of
//! threads, so a change of one is a change of the work the solver does, which
//! a measurement of time on a shared runner cannot see below 10 to 20 %. A
//! count that goes down is a change too: the record is updated with it, so
//! that a later change cannot take the gain back unnoticed.
//!
//! A case with `tolerance` allows some of its counts to differ by a number
//! given for each (`{"solves": 12}`): the elementary functions (`sin`, `exp`)
//! of Windows, Linux, macOS and WebAssembly differ in the last bit, and in a
//! few models that adds or saves passes of an iteration in the start from the
//! steady state or within a step. Only `solves` and
//! `operating_point_iterations` can be given a tolerance, by a fixed number
//! (what was measured, with a small margin), not by a fraction of the count:
//! every other count of every case, and these counts of the other cases, are
//! compared exactly.
//!
//! After a change that is meant to change the work, write the record again:
//!
//! ```sh
//! OPENKEITO_BLESS_WORK_COUNTS=1 cargo test -p openkeito-cli --test work_counts
//! ```
//!
//! which also adds a case for a new example or benchmark model and removes
//! the case of a model that is gone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::{Map, Value};

/// Where the record is, relative to the root of the repository.
const RECORD: &str = "benchmarks/work_counts.json";

/// The folders of the models that must each have a case.
const MODEL_FOLDERS: [&str; 2] = ["examples", "benchmarks/models"];

/// The variable that writes the record instead of comparing with it.
const BLESS: &str = "OPENKEITO_BLESS_WORK_COUNTS";

/// Counts of the solver that are not work: the threads given, and a
/// floating-point estimate.
const NOT_COUNTED: [&str; 2] = ["threads", "max_condition_estimate"];

/// The counts that a case may give a tolerance: those that differed between
/// systems (docs/benchmarks.md).
const TOLERABLE: [&str; 2] = ["solves", "operating_point_iterations"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The models of the folders, as paths with `/` relative to the root.
fn models() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for folder in MODEL_FOLDERS {
        for entry in std::fs::read_dir(root().join(folder)).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") {
                found.insert(format!("{folder}/{name}"));
            }
        }
    }
    found
}

/// Runs a model; returns its counts, or why there are none.
fn counts(model: &str, out: &Path) -> Result<Map<String, Value>, String> {
    let _ = std::fs::remove_dir_all(out);
    let run = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .arg("run")
        .arg(root().join(model))
        .arg("--out")
        .arg(out)
        .output()
        .map_err(|e| format!("openkeito does not start: {e}"))?;
    let text = String::from_utf8_lossy(&run.stdout);
    let summary: Value =
        serde_json::from_str(&text).map_err(|e| format!("summary is not JSON ({e}): {text}"))?;
    if run.status.code() != Some(0) || summary["status"] != "completed" {
        return Err(format!(
            "exit code {:?}, status {}: {}",
            run.status.code(),
            summary["status"],
            summary["errors"]
        ));
    }
    let mut counts: Map<String, Value> = summary["solver"]
        .as_object()
        .ok_or("the summary has no solver section")?
        .iter()
        .filter(|(k, _)| !NOT_COUNTED.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    counts.insert("event_count".into(), summary["event_count"].clone());
    let _ = std::fs::remove_dir_all(out);
    Ok(counts)
}

/// Runs every model on as many threads as the machine has (at most 8).
fn count_all(models: &[String]) -> Vec<Result<Map<String, Value>, String>> {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("work_counts");
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![None; models.len()]);
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(model) = models.get(i) else { break };
                let out = scratch.join(model.replace(['/', '.'], "_"));
                let c = counts(model, &out);
                results.lock().unwrap()[i] = Some(c);
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every model ran"))
        .collect()
}

/// The tolerances of a case, by count; panics on a count that cannot have
/// one or on a tolerance that is not a whole number.
fn tolerances(case: &Value) -> Map<String, Value> {
    let Some(given) = case.get("tolerance") else {
        return Map::new();
    };
    let given = given
        .as_object()
        .unwrap_or_else(|| panic!("{}: tolerance must be an object", case["name"]));
    for (key, value) in given {
        assert!(
            TOLERABLE.contains(&key.as_str()),
            "{}: {key} cannot have a tolerance (only {TOLERABLE:?})",
            case["name"]
        );
        assert!(
            value.as_u64().is_some(),
            "{}: the tolerance of {key} must be a whole number of passes",
            case["name"]
        );
    }
    given.clone()
}

/// Whether a count is the recorded one, or differs from it by at most
/// `allowed` (a whole count).
fn agrees(recorded: &Value, now: &Value, allowed: u64) -> bool {
    if recorded == now {
        return true;
    }
    match (recorded.as_u64(), now.as_u64()) {
        (Some(a), Some(b)) => a.abs_diff(b) <= allowed,
        _ => false,
    }
}

/// One difference, as a line of the report.
fn difference(case: &str, key: &str, recorded: Option<&Value>, now: Option<&Value>) -> String {
    let show = |v: Option<&Value>| v.map_or("(none)".to_string(), Value::to_string);
    let change = match (
        recorded.and_then(Value::as_f64),
        now.and_then(Value::as_f64),
    ) {
        (Some(a), Some(b)) if a != 0.0 => format!(" ({:+.2} %)", 100.0 * (b - a) / a),
        _ => String::new(),
    };
    format!(
        "  {case}: {key} {} -> {}{change}",
        show(recorded),
        show(now)
    )
}

/// The record as text: a case per block, its counts one per line (sorted),
/// so that a change of the work is a change of a few lines.
fn write_record(cases: &[Value]) -> String {
    let mut text = String::from(
        "{\n  \"format\": \"openkeito-work-counts\",\n  \"format_version\": \"1\",\n  \"cases\": [\n",
    );
    for (i, case) in cases.iter().enumerate() {
        let case = case.as_object().unwrap();
        text.push_str("    {\n");
        let mut fields: Vec<String> = Vec::new();
        for key in ["name", "model"] {
            fields.push(format!("      {key:?}: {}", case[key]));
        }
        for (key, value) in case {
            if !["name", "model", "counts"].contains(&key.as_str()) {
                fields.push(format!("      {key:?}: {value}"));
            }
        }
        let counts: Vec<String> = case["counts"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| format!("        {k:?}: {v}"))
            .collect();
        fields.push(format!(
            "      \"counts\": {{\n{}\n      }}",
            counts.join(",\n")
        ));
        text.push_str(&fields.join(",\n"));
        text.push_str(if i + 1 < cases.len() {
            "\n    },\n"
        } else {
            "\n    }\n"
        });
    }
    text.push_str("  ]\n}\n");
    text
}

#[test]
fn the_work_of_the_solver_is_the_recorded_one() {
    let path = root().join(RECORD);
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the record")).unwrap();
    assert_eq!(record["format"], "openkeito-work-counts");
    assert_eq!(record["format_version"], "1");
    let bless = std::env::var_os(BLESS).is_some_and(|v| !v.is_empty() && v != "0");

    // The cases of the record, and one for every model without one.
    let present = models();
    let mut cases: Vec<Value> = record["cases"].as_array().unwrap().clone();
    let listed: BTreeSet<String> = cases
        .iter()
        .map(|c| c["model"].as_str().unwrap().to_string())
        .collect();
    let names: BTreeSet<&str> = cases.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), cases.len(), "two cases have the same name");
    let mut problems = Vec::new();
    for model in present.difference(&listed) {
        problems.push(format!("  {model}: no case in {RECORD}"));
        let name = Path::new(model).file_stem().unwrap().to_string_lossy();
        cases.push(serde_json::json!({"name": name, "model": model, "counts": {}}));
    }
    for model in listed.difference(&present) {
        problems.push(format!(
            "  {model}: in {RECORD}, but there is no such model"
        ));
    }
    cases.retain(|c| present.contains(c["model"].as_str().unwrap()));
    cases.sort_by(|a, b| a["model"].as_str().cmp(&b["model"].as_str()));

    let paths: Vec<String> = cases
        .iter()
        .map(|c| c["model"].as_str().unwrap().to_string())
        .collect();
    let results = count_all(&paths);
    let mut failed = Vec::new();
    for (case, result) in cases.iter_mut().zip(results) {
        let name = case["name"].as_str().unwrap().to_string();
        let now = match result {
            Ok(now) => now,
            Err(why) => {
                failed.push(format!("  {name}: {why}"));
                continue;
            }
        };
        let tolerance = tolerances(case);
        let recorded = case["counts"].as_object().cloned().unwrap_or_default();
        if recorded.is_empty() {
            if listed.contains(case["model"].as_str().unwrap()) {
                problems.push(format!("  {name}: no counts recorded"));
            }
        } else {
            let keys: BTreeSet<&String> = recorded.keys().chain(now.keys()).collect();
            for key in keys {
                let (a, b) = (recorded.get(key), now.get(key));
                let allowed = tolerance.get(key).and_then(Value::as_u64).unwrap_or(0);
                let same = match (a, b) {
                    (Some(a), Some(b)) => agrees(a, b, allowed),
                    _ => false,
                };
                if !same {
                    problems.push(difference(&name, key, a, b));
                }
            }
        }
        case["counts"] = Value::Object(now);
    }
    assert!(
        failed.is_empty(),
        "runs that failed:\n{}",
        failed.join("\n")
    );

    if bless {
        std::fs::write(&path, write_record(&cases)).unwrap();
        if !problems.is_empty() {
            println!("{RECORD} written again:\n{}", problems.join("\n"));
        }
        return;
    }
    assert!(
        problems.is_empty(),
        "the work of the solver differs from {RECORD} (docs/benchmarks.md):\n{}\n\
         If the change is meant to change it, write the record again with\n  \
         {BLESS}=1 cargo test -p openkeito-cli --test work_counts\n\
         and say in the commit message why the counts change.",
        problems.join("\n")
    );
}

#[test]
fn a_tolerance_is_a_number_of_passes_of_the_counts_it_names() {
    let n = |x: u64| Value::from(x);
    // Within the number given, and not beyond it, in either direction.
    assert!(agrees(&n(12356), &n(12365), 12));
    assert!(agrees(&n(12365), &n(12356), 12));
    assert!(!agrees(&n(12356), &n(12369), 12));
    // Small counts move by nothing without a tolerance of their own.
    assert!(!agrees(&n(0), &n(1), 0));
    assert!(!agrees(&n(5), &n(4), 0));
    assert!(!agrees(&n(3), &n(2), 0));
    assert!(agrees(&"dense".into(), &"dense".into(), 0));
    assert!(!agrees(&true.into(), &false.into(), 3));

    let case = serde_json::json!({"name": "c", "tolerance": {"solves": 12}});
    let t = tolerances(&case);
    assert_eq!(t.get("solves"), Some(&n(12)));
    // Every other count of the case has none: factorizations 5 -> 4,
    // resolves 0 -> 1 and event_count 3 -> 2 are differences.
    for key in ["factorizations", "resolves", "event_count"] {
        let allowed = t.get(key).and_then(Value::as_u64).unwrap_or(0);
        assert_eq!(allowed, 0, "{key}");
    }
}

#[test]
#[should_panic(expected = "cannot have a tolerance")]
fn only_solves_and_iterations_can_have_a_tolerance() {
    tolerances(&serde_json::json!({"name": "c", "tolerance": {"factorizations": 1}}));
}

#[test]
#[should_panic(expected = "must be an object")]
fn a_tolerance_is_not_a_fraction() {
    tolerances(&serde_json::json!({"name": "c", "tolerance": 0.005}));
}
