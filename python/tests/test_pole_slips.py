"""Pole slips of a grid-forming converter (openkeito.metrics.pole_slips and
the requirement-file metric pole_slips, #95): synthetic angles whose slips
are known exactly, the long faults of plan.md 6.13 counted again from the
columns of the runs by another method, and requirement files."""

from __future__ import annotations

import cmath
import json
import math
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import metrics
from openkeito.requirements import run_suite, validate_requirements

ROOT = Path(__file__).resolve().parents[2]
GRID_FORMING = ROOT / "examples" / "grid_test" / "grid_forming_requirements.json"
F = 50.0
W = 2 * math.pi * F


def axis(h: float, end: float) -> np.ndarray:
    return np.arange(int(round(end / h)) + 1) * h


# ---------------------------------------------------------------------------
# Synthetic angles.

def wrapped(x: np.ndarray) -> np.ndarray:
    """An angle as a converter or a pll gives it: in [0, 2 pi)."""
    return np.remainder(x, 2 * math.pi)


@pytest.mark.parametrize("turns", [1, 3, -1, -3])
def test_a_difference_that_turns_n_times_slips_n_times_at_the_odd_multiples_of_pi(turns):
    # delta = d0 + 2 pi turns (t - 1) / T from t = 1 to 1 + T: it crosses (2k + 1) pi at
    # t = 1 + T ((2k + 1) pi - d0) / (2 pi turns); the angle is given wrapped, against a
    # source of 50 Hz (frequency_hz) and against the same reference as an array.
    h, d0, T = 1e-4, 0.8, 2.0
    t = axis(h, 4.0)
    delta = d0 + 2 * math.pi * turns * np.clip((t - 1.0) / T, 0.0, 1.0)
    ref = W * t + 0.3
    angle = wrapped(ref + delta)
    sign = 1 if turns > 0 else -1
    levels = [(2 * k + 1) * math.pi for k in range(abs(turns))] if sign > 0 else \
             [-(2 * k + 1) * math.pi for k in range(abs(turns))]
    exact = [1.0 + T * (lv - d0) / (2 * math.pi * turns) for lv in levels]
    for s in (metrics.pole_slips(t, angle, frequency_hz=F, reference_angle_rad=0.3),
              metrics.pole_slips(t, angle, wrapped(ref))):
        assert s.count == abs(turns) and s.net == turns
        assert s.directions == (sign,) * abs(turns)
        assert max(abs(a - b) for a, b in zip(s.times_s, exact)) < 1e-12, (s.times_s, exact)
        assert abs(s.turns - turns) < 1e-12 and abs(s.initial_rad - d0) < 1e-12


def test_a_swing_that_returns_does_not_slip():
    # A swing of 0.9 pi around 0.1 pi reaches pi - 1e-3 at most and turns back; damped,
    # it settles: no slip, whatever the reference.
    h = 1e-4
    t = axis(h, 6.0)
    delta = 0.1 * math.pi + (0.9 * math.pi - 1e-3) * np.sin(2 * math.pi * 0.25 * np.clip(t - 1.0, 0, None)) * \
        np.exp(-0.1 * np.clip(t - 2.0, 0, None))
    s = metrics.pole_slips(t, wrapped(W * t + delta), frequency_hz=F)
    assert s.count == 0 and s.times_s == () and s.net == 0
    assert abs(s.turns - (delta[-1] - delta[0]) / (2 * math.pi)) < 1e-12


def test_a_swing_beyond_pi_that_comes_back_crosses_twice():
    # delta = 0.2 pi + 1.2 pi sin(pi (t - 1)) for 1 <= t <= 2: it crosses pi on the way out
    # and on the way back, at sin = 2/3: one slip forward and one back, net 0.
    h = 1e-4
    t = axis(h, 3.0)
    x = np.clip(t - 1.0, 0.0, 1.0)
    delta = 0.2 * math.pi + 1.2 * math.pi * np.sin(math.pi * x)
    s = metrics.pole_slips(t, wrapped(W * t + delta), frequency_hz=F)
    a = math.asin(2.0 / 3.0) / math.pi
    assert s.count == 2 and s.net == 0 and s.directions == (1, -1)
    # The sine is not linear between rows: the crossings are within h^2 of the exact ones.
    assert abs(s.times_s[0] - (1 + a)) < 1e-6 and abs(s.times_s[1] - (2 - a)) < 1e-6


