# 0009. Each part of a divided circuit keeps its own diode-threshold peaks and regular condition estimate

Status: Accepted

## Context

In a divided circuit whose parts take their own switching actions, each part solves its own
grid points, diode-state settling trials, and split steps independently across travelling-wave
lines whose travel times exceed one time step (`solver.switching_by_parts`). Previously, two
run-wide quantities were still shared across every part at the start of each step:

1. The running peak voltage and current (`Simulator::peaks`), which scale the diode and
   thyristor consistency thresholds (`ε_v`, `ε_i`). A high-voltage or high-current part
   could raise the diode thresholds of a distant low-voltage part, even across a long line.
2. The largest regular-stage LU condition estimate (`Simulator::regular_condition`), which
   sets the shortest split part (`min_part`, from `1e-6 h` up to `5 %` of `h`) and the
   switching action time tolerance in `interpolated` mode. An ill-conditioned part could
   widen `min_part` for well-conditioned parts elsewhere in the network.

Sharing either quantity across parts also couples parts at every time step and prevents
solving multiple steps per part within a travelling-wave delay window (for links with travel
time `τ ≥ 4h` and part-local controls) while preserving bit-for-bit identity across thread
counts (`1`, `2`, `4`, `8`) and part orders.

## Decision

When a divided circuit solves switching steps part by part, each part tracks and reads only
its own running voltage and current peaks (`PartState::run_peaks`, updated across both
switching steps and quiet `plain_step` steps) for its diode consistency thresholds, and only
its own largest regular-stage condition estimate (`PartState::regular_condition`, synced from
its own `PartLu`) for its shortest split part and action tolerance.

## Consequences

- Good: a part's diode thresholds and shortest split part become physically local and
  invariant to unrelated parts' voltage/current scales or matrix conditioning. The same
  per-part rule applies identically on `1`, `2`, `4`, and `8` threads and under any part
  order, and removes the cross-part step-boundary dependency needed for multi-step windowed
  execution across travelling-wave lines (`τ ≥ 4h`, with part-closed controls). Undivided
  runs, single-part circuits, `t = 0+` initialization, and summary aggregates (`Simulator::peaks`
  and `max_condition_estimate`) are unchanged.
- Bad: results of divided runs with diodes whose parts operate at different voltage or current
  scales can shift slightly where a diode crossing sits near the threshold. Across the 53
  existing examples and benchmark models, 52 are byte-for-byte identical; only
  `benchmarks/models/pwm_inverters_8_divided.json` (10 µs) changes slightly (`event_count`
  7,303 to 7,309, `factorizations` 10,286 to 10,299, `instants_within_steps` 2,586 to 2,589,
  `resolves` 4,931 to 4,937, `solves` 10,519 to 10,535, `split_steps` 1,483 to 1,484; largest
  difference `1.81 V` on `V(b4.b)`, `4.41e-3` of that column's peak and `3.66e-3` of the
  global voltage peak; filter currents within `7.33e-5`). At 20 µs the same 8-inverter circuit
  is unchanged to the bit.
- Open questions: `t = 0+` initialization remains solved once over the whole circuit before
  the first step, and multi-step windowed execution (`τ ≥ 4h`, part-closed controls) is
  introduced separately on top of this per-part rule without changing it further.

## Decided by and use of AI

Decided by the maintainer on 2026-12-20, after comparing the per-part rule against the shared
rule on the 53 examples and benchmark models and on 480 random divided circuits. AI carried
out the analysis and prototype, implemented the change, verified bit-exactness across thread
counts and part orders, and drafted this page; the maintainer reviewed it.
