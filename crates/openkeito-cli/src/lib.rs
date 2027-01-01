//! Running models and writing their results: the work behind the
//! `openkeito` command, shared with the Python package.
//!
//! Every entry point returns the JSON document that the command prints (the
//! summary) and an exit code: 0 success, 1 the simulation failed, 2 the model
//! or the request is invalid.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use openkeito_core::clock::Stopwatch;
use openkeito_core::{FrequencyScanner, Simulator};
use openkeito_model::{Diagnostic, Loaded};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub mod binary;
mod fault;
pub mod output;
mod writer;
pub use binary::ResultFormat;
use fault::Op;
pub use openkeito_core::ThreadSearch;
use output::{FORMAT_VERSION, RUN_SUMMARY, SCAN_SUMMARY};
use writer::RowTarget;

pub const EXIT_FAILED: u8 = 1;
pub const EXIT_INVALID: u8 = 2;

/// Switching events listed in summary.json; events.csv has all of them.
const SUMMARY_EVENTS: usize = 100;

pub fn request_error(path: impl Into<String>, message: String, hint: &str) -> Vec<Diagnostic> {
    vec![Diagnostic::error("E300", path, message, hint)]
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Parses and validates a model given as text. Returns the loaded model and
/// the SHA-256 of the text.
pub fn load_text(text: &str) -> Result<(Loaded, String), Vec<Diagnostic>> {
    match openkeito_model::document_format(text).as_deref() {
        Some(openkeito_model::BATCH_FORMAT) => {
            return Err(request_error(
                "format",
                "this is a batch file (format \"openkeito-batch\"), not a model".to_string(),
                "Run batch files with `openkeito batch <file> --out <dir>` (or \
                 `openkeito.run_batch` in Python).",
            ));
        }
        Some(openkeito_model::SCHEDULE_FORMAT) => {
            return Err(request_error(
                "format",
                "this is a schedule file (format \"openkeito-schedule\"), not a model".to_string(),
                "Validate schedule files with `openkeito validate <file>`, or convert them to \
                 models with the Python `openkeito.schedule` / `openkeito.transition` tools.",
            ));
        }
        _ => {}
    }
    let sha256 = sha256_hex(text.as_bytes());
    Ok((openkeito_model::load_str(text)?, sha256))
}

/// Reads and validates a model file. Returns the loaded model and the
/// SHA-256 of the file.
pub fn load_file(path: &Path) -> Result<(Loaded, String), Vec<Diagnostic>> {
    let bytes = fs::read(path).map_err(|e| {
        request_error(
            path.display().to_string(),
            format!("the model file cannot be read: {e}"),
            "Check the path.",
        )
    })?;
    let text = String::from_utf8(bytes).map_err(|_| {
        request_error(
            path.display().to_string(),
            "the model file is not UTF-8 text".to_string(),
            "Save the model as UTF-8 JSON.",
        )
    })?;
    load_text(&text)
}

/// The document of `openkeito validate` for a model labelled `label`. The
/// paths of its dll blocks are taken relative to the current directory.
pub fn validate_report(
    label: &str,
    result: Result<(Loaded, String), Vec<Diagnostic>>,
) -> (Value, u8) {
    validate_report_in(label, result, Path::new(""))
}

/// Like `validate_report`, for a model whose dll blocks give their paths
/// relative to `dir` (the folder of the model file). The DLLs are loaded and
/// compared with their blocks (E321–E327).
pub fn validate_report_in(
    label: &str,
    result: Result<(Loaded, String), Vec<Diagnostic>>,
    dir: &Path,
) -> (Value, u8) {
    let result = result.and_then(|(loaded, sha256)| {
        let errors = openkeito_core::dll::check(&loaded.model, dir);
        if errors.is_empty() {
            Ok((loaded, sha256))
        } else {
            Err(errors.into_iter().chain(loaded.warnings).collect())
        }
    });
    match result {
        Ok((loaded, sha256)) => (
            json!({
                "format": output::VALIDATE,
                "format_version": FORMAT_VERSION,
                "tool": "openkeito",
                "version": env!("CARGO_PKG_VERSION"),
                "valid": true,
                "model": {"path": label, "name": loaded.model.name, "sha256": sha256},
                "steps": openkeito_model::step_count(&loaded.model.simulation),
                "components": loaded.model.components.len(),
                "errors": [],
                "warnings": loaded.warnings,
            }),
            0,
        ),
        Err(diagnostics) => invalid_document("model", label, diagnostics),
    }
}

/// The diagnostics of a document that is not valid, as its `errors` and its
/// `warnings`. What refuses a document comes with the warnings found beside
/// the errors; every document of the command keeps the two apart, as the
/// document of a valid model does.
pub fn by_severity(diagnostics: Vec<Diagnostic>) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    diagnostics
        .into_iter()
        .partition(|d| d.severity == openkeito_model::Severity::Error)
}

/// Shared JSON envelope for an invalid `validate` report (`valid: false`) or
/// a failed request (`status: "failed"`). `format` is that of the document
/// the request would have given.
fn diagnostic_envelope(
    format: &str,
    kind: &str,
    label: &str,
    diagnostics: Vec<Diagnostic>,
    extra: &[(&str, Value)],
) -> Value {
    let (errors, warnings) = by_severity(diagnostics);
    let mut doc = json!({
        "format": format,
        "format_version": FORMAT_VERSION,
        "tool": "openkeito",
        "version": env!("CARGO_PKG_VERSION"),
        kind: {"path": label},
        "errors": errors,
        "warnings": warnings,
    });
    let obj = doc.as_object_mut().expect("envelope is an object");
    for (k, v) in extra {
        obj.insert((*k).to_string(), v.clone());
    }
    doc
}

/// Builds an invalid-document report (`"valid": false`) for `kind`
/// (`"model"`, `"schedule"`, or `"batch"`).
pub fn invalid_document(kind: &str, label: &str, diagnostics: Vec<Diagnostic>) -> (Value, u8) {
    (
        diagnostic_envelope(
            output::VALIDATE,
            kind,
            label,
            diagnostics,
            &[("valid", json!(false))],
        ),
        EXIT_INVALID,
    )
}

/// The document of `openkeito validate` for a schedule file.
pub fn validate_schedule_report(label: &str, text: &str) -> (Value, u8) {
    let sha256 = sha256_hex(text.as_bytes());
    match openkeito_model::load_schedule_str(text) {
        Ok(s) => (
            json!({
                "format": output::VALIDATE,
                "format_version": FORMAT_VERSION,
                "tool": "openkeito",
                "version": env!("CARGO_PKG_VERSION"),
                "valid": true,
                "schedule": {"path": label, "name": s.name, "sha256": sha256},
                "times": s.times.len(),
                "series": s.series.len(),
                "errors": [],
                "warnings": [],
            }),
            0,
        ),
        Err(diagnostics) => invalid_document("schedule", label, diagnostics),
    }
}

/// The document of a request that failed before or while running.
/// `diagnostics` may hold warnings beside the errors (those of a model that
/// is not valid): they go to `warnings`. `format` names the summary the
/// request was for: [`output::RUN_SUMMARY`] or [`output::SCAN_SUMMARY`].
pub fn failed(format: &str, label: &str, diagnostics: Vec<Diagnostic>) -> Value {
    diagnostic_envelope(
        format,
        "model",
        label,
        diagnostics,
        &[("status", json!("failed"))],
    )
}

/// The document of a failed `batch` request before its cases ran.
pub fn failed_batch(label: &str, diagnostics: Vec<Diagnostic>) -> Value {
    diagnostic_envelope(
        output::BATCH_SUMMARY,
        "batch",
        label,
        diagnostics,
        &[("command", json!("batch")), ("status", json!("failed"))],
    )
}

