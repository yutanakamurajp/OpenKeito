"""OpenDSS circuits against the power flow of the OpenDSS engine (DSS-Python).

The converter makes the phasor solution of the EMT model equal to the power
flow (docs/python.md, "From a power flow (OpenDSS)"), and the phasor solve is
exact up to rounding. What is left is the tolerance of the engine's
iterations, which the converter tightens to 1e-10 (per unit voltage change):
about 1e-9 pu and below. The small circuits are written here; the IEEE
feeders are read from python/tests/data/opendss (skipped where it is missing).
"""

from __future__ import annotations

import cmath
import itertools
import math
import os
import sys
from pathlib import Path

import numpy as np
import pytest

pytest.importorskip("dss")

import openkeito  # noqa: E402
from openkeito.convert import fault, phasors, place  # noqa: E402
from openkeito.opendss import ConversionError, from_opendss  # noqa: E402

DATA = Path(__file__).parent / "data" / "opendss"

SRC = ["New Circuit.t basekv=12.47 pu=1.0 phases=3 bus1=src MVAsc3=200 MVAsc1=180",
       "New LineCode.lc3 nphases=3 r1=0.3 x1=0.6 r0=0.6 x0=1.8 c1=3.4 c0=1.6 units=km",
       "New LineCode.lc4 nphases=4 units=km rmatrix=[0.3 |0.1 0.3 |0.1 0.1 0.3 |0.1 0.1 0.1 0.5] "
       "xmatrix=[0.8 |0.4 0.8 |0.4 0.4 0.8 |0.4 0.4 0.4 0.9] cmatrix=[5 |-1 5 |-1 -1 5 |-1 -1 -1 5] kron=no"]
HEAD = SRC + ["New Line.l1 bus1=src bus2=a linecode=lc3 length=2"]
SRC4 = ["New Circuit.t basekv=4.16 pu=1.0 phases=3 bus1=src MVAsc3=100 MVAsc1=90", SRC[1],
        "New Line.l1 bus1=src bus2=a linecode=lc3 length=0.5"]
XF = "New Transformer.t1 phases=3 windings=2 buses=[a b] kvs=[12.47 4.16] kvas=[3000 3000] xhl=6 %r=0.5"
LOAD_B = "New Load.l bus1=b phases=3 conn=wye kV=4.16 kW=1500 kvar=500 model=2"
UNBAL_A = "New Load.u bus1=a.1 phases=1 kV=7.2 kW=1500 kvar=300 model=2"

