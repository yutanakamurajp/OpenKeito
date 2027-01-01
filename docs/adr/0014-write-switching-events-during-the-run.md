# 0014. A run into a directory writes its switching events while it goes on

Status: Accepted

## Context

A run kept every switching event in memory until its end and then wrote `events.csv`
(#320). The memory grew in two ways:

- **With the number of events.** An event takes about 97 bytes with a component name of 8
  characters and 145 bytes with one of 60. 240 diodes in 40 bridges at 10 kHz (1 µs, 0.4 s)
  have 1.92 million events, and the peak memory of that run was 187 MiB, 11 MiB without
  events.
- **With the free pieces of the heap between the names, on some computers.** Each event holds
  its component name as a string of its own. On a computer with glibc 2.36, a converter model
  with 240 diodes (not published) reached 2 GB after 0.198 s; on one with glibc 2.43 the same model ran to
  1.0 s within 420 MiB. Up to 0.4 s both had the same 1,489,458 events and as many
  factorizations. On the first, nearly all free pieces of the heap were 29,760 bytes long,
  each between two component names: a name had taken the end of a freed place, the rest was
  too small for the next request, and the name stayed until the end of the run. The places
  are probably those of the factors, taken and freed at each factorization; why the other
  computer does not do this is not known.

The factors of the matrix are not kept per switching state.

A run without a directory returns every event in its document (`all_events`). It takes about
0.9 KB per event, most of it for the JSON document and its text, not for the list of the
solver.

## Decision

With an output directory, the solver hands its events to the command whenever 4,096 of them
wait, and the command writes them into `events.csv` and forgets them; no event is dropped.

- The events of the last instant stay in the solver. The first step can take back an action
  at t = 0, and only events at the end of the list are ever taken back.
- `events.csv` is made when the first events come. A run with fewer than 4,096 events makes
  it after its end, as before.
- An error of the file ends the run at once.
- The entry point of the solver, `Simulator::send_events_to`, is `#[doc(hidden)]`: it serves
  the command and is not a promise to other users of the crate. It hands over a `Vec` and
  takes an `io::Result` back.

## Consequences

- Good: the memory of a run into a directory no longer grows with its events (12 MiB for the
  40 bridges). With the first prototype of this change the converter model ran to 1.0 s
  within 42 MiB on the computer where it had reached 2 GB, with the same waveforms bit for
  bit. The files and the summary are the same bytes as before for the 51 examples and 3
  benchmark models, and the work of the solver is the same. A full disk stops a long run when
  it happens, not after hours of computing a result that cannot be written.
- Why 4,096: with 1, 4,096 and 262,144 events the peak of the 40 bridges is 10.9, 11.4 and
  34.9 MiB, so a smaller number saves less than 1 MiB.
- Bad: a run with more events that is killed, panics or cannot write `phasors.csv` leaves an
  `events.csv` without its last events. It has no `summary.json`, which is what says that a
  directory holds a result ([model.md](../model.md#what-a-summaryjson-means)).
- Bad: the step after which the events are written waits for the file, about 2 ms with their
  counts. With `--output-thread` the thread that writes the rows does it instead ([ADR
  0063](0063-write-the-events-on-the-output-thread.md)).
- Limit left in place: a run without a directory still needs memory in proportion to its
  events, and its names can still split the heap. A smaller record in the solver would not
  change that much; the document would have to be made another way.

## Decided by and use of AI

Decided by the maintainer on 2026-12-24, on the design after its review: events written
during the run, an `events.csv` without its last events after a run that stops, the hidden
entry point, and runs without a directory left as they are. AI investigated the memory,
implemented the change, measured it and drafted this page; a separate AI reviewed the design
and asked for the error to be returned, for the test at t = 0 and for the figure of runs
without a directory. The maintainer has not reviewed the wording of this page.
