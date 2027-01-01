# 0021. `fit_line` judges a fit between the points of the table and takes no delay below length/c

Status: Accepted

## Context

`fit_line` chose the delay and the number of poles by the error at the points of the table
alone, and searched the delay down to 0.8 of the phase delay at the highest frequency. With
the points far apart for the length of the line, a wrong delay fits all of them: lines of 80
to 300 m met the tolerance of 1e-3 at 10 points per decade and were off by up to 3 between
them, some with |A| above 3, some without a warning (#340). On overhead lines a delay below
length/c can also hold in the whole band and go wrong just above it, where a steep front has
its energy: no check within the band sees that.

## Decision

A fit is chosen, judged and recorded by its largest error at the points and between them, and
the delay is not searched below length/c.

- Between the points the table is interpolated; nothing is added to it. What the
  interpolation leaves open is taken off the error and, above the tolerance, is a warning.
- Delays up to 1 % below length/c are tried only when no fit with length/c or more meets the
  tolerance, and taken only when they meet it. They are not a mark of a line that is not
  causal: a correct table rounded to four or five digits asks for them too.
- |A| counts as above 1 from 1 + 1e-9 on, as in W233.
- `propagation_error` and `characteristic_admittance_error` keep their names and mean the
  error over the band. The model format does not change.
- A table whose own wave is faster than light is fitted as it is. A delay below 0.99 length/c
  (in `fit_phase_domain_line`: of the table) is a warning and puts the fit outside the
  tolerance or the rule. Holding the delay instead bends the fit far off the table (#368).
- `fit_phase_domain_line` keeps its delays at length/c or more in the same way, with 1e-4,
  1e-3 and 1e-2 less only where no candidate meets its rule (#380). Among the candidates that
  meet it, a charging current within 1 % is preferred; it is reported (`charging_error`) and
  no condition of the rule. Where none meets it, the closest one is returned whose correction
  of the passivity is at most 1e-3 of Yc, and one with a shorter delay only where no other is
  left: a larger correction loads the line whatever the other numbers say.
- `fit_phase_domain_line` judges Yc and H between the points in the same way. Points of the
  table closer together than a quarter of the gaps beside them count as one in the
  interpolation: through both it multiplies the rounding of the table.

## Consequences

- Good: of 209 lines (formulas, overhead lines, cables) none misses the tolerance between the
  points without a warning, where 29 did, and no fit has |A| above 1.
- Bad: most overhead lines get other coefficients from the same table, some with a larger
  error within the tolerance, for the fewest poles that meet it are taken. Lines already
  written as JSON stay as they are.
- Bad: a line whose formula no causal line follows (a cable of constant permittivity and loss
  angle) can miss the tolerance, now with a warning.
- Bad: the JSON of a line faster than light, or of a fit outside the rule only for its delay,
  does not say so; W232 and W236 read the errors.
- Bad: the correction of the passivity can put the charging current of a short line off. A
  condition would reject 18 of 99 random lines of 5 km and less, so it is left to the user.
- Open questions: above the band nothing is promised; length/c is no limit for a cable or
  for a mode slower than light. A front that reaches the other end is
  still as good as the constant transformation allows.

## Decided by and use of AI

The maintainer decided on 2026-12-24 to take the limit, the search 1 % below it, the new
meaning of the record and a minor version for the release. AI wrote the study, its review, the
implementation, the tests and this page; the maintainer has not reviewed the wording. On
2026-12-25 the maintainer agreed to the limit in `fit_phase_domain_line` (#380), after a
design and its review by AI.