/// The document of `openkeito topology` for a model given as text: its
/// components with their terminals and nodes, its buses, its control blocks
/// with the signals between them, and what each diagnostic is about
/// (`openkeito_model::Topology`), with `valid`, `errors` and `warnings` as
/// `validate` reports them. A model that can be read has its connections
/// also when it is not valid (exit code 2); a text that cannot be read has
/// only the errors. The document does not depend on where the text came
/// from: the command, the WebAssembly module and the Python package return
/// the same one for the same text.
pub fn topology_report(text: &str) -> (Value, u8) {
    let envelope = topology_envelope;
    let wrong_kind = |what: &str, hint: &str| {
        let message = format!("this is a {what}, not a model");
        (
            envelope(false, request_error("format", message, hint)),
            EXIT_INVALID,
        )
    };
    match openkeito_model::document_format(text).as_deref() {
        Some(openkeito_model::BATCH_FORMAT) => {
            return wrong_kind(
                "batch file (format \"openkeito-batch\")",
                "Give the model of one case: `openkeito topology <model>`.",
            )
        }
        Some(openkeito_model::SCHEDULE_FORMAT) => {
            return wrong_kind(
                "schedule file (format \"openkeito-schedule\")",
                "Give a model: a schedule file has no circuit. The Python `openkeito.schedule` \
                 and `openkeito.transition` tools make models of a schedule.",
            )
        }
        _ => {}
    }
    let (model, diagnostics) = match openkeito_model::parse_str(text) {
        Ok(read) => read,
        Err(errors) => return (envelope(false, errors), EXIT_INVALID),
    };
    let topology = openkeito_model::topology(&model, &diagnostics);
    let valid = diagnostics
        .iter()
        .all(|d| d.severity != openkeito_model::Severity::Error);
    let mut document = envelope(valid, diagnostics);
    let object = document.as_object_mut().expect("envelope is an object");
    object.insert(
        "model".into(),
        json!({"name": model.name, "sha256": sha256_hex(text.as_bytes())}),
    );
    let parts = serde_json::to_value(&topology).expect("topology serializes");
    if let Value::Object(parts) = parts {
        object.extend(parts);
    }
    (document, if valid { 0 } else { EXIT_INVALID })
}

/// The head of the document of `openkeito topology`.
fn topology_envelope(valid: bool, diagnostics: Vec<Diagnostic>) -> Value {
    let (errors, warnings) = by_severity(diagnostics);
    json!({
        "format": output::TOPOLOGY,
        "format_version": FORMAT_VERSION,
        "tool": "openkeito",
        "version": env!("CARGO_PKG_VERSION"),
        "command": "topology",
        "valid": valid,
        "errors": errors,
        "warnings": warnings,
    })
}

/// Name of the file that `openkeito topology --out <dir>` writes.
pub const TOPOLOGY_FILE: &str = "topology.json";

/// `openkeito topology <model> [--out <dir>]`: the document of
/// [`topology_report`] for a model file. With `out`, the document is also
/// written into that directory as `topology.json`; a file of that name that
/// is already there is refused unless `force` is given.
pub fn topology_file(path: &Path, out: Option<&Path>, force: bool) -> (Value, u8) {
    let refused = |errors: Vec<Diagnostic>| (topology_envelope(false, errors), EXIT_INVALID);
    let text = match fs::read(path).map(String::from_utf8) {
        Ok(Ok(text)) => text,
        Ok(Err(_)) => {
            return refused(request_error(
                path.display().to_string(),
                "the model file is not UTF-8 text".to_string(),
                "Save the model as UTF-8 JSON.",
            ))
        }
        Err(e) => {
            return refused(request_error(
                path.display().to_string(),
                format!("the model file cannot be read: {e}"),
                "Check the path.",
            ))
        }
    };
    let (document, code) = topology_report(&text);
    let Some(out) = out else {
        return (document, code);
    };
    let file = out.join(TOPOLOGY_FILE);
    if file.exists() && !force {
        return refused(request_error(
            file.display().to_string(),
            "the output directory already holds a topology.json".to_string(),
            "Use a new output directory, or pass --force to overwrite.",
        ));
    }
    let written = fault::check(Op::CreateDir, out)
        .and_then(|()| fs::create_dir_all(out))
        .and_then(|()| output::write_json_atomic(&file, &document));
    match written {
        Ok(()) => (document, code),
        Err(e) => refused(not_writable(&file, "topology.json", &e)),
    }
}

/// Where the connections that `topology` reports for a validated model
/// differ from the circuit the solver builds of it
/// (`openkeito_core::component_nodes`); empty when they agree. For every
/// component: the nodes of its terminals are the nodes its expansion into
/// elements asked for, and where it has branch voltages, U(<name>) is
/// V(first terminal) - V(second terminal), phase by phase. The nodes other
/// than gnd must be the same; gnd must be a terminal where the circuit asks
/// for it by name. A connection to gnd that a component makes inside (the
/// shunt capacitances of a line, the star point of a machine) is not seen.
pub fn topology_mismatches(model: &openkeito_model::ValidatedModel) -> Vec<String> {
    let topology = openkeito_model::topology(model, &[]);
    compare_with_netlist(&topology, &openkeito_core::component_nodes(model))
}

/// See [`topology_mismatches`].
pub fn compare_with_netlist(
    topology: &openkeito_model::Topology,
    built: &[openkeito_core::ComponentNodes],
) -> Vec<String> {
    use std::collections::BTreeSet;
    let ground = openkeito_model::GROUND;
    let mut found = Vec::new();
    if topology.components.len() != built.len() {
        found.push(format!(
            "topology has {} components, the circuit {}",
            topology.components.len(),
            built.len()
        ));
    }
    for (c, b) in topology.components.iter().zip(built) {
        if c.name != b.name {
            found.push(format!(
                "component \"{}\" is \"{}\" in the circuit",
                c.name, b.name
            ));
            continue;
        }
        let ours: BTreeSet<&str> = c
            .terminals
            .iter()
            .flat_map(|t| t.nodes.iter().map(String::as_str))
            .collect();
        let mut theirs: BTreeSet<&str> = b.nodes.iter().map(String::as_str).collect();
        // A star point that is grounded inside (a synchronous machine) is a
        // terminal at gnd that the expansion does not ask for by name.
        if ours.contains(ground) {
            theirs.insert(ground);
        }
        if ours != theirs {
            found.push(format!(
                "\"{}\" ({}): the terminals name the nodes {ours:?}, the circuit uses {theirs:?}",
                c.name, c.type_name
            ));
        }
        for (suffix, terms) in &b.voltages {
            // "" of a component with two nodes, ".a" of a phase.
            let phase = openkeito_model::PHASES
                .iter()
                .position(|p| suffix.strip_prefix('.') == Some(p));
            // A voltage at inner nodes (the filter capacitor of a
            // grid-forming converter, U(<name>.filter.a)) or of one of the
            // elements of a component (U(<name>.upper_switch.a) of a
            // two-level bridge) is not one between two of its terminals.
            if !suffix.is_empty() && phase.is_none() {
                continue;
            }
            // The phase voltages of a converter with dc nodes are those
            // between its first two terminals (the bus and the star point).
            let (first, second) = match &c.terminals[..] {
                [first, second] => (first, Some(second)),
                [first, second, ..] if phase.is_some() => (first, Some(second)),
                // The phase voltages of a machine with an ungrounded star
                // point (its only terminal is the bus) are against gnd.
                [first] if phase.is_some() => (first, None),
                _ => {
                    found.push(format!(
                        "\"{}\" has a branch voltage in the circuit and {} terminals",
                        c.name,
                        c.terminals.len()
                    ));
                    break;
                }
            };
            let at = |t: &openkeito_model::TerminalTopology| match (phase, t.nodes.len()) {
                (_, 1) | (None, _) => t.nodes.first().cloned(),
                (Some(p), _) => t.nodes.get(p).cloned(),
            };
            let mut expected: Vec<(String, f64)> = [(at(first), 1.0), (second.and_then(at), -1.0)]
                .into_iter()
                .filter_map(|(n, c)| n.filter(|n| n != ground).map(|n| (n, c)))
                .collect();
            let mut terms = terms.clone();
            let order = |a: &(String, f64), b: &(String, f64)| a.0.cmp(&b.0);
            expected.sort_by(order);
            terms.sort_by(order);
            if expected != terms {
                found.push(format!(
                    "U({}{suffix}) is {terms:?} in the circuit, {expected:?} by the terminals",
                    c.name
                ));
            }
        }
    }
    found
}

