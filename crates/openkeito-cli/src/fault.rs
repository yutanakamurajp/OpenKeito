//! Failures injected into the file and thread operations of the command, for
//! the tests of its error paths: a full disk, a file that cannot be created,
//! renamed or removed, a thread that the system refuses, a panic in the
//! middle of a run.
//!
//! Every such operation calls [`check`] with what it does and the path it
//! does it to. Outside the tests of this crate `check` is `Ok(())` and
//! compiles to nothing. In them, an [`Inject`] makes the operations that it
//! names fail (or panic) on the thread that made it, so that tests running
//! side by side do not see each other's failures. The thread that writes the
//! rows of a run (`writer.rs`) takes the failures of the thread that starts
//! it ([`share`]); the threads of a batch with more than one job do not see
//! them.

/// An operation that can be made to fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    /// Creating a directory (`create_dir_all`).
    CreateDir,
    /// Creating a file: a result file, or the temporary file of
    /// [`crate::output::write_atomic`] (named after the file it becomes).
    Create,
    /// Writing into a file or flushing it.
    Write,
    /// Moving a finished file onto its name.
    Rename,
    /// Removing the file of an earlier result.
    Remove,
    /// Starting the threads of a batch (the path is "jobs"; the pool is
    /// asked only in the tests: outside them its own errors are the ones),
    /// or the thread that writes the rows of a run ("rows").
    Spawn,
}

/// `Ok(())`: nothing is injected outside the tests.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn check(_op: Op, _path: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

/// The failures of this thread, for a thread that it starts: none outside
/// the tests.
#[cfg(not(test))]
pub(crate) struct Shared;

#[cfg(not(test))]
pub(crate) fn share() -> Shared {
    Shared
}

#[cfg(not(test))]
impl Shared {
    pub(crate) fn adopt(self) {}
}

#[cfg(test)]
pub(crate) use injected::{check, share, Inject};

#[cfg(test)]
mod injected {
    use super::Op;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::io;
    use std::path::Path;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    /// The message of an injected error.
    pub(crate) const MESSAGE: &str = "injected failure";

    struct Rule {
        op: Op,
        /// The file name that the rule is for; `None`: every file.
        name: Option<&'static str>,
        /// Calls that pass before the first failure; from then on, every
        /// call fails.
        skip: u64,
        /// Only one call fails.
        once: bool,
        /// The calls that the rule has met, by the name of their thread.
        calls: BTreeMap<Option<String>, u64>,
        kind: io::ErrorKind,
        panic: bool,
    }

    thread_local! {
        static RULES: RefCell<Shared> = RefCell::new(Shared::default());
    }

    /// The failures of a thread and of those it shares them with: a call
    /// counts for all of them.
    #[derive(Clone, Default)]
    pub(crate) struct Shared(Arc<Mutex<Vec<Rule>>>);

    impl Shared {
        fn rules(&self) -> MutexGuard<'_, Vec<Rule>> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// Makes them the failures of this thread too.
        pub(crate) fn adopt(self) {
            RULES.with(|r| *r.borrow_mut() = self);
        }
    }

    pub(crate) fn share() -> Shared {
        RULES.with(|r| r.borrow().clone())
    }

    /// The failure of `op` on `path` when a rule of this thread asks for it.
    ///
    /// # Panics
    ///
    /// When the rule asks for a panic in the place of the error.
    pub(crate) fn check(op: Op, path: &Path) -> io::Result<()> {
        let name = path.file_name().and_then(|n| n.to_str());
        let hit = RULES.with(|rules| {
            let rules = rules.borrow();
            let mut rules = rules.rules();
            let rule = rules
                .iter_mut()
                .find(|r| r.op == op && (r.name.is_none() || r.name == name))?;
            let thread = std::thread::current().name().map(String::from);
            *rule.calls.entry(thread).or_default() += 1;
            if rule.skip > 0 {
                rule.skip -= 1;
                return None;
            }
            let failure = (rule.kind, rule.panic);
            if rule.once {
                rule.skip = u64::MAX;
            }
            Some(failure)
        });
        match hit {
            None => Ok(()),
            Some((_, true)) => panic!("injected panic: {op:?} {}", path.display()),
            Some((kind, false)) => Err(io::Error::new(kind, MESSAGE)),
        }
    }

    /// The failures of this thread while it lives (one at a time): dropped,
    /// also when a test fails, it removes them all.
    #[must_use = "the failures end when it is dropped"]
    pub(crate) struct Inject;

    impl Inject {
        pub(crate) fn new() -> Inject {
            RULES.with(|r| r.borrow().rules().clear());
            Inject
        }

        fn add(self, op: Op, name: Option<&'static str>, skip: u64, panic: bool) -> Inject {
            RULES.with(|r| {
                r.borrow().rules().push(Rule {
                    op,
                    name,
                    skip,
                    once: false,
                    calls: BTreeMap::new(),
                    kind: io::ErrorKind::Other,
                    panic,
                })
            });
            self
        }

        /// Every `op` on a file named `name` fails.
        pub(crate) fn fail(self, op: Op, name: &'static str) -> Inject {
            self.add(op, Some(name), 0, false)
        }

        /// Every `op`, on any path, fails.
        pub(crate) fn fail_all(self, op: Op) -> Inject {
            self.add(op, None, 0, false)
        }

        /// `op` on `name` passes `skip` times, then fails every time (a disk
        /// that becomes full).
        pub(crate) fn fail_after(self, op: Op, name: &'static str, skip: u64) -> Inject {
            self.add(op, Some(name), skip, false)
        }

        /// `op` on `name` passes `skip` times, then panics.
        pub(crate) fn panic_after(self, op: Op, name: &'static str, skip: u64) -> Inject {
            self.add(op, Some(name), skip, true)
        }

        /// `op` on `name` never fails: only for `calls`.
        pub(crate) fn watch(self, op: Op, name: &'static str) -> Inject {
            self.add(op, Some(name), u64::MAX, false)
        }

        /// How often each thread (by its name) has made a call that the last
        /// rule is for.
        pub(crate) fn calls(&self) -> BTreeMap<Option<String>, u64> {
            RULES.with(|r| r.borrow().rules().last().expect("a rule").calls.clone())
        }

