# 0022. Under the trapezoidal rule, the two steps after a corner of a source take three stages that use no derivative from before it

Status: Accepted

## Context

At a corner of a source waveform (a point of a `table`, the corners of a `ramp`, the start of a
`double_exponential`) the derivative of every quantity that follows the source faster than the
step jumps. The trapezoidal rule starts the next step with the derivative from before the
corner, and does not damp such a quantity. The current of 1 mΩ into 0.1 µF beside 10 Ω so went
on at 2.00 and 6.00 A in turn for 4.00 A, at 10 µs and without a warning; at other steps two
corners happened to cancel (#325). The alternation also makes current zeros that are not there,
at which diodes and thyristors open. [ADR 0016](0016-settle-again-with-the-sources-at-the-instant.md)
left this open.

## Decision

Under the trapezoidal rule:

1. A part of a step that starts less than two time steps after a corner of an independent source
   is solved with three stages of one diagonally implicit Runge-Kutta method, which uses no
   derivative from before the part
   ([numerical-method.md](../numerical-method.md#the-steps-after-a-corner-of-a-source-waveform)).
   With `"switching": "grid"` the step that holds the corner is solved so too.
2. Which parts these are follows from the time alone. No state is kept, and the size of the jump
   does not count.
3. After a switching action the backward-Euler half steps come first, as before. After a corner
   the three stages come before the half steps of ADR 0016.
4. A part shorter than 5 % of a step keeps the half steps, so that the largest stage coefficient,
   and with it the check E139, stays as it is.
5. The search for a zero crossing reads the solution after the second stage as well.
6. All that lines join follows one table of corners, so that a circuit takes the same steps solved
   whole and divided at its lines.
7. With `"switching": "grid"`, all that lines join to a line whose travel time is exactly one step
   follows no corner, and keeps the steps and the rows it had. That is an artificial line
   ([ADR 0010](0010-artificial-one-step-line-for-explicit-decoupling.md)) and a `bergeron_line` with
   such a mode, by the test that also decides whether the parts take their own switching steps
   (`LinkEnds::apart`). With `"interpolated"` these circuits take the three stages. Circuits with
   longer lines and with frequency-dependent or phase-domain lines take them with both.

2S-DIRK does not change.

### The coefficient

Order 2 for the state, order 2 for the derivative of a quantity that the circuit fixes, and one
stored derivative per element leave four solutions:

| γ | Second stage at | Overshoot | |
| --- | --- | --- | --- |
| 0.18555 | 0.543 | 0.8 % | taken |
| 0.22438 | 0.833 | 14 % | |
| 0.41953 | 0.212 | 14 % | the second stage lies before the first |
| 0.90618 | 1.66 | 0 % | the second stage lies beyond the step; the error is more than ten times as large |

## Alternatives not taken

- Backward-Euler half steps over the same two steps: of first order for the current of a
  capacitance across a smooth source, whose error the trapezoidal rule then keeps. In 1446
  circuits (10 µs, `"interpolated"`) 520 got better and 689 worse, against 623 and 2 with the
  three stages.
- 2S-DIRK over the same two steps: the same weakness, 559 better and 128 worse.
- Stages that depend on the size of the jump, to save solves in fine tables: a linear circuit
  would no longer superpose.
- A table of corners for every part of a divided circuit, from its own sources: with `"grid"` the
  rows then differed from those of the whole circuit in 29 of 40 circuits with two lines, by more
  than 1 % in 21. They did not before, and do not with one table.
- The three stages also in a circuit with an artificial line under `"grid"`: more circuits got
  worse than better, and an alternation that was not there before is harder to notice than one
  that stays. Of 300 circuits 96 got better and 136 worse near the source, 9 and 53 beyond the
  artificial lines; of 500 others, made by the reviewer, 112 and 92, and 39 and 122. Circuits with
  one artificial line gained; those with two in a row or three in a triangle lost.
- The three stages with an ordinary line of exactly one step, but not with an artificial line: the
  two are the same line (the rows of 200 pairs of circuits agree to 4e-13), and the steps would
  depend on how it is written. The losses are the same too: of 120 circuits 27 got better and 22
  worse near the source, 11 and 23 beyond the lines, where an alternation of more than 5 % went in 2
  and came in 15.
- The steps of before with a frequency-dependent line under `"grid"` too: of 120 circuits 57 got
  better and 1 worse near the source, 4 and 1 beyond the line. With lines of 1.02 to 1.98 steps it
  was 47 and 3, 3 and 12.
- The steps of before in such a circuit under `"interpolated"` too: it would give up far more than
  it saves (208 better and 28 worse near the source, 43 and 21 beyond, of the 300; 200 and 13, and
  77 and 72, of the 500).
- No half steps of ADR 0016 at all under the trapezoidal rule: the same results in the circuits
  tried, but it would also change instants that are no corner.

## Consequences

- Good: the circuit of #325 gives 4.00 A at 10, 5, 2 and 1 µs. Of 1400 circuits with a closed form
  258 were wrong and none is. Better means a mean error more than 1.5 times smaller, by more than
  0.1 % of the largest value:

  | Circuits, trapezoidal rule, 10 µs | Better | Worse |
  | --- | --- | --- |
  | Linear, `"interpolated"` | 1239 | 2 |
  | Linear, `"grid"` | 1745 | 36 |
  | One diode, 2000 circuits, `"interpolated"` | 1125 | 5 |
  | One diode, 2000 circuits, `"grid"` | 223 | 36 |
  | A zero crossing just after a corner, 2400 circuits, `"interpolated"` | 1205 | 16 |
  | The same, 1200 circuits, `"grid"` | 169 | 98 |

- Good: the rows of the 54 examples and benchmark models as they are do not change, under both
  methods and both kinds of switching.
- Bad: four to six more solves per corner, and about three times the solves for a table with a
  point in every step. The run time has not been measured.
- Bad: at the far end of a line the alternation remains, and with `"grid"` more circuits get
  worse there than better (45 against 20 of 300; 14 against 63 with `"interpolated"`). An
  alternation that was not there before can go on to the end of the run. Before, the errors of
  two corners could cancel at the far end too.
- Bad: with `"grid"` the rows after a corner can look worse in a circuit that switches, because
  the reverse current until the next grid point is no longer hidden by the alternation.
- Bad: with `"grid"` the alternation of #325 remains, without a warning, in a circuit with a line of
  exactly one step. In 71 of 300 circuits with artificial lines it was more than 5 % of the largest
  value near the source;
  the three stages would have removed 26 of these and added 25 others. It remains also in what
  ordinary lines join to such a circuit. 2S-DIRK, or `"interpolated"`, is the way out.
- Bad: when the steps with switching are solved over the whole circuit, the stages of a step are
  those of the whole matrix, and the corners of one circuit change the rows of another that nothing
  joins to it. They did not before with `"grid"`. `solver.switching_whole_reason` in the summary
  tells when that is so. It is with `"partitioning": "off"`, but also with `"auto"` when two
  parts of the model are joined by an artificial line, an ordinary line whose travel time is
  exactly one step, or a frequency-dependent or phase-domain line, or for another of the reasons in
  [numerical-method.md](../numerical-method.md#parts-of-a-circuit-that-are-solved-on-their-own).
  With `"off"` the rows of the circuit without a corner changed in 60 of 60 models, by more than 1 %
  in 21 and by 14 % at most. A circuit with a line of exactly one step so keeps its rows
  (decision 7) only where no circuit apart from it has a corner.
- What the corners of a circuit apart did to a circuit with a line, with `"grid"` and `"auto"`, of 60
  each; the reference is 2S-DIRK at 1/100 of the step:

  | Its line | Its source | Better | Worse | Both |
  | --- | --- | --- | --- | --- |
  | Frequency-dependent | sine from 0° | 33 | 3 | 0 |
  | | sine from 30° | 41 | 5 | 0 |
  | | table with corners | 6 | 12 | 0 |
  | Artificial | sine from 0° | 60 | 0 | 0 |
  | | sine from 30° | 29 | 1 | 0 |
  | | table with corners | 26 | 11 | 5 |

  The rows of the tables include the three stages after the corners of the circuit itself for the
  frequency-dependent line. In other circuits with artificial lines and corners of their own 9 got
  better and 24 worse. In one circuit with a frequency-dependent line the mean error of a current
  grew from 0.067 to 0.289 of its largest value, because a wave arrived in the last step that
  followed a corner of the other circuit; with those corners one or two steps later it was 0.096 and
  0.068. The way out is a model for each circuit, or 2S-DIRK.
- Two tests changed with the decision. `a_controlled_source_one_step_ahead_gives_the_same_rows`
  solves both circuits as one part under the trapezoidal rule with storage, and a double
  exponential is held against its closed form there. The expected value of
  `the_half_steps_after_a_corner_last_to_the_end_of_the_step_or_of_the_next_one` is that of the
  three stages under the trapezoidal rule. No tolerance changed.
- Open questions: treating the arrival of a corner at the far end of a line as a corner (#362);
  the same alternation after a switching action and after a controlled source (#363).

## Decided by and use of AI

The maintainer decided on 2026-12-24, after two reviews of the design by other AI sessions,
to implement it, to change the two tests, to leave #362 and #363 for later, and, after the review
of the implementation, to leave circuits with an artificial line as they were under `"grid"`. On
the same day, after a further measurement, the maintainer decided to do the same with an ordinary
line of exactly one step, to keep the three stages with frequency-dependent lines, and to accept the
effect of circuits that nothing joins and describe it. AI carried out the investigation, the
design, the measurements, the reviews and the implementation, and drafted this page. The maintainer
has not reviewed the wording of this page.
