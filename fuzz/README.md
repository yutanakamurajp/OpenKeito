# Fuzzing

The loaders of `openkeito-model` read text that anyone may write. These targets
for [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) feed them arbitrary
input and ask that nothing panics or hangs.

| target | what runs | what must hold |
|---|---|---|
| `fuzz_load_model` | `load_str`, `parse_str`, `topology` | every E001 points into the text (line and UTF-8 byte column from 1); `load_str` and `parse_str` report the same read errors |
| `fuzz_load_batch_schedule` | `load_batch_str`, `load_schedule_str`, `document_format` | every E001 points into the text |
| `fuzz_expression` | `Expression::compile_for` (formats 0.8 and the current one) and `eval` | no panic |
| `fuzz_roundtrip` | `load_str`, `serde_json::to_string`, `load_str` | a model that loads is written and loads again as the same model (numbers to 1 part in 10^12) with the same warnings |

The checks are in `crates/openkeito-model/tests/common/fuzz_checks.rs`, which
the targets and `cargo test` both include.

`libfuzzer-sys`, a dependency of `fuzz/` alone, holds libFuzzer under the NCSA
license. It is used only to run the fuzzing and is part of nothing distributed,
so the `deny.toml` check of the workspace does not cover it.

## Run

Linux or macOS with a nightly toolchain:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked

# from the root of the repository
target=fuzz_load_model
mkdir -p fuzz/work/$target
cargo +nightly fuzz run $target fuzz/work/$target fuzz/corpus/$target -- \
  -max_len=65536 -max_total_time=120 -timeout=10 -rss_limit_mb=2048
```

libFuzzer writes the inputs it finds into the first folder, so keep `work/`
(not in Git) first and the seeds second. `corpus/` holds seeds written by hand
and copies of examples; they are valid UTF-8, because the files of the
repository are read as text (the fuzzer makes other bytes itself).

`.github/workflows/fuzz.yml` runs every target for two minutes each week and by
hand (`gh workflow run Fuzz`). A failure keeps the input as the artifact
`fuzz-<target>`.

## From a crash to a regression test

A failure leaves its input in `fuzz/artifacts/<target>/`.

1. Reproduce it: `cargo +nightly fuzz run <target> fuzz/artifacts/<target>/crash-...`.
2. Make it small: `cargo +nightly fuzz tmin <target> fuzz/artifacts/<target>/crash-...`.
3. Copy it to `crates/openkeito-model/tests/data/fuzz/<target>/` under a name
   that says what it is. The file must be valid UTF-8. The targets read their
   input with U+FFFD in place of invalid bytes, so converting it in the same way
   does not change what is tested:

   ```sh
   python3 -c 'import sys; sys.stdout.buffer.write(open(sys.argv[1], "rb").read().decode("utf-8", "replace").encode())' \
     fuzz/artifacts/<target>/minimized-from-... > crates/openkeito-model/tests/data/fuzz/<target>/<name>.json
   ```
4. `cargo test -p openkeito-model --test fuzz_regressions` fails; fix the code
   until it passes, and commit the input with the fix. Where the right result is
   more than "no panic", add a test that says what it is.
