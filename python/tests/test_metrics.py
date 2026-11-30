"""Response metrics (openkeito.metrics) against analytic signals (#54)."""

from __future__ import annotations

import cmath
import math
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import metrics

ROOT = Path(__file__).resolve().parents[2]
F = 50.0
W = 2 * math.pi * F
A = cmath.exp(2j * math.pi / 3)


def axis(h: float, end: float) -> np.ndarray:
    return np.arange(int(round(end / h)) + 1) * h


@pytest.mark.parametrize("h", [1e-4, 3e-5])
def test_first_order_lag_rises_in_tau_ln9_and_settles_in_tau_ln50(h):
    tau, ts = 0.02, 0.1
    t = axis(h, 0.5)
    y = np.where(t >= ts, 1.0 - np.exp(-(t - ts) / tau), 0.0)
    r = metrics.step_response(t, y, ts, initial=0.0, final=1.0)
    assert abs(r.rise_time_s - tau * math.log(9)) < h
    assert abs(r.settling_time_s - tau * math.log(50)) < h
    assert abs(r.delay_time_s - tau * math.log(2)) < h
    assert r.overshoot == 0.0
    # The same with the absolute band and a target.
    r2 = metrics.step_response(t, 2.0 - y, ts, tolerance=0.02, target=1.0, final=1.0)
    assert abs(r2.settling_time_s - tau * math.log(50)) < h
    assert r2.steady_state_error == 0.0


def test_levels_never_reached_and_values_that_are_not_finite():
    t = axis(1e-4, 0.5)
    y = np.where(t >= 0.1, 0.05, 0.0)  # 5 % of the change to final = 1
    r = metrics.step_response(t, y, 0.1, initial=0.0, final=1.0)
    assert r.rise_time_s == math.inf and r.delay_time_s == math.inf  # not inf - inf = NaN
    r = metrics.step_response(t, np.where(t >= 0.1, 0.5, 0.0), 0.1, initial=0.0, final=1.0)
    assert r.rise_time_s == math.inf and r.delay_time_s == 0.0
    # A tolerance or a target that is not a finite number is an error, not a wrong index.
    for target, tolerance in ((0.0, math.nan), (0.0, -0.1), (0.0, math.inf), (math.nan, 0.1)):
        with pytest.raises(ValueError, match="not a finite number"):
            metrics.settling_time(t, y, target, tolerance, start_time_s=0.1)
    with pytest.raises(ValueError, match="not a finite number"):
        metrics.step_response(t, y, 0.1, initial=math.nan, final=1.0)


@pytest.mark.parametrize("zeta", [0.3, 0.7])
def test_second_order_overshoot(zeta):
    wn, ts, h = 2 * math.pi * 5, 0.05, 1e-4
    t = axis(h, 3.0)
    wd = wn * math.sqrt(1 - zeta**2)
    tau = np.maximum(t - ts, 0.0)
    y = np.where(t >= ts, 1 - np.exp(-zeta * wn * tau) * (np.cos(wd * tau) + zeta / math.sqrt(1 - zeta**2)
                                                            * np.sin(wd * tau)), 0.0)
    r = metrics.step_response(t, y, ts, initial=0.0, final=1.0)
    expected = math.exp(-zeta * math.pi / math.sqrt(1 - zeta**2))
    assert abs(r.overshoot / expected - 1) < 1e-3
    assert abs(r.peak_time_s - math.pi / wd) < h


def test_harmonics_and_thd_of_known_amplitudes():
    h = 1 / (F * 400)
    t = axis(h, 0.2)
    parts = {1: (100.0, 0.3), 5: (5.0, 1.0), 7: (3.0, -0.5), 11: (1.5, 2.0)}
    x = sum(a * np.cos(o * W * t + p) for o, (a, p) in parts.items())
    r = metrics.harmonics(t, x, F, end_time_s=0.13)
    for o in range(1, 51):
        amp = parts.get(o, (0.0, 0.0))[0] / math.sqrt(2)
        assert abs(r["amplitudes"][o] - amp) < 1e-9, o
    thd = math.sqrt(5.0**2 + 3.0**2 + 1.5**2) / 100.0
    assert abs(r["thd"] - thd) < 1e-9
    # Over three periods, and the phase of the fundamental (cosine reference).
    r3 = metrics.harmonics(t, x, F, cycles=3)
    assert abs(r3["thd"] - thd) < 1e-9
    assert abs(metrics.dft(t, x, F) - cmath.rect(100 / math.sqrt(2), 0.3)) < 1e-9