/// Shortest text that reads back as exactly the same number.
pub fn number(v: f64) -> String {
    let mut text = String::new();
    push_number(&mut text, v);
    text
}

/// Appends the text of `number` to `line`, without a string of its own for
/// each value: a result file has one per column and row.
fn push_number(line: &mut String, v: f64) {
    use std::fmt::Write;
    write!(line, "{v:e}").expect("a string takes any text");
}

/// Where the text of a result file goes: into the file (and its path), or
/// into memory.
enum Sink {
    File(BufWriter<fs::File>, PathBuf),
    Memory(Vec<u8>),
}

impl Sink {
    fn create(path: &Path) -> std::io::Result<Sink> {
        fault::check(Op::Create, path)?;
        Ok(Sink::File(
            BufWriter::new(fs::File::create(path)?),
            path.to_path_buf(),
        ))
    }

    /// As [`Sink::create`], with a buffer of `capacity` bytes (the binary
    /// result files, 8 bytes per value, take a larger one than text).
    fn create_with_capacity(path: &Path, capacity: usize) -> std::io::Result<Sink> {
        fault::check(Op::Create, path)?;
        Ok(Sink::File(
            BufWriter::with_capacity(capacity, fs::File::create(path)?),
            path.to_path_buf(),
        ))
    }

    fn memory() -> Sink {
        Sink::Memory(Vec::new())
    }

    /// Flushes and closes the file; returns the text kept in memory.
    fn finish(self) -> std::io::Result<Option<String>> {
        match self {
            Sink::File(mut w, path) => {
                fault::check(Op::Write, &path)?;
                w.flush().map(|_| None)
            }
            Sink::Memory(bytes) => Ok(Some(
                String::from_utf8(bytes).expect("the result files are UTF-8"),
            )),
        }
    }
}

impl Write for Sink {
    #[inline]
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Sink::File(w, path) => {
                fault::check(Op::Write, path)?;
                w.write(buf)
            }
            Sink::Memory(bytes) => bytes.write(buf),
        }
    }

    #[inline]
    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self {
            Sink::File(w, path) => {
                fault::check(Op::Write, path)?;
                w.write_all(buf)
            }
            Sink::Memory(bytes) => {
                bytes.extend_from_slice(buf);
                Ok(())
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Sink::File(w, path) => {
                fault::check(Op::Write, path)?;
                w.flush()
            }
            Sink::Memory(_) => Ok(()),
        }
    }
}

/// Writes a whole file of a result: into `path`, or into memory (the text
/// is returned).
fn write_text(
    path: Option<&Path>,
    content: impl FnOnce(&mut Sink) -> std::io::Result<()>,
) -> std::io::Result<Option<String>> {
    let mut sink = match path {
        Some(p) => Sink::create(p)?,
        None => Sink::memory(),
    };
    content(&mut sink)?;
    sink.finish()
}

fn write_events(w: &mut Sink, events: &[openkeito_core::SwitchEvent]) -> std::io::Result<()> {
    write_events_header(w)?;
    write_event_rows(w, events)
}

fn write_events_header(w: &mut Sink) -> std::io::Result<()> {
    writeln!(w, "time_s,component,action,interrupted_current_a")
}

fn write_event_rows(w: &mut Sink, events: &[openkeito_core::SwitchEvent]) -> std::io::Result<()> {
    for e in events {
        let current = e.interrupted_current_a.map(number).unwrap_or_default();
        writeln!(
            w,
            "{},{},{},{}",
            number(e.time_s),
            e.component,
            e.action,
            current
        )?;
    }
    Ok(())
}

/// The switching events of a run as they come: what the summary says of
/// them, and with an output directory events.csv, so that a long run does not
/// keep them all in memory (ADR 0014). One thread at a time has it: that of
/// the solver, or the one that writes the rows.
#[derive(Default)]
struct EventLog {
    /// The first events (`SUMMARY_EVENTS`).
    first: Vec<openkeito_core::SwitchEvent>,
    count: usize,
    counts: BTreeMap<String, BTreeMap<&'static str, u64>>,
    /// events.csv, once it is made, or why it could not be written.
    file: Option<std::io::Result<Sink>>,
}

impl EventLog {
    /// Counts the next events of the run.
    fn count(&mut self, events: &[openkeito_core::SwitchEvent]) {
        let room = SUMMARY_EVENTS - self.first.len();
        self.first
            .extend_from_slice(&events[..events.len().min(room)]);
        self.count += events.len();
        for e in events {
            if !self.counts.contains_key(&e.component) {
                self.counts.insert(e.component.clone(), BTreeMap::new());
            }
            let of_component = self.counts.get_mut(&e.component).expect("inserted");
            *of_component.entry(e.action).or_default() += 1;
        }
    }

    /// Writes the next events into `path`. The first call makes the file, so
    /// a run whose events never fill the buffer of the solver makes it after
    /// its end. After a failure nothing more is written.
    fn write(&mut self, path: &Path, events: &[openkeito_core::SwitchEvent]) {
        let file = self.file.get_or_insert_with(|| {
            let mut sink = Sink::create(path)?;
            write_events_header(&mut sink)?;
            Ok(sink)
        });
        if let Ok(sink) = file {
            if let Err(e) = write_event_rows(sink, events) {
                *file = Err(e);
            }
        }
    }

    /// Events that come during the run: an error ends it. The error itself
    /// stays in `file` for the document of the failed run.
    fn receive(
        &mut self,
        path: &Path,
        events: &[openkeito_core::SwitchEvent],
    ) -> std::io::Result<()> {
        self.count(events);
        self.write(path, events);
        match &self.file {
            Some(Err(e)) => Err(std::io::Error::new(e.kind(), e.to_string())),
            _ => Ok(()),
        }
    }
}

/// Phasors of the steady state: name, unit, rms magnitude, angle (cosine
/// reference), real and imaginary parts.
fn write_phasors(w: &mut Sink, phasors: &[openkeito_core::PhasorValue]) -> std::io::Result<()> {
    writeln!(w, "quantity,unit,rms,angle_deg,real,imag")?;
    for p in phasors {
        writeln!(
            w,
            "{},{},{},{},{},{}",
            p.name,
            p.unit,
            number(p.value.norm()),
            number(p.value.arg().to_degrees()),
            number(p.value.re),
            number(p.value.im)
        )?;
    }
    Ok(())
}

/// What to do with the result of a run.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Directory for the result files; `None` keeps everything in memory.
    pub out: Option<PathBuf>,
    /// Overwrite an existing result in `out`.
    pub force: bool,
    /// Keep every row in memory (for the Python package).
    pub keep_rows: bool,
    /// How the rows go into the output directory: `result.csv` (or
    /// `scan.csv`), or the binary `result.okbin` (`scan.okbin`).
    pub result_format: ResultFormat,
    /// Largest number of threads of the run, instead of `simulation.threads`
    /// of the model: `--threads` of `openkeito run`, and 1 for the cases of
    /// a batch that runs several cases at the same time.
    pub threads: Option<usize>,
    /// Whether the run measures how many of those threads pay off, and how
    /// often (`--thread-search`). The rows, events and counts are the same.
    pub thread_search: ThreadSearch,
    /// Let a thread of its own write the rows, so that the solver does not
    /// write them itself, and `events.csv` with them. The files are the same
    /// byte for byte.
    /// On one processor, or when the system refuses the thread, the thread
    /// of the run writes them as without it. `scan` does not use it.
    pub output_thread: bool,
    /// The folder that the paths of dll blocks are relative to: that of the
    /// model file. `None`: the current directory.
    pub model_dir: Option<PathBuf>,
}

