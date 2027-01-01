//! The messages of the code are prose on one line: a string literal that
//! goes on in the next line of the source ends the line with `\`, which drops
//! the line break and the indent of the next line. A forgotten or misplaced
//! `\` puts the indent of the source into the message, as a run of spaces in
//! the middle of a sentence; that happened five times before this test,
//! which reads every string literal of the Rust source of the workspace and
//! finds
//!
//! - a run of two or more spaces after the first character of a line of the
//!   string, and
//! - a line break without `\` followed by an indent at least as deep as the
//!   line where the literal starts (the indent of the source; data written
//!   over several lines is indented less than the code around it, so a
//!   forgotten `\` before a line indented less than that is not found).
//!
//! Raw strings are not read: they cannot go on with `\`, and they hold the
//! data that is written as text. A literal whose runs of spaces are meant
//! (the columns of a table) has the comment `// spaced on purpose: <why>` at
//! the end of its first line or on a line of its own just above it; the mark
//! does not exempt its line breaks.

use std::path::{Path, PathBuf};

const MARK: &str = "// spaced on purpose:";

/// The lines (counted from 1) of the runs of spaces and of the indented line
/// breaks in the string literals of `src`.
fn findings(src: &str) -> Vec<usize> {
    let s: Vec<char> = src.chars().collect();
    let lines: Vec<&str> = src.lines().collect();
    let indent = |line: usize| {
        lines
            .get(line - 1)
            .map_or(0, |l| l.len() - l.trim_start().len())
    };
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    // The literals (first line, a run of spaces, an indented line break) and
    // the marks (line, on a line of its own).
    let (mut literals, mut marks) = (Vec::new(), Vec::new());
    let (mut i, mut line) = (0, 1);
    while i < s.len() {
        if s[i] == '\n' {
            line += 1;
            i += 1;
        } else if s[i..].starts_with(&['/', '/']) {
            if s[i..].iter().take(MARK.len()).copied().eq(MARK.chars()) {
                marks.push((line, lines[line - 1].trim_start().starts_with(MARK)));
            }
            while i < s.len() && s[i] != '\n' {
                i += 1;
            }
        } else if s[i..].starts_with(&['/', '*']) {
            let mut depth = 0;
            loop {
                match (s[i], s.get(i + 1)) {
                    ('/', Some('*')) => (depth, i) = (depth + 1, i + 2),
                    ('*', Some('/')) => (depth, i) = (depth - 1, i + 2),
                    (c, _) => (line, i) = (line + usize::from(c == '\n'), i + 1),
                }
                if depth == 0 {
                    break;
                }
            }
        } else if let Some((len, hashes)) = raw_start(&s[i..]) {
            // A raw string, r"..", r#".."#, br".." or cr"..": skipped. An
            // identifier is passed over whole below, so `s[i]` starts a token.
            i += len;
            while !(s[i] == '"'
                && s[i + 1..]
                    .iter()
                    .take(hashes)
                    .filter(|&&c| c == '#')
                    .count()
                    == hashes)
            {
                line += usize::from(s[i] == '\n');
                i += 1;
            }
            i += 1 + hashes;
        } else if s[i] == '\'' {
            // A character ('x', '\n', '"') or a lifetime ('a).
            if s.get(i + 1) == Some(&'\\') {
                // The backslash and the escaped character, then up to the end.
                i += 3;
                while s[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if s.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
        } else if s[i] == '"' {
            let (start, mut run, mut indented) = (line, false, false);
            let (mut text, mut spaces) = (false, 0);
            i += 1;
            while s[i] != '"' {
                match s[i] {
                    '\\' if matches!(s[i + 1], '\n' | '\r') => {
                        i += 1;
                        while matches!(s[i], ' ' | '\t' | '\n' | '\r') {
                            line += usize::from(s[i] == '\n');
                            i += 1;
                        }
                        continue;
                    }
                    '\\' if s[i + 1] == 'n' => (text, spaces) = (false, 0),
                    '\n' => {
                        line += 1;
                        let w = s[i + 1..]
                            .iter()
                            .take_while(|&&c| c == ' ' || c == '\t')
                            .count();
                        indented |= w > 0 && w >= indent(start);
                        (text, spaces) = (false, 0);
                    }
                    ' ' => spaces += usize::from(text),
                    _ => {
                        run |= spaces >= 2;
                        (text, spaces) = (true, 0);
                    }
                }
                i += if s[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            literals.push((start, run, indented));
        } else if ident(s[i]) {
            while i < s.len() && ident(s[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    // A mark at the end of the first line of a literal or on a line of its
    // own just above it.
    let marked = |start: usize| {
        marks
            .iter()
            .any(|&(l, own)| l == start || (own && l + 1 == start))
    };
    literals
        .into_iter()
        .filter(|&(start, run, indented)| indented || (run && !marked(start)))
        .map(|(start, ..)| start)
        .collect()
}

/// The length of the opening of a raw string at the start of `s` and the
/// number of its `#`.
fn raw_start(s: &[char]) -> Option<(usize, usize)> {
    let r = usize::from(matches!(s[0], 'b' | 'c'));
    (s.get(r) == Some(&'r')).then_some(())?;
    let hashes = s[r + 1..].iter().take_while(|&&c| c == '#').count();
    (s.get(r + 1 + hashes) == Some(&'"')).then_some((r + 2 + hashes, hashes))
}

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                rust_files(&path, files);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

#[test]
fn no_string_of_the_source_has_the_indent_of_the_source_in_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("fuzz/fuzz_targets"), &mut files);
    assert!(files.len() > 200, "{} files", files.len());
    let mut found = Vec::new();
    for path in &files {
        let src = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        for line in findings(&src) {
            found.push(format!(
                "{}:{line}",
                path.strip_prefix(&root).unwrap().display()
            ));
        }
    }
    assert!(
        found.is_empty(),
        "spaces of the source in a string (end the line with `\\` right after \
         the last word, or mark spaces that are meant with `{MARK} <why>`):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_forms_of_the_earlier_mistakes_are_found() {
    // The messages of migrate.rs before this test and an earlier one of
    // validate.rs, a bare line break, and a space before the `\`.
    let src = r#"
fn f() {
    let reason = format!(
        "would also name the control block                      \"{word}\" from version {} on",
    );
    let hint = "connect one phase                  of a delta side to ground";
    let bare = "a line break without
        the backslash";
    let late = "a space before the backslash  \
                and the next line";
}
"#;
    assert_eq!(findings(src), [4, 6, 7, 9]);
}

#[test]
fn spaces_that_are_meant_are_not_found() {
    let src = r##"
fn f<'a>(x: &'a str) -> char {
    let continued = "a sentence that goes on \
                     in the next line,\n  and an indented line";
    let quote = '"';
    let escaped = ['\'','"', '\u{22}'];
    // a comment with "two  spaces" in it
    /* a block /* nested */ with "two  spaces" */
    let raw = r#"{"a":  1,
        "b": 2}"#;
    let bytes = br"two  spaces";
    let data = "{\"a\": 1,
  \"b\": 2}";
    // spaced on purpose: the columns of a table
    let table = "h        error";
    let header = "name     value"; // spaced on purpose: columns

    let unmarked = "a  b";
}
"##;
    // The run of spaces in `unmarked` is the only one found.
    assert_eq!(findings(src), [18]);
}

#[test]
fn a_mark_reaches_only_the_runs_of_spaces_of_its_literal() {
    let src = r#"
fn f() {
    // spaced on purpose: the descriptions are in a column.
    let usage = "Options:\n\
      --model <path>    the model\n
      --out <dir>       the output";
    let header = "name     value"; // spaced on purpose: columns
    let next = "a  b";
}
"#;
    // The line break without `\` after `the model\n` in the marked literal,
    // and the run of spaces in the literal after the line of the mark.
    assert_eq!(findings(src), [4, 8]);
}