def test_the_window_and_the_assumption_of_the_unwrapping():
    h, d0, T = 1e-4, 0.0, 1.0
    t = axis(h, 4.0)
    delta = d0 + 2 * math.pi * 3 * np.clip((t - 1.0) / T, 0.0, 1.0)  # crossings at 7/6, 1.5, 11/6 s
    angle = wrapped(W * t + delta)
    assert metrics.pole_slips(t, angle, frequency_hz=F, start_time_s=1.3).count == 2
    assert metrics.pole_slips(t, angle, frequency_hz=F, start_time_s=1.3, end_time_s=1.6).count == 1
    # Rows 100 ms apart: the slip of 3 turns in 1 s moves 1.88 rad between them, more than a
    # quarter of a turn, which cannot be told from a turn the other way.
    coarse = slice(None, None, 1000)
    with pytest.raises(ValueError, match="cannot be told"):
        metrics.pole_slips(t[coarse], angle[coarse], frequency_hz=F)
    s = metrics.pole_slips(t[coarse], angle[coarse], frequency_hz=F, max_step_rad=3.0)
    assert s.count == 3 and s.largest_step_rad > math.pi / 2
    with pytest.raises(ValueError, match="either reference"):
        metrics.pole_slips(t, angle)
    with pytest.raises(ValueError, match="not finite"):
        metrics.pole_slips(t, np.where(t > 2, np.nan, angle), frequency_hz=F)


# ---------------------------------------------------------------------------
# Long faults behind a short-circuit ratio of 1.2 (plan.md 6.13, the re-review of PR #92,
# and crates/openkeito-core/tests/grid_forming.rs).

S, V = 2.0, 6.6
ZB = V * V / S


def impedance(z_pu: float) -> dict:
    x = z_pu * ZB / math.sqrt(1.01)
    return {"type": "sequence", "r1_ohm": x / 10, "l1_h": x / W, "r0_ohm": x / 10, "l0_h": x / W}


def operating_point(scr: float, p: float) -> dict:
    """p per unit at 1 per unit of voltage behind 1 / scr per unit (X/R = 10) from a
    source of 1 per unit at angle 0: the angle by bisection."""
    x = 1 / scr / math.sqrt(1.01)
    z = complex(x / 10, x)

    def power(d: float) -> complex:
        v = cmath.exp(1j * d)
        return v * ((v - 1) / z).conjugate()

    lo, hi = 0.0, math.pi / 2
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        lo, hi = (mid, hi) if power(mid).real < p else (lo, mid)
    return {"active_power_mw": p * S, "reactive_power_mvar": power(lo).imag * S, "voltage_kv": V,
            "angle_deg": math.degrees(lo)}


DROOP = {"type": "droop", "droop_pu": 0.05, "filter_time_constant_s": 0.02}


def machine(h: float, d: float) -> dict:
    return {"type": "virtual_synchronous_machine", "inertia_constant_s": h, "damping_pu": d}


def long_fault(control: dict, p0: float, priority: str, length: float, after: float) -> dict:
    scr = 1.2
    return {"format": "openkeito-model", "version": "0.13",
            "simulation": {"time_step_s": 5e-5, "end_time_s": 0.2 + length + after,
                           "initialization": "steady_state"},
            "components": [
                {"type": "three_phase_source", "name": "S1", "bus": "b0", "line_voltage_rms_v": V * 1e3,
                 "frequency_hz": F},
                {"type": "coupled_rl", "name": "Z1", "buses": ["b0", "b1"], "impedance": impedance(1 / scr)},
                {"type": "grid_forming_converter", "name": "G1", "bus": "b1", "rated_power_mva": S,
                 "rated_voltage_kv": V, "rated_frequency_hz": F, "active_power_control": control,
                 "priority": priority, "operating_point": operating_point(scr, p0)},
                {"type": "fault", "name": "F1", "bus": "b1", "phases": ["a", "b", "c"], "ground": True,
                 "fault_resistance_ohm": 1e-3 * ZB, "start_time_s": 0.2, "clear_time_s": 0.2 + length}],
            "outputs": [{"type": "signal", "signal": "G1.theta"}, {"type": "signal", "signal": "G1.limited"}]}


