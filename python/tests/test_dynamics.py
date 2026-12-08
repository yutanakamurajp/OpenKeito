"""The governors, excitation systems and stabilizer of ``openkeito.dynamics``.

Three kinds of comparison:

- in a run with a machine: without a disturbance the run stays in its steady
  state (no W220), on a source that holds the angle and alone with a load;
  alone with a load, the frequency after a load step (the droop, the AGC);
- the blocks alone, with the measurements of the machine replaced by given
  signals, against the closed form of their transfer functions, or, for the
  nonlinear AC1C, against an integration of its equations written here;
- a machine at no load with an excitation system, against the linear
  equations of its d axis and the regulator.

A ``step`` block changes between two grid points; to the trapezoidal rule of
the blocks this is a ramp over that time step, which to second order is a step
in the middle of it.
"""

from __future__ import annotations

import copy
import math

import numpy as np
import pytest

import openkeito
from openkeito import dynamics

F0 = 60.0
RATING_MVA, RATED_KV = 555.0, 24.0
#: The 555 MVA generator of Kundur's examples 3.1, 3.2 and 4.1.
MACHINE = {
    "type": "synchronous_machine", "name": "G1", "bus": "b1", "rated_power_mva": RATING_MVA,
    "rated_voltage_kv": RATED_KV, "frequency_hz": F0, "xd_pu": 1.81, "xq_pu": 1.76, "xd_transient_pu": 0.30,
    "xq_transient_pu": 0.65, "xd_subtransient_pu": 0.23, "xq_subtransient_pu": 0.25, "xl_pu": 0.15, "ra_pu": 0.003,
    "td0_transient_s": 8.0, "td0_subtransient_s": 0.03, "tq0_transient_s": 1.0, "tq0_subtransient_s": 0.07,
    "inertia_h_s": 3.5,
}
P0_MW, Q0_MVAR = 400.0, 100.0

GOVERNORS = {
    "tgov1": (dynamics.tgov1, dict(r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0)),
    "tgov1_dt": (dynamics.tgov1, dict(r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0, dt=2.0)),
    "ieeeg1": (dynamics.ieeeg1, dict(k=25.0, t1=0.2, t2=0.05, t3=0.1, uo=0.3, uc=-0.5, pmax=1.1, pmin=0.0, t4=0.3,
                                     k1=0.3, t5=5.0, k3=0.4, t6=0.5, k5=0.3)),
    "steam_nonreheat": (dynamics.steam_nonreheat, dict(r=0.04, tg=0.2, tch=0.3, pmax=1.1)),
    "hydro": (dynamics.hydro, dict(rp=0.04, rt=0.4, tr=6.0, tg=0.2, tp=0.04, velop=0.16, velcl=-0.16, pmax=1.0,
                                   pmin=0.01, tw=1.2, at=1.15, qnl=0.08)),
}
#: Change of the speed per change of the power in the steady state.
DROOP = {"tgov1": 0.05, "tgov1_dt": 0.05 / (1 + 0.05 * 2.0), "ieeeg1": 1 / 25.0, "steam_nonreheat": 0.04,
         "hydro": 0.04 / 1.15}

SEXS = dict(k=100.0, ta=1.0, tb=10.0, te=0.05, emin=-4.0, emax=5.0)
ST1A = dict(ka=210.0, ta=0.02, vrmax=6.43, vrmin=-6.0, kc=0.038, tc=1.0, tb=5.0, klr=4.54, ilr=4.4)
AC1C = dict(ka=400.0, ta=0.02, vamax=14.5, vamin=-14.5, vrmax=6.03, vrmin=-5.43, te=0.8, ke=1.0, kd=0.38, kc=0.2,
            kf=0.03, tf=1.0, e1=4.18, se1=0.10, e2=3.14, se2=0.03, vfemax=8.0)
PSS1A = dict(ks=9.5, t5=1.4, t1=0.154, t2=0.033, t6=0.01, vstmax=0.05, vstmin=-0.05)
EXCITERS = {
    "sexs": (dynamics.sexs, SEXS),
    "sexs_tr": (dynamics.sexs, dict(SEXS, tr=0.02)),
    "st1a": (dynamics.st1a, ST1A),
    "st1a_current_limit": (dynamics.st1a, dict(ST1A, ilr=1.5)),
    "st1a_rate_feedback": (dynamics.st1a, dict(ST1A, tc=0.0, tb=0.0, kf=0.01, tf=1.0, vimax=0.2, vimin=-0.2,
                                               vamax=7.0, vamin=-7.0)),
    "ac1c": (dynamics.ac1c, AC1C),
}


