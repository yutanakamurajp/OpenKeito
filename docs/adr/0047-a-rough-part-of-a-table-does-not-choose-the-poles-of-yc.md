# 0047. A rough part of a table does not choose the number of poles of Yc

Status: Accepted

## Context

Since ADR 0021 `fit_line` judges a fit between the points of its table too. A small kink of the
table at low frequencies (an attenuation put back to a limit, lost digits, noise) then stays as an
error that no number of poles removes. `fit_order` returns the order with the smallest of the
largest errors over the band. From a few poles on that is the error of the kink, about the same for
every order, so chance decides: on a line of 500 m the choice was 5 poles, with Yc off by 5.6 %
above 10 kHz, where 17 poles leave 0.08 % (#440). Before ADR 0021 many poles met the tolerance at
the points of the kink, and the high frequencies came out well by accident.

## Decision

When Yc misses the tolerance and the table is rough in a part of the band, the number of poles is
chosen a second time.

- A point is rough when it lies off the polynomial through its neighbours by more than 0.1 of the
  tolerance. There the tolerance is larger by three times the excess; elsewhere it stays.
- The fewest poles that meet it are taken, with the least-squares problem as it is. Only when none
  does, fits with less weight on the rough part join, and the one with the fewest poles near the
  smallest plain error is taken. When none of these meets it either, ten, thirty, a hundred and
  three hundred times the excess are tried.
- Left out are fits with Re Yc <= 0 and fits that are anywhere further off the table than five times
  the smallest error of the first choice: a pair of poles close to the axis can put a sharp peak into
  the rough part (91 % of Yc in one case), which the larger tolerance would let through.
- The weight of the fundamental frequency stays as it is in every fit, also where its point is rough:
  the steady state follows the table there, as in the first choice.
- A table that is rough at its highest frequency and at most of its points is left as it is: it is
  too coarse, or has too few digits, as a whole.
- A fit whose smallest error is over ten times the largest distance of a point from that polynomial
  is left as it is too: the roughness does not explain it. Either it lacks poles, or the numbers are
  off by an amount that changes gently with the frequency. Sharp kinks gave up to 7.5 times (685
  modes), smooth tables of 10 points per decade with too few poles 19 times and more, those of 9
  points 8 and more. In the independent check 34 modes of 600 random tables had over ten times with 30
  poles (13 to 226 times: 22 slow steps, 11 humps, one sharp step of the resistance), and with 60
  poles the error of none was less by a fifth.

The recorded errors keep their meaning, and `within_tolerance` is judged on the fit that is taken: a
second choice that meets the tolerance makes it true and gives no warning, like a first one that does.
When Yc or the propagation function A misses the tolerance, the warnings give, for each apart, every
rough stretch, up to the smooth points beside it, and the largest error everywhere else.
A is chosen as before.

## Consequences

- Good: on 240 random lines with a kink the error of Yc above it was over 1.05e-3 on 58, up to 11 %,
  and is on none.
- Good: a table without a kink gives the same coefficients to the last bit (140 tables, 53 of them
  outside the tolerance).
- Bad: within the kink Yc can be further off the table than before, by the limit of five times. Against
  the line that the table stands for it can be more (0.14 % to 6.1 % in one of 411 modes), where the
  fit follows a wrong point more closely.
- Bad: more poles than before on such tables, and a longer fit.
- Bad: where Z is off by a per cent or more everywhere below the kink, Yc is still off up to a few
  times the frequency of the kink. The limit of five times costs a little further up too: with 5 %
  below 6 Hz, 3 of 14 lines are over 1.05e-3 above 100 Hz, by 0.15 % at most (13 lines and 2.4 %
  before); with 10 %, 0.8 % (3.4 % before).
- Bad: a smooth table of fewer than 10 points per decade can still count as rough with at most 12
  poles, and then gets other poles than before: of 23 modes up to 12 with 5 points per decade, 3 with
  8, 1 with 9. Two of all these came out worse, by up to 1.8 times.
- Bad: a wrong number in the row of the fundamental alone is not found when that row stands beside a
  point of the grid, for the interpolation leaves it out (ADR 0021).
- Bad: numbers that are off gently get the first choice, as before, and no warning says where they are.
- Bad: where the resistance alone is off below a step (by 3 to 37 %), Yc above the stretch can come out
  worse than before: 19 of 3593 modes of the independent check, by 1.2 to 3.8 times (at 3.8 from 0.74 %
  to 2.8 %), mostly up to 40 times the frequency of the step. All were outside the tolerance before
  too, and `errors_away` shows them.
- Not covered: A has the same weakness. How far it is off depends on the kink: on the 240 lines above
  (kinks of 1e-5 to 1e-3 below 60 Hz) it was over 1.05e-3 on 25, by 0.45 % at most; where the
  attenuation at low frequencies had been put to nearly 0, up to 14 %; with wrong numbers in the middle
  or at the top of the band, up to 87 %. All of these give warnings.
- Rejected: less weight on the rough part from the start. In the first comparison of the study (140
  tables, before the rules above were complete) Yc was off on 17, against 10 with the larger tolerance
  alone and 55 before.
- Rejected: the order with the least error summed over decades: for A it chose fits up to 34 % off.
- Rejected: the same second choice for A, with |A| held at 1 by one pole more. It halves the lines
  that are off, but the error at 50 Hz grows from 1e-7 to as much as 3e-3.
- Rejected: to interpolate Yc and the propagation constant between the points instead of R, L, G and
  C. It mends only a table whose Yc is smooth at the points, and changes coefficients of smooth tables.

## Decided by and use of AI

The maintainer decided on 2026-12-26 that a fix of a defect goes in when the results agree with the
reference examples to within the size of the error; this one was accepted by that rule on 2026-12-27.
AI carried out the study, its independent review and the implementation, and drafted this page. The
maintainer has not reviewed the wording of this page.
