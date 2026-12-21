#!/usr/bin/env python3
"""Real-time performance evaluation harness for OpenKeito.

Evaluates both offline real-time throughput (RTF <= 1.0, using the uninstrumented
NoObserver path) and per-step / per-chunk latency distributions (median, p95, p99,
p99.9, p99.99, steady-state max, and full-run max) across six representative model
families, five time steps (1, 5, 10, 20, 50 us), and three output modes (none,
binary OKBIN v1, and CSV).

Requires only the Python standard library. If ``pandapower`` and
``openkeito.pandapower`` are installed in the active Python environment, IEEE 9,
39, and 118 synchronous-machine reference cases are added automatically.

Examples
--------
Build the benchmark binary first::

    cargo build --release --example realtime_bench --locked

Run a quick end-to-end smoke check covering all 6 model families, throughput vs
latency parity, output modes, and L = 1 vs L >= 2 chunking::

    python scripts/realtime_eval.py --smoke --out /tmp/rt-smoke

Run a full matrix evaluation (e.g. pinned to performance cores)::

    python scripts/realtime_eval.py --affinity-1t 0x400 --affinity-mt 0xC03C03 \\
        --threads-mt 8 --rounds 3 --out rt-results
"""

from __future__ import annotations

import argparse
import datetime
import functools
import importlib.util
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES_DIR = ROOT / "examples"

FREQ_HZ = 50.0
TIME_STEPS_US: tuple[int, ...] = (1, 5, 10, 20, 50)
FAMILIES: tuple[str, ...] = (
    "pi_ring",
    "bergeron_fd",
    "sync_machine",
    "gfl_converter",
    "switching_converter",
    "gfm_converter",
)

# 50 km travelling-wave line parameters (tau1 = 169.3 us, tau0 = 229.1 us).
# Satisfies floor(tau1 / h) >= 3 at every h in {1, 5, 10, 20, 50} us.
LINE_PER_KM_SEQ: dict[str, Any] = {
    "type": "sequence",
    "r1_ohm_per_km": 0.03,
    "l1_h_per_km": 0.9e-3,
    "c1_f_per_km": 12.7e-9,
    "r0_ohm_per_km": 0.2,
    "l0_h_per_km": 3.0e-3,
    "c0_f_per_km": 7.0e-9,
}

# Cutoffs for Stage-1 scale search.
DEFAULT_MAX_UNKNOWNS = 20_000
DEFAULT_PROBE_TIMEOUT_S = 15.0


def default_bench_exe() -> Path:
    suffix = ".exe" if os.name == "nt" else ""
    return ROOT / "target" / "release" / "examples" / f"realtime_bench{suffix}"


def default_cli_exe() -> Path:
    suffix = ".exe" if os.name == "nt" else ""
    return ROOT / "target" / "release" / f"openkeito{suffix}"


def find_exe(explicit: str | None, fallback: Path) -> Path:
    candidates = [Path(explicit)] if explicit else [fallback]
    for path in candidates:
        for found in (path, path.with_name(path.name + ".exe")):
            if found.is_file():
                return found.resolve()
    if explicit:
        on_path = shutil.which(explicit)
        if on_path:
            return Path(on_path).resolve()
    raise SystemExit(
        f"executable not found: {candidates[0]} "
        "(build it with `cargo build --release --example realtime_bench --locked`)"
    )


