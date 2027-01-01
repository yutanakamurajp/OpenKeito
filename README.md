# OpenKeito

[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.24523022.svg)](https://doi.org/10.5281/zenodo.24523022)

OpenKeito (Keito, 系統 = "power system" in Japanese) is an open-source electromagnetic
transient (EMT) simulator for power systems. It computes the instantaneous voltages and
currents of networks with lines, transformers, machines, power electronics and their
controls; it starts from the power flow of a planning model; and it is driven the same way
by people and by AI agents: a model is one JSON document, a run writes a CSV and a JSON
summary, and no GUI is needed. Built around EMT simulation, it aims to be a tool
for power systems that works from planned values to instantaneous values
([docs/product.md](docs/product.md)).

Status: before 1.0. The model format and the APIs can still change between minor versions;
[CHANGELOG.md](CHANGELOG.md) (in Japanese) lists the changes.
[docs/capabilities.md](docs/capabilities.md) says what OpenKeito can do, with the test or the
example that shows each, and what it cannot do yet.

## Features

- **Open source, from published literature.** MIT OR Apache-2.0. Every method is written
  from papers and textbooks, which [docs/numerical-method.md](docs/numerical-method.md)
  cites; [docs/clean-room.md](docs/clean-room.md) gives the rules.
- **One model, five ways in.** The same JSON model and the same solver behind a command
  (`openkeito`), a Python package, an MCP server for AI agents, a WebAssembly module and a
  browser page. The module gives the command's results bit for bit where no elementary
  function is called, and results that differ only from the last digits on where one is
  (the test allows 1e-6).
- **It starts where the planning tools stop.** A network of pandapower or of PowSyBl
  (CIM / CGMES) converts into a model whose steady state is the power flow (bus voltages
  to about 1e-10 pu), so a run starts without a start-up transient. Schedules of an
  optimal power flow run as time slices in parallel, and as transitions from one time to
  the next.
- **Checked against closed-form solutions.** Every component is tested against a closed
  form, a hand calculation, a textbook case or the same equations integrated separately,
  and each test says where its tolerance comes from. Runs in parallel give the same bits
  as runs in sequence. When a change could move the results of the examples, they are
  compared with those of the version before, byte for byte, and the outcome is recorded.
- **Made for AI agents.** A published JSON Schema and a catalog of every component, units
  in the field names, diagnostics with a code, the place in the model and a hint that says
  what to change, a summary of every run, and an MCP server that reads and writes only
  under one folder by default. [AGENTS.md](AGENTS.md) is the guide for agents.
- **Power electronics at large steps.** Switching instants are placed within the time
  step, so a converter keeps second-order accuracy across its switching; diodes,
  controlled switches and thyristors, PWM from carriers, dependent sources solved within
  the step.
- **Control code from DLLs.** A control DLL with the public IEEE/CIGRE DLL interface
  (CIGRE TB 958) runs as a control block at its own sample time, in a build with the
  feature `dll` on Windows x64; the circuit around it is built from the components.
- **Grid-connection tests.** A device behind a grid equivalent of a given short-circuit
  ratio, disturbances (faults, phase jumps, voltage and frequency steps), response metrics,
  and requirement files that run a set of cases as one batch and judge each by criteria
  whose limits name their source. The impedance of a converter with its controls, measured
  by small perturbations in the time domain, and the stability it predicts on a grid.

## Getting started

OpenKeito is built from source; it is not on crates.io or PyPI yet. It runs on Windows,
with CI on Windows, macOS and Linux, and the browser page is checked in Chromium and
Firefox. You need a [Rust toolchain](https://rustup.rs) (1.85 or later) and, for the Python
package, Python 3.10 or later.

```sh
git clone https://github.com/yutanakamurajp/OpenKeito.git
cd OpenKeito
cargo build --release                  # the command: target/release/openkeito
python -m pip install .                # the Python package (optional)
```

The releases after 0.30.0 also carry the command built for Linux, Windows and macOS, with
SHA-256 sums, SBOMs and attestations of where each file was built from;
[docs/releases.md](docs/releases.md) says how to check them.

Validate a model, then run it into a new directory:

```sh
./target/release/openkeito validate examples/rlc.json
./target/release/openkeito run examples/rlc.json --out results/rlc-001
```

`run` writes `result.csv`, `events.csv` (every switching action) and `summary.json`. A run
is good when the summary's `status` is `"completed"`; then read its `warnings` and `events`
before the CSV. Exit codes: 0 success, 1 the simulation failed, 2 the model or the request
is invalid. For runs of millions of rows, `--result-format binary` writes `result.okbin` instead
of `result.csv` (about twice as small, much faster to write and to read;
[format](docs/model.md#binary-result-files), `openkeito.load_result` in Python). The
[tutorials](docs/tutorial/README.md) go on from here step by step
(`python -m pip install ".[paper]"` adds matplotlib for their figures).

| Command | Does |
|---|---|
| `openkeito validate <file>` | checks a model, a schedule or a batch file: `valid`, `errors`, `warnings` |
| `openkeito run <model> --out <dir>` | runs a model: the result files and the summary |
| `openkeito scan <model> --out <dir>` | impedances over frequency |
| `openkeito batch <batch.json> --out <dir>` | the cases of a batch file in parallel |
| `openkeito topology <model>` | the connections of a model as JSON |
| `openkeito schema`, `openkeito components` | the JSON Schema, and every component and control block with units and an example |

The model `examples/rlc.json` (without its `name` and `description`), a series RLC
circuit switched onto 1 V:

```json
{
  "format": "openkeito-model",
  "version": "0.1",
  "simulation": {"time_step_s": 1e-6, "end_time_s": 0.01, "method": "2s-dirk"},
  "components": [
    {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
    {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 10.0},
    {"type": "inductor", "name": "L1", "nodes": ["n2", "n3"], "inductance_h": 0.01},
    {"type": "capacitor", "name": "C1", "nodes": ["n3", "gnd"], "capacitance_f": 1e-6}
  ],
  "outputs": [
    {"type": "node_voltage", "node": "n3"},
    {"type": "branch_current", "component": "L1"}
  ]
}
```

`openkeito schema` and `openkeito components` are the reference for field names, and
[docs/model.md](docs/model.md) has the conventions; the current format version is `"0.24"`,
and models of older versions are read as before. `examples/` holds 51 examples, from this
circuit to faults, travelling-wave lines (also of N conductors and frequency-dependent), surge
arresters (also with a series gap), the skin effect as an RL ladder, synchronous and induction machines, grid-following and grid-forming
converters (also riding through faults), rectifiers, a PWM inverter with a two-level bridge, breakers with a relay
and with synchronous closing, an electrolyzer stack behind a rectifier (and a PEM stack with its heat balance), loads of constant power (also a data center that leaves the
grid at a voltage dip), lightning waveforms, and two sets of
grid-connection tests; [docs/capabilities.md](docs/capabilities.md#examples) lists them.

From Python, starting from a power flow:

```python
import openkeito
import pandapower.networks as pn
from openkeito.pandapower import from_pandapower

conv = from_pandapower(pn.case39(), end_time_s=0.2)   # runs pandapower's power flow first
result = openkeito.run(conv.model)                    # starts from that power flow
conv.compare(result)["max_abs_dv_pu"]                 # about 1e-10
```

(`python -m pip install ".[pandapower,powsybl]"` installs the converters.) For an AI agent,
install the MCP server with `python -m pip install ".[mcp]"` and register it, for example
`claude mcp add openkeito -- openkeito-mcp --root <folder>`.

The browser page runs the examples, draws the circuit and control diagrams, edits and
validates a model as you type, and plots waveforms; nothing is sent to a server. It is not
hosted yet: [web/README.md](web/README.md) says how to build and open it locally.

## Documentation

| Document | Content |
|---|---|
| [docs/tutorial/](docs/tutorial/README.md) | tutorials: the first run, an electrolyzer behind a rectifier, then a 10 MW plant with alkaline and PEM stacks, then a PEM stack that heats itself under a heat balance of control blocks, each with a script and figures |
| [docs/product.md](docs/product.md) | what OpenKeito is for, who it is for, and what it does not promise |
| [docs/capabilities.md](docs/capabilities.md) | what OpenKeito can do, with the test or example for each, and what it cannot do yet |
| [docs/model.md](docs/model.md) | the model format: conventions, settings, components, results, batch files, diagnostics |
| [docs/python.md](docs/python.md) | the Python package: runs, conversion from pandapower and PowSyBl, schedules, transitions, grid-connection tests, impedance by perturbation |
| [docs/mcp.md](docs/mcp.md) | the MCP server: tools and the root folder |
| [docs/numerical-method.md](docs/numerical-method.md) | the methods, their references and how each is verified |
| [docs/performance.md](docs/performance.md) | measured run times |
| [docs/benchmarks.md](docs/benchmarks.md) | the representative models: the work of the solver checked in CI, and the report of their run times |
| [web/README.md](web/README.md), [crates/openkeito-wasm/README.md](crates/openkeito-wasm/README.md) | the browser page and the WebAssembly module |
| [paper/README.md](paper/README.md) | scripts that reproduce figures and tables from the tests' cases (in Japanese) |

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) has the checks to run, the
rules for commits and the clean-room policy that every contribution must follow. Report
security problems as [SECURITY.md](SECURITY.md) says, not in a public issue.

## Citing

If you use OpenKeito in work that you publish, cite it by its DOI,
[10.5281/zenodo.24523022](https://doi.org/10.5281/zenodo.24523022), as
[CITATION.cff](CITATION.cff) says (GitHub shows it under "Cite this repository").

## License

Copyright (c) 2026 Yuta Nakamura. Licensed under either of
[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at your option.
