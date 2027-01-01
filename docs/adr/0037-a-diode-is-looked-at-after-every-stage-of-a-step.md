# 0037. With switching instants within a step, a diode is looked at after every stage, not only at the end

Status: Accepted

## Context

With `"switching": "interpolated"` the state of a diode was judged by the solution at the end of
a part of a step ([numerical-method.md](../numerical-method.md#switching-instants-within-a-step)).
A coil that a switch cuts gives its current to the stray capacitance of its node. Where the two
swing with a period of 0.3 to 1.2 steps, the diode that must take over the current is forward in
the course of the step and would block again at its end. It was not seen, the coil had no path,
and the node of an ordinary 100 V buck converter rose to 10,469 V (2S-DIRK, 2 µs, no warning).
In a bridge the wrong diode could conduct instead: the voltages stay within the rails, and the
current of the coil jumps (#408).

The weakness is older than the error. After an action the states are settled with a trial step
of at least 5 % of a step. Where the switch opens less than that before a grid point, the trial
finds the diode conducting, and the short rest of the step contradicts it from its start. Up to
0.39.2 the two went back and forth up to the limit of instants (W270), and the diode was left
conducting, a little too early. [ADR 0016](0016-settle-again-with-the-sources-at-the-instant.md),
decision 2, holds the state that the rest asks for until time moves on. That is right for the
rest, but nobody asked the diode again before the end of the next step. Where no trial finds
the diode, it was missed before ADR 0016 too: one chopper of a random set rose to 518 V at 285 V.

## Decision

A zero-crossing function that held at the start of a part and contradicts the state after a
stage before the last crossed zero there, also where the state holds again at the end. The
crossing is placed on the straight line from the start to that stage, and the part is solved
again up to it, as for a crossing found at the end. It holds for every element with such a
function (diodes, thyristors, gaps, contacts that wait for a zero), whole and divided. It reaches
2S-DIRK in every step. The trapezoidal rule has such a stage only in the parts of three stages
after a corner of a source ([ADR 0022](0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md)),
and its ordinary step stays as it was. The value at the start has to be known: right after an
action nothing is looked at.

`grid` does not change: there no part ends at the instant, and a state judged by two stages
could go back and forth.

## Other options

- **Undo decision 2 of ADR 0016.** The false voltages end, W270 and the errors of #318 return. Of
  4,000 converters the version before it has the larger error in 137 of the 263 runs that differ.
- **Settle the diode that was held again at the next grid point.** It ends the false voltages too,
  with 0 worse of 4,000 runs, but four tests fail, among them one of an element that keeps its own
  zero (#318), and the diode closes at the grid point and not at its instant.
- **Look at the stages for the diode that was held only.** It changes 21 of 6,000 runs instead of
  128, makes none worse, and misses one of the 6 wrong ones and the chopper of 518 V. A gap or diode that no trial had
  found forward stays unseen: 88 missed sparkovers of 985 instead of 77.
- **Two half steps of backward Euler after a short rest.** They end the false voltages by damping
  the swing. In 1,500 choppers 412 had more than twice the error, and 5 of the 54 models change.
- **A warning alone.** It would sound in 128 of 6,000 runs, 122 of which are right.

## Consequences

- Good: 77 false voltages of 8,000 choppers against the closed form become 0, and 6 wrong runs of
  6,000 converters with nothing placed on purpose become 0. The gaps miss fewer sparkovers
  (104 to 88 of 1,311). The 54 models give the same bytes, and the counts of `work_counts.json`
  stay.
- Bad: 2 % of the runs with `interpolated` change. Of the 128, 15 get closer to the truth by a
  factor of 1.2 or more and 1 gets further from it (1.1 % to 1.3 %). Two gaps of 1,133 spark over that
  must not.
- Bad: some runs are still further from the truth than with 0.39.2. That version closed the diode at
  the very instant of the switch (W270), which is nearly right where the switch opens just before a
  grid point. Now the straight line places the crossing up to a few hundredths of a step late, and
  the coil loses current against its open path until then. In an independent review with about half
  of the switch openings placed so, 613 of 20,000 converters were further from the truth than before
  ADR 0016 and 5,812 nearer; of 48,000 with nothing placed, 17 and 290. Of the 613, 75 are flyback
  converters. In the others the error of the current is mostly below 1 %, at most 19 % (one
  three-phase inverter). In the flyback converters, whose leakage inductance rings faster than the
  step, it reaches 56 %, and 34 % before ADR 0016. It falls with the step. Placing the crossing more
  than once would mend most of it; that moves every crossing and is a proposal of its own (#421).
- Bad: a forced commutation that ends within 0.5 to 5 % of a step can miss the current of its
  devices by more than the load current in one row. 2S-DIRK overshoots in the rest of the step,
  which the version before ADR 0016 solved with two half steps of backward Euler (#422).
- Not solved, without a warning: a state that ends only between the last inner stage and the end,
  or right after an action; a whole trapezoidal step, which has no stage before its end, so that a
  coil can still lose its current there, in more runs than before ADR 0016 where the switch opens
  just before a grid point; and the voltage of a coil far faster than the step, which overshoots
  in the row after a switch closed (#422).

## Decided by and use of AI

The maintainer decided on 2026-12-25, after an independent review of the design, including that
results with `"interpolated"` change and that the errors above are left to #421 and #422. AI
carried out the investigation, the prototypes, the measurements and the implementation, and
drafted this page; another AI session reviewed the design. The maintainer has not reviewed the
wording of this page.
