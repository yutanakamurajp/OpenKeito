# Tutorial 3: a PEM stack that heats itself

You will run a PEM stack whose temperature is a control signal, build its heat balance out
of control blocks (the heat the stack makes, a loss and a PI cooling), see the cell voltage
fall as the stack warms up, check the stack against the equations of the Python package at
the temperature of every step, keep the cost of a changing temperature small with a
`sampler`, and see what a limit on the temperature does. About 25 minutes; the run takes
under a second. It assumes [tutorial 2](02-electrolyzer-plant.md) (the cell of Pfennig et
al. and the Tafel form). The numbers and figures come from
[03_electrolyzer_thermal.py](03_electrolyzer_thermal.py), the model is
[examples/electrolyzer_thermal.json](../../examples/electrolyzer_thermal.json).

## 1. The idea: the temperature is a signal, the heat is yours

The coefficients of the cell depend on the temperature: the membrane conducts better when it
is warm, the activation overvoltage and the reversible voltage change, and the cell voltage
falls by a few mV per K. In tutorial 2 the temperature was one number, `temperature_c`, and
every coefficient was evaluated there once. For a stack that warms up under its own losses
you need the temperature to move during the run. The component does it in two parts:

- **`temperature_signal`** names a control signal in °C. At every grid point the stack reads
  it and uses it, for the next time step, in the resistance, the reversible voltage and the
  overvoltage of activation. `minimum_temperature_c` and `maximum_temperature_c` are then
  required: a value outside them is held at the limit and counted in the warning W272.
- **The heat balance is not in the component.** A thermal model is a choice (how the stack
  is cooled, how much water, the pressure), so you write it with control blocks from the
  signals the component already gives: the power `EL1.p` and the current `EL1.i`. The heat
  the stack makes is the power less the part that leaves as hydrogen,

  Q_gen = `EL1.p` − N·U_tn·`EL1.i`, with U_tn = ΔH/(2F) = 1.48121 V,

  and the temperature follows C_th·dT/dt = Q_gen − Φ·(T − T_amb) − Q_cool.

The stack needs the cell in a form whose coefficients follow the temperature. The block
`tafel` is that form for a PEM cell: the exchange current densities, the charge transfer
coefficients, the membrane with its Arrhenius law and the plates, all as in the paper, and
the component evaluates them at the temperature of the signal (the set of
`tafel_coefficients` of tutorial 2 holds at one temperature only). The reversible voltage
falls with `reversible_voltage_slope_v_per_c` (−8.5e-4 V/°C for the paper).

## 2. The model

`electrolyzer_thermal.json` is one stack on a current source: 25 cells of 0.6 m², the cell of
the paper in the block `tafel`, 14 624 A, which is 2.4374 A/cm², the rated point of the paper.

| Part | Block | What it does |
|---|---|---|
| Source | `current_source` `J1` | a constant 14 624 A into the node `dc` |
| Stack | `electrolyzer_stack` `EL1` | `tafel`, `temperature_c` 60 °C, `temperature_signal` `t_sampled_c`, limits 10 to 95 °C |
| Heat of the reaction | `gain` `q_tn_w` | 37.03025 V (= 25·1.48121 V) times `EL1.i` |
| Heat made | `sum` `q_gen_w` | `EL1.p` − `q_tn_w` |
| Loss | `expression` `q_loss_w` | 67 W/K · (T − 25 °C), the Φ of the paper |
| Cooling | `pi` `q_cool_w` | on T − 75 °C, 80 000 W/K and 20 000 W/(K·s), limited to 0 to 250 kW |
| Balance | `sum` `q_net_w`, `integrator` `t_stack_c` | the integrator has the gain 1/C_th = 5e-5 K/(W·s) and starts at `EL1.initial_temperature_c` |
| Sampler | `sampler` `t_sampled_c` | the temperature every 20 ms, held in between |

Four things in it are worth knowing before you build your own.

