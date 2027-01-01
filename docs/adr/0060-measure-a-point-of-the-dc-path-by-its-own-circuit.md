# 0060. The dc solution measures a point of its path by the circuit it belongs to, and takes wider points only where no start is found

Status: Accepted

## Context

Where the iteration of the dc solution goes round, the solution is followed along a path from breakpoint to breakpoint
([ADR 0027](0027-constant-current-segments-in-the-dc-solution.md)). The breakpoints crossed at one point are remembered, and an element
that would go back through one of them by no more than the width of a point stays there. The width was 1e-9 of the
largest voltage of the whole solution. Two faults come from it:

- A circuit elsewhere that does not touch this one sets its width (#453). Beside a source of 1e11 V a grid of 400 V had points of
  100 V, and an arrester counted as at its breakpoint that was 100 V away: V(n) = -300 V in place of -200 V, in a longer run with W220 and else without a warning.
- 1e-9 is what the refinement may leave in one solution. The two solutions of the path at a breakpoint can be apart by
  more. The element then goes back and forth until the run stops with E206. Four components are enough: a source of
  800 V, a capacitor and two arresters.

## Decision

1. The width of a point is a part of the largest voltage of the connected set of the element: the nodes that its conducting
   paths join, as the refinement and the thresholds of the diodes already have them. The point has moved, and the breakpoints crossed are
   forgotten, where a voltage has moved by more than the width of its own set.
2. The part stays 1e-9. Only where every attempt has failed, the second search with the powers of the converters from 0
   ([ADR 0045](0045-search-again-for-a-dc-start-only-where-there-was-none.md)) too, and a path has ended without a solution, all attempts are made once more from the
   first states with 1e-8. Without that the run would stop with E206.
3. A start found with 1e-8 has to last (the look of ADR 0045) with every element within a point of its breakpoint in the flatter of
   its two segments. A converter that draws power is a negative conductance, and with it the solutions with the two segments
   can point at each other where there is no steady state. A wide point takes that for a breakpoint.
4. Beside a dependent source the look of 3. does not hold, and nothing is tried again.

## Alternatives not taken

- **1e-8 from the start.** It was the first choice, and simpler. In 48,000 random circuits of 12 kinds it took 23 that
  stop to the right start as well, but 3 right starts became wrong (by 6 to 10 % of the largest voltage), 3 went to a point that is no steady state, and 11 that
  had stopped started at such a point. All of these have converters that only arresters keep at their voltage.
- **1e-8 for forgetting the breakpoints alone, or for staying at one alone.** The first does not change any of the circuits that go back
  and forth. The second gives the same wrong starts as both.
- **2e-9 or 3e-9 from the start.** They take 2 right starts to points that are no steady state.
- **Points wider than 1e-8 where that fails too.** More circuits would start. It was not examined how far off they may be.
- **To forget only the breakpoints of the set that has moved.** In 26,000 circuits, many of two or three systems, it changed nothing.

## Consequences

- Good: of 24,000 random circuits of 12 kinds that were not used before, 10 start that had stopped, 9 of them right. The tenth starts at a point of a
  range of steady voltages, not at the one that the charge of its capacitors gives. No start that was right became wrong or stops, there and in 34,300 circuits of 5 other kinds.
- Good: a start no longer depends on a circuit that does not touch it. In circuits beside a source of 1e6 to 1e15 V (12,000), the wrong starts went
  from 103 to 20 and those at a point that is no steady state from 413 to 22.
- Bad: some of the starts beside such a source were right by accident: its large voltage made the points so wide that the path ended. They stop
  now, as such circuits do without the source: 1 of the 12,000 that was right, 4 that were wrong and 351
  at a point that is no steady state.
- Bad: a run that stops with E206 after a path takes longer to stop, up to about twice the factorizations (1.5 times on average over 846 runs, 1.99 at most).
- Bad: a circuit that goes back and forth by more than 1e-8 still stops.
- The 51 examples and 3 benchmark models give the same bytes and counts.

## Decided by and use of AI

The maintainer decided on 2026-12-30 to take this change in, with a separate check, the tests on Windows and Linux and a comparison of the run
times as conditions. The design at that time had 1e-8 from the start; points 2 to 4 came from the counts above while it was
implemented. The maintainer decided on 2026-12-30 to take the change in with them, in place
of 1e-8 from the start. AI made the design, the measurements, the change and its tests, and drafted this page. The maintainer has not
reviewed its wording.
