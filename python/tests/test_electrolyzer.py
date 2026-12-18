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


# Pfennig et al. (2025), Table 6: a PEM cell at 60 degC.
PEM_60C = dict(
    temperature_c=60.0,
    reversible_voltage_v=1.229 - 8.5e-4 * (333.15 - 298.0),
    area_resistance_ohm_cm2=0.1,
    exchange_current_density_a_per_cm2=(1.0000001e-5, 0.278),
    charge_transfer_coefficients=(0.5, 0.5),
)


def tafel_cell(j_a_per_cm2, *, temperature_c, reversible_voltage_v, area_resistance_ohm_cm2,
               exchange_current_density_a_per_cm2, charge_transfer_coefficients, electrons=2.0):
    """The Tafel form written out term by term."""
    rt_nf = electrolyzer.GAS_J_PER_MOL_K * (temperature_c + 273.15) / (
        electrons * electrolyzer.FARADAY_C_PER_MOL)
    act = sum(math.log(j_a_per_cm2 / i0) / a for i0, a in
              zip(exchange_current_density_a_per_cm2, charge_transfer_coefficients))
    return reversible_voltage_v + area_resistance_ohm_cm2 * j_a_per_cm2 + rt_nf * act


@pytest.mark.parametrize("case", [
    PEM_60C,
    dict(PEM_60C, temperature_c=80.0, charge_transfer_coefficients=(0.7, 0.4)),
    dict(PEM_60C, temperature_c=30.0, exchange_current_density_a_per_cm2=(0.0042, 0.382)),
])
def test_the_tafel_form_maps_to_the_component_but_for_the_plus_one(case):
    coeffs = electrolyzer.tafel_coefficients(**case)
    unit = dict(STACK, cells_in_series=1, electrode_area_m2=1.0, **coeffs)
    s = coeffs["overvoltage_coefficients"][0]
    i0_eff = 1e-4 / coeffs["current_density_coefficients"][0]  # A/cm2
    for j in [0.01, 0.05, 0.1, 0.5, 1.0, 2.0, 3.0]:
        component = electrolyzer.stack_voltage(unit, j * 1e4)
        gap = s * math.log10(1.0 + i0_eff / j)
        assert component - tafel_cell(j, **case) == pytest.approx(gap, rel=1e-9, abs=1e-13)


def test_the_effective_exchange_current_density():
    coeffs = electrolyzer.tafel_coefficients(**dict(PEM_60C, charge_transfer_coefficients=(0.7, 0.4)))
    w = (1 / 0.7, 1 / 0.4)
    i0_eff = math.exp((w[0] * math.log(1.0000001e-5) + w[1] * math.log(0.278)) / sum(w))
    assert coeffs["current_density_coefficients"] == pytest.approx([1e-4 / i0_eff, 0.0, 0.0], rel=1e-12)
    # Equal coefficients: the geometric mean, and s = 4 ln(10) R T / (2 F).
    coeffs = electrolyzer.tafel_coefficients(**PEM_60C)
    assert 1e-4 / coeffs["current_density_coefficients"][0] == pytest.approx(
        math.sqrt(1.0000001e-5 * 0.278), rel=1e-12)
    assert coeffs["overvoltage_coefficients"] == pytest.approx([0.132208, 0.0, 0.0], abs=1e-6)
    assert coeffs["ohmic_coefficients"] == [pytest.approx(1e-5), 0.0]


def test_the_tafel_coefficients_refuse_wrong_values():
    for bad in [dict(area_resistance_ohm_cm2=0.0), dict(exchange_current_density_a_per_cm2=(0.0, 0.278)),
                dict(charge_transfer_coefficients=(0.5, -0.5)), dict(temperature_c=0.0),
                dict(exchange_current_density_a_per_cm2=(1e-5,))]:
        with pytest.raises(ValueError):
            electrolyzer.tafel_coefficients(**dict(PEM_60C, **bad))


# ---------------------------------------------------------------------------
# The physical Tafel form of a PEM cell (format 0.22, the `tafel` block): the
# cell of Pfennig et al. (2025), Tables 2 and 6 and Eqs. 13-21, at every
# temperature, in kelvin.

