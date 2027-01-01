# 0051. A search that does not end takes in all the rounding before it gives up

Status: Accepted

## Context

The common search over the segments stops after 200 solutions, and the run with E205. In a stage with a doubt
its bounds take in the rounding ([0023](0023-search-again-where-the-segment-of-an-element-is-in-doubt.md)). Where only
large resistances (1e5 Ω and more) hold a node beside large sources, it could still go round without
end, in circuits with one solution (#388), for two reasons:

- No element was ever in doubt, so the bounds stayed narrow, and rounding sent two elements to and fro.
- The segments decide which numbers the right-hand side of a node adds up. What that sum loses moved the node
  by more than the bounds, and no refinement of the solution brings it back.

## Decision

After 100 solutions, half of the limit, the search does all that it can about the rounding:

- its bounds take in the rounding of the terminal voltages, and the estimate of the rounding of the equations, without
  a doubt too;
- every solution is refined until it settles, against a right-hand side that keeps what its sums lose, as in a
  part [solved by sums](0017-solve-weakly-held-nodes-by-sums-at-the-start.md); so are the nodal equations at t = 0+.

The estimate stays in use. A part solved by sums has these steps from its start and no estimate, as before.

## Consequences

- Good: a search that ends within 100 solutions is the same to the last bit. So are the 54 example and benchmark
  models, in which none is longer.
- Good: of 6,000 random circuits made to be hard, 8 more complete, of 5,000 with other seeds 1, and of 8,000 with
  nodes that small resistances join 45. None of these, of 10,000 circuits with the values of real dc systems, or of 4,500 with
  lines, transformers, dependent sources and moving sources, stops that did not. The rows of a run that completed before are the same.
- Good: no segment was found wrong. Of the 54 circuits that now complete, 10 are off by more than 1e-6 of the largest
  current: in the first row, which the run wrote the same before it stopped (#365), or by less than the rounding of
  the largest source.
- Good: an independent check made 48,000 circuits of its own. 124 searched longer than 100 solutions; 111 of them complete now, none
  in a wrong segment. No other circuit changed, and none stops that did not.
- Limit: it does not end every search. The other 13 of the 124 still stop, 12 with E205 and 1 with E208.
- These counts are from before [ADR 0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md), which moves some starts by
  rounding. With both, 53 of the 54 and the same 111 of the 124 complete. The one of the 54 (a source of 5.5e14 V) stops with E205 at t = 0, as it does
  without this decision, and one of the 13 completes.
- Both widths are needed. The estimate counts for no more than 1e-6 of the largest |x| of the table, so at nodes of 6e9 V and more
  it can be less than the rounding of the voltages: without that one 27 of the 111 stop again.
- It helps circuits with extreme values: the median voltage of the nodes of the 111 is 1e11 V, and 5 of them stay below 1e6 V.
- Bad: a stage that has no solution costs more before it stops, up to 100 solutions with several steps of refinement each.
- Limit, accepted: a run that stopped with E205 can now complete with wrong small currents and without a warning. Where a small
  resistance joins nodes at a high potential, the last digit of their voltages makes a current in it (1.3e-8 A in 4.6 mΩ at
  500 kV), and elements beside it with smaller currents can be solved in a wrong segment. The rounding of the voltages is
  the cause, not this search: in 95 of 97 circuits made in this way, none with a search of more than 100 solutions, the voltage across an
  element was off by more than 1 % in some row, the same rows as before. Of 63 with a longer search, which all stopped
  before, 42 now complete with such a row, 40 without a warning. The voltages to gnd are within 1.2e-5 of the largest.
  Open in #461 ([numerical-method.md](../numerical-method.md#finding-the-segment)).
- Limit left in place: the dc initialization has no common search and stays as it is (E206).
- Not chosen: this from the first solution on. It changes the last digits of runs that are right.
- Not chosen: the refinement without the estimate, as in a part solved by sums. Of 15 long searches in 2,500 circuits
  with joined nodes, 9 then end; with both, 15; with wider bounds alone, 12; with the refinement alone, 7.
- Open: 100 is half of the limit and not derived. Without rounding no search was seen to take more than about 30.

## Decided by and use of AI

The maintainer decided to implement the design after an independent review of it. The maintainer decided on 2026-12-27 to
merge it with the limit of the small currents (#461) accepted. AI found the causes, made the
change, its tests and the measurements, and drafted this page; another AI session reviewed the design. The
maintainer has not reviewed the wording of this page.