def default_warmup_steps(h: float, end_time_s: float) -> int:
    steps = max(1, round(end_time_s / h))
    return min(1000, steps // 20)


def compute_event_times(
    h: float, end_time_s: float, warmup_steps: int | None = None
) -> tuple[float, float, float]:
    """Place step and fault events strictly after the warm-up window.

    Returns ``(step_time_s, fault_start_s, fault_clear_s)``.
    """
    w = default_warmup_steps(h, end_time_s) if warmup_steps is None else warmup_steps
    warmup_s = w * h
    if end_time_s >= 0.40 and warmup_s < 0.09:
        return (0.10, 0.20, 0.30)
    if end_time_s >= 0.25 and warmup_s < 0.08:
        return (0.09, 0.12, 0.19)
    margin = max(4.0 * h, 0.05 * end_time_s)
    t_min = max(warmup_s + 4.0 * h, 0.15 * end_time_s)
    t_max = max(t_min + 6.0 * h, end_time_s - margin)
    span = max(t_max - t_min, 6.0 * h)
    step_t = round((t_min + 0.10 * span) / h) * h
    fault_start = round((t_min + 0.35 * span) / h) * h
    fault_clear = round((t_min + 0.70 * span) / h) * h
    if fault_clear >= end_time_s - h:
        fault_clear = max(fault_start + 2.0 * h, end_time_s - 2.0 * h)
    return (
        float(f"{step_t:.9g}"),
        float(f"{fault_start:.9g}"),
        float(f"{fault_clear:.9g}"),
    )


def _load_rl_ohm_h(p_w: float, q_var: float, v_ll_v: float) -> tuple[float, float]:
    w = 2.0 * math.pi * FREQ_HZ
    s2 = p_w * p_w + q_var * q_var
    r = v_ll_v * v_ll_v * p_w / s2
    x = v_ll_v * v_ll_v * q_var / s2
    return r, x / w


def _seq_impedance(r1: float, l1: float, r0: float | None = None, l0: float | None = None) -> dict[str, Any]:
    return {
        "type": "sequence",
        "r1_ohm": r1,
        "l1_h": l1,
        "r0_ohm": r1 if r0 is None else r0,
        "l0_h": l1 if l0 is None else l0,
    }


@functools.lru_cache(maxsize=1)
def _fd_line_template() -> dict[str, Any]:
    data = json.loads((EXAMPLES_DIR / "frequency_dependent_line.json").read_text(encoding="utf-8"))
    for comp in data["components"]:
        if comp["type"] == "frequency_dependent_line":
            return {
                "transform": comp["transform"],
                "modes": comp["modes"],
                "fit": comp["fit"],
            }
    raise RuntimeError("frequency_dependent_line component not found in examples/frequency_dependent_line.json")


@functools.lru_cache(maxsize=1)
def _pd_line_template() -> dict[str, Any]:
    data = json.loads((EXAMPLES_DIR / "double_circuit_line.json").read_text(encoding="utf-8"))
    for comp in data["components"]:
        if comp["type"] == "phase_domain_line":
            return {
                "characteristic_admittance": comp["characteristic_admittance"],
                "propagation": comp["propagation"],
                "fit": comp.get("fit"),
            }
    raise RuntimeError("phase_domain_line component not found in examples/double_circuit_line.json")


# ---------------------------------------------------------------------------
# Family 1: Passive pi-line ring (and artificial-line reference)
# ---------------------------------------------------------------------------


def generate_pi_ring(
    n_buses: int,
    h: float,
    end_time_s: float,
    *,
    output_interval_steps: int = 1,
    linear_solver: str = "auto",
    method: str = "2s-dirk",
    switching: str = "interpolated",
    partitioning: str = "off",
    extra_monitor_buses: int = 0,
) -> dict[str, Any]:
    """Family 1: passive 66 kV pi-line ring of ``n_buses`` buses."""
    n = max(2, int(n_buses))
    w = 2.0 * math.pi * FREQ_HZ
    r_ld, l_ld = _load_rl_ohm_h(10e6, 3e6, 66e3)
    _, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        fault_start, fault_clear = 0.10, 0.20

    components: list[dict[str, Any]] = []
    for k in range(n):
        nxt = (k + 1) % n
        components.append(
            {
                "type": "pi_line",
                "name": f"L{k}",
                "buses": [f"b{k}", f"b{nxt}"],
                "length_km": 10.0,
                "per_km": dict(LINE_PER_KM_SEQ),
            }
        )
        components.append(
            {
                "type": "coupled_rl",
                "name": f"LD{k}",
                "buses": [f"b{k}", "gnd"],
                "impedance": _seq_impedance(r_ld, l_ld),
            }
        )
        if k % 10 == 0:
            components.append(
                {
                    "type": "three_phase_source",
                    "name": f"G{k}",
                    "bus": f"g{k}",
                    "line_voltage_rms_v": 11e3,
                    "frequency_hz": FREQ_HZ,
                    "impedance": _seq_impedance(0.01, 0.1 / w),
                }
            )
            components.append(
                {
                    "type": "three_phase_transformer",
                    "name": f"T{k}",
                    "buses": [f"b{k}", f"g{k}"],
                    "vector_group": "YNd11",
                    "rated_voltage_kv": [66.0, 11.0],
                    "rated_power_mva": 100.0,
                    "rated_frequency_hz": FREQ_HZ,
                    "impedance_percent": 12.0,
                    "resistance_percent": 0.3,
                    "no_load_current_percent": 0.2,
                    "no_load_loss_kw": 50.0,
                }
            )
    faulted = n // 2
    components.append(
        {
            "type": "fault",
            "name": "F1",
            "bus": f"b{faulted}",
            "phases": ["a", "b", "c"],
            "ground": True,
            "start_time_s": fault_start,
            "clear_time_s": fault_clear,
        }
    )
    outputs: list[dict[str, Any]] = [
        {"type": "bus_voltage", "bus": f"b{faulted}"},
        {"type": "branch_current", "component": "F1"},
    ]
    if extra_monitor_buses > 0:
        stride = max(1, n // max(1, extra_monitor_buses))
        added = 0
        for idx in range(0, n, stride):
            if idx == faulted:
                continue
            outputs.append({"type": "bus_voltage", "bus": f"b{idx}"})
            added += 1
            if added >= extra_monitor_buses:
                break

    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"pi-line ring ({n} buses)",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "method": method,
            "initialization": "steady_state",
            "linear_solver": linear_solver,
            "switching": switching,
            "partitioning": partitioning,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "outputs": outputs,
    }


def generate_artificial_line_ring(
    n_buses: int,
    h: float,
    end_time_s: float,
    *,
    splits: int = 8,
    output_interval_steps: int = 1,
    switching: str = "grid",
) -> dict[str, Any]:
    """Family 1 reference: passive ring split by explicit 1-step artificial lines."""
    n = max(4, int(n_buses))
    k_splits = max(2, min(splits, n // 2))
    model = generate_pi_ring(
        n,
        h,
        end_time_s,
        output_interval_steps=output_interval_steps,
        switching=switching,
        partitioning="auto",
    )
    model["name"] = f"artificial-line ring ({n} buses, {k_splits} splits)"
    split_indices = {(i * n) // k_splits for i in range(k_splits)}
    length_km = 10.0
    r1 = LINE_PER_KM_SEQ["r1_ohm_per_km"] * length_km
    l1 = LINE_PER_KM_SEQ["l1_h_per_km"] * length_km
    r0 = LINE_PER_KM_SEQ["r0_ohm_per_km"] * length_km
    l0 = LINE_PER_KM_SEQ["l0_h_per_km"] * length_km
    c_half = 0.5 * LINE_PER_KM_SEQ["c1_f_per_km"] * length_km

    new_components: list[dict[str, Any]] = []
    for comp in model["components"]:
        if comp["type"] == "pi_line":
            idx = int(comp["name"][1:])
            if idx in split_indices:
                b_from, b_to = comp["buses"]
                new_components.append(
                    {
                        "type": "coupled_rl",
                        "name": f"AL{idx}",
                        "buses": [b_from, b_to],
                        "impedance": _seq_impedance(r1, l1, r0, l0),
                        "artificial_line": True,
                    }
                )
                for end_tag, bus in (("a", b_from), ("b", b_to)):
                    for ph in ("a", "b", "c"):
                        new_components.append(
                            {
                                "type": "capacitor",
                                "name": f"CA{idx}_{end_tag}_{ph}",
                                "nodes": [f"{bus}.{ph}", "gnd"],
                                "capacitance_f": c_half,
                            }
                        )
                continue
        new_components.append(comp)
    model["components"] = new_components
    return model


# ---------------------------------------------------------------------------
# Family 2: Bergeron / frequency-dependent / phase-domain lines
# ---------------------------------------------------------------------------


def generate_bergeron_ring(
    n_buses: int,
    h: float,
    end_time_s: float,
    *,
    partitioning: str = "auto",
    switching: str = "interpolated",
    output_interval_steps: int = 1,
    method: str = "2s-dirk",
) -> dict[str, Any]:
    """Family 2a: 66 kV ring of 50 km Bergeron travelling-wave lines."""
    model = generate_pi_ring(
        n_buses,
        h,
        end_time_s,
        output_interval_steps=output_interval_steps,
        method=method,
        switching=switching,
        partitioning=partitioning,
    )
    model["name"] = f"Bergeron ring ({max(2, int(n_buses))} buses, 50 km)"
    for comp in model["components"]:
        if comp["type"] == "pi_line":
            comp["type"] = "bergeron_line"
            comp["length_km"] = 50.0
    return model


def generate_fd_line_ring(
    n_lines: int,
    h: float,
    end_time_s: float,
    *,
    partitioning: str = "every_line",
    switching: str = "grid",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 2b: ring of 50 km fitted frequency-dependent lines."""
    n = max(2, int(n_lines))
    w = 2.0 * math.pi * FREQ_HZ
    r_ld, l_ld = _load_rl_ohm_h(10e6, 3e6, 66e3)
    _, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        fault_start, fault_clear = 0.10, 0.20

    tpl = _fd_line_template()
    components: list[dict[str, Any]] = []
    for k in range(n):
        nxt = (k + 1) % n
        components.append(
            {
                "type": "frequency_dependent_line",
                "name": f"FD{k}",
                "nodes": [
                    [f"b{k}.a", f"b{k}.b", f"b{k}.c"],
                    [f"b{nxt}.a", f"b{nxt}.b", f"b{nxt}.c"],
                ],
                "transform": tpl["transform"],
                "modes": tpl["modes"],
                "fit": tpl["fit"],
            }
        )
        components.append(
            {
                "type": "coupled_rl",
                "name": f"LD{k}",
                "buses": [f"b{k}", "gnd"],
                "impedance": _seq_impedance(r_ld, l_ld),
            }
        )
        if k % 5 == 0:
            components.append(
                {
                    "type": "three_phase_source",
                    "name": f"G{k}",
                    "bus": f"b{k}",
                    "line_voltage_rms_v": 66e3,
                    "frequency_hz": FREQ_HZ,
                    "impedance": _seq_impedance(0.5, 5.0 / w, 1.5, 15.0 / w),
                }
            )
    faulted = n // 2
    components.append(
        {
            "type": "fault",
            "name": "F1",
            "bus": f"b{faulted}",
            "phases": ["a", "b", "c"],
            "ground": True,
            "start_time_s": fault_start,
            "clear_time_s": fault_clear,
        }
    )
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"frequency-dependent line ring ({n} lines, 50 km)",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "initialization": "steady_state",
            "switching": switching,
            "partitioning": partitioning,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "outputs": [
            {"type": "bus_voltage", "bus": f"b{faulted}"},
            {"type": "branch_current", "component": "F1"},
        ],
    }


def generate_pd_line_ref(
    n_lines: int,
    h: float,
    end_time_s: float,
    *,
    partitioning: str = "every_line",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 2c reference: 6-conductor phase-domain line energization."""
    n = max(1, int(n_lines))
    step_t, _, _ = compute_event_times(h, end_time_s)
    tpl = _pd_line_template()
    components: list[dict[str, Any]] = []
    outputs: list[dict[str, Any]] = []
    for k in range(n):
        components.extend(
            [
                {
                    "type": "three_phase_source",
                    "name": f"G{k}",
                    "bus": f"g{k}",
                    "line_voltage_rms_v": 275_000.0,
                    "frequency_hz": FREQ_HZ,
                    "impedance": _seq_impedance(1.0, 0.031831, 2.0, 0.095493),
                },
                {
                    "type": "three_phase_switch",
                    "name": f"CB{k}",
                    "buses": [f"g{k}", f"s{k}_1"],
                    "close_time_s": step_t,
                },
                {
                    "type": "phase_domain_line",
                    "name": f"PD{k}",
                    "nodes": [
                        [
                            f"s{k}_1.a",
                            f"s{k}_1.b",
                            f"s{k}_1.c",
                            f"s{k}_2.a",
                            f"s{k}_2.b",
                            f"s{k}_2.c",
                        ],
                        [
                            f"r{k}_1.a",
                            f"r{k}_1.b",
                            f"r{k}_1.c",
                            f"r{k}_2.a",
                            f"r{k}_2.b",
                            f"r{k}_2.c",
                        ],
                    ],
                    "characteristic_admittance": tpl["characteristic_admittance"],
                    "propagation": tpl["propagation"],
                    **({"fit": tpl["fit"]} if tpl["fit"] is not None else {}),
                },
            ]
        )
        if k == 0:
            outputs.extend(
                [
                    {"type": "bus_voltage", "bus": "r0_1"},
                    {"type": "bus_voltage", "bus": "r0_2"},
                ]
            )
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"phase-domain 6-conductor line ({n} lines)",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "switching": "grid",
            "partitioning": partitioning,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "outputs": outputs,
    }


# ---------------------------------------------------------------------------
# Family 3: Synchronous-machine multi-area systems (and optional IEEE 9/39/118)
# ---------------------------------------------------------------------------


def generate_sync_machine_areas(
    n_machines: int,
    h: float,
    end_time_s: float,
    *,
    line_type: str = "bergeron_line",
    partitioning: str = "auto",
    switching: str = "interpolated",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 3a: multi-area system with ``n_machines`` synchronous machines + AVR/governor."""
    m = max(1, int(n_machines))
    areas = m + 1  # Area 0 is the reference source; areas 1..m hold synchronous machines.
    buses_per_area = 4
    w = 2.0 * math.pi * FREQ_HZ
    r_ld, l_ld = _load_rl_ohm_h(10e6, 3e6, 66e3)
    _, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        fault_start, fault_clear = 0.10, 0.20

    tie_km = 50.0 if line_type == "bergeron_line" else 10.0
    components: list[dict[str, Any]] = []
    controls: list[dict[str, Any]] = []

    for g in range(areas):
        for k in range(buses_per_area):
            bus = f"b{g}_{k}"
            if k + 1 < buses_per_area:
                components.append(
                    {
                        "type": "pi_line",
                        "name": f"L{g}_{k}",
                        "buses": [bus, f"b{g}_{k + 1}"],
                        "length_km": 10.0,
                        "per_km": dict(LINE_PER_KM_SEQ),
                    }
                )
            components.append(
                {
                    "type": "coupled_rl",
                    "name": f"LD{g}_{k}",
                    "buses": [bus, "gnd"],
                    "impedance": _seq_impedance(r_ld, l_ld),
                }
            )
        if g == 0:
            components.append(
                {
                    "type": "three_phase_source",
                    "name": "G0",
                    "bus": "g0",
                    "line_voltage_rms_v": 11e3,
                    "frequency_hz": FREQ_HZ,
                    "impedance": _seq_impedance(0.01, 0.1 / w),
                }
            )
        else:
            sm = f"SM{g}"
            components.append(
                {
                    "type": "synchronous_machine",
                    "name": sm,
                    "bus": f"g{g}",
                    "rated_power_mva": 100.0,
                    "rated_voltage_kv": 11.0,
                    "frequency_hz": FREQ_HZ,
                    "xd_pu": 1.81,
                    "xq_pu": 1.76,
                    "xd_transient_pu": 0.30,
                    "xq_transient_pu": 0.65,
                    "xd_subtransient_pu": 0.23,
                    "xq_subtransient_pu": 0.25,
                    "xl_pu": 0.15,
                    "ra_pu": 0.003,
                    "td0_transient_s": 8.0,
                    "td0_subtransient_s": 0.03,
                    "tq0_transient_s": 1.0,
                    "tq0_subtransient_s": 0.07,
                    "inertia_h_s": 3.5,
                    "damping_pu": 0.0,
                    "field_voltage_signal": f"efd_{g}",
                    "mechanical_torque_signal": f"tm_{g}",
                    "operating_point": {
                        "active_power_mw": 40.0,
                        "reactive_power_mvar": 12.0,
                        "voltage_pu": 1.0,
                        "angle_deg": 0.0,
                    },
                }
            )
            controls.extend(
                [
                    {"type": "constant", "name": f"one_{g}", "value": 1.0},
                    {
                        "type": "measurement",
                        "name": f"vt_{g}",
                        "quantity": {
                            "type": "component_signal",
                            "component": sm,
                            "signal": "terminal_voltage_pu",
                        },
                    },
                    {
                        "type": "measurement",
                        "name": f"speed_{g}",
                        "quantity": {
                            "type": "component_signal",
                            "component": sm,
                            "signal": "speed_pu",
                        },
                    },
                    {
                        "type": "measurement",
                        "name": f"efd0_{g}",
                        "quantity": {
                            "type": "component_signal",
                            "component": sm,
                            "signal": "initial_field_voltage_pu",
                        },
                    },
                    {
                        "type": "measurement",
                        "name": f"tm0_{g}",
                        "quantity": {
                            "type": "component_signal",
                            "component": sm,
                            "signal": "initial_mechanical_torque_pu",
                        },
                    },
                    {"type": "gain", "name": f"efd0_over_ka_{g}", "input": f"efd0_{g}", "gain": 0.005},
                    {
                        "type": "sum",
                        "name": f"vref_now_{g}",
                        "inputs": [f"vt_{g}", f"efd0_over_ka_{g}"],
                        "signs": [1.0, 1.0],
                    },
                    {"type": "initial_value", "name": f"vref_{g}", "input": f"vref_now_{g}"},
                    {
                        "type": "sum",
                        "name": f"v_error_{g}",
                        "inputs": [f"vref_{g}", f"vt_{g}"],
                        "signs": [1.0, -1.0],
                    },
                    {
                        "type": "lag",
                        "name": f"efd_{g}",
                        "input": f"v_error_{g}",
                        "gain": 200.0,
                        "time_constant_s": 0.02,
                        "minimum": -6.4,
                        "maximum": 7.0,
                    },
                    {"type": "initial_value", "name": f"pref_{g}", "input": f"tm0_{g}"},
                    {
                        "type": "sum",
                        "name": f"speed_error_{g}",
                        "inputs": [f"one_{g}", f"speed_{g}"],
                        "signs": [1.0, -1.0],
                    },
                    {"type": "gain", "name": f"droop_{g}", "input": f"speed_error_{g}", "gain": 20.0},
                    {
                        "type": "sum",
                        "name": f"p_command_{g}",
                        "inputs": [f"pref_{g}", f"droop_{g}"],
                        "signs": [1.0, 1.0],
                    },
                    {
                        "type": "lag",
                        "name": f"pm_{g}",
                        "input": f"p_command_{g}",
                        "gain": 1.0,
                        "time_constant_s": 0.5,
                        "minimum": 0.0,
                        "maximum": 1.1,
                    },
                    {
                        "type": "quotient",
                        "name": f"tm_{g}",
                        "inputs": [f"pm_{g}", f"speed_{g}"],
                        "minimum_denominator": 0.1,
                    },
                ]
            )
        components.append(
            {
                "type": "three_phase_transformer",
                "name": f"T{g}",
                "buses": [f"b{g}_0", f"g{g}"],
                "vector_group": "YNd11",
                "rated_voltage_kv": [66.0, 11.0],
                "rated_power_mva": 100.0,
                "rated_frequency_hz": FREQ_HZ,
                "impedance_percent": 12.0,
                "resistance_percent": 0.3,
                "no_load_current_percent": 0.2,
                "no_load_loss_kw": 50.0,
            }
        )
        nxt = (g + 1) % areas
        components.append(
            {
                "type": line_type,
                "name": f"X{g}",
                "buses": [f"b{g}_{buses_per_area - 1}", f"b{nxt}_0"],
                "length_km": tie_km,
                "per_km": dict(LINE_PER_KM_SEQ),
            }
        )

    faulted = f"b{areas // 2}_2"
    components.append(
        {
            "type": "fault",
            "name": "F1",
            "bus": faulted,
            "phases": ["a", "b", "c"],
            "ground": True,
            "start_time_s": fault_start,
            "clear_time_s": fault_clear,
        }
    )
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"synchronous machines ({m} units, {line_type})",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "initialization": "steady_state",
            "switching": switching,
            "partitioning": partitioning,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "controls": controls,
        "outputs": [
            {"type": "bus_voltage", "bus": faulted},
            {"type": "branch_current", "component": "F1"},
            {"type": "signal", "signal": "vt_1"},
            {"type": "signal", "signal": "speed_1"},
            {"type": "signal", "signal": "efd_1"},
            {"type": "signal", "signal": "tm_1"},
        ],
    }


def pandapower_available() -> bool:
    try:
        if importlib.util.find_spec("pandapower") is None:
            return False
        if importlib.util.find_spec("openkeito") is None:
            py_dir = str(ROOT / "python")
            if py_dir not in sys.path:
                sys.path.append(py_dir)
        return (
            importlib.util.find_spec("pandapower.networks") is not None
            and importlib.util.find_spec("openkeito.pandapower") is not None
        )
    except Exception:
        return False


def generate_ieee_benchmark(
    case_name: str,
    h: float,
    end_time_s: float,
    *,
    output_interval_steps: int = 1,
) -> dict[str, Any] | None:
    """Family 3b (optional): IEEE 9, 39, or 118 converted via ``openkeito.pandapower``."""
    if not pandapower_available():
        return None
    if importlib.util.find_spec("openkeito") is None:
        py_dir = str(ROOT / "python")
        if py_dir not in sys.path:
            sys.path.append(py_dir)
    import pandapower.networks as pn
    from openkeito import dynamics
    from openkeito import pandapower as ok_pp

    builders = {
        "ieee9": pn.case9,
        "ieee39": pn.case39,
        "ieee118": pn.case118,
    }
    if case_name not in builders:
        raise ValueError(f"unsupported IEEE case: {case_name}")
    net = builders[case_name]()
    conv = ok_pp.from_pandapower(
        net,
        time_step_s=h,
        end_time_s=end_time_s,
        generators="machine",
        output_interval_steps=output_interval_steps,
    )
    model = conv.model
    for comp in list(model["components"]):
        if comp.get("type") == "synchronous_machine":
            name = comp["name"]
            dynamics.add_controls(
                model,
                name,
                dynamics.tgov1(name, r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0),
                dynamics.sexs(name, k=100.0, ta=1.0, tb=10.0, te=0.1, emin=-4.0, emax=5.0),
            )
    _, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        fault_start, fault_clear = 0.10, 0.20
    # Attach a three-phase fault on a middle load bus.
    bus_names = sorted(
        {
            c["bus"]
            for c in model["components"]
            if c.get("type") == "three_phase_load" and "bus" in c
        }
    )
    if not bus_names:
        bus_names = sorted(
            {
                c["buses"][0]
                for c in model["components"]
                if c.get("type") == "coupled_rl"
                and isinstance(c.get("buses"), list)
                and len(c["buses"]) == 2
                and c["buses"][1] == "gnd"
            }
        )
    if bus_names:
        target_bus = bus_names[len(bus_names) // 2]
        model["components"].append(
            {
                "type": "fault",
                "name": "F_RT",
                "bus": target_bus,
                "phases": ["a", "b", "c"],
                "ground": True,
                "fault_resistance_ohm": 1.0,
                "start_time_s": fault_start,
                "clear_time_s": fault_clear,
            }
        )
        model["outputs"] = [
            {"type": "bus_voltage", "bus": target_bus},
            {"type": "branch_current", "component": "F_RT"},
        ]
    model["simulation"]["partitioning"] = "off"
    model["name"] = f"{case_name.upper()} synchronous-machine benchmark"
    return model


# ---------------------------------------------------------------------------
# Family 4: Averaged grid-following converters (GFL)
# ---------------------------------------------------------------------------


def generate_gfl_system(
    n_converters: int,
    h: float,
    end_time_s: float,
    *,
    divided: bool = False,
    partitioning: str = "every_line",
    switching: str = "interpolated",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 4: ``n_converters`` averaged 2 MVA grid-following converters."""
    k_count = max(1, int(n_converters))
    step_t, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        step_t, fault_start, fault_clear = 0.10, 0.20, 0.30

    components: list[dict[str, Any]] = []
    controls: list[dict[str, Any]] = []

    if not divided or k_count == 1:
        components.append(
            {
                "type": "three_phase_source",
                "name": "G0",
                "bus": "b_src",
                "line_voltage_rms_v": 6600.0,
                "frequency_hz": FREQ_HZ,
            }
        )
        for k in range(k_count):
            bus = f"b{k}"
            components.extend(
                [
                    {
                        "type": "coupled_rl",
                        "name": f"Z{k}",
                        "buses": ["b_src", bus],
                        "impedance": _seq_impedance(0.2, 0.006, 0.6, 0.018),
                    },
                    {
                        "type": "three_phase_load",
                        "name": f"LD{k}",
                        "bus": bus,
                        "rated_voltage_kv": 6.6,
                        "rated_frequency_hz": FREQ_HZ,
                        "active_power_mw": 1.0,
                        "reactive_power_mvar": 0.3,
                    },
                    {
                        "type": "grid_following_converter",
                        "name": f"PV{k}",
                        "bus": bus,
                        "rated_power_mva": 2.0,
                        "rated_voltage_kv": 6.6,
                        "rated_frequency_hz": FREQ_HZ,
                        "reference": {
                            "type": "power",
                            "active_power_mw": f"p_cmd_{k}",
                            "reactive_power_mvar": 0.0,
                        },
                        "operating_point": {
                            "active_power_mw": 1.0,
                            "reactive_power_mvar": 0.0,
                            "voltage_kv": 6.516163,
                            "angle_deg": 0.14131,
                        },
                    },
                ]
            )
            controls.append(
                {
                    "type": "step",
                    "name": f"p_cmd_{k}",
                    "time_s": step_t,
                    "before": 1.0,
                    "after": 1.6,
                }
            )
        part_mode = "off"
    else:
        # K decoupled areas joined into a 66 kV ring by 50 km Bergeron lines.
        # Each area has its own source/load/converter and independent step block
        # so PartControls partitions cleanly and windowed chunks activate.
        w = 2.0 * math.pi * FREQ_HZ
        r_ld, l_ld = _load_rl_ohm_h(10e6, 3e6, 66e3)
        for k in range(k_count):
            tbus = f"t{k}"
            nxt = (k + 1) % k_count
            components.extend(
                [
                    {
                        "type": "three_phase_source",
                        "name": f"G{k}",
                        "bus": f"src{k}",
                        "line_voltage_rms_v": 66e3,
                        "frequency_hz": FREQ_HZ,
                        "impedance": _seq_impedance(0.5, 5.0 / w, 1.5, 15.0 / w),
                    },
                    {
                        "type": "coupled_rl",
                        "name": f"ZS{k}",
                        "buses": [f"src{k}", tbus],
                        "impedance": _seq_impedance(0.4, 0.012, 1.2, 0.036),
                    },
                    {
                        "type": "coupled_rl",
                        "name": f"LD{k}",
                        "buses": [tbus, "gnd"],
                        "impedance": _seq_impedance(r_ld, l_ld),
                    },
                    {
                        "type": "grid_following_converter",
                        "name": f"PV{k}",
                        "bus": tbus,
                        "rated_power_mva": 20.0,
                        "rated_voltage_kv": 66.0,
                        "rated_frequency_hz": FREQ_HZ,
                        "reference": {
                            "type": "power",
                            "active_power_mw": f"p_cmd_{k}",
                            "reactive_power_mvar": 0.0,
                        },
                        "operating_point": {
                            "active_power_mw": 10.0,
                            "reactive_power_mvar": 0.0,
                            "voltage_kv": 66.0,
                            "angle_deg": 0.0,
                        },
                    },
                    {
                        "type": "bergeron_line",
                        "name": f"BL{k}",
                        "buses": [tbus, f"t{nxt}"],
                        "length_km": 50.0,
                        "per_km": dict(LINE_PER_KM_SEQ),
                    },
                ]
            )
            controls.append(
                {
                    "type": "step",
                    "name": f"p_cmd_{k}",
                    "time_s": step_t,
                    "before": 10.0,
                    "after": 16.0,
                }
            )
        part_mode = partitioning

    fault_bus = f"t{k_count // 2}" if (divided and k_count > 1) else f"b{k_count // 2}"
    fault_r = 20.0 if (divided and k_count > 1) else 1.5
    components.append(
        {
            "type": "fault",
            "name": "F1",
            "bus": fault_bus,
            "phases": ["a", "b", "c"],
            "ground": True,
            "fault_resistance_ohm": fault_r,
            "start_time_s": fault_start,
            "clear_time_s": fault_clear,
        }
    )
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"GFL converters ({k_count} units, {'divided' if divided else 'shared'})",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "initialization": "steady_state",
            "switching": switching,
            "partitioning": part_mode,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "controls": controls,
        "outputs": [
            {"type": "bus_voltage", "bus": fault_bus},
            {"type": "branch_current", "component": "PV0"},
            {"type": "signal", "signal": "PV0.p"},
            {"type": "signal", "signal": "PV0.q"},
            {"type": "signal", "signal": "PV0.v_d"},
            {"type": "signal", "signal": "PV0.i_d"},
            {"type": "signal", "signal": "PV0.i_q"},
            {"type": "signal", "signal": "PV0.pll.frequency_hz"},
        ],
    }


# ---------------------------------------------------------------------------
# Family 5: Switching converters (buck chopper and K three-phase PWM inverters)
# ---------------------------------------------------------------------------


def generate_buck(
    h: float,
    end_time_s: float,
    *,
    switching: str = "interpolated",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 5a: 10 kHz PWM buck converter (grid or interpolated)."""
    duty = 0.405 if switching == "interpolated" else 0.41
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"buck converter ({switching})",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "method": "2s-dirk",
            "switching": switching,
            "partitioning": "off",
            "output_interval_steps": output_interval_steps,
        },
        "components": [
            {
                "type": "voltage_source",
                "name": "E1",
                "nodes": ["n1", "gnd"],
                "waveform": {"type": "dc", "value": 100.0},
            },
            {
                "type": "controlled_switch",
                "name": "S1",
                "nodes": ["n1", "sw"],
                "gate": "pwm",
            },
            {"type": "diode", "name": "D1", "nodes": ["gnd", "sw"]},
            {"type": "inductor", "name": "L1", "nodes": ["sw", "out"], "inductance_h": 1e-3},
            {"type": "capacitor", "name": "C1", "nodes": ["out", "gnd"], "capacitance_f": 1e-4},
            {"type": "resistor", "name": "R1", "nodes": ["out", "gnd"], "resistance_ohm": 10.0},
        ],
        "controls": [
            {"type": "constant", "name": "duty", "value": duty},
            {"type": "triangle_wave", "name": "carrier", "frequency_hz": 10_000.0},
            {"type": "comparator", "name": "pwm", "inputs": ["duty", "carrier"]},
        ],
        "outputs": [
            {"type": "node_voltage", "node": "sw"},
            {"type": "node_voltage", "node": "out"},
            {"type": "branch_current", "component": "L1"},
            {"type": "branch_current", "component": "D1"},
            {"type": "signal", "signal": "pwm"},
        ],
    }


def generate_pwm_inverters(
    n_inverters: int,
    h: float,
    end_time_s: float,
    *,
    switching: str = "interpolated",
    partitioning: str = "every_line",
    linear_solver: str = "auto",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 5b: ``n_inverters`` three-phase 2-level PWM inverters on 50 km Bergeron lines."""
    n = max(1, int(n_inverters))
    components: list[dict[str, Any]] = []
    controls: list[dict[str, Any]] = []
    for ph, angle in (("a", 0.0), ("b", -120.0), ("c", 120.0)):
        controls.append(
            {
                "type": "sine_wave",
                "name": f"m_{ph}",
                "amplitude": 0.89,
                "frequency_hz": FREQ_HZ,
                "phase_deg": 90.0 + 11.9 + angle,
            }
        )
    phase_step = 360.0 / n
    for k in range(n):
        dcp, dcn, sw, bus = f"dcp{k}", f"dcn{k}", f"sw{k}", f"b{k}"
        if k % 8 == 0:
            components.extend(
                [
                    {
                        "type": "three_phase_source",
                        "name": f"G{k}",
                        "bus": f"g{k}",
                        "line_voltage_rms_v": 400.0,
                        "frequency_hz": FREQ_HZ,
                    },
                    {
                        "type": "coupled_rl",
                        "name": f"ZG{k}",
                        "buses": [f"g{k}", bus],
                        "impedance": _seq_impedance(0.02, 0.2e-3),
                    },
                ]
            )
        components.extend(
            [
                {
                    "type": "voltage_source",
                    "name": f"EP{k}",
                    "nodes": [dcp, "gnd"],
                    "waveform": {"type": "dc", "value": 375.0},
                },
                {
                    "type": "voltage_source",
                    "name": f"EN{k}",
                    "nodes": [dcn, "gnd"],
                    "waveform": {"type": "dc", "value": -375.0},
                },
                {
                    "type": "coupled_rl",
                    "name": f"LF{k}",
                    "buses": [sw, bus],
                    "impedance": _seq_impedance(0.2, 2e-3),
                },
                {
                    "type": "coupled_rl",
                    "name": f"LD{k}",
                    "buses": [bus, "gnd"],
                    "impedance": _seq_impedance(3.2, 1e-3),
                },
            ]
        )
        if n >= 2:
            components.append(
                {
                    "type": "bergeron_line",
                    "name": f"L{k}",
                    "buses": [bus, f"b{(k + 1) % n}"],
                    "length_km": 50.0,
                    "per_km": dict(LINE_PER_KM_SEQ),
                }
            )
        carrier = f"carrier{k}"
        controls.append(
            {
                "type": "triangle_wave",
                "name": carrier,
                "frequency_hz": 2450.0,
                "minimum": -1.0,
                "maximum": 1.0,
                "phase_deg": phase_step * k,
            }
        )
        for ph in ("a", "b", "c"):
            node = f"{sw}.{ph}"
            gp, gn = f"gp{k}{ph}", f"gn{k}{ph}"
            components.extend(
                [
                    {"type": "controlled_switch", "name": f"SP{k}{ph}", "nodes": [dcp, node], "gate": gp},
                    {"type": "controlled_switch", "name": f"SN{k}{ph}", "nodes": [node, dcn], "gate": gn},
                    {"type": "diode", "name": f"DP{k}{ph}", "nodes": [node, dcp]},
                    {"type": "diode", "name": f"DN{k}{ph}", "nodes": [dcn, node]},
                ]
            )
            controls.extend(
                [
                    {"type": "comparator", "name": gp, "inputs": [f"m_{ph}", carrier]},
                    {"type": "comparator", "name": gn, "inputs": [carrier, f"m_{ph}"]},
                ]
            )
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"{n} PWM inverters ({switching})",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "switching": switching,
            "partitioning": partitioning if n >= 2 else "off",
            "linear_solver": linear_solver,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "controls": controls,
        "outputs": [
            {"type": "branch_current", "component": "LF0"},
            {"type": "bus_voltage", "bus": f"b{n // 2}"},
        ],
    }


# ---------------------------------------------------------------------------
# Family 6: Grid-forming converters (GFM: VSM and LC + virtual impedance)
# ---------------------------------------------------------------------------


def _gfm_component(name: str, bus: str, p_cmd: str, lc_filter: bool) -> dict[str, Any]:
    base: dict[str, Any] = {
        "type": "grid_forming_converter",
        "name": name,
        "bus": bus,
        "rated_power_mva": 2.0,
        "rated_voltage_kv": 6.6,
        "rated_frequency_hz": FREQ_HZ,
        "reference": {"active_power_mw": p_cmd},
        "operating_point": {
            "active_power_mw": 1.6,
            "reactive_power_mvar": 0.411436,
            "voltage_kv": 6.6,
            "angle_deg": 0.0,
        },
    }
    if lc_filter:
        base["active_power_control"] = {
            "type": "virtual_synchronous_machine",
            "inertia_constant_s": 2.0,
            "damping_pu": 20.0,
            "damping_reference": "pll",
            "droop_gain_pu": 20.0,
            "pll_natural_frequency_hz": 20.0,
        }
        base["filter"] = {
            "type": "lc",
            "capacitor_susceptance_pu": 0.05,
            "damping_resistance_pu": 0.5,
            "grid_side_resistance_pu": 0.005,
            "grid_side_reactance_pu": 0.15,
        }
        base["current_limit_method"] = {
            "type": "virtual_impedance",
            "threshold_pu": 1.0,
            "x_over_r": 5.0,
        }
    else:
        base["active_power_control"] = {
            "type": "virtual_synchronous_machine",
            "inertia_constant_s": 2.0,
            "damping_pu": 20.0,
        }
    return base


def generate_gfm_system(
    n_converters: int,
    h: float,
    end_time_s: float,
    *,
    lc_filter: bool = True,
    divided: bool = False,
    partitioning: str = "every_line",
    switching: str = "interpolated",
    output_interval_steps: int = 1,
) -> dict[str, Any]:
    """Family 6: ``n_converters`` grid-forming converters (VSM or LC + virtual impedance)."""
    k_count = max(1, int(n_converters))
    step_t, fault_start, fault_clear = compute_event_times(h, end_time_s)
    if end_time_s >= 0.40:
        step_t, fault_start, fault_clear = 0.10, 0.20, 0.30

    components: list[dict[str, Any]] = []
    controls: list[dict[str, Any]] = []

    if not divided or k_count == 1:
        components.append(
            {
                "type": "three_phase_source",
                "name": "S0",
                "bus": "b_src",
                "line_voltage_rms_v": 6600.0,
                "frequency_hz": FREQ_HZ,
                "angle_deg": -40.263219,
            }
        )
        for k in range(k_count):
            bus = f"b{k}"
            components.extend(
                [
                    {
                        "type": "coupled_rl",
                        "name": f"Z{k}",
                        "buses": ["b_src", bus],
                        "impedance": _seq_impedance(1.805993, 0.05748653),
                    },
                    _gfm_component(f"GFM{k}", bus, f"p_cmd_{k}", lc_filter),
                ]
            )
            controls.append(
                {
                    "type": "step",
                    "name": f"p_cmd_{k}",
                    "time_s": step_t,
                    "before": 1.6,
                    "after": 1.2,
                }
            )
        part_mode = "off"
    else:
        # K symmetric weak-grid GFM areas coupled at 66 kV by 50 km Bergeron lines.
        # Because every area starts at the same 6.6 kV / 0 deg operating point,
        # steady-state tie flow is near zero for any K >= 2.
        for k in range(k_count):
            bus = f"b{k}"
            tbus = f"t{k}"
            nxt = (k + 1) % k_count
            components.extend(
                [
                    {
                        "type": "three_phase_source",
                        "name": f"S{k}",
                        "bus": f"src{k}",
                        "line_voltage_rms_v": 6600.0,
                        "frequency_hz": FREQ_HZ,
                        "angle_deg": -40.263219,
                    },
                    {
                        "type": "coupled_rl",
                        "name": f"Z{k}",
                        "buses": [f"src{k}", bus],
                        "impedance": _seq_impedance(1.805993, 0.05748653),
                    },
                    _gfm_component(f"GFM{k}", bus, f"p_cmd_{k}", lc_filter),
                    {
                        "type": "three_phase_transformer",
                        "name": f"T{k}",
                        "buses": [tbus, bus],
                        "vector_group": "YNyn0",
                        "rated_voltage_kv": [66.0, 6.6],
                        "rated_power_mva": 10.0,
                        "rated_frequency_hz": FREQ_HZ,
                        "impedance_percent": 8.0,
                        "resistance_percent": 0.4,
                    },
                    {
                        "type": "bergeron_line",
                        "name": f"BL{k}",
                        "buses": [tbus, f"t{nxt}"],
                        "length_km": 50.0,
                        "per_km": dict(LINE_PER_KM_SEQ),
                    },
                ]
            )
            controls.append(
                {
                    "type": "step",
                    "name": f"p_cmd_{k}",
                    "time_s": step_t,
                    "before": 1.6,
                    "after": 1.2,
                }
            )
        part_mode = partitioning

    fault_bus = f"b{k_count // 2}"
    components.append(
        {
            "type": "fault",
            "name": "F1",
            "bus": fault_bus,
            "phases": ["a", "b", "c"],
            "ground": True,
            "fault_resistance_ohm": 0.76230,
            "start_time_s": fault_start,
            "clear_time_s": fault_clear,
        }
    )
    outputs: list[dict[str, Any]] = [
        {"type": "bus_voltage", "bus": fault_bus},
        {"type": "branch_current", "component": "GFM0"},
        {"type": "signal", "signal": "GFM0.p"},
        {"type": "signal", "signal": "GFM0.q"},
        {"type": "signal", "signal": "GFM0.frequency_hz"},
        {"type": "signal", "signal": "GFM0.emf"},
        {"type": "signal", "signal": "GFM0.i_d"},
        {"type": "signal", "signal": "GFM0.i_q"},
    ]
    if lc_filter:
        outputs.extend(
            [
                {"type": "signal", "signal": "GFM0.vi_resistance"},
                {"type": "signal", "signal": "GFM0.limit_active"},
            ]
        )
    else:
        outputs.append({"type": "signal", "signal": "GFM0.limited"})

    kind = "LC+VI" if lc_filter else "VSM"
    return {
        "format": "openkeito-model",
        "version": "0.24",
        "name": f"GFM converters ({k_count} units, {kind}, {'divided' if divided else 'shared'})",
        "simulation": {
            "time_step_s": h,
            "end_time_s": end_time_s,
            "initialization": "steady_state",
            "switching": switching,
            "partitioning": part_mode,
            "output_interval_steps": output_interval_steps,
        },
        "components": components,
        "controls": controls,
        "outputs": outputs,
    }


# ---------------------------------------------------------------------------
# Process affinity helpers (Windows SetProcessAffinityMask / Linux taskset)
# ---------------------------------------------------------------------------


def parse_affinity_mask(mask_text: str | None) -> int | None:
    if mask_text is None:
        return None
    text = mask_text.strip()
    if not text:
        return None
    if text.lower().startswith("0x"):
        val = int(text, 16)
    elif all(c in "0123456789abcdefABCDEF" for c in text) and any(c in "abcdefABCDEF" for c in text):
        val = int(text, 16)
    else:
        val = int(text, 0)
    if val <= 0:
        raise ValueError(f"affinity mask must be positive: {mask_text!r}")
    return val


def _windows_set_affinity(mask: int) -> int:
    import ctypes

    kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
    kernel32.GetCurrentProcess.restype = ctypes.c_void_p
    kernel32.GetProcessAffinityMask.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.POINTER(ctypes.c_size_t),
    ]
    kernel32.SetProcessAffinityMask.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    proc = kernel32.GetCurrentProcess()
    proc_mask = ctypes.c_size_t(0)
    sys_mask = ctypes.c_size_t(0)
    if not kernel32.GetProcessAffinityMask(proc, ctypes.byref(proc_mask), ctypes.byref(sys_mask)):
        raise RuntimeError("GetProcessAffinityMask failed")
    effective = mask & sys_mask.value
    if effective == 0:
        raise ValueError(
            f"affinity mask {hex(mask)} has no cores in system mask {hex(sys_mask.value)}"
        )
    if not kernel32.SetProcessAffinityMask(proc, effective):
        raise RuntimeError(f"SetProcessAffinityMask({hex(effective)}) failed")
    return proc_mask.value


def run_with_affinity(
    cmd: list[str],
    affinity_mask: int | None,
    timeout_s: float | None = None,
) -> subprocess.CompletedProcess[str]:
    """Run ``cmd`` pinned to ``affinity_mask`` on Windows or Linux."""
    if affinity_mask is None:
        return subprocess.run(
            cmd,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=timeout_s,
            check=False,
        )
    if os.name == "nt":
        prev = _windows_set_affinity(affinity_mask)
        try:
            return subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=timeout_s,
                check=False,
            )
        finally:
            try:
                _windows_set_affinity(prev)
            except Exception:
                pass
    if shutil.which("taskset"):
        return subprocess.run(
            ["taskset", hex(affinity_mask), *cmd],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=timeout_s,
            check=False,
        )
    if hasattr(os, "sched_setaffinity"):
        cpus = {i for i in range(affinity_mask.bit_length()) if (affinity_mask >> i) & 1}
        prev_cpus = os.sched_getaffinity(0)
        os.sched_setaffinity(0, cpus)
        try:
            return subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=timeout_s,
                check=False,
            )
        finally:
            os.sched_setaffinity(0, prev_cpus)
    raise RuntimeError("CPU affinity pinning is not supported on this platform")


# ---------------------------------------------------------------------------
# Benchmark invocation and validation helpers
# ---------------------------------------------------------------------------


def validate_model_json(bench_exe: Path, model_path: Path) -> dict[str, Any]:
    done = subprocess.run(
        [str(bench_exe), "--model", str(model_path), "--validate-only", "--json"],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    if not done.stdout.strip():
        raise RuntimeError(f"validate failed with empty stdout (rc={done.returncode}): {done.stderr}")
    doc = json.loads(done.stdout)
    if done.returncode != 0 or not doc.get("valid", False):
        raise RuntimeError(f"model validation failed for {model_path.name}: {doc.get('errors')}")
    return doc


def check_run_health(result: dict[str, Any], label: str) -> None:
    if not result.get("valid", False):
        raise RuntimeError(f"{label}: model invalid: {result.get('errors')}")
    if result.get("status") != "completed":
        raise RuntimeError(f"{label}: status={result.get('status')!r}, error={result.get('error')}")
    w223 = [w for w in result.get("warnings", []) if w.get("code") == "W223"]
    if w223:
        raise RuntimeError(f"{label}: numeric growth warning W223 detected: {w223}")


def run_bench_once(
    bench_exe: Path,
    model_path: Path,
    *,
    threads: str | int,
    max_chunk: int | None = None,
    mode: str = "latency",
    output_mode: str = "none",
    out_dir: Path | None = None,
    output_interval_steps: int | None = None,
    warmup_steps: int | None = None,
    affinity_mask: int | None = None,
    timeout_s: float | None = None,
) -> dict[str, Any]:
    cmd = [
        str(bench_exe),
        "--model",
        str(model_path),
        "--threads",
        str(threads),
        "--mode",
        mode,
        "--output-mode",
        output_mode,
        "--json",
    ]
    if max_chunk is not None:
        cmd.extend(["--max-chunk", str(max_chunk)])
    if out_dir is not None:
        cmd.extend(["--out", str(out_dir), "--force"])
    if output_interval_steps is not None:
        cmd.extend(["--output-interval-steps", str(output_interval_steps)])
    if warmup_steps is not None:
        cmd.extend(["--warmup-steps", str(warmup_steps)])

    done = run_with_affinity(cmd, affinity_mask, timeout_s=timeout_s)
    if not done.stdout.strip():
        raise RuntimeError(
            f"realtime_bench produced empty stdout (rc={done.returncode}): {done.stderr.strip()}"
        )
    doc = json.loads(done.stdout)
    check_run_health(doc, f"{model_path.name} ({mode}, threads={threads}, out={output_mode})")
    return doc


# ---------------------------------------------------------------------------
# Aggregation and scale-limit search
# ---------------------------------------------------------------------------


def aggregate_interleaved_rounds(
    throughput_runs: list[dict[str, Any]],
    latency_runs: list[dict[str, Any]],
    *,
    use_total_ns: bool = False,
) -> dict[str, Any]:
    """Summarize interleaved throughput (NoObserver) and latency (StepObserver) rounds."""
    if not throughput_runs and not latency_runs:
        raise ValueError("at least one run is required")
    ref = latency_runs[0] if latency_runs else throughput_runs[0]
    series_key = "total_ns" if use_total_ns else "compute_ns"

    def med(values: list[float]) -> float | None:
        return statistics.median(values) if values else None

    tp_rtf = [r["rtf"] for r in throughput_runs if r.get("rtf") is not None]
    tp_compute_rtf = [r["compute_rtf"] for r in throughput_runs if r.get("compute_rtf") is not None]
    tp_mean_ns = [
        r["mean_step_ns"] if use_total_ns else r["compute_mean_step_ns"]
        for r in throughput_runs
        if (r.get("mean_step_ns") if use_total_ns else r.get("compute_mean_step_ns")) is not None
    ]
    lat_whole_mean_ns = [
        r["mean_step_ns"] if use_total_ns else r["compute_mean_step_ns"]
        for r in latency_runs
        if (r.get("mean_step_ns") if use_total_ns else r.get("compute_mean_step_ns")) is not None
    ]

    lat_rtf = [r["rtf"] for r in latency_runs if r.get("rtf") is not None]
    lat_mean_ns: list[float] = []
    lat_median_ns: list[float] = []
    lat_p95_ns: list[float] = []
    lat_p99_ns: list[float] = []
    lat_p99_9_ns: list[float] = []
    lat_p99_99_ns: list[float] = []
    lat_steady_max_ns: list[float] = []
    lat_all_max_ns: list[float] = []
    chunk_max_ns_list: list[float] = []
    chunk_ratio_list: list[float] = []
    timer_cal_list: list[float] = []

    for r in latency_runs:
        if r.get("timer_calibration_ns") is not None:
            timer_cal_list.append(float(r["timer_calibration_ns"]))
        steady = r.get("steady") or r.get("all_steps")
        all_s = r.get("all_steps") or steady
        if steady and steady.get(series_key):
            s = steady[series_key]
            lat_mean_ns.append(float(s["mean"]))
            lat_median_ns.append(float(s["median"]))
            lat_p95_ns.append(float(s["p95"]))
            lat_p99_ns.append(float(s["p99"]))
            lat_p99_9_ns.append(float(s["p99_9"]))
            lat_p99_99_ns.append(float(s["p99_99"]))
            lat_steady_max_ns.append(float(s["max"]))
        if all_s and all_s.get(series_key):
            lat_all_max_ns.append(float(all_s[series_key]["max"]))
        if r.get("chunk_max_ns") is not None:
            chunk_max_ns_list.append(float(r["chunk_max_ns"]))
        if r.get("chunk_max_ratio_to_lh") is not None:
            chunk_ratio_list.append(float(r["chunk_max_ratio_to_lh"]))

    med_tp_mean = med(tp_mean_ns)
    med_lat_whole_mean = med(lat_whole_mean_ns)
    med_lat_mean = med(lat_mean_ns)
    observer_overhead_ns = (
        (med_lat_whole_mean - med_tp_mean)
        if (med_tp_mean is not None and med_lat_whole_mean is not None)
        else None
    )

    return {
        "openkeito_version": ref.get("openkeito_version"),
        "unknowns": ref["unknowns"],
        "parts": ref["parts"],
        "largest_part_unknowns": ref["largest_part_unknowns"],
        "columns": ref["columns"],
        "time_step_s": ref["time_step_s"],
        "steps": ref["steps"],
        "threads_requested": ref["threads_requested"],
        "threads_used": ref["threads_used"],
        "max_chunk_requested": ref["max_chunk_requested"],
        "max_chunk_observed": max(
            (r["max_chunk_observed"] for r in latency_runs if r.get("max_chunk_observed") is not None),
            default=None,
        ),
        "output_mode": ref["output_mode"],
        "output_interval_steps": ref["output_interval_steps"],
        "rounds": max(len(throughput_runs), len(latency_runs)),
        "timer_calibration_ns": med(timer_cal_list),
        "throughput_rtf": med(tp_rtf),
        "throughput_compute_rtf": med(tp_compute_rtf),
        "throughput_mean_step_ns": med_tp_mean,
        "latency_rtf": med(lat_rtf),
        "observer_overhead_ns": observer_overhead_ns,
        "mean_ns": med_lat_mean,
        "median_ns": med(lat_median_ns),
        "p95_ns": med(lat_p95_ns),
        "p99_ns": med(lat_p99_ns),
        "p99_9_ns": med(lat_p99_9_ns),
        "p99_99_ns": med(lat_p99_99_ns),
        "steady_max_ns": med(lat_steady_max_ns),
        "all_max_ns": med(lat_all_max_ns),
        "chunk_max_ns": med(chunk_max_ns_list),
        "chunk_max_ratio_to_lh": med(chunk_ratio_list),
    }


def run_interleaved_pair(
    bench_exe: Path,
    model_path: Path,
    work_dir: Path,
    *,
    threads: str | int,
    max_chunk: int | None,
    output_mode: str,
    output_interval_steps: int | None,
    rounds: int,
    affinity_mask: int | None,
) -> dict[str, Any]:
    """Run ``rounds`` interleaved throughput + latency rounds and summarize them."""
    if output_mode != "none":
        work_dir.mkdir(parents=True, exist_ok=True)
    tp_runs: list[dict[str, Any]] = []
    lat_runs: list[dict[str, Any]] = []
    for r in range(rounds):
        order = ("throughput", "latency") if r % 2 == 0 else ("latency", "throughput")
        for mode in order:
            out_sub = None
            if output_mode != "none":
                out_sub = work_dir / f"out_{mode}_{r}"
            try:
                res = run_bench_once(
                    bench_exe,
                    model_path,
                    threads=threads,
                    max_chunk=max_chunk,
                    mode=mode,
                    output_mode=output_mode,
                    out_dir=out_sub,
                    output_interval_steps=output_interval_steps,
                    affinity_mask=affinity_mask,
                )
            finally:
                if out_sub is not None and out_sub.exists():
                    shutil.rmtree(out_sub, ignore_errors=True)
            if mode == "throughput":
                tp_runs.append(res)
            else:
                lat_runs.append(res)
    summary = aggregate_interleaved_rounds(
        tp_runs,
        lat_runs,
        use_total_ns=(output_mode != "none"),
    )
    summary["raw_rounds"] = {"throughput": tp_runs, "latency": lat_runs}
    return summary


def probe_duration_s(h: float, max_sim_s: float) -> float:
    return min(max_sim_s, min(0.2, max(0.02, 10_000.0 * h)))


def binary_search_scale(
    bench_exe: Path,
    work_dir: Path,
    build_model: Any,
    *,
    h: float,
    threads: str | int,
    max_chunk: int | None,
    affinity_mask: int | None,
    min_scale: int,
    step_granularity: int,
    metric: str,
    sim_time_s: float,
    rounds: int,
    max_unknowns: int = DEFAULT_MAX_UNKNOWNS,
    probe_timeout_s: float = DEFAULT_PROBE_TIMEOUT_S,
) -> dict[str, Any]:
    """Two-stage logarithmic bracket + binary search followed by full confirmation.

    ``metric`` is one of ``"rtf"`` (throughput ``compute_rtf <= 1.0``),
    ``"p99_9"`` (latency steady ``p99_9 <= h``), or ``"max"`` (latency steady
    ``max <= h``).
    """
    work_dir.mkdir(parents=True, exist_ok=True)
    h_ns = h * 1e9
    t_probe = probe_duration_s(h, sim_time_s)
    cache: dict[int, dict[str, Any] | None] = {}

    def eval_probe(scale: int) -> tuple[bool, dict[str, Any] | None]:
        if scale in cache:
            doc = cache[scale]
        else:
            model = build_model(scale, h, t_probe)
            path = work_dir / f"probe_{scale}.json"
            path.write_text(json.dumps(model), encoding="utf-8")
            validate_model_json(bench_exe, path)
            mode = "throughput" if metric == "rtf" else "latency"
            try:
                doc = run_bench_once(
                    bench_exe,
                    path,
                    threads=threads,
                    max_chunk=max_chunk,
                    mode=mode,
                    output_mode="none",
                    affinity_mask=affinity_mask,
                    timeout_s=probe_timeout_s,
                )
            except subprocess.TimeoutExpired:
                doc = None
            cache[scale] = doc
        if doc is None:
            return False, None
        if doc["unknowns"] > max_unknowns:
            return False, doc
        if metric == "rtf":
            val = doc.get("compute_rtf")
            return (val is not None and val <= 1.0), doc
        steady = doc.get("steady") or doc.get("all_steps")
        if not steady or not steady.get("compute_ns"):
            return False, doc
        key = "p99_9" if metric == "p99_9" else "max"
        return float(steady["compute_ns"][key]) <= h_ns, doc

    # Stage 1: Logarithmic bracket.
    scale = min_scale
    lo: int | None = None
    hi: int | None = None
    last_ok_doc: dict[str, Any] | None = None
    while True:
        ok, doc = eval_probe(scale)
        if ok:
            lo = scale
            last_ok_doc = doc
            if doc is not None and doc["unknowns"] * 2 > max_unknowns:
                break
            scale *= 2
        else:
            hi = scale
            break

    if lo is None:
        return {
            "metric": metric,
            "status": "not_met",
            "confirmed_passed": False,
            "limit_scale": 0,
            "limit_unknowns": 0,
            "confirmed": None,
            "note": f"even minimum scale {min_scale} exceeded deadline {h * 1e6:.0f} us",
        }

    # Binary refinement within [lo, hi].
    if hi is not None:
        while (hi - lo) > step_granularity and (hi - lo) / max(1, lo) > 0.05:
            mid = ((lo + hi) // 2 // step_granularity) * step_granularity
            if mid <= lo:
                mid = lo + step_granularity
            if mid >= hi:
                break
            ok, doc = eval_probe(mid)
            if ok:
                lo = mid
                last_ok_doc = doc
            else:
                hi = mid

    # Stage 2: Full-duration interleaved confirmation at lo (stepping down if needed).
    confirmed: dict[str, Any] | None = None
    last_attempt: dict[str, Any] | None = None
    candidate = lo
    for _ in range(3):
        model = build_model(candidate, h, sim_time_s)
        path = work_dir / f"confirm_{candidate}.json"
        path.write_text(json.dumps(model), encoding="utf-8")
        validate_model_json(bench_exe, path)
        summary = run_interleaved_pair(
            bench_exe,
            path,
            work_dir,
            threads=threads,
            max_chunk=max_chunk,
            output_mode="none",
            output_interval_steps=None,
            rounds=rounds,
            affinity_mask=affinity_mask,
        )
        last_attempt = summary
        if metric == "rtf":
            passed = summary["throughput_compute_rtf"] is not None and summary["throughput_compute_rtf"] <= 1.0
        elif metric == "p99_9":
            passed = summary["p99_9_ns"] is not None and summary["p99_9_ns"] <= h_ns
        else:
            passed = summary["steady_max_ns"] is not None and summary["steady_max_ns"] <= h_ns
        if passed:
            confirmed = summary
            break
        next_candidate = max(min_scale, ((int(candidate * 0.9)) // step_granularity) * step_granularity)
        if next_candidate == candidate:
            break
        candidate = next_candidate

    if confirmed is not None:
        return {
            "metric": metric,
            "status": "confirmed",
            "confirmed_passed": True,
            "limit_scale": candidate,
            "limit_unknowns": confirmed["unknowns"],
            "confirmed": confirmed,
        }
    return {
        "metric": metric,
        "status": "unconfirmed",
        "confirmed_passed": False,
        "limit_scale": None,
        "limit_unknowns": None,
        "provisional_scale": lo,
        "provisional_unknowns": last_ok_doc["unknowns"] if last_ok_doc else 0,
        "last_attempt_scale": candidate,
        "last_attempt": last_attempt,
        "confirmed": None,
        "note": (
            f"Stage-2 confirmation did not pass at full duration "
            f"(provisional={lo}, last_attempt={candidate})"
        ),
    }


# ---------------------------------------------------------------------------
# Environment metadata and Markdown table formatting
# ---------------------------------------------------------------------------


def collect_environment(
    bench_exe: Path,
    affinity_1t: int | None,
    affinity_mt: int | None,
    threads_mt: int,
    detected_version: str | None = None,
) -> dict[str, Any]:
    cli_exe = default_cli_exe()
    version = f"openkeito {detected_version}" if detected_version else None
    if version is None and cli_exe.is_file():
        done = subprocess.run([str(cli_exe), "--version"], capture_output=True, text=True, check=False)
        if done.returncode == 0:
            version = done.stdout.strip()
    return {
        "timestamp_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "platform": platform.platform(),
        "system": platform.system(),
        "release": platform.release(),
        "machine": platform.machine(),
        "processor": platform.processor(),
        "logical_processors": os.cpu_count(),
        "python_version": platform.python_version(),
        "openkeito_version": version,
        "bench_exe": bench_exe.name,
        "affinity_1t": hex(affinity_1t) if affinity_1t is not None else None,
        "affinity_mt": hex(affinity_mt) if affinity_mt is not None else None,
        "threads_mt": threads_mt,
        "pandapower_available": pandapower_available(),
    }


def _fmt_us(ns: float | None) -> str:
    if ns is None:
        return "—"
    return f"{ns / 1000.0:.2f}"


def _fmt_num(val: float | None, digits: int = 3) -> str:
    if val is None:
        return "—"
    return f"{val:.{digits}f}"


def render_markdown_tables(report: dict[str, Any]) -> str:
    env = report["environment"]
    lines = [
        "# Real-Time Performance Evaluation Results",
        "",
        f"- Timestamp (UTC): {env['timestamp_utc']}",
        f"- OS / Architecture: {env['platform']} ({env['machine']}, {env['logical_processors']} logical processors)",
        f"- OpenKeito version: {env.get('openkeito_version') or 'unknown'}",
        f"- Mode: {report['mode']}",
        "",
    ]

    if report.get("latency_cases"):
        lines.extend(
            [
                "## Per-step latency and throughput summary",
                "",
                "| Case | Family | Unknowns | h (us) | Threads | L_max | RTF (NoObs) | Mean (us) | Obs overhead (ns) | Median (us) | p99 (us) | p99.9 (us) | p99.99 (us) | Steady max (us) | All max (us) | Chunk max (us) | Chunk / (L*h) |",
                "|---|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
            ]
        )
        for case in report["latency_cases"]:
            s = case["summary"]
            lines.append(
                "| {label} | {family} | {unk} | {h:.0f} | {th} | {lmax} | {rtf} | {mean} | {ovh} | {med} | {p99} | {p999} | {p9999} | {smax} | {amax} | {cmax} | {crat} |".format(
                    label=case["label"],
                    family=case["family"],
                    unk=s["unknowns"],
                    h=s["time_step_s"] * 1e6,
                    th=s["threads_requested"] or s["threads_used"],
                    lmax=s["max_chunk_observed"] if s["max_chunk_observed"] is not None else "—",
                    rtf=_fmt_num(s["throughput_compute_rtf"], 3),
                    mean=_fmt_us(s["throughput_mean_step_ns"]),
                    ovh=_fmt_num(s["observer_overhead_ns"], 1),
                    med=_fmt_us(s["median_ns"]),
                    p99=_fmt_us(s["p99_ns"]),
                    p999=_fmt_us(s["p99_9_ns"]),
                    p9999=_fmt_us(s["p99_99_ns"]),
                    smax=_fmt_us(s["steady_max_ns"]),
                    amax=_fmt_us(s["all_max_ns"]),
                    cmax=_fmt_us(s["chunk_max_ns"]),
                    crat=_fmt_num(s["chunk_max_ratio_to_lh"], 3),
                )
            )
        lines.append("")

    if report.get("output_comparison"):
        lines.extend(
            [
                "## Output mode comparison (none vs binary OKBIN v1 vs CSV)",
                "",
                "| Case | Mode | Interval | Columns | RTF (wall/sim) | Mean (us) | p99 (us) | p99.9 (us) | Steady max (us) |",
                "|---|---|---:|---:|---:|---:|---:|---:|---:|",
            ]
        )
        for entry in report["output_comparison"]:
            s = entry["summary"]
            lines.append(
                "| {label} | {omode} | {iv} | {cols} | {rtf} | {mean} | {p99} | {p999} | {smax} |".format(
                    label=entry["label"],
                    omode=s["output_mode"],
                    iv=s["output_interval_steps"],
                    cols=s["columns"],
                    rtf=_fmt_num(s["throughput_rtf"], 3),
                    mean=_fmt_us(s["throughput_mean_step_ns"]),
                    p99=_fmt_us(s["p99_ns"]),
                    p999=_fmt_us(s["p99_9_ns"]),
                    smax=_fmt_us(s["steady_max_ns"]),
                )
            )
        lines.append("")

    if report.get("scale_limits"):
        lines.extend(
            [
                "## Scale limits across time steps",
                "",
                "| Family | Config | h (us) | Metric | Status | Max scale | Unknowns |",
                "|---|---|---:|---|---|---:|---:|",
            ]
        )
        for entry in report["scale_limits"]:
            status = entry.get("status")
            if status is None:
                status = "confirmed" if entry.get("confirmed") is not None else "not_met"
            if status == "unconfirmed":
                prov = entry.get("provisional_scale")
                status_text = (
                    f"unconfirmed (provisional {prov})" if prov is not None else "unconfirmed"
                )
            elif status == "not_met":
                status_text = "not met"
            else:
                status_text = status
            scale_text = "—" if entry.get("limit_scale") is None else str(entry["limit_scale"])
            unk_text = "—" if entry.get("limit_unknowns") is None else str(entry["limit_unknowns"])
            lines.append(
                "| {family} | {config} | {h:.0f} | {metric} | {status} | {scale} | {unk} |".format(
                    family=entry["family"],
                    config=entry["config"],
                    h=entry["time_step_us"],
                    metric=entry["metric"],
                    status=status_text,
                    scale=scale_text,
                    unk=unk_text,
                )
            )
        lines.append("")

    return "\n".join(lines)


# ---------------------------------------------------------------------------
# Smoke and full evaluation workflows
# ---------------------------------------------------------------------------


def run_smoke(
    bench_exe: Path,
    work_dir: Path,
    affinity_1t: int | None,
    affinity_mt: int | None,
    threads_mt: int,
) -> dict[str, Any]:
    """Fast end-to-end verification of all 6 model families, output modes, and chunking."""
    work_dir.mkdir(parents=True, exist_ok=True)
    h = 10e-6
    end_s = 0.01  # 1,000 steps per model for quick verification
    mt = max(2, min(threads_mt, os.cpu_count() or 2))

    smoke_specs: list[tuple[str, str, dict[str, Any], str | int, int | None, int | None]] = [
        ("pi_ring_10_1t", "pi_ring", generate_pi_ring(10, h, end_s), 1, None, affinity_1t),
        (
            "artificial_line_ring_12_mt",
            "pi_ring",
            generate_artificial_line_ring(12, h, end_s, splits=4),
            mt,
            None,
            affinity_mt,
        ),
        (
            "bergeron_ring_10_mt",
            "bergeron_fd",
            generate_bergeron_ring(10, h, end_s, partitioning="every_line"),
            mt,
            None,
            affinity_mt,
        ),
        (
            "fd_line_ring_4_mt",
            "bergeron_fd",
            generate_fd_line_ring(4, h, end_s, partitioning="every_line"),
            mt,
            None,
            affinity_mt,
        ),
        (
            "pd_line_ref_1_1t",
            "bergeron_fd",
            generate_pd_line_ref(1, h, end_s),
            1,
            None,
            affinity_1t,
        ),
        (
            "sync_machine_2_1t",
            "sync_machine",
            generate_sync_machine_areas(2, h, end_s, line_type="pi_line", partitioning="off"),
            1,
            None,
            affinity_1t,
        ),
        (
            "sync_machine_2_mt",
            "sync_machine",
            generate_sync_machine_areas(2, h, end_s, line_type="bergeron_line", partitioning="every_line"),
            mt,
            None,
            affinity_mt,
        ),
        (
            "gfl_2_shared_1t",
            "gfl_converter",
            generate_gfl_system(2, h, end_s, divided=False),
            1,
            None,
            affinity_1t,
        ),
        (
            "gfl_2_divided_mt",
            "gfl_converter",
            generate_gfl_system(2, h, end_s, divided=True, partitioning="every_line"),
            mt,
            None,
            affinity_mt,
        ),
        (
            "buck_interp_1t",
            "switching_converter",
            generate_buck(h, end_s, switching="interpolated"),
            1,
            None,
            affinity_1t,
        ),
        (
            "pwm_4_mt_L1",
            "switching_converter",
            generate_pwm_inverters(4, h, end_s, switching="interpolated"),
            mt,
            1,
            affinity_mt,
        ),
        (
            "pwm_4_mt_Lchunk",
            "switching_converter",
            generate_pwm_inverters(4, h, end_s, switching="interpolated"),
            mt,
            None,
            affinity_mt,
        ),
        (
            "gfm_lc_2_shared_1t",
            "gfm_converter",
            generate_gfm_system(2, h, end_s, lc_filter=True, divided=False),
            1,
            None,
            affinity_1t,
        ),
        (
            "gfm_vsm_2_divided_mt",
            "gfm_converter",
            generate_gfm_system(2, h, end_s, lc_filter=False, divided=True, partitioning="every_line"),
            mt,
            None,
            affinity_mt,
        ),
    ]

    if pandapower_available():
        ieee9 = generate_ieee_benchmark("ieee9", h, end_s)
        if ieee9 is not None:
            smoke_specs.append(("ieee9_1t", "sync_machine", ieee9, 1, None, affinity_1t))

    latency_cases: list[dict[str, Any]] = []
    for label, family, model, th, max_chunk, mask in smoke_specs:
        model_path = work_dir / f"{label}.json"
        model_path.write_text(json.dumps(model), encoding="utf-8")
        validate_model_json(bench_exe, model_path)
        summary = run_interleaved_pair(
            bench_exe,
            model_path,
            work_dir,
            threads=th,
            max_chunk=max_chunk,
            output_mode="none",
            output_interval_steps=None,
            rounds=1,
            affinity_mask=mask,
        )
        latency_cases.append({"label": label, "family": family, "summary": summary})

    # Verify L = 1 vs L >= 2 chunking contract in smoke run.
    by_label = {c["label"]: c["summary"] for c in latency_cases}
    if by_label["pwm_4_mt_L1"]["max_chunk_observed"] != 1:
        raise RuntimeError(
            f"expected max_chunk_observed == 1 for pwm_4_mt_L1, got {by_label['pwm_4_mt_L1']['max_chunk_observed']}"
        )
    if (by_label["pwm_4_mt_Lchunk"]["max_chunk_observed"] or 0) < 2:
        raise RuntimeError(
            f"expected max_chunk_observed >= 2 for pwm_4_mt_Lchunk, got {by_label['pwm_4_mt_Lchunk']['max_chunk_observed']}"
        )

    # Output mode comparison (O0-O4) on pi_ring_10_1t.
    out_model = work_dir / "pi_ring_10_1t.json"
    output_comparison: list[dict[str, Any]] = []
    for tag, omode, iv in (
        ("O0_none_1", "none", 1),
        ("O1_binary_1", "binary", 1),
        ("O2_binary_10", "binary", 10),
        ("O3_csv_1", "csv", 1),
        ("O4_csv_10", "csv", 10),
    ):
        summary = run_interleaved_pair(
            bench_exe,
            out_model,
            work_dir,
            threads=1,
            max_chunk=None,
            output_mode=omode,
            output_interval_steps=iv,
            rounds=1,
            affinity_mask=affinity_1t,
        )
        output_comparison.append({"label": f"pi_ring_10_{tag}", "summary": summary})

    return {
        "mode": "smoke",
        "latency_cases": latency_cases,
        "output_comparison": output_comparison,
        "scale_limits": [],
    }


def run_full_matrix(
    bench_exe: Path,
    work_dir: Path,
    *,
    families: tuple[str, ...],
    time_steps_us: tuple[int, ...],
    sim_time_s: float,
    rounds: int,
    affinity_1t: int | None,
    affinity_mt: int | None,
    threads_mt: int,
    skip_search: bool,
    skip_output_cmp: bool,
) -> dict[str, Any]:
    """Run the full 6-family x 5-time-step evaluation matrix."""
    work_dir.mkdir(parents=True, exist_ok=True)
    mt = max(2, min(threads_mt, os.cpu_count() or 2))
    scale_limits: list[dict[str, Any]] = []
    latency_cases: list[dict[str, Any]] = []
    output_comparison: list[dict[str, Any]] = []

    def record_discrete(
        label: str,
        family: str,
        model: dict[str, Any],
        threads: str | int,
        max_chunk: int | None,
        mask: int | None,
    ) -> Path:
        path = work_dir / f"{label}.json"
        path.write_text(json.dumps(model), encoding="utf-8")
        validate_model_json(bench_exe, path)
        summary = run_interleaved_pair(
            bench_exe,
            path,
            work_dir,
            threads=threads,
            max_chunk=max_chunk,
            output_mode="none",
            output_interval_steps=None,
            rounds=rounds,
            affinity_mask=mask,
        )
        latency_cases.append({"label": label, "family": family, "summary": summary})
        return path

    def search_family(
        family: str,
        config: str,
        build_fn: Any,
        h_us: int,
        threads: str | int,
        max_chunk: int | None,
        mask: int | None,
        min_scale: int,
        step_gran: int,
    ) -> None:
        if skip_search:
            return
        h = h_us * 1e-6
        metrics = ("rtf",) if (max_chunk is None and threads != 1) else ("rtf", "p99_9", "max")
        for metric in metrics:
            res = binary_search_scale(
                bench_exe,
                work_dir / f"search_{family}_{config}_{h_us}us_{metric}",
                build_fn,
                h=h,
                threads=threads,
                max_chunk=max_chunk,
                affinity_mask=mask,
                min_scale=min_scale,
                step_granularity=step_gran,
                metric=metric,
                sim_time_s=sim_time_s,
                rounds=rounds,
            )
            scale_limits.append(
                {
                    "family": family,
                    "config": config,
                    "time_step_us": h_us,
                    **res,
                }
            )

    for h_us in time_steps_us:
        h = h_us * 1e-6
        if "pi_ring" in families:
            search_family(
                "pi_ring",
                "1T",
                lambda n, hh, end: generate_pi_ring(n, hh, end),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=10,
                step_gran=5,
            )
            search_family(
                "pi_ring",
                f"artificial_line_{mt}T",
                lambda n, hh, end: generate_artificial_line_ring(n, hh, end, splits=mt),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=20,
                step_gran=10,
            )
        if "bergeron_fd" in families:
            search_family(
                "bergeron_fd",
                "bergeron_auto_1T",
                lambda n, hh, end: generate_bergeron_ring(n, hh, end, partitioning="auto"),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=10,
                step_gran=5,
            )
            search_family(
                "bergeron_fd",
                f"bergeron_auto_{mt}T_L1",
                lambda n, hh, end: generate_bergeron_ring(n, hh, end, partitioning="auto"),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=10,
                step_gran=5,
            )
            search_family(
                "bergeron_fd",
                f"bergeron_auto_{mt}T_Lchunk",
                lambda n, hh, end: generate_bergeron_ring(n, hh, end, partitioning="auto"),
                h_us,
                mt,
                None,
                affinity_mt,
                min_scale=10,
                step_gran=5,
            )
            search_family(
                "bergeron_fd",
                "fd_line_1T",
                lambda n, hh, end: generate_fd_line_ring(n, hh, end, partitioning="off"),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=2,
                step_gran=1,
            )
            search_family(
                "bergeron_fd",
                f"fd_line_{mt}T",
                lambda n, hh, end: generate_fd_line_ring(n, hh, end, partitioning="every_line"),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=2,
                step_gran=1,
            )
            record_discrete(
                f"pd_line_1_{h_us}us_1T",
                "bergeron_fd",
                generate_pd_line_ref(1, h, sim_time_s),
                1,
                None,
                affinity_1t,
            )
        if "sync_machine" in families:
            search_family(
                "sync_machine",
                "pi_1T",
                lambda n, hh, end: generate_sync_machine_areas(
                    n, hh, end, line_type="pi_line", partitioning="off"
                ),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=1,
                step_gran=1,
            )
            search_family(
                "sync_machine",
                f"bergeron_{mt}T_L1",
                lambda n, hh, end: generate_sync_machine_areas(
                    n, hh, end, line_type="bergeron_line", partitioning="every_line"
                ),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=2,
                step_gran=1,
            )
            if pandapower_available():
                for ieee_case in ("ieee9", "ieee39", "ieee118"):
                    m = generate_ieee_benchmark(ieee_case, h, sim_time_s)
                    if m is not None:
                        record_discrete(f"{ieee_case}_{h_us}us_1T", "sync_machine", m, 1, None, affinity_1t)
        if "gfl_converter" in families:
            search_family(
                "gfl_converter",
                "shared_1T",
                lambda n, hh, end: generate_gfl_system(n, hh, end, divided=False),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=1,
                step_gran=1,
            )
            search_family(
                "gfl_converter",
                f"divided_{mt}T_L1",
                lambda n, hh, end: generate_gfl_system(n, hh, end, divided=True),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=2,
                step_gran=1,
            )
        if "switching_converter" in families:
            for sw in ("grid", "interpolated"):
                record_discrete(
                    f"buck_{sw}_{h_us}us_1T",
                    "switching_converter",
                    generate_buck(h, sim_time_s, switching=sw),
                    1,
                    None,
                    affinity_1t,
                )
                for k_inv in (1, 2, 4, 8, 16, 32):
                    m = generate_pwm_inverters(k_inv, h, sim_time_s, switching=sw)
                    record_discrete(
                        f"pwm_{k_inv}_{sw}_{h_us}us_1T",
                        "switching_converter",
                        m,
                        1,
                        None,
                        affinity_1t,
                    )
                    if k_inv >= 2:
                        record_discrete(
                            f"pwm_{k_inv}_{sw}_{h_us}us_{mt}T_L1",
                            "switching_converter",
                            m,
                            mt,
                            1,
                            affinity_mt,
                        )
                        record_discrete(
                            f"pwm_{k_inv}_{sw}_{h_us}us_{mt}T_Lchunk",
                            "switching_converter",
                            m,
                            mt,
                            None,
                            affinity_mt,
                        )
        if "gfm_converter" in families:
            search_family(
                "gfm_converter",
                "lc_shared_1T",
                lambda n, hh, end: generate_gfm_system(n, hh, end, lc_filter=True, divided=False),
                h_us,
                1,
                None,
                affinity_1t,
                min_scale=1,
                step_gran=1,
            )
            search_family(
                "gfm_converter",
                f"lc_divided_{mt}T_L1",
                lambda n, hh, end: generate_gfm_system(n, hh, end, lc_filter=True, divided=True),
                h_us,
                mt,
                1,
                affinity_mt,
                min_scale=2,
                step_gran=1,
            )

    if not skip_output_cmp:
        for h_us, label, model in (
            (10, "pi_ring_100_10us", generate_pi_ring(100, 10e-6, sim_time_s)),
            (50, "pi_ring_100_50us", generate_pi_ring(100, 50e-6, sim_time_s)),
            (1, "buck_1us", generate_buck(1e-6, sim_time_s, switching="grid")),
        ):
            if h_us not in time_steps_us:
                continue
            path = work_dir / f"outcmp_{label}.json"
            path.write_text(json.dumps(model), encoding="utf-8")
            validate_model_json(bench_exe, path)
            for tag, omode, iv in (
                ("O0", "none", 1),
                ("O1", "binary", 1),
                ("O2", "binary", 10),
                ("O3", "csv", 1),
                ("O4", "csv", 10),
            ):
                summary = run_interleaved_pair(
                    bench_exe,
                    path,
                    work_dir,
                    threads=1,
                    max_chunk=None,
                    output_mode=omode,
                    output_interval_steps=iv,
                    rounds=rounds,
                    affinity_mask=affinity_1t,
                )
                output_comparison.append({"label": f"{label}_{tag}", "summary": summary})

    return {
        "mode": "full",
        "latency_cases": latency_cases,
        "output_comparison": output_comparison,
        "scale_limits": scale_limits,
    }


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "--bench-exe",
        default=None,
        help="Path to the realtime_bench binary (default: target/release/examples/realtime_bench)",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=Path("realtime-eval-out"),
        help="Directory where results.json and tables.md are written",
    )
    parser.add_argument(
        "--smoke",
        action="store_true",
        help="Run a short end-to-end verification across all 6 model families and output modes",
    )
    parser.add_argument(
        "--families",
        default=",".join(FAMILIES),
        help=f"Comma-separated model families (default: {','.join(FAMILIES)})",
    )
    parser.add_argument(
        "--time-steps-us",
        default=",".join(str(x) for x in TIME_STEPS_US),
        help="Comma-separated time steps in microseconds (default: 1,5,10,20,50)",
    )
    parser.add_argument(
        "--sim-time-s",
        type=float,
        default=1.0,
        help="Simulated duration for Stage-2 full measurements in seconds (default: 1.0)",
    )
    parser.add_argument(
        "--rounds",
        type=int,
        default=3,
        help="Interleaved measurement rounds per configuration (default: 3)",
    )
    parser.add_argument(
        "--threads-mt",
        type=int,
        default=8,
        help="Multi-thread worker count (default: 8)",
    )
    parser.add_argument(
        "--affinity-1t",
        default=None,
        help="Hexadecimal CPU affinity mask for 1-thread runs (e.g. 0x400)",
    )
    parser.add_argument(
        "--affinity-mt",
        default=None,
        help="Hexadecimal CPU affinity mask for multi-thread runs (e.g. 0xC03C03)",
    )
    parser.add_argument(
        "--skip-search",
        action="store_true",
        help="Skip Stage-1/2 binary search in full mode (run discrete models only)",
    )
    parser.add_argument(
        "--skip-output-comparison",
        action="store_true",
        help="Skip O0-O4 output mode comparison in full mode",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if args.rounds < 1:
        parser.error("--rounds must be >= 1")
    if args.sim_time_s <= 0.0:
        parser.error("--sim-time-s must be > 0")
    if args.threads_mt < 1:
        parser.error("--threads-mt must be >= 1")

    selected_families = tuple(f.strip() for f in args.families.split(",") if f.strip())
    unknown = [f for f in selected_families if f not in FAMILIES]
    if unknown:
        parser.error(f"unknown model family: {', '.join(unknown)}")

    selected_steps = tuple(int(x.strip()) for x in args.time_steps_us.split(",") if x.strip())
    if not selected_steps or any(x <= 0 for x in selected_steps):
        parser.error("--time-steps-us must contain positive integers")

    affinity_1t = parse_affinity_mask(args.affinity_1t)
    affinity_mt = parse_affinity_mask(args.affinity_mt)
    bench_exe = find_exe(args.bench_exe, default_bench_exe())

    args.out.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()

    with tempfile.TemporaryDirectory(prefix="openkeito-rt-eval-") as tmp:
        work_dir = Path(tmp)
        if args.smoke:
            payload = run_smoke(
                bench_exe,
                work_dir,
                affinity_1t=affinity_1t,
                affinity_mt=affinity_mt,
                threads_mt=args.threads_mt,
            )
        else:
            payload = run_full_matrix(
                bench_exe,
                work_dir,
                families=selected_families,
                time_steps_us=selected_steps,
                sim_time_s=args.sim_time_s,
                rounds=args.rounds,
                affinity_1t=affinity_1t,
                affinity_mt=affinity_mt,
                threads_mt=args.threads_mt,
                skip_search=args.skip_search,
                skip_output_cmp=args.skip_output_comparison,
            )

    elapsed_s = time.perf_counter() - started
    detected_version = None
    for bucket in ("latency_cases", "output_comparison"):
        for item in payload.get(bucket, []):
            v = item.get("summary", {}).get("openkeito_version")
            if v:
                detected_version = v
                break
        if detected_version:
            break
    report = {
        "environment": collect_environment(
            bench_exe,
            affinity_1t=affinity_1t,
            affinity_mt=affinity_mt,
            threads_mt=args.threads_mt,
            detected_version=detected_version,
        ),
        "elapsed_wall_s": elapsed_s,
        **payload,
    }
    (args.out / "results.json").write_text(
        json.dumps(report, indent=2) + "\n", encoding="utf-8"
    )
    tables = render_markdown_tables(report)
    (args.out / "tables.md").write_text(tables, encoding="utf-8")
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    print(tables)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
