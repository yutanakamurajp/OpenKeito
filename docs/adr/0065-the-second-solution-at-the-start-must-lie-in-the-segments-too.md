# 0065. The second solution at t = 0+ confirms the first only where it lies in the same segments

Status: Accepted

## Context

The row of t = 0 is solved over 1e-6 of a time step, where an inductance is a very small conductance. Where only inductors
hold a set of nodes that a small resistance joins, the rounding of the current through that resistance decides the
voltage of the set in the nodal equations. An arrester that follows it into its steep segment holds the set there: the matrix
is well conditioned, and nothing shows that the voltage is wrong (#425). A source of 125.7 kV, a reactor of 91.5 H, 0.34 mΩ and an
arrester that conducts from 147.4 kV on gave 147.4 kV in the first row in place of 125.7 kV, in some orders of the components, without a warning.

Every stage at t = 0+ is solved a second time, refined. The two were compared by their voltages and currents, with the elements in
the segments of the first. Beside a steep segment they agree, although the second one puts the element just outside of it.

## Decision

1. The first solution is confirmed only where the second one also lies in the segment of every element with segments, within
   the rounding of the voltage of the element ([ADR 0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md)).
2. Elsewhere the run goes on from the second solution, on the way that already serves two solutions that differ: the
   elements move with it until they settle.

## Alternatives not taken

- **The side by a solution of twice the precision** ([ADR 0061](0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md)). In 45,500 circuits every count was the same as with 1.,
  with 4 to 5 % more solutions.
- **Back to the first solution, with W226, where the way from the second finds none.** It kept 3 circuits right that 2. moves, all with resistances
  below 1 µΩ, lost 3 that 2. puts right, and takes three times the code.
- **A warning alone.** The first row stays wrong.
- **Nothing, with the condition in the documents.** The fault is rare but large, silent, and comes and goes with the order of the components.

## Consequences

- Good: a separate check made 200,000 random circuits with realistic values. The first row was off by more than 1e-3 of the voltage of the source without a
  warning in 0.010 % of them with joints of 1e-4 to 1 Ω and in 0.053 % with 1e-6 to 1e-3 Ω. All of these that come from this fault are right now, and
  no row that was right became wrong or stops. The shares depend on how the circuits are chosen: with only a reactor and nothing else at the arrester they are five to ten times as large.
- Good: under the trapezoidal rule the wrong first row could swing on to the end of the run. That is gone with it.
- Good: the added factorizations are at t = 0 only, 301 at most in one circuit, and do not grow with the number of steps.
- **Bad: a run can stop with E208 that used to end.** With the right segments the matrix is weaker, the part may need the sums of node equations, and
  their stricter limit then holds for the whole run. Such a run had a wrong first row before, without a warning; with a right one it stopped
  at the same place before this change too.
- **Bad: with resistances below 1 µΩ** the row of t = 0 of 4 circuits is off by up to 0.5 % of the largest voltage where it was right, each with W222, and 3 circuits stop with E208, two
  of them right before to 5e-4 of the largest voltage.
- **Bad: beside insulations of 1e9 Ω and more**, a steady-state start made to be difficult that was right can stop with E200: 0 to 3 of 10,000, by the
  range of the insulation. Most of them stopped in some orders of the components before; two were right in every order, with W222.
  In 10,000 with realistic values no start got worse.
- **Limit:** two circuits with a small resistance and a very weak path to gnd stay wrong without a warning (#516): the second solution does
  not find the segment there either. So can a circuit whose breakpoint equals the voltage of its element to the last one or two digits,
  and a circuit where the segment beyond the breakpoint is so steep that its slope times the small resistance is
  about 1e-3 or more (#520; seen with dynamic resistances of about 10 mΩ and less, as in a stiff clamp): the wrong
  solution then lies beyond the breakpoint by no more than the rounding of the voltage, however far the right one is. Of 320,000 circuits with such
  arresters 43 stay wrong without a warning (206 before), and the side by a solution of twice the precision leaves the same 43.

## Decided by and use of AI

The maintainer decided on 2026-12-30 to make this change and to carry it to the merge, on the design and a separate check of it. AI found the
cause, made the measurements, the change and its tests, and drafted this page. The maintainer has not reviewed its wording.
