"""Tutorial 0 (docs/tutorial/00-first-run.md): the first run.

Runs examples/rlc.json, compares the capacitor voltage with its closed form
and draws figure 0.1. From the root of the repository:

    python docs/tutorial/00_first_run.py              # figures into docs/tutorial/figures
    python docs/tutorial/00_first_run.py --out DIR    # elsewhere

It prints the numbers that the page quotes (the test python/tests/test_tutorial.py
checks them)."""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

import numpy as np

import openkeito

HERE = Path(__file__).resolve().parent
EXAMPLES = HERE.parents[1] / "examples"


def closed_form(t: np.ndarray) -> np.ndarray:
    """The capacitor voltage of a series RLC (R = 10 ohm, L = 10 mH, C = 1 uF)
    after a step of 1 V: underdamped, alpha = R/(2L), w0 = 1/sqrt(LC)."""
    r, ell, c = 10.0, 0.01, 1e-6
    alpha = r / (2 * ell)
    wd = math.sqrt(1.0 / (ell * c) - alpha**2)
    return 1.0 - np.exp(-alpha * t) * (np.cos(wd * t) + alpha / wd * np.sin(wd * t))


def numbers() -> tuple[dict, object]:
    result = openkeito.run(EXAMPLES / "rlc.json")
    t, v = result.time, result["V(n3)"]
    k = int(np.argmax(v))
    return {
        "status": result.status,
        "warnings": [w["code"] for w in result.warnings],
        "rows": int(t.size),
        "columns": list(result.columns),
        "peak_v": float(v[k]),
        "peak_time_ms": float(1e3 * t[k]),
        "max_error_v": float(np.max(np.abs(v - closed_form(t)))),
    }, result


def figures(result, out: Path) -> None:
    sys.path.insert(0, str(HERE))
    import matplotlib.pyplot as plt
    import tutorial_style as style

    style.apply()
    t = result.time
    fig, ax = plt.subplots(figsize=(style.WIDTH_IN, 2.6))
    ax.plot(1e3 * t, result["V(n3)"], label="OpenKeito", **style.series(0))
    ax.plot(1e3 * t, closed_form(t), color="black", linestyle=":", linewidth=1.0, label="closed form")
    ax.set_xlabel("Time $t$ (ms)")
    ax.set_ylabel("Capacitor voltage $v_C$ (V)")
    ax.set_title("examples/rlc.json: a step of 1 V into a series RLC")
    ax.legend(loc="lower right")
    fig.tight_layout()
    style.save(fig, out / "t0_rlc.png")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE / "figures")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    values, result = numbers()
    figures(result, args.out)
    print(json.dumps(values, indent=1))


if __name__ == "__main__":
    main()