def test_symmetrical_components_of_an_unbalance():
    h = 1 / (F * 256)
    t = axis(h, 0.1)
    v1, v2, v0 = cmath.rect(230.0, 0.2), cmath.rect(23.0, -1.1), cmath.rect(7.0, 2.5)
    xa = v1 + v2 + v0
    xb = A * A * v1 + A * v2 + v0
    xc = A * v1 + A * A * v2 + v0
    a, b, c = (np.real(math.sqrt(2) * x * np.exp(1j * W * t)) for x in (xa, xb, xc))
    s = metrics.sequence_components(t, a, b, c, F, end_time_s=0.05)
    assert abs(s["positive"] - v1) < 1e-9
    assert abs(s["negative"] - v2) < 1e-9
    assert abs(s["zero"] - v0) < 1e-9
    series = metrics.sequence_series(t, a, b, c, F)
    assert np.isnan(series["positive"][0])
    assert np.max(np.abs(series["positive"][256:] - v1)) < 1e-9
    assert np.max(np.abs(series["negative"][256:] - v2)) < 1e-9


def test_power_of_balanced_phases_is_that_of_the_phasors():
    h = 1 / (F * 200)
    t = axis(h, 0.04)
    v, i = cmath.rect(230.0, 0.1), cmath.rect(10.0, -0.4)
    vs = [np.real(math.sqrt(2) * v * k * np.exp(1j * W * t)) for k in (1, A * A, A)]
    cs = [np.real(math.sqrt(2) * i * k * np.exp(1j * W * t)) for k in (1, A * A, A)]
    p, q = metrics.power(*vs, *cs)
    s = 3 * v * i.conjugate()
    assert np.max(np.abs(p - s.real)) < 1e-9 * abs(s)
    assert np.max(np.abs(q - s.imag)) < 1e-9 * abs(s)


@pytest.mark.parametrize("h", [1e-4, 7e-5])
def test_trapezoidal_overvoltage_duration(h):
    # 1.0 -> 1.3 from 0.1 s to 0.11 s, held to 0.16 s, back to 1.0 at 0.17 s.
    t = axis(h, 0.3)
    v = np.interp(t, [0.0, 0.1, 0.11, 0.16, 0.17, 0.3], [1.0, 1.0, 1.3, 1.3, 1.0, 1.0])
    r = metrics.overvoltage(t, v, 1.1)
    assert abs(r["duration_s"] - (0.05 + 2 * (2 / 3) * 0.01)) < h
    assert abs(r["first_s"] - (0.1 + 0.01 / 3)) < h
    assert r["longest_s"] == r["duration_s"]
    assert abs(r["maximum"] - 1.3) < 1e-12
    none = metrics.overvoltage(t, v, 1.4)
    assert none["duration_s"] == 0.0 and none["first_s"] is None


def test_envelope_lower_and_upper():
    h = 1e-3
    t = axis(h, 1.0)
    v = np.where((t >= 0.2) & (t < 0.35), 0.3, 1.0)
    # Ride-through: at least 0.2 for 0.15 s, at least 0.85 after 0.15 s.
    ok = metrics.envelope(t, v, [(0.0, 0.2), (0.16, 0.85)], start_time_s=0.2)
    assert not ok["violated"] and ok["excess"] == 0.0
    bad = metrics.envelope(t, v, [(0.0, 0.2), (0.1, 0.85)], start_time_s=0.2)
    assert bad["violated"]
    assert abs(bad["excess"] - 0.55) < 1e-12
    assert abs(bad["first_s"] - 0.3) < 1e-9
    assert abs(bad["duration_s"] - 0.05) < 1.5 * h
    upper = metrics.envelope(t, v, [(0.0, 0.9)], start_time_s=0.0, side="upper")
    assert upper["violated"] and abs(upper["excess"] - 0.1) < 1e-12
    lin = metrics.envelope(t, v, [(0.0, 0.0), (1.0, 1.0)], start_time_s=0.0, interpolation="linear")
    assert lin["violated"] and abs(lin["first_s"] - 0.301) < 1e-9


def test_difference_of_two_waveforms_with_windows():
    t = axis(1e-3, 1.0)
    x = np.sin(t)
    y = x + np.where(t < 0.5, 0.01, -0.02)
    d = metrics.difference(t, x, y, windows={"before": (0.0, 0.499), "after": (0.5, 1.0)})
    assert abs(d["max_abs"] - 0.02) < 1e-15
    assert abs(d["windows"]["before"]["mean"] + 0.01) < 1e-15
    assert abs(d["windows"]["after"]["mean"] - 0.02) < 1e-15
    assert abs(d["windows"]["after"]["rms"] - 0.02) < 1e-15
    # y on a finer axis is interpolated onto t.
    tf = axis(5e-4, 1.0)
    d2 = metrics.difference(t, x, np.sin(tf), t_y=tf)
    assert d2["max_abs"] < 1e-7


