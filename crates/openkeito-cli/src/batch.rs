//! `openkeito batch`: many cases run as one job, in parallel.
//!
//! Every case is independent: its own simulator, its own output directory,
//! no shared state. Running them on several threads therefore gives the same
//! results, bit for bit, as running them one after the other.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use openkeito_core::clock::Stopwatch;
use openkeito_model::{Batch, Diagnostic, Loaded, ModelRef};
use rayon::prelude::*;
use serde_json::{json, Value};

use crate::fault::{self, Op};
use crate::output::{self, FORMAT_VERSION};
use crate::{
    clear_stale_results, failed_batch, load_file, load_text, number, request_error, run_loaded,
    ResultFormat, RunOptions, RunOutput, ThreadSearch, EXIT_FAILED, EXIT_INVALID,
};

const SUMMARY_FILE: &str = "batch-summary.json";
const METRICS_FILE: &str = "batch-metrics.csv";

/// One case ready to run: its name, how its model is labelled in the
/// summary, the loaded model (or why it could not be loaded), and the raw
/// model JSON text when readable.
pub struct CaseInput {
    pub name: String,
    pub label: String,
    pub loaded: Result<(Loaded, String), Vec<Diagnostic>>,
    pub model_text: Option<String>,
    /// The folder that the paths of its dll blocks are relative to: that of
    /// its model file, or of the batch file for a model written in it.
    pub dir: PathBuf,
}

/// Number of threads when none is given: the logical processors that the
/// process may run on (`openkeito_core::available_threads`).
pub fn default_jobs() -> usize {
    openkeito_core::available_threads()
}

/// The number of threads a batch runs on: `jobs`, at least 1.
fn thread_count(jobs: Option<usize>) -> usize {
    jobs.unwrap_or_else(default_jobs).max(1)
}

/// Loads the models of the cases of a batch file. Paths are relative to
/// `base`, the directory of the batch file; `label` names the batch file.
/// A model written out in the batch file is read like a model file (its
/// SHA-256 is that of its JSON text in the batch file).
pub fn load_cases(batch: &Batch, base: &Path, label: &str) -> Vec<CaseInput> {
    batch
        .cases
        .iter()
        .map(|c| match &c.model {
            ModelRef::Path(p) => {
                let file = base.join(p);
                let model_text = fs::read_to_string(&file).ok();
                let loaded = match &model_text {
                    Some(text) => load_text(text),
                    None => load_file(&file),
                };
                CaseInput {
                    name: c.name.clone(),
                    label: file.display().to_string(),
                    loaded,
                    model_text,
                    dir: file.parent().unwrap_or(base).to_path_buf(),
                }
            }
            ModelRef::Inline(m) => {
                let raw = m.get().to_string();
                CaseInput {
                    name: c.name.clone(),
                    label: format!("{label}#{}", c.name),
                    loaded: load_text(&raw),
                    model_text: Some(raw),
                    dir: base.to_path_buf(),
                }
            }
        })
        .collect()
}

fn write_case_model(dir: &Path, model_json: &str, summary: &mut Value) {
    let model_path = dir.join("model.json");
    if let Err(e) = output::write_atomic(&model_path, model_json.as_bytes()) {
        let diag = Diagnostic::warning(
            "W300",
            model_path.display().to_string(),
            format!("the case model.json could not be written: {e}"),
            "Check that the case directory is writable; the model remains in the batch file.",
        );
        summary["warnings"]
            .as_array_mut()
            .expect("summary warnings is an array")
            .push(serde_json::to_value(diag).expect("diagnostic serializes"));
        // The summary.json that the run of the case wrote says it too. When
        // that cannot be written either, the old one stays: the same result,
        // without the warning.
        let path = dir.join("summary.json");
        if path.is_file() {
            let _ = output::write_json_atomic(&path, summary);
        }
    }
}

/// Removes the `model.json` that an earlier batch left in the directory of a
/// case that did not run now, so that it does not pass for the model of the
/// case. `label` is that of the case: a model that is read from this very
/// file is the input and stays.
fn clear_stale_model(dir: &Path, label: &str) -> Result<(), Vec<Diagnostic>> {
    let path = dir.join("model.json");
    if !path.exists() {
        return Ok(());
    }
    if let (Ok(old), Ok(input)) = (fs::canonicalize(&path), fs::canonicalize(label)) {
        if old == input {
            return Ok(());
        }
    }
    fault::check(Op::Remove, &path)
        .and_then(|()| fs::remove_file(&path))
        .map_err(|e| {
            request_error(
                path.display().to_string(),
                format!("the old model.json cannot be removed: {e}"),
                "Close programs that hold the file open, or use a new output directory.",
            )
        })
}

