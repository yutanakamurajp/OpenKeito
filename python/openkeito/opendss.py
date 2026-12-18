"""Conversion of an OpenDSS circuit and its power flow into an OpenKeito model.

The circuit is compiled and solved by the OpenDSS engine of DSS-Python
(the optional dependency ``openkeito[opendss]``), and the elements and the
solution are read from the engine: nothing parses the ``.dss`` text. The
model starts from the steady state of that power flow
(``"initialization": "steady_state"``): the components are chosen so that
the phasor solution of the EMT model is the power flow.

- Vsource (three-phase, bus2 at ground): ``three_phase_source`` behind the
  3x3 impedance of its Yprim.
- Line: ``pi_line`` of N conductors with one section (no capacitance:
  ``coupled_rl``; no inductance, as a switch: one ``resistor`` per
  conductor). A conductor open at one end has that end on a node of its own.
- Transformer of two to eight windings (one to three phases), voltage
  regulators: one single-phase ``transformer`` per phase with as many
  windings (three or more, also the center-tap transformers of single-phase
  three-wire service: the short-circuit impedance of every pair, from
  XscArray and the %R of the windings; a negative branch of the star
  equivalent is accepted, a set that is not passive raises
  ``ConversionError``). The taps of the power flow
  are in the rated voltages (regulators stay at them). The magnetizing
  branch and the anti-float shunts are measured from the engine (Yprim with
  and without them) and written as branches outside the transformers; the
  neutral impedance of a wye winding (Rneut, Xneut) as one to ground.
- Load: per branch the constant admittance that draws the power-flow current
  at the power-flow voltage; a load with negative power as current
  injections.
- Capacitor, shunt Reactor: the branches of their Yprim. Series Reactor:
  ``coupled_rl``.
- PVSystem, Storage, Generator, Isource: per conductor the power-flow
  current as a current source.
- Controls (RegControl, CapControl, InvControl, ...) stay at the operating
  point; protection (Fuse, Recloser, Relay) is left out; both are named in
  the warnings. Elements that cannot be represented raise
  ``ConversionError`` with the list of what to change.

Node k of OpenDSS bus ``650`` becomes ``650.a``, ``650.b``, ``650.c`` for
k = 1, 2, 3 and ``650.n<k>`` for k >= 4; node 0 is gnd. A bus with three
phase nodes is therefore a model bus (``fault``, ``place``).

Example::

    import openkeito
    from openkeito.opendss import from_opendss
    conv = from_opendss("IEEE13Nodeckt.dss", end_time_s=0.2)
    result = openkeito.run(conv.model)
    conv.compare(result)["max_abs_dv_pu"]
"""

from __future__ import annotations

import cmath
import itertools
import math
import os
import re
from collections import defaultdict
from dataclasses import dataclass, field
from typing import Any

from . import _version
from .convert import Conversion, ConversionError, model_document, phasors, summarize

__all__ = ["Conversion", "ConversionError", "OpenDSSConversion", "from_opendss", "node_name",
           "FROZEN_CONTROLS", "PROTECTION", "METERS", "INJECTIONS"]

#: Controls that stay at the operating point of the power flow.
FROZEN_CONTROLS = {"regcontrol", "capcontrol", "invcontrol", "expcontrol", "storagecontroller", "gendispatcher",
                   "swtcontrol", "esppvcontrol", "upfccontrol"}
#: Protection that the model leaves out (add switches and controls yourself).
PROTECTION = {"fuse", "recloser", "relay"}
#: Meters, which do not change the circuit.
METERS = {"energymeter", "monitor", "sensor", "fmonitor"}
#: Elements written as the current injections of the power flow.
INJECTIONS = {"pvsystem", "storage", "generator", "isource", "windgen"}

#: Length units of OpenDSS (index of ``Lines.Units``) in km.
_UNIT_KM = {1: 1.609344, 2: 0.3048, 3: 1.0, 4: 1e-3, 5: 0.3048e-3, 6: 0.0254e-3, 7: 1e-5, 8: 1e-6}
_NAME = re.compile(r"[^A-Za-z0-9_.-]")
_MODEL_VERSION = "0.14"  # N-conductor pi_line and coupled_rl (``nodes``)
_MODEL_VERSION_N_WINDINGS = "0.22"  # transformer of three or more windings (``short_circuit``)


def node_name(bus: str, node: int) -> str:
    """Model node of node ``node`` of the (model) bus ``bus``: 0 is gnd,
    1, 2, 3 the phases a, b, c, k >= 4 ``<bus>.n<k>``."""
    if node == 0:
        return "gnd"
    if 1 <= node <= 3:
        return f"{bus}.{'abc'[node - 1]}"
    return f"{bus}.n{node}"


