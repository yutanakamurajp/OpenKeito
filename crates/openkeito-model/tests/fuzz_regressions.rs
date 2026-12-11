//! Every file of tests/data/fuzz/<target>/ is run through the check of that
//! fuzz target (tests/common/fuzz_checks.rs). An input found by fuzzing is
//! added there with its fix (fuzz/README.md).

#[path = "common/fuzz_checks.rs"]
mod fuzz_checks;

use std::path::Path;

use openkeito_model::load_str;

fn run(target: &str, check: fn(&[u8])) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/fuzz")
        .join(target);
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("the folder of the target")
        .map(|e| e.expect("an entry").path())
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no inputs in {}", dir.display());
    for file in files {
        // Printed only when the test fails: which input it was.
        println!("{}", file.display());
        check(&std::fs::read(&file).expect("the input reads"));
    }
}

#[test]
fn model_loader() {
    run("fuzz_load_model", fuzz_checks::load_model);
}

#[test]
fn batch_and_schedule_loaders() {
    run("fuzz_load_batch_schedule", fuzz_checks::load_batch_schedule);
}

#[test]
fn expression_parser() {
    run("fuzz_expression", fuzz_checks::expression);
}

#[test]
fn written_models_load_again() {
    run("fuzz_roundtrip", fuzz_checks::roundtrip);
}

#[test]
fn an_array_of_the_fields_is_not_a_model() {
    let text = include_str!("data/fuzz/fuzz_load_model/array_of_the_fields.json");
    let errors = load_str(text).unwrap_err();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].code, "E001");
    assert!(errors[0].message.contains("sequence"), "{errors:?}");
    assert!(errors[0].hint.contains("JSON object"), "{errors:?}");
}

#[test]
fn at_most_100_duplicate_keys_are_reported() {
    let text = include_str!("data/fuzz/fuzz_load_model/many_duplicates_under_a_long_key.json");
    let errors = load_str(text).unwrap_err();
    let duplicates = errors
        .iter()
        .filter(|d| d.message.contains("duplicate field"))
        .count();
    assert_eq!(duplicates, 100);
}
