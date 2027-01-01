# 0054. The balance of the charge of a floating part replaces one of its node equations

Status: Accepted

## Context

A part of a circuit that reaches gnd only through stray capacitances has a common potential
that the node equations fix only through `C / (α h)`. ADR 0012 refines the solutions of such
parts. It left two gaps (#310): at long steps `C / (α h)` falls below the pivot threshold
and the run stops with E200, and the parts are found at t = 0 only, so one that a switch
leaves floating later drifts without a warning. In a review of the design, 4,020 random
circuits with converters, machines and lines, built to have such parts, were run: of the
2,055 that 0.39.1 completed, 1,651 had lost or gained charge worth more than 1e-3 of the
largest voltage, 1,092 of them without any warning. The circuits were built for this, so the
share says nothing of common models.

Two designs before this one put guards at the places that examine a matrix. Each review
found a route on which they were missing: a trial at t = 0, and a short part of a step.

## Decision

At every change of state the solver looks for the sets of nodes that nothing but
capacitances joins to gnd and that are joined to the rest 1e9 times more weakly than within,
and the sum of the node equations of such a set, its balance of charge, replaces the
equation of one of its nodes. A set within a floating set takes a sum of its own. The sum is
formed from the entries as the elements wrote them, and only values of the same element
cancel. Its right-hand side is the sum of everything written there for the nodes of the set,
with the rounding kept, and no element is chosen by its entries: a current that does not
depend on the voltage has none, or one of 0.

One function (`PartRun::accept`) turns the matrices of the stages into factors, at t = 0+
and later, for every stage coefficient. Factors cannot be stored without the pass that it
alone gives. Three promises hold there:

1. Which sets float follows from the states of the elements and the matrix of the regular
   stages, never from the length of the stage. Over a short part of a step a set that an
   inductance joins to the rest can look afloat there alone; it gets no sum, and its matrix
   is examined as without the sums.
2. Once the sums carried a part past a matrix that ends the run without them, every later
   matrix of that part must have a condition of at most 1e12, examined at every pivot, to
   the end of the run. A refused matrix of other stages than the regular ones does not
   count where the matrix of the regular stages passes in the same states: the length of the
   stage alone refused it, and the steps that follow have a matrix that the rounding does not
   decide. The first interval at t = 0+ is outside this promise: a singular matrix widens the
   interval there and does not end the run. The second solution is examined; where it is
   refused, the interval of the whole circuit is widened as without the sums.
3. Every solution with sums, and every later solution of such a part, is refined until it
   settles, however short the stage, and its right-hand side is summed with the rounding
   kept.

The trials that settle the diodes at t = 0+ ([ADR
0040](0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md)) are not bound by the
mark: nothing is kept of them but the states, and a refused matrix has an answer of its own there.
They can set it, though: a part that floats only in states that such a trial passes through, before
a gap has closed for example, is marked to the end of the run. A part that only the second promise
binds, and that t = 0+ did not solve by sums of node equations ([ADR
0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)), still takes the matrix of a longer
part of the step where that of a short one is refused ([ADR
0034](0034-switching-commands-act-at-their-own-times.md)).

A matrix with sums above 1e12 is used under the usual limit only where the nodal matrix
would be accepted, too.

The sums lower the condition, and with it the shortest part of a step, so that the half steps
after a short rest of a step would no longer come (ADR 0034). The decision therefore rests on the
three stages after an action within a step (#363, [ADR
0030](0030-three-stages-after-an-action-within-a-step.md)): without them the trapezoidal rule kept
an alternation in floating parts that it had damped before. They are limited to 20 steps where
actions go on. So a part that has had sums also takes the step after an action in half steps where
the rest of the step is below 5 % of it, whatever its shortest part (`Damping::ShortRest`): 5 % is
what a poor condition used to give. No instant is moved. The half steps take the place of the three
stages in that step, and the two never meet in one. A circuit that is solved whole takes them as soon
as one of its parts has floated; 2S-DIRK, `"switching": "grid"` and circuits in which nothing
floats take none.

## Consequences

- Good: the condition of a floating part no longer depends on `C`; parts that switches make
  are covered; a new route to a matrix cannot leave the guards out, and a random test that
  turns the sums off watches the second promise (`sim/accept_tests.rs`).
- Good: models without a floating part give the same bytes: the 51 examples and 3 benchmark
  models, and `benchmarks/work_counts.json`. A part that can never float is not searched.
- Bad: results of models with a floating part change.
- Bad: a circuit that ran can now stop with E208, where a large resistance alone holds a marked part
  later. None of 1,800 random converters, machines and lines with such parts did, nor of 34,650
  random circuits with contacts: the two of these that ran in an older version and stop now stop
  without the sums too (E200), and were 11 % and 48 % off (rms). Of 44,000 circuits with gaps and
  thyristors made to have a condition near the usual limit, 4 that were solved rightly before stop:
  a trial at t = 0+ had marked a part that does not float in the states it settled on, and a large
  resistance alone held it later. Without a mark in the trials these 4 complete, but
  `a_part_that_the_charge_carried_through_the_settling_at_t_0_is_held_to_the_limit`
  (`tests/floating_charge.rs`) goes on 0.9 % off; to decide the mark by the matrix of the settled
  states has not been tried.
- Bad: diodes that commutate at nearly the same instant in a floating part are no longer taken
  together, since the shortest part is shorter. Under 2S-DIRK one of 24,486 random circuits became
  worse by it (up to a tenth of the largest voltage off; right at a tenth of the step).
