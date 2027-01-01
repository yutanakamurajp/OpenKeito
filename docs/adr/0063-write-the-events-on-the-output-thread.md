# 0063. The output thread writes the switching events too, and on Windows keeps off the processor of the solver

Status: Accepted

## Context

A run into a directory hands its switching events over whenever 4,096 of them wait ([ADR
0014](0014-write-switching-events-during-the-run.md)). The solver counted them for the summary
and wrote them into `events.csv` itself, also with `--output-thread` ([ADR
0020](0020-write-the-rows-on-a-thread-of-their-own-when-asked.md)), and the step after a
hand-over took about 2 ms longer: in a circuit of 32 inverters at 10 µs, 353 of the 100,000
steps, which are what the 99.9th percentile of the steps shows (#366).

Giving the events to that thread was not enough where the process may use few processors. Windows
often wakes the thread on the processor of the solver, which wakes it, also with others idle, and
the solver stands still until the thread has written: in a prototype, with 2 P cores for one solver
thread, the thread ended 5,683 of 6,696 writes on the processor of the solver, and the 99.9th
percentile stayed at 2.24 ms.

## Decision

With `--output-thread` the thread that writes the rows also counts, writes and frees the events.

- The events go in the queue of the rows, in batches of 4,096, eight at most at a time. When
  there is no room the solver waits: no event is dropped, and the memory does not grow.
- After a row cannot be written (E210) the thread takes no more rows and asks the solver to
  stop, but still takes the events handed over: those left in the solver are written after them,
  and `events.csv` would have a gap otherwise.
- Without the option nothing changes.

On Windows the solver leaves the number of its processor with everything it hands over. Before
the thread writes, it takes itself off that processor, when it is another one than before
(`SetThreadAffinityMask`, within the affinity mask of the process). It moves only itself, never
the thread that called or those of the solver. When the call fails, or no processor would be left,
nothing changes. The calls to the system are in `openkeito-core`, so that `openkeito-cli` still
forbids `unsafe` code, and need no new dependency.

## Consequences

- Good: the counting and the writing of the events leave the time of the steps. In the circuit
  above, with 2 P cores, the 99.9th percentile goes from 2.26 to 0.43 ms and the whole run takes 5 %
  less time ([measurements](../performance.md#the-switching-events-on-the-output-thread)).
- Good: the rows gain by it too.
- Bad: with as many solver threads as processors hardly anything gets better (2 on 2 P cores: 2.23
  to 2.16 ms), probably because no processor is free; only the processor of the thread that hands
  over is avoided. Without a restriction to P cores the gain is smaller (0.73 ms), and in some
  runs, as before, the 99.9th percentile is about 7.5 ms. The longest single step cannot be said
  to get shorter.
- Left as it is: Linux, macOS and WebAssembly, where nothing is done about the processor, and CPU
  Sets, which are not looked at.
- Bad: the events are ahead of `events.csv` by up to nine batches (about 37,000 events), more
  where thousands of them lie at one instant, and a killed run loses them. After a failed write
  of the rows they are still written, up to where the solver has gone on.
- Rejected: a higher priority for the solver, which concerns the whole computer; giving up the
  turn after a hand-over, which did not reach the target with 2 P cores in a prototype (0.73 ms).
- Rejected: a second thread for the events alone, which takes one processor more and leaves the
  order of two errors open; 64 events at a time on the thread of the solver, which keeps its
  steps short without a second thread, but in a prototype the whole run took 1.5 to 1.8 % more,
  above the limit of 1 % set beforehand.

## Decided by and use of AI

The maintainer decided on 2026-12-30 to add it, on the design, its review and the measurements. AI
wrote the design, the implementation, the tests and this page, and another AI reviewed the
design; the maintainer has not reviewed the wording of this page.
