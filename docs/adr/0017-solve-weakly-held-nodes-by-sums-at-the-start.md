# 0017. Nodes that a small resistance joins and that little else holds are solved by sums at t = 0+

Status: Accepted

Changed by [ADR 0034](0034-switching-commands-act-at-their-own-times.md) (2026-12-26): in a marked part no
matrix is asked for with the stage coefficient of a part of a step below the shortest part. The matrix
of a whole step solves it, and W276 tells of it. A refusal still ends the run.

Changed by [ADR 0028](0028-solve-an-overshoot-again-in-short-parts.md) (2026-12-29): the short parts that
take the place of a step that overshot give up a refusal that they asked for themselves, and solve the same
time in a longer part, whose matrix is examined as before. They never give up one that a trial step of a gap
met: the gap could have sparked over.

## Context

A resistance of 1 mΩ between two inductances is sound, but at t = 0+ the ε/L that holds its nodes is
below the rounding of its conductance, and E208 stopped the run (random circuits, and converted
models of real systems). Lifting the check is not safe: with the check off, voltages were wrong without a
warning. Below the limit of E208 the rounding also reaches the steps.

## Decision

Only where E208 refuses the second solution at t = 0+, the equation of one node of each set held 1e9
times weaker than it is joined is replaced by the sum of the equations of the set, formed from the values
as each element wrote them; the part is then marked to the end of the run.

- Every later matrix of a marked part must have a componentwise condition shown to be at most 1e12, and
  every solution is refined, at least twice, against a right-hand side that keeps its rounding.
- A matrix refused for that limit stops the run wherever it was asked for, also in a trial whose failure is
  otherwise passed over. The refusal is kept in the part, and its factors are dropped with it: whoever asks for
  new factors, or for a solution with the old ones, gets the refusal. So no caller has to tell it from other
  errors, and one that drops the error cannot go on. Both are needed. A solution need not ask for new factors
  first: a gap or a thyristor is asked with the sources at the instant of an action, an arrester can change
  its segment in that solution, and the steps that follow keep the stage coefficient. As long as the factors stayed,
  they went on with those of the segment before.
- No stage at t = 0+ of a marked part ends with the solution of the nodal equations, which rounding alone
  fixes there. It ends with a second solution that every operating point agrees with, or the run stops
  (E205, or the first E208 where the second solution gives no answer). The code has one place that lets
  the nodal equations end a stage, and that place refuses a marked part.
- In a second start (below) no stage at t = 0+ of any part ends with a solution of the nodal equations
  that no second solution confirms: the run stops with the E208 of the first start.
- The largest voltage of a marked part at t = 0+ may be 1e10 times that of a step. Above it the run
  stops with E208 and names the initial current or voltage as the cause.
- Under the trapezoidal rule, what the rounding of the node voltages of the first stage moves in the next
  one may be 1e10 times 1.1e-16 of the largest voltage once the impulse is over. Above it the run stops with
  E208 as well.
- A run starts as before. When its start from the steady state is refused, the circuit is built again from
  the model and started once more with refined phasors. The refusal of the first start is all that goes
  over to the second, and one value says both that there was one and why: a second start, with its
  refined phasors, cannot be made without it.

