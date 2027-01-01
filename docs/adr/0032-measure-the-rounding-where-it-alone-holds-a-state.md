# 0032. Where the rounding part of a threshold alone holds a state, that rounding is measured

Status: Accepted

## Context

The voltage threshold of a diode, thyristor or gap has a part for the rounding of a badly
conditioned matrix, 1e-14 κ times the potential of its terminals
([ADR 0011](0011-rounding-threshold-scales-the-potentials-of-each-element.md)). κ is the reciprocal of the
smallest scaled pivot, so the weakest place of the circuit sets it, wherever the element is. A gap of 2 V
across 0.15 Ω at 40 kV did not spark over at 3.1 V, without a warning, because elsewhere 5e-7 Ω joined two
inductances (#391): the threshold was 2.6 V. The voltage itself was right to about 1e-10 V. κ follows the pivots,
and so the order in which the components are written: of 120 orders of such a circuit 52 missed the sparkover.

## Decision

Where the part 1e-14 κ alone keeps an element in its state, the rounding of its voltage is measured and
takes the place of that part if it is smaller.

For the voltage v = cᵀx of the element, Aᵀy = c is solved with the factors in use, and the measure is
|yᵀr| + 4ε Σ|yᵢ| (|A||x| + |b|)ᵢ, with the residual r = b − Ax of twice the precision: the componentwise condition of this
one voltage (Arioli, Demmel, Duff 1989). A common potential that the equations fix only weakly drops out of
y. The estimate stays where the solution came from sums ([ADR 0036](0036-ask-the-gaps-by-sums-where-the-instant-cannot-be-solved.md),
[ADR 0040](0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md)) or from a matrix that was refused.
The solution itself does not change, only the judgement.

## Consequences

- Good: in 5,400 random circuits of 13 kinds, judged against the same circuits without the cause of the condition, the
  runs that miss an action fall from 157 to 6, and those with an action too many stay 12. The 6 stay when
  the rounding part is left out altogether. In 1,560 random circuits of an independent review (converters on a floating secondary, small
  resistances, with and without a line) the runs that miss an action fall from 85 to 22, and none becomes worse in
  its values.
- Good, with exceptions: an independent check of the finished change built 8,500 other random circuits. They are made hard on
  purpose, so their counts are no frequency for ordinary models. In 5,663 of them the runs before and after and the reference
  could be compared. Runs that are off (an action missing or too many, one more than 1.5 steps away, or an error above 5 % of the
  largest voltage) fall from 2,041 to 1,419: 625 become right, and 3 that had been right are off now.
- Bad: that the runs with an action too many stay 12 holds for the 5,400 circuits only. In the check they fall
  from 497 to 355, but single circuits get more actions (23; 168 get fewer). Twelve of the 23 are elements in series
  at a high potential: a narrower threshold closes one earlier, and the gathered error of the solution opens it again.
- Good: where no element is held, nothing changes to the last bit, and nothing is solved. The 54 examples and benchmark
  models are the same.
- Good: a thyristor on a secondary at 1e5 V fires at its gate, as on the same secondary held at gnd
  (`tests/floating_secondary.rs`). Before, it stayed blocking, with W274.
- **What is measured bounds the rounding of one solution, not the error of the run.** The errors that the
  inductances and capacitances have gathered over the steps come in through b, and nothing here sees them. The review compared
  runs with a solution of 200 bits: a single solution kept the bound in 72,507 of 72,508 voltages (the other missed it
  by the rounding of the residual), but over a whole run the error passed the measure in 836 of 1,541 circuits, and in 14
  of them the threshold as well. The former threshold was passed in nearly the same ones.
- Bad: a run can stop where it went on before. In all the circuits above, 3,000 with
  every action at t = 0 and 1,400 of diodes in series, three do:
  - one with E208, after a gap has rightly cleared: it cleared two steps late before, and the matrix after that is beyond the
    limit of 1e12;
  - one with E200, right after the states changed as they should: before, it went on 25 % off;
  - one with E202, of diodes in series at a high potential: one closed too early, which the error of the solution
    explains, not the threshold.
- Bad: **a run that had been right can stop, too.** In the 8,500 circuits of the check 101 runs that had completed stop (63 with
  E200, 36 with E208, 2 with E202). 100 of them had been wrong before and one right: 0.11 mH and 0.149 H joined by 1e-9 Ω
  (trapezoidal rule, `interpolated`, 1 µs). The switching instant is now right, at 17.89 steps instead of 18.0, where the run was
  0.7 % off, and the matrix of the short part of the step after it has a condition of 7.7e12, above the limit of 1e12 (E208).
  It takes a resistance of the order of nanoohms between inductances, or a part that floats at tens to hundreds of kilovolts on
  stray capacitances below about 1e-12 F alone. A larger resistance, or the real capacitance or resistance to gnd, should avoid
  it; that has not been tried systematically.
- Bad: a diode, thyristor or gap that is held costs a residual for its part and a solution with the transposed matrix, each
  time the threshold is asked. They are not in the counts of the summary. Where an element is held at every step, a step took
  1.8 to 4.1 times as long in four circuits made for this (a gap 589 → 1,051 ns, a diode 233 → 959 ns, and with 200 more nodes in the part
  7.0 → 21 µs and 6.2 → 20 µs). Where nothing is held, a step takes at most 2.2 % longer in the examples and benchmark models, and at most 1.15 % more instructions (#482).
- Limit left in place: 1e-6 of the largest voltage of the run stays the least threshold. The thyristor above does not
  fire at 1e7 V, where that is 10 V, and no warning says so.
- Limit left in place: in chains of diodes in series at a high potential the solution itself is off by more than the
  threshold, and the number of actions is wrong before and after (#401).
- Limit left in place: where the currents of elements in series, such as a gap and a diode, come to zero at the same time, the
  equations can hold whichever of them opens first. The run can settle on another order than before, and than the reference.
- Limit left in place: **no W274 does not mean that the result is right.** In 7,500 circuits of the check 623 runs were off by more
  than 5 % of the largest voltage, and 577 of them had no W274. Most have another cause than this threshold and gave the same before.
  W274 does not see an element held by the 1e-6 of the largest voltage, one that is a few steps late, or the
  gathered error of the solution. In one circuit it also left out an action missed through the rounding part.
- Rejected: leaving 1e-14 κ out where a part was solved by sums, or measuring only there. Both mend those circuits and none
  of the others, where 76 of the 157 were.
- Rejected: refining every solution before it is judged. It mends the chains too, but changes the values of every run and
  costs a residual and a solution each time.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after an independent review of the design: to warn first (W274) and measure then,
in two changes, to let the expectation of one existing test follow (the thyristor above fires at 2.000 ms), and to
leave the diodes in series to #401; and on 2026-12-28, with the measured times at hand, to take the change in with
the slower steps of held elements as a documented limit, and to make them lighter separately (#482). AI investigated the cause, compared the alternatives, wrote the change and
its tests, and drafted this page; a separate AI session reviewed the design and measured it with circuits
and a solution of 200 bits of its own, and another one checked the finished change with the 8,500 circuits above. The maintainer has not reviewed the wording of this page.
