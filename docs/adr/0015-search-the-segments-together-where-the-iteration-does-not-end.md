# 0015. Where the iteration of a stage does not end, the segments of a part are searched together

Status: Accepted

## Context

Every piecewise-linear element looks for its own segment, and all move in the same pass
([numerical-method.md](../numerical-method.md#finding-the-segment)). With several elements this
need not end: the run stopped with E205 although the stage had exactly one solution. There are two
causes. Newton's method can go around the same sets of segments for ever, from three elements on,
without any rounding (Ben Gharbia, Gilbert 2012). And where only small conductances hold some
nodes, the rounding of a solution can exceed the distance to a breakpoint. Circuits of 3 to 5
coupled resistors and of 2 diodes as two straight lines, in
`crates/openkeito-core/tests/segments_together.rs`, show both.

## Decision

When the 50th further solution of a stage does not settle, the segments of all piecewise-linear
elements of the part are searched together, with refined solutions and steps to the smallest
co-content along the line; where that fails, the run stops with the E205 it would have
stopped with, and the search is not used in the trial of the start of a trapezoidal run.

## Consequences

- Good: such circuits run. The values agree with solutions in rational numbers and with a
  scoring from the recorded values alone.
- Good: a run that solved before is the same to the last bit, because the search begins only
  where the run would have stopped. The 51 examples and 3 benchmark models are unchanged.
- The trial of a start stops at its first error and then says nothing. A search in the trial
  settled it, and gave half steps to runs that needed no search (73 of 1077 circuits made for
  it, 4 of 3691 others, up to half of the largest current). So the trial does not search, and the
  start of a run that only the search solves may keep an alternation that a trial would find.
- A failed search leaves operating points moved. They are not put back: a list of what to put back
  is easily left incomplete, and twice it was. Instead a solution that failed the check cannot be
  checked a second time (the type `Solved`), a stage ends only with `Settled` or an error, and
  every caller stops the run at that error, or drops the circuit (the trial).
- Bad: 50 solutions are spent before the search begins. No bound on its own is proven; it
  stops after 200.
- Bad: in a circuit that is not passive the search can miss a solution, or find one that is not the
  nearest to the row before.
- Not chosen: another search for each element with refined solutions (does not end the cycles
  without rounding); following the path of the solution breakpoint by breakpoint (Katzenelson
  1965) and moving one element at a time by the least index (Murty 1974), whose number of
  solutions grew with the number of elements (up to 82 and 393 where this search took 19).
- Open questions: the wide bounds (1e-6) with which an element accepts its own segment can accept a
  wrong one when several move (#324). That is older than this decision and is not changed here.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to take this design up to the merge, and to have the
correction of the open question above (#324) designed as a separate change. AI carried out the
investigation, the prototype and the implementation, reviewed the design twice in a separate
session, and drafted this page. The maintainer has not reviewed the wording of this page.