/// The threads that a batch of `cases` cases runs on: `jobs`, but no more
/// than there are cases (a thread without a case would only wait) and than
/// the thread pool takes (`rayon::max_num_threads`, 65535 on 64-bit
/// systems), and at least 1.
fn thread_count_for(jobs: usize, cases: usize) -> usize {
    jobs.min(cases).min(rayon::max_num_threads()).max(1)
}

/// The threads of a batch (`thread_count_for`). On one thread it starts
/// none: `None`, and the cases run one after the other on the calling
/// thread. A failure to start them (the system refuses a thread: a limit
/// of threads or of memory) is diagnostic E302, not a panic.
pub(crate) fn thread_pool(
    jobs: usize,
    cases: usize,
) -> Result<Option<rayon::ThreadPool>, Vec<Diagnostic>> {
    let threads = thread_count_for(jobs, cases);
    if threads == 1 {
        return Ok(None);
    }
    let builder = rayon::ThreadPoolBuilder::new().num_threads(threads);
    #[cfg(test)]
    let built = match fault::check(Op::Spawn, Path::new("jobs")) {
        Err(e) => builder
            .spawn_handler(move |_| Err(std::io::Error::new(e.kind(), e.to_string())))
            .build(),
        Ok(()) => builder.build(),
    };
    #[cfg(not(test))]
    let built = builder.build();
    built.map(Some).map_err(|e| {
        vec![Diagnostic::error(
            "E302",
            "jobs",
            // `threads` is at least 2 here.
            format!("the {threads} threads of the batch cannot be started: {e}"),
            "Run the batch on fewer threads (--jobs, or jobs= in Python), or free threads \
             and memory of the system; --jobs 1 starts no thread and runs the cases one \
             after the other.",
        )]
    })
}

/// Runs the cases on `jobs` threads. With `out`, each case writes into
/// `out/<name>`. Returns one output per case, in the order of `cases`, or
/// E302 when the threads cannot be started (then no case has run).
pub fn run_cases(
    cases: &[CaseInput],
    out: Option<&Path>,
    force: bool,
    jobs: usize,
    keep_rows: bool,
    result_format: ResultFormat,
) -> Result<Vec<RunOutput>, Vec<Diagnostic>> {
    let pool = thread_pool(jobs, cases.len())?;
    Ok(run_cases_on(
        pool.as_ref(),
        cases,
        out,
        force,
        jobs,
        keep_rows,
        result_format,
    ))
}

/// `run_cases` on the threads of `pool`, or on the calling thread without
/// one.
fn run_cases_on(
    pool: Option<&rayon::ThreadPool>,
    cases: &[CaseInput],
    out: Option<&Path>,
    force: bool,
    jobs: usize,
    keep_rows: bool,
    result_format: ResultFormat,
) -> Vec<RunOutput> {
    let run_case = |c: &CaseInput| -> RunOutput {
        match &c.loaded {
            Ok((loaded, sha256)) => {
                let case_out = out.map(|o| o.join(&c.name));
                let mut output = run_loaded(
                    &c.label,
                    loaded,
                    sha256,
                    &RunOptions {
                        out: case_out.clone(),
                        force,
                        keep_rows,
                        result_format,
                        // The cases share the threads of the batch: a case that
                        // runs beside others solves its parts on one thread.
                        threads: (jobs > 1 && cases.len() > 1).then_some(1),
                        thread_search: ThreadSearch::Repeat,
                        output_thread: false,
                        model_dir: Some(c.dir.clone()),
                    },
                );
                if let (Some(dir), Some(model_json)) = (case_out.as_deref(), &c.model_text) {
                    if dir.is_dir() && output.code != EXIT_INVALID {
                        write_case_model(dir, model_json, &mut output.summary);
                    }
                }
                output
            }
            Err(errors) => {
                let mut errors = errors.clone();
                // As `run --force`: the result of an earlier batch must not
                // stay as that of a case that did not run.
                if let (true, Some(out)) = (force, out) {
                    if let Err(io_errors) = clear_stale_results(&out.join(&c.name)) {
                        errors.extend(io_errors);
                    }
                }
                RunOutput::invalid(output::RUN_SUMMARY, &c.label, errors)
            }
        }
    };
    let run_one = |c: &CaseInput| -> RunOutput {
        let mut output = run_case(c);
        if let (true, EXIT_INVALID, Some(out)) = (force, output.code, out) {
            if let Err(errors) = clear_stale_model(&out.join(&c.name), &c.label) {
                output.summary["errors"]
                    .as_array_mut()
                    .expect("summary errors is an array")
                    .extend(errors.iter().map(|d| json!(d)));
            }
        }
        output
    };
    match pool {
        Some(pool) => pool.install(|| cases.par_iter().map(run_one).collect()),
        None => cases.iter().map(run_one).collect(),
    }
}

