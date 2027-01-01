# 0052. Solve with the sparse factors in a loop of our own

Status: Accepted

## Context

Every stage of a step solves with the sparse factors once (`SparseLu::solve`). The solution of faer
(`solve_in_place_with_conj`) takes the two permutations as references that are checked at every call,
and copies the unknowns once more to permute them.

The compiler expands that function in place in some builds and not in others, and a change elsewhere in
the crate is enough to turn it over. `sparse.rs` was the same in five versions, and the instructions of
the solutions took one of two values: 5,074 or 5,530 per step in `breaker_reclose`, 185,430 or 207,308 in
`ring_100_pi`. A step as a whole then takes 1 to 5 % more in 12 of the 54 models of the examples and
benchmarks, for a change that has nothing to do with it (#444). What turns it over is not known.

## Decision

`SparseLu::solve` substitutes in a loop of our own over the factors that faer made
(`SparseLu::substitute`). It takes the rows and gives back the unknowns by the two lists of indices, so
there is nothing to check and no further copy. The operations and their order are those of faer, so the
values are the same to the last bit.

The factorization, and the solutions with the transposed matrix, which only the examination for a
unique solution asks for, stay with faer.

## Consequences

- Good: a step takes up to 15 % fewer instructions in the models with a sparse system, and at most 0.2 %
  more in any of the 54. The solutions take the same number (3,600 and 173,746 in the two models above) in
  all four versions the change was put on.
- Good: with ADR 0049, a step takes 16.5 % less time in `skin_effect_ladder`, 9.2 % in `breaker_reclose` and
  7.2 % in `three_phase_fault` (i9-12900K, WSL, one core, averaged over 12 orders of the functions). No model
  was found to be more than 1 % slower. For six the interval reaches across 1 %, so that is not settled; the
  largest is `buck_pi`, +2.30 % (90 % interval −2.0 to +4.3 %). None of the six takes more instructions.
- Not measured: the times on Windows and on other processors.
- Good: no value, event, warning, error or count of the solver changed in the 54 models and in the random
  circuits.
- Bad: the loop relies on how faer stores its simplicial factors, with the diagonal first in a column of
  L and last in a column of U. A test compares it with faer to the last bit, for matrices of 61 and 600
  unknowns, real and complex, so that a new version of faer that differs fails it. Debug builds, and so
  the tests, also assert where the diagonals are at every solution.
- Rejected: to keep the checked permutations and call faer as before. The checks would go, but the rest
  would still depend on what the compiler expands.
- Rejected: to ask the compiler to expand the function. It belongs to faer, and the work would stay.
- Rejected: the unchecked permutations of faer, which need `unsafe`.

## Decided by and use of AI

The maintainer decided on 2026-12-28, after the run times were measured, to accept this page and ADR 0049,
with the target for `arrester` (#444) missed by 0.8 points. AI carried out the investigation, the counts,
the measurements and the implementation, and drafted this page. The maintainer has not reviewed the wording
of this page.