def counted_again(t: np.ndarray, theta: np.ndarray) -> tuple[int, float]:
    """Another count: the angle to the source in (-pi, pi] by the complex argument, whose
    jumps of more than pi are the crossings of +-pi; and the turns by numpy's unwrap."""
    d = np.angle(np.exp(1j * (theta - W * t)))
    u = np.unwrap(theta - W * t)
    return int(np.sum(np.abs(np.diff(d)) > math.pi)), float((u[-1] - u[0]) / (2 * math.pi))


# (name, control, p0, priority, fault length, s after the clearing, slips). The seven that
# do not come back (they keep going in and out of the limit, W296) and the two that do,
# 15 s after the clearing; the eight of the test of long faults, 4 s after.
LONG_FAULTS = [
    ("H = 1 s, D = 10, 0.5 s", machine(1, 10), 0.8, "reactive", 0.5, 15.0, 0),
    ("H = 1 s, D = 10, 1 s", machine(1, 10), 0.8, "reactive", 1.0, 15.0, 1),
    ("active first, 1 s", machine(2, 20), 0.8, "active", 1.0, 15.0, 9),
    ("active first, 2 s", machine(2, 20), 0.8, "active", 2.0, 15.0, 10),
    ("1 per unit, 0.5 s", machine(2, 20), 1.0, "reactive", 0.5, 15.0, 0),
    ("1 per unit, 1 s", machine(2, 20), 1.0, "reactive", 1.0, 15.0, 1),
    ("1 per unit, 2 s", machine(2, 20), 1.0, "reactive", 2.0, 15.0, 1),
    ("machine back, 1 s", machine(2, 20), 0.8, "reactive", 1.0, 15.0, 0),
    ("machine back, 2 s", machine(2, 20), 0.8, "reactive", 2.0, 15.0, 1),
    *[(f"droop, {L} s", DROOP, 0.8, "reactive", L, 4.0, int(L == 2.0)) for L in (0.1, 0.5, 1.0, 2.0)],
    *[(f"machine, {L} s", machine(2, 20), 0.8, "reactive", L, 4.0, int(L == 2.0)) for L in (0.1, 0.5, 1.0, 2.0)],
]


def test_the_slips_after_long_faults_are_those_counted_again_from_the_columns():
    found = []
    for name, control, p0, priority, length, after, slips in LONG_FAULTS:
        r = openkeito.run(long_fault(control, p0, priority, length, after))
        assert r.status == "completed", name
        t, theta = np.asarray(r.time), np.asarray(r["S(G1.theta)"])
        s = metrics.pole_slips(t, theta, frequency_hz=F)
        again, turns = counted_again(t, theta)
        w296 = any(w["code"] == "W296" for w in r.warnings)
        found.append((name, s.count, again, round(s.turns, 3), w296))
        assert s.count == again and abs(s.turns - turns) < 1e-9, name
        assert s.net == s.count  # every slip is forward: the converter runs ahead of the grid
        # The angle moves by 1.2e-3 rad at most from one row (50 us) to the next.
        assert s.largest_step_rad < 2e-3, name
        # The converters that do not come back are W296 (they visit the limit to the end),
        # those that come back are not; slipping or not is another matter.
        assert w296 == (after == 15.0 and not name.startswith("machine back")), name
    assert [f[1] for f in found] == [c[-1] for c in LONG_FAULTS], found


# ---------------------------------------------------------------------------
# Requirement files.

NO_SLIP = {"name": "no_pole_slip", "metric": "pole_slips", "signal": "G1.theta", "max": 0,
           "source": {"kind": "user", "note": "Example value: the converter keeps step with the grid."}}


def grid_forming(**changes) -> dict:
    doc = json.loads(GRID_FORMING.read_text(encoding="utf-8"))
    doc["device"]["model"] = str(GRID_FORMING.parent / doc["device"]["model"])
    doc.update(changes)
    return doc