/// The statuses of a case, in the order of the counts of the summary.
const STATUSES: [&str; 3] = ["completed", "failed", "invalid"];

/// Status of one case from its exit code, as an index into `STATUSES`.
fn status_index(code: u8) -> usize {
    match code {
        0 => 0,
        EXIT_FAILED => 1,
        _ => 2,
    }
}

fn status(code: u8) -> &'static str {
    STATUSES[status_index(code)]
}

/// What the batch summary says about the job itself.
pub struct BatchInfo<'a> {
    /// How the batch is labelled: its file, or "<inline>".
    pub label: &'a str,
    pub name: &'a str,
    pub sha256: &'a str,
    pub out: Option<&'a Path>,
    pub jobs: usize,
    pub elapsed_s: f64,
}

/// The batch summary and its exit code: 0 when every case completed, 1 when
/// any failed or was invalid.
pub fn batch_summary(info: &BatchInfo, cases: &[CaseInput], outputs: &[RunOutput]) -> (Value, u8) {
    let out = info.out;
    let mut counts = [0usize; 3];
    let list: Vec<Value> = cases
        .iter()
        .zip(outputs)
        .map(|(c, o)| {
            counts[status_index(o.code)] += 1;
            let s = &o.summary;
            json!({
                "name": c.name,
                "status": status(o.code),
                "model": c.label,
                "out_dir": out.map(|d| d.join(&c.name).display().to_string()),
                "elapsed_s": s.get("elapsed_s"),
                "warnings": s.get("warnings").and_then(Value::as_array).map_or(0, Vec::len),
                "errors": s.get("errors").cloned().unwrap_or(json!([])),
            })
        })
        .collect();
    let code = if counts[0] == cases.len() {
        0
    } else {
        EXIT_FAILED
    };
    (
        json!({
            "format": output::BATCH_SUMMARY,
            "format_version": FORMAT_VERSION,
            "tool": "openkeito",
            "version": env!("CARGO_PKG_VERSION"),
            "command": "batch",
            "batch": {"path": info.label, "name": info.name, "sha256": info.sha256},
            "status": if code == 0 { "completed" } else { "failed" },
            "jobs": info.jobs,
            "counts": {"completed": counts[0], "failed": counts[1], "invalid": counts[2]},
            "cases": list,
            "metrics_csv_path": out.map(|d| d.join(METRICS_FILE).display().to_string()),
            "elapsed_s": info.elapsed_s,
        }),
        code,
    )
}

/// One row per case and recorded column: the statistics of the column.
fn write_metrics(path: &Path, cases: &[CaseInput], outputs: &[RunOutput]) -> std::io::Result<()> {
    fault::check(Op::Create, path)?;
    let mut w = BufWriter::new(fs::File::create(path)?);
    fault::check(Op::Write, path)?;
    writeln!(w, "case,status,column,unit,min,max,max_abs,last")?;
    let cell = |v: Option<&Value>| v.and_then(Value::as_f64).map(number).unwrap_or_default();
    for (c, o) in cases.iter().zip(outputs) {
        let result = &o.summary["result"];
        let units: Vec<&str> = result["columns"]
            .as_array()
            .map(|cols| {
                cols.iter()
                    .map(|c| c["unit"].as_str().unwrap_or(""))
                    .collect()
            })
            .unwrap_or_default();
        match result["statistics"].as_array() {
            Some(stats) => {
                for (k, s) in stats.iter().enumerate() {
                    writeln!(
                        w,
                        "{},{},{},{},{},{},{},{}",
                        c.name,
                        status(o.code),
                        s["name"].as_str().unwrap_or(""),
                        units.get(k).copied().unwrap_or(""),
                        cell(s.get("min")),
                        cell(s.get("max")),
                        cell(s.get("max_abs")),
                        cell(s.get("last"))
                    )?;
                }
            }
            None => writeln!(w, "{},{},,,,,,", c.name, status(o.code))?,
        }
    }
    w.flush()
}

