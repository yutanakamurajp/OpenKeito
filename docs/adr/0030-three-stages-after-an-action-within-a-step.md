# 0030. Under the trapezoidal rule, the steps after an action within a step take the three stages of ADR 0022

Status: Accepted

## Context

[ADR 0022](0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md) damps what
a corner of an independent source starts under the trapezoidal rule. The same alternation
remained in two other places (#363). The first is a switching action within a step
(`"switching": "interpolated"`): the backward-Euler half steps after it cover only the rest of the
step, and a short rest damps little. The second is a turn of a controlled value, such as a step of
a controlled source. This decision is about the first; the second remains, and #363 stays open.

## Decision

1. The parts of steps that start less than two time steps after an action within a step take the
   three stages of ADR 0022, after the half steps. These are those of the rest of the step and,
   after a rest below the shortest part, those of the step after it
   ([ADR 0034](0034-switching-commands-act-at-their-own-times.md)). Nothing changes after an
   action at a grid point, nor with `"switching": "grid"`.
2. Each part of a divided circuit follows its own actions.
3. Actions that go on, one within 8 steps of the last, are followed for 20 steps in all. After that
   the part takes the steps it took before this decision, the half steps after an action included,
   until 8 steps have passed without an action.

The third point is for loops closed through a control. The control reads the circuit one step late,
and what a step does to the fast part of the circuit is a factor in the loop: with three stages in
every step the largest eigenvalue of the loop can lie above 1 where that of the exact solution and
of the trapezoidal rule lies below. A current control that adds the measured bus voltage, with a
load that switches twice in 3.1 steps, has 0.998 exactly, 0.999 under the trapezoidal rule and 1.003
with the three stages: it reached 1e11 V in place of 500 V in 2400 steps. No single action does
this; it takes three stages that go on.

The three stages follow the swing of a coil and a stray capacitance within a step, so a diode can be
forward in the course of the step and blocking at its end. That it is looked at after every stage
([ADR 0037](0037-a-diode-is-looked-at-after-every-stage-of-a-step.md)) is needed here: in the
study, with a look at the end alone, 105 of 5,000 circuits showed a false voltage.

## Rejected alternatives

- The three stages in place of the half steps in the rest of the step: worse in more circuits than
  better.
- Two half steps in the step after a rest shorter than 5 % of the step, and no look at the stages:
  no false voltage, but 452 of 6,000 choppers had more than twice the error of the plain rule,
  against 11 here.
- One step after an action in place of two: the alternation at the end of the run stays above 1 %
  in more circuits.
- No limit on actions that go on. The measure is a set of 7,000 random closed loops of 600 steps
  that switch twice in 2 to 6 steps: 1,500 with two complementary switches, 1,500 with a switch and
  a diode, 2,000 with a controlled source and a switched load at its bus, 2,000 with one and a
  switched branch beside it. In 4 of them the swing over the last 200 steps was over three times the
  larger of those of the trapezoidal rule and of 2S-DIRK, and in none the other way round; three of
  the four passed 4 kV where the rule stays below 800 V.
- A count that starts again after 4 steps without an action: in 2,800 loops of the same four kinds,
  700 of each, that switch twice in 4 to 12 steps, 2 still swung over three times as far as under
  the trapezoidal rule, as without a limit. A limit of 4 or 10 steps with a pause of 8: of 2,000
  choppers 2 showed a false voltage again, or a sixth of those that had become better was lost.
- The three stages after a turn of a controlled value as well, in two forms: with a limit for each
  value (10 steps, counted again after 16 without a turn), and with the turns counted together with
  the actions under the limit above. Of 3,000 random loops closed through a controlled source and
  1,200 with a variable inductance or capacitance, 6 with the first form and 8 with the second
  oscillated where they settle without it. The work on it was stopped.
- Only a warning: the way out (another method) is known to the program.

## Consequences

- Good: of 4,100 random circuits with switches and diodes 770 had at most half of the rms error and
  5 more than twice (775 and 5 without the limit). In 16,000 circuits with diodes and coils the runs
  with a false voltage fell from 35 to 0; 26 had more than twice the error.
- Good: 2S-DIRK does not change by a bit, and neither does a run without actions within a step.
- Bad: where actions go on, one within 8 steps of the last, the alternation remains after the first
  20 steps as it was before, and W277 tells of it as before.
- Bad: the limit does little where actions go on and pause in turn, because the count starts again
  after every pause. With actions for 10 to 30 steps and pauses of 8.5 to 14 steps the solves were
  1.61 times those of the trapezoidal rule, against 1.64 times without the limit. In 5 of 3,000 such
  loops the largest value was over three times that of the rule; in each of them the exact solution
  or 2S-DIRK swings further still.
- Neutral: solved whole, a circuit has one count for all of its actions, those of circuits that are
  not connected to each other included. Actions that go on in one then end the three stages in the
  other too.
- Bad: a second abrupt change one or two steps after an action can come where the three stages end.
  The plain rule then keeps what it starts, and the alternation can be larger than before this
  decision (#478). It was in two large models: 7.5 V in place of 0.1 V, at a voltage of about 130 V,
  and ±36 kV in place of ±11 kV where the right value is nearly 0, which decays in about 10 ms. W277
  tells of both. 2S-DIRK avoids it.
- Bad: in the first 20 steps a loop can still grow. In 2 of the 7,000 loops above the largest
  voltage was over three times that of the trapezoidal rule (12 without the limit): 613 V for one
  step in place of 183 V, and 5.6 kV in place of 1.6 kV, over three times in four steps (a hundredth
  of the step gives 199 V and 5.2 kV, the latter at another time). They were back within 1 % of the
  rule after 73 and 189 steps. In 1,000 other loops, 600 with thyristors and 400 with a three-phase
  current control, it was a current in 1: 26 A in place of 3.3 A, for 46 steps, and back within 1 %
  after 374. With a quarter of the step it does not come.
- Neutral: of the 7,000 loops one swings over three times as far at the end as under the trapezoidal
  rule and 2S-DIRK, and one the other way round. Neither grows: the swing there depends on where the
  actions fall. Under the rule itself it lies between 2.7 and 13 A in the one and between 1.4 and
  4.6 A in the other when the phase of the carrier moves by 0.1 to 1 degree.
- Bad: up to four more solves for an action, which slows a circuit with many actions (#486). Of 31
  models run with the trapezoidal rule and `"interpolated"` whose result this changes, two took over
  1.1 times the solves: `pwm_inverters_8_divided` 22 % more solves and 24 % more time, and
  `two_level_bridge` 28 % more solves and 7 % more time. The other 29 took at most 8 % more solves
  and 5 % more time. 2S-DIRK, `"grid"` and circuits without an action within a step do the same work
  as before.
- Bad: a peak shorter than about two steps right after an action within a step is flattened, where
  the undamped rule kept it by its alternation. Of 1,162 random circuits in which a gap behind a
  switch must spark over, 259 missed it in place of 193, without a warning; of 1,047 in which it
  must not, 10 did in place of 77. A tenth of the time step finds 244 of the 259 (94 %), which the pages
  recommend for surges right after an action.
- Open questions: a turn of a controlled value (#363); a second change soon after an action (#478);
  the far end of a line (#362); an element with a characteristic of straight
  pieces that changes its piece.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after two independent reviews of the design by other AI
sessions, to implement it, to accept the sparkovers missed right after an action and describe them,
and to change the existing tests that expected values with the alternation left. The limit on
actions that go on was added on 2026-12-28, after an independent check found the loops that grew.
The maintainer decided on 2026-12-28 to take it in, knowing that the alternation after a second
change soon after an action can be larger than before (#478), and to stop the work on the turns of a
controlled value for now, with the alternation that remains there described and #363 left open. On
the same day the maintainer decided to accept the longer run time above and describe it, and to
leave making it shorter to #486. AI
carried out the investigation, the design, the measurements, the reviews and the implementation, and
drafted this page. The maintainer has not reviewed the wording of this page.