- **`EL1.initial_temperature_c`** is a signal of the stack that is `temperature_c`, 60 °C,
  constant. The integrator starts at it (`"initial_value": "EL1.initial_temperature_c"`). Before
  the first grid point, in the steady-state initialization, the stack is at `temperature_c`;
  if the integrator started at another value the coefficients would jump at the first grid
  point, and in a run that starts in its steady state that jump is W220.
- **The thermal capacity is scaled.** The stack of the paper has C_th = 815 445 J/K, so its
  158 kW heat it at 0.19 K/s before any cooling or loss, and a rise of 15 K takes over a
  minute. The example uses 20 kJ/K, 1/40.8 of it, so that the same 158 kW heat it at 7.9 K/s
  and 8 s show what takes five minutes. The loss Φ is the value of
  the paper and is small next to 158 kW. For a study of the thermal behaviour, use your own
  capacity and run as long as the time constants need.
- **A step of delay.** The stack reads the signal at a grid point and uses it for the next
  step, as a `controlled_resistor` does, so the loop from `EL1.p` and `EL1.i` through the
  balance back to the temperature has a delay of one step (50 µs). Against a thermal time
  constant of seconds it does not matter. The loop is not an algebraic loop, because the
  integrator and the sampler hold a state.
- **The sampler** is explained in section 4.

```python
import openkeito
r = openkeito.run("examples/electrolyzer_thermal.json")
# status "completed", warnings ["W183"]
```

W183 is the usual notice that the controls start from their own initial values on the steady
state of the circuit; the integrator and the PI have theirs. There is no W220 (the run is at
rest) and no W272 (the temperature stays between 10 and 95 °C).

## 3. What the run shows

At the start the stack makes 158.03 kW of heat from 699.56 kW of power, the figure that
Pfennig et al. give for their stack (158.0 kW). On 20 kJ/K that heats the stack at 7.90 K/s.
The temperature reaches the set point of 75 °C at 2.0208 s, where the PI takes over; it
goes on to 76.54 °C at 2.7776 s (there the cooling is still 140.7 kW against 144.2 kW of heat, and the
integral of the PI has to catch up) and has come back to 75.41 °C at 8 s. Hydrogen is 13.75 kg/h throughout: it follows
the current, not the temperature.

![Temperature, heat and cell voltage of the stack](figures/t3_thermal.png)

*Figure 3.1. The stack on a constant current. The temperature rises linearly until 2 s; the
cooling then rises from 0 to the heat the stack makes, and the temperature turns around at
76.54 °C. The cell voltage falls with the temperature.*

| | Start | 8 s |
|---|---|---|
| Temperature | 60.00 °C | 75.41 °C |
| Cell voltage | 1.9135 V | 1.8778 V (lowest 1.8756 V) |
| Stack power | 699.56 kW | 686.52 kW |
| Heat made | 158.03 kW | 144.99 kW |
| Cooling | 0 | 143.81 kW |

The cell voltage falls by 2.31 mV/K, and the heat falls with it: a warmer stack needs less
voltage for the same current and makes less heat. At constant 60 °C the voltage would stay
at 1.9135 V; the coupling takes 35.7 mV (1.9 %) off each cell at 8 s, which on a stack
of a constant current is a power less by 13 kW.

**Check against the equations.** Between two samples the stack is a stack at a constant
temperature, so its voltage must be the equation of the Python package there:
`electrolyzer.stack_voltage(stack, 14624.0, temperature_c=T)`, with T the sampled
temperature of the grid point before (the stack uses the value of the step before). Over
the run the two agree to 2.8e-10 V, taking every 7th step except the first 20 after a
sample; in the steps right after a sample, while the overvoltage follows the new
coefficients through the double layer, they differ by up to 0.98 mV of the 47.8 V.

## 4. Cost: a temperature that changes is a new matrix

