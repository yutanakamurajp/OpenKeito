# 0061. A solution of twice the precision tells on which side of a breakpoint an element is at the start

Status: Accepted

## Context

Where the dc solution puts an element at the end of its segment with a flatter one beside it, the flatter one is tried
([ADR 0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md)). That page left limits in which the start stayed wrong without a warning:

- The right-hand side adds the intercept of a very steep segment (1e6 A) to a current of 0.2 A and loses what decides the side (#448).
  The refinement does not see it, as it takes the right-hand side for exact.
- Where the wrong current is smaller still, the voltage rounds to the breakpoint itself or a little to the other side. Then the side says nothing.
- An element that had come back to its breakpoint was not tried again at that breakpoint, also where others had moved since. So the
  start depended on the order of the components (#452).
- Elements that really are at their breakpoints used up the 50 tries.

## Decision

1. Where an element is near the end of its segment with a flatter one beside it, the solution x is completed by a second part `lo`. Its residual has
   twice the precision and takes in what the intercepts and the sums of the right-hand side leave out by rounding.
   x + lo tells the side also where x is the breakpoint to the last bit. It is used for this question only: the start
   keeps x.
2. The answer counts where the distance to the breakpoint is above what x + lo can miss: the rounding of its residual, carried to
   the voltage of the element by one solution with the transposed factors, its last correction and the rounding of `lo`.
3. Elements for which it counts are tried first. Those that are at the breakpoint within the rounding of their voltage are tried
   after them, as before. Where the corrections do not shrink, the refined solution judges, as before.
4. No choice of segments of all elements is accepted twice in a start. This takes the place of the memory of the breakpoints left (0050, 7.) and ends the
   search as well. The turns of the elements and the 50 tries stay.
5. W227 comes whenever the 50 tries are used up, and names what is left over.
6. Where no try is left to make and x + lo still puts elements on the other side, W229 names them. The start stays.
7. Beside a dependent source nothing is tried (0050, 8.), but W229 is given there too: it takes no try, only the look of 1. and 2.

This replaces the points 5., 6. and the first sentence of 7. of ADR 0050.

## Alternatives not taken

- **x + lo without what the intercepts leave out.** In about 12,000 random circuits 1,547 right starts got a W229.
- **x + lo without the bound of 2.** 951 right starts got one.
- **The memory of 0050, 7. in place of 4.** One right start in the same circuits became wrong and one went to a point
  other than the one that the charge of its capacitors gives.
- **No W229 beside a dependent source.** In 17,000 runs of an independent check with random circuits that have one, 76 starts that were off by 1e-3
  of the largest voltage or more had no warning at all without it, and 2 with it.
- **A solution with factors of twice the precision.** It would answer where the corrections do not shrink too, at the cost of a factorization of its own.

## Consequences

- Good: in the same 24,000 unused circuits as in [ADR 0060](0060-measure-a-point-of-the-dc-path-by-its-own-circuit.md), 22 of the 43 starts that were off by more than 1e-6 of the largest voltage are right now. In
  34,300 circuits of 5 other kinds the wrong ones went from 65 to 51. No start that was right became wrong or stops, also not in 4,000 circuits in 5 more orders of their components each.
- Good: the circuit of #448 starts right in both orders of its components.
- The circuit of #452 already started right in both orders since #483 and #502. It is a test now.
- Bad: a start with an element near a breakpoint takes 2 to 12 more solutions for each settled solution and one for each such element. Factorizations are added
  only by tries that the old rule did not make: 0.01 % fewer in all over the 24,000 circuits, 2.5 times in the worst one, with 4.9 % more solutions in all.
- **Limit: elements that hold each other.** Two arresters from one node with the same end, a steep and a flat one, stay there:
  with either one alone in its flatter segment the other brings the solution back. W229 says so now; before there was no warning. It came in 30 of the 24,000 circuits. In 11 of them the
  voltages are right all the same, within 1e-12, as the current on the wrong side is too small to show.
  19 starts that are off, or at a point other than the one that the charge of their capacitors gives, have no warning at all.
- **Limit: many steep arresters that only large resistances hold.** Each is put into its flatter segment on its own, with a solution after each, so the
  start takes longer, once for a run: 0.63 to 2.13 ms with 20 of them and 1.05 to 6.82 ms with 40, measured on one PC. Before, they started
  42.1 V off without a warning; now they are right. With 80 the 50 tries end first: some are left 42.1 V off, with W227.
- **Limit: converters.** x + lo solves the equations with the current of the converters linearized at x.
- **Limit: a start that does not last** (#452). A start that the least disturbance leaves is not changed. It has no warning in a run shorter
  than the time in which a disturbance grows by a factor of e, nor in any circuit with a dependent source on the dc part.
  [ADR 0045](0045-search-again-for-a-dc-start-only-where-there-was-none.md) decided both, and this change keeps them.
- **Limit: t = 0+ and the steps** keep their rule (#447). 3 of the 34,300 circuits, whose start was off by 2e-4 to 0.46 of the largest voltage, stop
  at t = 0 with E200 now. No capacitance holds their nodes.
- Good: beside a dependent source a start on the wrong side no longer passes in silence. In the 17,000 runs above W229 came with 6 of 13,733 right
  starts, none of them with ordinary values. Of the smaller errors, from 1e-6 to 1e-3 of the largest voltage, 60 of 93 still have no warning. The results and the counts of
  factorizations and solutions are the same with and without it.
- The 51 examples and 3 benchmark models give the same bytes and counts.

## Decided by and use of AI

The maintainer decided on 2026-12-30 to take this change in, with a separate check, the tests on Windows and Linux and a comparison of the run
times as conditions, and to leave the last limit but one as ADR 0045 has it. The maintainer decided on 2026-12-30 to give W229 beside a dependent source too, and
to change what the test `nothing_is_tried_beside_a_dependent_source` expects from no warning to W229.
AI found the causes, made the measurements, the change and its tests, and drafted this
page. The maintainer has not reviewed its wording.
