//! The documents the tool writes: their names and versions, and how a file
//! of one is put in place.
//!
//! Every structured document names itself with `format` and `format_version`
//! at its top level (docs/model.md, "Output formats"). The version is that of
//! the document, not of the software (`version`): adding a field keeps it, and
//! removing or renaming one, or changing its type or meaning, raises it.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::fault::{self, Op};

/// `format_version` of the documents below.
pub const FORMAT_VERSION: &str = "1";

/// `format` of the summary of `run` (printed, and `summary.json`).
pub const RUN_SUMMARY: &str = "openkeito-run-summary";
/// `format` of the summary of `scan` (printed, and `summary.json`).
pub const SCAN_SUMMARY: &str = "openkeito-scan-summary";
/// `format` of the summary of `batch` (printed, and `batch-summary.json`).
pub const BATCH_SUMMARY: &str = "openkeito-batch-summary";
/// `format` of the document of `topology` (printed, and `topology.json`).
pub const TOPOLOGY: &str = "openkeito-topology";
/// `format` of the document of `validate`.
pub const VALIDATE: &str = "openkeito-validate";
/// `format` of the JSON header of a binary result file (`result.okbin`,
/// `scan.okbin`; [`crate::binary`]). Its `format_version` is [`FORMAT_VERSION`].
pub const RESULT_BINARY: &str = "openkeito-result-binary";

/// Attempts to move the finished file onto its name while another program
/// holds the old one open (Windows only: an indexer or a virus scanner).
const REPLACE_ATTEMPTS: u32 = 10;

/// A file beside the one that is being written, removed when it is dropped
/// unless it has taken the final name.
struct Temporary {
    path: PathBuf,
    committed: bool,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Creates `.<name>.tmp.<pid>.<counter>` in the directory of `path`, a new
/// file in every case.
fn create_temporary(path: &Path) -> io::Result<(Temporary, fs::File)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    fault::check(Op::Create, path)?;
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "the path does not name a file")
    })?;
    loop {
        let mut temporary = OsString::from(".");
        temporary.push(name);
        temporary.push(format!(
            ".tmp.{}.{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let temporary = path.with_file_name(temporary);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => {
                let guard = Temporary {
                    path: temporary,
                    committed: false,
                };
                return Ok((guard, file));
            }
            // Left by a killed process that had the same id: take the next.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// `rename`, which replaces an existing file on every system. Windows refuses
/// it while another program has the old file open without letting it be
/// deleted, which usually ends in moments: try again for about half a second.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fault::check(Op::Rename, to)?;
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && attempt < REPLACE_ATTEMPTS && is_held_open(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(u64::from(attempt) * 10));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// Access denied, or a sharing (32) or lock (33) violation of Windows.
fn is_held_open(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33))
}

/// Writes a whole file so that `path` never holds a part of it: the bytes go
/// into a new file in the same directory, which takes the name `path` (in
/// place of a file that has it) only when all of them are written and synced.
/// When it fails, `path` is left as it was and the temporary file is removed.
/// A killed process can leave the temporary file, never a partial `path`.
///
/// `sync_all` (not only a flush) because the file is the record that a result
/// is complete: without it a system crash after the rename could leave the
/// name on an empty file. It is one small file per result, so the cost does
/// not matter. The directory is not synced: a system crash may then lose the
/// new name, which reads as "not finished".
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (mut temporary, mut file) = create_temporary(path)?;
    fault::check(Op::Write, path)?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()?;
    // Windows does not rename a file that is open.
    drop(file);
    replace(&temporary.path, path)?;
    temporary.committed = true;
    Ok(())
}

/// [`write_atomic`] of a JSON document, as the command prints it.
pub fn write_json_atomic(path: &Path, document: &serde_json::Value) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(document).expect("JSON document serializes");
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openkeito-atomic-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn writes_a_new_file_and_replaces_an_old_one() {
        let dir = scratch("replace");
        let path = dir.join("summary.json");
        write_json_atomic(&path, &serde_json::json!({"status": "completed"})).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"status\": \"completed\"\n}\n"
        );
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(&dir), ["summary.json"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The old file is not written into: another name for it keeps the old
    /// bytes, so the new ones came as another file that took the name.
    #[cfg(unix)]
    #[test]
    fn the_old_file_is_replaced_and_not_overwritten() {
        use std::os::unix::fs::MetadataExt;
        let dir = scratch("inode");
        let (path, link) = (dir.join("summary.json"), dir.join("old"));
        fs::write(&path, "old").unwrap();
        fs::hard_link(&path, &link).unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_to_string(&link).unwrap(), "old");
        let inode = |p: &Path| fs::metadata(p).unwrap().ino();
        assert_ne!(inode(&path), inode(&link));
        assert_eq!(names(&dir), ["old", "summary.json"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failure_leaves_no_temporary_file() {
        let dir = scratch("failure");
        // A directory cannot be replaced by a file.
        let path = dir.join("summary.json");
        fs::create_dir(&path).unwrap();
        assert!(write_atomic(&path, b"text").is_err());
        assert_eq!(names(&dir), ["summary.json"]);
        assert!(path.is_dir());
        assert!(write_atomic(&dir.join("no-such-dir").join("x.json"), b"").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_held_open_is_replaced_once_it_is_closed() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = scratch("held");
        let path = dir.join("summary.json");
        fs::write(&path, "old").unwrap();
        let hold = || {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&path)
                .unwrap()
        };

        let held = hold();
        assert!(write_atomic(&path, b"new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(names(&dir), ["summary.json"]);
        drop(held);

        let held = hold();
        let closer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
        });
        write_atomic(&path, b"new").unwrap();
        closer.join().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(&dir), ["summary.json"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
