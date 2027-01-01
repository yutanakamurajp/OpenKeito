# 0049. The examination for a unique solution solves its columns eight at a time

Status: Accepted

## Context

Step 3 of the examination for a unique solution (`unique.rs`,
[numerical-method.md](../numerical-method.md)) needs every column of A⁻¹. Above 2000 unknowns it solves
them again in every iteration, because the inverse would take 800 MB for 10,000 unknowns. The trial at
t = 0+ is examined with the limit 1e12
([ADR 0040](0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md)). In a ladder of 10,000
nodes with joints of 1e-8 ohm (#444) that examination takes a second iteration, and the start solves 3.3
columns for each unknown in place of 1.3. No answer of the examination may change.

## Decision

The sparse solver solves eight columns at a time (`SparseLu::solve_units`), in the loop that `solve`
uses for one ([ADR 0052](0052-solve-with-the-sparse-factors-in-a-loop-of-our-own.md)). Every column goes
through the operations that `solve` does for it alone, in the same order, so its values are the same to
the last bit.

That holds while the scale of every row is finite, that is, while the largest entry of the row is above
about 5.6e-309. With an infinite scale `solve` spreads the NaN of 0 times infinity over the column, and
`solve_units` leaves the zeros. No model was found that reaches such a row: the values allowed for the
components are far above.

Dense factors are solved column by column, as before.

## Consequences

- Good: the start of the ladder takes 0.33 times the instructions at 10,000 nodes (with the loop of
  ADR 0052), and fewer than before #407, #411 and #412. With both changes it took 7.47 s in place of
  14.35 s, against a target of 8 s set before the work; 63.7 ms in place of 99.9 ms at 1,000 nodes, 626 ms
  in place of 1,211 ms at 3,000 and 69.1 s in place of 132.6 s at 30,000 (i9-12900K, WSL, one core).
- Good: no value, event, warning or error changed in the 54 models of the examples and benchmarks and in
  the random circuits of the design and of its review.
- Bad: the lighter end of a step that came with this change (#444) missed its target. A step of
  `arrester` takes 139.8 ns, 3.77 % (90 % interval 2.2 to 5.4 %) more than before #407, where the target
  was 3 %; just before the two changes it took 146.6 ns.
- Not measured: the times on Windows and on other processors.
- Bad: another factorization of faer (supernodal) would need a loop of its own. A test compares the
  columns with those of `solve` for matrices of 61 and 600 unknowns, real and complex.
- Not solved: a ladder of very small inductances (1 µH) still takes about five times the instructions of
  the version before #412, which did not examine its trial.
- Rejected: the inverse in memory (800 MB at 10,000 unknowns), and the right-hand sides given to faer in
  one matrix (the same bits, but 1.9 times the instructions in the ladder with 3,000 nodes).
- Rejected for now: keeping the products of the first iteration for the same matrix, which the start can
  examine up to three times. In the ladder of #444 the columns are solved again within one examination, so
  it saves nothing there; in other ladders it saves 18 to 25 %. It needs a comparison of all entries, a
  lock and rules for what may be kept. It can be added when a circuit needs it.

## Decided by and use of AI

The maintainer decided on 2026-12-28, after the run times were measured, to accept this page and ADR 0052,
with the target for `arrester` missed by 0.8 points. AI carried out the investigation, the prototypes, the
counts, the measurements and the implementation, and drafted this page; another AI session reviewed the
design and advised to leave out the kept products. The maintainer has not reviewed the wording of this
page.
