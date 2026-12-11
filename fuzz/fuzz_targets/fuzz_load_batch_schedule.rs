//! Fuzzes load_batch_str, load_schedule_str and document_format.
#![no_main]

#[allow(dead_code)]
#[path = "../../crates/openkeito-model/tests/common/fuzz_checks.rs"]
mod fuzz_checks;

libfuzzer_sys::fuzz_target!(|data: &[u8]| fuzz_checks::load_batch_schedule(data));
