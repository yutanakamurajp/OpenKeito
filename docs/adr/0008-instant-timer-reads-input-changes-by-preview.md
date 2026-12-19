# 0008. A timer that counts from instants takes the instant at which its input changes, found by preview

Status: Accepted

## Context

`timer.count_from` "instant" (format 0.16) started the delay at an instant within a step only
when the solver switched an element there on a previewed gate (`Block::accept`, called where the
element switches). The dead time of a `two_level_bridge` relies on it: the turn-off of one switch
of a leg is such an instant, and the turn-on of the other comes `dead_time_s` later (to 1e-17 s in
`examples/two_level_bridge.json` at steps of 0.1 to 10 µs). When the input of the timer changed
and no element switched at that instant, the delay counted from the next grid point and the
output came up to one step late. With h = 5 µs and d = 2 µs this was measured as an error of up
to 4.7 to 5.0 µs for pulses shorter than the dead time (modulation index 0.995, which the bridge
itself meets), a lower gate offset by the user, a chain of two timers, and an off-delay timer that
alone holds a switch.

## Decision

With switching "interpolated", the search for the end of a part also finds the instant within a
step at which the input of a timer with `count_from` "instant" changes, by the same bisection of
the preview that finds the instant of a gate, and gives it to the timers that count from instants
alone (`take_instant`), without ending a part there. An input that changes at the instant at which
an element switches is taken, as before, when the element switches. A part that a zero crossing
cuts short gives back the instants taken after the crossing (`rewind`), and the search from the
crossing finds them again. The meaning of "instant" widens without a new format version, and the
default stays "grid". Warning W273 points at a delay shorter than ten steps that still counts from
grid points although its input changes within steps, and at a dead time that switching "grid"
rounds up to whole steps.

## Consequences

- Good: the delay of such a timer is `delay_s` from the change of its input for every input that
  moves within a step (carriers, sources of time and the blocks without a state between them,
  other timers, latches), to 1e-17 s in the four cases above, and to the rounding of the instants
  to the shortest part of a step (1e-6 h, up to 5 % of h for an ill-conditioned matrix) in any
  case. The examples and benchmark models give the same files to the last bit, and the counts of
  factorizations and solves do not change.
- Bad: one more preview per search for the end of a part in models with such timers, and 40 more
  when an input changes where nothing switches; the results of models whose instant timers met
  these cases change (by up to one step of the delay), without a format version to keep the old
  ones. Steps with such timers are still solved over the whole circuit ("a latch").
- Open questions: a pulse of the input that begins and ends within one part is seen only where
  the preview looks (end of the part, vertices of carriers and timers), as for gates. Inputs that
  change only at grid points (measured quantities, dynamic blocks, controllers) count from grid
  points, which is exact for them. Solving such steps part by part would need the instants of the
  timers ordered across the parts.

## Decided by and use of AI

Decided by the maintainer on 2026-12-19, after a study of the cases, a prototype and its
comparison on the examples and benchmark models. AI carried out the study and the prototype,
implemented the decision and drafted this page; the maintainer reviewed it.