/// The rows of a run kept in memory: one vector per column.
#[derive(Debug, Clone, Default)]
pub struct Rows {
    /// `time_s` or `frequency_hz`.
    pub axis: Vec<f64>,
    pub names: Vec<String>,
    pub values: Vec<Vec<f64>>,
}

/// The frequency-dependent lines of a model for its summary: the number of
/// poles (a pair counts two) and the travel time of every mode, and the
/// record of the fit as the model gives it (its errors are what the fitting
/// program measured; W232 says when they are above the tolerance).
fn frequency_dependent_lines(model: &openkeito_model::Model) -> Vec<Value> {
    let order = |poles: &[openkeito_model::PoleValue]| -> usize {
        poles.iter().map(|p| if p.is_pair() { 2 } else { 1 }).sum()
    };
    model
        .components
        .iter()
        .filter_map(|c| match c {
            openkeito_model::Component::FrequencyDependentLine(l) => Some(json!({
                "name": l.name,
                "travel_times_s": l.modes.iter().map(|m| m.travel_time_s).collect::<Vec<_>>(),
                "characteristic_admittance_poles": l.modes.iter()
                    .map(|m| order(&m.characteristic_admittance.poles_per_s)).collect::<Vec<_>>(),
                "propagation_poles": l.modes.iter()
                    .map(|m| order(&m.propagation.poles_per_s)).collect::<Vec<_>>(),
                "fit": l.fit,
            })),
            _ => None,
        })
        .collect()
}

/// The phase-domain lines of a model for its summary: the number of groups,
/// their travel times, the number of poles (a pair counts two) of Yc, of
/// every group and of the correction, and the record of the fit as the model
/// gives it (W236 says when it misses the rule of the fit).
fn phase_domain_lines(model: &openkeito_model::Model) -> Vec<Value> {
    let order = |poles: &[openkeito_model::PoleValue]| -> usize {
        poles.iter().map(|p| if p.is_pair() { 2 } else { 1 }).sum()
    };
    model
        .components
        .iter()
        .filter_map(|c| match c {
            openkeito_model::Component::PhaseDomainLine(l) => Some(json!({
                "name": l.name,
                "travel_times_s": l.propagation.iter().map(|g| g.travel_time_s).collect::<Vec<_>>(),
                "characteristic_admittance_poles": order(&l.characteristic_admittance.poles_per_s),
                "propagation_poles": l.propagation.iter()
                    .map(|g| order(&g.poles_per_s)).collect::<Vec<_>>(),
                "correction_poles": l.passivity_correction.as_ref().map(|c| order(&c.poles_per_s)),
                "fit": l.fit,
            })),
            _ => None,
        })
        .collect()
}

/// The summary of a run, its exit code and, if asked for, its rows.
#[derive(Debug, Clone)]
pub struct RunOutput {
    pub summary: Value,
    pub code: u8,
    pub rows: Option<Rows>,
    /// The result files as text, by file name ("result.csv", "events.csv",
    /// "phasors.csv", "scan.csv"), byte for byte what a run into a directory
    /// writes: only from [`run_texts`] and [`scan_texts`].
    pub texts: Vec<(&'static str, String)>,
}

impl RunOutput {
    /// The model or the request is invalid: nothing ran.
    /// `format` is [`output::RUN_SUMMARY`] or [`output::SCAN_SUMMARY`].
    pub fn invalid(format: &str, label: &str, errors: Vec<Diagnostic>) -> RunOutput {
        RunOutput {
            summary: failed(format, label, errors),
            code: EXIT_INVALID,
            rows: None,
            texts: Vec::new(),
        }
    }

    /// The run could not write its result.
    fn failed(format: &str, label: &str, errors: Vec<Diagnostic>, rows: Option<Rows>) -> RunOutput {
        RunOutput {
            summary: failed(format, label, errors),
            code: EXIT_FAILED,
            rows,
            texts: Vec::new(),
        }
    }
}

/// Smallest, largest and largest absolute value and the last value of each
/// column, updated row by row.
#[derive(Debug, Clone)]
struct Statistics {
    min: Vec<f64>,
    max: Vec<f64>,
    max_abs: Vec<f64>,
    last: Vec<f64>,
}

impl Statistics {
    fn new(n: usize) -> Self {
        Statistics {
            min: vec![f64::INFINITY; n],
            max: vec![f64::NEG_INFINITY; n],
            max_abs: vec![0.0; n],
            last: vec![f64::NAN; n],
        }
    }

    fn add(&mut self, values: &[f64]) {
        for (k, &v) in values.iter().enumerate() {
            if v.is_finite() {
                self.min[k] = self.min[k].min(v);
                self.max[k] = self.max[k].max(v);
                self.max_abs[k] = self.max_abs[k].max(v.abs());
            }
            self.last[k] = v;
        }
    }

