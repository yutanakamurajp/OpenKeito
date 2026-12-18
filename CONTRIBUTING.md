# Contributing to OpenKeito

Bug reports, models that do not behave as the documentation says, corrections of the
documents and code are all welcome. This page says what a change needs before it can be
merged. For a larger change, open an issue first and describe what you want to do.

## Where the code comes from

OpenKeito is an independent implementation, and it has to stay one. Read
[docs/clean-room.md](docs/clean-room.md) before you contribute. In short:

- Use published papers and textbooks, public standards, the documentation of open-source
  projects whose licenses permit it, closed-form solutions and hand calculations. Name the
  source in the code or in [docs/numerical-method.md](docs/numerical-method.md).
- Do not use the code, component definitions, file formats, documentation text, input
  files or output files of a proprietary simulator, and do not describe how one behaves
  from having inspected it.
- Do not commit names of client companies or persons, or material received from them.
- Reference data in the repository is either analytic or produced by OpenKeito itself.

By opening a pull request you confirm that your contribution follows these rules, and that
you have the right to submit it under the licenses of the project (MIT OR Apache-2.0).

## Reporting a problem

Give the version (`openkeito --version`), the operating system, the smallest model that
shows the problem, the command or call, and the `summary.json` (or the document that the
command printed). Say what you expected. Do not attach models or data that you may not
publish. Security problems are reported privately: see [SECURITY.md](SECURITY.md).

## Building and checking

You need a Rust toolchain (1.85 or later; `rustup` installs it), Python 3.10 or later for
the Python package, and Node 18 or later for the WebAssembly module and the browser page.

Every change:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

When the control DLLs (the feature `dll`: `crates/openkeito-core/src/dll`, the block `dll`,
`crates/openkeito-test-dll`) change, also on Windows x64:

```sh
cargo clippy --workspace --all-targets --features openkeito-cli/dll -- -D warnings
cargo test -p openkeito-core -p openkeito-cli --features openkeito-cli/dll
```

When Python code or the bindings (`crates/openkeito-py`) change, build the package into a
virtual environment kept in `.venv` and run the Python checks:

```sh
python -m venv .venv                     # then activate it
python -m pip install ".[test,lint,pandapower,powsybl,opendss,mcp,paper]"
python -m pyflakes python paper scripts docs/tutorial
python -m pytest
```

(`maturin develop --release` rebuilds the native module in place after a change.)

