# Architecture decision records

An ADR is a short page that records one design decision and why it was made, so that a
reader (or an AI assistant) who finds the code later can see the reason as well as the
result.

## Design principles

Decisions follow these principles. Each is described in the page it links to.

- **One text format for input.** A model is one JSON document with a published schema
  ([model.md](../model.md)); schedules and batch files are JSON too.
- **Units in the field names**, such as `resistance_ohm` and `time_step_s`
  ([CONTRIBUTING.md](../../CONTRIBUTING.md)).
- **Errors come together, each with a hint that says what to change.** A text that cannot be
  read as a model is reported before the checks of its content
  ([diagnostics](../model.md#diagnostics)).
- **The summary decides success**, not the exit code alone
  ([what a summary means](../model.md#what-a-summaryjson-means)).
- **Results can be reproduced.** Parallel and sequential batches give the same bits
  ([what is checked](../capabilities.md#results-that-do-not-change)).
- **Written from published sources only** ([clean-room.md](../clean-room.md)).

## What it is not

- It is not a record of changes: that is the [CHANGELOG](../../CHANGELOG.md).
- It is not a development plan or a list of tasks.
- It does not rewrite history. Decisions made before this directory began are not written
  down after the fact; their reasons are in the CHANGELOG and in the pages of `docs/`.

## When to write one

Write an ADR in the same change as a decision about:

- the solver or the numerical method;
- the model format;
- a public entry point (the command, the Python package, the MCP server, the WebAssembly
  module);
- a release procedure;
- or a limit that is left in place on purpose ("we do not do this").

A bug fix, a new component that follows the existing pattern or a change of wording needs
none.

## How

- One decision per page, less than one page long, in English.
- Name the file `NNNN-short-title.md`: four digits, counted up from the last one, never
  reused, and a title in lower case with hyphens. Start from
  [0000-template.md](0000-template.md).
- Write `Status:` as one of `Accepted`, `Superseded by NNNN` or `Deprecated`. A decision is
  not edited when it changes: write a new ADR, and set the status of the old one to
  `Superseded by NNNN`. Fix only mistakes of fact and wording in an old page.
- Say who decided and where AI was used (the last section of the template).
- Follow [docs/clean-room.md](../clean-room.md): published literature and OpenKeito's own
  results only. Do not name or compare other simulators or tools, and do not name clients
  or persons.

## Index

| Number | Title | Status |
| --- | --- | --- |
| [0001](0001-record-design-decisions.md) | Record design decisions as ADRs | Accepted |
| [0002](0002-index-3-alternation-under-the-trapezoidal-rule.md) | Leave the growing alternation of index 3 circuits under the trapezoidal rule, and warn | Accepted |
| [0003](0003-electrolyzer-temperature-as-a-control-signal.md) | The temperature of an electrolyzer stack is a control signal; the thermal model stays outside the component | Accepted |
| [0004](0004-n-winding-transformer-reduced-leakage-matrix.md) | Write the leakage of a single-phase transformer of N windings as one reduced matrix referred to winding 0 | Accepted |
| [0005](0005-pem-electrolyzer-in-physical-tafel-form.md) | PEM cells are given to an electrolyzer stack in the physical Tafel form | Accepted |
| [0006](0006-pll-holds-the-positive-sequence-angle.md) | A held phase-locked loop follows the angle of the positive sequence; the extraction is a control block | Accepted |
| [0007](0007-line-reads-delayed-waves-by-cell-remap-after-lock.md) | After many actions, a line reads its delayed waves by a remap of the solved cells | Accepted |
| [0008](0008-instant-timer-reads-input-changes-by-preview.md) | A timer that counts from instants takes the instant at which its input changes, found by preview | Accepted |
| [0009](0009-per-part-diode-peaks-and-condition-number.md) | Each part of a divided circuit keeps its own diode-threshold peaks and regular condition estimate | Accepted |
| [0010](0010-artificial-one-step-line-for-explicit-decoupling.md) | Explicit artificial one-step travelling-wave lines for circuit decoupling | Accepted |
| [0011](0011-rounding-threshold-scales-the-potentials-of-each-element.md) | The rounding part of the voltage threshold of a diode scales the potentials of its own terminals | Accepted, changed by 0032 |
| [0012](0012-refine-the-solutions-of-parts-with-a-floating-island.md) | The parts of a circuit that hold a floating island refine their solutions with a residual of twice the precision | Accepted |
| [0013](0013-the-current-threshold-of-a-diode-does-not-scale-with-the-condition-estimate.md) | The current threshold of a diode does not scale with the condition estimate | Accepted |
| [0014](0014-write-switching-events-during-the-run.md) | A run into a directory writes its switching events while it goes on | Accepted |
| [0015](0015-search-the-segments-together-where-the-iteration-does-not-end.md) | Where the iteration of a stage does not end, the segments of a part are searched together | Accepted |
| [0016](0016-settle-again-with-the-sources-at-the-instant.md) | States that the next part contradicts from its start are settled again with the sources at the instant | Accepted |
| [0017](0017-solve-weakly-held-nodes-by-sums-at-the-start.md) | Nodes that a small resistance joins and that little else holds are solved by sums at t = 0+, and their part is held to a condition of 1e12 | Accepted, changed by 0028 and 0034 |
| [0018](0018-report-the-switching-commands-that-the-shortest-part-moves.md) | A run reports the switching commands that the shortest part of a step moves | Accepted, changed by 0034 |
| [0019](0019-how-often-to-search-for-the-threads-is-an-option-of-the-run.md) | How often a run searches for its threads is an option of the run, and stays repeated by default | Accepted |
| [0020](0020-write-the-rows-on-a-thread-of-their-own-when-asked.md) | A run writes its rows on a thread of their own when asked, and never leaves out a row | Accepted |
| [0021](0021-fit-line-judges-between-the-points-and-keeps-to-the-speed-of-light.md) | `fit_line` judges a fit between the points of the table and takes no delay below length/c | Accepted |
| [0022](0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md) | Under the trapezoidal rule, the two steps after a corner of a source take three stages that use no derivative from before it | Accepted |
| [0023](0023-search-again-where-the-segment-of-an-element-is-in-doubt.md) | A segment that an element doubts is solved again, not accepted | Accepted |
| [0024](0024-a-failed-run-leaves-the-same-on-any-number-of-threads.md) | A run that fails leaves the same rows, events, counts and error on any number of threads | Accepted |
| [0025](0025-decide-a-gap-last-and-over-a-short-time.md) | A gap is decided last, and one that had to wait is asked again over a shorter time | Accepted |
| [0026](0026-an-instant-remembers-which-commands-it-has-taken.md) | An instant remembers which switching commands it has taken | Accepted, changed by 0034 |
| [0027](0027-constant-current-segments-in-the-dc-solution.md) | The dc solution takes elements with a segment of constant current, and follows a path where the iteration does not end | Accepted, changed by 0060 |
| [0028](0028-solve-an-overshoot-again-in-short-parts.md) | Solve a step that overshoots into a one-way element again in short parts | Accepted |
| [0029](0029-warn-of-an-alternation-that-lasts-under-the-trapezoidal-rule.md) | A trapezoidal run warns of an alternation that lasts | Accepted |
| [0030](0030-three-stages-after-an-action-within-a-step.md) | Under the trapezoidal rule, the steps after an action within a step take the three stages of ADR 0022 | Accepted |
| [0031](0031-ask-a-conducting-thyristor-over-a-short-time.md) | A conducting thyristor is asked over a short time whether its current ends | Accepted |
| [0032](0032-measure-the-rounding-where-it-alone-holds-a-state.md) | Where the rounding part of a threshold alone holds a state, that rounding is measured | Accepted |
| [0034](0034-switching-commands-act-at-their-own-times.md) | Switching commands act at their own times, whatever the condition of the matrix | Accepted |
| [0036](0036-ask-the-gaps-by-sums-where-the-instant-cannot-be-solved.md) | Where the solution at an instant fails, the gaps are asked by sums, and the run goes on only if none turns on | Accepted |
| [0037](0037-a-diode-is-looked-at-after-every-stage-of-a-step.md) | With switching instants within a step, a diode is looked at after every stage, not only at the end | Accepted |
| [0038](0038-judge-the-start-by-zone.md) | The start of a trapezoidal run is judged zone by zone, by the currents of every component, and only what lines join takes the half steps | Accepted |
| [0039](0039-say-where-a-run-went-on-without-an-answer.md) | A run says where it went on without an answer | Accepted |
| [0040](0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md) | Settle the diodes at the start by sums where rounding hides the solution | Accepted |
| [0041](0041-comparators-cut-the-tips-of-their-carriers.md) | A comparator cuts the tips of its carriers by a width of 1e-7 of a step | Accepted |
| [0042](0042-place-a-zero-crossing-again-where-an-earlier-one-shows.md) | Place a zero crossing again where the part up to it shows an earlier one | Accepted |
| [0043](0043-solve-weakly-held-nodes-by-sums-in-the-dc-solution.md) | The dc solution solves weakly held nodes by sums, and finds its islands element by element | Accepted |
| [0044](0044-a-short-cell-reads-its-share-of-the-change-over-a-long-one.md) | A cell shorter than the one it reads takes its share of the change over it | Accepted |
| [0045](0045-search-again-for-a-dc-start-only-where-there-was-none.md) | A dc start that is found stays; a second search runs only where none is, and warnings tell of one that does not last | Accepted |
| [0047](0047-a-rough-part-of-a-table-does-not-choose-the-poles-of-yc.md) | A rough part of a table does not choose the number of poles of Yc | Accepted |
| [0049](0049-solve-the-columns-of-the-examination-eight-at-a-time.md) | The examination for a unique solution solves its columns eight at a time | Accepted |
| [0050](0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md) | The dc solution leaves the steeper segment at a breakpoint before it accepts it | Accepted, changed by 0061 |
| [0051](0051-a-long-search-takes-in-all-the-rounding.md) | A search that does not end takes in all the rounding before it gives up | Accepted |
| [0052](0052-solve-with-the-sparse-factors-in-a-loop-of-our-own.md) | Solve with the sparse factors in a loop of our own | Accepted |
| [0053](0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md) | The bounds of a segment are the rounding of its voltage, not a part of its table | Accepted |
| [0054](0054-replace-a-node-equation-of-a-floating-part-by-the-balance-of-its-charge.md) | The balance of the charge of a floating part replaces one of its node equations | Accepted |
| [0055](0055-keep-the-order-of-the-entries-and-the-vectors-of-the-sparse-factors.md) | Keep the order of the entries and the vectors of the sparse factors | Accepted |
| [0056](0056-leave-out-the-rounds-of-an-iteration-that-comes-again.md) | Leave out the rounds of an iteration that comes again | Accepted |
| [0057](0057-sums-for-sets-that-a-large-resistance-alone-holds.md) | A set of nodes that something holds 1e11 times more weakly than it is joined takes the sum of its equations | Accepted |
| [0060](0060-measure-a-point-of-the-dc-path-by-its-own-circuit.md) | The dc solution measures a point of its path by the circuit it belongs to, and takes wider points only where no start is found | Accepted |
| [0061](0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md) | A solution of twice the precision tells on which side of a breakpoint an element is at the start | Accepted |
| [0063](0063-write-the-events-on-the-output-thread.md) | The output thread writes the switching events too, and on Windows keeps off the processor of the solver | Accepted |
| [0064](0064-let-a-diode-wait-for-the-charge-of-its-node.md) | A diode waits until the capacitance at its node is charged | Accepted |
| [0065](0065-the-second-solution-at-the-start-must-lie-in-the-segments-too.md) | The second solution at t = 0+ confirms the first only where it lies in the same segments | Accepted |
| [0066](0066-keep-the-half-steps-after-an-action-under-the-trapezoidal-rule.md) | The part after an action keeps its half steps under the trapezoidal rule | Accepted |
| [0067](0067-tell-when-a-changing-resistance-makes-the-trapezoidal-rule-backward-euler.md) | A trapezoidal run tells when a changing resistance has made it backward Euler | Accepted |
| [0068](0068-start-again-with-refined-phasors-where-the-first-row-departs.md) | A run starts again with refined phasors where its first row departs from the steady state | Accepted |
