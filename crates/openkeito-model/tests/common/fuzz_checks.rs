// What each fuzz target (fuzz/fuzz_targets/) asks of one input. The targets
// and the regression tests (tests/fuzz_regressions.rs) include this file, so
// that an input found by fuzzing is checked by `cargo test` in the same way.
//
// Every check takes the input as bytes and reads it as UTF-8, with U+FFFD in
// place of what is not.

use openkeito_model::{
    document_format, load_batch_str, load_schedule_str, load_str, parse_str, strip_bom, topology,
    Diagnostic, Expression,
};
use serde_json::Value;

/// Every E001 points into the text: "line L column C", both from 1, counted
/// after a byte order mark, the column in UTF-8 bytes and at most one past the
/// end of its line.
fn check_positions(text: &str, diagnostics: &[Diagnostic]) {
    let lines: Vec<&str> = strip_bom(text).split('\n').collect();
    for d in diagnostics.iter().filter(|d| d.code == "E001") {
        let place = d
            .path
            .strip_prefix("line ")
            .and_then(|r| r.split_once(" column "))
            .and_then(|(l, c)| Some((l.parse::<usize>().ok()?, c.parse::<usize>().ok()?)));
        let Some((line, column)) = place else {
            panic!("E001 without a position: {d:?}");
        };
        assert!(
            (1..=lines.len()).contains(&line),
            "line {line} of {}: {}",
            lines.len(),
            d.message
        );
        let length = lines[line - 1].len();
        assert!(
            (1..=length + 1).contains(&column),
            "column {column} of line {line} with {length} bytes: {}",
            d.message
        );
    }
}

pub fn load_model(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let loaded = load_str(&text);
    match &loaded {
        Ok(l) => check_positions(&text, &l.warnings),
        Err(errors) => {
            assert!(!errors.is_empty(), "rejected without an error");
            check_positions(&text, errors);
        }
    }
    match parse_str(&text) {
        Ok((model, diagnostics)) => {
            check_positions(&text, &diagnostics);
            let connections = topology(&model, &diagnostics);
            serde_json::to_string(&connections).expect("the topology serializes");
        }
        Err(errors) => {
            check_positions(&text, &errors);
            assert_eq!(loaded.err(), Some(errors), "load_str and parse_str differ");
        }
    }
}

pub fn load_batch_schedule(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = document_format(&text);
    if let Err(errors) = load_batch_str(&text) {
        assert!(!errors.is_empty(), "rejected without an error");
        check_positions(&text, &errors);
    }
    if let Err(errors) = load_schedule_str(&text) {
        assert!(!errors.is_empty(), "rejected without an error");
        check_positions(&text, &errors);
    }
}

/// The input is one expression of the signals x, y and v.d (the variable vd).
pub fn expression(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let block: Expression = serde_json::from_value(serde_json::json!({
        "name": "f",
        "inputs": ["x", "y"],
        "variables": {"vd": "v.d"},
        "expression": text.as_ref(),
    }))
    .expect("the block reads");
    for version in ["0.8", openkeito_model::VERSION] {
        if let Ok(compiled) = block.compile_for(version) {
            let args = vec![0.5; compiled.resolved_signals().len()];
            let _ = compiled.eval(&args);
        }
    }
}

/// Equal, with numbers equal to 1 part in 10^12: serde_json reads a number to
/// within the last digit of a double, not always to the nearest one.
fn assert_close(a: &Value, b: &Value, at: &str) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x != y => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!(
                (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
                "{at}: {x:e} became {y:e}"
            );
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}: length");
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                assert_close(x, y, &format!("{at}[{i}]"));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            assert!(x.keys().eq(y.keys()), "{at}: fields {x:?} became {y:?}");
            for (k, x) in x {
                assert_close(x, &y[k], &format!("{at}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

/// A model that loads is written and loads again as the same model with the
/// same warnings.
pub fn roundtrip(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let Ok(first) = load_str(&text) else {
        return;
    };
    let written = serde_json::to_string(&first.model).expect("a model serializes");
    let second = match load_str(&written) {
        Ok(second) => second,
        Err(errors) => panic!("the written model does not load: {errors:?}\n{written}"),
    };
    assert_close(
        &serde_json::to_value(&first.model).expect("a model serializes"),
        &serde_json::to_value(&second.model).expect("a model serializes"),
        "model",
    );
    let codes = |d: &[Diagnostic]| d.iter().map(|d| d.code).collect::<Vec<_>>();
    assert_eq!(codes(&first.warnings), codes(&second.warnings));
}