#: 32 small circuits: name -> commands. Each one steps on a rule of the
#: conversion (docs/python.md).
CASES = {
    # delta windings: the high-voltage side leads (ANSI), Euro the other way
    "dy_ansi": HEAD + [XF + " conns=[delta wye]", LOAD_B],
    "yd_ansi": HEAD + [XF + " conns=[wye delta]", LOAD_B, "New Load.u bus1=b.1.2 phases=1 kV=4.16 kW=200 kvar=50"],
    "yd_euro": HEAD + [XF + " conns=[wye delta] leadlag=euro", LOAD_B],
    "dy_euro": HEAD + [XF + " conns=[delta wye] leadlag=euro", LOAD_B],
    "stepup_dy_ansi": SRC4 + ["New Transformer.t1 phases=3 windings=2 buses=[a b] conns=[delta wye] kvs=[4.16 12.47] "
                              "kvas=[3000 3000] xhl=6 %r=0.5",
                              "New Load.l bus1=b phases=3 conn=wye kV=12.47 kW=1500 kvar=500 model=2"],
    "dd_island": SRC4 + ["New Transformer.t1 phases=3 windings=2 buses=[a b] conns=[delta delta] kvs=[4.16 0.48] "
                         "kvas=[1000 1000] xhl=5 %r=0.6",
                         "New Load.l bus1=b phases=3 conn=delta kV=0.48 kW=400 kvar=100 model=2"],
    "open_delta": HEAD + ["New Transformer.ta phases=1 windings=2 buses=[a.1.2 b.1.2] conns=[delta delta] "
                          "kvs=[12.47 4.16] kva=500 xhl=3",
                          "New Transformer.tb phases=1 windings=2 buses=[a.2.3 b.2.3] conns=[delta delta] "
                          "kvs=[12.47 4.16] kva=500 xhl=3",
                          "New Load.l bus1=b phases=3 conn=delta kV=4.16 kW=600 kvar=200 model=2"],
    # taps, magnetizing branch and windings of different ratings
    "regulator": HEAD + ["New Transformer.r1 phases=1 windings=2 buses=[a.1 a1.1] conns=[wye wye] kvs=[7.2 7.2] "
                         "kva=2000 xhl=0.1 %loadloss=0.01 ppm=0 wdg=2 tap=1.0375",
                         "New Load.r bus1=a1.1 phases=1 kV=7.2 kW=800 kvar=300 model=1"],
    "imag": HEAD + [XF + " conns=[delta wye] %imag=2 %noloadloss=0.5", LOAD_B],
    "imag_wye": HEAD + [XF + " conns=[wye wye] %imag=2 %noloadloss=0.5", LOAD_B],
    "imag_tap": HEAD + [XF + " conns=[delta wye] %imag=2 %noloadloss=0.5 wdg=1 tap=1.05 wdg=2 tap=0.975", LOAD_B],
    "imag_1ph": HEAD + ["New Transformer.t1 phases=1 windings=2 buses=[a.1 b.1] conns=[wye wye] kvs=[7.2 2.4] "
                        "kva=500 xhl=4 %r=1 %imag=3 %noloadloss=0.8",
                        "New Load.l bus1=b.1 phases=1 kV=2.4 kW=300 kvar=100 model=2"],
    "kva_diff": HEAD + ["New Transformer.t1 phases=3 windings=2 buses=[a b] conns=[delta wye] kvs=[12.47 4.16] "
                        "kvas=[3000 2000] xhl=6 %rs=[0.4 0.8] %imag=1", LOAD_B],
    # neutral impedance of a wye winding
    "rneut_node0": HEAD + [XF + " conns=[delta wye] wdg=2 rneut=5 xneut=2",
                           "New Load.u bus1=b.1 phases=1 kV=2.4 kW=600 kvar=150 model=2"],
    "rneut": HEAD + ["New Transformer.t1 phases=3 windings=2 buses=[a b.1.2.3.4] conns=[delta wye] kvs=[12.47 4.16] "
                     "kvas=[3000 3000] xhl=6 %r=0.5 wdg=2 rneut=5 xneut=2",
                     "New Load.u bus1=b.1 phases=1 kV=2.4 kW=600 kvar=150 model=2"],
    "rneut_solid": HEAD + ["New Transformer.t1 phases=3 windings=2 buses=[a b.1.2.3.4] conns=[delta wye] "
                           "kvs=[12.47 4.16] kvas=[3000 3000] xhl=6 %r=0.5 wdg=2 rneut=0 xneut=0",
                           "New Load.u bus1=b.1.4 phases=1 kV=2.4 kW=600 kvar=150 model=2"],
    # loads
    "load_delta_m1": HEAD + [UNBAL_A, "New Load.z bus1=a phases=3 conn=delta kV=12.47 kW=1200 kvar=400 model=1"],
    "load_delta_m4": HEAD + [UNBAL_A, "New Load.z bus1=a phases=3 conn=delta kV=12.47 kW=1200 kvar=400 model=4 "
                             "cvrwatts=0.8 cvrvars=3"],
    "load_delta_zip": HEAD + [UNBAL_A, "New Load.z bus1=a phases=3 conn=delta kV=12.47 kW=1200 kvar=400 model=8 "
                              "zipv=[0.3 0.3 0.4 0.3 0.3 0.4 0.8]"],
    "load_negative": HEAD + ["New Load.g bus1=a phases=3 kV=12.47 kW=-500 kvar=0 model=1",
                             "New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300"],
    "load_line_to_line": HEAD + ["New Load.ll bus1=a.1.2 phases=1 conn=wye kV=12.47 kW=400 kvar=100 model=5",
                                 "New Load.d bus1=a.2.3 phases=1 conn=delta kV=12.47 kW=300 kvar=60"],
    "two_phase": HEAD + ["New Line.l2 bus1=a.1.3 bus2=c.1.3 phases=2 r1=0.4 x1=0.7 r0=0.8 x0=2 c1=3 c0=1.5 "
                         "length=1 units=km", "New Load.c bus1=c.1.3 phases=2 kV=12.47 kW=500 kvar=200 model=5"],
    "neutral4": SRC + ["New Line.l1 bus1=src.1.2.3.0 bus2=a.1.2.3.4 linecode=lc4 length=2",
                       "New Load.l bus1=a.1.2.3.4 phases=3 conn=wye kV=12.47 kW=1500 kvar=500",
                       "New Load.u bus1=a.1.4 phases=1 kV=7.2 kW=300 kvar=50"],
    # shunts and series elements
    "cap_delta": HEAD + [UNBAL_A, "New Capacitor.c1 bus1=a phases=3 conn=delta kV=12.47 kvar=900"],
    "cap_wye_xl": HEAD + [UNBAL_A, "New Capacitor.c1 bus1=a phases=3 kV=12.47 kvar=600 xl=10 r=1"],
    "reactor_shunt": HEAD + ["New Reactor.r1 bus1=a phases=3 kV=12.47 kvar=500",
                             "New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300 model=2"],
    "reactor_series": HEAD + ["New Reactor.r1 bus1=a bus2=c phases=3 R=0.5 X=2",
                              "New Load.l bus1=c phases=3 kV=12.47 kW=1000 kvar=300 model=2"],
    # switches and open conductors
    "switch_yes": HEAD + ["New Line.s1 bus1=a bus2=c phases=3 switch=yes",
                          "New Load.l bus1=c phases=3 kV=12.47 kW=1000 kvar=300 model=2"],
    "open_end": HEAD + ["New Line.l2 bus1=a bus2=c linecode=lc3 length=3",
                        "New Load.l bus1=c phases=3 kV=12.47 kW=1000 kvar=300 model=2",
                        "New Line.l3 bus1=c bus2=d linecode=lc3 length=5",
                        "New Load.d bus1=d phases=3 kV=12.47 kW=200 kvar=30 model=2", "Open Line.l3 term=2"],
    # injections
    "injections": HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=2000 kvar=600 model=2",
                          "New Generator.g1 bus1=a phases=3 kV=12.47 kW=800 kvar=100 model=1",
                          "New Generator.g2 bus1=a.2 phases=1 kV=7.2 kW=200 pf=0.95 model=1",
                          "New PVSystem.pv bus1=a.3 phases=1 kV=7.2 kVA=300 Pmpp=250 irradiance=0.8",
                          "New Storage.st bus1=a phases=3 kV=12.47 kWrated=300 kWhrated=600 %stored=50 "
                          "State=CHARGING %charge=50",
                          "New Isource.i1 bus1=a.1 phases=1 amps=5 angle=-30"],
    # an island of a higher voltage: its resistance to ground is a load that
    # the power flow does not have
    "island_34kv": HEAD + ["New Transformer.t1 phases=3 windings=2 buses=[a b] conns=[wye delta] kvs=[12.47 34.5] "
                           "kvas=[5000 5000] xhl=7 %r=0.4",
                           "New Load.l bus1=b phases=3 conn=delta kV=34.5 kW=2000 kvar=600 model=2"],
    # a phase opened upstream: the load's branch on it has no voltage
    "open_phase": HEAD + ["New Line.l2 bus1=a bus2=c linecode=lc3 length=1",
                          "New Load.l bus1=c phases=3 conn=wye kV=12.47 kW=900 kvar=300 model=2",
                          "Open Line.l2 2 2"],
}
assert len(CASES) == 32

