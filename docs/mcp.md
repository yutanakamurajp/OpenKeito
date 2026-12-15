# MCP server

`openkeito-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server on
stdio that gives AI agents the tools of OpenKeito: the schema and the component catalog,
validation, model topology, runs and frequency scans, queries of results, the conversion of pandapower and
PowSyBl networks, schedules, time slices and transitions. It comes with the
[Python package](python.md):

```sh
python -m pip install ".[mcp,pandapower,powsybl]"    # from the repository
openkeito-mcp --root C:/work/emt                     # or: python -m openkeito.mcp_server
```

Register the command with a client, for example `claude mcp add openkeito -- openkeito-mcp`,
or in the client's configuration:

```json
{"mcpServers": {"openkeito": {"command": "openkeito-mcp", "args": ["--root", "C:/work/emt"]}}}
```

## What the tools do

Every tool returns a JSON document. A mistake in the use of a tool (a missing argument, a
file that cannot be read, an unknown network) is a tool error whose message says what to
change; a mistake in a model comes back as its diagnostics (`errors` and `warnings`, each
with code, path, message and hint). No tool overwrites a file or a result without `force`,
and no answer is larger than the limits in the table: what is left out is named in the
answer, with where to read it.

Every answer names its kind and the version of its layout (`format`, `format_version`; the
list and the rule for changes are in [model.md](model.md#output-formats)), except that of
`get_schema`, which is a JSON Schema. The summary of `run_model` or `scan_frequency` is
that of the command: `summary.json` in the output directory is written last and as a whole,
so it is there only for a run that has ended
([model.md](model.md#what-a-summaryjson-means)). The model, mapping and schedule files that
the tools write are replaced as a whole too.

| Tool | Does |
|---|---|
| `get_schema`, `list_components` | the JSON Schema of models, batches or schedules; the component catalog |
| `validate_model` | the diagnostics of a model (code, path, message, hint) |
| `get_topology` | the connections of a model (components and terminals, nodes, buses, control blocks, signals and diagnostics; same document as `openkeito topology`) |
| `run_model`, `scan_frequency` | run a model or its frequency scan into a new directory; return the summary. `result_format` is `"csv"` (the default: `result.csv`, `scan.csv`) or `"binary"` (`result.okbin`, `scan.okbin`: [8 bytes a value](model.md#binary-result-files), far smaller and faster for long runs). Above 50 columns the summary lists the column names instead of the statistics and phasors of every column (`omitted`, `summary_path`) |
| `query_results` | chosen columns of a run or scan (`result.csv`, `result.okbin`, `scan.csv` or `scan.okbin`, whichever the directory holds), in a time or frequency range, thinned, with statistics: at most `max_rows` rows, 20 000 values and 500 columns per answer; `truncated` and `note` say when the answer was cut and how to get more. The same question gives the same answer from both formats. A binary file is memory-mapped and the range is found by bisection on the time (a scan's frequencies, which the model may list in any order, are cut by value), so only the rows of the range are read; a file that ends inside a row (an interrupted run) is read up to its last whole row, and `note` says so |
| `convert_network` | a pandapower or PowSyBl network into a model and its mapping. The network is a built-in example, a `.json` file written by `pandapower.to_json`, or a file that pypowsybl imports; pickle files are not loaded, and a pandapower file that names objects of other modules (controllers of your own) is refused |
| `make_schedule` | generator set points from pandapower's AC or DC OPF for every time of an input schedule |
| `run_time_slices` | a schedule × disturbances on a network, in parallel, with the steady-state check. Cases that did not complete carry their diagnostics; above 200 cases the list is cut (`cases_total`, `cases_truncated`) |
| `run_transitions` | a schedule followed from each of its times to the next (or over given intervals) with machines, converters, loads and breakers moving to the next set points, in parallel; one row per interval with the start and the end against the two power flows, the extremes on the way, and what could not be followed. With `chain` (or `times`), one run through all the times instead, with a row of differences per time (`settled` flags whether each stage settled). `estimate_only=true` returns the step count, the calibrated wall-time estimate and the verdict of the [resource budget](#resource-budget) without running the full transition; `max_wall_s` refuses a run whose estimate exceeds the limit |

`convert_network`, `run_time_slices` and `run_transitions` read the short-circuit attributes
of a CGMES file as `from_cgmes` does (see
[Short-circuit data](python.md#short-circuit-data)); `short_circuit_profile=false` turns
that off. The `options` of `run_transitions` are those of
[`run_transitions` in Python](python.md#transitions): the machines get a power system
stabilizer unless `pss` is false.

A model with a control DLL (the block `dll`, [model.md](model.md#control-dlls)) is refused by
`validate_model` and `run_model` with E321, also when the package is built with the feature
`dll`: a DLL runs as code of the server ([SECURITY.md](../SECURITY.md#control-dlls)).

## The root folder

The tools read and write only under one folder, the **root**:

1. `openkeito-mcp --root <folder>`, or else
2. the environment variable `OPENKEITO_MCP_ROOT`, or else
3. the working directory in which the server starts.

A root that is not an existing folder stops the server with exit code 2. A relative path
given to a tool is taken from the root (also with `--allow-any-path`), and the server tells
the agent its root in its instructions. A path is resolved before it is used (`..`, symbolic
links, junctions) and refused when it then lies outside the root, with a message that says
where it led and what to do:

```
out '../outside/x' is outside the root folder of this server: it resolves to C:\work\outside\x, which is not
under C:\work\root. Put it under C:\work\root and give that path (a relative path is taken from this root), or
start openkeito-mcp with --root <folder> (or OPENKEITO_MCP_ROOT) naming a folder that holds it, or with
--allow-any-path to lift the limit
```

`openkeito-mcp --allow-any-path` lifts the limit: the agent can then read and write every
file that the user who starts the server can. Use it only where that is acceptable. The
server says so in one line on standard error when it starts, and the limit cannot be lifted
by an environment variable.

The limit belongs to the MCP server alone; the command `openkeito` and the Python API take
paths as given. What the limit covers and what it does not is in
[SECURITY.md](../SECURITY.md).

## Resource budget

The tools have limits on processor time, memory and disk space, the **budget**. A call over a
limit is a tool error, and it is made before any output file or directory is created, changed
or removed (also with `force`). The message names the limit, the value found or estimated and
the limit, what to change in the model or the call, and how to raise the limit:

```
over the budget of this server (max_steps): the number of time steps is 10000000000, and the limit is
10000000. Raise simulation.time_step_s or lower simulation.end_time_s, or start openkeito-mcp with
--max-steps <value> (or OPENKEITO_MCP_MAX_STEPS) to raise the limit (--no-budget lifts every limit)
```

| Limit | Default | Counts | Tools |
|---|---|---|---|
| `max_model_bytes` | 10 485 760 (10 MiB) | the model file (checked before it is read), or the inline `model` as compact JSON in UTF-8 | `validate_model`, `get_topology`, `run_model`, `scan_frequency` |
| `max_components` | 5 000 | `components` and `controls` of one model together | those four, `convert_network` (before writing), `run_time_slices`, `run_transitions` |
| `max_steps` | 10 000 000 | time steps, as `validate` counts them, summed over the cases | `run_model`, `run_time_slices`, `run_transitions` |
| `max_output_rows` | 1 000 000 | rows of `result.csv` (`output_interval_steps` counted) summed over the cases; frequencies of a scan | the same and `scan_frequency` |
| `max_output_bytes` | 536 870 912 (512 MiB) | estimate of the result file: (columns + 1) × rows × 25 bytes, plus the header (× 8 bytes, plus the JSON header of about 100 bytes a column, with `result_format="binary"`), and `model.json` of each case of a batch | the same and `scan_frequency` |
| `max_cases` | 100 | times × disturbances of `run_time_slices`; intervals of `run_transitions` (of a chain too); times of the input schedule of `make_schedule` | those three |
| `max_estimated_wall_s` | 120 | wall time estimated from a short run, summed over the cases as if run one after the other | `run_model`, `run_time_slices`, `run_transitions` |

25 bytes is the longest number with its comma, so the estimate of the bytes is above the size
of `result.csv`; a binary file has 8 bytes a value exactly, so a run that the text estimate
refuses may be allowed as `result_format="binary"` (rows are counted alike). The columns are those of a run of one time step.
`events.csv`, `summary.json`, `phasors.csv` and the batch summaries are not counted.

The wall time is estimated from the first 200 time steps: the time spent stepping is scaled to
all the steps, the time to build the model is counted once. It is an estimate: writing the
results and later switching are not in it, and nothing stops a run that has started.
`run_transitions` estimates every call. `run_model` and `run_time_slices` estimate only when
time steps × (components and control blocks + 1), summed over the cases, is 10 000 000 or
more; smaller runs are not worth a short run of their own.

What the defaults let through, measured with `run_transitions` and its default options (16 s
an interval at 50 µs, every 20th step recorded) on a machine with 24 threads; the loads of
every time differ:

| Network and times | Time steps | Rows | Estimated bytes | Estimated / measured wall time |
|---|---|---|---|---|
| case9, 5 times (4 intervals) | 1 280 000 | 64 004 | 66 MiB | 7 s / 1 s |
| case9, 24 times (23 intervals) | 7 360 000 | 368 023 | 378 MiB (330 MB written) | 42 s / 3 s |
| case39, 3 times (2 intervals) | 640 000 | 32 002 | 134 MiB | 21 s / 7 s |
| case39, 5 times (4 intervals) | 1 280 000 | 64 004 | 267 MiB | 43 s / 8 s |
| case118, 2 times (1 interval) | 320 000 | 16 001 | 258 MiB (228 MB written) | 64 s / 38 s |
| case9, 24 times in one chain | 6 920 000 | 346 001 | 355 MiB | 236 s / 182 s: **refused** |

The estimate of the wall time adds the cases up, so with several cores the cases of their own
finish sooner than it says; a chain runs on one core. A longer chain, more or longer
intervals, or a larger network need higher limits (or a coarser `output_interval_steps`).

For `run_transitions` the limit in force is the smaller of its argument `max_wall_s` and the
server's `max_estimated_wall_s`: **`max_wall_s` cannot raise the server's limit**. With
`estimate_only=true` the answer has `budget`: `within_budget`, `exceeded` (the messages of the
limits that the run is over), `limits` and `effective_max_wall_s`. More intervals than
`max_cases`, or a model with more than `max_components`, are refused also then.
`max_components` holds while the models are put together, so a large `load_steps` (every part
of a changing load is a load and three switches) is refused before it fills the memory. A
refused run is not estimated further than the first case that puts the sum over the limit.
(`Transition.estimate` of the Python package scales the whole time of its short run, building
included, so it gives a larger number.)

To change single limits, give an option, or set the environment variable; the option wins:

| Option | Environment variable |
|---|---|
| `--max-model-bytes` | `OPENKEITO_MCP_MAX_MODEL_BYTES` |
| `--max-components` | `OPENKEITO_MCP_MAX_COMPONENTS` |
| `--max-steps` | `OPENKEITO_MCP_MAX_STEPS` |
| `--max-output-rows` | `OPENKEITO_MCP_MAX_OUTPUT_ROWS` |
| `--max-output-bytes` | `OPENKEITO_MCP_MAX_OUTPUT_BYTES` |
| `--max-cases` | `OPENKEITO_MCP_MAX_CASES` |
| `--max-estimated-wall-s` | `OPENKEITO_MCP_MAX_ESTIMATED_WALL_S` |

A value is a positive whole number (a positive number of seconds for the wall time); anything
else stops the server with exit code 2. An empty variable counts as not set.

`openkeito-mcp --no-budget` lifts every limit. The server says so in one line on standard
error when it starts, and no environment variable does the same. It cannot be given together
with a `--max-...` option.

The budget belongs to the MCP server alone: the command `openkeito` and the Python API have
none.

## From Python

`openkeito.mcp_server.server(root=None, allow_any_path=False, budget=None)` returns the
server with every tool registered. `budget` is an `openkeito.mcp_server.Budget`; `None` is the
defaults above (the environment variables of the limits are read by the command, not here), a
field that is `None` is no limit, and `Budget.unbounded()` has none:

```python
from openkeito.mcp_server import Budget, server

s = server(root="C:/work/emt", budget=Budget(max_steps=5_000_000, max_estimated_wall_s=600))
```