PF = dict(i0an=1.0000001e-5, i0cat=0.278, a_an=0.5, a_cat=0.5, n=2.0, lam=22.0,
          d_me=178e-4, d_bp=1.2, d_cc=0.2, s_bp=133.3, s_cc=145.0)  # A/cm2, cm, S/cm


def pf_u_rev(t_c):
    return 1.229 - 8.5e-4 * (t_c + 273.15 - 298.0)


def pf_r_membrane(t_c):
    """ohm cm2: the membrane (Eqs. 20-21)."""
    s = (0.005139 * PF["lam"] - 0.00326) * math.exp(1268.0 * (1 / 303.0 - 1 / (t_c + 273.15)))
    return PF["d_me"] / s


PF_R_OTHER = PF["d_bp"] / PF["s_bp"] + PF["d_cc"] / PF["s_cc"]  # ohm cm2


def pf_cell(j, t_c, i0an=None, i0cat=None):
    """The cell voltage of the paper in volt at j in A/cm2 (no "+1")."""
    i0an = PF["i0an"] if i0an is None else i0an
    i0cat = PF["i0cat"] if i0cat is None else i0cat
    rt_nf = electrolyzer.GAS_J_PER_MOL_K * (t_c + 273.15) / (PF["n"] * electrolyzer.FARADAY_C_PER_MOL)
    act = rt_nf * (math.log(j / i0an) / PF["a_an"] + math.log(j / i0cat) / PF["a_cat"])
    return pf_u_rev(t_c) + act + (pf_r_membrane(t_c) + PF_R_OTHER) * j


def pf_i0_eff(i0an, i0cat):
    w = (1 / PF["a_an"], 1 / PF["a_cat"])
    return math.exp((w[0] * math.log(i0an) + w[1] * math.log(i0cat)) / sum(w))


PEM = {
    "type": "electrolyzer_stack",
    "name": "PEM1",
    "nodes": ["dc", "gnd"],
    "cells_in_series": 25,
    "electrode_area_m2": 0.6,
    "temperature_c": 60.0,
    "reversible_voltage_v": pf_u_rev(60.0),
    "reversible_voltage_slope_v_per_c": -8.5e-4,
    "tafel": {
        "electrons": 2,
        "anode": {"exchange_current_density_a_per_m2": PF["i0an"] * 1e4,
                  "charge_transfer_coefficient": 0.5},
        "cathode": {"exchange_current_density_a_per_m2": PF["i0cat"] * 1e4,
                    "charge_transfer_coefficient": 0.5},
        "membrane_area_resistance_ohm_m2": pf_r_membrane(60.0) * 1e-4,
        "membrane_arrhenius_k": 1268.0,
        "other_area_resistance_ohm_m2": PF_R_OTHER * 1e-4,
    },
}


def pem_cell_voltage(j_a_per_cm2, t_c=None, stack=PEM):
    """The cell voltage of the component (with its "+1") in volt."""
    area = stack["electrode_area_m2"]
    i = j_a_per_cm2 * 1e4 * area
    return electrolyzer.stack_voltage(stack, i, temperature_c=t_c) / stack["cells_in_series"]


def test_the_pem_stack_at_60_degc_is_the_cell_of_the_paper():
    # 2.4374 A/cm2 at 60 degC: 1.91342 V from the equations of the paper (its
    # table gives 1.9183 V); the component's "+1" adds s log10(1 + i0/j), 0.04 mV.
    j = 2.4374
    assert pf_cell(j, 60.0) == pytest.approx(1.91342, abs=5e-6)
    i0_eff = pf_i0_eff(PF["i0an"], PF["i0cat"])
    s = math.log(10.0) * electrolyzer.GAS_J_PER_MOL_K * 333.15 / (
        2 * electrolyzer.FARADAY_C_PER_MOL) * 4.0
    u = pem_cell_voltage(j)
    assert u == pytest.approx(pf_cell(j, 60.0) + s * math.log10(1.0 + i0_eff / j), abs=1e-12)
    assert u == pytest.approx(1.91342, abs=1e-4)
    # The same cell through the helper that fixes the temperature (60 degC):
    # the very same numbers.
    fixed = electrolyzer.tafel_coefficients(
        temperature_c=60.0,
        reversible_voltage_v=pf_u_rev(60.0),
        area_resistance_ohm_cm2=pf_r_membrane(60.0) + PF_R_OTHER,
        exchange_current_density_a_per_cm2=(PF["i0an"], PF["i0cat"]),
    )
    unit = dict(PEM, cells_in_series=1, electrode_area_m2=1.0)
    for j in [0.01, 0.1, 1.0, 2.4374, 3.0]:
        ulleberg = {k: v for k, v in dict(unit, **fixed).items() if k != "tafel"}
        fixed_v = electrolyzer.stack_voltage(ulleberg, j * 1e4)
        assert electrolyzer.stack_voltage(unit, j * 1e4) == pytest.approx(fixed_v, rel=1e-12)


