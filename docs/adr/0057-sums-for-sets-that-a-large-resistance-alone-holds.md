# 0057. A set of nodes that something holds 1e11 times more weakly than it is joined takes the sum of its equations

Status: Accepted

## Context

[ADR 0054](0054-replace-a-node-equation-of-a-floating-part-by-the-balance-of-its-charge.md)
puts the balance of the charge of a floating part in place of one of its node equations, for sets
that nothing but capacitances joins to gnd. A set that a large resistance holds, or an inductance
at a small `time_step_s`, has the same trouble: 1e-9 S to gnd beside 1e6 S within is lost in the
rounding of each row. Such a run stops with E200 or E208, or is wrong without a warning, or takes
the matrix of a longer part for a short part of a step (W276, [ADR
0034](0034-switching-commands-act-at-their-own-times.md)).

## Decision

The steps take the sum of the node equations of such a set, too, where what holds it is 1e11
times weaker than the largest entry within it. The matrices at t = 0+ do not, and neither
does the matrix of the steps that t = 0+ asks for before it widens its interval: what a
refusal there leads to stays. What holds a set counts its capacitances to gnd, too, as the
steps write them (about 3.4 C / `time_step_s` under 2S-DIRK, 2 C / `time_step_s` under the
trapezoidal rule): at 10 µs, nodes joined by 1 mohm stay as before where they have 5 pF to gnd,
and without a capacitance where they have less than 100 Mohm to gnd.

A circuit in which this cannot happen is not searched. Two numbers of a part, found once in a
run, decide it: the weakest join on the strongest way from any node to gnd, and the largest
entry (`charge::Support`). Every set of nodes is joined to the rest at least as strongly as
the first, so where the second is less than 1e11 times larger no set can take a sum. A switch,
a diode, a thyristor and a resistance with a characteristic say between what bounds they
conduct (`Element::conductance_range`); the entries of the other elements that change are
looked at each time.

## Consequences

- Good: such sets are solved in the steps, and a short part of a step with such a set is
  solved with its own matrix. 18,000 random circuits were made to have one (a contact or a
  winding behind an insulation, a tap between large resistances, coils, an open busbar, a
  rectifier, an arrester) and compared with the same circuits without the small resistances.
  With ADR 0054 alone, 4,617 stopped and 1,304 were off by more than 1e-3 without a warning; now
  384 and 185. None of them stops that ran with ADR 0054 alone, and 5 that were right are off.
- Good: a separate check with its own 42,000 circuits of 14 kinds (transformers, gaps, faults,
  thyristors, feedback and others) counted 17,943 that stopped before and 4,672 now, and 3,919 and
  1,541 that were off without a warning; none stops newly. 50,000 circuits with gaps and thyristors,
  made to have a condition near the limit, had 34,127 that stopped, and none now.
- Good: where the resistances are those of common contacts (50 µohm to 10 mohm) and insulations
  (1 Mohm to 100 Gohm), 521 of 9,000 of them stopped before and 62 do now.
- Good: the 51 examples and 3 benchmark models give the same bytes, and no more time
  for a time step than the measurement can tell (-1.5 % to +1.6 % for each, +0.14 % for all;
  converters and thyristor circuits -1.3 % to +1.6 %; instructions at most 0.9 % more).
- Bad: results change for circuits in which nothing floats, where something is joined 1e11
  times more weakly than the rest.
- Bad: a small circuit that takes such sums pays for them, mostly for the solutions that are
  refined. Four circuits, measured under 2S-DIRK, took 2.8 to 3.7 times the time for a time step,
  and 2.7 to 3.2 times the instructions. How much depends on the circuit: others took 65 % to 93 %
  more instructions. A controlled resistance that changes the matrix at every step nearly doubled
  the factorizations.
- Bad: 38 tests that watch what happens where a matrix is refused, or is poor, lost what they
  watch, for their circuits are solved now. They have circuits that are still refused: a resistance
  to gnd, and a source that takes its current back, hold the set and change nothing in the solution
  (one of them also sets `partitioning`). A 39th read a voltage smaller than the rounding from a
  message, and now asks that it is no larger than that. No other expected value changed.
- Bad: what the solver does by the size of the condition estimate changes with the matrix: how
  short a part of a step can be, and which steps after an action are damped under the
  trapezoidal rule. A set that took a sum counts as one that has floated (ADR 0054), so that a
  short rest of a step still brings half steps.
- Bad: two contacts in series that opened at the same instant can open one after the other, as
  the leakage current that is left after the first one says. In the separate check 38 of 38 such
  circuits were right. The likely reason, not measured, is that a smaller condition makes the
  interval shorter within which zeros count as one.
- Bad: a warning can go away while the result stays wrong or gets worse: 7 of the 42,000 circuits
  of the separate check, most of them with the error they had, and 2 worse (the larger from 0.019
  to 0.38). None of the 18,000 did.
- Bad: a contact that waits for a zero of its current can open wrongly where nothing but a leakage
  current flows that is smaller than the rounding of the voltages at the contact. At 1.2 kV, with
  0.044 µohm and a leakage of 0.6 µA, it did so at each of 40 voltages of the source, and at
  none before; with 1 µohm or more at none.
- Bad: a set that a large resistance alone holds from t = 0 on still stops with E200, seldom E208,
  where the nodal matrix of t = 0+ is refused, as it did before. With contacts of 50 µohm to
  10 mohm this was 480 of 14,000 circuits of the separate check (3.4 %), which had windings of
  transformers, floating neutrals, gaps and diodes in series.
- Open questions: the ratio. A set held 7e10 times more weakly than it is joined was 2.2 % off
  after 2,500 steps, without a warning, before and after this change. At 1e9, the ratio of a
  floating set, it would take a sum. The separate check tried 1e9 on 8,400 circuits: 930 stopped
  instead of 947 and 75 instead of 90 were off without a warning, but 11 instead of 1 went from
  right to off, and one stopped with E208 that ran before. So the ratio stays at 1e11.

## Alternatives

- The same change within ADR 0054: it would have mixed parts that float with common circuits
  that do not, and made a change of results harder to trace.
- Sums at t = 0+, too: the second solution already settles what the rounding leaves there,
  and its rules (E208, W222) would have to change with it.
- A search at every change of state wherever two entries are 1e11 times apart: right too, but
  it searches in circuits whose nodes are all well held.
- Every element taken for one without a bound: a converter would be looked at for each of its
  states.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to make this improvement as a change of its own after
ADR 0054, and on 2026-12-29 to accept it with the changes of the 39 tests. AI carried out the
investigation and the implementation, and drafted this page. Separate AI agents reviewed the
design and checked the implementation with their own circuits. The maintainer has not reviewed
the wording of this page.