def test_windows_must_be_whole_rows():
    t = axis(3e-4, 0.1)
    with pytest.raises(ValueError, match="whole number of rows"):
        metrics.dft(t, np.cos(W * t), F)


def test_every_metric_runs_on_an_example(tmp_path):
    result = openkeito.run(ROOT / "examples" / "converter_voltage_support.json", tmp_path / "run")
    for data in (result, metrics.read_result(tmp_path / "run")):
        t = result.time
        va, vb, vc = metrics.phases(data, "V(b1.{})")
        ia, ib, ic = metrics.phases(data, "I(PV1.{})")
        seq = metrics.sequence_series(t, va, vb, vc, F)
        v1 = np.abs(seq["positive"]) / (6600 / math.sqrt(3))
        assert abs(v1[-1] - 0.99) < 0.02
        assert abs(seq["negative"][-1]) < 1e-3 * abs(seq["positive"][-1])
        p, q = metrics.power(va, vb, vc, ia, ib, ic)
        # The converter delivers 1.6 MW before the fault (the currents flow into the bus).
        assert abs(p[np.searchsorted(t, 0.09)] / 1.6e6 - 1) < 1e-3
        sr = metrics.step_response(t, np.asarray(data["S(PV1.q)"]), 0.1)
        assert math.isfinite(sr.rise_time_s)
        dip = metrics.envelope(t, v1, [(0.0, 0.4), (0.2, 0.9)], start_time_s=0.1)
        assert not dip["violated"]
        assert metrics.overvoltage(t, v1, 1.05)["duration_s"] < 0.05
        assert metrics.harmonics(t, va, F, end_time_s=0.09)["thd"] < 1e-3
        assert metrics.settling_time(t, np.asarray(data["S(PV1.p)"]), 0.8, 0.02, start_time_s=0.25) < 0.25
        assert metrics.difference(t, va, va)["max_abs"] == 0.0


# ---------------------------------------------------------------------------
# The response of a frequency to a disturbance (#75).

@pytest.mark.parametrize("window", [0.1, 0.5])
def test_rocof_of_an_exponential_fall_is_its_closed_form(window):
    # f = f0 - a (1 - exp(-(t - ts)/tau)) from ts on: the fastest window starts at ts, where
    # (f(ts + w) - f(ts)) / w = -a (1 - exp(-w/tau)) / w.
    h, f0, a, tau, ts = 1e-3, 50.0, 0.4, 0.8, 1.0
    t = axis(h, 5.0)
    f = np.where(t >= ts, f0 - a * (1 - np.exp(-(t - ts) / tau)), f0)
    exact = a * (1 - math.exp(-window / tau)) / window
    r = metrics.rocof(t, f, window, start_time_s=ts)
    assert abs(r["value"] - exact) < 1e-9 and r["rate"] == -r["value"] and r["time_s"] == ts
    fr = metrics.frequency_response(t, f, ts, rocof_window_s=window)
    assert fr.direction == "down" and abs(fr.rocof_per_s - exact) < 1e-9 and fr.rocof_time_s == 0.0
    # Windows that start later are slower; one that starts within w before the disturbance
    # (rocof_within_s limits the starts, start_time_s too) would see less of the fall.
    late = metrics.rocof(t, f, window, start_time_s=ts + 0.2)
    assert abs(late["value"] - exact * math.exp(-0.2 / tau)) < 1e-9
    with pytest.raises(ValueError, match="whole number of rows"):
        metrics.rocof(t, f, 0.1005)