#: Cases with a larger difference, and why: an island (no path to ground)
#: is held by 1 Mohm instead of the engine's anti-float shunts.
TOLERANCE = {"dd_island": 1e-7, "open_delta": 1e-6, "island_34kv": 1e-6}
DEFAULT_TOL = 1e-8


X3 = "New Transformer.t1 phases=3 windings=3 buses=[a b c] kvas=[3000 3000 1000] xhl=6 xht=8 xlt=3 %rs=[0.3 0.4 0.5]"
X2UP = ("New Transformer.t1 phases=3 windings=2 buses=[a b] conns=[wye delta] kvs=[4.16 12.47] kvas=[3000 3000] "
        "xhl=6 %r=0.5")
LB = "New Load.lb bus1=b phases=3 conn=wye kV=4.16 kW=1200 kvar=400 model=2"
LB12 = "New Load.lb bus1=b phases=3 conn=wye kV=12.47 kW=1200 kvar=400 model=2"
LC = "New Load.lc bus1=c phases=3 conn=delta kV=0.48 kW=300 kvar=100 model=2"
UB = "New Load.ub bus1=b.2 phases=1 kV=2.4 kW=200 kvar=50 model=2"
UC = "New Load.uc bus1=c.1.2 phases=1 conn=delta kV=0.48 kW=60 kvar=10 model=2"
#: Grounded loads at every bus, so that no delta winding is an island and
#: the element check sees every transformer.
GROUND = ["New Load.ga bus1=a phases=3 conn=wye kV=12.47 kW=50 kvar=10 model=2",
          "New Load.gb bus1=b phases=3 conn=wye kV=4.16 kW=50 kvar=10 model=2",
          "New Load.gc bus1=c phases=3 conn=wye kV=0.48 kW=20 kvar=5 model=2"]

#: Three windings, and the delta windings in every order of the voltages
#: (the high-voltage winding a delta or a wye, first or not).
CASES_3W = {
    "yd_stepup": HEAD + [X2UP, LB12] + GROUND[:2],
    "ydy_stepup": HEAD + [X3 + " conns=[wye delta wye] kvs=[4.16 12.47 0.48]", LB12, LC.replace("delta", "wye")]
    + GROUND,
    "yyd": HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48]", LB, LC, UC, UB] + GROUND,
    "yyd_island": HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48]", LB, LC, UC, UB],
    "dyy": HEAD + [X3 + " conns=[delta wye wye] kvs=[12.47 4.16 0.48]", LB, LC.replace("delta", "wye"), UB],
    "ydd": HEAD + [X3 + " conns=[wye delta delta] kvs=[12.47 4.16 0.48]", LB.replace("wye", "delta"), LC, UC]
    + GROUND,
    "ydd_euro": HEAD + [X3 + " conns=[wye delta delta] kvs=[12.47 4.16 0.48] leadlag=euro",
                        LB.replace("wye", "delta"), LC, UC] + GROUND,
    "dyd": HEAD + [X3 + " conns=[delta wye delta] kvs=[12.47 4.16 0.48]", LB, LC, UB] + GROUND,
    "dyd_euro": HEAD + [X3 + " conns=[delta wye delta] kvs=[12.47 4.16 0.48] leadlag=euro", LB, LC, UB] + GROUND,
    "dyd_low_middle": HEAD + [X3 + " conns=[delta wye delta] kvs=[12.47 0.48 4.16]", LC.replace("bus1=c", "bus1=b"),
                              LB.replace("bus1=b", "bus1=c")] + GROUND,
    "dyd_low_first": HEAD + [X3.replace("buses=[a b c]", "buses=[b a c]") +
                             " conns=[delta wye delta] kvs=[4.16 12.47 0.48]", LB, LC] + GROUND,
    "yyd_magnetizing_taps": HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48] %imag=1.5 %noloadloss=0.4 "
                                    "wdg=2 tap=1.025 wdg=3 tap=0.975", LB, LC, UB] + GROUND,
    # single-phase three-wire (center tap): 7.2 kV to 120/240 V
    "center_tap": HEAD + ["New Transformer.ct phases=1 windings=3 buses=[a.1 s.1.0 s.0.2] conns=[wye wye wye] "
                          "kvs=[7.2 0.12 0.12] kvas=[50 50 50] xhl=2.04 xht=2.04 xlt=1.36 %loadloss=0.6 %imag=0.5 "
                          "%noloadloss=0.2",
                          "New Load.s12 bus1=s.1.2 phases=1 kV=0.24 kW=12 kvar=4 model=2",
                          "New Load.s1 bus1=s.1 phases=1 kV=0.12 kW=3 kvar=1 model=1",
                          "New Load.s2 bus1=s.2 phases=1 kV=0.12 kW=1 kvar=0.2 model=5"],
}
TOLERANCE_3W = {"yyd_island": 1e-7}