def island(end_time_s: float, groups, *, step_mw: float = 0.0, step_time_s: float = 0.5,
           time_step_s: float = 1e-4) -> dict:
    """The machine alone on a load of constant power that takes ``step_mw`` more from the step on."""
    model = {
        "format": "openkeito-model", "version": "0.17",
        "simulation": {"time_step_s": time_step_s, "end_time_s": end_time_s, "initialization": "steady_state",
                       "output_interval_steps": 10},
        "components": [
            dict(MACHINE, operating_point={"active_power_mw": P0_MW, "reactive_power_mvar": Q0_MVAR}),
            {"type": "voltage_dependent_load", "name": "LOAD", "bus": "b1", "rated_voltage_kv": RATED_KV,
             "rated_frequency_hz": F0, "active_power_mw": "p_load", "reactive_power_mvar": Q0_MVAR,
             "voltage_dependence": {"type": "exponential"},
             "operating_point": {"active_power_mw": P0_MW, "reactive_power_mvar": Q0_MVAR}},
        ],
        "controls": [{"type": "step", "name": "p_load", "time_s": step_time_s, "before": P0_MW,
                      "after": P0_MW + step_mw}],
    }
    dynamics.add_controls(model, "G1", *groups)
    return model


def on_a_grid(end_time_s: float, groups) -> dict:
    """The machine at its operating point behind 0.02 + j0.3 pu on an ideal source, which holds its angle."""
    z = complex(0.02, 0.3) * RATED_KV**2 / RATING_MVA
    current = complex(P0_MW, -Q0_MVAR) / RATED_KV  # kA times sqrt(3), at the terminal voltage of angle 0
    e = RATED_KV - z * current
    inductance = z.imag / (2 * math.pi * F0)
    model = {
        "format": "openkeito-model", "version": "0.17",
        "simulation": {"time_step_s": 1e-4, "end_time_s": end_time_s, "initialization": "steady_state",
                       "output_interval_steps": 10},
        "components": [
            dict(MACHINE, operating_point={"active_power_mw": P0_MW, "reactive_power_mvar": Q0_MVAR}),
            {"type": "three_phase_source", "name": "GRID", "bus": "b1", "line_voltage_rms_v": 1e3 * abs(e),
             "frequency_hz": F0, "angle_deg": math.degrees(math.atan2(e.imag, e.real)),
             "impedance": {"type": "sequence", "r1_ohm": z.real, "l1_h": inductance, "r0_ohm": z.real,
                           "l0_h": inductance}},
        ],
    }
    dynamics.add_controls(model, "G1", *groups)
    return model


def codes(result) -> list[str]:
    return [w["code"] for w in result.summary["warnings"]]


def signals(model: dict, *names: str) -> dict:
    model["outputs"] = [{"type": "signal", "signal": n} for n in names]
    return model


# In a run -------------------------------------------------------------------------


#: Signals and how far they may move from their values at t = 0, relative to them.
LIMITS = {"G1_speed": 1e-5, "G1_vt": 1e-5, "G1_efd": 1e-3, "G1_tm": 1e-4}


def largest_moves(model: dict) -> dict[str, float]:
    r = openkeito.run(signals(model, *LIMITS))
    assert r.status == "completed" and "W220" not in codes(r)
    moved = {n: float(np.max(np.abs(r[f"S({n})"] / r[f"S({n})"][0] - 1.0))) for n in LIMITS}
    print({n: f"{v:.1e}" for n, v in moved.items()})
    return moved


def check_steady(model: dict) -> None:
    moved = largest_moves(model)
    assert {n: v for n, v in moved.items() if not v < LIMITS[n]} == {}


#: The 17 sets of controls: the governors with SEXS, the excitation systems with TGOV1, without and with PSS1A.
CONTROLS = {name: [make("G1", **constants), dynamics.sexs("G1", **SEXS)]
            for name, (make, constants) in GOVERNORS.items()}
for name, (make, constants) in EXCITERS.items():
    governor = dynamics.tgov1("G1", **GOVERNORS["tgov1"][1])
    CONTROLS[f"tgov1-{name}"] = [governor, make("G1", **constants)]
    CONTROLS[f"tgov1-{name}-pss1a"] = [governor, make("G1", stabilizer=True, **constants),
                                       dynamics.pss1a("G1", **PSS1A)]


@pytest.mark.parametrize("controls", CONTROLS)
def test_the_controls_hold_the_steady_state_on_a_source(controls):
    check_steady(on_a_grid(3.0, CONTROLS[controls]))


@pytest.mark.parametrize("controls", CONTROLS)
def test_the_controls_hold_the_steady_state_of_an_island(controls):
    """Alone with its load nothing holds the angle of the machine. Under the trapezoidal rule the error of the speed
    at 100 us is so small (2.2e-7) that its sum in the angle stays below W220 over 3 s."""
    model = island(3.0, CONTROLS[controls])
    model["simulation"]["method"] = "trapezoidal"
    check_steady(model)


