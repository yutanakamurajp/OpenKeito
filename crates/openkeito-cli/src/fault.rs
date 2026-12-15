//! Failures injected into the file and thread operations of the command, for
//! the tests of its error paths: a full disk, a file that cannot be created,
//! renamed or removed, a thread that the system refuses, a panic in the
//! middle of a run.
//!
//! Every such operation calls [`check`] with what it does and the path it
//! does it to. Outside the tests of this crate `check` is `Ok(())` and
//! compiles to nothing. In them, an [`Inject`] makes the operations that it
//! names fail (or panic) on the thread that made it, so that tests running
//! side by side do not see each other's failures; the threads of a batch
//! with more than one job do not see them either.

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
    /// Starting the threads of a batch (the path is "jobs"). The pool is
    /// asked only in the tests: outside them its own errors are the ones.
    #[cfg(test)]
    Spawn,
}

/// `Ok(())`: nothing is injected outside the tests.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn check(_op: Op, _path: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
pub(crate) use injected::{check, Inject};

#[cfg(test)]
mod injected {
    use super::Op;
    use std::cell::RefCell;
    use std::io;
    use std::path::Path;

    /// The message of an injected error.
    pub(crate) const MESSAGE: &str = "injected failure";

    struct Rule {
        op: Op,
        /// The file name that the rule is for; `None`: every file.
        name: Option<&'static str>,
        /// Calls that pass before the first failure; from then on, every
        /// call fails.
        skip: u64,
        kind: io::ErrorKind,
        panic: bool,
    }

    thread_local! {
        static RULES: RefCell<Vec<Rule>> = const { RefCell::new(Vec::new()) };
    }

    /// The failure of `op` on `path` when a rule of this thread asks for it.
    ///
    /// # Panics
    ///
    /// When the rule asks for a panic in the place of the error.
    pub(crate) fn check(op: Op, path: &Path) -> io::Result<()> {
        let name = path.file_name().and_then(|n| n.to_str());
        let hit = RULES.with(|rules| {
            let mut rules = rules.borrow_mut();
            let rule = rules
                .iter_mut()
                .find(|r| r.op == op && (r.name.is_none() || r.name == name))?;
            if rule.skip > 0 {
                rule.skip -= 1;
                return None;
            }
            Some((rule.kind, rule.panic))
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
            RULES.with(|r| r.borrow_mut().clear());
            Inject
        }

        fn add(self, op: Op, name: Option<&'static str>, skip: u64, panic: bool) -> Inject {
            RULES.with(|r| {
                r.borrow_mut().push(Rule {
                    op,
                    name,
                    skip,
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

        /// The last rule fails with an error of `kind`.
        pub(crate) fn kind(self, kind: io::ErrorKind) -> Inject {
            RULES.with(|r| r.borrow_mut().last_mut().expect("a rule").kind = kind);
            self
        }
    }

    impl Drop for Inject {
        fn drop(&mut self) {
            RULES.with(|r| r.borrow_mut().clear());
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
