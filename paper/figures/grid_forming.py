"""Averaged grid-forming converter (issues #57 and #58): a weak grid, a step
of the power and a fault at the current limit; the grid-connection tests of
its requirement file.

(a)-(c) examples/grid_forming.json: a 2 MVA grid-forming converter, a
virtual synchronous machine of H = 2 s and D = 20 (the same lag as a
frequency droop of 1/D with the lag 2H/D: D'Arco and Suul 2014), behind a
grid of short-circuit ratio 1.2 (X/R 10). It starts at its operating point
of 1.6 MW from the phasor solution; its power reference steps to 1.2 MW at
0.3 s, and a three-phase fault through 0.035 per unit at its bus from 1.0
to 1.15 s holds its current at the limit of 1.1 per unit (current
saturation of the current of its internal voltage behind the reactor,
Qoria et al. 2020). The frequency loop takes the virtual power of the
current reference before the limit (Kkuni and Yang 2024) with its gain
scaled by the share of the current that the converter can give, and after
the clearing the converter is a voltage source again.

(d) examples/grid_test/grid_forming_requirements.json: the converter of
grid_forming_device.json behind grids of short-circuit ratio 10 to 1.2,
each with a fault, a phase jump and a voltage step (18 cases), judged by
example limits of the user (not thresholds of a grid code).
"""

from __future__ import annotations

import numpy as np

import lib
import style
from openkeito.requirements import load_requirements, run_suite

TITLE = "Grid-forming converter: a weak grid, a step of the power and a fault at the current limit"
REQUIREMENTS = lib.EXAMPLES_DIR / "grid_test" / "grid_forming_requirements.json"
T_STEP, T_FAULT, T_CLEAR = 0.3, 1.0, 1.15
LIMIT = 1.1


def make(ctx: lib.Context) -> dict:
    m = lib.example("grid_forming.json")
    r = lib.run(m)
    t = r.time
    p, f = r["S(G1.p)"], r["S(G1.frequency_hz)"]
    i = np.hypot(r["S(G1.i_d)"], r["S(G1.i_q)"])
    limited = r["S(G1.limited)"]
    sel = np.arange(len(t)) % 20 == 0
    lib.write_csv(ctx, "grid_forming_waveforms.csv",
                  ["time_s", "active_power_pu", "frequency_hz", "current_pu", "limited"],
                  zip(t[sel], p[sel], f[sel], i[sel], limited[sel]))

    fig, axes = style.figure(3, 1, width="double", height_in=2.2)
    for ax, (y, label) in zip(axes, [(p, "Active power (pu)"), (f, "Frequency (Hz)"), (i, "Current (pu)")]):
        ax.plot(t, y, **style.series(0, marker=False))
        ax.set_xlabel("Time (s)")
        ax.set_ylabel(label)
    axes[2].axhline(LIMIT, label="Limit, 1.1 pu", **style.reference(dotted=True))
    for k, ax in enumerate(axes):
        style.panel(ax, "abc"[k])
    lib.save_figure(ctx, fig, "grid_forming")

    during = (t > T_FAULT) & (t < T_CLEAR + 0.02)
    after = t > T_CLEAR + 0.02
    end = t > t[-1] - 0.1
    numbers = {
        "power at the start, before the step (pu)": lib.sig(float(np.max(np.abs(p[t < T_STEP] - 0.8))), 3),
        "largest current (pu), limit 1.1": lib.sig(float(np.max(i)), 5),
        "time at the limit (s)": lib.sig(float(np.sum(limited) * (t[1] - t[0])), 3),
        "largest current after the clearing (pu)": lib.sig(float(np.max(i[after])), 4),
        "power at the end (pu), reference 0.6": lib.sig(float(np.mean(p[end])), 4),
        "frequency at the end (Hz)": lib.sig(float(np.mean(f[end])), 6),
        "lowest power during the fault (pu)": lib.sig(float(np.min(p[during])), 3),
    }

    req = load_requirements(REQUIREMENTS)
    suite = run_suite(req, jobs=1)
    lib.write_csv(ctx, "grid_forming_tests.csv", ["case", "scr", "disturbance", "criterion", "value", "min", "max",
                                                  "result"],
                  [(row["case"], row["scr"], row["disturbance"], row["criterion"], row.get("value"), row.get("min"),
                    row.get("max"), row["result"]) for row in suite.rows])
    table = []
    for scr in req.doc["scr"]:
        cells = [f"{float(scr):g}"]
        for dist in ("fault", "jump", "dip"):
            case = next(c for c in suite.cases if c["scr"] == float(scr) and c["disturbance"] == dist)
            settle = case["values"].get("p_recovery", float("inf"))
            peak = case["values"].get("current_limit")
            text = "∞" if not np.isfinite(settle) else f"{settle * 1e3:.0f} ms"
            if peak is not None:
                text += f", {peak:.3f} pu"
            cells.append(("pass" if case["passed"] else "fail") + f" ({text})")
        table.append(cells)
    lib.write_table(ctx, "grid_forming_table", ["SCR", "Fault 150 ms, 0.2 pu left", "Phase jump +30°",
                                                "Voltage step −10 %"], table,
                    "Judgement of the 18 cases of examples/grid_test/grid_forming_requirements.json (in brackets: "
                    "time for the active power to stay within 0.05 pu of its value before the disturbance, after its "
                    "end, and the largest current in the fault and the step). The limits are example values, not "
                    "thresholds of a grid code.")
    faults = [c["values"]["current_limit"] for c in suite.cases if c["disturbance"] == "fault"]
    numbers["requirement file: cases, passed, failed"] = [suite.counts["cases"], suite.counts["passed"],
                                                          suite.counts["failed"]]
    numbers["requirement file: largest current in the faults (pu)"] = lib.sig(max(faults), 4)
    return numbers