def test_the_grid_forming_example_with_no_slip_judges_its_18_cases_as_before(tmp_path):
    # The criterion of no slip (against the grid equivalent: its internal voltage, from the
    # angle of the steady state for the fault and the step of the voltage, from the signal
    # of the source for the phase jump) adds a row to every case and changes no judgement.
    doc = grid_forming()
    before = run_suite(doc, jobs=4)
    doc["criteria"].append(NO_SLIP)
    after = run_suite(doc, jobs=4, out=tmp_path / "gfm")
    assert after.counts == before.counts == {"cases": 18, "passed": 18, "failed": 0}
    assert [c["passed"] for c in after.cases] == [c["passed"] for c in before.cases]
    slips = [r for r in after.rows if r["criterion"] == "no_pole_slip"]
    assert len(slips) == 18 and all(r["value"] == 0.0 and r["result"] == "pass" for r in slips)
    assert len(after.rows) == len(before.rows) + 18
    # The signal of the angle of the source (phase jump) is written one step ahead: less
    # omega0 h it is omega0 t + its angle before the jump, and the converter stays at the
    # angle of its operating point to it (ahead: it delivers power, by less than 90 degrees).
    case = after.batch["scr1.2.jump"]
    t, theta = np.asarray(case.time), np.asarray(case["S(G1.theta)"])
    ref = np.asarray(case["S(grid_angle)"]) - W * 5e-5
    before_jump = t < 0.19
    assert np.ptp((ref - W * t)[before_jump]) < 1e-9
    s = metrics.pole_slips(t, theta, ref, end_time_s=0.19)
    assert 0 < s.initial_rad < math.pi / 2 and abs(s.turns) < 1e-5  # 42.2 degrees, within 0.001


def test_a_converter_that_slips_fails_no_slip_with_the_count():
    # The machine of H = 2 s and D = 20 with the active current first after a fault of 1 s
    # behind SCR 1.2 (the third of the long faults above): it slips on, and the criterion
    # gives the count. Against the grid equivalent: 3 slips from the start of the fault (at
    # 1.72, 3.77 and 5.82 s), the same from 0.5 s after the clearing. Against a pll at the
    # point of connection from 0.5 s after the clearing: 2 (at 3.68 and 5.73 s), as the
    # voltage there lies between the two, and the converter has crossed pi against it at
    # 1.63 s, before the window. The count depends on the reference the user chooses.
    device = json.loads((GRID_FORMING.parent / "grid_forming_device.json").read_text(encoding="utf-8"))
    g = device["components"][0]
    g["active_power_control"] = machine(2, 20)
    g["priority"] = "active"
    ki = (2 * math.pi * 20.0) ** 2
    device["controls"] = [{"type": "three_phase_measurement", "name": "vpoi",
                           "quantity": {"type": "bus_voltage", "bus": "poi"}},
                          {"type": "pll", "name": "pll", "inputs": ["vpoi.a", "vpoi.b", "vpoi.c"],
                           "nominal_frequency_hz": F, "rated_amplitude": V * 1e3 * math.sqrt(2 / 3),
                           "proportional_gain": 2 * 0.707 * math.sqrt(ki), "integral_gain_per_s": ki}]
    doc = grid_forming(scr=[1.2], simulation={"end_time_s": 6.0},
                       disturbances=[{"name": "fault", "type": "fault", "time_s": 0.2, "duration_s": 1.0,
                                      "resistance_ohm": 1e-3 * ZB}])
    doc["device"]["model"] = device
    later = {"from": "end", "delay_s": 0.5}
    doc["criteria"] = [NO_SLIP, {**NO_SLIP, "name": "no_slip_later", **later},
                       {**NO_SLIP, "name": "no_slip_pll", "reference": "pll.theta", **later}]
    assert validate_requirements(doc) == []
    suite = run_suite(doc)
    (case,) = suite.cases
    assert case["status"] == "completed" and not case["passed"]
    assert case["values"] == {"no_pole_slip": 3.0, "no_slip_later": 3.0, "no_slip_pll": 2.0}, case
    reasons = [f["reason"] for f in case["failures"]]
    assert any("pole_slips of S(G1.theta) is" in r and "at most 0" in r for r in reasons), reasons


