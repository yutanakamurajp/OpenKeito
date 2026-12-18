# 0003. The temperature of an electrolyzer stack is a control signal; the thermal model stays outside the component

Status: Accepted

## Context

An `electrolyzer_stack` evaluated its coefficients once, at the constant `temperature_c`. The
temperature of a real stack moves by tens of kelvin over minutes (heat made, cooling), and the
voltage of a cell changes with it: the coefficients of the equation are functions of T, and
the reversible voltage falls by about 0.85 mV/K. The circuit solver runs at microseconds.
Existing elements already take a value from a control signal at a grid point and hold it over
the next step (`controlled_resistor`); a change of a resistance is a restamp, and the
current of the stack and its heat (`<name>.i`, `<name>.p`) are already signals.

## Decision

The temperature is an optional control signal, read at a grid point and held over the next
step, limited to a range that the model gives (a limit hit is counted by W272), and equal to
`temperature_c` until the controls are first evaluated; a heat balance is built by the user
from control blocks, and the component does not contain one.

## Consequences

- Good: a model without the signal runs through the same code and gives the same files as
  before; a signal equal to `temperature_c` gives the same coefficients, so the three elements
  answer "unchanged" and the files are the same to the last byte
  (`crates/openkeito-cli/tests/electrolyzer_temperature.rs`). Any cooling scheme
  (proportional, on-off, a first-order lag) is a few control blocks, with no new quantity to
  measure. The ranges are checked at the ends and the vertex of the coefficient functions, so
  the equations hold for every temperature the signal may take.
- Good: the coefficients come from one function of the model crate, `ElectrolyzerStack::at`,
  which is the very expression of the constant stack at `temperature_c`.
- Bad: a temperature that changes at every step restamps the matrix at every step (and under
  the trapezoidal rule takes backward-Euler half steps); a `sampler` between the heat balance
  and the stack keeps that rare. The loop through the stack has a delay of one step, which is
  negligible against a thermal time constant. No limit to the boiling point is built in: it
  depends on the pressure, which the user states as the maximum.
- Bad: the thermal dynamics are not a part of the component, so a user who wants a stack with
  its heat capacity writes the blocks (the page of the component shows how).
- Open questions: a thermal model inside the component would only be reopened by a case that
  the blocks cannot express; the physical Tafel form of PEM cells is a separate decision.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18, after a study of the alternatives above and of the
errors of each. AI carried out the study, drafted this page and implemented the decision; the
maintainer reviewed it.
