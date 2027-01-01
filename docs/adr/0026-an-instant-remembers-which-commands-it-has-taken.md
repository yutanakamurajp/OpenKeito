# 0026. An instant remembers which switching commands it has taken

Status: Accepted

Changed by [ADR 0034](0034-switching-commands-act-at-their-own-times.md) (2026-12-25): an instant
takes only the commands within 1e-6 of a step after it. What this page rejects at its end,
placing the commands exactly, is what is done now. The memory of what an instant has taken stays.

## Context

With `"switching": "interpolated"` an instant takes the commands that lie within the shortest
part of a step after it ([numerical-method.md](../numerical-method.md#switching-instants-within-a-step)).
The width of that part follows the condition estimate of the matrix, up to 5 % of a step, and
can grow between the instant and the part that starts there: at t = 0 no regular matrix has
been factored yet, and settling the diodes after an action can factor a worse one. The search
for the next command took everything within the present width for taken. A command that only
the wider part covers was skipped until the next instant or grid point, or for ever when the
opposite command came first (#352). A gate pulse shorter than the shortest part was taken at
one instant, where the search started again and found it again, up to the limit of instants
(W270, #353); the other commands of that step then waited for the grid point.

## Decision

The run (each part of a divided circuit for itself) keeps up to which time its last instant
took the times of the model, and the time of the last gate signal it took. The next search
starts from there, and a command that is left within the shortest part is taken at the same
instant.

With it:

- A contact that is told to wait for a zero of its current or voltage before a part of a step
  has ended since the start of the run, or since it moved, is not judged until the next grid
  point: the 0 it starts from is no zero crossing. Commands at t = 0 itself act as before.
- W276 ([ADR 0018](0018-report-the-switching-commands-that-the-shortest-part-moves.md)) also
  counts a state that vanished because its two commands were taken in two goes at one
  instant. A pulse within a step is no longer repeated up to W270, as ADR 0018 still says.

## Consequences

- Good: each command that the search sees is taken once, at most 5 % of a step away.
- Runs of ill-conditioned circuits with commands this close to an instant change. With
  `"grid"`, and where the shortest part keeps its 1e-6 of a step, the results stay the same,
  except that a contact told to wait for a zero within 1e-6 of a step after it moved now waits.
- Bad: some results move away from the exact ones: a pulse that the limit of instants left
  switched on by chance now vanishes, as its commands say after they are moved.
- Bad: a contact held until the next grid point misses a zero before it. In an ill-conditioned
  circuit, a command just after t = 0 (within the shortest part) with the zero within the first
  step acts at the next zero, about half a period late. The independent review put a zero into
  the first step or just after a later instant of 200 random circuits with periods of 20 to 60
  steps, and ran each with both methods (400 runs for each kind of command):

  | Command | Version | At the zero | Before it | More than a step late |
  |---|---|---:|---:|---:|
  | time of the model | before | 294 | 0 | 106 |
  | time of the model | now | 294 | 0 | 106 |
  | control signal | before | 347 | 53 | 0 |
  | control signal | now | 294 | 0 | 106 |

  All 106 were commands just after t = 0, and 10 to 30 steps late. For times of the model nothing
  changed. For control signals the 53 under the trapezoidal rule are worse than before, when they
  acted at the zero; the 53 under 2S-DIRK acted before it. With the zero more than a step
  away, and in the same circuits well-conditioned, every contact now acts at the zero.
- Not solved: the commands are still moved (#329), and a pulse that the preview of the gate
  signals does not see is still lost without a warning.
- Rejected: placing such commands exactly, with parts shorter than the shortest one. In
  random circuits it improved more results, but made single ones worse by an order of
  magnitude.

## Decided by and use of AI

The maintainer decided on 2026-12-24, after an independent review of the design, including
that results of ill-conditioned circuits change and that two tests of W276 take the values
that follow from the circuit. AI carried out the investigation, the prototypes, the
measurements and the implementation, and drafted this page; another AI session reviewed the
design. The maintainer has not reviewed the wording of this page.