def _sweep_cases() -> dict[str, list[str]]:
    """Every connection of two and three windings with a delta, every order
    of the rated voltages, ANSI and Euro: 12 + 84 = 96 circuits. Unbalanced
    loads at every winding, grounded so that no delta is an island (an
    error of the direction of a delta is 60 degrees there)."""
    out = {}
    for n, kvs in ((2, (12.47, 4.16)), (3, (12.47, 4.16, 0.48))):
        for conns in itertools.product(("wye", "delta"), repeat=n):
            if "delta" not in conns:
                continue
            for order in itertools.permutations(kvs):
                for lead in ("ansi", "euro"):
                    buses = "abc"[:n]
                    cmds = [f"New Circuit.t basekv={order[0]} pu=1.0 phases=3 bus1=a MVAsc3=200 MVAsc1=180",
                            f"New Transformer.t1 phases=3 windings={n} buses=[{' '.join(buses)}] "
                            f"conns=[{' '.join(conns)}] kvs=[{' '.join(map(str, order))}] "
                            f"kvas=[{' '.join(['3000', '2000', '1000'][:n])}] xhl=6 xht=8 xlt=3 "
                            f"%rs=[{' '.join(['0.3', '0.4', '0.5'][:n])}] leadlag={lead}"]
                    for bus, kv in zip(buses[1:], order[1:]):
                        cmds += [f"New Load.g{bus} bus1={bus} phases=3 conn=wye kV={kv} kW=400 kvar=100 model=2",
                                 f"New Load.u{bus} bus1={bus}.1.2 phases=1 conn=delta kV={kv} kW=150 kvar=20 "
                                 "model=2",
                                 f"New Load.p{bus} bus1={bus}.3 phases=1 kV={kv / math.sqrt(3):.6g} kW=80 "
                                 "kvar=30 model=2"]
                    out[f"{n}w_{''.join(c[0] for c in conns)}_{'_'.join(map(str, order))}_{lead}"] = cmds
    return out


SWEEP = _sweep_cases()
assert len(SWEEP) == 96


@pytest.mark.parametrize("case", sorted(SWEEP))
def test_the_direction_of_delta_windings_in_every_connection(case):
    conv = solve(SWEEP[case])
    assert not conv.islands
    cmp_ = conv.compare(openkeito.run(conv.model))
    assert cmp_["max_abs_dv_complex_pu"] < 1e-8, (case, cmp_["max_abs_dv_complex_pu"])
    assert element_check(conv) < 1e-9


def solve(commands, **kw):
    """The conversion of a circuit given by commands, with voltage bases."""
    cmds = list(commands) + ["Set VoltageBases=[34.5 12.47 4.16 0.48 0.208]", "CalcVoltageBases"]
    return from_opendss(commands=cmds, **kw)


def element_check(conv) -> float:
    """Largest relative difference over the elements: the components of one
    element, driven at its nodes by the power-flow voltages, against what
    the engine's element draws at the same voltages: Yprim V for the linear
    elements, the power-flow terminal currents for loads and injections.
    (A Vsource is checked by the node voltages only: its current is the
    small difference of E and V over a small impedance.) Elements at the
    nodes of an island lose the engine's anti-float shunts there. The scale
    of an element is its largest current, but at least 1e-9 of its largest
    admittance times its largest voltage (the rounding of a phasor solve
    through a closed switch of 1 micro-ohm that carries next to nothing)."""
    comps = {c["name"]: c for c in conv.model["components"]}
    worst = 0.0
    f = conv.mapping["frequency_hz"]
    for el in conv.mapping["elements"]:
        if el["element"].lower().startswith("vsource."):
            continue
        names = el.get("components", [el["component"]])
        parts = [comps[n] for n in names if n in comps]
        want: dict[str, complex] = {}
        floor = 0.0
        if el["element"] in conv.element_admittances:
            term, y = conv.element_admittances[el["element"]]
            v = [conv.node_power_flow[n][0] if n in conv.node_power_flow else 0j for n in term]
            pairs = [(n, sum(y[i][j] * v[j] for j in range(len(term)))) for i, n in enumerate(term)]
            floor = 1e-9 * max(abs(x) for row in y for x in row) * max(abs(x) for x in v)
        else:
            pairs = conv.element_currents[el["element"]]
        if any(n in conv.islands for n, _ in pairs):
            continue
        for n, i in pairs:
            want[n] = want.get(n, 0j) + i
        nodes = sorted(n for n in want if n in conv.node_power_flow)
        model = dict(conv.model)
        model["components"] = parts + [
            {"type": "voltage_source", "name": f"vs_{n}", "nodes": [n, "gnd"],
             "waveform": {"type": "sine", "amplitude": math.sqrt(2) * abs(conv.node_power_flow[n][0]),
                          "frequency_hz": f, "offset": 0.0,
                          "phase_deg": math.degrees(cmath.phase(conv.node_power_flow[n][0])) + 90.0}}
            for n in nodes]
        model["outputs"] = [{"type": "branch_current", "component": f"vs_{n}"} for n in nodes]
        model["simulation"] = dict(model["simulation"], end_time_s=2 * model["simulation"]["time_step_s"])
        ph = phasors(openkeito.run(model, check=False))
        scale = max(max(abs(i) for i in want.values()), floor) or 1.0
        for n in nodes:
            # the current of a voltage source flows from its first node into it:
            # the element draws it from the node
            worst = max(worst, abs(ph[f"I(vs_{n})"] + want[n]) / scale)
    return worst


@pytest.mark.parametrize("case", sorted(CASES) + sorted(CASES_3W))
def test_small_circuits_start_from_the_power_flow(case):
    conv = solve(CASES[case] if case in CASES else CASES_3W[case])
    result = openkeito.run(conv.model)
    assert result.status == "completed"
    assert not [w for w in result.warnings if w.get("severity") == "error"]
    cmp_ = conv.compare(result)
    tol = {**TOLERANCE, **TOLERANCE_3W}.get(case, DEFAULT_TOL)
    assert cmp_["max_abs_dv_complex_pu"] < tol, (case, cmp_["max_abs_dv_complex_pu"])
    assert cmp_["max_abs_dva_degree"] < 1e-4
    if conv.islands:
        assert cmp_["max_island_dv_line_to_line_pu"] < max(1e-6, 10 * tol)
    assert element_check(conv) < 1e-6


