# 0040. Settle the diodes at the start by sums where rounding hides the solution

Status: Accepted

## Context

At t = 0+ one trial solution settles the states of diodes, thyristors and gaps. Its matrix was not examined
for a unique solution (E208): the factors of the nodal equations at t = 0+ are not, because C / ε and ε / L stand
side by side there, and the trial used the same factors.

Where a very small resistance (1e-11 ohm) joins nodes that only blocking resistances hold, rounding fixed that
solution, and it often had the wrong sign. The diode that should have protected a gap then saw a reverse voltage,
and the gap a voltage beyond its sparkover. In the smallest circuit (`tests/sums_at_start.rs`) a gap of 100 V
sparked over with no source above 70 V, and carried 18.5 A to the end of the run, without a warning (#412).

A test of the pivots does not find all such matrices: a weak conductance can spread over two pivots, 1.1e-6 and
7.7e-5, with a condition of 1e17.

## Decision

The trial at t = 0+ examines every matrix, and where one is refused, sums of the node equations
([ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)) give the solution that the states follow.

- The limit of the condition is 1e12, that of a part solved by sums, and not the 5.6e14 of a time step. With 5.6e14
  one trial of the search is solved by sums and the next, with a condition between the two, by the nodal equations and
  their rounding. The states then went round in a circle (E202), or a gap sparked over that was right before.
- A refused matrix on the way is enough, also when the last one passes: the segments followed its solution.
- Where the sums give no solution either, that of the nodal equations stays, as before.
- The first of the two passes at t = 0+ is solved before the controls act. Where it has no solution with the states
  found in this way, the controls and the gates are given the solution of the nodal equations, and the second pass starts
  from the beginning. W226 ([ADR 0039](0039-say-where-a-run-went-on-without-an-answer.md)) tells of it in a sentence of
  its own. Without a second pass the run ends with the error.

The trials after an action keep their factors. Sums there stopped 48 of 5,814 right runs.

## Consequences

The numbers are of random circuits with one to three resistances of 3e-12 to 3e-8 ohm, against the circuit with their
nodes joined. "Right" is within 1e-3 of the largest value of each column.

- Good: in 120,000 circuits the right runs went from 35,135 to 35,676. 386 runs that had stopped are right now.
- Good: the silent errors above half of the largest value fell from 727 to 609.
- Bad: the other 84 % of them remain, without a warning. The start is one cause of several.
- Bad: right runs stop. In the 60,000 circuits of the review it was 0.10 % (18 of 17,646), in all 120,000 it was
  28 of 35,135: 24 with E208 and 4 with E200. In another 60,000 circuits, drawn for the check of the change, it was 18 of
  17,623: 15 with E208, 2 with E200 and 1 with E202. In the 8 of the first 28 that were looked into, a switch closes
  at t = 0 by its control signal. The first pass, with the switch open, needs sums. ADR 0017 keeps that mark for the
  whole run, and the matrices after t = 0+ then have to stay below 1e12. All 8 are right where the second pass forgets
  the mark of the first (#427).
- Bad: 15 of the 35,135 right runs are off now. Against the circuit solved with a twentieth of the step, 7 of them
  are no farther off than before. Of the other 8, one is off by 46 times the largest value, with W226 (its controls were
  given a solution that rounding had fixed). The seven others have no W226: 0.15 and 0.021 of the largest value, and five
  below 0.005.
- With 1e-6 to 1e-3 ohm no right run stopped. In 30,000 circuits the right ones went from 23,819 to 23,848, and one passed
  the mark of 1e-3 (0.0009 to 0.0012). In another 20,000, one right run became wrong, with W226: a gap of 74.8 kV with
  101 kV across it sparks over now, and stays open in the circuit with the nodes joined.
- Unchanged: the 54 models of the examples and benchmarks, to the last bit.
- Not solved: rounding in matrices that pass (condition 1e9 to 5.6e14) and adds up, and the entry test of E208 after
  t = 0, which small pivots alone start (#428); zero crossings that the widened shortest part of a step moves, without
  a warning.
- Rejected: forgetting the mark of the first pass here. More runs are right, but in 30,000 circuits the right
  runs that became slightly wrong without a warning went from 1 to 8. #427 is to decide.

## Decided by and use of AI

The maintainer decided on 2026-12-26, after an independent review of the design: the change goes in with the points of
the review, although some right runs stop, and #427 and #428 are left for later. AI carried out the investigation,
the measurements and the implementation, and drafted this page; another AI session reviewed the design. The maintainer
has not reviewed the wording of this page.
