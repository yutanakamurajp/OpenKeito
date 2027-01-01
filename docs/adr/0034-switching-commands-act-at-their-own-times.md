# 0034. Switching commands act at their own times, whatever the condition of the matrix

Status: Accepted

## Context

With `"switching": "interpolated"` an ill-conditioned matrix (a contact of micro-ohms) widens
the shortest part of a step up to 5 % of it, and every instant closer than that to a grid
point, or to the instant before it, was moved there. A switch closed for 6 % of a step about a
grid point never closed (#329); a contact told to open just before its current zero missed it
and opened half a period later. W276 reported it
([ADR 0018](0018-report-the-switching-commands-that-the-shortest-part-moves.md)).
[ADR 0026](0026-an-instant-remembers-which-commands-it-has-taken.md) had rejected placing such
commands exactly, because single results got worse by an order of magnitude. The cause was
found: where a command leaves a rest of the step too short to damp a mode, the trapezoidal rule
carries it on with alternating signs. And in some circuits the matrix of so short a part is
singular to rounding: the run would stop with E200 or E208.

## Decision

A command (a time of the model, a gate signal) acts at its own time, to 1e-6 of a step. The
wider shortest part stays for zero crossings only. With it:

- After an action with a rest of the step below the shortest part, the trapezoidal rule takes
  the next step in half steps too.
- A part of a step whose matrix is refused does not stop the run. It is solved with the matrix
  of a longer part, up to that of the whole step, by one stage of backward Euler; its states
  then move on by the derivatives found, over the length of the part itself. What is slow moves
  as it should; what is fast waits for the next part. No command moves, and none overtakes
  another.
- In a part that t = 0+ solved by sums a refused matrix ends the run
  ([ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)). There the matrix of a part
  shorter than the shortest part is not asked for at all: that of a whole step solves it from the
  start, in the same way, and settles the diodes at the command. A longer part that is refused
  still ends the run.
- After every part solved in this way, refused or not asked for, the trapezoidal rule takes half
  steps of backward Euler to the end of the step, or of the next step when the part ends one: the
  derivatives of the solution belong to a later time, and must not go on.
- The solution of such a part lies ahead of its end, by up to one step. The row there, and what the
  controls measure, give the current of a coil from its state at the end of the part. What follows
  the voltage (capacitors, lines, loads) and the currents that the solution itself has as unknowns
  (sources, switches, transformers) are those of the solution.
- The states at the start of a part are settled over a trial of 5 % of a step. A diode that opens
  only later in that trial would cut the current of a coil in a part shorter than it. So such a part is
  taken back at its start when a state did not hold from there, however short it is, also where it is
  solved with the matrix of a longer part, up to that length. And where a diode opened at its start,
  half steps of backward Euler solve it under 2S-DIRK too.
- In a part shorter than that trial, that is 5 % of a step, the inner stages after an action are asked
  too. Where a wrong state cuts a coil, its voltage turns its sign from the first stage of 2S-DIRK to
  the end, and the end agrees with the wrong state. An element that blocks and that an inner stage
  contradicts is taken back at the start, or at the first stage when only the second shows it. This
  narrows what [ADR 0037](0037-a-diode-is-looked-at-after-every-stage-of-a-step.md) left out, that right
  after an action no inner stage is asked; every other part keeps that rule, and the diode that is
  rightly open in the rest must still be found within the next step, as ADR 0037 does.
  - Only elements that block. The first stage can carry the current of a diode through zero that
    conducts rightly; opening it cut coils (26 of 28,200 random runs, up to 2.5 times the voltage).
  - Only below 5 % of a step. The trial that settles the states is then longer than the part, and shows
    the states of a later time. In a longer part the trial is as long as the part, and there a moving
    source alone can contradict a right state in an inner stage: a thyristor fired without cause.
  - A contact that waits for a zero, or a fault to be cleared at one, is judged last there, as a gap is
    ([ADR 0025](0025-decide-a-gap-last-and-over-a-short-time.md)): while an element of two states (a
    diode, a thyristor) is found at the same instant, that one acts, and the contact waits for the solution
    with the new states. Nor is its inner stage asked. It does not go back once it has opened, and the current
    of states that are not settled yet can turn its sign: 5.9 A of a coil were cut, 7.8e7 V in one row, without a warning.
- In a part shorter than the shortest part, only what the start contradicts acts at the start. The
  shortest part as a margin reached past the end: an element that only the end contradicts acted too,
  and was taken back, up to the limit of the instants (W270).
- A zero crossing in that solution is placed at the time it belongs to. One that comes after the end
  of the part is not taken in it: the next part, with the commands of its own time, finds it.
- W276 and `moved_instants` stay, and tell of such parts: the components whose commands bound
  them, however short the part, and how late their effect can come (`largest_shift_s`).
  `vanished` stays 0.

## Consequences

- Good: in 5,953 runs of random circuits with contacts of 1e-10 to 1e-6 of the impedance, the
  runs clearly worse than with an ordinary contact fell from 286 to 158 (those left do not come
  from the moving); 26 runs that stopped now complete, and none stops that did not. Of 3,000
  runs with a node that comes to float, 50 stopped with E208, and none does now.
- Good: with every short part refused on purpose, a breaker opened at the wrong zero in 85 of
  400 circuits before, and in none now; no command changed its order, and no leg of a
  converter was short-circuited.
- Bad: beside a refused part a result can be less exact: a pulse too short for its circuit
  charges a capacitor less than it should, and the row at the end of such a part shows the
  solution of the longer one, which a line also sends to its other end. W276 tells of it.
- Bad: in circuits with a line and a part refused beside it, results are mostly farther from the right
  ones than while commands were moved: in 259 of 271 random circuits, by 0.011 of the largest value
  on average instead of 0.006, because of that row and its reflections. 129 more of these circuits
  stopped before, and none does now. With contacts of 0.1 to 10 mΩ no part was refused in 1,000
  circuits with lines.
- Good: without the rule for sums, 280 of 720 runs of PWM converters whose filter needs them stopped at
  a command near a grid point, where 74 stopped while commands were moved; with it the same 74 stop.
  Of 1,800 converters drawn without looking for that need, 38 have it.
- Bad: in those circuits the row at the end of such a part shows the voltages of a whole step later,
  and can be far off. The errors here are counted against the exact solution, or steps 1/40 to 1/50 as long.
  (An earlier count compared with the same circuit without the added resistance, solved by the same version,
  and so missed rows that are wrong in both.) 7,350 runs of random converters, rectifiers, gaps, machines and
  lines need the sums and complete with the commands moved or not. A voltage was off by more than 1.2 times its largest value in 204 of
  them (192 while commands were moved), 58 without W276 (130); by more than 0.1 of it in 5,023 (5,611),
  1,993 without W276 (3,647). The mean error fell in 1,959 and grew in 569.
  The currents of the coils are as before (off by more than 0.1 in 1,778 runs, 1,784 while commands were
  moved). A line passes the row on to its other end.
- Bad: in such a row the currents of a coil and of what is in series with it can differ, and the
  signals of a machine (torque, speed, currents in the rotating frame) are up to one step ahead.
- Bad: there a diode or thyristor, a gap and a contact that waits for a current zero are judged by that
  solution too, and can switch up to a step early, also where the states settle at the command. The later rows follow the states, and are mostly right
  again after one row, but such a shift can last to the next commutation or longer: the last row was
  clearly worse than while commands were moved in 114 of 5,309 runs that need the sums, and better in 78
  (before the inner stages were asked).
- Bad: under the trapezoidal rule the half steps after such a part damp an oscillation of a few steps
  per period, such as a forced commutation (6 % of the voltage of its capacitor in one circuit).
- Bad: there a run can still stop. Of 11,409 runs that need the sums 35 stop that completed while
  commands were moved, and 8 complete that stopped. Of the 35, 17 stop at the matrix of backward Euler
  over a whole step, which is not one of an ordinary step and can be refused where theirs are not; 8 at a
  rest just longer than the shortest part, which follows the condition estimate of the matrix and not its
  componentwise condition; 1 at a part cut by a zero crossing; and 9, in divided circuits, were not
  traced. In one of the 8, a rectifier, the half steps after the action before move the zero of a diode
  by 0.004 of a step, which halves the rest after it.
- Bad: two commands that overlap by a small part of a step now overlap: a short circuit of a
  leg that the moving hid is there. With contacts of 0.1 uohm its current is so large that the threshold
  of the diodes, 1e-6 of the largest current so far, hides their currents from then on: a diode carried 170 A
  backwards for 59 rows, without a warning, also with steps 1/50 as long. With 1 mohm, or with a gap between
  the commands, it did not.
- Bad: more factorizations in ill-conditioned circuits.
- Open: zero crossings are still moved by up to 5 % of a step, without a warning. A coil whose diode is
  held past its zero in this way is cut at the grid point: the row of one circuit is
  off by 107 times, with the commands moved or not. And a command at its own time can bring the wave of a line to its other
  end just before a grid point, where the moved command brought it onto the point: the zero of a diode
  there is then moved, and the line carries the row on. 3 of 3,000 runs with contacts of 1e-10 to 1e-7 of
  the impedance (1,500 circuits) ended 0.033 to 0.056 off, where they were within 0.005 (traced to this in two of them);
  the largest row of the 3,000, also at a line, is off by 1.24 times, without a warning.
- Good: in 12,604 runs that do not need the sums, more than 1.2 times fell from 384 to 280 (323 to 249
  without W276), more than 10 times from 41 to 6, and the mean error fell in 3,533 and grew in 148. Choppers
  that showed hundreds or thousands of times their voltage in the row after a command, with the
  commands moved or not, are right: 100 V behind 0.1 uH with 10 A gave 4.1e4 V, and 0 V now.
- Bad: what is left of the large rows, mostly without a warning:
  - 2S-DIRK leaves about -5 / x of what the rest of the step should damp away (x: the rest over the time
    constant, far above 1). A coil against blocking contacts and an arrester whose
    voltage lies far below their product: one row of 1,830 times (#422). An arrester is not needed: a clamp
    behind a stray inductance does the same, and there is no bound: of 480 choppers with 0.1 nH to 1 uH in the
    clamp 186 are more than 10 times off (153 while commands were moved), the worst 4.6e6 times, without a
    warning. With contacts of 1 mohm the moving changed nothing. A snubber of 0.1 of a step across the switch left none above 10
    times, and neither did the command on the grid point.
  - The two half steps of the trapezoidal rule leave 1 / (1 + x / 2)^2 there: one row of 149 times, in
    circuits that showed none while the commands were moved to the grid point, and of 3,997 times in the choppers above.
  - A rest shorter than the time constant shows a voltage that is really there: tens of kilovolts in one circuit.
  - In 540 choppers under 2S-DIRK the row after an action was off by up to 1.1 times the source in a part
    below 5 % of a step (the first overshoot above; the states are right), and by up to 0.95 times in a
    longer one, where the end alone is judged, as before.
  - Rows that were the same while commands were moved: a machine whose initial currents do not fit the
    circuit, up to 5.7 times in the first row; a synchronous rectifier, up to 10 times, and a flyback
    converter, up to 8.3 times (these two were not traced).
  - Five trapezoidal runs with a line, up to 1.8 times, that showed none while the commands were moved: the
    command is no longer on the grid point. The history of a line is joined by straight lines between the rows, so
    a wave arrives up to a step early, and a zero crossing near the grid point is moved onto it. With the command
    0.02 to 0.1 of a step further from the grid point the results are the same as while commands were moved.
- In 14,578 random runs, compared with steps 1/50 as long, the mean error
  fell in 2,412 and grew in 303, by more than 0.01 in 415 and 11. More than 1.2 times without a warning: 445, 437 while commands were moved.
  They are two sets:

  | Runs | Mean error fell / grew | By more than 0.01 | More than 1.2 times without a warning, moved / now |
  | --- | --- | --- | --- |
  | 12,122 of 17 kinds of circuits of ordinary use (converters, breakers, faults, machines) | 1,435 / 212 | 217 / 4 | 403 / 410 |
  | 2,456 of 4 kinds of bridges with contacts made very hard | 977 / 91 | 198 / 7 | 34 / 35 |
- Good: circuits crowded with contacts that wait for a zero, faults, gaps and thyristors, against steps 1/400 as
  long (8,225 runs): more than 10 times fell from 112 to 62, more than 1.2 times without a warning from 87 to 64; the mean
  error fell in 2,124 and grew in 484; 51 are newly above 1.2 times, 174 no longer. Against the exact solution of 14
  kinds of choppers (3,024 runs): 140 to 0, 267 to 14; fell in 704, grew in 41. With a contact or a fault that waits in
  the circuit of the 5.9 A above (591 runs each) more than 10 times fell from 46 to 0.
- Bad, **form 1**: a contact that waits can miss its zero. A charged capacitor is switched onto the node behind a contact and
  its diode just before a grid point. The diode opens first; meanwhile the capacitor has discharged, and the leak through the
  blocking diodes runs in the old direction again. What is right follows from the exact solution with the leaks.

  | Wrong runs, of circuits made for it | Commands moved | Now | Warning |
  | --- | --- | --- | --- |
  | dc source, must open (180): stays closed to the end | 72 | 108 | W221 in all |
  | dc source, must stay closed (396): opens | 90 | 32 | none |
  | ac source, must open (90): opens at a later zero, up to half a period late | 22 and 14 | 40 and 14 | none, and W277 |
  | ac source, must stay closed (54): opens | 14 | 3 | none |

  So the ac runs that are wrong without a warning go from 36 to 43 of 144; 18 runs get worse and 11 better. W221 tells only of a
  contact that still waits at the end of the run. The commands of these runs lie 1e-5 to 1e-2 of a step before a grid point,
  where moving them could hide the error. With the command anywhere in the step the zero is missed as often as before: in 59
  of 60 runs where the capacitor discharges with 0.3 of a step or less, in 21 of 60 with 3 steps, in none with 10. A step of
  1/30 of that time constant found the zero in all of 48 runs, one of 1/10 in 44.
- Bad, **form 2**: where the sums solve `t = 0+`, one row can be hundreds of times too large. In a rectifier with a brake
  chopper the switch cuts the coil of the brake 2e-6 to 1e-5 of a step before a grid point: the row shows −417 kV; it was 1.3 kV
  while commands were moved, and steps 1/50 as long give −462 V. Of 1,800 variants 24 show more than ten times 1.3 kV (up
  to 322 times), all with 2S-DIRK, and none was while commands were moved. W222 and W276 come, but do not say which row. With the command on the
  grid point, or 2e-5 of a step or more before it, none is; contacts of 1 mohm show it as those of 2.4 uohm do.
- Bad, **form 3**: in a three-phase bridge of two levels whose dead time, or the time between two commands, is 1e-5 to 1e-3 of a
  step, both diodes of a leg can close at the instant at which one switch opens. They short the dc side until the next command, without a
  warning. While commands were moved this happened too: in 49 of 1,400 random bridges, in 60 now. Of 700 bridges
  compared with steps 1/50 as long 6 are newly more than 1.2 times off (1.5 to 2.0 times) and 4 no longer. The new ones have contacts of 0.3 uohm
  and less that block with 5e8 ohm and more. With 10 uohm or 1 mohm, or with all commands at multiples of 0.01 of a step, there are no more
  than before, but not none.
- Bad, **form 4**: a diode that should take over a small current opens at once, and then the opposite diode of the leg can close.
  - The first half is older than this change (#464). When a switch opens, or another phase switches, the states are settled over the rest of the step.
    A current that would reach zero before the end of the step, but only after the next command, opens its diode at the action. The coil
    loses that current, without a warning.
  - Where the next command is less than 0.05 of a step away, the inner stages now find the error and the right diode closes again; while
    commands were moved the current was lost.
  - Where it is 0.05 of a step or more away, the solution swings past zero and shows the opposite diode forward. When less than 0.05 of a step is left
    then, the inner stages close that diode, and the coil starts from a current of the wrong sign. Before, most often no diode closed there.
  - In the smallest circuit (one leg, a coil and a dc voltage) with the next command 0.055 of a step later, 0.89 of the current at the opening is lost
    instead of 0.81. In 270 variants of it the loss grew by more than 0.05 of that current in 14, all with the next command 0.055 to 0.085 of a step
    later, and by 0.09 at most; it fell by more than that in 50, all with the next command 0.02 or 0.04 of a step later.
  - In 1,400 random bridges of two levels (at least 7,700 commands each, against the exact solution) the rms error of the coil currents and the output
    voltages fell by more than 10 % in 82 and grew by more than 10 % in 12, to 1.44 times at most. No warning comes. Of the 12, 8 were looked at, and
    the step that added most was of this form in all 8.
  - With steps 1/50 as long that rms error was at most 1.3e-6 of the peak in the 8 bridges solved so (4 of them among the 12).
  - *Measured again on 2026-12-30.* The counts above are from before #334. Since then the inner solutions judge the small rests of a step, and most of
    this form is gone: of 4,000 openings of one leg made to show it, those that lost more than 2 % of the current fell from 92 to 9 with 2S-DIRK and
    from 412 to 40 with the trapezoidal rule. The loss was at most 0.012·V·h/L (V the dc voltage, h the step, L the coil). In 3,150 runs of
    random converters with ordinary values it changed no coil current by more than 1 % of its rms value. The 1,400 bridges were not solved again.
    The maintainer decided on 2026-12-30 to leave the rest as it is and to close #464.
- Bad: a `timer` with `"count_from": "instant"` and an off-delay can lose a pulse of its input that is over within 1e-6 of a step
  after a command, when the matrix of the part after the command is refused. The gate that the pulse
  switches acts at the command, though its time is a little later. When the part is solved again the timers give back what
  they took in after its start, the pulse too, and it is over by then: the switch that it closed opens at
  once. That giving back is needed (without it 39 of 1,300 random circuits had switchings too many, with it 7, which have
  another reason), but it goes too far here: 90 of 200 circuits made for it had wrong switchings, and none without it.
  W276 comes in all 200, but does not tell of the pulse. In a circuit of one timer the result is wrong when the pulse ends up to 1e-6 of
  a step after the command and right when it ends later, also with the command 2e-6 of a step earlier.
- Bad: with some 25 diodes or more whose currents come to zero together with that of a waiting contact, the instant
  can repeat up to its limit (W270), in 50 of 240 runs made for it; in none while commands were moved. In
  the runs looked at the rows were right.
- Bad: three of the 8,225 crowded runs that were right while commands were moved show 162, 2,880 and 2.1e6 times
  in a row. In one the end of a part, in wrong states, shows a zero of a contact that carries 4 A, and nothing else; in one a contact
  that closes at a zero of its voltage takes a wrong one (not traced); in one a switch opens with 17.5 kA, and only
  coils can take them. W221 comes in all three, for a contact that still waits at the end, and does not point at the row.
- Open: outside these short parts a contact is still judged together with the diodes, and within them by the end of
  a part in wrong states when nothing else is found there, as before (#436): two contacts cut 4 A in one of
  the crowded runs, 2,200 times in a row, with the commands moved or not.
- Bad: 4 of 28,200 runs stop that completed before the inner stages were asked. Each closes a diode, rightly, and its
  next zero crossing leaves a rest of the step longer than the shortest part, whose matrix is refused in a
  part that `t = 0+` solved by sums.
- Bad: in 6 of the 28,200 the mean error grew when the inner stages were asked; it fell in 167. In 4 a diode
  now carries its current on after the command, rightly, but its zero just before the grid point is moved onto
  it: one row shows the diode conducting, off by up to 0.97 of the voltage. In 2, legs of three levels with
  a snubber, the trial closes the clamp diode 0.0006 to 0.006 of a step too early, before and after, and an
  inner stage then closes the diode of a neighbour as well: one row, off by up to 0.94 in one of them.
- Bad: in circuits crowded with diodes, gaps and commands within 1 % of a step (1,000 random runs) a voltage
  more than 1.2 times off is in 12 runs instead of 68 (39 while commands were moved), and the mean error fell in 169, but it grew in 57:
  either the states are right now, and the diodes that must open just after the grid point open too late, which
  leaves a current in a loop of contacts; or several elements contradict their states at one instant, and
  both answers are wrong.
- Bad: under the trapezoidal rule a diode that the rest of the step rightly keeps open is not found when it
  must close within the next step, and the coil loses current
  ([ADR 0037](0037-a-diode-is-looked-at-after-every-stage-of-a-step.md)). Taking a short part back at its
  start brings that also to circuits with contacts of micro-ohms: the largest error of a current grew in 156
  of 2,404 trapezoidal runs (by up to 0.32 of its largest value) and fell in 5, while the mean error fell in
  373 and grew in 57. Under 2S-DIRK, where the diode is found, the mean error fell in 402 of 2,504 and grew in 15.
- Rejected: the coefficient of the ordinary step, instead of backward Euler over a whole step, where the
  sums solved `t = 0+`. 28 of the 35 stops go, and the largest row falls from 2.9 to 1.7 times.
  But of 4,573 runs (before ADR 0037) the largest voltage error grows in 181 (it falls in 888) and the mean error in 17 (347),
  and the row beside a command near a grid point no longer shows the solution one step ahead.
- Rejected: taking a refused command at the instant before it, or solving the rest of a step
  as if the command had come earlier. Short pulses vanished, or gave a capacitor many times
  their charge, and a contact could still open at the wrong zero.

## Decided by and use of AI

The maintainer decided on 2026-12-25 that commands are no longer moved, that a run must not
stop where a short part cannot be solved, and that W276 stays, after an independent review of
the design. AI carried out the investigation, the prototypes, the measurements and the
implementation, and drafted this page. How a refused part is solved was worked out during the
implementation; the maintainer accepted it on 2026-12-25, after an independent review of the
change. The maintainer decided on 2026-12-26 that the change goes in with the loss in circuits with
lines written down, and that the parts which `t = 0+` solved by sums take the matrix of a whole step
from the start, with the half steps after them, the currents of the coils and the places of the zero
crossings described above. That a short part is taken back at its start came after that, from an
independent check that found rows thousands of times too large. The maintainer decided on 2026-12-26 that the
inner stages are asked in short parts after an action, as described above, that what stays wrong is written
down here, and that the change goes in after an independent check, the tests on Windows, the comparison with
another program and the measurement of the run times. The row that 2S-DIRK overshoots is left to #422. That
check found that a waiting contact was judged in states not settled yet, and that is why it is judged last. The
maintainer decided on 2026-12-26 to take this form and to redesign how the states of a short part are settled
(#436, #422), with the runs that stay wrong in view. That redesign was tried, reviewed and put aside, and a second
independent check found forms 1 to 3 as they are told above. The maintainer decided on 2026-12-27 that the change goes in
without the redesign, with these three forms written down. Form 4 was found on the same day, by a later independent check. The
maintainer has not reviewed the wording of this page.
