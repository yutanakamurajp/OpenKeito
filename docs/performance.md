# Performance

Run times of reference cases, measured locally (times are not compared in CI). Report the
accuracy of a case together with its time. What CI checks instead (the work of the solver on
the representative models) and the weekly and manual report of their times against the last
release are in [benchmarks.md](benchmarks.md).

## Machine

| Item | Value |
|---|---|
| CPU | Intel Core Ultra 9 285K: 8 fast cores (P) and 16 slower ones (E), 24 threads |
| Memory | 63 GB |
| OS | Windows 11 Pro |
| Rust | 1.100.0, `--release` |
| Date | 2026-11-22 |

## How the times are measured

The processor has two kinds of cores, and the system moves a thread that runs for long to
the slower kind: the same run takes 1.3 times longer there (a fixed loop of arithmetic:
1.25 ms on a P core, 1.65 ms on an E core). Times taken without choosing the cores are
therefore not comparable with each other; the first version of this page had such numbers
for the larger systems.

- **One thread**: the process is pinned to one P core,
  `cmd /c start /b /wait /affinity 400 <test executable> --ignored --nocapture <test>`
  (the mask is a hexadecimal set of logical processors; on this machine the P cores are
  the processors 0, 1, 10 to 13, 22 and 23, found by running `reference_speed` of
  `tests/benchmark.rs` on each processor in turn).
- **Several threads**: the process is pinned to the cores it may use, and the table says
  which: the 8 P cores (mask `C03C03`), or all 24 (P + E).
- Configurations that are compared are run in turn, several times (5 rounds for the tables
  of the lines, 9 for the examples), and the best time of each is taken. Before and after
  a change, the two builds are run in turn three times.
- A time per step is the time of the run without the output, divided by the steps.

One measurement moves by 1 to 2 % from run to run; differences below that are not
findings.

## Buck converter, 10 kHz, 1 s (M1.5)

The buck converter of `examples/buck.json` (100 V, L = 1 mH, C = 100 µF, R = 10 Ω,
triangular carrier at 10 kHz, duty 0.405, 2S-DIRK, time step 1 µs) over 1 s: 10^6 steps,
4 unknowns, 20 000 periods with a switch and a diode changing twice in each. One P core.

| Run | Wall clock | Factorize | Solve (rest of the loop) | Output |
|---|---|---|---|---|
| Solver only (`power_electronics`, test `time_of_one_second_of_a_10_khz_buck_converter`), 3 runs | 0.213–0.218 s (213–218 ns per step) | 0.007 s | 0.185–0.189 s | 0.021 s (sink that only counts rows) |
| `openkeito run`, every step in `result.csv` (10^6 rows, 101 MB), 3 runs | 1.00–1.01 s | 0.008 s | 0.20 s | 0.80–0.81 s |
| `openkeito run`, `output_interval_steps` = 10 (10^5 rows, 10 MB), 3 runs | 0.26–0.27 s | 0.008 s | 0.17 s | 0.08–0.09 s |

Counts: 40 007 factorizations, 2 040 006 solutions (two stages per step), 40 004
re-solutions to settle diode states (two per switching action), 40 003 switching events.

- Factorization takes 3 % of the solver time: caching LU factors per combination of switch
  states would not pay off for this circuit size.
- Writing the CSV dominates a run that records every step. Formatting each value with the
  shortest exact representation costs about 0.15 µs.
- Accuracy of the same case: the integration error against the exact solution for the
  same switching instants is 1.5e-6 A in the inductor current at h = 1 µs (second order);
  the average output differs from the textbook value for the duty realized by 1.2e-4 V
  (`tests/power_electronics.rs`).