The resistance of the stack depends on the temperature. When a resistance changes in the
middle of a run the solver factorizes the matrix again, as it does when a switch changes,
and under the trapezoidal rule it takes two half steps of the backward Euler method. The
change is not an event and nothing is reported, but the cost is real: a temperature that
changes at every step makes a new matrix at every step.

The example passes the temperature through a `sampler`: every 20 ms (400 steps of 50 µs) it
takes the temperature of the integrator and holds it. The stack changes 400 times in 8 s
and the solver factorizes 611 times in 160 000 steps. Reading the integrator directly
(`"temperature_signal": "t_stack_c"`) takes 160 007; a sampler of 1 ms takes 8 017.

![The temperature that the stack sees and its cell voltage, three ways](figures/t3_sampler.png)

*Figure 3.2. The same model with the sampler at 20 ms and 1 ms and with the temperature read
at every step, 1.00 to 1.12 s. The stack sees the temperature in steps of 0.15 K, and its
voltage falls in steps of 0.34 mV a cell.*

The price is a temperature that is held: it is the sampled value, up to one period old, so
the stack's temperature lags by 20 ms × 7.4 K/s = 0.15 K at 1 s. That is 0.0061 K at
the most in the temperature of the integrator, since the heat balance feeds back on
itself only through the voltage, and 10.4 mV at most in the stack voltage against the run
that reads every step (0.022 % of 47.8 V). Choose the period long against the time step and
short against the thermal time constant: for the real capacity of 815 kJ/K, 0.1 to 1 s.

## 5. The limits are checked, not trusted

`minimum_temperature_c` and `maximum_temperature_c` bound what the stack uses; the integrator
that makes the temperature is not bounded by them. The component does not know the boiling
point, which depends on the pressure: choose the maximum for your stack. Set it to 70 °C:

```python
model["components"][1]["maximum_temperature_c"] = 70.0
```

The run completes with W272 besides W183: the signal was above the maximum at 133 200 of its
160 001 grid points and was held at 70 °C. The integrator goes on to 75.42 °C, as it does not
know, and the stack stays at 70 °C with 1.8891 V a cell at the end. A reading that sits at a
limit for most of the run is not the physics of your stack: treat W272 as a result to look at,
not as a note. NaN or infinity in the signal stops the run with E251, as in every signal.

The range is checked when the model is validated (E130 and E132): the minimum below the
maximum, the minimum above −273.15 °C and the nominal `temperature_c` within them.

## Checks before you trust a result

| Check | Where |
|---|---|
| the integrator of the temperature starts at `EL1.initial_temperature_c` | no W220 at t = 0 |
| the temperature stays inside its limits | no W272 in the summary |
| the thermal capacity and the cooling are those of your stack, not the scaled ones of the example | by hand |
| the sampler's period is long against the time step and short against the thermal time constant | `factorizations` in `summary.json` against the temperature held between samples |
| the cell voltage at the temperature is the equation | `electrolyzer.stack_voltage(..., temperature_c=T)` |
| the current density is one where the Tafel form holds (above 0.278 A/cm² for this cell) | tutorial 2 |

What the model leaves out: the heat balance is a single lumped capacity, with no coolant,
no gradient inside the stack and no heat of the gases; pressure, gas crossover, the
diffusion overvoltage and ageing are not modelled; the capacity of the example is scaled;
the stack is on a current source, not behind a rectifier.

## Next

- [model.md, Electrolyzer stack](../model.md#electrolyzer-stack): `temperature_signal`, the
  block `tafel`, W272 and the limits of the temperature.
- [python.md, Electrolyzer stacks](../python.md#electrolyzer-stacks): the functions with
  `temperature_c=`.
- Planned: grid faults and weak grids with the plant of tutorial 2.

Pfennig, M., Schiffer, B., Clees, T. (2025). Thermodynamical and electrochemical model of a
PEM electrolyzer plant in the megawatt range with a literature analysis of the fitting
parameters. *Int. J. Hydrogen Energy* 104, 567–583. doi:10.1016/j.ijhydene.2024.04.335
