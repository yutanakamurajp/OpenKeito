# Benchmarks: the work of the solver and the run times

A change can slow OpenKeito down in two ways: by making the solver do more (more
factorizations, more solutions, more iterations) or by doing the same work more slowly.
The first is counted exactly in every CI run. The second needs a clock, and the clock of a
shared machine moves by several percent from run to run, more than the 5 % that the rule of
[performance.md](performance.md#changes-that-must-not-slow-down-other-models) allows. So the
times are measured on a schedule and by hand, and reported, never enforced.

| Layer | What | Where | Fails a change? |
|---|---|---|---|
| Work | the counts of the solver on every representative model, against a record | `cargo test` (every CI run): [work_counts.rs](../crates/openkeito-cli/tests/work_counts.rs), record [work_counts.json](../benchmarks/work_counts.json) | yes |
| Time | the time per step of the same models, against an older build, with the verdict of the 5 % / 20 % rule | [scripts/benchmark.py](../scripts/benchmark.py); workflow [benchmark.yml](../.github/workflows/benchmark.yml) weekly and by hand, report as an artifact | no |

## The representative models

Every example (`examples/*.json`) and every model of [benchmarks/models/](../benchmarks/models):

- `ring_100_pi`: the ring of 100 buses of [performance.md](performance.md#three-phase-ring-systems-1-s-m2)
  (pi lines, 483 unknowns, the sparse LU), from the steady state, with a three-phase fault
  from 0.02 to 0.04 s; 6000 steps of 10 µs.
- `ring_100_bergeron_divided`: the same ring with travelling-wave lines, divided at every
  line (100 parts); the parts on threads.
- `pwm_inverters_8_divided`: the eight PWM inverters joined by lines of
  [performance.md](performance.md#eight-pwm-inverters-on-lines-before-parallel-switching-steps-m11-issue-51)
  (86 unknowns, 96 switches and diodes), switching instants within steps, divided at the
  lines; 2000 steps of 10 µs.

The examples cover the components and the methods (each component has one); the three
models cover the size of a network, the division into parts and many switching events.
They are written by `write_benchmark_models` of
[benchmark.rs](../crates/openkeito-core/tests/benchmark.rs) and short on purpose: all 50 run
in about 1.2 s in `cargo test` (the test profile, on the machine of performance.md). The
files, not the generator, are the reference.

## The work of the solver

[work_counts.rs](../crates/openkeito-cli/tests/work_counts.rs) runs every model with
`openkeito run` and compares the counts of its `summary.json` with
[work_counts.json](../benchmarks/work_counts.json): the `solver` section (the unknowns and
parts, the steps, `factorizations`, `solves`, `resolves`, `operating_point_iterations`,
`control_loop_iterations`, `instants_within_steps`, `split_steps`, `steps_with_actions`, the
largest numbers per step and stage, and the rest; [model.md](model.md) says what each is)
without `threads` and `max_condition_estimate`, and `event_count`. The production code counts
these anyway; the test adds nothing to a run.

The counts do not depend on the build (debug, release), the number of threads or the
machine, with one exception: where a count depends on where an iteration stops, the last
bit of `sin` or `exp`, which differs between Windows, Linux, macOS and WebAssembly, can add
or save a pass. Over the 50 models, Windows, Linux (WSL) and WebAssembly gave the same
counts but in seven, and there only `solves` and `operating_point_iterations` differed, by a
few passes that do not grow with the length of the run. macOS (the CI of the public
repository, Apple silicon) differed from Windows in two more, by one pass of `solves`, and
gave a difference in three of the cases with a machine (below), which the tolerances now cover. The record is that of Windows for
`ring_100_bergeron_divided` and `line_areas` and of Linux for the others:

| Case | Measured (against the record) | Where it arises | Tolerance |
|---|---|---|---|
| `ring_100_bergeron_divided` | `solves` +9 | the start from the steady state: the same 9 after 10 steps, a quarter, a half and all of the run | `solves` 12 |
| `line_areas` | `solves` −1 | the start: the same 1 after 10 steps and to the end | `solves` 3 |
| `load_frequency` | both −1 (Windows), −3 (macOS); WebAssembly 0 | the iterations of a few steps | both 4 |
| `load_step` | both −1 (WebAssembly; Windows 0) | the iterations of a few steps | both 2 |
| `machine_avr_governor` | none (Windows and WebAssembly 0) | the iterations of a few steps | both 2 |
| `synchronous_machine` | both −3 (Windows), +1 (WebAssembly), −8 (macOS) | the order of the first guess of the machine, chosen at a threshold, in a few steps | both 11 |
| `torsional_shaft` | both +20 (Windows), +9 (WebAssembly), +32 (macOS) | the same | both 43 |
| `induction_motor_start` | both +1 (WebAssembly; Windows 0) | the same | both 2 |
| `held_injection` | `solves` +1 (macOS; Linux and WebAssembly 0) | not looked into (macOS runs only in the CI) | `solves` 2 |
| `wecc_ibr` | `solves` −1 (macOS; Linux and WebAssembly 0) | not looked into (macOS runs only in the CI) | `solves` 2 |

A case gives its tolerance as a number of passes for each of these counts
(`"tolerance": {"solves": 12}`), the largest difference measured with a third more (at least
2), and says in `tolerance_note` what was measured. Only `solves` and
`operating_point_iterations` can have one; every other count of these cases (the unknowns,
the parts, the steps, `factorizations`, `resolves`, `event_count` and the rest) and every count
of the other 40 cases is compared exactly, so a count of 0 that becomes 1 is a difference
everywhere. A change that adds one solution and one iteration every 200 steps fails 49 of the
50 cases, those above among them (25 to 500 passes more; it was measured before the
tolerances of `held_injection`, `wecc_ibr` and the machine cases, which are below that).

A count that goes down fails the test as well: the record is then written again, so that a
later change cannot take the gain back unnoticed.

### What the counts do not see

The test sees only what the solver counts. It does not see:

- work that is not counted: a solution, a factorization or an evaluation of the elements
  added without its count, or work outside the counts altogether (building the circuit,
  the output, the evaluation of the control blocks within a pass);
- in the steps solved part by part (a divided circuit whose parts take their own switching
  actions), `solves` counts the stages of the circuit: the most of any part in the step, not
  the sum over the parts, so one more solution in a part that is not the busiest is not seen;
- allocations, the use of memory and of the cache, and the speed of the same work.

These are what the run times (below) are for.

### Other systems

The record was made on Windows and checked on Linux (WSL), against WebAssembly and, in the CI
of the public repository, on macOS (Apple silicon), whose first run gave the two cases of
one pass above and, with the first guess of a machine of 0.32.0, three cases with a machine (3, 8 and 32 passes). If it fails on another system, by a few passes of `solves` or of
`operating_point_iterations` in one case, read the lines `case: count recorded -> now` of the
log of the failed job; give that case (or raise) a `tolerance` of that count, the difference
with a third more (at least 2), and add the system and its counts to its `tolerance_note`.
Any other difference (another count, or many passes) is a difference of the work on that
system and is looked into, not tolerated.

### Updating the record

When a change is meant to change the work (a new way to solve a step, an element that
iterates differently, a changed example):

```sh
OPENKEITO_BLESS_WORK_COUNTS=1 cargo test -p openkeito-cli --test work_counts
```

writes [work_counts.json](../benchmarks/work_counts.json) again, prints the counts that
changed, adds a case for a new model and removes the case of a model that is gone (the
tolerances and notes of the other cases stay; a case whose counts are missing fails until
then). Commit the record with the change, and say in the commit message which counts changed
and why; a reviewer reads the diff of the record as the change of the work. When the work
grows, measure the time too (below). A test that fails only on one system, by a few passes
of `solves` or of iterations, is the exception above.

### Adding a representative model

- **A new component or block** comes with an example (`AGENTS.md`), and the test fails until
  the example has a case: run the command above and commit the record with the example.
- **A new solver or method, or a path that the examples do not reach** (a larger network, a
  new kind of division, a new kind of switching): add a model to
  [benchmarks/models/](../benchmarks/models), either a JSON file written by hand or a generator in
  [benchmark.rs](../crates/openkeito-core/tests/benchmark.rs) called from
  `write_benchmark_models`
  (`OPENKEITO_BENCH_OUT=benchmarks/models cargo test --release -p openkeito-core --test benchmark -- --ignored write_benchmark_models`),
  then run the command above. Keep it short enough for `cargo test` (a few thousand steps,
  well below a second in the test profile) and long enough to do what it is there for (the
  rings run through a fault and its clearing).
- Run `scripts/benchmark.py` on the new case once to see its time.

## The run times

[scripts/benchmark.py](../scripts/benchmark.py) runs every case with `openkeito run --threads 1`
(`--threads` to change), `--rounds` times, the program measured and an older one (`--baseline`)
in turn and in the opposite order every other round. The time of a run is `run_s - output_s`
of its summary, divided by the steps; the best of the rounds is kept, and the noise of a
program on a case is how far its median lies above its best. For each case it reports the
change of the best time, the noise, whether the two programs did the same work (the counts
that both report), and the verdict of the rule of performance.md:

| Verdict | Change of the time per step |
|---|---|
| within 5 % | at most 5 % slower (or faster) |
| above 5 % | more than 5 % slower: allowed only for a model that uses what the change adds |
| above 20 % | more than 20 % slower: above the limit of every reference case |
| faster by more than 5 % | more than 5 % faster |

A verdict outside "within 5 %" whose change is not larger than the noise says
"(within the noise)". The report is `report.md` (the table, slowest change first) and
`report.json` (every time of every round, the versions, the machine) in `--out`. The
script fails only when a run of the program measured does not complete.

### The workflow

[benchmark.yml](../.github/workflows/benchmark.yml) runs every Sunday at 19:37 UTC and by hand
(`gh workflow run Benchmark --ref <branch> -f baseline=<ref> -f rounds=<n>`): it builds the commit
and the baseline (by default the last tag `v*` before the commit), runs the script with 7
rounds on a hosted Linux runner, writes the table into the summary of the run and keeps
`bench-report/` as the artifact `benchmark-report`. It is not a check that a pull request
must pass.

### On a machine of your own

The same script measures locally. On a processor with fast and slow cores, pin the runs to
one fast core (`--affinity`, a hexadecimal mask: Windows `start /affinity`, Linux
`taskset`), keep the machine otherwise idle, and build the baseline in a worktree of its
own:

```sh
git worktree add --detach ../base v0.30.0
cargo build --release --locked -p openkeito-cli --manifest-path ../base/Cargo.toml --target-dir ../base/target
cargo build --release -p openkeito-cli
python scripts/benchmark.py --openkeito target/release/openkeito \
    --baseline ../base/target/release/openkeito --baseline-label v0.30.0 \
    --rounds 7 --affinity 400 --out bench-report
```

What such a report looks like when nothing changed: on the machine of performance.md
(2026-12-12, one P core, `--affinity 400`, 7 rounds, 60 s), 0.30.0 against a later build
that changed only the writing of the results, the batch and the start of the thread pool
(the same work on every case) put 49 of the 50 cases
within 5 % (changes from −4.1 % to +2.3 %, median 0.9 % either way; median noise 1.5 %).
The fiftieth, `capacitor_bank_sync`, took either about 1.17 or about 1.37 µs per step from
one process to the next, in both builds, and the best of 7 caught the faster in one build
only: +15.1 %, with a noise of 16.5 %, "above 5 % (within the noise)". A case like that
needs more rounds, or the comparison in turn of performance.md, before a verdict.

A change that the report puts above 5 % (or 20 %) is then measured as
[performance.md](performance.md#how-the-times-are-measured) says: the two builds in turn,
several times, on one fast core, and the numbers that are kept go to that page.
