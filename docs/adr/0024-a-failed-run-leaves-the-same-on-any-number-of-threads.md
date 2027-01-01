# 0024. A run that fails leaves the same rows, events, counts and error on any number of threads

Status: Accepted

## Context

On two or more threads the parts of a divided circuit take up to 16 steps in one hand-over. When
a part failed within one, the rows and counts of the steps before the failure were dropped, and
events after it stayed, out of order. The choice of the threads measures time, so the same run
could end with 289 rows or 302 (#328). The first things to look at after a failure, the rows and
events before it, could not be relied on. Two smaller faults showed on one thread too: the
switching action that caused a failure could be missing from the events, and the counts of the
part that failed were added in some steps and not in others.

## Decision

A run that fails leaves the rows, the events, the counts of `solver` and the error of the same
run on one thread.

- Each part notes its counts and events at the end of every step of a hand-over. After a failure
  the run goes back to the notes of the step that failed and hands over what comes before it in
  the order of one thread. Nothing is solved again and no state is copied.
- Of failures in the same step the error is chosen by what failed (the start of the step, the
  solution, the control blocks), then by the order of the parts, or of the control blocks. One
  thread factorizes all parts before it solves any; when that fails, it takes the step once
  more part by part to find the first.
- Four cases are left out ([model.md](../model.md#what-a-failed-run-leaves)): a failed write with
  `--output-thread`, a `summary.json` that cannot be written, a panic and a killed run.

## Consequences

- Good: the result of a failed run can be compared and repeated like any other.
- Bad: every step of a hand-over writes a small note per part, and a step without an action on one
  thread copies the counts once, also in runs that do not fail.
- Bad: on one thread too the events, `control_loop_iterations`, `resolves`, `cycle_fallbacks`
  and the error of a failed run can differ from earlier versions. A run that completes does not
  change.
- Rejected: copying the state before each hand-over and solving again (every run pays for it, and
  a state left out of the copy would be a new error); one step per hand-over (its gain is lost);
  only documenting the difference.
- The time of the notes was measured on a machine without other work (2026-12-24, i9-12900K,
  Ubuntu in WSL, 11 alternating runs each; the shortest times compared, as fixed beforehand). Five
  divided circuits on 1, 2 and 4 threads took -1.9 to +0.2 % per step, the 54 example and benchmark
  models -9.1 to +3.1 % on one thread: none more than 5 % longer. By the median of 90 runs
  `gapped_arrester` took 7.9 % longer; its runs fall into a faster and a slower group, also in
  builds without this change.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to include the reported error in the promise, to document the
four exceptions, and to accept that the record of failed runs changes. AI wrote the design, the
implementation, the tests and this page; the maintainer has not reviewed the wording of this
page.
