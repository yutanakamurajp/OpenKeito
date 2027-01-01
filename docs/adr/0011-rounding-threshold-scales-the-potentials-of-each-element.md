# 0011. The rounding part of the voltage threshold of a diode scales the potentials of its own terminals

Status: Accepted, changed by [0032](0032-measure-the-rounding-where-it-alone-holds-a-state.md)

## Context

A diode, a thyristor or a gap changes its state when the solution contradicts it, with a
voltage above the threshold `ε_v` ([numerical-method.md](../numerical-method.md#diode-states)).
Up to 0.39.1, `ε_v` was `max(1e-6, 1e-14 κ)` times the largest node voltage of the run, where
κ is the condition estimate of the factors in use (the reciprocal of their smallest scaled
pivot). The term 1e-14 κ was meant for the weakly fixed potential of a floating part of the
circuit, such as the dc side of a bridge whose diodes all block.

Issue #309 showed a case that this rule decides wrongly. A secondary winding that reaches gnd
only through stray capacitances of 2e-14 F has κ = 7.3e9 at 10 µs (2S-DIRK; 1.26e10 under
the trapezoidal rule), and κ grows as `time_step_s / C`. Multiplied by the 59 kV that a
100 kV primary has reached at the gate, the threshold was 4.3 V (7.4 V), above the forward
voltage of 2.9 V of a thyristor on the 5 V secondary: the thyristor was fired and never turned
on, without a warning (`crates/openkeito-core/tests/floating_secondary.rs`). The rounding
that κ measures in a floating part is about κ times the machine epsilon times the potentials
of that part, a few volts there, not times the largest voltage of the circuit. The summary's
`max_condition_estimate` is the largest of all factorizations of the run and is up to 1/(2γ)
= 1.71 times the estimate of the factors in use when a state is checked, so it does not tell
alone whether a decision was held.

## Decision

The rounding part 1e-14 κ of the voltage threshold of a diode, thyristor or gap multiplies the
larger potential of the two terminals of that element in the present solution, not the
largest voltage of the run (`ε_v,e = max(1e-6 V_peak, 1e-14 κ max(|V_a|, |V_b|), 1e-12 V)`);
the current threshold `ε_i` is unchanged, and an element that this rounding part alone holds
blocking at 10 grid points in a row is reported (W274).

## Consequences

- Good: a thyristor on a floating secondary of a few volts beside a primary of 100 kV fires at
  its gate, under both methods, both kinds of switching and in a divided circuit, and its
  current agrees with that of the same secondary held at gnd to 5e-11 of its peak. Where
  1e-14 κ ≤ 1e-6 (κ up to 1e8) nothing changes, bit for bit: the 51 examples and 3 benchmark
  models give the same results, `events.csv`, summaries and `benchmarks/work_counts.json`
  as 0.39.1. Where κ is larger, the threshold of an element is at most the former one.
- Good: W274 tells, where the rounding of the potentials of an element still hides its
  forward voltage (a floating part lifted to a high potential), which element, from when,
  and what to change.
- Bad: the threshold of an element is now that of its own terminals; a diode whose own
  potentials are low but whose rounding comes from a part at a much higher potential
  through a large matrix entry would get a threshold below its rounding, and its state could
  go back and forth (E202 stops such a run; none of the examples or tests does).
- Open questions: the floating part itself still drifts by its rounding from step to step
  (the second half of #309), which this decision does not change. The current threshold keeps
  1e-14 κ times the largest current of the run. At κ of about 5e10 (the same circuit with a
  secondary of 10 V and 5e-15 F under the trapezoidal rule) it hides the current zero of the
  thyristor within the step, which is then cut one step late at 3.3 A, 3.8e-3 of the peak;
  scaling `ε_i` by the element too would reopen this decision.

## Decided by and use of AI

Decided by the maintainer on 2026-12-22, after an investigation of #309 that measured the
thresholds at the instants of the decisions and a prototype on the examples, the benchmark
models and the tests. AI carried out the investigation and the prototype, implemented the
change, and drafted this page; the maintainer reviewed it.
