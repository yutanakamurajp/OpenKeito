# 0006. A held phase-locked loop follows the angle of the positive sequence; the extraction is a control block

Status: Accepted

## Context

`pll_freeze_voltage_pu` holds the frequency of the phase-locked loop of a grid-following
converter while the terminal voltage is low. The held angle is the angle before the fault
advanced at omega0 + I, so the jump of the phase at the start of a resistive fault (about
-66 degrees at 0.43 pu in the electrolyzer case, 30 ohm to ground) stays as an error of the
control frame for as long as the hold lasts. The reactive current that the fault ride-through
asks for then turns into active current and discharges the dc capacitor: the minimum dc voltage
is 1113 V with the hold, 1743 V without it (3050 V before the fault). Following the angle of
the positive sequence of the voltage while holding the frequency gives 2095 V and a frequency
swing of 59.3 to 60.0 Hz (49.6 to 70.1 Hz without the hold), and no worse than the loop
without the hold (at most 16 V, 0.6 %) in an unbalanced fault.

The positive sequence is taken by delayed-signal cancellation (DSC): y = (s + j s(t - T/4)) / 2
with s = alpha + j beta, exact for the positive sequence at the nominal frequency and zero for
the negative sequence. It can be built from `delay` and `expression` blocks (25 blocks in a
converter that is fed with current references), but then the history of `delay` is the input at
t = 0, which is wrong by up to 45 degrees for the first quarter period of a model that starts in
its steady state with the hold active (W220), the references and the limits of the converter stay
in the frame of the loop, and it cannot be done with power references at all.

## Decision

1. A control block `positive_sequence` (format 0.23) takes three phase signals and a nominal
   frequency and gives the positive-sequence phase quantities, their magnitude and angle by DSC
   with a delay of T/4 (linear interpolation, second order in the step). Its history before t = 0
   is the vector at t = 0 turned back at the nominal frequency, so a balanced steady state is
   exact from the first grid point.
2. `pll` takes optional `hold_angle_inputs` (three signals, needs `hold`) and
   `hold_angle_minimum_pu` (default 0.02 of `rated_amplitude`): while it holds, its frequency is
   omega0 + I as now and its angle is the angle of these inputs when their magnitude reaches the
   minimum, and the angle advanced at that frequency otherwise. When the hold ends the loop goes
   on from that angle.
3. `grid_following_converter` takes optional `pll_hold_angle` ("advance", the default and the
   present behaviour, or "positive_sequence"), which builds the block of 1 from the terminal voltage
   and gives it to the loop; it needs `pll_freeze_voltage_pu`.
4. A model that writes none of the new fields is expanded and solved as before; the result files,
   the `solver` section of the summary and `benchmarks/work_counts.json` are the same to the last
   bit.

## Consequences

- Good: the minimum dc voltage of the electrolyzer case in a 30 ohm fault to ground is 2095 V
  instead of 1113 V (held) or 1743 V (not held); the swing of the frequency is 59.3 to 60.0 Hz;
  the loop is back within 2 degrees 11 ms after the clearing instead of 42 to 49 ms. In unbalanced
  faults and in faults to nearly zero voltage the result is that without the hold (at most 16 V
  and 0.6 % lower).
- Good: the block is general: it also gives the positive-sequence voltage to a negative-sequence
  current control or a measurement of the unbalance, and it is initialized exactly.
- Bad: for a quarter period after the start of a fault and after its clearing the output of the
  DSC is the mean of the old and the new signal (angle -18.5 degrees for a true -66 degrees and
  0.43 pu, magnitude 0.62 pu), so the held angle is wrong for 4.2 ms (60 Hz) at both ends, and
  the active power overshoots after the clearing by 7 to 13 % in the cases with zero voltage.
  Starting the hold one period late would remove it but lets an unbalanced fault switch the
  hold on and off (the problem that the period of the release solved), so it is not done.
- Bad: below the magnitude of `hold_angle_minimum_pu` the loop falls back to the old angle,
  which is the failure of the present hold; a minimum above the real voltage (0.05 pu at 1 ohm,
  0.10 pu at 3 ohm in the case) reproduces it. The default is at the noise of the DSC (an angle
  error of 10 degrees rms at 0.02 pu with 1 % of harmonics) and not above. The jump of the
  angle where the magnitude crosses the minimum is not smoothed.
- Bad: the DSC passes the 11th (negative) and 13th (positive) harmonics and has a leak of the
  negative sequence of (pi/4)|1 - f/f0| and an angle error of 45 degrees (1 - f/f0) off the nominal frequency
  (1.3 % and 0.75 degrees per Hz at 60 Hz). The nominal frequency is the rated frequency of the
  converter, not the measured one.
- Open: `frequency_hz` of a holding loop stays omega0 + I and is not the rate of the angle; the
  default of `pll_hold_angle` stays "advance" so that no recorded file moves, and could be changed
  by a later format version if no case needs the old behaviour; the minimum could have
  hysteresis if a case stays near it.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18, after a study of the alternatives above (a part made of
existing blocks, or the DSC inside the expansion of the converter) and of the numbers of each. AI
carried out the study, drafted this page and implemented the decision; the maintainer reviewed it.
The block and format 0.23 come first; the fields of `pll` and `grid_following_converter` follow in
a second change (format 0.23 as well).
