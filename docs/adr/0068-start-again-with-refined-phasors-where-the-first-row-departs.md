# 0068. A run starts again with refined phasors where its first row departs from the steady state

Status: Accepted

## Context

A start from the steady state takes the currents of the inductances from the phasor solution. The current through a small
resistance R is known there only to about 1.1e-16 V/R. This difference stays between the currents of the inductances on its two sides, and the row
of t = 0, solved over ε = 1e-6 of a time step, makes a voltage of it: about 1.1e-16 Z/R of the voltage of the circuit, where Z is
the least of L/ε, the leakage to gnd and ε/C at the node (#515). It does not depend on the voltage. Behind a reactor of 0.1 H, 10 µΩ and an arrester with a leakage of 1 GΩ the first row was off by
1 %. A capacitance of 1e-14 F at the node removes it. With Z/R above some 1e14 the matrix is refused, and the
run already started again with refined phasors.

In random substations with usual values (contacts and buses of 1 µΩ to 1 mΩ) the first row was off by more than 0.1 % in 15 of 3,000 circuits with stray
capacitances at some of the nodes, and in 248 of 1,499 without any. With 2S-DIRK the next row is right again; under the trapezoidal rule the error can stay for thousands of steps.

## Decision

1. After the row of t = 0 the run compares it with the steady state, as it always did. Where a node voltage departs by more than 1e-5 of its amplitude, the
   circuit is built again from the model and started once more, with refined phasors: the second start that a refusal
   (E208) already had.
2. The limit is 1e-5. The largest departure of the example and benchmark models at t = 0 is 1.0e-7, a hundred times less, so that they start as before, to the last bit.
   W220 reports 1e-3, a hundred times more. 1e-6 mended no more circuits.
3. Also where t = 0+ was solved over a wider interval (W222).
4. Not a second time; not where a component leaves the steady state on purpose (`"zero_state"`, `"operating_point"`); and not where it would call an
   external controller again, or a control DLL.

## Alternatives not taken

- **Refined phasors in every run.** They mend as many, but change the last digits of 24 of the 54 example and benchmark models.
- **A limit of 1e-3.** It leaves three times as many circuits off: some depart by less than that and are still wrong at another node or in W222.
- **A better hint in W220 alone.** The first row stays wrong, and so do the later rows under the trapezoidal rule.

## Consequences

- Good: of 6,300 random circuits, with seeds not used before, 372 were off by more than 0.1 % and 17 are. None is newly off, and none stops that did not.
  The 12 of the 17 on the example models are off as much with refined phasors in every run; those looked at have W222.
- Good: no work per step, and none at the start of a run that does not depart but one comparison.
- Bad: a run that starts again does the work of its start twice.
- Bad: circuits that were right change in their last digits where the row departed by 1e-5 to 1e-3.
- Bad: a circuit whose first row departs for another reason (an excluded component that carries current, a nonlinear resistor on the dc
  part, an arrester that conducts in the steady state) also starts again, without a gain.
- **Limit:** with an external controller, a control DLL or a component of `"zero_state"` or `"operating_point"` the error stays.
- **Limit:** so it does where an action, such as a switch that closes, falls on t = 0 anywhere in the circuit. The comparison with the
  steady state ends at the first action, so that W220 is not given either.

## Decided by and use of AI

The maintainer decided on 2026-12-31 to make this change, on the design with the alternatives above, and to merge it once the checks and a separate
review have passed. AI found the cause, made the measurements, the change and its tests, and drafted this page. The maintainer has not reviewed its
wording.