    fn to_json(&self, names: &[String]) -> Value {
        let finite = |v: f64| if v.is_finite() { json!(v) } else { Value::Null };
        Value::Array(
            names
                .iter()
                .enumerate()
                .map(|(k, n)| {
                    json!({
                        "name": n,
                        "min": finite(self.min[k]),
                        "max": finite(self.max[k]),
                        "max_abs": finite(self.max_abs[k]),
                        "last": finite(self.last[k]),
                    })
                })
                .collect(),
        )
    }
}

/// The files of a result (of a run or of a scan), `summary.json` first:
/// without it, what is left of an interrupted run does not pass for a result.
const RESULT_FILES: [&str; 7] = [
    "summary.json",
    "result.csv",
    "result.okbin",
    "events.csv",
    "phasors.csv",
    "scan.csv",
    "scan.okbin",
];

fn not_writable(path: &Path, what: &str, e: &std::io::Error) -> Vec<Diagnostic> {
    request_error(
        path.display().to_string(),
        format!("{what} cannot be written: {e}"),
        "Check that the output directory is writable.",
    )
}

/// Removes any existing result files (`summary.json`, `result.csv`,
/// `result.okbin`, `events.csv`, `phasors.csv`, `scan.csv`, `scan.okbin`) from
/// `out` so a `--force` run
/// never leaves an old completed result behind when the new run is invalid.
pub fn clear_stale_results(out: &Path) -> Result<(), Vec<Diagnostic>> {
    for path in RESULT_FILES
        .iter()
        .map(|n| out.join(n))
        .filter(|p| p.exists())
    {
        fault::check(Op::Remove, &path)
            .and_then(|()| fs::remove_file(&path))
            .map_err(|e| {
                request_error(
                    path.display().to_string(),
                    format!("the old result cannot be removed: {e}"),
                    "Close programs that hold the file open, or use a new output directory.",
                )
            })?;
    }
    Ok(())
}

/// The output directory of one result.
struct OutDir {
    dir: PathBuf,
}

impl OutDir {
    /// Creates the directory. A result that is already there is refused, or
    /// with `force` removed (every file of it, so that nothing of the old
    /// result stays next to the new one; other files are not touched).
    fn prepare(out: &Path, force: bool) -> Result<OutDir, Vec<Diagnostic>> {
        let has_existing = RESULT_FILES.iter().any(|n| out.join(n).exists());
        if !force && has_existing {
            return Err(request_error(
                out.display().to_string(),
                "the output directory already holds a result".to_string(),
                "Use a new output directory for every run, or pass --force to overwrite.",
            ));
        }
        if force {
            clear_stale_results(out)?;
        }
        fault::check(Op::CreateDir, out)
            .and_then(|()| fs::create_dir_all(out))
            .map_err(|e| {
                request_error(
                    out.display().to_string(),
                    format!("the output directory cannot be created: {e}"),
                    "Check that the output directory is writable.",
                )
            })?;
        Ok(OutDir {
            dir: out.to_path_buf(),
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn display(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }
}

/// Bytes of binary rows collected before they are handed to the file.
const BINARY_CHUNK: usize = 64 * 1024;
/// The buffer of the file of a binary result.
const BINARY_BUFFER: usize = 256 * 1024;

/// The rows of a result on their way to the result file (or its text in
/// memory) and, if asked for, into memory as numbers.
struct Table {
    writer: Option<Sink>,
    rows: Option<Rows>,
    /// Rows go to the file as 8-byte values, not as text.
    binary: bool,
    line: String,
    /// The rows of a binary file that are not yet handed to the writer.
    chunk: Vec<u8>,
    /// How many rows `chunk` holds.
    pending: u64,
    written: u64,
}

impl Table {
    /// Creates the file of the rows (`result.csv`, `result.okbin`, or for
    /// `scan` `scan.csv`, `scan.okbin`) in `dir` (when there is one; without
    /// one, with `keep_text`, the text of a csv file in memory) and writes its
    /// header: for csv the axis and the column names, for binary the prefix
    /// and the description of the columns (`columns` as summary.json lists
    /// them).
    fn create(
        dir: Option<&OutDir>,
        format: ResultFormat,
        scan: bool,
        columns: &Value,
        names: &[String],
        keep_rows: bool,
        keep_text: bool,
    ) -> Result<Table, Vec<Diagnostic>> {
        let binary = format == ResultFormat::Binary;
        let mut line = String::from(if scan { "frequency_hz" } else { "time_s" });
        for n in names {
            line.push(',');
            line.push_str(n);
        }
        line.push('\n');
        let header = if binary {
            binary::header_bytes(scan, columns)
        } else {
            line.clone().into_bytes()
        };
        let writer = match dir {
            Some(d) => {
                let path = d.path(format.file_name(scan));
                let created = if binary {
                    Sink::create_with_capacity(&path, BINARY_BUFFER)
                } else {
                    Sink::create(&path)
                };
                let mut w = created.map_err(|e| not_writable(&path, "the result file", &e))?;
                w.write_all(&header)
                    .map_err(|e| not_writable(&path, "the result file", &e))?;
                Some(w)
            }
            None if keep_text && !binary => {
                let mut w = Sink::memory();
                w.write_all(&header).expect("memory is writable");
                Some(w)
            }
            None => None,
        };
        Ok(Table {
            writer,
            rows: keep_rows.then(|| Rows {
                axis: Vec::new(),
                names: names.to_vec(),
                values: vec![Vec::new(); names.len()],
            }),
            binary,
            line,
            chunk: Vec::new(),
            pending: 0,
            written: 0,
        })
    }

    /// Adds one row. A value that does not exist is an empty cell in the
    /// file and NaN in memory (and in a binary file).
    fn row(
        &mut self,
        axis: f64,
        values: impl Iterator<Item = Option<f64>> + Clone,
    ) -> std::io::Result<()> {
        if let Some(w) = self.writer.as_mut() {
            if self.binary {
                self.chunk.extend_from_slice(&axis.to_le_bytes());
                for v in values.clone() {
                    self.chunk
                        .extend_from_slice(&v.unwrap_or(f64::NAN).to_le_bytes());
                }
                self.pending += 1;
                if self.chunk.len() >= BINARY_CHUNK {
                    if let Err(e) = w.write_all(&self.chunk) {
                        // The rows of the chunk are not in the file, and not
                        // counted (the row that failed is not counted either).
                        self.written -= self.pending - 1;
                        self.chunk.clear();
                        self.pending = 0;
                        return Err(e);
                    }
                    self.chunk.clear();
                    self.pending = 0;
                }
            } else {
                self.line.clear();
                push_number(&mut self.line, axis);
                for v in values.clone() {
                    self.line.push(',');
                    if let Some(v) = v {
                        push_number(&mut self.line, v);
                    }
                }
                self.line.push('\n');
                w.write_all(self.line.as_bytes())?;
            }
        }
        if let Some(r) = self.rows.as_mut() {
            r.axis.push(axis);
            for (col, v) in r.values.iter_mut().zip(values) {
                col.push(v.unwrap_or(f64::NAN));
            }
        }
        self.written += 1;
        Ok(())
    }

    /// Flushes and closes the file; returns the text kept in memory.
    fn finish(&mut self) -> std::io::Result<Option<String>> {
        let rows = std::mem::take(&mut self.pending);
        match self.writer.take() {
            Some(mut w) => {
                if !self.chunk.is_empty() {
                    let chunk = std::mem::take(&mut self.chunk);
                    if let Err(e) = w.write_all(&chunk) {
                        self.written -= rows;
                        return Err(e);
                    }
                }
                w.finish()
            }
            None => Ok(None),
        }
    }
}

/// What becomes of the rows of a run: the result file and the rows in
/// memory, the statistics of the columns and the time of the last row. The
/// row at which the file fails counts in none of them. In a binary file the
/// rows before it in the same chunk are lost too: `Table::written` leaves them
/// out, but the statistics, the time of the last row and the rows in memory
/// keep them, also when the last chunk fails after the run.
struct RowConsumer {
    table: Table,
    statistics: Statistics,
    last_time: Option<f64>,
    events: EventsFile,
}

/// events.csv of the output directory, and what becomes of its events.
type EventsFile = Option<(PathBuf, Arc<Mutex<EventLog>>)>;

fn receive_events(
    file: &EventsFile,
    events: &[openkeito_core::SwitchEvent],
) -> std::io::Result<()> {
    let (path, log) = file.as_ref().expect("events are sent into a directory");
    let mut log = log.lock().expect("one thread at a time writes");
    log.receive(path, events)
}

/// Lets the events of the run go into `file` while it goes on: from the
/// thread that writes the rows, when there is one, or else from that of the
/// solver.
fn send_events<T: RowTarget>(
    simulator: &mut Simulator,
    sink: &mut writer::RowSink<T>,
    file: EventsFile,
) {
    if file.is_none() {
        return;
    }
    match sink.events() {
        Some(mut over) => simulator.send_events_to(move |events| over.give(events)),
        None => simulator.send_events_to(move |events| receive_events(&file, &events)),
    }
}

impl RowConsumer {
    fn new(table: Table, columns: usize, events: EventsFile) -> RowConsumer {
        RowConsumer {
            table,
            statistics: Statistics::new(columns),
            last_time: None,
            events,
        }
    }
}

impl RowTarget for RowConsumer {
    fn row(&mut self, t: f64, values: &[f64]) -> std::io::Result<()> {
        self.table.row(t, values.iter().copied().map(Some))?;
        self.statistics.add(values);
        self.last_time = Some(t);
        Ok(())
    }

    fn events(&mut self, events: Vec<openkeito_core::SwitchEvent>) -> std::io::Result<()> {
        receive_events(&self.events, &events)
    }
}

/// Thin wrapper around the production result writer (`Table`) for benchmark
/// examples that compare compute-only runs against OKBIN v1 and CSV output.
#[doc(hidden)]
pub struct ResultWriter {
    table: Table,
    columns: usize,
}

impl RowTarget for ResultWriter {
    fn row(&mut self, t: f64, values: &[f64]) -> std::io::Result<()> {
        self.table.row(t, values.iter().copied().map(Some))
    }

    fn events(&mut self, _: Vec<openkeito_core::SwitchEvent>) -> std::io::Result<()> {
        unreachable!("the benchmark keeps its events")
    }
}

impl ResultWriter {
    /// Creates `result.csv` or `result.okbin` in `out` using the same writer,
    /// buffering, and header format as `openkeito run`.
    pub fn create(
        out: &Path,
        force: bool,
        format: ResultFormat,
        columns: &Value,
        names: &[String],
    ) -> Result<Self, Vec<Diagnostic>> {
        let dir = OutDir::prepare(out, force)?;
        let table = Table::create(Some(&dir), format, false, columns, names, false, false)?;
        Ok(Self {
            table,
            columns: names.len(),
        })
    }

    /// Writes one time-domain result row.
    pub fn row(&mut self, time_s: f64, values: &[f64]) -> std::io::Result<()> {
        RowTarget::row(self, time_s, values)
    }

    /// Runs `solve`, whose rows a thread of their own writes, as
    /// `RunOptions::output_thread`. Returns what `solve` returned, the error
    /// of the thread, and `timing.output_thread` of the summary (null when
    /// the system refused the thread).
    pub fn run_on_thread<R>(
        &mut self,
        solve: impl FnOnce(&mut dyn FnMut(f64, &[f64]) -> std::io::Result<()>) -> R,
    ) -> (R, Option<std::io::Error>, Value) {
        let columns = self.columns;
        let driven = writer::drive(self, columns, true, |sink| {
            solve(&mut |t, values| sink.row(t, values))
        });
        (driven.result, driven.error, json!(driven.report))
    }

    /// Flushes and closes the result file.
    pub fn finish(&mut self) -> std::io::Result<()> {
        self.table.finish().map(|_| ())
    }
}

/// Writes `summary.json` (when there is a directory) and returns the output
/// of the command. It is written last and as a whole ([`output::write_atomic`]):
/// a directory with a `summary.json` holds a result whose end state is known.
fn finish(
    label: &str,
    dir: Option<&OutDir>,
    summary: Value,
    code: u8,
    rows: Option<Rows>,
    texts: Vec<(&'static str, String)>,
) -> RunOutput {
    if let Some(d) = dir {
        let path = d.path("summary.json");
        if let Err(e) = output::write_json_atomic(&path, &summary) {
            let format = summary["format"].as_str().expect("a summary has a format");
            return RunOutput::failed(format, label, not_writable(&path, "summary.json", &e), rows);
        }
    }
    RunOutput {
        summary,
        code,
        rows,
        texts,
    }
}

/// Runs a loaded model. `label` names it in the summary (its path, or
/// "<inline>").
pub fn run_loaded(label: &str, loaded: &Loaded, sha256: &str, opts: &RunOptions) -> RunOutput {
    run_to::<
        fn(&[String], &[String], f64, &[f64], &[f64], &mut Vec<(usize, f64)>) -> Result<(), String>,
    >(label, loaded, sha256, opts, false, ControllerArg::None)
}

/// Runs a loaded model with an external controller called at `t = 0` and
/// every `interval_steps` steps.
pub fn run_loaded_with_controller<C>(
    label: &str,
    loaded: &Loaded,
    sha256: &str,
    opts: &RunOptions,
    interval_steps: u64,
    controller: C,
) -> RunOutput
where
    C: FnMut(
        &[String],
        &[String],
        f64,
        &[f64],
        &[f64],
        &mut Vec<(usize, f64)>,
    ) -> Result<(), String>,
{
    run_to(
        label,
        loaded,
        sha256,
        opts,
        false,
        ControllerArg::Some {
            interval_steps,
            controller,
        },
    )
}

/// Runs a loaded model without touching any file: the result files come
/// back as text in `texts` of the output ("result.csv", "events.csv" and,
/// with a steady-state initialization, "phasors.csv"), byte for byte what
/// [`run_loaded`] writes into a directory. The summary is the one of a run
/// without a directory. For hosts without files (the browser).
pub fn run_texts(label: &str, loaded: &Loaded, sha256: &str, threads: Option<usize>) -> RunOutput {
    let opts = RunOptions {
        threads,
        ..RunOptions::default()
    };
    run_to::<
        fn(&[String], &[String], f64, &[f64], &[f64], &mut Vec<(usize, f64)>) -> Result<(), String>,
    >(label, loaded, sha256, &opts, true, ControllerArg::None)
}

/// Computes the frequency scan of a loaded model without touching any file:
/// "scan.csv" comes back as text in `texts` of the output.
pub fn scan_texts(label: &str, loaded: &Loaded, sha256: &str) -> RunOutput {
    scan_to(label, loaded, sha256, &RunOptions::default(), true)
}

enum ControllerArg<C> {
    None,
    Some { interval_steps: u64, controller: C },
}

/// `keep_text`: without an output directory, keep the result files as text.
fn run_to<C>(
    label: &str,
    loaded: &Loaded,
    sha256: &str,
    opts: &RunOptions,
    keep_text: bool,
    controller: ControllerArg<C>,
) -> RunOutput
where
    C: FnMut(
        &[String],
        &[String],
        f64,
        &[f64],
        &[f64],
        &mut Vec<(usize, f64)>,
    ) -> Result<(), String>,
{
    let model = &loaded.model;
    if opts.force {
        if let Some(out) = opts.out.as_deref() {
            if let Err(e) = clear_stale_results(out) {
                return RunOutput::invalid(RUN_SUMMARY, label, e);
            }
        }
    }
    let build_started = Stopwatch::start();
    let dir_of_model = opts.model_dir.as_deref().unwrap_or(Path::new(""));
    let mut simulator = match Simulator::new_in(model, dir_of_model) {
        Ok(s) => s,
        Err(errors) => return RunOutput::invalid(RUN_SUMMARY, label, errors),
    };
    if let Some(threads) = opts.threads {
        simulator.set_threads(threads);
    }
    simulator.set_thread_search(opts.thread_search);
    let build_s = build_started.elapsed_s();

    let dir = match opts
        .out
        .as_deref()
        .map(|out| OutDir::prepare(out, opts.force))
    {
        Some(Ok(d)) => Some(d),
        Some(Err(e)) => return RunOutput::invalid(RUN_SUMMARY, label, e),
        None => None,
    };
    let columns = simulator.columns().to_vec();
    let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let columns_json = json!(columns);
    let table = match Table::create(
        dir.as_ref(),
        opts.result_format,
        false,
        &columns_json,
        &names,
        opts.keep_rows,
        keep_text,
    ) {
        Ok(t) => t,
        Err(e) => return RunOutput::invalid(RUN_SUMMARY, label, e),
    };
    let mut texts = Vec::new();
    let log = Arc::new(Mutex::new(EventLog::default()));
    let events_file: EventsFile = (dir.as_ref()).map(|d| (d.path("events.csv"), Arc::clone(&log)));
    let mut consumer = RowConsumer::new(table, names.len(), events_file.clone());

    let started = Stopwatch::start();
    let threaded = opts.output_thread && openkeito_core::available_threads() > 1;
    let driven = writer::drive(&mut consumer, names.len(), threaded, |sink| {
        send_events(&mut simulator, sink, events_file);
        match controller {
            ControllerArg::None => simulator.run_with_stats(|t, values| sink.row(t, values)),
            ControllerArg::Some {
                interval_steps,
                mut controller,
            } => {
                let signal_names = simulator.signal_names().to_vec();
                let col_names = names.clone();
                simulator.run_with_stats_and_controller(
                    |t, values| sink.row(t, values),
                    interval_steps,
                    move |t, columns, signals, updates| {
                        controller(&col_names, &signal_names, t, columns, signals, updates)
                    },
                )
            }
        }
    });
    let (stats, result) = driven.result;
    let result = match driven.error {
        Some(e) => Err(openkeito_core::SimError::Output(e)),
        None => result,
    };
    // The rows written before a failure stay in result.csv.
    // The text kept in memory comes back after a failure too.
    let RowConsumer {
        mut table,
        statistics,
        last_time,
        events: _,
    } = consumer;
    let finished = table
        .finish()
        .map(|text| texts.extend(text.map(|t| ("result.csv", t))));
    let result = result.and_then(|_| finished.map_err(openkeito_core::SimError::Output));
    let elapsed_s = started.elapsed_s();

    let path_of_format = |format: ResultFormat| {
        dir.as_ref()
            .filter(|_| format == opts.result_format)
            .map(|d| d.display(format.file_name(false)))
    };
    let mut warnings = loaded.warnings.clone();
    warnings.extend(stats.warnings.iter().cloned());
    // The events not sent during the run: without a directory, all of them.
    let mut log = std::mem::take(&mut *log.lock().expect("the run has ended"));
    log.count(&stats.events);
    let mut summary = json!({
        "format": RUN_SUMMARY,
        "format_version": FORMAT_VERSION,
        "tool": "openkeito",
        "version": env!("CARGO_PKG_VERSION"),
        "model": {"path": label, "name": model.name, "sha256": sha256},
        "simulation": {
            "method": model.simulation.method.as_str(),
            "time_step_s": model.simulation.time_step_s,
            "end_time_s": model.simulation.end_time_s,
            "steps": openkeito_model::step_count(&model.simulation),
            "output_interval_steps": model.simulation.output_interval(),
            "initialization": model.simulation.initialization.as_str(),
            "switching": model.simulation.switching().as_str(),
            "partitioning": model.simulation.partitioning().as_str(),
            // The largest number of threads asked for: by the caller, or by
            // the model ("auto": as many as the machine offers).
            // `solver.threads` is the most that solved a step.
            "threads": match opts.threads.unwrap_or(model.simulation.threads()) {
                usize::MAX => json!("auto"),
                n => json!(n.max(1)),
            },
        },
        "result": {
            "result_format": opts.result_format.as_str(),
            "csv_path": path_of_format(ResultFormat::Csv),
            "binary_path": path_of_format(ResultFormat::Binary),
            "rows": table.written,
            "last_time_s": last_time,
            "time_column": "time_s",
            "columns": columns,
            "statistics": statistics.to_json(&names),
        },
        "warnings": warnings,
        "elapsed_s": elapsed_s,
        // What the run counted, also up to a failure: the switching events
        // before a singular matrix are often its cause.
        "solver": {
            "unknowns": stats.unknowns,
            "linear_solver": stats.linear_solver,
            // The parts the circuit was divided into at its travelling-wave
            // lines, each with its own matrix (1: not divided), the unknowns
            // of the largest part, the lines that join parts, and the
            // threads that solved the parts.
            "parts": stats.parts,
            "largest_part_unknowns": stats.largest_part_unknowns,
            "links": stats.links,
            "threads": stats.threads,
            // The parts take their own switching actions and instants
            // within a step (false: the steps with actions are solved over
            // the whole circuit).
            "switching_by_parts": stats.switching_by_parts,
            // Why not: "one part", "asked for" (OPENKEITO_WHOLE_SWITCHING),
            // "a latch", "a travel time of one step", "a link without
            // separate ends", "a line end in two parts", "a line end without
            // nodes"; null when the parts take their own.
            "switching_whole_reason": stats.switching_whole_reason,
            // In a divided circuit, the steps not solved as steps without an
            // action, and their time (timing.action_steps_s).
            "steps_with_actions": stats.steps_with_actions,
            "max_condition_estimate": stats.max_condition_estimate,
            "steps": stats.steps,
            "factorizations": stats.factorizations,
            "solves": stats.solves,
            "resolves": stats.resolves,
            "max_resolves_per_step": stats.max_resolves_per_step,
            "cycle_fallbacks": stats.cycle_fallbacks,
            "operating_point_iterations": stats.operating_point_iterations,
            "max_operating_point_iterations_per_stage": stats.max_operating_point_iterations,
            // With "switching": "interpolated": the instants placed within
            // time steps, the steps solved in parts, and the steps in which
            // the limit of instants was reached (W270).
            "instants_within_steps": stats.instants_within_steps,
            "split_steps": stats.split_steps,
            "instant_limit_steps": stats.instant_limit_steps,
            // The passes over the control blocks of closed loops beyond the
            // first pass of each grid point; 0 without a loop.
            "control_loop_iterations": stats.control_loop_iterations,
        },
        "timing": {
            "build_s": build_s,
            "factorize_s": stats.timing.factorize_s,
            "solve_s": stats.timing.solve_s,
            "output_s": stats.timing.output_s,
            "run_s": stats.timing.total_s,
            "action_steps_s": stats.timing.action_steps_s,
        },
        "events": log.first,
        "event_count": log.count,
        "events_truncated": log.count > SUMMARY_EVENTS,
        "event_counts": log.counts,
    });
    let object = summary.as_object_mut().expect("summary is an object");
    if !stats.artificial_lines.is_empty() {
        object["solver"]["artificial_lines"] = json!(stats.artificial_lines);
    }
    if let Some(moved) = &stats.moved_instants {
        // The switching instants that an ill-conditioned matrix moved away
        // from their commands (W276).
        object.insert("moved_instants".into(), json!(moved));
    }
    if opts.thread_search != ThreadSearch::Repeat {
        // Asked for by the caller, as `simulation.threads`.
        object["simulation"]["thread_search"] = json!(opts.thread_search.as_str());
    }
    if let Some(report) = &driven.report {
        // Only a run whose rows a thread of their own wrote.
        object["timing"]["output_thread"] = json!(report);
    }
    if let Some(choice) = &stats.thread_choice {
        // How the run chose the threads of its steps solved part by part
        // (only a run that searched: not one part, exact threads, one
        // thread or the steps with actions over the whole circuit). The
        // search is timed, so this is not among the counts of `solver`.
        object["timing"]["thread_choice"] = json!(choice);
    }
    if let Some(balance) = &stats.part_balance {
        // How the parts were grouped on the threads by their switching
        // events (only a run that solved steps part by part on two or more
        // threads with three or more parts per thread). It decides which
        // thread solves a part, not what a part computes, so it is not
        // among the counts of `solver` either.
        object["timing"]["part_balance"] = json!(balance);
    }
    if !stats.dlls.is_empty() {
        // The DLLs of the dll blocks: what they are, their calls and messages.
        object.insert("control_dlls".into(), json!(stats.dlls));
    }
    if !stats.load_frequency_limits.is_empty() {
        // The loads that measure their frequency: the grid points at which
        // the deviation was held at maximum_deviation_hz.
        let loads: Vec<Value> = stats
            .load_frequency_limits
            .iter()
            .map(|(name, n)| json!({"name": name, "limited_points": n}))
            .collect();
        object.insert("load_frequencies".into(), json!(loads));
    }
    let lines = frequency_dependent_lines(model);
    if !lines.is_empty() {
        object.insert("frequency_dependent_lines".into(), json!(lines));
    }
    let lines = phase_domain_lines(model);
    if !lines.is_empty() {
        object.insert("phase_domain_lines".into(), json!(lines));
    }
    let code = match &result {
        Ok(()) => {
            object.insert("status".into(), json!("completed"));
            object.insert("errors".into(), json!([]));
            0
        }
        Err(e) => {
            object.insert("status".into(), json!("failed"));
            object.insert("errors".into(), json!([e.to_diagnostic()]));
            EXIT_FAILED
        }
    };
    let rows = table.rows.take();
    if let Some(init) = &stats.initialization {
        let mut block = json!(init);
        block["phasors"] = Value::Array(
            init.phasors
                .iter()
                .map(|p| {
                    json!({"name": p.name, "unit": p.unit, "rms": p.value.norm(),
                           "angle_deg": p.value.arg().to_degrees()})
                })
                .collect(),
        );
        if let Some(d) = &dir {
            let path = d.path("phasors.csv");
            if let Err(e) = write_text(Some(&path), |w| write_phasors(w, &init.phasors)) {
                return RunOutput::failed(
                    RUN_SUMMARY,
                    label,
                    not_writable(&path, "phasors.csv", &e),
                    rows,
                );
            }
            block["phasors_csv_path"] = json!(path.display().to_string());
        } else if keep_text {
            let text = write_text(None, |w| write_phasors(w, &init.phasors));
            texts.extend(
                text.expect("memory is writable")
                    .map(|t| ("phasors.csv", t)),
            );
        }
        object.insert("initialization".into(), block);
    }
    match &dir {
        Some(d) => {
            let path = d.path("events.csv");
            log.write(&path, &stats.events);
            let file = log.file.take().expect("made by the write");
            if let Err(e) = file.and_then(Sink::finish) {
                return RunOutput::failed(
                    RUN_SUMMARY,
                    label,
                    not_writable(&path, "events.csv", &e),
                    rows,
                );
            }
            object.insert("events_csv_path".into(), json!(path.display().to_string()));
        }
        None => {
            object.insert("all_events".into(), json!(stats.events));
            if keep_text {
                let text = write_text(None, |w| write_events(w, &stats.events));
                texts.extend(text.expect("memory is writable").map(|t| ("events.csv", t)));
            }
        }
    }
    finish(label, dir.as_ref(), summary, code, rows, texts)
}

/// Computes the frequency scan of a loaded model.
pub fn scan_loaded(label: &str, loaded: &Loaded, sha256: &str, opts: &RunOptions) -> RunOutput {
    scan_to(label, loaded, sha256, opts, false)
}

/// `keep_text`: without an output directory, keep scan.csv as text.
fn scan_to(
    label: &str,
    loaded: &Loaded,
    sha256: &str,
    opts: &RunOptions,
    keep_text: bool,
) -> RunOutput {
    let model = &loaded.model;
    if opts.force {
        if let Some(out) = opts.out.as_deref() {
            if let Err(e) = clear_stale_results(out) {
                return RunOutput::invalid(SCAN_SUMMARY, label, e);
            }
        }
    }
    let build_started = Stopwatch::start();
    let scanner = match FrequencyScanner::new(model) {
        Ok(s) => s,
        Err(diagnostics) => return RunOutput::invalid(SCAN_SUMMARY, label, diagnostics),
    };
    let build_s = build_started.elapsed_s();
    let dir = match opts
        .out
        .as_deref()
        .map(|out| OutDir::prepare(out, opts.force))
    {
        Some(Ok(d)) => Some(d),
        Some(Err(e)) => return RunOutput::invalid(SCAN_SUMMARY, label, e),
        None => None,
    };
    let columns = scanner.columns().to_vec();
    let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let frequencies = scanner.frequencies().to_vec();
    let columns_json = json!(columns);
    let mut table = match Table::create(
        dir.as_ref(),
        opts.result_format,
        true,
        &columns_json,
        &names,
        opts.keep_rows,
        keep_text,
    ) {
        Ok(t) => t,
        Err(e) => return RunOutput::invalid(SCAN_SUMMARY, label, e),
    };
    let mut texts = Vec::new();
    let started = Stopwatch::start();
    let result = scanner.run(|f, values| table.row(f, values.iter().copied()));
    let finished = table
        .finish()
        .map(|text| texts.extend(text.map(|t| ("scan.csv", t))));
    let result = result.and_then(|stats| {
        finished
            .map(|_| stats)
            .map_err(openkeito_core::SimError::Output)
    });
    let elapsed_s = started.elapsed_s();
    let path_of_format = |format: ResultFormat| {
        dir.as_ref()
            .filter(|_| format == opts.result_format)
            .map(|d| d.display(format.file_name(true)))
    };
    let mut summary = json!({
        "format": SCAN_SUMMARY,
        "format_version": FORMAT_VERSION,
        "tool": "openkeito",
        "version": env!("CARGO_PKG_VERSION"),
        "command": "scan",
        "model": {"path": label, "name": model.name, "sha256": sha256},
        "frequency_scan": {
            "frequencies": frequencies.len(),
            "first_hz": frequencies.first(),
            "last_hz": frequencies.last(),
        },
        "result": {
            "result_format": opts.result_format.as_str(),
            "csv_path": path_of_format(ResultFormat::Csv),
            "binary_path": path_of_format(ResultFormat::Binary),
            "rows": table.written,
            "frequency_column": "frequency_hz",
            "columns": columns,
        },
        "warnings": loaded.warnings,
        "elapsed_s": elapsed_s,
    });
    let object = summary.as_object_mut().expect("summary is an object");
    let code = match result {
        Ok(stats) => {
            object.insert("status".into(), json!("completed"));
            object.insert("errors".into(), json!([]));
            object.insert(
                "solver".into(),
                json!({
                    "unknowns": stats.unknowns,
                    "linear_solver": stats.linear_solver,
                    "max_condition_estimate": stats.max_condition_estimate,
                    "factorizations": stats.factorizations,
                    "solves": stats.solves,
                }),
            );
            object.insert(
                "timing".into(),
                json!({
                    "build_s": build_s,
                    "factorize_s": stats.factorize_s,
                    "solve_s": stats.solve_s,
                    "output_s": stats.output_s,
                    "run_s": stats.total_s,
                }),
            );
            object.insert(
                "singular_frequencies_hz".into(),
                json!(stats.singular_frequencies_hz),
            );
            object.insert("warnings".into(), json!(stats.warnings));
            0
        }
        Err(e) => {
            object.insert("status".into(), json!("failed"));
            object.insert("errors".into(), json!([e.to_diagnostic()]));
            EXIT_FAILED
        }
    };
    let rows = table.rows.take();
    finish(label, dir.as_ref(), summary, code, rows, texts)
}

/// `openkeito batch` and its threads: not for hosts without threads and
/// files (the browser).
#[cfg(feature = "native")]
pub mod batch;

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers of a row have the characters that `{:e}` gives each of
    /// them alone, and read back as the same bits.
    #[test]
    fn the_numbers_of_a_row_are_the_shortest_texts_that_read_back() {
        let mut values = vec![
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.1,
            1e21,
            5e-324,
            -5e-324,
            f64::MIN_POSITIVE,
            f64::from_bits(f64::MIN_POSITIVE.to_bits() - 1),
            f64::MAX,
            f64::MIN,
            f64::EPSILON,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        // Every bit pattern, by the generator splitmix64.
        let mut state = 1u64;
        for _ in 0..100_000 {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            values.push(f64::from_bits(z ^ (z >> 31)));
        }
        let mut line = String::new();
        for row in values.chunks(7) {
            line.clear();
            for &v in row {
                push_number(&mut line, v);
                line.push(',');
            }
            for (&v, text) in row.iter().zip(line.split(',')) {
                assert_eq!(text, format!("{v:e}"));
                assert_eq!(text, number(v));
                let back: f64 = text.parse().unwrap();
                assert!(back.to_bits() == v.to_bits() || (v.is_nan() && back.is_nan()));
            }
        }
    }

    /// A row of a CSV file, with the empty cell of a value that does not
    /// exist.
    #[test]
    fn a_row_of_a_csv_file_leaves_a_missing_value_empty() {
        let names = ["a", "b", "c"].map(String::from);
        let format = ResultFormat::Csv;
        let mut table =
            Table::create(None, format, false, &json!([]), &names, false, true).unwrap();
        let row = [Some(-0.0), None, Some(1.5e-7)];
        table.row(2e-5, row.into_iter()).unwrap();
        table
            .row(3.0, [None, None, Some(f64::NAN)].into_iter())
            .unwrap();
        let text = table.finish().unwrap().unwrap();
        assert_eq!(text, "time_s,a,b,c\n2e-5,-0e0,,1.5e-7\n3e0,,,NaN\n");
    }
}
