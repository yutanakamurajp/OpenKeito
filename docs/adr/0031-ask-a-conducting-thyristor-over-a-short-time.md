# 0031. A conducting thyristor is asked over a short time whether its current ends

Status: Accepted

## Context

After an action the states of diodes and thyristors are settled with one trial step of backward
Euler to the end of the step ([numerical-method.md](../numerical-method.md#diode-states)). A
capacitor that takes the current of a thyristor away for less than that is empty at the end of
the trial: the thyristor, whose gate is off, should have gone out and conducts on. When its
partner in a leg is fired later, both conduct to the end of the run (#397). No warning told of
it.

ADR 0025 asks a gap, and a blocking thyristor that is fired, with shorter and shorter trial steps.
The same question to a conducting thyristor ends most of the false short circuits, but hides real
ones: a trial step that ends the current says nothing when the lower arm is fired before that. In
the random circuits below the real short circuits that were missed went from 34 to 48 (trapezoidal
rule).

## Decision

With `interpolated`, and only while a thyristor conducts whose gate is off:

1. The trial step that settles the states is made shorter by a factor of 4 until it ends before the
   next command: a time of the model, a gate signal, or a change of an input of a `timer` with
   `count_from: "instant"`, whose delay may end within the trial. When the matrix of so short a
   trial is refused, the next longer one is taken.
2. Within a trial, a thyristor that is fired changes before one whose current ends. The one that
   waited goes out in the end unless it carries a forward current then: beside the one that was
   fired, its reverse current can be below the tolerance.
3. The states are settled again with shorter trial steps, down to 1e-4 of the step. The first that
   ends the current of such a thyristor gives the states. It has to end it from the states before
   the instant as well as from those found so far: what a longer trial fired can end the current
   before its time. When the thyristor conducts at the end of a trial within its turn-off time,
   shorter ones are not asked: it would conduct again. The shortest trial comes first; when no
   current ends in it, nor changes so fast that it would end within 10 times the longest trial, the
   others are left out.
4. The turn-off time of a thyristor put out so counts from the end of its current: where the line
   through the current before the instant and the current at the end of the longest trial that does
   not end it comes to zero, but not after the shortest trial that does. When the shortest of all
   ends it, that is the instant itself. The turn-off time is over when the trial that put the
   thyristor out ends more than twice that time after the current does.

In a part that `t = 0+` solved by sums
([ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)) none of this is done, to the end of
the run: a refused matrix ends the run there, and the shorter trials would ask for matrices that nothing
else asks for (ADR 0034 leaves out those of short parts for the same reason). Where the run solves its
switching over the whole circuit (`solver.switching_by_parts` is `false` in `summary.json`), one such
part is enough for the whole circuit.

`grid` is as before: nothing places the zero of the current within the step there.

### Added on 2026-12-28: W278 for a very short reversal (#487)

The trials also find reversals of some nanoseconds to microseconds that snubbers make when another
arm is fired. Without `turn_off_time_s` the thyristor is ideal and goes out; a real one conducts on. In 6,000 runs of
six- and twelve-pulse rectifiers whose values were spread widely (2S-DIRK and the trapezoidal rule, against steps of 1 us with a
turn-off time of 50 us), 79 became worse with this decision, the currents by up to 60 % of their
largest value. In 6,000 runs with usual values none did.

5. A run in which a trial puts out thyristors whose current was in reverse for less than 5 us, and whose
   turn-off time is shorter than 5 us and than the reversal, completes with one W278. It names them, with
   the number of times and the first time, and says to set `turn_off_time_s` to 5 us or more and
   to compare. No trial is added, and no result, event, count or other warning changes.
6. The length of the reversal is T (1 - i/i0), between the length of the trial that ends the current and T: T is
   the longest trial that does not end it, i the current at its end and i0 that before the instant. A trial is one
   step of backward Euler, so (i0 - i) T is the charge that the circuit takes from the thyristor, and the
   reversal lasts until i0 has brought as much. For a capacitor that takes a steady current over this is C V / i0,
   exactly; for an RC snubber it is too long, never too short.
   Rejected: T itself, the first form. The trials are a factor of 4 apart, so with a step of 50 us it is
   12.5 or 3.1 us, and reversals of 3 to 5 us, which gave currents wrong by 57 to 85 %, were not told of.
7. A thyristor that conducts again at the same instant, within its turn-off time, has not switched and is not counted.

The limit of 5 us is a choice, not a value from a standard. Turn-off times "range from several microseconds to as high
as several hundred microseconds" (SCR Manual, 5th ed., General Electric, 1972, section 1.4), and a thyristor whose
circuit gives it less than its turn-off time may conduct again (the same, section 5.1.3). 5 us is near the lower end, so
that a reversal below it is too short for nearly every device; a special gate-assisted thyristor reached 3 us
(Schlegel, Lowry and Moore, NASA CR-134951, 1977).

Rejected: not to ask a thyristor whose own gate ends at the very instant at which the trials ask it, which was agreed
to first on the understanding that nothing this decision had put right would be lost. That does not hold:

| | As proposed | Only where another thyristor is fired at the instant |
| --- | --- | --- |
| Of the 79 worse runs, right again | 63 | 61 |
| Commutation with the gate ending at the same instant, 1,496 runs: right now and wrong again | 237 | 134 |
| Of 1,926 runs with a reversal of 5 us or more: wrong again | 38 | 30 |

What is lost is back at the error from before this decision (32 and 22 % of the largest current in the median, false short
circuits that last to the end of the run), without a warning. The rectifiers it puts right have snubber resistances of
0.05 to 5.3 times the rated impedance, and none has usual values. Rejected as well: to
keep every thyristor lit that a longer trial finds conducting. By construction that is each one that a shorter
trial puts out, so that it takes back most of what the shorter trials are for (251 and 229 of 1,496 runs each).

### Added on 2026-12-30: the voltage of the thyristor tells of short reversals, too (#493)

The trials measure only what they put out. An arm that goes out in the first one, or whose current passes through zero
within a step, had no W278, and with steps of 1 and 2 us no reversal of 1 to 5 us had one.

8. A thyristor whose turn-off time is shorter than 5 us measures the time from the zero of its current until a
   forward voltage is back, from the solutions at the ends of the parts of the steps that are kept. The sign of the
   voltage changes on the line between the two ends of a part. Where the voltage is forward at every end for 5 us, the
   length of the first part is taken. The rule of 5 stands: less than 5 us, and longer than the turn-off time,
   counts for the same W278, and what a trial counted at the same instant counts once. Nothing is solved, and no
   result, event, count or other warning changes.
9. `grid` is left out. The zero of the current and the return of the voltage are both up to a step late there, so that
   the time between them says nothing about 5 us (in an independent check of the prototype the return could be measured in 8 of 120
   rectifiers, against 112 with `interpolated`).

Rejected: a warning of its own (the cause and the remedy are those of W278); to count as well a reversal within a first part
longer than 5 us, whose length is not known (1 more found and 1 more false one in the design); to run again
with a turn-off time of 5 us and compare (twice the time; the hint says how to do it by hand). To count without
regard to `turn_off_time_s`, as the prototype did, would have broken the promise of the hint: it told of 42 of 160 runs with
5 us and of 47 with 50 us. With the rule it is none of them, nor of 800 others.

## Consequences

- Good: 983 random circuits of a leg with a commutating capacitor (new seeds, 10 us, against an exact
  solution), 348 with a real short circuit; 2S-DIRK / trapezoidal rule. "Before" is the version in
  which commands keep their time (ADR 0034), "asked only" is the search of 3 without the rest, counted
  before the last changes of ADR 0034, when the other two rows were 656 / 514 and 861 / 710 correct:

  | | Correct | False short circuits | Real short circuits missed |
  | --- | --- | --- | --- |
  | Before | 665 / 528 | 183 / 237 | 42 / 35 |
  | Asked only | 817 / 670 | 68 / 101 | 51 / 48 |
  | This decision | 867 / 724 | 66 / 102 | 3 / 2 |

  With a step of a fifth the search alone still missed shorts that were right before; this decision
  did not in 594 circuits. No run stopped anew.
- Good: 1,178 circuits made for what ADR 0034 does last (gates and contacts within 1e-6 to 1e-2 of a step of
  each other beside a refused matrix, a line at the leg, a gate from a `timer` that counts from the instant,
  a contact that waits for its zero): 690 / 628 correct before, 938 / 877 now, 356 / 395 and 88 / 111 false
  short circuits, 4 and 2 newly wrong. In 450 others the matrix of a trial was refused in 900 of 1,800 runs, and
  no run stopped anew.
- Good: legs whose lower gate comes from a `timer` that counts from the instant, both methods, against
  an exact solution. With an input that changes after the action and within the trial step, 39 of 120
  real short circuits were missed before the change of that input counted as a command, and none
  since; with an input that is a pulse of a carrier within that time 142 of 300, and none since. The
  version before this decision missed 24 and 45. In 600 runs of random circuits with such a timer 6 are
  better and 1 is worse; the one gives what it gives with the same gate from a `time_series`
  (within 1e-11 of the peaks). In 464 runs of other legs with such a timer 3 are newly right, and 1 is a
  new false short circuit: the current ends 0.003 of a step before the gate comes, and the same gate from
  a `time_series` gives it, too (#420).
- Good: rectifiers, phase control, tap changers and converters without a capacitor beside the
  thyristors give the same results. With snubbers some change a little: in 32 of 377 six- and
  twelve-pulse bridges the error of the currents changed by -2.1 to +0.6 % of their peak.
- Bad: more factorizations: 1.3 to 1.4 times in these circuits on average, up to 1.7 times in a group
  of them, 1.0 to 1.5 times in bridges and with PWM behind a thyristor (`thyristor_rectifier` in
  `work_counts.json`: 252 instead of 212); the solves grow by up to 23 % in a group.
- Bad: a step takes longer in circuits with thyristors, by more than half with many of them and snubbers
  (i9-12900K, WSL, one core, averaged over 12 orders of the functions, before and after this decision on top
  of ADR 0052). "On one bus" is one source for all bridges, so that every firing asks the thyristors of all
  of them:

  | Circuit | Factorizations | Time of a step | Instructions of a step |
  | --- | --- | --- | --- |
  | `thyristor_rectifier` | 1.19 times | +1.56 % (90 % interval +0.5 to +3.1 %) | +0.75 % |
  | 1 bridge | 1.20 times | +7.92 % | +4.86 % |
  | 4 bridges, each with its own source | 1.19 times | +5.57 % | +4.23 % |
  | 16 bridges, each with its own source | 1.19 times | +5.63 % | +4.75 % |
  | 4 bridges on one bus | 1.20 times | +13.02 % | +10.84 % |
  | 16 bridges on one bus | 1.43 times | +42.61 % | +38.66 % |
  | 4 bridges on one bus, an RC snubber at every thyristor | 1.65 times | +53.46 % | +46.02 % |

  Nine groups of models without a thyristor took -1.11 to +1.26 % (the largest is `three_phase_fault`, interval
  -0.3 to +1.9 %), and the 57 models counted take -0.11 to +0.75 % instructions per step. #475 is to make
  the search lighter; [ADR 0055](0055-keep-the-order-of-the-entries-and-the-vectors-of-the-sparse-factors.md) is
  the first part of it, and the table is from before it.
- Bad: in these circuits and 1,969 others, 1 (2S-DIRK) and 0 (trapezoidal rule) real short circuits
  are newly missed, without a warning, and 1 and 4 false ones are new. In 4,959 other circuits, with
  bridges, resonant and auxiliary commutation, it was 8 and 5 missed (185 and 164 before, 45 and 23
  now) and 6 and 16 false (690 and 837 before, 219 and 321 now). In most of the missed ones the
  forward voltage returns within the turn-off time and within the part of the step after the
  action, and the thyristor stays off; a smaller step does not always help. In the false ones the
  current ends shortly before the command that decides, and the trial steps, which end up to four
  times earlier, do not reach that end. A warning for a decision that so little settles is #420.
- Not solved, and without a warning (#418): a thyristor whose own gate ends after the capacitor is
  connected, but before a forward voltage returns (0.0005 to 0.015 of a step in the circuits
  found). It is still fired when it is asked, and the end of a gate does not settle the states
  again. To ask a thyristor that is fired, too, ends these false short circuits, but made 11 to 25
  of 365 to 635 circuits worse, and is left for later.
- Not solved, and without a warning (#419): a current that begins to fall slowly after the action (a
  second coil and capacitor in the way of the commutating current): the shortest trial finds it
  unchanged, and no other is asked. To ask always finds most of them, but takes 364 instead of 252
  factorizations in `thyristor_rectifier`.
- Not solved, and without a warning of its own: every thyristor in a part that `t = 0+` solved by sums, for
  example one that feeds a coil in two pieces with 0.1 uohm between them. The results there are those of
  the version before, to the byte. W222 comes only when the interval of `t = 0+` was widened as well: with
  1e-7 and 1e-8 ohm in that circuit no warning tells of the sums, with 1e-9 ohm W222 does. Leave the small
  resistance out, or make it 100 to 1000 times larger. First, the shorter trials were asked for there, too:
  that circuit then stopped with E208 (a condition of 7e12, limit 1e12) at a contact elsewhere in it.
  Rejected: trials of 0.05 of a step and more only (4 of 129 random circuits still stopped anew, trapezoidal
  rule), and to pass over a refused trial without keeping the refusal (no stop, but no more circuits
  right than without asking, for 10 % more factorizations).
- Not solved, and without a warning of its own (#466): a contact with `open_at_current_zero` in the way of the
  commutating current, that has been told to open and waits for a zero of a small current. The
  commutation takes this current through zero at once: the contact opens, and the thyristor should
  conduct on. The contacts are judged after the diodes and thyristors have settled (ADR 0034), so that
  the thyristor is put out first. Of 400 runs of circuits made for it 163 were right before and are
  wrong now, all without a warning. Smaller steps do not help: with 1/10 and 1/50 of the step the
  version before was wrong, too.
- Not solved, and without a warning (#467): a thyristor that goes out and is fired again within the same step
  can give a row right after that is further off than when it was taken to conduct on: the capacitor
  and the coils then swing faster than the step can follow. In a leg of 400 V and 40 A the row after
  the action gives 9.7 A instead of 39.7 A, the next one 40.2 A, and with half a step 39.1 A
  (2S-DIRK). Under the trapezoidal rule such a swing can stay for many rows, as before.
- Not solved, and without a warning of its own (#468): in a twelve-pulse bridge the firing of one arm sends the
  current of the snubbers through another that conducts, and takes its current nearly to zero. In 2 of
  972 runs of bridges in ordinary operation the other arm is put out although some current is left; 73
  of the 972 became better. In one bridge that was looked at, a tenth is left (290 of 2,570 A), and
  the voltages of the snubbers just before the firing, whose time constant is 0.28 of a step, are up to
  17 % off: the current computed from them does change its sign. With a third (2S-DIRK) or a quarter
  (trapezoidal rule) of the step that arm conducts on, in another bridge with half the step. W278 tells of
  it only where the reversal is found to be shorter than 5 us.
- W278, counted against the version before it (20,964 runs; nothing else in any of them differs):

  | Runs | | With W278 |
  | --- | --- | --- |
  | Six- and twelve-pulse rectifiers, values spread widely: the 79 that became worse | 79 | 78 |
  | The others of these | 5,921 | 364 |
  | Six- and twelve-pulse rectifiers, usual values | 6,000 | 9 |
  | Commutation by a capacitor, 10 us, gate ending before or at the instant, right | 2,555 | 492 |
  | The same with steps of 10 to 50 us, a reversal of 5 us or more, right | 2,203 | 2 |
  | Examples and representative models | 54 | 0 |

  The 2 have reversals of 5.06 and 5.10 us. The 492 are right for an ideal thyristor and too short for a real
  one; of the 2,891 right runs with a reversal below 5 us, 933 have it. With a turn-off time of 5 us none of the
  14,400 runs of rectifiers (2,400 of them with new seeds) has it any more.
- Not solved: W278 does not find every run that a turn-off time changes. In the 14,400 runs a turn-off time of 5 us
  changed a current by more than 1 % of the largest in 428, and 352 of these had W278. Among the others are
  thyristors that no trial puts out: their current passes through zero within a step, and the forward voltage is
  back in less than 5 us, after the gate has ended. This happens without snubbers, too, and with usual values (6 of 8
  such runs had no W278). Point 8 now tells of them where the step is short enough.
- Solved by point 8 for steps up to 5 us (these are the counts before it): the shorter the time step, the fewer
  reversals W278 tells of. One longer than the first trial puts the
  thyristor out in it, and is not measured. That trial is the first stage, 0.29 of the step with 2S-DIRK and half of it
  with the trapezoidal rule, less after a command within the step; so all reversals up to 5 us are within reach only
  with steps longer than about 17 and 10 us. In an independent check, of circuits whose reversal is known in closed form
  (200 for each step, 0.05 to 5 us; the thyristor goes out in all):

  | Step | With W278 | Of those with a reversal of 1 to 5 us |
  | --- | --- | --- |
  | 1 us | 67 of 200 | 0 of 73 |
  | 2 us | 87 of 200 | 0 of 78 |
  | 5 us | 138 of 200 | 18 of 69 |
  | 10 us | 164 of 200 | 36 of 66 |
  | 20 us | 184 of 200 | 44 of 59 |
  | 50 us | 189 of 200 | 59 of 70 |
  | 100 us | 189 of 200 | 61 of 72 |

  Of the 382 without it 362 went out in the first trial, and for 20 the estimate was above 5 us. Of 66 rectifiers with
  W278, 9 still had it with a fiftieth of the step, although a turn-off time of 5 us changed 57 by more than 1 %. So a
  W278 that goes away with a smaller step is not solved, and the hint says so. To tell of what the first trial puts
  out needs the time until the forward voltage returns, which point 8 measures.
- Not solved: a reversal of 3 or 4 us through snubbers whose time constant is near it can be taken for one above
  5 us, without W278 (in a test rectifier with a step of 50 us the currents were 57 to 59 % off in two of the
  angles and loads tried). Not looked at by the trials are a part that `t = 0+` solved by sums, and `grid`. With `turn_off_time_s`
  none of this matters.
- Good (point 8): 700 circuits whose reversal of 1 to 5 us is known in closed form, 100 for each step, both methods, and as
  many with a longer one, of which none has W278 before or since:

  | Step | W278 before | W278 now |
  | --- | --- | --- |
  | 1 us | 0 | 100 |
  | 2 us | 0 | 100 |
  | 5 us | 9 | 100 |
  | 10 us | 27 | 75 |
  | 20 us | 56 | 82 |
  | 50 us | 84 | 90 |
  | 100 us | 92 | 98 |

- Good (point 8): 1,000 random circuits with commutation by a capacitor (new seeds, both methods), 932 of them with an exact solution
  to compare with; 2S-DIRK / trapezoidal rule:

  | Step | Shortest reversal | Circuits | W278 before | W278 now |
  | --- | --- | --- | --- | --- |
  | 1 to 5 us | below 1 us | 128 | 91 / 105 | 121 / 120 |
  | | 1 to 5 us | 10 | 1 / 3 | 10 / 10 |
  | | longer | 344 | 0 / 0 | 0 / 0 |
  | 10 to 50 us | below 1 us | 121 | 75 / 71 | 79 / 72 |
  | | 1 to 5 us | 13 | 7 / 8 | 11 / 12 |
  | | longer | 316 | 14 / 24 | 14 / 25 |

  The ones missed with short steps are all below 0.6 ns. In all of the last row the currents are more than 1 % off, so that
  the run goes another way than the exact solution. Of 1,292 rectifiers and inverters with usual values and no
  reversal below 5 us (steps of 10 to 50 us) none has W278; 3 more have such a reversal, and W278 does not tell of it. Of 520 other
  circuits (faults, phase control, the bridge of #488), one more has it without such a reversal. In 8,360 runs of 3,100 random circuits, and in the examples and representative models, nothing but W278 differs from the version before.
- Good (point 8): it costs almost nothing where nothing is measured. One flag, for the circuit or for each part, says that an element changed its
  state since the last part of a step, or that a reversal is not over; without it the thyristors are not looked at. In the first version each
  was looked at in every part, at about 50 instructions for each thyristor and step. Instructions of the steps without the C library, one thread,
  against the version before point 8 (the changes for #425 are in both columns):

  | Models | First version | With the flag |
  | --- | --- | --- |
  | `thyristor_rectifier` | +1.28 % | +0.02 % |
  | 30 groups of 1 to 4 rectifiers of 6 and 12 pulses, on one bus or in parts of their own, 5 and 50 us | +0.44 to +3.01 % | +0.02 to +0.13 % |
  | the other examples and representative models | -0.07 to +0.22 % | -0.07 to +0.22 % |

  The flag is set where a change of the matrix is noted (`touch`), which every change of a state goes through, and a debug build checks in
  every part that no thyristor had something to measure without it. In 11,178 runs of random circuits every
  W278, with its times, is as in the first version. The time has not been measured with the flag.
- Not solved (point 8): with steps longer than 5 us a reversal that begins and ends within one part is left to the trials.
  Those below about 1 ns can be missed with every step: the thyristor then conducts on in the run, too.
- Not solved (point 8), found in the independent check of the implementation. The results are the same in all of these, only the
  warning is missing or too much, and the version before told of none of the first two:
  - Where the action of another element makes the forward voltage jump back, the line between the ends of the part puts its return
    too late. Of 30 reversals of 1 to 4.9 us W278 told of 30 with a step of 1 us, 27 with 2 us, 22 with 5 us, 13 with 10 and
    20 us and 2 with 50 us. None of 30 between 5.2 and 20 us had it.
  - A shallow reversal that lies within one step need not put the thyristor out in the run, at more than 1 ns, too: under a smooth
    voltage 8 of 36 reversals of 1 to 5 us did not with a step of 5 us, and none was missed so with 1 and 2 us. Where the thyristor went
    out, W278 told of it with every step up to 5 us.
  - A reversal a little above 5 us can have W278 where the voltage returns smoothly: with a step of 5 us 10 to 14 of 40
    between 5.2 and 10 us (the ones looked at were up to 6.8 us), with 10 us 21 to 28, and with 50 us 3 to 7 of 40 between 10 and
    50 us. With 1 us there was none, with 2 us 2 of 74, and none above 50 us with any step.
  - An arm that a long step puts out while some amperes still flow (#523, older than this) can have a forward voltage for more than 5 us
    from then on, and W278 takes that for a reversal shorter than the first part: in 1 of 47 runs of converters (trapezoidal rule, 20 us).
- Not solved: false short circuits whose current zero lies within the step but is placed wrongly by
  the step after the action. They fall with the step.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after two independent reviews of the design, to implement it
with the end of the current on a line and the second commutation within the turn-off time, which the
second review added, and agreed to the rewritten counts of `thyristor_rectifier`. On 2026-12-28 the
maintainer decided to take it in as it is, knowing the times in the table above. The maintainer decided on
2026-12-28 to warn of the short reversals (W278) and to leave the results as they are, after the counts
showed what not asking would lose. The maintainer decided on 2026-12-30 to extend W278 to the reversals that the voltage
tells of (points 8 and 9), after an independent check of the design had asked for the rule of `turn_off_time_s`. AI carried out the
investigation, the prototypes, the measurements and the implementation, and drafted this page;
other AI sessions reviewed the design. The maintainer has not reviewed the wording of this page.
