"""Tutorial 2 (docs/tutorial/02-electrolyzer-plant.md): a 10 MW electrolysis
plant with alkaline and PEM stacks.

Maps a published PEM cell (Pfennig et al. 2025) to the coefficients of
electrolyzer_stack, sizes an alkaline and a PEM stack for 10 MW, finds the
operating point of the rectifier, steps the power from 10 to 6 MW with each
stack, shows what the double-layer capacitance changes and draws figures 2.1
to 2.3. From the root of the repository:

    python docs/tutorial/02_electrolyzer_plant.py              # figures into docs/tutorial/figures
    python docs/tutorial/02_electrolyzer_plant.py --out DIR    # elsewhere

It prints the numbers that the page quotes (the test python/tests/test_tutorial.py
checks them)."""

from __future__ import annotations

import argparse
import copy
import json
import math
import sys
from pathlib import Path

import numpy as np

import openkeito
from openkeito import electrolyzer, power_flow

HERE = Path(__file__).resolve().parent
EXAMPLE = HERE.parents[1] / "examples" / "electrolyzer.json"
KG_PER_H = electrolyzer.HYDROGEN_KG_PER_MOL * 3600.0   # (kg/h) per (mol/s)

POWER_MW = 10.0          # rated power of the plant
STEP_TO_MW = 6.0         # the power after the step
DC_VOLTAGE_V = 1200.0    # the stacks are sized to this dc voltage at 10 MW
DENSITY = {"alkaline": 0.3, "pem": 2.0}   # A/cm2 at 10 MW
SHORT_CIRCUIT_MVA = 100.0                 # at the 6.6 kV bus, X/R = 10
X_OVER_R = 10.0
GUILBERT_F_PER_M2 = 3 * 37.26 / 50e-4     # Guilbert and Vitale (2019): 3 cells, 50 cm2, 37.26 F
EXAMPLE_F_PER_M2 = 2.0

# Pfennig et al. (2025), Tables 2 and 6: one stack of 25 cells of 6000 cm2 at 60 degC.
PFENNIG = {
    "cells": 25,
    "area_cm2": 6000.0,
    "temperature_c": 60.0,
    "water_content": 22.0,
    "membrane_cm": 178e-4,
    "plate_cm": 1.2, "plate_s_per_cm": 133.3, "plates_per_stack": 26,
    "collector_cm": 0.2, "collector_s_per_cm": 145.0, "collectors_per_stack": 50,
    "exchange_a_per_cm2": (1.0000001e-5, 0.278),   # anode, cathode
    "alpha": (0.5, 0.5),
    "rated_density_a_per_cm2": 2.4374,
    "rated_power_w": 701350.0,
}


def load() -> dict:
    return json.loads(EXAMPLE.read_text(encoding="utf-8"))


def component(model: dict, name: str) -> dict:
    return next(c for c in model["components"] if c["name"] == name)


# Section 1: the PEM cell of Pfennig et al. in the form of the component.
def pem_cell() -> dict:
    """u_rev and the area resistance at 60 degC by the paper's Eqs. (13), (19)-(21),
    with the plates and collectors of Table 2 shared by the 25 cells."""
    p = PFENNIG
    kelvin = p["temperature_c"] + 273.15
    u_rev = 1.229 - 8.5e-4 * (kelvin - 298.0)
    sigma = (0.005139 * p["water_content"] - 0.00326) * math.exp(1268.0 * (1.0 / 303.0 - 1.0 / kelvin))
    membrane = p["membrane_cm"] / sigma
    plates = p["plates_per_stack"] / p["cells"] * p["plate_cm"] / p["plate_s_per_cm"]
    collectors = p["collectors_per_stack"] / p["cells"] * p["collector_cm"] / p["collector_s_per_cm"]
    r = membrane + plates + collectors
    coefficients = electrolyzer.tafel_coefficients(
        temperature_c=p["temperature_c"], reversible_voltage_v=u_rev, area_resistance_ohm_cm2=r,
        exchange_current_density_a_per_cm2=p["exchange_a_per_cm2"],
        charge_transfer_coefficients=p["alpha"])
    j = p["rated_density_a_per_cm2"]
    stack = pem_like(coefficients, n=p["cells"], area_m2=p["area_cm2"] * 1e-4)
    i0_eff = 1e-4 / coefficients["current_density_coefficients"][0]
    s = coefficients["overvoltage_coefficients"][0]
    tafel = u_rev + r * j + s * math.log10(j / i0_eff)
    # The same with one plate and one collector per cell.
    r_one = membrane + p["plate_cm"] / p["plate_s_per_cm"] + p["collector_cm"] / p["collector_s_per_cm"]
    return {
        "coefficients": coefficients,
        "reversible_voltage_v": u_rev,
        "membrane_s_per_cm": sigma,
        "resistance_ohm_cm2": {"membrane": membrane, "plates": plates, "collectors": collectors, "total": r},
        "i0_eff_a_per_cm2": i0_eff,
        "cell_voltage_v": electrolyzer.stack_voltage(stack, j * 1e4 * stack["electrode_area_m2"]) / p["cells"],
        "tafel_cell_voltage_v": tafel,
        "one_each_cell_voltage_v": tafel + (r_one - r) * j,
        "paper_cell_voltage_v": p["rated_power_w"] / (j * p["area_cm2"] * p["cells"]),
        "plus_one_mv": {str(jj): 1e3 * s * math.log10(1.0 + i0_eff / jj) for jj in (0.01, 0.1, 1.0, 2.0)},
    }