- Good: choppers in a floating part come out better under the trapezoidal rule. Of 1,087 random
  ones, switched with a period of 2 to 24 steps, none is more than twice as far off (rms) as without
  the sums and 288 are less than half; of 5,593 others 4 and 1,099. Without the half steps after a
  short rest it was 69 of the 1,087, and in five random circuits whose contacts close 1e-6 to 4e-4 of
  a step before a grid point the row one step after it was 0.5 % to 10 % off; it is now right in four
  and 0.9 % off in the fifth.
- Bad: half steps are of first order. Where nothing fast is left they are less accurate than the
  ordinary step: 12 of the 6,680 choppers are 1.5 times or more as far off as without them (458 at
  most half as far), none of them further off than without the sums. At a tenth of the step the
  errors with and without them differ by less than 0.1 %.
- Bad: in a loop closed through a control the half steps can take away a margin that is nearly gone,
  as the three stages can (ADR 0030). Of 10,500 random current controls that add the measured bus
  voltage beside a switched load, 11 became more than twice as far off by them and 45 less than
  half; 3 passed the largest voltage of the exact solution, one of them 10,000 times over. Without
  them these 3 were 34 % to 49 % off: the step is too long for such a loop.
- Bad: tests of ADR 0034 that needed an ill-conditioned matrix no longer have one with 1 µohm
  onto 10 pF. `tests/commands_beside_a_poor_matrix.rs` asks the same of a pair that a
  resistance holds.
- Bad: where sums are used the solutions take at least two residuals and solutions more. A
  time step of a 12-pulse diode or thyristor rectifier whose windings float takes 12 % to 15 %
  more instructions than before, one of eight such rectifiers 19 % to 25 % (callgrind, one thread,
  without libc). In time that is 17 % and 28 % to 35 %. The nodal matrix beside the sums is asked
  once in each state of the elements, not at every factorization: which sets float and whether the nodal matrix of the regular stages passes
  are remembered for the 256 states met last (`Memory` in `sim/accept.rs`). They take up
  to 5.5 MB for a part of 110 controlled switches.
- Bad: where the matrix of a small floating part changes at every step, as with a
  `controlled_resistor` in it, no state comes back and every factorization searches: 64 % to 66 %
  more instructions for a time step. About 2,800 of them at each factorization go into looking
  through the 256 states in vain.
- Good: a circuit in which nothing floats pays little: over the 51 examples and 3 benchmark
  models a time step takes at most 3.4 % more time, all of them together 0.5 %, and at most 0.6 %
  more instructions (the arrester example 0.5 % on one machine and 1.4 % on another). A remembered
  state is found by what the elements that can change write into the matrix of the regular stages, every bit of it, so that no state can
  be left out of the key; builds with debug assertions, and so the tests, make every search
  again and compare.
- Open questions: the phasor solution (E203); sets below the ratio of 1e9, whose rounding
  still adds up over long runs; induction machines without a path to gnd, which still stop
  with E200.

## Alternatives

- Refinement alone (ADR 0012): does not change a singular matrix.
- The potential of a part as an unknown of its own: changes the results of nearly every
  circuit.
- A right-hand side from the elements whose entries do not cancel over the set: loses the
  current of a characteristic on a segment where it is constant, whose entry is 0.
- The commands of such a part moved by up to 5 % of a step onto the grid point, as before ADR 0034:
  loses short pulses again.
- A mark for every refused matrix of a part of a step: stopped a circuit with contacts of
  milliohms later on (E208) that ran before.
- No mark where the run without the sums goes on with the matrix of a longer part of the step:
  still stopped circuits with E208 under 2S-DIRK, whose regular stages have a larger
  coefficient than backward Euler over most of a step. Asked beside the regular matrix, the
  longer ones changed none of 29,700 random circuits.
- No mark wherever the stage coefficient is above that of the regular stages: a run that stops
  went on in states whose regular matrix is refused, too.
- Cancelling across elements: passes circuits that the last digit of a gain decides.
- A limit of 1e12 on every matrix with sums: stopped 1,929 of 8,706 circuits that 0.39.1
  solves.
- Guards at each place that examines a matrix: two reviews found routes without them.
- The states of the switches and segments as the key of the memory: a new kind of element could be
  forgotten there. What the elements write cannot be.

## Decided by and use of AI

Decided by the maintainer on 2026-12-24, who approved the implementation of this design up to its
merge and the replacement of one test of W274 by two
(`crates/openkeito-core/tests/floating_secondary.rs`): its circuit, a floating secondary charged to
1e5 V, no longer has the rounding that the warning reports. On 2026-12-28 the maintainer approved
other circuits for two tests that ask for an ill-conditioned matrix (one in
`tests/moved_instants.rs`, one in `tests/switching.rs`), with the same checks and tolerances: 1 µohm
onto 10 pF no longer gives one, 1 µohm onto 50 kohm does. On the same day the maintainer approved
three more changes of tests of W274, needed beside ADR 0032: two in
`tests/rounding_of_a_decision.rs` hold their floating pair at 1e5 V through 1e11 ohm, with the same
checks, and the second one in `tests/floating_secondary.rs` now asks that its thyristor fires as on
the secondary held at gnd, since the measured rounding no longer hides its voltage. AI carried out
the investigation, the prototypes, the measurements and the implementation, and drafted this page. A
separate AI agent reviewed the design three times. The maintainer has not reviewed the wording of
this page. The maintainer decided on 2026-12-28 to add the half steps after a rest below 5 % of a
step in a part that has floated, which an AI agent had proposed in a review of the implementation.
The maintainer decided on 2026-12-29, with the times above at hand, to take the change in, to write
down the time that it costs and the limits that remain, and to make it lighter separately (#495).
