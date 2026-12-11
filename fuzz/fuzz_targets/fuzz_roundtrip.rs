//! Fuzzes load_str, serde_json::to_string and load_str again.
#![no_main]

#[allow(dead_code)]
#[path = "../../crates/openkeito-model/tests/common/fuzz_checks.rs"]
mod fuzz_checks;

libfuzzer_sys::fuzz_target!(|data: &[u8]| fuzz_checks::roundtrip(data));