@dataclass
class OpenDSSConversion(Conversion):
    """A ``Conversion`` with the power flow per node.

    node_power_flow: {model node: (phasor in V rms, base voltage in kV,
    line to neutral)}. element_currents: {element: [(model node, current
    into the element in A rms)]}, the terminal currents of the power flow.
    element_admittances: {element: ([model node of each terminal conductor],
    Yprim in S)} of the linear elements (lines, transformers, capacitors,
    reactors) as the engine had them at the power flow. islands: the model
    nodes without a path to ground, held by a large resistance.
    """

    node_power_flow: dict[str, tuple[complex, float]] = field(default_factory=dict)
    element_currents: dict[str, list[tuple[str, complex]]] = field(default_factory=dict)
    element_admittances: dict[str, tuple[list[str], list[list[complex]]]] = field(default_factory=dict)
    islands: set[str] = field(default_factory=set)

    def compare(self, result: Any) -> dict[str, Any]:
        """Node voltages of the power flow against the steady state of a run
        (its initialization phasors): the largest differences of magnitude,
        angle and complex voltage, in per unit of each node's base voltage,
        and one row per node. Nodes of islands (``islands``) are compared by
        their line-to-line voltages within the island instead."""
        ph = phasors(result)
        rows = []
        for node, (v_pf, kv) in self.node_power_flow.items():
            v = ph.get(f"V({node})")
            if v is None:
                continue
            base = kv * 1e3 if kv > 0 else max(abs(v_pf), 1.0)
            dva = 0.0
            if abs(v_pf) > 1e-3 * base and abs(v) > 0:
                dva = (math.degrees(cmath.phase(v) - cmath.phase(v_pf)) + 180.0) % 360.0 - 180.0
            rows.append({
                "node": node, "island": node in self.islands,
                "vm_pu_power_flow": abs(v_pf) / base, "vm_pu_emt": abs(v) / base,
                "va_degree_power_flow": math.degrees(cmath.phase(v_pf)), "va_degree_emt": math.degrees(cmath.phase(v)),
                "dv_pu": (abs(v) - abs(v_pf)) / base, "dva_degree": dva, "dv_complex_pu": abs(v - v_pf) / base,
            })
        if not rows:
            raise ValueError("the result has no node voltage phasors: run with outputs='buses' and "
                             "initialization 'steady_state'")
        # Islands: line-to-line voltages between the nodes of each island bus.
        by_bus: dict[str, list[dict[str, Any]]] = defaultdict(list)
        for r in rows:
            if r["island"]:
                by_bus[r["node"].rsplit(".", 1)[0]].append(r)
        for nodes in by_bus.values():
            for i, a in enumerate(nodes):
                for b in nodes[i + 1:]:
                    va, vb = ph[f"V({a['node']})"], ph[f"V({b['node']})"]
                    pa, pb = self.node_power_flow[a["node"]][0], self.node_power_flow[b["node"]][0]
                    base = self.node_power_flow[a["node"]][1] * 1e3 * math.sqrt(3)
                    d = abs((va - vb) - (pa - pb)) / base if base > 0 else 0.0
                    a["dv_line_to_line_pu"] = max(a.get("dv_line_to_line_pu", 0.0), d)
                    b["dv_line_to_line_pu"] = max(b.get("dv_line_to_line_pu", 0.0), d)
        fixed = [r for r in rows if not r["island"]] or rows
        out = {
            "max_abs_dv_pu": max(abs(r["dv_pu"]) for r in fixed),
            "max_abs_dva_degree": max(abs(r["dva_degree"]) for r in fixed),
            "max_abs_dv_complex_pu": max(r["dv_complex_pu"] for r in fixed),
            "nodes": rows,
        }
        isl = [r.get("dv_line_to_line_pu", 0.0) for r in rows if r["island"]]
        if isl:
            out["max_island_dv_line_to_line_pu"] = max(isl)
        return out


def _engine() -> Any:
    try:
        from dss import DSS
    except ImportError as e:  # pragma: no cover - depends on the environment
        raise ImportError("openkeito.opendss needs DSS-Python, the OpenDSS engine for Python: "
                          'python -m pip install "openkeito[opendss]" (or dss-python)') from e
    return DSS.NewContext()