def test_the_fields_of_pole_slips_and_rocof_are_checked():
    def codes(cr: dict) -> list[str]:
        doc = grid_forming()
        doc["criteria"] = [cr]
        return [(d["code"], d["path"]) for d in validate_requirements(doc)]

    assert codes(NO_SLIP) == []
    assert codes({**NO_SLIP, "reference": ""}) == [("E514", "criteria[0].reference")]
    no_signal = {k: v for k, v in NO_SLIP.items() if k != "signal"}
    assert codes({**no_signal, "bus": "poi"}) == [("E514", "criteria[0].bus")]
    assert codes({**no_signal, "column": "V(poi.a)"}) == [("E514", "criteria[0].column")]
    rate = {"name": "rocof", "metric": "rocof", "signal": "G1.frequency_hz", "window_s": 0.1, "max": 1.0,
            "source": NO_SLIP["source"]}
    assert codes(rate) == []
    assert codes({k: v for k, v in rate.items() if k != "window_s"}) == [("E514", "criteria[0].window_s")]
    assert codes({**rate, "window_s": 0}) == [("E514", "criteria[0].window_s")]
    assert codes({**rate, "within_s": -1}) == [("E514", "criteria[0].within_s")]
    assert codes({**rate, "reference": "grid"}) == [("E514", "criteria[0].reference")]
    # With the device read (base), a window that is not a whole number of rows of 50 us.
    doc = grid_forming()
    doc["criteria"] = [{**rate, "window_s": 0.10003}]
    assert [(d["code"], d["path"]) for d in validate_requirements(doc, GRID_FORMING.parent)] == [
        ("E514", "criteria[0].window_s")]
    doc["criteria"] = [rate]
    assert validate_requirements(doc, GRID_FORMING.parent) == []


def test_a_jump_of_the_reference_larger_than_the_step_limit_is_taken_as_given():
    # The source jumps by 2 rad at 1 s and back at 2 s; the angle of the converter does not.
    # As a reference per row the difference jumps by 2 rad between two rows, which cannot be
    # judged; given as reference_change_rad (not wrapped) it is no slip.
    h = 1e-4
    t = axis(h, 3.0)
    jump = np.where((t >= 1.0) & (t < 2.0), 2.0, 0.0)
    angle = wrapped(W * t + 0.5)
    with pytest.raises(ValueError, match="cannot be told"):
        metrics.pole_slips(t, angle, wrapped(W * t + jump))
    s = metrics.pole_slips(t, angle, frequency_hz=F, reference_change_rad=jump)
    assert s.count == 0 and s.largest_step_rad < 1e-9 and abs(s.turns) < 1e-12
    # A jump of 4 rad (beyond pi) puts the difference past -pi: one slip back, and one
    # forward when the source jumps back.
    s = metrics.pole_slips(t, angle, frequency_hz=F, reference_change_rad=2 * jump)
    assert s.count == 2 and s.directions == (-1, 1)
    assert abs(s.times_s[0] - 1.0) <= h and abs(s.times_s[1] - 2.0) <= h
    with pytest.raises(ValueError, match="goes with frequency_hz"):
        metrics.pole_slips(t, angle, wrapped(W * t), reference_change_rad=jump)


class FakeResult:
    def __init__(self, t, columns):
        self.time, self.columns = t, columns

    def __getitem__(self, name):
        return self.columns[name]


def test_the_criterion_counts_crossings_not_the_net_slips():
    # A swing beyond pi that comes back (one crossing forward, one back, net 0) is 2 for the
    # criterion, as for metrics.pole_slips: a converter that passes the unstable point and
    # comes back is reported, not cancelled out.
    from types import SimpleNamespace

    from openkeito.requirements import _Case, load_requirements
    req = load_requirements(grid_forming())
    h = 5e-5
    t = axis(h, 1.0)
    e = 0.3
    x = np.clip((t - 0.2) / 0.4, 0.0, 1.0)
    theta = wrapped(W * t + e + 0.2 * math.pi + 1.2 * math.pi * np.sin(math.pi * x))
    test = SimpleNamespace(signals={}, source_voltage=complex(math.cos(e), math.sin(e)),
                           model={"simulation": {"time_step_s": h}})
    case = _Case(req, FakeResult(t, {"S(G1.theta)": theta}), req.doc["disturbances"][0], test)
    assert case.value(NO_SLIP) == 2.0


