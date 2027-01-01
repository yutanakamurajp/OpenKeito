# 0025. A gap is decided last, and one that had to wait is asked again over a shorter time

Status: Accepted

## Context

After an action the states of diodes, thyristors and gaps are settled with one trial step of
backward Euler, and all contradicted elements change at once
([numerical-method.md](../numerical-method.md#diode-states)). A diode that changed wrongly
changes back in the next round. A series gap (`sparkover_voltage_v`) does not: once sparked
over it conducts until its current comes to zero. On a bus that a diode holds at 100 V, a gap
of 200 V sparked over when 300 V behind 1 Ω were switched on the bus, because in the first
round the diode did not conduct yet. No warning told of it, and a shorter step did not help
(#359).

Settling the other elements first is not enough. Within the trial step the diode can charge a
capacitor whose voltage cannot jump, and the gap that had the full voltage at the action then
stays open. In 1072 runs in which a gap must spark over beside such a capacitor, the order
alone missed 430, against 226 before.

## Decision

An element that does not go back by itself is decided last, and over a short time. For the
gaps:

1. An open gap changes only when no other element is contradicted. Of several, the one that
   reaches its sparkover voltage first changes, on straight lines through the last steps;
   gaps within 1e-9 of a step change together.
2. When a gap had to wait and something acted at which a voltage can jump, all gaps that are
   still open are asked again with trial steps shorter by a factor of 4 each, always down to
   1e-6 of a step. A sparkover does not end the search: the others can lie beside a smaller
   capacitor or in a circuit of their own. A gap that sparked over is held until time moves on,
   and a trial at which no states hold is passed over. The states, the factors and the sources
   that remain are those of the last trial in which a gap sparked over; without one, those
   found before, with the directions of the gaps.
3. A gap that is beyond its voltage at a grid point but has to wait there is settled with the
   sources at the grid point, not at the end of the trial step.
4. If no states hold in this order, all elements change at once, as before.
5. With `interpolated`, a gap that did not have to wait is asked in the same way while it is
   beyond its sparkover voltage in the solution with the sources at the instant itself (#326).
   That solution says only where to look. A trial in which a gap sparks over against its
   voltage at the instant, when that was beyond the sparkover voltage, is passed over (a gap
   below it can be put in reverse by the sparkover of another). After a mere zero crossing no
   gap is asked, as
   before: a coil without a capacitance beside it can put a voltage on the contact there, and
   such a sparkover is still missed.
6. With `interpolated`, a blocking thyristor whose gate fires it, or that has not recovered, is
   asked in 2 and 5 like an open gap, with a forward voltage in the place of one beyond the
   sparkover voltage (#360). Once fired it conducts on too, until its current comes to zero, so
   the later time of the trial step must not answer for it either. It does not wait for the
   others in the order of 1: a thyristor that was fired wrongly has a reverse current and
   changes back.

1 to 4 apply to `grid` and `interpolated`, 5 and 6 to `interpolated`; all undivided and divided.

The 1e-6 is the shortest part of a step in a well-conditioned circuit. It does not grow with
the condition estimate of the matrix, as the shortest part does (up to 5 % of a step): nothing
of a trial solution is kept but the states, and the voltage threshold of a gap, 1e-14 times the
condition estimate of the trial matrix times its potentials (ADR 0011), grows with it. In 163
floating circuits the rounding stayed below a millionth of that threshold, and no gap sparked
over that did not in the same circuit at gnd. The value matters little: in 200 circuits with a
contact of 1 µΩ (2S-DIRK, `interpolated`) 38 were wrong with 1e-5 and 32 with 1e-6, 1e-7 and
1e-8, against 115 with the shortest part.

## Consequences

- Good: runs at 10 µs on random circuits, judged against 20 ns (2S-DIRK / trapezoidal rule):

  | `switching` | Circuits | False sparkovers | Missed sparkovers | Newly wrong |
  | --- | --- | --- | --- | --- |
  | `interpolated` | 2680 | 184 → 20 / 195 → 12 | 78 → 78 / 114 → 117 | 1 / 3 |
  | `grid` | 1152 | 101 → 9 / 89 → 6 | 113 → 118 / 134 → 137 | 7 / 3 |

  The circuits were built for this weak point; others give other shares. The examples and
  benchmark models as they are give the same bytes and the same `work_counts.json`.
- Good: in 397 circuits with two or three gaps, each beside a diode and a capacitor of its own
  size, the sparkovers missed at 10 µs went from 89 to 86 (2S-DIRK) and from 101 to 86
  (trapezoidal rule) with `interpolated`, and from 97 to 1 and from 107 to 1 with `grid`. When
  the search ended at the first sparkover they were 242, 248, 219 and 231.
- Good: in 356 circuits with such gaps and a contact of 1 µΩ in front of 10 pF, the wrong ones
  went from 87 to 51 and from 99 to 52 (`interpolated`). With the search bound to the shortest
  part of a step they were 212 and 215.
- Good: 5 lowers the sparkovers missed in 3327 random circuits of 21 kinds in which a gap must
  spark over (10 µs, new seeds) from 248 to 169 (2S-DIRK) and from 338 to 219 (trapezoidal
  rule), with the same false ones (51 and 163 of 2804). In 2332 circuits of the six kinds of an
  independent review (new seeds) 21 and 24 became right and none and one wrong, where a
  sparkover 0.4 µs too early had counted as right.
- Bad: results with `"switching": "grid"` change too, where a gap waits.
- Bad: rare new errors. The order of two gaps is taken from straight lines, so gaps reached
  almost together (0.01 µs apart in the case found) can be exchanged, also with a shorter step.
  With `grid` the errors of a coarse step show: of the 10 newly wrong runs above, 9 agree with
  the reference from 2 µs on and the last from 0.5 µs on.
- Bad: more solutions and factorizations at an action where a gap waits (some 10 trials, each
  time a gap stays open), and with 5 one more solution at every action beside an open gap
  (`gapped_arrester` in `work_counts.json`: 240 092 instead of 240 090).
- Bad: 5 is proved not to pass the peak of the voltage only for a capacitor behind one time
  constant with a falling source
  ([numerical-method.md](../numerical-method.md#gaps-are-decided-last)). With several it did 5
  times in 270 000 random trials, by 1.1 % at most; at a node that the source reaches directly,
  and beside a sharp peak of the source, it can by more.
- Bad: in circuits with dependent sources that produce energy, other runs stop with E202: of
  41 600 such runs of the prototype 32 new ones, while 78 no longer stopped. A rectifier with
  gaps on its dc bus can do so as well: of 150 neighbours (±40 %) of the one circuit found, 71
  stop anew at 10 µs under 2S-DIRK (6 did before), 11 at 5 µs and 1 at 2 µs. In 500 other
  buses none did.
- Bad: the contact that cuts the current of a coil with a free-wheeling diode. With a small
  inductance in the path of the diode, the voltage passes the sparkover voltage for
  picoseconds only (0.15 to 14 ps in 14 circuits looked at); the gap across the contact no
  longer sparks over. With 10 pF or more at the coil it does not either.
- Not solved, and without a warning: a gap that had to wait and passes its sparkover voltage
  only some nanoseconds to microseconds after the action, while the capacitor behind the diode
  is charged, can be missed although it has the voltage for much longer than the shortest trial
  step (5 ns to 17 µs in the circuits of an independent review). A gap that clears again within
  a small part of the step can stay closed, because its current zero is not seen.
- Not solved, and without a warning: a gap that waited at a grid point (3) and is below its
  voltage once the others have changed is not asked again with shorter steps. Asking it found
  one more sparkover and added 5 or 6 false ones in the circuits of an independent review.
- Not solved, and without a warning: a gap does not wait for a diode that conducted already
  before the action, so it is not asked again. The 226 missed runs above remain (`grid`: 242,
  240 before).
- The condition "when that was beyond the sparkover voltage" in 5 changed 14 of 26 000 runs: 10
  (3 circuits) became right, 2 (1 circuit, trapezoidal rule) wrong at 10 µs but not at 2 µs: a
  gap below its sparkover voltage at the action sparked over 1.2 µs too early, for the later
  peak of a source.
- Good: with 6, of 1232 thyristors in random circuits whose sources reverse within a step after
  the action, judged against 20 ns, those missed at 10 µs went from 62 to 0 (2S-DIRK) and from
  108 to 1 (trapezoidal rule), those fired falsely from 2 to 0 and stayed at 4; in 219 circuits
  with a closed-form answer in which a thyristor must fire, from 30 to 0 and from 31 to 0. In
  1800 runs of circuits in which none may fire, none did.
- Good: in 1099 circuits with a gap that waits and a thyristor at one instant, both were right
  in 832 → 902 (2S-DIRK) and 796 → 877 (trapezoidal rule).
- Bad: in 3 of these 1099 one of the two became wrong with 6. In two, a voltage that turns
  forward only after the instant fires the thyristor in a shorter trial step, and it goes out
  after 1 to 25 ns, without an effect on the gap. In the third, the first of two sparkovers of
  the gap (0.8 µs) is lost: the first settling had it, and the shorter trial that fired the
  thyristor did not. The third agrees with the reference at 2 µs.
- Bad: one more solution at an action after which a thyristor is fired but does not conduct
  (`thyristor_rectifier` in `work_counts.json`: 10 257 solves instead of 10 256).
- Not solved, and without a warning: with `grid` a thyristor is not asked again. A firing that a
  shorter trial step finds needs the instant of the zero that follows.
- Not solved when this was decided; since [ADR 0034](0034-switching-commands-act-at-their-own-times.md)
  gate signals are no longer moved: a gate signal moved to an instant (ADR 0026) counts as an
  action only when the voltage was forward before it, so a thyristor that the action itself
  puts in forward direction can be missed (123 of 150 circuits with a contact of 1 µΩ whose
  gate starts up to 5 % of a step after the closing). Settling the states once more there was
  tried and taken out: it mended most of them, but let two arms of a bridge conduct together
  to the end of the run (up to 92 kA instead of 233 A). A moved gate can make that overlap too
  long without it as well (#397).
- Not solved: when the solution with the sources at the instant fails, the run can stop with
  E205 in the step after it. Making the matrix again for the present segments was tried and
  taken out: the runs that no longer stopped ended with a voltage of the wrong sign.

## Decided by and use of AI

The maintainer decided on 2026-12-24, after an independent review of the design, to implement 1
to 4 with the two corrections of the review (3, and the directions in 2), and that results with
`grid` may change. An independent review of the change then found that the search ended at the
first sparkover; it goes to the end since. The search with trial steps shorter than the
shortest part was added on 2026-12-25, when the merge with ADR 0026 was checked. The maintainer
agreed on 2026-12-24 to 5 and to the two rewritten counts, after two independent reviews of its
design, to 6 and the rewritten count of `thyristor_rectifier` after a review of its design, and
on 2026-12-25 to the condition on the sparkover voltage in 5 after a review of the change.
AI carried out the investigation, the prototypes, the measurements and the implementation, and
drafted this page; another AI session reviewed the design. The maintainer has not reviewed the
wording of this page.
