# 0039. A run says where it went on without an answer

Status: Accepted

## Context

Three kinds of failure of the solver did not end a run and were not reported (#411). All come from a matrix that a
very small resistance makes ill-conditioned, or singular.

1. A gap or gated thyristor beyond its threshold at the instant of an action is asked again with shorter and shorter
   trial steps ([ADR 0025](0025-decide-a-gap-last-and-over-a-short-time.md)). The shorter the step, the less an
   inductance holds its node, and the matrix can be refused (E208) or singular (E200). The run went on with the gap open.
   [ADR 0036](0036-ask-the-gaps-by-sums-where-the-instant-cannot-be-solved.md) left this open.
2. Where the states do not hold with the gaps decided last, all diodes and gaps are settled at once, whatever the
   reason. A gap can then spark over that another element protects.
3. The solution at t = 0+ is confirmed by a second one. Where that one is singular over every interval, or does not
   converge, the run started from the first one all the same.

In 44,000 random circuits with a resistance of 3e-12 to 3e-8 ohm, made in two ways, 25,133 runs completed. 189 of
them met one of the three, and 110 of those were off by more than 1e-3 of the largest value. Of the 123 in 24,000 more
circuits of the second way, 89 were off, 51 of them by more than half of the largest value of a column. Their node
voltages were off by at most 1.8 times the largest voltage, but for one start that nothing confirmed (4,700 times).

## Decision

The run goes on as before and gives W226. There is one W226 for a run, with a sentence for each kind of failure that it
met and the first error of each. The second kind is reported only if a gap sparked over.

Failures of the operating points (E205) and of the states of diodes (E202) stay without a warning until #413 is
decided.

[ADR 0036](0036-ask-the-gaps-by-sums-where-the-instant-cannot-be-solved.md) ends a run where it cannot decide, and
this page does not. There the runs had ended before; here they had completed, and some of them are right.

## Consequences

- Good: no result changes, and no run ends that completed. 41 of the 110 wrong results had no warning at all before.
- Good: with 1e-6 to 1e-3 ohm it is rare: 33 of 25,483 completed runs, 29 of them off.
- Bad: 78 of the 189 are right and get the warning too. Their circuits are ill-conditioned all the same, and the hint of W226
  (a larger resistance, or one node) removes the cause.
- Bad: the wrong results stay wrong, and many by a long way: 51 of the 123 runs above were off by more than half of the
  largest value.
- Not solved: operating points (E205) or states of diodes (E202) that do not settle at the instant or in a short trial
  step are still passed over without a warning. ADR 0036 keeps E205 out of W226. In 280,000 circuits of the second way
  42 completed runs met one of them and none of the above, and 18 of these were off.
- Not solved: where the states are settled all at once and only a thyristor turns on by it, there is no warning. That was
  6 completed runs of the 280,000 circuits, 3 of them off; other warnings told of all three.
- Rejected: ending the run. Every wrong result of the three kinds would end, but right ones would end too, and how many
  depends on the circuits. Of the runs of the first kind, three of five were right in circuits made in one way (25 of
  41), and one of six in circuits made in the other (84 of 528 in the 280,000 circuits, half of which had 1e-6 to
  1e-3 ohm). Of the second kind about half were right, of the third about a third. Neither what the gap had at the
  instant nor which of the trial steps were refused tells the right runs from the wrong ones.
- Rejected: a number for each kind. Cause and remedy are the same, and the text tells them apart.
- Rejected: settling the short trial steps by sums of node equations
  ([ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md)). In 100,000 circuits it made ten wrong runs right
  and completed five that had ended, but it made two right runs wrong and ended one that had completed: over 1e-11 s
  the sums can fire a thyristor that rounding alone pushes over its threshold.

## Decided by and use of AI

The maintainer decided on 2026-12-26, after an independent review of the design: the run goes on with W226 in all three
kinds, and failures of operating points and of diode states stay silent until #413. AI carried out the investigation,
the prototypes, the measurements and the implementation, and drafted this page; another AI session reviewed the design.
The maintainer has not reviewed the wording of this page.