@pytest.mark.parametrize("h", [1e-3, 1e-2])
def test_the_nadir_of_a_second_order_response_is_its_closed_form(h):
    # f = f0 - d (1 - exp(-zeta wn tau) (cos(wd tau) + zeta / sqrt(1 - zeta^2) sin(wd tau))):
    # its nadir f0 - d (1 + exp(-zeta pi / sqrt(1 - zeta^2))) at tau = pi / wd, refined by
    # the parabola through three rows: within 1e-10 (1 ms) and 1e-7 Hz (10 ms).
    f0, d, zeta, wn, ts = 50.0, 0.2, 0.3, 2 * math.pi * 0.5, 1.0
    t = axis(h, 20.0)
    tau = np.clip(t - ts, 0.0, None)
    wd = wn * math.sqrt(1 - zeta**2)
    y = 1 - np.exp(-zeta * wn * tau) * (np.cos(wd * tau) + zeta / math.sqrt(1 - zeta**2) * np.sin(wd * tau))
    nadir = f0 - d * (1 + math.exp(-zeta * math.pi / math.sqrt(1 - zeta**2)))
    tol = 1e-10 if h == 1e-3 else 1e-7
    for f, direction, sign in ((f0 - d * y, "down", 1), (f0 + d * y, "up", -1)):
        n = metrics.nadir(t, f, ts, direction=direction)
        assert abs(n["value"] - (nadir if sign > 0 else 2 * f0 - nadir)) < tol, n
        assert abs(n["time_s"] - ts - math.pi / wd) < 100 * h**2
        fr = metrics.frequency_response(t, f, ts, rocof_window_s=0.1, steady_window_s=(15.0, 20.0), band=0.01)
        assert fr.direction == direction and fr.nadir == n["value"] and fr.initial == f0
        assert abs(fr.nadir_time_s - math.pi / wd) < 100 * h**2
        # The quasi-steady value is f0 -+ d (the tail is below 1e-7 of d after 15 s); the
        # settling time is that of settling_time to it.
        assert abs(fr.quasi_steady - (f0 - sign * d)) < 1e-7
        assert fr.settling_time_s == metrics.settling_time(t, f, fr.quasi_steady, 0.01, start_time_s=ts)
        assert 0 < fr.settling_time_s < 10
    # Without a band there is no settling time; a direction must be one of three.
    assert metrics.frequency_response(t, f0 - d * y, ts, rocof_window_s=0.1).settling_time_s is None
    with pytest.raises(ValueError, match="direction"):
        metrics.frequency_response(t, f0 - d * y, ts, rocof_window_s=0.1, direction="below")
    assert metrics.quasi_steady(t, f0 - d * y, 0.0, 0.5) == f0


def test_the_initial_rocof_of_a_machine_after_a_load_step_is_dp_over_2h():
    # examples/machine_avr_governor.json: 555 MVA, H = 3.5 s, alone on its load, takes another
    # 55.5 MW (0.1 per unit) at 0.5 s. Before the governor (0.5 s) acts the frequency falls at
    # dP / (2 H) f0 = 0.857 Hz/s; over the first 100 ms 0.842 Hz/s (1.8 % less: the voltage
    # dips, so the load step is smaller, and the governor starts). The droop of 5 % leaves it
    # 0.05 x 0.1 x 60 = 0.3 Hz low.
    result = openkeito.run(ROOT / "examples" / "machine_avr_governor.json")
    t, f = result.time, np.asarray(result["S(speed)"]) * 60.0
    fr = metrics.frequency_response(t, f, 0.5, rocof_window_s=0.1, rocof_within_s=0.0,
                                    steady_window_s=(7.0, 8.0), band=0.01)
    exact = 0.1 / (2 * 3.5) * 60.0
    assert abs(fr.rocof_per_s / exact - 1) < 0.03, fr
    assert fr.direction == "down" and fr.rocof_time_s == 0.0
    assert abs(fr.quasi_steady - (fr.initial - 0.3)) < 0.01
    assert fr.nadir < fr.quasi_steady - 0.1 and 0.5 < fr.nadir_time_s < 1.5


def test_auto_takes_the_larger_excursion_when_the_frequency_comes_back():
    # f = 50 - 0.3 exp(-tau) sin(2 pi 0.3 tau): it falls and comes back to 50 (the last row
    # within 1e-8 of it), with a small overshoot. The direction is that of the larger
    # excursion, so the nadir is the fall (49.851), not the overshoot; a run that ends
    # during a swing (above the initial value) is judged the same way.
    h, ts = 1e-3, 1.0
    t = axis(h, 21.0)
    tau = np.clip(t - ts, 0.0, None)
    f = 50.0 - 0.3 * np.exp(-tau) * np.sin(2 * math.pi * 0.3 * tau)
    fr = metrics.frequency_response(t, f, ts, rocof_window_s=0.1)
    assert abs(fr.quasi_steady - fr.initial) < 1e-8 and fr.direction == "down"
    assert abs(fr.nadir - float(np.min(f))) < 1e-6 and fr.nadir < 49.86
    early = t <= 3.0  # ends at 2 s after the start, on the way back above 50
    fr = metrics.frequency_response(t[early], f[early], ts, rocof_window_s=0.1)
    assert fr.quasi_steady > fr.initial and fr.direction == "down" and fr.nadir < 49.86