def alkaline_like() -> dict:
    return copy.deepcopy(component(load(), "EL1"))


def pem_like(coefficients: dict, n: int = 1, area_m2: float = 1.0) -> dict:
    return dict(alkaline_like(), cells_in_series=n, electrode_area_m2=area_m2, **coefficients)


def stacks() -> dict:
    """The two stacks sized for 10 MW at 1200 V."""
    like = {"alkaline": alkaline_like(), "pem": pem_like(pem_cell()["coefficients"])}
    return {k: electrolyzer.size_stack(like[k], POWER_MW, DENSITY[k], dc_voltage_v=DC_VOLTAGE_V)
            for k in like}


# Section 2: the size.
def sizing() -> dict:
    values = {}
    for k, stack in stacks().items():
        at = electrolyzer.stack_at_power(stack, POWER_MW)
        low = electrolyzer.stack_at_power(stack, STEP_TO_MW)
        values[k] = {"cells": stack["cells_in_series"], "area_m2": stack["electrode_area_m2"],
                     "at_10": at, "at_6": low}
    pem = values["pem"]
    pem["pfennig_stacks_in_series"] = pem["cells"] / PFENNIG["cells"]
    pem["area_over_pfennig"] = pem["area_m2"] / (PFENNIG["area_cm2"] * 1e-4)
    return values


# Section 3: the plant.
def plant(stack: dict, c_per_m2: float = EXAMPLE_F_PER_M2) -> dict:
    """The example scaled to 10 MW: a 6.6 kV grid of 100 MVA, a 12.5 MVA
    transformer, a 12 MVA rectifier, a dc link six times that of the example and
    the stack."""
    model = load()
    model["name"] = "A 10 MW electrolysis plant (tutorial 2)"
    model["description"] = "docs/tutorial/02_electrolyzer_plant.py"
    z = 6.6**2 / SHORT_CIRCUIT_MVA
    r = z / math.hypot(1.0, X_OVER_R)
    l_h = r * X_OVER_R / (2.0 * math.pi * 50.0)
    g1 = component(model, "G1")
    g1["line_voltage_rms_v"] = 6600.0
    g1["impedance"] = {"type": "sequence", "r1_ohm": r, "l1_h": l_h, "r0_ohm": 2 * r, "l0_h": 2 * l_h}
    t1 = component(model, "T1")
    t1["rated_voltage_kv"] = [6.6, 0.69]
    t1["rated_power_mva"] = 12.5
    rec = component(model, "REC")
    rec["rated_power_mva"] = 12.0
    component(model, "CDC")["capacitance_f"] = 0.12
    el1 = component(model, "EL1")
    el1.clear()
    el1.update(stack, name="EL1", nodes=["dc", "gnd"], double_layer_capacitance_f_per_m2=c_per_m2)
    op = power_flow.converter_operating_point(model, "REC", dc_power_mw=-POWER_MW)
    rec["operating_point"] = op
    x, y = electrolyzer.power_to_voltage_table(stack, [2.0, 4.0, 6.0, 8.0, 10.0, 12.0])
    model["controls"] = [
        {"type": "step", "name": "p_ref_mw", "time_s": 0.5, "before": POWER_MW, "after": STEP_TO_MW},
        {"type": "piecewise_linear", "name": "vdc_ref", "input": "p_ref_mw", "x": x, "y": y},
        {"type": "sum", "name": "vdc_err", "inputs": ["REC.v_dc", "vdc_ref"], "signs": [1.0, -1.0]},
        {"type": "pi", "name": "i_d_ref", "input": "vdc_err", "proportional_gain": 0.01,
         "integral_gain_per_s": 0.5, "initial_integral": "REC.i_d"},
    ]
    model["outputs"] = [
        {"type": "node_voltage", "node": "dc"},
        {"type": "signal", "signal": "EL1.i"},
        {"type": "signal", "signal": "EL1.p"},
        {"type": "signal", "signal": "EL1.h2_mol_per_s"},
        {"type": "signal", "signal": "REC.e.d"},
        {"type": "signal", "signal": "REC.e.q"},
        {"type": "signal", "signal": "REC.p"},
    ]
    return model


