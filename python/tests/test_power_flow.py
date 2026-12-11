"""openkeito.power_flow: the Thevenin equivalent at a bus and the operating
point of a converter behind it, against the closed form and the phasor
solution of the simulator."""

import cmath
import copy
import json
import math
from pathlib import Path

import pytest

import openkeito
from openkeito import electrolyzer, power_flow
from openkeito.convert import phasors

EXAMPLE = Path(__file__).resolve().parents[2] / "examples" / "electrolyzer.json"


def model():
    return json.loads(EXAMPLE.read_text(encoding="utf-8"))


def by_name(m, name):
    return next(c for c in m["components"] if c["name"] == name)


def test_the_equivalent_is_the_source_and_the_transformer():
    eq = power_flow.thevenin(model(), "ac", without=["REC"])
    # The source referred to 0.69 kV and the leakage of the transformer (6 %,
    # 0.6 % on 2.5 MVA at 0.69 kV), without a magnetizing branch.
    zb = 0.69**2 / 2.5
    z_t = complex(0.006, math.sqrt(0.06**2 - 0.006**2)) * zb
    z_s = complex(0.5, 2 * math.pi * 50 * 0.015) * (0.69 / 22.0) ** 2
    assert eq.impedance_ohm == pytest.approx(z_t + z_s, rel=2e-8)
    assert eq.voltage == pytest.approx(690.0 / math.sqrt(3.0), rel=1e-12, abs=1e-9)
    assert eq.line_voltage_kv == pytest.approx(0.69, rel=1e-12)
    assert eq.short_circuit_mva == pytest.approx(0.69**2 / abs(z_t + z_s), rel=2e-8)


def test_the_operating_point_is_where_the_phasor_solution_puts_the_bus():
    for p_mw, q_mvar in [(-1.5, 0.0), (-1.0, 0.3), (-0.5, -0.2)]:
        m = model()
        op = power_flow.converter_operating_point(m, "REC", active_power_mw=p_mw, reactive_power_mvar=q_mvar)
        assert op["active_power_mw"] == p_mw and op["reactive_power_mvar"] == q_mvar
        by_name(m, "REC")["operating_point"] = op
        m["simulation"]["end_time_s"] = m["simulation"]["time_step_s"]
        v = phasors(openkeito.run(m))["V(ac.a)"]
        assert math.sqrt(3.0) * abs(v) / 1e3 == pytest.approx(op["voltage_kv"], rel=1e-9)
        assert math.degrees(cmath.phase(v)) == pytest.approx(op["angle_deg"], abs=1e-8)


def test_the_clock_of_the_transformer_turns_the_equivalent():
    # Dyn1: the low-voltage side lags by 30 degrees; the impedance is the same.
    m = model()
    by_name(m, "T1")["vector_group"] = "Dyn1"
    eq = power_flow.thevenin(m, "ac", without=["REC"])
    plain = power_flow.thevenin(model(), "ac", without=["REC"])
    assert math.degrees(cmath.phase(eq.voltage)) == pytest.approx(-30.0, abs=1e-9)
    assert abs(eq.voltage) == pytest.approx(abs(plain.voltage), rel=1e-12)
    assert eq.impedance_ohm == pytest.approx(plain.impedance_ohm, rel=2e-8)
    op = power_flow.converter_operating_point(m, "REC", active_power_mw=-1.5, equivalent=eq)
    by_name(m, "REC")["operating_point"] = op
    m["simulation"]["end_time_s"] = m["simulation"]["time_step_s"]
    v = phasors(openkeito.run(m))["V(ac.a)"]
    assert math.sqrt(3.0) * abs(v) / 1e3 == pytest.approx(op["voltage_kv"], rel=1e-9)
    assert math.degrees(cmath.phase(v)) == pytest.approx(op["angle_deg"], abs=1e-8)
    assert op["angle_deg"] == pytest.approx(-30.0 - 2.909, abs=1e-3)


def test_a_load_of_constant_power_is_outside_the_equivalent():
    # python.md: a voltage_dependent_load of constant power on the bus is
    # taken at its own operating point, so the result is off by about 1.6 V.
    m = model()
    m["version"] = "0.17"
    m["components"].append({
        "type": "voltage_dependent_load", "name": "LD1", "bus": "ac", "rated_voltage_kv": 0.69,
        "rated_frequency_hz": 50.0, "active_power_mw": 0.5, "reactive_power_mvar": 0.3,
        "voltage_dependence": {"type": "exponential", "active_exponent": 0.0, "reactive_exponent": 0.0}})
    op = power_flow.converter_operating_point(m, "REC", active_power_mw=-1.5)
    by_name(m, "REC")["operating_point"] = op
    m["simulation"]["end_time_s"] = m["simulation"]["time_step_s"]
    v = phasors(openkeito.run(m))["V(ac.a)"]
    assert math.sqrt(3.0) * abs(v) - 1e3 * op["voltage_kv"] == pytest.approx(-1.6, abs=0.05)
    assert math.degrees(cmath.phase(v)) - op["angle_deg"] == pytest.approx(0.09, abs=0.01)


def test_the_example_has_the_operating_point_of_its_power():
    # The example writes 0.6855 kV and -2.93 deg for -1.5 MW.
    op = power_flow.converter_operating_point(model(), "REC")
    assert op["voltage_kv"] == pytest.approx(0.6855, abs=5e-5)
    assert op["angle_deg"] == pytest.approx(-2.93, abs=0.03)


def test_the_dc_power_adds_the_losses_of_the_reactor():
    m = model()
    op = power_flow.converter_operating_point(m, "REC", dc_power_mw=-1.5)
    # 0.005 per unit of 2 MVA at about 1.5/2 per unit of current: about 5.7 kW.
    assert -1.5 - op["active_power_mw"] == pytest.approx(0.0057, rel=0.02)
    by_name(m, "REC")["operating_point"] = op
    m["simulation"]["end_time_s"] = 0.05
    m["controls"][1]["after"] = 0.0
    r = openkeito.run(m)
    assert r["S(EL1.i)"][0] * r["V(dc)"][0] == pytest.approx(1.5e6, rel=1e-8)
    stack = by_name(m, "EL1")
    assert r["V(dc)"][0] == pytest.approx(electrolyzer.stack_at_power(stack, 1.5)["voltage_v"], rel=1e-9)
    assert [w["code"] for w in r.warnings] == ["W183"]


def test_the_model_is_not_changed_and_bad_requests_are_refused():
    m = model()
    before = copy.deepcopy(m)
    eq = power_flow.thevenin(m, "ac", without=["REC"])
    assert m == before
    with pytest.raises(ValueError, match="no operating point"):
        power_flow.converter_operating_point(m, "REC", active_power_mw=-100.0, equivalent=eq)
    with pytest.raises(ValueError, match="not both"):
        power_flow.converter_operating_point(m, "REC", active_power_mw=-1.0, dc_power_mw=-1.0)
    with pytest.raises(ValueError, match="not one of"):
        power_flow.converter_operating_point(m, "EL1")
    with pytest.raises(ValueError, match="no component"):
        power_flow.converter_operating_point(m, "NOPE")
    with pytest.raises(ValueError, match="no converter on bus"):
        power_flow.thevenin(m, "grid")
    # A path works as a model, and one name as without.
    assert power_flow.thevenin(EXAMPLE, "ac", without="REC").impedance_ohm == pytest.approx(eq.impedance_ohm)
    assert power_flow.thevenin(EXAMPLE, "ac", without="REC").frequency_hz == 50.0
