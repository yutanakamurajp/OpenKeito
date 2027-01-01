# 0066. The part after an action keeps its half steps under the trapezoidal rule

Status: Accepted

## Context

Under the trapezoidal rule the rest of the step after an action is solved by two backward Euler half steps, and the steps after it by three stages
([ADR 0030](0030-three-stages-after-an-action-within-a-step.md)). While the current of a coil charges a snubber, the half steps take the mean of the moving voltage
wrong, and the coil loses up to V·tc/(4L) at every opening (#517). A commutation of thyristors that succeeds by a hair can fail for the same reason (#519).

## Decision

The two half steps stay after every action. The documents say where they lose current, how short the step has to be, and that 2S-DIRK, the default, does not lose it this way.

## Alternatives not taken

Counts are of 2,516 runs of random converters, 587 of them off by more than 1 %.

- **2S-DIRK stages after every action.** They mend 293 runs and make 30 wrong. An alternation from step to step comes back: 346 more runs with W277.
- **Three stages in the rest of the step.** The same alternation.
- **Three thirds of a step in place of two halves.** They mend less than a third of the wrong runs of dual active bridges.
- **2S-DIRK stages only while a snubber charges.** They mend 501 runs and make 2 wrong, with 43 more runs with W277. They do not see a capacitance
  that lies across the switch alone. This can be taken up again once #513 is mended.
- **A warning.** No measure was found that tells wrong runs from right ones. ([W279](0067-tell-when-a-changing-resistance-makes-the-trapezoidal-rule-backward-euler.md) of #532, added later, does not claim to: it counts
  the steps in which a resistance that follows a signal, not a switch, made the rule backward Euler.)

## Consequences

- Good: no result changes.
- **Bad: converters between stiff voltages without current control stay wrong under the trapezoidal rule, mostly without a warning.** At 200 steps in a period
  37 of 120 dual active bridges and 77 of 145 boost, buck and grid converters were off by more than 1 %.

## Decided by and use of AI

The maintainer decided on 2026-12-31 to keep the half steps and to write the conditions in the documents, on the study of the alternatives and a separate
check of its numbers for #517. The counts for the alternatives come from the study alone. AI made the study and the check, and drafted this page. The maintainer
has not reviewed its wording.
