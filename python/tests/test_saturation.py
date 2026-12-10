"""Magnetic saturation of a synchronous machine (format 0.20) in Python: the
points that ``dynamics.saturation_curve`` makes of the two forms, the factor
``dynamics.saturation_factor`` against the machine, and ``machine_inputs``
against the field voltage the machine starts with."""

from __future__ import annotations

import math

import pytest

import openkeito
from openkeito.dynamics import saturation_curve, saturation_factor
from openkeito.transition import machine_inputs


def _machine(saturation: dict | None, initialization: str = "include") -> dict:
    """The generator of Kundur's examples 3.1 and 3.2 (555 MVA, 24 kV,
    60 Hz) delivering 0.9 + j0.3 per unit at 1 per unit."""
    machine = {
        "type": "synchronous_machine", "name": "G1", "bus": "b1",
        "rated_power_mva": 555.0, "rated_voltage_kv": 24.0, "frequency_hz": 60.0,
        "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.3, "xq_transient_pu": 0.65,
        "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.003,
        "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0,
        "tq0_subtransient_s": 0.07, "inertia_h_s": 3.5,
        "operating_point": {"active_power_mw": 499.5, "reactive_power_mvar": 166.5, "voltage_pu": 1.0},
    }
    if saturation is not None:
        machine["saturation"] = saturation
    if initialization != "include":
        machine["initialization"] = initialization
    return machine


def _model(machine: dict) -> dict:
    """The machine on a constant-impedance load that takes its operating
    point at 1 per unit."""
    load = {"type": "three_phase_load", "name": "LOAD", "bus": "b1",
            "rated_voltage_kv": 24.0, "rated_frequency_hz": 60.0,
            "active_power_mw": 499.5, "reactive_power_mvar": 166.5}
    signals = ("initial_field_voltage_pu", "field_current_pu", "terminal_voltage_pu")
    return {
        "format": "openkeito-model", "version": "0.20", "name": "saturated machine on a load",
        "simulation": {"time_step_s": 1e-4, "end_time_s": 0.02, "initialization": "steady_state"},
        "components": [machine, load],
        "controls": [{"type": "measurement", "name": n,
                      "quantity": {"type": "component_signal", "component": "G1", "signal": n}}
                     for n in signals],
        "outputs": [{"type": "signal", "signal": n} for n in signals],
    }


KUNDUR = {"asat": 0.031, "bsat": 6.93, "psi_t1": 0.8}


def _exponential(v: float) -> float:
    return KUNDUR["asat"] * math.exp(KUNDUR["bsat"] * (v - KUNDUR["psi_t1"])) if v > KUNDUR["psi_t1"] else 0.0


def test_the_curve_of_asat_bsat_starts_on_the_air_gap_line_and_takes_the_exponential():
    curve = saturation_curve(**KUNDUR)
    assert curve[0] == [0.8, 0.8]
    assert [p[1] for p in curve[1:]] == pytest.approx([0.85 + 0.05 * k for k in range(14)])
    for i, v in curve[1:]:
        assert i - v == pytest.approx(_exponential(v), rel=1e-14)
    # Between the points the machine joins psi_I / V by a monotone cubic. In
    # the first interval it rises from 0 (where the form jumps); the slope it
    # takes there and the end slope (that of the last secant) move the second
    # and the last interval; between 0.9 and 1.45 it is the exponential to
    # 2.8e-4 (relative).
    saturation = {"open_circuit_curve": curve, "q_axis": "same"}
    worst = {}
    for lo, hi in zip(curve, curve[1:]):
        a, b = lo[1], hi[1]
        worst[round(a, 2)] = max(
            abs((v / saturation_factor(saturation, v) - v) - _exponential(v)) / _exponential(v)
            for v in (a + (b - a) * k / 200 for k in range(1, 200)))
    print({k: f"{w:.2e}" for k, w in worst.items()})
    assert max(w for a, w in worst.items() if 0.9 <= a < 1.45) < 3e-4
    assert worst[0.85] < 0.03 and worst[1.45] < 0.01


def test_the_curve_of_two_factors_has_them():
    curve = saturation_curve(s10=0.1, s12=0.4)
    a = curve[0][1]
    assert curve[0] == [a, a] and 0 < a < 1
    saturation = {"open_circuit_curve": curve, "q_axis": "none"}
    for v, s in ((1.0, 0.1), (1.2, 0.4)):
        assert any(p[1] == pytest.approx(v) for p in curve)
        assert 1.0 / saturation_factor(saturation, v) - 1.0 == pytest.approx(s, rel=1e-12)
    with pytest.raises(ValueError):
        saturation_curve(s10=0.1, s12=0.1)
    with pytest.raises(ValueError):
        saturation_curve(asat=0.03, bsat=7.0)
    with pytest.raises(ValueError):
        saturation_curve(**KUNDUR, s10=0.1)


def test_a_curve_whose_ratio_falls_is_refused():
    """psi_I / V of the exponential form falls below V = 1 / Bsat: with
    Bsat = 1 and psi_T1 = 0.5 the points from 0.55 to 1 would be E284."""
    with pytest.raises(ValueError, match="E284"):
        saturation_curve(asat=0.03, bsat=1.0, psi_t1=0.5)
    curve = saturation_curve(asat=0.03, bsat=1.0, psi_t1=0.5, voltages=[1.0, 1.1, 1.2])
    model = _model(_machine({"open_circuit_curve": curve, "q_axis": "same"}))
    assert openkeito.validate(model)["errors"] == []


def test_the_curves_validate():
    for curve in (saturation_curve(**KUNDUR), saturation_curve(s10=0.1, s12=0.4)):
        model = _model(_machine({"open_circuit_curve": curve, "q_axis": "same"}))
        assert openkeito.validate(model)["errors"] == []


@pytest.mark.parametrize("q_axis", ["same", "none"])
@pytest.mark.parametrize("initialization", ["include", "operating_point"])
def test_machine_inputs_are_those_the_saturated_machine_starts_with(q_axis, initialization):
    """From its operating point the machine starts with the field voltage of
    ``machine_inputs`` to rounding; from the phasor solution of the load,
    whose operating point is the same, also."""
    saturation = {"open_circuit_curve": saturation_curve(**KUNDUR), "q_axis": q_axis}
    machine = _machine(saturation, initialization)
    efd, _ = machine_inputs(machine)
    unsaturated, _ = machine_inputs(_machine(None))
    result = openkeito.run(_model(machine))
    assert result.status == "completed"
    print(f"{q_axis} {initialization}: Efd {efd:.10f} (unsaturated {unsaturated:.10f}), "
          f"machine {result['S(initial_field_voltage_pu)'][0]:.10f}")
    assert result["S(initial_field_voltage_pu)"][0] == pytest.approx(efd, rel=1e-9)
    assert efd > unsaturated + 0.05
