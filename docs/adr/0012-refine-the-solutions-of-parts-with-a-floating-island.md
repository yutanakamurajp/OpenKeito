# 0012. The parts of a circuit that hold a floating island refine their solutions with a residual of twice the precision

Status: Accepted

## Context

A part of a circuit that reaches gnd only through capacitances, such as a secondary
winding of an ideal transformer with stray capacitances of 1e-12 F, has a common
potential that the circuit equations fix only through `C / (α h)`, about 3e-7 S at 10 µs,
beside conductances of 1e5 S within the part. Issue #309 showed that the rounding of the
LU factors leaves a residual of about the machine epsilon times those conductances times
the voltages of the part, and that the capacitances keep what it moves at every step: in
a delta of three sources of 200 V behind 1e-5 ohm and 1 µH with 1e-12 F to gnd, the
common potential, exactly 0, reached 1.2 V (2S-DIRK) and 0.99 V (trapezoidal) in 20 ms.
The rounding of the sums of the entries of the matrix (`g1 + g2` on a diagonal) acts as a
conductance from the part to gnd of either sign: with 2e-15 F at 1 µs a floating secondary
grew to 9.8e7 V, with only W223 at the end of the run
(`crates/openkeito-core/tests/floating_secondary.rs`). In a prototype, one step of
refinement with a residual of f64 reduced the drift of a delta of this kind by a factor of
4.5 only; a residual of twice the precision from the summed matrix reduced it by 3.6e4 but
did not stop the growth; a residual of twice the precision from the entries as the
elements wrote them (not summed), which the dc solution of the steady state already uses,
did both. Without the fix of ADR 0011 a thyristor on such a part also never fired; with it
but without refinement the part still diverged at short steps.

## Decision

Validation finds the floating islands of a model from its components (sets of two or more
nodes that components other than capacitances connect to each other but not to gnd at
t = 0, held by capacitances, with a conductance within them at least 1e9 times C / h; the
ideal transformer of a winding joins only the two ends of each winding) and
warns of them (W145), and the part of the circuit that holds one keeps the entries of its
regular matrix with its factors and refines every solution of a stage with a residual of
twice the precision: once, or twice where the contraction of a step, measured with two
steps at the first solution with new factors, is above 1e-6.

## Consequences

- Good: the movement of the common potential of a floating part falls by orders of
  magnitude: 7.3e-7 V (2S-DIRK) and 1.4e-10 V (trapezoidal) in the delta above, a secondary
  at 1 µs with 2e-15 F stays at its few volts, and the secondary of a `transformer`
  0.2/0.2 kV with 0.1 ohm and 2e-15 F moves by 3.2e-3 V and 2.0e-3 V of its 95 V in 0.1 s
  (0.23 V and 0.28 V unrefined). Parts without a floating island are solved as
  before to the bit: none of the 51 examples and 3 benchmark models has one, and their
  results, `events.csv`, summaries and `benchmarks/work_counts.json` are those of 0.39.1.
- Bad: the solutions of a part with an island take a residual over the entries of its
  matrix and a solution more per step: runs of 1 s at 1 µs took 1.83 times as long with one
  step and 2.9 to 4.0 times with two (pinned to one core). The entries are kept in memory
  beside the factors of that part.
- Bad: the refinement does not remove the error. Near the limits more is left: an ideal
  transformer 1:1 of 200 V behind 1e-5 ohm and 1 µH with 0.1 ohm and 2e-15 F, at 10 µs,
  has a contraction of 2.7e-3 (2S-DIRK) and 4.7e-3 (trapezoidal), and its common potential
  moves by 7.0e-3 V and 1.6e-2 V in 20 ms with two steps (1.8 V and 3.6 V with one, which
  an independent review found and which made the second step; 5.7e9 V unrefined)
  (`docs/numerical-method.md`, Floating parts).
- Bad: the islands are found at t = 0. A part that a switch or a fault leaves floating later
  in the run is not refined. Components whose conductance is not known (machines, the
  leakage of transformers, converters) do not count towards the conductance of an island,
  so an island held only by them is not found. The windings of a transformer are told
  apart by the order of the terms of its ideal transformer (each winding two consecutive
  terms of opposite coefficients); a test of every transformer type holds that order.
- Open questions: at long steps `C / (α h)` falls below the pivot threshold and the matrix is
  singular (E200); refinement does not change the matrix. A formulation that writes the
  sum of the rows of an island exactly (its charge) would also make the matrix
  well conditioned; it is left for that case. (Done in
  [ADR 0054](0054-replace-a-node-equation-of-a-floating-part-by-the-balance-of-its-charge.md),
  which also covers the parts that switches make.)

## Decided by and use of AI

Decided by the maintainer on 2026-12-22, after an investigation of #309 that compared a
residual of f64, a residual of twice the precision, and one that also keeps the rounding
of the sums of the entries, on the examples, the benchmark models and the tests. AI
carried out the investigation and the prototype, implemented the change, and drafted
this page; the maintainer reviewed it.