def test_delta_windings_and_the_lead_of_the_high_voltage_side():
    # The phase shift across a Dy (ANSI): the low-voltage side lags 30 deg.
    conv = solve(CASES["dy_ansi"])
    v = {n: conv.node_power_flow[n][0] for n in ("a.a", "b.a")}
    assert (math.degrees(cmath.phase(v["b.a"] / v["a.a"])) + 30.0) == pytest.approx(0.0, abs=3.0)
    t = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert t[0]["windings"][0] == ["a.a", "a.c"]          # delta on the high side: phases k and k-1
    conv = solve(CASES["yd_ansi"])
    t = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert t[0]["windings"][1] == ["b.a", "b.b"]          # delta on the low side: phases k and k+1
    # every delta winding follows windings 1 and 2: the higher of the two a
    # delta, k and k-1; a wye, k and k+1; both of one kind, k and k+1
    conv = solve(CASES_3W["yd_stepup"])
    t = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert t[0]["windings"][1] == ["b.a", "b.c"]          # the high-voltage delta: k and k-1
    for case, pair in (("dyd", ["c.a", "c.c"]), ("dyd_low_first", ["c.a", "c.b"]), ("ydd", ["c.a", "c.b"]),
                       ("ydd_euro", ["c.a", "c.c"]), ("3w_wwd_0.48_12.47_4.16_euro", ["c.a", "c.b"]),
                       ("3w_ddw_12.47_4.16_0.48_ansi", ["c.a", "c.b"])):
        conv = solve(CASES_3W[case] if case in CASES_3W else SWEEP[case])
        unit = next(c for c in conv.model["components"] if c["name"] == "transformer_t1_1")
        winding = 2
        if case.startswith("3w_ddw"):
            winding, pair = 0, ["a.a", "a.b"]
        assert unit["windings"][winding] == pair, case


def _node_names(c) -> set[str]:
    out: set[str] = set()
    for key in ("nodes", "bus", "windings"):
        v = c.get(key)
        for x in ([v] if isinstance(v, str) else v or []):
            out.update(x if isinstance(x, list) else [x])
    return out


def yprim_check(conv, element: str) -> float:
    """Largest difference between the admittance matrix of the components of
    one element and the engine's Yprim, column by column: each node of the
    element driven alone by 1 kV (the others held at 0) and the currents of
    every node compared with that column, relative to the largest entry of
    Yprim. Nodes that the model grounds (solid neutrals) are left out."""
    comps = {c["name"]: c for c in conv.model["components"]}
    el = next(e for e in conv.mapping["elements"] if e["element"] == element)
    parts = [comps[n] for n in el.get("components", [el["component"]]) if n in comps]
    term, y = conv.element_admittances[element]
    in_model = set().union(*(_node_names(c) for c in parts)) - {"gnd"}
    idx = [k for k, n in enumerate(term) if n in in_model]
    nodes = [term[k] for k in idx]
    assert len(set(nodes)) == len(nodes)
    f = conv.mapping["frequency_hz"]
    scale = max(abs(v) for row in y for v in row)
    worst = 0.0
    for col, driven in zip(idx, nodes):
        model = dict(conv.model)
        model["components"] = parts + [
            {"type": "voltage_source", "name": f"vs_{n}", "nodes": [n, "gnd"],
             "waveform": {"type": "sine", "amplitude": math.sqrt(2) * 1e3 if n == driven else 0.0,
                          "frequency_hz": f, "offset": 0.0, "phase_deg": 90.0}}
            for n in nodes]
        model["outputs"] = [{"type": "branch_current", "component": f"vs_{n}"} for n in nodes]
        model["simulation"] = dict(model["simulation"], end_time_s=2 * model["simulation"]["time_step_s"])
        ph = phasors(openkeito.run(model, check=False))
        for row, n in zip(idx, nodes):
            worst = max(worst, abs(ph[f"I(vs_{n})"] + y[row][col] * 1e3) / (scale * 1e3))
    return worst


