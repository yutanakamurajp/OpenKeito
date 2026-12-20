# 0010. Explicit artificial one-step travelling-wave lines for circuit decoupling

Status: Accepted

## Context

OpenKeito partitions a circuit into independent parts solved in parallel across travelling-wave
lines (`bergeron_line`, `frequency_dependent_line`, `phase_domain_line`). Networks built only
from lumped branches (`pi_line`, `coupled_rl`, `inductor`) or containing a large lumped core
cannot be split without approximation. Inserting a travelling-wave delay automatically would
alter the circuit equations silently by adding stray shunt capacitance and spurious resonances.

A series inductance `L` replaced by a lossless travelling-wave line of travel time `τ = h`
(one time step) and surge impedance `Z_c = L / h` adds shunt capacitance `C = h^2 / L`
(roughly `C / 2` per end) and shifts the short-circuit impedance by
`tan(ωh) / (ωh) - 1`, which stays at most `0.53 %` (`≤ 1 %`) up to `f = 1 / (50 h)`.
Doubling the delay to `τ = 2h` quadruples both the added capacitance and the low-frequency
impedance error (`2.16 %` at `f = 1 / (50 h)`), exceeding the `1 %` accuracy target.

## Decision

1. **Explicit opt-in only (format `"0.24"`):** add an optional boolean field
   `"artificial_line": true` (default `false`) on `inductor` and `coupled_rl`. The solver
   never inserts artificial lines automatically.
2. **Fixed one-step travel time (`τ = h`):** every artificial line uses `τ = time_step_s` and
   modal surge impedance `Z_{c,k} = L_k / h` (`C_phase = h^2 L^{-1}`). For multiphase
   `coupled_rl`, `L` and `R` are simultaneously diagonalized by congruence
   (`L = S S^T`, `S^{-1} R S^{-T} = Q Λ Q^T`, row-normalized `W = Q^T S^{-1}`), giving zero
   modal resistance coupling for any symmetric `L ≻ 0` and `R ⪰ 0`.
3. **Bergeron loss placement and element reuse:** artificial lines expand to the existing
   `BergeronLine<M>` element (`R/4 - R/2 - R/4`), keeping the original branch current and
   voltage column names (`I(<name>)`, `I(<name>.a)`, `U(...)`). This gives 25 % smaller
   equivalent-π series impedance error than split-end `R/2` lumping, adds no internal nodes,
   and inherits the 2S-DIRK energy-boundedness property of ADR 0007.
4. **Mandatory visibility and validation:** every valid `artificial_line: true` emits warning
   `W350` in both `validate` and `run` (reporting delay, added capacitance, self-resonance
   `1 / (2πh)`, quarter-wave resonance `1 / (4h)`, and usage guidance) and is recorded under
   `solver.artificial_lines` in `summary.json` (omitted when unused). `W351` warns when
   `partitioning` is `"off"` or a parallel non-decoupled path leaves both ends in one part,
   and `W230` warns when `R_k > Z_{c,k}`. `E350` rejects shunt branches (an end all `"gnd"`),
   `impedance_changes`, non-zero `initial_current_a`, `initialization: "zero_state"`, and
   decomposition failure; `E184` rejects artificial lines on the DC part of `steady_state`.
5. **No auto-merge across explicit cuts:** `partitioning: "auto"` never merges two parts back
   together across an explicitly marked `artificial_line`.
6. **Intentional boundaries:** because `τ = h`, `LinkEnds::apart()` remains `false` and
   `switching_by_parts` is disabled (`"a travel time of one step"`). Quiet steps still run in
   parallel via `plain_step`, which speeds up synchronous-machine and fault-dominated AC
   networks, whereas circuits with continuous switching (PWM converters, diodes) fall back to
   whole-circuit serial stepping and should not use `artificial_line`. Decoupling transformer
   leakage inductances is deferred to a later stage because of the internal ideal-transformer
   and magnetizing structure.

## Consequences

- Good: users can break lumped AC networks and large lumped cores at chosen series inductances
  or coupled RL branches without changing output names or scripts, achieving bit-identical
  results across thread counts while keeping steady-state and fault accuracy well within bounds
  for `f ≤ 1 / (50 h)`. Models that do not set `artificial_line` are unchanged to the last bit.
- Bad: the approximation adds shunt capacitance `h^2 / L` and artificial high-frequency
  resonances (lowered further by large neighbouring inductances), and disables
  `switching_by_parts` across the whole circuit whenever any `τ = h` link is present.
- Open questions: decoupling transformer leakage inductances, initial DC wave history for
  non-zero `initial_current_a` or DC steady state, and per-part switching or adaptive thread
  selection on `plain_step` remain for separate future decisions if needed.

## Decided by and use of AI

Decided by the maintainer on 2026-12-20, after analytical verification of single-phase and
multiphase modal formulations, frequency-scan error checks, and time-domain accuracy and
parallelism benchmarks on lumped AC and PWM circuits. AI carried out the study, prototype,
implementation, verification, and drafted this page; the maintainer reviewed it.
