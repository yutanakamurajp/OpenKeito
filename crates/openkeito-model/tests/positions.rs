//! Where E001 points: the line and the UTF-8 byte column, both from 1, in the
//! text after a byte order mark (docs/model.md). The page reads the same cases
//! (web/tests/modules.test.mjs), so that both count alike.

use openkeito_model::{load_batch_str, load_schedule_str, load_str, Diagnostic};
use serde_json::Value;

fn errors(kind: &str, text: &str) -> Vec<Diagnostic> {
    match kind {
        "model" => load_str(text).map(|_| ()),
        "batch" => load_batch_str(text).map(|_| ()),
        "schedule" => load_schedule_str(text).map(|_| ()),
        other => panic!("unknown kind {other}"),
    }
    .expect_err("the document must be rejected")
}

#[test]
fn e001_counts_utf8_bytes_after_the_byte_order_mark() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("data/positions.json")).unwrap();
    assert_eq!(cases.len(), 10);
    for case in &cases {
        let field = |k: &str| case[k].as_str().unwrap();
        let (name, text, at) = (field("name"), field("text"), field("at"));
        let line = case["line"].as_u64().unwrap() as usize;
        let column = case["column"].as_u64().unwrap() as usize;
        // The case itself: `at` starts at that byte of that line.
        let body = openkeito_model::strip_bom(text);
        let rest = body.split('\n').nth(line - 1).unwrap();
        assert!(
            rest.as_bytes()[column - 1..].starts_with(at.as_bytes()),
            "{name}"
        );
        let found = errors(field("kind"), text);
        let path = format!("line {line} column {column}");
        assert!(
            found.iter().any(|d| d.code == "E001" && d.path == path),
            "{name}: expected {path}, found {found:#?}"
        );
    }
}

#[test]
fn e001_never_points_at_column_0() {
    for kind in ["model", "batch", "schedule"] {
        for (text, path) in [("", "line 1 column 1"), ("{\n", "line 2 column 1")] {
            assert_eq!(errors(kind, text)[0].path, path, "{kind} {text:?}");
        }
    }
}
