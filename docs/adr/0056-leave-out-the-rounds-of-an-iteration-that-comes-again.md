# 0056. Leave out the rounds of an iteration that comes again

Status: Accepted

## Context

The iteration of the operating points can go round: an arrester on a breakpoint leaves its segment by the error of the solution, comes back, and leaves it again
([ADR 0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md)). Nothing new happens until the 50th solution, where another search takes over. These rounds
are the larger part of the factorizations that #364 added to some starts from the steady state (#479): 9 to 14 became 58 to 167 in small circuits.

The search that takes over begins from the solution the iteration ends with. Stopping the iteration as soon as it goes round would let it begin from another one, and the run could end differently.

## Decision

1. An iteration is a function of its solution, of the states of its elements and of whether an element was in doubt. Where all of these are, to the last bit, what they were after an earlier solution, the
   solutions between the two come again. Then as many whole rounds as fit before the limit are left out: the count of the solutions moves on, and the iteration goes on **in the same phase** to its limit. It ends as with all of its
   solutions.
2. Each solution is compared with one earlier one only, that after the 4th, 8th, 16th or 32nd solution of the same fifty.
3. The dc solution starts its iteration anew after 50 and after 100 solutions. What was seen before that is forgotten: a round that reached back over it would not be one.
4. It holds in the dc solution before it takes the path of [ADR 0027](0027-constant-current-segments-in-the-dc-solution.md), and in the iteration of a stage where all elements that have an operating point are piecewise linear. Other elements
   keep states that are not compared.
5. The solutions left out count toward the limit and in `max_operating_point_iterations_per_stage`, which tells how far a search went. They do not count in `factorizations`, `solves` and `operating_point_iterations`, which count work done.

## Alternatives not taken

- **Stop at the first solution that comes again.** The search after the limit would begin in another phase.
- **Accept an element that comes back to its breakpoint** (within the bounds of before #364). It would also help the circuit with 960 arresters (4,288 → 489 factorizations). The independent review found a counterexample:
  in a dc circuit with a dependent source, whose solution is within 3e-13 of the exact one now, it gives 98.72 V in place of 35.69 V, without a warning. Of 10,050 dc circuits built to provoke it, each a group of arresters behind a high resistance and one dependent source, 78 became wrong by
  more than 1e-3 of the largest voltage, by up to 30 times that voltage. It was dropped.
- **Compare with every earlier solution.** It finds a round a few solutions earlier and keeps up to 50 solutions and states of all elements.

## Consequences

Compared with the version before, to the last bit in every file but for the times and the counts of work:

| Random circuits | runs | different | factorizations |
|---|---:|---:|---:|
| dc starts with arresters, limiters, diodes, half with converters | 16,980 | 0 | 5.00 M → 1.96 M |
| dc starts with dependent sources and diodes, half with other tables | 27,890 | 0 | 1.16 M → 0.56 M |
| steps with arresters, saturation, diodes, thyristors, switches, lines | 7,200 | 0 | 2.09 M → 1.62 M |
| machines, converters and rectifiers of the examples with arresters and saturation | 2,204 | 0 | 0.138 M → 0.129 M |
| circuits of the comparisons of ADR 0053 and of the study of #479 | 47,576 | 0 | 1.48 M → 1.12 M |

12,000 of the starts have seeds that no earlier study used. No run took more factorizations. The 54 examples and benchmark models are the same with both methods, `grid` and `interpolated`, on 1, 2 and 4 threads, and so are their counts of work.

- Good: of the 24 circuits of #479 that took more than 1.5 times as many solutions, 16 take fewer factorizations: 13 small ones 17 to 47 in place of 58 to 167 (9 to 14 before #364). The other 8 do not go round; they took 5 to 15. Of 1,341 random circuits with arresters on a breakpoint 1 takes more than 3 times as many solutions
  as before #364, and 21 more than 1.5 times (12 and 24 without this change).
- Good: a start that ends with E206 because nothing settles gets there with fewer factorizations too.
- Bad: the circuit with 960 arresters gains little, 4,288 → 3,862 factorizations (289 before #364), and with the dense solver it still does not end within 400 s. The rounding alone moves this count: with the source changed in its 15th digit it lies between 398 and 4,356 (398 and 4,548 without this change). Most of its work is on the path from breakpoint to breakpoint and in the trials of ADR 0050, not in rounds.
- Neutral: the number of factorizations in the text of W224 counts those that were made. Where rounds are left out it can be smaller.
- An iteration of a stage keeps a copy of its solution and of the segments of its elements at its 4th, 8th, 16th and 32nd solution; one that settles in three keeps none. A step of the 54 models takes as long as before (−1.5 to +1.1 %).
- The small starts take 24 to 61 % less time, still 1.3 to 2.5 times that of before #364. That with 960 arresters takes 10.0 s in place of 10.9 s, in one run each of a count that the rounding moves, and took 0.25 s before #364.

## Decided by and use of AI

The maintainer decided on 2026-12-28 to take in this form, with the starts anew kept apart, and not the one that accepts an element at its breakpoint. AI made the design, the measurements, the change and its tests, and
drafted this page; a separate AI session reviewed the design and found the counterexample and the starts anew, and checked the change on 80,000 circuits of its own, all the same to the last bit. The maintainer has not reviewed the wording of this page.