@pytest.mark.parametrize("t_c", [20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0])
def test_the_physical_form_holds_from_20_to_90_degc(t_c):
    i0_eff = pf_i0_eff(PF["i0an"], PF["i0cat"])
    s = math.log(10.0) * electrolyzer.GAS_J_PER_MOL_K * (t_c + 273.15) / (
        2 * electrolyzer.FARADAY_C_PER_MOL) * 4.0
    for j in [0.01, 0.05, 0.1, 0.5, 1.0, 2.0, 2.4374, 3.0]:
        expected = pf_cell(j, t_c) + s * math.log10(1.0 + i0_eff / j)
        assert pem_cell_voltage(j, t_c) == pytest.approx(expected, abs=1e-12)
        if j >= 0.1:  # the "+1" is at most 1 mV from 0.1 A/cm2
            assert abs(pem_cell_voltage(j, t_c) - pf_cell(j, t_c)) < 1.1e-3


def test_figure_8_of_the_paper_at_3_a_per_cm2_from_0_to_90_degc():
    # Read off the figure (about +-10 mV): 0 degC is evaluated directly.
    for t_c, read in [(0.0, 2.4), (30.0, 2.14), (60.0, 2.0), (90.0, 1.925)]:
        assert abs(pem_cell_voltage(3.0, t_c) - read) < 10e-3, t_c


def test_the_pem_stack_cools_to_below_0_degc_and_refuses_absolute_zero():
    assert pem_cell_voltage(1.0, -10.0) > pem_cell_voltage(1.0, 0.0) > pem_cell_voltage(1.0, 60.0)
    with pytest.raises(ValueError):
        electrolyzer.stack_voltage(PEM, 1000.0, temperature_c=-273.15)


def test_the_exchange_current_densities_follow_an_activation_energy():
    ea = {"anode": 40e3, "cathode": 20e3}
    stack = {**PEM, "tafel": {**PEM["tafel"],
        "anode": {**PEM["tafel"]["anode"], "activation_energy_j_per_mol": ea["anode"]},
        "cathode": {**PEM["tafel"]["cathode"], "activation_energy_j_per_mol": ea["cathode"]}}}
    for t_c in [20.0, 60.0, 90.0]:
        x = 1.0 / (t_c + 273.15) - 1.0 / 333.15
        k = {s: math.exp(-e / electrolyzer.GAS_J_PER_MOL_K * x) for s, e in ea.items()}
        j = 1.0
        expected = (pf_cell(j, t_c, PF["i0an"] * k["anode"], PF["i0cat"] * k["cathode"])
                    + 4.0 * math.log(10.0) * electrolyzer.GAS_J_PER_MOL_K * (t_c + 273.15)
                    / (2 * electrolyzer.FARADAY_C_PER_MOL)
                    * math.log10(1.0 + pf_i0_eff(PF["i0an"] * k["anode"], PF["i0cat"] * k["cathode"]) / j))
        assert pem_cell_voltage(j, t_c, stack) == pytest.approx(expected, abs=1e-12)
    # A hotter cell has the larger exchange current density: it falls by more
    # than without the activation energy, and at 60 degC they agree.
    assert pem_cell_voltage(1.0, 90.0, stack) < pem_cell_voltage(1.0, 90.0)
    assert pem_cell_voltage(1.0, 60.0, stack) == pem_cell_voltage(1.0, 60.0)