def grid() -> dict:
    model = plant(stacks()["pem"])
    eq = power_flow.thevenin(model, "ac", without=["REC"])
    op = component(model, "REC")["operating_point"]
    rec = component(model, "REC")
    s_mva = math.hypot(op["active_power_mw"], op.get("reactive_power_mvar", 0.0))
    return {"operating_point": op,
            "thevenin_short_circuit_mva": eq.short_circuit_mva,
            "transformer_loading": s_mva / component(model, "T1")["rated_power_mva"],
            "rectifier_current_pu": s_mva / op["voltage_kv"] / (rec["rated_power_mva"] / rec["rated_voltage_kv"])}


def modulation(r, k: int) -> float:
    """The modulation index 2 |e| / V_dc at the row k: |e| the peak phase voltage
    of the converter's source (REC.e.d, REC.e.q in per unit of the rated peak)."""
    base = 690.0 * math.sqrt(2.0 / 3.0)
    e = math.hypot(r["S(REC.e.d)"][k], r["S(REC.e.q)"][k]) * base
    return 2.0 * e / float(r["V(dc)"][k])


def settle(r) -> float:
    """The time after the step from which the stack's power stays within 1 % of 6 MW."""
    t, p = r.time, r["S(EL1.p)"] / 1e6
    outside = np.nonzero((t > 0.5) & (np.abs(p - STEP_TO_MW) > 0.01 * STEP_TO_MW))[0]
    return float(t[outside[-1] + 1] - 0.5)


# Section 4: the step of the power.
def run_step(stack: dict, c_per_m2: float = EXAMPLE_F_PER_M2) -> tuple[dict, object]:
    r = openkeito.run(plant(stack, c_per_m2))
    t = r.time
    return {
        "status": r.status,
        "warnings": [w["code"] for w in r.warnings],
        "vdc_start_v": float(r["V(dc)"][0]),
        "vdc_spread_before_v": float(np.ptp(r["V(dc)"][t < 0.5])),
        "vdc_end_v": float(r["V(dc)"][-1]),
        "vdc_change_percent": 100.0 * (float(r["V(dc)"][-1]) / float(r["V(dc)"][0]) - 1.0),
        "i_start_a": float(r["S(EL1.i)"][0]),
        "i_end_a": float(r["S(EL1.i)"][-1]),
        "p_start_mw": float(r["S(EL1.p)"][0]) / 1e6,
        "p_end_mw": float(r["S(EL1.p)"][-1]) / 1e6,
        "h2_start_kg_h": float(r["S(EL1.h2_mol_per_s)"][0]) * KG_PER_H,
        "h2_end_kg_h": float(r["S(EL1.h2_mol_per_s)"][-1]) * KG_PER_H,
        "modulation_start": modulation(r, 0),
        "modulation_end": modulation(r, -1),
        "settle_1pct_s": settle(r),
    }, r


