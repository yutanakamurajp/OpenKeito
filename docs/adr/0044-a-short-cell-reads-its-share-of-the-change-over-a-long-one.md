# 0044. A cell shorter than the one it reads takes its share of the change over it

Status: Accepted

## Context

Since 0.37.0 a line that has taken 8 actions reads its delayed waves under 2S-DIRK by a remap of
the solved cells ([ADR 0007](0007-line-reads-delayed-waves-by-cell-remap-after-lock.md)): every
stage of a cell (a step, or a part of a step divided at a switching instant) takes the values of
the same stage of the cells it covers one travel time back. The length of the two cells does not
enter. A short part that reads from within a whole step therefore sees the wave change by as much
between its two stages as over that whole step, however short the part is.

With `"switching": "interpolated"` a diode at the end of the line (#438) is then found to cross
zero in the part after its instant, opens there, is closed again at the same instant by the trial
solution that settles the states, and the rest of the step gives the same two values again. The
rest shrinks by a constant factor, so this ends 10 to 20 instants later at the shortest part, or
at the limit of instants (W270), in one step after another, for as long as the jump lives in the
waves. The two events are taken back, so the run shows none. An example of the issue took 23,897
factorizations in 1,000 steps, and 47 with the reading of 0.36.0.

The rows are wrong too. The state that the end of the step finds follows from the jump. The
numbers below are of two sets of random circuits with lines and diodes, solved at one step and
compared with solutions at 1/200 of it. Every circuit has a line and diodes, so the counts say
nothing of how often the error occurs in models of practice.

| Before this decision | Set A, of the design | Set B, of the review |
| --- | --- | --- |
| Circuits (travel times of the lines) | 16,066 (1 to 20 steps) | 7,997 (1 to 12 steps) |
| A conducting diode carries a current backwards in some row | 2,370 (up to 8.3 times the rated one) | 2,781 (up to 2.1 times) |
| A diode blocks a forward voltage in some row | 1,488 (up to 23 times the source) | 2,069 (up to 3.7 times) |
| One of the two, and no W270 | 2,354 | 2,582 |

0.37.0 to 0.39.2 behave so and 0.36.0 does not (its wrong runs have W270 and other causes). In the
released versions most of the wrong runs do warn: of 1,200 circuits of set B, 652 are wrong with
0.39.2, and 544 of these (83 %) have W270. The errors without a warning became the larger part with
the changes after 0.39.2 (462 of 560).

Circuits without a line and the trapezoidal rule are not concerned. `"grid"` does not read short
cells, so this decision does not change it, but it is no way around the error: there a diode at the
end of a line can carry a current backwards for many rows for a cause of its own (#443). The way
around it in a released version is `"method": "trapezoidal"` with `"switching": "interpolated"`; the
runs with W270 that this decision does not repair (below) can stay wrong with it.

## Decision

A cell of two stages that is shorter than the cell of two stages it reads, L_n < L_j, takes

    m + (L_n / L_j) (x_i - m),   m = (1 - g) x_1 + g x_2,   g = 1 - 1/sqrt(2)

for its stage i in place of x_i: the mean of the two values by the weights b of the method, and of
the distance from it the share that the length of the cell has in that of the other. A cell as long
as the one it reads, or longer, and cells of one stage read as before, to the bit.

The bound of ADR 0007 stays. The mean is the projection onto equal values that is orthogonal in the
inner product M of the bound (M 1 = b, so M 1 b' = b b' is symmetric), and a mixture of it and of
the identity with a share from 0 to 1 does not lengthen any pair of values.

Not chosen:

- The mean alone (a share of 0): fewer factorizations still, but 118 of 4,159 circuits get worse than
  before in place of 38.
- The square of the share, or the share for longer cells too: 51 and 67 get worse.
- The reading of 0.36.0: it has none of this, but lines that switch often grow without bound (#169).
- To look no more in the same step for the crossing of a diode whose two events were taken back: a
  diode that must open after all does so late. 396 of 2,076 circuits get worse, 752 in place of 434
  have a current backwards, and one gains 74 points of error in a current.
- A warning alone: the rows stay wrong.

## Consequences

- Good, in set A: no circuit has a current backwards, and one blocks a forward voltage (0.04 of the
  source, before too). W270 goes from 742 circuits to 0, and the factorizations from 1.36 to 0.77
  million; no circuit takes more than 1.26 times those before. 499 circuits get closer to the fine
  solution and 108 further from it.
- Good, in set B: one circuit has a current backwards (below), and two block a forward voltage in one
  row, just above the 0.2 % of the source from which it is counted. All three were wrong before. W270
  goes from 850 circuits to 1, and the factorizations from 4.17 to 1.98 million. 438 circuits get
  closer to the fine solution and 99 further from it.
- Bad: of the 108 circuits of set A, 42 lose more than 1 point of the largest value and 5 more than 5
  points (at most 7.7); at half the step 11 are still worse, and at a quarter 3. Of the 99 of set B,
  19 lose more than 1 point and 2 more than 5 (at most 17); at half the step 19 are still worse. This
  is not rounding: where a part lies within the cell it reads is not used, so the reading is of first
  order, as before, and the instant at which a diode switches moves by a part of a step. With the
  length of the line changed by up to 1 %, most of the circuits looked at stay on the same side. The
  mean error of either set falls a little.
- Bad: steps in which a diode opens and closes at one instant without an event stay: 0.45 % of the
  steps in circuits with lines, one instant and about 5 factorizations each (0.022 per step on
  average; 0.24 before, 0.004 with the reading of 0.36.0). The change over a whole step is carried
  from one whole step to the next, as the second order of the method needs.
- `pwm_inverters_8_divided` changes (10,299 to 10,301 factorizations; the root mean square difference
  from a solution at 1/50 of the step goes from 11.28 to 11.04 % of the largest values). The other
  53 models are the same to the bit.
- The growth of #169 does not come back: 7,440 circuits of lines with switches (4e4 steps), 2,700 with
  switches that carry almost nothing (1e5 steps) and 2,500 lines of the review do not grow.
- Not solved: wrong diodes stay where converters switch fast at a line. A third set, C, has 5,000
  circuits of set B's kinds with lines of 1 to 12 steps, driven by pulses of 0.02 to 1.6 steps, PWM
  with periods of 2.3 to 8 steps, dead time, or references limited at the ends of the carrier, and
  in 2,956 of them a rectifier at the far end of the line. Those with a current backwards, a blocked
  forward voltage or W270 go from 1,011 to 107 with this decision.
  - 101 of the 107 are among the 598 three-phase inverters with a rectifier at the far end of the
    line (all with dead time). In these 598 with a resistance and an inductance in place of the line,
    4 remain.
  - All 107 have W270: a step reached the limit of instants (80 in these inverters).
  - A shorter step helps but is no cure: 65 remain at h/2, 45 at h/4, 29 at h/10, and 8 at h/50,
    these with W270 only.
  - The trapezoidal rule is no cure either: 22 of the 96 that were solved with 2S-DIRK remain with
    it, and the other 11 were solved with it from the start.
  - The cause is not known. The circuits were made to show the error, so the counts say nothing of
    how often it occurs in models of practice.
- Not solved: the circuit of set B that keeps a current backwards (one row, 0.018 of the rated one,
  with W270) is an inverter on a three-phase line too. There a zero that shows in a long part does
  not show in the short one, because the place within the cell is not used, and the diode opens and
  closes up to the limit of instants. At half the step it is gone. Whether the circuits of set C
  have the same cause has not been examined.
- For the user: where a run still gives W270, do not use its result; shorten the step and compare.
- Not solved: the instant at which a front reaches a diode (#431), and the currents backwards with
  `"grid"` (#443).

## Decided by and use of AI

The maintainer decided on 2026-12-26 to take this form, after an independent review of the design,
including that about 1 % of the circuits get worse and that the recorded counts of
`pwm_inverters_8_divided` change. AI carried out the investigation, the prototypes, the measurements
and the implementation, and drafted this page; another AI session reviewed the design. The
maintainer has not reviewed the wording of this page.