/// Runs the cases and writes the files of the batch into `out` (when there
/// is one). Returns the batch summary, its exit code and every case's output.
/// When the batch files cannot be written, the summary says so in `errors`
/// and the code is 1. `pool` holds the threads (`thread_pool`), made before
/// the output directory is prepared.
fn run_and_report(
    info: BatchInfo,
    pool: Option<&rayon::ThreadPool>,
    cases: &[CaseInput],
    force: bool,
    keep_rows: bool,
    result_format: ResultFormat,
) -> (Value, u8, Vec<RunOutput>) {
    let started = Stopwatch::start();
    let outputs = run_cases_on(
        pool,
        cases,
        info.out,
        force,
        info.jobs,
        keep_rows,
        result_format,
    );
    let info = BatchInfo {
        elapsed_s: started.elapsed_s(),
        ..info
    };
    let (mut summary, mut code) = batch_summary(&info, cases, &outputs);
    if let Some(dir) = info.out {
        // The summary comes last: with it, the batch has ended.
        let written = write_metrics(&dir.join(METRICS_FILE), cases, &outputs)
            .and_then(|_| output::write_json_atomic(&dir.join(SUMMARY_FILE), &summary));
        if let Err(e) = written {
            summary["status"] = json!("failed");
            summary["errors"] = json!(request_error(
                dir.display().to_string(),
                format!("the batch summary cannot be written: {e}"),
                "Check that the output directory is writable.",
            ));
            code = EXIT_FAILED;
        }
    }
    (summary, code, outputs)
}

/// Creates the output directory of a batch. A batch result that is already
/// there is refused, or with `force` its summary and metrics are removed
/// (directories of cases that the new batch does not have are left alone).
fn prepare_out(out: &Path, force: bool) -> Result<(), Vec<Diagnostic>> {
    let files = [out.join(SUMMARY_FILE), out.join(METRICS_FILE)];
    if !force && files.iter().any(|f| f.exists()) {
        return Err(request_error(
            out.display().to_string(),
            "the output directory already holds a batch result".to_string(),
            "Use a new output directory for every batch, or pass --force to overwrite.",
        ));
    }
    let io = |e: std::io::Error, what: &str| {
        request_error(
            out.display().to_string(),
            format!("the output directory cannot be {what}: {e}"),
            "Check that the output directory is writable.",
        )
    };
    for f in files.iter().filter(|f| f.exists()) {
        fault::check(Op::Remove, f)
            .and_then(|()| fs::remove_file(f))
            .map_err(|e| io(e, "cleared"))?;
    }
    fault::check(Op::CreateDir, out)
        .and_then(|()| fs::create_dir_all(out))
        .map_err(|e| io(e, "created"))
}

/// Reads a batch file: its text and SHA-256, the batch and its cases.
fn read_batch_file(path: &Path) -> Result<(String, Batch, Vec<CaseInput>), Vec<Diagnostic>> {
    let label = path.display().to_string();
    let text = fs::read_to_string(path).map_err(|e| {
        request_error(
            label.clone(),
            format!("the batch file cannot be read: {e}"),
            "Check the path; the file must be UTF-8 JSON.",
        )
    })?;
    let batch = openkeito_model::load_batch_str(&text)?;
    let base: PathBuf = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let cases = load_cases(&batch, &base, &label);
    Ok((crate::sha256_hex(text.as_bytes()), batch, cases))
}

/// `openkeito batch <file> --out <dir>`.
pub fn run_batch_file(
    path: &Path,
    out: &Path,
    force: bool,
    jobs: Option<usize>,
    result_format: ResultFormat,
) -> (Value, u8) {
    let label = path.display().to_string();
    let (sha256, batch, cases) = match read_batch_file(path) {
        Ok(b) => b,
        Err(errors) => return (failed_batch(&label, errors), EXIT_INVALID),
    };
    let jobs = thread_count(jobs);
    // The threads first: when they cannot start, the output directory, and
    // with --force the result of an earlier batch in it, stay as they are.
    let pool = match thread_pool(jobs, cases.len()) {
        Ok(pool) => pool,
        Err(errors) => return (failed_batch(&label, errors), EXIT_INVALID),
    };
    if let Err(errors) = prepare_out(out, force) {
        return (failed_batch(&label, errors), EXIT_INVALID);
    }
    let info = BatchInfo {
        label: &label,
        name: &batch.name,
        sha256: &sha256,
        out: Some(out),
        jobs,
        elapsed_s: 0.0,
    };
    let (summary, code, _) =
        run_and_report(info, pool.as_ref(), &cases, force, false, result_format);
    (summary, code)
}

