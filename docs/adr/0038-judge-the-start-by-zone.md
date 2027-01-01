# 0038. The start of a trapezoidal run is judged zone by zone, by the currents of every component, and only what lines join takes the half steps

Status: Accepted

## Context

The trapezoidal rule tries its first two steps before the run, and takes two half steps of
backward Euler after t = 0 where a value alternates more than it changes. A change below 5 % of
the largest voltage or current counted as 5 %, so that rounding is not taken for an
alternation. That largest value was the one of the whole model, and among the currents only
unknowns and recorded columns counted (#410):

- 10 V into 1 Ω and 10 nH, beside 10 kV that carries 3000 A and is not connected to it, went on
  at 19.9 and 0.1 A in turn for 10 A, at 10 µs. Alone it took the half steps.
- A circuit that did take them gave them to every other circuit in the model.
- Other outputs gave another start, and so another result.

## Decision

1. A value is compared with the largest of its kind in its own zone: the nodes that components
   join, cut at every line.
2. The probe reads every node voltage and the current of every component, whatever the model
   records. It leaves out the currents of lines, which belong to two zones.
3. When a zone needs the half steps, all that lines join to it takes them, and nothing else. A
   component that starts from zero state counts for its own circuit in the same way.
4. A run whose parts do not take their own steps (`each::reason_for_whole`) solves the step
   after t = 0 with half steps in some parts and one stage in the others. Both have the same
   stage coefficient, so that no matrix is factorized for it.
5. A circuit that the trial does not solve is not judged, with all that lines join to it; the
   others are. A matrix refused in the trial still stops the run where a part that t = 0+ solved
   by sums (ADR 0017), the refused one or one that lines join to it, does not take the half steps
   already. A circuit does not stop for a trial that another one needs. Where a line joins them it
   is one circuit: the sums of one end ask for an answer that a refusal at the other end takes
   away, and the run ends in the same way in whatever parts it is solved. The first step of
   the trial in which a part of a circuit fails decides, as it does for a model that holds nothing
   else: a refused matrix in that step stops the run, whichever part comes first in the model. One
   in a step after operating points that did not settle, at t = 0+ or in the first step, does not.
   Where no refusal stops the run and an element was in doubt in that step (ADR 0023), the circuit
   takes the half steps, with all that lines join to it, and nothing else does.
6. The 5 % and the ratio of 1 stay as they were. 2S-DIRK does not change.

What still acts on circuits that nothing connects is listed in
[numerical-method.md](../numerical-method.md#the-step-after-an-action).

## Alternatives not taken

- One verdict for all that lines join (an island), instead of one for each zone. In 992 random pairs of
  circuits joined by a line the zones gave 81 more circuits the half steps; of the circuits whose
  verdict changed 59 had less error and 4 more. The island verdict, by the same
  currents, gave 1 more and lost 15, of which 14 had more error.
- The currents of every component without a verdict of its own for each zone or circuit: more
  currents also raise the 5 %. In 540 runs of an example beside a small circuit, 16 of the small
  circuits had more error than before.
- A verdict for each circuit but half steps for the whole model: a circuit still starts
  otherwise when another is put beside it.
- After a refusal, judging the zones that no wave from the refused part reaches within the two steps
  of the trial. It would let some runs complete that stop now, but only where the ends are solved
  apart: as one part they have one matrix, and the run would depend on `partitioning`.
- A floor from the values near each one, or none. The model has no measure of what is near, and
  without a floor nine of the 54 example and benchmark models take half steps instead of three;
  half steps leave an error of first order in a start that fits.
- A warning where a small part of a zone alternates below the 5 %: the trial sees only two steps,
  and cannot tell an alternation that stays from one that decays or from rounding.

## Consequences

- Good: a circuit starts as it does alone, whatever lies beside it in the model, in whatever order
  and with whatever outputs. In 1,600 runs of two or three random circuits side by side no start
  differed from the one alone; 1,115 circuits did before.
- Bad: a circuit that had less error only because another gave it half steps goes back to its error
  alone. These are starts whose own ratio does not reach 1. Among small linear circuits they can be
  more than those that gain: of the 2,584 circuits of these runs with a known solution 102 have
  less error than before and 134 more (67 circuits, each run with both kinds of switching). In 13
  of the 67 the error is beyond 5 % of the largest value of its kind in the zone. None has more
  error than alone.
- One random circuit went from an error of 0.012 to 2.5e4 for another reason, which is not the
  start: a forced commutation of a thyristor that just fails, solved at too long a step. The step
  of 1 µs puts the peak of the commutating current high enough to turn the thyristor off. 2S-DIRK
  has the same error there (2.53e4), and at a quarter of the step the trapezoidal rule has
  5.9e-4. Beside the other circuit the half steps had lowered the peak by chance. The number is
  large because the column holds at most 4 mV in the solution; the wrong value is 232 V.
- Bad: a circuit that ends with E208 or E200 alone ends so beside a circuit whose trial does not
  settle as well. Before, that circuit ended the trial of the whole model, and the run went on
  without it.
- Bad: where operating points do not settle and a matrix is refused in the same step, a circuit
  solved in several parts could complete before, by the order of its components: some with a wrong
  value and no warning, others with the right one. All of these now stop, as they did as one part.
  Of 4,000 random models of circuits that lines join, with many circuits made to fail in the
  trial, 11 stop for this reason that completed before, and 10 of them had no value far off.
- Bad: the trial computes the current of every component, also of those that the model does not
  record.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after a study of the alternatives above and a review of it.
The maintainer decided on 2026-12-26 that a circuit with both failures in the same step stops, also
where its values were right.
AI carried out the study, the review (in another session) and the implementation, and drafted this
page. The maintainer has not reviewed the wording of this page.
