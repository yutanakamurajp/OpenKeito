# Tutorial 0: install and the first run

You will build OpenKeito, run the smallest example from the command line and from Python,
read the summary of the run and plot a waveform. About 15 minutes after the build; the run
itself takes a few milliseconds.

## Install

OpenKeito is built from source; you need a [Rust toolchain](https://rustup.rs) (1.85 or
later) and Python 3.10 or later:

```sh
git clone https://github.com/yutanakamurajp/OpenKeito.git
cd OpenKeito
python -m venv .venv                       # a virtual environment
source .venv/bin/activate                  # Windows (PowerShell): .venv\Scripts\Activate.ps1
cargo build --release                      # the command: target/release/openkeito
python -m pip install ".[paper]"           # the Python package with matplotlib
```

pip builds the native module of the package with Rust too, so the install fails without
the Rust toolchain.

Each build takes about a minute on a desktop computer. `.[paper]` adds matplotlib, which the
scripts of these tutorials use for their figures; `python -m pip install .` alone installs
only the package and numpy.

Check that the command is the one you built: `target/release/openkeito --version` prints
the `version` of `Cargo.toml` (an older build stays in `target/release` until you run
`cargo build --release` again). Below, `openkeito` stands for `target/release/openkeito`
(`target\release\openkeito.exe` on Windows).

## The model

`examples/rlc.json` applies 1 V at t = 0 to a resistor of 10 Ω, an inductor of 10 mH and a
capacitor of 1 µF in series:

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

(The file also has a `name` and a `description`.) Every field carries its unit in its name;
`openkeito components` lists the components with their fields and `openkeito schema` prints
the whole format. A node is a name; `gnd` is the reference.

## Validate, then run

```sh
openkeito validate examples/rlc.json
openkeito run examples/rlc.json --out runs/rlc-001
```

`validate` prints `"valid": true` with empty `errors` and `warnings`. Fix every error and
read every warning before you run: each diagnostic has a code, the path of the field and a
`hint` that says what to change.

`run` writes three files into a new directory (use a new one for every run):

| File | Holds |
|---|---|
| `result.csv` | the column `time_s` and one column per output: here `V(n3)` and `I(L1)`, 10001 rows |
| `events.csv` | every switching action (none here) |
| `summary.json` | the status, the warnings, the events and statistics of every column |

## Read the summary before the CSV

A run is good when `summary.json` has `"status": "completed"`; the exit code 0 alone is not
enough. Then read `warnings` and `events`: here both are empty. `result.statistics` gives
the first look at each column without opening the CSV: `V(n3)` has the maximum 1.8545 V.

The column names say what they are: `V(<node>)` a node voltage in V, `I(<component>)` the
current of a component in A (from its first node to its second), `S(<signal>)` a control
signal in the unit of that signal. `result.columns` in the summary lists each column with
its unit (empty for a signal: the page of its component gives it).

## Plot it in Python

`openkeito.run` runs the same solver in process and returns the columns as numpy arrays:

```python
import openkeito
import matplotlib.pyplot as plt

r = openkeito.run("examples/rlc.json")          # a path, a dict or JSON text
print(r.status, r.warnings)                     # completed []
plt.plot(r.time * 1e3, r["V(n3)"])
plt.xlabel("Time $t$ (ms)")
plt.ylabel("Capacitor voltage $v_C$ (V)")
plt.show()
```

With `out="runs/rlc-002"` it also writes the three files. A model that does not validate
raises `openkeito.OpenKeitoError` with the diagnostics.

![Capacitor voltage of the series RLC and its closed form](figures/t0_rlc.png)

*Figure 0.1. The capacitor voltage and the closed form of the underdamped circuit,
1 − e^(−αt)(cos ω_d t + (α/ω_d) sin ω_d t) with α = R/(2L) = 500 s⁻¹ and
ω_d = √(1/(LC) − α²). The peak is 1.8545 V at 0.315 ms; the run stays within 3.0e-5 V of
the closed form ([00_first_run.py](00_first_run.py)).*

## Checks before you trust a result

| Check | Where |
|---|---|
| `status` is `"completed"` | `summary.json` |
| every warning is understood (none here) | `summary.json` `warnings` |
| the time step resolves the fastest change (here 1 µs against a period of 0.63 ms) | `simulation.time_step_s` |
| a number you can check by hand agrees (here the peak) | Python |

## Next

[Tutorial 1](01-electrolyzer.md) runs an electrolyzer behind a rectifier on a grid. For the
format in full, see [model.md](../model.md); for the Python package,
[python.md](../python.md).
