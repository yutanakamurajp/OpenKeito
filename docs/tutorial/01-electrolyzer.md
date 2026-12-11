# Tutorial 1: an electrolyzer behind a rectifier

You will run an alkaline electrolyzer stack of 1.5 MW on the dc side of a grid-following
rectifier that a 22 kV grid feeds, read the summary, see where the size of the stack and
the operating point of the rectifier come from, and then command the power of the stack.
About 20 minutes; every run below takes under a second. It assumes
[tutorial 0](00-first-run.md). The numbers and figures come from
[01_electrolyzer.py](01_electrolyzer.py).

## What the model contains

`examples/electrolyzer.json` has five components and five control blocks:

| Part | Component | Main values |
|---|---|---|
| Grid | `three_phase_source` `G1` on bus `grid` | 22 kV, 50 Hz, Z1 = 0.5 Ω + 15 mH (j4.71 Ω) |
| Transformer | `three_phase_transformer` `T1`, `grid` → `ac` | 22/0.69 kV, 2.5 MVA, 6 %, YNyn0 |
| Rectifier | `grid_following_converter` `REC` on `ac` | 2 MVA, 0.69 kV, dc nodes `dc`–`gnd`, takes 1.5 MW at its `operating_point` |
| Dc link | `capacitor` `CDC` | 20 mF |
| Stack | `electrolyzer_stack` `EL1` on `dc`–`gnd` | 600 cells, 0.68 m², 70 °C |

The rectifier is the averaged model of a PWM rectifier: a current-controlled source behind
its reactor, without switching. A PI controller on the dc voltage sets its active current
`i_d_ref` (per unit). The set point of the dc voltage is the dc voltage at t = 0
(`initial_value`) plus a step of +10 V at 0.5 s.

The stack has the empirical cell voltage of Ulleberg (2003) for **alkaline** cells, u(j, T)
with j = I/A the current density and T the temperature; N cells in series have N·u.
Figure 1.1 shows it for this stack, from `openkeito.electrolyzer` without a simulation:

![Cell voltage over current density at 50, 70 and 80 °C](figures/t1_polarization.png)

*Figure 1.1. The cell voltage over the current density at three temperatures
(`stack_voltage(stack, I) / 600`). The marks are the steady states at 1.0 MW and 1.5 MW at
70 °C (`stack_at_power`). A higher temperature lowers the voltage at the same current
density.*

## 1. Validate and run

```sh
openkeito validate examples/electrolyzer.json
openkeito run examples/electrolyzer.json --out runs/electrolyzer-001
```

`validate` says `valid: true` with one warning, W183: the control blocks start from their
own initial values, not from the phasor solution. That is expected here: `initial_value`
and `initial_integral` take their values from the solution at t = 0, which is how this model
starts its controls in the steady state.

