# 0028. Solve a step that overshoots into a one-way element again in short parts

Status: Accepted

## Context

A stage that starts from the derivative of the stage before overshoots a state that decays
within a small part of the step. A diode, a thyristor, a gap or a `nonlinear_resistor` keeps the
overshoot: 10 A cut by a contact beside a diode of a table flowed on as −14 A under 2S-DIRK, and
a capacitor discharged through a diode was left at −133 V of 100 V (#334). Nothing warned.

A reversal is not always an error. With the capacitance of a winding beside the diode the current
does swing to the other side. Which of the two it is depends on what the state does within the
step, which the solution at its end does not say.

## Decision

- A step is looked at for an overshoot where an action came before it or it is divided. When it
  overshot into an element that keeps it, it is solved again in short parts of 2S-DIRK whose
  length follows from an estimate of their error, and the steps after it go on in short parts as
  long as something still oscillates, at most 32
  ([numerical-method.md](../numerical-method.md#overshoots-into-a-one-way-element)).
- This holds for both methods, both settings of `switching`, and for the whole circuit as well as a
  part. In a divided circuit only the part in which something overshot is solved again.
- Under the trapezoidal rule, which came in a change of its own:
  - Half steps follow every action there, and a trial step of 2S-DIRK looks behind each of them. Where
    its matrix is refused, or its operating points do not settle, the half steps stay and W226
    tells that the step was not checked. Under 2S-DIRK the run ends there.
  - Every step of three stages ([0022](0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md),
    [0030](0030-three-stages-after-an-action-within-a-step.md)) is looked at. It is solved again also
    where a nonlinear resistor was in another segment after one of its stages than at its start.
  - The step after the short parts is one of 2S-DIRK, which damps what the rule would keep.
  - After the matrix of a short part was refused, half steps solve the rest of the step.
- The error of a state that comes to rest in a short part is also measured by the largest value it
  had since the last command or signal acted. Measured by the largest value of the run alone, a coil that
  once carried 100 A and is cut at 1.7 A kept 0.7 A the other way. Every state is asked by itself, in the
  parts that begin at most twice their own length after that. A command or a signal among the short parts
  gets the full number of parts again; an element that switches at its zero and a gap that sparks over do
  not, since an oscillation repeats them.
- A step at whose start nothing acts, and that no short parts go on into, is solved first as if it
  were not to be divided. Only when an instant or an overshoot is found in it is it divided, and what was
  found is used there. The states are looked at only where a segment of a characteristic changed or a
  diode is contradicted: elsewhere the answer is no.
- With `switching` `grid` the current zeros in such a step are placed within it. Scheduled
  actions and gate signals stay on the grid.
- Where the half steps of [0016](0016-settle-again-with-the-sources-at-the-instant.md) (point 4)
  and the short parts meet, the short parts go first: the half steps are looked at for an
  overshoot, and none are taken among short parts. The half steps after a sparkover stay.
- With `grid`, the step after an element that waited for a zero (a diode, a thyristor, a gap, a
  contact) and acted at the grid point after it stays as it was and is not looked at: the reverse
  current that it takes away never flowed. After a diode that closed so late, a contact that waits
  for its current zero is not asked within the short parts of the step: the excess voltage drives
  a current through it that never flowed either. A breaker opened at 160 A so, and left 4.2 kV in
  a circuit that stays below 1.1 kV.
- The short part that ends a step is taken again, shorter, when a nonlinear resistor stopped a
  current within it, whatever its error: only there do the rows and the controls see the
  derivative. Doing so in every short part lost an oscillation that a thyristor and a table carry
  in turn and that has to be followed into the next steps.
- A short part whose matrix is refused is made longer. A zero crossing is then taken at the start of
  the part, and what is left of the step takes the matrix of a longer part, as in
  [0034](0034-switching-commands-act-at-their-own-times.md). In a part of the circuit that sums
  started ([0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)) the short part takes back
  that its own refusal ends the run, and no other refusal. Where the last of the short parts is the whole
  step, there is no longer one: its refusal ends the run, as it does without short parts.
- In the short parts below 0.05 of a step a contact waits for a diode found with it, and in the
  shortest one after an action an element that blocks is asked after the first stage too, as in 0034.
- The solutions of a step that is solved in short parts do not count for the largest voltage and current
  that set the thresholds of the diodes (1e-6 of them). While such a step is solved, its own solution
  counts, as always; what lasts counts in the next step.
- W275, once per run, says when an oscillation was damped instead of followed.

## Alternatives

- **Two backward-Euler half steps in place of the step.** They never overshoot, but they take
  every current to zero, also one that does reverse (−0.1 A for −9.9 A beside 100 pF).
- **Half steps after every action.** They change most models to first order there, and under the
  trapezoidal rule the overshoot comes one step later.
- **With `grid`, tell the current that is left behind a late diode from one that really was cut**,
  by the coils whose current turned round in the step before. Two coils that meet at a diode
  both carry on while their difference turns round: of 400 such circuits 14 became much worse
  than before (2S-DIRK). Leaving these half steps alone made none worse. What it gives up are the
  coils that a contact cuts at the very grid point at which a diode of the same circuit opens.
- **The half steps of 0016 first**, among the short parts or without a look. In the study, with a
  coil cut in the step that is settled again (408 circuits, 10 µs), more than 10 % of the current
  was wrong in 123 or 111 runs instead of 102 under 2S-DIRK (383 without this decision). In the
  circuits of 0016 nothing changed.
- **Keep the segment of a nonlinear resistor within the step.** A fifth of the current still
  reverses.
- **Short parts of fixed lengths.** From 1e-6 h on, rounding made the matrix of a converter with
  snubbers singular; from 1e-3 h on, they need more factorizations than lengths that follow the
  error, for the same results.
- **No limit of the steps in short parts.** The results are the same as with 32, but a circuit
  that rings for ever would be solved in short parts to the end of the run.
- **Count the largest voltage of the short parts**, or only that at the end of the step. A coil that a contact
  cuts beside nothing but blocking resistances reaches 1 MV and more in them, and a rectifier of
  some 100 V in the same matrix never conducted again, without a warning. Of 900 random circuits
  the rectifier was further off than without short parts in 2 where the end of the step counted, the
  coil being cut close to it, and in none where it does not. No run of 5,423 got further from the
  exact solution by a factor of 1.5 by leaving them out.
- **Under the trapezoidal rule, end the run where the trial is refused**, as under 2S-DIRK. Of 5,937
  random runs brought near the limit of E208, 627 stopped that ended before. With the half steps kept 31
  did, and 11 with half steps for the rest after a refusal. 614 then went on with W226, and in none of
  the 228 of them whose exact solution is known was the error larger than before.
- **Under the trapezoidal rule, leave a step alone where the half steps contradict the same diodes as
  the trial**, since the current then comes to zero as at any commutation. 590 in place of 729 of 3,876 runs of
  random circuits came nearer to the exact solution.
- **Measure what comes to rest so only where voltages and currents do not both change**, to leave
  oscillations out. Any capacitor in the same matrix that charged at the instant of the cut, with nothing to do
  with the coil, passed for an oscillation: 0.34 A of 1.8 A stayed, and 0.80 A in another circuit.
- **Give the full number of parts again at every action.** A capacitor that a thyristor discharged through 1 nH
  swung 50 times in a step, and the thyristor and the diode beside it acted in each half swing. The parts stayed as short as the
  swing until the instants of the step were used up, in that step and in those after it: the capacitor stood at 60 V in place of 0.01 V,
  after 27,000 solutions in place of 280. **Never give it again** left up to 5.9 A in the last of ten coils that were cut in one step.
- **Measure it so in all the short parts.** The results are the same, but a tank that rings beside
  the coil, small against what it once carried, took 7.5 times the solves.
- **Look at every step of the trapezoidal rule.** It mended more, but it changes steps in which
  nothing acts, and up to a tenth more factorizations came with it. It is left for a change of its own.
- **Let the short parts grow faster**, up to 16 times in place of twice, with no margin in the estimate of
  their error. It saved some 40 % of the added solves in converters with snubbers, but 77 in place of 99
  of 462 random circuits with breakers came nearer to the true solution, and 5 in place of 2 got much further from it
  (`interpolated`). Growing as fast with the margin kept lost nothing and saved a tenth of the factorizations.
- **End the run at the first refusal in a part that sums started**, as 0017 has it. The first short
  part, a thousandth of the step, is refused in most of them: such a circuit stopped wherever a
  current was cut. **No short parts there** leaves the overshoot without a word.

## Consequences

- Good: cut currents and discharged voltages end where the circuit brings them, and a reversal
  that is real has the right size. Of 3,876 runs of random circuits under 2S-DIRK 788 came nearer to
  the exact solution by a factor of 1.5 or more, and 6 got further from it by as much; the runs off
  by more than 10 % fell from 877 to 553.
- Good: under the trapezoidal rule 729 of 3,876 such runs came nearer and 18 got further away; the runs off by
  more than 10 % fell from 1,112 to 754. All of 100 circuits that the three stages of 0030 had made
  worse, with up to 1.46 times the true voltage at a coil, now have less than half of that error.
- Good: an instant of `switching` `interpolated` is judged for the part that follows it.
- Bad: a step that is solved again costs up to about 64 parts, and up to 32 steps can follow
  each other so. A run with a deadline for every step has to count with that. Where the step is
  coarse for the converter this happens in every period: a buck converter with snubbers and ten
  steps in a period of its PWM needed up to 18 times the solves. With 100 steps or more in a period
  converters took 1.0 to 1.5 times the solves, 3.3 at most.
- Bad: in time, on one processor and one thread, 12 converters, most with snubbers, took 4 and 38 % more with
  `interpolated` and 58 and 38 % more with `grid` (medians of six ordinary ones and of six chosen for
  their many short parts). The worst, a bridge of six switches with snubbers, took 2.7 and 3.7
  times as long. Eight 12-pulse diode rectifiers whose secondary windings float took 33 % more, with 1 nF
  to the ground 69 %.
- Neutral: where nothing overshoots the time stays. The 54 models of the examples and benchmarks took
  −10.5 to +4.2 % (median −1.3 %, their sum −0.3 %). The instructions of a step rose by at most 1 %
  but for one model (`buck_interpolated`, 1.7 %).
- Bad: with `grid` it does not help where a diode opens at the grid point at which a coil is cut:
  in a three-phase two-level bridge at 30 % of these points with 20 steps in a period of the PWM,
  at 4 % with 100, and at none in a buck converter.
- Bad: a short part has a worse conditioned matrix than the step. Where it is refused the parts are
  made longer and follow an oscillation less closely, and near the limit a run can stop that ended
  before: 10 of 643 random runs that sums started, 34 of 14,620 made to come to the limit while the
  short parts go on, none of 9,073 others. In a second study it was none of 7,000 ordinary circuits;
  14 of 29,371 with many kinds of elements laid over each other, all with a part that floats behind an open
  contact; and 501 of 69,608 made to have a refused matrix or no operating point. Of 109 of these 515
  whose true answer was found, 69 had been within 10 % of it. The run also stops where the
  trial of 2S-DIRK that looks behind half steps is refused, and does not go on with the half steps:
  in the study some such runs were far off without a warning.
- Bad: with `grid`, `events.csv` can hold times between grid points.
- Bad: in the short parts before the last one a gap still sees a voltage of up to 1.4 times the
  true one where a nonlinear resistor stops a current, and can spark over.
- Bad: where an earlier step was wrong and the next one happened to correct it, the result can
  become worse.

## Decided by and use of AI

The maintainer decided on 2026-12-25 to implement it, after eight reviews of the design by other AI
sessions, and to change one existing test (a sparkover that waited for a grid point now comes at its
instant). On 2026-12-29 the maintainer decided, with the times, the runs that stop and the limits
above at hand, to merge it, and to change three more expectations: two tests of #487 in
`short_reversal.rs`, and the counts of three models in `benchmarks/work_counts.json`. On the same
day the maintainer decided to implement the part for the trapezoidal rule as described here, after a
review by another AI session, with W226 for a step that could not be checked, and to change three
existing tests for it. On 2026-12-30 the maintainer decided, with the times and the limits above at
hand, to merge that part, and to give the two circuits that a test in `start_trial.rs` compares the
same states. On the same day the maintainer decided to merge the same measure of the error for 2S-DIRK,
and to change the counts of one model in `benchmarks/work_counts.json` for it. AI carried out the study, the implementation and the measurements, and
drafted this page. The maintainer has not reviewed the wording of this page.