def _complex(values: Any) -> list[complex]:
    v = list(values)
    return [complex(v[2 * k], v[2 * k + 1]) for k in range(len(v) // 2)]


def _matrix(values: Any, n: int) -> list[list[complex]]:
    c = _complex(values)
    return [c[i * n:(i + 1) * n] for i in range(n)]


def _inverse(a: list[list[complex]]) -> list[list[complex]]:
    import numpy as np

    return np.linalg.inv(np.array(a, dtype=complex)).tolist()


class _Names:
    """Unique component and bus names."""

    def __init__(self) -> None:
        self.used: set[str] = set()

    def unique(self, name: str) -> str:
        base = _NAME.sub("_", name) or "x"
        out, k = base, 2
        while out in self.used:
            out = f"{base}_{k}"
            k += 1
        self.used.add(out)
        return out


def from_opendss(
    dss_file: str | os.PathLike[str] | None = None,
    *,
    commands: list[str] | tuple[str, ...] = (),
    time_step_s: float = 5e-5,
    end_time_s: float = 0.1,
    method: str = "2s-dirk",
    outputs: list[dict[str, Any]] | str = "buses",
    output_interval_steps: int = 1,
    run_power_flow: bool = True,
    tolerance: float = 1e-10,
    max_iterations: int = 100,
    island_resistance_ohm: float = 1e8,
    name: str | None = None,
) -> OpenDSSConversion:
    """Compiles and solves an OpenDSS circuit and converts it and its power
    flow into an OpenKeito model.

    dss_file: the ``.dss`` file to compile (redirected files are found from
    its folder); or None, when ``commands`` define the circuit. commands:
    OpenDSS commands run after the compile, in order (``"Set
    MaxControlIter=30"``, ``"New PVSystem.pv1 ..."``).
    run_power_flow: solve with the circuit's controls (default), then switch
    the controls off and solve again with ``tolerance`` (per unit voltage
    change between iterations) and ``max_iterations``, so that the residual
    of the iterations goes and the taps and capacitor states stay. With
    False, the commands must have solved the circuit, and that solution is
    used as it is.
    outputs: "buses" (default) records the voltage of every node of the
    circuit, "all" also the currents of the lines and transformers; or a
    list of model outputs.
    island_resistance_ohm: resistance from each node of an island (nodes
    without a path to ground, such as the side of a delta-delta transformer)
    to ground. It is a load of 3V²/R on the island (V line to line), which
    the power flow does not have: with 1e8 ohm the voltages outside a
    34.5 kV island of 2 MW moved by 1.5e-7 pu in the tests; raise it for
    islands of higher voltage.

    The engine is a context of its own; the working directory is restored
    after the compile. Only the snapshot solution mode is converted.
    """
    dss = _engine()
    cwd = os.getcwd()
    try:
        if dss_file is not None:
            path = os.path.abspath(os.fspath(dss_file))
            if not os.path.isfile(path):
                raise FileNotFoundError(path)
            dss.Text.Command = f'compile "{path}"'
            os.chdir(cwd)
        for command in commands:
            dss.Text.Command = command
            os.chdir(cwd)
    finally:
        os.chdir(cwd)
    ckt = dss.ActiveCircuit
    if ckt is None or not ckt.Name:
        raise ConversionError(["no circuit: give a .dss file or commands that define one"])
    if int(ckt.Solution.Mode) != 0:
        raise ConversionError([f"the solution mode is {ckt.Solution.ModeID}: only snapshot is converted "
                               "(Set Mode=Snapshot)"])
    if run_power_flow:
        ckt.Solution.Solve()
        if not ckt.Solution.Converged:
            raise ConversionError(["the power flow did not converge with the circuit's controls; fix the circuit "
                                   "or pass commands such as 'Set MaxIterations=100' and 'Set MaxControlIter=30'"])
        dss.Text.Command = "Set ControlMode=OFF"
        dss.Text.Command = f"Set Tolerance={tolerance:g}"
        dss.Text.Command = f"Set MaxIterations={int(max_iterations)}"
        ckt.Solution.Solve()
    if not ckt.Solution.Converged:
        raise ConversionError(["the power flow did not converge (or the circuit was not solved); fix the circuit "
                               "or raise max_iterations"])
    return _convert(dss, time_step_s=time_step_s, end_time_s=end_time_s, method=method, outputs=outputs,
                    output_interval_steps=output_interval_steps, island_resistance_ohm=island_resistance_ohm,
                    name=name)


def _convert(dss: Any, *, time_step_s: float, end_time_s: float, method: str, outputs: Any,
             output_interval_steps: int, island_resistance_ohm: float, name: str | None) -> OpenDSSConversion:
    ckt = dss.ActiveCircuit
    f = float(ckt.Solution.Frequency)
    w = 2 * math.pi * f
    problems: list[str] = []
    assumed: dict[str, list[str]] = defaultdict(list)
    names = _Names()
    names.used.add("gnd")

    # Buses and nodes ---------------------------------------------------------
    bus_of: dict[str, str] = {}
    for bus in ckt.AllBusNames:
        b = bus.lower()
        m = names.unique(b if b != "gnd" else "gnd_bus")
        if m != b:
            assumed["bus names changed to fit the model's names"].append(f"{b} -> {m}")
        bus_of[b] = m

    def node(bus: str, k: int) -> str:
        return node_name(bus_of[bus.split(".")[0].lower()], k)

    volts = dict(zip((n.lower() for n in ckt.AllNodeNames), _complex(ckt.AllBusVolts)))
    node_pf: dict[str, tuple[complex, float]] = {}
    node_map: dict[str, str] = {}
    for n, v in volts.items():
        bus, k = n.rsplit(".", 1)
        ckt.SetActiveBus(bus)
        model_node = node(bus, int(k))
        node_map[n] = model_node
        node_pf[model_node] = (v, float(ckt.ActiveBus.kVBase))

    def vnode(n: str) -> complex:
        if n == "gnd":
            return 0j
        return node_pf[n][0] if n in node_pf else 0j

    def terminals(e: Any) -> list[list[str]]:
        nc = e.NumConductors
        order = list(e.NodeOrder)
        return [[node(b, int(order[t * nc + k])) for k in range(nc)] for t, b in enumerate(e.BusNames)]

    # Elements -----------------------------------------------------------------
    components: list[dict[str, Any]] = []
    elements: list[dict[str, Any]] = []
    element_currents: dict[str, list[tuple[str, complex]]] = {}
    element_admittances: dict[str, tuple[list[str], list[list[complex]]]] = {}
    ground_shunts: list[dict[str, Any]] = []  # anti-float and the like: dropped on islands
    aliases: dict[str, str] = {}  # node -> gnd (solidly grounded neutrals)
    frozen: dict[str, list[str]] = defaultdict(list)
    transformer_shunts: list[tuple[str, str, list[str], list[list[complex]]]] = []

    def add(element: str, comps: list[dict[str, Any]], term: list[list[str]]) -> None:
        if not comps:
            return
        components.extend(comps)
        buses = sorted({n.rsplit(".", 1)[0] for t in term for n in t if n != "gnd" and n in node_pf})
        entry: dict[str, Any] = {"element": element, "name": element.split(".", 1)[1],
                                 "component": comps[0]["name"], "type": comps[0]["type"], "buses": buses}
        if len(comps) > 1:
            entry["components"] = [c["name"] for c in comps]
        elements.append(entry)

    def shunt(cname: str, a: str, b: str, y: complex, out: list[dict[str, Any]], element: str) -> None:
        """Admittance y (S) between a and b as resistor || inductor or capacitor."""
        if a == b or y == 0:
            return
        g, bsh = y.real, y.imag
        tiny = 1e-12 * abs(y)
        if g < -tiny:
            problems.append(f"{element}: a branch of negative conductance ({g:.3g} S) between {a} and {b}")
            return
        if g > tiny:
            out.append({"type": "resistor", "name": names.unique(f"{cname}_r"), "nodes": [a, b],
                        "resistance_ohm": 1.0 / g})
        if bsh < -tiny:
            out.append({"type": "inductor", "name": names.unique(f"{cname}_l"), "nodes": [a, b],
                        "inductance_h": -1.0 / (w * bsh)})
        elif bsh > tiny:
            out.append({"type": "capacitor", "name": names.unique(f"{cname}_c"), "nodes": [a, b],
                        "capacitance_f": bsh / w})

    def branches(cname: str, nodes: list[str], y: list[list[complex]], out: list[dict[str, Any]],
                 element: str, *, to_ground: list[dict[str, Any]] | None = None) -> None:
        """The admittance matrix y over nodes as branches: -y_ij between i
        and j; to ground -y_i,gnd (when gnd is one of the nodes) plus the row
        sum (what the element connects to ground inside)."""
        uniq = list(dict.fromkeys(nodes))
        ix = [uniq.index(n) for n in nodes]
        m = [[0j] * len(uniq) for _ in uniq]
        for a in range(len(nodes)):
            for b in range(len(nodes)):
                m[ix[a]][ix[b]] += y[a][b]
        scale = max((abs(x) for row in m for x in row), default=0.0)
        g = uniq.index("gnd") if "gnd" in uniq else None
        for i, a in enumerate(uniq):
            if a == "gnd":
                continue
            for j in range(i + 1, len(uniq)):
                if j != g and abs(m[i][j]) > 1e-14 * scale:
                    shunt(f"{cname}_{a}_{uniq[j]}", a, uniq[j], -m[i][j], out, element)
            yg = sum(m[i]) - (m[i][g] if g is not None else 0j)
            if abs(yg) > 1e-14 * scale:
                shunt(f"{cname}_{a}_gnd", a, "gnd", yg, to_ground if to_ground is not None else out, element)

    def injections(cname: str, term: list[str], currents: list[complex]) -> list[dict[str, Any]]:
        out = []
        for k, n in enumerate(term):
            i = currents[k]
            if n == "gnd" or i == 0:
                continue
            inj = -i  # current into the node = - current into the element
            out.append({"type": "current_source", "name": names.unique(f"{cname}_{k + 1}"), "nodes": ["gnd", n],
                        "waveform": {"type": "sine", "amplitude": math.sqrt(2) * abs(inj), "frequency_hz": f,
                                     "phase_deg": math.degrees(cmath.phase(inj)) + 90.0, "offset": 0.0}})
        return out

    for full in ckt.AllElementNames:
        cls, nm = full.split(".", 1)
        cl = cls.lower()
        ckt.SetActiveElement(full)
        e = ckt.ActiveCktElement
        if not e.Enabled:
            continue
        if cl in METERS:
            continue
        if cl in FROZEN_CONTROLS:
            frozen["controls kept at the operating point of the power flow"].append(full)
            continue
        if cl in PROTECTION:
            frozen["protection left out (the model has no protection; add switches and controls)"].append(full)
            continue
        cname = f"{cl}_{nm}"
        term = terminals(e)
        nc = e.NumConductors
        currents = _complex(e.Currents)
        element_currents[full] = [(n, currents[t * nc + k]) for t, ns in enumerate(term) for k, n in enumerate(ns)]
        if cl in ("line", "transformer", "capacitor", "reactor"):
            element_admittances[full] = ([n for t in term for n in t], _matrix(e.Yprim, e.NumTerminals * nc))

        if cl == "vsource":
            if e.NumPhases != 3 or any(n != "gnd" for n in term[1]):
                problems.append(f"{full}: only a three-phase Vsource with bus2 at ground is converted")
                continue
            y = _matrix(e.Yprim, 2 * nc)
            z = _inverse([row[:3] for row in y[:3]])
            props = ckt.ActiveDSSElement.Properties
            kv = float(props("basekv").Val) * float(props("pu").Val)
            ang = float(props("angle").Val)
            # The source must be a balanced positive sequence: E = V - Z I.
            e_nom = [cmath.rect(kv * 1e3 / math.sqrt(3), math.radians(ang) - 2 * math.pi * k / 3) for k in range(3)]
            e_pf = [vnode(term[0][k]) - sum(z[k][j] * currents[j] for j in range(3)) for k in range(3)]
            dev = max(abs(a - b) for a, b in zip(e_pf, e_nom)) / abs(e_nom[0])
            if dev > 1e-6:
                problems.append(f"{full}: its internal voltage is not the balanced set of basekv, pu and angle "
                                f"({dev:.2e} pu off; a Vsource of another sequence or with harmonics)")
                continue
            add(full, [{"type": "three_phase_source", "name": names.unique(cname), "bus": term[0][:3],
                        "line_voltage_rms_v": kv * 1e3, "frequency_hz": f, "angle_deg": ang,
                        "impedance": {"type": "matrix",
                                      "resistance_ohm": [[x.real for x in row] for row in z],
                                      "inductance_h": [[x.imag / w for x in row] for row in z]}}], term)
        elif cl == "line":
            ln = ckt.Lines
            ln.Name = nm
            length = float(ln.Length)
            r = [[x * length for x in row] for row in _matrix_real(ln.Rmatrix, nc)]
            x = [[v * length for v in row] for row in _matrix_real(ln.Xmatrix, nc)]
            c = [[v * length * 1e-9 for v in row] for row in _matrix_real(ln.Cmatrix, nc)]
            a, b = list(term[0]), list(term[1])
            keep = []
            for k in range(nc):
                open1, open2 = bool(e.IsOpen(1, k + 1)), bool(e.IsOpen(2, k + 1))
                if open1 and open2:
                    continue
                if open1:
                    a[k] = names.unique(f"{cname}_open1_{k + 1}")
                if open2:
                    b[k] = names.unique(f"{cname}_open2_{k + 1}")
                keep.append(k)
            if not keep:
                continue
            r = [[r[i][j] for j in keep] for i in keep]
            x = [[x[i][j] for j in keep] for i in keep]
            c = [[c[i][j] for j in keep] for i in keep]
            a, b = [a[k] for k in keep], [b[k] for k in keep]
            n = len(keep)
            if max(abs(v) for row in x for v in row) == 0.0:
                if any(r[i][i] <= 0 for i in range(n)):
                    problems.append(f"{full}: a conductor without impedance; give the line a resistance")
                    continue
                if any(r[i][j] != 0 for i in range(n) for j in range(n) if i != j):
                    assumed["lines without inductance: mutual resistance left out"].append(full)
                add(full, [{"type": "resistor", "name": names.unique(f"{cname}_{k + 1}"), "nodes": [a[k], b[k]],
                            "resistance_ohm": r[k][k]} for k in range(n)], term)
                continue
            if max(abs(v) for row in c for v in row) == 0.0:
                add(full, [{"type": "coupled_rl", "name": names.unique(cname), "nodes": [a, b],
                            "impedance": {"type": "matrix", "resistance_ohm": r,
                                          "inductance_h": [[v / w for v in row] for row in x]}}], term)
                continue
            units = int(ln.Units)
            length_km = length * _UNIT_KM[units] if units in _UNIT_KM and length > 0 else 1.0
            add(full, [{"type": "pi_line", "name": names.unique(cname), "nodes": [a, b], "length_km": length_km,
                        "sections": 1,
                        "per_km": {"type": "matrix",
                                   "resistance_ohm_per_km": [[v / length_km for v in row] for row in r],
                                   "inductance_h_per_km": [[v / w / length_km for v in row] for row in x],
                                   "capacitance_f_per_km": [[v / length_km for v in row] for row in c]}}], term)
        elif cl == "transformer":
            tr = ckt.Transformers
            tr.Name = nm
            nw = int(tr.NumWindings)
            if not 2 <= nw <= 8:
                problems.append(f"{full}: transformers of {nw} windings are not supported (two to eight)")
                continue
            comps, extra = _transformer(ckt, e, tr, full, cname, term, f, names, problems, aliases)
            add(full, comps + extra, term)
            transformer_shunts.append((full, cname, [n for t in term for n in t], _matrix(e.Yprim, nw * nc)))
        elif cl == "load":
            ld = ckt.Loads
            ld.Name = nm
            comps = _load(ckt, e, ld, full, cname, term[0], currents, vnode, names, problems, assumed, shunt,
                          injections)
            add(full, comps, term)
        elif cl == "capacitor" or (cl == "reactor" and (e.NumTerminals == 1 or all(n == "gnd" for n in term[1]))):
            out: list[dict[str, Any]] = []
            branches(cname, [n for t in term for n in t], _matrix(e.Yprim, e.NumTerminals * nc), out, full)
            add(full, out, term)
        elif cl == "reactor":
            y = _matrix(e.Yprim, 2 * nc)
            try:
                z = _inverse([row[:nc] for row in y[:nc]])
            except Exception:
                problems.append(f"{full}: a series reactor without impedance")
                continue
            add(full, [{"type": "coupled_rl", "name": names.unique(cname), "nodes": [term[0], term[1]],
                        "impedance": {"type": "matrix", "resistance_ohm": [[v.real for v in row] for row in z],
                                      "inductance_h": [[v.imag / w for v in row] for row in z]}}], term)
        elif cl in INJECTIONS:
            assumed["as the current injections of the power flow (constant after t = 0)"].append(full)
            add(full, injections(cname, term[0], currents), term)
        else:
            problems.append(f"{full}: the class {cls} cannot be converted; disable it ({full}.enabled=no) or "
                            "remove it, and add its OpenKeito counterpart to the model")

    if problems:
        raise ConversionError(problems)

    # Magnetizing and anti-float: measured from the engine. Solve again
    # without them and split the difference of Yprim into branches.
    measured: list[dict[str, Any]] = []
    if transformer_shunts:
        any_shunt = False
        tr = ckt.Transformers
        i = tr.First
        while i:
            props = ckt.ActiveDSSElement.Properties
            if any(float(props(k).Val) != 0 for k in ("%imag", "%noloadloss", "ppm_antifloat")):
                any_shunt = True
                break
            i = tr.Next
        if any_shunt:
            dss.Text.Command = "BatchEdit Transformer..* %imag=0 %noloadloss=0 ppm_antifloat=0"
            ckt.Solution.Solve()
            for full, cname, nodes, y_full in transformer_shunts:
                ckt.SetActiveElement(full)
                y_series = _matrix(ckt.ActiveCktElement.Yprim, len(nodes))
                dy = [[y_full[a][b] - y_series[a][b] for b in range(len(nodes))] for a in range(len(nodes))]
                if any(abs(v) > 0 for row in dy for v in row):
                    out: list[dict[str, Any]] = []
                    to_ground: list[dict[str, Any]] = []
                    branches(f"{cname}_sh", nodes, dy, out, full, to_ground=to_ground)
                    measured.extend(out)
                    ground_shunts.extend(to_ground)
                    entry = next(el for el in elements if el["element"] == full)
                    entry["components"] = entry.get("components", [entry["component"]]) + [
                        c["name"] for c in out + to_ground]
            if problems:
                raise ConversionError(problems)
    components.extend(measured)

    # Solidly grounded neutrals become gnd.
    if aliases:
        _rename(components, aliases)
        _rename(ground_shunts, aliases)

    # Islands: nodes without a conducting path to gnd.
    components = [c for c in components if set(_nodes_of(c)) != {"gnd"}]
    ground_shunts = [c for c in ground_shunts if set(_nodes_of(c)) != {"gnd"}]
    islands = _islands(components)
    for c in ground_shunts:
        if c["nodes"][0] not in islands:
            components.append(c)
    for n in sorted(islands):
        components.append({"type": "resistor", "name": names.unique(f"island_{n}"), "nodes": [n, "gnd"],
                           "resistance_ohm": island_resistance_ohm})
    if islands:
        assumed[f"nodes without a path to ground, held by {island_resistance_ohm:g} ohm to ground"].extend(
            sorted(islands))

    # The mapping names only the components that are in the model (the
    # anti-float shunts of islands are not).
    in_model = {c["name"] for c in components}
    for el in elements:
        if "components" in el:
            el["components"] = [n for n in el["components"] if n in in_model]

    model_nodes = {n for c in components for n in _nodes_of(c)}
    node_pf = {n: v for n, v in node_pf.items() if n in model_nodes}
    if outputs in ("buses", "all"):
        outs: list[dict[str, Any]] = [{"type": "node_voltage", "node": n} for n in sorted(node_pf)]
        if outputs == "all":
            outs += [{"type": "branch_current", "component": c["name"]} for c in components
                     if c["type"] in ("pi_line", "coupled_rl", "transformer")]
    else:
        outs = list(outputs)

    warnings = summarize(frozen) + summarize(assumed)
    model = model_document(name or ckt.Name, f"Converted from the OpenDSS circuit {ckt.Name} by "
                           "openkeito.opendss.from_opendss; starts from its power flow.", components, outs,
                           time_step_s=time_step_s, end_time_s=end_time_s, method=method,
                           output_interval_steps=output_interval_steps)
    _version.raise_to(model, _MODEL_VERSION)
    if any(c["type"] == "transformer" and len(c["windings"]) > 2 for c in components):
        _version.raise_to(model, _MODEL_VERSION_N_WINDINGS)

    power_flow: dict[str, tuple[float, float, float]] = {}
    for bus, m in bus_of.items():
        a = f"{m}.a"
        if all(f"{m}.{p}" in node_pf for p in "abc"):
            v, kv = node_pf[a]
            power_flow[bus] = (abs(v) / (kv * 1e3) if kv > 0 else 0.0, math.degrees(cmath.phase(v)), kv * math.sqrt(3))
    mapping = {"source": "opendss", "frequency_hz": f, "buses": dict(bus_of), "nodes": node_map,
               "elements": elements}
    return OpenDSSConversion(model=model, mapping=mapping, warnings=warnings, power_flow=power_flow,
                             node_power_flow=node_pf, element_currents=element_currents,
                             element_admittances=element_admittances, islands=islands)


def _matrix_real(values: Any, n: int) -> list[list[float]]:
    v = [float(x) for x in values]
    return [v[i * n:(i + 1) * n] for i in range(n)]


def _nodes_of(c: dict[str, Any]) -> list[str]:
    out: list[str] = []
    for key in ("nodes", "bus", "windings"):
        v = c.get(key)
        if isinstance(v, str):
            out.append(v)
        elif isinstance(v, list):
            for x in v:
                out.extend(x if isinstance(x, list) else [x])
    return out


def _rename(components: list[dict[str, Any]], aliases: dict[str, str]) -> None:
    def r(v: Any) -> Any:
        if isinstance(v, list):
            return [r(x) for x in v]
        return aliases.get(v, v) if isinstance(v, str) else v

    for c in components:
        for key in ("nodes", "bus", "windings"):
            if key in c:
                c[key] = r(c[key])


def _islands(components: list[dict[str, Any]]) -> set[str]:
    """Nodes without a conducting path to gnd (a current source is none;
    the capacitances of a line to ground are)."""
    parent: dict[str, str] = {}

    def root(a: str) -> str:
        parent.setdefault(a, a)
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    def join(a: str, b: str) -> None:
        parent[root(a)] = root(b)

    nodes: set[str] = set()
    for c in components:
        t = c["type"]
        if t == "current_source":
            nodes.update(c["nodes"])
            continue
        groups: list[list[str]] = []
        if t in ("pi_line", "coupled_rl"):
            groups = [list(z) for z in zip(*c["nodes"])]
            if t == "pi_line":
                groups += [[n, "gnd"] for n in c["nodes"][0] + c["nodes"][1]]
        elif t == "transformer":
            groups = [list(wd) for wd in c["windings"]]
        elif t == "three_phase_source":
            groups = [[n, "gnd"] for n in c["bus"]]
        else:
            groups = [list(c["nodes"])]
        for g in groups:
            nodes.update(g)
            for n in g[1:]:
                join(g[0], n)
    ground = root("gnd")
    return {n for n in nodes if n != "gnd" and root(n) != ground}


def _delta_step(wd: list[dict[str, Any]], euro: bool) -> int:
    """The phase that a delta winding of phase k spans besides k: -1 for
    k-1, +1 for k+1, the same for every delta winding of the transformer.
    The engine decides it by windings 1 and 2 alone: when exactly one of
    them is a delta, all deltas span k and k-1 if the one of the higher
    rated voltage of the two (winding 1 when they are equal) is the delta,
    and k and k+1 if it is the wye, the other way round with Euro (or
    Lead); when both are wyes or both deltas, k and k+1, with Euro too.
    (Found against the engine's Yprim for two, three and four windings,
    every connection with a delta, every order of the voltages, ANSI and
    Euro: 96 + 720 circuits in python/tests/test_opendss.py.)"""
    if wd[0]["delta"] == wd[1]["delta"]:
        return 1
    hv = 0 if wd[0]["kv"] >= wd[1]["kv"] else 1
    step = -1 if wd[hv]["delta"] else 1
    return -step if euro else step


def _passive(n: int, x: dict[tuple[int, int], float]) -> bool:
    """Whether the pair reactances x[(i, j)] (i < j) of n windings are those
    of a passive transformer: referred to winding 0, X[j][k] = (x_0j + x_0k
    - x_jk) / 2 (X[k][k] = x_0k) is positive definite, by the test of the
    model's validation (E342): every eigenvalue above 1e-9 of the largest
    entry."""
    import numpy as np

    def z(i: int, j: int) -> float:
        return 0.0 if i == j else x[(min(i, j), max(i, j))]

    m = np.array([[0.5 * (z(0, j) + z(0, k) - z(j, k)) for k in range(1, n)] for j in range(1, n)])
    scale = float(np.max(np.abs(m)))
    return scale > 0 and bool(np.all(np.linalg.eigvalsh(m) > 1e-9 * scale))


def _transformer(ckt: Any, e: Any, tr: Any, full: str, cname: str, term: list[list[str]], f: float,
                 names: _Names, problems: list[str], aliases: dict[str, str]
                 ) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """One single-phase transformer per phase, of as many windings as the
    element (two to eight), and the neutral impedances. Two windings:
    ``impedance_percent`` and ``resistance_percent``. Three or more: the
    ``short_circuit`` of every pair (i, j), %X from XscArray (12, 13, ...,
    1N, 23, ...) and %R = %R_i + %R_j, all on the kVA of winding 1."""
    nph = e.NumPhases
    w = 2 * math.pi * f
    nw = int(tr.NumWindings)
    wd = []
    for k in range(1, nw + 1):
        tr.Wdg = k
        wd.append({"kv": float(tr.kV), "kva": float(tr.kVA), "r": float(tr.R), "tap": float(tr.Tap),
                   "delta": bool(tr.IsDelta), "rneut": float(tr.Rneut), "xneut": float(tr.Xneut)})
    props = ckt.ActiveDSSElement.Properties
    euro = str(props("LeadLag").Val).strip().lower() in ("lead", "euro")
    rated_mva = wd[0]["kva"] / nph / 1e3  # %R and %X are on the kVA of winding 1
    if nw == 2:
        r12, x12 = wd[0]["r"] + wd[1]["r"], float(tr.Xhl)
        if math.hypot(r12, x12) <= 0:
            problems.append(f"{full}: no leakage impedance")
            return [], []
    else:
        pairs = list(itertools.combinations(range(nw), 2))
        xsc = [float(x) for x in str(props("XscArray").Val).strip("[] ").replace(",", " ").split()]
        if len(xsc) != len(pairs):
            problems.append(f"{full}: {len(xsc)} short-circuit reactances (XscArray) for {nw} windings, "
                            f"{len(pairs)} expected")
            return [], []
        short_circuit = [{"windings": [i, j], "impedance_percent": math.hypot(wd[i]["r"] + wd[j]["r"], x),
                          "resistance_percent": wd[i]["r"] + wd[j]["r"]} for (i, j), x in zip(pairs, xsc)]
        if not _passive(nw, dict(zip(pairs, xsc))):
            listed = ", ".join(f"X{i + 1}{j + 1} {x:g}" for (i, j), x in zip(pairs, xsc))
            problems.append(f"{full}: the short-circuit reactances of its {nw} windings ({listed} %) are not "
                            "those of a passive transformer: referred to winding 1 they make a matrix that is "
                            "not positive definite (for three windings, the square roots of XHL, XHT and XLT "
                            "must satisfy the strict triangle inequality); check XscArray")
            return [], []
    comps: list[dict[str, Any]] = []
    for p in range(nph):
        windings, kvs = [], []
        for t, d in enumerate(wd):
            nodes = term[t]
            if d["delta"]:
                pair = [nodes[0], nodes[1]] if nph == 1 else [nodes[p], nodes[(p + _delta_step(wd, euro)) % nph]]
                kv = d["kv"]
            else:
                pair = [nodes[p], nodes[nph] if len(nodes) > nph else "gnd"]
                kv = d["kv"] / math.sqrt(3) if nph > 1 else d["kv"]
            windings.append(pair)
            kvs.append(kv * d["tap"])
        unit: dict[str, Any] = {"type": "transformer", "name": names.unique(f"{cname}_{p + 1}"),
                                "windings": windings, "rated_voltage_kv": kvs, "rated_power_mva": rated_mva,
                                "rated_frequency_hz": f}
        if nw == 2:
            unit.update({"impedance_percent": math.hypot(r12, x12), "resistance_percent": r12})
        else:
            unit["short_circuit"] = [{**sc, "windings": list(sc["windings"])} for sc in short_circuit]
        comps.append(unit)
    extra: list[dict[str, Any]] = []
    for t, d in enumerate(wd):
        neutral = term[t][nph] if len(term[t]) > nph else "gnd"
        if d["delta"] or neutral == "gnd" or d["rneut"] < 0:
            continue
        if d["rneut"] == 0 and d["xneut"] == 0:
            aliases[neutral] = "gnd"
            continue
        z = complex(d["rneut"], d["xneut"])
        if z.imag < 0:
            problems.append(f"{full}: a neutral impedance of negative reactance (winding {t + 1}, Xneut "
                            f"{z.imag:g} ohm); give a capacitor from the neutral to ground in the model instead")
            continue
        if z.imag > 0:
            extra.append({"type": "coupled_rl", "name": names.unique(f"{cname}_neutral{t + 1}"),
                          "nodes": [[neutral], ["gnd"]],
                          "impedance": {"type": "matrix", "resistance_ohm": [[z.real]], "inductance_h": [[z.imag / w]]}})
        else:
            extra.append({"type": "resistor", "name": names.unique(f"{cname}_neutral{t + 1}"),
                          "nodes": [neutral, "gnd"], "resistance_ohm": z.real})
    return comps, extra


def _load(ckt: Any, e: Any, ld: Any, full: str, cname: str, nodes: list[str], currents: list[complex], vnode: Any,
          names: _Names, problems: list[str], assumed: dict[str, list[str]], shunt: Any, injections: Any
          ) -> list[dict[str, Any]]:
    """Per branch the constant admittance at the power-flow voltage; a load
    with a negative branch conductance as current injections."""
    nph = e.NumPhases
    delta = bool(ld.IsDelta)
    pairs: list[tuple[str, str, complex]] = []  # (a, b, branch current a -> b)
    if not delta:
        neutral = nodes[nph] if len(nodes) > nph else "gnd"
        pairs = [(nodes[k], neutral, currents[k]) for k in range(nph)]
    elif nph == 1 or len(nodes) == 2:
        pairs = [(nodes[0], nodes[1], currents[0])]
    elif nph == 3:
        # The terminal currents of a delta do not fix its branches (a
        # circulating current): take the branches of the load's rule at the
        # power-flow voltages, then the least-norm correction that gives the
        # terminal currents exactly.
        import numpy as np

        idx = [(0, 1), (1, 2), (2, 0)]
        vb = np.array([vnode(nodes[a]) - vnode(nodes[b]) for a, b in idx])
        s3 = complex(float(ld.kW), float(ld.kvar)) * 1e3 * float(ckt.Solution.LoadMult) / 3
        vbase = float(ld.kV) * 1e3
        model = int(ld.Model)
        if model == 2:
            y = np.conj(s3) / vbase**2 * np.ones(3)
        elif model == 5:
            y = np.conj(s3) / (np.abs(vb) * vbase)
        else:
            vc = np.clip(np.abs(vb) / vbase, float(ld.Vminpu), float(ld.Vmaxpu)) * vbase
            y = np.conj(s3) / vc**2
            if model != 1:
                assumed["delta loads of three branches: branches split as for a constant power (the steady state "
                        "is exact; the response after a disturbance depends on the split)"].append(full)
        inc = np.zeros((3, 3), dtype=complex)
        for j, (a, b) in enumerate(idx):
            inc[a, j] += vb[j]
            inc[b, j] -= vb[j]
        i_term = np.array(currents[:3])
        y = y + np.linalg.lstsq(inc, i_term - inc @ y, rcond=None)[0]
        pairs = [(nodes[a], nodes[b], complex(y[j] * vb[j])) for j, (a, b) in enumerate(idx)]
    else:
        problems.append(f"{full}: a delta load of {nph} phases")
        return []
    ys = []
    rated = None
    for a, b, i in pairs:
        v = vnode(a) - vnode(b)
        if abs(i) == 0 and abs(v) == 0:
            # A branch without voltage in the power flow (a phase opened
            # upstream): the constant impedance of its rating, so that the
            # load is there when the phase is closed again.
            if rated is None:
                kv = float(ld.kV) * 1e3
                v_rated = kv if (delta or nph == 1) else kv / math.sqrt(3)
                s_branch = complex(float(ld.kW), float(ld.kvar)) * 1e3 / max(len(pairs), 1)
                rated = s_branch.conjugate() / v_rated ** 2 if v_rated > 0 else 0j
                assumed["load branches without voltage in the power flow, as the constant impedance of their "
                        "rating"].append(full)
            ys.append(rated if rated.real >= 0 else 0j)
            continue
        if abs(i) == 0:
            ys.append(0j)
            continue
        if abs(v) == 0:
            problems.append(f"{full}: current through a branch without voltage ({a}, {b})")
            return []
        ys.append(i / v)
    if any(y.real < -1e-12 * abs(y) for y in ys):
        assumed["loads of negative power, as the current injections of the power flow"].append(full)
        return injections(cname, nodes, currents)
    out: list[dict[str, Any]] = []
    for k, ((a, b, _), y) in enumerate(zip(pairs, ys)):
        shunt(f"{cname}_{k + 1}", a, b, y, out, full)
    return out
