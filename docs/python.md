# Python package

The package `openkeito` runs the same core as the command in process (Python 3.10 or
later), converts networks of pandapower and PowSyBl and OpenDSS circuits into models that
start from their power flow, and runs schedules as time slices and transitions. This page describes:

- [the run API](#running-models);
- conversion [from pandapower](#from-a-power-flow-pandapower) and
  [from PowSyBl and CGMES](#from-a-load-flow-powsybl-cgmes), with
  [short-circuit data](#short-circuit-data) and [phase-angle clocks](#phase-angle-clocks),
  and [from OpenDSS](#from-a-power-flow-opendss) for distribution feeders;
- [schedules and time slices](#schedules-and-time-slices);
- [transitions](#transitions) from one time of a schedule to the next;
- [grid-connection tests](#grid-connection-tests): a grid equivalent from a short-circuit
  ratio, disturbances of its voltage and a device attached to it, [response
  metrics](#response-metrics), and [requirement files](#requirement-files) that run and judge
  a set of such tests;
- [diagram layout sidecars](#diagram-layout-sidecars) from bus coordinates or pandapower geodata;
- [line constants](#line-constants) from the arrangement of the conductors of an overhead line;
- the fit of a [frequency-dependent line](#frequency-dependent-line);
- [RL ladders](#rl-ladders) of impedances that depend on the frequency, such as the skin
  effect of a conductor;
- the steady state of an [electrolyzer stack](#electrolyzer-stacks), its size for a power,
  the table that turns its power into a dc voltage and the coefficients of a PEM cell given
  in the Tafel form;
- the [operating point of a converter](#operating-points-of-converters) from the Thevenin
  equivalent of the network at its bus;
- the [controls of synchronous machines](#machine-controls): standard governors, excitation
  systems and a stabilizer as control blocks.

The MCP server that comes with the package has [a page of its own](mcp.md). The model
format is described in [model.md](model.md), the rules of the conversion and their checks
in [numerical-method.md](numerical-method.md#from-a-power-flow).

## Install

The package is not on PyPI. Build it from the repository; this needs a Rust toolchain
(1.85 or later), and pip builds the native module with maturin:

```sh
python -m pip install .                              # the package and numpy
python -m pip install ".[pandapower,powsybl,opendss,mcp]"    # with the converters and the MCP server
```

The extras are `pandapower`, `powsybl`, `opendss`, `pandas`, `mcp`, `paper` (for the figure scripts,
[paper/README.md](../paper/README.md)), and for development `test` and `lint`
([CONTRIBUTING.md](../CONTRIBUTING.md)). `maturin develop --release` in a virtual
environment builds the module in place instead.

## Running models

```python
import openkeito
result = openkeito.run("examples/rlc.json")     # a dict, JSON text or a path
result.status, result.time, result["V(n3)"]     # "completed", numpy arrays
result.summary["result"]["statistics"]          # the summary of `openkeito run`
openkeito.scan("examples/three_phase_fault.json")["Z1mag(b2)"]
batch = openkeito.run_batch({"a": model_a, "b": model_b}, jobs=8)
```

`run` and `scan` write the files of the command too when given `out` (`run(..., threads=N)`
overrides `simulation.threads`, as `openkeito run --threads N`; it takes a number, and
`"auto"` is written in the model; `thread_search="once"` or `"off"` measures the number of
threads that pays off once or not at all, as
[`--thread-search`](model.md#what-a-summaryjson-means); `"once"` is not recommended, as it can
keep a slow number to the end: use `threads=N, thread_search="off"` when the fast number is
known, otherwise the default). Invalid models and
failed runs raise `openkeito.OpenKeitoError`, whose `diagnostics` are the errors of the
summary (code, path, message, hint); the warnings found beside them are in its `warnings`,
and `summary` is the whole document. With `check=False`, `run` and `scan` return the failed
result instead (`result.status`, `result.summary["errors"]`, `result.warnings`). A model
given as a path that cannot be read or is not UTF-8 text is E300, as for the command:
`run` and `scan` raise `OpenKeitoError` (with `check=False`, a failed result with code 2),
and `validate` and `topology` return a document with `valid` false. `validate`, `schema`
and `components` return the documents of the command, and so does `topology`:

```python
t = openkeito.topology("examples/three_phase_fault.json")    # a dict, JSON text or a path
[b["name"] for b in t["buses"]]                               # ["src", "b2", "b3"]
[c["name"] for c in t["components"] if any(x.get("bus") == "b2" for x in c["terminals"])]
[(d["code"], d["components"], d["nodes"]) for d in t["diagnostics"]]    # where the errors are
```

`topology` does not raise for a model that is not valid: the document has `valid`, `errors`
and `warnings`, and the connections of every model that can be read
([model.md](model.md#topology)). The names of the cases of `run_batch` are directory names, as in a batch file;
names that are not, an `out` that already holds a batch result (without `force=True`), a
model file that cannot be read (E300, its path after the case name), or
threads that the system refuses to start (E302; `jobs=1` starts none) raise
`OpenKeitoError` before anything runs.

`run(..., output_thread=True)` lets a thread of its own write the rows and `events.csv`, and
keep the rows, for runs whose steps must all be short. It needs a free processor beside those of
the solver; with `result_format="binary"` a gain could be measured only where a circuit switches
often
([`--output-thread`](model.md#writing-the-rows-on-a-thread-of-their-own)). A `controller` is
still called on the thread that called `run`.

### Binary results and `load_result`

`run`, `scan` and `run_batch` take `result_format="csv"` (the default) or `"binary"`: with
`out`, the rows go into `result.okbin` (`scan.okbin`) instead of `result.csv`
([layout](model.md#binary-result-files); 8 bytes a value, the same bits as the run in memory).
Another value raises `ValueError` before anything runs. `run` and `scan` also take
`keep_rows=True`; `keep_rows=False` does not keep the rows in memory either (the Result has the
summary only: `time` and the columns are empty), for a run of millions of rows that is read back
from the file:

```python
openkeito.run("examples/buck.json", "out/buck", result_format="binary", keep_rows=False)
with openkeito.load_result("out/buck", mmap=True) as result:   # no copy of the file
    result.time, result["V(out)"]                              # numpy views of the file
    frame = result.to_pandas(copy=False)                       # a DataFrame over the same memory
```

A long run needs both, `out` and `keep_rows=False`, for a memory that does not grow with its
length. Without `out` the summary holds every switching event (`all_events`), about 0.9 KB of
memory for each while the run returns; with `out` they go to `events.csv` during the run. With
`keep_rows=True` the rows stay in memory also when they are written into `out`.

`openkeito.load_result(path, *, mmap=False, allow_partial=False)` reads a run or a scan back as a
`Result`: from the output directory (`summary.json` and whichever of `result.okbin`,
`result.csv`, `scan.okbin`, `scan.csv` is there), or from one file (`.okbin`, or any file that
starts with the magic bytes of the format, or CSV). A directory gives the summary (`status` also
of a run that failed: check `result.ok`, or `raise_for_status()`); a file alone has the status
`"unknown"`. CSV files are read as text (an empty cell is NaN).

- `mmap=False` (the default) reads the file into one array and closes it. The columns are views of
  that array (strided, not contiguous).
- `mmap=True` (binary files only) maps the file: the arrays are read-only views of it and nothing
  is copied. Use it as `with openkeito.load_result(path, mmap=True) as result:` or call
  `result.close()`: both drop the result's arrays, and the file is unmapped once no array taken
  from it is alive. On Windows a file that is mapped cannot be removed or overwritten (not even by
  `--force`), which is why the default is `False`. `close()` does nothing to a result in memory.
- A binary file that ends inside a row, or a directory whose `summary.json` says another number of
  rows than the file holds, raises `ValueError` that says so; `allow_partial=True` reads the whole
  rows that are there (`summary["result"]["truncated_bytes"]` is the number of bytes dropped).
  A file with a wrong magic, an unknown version or flags, or a header that does not match its
  columns is always refused. A run that failed (`E200`) leaves a whole file.
- `metrics.read_result(path)` reads `result.okbin` too (a file, or the directory of a run that
  has no `result.csv`) and returns the same `dict` of arrays.

`Result.to_pandas()` still gives a DataFrame of its own; `to_pandas(copy=False)` shares the
values of the result (writing into it writes into the result; for a mapped result the DataFrame
is read-only and keeps the file mapped for as long as it is referenced, also after
`close()`).

Copies from the file to the arrays (measured: [performance.md](performance.md#binary-result-files-issue-25)):

| Path | `result.time`, `result[column]` | `to_pandas(copy=False)` | `to_pandas()` |
|---|---|---|---|
| `load_result(dir, mmap=True)` | 0 (views of the mapped file) | 0 (the values are the same memory) | 1 |
| `load_result(dir)` (`mmap=False`) | 1 (the read into memory); every column is a view of it | 1 (none more) | 2 |
| `run(model)`, `out=None` | `time`: 0 (moved from Rust); `values`: 1 (a `(columns, rows)` array, every column a view of it) | 1 (none more) | 2 |
| `metrics.read_result(csv)`, `load_result(csv dir)` | text parsed into Python floats and an array: many | | |

The index of the DataFrame (the time) may be a copy of the axis when pandas does not take the
strided column as it is: the columns are what is shared.

### Controller callbacks

`openkeito.run` accepts an optional Python callback `controller(t, state)` for closed-loop or
learned controllers evaluated at `t = 0` and every `control_interval_steps` steps (default `1`),
or every `control_period_s` seconds (which must be a positive integer multiple of
`simulation.time_step_s`, within `1e-6` relative tolerance):

```python
def p_controller(t, state):
    return {"u": 3.5 * (10.0 - state["v_c"])}

result = openkeito.run(model, controller=p_controller, control_interval_steps=1)
result = openkeito.run(model, controller=p_controller, control_period_s=1e-3)
```

- `state` maps every control signal name and every output column name (`V(...)`, `I(...)`,
  `S(...)`, …) to its `float` value at time `t` after fresh measurements and upstream blocks
  have been evaluated.
- The callback returns a mapping `{signal_name: value}` (or `None` / `{}` to keep the
  current held values). Between updates, overridden signals hold their latest value with a
  zero-order hold; keys omitted in a subsequent update also keep their held values, and
  downstream control blocks see the overridden signal in the same grid-point evaluation.
- Misuse of `controller`, `control_period_s`, or `control_interval_steps` raises `ValueError`
  before running. Exceptions raised by the callback, unknown signal names, or non-finite
  values stop the simulation safely with diagnostic `E252` (`OpenKeitoError` when
  `check=True`, or `status == "failed"` with partial rows up to the failure kept when
  `check=False`).

### Control DLLs

A model with a [`dll` block](model.md#control-dlls) runs from Python as from the command,
in a package built with the feature `dll` on Windows x64:

```sh
maturin develop --release --features dll
```

The package built otherwise (`pip install .`, the default) refuses the block with E321. The
`path` of the block is relative to the folder of the model file when `run` or `validate` get
a path, and to the current directory for a dict or JSON text (`scan` does not evaluate the
controls and does not load the DLL). A run with a
controller callback evaluates the blocks of a grid point before and after the callback; the
DLL is called once when its inputs are the same both times
([numerical-method.md](numerical-method.md#control-dlls)). The MCP server never loads a
DLL, also in a package with the feature ([mcp.md](mcp.md)).

## From a power flow (pandapower)

```python
import pandapower.networks as pn
from openkeito.pandapower import from_pandapower
conv = from_pandapower(pn.case39(), end_time_s=0.2)   # runs pandapower's power flow first
result = openkeito.run(conv.model)
conv.compare(result)["max_abs_dv_pu"]                  # about 1e-10
```

The converter chooses the components so that the steady state of the EMT model is the
power flow, and the model starts from it (`"initialization": "steady_state"`):

| pandapower | OpenKeito |
|---|---|
| `ext_grid`, `gen` | `three_phase_source` behind its impedance Z, with E = V + Z·I and I = conj(S/3V) of the power flow. Z: short-circuit power (`s_sc_max_mva`, `rx_max`) or `xdss_pu`; otherwise 10 000 MVA with R/X 0.1, or 0.005 + j0.2 pu on the rating (a warning). With `generators="machine"`, every `gen` is a `synchronous_machine` at its power-flow output (see below) |
| `load`, `shunt` | `three_phase_load`: the constant impedance that takes the power-flow P and Q at the power-flow voltage (negative P: a current injection) |
| `sgen`, `storage` | `three_phase_current_source` with I = conj(S/3V); with `inverter_model="converter"` a `grid_following_converter` (the averaged inverter with its phase-locked loop, current control and current limit) whose references are the power-flow P and Q and whose operating point is the power-flow voltage, rated at `sn_mva` (missing: the apparent power / 0.9, a warning). `converter_parameters={"current_limit_pu": 1.2}` sets more of its fields |
| `line` | `pi_line` with one section (`parallel` circuits combined; no capacitance: `coupled_rl`). Without zero-sequence data R0 = 3 R1, X0 = 3 X1, C0 = 0.6 C1 (a warning). `g_us_per_km` is a resistance to ground at each end (`line<k>_g0`, `line<k>_g1`) |
| `trafo` | `three_phase_transformer`; the tap changes the rated voltage of its side where pandapower's power flow applies it (`tap_changer_type` Ratio or Symmetrical with `tap_side` hv or lv; otherwise it is left out, with a warning), `shift_degree` the clock number, `vector_group` the connections (YNyn for an even clock and Dyn for an odd one when missing). Ideal taps and `tap_step_degree` add to the phase shift, which must come to a multiple of 30°; `tap_dependency_table` is refused |
| `trafo3w` | per phase one single-phase `transformer` of three windings (format version 0.22; `trafo3w<k>_a`, `_b`, `_c`) whose `short_circuit` pairs are the table's `vk_*_percent` and `vkr_*_percent` (`vk_hv` hv–mv, `vk_mv` mv–lv, `vk_lv` hv–lv, each with `base_power_mva` the smaller of the two `sn_*_mva` / 3), at the rated voltages of the sides (a wye: `vn/√3`, a delta: `vn`) and `rated_power_mva` = `sn` of the loss side / 3. Details below |
| `switch` | closed bus-bus switches join the buses (with `z_ohm` > 0: a coupled RL as in pandapower); an open line or transformer switch leaves that end on a node of its own, as does an out-of-service bus at one end of a line (`line<k>_open`): the branch stays energized from its other end, as in the power flow. A branch without a closed end is left out. A transformer open at a delta or ungrounded-star winding is represented by its no-load power at the closed side (a warning) |

The bus with pandapower index k becomes `bk` (buses joined by a switch take the smallest
index) and row k of table t the component `tk`; `conv.mapping` lists both and `conv.bus(k)`
gives the name. `impedance`, `ward`, `xward`, `dcline`, `svc`, the DC and VSC
tables and similar ones, and asymmetric elements raise `ConversionError` with the list of
what to change. `conv.warnings` lists every assumption.

A `trafo3w` is converted as pandapower's power flow solves it (the star equivalent that
`_trafo_df_from_trafo3w` builds); the tests require the bus voltages and the powers of the three
sides to meet the power flow within 1e-8 pu and MVA (`example_multivoltage`, with its `impedance`
and `xward` out of service, and synthetic transformers with every clock, tap and loss side,
negative star branches and open ends):

- **Clocks and connections.** `shift_mv_degree` and `shift_lv_degree` (and the shift of a tap
  changer) say how much each side lags the high-voltage side, in steps of 30°; anything else
  is refused, as for two windings. The letters of `vector_group` (`"YNyn0d5"`, or
  `"YN0yn0yn0"` as the standard types write it) say wye or delta and a grounded or ungrounded
  star point of each side, if the shifts allow them; otherwise (and without a vector group)
  the converter assumes grounded stars where the clock is even and a delta where it is odd, the
  high-voltage side a delta when both clocks are odd, and warns. The star point of an
  ungrounded wye is the node `trafo3w<k>_<side>_n` (`side` hv, mv or lv; a `node_voltage` output
  with `outputs="all"`); a grounded one is `gnd`.
  With one odd clock and no usable letters that side is a delta; if only a static generator
  (a current source) is on its bus, OpenKeito may stop with **E143** (a node whose voltage
  nothing holds), and a `vector_group` with a wye there avoids it.
- **Taps.** `tap_side` hv, mv or lv with `tap_changer_type` Ratio, Symmetrical or Ideal changes
  the rated voltage of its winding as for two windings. With `tap_at_star_point` the changed
  winding is the star side of its branch in pandapower; the rated voltage of the winding is the
  same, but the leakage of that branch in per cent of it is the table's divided by the square of
  the change (the model's pairs of windings with that winding are written with it). An Ideal
  phase shifter at the star point is refused away from its neutral position. `tap_dependency_table`
  is refused.
- **Magnetizing branch.** `pfe_kw` and `i0_percent` are on the loss side, `net._options["trafo3w_losses"]`
  (`"hv"` by default) or the column `loss_side` of the row, which becomes winding 0 of the
  transformer with `magnetizing_leakage` set to half the leakage of its star branch (all of it for
  `"star"`), where pandapower's T model puts it. Where the table's star equivalent has a branch
  that cannot hold it (a negative one, or half a branch beyond the reactance of the winding with the others
  short-circuited), the conversion is refused with the values. `trafo_model="pi"` with a
  magnetizing branch is refused as for two windings. An open switch (`et="t3"`) leaves the side
  on a node of its own and its branch with its magnetizing branch in the power flow; an
  out-of-service bus (or an open switch with `neglect_open_switch_branches`) takes the branch out,
  and the loss side's magnetizing branch with it. An open side that would float (a delta, or a wye
  without a grounded star point) becomes a grounded star without current, and a warning says that
  its zero-sequence path is not kept.
  The names in a diagnostic are those of the single-phase units, `trafo3w<k>_a`, `_b` and `_c`, of the
  element `trafo3w/<k>` in the mapping.
- **Passivity.** The reactances of the three pairs must be those of a passive transformer (a branch
  of the star equivalent may be negative); otherwise the conversion is refused with the element's name.
  The resistances of the pairs may not be (`example_multivoltage` has a star equivalent of
  −0.28 per cent in its low-voltage winding): the model is written as it is, with the warning **W340**
  of the transformer, and the steady state is the power flow's.
- **Not supported.** `vk0_*_percent` and `vkr0_*_percent` (zero sequence, used only for short
  circuits: the zero-sequence path is that of the connections), `tap_dependency_table` (refused),
  `max_loading_percent` and `std_type` (not read), and `id_characteristic_table` (ignored, as pandapower does without a `tap_dependency_table`); `impedance` and `xward`, which
  `example_multivoltage` also has, are still refused (set them out of service to convert it, as
  `python/tests/test_pandapower.py` does). `branch_powers(conv, result)` gives a `trafo3w<k>` the
  powers `[S_hv, S_mv, S_lv]` into its three sides (0 at an open one), comparable with
  `res_trafo3w`; `outputs="all"` records the currents of its single-phase transformers. A
  transition keeps the tap of the first time of a `trafo3w` (the warning names it).

`from_pandapower(net, generators="machine")` (and `from_powsybl`) converts the generators
to synchronous machines with their rotor windings and inertia instead of sources; they start
from the power flow with a constant field voltage and torque. External grids stay sources.
The option combines with `inverter_model="converter"` (machines beside converters); for PowSyBl
a generator named in `converter_generators` is a converter, and `generators` decides the others.
`machine_parameters` gives fields of `synchronous_machine` for all machines
(`{"inertia_h_s": 6.0}`) or for one (`{"gen/3": {...}}`; for PowSyBl the generator id). What
neither it nor the network gives (pandapower: `sn_mva`, `xdss_pu`, `rdss_ohm`; PowSyBl:
`rated_s` and the reactances of `generatorShortCircuit`) comes from
`openkeito.convert.TYPICAL_MACHINE`, a round-rotor unit within the typical ranges of Kundur's
tables 3.2 and 4.2, and is named in `conv.warnings`. A generator without a rating gets the
one that its power-flow output (or its largest active power, unless that is more than ten
times the output) loads to 85 %. The default, `generators="source"`, is unchanged.

`from_pandapower` runs `pandapower.runpp` and so replaces `net.res_*`. Pass
`power_flow_options` (keyword arguments of `runpp`) to change how, or `run_power_flow=False`
to keep a power flow that is already in the network. The model needs the power flow's
defaults `calculate_voltage_angles=True` and `trafo_model="t"`; a power flow without them
is refused where it matters.

## From a load flow (PowSyBl, CGMES)

```python
import pypowsybl as pp
from openkeito.powsybl import from_powsybl, from_cgmes
conv = from_powsybl(pp.network.create_micro_grid_be_network())  # or from_cgmes("grid.zip")
conv.compare(openkeito.run(conv.model))["max_abs_dv_pu"]        # about 1e-14
```

The converter runs pypowsybl's AC load flow (OpenLoadFlow) and writes IIDM's equivalent
circuits:

| IIDM | OpenKeito |
|---|---|
| generator | `three_phase_source` behind 0.005 + j0.2 pu on `rated_s` (or the short-circuit data, below), E = V + Z·I; with `generators="machine"` a `synchronous_machine`, as for pandapower |
| load, shunt compensator, static var compensator, battery | constant impedance at the load-flow voltage (negative P: a current injection). With `inverter_model="converter"` a battery is a `grid_following_converter` at its load-flow powers and voltage, rated at the larger magnitude of `min_p` and `max_p`; `converter_generators=[ids]` makes the same of the generators named (inverters; they do not hold the voltage) |
| line | `coupled_rl` (R + jX; zero sequence 3×, or the short-circuit data) with the shunts g1 + jb1 and g2 + jb2 as `three_phase_load` at the ends |
| two-winding transformer | `three_phase_ideal_transformer` with ρ·e^{jα} at side 1, the magnetizing g + jb at its other terminal, R + jX to side 2 (all at the current tap; phase shifters included) |
| three-winding transformer | three such legs (ratio rated_u0/rated_ui and the leg's taps) to a star node `tr3_<k>_star`. The star stays on purpose, unlike the single-phase `transformer` of three windings of the OpenDSS converter: IIDM gives each leg its own g and b and its own taps of complex ratio (any phase angle), which one transformer with a single magnetizing branch and clocks in steps of 30° cannot hold |
| dangling (boundary) line | shunt g + jb at the bus, R + jX to a boundary node `dl<k>_x` that takes p0 + jq0 at the load-flow boundary voltage |

- By default the load flow keeps the generators' set points (no distributed slack) and
  takes the largest generator as the slack, with OpenLoadFlow's tolerances tightened to
  1e-10 per equation and 1e-6 MW at the slack bus (`tight_load_flow_parameters()`; pass
  `load_flow_parameters` to change it). What the load flow leaves unbalanced at a bus (the
  slack's losses, a residual) goes to a generator there, or to an injection `balance<k>`, and
  is listed in `conv.warnings`: the load-flow voltages then solve the model exactly.
- The buses (bus view) that have a load-flow voltage become `b0`, `b1`, … in the order of
  `network.get_buses()`; `conv.mapping` lists the bus ids and element ids (CGMES mRIDs)
  with their components, and `conv.bus(id)` gives a model bus. Buses without a voltage (not
  connected to a generator) are left out with what is connected to them, and a warning
  names them; a network without any load-flow result raises `ConversionError`, as do HVDC
  lines, converter stations and tie lines.
- A branch that is open at one end stays energized from the other, with the open end on a
  node of its own (`line<k>_open`), as in the load flow.
- Without the distributed slack, OpenLoadFlow does not converge on some networks that its
  defaults solve; the error then says to pass
  `load_flow_parameters=pypowsybl.loadflow.Parameters()`.
- Without short-circuit data, zero sequence passes through transformers as through YNyn0,
  lines get Z0 = 3 Z1 and generators 0.005 + j0.2 pu (warnings).
- PowSyBl's IIDM network does not carry the nominal frequency; pass `frequency_hz` (default
  `50.0`, e.g. `frequency_hz=60.0`) to `from_powsybl` and `from_cgmes`.

### Short-circuit data

A load flow does not need subtransient reactances, zero-sequence impedances, winding
connections or grounding, and most networks do not hold them. Where they are, the converter
uses them in place of its assumptions, without a warning; `conv.mapping["short_circuit"]`
lists, per element, the values used and where they came from. There are three sources, the
later winning over the earlier:

1. **IIDM extensions**, read by `from_powsybl` (`openkeito.powsybl.short_circuit_data(network)`
   shows them): `generatorShortCircuit` and the phase-angle clocks from pypowsybl's tables;
   `generatorFortescue`, `lineFortescue`, `twoWindingsTransformerFortescue` and
   `threeWindingsTransformerFortescue`, which pypowsybl 1.16 keeps when it reads an XIIDM
   file but does not give as tables or let you create, from the network written as XIIDM.
2. **CGMES files**: pypowsybl's import leaves the short-circuit attributes of the equipment
   profile out (only the phase-angle clock arrives, with the post-processor
   `PhaseAngleClock`). `from_cgmes` therefore reads them from the file itself
   (`cgmes_short_circuit_data`, standard library only): of `SynchronousMachine`
   `satDirectSubtransX`, `satDirectTransX`, `satDirectSyncX`, `r`, `r0`, `x0`, `r2`, `x2`,
   `earthing`, `earthingStarPointR/X`; of `ACLineSegment` `r0`, `x0`, `g0ch`, `b0ch`; of
   `PowerTransformerEnd` `connectionKind`, `grounded`, `rground`, `xground`,
   `phaseAngleClock`, `r0`, `x0`, `g0`, `b0`. `short_circuit_profile=False` turns that off.
   The units follow the version of the file, which the converter tells from the CIM
   namespace: `r0`, `x0`, `r2` and `x2` of a synchronous machine are per unit in CGMES
   2.4.15 and ohm in CGMES 3.0 (`r` is ohm and the three reactances `satDirect...X` are per
   unit in both).
3. **`short_circuit_data={id: {field: value}}`** of `from_powsybl` and `from_cgmes`, for
   data from elsewhere. The fields (`openkeito.powsybl.SHORT_CIRCUIT_FIELDS`) have the names
   and units of the extensions, in ohm and siemens:

```python
conv = from_powsybl(net, short_circuit_data={
    "GEN": {"direct_sub_trans_x": 0.9, "xz": 0.4, "grounded": True, "grounding_r": 2.0},
    "LINE1": {"rz": 12.0, "xz": 100.0, "bz": 2e-4},
    "T1": {"connection_type1": "DELTA", "connection_type2": "Y_GROUNDED", "xz": 10.0, "rz": 0.2}})
```

| Element | Fields | In the model |
|---|---|---|
| generator | `direct_sub_trans_x`, `direct_trans_x`, `direct_sync_x`, `stator_r`, `step_up_transformer_x`; `rz`, `xz`, `grounded`, `grounding_r`, `grounding_x`; `rn`, `xn` | source: Z1 = `stator_r` + j(x″ + step-up) (x′ when there is no x″), Z0 = `rz` + j`xz` plus three times the grounding impedance, or a star point of its own when not grounded; Z2 = Z1, so `rn`, `xn` are not used (warning). Machine: x″d = x″q, x′d, xd, ra, x0 and `neutral`; a reactance that breaks xd > x′d > x″d is left out (warning), `machine_parameters` win |
| line | `rz`, `xz`; `gz`, `bz` (whole line) | Z0 of the `coupled_rl`; the shunt as a grounded star y0 and a star y1 − y0 with a star point of its own. Without `gz`, `bz`: y0 = y1 (warning) |
| dangling line | `rz`, `xz` | Z0 of the `coupled_rl` |
| two-winding transformer | `connection_type1`, `connection_type2` (`Y`, `Y_GROUNDED`, `DELTA`), `rz`, `xz` (at side 2, as r and x), `grounding_r1` … `grounding_x2`, `free_fluxes`, `xm` (the zero-sequence magnetizing reactance, at side 2), `phase_angle_clock` | see below |
| three-winding transformer | the same per leg: `connection_type1` … `3`, `rz1` …, `free_fluxes1` …, `phase_angle_clock_leg2`, `_leg3` | see below |

Transformers keep IIDM's circuit, so the positive sequence, and with it the load flow, is
untouched (1e-12 pu, as before); only the zero sequence follows the windings:

- YNyn: passes, with `rz` + j`xz` and three times both grounding impedances in the series
  branch.
- YNd (and Dyn): the series branch is blocked (Z0 = 10⁶ Z1, `ZERO_SEQUENCE_BLOCK`), and on
  the star side a component `<name>_z0` connects the zero sequence to gnd through the
  transformer's impedance: a `three_phase_transformer` YNd without magnetizing branch and
  with nothing at its delta, which takes no positive- or negative-sequence current.
- Any other pair (a star that is not grounded on either side, Dd): blocked.
- A leg of a three-winding transformer passes between its bus and the star node if its
  winding is a grounded star, is blocked otherwise, and a delta leg connects the star node
  to gnd through its impedance.
- The magnetizing admittance takes zero-sequence current only at a grounded star at side 1
  with `free_fluxes` false; otherwise its star point is a node of its own. Where it takes
  it, the zero-sequence branch is 1/(j·`xm`) when `xm` is given (two-winding transformers),
  and the positive-sequence magnetizing admittance otherwise.
- With connections missing for a winding, the transformer stays YNyn0 (warning), with `rz`,
  `xz` when given.

`three_phase_transformer` in place of this circuit would move the load flow (6e-5 pu on the
Eurostag example, 1e-4 pu on MicroGrid BE): its magnetizing branch sits in the middle of the
leakage, IIDM's directly behind the ratio, and the difference grows with the magnetizing
admittance.

Not represented: zigzag windings with a grounded star point (`Zn` in CGMES: the transformer
stays YNyn0, with a warning), the zero-sequence shunt of dangling lines, the mutual coupling
between parallel lines, and the zero-sequence magnetizing admittance seen from side 2.

### Phase-angle clocks

IIDM's load flow does not turn the voltages by the clock numbers of the transformers, and by
default neither does the model: with `phase_angle_clocks="ignore"` every transformer has the
clock 0, and a warning names those whose data say otherwise. Sequence impedances and the
fault current at the fault are right either way; the phase currents on the far side of a Yd
transformer are then those of a Yy one.

```python
conv = from_powsybl(net, phase_angle_clocks="rotate")
conv.mapping["bus_phase_shift_deg"]      # what was added to the load-flow angle of each bus
```

With `"rotate"`, side 2 of a two-winding transformer lags side 1 by 30° times its clock in
the positive sequence and leads it by as much in the negative sequence (legs 2 and 3 of a
three-winding transformer against leg 1), as a transformer of that vector group does and as
the pandapower converter has it. The clocks come from the extensions, from
`PowerTransformerEnd.phaseAngleClock` of a CGMES file or from `phase_angle_clock` in
`short_circuit_data`.

- The transformers divide the network into zones. The zone of the bus with the highest
  nominal voltage keeps the angles of the load flow, and every other zone is turned by the
  clocks on the way to it, so the turned load flow is still the steady state of the model
  (1e-12 pu for the Eurostag example, IEEE 14 and MicroGrid BE). `conv.power_flow` and
  `conv.compare` hold the turned angles.
- Clocks that do not add up to the same angle on every way to a bus (parallel transformers
  with different clocks) have no such steady state: `ConversionError` names the
  transformers. A phase tap changer adds its angle to the clock.
- Where the connections are not known, an odd clock is taken as Dyn (the delta at the
  higher rated voltage) and an even one as YNyn (warnings).
- For a line-to-ground fault behind a Dyn1 transformer, the phase currents of the generator
  are those of symmetrical components, in the proportion (1, 0, −1); without the clocks
  they are in the proportion (2, −1, −1).
- Between two grounded stars whose connections are both known as `Y_GROUNDED`, a clock of 6
  (YNyn6) sets `zero_sequence_inverted: true` on the `three_phase_ideal_transformer`, which
  reverses the zero-sequence turns ratio without warning; clocks other than 0 and 6 or unknown
  connections warn and pass the zero sequence as through YNyn0.

## From a power flow (OpenDSS)

```python
import openkeito
from openkeito.opendss import from_opendss
conv = from_opendss("IEEE13Nodeckt.dss", end_time_s=0.2)   # compiles and solves the circuit
result = openkeito.run(conv.model)
conv.compare(result)["max_abs_dv_complex_pu"]               # about 1e-9 pu
```

The extra `opendss` installs DSS-Python (BSD-3-Clause), whose engine (DSS C-API) compiles
and solves the circuit; its backend comes with KLUSolveX under the LGPL-2.1, installed as a
package of its own. The converter reads the elements and the solution from the engine and
does not parse the `.dss` text. `commands=[...]` are run after the file (or alone, without
a file); the engine changes the working directory while it compiles, and the converter sets
it back. Only the snapshot mode is converted: the circuit is solved with its controls (at
its own tolerance), then the controls are switched off and it is solved again with tolerance
1e-10 and up to 100 iterations, so the taps and capacitor states stay where the controls left
them and only the residual of the iterations goes.

The model (format `"0.14"`, `"0.22"` with a transformer of three or more windings;
`"initialization": "steady_state"`) is chosen so that its phasor
solution is the power flow, as for pandapower:

| OpenDSS | OpenKeito |
|---|---|
| `Vsource` (three phases, bus2 at ground) | `three_phase_source` behind the 3×3 impedance of its Yprim |
| `Line` | `pi_line` of as many conductors as the line has, one section; without capacitance a `coupled_rl`; a switch (`switch=yes`) a `resistor` per conductor. A line open at one end has that end on a node of its own |
| `Transformer` of two windings (one to three phases), regulators | one single-phase `transformer` per phase, between the nodes of each winding: a wye winding from phase to its neutral, a delta winding between two phases, every delta winding of the transformer the same way, decided by windings 1 and 2 (as the engine does): when exactly one of them is a delta, from phase k to k−1 if the one of the higher voltage of the two is the delta and from k to k+1 if it is the wye, the other way round with `LeadLag=Euro`; when both are wyes or both deltas, from k to k+1, with %R, %X (on the kVA of winding 1) and the taps of the power flow in the rated voltages |
| `Transformer` of three to eight windings (three-phase, or single-phase as the center-tap transformers of 120/240 V service) | per phase one single-phase `transformer` of as many windings (format `"0.22"`), connected as for two windings, with no internal node: `short_circuit` gives every pair (i, j) the %X of `XscArray` (12, 13, …, 1N, 23, …; XHL, XHT, XLT for three windings) and the %R of winding i plus that of winding j, all on the kVA of winding 1. A negative branch of the star equivalent is accepted (XHL 2, XHT 8, XLT 3 %: −1.5 % at L); a set that no passive transformer has (the matrix of the reactances referred to winding 1 is not positive definite; for three windings, the square roots of the three pair reactances break the triangle inequality) raises `ConversionError` |
| magnetizing (`%imag`, `%noloadloss`) and anti-float shunts | measured from the engine (Yprim with and without them) and written as branches of resistors and inductors beside the transformers |
| `Rneut`, `Xneut` of a wye winding | a resistor or a `coupled_rl` from the neutral to ground; 0 and 0 join the neutral to ground; a negative `Xneut` raises `ConversionError` |
| `Load` | per branch (phase to neutral, or phase to phase for a delta) the constant admittance that draws its power-flow current at the power-flow voltage, whatever its model; a branch of negative conductance (negative power) becomes current sources; a branch without voltage in the power flow (a phase opened upstream) gets the constant impedance of the load's rating, named in the warnings |
| `Capacitor`, shunt `Reactor` | the branches of their Yprim |
| series `Reactor` | `coupled_rl` |
| `Generator`, `PVSystem`, `Storage`, `Isource`, `WindGen` | per conductor the power-flow current as a current source, constant after t = 0 |
| `RegControl`, `CapControl`, `InvControl` and the other controls | kept at the operating point (`openkeito.opendss.FROZEN_CONTROLS`), named in the warnings |
| `Fuse`, `Recloser`, `Relay` | left out, named in the warnings |
| `EnergyMeter`, `Monitor`, `Sensor` | ignored |

- Node k of bus `650` becomes `650.a`, `650.b`, `650.c` for k = 1, 2, 3 and `650.n4`, … for
  k ≥ 4; node 0 is `gnd`. A bus with nodes 1 to 3 is a model bus, so `fault("650", ...)` and
  `place(conv, ...)` work on it as for the other converters. `conv.mapping` lists the buses
  with their nodes and every element with its components.
- Nodes without a path to ground (behind a delta winding with nothing grounded) are held by
  `island_resistance_ohm` (100 MΩ) to ground, named in the warnings and in `conv.islands`;
  `compare` compares them by their line-to-line voltages. These resistors are a load of 3V²/R
  that the power flow does not have: on a 34.5 kV island they move the voltages outside it
  by 1.5e-7 pu and 8.5e-6° (100 times more with 1 MΩ); raise `island_resistance_ohm` for
  islands of a higher voltage.
- Elements that cannot be represented are not left out silently: a fault, an
  auto-transformer, a single-phase `Vsource`, a transformer of more than eight windings, a
  two-phase delta load, a line conductor without impedance and any
  other class raise `ConversionError` with the list of what to change.
- `conv.node_power_flow` holds the power-flow voltage of every model node,
  `conv.element_currents` the terminal currents of the elements and
  `conv.element_admittances` the Yprim of the lines, transformers, capacitors and reactors.

The tests convert 45 small circuits (connections and phase shifts of two- and three-winding
transformers, a center tap, magnetizing, taps, neutral impedances, loads of every connection,
negative loads, a phase opened upstream, capacitors, reactors, switches, open ends,
injections, islands), 816 more for the direction of the delta windings (every connection of
two, three and four windings with a delta, every order of the rated voltages, ANSI and Euro)
and the IEEE 13-, 34- and 123-node feeders. The transformers of three and four windings
(a center tap, a negative branch of the star equivalent, windings of different kVA,
magnetizing and taps) give the engine's Yprim column by column within 1.3e-15 of its
largest entry. The steady state of the model is the power flow
within 3.6e-10 pu (the four circuits with an island within 1.5e-7) and 1.6e-9, 3.9e-10 and
1.6e-9 pu on
the feeders, and the current of every converted element at the power-flow voltages is that
of the engine within 2e-7 of its scale ([test_opendss.py](../python/tests/test_opendss.py)).
The IEEE feeders are skipped where their files are not in the checkout. The IEEE 8500-node
feeder (its 1 177 center-tap transformers as single-phase transformers of three windings;
14 326 components, 8 531 nodes) is a test that runs when `OPENKEITO_IEEE8500` names its
`Master.dss` (with `Set MaxIterations=100` and `Set MaxControlIter=100`): 3.6e-10 pu and
1.9e-8°, converted in about 1 s, 20 ms run in about 2 s.

## Schedules and time slices

A schedule file holds values of network elements at a list of times
(`openkeito schema --schedule`; `openkeito validate` checks it):

```json
{"format": "openkeito-schedule", "version": "0.1", "interpolation": "step",
 "times": ["2026-11-21T00:00:00+09:00", "2026-11-21T01:00:00+09:00"],
 "series": [{"target": "gen/0", "quantity": "active_power_mw", "values": [250.0, 230.0]},
            {"target": "load/3", "quantity": "reactive_power_mvar", "values": [12.0, 10.5]}]}
```

- Times are RFC 3339 date-times with an offset, strictly ascending. Each series gives one
  value per time; `interpolation` is `step` (default) or `linear` (tap positions and
  `in_service` always step).
- Quantities: `active_power_mw`, `reactive_power_mvar` (with the sign of the element's
  table), `voltage_pu` (set points of generators and external grids), `tap_position`
  (integers) and `in_service` (0 or 1). For pandapower the target is `table/index` (tables
  `gen`, `ext_grid`, `load`, `sgen`, `storage`, `shunt`, `trafo`, `trafo3w`, `line`); for
  PowSyBl the element id (the CGMES mRID) of a generator, load, battery, shunt, line or
  two-winding transformer (`openkeito.powsybl.KIND_QUANTITIES`), with IIDM's signs. A
  tap position needs a transformer with a ratio tap changer and a position it has.
- A scheduled power is the power that enters the power flow: for pandapower it is divided
  by the element's `scaling` (a shunt's `step`) when it is written into the network.
- Every value is a finite number: `Schedule.from_values` and `from_frame` raise
  `ValueError` for a NaN or a gap.
- Diagnostics: E500 format or version, E501 no times or series, E502 a time that is not
  RFC 3339 with an offset, E503 times not ascending, E504 not one value per time, E505 a
  quantity of an element given twice, E506 a value out of range, E507 an empty target. A
  target the network does not have is reported by the converter.

```python
from openkeito.schedule import Schedule
from openkeito.pandapower import schedule_from_opf, run_time_slices, fault
inputs = Schedule.load("loads.json")                    # loads at every hour
plan, notes = schedule_from_opf(net, inputs, opf="ac")  # generator set points from runopp
run = run_time_slices(net, plan, [fault(16, 0.05, 0.12)], end_time_s=0.3, jobs=8)
run.to_pandas()        # case, time, disturbance, status, max_abs_dv_pu, ...
```

`schedule_from_opf` applies the inputs at each time, solves pandapower's optimal power
flow and adds the generator outputs and voltages and, for controllable static generators,
storage and loads, their active and reactive power, so that the power flow of a time slice
is the OPF's (elements that are out of service are skipped). With `opf="dc"` the reactive power and
voltages come from the AC power flow of each slice; a warning lists the times at which the
slack moved by more than 1 % of the generation from the plan. `run_time_slices` applies the
schedule at each time, solves the AC power flow, converts the network, adds each
disturbance (a component's `bus` may be a bus of the source network: a pandapower index
or an IIDM bus id) and runs all cases in parallel; each row compares the steady state with
the power flow. `openkeito.powsybl.run_time_slices` does the same for an IIDM network.
The case of time k and a disturbance is named `t<k>.<name>`, so the disturbances need
names of their own: give `fault(..., name=...)` to each of several faults at one bus. A
time whose power flow does not converge, a fault at a bus the network does not have and
equal names raise `ConversionError` (with the time) before anything runs.

## Transitions

A time slice stays at the operating point of one time. A transition follows the schedule
from one time to the next: the run starts from the power flow of `from_time`, and the set
points of the controls move to the values of `to_time`.

```python
from openkeito.pandapower import transition, run_transitions
tr = transition(net, plan, "2026-11-21T08:00:00+09:00", "2026-11-21T09:00:00+09:00",
                start_time_s=1.0, ramp_time_s=5.0, settle_time_s=10.0)
tr.model, tr.changes, tr.warnings     # the model, what moves, what could not be followed
run = run_transitions(net, plan, jobs=8, out="moves")   # every pair of neighbouring times, in parallel
run.to_pandas()        # case, status, max_abs_dv_pu, end_max_abs_dv_pu, frequency_min_hz, ...
run = run_transitions(net, plan, chain=True, out="day") # one run through all times
run.time_rows          # one row per time, at the end of its settling time
```

The network is converted at both times (by default with `generators="machine"` and
`inverter_model="converter"`), and the two models are compared:

| In the network | In the run |
|---|---|
| generator (a synchronous machine) | gets an excitation system, a governor and a power system stabilizer made of control blocks (`openkeito.transition.add_machine_controls`; typical values `EXCITER`: gain 200, 0.02 s, ceilings −6.4 and 7 pu; `GOVERNOR`: droop 5 %, 0.2 s, turbine 0.3 s, valve 0 to 1.1 pu; `PSS`: gain 9.5, washout 1.4 s, lead 0.154 s over 0.033 s, output −0.1 to 0.1 pu; `exciter=`, `governor=`, `pss=` and `machine_controls={"gen/0": {...}}` change them, `False` leaves the input constant or the stabilizer out). A machine that delivers less than 10 % of its rating as active power at every time gets no stabilizer, which a warning says. The load reference and the voltage reference move by what the two power flows ask for |
| static generator, storage (a converter) | the active and reactive power references are signals that move from the one power flow to the other |
| load, shunt | the impedance that both times have stays; the rest is switched out or in, in `load_steps` (default 4) equal parts over the ramp; a part that is an inductance alone carries 1 W, which holds its node while its switch is open, and a change of less than 1 W per part is not switched |
| external grid (and a generator converted as a source) | a `three_phase_controlled_source` whose internal voltage moves to that of the second power flow; it stays at the rated frequency. `sources="hold"` keeps the voltage of `from_time` |
| `in_service` of a line, transformer, generator; a bus-bus switch | breakers (ideal switches that open at current zeros) at `switch_time_s` (default: `start_time_s`). A machine that stops is tripped with its load reference going to zero; a machine or converter that starts is connected from t = 0 without load |
| tap position | kept at the value of `from_time` (a transformer has a constant ratio), with a warning; a current injection (`inverter_model="current_source"`) also keeps its value |

- **Time.** The run has `start_time_s` (default 1 s) of steady state, the ramps, and
  `settle_time_s` (default 10 s) after the last change (or ends at `end_time_s`).
  `ramp_time_s` (default 5 s) is a number for all or `{"gen/0": 20.0, "default": 5.0}`; 0 is a
  step. `ramp_rate_mw_per_min` gives a machine or a converter the time that its change of
  active power takes at that rate instead. The times of a schedule are far apart, so the ramp
  is the caller's choice; only for a schedule with `"interpolation": "linear"`,
  `ramp_time_s="schedule"` takes the real time between `from_time` and `to_time`, which may
  be any two times within the schedule (30 s of an hour, say).
- **The result.** `run_transitions` gives one row per interval (`openkeito.transition.measure`):
  the start against the power flow of `from_time` (`max_abs_dv_pu`, `max_abs_dva_degree`) and
  the drift before the change; the end against the power flow of `to_time`
  (`end_max_abs_dv_pu`, `end_max_abs_dva_degree`, `end_max_abs_dp_mw`) and how much voltage and
  frequency still move there (`end_voltage_swing_pu`, `end_frequency_swing_hz`); and on the
  way the smallest and largest bus voltage and machine frequency and the largest machine and
  converter currents. `tr.start` and `tr.end` are the conversions at the two times, with
  their power flows.
- **How close the end comes.** With everything following, the end is the power flow of
  `to_time` within the error of the time step (1e-5 pu at 50 µs), once the swings have
  decayed. The stabilizer is what makes them decay: with it (the default of a transition)
  the IEEE 39-bus case is 0.017 MW from the second power flow 10 s after the change;
  without it (`pss=False`) and with the typical governor it is 20 MW away then and still
  3 MW after 60 s. The typical values are those of a stabilizer for a local mode near 1 Hz;
  for slow modes between areas give a longer washout
  (`pss={"washout_time_constant_s": 10.0}`). `measure(tr, result, end_time_s=...)` gives the
  distance from the second power flow at any time of the run. What a warning names as not
  followed stays as a difference.
- **More than two times.** With `chain=True` (or `times=[...]`, or
  `transition(net, plan, times=[...])`) the transition goes through all the times in one
  run: steady state, then for each time its changes and its settling time. The time between
  two times of the schedule is not run. `ramp_time_s`, `settle_time_s`,
  `ramp_rate_mw_per_min` and `switch_delay_s` (the time from the start of an interval's
  changes to its breakers) take one value or a list with one entry per interval.
  `run.time_rows` has one row per time, measured at the end of its settling time against its
  power flow (`measure(tr, result, time=...)`), with `settled` (`True` when the voltage and
  frequency swings and the active-power difference at the end of the settling time are within
  their tolerances; otherwise a warning names the time and suggests a longer `settle_time_s`).
  `tr.estimate(calibrate=True)` (or `openkeito.transition.estimate(tr)`) gives the number of
  steps, stages, components, controls and switches, and by running a short calibration slice
  estimates `step_wall_us` and `estimated_wall_s` before the full run starts.
  Loads and breakers go in and out as often as
  the schedule says; a machine may start at any time, stop, and re-synchronize to the bus
  through its governor and excitation system when it returns to service (re-synchronizing without
  both `governor` and `exciter` is refused with `E700`); transformer taps (`tap_changes`) and
  associated series impedances (`impedance_changes`) step at the switching time of the interval.
  The run is as long as all changes and settling times together
  and uses one core, and its model grows with the number of times (a smaller `load_steps`
  keeps it small); the intervals as cases of their own (the default) run in parallel.
  `examples/transition_three_times.json` is such a model, as the tool writes it.
- **Ratings.** A generator without a rating in the data is rated for all times of the
  transition: its largest apparent power is 85 % of the rating, and the reactive power it
  absorbs at most 85 % of V²/X_d. The warnings list these machines;
  `machine_parameters={"gen/3": {"rated_power_mva": ...}}` sets a rating instead. Time
  slices rate a machine by the one time they run.
- **Without an external grid** the machines run as an island, and nothing but the governors
  holds the frequency; it returns to the rated one because every load reference moves by what
  the second power flow gives that machine.
- **Cost.** One second of a transition of case118 (machines and converters, 50 µs) takes
  about 3 s on one core; [performance.md](performance.md#transitions-of-converted-networks-1-s-m4) has the measurements. The intervals run in
  parallel, one per core.

`openkeito.powsybl.transition` and `run_transitions` take the same arguments for an IIDM
network. `add_machine_controls(conv)` also gives the machines of any conversion an
excitation system and a governor, for time slices with a disturbance; `pss=True` adds the
stabilizer, which is off by default there.

## Grid-connection tests

`openkeito.gridtest` puts a device under test (a model with a bus at its point of
connection) behind a grid equivalent and disturbs the grid:

```python
from openkeito.gridtest import GridEquivalent, PhaseJump, VoltageStep, Fault, attach
grid = GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=3.0, x_over_r=10.0)
test = attach("examples/grid_test/converter_device.json", "poi", grid,
              [PhaseJump(time_s=0.2, angle_deg=30.0)], end_time_s=1.0)
result = openkeito.run(test.model)
test.injection_mva, test.source_voltage     # 1.6 MW at the point of connection; E (V, line rms)
```

- **The equivalent.** A voltage source behind the impedance of the short-circuit ratio,
  from a bus of its own (`grid_src`) to the point of connection: the short-circuit power is
  `scr` times `rated_power_mva` (the rating of the device), |Z| = V²/S_sc,
  R = |Z|/√(1 + (X/R)²), X = (X/R)·R (`x_over_r=math.inf`: a reactance only). It is a
  `coupled_rl` named `grid_z` with the same impedance in every sequence unless
  `z0_over_z1` says otherwise. `grid.impedance_ohm` gives R + jX.
- **The steady state.** The run starts from the steady state of the device at its operating
  point (`"initialization": "steady_state"` is set): the point of connection at `voltage_kv`
  and `angle_deg`, by default those of the `operating_point` of a `grid_following_converter`
  or a `grid_forming_converter`
  at that bus (else the rated voltage and 0°). The power the device delivers there
  (`injection_mva`, by default found by solving the device with that bus held at that
  voltage; the device is taken as balanced) gives the internal voltage E = V − Z·I of the
  source, I the current into the grid. The equivalent of a weaker grid has a larger E and
  angle; the device does not change.
- **Disturbances** of the internal voltage, each from `time_s` (and back after `duration_s`
  when it is given): `VoltageStep(time_s, change_pu)` (−0.1: to 90 % of the magnitude),
  `PhaseJump(time_s, angle_deg)`, `FrequencyStep(time_s, change_hz)` and
  `FrequencyRamp(time_s, rate_hz_per_s, duration_s)` (the frequency changes at the rate for
  the duration and then stays; the angle is its integral). With any of them the source is a
  `three_phase_controlled_source` whose phase voltages are control blocks of format 0.5
  (`grid_theta`, `grid_ed`, `grid_angle`, `grid_e` and steps and ramps), so a device of
  format 0.5 or later keeps its format version; `attach` refuses (`ValueError`) a device of
  an older `version` (0.3 is enough without such a disturbance: the source, `coupled_rl` and
  `fault`) and does not change it. Such a source follows its signals one step late, so the blocks are
  written one step ahead: in the steady state the source is the sine of the equivalent at
  every grid point, and a step of magnitude or angle at `time_s` happens over the step that
  starts at the first grid point at or after `time_s`. `Fault(time_s, duration_s)` is a
  `fault` at the point of connection (three-phase to ground by default; `phases`, `ground`,
  `bus`), through `resistance_ohm` or the resistance that leaves `residual_voltage_pu` of the
  voltage with the grid alone (`fault_resistance_for`); its phases open at their current
  zeros.
- The names added are `grid`, `grid_z`, `grid_src`, `grid_fault` and `grid_<...>`; a model
  that already uses one is refused (`name=` gives another prefix). The bus voltage of the
  point of connection is added to the outputs.
- **Which current.** For a device with an LC filter (a `grid_forming_converter` with
  `filter`) `<name>.i_magnitude` is the grid-side current, which also carries the discharge of
  the filter capacitor in a fault (and after its clearing), and `<name>.il_magnitude` the
  current of the converter side, the one that `current_limit_pu` limits. A requirement on the
  current limit of such a device reads `<name>.il_magnitude`.
- **Checks** (`python/tests/test_gridtest.py`): the impedance is the hand calculation within
  1e-12 for SCR 1.2, 2, 3 and 10 and X/R 3 and 10, and the frequency scan of the model sees
  it at 50 Hz within 1e-9; at an open end a phase jump of ±20° or ±40° is the angle of the
  one-period DFT within 1e-12° and takes one step; the frequency of a ramp of 1 Hz/s and of
  a step of 0.5 Hz, from the angle of the phase voltages, is the formula within 1.2e-10 Hz
  (the tests ask for 1e-9° and 1e-8 Hz); a device older than format 0.5 is refused with a
  disturbance of the source; a step of −10 % and a
  fault that leaves 0.3 per unit are seen by the DFT within 1e-9 and 1e-4. The converter of
  `examples/grid_test/converter_device.json` stays at its operating point before the
  disturbance within 2.4e-5 per unit of P, Q and voltage at SCR 10, 3 and 1.2 (50 µs).

### Response metrics

`openkeito.metrics` takes the columns of a run (a `Result`, or `read_result("out/run")`
for a result.csv) as numpy arrays:

```python
from openkeito import metrics
t = result.time
va, vb, vc = metrics.phases(result, "V(poi.{})")
seq = metrics.sequence_series(t, va, vb, vc, 50.0)          # one-period DFT ending at each row
v1 = abs(seq["positive"]) / (6600 / 3**0.5)                  # positive sequence, per unit
metrics.overvoltage(t, v1, 1.1)                              # maximum, duration_s, longest_s, first_s
metrics.envelope(t, v1, [(0.0, 0.2), (0.15, 0.85)], start_time_s=0.2)   # a ride-through curve
metrics.step_response(t, result["S(PV1.p)"], 0.2)            # rise, delay, settling, overshoot
metrics.harmonics(t, result["I(PV1.a)"], 50.0, start_time_s=0.3)  # amplitudes and phases by order, thd
ia, ib, ic = metrics.phases(result, "I(PV1.{})")
metrics.harmonic_sequences(t, ia, ib, ic, 50.0, start_time_s=0.3)  # zero, positive, negative per order
metrics.difference(t, x, y, windows={"fault": (0.2, 0.35)})  # max_abs, mean, mean_abs, rms
f = result["S(G1.frequency_hz)"]
metrics.frequency_response(t, f, 0.5, rocof_window_s=0.5, steady_window_s=(9.0, 10.0), band=0.02)
                                       # nadir, its time, RoCoF, quasi-steady, settling time
metrics.pole_slips(t, result["S(G1.theta)"], result["S(pll.theta)"])   # count, times_s, net, turns
```

| Function | What it gives | Window |
|---|---|---|
| `dft`, `sliding_phasor` | the rms phasor (cosine reference at t = 0) of a harmonic order | `cycles` periods (default 1) ending at `end_time_s` (default the last row), or at every row (NaN before the first full window) |
| `sequence_components`, `sequence_series` | zero, positive and negative sequence of three phases (phasors of phase a) | the same, per phase |
| `power` | instantaneous p = Σ v·i and q = ((v_b − v_c) i_a + (v_c − v_a) i_b + (v_a − v_b) i_c)/√3, in the direction of the currents | each row |
| `step_response` | `rise_time_s` (10 to 90 % of the change), `delay_time_s` (50 %), `settling_time_s` (within `band` × the change, or the absolute `tolerance`, of the final value until the end), `overshoot` (beyond the final value, over the change; the peak refined by a parabola), `peak_time_s`, `steady_state_error` (against `target`) | from `step_time_s`; `initial` is the row at the step, `final` the last row, unless given |
| `settling_time` | the time after `start_time_s` from which a signal stays within `tolerance` of `target` (`math.inf` if the last row is outside; `ValueError` if `target` is not finite or `tolerance` not finite and at least 0) | from `start_time_s` to the end |
| `overvoltage` | the largest value and the time above `threshold` (total, longest interval, first crossing) | `start_time_s` to `end_time_s` (default all rows) |
| `envelope` | whether a magnitude leaves a voltage-time curve given as points (time after `start_time_s`, level), `side="lower"` (stay at or above) or `"upper"`, `interpolation="step"` or `"linear"`; the largest excess and when | from `start_time_s` (the last level holds to the end) |
| `harmonics` | the rms amplitude and the phase (below) of each order (default 1 to 50, below half the rows per period), the THD over orders 2 and up, the mean | from the row at or after `start_time_s` (default the first): 10 periods (rated `frequency_hz` below 55 Hz) or 12 of the fundamental, or `cycles` periods; fewer whole periods when the rows up to `end_time_s` hold fewer (`window["note"]`). Before, `cycles` periods ending at `end_time_s` (below, "From the earlier `harmonics`") |
| `harmonic_sequences` | `harmonics` of three phases over one window and, per order, the zero, positive and negative sequence (phasors of phase a with the phases of `harmonics`) | that of `harmonics`, with the fundamental estimated from phase a |
| `difference` | max_abs, mean (signed), mean_abs and rms of x − y, over all rows and per window; y on another time axis (`t_y`, a measurement) is interpolated onto `t` | all rows and each window (both ends included) |
| `nadir` | the smallest value after a disturbance (`direction="down"`, the nadir) or the largest (`"up"`, the zenith), refined by a parabola through its row and the two next to it; `time_s` (absolute) and `change` from the row at or before the disturbance | `start_time_s` to `end_time_s` (default the last row) |
| `rocof` | the largest \|f(t + w) − f(t)\|/w over windows of `window_s` (a whole number of rows), with its sign (`rate`) and the start of its window (`time_s`) | windows that start at a row from `start_time_s` to `end_time_s` (default all) and end at a row |
| `quasi_steady` | the mean of the rows | `start_time_s` to `end_time_s`, both included |
| `frequency_response` | `FrequencyResponse`: `direction` (by default `"auto"`: the side of the larger excursion from the initial value, so that a frequency that comes back still gives its nadir), `initial`, `nadir`, `nadir_time_s`, `rocof_per_s`, `rocof_time_s`, `quasi_steady`, `settling_time_s` (with `band`, to `target` or the quasi-steady value); times from the disturbance | RoCoF windows from the disturbance to `rocof_within_s` after it (default to the end); quasi-steady over `steady_window_s` (default the last row) |
| `pole_slips` | `PoleSlips`: the crossings of the unwrapped difference of an angle and a reference angle through odd multiples of π: `count`, `times_s`, `directions` (+1 ahead, −1 behind), `net`, `turns`, `initial_rad`, `largest_step_rad` | `start_time_s` to `end_time_s` (default all rows) |

- A window of the DFT must be a whole number of rows (a period of 20 ms at 50 µs is 400
  rows); otherwise `ValueError` says to choose another time step. During a transient the
  phasor of a window is its average, not an instantaneous value: a phasor of the window
  ending at t sees what happened in the period before t.
- **Harmonic phases.** `harmonics` and `harmonic_sequences` follow IEC 61000-4-7 (3.1 and
  4.4.1): x(t) = c₀ + Σ_h √2·C_h·sin(h·ω₁·(t − t_win) + φ_h), with C_h rms, φ_h =
  atan2(a_h, b_h) of the cosine and sine coefficients, a lead positive and 0° at the start
  of the window t_win, in [−180°, 180°). The window is rectangular, 10 periods of the
  fundamental for a rated `frequency_hz` below 55 Hz and 12 from 55 Hz, from the row at or
  after `start_time_s`. With `synchronize` (the default) the fundamental is estimated from
  the waveform (phase a in `harmonic_sequences`), or from `synchronize_to`, a waveform on
  the same rows such as the voltage of the bus, by the slope of the phase of the
  fundamental over one-period windows repeated until it changes by less than 1e-12, and
  the window is that many of its periods; outside ±5 % of `frequency_hz`, or when the
  waveform has no fundamental, the rated frequency is kept and `window["note"]` says so.
  The estimate assumes a steady waveform with a clear fundamental: a decaying level (the DC
  offset of a fault or of an energization) or a start from rest in the window pulls it off
  (100 A rms at exactly 50 Hz with 80 A decaying from the first row in 30 ms gives
  50.013 Hz). Start the window where the waveform is steady, estimate from the voltage
  (`synchronize_to`), or keep the rated frequency (`synchronize=False`) when the frequency
  is known; a decaying level also leaks into every order whatever the window.
  A window that is not a whole number of rows fits the mean and the orders 1 to 50 (or
  those below half the rows per period) by least squares to its rows, which keeps the
  orders apart as the DFT of a whole number of rows does; on a whole number of rows it is
  the DFT. When the rows up to `end_time_s` hold fewer periods, the window is the whole
  periods that fit (`window["iec"]` false, `window["note"]` says so); less than one period,
  or `cycles` that do not fit, is a `ValueError`. `phase_reference="fundamental"` gives
  φ_h − h·φ₁ instead (in `harmonic_sequences` φ₁ of phase a for all three), which does not
  depend on where the window starts. A phase of an order whose amplitude is at most 1e-9 of
  the largest is NaN; a fundamental that small counts as none: `thd` is NaN (of that phase
  in `harmonic_sequences`) and `phase_reference="fundamental"` a `ValueError`. `window` gives `start_s`, `end_s` (excluded), `periods`,
  `fundamental_hz`, `rows`, `iec` and `note`.
- **Phase sequence of harmonics.** Of a balanced set whose phase b is phase a a third of a
  period later, order h has φ_b = φ_a − h·120°: the orders 1, 4, 7, 10, 13, … are positive
  sequence, 2, 5, 8, 11, … negative and the multiples of 3 zero (a six-pulse bridge draws
  5, 11, 17, 23 negative and 7, 13, 19, 25 positive). A single waveform has no sequence;
  reversing the sign of one order turns its phase by 180°, not its sequence.
- **Harmonic phases and phasors.** `dft`, `sliding_phasor`, `sequence_components`,
  `sequence_series` and `phasors.csv` keep the convention of the model: rms, the cosine,
  0° at t = 0. For a steady waveform whose fundamental is the rated frequency of `dft`
  (`synchronize=False`, or an estimate within rounding of it), the harmonic phase of the
  same order h is φ_h = ∠X_h + 90° + h·360°·f₁·t_win; off the rated frequency the two
  windows differ and so do the values.
- **From the earlier `harmonics`.** Up to this version `harmonics` gave only amplitudes and
  the THD, over `cycles` periods (default 1) of the rated frequency that end at the row at
  `end_time_s` (default the last row). Now the window starts at `start_time_s`, is 10 or 12
  periods long and follows the estimated fundamental, `end_time_s` only bounds it, and the
  default orders reach the highest below half the rows per period (one more than before
  when a period is not a whole number of rows). The earlier value of a window of n rows
  ending at row i is `harmonics(t, x, f, cycles=k, start_time_s=t[i - n + 1],
  synchronize=False, orders=range(1, top + 1))` with top = min(50, (n/k − 1) // 2); the
  `thd` of requirement files is computed so and does not change.
- Crossings of levels, bands and thresholds are interpolated linearly between rows. A level
  of `step_response` that is never reached gives `math.inf` (the rise time too, when not
  even 10 % is reached); an `initial` or `final` that is not finite is a `ValueError`.
- **Frequency after a disturbance.** No value of a grid code is built in: the window of the
  RoCoF (often 100 or 500 ms), the band of the settling time and the window of the
  quasi-steady value are given. The RoCoF is that of a window, not the derivative between
  two rows, so that the oscillations of a frequency measured at a bus average out. A speed
  in per unit times the rated frequency (`speed_pu × f0`) and the `frequency_hz` of a `pll`
  or a converter are frequencies alike.
- **Pole slips.** The angle of a grid-forming converter (`<name>.theta`, rad, the angle of
  the cosine) alone does not say whether it has slipped: it is compared with a reference
  angle that the user chooses, the `theta` of a `pll` at a remote bus or the angle of the
  source of the grid (`frequency_hz`, with `reference_angle_rad`). Their difference is
  unwrapped (it must change by less than `max_step_rad`, a quarter of a turn by default,
  from one row to the next; otherwise `ValueError`, with the time), and a slip is a crossing
  of an odd multiple of π, its time interpolated linearly. A swing that passes π and comes
  back counts twice (`net` 0). A difference that stays near ±π (a reference of another
  convention, the sine instead of the cosine, or 180° off) gives many crossings: look at
  `initial_rad`. This is not W296: W296 says that a converter was at its
  current limit within the last 0.5 s of the run, which a converter that slips on usually
  is, and so is one that swings without settling or ends during a fault; `pole_slips`
  counts the turns against the reference over any window, and is 1 for a converter that
  slips once and comes back. The core does not warn of slips: the angle of the grid is not
  known to the converter, the angle of its terminal voltage is not defined during a fault,
  and in a system of several machines a difference from the rated frequency is no slip.
- **Checks** (`python/tests/test_metrics.py`): a first-order lag rises in τ·ln 9 and settles
  (±2 %) in τ·ln 50 within one step; the overshoot of second-order systems (ζ = 0.3 and 0.7)
  is exp(−ζπ/√(1 − ζ²)) within 1e-3; the 5th, 7th and 11th harmonics and the THD of a known
  sum, and the symmetrical components of a given unbalance, come out within 1e-9; the time
  of a trapezoidal overvoltage above its threshold within one step. The harmonic phases of
  a known sum c_h·sin(h·ω₁·(t − t_win) + φ_h) (orders 1, 2, 5, 7, 11, 13 and 23, with a
  level) at 50 and 60 Hz and at 49.8, 50.3 and 60.5 Hz (rated 50 or 60), from window starts
  that are not whole periods, come out within 1e-8° (2.2e-11° measured), the amplitudes
  within 1e-10 and the estimated fundamental within 1e-9 Hz, and φ_h − h·φ₁ within 1e-8°;
  of a balanced set at 49.9 Hz the orders 1, 7 and 13 are positive, 5 and 11 negative and
  3 and 9 zero sequence within 1e-9, with φ_b − φ_a = −h·120° within 1e-8°. The phase
  currents of a six-pulse diode bridge (400 V, 50 Hz, 1 mH, 9 Ω and 0.1 H) over 0.25 to
  0.45 s give the phases and amplitudes of numpy's FFT of the same rows within 1e-8° and
  1e-9 A (8.3e-12° measured); 5, 11, 17 and 23 are negative and 7, 13, 19 and 25 positive
  sequence (the other below 1e-3 of it, 4.7e-4 measured), and φ_b − φ_a is −h·120° within
  0.1° (0.037° measured at order 23: the bridge is not exactly symmetric). Estimated from a
  voltage at
  50 Hz (`synchronize_to`), the window over a current with a decaying level is 4000 rows of
  50 Hz within 1e-9 Hz and its phases those of `synchronize=False` within 1e-9°; a waveform
  without fundamental gives a NaN THD and a note. The `thd` of requirement files at 60 Hz
  and 250 µs (66.7 rows per period, 12 periods) is the cosine DFT of orders up to 32
  within 1e-12, where `harmonics` takes 33. Every metric runs on the
  result of `examples/converter_voltage_support.json`. The RoCoF of f0 − a(1 − e^{−t/τ})
  over windows of 100 and 500 ms is a(1 − e^{−w/τ})/w within 1e-9; the nadir (and the
  zenith) of an underdamped second-order response (ζ = 0.3) is
  f0 − d(1 + e^{−ζπ/√(1 − ζ²)}) within 1e-10 at rows of 1 ms and 1e-7 at 10 ms, at π/ω_d;
  after the load step of 0.1 per unit of `examples/machine_avr_governor.json` (H = 3.5 s)
  the RoCoF over the first 100 ms is 0.842 Hz/s against ΔP·f0/(2H) = 0.857 (1.8 % less: the
  voltage dips and the governor starts), and the frequency settles 0.3 Hz low (the droop of
  5 %). In `python/tests/test_pole_slips.py`, synthetic differences that turn ±1 and ±3
  times slip that many times at the odd multiples of π within 1e-12 s, a swing to π − 1e-3
  does not slip and one to 1.4π crosses twice; behind SCR 1.2 (the long faults of the tests
  of `grid_forming.rs`, run again), the count against the source equals another count from
  the same columns (the jumps of the complex argument), and the turns those of numpy
  `unwrap` within 1e-9: of the seven converters that do not come back (W296), 0, 1, 9, 10,
  0, 1 and 1 slips, and 0 and 1 for the two that do (faults of 1 and 2 s, 15 s after the
  clearing); the droop and the machine that come back after faults of 0.1 to 2 s slip once
  after 2 s only.

### Requirement files

A requirement file (`"format": "openkeito-requirements"`, `"version": "0.1"`) makes a set of
cases from a device, short-circuit ratios and disturbances, runs them as one batch and
judges them by criteria whose limits name their source:

```python
from openkeito.requirements import load_requirements, run_suite
suite = run_suite("examples/grid_test/requirements.json", jobs=8, out="suite")
suite.counts            # {"cases": 18, "passed": 17, "failed": 1}
suite.cases[-1]["failures"]   # criterion, metric, quantity, value, min, max, reason, source
```

```json
{"format": "openkeito-requirements", "version": "0.1", "name": "...",
 "device": {"model": "converter_device.json", "bus": "poi"},
 "grid": {"rated_power_mva": 2.0, "rated_voltage_kv": 6.6, "frequency_hz": 50.0, "x_over_r": 10.0},
 "simulation": {"end_time_s": 1.0},
 "scr": [10, 5, 3, 2, 1.5, 1.2],
 "disturbances": [
   {"name": "fault", "type": "fault", "time_s": 0.2, "duration_s": 0.15, "residual_voltage_pu": 0.2},
   {"name": "jump", "type": "phase_jump", "time_s": 0.2, "angle_deg": 30.0}],
 "fail_on_warnings": ["W290"],
 "criteria": [
   {"name": "p_recovery", "metric": "settling_time", "signal": "PV1.p", "tolerance": 0.05, "max": 0.5,
    "source": {"kind": "document", "document": "<title>", "edition": "<edition>", "clause": "<clause>"}},
   {"name": "stable", "metric": "swing", "signal": "PV1.p", "last_s": 0.1, "max": 0.01,
    "source": {"kind": "user", "note": "<why this value>"}}]}
```

- **Device and grid.** `device.model` is a path relative to the file (or the model itself),
  `device.bus` its point of connection; `grid` holds the fields of `GridEquivalent` but the
  short-circuit ratio, which comes from `scr`. `simulation` may replace `time_step_s` and
  `end_time_s` of the device.
- **Cases.** Every short-circuit ratio with every disturbance is a case, named
  `scr<ratio>.<disturbance>` (`scr1.5.jump`) and run in that order. A disturbance has a
  `name` (letters, digits, `_`, `-`), a `type` (`voltage_step` with `change_pu`,
  `phase_jump` with `angle_deg`, `frequency_step` with `change_hz`, `frequency_ramp` with
  `rate_hz_per_s`, each with an optional `duration_s`; `fault` with `duration_s` and
  optionally `phases`, `ground`, `resistance_ohm` or `residual_voltage_pu`) and `time_s`, at
  least one period after the start, and two periods when a criterion on a `bus` that uses
  `pre` applies to it (`settling_time` to `"pre"`, `rise_time` and `overshoot`: the voltage
  of a bus has values from the end of the first period, and `pre` is its mean over the
  period before the disturbance; the other metrics need its values only after the
  disturbance: from `from` on, over the last `last_s` of the run for `swing`). The
  device's power is found once (as `attach` does) and given to every case. A disturbance
  of the type `impedance` (no `time_s`; optional `dq_frequencies_hz`, `amplitude`,
  `window_s`, `settle_s`, `tones_per_run`, as for `openkeito.impedance.measure`) is not a
  run: the admittance of the device is measured once, behind a strong grid, of the
  short-circuit ratio max(10, the largest of `scr`) (`measurement_scr`; on a grid on which
  the device is not stable the runs would not reach its operating point, so the order of
  `scr` does not matter), with `out` into `out/impedance/<name>`, and every ratio is judged
  with the impedance of its grid equivalent by the generalized Nyquist criterion
  ([Impedance by perturbation](#impedance-by-perturbation)). Its cases carry the warnings
  of the measurement but W183 and W220, which the perturbation itself causes, and fail
  (criterion `measurement`) when the measurement did not reach a periodic steady state (its
  reason: make `settle_s` longer, lower `amplitude` (too large an amplitude for
  `tones_per_run`), or check that the device is stable on a strong grid).
- **Criteria.** A `metric` on one quantity: `signal` (a control signal, added to the
  outputs), `column` (a column of result.csv) or `bus` (the positive-sequence voltage of a
  bus by the one-period DFT, per unit of the rated voltage of the grid; not for `thd`, which
  needs a waveform such as the column `V(<bus>.a)`); `min`, `max` or
  both; `disturbances` (names) limits it to some cases. The metrics and their windows
  (`from`: `start` or `end` of the disturbance; `pre`: the mean over the period before it):

  | Metric | Fields | Value |
  |---|---|---|
  | `settling_time` | `tolerance`; `target` (`"pre"`, default, or a number), `from` (default `end`) | s until the quantity stays within the tolerance of the target to the end; `inf` (null in JSON) if it never does |
  | `rise_time`, `overshoot` | — | of `step_response` from the start, from `pre` to the mean of the last period |
  | `maximum`, `minimum` | `from` (default `start`), `delay_s` | the largest (smallest) value from then to the end |
  | `overvoltage_duration` | `threshold`; `from`, `delay_s` | s above the threshold |
  | `envelope` | `points` ([s after `from`, level]); `side` (`lower`, `upper`), `interpolation` (`step`, `linear`), `from` (default `start`) | the largest excess outside the curve, 0 inside (so `"max": 0`) |
  | `thd` | `cycles` (default 10), `at` (`end`, or `pre`: ending at the start) | THD of orders 2 to 50 |
  | `swing` | `last_s` (default 0.1) | max − min over the end of the run: a loop that does not settle |
  | `rocof` | `window_s`; `from` (default `start`), `delay_s`, `within_s` | the largest \|q(t + w) − q(t)\|/w over windows that start from then to `within_s` later (default to the end), per second |
  | `pole_slips` | `reference` (`"grid"`, default, or a signal); `from` (default `start`), `delay_s` | the number of pole slips of the angle (a signal in rad, such as `<converter>.theta`) against the reference from then to the end (`metrics.pole_slips`: the crossings, so a swing past π and back is 2; `"max": 0` for none); only of a `signal` |
  | `nyquist_encirclements` | — (no quantity; impedance disturbances only) | the number of zeros of det(I + Z_grid Y_device) in the right half plane (`"max": 0` for stable) |
  | `nyquist_margin` | — (no quantity; impedance disturbances only) | the smallest distance from −1 of an eigenvalue of Z_grid Y_device over the measured frequencies |

  The reference `"grid"` is the internal voltage of the grid equivalent: ω0·t plus its angle
  in the steady state, plus, with a disturbance of its waveform, the change of the signal
  `grid_angle` that drives it, one step earlier (it is written one step ahead), given to
  `pole_slips` as `reference_change_rad`: a phase jump of the source larger than
  `max_step_rad` (100°, say) is judged, as the angle of the converter does not jump with it.
  A signal as the reference is added to the outputs, as the quantity is, and is unwrapped
  with the angle (a jump of more than a quarter of a turn between rows cannot be judged).

- **Sources.** Every criterion has a `source`: `{"kind": "document", "document", "edition",
  "clause"}` (all three non-empty) for a limit taken from a published requirement, or
  `{"kind": "user", "note"}` for a value of one's own. The source covers every number of the
  criterion (limits, tolerance, threshold, points). **OpenKeito ships no thresholds of grid
  codes**: the limits of `examples/grid_test/requirements.json` are example values
  (`kind: user`), not those of any code; write the values and clauses of the requirement
  that applies.
- **Judgement.** A case fails when its run does not complete (`status` other than
  `completed`), when it reports a warning listed in `fail_on_warnings` (W290: the time step
  is too long for the current control of a converter), or when a criterion is outside its
  limits or cannot be evaluated. `suite.rows` (and `suite.csv`) has one row per case and
  criterion, and one per failed run or failing warning: `case, scr, disturbance, criterion,
  metric, quantity, value, min, max, result, reason, source`; `suite.cases` (and
  `suite.json`, `format` `openkeito-suite-result`, [model.md](model.md#output-formats))
  lists each case with its warnings, values and failures. With `out`, the
  runs are in `out/cases/<case>` as those of a batch. The table does not depend on the number
  of jobs, byte for byte, and has no times or paths in it.
- **Validation.** `load_requirements` raises `RequirementsError` and
  `validate_requirements(doc, base)` returns the diagnostics, each with a hint: E510 format
  or version, E511 a field of the file, device, grid, simulation or `scr`, E512 a
  disturbance (its `time_s` included; the `dq_frequencies_hz`, `amplitude`, `window_s`,
  `settle_s` and `tones_per_run` of an impedance disturbance, which has no `time_s`), E513
  an unknown metric, E514 a criterion (quantity, a metric of the impedance with a quantity,
  naming a disturbance of the other kind or with no disturbance of its kind in the file,
  `thd` of a `bus`, `pole_slips` of anything but a `signal`, limits, a `window_s` of
  `rocof` that is not a whole number of rows (when the device is read), fields of its metric, disturbances it names), E515 a criterion
  without a source (or with an empty document, edition, clause or note), E516
  `fail_on_warnings`, E517 a device model that cannot be read, has no such bus, or lacks the
  bus of a criterion or the bus or component of a column `V(<bus>.<phase>)` or
  `I(<component>...)` (`grid_src`, `grid`, `grid_z` and `grid_fault` are those that `attach`
  adds; names may hold `.`: `I(inv.PV1.a)` is a current of the component `inv.PV1`, and
  `V(site.poi.a)` phase a of the bus `site.poi`; a column `V(<node>)` of a node of the
  device, such as `V(n1.x.b)`, is not read as a bus). Unknown fields are errors. A criterion
  that cannot be evaluated (no finite values in its window) fails its case with the reason;
  the other cases are judged.
- **Known limitation.** The voltage of a `bus` (the one-period DFT) and `thd` need a whole
  number of rows per period. With a `time_step_s` that does not divide the period (3e-5 s
  at 50 Hz, for example), every criterion on a bus and every `thd` fails in every case as
  "cannot be evaluated", with the reason (`1 period(s) of 50.0 Hz (0.02 s) is not a whole
  number of rows of 3e-05 s; choose time_step_s (times output_interval_steps) that divides
  it`). The validation does not find this; choose a time step that divides the period.
- **Checks** (`python/tests/test_requirements.py`): the 18 cases of the example run from
  one file and their tables with 8 and 1 jobs are the same bytes; 17 pass, and at SCR 1.2
  the step of −10 % fails `p_recovery` (the converter cannot deliver 0.8 per unit and stays at
  0.63). With the phase-locked loop at 80 Hz (default 20 Hz) the three cases at SCR 1.2
  fail `stable` (swing 0.23 to 1.5 per unit); with a time step of 400 µs every case fails
  with W290; a signal that does not exist fails the runs; a criterion without a source is
  E515; a voltage step at 0.02 s with `settling_time` (to `pre`), `rise_time` and
  `overshoot` on the bus `poi` is E512, and judged without the validation these fail as
  "cannot be evaluated" while the run completes; at 0.02 s `maximum`, `minimum`,
  `envelope`, `overvoltage_duration`, `swing` and `settling_time` to a number judge the bus
  (the minimum is 0.900 per unit); `thd` of a bus is E514, and a bus or column the
  device does not have E517 (the columns `I(inv.PV1.a)` and `V(site.poi.a)` of the converter
  `inv.PV1` at the bus `site.poi` are not, `I(inv.a)` and `V(site.a)` are, and `V(n1.x.b)`
  of a node `n1.x.b` is not). The 18 cases
  take 0.3 s on 8 cores. With a criterion of no slip (`pole_slips` of `G1.theta`, `"max":
  0`) the 18 cases of `grid_forming_requirements.json` judge as without it (all pass, 0
  slips); the machine of H = 2 s, D = 20 with the active current first after a fault of 1 s
  behind SCR 1.2 fails it with 3 slips against the grid, 3 from 0.5 s after the clearing,
  and 2 from then against a `pll` at the point of connection (`test_pole_slips.py`). The
  frequency of the converter of the example follows a ramp of the grid of 1 Hz/s at
  1.027 Hz/s at most (`rocof` over 100 ms, windows that start 0.1 to 0.3 s after the start of
  the ramp, SCR 3). A jump of the phase of the grid of 100° for 0.3 s and a step of its
  frequency of 0.5 Hz are no slip, and the reference follows the source within 1e-9 rad.
  `examples/grid_test/impedance_requirements.json` judges the converter with its
  phase-locked loop at 80 Hz behind ratios of 3, 2, 1.7, 1.6 and 1.5 by its impedance and by
  runs (`test_impedance.py`): the criterion counts no encirclement at 3, 2 and 1.7 (margin
  0.457, 0.186 and 0.044, the last below the example limit of 0.1) and two at 1.6 and 1.5,
  and the runs swing by less than 1e-10 per unit at 1.7 and above and by 0.20 at 1.6 and
  1.5 (5 of the 10 cases pass; the table and the measured matrices are the same bytes with
  8 and 1 jobs).

### Impedance by perturbation

`openkeito scan` gives the impedance of the network without the controls (a converter is an
open circuit there). `openkeito.impedance` measures that of a device with its controls in
the time domain: small sinusoids at its terminals, one run per frequency and axis (or a few
frequencies at once), the DFT of the response, and the 2 × 2 matrices in the rotating frame
from two independent runs (the method, its sources and its errors are in
[numerical-method.md](numerical-method.md#impedance-by-perturbation)):

```python
from openkeito import impedance
from openkeito.gridtest import GridEquivalent, attach

grid = GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=5.0, x_over_r=10.0)
test = attach("examples/grid_test/converter_device.json", "poi", grid, end_time_s=1.0, time_step_s=1e-5)
z = impedance.measure(test.model, "poi", ["PV1"], frequencies_hz=impedance.frequency_grid(10, 1000, 30),
                      jobs=8, out="z")
z.device_impedance(240.0)                   # Z1 of the converter at 240 Hz, ohm (complex)
z.device_impedance(240.0, "negative")       # Z2
z.device_admittance[k]                      # the dq admittance matrix at z.frequencies_hz[k], S
```

- **What is measured.** `measure(model, bus, device, ...)` moves the components named in
  `device` from `bus` to a bus of their own (`<name>_dev`, `name` default `"zscan"`) and
  joins the two by one source per phase. The model must start in the steady state
  (`"initialization": "steady_state"`), unless `amplitude_si` is given. The result holds the
  admittance of the device (`device_admittance`, current into it per voltage at its
  terminals) and the impedance of the rest of the model at `bus` (`network_impedance`), both
  as dq matrices at the dq frequencies `frequencies_hz` (d axis on the voltage at `bus`), and
  gives the sequence impedances from them: `device_impedance(f, "positive")` (Z1) and
  `("negative")` (Z2), `network_sequence_impedance(f, ...)`. Control blocks that measure the
  bus (`measurement`, `three_phase_measurement`) move with the device when their signal
  reaches a component of it (directly or through other blocks); those of the rest of the
  model keep measuring the bus.
- **Frequencies.** `frequencies_hz` are those of the sequence table (Hz in the phases);
  `sequences` (default both) which impedances: positive at f needs the dq frequency f − f₁,
  negative f + f₁. `dq_frequencies_hz` adds dq frequencies for the matrices only. All are
  rounded to multiples of 1/`window_s`; the fundamental has no positive-sequence value; the
  highest frequency in the phases must be below half the sampling rate (`ValueError`
  otherwise). `frequency_grid(start, stop, points, spacing)` spaces them as the scan does.
- **Settings** (`settings` of the result and `impedance.json`): `injection` (`"voltage"`,
  default: a `controlled_voltage_source` in series per phase; `"current"`: an ammeter in
  series and `current_source`s into `bus`, which need format `"0.7"` for their
  `"initialization": "exclude"`), `amplitude` (default 0.01: of the peak phase voltage at
  `bus`, or of the peak current of the device, in the steady state) or `amplitude_si` (V or
  A), `window_s` (default 1 s: the DFT window and the resolution 1/`window_s`), `settle_s`
  (default 0.5 s before it), `time_step_s` (replaces the model's), `tones_per_run`
  (default 1), `baseline` (default true: one more run without perturbation, subtracted from
  the others before the DFT, so that what the steady state has at a measured frequency, the
  harmonics of a switching converter or an unbalance, is not taken for a response),
  `steady_tolerance` (default 0.05: see below), `jobs` (the runs go through `run_batch` in
  chunks of twice the jobs; the result does not depend on them, bit for bit),
  `fundamental_hz` (default: that of a three-phase source or the rated frequency of a
  component). Each run lasts `settle_s` + `window_s`; a run that does not complete raises
  `OpenKeitoError`.
- **Steady state.** `drift` of the result is, per dq frequency, the difference of the
  admittances from the two halves of the window over its norm (NaN below 2/`window_s`).
  Above `steady_tolerance` an `ImpedanceWarning` says that the runs had not settled
  (`unsteady_frequencies_hz`): settle longer, lower `amplitude` (too large an amplitude for
  `tones_per_run`: the floor of the drift rises with both, to 1.3e-2 with eight of 0.35 % and
  3.7e-2 with eight of 1 % per run for a grid-following converter behind a ratio of 5, and to
  9.8e-2 for the grid-forming one behind 10, against 1e-3 or less with one per run), or the
  device is not stable on the network of the model. The method assumes a balanced device, a periodic steady state and, without
  `baseline`, nothing of that steady state at the measured frequencies.
- **Choosing them.** Take a time step of 10 µs for 0.1 % up to 2 kHz (the integration error
  of the run grows as (2πfh)²), an amplitude of 1 % or less (the error of a converter grows
  as its square: 1.4e-4 between 1 % and 0.5 % and 0.44 % between 1 % and 5 %, 9.8e-4 and
  3.1 % at Z1 of 49 Hz), a `settle_s`
  of several times the slowest time constant of the device, and the voltage injection for a
  converter behind a grid equivalent (a current injected at a bus that only inductances hold
  misjudges a converter by 17 % at 1 kHz, whatever the time step). With `tones_per_run` the frequencies of a run
  are grouped so that no product of second or third order (2f_a, f_a ± f_b, 3f_a,
  2f_a ± f_b, f_a ± f_b ± f_c) falls on another of them; lower the amplitude with their number
  (for the grid-following converter, 8 at 1 % each are within 0.11 % of one at a time, 8 at
  0.25 % within 7.0e-5; Z1 and Z2 at `frequency_grid(10, 1000, 30)`, as complex ratios).
- **Output.** `write(out)` (or `out=` of `measure`): `impedance.csv` (`frequency_hz`,
  `Z1mag(device)`, `Z1deg(device)`, `Z1mag(network)`, `Z1deg(network)`, then the same for Z2,
  ohm and degrees, as the columns of `scan.csv`), `impedance_dq.csv` (`frequency_hz` in the
  dq frame, the real and imaginary parts of `Ydd` ... `Yqq` of the device and `Zdd` ...
  `Zqq` of the network), `impedance.json` (the settings, the warnings of the runs by code,
  the frequencies, the condition numbers of the voltage matrices and the drift; `format`
  `openkeito-impedance`, [model.md](model.md#output-formats)) and, with
  matplotlib (drawn without pyplot, so the backend of the process stays),
  `impedance.png` (a Bode plot of Z1 and Z2, or of the dq admittance when no sequence
  impedance was asked for). Every run with perturbation has W220 (it departs from the steady
  state on purpose) and, with the voltage injection, every run W183 (the control blocks of
  the series sources).
- **Stability.** `generalized_nyquist(f, device_admittance, network_impedance)` counts the
  zeros of det(I + Z Y) in the right half plane (`encirclements`; 0 is stable when the device
  is stable on an ideal voltage and the network on its own) and the smallest distance of an
  eigenvalue of Z Y from −1 (`margin`), and warns (`ImpedanceWarning`, with the two
  frequencies) when the angle of the determinant steps by more than 3π/4 between two
  frequencies, or by more than π/2 where it passes nearer the origin than the median of
  |det| (a large step far from the origin, at a weakly damped pole of the device, is not in
  doubt), or does not start near the real axis; `rl_dq(f, r, l, f1)` is the dq impedance of a balanced series R-L (a grid
  equivalent) and `stability_frequencies(h, f1)` the default dq frequencies for it (every
  1 Hz to 200 Hz and 60 above). The device needs to be measured
  once: its admittance does not depend on the network as long as its operating point is
  the same, as `attach` keeps it.
- **Checks** (`python/tests/test_impedance.py`): a passive R-L ∥ C against the frequency
  scan within 6.6e-4 from 10 Hz to 2 kHz at 10 µs (Z1 and Z2, both injections); the
  grid-following converter against its linearized model within 3.5e-4 and 0.010° at 10 µs
  (0.91 % and 0.077° at 50 µs) from 10 Hz to 1 kHz without 45 to 55 Hz, the grid-forming
  converter within 9.6e-4; half the amplitude within 9.8e-4 (1.4e-4 without Z1 from 45 to
  55 Hz); the critical short-circuit
  ratio of the converter with its phase-locked loop at 80 Hz, 1.626 from the measured
  admittance and between 1.625 and 1.627 in runs. The numbers and their derivation are in
  [numerical-method.md](numerical-method.md#impedance-by-perturbation).

## Diagram layout sidecars

`openkeito.layout` generates optional diagram layout sidecar documents
(`"format": "openkeito-layout"`, `"version": "0.1"`) for the browser diagram without
modifying the model format (`"0.7"`) or `conv.model`:

```python
from openkeito.layout import (
    LAYOUT_FORMAT,
    LAYOUT_VERSION,
    empty_layout,
    layout_from_bus_coordinates,
    layout_from_pandapower,
    serialize_layout,
)

sidecar = layout_from_pandapower(net, conv, width=1200.0)
Path("model.layout.json").write_text(serialize_layout(sidecar), encoding="utf-8")
```

- `LAYOUT_FORMAT` (`"openkeito-layout"`) and `LAYOUT_VERSION` (`"0.1"`) name the sidecar
  format, and `empty_layout()` returns an empty document with `circuit` and `controls`
  faces (`{"rails": {}, "items": {}}`).
- `layout_from_bus_coordinates(bus_coords, *, scale=1.0)` maps finite x coordinates (given
  as a number, `(x, y)` sequence, `{"x": ...}` / `{"dx": ...}` mapping, or GeoJSON Point)
  to relative horizontal rail offsets `dx = (x - min_x) * scale` under
  `faces.circuit.rails["bus:<name>"]`. If no finite coordinate is present, it returns
  `empty_layout()`.
- `layout_from_pandapower(net, conv, *, width=1200.0)` reads `net.bus["geo"]` (GeoJSON
  Point) or `net.bus_geodata` (`x`), maps pandapower bus indices through
  `conv.mapping["buses"]` to model bus names (averaging merged buses), and scales their
  horizontal span to `width`.
- `serialize_layout(layout)` serializes the sidecar document as deterministically key-sorted
  JSON with a trailing newline. The browser page reads this file via `Import layout` without
  changing the model JSON (`"0.7"`).

## Line constants

`openkeito.line_constants` computes the series impedance and the shunt admittance per km of
an overhead line from the positions, radii and resistances of its conductors and the
resistivity of the earth, as N×N matrices of its N conductors. `per_km()` writes them as the
`per_km` of a `pi_line` or `bergeron_line` written with `nodes` (format `"0.14"`,
[model.md](model.md#lines-and-coupled-branches-of-n-conductors)):

```python
from openkeito.line_constants import Conductor, line_constants, frequency_table

conductors = [
    # phase (1 to N; 0: a ground wire eliminated), x_m, height_m, outer_radius_m, dc_resistance_ohm_per_km
    Conductor(1, -5.0, 14.0, 0.0125, 0.12),
    Conductor(2, 0.0, 14.0, 0.0125, 0.12),
    Conductor(3, 5.0, 14.0, 0.0125, 0.12),
    Conductor(4, 0.0, 20.0, 0.0045, 0.9),   # the ground wire kept as a fourth conductor
]
c = line_constants(conductors, frequency_hz=50.0, earth_resistivity_ohm_m=100.0)
c.series_impedance_ohm_per_km      # 4 x 4 complex
c.capacitance_f_per_km             # 4 x 4, the nodal (Maxwell) matrix
c.earth                            # "Carson's integral (numerical), 100 ohm m"
line = {"type": "bergeron_line", "name": "LINE1", "length_km": 50.0,
        "nodes": [["b1.a", "b1.b", "b1.c", "gw1"], ["b2.a", "b2.b", "b2.c", "gw2"]],
        "per_km": c.per_km(resistance="modal")}
table = frequency_table(conductors, [50.0, 500.0, 5e3, 5e4])   # Z(f) and j omega C per km
```

- **Conductors.** `Conductor(phase, x_m, height_m, outer_radius_m, dc_resistance_ohm_per_km,
  inner_radius_m=0, relative_permeability=1, gmr_m=None, bundle=1, bundle_spacing_m=0)`.
  `phase` numbers the conductors of the line from 1; conductors with the same number are in
  parallel (they share its voltage and carry its current); `phase=0` is a wire grounded at
  every tower, eliminated. `height_m` is the average height over a span. A bundle has
  `bundle` subconductors on a circle, neighbours `bundle_spacing_m` apart, with a
  horizontal side at the bottom; each has the radius and the resistance given.
- **Series impedance.** For every pair of subconductors,
  Z_ij = Z_int (i = j) + jωμ0/(2π)·ln(D′_ij/d_ij) + ΔZ_ij, with d_ij their distance (the
  radius for i = j), D′_ij the distance to the image of j and ΔZ the earth return.
- **Internal impedance** of a round conductor, solid or a tube, with the return outside
  [Schelkunoff 1934]: with m = √(jωμ/ρ), a = m·r_out, b = m·r_in,
  Z_int = ρm/(2π r_out)·(I0(a)K1(b) + K0(a)I1(b))/(I1(a)K1(b) − I1(b)K1(a)), and
  ρm/(2πr)·I0(a)/I1(a) for a solid conductor; ρ comes from the dc resistance and the cross
  section. The modified Bessel functions are computed in the package (power series and the
  integral K_n(z) = ∫₀^∞ e^(−z cosh t) cosh(nt) dt below |z| = 25, the asymptotic expansions
  above [Abramowitz, Stegun, chapter 9]) for |arg z| ≤ π/4, the sector of a and b (arg π/4)
  and of the real axis in which they are tested; `bessel_i0_i1_k0_k1` refuses other z
  (`ValueError`). With `gmr_m` (the geometric mean radius of a
  stranded conductor) Z_int = R_dc + jωμ0/(2π)·ln(r/GMR), the same at every frequency.
- **Earth return** (`earth`): `"carson"` (the default) evaluates Carson's integral
  ΔZ = jωμ0/π·∫₀^∞ e^(−(h_i+h_j)λ) cos(x_ij λ)/(λ + √(λ² + jωμ0/ρ)) dλ by Gauss–Legendre
  quadrature [Carson 1926]; `"carson_series"` sums Carson's series in k = D′√(ωμ0/ρ) and
  the angle θ of the image [Carson 1926; Dommel, EMTP Theory Book, chapter 4], all terms or
  `series_terms` powers of k, up to k = 5 (`CARSON_SERIES_MAX_K`), the range in which
  Dommel sums the series (beyond it he takes the asymptotic expansion): its terms grow
  before they fall, and measured against the integral the sum keeps 4e-15 at k = 5, 7e-13 at
  10, 9e-9 at 20, 1e-4 at 30 and no digit at 40, where k^i also comes near the overflow of
  a float. Above k = 5 it raises `ValueError` (use `"carson"`; k = 5 is reached by the self impedance
  of a conductor 10 m high over 100 ohm m at about 790 kHz). `series_terms=0`, without the
  powers of k, is the approximation called the "modified" Carson equations in distribution
  engineering [Kersting], which keeps only the first terms of Carson's series (not
  Carson's own formula), and is not limited in k. `"complex_depth"` puts the image at the
  complex depth p = √(ρ/(jωμ0)) [Deri, Tevan, Semlyen, Castanheira 1981], whose authors
  give its difference from Carson's integral as a few percent or less in most cases;
  `"perfect"` is a perfectly conducting earth. The earth has the permeability of free space and no displacement
  current. The series takes the constants that the literature rounds (−0.0386 and
  c₂ = 1.3659315) exactly, (1 − 2γ)/4 and 5/4 − γ + ln 2.
- **Shunt admittance.** The potential coefficients P_ij = ln(D′_ij/d_ij)/(2πε0) over a
  perfectly conducting earth (images), as is usual for overhead lines; C = P⁻¹.
- **Reduction.** With A the matrix that gives the voltages of the subconductors from those
  of the N conductors (1 where a subconductor belongs to a conductor, 0 for a grounded wire),
  Z_N = (Aᵀ Z⁻¹ A)⁻¹ and C_N = Aᵀ P⁻¹ A (Kron's reduction).
- **`per_km(resistance="matrix")`** gives R = Re Z, L = Im Z/ω and C at the frequency of
  the constants. The earth return of an untransposed line gives a resistance matrix that
  couples the modes of L·C, which a `bergeron_line` refuses above 0.1 (E231; 0.46 for the
  line above). `resistance="modal"` keeps of R what is diagonal in the modes,
  W⁻¹·diag(W R Wᵀ)·W⁻ᵀ with the transformation W of the solver: the modal resistances stay,
  the exchange of losses between the modes is dropped, as in every constant-parameter line
  with a real transformation. A `pi_line` takes the full matrix.
- `examples/ground_wire_line.json` is the line above (50 km, `resistance="modal"`).

**Checks** (`python/tests/test_line_constants.py`): Carson's series and the integral agree to
1e-13 (measured: 2e-15) for k from 0.001 to 4 at three angles; the complex depth is within
2.8 % of Carson's integral in the earth-return correction (conductors 10 to 30 m high, 0 to
20 m apart, 1 Hz to 1 MHz, 100 ohm m; the largest difference near k = 0.5); one conductor
over a perfect earth has L = μ0/(2π)·ln(2h/r) and C = 2πε0/ln(2h/r) to rounding; the internal
impedance is R_dc·(1 + (r/δ)⁴/48) + jωμ0/(8π) at 1 mHz and the skin-effect asymptote
(1 + j)ρ/(2πrδ) with the first correction 1/(2|m|r) (to 2 %) at 100 kHz and 10 MHz; the
modified Bessel functions have the tabulated values at 1 and the Wronskian
I0·K1 + I1·K0 = 1/z to 1e-13 from |z| = 1e-8 to 1e3; a grounded wire eliminated is Kron's
reduction of the matrix that keeps it (1e-12), a bundle is its subconductors given one by
one (1e-14) and has the equivalent radius √(r·s) of two subconductors high above the earth
(1e-7); Carson's series is refused above k = 5 and the Bessel functions outside
|arg z| ≤ π/4. With the modified Carson equations the four-wire line of the IEEE 4 Node
Test Feeder [IEEE PES DSAS 2006] (phases 336,400 26/7 ACSR 28 ft high at 0, 2.5 and 7 ft,
the neutral 4/0 6/1 ACSR 24 ft high at 4 ft, with the conductor data of the document,
60 Hz, and 100 ohm m as for every solution of the test feeders [IEEE PES DSAS 2000]) gives
the phase impedance matrix printed in the document to its digits in ohm/mile (every real
and imaginary part within 5.4e-5; the largest, X_bc = 0.42365 printed 0.4236, comes from the
rounded constants of the modified equations); Carson's integral differs from it by
1.2e-3 ohm/mile. The `per_km` of a line of four conductors runs as a
`pi_line`, is refused by a `bergeron_line` (E231) and runs as one with `resistance="modal"`.

References:

- J. R. Carson, "Wave propagation in overhead wires with ground return," Bell System
  Technical Journal, vol. 5, no. 4, pp. 539–554, 1926, doi:10.1002/j.1538-7305.1926.tb00122.x.
- A. Deri, G. Tevan, A. Semlyen, A. Castanheira, "The complex ground return plane: a
  simplified model for homogeneous and multi-layer earth return," IEEE Trans. Power
  Apparatus and Systems, vol. PAS-100, no. 8, pp. 3686–3693, 1981,
  doi:10.1109/TPAS.1981.317011.
- S. A. Schelkunoff, "The electromagnetic theory of coaxial transmission lines and
  cylindrical shields," Bell System Technical Journal, vol. 13, no. 4, pp. 532–579, 1934,
  doi:10.1002/j.1538-7305.1934.tb00679.x.
- H. W. Dommel, *EMTP Theory Book*, as in [numerical-method.md](numerical-method.md#references),
  chapter 4 (line parameters, Carson's series).
- W. H. Kersting, *Distribution System Modeling and Analysis*, CRC Press (the chapter on
  the series impedance of overhead lines: the "modified" Carson equations). The edition and
  the example were not checked; the published matrix of the check above is that of the
  IEEE 4 Node Test Feeder.
- IEEE PES Distribution System Analysis Subcommittee, "IEEE 4 Node Test Feeder," revised
  Sept. 19, 2006 (in `feeder4.zip` of the test feeder resources,
  https://cmte.ieee.org/pes-testfeeders/resources/): the pole configuration, the conductor
  data and the phase impedance matrix of the four-wire line.
- IEEE PES Distribution System Analysis Subcommittee, "Radial distribution test feeders"
  (report approved at the 2000 PES Summer Meeting; "Original Test Feeder Paper" of the same
  resources): the impedance matrices of the solutions assume an earth of 100 ohm m.
- L. M. Wedepohl, "Application of matrix methods to the solution of travelling-wave
  phenomena in polyphase systems," Proceedings of the IEE, vol. 110, no. 12,
  pp. 2200–2212, 1963, doi:10.1049/piee.1963.0314, and D. E. Galloway, W. B. Shorrocks,
  L. M. Wedepohl, "Calculation of electrical parameters for short and long polyphase
  transmission lines," Proceedings of the IEE, vol. 111, no. 12, pp. 2051–2059, 1964,
  doi:10.1049/piee.1964.0331 (the impedance and admittance matrices of a line from the
  arrangement of its conductors, with the earth return and Kron's elimination of ground
  wires).
- M. Abramowitz, I. A. Stegun (eds.), *Handbook of Mathematical Functions*, National Bureau
  of Standards, 1964, chapter 9 (modified Bessel functions).

## Frequency-dependent line

`openkeito.line_constants.fit_line` fits a
[`frequency_dependent_line`](model.md#frequency-dependent-line) (format `"0.15"`) to the
series impedance and the shunt admittance per km at many frequencies: the output of
`frequency_table`, or arrays of one's own.

```python
from openkeito.line_constants import fit_frequencies, fit_line, frequency_table

table = frequency_table(conductors, fit_frequencies())     # 0.1 Hz to 1 MHz, 10 per decade, + 50 Hz and 10 kHz
line = fit_line(table, length_km=50.0)                       # or fit_line((f_hz, z, y), 50.0), arrays F x N x N
line.within_tolerance                                        # errors <= 1e-3, between the points too; delays >= 0.99 length/c
[(m.characteristic_admittance.order, m.propagation.order) for m in line.modes]
component = line.component("LINE1", nodes=[["b1.a", "b1.b", "b1.c"], ["b2.a", "b2.b", "b2.c"]])
```

- **Modes.** One constant real transformation W [J. Marti 1982]: that of L·C at
  `reference_frequency_hz` (default 10 kHz, which must be a point of the table), computed
  as the solver does for a `bergeron_line` (rows of length 1, the slowest mode first).
  Z_k = (W Z Wᵀ)_kk and Y_k = (W⁻ᵀ Y W⁻¹)_kk; `transform_error` is the largest
  |M_jk|/√|M_jj M_kk| of these two matrices over the table, what the constant
  transformation leaves out (0 for one conductor; 0.049 for the three untransposed phases
  of `python/tests/test_fd_line.py`; 0.048 for the three phases of
  `ground_wire_line.json` with the ground wire eliminated, 0.58 with it kept as a fourth
  conductor).
- **Fit.** Yc = √(Y_k/Z_k) and P = A·e^{sτ} with A = exp(−√(Z_k Y_k)·ℓ) are fitted by
  vector fitting [Gustavsen, Semlyen 1999] (`openkeito.rational.vector_fit`: real starting
  poles spaced logarithmically over the band, 20 relocations, unstable poles reflected into
  the left half plane, complex pairs allowed), each with the fewest poles from 0 to
  `max_poles` (default 30) whose error is within `tolerance` (default 1e-3,
  `FIT_TOLERANCE`): relative for Yc, absolute for A (|A| ≤ 1 and small at high frequencies).
  P has no constant when it has poles; a number of poles with |A| > 1 somewhere is passed
  over.
- **Between the points of the table (#340).** The errors, for the choice and in the record
  (`propagation_error`, `characteristic_admittance_error`), are the largest at the points
  *and between them*. There R, L, G/ω and C are interpolated in log f through the six nearest
  points and Yc and A computed from them, at 16 frequencies or more per turn of the phase
  between the two ends of the search of τ, at least 4 in every interval, and around every
  complex pole of the fit. Fits up to 0.39 met the tolerance at the points and could miss it
  between them. No point is added to the table: what the interpolation itself leaves open
  (six points against four, `interpolation_doubt`: below 1e-4 at 10 points per decade on the
  lines tried) is taken off the errors, and above the tolerance it is a warning and
  `within_tolerance` is false. Five points per decade were enough for lines up to 200 km. With
  fewer than five points (close ones counted once, the one at 0 Hz of
  `fit_phase_domain_line` not at all) nothing can be compared, and the doubt is infinite.
  Of points closer together than a quarter of the gaps beside them (50 Hz and the 50.12 Hz
  of 10 points per decade) the interpolation takes one: through both it would multiply the
  rounding of the table by 46, where an even table multiplies it by 1.4 (3.1 at its ends). The fit itself and the check at the points keep every point.
- **A table that is not smooth in a part of the band (#440).** Where a table has a kink,
  noise or too few digits at low frequencies, every number of poles misses the tolerance
  there by about the same, and the largest error over the band says nothing of the rest.
  When Yc misses the tolerance, its number of poles is therefore chosen again: at a point that
  lies off the polynomial through its neighbours by more than 0.1 of the tolerance the
  tolerance is larger by three times the excess (by up to 300 times when no number of poles
  meets that), elsewhere it stays, and no fit is taken that is anywhere further off the table
  than five times the smallest error of the first choice. (That is against the numbers of the
  table. Where these are wrong, the fit can follow a wrong point more closely than before, and
  be further than five times off the line that the table stands for.) The weight of the
  fundamental stays, also when its own point is rough: Yc there is that of the table. On 240
  random lines with kinks of 1e-5 to 1e-3 below 0.5 to 60 Hz the error of Yc above the kink was
  over 1.05e-3 on 58 before, up to 11 %, and on none since. A table that is rough at most of its
  points, the highest frequency among them, is left as it is: it is too coarse, or has too few
  digits, as a whole. So is a fit that is off by more than ten times what the points lie off
  that polynomial. Either it lacks poles, and a larger `max_poles` helps, or the numbers are off
  by an amount that changes gently with the frequency (a slow step or a hump over some points),
  which more poles hardly mend and no warning places: when more poles do not help, doubt the
  table. When the fit then taken still misses the tolerance, the warnings give every rough
  stretch, for Yc and for A apart, up to the smooth points beside it, and the largest error
  everywhere else (`rough_bands_hz` and `errors_away` of the mode), and `within_tolerance` is
  false. A second choice that meets the tolerance, as a few do where the kink is small, gives no
  warning, and `within_tolerance` can be true where it would have been false. Mend the numbers
  there, or start the table above the stretch (end it below, where the stretch is at its top).
  Leaving out the rows of the stretch alone mostly does not help, for the gap is then too wide.
  **A is not chosen this way** and can stay far off: up to 0.45 % above the kink on the lines
  above, but up to 14 % where the attenuation at low frequencies had been put to nearly 0, and
  up to 87 % with wrong numbers in the middle or at the top of the band. Read its error. Three
  limits. A smooth table of fewer than 10 points per decade can still count as rough when
  `max_poles` is 12 or less, and then gets other poles than a choice by the largest error alone
  (with 5 to 7 points mostly; two of the lines tried came out worse, by up to 1.8 times). Where
  the resistance alone is off by 3 to 37 % below a step, Yc above the stretch can come out worse
  than by the largest error alone: 19 of 3593 modes did, all of them outside the tolerance
  either way, by 1.2 to 3.8 times (at 3.8 from 0.74 % to 2.8 %), mostly up to 40 times the
  frequency of the step; `errors_away` shows it. And a wrong number in the row of the
  fundamental alone, where that row stands beside a point of the grid (50 Hz beside 50.12 Hz),
  is not found: Yc then stays off at high frequencies too, with W232 but without the place.
- **Delay.** τ is searched below the phase delay ℓ·Im γ/ω at the highest frequency, on a
  logarithmic grid of shortfalls from 1e-4 to 0.2 and then by golden sections, for the
  smallest error of a fit of 16 poles (or of a constant, for a line without losses), and
  **not below ℓ/c**: no wave is faster than light. A shorter delay can fit the band of an
  overhead line as well, but its front comes too early, which shows above the band. Only
  when no fit with ℓ/c or more meets the tolerance are delays from 1e-5 to 1e-2 below ℓ/c
  tried, and the first that meets it is taken; if none does, the fit with ℓ/c or more stays,
  with the warning. Tables rounded to four or five digits, constants that make the wave a
  little faster than light, and losses that turn no phase can need this. A cable is slower
  than the whole search, and the limit says nothing there.
- **A table faster than light (#368).** Where the wave of the table itself is faster than
  light, the search starts at the delay of the table, and a fit whose delay is below
  0.99·ℓ/c is returned as it is, with a warning and `within_tolerance` false. Holding the
  delay at 0.99·ℓ/c instead makes such fits far worse (on 12 tables 2 % too fast off by up to
  0.98 in the band, where they are within 1.4e-3 as they are). **The JSON does not say it**:
  its `fit` records the errors, which are small, so the validation (W232) is quiet. Read
  `within_tolerance` or the warning when the line is made.
- **Fundamental.** The point at `fundamental_frequency_hz` (default 50 Hz; `None` for no
  weight) has the weight `fundamental_weight` (default 100) in every least-squares problem,
  so that the steady state is close; the errors there are recorded. For the lines of
  `python/tests/test_fd_line.py` the weight brings the errors at 50 Hz from 1e-5 to 3e-4
  down to below 1e-6 (for the three phases and the ground wire 2.8e-8 to 4.0e-7, for all
  four lines 2.4e-8 to 4.9e-7) and moves the largest error over the band by less than 10 %.
- **Warnings.** A fit that misses the tolerance with `max_poles`, or that fails the
  conditions of a passive mode on a dense grid from 1e-3 times the lowest to 1e3 times the
  highest frequency (Re Yc ≤ 0 or |A| > 1 + 1e-9), gives a Python warning; the validation
  repeats both checks on the JSON (W232, W233). The conditions of a passive mode are
  necessary for the passivity of the line, not sufficient (that depends on the admittances
  Yc·(1 ∓ A)/(1 ± A) of the two-port), and nothing is done to enforce passivity. Three more
  warnings are given in Python only: a table that is not smooth in a part of the band (above; it
  comes with a fit that misses the tolerance), a table too coarse between its points, or with
  too few digits (more points per decade, or more digits), and a delay over 1 % shorter than ℓ/c
  (above), mostly from a wrong unit (Z and Y are per km). With all three `within_tolerance` is
  false.
- **dc (#160).** `fit_line` fits the band of the table (from 0.1 Hz with
  `fit_frequencies()`) and nothing holds the value at 0 Hz (the 0 Hz point of
  `fit_frequencies(dc=True)` is for `fit_phase_domain_line`). The dc resistance of the
  fitted line is therefore off: 12.29 Ω for the true 6 Ω of the one conductor of
  `python/tests/test_fd_line.py`, reached about 100 s after a dc voltage is applied;
  11.6 to 13.1 Ω for the three phases and 17.3 to 17.6 Ω with the ground wire as a
  conductor (after 30 s, one phase at a time; numbers in [model.md](model.md#frequency-dependent-line)).
  Transients above about 0.1 Hz and the steady state at 50 Hz do not see it. For dc
  transmission or a long dc component, fit the line with `fit_phase_domain_line` and
  `fit_frequencies(dc=True)` (6.00 Ω on the same line, [below](#line-in-the-phase-domain)).
- `component(name, nodes=..., buses=...)` writes the JSON with `fit`: the length, the band,
  the reference and fundamental frequencies, the errors per mode and `transform_error`.
- `examples/frequency_dependent_line.json` is the three phases of `ground_wire_line.json`
  with the ground wire eliminated (50 km): 8 to 15 poles per function, errors 2e-5 to
  9e-4, next to the same line as a `bergeron_line` with its parameters at 50 Hz.

**Checks** (`python/tests/test_fd_line.py`): vector fitting finds the poles of a rational
function of three real poles and a pair to 1e-10 and the fewest poles within a tolerance;
the fits of one conductor, three untransposed phases, three phases and a ground wire as a
fourth conductor, and three phases with the ground wire eliminated (50 km, 100 ohm m) are
within 1e-3 with at most 16 poles per function, within 2e-3 at 40 points per decade between
the points of the fit, Re Yc > 0 and |A| < 1 on the dense grid, and within 1e-6 at 50 Hz; a lossless table gives a constant
and a delay without poles (to 1e-12); a table without the reference or fundamental
frequency is refused. Short lines from formulas (80 to 300 m, to 30 and 100 MHz) and a cable
are within 1.05e-3 of their exact A between the points, and the delay of an overhead line is
not below ℓ/c, nor more than 1 % below it from a rounded table. In the time domain these lines, energized at one conductor, follow the
solution in the frequency domain (numbers in
[numerical-method.md](numerical-method.md#frequency-dependent-lines)).

References: J. R. Marti 1982, B. Gustavsen and A. Semlyen 1998 and 1999 and A. Semlyen and
A. Dabuleanu 1975, as in [numerical-method.md](numerical-method.md#references). The
solutions in the frequency domain of the tests are Fourier series of a long period
transformed back by an FFT, a form of the numerical Laplace transformation without damping
[Wilcox 1978]; L. M. Wedepohl and D. J. Wilcox 1973 applied such transformations to lines
given in the frequency domain:

- D. J. Wilcox, "Numerical Laplace transformation and inversion," Int. J. Electrical
  Engineering Education, vol. 15, no. 3, pp. 247–265, 1978,
  doi:10.1177/002072097801500309.
- L. M. Wedepohl, D. J. Wilcox, "Transient analysis of underground power-transmission
  systems. System-model and wave-propagation characteristics," Proceedings of the IEE,
  vol. 120, no. 2, pp. 253–260, 1973, doi:10.1049/piee.1973.0056.

## Line in the phase domain

`openkeito.line_constants.fit_phase_domain_line` fits a
[`phase_domain_line`](model.md#phase-domain-line) (format `"0.18"`) to the series impedance
and the shunt admittance per km: no constant transformation, so it holds lines whose modes
change with the frequency (an untransposed double circuit, ground wires over earth of high
resistivity), which `fit_line` leaves out (`transform_error`).

```python
from openkeito.line_constants import fit_frequencies, fit_phase_domain_line, frequency_table

f = fit_frequencies(per_decade=20, include=(50.0,), dc=True)  # 0 Hz, 0.1 Hz to 1 MHz (20 per decade), 50 Hz
table = frequency_table(conductors, f)                        # or (f_hz, z, y), arrays F x N x N
line = fit_phase_domain_line(table, length_km=100.0)
line.within_rule                                              # every condition of the rule below
line.groups, line.poles_per_group, line.travel_times_s        # the modes of each group, its poles, its delay
line.trapped_charge                                           # what an open line keeps of a charge (below)
component = line.component("L", nodes=[[...N nodes...], [...N nodes...]])
```

- **Functions.** At every point of the table Yc = √(Y·Z)·Z⁻¹ and the propagation function of
  the current waves H = exp(−√(Y·Z)·ℓ) (the transpose of that of the voltage waves of
  [Gustavsen, Nordstrom 2008]), from the eigenvectors of Y·Z; the modes are tracked from the
  highest frequency down by the overlap of the vectors of neighbouring points. Y has the
  leakage G = C/T (`leakage_time_constant_s`, default 30 s) [Gustavsen 2008, (14), (17)], with C
  from the first point above 0 Hz, so that the line is defined at dc: every charge on the
  open line leaks away as e^{−t/T}, 2.96 % from 0.1 s to 1 s.
- **The point at 0 Hz.** `line_constants` at 0 Hz gives the dc resistances (no earth
  return, no reactance), and `fit_frequencies(dc=True)` puts 0 Hz first. That point has the
  weight 100 and the fundamental 10 in the fits, and the dc resistance of the fitted line is
  then within 2.8e-7 of the true one, relative to the largest entry (3 phases of 1 and
  50 km, the double circuit of 1 km). Without it, a band from 0.1 Hz gave 2 to 4 times the
  dc resistance in our tests. A table without 0 Hz gets the point by a straight line
  through its two lowest points (`dc_extrapolated`; within 1e-3 for 3 phases of 1 km).
- **Yc.** Poles common to all entries of the upper triangle, relocated by vector fitting
  with the rows of the weighting function of every entry from a QR factorization of its own
  columns [Deschrijver et al. 2008] (`openkeito.rational.common_poles`), entries weighted by
  1/√|Yc_ii·Yc_jj|; the fewest of 8 to 24 poles within 5e-4. This differs from the source:
  [Gustavsen, Nordstrom 2008] identify the poles of Yc from its trace or column by column;
  there is no support in the literature for taking them from all entries at once, so the
  fit records its error instead (`characteristic_admittance_error`, relative to
  √|Yc_ii·Yc_jj|, at most 4.9e-4 in the 60 random lines below).
- **Between the points of the table (#371).** The errors of Yc and H, for the choice and in the
  record, are the largest at the points and between them, from Z and Y interpolated as for
  [`fit_line`](#frequency-dependent-line) (above 0 Hz; the grid from the search of the
  delays, 0.05 of the longest). `interpolation_doubt` is what the table leaves open: above
  1e-3 it is a warning and `within_rule` is false. So it is for a table whose fastest wave is
  over 1 % faster than light at the highest frequency (as with `fit_line`, the JSON does not
  say it: W236 reads the errors).
- **H.** The modes whose delays at the highest frequency differ by less than 0.5 µs (or,
  in the second grouping tried, 0.1 µs) from the next form a group (the idea of [Morched,
  Gustavsen, Tartibi 1999], whose criterion is a phase angle at the top of the band). The
  poles of a group come from its modal functions e^{−γ_k ℓ}·e^{sτ}, and its delay τ is the
  one below the least phase delay of its modes at the highest frequency that gives the least
  error (a logarithmic grid of shortfalls from 1e-5 to 0.05, then golden sections), and **not
  below ℓ/c** (#380): a shorter delay fits the band as well, for the poles make up for it, but
  its front comes too early, which shows above the band. The limit holds for the fastest mode
  of a group; the slower ones differ from the delay of the group by what the poles carry, as
  before. Only when no candidate meets the rule below is the limit lowered, to 0.9999, 0.999
  and 0.99 ℓ/c in turn: with the front exactly at ℓ/c a short line can ask for a correction of
  the passivity far beyond the rule. (`fit_line` lowers it in seven steps; here every step
  tries all the candidates.) A table faster than light keeps its own delay. The
  residues of all groups are then solved together in the phase domain [Gustavsen, Nordstrom
  2008, (8)], dropping the singular values below 1e-6 of the largest. [Gustavsen, Nordstrom
  2008, IV-C] drop small singular values to reduce the number of poles; here they keep the
  residues small, which is our choice: in the double circuit of 200 km over 1000 Ω·m with
  12 poles per group, |R/p| is 0.77 with the cut and 200 without it, and 9e4 with every mode
  in a group of its own (residues that cancel between groups magnify the error of reading
  their delays [Gustavsen 2013]).
- **Passivity.** The Hermitian parts of the two halves of the two-port, (I + H)⁻¹(I − H)·Yc
  and (I − H)⁻¹(I + H)·Yc, are checked on a grid of 60 points per decade from 1e-5 Hz to 100·f_top and 24
  points per resonance of the longest delay τ up to f_top = min(1 MHz, 400/τ); where an
  eigenvalue is negative, a real symmetric conductance shaped by a band-pass filter around
  the violations is added at each end [Gustavsen 2008, V, (24)–(26)], on the diagonal blocks
  only, so that the line still splits the circuit [Deschrijver, Gustavsen, Dhaene 2009]
  (`passivity_correction`, two real poles; outside the travelling waves). A finer grid (60
  points per resonance up to min(10 MHz, 3333/τ), which is 400,000 points at most, so 5 MHz
  at 200 km; 200 per decade from 1e-5 Hz to 1 GHz) is checked afterwards, and the
  correction is made again with the points it finds. Between the points of that grid small
  violations can remain: a separate check of the fit found −5e-14 to −3e-13 S (below 1e-10 of
  Yc(∞)) on 3 of 90 random lines within the rule (6 conductors, 1.2 to 4.2 km), none of
  which grew in 96 runs of 1e5 steps. The correction is a conductance: it adds a loss to
  the charging current of an open line, which is small on a short line, so its error there
  comes from the correction and not from the fit (below). [Gustavsen 2008] also bounds the band
  from below (20), fixes Yc at infinite frequency (21)–(22) and passes H through a low-pass
  filter (23); the fit here does none of these.
- **The rule.** Candidates (the two groupings × 8 to `max_poles` (default 30) poles per
  group × equal weights or weights 1/√min_k|1 − e^{−γ_k ℓ}|) are tried in the order of the
  number of poles, and the first that meets all of these is taken: H within 1e-3
  (absolute, at the points of the table and between them), |R/p| ≤ 10, the open and shorted
  halves at 0 Hz and at the fundamental within 3e-3 (2-norm, relative), the correction at most 1e-5 of ‖Yc(∞)‖, and the trapped charge
  within 1 % of the leakage. Of the candidates that meet it at one limit of the delay, the
  first whose charging current is within 1 % is taken (`charging_error`: the admittance of one
  end with the other open, with the correction, 2-norm, at the points of the table from 5 Hz
  to 1 kHz), or the one with the least error. That is a choice and not a condition: a line
  over 1 % is within the rule without a warning, and the limit of the delay is not lowered for
  it (below, "Limit"). Every number of the rule, and of the grouping (0.5 and 0.1 µs)
  and of the cut of the singular values (1e-6), was set by measurement on lines of our own
  while the fit was developed, not taken from the literature. A number of poles that the
  table does not determine (28 of them on 24 points) is passed over. The keywords
  `grouping_us`, `singular_value_cutoff` and `enforce_passivity` are there to show what each
  part does; the defaults are the rule.
- **Trapped charge.** A line open at both ends after being charged keeps its charge except
  for the leakage. The fit takes the inverse Laplace transform (fixed Talbot contour) of
  the voltages of the open line, V(s) = [2(I + H)⁻¹(I − H)·Yc + 2·Yp]⁻¹·C·ℓ·v, at 0.1 s and
  1 s; `trapped_charge.departure` is ‖M(1 s)·M(0.1 s)⁻¹ − e^{−0.9/T}·I‖₂, the largest
  departure over all directions of the charge from the leakage, and the losses in the
  three-phase direction, with all conductors at one voltage and the least and most over
  all directions are given in %. Without this condition the rule took fits that lost 35 to
  92 % of a charge on 3 phases of 1 to 5 km in a second (found while the rule was set).
- **Outside the rule.** When no candidate meets the rule, the closest is returned (the least
  of the worst ratio to its limit) with a warning that gives the errors, the correction, the
  losses of a trapped charge, the error of the charging current and the shortest delay;
  `within_rule` is false, and the validation of the component gives W236 where an error, the
  correction or the trapped charge recorded in `fit` is above its limit. A fit that is outside
  the rule only for its delay gives no W236: the JSON does not record that reason, so only the
  warning of Python and `within_rule` tell it (as for a table faster than light or too coarse).
  A candidate is passed over when its correction, made with the finer grid, is above
  1e-3 of Yc (100 times the limit of the rule): on some lines of tens to hundreds of metres
  the finer grid finds a violation above the band that asks for a correction of up to many
  times Yc, which all but shorts the line. Only where none is left are fits with a delay
  below 0.99 ℓ/c looked at, always as outside the rule; and where none of these is usable
  either, the one with the least correction is returned with a second warning that gives it.
- `component(name, nodes=..., buses=...)` writes the JSON with `fit` (the record that W236
  reads). The numbers are written in full, the shortest text that reads back to the same
  double. **Keep ten significant digits or more** when the JSON is written by other means:
  the dc resistance of a fitted line moves with the digits of its poles and residues (3
  phases of 1 km: 1.2e-5 with ten digits, 1.5e-3 with eight, 0.17 with six; the double
  circuit of 1 km: 1.6e-4, 9.9e-3 and 1.1, relative to the largest entry).
- One fit takes a few seconds to about 20 s (median 2 s and at most 7.7 s in the random
  lines below; 19 s for a long line of 6 conductors in a separate check, under load), most of it
  the fine grid of the passivity of long lines. A line for which the limit of the delay has to
  be lowered, or whose charging current no candidate brings within 1 %, tries all the
  candidates of a limit and takes several times as long.
- `examples/double_circuit_line.json` energizes one circuit of the untransposed double
  circuit of the tests (100 km, Carson's integral, 100 Ω·m) and shows the voltage induced on
  the other, open one: Yc 18 poles, 3 groups of 12 poles, passive without a correction.

**Checks** (`python/tests/test_pd_line.py`; the exact solutions of the line constants at
complex s and the numerical Laplace inversion with cT = 16 are in
`python/tests/exact_lines.py`; the lines are ours: 3 phases in flat formation with a ground
wire eliminated, and an untransposed double circuit with four-conductor bundles and two
ground wires eliminated, over 100 Ω·m):

- Common poles find the two real poles and the pair of a 2×2 matrix of rational functions
  to 1e-10.
- The fits of 3 phases (1, 2, 5, 50 km) and the double circuit (1, 2, 5, 200 km) meet the
  rule, are passive on the fine grid and give no W236, W237 or W239; between the points of
  the table (37 points per decade) Yc and H are within 2e-3.
- In the solver, against the exact solution (rms in % of the largest value of each column,
  both ends, 1 V behind 300 Ω on one conductor, the rest open): the double circuit of 200 km
  0.028 at 0.2 µs (condition 0.2); 3 phases of 50 km 0.118 at 0.2 µs and 0.651 at 1 µs
  (conditions 0.5 and 1.5), where the `frequency_dependent_line` of `fit_line` on the same
  table gives 0.190 and 0.655.
- A trapped charge (the line charged through 300 Ω and opened at 5 ms, 1 s at
  min(20 µs, τ/1.3)): lost from 0.105 to 0.995 s in the three-phase direction and with all
  conductors at one voltage 2.869 and 3.027 % on 3 phases of 50 km (the fitted functions
  2.903 and 3.075 %), 2.924 and 3.047 % on the double circuit of 200 km (2.963 and 3.083 %);
  the condition is 0.5 point from the functions and from 2.96 %.
- Two-ports of the lines of 5 km and less (5 Hz to 1 kHz, 300 points, three-phase voltages
  at one end): the currents with the far end shorted within 0.059 % and with it open
  (charging) within 0.44 % of the exact ones (conditions 0.2 and 1 %).
- Above the band (1 to 10 MHz) H of 3 phases of 1 and 3 km and of the double circuit of 1 km is
  within 0.1 of the exact one, where delays of 0.971 to 0.990 ℓ/c were off by 0.89 to 1.03. A
  1.2/50 µs surge behind 400 Ω on conductor 1 of the 3 phases of 1 km (400 Ω at the other ends,
  steps of 10 ns) induces the voltages of the exact solution within 0.7 % of their largest
  value at every instant (9 % before).
- Each part of the rule: the dc resistance within 1e-3 with the point at 0 Hz; ten digits
  hold it, six do not; without the correction 3 phases of 50 km are not passive (W237);
  without the cut of the singular values or with every mode in its own group the double
  circuit of 200 km over 1000 Ω·m meets the rule with no candidate of up to 12 poles.
- A line outside the rule (3 phases of 3.8 km over 3000 Ω·m with `max_poles=12`, too few,
  losing 6.1 % more of a trapped charge than the leakage): the warning and W236. Eight random
  lines of a fixed seed
  meet the rule or say how far they are.

On 60 random lines of seeds not used to set the rule (one or two circuits, 1 to 385 km,
10 to 3000 Ω·m, 0 to 2 ground wires): all 60 meet the rule, with H within 9.0e-4, |R/p| at
most 7.4, the correction at most 6.8e-6 of Yc, the departure of a trapped charge at most
0.84 % (median 0.09 %), passive on the fine grid of the fit, and the energization from three
phases bounded over 20,000 steps. The shortest delay is 0.993 ℓ/c. The step of 1 V at
min(1 µs, τ/4) is within 1 % of the exact solution on 23 of the 60 (median 1.30 %, largest
6.7 %, all above 1 % at 68 km or less); at a tenth of that step 35 of these 37 are within 1 %
(median 0.34 %; 1.19 and 1.29 % on lines of 1.5 and 1.2 km). **Short lines need short
steps**: below about 30 km take 0.1 µs or less for fronts. The short-circuit currents of
the lines of 5 km and less (22 lines, three-phase voltages, 5 Hz to 1 kHz) are within
0.07 %, and their charging currents within 1 % except on one (1.07 % at 5 Hz and 0.11 % at
50 Hz, 2.3 km). The cause is the passivity correction: without it the charging currents of
these 22 lines are within 0.12 %. The correction is a conductance (a band-pass with gain left
at 5 Hz) against the small susceptance ωCℓ of a short line. The rule does not see this: its
check of the two-port at 0 Hz and the fundamental is made before the correction.

**Limit: the charging current of short lines (#395).** On 210 random lines (the 60 above and 150 of
other seeds, 90 of 1 to 364 km and 60 of 0.5 to 5 km), 196 meet the rule (194 before the
limit of the delay; three came in, and one of 6 conductors, 540 m over 3000 Ω·m, that had met
it with 0.954 ℓ/c went out: with 0.99 ℓ/c or more its trapped charge is 3.2 % off). Of the 110 lines of 5 km and less, the charging current of three-phase
voltages (5 Hz to 1 kHz) is more than 1 % off on 4 within the rule, up to 1.46 %, the largest
at 5 Hz (16, up to 3.4 %, before a closer candidate was preferred); the short-circuit currents
are within 0.16 %. `charging_error` counts every direction of the voltages and is larger: above
1 % on 18 of the 99 lines within the rule, up to 5.4 %, and on lines of 20 to 500 m it can be
tens of per cent. The cause is the passivity correction, as above. **It is no condition of the
rule**: that would reject these correct lines for what the correction does and not the fit. (A
check of the two-port at 0 Hz and the fundamental with the correction was tried too and not
taken: it does not see 5 Hz.) Where the charging current of a line below about 5 km matters,
read `charging_error`, and compare `admittance(s)` with the line constants at the frequencies
of interest.

**Limit: above the band (#394)** nothing is promised, as with `fit_line`. The limit at ℓ/c takes away
the largest errors there on overhead lines: of the 210, H is off by more than 0.3 between 1 and
10 MHz on 7 (60 before), 3 of them within the rule. It says nothing for a wave slower than
light: a cable, a transposed line, a group of slower modes. Take the table to the highest
frequency that the fronts of the study reach.

References: [Morched, Gustavsen, Tartibi 1999], [Gustavsen, Nordstrom 2008],
[Gustavsen 2008], [Deschrijver, Gustavsen, Dhaene 2009] and [Gustavsen 2013] as in
[numerical-method.md](numerical-method.md#references), and

- D. Deschrijver, M. Mrozowski, T. Dhaene, D. De Zutter, "Macromodeling of multiport systems
  using a fast implementation of the vector fitting method," IEEE Microwave and Wireless
  Components Letters, vol. 18, no. 6, pp. 383–385, 2008, doi:10.1109/LMWC.2008.922585.
- The fixed Talbot contour: J. Abate, W. Whitt, "A unified framework for numerically
  inverting Laplace transforms," INFORMS Journal on Computing, vol. 18, no. 4, pp. 408–421,
  2006, doi:10.1287/ijoc.1050.0137.

## RL ladders

`openkeito.ladder` writes an impedance that depends on the frequency, such as the internal
impedance of a conductor with its skin effect, as resistors and inductors that any model can
hold:

```python
from openkeito.ladder import fit_rl_ladder, skin_effect_ladder

lad = skin_effect_ladder(0.0125, 0.12, length_km=1.0)   # radius m, dc ohm/km; 1 Hz to 1 MHz
lad = fit_rl_ladder(f_hz, z_ohm, dc_resistance_ohm=0.12)  # or a table of one's own
lad.error, lad.within_tolerance, lad.passive               # largest |Z_fit - Z| / |Z|, <= 1e-3, all > 0
lad.sections                                               # [(R_i, L_i), ...]
components = lad.components("Z1", ["a", "b"])              # resistor and inductor components
```

- **Form.** Z(s) = R0 + s·L + Σ R_i·s/(s + R_i/L_i): the dc resistance R0, an inductance L
  and sections of a resistor R_i in parallel with an inductor L_i, all in series: the first
  Foster form, which Foster gave for networks of inductors and capacitors [Foster 1924],
  applied to resistors and inductors as in Guillemin's treatment of RL impedances
  [Guillemin 1957]. Its
  resistance rises and its inductance falls with the frequency, from R0 and L + Σ L_i at dc.
  `components(name, nodes)` writes `<name>.r0`, `<name>.r<k>` and `<name>.l<k>` in parallel
  for section k, and `<name>.l`, joined at the inner nodes `<name>.n<k>`; it refuses a
  ladder with an element that is not positive.
- **Fit.** With R0 given (`dc_resistance_ohm`; otherwise Re Z at the lowest frequency),
  (Z − R0)/s = L + Σ R_i/(s + R_i/L_i) is fitted by vector fitting [Gustavsen, Semlyen 1999]
  (`openkeito.rational.vector_fit`, real starting poles, with a constant) with the weights
  |s|/|Z|, so that the error is relative to |Z|. Every element is positive when the poles
  are real and negative, the residues positive and the constant not negative. The number of
  sections is the smallest (0 to `max_sections`, default 30) whose fit is within
  `tolerance` (default 1e-3, `LADDER_TOLERANCE`) with positive elements; otherwise the
  closest passive fit, or the closest fit at all, with a Python warning (`passive` then
  says whether its elements are positive).
- `skin_effect_ladder(outer_radius_m, dc_resistance_ohm_per_km, length_km, inner_radius_m=0,
  relative_permeability=1, frequencies_hz=None)` fits the internal impedance of a solid or
  tubular round conductor ([`internal_impedance`](#line-constants), Schelkunoff's formula)
  over 1 Hz to 1 MHz with 10 points per decade, with R0 its dc resistance.
- `examples/skin_effect_ladder.json` holds the ladder of 1 km of a conductor of 12.5 mm and
  0.12 ohm/km in a ring of 1 mH and 0.1 µF, next to the same ring with the dc resistance
  and the internal inductance at low frequency: at the ring frequency (15.9 kHz) the
  resistance of the conductor is 0.80 ohm, and its ring decays at 399 1/s against 57 1/s.

**Checks** (`python/tests/test_ladder.py`): the ladders of a solid conductor of 12.5 mm
(0.12 ohm/km), one of 4.5 mm (0.9 ohm/km) and a tube of 10 mm and 4 mm (0.05 ohm/km) have 8, 6
and 8 sections, all positive, within 4.9e-4, 4.8e-4 and 6.8e-4 of |Z| at the points of the
table and within 5.34e-4, 5.21e-4 and 7.08e-4 at 40 points per decade between them, with the dc
resistance exactly and the internal inductance at low frequency within 2e-3. For a solid
conductor Z = R_dc·(x/2)·I0(x)/I1(x) with x² = sτ, τ = µ0 r²/ρ, has the partial fractions
R_dc·(1 + Σ_k sτ/(sτ + j_k²)) at the zeros j_k of J1, an infinite ladder of sections R_k =
R_dc and L_k = R_dc·τ/j_k²; the slowest section of the fit is the first of them within 2 %.
A ladder of three sections is found again from its impedance to 1e-6, and an impedance with
a negative reactance gives a warning. In the time domain, 1 V switched at t = 0 across the
ladder of 1 km of the 12.5 mm conductor (h = 0.5 µs, 2S-DIRK) follows the current
L⁻¹{1/(s·Z(s))} of the exact Z(s) within 1.8e-3 of its final value 1/R_dc (#109 asks for
1 %): the inverse is the numerical Laplace transform along s = c + jω by an FFT [Wilcox
1978] (a period of twice the 5 ms of the run, c·T = 13.8, a spacing of 0.1 µs and Lanczos'
factor). The fit changes the inverse by 1.9e-5; the largest difference is at the first row,
within which the fastest sections (time constants down to 0.03 µs) settle, and from 10 µs on
the run follows the inverse of its own ladder within 1.6e-5, 3.9e-6 and 1.0e-6 at h = 1,
0.5 and 0.25 µs (the trapezoidal rule, whose fast sections ring, within 2.4e-3, 1.7e-4 and
2.2e-6). In the example the ring decays at the rate R/(2L) of the exact formula at its
frequency within 2 % (399 1/s).

References: B. Gustavsen and A. Semlyen 1999 as in
[numerical-method.md](numerical-method.md#references), S. A. Schelkunoff 1934 and D. J.
Wilcox 1978 as above, and

- R. M. Foster, "A reactance theorem," Bell Syst. Tech. J., vol. 3, no. 2, pp. 259–267,
  Apr. 1924, doi:10.1002/j.1538-7305.1924.tb01358.x (the partial fractions of the
  driving-point reactance of a network of inductors and capacitors, as sections in series).
- E. A. Guillemin, *Synthesis of Passive Networks: Theory and Methods Appropriate to the
  Realization and Approximation Problems*, New York: Wiley, 1957 (impedances of resistors
  and inductors, their poles and zeros on the negative real axis, and their Foster and
  Cauer forms).

## Electrolyzer stacks

`openkeito.electrolyzer` gives the steady state of an `electrolyzer_stack`
([model.md](model.md#electrolyzer-stack)) from the component as a model writes it (a
mapping with its fields):

```python
from openkeito import electrolyzer

stack = model["components"][4]                       # the electrolyzer_stack
v = electrolyzer.stack_voltage(stack, 1360.0)        # V at 1360 A
i = electrolyzer.stack_current(stack, 1100.0)        # A at 1100 V
x, y = electrolyzer.power_to_voltage_table(stack, [0.2, 0.5, 1.0, 1.5])
model["controls"].append({"type": "piecewise_linear", "name": "vdc_ref",
                          "input": "p_ref_mw", "x": x, "y": y})
```

- `stack_voltage(stack, current_a, temperature_c=None)`: N u(I/A) of the cell voltage, of
  Ulleberg's form or of the physical Tafel form (the block `tafel` of format `"0.22"`), the
  value the solver computes in the steady state (`test_electrolyzer.py`: the cell voltage
  times the cells within 1e-14, and the current of the simulator at 330 V within 1e-10 of
  `stack_current`).
- `stack_current(stack, voltage_v, temperature_c=None)`: its inverse, by bisection.
- **`temperature_c=`** (every function of this list but the hydrogen ones): evaluates the stack
  at that temperature in °C instead of the `temperature_c` of the stack, which is where its
  `temperature_signal` stands at some time (the signal of a run is a number at each grid
  point). The stack is not changed. In the form of Ulleberg the equation is evaluated at the
  temperature (not 0), and with `reversible_voltage_slope_v_per_c` the reversible voltage is
  u_rev + k·(T − `temperature_c`) as in the component. In the form of `tafel` the values of the
  block stay those at the `temperature_c` of the stack and the temperature goes in kelvin, so
  any temperature above −273.15 °C (0 and below included) is valid
  ([model.md](model.md#electrolyzer-stack); `test_electrolyzer.py`: the
  voltage of the component equals the equations of Pfennig et al. (2025) plus the "+1" within 1e-12
  from 20 to 90 °C, 1.91342 V a cell at 60 °C and 2.4374 A/cm², the current of the simulator at
  a constant temperature signal within 1e-9 of `stack_current`). A stack with both forms or
  with neither raises `ValueError`, as does a value out of range in the block.
- `stack_power` and `hydrogen_mol_per_s` (`faraday_efficiency`·N·I/(2F)).
- `power_to_voltage_table(stack, powers_mw, temperature_c=None)`: the voltages at which the stack takes the
  powers (each ≥ 0), in ascending order, as `x` (MW) and `y` (V) of a `piecewise_linear`
  block that turns a power reference into the reference of a dc-voltage controller; the
  powers are found again from the voltages within 1e-9. The powers are those **of the
  stack**: a rectifier in front of it takes more at its ac terminals (the losses of its
  reactor), so give the rectifier the operating point of the stack's power
  (`power_flow.converter_operating_point(..., dc_power_mw=...)`,
  [below](#operating-points-of-converters)).
- `stack_at_power(stack, power_mw, temperature_c=None)`: the steady state at a power: `current_a`,
  `voltage_v`, `current_density_a_per_cm2`, `cell_voltage_v`, `hydrogen_kg_per_h` and
  `energy_kwh_per_kg` (at the terminals of the stack). `hydrogen_kg_per_h(stack, current_a)`
  and `HYDROGEN_KG_PER_MOL` (2.01588e-3) convert the signal `<name>.h2_mol_per_s` the same
  way.
- `size_stack(like, power_mw, current_density_a_per_cm2, cells_in_series=... | dc_voltage_v=...,
  temperature_c=None)`:
  a copy of the stack `like` (its coefficients and temperature) that takes `power_mw` at
  the current density (at `temperature_c` when given; the copy keeps the `temperature_c` of
  `like`, which in the form of `tafel` is where its values stand): the area P/(N·u(j)·j) for N cells, or for a dc voltage the number of
  cells nearest to it at that density and then the area (`test_electrolyzer.py`: the density
  at the power within 1e-12). The example's stack (600 cells, 0.68 m²) is 1.5 MW at
  0.2007 A/cm². The ratings of the converter and the transformer are not checked: nothing
  warns of an overload, so size them by hand.
- `tafel_coefficients(temperature_c=..., reversible_voltage_v=..., area_resistance_ohm_cm2=...,
  exchange_current_density_a_per_cm2=(i0_a, i0_c), charge_transfer_coefficients=(0.5, 0.5),
  electrons=2.0)`: the fields `temperature_c`, `reversible_voltage_v`, `ohmic_coefficients`,
  `overvoltage_coefficients` and `current_density_coefficients` of a cell whose overvoltage
  is (RT/(nF))·[ln(j/i0,a)/α_a + ln(j/i0,c)/α_c], at that temperature, to use as
  `dict(stack, **coefficients)`. The voltage, the resistance and the exchange current
  densities are numbers at that temperature, from whatever expressions a paper gives. The
  component's cell voltage is higher than the Tafel form by s·log10(1 + i0,eff/j)
  (`test_electrolyzer.py`: that difference within 1e-9 for three sets, 0.01 to 3 A/cm²,
  also with α_a ≠ α_c). Every coefficient is a constant, so the set holds at its
  temperature only: call the function again for another one, or, where the temperature moves,
  give the stack the block `tafel` instead, which holds at every temperature
  ([model.md](model.md#electrolyzer-stack)).

[Tutorial 1](tutorial/01-electrolyzer.md) uses these functions on the example step by step;
[tutorial 2](tutorial/02-electrolyzer-plant.md) maps a published PEM cell and sizes a plant
of 10 MW with it and with the alkaline stack;
[tutorial 3](tutorial/03-electrolyzer-thermal.md) checks a stack whose temperature moves under a
heat balance of control blocks against `stack_voltage(..., temperature_c=T)` at every step.

## Operating points of converters

The `operating_point` of a `grid_following_converter` or a `grid_forming_converter` holds
the voltage and the angle of its bus that a power flow gives for its powers
([model.md](model.md#grid-following-converter)); when they do not agree, the run leaves
the steady state from t = 0 and W220 reports it. For a converter on one bus of a network
that is otherwise linear, `openkeito.power_flow` finds them from the model itself:

```python
from openkeito import power_flow

eq = power_flow.thevenin(model, "ac", without=["REC"])     # the network seen from bus ac
eq.voltage, eq.impedance_ohm, eq.short_circuit_mva
op = power_flow.converter_operating_point(model, "REC", active_power_mw=-1.0)
model["components"][2]["operating_point"] = op               # P, Q, voltage_kv, angle_deg
```

- `thevenin(model, bus, without=[...])`: the open-circuit phase-a voltage (rms phasor, V)
  and the positive-sequence impedance per phase (Ω) at the bus, from two one-step runs of
  the model with an ideal source at the bus (at 1.0 and 0.9 of the rated voltage of a
  converter there). Every component of the phasor solution is included as the model has
  it, with the clocks of the transformers (a Dyn1 turns the voltage by −30°); the converters named in `without` inject
  nothing, the others their operating points. For `examples/electrolyzer.json` it is the
  source referred through the transformer plus the leakage of the transformer within 2e-8
  (`test_power_flow.py`).
- `converter_operating_point(model, converter, active_power_mw=, reactive_power_mvar=)`:
  the two-bus power flow behind that equivalent in closed form (the higher root), with the
  powers injected into the bus (a rectifier's are negative; those not given are taken from
  the converter's `operating_point`). The phasor solution of the model with the result puts
  the bus at its voltage within 1e-9 and its angle within 1e-8° (three powers). A power
  beyond what the network carries raises `ValueError`.
- `dc_power_mw=` instead of `active_power_mw` gives the power of the source behind the
  reactor of a `grid_following_converter` (its signal `p_dc`, here in MW), and the active power at the
  bus is that power less the losses of `reactor_resistance_pu`: a stack on the dc side then
  takes that power at t = 0 within 1e-8 (5.7 kW of losses for 1.5 MW in the example).
- The equivalent assumes a linear network. Two things on the bus are not: a
  `voltage_dependent_load` of constant power is taken at the current of its own operating
  point (on the bus of `examples/electrolyzer.json`, 0.5 MW and 0.3 Mvar of constant power
  put the bus of the phasor solution 1.6 V and 0.09° away from the result,
  `test_power_flow.py`, without a warning); another converter on the bus is a constant
  current, that of its `operating_point` at the voltage written there, so the result holds
  only when that operating point is already the one of the combined power flow.
- When several converters change together or the network has more than one source of
  power that matters, use a power-flow tool ([pandapower](#from-a-power-flow-pandapower),
  [PowSyBl](#from-a-load-flow-powsybl-cgmes)).

## Machine controls

`openkeito.dynamics` writes the governor, the excitation system and the stabilizer of a
`synchronous_machine` as control blocks. Every function takes the name of the machine and the
constants under the symbols of the source, in lower case, and returns a list of blocks;
`add_controls` puts them into a model and connects the machine:

```python
from openkeito import dynamics

dynamics.add_controls(
    model, "G1",
    dynamics.tgov1("G1", r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0),
    dynamics.st1a("G1", ka=210.0, ta=0.02, tc=1.0, tb=5.0, vrmax=6.43, vrmin=-6.0, kc=0.038,
                  stabilizer=True),
    dynamics.pss1a("G1", ks=9.5, t5=1.4, t1=0.154, t2=0.033, vstmax=0.05, vstmin=-0.05))
```

| Function | Model | Output |
|---|---|---|
| `tgov1` | steam turbine and governor TGOV1 | `G1_tm` |
| `ieeeg1` | steam turbine and governor IEEEG1, one shaft | `G1_tm` |
| `steam_nonreheat` | steam turbine without reheat | `G1_tm` |
| `hydro` | hydro turbine with a mechanical hydraulic governor | `G1_tm` |
| `sexs` | simplified excitation system SEXS | `G1_efd` |
| `st1a` | potential-source static exciter ST1A | `G1_efd` |
| `ac1c` | alternator with rectifiers AC1C | `G1_efd` |
| `pss1a` | stabilizer PSS1A with one input | `G1_vs` |

Δω = speed − 1. Powers are in per unit of `rated_power_mva`, Efd and IFD of the field that
gives the rated voltage at no load, s is the Laplace variable. The torque is the power over the
speed.

**Governors** (the gate or valve starts at the value that gives the torque at t = 0):

- `tgov1(r, t1, t2, t3, vmax, vmin, dt=0)`: valve = (Pref − Δω/R)/(1 + s·T1) within VMIN and
  VMAX; P = valve·(1 + s·T2)/(1 + s·T3) − DT·Δω. Droop: Δω = −R·ΔP (with DT, −R·ΔP/(1 + R·DT)).
- `steam_nonreheat(r, tg, tch, pmax, pmin=0)`: P = (Pref − Δω/R)/((1 + s·TG)(1 + s·TCH)), the
  first lag within PMIN and PMAX.
- `ieeeg1(k, t1, t2, t3, uo, uc, pmax, pmin, t4, k1, t5, k3, t6, k5, t7, k7)`: s·valve = (Pref
  − K·(1 + s·T2)/(1 + s·T1)·Δω − valve)/T3 within the rates UC < 0 and UO, the valve within
  PMIN and PMAX; the steam passes the lags T4 to T7 in turn, with the shares K1, K3, K5 and K7
  of the power behind them. Droop: Δω = −ΔP/(K·(K1 + K3 + K5 + K7)). The second shaft (K2, K4,
  K6, K8) and the dead band are left out.
- `hydro(rp, rt, tr, tg, tp, velop, velcl, pmax, pmin, tw, at=1, qnl=0, dturb=0)`: s·gate =
  (Pref − Δω − (RP + RT·s·TR/(1 + s·TR))·gate)/(TG·(1 + s·TP)) within VELCL < 0 and VELOP, the
  gate within PMIN > 0 and PMAX; the head h = (q/gate)², the flow s·TW·q = 1 − h, P = AT·h·(q −
  QNL) − DTURB·gate·Δω. RP is a droop of the gate: Δω = −(RP/AT)·ΔP. The report below calls
  HYGOV the combination of this governor and this turbine. Other descriptions of HYGOV write
  the governor with a filter and a servo behind the gate, so their constants do not carry over
  one by one.
- `agc_gain_per_s` (all four) adds `G1_agc`, the integral of −Δω with this gain, to the
  reference, which brings the frequency of an island back to the rated one. It has the unit of
  `G1_pref_change` (below): per unit of the rated power, for `hydro` of the gate. A hydro turbine
  bears less of it than a steam turbine: with the constants of the test an island settles with
  a gain of 2 per second and loses its frequency with 10.

**Excitation systems** (`tr`: a lag of the measured voltage, VC = VT/(1 + s·TR);
`stabilizer=True` adds `G1_vs` to the voltage error, a name adds that signal):

- `sexs(k, ta, tb, te, emin, emax)`: Efd = K/(1 + s·TE)·(1 + s·TA)/(1 + s·TB)·(Vref − VC + VS)
  within EMIN and EMAX. `ta` is the time constant TA in seconds. Data in the form of `ExcSEXS`
  of the CIM (IEC 61970-302) give the ratio `tatb` = TA/TB instead: `ta` = `tatb`·`tb`. The
  proportional-integral stage of `ExcSEXS` is not part of `sexs`.
- `st1a(ka, ta, vrmax, vrmin, kc, tc, tb, tc1, tb1, vamax, vamin, vimax, vimin, kf, tf, klr,
  ilr)`: VI = Vref − VC + VS − VF within VIMIN and VIMAX; VA = KA/(1 + s·TA)·(1 + s·TC)(1 +
  s·TC1)/((1 + s·TB)(1 + s·TB1))·VI within VAMIN and VAMAX; Efd = VA − KLR·max(IFD − ILR, 0)
  within VT·VRMIN and VT·VRMAX − KC·IFD; VF = s·KF/(1 + s·TF)·Efd.
- `ac1c(ka, ta, vamax, vamin, vrmax, vrmin, te, ke, kd, kc, kf, tf, e1, se1, e2, se2, vfemax,
  vemin, tc, tb)`: VA = KA/(1 + s·TA)·(1 + s·TC)/(1 + s·TB)·(Vref − VC + VS − VF) within VAMIN
  and VAMAX, VR the same within VRMIN and VRMAX (the limits that published block diagrams of
  AC1C call EFEMIN and EFEMAX, at the same place); s·TE·VE = VR − VFE with VFE = KD·IFD + (KE +
  SE(VE))·VE, VE above VEMIN and, with VFEMAX, below the voltage at which VFE is VFEMAX (a
  table of 401 points); VF = s·KF/(1 + s·TF)·VFE; Efd = FEX(IN)·VE with IN = KC·IFD/VE and FEX
  = 1 − IN/√3 up to IN = √3/4, √(3/4 − IN²) up to 3/4, √3·(1 − IN) up to 1 (0.577, 0.433 and
  1.732 in the usual rounded form). SE(VE) = A·e^(B·VE) through SE1 at E1 and SE2 at E2.
- The limits by under- and overexcitation limiters are not part of `st1a` and `ac1c`.

**Stabilizer**: `pss1a(ks, t5, t1, t2, t3, t4, t6, a1, a2, vstmax, vstmin, signal="speed")`: VS
= KS·s·T5/((1 + s·T6)(1 + s·T5)(1 + A1·s + A2·s²))·(1 + s·T1)(1 + s·T3)/((1 + s·T2)(1 +
s·T4))·input within VSTMIN and VSTMAX; the input is Δω or, with `signal="power"`, the active
power.

- **References.** `G1_vref` and `G1_pref` are the values that hold the operating point at t = 0
  (`initial_value` blocks) plus `G1_vref_change` and `G1_pref_change`, constants 0: replace one
  of them by a block of the same name (a `step`, a `time_series`) for a set point that moves.
  `G1_pref_change` is in per unit of the rated power, for `hydro` of the gate: at the rated
  speed +0.01 moves the power (the gate) by 0.01, whatever the droop. Where Pref itself has
  another unit the change is converted: Pref of `hydro` is RP times the gate, that of `ieeeg1`
  the power over K1 + K3 + K5 + K7.
- **Limits** of a lag or an integrator hold its state (no wind-up). A limit that the operating
  point is beyond moves it at once: give limits that hold the start.
- A time constant of 0 leaves its lag or lead-lag out where the model allows it; constants out
  of range are a `ValueError`. The blocks need format version `"0.8"`, to which `add_controls`
  raises an older model.
- `openkeito.transition` adds its own typical controls; a machine that already has the signals
  of this module keeps them there.

**Saturation** (format `"0.20"`, [model.md](model.md#magnetic-saturation)): the field
`saturation` of a machine takes points of its open-circuit curve.

- `saturation_curve(asat=, bsat=, psi_t1=)` gives them for ψ_I = Asat·e^(Bsat(V − ψ_T1)) above
  ψ_T1 (Kundur's form; the book is not checked): the first point on the air-gap line at ψ_T1,
  the others on the exponential. `saturation_curve(s10=, s12=)` gives them for the saturation
  factors S(1.0) and S(1.2), with ψ_I = B(V − A)² above A (it needs S(1.2) > 1.2 S(1.0)). The
  points after the first are at `voltages`, by default the multiples of 0.05 above the first
  point up to 1.5; the result is the value of `"open_circuit_curve"`. Points whose ψ_I/V
  decreases (which the machine refuses with E284) are a `ValueError`: ψ_I/V of the exponential
  form decreases below V = 1/Bsat, so a small Bsat (below 1/ψ_T1) needs `voltages` above it.
- `saturation_factor(saturation, psi)` is Ks of the air-gap flux ψ as the machine computes it
  (the monotone cubic of ψ_I/V between the points), and
  `openkeito.transition.machine_inputs` gives the field voltage of a saturated machine as it
  starts with it.
- Between the points the machine follows the cubic, not the form the points come from: for
  the points of `saturation_curve(asat=0.031, bsat=6.93, psi_t1=0.8)` ψ_I differs from the
  exponential by at most 2.8e-4 of it between 0.9 and 1.45, by 2.9e-2 between 0.85 and 0.9
  (after the jump of that form at ψ_T1) and by 7.2e-3 between 1.45 and 1.5;
  `saturation_curve(s10=0.1, s12=0.4)` has S(1.0) and S(1.2) within 1e-12.
  ([test_saturation.py](../python/tests/test_saturation.py), which also checks
  `machine_inputs` against the run within 1e-9.)

Checked in `test_dynamics.py`: every model keeps the steady state for 3 s at 100 µs without
W220, on a source that holds the angle (the speed within 5.3e-7, the terminal voltage within
2.8e-6) and, under the trapezoidal rule, in an island (2.2e-7 and 4.8e-6). In an island nothing
holds the angle, and W220 under the default method 2S-DIRK is the error of that method for the
step, not a movement of the controls: the speed is off by 9e-6 at 100 µs, a quarter per halving
of the step, and the sum of it in the angle passes the 1e-3 of W220 within a second. With
`"method": "trapezoidal"` W220 does not appear at 100 µs either; with 2S-DIRK a run of 3 s
stays below it at 25 µs. The AGC brings the frequency back after a load step of 2 % with all
four governors. After a load step of 5 %
the frequency is that of the droop, Δf = R·ΔP·f0, within 6e-4 (0.149917 Hz against 0.15 Hz for
TGOV1; the rest is the change of the stator losses). The step responses of the blocks agree
with their transfer functions within 1e-6 of the largest change at 100 µs (2.4e-6 for the
linearized hydro turbine), AC1C through its ceiling with a separate integration of its
equations within 3e-6, and the voltage of a machine at no load after a step of the reference
with the linear equations of its d axis and SEXS within 1.2e-4 of the step.

Sources: IEEE Power & Energy Society, *Dynamic Models for Turbine-Governors in Power System
Studies*, technical report PES-TR1, January 2013 (TGOV1: figure 2-1; IEEEG1: figure 2-3 and
appendix A; the hydro governor and turbine: figures 4-3 and 4-15; the functions were written
from these figures). IEEE Committee Report, "Dynamic models for steam and hydro turbines in
power system studies," *IEEE Trans. Power Apparatus and Systems* PAS-92(6), 1904–1915, 1973,
doi:10.1109/TPAS.1973.293570 (the origin of IEEEG1). P. Kundur, *Power System Stability and
Control*, McGraw-Hill, 1994, section 9.2 (the turbine without reheat; not checked against the
book). IEEE Std 421.5-2005, doi:10.1109/IEEESTD.2006.99499 (ST1A, PSS1A) and IEEE Std
421.5-2016, doi:10.1109/IEEESTD.2016.7553421 (AC1C): the order of the blocks and the places of
the limits agree with published block diagrams of the three models; they were not checked
against the text of the standards, and the formula of FEX was not checked against either. SEXS
is not in IEEE Std 421.5; its equations are those in common use, without an original source
that was checked.
