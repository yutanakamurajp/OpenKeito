# 0004. Write the leakage of a single-phase transformer of N windings as one reduced matrix referred to winding 0

Status: Accepted

## Context

A single-phase transformer of three or more windings has one short-circuit impedance per pair of
windings. A star of two-winding units reproduces three windings only when every branch of the star
equivalent is positive; many measured or converted sets give a branch that is zero or negative while
the windings as a whole are passive, and four or more windings have more pairs than a star has
branches. The matrix of the short-circuit impedances referred to winding 0, Z[j][k] = (z_0j + z_0k −
z_jk)/2 off the diagonal and Z[k][k] = z_0k [H. W. Dommel (1986), textbook on electromagnetic
transients, chapter on transformers], is
positive definite exactly when the set is that of a passive transformer (for three windings: the
square roots of the three pair values satisfy the strict triangle inequality), whichever winding is
winding 0, and it is not singular, unlike the inductance matrix of the windings without magnetizing
current. The solver already has every element the circuit needs: ideal transformers and a coupled
R-L branch of up to 12 conductors.

## Decision

A `transformer` of three to eight windings is built from one ideal transformer per winding k ≥ 1
between winding 0 and an inner node, the coupled R-L branch of the reduced resistance and reactance
matrices between those inner nodes and the windings, and the magnetizing branch across the terminals
of winding 0; a transformer of two windings keeps its T circuit.

## Consequences

- Good: no new element, so the time-step methods, the dc and phasor solutions, t = 0+ and the checks
  of uniqueness treat it as they treat the elements it is made of; a negative branch of the star
  equivalent is accepted; the short-circuit test of every pair gives its impedance back to rounding
  (2.9e-15 for eight windings); two-winding models give the same numbers bit for bit; no inner node is
  visible in the outputs. The validation and the solver build the matrices with one function
  (`Transformer::leakage_matrices`).
- Bad: a reactance matrix that is not positive definite is refused (E342). A resistance matrix that is
  not positive semidefinite (pair losses whose star equivalent has a negative resistance) is accepted
  with the warning W340, because the steady state is defined, but the element is not passive: with
  every winding carrying current it grows at the rate the warning gives. The magnetizing branch sits at
  the terminals of winding 0 unless `magnetizing_leakage` puts part of the leakage of winding 0 in front
  of it, so a transformer of three windings with one open is not the T circuit of the other two.
- Open questions: three-phase transformers of N windings, the zero-sequence path of a three-limb core
  and auto-transformers are not in this decision; more than eight windings needs only a wider limit.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18. AI drafted this page and the study behind it (the reduced
matrix, its definiteness and the checks against closed forms) and implemented it; the maintainer
reviewed and decided.
