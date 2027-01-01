# 0043. The dc solution solves weakly held nodes by sums, and finds its islands element by element

Status: Accepted

## Context

An ungrounded dc system is held to gnd by its insulation alone, often 1e10 to 1e16 times weaker than
its cables. Both are written into the same entry of the matrix: 1e-11 S added to 1e5 S keeps few of
its digits, or none. The dc solution of the steady state met this in two ways (#433).

- The search for islands (parts that only capacitors join to the rest) took what was left of the
  sum of a column for rounding below 64ε of its largest entry. The insulation was dropped, and the
  charge of the capacitors decided instead.
- Where the insulation was kept, 0.04 to 0.4 % of it was lost in rounding, and without an inductor the
  solution was not refined.

The voltages between the poles were right and those to gnd were not, by up to the whole voltage, and
no warning said so. Other circuits of the same kind stopped with E206 or E208, more of them than
started wrong. At t = 0+ [ADR 0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md) has solved
such nodes by sums since #327, but only after a refusal; the dc solution before it did not.

## Decision

1. In the dc solution, too, the equation of one node of every set of nodes that is held 1e9 times weaker
   than it is joined is replaced by the sum of the equations of the set, formed from the values as each
   element wrote them, the known currents included. What lies within the set cancels before
   anything is rounded. The ratio, the search for the sets (`sums::weak_sets`) and the sums
   (`sums::system`) are those of ADR 0017. Here they do not wait for a refusal.
2. An island is judged by what each element writes that leaves the set. A value written with both signs
   within the set is none. The 64ε stay for a dependent source whose gain cancels a conductance.
   So any insulation counts as a connection to gnd, however large. (Whether an arrester beside it is then found in the
   right segment is another question: see [ADR 0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md).)
3. A dependent source joins the nodes between which its current flows, and not those it reads. An island
   with such a source in it is found as one.
4. A solution with a sum in it is refined. The others are refined where they were before: with an
   inductor, with an element in doubt, and where the operating points do not settle.

### Why the refinement after the sums is needed

The sums give the voltage of the weak set its digits back. They do nothing for a set just inside the
ratio, held a little more than 1e-9 times as strongly as it is joined, whose insulation has lost some of its digits. Beside a
weak set it is in the same matrix, and the refinement takes its error away. Without it a set of 9,500 random
circuits had one more stop (E206) and 6 more starts off by more than 1e-7 of the largest voltage. The test
`a_grid_just_inside_the_ratio_is_refined_beside_a_weak_one` has a circuit solved by hand: 0.37 mV off
without the refinement.

Alone, without an inductor, a set just inside the ratio is neither summed nor refined, as before. Its
error is mostly below 3.3e-7 of the largest voltage; the largest seen is 5.0e-5, with resistances of very
different sizes.

### Two places that no test holds

Breaking either of these fails no test and changed the outcome of none of 1,500 random circuits. They are kept on
purpose:

- `dc_entries` groups the node equations and the other equations of an element apart. A value that one of each
  holds with opposite signs does not cancel in a sum of node equations, and must not be taken for one that does.
- Beside a sum, the current into an island is added up without a loss of digits. It decides between a start and E206, and
  large currents that cancel within the island would otherwise leave a rounding error in its place.

## Alternatives not taken

Compared on 10,000 random circuits with weak connections to gnd, made for the design (wrong: off by more
than 1e-3 of the largest voltage from the exact solution in fractions, without a warning).

| | wrong | do not start |
|---|---:|---:|
| before | 1,409 | 2,991 |
| keep the search, note what it drops, move the island afterwards, and refine always | 6 | 2,991 |
| only judge the islands element by element (2.) | 67 | 4,334 |
| this decision | 0 | 0 |

- **Move the island afterwards.** The island is first made wrongly and then mended. It starts nothing
  that stopped, and two systems that a large resistance joins stay wrong in 6 circuits.
- **Only the judgement of the islands.** What is no island any more has a matrix that is singular to
  working precision: 1,343 more circuits stop with E206.
- **A warning instead of a change.** There is no line to draw. In 8,000 circuits with cables of 10 µΩ
  to 1 mΩ and insulations of 1 GΩ to 100 GΩ a warning below a ratio of 1e-7 tells of all 78 that start
  wrong and of 1,384 of the 6,659 that start right; below 1e-12 it misses 17 of the 78.
- **Refine always, besides the sums.** It takes away only small errors (139 instead of 192 circuits
  off by 1e-7 to 1e-3, of 31,900), and moves the last digit of `electrolyzer.json` and the counts of two
  models. No example or benchmark model changes without it.

## Consequences

- Good: the independent review made 51,900 circuits, most of them with weak connections. Those that start wrong go
  from 2,787 to 2 and those that do not start from 13,115 to 2,131. None that started right stops or is
  off by more than 1e-3. The 2 were wrong in the same way before: resistances of about 1e-9 Ω split their
  nodes.
- Good: 51,674 circuits with other seeds, on the change as merged: 3,232 to 1 and 13,321 to 2,099, again with none
  that started right and now stops or is off by more than 1e-3.
- Good: 18,000 circuits that an independent check of the change as merged made with a generator of its own: 800 to 14 and
  11,094 to 2,426, and none that started right stops or is off by more than 1e-3.
- Bad: the 1 of the 51,674 is new. Resistances of 4.5e-9 Ω and 7.1e-8 Ω split its nodes beside a dead band. It stopped with E208 and
  now starts off by 8 % of its largest voltage, with W220.
- Bad: outside these sets a run that was right can stop. One circuit does, with E205 at t = 0, of 9,000 dc circuits whose nodes
  resistances of 1e-9 Ω to 1e-5 Ω split, with sources of 1e6 V to 1e13 V. In 10,000 circuits with ordinary values there was none.
- Bad: in circuits of that kind many runs that stopped with E206 or E208 now complete without a warning and are off. Of 32,000 random circuits,
  9,000 of them of that kind, 837 do so by more than 1e-5 of the largest current, 808 of that kind (842 with [ADR 0051](0051-a-long-search-takes-in-all-the-rounding.md)). That counts
  this decision together with ADR 0023, 0027 and 0038; most begin with this one. Counted by the voltages instead, 34 are off by more than
  1e-3 of the largest: 33 of that kind, by up to 2 %, 18 of them only in the row at t = 0, and the one circuit of
  ADR 0027 that does not start at a steady state. Join such nodes instead.
- Good: ungrounded systems whose arresters have a dead band and in which one pole alone has an insulation of 2e10 Ω or
  more start: the 5 of 5,000 passive circuits that ADR 0027 leaves stopping.
- Good: the 54 example and benchmark models give the same bytes and the same counts.
- Good: circuits without a weak set and without an island go through the same equations as before.
- Bad: with a weak set each dc solution costs about three solutions more with the same factors. The number
  of factorizations stays the same. The search for the sets sorts the connections of the dc part at every
  dc solution, also where it finds none. The start alone pays for it, not the steps.
- **An arrester with a dead band beside a very large insulation.** The 14 of the 18,000 started wrong without a warning, off by 4 to 65 % of
  the largest voltage; 12 of them stopped with E206 before, and 2 were wrong before. A segment is accepted up to 1e-12 of the largest
  voltage of its table beyond its ends, and the current of the insulation moves the solution by less than that. The rule is older than
  this decision; it came to act here when [ADR 0027](0027-constant-current-segments-in-the-dc-solution.md) took these elements into the
  dc solution. [ADR 0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md) (#446) starts 11 of the 14 right. The other
  3 have a dependent source, beside which it does nothing.
- **Limit: a negative conductance that nearly cancels the insulation.** Where 1e-6 of the insulation or less is
  left (tried down to 3e-14), beside insulations of 10 kΩ and 1 MΩ and cables of 1 mΩ, the run stops with E206. Before,
  it started wrong without a warning where 1e-9 or less was left of 10 kΩ (750 V where 0 V is right). From
  insulations of 100 MΩ on it starts right.
- Limit left in place: resistances of about 1e-9 Ω that split nodes can still end in the limit of the
  condition number at t = 0+ (ADR 0017), and ungrounded circuits without any capacitor can fail in the steps
  after a right start (#393).
- Limit left in place: a converter can have several steady states, and rounding on the way decides which one the
  iteration ends at. With two converters 12 to 16 % of the starts are at more than three times the voltage of
  the source, about the same share as before and as in the same circuit on gnd. Their number grows, because circuits
  that stopped start now: from 238 to 289 of 2,500, and from 475 to 783 of 5,000 in the independent check. Which circuits
  are among them changes: in each of two sets of 2,500, 3 went from an ordinary voltage to a high one, and 1 in all went
  back (#439).
- Limit left in place: the phasors of an ungrounded three-phase system are not refined at the first start. They are off
  by up to 2.9e-6 there. In a few circuits an error of the dc solution had cancelled part of that,
  and it shows now.

## Decided by and use of AI

The maintainer decided on 2026-12-25 to 2026-12-26, on the design and its independent review: to solve by
sums, to keep the refinement to where a sum is made, to take the dependent sources in islands (3.) into the
same change, and to merge it after #389. AI investigated the rounding, wrote the alternatives, the
change and its tests, and drafted this page; a separate AI session reviewed the design and measured it
with circuits and an exact solution of its own. The maintainer has not reviewed the wording of this page.