def test_the_slope_of_the_reversible_voltage_applies_to_either_form():
    k = -8.5e-4
    ull = dict(STACK, reversible_voltage_slope_v_per_c=k)
    # At the temperature of the stack the slope does nothing.
    assert electrolyzer.stack_voltage(ull, 1000.0) == electrolyzer.stack_voltage(STACK, 1000.0)
    # Away from it u_rev moves by k (T - T0) a cell.
    no_slope = electrolyzer.stack_voltage(STACK, 1000.0, temperature_c=50.0)
    assert electrolyzer.stack_voltage(ull, 1000.0, temperature_c=50.0) == pytest.approx(
        no_slope + 200 * k * (50.0 - 70.0), rel=1e-14)
    assert electrolyzer.stack_voltage(STACK, 1000.0, temperature_c=70.0) == \
        electrolyzer.stack_voltage(STACK, 1000.0)


def test_the_functions_evaluate_the_pem_stack_at_another_temperature():
    for t_c in [10.0, 60.0, 85.0]:
        v = 40.0
        i = electrolyzer.stack_current(PEM, v, temperature_c=t_c)
        assert electrolyzer.stack_voltage(PEM, i, temperature_c=t_c) == pytest.approx(v, rel=1e-13)
        at = electrolyzer.stack_at_power(PEM, 0.5, temperature_c=t_c)
        assert at["voltage_v"] * at["current_a"] == pytest.approx(0.5e6, rel=1e-12)
        assert at["cell_voltage_v"] == pytest.approx(
            pem_cell_voltage(at["current_density_a_per_cm2"], t_c), rel=1e-12)
        x, y = electrolyzer.power_to_voltage_table(PEM, [0.0, 0.2, 0.5], temperature_c=t_c)
        assert y[2] == pytest.approx(at["voltage_v"], rel=1e-12)
    # A hotter stack takes the same power at a lower voltage.
    cold = electrolyzer.stack_at_power(PEM, 0.5, temperature_c=20.0)["voltage_v"]
    hot = electrolyzer.stack_at_power(PEM, 0.5, temperature_c=80.0)["voltage_v"]
    assert hot < cold
    # Sizing: the area for a current density, at a temperature.
    sized = electrolyzer.size_stack(PEM, 1.0, 2.0, cells_in_series=30, temperature_c=40.0)
    assert sized["tafel"] == PEM["tafel"] and sized["temperature_c"] == 60.0
    assert sized["electrode_area_m2"] == pytest.approx(
        1e6 / (30 * pem_cell_voltage(2.0, 40.0) * 2e4), rel=1e-12)
    at = electrolyzer.stack_at_power(sized, 1.0, temperature_c=40.0)
    assert at["current_density_a_per_cm2"] == pytest.approx(2.0, rel=1e-12)


def test_the_two_forms_exclude_each_other():
    ull_fields = {k: STACK[k] for k in ("ohmic_coefficients", "overvoltage_coefficients",
                                         "current_density_coefficients")}
    with pytest.raises(ValueError):
        electrolyzer.stack_voltage({**PEM, **ull_fields}, 100.0)
    with pytest.raises(ValueError):
        electrolyzer.stack_voltage({k: v for k, v in PEM.items() if k != "tafel"}, 100.0)
    with pytest.raises(ValueError):
        electrolyzer.stack_voltage({k: v for k, v in STACK.items() if k != "overvoltage_coefficients"}, 100.0)


@pytest.mark.parametrize("edit", [
    lambda t: t.update(electrons=0),
    lambda t: t["anode"].update(exchange_current_density_a_per_m2=0.0),
    lambda t: t["cathode"].update(charge_transfer_coefficient=0.0),
    lambda t: t["cathode"].update(activation_energy_j_per_mol=-1.0),
    lambda t: t.update(membrane_area_resistance_ohm_m2=-1e-6),
    lambda t: t.update(other_area_resistance_ohm_m2=-1e-6),
    lambda t: t.update(membrane_area_resistance_ohm_m2=0.0, other_area_resistance_ohm_m2=0.0),
])
def test_the_tafel_block_refuses_wrong_values(edit):
    import copy
    stack = copy.deepcopy(PEM)
    edit(stack["tafel"])
    with pytest.raises(ValueError):
        electrolyzer.stack_voltage(stack, 100.0)


