# 0036. Where the solution at an instant fails, the gaps are asked by sums, and the run goes on only if none turns on

Status: Accepted

## Context

With `"switching": "interpolated"`, open gaps and gated thyristors are asked with the sources at the
instant of an action ([ADR 0025](0025-decide-a-gap-last-and-over-a-short-time.md)). An arrester can
leave its steep segment in that solution, and the matrix of the flat one is refused (E208) or singular
(E200) where a small resistance joins nodes that little else holds. The failure is passed over, but
the arrester stays on the wrong segment. The run used to go on with the factors of the old one and could give
1 V for 101 V without a warning; since #400 it ends (#407). In many of these runs the steps
themselves can be solved: only the look at the voltages fails.

Simply going on is wrong: a gap that is beyond its sparkover voltage at the instant is
then missed. Two of the eight wrong results of that trial in 16,000 random circuits were missed firings.

## Decision

When the matrix of that solution is refused (E208) or singular (E200) after it moved segments, the
segments go back, and the voltages at the instant are computed once more by sums of node equations
([ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)).

- If no gap or thyristor turns on by them, the segments go back again, and the run goes on with W226.
- If one does, or the sums give no answer, the run ends there with the error it had. The failed solution is not
  tried again: the operating points of a machine have followed the sums, and with them it can be solved. A run then
  completed without the sparkover and without a warning.
- The runs that go on and are wrong all the same are let through with W226, whose text says not to
  rely on the results before they have been compared.

## Consequences

- Good: of 148,000 random circuits with such a small resistance, 1,631 runs that ended now complete, 1,578 of them within
  1e-3 of the largest voltage, and none of them without a warning. The results of the 101,265 runs of these circuits that
  had completed are the same to the last bit (exceptions in other circuits below); one of them gets W226, for a failure
  at t = 0 that was passed over without a word before.
- Good: nothing is selected anew. The segments are those of the solution that was kept, and no voltage
  of the solution by sums enters the results.
- Bad: how many are right depends on the circuits. Of 200,000 circuits built in another way by another session, 112 such
  runs could be compared, and 92 (82 %) were within 1e-3; of the runs of those circuits that had completed before,
  87 % were.
- Bad: 53 of the 1,631 are off by more than 1e-3, up to 7.6 times the largest voltage. In those looked at one by one (16 in
  40,000 other circuits, of an earlier form of the change) rounding in the later steps or moved instants (W276) was the
  cause, not the gap that was asked by sums.
- Bad: a run stops although a solution exists where a gap does turn on: the shorter trial steps that find
  it need the refused matrix.
- Bad: a run that had completed can end with E208. Where a second switch acts very soon after the first, its
  action used to change the states before the next solution, and the failure was forgotten. Of 35,945 completed runs
  of circuits built to provoke this, 12 end now, all with two commands 1e-6 to 0.1 of a step apart. Two of the 12 had been
  wrong without a warning. For nine the references disagree: with the small resistance left out the old result was
  right, with one 100 to 1000 times larger the gap sparks over. One had been right. Of 78,032 completed runs of
  circuits not built for it, none ends.
- Bad: a completed run with a machine that gets W226 can also change in its last digits, because the operating
  point follows the sums: one of 7,818, by 2.3e-8 of the largest value.
- Only segments are given back. The operating points of a load, a machine or an electrolyzer
  stay where the solution by sums left them; they are first guesses of the next solution. In 39 of 42
  random runs with a machine the results changed by this in the last digits (6e-4 of the largest voltage at most).
- Operating points that do not settle (E205) are left as they were before this decision. They are no matter of
  rounding, and in three of 40,000 random runs the sums changed what the run did: two completed runs got W226, and one
  that had ended completed with a wrong row.
- Not solved: failures at an instant after which no segment has moved, and those of the shorter trial
  steps, are still passed over without a warning (#411; since [ADR 0039](0039-say-where-a-run-went-on-without-an-answer.md)
  with W226). Circuits with a very small resistance can
  also be wrong where nothing fails (#412), and two places still use an old matrix after E205 (#413).
- Rejected: going on without the look, with a warning. Of 656 runs that ended, 391 instead of 317 were
  right, but 30 instead of 16 were wrong.
- Rejected: asking with the voltages of the trial solution before. They are those of the
  end of the trial step, which is what the look at the instant is there to correct.
- Rejected: taking the shorter trial steps by sums too. No run more completed, because the step after the
  sparkover needs the refused matrix.
- Rejected: selecting the segments anew by the sums and going on with them. It completed 16 more of the 656, and
  changed two completed runs.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after an independent review of the design: a run stops where a
gap or thyristor is known to turn on and where that cannot be decided, the runs that stay wrong go
through with W226, and the circuits of two tests of #400 change while what they expect does not.
AI carried out the investigation, the prototypes, the measurements and the implementation, and
drafted this page; another AI session reviewed the design. The maintainer has not reviewed the
wording of this page.