The model has `"initialization": "steady_state"` and excludes no component: the ac side,
the rectifier and the dc side (the capacitor and the stack) are solved together at the
powers of the rectifier's `operating_point` before the first step. For a model of your
own, keep these together; [model.md](../model.md#steady-state-initialization) gives the
rules.

## 2. Read the summary before the CSV

`runs/electrolyzer-001/summary.json` has `"status": "completed"` and two warnings:

- W183, as above;
- W220, "the waveforms departed from the steady state by 1.32e-2 of their amplitude
  before t = 1e0 s" (the end of the run): the step at 0.5 s leaves the steady state **on
  purpose**. Before 0.5 s the dc voltage stays at 1098.19 V within 0.006 V. In a model
  without a step, W220 means that the operating point is not consistent (section 4).

The columns of the example and their units (signals have no unit in `summary.json`; their
names give it):

| Column | Is | Unit |
|---|---|---|
| `V(dc)` | the dc voltage | V |
| `S(EL1.i)` | the current of the stack | A |
| `S(EL1.h2_mol_per_s)` | the hydrogen made | mol/s; × 2.01588e-3 × 3600 for kg/h |
| `S(REC.p)`, `S(REC.i_d)` | the power and the active current of the rectifier | per unit of 2 MVA, injected into the bus: negative when it takes power |

The stack has the signals `EL1.v` (V) and `EL1.p` (W) too; a column appears only for an
entry of `outputs`, so add `{"type": "signal", "signal": "EL1.p"}` to read `S(EL1.p)`
(section 5 does).

```python
import openkeito
from openkeito import electrolyzer

r = openkeito.run("examples/electrolyzer.json")
h2_kg_per_h = r["S(EL1.h2_mol_per_s)"] * electrolyzer.HYDROGEN_KG_PER_MOL * 3600
```

![Dc voltage and stack current around the step](figures/t1_example.png)

*Figure 1.2. The step of the set point of the dc voltage at 0.5 s. The stack current rises
from 1360.7 A to 1413.9 A (+3.9 %), and the hydrogen with it from 30.70 to 31.90 kg/h.*

Before the step `S(REC.p)` is −0.7500 per unit, the 1.5 MW of the operating point, but the
stack takes 1.494 MW: the rest is the loss of the reactor of the rectifier
(`reactor_resistance_pu`, 0.005 by default). Keep the two powers apart: the power of the
rectifier is at its ac terminals, the power of the stack is on the dc side.

## 3. The size of the stack

The stack of the example has 600 cells of 0.68 m². `electrolyzer.size_stack` gives the
area for a power, a current density at that power and a number of cells (or a dc voltage),
keeping the coefficients and the temperature of a stack you give it:

```python
import json
from openkeito import electrolyzer

model = json.load(open("examples/electrolyzer.json"))
stack = model["components"][4]                               # EL1
sized = electrolyzer.size_stack(stack, 1.5, 0.2, cells_in_series=600)
sized["electrode_area_m2"]                                   # 0.683
electrolyzer.stack_at_power(stack, 1.5)
# {"current_a": 1364.9, "voltage_v": 1098.98, "current_density_a_per_cm2": 0.2007,
#  "cell_voltage_v": 1.832, "hydrogen_kg_per_h": 30.80, "energy_kwh_per_kg": 48.7}
```

So the example is a stack of 1.5 MW at about 0.2 A/cm². For a dc voltage of 1500 V
instead, `size_stack(stack, 1.5, 0.2, dc_voltage_v=1500.0)` gives 820 cells of 0.500 m².
The rectifier and the transformer must be rated for the power too: nothing in a run warns
of an overload, so check their ratings by hand (here 2 MVA and 2.5 MVA for 1.5 MW).

At 50 °C instead of 70 °C (`dict(stack, temperature_c=50.0)`) the stack takes 1.5 MW at
1328.8 A and 1128.9 V, and makes 29.98 kg/h instead of 30.80 kg/h. The temperature is a
constant of the stack: a run does not change it.

## 4. The operating point of the rectifier

The `operating_point` of the rectifier holds the voltage and the angle of its bus that a
power flow gives for its power: the example writes 0.6855 kV and −2.93° for −1.5 MW. When you change the
power, change them too; else the phasor solution starts from a point that the controls do
not hold and W220 reports the departure. `openkeito.power_flow` solves this small power
flow from the model itself:

```python
from openkeito import power_flow

eq = power_flow.thevenin(model, "ac", without=["REC"])
eq.impedance_ohm, eq.short_circuit_mva          # (0.00163+0.01600j) ohm, 29.6 MVA
power_flow.converter_operating_point(model, "REC", active_power_mw=-1.5)
# {"active_power_mw": -1.5, "reactive_power_mvar": 0.0, "voltage_kv": 0.6855, "angle_deg": -2.909}
op = power_flow.converter_operating_point(model, "REC", dc_power_mw=-1.5)
# {"active_power_mw": -1.5057, "reactive_power_mvar": 0.0, "voltage_kv": 0.6855, "angle_deg": -2.920}
```

The example's angle is rounded from a calculation by hand; the function gives −2.909°, the
angle at which the phasor solution puts the bus. The difference of 0.02° is small enough
that the example stays in its steady state until its step (W183 only, without the step),
but use the function's values in your own models.

`thevenin` is the network seen from the bus (here the source and the transformer, 29.6 MVA
of short-circuit power at 0.69 kV), found from two phasor solutions of the model with an
ideal source at the bus; `converter_operating_point` solves the converter behind it. With
`dc_power_mw` the power is that of the dc side, and the function adds the loss of the
reactor: the stack then takes exactly 1.5 MW.

## 5. Command the power of the stack

`power_to_voltage_table` gives the dc voltages at which the stack takes given powers: the
points of a `piecewise_linear` block that turns a power reference (MW) into the reference
of the dc voltage. Replace the controls of the example with a step of the power reference
from 1.5 MW to 1.0 MW at 0.5 s, and write the operating point of section 4:

```python
model["components"][2]["operating_point"] = op               # REC, from dc_power_mw=-1.5
x, y = electrolyzer.power_to_voltage_table(stack, [0.5, 1.0, 1.5, 2.0])
# x = [0.5, 1.0, 1.5, 2.0] MW, y = [932.8, 1024.2, 1099.0, 1164.6] V
model["controls"] = [
    {"type": "step", "name": "p_ref_mw", "time_s": 0.5, "before": 1.5, "after": 1.0},
    {"type": "piecewise_linear", "name": "vdc_ref", "input": "p_ref_mw", "x": x, "y": y},
    {"type": "sum", "name": "vdc_err", "inputs": ["REC.v_dc", "vdc_ref"], "signs": [1.0, -1.0]},
    {"type": "pi", "name": "i_d_ref", "input": "vdc_err", "proportional_gain": 0.01,
     "integral_gain_per_s": 0.5, "initial_integral": "REC.i_d"},
]
model["outputs"].append({"type": "signal", "signal": "EL1.p"})
r = openkeito.run(model)
```

The run starts at the dc voltage of the table at 1.5 MW, 1098.98 V, and stays there within
0.004 V until the step; the stack takes 1.5000 MW. Only the step leaves the steady state
(W220, with W183 as before).

![Power, dc voltage and hydrogen through a step of the power reference](figures/t1_power_step.png)

*Figure 1.3. The power reference steps from 1.5 MW to 1.0 MW at 0.5 s. The stack power is
within 1 % of 1.0 MW from 55.6 ms after the step on, and ends at 1.0000 MW at 1024.20 V and
976.4 A; the hydrogen falls from 30.80 kg/h to 22.03 kg/h. The gains of the dc-voltage
controller are those of the example; tuning them is not part of this tutorial.*

Why the operating point matters: hold the reference at 1.5 MW (`"after": 1.5`) and keep the
operating point of the example (1.5 MW at the ac terminals). The stack then starts at
1.494 MW while the reference asks for 1.5 MW; the controller moves the dc voltage by
0.95 V to reach it, and W220 reports the departure. With the operating point from
`dc_power_mw=-1.5` the same run stays within 0.004 V and has no W220.

## Checks before you trust a result

| Check | Where |
|---|---|
| `status` is `"completed"` | `summary.json` |
| W220 only where you changed something on purpose | `summary.json` `warnings` |
| the dc voltage before the first event is flat | the first rows of `V(dc)` |
| the stack's voltage at its power agrees with `electrolyzer.stack_at_power` | Python |
| the `operating_point` comes from a power flow at the power you start from | `power_flow.converter_operating_point` |
| the rectifier and the transformer are rated for the power | by hand: nothing warns of an overload |

What the model leaves out: the temperature is constant (no thermal model); pressure, gas
purity and ageing are not modelled; the rectifier is averaged (no switching harmonics).

## Next

- [model.md, Electrolyzer stack](../model.md#electrolyzer-stack): every field, how it is
  verified, and the coefficients and the base of their logarithm.
- [python.md, Electrolyzer stacks](../python.md#electrolyzer-stacks) and
  [Operating points of converters](../python.md#operating-points-of-converters).
- [Tutorial 2](02-electrolyzer-plant.md): a plant of 10 MW on a 6.6 kV bus with alkaline
  and PEM stacks.

Ulleberg, Ø. (2003). Modeling of advanced alkaline electrolyzers: a system simulation
approach. *Int. J. Hydrogen Energy* 28(1), 21–33.
