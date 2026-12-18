"""The tutorials of docs/tutorial: their scripts run, and every number the
pages quote is the one the scripts compute. A change that moves a number
fails here until the page is updated with it."""

from __future__ import annotations

import importlib.util
import math
import sys
from pathlib import Path

import pytest

TUTORIAL = Path(__file__).resolve().parents[2] / "docs" / "tutorial"


def script(name: str):
    spec = importlib.util.spec_from_file_location(f"tutorial_{name}", TUTORIAL / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def page(name: str) -> str:
    # The pages break lines anywhere: compare with single spaces.
    return " ".join((TUTORIAL / f"{name}.md").read_text(encoding="utf-8").split())


def quoted(text: str, *numbers: str) -> None:
    for n in numbers:
        assert n in text, f"the page does not say {n!r}"


@pytest.fixture(scope="module")
def t0():
    values, result = script("00_first_run").numbers()
    return values, result


@pytest.fixture(scope="module")
def t1():
    return script("01_electrolyzer").numbers()


@pytest.fixture(scope="module")
def t2():
    return script("02_electrolyzer_plant").numbers()


@pytest.fixture(scope="module")
def t3():
    return script("03_electrolyzer_thermal").numbers()


def test_t0_numbers(t0):
    v, _ = t0
    text = page("00-first-run")
    assert v["status"] == "completed" and v["warnings"] == []
    assert v["rows"] == 10001 and v["columns"] == ["V(n3)", "I(L1)"]
    assert f"{v['peak_v']:.4f}" == "1.8545"
    assert f"{v['peak_time_ms']:.3f}" == "0.315"
    assert v["max_error_v"] < 3.05e-5
    # The closed form's peak: 1 + exp(-alpha pi / wd).
    wd = math.sqrt(1e8 - 500.0**2)
    assert 1 + math.exp(-500.0 * math.pi / wd) == pytest.approx(v["peak_v"], abs=2e-4)
    quoted(text, "1.8545 V", "0.315 ms", "3.0e-5 V", "10001 rows", "0.63 ms")
    assert 2 * math.pi / wd == pytest.approx(0.63e-3, abs=0.005e-3)


def test_t1_example(t1):
    v = t1[0]["example"]
    text = page("01-electrolyzer")
    assert v["status"] == "completed" and v["warnings"] == ["W183", "W220"]
    assert "1.32e-2" in v["w220_message"]
    assert f"{v['vdc_before_v']:.2f}" == "1098.19" and v["vdc_spread_before_v"] < 0.006
    assert f"{v['i_before_a']:.1f}" == "1360.7" and f"{v['i_end_a']:.1f}" == "1413.9"
    assert f"{100 * (v['i_end_a'] / v['i_before_a'] - 1):.1f}" == "3.9"
    assert f"{v['h2_before_kg_h']:.2f}" == "30.70" and f"{v['h2_end_kg_h']:.2f}" == "31.90"
    assert f"{v['rec_p_before_pu']:.4f}" == "-0.7500"
    assert f"{v['stack_p_before_mw']:.3f}" == "1.494"
    quoted(text, "1.32e-2", "1098.19 V within 0.006 V", "1360.7 A to 1413.9 A (+3.9 %)",
           "30.70 to 31.90 kg/h", "−0.7500 per unit", "takes 1.494 MW")


def test_t1_sizing(t1):
    v = t1[0]["sizing"]
    text = page("01-electrolyzer")
    at, hot = v["at_1p5"], v["at_1p5_50c"]
    assert f"{v['sized_area_m2']:.3f}" == "0.683"
    assert (f"{at['current_a']:.1f}", f"{at['voltage_v']:.2f}", f"{at['current_density_a_per_cm2']:.4f}",
            f"{at['cell_voltage_v']:.3f}", f"{at['hydrogen_kg_per_h']:.2f}", f"{at['energy_kwh_per_kg']:.1f}") == (
        "1364.9", "1098.98", "0.2007", "1.832", "30.80", "48.7")
    assert v["by_voltage_cells"] == 820 and f"{v['by_voltage_area_m2']:.3f}" == "0.500"
    assert (f"{hot['current_a']:.1f}", f"{hot['voltage_v']:.1f}", f"{hot['hydrogen_kg_per_h']:.2f}") == (
        "1328.8", "1128.9", "29.98")
    quoted(text, "# 0.683", '"current_a": 1364.9, "voltage_v": 1098.98, "current_density_a_per_cm2": 0.2007',
           '"cell_voltage_v": 1.832, "hydrogen_kg_per_h": 30.80, "energy_kwh_per_kg": 48.7',
           "820 cells of 0.500 m²", "1328.8 A and 1128.9 V", "29.98 kg/h instead of 30.80 kg/h")


def test_t1_operating_point(t1):
    v = t1[0]["thevenin"]
    step = t1[0]["power_step"]
    text = page("01-electrolyzer")
    z = complex(*v["impedance_ohm"])
    assert (f"{z.real:.5f}", f"{z.imag:.5f}") == ("0.00163", "0.01600")
    assert f"{v['short_circuit_mva']:.1f}" == "29.6"
    plain, op = v["operating_point_ac_1p5"], step["operating_point"]
    assert (f"{plain['voltage_kv']:.4f}", f"{plain['angle_deg']:.3f}") == ("0.6855", "-2.909")
    assert (f"{op['active_power_mw']:.4f}", f"{op['voltage_kv']:.4f}", f"{op['angle_deg']:.3f}") == (
        "-1.5057", "0.6855", "-2.920")
    quoted(text, "(0.00163+0.01600j) ohm, 29.6 MVA", '"voltage_kv": 0.6855, "angle_deg": -2.909}',
           '{"active_power_mw": -1.5057, "reactive_power_mvar": 0.0, "voltage_kv": 0.6855, "angle_deg": -2.920}',
           "29.6 MVA of short-circuit power")


def test_t1_power_step(t1):
    v = t1[0]["power_step"]
    held = t1[0]["held"]
    text = page("01-electrolyzer")
    assert [f"{y:.1f}" for y in v["table_y_v"]] == ["932.8", "1024.2", "1099.0", "1164.6"]
    assert v["status"] == "completed" and v["warnings"] == ["W183", "W220"]
    assert f"{v['vdc_start_v']:.2f}" == "1098.98" and v["vdc_spread_before_v"] < 0.004
    assert f"{v['p_stack_start_mw']:.4f}" == "1.5000" and f"{v['p_stack_end_mw']:.4f}" == "1.0000"
    assert f"{v['vdc_end_v']:.2f}" == "1024.20" and f"{v['i_end_a']:.1f}" == "976.4"
    assert f"{v['h2_start_kg_h']:.2f}" == "30.80" and f"{v['h2_end_kg_h']:.2f}" == "22.03"
    assert f"{1e3 * v['settle_1pct_s']:.1f}" == "55.6"
    quoted(text, "y = [932.8, 1024.2, 1099.0, 1164.6] V", "1098.98 V, and stays there within 0.004 V",
           "takes 1.5000 MW", "55.6 ms", "1.0000 MW at 1024.20 V and 976.4 A", "30.80 kg/h to 22.03 kg/h")
    stale, consistent = held["stale"], held["consistent"]
    assert stale["warnings"] == ["W183", "W220"] and consistent["warnings"] == ["W183"]
    assert f"{stale['p_stack_start_mw']:.3f}" == "1.494" and f"{stale['vdc_spread_v']:.2f}" == "0.95"
    assert consistent["vdc_spread_v"] < 0.004
    quoted(text, "starts at 1.494 MW", "by 0.95 V", "stays within 0.004 V and has no W220")


def test_t2_pem_cell(t2):
    v = t2[0]["pem_cell"]
    text = page("02-electrolyzer-plant")
    c = v["coefficients"]
    parts = v["resistance_ohm_cm2"]
    assert f"{v['reversible_voltage_v']:.5f}" == "1.19912" and f"{v['membrane_s_per_cm']:.5f}" == "0.16035"
    assert [f"{parts[k]:.5f}" for k in ("total", "membrane", "plates", "collectors")] == [
        "0.12313", "0.11101", "0.00936", "0.00276"]
    assert (f"{c['ohmic_coefficients'][0]:.4e}", f"{c['overvoltage_coefficients'][0]:.5f}",
            f"{c['current_density_coefficients'][0]:.5f}") == ("1.2313e-05", "0.13221", "0.05998")
    assert c["ohmic_coefficients"][1] == 0.0 and c["overvoltage_coefficients"][1:] == [0.0, 0.0]
    assert (f"{v['tafel_cell_voltage_v']:.5f}", f"{v['cell_voltage_v']:.5f}", f"{v['paper_cell_voltage_v']:.5f}",
            f"{v['one_each_cell_voltage_v']:.5f}") == ("1.91766", "1.91770", "1.91830", "1.91342")
    assert f"{1e3 * (v['paper_cell_voltage_v'] - v['tafel_cell_voltage_v']):.2f}" == "0.64"
    assert f"{1e3 * (v['paper_cell_voltage_v'] - v['one_each_cell_voltage_v']):.1f}" == "4.9"
    # The component is higher than the Tafel form by s log10(1 + i0_eff / j).
    s, i0 = c["overvoltage_coefficients"][0], v["i0_eff_a_per_cm2"]
    assert v["cell_voltage_v"] - v["tafel_cell_voltage_v"] == pytest.approx(
        s * math.log10(1 + i0 / 2.4374), rel=1e-6)
    assert [f"{v['plus_one_mv'][j]:.2f}" for j in ("2.0", "1.0", "0.1", "0.01")] == ["0.05", "0.10", "0.95", "8.85"]
    assert f"{i0:.3e}" == "1.667e-03"
    quoted(text, "# 1.19912 V", "# 0.16035 S/cm", "# 0.12313 ohm cm2", '"reversible_voltage_v": 1.19912',
           '"ohmic_coefficients": [1.2313e-05, 0.0]', '"overvoltage_coefficients": [0.13221, 0.0, 0.0]',
           '"current_density_coefficients": [0.05998, 0.0, 0.0]',
           "the membrane has 0.11101, the plates 0.00936 and the collectors 0.00276",
           "gives 1.91766 V and the component 1.91770 V", "1.91830 V per cell, 0.64 mV above",
           "1.91342 V, 4.9 mV below", "0.05 mV at 2 A/cm², 0.10 mV at 1 A/cm², 0.95 mV at 0.1 A/cm² and 8.85 mV",
           "i0,eff = 1.667e-3 A/cm²")


def test_t2_sizing_and_grid(t2):
    v = t2[0]["sizing"]
    g = t2[0]["grid"]
    text = page("02-electrolyzer-plant")
    alk, pem = v["alkaline"], v["pem"]
    assert (alk["cells"], pem["cells"]) == (589, 648)
    assert (f"{alk['area_m2']:.3f}", f"{pem['area_m2']:.4f}") == ("2.776", "0.4165")
    rows = []
    for x in (alk, pem):
        a, b = x["at_10"], x["at_6"]
        rows.append((f"{a['current_a']:.1f}", f"{a['voltage_v']:.2f}", f"{a['cell_voltage_v']:.3f}",
                     f"{a['hydrogen_kg_per_h']:.2f}", f"{a['energy_kwh_per_kg']:.1f}",
                     f"{b['voltage_v']:.2f}", f"{b['hydrogen_kg_per_h']:.2f}", f"{b['energy_kwh_per_kg']:.1f}"))
    assert rows == [("8326.5", "1200.98", "2.039", "184.44", "54.2", "1078.48", "123.23", "48.7"),
                    ("8330.4", "1200.42", "1.852", "203.01", "49.3", "1126.27", "129.82", "46.2")]
    assert f"{alk['at_6']['current_density_a_per_cm2']:.4f}" == "0.2004"
    assert f"{pem['at_6']['current_density_a_per_cm2']:.3f}" == "1.279"
    assert f"{pem['pfennig_stacks_in_series']:.2f}" == "25.92" and f"{pem['area_over_pfennig']:.2f}" == "0.69"
    quoted(text, "| Cells in series | 589 | 648 |", "| Electrode area | 2.776 m² | 0.4165 m² |",
           "| 8326.5 A, 1200.98 V | 8330.4 A, 1200.42 V |", "| 2.039 V | 1.852 V |",
           "| 184.44 kg/h, 54.2 kWh/kg | 203.01 kg/h, 49.3 kWh/kg |",
           "| 0.2004 A/cm², 1078.48 V | 1.279 A/cm², 1126.27 V |",
           "| 123.23 kg/h, 48.7 kWh/kg | 129.82 kg/h, 46.2 kWh/kg |", "648/25 = 25.92", "0.69 times its area")
    op = g["operating_point"]
    assert (f"{op['active_power_mw']:.4f}", f"{op['voltage_kv']:.4f}", f"{op['angle_deg']:.3f}") == (
        "-10.0444", "0.6715", "-8.743")
    assert f"{g['thevenin_short_circuit_mva']:.1f}" == "67.6"
    assert (f"{g['transformer_loading']:.2f}", f"{g['rectifier_current_pu']:.2f}") == ("0.80", "0.86")
    quoted(text, '{"active_power_mw": -10.0444, "reactive_power_mvar": 0.0, "voltage_kv": 0.6715, "angle_deg": -8.743}',
           "67.6 MVA of short-circuit power", "carries 0.80 of its 12.5 MVA", "0.86 of its rated current",
           "the bus is at 0.6715 kV")


def test_t2_power_step(t2):
    v = t2[0]["step"]
    text = page("02-electrolyzer-plant")
    alk, pem, pem_c, low = v["alkaline"], v["pem"], v["pem_guilbert_c"], v["alkaline_1100"]
    for x in (alk, pem, pem_c, low):
        assert x["status"] == "completed" and x["warnings"] == ["W183", "W220"]
        assert x["vdc_spread_before_v"] < 0.005
        assert f"{x['p_start_mw']:.4f}" == "10.0000" and abs(x["p_end_mw"] - 6.0) < 2e-3
    rows = [(f"{x['vdc_start_v']:.2f}", f"{x['vdc_end_v']:.2f}", f"{x['vdc_change_percent']:.1f}",
             f"{x['h2_start_kg_h']:.2f}", f"{x['h2_end_kg_h']:.2f}", f"{x['modulation_start']:.3f}",
             f"{x['modulation_end']:.3f}") for x in (alk, pem)]
    assert rows == [("1200.98", "1078.48", "-10.2", "184.44", "123.23", "0.917", "1.032"),
                    ("1200.42", "1126.27", "-6.2", "203.01", "129.82", "0.917", "0.988")]
    assert [f"{1e3 * x['settle_1pct_s']:.0f}" for x in (alk, pem, pem_c)] == ["50", "77", "220"]
    assert low["cells"] == 539 and (f"{low['vdc_start_v']:.2f}", f"{low['vdc_end_v']:.2f}",
                                    f"{low['modulation_end']:.3f}") == ("1099.03", "986.93", "1.127")
    assert low["modulation_end"] < 1.155
    quoted(text, "within 0.005 V", "from 50 ms after the step on with the alkaline stack and from 77 ms on",
           "| 1200.98 → 1078.48 V (−10.2 %) | 1200.42 → 1126.27 V (−6.2 %) |",
           "| 184.44 → 123.23 kg/h | 203.01 → 129.82 kg/h |", "| 0.917 → 1.032 | 0.917 → 0.988 |",
           "needs 1.032 against the limit of 1.155", "(539 cells)", "from 1099.03 V to 986.93 V",
           "needs 1.127 at 6 MW", "220 ms after the step instead of 77 ms")
    # The area resistance of the alkaline cell of tutorial 1 at 70 degC.
    stack = script("02_electrolyzer_plant").alkaline_like()
    r1, r2 = stack["ohmic_coefficients"]
    assert f"{1e4 * (r1 + r2 * 70.0):.2f}" == "1.88"
    quoted(text, "1.88 Ω·cm² at 70 °C against 0.123 Ω·cm²")


def test_t2_double_layer(t2):
    v = t2[0]["double_layer"]
    text = page("02-electrolyzer-plant")
    assert f"{v['guilbert_f_per_m2']:.0f}" == "22356"
    assert f"{0.035 * 37.26:.2f}" == "1.30" and f"{0.318 * 37.26:.1f}" == "11.8"
    tau = v["tau_s"]
    got = {k: tau[k] for k in tau}
    assert [f"{got[k]:.2f}" for k in ("pem 22356 F/m2 0.10 A/cm2", "alkaline 22356 F/m2 0.10 A/cm2",
                                      "alkaline 22356 F/m2 0.20 A/cm2", "alkaline 22356 F/m2 0.30 A/cm2")] == [
        "1.26", "1.13", "0.57", "0.38"]
    assert f"{got['pem 22356 F/m2 1.28 A/cm2']:.3f}" == "0.100"
    assert f"{1e3 * got['pem 22356 F/m2 2.00 A/cm2']:.0f}" == "64"
    assert [f"{1e6 * got[k]:.0f}" for k in ("pem 2 F/m2 0.10 A/cm2", "alkaline 2 F/m2 0.10 A/cm2",
                                            "alkaline 2 F/m2 0.20 A/cm2", "alkaline 2 F/m2 0.30 A/cm2")] == [
        "113", "101", "51", "34"]
    assert [f"{1e6 * got[k]:.1f}" for k in ("pem 2 F/m2 1.28 A/cm2", "pem 2 F/m2 2.00 A/cm2")] == ["9.0", "5.7"]
    assert got["pem 2 F/m2 1.28 A/cm2"] < 5e-5
    quoted(text, "| PEM, 22 356 F/m² | 1.26 s | | | 0.100 s | 64 ms |", "| PEM, 2 F/m² | 113 µs | | | 9.0 µs | 5.7 µs |",
           "| Alkaline, 22 356 F/m² | 1.13 s | 0.57 s | 0.38 s | | |",
           "| Alkaline, 2 F/m² | 101 µs | 51 µs | 34 µs | | |", "64 ms to 0.57 s", "1.30 s and 11.8 s")
    small, large = v["pem_step_2"], v["pem_step_22356"]
    for x in (small, large):
        assert x["status"] == "completed" and x["warnings"] == []
    assert f"{v['pem_step_v']:.2f}" == "-74.14"
    assert f"{100 * v['pem_ohmic_share']:.1f}" == "77.6"
    assert f"{100 * large['first_step_share']:.1f}" == "77.6"
    assert f"{1e3 * large['within_1pct_s']:.0f}" == "291" and f"{1e3 * small['within_1pct_s']:.1f}" == "0.1"
    assert f"{100 * small['first_step_share']:.1f}" == "104.8"
    assert f"{690 * math.sqrt(2 / 3):.1f}" == "563.4"
    quoted(text, "falls by 104.8 % of the whole change", "0.69 kV·√2/√3 = 563.4 V")
    quoted(text, "falls by 74.14 V in all", "77.6 % of the change at once", "after 291 ms", "after 0.1 ms")


def test_t3_example(t3):
    v = t3[0]["example"]
    text = page("03-electrolyzer-thermal")
    assert v["status"] == "completed" and v["warnings"] == ["W183"]
    assert v["steps"] == 160000 and v["t_start_c"] == 60.0
    # The heat made at the start is the 158.0 kW of Pfennig et al. (2025) on a capacity of 20 kJ/K.
    assert f"{v['q_gen_start_kw']:.2f}" == "158.03" and f"{v['p_start_kw']:.2f}" == "699.56"
    assert f"{v['heating_rate_k_per_s']:.2f}" == "7.90" and v["capacity_j_per_k"] == pytest.approx(20000.0)
    assert f"{1.0 / v['capacity_fraction']:.1f}" == "40.8"
    assert [f"{v['t_cross_s']:.4f}", f"{v['t_max_c']:.2f}", f"{v['t_max_time_s']:.4f}", f"{v['t_end_c']:.2f}"] == [
        "2.0208", "76.54", "2.7776", "75.41"]
    assert f"{v['h2_kg_h']:.2f}" == "13.75"
    assert [f"{v[k]:.4f}" for k in ("cell_v_start", "cell_v_end", "cell_v_min")] == ["1.9135", "1.8778", "1.8756"]
    assert v["cell_v_constant_60"] == v["cell_v_start"]
    assert [f"{v[k]:.2f}" for k in ("p_end_kw", "q_gen_end_kw", "q_cool_end_kw")] == ["686.52", "144.99", "143.81"]
    assert f"{v['mv_per_k']:.2f}" == f"{v['mv_per_k_python']:.2f}" == "-2.31"
    drop = 1e3 * (v["cell_v_start"] - v["cell_v_end"])
    assert f"{drop:.1f}" == "35.7" and f"{100 * drop / 1e3 / v['cell_v_start']:.1f}" == "1.9"
    assert f"{v['p_start_kw'] - v['p_end_kw']:.0f}" == "13"
    # Between two samples the stack is the equation of the Python package at the sampled temperature.
    assert v["check_settled_vs_python_v"] < 3e-10
    assert f"{1e3 * v['check_vs_python_v']:.2f}" == "0.98"
    assert v["restamps"] == 400
    assert [f"{v[k]:.1f}" for k in ("q_gen_at_peak_kw", "q_cool_at_peak_kw")] == ["144.2", "140.7"]
    assert f"{v['q_gen_start_kw'] * 1e3 / 815445.0:.2f}" == "0.19"
    quoted(text, "158.03 kW of heat from 699.56 kW of power", "(158.0 kW)", "7.90 K/s", "2.0208 s", "76.54 °C at 2.7776 s",
           "75.41 °C at 8 s", "13.75 kg/h", "| Temperature | 60.00 °C | 75.41 °C |",
           "| Cell voltage | 1.9135 V | 1.8778 V (lowest 1.8756 V) |", "| Stack power | 699.56 kW | 686.52 kW |",
           "| Heat made | 158.03 kW | 144.99 kW |", "| Cooling | 0 | 143.81 kW |", "falls by 2.31 mV/K",
           "takes 35.7 mV (1.9 %) off each cell", "a power less by 13 kW", "2.8e-10 V", "up to 0.98 mV of the 47.8 V",
           "1/40.8 of it", "0.19 K/s", "140.7 kW against 144.2 kW of heat", "20 kJ/K", "37.03025 V", "815 445 J/K")
    assert f"{25 * 1.48121:.5f}" == "37.03025" and f"{v['p_start_kw'] / 1e3 / 14624.0 * 1e6:.1f}" == "47.8"


def test_t3_sampler(t3):
    v = t3[0]["sampler"]
    text = page("03-electrolyzer-thermal")
    for x in v.values():
        assert x["status"] == "completed" and x["warnings"] == ["W183"]
    assert [x["factorizations"] for x in v.values()] == [611, 8017, 160007]
    assert v["20 ms"]["max_t_difference_k"] == 0.0 and v["20 ms"]["max_v_difference_v"] == 0.0
    assert f"{v['every step']['max_t_difference_k']:.4f}" == "0.0061"
    assert f"{1e3 * v['every step']['max_v_difference_v']:.1f}" == "10.4"
    assert f"{100 * v['every step']['max_v_difference_v'] / 47.8:.3f}" == "0.022"
    quoted(text, "factorizes 611 times in 160 000 steps", "takes 160 007", "takes 8 017", "0.0061 K at the most",
           "10.4 mV at most", "(0.022 % of 47.8 V)", "400 times in 8 s", "400 steps of 50 µs")
    # A sample steps the temperature by 0.15 K and the cell voltage by 0.34 mV at 1 s.
    r = t3[2]["20 ms"]
    k = int((r.time <= 1.0201).sum()) - 1
    t = r["S(t_sampled_c)"]
    assert f"{t[k] - t[k - 8]:.2f}" == "0.15"
    assert f"{1e3 * (r['V(dc)'][k + 4] - r['V(dc)'][k - 4]) / 25:.2f}" == "-0.34"
    assert f"{(t[k] - t[k - 8]) / 0.02:.1f}" == "7.4"
    quoted(text, "steps of 0.15 K", "steps of 0.34 mV a cell", "20 ms × 7.4 K/s = 0.15 K at 1 s")


def test_t3_limit(t3):
    v = t3[0]["limit_70"]
    text = page("03-electrolyzer-thermal")
    assert v["status"] == "completed" and v["warnings"] == ["W183", "W272"]
    assert v["above_grid_points"] == 133200 and v["steps"] + 1 == 160001
    assert f"{v['t_end_c']:.2f}" == "75.42" and f"{v['cell_v_end']:.4f}" == "1.8891"
    quoted(text, "above the maximum at 133 200 of its 160 001 grid points", "to 75.42 °C", "1.8891 V a cell")


def test_the_scripts_draw_their_figures(t0, t1, t2, t3, tmp_path):
    pytest.importorskip("matplotlib")
    script("00_first_run").figures(t0[1], tmp_path)
    script("01_electrolyzer").figures(t1[1], t1[2], tmp_path)
    script("02_electrolyzer_plant").figures(t2[1], t2[2], tmp_path)
    script("03_electrolyzer_thermal").figures(t3[1], t3[2], tmp_path)
    names = sorted(p.name for p in tmp_path.glob("*.png"))
    assert names == ["t0_rlc.png", "t1_example.png", "t1_polarization.png", "t1_power_step.png",
                     "t2_double_layer.png", "t2_polarization.png", "t2_power_step.png", "t3_sampler.png",
                     "t3_thermal.png"]
    for name in names:
        assert (tmp_path / name).stat().st_size > 10_000
        # Every figure the scripts draw is in the repository and on a page.
        assert (TUTORIAL / "figures" / name).is_file()
    pages = (page("00-first-run") + page("01-electrolyzer") + page("02-electrolyzer-plant")
             + page("03-electrolyzer-thermal"))
    assert all(f"figures/{n}" in pages for n in names)
    sys.modules.pop("tutorial_style", None)
