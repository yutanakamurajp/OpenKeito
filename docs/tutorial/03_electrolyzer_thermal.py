"""Tutorial 3 (docs/tutorial/03-electrolyzer-thermal.md): a PEM stack that
heats itself.

Runs examples/electrolyzer_thermal.json (a PEM stack in the physical Tafel
form whose temperature is a control signal made by a heat balance of control
blocks), checks the stack against the equations of the Python package at the
temperature of every step, compares the sampler with a temperature that is
read at every step, shows what a limit on the temperature does and draws
figures 3.1 and 3.2. From the root of the repository:

    python docs/tutorial/03_electrolyzer_thermal.py              # figures into docs/tutorial/figures
    python docs/tutorial/03_electrolyzer_thermal.py --out DIR    # elsewhere

It prints the numbers that the page quotes (the test python/tests/test_tutorial.py
checks them)."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

import numpy as np

import openkeito
from openkeito import electrolyzer

HERE = Path(__file__).resolve().parent
EXAMPLE = HERE.parents[1] / "examples" / "electrolyzer_thermal.json"
KG_PER_H = electrolyzer.HYDROGEN_KG_PER_MOL * 3600.0   # (kg/h) per (mol/s)

CURRENT_A = 14624.0        # 2.4374 A/cm2 on 0.6 m2: the rated point of Pfennig et al. (2025)
CELLS = 25
THERMAL_CAPACITY_J_PER_K = 1.0 / 5e-5   # the gain of the integrator of the example
PFENNIG_CAPACITY_J_PER_K = 815445.0     # Pfennig et al. (2025): the stack of 25 cells
SET_POINT_C = 75.0


def load() -> dict:
    return json.loads(EXAMPLE.read_text(encoding="utf-8"))


def component(model: dict, name: str) -> dict:
    return next(c for c in model["components"] if c["name"] == name)


def block(model: dict, name: str) -> dict:
    return next(c for c in model["controls"] if c["name"] == name)


def factorizations(r) -> int:
    return int(r.summary["solver"]["factorizations"])


def summarize(r) -> dict:
    return {"status": r.status, "warnings": [w["code"] for w in r.warnings], "factorizations": factorizations(r)}


# Sections 1 to 3: the example as it is.
def run_example() -> tuple[dict, object]:
    model = load()
    stack = component(model, "EL1")
    r = openkeito.run(model)
    t = r.time
    temp, sampled = r["S(t_stack_c)"], r["S(t_sampled_c)"]
    u = r["V(dc)"] / CELLS
    # The stack reads the held temperature of the grid point before: the voltage is the equation
    # of the Python package at that temperature.
    ks = np.arange(1, len(t), 7)
    deviation = {int(k): abs(float(r["V(dc)"][k]) - electrolyzer.stack_voltage(
        stack, CURRENT_A, temperature_c=float(sampled[k - 1]))) for k in ks}
    # The sampler's period is 400 steps: the overvoltage follows the new temperature within a few steps.
    settled = max(d for k, d in deviation.items() if k % 400 >= 20)
    u_const = electrolyzer.stack_voltage(stack, CURRENT_A) / CELLS
    u_end_const = electrolyzer.stack_voltage(stack, CURRENT_A, temperature_c=float(temp[-1])) / CELLS
    cross = np.nonzero(temp >= SET_POINT_C)[0][0]
    return {
        **summarize(r),
        "steps": len(t) - 1,
        "t_start_c": float(temp[0]),
        "t_end_c": float(temp[-1]),
        "t_max_c": float(temp.max()),
        "t_max_time_s": float(t[temp.argmax()]),
        "t_cross_s": float(t[cross]),
        "cell_v_start": float(u[0]),
        "cell_v_end": float(u[-1]),
        "cell_v_min": float(u.min()),
        "cell_v_constant_60": u_const,
        "mv_per_k": 1e3 * (float(u[-1]) - float(u[0])) / (float(temp[-1]) - float(temp[0])),
        "mv_per_k_python": 1e3 * (u_end_const - u_const) / (float(temp[-1]) - 60.0),
        "check_vs_python_v": max(deviation.values()),
        "check_settled_vs_python_v": settled,
        "p_start_kw": float(r["S(EL1.p)"][0]) / 1e3,
        "p_end_kw": float(r["S(EL1.p)"][-1]) / 1e3,
        "q_gen_start_kw": float(r["S(q_gen_w)"][0]) / 1e3,
        "q_gen_end_kw": float(r["S(q_gen_w)"][-1]) / 1e3,
        "q_cool_end_kw": float(r["S(q_cool_w)"][-1]) / 1e3,
        "heating_rate_k_per_s": float(r["S(q_gen_w)"][0]) / THERMAL_CAPACITY_J_PER_K,
        "capacity_j_per_k": THERMAL_CAPACITY_J_PER_K,
        "capacity_fraction": THERMAL_CAPACITY_J_PER_K / PFENNIG_CAPACITY_J_PER_K,
        "h2_kg_h": float(r["S(EL1.h2_mol_per_s)"][0]) * KG_PER_H,
        "q_gen_at_peak_kw": float(r["S(q_gen_w)"][temp.argmax()]) / 1e3,
        "q_cool_at_peak_kw": float(r["S(q_cool_w)"][temp.argmax()]) / 1e3,
        "restamps": int(np.count_nonzero(np.diff(sampled) != 0.0)),
    }, r


# Section 4: the sampler against a temperature read at every step.
def sampler_runs(reference) -> tuple[dict, dict]:
    values, runs = {}, {}
    ref_t, ref_v = reference["S(t_stack_c)"], reference["V(dc)"]
    variants = {"20 ms": None, "1 ms": 1e-3, "every step": "direct"}
    for name, how in variants.items():
        model = load()
        if how == "direct":
            component(model, "EL1")["temperature_signal"] = "t_stack_c"
        elif how is not None:
            block(model, "t_sampled_c")["period_s"] = how
        r = reference if how is None else openkeito.run(model)
        runs[name] = r
        values[name] = {**summarize(r),
                        "max_t_difference_k": float(np.abs(r["S(t_stack_c)"] - ref_t).max()),
                        "max_v_difference_v": float(np.abs(r["V(dc)"] - ref_v).max())}
    return values, runs


# Section 5: the limits of the temperature.
def limited_run(maximum_c: float) -> dict:
    model = load()
    component(model, "EL1")["maximum_temperature_c"] = maximum_c
    r = openkeito.run(model)
    w272 = next(w for w in r.warnings if w["code"] == "W272")
    count = int(w272["message"].split("above the maximum at ")[1].split(" ")[0])
    seen = r["V(dc)"] / CELLS
    return {**summarize(r), "w272_message": w272["message"], "above_grid_points": count,
            "t_end_c": float(r["S(t_stack_c)"][-1]), "cell_v_end": float(seen[-1]),
            "steps": len(r.time) - 1}


def figures(r, runs: dict, out: Path) -> None:
    sys.path.insert(0, str(HERE))
    import matplotlib.pyplot as plt
    import tutorial_style as style

    style.apply()
    t = r.time

    # Figure 3.1: the temperature, the heat and the cell voltage.
    fig, axs = plt.subplots(3, 1, figsize=(style.WIDTH_IN, 4.8), sharex=True)
    axs[0].plot(t, r["S(t_stack_c)"], **style.series(0))
    axs[0].axhline(SET_POINT_C, color="black", linewidth=0.8, linestyle=":")
    axs[0].annotate("set point", (t[-1], SET_POINT_C), xytext=(-2, -9), textcoords="offset points",
                    ha="right", fontsize=8)
    axs[0].set_ylabel("$T_{stack}$ (°C)")
    axs[1].plot(t, r["S(q_gen_w)"] / 1e3, label="heat made", **style.series(0))
    axs[1].plot(t, r["S(q_cool_w)"] / 1e3, label="cooling", **style.series(1))
    axs[1].set_ylabel("$Q$ (kW)")
    axs[1].legend(loc="center right")
    axs[2].plot(t, r["V(dc)"] / CELLS, **style.series(0))
    axs[2].set_ylabel("$u_{cell}$ (V)")
    axs[2].set_xlabel("Time $t$ (s)")
    axs[0].set_title("A PEM stack on a constant current, heated by itself")
    fig.align_ylabels(axs)
    fig.tight_layout()
    style.save(fig, out / "t3_thermal.png")

    # Figure 3.2: the sampler and the temperature at every step, 1.00 to 1.12 s.
    fig, axs = plt.subplots(2, 1, figsize=(style.WIDTH_IN, 3.6), sharex=True)
    for k, name in enumerate(("20 ms", "1 ms", "every step")):
        rr = runs[name]
        window = (rr.time > 1.0) & (rr.time <= 1.12)
        axs[0].plot(rr.time[window], rr["S(t_sampled_c)" if name != "every step" else "S(t_stack_c)"][window],
                    label=name, **style.series(k))
        axs[1].plot(rr.time[window], 1e3 * rr["V(dc)"][window] / CELLS, **style.series(k))
    axs[0].set_ylabel("$T$ seen by the stack (°C)")
    axs[1].set_ylabel("$u_{cell}$ (mV)")
    axs[1].set_xlabel("Time $t$ (s)")
    axs[0].legend(loc="upper left", title="period of the sampler")
    axs[0].set_title("Temperature seen by the stack, 1.00 to 1.12 s")
    fig.align_ylabels(axs)
    fig.tight_layout()
    style.save(fig, out / "t3_sampler.png")


def numbers() -> tuple[dict, object, dict]:
    example, r = run_example()
    sampler, runs = sampler_runs(r)
    return {"example": example, "sampler": sampler, "limit_70": limited_run(70.0)}, r, runs


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE / "figures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    values, r, runs = numbers()
    figures(r, runs, args.out)
    print(json.dumps(values, indent=1))


if __name__ == "__main__":
    main()
