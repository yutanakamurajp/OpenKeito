# OpenKeito agent guide

OpenKeito is an open EMT simulator. Read [README.md](README.md) for an overview,
[docs/model.md](docs/model.md) for the model format and conventions,
[docs/python.md](docs/python.md) and [docs/mcp.md](docs/mcp.md) for the Python package and
the MCP server, and [docs/numerical-method.md](docs/numerical-method.md) for the solver.
[CONTRIBUTING.md](CONTRIBUTING.md) says the same as "Changing the code" below for human
contributors.

## Using the tool

- `openkeito schema` and `openkeito components` describe the model format; read them instead
  of guessing field names.
- `openkeito topology <model>` prints a model's connections (components, terminals, nodes,
  buses, control signals and diagnostics) as JSON.
- Run `openkeito validate <model>` before `run`. Fix every diagnostic by its `hint`.
- For runs of millions of rows add `--result-format binary` (`result.okbin`, `scan.okbin`; in
  Python `result_format="binary"` and `openkeito.load_result(dir, mmap=True)`): about half the
  size and an order of magnitude faster than CSV, the same numbers bit for bit
  ([docs/model.md](docs/model.md#binary-result-files)).
- Use a new `--out` directory for every run. Read `summary.json`: require
  `status == "completed"`, then check `events` and `warnings` before interpreting the CSV.
- Exit code 0 is necessary but not sufficient; the summary decides.
- For power electronics (PWM, rectifiers) use `"switching": "interpolated"` in `simulation`:
  it is the default from format `"0.10"` on; in a model of an older version the default
  `grid` moves every switching instant to a grid point, so set it there.
- Before running a binary from `target/`, check `openkeito --version` against `Cargo.toml`:
  `target/release` keeps an old build until `cargo build --release` is run again.
- The MCP server (`openkeito-mcp`) reads and writes only under its root folder; give paths
  relative to it.

## Changing the code

- Crates: `openkeito-model` (format, validation, catalog), `openkeito-core` (solver),
  `openkeito-cli` (the command and the library behind it: topology, run, scan, batch; its feature
  `native`, on by default, holds the command and `batch`), `openkeito-py` (the native
  module `openkeito._native`) and `openkeito-wasm` (the WebAssembly module, which uses
  `openkeito-cli` without `native`); `openkeito-test-dll` (not published) is the control DLL of
  the tests of the feature `dll` of `openkeito-core` (control DLLs, Windows x64, off by default).
  The Python package is `python/openkeito`: the run API,
  `schedule`, the converters `pandapower`, `powsybl` and `opendss` (with `convert` in common),
  `transition` (from one schedule time to the next, or through several), the grid-connection
  tests `gridtest`, `metrics` and `requirements` (requirement files run and judged as a batch),
  the impedance of a device with its controls by perturbation in the time domain `impedance`,
  the line constants from the arrangement of the conductors and the fit of
  frequency-dependent lines, in modes and in the phase domain, `line_constants` (with vector
  fitting in `rational`), the RL
  ladders of impedances that depend on the frequency `ladder`, the steady state and size of
  electrolyzer stacks and the coefficients of PEM cells in the Tafel form `electrolyzer`, the operating point of a converter from the Thevenin
  equivalent at its bus `power_flow`, the governors, excitation
  systems and stabilizers of machines as control blocks `dynamics`
  and the MCP server `mcp_server` (command `openkeito-mcp`).
- `fuzz/` holds the fuzz targets of the loaders (a workspace of its own, nightly;
  [fuzz/README.md](fuzz/README.md)). An input that fuzzing finds goes into
  `crates/openkeito-model/tests/data/fuzz/` with its fix, where `cargo test` runs it.
- `benchmarks/` holds the representative models (`models/`, besides the examples) and
  `work_counts.json`, the work of the solver on each (factorizations, solves, iterations,
  split steps and the rest of the summary's `solver` section), which
  `crates/openkeito-cli/tests/work_counts.rs` checks in `cargo test`. A change that is meant
  to change it, or a new example or benchmark model, writes it again with
  `OPENKEITO_BLESS_WORK_COUNTS=1 cargo test -p openkeito-cli --test work_counts`, and the
  commit message says which counts changed and why ([docs/benchmarks.md](docs/benchmarks.md)).
- The file and thread operations of `openkeito-cli` (making the output directory and the
  result files, writing them, moving a finished file onto its name, removing an old result,
  starting the threads of a batch) call `fault::check` (`src/fault.rs`), which is nothing
  outside the tests of the crate; there `Inject` makes them fail or panic. A new such
  operation calls it too, and its failure gets a test of the exit code, the diagnostic and
  the files left in the output directory.
- `docs/tutorial/` holds the tutorials: a page, a script that makes its figures and prints
  its numbers, and the figures; `python/tests/test_tutorial.py` checks every number of the
  pages against the scripts, so a change that moves one updates the page in the same commit.
- `web/` is the browser page on `openkeito-wasm` (plain HTML, CSS and ES modules, no
  dependencies; [web/README.md](web/README.md)). `paper/` holds the scripts that reproduce
  figures and tables (`python paper/make.py`; [paper/README.md](paper/README.md)).
- Before committing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`. When the control DLLs change (feature `dll`), also on Windows x64
  `cargo clippy --workspace --all-targets --features openkeito-cli/dll -- -D warnings` and
  `cargo test -p openkeito-core -p openkeito-cli --features openkeito-cli/dll`. When Python code or the bindings change, also build the package
  into a virtual environment (`maturin develop --release`, or
  `pip install ".[test,lint,pandapower,powsybl,opendss,mcp,paper]"`) and run
  `python -m pyflakes python paper scripts docs/tutorial` and `python -m pytest`. Keep the virtual environment in
  `.venv` (not in Git); build artifacts such as `_native.pyd` and `.pdb` stay out of Git
  (`.gitignore`).
- When `openkeito-wasm`, the library of `openkeito-cli`, the solver or an example changes,
  also build the module and compare it with the command
  ([crates/openkeito-wasm/README.md](crates/openkeito-wasm/README.md), "Build" and "Test"):

  ```sh
  cargo build --release -p openkeito-wasm --target wasm32-unknown-unknown
  cargo build --release -p openkeito-cli
  wasm-bindgen --target web --out-dir crates/openkeito-wasm/pkg target/wasm32-unknown-unknown/release/openkeito_wasm.wasm
  node crates/openkeito-wasm/tests/compare.mjs
  ```

  When `web/` or an example changes, also run `node --test web/tests/modules.test.mjs` and
  `node web/build.mjs` (a new example must be listed in `web/examples.json`). Both load the
  built WebAssembly module in `crates/openkeito-wasm/pkg/`, so run the `openkeito-wasm`
  build and `wasm-bindgen` steps above first when that directory is missing or out of date.
- When a dependency changes: `cargo deny check licenses sources bans` (`deny.toml`). Every dependency must carry a license that MIT OR Apache-2.0 allows.
- The workflow `.github/workflows/ci.yml` runs on pushes and pull requests (Windows, macOS,
  Linux, wasm, Python, licenses and the oldest Rust, 1.85.0), and can also be started by hand
  (`gh workflow run CI --ref <branch>`). `.github/workflows/security-nightly.yml` runs once a
  day and by hand: the advisories of the Rust and Python dependencies, Miri on the tests
  of the thread pool and of the line ends taken apart, and ThreadSanitizer on those of the
  thread pool. `.github/workflows/fuzz.yml` runs the fuzz targets once a week and by hand.
  `.github/workflows/benchmark.yml` runs `scripts/benchmark.py` once a week and by hand: the
  run times of the representative models against the last release, a report (artifact
  `benchmark-report`) and not a check. `.github/workflows/release.yml` runs on a pushed tag
  `v*` (and by hand on a tag): first its job `verify` (`scripts/verify_release_ref.py`) refuses
  a tag whose commit is not on `main` or has not passed the ten checks of `ci.yml`, with no
  input to skip it; then `scripts/release.py` builds the command for Linux, Windows
  and macOS and the source archive, each with a CycloneDX SBOM and its build inputs,
  writes `SHA256SUMS`, attests the provenance and the SBOMs, and puts the files on the
  GitHub release of the tag, or on a new draft ([docs/releases.md](docs/releases.md)).
- The actions of the workflows are pinned to commit SHAs with the tag or branch in a
  comment (`.github/dependabot.yml` proposes updates); pin a new one the same way. A crate
  that needs no `unsafe` forbids it at its root. In the others (`openkeito-core`,
  `openkeito-test-dll`) every unsafe operation of an `unsafe fn` is in an `unsafe` block of
  its own, and every `unsafe` block and `unsafe impl` says why it is sound in a
  `// SAFETY:` comment (the lints `unsafe_op_in_unsafe_fn` and
  `clippy::undocumented_unsafe_blocks`, denied in `Cargo.toml`).
- A new component needs: the model structure with units in the field names and doc
  comments, validation, a catalog entry with an example, the element in `openkeito-core`, and a
  test against a closed-form solution.
- A new diagnostic needs a new code and a hint that says what to change; add its range to
  the table in [docs/model.md](docs/model.md#diagnostics).
- Versions of the model format are compared only as `FormatVersion`
  (`crates/openkeito-model/src/version.rs`), never as text. A new format version needs: a
  line in `supported_versions!` there (the last is the current version; `VERSION`,
  `SUPPORTED_VERSIONS`, `openkeito._native.format_version()` and `formatVersion()` of the
  WebAssembly module follow it); what it adds in `VERSION_ADDITIONS` and `additions`
  (`validate.rs`) and as `since()` of the types and fields it adds; the doc comment of
  `Model::version`; when it changes what a model that leaves something out means, a
  `VersionRule` and its step in `normalize` or `migrate` (`migrate.rs`), and the table of
  [docs/model.md](docs/model.md#format-versions); a fixture
  `crates/openkeito-model/tests/data/compat/v0_<minor>.json` that uses what it adds
  (`tests/version_compat.rs` fails without one); `FORMAT_VERSION` in `web/src/model_file.js`
  and the current version in docs/model.md (`python/tests/test_version.py` and the web tests
  compare them); the current version in README.md, in "Versions and releases" below and in
  the table of `crates/openkeito-wasm/README.md`; a line in the CHANGELOG.
- Keep the documents true: numbers in them come from tests or recorded measurements, and a
  change of behaviour changes the page that describes it in the same commit.
- Follow [docs/clean-room.md](docs/clean-room.md): published literature only; no code,
  formats or output of proprietary simulators; no client or person names.
- Commit messages follow Conventional Commits 1.0.0: type, scope and footer tokens in
  English, description and body in Japanese. Scopes: `model`, `core`, `cli`, `py`, `mcp`,
  `wasm`, `web`.

## Version control

- Files are stored with LF line endings (`.gitattributes`).
- Never put files of a proprietary simulator under Git
  ([docs/clean-room.md](docs/clean-room.md)).

## Versions and releases

- The software follows SemVer 2.0.0. The single source of the version is `version` in
  `[workspace.package]` of `Cargo.toml`; every crate inherits it, and `openkeito --version`
  and `summary.json` report it.
- The `version` field of the model format (now `"0.21"`) is separate from the software
  version. Change it only when the format changes, and say so in the CHANGELOG.
- To release: take the commits since the last tag and choose the next version (while
  0.y.z, a breaking change or `feat` raises y, `fix` or `perf` raises z). Update `version`
  in `Cargo.toml` and, with it, the `version` of the three workspace crates in
  `[workspace.dependencies]`; refresh `Cargo.lock` with `cargo check`, and `fuzz/Cargo.lock`
  with `cargo metadata --manifest-path fuzz/Cargo.toml --format-version 1`; add a section at the
  top of `CHANGELOG.md`; set `version` and `date-released` in `CITATION.cff`; commit
  `chore(release): X.Y.Z` and add the annotated tag `vX.Y.Z`. On the public repository, the
  workflow `Release` then puts the files of the release on a draft release of the tag.
  Do not run `gh release create` (it would make a second release, without the files):
  when the workflow has finished, publish the draft with
  `gh release edit vX.Y.Z --draft=false --title ... --notes-file ...`. Zenodo archives the
  release when it is published, so the DOI comes after that step (docs/releases.md,
  "Making a release"). Tags are not signed yet (the options are in the same page). On
  the public repository two rulesets protect `main` (no deletion, no force-push, the ten
  jobs of `ci.yml` required) and the tags `v*` (no deletion, no move): a release commit is
  pushed to `release/vX.Y.Z` first and moved to `main` as a fast-forward once the CI has
  passed on it, and a change of the matrix of `ci.yml` also changes the required checks
  (docs/releases.md, "Protection of `main` and the tags"). The workflow `Release` refuses a
  tag that is not on `main` or whose commit has not passed those ten checks (job `verify`;
  the list is `REQUIRED_CHECKS` in `scripts/verify_release_ref.py`, which a test compares
  with `ci.yml` and docs/releases.md), so a change of the matrix of `ci.yml` changes that
  too.
- Pushing tags, creating GitHub releases and publishing packages need the maintainer's
  approval.
