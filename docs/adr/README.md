# Architecture decision records

An ADR is a short page that records one design decision and why it was made, so that a
reader (or an AI assistant) who finds the code later can see the reason as well as the
result.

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
| [0011](0011-rounding-threshold-scales-the-potentials-of-each-element.md) | The rounding part of the voltage threshold of a diode scales the potentials of its own terminals | Accepted |
| [0012](0012-refine-the-solutions-of-parts-with-a-floating-island.md) | The parts of a circuit that hold a floating island refine their solutions with a residual of twice the precision | Accepted |
| [0013](0013-the-current-threshold-of-a-diode-does-not-scale-with-the-condition-estimate.md) | The current threshold of a diode does not scale with the condition estimate | Accepted |
