# 0020. A run writes its rows on a thread of their own when asked, and never leaves out a row

Status: Accepted

## Context

The solver collects 256 rows and then turns them into text and writes them itself, within one
step. That step is much slower than the others: with CSV at every step the 99.9th percentile
of the steps went from 26.0 to 229.3 µs with 7 columns and to 3,976 µs with 97
([performance.md](../performance.md), #330). Fewer rows at a time would spread the same work
over more steps, and lighter text only makes the step shorter.

## Decision

With `openkeito run --output-thread` (in Python `output_thread=True`) a thread of its own
writes the rows; the default stays the thread of the solver.

- Eight blocks of up to 256 rows (2 MiB) go round between the two threads. No block is made
  during the run. When none is free the solver waits, and no row is dropped.
- The other thread runs the same code on the same rows (file, statistics, rows in memory), so
  the files are the same byte for byte.
- An error of the file is reported as before (E210), also when the solver fails later.
- When the system refuses the thread, or there is one processor, the run goes on without it.
- `batch`, `scan`, the MCP server and the WebAssembly module do not have it: the cases of a
  batch already use the processors.

## Consequences

- Good: the text and the disk leave the time of the steps, as long as the thread keeps up.
- Good: `timing.output_thread` says whether it did (`waits`, `wait_s`).
- Bad: after a failed write the solver has gone on, by up to about 2,300 recorded rows: the
  counts of `solver` and the events reach further than the rows. In a binary file the rows of
  the chunk that was lost come on top, because `result.rows` leaves them out. A killed run
  loses up to about 2,300 rows more. All of it is in
  [model.md](../model.md#what-a-summaryjson-means).
- Left as it is: after a failed write of a binary file `last_time_s` and `statistics` can
  include the rows of the lost chunk. They do so without the thread too, since before it.
- Bad: it takes a processor. With `threads: "auto"` the two compete.
- `events.csv` was at first still written on the thread of the solver; [ADR
  0063](0063-write-the-events-on-the-output-thread.md) gives it to this thread too, and on
  Windows keeps the thread off the processor of the solver.
- Measured afterwards ([performance.md](../performance.md#the-output-thread-the-search-for-threads-and-lighter-csv-text)):
  with 7 solver threads on 8 P cores the steps that write CSV went from 184.5 to 23.9 µs. On
  Windows it often did not help when the process might use only 2 or 3 processors, and with
  binary rows no gain could be measured. These are measurements from before #366, since when the
  thread keeps off the processor of the solver ([ADR
  0063](0063-write-the-events-on-the-output-thread.md)).
- Open question: the effect with `"auto"` has not been measured.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to add it, off by default, and accepted that the solver
can be ahead after a failed write. AI wrote the design, the implementation, the tests and this
page; the maintainer has not reviewed the wording of this page.
