//! Fuzzes the parser of the expression block.
#![no_main]

#[allow(dead_code)]
#[path = "../../crates/openkeito-model/tests/common/fuzz_checks.rs"]
mod fuzz_checks;

libfuzzer_sys::fuzz_target!(|data: &[u8]| fuzz_checks::expression(data));
