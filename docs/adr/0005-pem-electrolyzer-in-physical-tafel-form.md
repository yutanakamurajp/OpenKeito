# 0005. PEM cells are given to an electrolyzer stack in the physical Tafel form

Status: Accepted

## Context

An `electrolyzer_stack` takes the cell voltage in the empirical form of Ulleberg: a resistance
linear in the temperature T, an overvoltage factor quadratic in T, and a current-density
factor that is a quadratic in 1/T. PEM cells are published in the physical Tafel form instead
(two electrodes with exchange current densities and charge transfer coefficients, a membrane
whose conductivity follows an Arrhenius law, a reversible voltage linear in T). Until now
`tafel_coefficients` mapped that form to the coefficients at one temperature. Once the
temperature is a control signal and moves over tens of kelvin, the mapping has to hold at
every temperature, and a fit of the Ulleberg form over a range does not: for the cell of a
published PEM stack (`python/tests/test_electrolyzer.py`) the resistance of the Arrhenius
membrane is not a straight line in T, and the fitted cell voltage is off by up to 9.7 mV over
40 to 80 °C and by 37 mV over 20 to 90 °C (0.1 to 3 A/cm²), against a change of the cell
voltage of 1 to 3 mV per kelvin. A form with 1/T terms also cannot be used at 0 °C.

## Decision

The component takes the PEM cell in its physical form: an optional `tafel` block (electrons,
an exchange current density, a charge transfer coefficient and an optional activation energy
for each electrode, the area resistance of the membrane with its Arrhenius constant, and the
area resistance of the rest), evaluated in kelvin at the temperature of the stack, in place of
the three coefficient fields of Ulleberg, never together with them; the circuit keeps the
overvoltage as `a log10(b |I| + 1)`, so the solver is unchanged, and we do not replace
it by the inverse hyperbolic sine of the full Butler–Volmer form.

## Consequences

- Good: the parameters are the constants of the literature, with no fitting step; the cell
  voltage agrees with the Tafel equation at every temperature and a range may contain 0 °C.
  The difference left is the "+1" alone: at most 1.04 mV from 0.1 A/cm², 9 mV at 0.01 A/cm².
  `ElectrolyzerStack::at` gives the coefficients of both forms, so the temperature signal and
  the elements of the circuit are the same for both.
- Good: the Ulleberg models, the example and `benchmarks/work_counts.json` do not change; the
  Python functions of `openkeito.electrolyzer` evaluate either form at any temperature.
- Bad: two ways to write a cell, which exclude each other and need a check; the "+1" keeps the
  voltage of a PEM cell above its Tafel value near the exchange current density, where the
  Tafel form itself does not hold.
- Open questions: a stack that must be right below 0.01 A/cm² (both Butler–Volmer terms)
  would need a new branch element, and would reopen the "+1".

## Decided by and use of AI

Decided by the maintainer on 2026-12-18, after comparing the fitted Ulleberg form with the
physical form on the curves of a published PEM cell. AI carried out the comparison, drafted
this page and implemented the decision; the maintainer reviewed it.
