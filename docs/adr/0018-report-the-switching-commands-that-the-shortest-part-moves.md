# 0018. A run reports the switching commands that the shortest part of a step moves

Status: Accepted

Changed by [ADR 0034](0034-switching-commands-act-at-their-own-times.md) (2026-12-25): commands
are no longer moved. W276 and `moved_instants` stay, and tell of the commands beside a part of a
step that had to be solved with the matrix of a longer one, without the limit of 1e-3.

## Context

With `"switching": "interpolated"` an ill-conditioned matrix widens the shortest part of a
step from 1e-6 up to 5 % of it, and an instant closer than that to a grid point, or to the
instant before it, is moved there
([numerical-method.md](../numerical-method.md#switching-instants-within-a-step)). The run
said nothing. In issue #329 a switch in series with 1e-6 ohm closes 0.03 of a step before a
grid point and opens 0.03 after it: both times are moved there, it never closes, and the
capacitor behind it stays at 0 V instead of 100 V, without an event or a warning.

## Decision

While the shortest part is widened, the run notes the commands (times of the model, gate
signals) that it takes, and reports them in the warning W276 and in `moved_instants` of the
summary. The solution does not change. The limits:

- **1e-3 of a step** for a command that is moved: 1000 times the shift that every run
  accepts, and a fiftieth of the largest one. The error grows in proportion to the shift.
- **None for a state that vanished** because two commands of one component fell on one
  instant: its effect does not shrink with the shift.
- **10 names**; the counts cover all components. The memory is bounded by the number of
  elements, not of instants.

A command after which a contact waits for a zero (`open_at_current_zero`, the default, or
`close_at_voltage_zero`) is compared like any other, although nothing acts at it: moved past
the zero, the contact acts half a period late (5 ms becomes 15 ms at 50 Hz). The zero
crossings themselves have no command and are not counted.

What the commands of one time do in one component counts once, under its name in the model: a
tap change acts in five elements of a transformer, a breaker in three phases. The block is
not part of `solver`, whose counts are recorded for every model, and is absent when empty.

## Consequences

- The commands are still moved: placing them exactly stays open in #329.
- A gate pulse within a step and shorter than the shortest part is taken at one instant again
  and again up to the limit of instants (W270); it counts once.
- Of two values of a schedule (a resistance, a tap) that fall on one instant, only the shift
  of the last is compared: the first is not counted as vanished.
