//! Fuzzes load_str, parse_str and topology.
#![no_main]

#[allow(dead_code)]
#[path = "../../crates/openkeito-model/tests/common/fuzz_checks.rs"]
mod fuzz_checks;

libfuzzer_sys::fuzz_target!(|data: &[u8]| fuzz_checks::load_model(data));
