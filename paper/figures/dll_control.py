"""Control DLLs with the IEEE/Cigre DLL interface (the block `dll`, #61).

(a), (b) The closed loop of the verification: a controlled voltage source
    behind a 0.15 pu filter on a 6.6 kV grid of short-circuit ratio 3 (X/R 10),
    with a PLL and a current control in the rotating frame; 50 us, 2 s, a step
    of the d current reference from 0.5 to 1 pu at 0.5 s and a three-phase
    fault of 3 ohm from 1.0 to 1.15 s. The control here is built from the
    blocks pll, abc_to_dq0, sum, gain, pi_dq and dq0_to_abc, which run in every
    build.
(table) The run with the test DLL that holds the same control
    (crates/openkeito-test-dll) needs Windows x64 and a build with the feature
    dll. Its comparisons with the blocks (sample time 1 step) and with the same
    code called every 4 steps by the controller hook are recorded from
    crates/openkeito-core/tests/dll.rs in paper/data/dll_recorded.csv.
"""

from __future__ import annotations

import csv
import math
from pathlib import Path

import numpy as np

import lib
import style

TITLE = "Control DLL (IEEE/Cigre interface): closed loop of the verification and its recorded comparisons"

H = 5e-5
F0 = 50.0
V_LL = 6600.0
S = 2e6
RECORDED = Path(__file__).resolve().parent.parent / "data" / "dll_recorded.csv"


def vpk() -> float:
    return V_LL * math.sqrt(2.0 / 3.0)


def ipk() -> float:
    return S / (1.5 * vpk())