def test_the_angle_of_the_grid_equivalent_follows_its_disturbances(tmp_path):
    # The reference "grid" of a disturbance of the waveform is the signal of the angle of
    # the source one step earlier: 0 before a jump of 100 degrees, 100 degrees during it from
    # one step after 0.2 s, when the source jumps, and back one step after 0.5 s (the jump of
    # the angle is larger than the limit of the unwrapping, and still judged); 2 pi 0.5
    # (t - 0.2) for a step of the frequency of 0.5 Hz (the ramp is written one step ahead).
    from openkeito.gridtest import attach
    from openkeito.requirements import _Case, load_requirements
    doc = grid_forming(scr=[3], simulation={"end_time_s": 1.0},
                       disturbances=[{"name": "jump", "type": "phase_jump", "time_s": 0.2, "angle_deg": 100.0,
                                      "duration_s": 0.3},
                                     {"name": "df", "type": "frequency_step", "time_s": 0.2, "change_hz": 0.5}])
    doc["criteria"] = [NO_SLIP]
    suite = run_suite(doc)
    assert [c["values"] for c in suite.cases] == [{"no_pole_slip": 0.0}, {"no_pole_slip": 0.0}], suite.cases
    req = load_requirements(doc)
    for name, d in (("scr3.jump", doc["disturbances"][0]), ("scr3.df", doc["disturbances"][1])):
        test = attach(req.device, req.bus, req.grid(3), [req.disturbance(d["name"])])
        case = _Case(req, suite.batch[name], d, test)
        e, change = case.grid_angle()
        assert abs(e - float(np.angle(test.source_voltage))) == 0.0
        t, h = case.t, 5e-5
        if d["type"] == "phase_jump":
            # A step block has its value from its time on, and the source sees it one step later.
            exact = np.where((t >= 0.2 + h - 1e-9) & (t < 0.5 + h - 1e-9), math.radians(100.0), 0.0)
        else:
            exact = 2 * math.pi * 0.5 * np.clip(t - 0.2, 0.0, None)
        assert np.max(np.abs(change - exact)) < 1e-9, name


def test_a_window_that_starts_after_a_change_of_the_reference_starts_from_it():
    # The source jumps by 170 degrees at 1 s and turns 2.83 rad more by a change of
    # frequency from 1.5 s; the converter follows it with a lag of 50 ms, so that their
    # difference goes from 0.5 rad to -2.47 rad and back, without a slip. A window that
    # starts after the jump takes the difference at its first row less the change of the
    # reference there, so that the lines of the odd multiples of pi stay where they are
    # (without it, the review of f8a2e9b found, a crossing is seen where there is none).
    h = 1e-4
    t = axis(h, 3.0)
    change = np.where(t >= 1.0, math.radians(170.0), 0.0) + 2 * math.pi * np.clip(t - 1.5, 0.0, 0.45)
    follow = np.zeros_like(change)
    a = math.exp(-h / 0.05)
    for k in range(1, len(t)):
        follow[k] = a * follow[k - 1] + (1 - a) * change[k]
    angle = wrapped(W * t + 0.5 + follow)
    for start in (None, 1.01, 1.7, 2.5):
        s = metrics.pole_slips(t, angle, frequency_hz=F, reference_change_rad=change, start_time_s=start)
        assert s.count == 0, (start, s)
        k = 0 if start is None else int(np.searchsorted(t, start - 1e-9))
        assert abs(s.initial_rad - (0.5 + follow[k] - change[k])) < 1e-9, start


def test_criteria_that_start_after_a_jump_or_a_change_of_frequency_judge_no_slip():
    # As reported by the review of f8a2e9b: a jump of 170 degrees judged from 10 ms after it,
    # and a step of 1 Hz for 0.45 s judged from its end, are no slip.
    doc = grid_forming(scr=[3], simulation={"end_time_s": 1.5},
                       disturbances=[{"name": "jump", "type": "phase_jump", "time_s": 0.2, "angle_deg": 170.0},
                                     {"name": "df", "type": "frequency_step", "time_s": 0.2, "change_hz": 1.0,
                                      "duration_s": 0.45}])
    doc["criteria"] = [{**NO_SLIP, "disturbances": ["jump"], "delay_s": 0.01},
                       {**NO_SLIP, "name": "no_slip_end", "disturbances": ["df"], "from": "end"}]
    suite = run_suite(doc)
    assert [c["values"] for c in suite.cases] == [{"no_pole_slip": 0.0}, {"no_slip_end": 0.0}], suite.cases
