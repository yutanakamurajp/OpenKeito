# 0042. Place a zero crossing again where the part up to it shows an earlier one

Status: Accepted

## Context

With `"switching": "interpolated"` a zero crossing is placed on a straight line between two values
of a zero-crossing function, those at the start of a part and after a stage or at its end
([numerical-method.md](../numerical-method.md#switching-instants-within-a-step)). The line is good
to second order where the function is smooth over the step. Where a switch cuts a coil, the
voltage of the node falls within a few thousandths of a step, and swings on with the stray
capacitance. The line over the first stage then puts the closing of the diode up to 0.05 of a step
late. Meanwhile the coil works against the stray capacitance: in a chopper that opens just before
a grid point it lost up to 0.92 A of 8 A, without a warning (#421).

Before [ADR 0016](0016-settle-again-with-the-sources-at-the-instant.md) the same diode was found by
the trial that follows an action, a little too early, at the price of the instants that go round
(W270). [ADR 0037](0037-a-diode-is-looked-at-after-every-stage-of-a-step.md) finds the diode in the
following step, and leaves this error: of 20,000 converters whose switch opens near a grid point, 604
had a larger error than with 0.39.2.

## Decision

A part that ends at a crossing is looked at like any other. Where its solution shows an earlier
crossing, before the middle of it, it is discarded and solved again up to that one, at most three
times. This holds for both methods, whole and divided.

An earlier crossing counts only

- where the function held at the start of the part, beyond its threshold. A diode that has just
  closed carries next to nothing, and a short part can show its current on the wrong side of zero.
  Placed again and again it creeps from one shortest part to the next, up to the limit of
  instants;
- beyond the shortest part;
- where the value at the start is known, thus not right after an action;
- when it is not that of a gap. A gap sparks over for good. Placed again, the gaps
  missed as many sparkovers and had as many false ones as before, and one circuit of the tests stopped (E202).

## Other options

- **Place it again without these conditions.** Of 1,000 three-level legs 38 became worse than with
  ADR 0037 alone and 60 instead of 37 ran into W270; with the conditions 6 and 37.
- **A parabola through the three values** instead of the line: the runs worse than 0.39.2 go from
  246 to 137 of 8,000, against 12 here. The swing within a stage is not a parabola either.
- **One round, or five.** Worse than 0.39.2 in 19, 12 (three) and 11 of the 8,000.
- **Another limit than the middle.** 0.25 leaves 24 of the 8,000, 0.7 leaves 19 and makes 34 worse
  than with ADR 0037 alone (20 here), with three times the added factorizations.
- **Only for crossings found after an inner stage.** It leaves 70 of the 8,000: the same line is too
  late where the crossing is found at the end.
- **Go back where the new place is too early**, that is, where the function there has not moved from
  its value at the start: to the place before, to a point between the two, or to their middle. All
  three mend the diodes behind a line that are placed too early (below), and all make more of the
  20,774 circuits worse than they make better (472 against 115, 316 against 79, 333 against 89): the
  instant lies between the two places, and the values at hand do not say which is nearer.
- **Leave it, and say so in the documents.** The error passes without a warning, and falls on the
  current of a coil in ordinary choppers.

## Consequences

- Good: near a grid point the runs worse than 0.39.2 go from 604 to 24 of 20,000, and 1,376 get
  closer to the exact solution than with ADR 0037 alone, by a factor of 1.2 or more. With the
  trapezoidal rule 583 go to 14 of 9,600. An independent review with its own circuits found the
  same: 280 to 77 of 10,947, and 477 to 65 of 7,109 with the trapezoidal rule. No false voltage is
  new.
- Good: the 54 models give the same bytes.
- Bad, without a warning: some runs get further from the truth than with ADR 0037 alone: 344 of
  about 111,400 in the review and in a second pass with other seeds, against 2,751 that get closer.
  In converters the error of the current of a coil mostly grows by about 0.2 points (per cent of its
  largest value), and by at most 3.9. In most of these runs the first instant that changes comes
  nearer to the truth, but the rows after it often do not. In two that were followed step by step
  the next crossing lies in the part right after an action and stays late (#429), and an error that
  had cancelled its own shows. In others a swing that the step does not resolve goes on with another
  phase: so a flyback converter under the trapezoidal rule goes from 62 % to 82 %, although its
  crossing is placed better. Of 56 such runs with 2S-DIRK 10 are left at half the step and 1 at a
  quarter.
- Bad or good, without a warning: a diode at the far end of a line that switches as a wave arrives.
  Its voltage stays as it was until the front is there, and then jumps. A straight line does not
  find such an instant: the first place can be some tenths of a step late, and the second as much
  too early. So the current of a coil went from 5.6 % to 31.8 % in one circuit, for about six rows,
  and from 10 % to 21 % in another. In 20,774 circuits with overhead lines and cables of ordinary
  values this came up in 12 %, of which 679 get closer to the truth and 169 further from it. In all
  20,774 that is 1,042 and 264; the current of a coil gets worse by more than 5 points in 11 and
  better by as much in 61, and the worst goes from 24 % to 41 % (there not at a wave: a diode that
  opened too early opens earlier still). Of the 109 that get worse by more than 1 point, 7 are left
  at half the step and 1 at a quarter. Lines that depend on the frequency and lines of several
  phases were not tried.
- Bad: of 7,651 converters with nothing placed on purpose, 15 have a larger error than with 0.39.2,
  where ADR 0037 alone left 1.
- Bad: a run can stop that did not, where contacts have less than about 1e-10 of the impedance of
  the circuit (a few nanoohms). Of 20,000 such converters one stops newly (E202), three no longer
  do, and 186 stop with both; one more was seen in another set. Of 20,000 circuits of ordinary
  values, and of the 111,400 above, none stops newly.
- Bad: a run can reach the limit of instants (W270) that did not: 2 of the 111,400, and 2 no longer
  do. In circuits with lines more change over: 68 of 11,882 with 2S-DIRK reach it newly and 54 no
  longer do. The instants of a diode that opens creep forward there with ADR 0037 alone, too, and
  the current of a coil gets worse by at most 0.7 points.
- Bad: factorizations grow by 0.7 % near a grid point (1.2 % with the trapezoidal rule in the
  review) and by 0.1 to 0.2 % elsewhere, and a real-time user can see up to three more solutions in
  one part. In single runs with a line they can more than double (63 of the 11,882; in 83 they fall
  below half), at most from 87 to 1,309.
- Not solved, without a warning: a closing right after an action, where the value at the start is
  not known (#429); an earlier crossing after the middle of the part; and the instant at which a
  wave on a line reaches a diode (#431).

## Decided by and use of AI

The maintainer decided on 2026-12-26, after an independent review of the design, including that some
runs get worse and that the part right after an action is left to #429. How lines behave, the flyback
converter and the runs that stop newly were found after that, in a second pass and in an independent
check of the implementation. The maintainer decided again on 2026-12-26 with these in view: to
take the change, to write the limits down and to leave the waves on lines to #431. AI carried out the investigation, the prototypes, the measurements and
the implementation, and drafted this page; other AI sessions reviewed the design and checked the
implementation. The maintainer has not reviewed the wording of this page.
