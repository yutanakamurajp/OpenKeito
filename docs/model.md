# Model format

A model is one JSON document: the simulation settings, the components of the circuit, the
control blocks and the outputs. `openkeito schema` prints its JSON Schema and
`openkeito components` every component and control block with its parameters, units, sign
convention and an example; both are the reference for field names. This page describes the
conventions that the two cannot say:

- [components](#components), [results of a run](#results-of-a-run),
  [batch files](#batch-files), the [topology](#topology) of a model and the
  [formats of the documents](#output-formats) that the tool writes;
- [conventions](#conventions) and the simulation settings;
- [dependent sources](#dependent-sources), [three-phase circuits](#three-phase-circuits),
  [steady-state initialization](#steady-state-initialization), [controls](#controls) with
  [controlled sources](#controlled-sources) and the
  [grid-following converter](#grid-following-converter), the
  [frequency scan](#frequency-scan), [nonlinear elements](#nonlinear-elements) and
  [synchronous machines](#synchronous-machines);
- [diagnostics](#diagnostics).

The methods behind them are in [numerical-method.md](numerical-method.md).

```json
{
  "format": "openkeito-model",
  "version": "0.1",
  "simulation": {"time_step_s": 1e-6, "end_time_s": 0.01, "method": "2s-dirk"},
  "components": [
    {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
    {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 10.0},
    {"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": 0.01},
    {"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": 1e-6}
  ],
  "outputs": [
    {"type": "node_voltage", "node": "n3"},
    {"type": "branch_current", "component": "L1"}
  ]
}
```

The top level has `format` (`"openkeito-model"`), `version` (`"0.24"` is the current version;
`"0.1"` to `"0.23"` are read as before), the free texts `name` and
`description`, `simulation`, `components`, `controls`, `outputs` and, for `openkeito scan`,
`frequency_scan`. A field that the schema does not have is an error.

### Format versions

A model may use what its `version` has: a type or a field that a later version adds gets E102,
whose hint names the version needed and what the versions up to it add. A version is two whole
numbers joined by `.` and compared as numbers (`"0.10"` is later than `"0.9"`); `"0.010"` or
`"0.25"` is not a supported version (E101). A model of an older version is also a model of
every newer one, except for a few rules that changed what a model means where it leaves a
matter out, and that no field names:

| From | Rule | Before |
|---|---|---|
| `"0.10"` | `simulation.switching` left out is `"interpolated"` | `"grid"` |
| `"0.10"` | `expression` reserves the function names `acos`, `asin`, `floor`, `ceil`, `round` and `trunc` | they are free for signals and variables |
| `"0.16"` | the steady-state initialization also solves the [dc part](#steady-state-initialization) | the phasor solution alone, without dc |
| `"0.16"` | the `priority` of a `grid_following_converter` may name a control signal | only the fixed priorities |
| `"0.18"` | `threshold_pu` left out of the virtual impedance of a `grid_forming_converter` follows the operating point | 1 |

Reading a model writes the default of its own version into it (`"switching": "interpolated"`
from `"0.10"` on, `threshold_pu` 1 before `"0.18"`), so the solver runs every version as it
did. The crate `openkeito-model` has the versions in one place (`FormatVersion`,
`VersionRule`) and raises the version of a model with `migrate(model, to)`: it writes the old
default where a rule changed it (`"switching": "grid"` for a model before `"0.10"`) and refuses
a model that would mean something else and that no field can keep (an `expression` with a
name that `"0.10"` reserves, a dc part that `"0.16"` would solve at the start, a fixed
`priority` that `"0.16"` would also read as the name of a block). The test
`crates/openkeito-cli/tests/version_compat.rs` checks that the model of every version in
`crates/openkeito-model/tests/data/compat/` gives the same result files, byte for byte, before
and after. The migrated model is the same model apart from `version` and the fields written in;
written out as JSON and read again, a number with many significant digits (such as a computed
value, up to 17) can come back one unit in the last place off, as for any model written out:
the JSON reader of this build does not round every such number exactly (about one in ten random
values in [0, 1000)). That can move the results in their last digits.

## Components

| Type | What it is |
|---|---|
| `resistor`, `inductor`, `capacitor` | linear R, L and C between two nodes (`inductor` accepts optional [`artificial_line`](#artificial-one-step-lines), `"0.24"`) |
| `voltage_source`, `current_source` | ideal sources with a waveform: `dc`, `sine`, `step` and, from `"0.17"`, `table`, `ramp`, `double_exponential` and `heidler` ([below](#source-waveforms)) |
| `switch` | switch (circuit breaker) commanded by times or, from `"0.16"`, by a control signal ([`command`](#breakers)); ideal by default, or with `on_resistance_ohm` / `off_resistance_ohm` from `"0.13"`; opens at a current zero by default and closes at a voltage zero with `close_at_voltage_zero` (`"0.16"`) |
| `three_phase_switch` | three-phase switch between two buses: a `switch` per phase, each opening and closing at its own zero ([below](#breakers), `"0.16"`) |
| `diode`, `controlled_switch`, `thyristor` | resistors with two values; the diode by its voltage and current, the switch by a gate signal, the thyristor as a diode that a gate signal must fire to turn on (with an optional turn-off time from `"0.14"`) |
| `controlled_resistor` | a resistor whose value is a control signal, held over each time step ([below](#controlled-resistor), `"0.14"`) |
| `controlled_inductor`, `controlled_capacitor` | an inductance or a capacitance whose value is a control signal, in a straight line within each step, one step late, keeping the current or the flux, the voltage or the charge ([below](#controlled-inductor-and-capacitor), `"0.19"`) |
| `nonlinear_resistor`, `nonlinear_inductor` | piecewise-linear characteristics: surge arresters (with a series gap: [`sparkover_voltage_v`](#nonlinear-elements), `"0.15"`), saturation |
| `transformer` | single-phase transformer of two windings, or of three to eight ([below](#transformers-of-three-or-more-windings), `"0.22"`), with optional saturation |
| `controlled_voltage_source`, `controlled_current_source` | sources whose value is a control signal (one time step late) |
| `vcvs`, `vccs`, `cccs`, `ccvs` | [dependent sources](#dependent-sources): a constant gain from a voltage or a current of the circuit, within the time step |
| `three_phase_source` | balanced voltage source behind a coupled impedance |
| `three_phase_current_source` | balanced current injection |
| `three_phase_load` | constant impedance in star for a given P and Q |
| `voltage_dependent_load` | load whose powers follow its voltage (constant power, current or impedance, any exponent, ZIP) and whose P and Q can be control signals ([below](#voltage-dependent-load), `"0.17"`) |
| `coupled_rl` | three (or [N](#lines-and-coupled-branches-of-n-conductors)) coupled series branches (accepts optional [`artificial_line`](#artificial-one-step-lines), `"0.24"`) |
| `pi_line` | line as cascaded pi sections, of three phases or N conductors |
| `bergeron_line` | line with distributed constant parameters (travelling waves), of three phases or N conductors |
| `frequency_dependent_line` | line whose parameters depend on the frequency: modes of a constant transformation, each with fitted rational functions ([below](#frequency-dependent-line), `"0.15"`) |
| `phase_domain_line` | line whose parameters depend on the frequency, in the phase domain: matrices of fitted rational functions, no transformation ([below](#phase-domain-line), `"0.18"`) |
| `three_phase_transformer` | bank of three single-phase units with a vector group, with optional saturation |
| `three_phase_ideal_transformer` | ideal ratio and symmetric phase shift |
| `fault` | fault between phases and to ground, cleared at current zeros |
| `three_phase_controlled_source`, `three_phase_controlled_current_source` | three-phase sources whose values are control signals |
| `synchronous_machine` | Park's model with rotor windings and the swing equation |
| `induction_machine` | squirrel-cage induction machine in the dq axes of its rotor, with its load torque ([below](#induction-machines), `"0.20"`) |
| `grid_following_converter` | averaged inverter with its phase-locked loop, current control and limits |
| `two_level_bridge` | two-level three-phase bridge: a `controlled_switch` with an antiparallel `diode` in each of the six arms, with an optional dead time ([below](#two-level-bridge), `"0.16"`) |
| `electrolyzer_stack` | stack of electrolysis cells in series: the empirical cell voltage of the current density and the temperature (the form of Ulleberg 2003), with a double layer capacitance and, from `"0.22"`, the temperature as a control signal and the PEM cell in its physical Tafel form ([below](#electrolyzer-stack), `"0.16"`) |

The control blocks are listed under [Controls](#controls). `openkeito components` is the
complete list (42 components and 42 control blocks in format version `"0.24"`).

## Results of a run

`openkeito run <model> --out <dir>` writes into the output directory:

| File | Content |
|---|---|
| `result.csv` | `time_s` and one column per output (with `--result-format binary`, `result.okbin` instead: [binary result files](#binary-result-files)) |
| `events.csv` | every switching action: time, component, `close`/`open`/`step`, interrupted current (of an `open`: the current of the element just before the instant, also when several elements switch at it; about 0 where a diode or thyristor turns off at its current zero within the step, and with `"switching": "grid"` the current at the grid point where it turns off, except in a step that is solved again in [short parts](#conventions): its current zeros are placed within the step) |
| `phasors.csv` | with steady-state initialization: the phasors of every node voltage and recorded quantity |
| `summary.json` | the document that the command also prints |

- The summary has `status` (`completed` or `failed`), `errors` and `warnings`, the result
  columns (`result.columns`: for each its `name`, its `kind`, `node_voltage`,
  `branch_current`, `branch_voltage` or `signal`, its `unit` and its `target`, the node,
  component or signal it belongs to; the diagram of the browser page puts the values of a
  run at their places by these) with the smallest, largest, largest absolute and last value
  of each (`result.statistics`), the first 100 switching events with `event_count` and counts per
  component, the solver counts (factorizations, solutions, re-solutions for diode states,
  iterations) and the time spent per part (`timing`). A model with a
  [`frequency_dependent_line`](#frequency-dependent-line) adds `frequency_dependent_lines`:
  for each line its `name`, the delays `travel_times_s` and the numbers of poles
  `characteristic_admittance_poles` and `propagation_poles` of its modes, and its `fit`; a
  [`phase_domain_line`](#phase-domain-line) adds `phase_domain_lines`: its `name`, the delays
  `travel_times_s` of its groups, the numbers of poles `characteristic_admittance_poles`,
  `propagation_poles` (per group) and `correction_poles` (null without a correction), and its
  `fit`. A [`voltage_dependent_load`](#voltage-dependent-load) with `frequency_dependence` adds
  `load_frequencies`: for each its `name` and `limited_points`, the number of grid points at
  which the deviation of the frequency it measured was held at `maximum_deviation_hz`.
- Exit codes: 0 success, 1 the simulation failed, 2 the model or the request is invalid.
  Exit code 0 is necessary but not sufficient: read `status`, then the events and the
  warnings, before the CSV.
- A run that fails keeps its summary: `status` is `failed`, `errors` says why, and the
  events and solver counts up to the failure are there (a switch that opened just before a
  singular matrix is usually its cause). The rows computed before the failure stay in
  `result.csv`. All of it is the same on any number of threads, with
  [four exceptions](#what-a-failed-run-leaves).
- A model or a request that is invalid (exit code 2) writes nothing into `--out`: the
  document on standard output carries the errors and, under `warnings`, the warnings found
  beside them. `errors` holds errors only, and `warnings` is always there, for
  `validate`, `run`, `scan` and `batch` alike.
- A run directory is not overwritten unless `--force` is given; with it, the files of the
  old result are removed before the run starts (other files in the directory stay).
- The memory of a run into a directory does not grow with its number of switching events: they
  go to `events.csv` during the run. A run without a directory (`run(model)` of the Python
  package, the browser module) returns every event in `all_events` and needs about 0.9 KB of
  memory for each, 1.8 GB for two million: give a long run with many switching actions a
  directory (in Python also `keep_rows=False`, [python.md](python.md#binary-results-and-load_result)).
- `openkeito scan <model> --out <dir>` writes `scan.csv` and `summary.json` in the same way
  (see [Frequency scan](#frequency-scan)).
- `--result-format csv|binary` (`run`, `scan` and `batch`; default `csv`) chooses the file of
  the rows: text (`result.csv`, `scan.csv`) or [binary](#binary-result-files) (`result.okbin`,
  `scan.okbin`). Without the option nothing changes: the CSV files are the same bytes as before.
  `events.csv`, `phasors.csv`, `batch-metrics.csv` and the JSON documents are always text.
  `result.result_format` of the summary names the format and `result.csv_path` or
  `result.binary_path` the file (the other is `null`; both are `null` when nothing is written
  into a directory).

### What a summary.json means

`summary.json` is the commit record of a run or a scan: it says how the run ended.

- The result files are written while the run goes on (`result.csv` and `scan.csv` row by row,
  `result.okbin` and `scan.okbin` in chunks of rows, `events.csv` whenever 4,096 events wait; a
  run with fewer events writes it at its end). `summary.json` is written last, after they are
  closed.
- It is never there in part. It is written into a temporary file in the same directory
  (`.summary.json.tmp.<process>.<number>`), synced to the disk, and only then renamed to
  `summary.json`.
- With it, the run has ended: `status` says how. With `completed`, the CSV files are the
  whole result. With `failed`, they hold what was computed before the failure
  (`result.rows` rows).
  When writing a result file itself failed (a full disk, say), the file can hold fewer rows than
  `result.rows`, as the CSV file does: the rows that were still in the buffer of the writer
  (256 KiB for a binary file) are not on the disk, and the file can end inside a row. A binary
  file is read by its length ([partial files](#binary-result-files)): after a failure of the
  run its rows are whole, and after a failed write the rows of the chunk that could not be
  handed to the writer are not in `result.rows`.
- With `--output-thread` the solver is ahead of the file: by at most eight blocks of 256 rows
  and the 256 that it collects, about 2,300 recorded rows (that many steps times
  `output_interval_steps`). So after a failed write (E210) `solver.steps`, the other counts of
  `solver`, the events in the summary and `events.csv` can reach up to that far beyond the row
  at which the file failed. The switching events go ahead of their file too: by at most nine
  batches of 4,096, about 37,000 events, and by more in a circuit in which thousands of them lie
  at one instant (a batch takes in the whole of an instant). After a failed write of the rows
  those handed over are still written, so that `events.csv` has every event that the summary
  counts, without a gap. A run that is killed loses up to as many rows and events more.
  A failure of the solver itself loses none: the rows computed before it are all written.
- After a failed write (E210) of `result.csv`, `result.rows`, `result.last_time_s` and
  `result.statistics` are those of the rows handed to the file. Of `result.okbin` a whole chunk
  is lost: the rows that first reach 64 KiB together (2,731 rows of the time and two columns),
  or fewer at the end of the run. `result.rows` leaves them out, but `result.last_time_s` and
  `result.statistics` can include them. This holds with and without `--output-thread`; with it
  the solver can thus be about 2,300 recorded rows and those of the chunk beyond
  `result.rows`.
- Without `summary.json`, there is no result: the run is still going on, was killed, or could
  not write its files. What the CSV files hold then is not a result, however complete it looks.
  This holds for `events.csv` too: of a run with more than 4,096 events it can be there
  without its last events, and nothing in the file says so. Read during the run, or left by a
  run that was killed or could not write, its last line can be cut in the middle.
  A killed process can leave the temporary file behind; it can be deleted.
- With `--force`, `summary.json` is the first of the old files to be removed. When another
  of them cannot be removed (E300, exit code 2, nothing runs), what stays has no
  `summary.json`. When `events.csv` cannot be written, the run ends there, during the run or
  after it, with E300 and exit code 1, and no `summary.json`; so it does when `phasors.csv` or
  `summary.json` itself cannot be written after the run. `events.csv` is finished between the
  two: without `phasors.csv`, one begun during the run stays without its last events; without
  `summary.json`, it holds them all. A panic (a bug) ends the command without a `summary.json`
  too.
- This holds against a process that ends at any point. The CSV files are not synced, so
  after a crash of the system or a loss of power, check the number of rows of the CSV
  against `result.rows`.

### What a failed run leaves

The rows, the events, the counts of `solver` and the reported error of a run that fails do not
depend on the number of threads either (to the last bit). The times, and the record of how the
threads were chosen (`solver.threads`, `timing`), are something else. It is not promised in
these cases:

| Exception | What holds then |
|---|---|
| A failed write with `--output-thread` | The failure arrives late, so the rows, the events, the counts and the reported error can differ. A failure of the calculation itself leaves the same with this option too, as long as every write succeeds |
| `summary.json` cannot be written | There is no result; the exit code says so |
| A panic | A bug in the program; no `summary.json` is left |
| A run that is killed | Without `summary.json` there is no result |

- The rows end before the step that failed, and `solver.steps` does not count it. The events of
  that step up to the failure are there.
- When several parts of a divided circuit fail in the same step, the error is that of one of
  them: a failure at the start of the step (the switching actions there) comes before one in its
  solution, and that before one of the control blocks. Among failures of the first two kinds it is
  that of the first part, among those of control blocks the one that one thread meets first.

### Writing the rows on a thread of their own

By default the solver turns 256 rows at a time into text (or bytes) and writes them itself,
and the step that does so takes that much longer
([performance.md](performance.md#effect-of-result-output-compute-only-vs-binary-okbin-vs-csv)).
With `openkeito run --output-thread` (in Python `run(..., output_thread=True)`) it hands the
rows to a thread that writes the result file, keeps the statistics and, in Python, keeps the
rows in memory. The switching events go to the same thread, which counts them for the summary
and writes `events.csv`. The files and the summary are the same, but for the times. No row and
no event is left out: when all eight blocks of rows, or eight batches of 4,096 events, wait for
the thread, the solver waits too. So it does where a circuit switches faster than the thread
can write, and `waits` (below) says so.

It is meant for runs whose steps must all be short, with CSV rows or a circuit that switches
often, and it needs a free processor beside those of the solver
([measurements](performance.md#the-switching-events-on-the-output-thread)):

- Use at least one solver thread fewer than the process may use processors (`--threads N`), on
  a processor with P cores and E cores one fewer than the P cores. With as many threads as
  processors the option hardly makes the slow steps shorter, and `--threads auto` may use them
  all.
- For the shortest steps restrict the process to P cores (`start /affinity` on Windows). Not
  restricted, the option helps less, and in some runs not at all.
- It is no guarantee, and the longest single step of a run cannot be said to get shorter: some
  runs still had one of about 20 ms.
- With `--result-format binary` no gain could be measured for the rows. Binary rows alone
  already make the steps that write rows short. Where a circuit switches often, the option
  still takes the writing of the events out of the steps (#366): 4,096 of them, counted and
  written, take the solver about 2 ms in one step without it.

On Windows the thread that writes keeps off the processor on which the solver last handed
something over, because Windows otherwise often wakes it there, in the place of the solver, also
with others idle. It moves only itself, within the affinity mask of the process: the thread that
called and those of the solver keep theirs. The processors of the other threads of the solver are
not avoided, and CPU Sets are not looked at. On Linux and macOS nothing is done about it, and in
WebAssembly there is no such thread.

The blocks take at most 16 MiB (a block has at most 2 MiB and at least one row), and the events
that wait about 5 MiB. Control DLLs and a Python controller stay on the thread of the solver.
The run writes its rows and events itself, as without the option, when it has one logical
processor or the system refuses the thread.

`timing.output_thread` of the summary, present only when the thread wrote the rows:

| Field | Content |
|---|---|
| `rows_per_block` | The most rows handed over at a time (256, fewer from 1,024 columns on) |
| `waits`, `wait_s` | How often and how long the solver waited because no block was free, or no room for more events (part of `timing.output_s`) |
| `write_s` | The time the thread spent on the rows and the events, beside the solver |

### Binary result files

A text file of a million rows takes seconds to write and to read: every number is turned into
digits and back. `--result-format binary` (`result_format="binary"` in Python and in the MCP
tools `run_model` and `scan_frequency`) writes the rows of a run as `result.okbin`, and those of
a scan as `scan.okbin`: the numbers as they are in memory, 8 bytes each. The file is
about half the size of the CSV file for a typical row, writes in a twentieth of the time and
reads without parsing (numbers in [Performance](performance.md#binary-result-files-issue-25)).
The values are bit for bit those of the run in memory; the CSV file holds the shortest text that
reads back to the same bits, so the two files agree to the last bit.

**Layout of version 1.** Everything is little-endian. The rows are written in one pass,
without a seek back, and their number is not stored: it is what the length of the file says.

| Offset | Size | Type | Field | Content |
|---:|---:|---|---|---|
| 0 | 8 | bytes | `magic` | `OKBIN\r\n\x1a`. A copy that changed line ends or stopped at the end-of-file character does not pass for a file |
| 8 | 2 | `u16` | `binary_version` | `1`. A reader refuses a version it does not know |
| 10 | 2 | `u16` | `flags` | `0`, reserved. A reader refuses a bit that is set |
| 12 | 4 | `u32` | `header_json_len` | `H`, the length of the header in bytes (at most 16 MiB) |
| 16 | 4 | `u32` | `column_count` | `M = 1 + C`: values per row, the axis and `C` columns (at least 1) |
| 20 | 4 | `u32` | `data_offset` | `align8(24 + H)`: where the rows start. A multiple of 8, at least `24 + H` |
| 24 | `H` | UTF-8 | header | JSON, below |
| `24 + H` | 0 to 7 | bytes | padding | `0x00` up to `data_offset` |
| `data_offset` | `N * M * 8` | `f64` | rows | `N` rows, each `[axis, column 0, ..., column C-1]`, IEEE 754 binary64 |

The header is a JSON document like the others (see [Output formats](#output-formats)):

```json
{"format": "openkeito-result-binary", "format_version": "1", "tool": "openkeito", "version": "0.x.y",
 "kind": "run", "dtype": "f64", "endianness": "little", "layout": "row_major",
 "axis": {"name": "time_s", "unit": "s"},
 "columns": [{"name": "V(out)", "kind": "node_voltage", "unit": "V", "target": "out"}]}
```

- `kind` is `run` (axis `time_s`, unit `s`) or `scan` (axis `frequency_hz`, unit `Hz`). `columns`
  are the columns after the axis, as `result.columns` of `summary.json` lists them, and
  `1 + len(columns)` is `column_count`; a reader checks it.
- A value that does not exist (an impedance at a frequency where the circuit is singular: an
  empty cell in `scan.csv`) is the quiet NaN `0x7ff8000000000000`, which is also what the run
  in memory holds.
- A reader that does not know a `format_version` of the header, or a value of `dtype`,
  `endianness` or `layout` that is not `f64`, `little` and `row_major`, should refuse the file.

**Rows and partial files.** With `row_bytes = column_count * 8` and `payload = file_size -
data_offset`, the file holds `complete_rows = payload // row_bytes` rows and
`trailing_bytes = payload % row_bytes` bytes after them.

- A file that was written to its end has `trailing_bytes` 0 and, with `summary.json`,
  `complete_rows == result.rows`.
- A run that failed (`status` `failed`, E200 for example) closes the file after the rows it
  computed, so it is a whole file of `result.rows` rows (the file of a failed run is read like any other).
- A run that was killed, or a full disk (E210), can leave bytes of a row at the end, or fewer
  rows than `result.rows` (or no `summary.json`). `openkeito.load_result` refuses such a file
  unless `allow_partial=True`, which reads the whole rows and drops the bytes after them; the
  Result then has `summary["result"]["truncated_bytes"]`.
- A file shorter than `data_offset`, with a wrong `magic`, an unknown version or flag, or a
  header that does not match `column_count`, is not a binary result file.

`--force` removes the files of both formats before the run, so that a directory never holds a
`result.csv` next to a `result.okbin`. A directory with either one counts as holding a result.
The browser page and the WebAssembly module write and read text only.

`batch-summary.json` is the same record for a whole batch, written after
`batch-metrics.csv` and after every case. In a batch with `--force`, the directory of a
case keeps its old result until the batch comes to the case, so wait for
`batch-summary.json` before reading the cases. A case that does not run because its model
is invalid keeps neither the old result nor the old `model.json`. `topology.json` is replaced as a whole in the
same way. `model.json` of a case is a copy of the input, written after the case's
`summary.json`; when it cannot be written, W300 goes into the case's `summary.json` (written
again) and into `batch-summary.json`.

## Batch files

`openkeito batch <batch.json> --out <dir> [--jobs N]` runs the cases of a batch file in
parallel, each valid case into `<dir>/<case>` (writing `model.json` beside `summary.json`,
`result.csv`, `events.csv`, and with steady-state initialization `phasors.csv`; if writing
`model.json` fails, warning W300 is added), and writes `batch-summary.json` (status and errors
of every case) and `batch-metrics.csv` (min, max, max abs and last value of every recorded
column of every case). Invalid cases do not create a case directory. `openkeito schema --batch`
prints the schema.

```json
{"format": "openkeito-batch", "version": "0.1", "name": "faults",
 "cases": [{"name": "f1", "model": "f1.json"}, {"name": "f2", "model": {"format": "openkeito-model", "...": "..."}}]}
```

A model is a path (relative to the batch file) or written out. Every case is independent,
so a parallel batch gives the same results, bit for bit, as `--jobs 1`; an invalid case is
reported and does not stop the others (a mistake in a written-out model is a diagnostic of
its case). A case name is the name of its directory: letters, digits, `_`, `-` and `.`, not
ending with `.`, and unique also when upper and lower case are not told apart (E402). With
`--force`, the directories of cases that the new batch does not have are left as they are;
they are not in the new summary. The `sha256` of a written-out model is that of its JSON
text as the tool writes it again, not of its lines in the batch file. Cases that run at the
same time use one thread each. A batch starts `--jobs` threads (default: the logical
processors that the process may run on, as for `"threads": "auto"`), but no more than it has
cases (and 65535 at most on 64-bit systems); on one thread (`--jobs 1`, or a single case) it
starts none and runs the cases one after the other. The threads are started before the output
directory is made: when the system refuses them (a limit of threads or of memory), no case
runs, the output directory is left as it is (also with `--force`), and the command prints a
failed document with E302 and exits with 2.

## Topology

`openkeito topology <model> [--out <dir>]` prints the connections of a model as one JSON
document: which component is at which node, which nodes are the phases of a bus, which
control block reads which signal and what in the circuit a signal acts on. It is what the
diagram of the browser page is drawn from, and it answers "what is connected to `b2`?"
without following the names through the model. With `--out`, the document is also written
into that directory as `topology.json` (a file of that name that is already there is refused
unless `--force` is given). The WebAssembly module (`topology(text)`) and the Python package
(`openkeito.topology(model)`) return the same document: it depends on the text of the model
only, and has neither a path nor a time in it.

```json
{"format": "openkeito-topology", "format_version": "1", "tool": "openkeito", "version": "0.x.y",
 "command": "topology", "valid": true, "errors": [], "warnings": [],
 "model": {"name": "buck converter, open loop", "sha256": "bc54cc42..."},
 "components": [
   {"name": "S1", "type": "controlled_switch", "path": "components[1]",
    "terminals": [{"name": "nodes[0]", "path": "components[1].nodes[0]", "nodes": ["n1"]},
                  {"name": "nodes[1]", "path": "components[1].nodes[1]", "nodes": ["sw"]}],
    "signals": [{"field": "gate", "path": "components[1].gate", "signal": "pwm"}]}],
 "nodes": [{"name": "gnd", "ground": true, "components": ["E1", "D1", "C1", "R1"]},
           {"name": "sw", "components": ["S1", "D1", "L1"]}],
 "buses": [],
 "controls": [
   {"name": "pwm", "type": "comparator", "path": "controls[2]", "outputs": ["pwm"],
    "inputs": [{"field": "inputs[0]", "path": "controls[2].inputs[0]", "signal": "duty"},
               {"field": "inputs[1]", "path": "controls[2].inputs[1]", "signal": "carrier"}]}],
 "signals": [{"name": "pwm", "from": "pwm", "to": [{"component": "S1", "field": "gate"}, {"output": "outputs[4]"}]}],
 "diagnostics": []}
```

(of `examples/buck.json`, with only some of its entries.)

| Field | Content |
|---|---|
| `valid`, `errors`, `warnings` | as in the document of `validate` |
| `model` | `name` and the `sha256` of the text |
| `components` | every component in the order of the model: `name`, `type`, `path` (its place in the model, written as the path of a diagnostic), `terminals`, and where it has them `signals` (the control signals it reads, each with the `field` it is written in) and `offers` (the internal quantities that a `component_signal` measurement can read) |
| `terminals` of a component | `name` is the field that names the terminal (`nodes[0]`, `bus`, `buses[1]`, `windings[0][1]`, `neutral`, `hv_neutral`), `path` its place in the model, `nodes` one node or one per phase. A three-phase terminal has `phases` (`["a", "b", "c"]`, or the faulted phases of a `fault`) and, when it is at a bus, `bus` |
| `nodes` | every node in the order of first use: `name`, `ground` (true for `gnd`), `bus` and `phase` for a phase node of a bus, and `components`, the components with a terminal there |
| `buses` | every bus: `name`, `nodes` (its three phase nodes) and `components`, the components with a three-phase terminal there |
| `controls` | every control block: `name`, `type`, `path`, `inputs` (`field`, `path`, `signal`), `outputs` (its signals) and, for a measurement block, `measures` (its `quantity` as the model writes it). The blocks that a component brings with it (the control of a `grid_following_converter`) follow those of the model, each with its `owner` and the path of that component |
| `signals` | every control signal: `name`, `from` (the block that gives it; `null` for a name that no block gives) and `to`, what reads it: `{"control", "field"}`, `{"component", "field"}` or `{"output": "outputs[3]"}` |
| `diagnostics` | for every error and warning, errors first, in the order of `errors` and `warnings`: `severity`, `code`, `path` and the `components`, `controls`, `nodes` and `buses` it is about, by their names. A diagram marks these |

- A model that can be read has its connections also when it is not valid: `valid` is false,
  the exit code is 2, and `diagnostics` says where the errors are. A text that cannot be read
  (E001), a batch file and a schedule file have only `errors`.
- A terminal at gnd that the model leaves at its default is listed with the path it would
  have: `neutral` of a source or a load, the star point of a `YN` or `yn` winding
  (`hv_neutral`, `lv_neutral`), the star point of a `synchronous_machine` (`neutral`), the
  fault point of a `fault` with `"ground": true` (`ground`). What a component connects to
  gnd inside without a terminal (the capacitances of a line) is not listed.
- Three nodes written out for a terminal (`["b1.a", "b1.b", "b1.c"]`) are the bus `b1` when
  they are its phase nodes in their order; otherwise the terminal has no `bus`, and each node
  stands for itself (a star point `["n", "n", "n"]`).
- What a diagnostic is about follows from its path (`components[2].nodes[1]`: the component
  and that node; `outputs[0]`: what the output records) and from what the diagnostic says
  itself: E141 names the nodes that are not connected to gnd, E142 and W142 the components
  of a loop of ideal branches, E143 and W143 the nodes whose voltage nothing holds and the
  components at them.
- The terminals are those of the circuit that is solved: a test compares them, for every
  example and for networks converted from pandapower and PowSyBl, with the nodes the solver
  asks for when it builds the circuit, and the order of two terminals with the sign of the
  branch voltage `U(<name>)`.
- Optional diagram layout overrides use a separate sidecar JSON file (`"format": "openkeito-layout"`,
  `"version": "0.1"`, with per-face `rails` `dx` and `items` `dx`/`dy` offsets), leaving the
  model JSON (`"0.10"`), `openkeito schema` and `openkeito topology` unchanged. Unlisted
  components fall back to the deterministic automatic layout.

## Output formats

Every structured document that the tool writes names itself at its top level:

```json
{"format": "openkeito-run-summary", "format_version": "1", "tool": "openkeito", "version": "0.x.y"}
```

- `format` is the kind of the document, and `format_version` the version of its layout, a
  whole number written as a string. `version` stays the version of the software: a new
  release does not change `format_version`.
- Within one `format_version`, changes only add: new fields, new diagnostic codes, new
  values in `warnings`. A reader ignores the fields it does not know.
- Removing or renaming a field, or changing its type, unit or meaning, raises
  `format_version`. A reader that does not know the version of a document should not guess
  at it.
- One exception, which keeps the version: the answers of `run_model` and `scan_frequency` of
  the MCP server are shortened. With more than 50 entries, `result.columns`,
  `result.statistics` or `initialization.phasors` is left out of the answer and named in
  `omitted` (`result.column_count` and `result.column_names`, or
  `initialization.phasor_count`, take its place, and `all_events` is never there). The file
  `summary.json` has every field.
- A document without `format` was written before these fields existed (by the releases of
  OpenKeito up to 0.29.0) and has the layout of version `"1"`. (`impedance.json` and
  `suite.json` had `format` and `version` before.)
- The command, the Python package, the WebAssembly module and the MCP server give the same
  `format` for the same kind of document. A request that is refused gives the format of the
  document that was asked for, with `status` `failed` (or `valid` false) and `errors`.

| `format` (version `"1"`) | Document | CLI | Python | WASM | MCP |
|---|---|---|---|---|---|
| `openkeito-result-binary` | header of the binary result files `result.okbin`, `scan.okbin` | `run`, `scan`, `batch` with `--result-format binary` | `run`, `scan`, `run_batch` with `result_format="binary"`; `load_result` | | `run_model`, `scan_frequency` |
| `openkeito-run-summary` | summary of a run, `summary.json` | `run` | `run`, a case of `run_batch` | `run` | `run_model` |
| `openkeito-scan-summary` | summary of a frequency scan, `summary.json` | `scan` | `scan` | `scan` | `scan_frequency` |
| `openkeito-batch-summary` | summary of a batch, `batch-summary.json` | `batch` | `run_batch` | | written by `run_time_slices` and `run_transitions` |
| `openkeito-topology` | connections of a model, `topology.json` | `topology` | `topology` | `topology` | `get_topology` |
| `openkeito-validate` | report on a model, schedule or batch file | `validate` | `validate` | `validate` | `validate_model` |
| `openkeito-components` | component catalog | | | | `list_components` |
| `openkeito-query-result` | recorded values | | | | `query_results` |
| `openkeito-conversion` | answer of a conversion | | | | `convert_network` |
| `openkeito-mapping` | `<model>.mapping.json` | | | | `convert_network` |
| `openkeito-schedule-generation` | answer of a schedule from an optimal power flow | | | | `make_schedule` |
| `openkeito-time-slices` | answer of the time slices | | | | `run_time_slices` |
| `openkeito-transitions` | answer of the transitions | | | | `run_transitions` |
| `openkeito-transitions-estimate` | estimate of the transitions | | | | `run_transitions` with `estimate_only` |
| `openkeito-impedance` | `impedance.json` | | `impedance` | | |
| `openkeito-suite-result` | `suite.json` | | `requirements` | | |

- `openkeito-impedance` and `openkeito-suite-result` have no `tool`, and their `version`
  (`"0.1"`) is the field they had before `format_version`, not the version of the software.
- Not covered: the output of `schema` (a JSON Schema, in which `format` has its own
  meaning), the array of `components` on the command line and in the Python package and the
  WebAssembly module, and the files that are read as inputs, which have their own `format`
  and `version` (models, batch, schedule, requirement and layout files).
- CSV files have no version of their own: their columns are listed in the summary
  (`result.columns`). A [binary result file](#binary-result-files) names its header
  `openkeito-result-binary`, with `format_version` `"1"` like the other documents, and has a
  `binary_version` of its own for the layout of its prefix and rows.
- `summary.json` of a run and of a scan gained `result.result_format` and `result.binary_path`
  with the binary files; nothing was removed or renamed, so `format_version` stays `"1"`.

## Conventions

- The reference node is `gnd`.
- `nodes` is `[from, to]`. A branch current (`I(name)`) is positive from `nodes[0]` to
  `nodes[1]` through the component; a branch voltage (`U(name)`) is
  `V(nodes[0]) - V(nodes[1])`. A voltage source that delivers power therefore has a
  negative branch current.
- A sine waveform is `offset + amplitude * sin(2*pi*frequency_hz*t + phase_deg)`;
  `amplitude` is the peak value.
- The row at time `t` is the solution at `t`. The first row is `t = 0+`.
- A switching action takes effect at the first grid point at or after its time, right
  after the output of that grid point. With `open_at_current_zero` (default) a switch
  opens at the first grid point after the command at which its current has crossed zero.
  A direct current has no zero: a switch (or a fault) still waiting at the end of the run
  is reported as warning W221. From format version `"0.13"`, `switch` accepts optional
  `on_resistance_ohm` (finite, `>= 0`; default `0`, ideal short circuit) and
  `off_resistance_ohm` (finite, `> on_resistance_ohm`; omit for an ideal open circuit);
  either may be set on its own, and W271 does not apply to `switch`. With `switching`
  `interpolated` an action at a time within a step takes effect at that time, and a switch
  opens at the instant of its current zero within the step. From `"0.16"` a switch can
  follow a control signal and close at a voltage zero ([Breakers](#breakers)).
- A `step` waveform acts like a switch: the source takes its `after` value at the first
  grid point at or after `time_s`, right after the output of that grid point (the row at
  that time still shows `before`), and the change is listed in the events as `step`.
- `diode` (nodes `[anode, cathode]`) and `controlled_switch` are resistors with two values,
  `on_resistance_ohm` (default 1e-3) and `off_resistance_ohm` (default 1e6). A diode whose
  current has crossed zero, or whose voltage has become positive, changes its state at the
  next grid point, right after its output; the diode states are then settled together
  (see [numerical-method.md](numerical-method.md#diode-states)).
- `thyristor` (nodes `[anode, cathode]`, format version `"0.9"`) is a diode that may only
  turn on while its `gate` signal is >= 0.5: blocking a positive voltage, it turns on when
  the gate fires it; fired while its voltage is negative, it turns on when the voltage
  becomes positive, if the gate still fires it then. Once on it stays on, whatever the
  gate, until its current is negative, and turns off as a diode does. It has the two
  resistances of a diode with the same defaults, and no holding current. From format
  `"0.14"`, `turn_off_time_s` (t_q, >= 0, default 0) is its turn-off time: a forward
  voltage within t_q after the instant it stopped conducting turns it on again whatever
  the gate (a commutation failure); after t_q it needs its gate again. The instant of the
  turn-off and the instant of the forward voltage are those of the switching (grid points,
  or instants within a step with `"switching": "interpolated"`; when a capacitor ends the
  current within the step after an action, about the end of the current), and t_q counts from a
  turn-off after the thyristor had conducted at the end of a step (see
  [numerical-method.md](numerical-method.md#switching-elements)). Without it the thyristor is ideal:
  any reversal of its current puts it out, also one of some nanoseconds that snubbers make. W278
  tells of most of the reversals shorter than 5 µs with time steps up to 5 µs, and of fewer of 1 to 5 µs with
  longer ones (see [diagnostics](#diagnostics)). A pulse of the gate that starts and ends within one time step is seen only with
  `"switching": "interpolated"` and only when a `triangle_wave` turns within it (as for a
  `controlled_switch`; see
  [numerical-method.md](numerical-method.md#switching-instants-within-a-step)).
- Choosing the two resistances: the defaults are the order of one device at its rated
  current (a press-pack thyristor or diode, an IGBT module). From a data sheet,
  `on_resistance_ohm` = n·(V_T0 + r_T·I)/I for n devices in series with threshold voltage
  V_T0 and slope resistance r_T, at the current I the element carries, and
  `off_resistance_ohm` = rated voltage / leakage current, or the grading resistance across
  a series connection. The conduction loss is R_on·I² and the leak loss V²/R_off. A resistor
  with two values has no threshold voltage, no switching loss and no snubber; add a source
  or an RC branch where they matter. A `diode`, `controlled_switch` or `thyristor` that the model leaves
  at a default and that blocks more than 10 kV (more than one device does) is listed in
  warning W271 with its blocked voltage, V²/R_off and R_on·I; writing the values in the
  model, also the default ones, is taken as a decision and gives no warning.
- `controls` is a list of control blocks (see [Controls](#controls)); the name of a block
  is the name of its output signal, and names are unique across components and blocks. A
  `controlled_switch` is on while its `gate` signal is >= 0.5; a `thyristor` is fired while
  its `gate` signal is >= 0.5. Blocks are evaluated at every
  grid point on the circuit solution there; their outputs act on the circuit over the next
  step. A signal output `{"type": "signal", "signal": "pwm"}` gives the column `S(pwm)`.
- PWM edges fall on grid points: the duty realized differs from the reference by less than
  `time_step_s × frequency`. Choose a duty or carrier whose crossings do not fall exactly
  on grid points (D = 0.4 with 100 steps per period does), or rounding decides them.
- A reference limited to exactly the maximum or the minimum of a `triangle_wave` (a clipped
  modulation) switches nothing at the vertices of the carrier. A `comparator` ignores the last
  1e-7 · `time_step_s` around a vertex, so it cannot find the peak of a carrier with a level closer
  to it than that ([numerical-method.md](numerical-method.md#switching-instants-within-a-step)).
- `simulation.switching`: `grid` is what the five items above describe.
  `interpolated` places every switching instant within its time step and splits the step
  there: a `switch`, a `fault` and a `step` waveform act at their times, a diode and a
  contact that opens at a current zero at the zero crossing, a `controlled_switch` at the
  instant its gate signal crosses 0.5, a `thyristor` at the instant its gate fires it or
  at the zero crossing of its voltage while fired (the controls are still evaluated at grid points: a
  constant reference gives exact PWM edges, a measured one is held for a step). The output
  rows stay on the grid; the times in `events.csv` and in the summary are the instants
  themselves, no longer grid points. The error of a switching instant falls from first to
  second order in `time_step_s`: a 10 kHz buck converter at 10 µs is 1000 times more
  accurate than with `grid` at 1 µs, for about 20 % more time per step. The summary counts
  the instants (`solver.instants_within_steps`) and the steps that were divided
  (`solver.split_steps`). The default depends on the format
  version: `interpolated` for a model of version `"0.10"` or later, `grid` for an older
  one, so that the events and rows of existing models stay as they were (reading a model
  of `"0.10"` without the field sets it to `"interpolated"`, and the summary reports
  it). **For power electronics (PWM, rectifiers) and for diodes at the end of a line, use
  `interpolated`**; a model of an older version sets it (`examples/buck_interpolated.json` against `examples/buck.json`). See
  [numerical-method.md](numerical-method.md#switching-instants-within-a-step)
  for the method and its limits (W270, W276). The commands act at their own times, to 1e-6 of a
  step. In an ill-conditioned circuit (a contact of micro-ohms beside ordinary resistances) the
  matrix of a short part of a step can be singular although that of the step is not. The part is
  then solved with the matrix of a longer one, and the run gives W276 and the summary has
  `moved_instants` (absent otherwise): `moved` (the number of commands, zero crossings and
  corners of sources beside such parts), `largest_shift_s` (how late their effect can come at
  most), `component_count`, and `components` (the names of the first 10, in the order of the
  model). The row at the end of such a part shows voltages of up to one step later, and can be far
  off; the currents of coils are those of its own time. A diode, a thyristor, a gap or a contact that
  waits for a current zero beside it can switch up to one step early. `vanished` is 0: no command is taken at the time of another any more. What the commands
  of one time do in one component (the phases of a breaker, the parts of a transformer whose tap
  changes) counts once.
- With both methods and both settings, a step in which a cut current (or a discharged voltage)
  would overshoot into a diode, a thyristor, a gap or a `nonlinear_resistor` that keeps it is
  solved again in short parts, and the steps after it while it still oscillates
  ([numerical-method.md](numerical-method.md#overshoots-into-a-one-way-element)). In these steps
  the zero crossings are placed within the step also with `grid`: a diode, a thyristor and a
  contact that opens at a current zero then act between grid points, and
  `solver.instants_within_steps` and `solver.split_steps` count them. Scheduled actions and gate
  signals stay on the grid. W275 tells when an oscillation was too fast or too long to be
  followed; a run without it can still be wrong. With `grid` this does not help a coil that is
  cut at the very grid point at which a diode opens too, which is common in a PWM converter with
  fewer than 100 steps in a period: use `interpolated` there. Converters with snubbers and few
  steps in a period take several times as many solves.
- `simulation.output_interval_steps` (default 1) records one row every n steps.
- `simulation.linear_solver`: `auto` (default: dense LU below 16 unknowns, sparse LU from
  there on), `dense` or `sparse`. The summary reports the solver used and the largest
  condition estimate of its factorizations.
- `simulation.partitioning` and `simulation.threads` (format version `"0.5"`): a
  `bergeron_line` (and a `frequency_dependent_line`, a `phase_domain_line`, or an
  `inductor`/`coupled_rl` with [`"artificial_line": true`](#artificial-one-step-lines) from
  format `"0.24"`) has no matrix entry between its two ends,
  so a circuit whose areas only such lines join is solved area by area, each part with its
  own matrix.
  `partitioning` is `auto` (default: divided at these lines, where parts that a physical line joins
  stay together up to 48 named nodes, 16 three-phase buses; parts separated by an explicit
  `artificial_line` are never merged back together), `every_line` (divided at
  every such line) or `off` (one matrix). A line whose buses another component also joins
  (a `pi_line` beside it, a transformer) does not divide. With `auto` the lines at which
  the parts that stay together are cut can depend on the order of the components: in
  random rings of PWM inverters, reordering the components cut other lines and changed the
  results by 19 to 24 % of the largest values (the same number of parts); `every_line`
  does not depend on it. `threads` (default 1) is the
  largest number of threads that solve the parts side by side, or `"auto"` (format
  `"0.21"`) for as many as the machine offers (the logical processors that the process may
  run on: on Windows those of its affinity mask, as `start /affinity` sets it, within one
  processor group, so 64 at most; on Linux those of its affinity and the CPU limit of its
  cgroup; on macOS, which has no affinity masks of processes, every logical processor); the solver uses fewer when the parts are few
  or small, and measures during the run whether the threads gain in the steps with
  switching actions (they do when the parts have much to do in a step, such as converters
  with many switching instants, and not when they have little). `openkeito run --threads N`
  (or `--threads auto`) overrides the model, and `--thread-search once|off` measures only
  near the start or not at all (below). The rows, events and counts do not depend on
  the number of threads (to the last bit), also those of [a run that
  fails](#what-a-failed-run-leaves). Every
  part takes its own switching actions and instants within a step, and a part in which
  nothing happens takes a regular step (`solver.switching_by_parts`; not when a line
  between parts has a travel time of one step or is a `frequency_dependent_line` or a
  `phase_domain_line`, or with
  a `flip_flop` or `hysteresis` block, or with `interpolated` a `timer` with `count_from`
  `"instant"` such as the dead time of a `two_level_bridge`): divided and undivided runs then differ by the
  error of the method of the order of a step (1e-13 to 5e-2 of the largest values in the
  tests; 1.3e-6 in `line_areas.json`), and with the variable `OPENKEITO_WHOLE_SWITCHING`
  set, which solves the steps with actions over the whole circuit, they agree to rounding.
  A switching action factorizes only the matrix of its part. The summary reports
  `solver.parts`, `solver.largest_part_unknowns`, `solver.links` (lines between parts),
  `solver.threads` (the most threads that solved a step; it depends on the machine and
  on what the run measured, so it can differ between runs), `solver.switching_by_parts` with
  `solver.switching_whole_reason` (why not), `solver.steps_with_actions` with
  `timing.action_steps_s` (the steps not solved as steps without an action, and their
  time), and—only when at least one component sets `"artificial_line": true`—`solver.artificial_lines`
  (omitted when unused, so summaries of models without artificial lines are unchanged). Each
  entry of `solver.artificial_lines` has:

  | Field | Content |
  |---|---|
  | `component` | Name of the `inductor` or `coupled_rl` component |
  | `delay_steps` | Travel time in time steps (always `1`) |
  | `delay_s` | Travel time τ = `time_step_s` in seconds |
  | `added_capacitance_f` | List of modal added shunt capacitances C_k = h² / L_k in farads (length 1 for `inductor`, N for N-conductor `coupled_rl`; zero-sequence first then two positive-sequence modes for sequence parameters) |
  | `self_resonance_hz` | Branch self-resonance 1 / (2πh) in hertz |
  | `quarter_wave_hz` | Quarter-wave resonance 1 / (4h) in hertz |
  | `decouples_parts` | `true` when the two ends lie in different solved parts, `false` when `partitioning` is `"off"` or a parallel non-decoupled path keeps both ends in one part (W351) |

  W301 says
  when `threads` asks for more than one thread in a circuit that is one part. In
  `openkeito batch`, cases that run at the same time use one thread each (also with
  `"auto"`). `simulation.threads` in the summary is what was asked for (a number or
  `"auto"`), `solver.threads` what the run used: the most threads that solved a step,
  which is the most the search tried, not the number it chose.
  How the run chose its threads is in `timing.thread_choice`, present only in a run that
  searched (the parts take their own switching actions, the run has more than one thread
  and uses neither `OPENKEITO_EXACT_THREADS` nor `--thread-search off`, and it ran long enough to end a search;
  otherwise the key is absent, not `null`). It is in `timing` because it depends on the
  machine and on the moment, like the times, and it is not among the counts of `solver`.
  Its fields:

  | Field | Content |
  |---|---|
  | `candidates` | The numbers of threads that could be chosen, from 1 to the threads of the run (a number that leaves the heaviest thread as busy as a smaller one is left out) |
  | `guess` | The number the first search started from (the work of the parts) |
  | `threads` | The number chosen by the last search |
  | `searches` | Searches made: one after the first 64 steps, then every 16384 steps (with `--thread-search once` always 1) |
  | `measured_steps` | Steps spent measuring candidates |
  | `decisions` | The first 8 searches: `step` (steps solved by parts when it ended), `threads` chosen, `us_per_step` (microseconds per step of every candidate measured, each with the smaller of its measurements) and `stopped` (candidates whose measurement ended early because they were much slower) |
  | `decisions_truncated` | `true` when there were more than 8 searches |

  ```json
  "thread_choice": {
    "candidates": [1, 2, 4, 6, 8, 12, 16, 24], "guess": 24, "threads": 16,
    "searches": 2, "measured_steps": 672,
    "decisions": [
      {"step": 400, "threads": 16, "us_per_step": {"1": 286.4, "12": 77.1, "16": 69.6, "24": 75.6}, "stopped": [1]},
      {"step": 17168, "threads": 16, "us_per_step": {"1": 293.6, "16": 65.4, "24": 70.4}, "stopped": [1]}
    ],
    "decisions_truncated": false
  }
  ```

  `openkeito run --thread-search` (in Python `thread_search`) says how often the run
  measures; it is an option of the run and not a field of the model:

  | Value | Meaning |
  |---|---|
  | `repeat` | The default: near the start, and again after every 16384 steps |
  | `once` | Near the start only. The number chosen then holds to the end, also when it is a slow one or the load of the parts changes later. Not recommended |
  | `off` | Never. Every step is solved on the threads asked for (`--threads` or `simulation.threads`), at most one per logical processor and one per part, also when fewer would be faster; there is no `thread_choice` |

  The rows, events and counts are the same with all three. When it is not `repeat`, the
  summary repeats it as `simulation.thread_search`. When the fast number of threads is known, use
  `--threads N --thread-search off`, otherwise the default: `once` kept a slow number in 5 of 20
  runs of one model and in 9 of 20 of another, and those runs took 12 to 45 % longer
  ([measurements](performance.md#the-output-thread-the-search-for-threads-and-lighter-csv-text)).

  The times are those of the search, a few dozen to a few hundred steps each, not of the
  run. The variable `OPENKEITO_THREAD_LOG` (set to anything but `""` or `0`) also writes every
  segment and decision to the standard error stream. See
  [numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)
  and the times in [performance.md](performance.md); `examples/line_areas.json`
  is three areas joined by two lines.
  How the run grouped its parts on the threads is in `timing.part_balance`, present only
  in a run in which the groups could be made by the switching events of the parts: the
  parts take their own switching actions and at least one step was solved on two or more
  threads with at least three parts per thread while the threads stayed the same (the
  choice of the threads held, or `OPENKEITO_EXACT_THREADS`). Otherwise the key is absent,
  not `null`: one part, one thread, fewer than three parts per thread (8 parts on 4 or 8
  threads), the steps with actions over the whole circuit, or a run whose threads were
  only measured. Like `thread_choice` it is in `timing` and not among the counts of
  `solver`: a group decides which thread solves a part, not what the part computes, so the
  rows, events and counts do not depend on it. Its fields:

  | Field | Content |
  |---|---|
  | `weights` | What the groups of the last steps on the threads were made from: `"work"` (the unknowns and elements of the parts) or `"events"` (that work times 1 + 4 × the switching events of the part per step in the window that made the groups again) |
  | `regroups` | Times the groups were made again from the events, at most once per window |
  | `windows` | Windows of 512 steps counted (on the same threads, while the choice of the threads held) |
  | `last_group_loads` | The load of every group after the last window: the sum over its parts of work × (1 + 4 × events per step) in that window; before the end of the first window, the work of the groups of the first step counted |

  ```json
  "part_balance": {
    "weights": "events", "regroups": 1, "windows": 2,
    "last_group_loads": [568.546875, 594.484375]
  }
  ```

  With `OPENKEITO_THREAD_LOG` every change of the groups also goes to the standard error
  stream. See [numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)
  and [performance.md](performance.md#groups-of-parts-by-their-switching-events-issue-24).
- `openkeito validate` rejects two kinds of circuits whose equations have no single
  solution, which a run would only find as E200. E142: a loop of ideal branches (voltage
  sources, three-phase sources without `impedance`, closed switches with
  `on_resistance_ohm` 0, faults without
  resistance, ideal transformers, the outputs of `vcvs` and `ccvs` and the sense ports of
  `cccs` and `ccvs`), in which nothing divides the current: put a small
  resistor in series or give the source an impedance. E143: nodes that only current
  sources, open switches without `off_resistance_ohm` and faults that have not started connect to the rest, so that
  nothing holds their voltage: add a resistor to gnd or across the switch. Both look at
  the state at t = 0 (a `switch` with `close_time_s` 0 is closed, a fault with
  `start_time_s` 0 is on). A state that the switches and faults reach later in the run by
  their times is checked the same way and gives the warnings W142 and W143, which name
  the component that acts and the time (for a `switch` or `three_phase_switch` with a
  `command`, the state that the command can lead to: "if the command of … opens it"); a contact that opens at a current zero opens
  later than its command, so a loop that lasts only until then is not seen. A component
  with a resistance, an inductance or a capacitance holds its nodes: a `diode` and a
  `controlled_switch` (or `thyristor`) by their off resistance, and a node between capacitors has the
  voltage that their charges give it. Circuits with dependent sources have more
  checks, E144, E145 and W144 (see [Dependent sources](#dependent-sources)).
- Format version `"0.2"` adds diodes, controlled switches, controls, signal outputs and
  `output_interval_steps`; `"0.3"` adds the three-phase components below, `bus_voltage`
  outputs, `simulation.initialization`, `simulation.linear_solver` and `frequency_scan`;
  `"0.4"` adds `three_phase_load`, `three_phase_current_source` and
  `three_phase_ideal_transformer`; `"0.5"` adds `bergeron_line`,
  the [nonlinear elements](#nonlinear-elements), `synchronous_machine`,
  `grid_following_converter`, `simulation.switching`, `simulation.partitioning` and
  `simulation.threads`, and the control blocks, measurements of three-phase quantities and
  controlled sources of [Controls](#controls); `"0.6"` adds
  `tap_changes` on `transformer`, `three_phase_transformer` and
  `three_phase_ideal_transformer`, `impedance_changes` on `coupled_rl`, and
  `zero_sequence_inverted` on `three_phase_ideal_transformer`; `"0.7"` adds the
  `piecewise_linear` control block, signal-name limits on `integrator`, `lag`, `pi` and
  `limiter`, `anti_windup` (`"conditional"` or `"state"`) on `pi`, and
  `"initialization": "exclude"` on circuit components; `"0.8"` adds the `expression`
  control block; `"0.9"` adds the `thyristor`; `"0.10"` adds the
  [dependent sources](#dependent-sources) `vcvs`, `vccs`, `cccs` and `ccvs`, the comparison
  and logical operators and the functions `acos`, `asin`, `floor`, `ceil`, `round` and
  `trunc` of [`expression`](#controls), and from it on `simulation.switching` defaults to
  `interpolated`; `"0.11"` adds `dc_nodes` on
  [`grid_following_converter`](#grid-following-converter), a signal name as `output_max`
  of `pi_dq` and the control block [`dll`](#control-dlls); `"0.12"` adds the
  [`grid_forming_converter`](#grid-forming-converter); `"0.13"` adds
  optional `on_resistance_ohm` and `off_resistance_ohm` on `switch`, and on
  `grid_forming_converter` the LC filter `filter`, the current limit `current_limit_method` and
  the damping of the machine against a phase-locked loop (`damping_reference`); `"0.14"` adds
  the [`controlled_resistor`](#controlled-resistor), `turn_off_time_s` on
  `thyristor`, the control blocks `timer`, `flip_flop`, `hysteresis`, `sample_hold`,
  `sampler` and `derivative`, and `nodes` on `pi_line`, `bergeron_line` and `coupled_rl`
  for [N conductors](#lines-and-coupled-branches-of-n-conductors) with N×N matrices;
  `"0.15"` adds the
  [`frequency_dependent_line`](#frequency-dependent-line) and `sparkover_voltage_v` on
  `nonlinear_resistor` (an arrester with a [series gap](#nonlinear-elements)); `"0.16"`
  adds the [`two_level_bridge`](#two-level-bridge), the
  [`three_phase_switch`](#breakers), `command` and `close_at_voltage_zero` on `switch`, the
  control block [`table_2d`](#controls), `count_from` on `timer`, the
  [`electrolyzer_stack`](#electrolyzer-stack) and the fault ride-through fields of the
  [grid-following converter](#grid-following-converter) (`block`, `blocked_behavior`,
  `pll_freeze_voltage_pu`, `pll_release_voltage_pu`, a signal as `priority` and
  `current_limit_pu`) with `priority_signal` and a signal as `maximum` of `dq_limiter` and
  `hold` of `pi_dq` and `pll`, and the steady-state initialization solves the
  [dc part](#steady-state-initialization) of a model of this version or a later one; `"0.17"`
  adds the [`voltage_dependent_load`](#voltage-dependent-load) and the
  waveforms `table`, `ramp`, `double_exponential` and `heidler` of the
  [sources](#source-waveforms); `"0.18"` adds the
  [`phase_domain_line`](#phase-domain-line) and `limit_gain_scaling` of the
  `grid_forming_converter`, and from it on the default `threshold_pu` of the virtual impedance
  of a `grid_forming_converter` follows its operating point (1 in older versions: raising the
  version of a model that omits it changes the run of a converter above 1 per unit, unless
  `"threshold_pu": 1` is written); `"0.19"` adds the
  [`controlled_inductor` and `controlled_capacitor`](#controlled-inductor-and-capacitor),
  `frequency_dependence` of the [`voltage_dependent_load`](#voltage-dependent-load), the
  block [`frequency_meter`](#frequency-meter), and the values `"zero_state"` and
  `"operating_point"` of the `initialization` of a component
  ([partial initialization](#partial-initialization)); `"0.20"` adds the
  [`shaft`](#shaft-of-several-masses) and the [`saturation`](#magnetic-saturation) of a
`synchronous_machine` and the [`induction_machine`](#induction-machines); `"0.21"` adds `"auto"` as
  `simulation.threads`; `"0.22"` adds `temperature_signal`,
  `minimum_temperature_c`, `maximum_temperature_c`, `reversible_voltage_slope_v_per_c` and the
  physical `tafel` block (in place of the coefficients of Ulleberg) to the
  [`electrolyzer_stack`](#electrolyzer-stack), and the
  [`transformer` of three to eight windings](#transformers-of-three-or-more-windings) with
  `short_circuit` and `magnetizing_leakage`; `"0.23"` adds the block
  [`positive_sequence`](#positive-sequence), `hold_angle_inputs` and `hold_angle_minimum_pu` of
  the `pll`, and `pll_hold_angle` of the `grid_following_converter` (any value of it, also
  `"advance"`); `"0.24"` (the current version) adds
  [`artificial_line`](#artificial-one-step-lines) on `inductor` and `coupled_rl` (replacing a
  series branch with an artificial one-step travelling-wave line to decouple parts of the
  circuit, with mandatory warning W350). Models of an older
  version are read as before (in them, the names of the six functions stay free for signals and
  variables of an `expression`). A field of a later version written at its default value
  (`close_at_voltage_zero` false, `count_from` `"grid"`, as `zero_sequence_inverted` false
  since `"0.6"`) is not an addition: it changes nothing, and an older version accepts it
  without E102.

## Source waveforms

The `waveform` of a `voltage_source` (V) or a `current_source` (A). With x = t − `start_time_s`
(0 by default):

| `type` | Value |
|---|---|
| `dc` | `value` |
| `sine` | `offset` + `amplitude`·sin(2π·`frequency_hz`·t + `phase_deg`) |
| `step` | `before`, then `after` from `time_s` on: a switching action (see [Conventions](#conventions)) |
| `table` | the points (`times_s`, `values`) joined by straight lines; the first value before the first time, the last after the last |
| `ramp` | 0 up to x = 0, `peak` at x = `front_time_s`, then the straight line that has `peak`/2 at x = `half_value_time_s`, down to 0 and 0 from there on; without `half_value_time_s` the peak holds |
| `double_exponential` | `amplitude`·(e^(−αx) − e^(−βx)) for x > 0, with α = `alpha_per_s` (the tail) and β = `beta_per_s` > α (the front) |
| `heidler` | (`peak`/η)·k/(1 + k)·e^(−x/T2) for x > 0, with k = (x/T1)ⁿ, T1 = `front_time_constant_s`, T2 = `decay_time_constant_s`, n = `exponent` (10 by default) and η = e^(−(T1/T2)·(n·T2/T1)^(1/n)) |

```json
{"type": "current_source", "name": "STROKE", "nodes": ["gnd", "top"], "waveform":
 {"type": "heidler", "peak": 30000.0, "front_time_constant_s": 1.8e-6, "decay_time_constant_s": 9.5e-5,
  "start_time_s": 5e-6}}
```

The last four need format version `"0.17"`. They are functions of the time: every stage of a
step takes the value at its own time, with no delay, and no event is recorded. At the grid
points they are their closed forms to rounding (1.8e-15 at a peak of 10). With `"switching":
"interpolated"` a step is divided at the points of a table, the corners of a ramp and the start
of a double exponential, so that the error stays of second order where they lie within a step
(2.2e-5 in place of 6.6e-5 of the peak in an R-C circuit at 1/30 of its time constant, a
quarter at half the step). A step that holds more than 10 such points (a table finer than the
steps) is divided only at the sharp ones, where the slope jumps by at least half of the steepest
slope that the waveform has in the step: where a surge sets in or turns at a peak. Between them
its stages take the table at their own times, like a function. Use a time step shorter than the
front: a finer table does not replace it. A 1.2/50 µs surge (time constant of the front 0.4 µs)
on an R-C circuit of 1 µs at steps of 1 µs has an error of 1.4e-4 of the largest voltage with a
table of 10 points per step, every one of which divides it, and of 1.1e-2 to 1.4e-2 with 11 to
200 points per step (1e-1 with `"switching": "grid"`); a front of 5 µs on a circuit of 5 µs has
5e-6 and 6e-4 (2e-3). These errors are those of 2S-DIRK. Under the trapezoidal rule, that of the
1.2/50 µs surge with more than 10 points per step is about half as large: at 50 points per step, a
circuit of 1.1 µs and 20 places of the start within a step, the median was 3.3e-3 and the largest
3.8e-3, against 7.8e-3 and 1.3e-2 under 2S-DIRK; for the built-in `double_exponential` 5.9e-3 and
7.8e-3, against 7.8e-3 and 1.3e-2. (Up to 0.39.2 the trapezoidal rule gave 7.3e-2 and 1.4e-1 for
both.) It solves the two steps after every such point with
[three stages](numerical-method.md#the-steps-after-a-corner-of-a-source-waveform), so a table with a
point in every step takes about three times the solves: use 2S-DIRK, or a coarser table. Behind a
line its rows can still alternate after a corner; use 2S-DIRK there. With `"switching": "grid"` a
circuit with an [`artificial_line`](#artificial-one-step-lines), or with a `bergeron_line` whose
travel time is exactly one step, does not take the three stages, and its rows can alternate near the
source too. Times that are not ascending
and tables without one value per time are E242, other values out of range E130.

- The peak of a double exponential is below `amplitude`: it is at x = ln(β/α)/(β − α).
- The factor η of the function of Heidler is an approximation for T1 short against T2. For n =
  10 the peak is up to 0.9 % below `peak` for T1 up to T2/10 (0.3 % for T1 = 19 µs and T2 = 485
  µs), 4.4 % below it at T2/2 and 9 % as T1 comes near T2; for n = 2 it is up to 7 % above
  `peak` for T1 up to T2/10 (6 % for T1 = 1.8 µs and T2 = 95 µs), 11 % below it at T2/2 and 24 %
  near T2. T1 ≥ T2 is an error (E130): with the two exchanged the peak would be wrong by orders
  of magnitude.
- A [controlled source](#controlled-sources) with the same function one time step ahead gives
  the same rows to rounding (2.6e-13 of the largest value) in a circuit without storage, under
  the trapezoidal rule, and for waveforms of straight lines whose corners lie on grid points.
  Under 2S-DIRK a curved waveform differs within a step: the controlled source follows its
  chord, the independent one the function itself. Under the trapezoidal rule a
  `double_exponential` differs so in the two steps after its start, and a circuit with storage
  gives the same rows only where a corner of an independent source in the same part of the
  circuit gives it the same stages: the corners of a controlled source are not known.
- With `"initialization": "steady_state"` these waveforms count with their value at t = 0, as a
  dc source (format `"0.16"` on): a surge that starts later is 0 there, and the circuit starts
  in the steady state of its sines. The comparison with the steady state ends when the waveform
  leaves that value.

Example: `examples/lightning_waveforms.json` (one stroke with the four waveforms).

The function: F. Heidler, "Travelling current source model for LEMP calculation," *Proc. 6th
Int. Zurich Symp. on EMC*, 157–162, 1985, which secondary sources give as its origin (not read
here). The calculation of its constants: F. Heidler, J. M. Cvetić, B. V. Stanić, "Calculation
of lightning current parameters," *IEEE Trans. Power Delivery* 14(2), 399–404, 1999,
doi:10.1109/61.754080; the formula of η was not checked against the text of the paper. T1 = 19
µs and T2 = 485 µs with n = 10 above are constants of IEC 62305-1:2006, annex B, as V. Javor,
"New functions for representing IEC 62305 standard and other typical lightning stroke
currents," *J. Lightning Research* 4 (Suppl. 2: M2), 50–59, 2012,
doi:10.2174/1652803401204010050, quotes them; the standard itself was not read, and whether its
edition of 2024 has the same constants was not checked.

## Dependent sources

```json
{"type": "vcvs", "name": "A1", "control": ["gnd", "m"], "output": ["out", "gnd"], "gain_v_per_v": 1e5},
{"type": "vccs", "name": "G1", "control": ["c", "gnd"], "output": ["gnd", "o"], "transconductance_s": 0.02},
{"type": "cccs", "name": "F1", "sense": ["p", "x"], "output": ["gnd", "s"], "gain_a_per_a": 16.5},
{"type": "ccvs", "name": "H1", "sense": ["s1", "s2"], "output": ["e", "gnd"], "transresistance_ohm": 75.0}
```

The four controlled sources of modified nodal analysis (format version `"0.10"`): a voltage
(`vcvs`) or a current (`vccs`) proportional to a voltage of the circuit, and a current
(`cccs`) or a voltage (`ccvs`) proportional to a current. The relation is part of the
circuit equations, so it holds within each time step; a `controlled_voltage_source` or
`controlled_current_source` that follows a control signal is one time step late instead
([Controlled sources](#controlled-sources)). The gain is a constant, and the sources are
single-phase (three of them make a three-phase one).

- **Ports.** Each source has two ports of two nodes. `control` [+, −] gives the
  controlling voltage V(control[0]) − V(control[1]) and draws no current: it connects
  nothing, so a node that only control ports reach is not connected to gnd (E141).
  `sense` [from, to] is an ideal branch of 0 V placed in the circuit (an ammeter); the
  controlling current is the current from `sense[0]` through it to `sense[1]`. A source
  measures the current of its own sense port only: to measure the current of a
  component, put the sense port in series with it.
- **Output and signs.** `vcvs`: V(output[0]) − V(output[1]) = `gain_v_per_v`·V(control);
  `ccvs`: the same with `transresistance_ohm`·I(sense). Their output current I(<name>) is
  positive from `output[0]` through the source to `output[1]`, as for a `voltage_source`.
  `vccs`: the current `transconductance_s`·V(control) flows from `output[0]` through the
  source to `output[1]`, that is, into `output[1]`, as for a `current_source`; `cccs`: the
  same with `gain_a_per_a`·I(sense). The columns are `I(<name>)` (the output current) and,
  for `cccs` and `ccvs`, `I(<name>.sense)`; there is no `U(<name>)`: record the node
  voltages. A gain may be 0 (an output of 0 V, or an open output) and must be finite (E130).
  The two nodes of a port must differ (E123); a sense port and an output may be at the
  same two nodes.
- **Within the step.** An inverting amplifier with a `vcvs` of gain A = 1e5 (or 1e6) as the
  operational amplifier, R_f/R_in = 10, has the gain −(R_f/R_in)/(1 + (1 + R_f/R_in)/A) of
  the closed form to 3.3e-16 at every time step tried (10, 2.5 and 1 µs). Built with a
  `controlled_voltage_source` that follows a `gain` block of −A on the measured inverting
  input, the amplifier is one step late: the output grows by −A·R_in/(R_in + R_f) =
  −9.09e3 per step, and at 10 µs the run stops with E251 at 0.77 ms
  (`crates/openkeito-core/tests/dependent_sources.rs`).
- **Ideal transformer.** Per phase, a `cccs` with its sense port from the primary node p to
  an inner node x and its output from gnd into the secondary node s (gain n), and a `vcvs`
  from x to gnd controlled by V(s) (gain n), give V(p) = n·V(s) and n times the primary
  current out of s: an ideal transformer of ratio n. It agrees with
  `three_phase_ideal_transformer` (three such phases against YNyn0) and with `transformer`
  (with half the leakage impedance as R and L on each side) to 3.2e-13 of the peak with a
  resistive load, an RL load that is switched on, a short circuit cleared at the current
  zeros and from the steady state, and with a diode bridge to 1.1e-10 of the peak with the
  switching instants within 9.0e-14 s; the row at t = 0+, the worst conditioned solution
  of a run, agrees to the rounding bound of the solver (the condition estimate times the
  machine epsilon) (`crates/openkeito-core/tests/ideal_transformer.rs`).
- **Validation.** The output of a `vcvs` or a `ccvs` and a sense port are ideal branches:
  in parallel with a voltage source or a closed switch, or in a loop of such branches,
  they make the equations singular (E142, W142). The output of a `vccs` or a `cccs` is a
  current source: a node that only it and other current sources reach is not held
  (E143, W143). E144: gains that close a loop of gain exactly 1 — a `vcvs` that measures
  its own output with gain 1, two that measure each other's output with k1·k2 = 1, a
  `cccs` whose output current flows back through its own sense port with gain 1, a `ccvs`
  of 0 Ω across its own sense port. Validation finds them by solving the equations of the
  state at t = 0 of every connected group of the circuit that has dependent sources, with
  its conductances drawn at random (twice, from a fixed seed): equations that are singular
  for random conductances are singular for practically any. A group found singular is
  solved twice more with its gains drawn at random too. When that is singular as well, no
  gain helps, and the error is E145 in place of E144: the connections alone leave a
  current or a voltage undetermined for any gain; its hint asks for a small resistor in
  the loop, or one to gnd. Not checked: a group with more than 600 unknowns, the states
  that switches reach later in the run, and gains near but not exactly at a singular
  value; the run then stops with E200, whose hint names the dependent sources of the part
  that is singular, or with E208 where the gains cancel the conductances to a rounding
  error ([Diagnostics](#diagnostics)). W144: a loop of the outputs of `vcvs` or `ccvs` and sense ports, whose
  current only the gains can determine. They do when the loop has the output of a `ccvs`
  (across its own sense port, r·I = 0 gives I = 0 for r ≠ 0; with r = 0 it is E144), or
  when the output of the `cccs` or `ccvs` that measures the current changes the voltage
  that the `vcvs` of the loop measures: the output of a `vcvs` across the sense port of a
  `cccs` whose output feeds the node the `vcvs` measures holds V(c) = 0, and β·I balances
  the current into that node (with β = 0, or with k = 0, it is E144). The run then
  completes. When the measured current does not change that voltage, nothing determines
  it, whatever the gains, even when it flows back into the circuit: a `cccs` that only
  feeds a load, or one that feeds node c while the `vcvs` measures the node i that a
  voltage source holds (1e-3 Ω in the loop makes it valid). That is E145, and the run
  does not start; in a group of more than 600 unknowns it stays W144, whose hint says
  so, and the run stops with E200. E145 is also a node that
  only current sources, the outputs of `vccs` and `cccs` and control ports reach (without
  the control port it is E143): the row of the `vcvs` has its voltage, but the voltage
  only sets the output, and nothing determines it.
- **Conditioning.** A large gain raises the condition estimate of the matrix, from which
  the solver sets the thresholds of the diode states and, with `"switching":
  "interpolated"`, the shortest part of a split step. A precision rectifier (an
  operational amplifier of gain 1e5 or 1e6 with two diodes) has a condition estimate of
  1e3 and switches within 3.5e-13 s of the zeros of its input. Weakly held nodes count
  more: with the DC side of a bridge held only by blocking diodes and 1 MΩ, the ideal
  transformer built from dependent sources has a condition estimate 7.6 times that of
  `transformer`, and a turn-off 1.1e-8 s before a grid point is taken at the grid point in
  the one run and within the step in the other. Hold such nodes by a resistance (100 Ω in
  the test) where the instants matter.
- **Elsewhere.** The steady-state initialization and `openkeito scan` use the same
  relations with phasors. A dependent source with `"initialization": "exclude"` is left
  out of the phasor solution (open). A dependent source joins the parts of a divided
  circuit: a `bergeron_line` whose two ends a dependent source connects does not divide
  it (`solver.parts` in the summary), with the same rows as without the division. To keep
  the division, connect the two areas only through the line.

## Three-phase circuits

```json
{"type": "three_phase_source", "name": "G1", "bus": "src", "line_voltage_rms_v": 66000.0, "frequency_hz": 50.0,
 "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.0159, "r0_ohm": 1.0, "l0_h": 0.0477}},
{"type": "pi_line", "name": "LINE1", "buses": ["src", "b2"], "length_km": 50.0, "sections": 2,
 "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.0009, "c1_f_per_km": 1.25e-8,
            "r0_ohm_per_km": 0.2, "l0_h_per_km": 0.003, "c0_f_per_km": 6.0e-9}},
{"type": "three_phase_transformer", "name": "T1", "buses": ["b2", "b3"], "vector_group": "YNd11",
 "rated_voltage_kv": [66.0, 6.6], "rated_power_mva": 30.0, "rated_frequency_hz": 50.0,
 "impedance_percent": 10.0, "resistance_percent": 0.5},
{"type": "fault", "name": "F1", "bus": "b2", "phases": ["a"], "ground": true, "start_time_s": 0.1, "clear_time_s": 0.2},
{"type": "three_phase_load", "name": "LD1", "bus": "b3", "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
 "active_power_mw": 5.0, "reactive_power_mvar": 1.5},
{"type": "three_phase_current_source", "name": "PV1", "bus": "b3", "current_rms_a": 400.0, "frequency_hz": 50.0,
 "angle_deg": -10.0}
```

- A bus `b2` stands for the phase nodes `b2.a`, `b2.b` and `b2.c`; `"gnd"` as a bus is gnd
  in every phase. A terminal can also be written as three node names, such as
  `["n", "n", "n"]` for a star point. Single-phase components connect to a phase by its
  node name (`"nodes": ["b2.a", "gnd"]`).
- Phasors are rms with a cosine reference: x(t) = √2·|X|·cos(ωt + ∠X). The phase sequence
  is a, b, c (b lags a by 120°). `three_phase_source` gives
  v_a = √(2/3)·V_LL·cos(ωt + angle_deg); `angle_deg` is the angle of a power-flow voltage.
- Coupled impedances are written either with positive- and zero-sequence values
  (`{"type": "sequence", ...}`: self (Z0 + 2 Z1)/3, mutual (Z0 − Z1)/3) or as 3×3 matrices
  (`{"type": "matrix", ...}`, symmetric; L and C positive definite).
- `pi_line` has `sections` cascaded pi sections, each with half its shunt capacitance at
  each end. `transformer` (single-phase, two windings) and `three_phase_transformer` (a bank
  of three single-phase units) are ideal transformers with the leakage impedance split equally
  between the windings and the magnetizing branch on the side of winding 0 (T equivalent); a
  `transformer` of three or more windings is described
  [below](#transformers-of-three-or-more-windings).
  `impedance_percent`, `resistance_percent`, `no_load_current_percent` and
  `no_load_loss_kw` are u_k, u_r, i_0 and P_fe on the rating. The clock number of
  `vector_group` means that the low-voltage side lags by n·30° (Yy0/6, Yd1/5/7/11,
  Dy1/5/7/11, Dd0/6, with N/n for a star point brought out).
- `bergeron_line` is a line with distributed constant parameters, solved with travelling
  waves (format version 0.5). It has the fields of `pi_line` without `sections`:
  `{"type": "bergeron_line", "name": "LINE1", "buses": ["b1", "b2"], "length_km": 100.0, "per_km": {...}}`.
  The line is split into three modes, each a lossless line with Zc = √(L/C) and the travel
  time ℓ·√(L·C), with its resistance lumped as R/4 at each end and R/2 in the middle:
  sequence values give the zero-sequence mode and two line modes, matrices the modes of
  L·C (the resistance matrix must be nearly diagonal in them: E231, W231).
  - Every mode needs a travel time of at least `time_step_s` (E230 names the travel times
    and the largest step); a shorter line is a `pi_line`.
  - A travel time that is a whole number of time steps is reproduced without error. Any
    other one is read at the same place of the step from four stored steps, by the cubic
    through them (of fourth order); a steep front is spread over about three steps each
    time it is read, with an overshoot of up to 1/16 of it. Below two time steps the
    reading is a straight line between two steps, which smooths more (W235). Where fronts
    matter, choose `time_step_s` so that it divides the travel times
    ([numerical-method.md](numerical-method.md#travelling-wave-lines)).
  - The lumped resistance is accurate to about (R/Zc)²/8 (W230 when R exceeds Zc); the
    parameters do not depend on frequency.
  - The columns are those of a pi line: `I(LINE1.0.a)` … `I(LINE1.1.c)` from the bus into
    the line, `U(LINE1.a)` etc. Both ends count as connected to gnd for the check that
    every node has a reference (E141), not to each other: within a time step each end is a
    resistance to gnd and a source that the other end set at least one step earlier.
  - `examples/line_energization.json` switches a source onto an open 100 km line.
- `pi_line`, `bergeron_line` and `coupled_rl` can also have N conductors, written with
  `nodes` (format `"0.14"`): see
  [Lines and coupled branches of N conductors](#lines-and-coupled-branches-of-n-conductors).
- `fault` connects the listed phases through `fault_resistance_ohm` to a fault point,
  which `ground` connects to gnd through `ground_resistance_ohm`. It starts in all phases at
  `start_time_s`; after `clear_time_s` each phase opens at its own current zero.
- Columns: `{"type": "bus_voltage", "bus": "b2"}` gives `V(b2.a)`, `V(b2.b)`, `V(b2.c)`. A
  branch current of a source or coupled RL is `I(Z1.a)` etc. (from `buses[0]` to
  `buses[1]`; for a source, from the bus into the source); a pi line or transformer has
  `I(LINE1.0.a)` … `I(LINE1.1.c)`, the current from the bus into the component at terminal
  0 or 1; a fault has `I(F1.a)` etc. from the bus into the fault and, when grounded,
  `I(F1.g)` to ground. Fault phases appear as `F1.a` etc. in `events.csv`.
- `three_phase_load` is a constant impedance in star (to `neutral`, default gnd): per phase
  R = V²/P in parallel with L = V²/(ωQ) (or C = −Q/(ωV²) for Q < 0), so that it takes
  `active_power_mw` and `reactive_power_mvar` at `rated_voltage_kv` (line to line).
  `I(LD1.a)` etc. flow from the bus into the load.
- `three_phase_current_source` injects a balanced current into the bus:
  i_a = √2·`current_rms_a`·cos(ωt + `angle_deg`), b and c lagging by 120° and 240°.
  `I(PV1.a)` etc. are the injections.
- `three_phase_ideal_transformer` (`buses`, `rated_voltage_kv` [v0, v1], `phase_shift_deg`)
  is an ideal transformer without leakage or magnetizing: V(side 1) = (v1/v0)·T·V(side 0)
  in phase voltages to ground, where T turns the positive sequence by +α, the negative
  sequence by −α and keeps the zero sequence (a symmetric phase shifter; with α = 0 an ideal
  YNyn0 bank). `I(PST1.0.a)` … `I(PST1.1.c)` flow from each bus into it.
- The windings of a transformer are not connected to each other: a delta side without any
  grounded component floats and is rejected (E141). Ground it through a large resistor.

## Transformers of three or more windings

Format version `"0.22"`. A `transformer` has two to eight windings: `windings` lists the
[dot, other] nodes of each and `rated_voltage_kv` one voltage per winding. Two windings are
written as before (`impedance_percent`, `resistance_percent`) and keep their T circuit, to the
last bit. Three or more give the short-circuit impedance of every pair of windings once in
`short_circuit` instead, as a nameplate or a short-circuit test gives them: winding i driven,
winding j short-circuited, the others open.

```json
{"type": "transformer", "name": "CT1",
 "windings": [["h", "gnd"], ["s1", "gnd"], ["gnd", "s2"]],
 "rated_voltage_kv": [7.2, 0.12, 0.12], "rated_power_mva": 0.05, "rated_frequency_hz": 60.0,
 "short_circuit": [
   {"windings": [0, 1], "impedance_percent": 2.1264, "resistance_percent": 0.6},
   {"windings": [0, 2], "impedance_percent": 2.1004, "resistance_percent": 0.5},
   {"windings": [1, 2], "impedance_percent": 1.4490, "resistance_percent": 0.5}],
 "no_load_current_percent": 0.5, "no_load_loss_kw": 0.1}
```

- A pair is `{"windings": [i, j], "impedance_percent": u_k, "resistance_percent": u_r,
  "base_power_mva": S}` with i < j: u_k > 0, 0 ≤ u_r < u_k (default 0), in percent of S
  (default `rated_power_mva`) and of the rated voltages of the two windings. A nameplate
  or a power-flow tool that gives a pair on the smaller rating of its two windings writes that
  rating as `base_power_mva`.
- The pairs make one matrix of the windings 1 to N − 1 referred to winding 0 (Dommel):
  Z[k][k] = z_0k and Z[j][k] = (z_0j + z_0k − z_jk)/2, in per unit of `rated_power_mva`,
  the resistances and the reactances each. In per unit, v_k − v_0 = Σ_j Z[k][j]·i_j for
  k ≥ 1 and i_0 = −Σ_k i_k without the magnetizing current, with i_k the current into the
  dotted end of winding k: the short-circuit test of any pair gives its z_ij back.
- The circuit is an ideal transformer of ratio v_0/v_k from winding 0 for every winding
  k ≥ 1, a coupled R-L branch of N − 1 conductors with that matrix at the rated voltages
  (R_jk = R[j][k]·v_j·v_k/S, L_jk = X[j][k]·v_j·v_k/(S·ω)) between the ideal transformers
  and the windings 1 to N − 1, and the magnetizing branch across the terminals of winding 0
  ([numerical-method.md](numerical-method.md#transformers)). Its inner nodes are not in the
  results.
- The star equivalent of three windings may have a branch of zero or negative reactance
  (x 2, 8 and 3 percent give 3.5, −1.5 and 4.5 percent): the windings are passive as long as
  the reactance matrix is positive definite, which for three windings means that the square
  roots of the three pair reactances satisfy the strict triangle inequality, and does not
  depend on the winding chosen as winding 0. A set that is not is E342.
- The resistances of the windings (u_r of a pair the sum of those of its two windings) always
  give a positive semidefinite resistance matrix. Pair losses can give one that is not (their
  star equivalent has a negative resistance): the transformer is accepted with W340, which
  gives the time constant with which the currents of all windings short-circuited at once
  would grow. The steady state is defined, and a run much shorter than that time constant is
  hardly affected.
- `no_load_current_percent`, `no_load_loss_kw` and `saturation` are on the rated power and the
  voltage of winding 0, as for two windings: the magnetizing branch is across the terminals
  of winding 0. Where the saturation matters, make the winding closest to the core winding 0.
  `magnetizing_leakage` (`{"resistance_percent": .., "reactance_percent": ..}`, ≥ 0, on the
  rating and the voltage of winding 0) puts that part of the leakage of winding 0 in front of
  the magnetizing branch, which then sits behind it; the short-circuit impedances of the pairs
  do not change. Its reactance must be less than that of winding 0 with every other winding
  short-circuited, 1/(1ᵀX⁻¹1) (E342 tells the value). With half the leakage of the pair
  (0, 1) there and the other windings open, the transformer is the two-winding T circuit of
  that pair.
- `tap_changes` give `rated_voltage_kv` with one voltage per winding; the ratios, the leakage
  at the new voltages and the magnetizing branch (keeping the flux per turn of winding 0)
  change together, as one event of the transformer. A change of the percentages
  (`impedance_percent` in a tap change) is for two windings only.
- The columns `I(T1.0)` … `I(T1.<N−1>)` are the currents into the dotted end of each winding;
  a measurement chooses one with `"terminal"`. A winding may be left open.
- Diagnostics: E340 for fewer than two or more than eight windings and for lists of rated
  voltages (also of a tap change) of another length; E341 for fields that do not fit the
  number of windings (`short_circuit` or `magnetizing_leakage` with two windings,
  `impedance_percent` or `resistance_percent` with more) and for pairs that are missing,
  given twice or not two windings i < j; E130 and E132 for the values of a pair as for two
  windings; E342 and W340 as above.
- `examples/three_winding_transformer.json` has a three-winding transformer whose star
  equivalent has a negative branch, with a fault on one of its windings.

## Lines and coupled branches of N conductors

From format `"0.14"`, `pi_line`, `bergeron_line` and `coupled_rl` take `nodes` in place of
`buses`: two lists `[[from nodes], [to nodes]]` with one node per conductor at each end,
1 to 12 conductors, in the same order at both ends. Their matrices are then N×N in that
order (`per_km` of a line, `impedance` and `impedance_changes` of a `coupled_rl`), with the
fields of three phases: `{"type": "matrix", "resistance_ohm_per_km", "inductance_h_per_km",
"capacitance_f_per_km"}` for a line, `{"type": "matrix", "resistance_ohm", "inductance_h"}`
for a `coupled_rl`. Sequence values describe three phases only (E232 otherwise).

```json
{"type": "bergeron_line", "name": "LINE1", "length_km": 50.0,
 "nodes": [["b1.a", "b1.b", "b1.c", "gw1"], ["b2.a", "b2.b", "b2.c", "gw2"]],
 "per_km": {"type": "matrix",
            "resistance_ohm_per_km": [[...4 x 4...]],
            "inductance_h_per_km": [[...4 x 4...]],
            "capacitance_f_per_km": [[...4 x 4...]]}}
```

- One conductor (a tower, a single wire) is a list of one node at each end with 1×1
  matrices; four or more are, for example, three phases and a ground wire, or two circuits.
  A conductor grounded at one end has `"gnd"` there. A conductor with `"gnd"` at both ends
  (a ground wire grounded directly at both ends) is refused (E123, as any conductor with
  both ends at one node): connect the wire at each end to a node of its own and that node to
  `gnd` through the tower footing resistance (a `resistor`), or leave it out of the line
  and eliminate it in the matrices (`phase=0` in
  [`openkeito.line_constants`](python.md#line-constants)).
- The three phases of a bus written as nodes (`[["m.a", "m.b", "m.c"], ["r.a", "r.b",
  "r.c"]]` with the same 3×3 matrices) give the same results as `buses` to the last bit
  (`crates/openkeito-core/tests/n_conductors.rs`); only the names of the columns differ.
- Columns: the conductors are numbered from 1 in the order of the nodes. A line has
  `I(LINE1.0.1)` … `I(LINE1.0.N)` into the line at the first end and `I(LINE1.1.1)` …
  `I(LINE1.1.N)` at the second, a `coupled_rl` `I(Z.1)` … `I(Z.N)` from the first end to
  the second; the branch voltages are `U(LINE1.k)` = V(nodes[0][k−1]) − V(nodes[1][k−1]).
- A `bergeron_line` of N conductors has N modes, those of L·C ([Numerical
  method](numerical-method.md#travelling-wave-lines)), with the checks of three phases:
  every mode needs a travel time of at least `time_step_s` (E230), and the resistance
  matrix must be nearly diagonal in the modes (E231 above 0.1, W231 above 0.01). The
  resistance of an untransposed line with an earth return couples the modes more:
  `openkeito.line_constants` gives `per_km(resistance="modal")` for it
  ([Python](python.md#line-constants)), or use a `pi_line`.
- E126 is a component with both `buses` and `nodes`, with neither, or with ends of
  different lengths or of more than 12 nodes; E232 a matrix that is not N×N, or sequence
  values for N ≠ 3. With three phases written as `buses` the matrices stay 3×3 (E232).
- `examples/ground_wire_line.json` is a line of three phases and an overhead ground wire
  whose matrices come from the arrangement of the conductors (`openkeito.line_constants`).

## Frequency-dependent line

`frequency_dependent_line` (format `"0.15"`) is a line whose series impedance and shunt
admittance per km depend on the frequency (the earth return and the skin effect): it keeps
the travelling waves of a `bergeron_line` and lets every mode be damped and distorted as the
frequency asks. It is written with the ends of a `bergeron_line` (`buses` for three phases,
or `nodes` for 1 to 12 conductors) and the result of a fit, which
`openkeito.line_constants.fit_line` makes from the impedance and admittance per km at many
frequencies ([Python](python.md#frequency-dependent-line)):

```json
{"type": "frequency_dependent_line", "name": "L1",
 "nodes": [["s.a", "s.b", "s.c"], ["r.a", "r.b", "r.c"]],
 "transform": [[...3 x 3...]],
 "modes": [
   {"travel_time_s": 1.69e-4,
    "characteristic_admittance": {"constant_s": 2.9e-3, "poles_per_s": [-12.0, -3.4e3, [-2.0e4, 5.0e3]],
                                  "residues_s_per_s": [-1.0e-4, -0.21, [-3.0, 1.5]]},
    "propagation": {"constant": 0.0, "poles_per_s": [...], "residues_per_s": [...]}},
   ...],
 "fit": {"length_km": 50.0, "frequency_range_hz": [0.1, 1.0e6], "reference_frequency_hz": 1.0e4,
         "characteristic_admittance_error": [...], "propagation_error": [...], "transform_error": 0.048,
         "fundamental_frequency_hz": 50.0, "characteristic_admittance_error_at_fundamental": [...],
         "propagation_error_at_fundamental": [...]}}
```

- `transform` is W, N×N: row k gives the voltage of mode k from those of the conductors
  (v_mode = W v); the currents of the conductors are i = Wᵀ i_mode, as in a
  `bergeron_line`. W is real and the same at every frequency ([J. Marti
  1982](numerical-method.md#frequency-dependent-lines)).
- `modes` has one entry per conductor, in the order of the rows of W: the delay
  `travel_time_s` (τ, at least `time_step_s`, E230), the characteristic admittance
  Yc(s) = `constant_s` + Σ r/(s − p) in S, and the propagation function without its delay,
  P(s) = A(s) e^{sτ} = `constant` + Σ r/(s − p). A pole and its residue are numbers, or
  `[re, im]` for a conjugate pair (written once, with im > 0 for the pole). Every pole is in
  the left half plane (E233).
- `fit` is a record of how the line was fitted. The solver does not use it; it goes to the
  summary (`frequency_dependent_lines`, with the number of poles and the delay of every
  mode), and an error of the fit above 1e-3 (relative for Yc, absolute for A) is W232.
  `fit_line` records the largest errors over the band, at the points of its table and between
  them; in lines fitted with version 0.39 or older they are those at the points only.
- The validation also checks, on a dense grid of frequencies, conditions that every mode of
  a passive line meets (Re Yc > 0 and |A| ≤ 1, W233): they are necessary, not sufficient, for
  the passivity of the two-port (whose admittances are Yc·(1 ∓ A)/(1 ± A)), so a line that
  passes may still not be passive. It checks that the conductance of every mode is above 0
  at every stage coefficient of the run and, with `"switching": "interpolated"`, at 20 values
  per decade between them, where the parts of a split step lie (E233), and, under the
  trapezoidal rule, that no
  pole of Yc is faster than 2/`time_step_s` (W234: such a state would oscillate from step to
  step after a jump; the default 2S-DIRK damps it). A travel time below two time steps is
  W235, as for a `bergeron_line`.
- Columns: those of a `bergeron_line` (`I(L1.0.a)` … or `I(L1.0.1)` …, `U(L1.a)` …).
- The circuit is divided at the line like at a `bergeron_line`; the steady state (phasors,
  frequency scan) is the two-port of the fitted functions.
- Without losses (Yc = 1/Zc, P = 1, no poles) it is a `bergeron_line` without resistance to
  rounding (`crates/openkeito-core/tests/fd_line.rs`).
- **The dc resistance is not the true one (#160).** The fit of `fit_line` holds the band of
  its table (from 0.1 Hz with `fit_frequencies()`), not 0 Hz, so a dc current through the
  line meets a resistance that the fit makes up. The one conductor of
  `python/tests/test_fd_line.py` (50 km, 0.12 Ω/km: 6 Ω), fed with 100 V at one end and
  shorted at the other, from rest (`"initialization": "none"`, 300 s), showed 6.04 Ω after
  1 s, 8.22 Ω after 10 s, 12.07 Ω after 30 s and 12.29 Ω from 100 s on (2.05 times the
  true value); the three phases of that file, one at a time with the others open, 11.6 to
  13.1 Ω after 30 s, and 17.3 to 17.6 Ω with the ground wire as a fourth conductor (true 6 Ω). The error builds
  up over seconds (the rise is around 10 s), so transients above about 0.1 Hz and the
  steady state at 50 Hz do not see it. For dc transmission, or a run in which a dc
  component lasts for seconds, use a [`phase_domain_line`](#phase-domain-line) fitted with
  the point at 0 Hz (`fit_frequencies(dc=True)`,
  [Python](python.md#line-in-the-phase-domain)): the same line gives 6.00 Ω after 300 s
  (5.71 Ω after 30 s, where the leakage of its `leakage_time_constant_s` still shows).
- `examples/frequency_dependent_line.json` puts a steep front on such a line and on the same
  line with its constant parameters at 50 Hz.

## Phase-domain line

`phase_domain_line` (format `"0.18"`) is a line whose parameters depend on the frequency,
written in the quantities of the conductors: no transformation to modes, so it holds a line
whose modes change with the frequency (an untransposed line of two circuits, a line with
ground wires over earth of high resistivity), which a constant transformation of a
`frequency_dependent_line` leaves out. The characteristic admittance is a symmetric N×N matrix
of rational functions, and the propagation function of the current waves is a sum of groups,
each a delay and an N×N matrix of rational functions, all with common poles within a matrix
([Morched, Gustavsen and Tartibi 1999; Gustavsen and Nordstrom
2008](numerical-method.md#phase-domain-lines)). The ends are those of a `bergeron_line`
(`buses` for three phases, or `nodes` for 1 to 12 conductors):

```json
{"type": "phase_domain_line", "name": "L1", "buses": ["b1", "b2"],
 "characteristic_admittance": {"constant_s": [[...3 x 3...]], "poles_per_s": [-12.0, [-2.0e4, 5.0e3]],
                               "residues_s_per_s": [[[...3 x 3 numbers...]], [[...3 x 3 [re, im]...]]]},
 "propagation": [
   {"travel_time_s": 1.69e-4, "poles_per_s": [...], "residues_per_s": [[[...3 x 3...]], ...]},
   {"travel_time_s": 1.71e-4, "constant": [[...3 x 3...]], "poles_per_s": [...], "residues_per_s": [...]}],
 "passivity_correction": {"poles_per_s": [...], "residues_s_per_s": [...]},
 "fit": {"length_km": 50.0, "frequency_range_hz": [0.0, 1.0e6], "propagation_error": 2.1e-4, ...}}
```

- `characteristic_admittance` is Yc(s) = `constant_s` + Σ R/(s − p) in S: `constant_s` N×N
  and symmetric, one symmetric N×N residue matrix per pole. A pole is a number, or `[re, im]`
  for one member of a conjugate pair (im > 0); the entries of its residue matrix are numbers
  for a real pole and `[re, im]` for a pair.
- `propagation` has at least one group: the delay `travel_time_s` (τ_g, at least
  `time_step_s`, E230) and P_g(s) = `constant` (N×N, 0 when omitted) + Σ R/(s − p) with N×N
  residue matrices that need not be symmetric. H(s) = Σ_g P_g(s) e^{−sτ_g} acts on the
  current waves: with the currents into the line, end k whose other end is m receives
  i_k = Yc·v_k + Yp·v_k − Σ_g g_{m,g}(t − τ_g), where f_m = Yc·v_m + (i_m − Yp·v_m) is the
  wave that enters the line at m and g_{m,g} = P_g·f_m (products in s, convolutions in t).
  This is the transpose of the H of the voltage waves.
- `passivity_correction` (optional) is a symmetric shunt admittance Yp(s) at each end,
  written as `characteristic_admittance` (`constant_s` optional): it adds to the conductance
  and the currents of each end and not to the waves, so the delays carry the same Yc as the
  fit. The fitting program sets it so that the two-port of the fitted functions is passive
  ([`openkeito.line_constants.fit_phase_domain_line`](python.md#line-in-the-phase-domain)).
- Every pole is in the left half plane; matrices of the wrong size, not finite, or not
  symmetric where they must be, residues that do not fit their poles and a line without a
  group are E234. So is a conductance Yc(α) + Yp(α) that is not positive definite at a stage
  coefficient α of the run or, with `"switching": "interpolated"`, at 20 values per decade
  between them.
- The validation checks the passivity of the two-port of the fitted functions: the
  Hermitian parts of its two halves, (I + H)⁻¹(I − H)·Yc + Yp (both ends at the same
  voltages) and (I − H)⁻¹(I + H)·Yc + Yp (opposite voltages), must have no eigenvalue below
  −1e-9 times the largest diagonal entry of `constant_s`, at s = 0, at 20 frequencies per
  decade from 1e-2 times the slowest to 1e2 times the fastest pole (and over the band of the
  fit), and at 16 frequencies across each of the first 20 resonances of the longest delay
  (W237, with the least eigenvalue and its frequency). A line that is not passive can grow
  without bound in a run.
- `fit` is a record of how the line was fitted (`fit_phase_domain_line` writes it). The
  solver does not use it; it goes to the summary (`phase_domain_lines`). A recorded error of
  Yc (relative) or of H (absolute), at the points of the table and between them, above 1e-3,
  of the two-port at dc and at the fundamental above 3e-3, a correction above 1e-5 of the norm of `constant_s`, or a departure of the trapped charge above 1e-2 is W236. Under the
  trapezoidal rule a pole of Yc or of the correction faster than 2/`time_step_s` is W238 (its
  state would oscillate from step to step after a jump). A residue of a group above 10 times
  its pole is W239 (groups that cancel each other with large residues magnify the error of
  reading their delays). A travel time below two time steps is W235, as for a
  `bergeron_line`.
- Columns: those of a `bergeron_line` (`I(L1.0.a)` … or `I(L1.0.1)` …, `U(L1.a)` …); the
  currents include the correction.
- The circuit is divided at the line like at a `bergeron_line`; with `"switching":
  "interpolated"` the steps with an action are solved over the whole circuit, as with a
  `frequency_dependent_line` (`solver.switching_by_parts` is false). The steady state
  (phasors, frequency scan) is the two-port of the fitted functions, with the correction.
  The line has no dc model (E184 on the dc part of the steady state).
- Without losses (Yc and every P_g constant: the modes of a `bergeron_line` without
  resistance written as matrices, one group per mode) it is that `bergeron_line` to 2e-14 of
  the largest values; with the modes of a `frequency_dependent_line` written as matrices it
  is that line to 2e-14; two conductors whose propagation function no constant
  transformation makes diagonal follow the frequency-domain solution of the same functions
  with an error of the second order in the step; and a fit of a flat line of three
  conductors, 50 km, follows the exact solution of its line constants (numerical Laplace
  inversion) to an rms of 0.08 % (step 0.2 µs) and 0.70 % (1 µs) of the largest value of
  each column (`crates/openkeito-core/tests/pd_line.rs`).

## Artificial one-step lines

Format version `"0.24"` ([ADR 0010](adr/0010-artificial-one-step-line-for-explicit-decoupling.md)).
A series `inductor` (single-phase) or `coupled_rl` (three-phase `buses` or 1 to 12 conductor
`nodes`) accepts the optional boolean field `"artificial_line": true` (default `false`;
setting it to `false` or omitting it changes nothing and does not require format `"0.24"`).
The solver never inserts artificial lines automatically.

```json
{"type": "inductor", "name": "L_TIE", "nodes": ["n1", "n2"], "inductance_h": 0.015,
 "artificial_line": true}
{"type": "coupled_rl", "name": "TIE_RL", "buses": ["a2", "b2"],
 "impedance": {"type": "sequence", "r1_ohm": 0.3, "l1_h": 0.015, "r0_ohm": 1.2, "l0_h": 0.045},
 "artificial_line": true}
```

- **Approximation.** The branch inductance L is replaced by a travelling-wave line of fixed
  one-step travel time τ = h (`time_step_s`), characteristic impedance Z_c = L / h, and added
  shunt capacitance C = h² / L (roughly C / 2 to ground at each end; in phase coordinates for
  multiphase `coupled_rl`, C_phase = h² L⁻¹). Series resistance R is placed in the Bergeron
  R/4 − R/2 − R/4 form, and multiphase matrices are simultaneously diagonalized by congruence
  so modal resistance coupling is zero for any symmetric L ≻ 0 and R ⪰ 0
  ([numerical-method.md](numerical-method.md#artificial-one-step-lines)).
  The short-circuit impedance relative error is tan(ωh) / (ωh) − 1, which stays at most
  0.53 % (≤ 1 %) for frequencies f ≤ 1 / (50h).
- **Output columns and end-current difference.** The component keeps its original output column
  names (`I(<name>)` and `U(<name>)` for `inductor`; `I(<name>.a)`…`I(<name>.c)` or
  `I(<name>.1)`…`I(<name>.N)` and `U(...)` for `coupled_rl`), so `"artificial_line": true` can
  be toggled without editing `outputs` or control measurements. The reported branch current
  `I(...)` is the current entering the sending end (`nodes[0]` or `buses[0]`); because of the
  added shunt capacitance C = h² / L, the sending- and receiving-end currents differ by the
  shunt charging current, of order O((h² / L) · dv/dt).
- **Partitioning and `auto` merge exemption.** Under `"partitioning": "auto"` (the default) or
  `"every_line"`, parts separated by an explicit `artificial_line` are never merged back
  together regardless of part size (the 48-node merge rule of `"auto"` applies only to physical
  lines). Under `"partitioning": "off"`, or whenever another non-decoupled component connects
  the two ends in parallel, no split takes place and warning W351 is emitted.
- **Switching steps and continuous-switching limitation.** Because τ = h, `solver.switching_by_parts`
  is `false` with `solver.switching_whole_reason` `"a travel time of one step"`. Quiet steps
  still run in parallel across parts (`plain_step`), which accelerates synchronous-machine and
  fault-dominated AC networks. Circuits with continuous switching (PWM converters, diodes,
  thyristors) fall back to whole-circuit serial stepping on every step and should not use
  `artificial_line` ([performance.md](performance.md#artificial-one-step-lines-and-explicit-decoupling)).
- **Corners of source waveforms under the trapezoidal rule.** With `"method": "trapezoidal"` and
  `"switching": "grid"`, a circuit with an artificial line keeps an alternation from step to step
  after a corner of a source (a point of a `table`, a `ramp`): more than 5 % of
  the largest value in 71 of 300 random circuits. W277 can tell of it, but not always. Use
  `"method": "2s-dirk"` (the default), or `"switching": "interpolated"`, with which the steps after
  a corner damp it near the source (208 of 300 circuits got better there and 28 worse)
  ([numerical-method.md](numerical-method.md#the-steps-after-a-corner-of-a-source-waveform)).
- **Restrictions and diagnostics.**
  - **E102**: `"artificial_line": true` in a model with `version` `"0.23"` or older.
  - **E350**: invalid use—a shunt branch (all nodes of one end equal to `"gnd"`), a `coupled_rl`
    with `impedance_changes`, an `inductor` with non-zero `initial_current_a`, a component with
    `"initialization": "zero_state"`, or failure of the modal decomposition (non-finite Z_c or
    indefinite R).
  - **E184**: artificial line on the dc part of `"initialization": "steady_state"`.
  - **W350** (mandatory, in both `validate` and `run`): reports the 1-step delay, added modal
    shunt capacitance C = h² / L (~half per end), branch self-resonance 1 / (2πh), quarter-wave
    resonance 1 / (4h), the ≤ 1 % bound for f ≤ 1 / (50h), the effect of large neighbouring
    inductances on resonance, and the continuous-switching limitation.
  - **W351** (in both `validate` and `run`): `artificial_line` is enabled but does not decouple
    parts (`partitioning` is `"off"` or a parallel non-decoupled path remains).
  - **W230** (shared with `bergeron_line`): a mode of a `coupled_rl` artificial line has
    R_k > Z_{c,k} = L_k / h (time constant L_k / R_k shorter than one step).
- **Summary.** Every artificial line is recorded under `solver.artificial_lines` in
  `summary.json` (key omitted when no component uses `artificial_line`).
- `examples/artificial_line_two_area.json` decouples a two-area 66 kV 50 Hz network with a
  single three-phase `coupled_rl` tie branch.

## Two-level bridge

`two_level_bridge` (format `"0.16"`) is the three-phase bridge of a voltage-source converter
written as one component: in each phase leg a `controlled_switch` with an antiparallel
`diode` from `dc_nodes[0]` to the phase (upper arm) and from the phase to `dc_nodes[1]`
(lower arm). It is a shorthand and nothing more: the solver builds the twelve elements
that a model could write itself, each as the `controlled_switch` or `diode` of the same
name, nodes, gate and resistances, and nothing is approximated.

```json
{"type": "two_level_bridge", "name": "VSC", "bus": "inv", "dc_nodes": ["dcp", "dcn"],
 "gates": ["g_a", "g_b", "g_c"], "dead_time_s": 2e-6}
```

- `bus`: the ac terminal (a bus, or three nodes). `dc_nodes`: [positive, negative].
- `gates`: the gate signals of the upper arms of phases a, b and c; a switch is on while its
  gate is ≥ 0.5. `lower_gates` (optional) gives those of the lower arms; without it the
  lower arms follow the complement of `gates` (on while the gate is < 0.5).
- `dead_time_s` (optional, ≥ 0; 0 or omitted: none): every switch turns on only after its
  gate has been true for that time; it turns off at once.
- `on_resistance_ohm`, `off_resistance_ohm`: of every switch and diode, with the defaults
  and the warning W271 of the `controlled_switch` and the `diode`.
- The elements are `<name>.<device>.<phase>` with the device `upper_switch`, `upper_diode`,
  `lower_switch` or `lower_diode`, built in this order: the upper switches of phases a, b
  and c, the upper diodes, the lower switches, the lower diodes. An upper switch is
  [`dc_nodes[0]`, phase], an upper diode [phase, `dc_nodes[0]`] (anode, cathode), a lower
  switch [phase, `dc_nodes[1]`], a lower diode [`dc_nodes[1]`, phase].
- Columns: `branch_current` and `branch_voltage` of the bridge give the twelve columns
  `I(VSC.upper_switch.a)` … `I(VSC.lower_diode.c)` (and `U(…)`) in that order, each with the
  sign of its element. `events.csv` lists each action by its element (`VSC.upper_switch.a`).
- The gates of the switches come from control blocks that the bridge adds after the blocks
  of the model, named `<name>.<...>` (a block of the model may not take such a name, E290):
  without `lower_gates` the constant `<name>.threshold` (0.5) and the comparators
  `<name>.complement.<phase>` with inputs [`<name>.threshold`, the gate]; with a dead time
  the on-delay [`timer`](#controls)s `<name>.upper_gate.<phase>` (input: the gate) and
  `<name>.lower_gate.<phase>` (input: the lower gate or the complement), the upper ones
  first, with `count_from` `"instant"`. The switches read these, or the gates themselves.
- A model that writes these twelve elements in their order, at the place of the bridge in
  `components`, and these blocks in their order after its own gives the same `result.csv`
  and `events.csv` to the last bit, with `switching` `grid` and `interpolated`, with and
  without a dead time and in a circuit divided at its lines
  (`crates/openkeito-cli/tests/bridge.rs`).
- With `switching` `interpolated` the dead time counts from the instant within the step at
  which the gate changed (the timers count from the instant at which the solver turns the
  other switch of the leg off, or, where nothing switches, from the instant at which the
  gate changed, found by the bisection of the preview that finds the instants of gates):
  the turn-on comes `dead_time_s` after that turn-off, to 1e-12 s in
  `examples/two_level_bridge.json` (2 µs) at steps of 1, 5 and 10 µs
  (`the_dead_time_counts_from_the_instant_of_the_gate` in `bridge.rs`). The fundamental of
  `V(out.a)` over the last period is then 269.0 V, against 276.7 V without a dead time.
  After a pulse of the gate shorter than the dead time (a modulation index near 1, where the
  other switch of the leg never turned on and nothing switches where the pulse ends) a switch
  still turns on `dead_time_s` after its gate rose, to 1e-12 s at 5 and 10 µs
  (`crates/openkeito-cli/tests/instant_timer.rs`, with a gate of the user's own, a chain of
  timers and an off-delay that alone holds a switch). This is exact to the rounding of the
  switching instants within a step: a switching instant of an element — where a gate switches
  one or where the delay runs out and switches one — closer than 1e-6 of a step to a grid
  point or to the instant before it is moved there (the bisected instant that `take_instant`
  takes in where nothing switches ends no part and is not itself rounded), so the dead time
  is `dead_time_s` to within 1e-6 of a step (4 ps at 5 µs where a gate changes within 4 ps of a
  grid point); the 1e-12 s above is what the examples and tests give, not a bound.
  A bridge with a dead time and `interpolated` solves its switching steps over the whole
  circuit, not part by part (`solver.switching_whole_reason` `"a latch"`, see
  [numerical-method.md](numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
  With `grid` both instants lie on grid points, so the dead time is `dead_time_s` rounded up
  to a whole number of steps, ⌈T_d/h⌉·h: always 5 µs in that example with `grid` (a
  fundamental of 253.2 V). A dead time shorter than 10 steps that is not a whole number of
  steps gives W273 with `grid`.
- `topology` draws the bridge as one component with the terminals `dc_nodes[0]`, `bus` and
  `dc_nodes[1]`; its blocks are listed with `owner` the bridge.
- `examples/two_level_bridge.json` is a sine-PWM inverter with an LC filter.

## Breakers

A `switch` is a circuit breaker: it opens at the first current zero after its opening
command (`open_at_current_zero`, default true) and closes at its closing command. From
format `"0.16"` the commands can come from a control signal, and a closing can wait for a
voltage zero:

```json
{"type": "switch", "name": "CB", "nodes": ["n1", "n2"], "initially_closed": true,
 "command": "cb_command", "close_at_voltage_zero": true}
```

- `command`: the name of a control signal; the switch is commanded closed while it is
  ≥ 0.5 and open while it is below. The signal is read like the gate of a
  `controlled_switch`: at every grid point (the value computed there acts over the next
  step), and with `switching` `interpolated` at the instant within a step at which its
  preview crosses 0.5 (a signal that follows a measurement is held over the step, so its
  change acts at the next grid point). `close_time_s` and `open_time_s` cannot be given
  with it (E270). `initially_closed` is the state before the first grid point and in the
  [steady-state initialization](#steady-state-initialization). A signal that falls at a
  grid point opens the switch exactly as `open_time_s` at that time would: the same
  `result.csv` and `events.csv` to the last bit (`crates/openkeito-cli/tests/breaker.rs`).
- The command is a level, not a pulse. While the switch waits for the first current zero
  after an opening command, a command that is back at ≥ 0.5 cancels the opening: the
  switch stays closed and nothing is written to `events.csv`. A trip that is a short pulse
  must therefore be kept (below), or it is lost when it ends before the zero. In
  `breaker.rs` a 2 ms pulse that starts 1 ms after a current zero opens nothing, and the
  same pulse kept by a `flip_flop` opens the switch at the next current zero of the R-L
  circuit, within 1e-9 s with `interpolated` (step 10 µs).
- Protection is made of control blocks: a [`timer`](#controls) for the pickup and the
  delay, a `flip_flop` that keeps the trip, and a timer that resets it to reclose
  (`examples/breaker_reclose.json`). For a breaker that a trip always opens, even when the
  reclosing signal comes at the same instant (trip-free), give the `flip_flop`
  `"dominant": "set"`: with its default `"reset"` a set and a reset at one instant leave it
  reset. The delay of the breaker is a `timer` between the latch and `command`, and a
  protection trip with that delay in one run gives the same `result.csv` and `events.csv`
  to the last bit as the two runs that were needed before (find the time of the trip in
  the first, set `open_time_s` to that time plus the delay in the second), when the delay
  is a whole number of steps, with `grid` and with `interpolated`; for a delay that ends
  within a step the times of the events agree within 1e-12 s and the columns within a
  relative 1e-12 (`breaker.rs`, a 6.6 kV feeder with a fault at the load and steps of
  20 µs).
- Validation looks at the state that `command` can lead to as well as at
  `initially_closed`: the state of the other kind of the switch (taken in each state that
  the switches and faults commanded by times lead to, at t = 0 and after each action), for each phase of a
  `three_phase_switch` and for all three together, is checked for loops of ideal branches
  (W142) and for nodes that nothing holds (W143), as it is for the actions of a switch
  commanded by times. The warning says "if the command of "CB" (switch) opens it" or
  "closes it" (a phase of a three-phase switch: "opens phase a"), because the signal is
  only known in the run, so the state may never occur.
- `close_at_voltage_zero` (default false): after the closing command the switch closes at
  the first zero of the voltage across it, `V(nodes[0]) - V(nodes[1])` (a change of sign
  since the command, or a voltage below 1e-9 of its peak since the switch opened). With
  `interpolated` it closes at the instant of the zero within the step, with `grid` at the
  first grid point after it. A source closed at its zero onto an uncharged capacitor
  through an inductance draws only the natural oscillation of the two on top of the steady
  current: in `breaker.rs` the current agrees with the closed form
  Vm ω C / (1 − ω²LC) · (cos ω(t − t₀) − cos ω₀(t − t₀)) to 2e-3 of its peak at a step
  of 1 µs, and the peak is 4.19 times smaller than when closed near the peak of the voltage.
- `three_phase_switch` (format `"0.16"`) is a switch in each phase between `buses[0]` and
  `buses[1]` (each a bus or three nodes), with the fields of `switch` for all three
  phases. The solver builds the three switches `<name>.a`, `<name>.b` and `<name>.c`: each
  opens at its own current zero and closes at its own voltage zero, and `events.csv` lists
  them by these names. Columns: `I(<name>.a)` … from `buses[0]` to `buses[1]`, and
  `U(<name>.a)` …. A model that writes the three switches by hand gives the same files to
  the last bit, also in a circuit divided at a line on one and two threads (`breaker.rs`).
  `examples/capacitor_bank_sync.json` closes a capacitor bank with and without
  `close_at_voltage_zero`.

## Voltage-dependent load

```json
{"type": "voltage_dependent_load", "name": "LD1", "bus": "b3", "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
 "active_power_mw": "p_set", "reactive_power_mvar": 1.5,
 "voltage_dependence": {"type": "exponential", "active_exponent": 0.0, "reactive_exponent": 0.0},
 "minimum_voltage_pu": 0.7,
 "operating_point": {"active_power_mw": 5.0, "reactive_power_mvar": 1.5}}
```

Format version `"0.17"`. A balanced load in star that takes P = P0·p(u) and Q = Q0·q(u) at the
voltage u, in per unit of `rated_voltage_kv`. P0 (`active_power_mw`, ≥ 0) and Q0
(`reactive_power_mvar`, positive inductive, default 0) are numbers or the names of control
signals in MW and Mvar: a load step or a ramp is written as a signal.

- **Dependence.** `{"type": "exponential"}`: p = u^`active_exponent`, q = u^`reactive_exponent`
  (−2 to 10): 0, the default, is constant power, 1 constant current, 2 constant impedance.
  `{"type": "zip", "active": {"impedance": z, "current": i, "power": p}, "reactive": {…}}`:
  z·u² + i·u + p with shares that add up to 1 (E310); shares may be negative while the active
  power stays ≥ 0 from `minimum_voltage_pu` to 2 per unit (E310).
- **The circuit.** Each phase is a conductance in parallel with an inductance (Q0 > 0) or a
  capacitance (Q0 < 0) from the bus to `neutral`, as in a `three_phase_load`, whose values
  follow u. With the exponents 2 the values are constant and the load is that
  `three_phase_load` (1e-13 of the rated values through a fault, under both methods; 2e-9 for
  the current of the capacitance at t = 0). Without `frequency_dependence` the reactive power
  holds at `rated_frequency_hz` and changes with the frequency as that of an inductance or a
  capacitance.
- **Frequency** (format `"0.19"`). With
  `"frequency_dependence": {"active_per_pu_frequency": Kpf, "reactive_per_pu_frequency": Kqf}`
  the load takes P = P0·p(u)·(1 + Kpf·Δf) and Q = Q0·q(u)·(1 + Kqf·Δf), with Δf = (f − f0)/f0
  in per unit of `rated_frequency_hz` (both default 0). The factor multiplies the whole p(u)
  and q(u), also of a ZIP: the form of IEEE Task Force 1993 (p. 474 and its equation for the
  exponential load, p. 480); the standard model of 1995 (equations (1) to (5)) puts it on its
  exponential terms only. Kpf and Kqf are per unit of power per unit of frequency, as in
  Table I of 1993 (Kpf 0.7 to 5.6, Kqf −2.3 to 4.2): a value in percent per Hz times f0/100
  (3.33 %/Hz is 1.67 at 50 Hz). The inductance or the capacitance of the reactive power
  follows f, so that Q holds at it. f is the frequency of the positive sequence of the
  voltages of the phases against the neutral: the angle of their phasor over the last period
  of f0 (a discrete Fourier transform of one period), less its angle one period before, over
  2π times the period; its deviation is held within ±`maximum_deviation_hz` (default 0.1·f0,
  greater than 0 and below f0) and passes a lag of `time_constant_s` (default 0, none).
  `frequency_signal` names a control signal in Hz (a `pll`, a [`frequency_meter`](#frequency-meter)
  on another bus, the speed of a machine times its frequency) that the load takes in place of
  the one it measures, held and lagged in the same way. The signal `LD1.frequency_hz` is
  f0 + Δf·f0, the value in force: like the other signals of the load it is the one measured at
  the grid point before. |K|·`maximum_deviation_hz`/f0 must be below 1, so that the factors stay
  above 0 (|K| < 10 with the default; E130), as must a time constant below 0 and a largest
  deviation out of its range.
  - The measurement needs a period: from rest the load takes the voltages before t = 0 as those
    of t = 0 (Δf = 0 at the start); from a steady state it takes the past of the solved phasors
    and starts at their frequency (the frequency of the sources, also off f0). The mean over a
    period of f0 removes the negative sequence and the harmonics of whole orders at f0 only: a
    balanced voltage with 5 % of the 5th and 3 % of the 7th harmonic or 30 % of negative sequence
    gives 2.0e-11 Hz at 50 Hz, and at 49.5 Hz 2.0e-4 Hz and 1.5e-3 Hz (a ripple of twice the
    frequency, as Phadke and Thorp 2008 show for the negative sequence). A ramp of the frequency
    is measured one period late (the mean over the period of the angle of the phasor, itself a
    mean over a period: twice half a period), within 8.4e-9 Hz.
  - Faults. A jump of the angle of the positive sequence by α gives a deviation of α/(360°·T0)
    for one period: 30° are 4.17 Hz at 50 Hz, and only a jump above 36° is held at the default
    5 Hz. While the positive sequence is below 5 % of the rated amplitude (a three-phase fault
    to 0 V) its angle advances at the last deviation. In the tests at the bus of the load (100 ms,
    50 Hz) a three-phase fault to 0 V gives no deviation, one to 0.3 pu with −30° 4.17 Hz, one
    line to ground 0.56 Hz and two lines 1.0 and 1.2 Hz (the positive sequence 0.5 and 0.45),
    and the measured frequency returns within 0.01 Hz 0.04 s after the clearing. The count of
    the held grid points is in the summary (`load_frequencies`).
  - The loop through the network. The load changes its power with the frequency it measures,
    and the power moves the angle of its voltage, which is that frequency: behind a reactance X
    from a stiff source a deviation of 1 Hz changes P by Kpf·P0/f0, and this the angle of the
    bus by X/V² times as much (rad, V the rated line-to-line voltage, that of the source).
    Their product
    g = Kpf·P0·X/(f0·V²), with f0 in Hz, is the gain of the loop. Since the frequency is
    measured over a period, the loop is late by about a period, and a large g makes it swing:
    with P0·X/V² = 0.25 and P0 stepped by 2 or 5 %, from the steady state and without the lag,
    g = 0.12 and 0.15 decay, 0.17 keeps its amplitude and from 0.2 on the deviation swings at
    34 Hz until it is held at the largest deviation. The swing does not depend on the time
    step (25, 50 and 100 µs alike; it is no alternation from step to step): it is the delay of
    the window of one period. A lag of 20 ms moves the limit (0.2 decays, from 0.3 on it swings,
    at 24 Hz); with P0·X/V² = 0.1, g = 0.17 decays. With the default largest deviation of
    0.1·f0, |K| < 10 (E130), and P0·X/V² is at most 0.5 (V²/(2X) is the largest power that a
    reactance carries from a source of V to a load of unity power factor), so that
    g ≤ 10 × 0.5/50 = 0.1 at 50 Hz: the loop stays stable (also P0·X/V² =
    0.45 with Kpf 9.9, g = 0.089). It can reach the limit only with a smaller
    `maximum_deviation_hz`, which allows a larger |K| (below 100 for 0.5 Hz). The run is then
    still `completed`: a load whose frequency swings on its limit shows it in
    `limited_points` of `load_frequencies`, which stays 0 where it does not (these numbers
    were measured separately, not by a test of the repository).
  - With Kpf = Kqf = 0 and the frequency f0 the rows are those of the load without the field,
    to the last bit.
- **The measured voltage.** u² is the mean of va² + vb² + vc² (the phases against the neutral)
  over the last period of `rated_frequency_hz`, over the square of the rated line-to-line
  voltage: the root of the mean of the squares of the three rms voltages. Nothing else is
  filtered. For balanced voltages the sum is constant at every instant, so u has no ripple,
  also off the rated frequency. The active power over a period is therefore P(u) also in an
  unbalanced network (the sum of the three phases; each phase takes its share by its own
  voltage). After a step of the voltage u² follows in a straight line over one period, in which
  the load is the impedance it was on its way to the new one: the power first moves with the
  square of the voltage and then returns. A period must hold at least 20 time steps (E130).
- **The signals** act one time step late, along straight lines between grid points, like those
  of a [controlled source](#controlled-sources), and so does u. A step of P0 is a step of the
  conductance: the current of the inductances in front of the load follows with their own time
  constant.
- **Low voltage.** Below `minimum_voltage_pu` (0.7 by default, greater than 0, at most 1) the
  values stay those at that voltage: the load is a constant impedance. The current has no jump
  there. With the voltage moved from 1 to 0.4 per unit and back in 4 s, the amplitude of the
  current of a constant power agrees with S/u above the threshold and S·u/0.7² below it within
  4.9e-5 and changes by at most 3.1e-5 of the rated current in a step of 50 µs.
- **Start.** With `"initialization": "steady_state"` the load takes P(u) and Q(u) of the solved
  voltage: the phasor solution is repeated until they agree. `operating_point` gives P0 and Q0
  for powers that are signals (their values at t = 0); each of its two fields may be left out. A
  power that is a number is that number also here: a different value in `operating_point` is an
  error (E311). A signal without a value there counts as 0 (W312). A voltage of the steady state
  below `minimum_voltage_pu` is W311: also where no higher voltage carries the power (over a
  reactance X at unity power factor, more than E²/(2X)). When the solutions do not settle (500
  of them), the run stops with E207: there is no operating point, or the iteration did not
  reach one that is close to the largest power the network can bring or below
  `minimum_voltage_pu`. Without a steady state, u before t = 0 is taken as that of the first
  solution. A load whose `neutral` is a node joined to gnd by a large resistance can fail to
  settle on an unbalanced bus (E207), depending on the unbalance: at 1 MW and 6.6 kV with a
  resistor of 50 Ω to 5 kΩ from one phase to gnd, a constant power or current with 3 kΩ to 1 MΩ in
  the neutral; with 50 kΩ from that phase, only some neutral resistances in that range. A
  constant impedance settles, and so does the same load on a balanced bus, from 1 Ω to 1 MΩ
  ([numerical-method.md](numerical-method.md#voltage-dependent-loads)).
- **Frequency scan.** In a [frequency scan](#frequency-scan) the load is the impedance of its
  P0 and Q0 at the rated voltage. For a power that is a signal they are those of
  `operating_point`, also without a steady state; a signal without a value there is 0 (W312), so
  that this part of the load is missing in the scanned impedance.
- The currents `I(LD1.a)` etc. flow from the bus into the load. The signals `LD1.voltage_pu`
  (u), `LD1.active_power_mw` and `LD1.reactive_power_mvar` (what it takes at u and, with
  `frequency_dependence`, at f) and with `frequency_dependence` `LD1.frequency_hz` are read by a
  `measurement` of a `component_signal`. The load delivers no active power: where the signal of
  P0 is below 0 it takes none (W310).
- A change of P0 or Q0 by a signal is not a switching action. A run that starts in the steady
  state is compared with it to the end, and a load step gives W220, as a step of any other
  control signal does.

Behind a strong source at 0.9, 1 and 1.1 per unit, a load of constant power whose signal steps
from 5 to 8 MW takes P0 within 3.2e-4 at every instant from 1 ms after the step on (5.4e-9 over
the last period; Q0 within 2.1e-5), under both methods. The steady-state voltage of a constant
power behind an impedance agrees with the closed form within 1e-10. A machine alone on 300 MW
behind 0.2 per unit falls by 0.464 Hz after +55.5 MW and +40 Mvar of constant power and by
0.337 Hz with a constant impedance, which takes 327 MW in place of 355.5 MW
(`crates/openkeito-core/tests/voltage_dependent_load.rs`).

With Kpf 2.0 and Kqf −1.0 behind sources whose frequency moves from 50 to 50.5 Hz, the load
takes P0·1.02 and Q0·0.99 within 2.4e-7 and 2.1e-5 (inductive), and behind a source of
50.5 Hz from the steady state on within 1.4e-5 and 2.1e-5 (inductive and capacitive), under
both methods. The same machine as above without losses, with a governor of 5 % droop and a
lag of 0.5 s, after +55.5 MW of constant power settles at the deviation of the closed form
−20x² + (T0 − 20 − a·Kpf)x + T0 − a = 0, that is (T0 − 20x)(1 + x) = a·(1 + Kpf·x), with
a = P1/S the whole load after the step over the rating of the machine (P1 = 300 + 55.5 MW,
S = 555 MVA; T0 = 300/555), within 4.7e-4, 0.310 Hz below 60 with
Kpf = 0 and 0.291 Hz with Kpf = 2.0, whose lowest frequency is 0.426 Hz below 60 in place of
0.461 Hz. A [`frequency_meter`](#frequency-meter) on the bus gives what the load measures and a
second load that takes it as its `frequency_signal` the same currents, within 1.4e-14 Hz and
4.5e-16 of the current, through a fault of two lines (from rest at once; from a steady state
after two periods, before which they differ by 2.5e-7 Hz)
(`crates/openkeito-core/tests/load_frequency.rs`).

Examples: `examples/load_step.json` (two islands, constant power and constant impedance),
`examples/load_frequency.json` (the same islands, both of constant power, one with Kpf 2.0),
`examples/data_center.json` (a pulsed power that leaves the grid at a voltage dip).

IEEE Task Force on Load Representation for Dynamic Performance, "Load representation for
dynamic performance analysis," *IEEE Trans. Power Systems* 8(2), 472–482, 1993,
doi:10.1109/59.260837, and "Standard load models for power flow and dynamic performance
simulation," 10(3), 1302–1313, 1995, doi:10.1109/59.466523 (the exponential and the polynomial
model; the frequency dependence: 1993, p. 474, p. 480 and Table I; 1995, equations (1) to (5)).
A. G. Phadke and J. S. Thorp, *Synchronized Phasor Measurements and Their Applications*,
Springer, 2008, section 4.2 (the frequency from the angle of the phasor of one period). The
definition of the frequency of IEEE Std C37.118.1-2011 and section 7.2 of P. Kundur, *Power
System Stability and Control*, McGraw-Hill, 1994, are cited by these; their text is not
checked here. How the values follow the voltage and the frequency is described in
[numerical-method.md](numerical-method.md#voltage-dependent-loads).

## Steady-state initialization

`"simulation": {..., "initialization": "steady_state"}` starts the run from the
sinusoidal steady state instead of from rest. The circuit is solved once with phasors at the
frequency of the sources (every sine source must be of that frequency without offset), with
switches in their initial state and faults not started; inductor currents and capacitor
voltages at t = 0 are taken from it. Diodes and controlled switches are not allowed (their
steady state is not a sine), except diodes on the dc part below.

**Dc part (format `"0.16"` on).** In a model of version `"0.16"` or later the steady state is the
phasor solution plus a dc solution: the solution at zero frequency of the sources that
have a constant value at t = 0 (a `dc` waveform, the value `before` of a `step`, the value at
t = 0 of the other [waveforms](#source-waveforms) but a sine), of the dc
sides of the converters (`dc_nodes`) and of the [electrolyzer stacks](#electrolyzer-stack).
On a linear network the sum is exact. The dc solution covers the dc part: the sets of
nodes that the conducting paths of the included components join (gnd does not join them)
and that hold such a source and a component besides the dc sides of converters. A dependent
source passes the dc value of the nodes that control it on to its output, so the set of its
output is solved with theirs. Nothing passes the other way: where no dc source reaches what it
reads (the measured current of an ac circuit), that is at 0 V and 0 A dc, and the components
there need no dc model. In the dc solution a
capacitor is open, an inductor an exact short circuit (0 V, with its current as an unknown), a
`nonlinear_resistor` takes the segment of its dc voltage, a `diode` the state of its dc
voltage and current, and the dc side of a converter draws the power that the sources of the
converter deliver in the phasor solution (the power of its operating point plus R·|i|² of
its reactor; the value of `<name>.p_dc` at t = 0) as a constant power, solved by Newton's
method from the rated dc voltage, and none at or below a tenth of the rated dc voltage. Several
voltages can give that power (a source behind a resistance gives it at two). The run starts from the
solution that this iteration finds, mostly the higher one, and warns where it does not last (W299) or is
far too high (W298). Only where it finds none, a second search raises the powers from 0, and W228 says that the
start is from there: one that lasts if the inductances of the dc side are left out ([ADR 0045](adr/0045-search-again-for-a-dc-start-only-where-there-was-none.md)). These
operating points are iterated until they agree with the solution (at most 50 solutions, with
diodes 50 more that start from conducting diodes, and where that does not settle a last search with
refined solutions, [numerical-method.md](numerical-method.md#the-dc-part);
E206 otherwise, also for a direct current into a node of the dc part that only capacitors
reach, which has no steady state). After the dc solution, the dc side of a converter whose
solved voltage limits its source below the voltage its operating point needs
(`modulation_limit`·V_dc/2) gives W293, as the rated dc voltage does in validation. A component on
the dc part must have a dc model: resistors, inductors, capacitors, sources, switches,
diodes, nonlinear resistors, dependent sources, electrolyzer stacks and the dc sides of
converters (E184 otherwise). A sine source on the same set of nodes, or one that acts on it
through a dependent source, adds its phasor solution there; a nonlinear resistor there is W186
(the phasor solution takes the segment through the origin). A diode on the same set as a sine
source is E182. A diode that a sine reaches only through a dependent source must block through
the whole period, under the dc voltage and the sine together; otherwise the run stops with E206,
also where the diode conducts through the whole period and a small sine does not switch it. The
message says which of the two it is: a diode that conducts, which the phasor solution (with the
diode blocking) cannot carry, or a blocking diode that the sine turns on (#150).
Controlled sources are not on the dc part: their value at t = 0 comes from the controls, after
the steady state. Before `"0.16"` a dc source is E180 and dc components on the dc nodes of a
converter are W294, as before.

**Initial values are not used.** The currents of the inductors and the voltages of the capacitors
come from the steady state alone. An `initial_voltage_v`, `initial_current_a` or
`initial_flux_linkage_wb` that is not 0 in an included component is left out, and W242 names the
component (from format `"0.16"` on). Up to v0.39.2 a circuit without a sine source added it to the
dc solution: a capacitor that charges to 10 V started at 20 V where 10 V was written. The value is used in a component
of `"initialization": "exclude"` (below), with `"initialization": "none"` in `simulation`, and, in a run without a
sine source, in a component that is not on the dc part (a charged capacitor across a resistor, joined to no source).
A capacitor that alone holds a node, such as a charged one behind an open switch, cannot be excluded (E183): use `"none"` there. This holds
also where the dc solution leaves a value open: the current that circulates in inductors in
parallel, and the charge of a node that only capacitors touch, are those of the next points.

Inductors on the dc part:

- A loop of inductors and voltage sources whose dc voltages do not cancel has no steady state:
  its current grows without end. An inductor across a dc source, alone or in series with
  others, between two sources of different voltages or behind an ideal closed switch is E206,
  which names the loop. A resistance in the loop (that of the winding, the on-state resistance
  of a switch or diode) gives it a steady state. Voltages that differ by the rounding of their
  values cancel.
- A loop of inductors alone (two in parallel, a triangle), or with voltage sources that cancel,
  carries any current in the steady state. The run takes the one without flux linkage round the
  loop, Σ ±L·i = 0: the currents of inductors in parallel are in inverse proportion to their
  inductances, L₁i₁ = L₂i₂. The circuit arrives there from rest when its sources rise together,
  and the order and the directions of the components do not matter. Give the inductors their
  winding resistances where those decide the shares.
- A part of the circuit that only inductors join to the rest starts with the voltages of the dc
  solution, also with a large capacitor in it (a dc link between reactors in both poles); up to
  v0.24.0 the row of t = 0 was wrong there. What is left is the rounding of the numbers
  ([numerical-method.md](numerical-method.md#start-of-the-run)):
  some mV at t = 0 on a node whose only way to gnd is an inductor, beside a loop of 17 kA; and in
  the later rows 4e-6 of the largest voltage of the circuit for LC/h² of 1e9, and some µA in the
  current of a light load beside 1 F at steps of 1 µs.
- A part that only capacitors and open switches join to the rest of the circuit has no dc voltage
  of its own. It starts where the charge of the capacitors that join it to the rest is 0, Σ C·(v −
  v_other) = 0 (at 0 V where no capacitor joins it): where it arrives from rest when the sources
  rise, the dual of the loops of inductors above. A filter behind an open breaker starts at 0 V,
  a part that one capacitor hangs from a bus at the voltage of the bus (the capacitor without
  charge), and one with an inductor or a resistor between a capacitor to the bus and one to gnd
  at their divider: in the test 250 V with 1e-4 F to a bus of 1000 V and 3e-4 F to gnd, in every
  order of the components, with both methods and both solvers. Up to v0.27.0 these were E206
  (#145). A node that only capacitors touch, with no other component at it (the node between two
  capacitors in series), is not such a part: it starts at 0 V, as up to v0.27.0, also between a
  capacitor to the bus and one to gnd. That is a steady state too and gives no warning, but not
  the one the circuit arrives at from rest (250 V in that divider). A direct current into such
  a part (a current source) has no steady state and is E206, unless a `nonlinear_resistor` there
  carries it. One with a segment of constant current (a limiter, a dead band) starts at a voltage
  at which its characteristic takes the current; where it takes less at every voltage, the run
  stops with E206, which names it: give the last segment of its table a slope, put a resistor in
  parallel, or set `"initialization": "none"`. Where a range of voltages is steady (within a dead
  band), the run starts from one of them, not always the one that it would arrive at from rest. It
  can be another one than up to v0.39.2, and another one when the components are written in another
  order or the other way round. To choose it, let the circuit decide: resistances to gnd (the
  insulation of the two poles of an ungrounded dc system) that leave one voltage. Or set
  `"initialization": "none"` in `simulation` and give every capacitor its `initial_voltage_v` and
  every inductor its `initial_current_a`. Up to v0.39.2 an element
  with such a segment was left out of the dc part, and the run could start far from the steady state.
  Now that it is on it, so are the components behind it: one without a dc model there is E184
  (`"initialization": "exclude"` on the nonlinear resistor leaves both out, as before). The
  operating points can fail to settle, or their equations be singular (E206), although there is a
  steady state. With dependent sources that is more frequent, also in a circuit that started before.
  Without them it happens beside a converter: often where one
  diode feeds its dc node and another leads from there to a source of a higher voltage, also without a
  nonlinear resistor, and seldom otherwise. An ungrounded dc system starts at the potential to gnd that
  its insulation gives, also beside cables of mΩ. There are two exceptions. With an arrester that has a dead band
  (a segment of 0 A) from a pole to gnd, a very large insulation can seldom give a wrong start, with
  the arrester at the end of its dead band: where rounding hides that one is at its breakpoint, without a warning; beside a dependent source, or where a few of them hold each other there, mostly with W229; and
  after 50 tries, with W227 ([ADR 0050](adr/0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md), [ADR 0061](adr/0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md)). And a
  dependent source that acts as a negative conductance and nearly cancels the insulation can stop the run with E206
  ([numerical-method.md](numerical-method.md#the-dc-part)). Otherwise `"initialization": "none"`
  runs it from its initial values. Only capacitors and controlled
  capacitors count in the sum; a part that other capacitances (lines, loads, converters) hold is
  taken as if those were open.
- A start can be a steady state that the least disturbance leaves while the powers of the converters are constant.
  Then W299 gives the time in which a disturbance grows by a factor of e, where that is shorter than the run. The start
  itself is not changed:
  - Where a control holds the dc voltage through the power of a converter, the start can last all the same,
    as in a dc link of two converters. Look at the dc voltage in the run.
  - Without such a control, lower the powers or the resistances to the sources. A photovoltaic array written as a
    nonlinear resistor and a current source can start on the wrong side of its largest power, also when
    `dc_voltage_kv` is the voltage of the right side.
  - All this is judged with the inductors as short circuits. With the inductance L of its cable a dc side can also
    oscillate and leave the start, and neither W299 nor W228 says so. With one converter
    of power P at the voltage V and its capacitor C, behind a cable of resistance R, that is where R/L < P/(C·V²).
    So a start with W228 can leave too: 16 of the 2,945 in an independent check with random circuits. Look whether the dc voltage stays.
  - With inductances the time in W299 can be too long (up to 2.65 times in the same check), and W299 can be missing.
  - W299 is not given in two cases, although the start does not last: in a run shorter than that time, and in any circuit with a dependent source
    on the dc part, where there is no second search either. This is a limit decided in
    [ADR 0045](adr/0045-search-again-for-a-dc-start-only-where-there-was-none.md). Run longer than the slowest change you
    expect on the dc side, and look whether the dc voltage stays.
- W298 is a start above 2 times the rated dc voltage of a converter and above 2 times what the voltage
  sources alone give it: mostly power that is fed in and that only leakage takes.
- The dc side of a converter needs a capacitor when an inductor is at its dc node: the
  converter is there a current source one time step behind its power, and the run leaves the
  dc solution, which it starts from, at once (W220).

Dependent sources on the dc part:

- What the output drives is on the dc part as soon as a dc source reaches the set of the nodes
  that control it, also where the value read is 0 V dc because a capacitor blocks the direct
  current. A component without a dc model there, such as a transformer, is E184.
- An inductor between the output of a `vcvs` or `ccvs` and nodes of a given voltage is a loop
  without resistance whose voltage the gain decides. Where the solution puts the output at 0 V
  dc, the loop has a steady state and takes the one without flux linkage, as a loop of inductors
  does: in the circuit of issue #144 (an inductor across the output of a `vcvs` and the sense port
  of a `cccs`, a current source across it) its current is 0 in 40 orders of the components with
  both solvers; up to v0.27.0 the matrix was singular there (E206), and the rounding hid it in 21
  of the 40 orders with the dense solver, which started at −10 A without a warning. Where the
  flux linkage 0 leaves the output at a dc voltage, the current of the loop is not free: the sense
  port of a dependent source decides it (the circuit of #144 with a `ccvs` that reads the current
  of the other inductor in place of the `vcvs`: −10 A). The loop is then solved as up to v0.27.0,
  with the output left out of the loops: in the test, that circuit in every order and 53 random
  circuits that v0.27.0 solved (the same values in every order with both solvers) start where
  v0.27.0 did. Where that fails too, the output holds the loop at a dc voltage, the current grows
  without end, and the run stops with E206, which names the inductors and the source. Give the
  inductors their winding resistances where those decide the shares.
- An inductor from the input to the output of a follower (a `vcvs` of gain 1 that reads the node
  the inductor starts from, which no voltage source holds) is E206, also where the circuit has a
  steady state: the control of the `vcvs` is no branch of the loop, so the loop is not found and
  its current is not determined (`its equations are singular`). Give the inductor its winding
  resistance.
- The output of a `vccs` or `cccs` into nodes that only capacitors hold (an integrator) is E206
  where the source drives a direct current into them (a gain that reads a voltage or a current
  that is not 0 dc), and starts at 0 V where it does not. The circuit of the output of a `vcvs` or
  `ccvs` that only capacitors join to the rest (an isolated output with a Y capacitor to gnd)
  starts where the charge of those capacitors is 0, as above.
- A capacitor in parallel with the output of a `vcvs`, where only inductors join it to gnd, needs
  a widened interval at t = 0+ (W222). Up to v0.27.0 the row of t = 0 could keep a large current
  there: 1334 A in place of 0 A in one random circuit, in 10 of 24 orders of its components with the
  dense solver. The interval is now widened until the solution without the rounding of the
  capacitances can be found, and all 24 orders have 0 A with both solvers. A circuit with a `ccvs`
  and 4.4 mF that had 7.1e6 A up to v0.24.0 has 0 A in all 24 orders. Under the trapezoidal rule,
  with a sine in such a circuit, the current of that capacitor stayed wrong by orders of magnitude
  over the whole run up to v0.28.0. It was 1 to 7e5 times the largest current of the circuit, also
  with a step 50 times shorter, since the rule does not damp what the widened interval leaves.
  The step after t = 0 now takes two half steps of backward Euler
  ([numerical-method.md](numerical-method.md#the-step-after-an-action)), which removes that error
  of the start: in one circuit it fell from 1.9e6 A to 2.8 A over 100 steps of 10 µs, against at
  most 10.6 A of 2S-DIRK. The row of t = 0 itself is the solution of the one stage of 2S-DIRK
  (−3e-6 A in that circuit, where the second stage of the widened t = 0+ had left 1.9e6 A in it).
  The controls of t = 0 and the check of the steady state (the values of W220) read this row too.
  Where the voltage that the `vcvs` copies onto the capacitor itself contains an algebraic
  derivative (a circuit of index 3: the voltage of an inductor in a cutset of current sources,
  for example), the error of the trapezoidal rule can still grow from step to step afterwards.
  In one circuit, run at 1 µs, the alternation reaches 390 A after 5 ms, where 2S-DIRK carries
  at most 0.44 A; the run then ends with W225 (below). Where the start nearly fitted, the half
  steps can instead seed such a growing alternation (11 of 132 random circuits, 1 to 143 times
  the largest value of the column after 0.1 s). With the interval widened further, W220 no
  longer comes in 46 of 232 such random circuits, so that only W222 tells of it. With the half steps, W220 comes in 18 more of
  596 random circuits of this kind, all with an error above 0.01. Use `"2s-dirk"` in such
  circuits.
- A diode that conducts is E206 as soon as a sine reaches it through a dependent source, also
  with a sine of 1 mV. The rounding of the current in the neutral of a balanced three-phase circuit
  can count as such a sine: 10 of 600 circuits with currents of the size of a fault, read by a `ccvs`
  of 100 Ω, stopped for this reason, and none of 720 with ordinary loads.

**W220 on the dc part.** The departure of each connected set is compared with its own largest
voltage, but with at least 1e-2 of the largest voltage of the sets that capacitors join to it (the
exact rule is in [numerical-method.md](numerical-method.md#the-dc-part)). Two limits remain:

- A low-voltage circuit that a capacitor joins to a high voltage can leave its steady state by up to
  1e-5 of the high voltage without W220: 0.3 % of 5 V beside 1500 V, 10 % of 48 V beside 500 kV. With
  4 nF between 500 kV and 48 V, a load of 1 A left out of the steady state took the low side from 47.1
  to 45.1 V (4.2 %) without the warning. The rounding can do the same: in 3 of 4000 random pairs of
  circuits (1.5 to 500 kV and 5 to 400 V) the low side was wrong by more than 1e-3 without W220, all
  three with 5 V beside 500 kV, by up to 1.0 % at t = 0 and by up to 0.12 % for the rest of the run.
  Check the voltages of the low side against a calculation by hand.
- A circuit whose voltage is below 1e-9 of the voltage that its largest inductor current gives
  across its smallest resistance counts as one without a voltage of its own, and its departure is
  compared with 1e-3 of that voltage. At 400 V, with two reactors of 0.1 mH, 0.1 mF and a load of
  2 kA as a current source, a further load of 100 A left out of the steady state takes the link from
  400 to 329 V: with a bleeder of 100 MΩ or less, or none, W220 comes (0.18 of the 400 V), with one
  of 200 MΩ or more it does not. Look at `max_dc_voltage_deviation_v` there.
- The output of a dependent source is compared with at least 1e-5 of its gain times the largest
  voltage on the side it reads (for a current, the largest inductor current there). A source that
  reads a small value beside a large one can leave its steady state by up to 1e-8 of the gain times
  that value without W220: a `ccvs` of 1 kΩ that reads 10 mA beside 2 kA gives 10 V and can be off
  by up to 0.02 V (0.2 %).
- A source that reads a current behind another source (a `ccvs` or `cccs` whose sense port is
  joined by resistors to the output of a `vcvs`, `vccs`, `ccvs` or `cccs`) is also compared
  with at least 1e-5 of its gain times what the source before drives through the conductances at
  the nodes of its sense port (the smaller of its two nodes; the matrix diagonal, so a switch or a
  diode at the node counts too), so a chain of two or three sources of the four kinds gives no
  W220 for its rounding. A link of capacitors or inductors only between the stages is not
  followed, and a small resistance from a node of the sense port to gnd, which carries no
  current there, still counts as a large conductance and can hide a departure. Where sources
  feed back into a loop (a voltage loop too, as before), the scale can grow with each pass of
  the loop and hide a departure.

Without the steady state (`"initialization": "none"`) the row of t = 0 is solved in the same way.

**The start under the trapezoidal rule.** It takes the derivatives of the run from t = 0+, and two
cases gave wrong waveforms without a warning up to v0.27.0; 2S-DIRK, the default, had neither.

- A small capacitor from a pole of a large dc link to gnd (1 to 100 nF: a Y capacitor, the
  capacitance of a cable), where a large resistance or inductance earths the circuit, started from
  the steady state: at 400 V, with two reactors of 0.1 mH, 10 mF, 5 kA, 1 nF at each pole, 1 MΩ and
  steps of 50 µs, the pole at 0 V went to −2.7 V in the first step (#157). It now stays within 1.2e-5 V;
  of 2160 such links (1 mF to 10 F) none is off by more than 1e-3 of the source voltage.
- Initial values that the sources contradict, with `"initialization": "none"` (a capacitor at 0 V
  across a source of 1 kV, an inductor at 0 A in series with a current source). The jump at t = 0
  became the state with the rounding of its large numbers, and the error alternated in sign to the
  end of the run: −40 kA and +41 kA in place of 420 A through 1.7 mF between a dc source and a sine
  source at steps of 1 µs (#156). Where the first stage at t = 0+ takes up a jump, it is now solved
  without that rounding ([numerical-method.md](numerical-method.md#start-of-the-run)); a start that
  fits the sources is solved as before.
- A component of zero state beside a mode far faster than the step (#195, up to v0.28.0): the
  current of the load swung from row to row, for example 8132, 259, 7656 and 168 A for 4217,
  4076 and 3935 A. See [Partial initialization](#partial-initialization).

Control blocks are not part of
the phasor solution: they start from their own initial values on the circuit's steady state
(warning W183; see [Controls](#controls) for how to make them start in theirs). Actions at
t = 0 take effect after the row at t = 0 as usual.

Each circuit component also accepts `"initialization"` (`"include"`, default, or
`"exclude"`, format version `"0.7"`). When `simulation.initialization` is
`"steady_state"`, a component with `"initialization": "exclude"` is omitted from the
phasor solution (open-circuited in the nodal phasor equations), does not require a
sinusoidal waveform or linear steady state (E180, E181, E182 and W240 do not apply to it),
starts at t = 0 with zero state or its own initial fields, and enters the time-domain
circuit from the first time step (t = 0+). This is useful, for example, for energizing shunt
magnetizing branches or starting nonlinear or switching branches from rest. Excluding
components must not exclude all components, disconnect any remaining (included)
component's nodes from `gnd`, or leave any included node without a voltage-holding path in
the phasor solution (E183). Excluding a series component (such as a transformer, line, or a
branch with neither terminal at `gnd`) omits the entire element from the phasor solution and
gives warning W185: keep series transformers and lines included, and exclude only shunt
branches connected to `gnd` (for example, a separate magnetizing branch to `gnd`).

`summary.json` then has an `initialization` block: the frequency, the time up to which the
waveforms were compared with the steady state (the first switching action or the end), and
the largest departure of the node voltages and the recorded currents from it, absolute and
relative to the largest amplitude. Only what the phasor solution determines is compared: a
node that no included component holds (one that only excluded components, or the dc side of
a converter, are at) and the current of an excluded component start from their own initial
values and are left out. It is of the size of the integration error,
(2πf·time_step_s)² or less; above 1e-3 a warning W220 is given. A smaller step does not help where the
row of t = 0 itself departs: a resistance of some µΩ (a bus, a contact) with a reactor on one side and
only a leakage on the other leaves the rounding of its current in the reactor, up to some percent of
the voltage in that row. A run whose first row departs by more than 1e-5 starts again with refined phasors, which removes
it ([ADR 0068](adr/0068-start-again-with-refined-phasors-where-the-first-row-departs.md)). It cannot with an external
controller, a control DLL or a component of `"zero_state"` or `"operating_point"`, nor where a switch, a gate or another action
falls on t = 0, anywhere in the circuit: the comparison with the steady state ends there, and W220 does not name the departure either. There, and beside W222, give the node its
stray capacitance (some pF) or the bus a resistance of 1 mΩ or more. `phasors.csv` lists the
phasors (rms, angle with cosine reference, real and imaginary parts) of every node voltage
and every recorded quantity. With a dc part, the node voltages there are compared with
their dc value plus the sine (`max_dc_voltage_deviation_v` and
`relative_dc_voltage_deviation`, relative to the largest dc value or amplitude of the sine of a
node of the same connected set, the largest ratio of all sets; written only for a model with a
dc part; at least relative to 1e-2 of the largest one of the sets that capacitors join to it, as
the node between the capacitor and the resistor of a snubber has no voltage of its own; where
inductors hold a whole set at 0 V dc without a sine, relative to 1e-3 of the voltage that the
largest current of an inductor gives across the smallest resistance of a node; where a dependent
source drives the set, relative to at least 1e-3 of what its gain gives from what it reads), and
the currents of its components are left out of the comparison of the currents; W220 looks at both.

### Partial initialization

Format `"0.19"` adds two values of the `initialization` of a component, for a run that is to
start from the power flow of a network without starting every part of it in its steady state:

- `"zero_state"` (`inductor`, `capacitor`, `controlled_inductor`, `controlled_capacitor`,
  `coupled_rl`, `three_phase_load` and `voltage_dependent_load`): the component is in the phasor solution (and the dc part) as with
  `"include"`, so the rest of the network starts on the steady state with it. Then its own
  states are set to 0 at t = 0: the currents of its inductances, the voltages of its
  capacitances and their derivatives. A `voltage_dependent_load` keeps the voltage it has
  measured over the last period, and so the admittance of its operating point. At t = 0 the
  currents of all other inductances, and so the stator currents of the machines, are those of
  the steady state; the current that the component no longer takes flows into the
  capacitances, resistances and sources around it, and the voltages there jump, as when the
  load is switched on at t = 0. Unlike `"exclude"`, the network does not start from a steady
  state without the component. A load whose inductance is in parallel with its resistance
  (`three_phase_load`, `voltage_dependent_load`) takes its inductive current from 0 with a dc
  component that only the L/R of the network damps: it can last seconds (a time constant of
  0.66 s in a network of several machines), while a load with its resistance in series loses
  it within milliseconds.
- `"operating_point"` (`synchronous_machine`): the machine is in the phasor solution as with
  `"include"`, but its rotor (fluxes and angle, at rated speed), its field voltage and its
  mechanical torque start from `operating_point`, as with `"initialization": "none"`; only its
  stator currents start on the phasor solution. `initial_field_voltage_pu` and
  `initial_mechanical_torque_pu` are then those of the operating point
  (`openkeito.transition.machine_inputs`), also where the network differs from that of the
  power flow (nominal pi lines in place of exact ones, rounded values). The stator currents are
  states, and the first row is solved over a negligible interval, so the terminal voltage at
  t = 0 is that of the phasor solution, as with `"include"`, whatever x″d and x″q (in the test
  0 apart from `"include"`, with x″d = x″q and with x″d 0.23, x″q 0.25). The subtransient
  internal voltage E″ of the rotor fluxes is that of `operating_point`: where the stator
  currents of the phasor solution differ from those of the operating point, it differs from
  the E″ of `"include"` (by (x″d − x″q)/2 times that difference of the currents), and the
  waveforms of the two starts part from the first step on.

Other components with these values are E185. Without `"initialization": "steady_state"` in
`simulation` they change nothing (everything starts from rest, and a machine from its operating
point anyway), and a model without them runs as before.

The current that a component of zero state no longer takes must find a path at t = 0: through
resistances, capacitances, voltage sources and the ends of lines (the shunt capacitances of a
`pi_line`, the characteristic impedance of a travelling-wave line). Where it finds only
inductances (a load at the end of a `coupled_rl` line, or a resistor in series with an inductor
of zero state behind such a line), the voltage at t = 0+ grows as 1/time_step_s: W187 names the
nodes. Behind a `coupled_rl` line in place of a pi line (the test below) the bus reached 1.1e7
times its amplitude at 50 µs and 5.7e7 times at 10 µs, and as much with a capacitor behind a
`three_phase_switch` that is open at t = 0 (closed, 8.50 and 8.59 times). Give the bus a
capacitance to gnd (the shunt capacitances of a `pi_line`, a `capacitor`) or a resistance, or
use `"exclude"`. The check takes a `switch` or `three_phase_switch` as a path only when it is
closed at t = 0+ (its off resistance is no path), diodes, controlled switches and thyristors as
open, converters as paths and faults as open, so it does not see a missing path through a
converter. A switch is closed at t = 0+ in the state that its actions at t = 0 give it: an
opening or a closing at `open_time_s` or `close_time_s` 0, or a `command` that a `constant`
block gives (closed from 0.5). A closing that waits for a voltage zero is taken as not yet done,
and an opening that waits for a current zero as done: the step of a current of zero state can
turn the current through the switch at t = 0. In the test below, a breaker closed before t = 0
and opened at t = 0 without waiting for a current zero gave 1.1e7 and 5.7e7 times, and one open
before t = 0 and closed at t = 0 gave 8.28 and 8.58 times; waiting for a current zero, the bus
reached 8.50 and 8.53 times there, and 43 and 217 times in the circuit of issue #179, in which
one phase, whose current was near its zero, opened at t = 0. A `command` that another block
gives is known only in the run, and the switch is then taken in `initially_closed`.

The dual: the voltage of a capacitance of zero state (a `capacitor`, a `controlled_capacitor`,
a `three_phase_load` or a `voltage_dependent_load` with a negative reactive power) steps from
its steady value to 0 at t = 0. Where the capacitance lies on a closed path of ideal branches
(capacitances, ideal voltage sources, closed switches without a resistance) together with a
branch that holds a voltage that is not 0 (a capacitor of another component, the shunt
capacitances of a `pi_line`, a source without impedance, the output of a `vcvs` or a `ccvs`),
the sum of the voltages round the path no longer holds after the step: the charge moves at
once, an impulse of current. The path may run through several capacitances of zero state (two
in series, a star whose point is grounded by a resistance, a delta) and through the
capacitances of several components. Under 2S-DIRK the row at t = 0, solved over
1e-6 time_step_s, shows it as a current that grows as 1/time_step_s, and W188 names the nodes:
a load of −30 Mvar of zero state beside 0.1 µF at a 20 kV bus took 3.9e7 A at 50 µs and 1.9e8 A
at 10 µs in that row (7.8e2 A without the 0.1 µF), and at most 5.4e3 A in the rows after it
(5.6e3 A without the 0.1 µF). Under the trapezoidal rule the first of the two negligible steps at t = 0+
takes up the step and the row at t = 0 is the solution after it (7.8e2 A), so W188 is not
given. A path of capacitances of zero state alone is not a warning: all of them are at 0 V
after the step. A component of `exclude` starts from 0 V, so its capacitor from
`initial_voltage_v` 0, `controlled_capacitor`, capacitive load and `pi_line` shunt capacitances are branches at 0 V that
hold nothing (a capacitor from another voltage and a source of `exclude` do hold). A closed
switch without a resistance and the sense port of a `ccvs` or a `cccs` are short circuits: a
capacitance across them has no voltage to step, and one in series with them is on the path.
What stays outside: a source of `exclude` whose waveform is 0 at t = 0 (a sine of phase 0) is
taken to hold a voltage, and ideal transformers, converters and machines are not taken to
hold one.

Under the trapezoidal rule, the step after t = 0 of a run with a component of zero state is
taken as two half steps of backward Euler
([numerical-method.md](numerical-method.md#the-step-after-an-action)). Otherwise a mode
faster than the step, which the jump sets off, swings from row to row to the end of the run
(#195). For the −30 Mvar load of zero state at a 20 kV bus with a shunt R-L of 3e-7 s at
50 µs, the current was off by up to 3812 A of 4649 A; it is now off by 1 A.

The `initialization` block of `summary.json` lists the components of zero state
(`zero_state_components`), the machines that start from their operating point
(`operating_point_machines`) and the largest difference of a stator current of the phasor
solution to that of the operating point, per unit of the rated current
(`operating_point_current_difference_pu`). Such a run leaves the steady state on purpose, so it
gives no W220; the departure is still written.

Measured in [partial_init.rs](../crates/openkeito-core/tests/partial_init.rs):

- A series R-L load of zero state (τ = 9.5 ms) on an ideal source follows the closed form of its
  energization, i = (V_m/|Z|)[cos(ωt + φ − θ) − cos(φ − θ) e^(−t/τ)], within 4.9e-6 (2S-DIRK)
  and 2.8e-5 (trapezoidal rule) of its peak at 50 µs.
- A source behind 0.003 + j0.2 per unit, a nominal pi line of 0.02 + j0.3 with B/2 = 0.1, and a
  series R-L load of 0.9 + j0.3 at 1 per unit of zero state: the current of the source at t = 0
  is that of the steady state within 2.5e-8 of the rated peak (the first row is solved over a
  negligible interval), and the largest voltage of the load bus within 20 ms is 1.839, 1.839 and
  1.835 times its amplitude at 10, 50 and 100 µs.
- Two machines (x″d 0.23, x″q 0.25) whose operating points are a power flow rounded to three
  digits, with a load of zero state: the field voltage and the torque at t = 0 are those of the
  operating point within 2.2e-16 (the stator currents of the phasor solution differ from it by
  3.5e-4 per unit), the stator currents at t = 0 are those of the steady state within 1.1e-8 per
  unit, and the terminal voltages rise to 1.34 and 1.37 times their amplitude within 1 ms.
  `examples/partial_initialization.json` is such a network.

## Controls

```json
"controls": [
  {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "b1"}},
  {"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 50.0,
   "rated_amplitude": 5388.9, "proportional_gain": 175.93, "integral_gain_per_s": 15791.4},
  {"type": "measurement", "name": "i_a", "quantity": {"type": "branch_current", "component": "LINE1", "terminal": 0, "phase": "a"}},
  {"type": "step", "name": "p_ref", "time_s": 0.1, "before": 0.5, "after": 0.8},
  {"type": "lag", "name": "p_filtered", "input": "p_ref", "time_constant_s": 0.02}
]
```

`openkeito components` lists every block with its parameters and an example (format
version `"0.5"` for all but the first seven, `"0.7"` for `piecewise_linear`, `"0.8"` for
`expression`, `"0.14"` for the six blocks with a discrete state, `"0.16"` for
`table_2d`, `"0.19"` for `frequency_meter` and `"0.23"` for `positive_sequence`).

| Blocks | |
|---|---|
| `constant`, `gain`, `sum`, `product`, `quotient`, `function`, `limiter`, `dead_band`, `comparator`, `selector`, `piecewise_linear`, `expression` | without a state (direct feedthrough). `function` is sin, cos, tan, atan, atan2, abs, sqrt, exp, ln, sign, min, max or hypot (angles in radians); `selector` gives `inputs[0]` while `condition` >= 0.5, otherwise `inputs[1]`; `piecewise_linear` (`"0.7"`) takes `x` (strictly ascending finite breakpoints, at least one point) and `y` (finite values of the same length, E242 otherwise), interpolating linearly between adjacent `(x[k], y[k])` and holding `y[0]` for `input <= x[0]` and `y[last]` for `input >= x[last]` (a single-point table holds `y[0]` everywhere); `table_2d` (`"0.16"`) is the table of two inputs `input_x` and `input_y` over the grids `x` and `y` (strictly ascending, at least one point each) with the values `z`, one row per point of `y` (`z[j][i]` at `x[i]`, `y[j]`; E242 otherwise), interpolating bilinearly and holding each input at the edge of its grid outside it (with one point of `y` it is the `piecewise_linear` of its row, to the last bit); `expression` (`"0.8"`) evaluates an algebraic expression string over its input signals (see below) |
| `step`, `ramp`, `sine_wave`, `triangle_wave`, `time_series` | functions of time. `time_series` holds each value until the next time (`"interpolation": "step"`, default) or joins them by straight lines (`"linear"`) |
| `integrator`, `lag`, `lead_lag`, `transfer_function`, `pi`, `delay`, `rate_limiter`, `initial_value` | with a state, integrated with the trapezoidal rule. `transfer_function` has `numerator` and `denominator` in descending powers of s (`[1, 2]` over `[1, 3, 2]` is (s + 2)/(s² + 3s + 2)) |
| `abc_to_dq0`, `dq0_to_abc`, `pll`, `frequency_meter` | the rotating frame, the phase-locked loop and the frequency of the positive sequence ([below](#frequency-meter), `"0.19"`) |
| `positive_sequence` | the positive sequence of three phase quantities by delayed-signal cancellation: its phase quantities, magnitude and angle ([below](#positive-sequence), `"0.23"`) |
| `dq_limiter`, `pi_dq` | a vector in the rotating frame: the limit of its magnitude (a number, or from `"0.16"` the name of a signal; below 0 it acts as 0) with a priority (`"d"`, `"q"` or `"proportional"`, or from `"0.16"` a `priority_signal`: `"q"` while it is >= 0.5, `"d"` below), and two PI controllers with feedforward and a common limit of their output (a number, or from `"0.11"` the name of a signal; below 0 it acts as 0), which holds the integrals at the limit and, from `"0.16"`, while its `hold` signal is >= 0.5 |
| `timer`, `flip_flop`, `hysteresis`, `sample_hold`, `sampler`, `derivative` | with a discrete state (`"0.14"`), evaluated at the grid points; a logical input is true while it is >= 0.5 and a logical output is 0 or 1. `timer`: `"on_delay"` (default) gives 1 once the `input` has been true at every grid point for at least `delay_s`, 0 as soon as it is false; `"off_delay"` gives 1 while the input is true and until `delay_s` after the first grid point at which it is false; `count_from` (`"0.16"`) `"grid"` (default) counts the delay from that grid point, `"instant"` with `"switching": "interpolated"` from the instant within the step at which the input changed: the instant at which the solver switched an element on a gate signal that the input changed with, or, where nothing switches, the instant found by the same bisection of the preview (a pulse shorter than the delay, a gate of the user's own, a chain of timers, an off-delay that alone holds a switch; a dead time between two gates; a model with such a timer solves its switching steps over the whole circuit, as with a latch). An input that changes only at grid points (a measured quantity, a block of dynamics) counts from the grid point either way. A `timer` that counts from grid points under `interpolated`, whose input changes within steps (it follows a carrier or another source of time) and whose delay is shorter than 10 steps, gives W273. `flip_flop`: `set` alone gives 1, `reset` alone 0, neither keeps the output, both give the `dominant` one (`"reset"` by default); without `reset` a latch; `initial_output` (0 or 1) is the output before t = 0. `hysteresis`: 1 when the input is above `upper`, 0 when it is below `lower`, unchanged between (`initial_output` before t = 0). `sample_hold`: the input while `hold` is false; at the first grid point at which `hold` is true it takes the input there and keeps it. `sampler`: the input at the instants `offset_s` + n `period_s` (taken in a straight line between the grid points around an instant), held to the next one (`initial_output` before the first). `derivative`: (u − u at the grid point before) / `time_step_s`, `initial_output` at t = 0. With `"switching": "interpolated"` a `timer` whose delay runs out within a step, and a `flip_flop`, `hysteresis` or `sample_hold` whose inputs change within it, drive a gate at that instant, as a `comparator` does |
| `measurement`, `three_phase_measurement` | circuit quantities |
| `dll` | a control DLL with the IEEE/Cigre DLL interface (`"0.11"`, Windows x64, a build with the feature `dll`; see [Control DLLs](#control-dlls)) |

- **Signals.** A block with one output gives the signal `<name>`. `abc_to_dq0` gives
  `<name>.d`, `<name>.q` and `<name>.zero`; `dq0_to_abc` and `three_phase_measurement` give
  `<name>.a`, `<name>.b` and `<name>.c`; `pll` gives `<name>.theta` (rad, in [0, 2π)),
  `<name>.frequency_hz`, `<name>.d` and `<name>.q`; with `hold` (`"0.16"`), a signal >= 0.5
  holds its frequency (the integral and the proportional term stop; the held frequency is that
  of the integral, ω0 + I, without the proportional term Kp·e of the grid point before, and the
  angle advances at it: θ(t + h) − θ(t) = 2π·f·h to 3.3e-16 rad; with `hold_angle_inputs`
  (`"0.23"`, three signals of a positive sequence, for example `<name>.a`, `.b`, `.c` of a
  `positive_sequence`, which needs `hold`: E291 without it) the angle is that of those
  signals, atan2(β₊, α₊), while their magnitude is at least `hold_angle_minimum_pu` (0 up to
  but not including 1, default 0.02, E130 outside; needs `hold_angle_inputs`, E291 without
  it) times `rated_amplitude`, and the held advance otherwise, the frequency staying
  ω0 + I either way); `positive_sequence` gives `<name>.a`, `<name>.b`,
  `<name>.c`, `<name>.magnitude` and `<name>.angle`. An input, a `gate` or an output names
  one of them: `{"type": "signal", "signal": "pll.theta"}` gives the column `S(pll.theta)`.
  Under `"switching": "interpolated"` the angle of a `pll` advances within a step at the
  frequency of the last grid point, so that every gate made from it through blocks without
  a state switches within the step: firing pulses (an `expression` with `floor`, as for the
  gates of a thyristor bridge) and a PWM whose modulating wave comes from the angle (the
  phases of `dq0_to_abc` against a `triangle_wave` in a `comparator`). Before 0.17.0 the
  angle held over the step: such gates switched at grid points only, a PWM gained extra
  short pulses there, and a model of version `"0.10"` or later (or one that sets
  `interpolated`) gives different results from 0.17.0 on (see
  [numerical-method.md](numerical-method.md#switching-instants-within-a-step)).
- **Loops.** Blocks may form a loop when it passes through a block whose output does not
  depend on its input at the same instant: an `integrator`, a `lag`, a `transfer_function`
  whose numerator has a lower order than its denominator, a `delay` of at least one time
  step. Such a loop is solved at every grid point (with the trapezoidal rule for the whole
  loop). Any other loop—including one through `piecewise_linear`, `expression` or through a
  signal-name limit on `integrator`, `lag`, `pi` or `limiter`, which depend on that signal at
  the same instant—is an error (E171); the blocks with a discrete state (`timer`,
  `flip_flop`, `hysteresis`, `sample_hold`, `sampler`, `derivative`) count as such blocks,
  since their outputs follow their inputs at the same grid point; a loop through the circuit (a measurement of what the
  controls act on) is always possible and has one time step of delay. A proportional
  relation that must hold within the time step (an amplifier, an ideal transformer, a
  measuring transformer) is written with a [dependent source](#dependent-sources), not
  with controls.
- **Limits.** An `integrator` and a `lag` with `minimum` or `maximum` hold their state
  within the limits, so that it leaves a limit as soon as the input drives it back (no
  wind-up). An `integrator` with `"wrap": true` is folded back into `[minimum, maximum)`
  instead, as an angle between 0 and 2π (`wrap: true` requires numeric limits; a signal
  name is rejected with E132). A `pi` block has `"anti_windup"`: `"conditional"` (default)
  clamps its output and holds the integral whenever `Kp*input + integral + delta` would
  move further beyond an active limit; `"state"` (format version `"0.7"`) clamps the
  integral state itself into `[output_min, output_max]` (matching IEEE 421.5 non-windup
  integrator limits) and then clamps `Kp*input + integral`. In format version `"0.7"`,
  `minimum`/`maximum` on `integrator` (unless `wrap` is true), `lag` and `limiter`, and
  `output_min`/`output_max` on `pi` accept either a constant number or the name of a
  control signal evaluated at every grid point (direct feedthrough; E171 if a limit forms
  a direct loop); non-windup and conditional integration are preserved with both constant
  and dynamic limits, `min` overrides `max` if signal limits transiently invert
  `min > max`, and a non-finite limit stops the run with E251. If `pi`'s `initial_integral`
  (number or signal at t = 0) starts outside `[output_min, output_max]`, the initial
  integral state itself is clamped into `[output_min, output_max]` at t = 0 (matching
  `integrator` and `lag`, which clamp their t = 0 state into `[minimum, maximum]`),
  preventing wind-up before moving off the limit.
- **Start.** A `lag`, a `lead_lag` and a `transfer_function` start in the steady state of
  their input at t = 0, or of a constant input given as `initial_input` (0: at rest). An
  integrator (`initial_value`) and a PI block (`initial_integral`) start at a number or, with
  the name of a signal in its place, at the value of that signal at t = 0. A `pll` starts
  locked on its inputs unless `initial_angle_rad` is given. An `initial_value` block keeps
  the value its input had at t = 0: with it, a set point is "what the quantity is at the
  start", and a controller starts without an error.
- **Time functions.** `step` has its `after` value from the first grid point at or after
  `time_s` on (the row at that time shows it; the circuit sees it one step later). A `delay`
  gives input(t − delay_s), with the input joined by straight lines between grid points; a
  delay shorter than the time step depends on the present input and cannot close a loop.
- **Errors while running.** A `quotient` whose denominator is 0 stops the run (E251) unless
  `minimum_denominator` is given (a denominator of smaller magnitude is replaced by it, with
  its sign); so does a `function` outside its domain, a non-finite result from `expression`
  (such as division by zero, `sqrt` of a negative value, `ln` <= 0, `acos` or `asin` beyond
  ±1, or a NaN in a comparison) or a non-finite signal limit. A loop that does not settle within
  100 passes stops the run with E250: reduce `time_step_s`. The summary counts the passes
  beyond the first of each grid point (`solver.control_loop_iterations`).
- **Expression.** An `expression` block (`"0.8"`; the comparison and logical operators
  and six functions `"0.10"`) has `name`, optional `inputs` (array of
  signal names), optional `variables` (map from identifier to signal name, for aliases or
  signal names containing `.` such as `"v.d"`), and `expression` (expression string).
  - *Variables and constants:* any signal in `inputs` whose name is a valid identifier
    (other than a built-in function name) can be referenced directly by name, and positional
    names `u0`, `u1`, ... refer to the entries of `inputs` in order. `variables` binds
    explicit identifiers to signal names. The built-in constants `pi` and `e` resolve to π
    and Euler's number only when no variable of the same name is defined via `inputs` or
    `variables` (so a signal named `"e"` takes precedence). Syntax errors, undefined
    variables or functions, wrong argument counts and conflicting variable bindings are
    reported as E243. The names of the functions are reserved: a signal of that name is
    reached as `u0`, `u1`, ... or through `variables`. The six functions of `"0.10"` are
    reserved only in models of `"0.10"` and later; a model of an older version that uses one
    of the new operators or functions gets E102.
  - *Operators and precedence (highest to lowest):*

    | Level | Operators | Grouping |
    |---|---|---|
    | 1 | parentheses `(...)`, function calls | |
    | 2 | `^` | right to left; binds tighter than the unary operators: `-x^2` is `-(x^2)`, `!x^2` is `!(x^2)`, `x^-2` is `x^(-2)` |
    | 3 | unary `+`, `-`, `!` | right to left |
    | 4 | `*`, `/` | left to right |
    | 5 | `+`, `-` | left to right |
    | 6 | `<`, `<=`, `>`, `>=` (`"0.10"`) | not chained |
    | 7 | `==`, `!=` (`"0.10"`) | not chained |
    | 8 | `&&` (`"0.10"`) | left to right |
    | 9 | `\|\|` (`"0.10"`) | left to right |

    Levels 3 to 9 are those of C (ISO/IEC 9899); C has no `^`. So `a + b < c` is
    `(a + b) < c`, `a || b && c` is `a || (b && c)`, and `!x > 0` is `(!x) > 0`, not
    `!(x > 0)`. A comparison whose operand is another comparison without parentheses
    (`a < b < c`, `a == b == c`, `a < b == c`) is E243 at the second operator: C reads
    `0 < x < 1` as `(0 < x) < 1`, which is true for every x, and that is seldom what is
    meant. Write `(0 < x) && (x < 1)`, or put the inner comparison in parentheses to compare
    its result. A single `=`, `&` or `|` is E243.
  - *True and false (`"0.10"`):* a comparison or a logical operator gives 1 for true and
    +0 for false. `!`, `&&` and `||` take any number that is not 0 (or −0) as true. `==` and
    `!=` compare exactly: `0.1 + 0.2 == 0.3` is false. A NaN operand gives NaN (and so E251),
    also where C would give false. `&&` and `||` evaluate both sides (no short circuit): in
    `(x >= 0) && (sqrt(x) > 1)` the square root of a negative x is NaN and stops the run, so
    guard the value itself, as in `sqrt(max(x, 0))`. To choose between two values,
    `c*a + (1 - c)*b` works for a condition c of 1 or 0, but gives NaN where the value not
    chosen is NaN or infinite; the `selector` block does not.
  - *Functions (20, angles in radians):* single-argument `sin`, `cos`, `tan`, `atan`, `abs`,
    `sqrt`, `exp`, `ln`, `sign`; two-argument `atan2(y, x)`, `hypot(x, y)`, `pow(base, exp)`;
    variadic (one or more arguments) `min`, `max`; and from `"0.10"` on, single-argument
    `acos` (0 to π) and `asin` (−π/2 to π/2), defined for −1 ≤ x ≤ 1 and NaN beyond (E251;
    a ratio such as `acos(x/hypot(x, y))` can exceed 1 by a rounding error, so limit it
    with `acos(min(max(x/hypot(x, y), -1), 1))`), `floor` (the largest integer not above
    x: `floor(-0.5)` = −1), `ceil` (the smallest integer not below x: `ceil(-0.5)` = −0),
    `trunc` (toward 0: `trunc(-1.7)` = −1) and `round` (the nearest integer, halves away
    from 0: `round(0.5)` = 1, `round(-0.5)` = −1, `round(2.5)` = 3, as `round` of C; not
    the same as `floor(x + 0.5)`, which gives 1 for the largest number below 0.5). `floor`,
    `ceil`, `trunc` and `round` keep the sign of zero, as IEEE 754 does (`ceil(-0.5)` and
    `floor(-0)` are −0), and negating a false comparison gives −0. These four
    functions are exact; `acos` and `asin`, like `sin`, can differ in the last bit between
    systems and in the browser. A phase wraps into [0, 2π) with
    `x - 2*pi*floor(x/(2*pi))` and into [−π, π] with `x - 2*pi*round(x/(2*pi))`.
  - *Evaluation:* stateless direct feedthrough (included in the E171 loop check); evaluated
    at every grid point and previewed at sub-step switching instants under
    `"switching": "interpolated"`. Non-finite outputs stop the run with E251.
  - *Values that jump:* an expression whose value jumps (a comparison, `floor`, `round`)
    acts as a `comparator` does. Where its output is the gate of a `controlled_switch` or a
    `thyristor` and `"switching": "interpolated"`, the switch acts at the instant within the
    step where the value jumps, found by bisection on the previewed signals (see
    [numerical-method.md](numerical-method.md#switching-instants-within-a-step)); where it
    goes elsewhere (an integrator, a delay, a controlled source), the value at a grid point
    holds until the next one, so the jump is moved to a grid point (by up to one step). A
    pulse that starts and ends within one step is not searched for beyond what the
    switches already do. Near a bound, the last bit of an elementary function can turn a
    comparison the other way on another system or in the browser
    ([crates/openkeito-wasm/README.md](../crates/openkeito-wasm/README.md)): keep bounds
    away from values that matter to the last bit.
- **Rotating frame.** θ is the angle of the d axis ahead of the axis of phase a, the q axis
  is 90° ahead of the d axis, and amplitudes are kept:

  ```
  d    =  2/3 (a cos θ + b cos(θ − 2π/3) + c cos(θ + 2π/3))
  q    = −2/3 (a sin θ + b sin(θ − 2π/3) + c sin(θ + 2π/3))
  zero =  1/3 (a + b + c)
  ```

  For balanced phases with the phasor X of phase a (rms, cosine reference) and
  θ = ωt + θ0: d + jq = √2·X·e^{−jθ0}. A `pll` that is locked has q = 0, θ the angle of the
  phase-a cosine and d its peak value; `proportional_gain` Kp and `integral_gain_per_s` Ki
  act on q/`rated_amplitude` and give the natural frequency √Ki rad/s and the damping
  Kp/(2√Ki).
- **Measurements.** `measurement` reads one quantity with the sign of its column:
  `node_voltage`, `branch_current`, `branch_voltage`, or `component_signal` (an internal
  quantity that a component offers, such as the flux linkage of a nonlinear inductor:
  `{"type": "component_signal", "component": "L1", "signal": "flux_wb"}`; of a transformer
  with saturation `"signal": "mag.flux_wb"`, of a three-phase one `"mag.a.flux_wb"`). A current or voltage of a component with several is
  chosen with `terminal` and `phase`, the parts of its column name: `I(LINE1.0.a)` is
  `"component": "LINE1", "terminal": 0, "phase": "a"`; `I(Z1.b)` has only `"phase": "b"`,
  `I(T1.1)` of a single-phase transformer only `"terminal": 1`, the current of a fault to
  ground is `"phase": "g"`. `three_phase_measurement` reads the three phases at once:
  `{"type": "bus_voltage", "bus": "b1"}` or
  `{"type": "branch_current", "component": "LINE1", "terminal": 1}`. A choice that names no
  column is an error that lists the columns of the component (E173).

### Frequency meter

```json
{"type": "frequency_meter", "name": "f_bus", "inputs": ["v.a", "v.b", "v.c"],
 "rated_frequency_hz": 50.0, "rated_amplitude": 5388.9}
```

Format version `"0.19"`. The frequency in Hz of the positive sequence of three phase
quantities, measured as a [`voltage_dependent_load`](#voltage-dependent-load) with
`frequency_dependence` measures its own (the same code): over the last period of
`rated_frequency_hz` the mean of their space vector turned back at that frequency, whose angle
advances by 2π·(f − f0)·T0 over a period. The deviation is held within
±`maximum_deviation_hz` (default 0.1·f0) and passes a lag of `time_constant_s` (default 0).
`rated_amplitude` is the peak value of the phases at their rated value (√(2/3) times the
line-to-line rms voltage, or 1 in per unit): while the positive sequence is below 5 % of it,
its angle advances at the last deviation. A period must hold at least 20 time steps (E130).

The block has no state that a loop can pass through: its output at a grid point follows its
inputs there. It takes its inputs before t = 0 as balanced at f0, so that it starts at f0; it
does not take the past of a steady state, and a load on the same bus that does differs from it
by up to 2.5e-7 Hz for two periods. The signal `<load>.frequency_hz` is in force one grid point
later, so that the block at one grid point and the load at the next agree (within 1.4e-14 Hz in
the test). Unlike a `pll` it has no loop to tune and measures the frequency of the positive
sequence over one period; a `pll` follows its angle within a step.

### Positive sequence

```json
{"type": "positive_sequence", "name": "v_pos", "inputs": ["v.a", "v.b", "v.c"],
 "nominal_frequency_hz": 60.0}
```

Format version `"0.23"`. The positive sequence of three phase quantities by delayed-signal
cancellation (DSC). With s = α + jβ = ⅔ (a + e^{j2π/3} b + e^{j4π/3} c) the space vector of the
inputs (the zero sequence does not enter it) and T = 1/`nominal_frequency_hz`, the block gives

```text
y(t) = (s(t) + j s(t − T/4)) / 2        p_α = (α − β_d)/2,  p_β = (β + α_d)/2
```

with α_d, β_d the components of s(t − T/4). At the nominal frequency a positive sequence has
s(t − T/4) = −j s(t), so y = s; a negative sequence has s(t − T/4) = +j s(t) and gives 0.

- **Outputs.** `<name>.a`, `<name>.b`, `<name>.c` (the phase quantities of the positive
  sequence, in the unit of the inputs), `<name>.magnitude` (their peak value, √(p_α² + p_β²))
  and `<name>.angle` (rad, in [−π, π], the angle of phase a, so that
  `<name>.a` = `<name>.magnitude` cos(`<name>.angle`); it is 0.0 when the magnitude is 0, never
  NaN). The angle is that of a `pll` locked on the inputs.
- **The delay** T/4 = 1/(4 f0) is a whole number of steps or not: the vector is kept at the
  grid points and joined by a straight line as in `delay`, an error of second order in the step
  (at 60 Hz and 50 µs 2.8e-5 pu for a positive sequence of 1 pu with a negative one of
  0.5 pu, 2.0e-5 pu for the positive sequence alone; about 7.4e-3 pu at 1 ms; a quarter period that is a whole number of steps, as at 50 Hz with a
  step of 10 µs to 1 ms, is exact to 1e-9 and better). W241 asks for at least 10 steps in a
  quarter period (h ≤ 1/(40 f0), 417 µs at 60 Hz). It also appears where the quarter period
  is a whole number of steps (5 steps at 50 Hz and 1 ms), where the interpolation error is 0:
  the warning is then about the coarse resolution of the transients that follow a step of the
  inputs, not about the interpolation. `nominal_frequency_hz` is the rated
  frequency of the system, not the measured one; a quarter period of more than 1e8 steps is
  E130 as for `delay`.
- **History before t = 0.** The vector at t − mh for m ≥ 1 is s(0) e^{−j2π f0 m h}: the
  vector of t = 0 turned back at the nominal frequency. A balanced steady state at the nominal
  frequency is therefore followed from the first grid point (within 2e-5 pu at 60 Hz and 50 µs,
  and no W220), where a constant history, as `delay` has, would be wrong by up to 45° and 0.29
  pu for a quarter period. A start that is not balanced (a negative sequence from t = 0)
  has an error for a quarter period.
- **After a step of the inputs** (a fault starting or cleared) the output is the mean
  (s_new + s_old)/2 for a quarter period, and the new vector from then on (to 1e-12 where the
  quarter period is a whole number of steps). For a fault with a jump of −66° and a remaining
  voltage of 0.43 pu the output has an angle of −18.5° and a magnitude of 0.62 pu in that
  quarter period (4.2 ms at 60 Hz): what a controller takes from the angle or the
  magnitude is wrong for that time.
- **Off the nominal frequency** f the angle of the positive sequence is off by
  (π/4)(1 − f/f0) (+0.75° at 59 Hz and −0.75° at 61 Hz for a nominal frequency of 60 Hz), its magnitude is
  multiplied by cos((π/4)(1 − f/f0)), and a negative sequence leaks with the gain
  sin((π/4)|1 − f/f0|) (1.31 % for 1 Hz at 60 Hz; at a nominal frequency of 50 Hz, 0.9° and
  1.57 % for 1 Hz). Giving 60 Hz to a system of 50 Hz leaves 7.5° and 13.1 %.
- **Harmonics.** The 5th (negative) and 7th (positive) harmonics, and the 17th and 19th, are
  cancelled (gain 0); the 11th (negative) and 13th (positive) pass with gain 1 (to 1e-9 in
  the tests). Harmonics of a zero sequence (3rd, 9th) do not enter. A voltage with many 11th
  and 13th harmonics (the switching of a converter) disturbs the angle; below 0.02 pu of
  magnitude the angle of a 1 % harmonic content has an error of about 10° rms.
- **Held angle of a `pll`.** The outputs `<name>.a`, `.b`, `.c` are what the `pll` takes as
  `hold_angle_inputs` to follow the voltage while it holds
  (the `pll_hold_angle` of a [grid-following converter](#grid-following-converter)).
- **Loops.** The output depends on the inputs at the same grid point (direct feedthrough), so
  a loop of blocks that passes through `positive_sequence` and no block with a state is E171;
  with one (an `integrator`, a `lag`, a `delay` of a step or more) it is allowed.
  The block keeps the vectors of a quarter period: it has a state (it is told by `commit`
  like `delay`).

### Control DLLs

```json
{"type": "dll", "name": "ctl", "path": "controls/current_control.dll",
 "inputs": ["v.a", "v.b", "v.c", "enable", "i.a", "i.b", "i.c", "id_ref", "iq_ref"],
 "outputs": ["ea", "eb", "ec", "theta", "calls"],
 "parameters": {"Kp": 9.8, "Ki": 2000.0}}
```

The block `dll` (format `"0.11"`) runs a control from a DLL with the IEEE/Cigre DLL
interface, the real-code interface of CIGRE TB 958 (V1.1): the DLL holds the control, and the
circuit is built from the components of the model. Only Windows x64 loads DLLs, and only a
build with the feature `dll` (off by default; `cargo build --release -p openkeito-cli
--features dll`). Every other build, the browser page and the MCP server refuse the block
(E321). A DLL runs as code of the program that loads it: load only DLLs that you trust
([SECURITY.md](../SECURITY.md)).

- **`path`** is relative to the folder of the model file (for a model given as text, to the
  current directory), with `/` or `\` between folders. An absolute path, `..` and a name that
  does not end with `.dll` are refused (E320). A symbolic link or a junction on the way is
  followed.
- **`inputs`** gives one signal for every value of the input ports of the DLL, in the order of
  the ports and, within a port of width w, of its w values; **`outputs`** gives one name for
  every value of the output ports in the same way, and the signals are `<name>.<output>`
  (E322 for none, a name listed twice, or a character other than a letter, a digit or `_`).
  A value of an integer port is rounded to the nearest integer and clamped to the range of
  its type.
- **`parameters`** sets parameters of the DLL by their names; the others keep the default of
  the DLL. An integer type takes an integer, and a value must lie within the minimum and the
  maximum of the DLL where it gives a range (minimum below maximum). A string parameter
  keeps its default.
- **Calls.** The DLL is initialized at t = 0 (`Model_FirstCall` when it has it,
  `Model_CheckParameters`, `Model_Initialize`, with its outputs at 0) and `Model_Outputs`
  is called at t = 0 and every `FixedStepBaseSampleTime` of the DLL, with the input signals
  of that grid point and `Time` set to it. The sample time must be `time_step_s` times an
  integer (E327); the outputs are held in between (zero-order hold) and act on the circuit
  over the next time step, as those of every block. `Model_Terminate` ends the run, also
  after a failure. The order and the rules that the public description of the interface
  leaves open are in [numerical-method.md](numerical-method.md#control-dlls).
- **Validation.** `openkeito validate` (and `run` before it starts) loads the DLL, reads
  `Model_GetInfo` and compares it with the block: a file that cannot be loaded or lacks
  one of `Model_GetInfo`, `Model_CheckParameters`, `Model_Initialize`, `Model_Outputs` and
  `Model_Terminate` (E323), another interface version than 1 or a model for RMS only
  (E324), numbers of inputs or outputs that differ from the widths of the ports, or a port
  that is not a number (E325), parameters (E326; also a parameter of the DLL of a data type
  that the interface does not define, whether the block gives it or not), the sample time
  (E327). The message of
  E325 lists the ports with their widths.
- **During the run.** An error that the DLL returns (return value 2) stops the run with its
  `LastErrorMessage` (E328, with the function and the time); rows written before it stay in
  `result.csv`. A message (return value 1) is counted and the first `LastGeneralMessage` is
  the warning W320. `summary.json` has `control_dlls`: per block the DLL's `model_name`,
  `model_version`, `interface_version`, `sample_time_s`, `every_steps`, `calls`, `messages`,
  `first_message` and `terminate_error`.
- A `dll` block may not be part of a loop of control blocks (E329): the blocks of a loop are
  evaluated again and again at a grid point, and a DLL is called once for an instant. Close
  the feedback in the DLL or through the circuit.

### Controlled sources

```json
{"type": "controlled_voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "signal": "v_command"},
{"type": "controlled_current_source", "name": "J1", "nodes": ["gnd", "n1"], "signal": "i_command"},
{"type": "three_phase_controlled_source", "name": "VSC1", "bus": "b3", "signals": ["e.a", "e.b", "e.c"],
 "impedance": {"type": "sequence", "r1_ohm": 0.05, "l1_h": 0.005, "r0_ohm": 0.05, "l0_h": 0.005},
 "steady_state": {"line_voltage_rms_v": 6600.0, "angle_deg": 2.5}},
{"type": "three_phase_controlled_current_source", "name": "INV1", "bus": "b3", "signals": ["i.a", "i.b", "i.c"],
 "steady_state": {"current_rms_a": 200.0, "angle_deg": -15.0}}
```

- The value of a controlled source is a control signal in volt or ampere, with the signs and
  columns of the source of the same shape (`voltage_source`, `current_source`,
  `three_phase_source`, `three_phase_current_source`). The three-phase voltage source has
  its `signals` between the bus and `neutral`, behind `impedance`.
- The source follows its signal one time step late and in straight lines:
  source(t) = signal(t − `time_step_s`), with the signal joined by straight lines between
  grid points. A jump of the signal is a ramp over one step in the circuit. At t = 0 the
  source has the value of the signal at t = 0.
- With `"initialization": "steady_state"`, `steady_state` gives the phasor of the source for
  the phasor solution (rms and `angle_deg`, cosine reference; for the three-phase sources
  as `three_phase_source` and `three_phase_current_source` give theirs). Without it the
  source is 0 there (warning W240). The run stays in the steady state when the signal gives
  the same waveform one step ahead: turn a set point in the rotating frame back into phase
  quantities with the angle θ + 2π·f·`time_step_s` (`examples/held_injection.json`).

### Controlled resistor

```json
{"type": "controlled_resistor", "name": "Rarc", "nodes": ["n1", "n2"], "signal": "r_arc",
 "minimum_resistance_ohm": 1e-3, "maximum_resistance_ohm": 1e6, "initial_resistance_ohm": 1e-3}
```

- The resistance in ohm is the control signal `signal` at a grid point, limited to
  [`minimum_resistance_ohm`, `maximum_resistance_ohm`] (no upper limit when it is omitted),
  and it holds over the next time step, as the state of a `controlled_switch` does: the
  resistance is constant within a step and changes at grid points. An arc, the channel of a
  leader or a resistance from a table is computed by the controls (an `expression`, the
  blocks with a state) from measurements, and reaches the circuit one step later.
- A change of the resistance is handled as a switching action without an event: the
  matrix is factorized again, the diode states are settled, and the step after it has the
  stages that follow an action (those of a regular step under 2S-DIRK; two backward-Euler
  half steps under the trapezoidal rule). A signal that changes at every step therefore
  makes the trapezoidal rule backward Euler; use `"2s-dirk"` (the default). Warning
  [W279](#diagnostics) tells of it when it holds for more than half of the steps. A resistance
  that the signal leaves unchanged costs nothing. A signal outside the limits is held at the
  limit, and warning W272 counts the grid points at which it was below and above.
- Before the controls are first evaluated at t = 0, and in the phasor solutions of the
  steady-state initialization and of the frequency scan, the resistance is
  `initial_resistance_ohm` (default `minimum_resistance_ohm`). For the run to start in the
  steady state the signal must give the same value at t = 0.
- Currents: `I(<name>)` from `nodes[0]` to `nodes[1]`, as for a `resistor`.

### Controlled inductor and capacitor

```json
{"type": "controlled_inductor", "name": "Lx", "nodes": ["n1", "n2"], "signal": "l_set",
 "minimum_inductance_h": 1e-4, "maximum_inductance_h": 1.0, "initial_inductance_h": 0.05, "keep": "current"}
{"type": "controlled_capacitor", "name": "Cx", "nodes": ["n2", "gnd"], "signal": "c_set",
 "minimum_capacitance_f": 1e-7, "initial_capacitance_f": 1e-6, "keep": "voltage"}
```

- The inductance in henry (the capacitance in farad) is the control signal `signal` at the
  grid points, limited to [`minimum_…`, `maximum_…`] (no upper limit when the maximum is
  omitted), and in the circuit it moves in a straight line between them one step late, as the
  [controlled sources](#controlled-sources) do: within the step from t to t + h it goes from
  the signal at t − h to the signal at t. A jump of the signal is a ramp over one step. Unlike
  a `controlled_resistor` the value is not held: a change of it is not a switching action, and
  the step keeps its stages.
- `keep` says which quantity is continuous when the value changes: `"current"` (default) or
  `"flux"` for the inductor, `"voltage"` (default) or `"charge"` for the capacitor. With the
  current kept, v = L(t) di/dt; with the flux kept, v = dψ/dt and i = ψ/L(t), so a step of the
  inductance changes the current by the inverse ratio. In the same way i = C(t) dv/dt, or
  i = dq/dt with v = q/C(t). The two forms exchange energy with the controls in opposite
  directions: the power taken from the circuit minus the change of ½Li² is −½∫i² dL with the
  current kept and +½∫i² dL with the flux kept (−½∫v² dC and +½∫v² dC for the capacitor).
  Choose the quantity that the device keeps: a reactor whose turns or gap a controller sets
  with its current continuous, a variable capacitance that holds its charge.
- A signal outside the limits is held at the limit, and warning W272 counts the grid points
  at which it was below and above, as for the `controlled_resistor`. The minimum must be
  positive and the maximum above it (E130, E132); the conductance of a stage, 1/(αL) or αC,
  must be finite at both limits (E130).
- Before the controls are first evaluated at t = 0, in the phasor solutions of the
  steady-state initialization and of the frequency scan, and on the
  [dc part](#steady-state-initialization) (where the inductor is a short circuit and the
  capacitor is open), the value is `initial_inductance_h` or `initial_capacitance_f` (default
  the minimum). For the run to start in the steady state the signal must give the same value
  at t = 0. A constant signal equal to it gives the bits of an `inductor` or a `capacitor`
  with the current or the voltage kept.
- Currents: `I(<name>)` from `nodes[0]` to `nodes[1]`, as for an `inductor` or a `capacitor`.
- `examples/current_dependent_reactor.json` sets the inductance from the measured current
  through a `piecewise_linear` block.

### Grid-following converter

```json
{"type": "grid_following_converter", "name": "PV1", "bus": "b3",
 "rated_power_mva": 2.0, "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
 "reference": {"type": "power", "active_power_mw": 1.5, "reactive_power_mvar": "q_cmd"},
 "operating_point": {"active_power_mw": 1.5, "reactive_power_mvar": 0.0, "voltage_kv": 6.53, "angle_deg": 1.6}}
```

The averaged model of an inverter of a photovoltaic plant, a battery or a wind turbine (or
of a PWM rectifier): a three-phase voltage source behind its reactor, with the control that
makes it a current source to the grid. The switching is not represented. The dc side is a
constant voltage that only limits the voltage of the source, or (format `"0.11"`) two nodes
of the circuit, `dc_nodes`, which the converter draws its power from (below). The phase currents `I(PV1.a)` ... flow from the
converter into the bus, as those of a `three_phase_current_source`; the converter carries no
zero-sequence current (its reactor has 1000 times the impedance for it).

- **Per unit.** The values in per unit refer to `rated_power_mva` and `rated_voltage_kv`:
  voltages to the peak phase voltage √(2/3)·V, currents to the peak rated current, so that
  p = v_d·i_d + v_q·i_q and q = v_q·i_d − v_d·i_q. The d axis is the terminal voltage (v_q = 0
  when the phase-locked loop is locked), the q axis 90° ahead: i_d is the active current, and
  a positive i_q absorbs reactive power. Powers are those injected into the bus.
- **Control.** A phase-locked loop on the terminal voltage (`pll_natural_frequency_hz`,
  default 20 Hz; `pll_damping`, default 0.707); the current references from the
  powers, i_d = P/v and i_q = −Q/v, with v the d voltage behind a lag
  (`voltage_filter_time_constant_s`, default 20 ms) and at least `minimum_voltage_pu`
  (default 0.1); the limit `current_limit_pu` (default 1.1) of their magnitude, in which the
  current with `priority` (`"reactive"`, the default, or `"active"`) keeps its value and the
  other one gets √(limit² − it²); and a PI controller on each axis with the terminal
  voltage fed forward and the voltage across the reactance compensated:

  ```
  e_d = v_d − x·i_q + Kp·(i_d,ref − i_d) + Ki·∫(i_d,ref − i_d) dt
  e_q = v_q + x·i_d + Kp·(i_q,ref − i_q) + Ki·∫(i_q,ref − i_q) dt
  Kp = L/τ,  Ki = R/τ      (τ = current_time_constant_s, default 1 ms)
  ```

  The zero of the controller cancels the pole of the reactor (`reactor_reactance_pu`, default
  0.15; `reactor_resistance_pu`, default 0.005), so each current follows its reference as
  1/(τs + 1) and the axes do not act on each other. The magnitude of (e_d, e_q) is limited
  to `modulation_limit`·`dc_voltage_kv`/2 (1.2 per unit when `dc_voltage_kv` is omitted;
  `modulation_limit` is 1, or 1.155 with third-harmonic injection), and the integrals are
  held while the limit acts.
- **Fault ride-through (format `"0.16"`).** `current_limit_pu` can be the name of a signal
  (below 0 it acts as 0), and `priority` the name of a signal (the reactive current has the
  priority while it is >= 0.5, the active current below; in format `"0.16"` a `priority` of
  `"active"` or `"reactive"` beside a control block of that name is E292, and `"Active"` is
  E292 unless it names a block). Written as signals of constant value, the run is the same to the last
  bit as with the numbers. `block` names a signal that blocks the converter while it is >=
  0.5: the current control holds its integrals, the dc side draws nothing, and the source is
  cut from the reactor. `blocked_behavior` says what the blocked converter is: `"diodes"`
  (the default with `dc_nodes`) connects the inner end of the reactor to the dc nodes through
  six diodes (`PV1.upper_diode.a`, `PV1.lower_diode.a` ...; the antiparallel diodes of a
  bridge whose switches are off) by the switches `PV1.bridge.a` ..., so a terminal voltage
  above the dc voltage is rectified; `"open"` (the default without `dc_nodes`) opens the
  switch `PV1.source.a` ... of each phase at its next current zero. With `block` the columns
  `I(PV1.a)` ... are the currents of the reactor, `I(PV1.source.a)` ... those of the sources,
  and `PV1.blocked`, `PV1.unblocked` the state. The diodes join the ac and the dc side, as
  the antiparallel diodes of a real converter do: an ac side grounded where the dc side is
  grounded is short-circuited through them, so ground the two sides apart (the dc side
  through a high resistance, or a transformer winding between). Blocked into R ∥ C, the mean
  dc voltage is that of a six-pulse bridge with the overlap of the commutation,
  (3√2/π)·V_LL/(1 + 3X/(πR)), within 0.8 % (the resistances of the reactor and the diodes);
  blocked from t = 0, the converter gives the dc voltage of the same six diodes written by
  hand within 8e-7 and the current within 5e-6 (away from the steps that hold an instant of
  a diode), the action at t = 0 taking its backward-Euler half steps; held above the peak of
  the line voltage, the phases carry only the leakage of the diodes (1.5e-3 A at 1200 V).
  Unblocked, the diodes still leak through their blocking resistance (two of 1 MΩ across the
  dc side per phase): within 1e-4 of the converter without `block`. Without `dc_nodes`
  each phase opens at its current zero (the third one, alone, through the zero sequence of
  the reactor, later); with `dc_nodes`, `"open"` draws the power of the sources from the dc
  side until each phase has opened. `pll_freeze_voltage_pu` holds the frequency of the
  phase-locked loop from the first grid point at which the magnitude of the terminal voltage,
  √(2/3·(v_a² + v_b² + v_c²)) in per unit (signal `PV1.v_magnitude`, made only with this
  field), is below it, until the magnitude has stayed above `pll_release_voltage_pu` (by
  default the same) for a period of the rated frequency (signal `PV1.pll_hold`). The period
  keeps the hold through an unbalanced fault, in which the magnitude of the phases swings
  at twice the frequency (from 0.01 to 1.09 pu in a fault of two phases to ground: the hold
  starts once and ends once). In a fault of 0.1 pu the loop keeps 50.0007 Hz where it swings
  by 7.3 Hz without the hold, and after the clearing it locks again within a swing of 1.03
  Hz (`crates/openkeito-core/tests/frt.rs`, `examples/frt.json`). By default the held frame
  keeps the angle that the voltage had before the fault and advances it at the held
  frequency: the jump of the angle at the start of the fault stays as an error of the frame
  for as long as the hold lasts (see `pll_hold_angle` below). The held frequency is ω0 + I,
  that of the integral of the loop: a hold that starts in a transient of the loop does not
  keep its proportional term (in the case of a rectifier below, a fault between two phases
  held 47.2 Hz of a 60 Hz grid with it, 58.4 Hz without it). In a rectifier whose active
  current is 0 in a fault that leaves about 0.42 pu at the converter, the dc voltage fell to
  1113 V with the hold (0.5/0.6 pu) and to 1743 V without it, from 3058 V; in a fault
  between two phases of the same case to 2674 V with the hold and to 2655 V without it.
  **`pll_hold_angle`** (format `"0.23"`, needs `pll_freeze_voltage_pu`, E291 without it)
  chooses the angle of the held loop: `"advance"` (the default, the behaviour above, to the
  last bit as when the field is left out) or `"positive_sequence"`, with which the converter
  makes a [`positive_sequence`](#positive-sequence) block `PV1.pos` (signals `PV1.pos.a`,
  `.b`, `.c`, `.magnitude`, `.angle`) from its terminal voltage at `rated_frequency_hz`, and
  its `pll` takes `hold_angle_inputs` = those phases with `hold_angle_minimum_pu` 0.02. While
  the loop holds, its angle is then the angle of the positive sequence of the terminal voltage
  (θ = atan2(β₊, α₊)) wherever its magnitude is at least 0.02 of the rated amplitude, and
  advances at the held frequency below that; the frame of the control stays on the voltage
  through the jump of the angle at the start of a fault. When the hold ends the loop goes on
  from that angle and the held integral, with no jump. The held frequency, and with it the
  output `PV1.pll.frequency_hz`, stays ω0 + I: it is not the rate of the angle. In the
  rectifier case above (a fault of 30 Ω to ground at a 230 kV bus, 0.42 pu at the converter,
  a jump of the angle of about 60°) the dc voltage falls to 2095 V (1743 V without the hold,
  1113 V with the hold of the old angle) and the frequency of the loop, averaged over one
  period of 60 Hz, stays between 59.3 and 60.0 Hz from the start of the fault to 0.5 s after
  its clearing (49.6 to 70.1 Hz without the hold). The instantaneous frequency of the loop
  after the clearing swings by up to 0.7 Hz from 60 Hz with the positive-sequence angle
  and by 19.0 Hz without the hold, so the two kinds of number are not to be compared. In the converter of
  `examples/frt.json` with a reactive current of 0.8 pu as reference, in its first fault
  (0.47 pu through 0.03 Ω, a jump of the angle of about 60°), the mean error of the
  frame is 0.01° where the old hold has 56°, so that the reference gives 0.0007 pu of active
  power where the old hold gives 0.31 pu; in a fault of
  two phases to ground or between two phases the frame is on the positive sequence within
  0.05°, and the swing of the frequency after the clearing is 2 to 3 Hz where the old hold
  has 29 to 35 Hz (`crates/openkeito-core/tests/frt.rs`, `examples/frt_positive_sequence.json`).
  Some things to know:
  - For a quarter period (T/4, 4.2 ms at 60 Hz) after the start of the hold, and again after
    the clearing, the output of the block is the mean of the old and the new vector (a
    [step of its inputs](#positive-sequence)): at the start of the fault the angle is −18.5°
    where the voltage has −66°, and after a clearing the hold is still on (it ends a period
    after the voltage is back), so the frame is off for that time and the power of a converter
    that clears from 0 Ω to ground swings (in a case with 0 Ω at 230 kV the maximum of the
    active power after the clearing is, against 1.42 times its value before the fault
    without the hold, 1.47 within 0.5 s of the clearing and 1.54 to 1.61 over the second
    after it: the number depends on the window). Starting the hold later would end the swing, but
    in an unbalanced fault it would switch the hold on and off.
  - Below 0.02 of the rated amplitude the angle of the positive sequence is noise (an error of 10°
    rms with 1 % of harmonics at 0.02 pu): the loop then advances its old angle at the held
    frequency. A fault through 5 Ω at 230 kV leaves about 0.1 pu at the converter and 0 Ω about
    0.02 pu; a guard above the voltage that is left (`hold_angle_minimum_pu` 0.05 at a
    fault of 1 Ω, 0.10 at 2 or 3 Ω in that case) brings the old angle back and the dc voltage
    falls as with the old hold. With exactly 0 V at the terminal `atan2(0, 0)` is never
    taken. There is no hysteresis at the guard: a fault that stays near it can make the angle
    jump between the angle of the voltage and the advanced one.
  - The delay of the block is T/4 at `rated_frequency_hz`, so a frequency off the rated one
    gives an angle error of 45°·(1 − f/f₀) and a leak of the negative sequence; the 11th and 13th
    harmonics pass unchanged. The converter makes the block with its rated frequency; a
    time step coarser than T/40 gives W241 (at `pll_hold_angle` of the converter, as for a
    `positive_sequence` block written by hand).
  The default stays `"advance"` so that no recorded result moves (`examples/frt.json` is as
  before); a later format version can change it if no case needs the old behavior.
  In the steady-state initialization the diodes
  of a converter on the [dc part](#steady-state-initialization) are part of the dc solution
  (blocking, with their leakage): a rectifier that can be blocked starts at its dc operating
  point to rounding.
- **Dc side (`dc_nodes`, format `"0.11"`).** With `"dc_nodes": ["dcp", "dcn"]` the converter
  draws the current i_dc = P/V_dc from `dcp` through itself to `dcn` (column `I(PV1.dc)`), P
  being the power of its source, p_dc = e_d·i_d + e_q·i_q, and V_dc = V(dcp) − V(dcn); a
  rectifier (P < 0) charges the dc side. The limit of the voltage of the source is then
  `modulation_limit`·V_dc/2 at each grid point instead of the constant one, so a dc voltage
  that falls below what the bus needs stops the current from following its reference.
  `dc_voltage_kv` is the rated dc voltage: V_dc is taken at least as a tenth of it in the
  division, below which the dc power no longer balances that of the source (and W293 looks
  at it). When `dc_voltage_kv` is omitted, the rated dc voltage is 2.4 times the rated peak
  phase voltage (the voltage that gives the default limit of 1.2 per unit at a
  `modulation_limit` of 1). The signals `PV1.v_dc` (V), `PV1.e_max` (the limit, per
  unit), `PV1.p_dc` (per unit) and `PV1.i_dc` (A) can be read like the others. Like the
  source, the dc current follows its signal one time step late: it is a current source
  between the dc nodes, which something else must hold (a capacitor, a voltage source; else
  E143). In the steady-state initialization of format `"0.16"` the dc side is part of the
  [dc part](#steady-state-initialization): its operating point is solved at the power of
  the operating point of the converter (a rectifier into 96 Ω starts at √(−P_dc·96 Ω)
  within 1e-9, an inverter on 12.5 kV behind 2 Ω at the higher root of
  V(E − V)/R = P_dc), and the dc current starts at P_dc/V_dc. Before `"0.16"` the dc side
  carries no phasor, so its components need `"initialization": "exclude"` and their initial
  values (a capacitor's `initial_voltage_v`), which also works in `"0.16"` (the excluded
  components are then not on the dc part, and the same circuit started by hand at the
  solved voltage gives the same waveforms within 1e-9). The dc nodes are then left out of
  the phasor solution and of the comparison with it (no W220 for their direct voltage). A
  dc component left included before `"0.16"` puts the dc nodes at 0 V in the phasor
  solution: the converter then starts without voltage and its dc side never charges, which
  warning W294 reports (a nonzero dc source left included is E180). In the steady state the dc power equals the power at the bus plus
  R·|i|² of the reactor within 2.9e-10 of the rating with the trapezoidal rule (the
  L-stable `2s-dirk` damps the energy of the reactor slightly: 1.4e-5 at 50 µs);
  built from blocks and a `controlled_current_source` the same dc side gives the same dc
  voltage within 1e-9 (`crates/openkeito-core/tests/converter_dc.rs`).
- **References.** `{"type": "power", "active_power_mw": .., "reactive_power_mvar": ..}` or
  `{"type": "current", "d_pu": .., "q_pu": ..}`; each value is a number or the name of a
  signal. With signals, an outer loop is a few control blocks: a voltage control, a frequency
  droop, reactive current during a voltage dip (`examples/converter_voltage_support.json`).
- **Signals.** The control is a set of ordinary control blocks named `PV1.<...>`, which
  outputs and the blocks of the model can read (they are recorded only when listed in
  `outputs`). In per unit: `PV1.v_d`, `PV1.v_q`, `PV1.i_d`, `PV1.i_q`, `PV1.p`, `PV1.q`
  (measured); `PV1.p_ref`, `PV1.q_ref`, `PV1.v_filtered`, `PV1.i_d_cmd`, `PV1.i_q_cmd`
  (before the limit), `PV1.i_ref.d`, `PV1.i_ref.q` (after it); `PV1.e.d`, `PV1.e.q` (the
  voltage of the source). Also `PV1.pll.theta` (rad), `PV1.pll.frequency_hz`, the terminal
  voltages `PV1.v_a` ... in volt, the currents `PV1.i_abc.a` ... in ampere and the phase
  voltages of the source `PV1.e_abc.a` ... in volt. A block of the model must not have a name
  that starts with `PV1.` (E290).
- **Time step.** The controls reach the circuit one time step late. The converter turns its
  voltage back into phase quantities with the angle of the next grid point, so a steady state
  is not disturbed; what remains is a dead time of one step in the current loop,
  τs + e^{−s·h} = 0. Keep `time_step_s` below 0.2·τ: the response then stays within
  0.74·(h/τ) of the step of the first-order lag and has no overshoot. Above 0.37·τ it
  overshoots (warning W290), and from 1.57·τ on the loop is unstable. A step of the d current
  moves the q current by about 0.4·ω·h of the step (0.6 % at 50 µs).
- **Limits and slow modes.** A step that asks for more voltage than the limit rises with the
  slope the remaining voltage allows, (limit − v)·ω/x per unit per second, and arrives
  without overshoot. After any change of the operating point the integrals take up the
  resistive voltage with L/R (95 ms for the defaults): a current error of at most
  R·Δi/Kp = 1 % of the change decays with that time constant.
- **Steady-state initialization.** In the phasor solution the converter is a current source:
  it injects conj(S/(3V)) for the powers and the bus voltage (`voltage_kv`, `angle_deg`) of
  `operating_point`, the values a power flow gives. The voltage of the source, the angle of
  the phase-locked loop and the integrals then follow from the solution at t = 0, and the run
  stays at the operating point (within 5e-5 per unit of the powers at 50 µs, without drift)
  when the references are the powers of the operating point. References that differ are
  followed from t = 0 on (warning W292 when both are numbers; `summary.json` then reports the
  departure from the phasor solution, W220). Without `operating_point` the references are
  taken at the rated voltage and the angle 0; when they are signals, the converter injects
  nothing in the phasor solution (W291). In a frequency scan the converter is an open circuit.
- **Cost.** One converter is 38 control blocks (10 more with `dc_nodes`, or 11 when neither
  dc node is `gnd`) and 6 unknowns: 0.3 to 0.4 µs per time step without `dc_nodes` (a
  `three_phase_current_source` in its place: 0.1 µs). With `dc_nodes` it has not been
  measured.

### Grid-forming converter

```json
{"type": "grid_forming_converter", "name": "G1", "bus": "b1",
 "rated_power_mva": 2.0, "rated_voltage_kv": 6.6, "rated_frequency_hz": 50.0,
 "active_power_control": {"type": "virtual_synchronous_machine", "inertia_constant_s": 2.0, "damping_pu": 20.0},
 "reference": {"active_power_mw": "p_cmd"},
 "operating_point": {"active_power_mw": 1.6, "reactive_power_mvar": 0.41, "voltage_kv": 6.6, "angle_deg": 0.0}}
```

The averaged model of a grid-forming inverter (format `"0.12"`): like the
[grid-following converter](#grid-following-converter), a three-phase voltage source behind
its reactor whose switching is not represented, but it sets its own frequency and voltage
instead of following those of the grid with a phase-locked loop: to the grid it is a voltage
source E∠θ behind its reactor and a virtual impedance. The ratings, the reactor, the per
unit, the sign of the currents (`I(G1.a)` ... into the bus), `current_limit_pu`,
`priority`, `current_time_constant_s`, `dc_voltage_kv`, `modulation_limit` and `dc_nodes`
are those of the grid-following converter, with the same defaults. The equations and the
literature they come from are in [numerical-method.md](numerical-method.md#grid-forming-converter).

- **Frequency.** `active_power_control` is a droop,
  `{"type": "droop", "droop_pu": m, "filter_time_constant_s": T}` (defaults 5 % and 20 ms),
  ω = ω_ref + m (p_ref − p)/(1 + sT), or a virtual synchronous machine,
  `{"type": "virtual_synchronous_machine", "inertia_constant_s": H, "damping_pu": D}`,
  2H dω/dt = p_ref − p − D (ω − ω_ref), with ω and p in per unit and the damping against the
  reference frequency. The power p is that of the current reference before the limit at the
  terminal voltage (`G1.p_virtual`; without the limit the measured power `G1.p` less the lag
  of the current control). The frequency starts at the reference (Δω = 0 at t = 0, also
  from rest and with a power reference that is not that of the operating point). Both are
  the same first-order lag of the error of the power: a
  droop m with the lag T is the machine H = T/(2m), D = 1/m, and the two give the same run
  to the last bit. In the steady state the frequency is f_ref (1 + m (p_ref − p)), with
  m = 1/D for the machine; right after a step of the power the frequency changes at
  Δp f₀/(2H). The angle θ of the internal voltage is ∫ω₀ ω dt.
- **Voltage.** The magnitude E of the internal voltage follows the reactive power through a
  droop, u = v_ref + n_q (q_ref − q_f) with q_f the reactive power behind a lag
  (`reactive_power_droop_pu` n_q, default 0.05; `reactive_power_filter_time_constant_s`,
  default 20 ms, 0 for none). With `voltage_integral_gain_per_s` k_v = 0 (default) the droop
  acts on E itself (E = u + the offset of the start). With k_v > 0 an integral of
  u − |v| is added, and in the steady state the terminal voltage is u.
- **Set points.** `reference` holds `active_power_mw`, `reactive_power_mvar`, `voltage_kv`
  and `frequency_hz`, each a number or the name of a signal. Each one that is omitted is that
  of `operating_point` (else 0 MW, 0 Mvar, `rated_voltage_kv`) and `rated_frequency_hz`, so
  a converter given only its operating point stays there. A number that differs from the
  operating point is followed from t = 0 on (W292).
- **Virtual impedance and current reference.** The current reference is the current that E
  drives through the reactor and the virtual impedance (`virtual_resistance_pu`,
  `virtual_reactance_pu`, both default 0), solved as that RL circuit within the controls,
  with its transient (dc) part. The current control of the grid-following converter (PI on
  each axis with the terminal voltage fed forward, time constant τ) follows it, so to the
  grid the converter is a voltage source behind the reactor and the virtual impedance.
  The transient part of the reference decays with x/(ω₀ r) of the reactor and the virtual
  impedance (95 ms for the defaults); a virtual resistance makes it shorter (0.05 per unit:
  8.7 ms).
- **Current limit.** The reference is limited to `current_limit_pu` with `priority`, as for
  the grid-following converter (here the d axis is the internal voltage, the q axis 90°
  ahead), and the current follows the limited reference: during a fault at the terminals it
  stays at the limit (1.1015 at most for a limit of 1.1 per unit). The frequency loop takes
  the virtual power `G1.p_virtual` (the power of the reference before the limit, which
  still follows the angle while the current is limited), so the loop has no stable
  equilibrium within the limit (only an unstable crossing beyond the top of its power curve),
  and its gain is scaled by limit/|i_cmd| (`G1.limit_ratio`, the share of its current that
  the converter can give), so its frequency moves less during a fault. While the limit acts
  (the signal `G1.limited` is 1) the voltage integral is held. When the limit releases, the
  converter is a voltage source again. Behind a short-circuit ratio of 1.2 at 0.8 per unit,
  with the reactive current first, a droop of 5 % (20 ms) and a machine of H = 2 s and
  D = 20 both leave the limit and come back to the operating point after terminal faults of
  0.1, 0.5, 1 and 2 s; after the fault of 2 s they have turned once more than the grid.
  Whether a converter comes back is a limit of transient stability: it depends on the length
  of the fault, the inertia and damping and the operating point. Behind the same grid a
  machine of H = 1 s and D = 10 after a fault of 0.5 s, the machine of H = 2 s with
  `"priority": "active"` after 1 s and at 1 per unit after 0.5 s lose synchronism or keep
  swinging without settling: they go in and out of the limit to the end of the run, 15 s later (with the active current first the
  angle slips on, 3 turns in the last 5 s). A converter at its limit at any time within the
  last 0.5 s of the run is W296: the run ended during a fault or shortly after it, the
  converter lost synchronism or keeps swinging, or the references ask for more current than the limit. How
  many times a converter has slipped, and when, is counted from the results against a reference angle that
  the user chooses (`openkeito.metrics.pole_slips`, the criterion `pole_slips` of a requirement file;
  [docs/python.md](python.md#response-metrics)); the core does not warn of slips. A run
  that does not reach the limit is the same as one without it, bit for bit.
- **LC filter** (format `"0.13"`). `filter`: `{"type": "lc", "capacitor_susceptance_pu": b_c,
  "damping_resistance_pu": r_d, "grid_side_resistance_pu": r_g, "grid_side_reactance_pu": x_g,
  "voltage_control_proportional_gain_pu": k_p, "voltage_control_integral_gain_per_s": k_i,
  "current_feedforward_gain": F}` (defaults 0.05, 0.5, 0.005, 0.15, 3, 200 and 0.75). The
  reactor of the converter is then the inner reactor of an LC filter: a capacitor of b_c per
  unit (its reactive power at 1 per unit of voltage) from each filter node to the star point,
  behind r_d, and a grid-side reactor r_g + j x_g to the bus. A PI control of the capacitor
  voltage v_c holds it at v* = E∠0 − z_v i (i the grid-side current, z_v the virtual
  impedance, quasi-static): i_ref = k_p (v* − v_c) + k_i ∫(v* − v_c) dt + F i + j b_c v_c,
  limited to `current_limit_pu` with `priority`, and the current control follows it with the
  capacitor voltage fed forward. The powers are those at the bus. The frequency loop takes the
  virtual current of E behind the grid-side reactor and the virtual impedance (that circuit
  solved within the controls at the frequency of θ, `G1.i_d_virtual`, `G1.i_q_virtual`): its
  power `G1.p_virtual` is the measured power in a steady state, and its share of the limit is
  `G1.limit_ratio`. While the reference was beyond the limit at the last grid point the
  integrals of the voltage control are held (whichever way their step points). The defaults
  were chosen by linearization and checked in the time domain: the response to steps of the
  references decays in an island and behind short-circuit ratios of 50 to 1.2, with a droop
  and with machines of H = 2 s, D = 20 and H = 1 s, D = 10, at 50 µs (and at 20 µs in the
  island and behind 50), as for 35 of 105 sets of the gains of the voltage control that were
  swept; most of the others with F = 1 swing behind a strong grid. A filter with other
  constants needs gains of its own (the equations and the sweep are in
  [numerical-method.md](numerical-method.md#lc-filter-and-voltage-control)). The damping
  resistance damps the resonance of the capacitor with the grid-side reactor while the current
  is limited (without it, it rings through the fault). The current of the sources is the column
  `I(G1.source.a)` ... (and `G1.il_d`, `G1.il_q`), the capacitor voltage `U(G1.filter.a)` ...
  (`G1.vc_d`, `G1.vc_q`, and its magnitude `G1.il_magnitude`, which the saturation limits);
  `I(G1.a)` ... stays the current into the bus, and `G1.i_magnitude` is its magnitude. In a
  three-phase fault at the terminals for 150 ms behind a short-circuit ratio of 10 at 0.8 per
  unit the current of the sources stays at the limit (1.115 at most for 1.1 per unit); the
  grid-side current also carries the discharge of the capacitor into the fault (1.34 per unit at
  most), and right after the clearing both overshoot the limit for a moment (with the fault of
  `examples/grid_test/grid_forming_requirements.json`, which leaves 0.2 per unit, behind
  short-circuit ratios of 10 to 1.2: up to 1.21 per unit on the grid side and 1.125 on the
  converter side, 7 to 8 ms after the clearing). In the steady-state initialization the sources
  inject the current of the bus and of the capacitor, and the angle and E come from the capacitor
  voltage, E e^{jθ} = v_c + z_v i (with a virtual impedance as the current limit, + z_l i, below).
- **Current limit by a virtual impedance** (format `"0.13"`, needs `filter`).
  `current_limit_method`: `{"type": "saturation"}` (default) or `{"type": "virtual_impedance",
  "threshold_pu": I_th, "resistance_gain_pu": k, "x_over_r": σ, "filter_time_constant_s": T}`
  (defaults: I_th = max(1, the current of `operating_point`, |S|/V in per unit; 1e-6 of it
  above when it is above 1) from format
  `"0.18"` on, and 1 without an operating point, when that current is at or above
  `current_limit_pu`, and in a model of an older version; the gain with which a fault at the
  terminals settles at `current_limit_pu` for E = 1; 5 and 20 ms). Above the threshold the virtual impedance R = k max(0, |i|_f − I_th),
  X = σ R (|i|_f the magnitude of the grid-side current behind a lag of T) is subtracted from the
  reference of the capacitor voltage, so the converter stays a voltage source behind a larger
  impedance; the saturation at `current_limit_pu` stays behind it. Signals `G1.vi_resistance`,
  `G1.vi_reactance`, and `G1.limit_active` (1 while either limit acts, which W296 reads). In a
  fault at the terminals the current settles at the solution of E = |z_g + z_f + R(I) (1 + jσ)| I
  within 0.1 %; a fault that keeps the current below the threshold runs as with saturation, bit
  for bit. A gain far above the default (for example twice it with T = 5 ms) makes the loop
  of the virtual impedance swing. The virtual circuit of the frequency loop takes z_l at most at
  its value at t = 0 (`G1.vi_resistance_virtual` = min(R, R(0)), `G1.vi_reactance_virtual`):
  0 when the run starts below the threshold, so that run is the one without it bit for bit,
  and during a fault the frequency loop takes the current before the limit as with saturation.
  An operating point above the threshold is then a steady state with the virtual impedance
  acting (W297, W296 at the end): from 1.05 per unit behind a short-circuit ratio of 10 with
  `resistance_gain_pu` 0.1 the powers stay within 2.8e-5 per unit over 5 s, with a droop and
  with a machine. That steady state is unstable when the virtual impedance is steep: with the
  default gain (1.49 per unit, slope d(|z_l| I)/dI = k |1 + jσ| (2I − I_th) of 8.4 per unit at
  I = 1.051) it swings near 100 Hz with T = 20 ms (the lag of |i| with the slope of the
  reactance of z_l through the grid-side inductance; a stiffer voltage control does not remove
  it, σ ≤ 1 damps it) and leaves the operating point within 0.2 s, and with T = 50 ms its
  reactive power drifts away (6e-3 to 9e-3 per unit after 8 s, a slow instability that
  involves the frequency control and stays without the voltage droop); gains up to 0.15 per
  unit (0.2 with 50 ms) stayed behind a ratio of 10. To start below the threshold, raise
  `threshold_pu` above the current of the operating point (and `current_limit_pu` above the
  threshold); a smaller `resistance_gain_pu` also keeps the steady state, but then the saturation holds most
  of the current of a fault. Started above the threshold, the virtual circuit follows the limit
  down but not up: a step of the reference from 1.05 to 0.95 per unit settles at 0.95, one to
  1.08 at 1.055 (gain 0.15, T = 50 ms), since the virtual circuit keeps R(0) while R grows.
- **The default threshold** (format `"0.18"`). Without `threshold_pu` the threshold is the
  current of the operating point when that is above 1 per unit (times 1 + 1e-6, so that the
  current of the steady state, which rounding can put 1e-16 above |S|/V, does not make the
  virtual impedance act in the first row), so the converter starts below it and stays at its
  operating point. That is all the default is for: it does not promise
  that the converter comes back after a fault, which depends on the fault and the grid.
  Behind short-circuit ratios of 10 and 3, with a droop and a machine (H = 2 s, D = 20), at
  (p, `current_limit_pu`) = (1.05, 1.1), (1.05, 1.2), (1.1, 1.2) and (1.15, 1.5), all 16 stay
  within 3e-5 per unit of their powers for 5 s without a warning; with the threshold of 1 of
  format `"0.17"` (W297) 4 of the 16 do and 12 leave the operating point
  (`from_format_0_18_the_default_threshold_keeps_an_operating_point_above_1`). Since the
  default gain is that with which a fault at the terminals settles at the limit, it grows as
  1/(`current_limit_pu` − I_th): with an operating point close to the limit it is steep. The
  default follows the operating point of each run, so in a batch or a sweep that varies the
  operating point the threshold (and the default gain) varies with it; write `threshold_pu`
  to keep it fixed. An operating point at or below 1 per unit has the threshold 1 as before
  (the same run bit for bit). **Raising `version` changes it**: a model of format `"0.17"` or
  older that omits `threshold_pu` has the threshold 1, and the same model set to `"0.18"` (for
  example to use a `phase_domain_line`) has the new default, so a converter whose operating
  point is above 1 per unit then runs differently (no longer W297); write `"threshold_pu": 1`
  to keep the run of the older version.
- **Scaling of the gain of the frequency loop at the limit** (format `"0.18"`).
  `limit_gain_scaling`: `"current_share"` (default) scales the gain of the frequency loop by
  ρ = min(1, `current_limit_pu`/|i_v|), the share of the virtual current that the converter can
  give (`G1.limit_ratio`); `"voltage_reference"` by ρ = min(1, |1 − z_l i|), the magnitude of
  the reference of the capacitor voltage that the virtual impedance of the limit z_l leaves of
  1 per unit at the grid-side current i (`G1.limit_gain`; eq. (25) of [Qoria et al. 2020b],
  the min added so that a leading current does not raise the gain). It needs the virtual
  impedance of `current_limit_method` (E293 with saturation, where ρ would always be 1), acts
  only while that impedance does, and ρ of the last grid point multiplies p_ref − p_v as
  before. The frequency loop still takes the virtual power p_v, the power of the current
  before the limit, where that paper takes the measured power, so the field gives the gain
  of eq. (25) but not the control of that paper. In a fault at the terminals ρ is near
  |z_g + r_f| I: within 3.1e-4 and 4.7e-3 of eq. (25) at the algebraic current behind
  short-circuit ratios of 10 and 1.2 (0.157 and 0.107, where the share of the current is
  0.166 and 0.157; `scaled_by_the_voltage_reference_the_gain_in_a_fault_is_that_of_eq_25`).
- **Damping against the frequency of the grid** (format `"0.13"`). On
  `{"type": "virtual_synchronous_machine", ...}`: `"damping_reference": "pll"` (default
  `"reference"`) damps the frequency against that of the bus voltage from a phase-locked loop
  (`pll_natural_frequency_hz`, default 20, `pll_damping`, default 0.707, as for the
  grid-following converter; signals `G1.pll.theta`, `G1.pll.frequency_hz`, `G1.omega_pll`), and a
  droop k (`droop_gain_pu`, default D) sets the power at another frequency of the grid:
  2H dω/dt = p_ref − p − D (ω − ω_pll) − k (ω − ω_ref). In the steady state p = p_ref −
  k (f − f_ref)/f_rated, whatever D (with `"reference"` it is D in place of k; with k = D the two
  have the same steady state). With k = 0 the power comes back to its reference.
- **Signals.** In per unit: `G1.p`, `G1.q`, `G1.v_magnitude` (from the phase quantities),
  `G1.v_d`, `G1.v_q`, `G1.i_d`, `G1.i_q`, `G1.i_magnitude` (in the frame of θ),
  `G1.p_ref`, `G1.q_ref`, `G1.v_ref`, `G1.omega_ref`, `G1.delta_omega`, `G1.omega`,
  `G1.q_filtered`, `G1.v_droop`, `G1.emf` (E), `G1.i_d_steady`, `G1.i_q_steady` (the
  current of E in the steady state), `G1.i_d_cmd`, `G1.i_q_cmd` (the reference before the
  limit), `G1.limited`, `G1.limit_ratio`, `G1.p_virtual`, `G1.i_ref.d`, `G1.i_ref.q`
  (after the limit), `G1.limit_gain` (with `"limit_gain_scaling": "voltage_reference"`),
  `G1.e.d`, `G1.e.q` (the voltage of the source); `G1.theta` (rad), `G1.frequency_hz`, and
  in volt and ampere `G1.v_a` ..., `G1.i_abc.a` ..., `G1.e_abc.a` .... With `dc_nodes`
  also `G1.v_dc`, `G1.e_max`, `G1.p_dc`, `G1.i_dc`. A block of the model must not have a
  name that starts with `G1.` (E290).
- **Steady-state initialization.** In the phasor solution the converter is the current
  source of its operating point, conj(S/(3V)), as the grid-following converter. At t = 0 its
  angle and internal voltage come from that solution, E e^{jθ} = v + z i with z the reactor
  and the virtual impedance, the frequency deviation is 0 and the integrals of the current
  control are r i: the run starts at the operating point and stays there (within 3.2e-6 per
  unit of the powers at 50 µs behind grids of short-circuit ratio 20, 3 and 1.2, with a
  droop and with a machine). A current of the operating point above the limit is W295 (|S|/V
  at the bus; with an LC filter the saturation acts on the current of the sources, which also
  carries the current of the capacitor). With the current limited by a virtual impedance, a
  current of the operating point above its threshold is W297: the converter starts in a steady
  state with the virtual impedance acting (E e^{jθ} = v_c + (z_v + z_l) i), which is unstable
  when the virtual impedance is steep, as with its default gain (above). From format `"0.18"`
  on the default threshold is at least that current, so only a threshold written below it
  gives W297.
  Without the steady-state initialization (or with `"initialization": "exclude"`) the
  converter starts from rest with E = v_ref at the angle of `operating_point.angle_deg`
  (0 without one), a black start.
- **Sources within a step.** The phase voltages of the source follow their signals within a
  step as sines of the rated frequency through the values at the grid points, not on
  straight lines (the grid-following converter keeps its straight lines). With straight
  lines the stages of 2S-DIRK see their chord, and the powers of the start move by up to
  4.4e-5 per unit at 50 µs instead of 3.2e-6.
- **Weak grids and time step.** [grid_forming.json](../examples/grid_forming.json) runs
  behind a short-circuit ratio of 1.2 at 20, 50 and 100 µs. The controls reach the circuit
  one time step late as for the grid-following converter (W290 for the current control).
- **Cost.** One converter is 75 control blocks (up to 90 with the voltage integral and
  `dc_nodes`); they form one loop of blocks, closed through blocks of one step of delay (the
  limit, its share and the virtual power of the last grid point and the circuit of the
  reference), which a second pass at every grid point confirms (`control_loop_iterations` in
  `summary.json` counts it). In a frequency scan the converter
  is an open circuit.

## Frequency scan

```json
"frequency_scan": {"start_hz": 10, "stop_hz": 2500, "points": 250, "spacing": "log",
                   "nodes": ["b2.a", "b3.a"], "buses": ["b2"]}
```

`openkeito scan model.json --out dir` computes, at each frequency, the impedances of the
network with every source set to zero (voltage sources shorted, current sources open,
three-phase sources reduced to their internal impedance), switches in their initial state,
faults not started and diodes, controlled switches and thyristors off. For `nodes` it gives the self
impedance of each node (`Zmag(n)` in ohm, `Zdeg(n)` in degrees) and the mutual impedance of
each pair (`Zmag(n;m)`: the voltage at n per ampere into m); for `buses` the positive-,
negative- and zero-sequence impedances (`Z1mag(b)`, `Z2mag(b)`, `Z0mag(b)` and angles), the
diagonal of the bus's 3×3 phase impedance matrix transformed to symmetrical components.
Frequencies are `start_hz` to `stop_hz` with `points` values (`"spacing": "linear"` or
`"log"`), or a list `frequencies_hz`. A frequency at which the equations are singular, or
at which rounding errors alone fix their solution (the condition of E208: a lossless
resonance at exactly a scanned frequency, whose admittances cancel to a rounding error), gets
an empty row and warning W193.

The scan knows no controls: converters are open circuits in it. The impedance of a device
with its controls (a converter, its phase-locked loop and current control) is measured in
the time domain by `openkeito.impedance` (Python; [python.md](python.md#impedance-by-perturbation)).

## Nonlinear elements

```json
{"type": "nonlinear_resistor", "name": "MOV1", "nodes": ["n1", "gnd"],
 "characteristic": {"type": "power_law", "reference_voltage_v": 100e3, "max_current_a": 40e3,
   "segments": [{"coefficient_a": 0.01, "exponent": 12, "from_voltage_pu": 0.6},
                {"coefficient_a": 0.0018, "exponent": 30, "from_voltage_pu": 1.1}]}},
{"type": "nonlinear_inductor", "name": "L1", "nodes": ["n2", "gnd"],
 "current_a": [1.0, 3.0, 8.0], "flux_linkage_wb": [0.1, 0.15, 0.2]},
{"type": "transformer", "name": "T1", "windings": [["p1", "gnd"], ["s1", "gnd"]],
 "rated_voltage_kv": [10.0, 1.0], "rated_power_mva": 1.0, "rated_frequency_hz": 50.0,
 "impedance_percent": 6.0, "no_load_current_percent": 0.5,
 "saturation": {"current_pu": [0.006, 0.756], "flux_pu": [1.2, 1.5]}}
```

Format version `"0.5"`. The characteristics are piecewise linear; the segment is found
within every stage of a time step (the stage is solved again until every element is in the
segment of its solution), so there is no delay of a step. The summary counts the additional
solutions (`solver.operating_point_iterations`); segment changes are not events.

- `nonlinear_resistor`: a characteristic i(v), such as a surge arrester. As a table,
  `{"type": "table", "voltage_v": [...], "current_a": [...]}`: voltages strictly increasing,
  currents not decreasing, the point 0 V, 0 A included; with `"symmetric": true` only the
  points of positive voltages are given (the origin is implied and i(−v) = −i(v)). As a
  `power_law`: segments i = `coefficient_a` · (v / `reference_voltage_v`)^`exponent`, each
  from its `from_voltage_pu`; below the first one a straight line through the origin;
  symmetric. It is converted into a table up to `max_current_a` whose voltage at any current
  is within `relative_voltage_tolerance` (default 1e-3) of the power law. Segments that do
  not meet give warning W261 with the voltage at which they would.
- `sparkover_voltage_v` on `nonlinear_resistor` (format `"0.15"`, > 0 V, a peak value): the
  resistor is in series with a spark gap, as in a gapped arrester. The gap is open (no
  current) until |v| reaches the sparkover voltage, sparks over at once (no delay of the
  sparkover and no voltage–time characteristic), and the resistor then follows its
  characteristic until its current comes to zero, where the gap clears; it can spark over
  again later, in either direction. Both are switching events of the component in
  `events.csv`: `close` at the sparkover and `open` at the clearing; a gap that clears and
  at the same instant sparks over the other way has both. With `"switching":
  "interpolated"` they lie within the time step; on the grid they take effect at the grid
  point after the step in which they happened, as a diode's do. Where other elements change at
  the same instant, the gap is decided after them
  ([numerical-method.md](numerical-method.md#gaps-are-decided-last)). While the gap is open the
  component does not connect its nodes (E141 counts it as open). Steady-state
  initialization and frequency scans take the gap open; a steady-state voltage that reaches
  the sparkover voltage gives W262. The gap clears only where the voltage changes sign: a
  voltage that decays to zero without crossing it (the tail of a unipolar surge) keeps it
  conducting, as there is no least arc current. After a sparkover the solver takes a time
  step of backward Euler, and up to eight more while the voltage of the gap still falls by
  more than a third in a step; a gap that reaches that limit is W263
  ([numerical-method.md](numerical-method.md#arresters-with-a-series-gap)).
  Without the field there is no gap and nothing changes.
- `nonlinear_inductor`: points of flux linkage (Wb = V·s, peak) against current, both > 0
  and strictly increasing; the origin is implied and the characteristic is symmetric.
  `initial_flux_linkage_wb` sets the flux at t = 0 (not in a start from the steady state: W242). There is no hysteresis and no remanence.
- `saturation` of `transformer` and `three_phase_transformer`: the same for the magnetizing
  branch, in per unit of the peak rated values of winding 0 (of one unit of a three-phase
  bank): flux on √2·V/(2πf), current on √2·S/V. The first point lies on the unsaturated
  branch: `flux_pu[0] / current_pu[0]` must be the magnetizing reactance that
  `no_load_current_percent` and `no_load_loss_kw` give (E264 tells the value). The slope
  of the last segment is the air-core reactance. A transformer without the field is
  linear, as before.
- Beyond its last point a characteristic continues with its last segment.
- The flux linkage of a nonlinear inductor is the element signal `<name>.flux_wb`
  (`<name>.mag.flux_wb` for a transformer, `<name>.mag.a.flux_wb` etc. for a three-phase
  one). The current and the voltage are recorded as for any component with two nodes.
- Steady-state initialization and frequency scans take the segment through the origin (the
  unsaturated inductance; for a resistor with a dead band, an open circuit). When the steady
  state leaves that segment, warning W260 says by how much: start such a run with
  `"initialization": "none"`.

Examples: `examples/arrester.json`, `examples/gapped_arrester.json` (a series gap that a
surge sparks over and that clears the follow current at its zero),
`examples/saturable_reactor.json` (with a diode) and `examples/transformer_inrush.json`.

Integration methods (`simulation.method`): `2s-dirk` (default; two-stage diagonally
implicit Runge-Kutta, second order, L-stable) and `trapezoidal`. See
[numerical-method.md](numerical-method.md#integration-as-one-stage-formula). Under
`trapezoidal`, the step after t = 0 is taken as two half steps of backward Euler when a
component starts from zero state or t = 0+ needed a widened interval (W222), and also when the
first two steps of the trapezoidal rule from t = 0, tried before the run in a second circuit
built from the model, alternate more than they change in some zone, compared with the voltages and currents there (a
start from rest or from initial values that sets off a mode far faster than the step, or an algebraic quantity; a model with control
DLLs is not tried, and no external controller is called by it)
([numerical-method.md](numerical-method.md#the-step-after-an-action)). Only that zone and what
lines join to it takes the half steps, and the outputs of the model do not matter. A start that the trial
finds consistent runs as before, to the last bit.
Under `trapezoidal` a circuit of index 3 (a capacitor whose voltage contains another algebraic
derivative) grows an alternation from step to step that no step size stops: the run completes
with W225 ([below](#diagnostics)); use `2s-dirk` there.

## Electrolyzer stack

```json
{"type": "electrolyzer_stack", "name": "EL1", "nodes": ["dc", "gnd"],
 "cells_in_series": 600, "electrode_area_m2": 0.68, "reversible_voltage_v": 1.18,
 "ohmic_coefficients": [2.18e-4, -4.25e-7], "overvoltage_coefficients": [0.11793, 0.0, 0.0],
 "current_density_coefficients": [-0.14529, 11.794, 395.68], "temperature_c": 70.0,
 "double_layer_capacitance_f_per_m2": 2.0}
```

A stack of electrolysis cells in series (format `"0.16"`). The cell is given in one of two
forms, which exclude each other: the empirical form of Ulleberg (2003) with the three
coefficient fields below, or, from format `"0.22"`, the physical Tafel form of a PEM cell in
the block `tafel` (below, "The block `tafel`"). Without `tafel`, `ohmic_coefficients`,
`overvoltage_coefficients` and `current_density_coefficients` are all needed; with it, none of
them is allowed (E291 for both, and for a model that has neither or only some of the three).
The voltage of a cell at the
current density j = I/A (I the current of the stack in A, A `electrode_area_m2`, the area of
a cell times the number of cells in parallel) and the temperature T (`temperature_c`, °C)
has in the form of Ulleberg:

u(j) = u_rev + (r1 + r2 T) j + (s1 + s2 T + s3 T²) log10((t1 + t2/T + t3/T²) j + 1),

and the stack of N = `cells_in_series` cells has N u(I/A). The circuit, from `nodes[0]` to
`nodes[1]`, is the ohmic resistance N (r1 + r2 T)/A, the reversible voltage N u_rev and the
overvoltage of activation N s log10(t I/A + 1), with the double layer capacitance
c A/N across the overvoltage when `double_layer_capacitance_f_per_m2` (c) is given. The
overvoltage is solved within every stage as a branch whose current is the unknown: a line
through the operating point that Newton's method moves until it agrees with the curve to
1e-10 of N s (no table; a step that would change the sign of the current stops at zero
first), so the current at a voltage agrees with the equation solved by bisection within
2.9e-11 (three sets of coefficients, two temperatures each, 0.01 to 3 A/cm²). Steps of the
voltage of −15 % and to below N u_rev, with and without the capacitance, and a three-phase
fault on the ac side of a rectifier that pulls the dc voltage from 1098 V to 866 V, take at
most 6 iterations in a stage. Below zero current the overvoltage continues as an odd
function; put a diode in front of a stack whose voltage can fall below N u_rev. In the steady-state initialization the stack is on the dc part: its operating point
is solved (at the power of the operating point of a converter on its nodes). A step of 1 %
of the current jumps the voltage by R_ohm ΔI (2.8e-14 and 3.2e-14 of the closed form for
the alkaline set at 0.3 A/cm² and the PEM set at 2 A/cm²; the capacitance holds the
overvoltage) and the rest rises with the time constant R_act C_dl (9.93 ms for both
against the 10 ms of the linearized circuit, the difference being the curvature of the
overvoltage) to the voltage of the equation at the new current (4.1e-12 and 1.8e-12). The
same stack written as a resistor, a `nonlinear_resistor` of 2000 points, a capacitor and a
dc source gives the same voltage within 5.4e-8 and 6.2e-8 through a step of 30 % of the load
(`crates/openkeito-core/tests/electrolyzer.rs`).

- The signals `<name>.i` (A), `<name>.v` (V), `<name>.p` (W) and `<name>.h2_mol_per_s`
  (the hydrogen made, `faraday_efficiency`·N·I/(2F), F = 96485.33212 C/mol) are control
  blocks of the component, named like those of a converter (a block of the model named
  `<name>.<...>` is E290). With a `temperature_signal` there is also
  `<name>.initial_temperature_c`, the constant `temperature_c` in °C.
- **The temperature as a control signal (format `"0.22"`).** `temperature_signal` names a
  control signal in °C that gives the temperature T of the stack in place of the constant
  `temperature_c`; `minimum_temperature_c` and `maximum_temperature_c` are then required (and
  allowed only then), and the signal is limited to them. The resistance, the reversible
  voltage and the overvoltage of activation follow it: N (r1 + r2 T)/A, N u_rev(T) and
  (N s(T), t(T)/A), with
  u_rev(T) = `reversible_voltage_v` + k (T − `temperature_c`) and k =
  `reversible_voltage_slope_v_per_c` (default 0, in V/°C; Pfennig et al. (2025) use −8.5e-4 for
  water). The signal is read at a grid point and holds over the next time step, as the
  value of a `controlled_resistor` does, so a loop through the stack (`<name>.p`, `<name>.i`
  → a heat balance → the temperature) has a delay of one step; the heat balance itself is
  made of control blocks (`integrator`, `lag`, `expression`, `pi`), not by the component:
  the heat made is `<name>.p` minus N U_tn `<name>.i` (U_tn = ΔH/(2F), 1.48 V), and cooling
  is the user's.
  - Before the controls are first evaluated at t = 0, in the dc solution and in the phasor
    solutions of the steady-state initialization and of the frequency scan, the temperature
    is `temperature_c`. Give the integrator that makes the temperature
    `"initial_value": "<name>.initial_temperature_c"` so that the coefficients do not jump
    at the first grid point (a jump in a run that starts in its steady state is W220).
  - A signal outside the limits is held at the limit, and warning W272 counts the grid points
    at which it was below and above (the component does not limit the temperature to the
    boiling point, which depends on the pressure: choose `maximum_temperature_c` for the stack). NaN and infinity in the signal stop
    the run with E251, as for every signal.
  - A change of the resistance is a switching action without an event, as for the
    `controlled_resistor`: the matrix is factorized again, and under the trapezoidal rule two
    backward-Euler half steps follow. A temperature that changes at every step does that at every
    step (warning [W279](#diagnostics)); pass it through a `sampler` (a period of the order of 0.1 to 1 s, long against the
    time step) so that it changes rarely, at the price of a temperature that is held between the
    samples. A
    signal that equals `temperature_c` gives the same coefficients, the three elements answer
    "unchanged", and the run is the same as without a signal to the last bit
    (`crates/openkeito-core/tests/electrolyzer_temperature.rs`, `crates/openkeito-cli/tests/electrolyzer_temperature.rs`).
    A model without `temperature_signal` does not meet any of this code.
  - The range is checked as a whole (E130, E132): minimum < maximum, minimum above −273.15,
    `temperature_c` within them, and — when t2 or t3 is not 0 — the range without 0 °C (t2/T
    and t3/T² divide by it). r1 + r2 T must stay above 0, s above or equal to 0 (checked at the ends and
    at the vertex of the parabola in T) and t above or equal to 0 (the parabola in 1/T, at its
    ends and vertex) over the whole range, so that the equations are those of a cell at every
    temperature the signal may take. The coefficients of the example turn t negative above
    106.7 °C: a maximum of 110 °C is E130.
- The coefficients come from a fit to measured cells; Ulleberg (2003) gives the method. The
  example uses the values tabulated by Cantisani et al. (arXiv:2311.09882, Table I, from
  Rizwan et al. 2021), which do not state the base of their logarithm: check the base of a
  set of coefficients before use (for a natural logarithm, multiply s1, s2 and s3 by ln 10).
- **PEM cells in the Tafel form.** Papers on PEM cells give the activation overvoltage as
  (R_g T/(nF))·[ln(j/i0,a)/α_a + ln(j/i0,c)/α_c] with a resistance per area r. At one
  temperature this is the form of Ulleberg, exactly for any α_a and α_c: s =
  ln 10·(R_g T/(nF))·(1/α_a + 1/α_c), t = 1/i0,eff with ln i0,eff = (ln i0,a/α_a +
  ln i0,c/α_c)/(1/α_a + 1/α_c), r1 = r. The only difference is the "+1" inside the
  logarithm: the component's cell voltage is higher by s·log10(1 + i0,eff/j), which grows
  with i0,eff and falls with j (at most 1.04 mV from 0.1 A/cm², 9 mV at 0.01 A/cm² for the
  cell below). `openkeito.electrolyzer.tafel_coefficients` returns the fields of that
  mapping at one temperature ([python.md](python.md#electrolyzer-stacks)); every coefficient it
  returns is a constant, so the set holds at its temperature only. Where the temperature moves
  (a `temperature_signal`), use the block `tafel`.
- **The block `tafel` (format `"0.22"`).**

  ```json
  {"type": "electrolyzer_stack", "name": "PEM1", "nodes": ["dc", "gnd"],
   "cells_in_series": 25, "electrode_area_m2": 0.6, "temperature_c": 60.0,
   "reversible_voltage_v": 1.1991225, "reversible_voltage_slope_v_per_c": -8.5e-4,
   "tafel": {
     "electrons": 2,
     "anode":   {"exchange_current_density_a_per_m2": 0.10000001, "charge_transfer_coefficient": 0.5},
     "cathode": {"exchange_current_density_a_per_m2": 2780.0,     "charge_transfer_coefficient": 0.5},
     "membrane_area_resistance_ohm_m2": 1.1101e-5, "membrane_arrhenius_k": 1268.0,
     "other_area_resistance_ohm_m2": 1.0381e-6}}
  ```

  The values of the block are those at `temperature_c` (T0), and the temperature is taken in
  kelvin, T_K = T + 273.15, so a range of temperatures may contain 0 °C (and the stack may
  have `temperature_c` 0): only T_K > 0 is needed. `electrons` n (a whole number ≥ 1);
  `anode` and `cathode` each have `exchange_current_density_a_per_m2` (> 0),
  `charge_transfer_coefficient` (> 0) and an optional `activation_energy_j_per_mol` E_a (≥ 0,
  default 0, a current density that does not depend on the temperature):
  i0(T) = i0(T0)·exp(−E_a/R_g·(1/T_K − 1/T0_K)); `membrane_area_resistance_ohm_m2` r_m (≥ 0),
  with `membrane_arrhenius_k` B (default 0; a finite number in kelvin):
  r_m(T) = r_m(T0)·exp(B·(1/T_K − 1/T0_K)); `other_area_resistance_ohm_m2` r_o (≥ 0, default 0, of
  the plates and collectors, independent of the temperature). r_m + r_o must be > 0. The
  stack of N cells has the coefficients of the circuit

  - E = N·u_rev(T), with u_rev(T) = `reversible_voltage_v` + k·(T − T0) and k =
    `reversible_voltage_slope_v_per_c` (a field of both forms);
  - R = N·(r_m(T) + r_o)/A;
  - a = N·ln 10·(R_g T_K/(nF))·(1/α_a + 1/α_c) and b = 1/(i0,eff(T)·A), with ln i0,eff =
    (ln i0,a(T)/α_a + ln i0,c(T)/α_c)/(1/α_a + 1/α_c),

  and the overvoltage `a·log10(b|I| + 1)`: the "+1" is kept (it is defined at I = 0, odd below it,
  and the solver's branch is the same as for the form of Ulleberg), and the sum of
  the two Butler–Volmer terms (an inverse hyperbolic sine) is not used: below about
  0.01 A/cm² the cell voltage is higher than the Tafel form by s·log10(1 + i0,eff/j). R_g =
  8.314462618 J/(mol K) and F = 96485.33212 C/mol (CODATA 2018), the values of
  `tafel_coefficients`. The same function gives the coefficients at the temperature of a
  `temperature_signal`, so a signal that equals `temperature_c` gives the very same files as no
  signal (`crates/openkeito-cli/tests/electrolyzer_temperature.rs`). At `temperature_c` the
  numbers are those of `tafel_coefficients` (`python/tests/test_electrolyzer.py`).

  The cell of Pfennig et al. (2025, Tables 2 and 6, a plate and a current collector per cell:
  25 cells of 6000 cm², i0,a = 1.0000001e-5 and i0,c = 0.278 A/cm², α = 0.5, a membrane of
  178 µm with the conductivity of Springer et al. at λ = 22, plates and collectors of 12 mm at
  133.3 S/cm and 2 mm at 145 S/cm, u_rev = 1.229 − 8.5e-4 (T_K − 298) V) is the example: at
  60 °C and 2.4374 A/cm² its equations give 1.91342 V a cell where the paper's table has
  1.91830 V, and the component 1.91346 V (the "+1" adds 0.04 mV; [tutorial 2](tutorial/02-electrolyzer-plant.md)
  counts 26/25 plates and 2 collectors per cell and gets 1.91770 V). From 20 to 90 °C the
  component equals the equations plus s·log10(1 + i0,eff/j) within 1e-12, and at 3 A/cm² it
  is 2.5 mV above and 7.3, 6.3 and 7.9 mV below the values read off the paper's figure 8 at 0,
  30, 60 and 90 °C (a reading good to about 10 mV; `python/tests/test_electrolyzer.py`). The
  solver agrees with the current of the equation at a voltage within 9.2e-12 (−10 to 90 °C, two sets, one with activation
  energies) and a step of the signal from 20 to 80 °C within 7.2e-13, with both methods
  (`crates/openkeito-core/tests/electrolyzer_tafel.rs`). A fit of the form of Ulleberg over a
  range of temperatures cannot do this: the resistance of the Arrhenius membrane is not linear
  in T, and the cell voltage is off by up to 9.7 mV over 40 to 80 °C and 37 mV over 20 to 90 °C
  ([ADR 0005](adr/0005-pem-electrolyzer-in-physical-tafel-form.md)).
- **The double-layer capacitance** sets only how fast the overvoltage follows the current;
  the steady state does not depend on it. The time constant is c·s/(ln 10·(j + 1/t)), the
  same for any N and A and inversely proportional to j + 1/t. The examples use 2 F/m², with
  which it is a few to a hundred microseconds (5.7 µs for the PEM set at 2 A/cm², 113 µs at
  0.1 A/cm²). The dynamic model of
  a PEM stack of 3 cells of 50 cm² of Guilbert and Vitale (2019), identified between 0.04
  and 0.16 A/cm², gives 3 × 37.26 F / 50 cm² = 22 356 F/m² (64 ms for the PEM set at
  2 A/cm²); it includes effects slower than the double layer and is an upper end, not a
  value of the double layer itself. Either is an assumption: where a result depends on it,
  show both.
- `openkeito.electrolyzer` (Python) gives the voltage, the current and the power of the
  stack in the steady state, and the dc voltages at given powers as the points of a
  `piecewise_linear` block that turns a power reference into a dc voltage reference
  ([python.md](python.md#electrolyzer-stacks)).

Examples: `examples/electrolyzer.json` (a stack behind a rectifier, started in its steady
state without excluded components) and `examples/electrolyzer_thermal.json` (a PEM stack in the
form `tafel` whose temperature is the signal of a heat balance made of control blocks, passed
through a `sampler`; [tutorial 3](tutorial/03-electrolyzer-thermal.md)).

Guilbert, D., Vitale, G. (2019). Dynamic emulation of a PEM electrolyzer by time constant
based exponential model. *Energies* 12(4), 750.

Pfennig, M., Schiffer, B., Clees, T. (2025). Thermodynamical and electrochemical model of a
PEM electrolyzer plant in the megawatt range with a literature analysis of the fitting
parameters. *Int. J. Hydrogen Energy* 104, 567–583.

Ulleberg, Ø. (2003). Modeling of advanced alkaline electrolyzers: a system simulation
approach. *Int. J. Hydrogen Energy* 28(1), 21–33.

## Synchronous machines

```json
{"type": "synchronous_machine", "name": "G1", "bus": "b1",
 "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
 "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.30, "xq_transient_pu": 0.65,
 "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.003,
 "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0, "tq0_subtransient_s": 0.07,
 "inertia_h_s": 3.5, "damping_pu": 0.0,
 "field_voltage_signal": "efd", "mechanical_torque_signal": "tm",
 "operating_point": {"active_power_mw": 450.0, "reactive_power_mvar": 150.0, "voltage_pu": 1.0, "angle_deg": 0.0}}
```

Format version `"0.5"`. Park's model in the dq axes of the rotor: the field and one damper
winding on the d axis, two damper windings on the q axis (IEEE Std 1110 model 2.2), or one
when `xq_transient_pu` and `tq0_transient_s` are omitted (model 2.1, a salient-pole
machine), with the swing equation 2H dω/dt = T_m − T_e − D(ω − 1).

- Parameters are the standard ones in per unit of `rated_power_mva` and `rated_voltage_kv`,
  unsaturated, with open-circuit time constants in seconds (from short-circuit values:
  Td0′ = Td′·Xd/Xd′, Td0″ = Td″·Xd′/Xd″). Each reactance must be smaller than the one before:
  Xd > Xd′ > Xd″ > Xl > 0 and the same on the q axis (E280); Td0′ > Td0″ > 0 (E281). Xd″ and
  Xq″ may differ. Magnetic saturation is given by `saturation` (format `"0.20"`,
  [below](#magnetic-saturation)); without it the machine is unsaturated.
- `neutral` is the star point of the stator: `{"type": "grounded"}` (default; with
  `resistance_ohm` and `inductance_h` through an impedance) or `{"type": "ungrounded"}`. The
  zero sequence has `x0_pu` (default `xl_pu`).
- Inputs: `field_voltage_signal` (Efd; 1 pu gives rated voltage at no load) and
  `mechanical_torque_signal` (T_m on the rated power, positive for a generator). The machine
  follows them one time step late, as a controlled source. Without a signal the input keeps
  its value at t = 0.
- The machine starts from `operating_point`: the powers it delivers to the bus and its
  terminal voltage, as a power flow gives them (default: no load at rated voltage). With
  `"initialization": "steady_state"` the phasor solution takes the machine as a source behind
  Ra + j(Xd″ + Xq″)/2 that gives this operating point; the rotor angle, the fluxes, the field
  voltage and the torque then follow from the solved terminal voltage and current, so the
  run starts in a steady state even when the circuit is not exactly that of the power flow.
  An unbalanced phasor solution at the terminals is a warning (W280). With `"none"` the
  machine starts with the fluxes and currents of `operating_point` at rated speed. With
  `"initialization": "operating_point"` on the machine (format `"0.19"`) the rotor, the field
  voltage and the torque start from `operating_point` and only the stator currents from the
  phasor solution ([partial initialization](#partial-initialization)).
- Currents `I(G1.a)` etc. flow from the bus into the machine, as those of a
  `three_phase_source`. The signals `G1.<signal>`, read by a `measurement` of a
  `component_signal`, use the generator convention: `speed_pu`, `angle_rad` (the q axis
  against cos(ω0 t): the power-flow angle of the internal voltage), `electrical_torque_pu`,
  `active_power_pu`, `reactive_power_pu`, `terminal_voltage_pu`, `vd_pu`, `vq_pu`, `id_pu`,
  `iq_pu`, `field_current_pu`, `field_voltage_pu`, `mechanical_torque_pu`, and
  `initial_field_voltage_pu` and `initial_mechanical_torque_pu`, the inputs that hold the
  initial operating point.
- An excitation system and a governor are control blocks. `openkeito.dynamics` (Python)
  writes those of standard models (TGOV1, IEEEG1, a hydro turbine, SEXS, ST1A, AC1C, PSS1A;
  [python.md](python.md#machine-controls)). Their references are
  `initial_value` blocks, so that the controls hold the operating point the machine starts
  from: `examples/machine_avr_governor.json` has a static exciter (a lag with gain and
  ceiling, Vref = Vt + Efd0/KA at t = 0) and a governor with droop and a turbine lag
  (Pref = Tm0), and a load step; `examples/synchronous_machine.json` is a machine against an
  infinite bus with a fault.
- To the circuit the machine is a voltage behind its subtransient reactance: a constant
  conductance, and a source that is iterated within every stage of a step until the machine
  equations and the circuit agree (speed voltages, rotor angle and the difference of Xd″ and
  Xq″ are not one step late). The run summary counts the further solutions
  (`operating_point_iterations`): about one per stage during a fault, none in a steady state.

### Shaft of several masses

```json
"shaft": {
  "masses": [
    {"name": "HP",  "inertia_h_s": 0.092897, "torque_share": 0.30},
    {"name": "IP",  "inertia_h_s": 0.155589, "torque_share": 0.26},
    {"name": "LPA", "inertia_h_s": 0.858670, "torque_share": 0.22},
    {"name": "LPB", "inertia_h_s": 0.884215, "torque_share": 0.22},
    {"name": "GEN"},
    {"name": "EXC", "inertia_h_s": 0.0342165}
  ],
  "stiffness_pu_per_electrical_rad": [19.303, 34.929, 52.038, 70.858, 2.822],
  "mutual_damping_pu": [0, 0, 0, 0, 0]
}
```

Format version `"0.20"`. The field `shaft` of a `synchronous_machine` replaces the rigid rotor
by 2 to 8 masses joined by torsional springs, in the order along the shaft (the turbine
sections, the generator rotor, the exciter). Without it the machine is the rigid one, to the
bit. Mass i moves by

2H_i dω_i/dt = s_i T_m + T_(i−1) − T_i − D_i (ω_i − 1) [− T_e on the generator mass],
dθ_i/dt = ω0 (ω_i − 1),

where section k between masses k and k + 1 carries T_k = K_k (θ_k − θ_(k+1)) + Dm_k (ω_k − ω_(k+1))
from mass k to mass k + 1, and the angles θ are electrical radians.

- Exactly one mass has no `inertia_h_s`: the generator rotor. Its inertia is `inertia_h_s` of
  the machine and its self damping `damping_pu` of the machine, and `speed_pu` and
  `angle_rad` are its own. Every other mass has `inertia_h_s` (> 0, on `rated_power_mva`; a
  table of M = 2H gives twice it), `torque_share` (the part s_i of the mechanical torque on
  it, ≥ 0, default 0; the parts of all masses add up to 1 within 1e-9) and `damping_pu` (self
  damping on the speed deviation, ≥ 0, default 0).
- `stiffness_pu_per_electrical_rad` has one value per section (one fewer than the masses), in
  per unit torque per electrical radian (> 0; a value per mechanical radian is divided by the
  number of pole pairs); `mutual_damping_pu` the same (≥ 0, default 0). Anything else is E283.
- The run starts with every mass at rated speed and the shaft twisted by the torques it
  carries: section k carries T_m (s_1 + … + s_k), less T_e beyond the generator. This holds
  for the steady-state initialization, for `"initialization": "operating_point"` and for
  `"none"`. `initial_mechanical_torque_pu` is the torque of the whole shaft. The phasor
  solutions of the steady state and of a frequency scan see the machine as before (Ra + jX);
  the shaft is inside the machine and does not change how a divided circuit is solved.
- Signals: `shaft_speed_<k>_pu` and `shaft_angle_<k>_rad` of mass k (k = 1 to the number of
  masses, in the order of `masses`), and `shaft_torque_<k>_pu`, the torque that section k
  carries from mass k to mass k + 1. A signal of a mass or a section that the shaft does not
  have is E244. A machine without `shaft` offers its 15 signals as before. A governor reads
  `speed_pu`, the speed of the generator mass.
- The torsional natural frequencies are f = √(ω0 λ)/2π for the eigenvalues λ of (2H)⁻¹K
  without the mode of the rigid shaft (`openkeito_model::Shaft::natural_frequencies_hz`). The
  trapezoidal rule shortens a frequency by (2/h) atan(ωh/2), about (ωh)²/12; warning W281 is
  given when the highest one times `time_step_s` exceeds 0.02 (a shortening of 0.13 %).
- `examples/torsional_shaft.json` is the six-mass shaft of the first benchmark of
  subsynchronous resonance (the values above) through a line fault.

### Magnetic saturation

```json
"saturation": {
  "open_circuit_curve": [[0.832058, 0.832058], [0.851141, 0.85], [0.916366, 0.9], [0.999319, 0.95],
                         [1.1, 1.0], [1.218408, 1.05], [1.354545, 1.1], [1.508408, 1.15], [1.68, 1.2]],
  "q_axis": "same"
}
```

Format version `"0.20"`. The field `saturation` of a `synchronous_machine` multiplies the
magnetizing inductances L_ad (and with `"q_axis": "same"` also L_aq) by the saturation factor
Ks of the air-gap flux ψ_at = |ψ_ad + jψ_aq|, the flux behind `xl_pu`. Without it the machine
is the unsaturated one, to the bit.

- `open_circuit_curve`: points `[field current, terminal voltage]` of the open-circuit curve at
  rated speed, in per unit (the field current of `field_current_pu`: 1 gives 1 pu on the
  air-gap line), in increasing voltage, at least two. The first point lies on the air-gap line
  (field current = voltage within 1e-9; below it the machine is unsaturated). With
  ψ_I = field current − voltage at a point, Ks = V/(V + ψ_I) = 1/(1 + r), r = ψ_I/V.
- Between the points r is joined by a monotone cubic through them (the slopes of Fritsch and
  Butland: the weighted harmonic mean of the neighbouring secants, 0 at the first point and the
  last secant at the last), so that Ks and its slope are continuous; beyond the last point ψ_I
  goes on as the straight line of the slope of the cubic there. A curve whose ψ_I or ψ_I/V
  decreases from a point to the next is E284: Ks would then increase with the flux (the cubic of
  points of r that do not decrease does not decrease between them). So is a curve without
  `q_axis`, with fewer than two points, with voltages that do not increase or with the first
  point off the air-gap line. Between the points the curve of the machine is that cubic, not the
  straight lines between them nor the curve the points were taken from. A coarse table taken
  from a program that joins its points by straight lines can therefore change the field current
  and what follows from it by about 2 %; give the curve at fine points to come close to it.
- `q_axis`: `"same"` for a round rotor (L_aq saturates with L_ad, with the Ks of the air-gap
  flux) or `"none"` (L_aq unsaturated: a salient-pole machine). Required.
- `openkeito.dynamics.saturation_curve` (Python) makes the points of a curve given by its two
  saturation factors S(1.0) and S(1.2), or by Asat, Bsat and ψ_T1 (Kundur's form; the book is
  not checked); `saturation_factor` gives Ks of a curve. The curve above is
  `saturation_curve(s10=0.1, s12=0.4)` up to 1.2, rounded to six digits.
- The run starts in the steady state of the saturated machine: with the phasor solution, with
  `"initialization": "operating_point"` and with `"none"`. `initial_field_voltage_pu` and the
  field current are those of the saturated machine (Efd = I_fd in a steady state, on the
  unsaturated base: 1 pu gives rated voltage at no load on the air-gap line).
  `openkeito.transition.machine_inputs` gives the same Efd. The phasor solutions of the steady
  state and of a frequency scan see the machine as before (Ra + j(Xd″ + Xq″)/2): the
  saturation is inside the machine and does not change how a divided circuit is solved.
- Warning W282 after a run whose air-gap flux exceeded 1.2 times the voltage of the last point
  (the machine and its largest air-gap flux): there the curve is the straight line beyond the
  last point; give points up to the flux the run reaches.
- `examples/torsional_shaft.json` has this saturation, with the field current recorded.

## Induction machines

```json
{"type": "induction_machine", "name": "M1", "bus": "b1",
 "rated_power_mva": 0.5, "rated_voltage_kv": 0.4, "frequency_hz": 50.0,
 "rs_pu": 0.03, "xls_pu": 0.1, "xm_pu": 3.0, "rr_pu": 0.025, "xlr_pu": 0.1,
 "inertia_h_s": 0.5,
 "load_torque": {"constant_pu": 0.0, "linear_pu": 0.0, "quadratic_pu": 0.78}}
```

Format version `"0.20"`. A squirrel-cage induction machine in the dq axes of its rotor: the
stator and one short-circuited rotor winding on each axis, with constant parameters (the
fifth-order model; Krause et al., *Analysis of Electric Machinery and Drive Systems*, 3rd ed.,
2013, chapter 6: the book itself is not checked). There is no double cage, no saturation and no
skin effect. In the motor convention, with the speed ω in per unit and the slip s = 1 − ω,

2H dω/dt = T_e − T_load(ω).

- The parameters are those of the equivalent circuit, in per unit of `rated_power_mva` and
  `rated_voltage_kv`: `rs_pu` (≥ 0), `xls_pu`, `xm_pu`, `rr_pu` and `xlr_pu` (> 0, the rotor
  referred to the stator), and `inertia_h_s` (> 0: the machine and its load; a locked rotor is
  a large H such as 1e6). A value out of range is E130. The values of the example are chosen
  for it (breakdown torque 2.06 pu at slip 0.126 at 1 pu); they are not those of a machine of a
  publication.
- The load torque is either `load_torque`, the polynomial T_load = `constant_pu` +
  `linear_pu`·ω + `quadratic_pu`·ω² (a friction is `linear_pu`, a fan or a pump
  `quadratic_pu`; the machine has no `damping_pu`), or `load_torque_signal`, a control signal
  in per unit, positive against the rotation of a motor; not both (E330). Without either the
  machine runs at no load. The polynomial is solved together with the speed within each stage
  (the swing equation with it is a quadratic in ω); the signal acts one time step late, as the
  mechanical torque of a synchronous machine. A negative load torque drives the machine: it
  runs above synchronous speed as a generator.
- `neutral` is `{"type": "ungrounded"}` by default (a motor in star or in delta: no
  zero-sequence current) or `{"type": "grounded"}` with `resistance_ohm` and `inductance_h`
  (zero-sequence impedance rs + 3R + j(xls + 3ωL)). An ungrounded machine behind an open breaker
  leaves nodes that nothing holds (E143): ground its neutral, give the breaker an
  `off_resistance_ohm`, or let it start closed.
- Currents `I(M1.a)` etc. flow from the bus into the machine, as those of a
  `synchronous_machine`: a motor has currents along its voltages. The signals `M1.<signal>`
  use the motor convention: `speed_pu`, `slip`, `electrical_torque_pu`, `load_torque_pu`,
  `active_power_pu` and `reactive_power_pu` (taken from the bus, on `rated_power_mva`),
  `terminal_voltage_pu` (the amplitude of the positive sequence), `stator_current_pu` (the
  amplitude of the stator current) and `initial_load_torque_pu`, the load torque at t = 0.
- With `"initialization": "steady_state"` the run starts in the steady state of the machine
  at the slip where T_e(s) = T_load(1 − s) at the terminal voltage of the phasor solution. In
  the phasor solution the machine is the voltage E behind rs + jx′, x′ = xls + xm·xlr/(xm + xlr)
  (the matrix of the solution does not change); E follows from the slip by the equivalent
  circuit and the slip from the terminal voltage by the torque-slip curve of the Thévenin
  equivalent of the machine at its terminals, on its stable part (between the slips of the
  largest torque as a motor and as a generator). The phasor solution is repeated until E
  changes by less than 1e-13 per unit; `initialization.phasor_solutions` in the summary counts
  the solutions (2 against an infinite bus, 3 behind an impedance, 48 for four machines on one
  impedance in the tests). A load torque beyond the largest torque that the network lets the
  machine bring has no steady state: E331 names the machine, its voltage at the largest
  torque and the range of torques it can carry.
  With `load_torque_signal` the steady state is at `initial_slip`, and the signal starts
  from the electrical torque there (`initial_load_torque_pu`).
- With `"initialization": "none"`, with the machine excluded from the steady state
  (`"initialization": "exclude"` on it) or with no voltage at its terminals in the steady state
  (W330), the machine starts at `initial_slip` (default 0; 1 is standstill) without flux. No
  voltage means that the network at the terminals cannot drive a tenth of the no-load current
  of the machine, |1/Z(0)|, into a short circuit there (or a voltage below 1e-6 pu). Behind an
  open breaker with `off_resistance_ohm` that is the case when the resistance exceeds about
  10·|Z(0)|·V²/S, ten times |Z(0)| in ohm (V the rated voltage in kV, S the rated power in
  MVA): for the machine of the tests (|Z(0)| = 3.10 pu, 0.5 MVA) 9.9 Ω at 0.4 kV and 675 Ω at
  3.3 kV (1e3 to 1e9 Ω tested, with and without load), for the same machine of 0.2 MVA at
  3.3 kV 1.7 kΩ. There the machine starts at rest with W330. With a smaller resistance the
  network can magnetize the machine: it has a steady state, at no load near synchronous speed,
  and under a load that the leakage cannot carry E331. A large value such as 1e6 Ω, or a
  grounded neutral, leaves no doubt. It
  does not accept `"zero_state"` or `"operating_point"` (E185). The machine does not take its
  operating point from a power flow: the slip of the steady state follows from the load torque.
- To the circuit the machine is a voltage behind rs + jx′, a constant conductance, and its
  source is iterated within each stage as that of a synchronous machine (the machine is one: a
  rotor of one winding per axis and no field voltage). A frequency scan sees rs + jx′ at each
  frequency; a divided circuit, a time step split by switching and the threads are as for a
  synchronous machine.
- Warning W331 after a run in which the speed fell below −0.01 pu (the time of the first such
  grid point): the rotor turned backwards, as under a load torque larger than the starting
  torque. Switched on at standstill, the pulsating torque of the first periods turns the rotor
  slightly backwards before it accelerates (to −6.4e-5, −3.7e-4 and −1.2e-3 pu under a constant
  load of 5, 20 and 50 % of the starting torque in the tests); that is not reported.
- `examples/induction_motor_start.json` starts a motor of 0.5 MVA from rest on a weak bus
  with a fan load given by a control signal, steps the load and applies a voltage dip.

## Diagnostics

Every error and warning has a `code`, the `path` of the place in the model
(`components[1].resistance_ohm`, or `line 14 column 4` where the text cannot be read), a
`message` and a `hint` that says what to change. What `validate` reports, `run` and `scan`
report too; what only a run can find comes from the run. Codes that start with E are
errors, with W warnings.

| Codes | Found by | About |
|---|---|---|
| E001 | reading | the text is not a model: JSON syntax, duplicate keys, an unknown field or value, a missing field, a number without its exponent letter. The hint is made from the text itself: `Write "capacitance_f" in place of "capacitance"`, `Write 4.7e-9, not 4.7-9`; `path` points at `"line X column Y"` (both from 1, counted in the text after a byte order mark: lines end at `\n`, and the column counts UTF-8 bytes, not characters, so `é` is 2 columns, `電` 3 and `😀` 4; the `\r` of a CRLF line end is the last byte of its line; the E001 of batch files and schedules counts the same way), and `json_path` (when valid JSON syntax) at the JSON path such as `components[1]`. Syntax errors stop at the first error; duplicate keys (the first 100 of them) and per-section / per-component schema errors are reported together. A misspelled field whose hint names the field meant is one error: that field is not also reported missing (`"resistance"` for `"resistance_ohm"` gives the unknown field alone; an unknown field like no field of the object, such as `"zzz"`, leaves a required field missing, and both are reported) |
| E100–E102 | validation | `format` and `version`; a model that uses what its version does not have |
| E110, E111, E113, W112, W114 | validation | `time_step_s`, `end_time_s`, the number of steps and of recorded rows |
| E120–E126 | validation | names of components, nodes and buses; the ends of a component of N conductors (E126: both `buses` and `nodes`, neither, or ends of different lengths or of more than 12 nodes) |
| E130–E138 | validation | values of components (and of the `hold_angle_minimum_pu` of a `pll`, which is 0 or more and below 1): not finite or out of range, orders of times and values, matrices that are not symmetric or positive definite, vector groups, phases of a fault |
| E139 | validation | a coupled branch whose resistances and inductances differ by too many orders of magnitude between the sequences to be solved, checked for every stage coefficient that the run uses |
| E140–E145, W142–W145 | validation | topology: no reference, nodes not connected to `gnd`, loops of ideal branches, nodes whose voltage nothing holds (now, or later in the run: W142 and W143 follow the times of the switches and faults, and for a `switch` or `three_phase_switch` with a `command` the state that the command can lead to, "if its command opens/closes it"); gains of dependent sources that make the equations singular (E144), equations with dependent sources that are singular for any gains (E145: a loop of a `vcvs` output and a sense port whose measured current does not change the voltage that the `vcvs` measures, a node that only current sources and control ports reach), a loop of outputs and sense ports whose current only the gains determine (W144: the transresistance of a `ccvs`, or a measured current that changes the voltage that the `vcvs` of the loop measures); a part of the circuit that reaches gnd only through capacitances, with a conductance within it at least 1e9 times C / `time_step_s` (W145: a floating secondary winding with stray capacitances; the run solves the balance of its charge in place of one node equation and refines the solutions of the part that holds it, [numerical-method.md](numerical-method.md#floating-parts)) |
| E150–E155 | validation | outputs: nodes, components and buses that do not exist, quantities that are not defined, an output listed twice |
| E160 | validation | a model without components |
| E170–E173 | validation | controls: a signal that does not exist, a loop without a state, inputs and signs, a measurement that names no column |
| E180–E185, W183–W188, W242 | validation | steady-state initialization: sources that are not sines of one frequency (or, from `"0.16"`, dc sources), components without a phasor, excluding all components or disconnecting/ungrounding the steady-state subcircuit (E183); a component without a dc model on the dc part (E184, `"0.16"`); `"zero_state"` or `"operating_point"` on a component that does not accept it (E185, `"0.19"`); controls start on their own (W183); no sine source (W184); series component excluded from the phasor solution (W185); a nonlinear resistor on the dc part together with a sine source (W186); initial values that the steady state replaces (W242); the current of a component of zero state finds only inductances at t = 0 (W187, `"0.19"`); the voltage of a capacitance of zero state steps at t = 0 on a closed path of ideal branches (capacitances, voltage sources, closed switches) with a branch that holds a voltage, under 2S-DIRK (W188, `"0.19"`) |
| E190, E191, E194, W192, W193 | validation, scan | the frequency scan. W192 (diodes, controlled switches and thyristors are taken as off) is reported by `validate`, `run` and `scan` alike for a model that has a `frequency_scan` and such components; W193 names the frequencies at which the network is singular, or at which rounding errors alone fix its solution (E208's condition) |
| E200–E208 | run | the equations are singular (E200; E203 for the phasor solution), a value is not finite (E201), the diode states or the operating points did not settle (E202, E205), a component cannot be solved (E204), the dc solution of the steady state failed: singular, or its operating points (segments, diodes, the power of the dc side of a converter) did not settle, also not when the powers of the converters were raised from 0 (E206); the currents of voltage-dependent loads did not settle in the phasor solution (E207); the equations can be solved, but rounding errors alone fix their solution (E208, below) |
| E210 | run | writing the result failed |
| W220–W229 | run | the waveforms left the steady state (W220); a switch still waits for a current zero at the end (W221); `t = 0+` was solved over a widened interval `ε` because the default `1e-6·time_step_s` was singular, or its second solution was; the row of t = 0 then holds the values `ε` after the start, not those at 0+ (W222); output columns whose values were still growing fast at the end of the run (W223: doubling from twentieth to twentieth of the rows over the last five, the last twentieth above 1e3 times the first twentieth in which the column is not 0, and the column not 0 in at least three of the five, so that a step or a straight line that starts from 0 late in the run is not reported; a divergence of a column that is exactly 0 until the last tenth of the run is therefore not reported either, and a longer run shows it; the run still completes); a factorization whose componentwise condition could not be bounded away from the limit of E208 within the iterations of its examination, so that it is neither shown unique nor shown not unique (W224: the run, the dc or phasor solution of the steady state, or the scan completes with the solution it has); under the trapezoidal rule, the alternation from step to step of the derivative of a capacitance or an inductance was growing at the end of the run (W225: a circuit of index 3; the run still completes); the voltages at an instant of switching could be computed only by sums of node equations, and by these no open gap or blocking thyristor turns on, or the run went on after another failure (W226: the run still completes, but compare its results before you rely on them, below); the dc solution of the start left nonlinear resistors at a breakpoint after 50 tries of the flatter segment, so they can start there although the steady state lies elsewhere (W227, [ADR 0050](adr/0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md)); the dc solution of the steady state was found only by the second search, which raises the powers of the converters from 0 (W228: look whether it is the state you mean and whether it stays, as the inductances of the dc side are not looked at); the dc solution of the start holds nonlinear resistors at a breakpoint by the steeper segment although the equations, solved with twice the precision, put them on the other side, and no segments that agree were found, or none were looked for beside a dependent source (W229: voltages at t = 0 can be wrong; make the resistances to gnd smaller, [ADR 0061](adr/0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md)) |
| E230, E231, W230, W231, W235 | validation | `bergeron_line`: travel time below the time step, resistance that couples the modes or exceeds the characteristic impedance (W230 also for a `coupled_rl` with `artificial_line: true` when R_k > L_k / h); E230 also for a mode of a `frequency_dependent_line` and a group of a `phase_domain_line`; a travel time below two time steps, read by a straight line (W235, all three lines) |
| E233, W232–W234 | validation | `frequency_dependent_line`: poles and residues that do not fit together or a pole outside the left half plane, a transformation that is not invertible, one mode per conductor, a conductance that is not positive at a stage coefficient of the run or between them (E233); a recorded error of the fit above 1e-3 (W232); fitted functions that fail a necessary condition of passivity, Re Yc > 0 or |A| ≤ 1 (W233); poles of Yc faster than 2/`time_step_s` under the trapezoidal rule (W234) |
| E232 | validation | a matrix of a component of N conductors that is not N×N (3×3 for `buses`), or sequence values for N ≠ 3 |
| E234, W236–W239 | validation | `phase_domain_line`: matrices of the wrong size, not finite or not symmetric, poles and residues that do not fit together, a pole outside the left half plane, no group, a conductance that is not positive definite at a stage coefficient of the run or between them (E234); a recorded fit outside the rule of the fit (W236); fitted functions whose two-port is not passive (W237); poles of Yc or of the correction faster than 2/`time_step_s` under the trapezoidal rule (W238); a residue of the propagation function above 10 times its pole (W239) |
| E240–E244, W240, W241 | validation | control blocks and controlled sources: names of signals, transfer functions, time series, `table` waveforms, lookup tables (`piecewise_linear`, `table_2d`), `expression` blocks (E243: syntax errors, chained comparisons, undefined variables or functions, wrong argument counts, variable conflicts), signals that a component offers (E244); a controlled source without `steady_state` (W240); a `positive_sequence` whose quarter period holds fewer than 10 time steps (W241) |
| E250–E252 | run | a loop of control blocks did not settle; a control signal is not finite; a controller callback failed or returned a non-finite value |
| E260–E264, W260–W263 | validation, run | nonlinear characteristics and saturation; a steady-state voltage that reaches the sparkover voltage of a gap (W262); a gap whose voltage still fell fast when the backward-Euler steps after its sparkover reached their limit (W263) |
| E270 | validation | a `switch` or `three_phase_switch` with both a `command` signal and `close_time_s` or `open_time_s` |
| W270–W279 | run; validation (W273) | more switching instants within a step than are placed; default resistances of diodes, controlled switches and thyristors that block more than one device does; the signal of a `controlled_resistor`, `controlled_inductor` or `controlled_capacitor`, or the `temperature_signal` of an `electrolyzer_stack`, outside its limits (W272); a delay shorter than 10 time steps counted from grid points although it starts within a step (W273): with `interpolated`, a `timer` with `count_from` `"grid"` whose input changes within steps (it follows a carrier, a sine, a ramp, a time series, a `step` between grid points or the angle of a `pll` through blocks that follow their inputs within the step), and with `grid`, the `dead_time_s` of a `two_level_bridge` that is not a whole number of steps; a diode or fired thyristor held blocking at 10 grid points in a row by the rounding part of its voltage threshold alone, its forward voltage above 1e-6 of the largest voltage but not above the rounding of the potentials of its terminals (1e-14 times the condition estimate times the potential, or the measured rounding where that is smaller) (W274: a part of the circuit held to gnd only by small capacitances, [numerical-method.md](numerical-method.md#diode-states)), and a gap that this part alone held open beyond its sparkover voltage, or conducting after its voltage changed its sign (W274 too; a run without W274 is not thereby right, [numerical-method.md](numerical-method.md#where-the-rounding-part-alone-holds-a-state)); an oscillation, set off by a switching action, that the short parts of a step damped instead of following it (W275, [numerical-method.md](numerical-method.md#overshoots-into-a-one-way-element)); switching commands beside a part of a step that an ill-conditioned matrix does not allow to be solved as it is, whose effect can come late (W276); under the trapezoidal rule, a current C dv/dt or a voltage L di/dt that alternates from step to step and goes on doing so (W277, below); with `interpolated`, thyristors that a reversal of their current for less than 5 µs put out, as far as the time step shows it (W278, below); under the trapezoidal rule, a resistance that follows a signal and changes at more than half of the steps, which makes them backward Euler (W279, below) |
| E280–E284, W280–W282 | validation, run | synchronous machines: order of reactances and time constants, q-axis windings, the masses, sections and torque shares of a `shaft` (E283), the open-circuit curve and `q_axis` of `saturation` (E284); an unbalanced start; a time step long for the torsional natural frequencies of a shaft (W281); an air-gap flux beyond the open-circuit curve (W282) |
| E290–E293, W290–W299 | validation; run (W293, W298 and W299 after the dc solution of the steady state, W296) | grid-following and grid-forming converters: names of their signals (E290 also those of the blocks of a `two_level_bridge` and an `electrolyzer_stack`), a field of a converter that needs another one (E291: a virtual impedance as the current limit without an LC filter, the constants of the phase-locked loop of a machine damped against the reference frequency, `blocked_behavior` `"diodes"` without `dc_nodes`, `blocked_behavior` without `block`, `pll_release_voltage_pu` or `pll_hold_angle` without `pll_freeze_voltage_pu`; of a `pll`: `hold_angle_inputs` without `hold`, `hold_angle_minimum_pu` without `hold_angle_inputs`; of an `electrolyzer_stack`: `tafel` together with the coefficients of Ulleberg, and neither or only some of the three coefficient fields without `tafel`), a fixed `priority` written beside a control block of that name in format `"0.16"`, or a fixed priority written in other letter cases (E292), `"limit_gain_scaling": "voltage_reference"` without the virtual impedance of the current limit (E293), time step against the current control, operating point and references, dc voltage, dc nodes held in the phasor solution (W294), a current of the operating point above the limit of a grid-forming converter (W295), a grid-forming converter at its current limit (the saturation or the virtual impedance) within the last 0.5 s of the run (W296), a current of the operating point above the threshold of its virtual impedance, a steady state that a steep virtual impedance makes unstable (W297), a start at a dc voltage above 2 times the rated one and 2 times what the voltage sources give (W298), a start whose dc voltages leave it within the run if the converters draw constant powers (W299: a control of the dc voltage can hold it, see [the steady state](#steady-state-initialization)) |
| E300, W300 | command | the request: a file that cannot be read or written, an output directory that already holds a result (or a `topology.json`), a batch or schedule file given to `topology`; failed to write `model.json` into a batch case directory (W300) |
| E301, W301 | validation, run | `threads` |
| E302 | command | the threads of a batch could not be started (`--jobs`, `jobs=` in Python): no case ran and the output directory was left as it was |
| E310, E311, W310–W312 | validation; run (W310, W311) | `voltage_dependent_load`: shares that do not add up to 1 or give a negative active power (E310); a power that is a number with another value in `operating_point` (E311: more than 1e-6 of it and 1e-9 MW apart); a signal of the active power below 0 (W310), a steady state below `minimum_voltage_pu` (W311), a power given by a signal without a value in `operating_point`, in a steady state or a frequency scan (W312) |
| E320–E329, W320 | validation, run | control DLLs (`dll`): the path (E320), a build that does not load DLLs (E321), the outputs and parameters of the block (E322), a file that cannot be loaded or lacks a function (E323), the interface version or an RMS model (E324), ports (E325), parameters of the DLL (E326), the sample time (E327), an error that the DLL returned (E328), a `dll` block in a loop of blocks (E329), messages of the DLL and a failed `Model_Terminate` (W320) |
| E330, E331, W330, W331 | validation; run (E331, W330, W331) | induction machines: both `load_torque` and `load_torque_signal` (E330); a steady state without a slip on the stable part of the torque-slip curve, a load torque beyond the largest torque at the solved voltage (E331); a steady state with no voltage at the terminals (a network that cannot drive a tenth of the no-load current of the machine), the machine starting at `initial_slip` without flux (W330); a speed below −0.01 pu (W331) |
| E340–E342, W340 | validation | transformers of three or more windings ([above](#transformers-of-three-or-more-windings)): the number of windings and the lengths of the lists of rated voltages (E340); fields that do not fit the number of windings, pairs missing, given twice or not two windings i < j (E341); short-circuit reactances that are not those of a passive transformer, or `magnetizing_leakage` not less than the reactance of winding 0 with the others short-circuited (E342); short-circuit resistances whose matrix referred to winding 0 is not positive semidefinite, with the time constant of their growth (W340) |
| E350, W350–W351 | validation | artificial one-step travelling-wave lines (`artificial_line: true` on `inductor` and `coupled_rl`, format `"0.24"`, requires `"0.24"` via E102): invalid use on a shunt branch, with `impedance_changes`, non-zero `initial_current_a`, `initialization: "zero_state"`, or decomposition failure (E350; dc steady-state part is rejected by E184); mandatory approximation notice giving the 1-step delay, added shunt capacitance, resonance estimates and continuous-switching limitation (W350; excessive modal resistance R_k > L_k / h also emits W230); artificial line that does not decouple parts because `partitioning` is `"off"` or a parallel non-decoupled path remains (W351) |
| E400–E403 | validation | batch files |
| E500–E507 | validation | schedule files (see [python.md](python.md#schedules-and-time-slices)) |
| E510–E517 | Python | requirement files of grid-connection tests, checked by `openkeito.requirements` (see [python.md](python.md#requirement-files)) |
| E600 | browser | a batch file given to the WebAssembly module, which has no files and no threads |
| E700 | transition | a synchronous machine stops and returns to service during a transition without both a governor and an excitation system (see [python.md](python.md#transitions)) |

**E208: a solution that rounding errors alone fix.** Entries of the equations can cancel to a
rounding error: the conductances of resistors and the negative conductance of a dependent
source that feeds them back (a loop gain of exactly 1), or the admittances of an inductance and
a capacitance at resonance at exactly the frequency solved. The equations are then singular but
for the rounding of their sum, and the factorization takes that rounding for a value: up to
0.29.0, such a run completed without a warning, with a solution of up to 1e16 V that changed with
the order of the components and the solver (#2). Every factorization of the run, of the
`t = 0+` second solution, of the dc solution and of the phasor solution of the steady state is
now examined: where a pivot falls below 1e-6 of the largest value that a component wrote into
its row, the componentwise condition of the matrix against what the components wrote before
the sum (Skeel's, estimated, then Bauer's, ρ(|A⁻¹|E), between bounds) decides; where the lower
bound is above 1/(8ε) ≈ 5.6e14 the run stops with E208 before it writes a row from that matrix ([numerical-method.md](numerical-method.md#solutions-that-rounding-alone-fixes)).
The message says which solution (`the solution at t = ...`, `the dc solution of the steady
state`, `the steady-state (phasor) solution at 50 Hz`) and which unknown, and gives the
condition, which is the lower bound that the examination found (a bound of the computed
|A⁻¹|E, not an estimate: it is at most ρ, and it may be below the value that earlier versions
gave, which was the last ratio of an iteration that had run out); the hint names the components whose contributions to the equations of that unknown
cancel (or, where no single entry cancels, the components that write into them). Change a gain
or a value, or add a small resistance (to gnd, or in the loop). The cause can also be a very small
resistance that the circuit already has (1e-9 Ω between nodes that little else holds, where a switch has
opened or an arrester has gone to a flat segment): its conductance hides the others in the rounding.
Make that one larger, or leave it out and join its nodes; another small resistance does not help. The
same holds for E200. In the same circuit, the order
of the components decides whether the sum cancels exactly (E200) or to a rounding error (E208).
Values that are singular as written are singular to the rounding too (0.3 S fed back
beside 10 Ω and 5 Ω); a value rounded to a few digits off the singular one (0.333333 for 1/3),
or one that differs from it by 1e-10 of itself or more, is not, and runs as before, to the last
bit. There is no option to turn the check off.

E208 has three more texts. All belong to circuits in which a small resistance (1 mΩ) joins nodes that
little else holds, such as inductances alone, and which `t = 0+` solves by sums of node equations
([numerical-method.md](numerical-method.md#nodes-that-a-small-resistance-joins-and-that-little-else-holds)):

- `the solution at t = ... is not resolved: rounding errors reach V(x)`: the condition of a later matrix
  is above 1e12, for example because a switch has opened that held the nodes, or because an action lies very
  near a grid point. Leave the small resistance out, make it larger, or add a resistance to gnd.
  A part of the circuit that floats, or did, can stop with this text too: once the balance of its charge has
  carried the run past a matrix that would have stopped it, every later matrix of that part must meet the
  same limit ([numerical-method.md](numerical-method.md#the-charge-of-a-floating-part)).
- `the solution at t = 0 s is not resolved: V(x) reaches ... V there, more than 1e10 times the largest voltage of the
  first step`: an initial current or an initial voltage contradicts the circuit (the current of an inductor
  has no way on: an open switch, or another inductor with another current; a current source that is
  not 0 at `t = 0`, such as a cosine, feeds an inductor that starts from 0 A). Make
  `initial_current_a` and `initial_voltage_v` agree with the circuit and with the states of the
  switches at `t = 0`.
- `the solution at t = 0 s is not resolved: V(x) reaches ... V there, and the rounding of the first step after it
  moves V(y) by up to ... V, more than 1e-6 of the largest voltage once the impulse is over` (trapezoidal rule):
  the same, where a controlled source or another inductor makes a larger voltage of the impulse, which
  the first step does not end. Change the initial states as above, or use a longer `time_step_s`.

**W224: a solution that the examination could not decide.** Where the iterations of the
examination end with ρ between a lower bound at most 5.6e14 and an upper bound above it (a
matrix whose ρ lies within the rounding of the limit, or a periodic |A⁻¹|E, neither of which
the circuits of the tests and of the study gave), the factorization is kept and the run goes on:
the circuit is as likely sound as not, and no option could turn the check off for it. The run,
the dc or the phasor solution of the steady state, or the scan, ends with one W224, which gives the
unknown, the two bounds, the number of unknowns of the connected set and the iterations made. A
run gives one warning for all its factorizations: their number (of those made; [rounds that come again](numerical-method.md#finding-the-segment) are left out) and the first time. A scan keeps
the rows of such frequencies and names them (the first ten, as W193 does). Run again with the
other `linear_solver` or the components in another order: a solution that rounding errors alone
fix changes, a unique one agrees to rounding; a small resistance moves ρ away from the limit. The matrix of the nodal equations at `t = 0+`
is not examined (there C/ε and ε/L stand side by side, and a sound circuit reaches 7e16), except in
the trial that settles the diodes at t = 0, where a refusal does not end the run by itself: its second solution is, and where that is
singular at the default ε, ε is widened (W222).

**W225: an alternation that grows under the trapezoidal rule.** The stability function of the
trapezoidal rule is −1 at infinity, so a quantity that the circuit fixes algebraically (the
current of a capacitor across an ideal voltage, the voltage of an inductor in series with an
ideal current) keeps an error as an alternation `b (−1)ⁿ` that does not decay. Where the voltage
of such a capacitor is itself fixed by another algebraic derivative, such as the voltage of an
inductor in a cutset of current sources that a `vcvs` copies onto the capacitor (a circuit of
index 3), the alternation `a` of the inner quantity is a resonance of the outer one, and the
alternation of the capacitor current grows by 4 C a / h at every step, however small the step.
After every step of a trapezoidal run the solver takes the current C dv/dt of each linear
capacitance and the voltage L di/dt of each linear inductance (single, controlled and coupled ones and
capacitance matrices, also those that make up pi lines, loads and transformer windings; nonlinear
inductors and rotating machines are not watched), the derivatives that the elements carry
from step to step (not only those of the output columns), and measures their alternation by the
fourth difference over 16. The run completes, and ends with one W225 (whatever the number of
threads), for the capacitor or inductor with the largest alternation, when the alternation of the
last twentieth of the steps is at least 1 % of the largest smooth part of its value (at least
1e-3 of the largest of its kind and of the voltages or currents of the unknowns), is 1.3 times
that of the window at 55 % of the steps and at least a tenth of it in every window from there
on, and has not shrunk from window to window in all but one of them. A value whose alternation grows by more than about 1.33 times from twentieth to twentieth
over the last nine is not this growth (a doubling is W223's; between the two nothing is said),
and a run with W223 has no W225. A long run is watched in bursts of six consecutive steps, so
that the watch costs about 5 % of a run (see [performance.md](performance.md)). Runs of fewer than 80 steps are not judged. The
values of the run are not changed by the watch, and a run with `"method": "2s-dirk"`, the
default, is not watched. Use 2S-DIRK for the circuit; a shorter step does not stop the growth
([numerical-method.md](numerical-method.md#the-step-after-an-action)).

**W226: the voltages at an instant were computed by sums.** With `"switching": "interpolated"` the open
gaps and the thyristors that a gate fires are asked with the sources at the instant of an action. Where the
matrix of that solution is refused (E208) or singular (E200) because an arrester or another piecewise-linear
element has left its segment, the voltages are computed from sums of node equations. If none turns on, the run goes
on and gives one W226 with the first such error; otherwise it ends with the error. The circuit
is ill-conditioned there, mostly because a resistance is far smaller than all others at its nodes. Do not rely
on the results before you have compared them: make the small resistance 100 to 1000 times larger, or join its two
nodes into one, and run again. In 148,000 random circuits of this kind, 1,631 runs that ended before complete with W226, and
97 % of them agree with the circuit without the small resistance within 1e-3 of the largest voltage. The others
differ, half of them by 0.3 to 7.6 times the largest voltage; half gave W276 too, the rest only W226. How many
agree depends on the circuits: of 200,000 built in another way, it was 92 of 112 (82 %). In
those looked at, most were wrong in one row, at an action taken at the grid point instead of up to 5 % of a step
before it. Where the operating points do not settle at the instant (E205), nothing is computed anew and there is
no W226.

One W226 can also tell of five other failures after which the run went on, each with its first error:

- **Whether a gap or thyristor should have turned on is not known.** One that is beyond its threshold at the instant is asked
  again over a shorter and shorter time, and the matrix of such a short step was refused or singular. It stayed open.
- **The states were settled all at once.** They did not hold with the gaps decided last, and a gap sparked over that another
  element may protect.
- **A step after a switching action could not be checked.** Under the trapezoidal rule a trial solution tells whether a cut
  current goes on in a diode, a gap or a `nonlinear_resistor` that should have ended
  ([numerical-method.md](numerical-method.md#overshoots-into-a-one-way-element)). Its matrix was refused, or
  its operating points did not settle, and the step stayed as it was. Such a run can be right: of 228 near the limit
  whose exact solution is known, 96 were off by more than 10 %, as many as without the check.
  Where a matrix was refused, a smaller `time_step_s` makes that more likely.
- **The solution at t = 0+ could not be confirmed by a second one.** The run started from it all the same.
- **The solution at t = 0+ before the control signals act has no answer.** The controls and the gates of thyristors were given
  values that rounding had fixed, and the circuit was solved again with what they did
  ([ADR 0040](adr/0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md)).

Where the short step of the first of them fails because operating points (E205) or the states of diodes (E202) do not settle, there is no
warning.

The cause and the remedy are the same. In 44,000 random circuits with a resistance of 3e-12 to 3e-8 ohm, 189 of 25,133
completed runs met one of the first three, and 110 of these were wrong. With 1e-6 to 1e-3 ohm it was 33 of 25,483, 29 of them wrong.

**W278: a thyristor put out by a very short reversal of its current.** Without `turn_off_time_s` a
thyristor is ideal: once its gate is off, any reversal of its current puts it out. When another
thyristor is fired, the snubbers can make such a reversal of a few microseconds or less. Real
thyristors take from several microseconds to several hundred to turn off, and would conduct on. The
currents can then be far off: by up to 60 % of their largest value in rectifiers with
snubbers of unusual values (#487). With `"switching": "interpolated"` the run then completes with one
W278 for all thyristors that it finds put out by a reversal of less than 5 µs. It names the first six, with the
number of times and the first time of each. The results do not change. The length is found in two ways: from the trial
steps that settle the states after an action, and from the voltage of the thyristor at the ends of the steps and their
parts, from the zero of its current until a forward voltage is back (#493). What both find counts once.

- **What to do:** set `turn_off_time_s` (format `"0.14"` or later) of these thyristors to the
  turn-off time in the data sheet of the device, run again and compare. With 5 µs or more there is
  no W278. Where the result changes, that with the turn-off time is usually nearer to the device: the
  error of the time step remains (of 342 runs that changed by more than 1 %, 333 came nearer to a run
  with a twentieth of the step).
- **A W278 that goes away with a smaller step is not solved:** the thyristor still goes out, and only the
  warning is gone (this can happen with steps longer than 5 µs, see below). Set `turn_off_time_s`.
- Where the device turns off in less than 5 µs and its own value is set, the run already uses it, and a
  W278 that still comes (a reversal of 4 µs with 3 µs set, for example) can be left as it is. Do not set a larger
  value than that of the device only to be rid of it.
- A thyristor whose `turn_off_time_s` is as long as the reversal conducts again, and is not named.
- It also comes where the result is right for an ideal thyristor: a commutating capacitor that holds the
  current in reverse for less than 5 µs. A real thyristor would hardly go out there either.
- **To look for short reversals, take a time step of 5 µs or less, and better 1 µs.** With a longer one, a reversal that begins and ends
  within one step can be too long for the trial steps to measure and too short for the voltage at the ends of the
  step to show. Of 100 circuits for each step whose reversal of 1 to 5 µs is known in closed form, all gave W278 with
  steps of 1, 2 and 5 µs, 75 with 10 µs, 82 with 20 µs and 90 with 50 µs; of 700 with a longer reversal, none did.
- **Some are missed with steps of 2 to 5 µs, too.** Where the action of another element makes the forward voltage jump back
  within a step, the time is measured on a line through that step and comes out too long: of 30 such reversals of 1 to 5 µs
  30 were named with a step of 1 µs, 27 with 2 µs and 22 with 5 µs. A shallow reversal that lies within one step may not
  put the thyristor out in the run at all, and then there is nothing to name: with a step of 5 µs this was so for 8 of 36
  reversals of 1 to 5 µs under a smooth voltage.
- **Some that are a little longer than 5 µs are named** where the voltage returns smoothly and the step is long: with a
  step of 5 µs reversals up to about 7 µs (10 to 14 of 40 between 5.2 and 10 µs), and longer ones the longer the step is
  (with 50 µs, 3 to 7 of 40 between 10 and 50 µs). With a step of 1 µs there was none.
- **It can come for a thyristor that the step put out too early** (#523). With a long step an arm can go out while some amperes still
  flow, and the forward voltage that this leaves for some microseconds is taken for the end of a short reversal. In 47 runs of
  converters with thyristors it was so in one (trapezoidal rule, 20 µs), for two of them, whose voltage is really in reverse for 1.6 and
  3.2 ms, and there it was gone with a step of 10 µs and with 2S-DIRK. Solve again with a shorter step before you take a W278 for a short reversal.
  It can also change the result, where a **capacitor without a series resistor** lies across a diode (a freewheeling diode, a half-controlled bridge),
  with both methods and with short steps, too. The diode closes with a small forward voltage left, and the capacitor discharges through the thyristor
  that conducts, by the on-state resistances alone. That current puts the thyristor out.
  - In bridges with ordinary values and an R-C snubber across every device it is rare: in one set (nine kinds, 1,617 circuits at 20, 50 and
    100 µs) no result was off by more than 1 % for this reason, in another (eleven kinds, 1,100 circuits) one was, by 1.3 % at 20 µs. There
    the firing of a thyristor reverses a diode and a conducting thyristor at the same instant, and a shorter step does not help;
    `turn_off_time_s` does. With capacitors alone across the diodes it was so with 2S-DIRK for 7 of 1,131 circuits at 100 µs, and in the
    second set for 1 of 600 at 20 µs, by 40 %, and for 1 of 600 at 50 µs, by 1.6 % (none in the first). With values far from ordinary it is
    more frequent: 82 of 585 runs in one set.
  - W278 came in nearly every one of them, but do not rely on it: a bridge with a resistor in series with its capacitors was off by 2.4 %
    with W278 at 20, 30 and 60 µs and without it at 40 and 50 µs, and a few bridges with capacitors alone were off by up to 3.3 % without it
    at 100 µs with the trapezoidal rule. A result can also be off for other reasons without W278: a step too long for the waveform, or an
    on-state resistance below about 1e-5 of V/I.
  - Put a resistor in series with the capacitor, as real snubbers have: 0.3·√(L/C), with the inductance L of the commutation, left none of
    115 such circuits off at 200 steps in a period, where 52 were without it. Or give the thyristors their `turn_off_time_s`: 16 were left.
    In a second set of 360 such circuits, 27 were off without either, 5 with the resistor and 11 with a `turn_off_time_s` of 50 µs; none of
    those 11 had W278, and what is left there is the error of the step. The two can be used together.
  - A step that avoids it in most cases: ω·h of at most about 4·√(r·I/V), with ω = 1/√(L·C), the on-state resistance r, the current I and
    the voltage V. A somewhat shorter step does not always help (#537): of 195 such random bridges, some of them with R-C snubbers, 58, 49,
    27, 10 and 5 were off by more than 1 % at 200, 400, 1,000, 2,000 and 4,000 steps in a period. With at least 60 steps in 2π·√(2·L·C), a
    period of the swing of L with the capacitors C across the diodes, 13 of 193 runs were, and 3 of 224 in a second set, all three with
    W278.
- **No W278 does not mean that every reversal was long enough.** One of 5 µs or more can still be too short for the
  device. With steps longer than 5 µs the estimate from the trial steps is too long with a snubber, so that a real
  reversal of 3 or 4 µs can be taken for one above 5 µs. A reversal below about 1 ns
  can pass unseen with every step: the thyristor then conducts on in the run, too, as with a shallow one within a step.
  In a part that `t = 0+` solved by sums there are no such trial steps, and reversals are found with steps up to 5 µs only.
  Runs with `grid` are not looked at: a current ends there, and a forward voltage is back, up to a step late ([numerical-method.md](numerical-method.md#diode-states),
  [ADR 0031](adr/0031-ask-a-conducting-thyristor-over-a-short-time.md)).

**W277: an alternation that lasts under the trapezoidal rule.** The same rule does not damp what is
faster than the step: after a switching, a step of a source or behind a line, the current of a
capacitance or the voltage of an inductance can go on from step to step above and below its
value, without growing. The run then completes with one W277 (#385). It names the value with the
largest alternation in proportion, how large it is, from about when it was there, and how many
other values do the same. The values of the run do not change. The time can be late, because it is
that of the first steps watched in which at least half of the alternation lasted: in 103 runs of
4500 steps the median delay was 20 steps; 7 were later by more than 200 steps, one by 2286.

- Watched are the same currents C dv/dt and voltages L di/dt as for W225, also those that are no
  output. It is mostly they that alternate: a node voltage often shows little of it.
- To see it, put into `outputs` the `branch_current` of the component for a current C dv/dt, and
  the `node_voltage` of its nodes for a voltage L di/dt. The warning can name a part of a
  component: `T1.0` a winding of the transformer `T1`, `TR:b.1` one of the bank `TR`, `PL_B:c1`
  the capacitances of a node of the line `PL_B`. `outputs` take the component only (`T1`, `TR`,
  `PL_B`; the part is E151) and show it as a whole, not the value that the warning names. In
  `examples/data_center.json` with the trapezoidal rule the voltages at the transformer alternate
  by up to 78 % of their largest value, and its current by nothing that can be seen. For a
  capacitance inside a line (the sections of a pi line, for example), the current put into
  `outputs` as the hint says can alternate by too little to be seen.
- The alternation has to last for 12 differences (16 steps) and to be at least 5 % of the largest
  absolute value **in the steps watched**. A long run is not watched in every step (next item), so
  a peak in between is not seen, and the part that the warning gives can be too large: of 103
  warnings in runs of 4500 steps 38 gave at least 1.5 times the part of the largest value of all
  steps, 30.8 times at most, and in 15 it was below 4.5 % of that. All 15 were real
  alternations. In runs of 300 steps, which are watched almost whole, it was 1.1 times at most.
  What the rounding of the voltages and currents can make is left out.
- **No W277 does not mean no alternation.** Of random circuits built to alternate, at 10 µs, 92 of
  120 in 300 steps and 81 of 119 in 4500 steps gave it. A long run is watched in bursts of 6
  steps, and in 10 more where those alternate: every 16 to 47 steps from 1280 steps on, and every
  48 steps from 3840 on. One that lasts for fewer than some 50 steps is easily missed (10 of 32
  that lasted for less than 12 steps beyond the 16 needed, 24 of 35 up to 48).
- **A model that itself changes at every step gives W277 too**: a PWM whose period is only a few
  steps, or a control loop that acts at every step (`benchmarks/models/pwm_inverters_8_divided.json`
  with the trapezoidal rule). 2S-DIRK then shows the same alternation, and the step is too long
  for the model.
- A run with W223 or W225 has no W277, also when another value alternates without growing.
- 2S-DIRK, the default, damps these alternations and is not watched. It is the first thing to
  try. A shorter step alone may not help: straight across an ideal source the alternation stays at
  every step length, and its current grows as the step gets shorter.

**W279: the trapezoidal rule as backward Euler.** A change of the resistance of a
`controlled_resistor`, or of an `electrolyzer_stack` with `temperature_signal`, is handled like a
switching action, and under the trapezoidal rule two backward Euler half steps follow it. Where the
signal changes at every step (a load that follows its voltage, an arc), the whole run is one of
backward Euler, of first order. One warning at the end tells of it (#532) when all of these hold:

- `"method"` is `"trapezoidal"`.
- Such a resistance changed at more than half of the steps. Several that change at the same step
  count once. Steps that only follow a switch, a diode or a fault do not count. In a circuit
  divided at its lines whose parts take their own actions, each part counts its own, and the part
  with the most decides, because the half steps are those of the part alone. Where the actions are
  taken for the whole circuit (`solver.switching_whole_reason` in the summary), all count together.
- Something is integrated in that part: an inductance, a capacitance, a machine. In a circuit of
  resistances alone the two rules solve the same equations.
- The run has at least 100 steps. In a shorter one the few tens of steps in which the controls
  settle at the start are already the half.

The warning gives the part of the steps and names up to six of the elements, those that changed
most often first. The values of the run do not change. What backward Euler adds is the same as
losses: at the angular frequency ω and the step h every inductance L gets a series resistance of
ωL · ωh/4, and every capacitance C a parallel conductance of ωC · ωh/4.

| Frequency and step | 50 Hz, 100 µs | 50 Hz, 50 µs | 1 kHz, 10 µs | 10 kHz, 1 µs |
|---|---|---|---|---|
| Added resistance over the reactance, ωh/4 | 0.79 % | 0.39 % | 1.6 % | 1.6 % |

It is small in one period and matters where little else damps: a line of small resistance, the
swings of a machine, an oscillation over many periods (its amplitude falls by the factor
exp(−ω²ht/4) in the time t).

- **Use `"2s-dirk"`, the default.** Its stages are the same after a change of a resistance, and it
  does not give this warning.
- A shorter step makes the error smaller only in proportion.
- A `sampler` before the signal takes the warning away, but the resistance is then held between the
  samples, which is an error of its own. It fits a quantity that is slow against the period of the
  sampler, such as the temperature of a stack.
- The warning tells which rule solved the steps, not that the result is wrong: that depends on
  the circuit and the step. A run without it can have the same error in up to half of its steps.