- The solver-only time was 208 ns per step before the circuit could be divided into parts
  (see [Changes that must not slow down other models](#changes-that-must-not-slow-down-other-models)).

## Binary result files (issue #25)

The buck converter above writes `result.csv` of 10^6 rows at 0.53–0.80 s of a run of 0.7–1.0 s: the
formatting of the numbers is what a long run waits for. `--result-format binary` writes
`result.okbin` ([format](model.md#binary-result-files)) from 64 KiB chunks of 8-byte values
into a buffer of 256 KiB, and reads back without parsing. Measured with
`scripts/bench_binary_result.py` (`--rounds 7 --read-rounds 7 --csv-read-rounds 5 --cpu 6`):
`examples/buck.json` with `end_time_s` = 1.0 s at h = 1 µs and an output at every step, 1 000 001
rows of the time and 5 columns (`V(sw)`, `V(out)`, `I(L1)`, `I(D1)` and the pwm signal),
7 runs of each format in turn (best / median), the files in the page cache.

| Item | Machine of this section | `--result-format csv` | `--result-format binary` | Change |
|---|---|---|---|---|
| File size | | 100 675 643 bytes (101 MB) | 48 000 608 bytes (48 MB) | −52 % |
| `timing.output_s` | | 0.531 / 0.534 s | 0.0233 / 0.0236 s | 23 times shorter |
| `timing.run_s` | | 0.722 / 0.729 s | 0.211 / 0.212 s | 3.4 times shorter |
| `openkeito run`, wall clock | | 0.731 / 0.739 s | 0.221 / 0.222 s | 3.3 times shorter |

The rest of the run, without the output, takes 0.188 s (`run_s` − `output_s` of the binary
run): `output_s` of the binary run is 11 % of the run, that of the CSV run 74 %. The noise
(median / best − 1) of the runs is 0.4 to 1.0 %, 1.1 % for the `output_s` of the binary run.

Reading the same result back in Python (numpy 2.5.5, pandas 3.1.2, best / median of 7 readings,
5 for the CSV read of the standard library; the files are in the page cache, a read from a
cold disk takes what the disk takes):

| Read | Time | Copies of the 48 MB |
|---|---|---|
| `metrics.read_result` of `result.csv` (standard `csv`, Python floats) | 1 838 / 1 896 ms | many (text → `str` → `float` → array) |
| `pandas.read_csv` of `result.csv` (for reference, not used by the package) | 130 / 131 ms | 1 + parsing |
| `metrics.read_result` of `result.okbin` | 6.7 / 6.8 ms | 1 |
| `load_result(dir)` (`mmap=False`, the default) | 6.7 / 6.8 ms | 1 |
| `load_result(dir, mmap=True)`, opened | 0.12 / 0.13 ms | 0 |
| `load_result(dir, mmap=True)` and the sum of one column | 5.1 / 5.3 ms | 0 (the pages of the file are read) |
| `load_result(dir).to_pandas(copy=False)` | 7.1 / 7.3 ms | 1 |
| `load_result(dir, mmap=True).to_pandas(copy=False)` | 0.18 / 0.20 ms | 0 |
| `load_result(dir).to_pandas()` (its own copy) | 16.7 / 16.9 ms | 2 |

The two files hold the same bits (every column of `load_result` of the text file and of the
binary file compared with `tobytes()`). The CSV read of the standard library is the one that
`metrics.read_result` always had: 274 times the time of `load_result` (best against best).

The default format is unchanged. Every model of `examples/` and `benchmarks/models/` (50 files)
was run with the command before the change and with this one: the same exit codes, the
same bytes in `result.csv`, `events.csv` and `phasors.csv`, and a `summary.json` that differs only in
the paths, the times and the new keys `result.result_format` and `result.binary_path`. The time of
the CSV write is that of the command before the change within the noise: 7 runs of each command in turn on the
same logical processor, best / median, `timing.output_s` 0.5315 / 0.5346 s of the command before the change against
0.5334 / 0.5353 s here, `timing.run_s` 0.7188 / 0.7236 s against 0.7258 / 0.7269 s (+1.0 % of
the best).

Machine of this section: AMD Ryzen 9 9900X (12 cores, 24 threads), 47 GB, Linux 6.18 (WSL2),
Rust 1.100.1, `--release`, one logical processor (`taskset -c 6`), 2026-12-15. It is not the
machine of the other sections (0.213 s for the solver alone there, 0.188 s for the run without
its output here), so compare the columns of this table with each other, not with those.

## Three-phase ring systems, 1 s (M2)

`crates/openkeito-core/tests/benchmark.rs` builds a ring of N buses at 66 kV joined by 10 km
pi lines (one section each), with a grounded star load of 10 MW + 3 Mvar on every bus and,
on every tenth bus, an 11 kV source behind a 100 MVA YNd11 transformer with magnetizing
branch. A three-phase fault to ground on bus N/2 starts at 0.1 s and is cleared at 0.2 s
(current zeros). The run starts from the steady state, records 4 columns every 10 steps
(the sink only stores them) and uses 2S-DIRK. One P core (test `ring_systems`).

Time step 10 µs (10^5 steps, 2·10^5 solutions):

| Buses | Unknowns | Sparse LU: 1 s takes | Per step | Dense LU: 1 s takes | Per step |
|---|---|---|---|---|---|
| 10 | 51 | 0.154 s | 1.54 µs | 0.292 s | 2.92 µs |
| 30 | 147 | 0.555 s | 5.55 µs | 1.89 s | 18.9 µs |
| 100 | 483 | 2.07 s | 20.7 µs | 18.7 s (run for 0.2 s, ×5) | 187 µs |
| 300 | 1443 | 6.60 s | 66.0 µs | 184 s (run for 0.02 s, ×50) | 1840 µs |
| 1000 | 4803 | 25.7 s | 257 µs | — | — |

Time step 50 µs (2·10^4 steps):

| Buses | Unknowns | Sparse LU: 1 s takes | Per step | Dense LU: 1 s takes | Per step |
|---|---|---|---|---|---|
| 10 | 51 | 0.032 s | 1.58 µs | 0.057 s | 2.85 µs |
| 30 | 147 | 0.111 s | 5.53 µs | 0.380 s | 19.0 µs |
| 100 | 483 | 0.400 s | 20.0 µs | 3.68 s (run for 0.2 s, ×5) | 184 µs |
| 300 | 1443 | 1.22 s | 61.0 µs | 45.4 s (run for 0.02 s, ×50) | 2270 µs |
| 1000 | 4803 | 5.47 s | 274 µs | — | — |

- Against the first version of this page, taken without pinning, the times are 8 to 25 %
  shorter (1.54 against 2.06 µs for 10 buses, 257 against 279 µs for 1000 buses). The time per step does not depend on the time step
  (the difference of the two tables is the scatter of single runs).
- The time per step of the sparse LU grows about in proportion to the unknowns (3.9 times
  more for 3.3 times as many unknowns from 1443 to 4803); that of the dense LU grows as
  their square. Factorizations take 7 per run (the steady state, the start, the fault and
  its clearing) and under 0.03 s; the rest of the time is the steps: right-hand sides,
  triangular solutions and state updates.
- Accuracy of the same runs: the departure from the steady state before the fault is
  3.4e-7 of the amplitude at 10 µs and 8.5e-6 at 50 µs (25 times, second order); the
  largest condition estimate is 8e7, so rounding stays below about 2e-8 of the largest
  values. Dense and sparse runs of the examples agree to rounding (`tests/solvers.rs`).
- Where `auto` switches. An ideal source and k coupled RL sections (`benchmark.rs`, test
  `dense_and_sparse_per_step_of_a_chain`, time per step without output, one P core):

  | Unknowns | 9 | 12 | 15 | 18 | 24 | 30 |
  |---|---|---|---|---|---|---|
  | Dense (µs) | 0.242 | 0.323 | 0.403 | 0.500 | 0.721 | 0.987 |
  | Sparse (µs) | 0.234 | 0.292 | 0.349 | 0.398 | 0.505 | 0.621 |

  The examples of M1 and M1.5 (4 or 5 unknowns) are faster with the dense LU (0.10 against
  0.14 µs per step for `rlc.json`); `three_phase_fault.json` (29 unknowns) with the sparse
  one (0.77 against 1.14 µs). `auto` takes the sparse LU from 16 unknowns on.
- IEEE 39-bus system (New England; built locally from MATPOWER case39 with generators as
  sources behind 0.02 pu, constant-impedance loads and pi lines; not in the repository):
  288 unknowns, 1 s at 10 µs in 0.95 s (3 runs, `run_s` of `openkeito run` with 10^4 CSV
  rows; taken without pinning, not measured again). Its steady state agrees with the power
  flow of case39 to 6e-8 pu and 6e-7°.

## Travelling-wave lines and the division of the circuit (M4)

A `bergeron_line` has no matrix entry between its ends, so a circuit divides at such lines
into parts with a matrix each (`simulation.partitioning`), which threads solve side by side
(`simulation.threads`); see
[numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own).
Test `partition_per_step` of `benchmark.rs`, 0.2 s at 10 µs (2·10^4 steps, with the fault
and its start; sparse LU from 16 unknowns on in every part), time per step in µs:

- the **ring** above with its 10 km lines as `pi_line` or as `bergeron_line` (travel times
  33.8 and 45.8 µs): every bus is a part of its own when the circuit is divided at every
  line, the smallest parts there are;
- **blocks**: chains of 30 or 100 buses joined by pi lines, with a source behind a
  transformer on the first bus, and the blocks joined into a ring by 50 km lines: parts of
  111 or 321 unknowns.

One thread (one P core), and 2, 4 and 8 threads on the 8 P cores:

| System | Unknowns | pi lines | Bergeron, `off` | `every_line`, 1 thread | `auto`: parts (largest) | 1 thread | 2 | 4 | 8 |
|---|---|---|---|---|---|---|---|---|---|
| ring of 10 buses | 51 | 1.56 | 1.58 | 2.05 | 1 (51) | 1.59 | — | — | — |
| ring of 30 buses | 147 | 5.37 | 4.98 | 5.91 | 3 (78) | 5.15 | 4.48 | 5.88 (3 threads) | — |
| ring of 100 buses | 483 | 19.6 | 17.9 | 19.8 | 7 (78) | 17.6 | 15.9 | 11.6 | 8.73 (7 threads) |
| ring of 300 buses | 1443 | 62.7 | 54.7 | 58.9 | 21 (78) | 52.6 | 36.6 | 28.8 | 21.1 |
| ring of 1000 buses | 4803 | 248 | 231 | 239 | 70 (78) | 211 | 112 | 75.3 | 51.8 |
| 8 blocks of 30 buses | 867 | 47.5 | 40.8 | 37.6 | 8 (111) | 37.9 | 29.0 | 20.7 | 15.4 |
| 16 blocks of 30 buses | 1731 | 89.5 | 81.5 | 75.2 | 16 (111) | 75.6 | 49.9 | 36.2 | 25.4 |
| 8 blocks of 100 buses | 2547 | 139 | 130 | 126 | 8 (321) | 126 | 87.3 | 59.5 | 42.7 |

(The columns of several threads come from a run on the 8 P cores, whose one-thread times
are 1 to 4 % above those of the single pinned core; a number of threads above the number
of parts is the number of parts.)

All 24 cores (P + E), where the system places the threads:

| System | 8 threads | 16 | 24 |
|---|---|---|---|
| ring of 300 buses (21 parts) | 24.5 | 19.7 | 16.6 (21 threads) |
| ring of 1000 buses (70 parts) | 63.5 | 50.6 | 46.4 |
| 16 blocks of 30 buses (16 parts) | 33.0 | 22.2 | — |
| 8 blocks of 100 buses (8 parts) | 51.4 | — | — |

- **The line model.** The ring with Bergeron lines takes as long per step as with pi lines
  at 10 buses and 7 to 13 % less from 100 buses on (no entries between the buses in the
  matrix), not divided.
- **Dividing, one thread.** With parts of 100 to 300 unknowns the divided circuit is 2 to
  8 % faster than the undivided one (smaller matrices, and a part is solved for both stages
  while its data are in the cache). With one bus per part it is 3 to 30 % slower: every
  part and every line between parts costs 10 to 50 ns per step (the currents and voltages
  of a line go through buffers of its own), against the 150 to 200 ns that a bus with its
  load takes. `auto` therefore keeps parts that a line joins together up to 48 named nodes
  (16 buses): the rings are then within −8 to +3 % of the undivided run on one thread.
- **Threads.** On the 8 P cores the 1000-bus ring runs 4.5 times faster than undivided
  (4.2 times against the divided circuit on one thread), the blocks 2.7 to 3.3 times; two
  threads give 1.1 to 2.1 times. All 24 cores give 5.0 times for the ring of 1000 buses
  (46 µs per step), a little more than the 8 P cores alone; with 8 threads the run is
  slower there than pinned to the P cores (63.5 against 51.8 µs), because some of the
  threads land on E cores. What keeps the gain below the number of threads: the links and
  the parts are two hand-overs per step, and one thread does what lies between them (the
  outputs, the controls, the comparison with the steady state over every node).
- **Where threads stop paying.** A step hands its groups of parts to the threads and waits
  for them twice (parts, then links); that costs of the order of 1 µs, more with more
  threads. The ring of 30 buses (3 parts, 5 µs per step) gains 14 % from two threads and
  loses 13 % with three; the ring of 10 buses divided at every line loses a factor of 2 with 8 threads
  (4.05 against 2.05 µs). The solver therefore uses at most one thread per 100 unknowns
  and elements of the circuit, never more than the parts or the cores, and one for a circuit that is one part (W301 when the model asks
  for more). `threads` is 1 unless the model says otherwise, and the cases of a batch that
  run at the same time use one thread each.
- **Fewer cores than threads.** The threads wait for each other in a loop, which presumes a
  core for each. `line_areas` (`"threads": 2`) pinned to one P core took 116 µs per step in
  0.29.0 to 0.31.0 (4.3 µs in 0.28.0, which did not use threads there), `"auto"` (3 threads)
  305 to 312 µs, and 2 threads held on it (`OPENKEITO_EXACT_THREADS`) 10.9 ms (the first
  200 steps): a waiting thread kept the core until the system took it away. Since the
  waiting threads offer their core to another thread once the pool is crowded
  ([numerical-method.md](numerical-method.md), "Threads"), the same runs take 4.50, 5.03
  and 7.2 µs per step (one thread: 4.29 µs), with the same rows. On the 8 P cores, the
  1000-bus ring, the IEEE 39-bus system, the 8 PWM inverters (three models), the
  100-bus ring and `line_areas` on 8, 4 and 2 threads and `"auto"` changed by −5.3 to
  +1.0 % per step against the build before (median of 7 runs, 2026-12-13).
- **The threads of `"auto"` under an affinity mask.** On Windows `"auto"` (and the
  default `--jobs` of a batch) counted every logical processor of the machine, also when
  the process may run on fewer (`start /affinity`), so on the 8 P cores the ring of 100
  buses with Bergeron lines started 24 threads. It now counts the processors of the mask.
  Microseconds per step (median of 3 runs, 2026-12-13; `auto` before is the build before;
  1, 2, 8 and 24 threads held with `OPENKEITO_EXACT_THREADS`, at most one per part; in
  brackets the threads that solved a step):

  | Model | Mask | `auto` before | `auto` | 1 | 2 | 8 | 24 |
  |---|---|---|---|---|---|---|---|
  | Ring of 100 buses, Bergeron lines | 1 P core | 36.2 (24) | 33.7 (1) | 33.6 | 40.7 | 51.9 | 80.8 |
  | | 2 P cores | 36.7 (24) | 34.2 (2) | 33.5 | 34.1 | 52.0 | 82.2 |
  | | 8 P cores | 36.4 (24) | 26.1 (8) | 34.2 | 34.4 | 25.0 | 54.9 |
  | | all 24 | 27.2 (24) | 27.3 (24) | 33.8 | 34.6 | 25.0 | 34.9 |
  | 8 PWM inverters on lines | 1 P core | 34.8 (8) | 33.7 (1) | 33.7 | 38.8 | 49.3 | 49.2 (8) |
  | | 2 P cores | 35.8 (8) | 33.3 (2) | 33.0 | 30.6 | 44.2 | 41.8 (8) |
  | | 8 P cores | 22.4 (8) | 22.3 (8) | 33.6 | 30.0 | 21.6 | 21.5 (8) |
  | | all 24 | 22.4 (8) | 22.6 (8) | 33.6 | 29.7 | 21.8 | 21.9 (8) |
  | `line_areas` | 1 P core | 1.50 (3) | 1.29 (1) | 1.29 | 4.15 | 6.55 (3) | 6.62 (3) |
  | | 2 P cores | 1.84 (3) | 1.35 (2) | 1.27 | 2.80 | 5.74 (3) | 5.52 (3) |
  | | 8 P cores | 1.36 (3) | 1.38 (3) | 1.28 | 2.75 | 3.30 (3) | 3.29 (3) |
  | | all 24 | 1.37 (3) | 1.36 (3) | 1.29 | 2.72 | 3.28 (3) | 3.42 (3) |

  The run measures how many of its threads gain (`each::ThreadChoice`), so too many threads
  cost less than holding them, but still 3 to 39 % per step (24 threads on the 8 P cores:
  36.4 against 26.1 µs). Masks: `400` (one P core), `C00` (two), `C03C03` (eight), none (all 24). On
  Linux `std::thread::available_parallelism` already reads the affinity (`taskset`) and
  the CPU limit of the cgroup.
- **Accuracy of the same runs.** Departure from the steady state before the fault: 6.0e-6
  of the amplitude for the rings with Bergeron lines and 1.5e-6 to 1.7e-6 for the blocks
  (the travel times are not whole numbers of steps: the interpolation error of the line),
  against 3.4e-7 and 2.5e-7 to 2.7e-7 with pi lines. Divided against undivided: 2e-14 to
  3e-14 of the largest value for the rings, 1.6e-13 and 1.2e-12 for the blocks, where the
  condition estimate (8e7) allows 2e-8. Runs on 1, 2, 3 and 8 threads agree to the last
  bit (`tests/partition.rs`).
- **Factorizations.** A fault factorizes the matrix of its part only (in the ring of 12
  buses divided at every line: 4 factorizations of a matrix of 3 to 21 unknowns for the
  fault and its clearing; `tests/partition.rs`).

## Components of M4

Time per step of the examples (test `examples_per_step`, one P core, best of 9 runs,
without the output). Each has two stages per step; "solutions" above 2 are the trial
solutions for the diode states and the stage iterations.

| Example | What it shows | Unknowns | Control blocks | Per step (µs) | Solutions per step |
|---|---|---|---|---|---|
| `rlc` | linear circuit, dense LU | 4 | 0 | 0.098 | 2.00 |
| `rl_breaker` | a switch | 5 | 0 | 0.136 | 2.00 |
| `rectifier` | four diodes | 4 | 0 | 0.187 | 2.00 |
| `buck` | switch and diode at 10 kHz, switching at grid points | 4 | 3 | 0.191 | 2.04 |
| `buck_interpolated` | the same with instants within steps (10 times the step; 404 of 2000 steps split) | 4 | 3 | 0.652 | 2.81 |
| `arrester` | nonlinear resistor (power law, 0.29 stage iterations per step) | 1 | 0 | 0.149 | 2.29 |
| `saturable_reactor` | nonlinear inductor | 4 | 0 | 0.193 | 2.02 |
| `transformer_inrush` | saturation of a transformer | 7 | 0 | 0.228 | 2.01 |
| `control_blocks` | 20 control blocks on a circuit of one node | 1 | 20 | 0.150 | 2.00 |
| `pll` | phase-locked loop on a three-phase bus | 9 | 13 | 0.482 | 2.00 |
| `held_injection` | controlled current source in the dq frame | 9 | 9 | 0.471 | 2.00 |
| `converter` | grid-following converter (averaged) | 15 | 39 | 0.701 | 2.00 |
| `converter_voltage_support` | the same with voltage support and a fault | 18 | 43 | 0.651 | 2.00 |
| `synchronous_machine` | machine at an infinite bus (0.71 stage iterations per step) | 13 | 7 | 0.881 | 2.71 |
| `machine_avr_governor` | machine with AVR and governor (1.15 iterations per step) | 9 | 16 | 0.826 | 3.15 |
| `line_energization` | one Bergeron line | 12 | 0 | 0.386 | 2.00 |
| `line_areas` | three parts joined by two lines | 25 | 0 | 0.890 | 2.00 |
| `three_phase_fault` | pi line, transformer, fault (M2) | 29 | 0 | 0.762 | 2.00 |

- **Switching instants within a step.** A step that is split is solved in parts, each with
  its own factorization: the example splits 20 % of its steps and takes 3.4 times the time
  per step of the run at grid points, at a step 10 times longer (0.65 µs per 10 µs against
  0.19 µs per 1 µs: a third of the time for the same simulated time, with an error of the
  inductor current more than 1000 times smaller;
  [numerical-method.md](numerical-method.md#switching-instants-within-a-step)). At the same time step the split run
  took 21 % longer than the one at grid points (M4 stage 1).
- **Nonlinear elements.** A stage is solved again when an element moves to another segment
  (0.01 to 0.3 times per step in the examples); with a change of the matrix, the matrix of
  the element's part is factorized again.
- **Control blocks.** 20 blocks on a circuit of one node take 0.15 µs per step together,
  so a block is of the order of 5 ns. The 39 blocks of a converter with its controlled
  sources take 0.3 to 0.4 µs per converter and step (measured in systems with several
  converters, M4 stage 2).
- **Synchronous machines.** A machine iterates its stage once in most steps (0.7 to 1.2
  additional solutions per step). In the IEEE 39-bus system (built locally from MATPOWER
  case39; numbers of M4 stage 2 for 1 s of simulated time, taken without pinning): 0.23 s
  with the generators as sources, 0.29 s with 9 synchronous machines in the steady state
  and 0.35 s with a fault.

## Changes that must not slow down other models

The rule of the project: a change must not make the reference cases slower by more than 20 %
per step, and models that do not use what it adds by more than 5 %. For the division into
parts (2026-11-22), the build before and the build after were run in turn three times on
one P core; ranges of the three runs, time per step:

| Case (not divided, one thread) | Before | After |
|---|---|---|
| Ring of 10 buses, pi lines, sparse (µs) | 1.60–1.64 | 1.57–1.60 |
| Ring of 100 buses, pi lines, sparse (µs) | 19.68–19.70 | 19.56–19.72 |
| Buck converter, 1 s at 1 µs, dense (ns) | 208–209 | 213–218 |
| `rlc`, dense / sparse (µs) | 0.095–0.100 / 0.145–0.146 | 0.099–0.105 / 0.134–0.137 |
| `rl_breaker`, dense / sparse (µs) | 0.138–0.140 / 0.159–0.169 | 0.137–0.138 / 0.157–0.164 |
| `buck`, dense / sparse (µs) | 0.183–0.191 / 0.275–0.290 | 0.191–0.201 / 0.275–0.286 |
| `rectifier`, dense / sparse (µs) | 0.181–0.183 / 0.234–0.237 | 0.188–0.193 / 0.235–0.245 |
| `three_phase_fault`, dense / sparse (µs) | 1.16–1.17 / 0.772–0.784 | 1.13–1.19 / 0.764–0.802 |

The rings are unchanged. The circuits of 4 unknowns with the dense LU are 2 to 6 % slower
(5 to 10 ns per step of 100 to 200 ns): the factors are reached through the list of parts,
and the stage of a circuit that is one part goes through one more branch. A first version
was 17 % slower for the buck converter (245 ns); a path for a circuit that is one part
without elements that iterate brought it to the numbers above.

Looked at again in M5 (15 runs in turn on one P core, median): the buck converter took 207 ns
per step before the division, 215 ns after it and takes 168 ns now. Half of the loss was a
check of whether the circuit is divided, made for every current inside the loops that collect
the outputs, the measured quantities and the diode currents; it is now made once per row.
The other 1.4 % could not be given to a place: builds whose solver does the same work differ
by 2 to 3.5 ns with where the compiler puts and inlines the functions. Two vectors that were
allocated at every grid point (since before the division) are now kept, which takes 43 ns off
a step of a circuit with diodes: `buck` and `rectifier` (dense) take 0.144 and 0.143 µs,
`rlc` 0.100 µs and `rl_breaker` 0.140 µs (1 to 1.5 % above the build before the division,
within what one measurement moves). The rings and the divided networks are within 1.4 %.
The tables above this section still hold the numbers measured before this change. While
other builds run on the machine, the median of one build moves by a few ns even on a fixed
core: compare builds in turn, ten times or more, when the machine is quiet.

The thyristor (M11) changed the code that decides the states of diodes and controlled
switches and the start of a run. `openkeito run` of 0.13.0 and of the build with the
thyristor, in turn, 7 rounds on one P core, best run time without the output:

| Example | 0.13.0 | With the thyristor | Change |
|---|---|---|---|
| `buck` | 3.008 ms | 3.008 ms | 0.0 % |
| `buck_interpolated` | 1.458 ms | 1.453 ms | −0.3 % |
| `rectifier` | 14.09 ms | 14.27 ms | +1.3 % |
| `rlc` | 0.905 ms | 0.901 ms | −0.5 % |
| `rl_breaker` | 1.049 ms | 1.052 ms | +0.3 % |
| `line_areas` | 4.506 ms | 4.534 ms | +0.6 % |
| `machine_avr_governor` | 58.53 ms | 58.63 ms | +0.2 % |
| `converter` | 4.535 ms | 4.570 ms | +0.8 % |
| `saturable_reactor` | 0.233 ms | 0.233 ms | −0.1 % |
| `three_phase_fault` | 12.27 ms | 12.27 ms | 0.0 % |
| `transition_three_times` | 287.9 ms | 292.0 ms | +1.4 % |

The rows and events of the 23 examples are those of 0.13.0 to the byte.

The dependent sources (issue #68) added element types, checks of validation and, for models
of format `"0.10"`, a default of `"switching"`; a model without them goes through the same
solver code. `openkeito run` of 0.15.0 and of the build with the dependent sources, in turn,
7 rounds on one P core, best run time without the output (2026-11-27):

| Example | 0.15.0 | With the dependent sources | Change |
|---|---|---|---|
| `buck` | 3.021 ms | 3.024 ms | +0.1 % |
| `buck_interpolated` | 1.497 ms | 1.501 ms | +0.3 % |
| `rectifier` | 14.21 ms | 14.16 ms | −0.3 % |
| `rlc` | 0.898 ms | 0.900 ms | +0.3 % |
| `rl_breaker` | 1.059 ms | 1.049 ms | −1.0 % |
| `line_areas` | 4.511 ms | 4.535 ms | +0.5 % |
| `machine_avr_governor` | 58.90 ms | 59.17 ms | +0.5 % |
| `converter` | 4.595 ms | 4.604 ms | +0.2 % |
| `saturable_reactor` | 0.226 ms | 0.227 ms | +0.3 % |
| `three_phase_fault` | 12.41 ms | 12.40 ms | −0.1 % |
| `transition_three_times` | 294.1 ms | 293.1 ms | −0.3 % |

The rows and events of the 24 examples of 0.15.0 (57 CSV files) and their `validate`
documents are those of 0.15.0 to the byte.

0.24.1 solves the row of t = 0 a second time
([numerical-method.md](numerical-method.md#start-of-the-run)). This adds operations at the start of
every run and none to the steps after it. Times of 0.24.0 and of the solver of 0.24.1 in turn, on
another machine than above: one core of an AMD Ryzen 7 PRO 4750G, Windows, with a load of about 10 %
from other processes (2026-12-09). Medians of 62 pairs of runs, `timing.run_s` (without reading the
model). The last column is the spread of 0.24.0 against itself; a smaller change is not a finding.

| Case | 0.24.0 | 0.24.1 | Change | Spread |
|---|---|---|---|---|
| Dc link between two reactors, 1 step | 0.158 ms | 0.168 ms | +0.011 ms | 0.008 ms |
| Ring of 100 buses, pi lines, 1 step | 2.307 ms | 4.065 ms | +1.711 ms | 0.107 ms |
| Ring of 400 buses, pi lines, 1 step | 8.964 ms | 15.03 ms | +6.06 ms | 0.32 ms |
| Ring of 100 buses divided at its lines, 1 step | 1.730 ms | 2.060 ms | +0.351 ms | 0.053 ms |
| Dc link between two reactors, 200 000 steps | 69.42 ms | 71.12 ms | +1.73 ms (2.4 %) | 0.19 ms |
| Ring of 10 buses, pi lines, 20 000 steps | 67.74 ms | 67.49 ms | −0.28 ms | 0.36 ms |
| Ring of 100 buses, pi lines, 20 000 steps | 632.8 ms | 638.1 ms | +5.1 ms | 9.1 ms |
| Ring of 400 buses, pi lines, 5000 steps | 747.6 ms | 757.5 ms | +9.6 ms (1.3 %) | 5.2 ms |
| Ring of 100 buses divided at its lines, 20 000 steps | 1134 ms | 1174 ms | +38.9 ms (3.5 %) | 5.4 ms |
| `rlc` | 11.95 ms | 11.98 ms | +0.01 ms | 0.12 ms |
| `machine_avr_governor` | 142.8 ms | 147.0 ms | +4.3 ms (3.0 %) | 0.6 ms |
| `data_center` | 71.03 ms | 71.13 ms | +0.20 ms | 0.48 ms |
| `electrolyzer` | 120.6 ms | 121.0 ms | +0.2 ms | 1.2 ms |
| `two_level_bridge` | 189.5 ms | 189.8 ms | +0.4 ms | 1.4 ms |

Four of the ten long runs take 1.3 to 3.5 % longer. In the divided ring and the dc link the start
explains only 0.35 ms and 0.01 ms of that. In the divided ring the rest came from `PartRun::stage`,
which 0.24.1 no longer inlined into the loop of the steps (see 0.24.2 below). The rows and events
of the 41 examples and the three device models of 0.24.0 (104 CSV files) are those of 0.24.0 to the
byte.

0.24.2 reads the delayed values of `bergeron_line` and `frequency_dependent_line` with a cubic
through four steps (#161), which costs time in every model with such lines, and marks
`PartRun::stage` `#[inline(always)]` again (#163). Times of 0.24.1, of 0.24.2 without the inlining
and of 0.24.2, in turn, on one P core of the machine above (mask `0x400`, a load below 5 %,
2026-12-09), `timing.run_s`, medians of 31 pairs for the ring and of 15 rounds for the examples:

| Case | 0.24.1 | 0.24.2 without inlining | 0.24.2 |
|---|---|---|---|
| Ring of 100 buses divided at its `bergeron_line`s, 20 000 steps | 528.2 ms | 857.3 ms | 851.2 ms |
| `line_energization` | 4.74 ms | 5.16 ms | 5.15 ms |
| `line_areas` | 20.05 ms | 22.11 ms | 21.90 ms |
| `ground_wire_line` | 10.50 ms | 11.80 ms | 11.77 ms |
| `frequency_dependent_line` | 39.77 ms | 44.99 ms | 44.51 ms |
| `gapped_arrester` | 43.00 ms | 51.13 ms | 47.10 ms |
| `lightning_waveforms` | 4.55 ms | 6.19 ms | 6.03 ms |

The inlining alone changed the divided ring by −6.8, −5.2 and −7.7 ms in three runs of 31 pairs,
against a spread of ±7.3 ms between two copies of one build; the disassembly shows `PartRun::stage`
inlined into `PartGroup::run` again. Rings of pi lines, the dc link of 200 000 steps,
`two_level_bridge` and `machine_avr_governor` showed no difference with the inlining, which
changes no output.

The cubic cost more than it needs: every stage searched the samples of four steps for every mode
and at each end, and the ring of lines without division took twice as long as with 0.24.1 (the
`advance` of a line, two stages per step, took 239 ns against 69 ns, `time_of_the_elements_of_a_ring`,
100 lines). A complete step without a mark does not change afterwards, so 0.24.2 takes the values of
both ends at the places of the regular stages once, when the step is complete, and the cubic adds
them up (114 ns); the result is the same to the bit (the 41 examples: rows, events, warnings and
the numbers of solutions). Times of 0.24.1, of 0.24.2 before this change (the tree of the version
number) and of 0.24.2, on the same core (load below 5 % before each set; 6.5 to 6.8 % during
the runs, which count for about 4 %, 2026-12-09), `timing.run_s`, medians of 31 pairs; the last
column is the widest spread of each build against itself:

| Case | 0.24.1 | before | 0.24.2 | 0.24.2 / 0.24.1 | Spread |
|---|---|---|---|---|---|
| Ring of 100 buses divided at its `bergeron_line`s, 20 000 steps | 528.8 ms | 853.5 ms | 569.4 ms | 1.077 | 6.3 ms |
| The same ring of `bergeron_line`s, not divided, 20 000 steps | 333.2 ms | 677.6 ms | 420.4 ms | 1.262 | 7.6 ms |
| `frequency_dependent_line` | 39.16 ms | 44.41 ms | 42.44 ms | 1.084 | 0.47 ms |
| `gapped_arrester` | 42.98 ms | 51.26 ms | 45.23 ms | 1.052 | 5.5 ms |
| `ground_wire_line` | 10.69 ms | 11.98 ms | 11.06 ms | 1.034 | 0.20 ms |
| `lightning_waveforms` | 4.551 ms | 6.041 ms | 4.910 ms | 1.079 | 0.10 ms |
| `line_areas` | 20.46 ms | 22.59 ms | 20.90 ms | 1.022 | 0.45 ms |
| `line_energization` | 4.828 ms | 5.240 ms | 4.989 ms | 1.033 | 0.12 ms |
| Ring of 100 buses, pi lines, 20 000 steps | 358.6 ms | 358.6 ms | 358.8 ms | 1.001 | 2.7 ms |
| Dc link between two reactors, 200 000 steps | 28.81 ms | 29.12 ms | 29.38 ms | 1.020 | 0.30 ms |
| `machine_avr_governor` | 61.80 ms | 61.74 ms | 61.64 ms | 0.997 | 0.97 ms |
| `two_level_bridge` | 79.24 ms | 79.75 ms | 79.78 ms | 1.007 | 1.05 ms |

What remains is the work of the cubic itself: four values per stage and mode against the two of a
straight line, and the values kept at every step. The ring without division has less else to do
per line than the divided one, so the same time per line weighs more there. The dc link has no
line; its +0.26 ms [+0.08, +0.33] against the tree before is as wide as its spread.

On one core of an AMD Ryzen 9 9900X under Linux (WSL, 2026-12-10, 31 rounds, `timing.run_s`) the
ratios to 0.24.1 are larger: 1.17 and 1.19 for the divided ring (two runs), 1.32 for the ring not
divided and 1.03 to 1.11 for the six examples; the change gains 224 to 238 ms on the divided ring
there. A `frequency_dependent_line` whose end switches within every step (40 000 steps) does not
gain, because near actions the cubic searches the samples as before: 338.7 ms with 0.24.1,
373.2 ms before the change and 371.3 ms after it. On that machine the ring of pi lines, which has no
travelling-wave line, took 1.3 and 2.5 % longer after the change than before it (two runs, beyond
the spread of 1.2 to 2.9 ms), 0.5 and 1.6 % longer than with 0.24.1; the change does not touch its
code, and the cause (perhaps where the code lies in the executable) is not known. The dc link,
`two_level_bridge` and `machine_avr_governor` showed no difference there.

### The examination of every factorization (issue #2)

Every factorization of a run is examined for a solution that rounding errors alone fix (E208,
[numerical-method.md](numerical-method.md#solutions-that-rounding-alone-fixes)): the dense LU
keeps the largest value written into every row while the elements write, and a pass over the
pivots compares them with it; only a pivot below 1e-6 of it starts the estimate of the
componentwise condition. `openkeito run` of 0.29.0 and of the build with the examination, in
turn, 9 rounds on one P core (2026-12-12), best `timing.run_s` without the output; the rings
are those of `tests/benchmark.rs` (`ring`, sparse, 50 µs, 1 s up to 30 buses, 0.5 s at 100 and
0.2 s at 300):

| Model | Factorizations | 0.29.0 | With the examination | Change | Factorization (ms), before / after |
|---|---|---|---|---|---|
| ring of 3 buses | 8 | 15.03 ms | 15.07 ms | +0.3 % | 0.182 / 0.192 |
| ring of 30 buses | 8 | 110.6 ms | 113.9 ms | +3.0 % | 0.914 / 0.865 |
| ring of 100 buses | 8 | 210.3 ms | 214.7 ms | +2.1 % | 2.603 / 2.520 |
| ring of 300 buses | 8 | 259.8 ms | 264.7 ms | +1.9 % | 7.135 / 7.593 |
| `two_level_bridge` | 12 694 | 36.48 ms | 36.68 ms | +0.5 % | 6.460 / 6.958 |
| `buck_interpolated` | 1 801 | 1.610 ms | 1.623 ms | +0.8 % | 0.409 / 0.438 |
| `rectifier` | 34 | 14.81 ms | 14.85 ms | +0.2 % | 0.020 / 0.023 |
| `converter` | 4 | 4.652 ms | 4.720 ms | +1.5 % | 0.040 / 0.043 |
| `thyristor_rectifier` | 212 | 3.487 ms | 3.536 ms | +1.4 % | 0.168 / 0.176 |
| `buck` | 812 | 3.246 ms | 3.239 ms | −0.2 % | 0.189 / 0.205 |
| `rlc` | 3 | 1.003 ms | 1.009 ms | +0.6 % | 0.006 / 0.005 |
| `rl_breaker` | 5 | 1.141 ms | 1.169 ms | +2.4 % | 0.008 / 0.007 |
| `three_phase_fault` | 6 | 11.82 ms | 12.25 ms | +3.7 % | 0.147 / 0.226 |

The work the examination adds is in the factorizations: about 40 ns each in `two_level_bridge`
(13 unknowns, +0.50 ms over 12 694) and 16 ns in `buck_interpolated`. The first build kept the
largest values in a vector allocated for every factorization and divided every pivot by it; it
took 67 and 41 ns, and 5.8 % longer for `buck_interpolated`. A buffer of the thread and a
product in place of the division gave the numbers above. `three_phase_fault` goes beyond the pivots
five times (its phasor solution, its second solution at `t = 0+` and three factorizations of its
steps; all unique): +0.08 ms.

The rings take 1.9 to 3.0 % longer in solutions (8 factorizations), and other models move by up to
4 % in either direction from build to build, where the examination adds nothing to a step. That is
where the code lies in the executable: the same comparison with both builds made with one
codegen unit (`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`, 7 rounds) gave the rings +0.3, +1.0, +0.5
and +1.1 %, and `buck` −0.4 % but `rlc` +4.0 %. Two copies of the build of 0.29.0 differ by up to
1.7 % (5 rounds) in the same measurement. The rule of the project (5 %) holds.

After two later changes (a margin of 10 on the estimate of step 2, and a wider `t = 0+`
where its second solution is singular at the default interval), the same measurement (9 rounds,
2026-12-12) gave +0.1 % (`two_level_bridge`) to +4.8 % (`three_phase_fault`), the rings +1.6 to
+4.5 %; the time of the factorizations is that of the table above (0.222 ms for
`three_phase_fault`), and what moved is the time of the solutions again.

### The bounds of step 3 (issue #27)

Step 3 of the examination multiplies three vectors from the second iteration on
([numerical-method.md](numerical-method.md#solutions-that-rounding-alone-fixes)) and stops as
soon as its bounds decide, where it used to run its 300 iterations (12 with |A⁻¹| not in memory)
out whenever a matrix was reducible. `openkeito run` of 0.33.1 and of the build with the bounds,
5 rounds in turn on Windows 11 (Core Ultra 9 285K, release build, not pinned to a core), the least
`run` time of the whole command. A circuit that step 3 settles in the first iteration, where the
second and third vector are not formed, is where it was; a reducible one, whose |A⁻¹| E has a
dependent source reading the network (a cancelled node fed by a ladder of grounded resistors
through a `vccs`, E208 in both), is settled in two:

| Circuit | Unknowns | 0.33.1 | With the bounds | Ratio |
|---|---|---|---|---|
| chain of 2,500 and of 5,000 stages, sound or E208, settled in one iteration | 2,502 / 5,002 | 0.08 to 0.43 s | the same | 0.988 to 1.014 |
| reducible, \|A⁻¹\| in memory | 1,001 | 3.5 s | 0.042 s | 0.012 |
| reducible, \|A⁻¹\| in memory | 1,901 | 9.5 to 9.8 s | 0.098 s | 0.010 |
| reducible, \|A⁻¹\| solved at every iteration | 2,503 | 0.63 s | 0.17 s | 0.27 |
| reducible, \|A⁻¹\| solved at every iteration | 5,003 | 2.5 s | 0.55 s | 0.22 |

A dense solver forms |A⁻¹| whatever the size of the set (its matrix is in memory anyway): a
reducible set of 2,502 unknowns with `"linear_solver": "dense"` took 12.9 s for every one of the
iterations where the columns were solved again. The examination of a circuit that step 1 passes,
the usual one, does not change.

## Phase-domain line (issue #117)

Time per step of a `phase_domain_line` of 6 conductors (an untransposed double circuit of
200 km fitted by a prototype of the line: Yc of 18 poles, 4 groups of 10 poles, a passivity
correction of 2 poles), 1 V behind 300 Ω at one conductor, 1 kΩ at every far end, h = 1 µs,
200 000 steps, a row every 100 steps; the same circuit with a `bergeron_line` of 6 conductors
for comparison. Measured on an AMD Ryzen 9 9900X under WSL (Ubuntu), not pinned to a core,
median of 5 runs of `openkeito run` (`timing.run_s` of the summary over the steps), 2026-12-10.
"With currents": the 12 currents of the line are outputs as well.

| Line | 2S-DIRK (µs per step) | Trapezoidal (µs per step) |
|---|---|---|
| `phase_domain_line`, 6 conductors | 9.22 | 4.64 |
| the same, with currents | 11.1 | 6.56 |
| `bergeron_line`, 6 conductors | 0.595 | 0.322 |

An earlier version of the line took 9.75 and 4.94 µs, and 17.8 and 12.9 µs with
currents: each column of the currents computed the whole end again (the conductance matrices
from every pole, all rows, and what the end receives through every group). Now the
conductance matrices are kept for each coefficient of a stage, a column computes its own row,
and what the end receives is computed once per stage; the rows are the same to the bit.

## WebAssembly (M5)

`openkeito-wasm` (wasm32-unknown-unknown, one thread) under Node 24 against the native
build on the same core; time per step without the output, minimum of 15 runs, µs:

| Example | Unknowns | Native | wasm | Ratio |
|---|---|---|---|---|
| `rlc` | 4 | 0.107 | 0.160 | 1.49 |
| `buck_pi` | 4 | 0.183 | 0.276 | 1.51 |
| `rectifier` | 4 | 0.205 | 0.304 | 1.48 |
| `machine_avr_governor` | 9 | 1.056 | 1.318 | 1.25 |
| `line_areas` | 25 | 1.058 | 1.511 | 1.43 |
| `three_phase_fault` | 29 | 0.888 | 1.609 | 1.81 |

The module is 3.22 MB (2.38 MB after `wasm-opt -O3`, 0.73 MB with gzip). Reading the clock
is a call into JavaScript; a run reads it twice per output row, which is about a fifth of
the whole time of a light model that writes every step.

## Transitions of converted networks, 1 s (M4)

pandapower's case9, case39 and case118 converted by `openkeito.pandapower` in three ways:
with sources (generators as sources, static generators as current injections), with
machines (every generator a `synchronous_machine` with the excitation system and governor
of `openkeito.transition.add_machine_controls`), and with machines and converters (3, 4 and
12 static generators at the largest loads as `grid_following_converter`). Each is run for
1 s in three states: steady as converted; the model of a transition before its change (the
same network with the switches of the load parts and the controlled source of the grid);
and during a change that lasts the whole second (loads from 0.95 to 1.0 of their power in
four parts, generator set points with them, converter powers halved, the grid's internal
voltage moving). 2S-DIRK, bus voltages and the signals of machines and converters recorded
every millisecond, `openkeito run` (release build of 0.4.1 plus M4) pinned to one fast core
(`cmd /c start /b /wait /affinity 400 ...`); best `run_s` of 3 runs, which differ by 1 to
4 % (one run of 9 by more). Date: 2026-11-22.

| Network | Model | Machines | Converters | Unknowns | Control blocks | Unknowns of the transition model | Switches |
|---|---|---|---|---|---|---|---|
| case9 | sources | 0 | 0 | 45 | 0 | 117 | 36 |
| case9 | machines | 2 | 0 | 33 | 50 | 105 | 36 |
| case9 | machines and converters | 2 | 3 | 51 | 50 | 123 | 36 |
| case39 | sources | 0 | 0 | 276 | 0 | 780 | 252 |
| case39 | machines | 9 | 0 | 222 | 225 | 726 | 252 |
| case39 | machines and converters | 9 | 4 | 246 | 225 | 750 | 252 |
| case118 | sources | 0 | 0 | 795 | 0 | 3171 | 1188 |
| case118 | machines | 53 | 0 | 477 | 1325 | 2853 | 1188 |
| case118 | machines and converters | 53 | 12 | 549 | 1325 | 2925 | 1188 |

(The control blocks of the converters are inside the component and not counted.)

Time for 1 s at 50 µs (2·10^4 steps):

| Network | Model | Steady, as converted | Transition model, before the change | During the change | Per step, during | Further solutions per step, during (before issue #21) |
|---|---|---|---|---|---|---|
| case9 | sources | 0.031 s | 0.055 s | 0.056 s | 2.8 µs | 0 |
| case9 | machines | 0.046 s | 0.071 s | 0.102 s | 5.1 µs | 1.67 |
| case9 | machines and converters | 0.071 s | 0.100 s | 0.135 s | 6.8 µs | 1.68 |
| case39 | sources | 0.193 s | 0.361 s | 0.361 s | 18.0 µs | 0 |
| case39 | machines | 0.280 s | 0.451 s | 0.646 s | 32.3 µs | 1.68 |
| case39 | machines and converters | 0.296 s | 0.474 s | 0.682 s | 34.1 µs | 1.69 |
| case118 | sources | 0.807 s | 1.488 s | 1.516 s | 75.8 µs | 0 |
| case118 | machines | 1.173 s | 1.923 s | 2.890 s | 144.5 µs | 1.76 |
| case118 | machines and converters | 1.272 s | 2.016 s | 2.923 s | 146.1 µs | 1.77 |

Other time steps (steady as converted / during the change):

| Network | Model | 100 µs | 50 µs | 20 µs |
|---|---|---|---|---|
| case9 | sources | 0.019 / 0.031 s | 0.031 / 0.056 s | 0.068 / 0.129 s |
| case9 | machines | 0.026 / 0.056 s | 0.046 / 0.102 s | 0.101 / 0.170 s |
| case9 | machines and converters | 0.042 / 0.074 s | 0.071 / 0.135 s | 0.163 / 0.239 s |
| case39 | sources | 0.112 / 0.199 s | 0.193 / 0.361 s | 0.438 / 0.878 s |
| case39 | machines | 0.148 / 0.357 s | 0.280 / 0.646 s | 0.589 / 1.440 s |
| case39 | machines and converters | 0.166 / 0.376 s | 0.296 / 0.682 s | 0.692 / 1.522 s |
| case118 | sources | 0.460 / 0.821 s | 0.807 / 1.516 s | 1.916 / 3.652 s |
| case118 | machines | 0.726 / 1.530 s | 1.173 / 2.890 s | 2.911 / 6.637 s |
| case118 | machines and converters | 0.787 / 1.605 s | 1.272 / 2.923 s | 2.982 / 6.866 s |

Parts of a load change (`load_steps`), during the change at 50 µs:

| Network | Model | 4 parts: unknowns, time | 1 part: unknowns, time |
|---|---|---|---|
| case39 | machines | 726, 0.646 s | 348, 0.383 s |
| case39 | machines and converters | 750, 0.682 s | 372, 0.425 s |
| case118 | machines | 2853, 2.890 s | 1071, 2.041 s |
| case118 | machines and converters | 2925, 2.923 s | 1143, 1.870 s |

Output (machines and converters, steady, 50 µs):

| Network | Outputs | Every 20th step: rows, `result.csv`, time of the output | Every step: rows, `result.csv`, time of the output | Whole run: every 20th / every step |
|---|---|---|---|---|
| case9 | 37 | 1001, 1.2 MB, 0.010 s | 20 001, 24 MB, 0.19 s | 0.071 / 0.254 s |
| case39 | 114 | 1001, 4.1 MB, 0.035 s | 20 001, 82 MB, 0.63 s | 0.296 / 0.900 s |
| case118 | 497 | 1001, 15.5 MB, 0.116 s | 20 001, 310 MB, 2.34 s | 1.272 / 3.553 s |

- The time is in the steps: factorizations take under 0.01 s of any of these runs (3 to 8
  per run; a change switches the load parts at 4 instants).
- The switches of the load parts are the larger part of the unknowns of a transition model
  (6 per part and load: three nodes and three switch currents). They are leaves of the
  matrix and cost less than their number says: 4 to 6 times the unknowns of case118 take 1.6 to
  1.9 times the time. With one part per load the change of case118 takes 0.64 to 0.71 of the
  time.
- A machine is solved again within a stage while its operating point moves: 1.7 further
  solutions per step during a change, against 0.003 to 0.08 in the steady state. This is what
  made a change 1.35 to 1.5 times as slow as the same model before it. Since issue #21 the first
  guess of a machine is better and a change needs 0.13 to 0.78 further solutions per step
  ([Order of the first guess of a machine](#order-of-the-first-guess-of-a-machine-issue-21));
  the times of the table were taken before that, with the further solutions of the last
  column.
- The time per step depends little on the step: 20 µs takes 1.7 to 2.5 times as long as
  50 µs for 2.5 times the steps (the machines need fewer further solutions at a smaller
  step), 100 µs 0.53 to 0.62 times.
- Per bus and second of a change at 50 µs with machines and converters: 15 ms (case9),
  17.5 ms (case39), 24.8 ms (case118, which has a machine at 53 of its 118 buses).
- Writing every step into `result.csv` takes longer than the computation (66 to 74 % of the
  run). A transition records every 20th step by default.
- This machine has 8 fast and 16 slow cores. The same run (case39, machines and converters,
  during the change) takes 0.68 to 0.71 s on each fast core and 0.97 to 0.99 s on each slow
  one (1.43 times). Runs are independent, so 24 transitions run at once: 8 at the times
  above and 16 at 1.43 times them.
- A transition through three times in one run (case39 with three converters, one
  measurement in M5): the load parts of every level make the model larger, 1248 unknowns
  against 744 for two times, and 1 s takes 1.28 s against 0.68 s. With `load_steps` = 1 it
  takes 0.61 s.
- Accuracy of the same kind of runs:
  [numerical-method.md](numerical-method.md#from-one-power-flow-to-the-next) (start 1e-10 pu
  from the power flow; end 1e-5 pu from the next one at 50 µs).

## Three-phase PWM inverters at large steps (M11)

One second of the two-level PWM inverter of
[numerical-method.md](numerical-method.md#a-three-phase-pwm-inverter-at-large-steps)
(12 two-state elements, carrier 2450 Hz, modulation fixed, 2S-DIRK; test
`table_of_the_errors_of_a_pwm_inverter_against_fine_steps` of `tests/pwm_inverter.rs`, one
P core, 0.06 s simulated with a row every µs, one run each; the time includes the rows):

| h | Within the step, no dead time | Dead time 2 µs | At grid points, no dead time |
|---|---|---|---|
| 1 µs | 0.94 s | 1.11 s | 0.64 s |
| 5 µs | 0.38 s | 0.52 s | 0.22 s |
| 10 µs | 0.31 s | 0.44 s | 0.16 s |
| 20 µs | 0.27 s | 0.42 s | 0.13 s |
| 25 µs | 0.26 s | 0.38 s | 0.12 s |

From 10 µs on the time hardly falls with a larger step: the 2741 events of 60 ms (each a placed
instant with its factorization and trial solution) cost the same at every step. A dead time
shorter than the step adds one instant per edge. Previewing the vertices of the carrier
within a step (0.15.0, which finds the pulses narrower than 25 µs) leaves these times as
they were: at 25 µs 0.253 and 0.388 s before, 0.261 and 0.387 s after (one run each).

## Eight PWM inverters on lines, before parallel switching steps (M11, issue #51)

Eight of these inverters (modulation fixed, carriers shifted by 45° from one to the next),
each with a load of 3.2 Ω and 1 mH per phase on its bus, the buses joined into a ring by
50 km `bergeron_line` (travel time 169 µs), and a 400 V source on the first bus: 86
unknowns, 96 two-state elements, about 21 800 switching events in 60 ms. Test
`pwm_inverters_per_step` of `benchmark.rs`, pinned to the 8 P cores (mask `C03C03`), best of
3 rounds, time per step without the output; "by parts" is the share of the steps whose
parts were solved each on its own (side by side on the threads), every other step is solved
stage by stage over the whole circuit:

| Switching | h | Partitioning (parts, largest) | 1 thread | 2 | 4 | 8 | Steps by parts | Split steps |
|---|---|---|---|---|---|---|---|---|
| `interpolated` | 10 µs | `off` (1, 86) | 80.3 µs | — | — | — | — | 73.6 % |
| | | `auto` (2, 56) | 84.1 µs | 84.5 µs | — | — | 0 % | 73.6 % |
| | | `every_line` (8, 16) | 58.6 µs | 59.0 µs | 58.9 µs | 63.5 µs | 0 % | 73.6 % |
| `interpolated` | 20 µs | `off` (1, 86) | 153 µs | — | — | — | — | 93.7 % |
| | | `every_line` (8, 16) | 110 µs | 110 µs | 110 µs | 110 µs | 0 % | 93.7 % |
| `grid` | 10 µs | `off` (1, 86) | 24.7 µs | — | — | — | — | 0 % |
| | | `every_line` (8, 16) | 10.3 µs | 11.3 µs | 11.5 µs | 11.5 µs | 27.0 % | 0 % |
| `grid` | 20 µs | `off` (1, 86) | 31.4 µs | — | — | — | — | 0 % |
| | | `every_line` (8, 16) | 13.5 µs | 13.9 µs | 14.0 µs | 14.1 µs | 7.1 % | 0 % |

(`auto` keeps four inverters together, up to 48 named nodes, and so has two parts; at 20 µs
it takes 155 µs with 1 or 2 threads.) The rows are the same, to the last bit, for every
number of threads.

- With `interpolated`, **no step** is solved by parts: every step looks for the zero
  crossings of the diodes, and a step that does is solved stage by stage over the whole
  circuit, even when nothing switches in it. Threads therefore bring nothing (8 threads are
  slower than 1 by the cost of waking them). Dividing at every line still pays on one
  thread (58.6 against 80.3 µs at 10 µs, 110 against 153 µs at 20 µs): an action
  factorizes only the matrix of its part, of 16 unknowns.
- With `grid`, a step with an action at its start is solved whole too; with 8 inverters
  nearly every grid point has one, and only 27 % (10 µs) or 7 % (20 µs) of the steps are
  solved by parts. Threads do not help there either.
- What issue #51 would change: each part placing its own instants and looking for its own
  zero crossings, so that a step is solved by parts unless a part itself acts. Here each
  part has about 1/8 of the events. Measured here is only the present state; the speed-up
  of #51 has not been measured.

## Switching steps solved part by part (M13 stage 2, issue #51)

Every part now takes its own switching actions and instants
([numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)),
one part after the other on one thread. `scripts/switching_by_parts.py` runs a model with
`openkeito run --threads 1` three ways in turn: part by part (the default), with the steps
with actions solved over the whole circuit (the variable `OPENKEITO_WHOLE_SWITCHING`), and
with an older `openkeito` as it is (`--baseline`, here 0.22.0); it keeps the best time per
step of each and the share of the steps that have actions, with their share of the time
by parts (`timing.action_steps_s`: what solving those parts side by side could shorten). Test
`switching_by_parts_per_step` of `benchmark.rs` does the first two in the process, and
`write_switching_models` writes the models below for the script.

**Numbers.** Measured on 2026-12-06 with the release build of the development version after 0.22.0
(both report 0.22.0) against that of 0.22.0, pinned to one P core of an idle machine (3 to 4 % CPU load before, 7 % during the
runs including the measured core itself), `openkeito run --threads 1`, time per step =
(run time − output time) / steps. Each case was run 5 times; in every round the four
configurations (by parts, over the whole circuit, `partitioning: off`, 0.22.0) ran in
turn, in a different order each round. The table gives the median of the 5 runs, and the
range of the ratio from the worst (smallest over the whole / largest by parts) to the best
pair. Between the smallest and the largest of the 5 runs, by parts and over the whole moved
by 0.1 to 2.7 % (one case 6.7 %), `off` and 0.22.0 by up to 4.5 and 6.3 %.

- 8 PWM inverters on lines (above), 60 ms (6000 steps at 10 µs, 3000 at 20 µs).
- Ring of 1000 buses with 10 km Bergeron lines, `interpolated`, 10 µs, a fault whose phases
  open at current zeros (so that every step looks for crossings), 0.2 s (20 000 steps).
- IEEE 39-bus system converted from the pandapower case39 with the generators as
  synchronous machines (`generators="machine"`), its 34 pi lines replaced by Bergeron
  lines of the same constants, a three-phase fault at one bus from 0.05 to 0.15 s opening
  at current zeros, `interpolated`, 10 µs, 0.2 s.

| Model | Partitioning (parts) | Steps with actions | By parts (µs/step) | Over the whole | Whole / by parts [range] | 0.22.0 / by parts | `off` / by parts |
|---|---|---|---|---|---|---|---|
| 8 inverters, `interpolated`, 10 µs | `every_line` (8) | 100 % | 32.40 | 63.54 | **1.96** [1.95–1.97] | 1.97 | 2.66 |
| | `auto` (2) | 100 % | 67.41 | 88.42 | 1.31 [1.31–1.33] | 1.30 | 1.27 |
| 8 inverters, `interpolated`, 20 µs | `every_line` (8) | 100 % | 55.83 | 116.96 | **2.09** [2.07–2.11] | 2.08 | 2.88 |
| | `auto` (2) | 100 % | 120.51 | 163.93 | 1.36 [1.34–1.38] | 1.36 | 1.34 |
| 8 inverters, `grid`, 10 µs | `every_line` (8) | 73.5 % | 10.27 | 10.83 | 1.06 [1.05–1.07] | 1.09 | 2.56 |
| | `auto` (2) | 73.2 % | 23.85 | 23.47 | 0.98 [0.97–1.01] | 0.98 | 1.11 |
| 8 inverters, `grid`, 20 µs | `every_line` (8) | 93.5 % | 13.98 | 14.35 | 1.03 [1.01–1.09] | 1.09 | 2.44 |
| | `auto` (2) | 93.0 % | 33.24 | 33.22 | 1.00 [1.00–1.03] | 1.01 | 1.03 |
| ring of 1000 buses | `auto` (70) | 100 % | 261.45 | 320.56 | 1.23 [1.22–1.24] | 1.24 | 1.12 |
| | `every_line` (1000) | 100 % | 509.55 | 350.75 | 0.69 [0.68–0.70] | 0.69 | 0.58 |
| IEEE 39-bus system | `auto` (4) | 100 % | 15.96 | 15.33 | 0.96 [0.95–0.97] | 0.96 | 0.92 |
| | `every_line` (27) | 100 % | 20.16 | 15.43 | 0.77 [0.75–0.78] | 0.75 | 0.74 |

Over the whole circuit, the program gives the rows of 0.22.0 to the last bit in all cases.
Its time was within 2 % of that of 0.22.0, except `grid` with `every_line`, where 0.22.0
took 4 to 7 % longer in these runs (11.23 against 10.83 µs at 10 µs, 15.29 against 14.35 µs
at 20 µs; hence 1.09 against 1.06 and 1.03 in the table). Fresh builds of the two, run alone
in turn on the same idle machine (9 rounds each, same day), took the same time: 11.16 and
11.16 µs at 10 µs, 15.03 and 15.03 µs at 20 µs, and 317.9 against 314.6 µs for the ring with
`auto`. That difference is therefore one between two builds, not between the programs. Test `switching_by_parts_per_step` of
`benchmark.rs` (in the process, best of 5, same day) gives ratios within 1.5 % of these for
`every_line` and the ring (for example 1.93 and 2.10 for the inverters at 10 and 20 µs), and
2 to 4 % apart for the inverters with `auto` (1.35 against 1.31 for `interpolated` at
10 µs).

- With `interpolated` the gain comes from the parts that no longer split their steps at the
  instants of the others: every part factorizes and solves only its own instants (here
  about 1/8 of them), and every step of these models has actions somewhere. With `grid` an
  action at a grid point already factorized only its part, and the parts now skip only the
  trial solutions and the stage-by-stage solution over the circuit: 1.0 to 1.06. Dividing
  the inverters into two parts (`auto`) leaves four inverters in each, and the gain drops to
  1.3.
- The IEEE 39-bus system switches only at the fault and at its clearing. None of its steps
  is solved as a step without actions (the 100 %), but the parts have almost no instants of
  their own to split at, so they gain nothing and pay the fixed cost below.
- A line between parts that are solved apart keeps a history per end, and its ends are
  advanced each on its own, and every part handles its own grid point in every step. In a
  step in which nothing switches, that costs a fixed amount per part and per line between
  parts, so it depends on how many parts there are and how small: 3 to 7 % for three parts
  of about 50 unknowns (the ring of 30 buses of `bergeron_ring_per_step`, `grid`: 5.9 to
  6.3 µs against 5.7 to 5.8 µs over the whole circuit), about 40 % for parts of one bus (a
  ring of 200 buses with `every_line`, `grid`, a fault only: 63.4 against 44.8 µs; 0.22.0
  46.6 µs), and with parts as small as that in every step it costs more than the parts
  save (the ring of 1000 buses with `every_line` above). `auto` keeps parts of up to 48
  named nodes together and meets this less (the ring of 1000 buses: 1.23). A line within a
  part, and every line of a circuit that is one part, take the time they took before
  (10 buses: 1.83 against 1.85 µs).
- Rows by parts against over the whole circuit: the same to the last bit for the ring; up
  to 7.1e-6 (relative, largest) for the IEEE 39-bus system; for the inverters up to 2.4e-3 to
  8.5e-3 in the inverter currents (in the voltage of the bus they feed, which carries the PWM
  ripple, 0.24 to 0.44), which is the error of the time step: against the undivided run at
  1 µs (`interpolated`, 20 ms), the inverter currents differ by 1.1e-3 to 1.3e-3 of their
  largest value by parts, against 0.8e-3 to 1.2e-3 over the whole (8.5e-3 against 5.3e-3
  for the farthest inverter). The run over the whole circuit splits every part at the
  instants of all eight inverters, about 4.6 parts per step, which makes it the more
  accurate of the two at 10 µs; at 2 µs the two are within 5 to 20 % of each other
  (6.5e-4 against 5.8e-4), and at 1 µs 2e-5 to 9e-5 apart. With `grid` both are within 1 %
  (currents) of each other against the reference.
- Only the 8 inverters with `interpolated` and `every_line` reach a factor of 2, and only at
  20 µs. The parts of these steps are now also solved side by side on threads (next
  section); dividing a circuit at chosen branches with an approximation (an artificial
  line) is not done.

## Switching steps solved part by part on threads (issue #51)

With `simulation.threads` above 1 (or `"auto"`), the parts of a step with switching actions
go to the threads too, each part with its grid point and the rest of its step in one task,
the parts in one group per thread balanced by their size, each group always on the same
thread ([numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
Test `parallel_switching_per_step` of `benchmark.rs` runs a model on exactly 1, 2, 4 and 8
threads (`Simulator::use_threads`) in turn, 5 rounds, the process pinned to the 8 P cores
of a Core Ultra 9 285K (mask `C03C03`; 16 and 24 threads on all 24 cores, mask `FFFFFF`, 3
rounds), and checks that the rows, the events and the counts of every number of threads
are those of one thread to the last bit. Median time per step without the output, in µs,
on an idle machine (1 to 12 % CPU load):

| Model | Partitioning (parts) | 1 thread | 2 | 4 | 8 | 16 | 24 |
|---|---|---|---|---|---|---|---|
| 8 inverters, `interpolated`, 10 µs | `every_line` (8) | 32.4 | 29.1 | 24.8 | 20.5 | — | — |
| 8 inverters, `interpolated`, 20 µs | `every_line` (8) | 55.6 | 44.3 | 35.8 | **27.2** | — | — |
| | `auto` (2), 10 µs | 64.7 | 52.6 | 52.5 | 52.9 | — | — |
| 8 inverters, `grid`, 10 µs | `every_line` (8) | 11.9 | 16.3 | 14.7 | 13.5 | — | — |
| ring of 1000 buses | `auto` (70) | 306.5 | 197.4 | 125.3 | **81.5** | 77.2 | 71.4 |
| IEEE 39-bus system | `auto` (4) | 17.2 | 14.5 | 12.5 | 12.5 | — | — |
| | `every_line` (27) | 21.7 | 31.0 | 25.2 | 23.3 | 26.7 | 29.7 |
| `examples/line_areas.json` | 3 parts | 1.23 | 2.65 | 3.21 | 3.10 | — | — |

(The number of threads is at most the number of parts: 8 for the inverters with
`every_line`, 2 with `auto`, 4 for the IEEE system with `auto`, 3 for `line_areas`.)

- Eight threads make the ring of 1000 buses 3.8 times faster (4.3 with 24 threads on all
  cores, against one thread at 309.0 µs in that run) and the eight inverters at 20 µs 2.0
  times (1.6 at 10 µs). Where the parts are small (the IEEE system divided at every line)
  or a step has little to do in each part (`grid`, `line_areas`), handing the parts over and
  back costs more than the threads save.
- These gains depend on the machine. On a Ryzen 9 9900X under WSL, with 8 physical cores
  spread over its two core complexes, the same test gave 0.530 and 0.539 of one thread for
  the inverters at 20 µs and 0.356 and 0.354 for the ring of 1000 buses.
- Against the version before (handing every part over on its own, first for its grid point
  and then for the rest of its step, on whichever thread took it): 98.8 µs at 8 threads for
  the ring and 32.5 µs for the inverters at 20 µs. Summed over the parts, their work grew
  on eight threads by 43 % (inverters) and 56 % (ring) over the same work on one thread;
  with each part on the same thread and the data of the parts written side by side on cache
  lines of their own, by 30 to 35 % and 17 to 23 %. A faster allocator (mimalloc in place of
  the system heap, for a test) changed neither. What is left is data that crosses cores
  every step: the copies of the line ends, the control signals previewed for the end of the
  step, and the state of the parts that the thread of the time loop reads.
- What still holds the inverters back: a step waits for its slowest part, and with PWM the
  part with the most switching instants changes from step to step (about 21 µs of 55 at 20
  µs on one thread, 24 µs on eight).

Without `use_threads` the run measures how many threads its steps take (up to
`threads`; [numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
`openkeito run` on the same machine, 5 rounds, median time per step without the output in
µs; 1 and 8 threads on the 8 P cores, `"auto"` on all 24 cores; the build before is the
one before these threads (issue #51):

| Model | Before, 1 thread | 1 thread | 8 threads | `"auto"` | Threads taken (8 / `"auto"`) |
|---|---|---|---|---|---|
| 8 inverters, `interpolated`, 20 µs, `every_line` | 57.7 | 56.4 | 28.0 | 28.7 | 8 / 8 |
| 8 inverters, `interpolated`, 10 µs, `every_line` | 33.6 | 33.2 | 21.0 | 21.3 | 8 / 8 |
| 8 inverters, `interpolated`, 10 µs, `auto` | 65.4 | 66.9 | 53.7 | 53.4 | 2 / 2 |
| 8 inverters, `grid`, 10 µs, `every_line` | 11.2 | 12.0 | 12.6 | 12.6 | 1 |
| ring of 1000 buses, `auto` | 302.9 | 309.3 | 82.1 | 81.5 | 8 / 24 |
| ring of 1000 buses, `every_line` (1000 parts) | 567.7 | 650.1 | 551.4 | 587.0 | 8 / 24 |
| ring of 1000 buses, not divided | 351.5 | 358.4 | 358.3 | 361.8 | — |
| IEEE 39-bus system, `auto` | 17.9 | 18.0 | 12.7 | 12.9 | 4 / 4 |
| IEEE 39-bus system, `every_line` | 21.6 | 22.6 | 23.0 | 28.6 | 1 or 8 / 1 or 24 |
| `examples/line_areas.json` | 1.30 | 1.37 | 1.45 | 1.44 | 1 |

(The last column is the threads the steps were solved on for most of the run; `solver.threads`
reports the most that solved a step, which includes those measured.)

- The run takes the threads where they pay and keeps to one thread where they do not; the
  measurement itself costs a few per cent in short runs (64 steps per candidate at the
  start and every 16384 steps: the inverters run 3000 steps, `grid` and `line_areas`
  5000 to 6000): the inverters with `grid` 12.6 against 12.0 µs on one thread, `line_areas`
  1.45 against 1.37.
- With `"auto"` the run also uses the 16 E cores. The parts are dealt out for cores of equal
  speed, so there the measured number decides, and 64 steps can show a number of threads
  faster than it is over the run: the IEEE system at every line takes 24 threads at times
  and then runs 28.6 µs per step, against 22.6 on one thread. Give such a model a number of
  threads, or 1.
- On one thread, against the build before: 0.98 to 1.02 times the time per step for the
  inverters with `interpolated`, the ring of 1000 buses with `auto`, the IEEE system with
  `auto` and circuits that are not divided; 1.07 for the inverters with `grid`, 1.05 for the
  IEEE system with `every_line` and for `line_areas`, and 1.15 for the ring of 1000 buses
  with `every_line`. One thread solves the parts in the order of the model and reads the
  other end of a line in its own history, with no copy. A line end whose part acted at the
  grid point reads the history terms of its regular stages itself, where the two ends
  share them otherwise (the inverters with `grid` act at most grid points); the rest is a
  fixed cost per part and per line between parts, larger the smaller the parts (issue
  #127).

## Control-load breakdown and thread scaling on a divided network (M10)

Test `control_breakdown_and_threads` in `crates/openkeito-core/tests/benchmark.rs` adds
machines and controls to `blocks(5, 8, "bergeron_line", 0.3)` (5 blocks of 8 buses at
66 kV joined into a ring by 50 km `bergeron_line` links, 219 unknowns, 5 parts of up to 48
unknowns and 5 links when divided, 332 expanded control blocks). Block 0 keeps its 11 kV
`three_phase_source` behind its 100 MVA YNd11 transformer; blocks 1 to 4 replace the
source with a 100 MVA `synchronous_machine` and 15 AVR and governor control blocks each
(`one` and `f_nom` shared); every block adds a 20 MVA `grid_following_converter` at
`b{g}_4` with 16 plant-level voltage/frequency droop control blocks (including a closed Q–V
droop loop). Fault `F1` on `b2_4` runs from 0.1 s to 0.2 s (0.3 s simulated, best of 3
rounds, without output).

Control evaluation time (`control_s`) is measured with `Simulator::with_detail_timing(true)`
(or `OPENKEITO_DETAIL_TIMING=1` with `openkeito run`, which writes
`OPENKEITO_DETAIL_TIMING control_s=... solve_s=... factorize_s=... output_s=... run_s=...`
to standard error without changing `summary.json`). `Per step` is measured with detail
timing disabled (`false`).

One P core (`OPENKEITO_BENCH_SINGLE=1`, mask `400`, Date: 2026-11-25):

| Step (µs) | Partitioning | Parts (largest) | Per step (µs) | `solve_s` | `control_s` | Control / solve (%) | Control loop iter. | Op. point iter. | Departure from steady state |
|---|---|---|---|---|---|---|---|---|---|
| 10 | `off` | 1 (219) | 18.24 | 0.5419 | 0.0695 | 12.8 | 384983 | 58836 | 4.60e-2 |
| 10 | `auto` | 5 (48) | 16.47 | 0.4944 | 0.0691 | 14.0 | 384983 | 233530 | 4.60e-2 |
| 10 | `every_line` | 5 (48) | 16.51 | 0.4934 | 0.0694 | 14.1 | 384983 | 233530 | 4.60e-2 |
| 20 | `off` | 1 (219) | 18.10 | 0.2702 | 0.0349 | 12.9 | 199850 | 29410 | 4.59e-2 |
| 20 | `auto` | 5 (48) | 16.56 | 0.2477 | 0.0351 | 14.2 | 199851 | 117449 | 4.59e-2 |
| 50 | `off` | 1 (219) | 18.23 | 0.1093 | 0.0144 | 13.2 | 88384 | 11839 | 4.55e-2 |
| 50 | `auto` | 5 (48) | 16.71 | 0.1001 | 0.0142 | 14.2 | 88384 | 47256 | 4.55e-2 |

Thread scaling at `time_step_s = 10 µs` on the 8 P cores (mask `C03C03`, 30 000 steps;
`set_threads` applies the automatic `work / 100` thread cap, `use_threads` forces the
requested count up to the number of parts):

| Partitioning | Mode | Asked threads | Actual threads | Parts (largest) | Per step (µs) | `solve_s` | `control_s` | Control / solve (%) |
|---|---|---|---|---|---|---|---|---|
| `off` | `set_threads` | 1 | 1 | 1 (219) | 18.44 | 0.5530 | 0.0708 | 12.8 |
| `auto` | `set_threads` | 1 | 1 | 5 (48) | 16.75 | 0.5013 | 0.0711 | 14.2 |
| `auto` | `set_threads` | 2 | 2 | 5 (48) | 14.58 | 0.4318 | 0.0706 | 16.4 |
| `auto` | `set_threads` | 3 | 3 | 5 (48) | 12.68 | 0.3766 | 0.0731 | 19.4 |
| `auto` | `set_threads` | 4 | 4 | 5 (48) | 11.04 | 0.3339 | 0.0713 | 21.4 |
| `auto` | `set_threads` | 5 | 4 | 5 (48) | 11.07 | 0.3353 | 0.0715 | 21.3 |
| `auto` | `use_threads` | 1 | 1 | 5 (48) | 16.86 | 0.5018 | 0.0704 | 14.0 |
| `auto` | `use_threads` | 2 | 2 | 5 (48) | 14.40 | 0.4338 | 0.0710 | 16.4 |
| `auto` | `use_threads` | 3 | 3 | 5 (48) | 12.43 | 0.3785 | 0.0709 | 18.7 |
| `auto` | `use_threads` | 4 | 4 | 5 (48) | 10.96 | 0.3330 | 0.0737 | 22.1 |
| `auto` | `use_threads` | 5 | 5 | 5 (48) | 10.92 | 0.3272 | 0.0723 | 22.1 |
| `every_line` | `set_threads` | 1 | 1 | 5 (48) | 16.78 | 0.5058 | 0.0714 | 14.1 |
| `every_line` | `set_threads` | 2 | 2 | 5 (48) | 14.38 | 0.4411 | 0.0730 | 16.5 |
| `every_line` | `set_threads` | 3 | 3 | 5 (48) | 12.70 | 0.3759 | 0.0716 | 19.0 |
| `every_line` | `set_threads` | 4 | 4 | 5 (48) | 11.13 | 0.3333 | 0.0718 | 21.5 |
| `every_line` | `set_threads` | 5 | 4 | 5 (48) | 11.08 | 0.3304 | 0.0708 | 21.4 |
| `every_line` | `use_threads` | 1 | 1 | 5 (48) | 16.80 | 0.5078 | 0.0712 | 14.0 |
| `every_line` | `use_threads` | 2 | 2 | 5 (48) | 14.50 | 0.4327 | 0.0713 | 16.5 |
| `every_line` | `use_threads` | 3 | 3 | 5 (48) | 12.64 | 0.3748 | 0.0731 | 19.5 |
| `every_line` | `use_threads` | 4 | 4 | 5 (48) | 11.15 | 0.3356 | 0.0728 | 21.7 |
| `every_line` | `use_threads` | 5 | 5 | 5 (48) | 10.91 | 0.3301 | 0.0709 | 21.5 |

Time-step sweep on the 8 P cores (mask `C03C03`):

| Step (µs) | Partitioning | Mode (threads) | Per step (µs) | `solve_s` | `control_s` | Control / solve (%) | Control loop iter. | Op. point iter. | Departure from steady state |
|---|---|---|---|---|---|---|---|---|---|
| 10 | `off` | `set_threads` (1) | 18.44 | 0.5530 | 0.0708 | 12.8 | 384983 | 58836 | 4.60e-2 |
| 10 | `auto` | `set_threads` (1) | 16.75 | 0.5013 | 0.0711 | 14.2 | 384983 | 233530 | 4.60e-2 |
| 10 | `auto` | `set_threads` (5 → 4) | 11.07 | 0.3353 | 0.0715 | 21.3 | 384983 | 233530 | 4.60e-2 |
| 10 | `auto` | `use_threads` (5) | 10.92 | 0.3272 | 0.0723 | 22.1 | 384983 | 233530 | 4.60e-2 |
| 20 | `off` | `set_threads` (1) | 18.47 | 0.2773 | 0.0362 | 13.0 | 199850 | 29410 | 4.59e-2 |
| 20 | `auto` | `set_threads` (1) | 16.89 | 0.2527 | 0.0354 | 14.0 | 199851 | 117449 | 4.59e-2 |
| 20 | `auto` | `set_threads` (5 → 4) | 11.06 | 0.1718 | 0.0370 | 21.6 | 199851 | 117449 | 4.59e-2 |
| 20 | `auto` | `use_threads` (5) | 10.93 | 0.1659 | 0.0372 | 22.4 | 199851 | 117449 | 4.59e-2 |
| 50 | `off` | `set_threads` (1) | 18.51 | 0.1119 | 0.0150 | 13.4 | 88384 | 11839 | 4.55e-2 |
| 50 | `auto` | `set_threads` (1) | 17.11 | 0.1024 | 0.0150 | 14.7 | 88384 | 47256 | 4.55e-2 |
| 50 | `auto` | `set_threads` (5 → 4) | 11.24 | 0.0679 | 0.0149 | 22.0 | 88384 | 47256 | 4.55e-2 |
| 50 | `auto` | `use_threads` (5) | 11.16 | 0.0657 | 0.0144 | 21.9 | 88384 | 47256 | 4.55e-2 |

- **Control evaluation share.** On one P core at 10 µs, evaluating the 332 expanded control
  blocks (384 983 control-loop iterations over 30 000 steps) takes 0.0691–0.0695 s: 12.8 %
  of `solve_s` undivided (`off`) and 14.0–14.1 % when divided on one thread (`auto` /
  `every_line`).
- **Dividing on one thread.** Splitting the 219-unknown ring into 5 parts of up to 48
  unknowns lowers one-thread `per_step` by 9.5–9.7 % at 10 µs (from 18.24 µs to
  16.47–16.51 µs on `0x400`), because smaller part matrices stay in cache across stages.
  `operating_point_iterations` is counted per part (233 530 across the 4 machine parts
  against 58 836 undivided at 10 µs).
- **Thread scaling and serial bottleneck.** On the 8 P cores at 10 µs, `auto` drops from
  16.75 µs (1 thread) to 11.04 µs (4 threads) and 10.92 µs (5 threads with `use_threads`),
  1.53 times faster than divided 1 thread and 1.69 times faster than undivided (`18.44 µs`).
  Because `controls.evaluate` runs serially on the loop thread (0.0704–0.0737 s), its
  share of `solve_s` rises from 14.0 % at 1 thread to 22.1 % at 4–5 threads. Combined with
  per-stage thread hand-overs across 5 parts, forcing 5 threads (`use_threads(5)`) over the
  automatic cap of 4 (`set_threads(5)`, `work / THREAD_WORK = 4`) gives at most a 1–2 %
  difference (within run-to-run variation).
- **`auto` against `every_line`.** Because the internal lines of each 8-bus block are
  `pi_line`s and each block has 27 named nodes (two blocks exceed the 48-named-node merge
  limit), `auto` and `every_line` make the same 5 parts and run at the same speed.
- **Time steps 10, 20 and 50 µs.** The 50 km `bergeron_line` links have a positive-sequence
  travel time of 169 µs (`>= 50 µs`), so the same 5-part division applies at all three
  steps. `per_step` changes little with the time step (18.10–18.24 µs undivided,
  16.47–16.71 µs divided 1 thread on `0x400`; 10.92–11.16 µs at 5 threads on `0xC03C03`),
  so `solve_s` and `control_s` scale inversely with `time_step_s` while the control share
  remains 13–14 % (1 thread) and 22 % (4–5 threads).

### Result-preserving hot-path cleanups (M10 stage 3)

Four strictly bit-identical changes (Date: 2026-11-25; all 23 example models match the
baseline CSV outputs byte-for-byte):

1. `PartRun::stage` (`crates/openkeito-core/src/sim/parts.rs`): tracks operating-point
   movement with a `bool` during normal iterations and moves component-name collection into
   a cold error helper when `MAX_OPERATING_POINT_ITERATIONS` is reached, removing the
   per-stage `Vec` allocation on stages with operating-point iterations.
2. `SynchronousMachine` (`crates/openkeito-core/src/element/machines.rs`): computes the
   three-phase `(sin, cos)` pairs once per `Eval` (reused across `solve`,
   `update_operating_point`, and `advance`) and shares a single `reduced(stage.alpha)` lookup
   per call.
3. `Sum` and `Product` control blocks (`crates/openkeito-core/src/control/{blocks,nonlinear}.rs`):
   store up to 4 inputs inline (`Inline`) to avoid a secondary heap indirection during
   evaluation.

`control_breakdown_and_threads` at `time_step_s = 10 µs` (best of 3 rounds, pinned):

| Core mask | Partitioning | Mode (threads) | Before: per step (µs) / `solve_s` | After: per step (µs) / `solve_s` | Change |
|---|---|---|---|---|---|
| `0x400` (1 P core) | `off` | `set_threads` (1) | 18.15 / 0.5420 | 17.53 / 0.5286 | −3.4 % / −2.5 % |
| `0x400` (1 P core) | `auto` | `set_threads` (1) | 16.45 / 0.4915 | 15.77 / 0.4753 | −4.1 % / −3.3 % |
| `0x400` (1 P core) | `every_line` | `set_threads` (1) | 16.43 / 0.4967 | 15.74 / 0.4756 | −4.2 % / −4.2 % |
| `0xC03C03` (8 P cores) | `auto` | `set_threads` (4) | 11.12 / 0.3333 | 10.81 / 0.3214 | −2.8 % / −3.6 % |
| `0xC03C03` (8 P cores) | `auto` | `set_threads` (5 → 4) | 11.07 / 0.3305 | 10.73 / 0.3220 | −3.1 % / −2.6 % |
| `0xC03C03` (8 P cores) | `auto` | `use_threads` (5) | 10.74 / 0.3231 | 10.44 / 0.3160 | −2.8 % / −2.2 % |
| `0xC03C03` (8 P cores) | `every_line` | `use_threads` (5) | 10.98 / 0.3285 | 10.53 / 0.3114 | −4.1 % / −5.2 % |

`openkeito run` CLI comparison (one P core, mask `0x400`, interleaved best of 3 runs) and
non-machine parity:

| Example | Before: `run_s` / `solve_s` | After: `run_s` / `solve_s` | Change |
|---|---|---|---|
| `examples/buck.json` | 0.01892 / 0.002740 | 0.01911 / 0.002738 | parity (`solve_s` −0.1 %) |
| `examples/machine_avr_governor.json` | 0.07230 / 0.06918 | 0.06159 / 0.05840 | −14.8 % / −15.6 % |
| `examples/transition_three_times.json` | 0.32966 / 0.31077 | 0.31644 / 0.29728 | −4.0 % / −4.3 % |

Linear-circuit parity (`pi_ring_per_step`, `0x400`): 10 buses `1.734` vs `1.734 µs/step`
after against `1.734–1.744 µs/step` before; 100 buses `21.318 µs/step` after against
`21.302–21.367 µs/step` before.

## Elements asked at grid points (issue #18)

At every grid point, and at every instant within a step at which a part ends, the solver
asks the elements for the switching actions they take there (`Element::pre_step_changed`,
a virtual call). Only switches, faults, sources with a step waveform and elements with a
schedule (the tap changes of a transformer) can act there. Each element now says so once,
when the circuit is built (`Element::acts_at_steps`, `true` by default), and only those are
asked (`netlist::Roles::steppers`), in the order of the model as before. Debug builds (the Rust tests of `cargo test`)
ask the others too and panic when one acts.

**How many calls do nothing.** A build with a counter before each of the 40 virtual calls
of the hot path (not in the repository) counted per step, on the development tree after
0.31.0:

| Model | Unknowns | Calls per step | To a method the element does not implement | To `pre_step_changed` with nothing to do |
|---|---|---|---|---|
| `rlc` | 4 | 20.0 | 35 % | 15 % |
| `rl_breaker` | 5 | 20.0 | 40 % | 15 % |
| `rectifier` | 4 | 39.0 | 49 % | 5 % |
| `buck` | 4 | 32.4 | 41 % | 9 % |
| `machine_avr_governor` | 9 | 84.1 | 49 % | 11 % |
| `line_areas` | 25 | 143 | 35 % | 18 % |
| ring of 100 buses | 483 | 2 955 | 17 % | 13 % |
| `two_level_bridge` | 10 | 248 | 49 % | 5 % |
| `pwm_inverters_8_divided` | 86 | 1 324 | 42 % | 3 % |

The two columns do not overlap: the last counts only the elements that implement
`pre_step_changed` (or `pre_step`) and have nothing to do in the run.

Of the calls of `pre_step_changed`, 95 to 100 % do nothing (590 of 591 per step in the ring
of 100 buses). Such a call costs about 0.3 to 1 ns, since the indirect branch is predicted, so
removing every empty call would gain a few percent at most in small circuits.

**`rhs` and `advance` are still called for every element.** A prototype that also solved and
advanced the stages through lists of the elements that implement `rhs` and `advance` gained
nothing beyond the list of `pre_step` in small circuits and was slower in large linear
ones, where 85 to 90 % of the elements do something and the indirection through the list
costs more than the calls it saves: the ring of 100 buses took 2.1 % longer with one
codegen unit and 3.6 to 3.7 % longer with the default build. Using the lists only where they
leave out a fifth of the elements or more still gave `line_areas` 1.5 % longer. Lists of the
calls of split steps (`begin_part`, `prepare_alpha`, `after_action`, `save`, `restore`, of
which 87 to 100 % do nothing) were not tried; they would matter only for interpolated
switching with many split steps.

**Before and after.** One P core (mask `0x400`), both builds with
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1` (code placement moves the default build by 2 to 4 %
either way), a harness that builds and runs each model 9 times in one process
(`Simulator::from_model`, then `run`) and takes the median of
`(timing.total_s − timing.output_s) / steps`. The two builds ran in turn for each model,
the first of the pair alternating, 7 times (the ring of 1000 buses 5 times, with 3 runs in
each), because another job loaded the machine at times; the table has the best of these
medians, and the last column the median of the ratios of the pairs. 2026-12-15. The outputs
are the same to the bit in every case of the table (the rings of 10, 100 and 1000 buses
included) and in all 47 examples and the 3 benchmark models.

| Model | Unknowns | Before (µs/step) | After (µs/step) | After / before | Median of the paired ratios |
|---|---|---|---|---|---|
| `rlc` | 4 | 0.0927 | 0.0921 | 0.994 | 1.002 |
| `rl_breaker` | 5 | 0.1349 | 0.1343 | 0.996 | 1.001 |
| `rectifier` | 4 | 0.1486 | 0.1433 | 0.964 | 0.970 |
| `buck` | 4 | 0.1608 | 0.1568 | 0.975 | 0.976 |
| `buck_interpolated` | 4 | 0.7632 | 0.7446 | 0.976 | 0.978 |
| `machine_avr_governor` | 9 | 0.7308 | 0.7206 | 0.986 | 0.974 |
| `line_areas` | 25 | 1.233 | 1.225 | 0.994 | 0.992 |
| `two_level_bridge` | 10 | 3.093 | 3.056 | 0.988 | 0.988 |
| `pwm_inverters_8_divided` (benchmarks) | 86 | 33.12 | 32.91 | 0.994 | 0.994 |
| `ring_100_pi` (benchmarks) | 483 | 20.84 | 20.14 | 0.966 | 0.970 |
| `ring_100_bergeron_divided` (benchmarks) | 483 | 33.91 | 33.37 | 0.984 | 0.984 |
| ring of 10 buses | 51 | 1.650 | 1.597 | 0.968 | 0.977 |
| ring of 100 buses | 483 | 20.28 | 19.58 | 0.965 | 0.969 |
| ring of 1000 buses | 4 803 | 289.6 | 282.0 | 0.974 | 0.979 |

The list gains 2 to 4 % where most elements never act and a step has little else to do:
the rings of pi lines (590 of 591 calls per step left out of the ring of 100 buses),
`rectifier`, `buck` and `buck_interpolated`. `machine_avr_governor` (1.4 % by the best
times, 2.6 % by the pairs), `two_level_bridge` (1.2 %) and `ring_100_bergeron_divided`
(1.6 %), where a step has more else to do (machine iterations, split steps, lines), gain
1 to 3 %. In `rlc`, `rl_breaker`, `line_areas` and `pwm_inverters_8_divided` the
difference is within the spread of the runs (about 1 %).
The rings of 10 buses and of 1000 buses are built as in `tests/benchmark.rs` (`ring`, pi
lines, 10 µs, 0.2 s, `auto`).

## Sparse factorizations of switching steps (issue #23)

Issue #23 proposed to keep the sparse matrix of a part between factorizations: the triplets
and the compressed columns are built again whenever a switching action changes the matrix,
and only the values change. Measured on the development tree after 0.31.0 (2026-12-15), on
one P core, and not adopted.

**Few runs factorize sparse matrices often.** With `"linear_solver": "auto"` a part of fewer
than 16 unknowns is dense, and so are most of the models that factorize often (power
electronics). Factorizations during the steps, counted by a build with counters (not in the
repository):

| Model | Unknowns (largest part) | Solver | Factorizations | Of them sparse | Share of the run |
|---|---|---|---|---|---|
| `buck` | 4 | dense | 812 | 0 | 6 % |
| `buck_interpolated` | 4 | dense | 1 801 | 0 | 28 % |
| `two_level_bridge` | 10 | dense | 12 694 | 0 | 19 % |
| `pwm_inverters_8_divided` (benchmarks) | 86 (16) | dense and sparse | 10 293 | 1 300 | 19 % (sparse 6.5 %) |
| `data_center` | 24 | sparse | 258 | 258 | 6.6 % |
| rings of 10, 100 and 1000 buses | 51 to 4 803 | sparse | 5 | 5 | 0.3 to 0.4 % |

The share is the time of the factorizations over the time of the run: `timing.factorize_s`
of the summary, and for the sparse ones the cycle counter of the next table. Most
factorizations of `data_center` follow the operating points of its voltage-dependent
loads within the iterations of a stage, which the summary counts as solving
(`factorize_s` gives 0.08 ms of the 0.98 ms; 14.7 ms per run). The other examples
factorize sparse matrices at most a few dozen times.

**Where a sparse factorization spends its time** (sum over the run, cycle counter, first run
on one P core):

| Model | Factorizations | µs each | Stamps | Triplets | Compressed columns | Row scaling | Allocation | Numeric LU | Pivots, largest values, E208 | Other |
|---|---|---|---|---|---|---|---|---|---|---|
| `pwm_inverters_8_divided` | 1 300 | 3.30 | 8.0 % | 2.5 % | 26.9 % | 5.7 % | 2.7 % | 41.2 % | 4.6 % | 2.0 % |
| `data_center` | 258 | 3.78 | 8.3 % | 1.9 % | 21.5 % | 7.1 % | 1.8 % | 45.6 % | 6.5 % | 0.9 % |
| `two_level_bridge`, sparse | 12 694 | 2.12 | 7.7 % | 1.9 % | 28.7 % | 6.1 % | 2.7 % | 39.4 % | 5.4 % | 1.8 % |

About 6 % falls between the timed stages. Keeping the structure saves the triplets and the
compressed columns, 23 to 31 % of a factorization; the numeric LU stays. That is at most 1.9 % of the run of
`pwm_inverters_8_divided` and 1.5 % of `data_center`.

**The design of the issue does not keep the results.** faer builds the compressed columns by
sorting the indices of the triplets with an unstable sort and adds duplicate entries in that
order, not in the order of the stamps. Adding the stamps into fixed slots in their own order
gives other last bits wherever three or more stamps meet (the coupling blocks of pi lines):
in 3 of the 480 entries with duplicates of the ring of 10 buses (3 of its 5 factorizations)
and in 21 of 4 800 of the ring of 100 (4 of 5). Fixing the pattern to every entry that any state can write would
also add explicit zeros, which change the order of the updates of the LU.

**A cache that keeps them gains little.** A prototype kept, for each sequence of stamp
positions seen (up to 8), faer's symbolic matrix and the permutation of its sort, and built
the matrix of a factorization from them with the values of the stamps in the same order,
so the matrix is the same to the bit by construction (outputs identical in 56 cases,
`cargo test` passed). The same positions recur in 99.8 % of the factorizations of
`pwm_inverters_8_divided`. Time per step, builds with one codegen unit in turn three times:

| Model | Before (µs) | With the cache (µs) | Ratio |
|---|---|---|---|
| `pwm_inverters_8_divided` | 32.98 | 32.42 | 0.983 |
| `data_center` | 1.472 | 1.455 | 0.988 |
| `two_level_bridge`, sparse forced | 4.670 | 4.132 | 0.885 |
| `pwm_inverters_8_divided`, sparse forced | 41.24 | 37.92 | 0.919 |
| `buck_interpolated`, sparse forced | 1.492 | 1.366 | 0.916 |
| ring of 100 buses | 20.11 | 20.12 | 1.000 |
| ring of 1000 buses | 289.6 | 288.5 | 0.996 |

The gain matters only where `auto` would not choose a sparse solver anyway (forced sparse,
the power electronics take longer than dense: 4.13 against 3.05 µs for `two_level_bridge`).
It is worth taking up again for models whose parts of 16 unknowns or more switch often
(many converters, modular multilevel converters).

**The dense factorizations weigh more.** In the power electronics the dense factorizations
take 10 to 19 % of the run: in `two_level_bridge`, 12 694 of 0.54 µs each, 29 % of which
builds the matrix (allocating and zeroing it) and 67 % the LU. Reusing the dense matrix and
its buffers, or keeping the LU of each combination of switch states, is the candidate for a
later change (the M1.5 section found the latter not worth it for `buck`, at 3 % of its run).

## Order of the first guess of a machine (issue #21)

A synchronous or induction machine moves its operating point (its dq currents) until the
solution of the network agrees with the guess to 1e-9 per unit
([Operating points within a stage](numerical-method.md#operating-points-within-a-stage)).
The first guess of a stage was the parabola through the solutions of the same stage in the
three steps before. Measured on the development tree after 0.31.0 (2026-12-15) on the
converted networks of the section above (2S-DIRK, 50 µs, 1 s, `--threads 1`) and on the
examples.

**Where the further solutions came from.** In the change of case39 with machines 87 % of the
stages took exactly one further solution and none took two or more
(0.0 %): the stage is solved, the machines find their guess off by more than 1e-9, the guess
moves to the solution and the network is solved once more, which agrees. The one-step
prediction error of the dq current of one generator (median, 0.3 to 0.9 s, the solutions
of the run as they were):

| Guess | Hold | Line | Parabola (before) | Cubic | Quartic |
|---|---|---|---|---|---|
| Median error, per unit | 3.7e-5 | 7.0e-7 | 1.3e-8 | 2.5e-10 | 4.7e-12 |

So the parabola leaves ten times the tolerance during a swing and a cubic leaves a quarter of
it, while a steady state (every order exact) needed 0.002 to 0.04 further solutions per stage.

**What was not adopted.** The further solutions that are the second or later of a stage, which
a better estimate of the sensitivity (Broyden's update, the matrix of the step before, a
Newton step on the two dq currents that uses the response of the network) could save, are 0.0 %
of all further solutions in the changes of case9, case39 and case118 and in
`transition_three_times`, and 0.9 to 2.3 % of the single machines, so those ideas have 0 to 2 %
to give; the confirming solution after the first guess cannot be saved by any of them. Using
the Thevenin response of each machine's terminals locally, instead of solving the network
again, would need the response of the whole network to each machine that moved (3 columns of
n unknowns; n = 2 853 for case118), which costs more than one sparse solve, and a local
approximation breaks the contract that the solution agrees with the guess. What is left after
a better guess is the oscillation that an event excites in the dq currents for about 50 ms
(a period of about 6 steps, 1e-7 to 1e-8 per unit, decaying): no polynomial predicts it. A
correction of the guess by an autoregressive model of the last prediction errors (order 4,
least squares over 16 points) removes most of what remains for the single machines
(`induction_motor_start` 28 642 → 425 further solutions on top of a polynomial of order 4)
but costs 5 to 45 % of the run time more than the polynomial, and it broke the tests that require the
same bits on any division of the circuit into parts (`partition.rs`) and a machine with a
saturation curve on the air-gap line to equal the unsaturated machine, because the model it
adopts depends on thresholds on the run so far; it was not adopted. The iterations of a
`voltage_dependent_load` (`load_frequency`, `load_step`) take 1.9 and 1.2 further solutions
per stage and are not the machine's.

**What was adopted** (`element/machines.rs`, `predict`): eight points of a stage are kept
(the newest first); those one step apart in a chain from the newest give the order. A
polynomial of order p through the p + 1 newest points continues one step; the order is
chosen from 0 to min(5, n − 3) for n points in the chain as the one with the smallest error
in predicting the newest two points from the ones before them (the lower on a tie), since the
extrapolation weights of the order 2, 4 and 5 add up to 7, 31 and 63 and multiply the noise
of the solutions by so much. The order of the last guess is kept without looking at the others
while it predicts the newest point to 2e-10, so a steady state costs one check. A chain
of one point holds it, one of two points gives a line, and one of three holds the newest. An event leaves a jump in the
points; the order falls to 0 or 1 within two steps and rises again once enough points after
the jump are in the chain. The tolerances, the learning of the sensitivity, `parts.rs` and the
start of the run are as before.

**Further solutions per step and solves** (before → after). Converted networks, 20 000 steps,
`openkeito run`; the examples are those of [work_counts.json](../benchmarks/work_counts.json).

| Model | Further solutions per step | Solves |
|---|---|---|
| case9, machines, change | 1.74 → 0.14 | 74 787 → 42 719 |
| case9, machines and converters, change | 1.74 → 0.13 | 74 904 → 42 542 |
| case9, machines, change and a fault of 0.1 s | 1.74 → 0.22 | 74 787 → 44 376 |
| case39, machines, change | 1.74 → 0.55 | 74 836 → 50 976 |
| case39, machines and converters, change | 1.75 → 0.55 | 74 981 → 51 016 |
| case39, machines, change and a fault of 0.1 s | 1.74 → 0.55 | 74 841 → 51 044 |
| case118, machines, change | 1.82 → 0.78 | 76 395 → 55 540 |
| case118, machines and converters, change | 1.82 → 0.78 | 76 389 → 55 588 |
| case9, machines, steady | 0.003 → 0.001 | 40 075 → 40 018 |
| case39, machines, steady | 0.009 → 0.009 | 40 189 → 40 185 |
| case118, machines, steady | 0.082 → 0.078 | 41 647 → 41 571 |
| `transition_three_times` (145 000 steps) | 1.91 → 0.008 | 566 914 → 291 162 |
| `machine_avr_governor` (80 000) | 1.15 → 0.002 | 251 867 → 160 149 |
| `synchronous_machine` (30 000) | 0.71 → 0.06 | 81 357 → 61 797 |
| `torsional_shaft` (30 000) | 1.87 → 0.13 | 116 258 → 63 999 |
| `induction_motor_start` (40 000) | 2.00 → 0.27 | 160 079 → 90 818 |
| `load_step` (100 000), with a voltage-dependent load | 4.89 → 3.83 | 689 403 → 582 998 |
| `load_frequency` (100 000), with a voltage-dependent load | 7.68 → 7.64 | 967 978 → 964 415 |

After an event the further solutions of case39 and case118 that remain are mostly those of
the 50 ms of oscillation after each of the four load switchings (about 1 per stage there,
against 0.1 to 0.22 in the rest of the change). The largest number of further solutions in one
stage is as before, except in `load_step` (7 → 9, of 50 allowed, with the iterations of the
load) and case9 with the fault (1 → 2).

**Accuracy.** Each run was compared with the run before the change (maximum over all
columns of the difference over the largest absolute value of the column) and with a
reference with the tolerances of the machine divided by 100 (1e-11 and 1e-9 per unit,
without the stall rule), run with the guess of before:

| Model | After vs before, maximum | Error vs reference, before | Error vs reference, after |
|---|---|---|---|
| case9, change and a fault of 0.1 s | 9.7e-10 | 8.8e-10 | 9.7e-10 |
| case39, change | 1.9e-8 | 1.8e-8 | 1.6e-8 |
| case118, change | 1.9e-7 | 1.2e-7 | 1.3e-7 |
| `transition_three_times` | 3.1e-9 | 3.1e-9 | 1.9e-9 |
| `torsional_shaft` | 9.0e-9 | 8.9e-9 | 1.7e-9 |
| `machine_avr_governor` | 8.7e-9 | 8.6e-9 | 1.6e-9 |
| `synchronous_machine` | 2.0e-9 | 1.4e-9 | 1.6e-9 |
| `induction_motor_start` | 9.5e-10 | 7.7e-11 | 9.5e-10 |

Over all 26 models the largest difference to the run before is 1.9e-7 (case118, a change);
the errors against the reference are of the same size before and after, except those of
`induction_motor_start` and case9, which grow to about 1e-9 (case118's 1e-7 is the error that
the tolerance of the run itself leaves, 3 to 6 orders below the integration error
(ω₀h)² = 3.6e-4 at 50 µs). The times of the events differ by at most 1.3e-11 s, the codes
of the warnings are the same, none of the runs stops with E205, and the deviation of the
steady state at the start (`initialization.relative_voltage_deviation`) changes in the 5th
digit or later (case39, change: 5.169924796e-4 → 5.169924793e-4; `synchronous_machine`:
7.70086e-6 → 7.70092e-6).

**Time.** One P core (mask `0x400`), release builds with `codegen-units = 1`, `--threads 1`,
the two builds in turn 7 times, the median of `timing.run_s`; the last column is the ratio of
the fastest runs. 2026-12-15.

| Model | Before (s) | After (s) | After / before | Fastest runs |
|---|---|---|---|---|
| case9, machines, change | 0.0933 | 0.0677 | 0.725 | 0.719 |
| case39, machines, change | 0.6067 | 0.4717 | 0.778 | 0.779 |
| case118, machines, change | 2.6585 | 2.1340 | 0.803 | 0.801 |
| case39, machines, change and fault | 0.6070 | 0.4759 | 0.784 | 0.781 |
| case9, machines, steady | 0.0328 | 0.0333 | 1.013 | 1.004 |
| case39, machines, steady | 0.2101 | 0.2106 | 1.003 | 1.004 |
| case118, machines, steady | 0.9137 | 0.9199 | 1.007 | 1.007 |
| `transition_three_times` | 0.2817 | 0.1910 | 0.678 | 0.675 |
| `machine_avr_governor` | 0.0611 | 0.0476 | 0.779 | 0.776 |
| `induction_motor_start` | 0.0473 | 0.0347 | 0.735 | 0.729 |
| `synchronous_machine` | 0.0279 | 0.0240 | 0.861 | 0.855 |
| `torsional_shaft` | 0.1127 | 0.0784 | 0.695 | 0.693 |
| `load_step` | 0.2285 | 0.2140 | 0.936 | 0.934 |

The saving of time follows the saving of solves: a solve of case39 costs about 5.7 µs
(23 860 fewer solves, 0.135 s less). In a steady state the order check adds 0.3 to 1.3 %.
The first
guess continues the solutions in time, and with a step of 200 µs or more there is less to
gain, since the error of an order falls with a power of ω₀h: further solutions of case39 with the fault at 200 µs 10 326 → 8 994, at 500 µs
4 845 → 4 364; case9 with the fault at 500 µs 4 218 → 4 226 and 1 ms 2 561 → 2 432;
`transition_three_times` at 200 µs 145 018 → 46 004 and at 500 µs 58 082 → 58 080;
`torsional_shaft` at 200 µs 15 750 → 9 041; `induction_motor_start` at 200 µs 40 117 →
14 518 and at 500 µs 18 419 → 16 115.

## The search for the threads of `"auto"` (issue #20)

The run measures how many of its threads gain in the steps whose parts take their own
switching actions ([numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
The search before tried 1 and the threads of the run halved down to 2 (24, 12, 6, 3, 1 on 24
threads), measured each for 64 steps, and took more threads only when 10 % faster. On the 8 P
and 16 E cores of the machine above this missed in four ways: the best of the 1000-bus ring is
16 threads, which is not a candidate (12 was chosen almost every time, 1.14 to 1.17 times the
best fixed number); a run of 500 steps spent its first steps on 24 threads and a whole segment
on one thread (4.5 times slower on 1000 buses); the segments were short and the same number of threads differs by
10 to 20 % from one segment to the next on cores of two speeds, so the 10 % rule chose 10
threads in some runs of the 300-bus ring and 21 in others; and nothing said what had been chosen (`solver.threads` is
the most that solved a step, not the choice).

The search of this change (a ladder of candidates without those that do not relieve the
heaviest thread, three anchors, a walk to the fewest threads within 5 % of the best, a
second look when two candidates are within 10 %, segments of at least 64 steps and 2 ms that
end early for a candidate much slower, 16 to 24 steps for one thread on 1000 buses) assumes nothing
of the cores. It was measured with a prototype of this procedure (it differs from the code
only in how it logs): fixed threads (`OPENKEITO_EXACT_THREADS`, at most one per part), the
search before and the new search in turn, all 24 cores, median of 9 rounds, 2026-12-15, time per
step without the output. Ratio to the best fixed number of threads in brackets, then the choices of
the rounds of the new search:

| Model | Parts | Steps | Best fixed | Before | New | Chosen |
|---|---|---|---|---|---|---|
| ring of 1000 buses, `auto` | 70 | 20 000 | 16: 66.6 | 76.4 (1.147) | 68.1 (1.023) | 16 (9 of 9) |
| ring of 300 buses, `every_line` | 300 | 10 000 | 16: 142.4 | 158.8 (1.115) | 146.1 (1.026) | 16 (6), 12 (2), 24 (1) |
| ring of 300 buses, `auto` | 21 | 10 000 | 21: 21.9 | 22.4 (1.019) | 22.1 (1.007) | 21 (8), 12 (1) |
| ring of 100 buses, `every_line` | 100 | 10 000 | 1: 45.3 | 46.0 (1.018) | 46.0 (1.017) | 1 (9 of 9) |
| IEEE 39-bus system, `auto` | 4 | 20 000 | 4: 12.7 | 12.7 (1.005) | 12.4 (0.983) | 4 (9 of 9) |
| IEEE 39-bus system, `every_line` | 27 | 20 000 | 1: 21.5 | 22.2 (1.034) | 21.8 (1.016) | 1 (9 of 9) |
| `line_areas` | 3 | 5 000 | 1: 1.65 | 1.79 (1.083) | 1.79 (1.080) | 1 (9 of 9) |
| 8 inverters, `interpolated`, 20 µs | 8 | 3 000 | 8: 27.5 | 28.6 (1.041) | 28.4 (1.034) | 8 (9 of 9) |
| 8 inverters, `grid`, 10 µs | 8 | 6 000 | 1: 11.6 | 12.4 (1.069) | 12.3 (1.059) | 1 (9 of 9) |
| ring of 1000 buses, 5 ms | 70 | 500 | 16: 104.4 | 153.9 (1.475) | 121.0 (1.159) | 16 (8), 12 (1) |
| ring of 300 buses, 5 ms | 21 | 500 | 8: 37.4 | 46.6 (1.246) | 44.2 (1.183) | 21 (4), 8, 12 (2 each), 16 |
| ring of 100 buses, 10 ms | 7 | 1 000 | 7: 13.2 | 15.1 (1.144) | 13.7 (1.033) | 7 (9 of 9) |
| IEEE 39-bus system, `auto`, 20 ms | 4 | 2 000 | 4: 12.3 | 13.9 (1.132) | 12.5 (1.013) | 4 (9 of 9) |
| IEEE 39-bus system, `every_line`, 20 ms | 27 | 2 000 | 1: 20.0 | 23.4 (1.169) | 21.9 (1.094) | 1 (8), 6 |

Over the 19 models of the series (the table is a selection) the geometric mean of the ratio to
the best fixed number was 1.092 before and 1.045 now, the worst 1.475 before and 1.183 now
(1.04 to 1.05 in the other series of 7 to 9 rounds, with versions of the procedure that
differ in small ways). With only the 8 P cores (mask `C03C03`, 5 rounds, 10 models) the
search before was already near the best, as 8 is among its candidates (1.065 on average, worst
1.322 for the 500-step ring), and a close variant of the new one 1.052 (worst 1.147). The search is the more
valuable the shorter the run: a run of 500 steps of the 1000-bus ring costs 21 % less.

- **What is left.** Three models of the series ran slightly slower than before, all within 1 %
  (the ring of 30 buses with `auto` +0.6 %, the ring of 100 buses with `auto` +0.8 %, the
  benchmark model of 8 inverters, 2 000 steps, +0.3 %), which is inside the spread of the rounds. The 500-step ring of 300 buses is 1.18 times its best (a run of 500 steps
  has segments of 32 steps, and the run starts with the threads looking slower than they are).
  `line_areas` (1.7 µs per step) is 1.08 times the best, as before: the warm-up and the
  anchors on many threads cost what a step of 1.7 µs on one thread does not. PWM inverters
  vary 5-fold from step to step; the means of segments of 64 steps then differ by ±5 %, which
  is the width of the rule that takes the fewest threads, so the second look and the segments
  of 2 ms matter there.
- **A run begins with many threads looking slow.** The 21 threads of the 300-bus ring take
  21.9 µs per step over the run and 22 to 39 µs in the segments of the first 400 steps. The
  anchors are therefore measured in the order of the guess, the most threads, one thread, and
  the warm-up is solved on the most threads (as before), not on the guess.
- **Plateaus.** For 8 inverters (8 parts) 6 threads give a thread two parts, as 4 do; fixed, 6 is 10 % faster than 4 in a
  whole run and the same in a segment of 64 steps. The ladder leaves 6 out for this model
  (1, 2, 4, 8), so the walk is not stopped there.
- **Bits.** In the series (10 977 runs, all completed) the rows, events and counts of every
  run of a model (fixed 1 to 24 threads, every version of the search) were those of one
  thread to the last bit, as were 75 models of `examples/` and `benchmarks/` on one thread,
  the search before, the new search and 3 and 8 threads held. The tests are in `each.rs`
  (the procedure on times that are given, and a ring whose threads change every 2 to 3 steps)
  and `partition.rs`.
- **Cost of a search.** The first search of the 1000-bus ring ends after 400 steps (the
  warm-up and a few segments); the run of 20 000 steps repeats it once, after 16 384 steps. Time-dependent
  numbers differ between machines and runs; `timing.thread_choice` of the summary shows
  what a run measured.

## Groups of parts by their switching events (issue #24)

In the steps whose parts take their own switching actions, the parts are dealt out in one
group per thread, and each group stays on its thread. The groups were made by the size of
the parts (unknowns plus elements), which does not see how often a part switches. They are
now made again from the switching events of the parts when that lowers the largest group by
more than 10 % (at most once per window of 512 steps, with at least three parts per thread;
[numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own),
`timing.part_balance` in [model.md](model.md#what-a-summaryjson-means)).

- **Where groups cannot help.** The 8 inverters of the benchmark on 8 threads have one part per
  group, and the slowest group of a step took 2.7 to 3.0 times the mean group (on the 8 P cores
  and on all 24 alike; a probe of the time of every part, used only for this study). That is the
  heaviest part of the step, and which part it is changes from step to step with the
  carriers: the ranks of the parts in one window of 64 steps and in the next correlated by about
  0.2, and the only lasting difference was the part with the grid source (+30 %). No grouping of
  one part per thread can shorten that; what could is solving within a part in parallel, steps
  that overlap, or another cut of the circuit. With more parts than threads but PWM carriers of
  one frequency, the groups by size were already as good as any fixed groups: the best fixed
  groups had 0.99 to 1.05 times their slowest group (replayed from the times of the parts on one
  thread). The groups only gain
  where some parts switch more than others for long, with several parts per thread.
- **Fewer than three parts per thread.** With two parts per thread on all 24 cores (16 threads)
  the prototype made the slowest models 1 to 3 % slower: one fast part per group is no help when
  the system moves the thread of that group to an E core. `"auto"` on all 24 cores takes 12 to 24
  threads for the rings of 16 to 32 inverters below, so they keep the groups by size there.

Rings of PWM inverters made from the benchmark model of 8 inverters (each inverter a part,
`interpolated`, 20 µs, 3000 steps; 1500 for 32 inverters; "long" three times as many steps), with
carriers of 2450 Hz, every fourth inverter at 4 times that ("every 4th fast"), or each drawn from
1225, 2450, 4900 and 9800 Hz ("random"); the 8 inverters at 2450 Hz, and the ring of 1000 buses
(70 parts, 20 000 steps). Before (v0.32.0) and after, built with `codegen-units = 1`, run in turn,
median of 7 rounds, 2026-12-16, microseconds per step without the output. Fixed threads with
`OPENKEITO_EXACT_THREADS`; "8 P" is the mask `C03C03`. The ratio is after / before; the changes
are those of every round (`timing.part_balance.regroups`), "–" where there are fewer than three
parts per thread (no key):

| Model | Parts | Threads | Before | After | Ratio | Changes |
|---|---|---|---|---|---|---|
| 16 inverters, every 4th fast | 16 | 4, 8 P | 128.68 | 116.84 | 0.908 | 1 |
| 16 inverters, every 4th fast | 16 | 8, 8 P | 82.43 | 82.80 | 1.004 | – |
| 24 inverters, random | 24 | 4, 8 P | 226.35 | 213.47 | 0.943 | 1 |
| 24 inverters, random | 24 | 8, 8 P | 166.07 | 144.66 | 0.871 | 1 |
| 32 inverters, every 4th fast | 32 | 4, 8 P | 430.75 | 358.73 | 0.833 | 1 |
| 32 inverters, every 4th fast | 32 | 8, 8 P | 237.57 | 216.43 | 0.911 | 1 |
| 24 inverters, random | 24 | `auto`, 8 P (8) | 168.74 | 147.59 | 0.875 | 1 |
| 24 inverters, random, long | 24 | `auto`, 8 P (8) | 166.00 | 140.45 | 0.846 | 1 |
| 32 inverters, every 4th fast | 32 | `auto`, 8 P (6, 8) | 263.29 | 227.56 | 0.864 | 1 |
| 32 inverters, every 4th fast, long | 32 | `auto`, 8 P (6) | 258.46 | 241.02 | 0.933 | 1 |
| 16 inverters, every 4th fast | 16 | `auto`, 8 P (8) | 84.28 | 85.76 | 1.018 | – |
| 32 inverters, all alike | 32 | 8, 8 P | 147.62 | 149.43 | 1.012 | 0 |
| 8 inverters, all alike | 8 | 4, 8 P | 35.14 | 35.49 | 1.010 | – |
| 8 inverters, all alike | 8 | 8, 8 P | 27.13 | 27.11 | 0.999 | – |
| 8 inverters, all alike | 8 | `auto`, 8 P (8) | 28.02 | 28.21 | 1.007 | – |
| ring of 1000 buses, `auto` | 70 | 8, 8 P | 77.55 | 76.41 | 0.985 | 0 |
| ring of 1000 buses, `auto` | 70 | 16, all 24 | 67.28 | 66.99 | 0.996 | 0 |
| ring of 1000 buses, `auto` | 70 | `auto`, 8 P (8) | 78.49 | 77.27 | 0.984 | 0 |

(The threads chosen by `"auto"` in brackets.) Where the groups changed, they changed once, at the
end of the first window that counted (step 512 with fixed threads, steps 666 to 864 with `"auto"`,
whose windows start after its first search), and the step took 5 to 17 % less; by the weights of
the events, the largest group dropped by 12 to 45 %. The ring of 1000 buses and the inverters alike
never change their groups: without switching, or with the same switching in every part, the
weights order the parts as their sizes do. The counting reads no clock: the thread of a part
reads the number of its events before and after its task.

- **The models where nothing changes** are 0.98 to 1.02 times as fast as before. The 1 to 2 % on
  the 32 inverters alike and the 16 inverters on 8 threads is not the counting: a build in which no
  part ever counted (the same code otherwise) measured the same 1.020 and 1.010 in 9 rounds, and
  v0.32.0 built in the same folder 1.003 and 1.000; it moves with where the code lies in the
  program.
- **Bits.** The rows, events and counts of all 252 runs of the table were those of one
  fingerprint per model. The tests are in `each.rs` (the weights, the threshold, the windows,
  the next search, the groups of every run alike, and the first 40 random rings of
  `random_parts.rs` with the groups made anew every two steps on two and three threads and with
  the search) and `cli.rs`; `benchmarks/work_counts.json` does not change.

## Control blocks as a program (issue #22)

The control blocks were evaluated as trait objects, one call and two copies for each, and the
previews within a step (`simulation.switching` = "interpolated") walked all of them. The
plan is now compiled to a flat program; the plain stateless blocks are evaluated in place and
the others are called as before, and the preview computes only the blocks that have one
([numerical-method.md](numerical-method.md#evaluation-as-a-program)). The results are the same
bits: the rows, events, phasors and the counts of the solver of the models of `examples/`,
`benchmarks/models/` and the control systems below were compared byte for byte with those of
v0.32.0, and `benchmarks/work_counts.json` did not change.

The times are those of the machine of this page (Windows, one thread pinned to one P core;
4 and 8 threads on P cores), the two builds (v0.32.0 and this change) run in turn 14 times,
median, `OPENKEITO_DETAIL_TIMING=1`. The control system `ctrl332` is the 332-block system of
`control_breakdown_and_threads` (4 machines with AVR and governor, 5 grid-following
converters), `pwm8` the 8 PWM inverters of `benchmarks/models/pwm_inverters_8_divided.json`.
Times in ms; `control_s` is the evaluation at the grid points, `solve_s` contains the previews.
The columns "after" were read with detail timing on, which also times one preview in 64; a run
with the default (`detail_timing` off) does not pay for that, so its times are not above these.
One thread:

| Model | `control_s` before | after | `solve_s` before | after | `run_s` before | after | `run_s` change |
|---|---|---|---|---|---|---|---|
| ctrl332, 10 µs, `auto` | 65.6 | 54.0 | 457.5 | 442.7 | 461.0 | 446.4 | −3.2 % |
| ctrl332, 10 µs, `off` | 65.3 | 53.5 | 498.6 | 490.0 | 502.8 | 494.2 | −1.7 % |
| ctrl332, 20 µs | 33.3 | 27.3 | 226.1 | 218.8 | 228.4 | 221.5 | −3.0 % |
| ctrl332, 50 µs | 13.5 | 11.1 | 92.5 | 89.4 | 93.9 | 90.7 | −3.4 % |
| pwm8, 10 µs, `interpolated` | 0.48 | 0.34 | 53.0 | 35.7 | 65.2 | 47.9 | −26.6 % |
| pwm8, 20 µs, `interpolated` | 0.24 | 0.17 | 45.0 | 27.5 | 56.5 | 39.3 | −30.4 % |
| `load_step` | 24.9 | 20.4 | 215.6 | 192.0 | 219.1 | 195.5 | −10.8 % |
| `load_frequency` | 25.6 | 20.9 | 296.3 | 272.0 | 300.5 | 276.1 | −8.1 % |
| `two_level_bridge` | 1.16 | 1.02 | 30.1 | 24.1 | 84.4 | 78.9 | −6.5 % |
| `data_center` | 1.41 | 1.38 | 15.2 | 15.1 | 29.3 | 29.3 | 0.0 % |

Four and eight threads (`run_s`, ms):

| Model | 4 threads before | after | change | 8 threads before | after | change |
|---|---|---|---|---|---|---|
| ctrl332, 10 µs, `auto` | 357.8 | 343.1 | −4.1 % | 356.0 | 339.5 | −4.6 % |
| pwm8, 10 µs, `interpolated` | 49.5 | 36.5 | −26.3 % | 42.9 | 31.3 | −27.0 % |
| pwm8, 20 µs, `interpolated` | 36.0 | 25.2 | −29.9 % | 28.2 | 20.4 | −27.7 % |

- **What is faster.** A plain block costs 1.0 to 1.4 ns instead of 2.5 to 3 ns, so the systems
  of many gains, sums and limits lose a sixth of `control_s` (18 % for ctrl332, whose
  `control_s` is 14 % of the run on one thread and more on four to eight, where the serial
  part counts for more: `run_s` −4 to −5 % there). The blocks with trigonometric functions
  (the PLL, the transformations of the dq frame, 40 % of ctrl332's `control_s`) cost what they
  did: a faster version would have to change the order of the operations, which this change
  does not.
- **The PWM models gain most**, in the previews, which `control_s` does not contain: with
  `interpolated` the gate signals are previewed at every switching instant that is looked for
  (about 100 000 times in `pwm8` at 10 µs), and a preview no longer calls the blocks that hold
  their outputs. Detail timing gives these as `control_preview_s` and the number of previews
  next to `control_s` (one preview in 64 is timed; neither is written to `summary.json`), and
  `control_breakdown_and_threads` prints them with a PWM case. The previews are called from
  the threads of the pool, so without detail timing they write nothing that is shared.
- **`data_center`** (12 blocks, mostly `expression`, `timer`, `flip_flop` and `time_series`,
  which are called as before) is unchanged in the run, and its `control_s` is 2 % lower.
- **Models without control blocks** run the same code as before: `run_s` of `ring_100_pi` and
  `rectifier` (one thread) and `ring_100_bergeron_divided` (1, 4 and 8 threads) differs by
  at most 0.4 %.

## One hand-over per step on the threads (issue #19)

In a step whose parts take their own switching actions on the threads, the work of the parts,
summed over them, is larger than the same work on one thread: by 25 % for the ring of 1000
buses, 53 % for the ring of 300 buses, 41 % for the IEEE 39-bus system with `auto`, 194 % for
it divided at every line and 37 % for the 8 inverters at 20 µs (8 P cores against one P core;
a build with probes that time every task of a part, used only for this study, 5 rounds).

**Where it comes from.** Little of it is the cores themselves. Eight independent processes of
one thread each, on the 8 P cores at once (eight times the data, no data shared), took 2.7 to
3.0 % longer per step than one alone for the inverters, 5 to 7 % for the IEEE system and 8.6 %
for the ring of 300 buses; one thread with seven other P cores busy with a loop of arithmetic
2.5 to 3.3 % longer (the clock of the processor under load; the eight processes add the shared
cache and memory). The rest is data that crosses cores within the process, and it is a nearly
fixed cost per task of a part, not a share of its work: a part on a thread of the pool took
1.9 µs longer per task on 8 P cores than on one for the inverters at 20 µs and at 10 µs alike
(1.1 µs for the part on the thread of the time loop), 1.1 to 1.8 µs for the rings and 1.3 µs
for the IEEE system at every line. A cache line that moves from one core to another took 72 to
87 ns here (one thread writing it, another reading it, in turn), so this is about 20 to 25
lines per task: what the thread of the time loop builds and hands over at every call (the
references of a step, the locks and views of the parts), the state of the parts and the tallies
it reads and resets, the solutions and outputs of the parts it reads, and the control signals
previewed for the end of the step (about a tenth of it). The smaller the parts, the larger the
share, which is why the IEEE system at every line (27 parts, about 0.6 µs of work per task) loses most.

**What did not help** (the same probes, each against the build before it, the rows the same
bits):

- Copies of the solution and the right-hand side of each part on cache lines of its own
  (against neighbouring parts writing the same line): 2.6 points less of the 39.5 % of the
  inverters at 20 µs, 1.4 % of the time per step on 8 threads.
- The objects of the lines (histories and constants) aligned to 128 bytes: the same 42 %
  (against 39.5 %; the noise of the measurement).
- The time of the step written into the elements by the thread of their part rather than the
  thread of the time loop, and the parts that read control signals marked by a flag: no change.
- mimalloc in place of the system heap: the same 39.6 %; it makes every thread about a tenth
  faster (the inverters 14 to 15 % on 8 threads, the rings 4 %), which is a cost of the
  allocations on any number of threads, not of the cores sharing data. It would be a dependency
  written in C, also for the Python module, and is left for a decision of its own.

**The change.** A step was handed over twice when some part could turn out to have nothing to
do in it: the grid points first; then, on the thread of the time loop, the currents of every
line for those parts; then the rest of the step. With `interpolated` switching, when some part
looks for zero crossings or reads control signals in every step (here the fault in each model),
no step can be one without actions over the whole circuit, and on the threads the step is now
handed over once: a part in which nothing happens takes the step as the others do and reads
the currents of its own line ends, from the same samples at the same places
([numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
On one thread nothing is handed over and the steps keep the two calls: there, one call made
the step 0.7 to 5.4 % slower (a build of the same change with one call on any number of
threads and no probes, against the build before, 7 rounds: the rings 1.017 and 1.007, the IEEE
system 1.013 with `auto` and 1.054 at every line; the currents of a line read once for both
ends cost less than each end reading its own). `grid` switching and circuits whose steps can
be without actions keep them too.

Before (the version before this change) and after, both built with `codegen-units = 1`, run in
turn, median of 7 rounds, 2026-12-16, microseconds per step without the output; "1 P" is one P
core (mask `400`), "8 P" the 8 P cores (`C03C03`), "all 24" all cores (`FFFFFF`), fixed threads
with `OPENKEITO_EXACT_THREADS` (at most one per part); `"auto"` on all 24 cores:

| Model | Parts | Threads | Before | After | Ratio |
|---|---|---|---|---|---|
| ring of 300 buses, `auto` | 21 | 1, 1 P | 73.09 | 72.89 | 0.997 |
| | | 8, 8 P | 27.41 | 20.23 | **0.738** |
| | | 16, all 24 | 27.62 | 19.33 | 0.700 |
| | | `"auto"`, all 24 | 23.15 | 14.41 | 0.623 |
| ring of 1000 buses, `auto` | 70 | 1, 1 P | 301.15 | 299.62 | 0.995 |
| | | 8, 8 P | 77.77 | 57.98 | **0.745** |
| | | 16, all 24 | 66.83 | 46.07 | 0.689 |
| | | `"auto"`, all 24 | 68.19 | 47.36 | 0.695 |
| IEEE 39-bus system, `auto` | 4 | 1, 1 P | 16.95 | 16.86 | 0.995 |
| | | 4, 8 P | 12.69 | 10.17 | **0.801** |
| | | 4, all 24 | 13.06 | 10.30 | 0.789 |
| | | `"auto"`, all 24 | 13.07 | 10.55 | 0.807 |
| IEEE 39-bus system, `every_line` | 27 | 1, 1 P | 21.74 | 21.79 | 1.002 |
| | | 8, 8 P | 23.28 | 12.88 | **0.553** |
| | | 16, all 24 | 22.63 | 11.16 | 0.493 |
| | | `"auto"`, all 24 | 22.30 | 13.13 | 0.589 |
| 8 inverters, `interpolated`, 20 µs, `every_line` | 8 | 1, 1 P | 38.38 | 38.32 | 0.998 |
| | | 8, 8 P | 19.19 | 18.94 | 0.987 |
| | | 8, all 24 | 19.43 | 19.11 | 0.984 |
| | | `"auto"`, all 24 | 20.00 | 19.77 | 0.989 |

- On the threads the rings take a quarter to a third less time per step and the IEEE system a
  fifth (`auto`) to a half (`every_line`, which now gains from the threads: 12.9 µs on 8 against
  21.8 on one thread, where it was slower on 8 than on one before). On one thread the times are
  those of before (0.995 to 1.002). The 8 inverters already took each step in one call (every
  part reads control signals): their code is the same, and 0.98 to 0.99 is within the spread of
  the rounds (18.7 to 20.2 µs before, 18.7 to 19.6 after, on 8 P cores).
- The work moves, and the hand-over is paid once. With the probes, 8 P cores against one P
  core, each path against itself on one thread:

| Model | Hand-overs | Parts, 1 thread | Parts, 8 threads | Increase | Time loop alone, 8 threads | Step, 8 threads |
|---|---|---|---|---|---|---|
| ring of 300 buses | 2 (before) | 70.02 | 107.21 | +53.1 % | 8.86 | 27.99 |
| | 1 (after) | 75.87 | 109.75 | +44.6 % | 3.11 | 21.15 |
| ring of 1000 buses | 2 | 290.55 | 363.07 | +25.0 % | 26.06 | 83.30 |
| | 1 | 314.92 | 369.45 | +17.3 % | 8.07 | 60.91 |
| IEEE 39-bus system, `auto` | 2 | 16.45 | 23.18 | +40.9 % | 5.16 | 13.57 |
| | 1 | 17.82 | 23.77 | +33.3 % | 3.13 | 11.04 |
| IEEE 39-bus system, `every_line` | 2 | 17.88 | 52.53 | +193.7 % | 14.22 | 24.83 |
| | 1 | 25.96 | 57.03 | +119.7 % | 5.56 | 15.61 |

  ("Parts" is the time of all tasks of the parts summed, "time loop alone" the time of the step
  on the thread of the time loop outside the calls of the pool, both µs per step; the build with
  probes is slower than the build of the table above.) The parts now compute the currents of
  their own lines, which the thread of the time loop computed alone before (on one thread the
  parts take 8 % more for the rings and the IEEE system with `auto`, 45 % more at every line),
  and on 8 threads that work is spread over the threads: the thread of the time loop is
  alone for 8.1 instead of 26.1 µs of the step of the ring of 1000 buses. The increase of the
  work of the parts on 8 threads falls from 25 to 17 % (ring of 1000 buses), 53 to 45 % (300
  buses), 41 to 33 % and 194 to 120 % (IEEE system), as one call pays the fixed cost of a task
  once instead of twice. What is left is the cost per task described above, which a part that
  is solved on the same thread at every step still pays for what the thread of the time loop
  writes and reads around the call. The 8 inverters, whose steps were one call before as
  after, are not in this table: the two sets of runs of the same path gave +36.5 % and +48.0 %
  (their 3000 steps on 8 threads took 20.2 to 25.7 µs per step from round to round), so the
  probes do not resolve a difference of that size there.
- **Bits.** The rows, events and counts of all runs of the table were those of one fingerprint
  per model, and those of the 47 examples, the 3 models of `benchmarks/models/` and the 8 models
  of this study (5 above and 3 more of the inverters) on 1 and 8 threads, before and after, are
  the same bits (232 runs). `benchmarks/work_counts.json` does not change. Tests: the ring with
  a fault of `each.rs` on 1, 2, 3 and 8 threads in three orders of the parts under both methods
  against one thread, which path a step takes (one thread, the threads, a search measuring one
  thread on the pool, `grid`, no fault), and the currents of a line read at both ends at once
  and end by end, the same bits (`lines.rs`).

## Steps of a part without allocation (issue #19)

A switching step of a part (`simulation.switching` = "interpolated") made new vectors many
times: the diode states and currents at the grid point and at every trial solution, the list
of the diodes `settle` had visited (one vector per state), the indices that changed or
flipped, the names for the cancelling of reversals, the entries of the links of the part
(`boundary_other`, made again whenever `alpha` changes), and, at every factorization, a copy
of the dense matrix, the pivots and the work vectors of `Lu::factor`. The 8 PWM inverters of
`pwm_inverters_8_divided.json` with a time step of 20 µs or 10 µs and 0.06 s (called `inv8`
below) made about 727 000 allocations in the 3 000 steps at 20 µs (one thread).

Now the part keeps its vectors (`PartState`: states, currents, indices, the states of `settle`
as one flat list of `n` entries per state, the diodes it changed, the entries of one link), takes
them for a step and gives them back; the factors it replaces are kept (`PartLu::spare`) and the
next factorization is made in their `lu` and `perm` (`Lu::factor_reusing`), in the assembly matrix
and the work vectors of the thread. The operations and their order are those of `Lu::factor`,
so the rows, the events and the counts of the solver are the same bits: the models of
`examples/`, `benchmarks/models/` and the eight models of the measurements of this issue (58)
gave the same `result.csv`, `events.csv` and `summary.json` (the solver counts, events,
statistics and rows) with 1 and 8 threads, and `benchmarks/work_counts.json` did not
change. The factorizations of the sparse solver (faer) are not covered, and the names of the
events (`SwitchEvent::component`, about 7 events per step) are still `String`s: sharing them
would change that type.

In a prototype with the same code as this change the allocations of `inv8` fall from about
727 000 to 460 000 at 20 µs (one thread; 733 000 to 467 000 on 8) and from 795 000 to 476 000 at
10 µs. The prototype ran in turn with the build before it (7 runs each, median,
`codegen-units = 1`, P cores) and took this much of the time of a step of the eight PWM
inverters (`pwm_inverters_8_divided.json` itself in the last row):

| Model | 1 thread | 8 threads |
|---|---|---|
| `inv8`, 20 µs | 0.905 | 0.946 |
| `inv8`, 10 µs | 0.906 | 0.900 |
| `pwm_inverters_8_divided.json` | 0.910 | 0.929 |

The three-phase rings (300 and 1000 buses) and the IEEE 39-bus network change by at most 1 %:
their parts make few allocations. The ratio of the work of 8 threads to that of 1 does not
fall (the work of one thread falls, the cost of handing a part to another core does not), so
this is a cheaper step, not a better division.

## The alternation watch of the trapezoidal rule (W225)

A run with `"method": "trapezoidal"` takes the derivatives of its capacitances and inductances
(`Element::derivatives`, one call per watched element and nothing for the others) and measures
their alternation; a 2S-DIRK run, the default, is not watched, and the values of the run do not
change. A long run takes them in bursts of six consecutive steps at every 48th step, a short one
in every step. On the ring of 100 pi lines (`benchmarks/models/ring_100_pi.json`, forced
trapezoidal, 0.6 s of 10 µs steps, release build, the process pinned to one P core, runs alternated
with the build before the watch) the run takes 1.034 to 1.037 times as long (0.650 s without it,
0.672 s with it; `elapsed_s` 0.616 s and 0.638 s). Taking every step cost about 1.3 times on the
same model; the remaining overhead is the burst steps
and the scan of the unknowns at the start of each burst.

These times are from before the watch for an alternation that lasts (W277, #385), which takes more
steps: every step in runs of up to 1279 steps, and in longer ones up to 10 more of 48 where a burst
goes on (15.0 % of the steps on average, 33.4 % at most, in 503 random runs of 4500 steps, against
12.5 %). It adds no solve and no factorization, and 96 bytes for every watched value to the 360 of
W225.

The first form of the watch looked at every value after every step it took, for W225 and for W277
apart. Against the build before W277 it cost 5.4 % on a ladder of 1000 inductances and 1000
capacitances whose alternation lasts, 12.2 % on such a ladder of 1000 steps and 2.6 % on one of 3
sections (means over 12 layouts of the functions). It now looks at a burst, or at six steps, at a
time, four values together, and leaves a value that does not alternate after two differences; what
it finds is the same, bit for bit. Instructions per step of the whole run, counted with callgrind
(Linux x64, one thread, models of the same kind as those of the times; "W225 alone" is the first
form with the part of W277 taken out):

| Run (trapezoidal) | W225 alone | first form | now |
|---|---:|---:|---:|
| ladder of 3, 200,000 steps | 3,237 | 3,277 | 3,219 |
| ladder of 1000, 20,000 steps, no alternation | 493,376 | 498,952 | 491,080 |
| the same, with one that lasts | 497,172 | 523,093 | 507,189 |
| ladder of 1000, 1,000 steps | 1,105,754 | 1,190,011 | 1,125,356 |
| `ring_100_pi.json` | 281,484 | 285,126 | 281,543 |
| `pwm_inverters_8_divided.json`, one thread | 438,884 | 440,689 | 439,488 |

The run times of both forms against the build before W277, on 2026-12-26 for the present one (an
Intel Core i9-12900K, WSL2 with Ubuntu, one thread; means over 12 layouts of the functions of each
build; each form was compared with the main branch it was built on):

| Run (trapezoidal) | first form | now |
|---|---:|---:|
| ladder of 1000, 20,000 steps, no alternation | +1.4 % | +0.2 % |
| the same, with one that lasts | +5.4 % | +4.0 % |
| ladder of 1000, 1,000 steps | +12.2 % | +4.3 % |
| ladder of 3 | +2.6 % | −0.9 % |

In the present form `ring_100_pi.json` with the trapezoidal rule takes 1.4 to 1.8 % less,
`pwm_inverters_8_divided.json` 0.2 % more with one thread and 1.4 % more with 8 (where the times
scatter widely), and `three_phase_fault` the same (0.0 %). Runs with 2S-DIRK, which are not
watched, are within −0.5 and +0.3 %, and the 54 examples and benchmark models as written within
−2.5 and +2.3 %.

**Single steps are later than the means say.** The values of several steps are looked at together,
in the last of them, and that step takes longer. On the ladder of 1000, with the scatter of the
measurement taken out, the times of a step went from the build before W277 to the present form as
follows:

| Ladder of 1000 (trapezoidal) | slowest step | 99.9th percentile |
|---|---:|---:|
| with an alternation that lasts | 47.2 → 61.9 µs | 44.4 → 60.5 µs |
| no alternation | 46.2 → 46.7 µs | 42.7 → 45.9 µs |

A run that has to keep up with real time should count on the slowest step, or use 2S-DIRK.

## Windowed multi-step parallel execution of divided circuits

When every travelling-wave link between parts of a divided circuit has a minimum travel time of
several time steps and both ends have locked past `LOCK_ACTIONS`, each part can advance up to
`L` consecutive steps inside a single thread-pool hand-over without reading any wave computed by
another part during that window (`L <= min(floor(tau / h) - 1, 16)` under 2S-DIRK cell remap,
`L <= min(floor(tau / h) - 2, 16)` under the trapezoidal rule; active whenever `L >= 2`,
multiple threads are used, controls are absent or partitioned into per-part `PartControls`,
and no external controller hook is attached). Each part runs its own grid-point checks, split or
whole steps, per-part `PartControls::evaluate` / `preview_part`, diode peaks, regular-stage
condition numbers, alternation derivatives, signal probes, and grid-forming limit timestamps,
and publishes its link ends once at the end of the chunk. Events, per-step `solves` maxima,
`PartBalance` windows, errors, and output rows are committed in exact chronological and model
order, so multi-threaded chunked runs match single-thread (`L = 1`) execution bit for bit.
Automatic thread selection (`threads: "auto"`) measures multi-thread candidates in `L`-step
chunks during its search segments so circuits that gain primarily from chunking (such as busy
`grid` PWM models) select parallel execution reliably.

Release build (`cargo build --release --locked`), Intel Core Ultra 9 285K pinned to P cores
(1T: mask `0x400`, 2T: `0xC00`, 4T: `0x3C00`, 8T and `auto`: `0xC03C03`), binary output
(`--result-format binary`), median of 5 interleaved rounds of `(timing.run_s - timing.output_s) / steps`
in microseconds per step (Date: 2026-12-20). "Before" is the build with per-part control
previews, group-level locking, adaptive `grid` single hand-over, per-part diode peaks and
condition numbers, and `PartControls`, solving one step per hand-over (`L = 1`); "After" adds
windowed multi-step chunks (`L <= 16`) and chunk-level `auto` search. The 8-, 16-, and
32-inverter rings join two-level three-phase PWM inverters by 50 km `bergeron_line` links
(`tau_1 = 169.3 µs`, `partitioning: "every_line"`, 0.06 s simulated; `L = 15` at 10 µs and
`L = 7` at 20 µs). All runs match bit for bit across 1T, 2T, 4T, 8T, `auto`, and Before.

| Model | 1T before / after (µs) | 2T after (µs) | 4T after (µs) | 8T before / after (µs) | 8T change | 8T / 1T | `auto` before / after (µs) | `auto` / 1T |
|---|---|---|---|---|---|---|---|---|
| 8 inverters, `interpolated`, 10 µs | 18.808 / 18.896 | 12.200 | 8.074 | 11.835 / **5.627** | −52.5 % | **0.298×** (3.36×) | 12.327 / **5.875** | **0.311×** (3.22×) |
| 8 inverters, `interpolated`, 20 µs | 29.957 / 29.944 | 19.387 | 13.144 | 15.811 / **10.326** | −34.7 % | **0.345×** (2.90×) | 16.327 / **10.251** | **0.342×** (2.92×) |
| 8 inverters, `grid`, 10 µs | 11.482 / 11.532 | 8.146 | 5.245 | 7.874 / **3.954** | −49.8 % | **0.343×** (2.92×) | 8.187 / **4.008** | **0.348×** (2.88×) |
| 8 inverters, `grid`, 20 µs | 16.162 / 16.307 | 11.418 | 7.903 | 9.706 / **6.006** | −38.1 % | **0.368×** (2.72×) | 10.086 / **6.558** | **0.402×** (2.49×) |
| 16 inverters, `interpolated`, 10 µs | 35.794 / 35.693 | 22.519 | 14.179 | 17.813 / **9.248** | −48.1 % | **0.259×** (3.86×) | 18.042 / **9.353** | **0.262×** (3.82×) |
| 16 inverters, `interpolated`, 20 µs | 55.805 / 56.433 | — | — | 23.151 / **15.224** | −34.2 % | **0.270×** (3.71×) | 23.710 / **15.439** | **0.274×** (3.66×) |
| 16 inverters, `grid`, 10 µs | 21.606 / 21.750 | — | — | 12.847 / **6.559** | −49.0 % | **0.302×** (3.32×) | 13.062 / **6.699** | **0.308×** (3.25×) |
| 32 inverters, `interpolated`, 10 µs | 69.238 / 69.335 | 43.563 | 26.114 | 33.854 / **16.374** | −51.6 % | **0.236×** (4.23×) | 33.163 / **17.120** | **0.247×** (4.05×) |
| 32 inverters, `interpolated`, 20 µs | 107.364 / 107.482 | — | — | 44.594 / **27.142** | −39.1 % | **0.253×** (3.96×) | 45.529 / **27.555** | **0.256×** (3.90×) |
| ring of 200 buses, `grid`, `every_line` | 51.311 / 51.245 | — | — | 19.261 / 18.970 | −1.5 % | 0.370× (2.70×) | 19.327 / 19.087 | 0.372× (2.68×) |
| ring of 1000 buses, `interpolated`, `auto` | 291.018 / 290.954 | 142.601 | 91.705 | 61.829 / 61.919 | +0.1 % | 0.213× (4.70×) | 62.120 / 62.174 | 0.214× (4.68×) |
| `ring_100_pi` (1 part, undivided) | 20.716 / 20.783 | — | — | — | — | — | — | — |

- **Amortization and load balancing.** Chunking averages step-to-step switching load across `L`
  steps and amortizes pool synchronization, link publishing, and cross-core cache traffic by
  `1 / L`, reducing 8-thread step time by 34 to 52 % across all 8-, 16-, and 32-inverter cases
  (both `interpolated` and `grid`). Automatic thread selection (`auto`) chooses 8 threads on
  every model (in 5 of 5 rounds except 1 of 5 on 8 inverters `grid` 20 µs, which chose 6) and
  stays within 1 to 4 % of fixed 8 threads on all `interpolated` cases and 10 µs `grid`.
- **Single-thread and quiet-network parity.** Single-thread runs stay on `L = 1` (−0.3 to
  +1.1 % across all models, +0.3 % on undivided `ring_100_pi`). Quiet `grid` networks (200-bus
  ring with 4 switching actions in 10 000 steps) remain on `plain_step` (−1.5 % on 8T), and
  circuits whose shortest link has fewer than 3 travel steps (`ring` of 1000 buses) stay on
  single-step hand-overs (+0.1 % on 8T).
- **Part 0 sparse-LU asymmetry in 8 inverters at 20 µs.** Under `"linear_solver": "auto"`, Part 0
  of the 8-inverter benchmark holds the grid source `G0` and series impedance `ZG` in addition
  to inverter 0, giving it 16 unknowns—exactly at the sparse-LU threshold (`>= 16`)—while Parts 1
  to 7 have 10 unknowns and use dense LU. Because Part 0 takes roughly twice as long per step as
  each of the other 7 parts, 8T/1T at 20 µs levels off at `0.345×` (2.90×) under `"auto"` even
  though 10 µs reaches `0.298×` (3.36×). Running the same 8-inverter models with
  `"linear_solver": "dense"` removes that asymmetry: 10 µs reaches 4.750 µs on 8T against
  17.315 µs on 1T (`0.274×`, 3.65×), and 20 µs reaches 7.333 µs on 8T against 27.476 µs on 1T
  (`0.267×`, 3.75×). The default `"auto"` threshold is left unchanged here to preserve bit-exact
  compatibility across existing models.

## Artificial one-step lines and explicit decoupling

Marking a series `inductor` or `coupled_rl` branch with `"artificial_line": true` (format
`"0.24"`, [ADR 0010](adr/0010-artificial-one-step-line-for-explicit-decoupling.md)) replaces the
inductance with a one-step travelling-wave line (τ = h, Z_c = L / h, added shunt capacitance
C = h² / L). Because τ = h, `solver.switching_by_parts` is disabled across the whole circuit
(`solver.switching_whole_reason`: `"a travel time of one step"`), and windowed multi-step
chunks do not activate; quiet steps without scheduled actions or active zero-crossing watches
(`plain_step`) still execute in parallel across parts.

Release build (`cargo build --release --locked`), Intel Core Ultra 9 285K pinned to P cores
(1T: mask `0x400`, 2T: `0xC00`, 4T: `0x3C00`, 8T and `auto`: `0xC03C03`), binary output
(`--result-format binary`), median of 5 interleaved rounds of `(timing.run_s - timing.output_s) / steps`
in microseconds per step (Date: 2026-12-20). All configurations match bit for bit across
1T, 2T, 4T, 8T, and `auto` (`result.okbin` and `events.csv` SHA-256 verified identical across
thread counts for every model).

### Lumped AC rings and two-area AC networks

- `ring_100_pi`: `benchmarks/models/ring_100_pi.json` extended to 0.2 s (20 000 steps at 10 µs,
  `switching: "grid"`, 483 unknowns, bolted fault at `b50`, 4 action steps). Divided into 4
  parts (cuts `L12`, `L37`, `L62`, `L87`) or 8 parts (`L5`, `L17`, `L30`, `L42`, `L55`, `L67`,
  `L80`, `L92`) by splitting each cut `pi_line` into a `coupled_rl` with `"artificial_line": true`
  plus its shunt capacitors.
- `ring_300_pi`: 300-bus 66 kV ring of 10 km `pi_line` sections with 30 source–transformer
  infeeds and a 1 Ω three-phase fault at `b150` from 0.04 to 0.08 s (1 443 unknowns, 10 000
  steps at 10 µs, `switching: "interpolated"`, 796 action steps). Divided into 4 or 8 parts
  away from `b150` in the same way.
- Two-area 50 Hz AC networks: `examples/artificial_line_two_area.json` (4 buses, 27 unknowns,
  2 parts of 15 and 12 unknowns, 1 Ω fault at `b1`, 10 µs) and a 24-bus two-area feeder
  (2 × 12 buses, 87 unknowns, 2 parts of 45 and 42 unknowns, 1 Ω fault at `a1_6`, 10 µs, 0.2 s,
  953 action steps).

| Model | Parts (largest unknowns) | `sw_by_parts` | Action steps | 1T (µs) | 2T (µs) | 4T (µs) | 8T (µs) | `auto` (µs) | Best vs undivided (vs 1T) | Steady-state / fault max voltage diff |
|---|---|---|---|---:|---:|---:|---:|---:|---|---|
| `ring_100_pi`, undivided | 1 (483) | `false` | 0 / 20k | 20.045 | — | — | — | — | 1.00× (baseline) | baseline |
| `ring_100_pi`, 4 parts (4 artificial lines) | 4 (132) | `false` | 4 / 20k | 19.888 | **11.759** | 13.603 | — | 13.857 | **1.70×** (1.69× at 2T) | `5.13e-6` / 11.6 % (RMS 1.09 %)¹ |
| `ring_100_pi`, 8 parts (8 artificial lines) | 8 (75) | `false` | 4 / 20k | 19.747 | 14.567 | 11.746 | 9.377 | **9.235** | **2.17×** (2.14× at `auto`) | `1.79e-5` / 19.5 % (RMS 1.70 %)¹ |
| `ring_300_pi`, undivided | 1 (1 443) | `false` | 0 / 10k | 68.274 | — | — | — | — | 1.00× (baseline) | baseline |
| `ring_300_pi`, 4 parts (4 artificial lines) | 4 (369) | `false` | 796 / 10k | 61.219 | 51.969 | **40.136** | — | 40.177 | **1.70×** (1.53× at 4T) | **`3.44e-7`** / **`5.57e-6`** (0.0006 %) |
| `ring_300_pi`, 8 parts (8 artificial lines) | 8 (186) | `false` | 796 / 10k | 59.286 | 44.524 | 32.727 | 26.005 | **25.884** | **2.64×** (2.29× at `auto`) | **`4.86e-6`** / **`5.05e-5`** (0.0051 %) |
| Two-area 50 Hz (24 buses), undivided | 1 (87) | `false` | 0 / 20k | 3.439 | — | — | — | — | 1.00× (baseline) | baseline |
| Two-area 50 Hz (24 buses), 2 parts (1 artificial line) | 2 (45) | `false` | 953 / 20k | 3.335 | 3.404 | — | — | 3.363 | 1.03× (1T²) | **`2.00e-5`** / **`0.744 %`** (RMS 0.010 %) |

¹ `ring_100_pi` uses a bolted (0 Ω) fault under `switching: "grid"`; a one-step shift in the
grid-point current-zero clearing time shifts the post-fault transient peak while steady state
stays within `1.8e-5`. Under `switching: "interpolated"` with a 1 Ω fault (`ring_300_pi`,
two-area 24-bus, and `examples/artificial_line_two_area.json`—steady-state diff `8.02e-6`,
fault max diff `0.364 %` at `output_interval_steps: 2` and `0.403 %` undecimated, RMS
`0.014 %`), both steady-state (`≤ 1e-4`) and fault voltage differences (`≤ 1 %`) remain small.
² With 87 unknowns and fewer than 200 work units total, `plain_step` keeps 1 thread because
cross-core synchronization would exceed the per-step solve time; dividing still cuts the
largest matrix in half and keeps 1T/2T/`auto` bit-identical.

### Counter-example: continuous-switching PWM circuits

Replacing even **one** of the eight 50 km `bergeron_line` links in
`benchmarks/models/pwm_inverters_8_divided.json` (86 unknowns, 8 parts, 6 000 steps at 10 µs)
with a `coupled_rl` carrying `"artificial_line": true` (plus its shunt capacitors) sets
`switching_by_parts` to `false` (`"a travel time of one step"`) and disables both per-part
switching (`step_parts`) and windowed multi-step chunks (`L = 15`). Because diodes and PWM
gates are active on every step (`interpolated`: 6 000 / 6 000 action steps; `grid`:
4 380–4 402 / 6 000), the entire circuit falls back to serial whole-circuit stepping:

| Model (8 PWM inverters, 10 µs, 0.06 s) | `sw_by_parts` | Window `L` | 1T (µs) | 4T (µs) | 8T (µs) | `auto` (µs) | 8T change vs physical |
|---|---|---:|---:|---:|---:|---:|---|
| `interpolated`, physical `bergeron_line` (8 links) | `true` | 15 | 19.243 | 8.222 | **6.020** | **5.985** | baseline (3.20× vs 1T) |
| `interpolated`, **1 link replaced by `artificial_line`** (`τ = h`) | `false` | 1 | **57.756** | **57.848** | **57.959** | **57.634** | **9.63× slower** (3.00× slower even at 1T) |
| `grid`, physical `bergeron_line` (8 links) | `true` | 15 | 11.610 | 5.399 | **3.993** | **4.109** | baseline (2.91× vs 1T) |
| `grid`, **1 link replaced by `artificial_line`** (`τ = h`) | `false` | 1 | 12.240 | 13.203 | **13.239** | **13.220** | **3.32× slower** |

- **Scope of artificial lines.** Use `"artificial_line": true` only to decouple large lumped AC
  networks (synchronous machines, rare faults, large `pi_line`/`coupled_rl` cores) where almost
  all steps are quiet (`plain_step`, e.g., 2.17× on 100-bus and 2.64× on 300-bus π-line rings).
  Do not insert a one-step artificial line into circuits with continuous switching (PWM
  inverters, diode or thyristor bridges); keep physical travelling-wave lines (`τ ≥ 2h`, or
  `τ ≥ 3h` for windowed chunks) there instead.
- **Note on `ring_100_pi` 4-part thread count.** Because `plain_step` does not run the
  adaptive `ThreadChoice` search when `switching_by_parts` is `false`, `ring_100_pi` with 4
  parts runs 4 threads under `auto` (`13.857 µs`) even though 2 threads are faster
  (`11.759 µs`) at 132 unknowns per part; with 8 parts or 300 buses, 8 threads / `auto` is the
  fastest configuration.

## Real-time performance: scale limits and per-step latency

This section measures two distinct questions across six representative model families and five
time steps (`h = 1, 5, 10, 20, 50 µs`): (1) how large a network OpenKeito can simulate within
wall-clock real time (`1 s` of simulated time in `<= 1 s` of wall-clock time), and (2) what the
per-step wall-clock latency distribution looks like—including `p99.9`, `p99.99`, and observed
worst-case spikes—on general-purpose operating systems. All measurements use the zero-cost
`StepObserver` / `NoObserver` harness (`crates/openkeito-cli/examples/realtime_bench.rs` and
`scripts/realtime_eval.py`) without altering the production solver hot loop or `work_counts.json`.

### Definitions and measurement setup

Two metrics are reported separately because they correspond to different physical and system
contracts:

1. **Offline real-time factor (`RTF <= 1.0`).**
   `RTF = T_wall / T_sim = mean_step_time / h`. Meeting `RTF <= 1.0` means `1 s` of simulated
   time finishes in at most `1 s` of wall-clock time on average. Multi-step windowed chunks
   (`L >= 2`, up to `L = 16`, active on divided circuits with `threads >= 2` and no cross-part
   controls) and batched result output are valid here because throughput is amortized over
   multiple steps.
2. **Per-step synchronous HIL deadline (`L = 1`).**
   Step-by-step closed-loop hardware-in-the-loop (HIL) synchronization requires completing each
   individual step within `h` before exchanging external I/O. Windowed multi-step chunks
   (`L >= 2`) cannot be used for step-by-step HIL because `step_chunk` commits link ends,
   outputs, and control states only at the end of an `L`-step window (imposing a minimum I/O
   latency of `L · h`, and automatically disabling whenever an external controller hook is
   attached). All per-step latency bounds (`p99.9 <= h` as a soft real-time indicator, and
   observed `steady max <= h`) are therefore measured with chunking explicitly disabled
   (`--max-chunk 1`, `L = 1`). On `L >= 2` rows, `RTF <= 1.0` is evaluated for offline throughput
   only, and the actual chunk wall-clock maximum (`Chunk max` and `Chunk max / (L · h)`) is
   reported in separate columns so amortized per-step values (`T_chunk / L`) are never mistaken
   for single-step HIL deadlines.

**Warm-up vs full-run statistics.** For fixed-thread runs, the first
`W = min(1000, floor(0.05 · N))` steps are excluded from steady-loop statistics (`median`, `mean`,
`p99`, `p99.9`, `p99.99`, `steady max`) so instruction/data caches, worker thread wake-up,
`BergeronLine` `LOCK_ACTIONS = 8` history locking, and the initial 512-step `PartBalance` window
have settled. All physical disturbances (three-phase faults, clearing, and power-reference steps)
are placed at `t >= max(W · h, 0.05 s)` so physical worst-case transients are always included in
the steady-loop statistics. Full-run `all-step max` (`step >= 0`) is also reported alongside
`steady max`.

**Search and confirmation protocol.** For scalable families, Stage 1 brackets and bisects scale
limits using shortened probes, and Stage 2 confirms boundaries at full `T_sim = 1.0 s`
(`1 000 000` steps at `1 µs` down to `20 000` steps at `50 µs`) across 3 interleaved rounds of
`--mode throughput` (`NoObserver`) and `--mode latency` (`StepObserver`), taking the round
median. Any Stage-1 provisional bound that fails Stage-2 confirmation at full `1.0 s` duration is
reported explicitly as `unconfirmed`, and any criterion not met even at the smallest tested scale
is reported as `not met` (`—` in summary tables). Every generated model is validated before
running; all recorded runs passed with 0 validation errors, 0 abnormal terminations, and 0 `W223`
divergence warnings.

**Machines and pinning (Date: 2026-12-21, OpenKeito 0.39.0, model format `"0.24"`, default
`2s-dirk`):**

- **Primary (Windows 11 bare metal).** Intel Core Ultra 9 285K (8 P-cores + 16 E-cores, 24
  logical processors), 63 GB RAM, Windows 11 Pro (Build 26300, native bare metal, no
  virtualization), **Balanced** power plan (measured as configured on the system, not High
  Performance), light background load (3.2–8.2 % CPU before runs), Rust 1.100.0
  (`--release --locked`). Pinned to P-cores: `1T` mask `0x400`, `2T` `0xC00`, `4T` `0x3C00`,
  `8T` and `auto` `0xC03C03`. Audit across all 2 202 raw runs: 100 % `valid == true`, 100 %
  `status == "completed"`, 0 `W223`.
- **Secondary (Linux WSL2).** AMD Ryzen 9 9900X (12 physical cores, 24 threads, two 6-core CCDs,
  64 MiB L3), 47 GB RAM, Linux 6.18 (WSL2, x86_64, glibc 2.43), 99.9–100.0 % idle, Rust 1.100.1
  (`--release --locked`). Pinned with `taskset` to `0x40` (1 physical core, CPU 6 on CCD 0) and
  `0x5555` (8 physical cores, CPUs `0,2,4,6,8,10,12,14`, no SMT: 6 cores on CCD 0 + 2 on CCD 1).
  Audit across all 738 Stage-2 raw runs: 100 % `valid`, 100 % `completed`, 0 `W223`.

**Timer calibration, `NoObserver` parity, and `StepObserver` overhead.**

- On Windows 11, the empty `Instant::now()` pair calibration (`timer_calibration_ns`) has median
  `0 ns` (min `0 ns`, max `0 ns` across all 2 202 runs) because Windows `QueryPerformanceCounter`
  ticks at 10 MHz (`100 ns` quantization); consecutive calls typically fall within the same
  `100 ns` tick, and sub-microsecond single-step timings are quantized to `100 ns`. On Linux WSL2,
  `timer_calibration_ns` is `20.0 ns` (min/median/max `20.0 ns`).
- Production `openkeito run --result-format binary` (`OPENKEITO_EXACT_THREADS=1`, compute time
  `(run_s - output_s) / steps`) matches `realtime_bench --mode throughput` (`NoObserver`) across
  5 interleaved rounds on Windows 11 (median values):

| Case | Config (mask) | Unknowns | Steps | `openkeito run` compute (µs/step) | `throughput + binary` (µs/step) | Diff vs CLI | `throughput + none` (µs/step) | Diff vs CLI | `latency + none` (µs/step) | `StepObserver` overhead (ns/step) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `ring_100_pi` | 1T (`0x400`) | 483 | 6 000 | 20.602 | 20.476 | −0.61 % | 20.595 | −0.03 % | 20.536 | −58.3 |
| `ring_100_bergeron_divided` | 1T (`0x400`) | 483 | 6 000 | 25.497 | 25.595 | +0.38 % | 25.612 | +0.45 % | 25.603 | −9.7 |
| `ring_100_bergeron_divided` | 8T (`0xC03C03`) | 483 | 6 000 | 13.401 | 13.284 | −0.87 % | 13.427 | +0.19 % | 13.417 | −10.5 |
| `pwm_inverters_8_divided` | 1T (`0x400`) | 86 | 2 000 | 19.374 | 19.392 | +0.09 % | 19.354 | −0.11 % | 19.358 | +4.0 |
| `pwm_inverters_8_divided` | 8T (`0xC03C03`) | 86 | 2 000 | 6.673 | 6.446 | −3.41 % | 6.407 | −3.99 % | 6.385 | −21.8 |
| `buck` (1 s at 1 µs, `grid`) | 1T (`0x400`) | 4 | 1 000 000 | 0.145 | 0.150 | +3.29 % | 0.147 | +1.16 % | 0.209 | **+61.7** |

The `NoObserver` path adds zero regression relative to `openkeito run` (the −3.4 to −4.0 %
difference on `pwm_inverters_8_divided` 8T reflects `openkeito run`'s per-column summary
statistics accumulation). Actual `StepObserver` instrumentation overhead (`Instant::now()` × 2
plus push to a pre-allocated `Vec`) is **`+61.7 ns/step`** (`0.147 → 0.209 µs`, `+42.0 %`) on the
1 µs `buck` converter on Windows 11, and median **`+66.2 ns/step`** across all 123 Linux WSL2
cases (`+74.1 ns/step` on 1T; `+79.0 ns/step` on 10 µs `buck` `grid`). On networks taking
`10–50 µs/step`, this is below `0.5 %` and within run-to-run noise. Accordingly, all `RTF <= 1.0`
averages below come from `--mode throughput` (`NoObserver`), while per-step quantiles come from
`--mode latency` (`StepObserver`).

### Scale limits across time steps (1, 5, 10, 20, 50 µs)

Primary environment (Intel Core Ultra 9 285K, Windows 11 Pro, Balanced power plan, P-core masks,
compute-only `O0`, `2s-dirk`, `1.0 s` × 3 interleaved rounds). All travelling-wave ties use 50 km
lines (`tau_1 = 169.3 µs`, `tau_0 = 229.1 µs`, or `tau ≈ 166 µs` for 3-phase `frequency_dependent_line`)
so the same topology supports `switching_by_parts` and windowed chunking across all five time steps
(`L = 16` at `1` and `5 µs`, `L = 15` at `10 µs`, `L = 7` at `20 µs`, `L = 2` at `50 µs`).

**Scalable network families** (each cell reports `max scale (unknowns)` for
`RTF <= 1.0 / p99.9 <= h / steady max <= h`; `—` means `not met` even at minimum scale;
`unconf(N)` means Stage 1 provisionally passed `N` but Stage 2 failed at full `1.0 s`; `Lchunk`
rows evaluate offline `RTF <= 1.0` only):

| Model family | Mode (unit) | `1 µs` (`RTF / p99.9 / max`) | `5 µs` (`RTF / p99.9 / max`) | `10 µs` (`RTF / p99.9 / max`) | `20 µs` (`RTF / p99.9 / max`) | `50 µs` (`RTF / p99.9 / max`) |
|---|---|---|---|---|---|---|
| **1. Passive π-line ring** | `1T` (buses) | `— / — / —` | `25 (132) / 10 (51) / —` | `50 (243) / 20 (99) / —` | `90 (435) / 40 (195) / —` | `220 (1 059) / 10 (51)¹ / —` |
| **1. Artificial-line reference** | `artificial_line 8T` (buses) | `— / — / —` | `— / — / —` | `90 (435) / 20 (99) / —` | `250 (1 203) / 20 (99) / —` | `680 (3 267) / 90 (435) / —` |
| **2a. Bergeron ring** | `auto 1T` (buses) | `— / — / —` | `20 (99) / — / —` | `40 (195) / 10 (51) / —` | `80 (387) / 25 (132) / —` | `200 (963) / 35 (180) / 10 (51)` |
| **2a. Bergeron ring** | `auto 8T L=1` (buses) | `— / — / —` | `10 (51) / — / —` | `70 (339) / 10 (51) / —` | `240 (1 155) / 30 (147) / —` | `740 (3 555) / 15 (84)¹ / 10 (51)` |
| **2a. Bergeron ring** | `auto 8T Lchunk` (buses) | `—` | `10 (51)` | `75 (372)` | `240 (1 155)` | `760 (3 651)` |
| **2b. Frequency-dependent line ring** | `fd_line 1T` (lines) | `— / — / —` | `2 (15) / — / —` | `5 (24) / — / —` | `12 (57) / 7 (36) / —` | `30 (129) / 7 (36) / unconf(5)²` |
| **2b. Frequency-dependent line ring** | `fd_line 8T` (lines) | `— / — / —` | `2 (15) / — / —` | `10 (45) / — / —` | `29 (126) / 6 (33) / unconf(2)²` | `104 (441) / 9 (42) / 4 (21)` |
| **3a. Multi-machine synchronous** | `pi 1T` (machines) | `— / — / —` | `2 (81) / — / —` | `5 (153) / 2 (81) / —` | `10 (273) / 4 (129) / —` | `24 (609) / 1 (57)¹ / —` |
| **3a. Multi-machine synchronous** | `bergeron 8T L=1` (machines) | `— / — / —` | `2 (81) / — / —` | `8 (225) / 3 (105) / —` | `23 (585) / 5 (153) / —` | `64 (1 569) / 8 (225) / —` |
| **3a. Multi-machine synchronous** | `bergeron 8T Lchunk` (machines) | `—` | `2 (81)` | `8 (225)` | `23 (585)` | `64 (1 569)` |
| **4. Averaged GFL converter** | `shared 1T` (units) | `1 (18) / — / —` | `9 (90) / 3 (36) / —` | `17 (162) / 6 (63) / —` | `35 (324) / 10 (99) / —` | `80 (729) / 16 (153) / 7 (72)` |
| **4. Averaged GFL converter** | `divided 8T L=1` (units) | `— / — / —` | `6 (111) / — / —` | `13 (237) / 5 (93) / —` | `31 (561) / 7 (129) / —` | `84 (1 515) / 15 (273) / 3 (57)` |
| **4. Averaged GFL converter** | `divided 8T Lchunk` (units) | `—` | `5 (93)` | `13 (237)` | `31 (561)` | `84 (1 515)` |
| **6. GFM converter (LC + VI)** | `lc_shared 1T` (units) | `— / — / —` | `1 (24) / — / —` | `3 (54) / 1 (24) / —` | `6 (99) / 3 (54) / —` | `16 (249) / 5 (84) / —` |
| **6. GFM converter (LC + VI)** | `lc_divided 8T L=1` (units) | `— / — / —` | `— / — / —` | `8 (267) / — / —` | `16 (531) / 3 (102) / —` | `44 (1 455) / 8 (267) / unconf(4)²` |
| **6. GFM converter (LC + VI)** | `lc_divided 8T Lchunk` (units) | `—` | `—` | `8 (267)` | `16 (531)` | `40 (1 323)` |

Across the 200 scalable search cells, 102 were `confirmed`, 95 were `not met` (predominantly at
`h = 1 µs`, where only 1 shared GFL converter met `RTF <= 1.0`, and under `steady max <= h`,
where fault refactorization plus general-purpose OS preemption produces `100–700 µs` single-step
spikes), and 3 were `unconfirmed`:

- ¹ **Non-monotonic `p99.9` at `50 µs`.** At `50 µs`, a `1.0 s` run has `20 000` steps (`19 000`
  steady steps), so `p99.9` is the 19th–20th slowest step. Fault-application/clearing
  refactorizations, operating-point iterations, and Windows timer-interrupt jitter therefore occupy
  a larger quantile fraction at `50 µs` than at `10–20 µs` (`100 000` / `50 000` steps), yielding
  smaller confirmed `p99.9` scales on `pi_ring 1T` (10 vs 40 buses), `bergeron auto 8T L=1` (15 vs
  30 buses), and `sync_machine pi 1T` (1 vs 4 machines).
- ² **All 3 `unconfirmed` Stage-2 cases (Windows 11):**
  - `fd_line 8T`, `20 µs`, `max`: Stage-1 provisional `2` lines; Stage-2 full `1.0 s` run gave
    `RTF = 0.177`, `p99.9 = 6.3 µs`, `steady max = 47.7 µs > 20 µs`.
  - `fd_line 1T`, `50 µs`, `max`: Stage-1 provisional `5` lines (last Stage-2 attempt `2` lines);
    full `1.0 s` run gave `RTF = 0.095`, `p99.9 = 8.8 µs`, `steady max = 68.2 µs > 50 µs`.
  - `gfm lc_divided 8T L=1`, `50 µs`, `max`: Stage-1 provisional `4` units (last Stage-2 attempt
    `2` units); full `1.0 s` run gave `RTF = 0.104`, `p99.9 = 9.1 µs`,
    `steady max = 70.6 µs > 50 µs`.
  All three reflect rare single-step spikes (`48–71 µs`) that did not occur during the shorter
  Stage-1 probe but appeared within `1.0 s`.

**Discrete and standard reference models (Windows 11, compute-only `O0`, `1.0 s` × 3 rounds):**

- **6-conductor phase-domain line (`phase_domain_line`, 1 line, 24 unknowns, 1T).** Average step
  time is nearly constant across time steps (`7.42–7.51 µs/step`): `RTF = 7.453` (`1 µs`),
  `1.491` (`5 µs`), **`0.744`** (`10 µs`), **`0.371`** (`20 µs`), and **`0.150`** (`50 µs`),
  meeting `RTF <= 1.0` from `h >= 10 µs`. Steady `p99.9` is `10.1–10.6 µs` (`p99.9 <= h` from
  `20 µs`), and `steady max` is `79.1–320.4 µs`.
- **IEEE 9 / 39 / 118 synchronous-machine benchmarks** (`openkeito.pandapower`, `pi_line`
  undivided, 1T, AVR + governor + 3-phase fault; cells show `RTF / mean / p99.9 / steady max` in
  `µs`):

| System | Unknowns | `1 µs` | `5 µs` | `10 µs` | `20 µs` | `50 µs` |
|---|---:|---|---|---|---|---|
| **IEEE 9** (2 machines) | 36 | `1.635` / 1.63 / 3.10 / 171.0 | **`0.330`** / 1.65 / **3.30** / 145.7 | **`0.165`** / 1.65 / **3.50** / 204.4 | **`0.085`** / 1.69 / **3.50** / 103.7 | **`0.036`** / 1.80 / **4.10** / **44.9** |
| **IEEE 39** (9 machines) | 225 | `10.295` / 10.29 / 15.70 / 1 327.0 | `2.064` / 10.32 / 14.50 / 877.2 | `1.050` / 10.50 / 17.30 / 180.0 | **`0.532`** / 10.64 / **18.70** / 196.9 | **`0.222`** / 11.10 / **22.60** / 199.4 |
| **IEEE 118** (53 machines) | 480 | `46.105` / 46.11 / 68.50 / 3 719.6 | `9.334` / 46.67 / 68.30 / 945.0 | `4.812` / 48.12 / 73.90 / 3 624.8 | `2.437` / 48.74 / 78.20 / 737.3 | `1.028` / 51.42 / 89.50 / 748.4 |

  IEEE 9 meets both `RTF <= 1.0` and `p99.9 <= h` from `5 µs` and `steady max <= h` at `50 µs`
  (`44.9 µs`); IEEE 39 sits right at the `10 µs` real-time boundary (`RTF = 1.050`) and passes
  both `RTF` and `p99.9` from `20 µs`; IEEE 118 (53 machines, undivided 1T) sits right at the
  `50 µs` boundary (`RTF = 1.028`, `51.42 µs/step`).
- **Buck converter (`examples/buck.json` / `buck_interpolated.json`, 10 kHz PWM, 4 unknowns, 1T).**
  Meets `RTF <= 1.0` at all five time steps: `grid` runs at `0.15 µs` (`RTF 0.148`) at `1 µs`,
  `0.22 µs` (`0.044`) at `5 µs`, `0.31 µs` (`0.031`) at `10 µs`, `0.48 µs` (`0.024`) at `20 µs`,
  and `0.97 µs` (`0.019`) at `50 µs`; `interpolated` runs at `0.22 µs` (`0.222`) at `1 µs`,
  `0.37 µs` (`0.075`) at `5 µs`, `0.56 µs` (`0.056`) at `10 µs`, `0.93 µs` (`0.046`) at `20 µs`,
  and `1.75 µs` (`0.035`) at `50 µs`. Both meet `p99.9 <= h` from `5 µs` (`1.50` / `2.40 µs`),
  while `steady max` is `560.6–590.9 µs` (`not met` at all time steps; see the `stats.events`
  analysis below).
- **Three-phase two-level PWM inverters** (`K ∈ {1, 2, 4, 8, 16, 32}`, 2450 Hz carrier, 50 km
  `bergeron_line` links; cells show max `K (unknowns)` for `RTF <= 1.0 / p99.9 <= h / max <= h`;
  `Lchunk` rows evaluate offline `RTF <= 1.0` only):

| Switching | Mode | `1 µs` | `5 µs` | `10 µs` | `20 µs` | `50 µs` |
|---|---|---|---|---|---|---|
| `grid` | `1T` | `1 (16) / — / —` | `4 (46) / — / —` | `4 (46) / 1 (16) / —` | `8 (86) / 2 (26) / —` | `16 (172) / 4 (46) / —` |
| `grid` | `8T L=1` | `— / — / —` | `2 (26) / — / —` | `8 (86) / — / —` | `16 (172) / 2 (26) / —` | `32 (344) / 4 (46) / —` |
| `grid` | `8T Lchunk` | `—` | `2 (26)` | **`16 (172)`** | **`32 (344)`** | **`32 (344)`** |
| `interpolated` | `1T` | `1 (16) / — / —` | `2 (26) / — / —` | `2 (26) / — / —` | `4 (46) / — / —` | `4 (46) / 1 (16) / —` |
| `interpolated` | `8T L=1` | `— / — / —` | `2 (26) / — / —` | `4 (46) / — / —` | `8 (86) / — / —` | `16 (172) / 2 (26) / —` |
| `interpolated` | `8T Lchunk` | `—` | **`8 (86)`** | **`16 (172)`** | **`16 (172)`** | **`16 (172)`** |

  On continuous-switching PWM circuits, windowed chunking (`L >= 2`) dramatically raises the
  offline real-time scale limit: at `h = 10 µs` (`L = 15`), `interpolated` 8-inverter RTF drops
  from `1.846` (`1T`) to `1.175` (`8T L=1`) to **`0.546`** (`8T L=15`, `3.38×` vs `1T`), raising
  the `RTF <= 1.0` ceiling from `2` to `4` to `16` inverters. On fault-dominated networks
  (Bergeron ring, synchronous machines, averaged GFL, GFM), almost all steps are quiet
  (`plain_step`), so `8T L=1` and `8T Lchunk` yield virtually identical limits.
- **Model and solver variant sensitivities (Windows 11, `10 µs`):**
  - *Integration method (`pi_ring` 100 buses, 483 unknowns, 1T):* `trapezoidal` runs in
    `10.62 µs/step` (`RTF 1.062`) vs `20.03 µs/step` (`RTF 2.003`) for `2s-dirk` (`1.89×` faster,
    single-stage).
  - *Linear solver (`pwm` 8 inverters, `interpolated`, 86 unknowns):* `"linear_solver": "dense"`
    removes Part 0's 16-unknown sparse-LU asymmetry (`1T`: `18.47 → 17.02 µs`, `−7.9 %`; `8T L=1`:
    `11.61 → 10.21 µs`, `−12.1 %`; `8T L=15`: `5.49 → 4.25 µs`, `−22.5 %`).
  - *GFM variant (8 units, `10 µs`):* VSM without LC filter runs `2.27×` faster on shared 1T
    (`10.56` vs `23.93 µs`) and `1.29×` faster on divided `8T L=1` (`7.13` vs `9.18 µs`) than the
    LC-filter + virtual-impedance model.

### Per-step latency distribution at representative scales

Primary environment (Windows 11 bare metal, compute-only `O0`, `1.0 s` × 3 rounds, fixed threads).
For `L >= 2` windowed rows, `Median` through `All-step max` are amortized per step (`T_chunk / L`),
and the actual chunk wall-clock maximum is reported in `Chunk max` and `Chunk max / (L · h)`:

| Model | Scale (unknowns) | `h` (µs) | Mode (`T, L`) | `RTF` (NoObs) | Mean (µs) | Median (µs) | `p99` (µs) | `p99.9` (µs) | `p99.99` (µs) | Steady max (µs) | All-step max (µs) | Chunk max (µs) | `Chunk max / (L·h)` |
|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Passive π-line ring | 50 buses (243) | 10 | `1T, L=1` | 0.928 | 9.28 | 9.20 | 10.60 | 12.60 | 83.40 | 377.60 | 377.60 | — | — |
| Passive π-line ring | 220 buses (1 059) | 50 | `1T, L=1` | 0.899 | 44.95 | 43.40 | 48.10 | 76.10 | 1 447.70 | 1 661.50 | 1 661.50 | — | — |
| Artificial-line ring | 680 buses (3 267) | 50 | `8T, L=1` | 0.870 | 43.52 | 42.00 | 47.90 | 103.00 | 356.80 | 399.20 | 399.20 | — | — |
| Bergeron ring (`auto`) | 70 buses (339) | 10 | `8T, L=1` | 0.896 | 8.96 | 9.00 | 10.80 | 16.80 | 105.00 | 278.90 | 278.90 | — | — |
| Bergeron ring (`auto`) | 740 buses (3 555) | 50 | `8T, L=1` | 0.894 | 44.72 | 43.00 | 52.10 | 130.00 | 400.90 | 498.00 | 498.00 | — | — |
| FD line ring | 104 lines (441) | 50 | `8T, L=1` | 0.964 | 48.22 | 47.30 | 56.00 | 129.20 | 298.70 | 366.90 | 400.20 | — | — |
| Phase-domain line (6-cond.) | 1 line (24) | 10 | `1T, L=1` | 0.744 | 7.44 | 7.40 | 8.10 | 10.30 | 33.50 | 126.80 | 126.80 | — | — |
| Multi-machine sync. (`bergeron`) | 8 machines (225) | 10 | `8T, L=1` | 0.880 | 8.80 | 7.90 | 11.50 | 27.20 | 109.00 | 327.50 | 327.50 | — | — |
| Multi-machine sync. (`bergeron`) | 64 machines (1 569) | 50 | `8T, L=1` | 0.865 | 43.27 | 39.30 | 61.60 | 120.50 | 190.20 | 388.80 | 748.10 | — | — |
| IEEE 9 (2 machines, `pi`) | 9 buses (36) | 50 | `1T, L=1` | 0.036 | 1.80 | 1.60 | 2.90 | 4.10 | 29.80 | 44.90 | 44.90 | — | — |
| IEEE 39 (9 machines, `pi`) | 39 buses (225) | 20 | `1T, L=1` | 0.532 | 10.64 | 10.30 | 17.00 | 18.70 | 135.10 | 196.90 | 196.90 | — | — |
| Averaged GFL (`shared`) | 17 units (162) | 10 | `1T, L=1` | 0.908 | 9.08 | 9.10 | 10.30 | 12.50 | 65.00 | 183.20 | 183.20 | — | — |
| Averaged GFL (`divided`) | 84 units (1 515) | 50 | `8T, L=1` | 0.919 | 45.95 | 45.20 | 63.90 | 122.20 | 265.00 | 447.30 | 2 779.80 | — | — |
| GFM (`lc_divided`) | 8 units (267) | 10 | `8T, L=1` | 0.903 | 9.03 | 9.00 | 16.20 | 29.60 | 99.00 | 331.00 | 331.00 | — | — |
| GFM (`lc_divided`) | 44 units (1 455) | 50 | `8T, L=1` | 0.939 | 46.96 | 45.30 | 63.60 | 108.30 | 284.80 | 500.40 | 2 037.20 | — | — |
| Buck (`interpolated`) | 1 unit (4) | 1 | `1T, L=1` | 0.222 | 0.22 | 0.20 | 1.80 | 2.00 | 4.00 | 590.90 | 590.90 | — | — |
| PWM inverters (`interpolated`) | 8 units (86) | 10 | `8T, L=1` | 1.175 | 11.75 | 10.70 | 24.20 | 44.60 | 131.20 | 4 861.70 | 4 861.70 | — | — |
| PWM inverters (`interpolated`) | 8 units (86) | 10 | `8T, L=15` | 0.546 | 5.46 | 4.93 | 7.33 | 20.58 | 325.38 | 325.38 | 325.38 | 4 882.50 | 32.550 |
| PWM inverters (`interpolated`) | 16 units (172) | 10 | `8T, L=15` | 0.975 | 9.75 | 9.59 | 12.51 | 30.40 | 656.99 | 656.99 | 656.99 | 9 855.90 | 65.706 |
| PWM inverters (`interpolated`) | 32 units (344) | 10 | `8T, L=1` | 3.477 | 34.77 | 33.60 | 54.60 | 102.40 | 217.70 | 19 452.00 | 19 452.00 | — | — |

Two solver-internal mechanisms dominate the observed tail spikes on Windows 11:

- **Unbounded `stats.events` `Vec` doubling reallocation (up to `18.6–19.9 ms`).** In every
  switching-converter run on Windows 11, `steady max` scales strictly linearly with inverter count
  and hits the exact step across all 3 rounds where the cumulative `event_count` crosses a power
  of two (`2^k -> 2^(k+1)` capacity doubling and heap copy):
  - `buck` (`40 001` events): crosses `2^15 = 32 768` at step `819 179–819 180` (`1 µs`) /
    `81 917` (`10 µs`) → **`575.9–590.9 µs`**.
  - `pwm` (`interpolated`, `10 µs`, 1T): 1 unit (`45 607` events, `2^15` at step `71 840`) →
    **`579.9 µs`**; 2 units (`91 011`, `2^16` at step `72 004`) → **`1 160.5 µs`**; 4 units
    (`181 419`, `2^17` at step `72 241`) → **`2 417.8 µs`**; 8 units (`362 271`, `2^18 = 262 144`
    at step `72 355`) → **`4 693.6 µs`** (`8T L=1`: `4 861.7 µs`; `8T L=15` `chunk_max`:
    `4 882.5 µs`); 16 units (`724 129`, `2^19` at step `72 399`) → **`9 405.7 µs`** (`8T L=15`
    `chunk_max`: `9 855.9 µs`); 32 units (`1 449 657`, `2^20 = 1 048 576` at step `72 327`) →
    **`18 649.9 µs`** (`18.65 ms`; `50 µs` `grid`: `18.42 ms`; `50 µs` `interpolated`:
    `18.58 ms`; `8T L=1` `10 µs`: `19.45 ms`; `8T L=15` `10 µs` `chunk_max`: `19.92 ms`).
  This reallocation spike is the primary reason `steady max <= h` is `not met` for every
  switching-converter configuration. These are times of 0.39.0. A run into a directory has since
  come to write its events to `events.csv` whenever 4,096 of them wait and no longer keeps them
  (#320, #332): its longest pause is shorter, but the steps that write the events are slow
  instead ([below](#the-output-thread-the-search-for-threads-and-lighter-csv-text)).
  `realtime_bench` still keeps every event in memory, so it still shows the reallocation and not
  those steps.
- **Runtime `threads: "auto"` re-probing (`ThreadChoice`, up to `+62.7 %` `p99.9`).** Because
  `ThreadChoice` re-runs its multi-candidate search every `16 384` steps (6 times in a `100 000`-step
  run at `10 µs`), intentionally probing slower thread counts including `1T`, `threads: "auto"`
  materially inflates `p99.9` compared to a fixed thread count on the same 8 P-core mask
  (`0xC03C03`, Windows 11, `1.0 s` × 3 rounds):

| Model (`h`, `L`) | `1T` (`0x400`) mean / `p99.9` (µs) | `2T` (`0xC00`) mean / `p99.9` (µs) | `4T` (`0x3C00`) mean / `p99.9` (µs) | `8T` (`0xC03C03`) mean / `p99.9` (µs) | `auto` (`0xC03C03`) mean / `p99.9` (µs) | `auto` vs fixed `8T` (`ThreadChoice` runs) |
|---|---|---|---|---|---|---|
| `bergeron_100` (`10 µs`, `L=1`, 7 parts) | 23.26 / 30.60 | 18.92 / 25.40 | 13.50 / 20.50 | **9.96** / 22.80 | 10.16 / **35.70** | `p99.9` **+56.6 %** (`6` searches) |
| `bergeron_300` (`50 µs`, `L=1`, 21 parts) | 69.20 / 115.10 | 45.68 / 67.80 | 33.19 / 48.00 | **23.05** / 91.40 | 23.34 / 89.70 | `p99.9` −1.9 % (`2` searches at `50 µs`) |
| `pwm_8_interp` (`10 µs`, `L=1`) | 18.47 / 45.00 | 17.34 / 42.30 | 13.74 / 36.40 | **11.61** / 42.60 | 11.76 / **54.50** | `p99.9` **+27.9 %**, `p99.99` **+39.0 %** (`6`) |
| `pwm_8_interp` (`10 µs`, `L=15`) | — | 12.20 / 25.85 | 7.58 / 16.10 | **5.49** / 16.72 | 5.39 / **27.20** | `p99.9` **+62.7 %** (`6` searches) |
| `sync_machine_8_bg` (`10 µs`, `L=1`) | — | — | — | **8.49** / 27.80 | 10.04 / **35.60** | converged to 6T (+18.2 % mean, +28.1 % `p99.9`, `6`) |
| `gfl_16_div` (`10 µs`, `L=1`) | — | — | — | **10.45** / 32.20 | 10.67 / **38.20** | `p99.9` **+18.6 %** (`6` searches) |
| `gfm_lc_8_div` (`10 µs`, `L=1`) | — | — | — | **9.04** / 30.30 | 9.23 / 31.90 | `p99.9` +5.3 % (`6` searches) |

  On another computer the difference between `"auto"` and 8 fixed threads could not be measured
  ([below](#the-output-thread-the-search-for-threads-and-lighter-csv-text)). A run whose steps must
  all be short can use a fixed thread count when the fast number is known. The
  fixed counts of this table were set with `Simulator::use_threads` (`realtime_bench --threads N`).
  In `openkeito run` a number, `--threads N` or `"threads": N`, is only the largest count that the
  search may choose, and the search goes on every `16 384` steps.
  `--thread-search off` runs with `N` threads (at most one per logical processor and one per
  part) and no search. `--thread-search once` searches near the start only and is not
  recommended: it can keep a slow number to the end (same section).

### Effect of result output (compute-only vs binary OKBIN vs CSV)

Comparison across five output conditions—`O0` (`none`, compute-only), `O1` (`binary` OKBIN v1,
`interval = 1`), `O2` (`binary`, `interval = 10`), `O3` (`csv`, `interval = 1`), and `O4`
(`csv`, `interval = 10`)—on Windows 11 (`1.0 s` × 3 interleaved rounds, `RTF = wall_run_s / T_sim`):

| Model (`h`, columns, mode) | `O0` none (`RTF / p99 / p99.9 / max` µs) | `O1` binary `iv=1` (`RTF / p99 / p99.9 / max` µs) | `O2` binary `iv=10` (`RTF / p99 / p99.9 / max` µs) | `O3` csv `iv=1` (`RTF / p99 / p99.9 / max` µs) | `O4` csv `iv=10` (`RTF / p99 / p99.9 / max` µs) |
|---|---|---|---|---|---|
| `buck` (`1 µs`, 5 cols, 1T) | `0.147` / 0.9 / 1.1 / 591.2 | `0.166` / 1.0 / 1.8 / 591.6 | `0.142` / 0.9 / 1.1 / 583.4 | **`0.943`** / 1.0 / **`205.2`** / 1 050.6 | `0.220` / 1.0 / 1.1 / 712.3 |
| `pi_ring_100` (`10 µs`, 7 cols, 1T) | `2.014` / 22.4 / 26.0 / 716.0 | `1.998` / 22.5 / 27.4 / 750.7 | `2.007` / 22.3 / 26.6 / 779.9 | `2.066` / 22.9 / **`229.3`** / 1 071.5 | `1.993` / 22.3 / 39.3 / 655.2 |
| `pi_ring_100` (`50 µs`, 7 cols, 1T) | `0.405` / 22.3 / 40.7 / 588.4 | `0.411` / 22.3 / 49.3 / 663.2 | `0.405` / 22.3 / 36.5 / 594.4 | `0.422` / 22.9 / **`229.7`** / 618.5 | `0.407` / 22.2 / 65.3 / 591.4 |
| `pi_ring_100_wide` (`10 µs`, **97 cols**, 1T) | `2.044` / 22.5 / 26.0 / 720.5 | `2.057` / 23.1 / **87.8** / 2 732.2 | `2.010` / 22.4 / 31.0 / 902.9 | **`3.549`** / 23.1 / **`3 976.1`** / 6 359.2 | `2.157` / 22.6 / 44.5 / **4 132.0** |
| `sync_machine_4` (`10 µs`, 11 cols, 1T) | `0.693` / 10.4 / 12.4 / 199.3 | `0.694` / 10.6 / 13.9 / 499.3 | `0.687` / 10.3 / 12.7 / 541.0 | `0.828` / 10.9 / **`372.3`** / 561.7 | `0.705` / 10.4 / 13.1 / 436.0 |
| `gfl_8` (`10 µs`, 12 cols, 1T) | `0.430` / 4.9 / 6.9 / 306.6 | `0.433` / 5.1 / 8.4 / 466.1 | `0.433` / 4.9 / 7.4 / 1 041.0 | `0.634` / 5.2 / **`533.1`** / 873.6 | `0.449` / 5.0 / 7.5 / 590.2 |
| `pwm_8_interp` (`10 µs`, 6 cols, 8T `L=15`) | `0.533` / 7.3 / 19.7 / 324.2 | `0.535` / 7.5 / 24.1 / 326.8 | `0.529` / 7.3 / 24.6 / 330.3 | `0.661` / 26.3 / 30.8 / 330.3 | `0.546` / 7.8 / 29.4 / 325.1 |

- **OKBIN v1 (`O1` / `O2`).** Writing every step (`O1`) adds `0–13 %` to average RTF (`+0.6 %`
  even at 97 columns) and adds only `0.7–8.6 µs` to `p99.9` at 5–12 columns (`+61.8 µs` at 97
  columns). Decimating to `interval = 10` (`O2`) matches compute-only `O0` on both RTF and `p99.9`.
- **CSV (`O3` / `O4`) and `OUTPUT_BATCH = 256`.** Because the solver buffers `OUTPUT_BATCH = 256`
  rows and calls the output sink synchronously on the solver thread every 256th emitted row
  (`0.39 %` of steps at `interval = 1`), **`p99` stays virtually unchanged while `p99.9` jumps to
  `205.2 µs` (5 columns) through `3 976.1 µs` (97 columns)** under `O3`. Decimating CSV to
  `interval = 10` (`O4`) restores average RTF and `p99.9`, but a synchronous 256-row flush still
  fires every 2 560 steps (`steady max = 4 132.0 µs` at 97 columns).
- **`--output-thread`.** `openkeito run --output-thread` (`realtime_bench --output-thread`) takes
  the text and the writing out of the steps
  ([model.md](model.md#writing-the-rows-on-a-thread-of-their-own)). It is off by default and is
  not in this table; the next section measures it.
- **What has changed since.** The table is of 0.39.0. The text of the CSV files has since become
  lighter (#330), which shortens the steps that write CSV; the next section has the new times.

### The output thread, the search for threads and lighter CSV text

What the changes of 0.40.0 do to the steps and to the time of a run: lighter CSV text and
`--output-thread` (#330), `--thread-search` (#331) and switching events written during the run
(#332). Measured on 2026-12-24.

**What to use.**

- Usually no option. Where writing CSV takes much of the time, a run takes 23 to 41 % less time
  than with 0.39.2; for the other runs no difference could be measured.
- For short steps, first `--result-format binary`. When the rows must be CSV, add
  `--output-thread`, and use one solver thread fewer than the process may use P cores. With binary
  rows it helps only where a circuit switches often ([below](#the-switching-events-on-the-output-thread)).
- `--thread-search once` is not recommended. When the fast number of threads is known, use
  `--threads N --thread-search off`; otherwise keep the default, `repeat`.

**Conditions.** Windows 11, Intel Core i9-12900K, power plan High performance, files on the
internal NVMe drive. The programs are not the released ones, which are built with MSVC: they
were built for `x86_64-pc-windows-gnu` (Rust 1.100.1, `--release --locked`), all in the same way,
and the absolute times of the released program can differ. "0.39.2" is that version, and "new" is
a development version of 0.40.0 with the changes named above; both have the same small addition for
measuring. The models are those of `scripts/realtime_eval.py` for 1.0 s of simulated time with
every step recorded: `buck` at 1 µs, the others at 10 µs; `pi_100` has 7 columns and
`pi_100_wide` 97. One solver thread was pinned to one P core (mask `0x400`), one solver thread
with the output thread to two (`0x1400`), and 8 threads to the 8 P cores, one each (`0x5555`).
Versions and options were run in turn, 7 times each unless a table says otherwise. Values are the
median of the runs, with the smallest and the largest in brackets. The first 1,000 steps are left
out, except for the pauses of the reallocation. At the start and end of the runs Windows was
1.7 to 8.9 % busy; the virus scanner was on and took about 30 % of one core. No run failed, and the
result files of the runs compared were the same (for runs without output only the numbers of
steps and events were compared). The 99.9th percentile of 8 threads without output moved by 0 to
28 % between runs of the same program, so small differences of it say nothing.

**Steps that write 256 rows** (µs):

| Change | Model and threads | Before | After |
|---|---|---:|---:|
| Lighter CSV text | `buck`, 1 thread | 237.9 [236.4, 243.6] | 103.6 [102.1, 104.2] |
| Lighter CSV text | `pi_100_wide`, 1 thread | 4,643 [4,622, 4,753] | 2,092 [2,077, 2,158] |
| `--output-thread`, CSV | `pwm_8`, 7 threads | 184.5 [182.6, 185.7] | 23.9 [23.6, 24.5] |
| `--output-thread`, CSV | `pi_100_wide`, 1 thread on 2 P cores | 2,120 | 1,209 [39, 2,073]: not decided |
| `--output-thread`, CSV | `pi_100`, 1 thread on 2 P cores | 126 | 142: no gain |
| `--output-thread`, binary | `pi_100_wide`, 1 thread on 2 P cores | 89.1 [87.2, 93.7] | 104.9 [38.5, 113.4]: no gain measured |

For `pwm_8` on 7 threads the 99.9th percentile of all steps went from 210.2 [204.4, 220.1] to
76.9 [70.8, 86.2] µs with `--output-thread`. With 8 solver threads, which leave the output thread
no P core of its own, it changed by −7.5 %, but the runs lie between 188 and 424 µs.

**How many processors `--output-thread` needs on Windows.** `pi_100_wide`, CSV, one solver thread;
only the processors that the process may use differ (7 runs each, µs):

| Processors | Steps that write 256 rows, smallest to largest of the runs | 99.9th percentile of the steps, median |
|---|---:|---:|
| 2 P cores | 39 to 2,143 | 2,196 |
| 3 P cores | 40 to 2,115 | 2,100 |
| 8 P cores | 35 to 39 | 100 |
| not restricted | 35 to 38 | 94 |

In the runs in which it does not help, the step takes about 2,100 µs, as long as when the solver
writes the rows itself, and the solver waited for a free block at most 5 times, so waiting does not
explain it. Windows wakes the output thread on the processor of the solver, which then stands
still until the rows are written; since #366 the thread keeps off that processor, and these times
are those before it ([below](#the-switching-events-on-the-output-thread)). 8 P cores are no guarantee: in another
7 runs each, it did not help once for `pi_100_wide` (777 µs) and twice for `pi_100` (about
140 µs), both with CSV.

**Time of a run**, `openkeito run` from its start to its end (s):

| Model, rows, threads | 0.39.2 | New | New, `--output-thread` |
|---|---:|---:|---:|
| `pi_100_wide`, CSV, 1 | 4.284 [4.244, 4.313] | 3.293 [3.274, 3.319] (−23 %) | 2.952 [2.625, 3.081] |
| `buck`, CSV, 1 | 1.316 [1.297, 1.334] | 0.782 [0.772, 0.869] (−41 %) | 0.499 [0.472, 0.644] |
| `pwm_8`, binary, 8 | 0.962 [0.946, 1.043] | 0.995 [0.986, 1.051]: no difference measured | — |
| `bergeron_100`, CSV, 8 | 1.237 [1.203, 2.337] | 1.186 [1.138, 1.956]: no difference measured | — |
| `pwm_32`, binary, 8 | 3.139 [3.008, 4.328] | 3.253 [3.178, 4.517]: no difference measured | — |

"No difference measured" means that the ranges overlap. The first run of `bergeron_100` and of
`pwm_32` took 1.4 to 1.9 times as long as the others with both versions, for a reason not
looked for; it is in the ranges. Writing took 43 % of the time of `pi_100_wide` before and 25 %
now, and 73 % and 57 % of that of `buck`. The median step without output differs by −0.6 to
+1.7 % between the versions (6 cases).

**Switching events written during the run (#332)**, binary rows:

| `pwm_32` | Before | After |
|---|---:|---:|
| Longest pause of a reallocation (ms) | 10.40 [10.33, 10.90] | 1.77 [1.73, 1.79] |
| 99.9th percentile of the steps (ms) | 0.44 [0.42, 0.55] | 1.66 [1.64, 1.68] |

The pause is that of one solver thread; with 8 it went from 10.68 to 1.90 ms. The largest memory of
the run went from 160 to 25 MiB from 0.39.2 to the new version (`pwm_8`: 47 to 12 MiB).

The longest pause is shorter, but the 99.9th percentile is longer: writing 4,096 events takes one
step about 1.6 ms, and 353 of the 100,000 steps of `pwm_32` do so (1.61 ms; `pwm_8` 1.49 ms,
`buck` 1.27 ms). In that version these steps stayed with `--output-thread`, because the solver
thread wrote `events.csv`; since #366 the output thread writes it. The times of the pauses and
steps are those of the version of #332; in the version with all the changes only the code was looked
at, and it is the same there. Making room for
the next events at once after each write (#333) made no difference that could be measured, and was
not taken.

**The search for threads.** 20 runs with `--thread-search once`, sorted by the number of
threads chosen, beside 5 runs held on that number:

| Model | Threads chosen (runs) | Median step (µs) | Median step held on that number (µs) | Time of the solution (s) |
|---|---|---:|---:|---:|
| `bergeron_100` | 7 (15) | 10.9 | 10.5 | 1.14 |
| `bergeron_100` | 6 (2) | 14.7 | 14.7 | 1.51 |
| `bergeron_100` | 4 (3) | 16.0 | 15.5 | 1.64 |
| `pwm_8` | 8 (11) | 17.0 | 17.0 | 1.79 |
| `pwm_8` | 6 (3) | 19.3 | 19.4 | 2.02 |
| `pwm_8` | 4 (6) | 20.2 | 19.9 | 2.18 |

- `once` kept a slow number in 5 of 20 runs of `bergeron_100` and 9 of 20 of `pwm_8`, and those
  runs took 12 to 45 % longer. With `repeat` the first search missed as well, in 8 of 10 runs, but
  the second or third one came back to 7 and 8 threads. A guess: the first search
  ends after 220 to 770 steps, when the run has not settled yet and the segments are short.
- That `once` makes the slowest steps shorter than `repeat` could not be shown: the 99.9th
  percentile differs by +0.7 % (`bergeron_100`) and −13 % (`pwm_8`), with ranges that overlap.
- `off` cannot be told from 8 fixed threads: the median step is within 1 %, and the ranges of the
  99.9th percentile overlap. Nor can `"auto"`: +7 % (`bergeron_100`) and −1 % (`pwm_8`)
  in the 99.9th percentile, with ranges that overlap. The table of the
  [section above](#per-step-latency-distribution-at-representative-scales), from another computer,
  shows larger differences.

Not measured: the released MSVC build, E cores and laptops, and `once` in a run whose load changes
on the way.

### The switching events on the output thread

What `--output-thread` does since it writes the switching events too and, on Windows, keeps off the
processor of the solver (#366). Measured on 2026-12-30 beside the version before it; the result files
were the same in all runs.

**Conditions.** The computer, the compiler and the options of the section above. The model is
`pwm_32` (32 inverters, 10 µs, 1.0 s, 1,450,233 switching events) with binary rows of every step and
`--output-thread`; 9 runs each, in turn. "Hand-over" is the median time of the steps that hand
4,096 events over. Values are the median of the runs, with the smallest and the largest in brackets;
the whole run is the median of its ratios to the run of the version before in the same round.

| Solver threads on | Version | 99.9th percentile (ms) | Hand-over (ms) | Longest step (ms) | Whole run |
|---|---|---:|---:|---:|---:|
| 1 on 2 P cores | before | 2.260 [2.244, 2.276] | 2.203 [2.187, 2.217] | 8.37 [3.46, 21.0] | 1 |
| 1 on 2 P cores | after | 0.429 [0.371, 0.494] | 0.144 [0.141, 0.147] | 7.95 [4.72, 19.1] | 0.947 |
| 1 on 8 P cores | before | 2.265 [2.247, 2.309] | 2.215 [2.205, 2.233] | 4.91 [2.81, 16.2] | 1 |
| 1 on 8 P cores | after | 0.431 [0.366, 0.553] | 0.149 [0.146, 0.152] | 2.98 [2.16, 18.9] | 0.945 |
| 1, not restricted | before | 3.885 [3.861, 7.731] | 3.776 [3.752, 3.814] | 8.04 [5.74, 18.8] | 1 |
| 1, not restricted | after | 0.731 [0.699, 7.529] | 0.265 [0.259, 0.274] | 4.43 [2.40, 15.7] | 0.948 |
| 4 on 8 P cores | before | 2.212 [2.192, 2.224] | 2.164 [2.151, 2.176] | 2.67 [2.45, 8.72] | 1 |
| 4 on 8 P cores | after | 0.171 [0.162, 0.191] | 0.070 [0.069, 0.073] | 2.06 [0.63, 2.27] | 0.901 |
| 2 on 2 P cores | before | 2.234 [2.210, 2.322] | 2.174 [2.161, 2.258] | 7.37 [5.08, 9.72] | 1 |
| 2 on 2 P cores | after | 2.158 [2.139, 2.189] | 2.099 [2.089, 2.121] | 8.47 [7.09, 11.4] | 0.998 |

Without the option the whole run takes as long as before (0.994 on 2 P cores, 1.000 on 8).

What each part does was measured only with a prototype of the change, against an earlier version
(9 runs each, one solver thread). With the events on the thread but nothing done about the
processor, the 99.9th percentile stayed at 2.236 [2.153, 2.269] ms on 2 P cores, where the thread
ended 5,683 of 6,696 writes on the processor of the solver; once it kept off, none. On 8 P cores
it was 0.444 [0.339, 2.197] ms, so it helped in most runs but not in all. The solver never waited for
room. CSV gains too: for `pi_100_wide` on 2 P cores keeping off took the 99.9th percentile from 2.239
[2.195, 2.320] to 0.085 [0.077, 0.100] ms and the run from 2.90 to 2.37 s.

What it does not do:

- The longest single step cannot be said to get shorter: it differs much from run to run, and some
  runs still have one of about 20 ms.
- With as many solver threads as processors it hardly helps (2 on 2 P cores above). 8 on 8 P cores
  were measured with the prototype only: about 2.2 ms with and without keeping off. The likely
  reason is that no processor is free for the thread.
- Without a restriction to P cores the gain is smaller, and in some runs the 99.9th percentile is
  about 7.5 ms: in 5 of 18 runs after the change (9 of them of a copy of the same program) and in 2
  of 9 before it. The reason was not looked for.
- On Linux, macOS and in WebAssembly nothing is done about the processor, and only this computer
  was measured.

### Secondary environment comparison (Linux WSL2, 10 and 50 µs)

To isolate OS, CPU architecture, and virtualization effects on tail latency, representative cases
at `h = 10` and `50 µs` were run on the secondary machine (AMD Ryzen 9 9900X, 12 cores / 24
threads, Linux 6.18 under WSL2, Rust 1.100.1, `taskset 0x40` for 1T on 1 physical core and
`0x5555` for 8T across 8 physical cores without SMT, 99.9–100.0 % idle, `1.0 s` × 3 interleaved
rounds). Production `openkeito run` vs `realtime_bench --mode throughput` on `pi_ring_100`
matched within `−0.22 %` to `+0.94 %` (`run_s`) across both `binary` and `csv` at `10` and
`50 µs`.

**Scale limits on Linux WSL2 (`RTF <= 1.0 / p99.9 <= h / steady max <= h`, compute-only `O0`):**

| Model family | Mode | `10 µs` (`RTF / p99.9 / max`) | `50 µs` (`RTF / p99.9 / max`) |
|---|---|---|---|
| **1. Passive π-line ring** | `1T` (buses) | `50 (243) / — / —` | `240 (1 155) / 20 (99) / —` |
| **1. Artificial-line reference** | `artificial_line 8T` (buses) | `90 (435) / — / —` | `660 (3 171) / 70 (339) / 30 (147)` |
| **2a. Bergeron ring** | `auto 1T` (buses) | `40 (195) / — / —` | `180 (867) / 15 (84) / unconf(10)¹` |
| **2a. Bergeron ring** | `auto 8T L=1` (buses) | `85 (420) / — / —` | `560 (2 691) / 15 (84) / —` |
| **2b. Frequency-dependent line ring** | `fd_line 1T` / `8T` (lines) | `5 (24)` / `9 (42)` (`p99.9` & `max`: `—`) | `28 (123) / 11 (54) / —` ; `104 (441) / 17 (78) / —` |
| **3a. Multi-machine synchronous** | `pi 1T` / `bergeron 8T L=1` (machines) | `4 (129)` / `7 (201)` (`p99.9` & `max`: `—`) | `25 (633) / 2 (81) / —` ; `56 (1 377) / 16 (417) / —` |
| **4. Averaged GFL converter** | `shared 1T` / `divided 8T L=1` (units) | `15 (144)` / `7 (129)` (`p99.9` & `max`: `—`) | `76 (693) / 10 (99) / 1 (18)` ; `60 (1 083) / 13 (237) / 4 (75)` |
| **5. PWM inverters (`interpolated`)** | `1T` / `8T L=1` / `8T Lchunk` (units, `RTF`) | `2 (26)` / `4 (46)` / **`8 (86)`** (`16`: RTF `1.053`) | `4 (46)` / `8 (86)` (`16`: `1.004`) / **`16 (172)`** |
| **5. PWM inverters (`grid`)** | `1T` / `8T L=1` / `8T Lchunk` (units, `RTF`) | `4 (46)` / `8 (86)` / **`16 (172)`** | `8 (86)` / `32 (344)` / **`32 (344)`** |
| **6. GFM converter (LC + VI)** | `lc_shared 1T` / `lc_divided 8T L=1` (units) | `2 (39)` / `6 (201)` (`p99.9` & `max`: `—`) | `13 (204) / 2 (39) / —` ; `34 (1 125) / 8 (267) / unconf(2)¹` |

¹ Linux WSL2 Stage-2 `unconfirmed` cases: `bergeron auto 1T` `50 µs` `max` (provisional `10`
buses, confirmed `steady max = 50.69 µs > 50 µs`) and `gfm lc_divided 8T L=1` `50 µs` `max`
(provisional `2` units, confirmed `steady max = 88.91 µs > 50 µs`).

**Representative comparison (bare-metal Windows 11 vs virtualized Linux WSL2):**

| Case | Windows 11 bare metal (`RTF / median / p99.9 / steady max` µs) | Linux WSL2 (`RTF / median / p99.9 / steady max` µs) |
|---|---|---|
| `pd_line_1` (`10 µs`, 1T) | `0.744` / 7.40 / **10.30** / 126.80 | `0.802` / 7.87 / **25.35** / 143.98 |
| `pi_ring_100` `O0` none (`10 µs`, 1T, 7 cols) | `2.014` / 20.14 (mean) / **26.00** / 716.00 | `1.818` / 18.18 (mean) / **43.72** / 468.81 |
| `pi_ring_100` `O1` binary `iv=1` (`10 µs`, 1T) | `1.998` / 19.98 (mean) / **27.40** / 750.70 | `1.813` / 18.13 (mean) / **46.07** / 469.58 |
| `pi_ring_100` `O3` csv `iv=1` (`10 µs`, 1T) | `2.066` / 20.66 (mean) / **229.30** / 1 071.50 | `1.872` / 18.72 (mean) / **164.87** / **2 834.78** |
| `buck` `interpolated` (`10 µs`, 1T) | `0.056` / 0.20 / **3.30** / 575.90 | `0.064` / 0.28 / **5.92** / 42.96 |
| `pwm_8_interp` (`10 µs`, `8T L=1`) | `1.175` / 10.70 / **44.60** / 4 861.70 | `1.456` / 13.63 / **50.37** / 309.41 |
| `pwm_8_interp` (`10 µs`, `8T L=15`) | `0.546` / 4.93 / 20.58 / 325.38 (`chunk_max` 4 882.5, `32.55×`) | `0.645` / 5.94 / 11.38 / 16.14 (`chunk_max` 242.9, `1.62×`) |
| `pwm_32_interp` (`50 µs`, 1T) | `4.671` / 226.70 / 312.30 / **18 581.70** | `5.532` / 268.27 / 441.96 / **3 126.71** |

- **Hypervisor tail jitter under WSL2.** Even at `99.9–100.0 %` idle, WSL2 introduces a
  `20–40 µs` `p99.9` floor: at `h = 10 µs`, `p99.9 <= 10 µs` is `not met` by every network model
  on WSL2 (only 4-unknown `buck` passes at `4.21` / `5.92 µs`), whereas bare-metal Windows 11
  passes `p99.9 <= 10 µs` for 20-bus `pi_ring`, 10-bus `bergeron`, 2–3 synchronous machines, 5–6
  GFL converters, and 1 GFM converter. Over `1.0 s` runs, WSL2 also exhibits rare `2.5–3.1 ms`
  single-step hypervisor stalls (`3 126.71 µs` on `pwm_32_interp` `50 µs` 1T, `2 834.78 µs` on
  `pi_ring_100` `10 µs` `O3`, `2 640.70 µs` on 28-line `fd_line` `50 µs` 1T, `2 565.85 µs` on
  560-bus `bergeron_auto` `50 µs` 8T).
- **Allocator contrast on `stats.events` (0.39.0).** Unlike Windows heap reallocation (which copies the
  full `Vec<SwitchEvent>` buffer on capacity doubling, producing `4.7–19.9 ms` spikes on 8–32 PWM
  inverters), glibc on Linux can grow large buffers via `mremap` without physical copying, so
  `pwm_8_interp` `8T L=15` `chunk_max` is `242.91 µs` (`1.619 · Lh`) on Linux vs `4 882.50 µs`
  (`32.550 · Lh`) on Windows. Nevertheless, unbounded `Vec` growth remains incompatible with hard
  real-time guarantees on any OS.

### What hard real-time (HIL) simulation requires

The measurements above characterize **offline real-time throughput and observed soft real-time
latency distributions on general-purpose operating systems**, not hard real-time worst-case
execution time (WCET) guarantees. Moving from offline EMT simulation to hard real-time HIL
requires addressing seven architectural gaps identified in the current solver:

| # | Area | Current implementation | Required for hard real-time (HIL) |
|---|---|---|---|
| **1** | **Heap allocations in the time loop** | `plain_step` allocates `Vec<Mutex<...>>` per step; `for_each_part` allocates `views`, `g_units`, and group `Vec`s per hand-over; `step_non_quiet` allocates `quiet: Vec<bool>`; `stats.events: Vec<SwitchEvent>` holds a `String` per event and grows unbounded in a run without an output directory (observed `0.58–19.9 ms` doubling spikes on Windows in 0.39.0; with a directory 4,096 events at a time are written and dropped since #332); non-divided `settle`/`act` allocate `Vec`s; sparse LU refactorizations allocate fresh `SparseColMat`/`SimplicialLu`/`MemBuffer`. | Strict zero-allocation time loop after initialization: pre-allocated arenas, fixed-capacity ring buffers with integer event IDs, reusable sparse LU numeric workspaces, and zero-allocation binary telemetry. |
| **2** | **Thread synchronization and dynamic selection** | `Pool` spins for `SPIN_ROUNDS = 200 000` then sleeps via `park_timeout(50 ms)` and degrades to `yield_now()` after `CROWDED_ROUNDS = 32 768`; workers have no per-thread isolated-core pinning or RT priority; `std::sync::Mutex` is created/locked per step; `ThreadChoice` re-probes every `16 384` steps (observed up to `+62.7 %` `p99.9` inflation) unless `--thread-search off` and `PartBalance` regroups every `512` steps. | One worker pinned per isolated physical core, lock-free/wait-free spin barriers, and static offline partition and thread-count assignment with all runtime probing disabled. |
| **3** | **Data-dependent iteration counts (unbounded WCET)** | Operating-point iterations up to `50` with refactorizations; diode `settle` up to `20 + 2 · diodes`; `interpolated` splitting up to `20 + 2 · (two_state + crossings)` with 40-step bisection and substep LU refactorizations; control-loop iterations up to `100`; on-the-fly E208 uniqueness checks (up to 32–100 power iterations on low pivots); gap damping up to `8` extensions. | Strict upper bound on work per step: fixed-admittance / associated discrete circuit switching or pre-factorized switch-state tables, bounded iteration counts, `switching: "grid"` or fixed substeps, and offline uniqueness verification. |
| **4** | **Windowed chunking (`L >= 2`) I/O latency** | `step_chunk` executes `L` steps before publishing link ends, outputs, and control states (minimum I/O latency `L · h`, automatically disabled when an external controller hook is present). | Closed-loop step-by-step HIL must meet the deadline at `L = 1` (1T or `L = 1` parallel); `L >= 2` applies only to offline acceleration or batch I/O that tolerates `L · h` delay. |
| **5** | **Synchronous output flushing and blocking file I/O** | `OUTPUT_BATCH = 256` flushes synchronously on the solver thread (`write_all`), causing `205–3 976 µs` CSV `p99.9` spikes and up to `6.36 ms` `steady max` in 0.39.0 (since #330 the steps that write CSV take less than half as long). `--output-thread` moves the rows and the switching events (#366) to a thread of their own, but the solver waits when that thread falls behind. | Decouple compute and logging threads via a lock-free SPSC ring buffer that never blocks the solver (counting drops if full). |
| **6** | **General-purpose OS jitter** | Preemption, timer ticks, C-states and frequency scaling (including Balanced power plans), page faults, SMM interrupts, shared LLC/memory bandwidth contention, and (under WSL2) hypervisor scheduling produce `20 µs` to several-millisecond stalls. | RTOS or Linux `PREEMPT_RT` with `isolcpus`, `nohz_full`, `rcu_nocbs`, IRQ isolation, `mlockall`, disabled C-states / locked clock frequencies, or dedicated FPGA/DSP hardware. |
| **7** | **Wall-clock pacing, overrun handling, and deterministic I/O** | The simulation loop is free-running with no period pacing to `k · h`, no deadline-overrun detection/counting or safe fallback contract, and no deterministic external I/O layer. | Hardware-timer / TSC period pacing, overrun monitoring with defined fault handling, and deterministic low-latency external I/O (PCIe DAQ, FPGA, EtherCAT, IEC 61850 SV/GOOSE, PTP). |

### Reproducing the measurements

Build the benchmark runner (and optionally the CLI for `NoObserver` parity checks):

```sh
cargo build --release --locked --example realtime_bench
cargo build --release --locked -p openkeito-cli
```

Run a quick end-to-end smoke check across all six model families and output modes:

```sh
python scripts/realtime_eval.py --smoke --out rt-smoke
```

Run the full five-time-step matrix on Windows (P-core affinity masks; install `pandapower` in the
active Python environment to include the IEEE 9/39/118 benchmarks):

```sh
python scripts/realtime_eval.py --out rt-win --affinity-1t 0x400 --affinity-mt 0xC03C03 --threads-mt 8 --rounds 3 --sim-time-s 1.0
```

Run the representative `10` and `50 µs` matrix on Linux with physical-core `taskset` masks:

```sh
python scripts/realtime_eval.py --out rt-linux --time-steps-us 10,50 --affinity-1t 0x40 --affinity-mt 0x5555 --threads-mt 8 --rounds 3 --sim-time-s 1.0
```

Measure a single model directly with `realtime_bench` (for example, comparing `NoObserver`
throughput against `L = 1` per-step latency and binary output):

```sh
target/release/examples/realtime_bench --model benchmarks/models/pwm_inverters_8_divided.json --threads 8 --max-chunk 1 --mode throughput --output-mode none --json
target/release/examples/realtime_bench --model benchmarks/models/pwm_inverters_8_divided.json --threads 8 --max-chunk 1 --mode latency --output-mode binary --out rt-single --force --json
```