def test_three_windings_are_one_transformer_per_phase():
    conv = solve(CASES_3W["center_tap"])
    units = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert [c["name"] for c in units] == ["transformer_ct_1"]
    ct = units[0]
    assert ct["windings"] == [["a.a", "gnd"], ["s.a", "gnd"], ["gnd", "s.b"]]
    assert ct["rated_voltage_kv"] == [7.2, 0.12, 0.12]
    assert ct["rated_power_mva"] == pytest.approx(0.05)
    assert "impedance_percent" not in ct and conv.model["version"] == "0.22"
    # no star node: every node of the model is a node of a bus or gnd
    assert all(n == "gnd" or "." in n for c in conv.model["components"] for n in _node_names(c))
    # every pair on the kVA of winding 1: XHL 2.04, XHT 2.04, XLT 1.36 %, and
    # the sum of the %R of the two windings (%loadloss 0.6 sets windings 1
    # and 2 to 0.3, winding 3 keeps 0.2)
    sc = ct["short_circuit"]
    assert [p["windings"] for p in sc] == [[0, 1], [0, 2], [1, 2]]
    assert all("base_power_mva" not in p for p in sc)
    assert [p["resistance_percent"] for p in sc] == pytest.approx([0.6, 0.5, 0.5], rel=1e-12)
    x = [math.sqrt(p["impedance_percent"] ** 2 - p["resistance_percent"] ** 2) for p in sc]
    assert x == pytest.approx([2.04, 2.04, 1.36], rel=1e-12)
    assert yprim_check(conv, "Transformer.ct") < 1e-12
    # a negative branch of the star equivalent (XHL 2, XHT 8, XLT 3 %: the
    # branch of L is -1.5 %) is a passive transformer: no longer refused
    conv = solve(HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48] xhl=2 xht=8 xlt=3", LB, LC, UC, UB]
                 + GROUND)
    units = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert [c["name"] for c in units] == ["transformer_t1_1", "transformer_t1_2", "transformer_t1_3"]
    assert yprim_check(conv, "Transformer.t1") < 1e-12
    result = openkeito.run(conv.model)
    assert result.status == "completed" and not result.warnings
    assert conv.compare(result)["max_abs_dv_complex_pu"] < DEFAULT_TOL
    assert element_check(conv) < 1e-9
    # the reactances are those the engine holds: XscArray, also where the
    # transformer gives them so and not as XHL, XHT and XLT
    conv = solve(HEAD + [X3.replace("xhl=6 xht=8 xlt=3", "xscarray=[5 7 2.5]") + " conns=[wye wye delta] "
                         "kvs=[12.47 4.16 0.48]", LB, LC, UC] + GROUND)
    sc = next(c for c in conv.model["components"] if c["name"] == "transformer_t1_1")["short_circuit"]
    x = [math.sqrt(p["impedance_percent"] ** 2 - p["resistance_percent"] ** 2) for p in sc]
    assert x == pytest.approx([5, 7, 2.5], rel=1e-12)
    assert yprim_check(conv, "Transformer.t1") < 1e-12
    # a set that no passive transformer has (sqrt 1 + sqrt 1 < sqrt 5) is refused
    with pytest.raises(ConversionError, match=r"Transformer\.t1: the short-circuit reactances of its 3 windings "
                       r"\(X12 1, X13 1, X23 5 %\) are not those of a passive transformer"):
        solve(HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48] xhl=1 xht=1 xlt=5", LB, LC] + GROUND)


def test_two_windings_keep_the_format_of_before():
    # only transformers of three or more windings need format 0.22
    conv = solve(CASES["dy_ansi"])
    assert all(len(c["windings"]) == 2 for c in conv.model["components"] if c["type"] == "transformer")
    assert conv.model["version"] == "0.14"


def test_a_singular_reactance_matrix_is_refused():
    # sqrt 1 + sqrt 1 = sqrt 4: referred to winding 1 the matrix [[1, 2], [2, 4]]
    # is positive semidefinite but singular (the star branches 2, -1 and 2 %
    # have a sum of products of 0), not that of a passive transformer
    with pytest.raises(ConversionError, match=r"Transformer\.t1: the short-circuit reactances of its 3 windings "
                       r"\(X12 1, X13 4, X23 1 %\) are not those of a passive transformer"):
        solve(HEAD + [X3 + " conns=[wye wye delta] kvs=[12.47 4.16 0.48] xhl=1 xht=4 xlt=1", LB, LC] + GROUND)


X4 = ("New Transformer.t1 phases=3 windings=4 buses=[a b c d] kvs=[12.47 4.16 0.48 0.208] "
      "kvas=[3000 2000 1000 500] xscarray=[6 8 9 3 5 4] %rs=[0.3 0.4 0.5 0.6]")


def _four_windings(conns, order, lead) -> list[str]:
    """A transformer of four windings with unbalanced, grounded loads at
    windings 2 to 4 (as in SWEEP)."""
    buses = "abcd"
    cmds = [f"New Circuit.t basekv={order[0]} pu=1.0 phases=3 bus1=a MVAsc3=200 MVAsc1=180",
            X4.replace("kvs=[12.47 4.16 0.48 0.208]", f"kvs=[{' '.join(map(str, order))}]")
            + f" conns=[{' '.join(conns)}] leadlag={lead}"]
    for bus, kv in zip(buses[1:], order[1:]):
        cmds += [f"New Load.g{bus} bus1={bus} phases=3 conn=wye kV={kv} kW=200 kvar=50 model=2",
                 f"New Load.u{bus} bus1={bus}.1.2 phases=1 conn=delta kV={kv} kW=80 kvar=10 model=2",
                 f"New Load.p{bus} bus1={bus}.3 phases=1 kV={kv / math.sqrt(3):.6g} kW=40 kvar=15 model=2"]
    return cmds


CONNECTIONS_4W = [c for c in itertools.product(("wye", "delta"), repeat=4) if "delta" in c]


@pytest.mark.parametrize("conns", CONNECTIONS_4W, ids=lambda c: "".join(x[0] for x in c))
def test_the_direction_of_delta_windings_of_four_windings(conns):
    # every order of the rated voltages, ANSI and Euro: 15 x 48 = 720
    # circuits; the deltas follow windings 1 and 2 as with three windings
    for order in itertools.permutations((12.47, 4.16, 0.48, 0.208)):
        for lead in ("ansi", "euro"):
            conv = solve(_four_windings(conns, order, lead))
            assert not conv.islands
            cmp_ = conv.compare(openkeito.run(conv.model))
            assert cmp_["max_abs_dv_complex_pu"] < 1e-8, (conns, order, lead, cmp_["max_abs_dv_complex_pu"])
            assert element_check(conv) < 1e-9, (conns, order, lead)


