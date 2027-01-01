# 0019. How often a run searches for its threads is an option of the run, and stays repeated by default

Status: Accepted

## Context

A divided circuit measures near its start how many threads pay off, and again after every
16,384 steps on the choice
([numerical-method.md](../numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own)).
Each search also solves steps on thread counts that turn out slower, one thread among them.
The mean time per step hardly changes, but the slowest steps do: on `bergeron_100` the 99.9th
percentile was 35.7 µs with `"auto"` and 22.8 µs on 8 fixed threads
([performance.md](../performance.md)). `--threads N` is only the upper bound of the search,
so the command had no option for a fixed number, only the variable
`OPENKEITO_EXACT_THREADS`, which is meant for measurements (#331).

## Decision

`openkeito run --thread-search` (in Python `thread_search`) takes `repeat`, `once` or `off`,
and `repeat`, what a run did before, stays the default.

- `once`: the first search as before; its choice then holds to the end of the run.
- `off`: no search; every step on the threads asked for, at most one per logical processor
  and one per part. Unlike `OPENKEITO_EXACT_THREADS` it never starts more threads than the
  process has processors.
- It is not a field of the model: it changes when the results come, not what they are, and it
  belongs to the machine and the use of the run.
- The command `batch`, the MCP server and the WebAssembly module do not have it: a case of a
  batch that runs beside others has one thread, and the other two offer no choice of threads.

## Consequences

- Good: a run that must keep every step short can leave the later searches out, by an option
  that the summary repeats (`simulation.thread_search`).
- Good: rows, events and counts are the same bit for bit with all three, which tests check.
- Bad: `once` keeps a number that may be wrong later, when the load of the parts changes, and
  `off` one that may be slower than fewer threads from the start.
- Measured afterwards ([performance.md](../performance.md#the-output-thread-the-search-for-threads-and-lighter-csv-text)):
  that `once` or `off` shortens the slowest steps could not be shown, and `once` kept a slow number
  of threads in 5 of 20 runs of one model and 9 of 20 of another. The documents therefore advise
  against `once`.
- Open question: what `once` costs when the load changes has not been measured.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to add the option and to leave the default. AI wrote the
design, the implementation, the tests and this page; the maintainer has not reviewed the
wording of this page.