@pytest.mark.parametrize("t_c", [20.0, 60.0, 90.0])
def test_the_simulator_solves_the_pem_stack_at_the_temperature_of_a_signal(t_c):
    v = 40.0
    model = {
        "format": "openkeito-model",
        "version": "0.22",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
        "components": [
            {"type": "voltage_source", "name": "V", "nodes": ["dc", "gnd"],
             "waveform": {"type": "dc", "value": v}},
            dict(PEM, temperature_signal="T", minimum_temperature_c=-10.0, maximum_temperature_c=95.0),
        ],
        "controls": [{"type": "constant", "name": "T", "value": t_c}],
        "outputs": [{"type": "branch_current", "component": "PEM1"}],
    }
    result = openkeito.run(model)
    expected = electrolyzer.stack_current(PEM, v, temperature_c=t_c)
    assert result["I(PEM1)"][-1] == pytest.approx(expected, rel=1e-9)


def _linear_fit(xs, ys):
    """Slope and intercept of the least-squares line through the points."""
    n = len(xs)
    mx, my = sum(xs) / n, sum(ys) / n
    slope = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sum((x - mx) ** 2 for x in xs)
    return slope, my - slope * mx


@pytest.mark.parametrize("low, high, miss_mv", [(40.0, 80.0, 9.68), (20.0, 90.0, 37.34)])
def test_the_ulleberg_form_cannot_follow_the_membrane_of_a_pem_cell(low, high, miss_mv):
    """What the physical form avoids: the coefficients of Ulleberg (r linear in T, s linear
    in T, t constant, the slope of u_rev) fitted once over a range of temperatures give
    the exact s, t and u_rev of the paper but a straight line for the Arrhenius
    resistance of its membrane, and miss the cell voltage by many millivolts (0.1 to
    3 A/cm2, every 1/70 of the range). The "+1" alone is at most 1.04 mV of it."""
    temperatures = [low + (high - low) * k / 70 for k in range(71)]
    r2, r1 = _linear_fit(temperatures, [pf_r_membrane(t) + PF_R_OTHER for t in temperatures])
    s2 = math.log(10.0) * electrolyzer.GAS_J_PER_MOL_K / (2 * electrolyzer.FARADAY_C_PER_MOL) * 4.0
    s1 = s2 * 273.15
    i0_eff = pf_i0_eff(PF["i0an"], PF["i0cat"])
    worst = worst_plus_one = 0.0
    for t in temperatures:
        for j in [0.1, 0.5, 1.0, 2.0, 2.4374, 3.0]:
            fitted = (pf_u_rev(t) + (r1 + r2 * t) * j + (s1 + s2 * t) * math.log10(j / i0_eff + 1.0))
            exact_r = (pf_u_rev(t) + (pf_r_membrane(t) + PF_R_OTHER) * j
                       + (s1 + s2 * t) * math.log10(j / i0_eff + 1.0))
            worst = max(worst, abs(fitted - pf_cell(j, t)))
            worst_plus_one = max(worst_plus_one, abs(exact_r - pf_cell(j, t)))
    assert 1e3 * worst == pytest.approx(miss_mv, abs=0.01)
    assert 1e3 * worst_plus_one < 1.05
    # The physical form is exact but for the "+1" at every one of these points.
    for t in temperatures:
        for j in [0.1, 0.5, 1.0, 2.0, 2.4374, 3.0]:
            assert abs(pem_cell_voltage(j, t) - pf_cell(j, t)) < 1.05e-3
    # Below 0.1 A/cm2 the "+1" grows: 9 mV at 0.01 A/cm2 and 60 degC.
    assert 8.5e-3 < pem_cell_voltage(0.01, 60.0) - pf_cell(0.01, 60.0) < 9.5e-3