def test_four_windings_of_different_kva():
    cmds = _four_windings(("wye", "wye", "delta", "wye"), (12.47, 4.16, 0.48, 0.208), "ansi")
    cmds[1] += " %imag=1 %noloadloss=0.3 wdg=2 tap=1.025 wdg=4 tap=0.975"
    conv = solve(cmds)
    units = [c for c in conv.model["components"] if c["type"] == "transformer"]
    assert len(units) == 3 and conv.model["version"] == "0.22"
    sc = units[0]["short_circuit"]
    assert [p["windings"] for p in sc] == [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]]
    # %R and %X of every pair on the kVA of winding 1 (3000 / 3 kVA per phase)
    assert units[0]["rated_power_mva"] == pytest.approx(1.0)
    assert [p["resistance_percent"] for p in sc] == pytest.approx([0.7, 0.8, 0.9, 0.9, 1.0, 1.1], rel=1e-12)
    x = [math.sqrt(p["impedance_percent"] ** 2 - p["resistance_percent"] ** 2) for p in sc]
    assert x == pytest.approx([6, 8, 9, 3, 5, 4], rel=1e-12)
    assert units[0]["rated_voltage_kv"] == pytest.approx(
        [12.47 / math.sqrt(3), 4.16 / math.sqrt(3) * 1.025, 0.48, 0.208 / math.sqrt(3) * 0.975], rel=1e-12)
    assert yprim_check(conv, "Transformer.t1") < 1e-12
    result = openkeito.run(conv.model)
    assert result.status == "completed" and not result.warnings
    assert conv.compare(result)["max_abs_dv_complex_pu"] < DEFAULT_TOL
    assert element_check(conv) < 1e-9
    # a set that is not that of a passive transformer: windings 1 to 3 alone
    # break the triangle inequality (sqrt 1 + sqrt 1 < sqrt 6)
    with pytest.raises(ConversionError, match=r"Transformer\.t1: the short-circuit reactances of its 4 windings "
                       r"\(X12 1, X13 1, X14 9, X23 6, X24 5, X34 4 %\) are not those of a passive transformer"):
        solve([cmds[0], cmds[1].replace("xscarray=[6 8 9 3 5 4]", "xscarray=[1 1 9 6 5 4]")] + cmds[2:])


def test_measured_shunts_and_neutral_impedance():
    conv = solve(CASES["imag"])
    names = {c["name"] for c in conv.model["components"]}
    # the magnetizing branch is outside the transformers, at winding 2
    mag = [c for c in conv.model["components"] if c["name"].startswith("transformer_t1_sh_b.")]
    assert {c["type"] for c in mag} == {"resistor", "inductor"}
    assert all("no_load_current_percent" not in c for c in conv.model["components"])
    entry = next(e for e in conv.mapping["elements"] if e["element"] == "Transformer.t1")
    assert set(entry["components"]) <= names and len(entry["components"]) > 3
    conv = solve(CASES["rneut"])
    neutral = [c for c in conv.model["components"] if c["name"].startswith("transformer_t1_neutral")]
    assert neutral[0]["type"] == "coupled_rl" and neutral[0]["nodes"] == [["b.n4"], ["gnd"]]
    conv = solve(CASES["rneut_solid"])
    assert "b.n4" not in {n for c in conv.model["components"] for n in c.get("nodes", []) if isinstance(n, str)}


def test_islands_and_phases_without_voltage():
    # 1e8 ohm from the nodes of a 34.5 kV island: the nodes outside stay within 1e-6 pu
    conv = solve(CASES["island_34kv"])
    assert conv.islands == {"b.a", "b.b", "b.c"}
    assert {c["resistance_ohm"] for c in conv.model["components"] if c["name"].startswith("island_")} == {1e8}
    assert conv.compare(openkeito.run(conv.model))["max_abs_dv_complex_pu"] < 1e-6
    # the branch of a load on a phase opened upstream is its rated impedance, named in the warnings
    conv = solve(CASES["open_phase"])
    assert any("without voltage" in w and "Load.l" in w for w in conv.warnings)
    r = [c for c in conv.model["components"] if c["type"] == "resistor" and c["nodes"] == ["c.b", "gnd"]]
    assert len(r) == 1 and r[0]["resistance_ohm"] == pytest.approx(12.47e3 ** 2 / 900e3, rel=1e-12)


def test_node_names_and_buses():
    conv = solve(CASES["neutral4"])
    assert conv.mapping["nodes"]["a.1"] == "a.a" and conv.mapping["nodes"]["a.4"] == "a.n4"
    assert conv.mapping["buses"]["src"] == "src"
    assert conv.power_flow["a"][2] == pytest.approx(12.47, rel=1e-9)
    # open ends have nodes of their own; a bus with three phases is a model bus
    conv = solve(CASES["open_end"])
    assert any(n.startswith("line_l3_open2_") for c in conv.model["components"] for row in c.get("nodes", [])
               for n in (row if isinstance(row, list) else [row]))
    model = dict(conv.model)
    model["components"] = conv.model["components"] + place(conv, fault("c", 0.02, 0.06))["components"]
    model["simulation"] = dict(model["simulation"], end_time_s=0.1)
    assert openkeito.run(model).status == "completed"


