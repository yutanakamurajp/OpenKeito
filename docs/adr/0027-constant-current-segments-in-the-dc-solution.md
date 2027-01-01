# 0027. The dc solution takes elements with a segment of constant current, and follows a path where the iteration does not end

Status: Accepted, changed by [0060](0060-measure-a-point-of-the-dc-path-by-its-own-circuit.md) (the width of a point of the path)

## Context

A `nonlinear_resistor` whose table has a segment of constant current (a limiter, a dead band)
does not hold its nodes there, so it does not count as a connection in the check of floating
nodes. The dc part of the steady state was chosen with the same rule and left the element out:
the run could start far from the steady state, at times without a warning (#358). Taking it in
raises two questions. In that segment the element is an open circuit, so nodes that only
capacitors join besides are an island whose voltage its equations do not give. And the elements,
which all move in the same pass, can go round the same segments for ever.

## Decision

The element is on the dc part; the voltage of an island follows the direct current into it to the
nearest end of a segment of constant current, after all islands have been judged on the same
solution; and where the iteration does not settle, the solution is followed breakpoint by
breakpoint (Katzenelson 1965), remembering the breakpoints crossed until the point moves. From
there on every solution is refined, and where no nonlinear resistor gives a path, the iteration goes
on for 50 more solutions (#387). Where the iteration starts again with conducting diodes, the
nonlinear resistors start from the segment of 0 V, and, where that does not settle, once more from the
segments in which the first start left them. Where all this ends with E206, the dc solution is tried
again from the same states: with the searches of the nonlinear resistors kept as the first start left
them, and then along the path at once, with conducting diodes and the converters at their rated voltage.

## Consequences

- Good: such circuits start at a steady state. The page
  [numerical-method.md](../numerical-method.md#the-dc-part) and
  `crates/openkeito-core/tests/dc_constant_current.rs` describe and check it.
- Good: E206 names the elements that cannot carry the current. All islands are judged before an
  element moves, because only then "none has an end in that direction" means that there is no
  steady state; judged one after the other, a circuit with two islands stopped although it has one.
- Good: the path begins only where the run would have stopped, so a start that was found without
  it does not change. (The second start changes those found with conducting diodes, by rounding, or to
  the other of two operating points of a converter.) Circuits without a segment of constant current can complete that stopped
  with E206 before.
- [ADR 0015](0015-search-the-segments-together-where-the-iteration-does-not-end.md) did not choose the path for a stage, because its number of
  solutions grows with the number of segments. The dc solution is made once for a run and not in
  every step, and an island in a segment of constant current has no slope from which the
  search of that page could take a step.
- Remembering only the last breakpoint was not enough: two elements, each at a breakpoint, crossed
  theirs in turn for ever, in passive circuits too. All breakpoints crossed at the point are
  remembered. That this ends is not proven, so three solutions for each segment are the limit.
- An element counts as at its breakpoint within 1e-9 of the largest voltage. A stage allows a
  doubtful element only the rounding of its two terminal voltages (#324). The path cannot take
  that narrower width: its two solutions belong to different segments of other elements, and
  the errors of both, which weakly held nodes enlarge, come in. One circuit at 158 V needed 4e-9 V.
  What it costs is a current off by up to that width times the change of the slope; the
  262 random circuits that arrived by the path, up to 1 MV, were off by 2.5e-6 A at most (7e-8 of
  the largest current of that circuit, at 694 kV).
- Moving an element with `set_segment` forgets its range and whether it was in doubt (#324). That
  is meant: the doubt belongs to segments that the element has left, and where rounding contradicts
  it again the element finds the doubt again. It costs solutions and does not change the answer.
  On the path these elements do not judge themselves, so no doubt arises there.
- Good: the path also settles the dc initializations that
  [ADR 0023](0023-search-again-where-the-segment-of-an-element-is-in-doubt.md) made stop with E206
  beside nearly ideal diodes (4 of 400 circuits) and where only large resistances hold a node (2 of
  1,000). All six start at their steady state.
- Bad: large tables take many solutions, up to 1.42 for a segment in the circuits tried.
- Good: the refinement ends what rounding kept going. With solutions that were not refined, an
  ungrounded dc system stopped with E206 when its rated voltage was on breakpoints of the arresters
  (#387), and so did a diode without a load, which is judged only where the path arrives: 176 of 4,100
  random supplies without a nonlinear resistor and 63 of 3,100 with an arrester. None of them stops
  now, but that a diode can never go back and forth is not proven.
- Not chosen: allowing a diode the reverse current that the rounding of its terminal voltages makes.
  It left some of these stops, and it changed starts that had been found without it.
- Not chosen: a wider path. With 1000 times the width one of three circuits still stopped.
- Bad: passive circuits can still stop. The independent review found 5 of 5,000 with a steady state
  and singular equations (an insulation of 2e10 ohm or more at one pole beside cables of mΩ). They did
  not start before either; an insulation of 1e10 ohm lets them start. With
  [ADR 0043](0043-solve-weakly-held-nodes-by-sums-in-the-dc-solution.md) all 5 start.
- Bad: so a passive circuit that started right can stop, too: 1 of 7,200 random ones, and 8 of 3,202 in
  which very small resistances (1e-9 ohm to 1e-5 ohm) split some nodes. Before, the element was not in the
  equations, and they were regular without it.
- Good: circuits of ordinary values with a converter behind a diode start as they did before the element
  was in the equations, with few exceptions: of 95,100 random circuits 2 stop that had started right
  (114 with the segments kept alone), and 2 that had started within 1e-3.
- Good: the other attempts change no start that is found without them, since they begin only where the
  run would stop, and each begins from the same states of the elements.
- Bad: they cost solutions wherever the first attempt fails, whether or not another one settles. Where every
  attempt goes to its limit the factorizations about doubled (203 nodes, 60,000 segments: 180,151 to 360,351).
  Where the first ends at once the ratio is larger: 3 to 54 in one circuit made for it, 3 to 105 with a feeder
  of 300 nodes beside it; of 3,928 random circuits that stopped (of 38,400), 12 took more than three times
  as many. Seven of 52 feeders of 300 and 600 nodes with a steady state start only by these attempts, after about
  18,000 to 36,000 factorizations. These are counts of 2026-12-26 on synthetic circuits, not a bound.
- Bad: a converter with two diodes in opposite directions at its dc node often stops, as before this
  decision and also without a nonlinear resistor.
- Bad: with two steady states the run can start at the lower one, which may be unstable, without a warning.
- Not chosen: only the segment of 0 V at the second start. A limiter draws far too much there, and 3 of the
  circuits that started with the segments kept stopped.
- Not chosen: an electrolyzer stack that starts again from 0 A. It gained nothing, and 2 of 1,200 circuits
  stopped that started before.
- Bad: the potential of an ungrounded dc system can be wrong without a warning beside resistances of
  1 mΩ or less and insulations above 1 Gohm. That is older than this decision, but where the element
  was left out, its current moved the waveforms and gave W220 (17 of 8,000 circuits with such values).
  [ADR 0043](0043-solve-weakly-held-nodes-by-sums-in-the-dc-solution.md) has mended it since.
- Bad: with dependent sources a circuit that started before can stop with E206 (2 of 34 in one
  set of random circuits, 1 of 43 in another), where the equations are singular on the way or the
  operating points do not settle. `"initialization": "none"` runs it from its initial values.
- Bad: the run can start, without a warning, at voltages that are not a steady state. One of 2,000 circuits made with segments of constant
  current and dependent sources does: a node with a capacitor starts at -0.328 V where +0.328 V is steady, 2.6e-4 A is left
  in it, and the run arrives at the right value after some seconds. It stopped with E206 before. The width of 1e-9 within which an
  element on the path counts as at its breakpoint is the suspected cause; that has not been confirmed.
- Bad: components behind such an element are now on the dc part, and one without a dc model is E184.
- Bad: where a range of voltages is steady, the start is one of them and not always the one that a
  run from rest arrives at. It can be another one than before (41 of the 483 circuits of the review
  that started at a steady state before and after), and it can change with the order and the
  directions of the components (2 of 120 networks of limiters). Of the 41, 18 could be compared
  with a rise of the sources from 0: none arrived only at the former state, 6 only at the new one,
  2 at both and 10 at neither. A user chooses the start with resistances that leave one voltage, or
  with `"initialization": "none"` and initial values.

## Decided by and use of AI

The maintainer decided on 2026-12-24, after two independent reviews of the design: to take in
the search along the path; that circuits without a segment of constant current may complete
where they stopped; that E184 and, with dependent sources, E206 may newly stop a run; and to
merge this after the correction of #324. On 2026-12-25, after a design of its own and its
review, the maintainer decided to add the refinement and the 50 more solutions (#387). On
2026-12-26 an independent check of the merged branch, by another AI session, found the circuits with
a converter that stopped; the start from the segment of 0 V and the third start were added for them. A
second check found circuits that still stopped, and the other attempts were added, so that nothing that
starts is lost. AI
carried out the investigation, the prototype and the implementation, and drafted this page;
another AI session reviewed the design. The maintainer has not reviewed the wording of this
page.
