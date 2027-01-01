# 0041. A comparator cuts the tips of its carriers by a width of 1e-7 of a step

Status: Accepted

## Context

A limiter often holds a modulation reference at the very end of its carrier (a modulation index
above 1, a third harmonic, a saturated controller). `reference > carrier` is then true all the
time but for the tip of the carrier, where the two are equal. The tip has no width, but the
solver looks there: `interpolated` previews the signals at the vertices of the carriers, and
both kinds of switching read them at a grid point that a tip falls on. The gate then switched
twice at one instant, or stayed off for the dead time that follows, or for a whole step with
`grid`. No warning told of it (#414). Rounding of the reference decided whether it happened.

It is common. In 1,200 ordinary PWM runs of 20 ms with `interpolated` (one to three phases, two
and three levels, `two_level_bridge`, steps of 0.5 to 10 µs, dead times of 0 to 5 µs) the limited
reference stayed at an end of its carrier in 722, and 634 of those had such switchings, among them
all with a sine reference above 1. The other 88 stayed at the end that the comparison does not
exclude. With `grid` 458 of 1,200 runs had them.

How much the currents changed depends on the load. Rms over the run, median and largest of the runs
that changed:

| circuit | dead time | switching | median | largest |
|---|---|---|---|---|
| contacts with a resistor alone | yes | `interpolated` | 4.2 % | 29 % |
| the same | yes | `grid` | 5.4 % | 30 % |
| the same | no | `grid` | 4.5 % | 92 % |
| `two_level_bridge` with a resistor and a coil in each phase | yes | `interpolated` | 0.8 % | 17 % |
| the same | yes | `grid` | 1.4 % | 20 % |
| leg with diodes, a resistor and a coil, sine reference above 1 | yes | both | 0.6 to 1.7 % | 9.5 % |
| the same | no | `grid` | 0.5 % | 3.7 % |

The 92 % is of a contact that hardly ever closes, so that a few false switchings are most of its
current. The leg is of an independent review; the range of its median is over the kinds of switching
and of dead time. With `grid` its current changed in 224 of 337 runs, and without a dead time not at
all with `interpolated`.

## Decision

A comparator sees every `triangle_wave` behind its inputs, as it is or through `gain` and `sum`
blocks, with its tips cut off by what the carrier covers in 5e-8 of `time_step_s` (`NO_WIDTH` is the
whole, 1e-7), with both kinds of switching and at grid points too. The signal of the
carrier itself is not cut. This holds in a loop of blocks too, where the output of the comparator goes
back to its own reference through a delay or a lag: such a loop is cut only at an input that does not
act at once, never at a `gain`, a `sum` or a `comparator`, so the carriers behind a comparator are
known before it.

With `interpolated`, a change that a timer counting from instants sees, or a gate, also counts at
a vertex only if it still holds 5e-8 of a step before or after it, in a circuit that is solved as a
whole and in one that is divided.

## Consequences

- Good: while the reference does not move, a pulse of 1e-7 of a step or longer keeps both edges to
  the last bit, because the cut lies between them; a shorter one at a vertex is gone. Where the
  reference moves with s times the slope of the carrier the limit is 1e-7 / (1 - s²) of a step:
  1.3e-7 for one half, 5.3e-7 for 0.9. The runs above have no false switching left, on grid points
  too.
- Good: rounding of the reference no longer decides: the cut is 1e-7 · f · h of the height
  of the carrier (1e-9 of it for 100 steps per period), far above 1e-16. The time of
  a vertex is rounded too: by less than the cut up to some 1e8 steps.
- Good: a comparison that is not within the cut of its carrier is computed as before, bit for bit.
- Bad: results with `"switching": "grid"` and with timers that count from grid points change too,
  where a tip falls on a grid point.
- Bad: a comparator that is meant to find the peak of a carrier, with a level closer to it than
  the cut, no longer gives a 1 at the grid point of the peak. A level 1e-6 of the height below the
  peak still does with 10 steps per period or more.
- Bad: a loop of blocks that settled only because of a false switching can stop with E250: 32 of 2,400
  runs of an independent check, each at the time where the same circuit with wider limits, which has no
  false switching, stops too. 20 others that stopped now complete.
- Not covered at grid points: a carrier made another way (`expression`, `piecewise_linear`,
  `time_series`, a DLL) or multiplied by a signal, and a comparison within an `expression`.
- Not covered: a carrier made as the sum or difference of others whose top is flat (two of them 90°
  apart), with a reference at exactly that height. The two are equal for a time that has a width, and
  rounding decides.
- Rejected: the shortest part of a step, 1e-6, as the width. A gate pulse between the two is taken
  today as two switchings at one instant, and there is no need to change that.
- Rejected: only the check before and after a vertex. It leaves the tips on grid points.
- Rejected: to cut the carrier signal itself. It is simpler, but a carrier that drives an element
  or is written to the results must have its exact value
  (`a_signal_read_by_an_element_acts_over_the_next_step`).
- Rejected: to hold the output of a comparator while its inputs are equal. Rounding decides then.

## Decided by and use of AI

The maintainer decided on 2026-12-26, after an independent review of the design, including that
results with `grid` change and that a comparator no longer finds the very peak of a carrier. The
check before and after a vertex in a divided circuit came from that review. On the same day the
maintainer agreed to add the comparators in loops of blocks, which an independent check of the change
had found left out: 99 of its 185 runs with a reference above 1 and the gate fed back to it kept false
switchings, with currents off by 4.5 % (median) and up to 24 %. AI carried out the
investigation, the prototype, the measurements and the implementation, and drafted this page;
another AI session reviewed the design. The maintainer has not reviewed the wording of this page.
