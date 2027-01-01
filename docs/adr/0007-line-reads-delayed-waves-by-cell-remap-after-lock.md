# 0007. After many actions, a line reads its delayed waves by a remap of the solved cells

Status: Accepted (amended by [ADR 0044](0044-a-short-cell-reads-its-share-of-the-change-over-a-long-one.md) for a cell shorter than the one it reads)

## Context

A line end reads its incoming wave one travel time back. A travel time that is not a whole
number of steps is read by the cubic of the same place in four steps, which is bounded on
regular steps; near an action the line reads the straight line between neighbouring samples
(the reading of 0.24.1), and after 8 actions it read so for good, because changing between the
two readings again and again makes passive circuits grow. A line that switches often therefore
grew where 0.24.1 grew: of 19 820 runs of passive circuits of lines with switches, 144 grew in
0.24.1 and 53 before this decision, 39 of them still growing when run four times longer, under 2S-DIRK and
under the trapezoidal rule.

The two stage values of a 2S-DIRK step (`A = [[γ, 0], [1−γ, γ]]`, `b = (1−γ, γ)ᵀ` with
`γ = 1 − 1/√2`) have a symmetric positive-definite inner product `P = [[1, γ(1−γ)], [γ(1−γ), γ]]`
(`det P = 1/4`, `ΣP = 2 − γ = 1 + 1/√2`), normalized as `M = P / ΣP = 2γ P` (`M 1 = b`,
`1ᵀ M 1 = 1`). Its algebraic dissipation matrix satisfies
`G = Aᵀ M + M A − b bᵀ = ((17 − 12√2)/2) [[1, −1], [−1, 1]] = 2γ⁴ [[1, −1], [−1, 1]] ⪰ 0`.
Because `M ≻ 0` decomposes into positive outer products, every linear passive termination
(whose parameters and switch states are constant within the step) satisfies the step-length-
independent dissipation inequality `V(x₁) − V(x₀) ≤ (L/4) Σ_{e,k} (‖E_{e,k}‖²_M − ‖a_{e,k}‖²_M) / Z_{c,k}`
with its physical stored energy `V(x) = ½ xᵀ Q x`, and therefore reflects every frequency with
`‖Γ(e^{jθ})‖_P ≤ 1`; a backward-Euler half step satisfies the same inequality with the scalar
norm (`G = 1`). For any reading that gives every cell (a step of the method: a regular step, a
part of a split step, or a half step) the same non-negative weights for all its stages, with rows
summing to 1 and columns weighted by cell length summing to at most the length of the cell read,
and that maps between cells of two stages and of one by `bᵀ` (the unique constant-preserving
contraction, since `bᵀ M⁻¹ b = 1`) and `(y, y)ᵀ` (an isometry, since `1ᵀ M 1 = 1`), the total
discrete energy of linear passive terminations and `bergeron_line`s (lossless or lossy, whole or
divided) or passive pole-free `frequency_dependent_line`s cannot grow after the lock, whatever
the switching sequence does. (Originally established by numbers—310 000 frequency points and
200 000 random steps—and proved algebraically in [numerical-method.md](../numerical-method.md#travelling-wave-lines).)

## Decision

After the lock (8 actions in the parts of the two ends), under 2S-DIRK, a `bergeron_line` and a
`frequency_dependent_line` whose Yc and P have no poles read each stage of a cell as the average,
over the cells that the cell moved back by the travel time covers (weighted by the length of the
overlap), of their values of the same rank: by the weights b from a cell of two stages to one of
one, and the one value for both stages from a cell of one stage to one of two. This holds for a
travel time of a whole number of steps too. Under the trapezoidal rule, after the lock, a travel
time that is not a whole number of steps reads the straight line between the same place of two
steps, also through steps with actions. A `frequency_dependent_line` with poles, a
`phase_domain_line`, a whole number of steps under the trapezoidal rule, and every line before
the lock read as before, to the bit.

## Consequences

- Good: in the 19 820 runs the count goes from 53 to 15, and only 1 (a fitted line with poles
  that grows in 0.24.1 too) still grows when run four times longer; under the trapezoidal rule
  from 10 to 0; in 2 700 runs with switches that carry almost nothing from 25 to 0. No run that
  0.24.1 kept bounded grows. Two runs that grew since 0.24.2 and not in 0.24.1 are bounded again.
  Every example but `pwm_inverters_8_divided` is unchanged to the bit; lines with at most 8
  actions read as before.
- Bad: a `bergeron_line` that switches often loses accuracy: the remap is the straight line of
  the same place on regular steps and of first order across unequal cells. The root mean square
  error of a PWM load on a three-conductor line, against a twentieth of the step, rises from 5.2
  to 6.9 % at an action every 100 steps and from 9.0 to 17.1 % at every 5 (+32 to +89 %; 17.4 %
  and +33 to +93 % before ADR 0044).
  `pwm_inverters_8_divided` changes.
- Bad: divided runs follow how each run splits its steps. In the test circuit with a diode
  bridge, the parts taking their own actions depart from the undivided run by 7.1 % (grid,
  0.97 % before) and 8.8 % (switching within steps, 1.2 % before). Against a run at a tenth of
  the step, the largest error of one column, the current I(LINE2.1.c) under grid, is 3.27 times
  that of the undivided run (its root mean square 1.05 times); the other 29 checks stay at 0.98
  to 1.01 times. When the whole circuit takes the actions (switching within steps), the divided
  run is 3.8e-7 of the largest values from the undivided one on Windows and 3.1e-6 on Linux
  (1e-9 before), and its instants within steps 5.7e-11 s and 4.76e-10 s apart (1e-12 before): a
  weight of the remap is an overlap over the length of a cell, so rounding in an instant within
  a short part moves the reading by that over the length. Divided runs still agree with each
  other to the bit for every number and order of threads. The bounds of that test were widened
  for these values only: 8e-2 and 1e-1 for the parts on their own, 3.5 times for that one
  column (1.02 for the others), and 1e-9 s for the instants.
- Open: the algebraic proof above covers linear passive terminations (including switches, diodes,
  thyristors and controlled resistors that stay constant within each cell) connected by
  `bergeron_line`s or passive pole-free `frequency_dependent_line`s once every line is locked
  under 2S-DIRK. It does not cover nonlinear passive terminations (where the off-diagonal entry
  `M₁₂ > 0` does not preserve passivity in general), active elements, the pre-lock interval
  (at most 8 actions), lines with poles in `P` or `Yc` (which keep the reading of 0.24.1 after
  the lock, as the remap grew on fitted lines where `P` is convolved per stage),
  `phase_domain_line`, or the trapezoidal rule (which has no bound of this kind; its straight-line
  reading after the lock rests on scans only). A non-negative reading of higher order on unequal
  cells, or a convolution of `P` that fits the cells, would reopen this decision.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18, after a study of the cause, of fifteen alternatives and
of their counts on the runs above. AI carried out the study and the prototype, implemented the
decision and drafted this page; the maintainer reviewed it. Updated on 2026-12-19 to record the
algebraic proof of the 2S-DIRK dissipation inequality and remap bound.
