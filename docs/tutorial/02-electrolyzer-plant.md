# Tutorial 2: a 10 MW electrolysis plant, alkaline and PEM

You will turn a PEM cell published with its equations into the coefficients of
`electrolyzer_stack`, size an alkaline and a PEM stack for 10 MW on the same dc voltage,
build the plant around them (a 6.6 kV bus, a transformer, a rectifier), find its operating
point, step its power from 10 MW to 6 MW with each stack and see what the double-layer
capacitance changes. About 30 minutes; every run below takes under a second. It assumes
[tutorial 1](01-electrolyzer.md). The numbers and figures come from
[02_electrolyzer_plant.py](02_electrolyzer_plant.py).

## 1. A PEM cell in the form of the component

The component has the cell voltage of Ulleberg (2003),
u(j) = u_rev + r·j + s·log10(t·j + 1), with coefficients that may depend on the temperature
([model.md](../model.md#electrolyzer-stack)). Papers on PEM cells usually give the Tafel
form instead: an activation term for the anode and one for the cathode, each with an
exchange current density i0 and a charge transfer coefficient α, and the resistance of the
membrane, the plates and the current collectors:

u(j) = u_rev + r·j + (RT/(2F))·[ln(j/i0,a)/α_a + ln(j/i0,c)/α_c].

The two logarithms add up to one, s·log10(j/i0,eff), exactly for any α_a and α_c, so the
Tafel form is the component's form at one temperature with t = 1/i0,eff; the only
difference is the "+1" inside the logarithm, which puts the component's voltage higher by
s·log10(1 + i0,eff/j). `electrolyzer.tafel_coefficients` does this mapping.

The cell here is the one of Pfennig et al. (2025): a stack of 25 cells of 6000 cm² of the
megawatt class at 60 °C, with every value in their Tables 2 and 6 (i0,a = 1.0000001e-5 and
i0,c = 0.278 A/cm², α = 0.5 for both, a membrane of 178 µm with a water content of 22). The
reversible voltage and the conductivity of the membrane come from their Eqs. (13) and (21),
and the resistances of the plates and current collectors from Eq. (20) with the numbers of
Table 2: 26 bipolar plates and 50 current collectors in a stack of 25 cells, that is 26/25
plates and 2 collectors per cell.

```python
import math
from openkeito import electrolyzer

kelvin = 60.0 + 273.15
u_rev = 1.229 - 8.5e-4 * (kelvin - 298.0)                                        # 1.19912 V
sigma = (0.005139 * 22 - 0.00326) * math.exp(1268 * (1 / 303 - 1 / kelvin))      # 0.16035 S/cm
r = 178e-4 / sigma + 26 / 25 * 1.2 / 133.3 + 50 / 25 * 0.2 / 145.0              # 0.12313 ohm cm2
pem = electrolyzer.tafel_coefficients(
    temperature_c=60.0, reversible_voltage_v=u_rev, area_resistance_ohm_cm2=r,
    exchange_current_density_a_per_cm2=(1.0000001e-5, 0.278),                    # anode, cathode
    charge_transfer_coefficients=(0.5, 0.5))
# {"temperature_c": 60.0, "reversible_voltage_v": 1.19912, "ohmic_coefficients": [1.2313e-05, 0.0],
#  "overvoltage_coefficients": [0.13221, 0.0, 0.0], "current_density_coefficients": [0.05998, 0.0, 0.0]}
```

Of the 0.12313 Ω·cm², the membrane has 0.11101, the plates 0.00936 and the collectors
0.00276. At the rated point of the paper, 2.4374 A/cm², the Tafel form gives 1.91766 V and
the component 1.91770 V; the paper's stack takes 701 350 W there, which is 1.91830 V per
cell, 0.64 mV above the Tafel form. Read with one plate and one collector per cell instead
of the numbers of Table 2, the same equations give 1.91342 V, 4.9 mV below the paper.
Eq. (19) has one R_cc and one R_bp and does not say how many plates a cell has; the
numbers of Table 2 come closest.

The "+1" costs 0.05 mV at 2 A/cm², 0.10 mV at 1 A/cm², 0.95 mV at 0.1 A/cm² and 8.85 mV at
0.01 A/cm² (i0,eff = 1.667e-3 A/cm²). It grows with i0,eff: check s·log10(1 + i0,eff/j) for
your own exchange current densities. The Tafel form itself is meant for the current
densities of operation: with i0,c = 0.278 A/cm² its cathode term is negative below
0.278 A/cm².

**The set holds at 60 °C only.** Every coefficient it returns is a constant, so changing
`temperature_c` of this stack changes nothing. For another temperature, evaluate u_rev, r
and the exchange current densities there and call `tafel_coefficients` again; where the
temperature moves during a run, give the stack the block `tafel`, which follows it
([tutorial 3](03-electrolyzer-thermal.md)).

![Cell voltage over current density of the two cells](figures/t2_polarization.png)

*Figure 2.1. The cell voltage of the alkaline cell of tutorial 1 at 70 °C and of the PEM
cell at 60 °C. The marks are the stacks of section 2 at 10 MW and 6 MW. The alkaline cell
is run at 0.2 to 0.3 A/cm², the PEM cell at 1.3 to 2 A/cm².*

## 2. Size the two stacks for 10 MW

Both stacks are sized to take 10 MW at a dc voltage near 1200 V, the rated dc voltage of
the rectifier: the alkaline one (the stack of tutorial 1) at 0.3 A/cm², the PEM one at
2 A/cm².

```python
import json
model = json.load(open("examples/electrolyzer.json"))
alkaline = model["components"][4]                                                # EL1
alk = electrolyzer.size_stack(alkaline, 10.0, 0.3, dc_voltage_v=1200.0)
pem_stack = electrolyzer.size_stack(dict(alkaline, **pem), 10.0, 2.0, dc_voltage_v=1200.0)
```

| | Alkaline, 70 °C | PEM, 60 °C |
|---|---|---|
| Cells in series | 589 | 648 |
| Electrode area | 2.776 m² | 0.4165 m² |
| At 10 MW: current, voltage | 8326.5 A, 1200.98 V | 8330.4 A, 1200.42 V |
| Cell voltage | 2.039 V | 1.852 V |
| Hydrogen, energy | 184.44 kg/h, 54.2 kWh/kg | 203.01 kg/h, 49.3 kWh/kg |
| At 6 MW: current density, voltage | 0.2004 A/cm², 1078.48 V | 1.279 A/cm², 1126.27 V |
| Hydrogen, energy | 123.23 kg/h, 48.7 kWh/kg | 129.82 kg/h, 46.2 kWh/kg |

A stack of the component is one string of cells. The PEM stack stands for about 26 of the
paper's stacks of 25 cells in series (648/25 = 25.92), each with 0.69 times its area; a
plant of several strings in parallel is one stack with their areas added, as long as they
share the dc voltage.

## 3. The plant and its ratings

The plant is the model of tutorial 1 made larger:

| Part | Component | Main values |
|---|---|---|
| Grid | `three_phase_source` `G1` on `grid` | 6.6 kV, 100 MVA of short-circuit power, X/R = 10 |
| Transformer | `three_phase_transformer` `T1`, `grid` → `ac` | 6.6/0.69 kV, 12.5 MVA, 6 %, YNyn0 |
| Rectifier | `grid_following_converter` `REC` | 12 MVA, 0.69 kV, rated dc voltage 1.2 kV, `modulation_limit` 1.155 |
| Dc link | `capacitor` `CDC` | 0.12 F (six times that of tutorial 1, for six times the rating) |
| Stack | `electrolyzer_stack` `EL1` | the alkaline or the PEM stack of section 2 |

The rectifier of 12 MVA stands for the several rectifiers of a real plant, lumped into one
averaged model. The controls are those of tutorial 1, section 5, with a table of 2 to
12 MW. `plant(stack)` in the script builds the model; `power_flow` gives the operating
point for 10 MW on the dc side:

```python
op = power_flow.converter_operating_point(model, "REC", dc_power_mw=-10.0)
# {"active_power_mw": -10.0444, "reactive_power_mvar": 0.0, "voltage_kv": 0.6715, "angle_deg": -8.743}
```

The network behind the 0.69 kV bus has 67.6 MVA of short-circuit power. Check the ratings
by hand, since nothing in a run warns of an overload: the transformer carries 0.80 of its
12.5 MVA, the rectifier 0.86 of its rated current (the bus is at 0.6715 kV, not 0.69 kV).

## 4. Step the power from 10 MW to 6 MW

```python
for stack in (alk, pem_stack):
    r = openkeito.run(plant(stack))
```

Both runs complete with W183 and W220 (the step), and stay within 0.005 V of their dc
voltage until the step.

![Power, dc voltage and hydrogen of the two plants through a step of the power](figures/t2_power_step.png)

*Figure 2.2. The power reference steps from 10 MW to 6 MW at 0.5 s. The stack power is within
1 % of 6 MW from 50 ms after the step on with the alkaline stack and from 77 ms on with the
PEM stack.*

| | Alkaline | PEM |
|---|---|---|
| Dc voltage, 10 → 6 MW | 1200.98 → 1078.48 V (−10.2 %) | 1200.42 → 1126.27 V (−6.2 %) |
| Hydrogen | 184.44 → 123.23 kg/h | 203.01 → 129.82 kg/h |
| Modulation index, 10 → 6 MW | 0.917 → 1.032 | 0.917 → 0.988 |

The alkaline stack moves the dc voltage more for the same change of power: its area
resistance is 1.88 Ω·cm² at 70 °C against 0.123 Ω·cm² of the PEM cell, so its cell voltage
rises more steeply with the current density (Figure 2.1). A lower dc voltage needs a higher
modulation index m = 2|e|/V_dc, with |e| the peak phase voltage of the rectifier's source
(`REC.e.d`, `REC.e.q`): at 6 MW the alkaline plant needs 1.032 against the limit of 1.155.
Sized for 1100 V instead (539 cells), the same plant falls from 1099.03 V to 986.93 V and
needs 1.127 at 6 MW: a lower power, a higher grid voltage or the undershoot of the dc
voltage after a step would bring it to the limit, where the rectifier stops following its
reference. Size the stack, the dc voltage and the
rectifier together for the lowest power you will run.

## 5. The double-layer capacitance is an assumption

The component puts a capacitance c·A/N (c per area of a cell) across the activation
overvoltage of the stack. The value matters only for how fast the voltage follows a change of current;
the steady states above do not depend on it. Two values:

- 2 F/m², that of the examples;
- 22 356 F/m², from the dynamic model that Guilbert and Vitale (2019) identified on a PEM
  stack of 3 cells of 50 cm² between 0.04 and 0.16 A/cm²: two R∥C branches with
  C = 37.26 F each (assumed equal), that is 3 × 37.26 F / 50 cm².

The second value is not a double-layer capacitance alone: the paper's two time constants,
1.30 s and 11.8 s, include slower effects, and one capacitance cannot hold both. Take it
as an upper end, not as a measured value for your stack.

With the capacitance in parallel with the activation resistance, the time constant is
τ = c·s/(ln 10·(j + 1/t)): it does not depend on N or A, and it falls as the current
density rises.

| τ | 0.1 A/cm² | 0.2 A/cm² | 0.3 A/cm² | 1.28 A/cm² | 2 A/cm² |
|---|---|---|---|---|---|
| PEM, 22 356 F/m² | 1.26 s | | | 0.100 s | 64 ms |
| PEM, 2 F/m² | 113 µs | | | 9.0 µs | 5.7 µs |
| Alkaline, 22 356 F/m² | 1.13 s | 0.57 s | 0.38 s | | |
| Alkaline, 2 F/m² | 101 µs | 51 µs | 34 µs | | |

At the points of this plant, 22 356 F/m² gives 64 ms to 0.57 s, not the 1.30 s and 11.8 s
of the paper; near 0.1 A/cm² it comes close to the shorter one. With 2 F/m² the PEM time
constant is shorter than the time step of 50 µs, and the overvoltage follows the current
at once. Because τ is shorter than the step, the voltage overshoots for the first few steps
after the jump (2S-DIRK, the default method): in the first step it falls by 104.8 % of the
whole change, a few volts below the end, and is within 1 % of the end after 0.1 ms.

![Voltage of the PEM stack after a step of its current, two capacitances](figures/t2_double_layer.png)

*Figure 2.3. The PEM stack alone on a current source that steps from its current at 10 MW
to that at 6 MW at 0.1 s: the voltage falls by 74.14 V in all. The resistance r·j takes
77.6 % of the change at once; with 22 356 F/m² the rest follows the activation overvoltage,
within 1 % of the end after 291 ms, and with 2 F/m² after 0.1 ms.*

In the plant, the PEM stack with 22 356 F/m² brings the power within 1 % of 6 MW 220 ms after
the step instead of 77 ms. If the response of the plant within a second matters to your
study, run both values; if only its steady states matter, the value does not.

## Checks before you trust a result

| Check | Where |
|---|---|
| the coefficients come from equations at the temperature of the stack | `tafel_coefficients`, called again for another temperature |
| the "+1" is small at your current densities | s·log10(1 + i0,eff/j) |
| the dc voltage at the lowest power keeps the modulation index below its limit | m = 2·hypot(`REC.e.d`, `REC.e.q`)·563.4 V/V_dc (`REC.e.d` and `REC.e.q` in per unit of the rated peak phase voltage, 0.69 kV·√2/√3 = 563.4 V) |
| the rectifier and the transformer are rated for the power | by hand |
| a result does not hang on the double-layer capacitance, or both values are shown | two runs |

What the model leaves out: the temperature is constant here (a temperature that follows a
heat balance is [tutorial 3](03-electrolyzer-thermal.md); the component has no thermal model); pressure, gas crossover, the diffusion overvoltage and ageing are not
modelled; the rectifier is averaged; the PEM coefficients come from the equations of one
paper with its own fitted exchange current densities, not from a measured stack.

## Next

- [model.md, Electrolyzer stack](../model.md#electrolyzer-stack): the fields, the mapping
  from the Tafel form, and the values of the double-layer capacitance.
- [python.md, Electrolyzer stacks](../python.md#electrolyzer-stacks): `tafel_coefficients`,
  `size_stack`, `stack_at_power`.
- [Tutorial 3](03-electrolyzer-thermal.md): a PEM stack whose temperature follows a heat
  balance of control blocks.
- Planned: grid faults and weak grids with this plant.

Guilbert, D., Vitale, G. (2019). Dynamic emulation of a PEM electrolyzer by time constant
based exponential model. *Energies* 12(4), 750. doi:10.3390/en12040750

Pfennig, M., Schiffer, B., Clees, T. (2025). Thermodynamical and electrochemical model of a
PEM electrolyzer plant in the megawatt range with a literature analysis of the fitting
parameters. *Int. J. Hydrogen Energy* 104, 567–583. doi:10.1016/j.ijhydene.2024.04.335

Ulleberg, Ø. (2003). Modeling of advanced alkaline electrolyzers: a system simulation
approach. *Int. J. Hydrogen Energy* 28(1), 21–33.