# Section 5: the double-layer capacitance.
def time_constant_s(stack: dict, c_per_m2: float, j_a_per_cm2: float) -> float:
    """c R_act per unit area: the time constant of the overvoltage at j."""
    t = stack["temperature_c"]
    s1, s2, s3 = stack["overvoltage_coefficients"]
    t1, t2, t3 = stack["current_density_coefficients"]
    s = s1 + s2 * t + s3 * t * t
    tt = t1 + t2 / t + t3 / (t * t)
    return c_per_m2 * s / (math.log(10.0) * (j_a_per_cm2 * 1e4 + 1.0 / tt))


def current_step(stack: dict, c_per_m2: float):
    """The stack alone on a current source that steps at 0.1 s from its current
    at 10 MW to that at 6 MW: the voltage across it."""
    i10 = electrolyzer.stack_at_power(stack, POWER_MW)["current_a"]
    i6 = electrolyzer.stack_at_power(stack, STEP_TO_MW)["current_a"]
    model = {"format": "openkeito-model", "version": "0.20",
             "simulation": {"time_step_s": 5e-5, "end_time_s": 0.6, "initialization": "steady_state"},
             "components": [
                 {"type": "current_source", "name": "J", "nodes": ["gnd", "dc"],
                  "waveform": {"type": "step", "time_s": 0.1, "before": i10, "after": i6}},
                 dict(stack, name="EL1", nodes=["dc", "gnd"], double_layer_capacitance_f_per_m2=c_per_m2)],
             "outputs": [{"type": "node_voltage", "node": "dc"}]}
    return openkeito.run(model)


def double_layer(stacks_: dict) -> tuple[dict, dict]:
    values = {"guilbert_f_per_m2": GUILBERT_F_PER_M2, "tau_s": {}}
    for k, stack in stacks_.items():
        for c in (EXAMPLE_F_PER_M2, GUILBERT_F_PER_M2):
            for j in sorted({0.1, DENSITY[k], sizing_density(stack, STEP_TO_MW)}):
                values["tau_s"][f"{k} {c:.0f} F/m2 {j:.2f} A/cm2"] = time_constant_s(stack, c, j)
    pem = stacks_["pem"]
    i10 = electrolyzer.stack_at_power(pem, POWER_MW)["current_a"]
    i6 = electrolyzer.stack_at_power(pem, STEP_TO_MW)["current_a"]
    total = electrolyzer.stack_voltage(pem, i6) - electrolyzer.stack_voltage(pem, i10)
    n, area = pem["cells_in_series"], pem["electrode_area_m2"]
    values["pem_ohmic_share"] = n * pem["ohmic_coefficients"][0] / area * (i6 - i10) / total
    values["pem_step_v"] = total
    runs = {c: current_step(pem, c) for c in (EXAMPLE_F_PER_M2, GUILBERT_F_PER_M2)}
    for c, r in runs.items():
        v = r["V(dc)"]
        t = r.time
        final = electrolyzer.stack_voltage(pem, i6)
        outside = np.nonzero(np.abs(v - final) > 0.01 * abs(total))[0]
        values[f"pem_step_{c:.0f}"] = {"status": r.status, "warnings": [w["code"] for w in r.warnings],
                                       "v_start_v": float(v[0]), "v_end_v": float(v[-1]),
                                       "first_step_share": float(v[t > 0.1][0] - v[0]) / total,
                                       "within_1pct_s": float(t[outside[-1] + 1] - 0.1)}
    return values, runs


def sizing_density(stack: dict, power_mw: float) -> float:
    return electrolyzer.stack_at_power(stack, power_mw)["current_density_a_per_cm2"]


