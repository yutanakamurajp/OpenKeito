# 0067. A trapezoidal run tells when a changing resistance has made it backward Euler

Status: Accepted

## Context

A change of a resistance that follows a signal (`controlled_resistor`, `electrolyzer_stack` with `temperature_signal`) is handled like a switching
action: under the trapezoidal rule two backward Euler half steps follow it ([ADR 0066](0066-keep-the-half-steps-after-an-action-under-the-trapezoidal-rule.md)).
A load that follows its voltage changes at every step, and the whole run is then one of backward Euler, of first order. The documents said so, the run did
not (#532). 2S-DIRK, the default, keeps its stages.

## Decision

1. The run ends with one warning, W279, where such a resistance changed at more than half of the steps. The values, the solves and the status do not change.
2. The limit is one half: from there on most of the run is not of the rule that the user chose. It is a choice, not a measured bound of the error.
3. Changes at the same step count once, and steps that only follow a switch, a diode or a fault do not count.
4. Where the parts of a divided circuit take their own actions, each part counts its own steps. Where they are taken for the whole circuit, all count together.
5. No warning in a run of fewer than 100 steps: the few tens of steps in which the controls settle at the start would be the half. The number was chosen, not measured.
6. No warning where nothing is integrated: the two rules then solve the same equations.

## Consequences

- Good: of 240 random circuits with loads that follow their voltage, all give it under the trapezoidal rule and none under 2S-DIRK. None was off by more
  than 1 % without it.
- Bad: it tells which rule solved the steps, not that the result is wrong. Of the 120 circuits without a machine, 10 were off by more than 1 % at 100 µs
  and 1 at 50 µs.
- Bad: a run without it can have the same error in up to half of its steps.
- Bad: a resistance that moves by its rounding alone counts as well. The half steps do follow it, but the user may not know of a change.

## Alternatives not taken

- **Not to count a small change as an action, or to move the resistance on a straight line within the step.** Both may bring the alternation of the
  trapezoidal rule back, and the default does not need them. No prototype was made.
- **The documents alone.** They said it before, and the run gave no sign.

## Decided by and use of AI

The maintainer decided on 2026-12-31 to leave the numerical method as it is and to add the warning and the documents. AI chose the limits of points 2 to 6,
carried out the investigation, the implementation and the checks, and drafted this page. The maintainer has not reviewed its wording.
