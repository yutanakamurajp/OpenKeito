# What OpenKeito can do, and what it cannot do yet

Each row of the first part names the test or the example that shows it: the tests run with
`cargo test --workspace`, `python -m pytest` and the `node` commands of
[CONTRIBUTING.md](../CONTRIBUTING.md); the examples are in [examples/](../examples) and run
with `openkeito run`. The numbers come from those tests or from the pages they link to.
[model.md](model.md) describes the format of everything listed here, and
[numerical-method.md](numerical-method.md#verification) the cases of the tests in more detail.

- [What it can do](#what-it-can-do): [circuits and the solver](#circuits-and-the-solver),
  [power electronics](#power-electronics), [three-phase networks](#three-phase-networks),
  [machines and converters](#machines-and-converters), [controls](#controls),
  [from the planning tools](#from-the-planning-tools),
  [grid-connection tests](#grid-connection-tests), [ways in](#ways-in),
  [results that do not change](#results-that-do-not-change)
- [What it cannot do yet](#what-it-cannot-do-yet)
- [Examples](#examples)

## What it can do

### Circuits and the solver

| Capability | Checked by |
|---|---|
| Linear R, L and C, voltage and current sources (dc, sine, step), with two integration methods (2S-DIRK and the trapezoidal rule) of second order: halving the step divides the error by about 4 | [analytic.rs](../crates/openkeito-core/tests/analytic.rs); [rlc.json](../examples/rlc.json) |
| 2S-DIRK damps the fast mode that an interrupted inductive current leaves within a few steps; the trapezoidal rule keeps its sign reversals, and the test checks both factors | [analytic.rs](../crates/openkeito-core/tests/analytic.rs) (`chopping_an_inductor_current_leaves_no_numerical_oscillation`, `interrupting_an_inductive_current_matches_theoretical_oscillation_factors`) |
| Switches that close and open at given times, interrupt at a current zero, and accept optional `on_resistance_ohm` and `off_resistance_ohm` (format `"0.13"`) | [analytic.rs](../crates/openkeito-core/tests/analytic.rs), [switching.rs](../crates/openkeito-core/tests/switching.rs) (`a_contact_opens_at_its_current_zero_within_a_step`), [switch_resistance.rs (model)](../crates/openkeito-model/tests/switch_resistance.rs), [switch_resistance.rs (core)](../crates/openkeito-core/tests/switch_resistance.rs); [rl_breaker.json](../examples/rl_breaker.json) |
| Dependent sources `vcvs`, `vccs`, `cccs` and `ccvs`, solved within the time step: an inverting amplifier of gain 1e5 within 3.3e-16 of its closed form at every step; an ideal transformer built from them | [dependent_sources.rs](../crates/openkeito-core/tests/dependent_sources.rs), [ideal_transformer.rs](../crates/openkeito-core/tests/ideal_transformer.rs); [dependent_sources.json](../examples/dependent_sources.json), [ideal_transformer_vcvs_cccs.json](../examples/ideal_transformer_vcvs_cccs.json) |
| Nonlinear resistors (surge arresters, as a table or a power law) and nonlinear inductors (saturation), solved in the segment of their solution within every stage | [nonlinear.rs](../crates/openkeito-core/tests/nonlinear.rs); [arrester.json](../examples/arrester.json), [saturable_reactor.json](../examples/saturable_reactor.json) |
| Transformer saturation: the inrush current of a transformer switched in at a voltage zero, as its characteristic gives | [nonlinear.rs](../crates/openkeito-core/tests/nonlinear.rs); [transformer_inrush.json](../examples/transformer_inrush.json) |
| Arresters with a series gap (format 0.15, `sparkover_voltage_v`): open until the sparkover voltage, then the characteristic until the current zero, both instants within the step; a ramp sparks over at C·V_s/I to 1.5e-18 s, a sine clears at its zeros within 3.3e-11 s, the rows lie on the characteristic, and a gap that never sparks over is an open circuit to the bit; a capacitor beside the gap does not clear it after the sparkover (backward Euler for a step, and longer while the voltage of the gap still falls by more than a third in a step, up to eight steps more (W263): 1204 runs with C/g from 0.005 to 5 steps and the voltage after the discharge from 1e-6 to 5e-2 of the sparkover voltage, none cleared), and a gap that clears and sparks over the other way at one instant has both events | [gapped_arrester.rs](../crates/openkeito-core/tests/gapped_arrester.rs); [gapped_arrester.json](../examples/gapped_arrester.json) |
| A dense and a sparse LU solver that give the same results; the sparse one chosen for larger circuits | [solvers.rs](../crates/openkeito-core/tests/solvers.rs) |
| Circuits that cannot be solved (loops of ideal sources, floating nodes, singular gains of dependent sources) found by `validate` before the run | [ideal_branches.rs (model)](../crates/openkeito-model/tests/ideal_branches.rs), [ideal_branches.rs (core)](../crates/openkeito-core/tests/ideal_branches.rs), [dependent_sources.rs (model)](../crates/openkeito-model/tests/dependent_sources.rs) |

### Power electronics

| Capability | Checked by |
|---|---|
| Diodes and controlled switches: a buck converter in continuous and discontinuous conduction and with PI control, and single-phase diode bridges, against exact piecewise solutions | [power_electronics.rs](../crates/openkeito-core/tests/power_electronics.rs); [buck.json](../examples/buck.json), [buck_pi.json](../examples/buck_pi.json), [rectifier.json](../examples/rectifier.json) |
| Switching instants within the time step (`"switching": "interpolated"`, the default from format `"0.10"` on): second order across switching, so a step ten times wider keeps the accuracy of switching at grid points | [switching.rs](../crates/openkeito-core/tests/switching.rs) (`buck_in_continuous_conduction_follows_the_ideal_instants_to_second_order`, `a_ten_times_wider_step_keeps_the_accuracy_of_switching_at_grid_points`); [buck_interpolated.json](../examples/buck_interpolated.json) |
| A six-pulse diode rectifier with commutation overlap against the textbook average voltage | [switching.rs](../crates/openkeito-core/tests/switching.rs) (`six_pulse_rectifier_has_the_textbook_average_with_commutation_overlap`) |
| Thyristors fired by a gate signal: a six-pulse phase-controlled converter as rectifier and inverter (α = 15° to 150°), average dc voltage within 1.3e-4 (relative) of the textbook formula | [thyristor.rs](../crates/openkeito-core/tests/thyristor.rs); [thyristor_rectifier.json](../examples/thyristor_rectifier.json) |
| The turn-off time of a thyristor (format `"0.14"`): a forward voltage within the time after its current fell to zero turns it on again without a gate signal, at the boundary to a nanosecond, on the grid and within steps, under both methods | [thyristor_turn_off.rs](../crates/openkeito-core/tests/thyristor_turn_off.rs) |
| A three-phase two-level PWM inverter (six switches and six diodes) at 20 µs: the carrier-period average of the phase current within about 1e-4 of the rated peak of a 0.25 µs solution, with and without dead time (the table of its ignored test, [numerical-method.md](numerical-method.md#a-three-phase-pwm-inverter-at-large-steps); the test that always runs bounds it against a 1 µs solution) | [pwm_inverter.rs](../crates/openkeito-core/tests/pwm_inverter.rs) |
| Gates made from the angle of a phase-locked loop (firing pulses, PWM) switch within the step: the same 401 events as the PWM made from a sine wave, at instants 4.9e-17 s apart (from 0.17.0) | [pll_gates.rs](../crates/openkeito-core/tests/pll_gates.rs), [thyristor.rs](../crates/openkeito-core/tests/thyristor.rs) |
| Gates written as logical expressions, switching at the closed-form instants within 1e-12 s | [expression_logic.rs (cli)](../crates/openkeito-cli/tests/expression_logic.rs); [expression_logic.json](../examples/expression_logic.json) |

### Three-phase networks

| Capability | Checked by |
|---|---|
| Faults of every type, bolted and through resistances, against symmetrical components (relative error 3.2e-6 for the trapezoidal rule at 20 µs, which is (ωh)²/12); each phase clears at its own current zero | [three_phase.rs](../crates/openkeito-core/tests/three_phase.rs); [three_phase_fault.json](../examples/three_phase_fault.json) |
| Three-phase transformers with vector groups, short-circuit and magnetizing currents, tap changes; ideal transformers and phase shifters | [three_phase.rs](../crates/openkeito-core/tests/three_phase.rs), [ideal_transformer.rs](../crates/openkeito-core/tests/ideal_transformer.rs) |
| Pi lines, which approach the distributed line with the square of the number of sections | [three_phase.rs](../crates/openkeito-core/tests/three_phase.rs), [bergeron.rs](../crates/openkeito-core/tests/bergeron.rs) |
| Travelling-wave lines with constant parameters: against the lattice diagram to rounding (1e-15 of the source voltage) when the travel time is a whole number of steps; modes of transposed and untransposed lines | [bergeron.rs](../crates/openkeito-core/tests/bergeron.rs); [line_energization.json](../examples/line_energization.json) |
| Lines and coupled branches of N conductors (1 to 12, format 0.14: a tower, three phases and ground wires, two circuits): three phases written as nodes give the bits of buses; lossless lines of 1, 4 and 6 conductors against the lattice diagram of every mode to rounding (open, matched and shorted ends); pi sections with the square of their number, also for a transformation to the modes that is not orthogonal (three phases and a ground wire) | [n_conductors.rs](../crates/openkeito-core/tests/n_conductors.rs); [ground_wire_line.json](../examples/ground_wire_line.json) |
| Frequency-dependent lines (format 0.15: modes of a constant transformation, Yc and the propagation function fitted by vector fitting in Python): without losses the rows of the travelling-wave line to 2e-14; rational functions against the frequency domain at every row (5.7e-5 to 6.6e-3 of the source voltage at 1 us, falling with the step; 4.3e-4 where a front arrives at a row, the rounding of the reference); fitted lines of 1, 3 and 4 conductors against the modal solution in the frequency domain within 1 ms of the arrival (8.4e-4 to 6.2e-3); the steady state of the two-port to 1e-12 | [fd_line.rs](../crates/openkeito-core/tests/fd_line.rs); [test_fd_line.py](../python/tests/test_fd_line.py); [frequency_dependent_line.json](../examples/frequency_dependent_line.json) |
| Line constants from the arrangement of the conductors (Python): Carson's integral, series and the complex depth for the earth return, the internal impedance of round conductors with the Bessel functions, bundles and ground wires eliminated; against the closed forms, each other and a published impedance matrix (to its four decimals) | [test_line_constants.py](../python/tests/test_line_constants.py) |
| RL ladders of impedances that depend on the frequency (Python, `openkeito.ladder`): the skin effect of round conductors within 1e-3 of Schelkunoff's formula from 1 Hz to 1 MHz (6 to 8 sections, all positive), and a step response within 1.8e-3 of the numerical inverse Laplace transform of the exact impedance | [test_ladder.py](../python/tests/test_ladder.py); [skin_effect_ladder.json](../examples/skin_effect_ladder.json) |
| Coupled RL branches, three-phase sources, loads of constant impedance and current injections | [three_phase.rs](../crates/openkeito-core/tests/three_phase.rs), [loads_and_injections.rs](../crates/openkeito-core/tests/loads_and_injections.rs); [held_injection.json](../examples/held_injection.json) |
| Steady-state initialization from a phasor solution: a run stays on it (departure 1.2e-6 to 1.7e-6 at 20 µs, falling by 4.00 when the step is halved); components can be left out of it | [steady_state.rs](../crates/openkeito-core/tests/steady_state.rs); [three_phase_fault.json](../examples/three_phase_fault.json) |
| Frequency scans: self, mutual and sequence impedances of buses, to rounding against the hand calculation, and against an EMT run that injects one frequency | [steady_state.rs](../crates/openkeito-core/tests/steady_state.rs) (`scan_agrees_with_an_emt_run_that_injects_one_frequency`), [cli.rs](../crates/openkeito-cli/tests/cli.rs) (`scan_writes_the_impedances_over_frequency`); [line_energization.json](../examples/line_energization.json) |
| A network divided at its travelling-wave lines and solved part by part in threads, with the same rows for every number of threads | [partition.rs](../crates/openkeito-core/tests/partition.rs) (`threads_do_not_change_the_rows_of_a_model_that_asks_for_them`); [line_areas.json](../examples/line_areas.json) |

### Machines and converters

| Capability | Checked by |
|---|---|
| Synchronous machines (Park's model with rotor windings and the swing equation): a terminal short circuit within 2.0e-4 pu at 100 µs of Park's equations integrated separately; the steady state of Kundur's example 3.2 | [synchronous_machine.rs](../crates/openkeito-core/tests/synchronous_machine.rs); [synchronous_machine.json](../examples/synchronous_machine.json) |
| Excitation systems, governors and power system stabilizers on machines: a load step and a stabilizer step against their transfer functions, the swing against the eigenvalue of the linearized system | [test_pss.py](../python/tests/test_pss.py), [test_transition.py](../python/tests/test_transition.py); [machine_avr_governor.json](../examples/machine_avr_governor.json) |
| An averaged grid-following converter with phase-locked loop, current control, current limit and priority: a fault at its terminals holds the current at its limit | [converter.rs](../crates/openkeito-core/tests/converter.rs) (`a_fault_at_the_terminals_holds_the_current_at_its_limit`); [converter.json](../examples/converter.json), [converter_voltage_support.json](../examples/converter_voltage_support.json) |
| The averaged converter gives the fundamental of a switching bridge under the same control | [converter.rs](../crates/openkeito-core/tests/converter.rs) (`the_averaged_model_gives_the_fundamental_of_a_switching_bridge`) |
| A dc side for the converter (`dc_nodes`, format `"0.11"`): the dc power is the ac power and the losses of the reactor (2.9e-10 of the rating with the trapezoidal rule, 1.4e-5 with 2S-DIRK), and the voltage limit follows the dc voltage (from 0.17.0) | [converter_dc.rs](../crates/openkeito-core/tests/converter_dc.rs) |
| An averaged grid-forming converter (format `"0.12"`) with a frequency droop or a virtual synchronous machine, a voltage droop and a current limit: from a power flow it stays within 3.2e-6 pu of the operating point behind short-circuit ratios of 20, 3 and 1.2; the droop of the frequency in an island within 1e-7, the rate of change of the frequency of the machine within 7.3e-5 and its swing within 0.02 % of the linearized equations of the converter, two converters share a load in the ratio of their droops within 1.4e-8; the droop with its lag and the equivalent machine give the same run | [grid_forming.rs](../crates/openkeito-core/tests/grid_forming.rs); [grid_forming.json](../examples/grid_forming.json) |
| The grid-forming converter in a fault: its current at the limit (1.1015 at most for 1.1 per unit), back within 1 % of its power 0.34 s after the clearing, its angle within 2.4° of the grid; behind a short-circuit ratio of 1.2 at 0.8 per unit, a droop of 5 % and a machine of H = 2 s and D = 20 leave the limit and return to the operating point after terminal faults of 0.1, 0.5, 1 and 2 s (the frequency loop on the virtual power, its gain scaled by the share of the current; after 2 s they have turned once more than the grid). With less inertia and damping (H = 1 s, D = 10), the active current first or 1 per unit of power, faults of 0.5 s (1 s with the active current first) were beyond the limit of transient stability: the converter went in and out of its limit for the 15 s that followed; a converter at its limit within the last 0.5 s of the run is W296; a fault that does not reach the limit gives the run without it bit for bit | [grid_forming.rs](../crates/openkeito-core/tests/grid_forming.rs) (`a_fault_at_the_terminals_holds_the_current_and_the_converter_returns`, `after_a_long_fault_the_converter_leaves_its_limit_and_returns`, `a_converter_that_loses_synchronism_after_a_fault_is_reported`); [grid_forming_requirements.json](../examples/grid_test/grid_forming_requirements.json) |
| The grid-forming converter with an LC filter and a PI control of its capacitor voltage (format `"0.13"`): from a power flow its powers stay within 3.6e-5 pu (9.0e-6 at 25 µs) behind short-circuit ratios of 20, 3 and 1.2; a step of its voltage in an island swings with the roots of its linearized equations within 0.14 % (damping) and 0.014 % (frequency); in a three-phase fault at the terminals for 150 ms behind a short-circuit ratio of 10 the current of its sources (`il_magnitude`) stays within 1.4 % of the limit (the grid-side current, `i_magnitude`, also carries the discharge of the capacitor) and it comes back after the clearing (right after a clearing both currents overshoot the limit for a moment: up to 1.125 per unit on the converter side and 1.21 on the grid side with the fault of the grid-forming requirement file behind short-circuit ratios of 10 to 1.2); the response to steps of its references decays with the default gains behind a short-circuit ratio of 50 and in an island | [grid_forming_lc.rs](../crates/openkeito-core/tests/grid_forming_lc.rs) (`a_run_with_an_lc_filter_from_a_power_flow_stays_at_its_operating_point`, `a_step_of_the_voltage_in_an_island_swings_as_the_linearized_converter`, `a_fault_at_the_terminals_holds_the_current_of_the_sources_and_the_converter_returns`, `the_defaults_of_the_filter_are_stable_behind_a_strong_grid_and_in_an_island`); [grid_forming_lc.json](../examples/grid_forming_lc.json) |
| Its current limited by a virtual impedance above a threshold (with the saturation behind it): the current of a fault at the terminals within 0.1 % of the algebraic solution, below the threshold the run with saturation bit for bit; behind a short-circuit ratio of 1.2 a machine of H = 2 s, D = 20 comes back after a fault of 1 s with it, not with saturation | [grid_forming_lc.rs](../crates/openkeito-core/tests/grid_forming_lc.rs) (`a_virtual_impedance_holds_the_fault_current_at_its_algebraic_solution`, `below_its_threshold_the_virtual_impedance_runs_as_saturation`, `saturation_and_virtual_impedance_after_faults_of_several_lengths`) |
| A virtual synchronous machine damped against the frequency of its bus from a phase-locked loop, with a droop k: after a step of the frequency of the grid its power moves by −k Δf/f₀ within 0.03 % whatever D (−D Δf/f₀ when damped against the reference); its swing within 0.05 % of the linearized equations with loops of 5 to 20 Hz | [grid_forming_lc.rs](../crates/openkeito-core/tests/grid_forming_lc.rs) (`a_machine_damped_against_the_frequency_of_the_grid_keeps_only_its_droop`, `the_swing_of_a_machine_damped_against_a_pll_follows_its_linearized_equations`) |
| Generic controls of inverter-based resources (REPCA1, REECA1, REGCA1) built from blocks, starting in the steady state and riding through a fault | [wecc_ibr.json](../examples/wecc_ibr.json); [test_paper_figures.py](../python/tests/test_paper_figures.py) (`test_controls_v07_and_wecc_ibr`) |

### Controls

| Capability | Checked by |
|---|---|
| 39 control blocks: lags, lead-lags, transfer functions, integrators, PI, delays, limiters, rate limiters and more, against their step responses (second order) | [controls.rs](../crates/openkeito-core/tests/controls.rs); [control_blocks.json](../examples/control_blocks.json), [current_control.json](../examples/current_control.json) |
| The rotating frame (abc/dq0) and a phase-locked loop, against the phasor and the linear model of the loop | [controls.rs](../crates/openkeito-core/tests/controls.rs); [pll.json](../examples/pll.json) |
| Piecewise-linear tables, limits given by signals, and anti-windup of the PI block | [controls.rs](../crates/openkeito-core/tests/controls.rs) |
| Mathematical expressions as a block, with 20 functions and the comparison and logical operators | [controls.rs](../crates/openkeito-core/tests/controls.rs), [expression_logic.rs (model)](../crates/openkeito-model/tests/expression_logic.rs), [expression_logic.rs (cli)](../crates/openkeito-cli/tests/expression_logic.rs); [expression_control.json](../examples/expression_control.json) |
| Controlled voltage and current sources, single- and three-phase, that follow a signal one time step late | [controls.rs](../crates/openkeito-core/tests/controls.rs) |
| Blocks with a discrete state (format `"0.14"`): on-delay and off-delay timers, set-reset flip-flops and latches, hysteresis, track and hold, a periodic sampler and a derivative, each against its definition at the grid points (truth table and initial output, the instant of a delay for steps of 100 µs and 10 µs, samples between grid points, the derivative of a ramp exactly and of a sine to second order half a step back); a timer drives a gate within the step with interpolated switching | [logic_blocks.rs](../crates/openkeito-core/tests/logic_blocks.rs) |
| A resistor whose value a control signal gives (format `"0.14"`): a jump at a grid point follows the two exponentials of an RC circuit to second order under both methods, two values give the bits of a controlled switch, a resistance that grows with time follows the closed form of an RL circuit to first order (the value holds over the step), the limits with warning W272, the phasor solutions, and a divided circuit as the undivided one | [controlled_resistor.rs](../crates/openkeito-core/tests/controlled_resistor.rs) |
| A Python function as the controller, called every step or at a control period, matching the built-in blocks to rounding; errors in it stop the run with a diagnostic | [test_ai_control.py](../python/tests/test_ai_control.py) |
| Compiled control code through the public IEEE / CIGRE DLL interface (Windows x64, a build with the feature `dll`): called at its sample time and held, matching the same control built from blocks and the same code called every 4 steps to the bit; ports, parameters, sample time and version compared with the DLL when it is validated, and an error of the DLL stops the run with its message | [dll.rs (core)](../crates/openkeito-core/tests/dll.rs), [dll.rs (cli)](../crates/openkeito-cli/tests/dll.rs), [dll.rs (model)](../crates/openkeito-model/tests/dll.rs) |

### From the planning tools

| Capability | Checked by |
|---|---|
| A pandapower network converted into a model whose steady state is the power flow: case9, case39 and case118, bus voltages to about 1e-10 pu | [test_pandapower.py](../python/tests/test_pandapower.py) (`test_the_steady_state_is_the_power_flow`) |
| A PowSyBl network or a CIM / CGMES file converted the same way, among them the CGMES MicroGrid test configurations (about 1e-12 pu) | [test_powsybl.py](../python/tests/test_powsybl.py) |
| The short-circuit data of CGMES (sequence impedances, star points) and phase-angle clocks of transformers, against hand calculations | [test_powsybl_short_circuit.py](../python/tests/test_powsybl_short_circuit.py), [test_powsybl_clocks.py](../python/tests/test_powsybl_clocks.py) |
| Generators as sources, synchronous machines or converters, starting from the power flow and staying there | [test_machines.py](../python/tests/test_machines.py), [test_converters.py](../python/tests/test_converters.py) |
| Schedules from an optimal power flow run as time slices with disturbances, in parallel with the same bits as in sequence | [test_pandapower.py](../python/tests/test_pandapower.py) (`test_time_slices_in_parallel_and_in_sequence_are_the_same`, `test_an_ac_opf_schedule_reproduces_the_opf`) |
| Transitions from one time of a schedule to the next, or through several in one run, that end at the power flow of the next time | [test_transition.py](../python/tests/test_transition.py), [test_transition_chain.py](../python/tests/test_transition_chain.py); [transition_three_times.json](../examples/transition_three_times.json) |

### Grid-connection tests

| Capability | Checked by |
|---|---|
| A grid equivalent from a short-circuit ratio and X/R (to 1e-12 of the hand calculation), with voltage steps, phase jumps, frequency steps and ramps and faults; the device attached starts from its operating point | [test_gridtest.py](../python/tests/test_gridtest.py) |
| Response metrics: symmetrical components, rise and settling times, overshoot, temporary overvoltages, voltage-time envelopes, harmonics, differences of waveforms | [test_metrics.py](../python/tests/test_metrics.py) |
| Frequency after a disturbance: nadir (or zenith) and its time, RoCoF over a window, quasi-steady value, settling time; the RoCoF of an exponential fall within 1e-9 of its closed form, the nadir of a second-order response within 1e-10, the initial RoCoF of a machine after a load step within 1.8 % of ΔP·f0/(2H) | [test_metrics.py](../python/tests/test_metrics.py); [machine_avr_governor.json](../examples/machine_avr_governor.json) |
| Pole slips of a grid-forming converter against a reference angle chosen by the user (a `pll` or the source of the grid), from the result columns and as a criterion of requirement files (`pole_slips`, and the RoCoF as `rocof`): synthetic slips at their times within 1e-12 s; after the long faults behind SCR 1.2 the count equals another count from the same columns (0 to 10 slips in 17 runs); no warning of the core | [test_pole_slips.py](../python/tests/test_pole_slips.py) |
| Requirement files: a set of cases run as one batch and judged by criteria whose limits cite their source; 18 cases of the example give the same table with 1 and 8 jobs | [test_requirements.py](../python/tests/test_requirements.py); [grid_test/requirements.json](../examples/grid_test/requirements.json) |
| Impedances of a device with its controls over frequency, from small perturbations in the time domain (Python, `openkeito.impedance`; dq matrices from two independent runs per frequency, positive- and negative-sequence impedances, several frequencies per run, runs in parallel): a passive R-L ∥ C within 6.6e-4 of the frequency scan from 10 Hz to 2 kHz at 10 µs; the grid-following converter within 3.5e-4 and 0.010° of its linearized model (phase-locked loop, current control, one step of delay) from 10 Hz to 1 kHz at 10 µs (0.91 % and 0.077° at 50 µs), the grid-forming converter (droop) within 9.6e-4; half the amplitude within 9.8e-4 (1.4e-4 without Z1 from 45 to 55 Hz); a run without perturbation is taken off the others, so that what the steady state has at a measured frequency (harmonics, unbalance) is not taken for a response, and the two halves of the window are compared to say whether the runs had settled. The generalized Nyquist criterion on the measured admittance and the grid equivalent puts the critical short-circuit ratio of a converter with a phase-locked loop of 80 Hz at 1.626, and runs between 1.625 and 1.627; as an impedance disturbance (measured behind a short-circuit ratio of max(10, the largest ratio)) and the metrics `nyquist_encirclements` and `nyquist_margin` of requirement files | [test_impedance.py](../python/tests/test_impedance.py); [grid_test/impedance_requirements.json](../examples/grid_test/impedance_requirements.json) |

### Ways in

| Capability | Checked by |
|---|---|
| The command: `validate`, `run`, `scan`, `batch`, `topology`, `schema` and `components`, with results checked against analytic solutions | [cli.rs](../crates/openkeito-cli/tests/cli.rs), [topology.rs (cli)](../crates/openkeito-cli/tests/topology.rs) |
| Diagnostics with a code, the place in the model and a hint: unknown and misspelled fields, a number without its exponent letter, all errors of a model reported together | [load.rs](../crates/openkeito-model/tests/load.rs) (`unknown_and_misspelled_fields_are_errors`, `a_number_without_exponent_letter_is_an_error_with_a_fix`, `all_errors_are_reported_together`) |
| A failed run keeps its summary, its cause and the rows and events before the failure | [cli.rs](../crates/openkeito-cli/tests/cli.rs) (`a_failed_run_keeps_a_summary_with_the_cause`, `a_failed_run_reports_the_events_before_the_failure`) |
| The Python package runs the same core in process, with the files and documents of the command | [test_native.py](../python/tests/test_native.py), [test_topology.py](../python/tests/test_topology.py) |
| The MCP server: every tool driven through the protocol; paths outside its root folder refused, also through `..`, links and junctions | [test_mcp.py](../python/tests/test_mcp.py), [test_mcp_root.py](../python/tests/test_mcp_root.py), [test_mcp_transitions.py](../python/tests/test_mcp_transitions.py) |
| The WebAssembly module gives the results of the command: the same bytes for every example that calls no elementary function; for the others, at most 3.6e-9 of a column's largest value in the measured result files, an interrupted current in `events.csv` relative to the largest current of the run (the test allows 1e-6) | [compare.mjs](../crates/openkeito-wasm/tests/compare.mjs); [the measured differences](../crates/openkeito-wasm/README.md#where-the-results-are-the-same-and-where-not) |
| The browser page: a diagram for every example and every catalog type, editing of models, batch results, diagram layouts | [web/tests/](../web/tests) (`diagram.test.mjs`, `diagram_edit.test.mjs`, `batch_view.test.mjs`, `layout_sidecar.test.mjs`) |
| Diagram layouts generated from bus coordinates or pandapower geodata | [test_layout_sidecar.py](../python/tests/test_layout_sidecar.py) |

### Results that do not change

| Capability | Checked by |
|---|---|
| A batch run in parallel gives the same bits as in sequence | [cli.rs](../crates/openkeito-cli/tests/cli.rs) (`parallel_and_sequential_batches_give_the_same_bits`), [test_native.py](../python/tests/test_native.py) |
| Transitions in parallel and in sequence agree bit for bit | [test_transition.py](../python/tests/test_transition.py) (`test_parallel_and_sequential_runs_agree_bit_for_bit`) |
| The default of `switching` follows the format version (`grid` up to `"0.9"`, `interpolated` from `"0.10"`), and leaving it out gives the same rows and events, bit for bit, as writing the default | [switching.rs](../crates/openkeito-core/tests/switching.rs) (`from_format_0_10_on_the_instants_are_interpolated_by_default`) |

Besides these tests, when a change could move the results of the examples, their result
files are compared with those of the version before, byte for byte; the outcomes are
recorded in the [CHANGELOG](../CHANGELOG.md) and, with the run times,
in [performance.md](performance.md#changes-that-must-not-slow-down-other-models).

## What it cannot do yet

These are known and open. Where there is a way around them today, the second column says
so.

| Not yet | Today |
|---|---|
| Frequency-dependent lines in the phase domain (one transformation per frequency), and cables | Modes of one constant transformation (`frequency_dependent_line`), whose error the fit records (`transform_error`) |
| A grid-forming converter that adapts the reduction of its frequency gain during a fault (for example to the voltage, as Qoria et al. 2020b propose) | The gain is always scaled by the share of the current (no field sets it) |
| Ride-through functions of the grid-following converter given by signals (priority and current limit from a signal, freezing its phase-locked loop) | Constant priority and current limit |
| A two-level three-phase bridge as one component | Built from six controlled switches and six diodes, with the gate logic as blocks |
| Switching models of converters beside the averaged one, as ready-made components | Built from switches, diodes and blocks, as in the PWM inverter test |
| Control DLLs on Linux and macOS (shared libraries), DLLs whose sample time is not a multiple of the time step, and `Model_Iterate` | Windows x64, a sample time of an integer number of steps |
| Solving the time steps with switching actions, and the steps divided at switching instants, part by part in parallel | Those steps are solved for the whole circuit in sequence; the other steps of a divided network run in parallel |
| Dividing a network where it has no travelling-wave line (an artificial line of one step's travel time at chosen places) | Division only at travelling-wave lines whose travel time is at least one step |
| A breaker that a control signal opens and that interrupts at a current zero | Switches with fixed times, or a controlled switch that opens at once |
| Synchronized closing of a breaker, each phase at a zero of its voltage | Switches with fixed closing times; a fault phase or contact opens at its current zero |
| Tables of two inputs (bilinear interpolation) as a control block | Tables of one input (`piecewise_linear`), or an `expression` |
| Loads that depend on the voltage (ZIP, exponential), or whose values a signal changes | Loads of constant impedance; controlled current sources |
| Standard governors, exciters and stabilizers (IEEE types) built as ready-made functions | Typical excitation systems, governors and stabilizers on machines in transitions; others built from blocks |
| An example of a large computing load with pulsed power that trips together in a voltage dip | Can be built from controlled current sources and blocks; no example |
| The dc operating point in the steady-state initialization (dc sources that are not zero, nonlinear resistors and capacitors on a dc circuit) | Leave the dc part out of the initialization and give its initial values |
| Hysteresis and remanence in transformer saturation; a three-limb core (the three-phase transformer is a bank of three single-phase units); saturation of machines | — |
| A gap whose sparkover depends on the steepness of the voltage (a voltage–time characteristic) or that sparks over after a delay | The gap of `nonlinear_resistor` sparks over at once at one voltage |
| A gap that goes out below a least arc current | The gap clears only where its voltage changes sign; a voltage that decays to zero without crossing it keeps the gap conducting |
| Dependent sources with gains that are not constant, or three-phase | Constant gains, single-phase |
| A variable time step | The step is fixed |
| Controls that act on the circuit within the time step (controlled sources follow their signal one step late) | Dependent sources act within the step |
| With 2S-DIRK, second order for the current of a capacitor directly across a voltage source | First order there; the trapezoidal rule |
| Requirement-file criteria on a bus when one period is not a whole number of steps | Those criteria report that they cannot be evaluated; choose a step that divides the period |
| Coupling with a phasor-domain (RMS) simulation for long transitions of large networks | EMT runs of the whole transition |
| Returning what an EMT run finds (overvoltages, current limits) to the optimization that made the schedule | — |
| Packages on crates.io and PyPI, and a hosted browser page | Built from source; the page is built and opened locally |

## Examples

| Model in `examples/` | Shows |
|---|---|
| `rlc.json` | series RLC step response: the smallest model |
| `rl_breaker.json` | a breaker that interrupts at a current zero |
| `dependent_sources.json` | an inverting amplifier whose operational amplifier is a `vcvs` of gain 1e5 |
| `ideal_transformer_vcvs_cccs.json` | an ideal transformer built from a `vcvs` and a `cccs`, feeding a diode bridge |
| `three_phase_fault.json` | 66 kV source, pi line, YNd11 transformer and a ground fault, started from the steady state; has a `frequency_scan` |
| `line_energization.json` | a source switched onto an open 100 km line with travelling waves; has a `frequency_scan` |
| `line_areas.json` | three areas joined by two travelling-wave lines, solved part by part |
| `ground_wire_line.json` | a line of three phases and an overhead ground wire (four conductors) whose matrices come from `openkeito.line_constants`, switched on at an open end |
| `frequency_dependent_line.json` | a steep front on a frequency-dependent line fitted by `openkeito.line_constants.fit_line`, next to the same line with constant parameters at 50 Hz |
| `synchronous_machine.json` | a machine against an infinite bus: terminal fault and swing |
| `machine_avr_governor.json` | an islanded generator with excitation system and governor, and a load step |
| `transition_three_times.json` | a generator, a load and a grid followed through three times of a schedule |
| `converter.json`, `converter_voltage_support.json` | the grid-following converter: a step of its power; its current limit during a fault |
| `grid_forming.json` | the grid-forming converter (a virtual synchronous machine) behind a grid of short-circuit ratio 1.2: a step of its power and a fault at its current limit |
| `grid_forming_lc.json` | the same converter with an LC filter and the control of its capacitor voltage, its machine damped against a phase-locked loop and its current limited by a virtual impedance |
| `wecc_ibr.json` | generic inverter-based resource controls (REPCA1 / REECA1 / REGCA1) with steady start and fault ride-through |
| `held_injection.json` | a controlled three-phase current source that starts in the steady state |
| `buck.json`, `buck_pi.json`, `buck_interpolated.json` | a 10 kHz buck converter: open loop, with PI voltage control, and with switching instants within the step |
| `rectifier.json` | diode bridge with capacitor input |
| `thyristor_rectifier.json` | six-pulse thyristor rectifier fired at 30°, with commutation overlap |
| `grid_test/requirements.json` (with `grid_test/converter_device.json`) | a requirement file: the converter behind grids of short-circuit ratio 10 to 1.2 with a fault, a phase jump and a voltage step, 18 cases judged by criteria (example limits, not those of a grid code) |
| `grid_test/grid_forming_requirements.json` (with `grid_test/grid_forming_device.json`) | the same 18 cases for the grid-forming converter, with its current limit as a criterion |
| `grid_test/impedance_requirements.json` (with `grid_test/converter_fast_pll_device.json`) | the converter with its phase-locked loop at 80 Hz behind grids of short-circuit ratio 3 to 1.5, judged by its measured impedance (generalized Nyquist criterion) and by runs: both find it stable at 1.7 and above and oscillating at 1.6 and below |
| `arrester.json`, `saturable_reactor.json`, `transformer_inrush.json` | nonlinear elements: a surge arrester, a saturable reactor with a diode, the inrush current of a transformer |
| `gapped_arrester.json` | an arrester with a series gap at the end of a line: a surge sparks it over, and the follow current of the 50 Hz system clears at its zero |
| `skin_effect_ladder.json` | the skin effect of a conductor as an RL ladder from `openkeito.ladder`, next to its dc resistance: a ring decays seven times faster |
| `control_blocks.json`, `current_control.json`, `pll.json` | control blocks: a set point shaped by blocks, PI control of a current, a phase-locked loop |
| `expression_control.json` | mathematical expressions driving a controlled current source |
| `expression_logic.json` | a gate written with comparison and logical operators, switching a chopper |
