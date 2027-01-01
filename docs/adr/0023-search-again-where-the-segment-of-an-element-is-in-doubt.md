# 0023. A segment that an element doubts is solved again, not accepted

Status: Accepted

## Context

Every piecewise-linear element looks for its own segment. Where its search contradicted itself
within 1e-6 of a breakpoint, it accepted its segment, taking the contradiction for the rounding of
a solution on the breakpoint. With several elements the move of another one contradicts it too,
and then the current is not that of the characteristic. The run completed without a warning (#324).

## Decision

Such an element says that it is in doubt. When nothing moves any more, the common search
([0015](0015-search-the-segments-together-where-the-iteration-does-not-end.md)) solves the stage
again, refined, from the present segments. In a stage in which an element was ever in doubt its
bounds are widened by the rounding of the terminal potentials and, after 20 solutions, by an
estimate of the rounding of the equations. The estimate counts for no more than the distance from a
breakpoint at which a search can be in doubt: where little holds a node it can exceed every voltage, and
then any segments would pass (1e35 V in the first row of one circuit, which had stopped with E205).

- The first attempt at t = 0+ does not search: the second solution there decides.
- The trial of the start of a trapezoidal run searches, but only with an element in doubt (an
  exception to 0015). Where that fails, the circuit takes the half steps, with all that lines join to
  it ([0038](0038-judge-the-start-by-zone.md)).
- A part that t = 0+ solved by sums ([0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md))
  keeps every guard of that decision. There a doubt never ends a stage: only the solution by sums does, and
  the search gives it segments to begin with. In its later steps no estimate is added, because its
  refinement leaves nothing but the rounding of the voltages.
- The dc initialization has no common search. An element in doubt goes on moving there, with wider
  bounds and refined solutions from the first doubt on.

## Consequences

- Good: no row off the characteristic was left in the circuits made to look for them (the numbers
  are in the pull request), and a run in which no element was ever in doubt is the same to the
  last bit. A run in which one was changes, mostly by rounding.
- Bad: a run can stop where the old acceptance passed. Where the stage has no solution that is
  right. But some circuits with a solution stop too: with E206 in the dc initialization beside
  nearly ideal diodes and, rarely, where only large resistances hold a node (there the old state was
  right); rarely with E205 where only large resistances hold a node, with or without inductors beside
  them (fewer since [ADR 0051](0051-a-long-search-takes-in-all-the-rounding.md)), and once beside a load whose current depends on the voltage. In a part solved by sums the right
  segments can lead to a matrix beyond the limit of 1e12 in the steps, and the run stops with E208.
- Bad: runs that were right stop where resistances of 1e-9 Ω to 1e-5 Ω split nodes beside sources of 1e6 V to 1e13 V. Of 9,000 such dc
  circuits 9 stop with E205, because the segments do not settle within 50 solutions at t = 0 or t = 0+ of a part solved by sums, and
  1 with E200 at t = 0. In 10,000 circuits with ordinary values there was none.
- Bad: the limit of the estimate rarely stops a run (E205) that was right: 1 of 40,200 random circuits, whose
  segments pass only with a larger estimate. Without the limit wrong segments passed as well, with up to
  1e35 V in the first row.
- Bad: where the second solution at t = 0+ gives no answer, the nodal equations end the stage unconfirmed (without
  a warning at the time of this decision; since [ADR 0039](0039-say-where-a-run-went-on-without-an-answer.md) with W226). A run that stopped with E205 before can now go on in this way after a doubt and be
  wrong: one random circuit was off by 13 % in the voltages of the first row.
- Bad: half steps after a failed trial can lose a run. The trial leaves out the switchings and the
  breakpoints of waveforms, so a run with one in its first two steps may settle without half steps
  and stop with them. One circuit was made that does; two others are right only with half steps.
- Bad: another solution with a new factorization for every stage in doubt, and after 20 solutions
  one more per branch that misses its segment.
- Not chosen: accepting in the dc initialization. It gave steady states off by up to 460 times the
  largest current, and the first stage does not correct the voltages of the capacitances.
- Not chosen: only dropping the acceptance. It stops runs whose solution lies on a breakpoint.
- Not chosen: a bound from the condition estimate in place of 1e-6. In circuits that only large
  resistances hold, it let every wrong segment pass that the old bound had let pass.
- Open at the time of this decision: the narrow bounds, 1e-12 of the largest |x| of the table, could hold a wrong segment by as
  much (#364). Since [ADR 0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md) they are the rounding of x, and a doubt adds it once more.
- Limit: a dc solution is not refined without a doubt (#365).

## Decided by and use of AI

The maintainer decided on 2026-12-24, after three independent reviews of the design: to implement
it with the refinement at t = 0+, the estimate of the rounding of the equations and the corrected
account of the half steps; to accept that some circuits stop that did not; and to change the
expected answer of the test `a_solution_on_a_breakpoint_is_accepted_in_either_segment` to a
contradiction from "agrees" to "in doubt". AI carried out the investigation, the prototypes, the
measurements and the implementation, and drafted this page; another AI session reviewed the
design. The maintainer has not reviewed the wording of this page.
