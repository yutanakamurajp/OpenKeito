# 0016. States that the next part contradicts from its start are settled again with the sources at the instant

Status: Accepted

## Context

After an action, the states of diodes, thyristors and gaps are settled with a trial step of
backward Euler whose sources are those at its end, up to half a step later
([numerical-method.md](../numerical-method.md#diode-states)). Where a voltage reverses in
between, the states are those of the later time. With `"switching": "interpolated"` the part
that follows is then contradicted from its start and discarded, its action corrects the
state, and the settling brought the wrong state back, up to the limit of instants in a step
(W270). A thyristor so conducted without its gate, and a gap could take the wrong direction
and conduct through the voltage zero (#318).

The look ahead cannot be dropped: at a zero crossing the voltage or the current is zero and
only what follows decides. With the sources at the instant itself, six existing tests fail,
and the runs with W270 rise from 336 to 1242 of 2766 random circuits (trapezoidal rule,
10 µs).

The repeated actions also hid a weakness: each of them was followed by damped half steps.
Without them, an instant without an action later in the same step (a corner of a source
waveform, or a change of a gate that changes no state) is followed by the regular stages.
At a corner the current of a capacitance or the voltage of an inductance jumps.
Beside a time constant far shorter than the step the trapezoidal rule then rings, and 2S-DIRK
overshoots by up to 21 % of what is left to settle.

## Decision

With `"switching": "interpolated"`, the first settling at an instant keeps the sources at the
end of the trial step, and when a part is discarded from its very start:

1. The settling that follows takes the sources at the instant itself, with the same matrix.
2. An element that the start of the part contradicted keeps its new state until time moves on.
3. A gap that sparks over there takes its direction from a solution at the instant.
4. After an instant without an action later in that step, the rest of the step is taken with
   backward-Euler half steps, and under the trapezoidal rule also the whole next step. The
   lengths of all such stretches are in one place (`Damping` in `sim/stages.rs`).

`grid` and the solution at t = 0 do not change.

## Consequences

- Good: the thyristors of #318 stay blocked under both methods, with 10 µs and 5 µs, and its
  gap clears at the voltage zero (trapezoidal rule, 10 µs), undivided and divided (tests in
  `crates/openkeito-core/tests/switching.rs`).
  The examples and benchmark models as they are give the same bytes.
- Measured at 10 µs on random circuits that were not used to choose the rule. The counts are
  those of these circuits, which were built for the weak points; other circuits give others,
  and 2S-DIRK has newly wrong runs too.

  | Circuits | Method | Runs | Newly wrong | Newly right | Still wrong | Newly wrong without 4 |
  | --- | --- | --- | --- | --- | --- | --- |
  | Seven kinds, closed form for the end of the run | 2S-DIRK | 7000 | 0 | 57 | 40 | 3 |
  | | trapezoidal | 7000 | 0 | 225 | 1056 | 1113 |
  | Seven other kinds, closed form | 2S-DIRK | 1400 | 0 | 12 | 1 | 0 |
  | | trapezoidal | 1400 | 0 | 13 | 53 | 146 |
  | A thyristor beside a capacitance | 2S-DIRK | 2467 | 0 | 0 | 0 | 0 |
  | | trapezoidal | 2467 | 0 | 582 | 449 | 951 |
  | A gap that must not spark over | 2S-DIRK | 2000 | 4 | 277 | 213 | 44 |
  | | trapezoidal | 2000 | 0 | 152 | 318 | 799 |
  | Five general sets against 0.1 µs | 2S-DIRK | 4695 | 1 | 33 | 1351 | 1 |
  | | trapezoidal | 4695 | 1 | 67 | 1776 | 10 |
  | With machines and nonlinear elements, against a fine step | 2S-DIRK | 956 | 1 | 11 | 385 | 0 |
  | | trapezoidal | 956 | 0 | 13 | 488 | 0 |

  In the last two sets a run is wrong when it is more than 2 % off or conducts at other times
  by more than 5 µs.
- Bad: a run without W270 is not a right run. In the five general sets W270 went from 608 to
  11 runs, and 150 of the runs that lost it are still wrong by the same measure. In the
  circuits of an independent review, with a larger share of runs too coarse for their step,
  it was 3242 of 4108. The share says more about the circuits than about the change. No other
  notice was found that tells such runs apart. The number of repeated settlings, and a
  comparison of the states with the solution at the instant, separate right from wrong runs
  poorly (42 % wrong with a repeated settling against 26 % without, 2S-DIRK). Only a gap that
  did not spark over although that solution is beyond its sparkover voltage is a useful sign,
  of the missed sparkover below and not of this change.
- Bad: 2 can keep a state that the solution at the instant contradicts. A gap opened at a
  false zero within the shortest part stays open above its sparkover voltage. Releasing such
  an element once brought W270 back (24 to 149 runs in an independent review).
- Bad: 4 also damps what has nothing to do with the switching. The amplitude of a lossless
  5 kHz resonance in the same matrix, 10 µs, against the closed form:

  | Times 4 applies | Method | Before | Without 4 | With 4 | With the next step too |
  | --- | --- | --- | --- | --- | --- |
  | 1 | 2S-DIRK | −0.32 % | −0.34 % | −0.78 % | −3.17 % |
  | 10 | 2S-DIRK | −0.30 % | −0.53 % | −4.8 % | −25 % |
  | 1 | trapezoidal | −1.6 % | −0.2 % | −2.9 % | −2.9 % |
  | 10 | trapezoidal | −14.5 % | −2.0 % | −25 % | −25 % |

  The order of convergence stays 2.
- Bad: under 2S-DIRK the step after the half steps can overshoot. The 4 newly wrong gaps above
  spark over there: the voltage settles to 800 V, the sparkover voltage is 2.8 to 4.9 % above
  it, and the overshoot is larger. At half the step they do not. Damping the next step under
  2S-DIRK as well removes them, for the loss in the last column; the trapezoidal rule needs
  it, because it does not damp a fast mode at all.
- Not solved, and without a warning: a thyristor that closes up to 1/α before the zero of its
  voltage, because the first stage finds the voltage forward too; a gap whose voltage is
  beyond its sparkover voltage only at the action.
- Open question: half steps after every corner would end the ringing of the trapezoidal rule
  elsewhere (a thyristor cut at a false zero after such a corner is then kept open by 2),
  but they change steps that have nothing to do with #318 and lower the accuracy of circuits
  that are not stiff.

## Decided by and use of AI

The maintainer decided on 2026-12-24, after two independent reviews of the design: to
implement 1 to 4; to keep the half steps under 2S-DIRK to the rest of the step, with the rare
sparkovers above; and to widen the tolerance of the instants in the test
`diodes_in_one_part_switch_as_in_the_undivided_circuit` from 1e-9 s to 3e-9 s, because
rounding and the length of the shortest part move them by up to 2.0e-9 s. AI carried out the
investigation, the prototypes, the measurements and the implementation, and drafted this
page; another AI session reviewed the design. The maintainer has not reviewed the wording of
this page.
