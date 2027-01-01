# Numerical method

## Circuit equations

The circuit is described by modified nodal analysis: the unknowns are the node voltages
(except `gnd`, including the inner nodes of three-phase components) and one branch current
for each voltage source, each time-controlled switch, each ideal transformer, each
faulted phase and each output or sense port of a dependent source
([Dependent sources](#dependent-sources)). Each node contributes Kirchhoff's current law, each voltage source
`V(a) - V(b) = e(t)`, and each time-controlled switch `V(a) - V(b) = 0` (closed) or
`i = 0` (open). Diodes and controlled switches are conductances (see
[Switching elements](#switching-elements)); three-phase components are described in
[Three-phase components](#three-phase-components).

Within a time step these equations are `[[G, Bᵀ], [B, 0]]` in the node voltages and the
branch currents: `G` holds the conductances between the nodes (resistors, and what
inductors, capacitors and lines are within a step), `B` one row per ideal branch, which
is its voltage equation. They have exactly one solution when the rows of `B` are
independent and no voltage pattern other than zero is in the null space of both `G` and
`B`. Validation checks the two conditions on the graph of the circuit, before any matrix
is built. Rows of `B` that depend on each other are a loop of ideal branches (E142):
branches between two nodes are joined into sets of nodes, and a branch whose ends are
already in one set closes a loop; the equations of ideal transformers are then reduced
against each other in the voltages of these sets, and one that reduces to nothing (below
1e-13 of its largest coefficient, the pivot threshold of the solver) closes a loop too.
The null space of `G` is the patterns that are constant on every set of nodes joined by
conductances and zero on the set of gnd, so a set that neither a conductance nor an ideal
branch joins to gnd is held only by the equations of ideal transformers; the sets whose
voltage these leave free (the columns without a pivot in their elimination, and the ones
that depend on them) are the nodes that nothing holds (E143). Each component type says
what it is between its nodes in a given state of its contacts; a type that does not say
counts as conductances between the nodes it connects, so it is never the cause of either
error. The state at t = 0 gives errors. The states that follow from the times of the
switches and faults, at the grid points where they act and up to the last step, give
warnings (W142, W143), because a contact that waits for a current zero opens later than
it is told to. The phasor equations of the steady-state initialization are not checked
this way (E203 reports them): there a converter is a current source and a lossless
resonance can be singular, which no graph shows. Dependent sources make the matrix
[[G, C], [B, D]] with C ≠ Bᵀ; how the checks treat them, and the check of their gains
(E144, E145), are in [Dependent sources](#dependent-sources).

### Floating parts

A part of the circuit that reaches gnd only through capacitances (a secondary winding of an
ideal transformer with stray capacitances at its terminals) has a common potential that
the equations fix only through the conductances `C / (α h)` of those capacitances. Beside
the conductances within the part they can be 1e12 times smaller: the sum of the rows of
the part then holds `C / (α h)` while each row holds the large conductances, and the
rounding of the factors (and of the sums of the entries, `g1 + g2` on a diagonal) leaves a
residual of about the machine epsilon times the large conductances times the voltages of
the part. Divided by `C / (α h)`, it moves the common potential at every step, and the
capacitances keep what it moved (#309). In a delta of three sources of 200 V behind
1e-5 ohm and 1 µH with 1e-12 F from every corner to gnd, at 10 µs, the common potential
(exactly 0) reached 1.2 V (2S-DIRK) and 0.99 V (trapezoidal) in 20 ms; the leak current
was about 0.1 times `ε V G` (2.2e-16 · 200 V · 1e5 S), and in a sweep of `C`, `h`, the
resistance and the voltage it stayed proportional to `V G` and about independent of `C`
and `h`, so the movement grows as `1/C`. Rounded sums act as a conductance from the part
to gnd of either sign: with 2e-15 F at 1 µs a floating secondary grew to 9.8e7 V (W223).

Validation finds such parts from the components (`floating_islands`): sets of nodes that
the components other than capacitances connect to each other but not to gnd at t = 0
(blocking diodes and thyristors connect through their resistances; current sources, the
outputs of current sources, control ports and capacitances do not; a line holds its ends;
the ideal transformer of a winding of a `transformer` or a `three_phase_transformer` fixes
only the voltage across the winding and joins only its two ends, while a
`three_phase_ideal_transformer` fixes the voltages to gnd and joins both sides),
of two nodes or more, that capacitances connect to the rest, and whose largest conductance
(resistors, `h / L` of inductors, closed switches, diodes and thyristors) is at least 1e9
times `C / h` of those capacitances. It warns of each (W145). The part of the circuit that
holds one keeps the entries of its matrix as the elements wrote them with its regular
factors, and every solution of a stage there is refined: the residual `b − A x` is summed
with the rounding of every product and sum kept (as in the refinement of the dc solution,
[The dc part](#the-dc-part)), and the correction is solved with the same factors. A step
shrinks the error by a factor, the contraction, about the componentwise condition of the
factors times the machine epsilon. The first solution with new factors takes two steps and
measures it (the second correction over the first); every later solution takes one step,
or two where the contraction is above 1e-6. This reduces the movement by orders of
magnitude but does not remove it: in the delta above it was 7.3e-7 V (2S-DIRK) and
1.4e-10 V (trapezoidal), the floating secondary at 1 µs stays at its few volts, and a
secondary of a `transformer` 0.2/0.2 kV with 0.1 ohm and 2e-15 F at either end moved by
3.2e-3 V (2S-DIRK) and 2.0e-3 V (trapezoidal) of its 95 V in 0.1 s, against 0.23 V and
0.28 V unrefined. Near the limits more is left: an ideal transformer 1:1 of 200 V (a `cccs`
and a `vcvs`) behind 1e-5 ohm and 1 µH, with 0.1 ohm across the secondary and 2e-15 F from
either end to gnd, at 10 µs, has a contraction of 2.7e-3 (2S-DIRK) and 4.7e-3
(trapezoidal); its common potential (exactly 0) moved by 7.0e-3 V and 1.6e-2 V in 20 ms
with two steps, 1.8 V and 3.6 V with one, and grew to 5.7e9 V unrefined
(`crates/openkeito-core/tests/floating_secondary.rs`). The solutions of such a part take a
residual and a solution more per step: runs of 1 s at 1 µs took 1.83 times as long with
one step (the delta, trapezoidal) and 2.9 to 4.0 times with two (the delta under 2S-DIRK,
the transformer 1:1). Parts without a floating island are solved as before, to the bit.

These figures are those of the refinement alone. At long steps `C / (α h)` falls below the
pivot threshold (1e-13 of the largest entry of its row) and the matrix is singular (E200),
which refinement does not change; and the islands that validation finds are those of t = 0,
so one that a switch made later drifted without a warning. The equation of the charge (#310)
takes both away.

#### The charge of a floating part

Let S be the nodes of a floating part. Every current that stays within S leaves one of its
nodes and enters another, so it cancels in the sum of the node equations of S. What is left
is the balance of the charge of the part: the currents of the capacitances to the rest. In
exact arithmetic the sum can stand in place of the equation of any one node of S. In
floating point it is lost beside the large conductances of each row, so it is formed from
the entries as the elements wrote them (`charge.rs`): the pairs +v and −v that one element
writes into a column cancel exactly, and only the rest enters the matrix. Values of two
different elements are not cancelled: the conductance of a resistance and the dependent
source that takes its current back stay side by side in the sum, where the examination of
the matrix sees that rounding alone fixes what they leave ([Solutions that rounding alone
fixes](#solutions-that-rounding-alone-fixes)). The right-hand side of the sum is the sum of
all that the elements and the line ends write there for the nodes of S, with the rounding of
those additions kept. It asks no entry which elements cross the border of S: a current that
does not depend on the voltage (a source, or the segment of a characteristic where the
current is constant) has none, or one of 0. A current that its own equation fixes (that of
an open switch) stands there too.

**The search.** What joins the nodes is taken from the entries of the matrix of the regular
stages: the pairs that an element writes, with their value as the strength, the equations of
ideal branches as infinitely strong. The nodes are joined the strongest first (Kruskal's
algorithm). Where two sets are joined by something 1e9 times weaker than the largest entry
within one of them, that one floats, if nothing but capacitances joins it to gnd. A floating
set can hold others (two windings that only 10 Gohm join): each takes a sum of its own, in
place of a node equation that is independent of the sums taken before. The windings of an
ideal transformer are told apart by its ports (`Element::isolated_ports`), since at a ratio
of 1:1 its coefficients are those of a join. The search is made when a state of the part
changes, so that it finds the islands that switches make. Which sets float never follows
from the length of a stage: in a short part of a step a stray capacitance looks stiff. The
other way round, a set that an inductance joins to the rest can look afloat over a short
part alone, where h / L is small; it gets no sum. A part in which the elements whose state never
changes, and the diodes, thyristors and controlled switches (those of a bridge, too), which conduct
a little where they block, already join every node to gnd is not searched, and is solved as before,
to the bit. (That is asked of a set that nothing but capacitances joins to gnd; the next paragraph
says when the others are searched for.) The result of a search is kept for the 256 states met last (fewer in a very large
part), and used again where the elements that can change write the same entries, to the last bit,
into the matrix of the regular stages: a converter comes back to the same states in every period.
Whether the nodal matrix of the regular stages passes (below) is kept with it.

**Sets that are held, but weakly.** A set that something other than capacitances joins to gnd, but
1e11 times more weakly than it is joined within (the tap of a divider of gigaohms behind a contact, a
winding with nothing but its insulation, nodes that inductances alone hold at a small `time_step_s`), takes its
sum, too: its node equations lose what holds it in the same way
([ADR 0057](adr/0057-sums-for-sets-that-a-large-resistance-alone-holds.md)). The ratio is larger than
the 1e9 of a floating set, so that the parts that the node equations solve well stay as they are. At
t = 0+ these sets take no sum; the second solution settles what the rounding leaves there. What
holds a set counts its capacitances to gnd, too, as the steps write them (about 3.4 C / `time_step_s`
under 2S-DIRK, 2 C / `time_step_s` under the trapezoidal rule): at 10 µs, nodes joined by 1 mohm take no
sum with 5 pF to gnd, nor without a capacitance with less than 100 Mohm to gnd. They are
searched for only where the weakest join on the strongest way from some node to gnd is 1e11 times
weaker than the largest entry of the part: every set is joined to the rest at least that strongly. The
two numbers are found once in a run, from what the elements conduct in any state.

**What is asked of the matrix.** Every matrix of a stage becomes factors in one place
(`PartRun::accept`), whatever asked for it. With sums it must have a condition of at most 1e12,
examined at every pivot. Where it has more, the sums are used under the usual limit (5.6e14), and
only if the nodal matrix passes it, too. If the nodal matrix is refused (E200, E208) where the sums
pass, the part is marked to the end of the run: each of its later matrices, with sums or without,
must meet 1e12, or the run stops with E208. Without this rule a run that used to stop could go on to
a state in which rounding decides. The refused matrix of a part of a step, or of the three stages
after a corner ([below](#the-steps-after-a-corner-of-a-source-waveform)), is an exception where the
matrix of the regular stages passes in the same states: then the length of the stage alone refused
it. A very short part has a far larger coefficient than the regular stages; half steps of backward
Euler over most of a step have a smaller one than those of 2S-DIRK, and a stray capacitance can be
too little for them alone. Where the gate asked the matrices of longer parts instead, 18 of 29,700
random circuits stopped with E208 at a later matrix. With this rule they complete: 7 are within 1e-4
of the largest voltage, and the others 0.04 % to 2 % off (rms) against a two-hundredth of the step.
The first interval at t = 0+ is another exception: a singular matrix does not end the run there, it
widens the interval (W222). With the sums the matrix passes, and the second solution is examined;
where that is refused, the interval of the whole circuit is widened as it was without the sums. The
trials that settle the diodes at t = 0+ ([below](#the-trial-at-t--0)) are not held to the mark: only
the states are kept of them. They can set it, though, for a part that floats only in states that
such a trial passes through, before a gap has closed for example. The shorter trials that ask a gap
or a thyristor after an action can set the mark although nothing else is kept of them; in 6,000
random circuits with pulsed thyristors none did. And where the matrix of a short part of a step is
refused in a marked part, the matrix of a longer part can still solve it, with W276, as in any other
part ([Switching instants within a step](#switching-instants-within-a-step)), unless t = 0+ itself
was solved by sums ([below](#nodes-that-a-small-resistance-joins-and-that-little-else-holds)).

**The solutions.** Those with sums, and every later one of a part that had them, are refined
until the corrections reach the rounding or stop shrinking by half, at least twice, however
short the stage: the trapezoidal rule passes the rounding of a stage that covers the
fraction f of a step on to the next one 1/f times larger. Where the rounding of a voltage is
measured ([below](#where-the-rounding-part-alone-holds-a-state)), it is measured with the sum in the
place of the node equation, so a floating part at a high potential no longer hides the voltage of an
element in it.

With it, the delta above with 1e-6 ohm and 1e-14 F keeps its common potential within 1e-8 V
at 50 and 100 µs, where the run used to stop with E200; a delta of 1e-13 F that a switch
lets go of gnd at 5 ms keeps the potential of that instant within 1e-8 V; and an island let
go 5e-6 of a step before a grid point keeps 1000 V within 1e-6 V
(`crates/openkeito-core/tests/floating_charge.rs`).

**The steps after a switching instant.** The sums lower the condition of the regular matrix, often
from 1e10 to 1e7, and with it the [shortest part of a step](#switching-instants-within-a-step), from
5 % of a step down to 1e-6 of it. Two things follow. A rest of a step between 1e-6 and 5 % would no
longer bring half steps into the next step under the trapezoidal rule. The [three stages after an
action](#the-steps-after-a-corner-of-a-source-waveform) (#363) damp what is left: the sums rely on
them, and without them a voltage behind a floating winding of 10.6 kV alternated by 6.4 kV. But they
follow actions that go on for 20 steps only. So once a part has had sums, every rest below 5 % of a
step after an action brings the half steps, in place of the three stages in that step: a capacitor of a
floating part that two switches charge and discharge every 3 steps, 1e-2 to 2e-4 of a step before a grid
point, follows the closed form within 0.2 %, where 1.2 times the voltage alternated without them
(`crates/openkeito-core/tests/action_ringing.rs`). And
currents of several diodes that reach zero within 5 % of a step are no longer taken at one instant.

What it does not solve:

- **A set that anything but a capacitance joins to gnd is solved as before where it is held less than
  1e11 times more weakly than it is joined.** Its potential can drift with the rounding as it did
  without the sums, and no warning tells of it: a busbar of 5 pF between open contacts of 2 and 3 Gohm,
  joined by 0.04 µohm, was 2.2 % off after 2,500 steps of 50 ns.
- A set that a large resistance alone holds from t = 0 on can still stop there with E200, seldom E208,
  also with contacts of 50 µohm to 10 mohm (windings of transformers, floating neutrals, gaps, diodes in
  series).
- **A contact that waits for a zero of its current can open wrongly where only a leakage current
  flows**, once that current is smaller than the rounding of the voltages at the contact: the sign of
  the current is then that of the rounding. At 1.2 kV and 0.6 µA a contact beside 0.044 µohm opened, and
  the voltage was 504 V in place of 706 V; from 1 µohm on none did. Take a contact resistance of 1 µohm
  or more.
- Two contacts in series can open one after the other, not at one instant, as the leakage current that is
  left after the first one says.
- W276 can go away where such a set is solved with its own matrix now, while the result stays off for
  another reason: 7 of 42,000 random circuits, 2 of them more than before.
- Neither do the sums take in a machine with an isolated neutral, the two sides of a
  `three_phase_ideal_transformer` with a phase shift, or nodes that the end of a line holds.
- Under 2S-DIRK, diodes that commutate at nearly the same instant in a part that floats can open one
  after the other, where they used to be taken together: in one of 24,486 random circuits a diode
  that carried almost nothing stayed on for 40 steps, with voltages up to 10 % off. A tenth of the time
  step gives the same as before.
- Under the trapezoidal rule, contacts in such a part that act again and again within 8 steps of the
  last action are followed by the three stages for 20 steps only. A rest above 5 % of a step then
  leaves an alternation, as in every other circuit. 1,087 random choppers in a floating part,
  switched with a period of 2 to 24 steps, were compared with a fiftieth of the step (rms, relative
  to the largest voltage). Against the same rule without the sums none was more than twice as far
  off, and 288 were less than half as far. Runs within 1 % rose from 204 to 320, and those above
  10 % fell from 129 to 81; W277 told of 13 of the 81. Of 5,593 others with a period of 2 to 26 steps 4
  were more than twice as far off (the worst 4.5 % instead of 0.5 %) and 1,099 less than half as
  far. **Take at least 16 steps to the period of such switching, and compare with a run at a tenth
  of the step**: 77 of the 2,600 choppers with longer periods were above 10 %, and 379 of the 4,080
  with shorter ones. 2S-DIRK does not help here: of 1,094 of the first circuits it left 90 within
  1 % and 228 above 10 %.
- In a loop closed through a control the half steps after a short rest can start a growth, as the
  three stages can ([below](#the-steps-after-a-corner-of-a-source-waveform)): in 3 of 10,500 random
  current controls in a floating part that add the measured bus voltage the voltage passed the
  largest one of the exact solution, in one 10,000 times over. Without them these three were 34 % to
  49 % off. Take a shorter step.
- A set below the ratio of 1e9 is solved as before; the rounding of a long run adds up
  there.
- A marked part can stop with E208, where it ran before, at a later matrix above 1e12. The
  mark can come from a trial at t = 0+ alone: before the sets that are held weakly took sums, 4 of
  44,000 random circuits with gaps and thyristors, made to have a condition near the limit, stopped for
  this once a large resistance alone held them, although they were solved rightly before. These 4 are
  solved rightly now (errors up to 2.6e-4), and of 50,000 circuits of the same kind none stops. A
  contact resistance ten times larger, a resistance to gnd a hundred times smaller or a tenth of the
  time step let the two of them that were tried complete.
- The phasor solution of a steady state (E203) is not changed.

## Integration as one stage formula

For a state `y` (inductor current, capacitor voltage) with derivative `f = dy/dt`, every
stage of the supported methods has the form

```
f = alpha * (y - y_start) - c * f_prev
```

where `y_start` is the state at the start of the step and `f_prev` the derivative
computed by the previous stage.

| Method | Stage | alpha | c | time |
|---|---|---|---|---|
| 2S-DIRK | 1 | 1/(γh) | 0 | t + γh |
| 2S-DIRK | 2 | 1/(γh) | (1-γ)/γ | t + h |
| Trapezoidal | 1 | 2/h | 1 | t + h |
| Backward Euler, half step | 1, 2 | 2/h | 0 | t + h/2, t + h |
| Trapezoidal, after a corner of a source or an action within a step | 1 | 1/(gh) | 0 | t + 0.186h |
| | 2 | 1/(gh) | 1.925 | t + 0.543h |
| | 3 | 1/(gh) | 1.464 | t + h |

with γ = 1 - 1/√2 and g = 0.18555
([the steps after a corner](#the-steps-after-a-corner-of-a-source-waveform)).
The 2S-DIRK rows are the two-stage, stiffly accurate, L-stable
diagonally implicit Runge-Kutta method of order 2 (Butcher tableau
`A = [[γ, 0], [1-γ, γ]]`, `b = [1-γ, γ]`). Its stability function is
`R(z) = (1 + (1-2γ) z)/(1 - γ z)^2`, with the error constant
`R(z) - e^z ≈ (3γ² - 2γ³ - 1/6) z³ = 0.0404 z³`.

Substituting the stage formula into the element equations gives a conductance and a
history current source:

| Element | Equation | Conductance | Branch current (a to b) |
|---|---|---|---|
| Inductor | v = L di/dt | 1/(alpha L) | v/(alpha L) + i_start + (c/alpha) f_prev |
| Capacitor | i = C dv/dt | alpha C | alpha C v - C (alpha v_start + c f_prev) |

`alpha` is the same in every stage of a method, so the system matrix is constant and is
factorized once. It is factorized again only when a switch changes state, or when a step takes
other stages than the regular ones.

## Start of the run

The first output row is the solution at `t = 0+`. It is computed by one backward-Euler
solution over an interval ε of 1e-6 time steps, with the sources at its end ε, which leaves
the states unchanged for the 2S-DIRK method. The sources must be taken at ε: a capacitor
whose voltage a source dictates (connected directly across it) carries C dv/dt, which a
solution with the sources at 0 would give as 0. The row therefore shows the source voltages
at ε (for a sine source, 1e-6 of a step later than 0). Where the initial conditions
contradict the sources (a capacitor at rest directly across a source that is not 0 at
t = 0, or an inductor at rest in series with a non-zero current source), the state jumps
within ε, and the row shows the impulse of that jump, C·ΔV/ε or L·ΔI/ε. Those impulse
spikes belong only to the `t = 0+` solution: they do not count toward the peak voltages
and currents used for diode and thyristor switching thresholds, nor toward `W271`, nor
toward the peak current a switch or fault uses for current-zero opening. (Under 2S-DIRK
the `t = 0+` stage does not commit, so an inconsistent initial jump moves into the first
regular step with magnitude O(L·ΔI/(γh)) or O(C·ΔV/(γh)) and is recorded in the peaks
there.)

Because ε = 1e-6 h scales capacitor conductances up relative to the regular step (by 5e5
under the trapezoidal rule and about 2.9e5 under 2S-DIRK, and inductor conductances down
by the same factor), a large capacitor whose ends reach ground only through large
resistances can make the `t = 0+` matrix singular to working precision even though the
regular step matrix is well conditioned. If the default ε = 1e-6 h fails as singular, the
solver verifies that the matrix for the regular stage coefficient `α_regular` is
nonsingular (otherwise it stops with E200) and widens ε by powers of ten up to
`1 / α_regular` until the matrix is factorizable with condition estimate at most
`max(1e11, 10 · cond_reg)` (the final candidate `1 / α_regular` is accepted without the
condition cap). When ε is widened, the solver emits warning `W222` and compares row 0 of
a steady-state run against the phasor solution at `t = ε`. The row of t = 0 then holds the values
at the end of the widened interval, ε after the start, not those at 0+: where something changes
within ε, which can grow to a tenth of the step and more, the two differ visibly. Under the trapezoidal rule,
committing the first `t = 0+` stage shifts initial states by O(ε·dy/dt), and the step after
t = 0 is then taken with two backward-Euler half steps ([the step after an
action](#the-step-after-an-action)). Circuits for which ε = 1e-6 h succeeds are unaffected.

**Rounding.** Over ε a capacitance is a conductance C/ε and an inductance one of ε/L, with the
ratio LC/ε² (1e16 for 1 mH and 1 mF at h = 10 µs), and the right-hand side holds the current
C·v/ε (1.5e11 A for 1500 V). The rounding of these numbers acts like a current from the circuit
to gnd. Where only inductances and large resistances lead there (a dc link between a reactor in
each pole), it becomes a voltage of about 1e-4·LC/h² of the source voltage. The condition
estimate does not show it: the scaled pivots of that circuit give 1e9. Every `t = 0+` stage is
therefore solved a second time, after its operating points have settled, with the current i of
every capacitance (of capacitors, pi lines, converters, stacks and loads) as an unknown of its own
and the equation v − i·ε/C = v_start: the same
equations without a large number, in which i cancels exactly between its two nodes. Iterative
refinement (as in [the dc part](#the-dc-part)) closes what the rounding of small resistances
leaves. The second solution replaces the first where the two differ:

- a voltage by more than 1e-7 of the largest of the connected set. A set has no voltage when its
  largest one is below 2.8e-14 of what its largest current gives across its smallest resistance:
  what is there is rounding, and only a difference above that bound counts. (That product is no
  scale for a set with a voltage: 2 kA across a bleeder of 1 MΩ are 2e9 V.) In a circuit without
  resistances, where ε/L is the largest conductance, the bound can exceed a real voltage at the edge
  of what is practical, and the first solution stays: of 2160 links this was so in 96, all with 1 to
  5 V, 5 to 50 kA and 10 mH or more and with no resistance below 1 GΩ (−1.8 V in place of 0 at t = 0
  with 5 V, 50 kA and two reactors of 1 H).
- the current of a capacitance by more than 1e-6 of the largest current of the set, or by more than
  what moves its voltage by 1e-7 of the largest voltage of the set over a regular stage (the
  trapezoidal rule takes this current as the derivative of the voltage: 0.1 mA, 2e-8 of a link of
  5 kA, moved 1 nF from a pole to gnd by 2.7 V over the first step of 50 µs, #157; of 1296 links of
  1 and 10 mF and 864 of 30 mF to 10 F with 1 to 100 nF from the poles to gnd, 7 and 67 were off by
  more than 1e-3 of the source voltage, and none is),
- another current by more than 1e-5 of itself (and 1e-9 of the largest),
- or where they agree, but the second one puts an element with segments (an arrester, a
  saturable reactor) outside the segment in which it settled with the first, by more than the
  rounding of its voltage (#425).

The last one is for nodes that a small resistance R joins and that little else holds. The rounding of the
current through R, about 1e-16·V/R, acts on the set of these nodes, which at t = 0+ is held by

G = ε/L + 1/R_gnd + C/ε,

the sum over the inductors, resistances and capacitances that lead out of it. Where R·G is below about 1e-13
that rounding can carry an arrester from its dead band into its steep segment. There the matrix is well
conditioned and the two solutions agree, both at the breakpoint. A dc source of 125.7 kV, a reactor of 91.5 H, 0.34 mΩ and an
arrester that conducts from 147.4 kV on gave 147.4 kV in the row of t = 0 without a warning, in some orders of
the components, and under the trapezoidal rule such an error could swing on to the end of the run. In random circuits with
realistic values this was so in 0.010 % of 100,000 with joints of 1e-4 to 1 Ω and in 0.053 % of 100,000 with 1e-6
to 1e-3 Ω; the shares depend on how the circuits are chosen. In these, all that came from this are right now, and none that was right
is lost ([ADR 0065](adr/0065-the-second-solution-at-the-start-must-lie-in-the-segments-too.md)). What to know:

- A stray capacitance or a load keeps a circuit out of this range only at the same set of nodes, those that the small
  resistances join. A load behind a reactor does not: with one, a node at +30.3 kV started at −750 kV.
- A run whose first row was wrong without a warning, and that went on to its end, can now stop with E208 on the way. With
  the right first row the part may need [sums of node equations](#nodes-that-a-small-resistance-joins-and-that-little-else-holds), whose
  stricter limit holds for the rest of the run; where the first row was right, the versions before stopped at the same place.
- With resistances below 1 µΩ the row of t = 0 of 4 random circuits that were right is now off by up to 0.5 % of the largest voltage, each with
  W222, and 3 circuits stop newly with E208.
- A steady-state start beside insulations of 1e9 Ω and more that was right can stop with E200 (0 to 3 of 10,000 made to be
  difficult; most of them stopped in some orders of the components before; in 10,000 with realistic values none got worse).
- Two circuits with a small resistance and a very weak path to gnd still start wrong without a warning (#516), as can one
  whose breakpoint equals the voltage of the element to the last one or two digits.
- So can a circuit where the segment beyond the breakpoint is so steep that its slope times the small resistance is
  about 1e-3 or more
  (#520; seen with dynamic resistances of about 10 mΩ and less, as in a stiff clamp):
  the wrong solution then lies beyond the breakpoint by no more than the rounding of the voltage, however far the right one is.

The operating points then follow the second solution. So they do where they do not settle with the
first one: the limiter of a link between two reactors was thrown to and fro by the wrong voltage
(E205 in 25 of 84 runs, and in none now). Where rounding errors alone fix the solution of the
second system, the run stops with E208 ([Solutions that rounding alone
fixes](#solutions-that-rounding-alone-fixes)), unless sums of node equations solve it ([Nodes that a
small resistance joins](#nodes-that-a-small-resistance-joins-and-that-little-else-holds)). Elsewhere, and where the refinement of the second
solution does not settle, the first one stays, to the last bit. A matrix of the second solution that
is singular to working precision widens ε (W222), at the default ε as while ε is being widened, and
only at the widest ε does the first one stay (#2: a `vccs` whose gain cancels C/ε of a capacitor at
the default ε only made both systems singular there, and the first one kept 1e16 to 1e32 V in the
row of t = 0, which a wider ε solves; #146: a capacitor across the output
of a `vcvs` that only inductors join to gnd kept 1334 A in place of 0 in the row of t = 0 in 10 of
24 orders of the components with the dense solver, and keeps none); no example of the repository comes nearer to these limits than a factor
of 10. The first solution still decides whether ε is widened (W222).

This costs one more factorization of every part (the two stages of the trapezoidal rule share it),
another where a matrix changes when `t = 0+` is solved again or the operating points follow, and the
solutions of the refinement: 1 to 4 factorizations and 2 to 16 solutions per run in the 41 examples.
`factorizations` and `solves` of `summary.json` count them. The steps after the start take as many
operations as before; [performance.md](performance.md#changes-that-must-not-slow-down-other-models)
has the measured times.

In 1620 links between two reactors (100 V to 50 kV, 0.1 to 10 mH, 10 µF to 0.1 F, h = 1 to 100 µs,
both methods, three orders of the components) the row of t = 0 was off by up to 42 % of the source
voltage with the first solution alone, and is within 1e-15 of it; under the trapezoidal rule the
voltage to gnd no longer swings. The same holds with a current source as the load: in 864 links (400
to 1500 V, 50 to 1000 A, no resistance or a bleeder of 10 kΩ to 1 MΩ, every order of the components)
852 were off by more than 1e-3 of the source voltage, by up to 68 %, and none is, with 3.5e-8 at
most. Of 15 037 random dc circuits, compared with their exact solution in every voltage and current
of every row, 1272 were off by more than 1e-3 (of the own value, at least 1e-3 of the largest of the
circuit) without W220 with the first solution alone, and 58 are; of 2979 without a resistance below
1 kΩ, 341 were and 100 are. Three things remain:

- The states are doubles. A node that only inductances and current sources reach has a voltage of
  about 1e-16·L·I/ε, where I is the largest current that passes it (2 mV beside 17 kA with 1 mH at
  h = 1 µs), and a loop of capacitances and voltage sources a current of about 1e-16·C·V/ε, where V
  is not the voltage of the capacitance but the largest node voltage of the connected part (4 µA
  with 0.18 mF at 1000 V and h = 1 µs; 73 A with 6.7 mF at 2.2 kV beside a node at 12.8 MV and h =
  0.1 µs).
- The regular steps have the same rounding with h in place of ε: for LC/h² of 1e9 the voltage to
  gnd is uncertain by 4e-6 of the largest voltage, and a current of some µA beside 1 F at 1 µs is not
  resolved.
- Which of two values of this size comes out depends on the order of the components. In 56 of the
  15 037 circuits a quantity is further off than with the first solution alone; over every rotation
  of the components, both methods and both linear solvers, 4 of them stay so, by at most 3.5 µA.

For the trapezoidal rule, which needs the derivatives at `t = 0+`, a first such solution,
with the sources at 0, takes up any jump caused by initial conditions that contradict the
sources and is kept as the state at t = 0; a second one, with the sources at ε and not kept,
yields the derivatives. A wrong derivative here is never damped by the trapezoidal rule: it
alternates in sign from step to step for the whole run (this happened before version 0.3,
when both solutions took the sources at 0, to the current of a capacitor across a sine
source).

Where the first one takes up a jump, the rounding of its large numbers stays in the states,
and the second one multiplies it by C/ε or L/ε (#156): −40 kA and +41 kA from step to step
in place of 420 A through 1.7 mF between a dc source and a sine source, +2347 V and −2349 V
in place of −1.26 V beside an inductor at 0 A in series with a current source. A part took
up such a jump where the solutions of the two stages differ in the voltage i·ε/C that the
current of a capacitance moves it by over the stage by more than 1e-3 of the largest voltage
of the connected set, or in a node voltage by more than that voltage itself (a jump of the
current of an inductance gives L·Δi/ε there; an operating point that takes another segment
in the second stage moves a node voltage by less), and in either by more than 1e3 times the
rounding that a set without a voltage is allowed above. The two stages are then solved again
with the second solution in the first one: both circuits are within 3e-6 of the discrete equations solved in
60 digits. A start that fits the sources (the steady state, initial values that agree with
them) has no jump and is solved as before, to the last bit.

Before that solution, time-controlled actions at t = 0 take effect and the diode states
are settled for the initial conditions (as at any grid point with a switching action,
below). The controls are then evaluated on the `t = 0+` solution; if they turn a
controlled switch on, the diode states are settled again and `t = 0+` is solved again.

## Switching elements

- **Time-controlled switch** (`switch`): ideal by default (0 Ω closed, open circuit when
  open). From format `"0.13"`, optional `on_resistance_ohm` (`>= 0`, default `0`) and
  `off_resistance_ohm` (`> on_resistance_ohm`, finite; omit for ideal open) may be given
  independently: when `on_resistance_ohm == 0` (the default), the switch keeps a
  branch-current unknown (`V(a) - V(b) = 0` closed; `i_aux = 0` plus conductance
  `1/off_resistance_ohm` when open if `off_resistance_ohm` is set); when
  `on_resistance_ohm > 0`, it stamps a pure conductance (`1/on_resistance_ohm` closed,
  `1/off_resistance_ohm` or nothing open) without a branch-current unknown. Its state
  is decided at grid points. An action takes effect at the first grid point at or after
  its time, after the output of that grid point. With `open_at_current_zero`, the switch
  opens at the first grid point after the opening command at which the current has
  changed sign (or is negligible: below 1e-9 of its peak since closing, or 1e-12 A). The
  current interrupted is reported in the run summary.
  A switch still waiting for its current zero at the end of the run gives warning W221.
  A switch commanded by a control signal (`command`, format `"0.16"`) takes the command
  from the signal read at the start of the step (and, with `"interpolated"`, at the instant
  within the step at which its preview crosses 0.5, as a gate), and otherwise acts as
  above. With `close_at_voltage_zero` a closing command waits, as an opening does, for a
  zero of the voltage across the contact: a change of sign since the command, or a voltage
  below 1e-9 of its peak since the contact opened (or 1e-12 V).
- **Step source** (a `step` waveform): the value of the source is a state, changed like a
  switch at the first grid point at or after `time_s`, after the output of that grid point.
  Read as a function of time, the step would already be seen by the stage that ends at
  that grid point, while the stage before it (2S-DIRK) or the derivative of the last step
  (trapezoidal rule) still belongs to the old value: the response would start 0.29 h
  (2S-DIRK) or 0.5 h (trapezoidal rule) early, an error of first order in h. As an action,
  the step also gets the two backward-Euler half steps of the trapezoidal rule.
- **Diode** (`diode`) and **controlled switch** (`controlled_switch`): a conductance
  `1/on_resistance_ohm` or `1/off_resistance_ohm` (defaults 1e-3 Ω and 1e6 Ω). They are not
  ideal on purpose:
  - With 0 Ω, the trial state at the instant a buck converter's switch turns on (switch and
    freewheeling diode both conducting) shorts the source through two ideal conductors; the
    equations are singular and give no hint which element must change. With a finite
    resistance the trial solution carries a large negative diode current, which says so.
    The same holds for a switch with an antiparallel diode.
  - With an open circuit, the DC side of a diode bridge floats whenever every diode blocks
    (at t = 0 with a sine source, for example), and the equations are singular. A finite
    blocking resistance fixes its potential, as stray capacitances do in reality.
  - The ratio 1e9 of the defaults is well within the dense LU with scaled pivoting
    (threshold 1e-13).
- A controlled switch is on while its gate signal is >= 0.5. The value computed at a grid
  point decides the state over the following step; before the first step the switch is
  off.
- **Thyristor** (`thyristor`): a diode with the same two conductances whose turn-on needs
  its gate. While the gate signal is >= 0.5 the thyristor is *fired*, and a blocking
  thyristor that is fired is contradicted by a positive voltage, as a blocking diode;
  one that is not fired never is. A conducting thyristor is contradicted by a negative
  current whatever the gate, as a diode. Its state is therefore one of the diode states
  below and settled with them. When the gate fires a thyristor whose voltage at the end of
  the last step (or part) was positive, the diode states are settled at once, as after a
  switching action, and the trial solution turns it on. A gate that fires during a
  negative voltage turns it on at the zero crossing of the voltage, if the gate still
  fires it then. No holding current. At t = 0 the solution before the
  controls are first evaluated is solved again after them (as for every element that
  reads a signal); no `t = 0+` solution (before or after the controls) counts toward the
  peaks used for the thresholds of the diode states.
- **Turn-off time of a thyristor** (`turn_off_time_s`, format `"0.14"`): after its current
  has fallen to zero a thyristor needs the turn-off time t_q before it can block a forward
  voltage; a forward voltage within t_q turns it on again without a gate signal, which is
  a commutation failure [Mohan, Undeland, Robbins; Rashid]. The solver tells the thyristor
  the time of every grid point and every instant within a step at which states change. A
  thyristor that conducted at the end of the last committed stage and turns off at time
  t_off is *recovering* while t − t_off < t_q: within that time it is contradicted by a
  positive voltage as a fired one is (at a grid point, by the logic of the diode states;
  with `"switching": "interpolated"`, by its zero-crossing function, the reverse voltage,
  so that it turns on again at the zero crossing of the voltage). A crossing that the
  solver places after t_off + t_q leaves it blocking. When the current ends some time after an
  action, t_off is about that time and not the action ([below](#gaps-are-decided-last)). A
  turn-off that only a trial of the diode logic made (on and off again within the settling at one
  instant, never committed as conducting) starts no turn-off time. t_q = 0 is the thyristor without the field, bit
  for bit. The boundary is exact: in `crates/openkeito-core/tests/thyristor_turn_off.rs`
  the forward voltage comes 3 ms (on the grid) or 3.03 ms (within steps) after the
  turn-off, and t_q one nanosecond longer turns the thyristor on again at that instant
  while one nanosecond shorter leaves it blocking, under both methods. The reverse
  recovery current is not represented.
- **Controlled resistor** (`controlled_resistor`, format `"0.14"`): a conductance 1/R
  with R the control signal at the last grid point, limited to its bounds, held over the
  step as the state of a controlled switch is. A change of R is handled as a switching
  action without an event (`Restamped`): the matrix of its part is factorized again, the
  diode states are settled, and the step has the stages that follow an action. Under the
  trapezoidal rule these are the two backward-Euler half steps: the rule integrates with
  the derivatives of the states at the start of the step, and those of the old matrix are
  wrong after a jump of R. A capacitor of 1 µF charged to 100 V that discharges through
  1 kΩ and then 250 Ω (a jump at 1 ms) is off by 0.54 V at h = 10 µs when the step after
  the jump keeps the regular trapezoidal stage (the stale derivative, an error proportional
  to h); with the half steps it is within 1.4e-2 V of the two exponentials (3.5e-3 V at
  5 µs), and under 2S-DIRK, whose first stage needs no derivative, within 9.4e-4 V
  (2.3e-4 V). Where R changes at every step, the trapezoidal rule is therefore backward Euler with
  half the step. At ω it sees s = (1 − e^(−jωh/2))/(h/2) = jω + ω²h/4 + … in place of jω, so that an
  inductance gets the series resistance ωL · ωh/4: the current of 1 Ω and 10 Ω of reactance at
  50 Hz and 100 µs is within 1e-4 of that of 1.079 Ω, 7.8e-3 from the right one
  (`crates/openkeito-core/tests/backward_euler_warning.rs`). W279 tells of it where more than half
  of the steps are such ([model.md](model.md#diagnostics)). Two values of R at grid points give the
  bits of a `controlled_switch` with these resistances, under both methods and both kinds
  of switching. A resistance that changes continuously, R(t) = R0 (1 + t/τ) in series with
  an inductance, is held over each step, so the current approaches the closed form
  I0 exp(−(R0/L)(t + t²/(2τ))) to first order in h (the error halves with the step:
  5.5e-4, 2.8e-4 and 1.4e-4 of I0 at 4, 2 and 1 µs for R0 = 10 Ω, τ = 1 ms, L = 10 mH). In the phasor solutions (steady
  state, frequency scan) R is `initial_resistance_ohm`.

## Diode states

The states of all switching elements are constant over a time step: both 2S-DIRK stages
use the same matrix. A diode state is judged at the end of a step only, on the
solution of the last stage (the solution at the grid point; the method is stiffly
accurate). With `"switching": "grid"` the value of the first stage (t + γh) is not judged: when
the true switching instant lies between the two stages, no constant state agrees with both, and
judging both would make the state go back and forth. With `"interpolated"` the step is split at
that instant, and the first stage is looked at too
([below](#switching-instants-within-a-step)). 2S-DIRK's first stage does not use the derivative
of the previous step (c = 0), so a change of state at a step boundary needs no special
treatment.

At every grid point t_k:

1. A diode contradicted by the solution at t_k (conducting with a current below
   `-ε_i`, or blocking with a voltage above `ε_v`) changes its state now, after the output
   of t_k. Like the time-controlled switch opening at a current zero, this is up to one
   step late; the row at t_k can show the diode current up to `|di/dt|·h` below zero.
2. Time-controlled switches and controlled switches take their actions; thyristors read
   their gate signals (fired, not fired).
3. If any state changed, the diode states are settled: the circuit is solved with one
   backward-Euler step of length 1/alpha (γh for 2S-DIRK, h/2 for the trapezoidal rule)
   that is not kept; the states of inductors and capacitors stay as they are. Every
   contradicted diode is changed and the solution repeated, until no diode is
   contradicted. The open [gaps](#arresters-with-a-series-gap) come last, because a gap does
   not go back once it has sparked over ([below](#gaps-are-decided-last)). Backward Euler is used because it damps fast modes without changing their
   sign. The sources of this step are those at its end: at a zero crossing the voltage or
   the current is zero and only what follows decides the state (ADR 0016 has the exception,
   [below](#switching-instants-within-a-step)). Beside a line they can answer for another wave
   than that of the rows: a line gives each stage of a step the waves of the same stage one
   travel time back, this solution reads those of the first stages, and after a jump they can
   stay apart from those of the ends of the steps for as long as the wave runs to and fro. With
   `"switching": "grid"` a diode can then be contradicted by every row and closed again at
   every grid point. Its state is the same after the settling as before, so no event is written
   (#443). With diodes at the end of a line, use `"interpolated"`. When a switch opens while an inductor
   carries current, the current that is forced
   into blocking resistances shows up as the large voltage it drives, which turns the
   freewheeling diode on. A settling solution with a much shorter interval would make the
   equations ill-conditioned (a capacitor conductance of 1e8 S or more against 1e-6 S of
   blocking resistance on a floating DC side).
4. The step is solved with the regular stages, or, after an action, as described below.

Simultaneous changes (four diodes of a bridge at a zero crossing) are made at once. If a
combination of states comes back within one grid point, the solver changes only the
contradicted diode with the least index from then on (the least-index rule for linear
complementarity problems [Murty]). If a combination comes back again, or after
`20 + 2·(number of diodes)` solutions, the run stops with E202 and names the diodes that
kept changing.

Thresholds: `ε_v` and `ε_i` are 1e-6 of the largest node voltage and the largest current
(sources, ideal-closed switches, diodes) of the time steps completed so far (excluding the
`t = 0+` solution, whose negligible interval ε turns inconsistent initial conditions into
artificial impulse spikes, and excluding the steps that are solved in
[short parts](#overshoots-into-a-one-way-element)), and never less than 1e-12 V and 1e-12 A (a circuit that is
still at rest has no peaks yet). When 1e-14 times the condition estimate κ of the LU (the
reciprocal of its smallest scaled pivot) is larger than 1e-6, the voltage threshold of a
diode, a thyristor or a gap grows with it: 1e-14 κ multiplies the larger potential of the
two terminals of that element in the present solution,
`ε_v,e = max(ε_v, 1e-14 κ max(|V_a|, |V_b|))` (ADR 0011). Where that part alone keeps an
element in its state, the rounding of its voltage is measured and takes its place
([below](#where-the-rounding-part-alone-holds-a-state)). `ε_i` does not grow with κ
(ADR 0013): the rounding that κ measures in a floating part lies in its common potential,
which moves both terminals of a conducting element together, not in the current through it.
In a divided circuit whose parts take their own switching actions, each part tracks its own
running peaks and uses its own factors' condition estimate (ADR 0009). Peaks of the run
rather than the present solution, because at a commutation every current of the circuit
can be near zero at once; the condition estimate covers rounding in the weakly fixed
potential of a floating part of the circuit. That rounding is relative to the potentials of
the floating part, not to the largest voltage of the circuit. A secondary winding of 5 V
that reaches gnd only through stray capacitances of 2e-14 F, beside a primary of 100 kV,
has κ = 7.3e9 (2S-DIRK) and 1.26e10 (trapezoidal) at 10 µs; at its gate, 1e-14 κ times the
59 kV that the primary has reached is 4.3 V and 7.4 V, above the forward voltage of 2.9 V
of its thyristor, which the former threshold kept blocking for the whole run, while 1e-14 κ
times the potentials of the secondary (a few volts) is below 1 mV (#309;
`crates/openkeito-core/tests/floating_secondary.rs`). κ grows as `time_step_s / C` for such
a part. With 2e-15 F the same secondary reaches κ = 1.26e11 (2S-DIRK) and 2.1e11
(trapezoidal); when `ε_i` was 1e-14 κ times the largest current, its thyristor was not
cut within the step of its current zero: with `grid` at the next grid point, at −1.6 A, and
with `interpolated` at the grid point that ends that step, at −0.28 A (ADR 0013). With 1e-6 of the largest current it opens at the
same instant as with the secondary held at gnd, under both methods, both kinds of switching
and in a divided circuit, and the currents of its conducting elements change by about
1e-11 A when the solution is refined (#313). At the slopes of switching circuits these
thresholds move a decision by nanoseconds, far less than a step.

#### Where the rounding part alone holds a state

κ follows the weakest place of the circuit (of the part, in a divided one), which can lie away
from the element: 5e-7 Ω between two inductances widened the threshold of a gap of 2 V at 40 kV to 2.6 V, and
its sparkover at 3.1 V was missed (#391). So the elements are looked for that `ε_v,e` leaves in their
state and `ε_v` would change. Where there are none, nothing more is done. For each of them the
rounding of its voltage v = cᵀx is measured ([ADR 0032](adr/0032-measure-the-rounding-where-it-alone-holds-a-state.md)):
with Aᵀy = c and the residual r = b − Ax of twice the precision,

    |yᵀr| + 4ε Σ|yᵢ| (|A||x| + |b|)ᵢ

is the error of v in this solution and the rounding of the entries and of the right-hand side, the
componentwise condition of this one voltage (Arioli, Demmel, Duff 1989). A common potential that
the equations fix only weakly drops out of y. The largest of these measures, relative to the
potentials of the terminals, replaces 1e-14 κ where it is smaller. The solution does not change.

The measure bounds the rounding of one solution. It does not see the errors that the states of
inductances and capacitances have gathered over the steps: they are in b. Over whole runs, compared with a
solution of 200 bits, the error of the voltages passed the measure in about half of the circuits built for
it, and the threshold in 14 of 1,541, as the former one did in nearly the same circuits. 1e-6 of
the largest voltage of the run stays the least threshold: a thyristor with 3 V forward on a secondary at 1e7 V
does not fire, and no warning says so.

A run can also stop where it went on before, because the right state meets a limit of its own
(E200, E202, E208). In 8,500 random circuits made hard on purpose (no measure of how often it happens in ordinary
models) 101 did; 100 of them had been wrong before, and one had been right. It takes a resistance
of the order of nanoohms between inductances, or a part that floats at tens to hundreds of kilovolts
on stray capacitances below about 1e-12 F alone. Take a larger resistance, or put in the real
capacitance or resistance to gnd (this should avoid it; it has not been tried systematically).

Elements in series at a high potential can get more actions than before, although the number falls
in all: the narrower threshold closes one earlier, and the gathered error of the solution opens it again. Where
the currents of elements in series, such as a gap and a diode, come to zero at the same time, the equations can
hold whichever opens first, and the run can settle on either order.

A diode or a fired thyristor whose forward voltage lies above `ε_v` but not above its
`ε_v,e` at 10 grid points in a row is held blocking by rounding alone: the run warns with
W274 (the element, the first instant, its forward voltage and the two thresholds). Its
part of the circuit needs a resistance to gnd whose conductance is well above
`C / time_step_s` of its small capacitances, larger capacitances, or a shorter step.

A [gap](#arresters-with-a-series-gap) that this rounding alone holds open is reported by the
same warning (#391). It conducts on once it has sparked over, so one solution beyond its
sparkover voltage is enough to miss a sparkover. The warning comes when the voltage falls below
the sparkover voltage again while the gap is open, after 10 grid points in a row, or when the
run ends meanwhile. The trial solutions that settle the states after an action count too: a gap
can be beyond its voltage there alone. A gap that sparks over at one of the next steps is late
and not reported. A conducting gap that this rounding keeps from clearing carries a reverse
current until it clears, and is reported at the first grid point. The last row of a run is not
looked at: the states are checked at the start of the next step.

**A run without W274 is not thereby right.** The warning tells only of states that this rounding held.
It does not see an element that 1e-6 of the largest voltage holds, one that is a few steps late,
or a solution whose gathered error is larger than the threshold. In 7,500 of the random circuits above
623 runs were off by more than 5 % of the largest voltage, and 577 of these had no W274; most have other causes than this
threshold. In a badly conditioned circuit compare with a run whose small resistances and stray
capacitances are larger ([ADR 0032](adr/0032-measure-the-rounding-where-it-alone-holds-a-state.md)).

### The trial at t = 0+

The trial solution that settles the diodes at `t = 0+` is kept for nothing else. Every matrix of it is
examined for a unique solution, whatever its pivots, with the limit 1e12 of a part that sums solve. Where one is
refused, rounding alone can fix its solution, often with the wrong sign, and the states would follow it: a gap of 100 V
sparked over with no source above 70 V (#412, `tests/sums_at_start.rs`). There the states follow the solution by
[sums of the node equations](#nodes-that-a-small-resistance-joins-and-that-little-else-holds)
([ADR 0040](adr/0040-settle-the-start-by-sums-where-rounding-hides-the-solution.md)). Where the sums give none
either, the nodal solution stays, without a warning.

The controls act between two such solutions. When the first has none with the states found in this way, the
controls and the gates of thyristors are given the nodal one, and everything else of it is dropped. The run then goes on
with W226. If the controls change nothing, no second solution follows, and the run ends with the error.

### Gaps are decided last

A diode that the settling changes wrongly is contradicted in the next solution and changes
back. A gap that sparked over conducts on until its current comes to zero, whatever voltage
sparked it over. The states are therefore settled in an order (#359,
[ADR 0025](adr/0025-decide-a-gap-last-and-over-a-short-time.md)), with both kinds of switching:

- While another element is contradicted, the gaps wait. A diode that clamps a bus conducts
  before a gap on that bus is asked.
- Of several gaps beyond their sparkover voltages, the one that reaches it first sparks over,
  and the others are judged by the solution after that. The instants are those of straight
  lines through the voltages at the ends of the last steps and in the present solution. Gaps
  within 1e-9 of a step of each other spark over together.
- When a gap had to wait, the gaps that are still open are asked again. Within the trial step
  the current of the diode can charge a capacitor whose voltage cannot jump at the action, so
  that the gap has its full voltage at first and little at the end. The states are settled
  again with trial steps shorter by a factor of 4 each, always down to 1e-6 of the step. A gap
  that sparks over does not end the search: another one can lie beside a smaller capacitor, or
  in a circuit of its own. It is held until time moves on, so that a shorter trial does not
  take it back. A trial at which no states hold is passed over; one whose matrix is refused in a part that
  [sums solved at `t = 0+`](#nodes-that-a-small-resistance-joins-and-that-little-else-holds) ends the
  run with E208, because the gap that could not be asked may have to spark over. In the end the states and the
  solution are those of the last trial in which a gap sparked over, or those found before when
  none did. All this is done only when something acted at which a voltage can jump: an element
  at its time or on its signal, or a sparkover.
- The trial steps may be shorter than the shortest part of a step
  ([below](#switching-instants-within-a-step)), which grows to 5 % of the step in a poorly
  conditioned circuit. Nothing of a trial solution is kept but the states, and the thresholds
  that decide those follow the condition estimate of the trial matrix itself
  ([above](#diode-states)). With a contact of micro-ohms that estimate even falls in the
  shorter trials. In a floating circuit it grows; a gap that this alone leaves open beyond its
  sparkover voltage is judged by the measured rounding of its voltage
  ([above](#where-the-rounding-part-alone-holds-a-state)). The rounding, found by comparing 163
  floating circuits with the same circuits at gnd, stayed below 1e-9 V up to κ = 1e13, a
  millionth of 1e-14 κ of the potentials.
- With `interpolated`, the open gaps are asked in the same way when none of them had to wait
  (#326): the sources of the trial step are those at its end, and a gap can be beyond its
  sparkover voltage at the action itself but not there. The circuit is solved with the states
  and the matrix of the trial step, but the sources at the instant. While a gap is beyond its
  voltage in that solution, the trial step was too long for what the sources do, and the next
  shorter one follows; when none is, the search ends. That solution does not decide by itself,
  since it lets a capacitor move on with sources that are over at once. Where its matrix is refused
  because an arrester has left its segment, the gaps are asked once more by sums of node equations
  ([below](#solutions-that-rounding-alone-fixes)). A gap that was beyond
  its sparkover voltage at the instant and sparks over against it in a shorter trial does so
  at a later time, when the source has changed its sign: that trial is passed over. A gap that
  was below it does not count, because the sparkover of another one can put it in reverse.
  After a mere zero crossing no gap is asked. With `grid` only gaps that waited are asked.
- With `interpolated`, a blocking thyristor whose gate fires it, or that has not recovered, is
  asked together with the gaps, its forward voltage in the place of a voltage beyond the
  sparkover voltage (#360). Once fired it conducts on like a gap, so a forward voltage that is
  over at the end of the trial step must not be missed. It does not wait for the other elements
  as a gap does: fired wrongly, it has a reverse current and changes back.
- With `interpolated`, a conducting thyristor whose gate is off is asked with shorter trial steps,
  too, whether its current ends (#397,
  [ADR 0031](adr/0031-ask-a-conducting-thyristor-over-a-short-time.md)). A capacitor that commutates
  it can be empty long before the end of the trial step, and the thyristor would conduct on, in a leg
  together with the other arm to the end of the run. The trial steps then end before the next
  command, which can be what keeps the thyristor conducting (a longer one is taken when the matrix is
  refused; the change of an input of a `timer` that counts from the instant is a command, too); one
  that is fired changes before one whose current ends; and a trial counts only when it ends the current
  from the states before the instant as well. The trials go down to 1e-4 of the step, and are left out
  where the current changes slowly. The turn-off time counts from the zero of
  the line through the current before the action and that at the end of the longest trial step that
  does not end it. None of this is done in a part that
  [`t = 0+` solved by sums](#nodes-that-a-small-resistance-joins-and-that-little-else-holds), where the
  refused matrix of a trial would end the run: such a thyristor can conduct on as before to the end of the
  run, and no warning tells of it. When the switching is solved over the whole circuit
  (`solver.switching_by_parts` is `false`), one such part leaves the thyristors of all parts unasked.
  A thyristor can also be put out wrongly, without a warning of its own: when a contact that waits for a
  zero of its current (`open_at_current_zero`) lies in the way of the commutating current and should
  open first, with smaller steps, too (#466); and, where the snubbers are fast against the step, when the
  firing of another arm of a bridge takes its current nearly to zero (a third to a quarter of the step
  was right, #468). W278 tells of either only where the reversal is found to be shorter than 5 µs (below).
  When a thyristor is fired again within the step in which it went out, the row right after
  can be far off (#467). The trial steps cost time: a step took 8 % longer in one bridge of thyristors, 43 %
  in 16 bridges on one bus and 53 % in 4 bridges on one bus with an RC snubber at every thyristor
  ([ADR 0031](adr/0031-ask-a-conducting-thyristor-over-a-short-time.md), #475). These times are from before
  [ADR 0055](adr/0055-keep-the-order-of-the-entries-and-the-vectors-of-the-sparse-factors.md), which makes a
  sparse factorization cheaper; in instructions, 16 bridges and the 4 with snubbers still take 19 % and
  17 % more than without the trial steps. The times have not been measured again.
- For the voltage of a capacitor behind one time constant and a source that falls, a step of
  backward Euler with the source at its end never passes the peak: from v₀ it gives (v₀ +
  kE)/(1 + k), with k the step over the time constant and E the source at the end, and the true
  voltage at the end is at least e⁻ᵏv₀ + (1 − e⁻ᵏ)E, which is not less when E > v₀; otherwise
  the trial lies below v₀. With several time constants it passes the peak rarely and by about 1
  %. At a node that the source reaches directly, or beside a sharp peak of the source within
  the step, it can pass it by more.
- W278 tells of the conducting thyristors that a shorter trial step put out although their current was in reverse
  for less than 5 µs, unless their turn-off time is as long as the reversal (#487). The length comes
  from what is solved anyway: with i₀ the current before the instant and i₁ that at the end of T₁, the
  longest trial step that does not end it, it is T₁ (1 − i₁/i₀), but no less than the trial step that ends
  the current and no more than T₁. A trial step is one step of backward Euler, so (i₀ − i₁) T₁ is the
  charge that the circuit takes from the thyristor, and the reversal lasts until i₀ has brought as much. For
  a capacitor with the voltage V that takes a steady current over it is C V/i₀, which is exact. A
  snubber of the time constant τ takes K e^(−t/τ), and in one step of backward Euler
  K/(1 + T₁/τ), which is more: the estimate is then too long, and a reversal of 3 or 4 µs can go
  unreported. Nothing is solved for this, and no result changes. An arm put out by the first trial
  step is not measured so. That step is the first stage: 0.29 of the time step with 2S-DIRK and half of
  it with the trapezoidal rule, less after a command within the step.
- **The voltage of the thyristor tells of the others** (#493). After each part of a step that is kept, a thyristor that went
  out at the start of the part, or since, looks at its voltage at the end of the part. The time counts from the start of the
  part in which it blocked first, or from the end of its current where a capacitor ended that later, until the voltage is
  forward again: on the line between the two ends of the part in which it changes sign. When it is forward at the end
  of every part for 5 µs, the reversal lay within the first part, and the length of that part takes its place; the sign alone
  says nothing in the parts of some nanoseconds after the zero, where it is that of the rounding. Forward is a voltage
  above 1e-6 of the largest so far, as for a thyristor that is fired. A gate signal ends the watch, as the thyristor need not
  block then. What is shorter than 5 µs, and longer than the turn-off time, counts for W278, once with what a trial step
  counted at the same instant. Nothing is solved, and no result, event or count changes. With steps longer than 5 µs a
  reversal within one part has no length but that of the part, and is left to the trial steps. The line between the ends
  of a part is right to the second order of its length where the voltage is smooth, and can be up to a part off where it
  jumps: a forward voltage that the action of another element brings back within the part seems to come later, so that a
  reversal below 5 µs can go unreported with steps of 2 to 5 µs, and a smooth one a little above 5 µs can be reported with steps of
  5 µs or more ([model.md](model.md#diagnostics) has the counts). A shallow reversal within one part, at whose end the current is
  forward again, does not put the thyristor out, and nothing tells of it. With `grid` nothing is
  measured, because both ends of the time are up to a step late ([model.md](model.md#diagnostics)).
- A gap that is beyond its voltage in the solution at a grid point, and has to wait there, is
  settled with the sources at the grid point instead of those at the end of the trial step,
  at which they can have fallen again.
- When no states hold in this order, all contradicted elements change at once.

On random circuits built for this case (10 µs, judged against 20 ns; arresters in series and
side by side, dc buses behind rectifiers, line ends) the gaps that spark over falsely fell from
184 to 20 of 2680 circuits (2S-DIRK) and from 195 to 12 (trapezoidal rule) with `interpolated`,
and from 101 to 9 and from 89 to 6 of 1152 with `grid`. In 397 circuits with two or three gaps,
each beside a diode that charges a capacitor of its own size, the missed sparkovers went from
89 to 86 and from 101 to 86 (`interpolated`), and from 97 to 1 and from 107 to 1 (`grid`). In
356 circuits with such gaps and a contact of 1 µΩ in front of 10 pF, the wrong ones went from
87 to 51 and from 99 to 52 (`interpolated`). Of 1232 thyristors in random circuits whose
sources reverse within a step after the action, 62 (2S-DIRK) and 108 (trapezoidal rule) were
missed at 10 µs before they were asked, and 0 and 1 since.

Limits, all without a warning but the stops with E202:

- The straight lines can give the wrong order where two gaps are reached almost together:
  0.01 µs apart in the case found, which a shorter step did not mend.
- A few circuits are newly wrong: 1 (2S-DIRK) and 3 (trapezoidal rule) of the 2680, and 7 and 3
  of the 1152 with `grid`. The latter come from the coarse step: 9 of the 10 agree with the
  reference from 2 µs on, the last from 0.5 µs on. Compare with a shorter step.
- A gap that waited at a grid point, and is below its voltage once the other elements have
  changed there, is not asked again with shorter trial steps. A sparkover at a grid point can so
  be missed; in the case found 5 µs instead of 10 µs mended it.
- A gap whose voltage passes its sparkover voltage only between two of the trial steps, or for
  less than the shortest of them, is not found. Neither is one whose circuit has no states that
  hold at the trial steps it would need.
- A thyristor whose voltage turns forward only shortly after the action can be fired at the
  action by a shorter trial step, and goes out again within some nanoseconds (1 to 25 ns in 2 of
  1099 circuits with a gap that waits and a thyristor).
- With `grid` a thyristor is not asked again: a forward voltage at the action that is over within
  the trial step does not fire it, and a reverse current that is over does not put it out.
- A conducting thyristor whose own gate ends after the action but before a forward voltage returns
  (0.0005 to 0.015 of a step in the circuits found) is not asked: at the action it is still fired,
  and the end of a gate does not settle the states again (#418). Nor is one whose current begins to
  fall slowly (#419). A leg can then conduct through both arms to the end of the run. Where a
  forward voltage returns within the turn-off time and the part of the step after the action, or the
  current ends shortly before the next command, the answer can be wrong either way (#420). Compare
  with another time step.
- A gap that had to wait and passes its sparkover voltage only some nanoseconds to microseconds
  after the action, while the capacitor behind the diode is charged, can be missed although it
  has the voltage for much longer than the shortest trial step (5 ns to 17 µs in the circuits
  of an independent review). Compare with a shorter step.
- A gap that has to wait for the first time in one of the shorter trial steps is not asked down
  to the shortest one, but only while a gap is beyond its voltage with the sources at the
  instant. Going on in 7200 random circuits mended 2 and spoiled 3.
- With `interpolated`, a gap that sparks over and clears again within a small part of the step
  can be taken as cleared at the instant of the sparkover; `events.csv` then shows neither. It
  can also stay closed, because its current zero is not seen.
- Gaps that spark over and clear many times within a small part of a step can reach the limit
  of instants (W270); the rest of the step then has no further action.
- A gap beside a diode that conducted already before the action does not wait, and is not
  asked again. Where the diode charges a capacitance behind the gap much faster than the step,
  the sparkover is missed, as before: 226 of 1072 runs built for it (`grid`: 242).
- In a circuit that floats at a voltage far above its own, the thresholds were wide (1e-14 κ of
  its potentials, [above](#diode-states)), also that of the diode that should clamp the bus: it
  could stay open, and the gap beside it then sparked over falsely. Behind a transformer whose
  primary side floated at 8e4 to 9e7 V, 12 of 335 circuits of an independent review did so (274
  before #359). Since #391 the rounding is measured there; the 335 have not been run again. 1e-6 of the
  potential stays.
- Circuits with dependent sources that produce energy can stop with E202 where they did not
  before, and the other way round (32 and 78 of 41 600 runs of the prototype). So can a
  rectifier with gaps on its dc bus: in 500 random ones none did, but near the one circuit
  found it is frequent (values within ±40 %, 2S-DIRK: 71 new stops of 150 at 10 µs, 11 at 5 µs,
  1 at 2 µs). Take a shorter step.
- A contact that cuts the current of a coil with a free-wheeling diode: when the path of the
  diode has a small inductance, the voltage passes the sparkover voltage of a gap across the
  contact for picoseconds only, and the gap no longer sparks over. The model leaves out where
  that current goes: put the stray capacitance of the coil into it (with 10 pF or 100 pF none of
  the 14 circuits looked at sparked over; with 1 pF two did).

### The step after an action

- **Trapezoidal rule**: the step that follows any action is replaced by two backward-Euler
  half steps, which use the same matrix (critical damping adjustment [Marti, Lin]). After an
  action within a step they cover only the rest of it, and the parts that start less than two time
  steps after the action then take the three stages of the
  [next section](#the-steps-after-a-corner-of-a-source-waveform) (#363).
- **2S-DIRK** continues over an action without change: it is L-stable and does not use the
  derivative from before the action. One exception: when a diode stops conducting because
  its current crossed zero (step 1 above), it cuts a current of up to `|di/dt|·h`. If an
  inductor carried it, the current now decays through the blocking resistances, a mode far
  faster than the step (h·R_off/L of 10^4 in a 10 kHz buck converter). The stability
  function of 2S-DIRK tends to zero from below there (`R(z) ≈ (1-2γ)/(γ² z)`), so the mode
  changes sign once and, multiplied by R_off, forward-biases the diode again: the diode
  would conduct and block in turn through the whole idle interval of a converter in
  discontinuous conduction (33 changes per period in the test, and an average output 1.6 %
  too low). That step is therefore solved with two backward-Euler half steps, which damp
  the mode without a change of sign. Without a capacitance at that
  node the circuit varies slowly at a current zero, so the first-order error of this one
  step is small. With a snubber or a stray capacitance C there, the coil L swings with it
  once the diode is open, with ω = 1/√(L·C). The half steps then take part of the first
  swing (#522). What the mean values depend on most is the phase: in each step of h the
  swing falls behind by about 0.04·(ωh)³ rad with 2S-DIRK, which adds up to 1.4° in a
  period of 20 steps, and by (ωh)³/12 with the trapezoidal rule. The next pulse then
  starts from another current (#525).
  The swing that the half steps take away matters by itself where it decides when, or
  whether, the next diode closes, as in a dual active bridge with snubbers (#522, #530): the
  mean current of the coil or the power is then off, without a warning. In random dual
  active bridges with 50 to 200 steps in a switching period 75 of 4,800 runs were off by
  more than 1 %, other causes included, the largest by 24 %; at light load (a phase shift of
  0.5 to 4 % of the period) 253 of 1,200 were, the error of the power taken as a share of
  the power transferred. Take h of at most 0.1·√(L·C), and 0.05·√(L·C) at light load: none
  of 1,600 and none of 600 runs with these steps was off by more than 1 % (the largest by
  0.6 % and 0.9 %). With 0.2·√(L·C) it was 1 of 1,600 (by 2.1 %), with 0.14·√(L·C) also 1 of
  1,600 (by 3.0 %), and at light load with 0.2·√(L·C) 12 of 400 (by up to 12 %). L is the
  whole inductance in series between the two bridges, the leakage of the transformer plus an
  external coil. C is the sum of the capacitances of the two devices of one leg. Refer both
  to the same side of the transformer (a capacitance on side 2 counts (N2/N1)² times on side
  1), and take the bridge with the smaller C; if only one bridge has capacitances, take that
  one. When both legs of a bridge swing at once, as they usually do, the period seen in the
  waveform is 2π√(L·C/2): 0.1·√(L·C) is then about 44 steps in it. That half the step gives
  the same result does not show that it is right: one bridge was off by 8.6 % with 50 steps
  and with 100, and another by 5.5 % with 50, 100 and 200. The step after the opening keeps
  its half steps: with 2S-DIRK stages in their place 77 of 4,840 random runs came within 1 %
  and 12 others went beyond it, most of them converters near or in discontinuous conduction,
  and single runs took up to 3.2 times as many factorizations.
- **Both methods, after a gap sparks over**: backward-Euler half steps over a whole time step
  ([arresters with a series gap](#arresters-with-a-series-gap)).
- **Both methods, after an instant without an action in a step in which the states were
  settled again at one instant** (#318, [below](#switching-instants-within-a-step)):
  backward-Euler half steps in the rest of the step, and under the trapezoidal rule also in
  the whole step after it. After a corner of a source waveform the trapezoidal rule takes
  the three stages of the [next section](#the-steps-after-a-corner-of-a-source-waveform) in
  place of these half steps (ADR 0022). Such an instant is a corner of a source waveform, or
  a change of a gate or another signal that changes no state. At a corner the current of a
  capacitance or the voltage of an inductance jumps, and where the time constant is far
  shorter than the step the trapezoidal rule would ring about the solution and 2S-DIRK
  overshoot it. The half steps take energy from a resonance in the same matrix as well (at
  20 points per period 0.8 % of its amplitude the first time under 2S-DIRK and 2.9 % under
  the trapezoidal rule, against 0.3 % and 0.2 % without them; the numbers for the
  trapezoidal rule are from before ADR 0022, and hold now where the instant is no corner).
  Under 2S-DIRK the regular stages go on after any other corner, and that overshoot remains
  (the limits below).
- **Trapezoidal rule, after t = 0**: when a component starts from zero state, or t = 0+ was
  solved over a widened interval (W222, above), the step after t = 0 is also taken as two
  backward-Euler half steps. Such a start does not fit the solution. Some parts of the circuit
  then start from a value that does not belong to the solution: a mode far faster than the step
  (a shunt R-L with L/R far below h), or a quantity that the circuit fixes algebraically (the
  current of a capacitor directly across an ideal voltage or the output of a `vcvs`, the
  voltage of an inductor in series with an ideal current). There the stability function of the
  trapezoidal rule is close to −1, so it keeps that error with a change of sign at every step.
  In #195, a load of −30 Mvar of zero state at a 20 kV bus beside a shunt R-L of 3e-7 s at
  50 µs, this was 0.82 to 1.17 of the largest current up to the end of the run; with the half
  steps it is 1.0e-4 to 3.0e-4. A capacitor of zero state behind an inductance alone starts
  from the current of the inductance and does not swing.
  - The step is of first order. An algebraic current keeps its error as a small alternation
    that does not decay: h/4 times the derivative of the current at t = 0. For a capacitor
    directly across a 50 Hz source, where that derivative is largest, this is ωh/4 of the
    amplitude: 3.9e-3 at 50 µs and 7.9e-4 at 10 µs, against 2.1e-5 and 8.2e-7 without the half
    steps. The half steps after an action leave the same.
  - A jump that the first stage at t = 0+ takes up ([start of the run](#start-of-the-run),
    #156) fits the solution after the second solution, and does not take the half steps:
    there they would only leave that alternation.
  - With W222 the half steps remove the error of the start: 1.9e6 A against at most 10.6 A
    of 2S-DIRK, in a capacitor across a `vcvs`. Where the voltage that the `vcvs`
    copies onto the capacitor itself contains an algebraic derivative, the error of the
    trapezoidal rule can still grow from step to step afterwards (the bullet below, W225). Where the start nearly fitted, the half steps can instead seed such
    a growing alternation: in 11 of 132 random circuits of this form whose first step takes
    them, it reached 1 to 143 times the largest value of its column after 0.1 s, where it had
    stayed below 0.03. They are kept there because W222 recommends 2S-DIRK for every such
    circuit, and they lower the error of most of them by one or two orders of magnitude.
  - **Every other start is tried.** A start from rest, from initial values or from the steady
    state in which a source whose value or slope at t = 0 does not fit the start sets off such a
    mode or quantity shows it in the first steps, as an alternation larger than the change of the
    solution. Before the run, a second circuit built from the model (so that nothing of it
    reaches the run: its states, the memory of its machines and controls, its counts and
    events) solves the first two steps of the trapezoidal rule from t = 0, `x0`, `x1`, `x2`. For
    every voltage and current among the unknowns, every node voltage and the current of every
    component, whatever the model records, it takes the alternation
    `a = |x2 − 2 x1 + x0| / 4` and the smooth change `s = |x2 − x0| / 2`, at least 5 % of the
    largest value of its kind in the same zone: what lies between lines. (What happens at one
    end of a line reaches the other a travel time later; the currents of the line itself are
    left out, as the voltages at its ends show the same.) If `a / s` of any of them is above 1,
    the step after t = 0 takes the half steps in that zone and in all that lines join to it. A
    circuit that nothing connects to it, which may lie in the same model, takes the steps that
    it takes alone ([ADR 0038](adr/0038-judge-the-start-by-zone.md)); a control block that
    measures in one and acts in the other connects nothing here, but a
    `vcvs` does, also where only its control side is connected. Where no zone needs them, the run is the run
    without the trial, to the last bit (checked on the 47 examples and 3 benchmark models run
    with the trapezoidal rule, which hold machines, loads and controls: their rows, events,
    warnings and counts are the same, except the three that take the half steps). A circuit
    whose operating points do not settle in the trial, or whose matrix cannot be used there, is
    not judged, nor is what lines join to it: it runs as without the trial, no warning says so, and
    the circuits that nothing connects to it are judged all the same. (Where an element of it
    was [in doubt](#finding-the-segment) in the step of the trial that failed, it takes the half
    steps instead, with what lines join to it. Where
    [t = 0+ solved by sums](#nodes-that-a-small-resistance-joins-and-that-little-else-holds) a part of the
    circuit, at whichever end of its lines, a refused matrix ends the run instead, with E208 or E200,
    unless the circuit takes the half steps anyway or did not settle in the trial before
    that step, at t = 0+ or in the first one; so it does beside an element in doubt.) In the trial,
    operating points that do not settle in 50 solutions without a doubt are therefore not searched further
    ([several elements](#finding-the-segment)): a search that settled them would change runs
    that need no search. A start
    that fits has a ratio of at most 1/4 (a value that starts as t² has exactly that); the
    starts below had 2.3 to 20. The trial costs the build of the circuit once more and two
    steps, and is not made under 2S-DIRK, nor in a model with control DLLs (which it would have
    to load again). The second circuit calls no external controller either (a callback of the
    Python or WebAssembly interface), so an alternation that only the first output of such a
    controller sets off is not found by the trial.
    Within one zone the 5 % still hide a small part beside a large one: 10 V into 1 Ω and
    10 nH beside 10 kV and 3000 A, with 1 MΩ between them, alternates by its whole current at
    10 µs and starts without half steps. Three things still act on circuits that nothing
    connects: a widened t = 0+ (W222) is one interval for the whole model, so that all of it
    takes the half steps; `"partitioning": "off"` solves them as one part, which takes the half
    steps when any of them needs them; so does a step over the whole circuit (a latch with
    `"interpolated"`, a line of one step) when a switching instant or a corner of a source lies
    in its first step. A trial that ends before its first step, because the states of the diodes at
    t = 0 do not settle in it, or with a value that is not finite, judges no circuit.
    At 50 µs, a sine current source through an inductor with 1 MΩ across it, from rest, was off
    from 2S-DIRK at h/50 by 1.5e5 of the largest value in the last 20 rows, and is off by
    0.025 (2S-DIRK at 50 µs: 2.9e-3); a current source of phase 0 by 0.46 and 2.5e-5
    (8.9e-4); the same source with an initial current of the inductor by 1.0e5 and 0.018; the
    circuit of W222 whose steady state itself does not hold (a `vcvs` that reads a capacitor
    floating on 1 GΩ) by 1.0 and 0.018. Of 2480 random circuits of 3 to 6 nodes, the 144 that were
    off by more than 0.05 of the largest value of a column in the last 20 rows, and more than 10
    times 2S-DIRK, are 47; none became so. A start that fits takes no half steps because they
    leave the first-order error above (an alternation of h/4 times the derivative of an
    algebraic current). What the trial does not catch: a start with a ratio below 1 (21 of the
    144 circuits), and the growth of the alternation in a circuit whose quantities are of
    index 3 (the next bullet), which the half steps seed just as the other starts do.
  - **A circuit of index 3 grows an alternation, whatever starts it.** A capacitor whose
    voltage the circuit fixes algebraically (it lies in a loop of ideal voltage sources and the
    output of a `vcvs`) and that voltage itself contains another algebraic derivative, such as
    the voltage of an inductor in a cutset of current sources that the `vcvs` copies onto the
    capacitor: the current of the capacitor is C d²/dt² of what the circuit fixes. The
    trapezoidal rule takes a derivative y = dx/dt of a quantity x that is fixed as
    `y_{n+1} + y_n = (2/h)(x_{n+1} − x_n)`, whose homogeneous solution `b (−1)ⁿ` does not decay
    (the stability function is −1 at infinity). If the inner quantity x holds an alternation
    `a (−1)ⁿ`, the right-hand side of the outer derivative has `(2C/h) · 2a (−1)^{n+1}` at
    every step, exactly the homogeneous solution: a Jordan block of size 2 at the eigenvalue
    −1, and `b_{n+1} = b_n + 4 C a / h`. The alternation of the current grows by the same
    amount at every step. After the half steps of an action `a` is h/4 times the derivative of
    the inner quantity, which is O(h), so the growth per step is of the order of C times that
    derivative, whatever h is (1.4 A per step in the circuit of the study at 50 µs and at
    5 µs: 525 A after 20 ms at 50 µs, 5350 A at 5 µs, against 4.7e-4 A and 4.7e-6 A of
    2S-DIRK; 4 C a / h gave 1.43 and 1.41). The half steps therefore do not remove it: they
    are one of its seeds, with the start (W222, the trial of the start), the steady state
    (which the trapezoidal rule does not meet exactly in a quantity of index 3) and any source
    that starts off it. It is a limit of the method (the trapezoidal rule is A-stable but not
    L-stable, and does not solve a DAE of index 3 with a bounded error: Brenan, Campbell and
    Petzold, *Numerical Solution of Initial-Value Problems in Differential-Algebraic
    Equations*; Hairer and Wanner, *Solving Ordinary Differential Equations II*), not an error
    of an equation, and damping it (a θ method, or half steps at intervals) would make the rule
    one of first order or seed the growth again, so the rule is not changed. 2S-DIRK, which is
    L-stable, does not have it. The run is not stopped: the solver takes the current C dv/dt
    of each linear capacitance and the voltage L di/dt of each linear inductance (single,
    controlled and coupled ones and capacitance matrices, also in pi lines, loads and transformer
    windings; not nonlinear inductors or machines) in every step, or in bursts of six steps in a
    long run, their alternation (fourth difference over 16), and ends the run with **W225** where it was still
    growing at the end (steady, 1.3 times that of the window at 55 % of the steps, at least 1 %
    of the smooth part of the value; a doubling from window to window is W223's). The watch
    only reads and is not made under 2S-DIRK, and a run of fewer than 80 steps is not judged
    ([model.md](model.md#diagnostics)).

### An alternation that lasts (W277)

What the trapezoidal rule leaves of a quantity faster than the step need not grow: it goes on from
step to step with a factor near −1. The same values as for W225 are watched for it (#385,
[ADR 0029](adr/0029-warn-of-an-alternation-that-lasts-under-the-trapezoidal-rule.md)), and the
values of the run are not changed.

- With d_n the fourth difference of a value over 16, s_n = (−1)ⁿ d_n keeps its sign as long as
  the value alternates from step to step. A single spike, a ramp or an oscillation of more than about
  2.2 steps per period changes the sign within 12 differences. The smallest |s_n| of 12 in a row
  with one sign is the alternation that was held.
- It is reported from 5 % of the largest |value| in the steps watched on; a peak between two
  bursts of a long run (below) is not seen. That largest value counts at least 1e-3 of the largest
  of its kind, and at least what rounding can make: 1e8 ε (2C/h) times the largest voltage for a
  current C dv/dt, 1e8 ε (2L/h) times the largest current for a voltage L di/dt, with ε = 2.2e-16.
  The solution at t = 0+ takes an interval of 1e-6 h, in which a rounding of some ε of the voltage
  is a current of some 1e6 ε (2C/h) V, and the rule carries it on: 1.0e6 at most in 100 circuits
  at rest, which divided by the 5 % makes 2e7. An alternation below about 1.1e-9 of the largest
  voltage is so left out.
- A run of fewer than 1280 steps is watched in every step. A longer one is watched in bursts of 6
  steps, 16 to 48 steps apart (48 from 3840 steps on). A burst goes on to 16 steps when its two
  differences have one sign and reach the 5 % already. Whether it goes on is decided in the order
  of the steps, so that the warning does not depend on the number of threads.

On 1000 random circuits (23 kinds: lines, converters, machines, controls, switches, resonances; 10 µs
in most), against 2S-DIRK at 1/100 of the step, where a real alternation is one of more than 5 % of
the largest value of the reference:

| Steps | Real | Reported | None | Reported all the same |
| --- | --- | --- | --- | --- |
| 300 | 120 | 92 | 379 | 7 |
| 4500 | 119 | 81 | 382 | 6 |

- Of the 13 in the last column, 11 alternate by more than 5 % once a sharp peak of the reference is
  left out of its largest value. The other 2 are converters whose PWM has a period of a few steps:
  there the alternation belongs to the model, and 2S-DIRK keeps it.
- What is missed: alternations of a few steps in long runs, those of a value with a large peak
  elsewhere, and those of nonlinear inductors and machines, which are not watched. In 6 and 1 of the
  missed ones the run had W223 or W225 instead.
- In 1600 circuits at rest none gave it but 29 of 266 whose capacitances were started off their
  voltage by up to 1e-13 of it.
- Of the 54 examples and benchmark models none gives it as written. With the trapezoidal rule 4 do:
  `data_center`, `transformer_inrush` and `artificial_line_two_area`, in which the reference
  has no alternation, and `pwm_inverters_8_divided`, whose PWM alternates in the reference too.

### The steps after a corner of a source waveform

At a corner of the waveform of an independent source (a point of a `table`, the corners of a
`ramp`, the start of a `double_exponential`) the slope of the source jumps, and with it the
derivative of every quantity that follows the source faster than the step: the voltage of a
capacitance behind a small resistance, or one that the circuit fixes. The trapezoidal rule
starts the next step with the derivative from before the corner, and its stability function is
near −1 for such a quantity, so what that derivative lacks used to stay as an alternation from
step to step that hardly decayed (#325). 1 mΩ into 0.1 µF beside 10 Ω, behind a source that
rises to 40 V between 203 and 207 µs, showed 2.00 and 6.00 A in turn for 4.00 A at 10 µs. An
even number of steps between two corners could cancel it, so that the result depended on the
step.

Under the trapezoidal rule, every part of a step that starts less than two time steps after a
corner is therefore solved with three stages that use no derivative from before them
([ADR 0022](adr/0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md)).
With `"switching": "grid"`, where no part ends at the corner, the step that holds it is solved
so too, but a circuit with a line of exactly one step takes none of these stages (below).
The stages are those of a diagonally implicit Runge-Kutta method with one coefficient g, at the
fractions g, u and 1 of the step:

```
Y1 = y0 + h g f1
Y2 = y0 + h ((u − g) f1 + g f2)
y1 = y0 + h ((1 − g − b) f1 + b f2 + g f3)
```

g = 0.18555, u = 0.54277 and b = 0.45723 follow from four conditions: order 2; order 2 also for
the derivative f3 of a quantity that the circuit fixes, with which the next step starts;
`1 − g − b = u − g`, so that an element keeps one derivative as in every other step; and the last
stage ends the step. The stability function is
`R(z) = (1 + (1−3g) z + (½−3g+3g²) z²)/(1−gz)³`: zero at infinity, and not below −0.0082 on the
negative real axis (2S-DIRK: −0.207). One such step leaves up to 0.106 of a mode with h/τ ≥ 20,
two leave 0.011. The issue's circuit gives 4.00 A at steps of 10, 5, 2 and 1 µs
(`crates/openkeito-core/tests/corner_ringing.rs`).

- Which parts take the stages depends on the time alone, not on the size of the jump: a linear
  circuit so still superposes.
- All that lines join follows the same corners, also where a corner has not yet arrived. Solved
  whole or [divided at its lines](#parts-of-a-circuit-that-are-solved-on-their-own) a circuit so
  takes the same steps, and with `"switching": "grid"` gives the same rows up to rounding.
  Circuits of one model that nothing joins follow their own corners when the parts take their
  own switching steps. **When the steps with switching are solved over the whole circuit, they
  follow the corners of all of them**, also with `"partitioning": "auto"`: the corners of one
  circuit then change the rows of another that nothing joins to it. `solver.switching_whole_reason`
  in the summary gives the reason when that is so, and is null otherwise. Reasons are
  `"partitioning": "off"` (`"one part"`), and between two parts an artificial line of one step or
  an ordinary line whose travel time is exactly one step (`"a travel time of one step"`), or a
  frequency-dependent or phase-domain line (`"a link without separate ends"`); the others are in
  [the switching of the parts](#parts-of-a-circuit-that-are-solved-on-their-own). A line of
  exactly one step does not keep its own circuit out of this. Of 60 circuits with a
  frequency-dependent line and a sine source, beside one with corners, 33 got better and 3 worse
  (41 and 5 at another phase of the sine); with corners of their own 6 and 12. In one that got worse
  a wave had arrived in the last step that followed a corner of the other circuit. To keep such
  circuits apart, put them in models of their own, or use 2S-DIRK, which has no such steps.
- After a switching action the half steps above come first, and a part shorter than 5 % of a
  step takes them too: its error is of the order of the square of its length, and no part so has
  a larger stage coefficient than before (E139).
- The zero-crossing functions are read after each of the three stages, and a zero is placed on
  the line between the two solutions around it. The current of a diode in series with 10 Ω and
  an inductance, which falls to zero in the step after a corner, is cut 0.013 to 0.021 of a step
  early where it was 0.047 to 0.099 (a ramp from 50 to −150 V in one step, L/R from 0.1 to 0.5 of
  a step); where the ramp is steeper the error is larger, 0.055 of a step at most in the 30
  circuits measured, where it was 0.151.
- A corner costs four to six more solves, and at most one more factorization, than the same
  steps without the three stages. **A `table` with a point in every step needs about three times
  the solves** (6008 in place of 2008 in 2000 steps of an R-C circuit; 2808 with a point in
  every tenth step, 2088 in every hundredth), because every step then follows a corner. Use
  2S-DIRK, or points further apart than the step.
- 2S-DIRK does not change: it does not use the derivative from before the step.

The same three stages follow a **switching action within a step** (#363,
[ADR 0030](adr/0030-three-stages-after-an-action-within-a-step.md)). The
half steps after it go over the rest of the step only. A rest much shorter than the time constant of a
fast mode leaves most of what the action started, and the trapezoidal rule kept it with a change
of sign at every step. The parts that start less than two time steps after the action now take the
three stages, after the half steps: those of the rest and, where the rest is below the
[shortest part](#switching-instants-within-a-step), or below 5 % of a step in a part that [has
floated](#the-charge-of-a-floating-part), those of the step after it too. An action at a grid point has
a whole step of half steps after it, which damp enough: it changes nothing there, nor with
`"switching": "grid"`. Of 4,100 random circuits with switches and diodes 770 got better by a factor
of two or more in the rms error and 5 worse, at 1.10 times the solves.

**Actions that go on, one within 8 steps of the last, are followed for 20 steps in all**; then the
steps are the ordinary ones again, with the half steps after each action, until 8 steps have passed
without one. A control reads the circuit one step late, and in a loop closed through it three stages
in every step can make grow what settles under the trapezoidal rule and in the exact solution: a
current control that adds the measured bus voltage, with a load switched twice in 3.1 steps,
multiplied its deviation by 1.003 a step where the exact factor is 0.998. So in a circuit that
switches this fast, an alternation as described above can remain after the first 20 steps;
[W277](#an-alternation-that-lasts-w277) tells of it in most cases. Such a loop can also grow within
the 20 steps: in 2 of 7,000 random loops that switch twice in 2 to 6 steps the largest voltage
passed three times that of the plain rule there (613 V in place of 183 V for one step, 5.6 kV in
place of 1.6 kV), and the run came back to that of the rule within 200 steps; in 1 of 1,000 other
loops, with thyristors or a three-phase current control, a current reached 26 A in place of 3.3 A
and came back within 400 steps. Take a shorter step,
at least 8 to the shortest time between two actions. Where the actions go on and pause in turn, the
20 steps start again after every pause of more than 8 steps, and the limit does little: with actions
for 10 to 30 steps and pauses of 8.5 to 14 steps, random loops took 1.61 times the solves of the plain
rule, against 1.64 times without the limit.

**A second abrupt change one or two steps after an action can leave a larger alternation than the
plain rule did** (#478). The three stages end there, and the steps after it keep what it starts. In
two large models the alternation after such a change was 7.5 V in place of 0.1 V, at a voltage of about
130 V, and ±36 kV in place of ±11 kV where the right value is nearly 0; the latter decays in about
10 ms. W277 told of both. Use 2S-DIRK, which has no such alternation.

**A peak shorter than about two steps right after an action is flattened, and a gap can miss its
sparkover there.** Of 1,162 random circuits in which a gap behind a switch must spark over, 259
missed it, where 193 did before; of 1,047 in which it must not, 10 sparked over on the alternation,
where 77 did. No warning tells of it. **Where a gap must be judged on the surge right after an action under the
trapezoidal rule, take a tenth of the time step**: 244 of the 259 (94 %) are found with it, 192 with a
quarter and 111 with half of the step.

Each part of a divided circuit follows its own actions, as with the half steps after an action;
solved whole, the circuit follows all of them, and counts them together for the limit of 20 steps:
also those of circuits that are not connected to each other. Actions that go on in one circuit then
end the three stages in the other too.

What remains under the trapezoidal rule. Of the alternations [W277](#an-alternation-that-lasts-w277)
tells in most cases but not in all; of the rest no warning tells:

- A gap beside a capacitance behind a small resistance can miss a voltage that passes its
  sparkover voltage and falls again between two corners. The steps after the action read it too
  low, with and without the three stages (197 V where it is 243 V in one circuit); but before, the
  alternation after a later corner could spark the gap over in its place, by chance and too late.
  In 1210 random circuits of this kind at 10 µs, against the closed form of the voltage, 15
  sparkovers are newly missed and 3 newly found (18 missed before, 30 now), while the false ones
  fell from 191 to 7. Compare with a shorter step.
- **At the far end of a line the alternation remains.** A corner travels along a
  [line](#travelling-wave-lines) and arrives at the other end one travel time later, and that
  end does not treat the arrival as a corner (#362). Against a reference at 1/100 of the step,
  150 circuits with one line and 150 with two, with fast time constants at the far end, 10 µs:

  | `switching` | Far end better | Far end worse | Last rows more than 1 % off, before and now |
  | --- | --- | --- | --- |
  | `"interpolated"` | 63 | 14 | 161, 151 |
  | `"grid"` | 20 | 45 | 144, 154 |

  With `"interpolated"` most circuits that change get better, but the alternation remains in
  many. **With `"grid"` more get worse than better, and an alternation that was not there before
  can go on**: in one circuit with two lines it had ended after two rows, and now starts at
  ±100 % of the value when the corner arrives and is still ±35 % after 150 steps. Use 2S-DIRK
  for a circuit with a line and fast time constants behind it.
- **With `"switching": "grid"` a circuit with a line whose travel time is exactly one step does not
  take the three stages at all**, and the alternation of #325 remains in it, near the source too: in
  71 of 300 random circuits with artificial lines it was more than 5 % of the largest value there.
  Which stages follow a corner, by the lines of the circuit (all that lines join):

  | Line | `"interpolated"` | `"grid"` |
  | --- | --- | --- |
  | None, or lines longer than one step | three stages | three stages |
  | `frequency_dependent_line`, `phase_domain_line` | three stages | three stages |
  | [`artificial_line`](#artificial-one-step-lines) | three stages | as before |
  | `bergeron_line` with a mode of exactly one step (to 1e-9) | three stages | as before |

  One line of the last two kinds decides for the whole circuit. An artificial line and an ordinary
  one of the same travel time are the same line. With the three stages more of these circuits got
  worse than better, while of 120 circuits with a frequency-dependent line 57 got better and 1
  worse near the source, 4 and 1 beyond the line
  ([ADR 0022](adr/0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md)).
  Use 2S-DIRK, or `"interpolated"`: of 300 circuits with artificial lines 208 got better with it and
  28 worse near the source, 43 and 21 beyond the lines, where the alternation can remain as at the
  far end of any line.
- After a step of a controlled source, or another turn of a value that a control sets, the same
  alternation remains (#363). Three stages there too made some loops oscillate that settle without
  them ([ADR 0030](adr/0030-three-stages-after-an-action-within-a-step.md)). Use 2S-DIRK.
- After an element with a characteristic of straight pieces changes its piece (an arrester that
  stops conducting beside a coil and a small capacitance) the same alternation remains: that is no
  action.
- An alternation of up to 1.1 % of the jump remains after the two steps, and up to 10.6 % in the
  one row right after the corner.
- With `"switching": "grid"` the rows after a corner can look worse than before in a circuit that
  switches: an element opens at a grid point only and carries the reverse current until then,
  which the alternation had made smaller. Use `"interpolated"`.

### Overshoots into a one-way element

A stage with `c ≠ 0` starts from `y* = y_start + (c/α) f_prev`. When a state decays within a
small part of the step, as the current of an inductor does that a contact has cut, `f_prev`
belongs to a transient that is over, and `y*` lies on the other side of the solution: `y₁ − √2
(y_start − y₁)` in the second stage of 2S-DIRK, `y_start + (h/2) f_prev` under the trapezoidal rule.
In a linear circuit the fast mode takes that
back. A diode does not: 10 A cut beside a table of a diode flowed on as −14 A. Nor is every
reversal an error: with a stray capacitance of 100 pF beside the diode, 10 A in 10 mH do swing
to −9.9 A within half a period of π√(LC) = 3.1 µs, and the diode keeps them.

The solver therefore looks at the last solution of a step (of the two steps after
an action, and of every part of a divided step) for two signs that come together: a state (the
current of an inductance, the voltage of a capacitance, a phase current of a machine) whose
derivative has fallen below a tenth or has turned round, and that `y*` missed by more than 1e-4
of its own largest value and a tenth of its value at the start; and a `nonlinear_resistor` in a
segment of another slope than in the stage before, or a diode, thyristor or gap that the
solution contradicts. A state is measured by its own largest value, so that a coil of 1 A is
judged alike alone and beside a circuit of 20 kA, whether or not a line divides the two; an
overshoot below 1e-9 of the largest current (or voltage) of the circuit or part counts as
rounding.

Backward-Euler half steps hide the first sign, since they bring a state to rest whether it
decays or swings. Where a state came to rest, with `interpolated`, in the half steps after a
diode opened at a current zero while another element acted at the same instant, also another
diode or thyristor that closed, a step of 2S-DIRK is solved and discarded. It tells whether the
state overshoots. The same holds for the half steps that follow states settled again at one
instant ([Switching instants within a step](#switching-instants-within-a-step)), whatever acts
in them; the short parts then take their place. After a gap sparked over the half steps stay,
also among short parts, and are not looked at. After a diode alone opened, there is nothing to
look for: it cut at most what one step late leaves, and the half steps take that away.

**Under the trapezoidal rule** the half steps follow every action, so that each of them is looked at in
this way. The step of 2S-DIRK that tells has 1.7 times the stage coefficient of the half steps, and near
the limit of E208 its matrix can be refused where theirs is not, or its operating points may not settle.
The half steps then stay, and W226 says that the step could not be checked. (Under 2S-DIRK such a refusal ends the
run: its steps have that coefficient anyway.) The steps that take
[three stages](#the-step-after-an-action) are all looked at, for something else as well: where a
`nonlinear_resistor` was in another segment after any of the stages than at the start of the step, the
step is solved again. The last stage starts from 1.46 times the derivative of the one before, the other
way. Where the resistor stopped a current, the voltage of its coil at the end is then as wrong, up to
1.46 times the one that brought the current down, and the rule keeps it with a change of sign at every step.
The short parts are steps of 2S-DIRK here too. Under both methods a current (or a voltage) that comes to rest in one of them is
also measured by the largest value it had since the last command or signal acted, or since the start of the step that
overshot, and not only by that of the whole run: 100 A in 10 mH that have decayed to 1.7 A when a contact cuts them
could otherwise end in a part of any length, and 0.7 A stayed in a diode the other way. Every state is
asked by itself, above what rounding leaves (1e-9 of the largest current or voltage of the matrix), so that what
happens beside it, in the same matrix or not, does not excuse its error. It is asked in
the parts that begin at most twice their own length after that. 2S-DIRK overshoots a decay only in a part
longer than 2.4 of its time constants, and two such lengths later 0.8 % of it is left. What comes to rest later
than that is an oscillation; where it is small beside what the coil once carried it is not followed. A command
or a signal that acts among the short parts begins a new transient, which has 64 parts of its own: ten coils
that are cut one after the other in one step are each resolved. What the circuit brings about itself, a diode, a
thyristor or a contact that switches at its zero, or a gap that sparks over, belongs to the transient that is going on and has a share in
its 64 parts. An oscillation has such elements act in every half swing. If each of these had 64 parts again, the parts would
never grow, and the step would come to the limit of its instants (W270) instead. The step after the last of them is one of 2S-DIRK, to damp what is
left of an oscillation, which the rule would keep. Where the matrix of a short part was refused,
half steps solve the rest of the step in place of it, since they have the coefficient of an ordinary step.

With `grid` an element that waits for a zero (a diode, a thyristor, a gap, a contact that opens
at a current zero or closes at a voltage zero) acts up to a step after it, and the current that
has turned round by then never flowed. It must not be followed: in short parts it would charge a
small capacitance until it had taken up its energy, and a diode would keep that. The step after such an element is therefore taken as without the short parts
and is not looked at, whatever else acts at the grid point. With `interpolated` the element acts
at its zero, and nothing is left, except where that instant had to be moved to a grid point
(W270, W276): such a step is not told apart.

**Short parts.** The step is discarded and solved again in short steps, with both settings of
`switching`. Their length `d` follows from the difference
between their solution and that of first order, `e = d |f₂ − f₁| γ`, over the largest value of
the state, which needs no further solution. For an oscillation of the angular frequency ω it is
`γ(1−γ)(ωd)²`; the limit 0.04 is `ωd ≤ 0.44`, seven parts or more per half swing, each with an
error of at most `0.04 (ωd)³ = 3.4e-3`. A part above the limit is taken again with an eighth of
its length; where twice the length would stay below a quarter of the limit, the next one is twice
as long, so that parts of one length share their factors. The first length (h/1024) is only a
guess. No part is shorter than 1e-4 h, nor than twice the shortest part of a divided step; one of
that length is solved with backward-Euler half steps, since a state that decays within it would
overshoot in it again. So is what is left of a step where it is up to twice as long as the
shortest part and 2S-DIRK has too large an error in it. After 64 parts in a step they grow
whatever their error, and W275 says so where it is above √2 − 1, from which 2S-DIRK overshoots a
decay. The part that ends the step is also taken again when a `nonlinear_resistor` stopped a
current within it. Its error is small beside a current that was larger before, and the current is
right, but the derivative at its end is not: the voltage of the coil in that row was 6.1 kV
behind 12 kV where the current had already ended. In the parts before it this voltage is left as
it is: the next part starts without the derivative, and the rows and the controls take the values
at the end of the step. Only the sparkover of a gap is judged by it (see the limits). Where the
matrix is singular in floating point at such a length, or rounding alone fixes its solution
(E208), the parts are made longer. That comes of two coils that a small resistance joins and that
nothing else holds: 1 µΩ between two of 1 H has a solution over 10 µs and none over a
ten-thousandth of it. Where a zero crossing would divide a part into one whose matrix is refused,
it is taken at the start of the part. What is left of the step, and cannot be made longer, is
solved with the matrix of a longer part, as beside a
[switching command](#switching-instants-within-a-step). All this holds as well in a part of the
circuit that sums started, where a refused matrix otherwise ends the run
([Nodes that a small resistance joins](#nodes-that-a-small-resistance-joins-and-that-little-else-holds)):
the short part gives up the matrix that it asked for itself, and the longer one is examined as
strictly. A refusal that a trial step of a gap met is never given up. Zero crossings are placed within the parts, also with `switching` `grid`,
and the diode states are settled for the short part that follows and not for the rest of the
step. Below 0.05 h a contact that is found at its zero together with a diode waits for it, as
after an action. A command can leave a rest of the step that is no longer than the shortest part.
Nothing can take that apart. It is solved with the half steps, and an element that blocks is asked
after the first of them too, since the states at its start were settled over a longer trial and may
be wrong.

**The steps after it.** When the parts are still shorter than half a step at its end, the next
step begins with them: a whole step would take away what still oscillates, and with it the
current zero at which a thyristor turns off (a capacitor discharged through 0.47 nH). After 32
such steps, or where the parts could not follow, the rest is damped, and W275 says so if both a
voltage and a current still changed too much for their part (or in two of the shortest parts of
one step), or if a whole step would have an error as large as the state (half swings below 1.4
steps).

**What it costs.** The solves rise where the steps are coarse for the converter and a snubber or a
leakage inductance rings faster than the step, since then the step after every action is solved
again. Under 2S-DIRK with `grid`, over 12 periods of 20 random circuits of each kind: with 100 steps
or more in a period of the PWM a buck converter, a three-phase two-level bridge and a phase-shifted
full bridge took 1.0 to 1.5 times the solves (3.3 at most), with 10 to 20 steps 1.0, 3 and 5 times
(25 at most). A snubber costs more than the kind of the converter: of ten kinds, 12 random ones of
each with values as in practice, a buck converter without snubbers and a two-level bridge took at
most 1 to 2 % more solves, and a bridge of six switches, mostly with snubbers, 4.3, 2.8, 1.9 and 1.4
times on average with 20, 50, 100 and 200 steps in a period (`grid`; with `interpolated` 2.9, 2.1,
1.6 and 1.3). Over all ten it was 2.1, 1.4, 1.2 and 1.1 times (7.7, 3.6, 2.4 and 1.7 at most), and
with `interpolated` 1.8, 1.2, 1.1 and 1.0 (14.3, 2.9, 2.0 and 1.4). Under the trapezoidal rule six of
each took 2.4 and 1.4 times the solves with 20 and 100 steps (`grid`) and 2.1 and 1.2 times
(`interpolated`), 15.3 and 3.9 at most. The times are in [ADR
0028](adr/0028-solve-an-overshoot-again-in-short-parts.md). A step without an action costs what it
did.

Measured (`crates/openkeito-core/tests/overshoot.rs`): with 10 pF and 100 pF the kept current is
within 1 % of the closed form with both settings, in the whole circuit and in a part.

Limits:
- Under the trapezoidal rule the steps in which nothing acts are not looked at, as under 2S-DIRK. Where
  the table of a diode ends a current in one of them, the alternation of the voltage remains.
- About 0.04 of what was cut can stay with the other sign (the limit of the error of a part). An overshoot below
  1e-4 of the largest current that the coil ever had is not looked for: of a coil that carried 100 A, up to about 1.25 times what
  was cut can stay with the other sign where 3 to 7 mA or less were left.
- Where commands act several times within a step beside a discharge that swings fast, each of them has short parts of its own, and the
  step can come to the limit of its instants (W270). A current can then be missing in a single row.
- A capacitor that is discharged behind a diode or a thyristor can be left at a
  voltage of the other sign below which none of them conducts, 1e-6 of the largest voltage of the circuit.
- A capacitor that a thyristor, or a contact with a one-way element, discharges through a stray inductance swings many times within
  a step. Which way the current goes on after it follows from swings that the step does not show, and can be
  further off than without the short parts, also with a smaller step. W275 mostly tells of it.
- With `grid` under the trapezoidal rule, the current of a thyristor that comes close to zero and rises again when another
  one is fired can be taken through zero by a coarse step, and the thyristor then turns off, without a warning. It did so in a
  converter with 50 steps in a period, where the current goes from 50 A to 2 A and back. With 1.4 times as many steps it stays on;
  other converters needed 1.2 to 6 times as many. The highest voltage of a snubber was up to 3 times the true one. 2S-DIRK had the
  same error at the same step in 5 of the 8 circuits that were followed.
- An oscillation with half swings of 0.6 or more of the part that follows the action (the whole
  step only where nothing else divides it) does not stop within that part and is not found: the
  current kept by the diode is then off by about 30 %, as without the short parts.
- Steps without an action at their start or in the step before are looked at only where they are
  divided. A current that an arrester or a source brings to zero there, and the corner of a
  waveform with `grid`, are not.
- What an earlier step left wrong stays wrong: the short parts go on exactly from there. In a
  circuit at a coarse step whose errors happened to cancel, or whose oscillation a coarse step
  happened to damp, the result can become worse.
- In a circuit divided at its lines only the part in which something overshot is solved again.
  With `grid` the diodes beyond the line then still act at grid points, where in the undivided
  circuit they act within the step, and single rows can differ by one step of such a diode. In the
  same way two circuits that nothing joins share their short parts where they are solved as one.
- With `grid`, a current that a contact cuts at the very grid point at which an element that
  waited for a zero acts, in the same circuit or part, still ends at 0 where a capacitance would
  turn it round, and a capacitor that a diode begins to charge there stops short of the peak, as
  without the short parts. `interpolated` has no such case.
- With `grid`, a diode also closes up to a step late, when a voltage has already passed the one at
  which it should have held it. The short parts follow the swing that this excess sets off: a
  small capacitor that a coil charges into a clamp can go back and forth by the excess, and a
  coil can keep a wrong current for tens of steps (1 A where −0.3 A flows). Rarely a later
  switching comes out differently, with voltages far from the true ones. A contact that waits
  for its current zero does not open in the inrush that the excess drives through it: in the
  short parts of such a step it is not asked. With `interpolated` the diode closes at the zero.
- A diode or thyristor that closes within a step does so at an interpolated instant, with
  `interpolated` and in the short parts of `grid`. What is left of its voltage there drives an
  inrush that never was, and a contact that waits for its current zero can open in it, at tens of
  amperes or more, with voltages far from the true ones. That was rare: of 928 runs of random
  circuits with such contacts 6 became more than twice as wrong as without the short parts, and 90
  at most half as wrong. Mostly nothing warns; `events.csv` shows it, with a contact that waits for a
  current zero and opens at a current that is not small.
- The zero of a current in a `nonlinear_resistor` is not placed. Where it comes in a whole step,
  the voltage of a coil in its way is wrong in the row at the end of that step, by up to 1.4 times
  the voltage that brought the current down under 2S-DIRK; under the trapezoidal rule by up to
  that voltage, which it then keeps for some rows with a change of sign. Short parts or not, this
  is the same. A `diode` with `interpolated` has no such row.
- The same wrong voltage can spark a gap over that should hold: one whose sparkover voltage is up
  to about 1.4 times the voltage that does stand across it, when a `nonlinear_resistor` stops the
  current of a coil beside it, in a whole step or in a short part that does not end the step.
- Where large inductances meet at a node that nothing else holds but a small resistance, such as
  the floating neutral of an unloaded transformer, and the matrix of a whole step is already near
  the limit of E208, a part may not be much shorter than the step. From about 1 µΩ per henry
  between them at 10 µs down, the longer parts follow an oscillation less closely, and what is left
  can be far from the true value. A run can also stop with E208 that ends
  without the short parts. That was so in 10 of 643 runs of random circuits that sums started, in
  34 of 14,620 whose node between two such coils a contact lets go near the limit, and in none of
  9,073 others. In a second study it was so in 501 of 69,608 runs made to have a refused matrix or no
  operating point, in 14 of 29,371 with many kinds of elements laid over each other, all with a part that
  floats behind an open contact, and in none of 7,000 ordinary ones. Of 109 of these runs whose true
  solution was found, 69 had been within 10 % of it before. Near the limit rounding decides whether a matrix is refused, so that a
  circuit solved as a whole can stop where it ends when it is divided at its lines, and the other
  way round.
- Where only large resistances, such as those of open contacts and blocking diodes, join a part of the
  circuit to the ground, its matrix is badly conditioned and the shortest part that it allows is longer,
  about a tenth of a step in one that was looked at. A fast oscillation is then followed badly or not at all. Of 3,800 runs of
  random circuits that hung on an open contact or a small capacitor 13 became more than twice as
  wrong as without the short parts, and off by more than 10 %; 10 of these were right with the same
  circuit grounded. (561 came nearer to the exact solution, 31 got further from it.) This was counted
  before the sets that are held 1e11 times more weakly than they are joined took sums
  ([ADR 0057](adr/0057-sums-for-sets-that-a-large-resistance-alone-holds.md)), and not again. A resistor or a
  capacitor to the ground of the size that the real circuit has usually mends it.
- W275 tells of an oscillation that was not followed, and of nothing else: a run without it can
  be wrong, and one with it right. Of 18,950 runs of random circuits 496 gave it, and 217 of these were
  within 1 % of the exact solution. A run with a smaller step tells.
- A row that lies within an oscillation shows it at the phase that the short parts give it, not quite
  the true one. A step without them damps the oscillation and shows its mean, which can be nearer. In
  eight 12-pulse diode rectifiers with floating secondary windings and 1 nF from them to the ground, solved
  with 20 µs, the dc voltage rings by about 33 V around 600 V for some 10 µs after a diode
  opens. In the row after one of them it was off by 6.8 % with the short parts and by 3.8 % without
  them; the next rows agree. Over all 6,000 rows the short parts are nearer: the rms error is 1.3e-3 of
  the largest value, against 1.8e-3.
- With `grid`, the steps after the short parts place their zeros on the grid again. A thyristor
  whose current comes to zero just after a grid point is then cut a whole step late, as always
  with `grid`.
- The short parts follow a reversal of some nanoseconds that snubbers make, and a thyristor without
  `turn_off_time_s` goes out in it, as the ideal one does. W278 tells of it from the voltage at the ends of the
  short parts (#493).
- The steps solved in short parts do not count for the thresholds `ε_v` and `ε_i` of the later steps:
  a coil that a contact cuts beside nothing but blocking resistances reaches 1 MV and more there, for
  nanoseconds, and with 1e-6 of that a rectifier of some 100 V in the same matrix never conducted again.
  (Of 900 random circuits of that kind the rectifier was further off than without short parts in 179
  with `grid` and in 120 with `interpolated` where they counted, and in none where they do not.) A
  spike that a step without short parts shows in its last solution still counts, as when the coil is
  cut just before a grid point with `interpolated`: a diode of a much lower voltage can then stay off
  without a warning. That leaves the rectifier more than 10 % off in 31 of the 900 (53 without short
  parts), and in 2 with `grid` (7).

## Operating points within a stage

Some elements are linear only around an operating point that depends on the solution: the
segment of a piecewise-linear characteristic, or the speed terms of a machine. Such an
element stamps the conductance and the source of its present operating point. After every
solution of a stage the solver asks each of them whether the solution agrees with it. An
element that disagrees moves its operating point and says whether its conductance changed or
only its source; the solver then factorizes the matrix again (or keeps the factors) and
solves the same stage again, with the same states and history terms. The stage is accepted
when no element moves, so no delay of a step is left between the element and the circuit.
After 50 further solutions of one stage, or where an element doubts its segment, the segments of
all piecewise-linear elements of the part are searched together
([several elements](#finding-the-segment)). Where that does not end
either, or there are none, the run stops with E205 and names the elements that still moved
after the 50. The run summary counts the further solutions (`operating_point_iterations`,
and the largest number in one stage). A circuit without such elements is solved exactly as
before: the solver keeps a list of them, and nothing is asked when it is empty.

A synchronous or induction machine moves its operating point in the dq currents: the first
guess of a stage is the currents that the stage ended with in the steps before, continued by
a polynomial through the points one step apart (up to eight are kept, separately for the
first stage of a step and for the others). The solver solves once with the guess and asks
again if the solution differs from it by more than the tolerance (1e-9 per unit of the dq
current), so a guess that is off by more costs a further solution of the whole network. The
order of the polynomial is chosen at every guess: the one that would have predicted the
newest two points best from the points before them, the lower on a tie, from 0 to
min(5, n − 3) for n points in a chain (with eight points an order of 5 is the highest that
can check itself; a chain of one point holds it, one of two points takes a line, and one
of three points holds the newest, since an order above 0 cannot check itself against two
points there).
A smooth swing therefore takes a high order, whose truncation error is far below the
tolerance, while noise of the solutions (a polynomial of order 2, 4 or 5 amplifies it by up
to 7, 31 or 63 times) or the jump left by an event takes a low one, and the order rises again
as soon as enough points after the jump are in the chain. When the order of the last guess
predicted the newest point to 2e-10, it is kept without the search. A point that is not one
step after the one before it, such as one on the other side of an event, ends the chain. The
tolerance, the sensitivity that the machine learns from its iterations and the solution that
is accepted are not changed: the order changes only the first guess, so the solution agrees
with the machine to the same tolerance, but the last digits of a result differ from those of
another order, at the size of that tolerance.

This iteration follows every solution: the stages of a step, the solution at t = 0+, and the
trial solution that settles the diode states, so that the diodes are judged on a solution the
other elements agree with. The last two are not kept, but the operating points they leave
are; an operating point is only the first guess of the next solution, which is iterated in
its turn. The states of diodes and switches are not part of it: they stay constant over a
step and change at grid points, as described above.

Before the run, every element receives the time step, the method and the stages of every
kind of step (their coefficients and their times as fractions of a step). An element with a
delay, such as a travelling-wave line, sizes its history and its interpolation between grid
points from them.

## Controlled inductors and capacitors

A `controlled_inductor` or `controlled_capacitor` (format `"0.19"`) takes its value from a
control signal at the grid points and moves in a straight line between them one step late,
as a controlled source does: within the step from t to t + h the value at the time t + θh of
a stage is L(θ) = L(t − h) + θ (L(t) − L(t − h)). The derivative that the stage formula
integrates is that of the kept quantity: di/dt = v/L(t) with the current kept, dψ/dt = v
with i = ψ/L(t) with the flux kept (dv/dt = i/C(t), or dq/dt = i with v = q/C(t)). The
stage of the inductor with the current kept is therefore

i = i_s + c/α f_prev + v/(α L(θ)),

the stage of the fixed inductor with L at the time of the stage. The element stamps the
conductance 1/(α L) of the value it last put into the matrix and the difference of the two
conductances times its last guess of the voltage as a source, and takes part in the
[iteration of operating points](#operating-points-within-a-stage): it asks for the source again
until the voltage moves less than 1e-10 of the current, and for a new factorization when the
value moved more than 1e-3 from the one in the matrix (and always in the solution at
t = 0+). A slow change of the value therefore costs one more solution per stage and a
factorization at every 0.1 % of change; a value that does not change costs nothing, and a
constant signal equal to the initial value gives the bits of the fixed element (16 cases:
both methods, grid and interpolated switching, with and without the steady state, divided
and not). With the flux or the charge kept the same arithmetic in another order rounds
differently (to 1e-9).

The straight line is what the circuit sees; against it the run is of second order. 100 V
switched at t = 0 behind 10 Ω onto an inductance that doubles from 10 mH over the first
5 ms is within 4.13e-5, 1.03e-5 and 2.57e-6 of the closed form at 50, 25 and 12.5 µs
(2S-DIRK, the current kept; the flux kept 2.98e-5) and 1.07e-4 under the trapezoidal rule
(the flux kept 7.67e-5). Most of it is the error of the method on the exponential of the
start (time constant 1 ms, largest at 1 ms), which the fixed inductance has as well:
3.74e-5 and 7.67e-5; with the current kept the ramp makes it 1.11 and 1.39 times as large.
The same ramp from 10 to 15 ms, after the start has died away, moves only the current of
the flux kept (with the current kept the dc steady state stays), and from 10 ms on that is
within 5.94e-6, 1.48e-6 and 3.71e-7 (2S-DIRK) and 1.56e-5 (trapezoidal). A capacitance
behind 100 Ω gives the same numbers. A source of 1 per unit behind 0.01 + j0.1 per unit and
0.8 per unit across a controlled reactance that grows smoothly (a half cosine) from 0.6 to
1.2 per unit over 20 ms, from its steady state, is within 2.44e-5, 6.09e-6 and 1.52e-6 of a
Runge–Kutta reference at 100, 50 and 25 µs (2S-DIRK) and 5.39e-5, 1.35e-5 and 3.37e-6
(trapezoidal), with either quantity kept. A step from 10 to 15 mH at 10 µs keeps the
current, or the flux, as the closed form does (1.5e-6 and 8.0e-6 of the current under
2S-DIRK, 3.1e-6 and 1.5e-4 under the trapezoidal rule, which takes the corner of the flux
less well), and the other quantity jumps by 1.50008 or 0.66796 (closed form 1.50008 and
0.66797). The energy exchanged with the controls over the ramp is that of the closed form:
−0.4220026 J against −½∫i² dL = −0.4219917 J with the current kept, +0.3170893 against
+0.3170989 with the flux kept (h = 10 µs).

A value that falls a thousandfold in a step (10 mH to 10 µH behind 10 Ω at 50 µs, so that
hR/L goes from 0.05 to 50) and rises back stays bounded under both methods. With the current
kept the current follows the closed form within 4.4e-3 (2S-DIRK) and 4.5e-3 (trapezoidal)
of its peak. With the flux kept the current would be about 740 times larger within the step of
the fall and decays in 1 µs, which a step of 50 µs cannot show: it reaches 635 A (2S-DIRK)
and 392 A (trapezoidal) instead of a peak of about 7400 A, and after the rise it is within
4.6e-4 (2S-DIRK) and 9.7e-3 (trapezoidal) of a run at 1 µs.

A switching instant within a step splits the step; the parts take the value at their own
times, so the run stays of second order: the circuit above with 10 Ω switched across the
inductance at 2.537 ms, while it grows, is within 2.43e-4, 6.10e-5 and 1.53e-5 of the
reference at 40, 20 and 10 µs. In a circuit divided at a line into two parts, with ramps of three
values, the run on one thread and on two gives the same bits (both methods, both kinds of
switching, either quantity kept); under 2S-DIRK with switching on the grid the divided run
equals the undivided one to rounding.

In the phasor solutions of the steady state and of the frequency scan, and on the dc part,
the value is the initial one: a series R, controlled L and controlled C from their steady
state give I = V/(R + jωL0 + 1/(jωC0)) to 1e-9 and stay there, and a scan sees L0 and C0.
At t = 0+ the [second solution](#start-of-the-run) takes a controlled capacitance as a
capacitance whose current is an unknown, with the value of the signal at t = 0.

## Piecewise-linear elements

`nonlinear_resistor` and `nonlinear_inductor` (and the magnetizing branch of a transformer
with `saturation`) have a characteristic made of straight segments. In segment k, between two
neighbouring points of the characteristic, such an element is a conductance in parallel with
a current source, like the elements above:

| Element | Equation in segment k | Conductance | Branch current (a to b) |
|---|---|---|---|
| Nonlinear resistor | i = g_k v + j_k | g_k | g_k v + j_k |
| Nonlinear inductor | dλ/dt = v, i = Γ_k λ + j_k | Γ_k/alpha | (Γ_k/alpha) v + Γ_k (λ_start + (c/alpha) f_prev) + j_k |

The state of the inductor is its flux linkage λ, and f = v; the stage formula gives the flux
of a stage as λ_start + (v + c f_prev)/alpha. The characteristic continues beyond its
outermost points with its outermost segments (for an inductor, the air-core inductance). A
characteristic given as symmetric has no point at the origin: the segment through the origin
runs from the mirror image of the first point to the first point, and its current source is
exactly zero.

### Finding the segment

The segment is the operating point of [the iteration above](#operating-points-within-a-stage):
each stage is solved until every such element is in the segment of its own solution, so that
every stage solves the nonlinear equations of the method, not a linearization one step old.

*There is one solution.* Seen from the terminals of the piecewise-linear elements, the rest of
the stage equations is a linear network of positive conductances, ideal transformers and
sources: v = e − R i, with R symmetric and positive semidefinite. With the characteristics
i = f(v), which do not decrease (for an inductor, f of the flux, which grows with v), two
solutions v and v′ would satisfy (v − v′) + R (f(v) − f(v′)) = 0. Multiplied by
(f(v) − f(v′))ᵀ, both terms are ≥ 0, so both are zero, R (f(v) − f(v′)) = 0 and v = v′
[Fujisawa, Kuh; Chua, Lin]. This is why validation requires monotonic characteristics (E261).

*Moving to the segment of the solution does not always end.* With i = v below 1 V,
i = 4v − 3 up to 2 V and i = 0.1v + 4.8 above, behind 1 Ω and 5 V, the first segment gives
2.5 V (third segment) and the third gives 0.18 V (first segment), for ever. Moving one segment
at a time ends, but takes as many solutions as there are segments on the way, each with a new
factorization.

*The search used.* For one element, the stage is the scalar equation
F(x) = x + r f(x) − e = 0 with r ≥ 0, and F grows with x. Solving with the line of segment k
gives the zero x_k of a function F_k that also grows and equals F on segment k. If x_k lies
above the upper end b of the segment, then F(b) = F_k(b) < 0, so the solution of F lies above
b too: every trial tells on which side of its segment the solution is. The element keeps the
range of segments [lo, hi] that can still hold the solution and narrows it with every trial.
The next trial is the segment of x_k (Newton's method, which is exact when the solution is in
the neighbouring segment, the usual case from one step to the next), limited to the range;
after two trials that did not settle it, the middle of the range. A trial never returns to a
segment already excluded, so there is no going back and forth, and the number of additional
solutions is at most 2 + log₂(number of segments). The halving matters for steep
characteristics: down a curve i ∝ v^q Newton's method moves by about v/q per trial, a few
segments of a fine table.

A solution on a breakpoint may be in either segment (both give the same current): x counts
as inside a segment up to its rounding beyond the ends, 4 ε (|s| (|v_a| + |v_b|) + |d|), where v_a and v_b are the
potentials of the two terminals, x = s v + d, and ε = 2.2e-16, and never more than 1e-12 of the largest |x| of the table. Until
#364 it was always the latter: 1e-7 V where a table ends at 100 kV, which beside a segment of 1e9 S is a current of 100 A that is
not on the characteristic, without a warning ([ADR 0053](adr/0053-the-bounds-of-a-segment-are-the-rounding-of-its-voltage.md)). When a
trial contradicts the range (the solution was above a segment and is now below a higher one),
the range is opened again. If x is then within 1e-6 of the largest |x| of the ends of its
segment (the relative threshold of the diode states), the element stays there and is *in doubt*:
the rounding of an ill-conditioned solution does this, and then both segments give the same
current, but so does the move of another element, and then they do not.

*Several elements.* Every element searches for itself, and all move in the same pass. The
range of one element is then only right while the others stay; when they move, it can
contradict itself and is opened again, which leaves Newton's method on all of them together.
The solution is still unique, but the search need not end: Newton's method can go around the
same sets of segments for ever. For the linear complementarity problem of a P-matrix, which
this is in another form, such cycles exist from three unknowns on and not with one or two [Ben
Gharbia, Gilbert]; three resistors with one breakpoint each, coupled by ideal transformers,
do it here (`crates/openkeito-core/tests/segments_together.rs`). Rounding does it too, with two
elements: where only small conductances hold the potential of some nodes, the error of a
solution can be larger than the distance to a breakpoint, and no set of segments agrees with
its own solution.

*The common search.* When the 50th further solution of a stage does not settle, or when nothing
moves any more and an element is in doubt, and not before, all elements are searched together
(`sim/segments.rs`). Every element j sees the rest of the part through its voltage v_j and its
current i_j. The (v, i) that satisfy the equations of the rest
form a linear set, which holds every solution of the stage, whatever segments it was computed
with. The search keeps one point of that set. It solves the stage with the segments of the point,
goes from the point towards the solution as far as the co-content of the part falls, and takes the
segments there. Along the line the derivative of the co-content is Σ dv_j (f_j(v_j) − i_j)
(the rest of the part contributes −Σ dv_j i_j by Tellegen's theorem), so it needs the elements
alone, and between two breakpoints it is a straight line, so its zero is exact. The zero can lie
beyond the solution (down a steep characteristic). Every solution of the search is refined as in
[parts with a floating island](#floating-parts), against the rounding. The search ends when
every segment holds its solution within the narrow bounds above (the rounding of x; the wide ones, 1e-6, are
not used) and the other operating points of the part agree too; where one of these moves, the
search begins again.

*A segment in doubt.* The common search answers the doubt: it solves the stage again, refined, from
the present segments. Where rounding was the cause, its first solution lies in them; where another
element was, it finds the right ones. A refined solution still has the rounding of the node
voltages, which at a high potential exceeds the narrow bounds (at 100 kV, 1.5e-11 V against the 1e-12 V that
a table that ends at 1 V allows at most). In a stage in which any element was in doubt, the search therefore
widens the bounds by 4 ε (|s| (|v_a| + |v_b|) + |d|), the same rounding, once more. So it does after the 50th further solution too: with
several elements on their breakpoints the doubt can go from one to another while the others move,
for ever.

That is the rounding of two voltages, not that of the equations. Where only large resistances hold
a node, the rounding of the terms of its equation moves the node by more. After 20 solutions of the
search in such a stage the bounds of an element that misses its segment therefore also take in
8 ε |s| Σ_k |y_k| (|b_k| + Σ_l |A_kl x_l|), where A y = c and c is the difference of the two
terminals: the rounding of every term, carried to the voltage of the element by the matrix of the
stage. The matrix is taken as symmetric, so the estimate is rough beside dependent sources. It counts for no
more than 1e-6 of the largest |x| of the table, the distance from a breakpoint at which a search can be in
doubt: where only inductances hold some nodes at t = 0+ it can be 1e47 V, and any segments would pass. In
a part that [sums solved](#nodes-that-a-small-resistance-joins-and-that-little-else-holds) it is not
bounded at t = 0+, where the search only gives the sums another place to begin, and it is 0 in the steps, whose
solutions are refined until only the rounding of the voltages is left. In
such a stage the nodal equations at t = 0+ are refined too; in a search without a doubt they are
not in its first 100 solutions.

*A search that goes on.* Two kinds of rounding are left that can keep a search going round where only large
resistances hold a node. Branches that agree with every other solution are never in doubt, so the bounds stay narrow. And the
segments decide which numbers the right-hand side of a node adds up: what such a sum loses, up to ε times its largest
number, moves the node by that times its resistance, and refining the solution does not bring it back. After 100 solutions, half
of the limit, the search therefore takes both in, doubt or not: the bounds are widened as above, with the estimate, and
every solution is refined until what the next step would correct is no longer smaller, against a right-hand side that
keeps what its sums lose, as in a part that sums solved. A search that ends before is the same to the last bit (ADR 0051).

A doubt is treated differently in three places:

- The first attempt at t = 0+ does not search. A segment in doubt counts there as one that did not
  settle, and the second solution ([start of the run](#start-of-the-run)), which does not have the
  rounding of the capacitances, decides.
- The trial of the start of a trapezoidal run searches in a stage in which an element was in doubt,
  and in no other: accepting the segment could answer from a wrong current, and stopping there
  would leave runs without an answer that had one. Where the search does not settle such a stage,
  the circuit takes the half steps, with all that lines join to it (ADR 0038). Without them it would take the two steps of the trial and stop at
  the same stage, if no switching and no breakpoint of a waveform lies in these steps; the stages
  after half steps are others and may have a solution where that one has none. The trial leaves out
  the switchings and the breakpoints. A run with one of them there may have settled without half
  steps and stop with them (E205); a circuit that is not passive was made to show it.
- The dc initialization has no common search. An element in doubt moves on there with its range
  open, and from its first doubt on its bounds are widened as above. The state the run starts
  from is therefore that of the right segments; the first stage would not correct the voltages
  of the capacitances. From the first doubt on every dc solution is refined, also without an
  inductor: where only large resistances (1e5 ohm and more in the circuits tried) hold a node, the
  error of the solution can exceed the widened bounds. So is every one once the iteration has not
  settled ([the dc part](#the-dc-part)).

*A right segment that is left.* The bounds take in the rounding of the voltages, not the error of the solution. Where only large
resistances hold a node, or small ones split it, that error can be larger, and an element whose solution lies nearly on a breakpoint then leaves the right
segment. With the matrix of the other one the run can stop: with E208 (the solution is not resolved) or E200 (singular, where the
segments left hold the node no more), rarely with E205. It stops also where the run was right with the wider bounds before
#364. In 18,550 random runs made to be difficult 15 stop that did not, 13 with E208 and 2 with E200; each of them was off by more than 1e-5 of the largest value
before. With more seeds that is not so: of 98,550 runs of the same kinds, those included, 83 stop (73 with E208, 10 with E200), and 8 of these were right within 1e-6 before;
43 were off by more than 1e-3. Of 4,305 circuits in which the long search or the check of the steeper segment acts 6 stop, 3 with E208 and 3 with E200, whose voltages were right within 3e-9 in the first row. None of
6,520 ordinary runs with rectifiers, machines, lines, reactors and arresters does.

When a right run stops was looked at in 17,000 more dc circuits made like these 6. 20 stop, 12 of them right within 1e-6 before, all of the 20 among the 9,500 with a
wide range of values (insulations up to 1e17 Ω, resistances down to 1 nΩ). None of the 7,500 with realistic values does: insulations of 1 MΩ to 1e12 Ω, ungrounded systems of 48 V to 500 kV, and nodes split by 1 µΩ to 1 mΩ. In the 12 two things come together:

- Nothing holds a part to gnd but insulations above about 1e12 Ω, or a resistance of a few nΩ splits a node.
- The voltage of an arrester or a diode lies within about 1e-10 V of a breakpoint (in one of the 12, at 210 kV, within 7e-9 V).

Where a capacitance or a smaller resistance to gnd is part of the real system, writing it holds the node.

*A start that takes several times as many factorizations.* The same error can cost time where it stops nothing (#479). In a start from the steady state an arrester whose solution lies on a breakpoint
can miss the end of its segment by more than the rounding of its voltage, by 1e-14 V to 1e-9 V in the circuits looked at. It then goes to the next segment, whose solution lies far back, returns, and misses the end
again, in a round of a few solutions. After 50 solutions (100 with diodes) the start takes [the path from breakpoint to breakpoint](#the-dc-part), which settles it.

The rounds in between are left out ([ADR 0056](adr/0056-leave-out-the-rounds-of-an-iteration-that-comes-again.md)). Where the solution, the states of all elements and whether one was in doubt are the same to the last bit as after an earlier solution, what lies between
comes again. The iteration then moves its count on by as many whole rounds as fit before the limit and makes the last solutions in the same phase, so the path begins from the same solution as with all rounds, and every value is the same. Each solution is
compared with that after the 4th, 8th, 16th or 32nd of its fifty, and with none from before the iteration started anew (after 50 and 100 solutions). A stage of a step does the same where all of its elements with an
operating point are piecewise linear. The solutions left out count toward the limit and in `max_operating_point_iterations_per_stage`, not in `factorizations`, `solves` and `operating_point_iterations`; the number of factorizations that W224 gives can be smaller for it.

What is left is the first rounds and the path. Of 1,341 random circuits with arresters on a breakpoint 1 takes more than 3 times as many solutions with a factorized matrix as before #364, and 21 more than 1.5 times (12 and 24 with all rounds).

| Circuit | Factorizations before #364 | With all rounds | Now |
| --- | --- | --- | --- |
| Small ones, 13 of the 24 | 9 to 14 | 58 to 167 | 17 to 47 |
| 960 arresters, 5,040 components (one run; the rounding alone moves the last two between 398 and 4,548) | 289 | 4,288 | 3,862 |

The values agree with those before #364, within 2.5e-9 of the largest one. The large circuit gains little, since most of its work is on the path and not in rounds. It does not end within 400 s with the dense solver that its model asks for, where it ended within 90 s
before #364; with `"linear_solver": "sparse"` it ends. Presumably other circuits with many arresters on their breakpoints are slower in the same way; that was not measured. None of the
examples and benchmark models takes more.

*A steep segment beside a weakly held node.* The bounds take in a voltage, and times the conductance of a steep segment that is a current. Where only a high resistance holds a node to gnd, this current is not
small beside the leakage currents that decide its potential, and the voltages to gnd can still be off. No warning names this. Two three-phase rectifiers with sources of 54 kV, whose tables end at 131 kV, show it:

| Slope of the diodes | Resistance of the dc side to gnd | Off by, of the largest voltage | Before #364 |
| --- | --- | --- | --- |
| 8.3e5 S | 370 MΩ | 0.011 | 1.0 |
| 5.8e3 S | 5.1 GΩ | 0.0010 | 0.38 |

With tables that end at 1 V, where 1e-12 of the table is the smaller bound, both are right within 1e-6. So a table that ends near its last breakpoint is a way to look for this error, though not a proof: a few of the
rectifiers were off with the shorter table too. In all, 250 runs of rectifiers were compared with an exact solution of the same difference equations, among them all 173 that a shorter table changes by more than 1e-6. 8 were off by more than 1e-3, by 0.045 at most, 4 of them
without any warning. One of the 8 is the first of the table above. The other 7 are off by more than 1e-3 with the shorter table as well, so the end of the table is not what puts them off.

*Limits.* The run can still stop although there is a solution: a stage with E205. Where only resistances of 1e5 Ω and
more hold a node whose solution lies on a breakpoint, fewer stop since the search takes in all the rounding after 100
solutions: 9 more of 9,500 random circuits made in this way complete, and none stops that did not before. It does not end every search. In an
independent check 124 of 48,000 circuits searched longer than 100 solutions (median voltage of the nodes of those that
complete 1e11 V): 111 complete now and 13 still stop (12 with E205, 1 with E208). It was also seen once
beside a load whose current depends on the voltage, and once in a circuit with dependent sources that is
not passive. The limit of the estimate stops a run at t = 0+ that was
right in 1 of 40,200 random circuits. Where the second solution at t = 0+ gives no answer, the stage ends with
the nodal equations, which nothing confirms, and W226 says so (#411): one random circuit that had stopped
with E205 goes on after a doubt, with voltages off by 13 % in the first row. The bounds can be narrower than the error of the
solution, or the moves go round without end. Before, the segment was accepted there, and it could be a
wrong one. In the dc initialization the same happens beside nearly ideal diodes of 1 mΩ and
1 MΩ and where only resistances of 1e5 Ω to 1e11 Ω hold a node. There the solution is then followed
along a path, which settled every such circuit seen ([the dc part](#the-dc-part), with the limits of
the path).

*Small currents beside a small resistance at a high potential.* The equations are solved for the voltages of the
nodes to gnd. Where a small resistance joins two nodes at a high potential, the last digit of these voltages alone makes a current in
it: at 500 kV the last digit is 5.8e-11 V, and in 4.6 mΩ that is 1.3e-8 A. Nonlinear elements beside the resistance whose currents are
smaller than this can be solved in a wrong segment, and no warning comes. The voltages to gnd stay right (within
1.2e-5 of the largest), but the voltage across such an element and its current can be wrong by many times. It was
seen in circuits made to be hard, against their exact solution in fractions: nodes at 229 kV and 500 kV joined by a few mΩ that
carry 3.5 kA to 14.3 kA, beside them a loop of elements with breakpoints near 1 V that carry 1e-12 A to 1e-9 A. In 95 of 97 such
circuits the voltage across an element was off by more than 1 % of its largest value in some row. The error falls about
in proportion as the resistance grows with the same voltage across it. This limit is older than the long search: the same rows were wrong before it. But the
long search lets runs complete that stopped with E205 before, and these can have such rows: of 63 of these circuits with a search of more
than 100 solutions, all complete now, 42 with a wrong row and 40 of them without any warning (#461, open).

Without rounding, in a reciprocal and passive rest whose matrix at the terminals is positive
definite, this ends: the co-content is then a strictly convex function made of quadratic
pieces, and every solution is a Newton step on it, taken to the smallest value along its line, so
the points converge to the solution of the stage. Near it every segment that holds the point has
the solution in it or at its end, and the next solution is exact. No bound on the number is
proven. A characteristic i ∝ v^q takes some ln(ratio of the currents) solutions, not one per
segment: tables of arresters from 1 µA to 100 kA took up to about 30. The search stops after
200, and a circuit whose rest is not passive (dependent sources) may have no solution, or
several: then the search can fail to find one, or find one that is not the nearest to the row
before. Where it fails, the run stops with E205 as it would have without the search, with the
solutions of both counted in the message; the solution that failed the check of the 50 is not
looked at again. A stage that the search settled can still carry the rounding of the sums on its
right-hand side, which no refinement of the solution removes: up to 0.12 V in the potential of
nodes held by 10 MΩ beside large capacitances, and 1.2e-7 A in the elements. The search works at
t = 0+ only when there is no second solution ([start of the run](#start-of-the-run)) or that one
has not settled the stage either, and in the trial of the start of a trapezoidal run only where a
segment is in doubt. The number of solutions in the message of E205 includes those of the search,
also of one that began with a segment in doubt before the 50th.

In the coupled circuits of the tests (two resistors on a divider,
three saturating units on an isolated star point, a reactor in series with a diode) no stage
took more than one additional solution.

Additional solutions measured in the tests (`crates/openkeito-core/tests/nonlinear.rs`;
segments counted over both polarities):

| Circuit | Segments | Steps | Additional solutions | Most in one stage |
|---|---|---|---|---|
| Resistor behind a resistor, sine source | 5 | 400 | 16 | 1 |
| Two resistors on one divider, sine source | 5 and 5 | 200 | 16 | 1 |
| Arrester, 10 kA step (tables of 1 %, 0.1 %, 0.01 %) | 35, 105, 325 | 60 | 1, 8, 9 | 1, 8, 9 |
| Arrester, 20 kA front in 8 µs | 105 | 160 | 46 | 9 (the first step) |
| Reactor and resistor, voltage step | 5 | 40 to 640 | 2 | 1 |
| Reactor on a sine voltage, two periods | 5 | 400 | 8 | 1 |
| Transformer inrush, one period | 3 | 1000 | 2 | 1 |
| Three-phase inrush, YNyn0 and Yd1 (isolated star) | 3 × 3 | 1000, 500 | 6 | 1 |
| Rectifier with a saturable reactor, three periods | 5 | 1200 | 12 | 1 |
| Switch closing onto a diode and an arrester | 105 | 20 | 15 | 8 |

A change of segment changes the matrix, which is factorized again (the whole matrix; a
change of the current source alone is not). A fine table therefore costs a factorization
for every segment passed, not more solutions per stage.

### Accuracy at a breakpoint

Each stage is solved exactly for its own segment, so the method integrates dλ/dt = v with the
piecewise-linear i(λ) as it would any nonlinear equation. Within a step that passes a
breakpoint the second derivative of the solution jumps, and a second-order method makes an
error of O(h²) in that step instead of O(h³) (trapezoidal rule: the jump times a(h − a)/2,
with a the time from the start of the step to the breakpoint). A run passes a breakpoint in
a few steps only, so the error stays of second order, but a part of it depends on where in
the step the breakpoints fall. In the test of a reactor charged through a resistor (exact
solution: one exponential per segment, breakpoints at 1.0536 ms and 1.6819 ms), the error of
the current is 1.7e-3 A (2S-DIRK) and 4.8e-3 A (trapezoidal) of 10 A at h = 100 µs; between
h = 200 µs and 12.5 µs it falls with the order 2.2 and 1.9, and from one halving to the next
the order scatters between 1.2 and 3.1. When a source dictates the voltage (a reactor
directly on a voltage source), the flux is the integral of the voltage and the breakpoints
add no error.

### Power-law characteristics

A characteristic given as segments i = p (v/V_ref)^q [IEEE WG 3.4.11] is converted into a
table when the model is read. Each segment gets points at equal ratios of the voltage,
v_k+1 = ρ v_k. The chord of a convex curve lies above it in current, so at equal current its
voltage is lower, by (q − 1)(ln ρ)²/8 of the voltage for small steps. The step is chosen so
that this stays within `relative_voltage_tolerance` (default 1e-3; the exact error of the
chord is checked, not the estimate): ln ρ = √(8·tolerance/(q − 1)), at the default 1.7 % in
voltage for q = 30. The number of points grows as 1/√tolerance; the arrester of the tests (q = 12 and
30, 22 µA to 40 kA) takes 18, 53 and 163 points per polarity for 1e-2, 1e-3 and 1e-4. In
current at equal voltage the error is q times larger. Below the first segment the table is
a straight line through the origin, and above `max_current_a` its last chord continues.
Segments that do not meet where the second one starts are joined by a chord and reported
(W261); a current that would fall there is an error (E263).

### Saturation of transformers

`saturation` replaces the magnetizing inductance of each single-phase unit by a nonlinear
inductor on the side of winding 0. Its points are in per unit of the peak values at the
ratings of that winding: flux linkage on √2·V/ω (the flux at rated voltage) and current on
√2·S/V, so that a slope in per unit is a reactance on the base V²/S; for a three-phase bank V
and S are the winding voltage and a third of the rating. The first segment is the unsaturated
branch: its slope must be 1/b_m of the table in [Transformers](#transformers) within 1 %
(E264), and the solver uses the table. The core-loss resistance stays linear. Hysteresis,
remanence and the coupling of the limbs of a three-limb core are not modelled.

### Steady state and frequency scans

A phasor solution takes each piecewise-linear element as the straight line of its segment
through the origin: the conductance g of a nonlinear resistor (none when the characteristic
has a dead band there: the element is open), the unsaturated inductance 1/Γ of a nonlinear
inductor. A steady state inside that segment is exact, and the run stays on it. If the peak
of the steady-state voltage (resistor) or flux linkage (inductor, |V|/ω) lies outside the
segment, the run starts from a state that is not its steady state, and warning W260 names
the element, the peak and the end of the segment. The flux is then still set to its phasor
value and the segment to the one of that flux. A frequency scan uses the same segment
without a warning: it has no operating point.

A nonlinear resistor with a segment of constant current is an open circuit there (g = 0,
as an open switch). It does not count as a connection to gnd in the check of floating nodes
(E141), because in that segment nothing else would hold the node. The [dc part](#the-dc-part)
of the steady state takes it as any other nonlinear resistor.

### With diodes

Diode states stay constant over a step and change at grid points; segments are found in
every stage. Where both act, the segments are settled first on every solution that judges
the diodes (the stages, and each trial solution after a change of a diode state), so a diode
is never judged on a solution whose segments are wrong. In the tests, a reactor in series
with a diode (the diode blocks when the flux is back at zero, in the segment of the origin)
agrees with the exact solution within the one step by which a diode switches late, and a
switch closing onto a diode in series with an arrester finds the diode state and the
segment, far up the table, at the same grid point.

### Arresters with a series gap

A `nonlinear_resistor` with `sparkover_voltage_v` V_s is a piecewise-linear resistor in series
with a spark gap, the arrangement of gapped arresters [IEC 60099-1]: the gap sparks over when
the voltage across it reaches its sparkover voltage and clears the follow current at a
current zero. The element has two states that follow from the solution, as a diode's do,
and is one of the diodes of [the section above](#diode-states):

| State | Stamp | Contradicted when | Zero-crossing function |
|---|---|---|---|
| open | nothing (no current) | \|v\| − V_s > ε_v | V_s − \|v\| |
| sparked over | g_k v + j_k of its segment, found within every stage | s·v < −ε_v | s·v |

s is the sign of the voltage at the sparkover, the direction of the voltage and the current
while the gap conducts (the element keeps the voltage of the last solution it was given and
takes the sign from it when it changes to the sparked-over state; for a sparkover placed at
the start of a part that is discarded, below, the circuit is solved once more with the
sources at that instant, since the voltage can have reversed by the end of the part). The
current comes to zero
where the voltage does: the characteristic passes through the origin and does not decrease,
so i and v have the same sign, and a segment of zero current around the origin is an open
circuit in which the gap may clear at any instant without a difference. The voltage is the
better function: near the origin an arrester carries almost nothing (1 mA at 800 V against
10 A at 1000 V in the test), so a current threshold of 1e-6 of the peak current (`ε_i`) is
crossed only far beyond the zero, 20 µs late at 50 Hz in the test, while the voltage
crosses its threshold within nanoseconds. On the grid the state changes at the grid point
after the step in which it was contradicted; with `"switching": "interpolated"` the
instant is placed by the straight line through the values of the function in the step
(below), exact for a voltage that is a straight line in time and within h²/8·|v″|/|v′| for
a curved one. Then the diode states are settled and both changes are recorded as events
(`close`, `open`).

The states of the diodes include the direction in which they conduct (0, +1 or −1; a diode
only ever has +1). A gap whose clearing lets the voltage jump at once beyond the sparkover
voltage the other way (a gap without a capacitance beside it, at the zero of a follow
current that lags the voltage) sparks over again at the same instant; the settling of the
diode states sees a new state, not one that comes back, and the instant has an `open` and a
`close`. An instant that is handled more than once (`step_split`) takes back the changes
that undo each other and keeps the open and the close of a change of direction.

A sparkover discharges the capacitances beside the gap into its resistor in a mode far faster
than the step (C/g = 10 ns for 1 nF beside 0.1 S). The 2S-DIRK step after it leaves the
voltage beyond zero, since the stability function tends to zero from below (−97 V where the
solution is +0.11 V, in the test below at h = 2 µs). The trapezoidal rule, whose stability
function tends to −1, rings about zero with what the half steps after the action leave.
Either way the gap would clear at a current zero that is not there and spark over again
(151 events in 16 ms instead of one). After a sparkover both methods therefore take
backward-Euler half steps over a whole time step: the rest of the step of the sparkover and
the step after it, or only the step after it when the sparkover lies on a grid point.
The damping lasts a step longer, and again, while the voltage of the gap fell in the last
step by more than a third: to below 2/3 of the voltage at the grid point before, or of the
sparkover voltage V_s after the first step. The voltages are those of the solutions at the
grid points (the ends of the steps), before the actions there. The solution that follows an
action at a grid point, the sparkover itself or a source switched during the damping, is the
trial solution of a step of backward Euler with which the states are settled, and its
voltage depends on the method: compared with it, the damping after a discharge of 400 nF from
1100 V lasted to the end of the run with 2S-DIRK and one step with the trapezoidal rule, and
after a sparkover on the grid at 22 µs with the source of the ramp cut off there, 2S-DIRK
reached the limit below and the trapezoidal rule stopped after one step (both stopped after
two steps with the source cut off a step later); now both methods reach the limit, with the
same rows. A characteristic of high conductance about the origin takes the voltage after the
sparkover far below the sparkover voltage, and one step of backward Euler leaves more of the
discharge than that voltage: with 40 nF beside 0.1 S (C/g = 0.4 µs, h = 2 µs) and 1 V after
the discharge, 82 V of the 999 V were left, and the stages of the method took the gap
through zero 2 to 3 steps after the sparkover (the trapezoidal rule at all 20 positions of
the sparkover within the step that were tried, 2S-DIRK at 5, both methods at every sparkover
on the grid). With the longer damping that circuit takes four steps of backward Euler on the
grid and, within the step, the rest of the step and three or four more. A voltage that falls
slowly (the ramp below) or rises (a gap that sparks over again at a zero of its follow
current) ends the damping after one step: of the numbers of the tests below only one moved
(3.6e-3 V to 3.5e-3 V, the trapezoidal rule at 2 µs behind the inductance).
Backward Euler damps the mode without a change of sign (+1.2 V in the same step). Half steps
over the rest of the step alone would leave the mode undamped when the sparkover lies near
the end of the step. Where the mode is slow, the first-order step costs accuracy: in the
ramp of the test below (C/g = 20 µs, h = 3.7 µs) the rows after the sparkover differ from
those of the stages of the method by up to 0.45 V (5e-4 of V_s), a difference that decays
with the discharge.
A voltage that decays to zero, with nothing to hold it up, falls by the same part in every
step, by more than a third when C/g is below about 2.2 h: the damping would last to
underflow and keep the whole circuit at first order (an LC circuit beside it, not connected,
ringing with 100 V, was left with 74 V after 20 ms with 40 nF from 1100 V beside 0.1 S at
h = 2 µs). The damping therefore ends when the voltage falls below 1e-6 of V_s, and after at
most eight steps more than the first; a gap that reaches that limit is warning W263. The
method of the run then follows the rest of the discharge, which can take the gap through
zero and clear it at a voltage far below V_s. In the test below the LC keeps 99.0 V to
99.8 V (99.94 V to 100.0 V without a discharge; as little as 18.8 V before the limit) for
C/g from 0.4 to 8 µs at h = 2 µs and 1 µs at h = 1 µs; the voltage of the gap reaches the
limit from C/g = 2 µs to 4 µs at 2 µs, and 1 µs at 1 µs.

The gap clears only where its voltage changes sign. A voltage that decays to zero without
crossing it, as the tail of a unipolar surge does, keeps the gap conducting, with a current
that decays with it: the model has no least arc current below which the arc goes out. A
phasor solution takes the gap open (the steady state of a gap that does not spark over);
W262 says when the steady-state voltage reaches V_s.

## Controls

Control blocks are evaluated once per grid point, in the order of their inputs, after the
circuit has been solved up to that grid point. Measurements read that solution. The outputs
act on the circuit over the next step: the circuit at t_k+1 uses the controls computed at
t_k, one step of delay from the controls to the circuit, and no equation couples them
within a step. An element reads the signals at the start of a step: a controlled switch
takes its state from them and holds it over the step, a controlled source its value (see
[Controlled sources](#controlled-sources)). At t = 0 the signals are read after a first
solution at t = 0+, which is solved again when they change anything. In the other
direction, an element can offer internal quantities (a speed, an angle) as signals named
`<element>.<signal>`, with their values at the grid point; a measurement block reads them.

A block with several outputs gives the signals `<name>.<output>`; the solver keeps one
value per signal.

### Blocks with a state

A block with a state x and x′ = f(x, u) is integrated with the trapezoidal rule from the
last grid point to the present one, x_new = x + h/2·(f(x, u_prev) + f(x_new, u)), whatever
the method of the circuit. The blocks are linear in x, so each solves this in closed form:

| Block | State equation | Step (a = h/2T) |
|---|---|---|
| `integrator` | x′ = K u | x_new = x + K h/2 (u_prev + u) |
| `lag` | T y′ = K u − y | y_new = ((1 − a) y + a K (u_prev + u)) / (1 + a) |
| `lead_lag` | T2 x′ = u − x, y = K (T1/T2 · u + (1 − T1/T2) x) | as the lag, with K = 1 |
| `transfer_function` | x′ = A x + B u, y = C x + D u | x_new = P x + g (u_prev + u) |
| `pi` | I′ = Ki e, y = Kp e + I | I_new = I + Ki h/2 (e_prev + e) |

The transfer function N(s)/D(s) is written in controllable canonical form (A the companion
matrix of D, of the order n of D); P = (I − h/2 A)⁻¹(I + h/2 A) and g = (I − h/2 A)⁻¹ B h/2
are computed once. For a decaying mode the rule multiplies the deviation by
(1 − a)/(1 + a) = e^{−h/T}(1 − (h/T)³/12 …) per step, so a step response is off by at most
(h/T)²/(12 e) of the step; an oscillation of frequency ω comes out lower by (ωh)²/12 of ω.

Limits follow two distinct anti-windup formulations:

1. **IEEE Std 421.5 non-windup integrator and state-limited PI** (`integrator` and `lag`
   with `[min, max]`, and `pi` with `"anti_windup": "state"` in format `"0.7"`): the
   *state itself* is clamped within its limits (`x_new = clamp(x + delta, min, max)` via
   `apply_limits`), so that it leaves a limit as soon as the input drives it back, without
   first unwinding what it would have accumulated beyond the limit. The integrator leaves
   when its input changes sign, the lag when `K u` falls back inside the limit; in the step
   in which that happens the clamped sum is off by at most `|x″| h²/2`. For `pi` with
   `"anti_windup": "state"`, the integral state `I` itself is clamped into `[min, max]`
   (`I_new = clamp(I + delta, min, max)`) regardless of the proportional term `Kp e`, and
   the total output is then clamped as `y = clamp(Kp e + I_new, min, max)`. During a
   sustained error `I` can reach up to the full limit `min` or `max` and stays clamped there
   until the error reverses sign, matching `gain + integrator(minimum, maximum) + sum +
   limiter` cleanly.
2. **Conditional integration** (`pi` default `"anti_windup": "conditional"`, [Åström,
   Hägglund]): freezes the integral state `I` as soon as the *total output*
   `Kp e + I + delta` would move further past `[min, max]`, while clamping the output
   `y = clamp(Kp e + I, min, max)`. Because saturation is judged on the total output, `I`
   stops around `limit − Kp e` rather than reaching `limit`. When the error magnitude later
   diminishes (even before reversing sign), `Kp e + I` drops inside `(min, max)` and
   leaves saturation early, which can yield less integral hold-back and a higher overshoot
   peak on large recovery swings than integrator-state limiting.

In format `"0.7"`, `minimum`/`maximum` on `integrator` (unless `"wrap": true`), `lag` and
`limiter`, and `output_min`/`output_max` on `pi` also accept a control signal `[min(t),
max(t)]` evaluated at each grid point (direct feedthrough for loop checking), preserving
non-windup state clamping (`apply_limits`) and conditional integration; `min` overrides `max`
if signal limits transiently invert `min > max`, and non-finite limits stop the run with
E251.

At t = 0 a lag, a lead-lag and a transfer function start in the steady state of a constant
input: the input at t = 0, or the value given as `initial_input` (0: at rest). For the
transfer function that is A x + B u = 0, which only has a solution when D(0) ≠ 0; with a
pole at s = 0 the states start at 0. An integrator and the integral of a PI block start at a
given number or at the value that another signal has at t = 0. If `pi`'s `initial_integral`
starts outside `[output_min, output_max]`, the initial integral state itself is clamped
into `[output_min, output_max]` at t = 0 (matching `integrator` and `lag`, which clamp
their t = 0 state into `[minimum, maximum]`), preventing wind-up before moving off the
limit. A `pll` starts locked. An `initial_value` block keeps the value its input had at
t = 0, which writes a set point as "what the quantity is now".

### Blocks with a discrete state

The blocks of format `"0.14"` follow the general definitions of their kind, evaluated at
the grid points. Each computes its next state from the state at the grid point before and
keeps it once the grid point is settled, as the blocks above do. A logical input is true
while it is >= 0.5.

| Block | Output at the grid point t_k | Definition |
|---|---|---|
| `timer`, `"on_delay"` | 1 when the input has been true at every grid point from t_s on, t_k − t_s >= d | TON of IEC 61131-3 |
| `timer`, `"off_delay"` | 1 while the input is true, and while t_k − t_f < d after the first grid point t_f at which it is false | TOF of IEC 61131-3 |
| `flip_flop` | set alone 1, reset alone 0, neither y_k−1, both the dominant one | RS (reset dominant) and SR (set dominant) of IEC 61131-3 |
| `hysteresis` | 1 when u_k > upper, 0 when u_k < lower, otherwise y_k−1 | a two-threshold switch |
| `sample_hold` | u_k, except y_k−1 when the hold signal is true at t_k−1 and t_k | track and hold |
| `sampler` | the input at the last instant t_n = offset + n·period <= t_k, from the line through u_k−1 and u_k | sampler with a zero-order hold [Franklin, Powell, Workman] |
| `derivative` | (u_k − u_k−1)/h | backward difference |

Times are compared with a rounding of 1e-9 h, as the step block does, so that a delay of a
whole number of steps is the same for every step that divides it (a delay of 2.5 ms from an
input at 4 ms turns on at 6.5 ms with h = 100 µs and with h = 10 µs). The sampler is exact for
an input that is a straight line between grid points, also at instants between them, and
the derivative is exact for a ramp. For a smooth input the backward difference is the
derivative at t_k − h/2 within h²|u‴|/24 (for a sine of amplitude 2 at 50 Hz, 2.6e-2 at
h = 100 µs and 6.5e-3 at 50 µs: a factor of 4.0) and the derivative at t_k within h|u″|/2. Under
`"switching": "interpolated"` the timer, the flip-flop, the hysteresis and the track and
hold give the solver the output they would have at a time within the next step with their
inputs previewed (`preview`): a gate driven by a timer switches at t_s + d, also when that
instant lies within a step (`crates/openkeito-core/tests/logic_blocks.rs`); a run of the
input that starts within the step is timed from the next grid point, or, with `count_from`
`"instant"` (format `"0.16"`), from the instant within the step at which the input
changed: the instant at which the solver switched an element on a previewed gate that the
input changed with (`accept`, below), or, where no element switches, the instant that the
search for the end of a part finds by the same bisection of the preview that finds the
instant of a gate (40 halvings), which the timers alone take in (`take_instant`) without
ending a part there. The dead time between the two gates of a leg is then the delay itself,
to 1e-12 s (`the_dead_time_counts_from_the_instant_of_the_gate` in
`crates/openkeito-cli/tests/bridge.rs`), also after a pulse shorter than the delay, for a
lower gate offset by the user, along a chain of timers and for an off-delay that alone
holds a switch (`crates/openkeito-cli/tests/instant_timer.rs`; 1e-17 s in those runs at
h = 5 µs and d = 2 µs, where counting from the grid point was up to 5 µs late). A part that
a zero crossing cuts short gives back the instants that the timers took in after the
crossing (`rewind`), and the search from the crossing finds them again: kept, an off-delay
whose input rose after the crossing would hold its 1 before that rise. A part that is solved
again because its matrix is refused (W276) gives back those after its start in the same way
(`a_part_solved_again_gives_the_timers_their_inputs_back` in
`crates/openkeito-core/tests/commands_at_their_time.rs`); a pulse that is over within 1e-6 of a
step after that start is lost by it (limits, below). A switching instant
of an element — where a gate switches one or where the delay runs out and switches one —
within 1e-6 of a step of a grid point or of the instant before it is moved there, whereas
the bisected instant that `take_instant` takes in where nothing switches ends no part and
is not itself rounded; the delay still counts to within 1e-6 of a step, and the
1e-12 s is what the runs give, not a bound. A pulse of the input that begins and ends within one part is
seen where the preview looks for a gate too: at the vertices of the carriers and where a delay
runs out. The first change found there is taken in first, so the delay counts from the start of
the pulse, and a delay that is running starts again after a gap shorter than a step. An input
that changes only at grid points (a measured quantity, a block of dynamics) counts from the grid
point, which is exact for it. A change that holds at a vertex alone, and not 5e-8 of a step
before or after it either, is no change of the input: two delays that run out together but for
rounding differ there for no time at all. One search for the end of a part takes in at most 64
changes of the inputs (limits, below). W273 warns of a timer that counts from grid points under
`interpolated` whose input changes within steps and whose delay is shorter than 10 steps (its
delay then comes up to one step late). The solver previews the time t_s + d itself, as it does
the vertices of a carrier, so that a delay that runs out just before its input falls at the end
of the step still closes the switch for the rest of the step (with h = 100 µs, an input true
over [1.0, 1.3) ms and d = 0.25 ms: closed at 1.25 ms, open at 1.3 ms). When the solver switches
an element at an instant within a step, the flip-flop, the hysteresis and a timer that counts
from instants take the inputs previewed there into their state
(`accept`): a set pulse that begins and ends within one step keeps the switch it closed,
and the grid point after it shows the latch set (a triangle from −1 to 1 at 100 Hz above
0.99 over [4.975, 5.025] ms, within the step [4.8, 5.1] ms: the switch closes at 4.975 ms
and stays closed). The previews alone change no state. The sampler and the derivative hold
their output over the step. The sampler counts its instants in a floating-point number, so
that a period far below the time step (whose indices exceed every integer type) takes the
input at every grid point.

The `piecewise_linear` block (`"0.7"`) has no state (direct feedthrough) and interpolates
linearly between adjacent breakpoints `(x[k], y[k])`, holding `y[0]` for `u <= x[0]` and
`y[last]` for `u >= x[last]` (a single-point table holds `y[0]` everywhere). The
`expression` block (`"0.8"`) also has no state (direct feedthrough): its expression string is
parsed and compiled once before the run and evaluated at each grid point on its inputs,
stopping with E251 if the result is not finite. The `delay` keeps its input at the last ⌊d/h⌋ + 1 grid points and joins the two around t − d
by a straight line: for d = (k + r) h the error is at most r (1 − r)/2 · h² |u″| (the chord
of the input), and none for a whole number of steps. A delay shorter than the step
interpolates between the previous and the present input, so its output depends on the
present input. The `rate_limiter` moves its output towards the input by at most rate × h per
step.

### Loops of blocks

A loop of blocks is allowed when it passes through an input on which the output does not
depend at the same instant: the input of an integrator, of a lag, of a transfer function
whose numerator has a lower order than its denominator, of a delay of at least one step. A
loop of blocks that all depend on their present input—including a loop passing through
`piecewise_linear`, `expression` or through a signal-name limit on `integrator`, `lag`, `pi` or `limiter`—has no order
of evaluation and is rejected (E171).

The blocks are grouped into strongly connected components [Tarjan], which are evaluated in
the order of their inputs. A component with a loop is cut at inputs that are not direct, as
few as its order needs, and its blocks are evaluated in turn, each with the latest outputs of
the others, until no output changes by more than 1e-12 of the largest output of the loop.
In the first pass the block after the cut reads the input of the last grid point, so that
pass is a forward-Euler prediction; the passes that follow are fixed-point iterations of
the trapezoidal equations of all the blocks of the loop together. What they converge to is
the trapezoidal rule for the loop as a whole: second order, and stable for every stable
loop. Each pass multiplies the error by the gain around the loop within one step, about
h/2 times the gain of the loop in 1/s (for K/(1 + sT) followed by 1/s: (h/2T)·K·h/2), so
they converge when that is below 1 and in three or four passes at the steps that resolve
the loop. After 100 passes the run stops with E250; the run summary counts the passes
beyond the first of each grid point (`control_loop_iterations`). A delay of at least one
step in the loop makes its output known before the pass, and the loop settles in two
passes.

A block computes its new state from the state of the last grid point and keeps it aside
while the loop settles; the states are replaced once, after the grid point is settled.

A signal that is not a finite number (a division by 0 without `minimum_denominator`, the
square root of a negative number, a non-finite result from `expression`, or a non-finite
signal limit) stops the run with E251.

### Evaluation as a program

The plan above (groups in the order of their inputs, the blocks of a loop in turn) is
compiled once, when the model is loaded, into a flat program of nodes in the order of the
plan. A stateless block that is cheap and common (`constant`, `gain`, `sum`, `product`,
`quotient`, `comparator`, `limiter`, `dead_band`, the measurements, `initial_value`, `step`,
`ramp`, `sine_wave`, `triangle_wave`) becomes a node that holds the indices of its inputs and
its parameters and writes its value straight into the signals. Every other block (those with a
state, the transforms, `expression`, `function`, `selector`, the tables, the logic blocks and
the DLLs) stays a node that calls the block as before, so that its state, `commit`, latching,
vertices and DLL calls are those of the blocks. The program changes how the plan is walked
and nothing of what it computes:

- **The same bits.** A node calls the very function that the `evaluate` and `preview` of its
  block call, with the operations in the same order: no fused multiply-add, no reassociation,
  no coefficients combined beforehand.
  The values, the passes of a loop (`control_loop_iterations`), the events and the
  results are those of the walk over the blocks to the last bit. The tests compare the two on
  every example and benchmark model, on a control system of the size of the benchmark, on
  random graphs of every type of block with loops, limits from signals and values that are not
  finite, and in the order in which the solver calls (evaluation without committing, then
  with, previews at several times within a step), by `f64::to_bits`.
- **The same diagnostics.** The program keeps the index of the block of every node. The
  loop test (1e-12 of the largest output) and the 100 passes are those above, a value that
  is not finite still ends the loop, and E250 and E251 name the same blocks and the same signal
  as before (the first signal that is not finite, by index). The signals are scanned for a
  value that is not finite in one pass, and the first one is looked for only when there is one.
- **The preview.** With `simulation.switching` = "interpolated" the signals are needed at times
  within a step (the gate signals of the switches). The preview copies the signals of the last
  grid point once and computes only the blocks that have a preview (`Block::has_preview`: the
  ones that are functions of time or of their inputs, the carriers, comparators, limiters,
  logic blocks and so on); the blocks that hold their outputs (measurements, blocks with a
  state) are already in the copy. This is the walk over the plan, which writes every block,
  as long as no block that is previewed reads a signal that the plan writes after it, which
  holds for every block type that there is (a block that is previewed reads direct inputs only,
  and the plan puts a block after the blocks it reads directly); the program checks it when
  it is compiled and, if it did not hold, the preview would be the walk over the plan. The
  walk is also used when a controller holds overrides.
- **Time of the run.** With detail timing, the summary of the run in memory has the time of
  the evaluation at the grid points (`control_s`) and, apart from it, the time of the
  previews (`control_preview_s`; one preview in 64 is timed and counted 64 times, as a clock
  reading costs more than a preview) and the number of previews; neither is written to
  `summary.json`.

### Rotating frame and phase-locked loop

With θ the angle of the d axis ahead of the axis of phase a and the q axis 90° ahead of the
d axis [Kundur; Park]:

```
d    =  2/3 (a cos θ + b cos(θ − 2π/3) + c cos(θ + 2π/3))
q    = −2/3 (a sin θ + b sin(θ − 2π/3) + c sin(θ + 2π/3))
zero =  1/3 (a + b + c)

a = d cos θ − q sin θ + zero,    b, c: with θ − 2π/3 and θ + 2π/3
```

or d + jq = 2/3 (a + b e^{j2π/3} + c e^{−j2π/3}) e^{−jθ}. The factor 2/3 keeps amplitudes.
For balanced phases with the phasor X of phase a (rms, cosine reference, sequence a, b, c:
x_a = √2 |X| cos(ωt + ∠X)) and θ = ωt + θ0,

```
d + jq = √2 · X · e^{−jθ0},
```

constant in time: with θ0 = 0 the d axis is the cosine reference of the phasors, d is the
peak of the in-phase part and q that of the part that leads by 90°. A negative-sequence
component appears at 2ω, a zero-sequence component only in `zero`.

The `pll` is the phase-locked loop in the synchronous reference frame [Kaura, Blasko;
Chung]: the inputs are transformed with the loop's own angle θ, and

```
e = q(θ) / rated_amplitude,   I′ = Ki e,   ω = ω0 + Kp e + I,   θ′ = ω.
```

For inputs of rated amplitude at the angle φ, e = sin(φ − θ); for a small error ε = φ − θ
the loop is ε″ + Kp ε′ + Ki ε = φ″, so ε follows s²/(s² + Kp s + Ki): natural frequency
√Ki, damping Kp/(2√Ki). Both states are integrated with the trapezoidal rule. The present e
depends on the present θ, which leaves one equation for θ,
θ = θ_prev + h/2 (ω_prev + ω0 + I_prev + Ki h/2 · e_prev + (Kp + Ki h/2) e(θ)), solved by
Newton's method with de/dθ = −d/rated_amplitude (two or three steps; it has one solution
while h/2 (Kp + Ki h/2) times the amplitude in per unit is below 1). The same loop built
from `abc_to_dq0`, `pi` and an `integrator` folded into [0, 2π) is a loop of blocks, iterated
as above, and gives the same values (to 1e-11). At t = 0 the loop starts at the angle of
the space vector of its inputs, atan2(β, α), unless an angle is given.

### Controlled sources

A controlled source takes its value from a signal. The signal computed at the grid point
t_k is the first that the step from t_k to t_k+1 can use, so the source is one step late.
Over that step it moves in a straight line from u_k−1 to u_k:

```
source(t) = û(t − h),   û: the signal joined by straight lines between grid points.
```

The source is then continuous, each stage of a step sees the value of its own time, and
what remains against u(t − h) is the chord of the signal, at most h²|u″|/8 between grid
points and nothing at them. Both methods keep their second order: for R = 1 Ω and
L = 10 mH driven by 10 V at 50 Hz with h = 100 µs the current is within 3.4e-4 A of the
closed-form response to the delayed sine, and within 8.5e-5 A at half the step. Holding the
value over the step instead (source = u_k from t_k on) is the same for the trapezoidal
rule, which looks at grid points only, but the first stage of 2S-DIRK at t_k + 0.29 h then
sees a source that is 0.71 h ahead of the straight line: 5.1e-2 A in the same case, and
half of that at half the step (first order).

The step after a change of the value is solved with the regular stages. A value that
follows a signal changes at every step; treating each change as a switching action, with
the two backward-Euler half steps that follow one under the trapezoidal rule, would turn
the whole run into backward Euler (2.4e-2 A in the case above, first order). A jump of the
signal reaches the circuit as a ramp over one step, which both methods integrate to second
order (the current of the circuit above after a step of 10 V: 8.3e-5 A off for the
trapezoidal rule, 4.0e-5 A for 2S-DIRK). As with any source, a quantity that the source
dictates directly (the current of a capacitor across a controlled voltage source, the
voltage of an inductor in series with a controlled current source) rings after such a ramp
under the trapezoidal rule; 2S-DIRK damps it, and an impedance between the source and the
element avoids it.

The source takes its value from the time within the step, not from the stage, and reads its
signal at grid points only: in a step that is solved in parts
([Switching instants within a step](#switching-instants-within-a-step)) it stays on the
same straight line, and a previewed signal does not move it. A run with a PWM-driven switch
beside the circuit above, which splits a quarter of the steps, differs from the same run
with a plain source of the delayed sine by less than the chord, (ωh)²/8 of the amplitude.

Before t = 0 the signal is taken to have had its value at t = 0: the source has that value
at t = 0 and over the first step. With the delay, a loop from the circuit through a
measurement, the blocks and a controlled source is the delay equation of the continuous
loop with the dead time h. A PI controller of the current of R and L in series whose zero
cancels the pole of the circuit (crossover ωc = 500 rad/s, h = 100 µs) is within 8e-5 of the
solution of L i′ + R i = v(t − h) (1.8e-5 at half the step), and 1.3e-2 = 0.27 ωc h away from
the response 1 − e^{−ωc t} of the loop without a delay.

In the steady-state initialization a controlled source is the phasor given as
`steady_state` (0 without it, warning W240). The run then starts with the source at
√2·Re of that phasor, and over the first step the source moves from there to the signal of
t = 0. For the run to stay in the steady state the signal must describe the source one step
ahead, u_k = source(t_k+1): a set point in the rotating frame is turned back into phase
quantities with the angle θ + ωh. With that, a current injection held by a PLL and
`dq0_to_abc` departs from the phasor solution by 1.9e-5 of the amplitudes at h = 50 µs
(4.8e-6 at half the step, and no more after 1 s than after 0.1 s): the chords of the
source, (ωh)²/8 at most, which the first stage of 2S-DIRK sees. Without the angle of one
step the same run departs by ωh = 1.6e-2 of the injected current.

The control blocks are not part of the phasor solution (W183): they start from their own
initial values, evaluated on the circuit's steady state at t = 0.

### Control DLLs

A `dll` block ([model.md](model.md#control-dlls)) calls a control DLL with the IEEE/Cigre DLL
interface [CIGRE TB 958]. OpenKeito follows what the public description of the interface
gives and decides the rest itself. The interface was checked against what is public: the
summary of TB 958, the project page of IEEE P3597, and the open-source examples and
documents of EMTHub (checked in November 2026). The text of TB 958 (its specification and
its chapter on the timing and order of the calls) and the documents of P3597 were not read.

What the public description gives, and OpenKeito uses:

- The functions `Model_GetInfo` (no argument, the model information), `Model_FirstCall`,
  `Model_CheckParameters`, `Model_Initialize`, `Model_Outputs`, `Model_Iterate` and
  `Model_Terminate` (an instance, an `int32_T` back) and `Model_PrintInfo`, with the C
  calling convention (`__cdecl`; on x64 Windows there is one), and the return values 0
  (OK), 1 (message) and 2 (error).
- The fields of the model information in their order (the interface version as four bytes,
  ten strings, `FixedStepBaseSampleTime`, `EMT_RMS_Mode`, then the number and the
  descriptions of the input ports, the output ports and the parameters, and the numbers of
  `int32_T`, `real32_T` and `real64_T` states), of a port (name, description, unit, data
  type, width), of a parameter (name, group, description, unit, data type, a flag for a
  value fixed during the run, the default, the minimum and the maximum, the last three as
  unions of the numeric types and, for the default, a string) and of an instance (the
  pointers to the inputs, the outputs and the parameters, `Time`, `SimTool_EMT_RMS_Mode`,
  `LastErrorMessage`, `LastGeneralMessage`, the three state arrays). The data types are
  numbered 1 (`char_T`) to 9 (`real64_T`) and 10 (`c_string_T`). OpenKeito declares these
  structures with `#[repr(C)]` from that order; a test checks their offsets on x64.
- The DLL casts the inputs, the outputs and the parameters to C structures whose fields
  are the ports and parameters in their order. The examples keep every state of the model
  in the state arrays of its instance, and their integrators step by
  `FixedStepBaseSampleTime`. The interface version of the examples is 1.1.0.0. The examples
  are built for Windows (x64 and 32-bit); the documents say that they do not run on Linux or
  macOS.

What it leaves open, and the rule that OpenKeito sets (none of these is taken from TB 958,
which was not read; a DLL that relies on another rule behaves differently here):

- **Order of the calls.** `Model_GetInfo` once when the model is validated and again when
  the run is built; at the first grid point of the run `Model_FirstCall` (when the DLL
  exports it), `Model_CheckParameters` and `Model_Initialize`; `Model_Outputs` at the grid
  points of the sample time; `Model_Terminate` once at the end, also after a failure (not
  when the run stopped before the DLL was initialized). `Model_Iterate` and
  `Model_PrintInfo` are not called: their use is not public.
- **The sample time.** `Model_Outputs` is called at t = 0 and every
  `FixedStepBaseSampleTime`, which must be an integer multiple m of `time_step_s` (the ratio
  within 1e-9 of an integer, E327); a run of N steps calls it 1 + N/m times. Between calls
  the outputs are held (zero-order hold); OpenKeito does not interpolate them. This is the
  rule of `control_period_s` of the Python controller callbacks
  ([python.md](python.md#controller-callbacks)). A DLL whose sample time is not a multiple
  of the time step, or is shorter than it, is refused rather than resampled.
- **Time.** `Time` is the time of the grid point of the call, set before `Model_Outputs`.
- **Inputs and outputs.** The inputs of a call are the signals at its grid point; its
  outputs act on the circuit from that grid point on, one time step late as every control
  signal ([Controlled sources](#controlled-sources)). Before `Model_Initialize` the outputs
  are 0 (the interface leaves their initial values to the host).
- **Layout.** The structures of the ports and the parameters are laid out by the rules of a
  C compiler for x64: every field at a multiple of the size of its type, a port of width w
  as an array of w values, the structure padded to a multiple of its largest field. A test
  DLL with a `uint8_T` port between two `real64_T` arrays checks it. The host allocates the
  instance, the three buffers and the state arrays (zeroed); a state array of length 0 is a
  null pointer. A string parameter passes the pointer of its default.
- **Conversions.** A signal for an integer port is rounded to the nearest integer and
  clamped to the range of the type; `real32_T` is rounded to single precision.
- **Return values.** 1 counts as a message (W320 with the first `LastGeneralMessage`), 2
  and any value that the interface does not define stop the run (E328 with
  `LastErrorMessage`). The examples' own host ignores the return values; OpenKeito does not.
- **Version and mode.** The first number of the interface version must be 1; an
  `EMT_RMS_Mode` of 2 (RMS only) is refused, 0 (not set), 1 and 3 are accepted.
  `SimTool_EMT_RMS_Mode` is 1 (EMT).
- **A grid point evaluated twice.** A run with a controller callback evaluates the blocks
  of a grid point before and after the callback. The DLL is called once when its inputs are
  the same both times; otherwise its state arrays are set back to those after the last call
  and it is called again. A DLL that keeps states outside its arrays is then off. A `dll`
  block in a loop of blocks, which would be evaluated many times at a grid point, is
  refused (E329).
- **Several instances.** Every `dll` block has its own instance, buffers and state arrays,
  also when two blocks name the same file; Windows loads the file once per process. The
  cases of a batch run side by side on threads, each with its own instances. A DLL that
  keeps states in static variables instead of its arrays is therefore right only for one
  instance at a time (`openkeito batch --jobs 1`).

The test DLL (`crates/openkeito-test-dll`, a Rust `cdylib`) holds a PLL and a current
control in the rotating frame written with the arithmetic of the blocks `pll`,
`abc_to_dq0`, `sum`, `gain`, `pi_dq` and `dq0_to_abc`. In a closed loop (a controlled voltage
source behind a 0.15 pu filter on a 6.6 kV grid of short-circuit ratio 3, X/R 10; 50 µs, 2 s,
a step of the d current from 0.5 to 1 pu and a three-phase fault of 3 Ω from 1.0 s to
1.15 s) the phase currents of the run with the DLL equal those of the same control built
from the blocks to the last bit (difference 0, criterion 1e-9 of the rated peak current).
With the sample time of the DLL at 4 time steps the DLL is called 1 + 40000/4 = 10001 times,
and the run equals the same control (the Rust code of the DLL) called by the controller
callback every 4 steps, which holds its outputs (difference 0). Equal to the bit needs the
same parameters: the gains are read from the model text in both, as a decimal number can
be read 1 unit in the last place away from the literal of a program
(`crates/openkeito-core/tests/dll.rs`).

### Averaged converter

`grid_following_converter` is a three-phase voltage source behind its reactor (one
controlled source per phase and a coupled RL branch, with inner nodes between them) and a
set of control blocks. The model crate writes the blocks (`expanded`), named after the
component, and the solver runs them with the blocks of the model: nothing in the time loop
knows of converters. The switching of the bridge is averaged away: the source has the
voltage that the modulation would give over a carrier period [Yazdani, Iravani; Mohan,
Undeland, Robbins], and the dc voltage enters only as the largest voltage the source can
have: a constant, or (with `dc_nodes`) the voltage of two nodes of the circuit, which the
converter then draws its power from (below).

The control works in per unit of the ratings, in the frame of a phase-locked loop on the
terminal voltage [Kaura, Blasko; Chung], whose d axis is the voltage:

```
measured:    v_dq (the loop's own d, q), i_dq = abc_to_dq0(i, θ),   p = v_d i_d + v_q i_q
references:  i_d,cmd = P_ref / max(v_f, v_min),  i_q,cmd = −Q_ref / max(v_f, v_min),
             v_f = v_d / (1 + s T_v)
limit:       |(i_d, i_q)| ≤ I_max; the current with priority is clamped to ±I_max and the
             other one to ±√(I_max² − it²)                                  [WECC, REEC_A]
control:     e_d = v_d − x i_q + Kp ε_d + Ki ∫ε_d dt,   ε = i_ref − i
             e_q = v_q + x i_d + Kp ε_q + Ki ∫ε_q dt,   |(e_d, e_q)| ≤ m V_dc / 2
source:      e_abc = dq0_to_abc(e, θ + ω h)
```

With the reactor (x/ω) di/dt + r i = e − v in per unit, the feedforward of v and the terms
±x i leave (x/ω) di/dt + r i = Kp ε + Ki ∫ε on each axis, and Kp = x/(ω τ), Ki = r/τ make
the open loop 1/(τ s): the closed loop is 1/(τ s + 1) [Yazdani, Iravani, chapter 8]. Two
blocks were added for it. `dq_limiter` is the limit of a vector with a priority. `pi_dq` is
the pair of PI controllers with the feedforward and a common limit of the magnitude of
their output: the output vector is scaled back to the limit, and both integrals are held
while the vector is beyond the limit and their step has a component along it (the vector
form of the conditional integration of the `pi` block [Åström, Hägglund]). The current
limit acts on the references before the controllers and has no state, so nothing winds up
behind it.

**Defaults.** A model that gives only the ratings and the reference runs with typical
values: a reactor of 0.15 per unit with X/R = 30 (0.1 to 0.25 per unit for the interface
reactor of a two-level converter) and τ = 1 ms (0.5 to 5 ms) [Yazdani, Iravani, chapter 8];
a phase-locked loop with a natural frequency of 20 Hz and a damping of 0.707 [Chung]; a
current limit of 1.1 per unit (1.1 to 1.3) with priority of the reactive current and a lag
of 20 ms on the voltage that the powers are divided by (I_max, PQ flag and T_rv of REEC_A)
[WECC]; a voltage limit of 1.2 per unit, which is a dc voltage of 1.04 times the peak
line-to-line voltage with third-harmonic injection [Mohan, Undeland, Robbins]. They are
meant as a starting point, not as the data of a product.

**Dead time.** The blocks are evaluated at grid points and reach the circuit one step
later ([Controlled sources](#controlled-sources)). Two things follow.

A steady state must survive it: the voltage reference of the grid point t_k is what the
source has at t_k+1, so it is turned back into phase quantities with the angle θ + ω h. The
source then lies on the sine at every grid point and on its chords between them.

The current loop becomes τ s + e^{−s h} = 0, or with λ = s τ and ρ = h/τ: λ + e^{−λ ρ} = 0.
Its roots are real for ρ ≤ 1/e = 0.37 (no overshoot), a damped pair up to ρ = π/2, and
unstable beyond; the phase margin is 90° − 57.3° ρ. For ρ ≤ 0.2 the response differs from
1/(τ s + 1) by the delay alone: late by between h and 2h (the step of the reference reaches
the source one step later, and the source takes one more step to get there in a straight
line), which is at most (2ρ/e) of a step of the reference where the lag is steepest.
Validation warns above ρ = 0.36 (W290). The decoupling terms ±x i use the current of the
grid point before: while one current moves at the rate Δ/τ the other axis sees the voltage
x Δ h/τ for about τ, and moves by Δ ω h/e. Both effects are of first order in h; the
integration of the circuit itself stays of second order. Measured for a step of 0.6 per
unit with τ = 1 ms (`a_current_step_follows_the_sampled_loop_and_the_first_order_lag`):

| h | against the loop with its dead time, written by hand | against 1/(τ s + 1) | largest i_q |
|---|---|---|---|
| 100 µs | 2.0e-5 (trapezoidal 1.7e-4) | 2.7e-2 | 7.7e-3 |
| 50 µs | 5.0e-6 (4.1e-5) | 1.4e-2 | 3.6e-3 |
| 25 µs | 1.3e-6 (1.0e-5) | 7.3e-3 | 1.8e-3 |

**Slow mode.** The cancelled pole stays in the response to anything but the reference. A
change of the operating point by Δi needs r Δi more in the integral; until it is there the
current is off by the deficit over Kp, r Δi/Kp = (r ω τ/x) Δi (1 % for the defaults), which
decays with L/R = x/(ω r) (95 ms). The same holds for what the integrals did not take while
the voltage limit held them.

**Steady state.** In the phasor solution each phase of the source is a current source of
the operating point, I = conj(S/(3 V)) with the powers and the bus voltage that the model
gives (those of a power flow): the row of the branch current of the source reads I_k = −I
in place of V_a − V_b = E. The controls of a converter hold its current, so this is the
steady state they would reach; a voltage phasor computed beforehand from an assumed terminal
voltage would turn every error of the assumption into a current through the small
reactance (1 % of voltage is 7 % of current at x = 0.15). The voltage behind the reactor
follows from the solution and is where the source starts; with all sources at zero (a
frequency scan) the converter is an open circuit. At t = 0 the blocks start on that
solution: the phase-locked loop locked on the terminal voltage, the lags in the steady
state of their inputs, and the integrals of the current control at r i_d and r i_q
(`initial_integral` as signals), the voltage across the resistance, which is all the
controller adds to the feedforward in a steady state. The run then stays where the power
flow put it. What remains is the chord of the source, (ω h)²/8 of its voltage, which the
integrals take up within L/R: for short-circuit ratios of 20 and 3 the powers stay within
2.5e-5 per unit of the operating point at 50 µs (a quarter of that at 25 µs) and within
2e-7 after 0.5 s, and the voltage keeps an offset of 5e-6 to 1.2e-5
(`a_run_from_a_power_flow_stays_at_its_operating_point`).

The reactor has 1000 times its impedance for the zero sequence: a converter with three
wires carries none.

**Dc side.** With `dc_nodes` the bridge keeps its power balance: the power of the source,
p_dc = e_d i_d + e_q i_q (per unit, in the frame of the loop; e·i is the same in every
frame), is drawn from the dc nodes as the current i_dc = p_dc S / max(V_dc, V_dc,rated/10),
and the limit of (e_d, e_q) is m V_dc/2 with the V_dc of the grid point (a `pi_dq` whose
`output_max` is a signal). The current is a source between the dc nodes that follows its
signal one step late, like the ac source; it has no phasor and takes no value from the
steady state, so over the first step it carries the signal at t = 0. The dc current is
made of the voltage reference and the current of one grid point, e(t_n)·i(t_n), while the
source carries that voltage with the current of the next, e(t_n)·i(t_n+1): the two differ by
one step of the current while it changes. In a steady state they are the same, and the dc
power is the power at the bus plus r |i|² of the reactor: 2.9e-10 of the rating with the trapezoidal rule at
50 µs. With `2s-dirk` it is 1.4e-5: the method, L-stable, damps the energy that the
reactance exchanges within the period a little, which shows as a loss of the order of
(ω h)² of the reactive power of the reactor
(`the_dc_side_gives_the_power_of_the_ac_side_and_the_losses_of_the_reactor`). A dc link
with its capacitor and a PI of its voltage gives the same voltage, within 1e-9, as the
same dc side built from blocks and a `controlled_current_source`
(`dc_nodes_match_the_same_dc_side_built_from_blocks`); a dc voltage that drops from 12 to
9 kV takes the limit from 1.286 to 0.964 per unit, below the voltage of the bus, and the
active current of 1 per unit is no longer reached (with a constant dc voltage it is)
(`the_limit_of_the_voltage_follows_the_dc_voltage`).

**Against a switching bridge.** The same blocks drive a two-level bridge of six
`controlled_switch` elements with a carrier of 5 kHz, with the switching instants within
the steps (`the_averaged_model_gives_the_fundamental_of_a_switching_bridge`). Row by row
its currents differ from those of the averaged model by the ripple of the carrier, 0.065
per unit against the estimate (V_dc/2) ω/(8 x f_c) = 0.063; averaged over a carrier period
they differ by 8e-3 through a step of the current reference from 0.3 to 0.8 per unit.

**Faults.** With a three-phase fault at the terminals (0.35 per unit of voltage left), the
current reference is at its limit and the current within 2.4e-4 of it. A jump of the
voltage reaches the current for the one step before the feedforward follows, Δv ω h/x at
most (0.07 for a jump of 0.65 per unit at 50 µs): the current stays below 1.114 for a limit
of 1.1. A lag in the feedforward (`voltage_feedforward_time_constant_s`) lets the jump
through for its time constant instead (1.58 per unit when the fault starts, with 1 ms), so
the default is none. Runs at 100, 50 and 25 µs converge to the one at 12.5 µs with a factor
of 2.4 to 3.6 per halving (`the_fault_response_converges_with_the_time_step`).

### Grid-forming converter

`grid_forming_converter` (format `"0.12"`) is the same circuit as the grid-following
converter (three controlled sources, the coupled reactor, the dc current source) with other
blocks: it makes its own angle and voltage and is a voltage source to the grid
[Rosso et al.]. In per unit of the ratings, with p and q from the phase quantities (they do
not depend on the frame, so the angle does not enter its own loop through them):

```
frequency:   Δω = K/(1 + sT) ρ (p_ref − p_v),   ω = ω_ref + Δω,   θ = ∫ ω₀ ω dt,   Δω(0) = 0
             droop:  K = m, T = T_f                 (lag of the power)
             machine: K = 1/D, T = 2H/D             (2H dω/dt = p_ref − p_v − D (ω − ω_ref))
voltage:     u = v_ref + n_q (q_ref − q/(1 + sT_q)),   E = u + x,
             dx/dt = k_v (u − |v|), held while limited    (k_v = 0: x is the offset of the start)
reference:   (x_t/ω₀) di_c/dt = E − v − z_t i_c,   z_t = r_t + j x_t (reactor + virtual)
             i_ref = limit of i_c to I_max with priority
             p_v = v_d i_c,d + v_q i_c,q,   ρ = min(1, I_max/|i_c|)   (both of the last grid point)
control:     the current control of the grid-following converter (e = v + j x i + PI(i_ref − i))
source:      e_abc = dq0_to_abc(e, θ + ω₀ ω h)
```

**Droop and machine.** A frequency droop with a first-order lag of the measured power and a
virtual synchronous machine whose damping acts against the reference frequency are the same
system [D'Arco, Suul]: τ_f dω/dt = m (p_ref − p_v) − (ω − ω_ref) is 2H dω/dt with H = τ_f/(2m),
D = 1/m. OpenKeito writes both as one `lag` block with the gain K and the time constant T, so
a droop m with its lag T and the machine H = T/(2m), D = 1/m give the same run to the last bit
(`a_droop_with_its_filter_is_a_virtual_machine`). The lag of the power is that of the droop
controllers of [Pogaku, Prodanović, Green]; it is required (T > 0), being the state of the
frequency. The power p_v is the virtual power of the current limit below; without the limit
it is the measured power less the lag τ of the current control. In the steady state of an
island the frequency is f_ref (1 + K (p_ref − p)) and two converters share a change of load in
the inverse ratio of their K; right after a step of the power the frequency changes at
Δp f₀/(2H) [Kundur, chapter 3].

**Current reference.** The voltage E∠0 of the frame of θ is behind the reactor and the
virtual impedance; the current it drives through them, (x_t/ω₀) di/dt = E − v − z_t i in that
frame (an inductance seen in a frame turning at ω₀), is solved within the controls with the
trapezoidal rule from one grid point to the next, i_n = c₁ i_{n−1} + c₂ (u_{n−1} + u_n) with
u = E − v and complex constants c₁, c₂ of the step (a dynamic virtual impedance; with z_t =
the reactor alone it is the current of the reactor itself). The current control follows it
with 1/(τs + 1), so to the grid the converter is E behind z_t. Two simpler references were
tried and dropped, both measured on the cases of the tests: the static admittance
(E − v)/z_t, which current saturation is usually described with for converters with an LC
filter, where v is the voltage of the filter capacitor [Qoria et al. 2020a], feeds the
derivative of the current in the grid inductance (v contains L_g di/dt) back with the gain
1/|z_t| = 6.7:
it was unstable behind a short-circuit ratio of 3 and below, and also in an island with a
light load (a resistance R: the gain R/|z_t| = 13); a lag on v that cured the grid left the
island unstable. And the source of E without a current control (e = E − z_v i) is stable,
but its limit could only take the current of the next τ, which points along E and not along
the current of the fault. The RL circuit of the reference has no fast path from v (its
response to v is an integral), carries the transient part of a voltage source behind its
reactor, and points as the current of the fault does (mostly −q).

**Current limit and windup.** The reference is limited to I_max by the `dq_limiter` of the
grid-following converter, with its priority: current saturation [Qoria et al. 2020a], which
holds the current at the limit, where the alternative, a virtual impedance that grows with the
current, holds it only approximately. While the limit acts, the power that the converter
delivers falls (during a fault at the terminals to almost 0) and no longer follows the angle.
Fed back to the frequency loop, it makes the frequency run away during the fault, and after
the clearing the loop can settle at an equilibrium within the limit, a saturated stable
equilibrium [Arjomandi-Nezhad et al.], where the limited power meets the reference: the
converter then stays at its limit and is no voltage source again. The loop takes instead the
virtual power feedback of [Kkuni, Yang], the power of the reference before the limit at the
terminal voltage, p_v = v_d i_c,d + v_q i_c,q: within the limit it still follows the angle
(the circuit of the reference is not limited), and the loop has no stable equilibrium there.
In the case of the tests (a short-circuit ratio of 1.2, 0.8 per unit) p_v meets p_ref within
the limit only beyond the top of its curve, an unstable crossing; the stable equilibrium is
that of the converter without a limit. The gain of the loop is scaled by the share of the
current that the converter can give, ρ = min(1, I_max/|i_c|), so the frequency moves less
while the converter cannot follow its angle. This is a continuous form of a method of
[Qoria et al. 2020b], which cuts the droop gain to a tenth during an overcurrent (their
section IV-A). That paper limits the current by a virtual impedance, not by saturation, and
shows the drawback of the method itself: after a phase jump the reduced gain slows the
resynchronization; it proposes instead a gain that varies with the magnitude of the ac
voltage reference. The transient stability of a converter with current reference saturation
is analyzed in [Rokrok et al.]. A step of the gain and of the power at the limit, which was
tried, makes the fault response first order in the time step (away from the switching
instants the difference from 12.5 µs at 25 µs was 0.60 of that at 50 µs). p_v and ρ are
those of the last grid point. The integral of the voltage
is held while the current was limited at the last grid point (conditional integration
[Åström, Hägglund]); without the hold the internal voltage winds up to 2.3 per unit during
the terminal fault of the tests and that test fails. When the limit is not reached ρ is 1 and the limiter passes its input, and a run
equals the one without a limit bit for bit
(`a_fault_that_does_not_reach_the_limit_runs_as_without_it`). A converter at its limit at
any time step within the last 0.5 s of a run is reported (W296): the run ended during a
fault or shortly after it, the converter lost synchronism or keeps swinging, or the references ask for an
operating point beyond the limit (`a_converter_that_ends_at_its_limit_is_reported`). The
window is not the last point alone because a converter that has lost synchronism or keeps swinging goes in
and out of the limit, and its last point can fall between two visits; the length of the window
is set below.

**Long faults.** Behind a short-circuit ratio of 1.2 at 0.8 per unit (as the example
`grid_forming.json`), a three-phase fault through 1e-3 per unit at the terminals for 0.1, 0.5,
1 and 2 s: the droop (5 %, 20 ms) leaves the limit 0.005, 0.18, 0.30 and 0.04 s after the
clearing, the machine (H = 2 s, D = 20) 0.003, 0.14, 1.00 and 1.28 s, and both come back to
the operating point (at the end, 4 s after the clearing, P within 2.2e-4 per unit, f within
5e-4 Hz, the angle to the grid within 0.02° up to whole turns; after the fault of 2 s both
have turned once more than the grid)
(`after_a_long_fault_the_converter_leaves_its_limit_and_returns`). That they come back is
true of these constants and faults, not in general: whether a converter survives a fault is
a limit of transient stability, set by the length of the fault, the inertia and damping and
the operating point. Behind the same grid, a machine of H = 1 s and D = 10 after a fault of
0.5 s, the machine of H = 2 s with the active current first after 1 s, and the same machine
at 1 per unit after 0.5 s do not come back: for the 15 s after the clearing they go in and
out of the limit (57 %, 86 % and 60 % of the last 3 s at it). With the active current first
the angle slips on against the grid (3.0 turns in the last 5 s), in the others it swings
without settling (0.10 and 0.14 turns). Each is W296, and the first is out of the limit at
its last point, 0.11 s after its last visit
(`a_converter_that_loses_synchronism_after_a_fault_is_reported`). Counted against the
source over the whole run (`openkeito.metrics.pole_slips`,
`python/tests/test_pole_slips.py`), these three slip 0, 9 and 0 times, the machine of
H = 1 s and D = 10 slips once after a fault of 1 s, and the converters that come back
slip once after the faults of 2 s and not after the shorter ones: W296 and the count of
slips say different things, and the core reports only the first. Converters that came back
left the limit for good within 1.3 s of the clearing, and converters that did not were out
of it for less than 0.31 s at a time. The window of W296 is 0.5 s: a second would also
report the example `grid_forming.json`, whose converter is last at its limit at 1.155 s,
0.85 s before the end of the run. With the first form of this
converter, the measured power and its reference scaled by ρ, the droop stayed at its limit to
the end of the run after the faults of 0.5 and 1 s and the machine after those of 1 and 2 s,
at 0.09 per unit and 50 Hz (W296 reports each); with the virtual power but the gain not scaled
the machine kept slipping after those of 0.5, 1 and 2 s.

**Loop of blocks.** The limit, ρ and p_v of the last grid point and the circuit of the
reference (its values of the grid point before) are read through `delay` blocks of one step,
and they close one loop of blocks with the angle. The first block of the loop is such a delay,
so one pass gives its values and a second pass confirms them at every grid point
([Loops of blocks](#loops-of-blocks); `control_loop_iterations` counts one per step, and one
more at t = 0, where the delay of p_v gives its input).

**Steady state.** In the phasor solution the converter is the current source of its operating
point, as the grid-following converter. At t = 0, E e^{jθ} = v + z_t i of the solution gives
θ and E (`atan2` and `hypot` of `expression` blocks on the stationary components at t = 0),
the circuit of the reference starts at its steady state (E − v)/z_t = i, Δω starts at 0 (so
the frequency starts at f_ref, also when p_ref is not the power of the operating point, W292,
and from rest), and the integrals of the current control at r i.
Within a step the sources follow their signals as sines of the rated frequency,
x(t_n + f h) = [sin((1 − f) ω₀ h) x_n + sin(f ω₀ h) x_{n+1}] / sin(ω₀ h), exact for every sine
of that frequency, instead of the straight line of the other controlled sources: a voltage
source behind a reactor turns the chord of a straight line, f (1 − f)(ω₀ h)²/2 at the stage of
2S-DIRK, into a current. Behind short-circuit ratios of 20, 3 and 1.2 (X/R 10, 0.8 per unit
at 1 per unit of voltage) the powers stay within 3.2e-6 per unit of the operating point over
1 s at 50 µs, with a droop and with a machine (with straight lines up to 4.4e-5)
(`a_run_from_a_power_flow_stays_at_its_operating_point`). Without the steady-state
initialization the converter starts from rest with E = v_ref.

**Verification** (`crates/openkeito-core/tests/grid_forming.rs`, 50 µs, 2S-DIRK):

| Case | Closed form or linearization | Measured |
|---|---|---|
| Island, load 0.5 → 0.8 per unit, droop 5 % | Δf = −m Δp f₀ (Δp of the run); p = \|E/(z_t + R)\|² R | Δf within 1.3e-8, p within 1.1e-7 (relative) |
| Island, load +0.1 per unit, H = 5 s, D = 1 | slope of f over 50–150 ms after the step: Δp f₀/(2H), decaying with 2H/D | within 7.3e-5 |
| Behind SCR 5, H = 2 s, D = 20, p_ref +0.05 | root of the linearized equations of the converter (below) | ω_d 14.7012 against 14.7009 rad/s (0.002 %), σ 2.5129 against 2.5134 1/s (0.02 %) |
| Two converters, droops 5 % and 2.5 %, load +0.4 | Δp₁/Δp₂ = m₂/m₁ = 0.5 | 0.5 within 1.4e-8 |
| Droop 5 %, 20 ms against machine H = 0.2 s, D = 20 | the same system | difference 0 |

The swing is compared with the root of the equations of the converter without its limit,
linearized at the new operating point in the frame of θ: the angle and the frequency, the
circuit of the reference (solved in the frame of θ with x_t fixed, so it shows x_t to what E
drives and x_t (1 − Δω) to what the grid drives), the current with its control (the reactor at
the frequency of θ, the gains x/(ω₀τ) and r/τ, v and x i fed forward), the grid inductance at
the frequency of θ, and p_v one step late (the root of det(sI − A − e^{−sh} B) = 0, B the path
through p_v). Without the delay σ is 2.5190 1/s. The classical 2H s² + D s + ω₀K = 0, K =
∂P/∂δ of the power delivered from E behind the reactor and the grid impedance, gives σ = D/(4H)
= 2.500 and ω_d = 14.686: 0.5 % and 0.1 % off. An earlier form of this table added to D a term
K_ω = ∂P/∂ω of the power with all reactances scaled by (1 + Δω), which is not the circuit of
the reference, and fed the loop with the measured power, whose lag τ takes about ω₀Kτ = 0.9
from D: the two nearly cancelled.

**Faults.** Behind a short-circuit ratio of 10 at 0.8 per unit, a three-phase fault through
0.01 per unit at the terminals for 150 ms (opening at the current zeros): the current stays
at the limit, 1.1015 at most for a limit of 1.1 (1.1013 with a machine of H = 1 s, D = 50),
the first period of the fault included; after the clearing the power is back within 1 % of
the operating point 0.34 s later (0.33 s), and the angle of the internal voltage keeps within
2.4° (0.8°) of its distance to the grid (`a_fault_at_the_terminals_holds_the_current_and_the_converter_returns`).
With the reactive current first the fault current is the reactive current at the limit; with
the active current first and a virtual resistance of 0.05 per unit (which damps the transient
part of the reference in 8.7 ms instead of 95 ms) the active current is at the limit within
6e-4 (`the_priority_decides_what_is_left_during_a_fault`). The fault response at 50 and 25 µs
differs from that at 12.5 µs by 7.6e-3 and 2.5e-3 away from the switching instants and by
5.1e-4 and 1.7e-4 in the mean (`the_fault_response_converges_with_the_time_step`); a step of
the power reference behind a short-circuit ratio of 3 differs by 3.5e-4, 1.5e-4 and 5.0e-5
at 100, 50 and 25 µs (`a_step_of_the_reference_converges_with_the_time_step`).

**Dc side** as for the grid-following converter: in an island fed from 12 kV the dc power is
the power at the bus and the losses of the reactor within 3.7e-6 of the rating with 2S-DIRK
(`the_dc_side_of_a_grid_forming_converter_gives_its_power`).

**Cost.** 75 blocks (90 with the voltage integral and `dc_nodes`), the loop evaluated twice:
3.0 µs per time step on one P core (measured with 73 blocks; with 75 the run of the example
takes the same time within the scatter of repeated runs), against 0.3 to 0.4 µs for the grid-following converter.

### LC filter and voltage control

With `filter` (format `"0.13"`) the reactor of the converter is the inner reactor of an LC
filter, and the converter controls the voltage of its capacitor, the cascade of a voltage and
a current control of the converters of [Pogaku, Prodanović, Green] and [D'Arco, Suul, Fosso]
(there with a virtual synchronous machine, sections 3.3.5 and 3.3.6), here with the frequency and
voltage loops above. The circuit: the sources, the reactor r + jx to the filter nodes, from each
filter node a
capacitor C = b_c/(ω₀ Z_base) behind the damping resistance r_d to the star point, and the
grid-side reactor r_g + j x_g (with 1000 times its impedance for the zero sequence, as the
reactor) to the bus. In per unit, in the frame of θ, with v_c the capacitor voltage, i_l the
current of the sources and i the grid-side current:

```
voltage reference:  v* = E∠0 − z_v i − z_l i        (z_v the virtual impedance, quasi-static;
                                                      z_l that of the current limit, below)
voltage control:    i_cmd = k_p (v* − v_c) + φ + F i + j b_c v_c,   dφ/dt = k_i (v* − v_c)
limit:              i_ref = limit of i_cmd to I_max with priority (dq_limiter)
current control:    e = v_c + j x i_l + PI(i_ref − i_l)             (as without the filter)
virtual current:    (x_t/ω₀) di_v/dt = E − v − (r_t + j (x_g ω + x_v)) i_v,
                    r_t = r_g + r_v, x_t = x_g + x_v,   ω of the grid point
frequency loop:     p_v = v_d i_v,d + v_q i_v,q,   ρ = min(1, I_max/|i_v|)
```

In the circuit of the virtual current x_v is dynamic, as in the circuit of the reference without a
filter: it adds to the inductance x_t/ω₀, while in the voltage reference z_v is quasi-static.

The feedforward F i and the term j b_c v_c take the grid-side current and the current of the
capacitor (at the rated frequency) off the work of the PI, as the feedforward of v and j x i
does for the current control; with F = 1, r_d = 0 and an ideal current control the capacitor
voltage follows (b_c/ω₀) s v_c = k_p (v* − v_c) + φ. The current control is that of the
grid-following converter with the capacitor voltage as its feedforward: the current of the
sources follows i_ref with 1/(τs + 1).

**Virtual current.** The frequency loop takes the power of the virtual current of E behind the
grid-side reactor and the virtual impedance, solved in the controls with the trapezoidal rule
from one grid point to the next, i_n = [(2 − A) i_{n−1} + α (u_n + u_{n−1})]/A with u = E − v,
α = ω₀h/(2x_t) and A = 1 + α (r_t + j (x_g ω_n + x_v)): the circuit of the reference without a
filter, with the grid-side reactor at the frequency of θ. With the voltage control, v_c = E −
z_v i, the grid-side current of the converter is that current in a steady state at any
frequency, so p_v is the measured power there
(`a_machine_damped_against_the_frequency_of_the_grid_keeps_only_its_droop`: with the reactance
x_g fixed, as the circuit of the reference without a filter has it, the measured power was 2.9 %
off the droop after a step of the frequency of the grid by 0.2 Hz). While the current is
limited it still follows the angle, and ρ scales the gain of the frequency loop, as without a
filter. With a virtual impedance as the current limit the circuit takes its z_l at most at its
value at t = 0, r_t + R_v and x_g ω_n + x_v + σ R_v with R_v = min(R, R(0)) in A (the inductance
stays x_g + x_v: z_l is quasi-static, as in the voltage control), so that the virtual current is
the grid-side current in a steady state with the limit acting from the start. R_v is 0 in a run
that starts below the threshold, which is then that of the circuit without it bit for bit.
Taking all of z_l (R_v = R) breaks the virtual power while the limit acts: during a fault the
circuit carries about the limited current, ρ is about 1 and p_v about the measured power, and
after faults at the terminals of 0.1, 0.5 and 1 s behind a short-circuit ratio of 1.2 the droop
came back with 1, 1 and 2 turns more than the grid (0, 0 and 1 with R_v) and the machine (H = 2 s,
D = 20) did not come back after 0.5 and 1 s (7 and 8 turns). Taking ρ from a second circuit
without z_l and p_v from the one with all of it still lost the machine after 0.5 and 1 s (2
turns), and a lag of 1 s on z_l in the circuit kept the power off its reference for seconds
after the fault. Another power was tried and dropped: the measured power with the power at the capacitor
voltage of the part of the reference that the sources do not follow, p + v_c·(i_cmd − i_l).
In the fault at the terminals behind a short-circuit ratio of 10 for 150 ms (without the damping
resistance) the reference of the voltage control was far beyond the limit and the capacitor
voltage rang; that power swung between −8 and +1 per unit, the frequency ran to 53 Hz and the
converter slipped 7.5 turns after the clearing.

**Windup.** The integrals φ of the voltage control are held while the reference was limited at
the last grid point, as the integral of the voltage magnitude (conditional integration
[Åström, Hägglund]). A hold only while their step points further out of the limit, (v* − v_c)·
i_cmd > 0 (the vector form of `pi_dq`), was tried and gave the same results in the tests of this
section, so the simpler hold stays.

**Damping of the filter.** While the current of the sources is held at its limit the converter is
a current source and the capacitor and the grid-side reactor form a series resonance (about
580 Hz for the defaults) that only r_g and r_d damp. Without r_d the grid-side current rings
through a fault at the terminals (0.28 per unit about its mean of 0.91 in the last 50 ms of a
fault of 150 ms); with the default r_d = 0.5 per unit (a damping ratio of the resonance of 0.15,
and a loss of r_d b_c² = 1.25e-3 per unit at 1 per unit of voltage) it is within 5e-5 of its mean,
1.108 per unit, the limit and the capacitor current
(`without_damping_the_resonance_of_the_filter_rings_while_the_current_is_limited`).

**Defaults.** The constants of the filter and its gains were first chosen with the linearized
equations of the converter (the circuit, both controls, the droop or machine with its lag, the
voltage droop with its lag and the delay of one step of the sources as a second-order Padé
approximation), behind short-circuit ratios of 50, 20, 10, 3 and 1.2 (X/R 10) at 0.8 per unit
and in an island on a resistance at 0.5 per unit, with a droop of 5 % (20 ms) and machines of
H = 2 s, D = 20 and H = 1 s, D = 10, at 50 µs, with the measured power in the frequency loop.
That grid-connected linearization is not kept in the repository (the island form is, in
`a_step_of_the_voltage_in_an_island_swings_as_the_linearized_converter`). In it, with a
grid-side reactance of 0.05 per unit the droop or the machine was unstable behind the strong
grids for every set of gains that was tried (swings of a few hertz growing at up to 45 1/s), and
with 0.15 per unit the slowest root of the defaults is that of the current control (r ω₀/x =
10.5 1/s, the slow mode of the grid-following converter) with the droop and about D/(4H) with
the machines.

The choice of the gains is checked in the time domain, in the same 18 cases at 50 µs, by a sweep
kept as a test (`a_sweep_of_the_gains_of_the_voltage_control`, ignored by default; 12 s with
`--release`): 105 sets, k_p in {0.5, 1, 1.5, 2, 3, 4, 6}, k_i in {50, 100, 200, 400, 800} 1/s
and F in {0.5, 0.75, 1}, each from the steady state with a step of p_ref by 0.05 per unit and of
v_ref by 1 % at 0.1 s. A case counts as unstable when its response grows (the largest departure
of p and v_c,d from their final means over 1.2–1.5 s is more than 1.02 times that over 0.6–0.9 s)
or ends with the current at its limit, and as slow when it decays slower than 1.2 1/s (that ratio
0.5 or more). 52 sets are stable in all 18 cases and 35 decay faster than 1.2 1/s in all of
them, the defaults k_p = 3, k_i = 200 1/s, F = 0.75 among them; so do all the sets next to them
(k_p 2 to 6 at k_i = 200 1/s and F = 0.75, k_i 100 to 400 1/s at k_p = 3, and F = 0.5). The
other sets fail behind a grid, never in the island (no set is unstable there): 34 of the 35 sets
with F = 1 are unstable behind a short-circuit ratio of 50 (for example k_p = 3, k_i = 200 1/s:
a swing near 30 Hz at the current limit), with k_i = 800 1/s and F = 0.75 the sets with k_p up to
3 are unstable in some case (k_p = 3 behind a short-circuit ratio of 50), k_p = 0.5 is unstable
in 12 of its 15 sets (k_i = 50, 200, 400 and 800 1/s at F = 0.5, k_i = 200, 400 and 800 1/s at
F = 0.75 and all five at F = 1), and with k_i = 50 1/s and F = 0.5 or 0.75 the machine of
H = 1 s behind a short-circuit ratio of 1.2 is slow or unstable. The defaults decay behind a
short-circuit ratio of 50 and in the island, with the droop and both machines, at 50 and 20 µs
(`the_defaults_of_the_filter_are_stable_behind_a_strong_grid_and_in_an_island`; the machines
with about e^{−0.6 D/(4H)}, a ratio of 0.23 to 0.28). These are the defaults of OpenKeito, not
the data of a product; a filter with other constants needs gains of its own.

**Steady state.** In the phasor solution the sources inject the current of the operating point
at the bus and the current of the capacitor, i_l = i + v_c/(r_d − j/b_c) with v_c = v + z_g i
from the voltage and current of the operating point. At t = 0, E e^{jθ} = v_c + z_v i of the
solution gives θ and E, the circuit of the virtual current starts at its steady state, φ at
i_l − F i − j b_c v_c (so that i_cmd = i_l), and the integrals of the current control at r i_l.
Behind short-circuit ratios of 20, 3 and 1.2 the powers stay within 3.6e-5 per unit of the
operating point over 1 s at 50 µs and the capacitor voltage within 8.7e-6, with a droop and with
a machine; at 25 µs within 9.0e-6 (a quarter: what moves them is the numerical damping of
2S-DIRK of the reactive energy of the filter, of the order of (ω₀h)², which the integrals take
up; with the trapezoidal rule 3.1e-5 and 2e-6)
(`a_run_with_an_lc_filter_from_a_power_flow_stays_at_its_operating_point`).
With the current limited by a virtual impedance (below) E starts with the virtual impedance z_l
of the limit at the current of the operating point in it, E e^{jθ} = v_c + (z_v + z_l) i (the lag
of |i| starts at |i|, so z_l is 0 below the threshold I_th), and the virtual circuit of the
frequency loop takes z_l at most at that value (below): above the threshold the operating point
is a steady state with z_l acting, and p_v is the measured power in it. Behind a short-circuit
ratio of 10 from 1.05 per unit (a current of 1.051, I_th = 1) with a gain k of 0.1 per unit the
powers stay within 1.4e-5 (p) and 2.8e-5 (q) per unit over 5 s, with a droop and with a machine
(H = 2 s, D = 20); at 0.95 per unit, below the threshold, within 2.0e-5 and 2.9e-5 over 1 s
(`an_operating_point_above_the_threshold_of_the_virtual_impedance_starts_in_its_steady_state`).
The steady state is not stable for every gain. With the default gain (1.49 per unit, the slope
d(|z_l| I)/dI = k |1 + jσ| (2I − I_th) of 8.4 per unit at I = 1.051) the run starts at the
operating point (p within 7.5e-6 over 10 ms) and then swings near 100 Hz and leaves it within
0.2 s (p 0.09 per unit off by 0.4 s, W220), with the droop and with the machine. That swing is
the loop of the lag of |i| and the slope of the reactance of z_l through the grid-side
inductance, not the voltage control: a linearization reduced to a constant E (review of
2026-11-30) has it too (109 Hz, growing at 81 1/s), it stays unstable with the proportional gain
of the voltage control at 10 and 30, and it is damped with σ ≤ 1. With T = 50 ms that swing is
gone and a slow instability that involves the frequency control (the angle) is left, the
reactive power drifting by 4e-4 to 5e-4 per unit over 3 s and 6e-3 to 9e-3 over 8 s (with T =
0.1 and 0.2 s as well, at a ratio of 10); it stays with the voltage droop at 0. With the gain at
0.15 per unit (T = 20 ms) or 0.2 (T = 50 ms) the run
stayed (over 20 s), and with 0.1 behind a ratio of 3 and at 1.01 and 1.08 per unit; with 0.2 to
0.5 and T = 20 ms behind a ratio of 10 it did not. W297 says so. Without z_l in E, or in the
virtual circuit, the run leaves the operating point at once (without either, the power swung by
0.59 per unit at the start).

**Current limit by a virtual impedance.** With `current_limit_method` `virtual_impedance` a
virtual impedance that grows with the current is subtracted from the voltage reference: the
virtual impedance current limiting of [Paquette, Divan], here in the threshold form of [Qoria et
al. 2020b], eqs. (3a) and (3b) (compared with current saturation in [Qoria et al. 2020a]). The
virtual impedance of [D'Arco, Suul, Fosso] (section 3.3.5) is the quasi-stationary voltage drop
of z_v above, not a current limit:

```
z_l = R (1 + j σ),   R = k max(0, |i|_f − I_th),   (1 + s T) |i|_f = |i|
```

The voltage control keeps the converter a voltage source behind the larger impedance; the
saturation at I_max stays behind it, and while either acts `limit_active` is 1 (W296 reads it).
The lag of the magnitude (T = 20 ms by default) and the gain set how fast the loop of the
virtual impedance is: with the slope d(|z_l| I)/dI = k |1 + jσ| (2I − I_th) at I_max of 18 per
unit (twice the default gain) the capacitor voltage swung by 0.17 per unit through the fault with
T = 5 ms and by 0.04 with 20 ms, and the saturation acted in part; with the default gain (9.1 per
unit) and 20 ms it is within 0.003. The default gain is the one with which a fault at the
terminals settles
at I_max for E = 1 (|z_g + z_v + k (I_max − I_th)(1 + jσ)| I_max = 1, the larger root of a
quadratic). In a quasi-steady fault at the terminals through r_f, v_c = (z_g + r_f) i and v_c =
E − z_l i give E = |z_g + r_f + z_l(I)| I, which the current meets within 0.1 % (below). The
method holds the current only approximately (the saturation behind it catches what is left of a
transient): the current of the sources was at most 1.11 per unit with the defaults.
A reference whose current is above the threshold in a steady state keeps the virtual impedance
acting (W296 from `limit_active`). Reached from below the threshold, the converter delivers less
than its reference, since the virtual circuit keeps R_v = R(0) = 0: behind a short-circuit ratio
of 10, a step of p_ref from 0.8 to 0.9 per unit with a threshold of 0.85 settles at 0.898 per unit
with R = 0.078 per unit, and one to 1 per unit with a threshold of 0.95 fell back to 0.75 per unit
at the saturation (a steep virtual impedance, as above). Started above the threshold, a step down
below it settles at its reference (R_v follows R down to 0) and a step up does not: from 1.05
per unit (k = 0.15 per unit, T = 50 ms) to 0.95 settles at p 0.94999 (p_v 0.95000), to 1.08 at
1.055 with R from 0.0077 to 0.0086 per unit
(`from_above_the_threshold_the_virtual_circuit_follows_the_limit_down_only`). The frequency loop
takes the virtual current and ρ as with saturation. With `"limit_gain_scaling":
"voltage_reference"` (format `"0.18"`) ρ is instead the gain of eq. (25) of [Qoria et al.
2020b] (read in the authors' version; the numbers of the equations in the published version
are not checked), the magnitude of the voltage reference that the virtual impedance of the
limit leaves of 1 per unit, with a min added:

```
ρ = min(1, |1 − z_l i|) = min(1, √((1 − δe_d)² + δe_q²)),   δe = z_l i
```

It is 1 while z_l = 0, so it acts only while the virtual impedance does, unlike the share of
the current, which also acts at the saturation. In a fault at the terminals v_c = (z_g + r_f) i
and v_c = E − z_l i give 1 − z_l i = 1 − E + (z_g + r_f) i: ρ is near |z_g + r_f| I, the small
gain that paper finds for a bolted fault. The rest of the loop is not that of the paper: their
droop takes the measured power, the loop here the virtual power p_v (the power of the current
before the limit, above), so the field gives the gain of eq. (25) in a different loop, and
results of the paper (critical clearing times) are not expected to carry over. The cut of the
droop gain to a tenth during an overcurrent (their eqs. (22) and (23)) and the gain from the
voltage reference without the virtual impedance (eq. (24)) are not fields
(`docs/capabilities.md`).

**Damping against the frequency of the grid.** With `"damping_reference": "pll"` the virtual
synchronous machine damps its frequency against that of the bus from a phase-locked loop, and a
droop k on the power reference sets the steady state, as in [D'Arco, Suul, Fosso]:

```
2H dω/dt = ρ (p_ref − p_v) − D (ω − ω_pll) − k (ω − ω_ref)
```

which is the same lag, K = 1/(D + k), T = 2H/(D + k), on ρ (p_ref − p_v) + D (ω_pll − ω_ref).
The phase-locked loop is the `pll` block of the grid-following converter on the terminal voltage
(natural frequency 20 Hz, damping 0.707 by default), and it starts locked. In a steady state ω =
ω_pll = ω_grid and p = p_ref − k (f − f_ref)/f_rated, whatever D; with the damping against the
reference it is D in place of k, so the default k = D keeps that steady state. The machine
swings with less damping than D/(4H), since the frequency it is damped against swings with it.

**Verification** (`crates/openkeito-core/tests/grid_forming_lc.rs`, 50 µs, 2S-DIRK):

| Case | Closed form or linearization | Measured |
|---|---|---|
| Island on 2 per unit, voltage reference +1 %, k_p = 0.1, k_i = 300 1/s, F = 1 | the two pairs of roots near 640 rad/s of the linearized equations of the converter (the form of [Pogaku, Prodanović, Green]: the circuit, both controls, the droop, the virtual current, the sources and p_v one step late; det(sI − A − e^{−sh}B) = 0) | σ 45.887 against 45.825 and 57.774 against 57.828 1/s, ω_d 635.964 against 636.047 and 625.703 against 625.664 rad/s (0.14 % and 0.014 %; at 25 µs 0.04 % and 0.09 %, 0.001 % and 0.01 %) |
| Fault at the terminals, SCR 10, 150 ms | current of the sources at the limit 1.1 | 1.1151 at most (droop), 1.1036 (H = 2 s, D = 20); 1.0998 in the fault; back within 1 % of P 0.24 s (2.0 s) after the clearing |
| Virtual impedance, fault at the terminals for 0.5 s | E = \|z_g + r_f + k (I − I_th)(1 + jσ)\| I | SCR 10, I_th 0.95, k 1.5, σ 5: 1.05562 against 1.05480 (7.8e-4); SCR 1.2: 2.2e-5; SCR 10, I_th 0.9, k 2, σ 3: 9.5e-4; the defaults: 1.10097 for the limit 1.1 |
| Virtual impedance below its threshold (a fault behind 0.2 per unit) | the run with saturation | the same bits |
| Frequency of the grid −0.2 Hz, SCR 10, 0.5 per unit, H = 2 s | ΔP = −D Δf/f₀ (reference), −k Δf/f₀ (pll) | reference D = 20: 0.080000 (1e-8 relative; with the filter 8.3e-5); pll k = D: 2.3e-12 (8.3e-5); pll k = 5 with D = 20 and 40: 0.020000 (7e-7 and 4e-12; 2.9e-4); k = 0: 1e-6 (9e-6) |
| Swing after a step of p_ref, SCR 5, H = 2 s, D = 20, k = 5, no filter | the root of the linearized equations with the phase-locked loop (angle and integral) | loop of 5, 10, 20 Hz: ω_d 14.6803, 14.8140, 14.8184 against 14.6806, 14.8137, 14.8182 rad/s; σ 1.4013, 1.6214, 1.6852 against 1.4019, 1.6221, 1.6859 1/s |

The response converges with the time step: the fault at the terminals behind a short-circuit
ratio of 10 at 100, 50 and 25 µs differs from that at 12.5 µs by 0.096, 0.048 and 0.024 (the
current of the sources and p, away from the switching instants), of first order: the limit, the
hold of the integrals and the virtual impedance act from one grid point to the next
(`the_fault_response_with_an_lc_filter_converges_with_the_time_step`).

**Long faults.** Behind a short-circuit ratio of 1.2 at 0.8 per unit, faults at the terminals of
0.1, 0.5 and 1 s (`saturation_and_virtual_impedance_after_faults_of_several_lengths`):

| Control, limit | 0.1 s | 0.5 s | 1 s |
|---|---|---|---|
| droop, saturation | back 0.35 s; 1.112 / 1.354 | 0.83 s; 1.126 / 1.354 | 0.58 s, one turn more; 1.364 / 1.403 |
| droop, virtual impedance | 0.19 s; 1.100 / 1.354 | 0.40 s; 1.120 / 1.354 | 0.83 s, one turn more; 1.311 / 1.359 |
| machine, saturation | 1.59 s; 1.109 / 1.354 | 2.15 s; 1.121 / 1.354 | does not come back (W296, 4 turns); 1.357 / 1.397 |
| machine, virtual impedance | 1.14 s; 1.100 / 1.354 | 1.81 s; 1.118 / 1.354 | 2.22 s; 1.111 / 1.354 |

(the time after the clearing to P within 1 % for good; the largest current of the sources and of
the grid side, per unit). The droop is 5 % (20 ms), the machine H = 2 s, D = 20; without the
filter the machine came back after faults of 2 s. Above 1.1 the largest currents are those of
the slip after the clearing; the grid side also carries the discharge of the capacitor at the
start of the fault.

## Three-phase components

Three-phase components and transformers are expanded into elements when the circuit is
built. Their inner nodes are numbered but not named in the model (error messages call them
`V(LINE1:1.a)`, with a `:` that node names cannot contain). Every recorded current is a
linear combination of element currents, such as the current into a pi line at its sending
end (series branch plus shunt capacitance) or the line current of a delta winding (the
difference of two winding currents).

Conventions: phasors are rms with a cosine reference, x(t) = √2·|X|·cos(ωt + ∠X); the phase
sequence is a, b, c; symmetrical components use a = e^{j120°} and
[X0, X1, X2] = (1/3)[[1, 1, 1], [1, a, a²], [1, a², a]]·[Xa, Xb, Xc] [Fortescue].

### Coupled RL branches

n branches with v = R i + L di/dt, R and L symmetric n×n matrices, L positive
definite: up to three within the three-phase components and the transformers, up to 12 for
a `coupled_rl` or a `pi_line` of N conductors written with `nodes` (format `"0.14"`). The
element keeps fixed-size arrays of 3, 6 or 12 and uses the first n rows; three phases keep
the arrays of 3 they always had, so their results do not change by a bit. With the stage formula di/dt = α(i − i_start) − c·f_prev,

```
(R + α L) i = v + L (α i_start + c f_prev)
i = G v + h,   G = (R + α L)^-1,   h = G L (α i_start + c f_prev)
```

G is a conductance matrix between the two node sets and h a history current per branch;
G and H = G·L are computed once for each α of the run (regular stages, backward-Euler half
steps, the negligible step at t = 0+). The derivative for the next stage is
f = α(i − i_start) − c·f_prev, which equals L⁻¹(v − R i). A branch with n = 1 is a series RL.
Positive- and zero-sequence values give the matrix with self value (Z0 + 2Z1)/3 and mutual
value (Z0 − Z1)/3, whose eigenvalues are Z0 (once) and Z1 (twice).

A zero-sequence impedance k times the positive-sequence one (k of 1e6 for a branch without
a zero-sequence path) makes the entries of G times those of L k times the entries of
G·L, so the product loses log10 k digits, and h with it. In a regular stage that is a
relative error of k·1e-16 of the current. In the step at t = 0+, whose α is 1e6 times
larger, G is 1e6 times smaller and the same error of h is a voltage error 1e6 times larger:
with G·L, k = 1e6 moved the voltages at t = 0+ by 1e-4 and k = 1e8 by 1e-2. Where the
product loses more than two digits and αL is above R, G·L is therefore computed as
(I − G R)/α, which is the same matrix: there G R is the small part, and what it loses does
not reach h. The voltages at t = 0+ then do not depend on k
(`a_large_zero_sequence_ratio_leaves_the_start_steady`). Ordinary ratios keep the product.

R + αL must be regular for every α of the run, and these span many orders of magnitude:
2/h for a backward-Euler half step, 3.41/h for a regular stage of 2S-DIRK, 1e6/h at
t = 0+ and, with switching instants within the step, up to 3.41e6/h for the shortest part
of a split step. A branch whose resistances and inductances have different ratios between
the sequences is governed by R at a small α and by L at a large one, so a matrix that is
regular at one α can be singular to rounding at another. Validation therefore looks at
the pivots of R + αL for all of these coefficients (`Simulation::stage_coefficients`, the
same numbers as the solver's stages) and reports the smallest as E139, with the α at which
it fails; its threshold is 100 times stricter than that of the run. What remains for the
run (E204) is a branch given by matrices that is singular only at an α between the two
ends of a split step: for sequence values the ratio is monotonic in α, so the ends
suffice. Over 396 models (zero- to positive-sequence inductance ratios of 1e9 to 1e17, both
methods, both kinds of switching, three time steps) validation refuses the model or the
run completes (`tests/diagnostics.rs`).

A nodal capacitance matrix C (i = C dv/dt) is treated in the same way: conductance αC and
history current C(α v_start + c f_prev).

The source `three_phase_source` is three ideal voltage sources between inner nodes and the
star point, in series with a coupled RL branch to the bus.

### Pi lines

A line of length ℓ with `sections` = N is N cascaded pi sections: each has the coupled series
R and L of ℓ/N and half of its shunt capacitance matrix at each end; the halves of adjacent
sections add up. For the positive sequence of an open line, the receiving-end voltage is
V_s/A with A the first entry of the product of the section ABCD matrices
[[1 + ZY/2, Z], [Y(1 + ZY/4), 1 + ZY/2]]; for the distributed line A = cosh(γℓ),
γ = √(z y) [Grainger, Stevenson]. The lumped line approaches the distributed one with an
error that falls as 1/N² (measured in the tests).

### Travelling-wave lines

`bergeron_line` is the line with distributed constant parameters of [Dommel 1969]. It is
one element with no inner nodes and no state that is integrated.

**Modes.** The voltages and currents of the conductors are written in modes that do not
couple, one per conductor (three for three phases, N for a line of N conductors written
with `nodes`), v_mode = W·v and i = Wᵀ·i_mode (rows of W of length 1; power is the same in
both) [Wedepohl 1963; Dommel, EMTP Theory Book, chapter 4]. For sequence values W is the
Clarke transformation,
rows [1, 1, 1]/√3, [2, −1, −1]/√6 and [0, 1, −1]/√2: the zero-sequence mode with
(R0, L0, C0) and two line modes with (R1, L1, C1) [Clarke]. For matrices, with the
Cholesky factor L = S·Sᵀ and the eigenvalues of the symmetric matrix Sᵀ·C·S = Q·Λ·Qᵀ
(Jacobi rotations [Golub, Van Loan]), the rows of W = Qᵀ·S⁻¹ are left eigenvectors of L·C:
W·L·Wᵀ = 1 and W⁻ᵀ·C·W⁻¹ = Λ. L and C are symmetric and positive definite (validated), so
the modes are real for every line. The same steps serve N×N matrices: the Cholesky factor,
the cyclic Jacobi rotations over the pairs (p, q), p < q, in that order, and the products
run over the indices in order, so that three phases written as `nodes` give the modes of
`buses` to the bit. Modes of equal velocity are turned within their plane
so that the resistance W·R·Wᵀ is diagonal there too, which makes a balanced matrix give
the values of the Clarke transformation (tested). Between modes of different velocity the
resistance keeps mutual terms, which the model drops: validation measures the largest
|R_jk|/√(R_jj·R_kk), warns above 0.01 (W231) and refuses the line above 0.1 (E231).

**One mode.** A mode with L′, C′, R′ per km and length ℓ is a lossless line with
Z_c = √(L′/C′) and travel time τ = ℓ·√(L′·C′), cut in the middle, with R = R′·ℓ lumped in
series: R/4 at each end and R/2 in the middle [Dommel, EMTP Theory Book, chapter 4].
Eliminating the middle gives, for an end e with the other end o (currents into the line),

```
i_e(t) = (v_e(t) − E_e(t)) / z,          z = Z_c + R/4,   ρ = (Z_c − R/4)/z
E_e(t) = (1 + ρ)/2 · a_o(t − τ) + (1 − ρ)/2 · a_e(t − τ)
a(t)   = v(t) + ρ z i(t) = (1 + ρ) v(t) − ρ E(t)
```

To the circuit an end is the conductance matrix G = Wᵀ·diag(1/z)·W from its phase nodes
to gnd and the known current Wᵀ·(E/z). G does not depend on the stage coefficient, so the
line adds no factorization, and it has no entry between the two ends: parts of a circuit
that only such lines join do not couple within a time step (the element reports the
unknowns of its two ends for the solver that will use this). The check that every node
reaches gnd (E141) therefore counts every node of the line as connected to gnd and the two
ends as not connected to each other.

Against the distributed line, whose open-end ratio is A = cosh(γℓ), the lumped resistance
changes A by ρ₀²/8·(cos θ − sin θ/θ + sin²(θ/2)) with ρ₀ = R/Z_c and θ = ωτ, which is
ρ₀²·θ²/96 for a short line (1.2e-6 for 300 km at 50 Hz in the tests, 1.3e-4 for 1000 km).
Both are functions of Z·Y that agree up to the first order in R; the term is the
difference of their second-order terms. Validation warns when R exceeds Z_c (W230).

**History.** The stages of a step are solved at t + γh and t + h (2S-DIRK), t + h
(trapezoidal rule), t + h/2 and t + h (the half steps after an action), t + 0.186h, t + 0.543h
and t + h (the trapezoidal rule after a corner of a source), and the solutions
at t = 0+ and the trial solution of the diode states at their own times; each needs a_o
and a_e one travel time earlier. The element keeps a of both ends from the solution of
every stage of every step: the grid points and the stages between them. A stage reads the
samples of its own place in the step: the stage at t + c·h reads those at c of earlier
steps, never a value of another stage.

- A travel time of a whole number of steps (the quotient τ/h within 1e-9 of it) reads the
  sample of the same stage of an earlier step: no interpolation. A line between sources
  and resistors then follows the lattice diagram to rounding with either method. When an
  action took effect at the grid point read, 2S-DIRK reads the value before it at the end
  of a step and the trapezoidal rule the value after it: the solution at the end of a
  2S-DIRK step is that for an incoming wave that was still the value before the action in
  the whole step, and the stages of the next step take the jump, which is right for an
  input that is constant by pieces; the trapezoidal rule uses the grid point for the start
  of the next step too, and either value is half a step off. Against the same circuit at
  a fortieth of the step (lossless τ = 7h, a source closed onto it at a grid point, the far
  end at C, L ∥ R or L ∥ C, the rows next to a front left out): 0.04, 0.03 and 0.06 % of the
  largest value (root mean square) under 2S-DIRK, 0.72, 0.64 and 0.94 % under the
  trapezoidal rule (`crates/openkeito-core/tests/line_stability.rs`).
- Otherwise, with τ = q·h (k = ⌊q⌋ ≥ 2), a stage reads the samples of its place k − 1,
  k, k + 1 and k + 2 steps back with the weights of the cubic Lagrange polynomial through
  them at q, whose middle interval holds q. Below two steps (1 ≤ q < 2) only one and two
  steps back exist, and the reading is the straight line between them; validation warns
  (W235). The error of the cubic is that of a fourth derivative, (q − k + 1)(q − k)
  (k + 1 − q)(k + 2 − q)/24·h⁴·a⁗; a jump is spread over three readings with an overshoot
  of at most 1/16 of it on each side (the weights at q = k + ½ are −1/16, 9/16, 9/16,
  −1/16), and each further reading spreads it again.
- **What is proved and what is not.** A stage that reads only its own place sees one
  filter of the samples of that place, the same for every stage, and the gain of the cubic
  of the middle interval is at most 1 at every frequency (as for a fractional delay of a
  filter whose length is close to twice the delay [Laakso et al. 1996]). For a
  `bergeron_line` and for a lossless line (a `frequency_dependent_line` with constant Yc and
  P = 1) between passive terminations this, with A-stability of the method, keeps the run
  bounded. Reading the samples of the two stages of 2S-DIRK between each other, by a
  straight line as up to 0.24.1, is two different filters, and passive circuits grew without
  bound: a lossless line of 50 km between 10.38 mH and 22.99 nF at 51.37 µs reached 9.9e241
  in 1e5 steps, the same between 18.29 mH and 34.54 nF at 127 µs 1.8e284, and 2 km of a
  fitted line of three conductors between 0.1122 mH and 2.463 nF at 2.887 µs stopped with
  E201 (issue #161); all three stay bounded now under both methods
  (`line_stability.rs`). For a `frequency_dependent_line` whose Yc and P are rational
  functions no proof is known: it is checked by numbers only (below). After the lock under
  2S-DIRK, a `bergeron_line` (lossless or lossy, whole or divided) and a passive pole-free
  `frequency_dependent_line` between linear passive terminations with switches have an algebraic
  energy bound (next items); the pre-lock reading, nonlinear terminations, lines with poles,
  `phase_domain_line`, and the trapezoidal rule after the lock remain checked by numbers only.
- Before t = 0 the history is not stored: it is zero, or the sine of the steady state
  (below), evaluated at the time asked for. The solution at t = 0+ is the sample of t = 0.
  The two are kept apart, so a wave that starts at t = 0 arrives whole in the row of the
  first grid point at or after τ, also when τ is between grid points: a reading whose four
  steps reach t = 0 takes the two samples next to its place, between them by a straight
  line, as at an action (below).
- Every reading must lie at or before the start of the step being solved: τ ≥ h for every
  mode. Then the stage at the end of a step reads at most the grid point at its start, and
  earlier stages read before it. Validation refuses a shorter line (E230, which names the
  travel times, `pi_line` and the largest time step).
- Solutions that are not kept do not move the history: the trial solution of the diode
  states only reads it, and t = 0+ solved again replaces the sample of t = 0. `save` and
  `restore` give back the history of the start of a step.
- **Actions.** A switching action (at a grid point after its row, or at an instant within
  a split step) can make a wave jump. The ends of the lines in the part of the circuit where
  it took effect (the circuit cut at every line, found from the model whether the run
  divides it or not, so that a divided run gives the bits of the undivided one) keep a
  second sample at its time, the value just after it, marked as that end's; the other ends
  read on as before. The value just after it is on the straight line through the first two
  solutions that follow (at t + γh and t + h with 2S-DIRK), which is exact for a wave that
  jumps and is then level, and of second order for one that starts to rise from the old
  value (a source behind an inductance). A reading of a line whose four steps hold an
  action in the part of either end (or t = 0) takes, at both ends, the two samples next to
  its place by a straight line, the samples up to the time of a mark getting the first value
  and later ones the second: a front is not spread over the stage after the action, and the
  cubic does not ring on it. The four steps of such a reading are not at the same places
  (the step of an action is split at its instant, or holds the second sample), so the cubic
  through them would not be the filter whose growth is bounded either. After 8 actions in
  the parts of its two ends together a line reads in one way for good, also for a whole
  number of steps; an action in a part that holds both ends counts for each end, so a line
  whose ends are in one part (a ring, a resistance from end to end) is locked after 4. Under
  2S-DIRK a `bergeron_line`, and a `frequency_dependent_line` whose Yc and P have no poles,
  then read by the remap of the cells (below); under the trapezoidal rule a travel time that
  is not a whole number of steps reads the straight line between the same place of two
  steps, through the steps with actions too. The rest reads the old way: a whole number of
  steps under the trapezoidal rule, a `phase_domain_line`, and a `frequency_dependent_line`
  with poles, which keeps its convolution of P per stage (below), so it does not return to
  0.24.1: run so from its first travel time on, it differed from 0.24.1 by 0.7 to 1.4 % of
  the largest values on a lossless line of three conductors and 1.5 to 3.7 % on a fitted
  line of one. The rules before the lock are not proved; they come from the
  spectral radius of the one-step matrix of a lossless line between lossless one-ports (L,
  C, L and C in series or in parallel, τ/h from 2 to 20, 90 cases) and from scans (below).
  With both ends by the cubic no radius exceeds 1, and with both the old way 1 of 90 does
  (the growth of #161). With one end the old way and the other by the cubic 7 of 90 exceed
  1 (up to 1.0006 per step): an end that read the old way through the steps of the actions
  of its own part only, with a switch that carries almost nothing acting every 2 to 10
  steps, made lossless lines grow that 0.24.1 kept bounded (to 6.7e72 in 6e4 steps with
  `switching` "grid"). Both ends changing together between the two ways every k steps
  (the old way through 4 of them) exceed 1 where the old way does not in 5 of 90 at k = 10
  and 2 of 90 at k = 20 and 50, and holding the old way 40 steps longer still in 1 of 90 at
  k = 50; such lines grew in the scans too (to 5e2 in 4e5 steps). A few changes do not
  make a line grow; the lock after 8 actions keeps them few. Up to 0.36.0 a line read the
  old way after the lock, so a line that switches often grew where 0.24.1 grew (below); the
  readings after the lock now are those of the next item. Up to the previous version of
  the change that brought the cubic an end kept at most one mark per 20 steps and read the
  old way only near its own actions; now every action is marked.
- **Remap after the lock** ([ADR 0007](adr/0007-line-reads-delayed-waves-by-cell-remap-after-lock.md)).
  A cell is a step of the method: a regular step, a part of a split step or a half step of
  backward Euler, from the end of the last stage that ends one (`commit`) to the end of its
  own. A stage of the cell n reads, one travel time back, every cell j that the cell n moved
  back by τ overlaps, with the weight w_nj = |(C_n − τ) ∩ C_j| / L_n, and from the cell j
  its value of the same rank: from a cell of two stages the value x̃_i of the stage of the
  same number (below, x_i itself where C_n is as long as C_j or longer), the
  one value from a cell of one, and (1 − γ)·x_γ + γ·x_1, the weights b of the method, from
  a cell of two stages for a cell of one. The weights are not negative, the same for every
  stage, add up to 1, and weighted by the lengths of the cells that read add up to at most
  the length of the cell read.

  *Energy bound (2S-DIRK, linear passive terminations).* With γ = 1 − 1/√2 (so γ² = 2γ − ½),
  the 2S-DIRK tableau A = [[γ, 0], [1 − γ, γ]], b = (1 − γ, γ)ᵀ and the symmetric matrix
  P = [[1, γ(1 − γ)], [γ(1 − γ), γ]] satisfy det P = ¼ > 0 and ΣP = 2 − γ = 1 + 1/√2 = 1/(2γ).
  The normalized inner product M = P / ΣP = 2γ P = [[2γ, 1 − 3γ], [1 − 3γ, 4γ − 1]] is
  positive definite (det M = γ² > 0) with M·1 = b, 1ᵀ M 1 = 1, bᵀ M⁻¹ b = 1, and
  G = Aᵀ M + M A − b bᵀ = ((17 − 12√2)/2)·[[1, −1], [−1, 1]] = 2γ⁴·[[1, −1], [−1, 1]] ⪰ 0
  (unlike the standard diagonal B = diag(b), whose (1, 1) entry is −γ² < 0). For any linear
  passive termination whose parameters and switch states stay constant within a cell of
  length L, with physical stored energy V(x) = ½ xᵀ Q x (Q = Qᵀ ⪰ 0), substituting
  x₁ − x₀ = L Σ_i b_i k_i, b_j = Σ_i M_ij and x₀ = X_i − L Σ_r A_ir k_r gives the identity

  ```
  V(x₁) − V(x₀) = L Σ_{i,j} M_ij X_iᵀ Q k_j − (L²/2) Σ_{i,j} G_ij k_iᵀ Q k_j
                 = L Σ_{i,j} M_ij X_iᵀ Q k_j − L² γ⁴ (k₁ − k₂)ᵀ Q (k₁ − k₂).
  ```

  Decomposing M = Σ_r w_r u_r u_rᵀ (w_r > 0), linearity within the cell means that each
  combined stage vector (X̃_r, k̃_r, ṽ_r, ĩ_r) = Σ_i u_{r,i} (X_i, k_i, v_i, i_i) satisfies
  the same circuit equations, so Tellegen's theorem gives X̃_rᵀ Q k̃_r ≤ −Σ ṽ_rᵀ ĩ_r.
  Because the modal transform preserves power (v_phaseᵀ i_phase = v_modeᵀ i_mode) and every
  mode of a `bergeron_line` (lossless or lossy: z = Z_c + R/4, ρ = (Z_c − R/4)/z) satisfies
  −v i = (E² − a²)/(4 Z_c) − (R/4) i² ≤ (E² − a²)/(4 Z_c), summing over r yields

  ```
  V(x₁) − V(x₀) ≤ (L/4) Σ_{e,k} (‖E_{e,k}‖²_M − ‖a_{e,k}‖²_M) / Z_{c,k}
  ```

  for every step length L (and hence ‖Γ(e^{jθ})‖_P = ‖Γ(e^{jθ})‖_M ≤ 1 for every linear
  passive multi-port at every frequency, by setting x₁ = e^{jθ} x₀ on real and imaginary
  parts; originally verified on 310 000 frequency points to 1 + 3e-12 and 200 000 random
  steps to 8e-16). A backward-Euler half step satisfies the same inequality with the scalar
  norm (M = 1, G = 1) and the same V(x). Between cells, the stage-rank maps are
  non-expansive: identity on equal ranks (or its share towards the mean, below), y ↦ (y, y)ᵀ is an isometry (1ᵀ M 1 = 1), and its
  adjoint x ↦ bᵀ x = (1ᵀ M) x satisfies (bᵀ x)² ≤ ‖x‖²_M by Cauchy–Schwarz (with exact
  defect γ² (x₁ − x₂)²; bᵀ is the unique constant-preserving contraction from two stages to
  one, as (b + α(1, −1)ᵀ)ᵀ M⁻¹ (b + α(1, −1)ᵀ) = 1 + (6 + 4√2) α²). By Jensen's inequality
  on the convex weights w_nj, the column-sum bound Σ_n L_n w_nj ≤ L_j, and convexity of the
  lossy middle weights (1 ± ρ)/2 ≥ 0 (which sum to 1 for every R ≥ 0, even when the two ends
  of a divided run split their steps differently), the discrete energy

  ```
  E(t) = V(x(t)) + Σ_{lines, k} (1 / (4 Z_{c,k})) Σ_{e=0,1} Σ_j |C_j^{(e)} ∩ [t − τ_k, t]| · ‖a_{e,k,j}‖²
  ```

  (taking ‖·‖²_M on two-stage cells and the scalar square on one-stage cells) satisfies
  E(T) ≤ E(t_lock) for every T ≥ t_lock once every line is locked (including the initial
  wave history on [t_lock − τ_k, t_lock], or [−τ_k, 0] if locked from the start), and
  likewise for a passive pole-free `frequency_dependent_line` (constant Y_c > 0, |P| ≤ 1).
  Because M₁₂ = 1 − 3γ > 0 is off-diagonal, the proof requires linearity within each cell
  (switches, diodes, thyristors and controlled resistors that stay constant within a cell
  are included; nonlinear passive elements, active elements, pre-lock steps, lines with
  poles, `phase_domain_line` and the trapezoidal rule are not).

  *A cell shorter than the one it reads*
  ([ADR 0044](adr/0044-a-short-cell-reads-its-share-of-the-change-over-a-long-one.md)). With
  L_n < L_j, both of two stages, the stage i reads x̃_i = m + (L_n/L_j)·(x_i − m), where
  m = bᵀx is the mean of the two values by the weights b. A wave that rises by d over C_j then
  rises by (L_n/L_j)·d over C_n. From 0.37.0 to 0.39.2 the stage read x_i itself, and the wave jumped
  by the whole d over C_n however short it was: a diode at the end of the line that the jump
  took past zero was found to switch in every part of a step, opened, was closed again at the
  same instant, and the rest of the step was solved with the same result, 10 to 20 times down
  to the shortest part, in one step after another; and the rows held the current of a
  conducting diode after a jump that is not there, up to several times the rated current
  backwards. The bound holds for x̃ as for x: 1·bᵀ is symmetric in M (M·1 = b, so
  M·1·bᵀ = b·bᵀ), hence the orthogonal projection onto equal values, x̃ is the convex
  combination (1 − r)·1bᵀx + r·x with r = L_n/L_j in (0, 1), and ‖x̃‖²_M =
  (bᵀx)² + r²·‖x − 1bᵀx‖²_M ≤ ‖x‖²_M. The place of C_n within C_j is not used, so this
  reading too is of first order; a part of a step whose waves come from regular steps still
  holds both stages near m.

  The reading of 0.24.1 mixes the stages (the first stage reads the
  samples of the second) and is not a contraction in P, which is the growth of #161; a
  remap that read the half steps as part of a cell of two stages, or passed the first-stage
  value to a cell of one, grew in a network of lines with diodes (1.2e5 and 3.6e9 in 1e5
  steps; `line_stability.rs`). On regular steps the remap is the straight line between the
  same place of two steps; across cells of unequal lengths it is of first order. The
  history keeps, per complete step, whether it is one cell of two stages, and reads those
  from the values kept at the places of the regular stages, to the bit as from the samples.
  A `frequency_dependent_line` with poles is left out: with P convolved per stage over the
  parts of a split step the remap grew in three fitted lines that the old way kept bounded.
  The trapezoidal rule is left out of the remap too (its storage holds the derivative of the
  step before, and the remap grew in 4 of its runs); its straight line of the same place
  grew in none of the scans but has no proof. The cost is accuracy: the root mean square
  error of a PWM load (3-phase RL switched every k steps, h = 1 µs) on a three-conductor
  `bergeron_line`, against a twentieth of the step, is 11.68, 13.35, 9.03, 6.71 and 5.22 % in
  0.36.0 and 17.31, 21.60, 17.11, 10.53 and 6.92 % now at k = 1, 2, 5, 20 and 100 (+32 to
  +89 % for k = 5 to 100; 17.73, 20.81, 17.40, 10.59 and 6.92 % from 0.37.0 to 0.39.2); `pwm_inverters_8_divided` changes (the other examples do not, to
  the bit), and in a divided run whose parts take their own actions the remap follows the
  parts' own split steps (`partition.rs`).
- In a step that is split at switching instants the stages lie at the times of the parts;
  the element is told where each part lies in the step and keeps their solutions as
  samples like any others. A reading of a place within such a step takes the sample at
  that place, or the straight line between the two samples next to it, and the stages of
  the step read each on its own (the history terms of a regular step are computed
  together, when the step before it ends).
- **Scans.** Passive circuits of lines between inductances and capacitances, 1e5 steps,
  counted as growing when the largest value of the last 2 of 20 windows exceeds 3 times
  that of the windows 4 to 8 (beats of an undamped circuit stay below that), or failing.
  Growing under 2S-DIRK in 0.24.1 and now: one lossless line between L and C at random
  (τ/h from 1 to 40, L and C from 1e-2 to 1e3 of Zc·h and h/Zc) 63 and 0 of 2000; fitted
  lines of three conductors of 2, 20 and 50 km between L and C at random 2 and 0 of 450;
  steps of 1 to 50 µs, L of 1 to 200 mH and C of 1 nF to 10 µF on five fitted lines 17
  and 0 of 440; random lossless and lossy lines of three conductors (rational P) 10 and 0
  of 300; travel times within 0.05 of a whole number of steps on the fitted lines 0 and 0
  of 500 (the largest ratio now 2.31, a beat of a large L and C); a resistance at one far
  end switched within the steps every 1, 2, 5 or 14 steps (`switching` "interpolated",
  4e4 steps) 18 and 5 of 480 on random lines and 0 and 0 of 480 on the fitted ones; two
  ends switched 6 and 0 of 480; a line with a resistance in parallel and one end switched
  5 and 5 of 480 (lines that switch often read as in 0.24.1). Under the trapezoidal rule
  none grew in 0.24.1 or now. W223 was given in none of these runs. (The counts "now" of
  these first scans are of 0.36.0, before the remap after the lock; they were not run
  again.) A second set of
  circuits, made independently to check this change (one and three conductors of
  `bergeron_line`, lossless and all-pass `frequency_dependent_line`, 40 fitted lines,
  networks of lines with diodes and arresters solved whole and divided, switches in series
  and at the ends acting every 1 to 21 steps): of 19 820 runs 144 grew in 0.24.1, 53 in
  0.36.0 and 15 now. Run four times longer, 39 of the 53 of 0.36.0 still grow (lines that
  switch often and read as in 0.24.1 after the lock) and 1 of the 15 now: a fitted line with
  poles switched every step, which grows in 0.24.1 too; of the other 14, 9 are networks with
  diodes whose slow transient reaches the end of the window in every version, 3 are level
  and 2 are level at 1e-16 (rounding; the 2 that 0.24.1 keeps below 3). Two runs of 0.36.0
  that 0.24.1 kept bounded (lossless `frequency_dependent_line`, switched every step or
  every 2 steps, to 1.6e13 and 1.3e4 at 16 times the length) are bounded now. Of the 53 of
  0.36.0 two 0.24.1 kept below 3: one is level at 1e-16 (rounding), and one (three
  conductors, a switch in series every 2 steps) grows in 0.24.1 as well when run four times
  longer (to 5.6e3; in 0.36.0 to 1.2e10). With a switch of 1e9 / 1e10 ohm at one or both
  ends acting every 2 to 20 steps (2 700 runs) 32 grew in 0.24.1, 25 in 0.36.0 and none
  now. Under the trapezoidal rule, with a line end switched within every step or every 5 or
  20 steps (1 080 runs of the second set), 26 grew in 0.24.1, 10 in 0.36.0 (switched every
  step, with the same values as in 0.24.1, up to 3.7e57) and none now. No run of these
  scans that 0.24.1 kept bounded grows now. A rerun of the second set by those who made it
  (15 920 runs) counted 135 in 0.24.1 and 45 in 0.36.0 (not run again with the remap). A
  later count with an end switched within every
  step only (#169; a `bergeron_line` of one and of three conductors and a
  `frequency_dependent_line` of three, weakly damped, switched at one end, at both ends, by
  a resistance and a switch from end to end, and in series with the source, 90 circuits
  each: 1 080 runs of 4e4 steps under the trapezoidal rule, in 0.24.2 and 0.36.0) found 29
  growing, the same 29 with the same ratios in both versions: W223 was given in 20 (ratios
  1.2e6 to 3.7e57), 7 completed without it (all on the `frequency_dependent_line`: ratios
  5.98, 6.15, 10.7, 460, 948, 2 340 and 9.5e8) and 2 failed (2e181). This count and the
  26 and 10 above differ in their circuits (every step against every 1, 5 or 20 steps)
  and in the versions they compare (0.24.2 and 0.36.0 against 0.24.1 and the head of the
  change that brought the cubic); they have not been reconciled, and that count was not run
  again with the remap. The circuits of the scans that grew in 0.24.1, or with
  the forms tried before (the quadratic per stage, the cubic through actions, an end apart
  from the other near actions), are in `line_stability.rs`. The cubic reading is what stops
  the growth of #161: with the convolution of P per stage taken out (back to straight lines
  from one solution to the next) none of the first scans grew either.
- **Limit.** After the lock a `frequency_dependent_line` with poles in Yc or P and a
  `phase_domain_line` read as in 0.24.1, so such a line whose end switches within every
  step can grow as it did in 0.24.1 (1 of the 19 820 runs above still grows when run four
  times longer: a fitted line, switched every step, that grows in 0.24.1 too), and W223 does
  not always report it. The algebraic energy bound of the remap under 2S-DIRK covers linear
  passive terminations (with switches constant within each cell) joined by `bergeron_line`s
  or passive pole-free `frequency_dependent_line`s after every line is locked; nonlinear
  terminations, the pre-lock interval, lines with poles, `phase_domain_line`, and the
  straight-line reading of the trapezoidal rule after the lock have no proof. A
  `bergeron_line` that switches often is less accurate than up to 0.36.0 (above). Where a
  line end switches within every step (PWM at a line end, a switch in series with a line),
  run the model again with another `time_step_s` and with the other `method` and compare,
  and check that the largest values of the output do not keep rising towards the end of the
  run.

**Phasors.** With a(t − τ) → e^{−jωτ}·A the same equations give, per mode with
p = e^{−jωτ}, the admittance (1 − p)/((1 + pρ)·z) to equal voltages at both ends and
(1 + pρ)/((1 − pρ²)·z) to opposite ones; half their sum and half their difference are the
entries of the two-port, which is that of the cascade R/4, half line, R/2, half line, R/4
(to rounding in the tests) and j·tan and −j·cot of θ/2 without losses. The steady-state
initialization and the frequency scan use it. A lossless line is singular where
1 + p = 0 or 1 − p = 0. For a run that starts from the steady state the element keeps the
phasors of a, and the history before t = 0 is √2·Re(A·e^{jωt}); the solution at t = 0+,
whose sources are 1e-6 of a step late, is taken back to t = 0 along that sine. With a
whole number of steps and no other states, the run then stays on the steady state to
rounding (2e-14 in the test); otherwise it departs by the error of the reading above (and
of the first readings, which reach t = 0) and the error of the method in the rest of the
circuit.

### Artificial one-step lines

Format `"0.24"` ([ADR 0010](adr/0010-artificial-one-step-line-for-explicit-decoupling.md)) lets a
model mark a series `inductor` or `coupled_rl` with `"artificial_line": true` so that it
decouples the two ends across a time step without requiring a physical travelling-wave line
[Dommel 1969; Dommel, EMTP Theory Book, chapter 4; Falcão et al. 1993; Marti and Linares 1994].
The solver never inserts artificial lines automatically.

**Single-phase formulation and frequency error.** Replacing a lossless series inductance L > 0
by a travelling-wave line of fixed one-step travel time τ = h (`time_step_s`) gives
characteristic impedance and added total shunt capacitance

```
τ = h,     Z_c = L / h,     C = τ / Z_c = h² / L
```

For angular frequency ω = 2πf, the exact two-port ABCD matrix has series equivalent-π impedance
Z_series(ω) = j Z_c sin(ωh) ≈ jωL (1 − (ωh)²/6), shunt admittance at each end
Y_shunt(ω) = j (1/Z_c) tan(ωh/2) ≈ jω(C/2) = jω h²/(2L), and short-circuit input impedance
(far end grounded)

```
Z_sc(ω) = j Z_c tan(ωh) = jωL · tan(ωh) / (ωh)
ε_sc(ω) = (Z_sc(ω) − jωL) / (jωL) = tan(ωh) / (ωh) − 1 = (ωh)²/3 + 2(ωh)⁴/15 + O((ωh)⁶)
```

- For f ≤ 1 / (50h) (ωh ≤ π/25), the short-circuit impedance relative error stays at most
  0.530 % (≤ 1 %); at 50 Hz it is 3.29e-6 for h = 10 µs and 1.32e-5 for h = 20 µs. Doubling the
  delay to τ = 2h would quadruple both C and ε_sc (2.16 % at f = 1/(50h)), so the delay is
  fixed at one step.
- The added shunt capacitance introduces a branch LC self-resonance at
  f_self = 1 / (2π√(LC)) = 1 / (2πh) and a first quarter-wave pole of Z_sc at
  f_{λ/4} = 1 / (4h) (for h = 10 µs: 15.92 kHz and 25.0 kHz). When the half-end capacitance
  C/2 = h²/(2L) faces a larger neighbouring network inductance L_ext ≫ L, their parallel
  resonance drops to approximately f_res ≈ (1/(2πh))√(2L/L_ext).

**Multiphase congruence simultaneous diagonalization.** For an N-conductor `coupled_rl` with
symmetric positive-definite L ≻ 0 and symmetric positive-semidefinite R ⪰ 0, choosing the
artificial phase capacitance matrix C_phase = h² L⁻¹ makes L·C_phase = h² I_N, so every mode
shares the exact degenerate travel time τ = h. Using that degeneracy to diagonalize L and R
simultaneously by congruence [Golub, Van Loan]:

```
L = S·Sᵀ  (Cholesky),     A = S⁻¹·R·S⁻ᵀ = Q·Λ·Qᵀ  (Jacobi),     W̃ = Qᵀ·S⁻¹
W_k = W̃_k / ‖W̃_k‖₂,     L_k = 1 / ‖W̃_k‖₂²,     R_k = λ_k L_k,     Z_{c,k} = L_k / h,     C_k = h² / L_k
```

This satisfies W·L·Wᵀ = diag(L_k), W·R·Wᵀ = diag(R_k), and Wᵀ·diag(C_k)·W = h² L⁻¹ = C_phase
to rounding (off-diagonal residuals ~ 2e-16 in tests), so modal resistance coupling is
identically zero and neither W231 nor E231 occurs. Sequence parameters (`"type": "sequence"`)
reduce directly to the Clarke transformation [Clarke] with mode 0 = (R0, L0) and modes 1, 2 =
(R1, L1). Tiny negative Jacobi eigenvalues within the matrix tolerance of positive
semidefiniteness are clamped to zero; genuinely indefinite R matrices are rejected.

**Loss placement and energy boundedness.** Each mode is expanded directly into the existing
`BergeronLine<M>` element with R/4 − R/2 − R/4 lumped series resistance [Dommel, EMTP Theory
Book, chapter 4], adding no internal nodes and keeping the branch output columns (`I(<name>)`
or `I(<name>.a)` at the sending end; the receiving-end current differs by the charging current
O((h²/L)·dv/dt)). Compared with splitting resistance equally at the two ends (R/2 − 0 − R/2),
the Bergeron placement reduces the low-frequency equivalent-π series error by 25 %
(+(3/16)(R/Z_c)² vs +(1/4)(R/Z_c)² in effective inductance) and inherits the 2S-DIRK discrete
energy-boundedness proof of [ADR 0007](adr/0007-line-reads-delayed-waves-by-cell-remap-after-lock.md)
for all R ≥ 0 between linear passive terminations with switches. When R_k > Z_{c,k} = L_k / h
(time constant L_k / R_k < h), validation emits W230.

**Relation to `plain_step` and `step_parts`, and limits of use.** Because every mode has
τ = h (`Delay::Whole(1)`), the second stage of a step reads the start of the same step where
the opposite end may hold a post-action sample. The line therefore cannot be solved apart during
switching steps: `solver.switching_by_parts` is `false` with
`solver.switching_whole_reason` `"a travel time of one step"`, disabling per-part switching
(`step_parts`) and windowed multi-step chunks (`step_chunk`). Quiet steps with no scheduled
actions and no active zero-crossing watch (`locate == false`) still execute in parallel across
parts through `plain_step`, which accelerates synchronous-machine and fault-dominated AC
networks where >95 % of steps are quiet. Conversely, artificial lines are unsuitable in the
following cases:

- **Continuous-switching circuits (PWM converters, diodes, thyristors):** every step watches
  zero crossings or gate edges, so disabling `switching_by_parts` and windowed chunks forces the
  entire circuit onto serial whole-circuit stepping and makes multi-thread runs much slower
  ([performance.md](performance.md#artificial-one-step-lines-and-explicit-decoupling)).
- **Large time steps h or small branch inductances L:** C = h² / L grows quadratically with h
  and inversely with L, lowering f_self, f_{λ/4}, and the resonance with neighbouring
  inductances.
- **Direct cut at a bolted (zero-resistance) fault bus:** placing an artificial line terminal
  directly on a zero-resistance fault introduces high-frequency reflections and current-zero
  timing shifts during the fault.
- **Short physical lines with significant shunt capacitance (`pi_line`):** adding C = h² / L on
  top of physical shunt capacitance double-counts capacitance; `artificial_line` is therefore
  restricted to series `inductor` and `coupled_rl` branches (not `pi_line`).
- **Unsupported combinations:** shunt branches (one end all `"gnd"`), `coupled_rl` with
  `impedance_changes`, `inductor` with non-zero `initial_current_a`, and
  `"initialization": "zero_state"` are rejected (E350); artificial lines on the dc part of
  `"initialization": "steady_state"` are rejected (E184).

### Frequency-dependent lines

`frequency_dependent_line` (format `"0.15"`) is the line of [J. Marti 1982] in the form of
[Gustavsen, Semlyen 1998a]: travelling waves in the modes of one constant real
transformation, each mode with its characteristic admittance and its propagation function
as rational functions of s fitted beforehand.

**Modes.** v_mode = W·v and i = Wᵀ·i_mode as for the `bergeron_line`, with W the same at every
frequency. `openkeito.line_constants.fit_line` takes the W of L·C at a reference frequency
(L = Im Z/ω, C = Im Y/ω there; by default 10 kHz), so that without losses the modes are those
of a `bergeron_line`. The impedance and admittance of mode k are the diagonals
Z_k = (W·Z·Wᵀ)_kk and Y_k = (W⁻ᵀ·Y·W⁻¹)_kk; what is off the diagonal is dropped, and the fit
records its largest size relative to the diagonals over the band (`transform_error`). Then

```
Yc(s) = sqrt(Y_k / Z_k)            A(s) = exp(-sqrt(Z_k Y_k) l) = exp(-s tau) P(s)
```

with Yc and P = A·e^{sτ} fitted as d + Σ r/(s − p) (P with d = 0 when it has poles) by vector
fitting [Gustavsen, Semlyen 1999]; τ is the delay, not below ℓ/c, that leaves P closest to a
rational function over the band, between the points of the table too
([Python](python.md#frequency-dependent-line), ADR 0021). Where the table is not smooth in a part
of the band and Yc misses the tolerance there with any number of poles, the number is chosen by
the error where the table is smooth (ADR 0047); that of P is not.

**Time domain.** With currents into the line, at end k of a mode whose other end is m,

```
i_k(t) = (yc * v_k)(t) − g_m(t − τ)
f_m(t) = (yc * v_m)(t) + i_m(t)          the wave that enters at m
g_m    = p * f_m                         that wave on its way to k
```

where * is the convolution with the inverse transforms of Yc and P. Without losses (Yc = 1/Z_c,
P = 1) this is the `bergeron_line` without resistance: f = a/Z_c.

- **Yc** is a sum of states x′ = p x + v of the mode voltage v, i = d·v + Σ Re(r·x) (a pair
  counts twice), solved with the stage formula of the method like the states of an RC
  network: at a stage with coefficient α the end is the conductance d + Σ r/(α − p),
  which depends on α only, and a known current from the states at the start of the step
  (and the derivative of the stage before). J. Marti realized his characteristic impedance
  as an RC network in the same way. 2S-DIRK damps a pole with |p|·h ≫ 1 as it damps any
  stiff state; the trapezoidal rule leaves it oscillating from step to step after a jump
  (its factor (α + p)/(α − p) tends to −1), which validation reports (W234).
- **P** is applied by recursive convolution [Semlyen, Dabuleanu 1975], with the states
  of every stage kept apart: the stage at t + c·h moves its own states z′ = q z + f from the
  same place of the step before, over one step h, as the delay reads its own place. f is
  the straight line between the values of that stage one step apart, and the states move
  exactly over the step: z(h) = e^{qh}·z(0) + a₀·f(0) + a₁·f(h). Where the stage has no
  value one step back (the start, a split step, an action at that end, below) the states
  are integrated from the last solution by a straight line, as up to 0.24.1. For every
  stage this is the exact convolution of P with f drawn as a broken line through the
  values of that stage, a triangle of one step on each side of every value: the
  convolution passes f with P_d(θ) = Σₖ P(j(θ + 2πk)/h)·Λ(θ + 2πk), Λ the transform of
  the triangle, which is at least 0 with the sum over k equal to 1, so |P_d| is at most
  sup|P(jω)| for P as a whole, whatever the signs of its residues. That holds for any
  fit with |P| ≤ 1, the condition W233 checks. The quadratic through the values of the
  last three steps, tried in its place, has a negative weight (about −h/12) and no such
  bound: with an all-pass P = (a − s)/(a + s) (|P| = 1) it reached |P_d| = 1.15 at
  a·h ≈ 0.5 to 1.7 and grew between inductors under both methods (`fd_line.rs` unit tests
  check |P_d| ≤ 1 of the straight line for such P; `line_stability.rs` runs those circuits).
  g = d·f + Σ Re(c·z) is computed at every stage.
- **Delay.** g of both ends is kept and read one travel time later exactly as `a` of a
  `bergeron_line` (every stage its own place, the cubic through four steps, τ ≥ h, E230,
  W235 below two steps, the steady state before t = 0, the marks of actions, the parts of a
  split step). The element of the history is a `bergeron_line` without resistance and with
  ρ = 1, which hands each end what the other recorded.
- **Switching actions.** f can jump at an action. At an end that keeps a mark of it (as a
  `bergeron_line` does, at every action of its part) the states of every stage are integrated
  from the solutions as up to 0.24.1: until the second solution after the action, the
  first one stands for the interval from the action on; with the second one, the value of f
  just after the action is taken on the straight line through the two (as a `bergeron_line`
  takes `a`), and the interval is integrated again from it. The stages then keep their
  own states again from the steps after it. g does not jump (`fit_line` gives P
  no constant when it has poles; a constant written by hand makes g jump by d·Δf, which
  d·f includes): g just after the action is d·f + Σ Re(r·z) with that f and
  the states z of P at the action, and the delays keep it and g of the first solution as
  they are. Taking g back along a straight line instead would miss the bend that the fast
  poles of P give it right after the action (at the arrival of the front, 9.5e-3 of the
  source voltage at h = 1 µs in the test below, 1.6e-2 with the trapezoidal rule). A step behind an inductance (f continuous) and a switch that closes into the line
  (f jumps) are both of second order.
- **Elements.** The line is three elements: each end (Yc from its nodes to gnd, in the part
  of the circuit of its nodes) and the link between them, which injects Wᵀ·g(t − τ) and
  solves the states of Yc of both ends again to know f (same operations, same values). The
  link has no matrix entry, and its currents at every stage of a step follow from the
  solutions up to its start, so the circuit is divided at the line as at a `bergeron_line`
  ([Parts](#parts-of-a-circuit-that-are-solved-on-their-own)); the link also gives the
  currents of the columns.

**Phasors.** With A = e^{−jωτ}·P(jω), the two-port of a mode is
Y_11 = Yc·(1 + A²)/(1 − A²) and Y_12 = −2·Yc·A/(1 − A²); the steady-state initialization
and the frequency scan use it (singular where A² = 1, a lossless resonance). A run from the
steady state starts with every state of Yc and P at its value of the steady state
(x(0) = (√2/2)·(V/(jω − p) + V*/(−jω − p))) and the history of g before t = 0 as
√2·Re(G·e^{jωt}).

**Accuracy.** (`crates/openkeito-core/tests/fd_line.rs`, `python/tests/test_fd_line.py`.)
Without losses the line gives the rows of the `bergeron_line` without resistance to 2e-14
(1, 3 and 4 conductors, both methods, with and without the steady state, travel times of
whole and of broken numbers of steps, a switch closing within a step, divided into
parts). A line of one conductor with Yc of two real poles and a pair and P of a real pole
and a pair, energized by a pulse behind 300 ohm with 1 kohm at the far end, follows the
solution of the same functions in the frequency domain (a Fourier series of period 4 ms up
to 40 MHz, compared at every row). With τ a whole number of steps the fronts (of the step
at t = 0 and of the switching action at 200 µs) arrive at a row, where the taper of the
reference rounds the corner (4.3e-4 of the source voltage at every step); at the other rows
the difference is 1.1e-4, 2.8e-5 and 7.1e-6 at h = 1, 0.5 and 0.25 µs (2S-DIRK; 1.6e-4,
4.1e-5 and 1.0e-5 with the trapezoidal rule). Up to 0.24.1, whose stages integrated P from
one solution to the next by straight lines, it was 5.7e-5, 1.4e-5 and 3.6e-6 under
2S-DIRK (the same under the trapezoidal rule, whose only stage is the grid point): the
straight line of every stage over a whole step reaches across the arrival of a front,
which is no action at the end that receives it and has no mark there.
With τ = 50.3 steps it is 4.0e-3, 5.4e-4 and 2.3e-4 (6.6e-3, 2.1e-3 and 3.5e-4), largest
next to the fronts, as up to 0.24.1. A switch that closes at 20.37 µs, within a step of
1 µs, gives 2.3e-4 (2.8e-4) off the front (6.1e-5 under 2S-DIRK up to 0.24.1). The steady
state is the two-port of the fitted functions to 1e-12, and a run from it stays within
9.9e-9 (the far end, with either method). Fitted lines
of 50 km energized at one conductor behind 100 ohm and 2 mH (`test_fd_line.py`) follow the
modal solution in the frequency domain (the same constant W, the exact Yc and A, no fit)
within 1 ms after the arrival to 1.2e-3 of the source voltage for one conductor and
5.0e-3 to 6.7e-3 for three phases with and without a ground wire at h = 1 µs; the largest
differences are at the fronts and fall with the step (3 phases: 5.5e-3, 2.1e-3, 1.2e-3 and
3.7e-4 at 1, 0.5, 0.25 and 0.1 µs). With the fits up to 0.39, whose delays could lie below ℓ/c,
the four were 5.7e-3, 3.8e-3, 8.7e-4 and 6.6e-4. What the constant transformation leaves out is measured
against the exact solution in the phase domain (the modes of Z·Y at every frequency): 3.4 %
of the source voltage for the untransposed three phases (`transform_error` 0.049), the same
with the ground wire eliminated (0.048), and 12.6 % with the ground wire kept as a fourth
conductor (`transform_error` 0.58). A model in the phase domain [Morched, Gustavsen, Tartibi
1999] removes it ([below](#phase-domain-lines)).

**Steep fronts.** The delay is read by the cubic through four steps, as for a
`bergeron_line`: when τ is not a whole number of steps, a reading is off by the error of the
cubic, which grows with the fourth derivative of g and rings by up to 1/16 of a jump. g
changes fastest at a front, where the fast poles of P shape it, so the step has to resolve
the front: its rise time should span several steps.
The 2 mH of the source above make the front rise in about 4 µs. A step behind the 100 ohm
alone, whose front at the far end rises in well below a microsecond, differs from the modal
solution at the first arrival by 21 % of the source voltage for the untransposed three
phases at h = 1 µs and 5.4 % at 0.25 µs (1.0e-2 for one conductor at 1 µs; the taper of the
reference, up to 5 MHz, rounds such a front too).

### Phase-domain lines

`phase_domain_line` (format `"0.18"`) is the universal line model of [Morched, Gustavsen,
Tartibi 1999] in the form of [Gustavsen, Nordstrom 2008]: travelling waves in the quantities of
the conductors, with no transformation, so the modes may change with the frequency.

**Functions.** Yc(s) = Z⁻¹·sqrt(Z·Y) per unit length and the propagation function of the
current waves H(s) = exp(−sqrt(Y·Z)·l), which is the transpose of that of the voltage waves
exp(−sqrt(Z·Y)·l) of [Gustavsen, Nordstrom 2008] (H·Yc = Yc·Hᵀ). Yc is fitted as
D + Σ R/(s − p) with symmetric N×N residue matrices and common poles; H as a sum of groups
H(s) = Σ_g P_g(s)·e^{−sτ_g}, each P_g with its own common poles and N×N residue matrices (and,
optionally, a constant). The fit is not part of this component; the model gives the
functions, and `openkeito.line_constants.fit_phase_domain_line` fits them to the line
constants ([python.md](python.md#line-in-the-phase-domain): the groups, the passivity
correction [Gustavsen 2008; Deschrijver, Gustavsen, Dhaene 2009] and the rule that
chooses the number of poles).

**Time domain.** With currents into the line, at end k whose other end is m,

```
i_k(t) = (yc * v_k)(t) + (yp * v_k)(t) − Σ_g g_{m,g}(t − τ_g)
f_m(t) = (yc * v_m)(t) + i_m(t) − (yp * v_m)(t)      the wave that enters at m
g_{m,g} = p_g * f_m                                  that wave in group g on its way to k
```

Yp is the passivity correction, a shunt admittance at each end: it adds to the conductance
and the currents of the end and not to f, so the delays carry the waves of the fitted Yc.
Everything else is the [frequency-dependent line](#frequency-dependent-lines) with vectors in
place of the numbers of a mode:

- **Yc and Yp** are states x′ = p x + v per pole and conductor (v the voltages of the
  conductors), i = D·v + Σ Re(R·x), solved with the stage formula of the method: at a stage
  with coefficient α the end is the conductance matrix D + Σ Re(R/(α − p)) (with that of Yp),
  which validation requires to be positive definite (E234), and a known current from the
  states at the start of the step.
- **P_g** is applied by recursive convolution per stage, as P of the frequency-dependent
  line: states z′ = q z + f per pole and conductor, f the straight line between the values
  of the same stage one step apart, g = C_g·f + Σ Re(R·z). The bound that the straight line
  gives (the convolution passes f with a weight of at least 0 and sum 1 over the aliases)
  holds per pole and per entry; for the matrix there is no such bound in general, and the
  stability is a matter of the passivity of the fit (W237) and of the measurements below.
- **Delays.** Every group has its own history of g of both ends, one channel per
  conductor, read as `a` of a `bergeron_line` (the cubic through four steps at the same
  place, the marks of actions, the same reading at both ends, the steady state before t = 0,
  the parts of a split step). The histories of all groups take the same actions.
- **Switching actions** are handled as for the frequency-dependent line, group by group:
  the value of f just after the action comes from the two solutions after it, the states of
  every P_g are integrated again from it, and g just after the action is C_g·f + Σ Re(R·z)
  with the states at the action.
- **Elements.** Each end (Yc and Yp from its nodes to gnd, in the part of its nodes) and a
  link that injects Σ_g g(t − τ_g) of the other end and solves the states of Yc and Yp of
  both ends again to know f and the currents of the columns. The link has no matrix entry,
  so the circuit is divided at the line; as for the frequency-dependent line, the steps with
  an action are solved over the whole circuit.

**Phasors.** With H = Σ_g P_g(jω)·e^{−jωτ_g}, an end takes own·V_k + transfer·V_m with
own = (I − H²)⁻¹(I + H²)·Yc + Yp and transfer = −2(I − H²)⁻¹·H·Yc (singular where I − H² is,
a lossless resonance). The halves of this two-port, (I + H)⁻¹(I − H)·Yc + Yp and
(I − H)⁻¹(I + H)·Yc + Yp, are those whose Hermitian parts validation checks (W237). A run
from the steady state starts with every state at its value of the steady state and the
history of every group before t = 0 as √2·Re(G_g·e^{jωt}).

**Accuracy.** (`crates/openkeito-core/tests/pd_line.rs`.) Without losses, the modes of a
`bergeron_line` without resistance written as matrices (one group per mode, P_g the
projector of the mode) give the rows of that line to 2.1e-14 (1, 3 and 4 conductors, both
methods, with and without the steady state, whole and broken numbers of steps, a switch
closing within a step). The modes of a frequency-dependent line written as matrices (two
conductors, a transformation that is not orthogonal, so P_g is not symmetric) give the rows
of that line to 1.6e-14 and its steady state to 1e-12. Two conductors whose P_g no constant
transformation makes diagonal (two groups, residue matrices that are not symmetric and do not
commute, a constant term) follow the frequency-domain solution of the same functions with
2.0e-3, 6.9e-4 and 1.4e-4 of the source voltage at h = 1, 0.5 and 0.25 µs off the fronts
(2S-DIRK; 3.4e-3, 1.3e-3 and 2.3e-4 with the trapezoidal rule), and stay within 1e-8 of the
steady state. Against the exact solution of the line constants (numerical Laplace
inversion, cT = 16, with the fits of a prototype of the line, rms in % of the largest value of
each column, both ends; the condition set in advance for each):

| Circuit | Method, step | rms % (condition) |
|---|---|---|
| 6 conductors (two circuits), 200 km, 1 V behind 300 Ω on one, the rest open | 2S-DIRK 0.2 µs / 10 µs | 0.030 (0.2) / 0.608 (1) |
| the same, three phases energized through 1 Ω and 50 mH, 40 ms | 2S-DIRK 2 µs / 10 µs | 0.059 (0.2) / 0.267 (0.5) |
| 3 conductors, 50 km, the step | 2S-DIRK 0.2 µs / 1 µs | 0.171 (0.5) / 0.700 (1.5) |
| 6 and 3 conductors, 2 km, the step | 2S-DIRK 0.1 µs | 0.475 / 0.631 (1) |
| 6 conductors, 20 km, the step | 2S-DIRK 0.1 µs | 0.274 |
| 3 conductors, 2 km, three phases energized | 2S-DIRK 0.5 µs | 0.248 (1) |
| 6 conductors, 200 km, the step | trapezoidal 0.2 µs | 0.459 (1.5) |
| 3 conductors, 50 km, the step | trapezoidal 0.2 µs / 1 µs | 0.209 (0.5) / 1.441 (2.5) |
| three phases energized, 6 conductors 200 km and 3 conductors 50 km | trapezoidal 10 µs | 0.284 and 0.287 (0.5) |
| a fault of one phase at the far end through 0.1 Ω (6 conductors, 20 km, circuit 2 floating, sources 0.5 Ω and 40 mH, 500 Ω at the far end, from the steady state, at a zero of the voltage, 100 ms) | 2S-DIRK 5 µs | 0.168 (0.5; floating circuit), fault current 0.003 |
| the step closed at (3 + θ)·h, θ = 0.1 … 0.9, mean (largest) | 2S-DIRK: 6 cond. 10 µs, 1 µs; 3 cond. 1 µs | 0.804 (3.892) (2); 0.157 (0.295) (0.5); 0.696 (0.755) (1.5) |

**Limit: a floating circuit after a fault at the peak of the voltage.** The same fault at the
peak of the voltage of the phase (sources 1 Ω and 20 mH, 60 ms) leaves on the floating circuit
of the 20 km line at 5 µs an error of 1.31 % (rms of the largest column, measured separately):
a direct part of −1.3e-3 to −1.8e-3 of the voltage of the circuit in service enters with the
first fronts and stays. It is a property of the method and not of this implementation: the
fitted functions themselves give 1.314 % against their own exact solution (their error at
50 Hz is below 0.02 %), and the time stepping of the prototype gives 1.333 % (the convolution
per stage) and 1.383 % (P over the whole step). At 1 µs it is 0.21 %. The induced voltage of a
floating circuit after a fault can be off by more than 1 %, depending on the phase of the
fault and on τ/h; take a smaller step where it matters.

**Stability.** A frequency-dependent Yc is outside the proof that the same-place reading and
the straight line per stage cannot amplify (see the [lines](#travelling-wave-lines)); the
stability is measured. A fit of the prototype under its rule of that time (6 conductors,
2.9 km, groups of 10.67 and 9.585 µs) between 0.55 mH and 22.3 nF at h = 2.398 µs, with every
P_g convolved over the whole step from the last solution, reached values that are not finite
under 2S-DIRK (E201); with the convolution per stage it stays bounded under both methods
(`line_stability.rs`), and so do 300 circuits around it in which the convolution over the
whole step grew in 30. In the divergence sets of the prototype (its fits of 2 to 200 km between L and C: 450, 440 and 9 circuits, 1e5 steps, both methods, 1,798 runs) none grows by more than 3 (the criterion of [the lines](#travelling-wave-lines)); none does with the convolution over the whole step either, so these sets do not tell the two forms apart.

**Cost.** Per stage and end, the line takes the conductance of Yc and Yp (kept for each coefficient of a stage), the known currents of their states, the states of every P_g and g = C_g·f + Σ Re(R·z) (an N×N product per pole), and the link solves the states of Yc and Yp of both ends again. A 6-conductor line of 200 km (Yc of 18 poles, 4 groups of 10 poles, a correction of 2 poles) takes 9.2 µs per step under 2S-DIRK and 4.6 µs under the trapezoidal rule (11.1 and 6.6 µs with its 12 currents as outputs: a column computes its row of the end alone, and what the end receives once per stage), against 0.60 and 0.32 µs with a `bergeron_line` of 6 conductors in the same circuit ([performance](performance.md#phase-domain-line-issue-117)).

### Transformers

A single-phase unit is the T equivalent circuit: an ideal transformer with turns ratio
n = V_0/V_1 (rated winding voltages), half of the leakage impedance in series with each
winding, and the magnetizing branch (R_m ∥ L_m) across the ideal transformer on the side of
winding 0. On the base Z_b = V²/S of each winding:

| Quantity | Value (per unit) |
|---|---|
| Leakage, each half | (u_r + j·√(u_k² − u_r²))/2 |
| Magnetizing admittance | y_m = i_0, g_m = P_fe/S, b_m = √(y_m² − g_m²) |

u_k, u_r and i_0 are `impedance_percent`, `resistance_percent` and
`no_load_current_percent` divided by 100. The ideal transformer is written with its winding
current i as an extra unknown:

```
V(p1) − V(q1) − n (V(p2) − V(q2)) = 0
current i into p1 and out of q1, −n i into p2 and out of q2
```

A coupled-inductor matrix of the windings is not used: with a small magnetizing current it
is nearly singular, and without one it does not exist.

A single-phase `transformer` of N = 3 to 8 windings (format `"0.22"`) is written with the
short-circuit impedance z_ij of every pair of windings, per unit of the rated power (each pair
scaled from its `base_power_mva`). The leakage is the (N − 1)×(N − 1) matrix of the windings
1 to N − 1 referred to winding 0 [Dommel, EMTP Theory Book, chapter on transformers]:

```
Z[k][k] = z_0k,   Z[j][k] = (z_0j + z_0k − z_jk) / 2        (j, k = 1 … N − 1)
```

built for the resistances and the reactances separately by one function of the model
(`Transformer::leakage_matrices`), which the validation and the solver both use. In per
unit, v_k − v_0 = Σ_j Z[k][j]·i_j and i_0 = −Σ_k i_k (no magnetizing current), so the terminal
admittance is Aᵀ Z⁻¹ A with A = [−1 | I], and a short-circuit test of the pair (i, j) (winding
i driven, j short-circuited, the others open) gives Z[i][i] + Z[j][j] − 2 Z[i][j] = z_ij
back (Z[0][·] = 0). The circuit is built from the elements of the solver:

```
winding 0:  hp ──┬── magnetizing branch (R_m ∥ L_m, or the nonlinear inductor) ── hn
                 └── ideal transformer k: (hp, hn) : (x_k, ln_k), ratio V_0/V_k     (k = 1 … N − 1)
winding k:  lp_k ── coupled R-L of N − 1 conductors ── x_k
            R_jk = R[j][k]·V_j·V_k/S,   L_jk = X[j][k]·V_j·V_k/(S·ω)
```

The inner nodes x_k are not results. The inductance matrix is diag(V)·X·diag(V)/(Sω), a
congruence of X, so it is positive definite exactly when X is (E342 otherwise, checked by
the eigenvalues as for a `coupled_rl`); X is not singular, unlike the inductance matrix of
the windings without magnetizing current. For three windings, det X = (2ab + 2bc + 2ca − a² −
b² − c²)/4 with a, b, c the pair reactances, positive exactly when √a, √b and √c satisfy the
strict triangle inequality (the sum of the products of the branches of the star equivalent is
positive); a negative branch of the star (x 2, 8 and 3 percent: 3.5, −1.5 and 4.5 percent) is
passive. Positive definiteness does not depend on the winding taken as winding 0.

The resistance matrix need not be positive semidefinite: resistances of the windings
(r_ij = r_i + r_j) give R = r_0·11ᵀ + diag(r_k), which is, but pair losses whose star
equivalent has a negative resistance do not. The element `CoupledRl` takes R as it is; such a
transformer is not passive when every winding carries current, and W340 gives the time
constant 1/λ of the largest eigenvalue λ > 0 of −L⁻¹R (with all windings short-circuited;
λ = −ω·μ_min, μ_min the least eigenvalue of S⁻¹RS⁻ᵀ, X = SSᵀ).

`magnetizing_leakage` (c_R + j·c_X per unit) moves the magnetizing branch behind part of the
leakage of winding 0: a 1-conductor branch c from hp to an inner node m (a resistor when
c_X = 0), the ideal transformers and the magnetizing branch from m, and the coupled block
Z − c·11ᵀ. The terminals see Z unchanged (c·11ᵀ moves between the two), and the block stays
positive definite for c_X < 1/(1ᵀX⁻¹1), the reactance of winding 0 with every other winding
short-circuited. Without it the magnetizing branch is across the terminals of winding 0;
with half of the leakage of the pair (0, 1) and the other windings open, the circuit is the
two-winding T circuit of that pair (the inrush currents of the two agree within 1e-9 of their
peak in `crates/openkeito-core/tests/n_winding_transformer.rs`).

The current into winding 0 is that of c, or else the sum of the currents into the primaries
of the ideal transformers and of the magnetizing branch; that into winding k ≥ 1 is the
current of conductor k − 1 of the coupled branch. A tap change sets the ratios of the ideal
transformers, the coupled branch at the new voltages and c, all with the same times, and the
magnetizing branch as for two windings; the first ideal transformer reports the event. The
time-step methods, the dc and phasor solutions, t = 0+ and the check of uniqueness treat the
transformer as the elements it is made of. Checked against closed forms (the tests above):
the short-circuit tests of every pair give z_ij back within 2.1e-15 (three windings with a
negative star), 8.0e-16 (four) and 2.9e-15 (eight); the steady states of loaded windings, an
open winding and c within 1e-12; the waveforms of the negative star under both methods
approach the steady state as (ωh)² (1.2e-6 with 2S-DIRK, 2.3e-7 with the trapezoidal rule at
20 µs); and two windings built this way are the T circuit within 1e-12. A transformer of two
windings is built as before (the T circuit), to the last bit.

A three-phase transformer is a bank of three units (rating S/3, winding voltage V_LL/√3 for
star and V_LL for delta); the zero-sequence coupling of a three-limb core is not modelled, and
saturation is optional (see [Saturation of transformers](#saturation-of-transformers)). The unit of phase p has its windings between the ends below (next(a) = b,
prev(a) = c, N the star point; the first end carries the polarity dot):

| Group | High-voltage winding | Low-voltage winding |
|---|---|---|
| Yy0, Yy6 | (P, N) | (p, n), (n, p) |
| Yd1, Yd11 | (P, N) | (p, next p), (p, prev p) |
| Yd5, Yd7 | (P, N) | (prev p, p), (next p, p) |
| Dy11, Dy5 | (P, next P) | (p, n), (n, p) |
| Dy1, Dy7 | (P, prev P) | (p, n), (n, p) |
| Dd0, Dd6 | (P, next P) | (p, next p), (next p, p) |

For positive-sequence voltages, V_p − V_next p = √3·V_p·e^{j30°} and V_p − V_prev p =
√3·V_p·e^{−j30°}, and reversing a winding adds 180°; the table makes the low-voltage side
lag by n·30° for clock number n (IEC 60076-1). A star point without N is an inner node.
The windings of a transformer are not connected to each other, so the check that every node
reaches gnd (E141) treats each winding separately: a delta side with no grounded component
floats. With both star points isolated and no magnetizing branch, the zero-sequence voltage
of the windings is not determined (E137).

### Faults

A fault is one element: for each faulted phase a contact in series with
`fault_resistance_ohm` from the phase node to a fault point, with the branch current as an
unknown (closed: V(p) − V(F) − R_f i = 0; open: i = 0). The fault point is gnd for a ground
fault without `ground_resistance_ohm`, an inner node connected to gnd through that
resistance otherwise, or a floating star point for a fault without ground. While every phase
of a fault without ground is open, nothing determines the voltage of the fault point; the
element then holds it at 0 V (a unit diagonal in its row).

All phases close at the first grid point at or after `start_time_s`. After `clear_time_s`
each phase opens at the first grid point at which its own current has changed sign or is
negligible, by the same rule as the time-controlled switch, so the first pole to clear
interrupts alone and the remaining phases carry the current among themselves until their
own zero (a quarter period later for a symmetrical fault without ground).

### Loads and current injections

`three_phase_load` expands into, per phase, a resistor G = P/V², an inductor
L = V²/(ωQ) for Q > 0 or a capacitor C = −Q/(ωV²) for Q < 0, from the phase node to the
neutral (V the rated line-to-line voltage, P and Q three-phase, ω from
`rated_frequency_hz`). At a phase-to-neutral voltage U it takes
3·|U|²·(G + j/(ωL)) = (P + jQ)·(√3|U|/V)²: the powers at the rated voltage and a constant
impedance otherwise. `three_phase_current_source` expands into three current sources
√2·I·sin(ωt + φ + 90° − k·120°), k = 0, 1, 2, from the neutral into the phases, whose
phasors are I·e^{j(φ − k·120°)}.

### Voltage-dependent loads

`voltage_dependent_load` is one element for the three phases. With v the voltage of a phase
against the neutral and ω0 the rated angular frequency, its current is

i = g·v + ω0·max(b, 0)·ψ + (max(−b, 0)/ω0)·dv/dt,  dψ/dt = v,

g = P0·p(u)/(u²·V0²),  b = Q0·q(u)/(u²·V0²),

with u² V0² the mean of va² + vb² + vc² over the last period and u held at the minimum voltage
in g and b below it. The mean is that of the values at the grid points joined by straight
lines; a period need not be a whole number of steps. Over a period in which g is constant the
energy is g times the integral of va² + vb² + vc², which is P0·p(u)·T for that mean, whatever
the balance of the phases.

**Why not the voltage of the instant.** A current P/v solved with the voltage v of the same
stage is a negative conductance −P/v² for small changes. Behind an inductance L alone, from a
source e, L·di/dt = e − P/i has the rate +e²/(P·L) at its equilibrium i = P/e: the current runs
away within microseconds, with any method. g and b that follow the mean over a period leave a
passive R-L or R-C circuit at every instant. A slow change of the voltage by dV changes the
current as the characteristic does, and the feedback through the network has a gain below 1 up
to the largest power that the network can bring to the load; the mean over a period does not
amplify any frequency. In the tests a step to 95 % of that power over a reactance alone settles
at the higher voltage of the closed form within 1e-4, and a step to 105 % ends below the
minimum voltage, under both methods.

**Within a step.** g and b are computed at every grid point from u and the signals there and
followed one step later along straight lines, as [controlled sources](#controlled-sources) are:
they are continuous, so a change of them needs no backward-Euler steps. ψ and v are integrated
with the stage formula like the states of an inductor and a capacitor (with constant g and b
the equations are those of a `three_phase_load`). The matrix holds g and b at earlier values.
While the present ones are within 1e-3 of them, the difference times a guess of the voltage is
a current that the [iteration of the operating point](#operating-points-within-a-stage)
corrects (every solution leaves at most 1e-3 of its error, until it is 1e-10 of the current of
the load); beyond that the matrix takes the present values. A steady state takes one more
solution per stage, and new factors are only computed while the voltage or a signal moves.
While b ≤ 0 the flux is no state and is kept at that of balanced voltages, ψa = (vb −
vc)/(√3·ω0), so that a reactive power that sets in later brings no direct current (below 1e-3
of its amplitude in the test).

**The steady state.** I = Y(|V|)·V is not linear in V. With n the exponent of a power at the
present voltage, dI = Y·[(n/2)·dV + (n/2 − 1)·(V/V*)·dV*]. The phasor matrix takes (n/2)·Y, the
rest is a current at the voltage of the solution before, and the solution is repeated until the
currents agree to 1e-11. The error shrinks by |1 − n/2|·|Y·Z| per solution, Z the impedance of
the network at the load: at once for a constant impedance, and for a constant power by a factor
below 1 for every voltage above that of the largest power. At 98 % of the largest power over a
reactance the voltage agrees with the closed form within 1e-9. A load whose `neutral` is a
node and not gnd takes at least Y/2 into the matrix (n taken as 1 where it is below): with
(n/2)·Y alone, a constant power left the star point to what joins it to gnd, often a large
resistor, and the solutions did not settle (E207) from a neutral resistance of 1.5 to 10 times
1/G of a phase (84 Ω at 1 MW, 6.6 kV, behind 4 mH; issue #154). With the floor, 1 Ω, 1 kΩ and
1 MΩ settle on the closed form within 1e-10 in the test, on a balanced bus. On an unbalanced one
the star point moves, and with a large neutral resistance the iteration can still shrink too
slowly, the more so the larger the unbalance. With a resistor from phase a to gnd at the same
load, a constant power settles with 100 Ω and 300 Ω in the neutral (E207 up to v0.27.0); with
50 Ω to 5 kΩ from phase a, a constant power and a constant current (n = 1) are E207 with every
neutral resistance from 3 kΩ to 1 MΩ tried, as up to v0.27.0 for the current; with 50 kΩ (a small
unbalance), the constant power is E207 from 3 kΩ to 300 kΩ and settles with 1 MΩ, and the
constant current is E207 only from 10 kΩ to 100 kΩ. A constant impedance settles, and so does a
neutral with nothing joined to it. The matrix is factorized again when
(n/2)·Y has moved by more than a tenth of Y.

**The frequency** (`frequency_dependence`, and the block `frequency_meter`, which uses the same
code). With the space vector z = (2/3)(va − vb/2 − vc/2) + j(vb − vc)/√3 at the grid point n
turned back at the rated frequency, z·e^{−j2π f0 n h} (the angle taken from the fraction of
n·f0·h, so that it does not grow), the mean V⁺ over the last period T0 of the values joined by
straight lines (as for u; a period need not be a whole number of steps) is the phasor of the
positive sequence: for balanced voltages z = √2·V·e^{jθ}, and the mean over a period of f0
removes the negative sequence and every whole harmonic of f0 (Phadke and Thorp 2008, section
4.2, where the angle of a phasor of one period advances by (ω − ω0)·h per sample, their
equation 4.1). Its angle φ is followed through its turns, and the deviation is
Δf = (φ(t) − φ(t − T0))/(2π·T0), with φ(t − T0) from the stored angles joined by a straight
line; Phadke and Thorp fit the derivative over 3 to 6 periods by least squares, this is the
difference over one. Δf is held within the largest deviation and then passes the lag
y' = (Δf − y)/T of the block `lag` (trapezoidal rule). While |V⁺| is below 5 % of the rated
amplitude, φ advances at the last deviation, so that a voltage of 0 V does not give an angle of
noise. In the load the measurement is taken at the grid point and, like u, acts one step late:
the powers are those of Δf at the grid point before (P = P0·p(u)·(1 + Kpf·Δf)), and so is the
ratio r = f/f0 (1 + Δf/f0), by which the inductance and the capacitance of the reactive power
follow f, i = g·v + ω0·r·max(b, 0)·ψ + (max(−b, 0)/(ω0·r))·dv/dt. With Kpf = Kqf = 0 at f0 the
factors are exactly 1 and r is 1, and the rows are those of the load without the field.

From a steady state the windows are filled with the phasors of the solution turned back over
the period before t = 0 (and one more, for the angle a period earlier), so that the load starts
at the frequency of the sources, also off f0, and its r at it: behind a source of 50.5 Hz the
measured frequency stays within 5.4e-7 Hz of 50.5 Hz. Without a steady state, and in the block
always, the values before t = 0 are those of t = 0. The phasor solution takes the factors and r
at the frequency of the solution (held within the largest deviation), so that the load starts
at the powers of that frequency. The frequency scan does not use the frequency dependence: in
it the load is the impedance of its P0 and Q0 at the rated voltage and frequency, as without
the field.

### Ideal transformers and phase shifters

`three_phase_ideal_transformer` is one element with three current unknowns j (the currents
into it at side 1) and the constraint V1 = N·V0 on the phase voltages to gnd. The currents
into it at side 0 are −Nᵀ·j, so that V0ᵀ·i0 + V1ᵀ·j = 0: no power is stored or lost. With
ρ = v1/v0 and α the phase shift,

N = ρ·T,  T_ik = (1 + 2 cos(α − 120°·(i − k)))/3,

the real circulant matrix with the eigenvectors of the symmetrical components: T·[1, 1, 1] =
[1, 1, 1], T·p = e^{jα}·p and T·p̄ = e^{−jα}·p̄ for the positive-sequence vector
p = [1, e^{−j120°}, e^{j120°}]. It is the symmetric phase shifter [IEEE C57.135]: the positive
sequence turns by +α, the negative by −α, the zero sequence passes with the plain ratio.
The stamps are those of the single-phase ideal transformer with the scalar ratio replaced
by N, the same in the time domain and with phasors (no state). With α = 0 it is an ideal
YNyn0 bank.

## Dependent sources

`vcvs`, `vccs`, `cccs` and `ccvs` are the controlled sources of modified nodal analysis
[Ho, Ruehli, Brennan 1975; Vlach and Singhal 1993]. With the output current from o+
through the source to o−, the controlling voltage V(c+) − V(c−) and the current i_s of a
sense port from s+ to s− (a branch of 0 V):

| Source | Relation | Unknowns | Entries (rows: node equations and the equations of the unknowns) |
|---|---|---|---|
| `vccs` | i_out = g·V(c) | none | row o+: +g at c+, −g at c−; row o−: −g at c+, +g at c− |
| `vcvs` | V(o) = k·V(c) | i_out | column i_out: +1 at o+, −1 at o−; row i_out: +1 at o+, −1 at o−, −k at c+, +k at c− |
| `cccs` | i_out = β·i_s | i_s | column i_s: +1 at s+, −1 at s−, +β at o+, −β at o−; row i_s: +1 at s+, −1 at s− |
| `ccvs` | V(o) = r·i_s | i_s, i_out | the sense port of `cccs` without β; column i_out: +1 at o+, −1 at o−; row i_out: +1 at o+, −1 at o−, −r at i_s |

None has a state: the entries do not depend on the stage coefficient and the right-hand
side is 0, so the same entries serve every stage, a split step, the phasor solution of the
steady state and the frequency scan. The column of an output current lies in the node
equations of the output and its row (or the entries of a `vccs`) at the controlling
nodes, so the matrix is not symmetric; both LU factorizations are general ones with
partial pivoting ([Linear solver](#linear-solver)).

For the checks of validation ([Circuit equations](#circuit-equations)) the matrix is
[[G, C], [B, D]]: an ideal branch has a column in C and a row in B. A voltage source or a
closed switch has the incidence of its nodes as both. The output of a `vcvs` or a `ccvs`
has it as its column only (its row has the gain too), a sense port as its row only (its
column has the gain in the output). A loop of branches whose columns are all incidences
makes the columns dependent, a loop of branches whose rows are all incidences makes the
rows dependent: both are E142 whatever the gains, and validation looks for the two kinds of
loop separately (an ideal transformer, with the same row and column, takes part in both).
A loop that needs both an output and a sense port is solvable only through the gains
(W144): through the transresistance of a `ccvs` in the loop (across its own sense port,
r·I = 0 gives I = 0 for r ≠ 0), or through the output of the `cccs` or `ccvs` that
measures the current, when that output changes the voltage that the `vcvs` of the loop
measures. With the output of a `vcvs` across the sense port of a `cccs` whose output
feeds the node c that the `vcvs` measures, the rows give V(s) = 0 and k·V(c) = 0, and the
node equation of c, with β·I in it, gives I = −V(i)/(β·R1) for a source V(i) behind R1
(`crates/openkeito-core/tests/dependent_sources.rs`). When the measured current does not
change that voltage, nothing determines it, whatever the gains, even when it flows back
into the circuit: with the `vcvs` measuring node i, which the source holds, the node
equation of c gives V(c) from β·I, but no equation gives I (E145, found by the
elimination below; a group too large for it stays W144 and stops the run with E200). For
the nodes that nothing holds (E143) the outputs of `vccs` and `cccs` hold nothing, the
row of a `vcvs` enters with the equations of the ideal transformers, and a `vccs` asks
for V(c) = 0 (a restriction that can hide such nodes, never invent them). The row of a
`vcvs` can thus seem to hold a node that only current sources and its control port reach;
its voltage only sets the output, and the elimination finds it singular for any gains
(E145). Gains that make the equations singular otherwise (E144) depend on values, which a
graph cannot show: every connected group with dependent sources (at most 600 unknowns) is
eliminated with its conductances drawn at random between 1 and 2, twice from a fixed seed,
with the pivot threshold of the solver. A group that is singular is eliminated twice more
with its gains drawn the same way: singular again, it is singular for any gains (E145,
whose hint asks for a resistor in the loop or to gnd); solvable, its gains are the cause
(E144, whose hint asks to change a gain).

A dependent source joins the nodes of both its ports, so the two sides of a
travelling-wave line that a dependent source connects are one part
([Parts of a circuit that are solved on their own](#parts-of-a-circuit-that-are-solved-on-their-own)).

## Synchronous machines

`synchronous_machine` is Park's model in the dq axes of the rotor [Park; Kundur, chapter 3;
Krause et al.]: on the d axis the field winding and one damper winding, on the q axis two
damper windings (model 2.2 of IEEE Std 1110) or one (model 2.1). All machine quantities are in
per unit of the ratings, in the reciprocal system of Kundur (base voltage: the peak of the
rated phase voltage; base current: the peak of the rated current), with time in seconds and
ω0 = 2π·`frequency_hz`. The stator currents of the dq axes are positive out of the machine
(generator convention), θ is the angle of the d axis from the axis of phase a and the q axis
leads the d axis, as in the `abc_to_dq0` block:

```
v_d = (1/ω0) dψ_d/dt − ω ψ_q − Ra i_d          ψ_d = −(L_ad + L_l) i_d + L_ad (i_fd + i_1d)
v_q = (1/ω0) dψ_q/dt + ω ψ_d − Ra i_q          ψ_q = −(L_aq + L_l) i_q + L_aq (i_1q + i_2q)
(1/ω0) dψ_fd/dt = e_fd − R_fd i_fd              ψ_fd = (L_ad + L_fd) i_fd + L_ad i_1d − L_ad i_d
(1/ω0) dψ_1d/dt = −R_1d i_1d                    (and so on for 1d, 1q, 2q)
T_e = ψ_d i_q − ψ_q i_d
2H dω/dt = T_m − T_e − D (ω − 1),   dδ/dt = ω0 (ω − 1),   θ = ω0 t + δ − π/2
```

δ is the angle of the q axis against the reference cos(ω0 t) of the phasors, so in a steady
state it is the power-flow angle of the voltage behind the q-axis reactance. The zero sequence
is the branch Ra + 3 R_n, X0 + 3 X_n to gnd (none for an ungrounded star point). Magnetic
saturation is optional ([below](#magnetic-saturation-of-synchronous-machines)).

### From standard to fundamental parameters

The model takes the standard parameters (Xd, Xd′, Xd″, Xq, Xq′, Xq″, Xl, Ra and the
open-circuit time constants) and computes the windings with the classical expressions
[Kundur, section 4.2], with all mutual inductances of an axis equal (L_ad or L_aq):

```
L_ad = Xd − Xl
L_fd = L_ad (Xd′ − Xl) / (Xd − Xd′)                 from Xd′ = Xl + L_ad L_fd / (L_ad + L_fd)
L_1d = (Xd′ − Xl)(Xd″ − Xl) / (Xd′ − Xd″)           from Xd″ = Xl + 1 / (1/L_ad + 1/L_fd + 1/L_1d)
R_fd = (L_ad + L_fd) / (ω0 Td0′)
R_1d = (L_1d + L_ad L_fd / (L_ad + L_fd)) / (ω0 Td0″)
```

and the same on the q axis with the windings 1q (Xq′, Tq0′) and 2q (Xq″, Tq0″). With one
damper winding on the q axis, L_1q = L_aq (Xq″ − Xl)/(Xq − Xq″) and R_1q = (L_aq + L_1q)/(ω0 Tq0″).
The expressions are approximations: they take the transient values as those of the first
winding alone and the subtransient ones as those of the second winding with the first one
short-circuited without resistance (R_1d ≫ R_fd). The reactances of the model are exactly the
given ones; the time constants of its exact transfer functions differ slightly from the
given ones. For the 555 MVA machine of Kundur's examples the expressions return the
windings that example 4.1 starts from, to three digits (L_fd = 0.165, L_1d = 0.171,
R_fd = 0.0006, R_1d = 0.0284). Short-circuit time constants are not accepted; convert them with
Td0′ = Td′ Xd/Xd′ and Td0″ = Td″ Xd′/Xd″. The order Xd > Xd′ > Xd″ > Xl > 0 (E280) and
Td0′ > Td0″ > 0 (E281) keeps every inductance and resistance positive.

The field voltage of the input, `Efd`, and the field current of the signals are in the
non-reciprocal system in which 1 pu gives rated voltage at no load and rated speed:
Efd = (L_ad/R_fd) e_fd and I_fd = L_ad i_fd, so that Efd = I_fd in a steady state. The
mechanical input is the torque (on the rated power at rated speed); a governor that gives a
power divides it by the speed.

### A voltage behind the subtransient reactance

With the rotor currents eliminated, the stator flux of an axis is ψ_s = k′ψ_r − L″ i_s, where
ψ_r are the rotor fluxes of the axis, k = L_rr⁻¹ m (L_rr: inductances of the rotor windings,
m: their mutual inductances with the stator) and L″ the subtransient inductance. Let X be
the mean of L_d″ and L_q″ and ψ̃ = k′ψ_r − (L″ − X) i_s per axis. The two stator equations
then are, in the phases and for the currents into the machine,

```
v_abc = Ra i_abc + (X/ω0) d i_abc/dt + e_abc,      e_dq = (1/ω0) dψ̃_dq/dt + ω J ψ̃_dq
```

(J turns a dq pair by 90°): a voltage e behind the branch Ra, X, which is the same in every
phase and does not depend on the rotor angle [Dommel, chapter 8; Wang and Jatskevich]. This
branch is integrated in the phases with the stage formula, exactly as a coupled RL branch (the
zero sequence with X0 and the neutral impedance): a constant conductance and a history
current. The matrix does not change while the machine runs, so nothing is factorized again.
The rotor fluxes, the speed and the angle are integrated with the same stage formula in the
rotor frame. dψ̃/dt is k′ dψ_r/dt − (L″ − X) di_s/dt with the derivatives that the stage formula
gives for the rotor fluxes and for the phase currents (the derivatives of the dq currents
follow from those of the phase currents and the speed). All are derivatives of states of
differential equations, so the trapezoidal rule does not make them oscillate.

Integrating the stator in the phases matters for the accuracy of the voltages. The reactance
of the machine is in series with the inductances of transformers and lines. When all of them
are integrated with the same formula, the voltage of the node between them is the same
combination of the voltages on both sides as in the differential equations. Stator fluxes
integrated in the rotor frame are as accurate as states, but the terminal voltage then has
the error of a derivative of 2S-DIRK, about 0.35 ω0 h of the voltage across the series
inductance; this was tried first and measured (6e-4 of the terminal voltage at h = 50 µs for a
line of 0.15 Ω, falling only by half when the step was halved).

### The iteration of a stage

The voltage e of a stage depends on the dq currents of that stage: through the rotor windings
(the rotor fluxes of the stage are a linear function of the stator current of their axis,
found once per stage coefficient from the two rotor equations), through the difference of
the two axes (L″ − X) and through the torque, which moves the speed and the angle. The
machine therefore evaluates e at a guess of the dq currents, the circuit is solved, and
`update_operating_point` compares the dq currents of the solution with the guess. When they
differ by more than 1e-9 pu (or, where that is less, by what moves the terminal voltage by
1e-7 pu), the guess is moved and the stage is solved again with the same factors
(`RhsChanged`). Nothing of the machine is one step late: the speed voltages, the rotor angle
and the difference of the axes belong to the solution of the stage.

- Plain substitution (the next guess is the solution) contracts by about
  |L_d″ − L_q″| / (L_d″ + L_q″ + 2 L_e) per solution, where L_e is the inductance of the
  circuit seen from the terminals at the stage coefficient: 0.04 for the machine of Kundur
  (0.23, 0.25) at a terminal short circuit, 0.2 for a salient-pole machine with 0.2 and 0.3,
  and about 2e-4 when the two are equal (what is left is the rotor resistances over one
  stage). It converges for every machine with Xd″, Xq″ > 0.
- The machine learns the sensitivity of the solution to its guess (a 2 × 2 matrix B, with
  Broyden's update from each pair of successive guesses) and moves the guess by
  (1 − B)⁻¹ (solution − guess). B belongs to the circuit and the stage coefficient, so it is
  kept from stage to stage; when a move makes the difference larger, B is forgotten and the
  iteration continues with plain substitution.
- The first guess of a stage continues the dq currents of the same stage of the steps before
  by a polynomial through up to eight points one step apart, of the order that predicted the
  newest two points best ([Operating points within a stage](#operating-points-within-a-stage);
  they are constant in a steady state, which every order continues exactly). A parabola of three
  points, which this was before, leaves 1e-8 per unit one step ahead during a swing, ten
  times the tolerance, so nearly every stage was solved a second time to confirm it.
- Measured (2S-DIRK, h = 100 µs): a terminal short circuit from no load needs 0.95 further
  solutions per stage on average and at most 4 for both machines above (plain substitution:
  4.8 for the round rotor); a fault and the swing after it against an infinite bus
  (`examples/synchronous_machine.json`) 0.36; a steady state 0 once the small transient of
  the start has decayed. For the IEEE 39-bus system with nine machines, one second (20 000
  steps of 50 µs) takes 0.29 s in the steady state (0.005 further solutions per stage) and
  0.35 s with a fault of 100 ms (0.9 per stage), against 0.23 s and 0.17 s with sources
  behind impedances (one core; the machines have no inner nodes, so the system has 222
  unknowns instead of 276). One machine with its small circuit takes about 0.6 µs per step.

The inputs follow their signals as a controlled source does: in a straight line over the step,
one step late. The signals of the machine are those of the last grid point; the dq voltages
are the Park transform of the terminal voltages there.

### Start

In the phasor solution the machine is a source behind Ra + jX with the internal voltage
E = V + (Ra + jX) I, where V and I = conj(S/3V) are the terminal values of `operating_point`
(the negative and zero sequence see Ra + jX and the zero-sequence branch). When the circuit
is that of the power flow, the solution is the power flow. The rotor is then set from the
positive-sequence terminal voltage and current of the solution, whatever they are [Kundur,
section 3.6.5]: δ = arg(V + (Ra + jXq) I), the dq components of V and I, ψ_d = v_q + Ra i_q,
ψ_q = −v_d − Ra i_d, i_fd = (ψ_d + L_d i_d)/L_ad, no damper currents, ω = 1, and the inputs
Efd = L_ad i_fd and T_m = T_e, which the machine keeps when it has no signals and offers as
`initial_field_voltage_pu` and `initial_mechanical_torque_pu`. The phase currents of the
branch Ra, X start on their phasors. The run therefore starts in a steady state of the
solved operating point, also when that is not the one written in the model; it departs from
the phasors only by the integration error of the branch and the circuit, of the order
(ω0 h)². A phasor solution with a negative or zero sequence at the terminals (above 1e-4 pu)
is reported with W280: the rotor's response to it is not part of the phasor solution.
Without steady-state initialization the machine starts with the fluxes and currents of
`operating_point` at rated speed, while the circuit starts from its own initial values. With
`"initialization": "operating_point"` (format `"0.19"`) the rotor, Efd and T_m start that way
also in the steady-state initialization, and only the stator currents start on the phasor
solution ([Steady-state initialization](#steady-state-initialization)).

### Shaft of several masses

With a `shaft` (format `"0.20"`, [model.md](model.md#shaft-of-several-masses)) the swing
equation is that of each mass i (the generator mass g carries T_e):

```text
2 H_i dω_i/dt = s_i T_m + T_(i−1) − T_i − D_i (ω_i − 1) − [i = g] T_e,   dθ_i/dt = ω0 (ω_i − 1),
T_k = K_k (θ_k − θ_(k+1)) + Dm_k (ω_k − ω_(k+1)).
```

The equations of the masses are linear, so the speeds of a stage follow in closed form. With
the stage formula ω_i = ω̄_i + f_i/α and θ_i = θ̄_i + κ (ω_i − 1), κ = ω0/α, a section carries
τ̄_k + c_k (ω_k − ω_(k+1)) with τ̄_k = K_k (θ̄_k − θ̄_(k+1)) and c_k = κ K_k + Dm_k, and the speeds
solve the tridiagonal system

```text
(2 H_i α + c_(i−1) + c_i + D_i) ω_i − c_(i−1) ω_(i−1) − c_i ω_(i+1)
    = 2 H_i α ω̄_i + s_i T_m + τ̄_(i−1) − τ̄_i + D_i − [i = g] T_e,
```

that is ω = A⁻¹b − T_e A⁻¹e_g. A is factored once per stage coefficient (Thomas' algorithm,
with A⁻¹e_g), and the speed of the generator mass takes the place of the speed of the rigid
rotor in the iteration of the stage: T_e of the guess of the dq currents gives ω_g and θ_g,
and nothing else of the iteration changes. The rigid rotor keeps its own expression (the
same equation for one mass), so a machine without a shaft gives the bits it gave before.
The start twists the shaft by the torques it carries at rated speed (T_m = T_e): section k
carries T_m (s_1 + … + s_k), less T_e beyond the generator, and turns by that over K_k.

The torsional natural frequencies are f = √(ω0 λ)/2π for the eigenvalues λ of (2H)⁻¹K
(computed as those of the symmetric M^(−1/2) K M^(−1/2), M = diag(2H)). The trapezoidal rule
gives a frequency f as (2/h) atan(ωh/2), shorter by about (ωh)²/12; the 2S-DIRK method by
about half of that, and it damps them only by its stability function: at 47.5 Hz and 100 µs
a damping ratio of 9.8e-8 (an amplitude of 0.99971 after 10 s). The shortening accumulates
as a phase error, which is what the error of a waveform over a second is. Measured
([shaft.rs](../crates/openkeito-core/tests/shaft.rs)):

- The shaft of the first benchmark model of subsynchronous resonance (IEEE SSR Task Force,
  1977, Table III: six masses HP, IP, LPA, LPB, generator and exciter, H 0.092897, 0.155589,
  0.858670, 0.884215, 0.868495 and 0.0342165 s, K 19.303, 34.929, 52.038, 70.858 and 2.822
  per unit per radian on 377 rad, that is per electrical radian at 60 Hz, shares 0.30, 0.26,
  0.22 and 0.22) has the natural frequencies 15.712, 20.211, 25.547 and 32.285 Hz for the
  modes 1 to 4 of its Table IV (15.71, 20.21, 25.55, 32.28 Hz) and 47.456 Hz for mode 5,
  which the table does not have.
- That shaft free (the machine without field and without load, T_e = 0), the mechanical
  torque stepped from 0 to 0.5, against the exact solution of the linear equations over 1 s:
  largest error of the shaft torques and speeds over the largest value of each column
  1.30e-3 (trapezoidal) and 6.28e-4 (2S-DIRK) at 100 µs, 3.24e-4 and 1.57e-4 at 50 µs
  (ratio 4.00).
- The frequencies fitted by least squares to the shaft torques of that run over 2 s: shorter
  than the closed form by 8.1e-6 to 7.4e-5 (trapezoidal) and 3.9e-6 to 3.6e-5 (2S-DIRK) at
  100 µs, the shortening of the stability functions of the two methods to three digits.
- From a steady state against an infinite bus (a machine of 555 MVA at 60 Hz with that
  shaft, 0.9 per unit) the torques of the sections are the shares of T_m (nothing beyond the
  generator) within 1e-12 at t = 0 and move by 6.2e-5 (2S-DIRK) and 1.4e-4 (trapezoidal) of
  T_m ≈ 0.9 over 1 s at 100 µs, the speeds by 1.2e-6 and 2.6e-6: the integration error of
  the stator and the line, of the order (ω0 h)², as for the rigid rotor; the same from
  `"initialization": "operating_point"`.
- Two masses with K = 1e4 per unit per electrical radian (a spring mode near 295 Hz) through
  a fault of 70 ms differ from the rigid rotor of the same inertia by 3.6e-4 in speed, 2.1e-4
  rad in angle and 8.3e-4 of the rated current at 50 µs.

### Magnetic saturation of synchronous machines

With `saturation` (format `"0.20"`, [model.md](model.md#magnetic-saturation)) the magnetizing
inductances are L_ad·Ks and (with `"q_axis": "same"`) L_aq·Ks, where Ks depends on the air-gap
flux ψ_at = |ψ_ad + jψ_aq|, the flux behind the leakage reactance [Kundur, section 3.8, the
book is not checked]. The d and the q axis are reduced by the same factor, as the
open-circuit curve reduces the magnetizing reactance for the resultant magnetomotive force (the
method in rms values of [Sakamoto and Takenaka, section 3.2.2]; their own model, which
saturates the stator teeth position by position, is another one):

```text
Ks = ψ_at / (ψ_at + ψ_I(ψ_at)) = 1 / (1 + r(ψ_at)),   r = ψ_I / V of the open-circuit curve,
ψ_a = L″(Ks) A,   1/L″ = 1/(Ks L_m) + Σ_k 1/L_k,   A = Σ_k ψ_k / L_k − i_s   (per axis)
```

(L_k the leakage inductances of the rotor windings of the axis, ψ_k their fluxes, i_s the stator
current of the axis). The leakage reactance, the resistances and the rotor leakages do not
saturate. An axis with Ks given is the unsaturated one with L_m·Ks, so everything of the
machine above holds with those windings: the voltage behind X, the stage formula of the rotor
fluxes and the iteration of a stage.

**The curve between its points.** r is a monotone cubic through the points of r (Hermite, with
the slopes of Fritsch and Butland: at an inner point the weighted harmonic mean of the two
secants δ₋ and δ₊, (w₀ + w₁)/d = w₀/δ₋ + w₁/δ₊ with w₀ = 2h₊ + h₋ and w₁ = h₊ + 2h₋ of the
lengths h₋ and h₊ of the two intervals, and 0 when either secant is 0) [Fritsch and Butland;
Fritsch and Carlson; the papers are not checked; the formula of the inner slopes was checked
against the documentation of SciPy's `PchipInterpolator`, which cites them]. The ends differ
from that documentation: the slope is 0 at the first point, so that r is continuous with its
slope against the r = 0 below it, and the last secant at the last point. Below the first point r = 0; beyond the last ψ_I is the straight line of its slope
there. Points of r that do not decrease (E284 holds the curve to that) give a cubic that does
not decrease, so Ks′ ≤ 0 everywhere. Straight lines between the points were tried first: Ks′
then jumps at every point, and so does the derivative of e. In an earlier version of the fault
test (another round-rotor machine, not that of the tests now, with a three-phase fault at its
terminals against an infinite bus and the knee of the curve at 0.8, where Ks′ jumped from 0 to
−0.39) the iteration of a stage that ended near the knee moved its solution from one side of it
to the other and back until E205; taking the secant across a point for the stages that crossed
one removed that but made the run converge to first order only. In the circuits of the fault
and the load rejection of the tests now (below) straight lines do not give E205, but the order
falls below the second: ratios of 2.06 to 3.19 for the field current in the fault and 1.97 for
the terminal voltage with 2S-DIRK, measured separately with a build that joins the points by
straight lines. With the cubic the order is the second (below). The cubic is not the curve the points were taken from: for the points of
`saturation_curve(asat=0.031, bsat=6.93, psi_t1=0.8)` (every 0.05 from 0.85 to 1.5) ψ_I of
the cubic differs from the exponential by at most 2.8e-4 of it between 0.9 and 1.45, by
2.9e-2 between 0.85 and 0.9 (the slope at 0.85 follows the jump of that form at 0.8) and
7.2e-3 between 1.45 and 1.5 (the end slope is the last secant); in a curve measured at points,
what lies between them is not known either.

**A stage.** In a stage the rotor fluxes of an axis are a linear function of its stator
current once Ks is given (the reduced equations above, with the axis at L_m·Ks), and ψ_a
follows from them. The one unknown is therefore ψ_at, the root of h(ψ) = |ψ_a(ψ)| − ψ, which
decreases (a larger ψ gives a smaller Ks and a smaller |ψ_a|). The machine brackets it in
[0, |ψ_a(0)|], the unsaturated value (widened should h be positive there), and solves it by
Newton's method with the slope from a step of 1e-7 ψ, falling back to bisection when a step
leaves the bracket; it stops when |h| ≤ 1e-15 max(ψ, 1), the bracket is that narrow, or a
Newton step is below 1e-14 ψ. The iteration of the stage (the guess of the dq currents and
Broyden's update) is the one above: Ks belongs to the guess of the currents. The derivative
of ψ_a that e needs follows from those of the states by the chain rule: with N the derivative
of ψ_at at a constant Ks and M = Σ ψ_a² L″/(Ks² L_m ψ_at) ≥ 0 over the saturating axes,

```text
dψ_at/dt = N / (1 − Ks′ M),    dψ_a/dt = L″ dA/dt + ψ_a L″/(Ks² L_m) · Ks′ dψ_at/dt,
```

and 1 − Ks′M ≥ 1 because Ks′ ≤ 0. Without `saturation` none of this runs: the machine gives the bits it gave before.

**Start.** The steady state of the saturated machine is written in closed form: ψ_at =
|V + (Ra + jX_l) I|, its Ks gives the saturated synchronous reactance of the q axis
X_qs = X_l + Ks L_aq (L_aq with `"none"`), δ = arg(V + (Ra + jX_qs) I), the dq components and
ψ_d, ψ_q as unsaturated, ψ_ad = ψ_d + X_l i_d and i_fd = ψ_ad/(Ks L_ad) + i_d, no damper
currents. Efd = L_ad i_fd on the unsaturated base (1 pu gives rated voltage at no load on the
air-gap line), so Efd = I_fd in a steady state, and the rotor fluxes are those of the
saturated axes. The same holds for `"initialization": "operating_point"` and for `"none"`,
and `openkeito.transition.machine_inputs` (Python) writes the same expressions. The phasor
solutions of the steady state and of a frequency scan keep the source behind
Ra + j(Xd″ + Xq″)/2: the saturation changes only the internal voltage that gives the operating
point. The air-gap flux is recorded at the grid points, and warning W282 is given after a run
in which it exceeded 1.2 times the voltage of the last point.

Measured ([saturation.rs](../crates/openkeito-core/tests/saturation.rs); the 555 MVA machine
of Kundur's examples 3.1 and 3.2 with a curve chosen for the tests, the air-gap line up to
0.8 and ψ_I = 0.031 (exp(6.93 (V − 0.8)) − 1) at 0.9, 1.0, …, 1.3):

- Open circuit, the field voltage of a point (V = 0.9, 1.1, 1.3) held: starting 0.002 below
  it, the voltage is that of the point within 4.9e-8 after 90 s (−1.35e-8, −2.83e-8 and
  −4.83e-8: what is left of the
  transient of Td0′). Started at the points 0.9 to 1.2, the field voltage is the field current
  of the point within 2e-12 and the voltage moves by 3e-9 to 4e-9, as that of the unsaturated
  machine does on the same resistors.
- On an infinite bus (P = 0.9 at 1 pu, a line of 0.003 + j0.3): Efd at t = 0 is the closed form
  within 1e-9, also with `"operating_point"` (2.1142007 against 2.0287629 unsaturated; with the
  points joined by straight lines it would be 2.120272, with the exponential they come from
  2.114252). Over 1 s at 100 µs (2S-DIRK) the speed moves by 6.7e-7 (6.8e-7 unsaturated).
- A three-phase fault of 70 ms at the terminals and a load rejection (the breaker opens and
  leaves the machine at no load with Efd 2.2), 0.4 s at 100, 50 and 25 µs, both values of
  `q_axis`: the differences of the field current shrink by 3.97 to 4.89 with both methods,
  those of the terminal voltage by 3.70 to 4.38 with the trapezoidal rule. With 2S-DIRK the
  terminal voltage shrinks unevenly also without saturation (5.45 for the fault and 0.69 for
  the load rejection), because the fault and the breaker open at current zeros within the
  steps; with saturation 1.67 to 2.99 and 0.66 to 0.68. The iteration of a stage needed at
  most 4 further solutions; the root of the air-gap flux at most 8 Newton steps in 477 457
  stages (3 or 4 in nearly all; 5 or more in 37), at most 4 to 6 in a steady state and a
  fault from t = 0.
- A curve on the air-gap line (ψ_I = 0) through a fault: the unsaturated machine within
  1.3e-12 (not to the bit: the root is solved, and the current zeros move by rounding).
- A fault at t = 0: the stages of zero length at t = 0+ keep the initial signals within
  1e-14. A circuit divided by a line, with the machine in one part, gives the same bits on
  one thread and on three; a frequency scan gives the same with and without saturation.

## Induction machines

`induction_machine` is the squirrel-cage machine of the equivalent circuit in the dq axes of
its rotor [Krause et al., 3rd ed., chapter 6; the book is not checked]: one short-circuited
rotor winding on each axis with the mutual reactance xm, the leakage xlr and the resistance
rr, the stator with rs and xls, and no field winding. It is the element of the synchronous
machine with these windings (L_ad = L_aq = xm, one rotor winding per axis, no field voltage):
the same voltage e behind the same branch, now rs + jx′ with
x′ = xls + xm·xlr/(xm + xlr) on both axes, so that the difference of the axes is 0, and the
same iteration of a stage ([above](#the-iteration-of-a-stage)). A model without an induction
machine runs exactly as before: every example gives the same result to the bit.

The swing equation is that of a motor, 2H dω/dt = T_e − T_load(ω) with T_e of the motor
direction (the negative of the generator torque of the element). With `load_torque`, T_load =
c0 + c1 ω + c2 ω² is part of the stage: with the stage formula ω = ω̄ + (h a)(dω/dt), where ω̄
holds the history, the equation of the stage is the quadratic

```
c2 ω² + (2H/(h a) + c1) ω + (c0 − T_e − (2H/(h a)) ω̄) = 0,
```

whose root near ω̄ is taken as −2q/(b + √(b² − 4 c2 q)) (b, q the linear and constant
coefficients; −q/b when c2 = 0), so that the load is not one step late and a large
`quadratic_pu` does not make the step unstable. With `load_torque_signal` the torque is an
input that follows its signal one step late, as the mechanical torque of a synchronous
machine.

### Steady state

The slip of the steady state depends on the voltage at the terminals, which depends on the
machine. In the phasor solution the machine is the voltage E behind rs + jx′; for a slip s the
equivalent circuit gives the impedance

```
Z(s) = rs + j xls + j xm (rr + j s xlr) / (rr + j s (xm + xlr))
```

(no division by s: Z(0) = rs + j(xls + xm), the machine at no load), and E = V (1 − (rs + jx′)/Z(s)).
For a terminal voltage V the slip solves T_e(s) = T_load(1 − s) with the torque of the
Thévenin equivalent of the machine at its terminals (V_th, R_th + jX_th seen from the rotor
branch through xm):

```
T_e(s) = V_th² rr s / ((R_th s + rr)² + s² (X_th + xlr)²),
```

on its stable part between the slips of the largest torque as a generator and as a motor,
±s_m with s_m = rr / |R_th + j(X_th + xlr)|, by bisection (the torque rises monotonically
there). A load torque outside the range of T_e on that part is E331. The phasor solution is
then solved again with the new E (the matrix stays the same, so only the right-hand side
changes), until E changes by less than 1e-13 per unit.

Plain substitution of this loop (solve, slip, E) converges slowly where the network is weak:
22 solutions for a motor of 0.78 pu load behind 0.005 + j0.05 pu, 151 behind 0.05 + j0.5 pu
at 0.9 of its largest torque, and from E = 0 it can stop on a false point of no voltage.
The machine therefore learns the response of its terminal voltage to its own E from the last
two solutions, V = a + bE, and solves V(s) = a / (1 − b (1 − (rs + jx′)/Z(s))) together with the
torque balance for the slip (golden-section search for the extremes of the torque on
s ∈ [−2, 2], then bisection); the first solution is plain (s = 0 when no slip balances the
load at the voltage of E = 0). This needs 3 solutions in both cases above and 2 against an
infinite bus. Several machines move each other's voltages: when two steps of this kind in a
row make the change of E larger, the machine falls back to plain substitution for the rest of
the steady state (four machines with loads of 0.2 to 0.78 pu on one source behind
0.005 + j0.05 pu: 48 solutions). The count is `initialization.phasor_solutions` of the summary.

Where no slip balances the load (beyond the largest torque that the network lets the machine
bring), both ways end at the slip of the largest torque, and the steady state stops with E331,
which gives the voltage there and the range of torques: behind 0.05 + j0.5 pu the largest torque
is 0.526 pu at 0.64 pu. There the torque is flat, so that its slip is found only to about 1e-8
and E moves by some 1e-9 between solutions; such a steady state ends when E changes by less than
1e-6. (Before this rule a first step of the secant that moved E more than the probe at E = 0
fell back to plain substitution, which alternated between the largest torque and slip 0 and
ended with E207 after 500 solutions; a motor far beyond its largest torque could also settle at
slip 0 at a voltage of a few percent.)

From the solved V, I and s the machine starts in its steady state at δ = 0 (θ = ω0 t − π/2):
the rotor fluxes ψ_r = −xm rr i / (rr + j s (xm + xlr)) of the dq current i out of the machine,
their derivatives j s ω0 ψ_r in the rotor frame, ω = 1 − s and the torque of these fluxes. With
`load_torque_signal` the slip is `initial_slip` and the signal starts from T_e there. Without
the steady state (or with no voltage at the terminals, W330: below 1e-6 pu, or a
short-circuit current of the network at the terminals, |a|/|b (rs + jx′)| from the learned
response, below a tenth of the no-load current |1/Z(0)| of the machine, as behind an open
breaker with a leakage resistance) the machine starts at
`initial_slip` with no flux. A frequency scan sees rs + jx′ at each frequency, independent of
the load.

### Accuracy

Measured with `crates/openkeito-core/tests/induction.rs` (machine of 0.5 MVA, rs 0.03, xls 0.1,
xm 3.0, rr 0.025, xlr 0.1 pu, H 0.5 s; values chosen for the tests):

- Steady state against an infinite bus: the slip at t = 0 agrees with the equivalent circuit to
  3e-17; after 1 s at h = 100 µs the slip has moved by 7.4e-8 to 6.2e-7 (trapezoidal rule) and
  3.6e-8 to 3.0e-7 (2S-DIRK) for loads 0.25 to 1.0 pu, falling by 4.00 when h is halved. With
  load 0 the slip stays 0 (1e-14). As a generator (load −0.5 and −1.0 pu) 7.8e-8 and 2.3e-7.
- Behind 0.005 + j0.05 pu with 0.78 pu load: 5.5e-7 (trapezoidal), 2.7e-7 (2S-DIRK); behind
  0.05 + j0.5 pu at 0.9 of the largest torque (terminal voltage 0.74 pu): 3.8e-6 and 1.8e-6.
- Free acceleration from rest on an infinite bus (0.6 s, no load), against the equations
  solved by the classical Runge-Kutta method at 2.5 µs (in the rotor frame; in the synchronous
  frame the two agree to 6e-12): at h = 100, 50 and 20 µs the largest error of the phase
  currents is 7.9e-4, 2.0e-4, 3.2e-5 pu (trapezoidal) and 2.9e-4, 7.2e-5, 1.2e-5 pu (2S-DIRK),
  that of the speed 1.0e-4, 2.6e-5, 4.1e-6 and 5.2e-5, 1.3e-5, 2.1e-6 pu; the machine takes 2.0
  solutions per stage.
- Locked rotor (H = 1e6) in its steady state: the current at t = 0 is that of the equivalent
  circuit at s = 1 exactly; over the run its amplitude departs by 1.2e-5 of it at h = 100 µs and
  2.9e-6 at 50 µs with 2S-DIRK (the default); the trapezoidal rule has its frequency error
  (ω0 h)²/12, 8e-5 at 100 µs (7.7e-5 measured separately) and 8e-3 at 1 ms.
- A divided circuit (a line between the machine and the source) gives the same result on 1 and
  3 threads to the bit.

## Steady-state initialization

With `"initialization": "steady_state"` the run starts from the sinusoidal steady state of
its sources. The same modified nodal equations are written with phasors at the source
frequency ω: an inductor has the admittance 1/(jωL), a capacitor jωC, a coupled RL branch
(R + jωL)⁻¹, a capacitance matrix jωC; resistors, ideal transformers, voltage-source rows,
switches (in their state before t = 0) and faults (not started) keep their real stamps. A
sine source A·sin(ωt + φ) is the phasor (A/√2)·e^{j(φ − 90°)}. The complex system is solved
once (repeatedly with [voltage-dependent loads](#voltage-dependent-loads)) with the LU of the run (dense or sparse, with complex numbers) and every state is set to
its value at t = 0: an inductor current i(0) = √2·Re(I), a capacitor voltage
v(0) = √2·Re(V), and the current and its peak in a closed switch (for an opening at a current
zero).

No other history is needed, except by travelling-wave lines, which read the sine before
t = 0 (see [Travelling-wave lines](#travelling-wave-lines)). The first stage of 2S-DIRK does not use the derivative of the
previous step (c = 0), and the trapezoidal rule takes its derivatives at t = 0+ from the
existing start (two backward-Euler steps of 1e-6 h, see [Start of the run](#start-of-the-run)),
which on consistent states moves them by about 1e-6 h times their derivative. The run then
departs from the exact steady state only by the error of the method in the forced response,
about k·(ωh)² of the amplitude (k = 1/12 for the trapezoidal rule, 0.01 to 0.03 for 2S-DIRK
in the tests). The run measures this departure over every node voltage and every recorded
current until the first switching action and reports it in the summary.

### The dc part

From format 0.16 the steady state is the phasor solution plus a dc solution (added to 0 where there is no phasor solution, not to the initial values of the model): the same
equations at ω = 0, driven by the sources with a constant value at t = 0 (a dc waveform,
the value before a step), the dc sides of the converters and the electrolyzer stacks, over
the dc part (the sets of nodes that hold such a source, `model::dc_part`). On a linear
network the two solutions add up exactly; the states at t = 0 are their sum. In the dc
solution a capacitor is open.

**Inductors.** An inductor from a to b is an exact short circuit: its current i is an unknown
that the system of the dc solution has in addition to those of the run. It enters the node
equations of a and b, and its own equation is v_a − v_b = 0. (Up to v0.23.0 it was a conductance
adjusted to the solution. That leaves an error of about 1e-8, and no rule for the conductance
was right for every circuit: where both nodes are at 0 V dc, or a diode beside it changes its
state, the solution gives no scale for it.)

With these equations a resistive network has one solution, except for loops of branches
without resistance. They are found before the solution, in the graph of the inductors and the
branches of a given voltage (voltage sources, with 0 V for a sine, closed ideal switches and
the sense ports of dependent sources, and the outputs of a `vcvs` and a `ccvs`, whose voltage
is known only from the solution). A spanning forest of this graph takes the voltage branches
first, then the outputs. Every inductor that is not in the forest closes one loop with it, in
which the sum of the voltages gives v_a − v_b:

- When the sources in the loop do not cancel (the sum is above 2nε·Σ|E| for n sources, ε =
  2.2e-16: the rounding of the values and of the sum), L di/dt stays at a constant voltage and
  there is no steady state: E206 with the names of the loop.
- When they cancel, the equation v_a − v_b = 0 repeats what the others say, and one current
  round the loop is free. It is replaced by the flux linkage of the loop, Σ ±L_k·i_k = 0. Round
  a loop without resistance Kirchhoff's voltage law is d/dt Σ ±L_k·i_k = Σ ±E_j, so a circuit
  that starts from rest with sources that cancel at every instant keeps the flux linkage 0,
  whatever the rest of the circuit does: this is the steady state it arrives at.

The loops of any spanning forest generate all loops of the graph, so the equations, and the
currents, do not depend on the forest, on the order or on the directions of the components. In
a network without dependent sources they are the currents of the least energy Σ L_k·i_k²/2 among
those that Kirchhoff's current law allows. The tests compare them with runs from rest (two in
parallel, one parallel to two in series, a triangle, two equal sources that feed one load).

A loop that closes through the output of a `vcvs` or a `ccvs` is taken as one whose sources
cancel, since the voltage of the output is not known before the solution: it gets the flux
linkage 0. After the solution its inductor is checked: a voltage v_a − v_b above 1e-9 of the
largest voltage of its connected set means that the current of the loop was not free, but decided
by the sense port of a dependent source in the loop or around it, and the flux linkage 0
contradicts that. The forest is then made again without that output, so that its loops have the
equations they had up to v0.27.0, and the system is solved again; only where that solution fails
too (singular or not settling), the output holds the loop at a dc voltage and the solution fails
(E206, naming the inductors and the source). The test has 53 random circuits of this kind that
v0.27.0 solved and the flux linkage 0 alone stopped; they start where v0.27.0 did, in two orders
with both solvers, and the circuit of #144 with a `ccvs` in place of the `vcvs` at −10 A in every
order. Up to v0.27.0 a loop through an output was not
in the graph, its current was free and the matrix singular; the rounding of the elimination hid
this in some orders of the components, and the run started with an arbitrary current round the
loop, without a warning (21 of 40 orders of the circuit of issue #144 with the dense LU, −10 A in
place of 0; one of 27 447 random circuits). Now all 80 orders and solvers of that circuit start at
0 A (within 7.3e-22).

The dual of a loop of inductors is a part of the circuit that only capacitors (and open
switches) join to the rest, such as a filter behind an open breaker. The capacitors are open in
the dc solution, so the potential of that part is free and the matrix singular. Such islands are
found from what each element writes, before anything is added up: a current that leaves one node for
another joins the two, and an entry in one node row alone joins that row to its column, except
through unknowns that nothing but their own row reaches. What an element writes with both signs into
a group is nothing that leaves it. A group whose columns of what leaves it sum to 0 is an island (to
64ε of the largest of these entries, for a dependent source whose gain cancels a conductance). An
insulation thus counts as a connection to gnd however large it is beside the other resistances, and a
dependent source joins the nodes between which its current flows, not those it reads.
The node equations of an island add up to the direct current into it, which must be 0 (E206
otherwise, with the current and the nodes); one of them is therefore redundant and is replaced
by the charge of the capacitors that cross the boundary of the island, Σ C·(v_inside −
v_outside) = 0, or by v = 0 where none crosses it. A node that only capacitors touch, with no
other element at it, has no entry in the matrix at all and takes v = 0, as up to v0.27.0: two
capacitors in series from a bus to gnd start with the node between them at 0 V, a steady state, but
not their divider. A circuit that starts from rest, with no direct
current into the island, keeps that charge 0, as a loop keeps its flux linkage: this is where it
arrives. Only `capacitor` and `controlled_capacitor` (with its initial value) enter the sum.

A nonlinear resistor in a segment of constant current leaves an island too, while its other
segments may not. Where the direct current into such an island is not 0, its voltage goes up (or
down) to the nearest end of such a segment, the element enters the segment beyond, and the system
is solved again, for one island at a time. All islands are judged in the same solution before an
element moves. Where no segment ends in that direction, the elements cannot carry the current at any
voltage, whatever the other islands do, and the run stops with E206, which names the elements.
Where a whole range of voltages is a steady state (exactly the constant current, or no current
within a dead band), the run starts from one of them: the end of a segment that the search reaches,
or the voltage of the charge 0 where the elements allow it. Where the end is that of a steeper segment, the charge 0
is tried from there ([ADR 0050](adr/0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md)): of 4,000 random circuits with
such parts, 2 started more than 1e-3 of the largest voltage apart in 6 orders of their components, and 64 before. The numbers that follow are from before that. It is not always the one that a run from
rest arrives at: in 317 random circuits with such a range, 51 arrived elsewhere. The start can also
be another steady state than up to v0.39.2: of 483 random circuits that started at a steady state
before and do now, 41 start at another one (most of them apart by 0.2 % to 90 % of the largest
voltage), and stay there. Which one is taken can depend on the order and the directions of the
components: in 2 of 120 networks of limiters, by 60 % and 77 % of the largest voltage, in 4 circuits
of photovoltaic strings, by at most 5e-5 of it, and in none of 240 circuits of two other kinds.
[model.md](model.md#steady-state-initialization) says how to choose the start.

**Dependent sources.** The equation of the output needs the voltage or the current that controls
it. Where a dc source reaches the set of those nodes, directly or through other dependent
sources, both sets are solved. Where none does, the set is at rest: its unknowns that the source
reads, with the current of a sense port, are 0 and leave the system. The phasor solution has the
diodes of the dc part blocking. Where a dependent source brings a sine to one, the two solutions
only add up if it blocks throughout, v_dc + √2·|V| ≤ 0 with the phasor V of its voltage;
otherwise the solution fails (E206), also for a diode that conducts throughout. The message says
which: a diode that conducts in the dc solution, which the phasor solution (with the diode
blocking) cannot carry, or a blocking one that the sine turns on within the period.

The solution is improved by iterative refinement (Moler, "Iterative refinement in floating
point", J. ACM 14(2), 1967; Demmel et al., "Error bounds from extra-precise iterative
refinement", ACM Trans. Math. Softw. 32(2), 2006): the residual b − A·x is summed in twice the
working precision from the entries as the elements write them, so that a conductance of 1 µS
beside one of 1 MS keeps its digits, and the correction is solved with the factors at hand. The
corrections shrink by the condition number times ε each time, down to the rounding of the
voltages and currents. When they stop shrinking above that and above 1e-9 of the largest voltage
or current of the connected set, the equations contradict each other or the matrix is singular
to working precision, and the solution fails (E206) instead of giving a current that is only
rounding. The currents agree with the closed forms within 1e-11 in the tests, in every order of
the components and with the dense and the sparse LU: inductors to gnd, in a return path, beside
diodes and nonlinear resistors, parallel to 1 µΩ, beside a circuit at 200 kV. In a grid of 196
nodes, 70 of them start within 3.2e-10 A of the currents of up to 200 A that the grid was made
from; on both sides of an electrolyzer stack they agree with its equation within 1e-9. A dc part
without inductors is solved once, as the stages of the run are, unless one of its equations is a sum
(see "Nodes that little holds" below).

The elements whose operating point follows from the solution are iterated as within a
stage ([Operating points within a stage](#operating-points-within-a-stage)), up to 50
solutions from blocking diodes and, where they do not settle, up to 50 from conducting ones (a
converter behind a diode cannot draw its power through the resistance of the blocking diode).
The converters then start again from their rated voltage and the nonlinear resistors from the segment
of 0 V: an arrester that the first start left far up its characteristic would feed a current back
that turns the diodes off again. A limiter draws far too much in that segment at a higher voltage, so
where this does not settle either there are up to 50 more solutions, with the diodes and the converters
as before and the nonlinear resistors in the segments in which the first start left them.
Several nonlinear resistors that move together can go round the same segments for ever. Where that
happens the solution is then followed along a path: from the last solution towards the one of the
present segments, only as far as the first breakpoint, where that one element enters the next
segment, and so on [Katzenelson 1965]. Without a nonlinear resistor there is no path, and the
iteration goes on for 50 more solutions. In both cases every solution from there on is refined, also
without an inductor (#387). The path and the refinement begin only where the run would have stopped, and a
start found in the first 50 solutions is the same as before. One found with conducting diodes
is the same but for rounding (1.1e-10 of the largest value at most in 40,500 random circuits), or, in 4
of them, another of the two voltages at which a source behind a resistance gives a converter its power.

Where all this ends with E206 and the dc part has a nonlinear resistor and a diode or a converter, the
solution is tried again from the same states, in two other ways, one after the other. First the
iteration starts again with conducting diodes while the nonlinear resistors go on with their searches,
each in the range of segments that it has found. Then the path begins at once, from the first solution
with conducting diodes and the converters at their rated voltage; they keep these states until the path
arrives. With a blocking diode a converter that takes power can be all that holds its node. It is a
negative conductance there, −P/V², and the two sides of a breakpoint can point at each other until the
number of solutions ends the path. A start that is found without these attempts is the same as before to
the last bit. When none of them settles, and the second search with the
powers of the converters (below) finds nothing either, all are made once more with wider points of the path (next
paragraph). Where that finds nothing either, the run stops with the E206 of the first. The
attempts cost solutions wherever the first one fails. The following counts of factorizations were made on
2026-12-26 on synthetic circuits; they are examples, not a bound. Where every attempt goes to its limit they about
doubled: with 203 nodes and 60,000 segments and a power that no voltage gives, 360,351 in place of 180,151.
Where the first attempt ends at once, because no element can carry the current of an island, the ratio can be
larger: 54 in place of 3 in one circuit made for it, and 105 in place of 3 with a feeder of 300 nodes beside it.
Of 38,400 random circuits 3,928 stopped, 12 of them after more than three times as many as before. A circuit
that starts only by these attempts pays for those that failed: 7 of 52 feeders of 300 and 600 nodes with a steady
state started after about 18,000 to 36,000 factorizations.

Where several elements are at a breakpoint at the same point of the path, rounding could send them
back and forth in turn for ever. The breakpoints crossed are therefore remembered until the point
moves by more than 1e-9 of the largest voltage of a connected set (the nodes that conducting paths join), and an element that would go back
through one of them, but by no more than that part of the largest voltage of its own set, stays where it is. Up to v0.39.2 it was
the largest voltage of the whole solution: a source of 1e11 V in a circuit that does not touch this one made the points 100 V wide, and an arrester
started 100 V away from its breakpoint, with W220 at most (#453). This ended the search in every one
of 5,400 passive random circuits that have a steady state, but it is no proof: a search can still go on,
and stops with E206 after three solutions for each segment of the characteristics.

The two solutions at a breakpoint can be apart by a little more than 1e-9. Then the element goes back and forth all the same,
with as few as a source, a capacitor and two arresters. So where the run would stop with E206 and a path has ended without a
solution, all attempts are made once more from the first states with points of 1e-8. A converter that draws power is a negative
conductance, and with it the two solutions can point at each other at a breakpoint where there is no steady state, which a wide point takes for
an element at its breakpoint. The start found so is therefore taken only where it lasts (below) with every element within a point of its breakpoint in the flatter of the
two segments. Beside a dependent source, where that look does not hold, nothing is tried again. In 48,000 random circuits this took 23 that
stopped to the right start, and none to a wrong one.
A run that stops after a path takes up to about twice the factorizations until it does. A start that is
found without this is not looked for again ([ADR 0060](adr/0060-measure-a-point-of-the-dc-path-by-its-own-circuit.md)).

The refinement is what lets two kinds of circuits start. In an ungrounded dc system whose rated
voltage lies on breakpoints of its arresters, large resistances hold the poles, and the error of
solutions that are not refined exceeds the width of the path. And a diode is not on the path: its
state is judged at the solution the path arrives at. Without a load, one rounding of the voltage
across its on resistance is a reverse current, while its voltage is just above the threshold when
it blocks, so it went back and forth. Without the refinement 176 of 4,100 random supplies of
diodes, cables and capacitors without a nonlinear resistor stopped, and 63 of 3,100 with an
arrester; with it none did, nor did any of 5,500 random chains of nonlinear resistors and diodes (3
before). This is no proof either.

An independent set of 5,000 passive circuits (photovoltaic strings, limiters, arresters with a dead
band, supplies joined by diodes, large voltages beside small ones) stopped in 5 that have a
steady state, before the sums described below: an ungrounded dc system whose arresters have a dead band and in
which only one pole has an insulation, of 2e10 Ω or more, beside cables of mΩ. With the sums all 5 start.
Up to v0.39.2 an element with a segment of constant current was left out of the equations, so a circuit
can also stop now that started right: before the sums, 1 of 7,200
passive circuits (conductances of 8 MS and 3e-8 S at one node), and 8 of 3,202 in which 1e-9 Ω to 1e-5 Ω
split some nodes. Of 95,100 circuits with ordinary values, most of them with one or two converters (400 V
to 100 kV, the power in both directions, one to three supplies, stacks, machines on the ac side), 2 stop
that started right up to v0.39.2, both with their steady state at more than three times the voltage of the
source, and 2 that started within 1e-3. None that started right starts wrong. With a steady
state 2,871 of them stop, 7,535 did up to v0.39.2. Most of these have two diodes in opposite directions at
the dc node of a converter, one that feeds it and one to a higher voltage: the state has one of them
conducting, and the iteration starts with none or with both. That stops without a nonlinear resistor too.

*Several steady states with a converter.* A source behind a resistance gives a converter its power at two
voltages. The iteration starts at the rated voltage and mostly ends at the higher one, which lasts.
It ended at a lower one in 272 of the 95,100 circuits (up to v0.39.2: 118). In 97 of them the lower
state does not last. 7 of the 272 had started at the higher one up to v0.39.2, for
example one that now starts at 103.9 kV, which does not last, in place of 112.0 kV.

A solution that the iteration finds stays the start, to the last bit, and is only judged ([ADR 0045](adr/0045-search-again-for-a-dc-start-only-where-there-was-none.md)):

- *Does it last?* The capacitors take the current that the conductances leave: a small disturbance v moves as
  C dv/dt = −M v, where a converter that draws the constant power P at the voltage V adds −P/V² to M. v grows more
  slowly than exp(t/T) where M + C/T is positive definite. Without these converters it is, so with
  them it is where I − S Z S is, with the resistances Z that the rest shows at their nodes and
  S = diag(√P/V). That is one factorization, and one solution for each converter that draws. With T the length of
  the run a solution that fails gives W299; 12 more such looks, with T halved in its logarithm, give the time in the
  text (one that fails ends at the first converter that shows it), or "less than a time step" where even that is long enough. A run too short to leave its start is so not warned, and a longer one of the same model is.
- *Is it in range?* Up to 2 times the rated dc voltage. Where the voltage sources alone, without the powers and the current
  sources, give a converter more than its rated voltage, that counts instead. Above it is W298.

*The second search.* Where the iteration finds no solution, the powers of all converters are raised from 0 together. Without them the
circuit has one steady state, with the highest voltages that the sources give; a power drawn lowers them, and the
first solution on the way down is the highest one, which lasts. A
step takes all of the rest, is halved where its solution does not settle, does not last (now for T without end) or is
out of range, and doubled after one that does; below 1/32 the search ends with the E206 of the iteration. Every solution is refined. At full
power the look at the breakpoints follows (*A breakpoint from its steeper side*, below), as after the iteration, and the result must last and be in range again. W228 always says
that a start came from there. In 51,000 random circuits, most of them with little margin, 6,264 stopped; the search starts
1,467 of these, all at a state that lasts in range with the inductors as short circuits, and changes no start of the other 44,736.

What this does not see:

- An oscillation of an inductor with the capacitors: the inductors are short circuits here. With one
  converter behind a cable R, L and with the capacitor C the start leaves where R/L < P/(C·V²). W228 comes with such a start
  as with any other from the second search: in an independent check with random circuits 16 of the 2,945 that newly start leave.
  The time in W299 leaves the inductances out too: with them it can be too long (up to 2.65 times, median 1.006, in 42
  circuits), and W299 can be missing, also where nothing oscillates.
- The controls. W299 holds for constant powers.
- Dependent sources on the dc part: M is then not symmetric. Nothing is searched there, and W299 is not given.
- Two maxima of the power (an array in partial shade): the upper branch can end before the powers are
  complete, with the state that lasts on the lower one. Then E206 stays.

*Nodes that little holds.* In an ungrounded dc system the insulation alone fixes the potential of the
poles to gnd. In the matrix it is added to the conductance of the cables: 1e-11 S beside 1e5 S keep few of
their digits or none. So, as [at t = 0+](#nodes-that-a-small-resistance-joins-and-that-little-else-holds)
but in every dc solution and not only after a refusal, the equation of one node of each set held 1e9
times weaker than it is joined is replaced by the sum of the equations of the set, formed from the values as
each element wrote them, the known currents included. The conductances within the set cancel before anything is
rounded, and only what leaves the set stays. A solution with such a sum in it is refined, also without an
inductor: a system just inside the ratio is not summed, and beside a weaker one in the same matrix the refinement
takes its error away ([ADR 0043](adr/0043-solve-weakly-held-nodes-by-sums-in-the-dc-solution.md), #433). A dc
source of 1500 V with a cable of 1 mΩ, a load of 100 Ω and insulations of 10 GΩ and 20 GΩ at the two poles
starts at 499.99500 V to gnd, which is what the two currents of the insulation give (499.8773 V before).

Before the sums the potential could start wrong without a warning, by up to the whole voltage, while the
voltages between the poles were right, and other circuits of this kind stopped with E206 or E208. In random
circuits compared with an exact solution in fractions, most of them held by large resistances alone, with
arresters, limiters, diodes, converters and electrolyzer stacks:

| | circuits | off by more than 1e-3, before / now | not started, before / now |
|---|---:|---:|---:|
| independent review of the design | 51,900 | 2,787 / 2 | 13,115 / 2,131 |
| other seeds, the change as merged | 51,674 | 3,232 / 1 | 13,321 / 2,099 |
| independent check of the change as merged, circuits of its own | 18,000 | 800 / 14 | 11,094 / 2,426 |

None that started right stops or is off by more than 1e-3. Two kinds of wrong starts are left in these circuits.
The 14 have an arrester with a dead band to gnd, off by 4 to 65 % of their largest voltage (the next paragraph). The three of the first two sets have
resistances of about 1e-9 Ω that split nodes: two were wrong in the same way before, and the third (4.5e-9 Ω) used to stop with E208 and has
W220. What does not start now did not start before; many of these have converters, and most of those that were looked at stop
also with one pole on gnd.

*A breakpoint from its steeper side.* An element is accepted in a segment up to the rounding of its voltage beyond the
ends. In a steep segment that says little. (The numbers of this paragraph are from before #364, when it was 1e-12 of the largest voltage of its table. The end of a segment is
still looked for within that distance, so that nothing is tried less often.) The first solution of the iteration can lie far off and put an arrester with a dead band
into the segment beyond it. There the solution comes to lie at the breakpoint, within the voltage that the current of the insulation takes in that
segment, wherever the steady state is. So the arrester stayed at the end of its dead band without a warning where that current was
below 1e-12 of the voltage times the conductance beyond the dead band (#446): in a circuit of 11 components with 3 V across the
insulation, from 4.0e11 Ω on with 1 A at 2.76 V beyond the dead band, and from 4.0e7 Ω on with 10 kA. With the
line of the flatter segment the solution goes to the side on which the steady state lies. So where all elements agree, each that is at an end of its
segment with a flatter one beside it, judged by a solution of twice the precision (below), is put into that one, one at a time, and the iteration goes on. If the first
solution brings it back over the breakpoint, it is at the breakpoint; then, and where no solution is found, the solution of before
stays. That circuit starts right now with both, up to 1e20 Ω. This needs a circuit whose conductance, the other elements held in their segments, and that of the flatter segment add up to more than 0.
Where a converter makes it negative the element stays where it is. Where only capacitors are left to hold the nodes, the sum is 0 and the charge of
these capacitors decides instead: they are the limit of very small conductances. That guards the move of one element, not of several together, nor the
stability of the circuit after it (of 6,000 circuits made for this, with converters that only arresters hold, 6 went from stable to unstable segments at the same voltages); a circuit with a dependent source can pass it and be unstable, so beside one nothing is tried. The start takes one
factorization or more for each try, 50 tries at most. Where many steep arresters are held by large resistances alone, that is most of the start: with 40 of
them it took 6.82 ms in place of 1.05 ms, once for a run (measured on one PC). The elements take turns, one that came back has another try as long as the segments of all elements together are new, and W227 tells of those left over ([ADR 0050](adr/0050-leave-the-steeper-segment-at-a-breakpoint-in-the-dc-solution.md)). In the 18,000 circuits above 11 of the 14
start right and 3 stay as they were, beside a dependent source. The steps and t = 0+ do not have this check (#447).

In the steps an arrester can therefore stay at the end of its dead band without a warning, where only an insulation holds the node. With the
insulation R, the slope g (A/V) of the segment next to the dead band, the voltage Vb of the breakpoint and the right voltage V, it stays from about

    R·g > 1/(4ε)·(Vb − V)/Vb,  1/(4ε) = 1.1e15

on (ε = 2.2e-16). The voltage is then off by Vb − V. An error of 0.1 % takes R·g of about 1e12, one of 1 % 1e13, one of 10 % 1e14. The
formula met the limit found by bisection within 18 % in 13 circuits with one arrester. In 20,000 random circuits with 1 MΩ to 100 GΩ
and 100 V to 500 kV 3 were off, by 0.7 % at most; all had an arrester made of a dead band and one straight line of kiloamperes. With tables in the shape of a
data sheet (9,944 of them) none was. To avoid it, use a smaller insulation, or a table whose first segment
beyond the dead band is not that steep. The stray capacitance of the node avoids it too, and is what the real circuit has; but then the voltage follows with the time constant
R·C, which is 10 s with 10 GΩ and 1 nF, and does not go to V at once. A check in the steps was designed and tried and
was not taken: it needs about 550 lines, and in some circuits with inductors and capacitors the factorizations grew with the number of steps.

The voltage of an element at a breakpoint can round to the breakpoint itself, and the right-hand side can lose a small current beside the
intercept of a very steep segment (#448). So the side is asked of the solution x + `lo`: `lo` comes from the
residual b − A·x − A·`lo` in twice the precision, with what the intercepts and the sums of b leave out by rounding, solved with the same
factors until the corrections end. The start itself keeps x. The answer counts where the distance to the breakpoint
is above 16·ε²·Σ|yᵢ|·(|A|·|x| + |b|)ᵢ, with Aᵀ·y = c and cᵀ·x the voltage of the element, plus twice the last correction and the
rounding of `lo`. Elements for which it counts are tried first, then those that are at the breakpoint within the
rounding of their voltage. Where an element is still on the other side when nothing is left to try, W229 names it, also beside a dependent source, where nothing is tried ([ADR 0061](adr/0061-a-solution-of-twice-the-precision-tells-the-side-of-a-breakpoint.md)).

What remains:

- An arrester with a dead band beside a very large insulation can still start at the wrong breakpoint in the
  cases that [the check of the steeper segment](#the-dc-part) leaves: beside a dependent source, and where two or three
  arresters hold each other there. W229 names it in both where the solution of twice the precision tells it; else there is no warning. After 50 tries it can too, with W227; elements that are at their breakpoint use up tries as well, after the others.
  With two or more arresters at a wrong end the start can depend on the order of the components, also with an insulation (13 of 13,500 random circuits in 7 orders).
- An ungrounded dc system without a resistance to gnd, or whose potential only leakage currents decide, starts less exactly than others (#365).
  Without an inductor and without sums the dc solution is refined only from the first doubt on, so the error of one solution stays, without a warning. In 2,000 random
  systems with realistic values the currents of the arresters in the first row, which are leakage currents, were off by more than 1e-6 of the largest one in 16, and by 1.6e-5 at most.
- Where only capacitances hold the potential of a part to gnd, the rounding of its equations moves it by a little in every step
  ([parts with a floating island](#floating-parts)). An arrester at its breakpoint used to hide this, with a small current against the sign of
  its voltage; since #364 it does not. In one of 4,305 circuits the potential then moves by 3.1e-6 V per step of 10 µs (2e-8 of the voltage), as it did before
  with the breakpoint 5 % away.
- Rounding can put an arrester farther from its breakpoint than the 1e-12 of its table. It is not tried in the flatter segment then, and there is no
  warning: 6 of 13,500 random circuits, with segments from 3e-3 S on.
- A negative conductance that nearly cancels the insulation (1e-6 of it left or less, tried down to 3e-14, beside
  insulations of 10 kΩ and 1 MΩ and cables of 1 mΩ) stops with E206. Before, it started wrong without a warning
  where 1e-9 or less was left of 10 kΩ. From insulations of 100 MΩ on it starts right.
- Without an inductor, a system just inside the ratio of 1e9 is neither summed nor refined. It is off by
  3.3e-7 of the largest voltage at most in ordinary circuits, and by 5.0e-5 in the worst one found, with
  resistances of very different sizes.
- Resistances of a few nΩ that split nodes can still start wrong (the third circuit above: 8 % of the largest voltage,
  with W220) or stop with E208 at t = 0+. Join the nodes instead.
- In 9,000 dc circuits whose nodes resistances of 1e-9 Ω to 1e-5 Ω split, with sources of 1e6 V to 1e13 V, both kinds of error are
  more frequent. Compared with v0.39.2 and its corrections up to #412, 11 that were right stop (10 with E205, 1 with E200, at t = 0 or t = 0+): 9 of the 10
  and the E200 because a segment in doubt is no longer accepted, 1 because of the sums. And 808 that stopped complete without a warning, off by more than 1e-5 of the
  largest current. Counted by the voltages, 33 are off by more than 1e-3 of the largest, by up to 2 %, 18 of them only in the row at
  t = 0. In 10,000 circuits with ordinary values none stops that was right, and the 69 that newly complete are right in every row.
- A circuit with dependent sources and an element with a segment of constant current can start, without a warning, at voltages that
  are not a steady state (1 of 2,000 made with both: -0.328 V where +0.328 V is steady, which the run reaches after some seconds). It stopped with E206 before.
- Without any capacitor the steps that follow the start can still stop or drift (#393).

What the steps do about [a segment in doubt](#operating-points-within-a-stage) acts here only in part. An
element in doubt widens its own bounds and has the solutions refined, as above. The estimate of the
rounding of the equations, and its limit, belong to the common search, which the dc solution does not
have. Its [sums](#nodes-that-a-small-resistance-joins-and-that-little-else-holds) are its own: the inductors
are short circuits in it, and often hold the nodes that only the sums find at t = 0+, so it can have none where
t = 0+ needs them. The two corrections then follow each other. In 64 of the 3,202 circuits the dc solution alone was not enough,
since t = 0+ stopped with E208, and without the segments of constant current 28 of these started wrong
or not at all; with both, all 64 start right.

Large circuits needed up to 1.42 solutions for each segment, so the work grows with the tables: a
circuit of 201 nodes with 60,000 segments took 78,833 factorizations to its solution. With dependent
sources E206 remains more often where there is a steady state, also because the equations of the
segments on the way can be singular ([ADR
0027](adr/0027-constant-current-segments-in-the-dc-solution.md)).

In the iteration a piecewise-linear resistor moves to the segment of its dc voltage, a diode to
the state of its voltage and current (below 1e-13 of the largest of its connected set they
count as 0, without inductors below 1e-9), the overvoltage of an electrolyzer stack to the line
through its current (Newton's method, a step across zero current stopping at zero), and the
dc side of a converter draws the constant power P_dc that the
sources of the converter deliver in the phasor solution, Σ Re(E_k (−I_k)*) over the
phases (the power at the bus plus R·|I|² of the reactor, which `<name>.p_dc` gives at
t = 0), linearized by Newton's method, i = 2P/v₀ − (P/v₀²)·v, from the rated dc voltage until
v changes by at most 1e-13. At 99.9999 % of the largest power that the dc side can give, the
voltage is right within 1e-12, with and without an inductor there; at 100.01 % the solution
fails (E206).
Where P_dc can be drawn at two voltages (V(E − V)/R = P_dc from a source E behind R) the
iteration from the rated voltage mostly ends at the higher one (above); a voltage at or below a tenth of
the rated one, where the controls divide by that tenth, is not taken, and the solution
then fails with E206, as does a direct current into a part that only capacitors reach
(above). The dc current source starts at
P_dc/V_dc, so the first step does not ramp it from 0, and when modulation_limit·V_dc/2 is
below the peak of its source in the phasor solution, W293 says that the source starts at its
limit.

The run is compared with the sum: the node voltages of the dc part with their dc value
plus the sine. Every connected set is compared for itself, relative to its largest dc value or
amplitude of the sine, and the largest ratio counts: the voltage of a circuit is no scale for
another one. Where inductors hold a whole set at 0 V dc there is no such value, and the
departure is relative to 1e-3 of the voltage that the largest current of an inductor gives across
the smallest resistance at a node (5 A into 10 Ω ∥ 1 mH: W220 from 50 µV on; in a set without
resistances, 1e-3 of the largest L·i/h), and to at least 1e-12 of the largest dc voltage of all
sets. That value is only for a set without a voltage of its own: a set whose voltage is above
1e-3 of the largest one of the sets that capacitors join to it, and above 1e-9 of the largest dc
voltage of all sets, of the voltage that its largest inductor current gives across its smallest
resistance and of the largest L·i/h of its inductors (below that, it is the rounding of the dc
solution: it reached 2.5e-8 of the second where a large inductor carries a large current, and
2.8e-14 of the third), is compared with its own
voltage, however far below that value it is (400 V of a link whose only resistance is a bleeder
of 1 MΩ, beside 2e9 V of 2 kA across it). A set that a dependent source drives (a `vcvs` or
`ccvs` at its output, or a `vccs` or `cccs` into it) is compared with its own voltage, which is
what the gain gives from what the source reads, and with at least 1e-5 of the gain times the
scale of the rounding of what it reads: for a voltage, the largest voltage of the sets that
capacitors join to the read nodes; for a current, the largest inductor current of the sets that
capacitors join to its sense port; a current across the largest conductance of a node of the set;
through chains of sources (for a current that a source before drives into the set of the sense
port: its `driven` scale times the conductance at the nodes of the port, the smaller of its two
nodes, as the rounding of that scale can drive this current through the port; the largest
conductance of the set would let one small resistance beside the port hide every departure, and
a link of only capacitors or inductors is not followed; in a loop of sources the scale can grow
with each pass). A source that reads 0 V or 0 A dc (the current of a link capacitor, the
voltage behind a blocking capacitor) drives its output from that rounding, up to 5e-10 of the
scale in the circuits of #147 (W220 comes from 1e-8 on). A source that reads a small value beside a
large one has the same floor: a `ccvs` of 1 kΩ that reads 10 mA beside 2 kA gives 10 V and is
compared with 20 V, so its output can leave its steady state by up to 0.2 % without W220. A
set that only capacitors join to another one (the node between the capacitor and the
resistor of a snubber, a trap, a damping branch) is at 0 V dc too where a resistance holds it
(without one it starts at the charge 0 of its capacitors where another element joins its nodes,
and at 0 V where only capacitors touch it, above), and the rounding of the voltage
on the other side of the capacitor moves it: by up to 8.5e-6 of that voltage in 6000 such
circuits with up to 5 mF and steps of 1 to 50 µs. The departure of a set is therefore relative to
at least 1e-2 of the largest dc value or amplitude of the sine of the sets that capacitors join to
it (W220 from 1e-5 of that voltage on, which can be some percent of the voltage of a low-voltage
circuit beside a high one; [model.md](model.md#steady-state-initialization) has the limits). Where
those have no voltage either, the least value of the
one that inductors hold at 0 V dc counts for it too. A rectifier on C ∥ R starts at √(−P_dc R)
within 1e-9 and its dc voltage then moves by about (ωh)²/8 (1.1e-6 at 10 µs), the error
with which the averaged source follows its signal; the controls of the converter move the
power the same way at the ac side.

### Currents that a source dictates

The current of a capacitor connected directly across a voltage source is C dv/dt of a
prescribed voltage (the circuit equations are then of index 2, as for an inductor in
series with a current source). The trapezoidal rule gives it to second order. 2S-DIRK gives
it to first order only: with exact stage values y(t + γh) and y(t + h), its last stage
derivative (Y2 − y0 − h(1 − γ)f1)/(γh) differs from y′(t + h) by
h·y″·(1 − 3γ + γ²)/(2γ) = h·y″/(2√2), a relative error of ωh/(2√2) for a sine
(1.1e-3, or 0.064°, at 50 Hz and h = 10 µs). The voltages, and the currents of branches with
any impedance in series, stay of second order. Other programs that use 2S-DIRK show
the same error. A source impedance or the trapezoidal rule avoids it.

The dual index-2 case behaves in the same way: at a node connected only to inductive
branches and an ideal current source, the node voltage is determined by the derivative of
the injected current, so 2S-DIRK has a first-order voltage phase error of ωh/(2√2) while
the trapezoidal rule stays second order. Where a shunt with negative conductance and
capacitive susceptance is converted (such as in a PowSyBl network), keeping the capacitive
reactive power as a constant impedance (`three_phase_load` with `active_power_mw: 0`) and
representing only the negative active part as a current source avoids creating such a node
and restores second-order accuracy.

Only circuits with a sinusoidal steady state qualify: sine sources of one frequency without
offset (a dc source of 0 is allowed), no diodes and no controlled switches (E180 to E182).
The steady state of a circuit with diodes is periodic but not a sine; it has no phasor. Such
circuits start from rest and run into their periodic steady state.

In format `"0.7"`, individual circuit components can be marked `"initialization": "exclude"`
to omit them from the phasor solution while keeping the rest of the circuit in steady state
(E180–E182 and W240 do not apply to excluded components; E183 rejects excluding all
components or disconnecting or ungrounding the remaining included subcircuit, and W185 warns
when a series or multi-bus component is excluded so only shunt branches are omitted
unintentionally). In the phasor
solver, excluded elements skip `phasor_singular`, `stamp_phasor`, `rhs_phasor`,
`init_from_phasor` and `steady_state_warning`, and report zero phasor current. Any untouched
unknowns in the complex system—private inner or auxiliary unknowns of excluded elements and
nodes connected only to excluded elements—receive unit diagonals (`X = 0`), while the
remaining included subcircuit is solved as usual. At t = 0, excluded elements start with zero
state (or their own `initial_*` parameters) and enter the time-domain circuit from the first
time step (t = 0+).

In format `"0.19"` a component with `"initialization": "zero_state"` is solved with the rest
(`init_from_phasor`, and `init_from_dc` on the dc part), and then `Element::zero_state` sets its
states to 0: the current at the start of the step and its derivative of the previous stage of
an inductor and of the branches of a `coupled_rl`, the voltage and its derivative of a
capacitor, the same states (current or flux, voltage or charge, as `keep` says) of a
`controlled_inductor` and a `controlled_capacitor`, whose values stay those of their signals
(under a constant signal they give the fixed components to the bit in the test), the fluxes and the voltages of the capacitances of a `voltage_dependent_load`
(whose window of the voltage keeps the steady state of its terminals). Nothing else changes:
the solution at t = 0+ (`sim/start.rs`) takes the step of the current as it takes any initial
state that does not agree with the circuit, and under the trapezoidal rule the run starts with
its usual small steps of the backward Euler method. A node at which that step finds only
inductances has no solution in the limit h → 0: the voltage there is L Δi / h. The validation
looks for it (W187) on a graph of the circuit at t = 0+ in which resistances, capacitances,
voltage sources, switches closed at t = 0+ and converters join their nodes, the ends of lines
are joined to gnd, and inductances, transformers, machines, current sources, faults, open
switches (whatever their off resistance), diodes, controlled switches and thyristors join
nothing: the two ends of every inductance of the component must be in one connected set, or
both in the set of gnd (a star point that only the component reaches counts with its other
ends). A switch is in the state that its actions at t = 0 give it (`open_time_s` or
`close_time_s` 0, a `command` from a `constant` block; issue #179), an opening at a current zero
taken as done and a closing at a voltage zero as not yet done.

The dual is a capacitance of zero state whose voltage steps to 0 while other capacitances,
voltage sources and closed switches hold it. The limit h → 0 then exists, but its first
instant is an impulse: the charge C Δv moves at once. The solution at t = 0+ under 2S-DIRK is
one backward-Euler step over eps = 1e-6 h, which shows the impulse as the current C Δv / eps in
the row at t = 0; the trapezoidal rule takes it up in the first of its two negligible steps.
The validation looks for it (W188, under 2S-DIRK) on the graph of the ideal branches at t = 0+:
the capacitances of the components of zero state (they step), the capacitances, ideal voltage
sources (also the outputs of a `vcvs` and a `ccvs`) and the shunt capacitances of a `pi_line`
(to gnd) that hold a voltage that is not 0, the branches at 0 V (the capacitances of a component
of `exclude` from rest, also the shunt capacitances of a `pi_line`), and the short circuits (closed switches without a resistance and the
sense ports of a `ccvs` and a `cccs`), whose ends are made one node. The sum of the voltages
round a closed path of these branches is 0 before the step; after it, the branches of zero state
and at 0 V are all at 0 V, so the sum is 0 only when no branch of the path holds a voltage that
is not 0. Two branches lie on a common simple cycle exactly when they are in
one biconnected component of the graph (Whitney), found with the iterative lowpoint algorithm of
Tarjan, so a capacitance of zero state that is in a biconnected component with a branch that holds
a voltage is reported, however many capacitances of zero state the cycle runs through: two in
series, a star whose point is grounded by a resistance, or a delta. Two cycles that share only one
node are two components.

A synchronous machine with `"initialization": "operating_point"` keeps, in `init_from_phasor`,
the rotor, the field voltage and the torque it was given from `operating_point` when it was
built (the start of `"initialization": "none"`, the expressions of [Start](#start) with the
terminal values of `operating_point`), and takes from the phasor solution only the phase
currents of its branch Ra, X and their derivatives, and the guess of its dq currents (the
positive sequence of the solved currents in the frame of the rotor angle of the operating
point). The phasor solution itself is that of `"include"`: the machine is the source behind
Ra + jX with the internal voltage E of `operating_point`. The phase currents are states and
the first row is solved over a negligible interval ([Start of the run](#start-of-the-run)), so the terminal voltage
at t = 0 is that of the phasor solution whatever x″d and x″q: in the test it is that of
`"include"` to the bit, with x″d = x″q and with x″d 0.23, x″q 0.25. What differs is the
subtransient internal voltage E″ of the rotor fluxes: with x″d ≠ x″q it differs from that of
`"include"` by (x″d − x″q)/2 times the difference of the stator currents to those of the
operating point, and the two starts part from the first step on.

### From a power flow

The Python converter (`openkeito.pandapower`) does not pass a power-flow solution to the
solver. It chooses the component values so that the phasor solution above is the power
flow, which needs no new method and keeps the model self-contained. A power flow fixes, at
every bus, the voltage V (phase to neutral, from `vm_pu`, `va_degree` and the rated
voltage) and, for every injection, the complex power S. Then:

- a source with internal impedance Z delivers I = conj(S/(3V)) at V when its internal
  voltage is E = V + Z·I;
- a load takes S at V when it is the constant impedance with that S at |V|
  (`rated_voltage_kv` = √3|V|);
- a current injection I = conj(S/(3V)) delivers S at V.

With these, the bus voltages of the power flow satisfy the nodal equations of the network,
so they are the phasor solution as long as the branches are modelled as in the power flow.
pandapower's are: nominal pi lines (one section, shunt capacitance halved at each end),
transformers as a T circuit with the series impedance u_k referred to the tapped rated
voltage of the low-voltage side and the magnetizing admittance in the middle (conductance
from P_fe; susceptance −√(Y_m² − G²) with Y_m from |i_0|), the tap changing the rated
voltage of its side and the phase shift added to the ratio, and bus-bus switches with
`z_ohm` > 0 as impedances of R/X = 2 [Thurner]. The converter writes the same values into
`pi_line` (one section), `three_phase_transformer` (whose leakage halves and magnetizing
branch form the same T) and `coupled_rl`. What remains is the convergence tolerance of the
power flow (pandapower: 1e-8 MVA mismatch), which is what the tests see: about 1e-10 pu in
voltage and 1e-8 relative in branch power for case9, case39 and case118 [Zimmerman].

Zero-sequence and generator data that a power flow does not need are assumed and listed as
warnings (see [python.md](python.md#from-a-power-flow-pandapower)). They do not change the balanced steady state, only the response
to unbalanced disturbances and the short-circuit level.

The PowSyBl converter (`openkeito.powsybl`) writes IIDM's equivalent circuits, checked
against OpenLoadFlow's terminal flows to rounding (1e-15): a line is the pi circuit R + jX
with the shunts g1 + jb1 and g2 + jb2; a two-winding transformer is an ideal ratio
ρ·e^{jα} at side 1 followed by the magnetizing g + jb and the series R + jX on the side-2
voltage (at the current tap: ρ, α, R, X, g and b of the tap step); a three-winding
transformer is three such legs, each with the ratio rated_u0/rated_ui (times its taps) at
the network bus, meeting at a star node; a dangling line has its whole shunt at the
network bus and the boundary's constant p0 + jq0 at its far end [PowSyBl]. OpenLoadFlow
stops when the mismatch is below 1e-4 per unit per equation and leaves up to 1 MW at the
slack bus by default; both are far above the rounding of the phasor solve. The converter
therefore runs the load flow with 1e-10 and 1e-6 MW, without distributed slack and with
the largest generator as slack, and gives what the reported terminal flows still leave
unbalanced at a bus to a generator there (or to a current injection): the load-flow
voltages then satisfy the nodal equations of the model exactly (differences of 1e-12 pu
for the CGMES MicroGrid BE and NL configurations and IEEE 14 to 118).

IIDM puts the magnetizing admittance of a transformer directly behind the ideal ratio,
before the series impedance; `three_phase_transformer` has it in the middle of the leakage
(a T circuit). The converter therefore keeps IIDM's circuit with a
`three_phase_ideal_transformer`: with the T circuit in its place the bus voltages move by
an amount in proportion to the magnetizing admittance (6e-5 pu for the Eurostag example).

IIDM's load flow does not turn the voltages by the phase-angle clocks of the transformers,
and by default neither does the model. With `phase_angle_clocks="rotate"` the converter adds
−30°·n to the angle of the ideal transformer of a two-winding transformer with clock n
(side 2 lags side 1; for a three-winding transformer, at the ideal transformer of leg 2 or
3, whose bus lags the star node). The ideal transformer turns the positive sequence by its
angle and the negative sequence by minus that, which is what a transformer of that vector
group does to them [IEC 60076-1]; the zero sequence is handled as below. The buses and
star nodes form a graph whose edges are the branches connected at both ends; in every
connected part the bus with the highest nominal voltage keeps its load-flow angle, and
every other bus gets the sum of the clocks on the way to it. Turning all voltages and
currents of a zone by one angle leaves its nodal equations as they are, so the turned load
flow is the phasor solution (differences of 1e-12 pu for the Eurostag example, IEEE 14 and
MicroGrid BE; `python/tests/test_powsybl_clocks.py`). A loop whose clocks do not add up to
a multiple of 12 has no such solution and is refused. A phase tap changer's angle is in
IIDM's load flow already and stays in the ideal transformer beside the clock. For a
line-to-ground fault behind a Dyn1 and a YNd11 transformer, the phase voltages and currents
agree with symmetrical components (positive sequence turned by +θ, negative by −θ of the
zone) within the 5e-4 of the blocking factor below; the generator currents are in the
proportion (1, 0, −1), agreeing to 2e-6, in place of the (2, −1, −1) without clocks. The
ground-fault response. Where both sides are known grounded stars (`Y_GROUNDED`) and the
clock is 6 (YNyn6), the ideal transformer sets `zero_sequence_inverted: true` so the zero
sequence is inverted ($-v_1/v_0$) as well, without a warning; unknown connections or clocks
other than 0 and 6 warn and treat the zero sequence as YNyn0.

Short-circuit data (IIDM's Fortescue extensions, the short-circuit attributes of a CGMES
equipment file, or values of the caller) change the zero sequence only, by parts that the
positive and negative sequence do not see, so the agreement with the load flow stays
[Anderson, Grainger]:

- A series branch (line, transformer impedance) is a coupled RL branch with its own Z0.
  Where a winding lets no zero-sequence current through (a delta, a star without a grounded
  star point), Z0 = 10⁶·Z1 stands for the open circuit: the error of a zero-sequence
  impedance Z at a bus is |Z|/(10⁶·|Z1|) of itself for each such branch there (up to
  2.2e-4 in the test: 1.6e-4 at a generator grounded through 6 Ω beside a blocked
  transformer of 0.04 Ω), and the factor does not cost accuracy at the start (see
  [Coupled RL branches](#coupled-rl-branches)).
- A shunt y1 with the zero-sequence admittance y0 is a star y0 to gnd and a star y1 − y0 to
  a star point of its own: in the positive sequence the star point stays at 0 V and the two
  add up to y1; the zero sequence sees y0. y0 = 0 (a magnetizing branch with free fluxes,
  or behind a winding that is not a grounded star) is the second star alone. A magnetizing
  branch that carries zero-sequence current has y0 = 1/(j·x_m) when the extension gives the
  zero-sequence magnetizing reactance `xm`, and y0 = y1 otherwise.
- The delta winding of a YNd transformer short-circuits the zero sequence of the star side
  through the transformer's impedance. The model has that as a bank of three ideal
  single-phase units in YNd (`three_phase_transformer` without magnetizing branch, nothing
  connected to its delta, one corner of it at gnd), whose leakage is Z0 + 3·Z_g: balanced
  voltages induce delta voltages that add up to zero, so no current flows; a zero-sequence
  voltage drives a current around the delta that only the leakage limits. It sits behind
  the ideal ratio of IIDM's circuit for a delta at side 2, at the bus of side 2 for a delta
  at side 1, and at the star node for a delta leg of a three-winding transformer.
- Grounding impedances Z_g carry three times the zero-sequence current and are added as
  3·Z_g to the zero-sequence impedance of their winding or generator; a generator that is
  not grounded has its star point on a node of its own.

The test builds the positive- and zero-sequence nodal admittance matrices of the Eurostag
example by hand for three pairs of connections (Dyn + YNd, YNyn + YNyn, Yyn + YNy), and
compares the impedances at every bus with the frequency scan and I = 3V/(Z1 + Z2 + Z0 + 3R_f)
with the steady state of a line-to-ground fault through R_f: the positive sequence agrees
to 1e-9, the zero sequence and the fault current within the 5e-4 that the blocking factor
allows.

The units of the short-circuit attributes of a CGMES file depend on its version: r0, x0,
r2 and x2 of a synchronous machine are per unit in CGMES 2.4.15 and in ohm in CGMES 3.0
(the resistance r is in ohm and the saturated reactances are per unit in both), by the RDF
schemas of the two versions. The converter tells the versions apart by the CIM namespace
of the file.

The OpenDSS converter (`openkeito.opendss`) takes the branches from the engine itself:
every linear element's primitive admittance matrix Yprim (in siemens, between the
conductors of its terminals) is the matrix the power flow solved with, and the converter
writes components whose admittance is that matrix: a transformer of two windings as one
single-phase transformer per phase on the nodes of its windings (of three windings: per phase
the star equivalent of the three short-circuit reactances, X_H = (X_HL + X_HT − X_LT)/2 and
its permutations, as three two-winding transformers around an internal node, which has the
same Yprim as long as no star branch is negative [Grainger, Stevenson]), and what Yprim adds to the
transformers (magnetizing and the small anti-float conductance) as the difference of Yprim
with and without them, split into branches (the off-diagonal entries between conductors,
the row sums to ground). Loads and injections are the currents of the power flow at its
voltages, as above. The test drives every converted element with the power-flow node
voltages and compares its currents with Yprim·V (linear elements) or with the power-flow
currents (loads and injections): within 2e-7 of max|Y|·max|V| on the IEEE 123-node feeder,
and the node voltages within 1.6e-9 pu, at the engine's tolerance of 1e-10 [Dugan].

Schedule times are RFC 3339 date-times with an offset, converted to seconds since
1970-01-01 UTC with the days_from_civil algorithm [Hinnant] to check their order.

### From one power flow to the next

A transition (`openkeito.transition`) starts from the power flow of one time of a schedule
and ends at that of another. The converter is run on the network at both times, and the two
models are compared component by component; no power-flow solution is passed to the solver
here either. Every device gets, as a function of time, the input that the second power flow
asks of it, so that the end is a steady state of the model that has the bus voltages of the
second power flow, as the start has those of the first:

- **Machines.** The excitation system and the governor are control blocks
  (`add_machine_controls`): E_fd = K_A (V_ref − V_t)/(1 + sT_A) within its ceilings
  [IEEE 421.5, type ST1A without stabilizer; Kundur, chapters 12 and 13], and
  valve = (P_ref − (ω − 1)/R)/(1 + sT_G) within its limits, P_m = valve/(1 + sT_CH),
  T_m = P_m/ω [Kundur, section 11.1]. Their references are the values that hold t = 0
  (`initial_value` blocks of V_t + E_fd/K_A and of T_m, which the machine gives from its phasor
  solution) plus a change. The steady state of the machine for a power-flow point (P, Q, V)
  gives the inputs it needs there [Kundur, section 3.6]: with I = conj(S/V) and
  E_Q = V + (R_a + jX_q)·I on the q axis, E_fd = v_q + R_a·i_q + X_d·i_d and
  T_m = P + R_a·|I|². The load reference moves by T_m(b) − T_m(a), and the voltage reference by
  (V_b − V_a) + (E_fd(b) − E_fd(a))/K_A: the second term is what a proportional regulator needs
  to end at V_b and not at V_b minus its error. Without saturation these are exact, so the
  machine ends at the second power flow when the rest of the network does.
  A power system stabilizer of the form of [IEEE 421.5] type PSS1A, with the speed as its
  input and without the transducer lag and the torsional filter, is added to the voltage
  reference unless `pss=False`:
  V_s = K · sT_W/(1 + sT_W) · (1 + sT_1)/(1 + sT_2) · (1 + sT_3)/(1 + sT_4) · (ω − 1) within
  its limits, with values of a stabilizer for a thyristor exciter [Kundur, chapter 12]
  (K = 9.5, T_W = 1.4 s, T_1 = 0.154 s, T_2 = 0.033 s, no second stage, limits ±0.1 pu;
  these values have not been checked against the book). The washout makes its output 0 in
  any steady state, so the start is the power flow as before. It is made of a
  `transfer_function`, `lead_lag` blocks and a `limiter`. A machine with less than 10 % of
  its rating as active power at every time gets none: the stabilizer reaches the torque in
  proportion to the load, changes the damping of an unloaded machine by 0.03 1/s only, and
  made the small synchronous condensers of case118 swing more than without it.
- **Converters.** The power references are signals that go from the powers of the first
  power flow to those of the second.
- **Loads.** A load is the impedance that takes its power-flow power at its power-flow
  voltage, at each time: G + jB = (P + jQ)/V². What both times have in common stays connected
  (the smaller conductance, and the smaller susceptance when the signs agree); the rest is
  switched out or in through ideal switches, in `load_steps` equal parts at the midpoints of as
  many equal parts of the ramp. All loads change a little whenever the voltages do, because the
  schedule fixes their powers. The switches open at the current zeros of their phases.
  A part behind an open switch is all that ties its node to ground. An inductance L alone does
  not do so in the first part of the first step, where it counts as h/(10⁶·L): below the
  threshold of the solver, 10⁻¹³ S, from L = 10⁷·h on (500 H at 50 µs, a part of less than
  0.63 Mvar at 345 kV). Such parts appear when only the active power of a load is scheduled:
  its susceptance Q/V² then moves a little with the voltage, against its conductance. Every
  part with an inductance therefore has at least 1 W of active power (8·10⁻¹² S at 345 kV),
  and a change of less than 1 W per part is left out; both are 10⁻⁶ MW against the 10⁻³ MW at
  which the end of a transition agrees with the power flow.
- **Sources.** An external grid behind its impedance Z has E = V + Z·I at each time. It becomes
  a `three_phase_controlled_source` behind the same Z whose voltage is written by a `dq0_to_abc`
  block on the angle ω₀(t + h), with d + jq = √2·E going from the one value to the other in a
  straight line of the complex plane; the angle is one step ahead because a controlled source
  follows its signals one step late. The grid stays at the rated frequency: it is the angle
  reference of both power flows.
- **Breakers.** A branch that is in service at one time only gets ideal switches at both ends
  and a leak of 1 W to ground behind them, so that an isolated branch keeps defined voltages.
  A machine that stops is tripped by a breaker at its terminals, with its load reference going
  to zero at the same instant; one that starts is in the model from t = 0 at no load and at the
  voltage that its bus has in the first power flow. When a bus-bus switch joins or splits
  buses, one breaker joins or splits the two nodes.
- **What does not move.** The ratio of a transformer is a constant of the model, so a tap
  change keeps the first value; current injections keep theirs. Both are warnings, and the end
  then differs from the second power flow.

Without a source the network is an island: the load references still move by T_m(b) − T_m(a)
of each machine, the slack machine of the power flow included, so the powers balance at the
rated speed in the second state and the droop leaves no frequency error beyond what the
voltages at the loads leave.

The time axis of the schedule is not that of the run. The set points move over a ramp time
given in seconds (or the change of power over a rate), after `start_time_s` of steady state
and before `settle_time_s`. A schedule with `"interpolation": "step"` says nothing about how
its values get from one time to the next, so any ramp is a choice of the caller; with
`"linear"`, `ramp_time_s="schedule"` takes the real time between the two times, which may be
any two times within the schedule, and the values that only step (`in_service`) then change
at the end of the ramp.

**More than two times.** `build_sequence` (the converters' `transition(times=[...])` and
`run_transitions(chain=True)`) takes the conversions of n times and makes one model. The
time axis is `start_time_s` of steady state and then, for each interval, its changes and
its settling time; the interval k + 1 begins at the grid point nearest to the end of the
last change of interval k plus `settle_time_s[k]`. The time between two times of the
schedule is not run.

- A set point is one function of time through all its values. A machine's references move
  by T_m(k) − T_m(1) and (V_k − V_1) + (E_fd(k) − E_fd(1))/K_A, the values of each time
  against the first, so every time is reached as the second time of a transition between
  two is.
- A load is G_k + jB_k at time k. The conductance, the inductive and the capacitive
  susceptance are each a sequence of levels. What lies below the lowest level stays
  connected. The slice between two neighbouring levels is connected at the times whose
  value reaches the upper one; slices that are connected at the same times form one part,
  which is switched in `load_steps` equal parts. For two times these are the common part
  and the parts that go out and come in.
- A switch closes once and opens once. A part or a branch that is in service at several
  separate spans of times has one set of switches per span, in parallel (one set serves
  "open, then closed again").
- A machine that starts at time k is in the model from t = 0 at no load; until then its
  voltage reference follows the voltage that its bus has in each power flow. A machine
  that stops and returns to service re-synchronizes while its breaker is open using its
  governor and excitation system (`abc_to_dq0` against the live bus voltage magnitude and angle
  error $\operatorname{atan2}(-d, q)$ with lead-lag synchronizing torque, releasing back to the
  normal governor and AVR when the breaker closes); re-synchronizing without both controls is
  refused (`E700`).
- Transformer tap ratios (`tap_changes`) and coupled series impedances (`impedance_changes`) step
  at the interval switching instants (`t_switch`), scaling linear magnetizing currents and
  saturation curves to keep the core flux per turn continuous across HV tap changes.

`measure(..., time=k)` compares the run at the end of the settling time of time k with the
power flow of that time. A run through all times differs from the runs of the intervals in
what the interval before has left: each interval on its own starts from the exact steady
state of its first time.

**Ratings for a transition.** A generator without a rating is rated by `machine_rating_for`
for all times of the transition: its largest apparent power is 85 % of the rating, and the
reactive power it absorbs at most 85 % of V²/X_d of the rating. The second rule keeps the
field voltage of the steady state positive: without active power E_fd = V − X_d·(−Q)/V,
which is zero at −Q = V²/X_d. Rated by the first time alone, a machine whose output grows
hits the upper limit of the governor valve (1.1 pu) and does not reach the second power
flow. Time slices rate a machine by their one time.

`measure` reads the bus voltage magnitude from the three phase voltages of one recorded
instant, |V| = √(v_a² + v_b² + v_c²) (line to line, rms), and the angle from their space
vector against ω₀t. Both are exact for balanced sinusoidal voltages, need no window and work
with any thinning of the output; a dc component after a switching action shows as a ripple at
the fundamental frequency. Angles at the end are compared between buses, so that an island at
another frequency compares as well.

Tests (`python/tests/test_transition.py`, `test_pss.py`, `test_transition_chain.py`,
`test_transition_ratings.py`), at 50 µs unless said:

| Case | Compared with | Difference |
|---|---|---|
| Step of the load reference of a machine alone on a load (555 MVA, H = 4 s, typical governor) | Δω = ΔP_ref/(s·D(s)), D = 2H·T_G·T_CH·s³ + 2H(T_G + T_CH)s² + 2Hs + 1/R, by partial fractions | 1.8e-5 of a peak of 3.3e-3 (0.6 %) at 100 µs, 2.0e-5 at 50 µs: the transfer function takes the electrical power as constant, and it moves by 0.5 % of the step with the voltage. Final value R·ΔP_ref within 1e-3 of it |
| Step of the active power reference of a converter in a strong grid (τ = 1 ms) | first-order lag 1 − e^{−t/τ} | 2.2 % of the step at 50 µs, 1.1 % at 25 µs (the dead time of one step; bound 0.74·h/τ) |
| Ramp of the same reference over 20 ms | response of the lag to the ramp | 5.9e-4 MW of 0.6 MW at 50 µs, 2.9e-4 at 25 µs (below the ramp of one step) |
| Start of a transition (case9, case39, a ring with all kinds of elements, IEEE 14 from PowSyBl) | power flow of the first time | 1e-15 to 3e-10 pu, as for time slices; before the change the magnitudes stay within 9e-6 to 7e-5 of their first value (bound (ωh)²) |
| End (same cases, governor time constants 0.02 and 0.03 s, 4 to 10 s after the change) | power flow of the second time | 9e-6 pu, 4e-4° to 1.3e-3°, 2e-3 to 0.016 MW: the error of the time step, as before the change |
| End with the sources held (case9) | the same | 5e-4 pu: the internal voltage of the grid differs by 0.11 % between the two power flows |
| An island of two machines | 50 Hz at the end | 2e-9 Hz of swing; voltages within 2e-7 pu |
| Parallel and sequential runs | each other | equal bit for bit |
| Swing of a machine against an infinite bus (555 MVA, 0.9 + j0.3 pu through 0.02 + j0.65 pu, regulator gain 200), 100 µs | eigenvalue of the system linearized in the test (Park's equations with the stator and line transients, 12 states) | without stabilizer +0.601 ± j7.358 1/s (unstable): 1.0e-4 of the frequency, 2.3e-4 1/s; with it −1.206 ± j6.912 1/s (damping ratio 0.172): 4.7e-4, 2.1e-3 1/s. The step that starts the swing moves the operating point by this much |
| Step of the speed into the stabilizer | partial fractions of its transfer function | 2e-6 of the peak (bound 0.25·(h/T_2)²) |
| End with the typical governor, 10 s after the change | power flow of the second time | case9: 8.0e-6 pu, 1.1e-4°, 3.8e-4 MW with the stabilizer (7.8e-5 pu, 0.12°, 0.52 MW without); case39: 3.3e-6 pu, 2.9e-3°, 0.017 MW (4e-3 pu, 3°, 20 MW without) |
| case9, four times of an OPF plan in one run (typical governor and stabilizer, 10 s of settling each) | power flow of each time at the end of its settling time | 8.0e-6 to 9.7e-6 pu, 7e-5 to 1.2e-3°, 4e-4 to 4.7e-3 MW |
| The same run | the intervals as runs of their own, at the same times | 1.1e-9 pu and 1.7e-5 MW at most: what the interval before has left after 10 s |
| A load that rises and falls, a line that goes out and comes back, a machine that stops or starts at the third time (ring) | power flow of each time | 7e-6 to 9e-6 pu, 1.4e-3 MW |
| Two times given as a list | the transition between two times | the same model text; results equal bit for bit |

Without the stabilizer the swings of the machines against the grid decay slowly with the
typical governor (T_G = 0.2 s, T_CH = 0.3 s): at their frequency (0.8 Hz in case9) the
governor and turbine lag the speed by about 90°, and their torque cancels most of the
damping of the rotor windings. After a load step in case9 the swing shrinks by 0.70 every
2 s without governor, by 0.90 with the typical one, and to 0.07 over 4 s with the
stabilizer. Without it, case39 is still 3 MW from the second power flow 60 s after the
change. The typical values of the stabilizer are for a local mode near 1 Hz; a slow mode
between areas needs a longer washout. A reheat turbine and damping
(`machine_parameters={"damping_pu": ...}`) are not part of the typical controls.

## Frequency scan

`openkeito scan` assembles the same complex nodal matrix Y(ω) with every source set to zero
(voltage sources shorted through their branch rows, current sources open, three-phase sources
reduced to their internal impedance) and solves Y(ω) x = e_k for a unit current injected into
each requested node k. The voltages at the requested nodes form the columns of the bus
impedance matrix Z_bus = Y⁻¹ restricted to those nodes: self impedances Z_kk and mutual
impedances Z_jk. For a bus, the 3×3 block of its phase nodes is transformed to symmetrical
components, Z012 = A⁻¹·Z_abc·A, and the diagonal gives Z0, Z1 and Z2. The matrix is
factorized once per frequency. A frequency at which it is singular gives an empty row. A
lossless resonance at exactly a scanned frequency is usually not singular in floating point:
the admittances cancel within one entry to a rounding error, which alone fixes the impedance
([Solutions that rounding alone fixes](#solutions-that-rounding-alone-fixes)). Such a
frequency gives an empty row too, and both are named by W193.

Diodes and controlled switches have no state that a scan could know; they are taken as off
(their blocking resistance). Validation says so (W192) for every model that has a
`frequency_scan` and such components, so `validate`, `run` and `scan` report the same
warning once.

## Impedance by perturbation

The frequency scan solves the network with phasors, so it knows nothing of the controls: a
converter is an open circuit there. `openkeito.impedance` measures the impedance of a device
with its controls in the time domain instead, as one measures a converter on a test bench
[Sun 2009; Francis et al. 2011]: small sinusoids are added at its terminals, every run is
taken to its periodic steady state, and the DFT of the terminal voltages and currents gives
the transfer matrix at each frequency. The equations are those of the small-signal
(linearized) device at its operating point, and they rest on three assumptions: the device
is balanced (the 2 × 2 matrix at f_d then describes it; an unbalanced device couples f_d
with other frequencies, and what returns through the network shows in the matrix); the runs
reach a periodic steady state within `settle_s` (checked, below); and what that steady
state has at the measured frequencies is not a response to the perturbation (true for an
averaged model on a balanced network; the harmonics of a switching converter and an
unbalance are taken off with a run without perturbation, below). Beyond these, the errors
are those of the size of the perturbation, the length of the window and the integration of
the run.

**Set-up.** The components of the device are moved from `bus` to a bus of their own,
`<name>_dev`, joined to `bus` by one source per phase. With `injection="voltage"` (the
default) these are `controlled_voltage_source`s in series that carry the perturbation; with
`injection="current"` they are voltage sources of 0 V (ammeters), and `current_source`s from
`gnd` into `bus` carry it. The device voltage v (at `<name>_dev`), its current i (through the
series sources, into the device) and the network voltage v_n (at `bus`) are recorded at
every step. The series sources have the phasor 0 in the steady-state initialization; the
current sources are left out of it (`"initialization": "exclude"`, a shunt branch: the
phasor solution is that of the model without the perturbation). Control blocks that
measure `bus` (`measurement`, `three_phase_measurement`) move to `<name>_dev` when their
signal reaches a component of the device, directly or through other blocks (a name of a
block in any field of a component or of a block that one depends on); those of the rest of
the model, such as the controls of a compensator of the network, keep measuring `bus`, the
network side.

**Perturbation in the rotating frame.** The frame is θ(t) = ω₁t + θ₀, ω₁ = 2πf₁ the
fundamental and θ₀ the angle of the voltage at `bus` in the steady state (from a run of one
step), so that the d axis is that voltage. A perturbation at the dq frequency f_d on the d
axis, x_d = A cos(2πf_d t + φ), x_q = 0, is in phase k (shift s_k = 0, −2π/3, 2π/3), by the
inverse transformation of the `dq0_to_abc` block,

```
x_k(t) = A/2 cos((ω₁ + ω_d) t + θ₀ + s_k + φ) + A/2 cos((ω₁ − ω_d) t + θ₀ + s_k − φ)
```

and on the q axis the same with π/2 added to both phases: a positive-sequence component at
f₁ + f_d and one at f₁ − f_d (negative sequence at f_d − f₁ when f_d > f₁). Each sinusoid is
a `sine_wave` block (voltage: their sum is the signal of the series source) or a
`current_source` of that sine. The amplitude A is a fraction (`amplitude`, default 1 %) of the
peak phase voltage at `bus` (or of the peak current of the device) in the steady state.

**Two runs per frequency.** Each dq frequency is run twice, once with the perturbation on
the d axis and once on the q axis. The recorded phases are transformed to d and q with the
same frame (its angle from the positive-sequence fundamental of v over the window of the run
without perturbation) and the DFT at
f_d gives the phasors (peak, cosine reference) of v, i and v_n in each run. With the two runs
as the columns of 2 × 2 matrices,

```
Y_device(f_d) = [i_d-run  i_q-run] · [v_d-run  v_q-run]⁻¹                 (S)
Z_network(f_d) = −[v_n,d-run  v_n,q-run] · [i_d-run  i_q-run]⁻¹            (voltage injection)
Z_network(f_d) = [v_n] · [i_inj − i]⁻¹                                     (current injection)
```

the dq admittance matrix of the device (the current into it per voltage at its terminals)
and the dq impedance matrix of the network at `bus` without the device [Wen et al. 2016].
Measuring the dq impedance of a converter is the subject of [Francis et al. 2011] (that the
2 × 2 matrix takes two independent injections is said in a patent of the same authors; see
the references). The two runs only have to be independent: the matrix does not depend on
where the perturbation enters or on the impedance of the network, as both sides of I = Y V
are measured. The condition number of the voltage matrix is kept with the result (`condition`).
The matrices are those of real transfer functions, so the value at −f_d is the complex
conjugate of that at f_d.

**Window.** The DFT is taken over `window_s` (default 1 s) after `settle_s` (default 0.5 s),
with a rectangular window. All frequencies are rounded to multiples of the resolution
1/`window_s` in the dq frame, and the fundamental must be one too: the window then holds a
whole number of periods of every component (f₁ ± f_d, the fundamental, its harmonics), and
the DFT of the periodic steady state has no leakage. What leaks is the rest of the
transient of the start of the perturbation: settle for several times the slowest time
constant of the device (the integrals of the current control of a converter take the
resistive voltage with L/R = 95 ms; the default 0.5 s is 5.3 of them).

**Run without perturbation** (`baseline`, the default). One more run, without perturbation
and otherwise the same, is subtracted from every run with perturbation, phase by phase,
before the DFT. A steady state that has something at a measured frequency would otherwise
enter both columns of the matrices as if it were a response: the harmonics of a switching
converter (the 6k ± 1 harmonics of a six-pulse bridge at the dq frequencies 6k f₁), a
negative-sequence fundamental of an unbalanced network or device (at 2f₁), and in it the
relation of voltage to current is that of the network, not that of the device. For an
averaged model on a balanced network the subtraction changes nothing but the last digits;
for a device that emits 50 A of negative sequence (below) it removes an error of 125 % of
Z2 at 50 Hz. What the perturbation changes in the harmonics themselves (a switching
converter is time-periodic, not time-invariant) stays.

**Steady state.** The DFT assumes that every run is in its periodic steady state over the
window. The admittance is also computed from each half of the window (by least squares on a
constant and the sinusoids of the run, as a half need not hold whole periods), and `drift`
is the norm of the difference of the two matrices over the norm of the matrix. Above
`steady_tolerance` (default 0.05) at any frequency an `ImpedanceWarning` says that the runs
had not settled: a `settle_s` too short for the slowest loop, too large an amplitude for
`tones_per_run` (below), or a device that is not stable on the network of the model, whose
oscillation grows over the window. Below 2/`window_s` a half holds less than one period, and
the drift is not judged there. In the tests the drift of a stable device is 1.0e-2 at most
(the converter with its phase-locked loop at 80 Hz behind a short-circuit ratio of 5, eight
frequencies of 0.35 % per run; 7.3e-4 for the grid-following and 5.2e-4 for the
grid-forming converter, one frequency per run); behind a ratio of 1.5, where that converter
is not stable, it is 0.08 to 9 (median 1).

The floor of the drift of a stable device rises with the number of frequencies per run and
their amplitude, and does not fall with a longer `settle_s`. With `stability_frequencies`
(259 dq frequencies, 1 s window, 50 µs) behind a ratio of 5: eight of 0.35 % per run give
1.28e-2 for the grid-following converter (`grid_test/converter_device.json`) and 1.08e-2
for the grid-forming one (`grid_forming_device.json`), eight of 1 % 3.7e-2 for the
grid-following one; one per run gives 1e-3 or less (7.6e-4 and 5.4e-4 at 0.35 %, 2.2e-3 and
1.5e-3 at 1 %). A weakly damped mode of the device raises it further: the grid-forming
converter, whose admittance has a pole near 48 Hz that is less damped on a stiffer grid,
gives 9.8e-2 behind a ratio of 10 with eight of 0.35 % (at 82 to 84 Hz; 9.7e-2 after 2 s of
settling, 6.8e-3 with eight of 0.1 %, 1.5e-3 with one of 0.35 %) and 0.59 behind 20 (2.3e-2
with one per run). The threshold stays 0.05: lower the amplitude or the frequencies per run
when it is exceeded with a device that is stable.

**Several frequencies at once.** `tones_per_run` perturbs that many dq frequencies in one
pair of runs (a multisine [Pintelon, Schoukens 2012]) with the phases φ_j = πj(j − 1)/N of
[Schroeder 1970], which keep the peak of the sum low. A device that is not exactly linear
puts products of its frequencies into the other bins: of second order 2f_a and |f_a ± f_b|,
of third order 3f_a, |2f_a ± f_b| and |f_a ± f_b ± f_c| (those in which a frequency cancels
against itself, f_a + f_b − f_b, fall on its own bin as the distortion of a single sinusoid
does). The frequencies are therefore grouped (first fit, ascending) so that no product of
second or third order of a group falls on a frequency of the same group. Each frequency
keeps the amplitude `amplitude`, so the sum is larger; lower it with the number of
frequencies.

**Sequence impedances.** A real dq matrix M acts on the complex vector x = x_d + j x_q as
M₊ x + M₋ x̄ (complex transfer functions [Harnefors 2007]) with, from x_d = (x + x̄)/2 and
x_q = (x − x̄)/(2j),

```
M₊ = (M_dd + M_qq)/2 + j (M_qd − M_dq)/2,     M₋ = (M_dd − M_qq)/2 + j (M_qd + M_dq)/2.
```

A positive-sequence component at f is x = X e^{j2π(f−f₁)t} in the frame; a negative-sequence
one at f is the conjugate of a component at the dq frequency −(f + f₁). The direct terms of
the admittance are therefore

```
Y₁(f) = Y₊ at f_d = f − f₁,     Y₂(f) = conj(Y₊ at f_d = −(f + f₁))
      = (Y_dd + Y_qq)/2 − j (Y_qd − Y_dq)/2 at f_d = f + f₁,
```

and `Z1(device)` = 1/Y₁, `Z2(device)` = 1/Y₂: the sequence impedances as measured with an
ideal voltage at the coupled frequency [Sun 2009; Cespedes, Sun 2014], the diagonal of the
modified sequence-domain matrix [Rygg et al. 2016]. The off-diagonal term Y₋ couples f with
f − 2f₁ (the phase-locked loop makes it nonzero); it stays in the dq matrices. For the
network the same terms of Z are given. For a balanced passive network Z1 and Z2 are the
positive- and negative-sequence impedances of the frequency scan.

**Stability.** `generalized_nyquist` applies the generalized Nyquist criterion
[MacFarlane, Postlethwaite 1977] to the dq matrices of the device and the network
[Belkhayat 1997] (the impedance-based criterion of a grid-connected inverter in one sequence
is [Sun 2011]): with the device stable on an ideal voltage and the network stable on its
own, the two are stable when det(I + Z_network Y_device) has no zero in the right half
plane, that is, when its curve for s = jω, ω from −∞ to ∞, does not encircle the origin.
The curve for ω < 0 is the mirror image of that for ω > 0, so it is continuous through 0,
and the number of encirclements is (θ(ω_max) − θ(0) − Σᵢ arg(1 + λᵢ(ω_max)))/π, θ the
unwrapped angle of the determinant and λᵢ the eigenvalues of the loop, whose factors 1 + λᵢ
must lie in the right half plane at the highest frequency (as for a converter whose
admittance there is inductive or set by the delay of its controls, (1 − e^{−sh})/(sL)). The
frequencies must start near 0 and be dense enough that θ moves by less than π between two
of them: `stability_frequencies` gives every 1 Hz to 200 Hz and 60 up to 0.45/h − f₁. The
unwrapping cannot see a step of more than π, so an `ImpedanceWarning` names the two
frequencies of a step above 3π/4, or above π/2 where the chord between them passes nearer the
origin than the median of |det| over the frequencies, and says when the determinant at the
first frequency is more than π/4 from the real axis (it is real at 0); the result gives the
largest step and the offset (`largest_step_rad`, `start_offset_rad`). A large step far from
the origin is not in doubt: the grid-forming converter (`grid_test/grid_forming_device.json`)
has a weakly damped pole of its admittance near 48 Hz, and at 1 Hz spacing the angle steps by
1.65 to 1.86 rad from 48 to 49 Hz behind ratios of 1 to 10 (measured with eight frequencies
of 0.35 % per run; margin 0.83 to 0.97), on a loop where |det| is 7 to 750 against a median
of 2 to 37. Close to the critical point the curve passes the origin closely and its angle
turns fast: for the converter with its phase-locked loop at 80 Hz the step exceeds π/2 at
1 Hz spacing from 106 to 107 Hz, within 0.003 of the origin, where the margin is below about
0.003 (ratios of about 1.625 to 1.63; 1.44 rad at 1.62).

**Choices and their errors.** Measured against the frequency scan and against linearized
models (`python/tests/test_impedance.py`, below):

- *Time step.* The measurement is exact to 1e-7 (passive R-L ∥ C, 10 Hz); what differs from
  the scan is the integration error of the run, which grows as (2πfh)²: about (2πfh)²/24 with
  `"2s-dirk"` (6.6e-4 at 2 kHz and 10 µs, 1.6e-2 at 50 µs) and (2πfh)²/12 with the
  trapezoidal rule (1.4e-3 at 2 kHz and 10 µs). For 0.1 % up to 2 kHz take 10 µs.
- *Amplitude.* The products of the controls (powers, the division by the voltage, the
  rotation by the angle of the phase-locked loop) give an error that grows as the square
  of the amplitude. For the grid-following converter behind a short-circuit ratio of 5 at
  10 µs, Z1 and Z2 at the 30 frequencies of `frequency_grid(10, 1000, 30)` (without Z1 from
  45 to 55 Hz), compared as the largest |Z_a/Z_b − 1| of the complex values: 1 % and 0.5 % of
  the voltage differ by 1.4e-4 (9.3e-5 in magnitude), 1 % and 5 % by 0.44 %; Z1 at 49 Hz
  (the dq frequency 1 Hz, where the slow loops act) differs by 9.8e-4 and 3.1 %. Eight
  frequencies per run with 1 % each (`tones_per_run=8`, 17 runs instead of 119) are within
  0.13 % of the linearized model (8.7e-4 in magnitude, 0.055°) and 0.11 % of one frequency
  per run; groups of eight consecutive frequencies instead differ from one frequency per run
  by 4.1 % (products of second and third order on the other frequencies of the group). With
  0.25 % each the grouped ones are within 3.5e-4 of the linearized model, as one frequency per
  run is (the error of the integration), and within 7.0e-5 of one frequency per run.
- *Injection.* The series voltage is the default. A current injected at a bus that only
  inductances hold (a converter behind a grid equivalent) makes the voltage there the
  derivative of currents, which the integration gives only to O(h) within a step; the
  admittance of a converter at high frequency is itself of order h/L (its one step of delay,
  above), so the current injection misjudges it by 17 % at 1 kHz behind a short-circuit
  ratio of 5 (16 % at 5 µs, 18 % at 20 µs: not an error that a smaller step removes). With
  5 µF at the bus (a cable, a filter) the voltage is a state and the two injections agree
  within 0.3 %. For passive devices both agree with the scan (current: 2.0e-4 at 2 kHz and
  10 µs).
- *Frequency range.* Up to the Nyquist frequency of the step: f₁ + f_d < 0.5/h. Close to the
  fundamental (|f − f₁| of a few hertz) the device's slowest loops (voltage filter,
  phase-locked loop, frequency control of a grid-forming converter) need a window of several
  of their periods: the resolution 1/`window_s` must be below |f − f₁|.

**Linearized models of the converters** (`python/tests/linear_models.py`, per unit, in the
frame of the terminal voltage; the current from the converter into the bus is i, the device
admittance is −di/dv). Grid-following converter: the phase-locked loop dθ =
G(s) dv_q with G = (K_p s + K_i)/(s² + V K_p s + V K_i); in its frame dv^c = dv − jV dθ,
di^c = di − jI₀ dθ; the references i_ref = −(I₀/V) dv_d^c/(1 + T_v s) (powers over the
filtered voltage); the current control e^c = v^c + jx i^c + (K_p,c + K_i,c/s)(i_ref − i^c);
the source e = e^{−sh}(e^c + jE₀ dθ) (one step late, at the angle of the next grid point);
the reactor (r + x s/ω₀ + jx) i = e − v. Grid-forming converter without a filter: the droop
dω = −m e^{−sh} dp_v/(1 + T s) on the virtual power p_v = v^c · i_cmd of the last grid point,
dθ = ω₀ dω/s, dE = −n_q dq/(1 + T_q s), the reference circuit (x_t s/ω₀ + r_t + jx_t) i_cmd =
E − v^c, the current control as above following i_cmd, and the source e^{−sh}(e^c + jE₀(dθ +
ω₀h dω)). The structure is that of the dq model of [Wen et al. 2016]
with the one step of delay of these converters. Neither discretizes the controls; the
agreement therefore improves as h² (below).

**Verification** (`python/tests/test_impedance.py`):

- A balanced R-L ∥ C (resonance at 252 Hz) at a bus fed through an R-L: Z1 and Z2 against the
  frequency scan of the device from 10 Hz to 2 kHz (25 frequencies) within 6.6e-4 at 10 µs
  (magnitude and angle, as a complex ratio) and 1.6e-2 at 50 µs; the network within 2e-3 of
  0.5 Ω + j2πf·10 mH (3.3e-4 at 1031 Hz); with current injection within 2.0e-4 at 10 µs.
- The grid-following converter of `examples/grid_test/converter_device.json` (default
  constants, 0.8 per unit) behind a short-circuit ratio of 5: Z1 and Z2 from 10 Hz to 1 kHz
  (without 45 to 55 Hz) against its linearized model within 3.5e-4 in magnitude and 0.010°
  at 10 µs (the dq matrix within 4.1e-4 of its norm), and 0.91 % and 0.077° at 50 µs
  (matrix 1.1 %).
- The grid-forming converter of `examples/grid_test/grid_forming_device.json` (droop 5 %,
  20 ms) at 10 µs: within 9.6e-4 and 0.004°.
- The grid-forming converter with the default LC filter (`"filter": {"type": "lc"}`, the
  same device, format `"0.13"`) behind a ratio of 5 at 10 µs, Z1 and Z2 in per unit of
  21.78 Ω (no linearized model of the filter and its voltage control is written; halving
  the amplitude changes the values by 0.13 % and 0.08° at most, at Z1 of 100 Hz, whose dq
  frequency 50 Hz is that of a direct voltage in the phases, and 5 µs by 0.16 % and 0.5° at
  1 kHz):

  | f (Hz) | 10 | 30 | 45 | 55 | 70 | 100 | 300 | 1000 |
  |---|---|---|---|---|---|---|---|---|
  | \|Z1\| | 0.0696 | 0.0355 | 0.277 | 0.437 | 0.251 | 0.423 | 1.505 | 2.736 |
  | ∠Z1 (°) | −50.8 | 39.4 | 124.1 | 54.7 | 74.8 | 80.9 | 84.7 | 53.5 |
  | \|Z2\| | 0.195 | 0.278 | 0.351 | 0.400 | 0.476 | 0.631 | 1.796 | 2.593 |
  | ∠Z2 (°) | 69.5 | 75.6 | 78.2 | 79.5 | 80.8 | 82.4 | 82.6 | 55.2 |

  Z1 has a negative resistance below the fundamental (−50.8° at 10 Hz, 124° at 45 Hz), the
  power and frequency loops acting against the positive-sequence voltage there.
- Stability against runs: the grid-following converter with its phase-locked loop at 80 Hz
  (`examples/grid_test/converter_fast_pll_device.json`), measured once behind a ratio of 5 at
  259 dq frequencies (`stability_frequencies`, 8 per run: 67 runs with the one without
  perturbation), and the grid equivalent of X/R 10 at other ratios: the criterion turns
  unstable between ratios 1.6256 and 1.6257 (two zeros, near 106 Hz in the dq frame), the
  same measured behind a ratio of 10 and with one frequency per run (519 runs), and at 1.6259
  with the linearized model. In runs (a voltage step of 2 % for 20 ms, the swing of the
  power over the last 0.5 s of 3 s against that from 1.0 to 1.5 s) the oscillation decays at
  1.6266 and grows at 1.625: the two agree within 0.1 % (#56 asks for 10 %).
- The same pair of runs at any number of jobs gives the same matrices, bit for bit.
- Zeros of det(I + Z Y) of the linearized loop, found by Newton's method from the frequency of
  the smallest margin, lie in the right half plane exactly where the criterion counts
  encirclements (ratios 2 and 1.5).
- Products of second and third order (with 3f_a, 2f_a ± f_b and f_a ± f_b ± f_c) fall on no
  frequency of their own group (groups of 8 of 1 to 200 Hz and of `stability_frequencies`).
- The run without perturbation: a balanced R-L ∥ C that also emits 50 A of negative sequence
  at 50 Hz (current sources in the device), Z1 and Z2 at 50, 150 and 160 Hz against the R-L ∥ C
  within 1e-5; without the run Z2 at 50 Hz is off by 125 % and the others are not changed.
- The steady state: the converter with its phase-locked loop at 80 Hz measured behind a ratio
  of 1.5, where it is not stable, gives `ImpedanceWarning` (drift above 0.5 at 20, 106 and
  300 Hz); behind 5 its drift is below 0.01. The requirement file measures it behind
  max(10, the largest ratio) and judges the ratios alike in any order.
- `generalized_nyquist` warns of a step of the angle above π/2 near the origin (the
  converter with its phase-locked loop at 80 Hz behind 1.625 to 1.63, from 106 to 107 Hz)
  but not of one far from it (the linearized grid-forming converter behind 1 to 10, 1.66 to
  1.89 rad from 48 to 49 Hz), and of a first frequency far from 0; the plot leaves the
  backend of matplotlib as it is.

## Error of switching at grid points

With `"switching": "grid"` (the default up to format `"0.9"`) switching instants are grid points. The error of
such a run has two parts, which the tests measure separately
(`crates/openkeito-core/tests/power_electronics.rs`); the second part is what
[switching instants within a step](#switching-instants-within-a-step) remove:

1. **Integration error**: comparing with the exact solution of the same circuit (switches as
   resistors with two values, solved piecewise with matrix exponentials) for the switching
   instants the solver used. It is second order for both methods, right after the actions
   too: in a 10 kHz buck converter at h = 1 µs, 1.5e-6 A for 2S-DIRK and 1.2e-4 A for the
   trapezoidal rule, whose backward-Euler half steps after the 40 actions dominate
   (40 · h²/4 · |i_L''|).
2. **Switching-time error**: an instant moves to the next grid point.
   - PWM: the comparator is evaluated at grid points, so each edge moves by less than h and
     the duty differs from the reference by less than `h·f_sw` (1 % at 10 kHz and 1 µs); the
     average output moves by up to `E·h·f_sw`. With a symmetric triangular carrier whose
     half period is a whole number N/2 of steps, the realized duty is
     `(2·floor(D·N/2) + 1)/N`. When a crossing falls exactly on a grid point (D·N/2 a
     whole number, such as D = 0.4 with 100 steps per period), rounding of the carrier
     decides it, and the duty varies irregularly from period to period. Choose the duty or
     the carrier so that crossings fall between grid points.
   - Diodes: a diode changes state up to one step late. The row after a turn-off shows the
     current up to `|di/dt|·h` past zero (1.6 A at h = 1 µs in the discontinuous buck test,
     first order). The effect on averages is small: the late turn-off draws at most
     `(1/2)(v/L)·h²` of charge per period (0.9 mV of 80 V at h = 1 µs in the test).

## Switching instants within a step

With `"switching": "interpolated"` every switching instant t* lies where it is, and the
time step that contains it is split there. 2S-DIRK and the trapezoidal rule are one-step
methods: a step needs nothing of the steps before it but the states (and, for the
trapezoidal rule, their derivatives). The step from t0 to t1 is therefore solved as two
steps of the same method, [t0, t*] and [t*, t1], with the switching action between them. A
part that covers the fraction f of the step has the stage coefficients α/f of the table
above (the same c and the same stage times as fractions of the part). The solution comes
back to the grid point t1 with no interpolation of states, and the output stays on the
grid. The error is that of the method, second order; nothing of first order is added by
the switching.

Where the instants come from:

- **Given times** (a `switch`, a `fault`, a `step` waveform): the time itself. A part ends
  there.
- **Gate signals**: the controls are evaluated at grid points, on the circuit solution
  there. At a grid point t_k the solver previews every signal over the step that follows,
  with the measured quantities and the states of the blocks held at their values of t_k:
  a block that is a known function of time (the carrier, a step, a ramp, a sine wave, a
  time series) or of its inputs alone (gain, sum, comparator, product, quotient, function,
  limiter, dead band, selector, piecewise linear, expression, the transformations to and from
  the rotating frame) is evaluated at the previewed time, every other block (those with a
  state, the measurements) holds its output, except the angle of a `pll`, which advances at
  the frequency of t_k, θ_k + ω_k (t − t_k) (its frequency, d and q hold): a gate made from
  the angle of a loop then switches within the step as one made from a sine wave does. This
  holds for firing pulses (the firing instants of a six-pulse bridge with gates from a
  `pll` on its source agree with the textbook ones to within 6e-17 s at h = 20 µs, against
  up to 6.7 µs when the angle held; `crates/openkeito-core/tests/thyristor.rs`) and for a
  PWM whose modulating wave is a phase of `dq0_to_abc` at the angle (a half bridge with a
  carrier of 1 kHz at h = 50 µs switches at the instants of the same wave made by a
  `sine_wave` to within 5e-17 s, and its current agrees to 5e-12 A; with the angle held it
  gave 421 events instead of 401, extra short pulses at grid points, and the current
  departed by 0.59 A; `crates/openkeito-core/tests/pll_gates.rs`). While the frequency of
  the loop moves, the angle at the next grid point is the trapezoidal θ_k + h/2 (ω_k +
  ω_{k+1}), and the previewed one differs from the straight line between the grid angles by
  at most h/2 |ω_{k+1} − ω_k| ≈ h²/2 |dω/dt|: for a loop that pulls in from 50 Hz to inputs
  of 55 Hz (h = 50 µs, |dω/dt| up to 5.6e3 rad/s²) the instants lie within 4e-9 s of that
  line (bound 2.8e-8 s) and every edge switches once, without pulses of a step. The blocks
  of a loop are previewed once, in
  their order. An `expression` with comparisons or logical operators (format 0.10) is
  previewed like a `comparator`: a gate written as `(x > 0.3) && (x < 0.8)` switches at the
  same instants as two comparators and a product (`examples/expression_logic.json`, where
  the instants agree with asin(a)/ω to within 1e-12 s).
  The instant from which a `controlled_switch` would switch, or from which the gate of a
  `thyristor` (conducting or not) starts or stops firing it, is found by bisection on the
  previewed time, to 2⁻⁴⁰ of a step. With a constant reference the PWM edges are the
  crossings of reference and carrier, exact to rounding; a reference that follows a
  measurement is sampled at grid points and held for one step (a delay of at most one
  step, half a step on average, and no quantization of the duty). The signals are
  previewed at the end of the part and, when no element would switch there, at the
  vertices of every `triangle_wave` within the part (its minima and maxima): a pulse that
  begins and ends within one step is widest at a vertex of the carrier, so it is found
  there and its edges by bisection between the start of the part and the vertex. A pulse
  that begins and ends within one step while the end of the part shows a switch (three
  edges in one part), or that no vertex of a carrier holds, is not seen.
- **The tip of a carrier.** A `comparator` sees the `triangle_wave` blocks behind its inputs, as
  they are or through `gain` and `sum` blocks, with their tips cut off by what they cover in
  5e-8 h (1e-7 · f · h of their height). A reference that is
  limited to exactly the maximum or the minimum of its carrier therefore switches nothing at the
  vertex, within a step or on a grid point, with `"switching": "grid"` too, and whatever the
  rounding of the reference. The same holds for a comparator in a loop of blocks, whose output goes
  back to its own reference through a delay or a lag. A pulse at a vertex keeps its two edges when
  it is longer than 1e-7 h, and is gone when it is shorter (1e-7 h / (1 - s²) where the reference
  moves with s times the slope of the carrier). The signal of the carrier itself keeps its exact value
  (`crates/openkeito-cli/tests/clipped_reference.rs`,
  [ADR 0041](adr/0041-comparators-cut-the-tips-of-their-carriers.md)).
- **Zero crossings** (a diode or thyristor; a contact that opens at a current zero or
  closes at a voltage zero): each
  such element has a zero-crossing function, positive while its state holds (the current
  of a conducting diode or thyristor, the reverse voltage of a blocking diode or fired
  thyristor, the current of a waiting contact in its direction at the command, the voltage
  across a contact that waits to close, in its direction at the command). The solver evaluates it at the start of a part, after
  the first stage and at the end. When the value at the end contradicts the state, the
  crossing is placed by linear interpolation between the two neighbouring values, the part
  is discarded and solved again up to the crossing. **A value that contradicts the state after the
  first stage (after a stage before the last, where there are more) is a crossing as well, also when
  the state holds again at the end**; it is placed between the start and that stage. A coil that a
  switch cuts swings with the stray capacitance of its node: where the period is 0.3 to 1.2 steps
  and the switch opens just before a grid point, the diode that must take over the current is
  forward in the course of the next step and would block again at its end. The coil then had no
  path, and the node of an ordinary 100 V chopper rose to 10 kV without a warning (#408,
  [ADR 0037](adr/0037-a-diode-is-looked-at-after-every-stage-of-a-step.md),
  `crates/openkeito-core/tests/inner_stages.rs`). What is forward only between the first stage and
  the end is still not seen, and neither is anything right after an action, where the value at the start is
  not known, but in a part below 5 % of a step (below).
  A trapezoidal step has no stage to look at, but for the parts of three stages after a corner of a
  source.
  **The part up to a crossing is looked at in the same way**: where its own solution shows a crossing
  before the middle of it, the first place was too late, and it is solved again up to the earlier one,
  at most three times. A stray capacitance turns the voltage of a node well within a stage, and the
  straight line over the stage puts the closing of the diode up to 0.05 of a step late; meanwhile the
  coil works against the stray capacitance and loses up to a tenth of its current (#421,
  [ADR 0042](adr/0042-place-a-zero-crossing-again-where-an-earlier-one-shows.md)). Only a function that
  held at the start counts here: a diode that has just closed carries next to nothing, and a short
  part can show its current on the wrong side of zero. The voltage of a gap is not placed again, and
  nothing is where the value at the start is not known (#429): a crossing there stays a little late, and
  a few runs get worse for it, without a warning. **At the far end of a line** the voltage of a diode stays
  as it was until a wave arrives, and then jumps. A straight line does not find such an instant, placed once or
  more often: it can be off by some tenths of a step, late or early, without a warning. In 20,774 circuits with
  lines and cables, placing it again brought 1,042 closer to the truth and took 264 further from it. A
  shorter step makes the error smaller. A discarded part leaves nothing in the
  elements but the starting points of their iterations: nothing in the recovery of a
  thyristor from its turn-off, nor in the values that the warnings W271, W282 and W331
  report. After an action the value at the start
  is not known (voltages and currents jump there); the line through the stage value and
  the end value is then followed back. A gate that starts or stops firing a thyristor
  changes its function without an action (its reverse voltage is armed or not); the
  value at the start of the part that follows is evaluated again, so that a crossing in
  the same step is placed from it, with one stage as with two. The place is off by
  (1/8)·h²·|g″/g′| of time at most for a function g (h²ω/8 for a sine: 1.6e-8 s at
  h = 20 µs and 50 Hz).

At every instant the logic of a grid point applies: the actions are taken, the diode
states are settled with the trial solution (backward Euler over 1/α of the rest of the
step), simultaneous changes are made at once, and E202 stops a run whose states do not
settle. When the part that follows is contradicted from its very start, the trial solution
had answered for the later time of its sources. The actions are then taken again at the same
instant, and the states are settled with the sources at that instant (the same matrix). An
element that the start of the part contradicted keeps its new state until time moves on, and
a zero crossing of it in the next part is placed from its value in that solution
([ADR 0016](adr/0016-settle-again-with-the-sources-at-the-instant.md)).

The part that follows uses the stages of [the step after an action](#the-step-after-an-action).
The grid point itself keeps its checks too: what the placing left there (a crossing within
the last part of 1e-6 of a step, a gate signal that changed with the new measurement) acts
at the grid point as with `"switching": "grid"`.

Limits:

- A command (a time of the model, a gate signal) acts at its own time, to 1e-6 of a step: one
  closer than that to a grid point or to the instant before it is taken there. Two commands
  within 1e-6 of a step are one instant
  ([ADR 0034](adr/0034-switching-commands-act-at-their-own-times.md)).
- A zero crossing can be moved further. A short part has a large stage coefficient
  (conductances αC grow and 1/(αL) shrink against the blocking and conducting
  resistances), so the condition estimate of its matrix grows as 1/f at most. The solver
  keeps the estimate for a part that a zero crossing ends or begins below 1e11 (the smallest
  scaled pivot 100 times above the threshold of a singular matrix, the diode thresholds at
  1e-3): with the largest estimate c of the regular matrices so far (of that part alone in a
  divided circuit whose parts take their own switching actions; ADR 0009), the shortest part is
  c·1e-11 of a step, not less than 1e-6 and never more than 5 % of it, and a zero crossing closer
  than that to a grid point or to the instant before it is moved there, without a warning. A buck
  converter (c below 1e6) keeps 1e-6; a diode bridge with a capacitor on a floating DC side
  (c = 3e9 at h = 1 µs) has 3 %. Up to version 0.39.2 the commands were moved in the same way: a
  switch closed from 0.03 of a step before a grid point to 0.03 after it, in series with 1 µΩ,
  stayed open, and a capacitor behind it at 0 V instead of 100 V (#329,
  `tests/moved_instants.rs`).
- After an action with a rest of the step below that shortest part, the trapezoidal rule takes
  the next step in half steps too: the rest is too short to damp a mode slower than it and
  faster than the step, which the rule would carry on with alternating signs
  (`tests/commands_at_their_time.rs`). 2S-DIRK damps it itself, but overshoots once by up to
  21 %, as after every action. In a part that [has floated](#the-charge-of-a-floating-part) every
  rest below 5 % of a step counts as too short.
- The matrix of a part can be refused as singular to rounding (E200, E208) where that of the
  whole step is not. The part is then solved with the stage coefficient of a longer one: ten
  times as long, up to 5 % of a step, then twice as long, up to the whole step. One stage of
  backward Euler gives the derivatives, and every state moves on by its derivative over the length
  l of the part itself (`Stages::stiff_part`, `Element::keep_share`). With z = w/T for the longer
  length w and x = l/T, a mode of the time constant T keeps 1 − x/(1 + z) of its value: between 0
  and 1, and never less than the exact e^(−x). What is slow against w moves on as it should; what
  is fast waits for the next part, so the effect of a command comes late by l at most (and by no
  more than w − l). The commands keep their times and their order. The row at the end of such a
  part shows the solution with the longer part: of a change that settles with the time constant T,
  about w/(w + T) instead of the part that the time l has brought. That is one row, early by at most
  w − l. A line records it there too, so its other end can show it as well, in one row one travel
  time later, and the reflections carry it on. The value just after the action is taken back from the
  place that this solution belongs to, w after the action (`History::solved_for`), so that no more
  than this one value is early. In 958 random runs with one to three lines of 50 to 200 km, contacts
  of 0.1 to 10 mΩ and steps of 1 to 50 µs no part was refused. When the states after an action are
  refused in this way, they are settled with the matrix of the regular stages, as at a grid point.
  The parts up to a zero crossing do the same. In a part of the circuit that
  [sums solved at `t = 0+`](#nodes-that-a-small-resistance-joins-and-that-little-else-holds) a refused
  matrix ends the run, so none is tried: a part of a step below the shortest part is solved with the
  coefficient of a whole step from the start, and the diodes at its start are settled with the matrix of
  the regular stages (`tests/sums_at_start.rs`). After every such part the trapezoidal rule takes half
  steps of backward Euler to the end of the step, or of the next one after a part that ends a step: its derivatives are those of a solution that
  lies ahead, and a commutation went on with them to ten times its current. The currents that are
  states (`inductor`, `coupled_rl`, `controlled_inductor`, `nonlinear_inductor`, the phases of a
  `synchronous_machine`) are given in the row, and to the controls, as they are at the end of the
  part: i_a + (l/w)(i − i_a) with the i of the solution and the i_a at the start of the part, which is
  the state that the element goes on from (`Element::share_of_current`; the saturable coil shares its
  flux). The voltages, the currents that follow them and those that are unknowns of the solution stay
  up to w − l ahead, and so do the signals of the machines: the voltage just after an action does not
  follow from the states alone. A zero crossing at the fraction θ of that solution lies at θ w/l of the
  part, and is not taken when that is after its end: a thyristor whose gate falls at the end of the part
  does not fire on a voltage that turns later. Where the states settle at an action, a diode or
  thyristor, a gap and a contact that waits for a current zero are judged by the same solution, so they
  can switch up to w − l early. Warning W276 and `moved_instants` of the summary name the
  components whose commands (or zero crossings, or corners of a source) bound such parts, however
  short these are, and give the largest delay
  ([ADR 0018](adr/0018-report-the-switching-commands-that-the-shortest-part-moves.md)). The
  circuits are those with contacts below about 1e-9 of the other resistances, and those with a
  node that comes to float between coils.
- The states at an action are settled over a trial of at least 5 % of a step, and a part can be far
  shorter. A diode that conducts for 0.4 % of a step more opens in that trial, and would cut the current
  of a coil in a rest of 1.5e-6 of a step: a chopper of 4.5 kV showed 2.5 MV in that row, without a warning. So a
  part below the shortest part is taken back at its start when a diode did not hold from there
  (`split::latest_crossing`), and the same instant is settled again without it, as in a long part. So is a part
  solved over a longer length w below 5 % of a step; over 5 % or more the solution says nothing of the
  start. Where a diode opened at its start, a part below the shortest part takes two half steps of
  backward Euler under 2S-DIRK too.
- In a part after an action that is shorter than that trial, the inner stages are asked as well as the end.
  A state that cuts the current of a coil puts the stages of 2S-DIRK at γh and h on opposite sides of the
  threshold, and the end agrees with the wrong state: a clamp that has to take 10 A when a switch opens stayed
  open, and a chopper of 100 V showed −2.8e5 V; one whose switch closes 1e-4 of a step before a grid point
  showed 4.1e4 V. An element that blocks and that the first stage contradicts is taken back at the start of
  the part; one that only the second of three stages contradicts, at the first (`Crossings::locate`,
  `tests/commands_at_their_time.rs`). One that conducts is not asked: the first stage can carry a current
  through zero that is right at the end. A part of 5 % of a step or more is not either: its trial was as long as
  the part itself, and a source that moves can contradict a right state in an inner stage.
- In such a short part a contact that waits for a zero (or a fault to be cleared at one) is judged after the diodes
  and thyristors found at the same instant, as a gap is: they act, the part is solved again, and the contact acts when it
  is found without them (`split::contacts_wait`). It does not go back once it has opened, and in states that are not settled
  the current of a contact can turn its sign: one cut 5.9 A of a coil, 7.8e7 V. In a longer part it is judged together with
  the diodes (#436). The contact opens where its own current comes to zero, the leaks of the blocking diodes included:
  behind a diode that opens first it stays closed when the leak goes on in the old direction. What is left
  ([ADR 0034](adr/0034-switching-commands-act-at-their-own-times.md)): a capacitor switched onto the node behind the
  contact and its diode can turn the leak back before the contact is asked, and the contact misses its zero (the first
  of the four forms below); with some 25 diodes or more at the same zero the instant can repeat up to its limit (W270).
- **A diode waits until the capacitance at its node is charged** (#513, [ADR 0064](adr/0064-let-a-diode-wait-for-the-charge-of-its-node.md)). When a switch opens, the
  current I of a coil L charges the capacitance C at the node of the diode that takes over, for the time tc: about C·(V/I − Rs) while the current hardly
  changes, with V the voltage that the node swings through and Rs the resistance in series with C. The trial solution that settles the states reaches over
  0.293 (2S-DIRK) or 0.5 (trapezoidal rule) of the rest of the step, or of 0.05 of a step where less is left, and shows the diode forward when the charge ends within it.
  - With 2S-DIRK and `interpolated` the diode is asked for its voltage at the instant itself: that at the end of the trial, less what the capacitors on the
    way between its terminals have moved by within it (`switching::reverse_at_start`). Where that is a reverse voltage the diode stays open, and the part that
    follows ends where it is forward (`Crossings::end_of_wait`). No solution is added to find this out. The place is a linear interpolation, and the part is
    solved again, up to 3 times, where its solution shows the diode forward before 0.9 of it.
  - A diode waits only where the end of the charge can be placed: where the shortest part (1e-6 of a step, more with a badly conditioned matrix; see the limits above) is at most
    0.001 of a step, that is with a condition estimate of at most 1e8 (`switching::may_wait`). Where the circuit is solved as a whole this
    is the condition of the whole matrix, so one badly conditioned part keeps the diodes of the others from waiting too. Past the end of
    the charge the solution of a part runs on and takes the current from the coil. In longer parts this went so far that other diodes were opened while they carried current (#539).
  - A charge that seems shorter than 0.001 of a step is not waited for: the diode closes at the command. The same is asked again wherever the part that follows
    shows the diode forward earlier than it was placed, and where the next command makes that part as short as the shortest one. The trial solution alone does not tell how short a charge is:
    when it is far longer than the charge it takes most of the current from the coil, the voltage at its end stays far below that of a steady charge, and the charge seems to last up to about
    0.1 of a step. A diode that closed only then would find a node that has run on to up to 100 kV, and the coil would have lost up to all of its current (#539).
  - So a diode can wait for a charge shorter than 0.001 of a step, too, and longer than it lasts, where the current starts from about zero (after a zero of the diode itself) or where
    a second node takes longer. Among [short parts](#overshoots-into-a-one-way-element) an end within the shortest of them is solved with half steps of backward Euler, and the coil
    loses half as much as without the wait.
  - At `t = 0` no diode waits, neither for a command there nor where the run starts with a current in the coil and the switch open.
  - Where no diode waits, the rows and the events are to the bit those of a solver without the wait.
  - The way may lead through capacitors, voltage sources and one resistor (the least one, where several would do): the snubber across the diode, the capacitance across the
    switch, and a capacitance from the node to gnd are found alike.
  - Of 2,240 runs of random converters (eight kinds, 20 to 200 steps in a period, the capacitance across every device), 272 had an output off by more than 1 % before and 15 have now, by
    up to 2.9 %, all but two of them dual active bridges; none is newly beyond 1 %. The factorizations grow by 20 % in the mean at 20 steps in a period and by 2 to 4 % at 100 and 200. At 20 or 50
    steps single runs of dual active bridges, boost and buck converters took 3 to 5 times as many, mostly because the look for an overshoot also divides the first solution of a part in
    which a diode waits, which is thrown away. The time of a dual active bridge grew by 93 % in the mean at 20 steps in a period and by 12 % at 100.
  - After `t = 0` a diode waits after every action, not after a command alone: also where another diode has reached its zero. In bridges that mix thyristors and diodes
    the last of these gives W278 more often without cause (of 250 circuits at 20 steps in a period 21 before and 49 now).
  - **Without the wait the diode closes at the command**, and the coil loses (V − Rs·I)·tc/(2L) each time, always towards zero current, without a warning. This is still so
    - under the trapezoidal rule, and with `grid` (at the grid point);
    - at `t = 0`, and where the condition estimate is above 1e8, as with contacts of some tens of microohms in a circuit that only a large resistance holds to ground;
    - for a thyristor whose gate is on, and for a gap, which sparks over at the command. No diode waits in a part of the circuit that has a gap. In a converter in which thyristors
      stand for some of the diodes, only the others wait, and errors that cancelled before can show;
    - where the way leads through anything else, such as an inductance, a second resistor, a controlled source, or the capacitance of a line, a load or a machine;
    - in a part whose `t = 0+` was solved by sums of node equations, where the matrices of short parts can be refused.

    There, with 2S-DIRK, a step shorter than 3 times tc avoids it wherever the command lies in the step, with tc that of the largest current that is switched.
  - What can still be off by some percent: a charge that is far from linear in time, because a switch that closes drives it or because the coil swings with C within the step. Its end is then
    placed up to some hundredths of a step late. In a dual active bridge take a step of at most 0.1·√(L·C), at light load 0.05·√(L·C)
    ([the step after an action](#the-step-after-an-action)).
  - A run can also be further off with the wait than without it, mostly because two errors cancelled before. Of 2,706 random dual active bridges, most of them with longer steps than that, 31 were
    newly off by more than 1 % and 128 no longer. In another 8,422 the largest rise of the error of the coil current was from 1.2 % to 12 %, with a step of 40 times
    0.1·√(L·C) (C the capacitance of a leg); at 0.1·√(L·C) it was 0.05 %.
  - A diode that carries current can be opened at an instant because its current comes to zero later in the trial step (#546). In phase-shifted full bridges some rows can then show too
    high a voltage. This fault is older than the wait.
  - With the trapezoidal rule a step shorter than 2 times tc ends the early closing. The rest of the step after the command is still solved by two
    backward Euler half steps, which take too large a mean for the voltage that the charge puts against the coil. The coil loses V·l²/(4·L·tc) each
    time, always towards zero current, with l the part of the charge that lies in the rest of that step: V·tc/(4L) at most (#517). In two sets of
    random dual active bridges and converters between stiff voltages, an output was off by more than 1 % in 4 of 286 runs with a step below tc/4
    (by up to 2.9 %), in 32 of 384 between tc/4 and tc/2, and in 391 of 1,003 between tc/2 and 2·tc (by up to 27 %). Hardly any of them gives a
    warning. The half steps stay all the same: [ADR 0066](adr/0066-keep-the-half-steps-after-an-action-under-the-trapezoidal-rule.md).
  - How much an early closing matters depends on what limits the current. In random converters with 100 and 200 steps per period it moved an output by more than 1 %
    only where the coil lies between stiff voltages with little resistance and no current control: dual active bridges, and boost converters, buck
    converters and inverters on a stiff output (by 1 to 13 % with a resistance of 0.5 to 4 %, and by more with less). Converters with a resistive or
    R-L load stayed below 1 %. In 12 boost converters with a control of the mean current the current was right, and the duty cycle was off by up to 0.002. Use 2S-DIRK for such circuits.
- **A commutation that succeeds or fails by a hair can turn the other way** (#488). In the one or two steps after an action, such
  as the firing of another arm of a bridge, a thyristor whose gate is off can carry a small rest of its current. It goes out only
  if that comes to zero. Where the true current passes zero, or stays above it, by no more than the error of the step, the
  sign can come out wrong: the thyristor conducts on although it should go out, or the other way round, and every current
  after that is that of another course of events, often to the end of the run. No warning.
  - In the twelve-pulse rectifier of #488 (50 µs, trapezoidal rule) 0.23 A of a largest 260 A is left at the grid point after a firing. The
    exact current ends within that step, and would come to no more than −0.32 A if the arm conducted on. The two half steps of
    backward Euler after the action are about 0.26 A off, 0.1 % of the largest current. The arm currents are then off by up
    to 167 % (rms) of the largest one. With 2S-DIRK they are off by 0.12 % there, but 2S-DIRK can fail in the same way.
  - How often: of 2,994 random rectifiers and inverters with ordinary values (steps of 10 to 50 µs), compared with an exact solution, 5 with
    2S-DIRK and 12 with the trapezoidal rule were off by more than 1 % without a warning, 1 and 2 of them by more than 10 %. **These
    counts hold other causes than this one, too**, such as a start at which the current just does or does not become
    continuous. Of 800 circuits made from that of #488 with its values moved by up to 20 %, it was 34 and 73. Small extinction angles
    and faults at the ac bus make it more likely.
  - What to do: use 2S-DIRK, and compare with a fifth of the step wherever a bridge runs near a commutation failure. In 34 circuits
    solved again so, all were within 0.02 % of the exact solution at a fifth of the step; half the step was not always enough. A result that
    changes from success to failure between two steps lies on the edge, and small changes of the real circuit would change it as well.
  - `turn_off_time_s` does not help against it: it says what happens once the current has ended, not whether it ends. W278 tells of
    it only where the thyristor goes out and a forward voltage is back in less than 5 µs.
  - Where a commutating capacitor that is almost empty decides it (#543), `turn_off_time_s` does help: a device that needs microseconds
    to turn off conducts on, whatever the sign of the remainder. With 20 µs set, the share of runs off by more than 10 % fell from
    42 % to 6 % (2S-DIRK) and from 51 % to 9 % (trapezoidal rule) in 849 circuits of this kind. A fifth of the step is not enough
    there: 8 % and 14 % of the runs were still off by more than 1 %, and about 1 % at a twentieth.
- **Four forms in which a command within a step still gives a wrong result**, with what removes them (counts in
  [ADR 0034](adr/0034-switching-commands-act-at-their-own-times.md)):
  1. *A contact that waits for a zero opens late or never.* A switch puts a charged capacitor behind the contact and its diode, and
     the capacitor discharges within a few steps. W221 tells of it only when the contact still waits at the end of the
     run, as with a dc source. With an ac source it opens at a later zero, up to half a period late, and no warning
     comes: of 144 such runs 43 were wrong without a warning (36 while commands were moved). It happens
     wherever the command lies in the step. Take a step of at most 1/30 of the time constant of the discharge, and look at the time at which the
     contact opens in `events.csv`.
  2. *One row is hundreds of times too large where [sums solved `t = 0+`](#nodes-that-a-small-resistance-joins-and-that-little-else-holds).*
     A switch cuts a coil 2e-6 to 1e-5 of a step before a grid point (2S-DIRK). W222 and W276 come, but not the row. Put the command
     on the grid point, or 2e-5 of a step or more away from it, or use the trapezoidal rule.
  3. *Both diodes of a leg conduct until the next command* in a three-phase bridge whose dead time, or the time between two commands, is 1e-5
     to 1e-3 of a step. No warning. It happened while commands were moved too, and is more frequent now only with contacts far
     below 1 µΩ that block with more than 1e8 Ω. Use ordinary resistances (1 mΩ), and times between
     commands and grid points that are 0 or 0.01 of a step or more; this removes what was added, not every case. Look for
     a current of the dc side far above that of the load.
  4. *A coil loses a small current when a switch opens, or when another phase switches.* The states there are settled over the rest of the step, not
     up to the next command. A diode whose current would reach zero before the end of the step, but after the next command, can therefore open at once
     (#464; older than the change of ADR 0034). No warning. Most of these cases are found and mended since the inner solutions judge the small rests of
     a step (#334). In what was found to be left in bridges of two levels, the next command is 0.05 of a step or more away, and the voltage that drives the current down is less
     than about 0.16 of the dc voltage V. In 8,000 openings of one leg made to show it, 9 of 4,000 (2S-DIRK) and 40 of 4,000 (trapezoidal rule) lost
     more than 2 % of the current, and at most 0.012·V·h/L (h the step, L the coil): 0.012 A with 400 V, 5 µs and 2 mH. In 3,150 runs of random
     converters with ordinary values it changed no coil current by more than 1 % of its rms value. These are the largest values found, not bounds.
     A shorter step makes the loss smaller.

     It can be much larger where a small inductance takes a current to zero soon after a switch acts, also without a second command (#546). The
     states at the instant are found with one trial solution up to 0.2929 of a step ahead, and a diode whose current is reversed there opens at once,
     whatever it carries: up to about 0.29·U·h/L, with U the voltage across the coil L just after the switch has acted. The same can happen where
     another diode has just opened by itself.
     - *Phase-shifted bridges with a rectifier.* The diodes of the rectifier carry a large part of the load current when the primary side switches,
       and the leakage inductance can take it to zero within the step. Cut at once, it drives the voltage of a node too high for one or a few rows. Of 825
       random bridges with 20 to 100 steps in a switching period, 758 of which could be compared with an exact solution (at 20 times in a step), 15 had a row with
       a voltage above 1.2 times the true peak for this reason, 9 of them above 1.5 times. The error of a coil current mostly changes little.
     - *Dual active bridges without capacitances.* One with 23.5 steps in a period cut the whole current of its coil (3.5 A) at such an instant and was off
       by 15.7 %, with half the step by 0.35 %. With capacitances it happens too, in 20 % of 2,417 random bridges, but a trial repair moved the error
       by more than one percentage point in only 13 of them, and made it larger in 9 of the 13.
     - *One row of a dual active bridge* can show the voltage of a node too high for another reason, without a warning for that row: with a coarse step the next
       diode closes some hundredths of a step after the switch has cut the current of the coil, and the node runs on until then. In one bridge (187 V) one row showed
       510 V where 225 V was right, and the run as a whole was off by 0.2 %. Do not read a peak voltage from a single row; compare with a shorter step.
     - *The step to take.* In a phase-shifted bridge at most 0.05·√(L·C), with L the leakage and any external inductance, and C the smaller of two
       capacitances: the sum of those of the two devices of one primary leg, and that of the rectifier seen from the primary side. For a diode
       bridge this is the sum for the two diodes of one leg times (N2/N1)², for a centre tap four times that of one diode times (N2/N1)², with N2 the
       turns of one half. Of 800 random bridges one was then off by more than 1 % (by 1.2 %, a rectifier that feeds a stiff voltage without a coil), and
       no voltage was above 1.01 times the true peak. With C of the primary leg alone 58 of the 800 were off by more than 1 %, by up to 9 %, nearly
       all with a rectifier of less than a fifth of that capacitance: not through the early opening, but because its swing with L falls behind
       ([the step after an action](#the-step-after-an-action)). In a dual active bridge take the step given there. Without capacitances there is no such
       measure: compare with a shorter step.
- What such a row can still show, without a warning, though every state is right. The voltage of a coil L against
  what blocks, R, decays with x = l·R/L over a rest l. Where x is large it is gone, but 2S-DIRK leaves
  (1 − (1 − 2γ)x)/(1 + γx)², about −4.8/x, of it, and two half steps of backward Euler 1/(1 + x/2)². With 1e6 V
  that is far above the voltage of the circuit: one row of 1,830 times (2S-DIRK) and 149 times
  (trapezoidal rule), both at x = 7.7, with an arrester that carries no current at that voltage; a clamp behind
  a stray inductance does the same (#422). These are no bounds: 480 choppers with such a clamp gave up to 4.6e6 and
  3,997 times. A snubber across the switch with a time constant of 0.1 of a step kept them below 10 times. Where x is below about 1 the voltage is really there. In
  540 choppers the row after an action was off by up to 1.1 times the source in a part below 5 % of a step, and
  by up to 0.95 times in a longer one, where the end alone is judged.
- These half steps follow an action that changed a state. A command that changes none (a gate that falls
  while its thyristor conducts) can end a part as short, and the trapezoidal rule can carry the error of its
  derivatives on with alternating signs: seen in the voltage of a coil in 14 of 774 random circuits,
  where [W277](#an-alternation-that-lasts-w277) tells of it. Half steps there too made more results worse than better (122 and 27 of 5,062
  runs, by the mean error).
- A pulse too short for its circuit, beside such a part, charges a capacitor less than it should,
  and what is missing does not come later. A contact that waits for a current zero can miss one that
  lasts no longer than such a part. W276 tells of the part. Compare with an ordinary contact
  (milliohms).
- With contacts below a few 1e-9 of the other resistances, the solution of a part shorter than about
  1e-3 of a step that is not refused is rounded so far that a thyristor whose gate signal ends there
  can turn off although it carries current. No warning tells of it.
- An instant takes each command once. The solver keeps up to which time an instant has taken the
  times of the model, and the time of the last gate signal it took (#352, #353,
  `tests/commands_near_instants.rs`,
  [ADR 0026](adr/0026-an-instant-remembers-which-commands-it-has-taken.md)). A contact that is
  told to wait for a zero before a part of a step has ended since t = 0 or since it moved has
  no current or voltage to judge by; the command is held until the next grid point (a command
  at t = 0 itself is judged there). A zero before that grid point is missed, and the contact waits
  for the next one, about half a period later.
- Two thyristors or switches of one leg whose commands overlap by a small part of a step do
  conduct together: with ideal contacts the row shows that short circuit. With contacts of 0.1 µΩ its current also
  raises the current threshold of the diodes (1e-6 of the largest current so far) above the currents of the circuit,
  and a diode can then carry a current backwards to the end of the run, without a warning. Use ordinary
  resistances (1 mΩ), or leave a gap between the commands.
- A thyristor whose current reverses for much less than a step after an action is asked with shorter
  trial steps and goes out, but for the cases
  [above](#gaps-are-decided-last) (#418, #419, #420): there it can conduct together with the one that
  relieves it for longer than it should, without a warning. So it can with `grid`.
- **A pulse or a gap that begins and ends within one step is seen for certain only when a
  vertex lies within it, and no warning tells of one that is missed.** Vertices are the maxima
  and minima of a `triangle_wave` and the times at which the delay of a `timer` runs out. This
  holds for a gate, also when another gate has switched at the end of the same step
  (`tests/commands_at_their_time.rs`), and for the input of a `timer` with
  `"count_from": "instant"` (`crates/openkeito-cli/tests/instant_timer.rs`). Easily missed are
  - the overlap of two carriers of different frequencies or phases behind an AND (`product`), when
    it lies beside their vertices: of 260 random circuits with short pulses of this kind 134 had
    wrong switchings;
  - a window on the slope of a carrier, and a product of two `step` blocks;
  - a second pulse about the same vertex.

  A shorter step than the shortest pulse removes them.
- A pulse or a gap shorter than 1e-7 of a step is not seen at a vertex, by design and without a
  warning (above).
- A `timer` that counts from grid points, the default, sees its input only there: a pulse between
  two of them does not start its delay.
- A `flip_flop` that is set only within one step, where neither a gate nor a `timer` with
  `"count_from": "instant"` acts, does not keep it.
- One search for the end of a part takes in at most 64 changes of the inputs of the timers with
  `"count_from": "instant"` at which no gate switches. With more in one step (32 short pulses are
  64 changes) the later ones are missed, without a warning.
- An off-delay `timer` with `"count_from": "instant"` can lose a pulse of its input that is over within 1e-6 of a
  step after a switching command, when the matrix of the part of the step after the command is refused
  (W276, which does not tell of the pulse). The gate that the pulse switches acts at the command;
  solving the part again then takes the pulse back, and the switch goes back at once instead of holding
  for the delay. In random circuits made for it 90 of 200 had wrong switchings. A pulse that ends
  later is kept: move the command 2e-6 of a step or more ahead of the pulse, or take a step so short
  that the pulse ends more than 1e-6 of it after the command.
- A reference limited to exactly the end of its carrier can still switch the gate at the vertex,
  without a warning, when the carrier is not a `triangle_wave` (made by an `expression`, a table or
  a DLL), when a signal multiplies it, or when the comparison is written in an `expression`: the
  gate is off for the dead time that follows, or with `"switching": "grid"` for a step, when the
  tip falls on a grid point. With `interpolated` the same happens when the tip
  falls on the middle of a step in which another gate switches. A reference at exactly the flat top
  of a sum of carriers can switch the gate anywhere on it. Limit the reference a little beyond the
  carrier there.
- A reference limited to a little less than the end of its carrier (0.9999 of it) gives a true
  pulse at every vertex, however short, and the dead time follows it. No warning tells of such
  pulses. Limit the reference to the end of the carrier or beyond it to have none.
- At most 20 + 2·(two-state elements + zero-crossing functions + elements that act at times of
  the model) instants are placed within
  one step. Beyond that the states stay until the grid point and the run continues there
  as with `"switching": "grid"`; warning W270 counts such steps.
- The trial solution that settles the states after an action lies up to 1/α later than the
  action. Where a voltage reverses in between, the states can be those of the later time.
  The part that follows corrects them where it starts with a contradiction (above). It does
  not see the other cases, and no warning tells of them; a shorter step removes them:
  - A thyristor or diode whose voltage is forward both in the trial solution and in the first
    stage of the part closes with the action, up to 1/α before the zero of its voltage.
  - A gap whose voltage is beyond V_s at the action but below it in the trial solution is asked
    again with shorter trial steps ([above](#gaps-are-decided-last)). Where a capacitor or a
    coil lies before the gap, a voltage shorter than the step can still be missed: 169 / 286 of
    3327 random circuits of 21 kinds in which a gap must spark over (2S-DIRK / trapezoidal
    rule, 10 µs; 248 / 338 before #326). Under the trapezoidal rule it was 219 before the [three
    stages after a corner](#the-steps-after-a-corner-of-a-source-waveform) (#325): 78 are newly
    missed and 11 newly found. 68 of the 78 had sparked over more than 0.5 µs late, the
    other 10 at the right time. In the 2804 circuits in which no gap may spark over, false
    sparkovers fell from 163 to 25. With gaps in series or in a bridge, one that would spark over
    shortly after the first (0.02 to 1.6 µs in the cases found) can be missed too. A sharp
    peak of the source within the step (from about 7 times V_s on) can spark a gap over
    falsely. These circuits were counted before #360.
  - A fired thyristor whose voltage is forward at the action but not in the trial solution is
    asked in the same way.
  - The solution with the sources at the instant can fail in a circuit with dependent sources
    that produce energy. The search then ends with the states found before; the run can stop
    with E205 in the step after it, where steps of 1 µs complete. It can fail too where an arrester
    leaves its steep segment and nothing else holds a node that a small resistance joins. The run
    goes on with W226 if sums of node equations show that no gap or thyristor turns on there, and
    ends with E208 or E200 if one does or if they give no answer (#407).
  - An element that the start of a part contradicted keeps its state for the instant, also
    where the solution at that instant contradicts it. A gap opened at a false current zero
    within the shortest part can so stay open with more than V_s across it, also after the
    instant.
- The row at t = 0 can disagree with `events.csv`. The row is the solution at t = 0+ with the
  states that the look-ahead gave; when the first step corrects them at its start, the events
  at t = 0 are those of the corrected states, and the row is not written again.
- No warning is not a proof of the result: W270 counts only steps that reached the limit of
  instants, and a run that no longer gives it since ADR 0016 can be as wrong as before.
  Compare with a shorter step.
- After a corner of a source waveform in a step without a second settling, the regular stages
  of 2S-DIRK go on. Beside a time constant far shorter than the step (a small RC) it overshoots
  by up to 21 % of what is left to settle; in rare cases that is enough to cut a thyristor at a
  false zero or to spark a gap over. This includes the step after the half steps above: a gap
  whose sparkover voltage is only a few percent above the voltage it settles to can spark over
  there. A shorter step need not remove the overshoot. The trapezoidal rule takes [other
  stages](#the-steps-after-a-corner-of-a-source-waveform) after a corner (#325), but it can still
  ring, with the same errors, at the far end of a line (#362), after a controlled source
  (#363), and with `"switching": "grid"` in a circuit with an artificial line
  ([W277](#an-alternation-that-lasts-w277) tells of it in most cases).
- The corners of source waveforms (the points of a `table`) divide a step that holds at most 10
  of them. A step with more is divided at its sharp corners only, at which the slope jumps by at
  least half of the steepest slope of the waveform in the step (and not at all when more than 10
  are sharp), and is solved with the waveform at the times of its stages between them: every
  corner would cost a factorization and say nothing about the elements that W270 is for. At the
  points of a fine table of a smooth function the slope hardly jumps; where a surge sets in from
  a constant value it jumps by the whole slope.
- A current that a source dictates through a capacitor is of first order under 2S-DIRK
  ([Currents that a source dictates](#currents-that-a-source-dictates)), and so is its
  zero: a diode that feeds a capacitor directly from an ideal source turns off
  ωh/(2√2) of angle early (0.35 h). A source impedance, or the trapezoidal rule, removes
  it. Where the early zero opens a diode whose forward voltage then rises again within the
  same step, the diode is closed again at the same instant and opens at the zero that
  follows; the two actions at one instant cancel and leave no event (a capacitor-input
  bridge at h = 50 µs: one closing and one opening per diode and period, the opening about
  ωh/(2√2) from the ideal angle; `a_diode_that_is_opened_too_early_leaves_one_event`).
- Under the trapezoidal rule the part after an instant at which an element acts is two
  backward-Euler half steps.
  Their error, (h²/4)·|x″| per instant, is of second order but can exceed the error of the
  rule itself by far where a derivative jumps (1.2e-2 A against 1.4e-5 A for 2S-DIRK in the
  discontinuous buck converter at h = 1 µs).
- A travelling-wave line reads its history by its own interpolation between the solutions
  of stages; the stages of the parts are such solutions. What it sends at an instant is
  sampled before the action there, so a front leaves with the first stage after it (less
  than a step late; a step with switching at grid points).

What an element has to offer for this is written at `Element` (`element/mod.rs`): any stage
coefficient (`prepare_alpha`), the part being solved (`begin_part`), its given times
(`action_times`), whether it would switch on previewed signals (`would_switch`) and its
zero-crossing functions (`event_functions`, `take_event`).

Measured (2S-DIRK, `crates/openkeito-core/tests/switching.rs`; errors against the exact
solution for ideal instants):

| Circuit | At grid points | Within the step |
|---|---|---|
| Buck converter, continuous conduction, 10 kHz, D = 0.405: i_L error at h = 1 µs | 0.21 A (duty 0.41) | 1.5e-6 A (duty exact) |
| The same at h = 10 µs (10 steps per period) | 3.7 A (duty 0.50) | 1.5e-4 A |
| Its average output at h = 10 µs (E·h·f = 10 V) | 9.5 V off | 3.8e-6 V off |
| Buck converter, discontinuous conduction: i_L error, lowest i_L at h = 1 µs | 1.9 A, −1.6 A | 1.4e-5 A, −6e-5 A (the leak) |
| Diode bridge, resistive load, h = 20 µs | 0.54 V in the row after a crossing | rounding |
| PI-controlled buck converter: averages over single periods at h = 2 µs | a limit cycle of the quantized duty | equal to 1e-4 V |
| Six-pulse rectifier with source inductance: overlap time at h = 20 µs | 14.6 µs off | 0.15 µs off |
| Contact opening at a current zero (30 A, 50 Hz), h = 20 µs: current interrupted | 0.19 A | 2.8e-6 A |
| Six-pulse thyristor converter (400 V, 1 mH, 50 A, α = 15°, 30°, 60°, 150°), h = 20 µs: average DC voltage against the textbook | 0.83 V low at α = 30° (the firing waits for a grid point, half a step on average) | 1.3e-4 relative at most (0.034 V at α = 60°) |
| The same: overlap time; firing instant of the gate | — | 0.48 µs off at most; 7e-18 s |

The halving of the step divides these errors by 4. With switching at grid points the
firing of a thyristor waits for the first grid point at which the gate is >= 0.5, and the
average DC voltage of the six-pulse converter at α = 30° is 1.69, 0.83, 0.40 and 0.19 V low
at h = 40, 20, 10 and 5 µs, of first order (half a step of delay on average; within the
step 0.02 V high at every h, the drop on a third thyristor during the overlap;
`crates/openkeito-core/tests/thyristor.rs`). A thyristor whose gate always fires gives
the rows and events of a diode to the last bit. One second of the 10 kHz buck converter
takes 0.21 s at grid points with h = 1 µs and 0.26 s within the step (one more
factorization per instant, and the preview and the zero-crossing functions in every step);
at h = 10 µs it takes 0.058 s, with an error more than 1000 times below that of the grid
points at 1 µs (1.5e-4 A against 0.21 A over the 2 ms of the test).

### A three-phase PWM inverter at large steps

A two-level voltage-source inverter built from its elements (per phase a
`controlled_switch` to each rail and an antiparallel `diode`, ±375 V with the midpoint at
gnd), an L filter of 0.2 Ω and 2 mH and a 400 V, 50 Hz grid behind 0.02 Ω and 0.2 mH, with
sine-triangle PWM at 2450 Hz (a carrier period of 408.16 µs, a whole number of none of the
steps). The current is about 100 A peak (the rating, 50 kVA, is 102 A peak). Each run is
compared with the same model solved within the step at h = 0.25 µs, on the phase currents
of 40 to 60 ms (one period of the fundamental) at the grid points of the coarser run: the
largest difference of the averages over carrier periods, and the amplitude and phase of the
fundamental (a DFT over the period). The reference is checked by its own convergence: the
differences of 1 µs and 0.5 µs from it fall by 3.5 to 4.4, so it is about 1/4 of the 0.5 µs
difference off (below 1e-5 A with fixed modulation). 2S-DIRK,
`crates/openkeito-core/tests/pwm_inverter.rs` (the table is its ignored test, one P core):

| Modulation fixed (M = 0.89) | h | Carrier average (of the rated peak) | Amplitude | Phase | Events | Time for 1 s |
|---|---|---|---|---|---|---|
| Within the step, no dead time | 5 µs | 7.6e-4 A (7.4e-6) | 6.2e-6 | 1.2e-4° | 2741 | 0.38 s |
| | 10 µs | 3.0e-3 A (2.9e-5) | 2.3e-5 | 1.8e-4° | 2739 | 0.31 s |
| | 20 µs | 1.0e-2 A (9.8e-5) | 6.5e-5 | 9.0e-4° | 2739 | 0.27 s |
| | 25 µs | 1.3e-2 A (1.3e-4) | 6.2e-5 | 9.4e-4° | 2739 | 0.26 s |
| Within the step, dead time 2 µs | 10 µs | 3.1e-3 A (3.1e-5) | 2.6e-5 | 4.3e-4° | 2743 | 0.44 s |
| | 20 µs | 1.1e-2 A (1.0e-4) | 8.7e-5 | 1.0e-3° | 2743 | 0.42 s |
| | 25 µs | 1.6e-2 A (1.6e-4) | 1.3e-4 | 1.7e-3° | 2743 | 0.38 s |
| At grid points, no dead time | 1 µs | 1.1 A (1.1e-2) | 7.6e-3 | 0.21° | 2741 | 0.64 s |
| | 20 µs | 15 A (0.14) | 0.11 | 5.0° | 2737 | 0.13 s |

The reference has 2741 events (2745 with the dead time). Halving the step from 20 to
10 µs divides the error of the carrier averages by 3.4 (both dead times), from 10 to 5 µs by
3.9 (no dead time) and 2.6 (dead time 2 µs). A dead time shorter than the step puts the
turn-off of one switch, the turn-on of the other and the commutation to the diode into one
step: at most 6 switching events in one step of 20 µs, far below the limit of placed
instants (56 here); no step reached it (no W270) and no run stopped (no E202) from 0.5 to
25 µs.

Two effects show:

- **Pulses narrower than a step.** At M = 0.89 the narrowest pulse lasts (1 − M)·T_c/2 =
  22.4 µs, so at 25 µs some pulses begin and end within one step. They are found at the
  vertex of the carrier (above): every pulse is seen (2739 events, as at 10 and 20 µs) and
  the error of the carrier averages grows from 20 to 25 µs by 1.35 (no dead time) and 1.52
  (dead time 2 µs), against (25/20)² = 1.56. When only the end of the part was previewed
  (to 0.14.0), 36 events were missing at 25 µs and the error jumped to 5.5 A (6.0 A with the
  dead time); the runs from 0.5 to 20 µs with fixed modulation are unchanged by the vertices.
- **Controls that read the circuit.** With PI current control in the rotating frame (gains
  4 Ω and 400 Ω/s, the grid voltage fed forward, the angle a ramp of ωt), the controls are
  evaluated at grid points on the measured current, ripple included, and held for a step.
  That sampling is of first order: from 1 to 0.5 µs the difference falls by 1.6 to 2.1, not
  4, and from 20 to 10 µs by 1.7 to 1.8. At 20 µs the amplitude is off by 0.83 %, the phase
  by 0.39°, the carrier averages by 1.2 A (1.2 % of the rated peak; at 10 µs 0.27 %, 0.19°
  and 0.72 A; at 25 µs 0.91 %, 0.43° and 1.7 A). The ripple that the controls sample makes
  narrow pulses, which the vertices of the carrier find (2673 events against 2679 at
  20 µs; with the end of the part previewed only, 2553 events and 3.3 A). At grid points
  the same case is off by 19 A and 4.7° at 20 µs.

`grid` is twice as fast per step and about 1500 times less accurate here; `interpolated`
at 20 µs is 100 times more accurate than `grid` at 1 µs in less than half the time.

### Methods that were compared

Before the method was chosen, three ways of handling the instants were run on the same
circuits (2S-DIRK; i_L error against the exact solution for ideal instants; time for one
second of the converter without output, best of three):

- **Split**: the method above.
- **Linear**: linear interpolation of the solution back to the instant and on to the grid
  [Kuffel, Kent, Irwin], with every step of the full length. It keeps the matrix of the
  regular stages (no factorization for a part) but interpolates states, an error of
  (1/2)·θ(1−θ)·h²·|x″| per instant, and needs every element with a history to interpolate
  it.
- **Stage diodes**: the diodes as resistors with two segments whose segment is decided
  within every stage, by solving the stage again until no diode is contradicted (their
  states can differ from stage to stage; no settling at grid points), with the gate
  instants at grid points or split.

Buck converter in continuous conduction (10 kHz, D = 0.405; no diode current zero, so the
stage diodes give the figures of grid and split):

| h (µs) | Grid: error (A), time (s) | Split: error (A), time (s) | Linear: error (A), time (s) |
|---|---|---|---|
| 1 | 0.207, 0.211 | 1.55e-6, 0.256 | 8.5e-5, 0.355 |
| 5 | 1.76, 0.055 | 3.88e-5, 0.080 | 5.4e-4, 0.107 |
| 20 | 7.44, 0.026 | 6.22e-4, 0.059 | 2.3e-3, 0.059 |

Buck converter in discontinuous conduction (L = 50 µH, D = 0.4013):

| h (µs) | Grid: error (A), time (s) | Split: error (A), time (s) | Linear: error (A), time (s) | Split gates, stage diodes: error (A), time (s) |
|---|---|---|---|---|
| 1 | 1.87, 0.280 | 1.45e-5, 0.360 | 2.4e-3, 0.364 | 2.8e-4, 0.290 |
| 5 | 9.87, 0.079 | 3.59e-4, 0.121 | 1.4e-2, 0.115 | 5.3e-4, 0.090 |
| 20 | 23.8, 0.038 | 1.08e-2, 0.073 | 1.95, 0.059 | 0.32, 0.045 |

Split is the only one whose error is that of the integration alone and falls with h² at
every step size. Linear interpolation was 50 to 170 times less accurate at 1 µs and no
faster, and the trial failed at 20 µs (two instants in one step). The stage diodes needed
a third fewer factorizations, but their turn-off error did not fall with the step
(2.8e-4 A at 1 µs, 2.3e-4 A at 2 µs), and at 20 µs the average output was 0.39 V off
(split: 7e-3 V). Without the backward-Euler half steps after a current zero, split gave
1.6e-5 A at 1 µs and no chattering in these circuits; they are kept, since the current left
at a placed zero is of order h² and depends on the circuit. The code of the linear
interpolation and of the stage diodes was removed after the comparison, so these figures
cannot be reproduced from the repository any more. Changing the step without changing the
matrix [Strunz] is a further alternative that was not tried.

## Linear solver

Two LU factorizations with the same contract, for real (time steps) and complex (phasor
solutions, scans) matrices:

- **Dense**: implicit scaled partial pivoting. A pivot below 1e-13 of the largest entry of
  its row (in the original matrix) means the equations are singular; the error names the
  unknown that cannot be determined. The smallest scaled pivot gives the condition estimate.
- **Sparse**: the left-looking LU with partial pivoting of Gilbert and Peierls, as
  implemented by the faer crate (MIT), in its simplicial form. The fill-reducing column
  order (COLAMD) is computed once, from the union of the entries of every state of the
  circuit (each element writes the entries of all its states, such as both states of a
  switch): this is the symbolic step. When values change (a switching action, another
  stage coefficient), only the numeric factorization is repeated; it chooses its pivots
  again each time. Before the factorization every row is divided by its largest entry (row
  equilibration), so that pivoting by magnitude is the scaled pivoting of the dense LU, and
  the smallest |u_kk| of the factors is the smallest scaled pivot: the singularity
  threshold (1e-13) and the condition estimate for the diode thresholds keep their meaning.
  The singular unknown is found through the column order. The factors are faer's; a solution with
  them is substituted in a loop of our own, with the operations of faer in the same order
  ([ADR 0052](adr/0052-solve-with-the-sparse-factors-in-a-loop-of-our-own.md)). The order in which the entries
  are sorted into columns and summed is kept for the last 4 lists of places that the elements wrote, and
  the vectors of L and U are those of the factors that are replaced: nothing of their values is read, and
  the new factors are the same to the last bit
  ([ADR 0055](adr/0055-keep-the-order-of-the-entries-and-the-vectors-of-the-sparse-factors.md)). A part so keeps
  one set of factors that it no longer needs: 2.5 MB more in a run of 30 MB with 2,052 unknowns.

In the singularity test (threshold 1e-13), column scaling (`col[k]`, dividing by the
largest entry of column `k` in the original matrix alongside row scaling) is applied so that
a small conductance (< 1e-13 S, such as an inductor with L > 10⁷·h at t = 0+ where
ε = 10⁻⁶·h) in a row that also carries ±1 from an ideal branch (voltage source, switch or
ideal transformer) is not falsely flagged as singular.

`simulation.linear_solver` chooses: `auto` (default) takes the dense LU below 16 unknowns
and the sparse one from there on (measured: the sparse LU is faster per step from about 12
unknowns, 30 % at 27 and 2.4 times at 99; see `docs/performance.md`), `dense` or `sparse`
force one. The two order their eliminations differently and agree to rounding, which the
condition estimate bounds: rounding errors in a solution are about the condition estimate
times the machine epsilon (2.2e-16). The run summary reports the solver used and the largest
condition estimate.

### Solutions that rounding alone fixes

The pivot test sees the matrix after the elements have written into it, and an entry that is
a sum can cancel to a rounding error: the conductances of resistors and the negative one of a
dependent source that feeds them back (10 Ω and 5 Ω beside 0.3 S give 5.6e-17 S), or the
admittances of an inductance and a capacitance at resonance. The row is then scaled by that
rounding error, the scaled pivot is 1, and the condition estimate as well: the equations are
singular, but the factorization passes and the solution is the rounding error divided into the
right-hand side (3.6e16 V in the example), with a sign and a size that change with the order of
the components and the solver (#2). A cancellation spread over several entries (the
determinant of a loop gain of exactly 1) does the same with a condition estimate of 1e12; the
condition estimates of sound circuits reach 1e13, so the estimate cannot tell them apart.

Every factorization of a run (the steps, their parts and the operating points within them,
the second solution at `t = 0+`), of the dc solution and of the phasor solution of the steady
state, and of a frequency scan is therefore examined against what the elements wrote before
the sum. E holds, for every entry, the sum of the magnitudes written into it.

1. p = |u_kk| over the largest magnitude written into the row of the pivot (the dense LU
   keeps it while the elements write; the sparse one reads it from its entries and divides
   its row-equilibrated pivot by it). Where no p is below 1e-6, the solution is unique. This
   is the usual case and costs one pass over the pivots: the solutions that rounding alone
   fixed in the study of #2 had p below 1.3e-9 (those of the tests below 1.7e-11).
2. Otherwise the entries are written once more (dense) and summed, the connected sets that
   hold a pivot below 1e-6 are taken, and Skeel's componentwise condition
   ‖ |A⁻¹| E 1 ‖∞ over them (Skeel, "Scaling for numerical stability in Gaussian
   elimination", J. ACM 26(3), 1979) is estimated by Higham's estimator of the 1-norm
   (Higham, "FORTRAN codes for estimating the one-norm of a real or complex matrix, with
   applications to condition estimation", ACM Trans. Math. Softw. 14(4), 1988), applied to
   D_g A⁻ᵀ with g = E 1: its products are solutions with A and with Aᵀ (the transposed
   solution of the dense LU, and `solve_transpose_in_place_with_conj` of
   faer for the sparse one), at most 11. The estimate is a lower bound of the norm (0.6 to 1
   times it in random complex matrices), so only below τ/10, with τ = 1/(8ε) ≈ 5.6e14, is the
   solution taken as unique here.
3. Otherwise Bauer's componentwise condition, the spectral radius ρ of |A⁻¹| E (Bauer,
   "Genauigkeitsfragen bei der Lösung linearer Gleichungssysteme", ZAMM 46(7), 1966),
   decides, set by set: |A⁻¹| of a set is formed from its columns when the set has up to
   2000 unknowns or the solver is dense (whose matrix is in memory anyway), and a larger
   sparse set solves them again at every iteration. The sparse solver solves eight columns at a
   time, with the operations that each takes alone
   ([ADR 0049](adr/0049-solve-the-columns-of-the-examination-eight-at-a-time.md)).
   ρ does not change with a scaling of the rows or the columns and is at most Skeel's
   condition. It measures how near A is to a singular matrix entry by entry: the least d
   for which some A + D with |D| ≤ d·E is singular lies between 1/ρ and (3 + 2√2)·n/ρ
   (Rump, "Ill-conditioned matrices are
   componentwise near to singularity", SIAM Review 41(1), 1999). Above τ, a singular matrix
   lies within about 47·n·ε·E of A, a perturbation of the order of n times the rounding of
   the sums. The power iteration does not give ρ but an interval [lower, upper] that holds
   it, and the decision is made by the interval alone: M = |A⁻¹| E is a non-negative matrix,
   and for x > 0 the largest ratio Mx / x is at least ρ(M) (Collatz–Wielandt), so it is an
   upper bound. For x ≥ 0 with x ≠ 0, the least of the ratios (Mx)ᵢ / xᵢ over the rows
   where xᵢ > 0 is a lower bound: α is that least ratio, Mx ≥ αx, and since M ≥ 0 keeps the
   inequality, Mᵏx ≥ αᵏx for every k, so ρ(M) ≥ α. Every iteration multiplies three
   vectors: x, whose ratios give both bounds; x cut to the rows whose ratio was above τ in
   the iteration before, whose lower bound finds the part of a reducible |A⁻¹| E that holds
   ρ, where the rows of the other parts keep the least ratio of x low (a dependent source
   fed by the network); and x², whose upper bound the entries of x that the power iteration
   is still bringing down do not raise (a Jordan block, which the plain ratio approaches
   only like ρ(1 + 1/k)). The first iteration has no cut and x² is x, so it costs what
   it did. The lower bound is the greatest and the upper bound the least of the iterations.
   The iteration ends as soon as the upper bound is at most τ (unique) or the lower bound is
   above τ or NaN (E208, with the lower bound as the condition: it is a bound, not an
   estimate), or after 100 iterations (32 where |A⁻¹| is not in memory). The value of the
   last ratio is never taken for ρ, and neither is a small gap between the bounds. The
   bounds are those of the computed |A⁻¹| E, the columns that the factors give with their
   rounding, and not of an interval arithmetic: where ρ is within a few percent of τ the
   rounding of |A⁻¹| itself decides. With several connected sets, one above τ stops the run
   (the worst, NaN first); otherwise one that the iterations left between the bounds is
   reported, the one with the largest upper bound.

   E208 names the unknown of the largest entry of the vector that gave the lower bound and
   the elements whose entries in its row and column cancel (the sum below 1e-3 of the
   magnitudes written).
4. Where the iterations run out with the bounds on both sides of τ, the examination is
   inconclusive: the solution is kept, the run goes on, and the run ends with W224 (one for
   the run, with the number of factorizations that were left undecided and the first time;
   for a scan, the frequencies; for the dc and the phasor solution of the steady state, their
   own, as E208 names them). It gives the number of unknowns of the set, the two bounds and
   the iterations. A run is not stopped there, because no option of the model could turn the
   check off, and a circuit near τ is as likely sound as not; what it asks for is a second
   run with the other `linear_solver` or the components in another order, or a small
   resistance in the loop. The summary does not count them apart from the warning.

**After a matrix that was refused.** Some trials may fail without ending the run: the shorter trial steps of
[the gaps](#gaps-are-decided-last), and the solution with the sources at the instant of an action. The
states can have changed in such a trial (an arrester has gone to another segment), and the steps that
follow do not ask for a new matrix where their stage coefficient is that of before. So when a matrix is
refused or singular, the part drops the factors of every other state and keeps the reason (`PartLu::failed`).
A solution that would need them ends the run with that reason, E208 or E200; the time in the message is that
of the solution. Before, it took the factors of the segment left behind with the currents of the new one,
and gave 1 V where an arrester held 101 V, without a warning (#400). Factors of the same state for another stage coefficient
stay, and so does the run where the states change back or a matrix that can be used is found first.

The same holds where the segments of a stage did not settle, even with the common search (E205): the
states have moved on, and the next solution that does not ask for a new matrix ends the run with E205.
Two places, which do not use the common search, are excepted: the trial of the start under the trapezoidal
rule ([the step after an action](#the-step-after-an-action)), and the second stage of
`t = 0+` under that rule. There the elements move once more after the last solution of a stage that did not settle,
and the factors of the segments before are kept. In the trial of the start this reaches only the
choice of half steps for the first step.

After the solution with the sources at the instant, to stop at the next solution would end sound runs: the
steps that follow have the segments of before, whose matrix is good. So where the matrix of that solution is
refused or singular after segments moved, the segments go back and the voltages are computed once more with [sums of node
equations](#nodes-that-a-small-resistance-joins-and-that-little-else-holds), held to a condition of 1e12
and refined. No voltage of this second solution enters the results. The operating points of machines and other elements without
segments follow it, as they follow every solution: they are the first guesses of the next one, so the results can
differ within the tolerance of that iteration. Where the operating points do not settle at the instant (E205),
there is no second solution. When it shows no open gap beyond its sparkover voltage
and no thyristor that would fire, the segments go back again, the matrix of the step is made again, and the
run goes on with W226 (#407, [ADR 0036](adr/0036-ask-the-gaps-by-sums-where-the-instant-cannot-be-solved.md)).
When it shows one, or gives no answer, the run ends there with the error of the failed solution. It is not left to
the next solution: the operating points of machines have followed the sums, and with them that one
can be solved: runs then went on without the gap, and without a warning. The search with shorter trial steps, which
could find such a gap, would need the refused matrix.

Those shorter trial steps can also be refused by themselves: the shorter the step, the less an inductance holds its
node. The gap then stays open and the run goes on, with W226 if the matrix was refused or singular: whether the gap should
have sparked over is not known (#411, [ADR 0039](adr/0039-say-where-a-run-went-on-without-an-answer.md)).
W226 also says where the states were settled all at once because they did not hold with the gaps decided last, if a gap
sparked over by it (a thyristor alone does not count), where no second solution confirmed the one at t = 0+, and where
the controls were given a solution at t = 0+ that rounding had fixed ([above](#the-trial-at-t--0)).

The factors are those of the factorization, to the last bit, wherever the solution is unique.
Before a row is written, the matrix of the regular stages is factorized and examined after the
solution at `t = 0+` (the steps reuse it), so a run whose steps would be fixed by rounding
stops before its first row. The matrix of the nodal equations at `t = 0+` itself is not
examined: C/ε and ε/L stand side by side there, and ρ of a sound circuit reaches 7.4e16. Its
second solution, whose matrix has no large number, is, and where it is fixed by rounding the run
stops with E208 instead of keeping the first solution (or solves it by sums, next section). The trial factorizations that settle the
states of the diodes at t = 0 share the nodal matrix and are examined, with the limit 1e12
([above](#the-trial-at-t--0)); a refused one does not end the run by itself, because its solution is not kept. A frequency scan leaves the row of such a frequency
empty (W193); one that step 3 cannot decide keeps its row and is named in W224.

The thresholds come from the random circuits of the study of #2, run in 8 orders of their
components with both solvers (`not_unique.rs` keeps one of each family). The examination
stopped every run of 11 families that used to complete (3,324 of 17,600: one node whose
conductances a `vccs` cancels, the common mode of two such nodes, through a chain, beside a
capacitor at `t = 0+`, with the dc steady state, after a switch closes, a `ccvs` whose
transresistance is the resistance of its loop, a `vcvs` of loop gain 1, parallel L-C
resonances in the phasor solution), and left the circuits of the study whose gains are 1e-6 to
1e-12 off the singular ones as they were, to the last bit (6,400 runs). In the tests of the workspace
(4.5 million factorizations) and the examples, 0.03 % of the factorizations of the steps went
beyond step 1, and the largest ρ of a sound circuit was 2.0e13 in a step (a widened `t = 0+`,
W222), 7.7e12 in a second solution at `t = 0+`, 2.3e10 in a phasor solution, 2.7e8 in a scan and
4.0e7 in a dc solution, 28 times below τ and more; the circuits of the tests that rounding
fixes had ρ of 8.0e15 and more (4.9e15 and more in the study).

Step 3 used to end, when its iterations ran out, with the last ratio ‖y‖∞ / ‖x‖∞ of the
iteration, which is neither bound of ρ, and the bounds alone did not decide. In 3,266 runs of
the study that reached step 3 (every one an E208), 322 (9.9 %) of those of the
families of dependent sources and switches (|A⁻¹| E is reducible there: a dependent source
reads a network) ended that way, with a ratio that happened to lie above τ; and 37 of the 142
examinations of step 3 in the tests of the workspace. Where the ratio is wrong, a matrix passes whose ρ is 1.02 to 18 times τ
(a second radius hidden behind a component of the eigenvector 1e9 smaller, in 3 unknowns
with 300 iterations and in 2003 with 12), or stops one whose ρ is 0.95τ to 0.999τ (a
Jordan block, 2002 unknowns with 12 iterations): `unique.rs` has them as tests. With the
three vectors every one of these settles in four iterations or fewer, the 322 and the 37 in
two, and none is left inconclusive; the
24,000 runs of the study (17,600 and the 6,400 near the singular circuits) end in the same
status, code and components as before, and the 50 models of the examples and benchmarks give
the same `result.csv` and `events.csv` to the last bit. A set whose interval cannot be closed
needs ρ within the rounding of τ, or a |A⁻¹| E whose iteration does not converge (a periodic one,
[[0, p], [q, 0]]), which no circuit of the study or tests has made.

What it does not prove: p is a pivot of partial pivoting, which does
not reveal the rank, so a matrix singular to rounding whose pivots all stay above 1e-6 of what
was written into their rows (a matrix of the kind of Kahan's) would pass; no circuit of the
study came near. Step 2 is an estimate (a lower bound of the norm, taken with a margin of 10):
only step 3 gives bounds, and those of the computed |A⁻¹| E. A circuit that step 1 passes, and
the nodal matrix at `t = 0+` (but for the trial that settles the diodes), are not examined. Circuits of thousands of unknowns that are
built to be 1e-12 off the singular ones are not the ones of the study: a chain of 2,500 stages
with the gains 1e-12 off has ρ above τ and stops with E208, in the version before as well.

### Nodes that a small resistance joins and that little else holds

A small resistance Rm (1 mΩ) between two nodes that inductances alone hold is sound: the sum of
the two node equations fixes the common voltage of the nodes. In the assembled matrix, though,
the conductance 1/Rm stands in the same diagonal entries as the ε/L (1e-13 S) that holds the pair at
`t = 0+`, and its rounding hides it: ρ of the second solution is above τ, and the run stopped with
E208 although the circuit fixes the solution. Three things together let such a run go on.

1. **Sums at `t = 0+`** (`sums.rs`). Only where the matrix of the second solution is refused, the sets of
   nodes are looked for that are joined to the rest 1e9 times weaker than within. In each, the equation
   of one node is replaced by the sum of the equations of the set, formed from the values as every
   element wrote them (+g and −g of one element), before any of them is rounded: what joins the nodes
   of the set cancels exactly, and what holds the set remains. It is a change of rows that can be
   undone. Values of different components are never paired: where those cancel, rounding fixes the
   solution, and E208 stays. The new matrix must have a condition shown to be at most 1e12.
2. **A limit of 1e12 in the steps.** A part that `t = 0+` solved by sums is marked to the end of the
   run, and every later matrix of it (after a switch has opened, or over a short part of a step) must
   have a condition shown to be at most 1e12, whatever its pivots. Otherwise the run stops with E208 and
   the text "is not resolved". For a part of a step below the shortest part (`min_part`) that matrix is not
   asked for: the matrix of a whole step solves it, with W276
   ([below](#switching-instants-within-a-step)). Parts without the mark keep τ. A matrix refused in this way stays refused:
   the refusal is kept (`PartLu::failed`), the factors of the part are dropped, and every later matrix
   and every later solution of the part answers with it. So the run stops also where the matrix
   belonged to a trial whose failure is otherwise passed over, such as the shorter trial steps of
   [the gaps](#gaps-are-decided-last), the second order in which their states are settled, or the trial of the
   first two steps of the trapezoidal rule (there also for a matrix refused in what lines join to the part,
   but not where the part takes the half steps after t = 0 without the trial). It stops as well where nothing asks for a new matrix afterwards:
   in the solution with the sources at the instant of an action an arrester can change its segment, and the
   steps that follow have the stage coefficient of before. With the factors of the segment left behind they
   gave 1 V where the arrester held 101 V. The time in the message is then that of the next stage, not
   that of the action.
3. **Refined solutions.** Every solution of a marked part is refined with a residual of twice the
   precision, against the values as the elements wrote them and a right-hand side that keeps the rounding
   of its additions, in at least two steps and until the corrections settle. Without it the trapezoidal
   rule adds up the rounding of every step (3 V of 13 kV after 1,000 steps at a condition of 5e11).

A synchronous machine in such a part forgets the operating point that it took from the first solution at
`t = 0+`, which rounding fixed, and finds it again from the solution by sums. Where the operating points do
not settle within 50 solutions, other parts go back to the nodal equations. In a marked part these hold
rounding alone, and segments that agree with them say nothing: the [common search](#finding-the-segment)
over the segments only gives another place to begin, and the stage at `t = 0+` ends with a second solution
that every operating point agrees with, none in doubt, or with E205 (as in any other part where segments on the way give a
matrix that E208 does not refuse). Where the refinement of the second solution does not settle, another
part keeps the nodal equations; a marked part stops with the E208 that called for the sums. In the steps after `t = 0+` the common search
serves a marked part like any other, with the refinement of point 3.

**The start from the steady state.** The phasor equations hold the same 1/Rm. Their rounding leaves a
difference δ between the currents on the two sides of Rm, and `t = 0+` makes L·δ/ε of it: 20 % of the
largest voltage in one circuit. Refined phasors remove it, but would change the start of runs that need no sums.
So the run starts as it always did. Only when its `t = 0+` is refused where a set of nodes is
weakly held, or its first row departs from the steady state (below), is the circuit built again from the model and started a second time, with refined phasors
and the sums allowed. Nothing of the first start is left but the reason of its refusal: states, operating
points, control blocks, events and counts are those of a circuit built anew (`start_again_tests.rs`). The
reason is kept because the second start can pass the examination by a hair where the first did not, and its
second solution then not settle: the nodal equations, which hold rounding alone, would end `t = 0+` as if
nothing had been refused (-1.1e9 V where 19 kV was right, in one circuit). So in a second start no part keeps a
solution of the nodal equations that no second solution confirms, whether the first start refused
that part or stopped before it; the run stops with the E208 of the first start. There is no second start, and E208 stays, in a
model with control DLLs and where the refusal comes only after an external controller (a callback
of the Python or WebAssembly interface) has been called for t = 0.

Where `t = 0+` is not refused, the same δ gives a voltage of about 1.1e-16·Z/Rm of that of the circuit, with Z the least of
L/ε, the leakage to gnd and ε/C at the node, whatever the voltage (#515). Behind 0.1 H, 10 µΩ and 1 GΩ it was 0.6 to 1.1 % of the voltage at steps
from 0.1 to 100 µs. So the row of t = 0 is compared with the steady state, and
where a node voltage departs from it by more than 1e-5 of its amplitude the run starts again with refined phasors, once
([ADR 0068](adr/0068-start-again-with-refined-phasors-where-the-first-row-departs.md)). Such a start is not a refused one: the solutions of the
nodal equations may stay, and a refusal still gives it one more start. Of 6,300 random circuits 372 had a first row off by more than 1e-3, and
17 have. The example and benchmark models depart by 1.0e-7 at most and do not start again.

**Initial states that contradict the circuit.** An inductor whose initial current has no way on gives
L·i/ε at `t = 0+`. So does an inductor that starts from 0 A and that a current source feeds which is not 0 at
`t = 0`. The last digit of that voltage X, 1.1e-16 X, stays in the states, and no refinement
removes it. After `t = 0+` the largest voltage of a marked part is therefore set against that of a step from
the same states, and above 1e10 times it the run stops with E208, whose hint names the initial
current or voltage as the cause. Under 2S-DIRK the ratio stays near 3e5; under the trapezoidal rule it
reached 1e15 in random circuits. In those with a ratio above 1e8 the error of a run was at most 22
times 1.1e-16 of the ratio, 2.4e-5 at the limit.

That step is one stage of backward Euler, and it can be an impulse as well. An inductance L₀ whose current
i has no way on, read by a controlled source of g siemens that feeds two inductances (L together), gives
g·L₀·i/ε amperes and so L·g·L₀·i/ε² at `t = 0+`: 3.3e24 V for 100 A in 0.5 H, 10 mS and 1 mH beside 2 mH at
10 ns. The first of the two half steps of a damped start still has 6.7e18 V, 5e5 times less, and the second
1.3e5 V. The states that the first leaves are computed from differences of its voltages, right to 1.1e-16 of the
voltages themselves; the second makes voltages of what is lost, here 8.0e6 V. Under the trapezoidal rule the run
therefore also measures this, once, in every marked part: each node voltage of the first stage is moved
alone by a part of itself (2⁻²⁰, scaled back), the elements say what the next stage gets of it, and the changes of
every voltage are added up without their signs. Where 1.1e-16 of that sum is above 1.1e-6 (the same 1e10) of
the largest voltage of the same connected set in the second half step, the run stops with E208. Where
the start is not damped, the two stages are whole steps, which carry the impulse on with a change of sign, and the
voltage to compare with is still that of the second half step. It costs, once per run, a solution and an
update of the states of all elements of the part per node whose voltage is not 0.
2S-DIRK does without: it starts from the states before `t = 0`, not from those that the impulse leaves.

**What stays.** The current that an inductance keeps from step to step is a double: its rounding u·I is
a voltage u·I·L/h, which the trapezoidal rule adds up and 2S-DIRK damps (up to 5.6e-3 of the largest voltage in
random circuits with large currents and short steps). The same circuit without the small resistance gives the
same. A negative resistance that cancels a parallel resistance leaves a conductance that only the
rounding of the data decides. Where initial currents contradict each other as well, the last digit
of an input can fix the voltages, and the limits above do not see it: in 3 of 4,425 random runs that E208
stopped before, the result was off by 1.6e-3 to 5.4e-2 without a warning, while one last digit of the data
moved it by 1.8e-2 to 2.4. Those are the sizes in this sample and no bound: the error can be as large as what
the last digit moves. The circuit without the small resistance gives the same values, also
without a warning. Parts that `t = 0+` did not solve by sums are as before
([capabilities.md](capabilities.md#what-it-cannot-do-yet)).

## Parts of a circuit that are solved on their own

A travelling-wave line has no matrix entry between its two ends: to its nodes an end is a
conductance matrix and a current that is known, because it left the other end at least one
travel time, and so at least one time step, earlier ([Travelling-wave lines](#travelling-wave-lines)).
Where only such lines join two sets of nodes, the system matrix is block diagonal and the
blocks can be factorized and solved one by one, in any order or at the same time
[Dommel 1986; Falcão et al. 1993; Marti and Linares 1994]. `simulation.partitioning` uses
this.

**Division.** The nodes of the model are joined by every component except, for a
`bergeron_line`, `frequency_dependent_line`, `phase_domain_line`, or an `inductor`/`coupled_rl`
with [`"artificial_line": true`](#artificial-one-step-lines), across its two ends (the
conductors of an end stay together: its
conductance matrix couples them). The connected sets are the parts. A line whose two ends
lie in one part, because a pi line, a transformer or any other component also joins them,
is an ordinary element of that part (for an artificial line, validation emits W351); the others
are the links between parts. Islands
that nothing joins are parts as well. With `auto` (the default), two parts that a physical line
joins are put together again while they have no more than 48 named nodes between them (16
three-phase buses): every part and every link costs 10 to 50 ns in each step (the port
buffers below), which is 3 to 30 % of the step when a part is a single bus with a load.
Parts separated by an explicit `artificial_line` are never merged back under `auto`.
`every_line` divides at every line, `off` not at all (an artificial line under `off` also
emits W351).

**What a part owns.** Each part has its unknowns, numbered from 0 (node voltages, then
the inner nodes and branch currents of its components in the order of the model), its
matrix with its own choice of dense or sparse LU (`linear_solver` `auto` by the size of
the part), its factors, its right-hand side and its solution. The elements of a part are
built with the numbers of its unknowns and are handed the slices of the right-hand side
and of the solution that belong to the part; nothing an element writes lies in another
part. A link numbers the nodes of its two ends from 0 on its own: before a stage the
solver lets it write its known currents into a buffer of its own (its *ports*), from which
each part adds those of its nodes to its right-hand side, and after the stage it copies
the voltages of those nodes into a second buffer, from which the link takes its new
samples. The conductance matrices of the links are added to the matrices of the parts
when these are factorized. The phasor solution of the steady state is the exception:
there the two ends of a line are coupled, and one matrix over all parts is solved once.

**A step without a switching action** (almost every step). The line computes the history
terms of both stages of a step when the step before it has ended: every stage reads one
travel time back, at or before the start of its step. So before the step, each link writes
its port currents for every stage; then each part solves all stages of the step and
advances its elements, with the stage iteration of its nonlinear elements and machines
([Operating points within a stage](#operating-points-within-a-stage)) kept within the
part, and computes the outputs and measured quantities that its elements carry; then each
link is advanced over the stages and writes the port currents of the next step. Within
the step a part reads its own elements and port currents that were written before it
started, and writes only its own memory; a link reads the solutions of the parts when all
of them are done. There is no order among the parts, and none among the links, that the
result could depend on.

**A step with a switching action** (issue #51). Every part takes the step on its own,
with its own switching actions: the actions of its elements at the grid point (a switch, a
fault, a gate signal read there, a diode that the solution at the grid point contradicts),
the trial solution that settles the states of its diodes after them, and with
`switching` `"interpolated"` its own instants within the step (the zero crossings of its
diodes and contacts, the times of its switches, the instants at which the gate signals of
its elements cross their thresholds), each with the trial solution after it. A part in
which nothing happens takes a regular step, also when another part splits the same step
at three instants. What makes this exact: a link reads one travel time back, and when every
travel time of a link is longer than one step, that lies at or before the start of the
step in the histories of both of its ends, whatever the places at which either part
solves the step. So each end of a link keeps its own history (the samples at the places
where its part was solved), the reading interpolates in each at the same time, and an
action gives the second sample of its grid point or instant to the ends in its part only.
Nothing a part reads during the step is written by another part, and the result does not
depend on the order of the parts. The variable `OPENKEITO_PART_ORDER` (`reverse`, or a
number from which a shuffle is drawn) solves the parts of every step in another order, to
check that; the tests do the same with `Simulator::with_part_order`. A diode that changes
its state and changes it back at one instant (at the grid point and again at an instant
taken at it) changed nothing, and both events are dropped, as over the whole circuit: a
part looks for such pairs among its own events of the step, so the events of other parts
solved in between do not decide it. A step in which no part acts and none has zero
crossings to look for is solved as a step without an action (side by side on the
threads); the result is the same either way.

What the result differs in from the circuit solved stage by stage over the whole (as
before; `OPENKEITO_WHOLE_SWITCHING` set in the environment, or `partitioning` `off`): a
part without an action no longer takes the stages that follow an action elsewhere (the
backward-Euler half steps of the trapezoidal rule, the half steps after a gap sparked
over), is no longer split at the instants of other parts (two steps of the method over
the parts of the step against one over the whole), no longer settles its diodes with a
trial solution after an action elsewhere, and its line ends keep their own solution at
the instant of an action elsewhere, where the run over the whole puts the straight line
back through the two solutions after it. Each of these is an error of the method of the
order of a step, not an approximation added. Under the trapezoidal rule a part also takes the
[three stages after a corner](#the-steps-after-a-corner-of-a-source-waveform) only after the
corners of the sources that lines join to it, not after those of a circuit apart from it.
Against a solution at a tenth of the step,
the diode bridge of `tests/partition.rs` is as far as the undivided run (each column within
1 % in the largest difference and 5 % in the root mean square); eight PWM inverters on
lines at 10 µs are up to 1.6 times as far (the undivided run splits every part at the
instants of all eight, about 4.6 parts per step, and so takes finer steps), 1.05 to 1.2
times at 2 µs, and the two agree to 9e-5 at 1 µs ([performance.md](performance.md)).
The thresholds of the diode states of a part take the largest values of that part up to the
start of the step and the condition estimate of the part's own factors, and its shortest
split part takes the largest regular-matrix condition estimate of that part so far
([ADR 0009](adr/0009-per-part-diode-peaks-and-condition-number.md)); neither depends on
other parts.

The steps are solved over the whole circuit, as before, when a link cannot be solved
apart: a travel time of one step (the second stage of the step reads the start of the same
step, where the other end keeps a second sample after an action of its own part), a
frequency-dependent line between parts, or a line end with nodes in two parts; and when a
control block changes its state within a step on previewed signals (`flip_flop`,
`hysteresis`, and with `interpolated` a `timer` with `count_from` `"instant"`, which the
dead time of a `two_level_bridge` uses: their instants would be met out of their order;
`solver.switching_whole_reason` `"a latch"`), or when the variable
`OPENKEITO_WHOLE_SWITCHING` is set in the environment (for comparisons; it applies to every
run of the process). The summary says whether the parts take their own actions
(`solver.switching_by_parts`) and, when not, why (`solver.switching_whole_reason`). The
solution at t = 0+ is solved over the whole circuit.

**Factorization.** A part keeps the factors for the stage coefficient of the regular
stages, and those for one other coefficient (the backward-Euler half steps after a diode
cut a current, the part of a split step). Each part counts the changes of its matrix (a
switch or a fault that acts, a diode that changes its state, an operating point that
moves a stamp); factors are those of the count they were computed for, and are computed
again only when it has moved on. A fault therefore factorizes the matrix of the part it
lies in, at each of its actions, and no other (in a ring of 12 parts: 4 factorizations of
one part for a fault and its clearing at three current zeros, where the undivided circuit
factorizes its one matrix 4 times). A change of the stage coefficient, as in a split
step, factorizes the parts that are split, each for its own coefficient; the others keep
the factors of their regular stages.

**Threads.** `simulation.threads` (default 1) is the largest number of threads, or
`"auto"` for as many as the machine offers: the logical processors that the process may run
on (on Windows those of its affinity mask, which `std::thread::available_parallelism` does
not read there; the mask is that of one processor group, the primary one on a machine
with more than 64 logical processors, so the count is 64 at most, as with std; on Linux its
affinity and the CPU limit of its cgroup; on macOS, which has no affinity masks of
processes, every logical processor). The threads are started once per run, as many
as asked for, the cores and the parts allow, and wait for the next step in a loop; a
thread that has had nothing to do for some milliseconds goes to sleep, and only a step that
has work for it wakes it. Waiting in a loop presumes a core for each thread: with fewer (an
affinity mask of one core, other programs, several runs on threads at once), a waiting
thread keeps the core that the thread it waits for needs until the system takes it away,
milliseconds per step. Once the thread of the time loop has waited 2^15 rounds of its loop
(some hundred microseconds) for one hand-over, every waiting thread of the run offers its
core to another thread every 64 rounds (about 1 µs), for the rest of the run; offering it
from the start would make a step on enough cores 1 to 2 % slower (the IEEE 39-bus system
on 8 threads), and tasks that long or a thread that wakes up late start the offers on
enough cores too, where they then cost nothing measurable. The parts of a step without
an action are dealt out in groups of neighbouring parts of about equal size (unknowns
plus elements), four groups per thread so
that a thread on a slower core holds up less, on as many threads as the work of a step
pays for (100 unknowns and elements per thread, below); the links likewise. A step hands
them its groups by storing one number, and the thread of the time loop takes groups as
well. In a step with switching actions whose parts take their own actions, the parts are
dealt out in one group per thread, balanced by their size (the largest first, each to the
group with the least so far), and a group is always solved by the same thread, so that
the data of its parts stay in the caches of one core. The size of a part does not say how
often it switches: a PWM inverter whose carrier is four times as fast takes about three
times as long per step, and two such parts in one group hold every step up. With at least
three parts per thread, while the threads stay the same (the choice of the threads below
holds, or the run has its threads exactly), each part therefore counts its switching
events, and at the end of a window of 512 steps the weight of a part is its size times
1 + 4 e, e its events per step in the window (in rings of PWM inverters with carriers of
different frequencies the time of a part followed its events with a correlation of 0.96
to 0.995). When the groups made by these weights, in the same way, have a largest weight
below 0.9 times that of the groups in use (by the same weights), they solve the following
steps: at most one change per window, and the threads are not searched again for it. A
search for the threads or a change of the threads ends the window, and the next one starts
from nothing. Groups made later for another number of threads take the weights of the
last change, and so does the next search for the threads (below). No clock is read, so the
counts, and with them the groups and the steps at which they change, are the same in
every run on the same threads; a group decides only which thread solves a part, not what
the part computes or the order in which the step takes in what the parts did, so the rows,
events and counts are those of one thread to the last bit whatever the groups. With one or
two parts per thread the heaviest part of a step decides, and which part that is changes
from step to step with the carriers, so moving parts between groups does not help; and on
cores of different speeds, where `"auto"` takes many threads, one part per fast core gained
nothing. Each part takes its grid point and
the rest of its step in one task, so that the step hands the parts over once. Where a part
could still turn out to have nothing to do in the step (it reads no control signals, and
nothing in the circuit iterates), the grid points are handed over first and the rest after
them: such a part then solves the regular stages of the step from the currents of the
lines that the thread of the time loop computed between the two, for all parts at once.
On the threads, with `interpolated` switching, a step is one hand-over all the same when
some part looks for zero crossings (a fault, a diode, a gap) or reads control signals in
every step, so that no step can be one without actions over the whole circuit (issue
#19): a part in which nothing happens then takes its step as the others do and reads the
currents of its own line ends, from the same samples at the same places as the thread of
the time loop does, so the rows are the same bits either way. The second hand-over and
the currents of all lines computed on one thread between the two cost more than the
reading in the parts (a ring of 1000 buses on eight threads: about a quarter of its step,
[performance.md](performance.md#one-hand-over-per-step-on-the-threads-issue-19)). One
thread keeps the two calls: it hands nothing over, and there the currents read once for
both ends of a line cost less than each end reading its own (one call took 0.7 to
5.4 % longer). So do `grid` switching and circuits whose steps can be without actions. A grid point that
fails ends the step after the grid points, as with two hand-overs: what the parts did after
theirs is not counted. Each
end of a line between parts then reads the other end as it was at the start of the step
(a copy that the other end brings up to date when it has solved the step, one for even and
one for odd steps), so that no end reads what another thread writes. One thread that solves
the parts in the order of the model reads the other end's own history instead, with no
copy, and as it was at the start of the step too: the actions the other end counts (after
eight actions a line reads its delayed values the old way) are those at the start of the
step, and a value of an earlier step that the other end changed during the step (the value
just after an action, once the second solution after it is known) is read as it was. Both
ways read the same values, so the rows do not depend on the threads. The history terms
of the regular stages of a line are kept for the step: shared by both ends on one thread
only while the end that reads them has not changed its history in the step (an action at
the grid point, the samples after it), since they are those of the start of the step;
each end's own otherwise, and for the change count of its history. Steps without an
action use fewer threads than the run has when the work of a step is below 100 unknowns
and elements per thread (measured: below that, handing over and waiting, of the order of
1 µs per step, cost more than the threads save). Whether the threads gain in a step with
actions depends on how much each part has to do (switching instants, the size of the
parts) and on the cores (on cores of different speeds, the parts given to the slower ones
hold a step up), which the model does not tell, so the run measures how many threads to
use. Nothing is assumed of the processor (which cores are fast, whether threads share
a core): the run uses the time of its own steps, the work of its parts (unknowns plus
elements) and its number of steps. The candidates are the ladder 1, 2, 4, 6, 8, 12, 16, 24,
32, 48, 64, 96, 128 below the threads of the run, and the threads of the run, without a
number that leaves the heaviest thread as busy as a smaller one does (the groups of parts
are those of the run: a number whose largest group has no less work than that of the
number before it is left out, as 6 threads for 8 parts of equal work, which leave 2 parts
to a thread as 4 do; after the groups were made again from the switching events, the
searches that follow make the groups and their loads by those weights, and start from the
choice or the most threads of the new ladder below it). The first 64 steps are solved on the most threads. The search then
measures three anchors, in this order: the number of threads that the work of the parts
pays for (the same as for the steps without an action), the most threads, and one thread;
the most threads is not first because the first steps of a run make many threads look
slow. From the best of them it walks along the ladder: down while fewer threads are within
5 % of the best so far, up only while more threads are at least 5 % faster than the
present choice. When the best of the others is within 10 % of the choice, both are
measured once more, and each counts with the smaller of its two means (so that one slow
segment of the better one does not decide). The choice is the fewest threads within 5 % of
the best: a gain below 5 % is not worth a thread, and noise of that size does not move the
choice up the ladder. A candidate is measured in a segment of consecutive steps: at least
64 steps and 2 ms of counted time, at most 512 steps (a run of fewer than 20480 steps has
at most a fortieth of its steps, and not fewer than 32); the first 8 steps (threads waking
up, data moving between cores) and the slowest eighth (the system paused the run) do not
count, and the segment is the mean of the rest. A segment ends early when its fastest
counted step, after 8 counted steps, is more than 1.25 times as slow as the best so far, or
when its mean after 16 counted steps is more than 1.5 times as slow, so that a candidate
that does not pay costs 16 to 24 steps (one thread on 1000 buses is 4.5 times slower than
the best). The choice solves the next 16384 steps, and then the search starts again from the
choice, the most threads and one thread. A caller of the solver can ask for the first
search only, whose choice then holds to the end of the run also when the load of the parts
changes later, or for none, which solves every step on N threads (at most the cores and the
parts) (`--thread-search once` and `off`, `Simulator::set_thread_search`; the rows, events and counts are the same). With
`threads: N` the ladder ends at N (or at the
cores and parts that allow fewer). (Short blocks of the candidates taken in turn favoured
more threads: on the IEEE 39-bus system divided at every line, one thread looked like 24 to
29 µs per step and 24 threads like 20, where runs held on them take 22.3 and 27.4.) The
search is only for the steps of a circuit whose parts take their own switching actions; a
circuit whose steps with actions are solved over the whole circuit uses the threads that
the work of a step pays for, without measuring. What the run chose is in the summary
(`timing.thread_choice`, [model.md](model.md#what-a-summaryjson-means)), and with the
variable `OPENKEITO_THREAD_LOG` set (to anything but an empty value or `0`) every segment
and decision goes to the standard error stream, which a run does not need to be able to
write. Threads that a step
does not use sleep at once, since threads waiting in a loop slow the others down. The
choice holds for every step of a divided circuit; with the variable
`OPENKEITO_EXACT_THREADS` set in the environment (to anything but an empty value or `0`)
a run uses exactly the threads it is given (for measurements of the time per number of threads), and `solver.threads` reports
the most threads that solved a step, which can therefore
differ between runs of the same model, while the rows cannot (see
`docs/performance.md`). Sequential and parallel runs give the same rows, events and counts
to the last bit, on any number of threads, also when they fail
([ADR 0024](adr/0024-a-failed-run-leaves-the-same-on-any-number-of-threads.md))
(tests: circuits that fail in every step of a hand-over, for six kinds of failure; a ring
with a fault under both methods,
also on one, two, three and eight threads in three orders of the parts, where the steps on
the threads are one hand-over and those on one thread two;
diodes with switching at grid points and within steps; a synchronous machine with surge
arresters; a machine with a grid-following converter; 480 random rings of two to five PWM
inverters, more than 300 of them divided, with `grid` and `interpolated` switching, lines
of one to two steps and faults, each in the order of the model and the reverse, on one,
two and three threads, and the first 40 of them again with the groups made anew every two steps,
on two and three threads exactly and with the search for the threads). WebAssembly has no threads; there,
and with `threads` 1, the same code runs the groups one after the other.

**Divided against undivided.** Solved over the whole circuit at every action, the
equations are the same and the order of the eliminations and of the sums is not, so the
results agree to rounding and not to the last bit. The bound is that of the
[linear solver](#linear-solver): the condition estimate times 2.2e-16 of the largest
values per solution. Found: 3e-13 of the largest value for a ring of 12 buses with a fault
(bound 2e-8), 1e-10 and 1e-9 for a diode bridge between two lines with switching at grid
points and within steps (bound 2e-4; the same events at instants within 1e-12 s), 3e-13
over 3000 steps with a synchronous machine and arresters. With the parts taking their
own actions (the default), the differences above are added (`tests/partition.rs`): the
ring under 2S-DIRK stays at 2.7e-13 (the step after the fault is a regular one, and the
lines, with travel times of 3.38 and 4.58 steps, read nothing between a grid point and the
first stage after it), under the trapezoidal rule 9.4e-4 (only the faulted part takes the
half steps of backward Euler); the machine with a grid-following converter 1.8e-5; the
diode bridge 5.1e-2 with switching at grid points (a diode turns at another grid point)
and 1.2e-2 within steps, while both runs are up to 0.5 from the solution at a tenth of the
step (at the fronts of the waves on the lines) and the division does not take them
further from it (each column within 1 % of the undivided run's error). The examples: only
`line_areas.json` changes, by 1.3e-6 of the largest value, with the same events.
Equality to the last bit would need the same pivots and the same order of the sums in the
right-hand sides, which the numbering within the parts and the port buffers give up; it
holds only where no line joins parts (then the circuit is one part and the run is the one
of `off`, bit by bit). Outputs keep the order of the model. Events are recorded in the
order of time; at one grid point, those of the elements that act on their own (switches,
faults, sources) come first, then those of the elements that read control signals, then
the changes of the diodes, thyristors and gaps, each in the order of the model's
components (the phases of a fault, whose events are named after them, in the place of the
fault), as in the undivided run. With the parts taking their own actions the events of
a step are put in that order when the step is done (test
`events_of_one_instant_keep_the_order_of_the_model`).

**What an element with decoupled ends promises** (`Element::decoupled_ends`): no matrix
entry between its ends; no unknowns, operating point or switching state of its own; a
stamp that depends on the stage coefficient only; and, in a step that no action precedes
and that is not split, right-hand sides of all stages that follow from the solutions up to
the start of the step. A link whose ends are solved apart (`LinkEnds`) also promises that
what each end reads in any step follows from the solutions of both ends up to the start of
the step, whatever the places at which they are solved in it.

## Verification

`crates/openkeito-core/tests/analytic.rs` compares both methods with closed-form solutions of
linear circuits and checks that halving the time step divides the error by about 4.
`crates/openkeito-core/tests/convergence.rs` runs a case of each family of components at h,
h/2 and h/4 (h/8 where the orders scatter), against a closed form, the steady state of the
phasors or a run at a much smaller step, and checks the observed order
log2(e(h)/e(h/2)) of every halving and their mean against the expected order, each case with
the range it allows and why (`tests/common/convergence.rs`). Second order with both methods:
an RLC circuit (measured 2.000), a `vcvs` between two RC stages (2.001 to 2.004), a fault
behind a transformer and a pi line (1.98 to 2.02), a synchronous machine with its exciter
and governor (1.99 to 2.03), a switch and a PWM buck converter with their instants within
the step (2.000 to 2.003) and the steady state of a Bergeron line read between its samples
(2.000). Second order on average: a saturable reactor behind a diode (means 1.86 and 1.95)
and a frequency-dependent line (1.99 and 1.97), whose halvings scatter (1.55 to 2.51) because
a breakpoint, an instant or a reading falls at another place within the step at every step.
First order, on purpose: a switch moved to the next grid point (`switching` `"grid"`, 1.001
and 1.002) and a current loop closed through a controlled source, which acts one step late
(1.06).
`crates/openkeito-core/tests/metamorphic.rs` runs representative examples as they are and
with their components reversed and shuffled, their components renamed, their nodes and
buses renamed and with the dense and the sparse solver, and a divided circuit also on 2 and
3 threads, with its parts in other orders and undivided (`tests/common/metamorphic.rs`).
Renaming, the threads and the order of the parts leave every bit, event and count. Reordering
and the solvers change the rounding: relative to the largest value of the columns of each
kind, the largest differences recorded on Windows and on Linux go from 5.4e-16 (dependent
sources) to 4.0e-8 (the fault behind a transformer), and each case allows 100 times its own.
The bound (100 + N)·κ·ε would allow 6e-4 to 6e-3 where diodes and thyristors make the
condition estimate κ 1e9 or more. The circuit of issue #2, whose solution is not unique,
stops with E208 under every transform.
`crates/openkeito-core/tests/power_electronics.rs` checks the buck converter (continuous and
discontinuous conduction, PI control) and the single-phase diode bridge (resistive and
capacitive load) against exact and textbook solutions; every tolerance is derived in a
comment.
`crates/openkeito-core/tests/switching.rs` repeats these circuits with switching instants
within the step, against the exact solutions for ideal instants (second order), and adds a
six-pulse rectifier with commutation overlap against V_d = (3√2/π)·V_LL − (3/π)·ωL_s·I_d
[Mohan, Undeland, Robbins], a switch and a step source at times between grid points, and
contacts and fault phases that open at their current zeros.
`crates/openkeito-core/tests/thyristor.rs` checks the six-pulse phase-controlled converter
against U_d = (3√2/π)·V_LL·cos α − (3/π)·ωL_s·I_d and the overlap angle from
cos α − cos(α + u) = 2ωL_s·I_d/(√2·V_LL) [Mohan, Undeland, Robbins, ch. 6] as a rectifier
(α = 15°, 30°, 60°) and an inverter (α = 150°), the firing instants, the diode rectifier
for a gate that always fires, and the first-order delay of the firing at grid points.
`crates/openkeito-core/tests/dependent_sources.rs` checks the four dependent sources against
closed forms in circuits of resistors (relative 1e-12; the errors found are near 1e-16),
including a loop of the output of a `vcvs` and the sense port of a `cccs` that the output of
the `cccs` closes (W144, 1.9e-16), an
inverting amplifier with a `vcvs` of gain 1e5 and 1e6 at three time steps (3.3e-16), the
same amplifier one step late (a growth of −A·R_in/(R_in + R_f) per step, to 1e-6), a `vcvs`
charging an RC circuit (order 2.001 with the trapezoidal rule and 2.007 with 2S-DIRK, the
same rows as a voltage source of the same value), a precision rectifier (switching within
3.5e-13 s of the zeros of the input, the output within 8.9e-16 V of the piecewise-linear
solution), the steady state and the frequency scan (1e-12), and the division into parts.
`crates/openkeito-core/tests/ideal_transformer.rs` builds an ideal transformer from a `vcvs`
and a `cccs` per phase and compares it with `three_phase_ideal_transformer` and with
`transformer` (see [model.md](model.md#dependent-sources)).
`crates/openkeito-core/tests/three_phase.rs` compares the fault currents of all fault types,
bolted and through resistances, with symmetrical components; the voltage ratio and phase
shift of every vector group, the short-circuit current from u_k and the magnetizing current
from i_0 with the equivalent circuits; the zero-sequence path of an YNd transformer; and the
open-end voltage of pi lines with the ABCD parameters of the sections and of the
distributed line. Phasors are taken by a Fourier transform over the last period after the
transients have decayed. At h = 20 µs and 50 Hz (ωh = 6.3e-3) the relative errors are
3.2e-6 for the trapezoidal rule, which is (ωh)²/12 as its frequency warping predicts, and
4e-7 to 1.2e-6 for 2S-DIRK; the time-domain error of a ground fault switched on at t = 0
falls by 4.00 when the step is halved.
`crates/openkeito-core/tests/bergeron.rs` compares the travelling-wave line, for both
methods, with: the open line that doubles a dc step with a period of four travel times, the
matched line, and the lattice diagram with resistances at both ends, all to rounding (1e-15
of the source voltage) when the travel time is a whole number of steps, down to one step;
the same lossy line built from two lossless halves and three resistors (1e-14); the phasor
solution with the ABCD parameters of that circuit (1e-15) and with cosh(γℓ) of the
distributed line (the estimate of the lumped resistance to 5 %); pi lines of 2 to 32
sections, whose open-end voltage approaches it with ratios of 4.01 to 4.00 per doubling;
the separate arrival of the zero-sequence and line modes when one phase is energized, for
sequence values and for the same line as matrices, and of the three modes of an
untransposed line; the frequency scan with B/D of the circuit. A run from the steady state
with a whole number of steps stays on it to 2e-14; with a travel time of 100⅓ steps it
departs by (ωh)²/9·(1 + sin θ)/cos θ = 1.5e-6 at h = 10 µs as predicted (to 3 %), and by
4.00 times less at half the step. A front that arrives between grid points is whole in the
next row at its first arrival and spread over one more step at each later reading; the dc
value is reached to rounding. A switch and a diode at the two ends exercise the steps
after actions; a line switched on through an inductance follows the exponential rise at
both ends (0.015 V and 0.08 V of 100 V at ten steps per time constant), and a line switched
on and off at instants within steps agrees with a run of 100 times smaller steps in every
row when the travel time is a whole number of steps. In the time domain, pi lines approach the line only slowly where fronts are
steep (they ring at the fronts): for `examples/line_energization.json`, 1600 sections at
h = 0.625 µs are still 1.3 % (rms over 20 ms) from it, while the line itself converges
with the second order when the step divides the travel times (1.3 % at 10 µs, 0.33 % at
5 µs, 0.08 % at 2.5 µs against 0.625 µs; the lossless reflections keep every phase error
of the integration for the whole run).
`crates/openkeito-core/tests/steady_state.rs` compares the phasor solution with the hand
calculation of a three-phase network with mutual coupling and shunt capacitors (to rounding),
checks that a run started from it stays on it (departure 1.7e-6 for 2S-DIRK and 1.2e-6 for
the trapezoidal rule at h = 20 µs, falling by 4.00 when the step is halved, against 0.86 of
the amplitude from rest), that a ground fault applied to the initialized network reaches the
current of symmetrical components, and the magnetizing current of a transformer with core
loss. The frequency scan is compared with the bus impedances of the same network (self,
mutual and sequence values, to rounding), with series and parallel resonances, and with an
EMT run that injects a 250 Hz current (2.8e-6 at h = 2 µs).
`crates/openkeito-core/tests/controls.rs` compares the control blocks with their closed
forms: the step responses of a lag, a lead-lag and a transfer function of second order
(errors of (h/T)²/(12e) and (ωn h)²/12 as derived above, falling by 4.00 when the step is
halved), the integral of a ramp (exact), a delay (the chord of the input), a limited
integrator and a limited lag that leave their limits at the time a wound-up state would
not, the slopes of a rate limiter, the rotating frame of a bus voltage against its phasor
and the way back (to rounding), a PLL after a step of the phase and of the frequency
against its linear model (within the cube of the step, which is what the sine in the loop
leaves), the PLL block against the same loop built from blocks, and a loop of a lag and an
integrator against the closed loop of second order. For the controlled sources it compares
the current of R and L in series with the response to the delayed step and sine for both
methods, a current loop through the circuit with the solution of its delay equation
(integrated separately with a fine step), the three-phase sources with their per-phase
circuits, measurements of the currents of lines and transformers with the recorded columns
(identical), the flux that a nonlinear inductor offers as a signal with the integral of its
voltage, a controlled source in steps that are split at switching instants, and a run with
controls that starts in the steady state and stays there.

`crates/openkeito-core/tests/fd_line.rs` checks the frequency-dependent line (format
`"0.15"`): without losses against the `bergeron_line`, with rational functions against the
frequency domain, a switch within a step, the steady state and the division into parts
(the numbers are under [Frequency-dependent lines](#frequency-dependent-lines));
`python/tests/test_fd_line.py` the fits and fitted lines of 1, 3 and 4 conductors against
the frequency domain, in modes and in phases.

`crates/openkeito-core/tests/n_conductors.rs` checks the lines and coupled branches of N
conductors (format `"0.14"`). Three phases written as `nodes` give the same rows, steady
state and events as `buses` to the bit, for `bergeron_line`, `pi_line` and `coupled_rl` (with
a change of its impedance), both methods, with and without the steady state. Lossless lines
of 1, 4 and 6 conductors whose modes are the rows of a discrete cosine transform (Z_c of 300
to 650 ohm, travel times of 3 to 13 steps) follow the lattice diagram of every mode to
rounding (largest error 8.7e-15 of the source voltage) with an open far end (the square
wave from 0 to 2V of period 4τ), a matched one (a line of ten times the length behind it:
V from τ on) and a shorted one (the current 2V/Z_c, 4V/Z_c, ... after τ, 3τ, ...); the
decomposition finds the travel times and characteristic impedances the matrices were made
of (1e-15 s, 1e-9). The open-end voltage of 2 to 32 pi sections of a lossless line of four
conductors approaches the travelling-wave line with ratios of 4.02, 4.00, 4.00, 4.00 per
doubling, and so does that of the line of three phases and a ground wire of
`examples/ground_wire_line.json` without its resistance, whose L·C is not symmetric and
whose transformation to the modes is not orthogonal (4.02, 4.01, 4.00, 4.00). A `coupled_rl` of five conductors has the phasors (R + jωL)⁻¹V to 1e-12.

`crates/openkeito-core/tests/nonlinear.rs` compares the piecewise-linear elements with closed
forms evaluated from the points of the model: a nonlinear resistor behind a resistor with the
algebraic solution of its segment (to rounding, 1e-12 of the source amplitude; symmetric
tables, a dead band and a table that is not symmetric; dc and sine sources), two such
resistors in one circuit with the only pair of segments that holds its own solution, an
arrester given by a power law with the voltage at which its characteristic and a line share
a surge current (to rounding against the table; 2.4e-3, 1.7e-4 and 5.1e-5 against the power
law for tolerances of 1e-2, 1e-3 and 1e-4), a reactor charged through a resistor with the
exponential of each segment, a reactor on a sine voltage with the current of the flux
(V/ω)(1 − cos ωt) (peak 20 A; error 2.6e-3 A for the trapezoidal rule at h = 100 µs, which is
(ωh)²/12 of the flux, and 3.2e-4 A for 2S-DIRK; both fall by 4.00 when the step is halved),
and a transformer switched in at a voltage zero: the core flux reaches 1.944 pu (2 pu less the
leakage drop) and the current 1.8660 pu, as the characteristic gives, and a source resistance
lowers the peak by about two thirds of the bound R·i·t of its drop. The three units of a
YNyn0 bank reach 1.866, −0.703 and −0.703 pu, each from its own flux. A transformer whose
flux stays below the first point gives the waveforms of the linear one to rounding.

`crates/openkeito-core/tests/gapped_arrester.rs` checks the arrester with a series gap
(`sparkover_voltage_v`) against closed forms, with a characteristic of three points per side
(1 mA at 800 V, 10 A at 1000 V, 1 kA at 1200 V) and a sparkover voltage of 900 V. A constant
current of 2 A into 1 µF (a ramp of 2 V/µs) sparks the gap over at C·V_s/I = 450 µs within a
step of 3.7 µs: 1.5e-18 s off with 2S-DIRK, 3.7e-12 s with the trapezoidal rule (the 1e-6 of
a step by which the committed `t = 0+` solution moves its ramp); on the grid at the grid point
after it. Every row after the sparkover lies on the characteristic, and the voltage ends
where the arrester takes the 2 A. The same circuit with a resistor without a gap in series
with a switch that closes at the instant of the sparkover gives the same rows before the
sparkover, to rounding; after it the backward-Euler step of the gap differs from the stages
of the switch by up to 0.45 V and 2.2e-2 A (2S-DIRK; 0.40 V and 2.0e-2 A with the
trapezoidal rule), and the difference decays with the discharge to 3.4e-13 V at the end. A
gap that never sparks over gives the rows of the circuit without the arrester to the bit
(both methods, on the grid and within steps). A sine
voltage of 1500 V at 50 Hz behind 20 Ω sparks the gap over in every half cycle where |e| =
V_s and clears it at the zeros of e: at h = 30 µs the sparkovers lie within 1.3e-8 s (2S-DIRK)
and 2.5e-8 s (trapezoidal) of arcsin(V_s/E)/ω (the straight line through a curved voltage)
and the clearings within 7.5e-12 s and 3.3e-11 s of the zeros; the rows are those of the open
gap and of the solution of v + R i(v) = e within 2.3e-13 V. `examples/gapped_arrester.json`
(a surge on a line sparks the gap over and the follow current of the 50 Hz system clears at
its zero) gives the same events and rows within 1e-9 when it is divided at its line.

A sine voltage of 1500 V at 50 Hz behind 50 mH, with 1 nF beside the gap (a steeper
characteristic: 10 A at 100 V, 1 kA at 200 V; V_s = 1000 V), sparks the gap over at 2.32 ms;
at each zero of the follow current, which lags the voltage, the gap clears and sparks over
the other way about 10 µs later, when the capacitor has charged to V_s. Both methods at
h = 2 and 20 µs give these 11 events in 60 ms (before the damping: 151 events in 16 ms and
685 in 60 ms at 2 µs with 2S-DIRK, 3 and 15 with the trapezoidal rule), clearings at less
than 2e-3 A, rows of the forward direction up to the first clearing, and rows from three
steps after the sparkover within 5.4e-3 V (2S-DIRK, 2 µs), 5.0e-3 V (2S-DIRK, 20 µs),
3.5e-3 V (trapezoidal, 2 µs) and 2.6e-2 V (trapezoidal, 20 µs) of the resistor without a gap
behind a switch, solved with a twentieth of the step (the switch at 2 µs, without the
damping, has a row of −69 V after the closing and, under the trapezoidal rule, rings by
1.3 V). Without the capacitor the gap clears and sparks over the other way at the same
instant: an open and a close at each of the 5 reversals of the current in 60 ms, and rows
within 2.2e-4 V (2 µs) and 3.0e-2 V (20 µs) of the resistor behind the switch (2S-DIRK;
2.1e-4 and 2.9e-2 V with the trapezoidal rule), the difference that the backward-Euler step
after each sparkover makes. Taking the clearing at a current threshold instead of the
voltage, the sign of the sparkover away, the absolute value of the voltage away, the stamp
of the open gap away, the damping after the sparkover away or the direction away from the
diode states each makes a test fail.

A dc current into a capacitor beside a characteristic of 0.1 S about the origin (10 A at
100 V, 1 kA at 200 V, V_s = 1000 V, h = 2 µs) sparks the gap over and leaves it at I/g far
below V_s. With 40 nF and 0.1 A (1 V after the discharge) and with 10 nF and 0.01 A (0.1 V),
at 20 positions of the sparkover within the step, and with 1 nF to 1 µF (C/g from 0.005 to
5 steps) and I/g from 1e-6 to 5e-2 of V_s at 10 positions, under both methods on the grid
and within the step, none of the 1204 runs clears the gap, and each ends within 1 % of I/g.
With the damping of one step only, 40 nF and 0.1 A cleared 2 to 3 steps after the sparkover
(the trapezoidal rule at 20 of 20 positions within the step, 2S-DIRK at 5, both methods at
all on the grid; 10 nF and 0.01 A: 11 and 1 within the step, all on the grid), and the test
fails. Damping for a fixed three steps instead would also have kept these runs from
clearing, but it doubled the first-order difference of the ramp (0.45 V to 0.85 V) and of
the sine behind the inductance without a capacitor (2.2e-4 V to 6.0e-4 V at 2 µs).

`crates/openkeito-core/tests/synchronous_machine.rs` checks the synchronous machine with the
555 MVA generator of Kundur's examples: the steady state at rated output against the
equations of section 3.6.5 (to rounding) and against the values printed in example 3.2
(δ = 39.1°, e_d = 0.631, e_q = 0.776, i_d = 0.905, i_q = 0.425, i_fd = 1.565, e_fd = 0.000939,
T_e = 0.9027, with the saturated inductances of the example as constants; within 0.4 %,
the printed values being rounded and remembered); a run against an infinite bus that stays
at its start (departure 5.6e-5 of the voltages and 1.2e-4 of the currents at h = 100 µs, a
quarter at half the step, and no farther in the third second than in the first); a
three-phase short circuit at the terminals from no load against Park's equations integrated
separately by the classical Runge-Kutta method (phase current within 2.0e-4 pu at h = 100 µs
and 5.6e-5 pu at 50 µs of a current of several per unit; 9.3e-4 and 2.3e-4 for the trapezoidal
rule; 1.4e-3 and 3.4e-4 for a machine with Xd″ = 0.2, Xq″ = 0.3 and one q-axis damper
winding) and against the classical formula with Xd″, Xd′, Xd, Td″, Td′ and Ta (within 6 % of
E/Xd″, the accuracy of the formula); the swing against an infinite bus with constant rotor
fluxes against √(K_S ω0/2H) and D/4H (9.514 rad/s for 9.542, 0.2143 1/s for 0.2143); the
open-circuit voltage after a step of the field voltage against the closed form of the two
d-axis windings (5e-10 pu) and with a proportional regulator around it (5e-6 pu, the delay
of one step); a load switched in next to the machine at an instant within a step (3.3e-4 pu
of current with `switching` "interpolated", 1.0e-2 pu at the grid point); the zero-sequence
path of a grounded, an impedance-grounded and an ungrounded star point; and the diagnostics.
`python/tests/test_machines.py` converts case9 and case39 (pandapower) and the IEEE 9- and
14-bus systems and the Eurostag example (PowSyBl) with the generators as machines: the bus
voltages are those of the power flow to 1e-9 pu, every machine delivers its power-flow
output, and the run stays in the steady state.

`crates/openkeito-wasm/tests/compare.mjs` runs every example from the WebAssembly module in
Node and with the command. The arithmetic of the solver gives the same bits in both: the
examples that call no elementary function (`buck`, `buck_interpolated`, `buck_pi`,
`current_control`, `rlc`) give the same files byte for byte. The others differ from the
last digit on, by at most 3.6e-9 of a column's largest value in the result files measured
(a current interrupted in `events.csv` relative to the largest current of the run, since at
a current zero it is near 0; the table is in
[crates/openkeito-wasm/README.md](../crates/openkeito-wasm/README.md#where-the-results-are-the-same-and-where-not)),
because `sin`, `exp`, `atan2` and the like are Rust's own in the module and those of the
system's C library in the command; the test allows 1e-6 there. For the same reason the last digits of these models
can differ between operating systems.

## References

The data of the journal papers (authors, title, journal, volume, issue, pages, year, DOI)
were checked against the records of the publishers in November 2026 (those of the
frequency-dependent line in December 2026), those of the books
against library catalogues. The chapters, sections and tables named in the text were not
checked against the books and standards themselves. The references of the impedance by perturbation (Sun 2009 and
2011, Cespedes and Sun, Wen et al., Rygg et al., Harnefors, Francis et al., MacFarlane and
Postlethwaite, Belkhayat, Schroeder, Pintelon and Schoukens) were checked against the
records of the publishers and of the Purdue library in December 2026; two statements that
the text takes from them were not found in the text of the papers themselves, as noted at
Harnefors and Francis et al.

- H. W. Dommel, "Digital computer solution of electromagnetic transients in single- and
  multiphase networks," IEEE Trans. Power Apparatus and Systems, vol. PAS-88, no. 4,
  pp. 388–399, 1969, doi:10.1109/TPAS.1969.292459.
- L. M. Wedepohl, "Application of matrix methods to the solution of travelling-wave
  phenomena in polyphase systems," Proceedings of the IEE, vol. 110, no. 12,
  pp. 2200–2212, 1963, doi:10.1049/piee.1963.0314 (the modes of a line of many conductors
  as the eigenvectors of the product of its impedance and admittance matrices).
- T. I. Laakso, V. Välimäki, M. Karjalainen, U. K. Laine, "Splitting the unit delay [FIR/all pass filters
  design]," IEEE Signal Processing Magazine, vol. 13, no. 1,
  pp. 30–60, 1996, doi:10.1109/79.482137 ([Laakso et al. 1996]: Lagrange interpolation for
  a fractional delay, whose gain stays at most 1 when the delay is near the middle of the
  filter, p. 41).
- J. R. Marti, "Accurate modelling of frequency-dependent transmission lines in
  electromagnetic transient simulations," IEEE Trans. Power Apparatus and Systems,
  vol. PAS-101, no. 1, pp. 147–157, 1982, doi:10.1109/TPAS.1982.317332 (the
  frequency-dependent line in modes of a constant transformation, the characteristic
  impedance as an RC network, the propagation function without its delay).
- B. Gustavsen, A. Semlyen, "Simulation of transmission line transients using vector
  fitting and modal decomposition," IEEE Trans. Power Delivery, vol. 13, no. 2,
  pp. 605–614, 1998, doi:10.1109/61.660941 ([Gustavsen, Semlyen 1998a]: the line in modes
  with fitted Yc and A).
- B. Gustavsen, A. Semlyen, "Rational approximation of frequency domain responses by vector
  fitting," IEEE Trans. Power Delivery, vol. 14, no. 3, pp. 1052–1061, 1999,
  doi:10.1109/61.772353.
- A. Semlyen, A. Dabuleanu, "Fast and accurate switching transient calculations on
  transmission lines with ground return using recursive convolutions," IEEE Trans. Power
  Apparatus and Systems, vol. PAS-94, no. 2, pp. 561–571, 1975,
  doi:10.1109/T-PAS.1975.31884.
- A. Morched, B. Gustavsen, M. Tartibi, "A universal model for accurate calculation of
  electromagnetic transients on overhead lines and underground cables," IEEE Trans. Power
  Delivery, vol. 14, no. 3, pp. 1032–1038, 1999 (the phase-domain line; its data were not
  checked with the publisher, unlike the other references).
- B. Gustavsen, J. Nordstrom, "Pole identification for the universal line model based on
  trace fitting," IEEE Trans. Power Delivery, vol. 23, no. 1, p. 472 ff., 2008,
  doi:10.1109/TPWRD.2007.911186 ([Gustavsen, Nordstrom 2008]: the equations of the line in the
  phase domain, eqs. (1) to (4)).
- B. Gustavsen, "Passivity enforcement for transmission line models based on the method of
  characteristics," IEEE Trans. Power Delivery, vol. 23, no. 4, pp. 2286–2293, 2008,
  doi:10.1109/TPWRD.2008.919034 ([Gustavsen 2008]: the leakage G = C/T and the correction
  of the passivity by a band-pass conductance, used by `fit_phase_domain_line`).
- D. Deschrijver, B. Gustavsen, T. Dhaene, "Causality preserving passivity enforcement for
  traveling-wave-type transmission-line models," IEEE Trans. Power Delivery, vol. 24, no. 4,
  pp. 2461–2462, 2009, doi:10.1109/TPWRD.2009.2021026 ([Deschrijver, Gustavsen, Dhaene
  2009]: the correction on the diagonal blocks only).
- B. Gustavsen, "Avoiding numerical instabilities in the universal line model by a
  two-segment interpolation scheme," IEEE Trans. Power Delivery, vol. 28, no. 3,
  pp. 1643–1651, 2013, doi:10.1109/TPWRD.2013.2257878 ([Gustavsen 2013]: large ratios of
  residue to pole make the line model sensitive to the interpolation of its delays).
- R. Alexander, "Diagonally implicit Runge-Kutta methods for stiff O.D.E.'s," SIAM
  J. Numerical Analysis, vol. 14, no. 6, pp. 1006–1021, 1977, doi:10.1137/0714068.
- T. Noda, K. Takenaka, T. Inoue, "Numerical integration by the 2-stage diagonally
  implicit Runge-Kutta method for electromagnetic transient simulations," IEEE Trans.
  Power Delivery, vol. 24, no. 1, pp. 390–399, 2009, doi:10.1109/TPWRD.2008.923397.
- J. R. Marti, J. Lin, "Suppression of numerical oscillations in the EMTP," IEEE Trans.
  Power Systems, vol. 4, no. 2, pp. 739–747, 1989, doi:10.1109/59.193849.
- P. Kuffel, K. Kent, G. Irwin, "The implementation and effectiveness of linear
  interpolation within digital simulation," Int. J. Electrical Power & Energy Systems,
  vol. 19, no. 4, pp. 221–227, 1997, doi:10.1016/S0142-0615(96)00045-2.
- K. Strunz, "Flexible numerical integration for efficient representation of switching in
  real time electromagnetic transients simulation," IEEE Trans. Power Delivery, vol. 19,
  no. 3, pp. 1276–1283, 2004, doi:10.1109/TPWRD.2004.824387.
- N. Mohan, T. M. Undeland, W. P. Robbins, *Power Electronics: Converters, Applications,
  and Design*, 3rd ed., Wiley, 2003, ISBN 978-0-471-22693-2 (line-frequency diode
  rectifiers and commutation, chapter 5; chapter 23, "Thyristors", with an overview of
  the devices in chapter 2: the turn-off time).
- M. H. Rashid, *Power Electronics: Circuits, Devices, and Applications*, 4th ed.,
  Pearson, 2014, ISBN 978-0-13-312590-0 (chapter 9, "Thyristors": the turn-off time;
  the international edition is titled *Power Electronics: Devices, Circuits, and
  Applications*). With Mohan, Undeland and Robbins above (chapter 23), the source of
  `turn_off_time_s`.
- IEC 61131-3:2013, *Programmable controllers – Part 3: Programming languages* (the
  standard function blocks: bistables SR and RS, timers TON and TOF).
- G. F. Franklin, J. D. Powell, M. L. Workman, *Digital Control of Dynamic Systems*, 3rd
  ed., Addison-Wesley, 1998 (sampling and the zero-order hold).
- C.-W. Ho, A. Ruehli, P. Brennan, "The modified nodal approach to network analysis,"
  IEEE Trans. Circuits and Systems, vol. CAS-22, no. 6, pp. 504–509, 1975,
  doi:10.1109/TCS.1975.1084079.
- J. Vlach, K. Singhal, *Computer Methods for Circuit Analysis and Design*, 2nd ed., Van
  Nostrand Reinhold, 1993 (modified nodal formulation with controlled sources).
- K. G. Murty, "Note on a Bard-type scheme for solving the complementarity problem,"
  Opsearch, vol. 11, pp. 123–130, 1974.
- K. J. Åström, T. Hägglund, *PID Controllers: Theory, Design, and Tuning*, 2nd ed.,
  Instrument Society of America, 1995.
- IEEE Std 421.5, *IEEE Recommended Practice for Excitation System Models for Power System
  Stability Studies* (annex on windup and non-windup limits of integrators and lags).
- P. Kundur, *Power System Stability and Control*, McGraw-Hill, 1994 (chapter 3: the dq0
  transformation with the q axis leading the d axis, the swing equation; chapter 12: its
  linearization, the synchronizing and damping torques).
- R. H. Park, "Two-reaction theory of synchronous machines: generalized method of analysis,
  part I," Trans. AIEE, vol. 48, no. 3, pp. 716–727, 1929,
  doi:10.1109/T-AIEE.1929.5055275.
- V. Kaura, V. Blasko, "Operation of a phase locked loop system under distorted utility
  conditions," IEEE Trans. Industry Applications, vol. 33, no. 1, pp. 58–63, 1997,
  doi:10.1109/28.567077.
- S.-K. Chung, "A phase tracking system for three phase utility interface inverters," IEEE
  Trans. Power Electronics, vol. 15, no. 3, pp. 431–438, 2000, doi:10.1109/63.844502.
- A. Yazdani, R. Iravani, *Voltage-Sourced Converters in Power Systems: Modeling, Control,
  and Applications*, Wiley-IEEE Press, 2010 (averaged model, current control in the dq
  frame with feedforward and decoupling, chapters 5 and 8; phase-locked loop).
- WECC Modeling and Validation Work Group, *Solar Photovoltaic Power Plant Modeling and
  Validation Guideline*, Western Electricity Coordinating Council, 2019, and the
  specifications of the generic models REGC_A and REEC_A of the WECC Renewable Energy
  Modeling Task Force (current limit logic with priority of the active or reactive
  current, filtered terminal voltage).
- CIGRE JWG B4.82/IEEE, *Guidelines for use of real-code in EMT models for HVDC, FACTS and
  inverter based generators in power systems analysis*, CIGRE Technical Brochure 958, 2025
  (the IEEE/CIGRE DLL interface; its summary only was read). IEEE P3597, *Standard for
  Interfacing of Controls and Protection to Power System Simulation Tools* (project page).
  EMTHub, open-source examples and documents of the interface (Apache-2.0), 2024–2026.
- S. D'Arco, J. A. Suul, "Equivalence of virtual synchronous machines and frequency-droops
  for converter-based microgrids," IEEE Trans. Smart Grid, vol. 5, no. 1, pp. 394–395, 2014,
  doi:10.1109/TSG.2013.2288000.
- N. Pogaku, M. Prodanović, T. C. Green, "Modeling, Analysis and Testing of Autonomous
  Operation of an Inverter-Based Microgrid," IEEE Trans. Power Electronics, vol. 22, no. 2,
  pp. 613–625, Mar. 2007, doi:10.1109/TPEL.2006.890003.
- S. D'Arco, J. A. Suul, O. B. Fosso, "A Virtual Synchronous Machine implementation for
  distributed control of power converters in SmartGrids," Electric Power Systems Research,
  vol. 122, pp. 180–197, May 2015, doi:10.1016/j.epsr.2015.01.001 (section 3.3.1, eq. (4): the
  swing equation of the virtual synchronous machine with T_a = 2H, its damping k_d against the
  frequency of a phase-locked loop and the frequency droop k_ω on its power reference; sections
  3.3.5 and 3.3.6: the cascaded voltage and current control of a converter with an LC filter,
  whose virtual impedance (section 3.3.5) is a quasi-stationary voltage drop, not a current
  limit).
- A. D. Paquette, D. M. Divan, "Virtual Impedance Current Limiting for Inverters in Microgrids
  With Synchronous Generators," IEEE Trans. Industry Applications, vol. 51, no. 2,
  pp. 1630–1638, Mar.–Apr. 2015, doi:10.1109/TIA.2014.2345877 (a virtual impedance that limits
  the current of a voltage-controlled inverter; the threshold form used here is that of [Qoria
  et al. 2020b], eqs. (3a) and (3b)).
- R. Rosso, X. Wang, M. Liserre, X. Lu, S. Engelken, "Grid-forming converters: control
  approaches, grid-synchronization, and future trends—a review," IEEE Open J. Industry
  Applications, vol. 2, pp. 93–109, 2021, doi:10.1109/OJIA.2021.3074028.
- T. Qoria, F. Gruson, F. Colas, X. Kestelyn, X. Guillaud, "Current limiting algorithms and
  transient stability analysis of grid-forming VSCs," Electric Power Systems Research,
  vol. 189, 106726, 2020, doi:10.1016/j.epsr.2020.106726 ([Qoria et al. 2020a]).
- T. Qoria, F. Gruson, F. Colas, G. Denis, T. Prevost, X. Guillaud, "Critical clearing time
  determination and enhancement of grid-forming converters embedding virtual impedance as
  current limitation algorithm," IEEE J. Emerging and Selected Topics in Power Electronics,
  vol. 8, no. 2, pp. 1050–1061, Jun. 2020, doi:10.1109/JESTPE.2019.2959085 ([Qoria et al.
  2020b]; a converter limited by a virtual impedance, eqs. (3a) and (3b): its resistance in
  proportion to the current above a threshold and its reactance a multiple of it; section IV-A,
  eqs. (22) and (23): the
  droop gain cut to a tenth during an overcurrent, with its slower resynchronization after a
  phase jump shown in Fig. 15; eqs. (24) and (25): a gain that varies with the magnitude of
  the ac voltage reference instead).
- K. V. Kkuni, G. Yang, "Effects of current limit for grid forming converters on transient
  stability: Analysis and solution," Int. J. Electrical Power & Energy Systems, vol. 158,
  art. no. 109919, Jul. 2024, doi:10.1016/j.ijepes.2024.109919 (preprint arXiv:2106.13555;
  the virtual power feedback: the power of the current references before saturation fed
  back to the power loop).
- E. Rokrok, T. Qoria, A. Bruyère, B. François, X. Guillaud, "Transient stability assessment
  and enhancement of grid-forming converters embedding current reference saturation as
  current limiting strategy," IEEE Trans. Power Systems, vol. 37, no. 2, pp. 1519–1531,
  Mar. 2022, doi:10.1109/TPWRS.2021.3107959 ([Rokrok et al.]).
- A. Arjomandi-Nezhad, Y. Guo, B. C. Pal, G. Yang, "Modeling fault recovery and transient
  stability of grid-forming converters equipped with current reference limitation,"
  arXiv:2403.05236, 2024 (the saturated stable equilibrium point).
- R. Tarjan, "Depth-first search and linear graph algorithms," SIAM J. Computing, vol. 1,
  no. 2, pp. 146–160, 1972, doi:10.1137/0201010 (strongly connected components, for the
  loops of control blocks).
- R. W. Erickson, D. Maksimović, *Fundamentals of Power Electronics*, 2nd ed., Kluwer,
  2001 (chapter 5, discontinuous conduction mode).
- C. L. Fortescue, "Method of symmetrical co-ordinates applied to the solution of polyphase
  networks," Trans. AIEE, vol. 37, part II, pp. 1027–1140, 1918,
  doi:10.1109/T-AIEE.1918.4765570.
- P. M. Anderson, *Analysis of Faulted Power Systems*, Iowa State University Press, 1973
  (fault connections with fault and ground impedances).
- J. J. Grainger, W. D. Stevenson, *Power System Analysis*, McGraw-Hill, 1994 (long lines,
  transformers, unsymmetrical faults).
- H. W. Dommel, *Electromagnetic Transients Program Reference Manual (EMTP Theory Book)*,
  Bonneville Power Administration, Portland, OR, 1986 (coupled branches, transformers;
  chapter 4: lines with distributed parameters, lumped resistance, modes).
- D. M. Falcão, E. Kaszkurewicz, H. L. S. Almeida, "Application of parallel processing
  techniques to the simulation of power system electromagnetic transients," IEEE Trans.
  Power Systems, vol. 8, no. 1, pp. 90–96, 1993, doi:10.1109/59.221253 (subsystems that
  transmission lines decouple, solved in parallel).
- J. R. Marti, L. R. Linares, "Real-time EMTP-based transients simulation," IEEE Trans.
  Power Systems, vol. 9, no. 3, pp. 1309–1317, 1994, doi:10.1109/59.336135 (the network as
  blocks joined by transmission lines, each with its own matrix).
- H. W. Dommel, *EMTP Theory Book* (as above), chapters 6 and 12: piecewise-linear
  representation of nonlinear resistances and inductances, saturation of transformers.
- IEC 60099-1:1991+AMD1:1999 (edition 3.1), *Surge arresters – Part 1: Non-linear resistor
  type gapped arresters for a.c. systems*, International Electrotechnical Commission, now
  withdrawn (the series gap, its sparkover voltage and the follow current that it clears at
  a current zero).
- IEEE Working Group 3.4.11, "Modeling of metal oxide surge arresters," IEEE Trans. Power
  Delivery, vol. 7, no. 1, pp. 302–309, 1992, doi:10.1109/61.108922 (characteristics
  i = p (v/V_ref)^q).
- I. Ben Gharbia, J. Ch. Gilbert, "Nonconvergence of the plain Newton-min algorithm for linear
  complementarity problems with a P-matrix," Mathematical Programming, vol. 134, pp. 349–364,
  2012 (the abstract).
- T. Fujisawa, E. S. Kuh, "Piecewise-linear theory of nonlinear networks," SIAM J. Applied
  Mathematics, vol. 22, no. 2, pp. 307–328, 1972, doi:10.1137/0122030 (existence and
  uniqueness of the solution).
- L. O. Chua, P.-M. Lin, *Computer-Aided Analysis of Electronic Circuits: Algorithms and
  Computational Techniques*, Prentice-Hall, 1975 (piecewise-linear analysis; networks of
  monotonic resistors).
- J. Katzenelson, "An algorithm for solving nonlinear resistor networks," Bell System
  Technical J., vol. 44, no. 8, pp. 1605–1620, 1965,
  doi:10.1002/j.1538-7305.1965.tb04195.x (moving from segment to segment along the
  solution).
- E. Clarke, *Circuit Analysis of A-C Power Systems*, vol. 1: *Symmetrical and Related
  Components*, Wiley, 1943 (the α, β, 0 components).
- G. H. Golub, C. F. Van Loan, *Matrix Computations*, 3rd ed., Johns Hopkins University
  Press, 1996 (Cholesky factorization, Jacobi method for symmetric eigenvalue problems).
- IEC 60076-1, *Power transformers — Part 1: General* (vector groups and clock numbers).
- J. R. Gilbert, T. Peierls, "Sparse partial pivoting in time proportional to arithmetic
  operations," SIAM J. Scientific and Statistical Computing, vol. 9, no. 5, pp. 862–874,
  1988, doi:10.1137/0909058.
- T. A. Davis, J. R. Gilbert, S. I. Larimore, E. G. Ng, "A column approximate minimum degree
  ordering algorithm," ACM Trans. Mathematical Software, vol. 30, no. 3, pp. 353–376,
  2004, doi:10.1145/1024074.1024079.
- T. A. Davis, E. Palamadai Natarajan, "Algorithm 907: KLU, a direct sparse solver for
  circuit simulation problems," ACM Trans. Mathematical Software, vol. 37, no. 3, 2010,
  doi:10.1145/1824801.1824814 (background: why circuit matrices suit left-looking LU without supernodes).
- S. El Kazdadi, faer: a linear algebra library for Rust, https://codeberg.org/sarah-quinones/faer
  (version 0.24, MIT).
- L. Thurner et al., "pandapower — an open-source Python tool for convenient modeling,
  analysis, and optimization of electric power systems," IEEE Trans. Power Systems,
  vol. 33, no. 6, pp. 6510–6521, 2018, doi:10.1109/TPWRS.2018.2829021; pandapower
  documentation, version 3.5 (line, transformer and switch models of the power flow).
- R. D. Zimmerman, C. E. Murillo-Sánchez, R. J. Thomas, "MATPOWER: steady-state operations,
  planning, and analysis tools for power systems research and education," IEEE Trans.
  Power Systems, vol. 26, no. 1, pp. 12–19, 2011, doi:10.1109/TPWRS.2010.2051168 (case9,
  case39 and case118).
- R. C. Dugan, D. Montenegro, *Reference Guide: The Open Distribution System Simulator
  (OpenDSS)*, EPRI, 2018 (the elements and their primitive admittance matrices); DSS-Python
  0.15 and DSS C-API, https://dss-extensions.org; W. H. Kersting, "Radial distribution test
  feeders," IEEE PES Winter Meeting, 2001 (the IEEE 13-, 34- and 123-node feeders).
- H. Hinnant, "chrono-Compatible Low-Level Date Algorithms,"
  https://howardhinnant.github.io/date_algorithms.html (days_from_civil).
- G. Klyne, C. Newman, "Date and Time on the Internet: Timestamps," RFC 3339, 2002.
- IEEE Std C57.135-2011 (IEC 62032:2012), *IEEE Guide for the Application, Specification,
  and Testing of Phase-Shifting Transformers* (symmetric phase shifters).
- PowSyBl, *Grid model (IIDM)* documentation: line, two-winding and three-winding
  transformer, dangling line; *OpenLoadFlow* documentation: parameters
  (newtonRaphsonConvEpsPerEq, slackBusPMaxMismatch, slackBusSelectionMode),
  https://powsybl.readthedocs.io (pypowsybl 1.16).
- ENTSO-E, *CGMES Conformity Assessment: MicroGrid test configuration* (BE and NL models,
  as shipped with pypowsybl).
- ENTSO-E, *Common Grid Model Exchange Specification (CGMES)*, version 2.4.15, equipment
  profile with the short-circuit attributes (IEC 61970-452, IEC 61970-301 CIM16); IEC
  60909-0, *Short-circuit currents in three-phase a.c. systems — Part 0: Calculation of
  currents* (the data these attributes carry).
- P. M. Anderson, *Analysis of Faulted Power Systems* (as above), and J. J. Grainger,
  W. D. Stevenson, *Power System Analysis* (as above): zero-sequence circuits of
  transformers by winding connection, grounding impedances as 3·Z_g, sequence networks of
  the line-to-ground fault.
- Model Context Protocol specification, https://modelcontextprotocol.io (the MCP server).
- P. Kundur, *Power System Stability and Control* (as above), chapters 3 to 5 (Park's
  equations in per unit, steady state and its initial values, standard and fundamental
  parameters, short circuit), 12 and 13 (small-signal swing, initial values of the controls).
- P. C. Krause, O. Wasynczuk, S. D. Sudhoff, *Analysis of Electric Machinery and Drive
  Systems*, 2nd ed., Wiley-IEEE Press, 2002 (synchronous machines in the rotor reference
  frame).
- P. C. Krause, O. Wasynczuk, S. D. Sudhoff, S. Pekarek, *Analysis of Electric Machinery
  and Drive Systems*, 3rd ed., Wiley-IEEE Press, 2013, chapter 6 (the induction machine in
  arbitrary reference frames, its steady-state equivalent circuit and free acceleration).
  The book is not checked.
- IEEE Std 1110, *IEEE Guide for Synchronous Generator Modeling Practices and Parameter
  Verification with Applications in Power System Stability Analyses* (model structures 2.1
  and 2.2).
- H. W. Dommel, *EMTP Theory Book* (as above), chapter 8: the synchronous machine as a
  voltage behind a constant reactance, with prediction and compensation.
- L. Wang, J. Jatskevich, "A voltage-behind-reactance synchronous machine model for the
  EMTP-type solution," IEEE Trans. Power Systems, vol. 21, no. 4, pp. 1539–1549, 2006,
  doi:10.1109/TPWRS.2006.883670.
- C. G. Broyden, "A class of methods for solving nonlinear simultaneous equations,"
  Mathematics of Computation, vol. 19, no. 92, pp. 577–593, 1965,
  doi:10.1090/S0025-5718-1965-0198670-6.
- P. Kundur, *Power System Stability and Control* (as above), section 3.8 (magnetic
  saturation: the saturation factor of the air-gap flux behind the leakage reactance, the
  exponential form Asat, Bsat, ψ_T1). The book is not checked.
- O. Sakamoto, K. Takenaka, "Development of a synchronous machine model considering the
  magnetic saturation in the stator core for electromagnetic transient analysis of power
  systems," CRIEPI research report R10025, 2011 (in Japanese), section 3.2.2: the method in rms
  values, which reduces the magnetizing reactances of both axes by the same factor of the
  open-circuit curve for the resultant magnetomotive force. That much was checked in it; the
  expressions of Ks, L″ and the chain rule above are not in it.
- F. N. Fritsch, J. Butland, "A method for constructing local monotone piecewise cubic
  interpolants," SIAM J. Sci. Stat. Comput., vol. 5, no. 2, pp. 300–304, 1984,
  doi:10.1137/0905021. The paper is not checked.
- F. N. Fritsch, R. E. Carlson, "Monotone piecewise cubic interpolation," SIAM J. Numer.
  Anal., vol. 17, no. 2, pp. 238–246, 1980, doi:10.1137/0717021. The paper is not checked.
- SciPy, `scipy.interpolate.PchipInterpolator`, reference documentation,
  https://docs.scipy.org/doc/scipy/reference/generated/scipy.interpolate.PchipInterpolator.html
  (the slopes at inner points as the weighted harmonic mean of the secants, citing the two
  papers above): the source against which the formula of the inner slopes was checked.
- P. Kundur, *Power System Stability and Control* (as above), section 3.6 (steady-state
  field voltage and torque of an operating point), section 11.1 (governor with droop,
  non-reheat turbine and their typical time constants) and the examples of chapters 12 and 13
  (thyristor exciter with a high gain and its ceilings): the controls of a transition.
- IEEE Std 421.5, *IEEE Recommended Practice for Excitation System Models for Power System
  Stability Studies* (type ST1A; non-windup limits).
- IEEE Task Force on Load Representation for Dynamic Performance, "Load representation for
  dynamic performance analysis," IEEE Trans. Power Systems, vol. 8, no. 2, pp. 472–482, 1993,
  doi:10.1109/59.260837; "Standard load models for power flow and dynamic performance
  simulation," vol. 10, no. 3, pp. 1302–1313, 1995, doi:10.1109/59.466523 (loads that depend
  on the voltage).

- J. Sun, "Small-signal methods for AC distributed power systems — a review," IEEE Trans.
  Power Electronics, vol. 24, no. 11, pp. 2545–2554, 2009, doi:10.1109/TPEL.2009.2029859
  (impedances of ac systems, their
  measurement and the harmonic linearization of the sequence impedances).
- J. Sun, "Impedance-based stability criterion for grid-connected inverters," IEEE Trans.
  Power Electronics, vol. 26, no. 11, pp. 3075–3078, 2011, doi:10.1109/TPEL.2011.2136439.
- M. Cespedes, J. Sun, "Impedance modeling and analysis of grid-connected voltage-source
  converters," IEEE Trans. Power Electronics, vol. 29, no. 3, pp. 1254–1261, 2014,
  doi:10.1109/TPEL.2013.2262473 (the positive- and negative-sequence impedances in the
  phase domain by harmonic linearization; not the dq frame).
- B. Wen, D. Boroyevich, R. Burgos, P. Mattavelli, Z. Shen, "Analysis of D-Q small-signal
  impedance of grid-tied inverters," IEEE Trans. Power Electronics, vol. 31, no. 1,
  pp. 675–687, 2016, doi:10.1109/TPEL.2015.2398192 (the dq admittance with the phase-locked
  loop).
- A. Rygg, M. Molinas, C. Zhang, X. Cai, "A modified sequence-domain impedance definition and
  its equivalence to the dq-domain impedance definition for the stability analysis of AC
  power electronic systems," IEEE J. Emerging and Selected Topics in Power Electronics,
  vol. 4, no. 4, pp. 1383–1396, 2016, doi:10.1109/JESTPE.2016.2588733.
- L. Harnefors, "Modeling of three-phase dynamic systems using complex transfer functions and
  transfer matrices," IEEE Trans. Industrial Electronics, vol. 54, no. 4, pp. 2239–2248,
  2007, doi:10.1109/TIE.2007.894769 (complex transfer functions of three-phase systems; the
  formulas of M₊ and M₋ of a real dq matrix as written in the text were not checked against
  the paper).
- G. Francis, R. Burgos, D. Boroyevich, F. Wang, K. Karimi, "An algorithm and implementation
  system for measuring impedance in the D-Q domain," Proc. IEEE Energy Conversion Congress
  and Exposition (ECCE), 2011, pp. 3221–3228, doi:10.1109/ECCE.2011.6064203 (the measurement
  of the dq impedance; that it takes two independent injections for the 2 × 2 matrix was not
  checked in the paper itself; US patent 9,140,731 B2 of the same authors describes it).
- A. G. J. MacFarlane, I. Postlethwaite, "The generalized Nyquist stability criterion and
  multivariable root loci," Int. J. Control, vol. 25, no. 1, pp. 81–127, 1977,
  doi:10.1080/00207177708922217.
- M. Belkhayat, *Stability Criteria for AC Power Systems with Regulated Loads*, Ph.D.
  dissertation, Purdue University, 1997, https://docs.lib.purdue.edu/dissertations/AAI9821703
  (the generalized Nyquist criterion on the dq impedances of a source and a load).
- M. R. Schroeder, "Synthesis of low-peak-factor signals and binary sequences with low
  autocorrelation (Corresp.)," IEEE Trans. Information Theory, vol. 16, no. 1, pp. 85–89,
  1970, doi:10.1109/TIT.1970.1054411.
- R. Pintelon, J. Schoukens, *System Identification: A Frequency Domain Approach*, 2nd ed.,
  Wiley-IEEE Press, 2012, doi:10.1002/9781118287422 (multisines and the products of a nonlinear system on their
  frequencies).