def _model(end: float) -> dict:
    zb = V_LL * V_LL / S
    lf = 0.15 * zb / (2.0 * math.pi * F0)
    rf = 0.005 * zb
    z = V_LL * V_LL / (3.0 * S)
    r = z / math.sqrt(101.0)
    lg = 10.0 * r / (2.0 * math.pi * F0)
    alpha = 2.0 * math.pi * 150.0
    kp_pll = 2.0 * 0.7 * 2.0 * math.pi * 20.0
    ki_pll = (2.0 * math.pi * 20.0) ** 2
    wl = 2.0 * math.pi * F0 * lf
    controls = [
        {"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "pcc"}},
        {"type": "three_phase_measurement", "name": "i_in",
         "quantity": {"type": "branch_current", "component": "VSC"}},
        {"type": "gain", "name": "ia", "input": "i_in.a", "gain": -1.0},
        {"type": "gain", "name": "ib", "input": "i_in.b", "gain": -1.0},
        {"type": "gain", "name": "ic", "input": "i_in.c", "gain": -1.0},
        {"type": "step", "name": "id_ref", "time_s": 0.5, "before": 0.5 * ipk(), "after": ipk()},
        {"type": "constant", "name": "iq_ref", "value": 0.0},
        {"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": F0,
         "rated_amplitude": vpk(), "proportional_gain": kp_pll, "integral_gain_per_s": ki_pll},
        {"type": "abc_to_dq0", "name": "idq", "inputs": ["ia", "ib", "ic"], "angle": "pll.theta"},
        {"type": "sum", "name": "err_d", "inputs": ["id_ref", "idq.d"], "signs": [1.0, -1.0]},
        {"type": "sum", "name": "err_q", "inputs": ["iq_ref", "idq.q"], "signs": [1.0, -1.0]},
        {"type": "gain", "name": "wl_iq", "input": "idq.q", "gain": wl},
        {"type": "gain", "name": "wl_id", "input": "idq.d", "gain": wl},
        {"type": "sum", "name": "ff_d", "inputs": ["pll.d", "wl_iq"], "signs": [1.0, -1.0]},
        {"type": "sum", "name": "ff_q", "inputs": ["pll.q", "wl_id"], "signs": [1.0, 1.0]},
        {"type": "pi_dq", "name": "u", "inputs": ["err_d", "err_q"], "feedforward": ["ff_d", "ff_q"],
         "proportional_gain": alpha * lf, "integral_gain_per_s": 2000.0},
        {"type": "dq0_to_abc", "name": "e", "d": "u.d", "q": "u.q", "angle": "pll.theta"},
    ]
    seq = lambda r_, l_: {"type": "sequence", "r1_ohm": r_, "l1_h": l_, "r0_ohm": r_, "l0_h": l_}  # noqa: E731
    return lib.model(
        {"time_step_s": H, "end_time_s": end},
        [
            {"type": "three_phase_source", "name": "G", "bus": "pcc", "line_voltage_rms_v": V_LL,
             "frequency_hz": F0, "impedance": seq(r, lg)},
            {"type": "three_phase_controlled_source", "name": "VSC", "bus": "pcc",
             "signals": ["e.a", "e.b", "e.c"], "impedance": seq(rf, lf)},
            {"type": "fault", "name": "F", "bus": "pcc", "phases": ["a", "b", "c"],
             "fault_resistance_ohm": 3.0, "start_time_s": 1.0, "clear_time_s": 1.15},
        ],
        [
            {"type": "branch_current", "component": "VSC"},
            {"type": "signal", "signal": "idq.d"},
            {"type": "signal", "signal": "id_ref"},
        ],
        controls=controls,
        version="0.11",
    )


def _recorded() -> list[dict[str, str]]:
    with RECORDED.open(encoding="utf-8", newline="") as f:
        return list(csv.DictReader(line for line in f if not line.startswith("#")))


def make(ctx: lib.Context) -> dict:
    end = 0.6 if ctx.quick else 2.0
    res = lib.run(_model(end))
    t = res.time
    into = {ph: -res[f"I(VSC.{ph})"] for ph in "abc"}

    def peak(t0: float, t1: float) -> float:
        k = (t >= t0) & (t < t1)
        return float(np.max(np.abs(into["a"][k]))) if np.any(k) else float("nan")

    stride = 4
    lib.write_csv(
        ctx,
        "dll_control.csv",
        ["time_s", "i_a_a", "i_b_a", "i_c_a", "i_d_a", "i_d_ref_a"],
        zip(t[::stride], into["a"][::stride], into["b"][::stride], into["c"][::stride],
            res["S(idq.d)"][::stride], res["S(id_ref)"][::stride]),
    )

    rows = _recorded()
    lib.write_table(
        ctx,
        "dll_control",
        ["Comparison", "Sample time", "Calls", "Largest difference of the phase currents"],
        [
            [r["comparison"], f"{float(r['sample_time_s']) * 1e6:g} us", r["calls"],
             f"{float(r['max_difference_a']):g} A (criterion {float(r['criterion_a']):.3g} A)"]
            for r in rows
        ],
        caption="Test DLL against the same control: blocks at 1 step, the controller hook at 4 steps "
                "(recorded from crates/openkeito-core/tests/dll.rs, Windows x64, feature dll).",
    )

    fig, (ax1, ax2) = style.figure(2, 1, width="double", height_in=2.7)
    t_ms = t * 1e3
    for k, ph in enumerate("abc"):
        ax1.plot(t_ms, into[ph] / ipk(), label=f"Phase {ph}", **style.series(k, marker=False))
    ax1.set_xlabel("Time (ms)")
    ax1.set_ylabel("Current into the grid (pu)")
    style.legend_below(ax1, ncols=3)
    style.panel(ax1, "a")
    ax2.plot(t_ms, res["S(id_ref)"] / ipk(), label="Reference", **style.reference())
    ax2.plot(t_ms, res["S(idq.d)"] / ipk(), label="d current", **style.series(0, marker=False))
    ax2.set_xlabel("Time (ms)")
    ax2.set_ylabel("d current (pu)")
    style.legend_below(ax2, ncols=2)
    style.panel(ax2, "b")
    lib.save_figure(ctx, fig, "dll_control")

    return {
        "rated_peak_current_a": ipk(),
        "peak_before_step_pu": peak(0.4, 0.5) / ipk(),
        "peak_after_step_pu": peak(0.9, 1.0) / ipk(),
        "peak_in_fault_pu": peak(1.0, 1.15) / ipk(),
        "recorded": {
            r["comparison"]: {"sample_time_s": float(r["sample_time_s"]), "calls": int(r["calls"]),
                              "max_difference_a": float(r["max_difference_a"])}
            for r in rows
        },
    }