def figures(steps: dict, dl_runs: dict, out: Path) -> None:
    sys.path.insert(0, str(HERE))
    import matplotlib.pyplot as plt
    import tutorial_style as style

    style.apply()
    sized = stacks()
    names = {"alkaline": "Alkaline, 70 °C", "pem": "PEM, 60 °C"}

    # Figure 2.1: the cell voltage over the current density of the two cells.
    fig, ax = plt.subplots(figsize=(style.WIDTH_IN, 3.0))
    j = np.linspace(0.005, 3.0, 300)                      # A/cm2
    for k, key in enumerate(("alkaline", "pem")):
        unit = dict(sized[key], cells_in_series=1, electrode_area_m2=1.0)
        u = [electrolyzer.stack_voltage(unit, jj * 1e4) for jj in j]
        ax.plot(j, u, label=names[key], **style.series(k))
        for p_mw, mk in [(POWER_MW, "s"), (STEP_TO_MW, "o")]:
            at = electrolyzer.stack_at_power(sized[key], p_mw)
            ax.plot(at["current_density_a_per_cm2"], at["cell_voltage_v"], marker=mk, color="black",
                    linestyle="none", markerfacecolor="white",
                    label=f"{p_mw:.0f} MW" if key == "pem" else None)
    ax.set_xlabel("Current density $j$ (A/cm$^2$)")
    ax.set_ylabel("Cell voltage $u$ (V)")
    ax.set_ylim(1.2, 2.4)
    ax.set_title("Cell voltage of the two stacks")
    ax.legend(loc="lower right")
    fig.tight_layout()
    style.save(fig, out / "t2_polarization.png")

    # Figure 2.2: the step of the power from 10 to 6 MW with each stack.
    fig, axs = plt.subplots(3, 1, figsize=(style.WIDTH_IN, 4.8), sharex=True)
    for k, key in enumerate(("alkaline", "pem")):
        r = steps[key]
        axs[0].plot(r.time, r["S(EL1.p)"] / 1e6, label=names[key], **style.series(k))
        axs[1].plot(r.time, r["V(dc)"], **style.series(k))
        axs[2].plot(r.time, r["S(EL1.h2_mol_per_s)"] * KG_PER_H, **style.series(k))
    axs[0].set_ylabel("$P_{stack}$ (MW)")
    axs[1].set_ylabel("$V_{dc}$ (V)")
    axs[2].set_ylabel("$\\dot m_{H_2}$ (kg/h)")
    axs[2].set_xlabel("Time $t$ (s)")
    axs[0].legend(loc="upper right")
    style.event(axs[0], 0.5, "reference\n10 → 6 MW", y=0.95)
    for a in axs[1:]:
        style.event(a, 0.5)
    for a in axs:
        a.set_xlim(0.45, 0.7)
    axs[0].set_title("Step of the power reference, 0.45 to 0.7 s of 1 s")
    fig.align_ylabels(axs)
    fig.tight_layout()
    style.save(fig, out / "t2_power_step.png")

    # Figure 2.3: the PEM stack on a current step, two double-layer capacitances.
    fig, ax = plt.subplots(figsize=(style.WIDTH_IN, 3.0))
    for k, (c, r) in enumerate(dl_runs.items()):
        ax.plot(r.time, r["V(dc)"], label=f"{c:,.0f} F/m$^2$", **style.series(k))
    style.event(ax, 0.1, "current of 10 MW\n→ that of 6 MW", y=0.95)
    ax.set_xlabel("Time $t$ (s)")
    ax.set_ylabel("$V_{stack}$ (V)")
    ax.set_xlim(0.0, 0.6)
    ax.set_title("PEM stack alone on a step of its current")
    ax.legend(loc="upper right")
    fig.tight_layout()
    style.save(fig, out / "t2_double_layer.png")


def numbers() -> tuple[dict, dict, dict]:
    sized = stacks()
    step_values, step_runs = {}, {}
    for k, stack in sized.items():
        step_values[k], step_runs[k] = run_step(stack)
    pem_c, _ = run_step(sized["pem"], GUILBERT_F_PER_M2)
    step_values["pem_guilbert_c"] = pem_c
    # The alkaline stack sized for 1100 V instead.
    low = electrolyzer.size_stack(alkaline_like(), POWER_MW, DENSITY["alkaline"], dc_voltage_v=1100.0)
    step_values["alkaline_1100"], _ = run_step(low)
    step_values["alkaline_1100"]["cells"] = low["cells_in_series"]
    dl_values, dl_runs = double_layer(sized)
    return {"pem_cell": pem_cell(), "sizing": sizing(), "grid": grid(), "step": step_values,
            "double_layer": dl_values}, step_runs, dl_runs


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE / "figures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    values, step_runs, dl_runs = numbers()
    figures(step_runs, dl_runs, args.out)
    print(json.dumps(values, indent=1))


if __name__ == "__main__":
    main()