The details are in [numerical-method.md](../numerical-method.md#nodes-that-a-small-resistance-joins-and-that-little-else-holds).
The dc solution of the steady state uses the same sums, there without waiting for a refusal
([ADR 0043](0043-solve-weakly-held-nodes-by-sums-in-the-dc-solution.md)).

## Consequences

- Good: such circuits run. Runs that completed before keep their results and their counts, because
  nothing new happens before a refusal.
- Good: a second start from a circuit built anew carries nothing over from the first but its refusal, which
  changes no value: it only stops runs. A forecast of the refusal, tried before, changed the start of
  79 of 4,901 runs that completed without it.
- Bad: that refusal stops the second start in every part, also in one that was never refused itself,
  because the first start stops at the first part refused and says nothing of the others. Where the second
  solution gives no answer, right values of the nodal equations are then lost as well: of 4,400 runs of
  a circuit beside a machine 5 stop for it, one of them off by 5.6e4 times its largest voltage, and four right
  to 1.7e-4 or better. E208 stopped all of them before, so no run is lost.
- Bad: a solution of a marked part costs at least two residuals and solutions more, and a refused start
  from the steady state is made twice.
- Bad: a run can stop at a later action, in particular one very near a grid point.
- Bad: it can stop for a shorter trial step of a gap (ADR 0025) that would have changed nothing. Passing the
  trial over left gaps open that had to spark over, without a warning; a wider limit for the trials alone still
  left some of them open. Of 4,300 random runs with gaps, most of them built for this case, 429 that
  completed with such trials passed over stop now: in 353 a gap had stayed open, and 70 were right to 1e-3.
  E208 stopped all of them at t = 0+ before, so no run is lost.
- Good: with the factors dropped no run completes after a refusal: none of 5,300 random runs with gaps,
  thyristors and arresters. While they stayed, 238 of these runs used the factors of a segment that had been left,
  73 completed, and 65 of those were off by more than 1e-3 without a warning (1 V where an arrester
  held 101 V in the smallest circuit). All 238 stop with E208 now, as they did at t = 0+ before; the others
  are unchanged.
- Bad: a circuit whose start is refused still stops with control DLLs, and where the refusal follows the first
  call of an external controller: neither can be called twice for t = 0.
- Limit left in place: the rounding of the stored currents under the trapezoidal rule, and parts that
  the check passes and that are therefore not marked (#322).
- Bad: with elements of several segments in a marked part, t = 0+ can stop with E205 although the circuit has a
  solution: the common search begins only where the nodal equations do not settle, and where rounding lets
  them settle by chance the sums are left alone. Which of the two happens can change with the order of the
  components and with the division into parts. One circuit of the review stopped in 15 of 24 orders and
  solvers. E208 stopped such circuits before, so this decision lost no run.
- Bad: [ADR 0023](0023-search-again-where-the-segment-of-an-element-is-in-doubt.md) did lose some. Since it no longer accepts a segment in
  doubt, a marked part can stop with E205 after 50 solutions at t = 0 or t = 0+ where the sums had given the right answer: 9 of 9,000 random dc
  circuits whose nodes resistances of 1e-9 Ω to 1e-5 Ω split, with sources of 1e6 V to 1e13 V. In 10,000 circuits with
  ordinary values there was none.
- Limit left in place: a kink (a piecewise-linear element) inside a set can put the voltages off without a
  warning, by up to 0.42 of the largest in the review. The cause is the tolerance within which a voltage
  counts as in a segment (1e-12 of the largest value of the table; less since #364,
  [ADR 0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md)), not the sums: runs that never
  needed them are off in the same way, and with tables that make the tolerance negligible nearly
  all of it goes.
- Limit left in place: the tolerance of the switching decisions grows with the estimated condition number
  (1e-14 of it times the potential of the terminals, ADR 0011), while the solution of a marked part is refined
  and far more exact. Up to the limit of 1e12 it can reach some percent of the potential, and a gap can then stay
  open beyond its sparkover voltage without a warning. Of 749 new runs of circuits built for this, 8 differed
  from the circuit with one node, 3 of them without a warning. Runs that never needed the sums can miss a
  sparkover in the same way. (Since [ADR 0032](0032-measure-the-rounding-where-it-alone-holds-a-state.md) the rounding is
  measured where this part of the tolerance alone keeps an element in its state.)
- Bad: a circuit whose voltages the last digit of an input fixes can
  now complete with a wrong result and without a warning, where E208 stopped it. In 3 of 4,425 random
  runs a negative resistance cancelled a parallel resistance beside contradicting initial currents, and the
  result was off by 1.6e-3 to 5.4e-2 in this sample (no bound: it can be as much as the last digit moves). The same circuit without the small resistance has always completed
  with the same values.
- Bad: the limit of 1e10 also stops sound runs (294 of 6,504 in random circuits with contradicting initial states).
- Why 1e10: a limit of 100 stopped 1,111 of 1,462 sound runs. Without a limit, runs with 1e17 V at
  t = 0+ were off by up to 0.33 of the largest voltage without a warning.
- Why the second limit: the first compares with one stage of backward Euler, which can be an impulse
  itself. In random circuits built for it (a controlled source that reads an inductance whose current has no way
  on) 12 of 917 new runs were off by 1.4e-3 to 8.4 times the largest voltage without a warning; with it none was.
- Not taken: the voltage of t = 0+ against that of the first step as taken, with the same 1e10. It stops the
  same 12 runs, but 101 that are right to 1e-6 instead of 11 (of 5,747), because most impulses end within the
  first step. Where nothing halves the first step it sees nothing: the impulse stays in the step.
- Bad: the second limit costs a solution and an update of the states of all elements of a marked part
  per node, once per run.
- Would reopen the decision: sums in the matrices of the steps, which would also reach unmarked parts but
  change results that pass today.

## Decided by and use of AI

Decided by the maintainer on 2026-12-24, on the design after its fourth review, with three changes that
the review asked for: the limit of 1e10, a start as before with a second one only after a refusal,
and a test for every guard. On the same day the maintainer accepted as a documented limit that circuits whose
voltages the last digit of an input fixes can complete without a warning (Consequences), and then
the check of the first step, after a further review had found a run that the limit of 1e10 let pass. AI investigated the rounding, wrote the change and drafted this page; a
separate AI reviewed the design. The maintainer has not reviewed the wording of this page.
