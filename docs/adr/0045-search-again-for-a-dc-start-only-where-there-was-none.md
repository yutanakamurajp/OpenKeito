# 0045. A dc start that is found stays; a second search runs only where none is, and warnings tell of one that does not last

Status: Accepted

## Context

In the dc solution of the steady state a converter is a constant power. A source behind a resistance gives it at two
voltages, and diodes, arrays and arresters can add more. The iteration starts at the rated dc voltage and takes the first
solution it meets ([numerical-method.md](../numerical-method.md#the-dc-part)). Three things went wrong with that (#439):

1. In some circuits it met none, and the run stopped with E206 although there was a steady state: 260 of 1,000
   photovoltaic plants with ordinary values.
2. In others it took a state that the least disturbance leaves, without a word.
3. In others the start was far above the rated voltage, where only leakage takes the power that is fed in.

A first design treated the three alike. Every start was judged, and one that did not last or was too high was replaced by a
state that lasts, found by raising the powers from 0. An independent review of it found harm. In a dc link one
converter holds the voltage and the other draws the power. No source of voltage is there, so at constant powers the state at the
rated voltage does not last, and a second one above it does. The design moved the start there, without a warning: four links with
ordinary values that had started exactly at their rated voltage (380 V, 750 V, 320 kV and 500 kV) started at 1.56, 1.14, 1.88
and 1.80 times it. Yet the start at the rated voltage is the one that the user means. The control holds it, and without a control it
leaves with a time constant of 4.6 to 24 s (each capacitor holding the energy of 20 ms of the power).

## Decision

The two parts are taken apart. This decision is the first.

1. **A start that the iteration finds is never moved**, whatever is found about it. Its values and the rows of the run are those of
   before to the last bit. Besides the warnings only the counts of factorizations and solves in `summary.json` grow a little.
2. **Only where the iteration finds none, a second search runs before E206.** It raises the powers from 0, where the circuit has
   one steady state, all together, in steps down to 1/32, each from the states of the one before. It accepts only solutions that
   last, with no dc voltage above twice the rated one (or twice what the voltage sources alone give, where that is higher).
   "Lasts" means that the voltages come back after a small disturbance while the powers are constant, judged with the inductances of the dc side as
   short circuits: with them a start can still oscillate and leave (Consequences). The look at the breakpoints of ADR 0050 is applied to its solution as to the other.
3. **A start that the second search found always says so**, with W228, a code of its own. Its hint says that the inductances are not
   looked at and that there can be other steady states.
4. **Where the search finds none, E206 stays.** The run does not go on from a state that does not last.
5. **W298** tells of a start above that range.
6. **W299** tells of a start that does not last, where a disturbance grows by a factor of e or more within the length
   of the run. Its text gives the time constant, or says that it is less than a time step. Only this warning depends on the length of the run, never the start.
7. Beside a dependent source nothing is searched and W299 is not given. The criterion needs a symmetric matrix (as in
   [ADR 0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md), point 8). W298 is given, against the rated voltage alone.

The second part, whether and when a start that does not last may be replaced, is not decided yet. It is to be designed anew, on its own,
and nothing of it is in this decision. It needs a rule that tells a dc link, which must stay, from an array that starts on the wrong side of its largest power, which should move.

## Alternatives not taken

- **Move starts too** (the first design). See above. The good it does is real: 380 of 1,000 photovoltaic plants with ordinary values
  start at a state that does not last. They still do, now with W299.
- **Go on from a state that does not last, with a warning, where the search finds no other.** In 51,000 random circuits it would
  let 335 more start, all with W298 or W299, against 1,467 that the search starts at a state that lasts. The former would leave their
  start at once or lie far above the rated voltage, so nothing is gained over E206.
- **Say in the text of W298 that a start was searched for.** W298 means that something is wrong. A start that was
  searched for is good by the criterion, and a script that reads the codes could not tell the two apart.
- **W299 whatever the length of the run.** Of 144 random dc links and hvdc links with a voltage control 9 do not last at constant powers, with
  time constants of 5 to 75 s; the four links above have 4.6 to 24 s. The control needs far less, and in a run
  of seconds nothing would be seen of the disturbance. A warning in each such model would teach users to ignore it.
- **No W299 where a control may hold the voltage.** The dc solution does not know the controls. In 1,147 random circuits with a control of the dc voltage
  that start, 725 get W299 in a run of 0.6 s, and the control holds all of them. A stricter limit does not separate them either: the time constants are
  10 ms to 0.5 s in most, and at a tenth of the run 524 warnings are left. So the text says that a control can hold the start.
- **More ways for the search.** The first design had up to 16: from all diodes conducting or only those without a current, with the
  powers that draw rising first or all together, with the current sources rising too or at their full
  current from the start, and two ranges of voltage. Four of them (the first two choices) found a state in 1,479 of the 6,264 stopped circuits, the one that is
  left finds one in 1,467, with 40 % of the factorizations. It takes the diodes as the solution without powers leaves them.
- **Leave out only the converters that dependent sources feed back to themselves.** That needs a search in the graph of the
  sources. In 1,500 circuits with dependent sources the first design started none that had stopped.
- **Judge the oscillation with inductors too.** The eigenvalues of the whole dc part would be needed. Left open.

## Consequences

- In 51,000 random circuits, most with little margin, 6,264 stopped. 1,467 of them now start, all at a state that lasts in range with the inductances as short circuits,
  and all with W228. The
  44,736 that started have the same rows to the last bit. None stops that started.
- Some circuits with a state that lasts still stop: in the 13,000 circuits of which all steady states are known, 122 of the
  903 that still stop, many of them arrays in partial shade, where the upper branch ends before the powers are complete.
- Starts that do not last or are too high stay. Now W299 or W298 tells of them, except beside a dependent source (no W299) and
  where the run is too short to leave.
- Limit, accepted: an oscillation of a dc side with the inductance of its cable is not seen. With one converter of power P at the voltage V, its
  capacitor C and a cable of resistance R and inductance L the start leaves where R/L < P/(C·V²). In an independent check with random
  circuits 16 of the 2,945 that newly start leave for such a reason; all of them had stopped with E206. For example 1000 V behind 1 Ω and 10 mH with
  1 mF and 200 kW starts at 723.6 V and leaves with a time constant of about 7 ms; the limit is at 2.6 mH.
- With inductances the time in W299 can be too long, up to 2.65 times in 42 circuits of that check (median 1.006), and W299 can be missing.
- A circuit that stops in the end pays for the search: 3.8 times the factorizations in the median of those 903, 7.2 times at most. A circuit that starts pays
  one factorization and up to a few solves for W299, and 12 more factorizations where it is given. Where a voltage is above twice the rated one, the solution
  without the powers comes on top, with up to 150 factorizations in these circuits.
- Added on 2026-12-28: the 12 looks for the time in W299, and the look at each state of the second search, end at the first converter whose
  column shows that the matrix is not positive definite. A row of its Cholesky factor reads no later column, so the answer is the same, and so are
  the rows, the warnings and the factorizations; only the solutions after that column are left out. `solver.solves` in the summary is lower for it:
  921 in place of 2,109 with 100 converters, whose start gives W299. The first look still solves for every converter, as W299 names the weakest. The
  lower count is part of this change; no row, warning or factorization depends on it. A start that lasts needs every column, and is no cheaper.

## Decided by and use of AI

The maintainer decided on 2026-12-27 to split the design in two, and what belongs to this part (points 1, 2, 5 and 6), and on
the same day to accept this part and merge it with its limit: circuits that oscillate and leave through the inductance of the dc side
stay among those that newly start, with W228 (16 of 2,945 in the independent check; they stopped with E206 before). The part
that moves starts is not decided yet. AI carried out the investigation, the prototypes, the measurements and
the review of the first design, and drafted this page. The maintainer has not reviewed its wording.
