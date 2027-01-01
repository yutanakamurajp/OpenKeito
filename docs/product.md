# What OpenKeito is for

This page states the direction of OpenKeito. [capabilities.md](capabilities.md) lists what
it can do today, with the test or example that shows each, and what it cannot do yet.

## What it is for

OpenKeito is a tool for power systems, not only for electromagnetic transients (EMT). The
aim is to work from planned values to instantaneous values without a break: power flow,
optimal power flow (OPF) and reactive power control that looks at the voltages, RMS
simulation, and EMT simulation. EMT simulation is the part that exists today; the next
section says what is connected to it.

## Who it is for

- People who plan and analyze power systems.
- AI agents that work for them. They use the same models and the same solver, through the
  command, the Python package or the [MCP server](mcp.md).

## Status

What works today:

- Simulation of instantaneous values (EMT).
- Starting a run from a power flow of pandapower, PowSyBl or OpenDSS.
- Running the results of pandapower's OPF as time slices, and as transitions from one time
  to the next. With the AC OPF, they include voltage set points and, for controllable static
  generators, storage and loads, reactive power. pandapower solves the OPF, not OpenKeito
  ([Schedules and time slices](python.md#schedules-and-time-slices)).

What does not exist yet:

- RMS simulation, alone or coupled with EMT.
- Returning what an EMT run finds, such as overvoltages, to the OPF or to an optimization
  of reactive power. Today the path goes one way, from the plan to the EMT run.

These two are part of the aim. They have no date.

## What it will not do

OpenKeito does not promise these for now:

- **Hard real time.** There is no guarantee that a step ends within a given time
  ([performance.md](performance.md#what-hard-real-time-hil-simulation-requires)).
- **An optimizer of its own.** Power flow of planning models, OPF and the optimization of
  reactive power are left to existing open-source tools.
- **Formats of proprietary simulators.** The model format is OpenKeito's own
  ([clean-room.md](clean-room.md)).
- **Fixed formats and APIs before 1.0.** They can change between minor versions; the
  [CHANGELOG](../CHANGELOG.md) (in Japanese) lists the changes.

## How we decide

- Design decisions, with their reasons, are recorded in [adr/](adr/README.md), which begins
  with the design principles.
- [clean-room.md](clean-room.md) says which sources the code may come from.