/// The document of `openkeito validate` for a batch file: the batch file
/// itself and the model of every case. The path of a diagnostic of a model
/// starts with its case.
pub fn validate_batch_report(path: &Path) -> (Value, u8) {
    let label = path.display().to_string();
    let invalid =
        |diagnostics: Vec<Diagnostic>| crate::invalid_document("batch", &label, diagnostics);
    let (sha256, batch, cases) = match read_batch_file(path) {
        Ok(b) => b,
        Err(errors) => return invalid(errors),
    };
    let in_case = |c: &CaseInput, list: &[Diagnostic]| -> Vec<Diagnostic> {
        list.iter()
            .map(|d| Diagnostic {
                path: format!("case \"{}\": {}", c.name, d.path),
                ..d.clone()
            })
            .collect()
    };
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for c in &cases {
        match &c.loaded {
            Ok((loaded, _)) => {
                warnings.extend(in_case(c, &loaded.warnings));
                errors.extend(in_case(
                    c,
                    &openkeito_core::dll::check(&loaded.model, &c.dir),
                ));
            }
            Err(e) => errors.extend(in_case(c, e)),
        }
    }
    if !errors.is_empty() {
        // With the warnings of the cases that are valid.
        errors.extend(warnings);
        return invalid(errors);
    }
    (
        json!({
            "format": output::VALIDATE,
            "format_version": FORMAT_VERSION,
            "tool": "openkeito",
            "version": env!("CARGO_PKG_VERSION"),
            "valid": true,
            "batch": {"path": label, "name": batch.name, "sha256": sha256},
            "cases": cases.len(),
            "errors": [],
            "warnings": warnings,
        }),
        0,
    )
}

