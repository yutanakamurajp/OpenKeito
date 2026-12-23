# 0013. The current threshold of a diode does not scale with the condition estimate

Status: Accepted

## Context

A conducting diode or thyristor turns off when its current is below `-ε_i`
([numerical-method.md](../numerical-method.md#diode-states)). Up to this change `ε_i` was
`max(1e-6, 1e-14 κ)` times the largest current of the run, κ being the condition estimate
of the factors in use. ADR 0011 moved the term 1e-14 κ of the voltage threshold to the
potentials of each element and left `ε_i` as it was, as an open question.

Issue #313 showed what that term does to the current. The floating secondary of
`crates/openkeito-core/tests/floating_secondary.rs` with 2e-15 F instead of 2e-14 F reaches
κ = 1.26e11 (2S-DIRK) and 2.1e11 (trapezoidal) at 10 µs. `ε_i` is then about 1e-3 of the
largest current, and the thyristor is not contradicted within the step of its current
zero. With `grid` it was cut at the next grid point, one step late, at −1.6 A. With
`interpolated` the next step starts with a negative current, so the instant is put at its
start: the grid point that ends the step of the zero, where the current is −0.28 A. There
`events.csv` gave −1.6 A, the same bits as the current one step later in the `grid` run,
which is the end of the trial solution that was discarded (the current interrupted is
taken from that solution). Both methods behaved so in the undivided circuit. With the
secondary held at gnd it opens at its zero (`interpolated`) or at the grid point after it
(`grid`). An independent review measured two more kinds of cases that the former rule
decided late or back and forth: a bridge held at gnd whose part shares its factors with a
floating part, and a floating three-phase bridge.

Measured: in that circuit, refining the solution once more moves the currents of the
conducting elements by about 1e-11 A, against `ε_i` = 0.54 A with the κ term and 4.3e-4 A
without it.

Theory, not measured element by element: the part of the rounding that grows with κ lies
along the singular vector of the smallest singular value. In a floating part that vector is
its common potential, every node of the part moving together. A conducting element has a
large conductance `g_on`, so along that vector both of its terminals move almost alike (or
the product with the matrix would not be small), and its current `g_on (V_a − V_b)` does not
take the κ part. What is left is of the order of `u g_on max(|V_a|, |V_b|)` times a local
condition, where u is the unit rounding: the rounding of potentials of the size of those of
its terminals, multiplied by the conductance across them. This estimate assumes a backward
stable solve and an element whose terminal potentials are fixed by conductances of its own
size or by sources, so that the local condition is of order 1; it does not hold for an
element in series with much larger or much smaller conductances, or where the
ill-conditioning is not a common potential (a nearly singular loop, a part that is not
floating). In group c below the measured rounding of the conducting currents was 2 to 4
times `u g_on max(|V_a|, |V_b|)`. This argument is made for floating parts only; other
kinds of ill-conditioning were checked by the measurements below, not by the argument.

## Decision

`ε_i = max(1e-6 × the largest current of the run, 1e-12 A)`, without the term 1e-14 κ; the
voltage thresholds (ADR 0011) do not change.

## Consequences

- Good: the thyristor of #313 opens at the same instant as with its secondary held at gnd,
  in all four combinations of method and switching and in a divided circuit (new test in
  `floating_secondary.rs`). Where 1e-14 κ ≤ 1e-6 nothing changes: the 51 examples and 3
  benchmark models give the same bytes in their results, `events.csv`, summaries and
  `benchmarks/work_counts.json`.
- Measured on synthetic circuits, under 2S-DIRK and the trapezoidal rule, `grid` and
  `interpolated`, at 10 µs and 2 µs, against the former rule:
  - a. An island made by switches that open after t = 0 (κ up to 5e9), a transformer
    secondary held only by capacitances, and a secondary just below the island criterion of
    ADR 0012; b. bridges of 1 and 3 phases whose diodes all block, with and without an
    output capacitance (κ up to 1e10); c. stacks of 10 diodes at 500 kV carrying 5 mA to
    0.5 A, a diode at a dc offset of 1 MV carrying mA, and on-resistances of 1e-6 and
    1e-7 Ω; d. half-wave rectifiers at light load on a floating secondary (κ 3.5e11 to 2e12).
  - No case has more events, back-and-forth switching, E202 or a wrong turn-off than
    before. Results differ only in a (the island after t = 0) and d: there the former rule
    turned diodes off up to one step late, at −0.07 to −1.8 A. In each of those 22 runs the
    new rule turns them off closer to the instants of the same circuit with capacitances
    1e5 to 1e6 times larger, whose κ is small and which both rules solve alike.
- Bad: the current threshold no longer has a margin for rounding of the currents
  themselves. In group c the measured rounding of the conducting currents is above
  1e-6 of the largest current: 47 times it for 5 mA at 500 kV and 1 MV, 233 times for
  1e-6 Ω, 6e5 times for 1e-7 Ω at 1 MV. κ is about 2e3 there, so the former term was no
  larger, and both rules give the same results (the last case stops with E202 under both).
- Open questions: a term per element, about `u g_on max(|V_a|, |V_b|)`, would cover such
  rounding. It would be needed where a conducting element of very low resistance sits at a
  potential that is high against its current and its current stays near its zero for long
  enough to be decided by that rounding; no example, benchmark or test needs it, so it is
  not added. A zero within the shortest part of a step (up to 5 % of the step for large κ)
  is still acted on at the start of that part; this decision does not change that.

## Decided by and use of AI

The maintainer decided on 2026-12-23 to fix the current threshold, after an investigation of
#313. AI carried out the investigation, the measurements on the synthetic circuits and the
implementation, and drafted this page. The plan was reviewed by a separate AI research
agent. The maintainer has not reviewed the wording of this page.
