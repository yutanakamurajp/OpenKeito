# 0029. A trapezoidal run warns of an alternation that lasts

Status: Accepted

## Context

The trapezoidal rule does not damp a quantity faster than the step.
[ADR 0022](0022-three-stages-after-a-corner-of-a-source-under-the-trapezoidal-rule.md) removed
the alternation after a corner of a source near that source. It remains at the far end of a line
(#362) and after a switching or a step of a controlled source (#363). W225
([ADR 0002](0002-index-3-alternation-under-the-trapezoidal-rule.md)) reports only one that grows.
A run whose capacitor current went on at ±100 % of its value so completed without a word (#385).
2S-DIRK, the default, does not have it.

## Decision

1. The watch of W225 also looks for an alternation that lasts, and ends the run with one warning,
   W277, for the value with the largest one in proportion. The values, the solves and the status of
   the run do not change.
2. Watched are the currents C dv/dt and the voltages L di/dt, not the output columns. In 1501
   circuits of the study they showed 316 of 394 real alternations, the output columns 129; and what
   a user chose as output would have decided whether there is a warning.
3. Reported is an alternation of one sign over 12 differences and at least 5 % of the largest
   value in the steps watched. The largest value of all steps would have to be taken in every step.
4. What rounding can make is left out by a floor from the element itself, 1e8 ε (2C/h) V and
   1e8 ε (2L/h) I. A fixed conductance of 1e-9 S gave 82 false warnings in 800 circuits at rest with
   capacitances and 472 in 800 with inductances, and missed alternations from some 5 MΩ on. 2e7 is
   the least that covers the rounding of the start; from about 1e9 on the floor would reach the
   50 Hz current of a capacitance at steps of 1.5 ns.
5. A long run is watched in bursts, and a burst goes on where its first steps alternate. Of 130 real
   alternations in runs of 4500 steps this finds 79 while it takes 15.1 % of the steps; every third
   burst of 16 steps found 51 and took 19.5 %. Whether a burst goes on is decided in the order of
   the steps, after the threads have handed over what they collected.
6. W223 and W225 come before W277. The hint of W225 says that a shorter step does not help, and the
   two would stand side by side for the same circuit.
7. The hint names 2S-DIRK first, says that a shorter step may not help, and says that 2S-DIRK never
   gives this warning, so that its absence there is no answer. It says which outputs show the
   alternation: the value itself is often a part of a component and no output.

## Consequences

- Good: on new random circuits 92 of 120 real alternations are reported in runs of 300 steps, and
  81 of 119 in runs of 4500 steps.
- Bad: no W277 does not mean no alternation. In long runs one of fewer than some 50 steps is easily
  missed.
- Bad: in a long run the part of the largest value can be given too large, where a peak lies
  between the bursts. In an independent review 15 of 103 warnings in runs of 4500 steps were below
  4.5 % of the largest value of all steps; all 15 were real. The time can be late: by 20 steps
  in the median and 2286 at most.
- Bad: a model that changes at every step (a PWM with a period of a few steps, some control loops)
  gives it although the alternation is its own: 2 of 761 circuits without a real one, and
  `pwm_inverters_8_divided` of the 54 models with the trapezoidal rule.
- Bad: capacitances started off their voltage by 1e-13 of it, with values 1e5 apart, can give it
  (29 of 133 circuits).
- Bad: a trapezoidal run takes more steps of the watch. The time was not measured when this was
  written; the maintainer accepts 2 % for ordinary circuits and 5 % for those with many capacitances
  and inductances.

## Alternatives not taken

- The unknowns besides the currents and voltages above: 6 more found, 10 more false in 1501 circuits.
- 8 differences instead of 12: 353 found and 139 false in place of 316 and 24; 16 differences: 269
  and 9.
- A rule that leaves PWM circuits out: the false reports come only where the step is too long for the
  PWM, which the hint says.
- A larger or smaller coefficient of the floor: 1e6 left 31 false of 534 circuits at rest, 1e7 left 3,
  1e8 none.

## Decided by and use of AI

The maintainer decided on 2026-12-25, after an independent review of the design, that the warning is
added, that it may miss alternations and may come with a coarse PWM, both to be written down, and
the limits of the run time. AI carried out the investigation, the prototypes, the measurements and
the implementation, and drafted this page; another AI session reviewed the design. The maintainer
has not reviewed the wording of this page.
