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


def test_the_scripts_draw_their_figures(t0, t1, tmp_path):
    pytest.importorskip("matplotlib")
    script("00_first_run").figures(t0[1], tmp_path)
    script("01_electrolyzer").figures(t1[1], t1[2], tmp_path)
    names = sorted(p.name for p in tmp_path.glob("*.png"))
    assert names == ["t0_rlc.png", "t1_example.png", "t1_polarization.png", "t1_power_step.png"]
    for name in names:
        assert (tmp_path / name).stat().st_size > 10_000
        # Every figure the scripts draw is in the repository and on a page.
        assert (TUTORIAL / "figures" / name).is_file()
    pages = page("00-first-run") + page("01-electrolyzer")
    assert all(f"figures/{n}" in pages for n in names)
    sys.modules.pop("tutorial_style", None)
