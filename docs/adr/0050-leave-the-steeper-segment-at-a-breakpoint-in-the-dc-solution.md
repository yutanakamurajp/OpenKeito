# 0050. The dc solution leaves the steeper segment at a breakpoint before it accepts it

Status: Accepted, changed by [0061](0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md) (points 5 to 7, #448 and #452; W229 beside a dependent source)

## Context

A piecewise-linear element stays in its segment while its voltage is at most 1e-12 of the largest voltage of its
table beyond the end (at most the rounding of the voltage since [ADR 0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md); "at an
end" below still is this allowance). The allowance is needed: rounding puts the voltage of an element that is at a breakpoint on
either side of it. In the dc solution it also accepted wrong segments (#446). An arrester with a dead band from a
pole to gnd, beside a very large insulation, started at the end of its dead band without a warning, although the
steady state lay well inside it.

With the line of a segment the voltage misses its end by the current that is wrong divided by the conductance of the
segment. In the steep segment of an arrester 3 pA of an insulation are 1e-11 V. How far the steady state lies on
the other side does not show.

## Decision

1. Only one side of a breakpoint deceives, on a condition. Let G be the conductance of the circuit that the element
   sees while the others are held in their segments, and g_s and g_f those of its steeper and its flatter segment. The two solutions miss the breakpoint by d_s
   and d_f with (G + g_s) d_s = (G + g_f) d_f. **Where G + g_f is above 0**, they lie on the same side of it, and d_f is
   the larger. So where the solution with the flatter line is within the allowance, that with the steeper one is too, and
   the flatter one shows on which side the steady state lies. The steeper one stays at the breakpoint wherever that is.
2. Where all elements agree with a dc solution, each one that is at an end of its segment with a flatter one beside it is
   put into the flatter one, and the dc solution goes on from there. One element at a time.
3. The element is at its breakpoint, and the next one is tried, where the first solution takes it back over the
   breakpoint while the others have kept their segments. So it is where G + g_f is not above 0: the voltage of the branch from 1 A
   into it, with the same factors, tells the sign. A converter that draws power P at V is a conductance of -P/V² and can
   make it negative. This guards the move of one element on that condition, and no more: it says nothing of several that
   would have to move together, nor whether the circuit is stable afterwards.

   Where the flatter segment is a dead band and leaves nodes that only capacitors join to the rest (an ungrounded system
   without an insulation), G + g_f is 0. The 1 A would then have to go into these nodes, and the equations have no place for it:
   one of them is that of the charge, Σ C (v − v_other) = 0. So the sign is not asked there. The capacitors are the limit of conductances ε C
   for ε to 0: ε ΣC is above 0 for every ε, 1. holds, and the voltage of the charge 0 is that limit. It is also where
   the circuit arrives from rest if no arrester conducts on the way, and the start that
   [model.md](../model.md#steady-state-initialization) gives a part that only capacitors hold. The move of this one element alone cannot make a
   stable circuit unstable (others can move on the way to the solution, see the limits below): let K be the symmetric matrix of the conductances (converters included) of these nodes, v_a the voltage
   of the one at the element, and w the voltages relative to it. K gives nothing for equal voltages, so with the steeper segment
   the quadratic form is wᵀK w + g_s v_a² (v_a relative to the other end of the element), and it is positive
   exactly where wᵀK w is.
4. Where the way from there finds no solution, the solution of before stays. So the dc solution does not stop where it
   did not stop before.
5. "At an end" is within the allowance on both sides of it. Where the wrong current is smaller still, the voltage rounds
   to the breakpoint itself, and its side says nothing.
6. It is judged by a refined solution. Without an inductor and without sums (ADR 0043) the dc solution is not refined,
   and its error can be above the allowance: the element then seems to be inside its steep segment. The solution
   itself stays as it is where nothing moves.
7. An element that has left a breakpoint so and comes back later is not tried there again, and a start makes 50 tries at
   most. This is what ends it. After an element has left, the next one in the order of the elements has its turn, and those that came back
   are tried again last: the move can have changed what they see. W227 names the first of those that are left over, and how many
   more there can be.
8. Nothing is tried where a dependent source is on the dc part. The sign of 3. is that of a dc voltage at one element. A
   circuit with such a source can pass it and still be unstable, and can amplify what the move changes.

## Alternatives not taken

Wrong starts and new stops, with a first form of this decision (without 3.'s sign, 6. and 8.). The first two sets were not made for
this fault: 18,000 circuits of the independent check of #433 and 10,002 of the same generator with new seeds.
The third was made for it: 6,000 floating systems with arresters at most nodes, 1e-3 to 1e7 times as steep, and
insulations of 1e6 to 1e17 ohm.

| | 18,000 | 10,002 | 6,000 made for it |
|---|---:|---:|---:|
| before | 14 | 13 | 50 |
| the first form | 0 | 0 | 8, and 2 more stop |
| no allowance | 0 | 0 | 10, and 27 more stop |
| only an element outside its segment, on whichever side | 1 | 1 | 12, and 1 more stops |
| all such elements at once | 0 | 0 | 17, and 2 more stop |

- **No allowance.** Elements at their breakpoints go back and forth, and the start stops with E206. It does not
  help either where the voltage rounds to the breakpoint.
- **An allowance for the current instead of the voltage.** What the wrong current does depends on the resistance
  that the element sees. 3 pA are nothing beside a cable and everything beside an insulation of 1e12 ohm. No
  fixed current is right for both.
- **Check the balance of the currents.** The balance is that of a set of nodes and not of one, and its error is the
  same 3 pA; what it does to the voltage takes a solution with the other segment to tell.
- **Only a warning.** It takes the same solution to know whether to warn. W227 is for those that the limit leaves without one.
- **The same rule in each element, for the dc solution and the steps.** It corrects the steps too, but it has
  no first solution to go back to: 65 of 3,000 circuits made for this fault that had started stopped.
- **Try beside dependent sources too, with the sign of 3. alone.** Without 3. and 8. the first form took 31 of 3,000 circuits in which a
  dependent source cancels the insulation from a right start to a wrong one, and 186 to a steady state that is not stable.
  With 3. alone none of these and none of 7,667 others got worse. In 29,000 new circuits (all four kinds of dependent source; in
  four of five there are two or more of them and two or more arresters at a breakpoint) some did. Of 4,499 wrong starts
  1,327 became right and 17 nearly so, and no right one became wrong. But 2 right starts went from segments with which the circuit is stable
  to segments with which it is not, and in 18 the error grew from below 1e-6 to between 1e-6 and 8.2e-5: a dependent source amplified the
  1e-10 V by which an arrester had left its breakpoint. In long runs the 2 went back to the breakpoint, 4e-8 V away. The rule was
  to take nothing that makes a right start worse, so 8. stays. Leaving it out would need a look at the stability of the whole circuit and a bound
  for what the sources amplify.
- **Ask for the sign with only capacitors too.** The answer was that of the row that the charge takes, and that row follows the
  order of the components: the circuit of #446 without its insulation started at 4.655 V in 128 of 200 orders and at the end of the
  dead band, -3.011 V, in 72.
- **Begin again with the first element after each move.** 7 arresters that are at their breakpoints, written before 7 that are not,
  then take all 50 tries, and one start stays wrong. In turn it takes 21.
- **Try systems that do not touch at the same time.** It would make the limit one for each system. One that comes back
  would have to be told from the others in the same solution. It is not needed for the cases seen.

## Consequences

- Good: the circuits of #446 start right with insulations up to 1e20 ohm, also with arresters up to 1e7 times as steep, and also
  those that started right before ADR 0027 (with 10 kA in 2.76 V beyond the dead band they went wrong from 4.0e7 ohm on; up to v0.39.2
  they were right up to 1.75e8 ohm).
- Good: in 67,002 random circuits no dc solution that was right is wrong now, and none that was a stable steady state (looked at with converters and dependent sources) is one that is
  not stable. (Circuits made for that are a limit, below.) Wrong starts (off by more than 1e-3 of the largest voltage), before and after. In the last five sets the dc solution itself is
  judged:

  | | circuits | before | after |
  |---|---:|---:|---:|
  | independent check of #433 | 18,000 | 14 | 3, beside a dependent source |
  | the same generator, new seeds | 10,002 | 13 | 1, beside a dependent source |
  | converters, stacks and machines, as made for ADR 0027 | 5,000 | 0 | 0, the same output |
  | made for this fault | 6,000 | 50 | 8 |
  | independent review: floating systems, a capacitor at each node or at some | 8,000 | 657 | 13 |
  | the same: the steady state on a breakpoint, or slopes that differ little | 4,000 | 1 | 0 |
  | the same: with converters | 5,000 | 5 | 1 |
  | the same: with dependent sources that make a negative conductance | 6,000 | 888 | 888 |
  | dependent sources of all four kinds, often two or more, beside two or more arresters at a breakpoint | 5,000 | 783 | 783, the same output |

  They were made to be difficult, and say nothing of how often this occurs in models of practice.
- Good: no example or benchmark model changes, nor its counts.
- Good: each try gives its matrix and factors back before the next one, so the memory stays that of before: 36.5 and 37.7 MB for 1,000
  systems with an arrester each.
- Bad: a try takes one factorization where the element comes back or the others stay. Where they move it is a dc solution
  of its own: 65 factorizations in the worst case seen. With 50 arresters at their breakpoints in a grid of 1,000 nodes the
  dc solution takes 53 factorizations in place of 2. The start alone pays for it, not the steps.
- Added on 2026-12-28: the tries share what the states of the elements do not change, the loops of inductors, the connected sets and the unknowns at
  rest. They share the column order of the sparse factorization only while the entries have the same places in the same sequence. Their number alone
  does not tell: with it, the output of 1 of 73 circuits made for this differs. Where the element comes back, the solution for a unit
  current, which gives the sign of 3., is left out, as nothing reads it. The rows, the warnings and the factorizations are the same; `solver.solves`
  in the summary is lower: 362 in place of 418 with 50 arresters in a grid of 10,000 nodes, 278 in place of 422 in one of 1,000. The lower
  count is part of this change; no row, warning or factorization depends on it.
- **Limit: 50 tries, not 50 elements.** The elements after them keep their segments, and W227 says so: of 1,000 such systems side by side 950
  start wrong, as they did before. It names one of them. An element that is at its breakpoint takes a try too, and another one
  where others have moved since (3 at most were seen, in 5 of 4,349 random circuits): of 30 systems, each with one more arrester that is exactly at its breakpoint, 25 start right. W227 also comes where those left over
  are right, as nobody has looked: with 51 loads whose table has its knee at the voltage of the ideal bus that feeds them it comes at every start. Its hint tells the two
  apart. With smaller resistances to gnd it goes, and the start is right; how small is in inverse
  proportion to the slope: 60 systems with 1 A in 5 V needed 1e11 ohm, with 1 kA 1e8 and with 1 MA 1e5.
- Good: the circuit of #446 without its insulation starts where the charge of its capacitors is 0, in each of 200 orders of the components.
  Of 4,000 random circuits with parts that only capacitors hold, 369 started elsewhere before and 11 now. In 6 orders of
  the components 64 of them had starts more than 1e-3 apart before, and 2 now.
- **Limit: beside a dependent source** the start is as before, right or wrong, without a warning (the 3 and the 1 above, and the last two rows).
- **Limit: elements that hold each other.** Two or three arresters can stand at the ends of their steep segments together. Where one
  leaves, the others move, and the way leads back to where it began. It is not tried there again, and the wrong start stays, without a
  warning. 2 of the 8 above are of this kind.
- **Limit: the order of the components.** An element that leaves while another one is still wrong can come back for that reason, and it is not tried
  again when the other has left. Which of them leaves first is a matter of the order. This occurs with an insulation too: a
  circuit with 1.5e14 to 6e16 ohm to gnd starts wrong in 5 of 12 orders. In 13,500 further random circuits, each in 7 orders,
  the starts of 13 are more than 1e-3 of the largest voltage apart, and of 35 before this change.
- **Limit: the stability of the whole circuit.** The sign of 3. is looked at for the element that is put into the flatter segment, and not for those that
  move on the way from there. In 6,000 circuits made for this (two floating systems that arresters join, each with a converter that
  only arresters hold), 6 that started right in segments with which the circuit is stable now start at the same
  voltages, within 1e-6 of the largest, in segments with which it is not. 3 went from a wrong start to the right voltages in such segments, 773 from a wrong
  start to a right and stable one, and 4,418 stayed right and stable. In runs of 0.5 s the 6 move away from their start as far as before the change.
  None of the 67,002 and of the 13,500 random circuits does this.
- **Limit: another rounding** (#448). 1 of the 8 is wrong because the right-hand side adds the intercept of a very steep segment (1.2e6 A) to
  one of 0.2 A, and loses 7e-11 A. That moves the voltage by more than the allowance, and the refinement does not see it.
- **Limit: an element that rounding puts farther from its breakpoint than the allowance.** It does not seem to be at the end of its segment, so it is not
  tried, and there is no warning: 6 of the 13,500. The segment need not be steep: it occurs from 3e-3 S on. In one of them the voltage is 6e-7 V from the breakpoint,
  and the allowance is 4e-9 V.
- **Limit: t = 0+ and the steps keep the rule as it was** (#447). Where no capacitance holds the node, an arrester can stay at the end of
  its dead band there. The other 5 of the 8 are of this kind and have W220. For the same reason a start whose dc solution is right now can stop at t = 0+: 2 of
  the 6,000, and 53 of the 4,000 with a capacitor at some of the nodes, of which 51 had started wrong and 2 with a small error. With a
  capacitor at every node none did. A start that was right can stop there too: 1 of the 2, and a circuit with a source of 9e11 V, whose rounding puts an arrester
  1.3e-10 V to the flatter side of its breakpoint, while the exact solution is 7e-19 V to the steeper one. With 1 pF at the nodes both run.

## Decided by and use of AI

The maintainer decided on 2026-12-27, after the independent checks named below, to take the change and to write two limits that remain
into the documents: that a few circuits made for it go, at the same voltages, from segments with which they are stable to segments with which they are not
(6 of 6,000), and that a few circuits with nodes that no capacitance holds stop newly at t = 0+ (53 of the 4,000, 2 of the 6,000 made for this fault,
and one more). The condition is that the checks on Windows, the comparison with the reference examples and the measurement of the speed
pass; they were not done yet when this was written. AI found the cause, wrote the alternatives, the change and its tests, and drafted this page. A separate AI session reviewed
the first form with circuits and an exact solution of its own; the condition on the sign, the refinement and the limits come from that review.
The same session then checked the second form, and wrote the rule for parts that only capacitors hold, the order of the tries and the hint of W227.
Another AI session checked that form with circuits and an exact solution of its own; the limits on the order, the stability of the whole
circuit and the rounding beyond the allowance come from it.
The maintainer has not reviewed the wording of this page.
