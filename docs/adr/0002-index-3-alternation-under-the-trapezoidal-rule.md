# 0002. Leave the growing alternation of index 3 circuits under the trapezoidal rule, and warn

Status: Accepted

## Context

The stability function of the trapezoidal rule is −1 at infinity, so a quantity that the
circuit fixes algebraically keeps an alternation `a (−1)ⁿ` that does not decay. Where the
voltage of a capacitor is fixed by a source and itself contains another algebraic derivative
(the voltage of an inductor in a cutset of current sources, copied onto the capacitor by a
`vcvs`: a circuit of index 3), that alternation is a resonance of the outer derivative, and the
alternation of the capacitor current grows by 4 C a / h at every step. In the circuit of
[capabilities.md](../capabilities.md) it is 1.4 A per step at 50 µs and at 5 µs (525 A and
5350 A after 20 ms; 2S-DIRK carries 4.7e-4 A and 4.7e-6 A), as the formula predicts within 2 %.
Half steps after an action or at t = 0 leave an alternation of h/4 times the derivative of
the inner quantity, so they seed the growth rather than remove it.

The equations and the recovery of the current are those of the trapezoidal rule: this is a
property of the method, not an error of a component. Damping it means a θ method (first
order, and it changes every trapezoidal result), or periodic half steps (each one seeds the
growth again). 2S-DIRK, the default, is L-stable and does not have it.

## Decision

The growth stays as a documented limit of the trapezoidal rule; the run is not changed and not
stopped, and ends with the warning W225 that points to `"method": "2s-dirk"`.

## Consequences

- Good: the trapezoidal rule stays second order and bit for bit what it was, and 2S-DIRK
  runs are not watched at all; a user who meets the growth is told why and what to use.
  Examples and benchmark models run with the trapezoidal rule at 200 to 20 000 steps give no
  W225 (`crates/openkeito-core/tests/alternation_watch.rs`).
- Bad: the watch is a judgement on the last windows of the run, not a test of the circuit. A
  growth that begins in the last 45 % of the run, or is below 1 % of the smooth part of its
  value, is not reported, and a few random circuits (9 of 2480 at 200 steps, 2 at 2 000) have a
  W225 where the alternation settles or is no worse than 2S-DIRK's.
- Open questions: a test of the structure of the circuit (a loop of voltage sources and a
  cutset of current sources joined through dependent sources) would warn before the run and
  without a seed. The dual form (an inductor current fixed by a cutset of capacitors, copied by a
  `cccs`) is watched the same way and a test gets W225 on the inductor; a test of the structure
  would be a new decision.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18, after a study of the cause, of the alternatives above
and of the false-positive rate of the watch. AI carried out the study, drafted this page and
implemented the warning; the maintainer reviewed it.
