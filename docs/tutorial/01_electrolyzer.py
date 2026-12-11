"""Tutorial 1 (docs/tutorial/01-electrolyzer.md): an electrolyzer behind a
rectifier.

Runs examples/electrolyzer.json, sizes its stack, finds the operating point
of the rectifier for a power of the stack, commands a step of that power and
draws figures 1.1 to 1.3. From the root of the repository:

    python docs/tutorial/01_electrolyzer.py              # figures into docs/tutorial/figures
    python docs/tutorial/01_electrolyzer.py --out DIR    # elsewhere

It prints the numbers that the page quotes (the test python/tests/test_tutorial.py
checks them)."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

import numpy as np

import openkeito
from openkeito import electrolyzer, power_flow

HERE = Path(__file__).resolve().parent
EXAMPLE = HERE.parents[1] / "examples" / "electrolyzer.json"
KG_PER_H = electrolyzer.HYDROGEN_KG_PER_MOL * 3600.0   # (kg/h) per (mol/s)


def load() -> dict:
    return json.loads(EXAMPLE.read_text(encoding="utf-8"))


def component(model: dict, name: str) -> dict:
    return next(c for c in model["components"] if c["name"] == name)


def before(result, column: str, time_s: float) -> float:
    """The last value of a column before time_s."""
    return float(result[column][result.time < time_s][-1])


# Section 1-2: the example as it is.
def run_example() -> tuple[dict, object]:
    r = openkeito.run(load())
    w220 = next(w for w in r.warnings if w["code"] == "W220")
    return {
        "status": r.status,
        "warnings": [w["code"] for w in r.warnings],
        "w220_message": w220["message"],
        "vdc_before_v": before(r, "V(dc)", 0.5),
        "vdc_spread_before_v": float(np.ptp(r["V(dc)"][r.time < 0.5])),
        "vdc_end_v": float(r["V(dc)"][-1]),
        "i_before_a": before(r, "S(EL1.i)", 0.5),
        "i_end_a": float(r["S(EL1.i)"][-1]),
        "h2_before_kg_h": before(r, "S(EL1.h2_mol_per_s)", 0.5) * KG_PER_H,
        "h2_end_kg_h": float(r["S(EL1.h2_mol_per_s)"][-1]) * KG_PER_H,
        "rec_p_before_pu": before(r, "S(REC.p)", 0.5),
        "stack_p_before_mw": before(r, "S(EL1.i)", 0.5) * before(r, "V(dc)", 0.5) / 1e6,
    }, r


# Section 3: the size of the stack.
def sizing() -> dict:
    stack = component(load(), "EL1")
    sized = electrolyzer.size_stack(stack, 1.5, 0.2, cells_in_series=600)
    at = electrolyzer.stack_at_power(stack, 1.5)
    hot = electrolyzer.stack_at_power(dict(stack, temperature_c=50.0), 1.5)
    by_voltage = electrolyzer.size_stack(stack, 1.5, 0.2, dc_voltage_v=1500.0)
    return {
        "sized_area_m2": sized["electrode_area_m2"],
        "at_1p5": at,
        "at_1p5_50c": hot,
        "by_voltage_cells": by_voltage["cells_in_series"],
        "by_voltage_area_m2": by_voltage["electrode_area_m2"],
    }


# Section 4: a step of the power of the stack.
def power_step_model(consistent: bool = True) -> tuple[dict, dict, list[float], list[float]]:
    """The example with a step of the power reference; with consistent=False
    the rectifier keeps the operating point of the example."""
    model = load()
    stack = component(model, "EL1")
    rec = component(model, "REC")
    op = power_flow.converter_operating_point(model, "REC", dc_power_mw=-1.5)
    if consistent:
        rec["operating_point"] = op
    x, y = electrolyzer.power_to_voltage_table(stack, [0.5, 1.0, 1.5, 2.0])
    model["controls"] = [
        {"type": "step", "name": "p_ref_mw", "time_s": 0.5, "before": 1.5, "after": 1.0},
        {"type": "piecewise_linear", "name": "vdc_ref", "input": "p_ref_mw", "x": x, "y": y},
        {"type": "sum", "name": "vdc_err", "inputs": ["REC.v_dc", "vdc_ref"], "signs": [1.0, -1.0]},
        {"type": "pi", "name": "i_d_ref", "input": "vdc_err", "proportional_gain": 0.01,
         "integral_gain_per_s": 0.5, "initial_integral": "REC.i_d"},
    ]
    model["outputs"].append({"type": "signal", "signal": "EL1.p"})
    return model, op, x, y


def thevenin() -> dict:
    eq = power_flow.thevenin(load(), "ac", without=["REC"])
    plain = power_flow.converter_operating_point(load(), "REC", active_power_mw=-1.5, equivalent=eq)
    return {"impedance_ohm": [eq.impedance_ohm.real, eq.impedance_ohm.imag],
            "line_voltage_kv": eq.line_voltage_kv, "short_circuit_mva": eq.short_circuit_mva,
            "operating_point_ac_1p5": plain}


def run_power_step() -> tuple[dict, object]:
    model, op, x, y = power_step_model()
    r = openkeito.run(model)
    t = r.time
    p = r["S(EL1.p)"] / 1e6
    # The time after the step from which the power stays within 1 % of 1 MW.
    outside = np.nonzero((t > 0.5) & (np.abs(p - 1.0) > 0.01))[0]
    settle = float(t[outside[-1] + 1] - 0.5)
    return {
        "operating_point": op,
        "table_x_mw": x,
        "table_y_v": y,
        "status": r.status,
        "warnings": [w["code"] for w in r.warnings],
        "vdc_start_v": float(r["V(dc)"][0]),
        "vdc_spread_before_v": float(np.ptp(r["V(dc)"][t < 0.5])),
        "p_stack_start_mw": float(p[0]),
        "p_stack_end_mw": float(p[-1]),
        "vdc_end_v": float(r["V(dc)"][-1]),
        "i_end_a": float(r["S(EL1.i)"][-1]),
        "h2_start_kg_h": float(r["S(EL1.h2_mol_per_s)"][0]) * KG_PER_H,
        "h2_end_kg_h": float(r["S(EL1.h2_mol_per_s)"][-1]) * KG_PER_H,
        "settle_1pct_s": settle,
    }, r


def run_stale() -> dict:
    """The power reference held at 1.5 MW, with the operating point of the
    example (1.5 MW at the ac terminals) and with that of dc_power_mw."""
    values = {}
    for key, consistent in (("stale", False), ("consistent", True)):
        model = power_step_model(consistent)[0]
        model["controls"][0]["after"] = 1.5
        r = openkeito.run(model)
        p = r["S(EL1.p)"] / 1e6
        values[key] = {"warnings": [w["code"] for w in r.warnings],
                       "p_stack_start_mw": float(p[0]), "p_stack_end_mw": float(p[-1]),
                       "vdc_spread_v": float(np.ptp(r["V(dc)"]))}
    return values


def figures(base, step, out: Path) -> None:
    sys.path.insert(0, str(HERE))
    import matplotlib.pyplot as plt
    import tutorial_style as style

    style.apply()
    stack = component(load(), "EL1")
    n, area = stack["cells_in_series"], stack["electrode_area_m2"]

    # Figure 1.1: the cell voltage over the current density at three temperatures.
    fig, ax = plt.subplots(figsize=(style.WIDTH_IN, 3.0))
    j = np.linspace(0.0, 0.5, 201)                      # A/cm2
    for k, temp in enumerate([50.0, 70.0, 80.0]):
        s = dict(stack, temperature_c=temp)
        u = [electrolyzer.stack_voltage(s, jj * 1e4 * area) / n for jj in j]
        ax.plot(j, u, label=f"{temp:.0f} °C", **style.series(k))
    for p_mw, mk in [(1.0, "o"), (1.5, "s")]:
        at = electrolyzer.stack_at_power(stack, p_mw)
        ax.plot(at["current_density_a_per_cm2"], at["cell_voltage_v"], marker=mk, color="black",
                linestyle="none", markerfacecolor="white", label=f"{p_mw} MW at 70 °C")
    ax.set_xlabel("Current density $j$ (A/cm$^2$)")
    ax.set_ylabel("Cell voltage $u$ (V)")
    ax.set_title("Cell voltage of the stack of the example")
    ax.legend(loc="lower right")
    fig.tight_layout()
    style.save(fig, out / "t1_polarization.png")

    # Figure 1.2: the example: dc voltage and stack current around the step.
    t = base.time
    fig, axs = plt.subplots(2, 1, figsize=(style.WIDTH_IN, 3.6), sharex=True)
    axs[0].plot(t, base["V(dc)"], **style.series(0))
    axs[0].set_ylabel("$V_{dc}$ (V)")
    axs[1].plot(t, base["S(EL1.i)"], **style.series(0))
    axs[1].set_ylabel("$I_{stack}$ (A)")
    axs[1].set_xlabel("Time $t$ (s)")
    for a in axs:
        a.set_xlim(0.45, 0.75)
    style.event(axs[0], 0.5, "set point +10 V", y=0.45)
    style.event(axs[1], 0.5)
    axs[0].set_title("examples/electrolyzer.json, 0.45 to 0.75 s of 1 s")
    fig.align_ylabels(axs)
    fig.tight_layout()
    style.save(fig, out / "t1_example.png")

    # Figure 1.3: a step of the power reference from 1.5 to 1.0 MW.
    t = step.time
    fig, axs = plt.subplots(3, 1, figsize=(style.WIDTH_IN, 4.8), sharex=True)
    axs[0].plot(t, step["S(EL1.p)"] / 1e6, **style.series(0))
    axs[0].set_ylabel("$P_{stack}$ (MW)")
    axs[1].plot(t, step["V(dc)"], **style.series(0))
    axs[1].set_ylabel("$V_{dc}$ (V)")
    axs[2].plot(t, step["S(EL1.h2_mol_per_s)"] * KG_PER_H, **style.series(0))
    axs[2].set_ylabel("$\\dot m_{H_2}$ (kg/h)")
    axs[2].set_xlabel("Time $t$ (s)")
    style.event(axs[0], 0.5, "reference\n1.5 → 1.0 MW", y=0.75)
    for a in axs[1:]:
        style.event(a, 0.5)
    for a in axs:
        a.set_xlim(0.45, 0.6)
    axs[0].set_title("Step of the power reference, 0.45 to 0.6 s of 1 s")
    fig.align_ylabels(axs)
    fig.tight_layout()
    style.save(fig, out / "t1_power_step.png")


def numbers() -> tuple[dict, object, object]:
    base_numbers, base = run_example()
    step_numbers, step = run_power_step()
    return {"example": base_numbers, "sizing": sizing(), "thevenin": thevenin(),
            "power_step": step_numbers, "held": run_stale()}, base, step


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE / "figures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    values, base, step = numbers()
    figures(base, step, args.out)
    print(json.dumps(values, indent=1))


if __name__ == "__main__":
    main()