        /// The last rule fails one call only.
        pub(crate) fn once(self) -> Inject {
            RULES.with(|r| r.borrow().rules().last_mut().expect("a rule").once = true);
            self
        }

        /// The last rule fails with an error of `kind`.
        pub(crate) fn kind(self, kind: io::ErrorKind) -> Inject {
            RULES.with(|r| r.borrow().rules().last_mut().expect("a rule").kind = kind);
            self
        }
    }

    impl Drop for Inject {
        fn drop(&mut self) {
            RULES.with(|r| r.borrow().rules().clear());
        }
    }
}

/// The error paths of `run`, `scan`, `topology` and of the files written as
/// a whole, under the failures above. Each says what the caller gets (exit
/// code, status, diagnostic) and what the output directory holds after it:
/// never a `summary.json` that is not that of this run.
#[cfg(test)]
mod tests {
    use super::injected::MESSAGE;
    use super::{Inject, Op};
    use crate::{
        binary, load_file, output, run_loaded, scan_loaded, topology_file, ResultFormat,
        RunOptions, RunOutput,
    };
    use crate::{EXIT_FAILED, EXIT_INVALID};
    use serde_json::Value;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn example(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name)
    }

    /// A new directory of its own, removed with what it holds when the test
    /// ends (also when it fails); the output directory goes in it.
    struct Scratch(PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("openkeito-fault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn run(model: &str, out: &Path, force: bool) -> RunOutput {
        run_as(model, out, force, ResultFormat::Csv)
    }

    fn run_as(model: &str, out: &Path, force: bool, result_format: ResultFormat) -> RunOutput {
        let (loaded, sha256) = load_file(&example(model)).unwrap();
        let opts = RunOptions {
            out: Some(out.to_path_buf()),
            force,
            result_format,
            ..RunOptions::default()
        };
        run_loaded(model, &loaded, &sha256, &opts)
    }

    /// summary.json in `out` is `summary`: its status, errors and rows (the
    /// statistics can read back one ulp off).
    fn assert_same_summary(out: &Path, summary: &Value) {
        let text = fs::read_to_string(out.join("summary.json")).unwrap();
        let on_disk: Value = serde_json::from_str(&text).unwrap();
        for key in ["format", "status", "errors", "elapsed_s"] {
            assert_eq!(on_disk[key], summary[key], "{key}");
        }
        assert_eq!(on_disk["result"]["rows"], summary["result"]["rows"]);
    }

    /// The one error of a summary: its code, and a message that says what
    /// could not be done and why (the injected error).
    fn assert_error(summary: &Value, code: &str, message: &str) {
        assert_eq!(summary["status"], "failed", "{summary}");
        let errors = summary["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{summary}");
        assert_eq!(errors[0]["code"], code, "{summary}");
        assert_eq!(errors[0]["severity"], "error");
        let text = errors[0]["message"].as_str().unwrap();
        assert!(text.contains(message) && text.contains(MESSAGE), "{text}");
        assert!(!errors[0]["hint"].as_str().unwrap().is_empty());
    }

    /// A completed result of the RLC example in `out`.
    fn old_result(out: &Path) -> Vec<(String, Vec<u8>)> {
        let old = run("rlc.json", out, false);
        assert_eq!(old.code, 0, "{}", old.summary);
        names(out)
            .into_iter()
            .map(|n| {
                let bytes = fs::read(out.join(&n)).unwrap();
                (n, bytes)
            })
            .collect()
    }

    #[test]
    fn an_output_directory_that_cannot_be_made_runs_nothing() {
        let dir = scratch("create-dir");
        let out = dir.join("out");
        let _inject = Inject::new()
            .fail_all(Op::CreateDir)
            .kind(std::io::ErrorKind::PermissionDenied);
        let output = run("rlc.json", &out, false);
        assert_eq!(output.code, EXIT_INVALID);
        assert_error(
            &output.summary,
            "E300",
            "the output directory cannot be created",
        );
        let (loaded, sha256) = load_file(&example("three_phase_fault.json")).unwrap();
        let opts = RunOptions {
            out: Some(out.clone()),
            ..RunOptions::default()
        };
        let scanned = scan_loaded("scan", &loaded, &sha256, &opts);
        assert_eq!(scanned.code, EXIT_INVALID);
        assert_error(
            &scanned.summary,
            "E300",
            "the output directory cannot be created",
        );
        let (document, code) = topology_file(&example("rlc.json"), Some(&out), false);
        assert_eq!(code, EXIT_INVALID);
        assert_eq!(document["valid"], false);
        assert_eq!(document["errors"][0]["code"], "E300");
        assert!(!out.exists());
    }

    #[test]
    fn a_result_file_that_cannot_be_made_runs_nothing() {
        let dir = scratch("create-csv");
        let out = dir.join("out");
        let _inject = Inject::new().fail(Op::Create, "result.csv");
        let output = run("rlc.json", &out, false);
        assert_eq!(output.code, EXIT_INVALID);
        assert_error(&output.summary, "E300", "the result file cannot be written");
        assert!(names(&out).is_empty());
    }

    /// The disk becomes full after the header and 99 rows: the run stops
    /// with E210, and its summary.json (another file) says so, in the place
    /// of the completed one. The failure is injected above the buffer of the
    /// file, so the 99 rows handed to it still reach the file whole; on a
    /// disk that is really full the buffer cannot be written either, and
    /// result.csv can hold fewer rows than `result.rows`, ending anywhere
    /// (docs/model.md, "What a summary.json means").
    #[test]
    fn a_full_disk_stops_the_run_with_e210_and_a_summary_that_says_so() {
        let dir = scratch("full-disk");
        let out = dir.join("out");
        old_result(&out);
        let _inject = Inject::new().fail_after(Op::Write, "result.csv", 100);
        let output = run("rlc.json", &out, true);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_same_summary(&out, &output.summary);
        assert_eq!(output.summary["result"]["rows"], 99);
        // Only because the failure is above the buffer (see above).
        let csv = fs::read_to_string(out.join("result.csv")).unwrap();
        assert_eq!(csv.lines().count(), 100);
        assert_eq!(names(&out), ["events.csv", "result.csv", "summary.json"]);
    }

    /// `statistics` and `last_time_s` of a run that a full disk stopped are
    /// those of the rows handed to the csv file, by the solver or by a thread
    /// of their own: the row that it refused, and those behind it, are in
    /// neither.
    #[test]
    fn a_full_disk_leaves_the_statistics_of_the_rows_that_it_took() {
        let (loaded, sha256) = load_file(&example("rlc.json")).unwrap();
        let opts = RunOptions {
            keep_rows: true,
            ..RunOptions::default()
        };
        let all = run_loaded("rlc", &loaded, &sha256, &opts).rows.unwrap();
        let dir = scratch("full-disk-statistics");
        // The header and `rows` rows.
        for (rows, output_thread) in [1, 2, 99, 1500]
            .into_iter()
            .flat_map(|n| [(n, false), (n, true)])
        {
            let out = dir.join(format!("{rows}-{output_thread}"));
            let _inject = Inject::new().fail_after(Op::Write, "result.csv", rows as u64 + 1);
            let output = if output_thread {
                run_on_thread("rlc.json", &out, false, ResultFormat::Csv)
            } else {
                run("rlc.json", &out, false)
            };
            assert_error(&output.summary, "E210", "writing the result failed");
            let result = &output.summary["result"];
            assert_eq!(result["rows"], rows);
            assert_eq!(result["last_time_s"], all.axis[rows - 1]);
            let statistics = result["statistics"].as_array().unwrap();
            assert_eq!(statistics.len(), all.values.len());
            for (of, column) in statistics.iter().zip(&all.values) {
                // The row after them would change what is compared.
                assert_ne!(column[rows], column[rows - 1]);
                let taken = &column[..rows];
                let max = |values: &mut dyn Iterator<Item = f64>| values.fold(f64::MIN, f64::max);
                assert_eq!(of["last"], taken[rows - 1]);
                assert_eq!(of["max"], max(&mut taken.iter().copied()));
                assert_eq!(of["min"], -max(&mut taken.iter().map(|v| -v)));
                assert_eq!(of["max_abs"], max(&mut taken.iter().map(|v| v.abs())));
            }
        }
    }

    #[test]
    fn a_full_disk_stops_a_scan_with_e210() {
        let dir = scratch("full-disk-scan");
        let out = dir.join("out");
        let (loaded, sha256) = load_file(&example("three_phase_fault.json")).unwrap();
        let opts = RunOptions {
            out: Some(out.clone()),
            ..RunOptions::default()
        };
        let _inject = Inject::new().fail_after(Op::Write, "scan.csv", 11);
        let output = scan_loaded("scan", &loaded, &sha256, &opts);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_same_summary(&out, &output.summary);
        assert_eq!(output.summary["result"]["rows"], 10);
        let csv = fs::read_to_string(out.join("scan.csv")).unwrap();
        assert_eq!(csv.lines().count(), 11);
    }

    /// The binary file cannot be made: nothing runs, as with the csv file.
    #[test]
    fn a_binary_result_file_that_cannot_be_made_runs_nothing() {
        let dir = scratch("create-okbin");
        let out = dir.join("out");
        let _inject = Inject::new().fail(Op::Create, "result.okbin");
        let output = run_as("rlc.json", &out, false, ResultFormat::Binary);
        assert_eq!(output.code, EXIT_INVALID);
        assert_error(&output.summary, "E300", "the result file cannot be written");
        assert!(names(&out).is_empty());

        let (loaded, sha256) = load_file(&example("three_phase_fault.json")).unwrap();
        let opts = RunOptions {
            out: Some(out.clone()),
            result_format: ResultFormat::Binary,
            ..RunOptions::default()
        };
        let _inject = Inject::new().fail(Op::Create, "scan.okbin");
        let scanned = scan_loaded("scan", &loaded, &sha256, &opts);
        assert_eq!(scanned.code, EXIT_INVALID);
        assert_error(
            &scanned.summary,
            "E300",
            "the result file cannot be written",
        );
        assert!(names(&out).is_empty());
    }

    /// The disk becomes full after the header and three chunks of rows: the
    /// run stops with E210 and the rows of the chunk that was lost are not
    /// in `result.rows`, so that the file holds exactly the rows counted.
    #[test]
    fn a_full_disk_stops_a_binary_run_with_e210_and_counts_the_rows_in_the_file() {
        let dir = scratch("full-disk-okbin");
        let out = dir.join("out");
        old_result(&out);
        // 3 columns of 8 bytes: a chunk of 64 KiB is 2731 rows.
        let _inject = Inject::new().fail_after(Op::Write, "result.okbin", 3);
        let output = run_as("rlc.json", &out, true, ResultFormat::Binary);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_same_summary(&out, &output.summary);
        assert_eq!(output.summary["result"]["rows"], 2 * 2731);
        let bytes = fs::read(out.join("result.okbin")).unwrap();
        let parsed = binary::parse(&bytes).unwrap();
        assert_eq!((parsed.complete_rows, parsed.trailing_bytes), (2 * 2731, 0));
        assert_eq!(names(&out), ["events.csv", "result.okbin", "summary.json"]);
    }

    /// The rows that are left in the last chunk cannot be written when the
    /// run ends: E210, and the rows of that chunk are not counted.
    #[test]
    fn a_binary_run_whose_last_rows_cannot_be_written_says_so() {
        let dir = scratch("last-chunk-okbin");
        let out = dir.join("out");
        // The header, three chunks of 2731 rows; then the last 1808 rows.
        let _inject = Inject::new().fail_after(Op::Write, "result.okbin", 4);
        let output = run_as("rlc.json", &out, false, ResultFormat::Binary);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_eq!(output.summary["result"]["rows"], 3 * 2731);
        let parsed = binary::parse(&fs::read(out.join("result.okbin")).unwrap()).unwrap();
        assert_eq!((parsed.complete_rows, parsed.trailing_bytes), (3 * 2731, 0));
    }

    #[test]
    fn a_full_disk_stops_a_binary_scan_with_e210() {
        let dir = scratch("full-disk-scan-okbin");
        let out = dir.join("out");
        let (loaded, sha256) = load_file(&example("three_phase_fault.json")).unwrap();
        let opts = RunOptions {
            out: Some(out.clone()),
            result_format: ResultFormat::Binary,
            ..RunOptions::default()
        };
        // Only the header and the last chunk (all 250 rows) are written.
        let _inject = Inject::new().fail_after(Op::Write, "scan.okbin", 1);
        let output = scan_loaded("scan", &loaded, &sha256, &opts);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_same_summary(&out, &output.summary);
        assert_eq!(output.summary["result"]["rows"], 0);
        let parsed = binary::parse(&fs::read(out.join("scan.okbin")).unwrap()).unwrap();
        assert_eq!(parsed.complete_rows, 0);
    }

    /// With --force in the other format, an old result that cannot be
    /// removed (the file of the other format too): nothing runs, and the
    /// summary goes first.
    #[test]
    fn an_old_binary_result_that_cannot_be_removed_loses_its_summary_first() {
        let dir = scratch("stale-okbin");
        let out = dir.join("out");
        assert_eq!(
            run_as("rlc.json", &out, false, ResultFormat::Binary).code,
            0
        );
        let _inject = Inject::new().fail(Op::Remove, "result.okbin");
        let output = run_as("rlc.json", &out, true, ResultFormat::Csv);
        assert_eq!(output.code, EXIT_INVALID);
        assert_error(&output.summary, "E300", "the old result cannot be removed");
        assert_eq!(names(&out), ["events.csv", "result.okbin"]);
    }

    /// A panic in the middle of a binary run leaves no summary.
    #[test]
    fn a_panic_in_the_middle_of_a_binary_run_leaves_no_summary() {
        let dir = scratch("panic-okbin");
        let out = dir.join("out");
        old_result(&out);
        let _inject = Inject::new().panic_after(Op::Write, "result.okbin", 2);
        let caught =
            std::panic::catch_unwind(|| run_as("rlc.json", &out, true, ResultFormat::Binary));
        assert!(caught.is_err());
        assert_eq!(names(&out), ["result.okbin"]);
    }

    /// A run whose rows a thread of their own writes (`writer.rs`), and the
    /// same run without it, on one computer: on one processor both are the
    /// second.
    fn run_on_thread(model: &str, out: &Path, force: bool, format: ResultFormat) -> RunOutput {
        let (loaded, sha256) = load_file(&example(model)).unwrap();
        let opts = RunOptions {
            out: Some(out.to_path_buf()),
            force,
            result_format: format,
            output_thread: true,
            ..RunOptions::default()
        };
        run_loaded(model, &loaded, &sha256, &opts)
    }

    /// The rows that wait between the solver and the thread at most: eight
    /// blocks of 256, and the 256 that the solver collects.
    const AHEAD: u64 = 9 * 256;

    /// `summary` without what the times and the thread change.
    fn without_times(summary: &Value) -> Value {
        let mut s = summary.clone();
        let object = s.as_object_mut().unwrap();
        object.remove("timing");
        object.remove("elapsed_s");
        object["model"]["path"] = Value::Null;
        object["result"]["csv_path"] = Value::Null;
        object["result"]["binary_path"] = Value::Null;
        object.remove("events_csv_path");
        if let Some(init) = object.get_mut("initialization") {
            init.as_object_mut().unwrap().remove("phasors_csv_path");
        }
        s
    }

    fn assert_same_files(a: &Path, b: &Path) {
        assert_eq!(names(a), names(b));
        for name in names(a).iter().filter(|n| *n != "summary.json") {
            let same = fs::read(a.join(name)).unwrap() == fs::read(b.join(name)).unwrap();
            assert!(same, "{name}");
        }
    }

    #[test]
    fn the_files_and_the_summary_do_not_depend_on_the_output_thread() {
        for (model, interval) in [
            ("rlc.json", 1),
            ("rlc.json", 7),
            ("three_phase_fault.json", 1),
            ("line_areas.json", 3),
            ("rectifier.json", 1),
        ] {
            for format in [ResultFormat::Csv, ResultFormat::Binary] {
                let dir = scratch(&format!("thread-{model}-{interval}-{}", format.as_str()));
                let mut m: Value =
                    serde_json::from_str(&fs::read_to_string(example(model)).unwrap()).unwrap();
                if m["version"] == "0.1" {
                    // The first version with output_interval_steps.
                    m["version"] = "0.2".into();
                }
                m["simulation"]["output_interval_steps"] = interval.into();
                let (loaded, sha256) = crate::load_text(&m.to_string()).unwrap();
                let run = |name: &str, output_thread| {
                    let opts = RunOptions {
                        out: Some(dir.join(name)),
                        keep_rows: true,
                        result_format: format,
                        threads: Some(1),
                        output_thread,
                        ..RunOptions::default()
                    };
                    run_loaded(model, &loaded, &sha256, &opts)
                };
                let (without, with) = (run("without", false), run("with", true));
                assert_eq!((without.code, with.code), (0, 0), "{}", with.summary);
                assert_same_files(&dir.join("without"), &dir.join("with"));
                assert_eq!(
                    without_times(&without.summary),
                    without_times(&with.summary)
                );
                let (a, b) = (without.rows.unwrap(), with.rows.unwrap());
                assert!(a.axis == b.axis && a.names == b.names && a.values == b.values);
                assert!(without.summary["timing"].get("output_thread").is_none());
                let report = with.summary["timing"].get("output_thread");
                assert_eq!(report.is_some(), openkeito_core::available_threads() > 1);
            }
        }
    }

    /// A model without outputs, a run shorter than a block, a run in memory,
    /// and a controller, which stays on the thread of the caller.
    #[test]
    fn the_output_thread_takes_small_runs_and_leaves_the_controller_alone() {
        let (loaded, sha256) = {
            let mut m: Value =
                serde_json::from_str(&fs::read_to_string(example("rlc.json")).unwrap()).unwrap();
            m["simulation"]["end_time_s"] =
                (m["simulation"]["time_step_s"].as_f64().unwrap() * 700.0).into();
            crate::load_text(&m.to_string()).unwrap()
        };
        let here = std::thread::current().id();
        let run = |output_thread, stop: Option<u64>| {
            let opts = RunOptions {
                keep_rows: true,
                output_thread,
                ..RunOptions::default()
            };
            let mut calls = 0;
            let output = crate::run_loaded_with_controller(
                "rlc",
                &loaded,
                &sha256,
                &opts,
                1,
                |_, _, _, _, _, _| {
                    assert_eq!(std::thread::current().id(), here);
                    calls += 1;
                    match stop {
                        Some(n) if calls > n => Err("the controller stops".to_string()),
                        _ => Ok(()),
                    }
                },
            );
            (output, calls)
        };
        // The run to its end, and one that fails in the middle of a block:
        // the rows before the failure are all taken.
        for stop in [None, Some(3), Some(600)] {
            let ((a, m), (b, n)) = (run(false, stop), run(true, stop));
            assert_eq!(m, n);
            assert_eq!(a.code, b.code);
            assert_eq!(a.code, if stop.is_some() { EXIT_FAILED } else { 0 });
            assert_eq!(without_times(&a.summary), without_times(&b.summary));
            let (a, b) = (a.rows.unwrap(), b.rows.unwrap());
            assert!(a.axis == b.axis && a.values == b.values);
            assert!(!a.axis.is_empty());
        }
    }

    /// The full disk of the tests above, met by the thread: the same rows in
    /// the file and in the summary. The solver may be ahead by the rows that
    /// wait.
    #[test]
    fn a_full_disk_met_by_the_output_thread_is_e210_with_the_rows_in_the_file() {
        // Csv: the header and 99 rows. Binary: the header and two chunks of
        // 2731 rows, or three and not the last 1808 rows after the run.
        for (format, file, skip, rows) in [
            (ResultFormat::Csv, "result.csv", 100, 99),
            (ResultFormat::Binary, "result.okbin", 3, 2 * 2731),
            (ResultFormat::Binary, "result.okbin", 4, 3 * 2731),
        ] {
            let dir = scratch(&format!("thread-full-{skip}"));
            let out = dir.join("out");
            old_result(&out);
            let _inject = Inject::new().fail_after(Op::Write, file, skip);
            let output = run_on_thread("rlc.json", &out, true, format);
            assert_eq!(output.code, EXIT_FAILED);
            assert_error(&output.summary, "E210", "writing the result failed");
            assert_same_summary(&out, &output.summary);
            let result = &output.summary["result"];
            assert_eq!(result["rows"], rows);
            let solved = output.summary["solver"]["steps"].as_u64().unwrap();
            assert!(solved <= rows + 2731 + AHEAD, "{solved} steps");
            if format == ResultFormat::Csv {
                assert!(solved <= rows + 1 + AHEAD, "{solved} steps");
                let csv = fs::read_to_string(out.join(file)).unwrap();
                assert_eq!(csv.lines().count(), 100);
                let last = csv.lines().last().unwrap().split(',').next().unwrap();
                assert_eq!(result["last_time_s"], last.parse::<f64>().unwrap());
            } else {
                let parsed = binary::parse(&fs::read(out.join(file)).unwrap()).unwrap();
                assert_eq!(
                    (parsed.complete_rows as u64, parsed.trailing_bytes),
                    (rows, 0)
                );
            }
            assert_eq!(names(&out), ["events.csv", file, "summary.json"]);
        }
    }

    /// The system refuses the thread: the run writes its rows itself.
    #[test]
    fn a_refused_output_thread_changes_nothing() {
        let dir = scratch("thread-refused");
        let _inject = Inject::new().fail(Op::Spawn, "rows");
        let format = ResultFormat::Csv;
        let with = run_on_thread("rlc.json", &dir.join("with"), false, format);
        let without = run_as("rlc.json", &dir.join("without"), false, format);
        assert_eq!((with.code, without.code), (0, 0));
        assert!(with.summary["timing"].get("output_thread").is_none());
        assert_same_files(&dir.join("with"), &dir.join("without"));
    }

    /// A panic of the thread (a bug) ends the run as one of the run itself:
    /// not caught, and no summary.
    #[test]
    fn a_panic_of_the_output_thread_leaves_no_summary() {
        for (format, file) in [
            (ResultFormat::Csv, "result.csv"),
            (ResultFormat::Binary, "result.okbin"),
        ] {
            let dir = scratch(&format!("thread-panic-{file}"));
            let out = dir.join("out");
            old_result(&out);
            let _inject = Inject::new().panic_after(Op::Write, file, 2);
            let caught = std::panic::catch_unwind(|| run_on_thread("rlc.json", &out, true, format));
            assert!(caught.is_err());
            assert_eq!(names(&out), [file]);
        }
    }

    /// events.csv or phasors.csv cannot be written after the run: it
    /// failed (code 1, E300), and the directory has no summary.json, so
    /// that what is there does not pass for a result.
    #[test]
    fn files_that_cannot_be_written_after_the_run_leave_no_summary() {
        for (model, file) in [
            ("rlc.json", "events.csv"),
            ("three_phase_fault.json", "phasors.csv"),
        ] {
            let dir = scratch(&format!("after-run-{file}"));
            let out = dir.join("out");
            old_result(&out);
            let _inject = Inject::new().fail(Op::Create, file);
            let output = run(model, &out, true);
            assert_eq!(output.code, EXIT_FAILED, "{file}");
            assert_error(
                &output.summary,
                "E300",
                &format!("{file} cannot be written"),
            );
            assert_eq!(names(&out), ["result.csv"], "{file}");
        }
    }

    /// summary.json cannot be made, written or put in its place: the run
    /// failed (code 1, E300), the summary of the earlier run is gone, and
    /// no temporary file stays.
    #[test]
    fn a_summary_that_cannot_be_put_in_place_leaves_none() {
        for op in [Op::Create, Op::Write, Op::Rename] {
            let dir = scratch(&format!("summary-{op:?}"));
            let out = dir.join("out");
            old_result(&out);
            let _inject = Inject::new().fail(op, "summary.json");
            let output = run("rlc.json", &out, true);
            assert_eq!(output.code, EXIT_FAILED, "{op:?}");
            assert_error(&output.summary, "E300", "summary.json cannot be written");
            assert_eq!(names(&out), ["events.csv", "result.csv"], "{op:?}");
        }
    }

    /// With --force, an old result that cannot be removed: nothing runs
    /// (code 2, E300), summary.json goes first, the rest stays as it was.
    #[test]
    fn an_old_result_that_cannot_be_removed_loses_its_summary_first() {
        let dir = scratch("stale");
        let out = dir.join("out");
        let old = old_result(&out);
        let _inject = Inject::new().fail(Op::Remove, "result.csv");
        let output = run("rlc.json", &out, true);
        assert_eq!(output.code, EXIT_INVALID);
        assert_error(&output.summary, "E300", "the old result cannot be removed");
        assert_eq!(names(&out), ["events.csv", "result.csv"]);
        for (name, bytes) in &old {
            if name != "summary.json" {
                assert_eq!(&fs::read(out.join(name)).unwrap(), bytes, "{name}");
            }
        }
    }

    /// A panic in the middle of a run (a bug) is not caught, and leaves no
    /// summary: the one of the earlier run went before the run started.
    #[test]
    fn a_panic_in_the_middle_of_a_run_leaves_no_summary() {
        let dir = scratch("panic");
        let out = dir.join("out");
        old_result(&out);
        let _inject = Inject::new().panic_after(Op::Write, "result.csv", 50);
        let caught = std::panic::catch_unwind(|| run("rlc.json", &out, true));
        assert!(caught.is_err());
        assert_eq!(names(&out), ["result.csv"]);
    }

    /// 2,500 switches that close and open again within the first 2.1 ms of
    /// 20 ms: 5,000 events, more than wait in the solver (4,096), so that
    /// events.csv is begun during the run.
    fn many_events() -> (openkeito_model::Loaded, String) {
        switches((0..2500).map(|k| {
            serde_json::json!({"type": "switch", "name": format!("S{k}"),
                "nodes": ["b", "gnd"], "on_resistance_ohm": 1e4,
                "close_time_s": 1e-3 + 1e-5 * f64::from(k % 7),
                "open_time_s": 2e-3 + 1e-5 * f64::from(k % 5), "open_at_current_zero": false})
        }))
    }

    /// `switches` from b to the ground, beside a load at a source.
    fn switches(
        switches: impl Iterator<Item = serde_json::Value>,
    ) -> (openkeito_model::Loaded, String) {
        let mut components = vec![
            serde_json::json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}}),
            serde_json::json!({"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 10.0}),
            serde_json::json!({"type": "resistor", "name": "RL", "nodes": ["b", "gnd"], "resistance_ohm": 1000.0}),
        ];
        components.extend(switches);
        let model = serde_json::json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 0.02, "initialization": "steady_state"},
            "components": components, "outputs": [{"type": "node_voltage", "node": "b"}]});
        crate::load_text(&model.to_string()).unwrap()
    }

    fn run_many(out: &Path) -> RunOutput {
        let (loaded, sha256) = many_events();
        let opts = RunOptions {
            out: Some(out.to_path_buf()),
            ..RunOptions::default()
        };
        run_loaded("many", &loaded, &sha256, &opts)
    }

    fn lines(path: PathBuf) -> usize {
        fs::read_to_string(path).unwrap().lines().count()
    }

    /// events.csv written during the run is the one that a run in memory
    /// writes at its end, and the summary counts the same events.
    #[test]
    fn events_written_during_the_run_are_those_written_at_its_end() {
        let dir = scratch("many-events");
        let out = dir.join("out");
        let output = run_many(&out);
        assert_eq!(output.code, 0, "{}", output.summary["errors"]);
        let (loaded, sha256) = many_events();
        let texts = crate::run_texts("many", &loaded, &sha256, None);
        for name in ["events.csv", "phasors.csv", "result.csv"] {
            let (_, text) = texts.texts.iter().find(|(n, _)| *n == name).unwrap();
            assert!(
                fs::read_to_string(out.join(name)).unwrap() == *text,
                "{name}"
            );
        }
        assert_eq!(lines(out.join("events.csv")), 5001);
        assert_eq!(output.summary["event_count"], 5000);
        assert_eq!(output.summary["events_truncated"], true);
        for key in ["events", "event_count", "events_truncated", "event_counts"] {
            assert_eq!(output.summary[key], texts.summary[key], "{key}");
        }
    }

    /// All events but one go to events.csv during the run: the summary still
    /// says that it lists only the first 100 of them.
    #[test]
    fn events_are_truncated_also_when_few_are_left_at_the_end() {
        let dir = scratch("few-events-left");
        let out = dir.join("out");
        let (loaded, sha256) = switches((0..4096).map(|k| {
            serde_json::json!({"type": "switch", "name": format!("S{k}"),
                "nodes": ["b", "gnd"], "on_resistance_ohm": 1e4,
                "close_time_s": if k < 4095 { 1e-3 } else { 2e-3 }})
        }));
        let opts = RunOptions {
            out: Some(out.clone()),
            ..RunOptions::default()
        };
        let output = run_loaded("few", &loaded, &sha256, &opts);
        assert_eq!(output.code, 0, "{}", output.summary["errors"]);
        assert_eq!(output.summary["event_count"], 4096);
        assert_eq!(output.summary["events_truncated"], true);
        assert_eq!(output.summary["events"].as_array().unwrap().len(), 100);
        assert_eq!(lines(out.join("events.csv")), 4097);
    }

    /// events.csv cannot be made, or the disk becomes full, during the run:
    /// the run stops there (it has 2,001 rows), with E300 and without a
    /// summary, as when the file fails after the run.
    #[test]
    fn a_failure_of_events_csv_during_the_run_stops_it() {
        for op in [Op::Create, Op::Write] {
            let dir = scratch(&format!("many-events-{op:?}"));
            let out = dir.join("out");
            let skip = if op == Op::Write { 1000 } else { 0 };
            let _inject = Inject::new().fail_after(op, "events.csv", skip);
            let output = run_many(&out);
            assert_eq!(output.code, EXIT_FAILED, "{op:?}");
            assert_error(&output.summary, "E300", "events.csv cannot be written");
            assert!(lines(out.join("result.csv")) < 300, "{op:?}");
            let left: &[&str] = match op {
                Op::Write => &["events.csv", "result.csv"],
                _ => &["result.csv"],
            };
            assert_eq!(names(&out), left, "{op:?}");
        }
    }

    /// phasors.csv cannot be made after a run that has begun events.csv: the
    /// events sent during the run stay in it, the last ones are missing, and
    /// there is no summary.
    #[test]
    fn a_failure_after_the_run_leaves_the_events_written_during_it() {
        let dir = scratch("many-events-phasors");
        let out = dir.join("out");
        let _inject = Inject::new().fail(Op::Create, "phasors.csv");
        let output = run_many(&out);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E300", "phasors.csv cannot be written");
        assert_eq!(names(&out), ["events.csv", "result.csv"]);
        assert_eq!(lines(out.join("result.csv")), 2002);
        let events = lines(out.join("events.csv"));
        assert!(events > 1000 && events < 5001, "{events}");
    }

    /// A panic (a bug) while events.csv is written, or after it is begun:
    /// no summary.
    #[test]
    fn a_panic_after_events_csv_is_begun_leaves_no_summary() {
        for (file, skip) in [("events.csv", 1000), ("result.csv", 1000)] {
            let dir = scratch(&format!("many-events-panic-{file}"));
            let out = dir.join("out");
            let _inject = Inject::new().panic_after(Op::Write, file, skip);
            let caught = std::panic::catch_unwind(|| run_many(&out));
            assert!(caught.is_err(), "{file}");
            assert_eq!(names(&out), ["events.csv", "result.csv"], "{file}");
        }
    }

    /// `count` switches that act in every step of 10 us, `steps` steps long:
    /// more events than wait anywhere between the solver and the thread that
    /// writes (8 batches of 4,096) with 40 and 2,000.
    fn busy(count: usize, steps: usize) -> (openkeito_model::Loaded, String) {
        let mut components = vec![
            serde_json::json!({"type": "voltage_source", "name": "E", "nodes": ["a", "gnd"],
                "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}}),
            serde_json::json!({"type": "resistor", "name": "R", "nodes": ["a", "b"], "resistance_ohm": 10.0}),
        ];
        components.extend((0..count).map(|k| {
            serde_json::json!({"type": "controlled_switch", "name": format!("S{k}"),
                "nodes": ["b", "gnd"], "gate": "g", "on_resistance_ohm": 100.0})
        }));
        let model = serde_json::json!({"format": "openkeito-model", "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-5 * steps as f64, "switching": "grid"},
            "components": components,
            "controls": [
                {"type": "triangle_wave", "name": "tri", "frequency_hz": 5e4},
                {"type": "constant", "name": "level", "value": 0.137},
                {"type": "comparator", "name": "g", "inputs": ["tri", "level"]}],
            "outputs": [{"type": "node_voltage", "node": "b"}]});
        crate::load_text(&model.to_string()).unwrap()
    }

    fn run_busy(
        (loaded, sha256): &(openkeito_model::Loaded, String),
        out: &Path,
        output_thread: bool,
        result_format: ResultFormat,
    ) -> RunOutput {
        let opts = RunOptions {
            out: Some(out.to_path_buf()),
            output_thread,
            result_format,
            ..RunOptions::default()
        };
        run_loaded("busy", loaded, sha256, &opts)
    }

    /// The events on the thread that writes the rows, on that of the solver
    /// and in memory: the same files and the same summary.
    #[test]
    fn many_events_do_not_depend_on_the_thread_that_writes_them() {
        let model = busy(40, 2000);
        let texts = crate::run_texts("busy", &model.0, &model.1, None);
        let (_, events) = texts
            .texts
            .iter()
            .find(|(n, _)| *n == "events.csv")
            .unwrap();
        assert!(
            events.lines().count() > 9 * 4096,
            "{}",
            texts.summary["event_count"]
        );
        for format in [ResultFormat::Csv, ResultFormat::Binary] {
            let dir = scratch(&format!("busy-{}", format.as_str()));
            let without = run_busy(&model, &dir.join("without"), false, format);
            let with = run_busy(&model, &dir.join("with"), true, format);
            assert_eq!(
                (without.code, with.code),
                (0, 0),
                "{}",
                with.summary["errors"]
            );
            assert_same_files(&dir.join("without"), &dir.join("with"));
            assert_eq!(
                without_times(&without.summary),
                without_times(&with.summary)
            );
            assert!(fs::read_to_string(dir.join("with/events.csv")).unwrap() == *events);
            for key in ["events", "event_count", "events_truncated", "event_counts"] {
                assert_eq!(with.summary[key], texts.summary[key], "{key}");
            }
        }
    }

    /// With the option it is the thread of the rows that makes events.csv and
    /// writes the events into it during the run, not the solver: the files do
    /// not show it, only the steps would be slow again. What is left at the
    /// end of the run, fewer than 4,096 events, the caller writes.
    #[test]
    fn events_csv_is_written_on_the_thread_that_writes_the_rows() {
        let model = busy(40, 2000);
        let dir = scratch("busy-by");
        let calls = |op: Op, name: &str, output_thread: bool| {
            let inject = Inject::new().watch(op, "events.csv");
            let output = run_busy(&model, &dir.join(name), output_thread, ResultFormat::Csv);
            assert_eq!(output.code, 0, "{}", output.summary["errors"]);
            let threads = output.summary["timing"].get("output_thread").is_some();
            assert_eq!(
                threads,
                output_thread && openkeito_core::available_threads() > 1
            );
            (threads, inject.calls())
        };
        let here = std::thread::current().name().map(String::from);
        let writer = Some("openkeito-rows".to_string());
        // Without the thread everything is written here.
        let (_, alone) = calls(Op::Write, "alone", false);
        assert_eq!(alone.keys().collect::<Vec<_>>(), [&here]);
        let (threads, written) = calls(Op::Write, "write", true);
        let (_, created) = calls(Op::Create, "create", true);
        if !threads {
            // One processor: no such thread.
            assert_eq!((&written, created.keys().next()), (&alone, Some(&here)));
            return;
        }
        assert_eq!(created, [(writer.clone(), 1)].into());
        assert_eq!(written.values().sum::<u64>(), alone[&here]);
        let events = lines(dir.join("write/events.csv")) as u64 - 1;
        assert!(events > 9 * 4096, "{events} events");
        // One call here closes the file; each event takes as many as another.
        let left = (written[&here] - 1) * events / alone[&here];
        assert!(left < 4096, "{left} events written here: {written:?}");
        assert!(written[&writer] > written[&here]);
    }

    /// The disk becomes full for the rows while events wait for the thread:
    /// events.csv has every event of the summary, in order and without a gap.
    #[test]
    fn events_have_no_gap_after_the_rows_of_the_thread_have_failed() {
        let model = busy(400, 2000);
        let dir = scratch("busy-full");
        let whole = run_busy(&model, &dir.join("whole"), false, ResultFormat::Csv);
        assert_eq!(whole.code, 0, "{}", whole.summary["errors"]);
        let all = fs::read_to_string(dir.join("whole/events.csv")).unwrap();
        for thread in [false, true] {
            let out = dir.join(format!("full-{thread}"));
            let _inject = Inject::new().fail_after(Op::Write, "result.csv", 300);
            let output = run_busy(&model, &out, thread, ResultFormat::Csv);
            assert_error(&output.summary, "E210", "writing the result failed");
            assert_eq!(names(&out), ["events.csv", "result.csv", "summary.json"]);
            let events = fs::read_to_string(out.join("events.csv")).unwrap();
            let count = output.summary["event_count"].as_u64().unwrap() as usize;
            assert_eq!(events.lines().count(), count + 1);
            assert!(count > 8192 && all.starts_with(&events), "{count} events");
            assert!(events.len() < all.len());
        }
    }

    /// events.csv cannot be made or written: the solver, which writes 4,096
    /// events at a time, stops after them; with the thread, at most the
    /// batches that wait later. Both leave no summary.
    #[test]
    fn a_failure_of_events_csv_stops_the_run_on_either_thread() {
        let model = busy(1, 60_000);
        for op in [Op::Create, Op::Write] {
            for thread in [false, true] {
                let dir = scratch(&format!("busy-{op:?}-{thread}"));
                let out = dir.join("out");
                let _inject = Inject::new().fail(op, "events.csv");
                let output = run_busy(&model, &out, thread, ResultFormat::Csv);
                assert_eq!(output.code, EXIT_FAILED);
                assert_error(&output.summary, "E300", "events.csv cannot be written");
                assert!(!names(&out).contains(&"summary.json".to_string()));
                let rows = lines(out.join("result.csv")) - 1;
                if !thread {
                    // One event a step.
                    assert!((4090..4100).contains(&rows), "{rows} rows");
                } else if openkeito_core::available_threads() > 1 {
                    assert!((4000..=9 * 4096 + 256).contains(&rows), "{rows} rows");
                }
            }
        }
    }

    /// A run that fails in the calculation (here the controller) has handed
    /// all its events over: the same files and summary with the thread.
    #[test]
    fn a_failed_run_leaves_the_same_events_with_the_thread() {
        let (loaded, sha256) = busy(40, 2000);
        let dir = scratch("busy-failed");
        let run = |name: &str, output_thread| {
            let opts = RunOptions {
                out: Some(dir.join(name)),
                output_thread,
                ..RunOptions::default()
            };
            crate::run_loaded_with_controller("busy", &loaded, &sha256, &opts, 1, {
                |_, _, t, _, _, _| match t > 0.0133 {
                    true => Err("the controller stops".to_string()),
                    false => Ok(()),
                }
            })
        };
        let (without, with) = (run("without", false), run("with", true));
        assert_eq!((without.code, with.code), (EXIT_FAILED, EXIT_FAILED));
        assert!(with.summary["event_count"].as_u64().unwrap() > 4 * 4096);
        assert_eq!(
            without_times(&without.summary),
            without_times(&with.summary)
        );
        assert_same_files(&dir.join("without"), &dir.join("with"));
    }

    /// Only the last row cannot be written, after the solver has ended: the
    /// run has failed all the same.
    #[test]
    fn a_failure_of_the_last_row_on_the_thread_is_not_lost() {
        let dir = scratch("thread-last-row");
        let whole = run("rlc.json", &dir.join("whole"), false);
        let rows = whole.summary["result"]["rows"].as_u64().unwrap();
        // The header and all rows but one pass, and so does the end of the
        // file after it.
        let _inject = Inject::new()
            .fail_after(Op::Write, "result.csv", rows)
            .once();
        let output = run_on_thread("rlc.json", &dir.join("out"), false, ResultFormat::Csv);
        assert_eq!(output.code, EXIT_FAILED);
        assert_error(&output.summary, "E210", "writing the result failed");
        assert_eq!(output.summary["result"]["rows"], rows - 1);
    }

    /// A panic (a bug) of the thread at events.csv: no summary.
    #[test]
    fn a_panic_of_the_thread_at_events_csv_leaves_no_summary() {
        let dir = scratch("busy-panic");
        let out = dir.join("out");
        // Once, so that only the thread meets it.
        let _inject = Inject::new()
            .panic_after(Op::Write, "events.csv", 5000)
            .once();
        let model = busy(40, 2000);
        let caught = std::panic::catch_unwind(|| run_busy(&model, &out, true, ResultFormat::Csv));
        assert!(caught.is_err());
        assert_eq!(names(&out), ["events.csv", "result.csv"]);
    }

    /// A topology.json that cannot be put in place: code 2, E300, and the
    /// old file stays as it was, with no temporary file beside it.
    #[test]
    fn a_topology_that_cannot_be_put_in_place_keeps_the_old_file() {
        for op in [Op::Create, Op::Write, Op::Rename] {
            let dir = scratch(&format!("topology-{op:?}"));
            let file = dir.join("topology.json");
            fs::write(&file, "an old file").unwrap();
            let _inject = Inject::new().fail(op, "topology.json");
            let (document, code) = topology_file(&example("rlc.json"), Some(&*dir), true);
            assert_eq!(code, EXIT_INVALID, "{op:?}");
            assert_eq!(document["format"], output::TOPOLOGY);
            assert_eq!(document["valid"], false);
            assert_eq!(document["errors"][0]["code"], "E300");
            assert_eq!(fs::read_to_string(&file).unwrap(), "an old file");
            assert_eq!(names(&dir), ["topology.json"], "{op:?}");
        }
    }

    /// `write_atomic` under each failure: an error, the old file as it was,
    /// no temporary file; once the failure is gone, the new file.
    #[test]
    fn a_file_written_as_a_whole_is_old_or_new() {
        let dir = scratch("atomic");
        let path = dir.join("batch-summary.json");
        fs::write(&path, "old").unwrap();
        for op in [Op::Create, Op::Write, Op::Rename] {
            let inject = Inject::new().fail(op, "batch-summary.json");
            let e = output::write_atomic(&path, b"new").unwrap_err();
            assert_eq!(e.to_string(), MESSAGE);
            assert_eq!(fs::read_to_string(&path).unwrap(), "old", "{op:?}");
            assert_eq!(names(&dir), ["batch-summary.json"], "{op:?}");
            drop(inject);
        }
        output::write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(&dir), ["batch-summary.json"]);
    }
}