When `openkeito-wasm`, the library of `openkeito-cli`, the solver or an example changes,
build the module and compare its results with those of the command; when `web/` or an
example changes, also test and assemble the page (both `web/tests/modules.test.mjs` and
`web/build.mjs` load the built WebAssembly module in `crates/openkeito-wasm/pkg/`, so run the
`openkeito-wasm` build and `wasm-bindgen` commands below first):

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked     # the version of wasm-bindgen in Cargo.lock
cargo build --release -p openkeito-wasm --target wasm32-unknown-unknown
cargo build --release -p openkeito-cli
wasm-bindgen --target web --out-dir crates/openkeito-wasm/pkg target/wasm32-unknown-unknown/release/openkeito_wasm.wasm
node crates/openkeito-wasm/tests/compare.mjs
node --test web/tests/modules.test.mjs
node web/build.mjs
```

When a dependency changes, check the licenses (`cargo install cargo-deny --locked`):

```sh
cargo deny check licenses sources bans
```

Every dependency must carry a license that MIT OR Apache-2.0 allows; a new license
identifier fails the check until it is added to `deny.toml`, with the reason.

These checks, run on Windows by the maintainers, decide a merge. The workflow
`.github/workflows/ci.yml` runs them on every push and pull request, and can also be
started by hand (`gh workflow run CI --ref <branch>`): formatting, clippy and the tests on
Windows, macOS and Linux (with the feature `dll` on Windows), the tests on the oldest
supported Rust (1.85.0), the licenses, the WebAssembly module against the command and the
browser page, and the Python checks on the three systems (Python 3.11, and 3.10 on Linux).
Say in the pull request when a change is likely to behave differently on another system.
On the public repository `main` is protected by a ruleset: a commit becomes its head only
after the ten jobs of `ci.yml` have passed on it, and `main` cannot be force-pushed or
deleted ([docs/releases.md](docs/releases.md#protection-of-main-and-the-tags)).
Times are not compared there; the work of the solver is: `cargo test` runs every example
and benchmark model and compares the counts of its summary (factorizations, solutions,
iterations, split steps and the rest) with `benchmarks/work_counts.json`. A change that is
meant to change them writes the record again and says why in the commit message
([docs/benchmarks.md](docs/benchmarks.md)); when a change can affect the speed, measure as
[docs/performance.md](docs/performance.md) says.

Two other workflows run on a schedule and by hand, not on pushes or pull requests:
`.github/workflows/security-nightly.yml` every day (the advisories of the Rust and Python
dependencies, Miri on the tests of the thread pool and of the line ends taken apart, and
ThreadSanitizer on those of the thread pool), and `.github/workflows/fuzz.yml` every week
(each fuzz target of the loaders for two minutes; [fuzz/README.md](fuzz/README.md)). They
check what can change without a change here (new advisories) or takes too long for every
push. A third, `.github/workflows/benchmark.yml`, measures the run times of the
representative models against the last release every week and keeps the report as an
artifact; it is a report, not a check ([docs/benchmarks.md](docs/benchmarks.md)).
`.github/workflows/release.yml` runs only on the tag of a release: it builds the files of
the release with `scripts/release.py`, which also runs on a computer of one's own, and
puts them on a draft release of the tag, which the maintainers then publish with
`gh release edit vX.Y.Z --draft=false` ([docs/releases.md](docs/releases.md)).

## What a change needs

- **A test against something independent.** A new component, block or method is compared
  with a closed-form solution, a hand calculation or the same equations integrated
  separately, and the comment of the test says where its tolerance comes from. A fix comes
  with a test that failed before it.
- **A new file or thread operation of the command** (`openkeito-cli`) calls `fault::check`
  (`crates/openkeito-cli/src/fault.rs`), so that its tests can make it fail, and its failure
  gets a test of the exit code, the diagnostic and the files left in the output directory.
- **A new component** needs: the model structure with units in the field names and doc
  comments, validation, a catalog entry with an example (`openkeito components`), the
  element in `openkeito-core`, and the test above.
- **A new diagnostic** needs a new code and a hint that says what to change, and its range
  in the table of [docs/model.md](docs/model.md#diagnostics).
- **A new format version** (the `version` of models) is declared once, in
  `supported_versions!` of `crates/openkeito-model/src/version.rs`, and compared only as
  `FormatVersion`, never as text. It also needs: what it adds in `VERSION_ADDITIONS` and
  `additions` of `validate.rs` and as `since()` of the types and fields it adds; the doc
  comment of `Model::version`; for a change of what a model means where it leaves something
  out, a `VersionRule` with its step in `migrate.rs` (`normalize` writes the default of the
  declared version when a model is read, `migrate` keeps the old meaning when a model is
  raised) and a row in [docs/model.md](docs/model.md#format-versions); a model
  `crates/openkeito-model/tests/data/compat/v0_<minor>.json` that uses what it adds (the
  tests fail without one); `FORMAT_VERSION` in `web/src/model_file.js` and the current
  version in docs/model.md (the Python and web tests compare them with the native module);
  the current version in README.md, AGENTS.md ("Versions and releases") and the table of
  `crates/openkeito-wasm/README.md`; and a line in the CHANGELOG.
- **`unsafe` only where it is needed, each use justified.** A crate that needs no `unsafe`
  forbids it at its root. Elsewhere every unsafe operation of an `unsafe fn` sits in an
  `unsafe` block of its own, and every `unsafe` block and `unsafe impl` has a
  `// SAFETY:` comment that says why it is sound; `cargo clippy` refuses the code otherwise
  (`unsafe_op_in_unsafe_fn`, `clippy::undocumented_unsafe_blocks`).
- **Documents that stay true.** A change of behaviour changes the page that describes it in
  the same pull request. Numbers in the documents come from tests or from recorded
  measurements.
- **Results that do not change by accident.** If a change moves the results of existing
  models, say by how much and why.
- **A proposal before a change of the solver or of a component's equations.** Open an issue
  or a draft pull request first that says what changes, which examples and benchmark models
  it can move, and how the results before and after will be compared, and implement it
  after the maintainer agrees.
- **Tests and records are not changed to make a change pass.** Do not change the expected
  value or tolerance of an existing test, or a recorded file (`benchmarks/work_counts.json`,
  the numbers of the tutorials, the compat fixtures), only so that a change passes. A change
  that is meant to move a record writes it again and says why; if a test or a record looks
  wrong, leave it and say why in the pull request.
- **A record of a design decision.** A decision about the solver or numerical method, the
  model format, a public entry point (command, Python, MCP, WebAssembly), a release
  procedure, or a limit chosen on purpose adds an ADR to the same pull request
  ([docs/adr/README.md](docs/adr/README.md)).
- Do not commit build artifacts (`target/`, `.venv`, `_native.pyd`, `crates/openkeito-wasm/pkg`,
  `web/dist`, `paper/out`); `.gitignore` lists them. Files are stored with LF line endings.

## Commit messages

Commits follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/):
`<type>(<scope>): <description>`.

- Types: `feat`, `fix`, `perf`, `refactor`, `docs`, `style`, `test`, `build`, `ci`, `chore`,
  `revert`. Scopes: `model`, `core`, `cli`, `py`, `mcp`, `wasm`, `web`.
- The type, the scope and the footer tokens are English; the description and the body are
  written in Japanese, as in the history of the repository.
- A breaking change has `!` after the type or scope and a `BREAKING CHANGE:` footer.

The version follows SemVer 2.0.0 and is chosen from these commits at a release; do not
change `version` or `CHANGELOG.md` in a pull request. Releases are made by the maintainers.

## License

OpenKeito is licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at the user's option, and contributions are accepted under the same
terms.
