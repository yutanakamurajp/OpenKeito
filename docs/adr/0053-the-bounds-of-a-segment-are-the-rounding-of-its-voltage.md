# 0053. The bounds of a segment are the rounding of its voltage, not a part of its table

Status: Accepted

## Context

A piecewise-linear element stays in its segment while its voltage misses the end by a small allowance, because rounding puts a
solution on a breakpoint on either side of it. The allowance was 1e-12 of the largest |x| of the table. A table of a diode that ends at
±100 kV so allowed 1e-7 V, which in a segment of 1e9 S is 100 A that are not on the characteristic. The run completed with such a row
and without a warning (#364). Ordinary rectifiers were off by up to 50 % of the largest value, by the ends that the user had
given a table and not by the circuit.

## Decision

1. The allowance is the smaller of the old one and the rounding of the argument, 4 ε (|s| (|v_a| + |v_b|) + |d|) with x = s v + d,
   the potentials v_a and v_b of the terminals, and ε = 2.2e-16. It is the rounding that [ADR 0023](0023-search-again-where-the-segment-of-an-element-is-in-doubt.md) adds
   after a doubt, so there is no new constant. After a doubt it is added once more.
2. It holds wherever a segment is accepted: in the steps and at t = 0+ for the resistor, the gapped arrester and the saturable
   reactor, in the dc solution and on its path (ADR 0027, 0045), and in the common search (ADR 0015, 0051).
3. The look for elements at the end of a steeper segment (ADR 0050) keeps the old distance. It only chooses what is tried. The
   distance of a doubt, 1e-6 of the table, stays too.

## Alternatives not taken

- **The distance to the neighbouring breakpoints instead of the largest value.** In a table of two lines these are its ends.
- **A bound from the slope of the segment, as a current.** Nearly the same results, with one more rule for the slopes.
- **Keep the bounds, check after the solution, and solve again or stop.** As many runs stop newly. Giving out the old
  value instead of stopping keeps errors of up to 0.16 of the largest value.
- **Go back to the old segment where the matrix of the new one cannot be solved, and judge again by a refined solution.** 7 of 10 runs that
  were right and stopped in the review would go on. It is about 40 lines more, and two runs that were wrong by more than 1e-3 would go on wrong.
  The independent check tried two more forms: judging the refined solution by the same narrow bounds, and searching with the old bounds and accepting only a refined solution within the narrow ones.
  Both start only 3 of the 6 of the table below. The first, on 98,550 runs, lets two go on that are off by 0.36 and 0.31, and puts two that are right now off by 2e-3 and 4e-3 without a warning: a wrong
  solution can lie within the rounding of a breakpoint, so its voltage does not tell it from the right one.
- **Refine the dc solution without a doubt too** (#365). It is another fault, with errors in leakage currents, and stays a documented limit.

## Consequences

Before and after, random circuits with new seeds against an exact solution of the same difference equations (more than 1e-3 of the largest value off; "right": within 1e-6):

| | runs | off by more than 1e-3 | stop newly | of these right before |
|---|---:|---:|---:|---:|
| ordinary: rectifiers, machines, lines, weakly held nodes, reactors, arresters | 6,520 | 220 → 3 | 0 | 0 |
| made to be difficult | 18,550 | 326 → 94 | 15 | 0 |
| the same kinds with more seeds, these 18,550 included | 98,550 | not judged as a whole | 83 | 8 |
| in which ADR 0050 or 0051 acts | 4,305 | not judged as a whole | 6 | 6 (first row) |
| dc circuits made like these 6, wide range of values | 9,500 | 117 → 77 | 20 | 12 |
| the same, realistic values | 7,500 | 20 → 9 | 0 | 0 |
| dc starts in which ADR 0045 acts or could | 10,000 | the same output | 0 | 0 |

- Good: no run that was within 1e-3 is off by more now. Three that were within 1e-6 are off by up to 2.2e-6; in two of them the row it was compared with was the wrong one.
  In the 3 ordinary ones left the potential of a nearly floating part is off as a whole. (26 trapezoidal runs that start their phases differently, ADR 0038, are left out:
  the exact solution does not have that start. Their output is the same as before.)
- Good: no example or benchmark model changes, nor its counts, nor did 900 random runs with arresters and saturation.
- Bad: runs stop that did not, with E208 or E200. An element whose solution lies nearly on a breakpoint leaves the **right** segment where the
  error of the solution is larger than the rounding of the voltages, and the matrix of the other segment cannot be solved. That
  is where only large resistances, or no capacitance, hold a node, or resistances of a few nΩ split it. The 12 that were right had nothing but insulations above about 1e12 Ω to gnd, or
  such a split, and an element within 1e-10 V of a breakpoint (one within 7e-9 V).
- Bad: beside a very steep segment the rounding of the voltage is still a visible current. Where only a high resistance holds the node to gnd, its voltage stays off: by 0.011 and 0.0010 of the largest in two
  rectifiers with slopes of 8.3e5 S and 5.8e3 S (1.0 and 0.38 before).
- Bad: where only capacitances hold the potential of a part, the rounding of the equations moves it from step to step. An arrester at
  its breakpoint hid that with a small current of the wrong sign, and does not any more: 1 of the 4,305.
- An element that a start leaves at a wrong end (more than the 50 tries of ADR 0050) leaves it in the first step. That is one more factorization
  for each, once: 4,004 in place of 3,053 with 950 of them.
- Bad: every check of a segment computes the rounding from the voltages of the terminals. Of 57 models three take more than 1 % more instructions per step: a saturable
  reactor 1.65 %, an arrester 1.48 %, the inrush of a transformer 1.12 %. The time per step is 1.7 % longer for the arrester and 0.3 % for the other two (#481).
- Bad: a start from the steady state in which an arrester lies on a breakpoint can take several times as many factorizations (#479). Where the error of the solution
  is larger than the rounding of the voltage, the arrester leaves its segment, is sent back, and so on up to the limit of 50 solutions; the path of ADR 0027 then settles it. In 1,341 random circuits
  with arresters on a breakpoint the solutions with a factorized matrix are more than 3 times as many in 12 and more than 1.5 times in 24. Small ones among these take 58 to 167 factorizations in place of 9 to 14, one
  with 960 arresters and 5,040 components 4,288 in place of 289. With the dense solver that its model asks for this one ended within 90 s before and does not within 400 s now; with `sparse` it ends. The values
  agree. No example or benchmark model is among them, so their counts do not show it. [ADR 0056](0056-leave-out-the-rounds-of-an-iteration-that-comes-again.md) leaves out the rounds: 17 to 47 in the small ones, but still 3,862 with 960 arresters.

## Decided by and use of AI

The maintainer decided on 2026-12-25 to implement this and to accept that some difficult circuits stop that did not. On 2026-12-28, with the numbers above at hand, the maintainer
decided to accept that extreme circuits stop newly, also some that were right, and to document it as a limit. The maintainer decided on 2026-12-28, too, to take the change in with the slower
starts as a documented limit, and to make them lighter in a change of its own (#479); and to accept the instructions added to each step, and to try a lighter form separately (#481). AI made the design, the measurements, the change and its tests, and drafted this page; a separate AI session
reviewed the design. The maintainer has not reviewed the wording of this page.
