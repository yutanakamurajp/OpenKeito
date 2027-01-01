# 0064. A diode waits until the capacitance at its node is charged

Status: Accepted

## Context

After an action the states of the diodes are settled with one trial step of backward Euler ([numerical-method.md](../numerical-method.md#diode-states)). When
a switch opens and the current of a coil charges a snubber or a stray capacitance, the diode that takes over is forward only once the node has come to the other
rail. Where that is before the end of the trial, the diode was closed at the command, and the coil lost (V − Rs·I)·tc/(2L) at every opening, without a warning (#513). Between stiff voltages an
output could be off by 10 % and more at 100 steps in a period.

## Decision

With 2S-DIRK and `interpolated`:

1. A diode that is forward at the end of the trial is asked for its voltage at the instant itself: that at the end, less what the capacitors on the way between
   its terminals have moved by within the trial. The way leads through capacitors, voltage sources and one resistor at most, the least that serves. Where the diode is in
   reverse at the instant, it waits: it stays open, and the part that follows ends where it is forward.
2. The other diodes are judged as if it had closed. One has changed at the instant only where the solution with it open says so too.
3. This is so after every action, also where a diode reaches its own zero, not after a command alone. At `t = 0` no diode waits (#539).
4. The part in which a diode waits is looked at for an overshoot as any other.
5. No diode waits in a part with a gap: beside one that waited a gap sparked over a step late. Nor in one whose `t = 0+` was solved by sums, where the matrix of a short part can be refused:
   in 500 such circuits made for this, 98 stopped with the wait and 27 without. A thyristor does not wait.
6. A diode waits only where the shortest part of a step is at most 0.001 of it, that is where the condition estimate of the matrix is at most 1e8. Otherwise, as in some dual active bridges
   with contacts of some tens of microohms that are held to ground by a large resistance alone, the shortest part is up to 0.05 of a step, and the end of a charge cannot be placed (#539).
7. A charge that seems shorter than 0.001 of a step is not waited for: the diode closes at the instant, as before. The part that follows asks the same again wherever it shows the diode forward
   earlier than it was placed, and where the next command makes it as short as the shortest part. The trial alone does not answer it: when it is far longer than the charge it takes
   most of the current from the coil, and the charge seems longer than it is.
8. Among the short parts that follow an overshoot (ADR 0028) every end of a charge is placed, however near the end of its part: nothing but its length ends such a part.

Where no diode waits, the rows and the events are to the bit those without this decision. 3. and 6. to 8. were added for #539, before the first release with this decision: the wait is
narrowed to where its end can be placed. A run to which a condition of 3. or 6. applies has the error that it had.

## Alternatives not taken

- **The documents alone**, with a step shorter than 3 times the charge. The charge can take 50 ns: the step would be five to a hundred times shorter than the converter needs.
- **A shorter trial step after every command.** It takes one or two factorizations more at every command, and shorter trials are what puts a thyristor out wrongly beside a fast snubber
  ([ADR 0031](0031-ask-a-conducting-thyristor-over-a-short-time.md)). The trial that is solved already holds the answer.
- **A warning at every early closing.** 94 % of the runs that it would name were right within 1 %.
- **Only a capacitance across the diode itself.** It does nothing for the usual model of a boost or buck converter, whose output capacitance lies across the switch.
- **No look for an overshoot while a diode waits.** It takes fewer factorizations, but of 697 random circuits made to break the change 11 got worse, and 2 with it.
- **The trapezoidal rule too.** The coil loses about as much while the diode waits (#517, [ADR 0066](0066-keep-the-half-steps-after-an-action-under-the-trapezoidal-rule.md)): 518 wrong runs became 501.
- **To wait for every charge, however short, at `t = 0` and with any matrix.** This is how the decision was first made. An end within the shortest part was passed over, and the diode closed at the
  place found before it, or at the end of the part, by when the node had run on to many times the voltage of the rail. Of 33,000 random turn-offs with charges of 1e-12 to 1,000 steps, 646 came out
  worse than without the wait, 381 of them by more than 10 % of the current, and in converters some rows showed up to 30 times the voltage of the source (#539). Now it is 6, by up to
  0.006 % of the current. What a wait for less than 0.001 of a step could gain is less than 0.001 of what a charge of a whole step takes from the coil.
- **To wait also where the shortest part is longer, for charges longer than it.** Past the end of the charge the solution of a part is not that of the circuit: the voltage runs on and takes
  the current from the coil. In a part of 0.1 of a step this went so far that diodes in the same loop were opened at the command while they carried 970 A, and a dual active bridge was off by 14 %. Of
  2,706 random dual active bridges 43 were newly beyond 1 % and 196 came back below it; with 6. it is 31 and 128. Two mends of this had left other faults of the same kind, so the wait was given
  up there. To ignore what else such a solution shows mended the 14 %, but none of 15 other bridges that had got worse; 6. mends all of them.
- **A limit of 1e-6 of a step instead of 0.001 in 6.** Of the 2,240 runs below 141 stay beyond 1 %, instead of 15.
- **To wait at `t = 0` too.** It needs the diodes that wait to be handed to the parts, a second solution of the first row where a charge is over in it, and a way back where a signal
  closes the switch at `t = 0`. Runs were left that stopped with E208 or lost the current at `t = 0`, with contacts of nanoohms, beside a part with 1e4 times the voltage, or where the
  interval of the first row is widened (W222). What it gains is one charge in a run: 0.1 % of the current in the mean for charges of 0.1 to 1 step, 3.3 % at the most, in 28,000
  random starts.

## Consequences

- Good: of 2,240 runs of random converters with 20 to 200 steps in a period 272 had an output off by more than 1 % and 15 have now. None of these is newly beyond 1 %, none stops, and
  no warning changes. A separate check with other random values gave 300 and 13.
- Good: the results, the counts and the warnings of the example and benchmark models are the same: none of them has a switch that charges a capacitance beside a diode.
- **Bad: more factorizations**, 20 % in the mean at 20 steps in a period, 9 % at 50, 4 % at 100 and 2 % at 200. At 20 or 50 steps single runs took far more:
  up to 4.6 times as many in a dual active bridge, 3.4 in a boost or buck converter, 5.1 in a boost converter with two phases, and 7.9 in a random circuit made to break the change. In the runs that were
  opened most of it comes from the look for an overshoot, which also divides the first solution of a part in which a diode waits, and that one is thrown away. Leaving this out took
  most of the excess away, but some dual active bridges lost accuracy. The factorizations follow the number of actions, not that of the steps.
- **Bad: more time where there is a snubber.** Twelve random dual active bridges took 1.93 times as long in the mean at 20 steps in a period and 3.87 at the most; 1.26 and 2.05 at 50, 1.12 and
  1.48 at 100, 1.06 and 1.29 at 200. Boost converters and three-phase inverters took 1.15 times at the most. The example and benchmark models are within 1 %, by the fastest of the runs with
  the order of the functions averaged out. `gapped_arrester` has two speeds, and is now mostly at the slower one: about 17 % more in the median, with 0.3 % more instructions. The cause was not found.
- Neutral: the start is hardly longer. At first every diode searched its whole connected part, which grew with about the square of the size: 9 ms became 60 ms with 100 three-phase inverters in
  one part, and 23 ms became 247 ms with 200. Since #529 each search starts from both ends of the diode and goes on from the one with fewer elements, so that a common bus is mostly
  not gone through again for every inverter, and the least resistor between two sets of nodes is noted once. The ways found are the same. On the same computer the start is now within 0.3 ms of
  that before this decision with up to 200 inverters. Where both ends come to a bus with an element of every converter (a capacitor of each inverter between the buses, and snubbers to one bus
  alone) the search still grows with the square, but is short: 0.14 ms with 200 inverters and 5 ms with 1,600.
- **Bad: in a converter in which thyristors with a gate stand for some of the diodes** errors that cancelled before can show: of 90 such runs 15 got worse and 30 better (in the check, with an earlier form).
- **Bad: other converters gain less, and a few get worse.** Of 3,840 runs of converters with three levels, two phases, a current control, thyristors, or a current that reaches zero, 898 were off by more
  than 1 % and 693 are now; 16 are newly beyond 1 %. In those that were opened, two errors had cancelled before. Of 2,706 dual active bridges with random charges
  31 are newly beyond 1 % (23 with ordinary values) and 128 came back below it.
  In another 8,422 the largest rise of the error of the coil current was from 1.2 % to 12 %, with a step of 40 times 0.1·√(L·C) (C the capacitance of a leg); at 0.1·√(L·C) it was 0.05 %.
- **Limit:** a diode that carries current can still be opened at an instant because its current comes to zero later in the trial step. In phase-shifted full bridges some rows can then show too
  high a voltage. This fault is older than the wait and not mended by it (#546).
- **Bad: W278 names more thyristors without cause** in bridges that mix thyristors and diodes, because of the wait after a zero of a diode: of 250 such circuits 21 before and 49 now at 20 steps in a period, and 4 more at 50.
- **Limit:** where the charge is far from linear in time the diode closes up to some hundredths of a step late. This holds for a charge shorter than 0.001 of
  a step too, where the current starts from about zero (after a zero of the diode itself) or where a second node takes longer.
- **Limit:** the shortest of the short parts after an overshoot is solved with half steps of backward Euler, and the coil loses half of what an early closing takes (#517).
- **Limit:** with a badly conditioned matrix (6.) and at `t = 0` the error is the one before this decision: the coil loses (V − Rs·I)·tc/(2L), without a warning.
- **Limit:** thyristors, gaps, the trapezoidal rule, `grid`, and capacitances of lines, loads and machines are as before, without a warning.

## Decided by and use of AI

The maintainer decided on 2026-12-31 to make this change, with the wider search for the capacitance and the look for overshoots, and to carry it to the merge, on a
prototype and a separate check of it. With the time, the largest numbers of factorizations and the further cases of W278 known, the maintainer decided on the same day to accept them, and to keep the
wait after a zero and at `t = 0`. The maintainer decided on 2027-01-01 to narrow the wait as in 3. and 6., on a comparison of this with the wait as it was and with none at all, and with
the numbers of what is lost and of what stays worse known. AI found the causes, made the measurements, the change and its tests, and drafted this page. The maintainer has not reviewed its wording.
