# 0055. Keep the order of the entries and the vectors of the sparse factors

Status: Accepted

## Context

A sparse factorization is repeated whenever a value of the matrix changes. The column order (COLAMD) is
made once, but every factorization still sorted the entries that the elements write into columns, and
grew the vectors of L and U from nothing, column by column. In a circuit of 45 unknowns that was 27 % and
12 % of the instructions of a factorization (`SparseLu::factor`), and circuits with thyristors take many:
since [ADR 0031](0031-ask-a-conducting-thyristor-over-a-short-time.md) 4 bridges on one bus with an RC
snubber at every thyristor take 40 % more instructions than before it (#475).

## Decision

1. `SparseSymbolic` keeps the last 4 lists of places (row, column) that it was given, each with its columns
   and the order in which faer sums them (`Argsort`). A list is known by all its places, which are
   compared one by one. The order is made when a list comes the second time, so that a circuit whose
   elements write into other places every time does not pay for what it never uses.
2. A sparse factorization takes the vectors of L and U of the factors that it replaces, as the dense one does
   (`PartLu::spare`). Factors of another number of unknowns are not taken.

The values are summed and eliminated by the same operations in the same order as before, so the factors
are the same to the last bit.

## Consequences

- Good: fewer instructions in the runs with many sparse factorizations. Added by ADR 0031, against
  the version before it (Linux, one thread, a whole run; circuits made anew, not those of the table
  there):

  | Circuit | Before this decision | Now |
  | --- | --- | --- |
  | 1 bridge with snubbers | +19 % | +8 % |
  | 4 bridges on one bus | +18 % | +3 % |
  | 16 bridges on one bus | +54 % | +19 % |
  | 4 bridges on one bus, with snubbers | +40 % | +17 % |

- Good: `pwm_inverters_8_divided` takes 3.8 % fewer instructions, and none of the 54 models of the examples and
  benchmarks more than 0.04 % more.
- Bad: the slowdown of ADR 0031 is smaller, not gone. A part of the gain has nothing to do with thyristors:
  the version before ADR 0031 would have gained from this decision, too.
- Not measured: the times.
- Bad: more memory. A part keeps one set of factors that it no longer needs, and up to 4 lists of places. The
  largest memory of a run went from 30.0 to 32.5 MB in a mesh of 2,052 unknowns with two bridges, and from 27.5
  to 28.1 MB in one of 2,043 unknowns without thyristors. In smaller circuits (243 to 927 unknowns) it
  changed by −0.6 to +0.6 MB, which is how much it varies.
- Good: no row, event, warning, error or count of the solver changed in the 54 models (five settings, 1, 2
  and 4 threads) and in 1,610 random circuits.
- Bad: it relies on faer writing every entry of L and U that it counts, and on its sum of the
  entries depending on their places alone. In the tests of the crate every sparse factorization is made
  a second time without anything kept, and the two are compared to the last bit, so that a new
  version of faer that differs fails them.
- Rejected for now: to keep the factors of the trials of one instant as well, because a third of the added
  factorizations repeat a matrix. It takes more memory and code for a smaller gain on top of this one. It
  is to be decided after the times are measured (#475).
- Rejected: to sum the entries in the order in which the elements write them, which needs no sorting at
  all. The sums then differ in the last bits.

## Decided by and use of AI

The maintainer decided on 2026-12-28 to implement these two changes and to leave the third for later. AI
carried out the investigation, the counts and the implementation, and drafted this page; another AI session
reviewed the design. The maintainer has not reviewed the wording of this page.