/// Runs models given as JSON texts (for the Python package): returns the
/// batch summary, its exit code and every case's output. Case names that
/// cannot be directory names or are not unique (E402), an `out` that is
/// refused (E300) and threads that cannot be started (E302) run nothing:
/// the summary is the document of a failed request, without cases, and the
/// code is 2.
pub fn run_batch_texts(
    cases: Vec<(String, String)>,
    out: Option<&Path>,
    force: bool,
    jobs: Option<usize>,
    keep_rows: bool,
    result_format: ResultFormat,
) -> (Value, u8, Vec<RunOutput>) {
    let errors = openkeito_model::check_case_names(cases.iter().map(|(name, _)| name.as_str()));
    if !errors.is_empty() {
        return (failed_batch("<inline>", errors), EXIT_INVALID, Vec::new());
    }
    let inputs: Vec<CaseInput> = cases
        .into_iter()
        .map(|(name, text)| {
            let loaded = load_text(&text);
            CaseInput {
                label: format!("<inline>#{name}"),
                loaded,
                model_text: Some(text),
                name,
                dir: PathBuf::new(),
            }
        })
        .collect();
    let jobs = thread_count(jobs);
    let pool = match thread_pool(jobs, inputs.len()) {
        Ok(pool) => pool,
        Err(errors) => return (failed_batch("<inline>", errors), EXIT_INVALID, Vec::new()),
    };
    if let Some(dir) = out {
        if let Err(errors) = prepare_out(dir, force) {
            return (failed_batch("<inline>", errors), EXIT_INVALID, Vec::new());
        }
    }
    let info = BatchInfo {
        label: "<inline>",
        name: "",
        sha256: "",
        out,
        jobs,
        elapsed_s: 0.0,
    };
    run_and_report(
        info,
        pool.as_ref(),
        &inputs,
        force,
        keep_rows,
        result_format,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Inject;

    /// `thread_pool` on this thread fails, as when the system refuses to
    /// start a thread, while it lives.
    fn refused() -> Inject {
        Inject::new().fail_all(Op::Spawn)
    }

    const HINT: &str = "Run the batch on fewer threads (--jobs, or jobs= in Python), or free \
                        threads and memory of the system; --jobs 1 starts no thread and runs \
                        the cases one after the other.";

    /// A batch file of two cases (the RLC example, once from its file and
    /// once written out) in a new directory of its own.
    fn rlc_batch(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("openkeito-unit-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rlc.json");
        let rlc: Value = serde_json::from_str(&fs::read_to_string(&example).unwrap()).unwrap();
        fs::copy(&example, dir.join("rlc.json")).unwrap();
        let batch = json!({
            "format": "openkeito-batch", "version": "0.1", "name": "two cases",
            "cases": [{"name": "a", "model": "rlc.json"}, {"name": "b", "model": rlc}]
        });
        let path = dir.join("batch.json");
        fs::write(&path, batch.to_string()).unwrap();
        (path, dir.join("out"))
    }

    /// Checks the document of a batch whose two threads were refused.
    fn assert_e302(summary: &Value, code: u8) {
        // The code that `openkeito batch` exits with, and its document.
        assert_eq!(code, EXIT_INVALID, "{summary}");
        assert_eq!(summary["command"], "batch");
        assert_eq!(summary["status"], "failed");
        assert!(summary.get("cases").is_none(), "{summary}");
        let errors = summary["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{summary}");
        assert_eq!(errors[0]["code"], "E302");
        assert_eq!(errors[0]["severity"], "error");
        assert_eq!(errors[0]["path"], "jobs");
        // Two cases: two threads of the four asked for.
        let message = errors[0]["message"].as_str().unwrap();
        assert!(
            message.starts_with("the 2 threads of the batch cannot be started:")
                && message.contains("injected failure"),
            "{message}"
        );
        assert_eq!(errors[0]["hint"], HINT);
    }

    #[test]
    fn threads_that_cannot_start_give_e302_and_not_a_panic() {
        let (batch, out) = rlc_batch("pool-failure");
        let text = fs::read_to_string(batch.with_file_name("rlc.json")).unwrap();
        let texts = vec![("a".to_string(), text.clone()), ("b".to_string(), text)];
        let refused = refused();

        let (summary, code) = run_batch_file(&batch, &out, false, Some(4), ResultFormat::Csv);
        assert_e302(&summary, code);
        // The threads come before the output directory: nothing was made.
        assert!(!out.exists());

        // The Python package gets the same document, without cases.
        let (inline, inline_code, outputs) = run_batch_texts(
            texts.clone(),
            None,
            false,
            Some(4),
            false,
            ResultFormat::Csv,
        );
        assert_e302(&inline, inline_code);
        assert!(outputs.is_empty());

        // As the hint says, --jobs 1 starts no thread and runs the cases.
        let (summary, code) = run_batch_file(&batch, &out, false, Some(1), ResultFormat::Csv);
        assert_eq!(code, 0, "{summary}");
        assert_eq!(summary["counts"]["completed"], 2);
        assert_eq!(summary["jobs"], 1);
        let (inline, inline_code, outputs) =
            run_batch_texts(texts, None, false, Some(1), false, ResultFormat::Csv);
        assert_eq!(inline_code, 0, "{inline}");
        assert_eq!(outputs.len(), 2);

        // So does a batch of one case, whatever --jobs is.
        let one = batch.with_file_name("one.json");
        let mut single: Value = serde_json::from_str(&fs::read_to_string(&batch).unwrap()).unwrap();
        single["cases"].as_array_mut().unwrap().truncate(1);
        fs::write(&one, single.to_string()).unwrap();
        let (summary, code) = run_batch_file(
            &one,
            &out.with_file_name("one"),
            false,
            Some(4),
            ResultFormat::Csv,
        );
        assert_eq!(code, 0, "{summary}");
        assert_eq!(summary["counts"]["completed"], 1);

        // The same batch on four threads runs once the threads start.
        drop(refused);
        let (summary, code) = run_batch_file(&batch, &out, true, Some(4), ResultFormat::Csv);
        assert_eq!(code, 0, "{summary}");
        assert_eq!(summary["counts"]["completed"], 2);
        assert_eq!(summary["jobs"], 4);
    }

    #[test]
    fn a_forced_batch_whose_threads_cannot_start_keeps_the_old_result() {
        let (batch, out) = rlc_batch("pool-failure-force");
        let (summary, code) = run_batch_file(&batch, &out, false, Some(2), ResultFormat::Csv);
        assert_eq!(code, 0, "{summary}");
        let files = [
            out.join(SUMMARY_FILE),
            out.join(METRICS_FILE),
            out.join("a").join("summary.json"),
            out.join("b").join("model.json"),
        ];
        let before: Vec<Vec<u8>> = files.iter().map(|f| fs::read(f).unwrap()).collect();

        let refused = refused();
        let (summary, code) = run_batch_file(&batch, &out, true, Some(4), ResultFormat::Csv);
        drop(refused);
        assert_e302(&summary, code);
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&fs::read(f).unwrap(), old, "{}", f.display());
        }
    }

    #[test]
    fn a_batch_starts_no_more_threads_than_it_has_cases() {
        let most = rayon::max_num_threads();
        for (jobs, cases, threads) in [
            (0, 3, 1),
            (1, 3, 1),
            (4, 3, 3),
            (3, 4, 3),
            (usize::MAX, 2, 2),
            (8, 0, 1),
            (usize::MAX, usize::MAX, most),
        ] {
            assert_eq!(
                thread_count_for(jobs, cases),
                threads,
                "jobs {jobs}, cases {cases}"
            );
        }
        // On one thread, no pool: the cases run on the calling thread.
        assert!(thread_pool(1, 3).unwrap().is_none());
        assert!(thread_pool(8, 1).unwrap().is_none());
        let pool = thread_pool(4, 3).unwrap().unwrap();
        assert_eq!(pool.current_num_threads(), 3);
    }

    #[test]
    fn write_case_model_failure_emits_w300_with_hint() {
        let missing_dir = std::env::temp_dir().join("openkeito-missing-batch-case-dir-for-w300");
        let _ = fs::remove_dir_all(&missing_dir);
        let mut summary = json!({ "warnings": [] });
        write_case_model(&missing_dir, "{}", &mut summary);
        let warnings = summary["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0]["code"], "W300");
        assert_eq!(warnings[0]["severity"], "warning");
        assert!(warnings[0]["message"]
            .as_str()
            .unwrap()
            .contains("model.json"));
        assert!(!warnings[0]["hint"].as_str().unwrap().is_empty());
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The one error of a document: its code and a message that names what
    /// failed and the injected error.
    fn assert_error(document: &Value, code: &str, message: &str) {
        assert_eq!(document["status"], "failed", "{document}");
        let errors = document["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{document}");
        assert_eq!(errors[0]["code"], code, "{document}");
        let text = errors[0]["message"].as_str().unwrap();
        assert!(
            text.contains(message) && text.contains("injected failure"),
            "{text}"
        );
    }

    /// A completed batch in `out` (on two threads, without failures).
    fn old_batch(batch: &Path, out: &Path) {
        let (summary, code) = run_batch_file(batch, out, false, Some(2), ResultFormat::Csv);
        assert_eq!(code, 0, "{summary}");
    }

    /// batch-metrics.csv or batch-summary.json cannot be written: the cases
    /// ran and have their results, the batch failed (code 1, E300), and
    /// the batch summary of the earlier batch is gone.
    #[test]
    fn batch_files_that_cannot_be_written_make_a_failed_batch() {
        for (op, file) in [
            (Op::Create, METRICS_FILE),
            (Op::Write, METRICS_FILE),
            (Op::Rename, SUMMARY_FILE),
        ] {
            let (batch, out) = rlc_batch(&format!("batch-files-{op:?}"));
            old_batch(&batch, &out);
            let _inject = Inject::new().fail(op, file);
            // One job: the cases run on this thread, which sees the failure.
            let (summary, code) = run_batch_file(&batch, &out, true, Some(1), ResultFormat::Csv);
            assert_eq!(code, EXIT_FAILED, "{file}");
            assert_error(&summary, "E300", "the batch summary cannot be written");
            assert_eq!(summary["counts"]["completed"], 2);
            assert!(!out.join(SUMMARY_FILE).exists(), "{file}");
            for case in ["a", "b"] {
                let text = fs::read_to_string(out.join(case).join("summary.json")).unwrap();
                let case_summary: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(case_summary["status"], "completed");
            }
        }
    }

    /// With --force, an old batch file that cannot be removed: nothing runs
    /// (code 2, E300). The batch summary goes first; the old cases stay.
    #[test]
    fn a_forced_batch_whose_old_files_cannot_be_cleared_runs_nothing() {
        let (batch, out) = rlc_batch("batch-clear");
        old_batch(&batch, &out);
        let metrics = fs::read(out.join(METRICS_FILE)).unwrap();
        let case = fs::read(out.join("a").join("summary.json")).unwrap();
        let _inject = Inject::new().fail(Op::Remove, METRICS_FILE);
        let (summary, code) = run_batch_file(&batch, &out, true, Some(1), ResultFormat::Csv);
        assert_eq!(code, EXIT_INVALID);
        assert_error(&summary, "E300", "the output directory cannot be cleared");
        assert!(summary.get("cases").is_none());
        assert!(!out.join(SUMMARY_FILE).exists());
        assert_eq!(fs::read(out.join(METRICS_FILE)).unwrap(), metrics);
        assert_eq!(fs::read(out.join("a").join("summary.json")).unwrap(), case);
    }

    /// The model.json of a case cannot be put in place: the case completes
    /// with W300, in the batch summary and in its own summary.json.
    #[test]
    fn a_case_model_that_cannot_be_written_is_a_warning_in_both_summaries() {
        let (batch, out) = rlc_batch("case-model");
        let _inject = Inject::new().fail(Op::Rename, "model.json");
        let (summary, code) = run_batch_file(&batch, &out, false, Some(1), ResultFormat::Csv);
        assert_eq!(code, 0, "{summary}");
        for (k, case) in ["a", "b"].iter().enumerate() {
            assert_eq!(summary["cases"][k]["warnings"], 1, "{summary}");
            let dir = out.join(case);
            assert_eq!(names(&dir), ["events.csv", "result.csv", "summary.json"]);
            let text = fs::read_to_string(dir.join("summary.json")).unwrap();
            let case_summary: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(case_summary["status"], "completed");
            assert_eq!(case_summary["warnings"][0]["code"], "W300", "{case}");
        }
    }

    /// A case whose run could not write its summary.json (events.csv could
    /// not be made) and whose model.json cannot be written either: W300 in
    /// the batch summary, and still no summary.json in the case directory,
    /// which would pass for a result.
    #[test]
    fn a_case_without_a_summary_gets_none_from_its_model_warning() {
        let (batch, out) = rlc_batch("case-model-no-summary");
        let _inject = Inject::new()
            .fail(Op::Create, "events.csv")
            .fail(Op::Rename, "model.json");
        let (summary, code) = run_batch_file(&batch, &out, false, Some(1), ResultFormat::Csv);
        assert_eq!(code, EXIT_FAILED, "{summary}");
        assert_eq!(summary["counts"]["failed"], 2, "{summary}");
        for (k, case) in ["a", "b"].iter().enumerate() {
            assert_eq!(summary["cases"][k]["warnings"], 1, "{summary}");
            assert_eq!(
                summary["cases"][k]["errors"][0]["code"], "E300",
                "{summary}"
            );
            assert_eq!(names(&out.join(case)), ["result.csv"], "{case}");
        }
    }

    /// With --force, a case that is not valid now and whose old model.json
    /// cannot be removed: the case is invalid with both errors, and has no
    /// summary.json that could pass for its result.
    #[test]
    fn an_old_case_model_that_cannot_be_removed_is_an_error_of_the_case() {
        let (batch, out) = rlc_batch("case-model-stale");
        old_batch(&batch, &out);
        let mut text: Value = serde_json::from_str(&fs::read_to_string(&batch).unwrap()).unwrap();
        text["cases"][1]["model"]["components"][1]["resistance_ohm"] = json!(-1.0);
        fs::write(&batch, text.to_string()).unwrap();
        let _inject = Inject::new().fail(Op::Remove, "model.json");
        let (summary, code) = run_batch_file(&batch, &out, true, Some(1), ResultFormat::Csv);
        assert_eq!(code, EXIT_FAILED, "{summary}");
        assert_eq!(summary["counts"]["invalid"], 1, "{summary}");
        let errors = summary["cases"][1]["errors"].as_array().unwrap();
        let last = errors.last().unwrap();
        assert_eq!(last["code"], "E300", "{summary}");
        assert!(last["message"]
            .as_str()
            .unwrap()
            .contains("the old model.json cannot be removed"));
        assert!(errors.len() >= 2, "{summary}");
        assert_eq!(names(&out.join("b")), ["model.json"]);
    }

    /// A panic in a case (a bug) is not caught: it ends the batch, which
    /// then has no batch summary, and the case no summary.json; those of
    /// the earlier batch went before the cases ran.
    #[test]
    fn a_panic_in_a_case_leaves_no_batch_summary() {
        let (batch, out) = rlc_batch("case-panic");
        old_batch(&batch, &out);
        let _inject = Inject::new().panic_after(Op::Write, "result.csv", 50);
        let caught = std::panic::catch_unwind(|| {
            run_batch_file(&batch, &out, true, Some(1), ResultFormat::Csv)
        });
        assert!(caught.is_err());
        assert!(!out.join(SUMMARY_FILE).exists());
        assert!(!out.join(METRICS_FILE).exists());
        // The model.json of the earlier batch stays beside the rows: a model,
        // not a result.
        assert_eq!(names(&out.join("a")), ["model.json", "result.csv"]);
    }
}
