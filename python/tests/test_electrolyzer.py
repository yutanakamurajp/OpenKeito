"""openkeito.electrolyzer: the steady state of an electrolyzer_stack, and the
same stack solved by the simulator."""

import math

import pytest

import openkeito
from openkeito import electrolyzer

STACK = {
    "type": "electrolyzer_stack",
    "name": "EL1",
    "nodes": ["dc", "gnd"],
    "cells_in_series": 200,
    "electrode_area_m2": 2.5,
    "reversible_voltage_v": 1.18,
    "ohmic_coefficients": [2.18e-4, -4.25e-7],
    "overvoltage_coefficients": [0.11793, 0.0, 0.0],
    "current_density_coefficients": [-0.14529, 11.794, 395.68],
    "temperature_c": 70.0,
    "faraday_efficiency": 0.98,
}


def cell(j, t=70.0):
    return (
        1.18
        + (2.18e-4 - 4.25e-7 * t) * j
        + 0.11793 * math.log10((-0.14529 + 11.794 / t + 395.68 / t**2) * j + 1.0)
    )


def test_the_voltage_is_the_cell_voltage_times_the_cells():
    for j in [100.0, 1000.0, 20000.0]:
        v = electrolyzer.stack_voltage(STACK, j * 2.5)
        assert v == pytest.approx(200 * cell(j), rel=1e-14)


def test_the_current_inverts_the_voltage():
    for v in [200.0, 260.0, 330.0, 500.0]:
        i = electrolyzer.stack_current(STACK, v)
        assert electrolyzer.stack_voltage(STACK, i) == pytest.approx(v, rel=1e-13)


def test_the_table_gives_back_its_powers():
    x, y = electrolyzer.power_to_voltage_table(STACK, [0.0, 1.0, 0.5, 2.0])
    assert x == [0.0, 0.5, 1.0, 2.0]
    assert y == sorted(y)
    for p, v in zip(x[1:], y[1:]):
        i = electrolyzer.stack_current(STACK, v)
        assert v * i == pytest.approx(p * 1e6, rel=1e-9)
    with pytest.raises(ValueError):
        electrolyzer.power_to_voltage_table(STACK, [-1.0])


def test_hydrogen_follows_faraday():
    assert electrolyzer.hydrogen_mol_per_s(STACK, 1000.0) == pytest.approx(
        0.98 * 200 * 1000.0 / (2 * 96485.33212), rel=1e-15
    )


def test_the_state_at_a_power():
    at = electrolyzer.stack_at_power(STACK, 1.2)
    assert at["voltage_v"] * at["current_a"] == pytest.approx(1.2e6, rel=1e-12)
    assert at["voltage_v"] == pytest.approx(electrolyzer.stack_voltage(STACK, at["current_a"]), rel=1e-15)
    assert at["current_density_a_per_cm2"] == pytest.approx(at["current_a"] / 2.5e4, rel=1e-15)
    assert at["cell_voltage_v"] == pytest.approx(cell(at["current_a"] / 2.5), rel=1e-12)
    kg_h = 0.98 * 200 * at["current_a"] / (2 * 96485.33212) * 2.01588e-3 * 3600
    assert at["hydrogen_kg_per_h"] == pytest.approx(kg_h, rel=1e-14)
    assert at["energy_kwh_per_kg"] == pytest.approx(1.2e3 / kg_h, rel=1e-14)
    assert electrolyzer.stack_at_power(STACK, 0.0)["current_a"] == 0.0
    with pytest.raises(ValueError):
        electrolyzer.stack_at_power(STACK, -1.0)


def test_a_sized_stack_takes_its_power_at_its_current_density():
    sized = electrolyzer.size_stack(STACK, 10.0, 0.4, cells_in_series=300)
    assert sized["cells_in_series"] == 300
    assert {k: v for k, v in sized.items() if k not in ("cells_in_series", "electrode_area_m2")} == {
        k: v for k, v in STACK.items() if k not in ("cells_in_series", "electrode_area_m2")}
    at = electrolyzer.stack_at_power(sized, 10.0)
    assert at["current_density_a_per_cm2"] == pytest.approx(0.4, rel=1e-12)
    assert sized["electrode_area_m2"] == pytest.approx(10e6 / (300 * cell(4000.0) * 4000.0), rel=1e-14)
    # By a dc voltage: the number of cells nearest to it at that density.
    by_v = electrolyzer.size_stack(STACK, 10.0, 0.4, dc_voltage_v=1000.0)
    assert by_v["cells_in_series"] == round(1000.0 / cell(4000.0))
    assert electrolyzer.stack_at_power(by_v, 10.0)["voltage_v"] == pytest.approx(1000.0, abs=cell(4000.0) / 2)
    for bad in [dict(cells_in_series=300, dc_voltage_v=1000.0), {}, dict(cells_in_series=0),
                dict(cells_in_series=2.5)]:
        with pytest.raises(ValueError):
            electrolyzer.size_stack(STACK, 10.0, 0.4, **bad)
    with pytest.raises(ValueError):
        electrolyzer.size_stack(STACK, 0.0, 0.4, cells_in_series=300)


def test_the_simulator_draws_the_current_of_the_voltage():
    model = {
        "format": "openkeito-model",
        "version": "0.16",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "initialization": "steady_state"},
        "components": [
            {"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
             "waveform": {"type": "dc", "value": 330.0}},
            STACK,
        ],
        "outputs": [
            {"type": "branch_current", "component": "EL1"},
            {"type": "signal", "signal": "EL1.h2_mol_per_s"},
        ],
    }
    result = openkeito.run(model)
    i = electrolyzer.stack_current(STACK, 330.0)
    assert result["I(EL1)"][0] == pytest.approx(i, rel=1e-10)
    assert result["S(EL1.h2_mol_per_s)"][-1] == pytest.approx(
        electrolyzer.hydrogen_mol_per_s(STACK, i), rel=1e-10
    )