def test_the_steady_state_shows_a_reference_that_is_off():
    """A Pref off by 1e-3 moves the waveforms by less than the 1e-3 of W220; the limits of the tests above see it."""
    blocks = [dict(b, value=1e-3) if b["name"] == "G1_pref_change" else b for b in CONTROLS["tgov1"][0]]
    moved = largest_moves(on_a_grid(3.0, [blocks, CONTROLS["tgov1"][1]]))
    assert moved["G1_speed"] > 1.2 * LIMITS["G1_speed"] and moved["G1_vt"] > 4 * LIMITS["G1_vt"]


def test_the_error_of_2s_dirk_in_an_island():
    """Under 2S-DIRK the speed of an island is off by 9e-6 at 100 us and by a quarter of it per halving, the error of
    the method. The angle adds it up and passes the 1e-3 of W220 within 3 s; at 25 us it stays below."""
    groups = [dynamics.tgov1("G1", **GOVERNORS["tgov1"][1]), dynamics.sexs("G1", **SEXS)]
    speed = []
    for h in (1e-4, 5e-5):
        r = openkeito.run(signals(island(3.0, groups, time_step_s=h), "G1_speed"))
        assert "W220" in codes(r)
        speed.append(np.max(np.abs(r["S(G1_speed)"] - 1.0)))
    assert speed[0] < 2e-5 and speed[0] / speed[1] == pytest.approx(4.0, abs=0.4)
    check_steady(island(3.0, groups, time_step_s=2.5e-5))


@pytest.mark.parametrize("governor", GOVERNORS)
def test_the_frequency_after_a_load_step_is_that_of_the_droop(governor):
    """df = R dP f0: +27.75 MW (5 % of the rating), the last second of the run."""
    make, constants = GOVERNORS[governor]
    end = 150.0 if governor == "hydro" else 60.0
    model = island(end, [make("G1", **constants), dynamics.sexs("G1", **SEXS)], step_mw=0.05 * RATING_MVA,
                   time_step_s=2e-4)
    r = openkeito.run(signals(model, "G1_speed", "G1_pm"))
    last = r.time > end - 1.0
    speed, pm = r["S(G1_speed)"], r["S(G1_pm)"]
    df = F0 * (1.0 - np.mean(speed[last]))
    by_load = F0 * DROOP[governor] * 0.05
    by_turbine = F0 * DROOP[governor] * (np.mean(pm[last]) - pm[0])
    print(f"{governor}: {df:.6f} Hz, R dP f0 = {by_load:.6f} Hz (load), {by_turbine:.6f} Hz (turbine)")
    assert df == pytest.approx(by_turbine, rel=2e-3)
    # The stator losses change a little with the step.
    assert df == pytest.approx(by_load, rel=1e-2)
    assert np.ptp(speed[last]) < 1e-6


@pytest.mark.parametrize("governor, gain_per_s, end", [
    ("tgov1", 1.0, 150.0), ("ieeeg1", 1.0, 150.0), ("steam_nonreheat", 5.0, 40.0), ("hydro", 2.0, 150.0)])
def test_the_agc_brings_the_frequency_back(governor, gain_per_s, end):
    """After a load step of 2 % the integral holds the change of the power, for the hydro turbine that of the gate."""
    make, constants = GOVERNORS[governor]
    model = island(end, [make("G1", agc_gain_per_s=gain_per_s, **constants), dynamics.sexs("G1", **SEXS)],
                   step_mw=0.02 * RATING_MVA, time_step_s=2e-4)
    moving = "G1_gate" if governor == "hydro" else "G1_pm"
    r = openkeito.run(signals(model, *dict.fromkeys(["G1_speed", "G1_agc", "G1_pm", moving])))
    speed, agc = r["S(G1_speed)"], r["S(G1_agc)"][-1]
    print(f"{governor}: lowest {F0 * (speed.min() - 1):.3f} Hz, last {F0 * (speed[-1] - 1):.1e} Hz, AGC {agc:.6f}, "
          f"{moving} {r[f'S({moving})'][-1] - r[f'S({moving})'][0]:+.6f}")
    assert speed.min() < 0.9992
    assert abs(speed[-1] - 1.0) < 1e-5
    assert agc == pytest.approx(r[f"S({moving})"][-1] - r[f"S({moving})"][0], rel=1e-2)
    # The stator losses change a little with the step.
    assert r["S(G1_pm)"][-1] - r["S(G1_pm)"][0] == pytest.approx(0.02, rel=5e-2)


# The blocks alone -----------------------------------------------------------------