def test_nothing_is_dropped_silently():
    cmds = HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300",
                   "New Fault.f1 bus1=a.1 phases=1 r=50",
                   "New AutoTrans.at phases=3 windings=2 buses=[a b] conns=[series wye] kvs=[12.47 4.16] "
                   "kvas=[3000 3000] xhx=3",
                   "New Vsource.v2 bus1=a.2 phases=1 basekv=7.2",
                   "New Transformer.tx phases=3 windings=2 buses=[a f.1.2.3.4] conns=[delta wye] kvs=[12.47 4.16] "
                   "kvas=[1000 1000] xhl=5 wdg=2 rneut=1 xneut=-2",
                   "New Transformer.t9 phases=1 windings=9 buses=[a.1 c.1 d.1 e.1 f.1 g.1 h.1 i.1 j.1] "
                   f"kvs=[7.2 {' '.join(['2.4'] * 8)}] kva=500"]
    with pytest.raises(ConversionError) as err:
        solve(cmds)
    text = "\n".join(err.value.problems)
    for element in ("Fault.f1", "AutoTrans.at", "Vsource.v2", "Transformer.t9", "Transformer.tx"):
        assert element in text
    assert "Transformer.t9: transformers of 9 windings are not supported (two to eight)" in text
    # controls and protection are named in the warnings
    conv = solve(HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300",
                         "New Capacitor.c bus1=a phases=3 kV=12.47 kvar=300",
                         "New CapControl.cc capacitor=c element=Line.l1 type=kvar ONsetting=100 OFFsetting=-500",
                         "New Fuse.f1 MonitoredObj=Line.l1 RatedCurrent=200"])
    text = "\n".join(conv.warnings)
    assert "CapControl.cc" in text and "Fuse.f1" in text


def test_only_snapshot_and_a_solved_circuit():
    with pytest.raises(ConversionError, match="snapshot"):
        solve(HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300", "Set Mode=Daily"])
    with pytest.raises(ConversionError, match="not converge|not solved"):
        from_opendss(commands=HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300"], run_power_flow=False)
    conv = from_opendss(commands=HEAD + ["New Load.l bus1=a phases=3 kV=12.47 kW=1000 kvar=300",
                                         "Set VoltageBases=[12.47]", "CalcVoltageBases", "Solve"],
                        run_power_flow=False)
    assert conv.compare(openkeito.run(conv.model))["max_abs_dv_complex_pu"] < 1e-4


def test_the_engine_is_optional(monkeypatch):
    monkeypatch.setitem(sys.modules, "dss", None)
    with pytest.raises(ImportError, match=r"openkeito\[opendss\]"):
        from_opendss(commands=HEAD)


# IEEE test feeders -----------------------------------------------------------

#: The regulators of the 123-node feeder as its run script sets them.
REG123 = [f"RegControl.{n}.maxtapchange=1 Delay={d}" for n, d in
          (("creg1a", 15), ("creg2a", 30), ("creg3a", 30), ("creg4a", 30), ("creg3c", 30), ("creg4b", 30),
           ("creg4c", 30))] + ["Set MaxControlIter=30"]
FEEDERS = {
    "ieee13": ("13Bus/IEEE13Nodeckt.dss", []),
    "ieee34": ("34Bus/ieee34Mod1.dss", []),
    "ieee123": ("123Bus/IEEE123Master.dss", REG123),
}


def feeder(name, **kw):
    path, cmds = FEEDERS[name]
    if not (DATA / path).exists():
        pytest.skip("the IEEE test feeders are not in this checkout (python/tests/data/opendss)")
    return from_opendss(DATA / path, commands=cmds, **kw)


@pytest.mark.parametrize("name", sorted(FEEDERS))
def test_ieee_feeders_start_from_the_power_flow(name):
    cwd = os.getcwd()
    conv = feeder(name, end_time_s=0.05)
    assert os.getcwd() == cwd
    result = openkeito.run(conv.model)
    assert result.status == "completed"
    cmp_ = conv.compare(result)
    assert cmp_["max_abs_dv_complex_pu"] < 1e-6
    assert cmp_["max_abs_dva_degree"] < 1e-4
    if conv.islands:
        assert cmp_["max_island_dv_line_to_line_pu"] < 1e-6
    # no bump: three cycles stay on the sinusoids of the power flow
    w = 2 * math.pi * conv.mapping["frequency_hz"]
    t = np.asarray(result.time)
    worst = 0.0
    for node, (v, kv) in conv.node_power_flow.items():
        if node in conv.islands:
            continue
        ref = math.sqrt(2) * abs(v) * np.cos(w * t + cmath.phase(v))
        worst = max(worst, float(np.max(np.abs(np.asarray(result[f"V({node})"]) - ref))) / (math.sqrt(2) * kv * 1e3))
    assert worst < 1e-4
    assert element_check(conv) < 1e-6


def test_ieee8500_with_center_tap_transformers():
    """The IEEE 8500-node feeder (its center-tap transformers are three-winding
    single-phase units), not in the repository: set OPENKEITO_IEEE8500 to its
    Master.dss to run it (about 5 s)."""
    master = os.environ.get("OPENKEITO_IEEE8500")
    if not master:
        pytest.skip("set OPENKEITO_IEEE8500 to the Master.dss of the IEEE 8500-node feeder")
    conv = from_opendss(master, commands=["Set MaxIterations=100", "Set MaxControlIter=100"], end_time_s=0.02)
    transformers = [c for c in conv.model["components"] if c["type"] == "transformer"]
    # the center taps: one transformer of three windings each, no star node
    assert sum(len(c["windings"]) == 3 for c in transformers) > 1000
    assert not any("_star" in n for c in conv.model["components"] for n in _node_names(c))
    result = openkeito.run(conv.model)
    assert result.status == "completed"
    cmp_ = conv.compare(result)
    assert cmp_["max_abs_dv_complex_pu"] < 1e-8
    assert cmp_["max_abs_dva_degree"] < 1e-6


def test_ieee13_names_controls_and_regulators():
    conv = feeder("ieee13")
    assert "650.a" in conv.node_power_flow and conv.mapping["buses"]["650"] == "650"
    assert any("RegControl.reg1" in w for w in conv.warnings)
    taps = [c["rated_voltage_kv"] for c in conv.model["components"]
            if c["type"] == "transformer" and c["name"].startswith("transformer_reg")]
    assert len(taps) == 3 and all(kv[1] != kv[0] for kv in taps)