def blocks_alone(blocks, given: dict[str, dict | float], outputs, end_time_s: float, h: float):
    """Runs the blocks with the measurements replaced by ``given``: a number or a block without its name."""
    controls = []
    for b in copy.deepcopy(blocks):
        if b["name"] in given:
            value = given[b["name"]]
            b = {"name": b["name"], **(value if isinstance(value, dict) else {"type": "constant", "value": value})}
        assert b["type"] != "measurement", b
        controls.append(b)
    r = openkeito.run({
        "format": "openkeito-model", "version": "0.17",
        "simulation": {"time_step_s": h, "end_time_s": end_time_s},
        "components": [
            {"type": "voltage_source", "name": "E", "nodes": ["n", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "R", "nodes": ["n", "gnd"], "resistance_ohm": 1.0}],
        "controls": controls, "outputs": [{"type": "signal", "signal": s} for s in outputs]})
    return r.time, [r[f"S({s})"] for s in outputs]


def poly(*factors) -> np.ndarray:
    """The product of polynomials, highest power first."""
    p = np.array([1.0])
    for f in factors:
        p = np.polymul(p, np.atleast_1d(f))
    return p


def step_response(numerator, denominator, t: np.ndarray) -> np.ndarray:
    """The response to a unit step at t = 0 of a transfer function with distinct poles (Heaviside's expansion)."""
    num, den = np.atleast_1d(numerator), np.atleast_1d(denominator)
    poles = np.roots(den)
    slope = np.polyder(den)
    y = np.full(t.shape, num[-1] / den[-1], dtype=complex)
    for p in poles:
        y += np.polyval(num, p) / (p * np.polyval(slope, p)) * np.exp(p * t)
    return np.where(t >= 0.0, y.real, 0.0)


H = 1e-4
T_STEP = 0.01


def check_step(blocks, given, output, initial, size, numerator, denominator, end_time_s=5.0, tolerance=2e-5):
    """The output against initial + size * the step response, relative to the largest change."""
    t, (y,) = blocks_alone(blocks, given, [output], end_time_s, H)
    exact = size * step_response(numerator, denominator, t - (T_STEP - 0.5 * H))
    # The grid point of the step itself is the end of the ramp.
    far = np.abs(t - T_STEP) > 0.6 * H
    worst = np.max(np.abs(y - initial - exact)[far]) / np.max(np.abs(exact))
    print(f"{output}: {worst:.2e} of the largest change")
    assert np.max(np.abs(exact)) > 0.0 and worst < tolerance


def step(before: float, after: float) -> dict:
    return {"type": "step", "time_s": T_STEP, "before": before, "after": after}


def change(blocks, name: str, after: float) -> list[dict]:
    """The blocks with the constant ``name`` replaced by a step from 0 to ``after``."""
    assert any(b["name"] == name and b["type"] == "constant" for b in blocks)
    return [{"name": name, **step(0.0, after)} if b["name"] == name else b for b in blocks]


DW = -0.002


@pytest.mark.parametrize("governor", [*GOVERNORS, "ieeeg1_shares"])
def test_the_unit_of_the_change_of_pref(governor):
    """At the rated speed +0.01 moves the power by 0.01, for the hydro turbine the gate, whatever the droop."""
    if governor == "ieeeg1_shares":
        # Shares that add up to 0.8: the valve moves by 0.01 / 0.8.
        make, constants = dynamics.ieeeg1, dict(GOVERNORS["ieeeg1"][1], k3=0.2)
    else:
        make, constants = GOVERNORS[governor]
    blocks = change(make("G", **constants), "G_pref_change", 0.01)
    # The gate follows with TR (RP + RT) / RP = 66 s.
    moving, end = ("G_gate", 800.0) if governor == "hydro" else ("G_pm", 100.0)
    _, (y,) = blocks_alone(blocks, {"G_speed": 1.0, "G_tm0": 0.7}, [moving], end, 2e-3)
    assert y[-1] - y[0] == pytest.approx(0.01, rel=1e-4)


def test_tgov1_is_its_transfer_function():
    blocks = dynamics.tgov1("G", r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0, dt=0.5)
    # Pm = -(1 / R) (1 + s T2) / ((1 + s T1) (1 + s T3)) dw - DT dw.
    den = poly([0.5, 1], [7.0, 1])
    num = np.polyadd(-20.0 * poly([2.1, 1]), -0.5 * den)
    check_step(blocks, {"G_speed": step(1.0, 1.0 + DW), "G_tm0": 0.7}, "G_pm", 0.7, DW, num, den, 20.0)


def test_steam_nonreheat_is_its_transfer_function():
    blocks = dynamics.steam_nonreheat("G", r=0.04, tg=0.2, tch=0.3, pmax=1.1)
    check_step(blocks, {"G_speed": step(1.0, 1.0 + DW), "G_tm0": 0.7}, "G_pm", 0.7, DW, [-25.0],
               poly([0.2, 1], [0.3, 1]))


def test_ieeeg1_is_its_transfer_function():
    blocks = dynamics.ieeeg1("G", **GOVERNORS["ieeeg1"][1])
    # The valve: -K (1 + s T2) / ((1 + s T1) (1 + s T3)); the shares after the lags.
    t4, t5, t6 = [0.3, 1], [5.0, 1], [0.5, 1]
    stages = np.polyadd(np.polyadd(0.3 * poly(t5, t6), 0.4 * poly(t6)), [0.3])
    check_step(blocks, {"G_speed": step(1.0, 1.0 + DW), "G_tm0": 0.7}, "G_pm", 0.7, DW,
               -25.0 * poly([0.05, 1], stages), poly([0.2, 1], [0.1, 1], t4, t5, t6), 20.0)


def test_the_rates_and_limits_of_the_valve_of_ieeeg1():
    blocks = dynamics.ieeeg1("G", **GOVERNORS["ieeeg1"][1])
    # A fall of the speed by 5 % asks for 1.25 more: the valve opens at UO to PMAX and waits there. Back at the
    # rated speed at 4 s it leaves the limit at once, at UC.
    speed = {"type": "time_series", "times_s": [0.0, 1.0, 4.0], "values": [1.0, 0.95, 1.0]}
    t, (valve,) = blocks_alone(blocks, {"G_speed": speed, "G_tm0": 0.7}, ["G_valve"], 6.0, 1e-3)
    assert valve.max() == 1.1
    rate = np.diff(valve) / 1e-3
    assert rate.max() == pytest.approx(0.3, rel=1e-9) and rate.min() == pytest.approx(-0.5, rel=1e-9)
    assert valve[(t > 1.5) & (t < 1.6)] == pytest.approx(0.7 + 0.3 * (t[(t > 1.5) & (t < 1.6)] - 1.0), abs=0.01)
    assert valve[t > 4.3][0] < 1.1


def test_hydro_is_its_linear_model_for_a_small_step():
    k = dict(GOVERNORS["hydro"][1], dturb=0.5)
    blocks = dynamics.hydro("G", **k)
    g0 = 0.7 / k["at"] + k["qnl"]
    # About the gate g0 (q = g0, h = 1): dh = 2 (dq - dg) / g0, TW s dq = -dh, so dq = dg / (1 + s TW g0 / 2) and
    # dP = AT ((q0 - QNL) dh + dq) - DTURB g0 dw. The gate: TG s (1 + s TP) dg = -dw - (RP + RT s TR / (1 + s TR)) dg.
    turbine = poly([0.5 * k["tw"] * g0, 1])
    numerator = k["at"] * np.polyadd((g0 - k["qnl"]) * np.array([-k["tw"], 0.0]), [1.0])
    gate = np.polyadd(poly([k["tg"], 0], [k["tp"], 1], [k["tr"], 1]),
                      np.polyadd(k["rp"] * poly([k["tr"], 1]), [k["rt"] * k["tr"], 0.0]))
    den = poly(turbine, gate)
    num = np.polyadd(-poly(numerator, [k["tr"], 1]), -k["dturb"] * g0 * den)
    # The squares of the changes are below 1e-3 of them.
    size = -1e-5
    check_step(blocks, {"G_speed": step(1.0, 1.0 + size), "G_tm0": 0.7}, "G_pm", 0.7, size, num, den, 60.0, 1e-3)


DV = 0.01


def test_sexs_is_its_transfer_function():
    blocks = change(dynamics.sexs("G", tr=0.02, **SEXS), "G_vref_change", DV)
    check_step(blocks, {"G_vt": 1.0, "G_efd0": 2.0}, "G_efd", 2.0, DV, 100.0 * poly([1.0, 1]),
               poly([10.0, 1], [0.05, 1]), 40.0)
    # A step of the voltage passes the lag TR too.
    blocks = dynamics.sexs("G", tr=0.02, **SEXS)
    check_step(blocks, {"G_vt": step(1.0, 1.0 + DV), "G_efd0": 2.0}, "G_efd", 2.0, -DV, 100.0 * poly([1.0, 1]),
               poly([10.0, 1], [0.05, 1], [0.02, 1]), 40.0)


def test_st1a_is_its_transfer_function():
    constants = dict(ka=210.0, ta=0.02, vrmax=8.0, vrmin=-8.0, tc=1.0, tb=5.0, tc1=0.1, tb1=0.3, kf=0.002, tf=0.5)
    blocks = change(dynamics.st1a("G", **constants), "G_vref_change", DV)
    # KA C / (1 + KA C s KF / (1 + s TF)) with C the lead-lags over (1 + s TA).
    lead, lags = poly([1.0, 1], [0.1, 1]), poly([5.0, 1], [0.3, 1], [0.02, 1])
    num = 210.0 * poly(lead, [0.5, 1])
    den = np.polyadd(poly(lags, [0.5, 1]), 210.0 * 0.002 * poly(lead, [1, 0]))
    check_step(blocks, {"G_vt": 1.0, "G_efd0": 2.0, "G_ifd": 2.0}, "G_efd", 2.0, DV, num, den, 20.0)


def test_the_limits_of_st1a():
    blocks = change(dynamics.st1a("G", **dict(ST1A, klr=0.0, ilr=0.0)), "G_vref_change", 1.0)
    _, (up,) = blocks_alone(blocks, {"G_vt": 0.8, "G_efd0": 2.0, "G_ifd": 3.0}, ["G_efd"], 1.0, 1e-3)
    assert up[-1] == pytest.approx(0.8 * 6.43 - 0.038 * 3.0, rel=1e-12)
    blocks = change(dynamics.st1a("G", **dict(ST1A, klr=0.0, ilr=0.0)), "G_vref_change", -1.0)
    _, (down,) = blocks_alone(blocks, {"G_vt": 0.8, "G_efd0": 2.0, "G_ifd": 3.0}, ["G_efd"], 1.0, 1e-3)
    assert down[-1] == pytest.approx(-0.8 * 6.0, rel=1e-12)
    # The field current 1 above ILR takes KLR off the regulator.
    blocks = dynamics.st1a("G", ka=200.0, ta=0.02, vrmax=8.0, vrmin=-8.0, klr=4.54, ilr=4.4)
    _, (efd,) = blocks_alone(blocks, {"G_vt": 1.0, "G_efd0": 5.0, "G_ifd": step(4.0, 5.4)}, ["G_efd"], 0.1, 1e-3)
    assert efd[0] == pytest.approx(5.0) and efd[-1] == pytest.approx(5.0 - 4.54)


def fex(x: float) -> float:
    """The regulation of the rectifier by its ranges."""
    if x <= 0.0:
        return 1.0
    if x <= math.sqrt(3) / 4:
        return 1.0 - x / math.sqrt(3)
    if x < 0.75:
        return math.sqrt(0.75 - x * x)
    return math.sqrt(3) * (1.0 - x) if x <= 1.0 else 0.0


def ac1c_reference(k: dict, vt: float, efd0: float, ifd0: float, ifd: float, dvref: float, t_step: float,
                   end: float, h: float):
    """The equations of AC1C integrated with the classical Runge-Kutta method: (times, Efd, VE)."""
    b = math.log(k["se1"] / k["se2"]) / (k["e1"] - k["e2"])
    a = k["se1"] * math.exp(-b * k["e1"])

    def field(ve, current):
        return k["kd"] * current + (k["ke"] + a * math.exp(b * ve)) * ve

    # VE at t = 0 by bisection on Efd = VE FEX(KC IFD / VE).
    lo, hi = 1e-6, 50.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        lo, hi = (lo, mid) if mid * fex(k["kc"] * ifd0 / mid) > efd0 else (mid, hi)
    ve0 = 0.5 * (lo + hi)
    vref = vt + field(ve0, ifd0) / k["ka"]
    lo, hi = 0.0, 50.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        lo, hi = (lo, mid) if field(mid, ifd) > k["vfemax"] else (mid, hi)
    ve_max = 0.5 * (lo + hi)

    def clip(v, low, high):
        return min(max(v, low), high)

    def rate(y, after):
        va, ve, slow = y
        current = ifd if after else ifd0
        vfe = field(ve, current)
        vf = k["kf"] / k["tf"] * (vfe - slow)
        dva = (k["ka"] * (vref + (dvref if after else 0.0) - vt - vf) - va) / k["ta"]
        if (va >= k["vamax"] and dva > 0) or (va <= k["vamin"] and dva < 0):
            dva = 0.0
        dve = (clip(va, k["vrmin"], k["vrmax"]) - vfe) / k["te"]
        if (ve >= ve_max and dve > 0) or (ve <= 0.0 and dve < 0):
            dve = 0.0
        return np.array([dva, dve, (vfe - slow) / k["tf"]])

    n, n_step = round(end / h), round(t_step / h)
    y = np.array([field(ve0, ifd0), ve0, field(ve0, ifd0)])
    t, efd, ve = np.arange(n + 1) * h, np.empty(n + 1), np.empty(n + 1)
    for i in range(n + 1):
        ve[i] = y[1]
        efd[i] = y[1] * fex(k["kc"] * (ifd if i >= n_step else ifd0) / max(y[1], 1e-12))
        after = i >= n_step
        k1 = rate(y, after)
        k2 = rate(y + 0.5 * h * k1, after)
        k3 = rate(y + 0.5 * h * k2, after)
        k4 = rate(y + h * k3, after)
        y = y + h / 6.0 * (k1 + 2 * k2 + 2 * k3 + k4)
        y[0] = clip(y[0], k["vamin"], k["vamax"])
        y[1] = clip(y[1], 0.0, ve_max)
    return t, efd, ve


@pytest.mark.parametrize("efd0, ifd, dvref", [(2.0, 2.0, 0.005), (2.0, 2.0, 0.2), (0.8, 8.0, 0.02), (2.5, 2.5, -0.2)])
def test_ac1c_is_its_equations(efd0, ifd, dvref):
    """A small step, the ceiling of VR, a high rectifier load (IN beyond 0.75 at the start), and down."""
    h, t_step = 1e-4, 0.01
    blocks = change(dynamics.ac1c("G", **AC1C), "G_vref_change", dvref)
    t, (efd, ve) = blocks_alone(blocks, {"G_vt": 1.0, "G_efd0": efd0, "G_ifd": ifd}, ["G_efd", "G_ve"], 3.0, h)
    assert efd[0] == pytest.approx(efd0, rel=1e-12)
    # At half the time step, the step in the middle of the interval in which the block changes.
    _, exact, exact_ve = ac1c_reference(AC1C, 1.0, efd0, ifd, ifd, dvref, t_step - 0.5 * h, 3.0, 0.5 * h)
    size = np.max(np.abs(exact - efd0))
    worst = np.max(np.abs(efd - exact[::2])) / size
    print(f"AC1C Efd0 {efd0} IFD {ifd} dVref {dvref}: {worst:.2e} of a change of {size:.3f}, VE up to {ve.max():.3f}")
    assert size > 0.1 and worst < 3e-4


def test_the_ceiling_of_ac1c_is_vfemax():
    k = dict(AC1C, vrmax=20.0, vamax=20.0)
    blocks = change(dynamics.ac1c("G", **k), "G_vref_change", 0.5)
    t, (vfe, ve) = blocks_alone(blocks, {"G_vt": 1.0, "G_efd0": 2.0, "G_ifd": 3.0}, ["G_vfe", "G_ve"], 5.0, 1e-3)
    assert vfe.max() == pytest.approx(AC1C["vfemax"], rel=1e-4)
    assert ve[-1] == ve.max()


def test_pss1a_is_its_transfer_function():
    constants = dict(ks=9.5, t5=1.4, t1=0.154, t2=0.033, t3=0.1, t4=0.05, t6=0.02, a1=0.06, a2=0.002, vstmax=1.0,
                     vstmin=-1.0)
    num = 9.5 * poly([1.4, 0], [0.154, 1], [0.1, 1])
    den = poly([0.02, 1], [1.4, 1], [0.002, 0.06, 1], [0.033, 1], [0.05, 1])
    check_step(dynamics.pss1a("G", **constants), {"G_speed": step(1.0, 1.0 + DW)}, "G_vs", 0.0, DW, num, den)
    check_step(dynamics.pss1a("G", signal="power", **constants), {"G_pe": step(0.7, 0.71)}, "G_vs", 0.0, 0.01, num,
               den)
    _, (vs,) = blocks_alone(dynamics.pss1a("G", **dict(constants, vstmax=0.005)), {"G_speed": step(1.0, 1.01)}, ["G_vs"],
                            1.0, 1e-3)
    assert vs.max() == 0.005


# With the machine -----------------------------------------------------------------


def test_the_voltage_of_a_machine_at_no_load_follows_the_reference():
    """Vref + 2 %: the terminal voltage against the linear equations of the field and damper windings of the d axis
    at no load, the regulator SEXS and the lag of the measurement."""
    m = MACHINE
    w0 = 2 * math.pi * F0
    xl = m["xl_pu"]
    lad = m["xd_pu"] - xl
    lfd = lad * (m["xd_transient_pu"] - xl) / (m["xd_pu"] - m["xd_transient_pu"])
    l1d = ((m["xd_transient_pu"] - xl) * (m["xd_subtransient_pu"] - xl)
           / (m["xd_transient_pu"] - m["xd_subtransient_pu"]))
    rfd = (lad + lfd) / (w0 * m["td0_transient_s"])
    r1d = (l1d + lad * lfd / (lad + lfd)) / (w0 * m["td0_subtransient_s"])
    gamma = np.linalg.inv(np.array([[lad + lfd, lad], [lad, lad + l1d]]))
    # States: psi_fd, psi_1d, the lag of the lead-lag, Efd, the measured voltage. Vt = Lad (i_fd + i_1d).
    vt = lad * gamma.sum(axis=0)
    k, ta, tb, te, tr = SEXS["k"], SEXS["ta"], SEXS["tb"], SEXS["te"], 0.02
    a = np.zeros((5, 5))
    a[0, :2] = -w0 * rfd * gamma[0]
    a[0, 3] = w0 * rfd / lad
    a[1, :2] = -w0 * r1d * gamma[1]
    # x' = (u - x) / TB, the output x + (TA / TB) (u - x) with u = Vref - Vc.
    a[2, 2], a[2, 4] = -1 / tb, -1 / tb
    a[3, 2], a[3, 3], a[3, 4] = k / te * (1 - ta / tb), -1 / te, -k / te * ta / tb
    a[4, :2], a[4, 4] = vt / tr, -1 / tr
    b = np.array([0.0, 0.0, 1 / tb, k / te * ta / tb, 0.0])
    values, vectors = np.linalg.eig(a)
    final = -np.linalg.solve(a, b)
    weights = np.linalg.solve(vectors, -final.astype(complex))

    h, t_step, size = 1e-4, 0.1, 0.02
    model = {
        "format": "openkeito-model", "version": "0.5",
        "simulation": {"time_step_s": h, "end_time_s": 6.0, "initialization": "steady_state"},
        "components": [dict(MACHINE)] + [
            {"type": "resistor", "name": f"R{p}", "nodes": [f"b1.{p}", "gnd"], "resistance_ohm": 1e6} for p in "abc"],
    }
    blocks = [{"type": "step", "name": "G1_vref_change", "time_s": t_step, "before": 0.0, "after": size}
              if x["name"] == "G1_vref_change" else x for x in dynamics.sexs("G1", tr=tr, **SEXS)]
    dynamics.add_controls(model, "G1", blocks)
    assert model["version"] == "0.8"
    r = openkeito.run(signals(model, "G1_vt", "G1_efd"))
    # The machine follows its field voltage one time step late.
    t = r.time - (t_step - 0.5 * h)
    got = r["S(G1_vt)"] - 1.0
    after = t > 0
    state = final[:, None] + (vectors * weights) @ np.exp(np.outer(values, np.where(after, t, 0.0)))
    exact = size * np.where(after, vt @ state.real[:2], 0.0)
    worst = np.max(np.abs(got - exact)) / size
    print(f"Vt against the closed form: {worst:.2e} of the step; final {got[-1]:.6f}")
    assert worst < 2e-3
    assert np.max(exact) > 0.5 * size


# In a model -----------------------------------------------------------------------


def test_shared_blocks_are_added_once_and_the_machine_is_connected():
    model = island(1.0, [dynamics.tgov1("G1", **GOVERNORS["tgov1"][1]), dynamics.st1a("G1", stabilizer=True, **ST1A),
                         dynamics.pss1a("G1", **PSS1A)])
    names = [c["name"] for c in model["controls"]]
    assert len(names) == len(set(names))
    g = model["components"][0]
    assert g["mechanical_torque_signal"] == "G1_tm" and g["field_voltage_signal"] == "G1_efd"
    assert openkeito.validate(model)["valid"]


def test_what_cannot_be_connected_is_an_error():
    tgov1, sexs = dynamics.tgov1("G1", **GOVERNORS["tgov1"][1]), dynamics.sexs("G1", **SEXS)
    model = island(1.0, [tgov1])
    before = copy.deepcopy(model)
    with pytest.raises(ValueError, match="no synchronous_machine 'G2'"):
        dynamics.add_controls(model, "G2", sexs)
    with pytest.raises(ValueError, match="two control blocks with the name 'G1_one'"):
        dynamics.add_controls(model, "G1", [{"type": "constant", "name": "G1_one", "value": 2.0}])
    with pytest.raises(ValueError, match="stabilizer=True"):
        dynamics.add_controls(model, "G1", sexs, dynamics.pss1a("G1", **PSS1A))
    assert model == before
    own = island(1.0, [sexs])
    own["components"][0]["mechanical_torque_signal"] = "p_load"
    with pytest.raises(ValueError, match="already has a mechanical_torque_signal: 'p_load'"):
        dynamics.add_controls(own, "G1", tgov1)


@pytest.mark.parametrize("make, constants, message", [
    (dynamics.tgov1, dict(GOVERNORS["tgov1"][1], r=0.0), "r must be > 0"),
    (dynamics.tgov1, dict(GOVERNORS["tgov1"][1], t3=0.0), "t2 > 0 needs t3 > 0"),
    (dynamics.tgov1, dict(GOVERNORS["tgov1"][1], vmin=2.0), "vmin"),
    (dynamics.ieeeg1, dict(GOVERNORS["ieeeg1"][1], uc=0.5), "uc, the closing rate"),
    (dynamics.hydro, dict(GOVERNORS["hydro"][1], pmin=0.0), "pmin must be > 0"),
    (dynamics.hydro, dict(GOVERNORS["hydro"][1], velcl=0.1), "velcl, the closing rate"),
    (dynamics.sexs, dict(SEXS, te=0.0), "te must be > 0"),
    (dynamics.st1a, dict(ST1A, ta=0.0, kf=0.01, tf=1.0), "rate feedback"),
    (dynamics.ac1c, dict(AC1C, se1=0.01), "saturation must rise"),
    (dynamics.ac1c, dict(AC1C, ke=0.0, se1=0.0, se2=0.0), "ke must be > 0"),
    (dynamics.pss1a, dict(PSS1A, signal="voltage"), "signal must be"),
    (dynamics.pss1a, dict(PSS1A, ks=0.0), "ks must be"),
])
def test_constants_out_of_range_are_errors(make, constants, message):
    with pytest.raises(ValueError, match=message):
        make("G1", **constants)
