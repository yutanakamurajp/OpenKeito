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
    # The rows up to 0.13 s hold 6 of the 10 periods of the default window.
    r = metrics.harmonics(t, x, F, end_time_s=0.13)
    assert r["window"]["periods"] == 6 and not r["window"]["iec"] and "6 whole period" in r["window"]["note"]
    for o in range(1, 51):
        amp = parts.get(o, (0.0, 0.0))[0] / math.sqrt(2)
        assert abs(r["amplitudes"][o] - amp) < 1e-9, o
    thd = math.sqrt(5.0**2 + 3.0**2 + 1.5**2) / 100.0
    assert abs(r["thd"] - thd) < 1e-9
    # Over three periods, and the phase of the fundamental (cosine reference).
    r3 = metrics.harmonics(t, x, F, cycles=3)
    assert abs(r3["thd"] - thd) < 1e-9
    assert abs(metrics.dft(t, x, F) - cmath.rect(100 / math.sqrt(2), 0.3)) < 1e-9
    # The default window holds 10 periods; the phase of IEC 61000-4-7 is that
    # of the sine (the cosine phase + 90 degrees at t_win = 0).
    r10 = metrics.harmonics(t, x, F)
    assert r10["window"]["iec"] and r10["window"]["periods"] == 10 and r10["window"]["note"] is None
    for o, (_, p) in parts.items():
        assert abs(_deg(r10["phases_deg"][o] - (math.degrees(p) + 90.0))) < 1e-9, o
    assert math.isnan(r10["phases_deg"][3])


def _iec_wave(t, f1, parts, t_win, dc=0.0):
    """dc + sum sqrt(2) C_h sin(h w1 (t - t_win) + phi_h) (phi_h in degrees)."""
    return dc + sum(c * math.sqrt(2) * np.sin(h * 2 * math.pi * f1 * (t - t_win) + math.radians(p))
                    for h, (c, p) in parts.items())


def _deg(x):
    return (x + 180.0) % 360.0 - 180.0


IEC_PARTS = {1: (100.0, 37.0), 2: (0.5, -120.0), 5: (20.0, -10.0), 7: (14.29, -20.0), 11: (9.09, -30.0),
             13: (7.69, -40.0), 23: (1.0, 170.0)}


@pytest.mark.parametrize("f0,f1,h", [(50.0, 50.0, 50e-6), (60.0, 60.0, 1 / 60 / 400), (50.0, 49.8, 50e-6),
                                     (50.0, 50.3, 20e-6), (60.0, 60.5, 25e-6)])
@pytest.mark.parametrize("t_win", [0.0, 0.0123, 0.2345])
def test_harmonic_phases_follow_iec_61000_4_7(f0, f1, h, t_win):
    # A known sum c_h sin(h w1 (t - t_win) + phi_h), with a level and an even
    # order, from a window start that is not a whole number of periods; the
    # fundamental is off the rated frequency in three cases.
    t = axis(h, 0.6)
    x = _iec_wave(t, f1, IEC_PARTS, t_win, dc=10.0)
    r = metrics.harmonics(t, x, f0, start_time_s=t_win)
    w = r["window"]
    assert w["iec"] and w["note"] is None and w["periods"] == (10 if f0 == 50 else 12)
    assert abs(w["fundamental_hz"] - f1) < 1e-9
    assert abs(w["end_s"] - w["start_s"] - w["periods"] / f1) < 1e-6 * h
    assert abs(r["dc"] - 10.0) < 1e-9
    for o, (c, p) in IEC_PARTS.items():
        # The window starts at the row at or after t_win.
        expected = p + math.degrees(o * 2 * math.pi * f1 * (w["start_s"] - t_win))
        assert abs(_deg(r["phases_deg"][o] - expected)) < 1e-8, o
        assert abs(r["amplitudes"][o] / c - 1) < 1e-10, o
        assert abs(r["phasors"][o] - cmath.rect(r["amplitudes"][o], math.radians(r["phases_deg"][o]))) < 1e-9
    # Referred to the fundamental, phi_h - h phi_1 does not depend on the start.
    rel = metrics.harmonics(t, x, f0, start_time_s=t_win, phase_reference="fundamental")
    for o, (c, p) in IEC_PARTS.items():
        assert abs(_deg(rel["phases_deg"][o] - (p - o * IEC_PARTS[1][1]))) < 1e-8, o


def test_harmonic_windows_without_synchronisation_and_too_short():
    t = axis(50e-6, 0.3)
    x = _iec_wave(t, 49.8, IEC_PARTS, 0.0)
    # Not synchronised: 10 periods of the rated 50 Hz, whose orders leak.
    r = metrics.harmonics(t, x, 50.0, synchronize=False)
    assert abs(r["window"]["fundamental_hz"] - 50.0) < 1e-12 and r["window"]["rows"] == 4000
    assert abs(_deg(r["phases_deg"][5] - IEC_PARTS[5][1])) > 0.1
    # A fundamental beyond +-5 % of the rated frequency is not followed.
    far = metrics.harmonics(t, _iec_wave(t, 60.0, IEC_PARTS, 0.0), 50.0)
    assert abs(far["window"]["fundamental_hz"] - 50.0) < 1e-12 and "outside +-5 %" in far["window"]["note"]
    # Less than one period, or more periods than the rows hold when asked for.
    with pytest.raises(ValueError, match="less than one period"):
        metrics.harmonics(t, x, 50.0, start_time_s=0.29)
    with pytest.raises(ValueError, match="go past the rows"):
        metrics.harmonics(t, x, 50.0, cycles=20)
    with pytest.raises(ValueError, match="phase_reference"):
        metrics.harmonics(t, x, 50.0, phase_reference="t0")


def test_requirement_thd_keeps_its_window_and_orders():
    # 60 Hz at 250 us: a period is 66.7 rows, so harmonics takes orders up
    # to 33 (below half the rows per period) and the thd of a requirement
    # those up to 32, as before: the cosine DFT over the 12 periods that end
    # at the row at `at`.
    from openkeito.requirements import _requirement_thd
    h, f = 250e-6, 60.0
    t = axis(h, 1.0)
    w = 2 * math.pi * f
    x = 100 * np.sin(w * t) + 5 * np.sin(5 * w * t + 0.3) + 8 * np.sin(33 * w * t - 0.7)
    for at in (float(t[-1]), 0.5, 0.25):
        amp = {o: abs(metrics.dft(t, x, f, order=o, cycles=12, end_time_s=at)) for o in range(1, 33)}
        old = math.sqrt(sum(a * a for o, a in amp.items() if o >= 2)) / amp[1]
        assert abs(_requirement_thd(t, x, f, 12, at) / old - 1) < 1e-12, at
    new = metrics.harmonics(t, x, f, cycles=12, start_time_s=float(t[-1]) - 0.2 + h, synchronize=False)
    assert max(new["amplitudes"]) == 33 and new["thd"] > 1.5 * old
    with pytest.raises(ValueError, match="fundamental is zero"):
        _requirement_thd(t, np.zeros_like(t), f, 12, float(t[-1]))


def test_harmonic_window_synchronised_to_another_waveform():
    # A current at exactly 50 Hz with a decaying level (tau = 30 ms) from the
    # first row: the estimate from the current itself is pulled off 50 Hz, the
    # voltage gives 50 Hz, and the phases are then those of the window of the
    # rated frequency.
    h = 50e-6
    t = axis(h, 0.4)
    i = _iec_wave(t, 50.0, {1: (100.0, 20.0), 5: (10.0, -30.0)}, 0.0) + 80.0 * np.exp(-t / 0.03)
    v = _iec_wave(t, 50.0, {1: (230.0, 50.0)}, 0.0)
    own = metrics.harmonics(t, i, 50.0)
    assert abs(own["window"]["fundamental_hz"] - 50.013) < 5e-4  # docs/python.md
    to_v = metrics.harmonics(t, i, 50.0, synchronize_to=v)
    fixed = metrics.harmonics(t, i, 50.0, synchronize=False)
    assert abs(to_v["window"]["fundamental_hz"] - 50.0) < 1e-9 and to_v["window"]["rows"] == 4000
    for o in (1, 5):
        assert abs(_deg(to_v["phases_deg"][o] - fixed["phases_deg"][o])) < 1e-9, o
    ia, ib, ic = (_iec_wave(t - k / 150.0, 50.0, {1: (100.0, 20.0)}, 0.0) + 80.0 * np.exp(-t / 0.03)
                  for k in range(3))
    s = metrics.harmonic_sequences(t, ia, ib, ic, 50.0, synchronize_to=v)
    assert abs(s["window"]["fundamental_hz"] - 50.0) < 1e-9
    with pytest.raises(ValueError, match="one value per row"):
        metrics.harmonics(t, i, 50.0, synchronize_to=v[:-1])


def test_a_zero_fundamental_in_harmonics_and_sequences():
    # Without a fundamental the window is not synchronised (and says so), the
    # THD is NaN, and a phase referred to the fundamental is a ValueError.
    t = axis(50e-6, 0.3)
    x = _iec_wave(t, 50.0, {5: (10.0, -30.0)}, 0.0)
    r = metrics.harmonics(t, x, 50.0)
    assert math.isnan(r["thd"]) and "could not be estimated" in r["window"]["note"]
    assert abs(_deg(r["phases_deg"][5] + 30.0)) < 1e-9 and math.isnan(r["phases_deg"][1])
    with pytest.raises(ValueError, match="fundamental is zero"):
        metrics.harmonics(t, x, 50.0, phase_reference="fundamental")
    a = _iec_wave(t, 50.0, {1: (100.0, 0.0)}, 0.0)
    s = metrics.harmonic_sequences(t, a, np.zeros_like(t), a, 50.0)
    assert math.isnan(s["phases"]["b"]["thd"]) and s["phases"]["a"]["thd"] < 1e-12
    with pytest.raises(ValueError, match="fundamental is zero"):
        metrics.harmonic_sequences(t, x, a, a, 50.0, phase_reference="fundamental")


def test_harmonic_sequences_of_a_balanced_set():
    # Phase b is phase a a third of a period later, c two thirds: order h has
    # phi_b = phi_a - h 120 deg, so 1, 7, 13 are positive, 5, 11 negative and
    # 3, 9 zero sequence.
    f1, h = 49.9, 40e-6
    parts = {1: (100.0, 10.0), 3: (4.0, 50.0), 5: (20.0, -10.0), 7: (14.0, -20.0), 9: (2.0, 80.0),
             11: (9.0, -30.0), 13: (7.0, -40.0)}
    t = axis(h, 0.4)
    a, b, c = (_iec_wave(t - k / (3 * f1), f1, parts, 0.05) for k in range(3))
    r = metrics.harmonic_sequences(t, a, b, c, 50.0, start_time_s=0.05)
    assert abs(r["window"]["fundamental_hz"] - f1) < 1e-9
    kind = {1: "positive", 7: "positive", 13: "positive", 5: "negative", 11: "negative", 3: "zero", 9: "zero"}
    for o, (amp, p) in parts.items():
        s = r["sequences"][o]
        assert abs(s[kind[o]] - cmath.rect(amp, math.radians(p))) < 1e-9, o
        for other in {"zero", "positive", "negative"} - {kind[o]}:
            assert abs(s[other]) < 1e-9, (o, other)
        pa, pb, pc = (r["phases"][q]["phases_deg"][o] for q in "abc")
        assert abs(_deg(pb - pa + o * 120.0)) < 1e-8 and abs(_deg(pc - pa - o * 120.0)) < 1e-8, o
    # Referred to the fundamental of phase a, the sequences keep their size.
    rel = metrics.harmonic_sequences(t, a, b, c, 50.0, start_time_s=0.05, phase_reference="fundamental")
    for o, (amp, p) in parts.items():
        assert abs(rel["sequences"][o][kind[o]] - cmath.rect(amp, math.radians(p - o * parts[1][1]))) < 1e-9, o


def test_harmonic_sequences_of_a_six_pulse_rectifier():
    # A six-pulse diode bridge on 400 V, 50 Hz (1 mH per phase, source angle
    # 17 deg) with 9 ohm and 0.1 H: its phase currents carry the orders
    # 6k -+ 1, 5, 11, 17, 23 negative and 7, 13, 19, 25 positive sequence.
    # The window starts at 0.25 s, when the DC current (L/R = 11 ms, from
    # rest) has settled; at 0.1 s it still drifts the estimated fundamental
    # by 7e-6 Hz.
    diodes = [("D1", "ac.a", "p"), ("D3", "ac.b", "p"), ("D5", "ac.c", "p"),
              ("D4", "n", "ac.a"), ("D6", "n", "ac.b"), ("D2", "n", "ac.c")]
    model = {
        "format": "openkeito-model", "version": "0.21", "name": "six-pulse diode rectifier",
        "simulation": {"time_step_s": 2e-5, "end_time_s": 0.45, "switching": "interpolated"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "s", "line_voltage_rms_v": 400.0,
             "frequency_hz": 50.0, "angle_deg": 17.0,
             "impedance": {"type": "sequence", "r1_ohm": 0.0, "l1_h": 0.001, "r0_ohm": 0.0, "l0_h": 0.001}},
            *({"type": "resistor", "name": f"R{p}", "nodes": [f"s.{p}", f"ac.{p}"], "resistance_ohm": 0.001}
              for p in "abc"),
            *({"type": "diode", "name": n, "nodes": [k, j]} for n, k, j in diodes),
            {"type": "resistor", "name": "RD", "nodes": ["p", "m"], "resistance_ohm": 9.0},
            {"type": "inductor", "name": "LD", "nodes": ["m", "n"], "inductance_h": 0.1},
        ],
        "outputs": [{"type": "branch_current", "component": f"R{p}"} for p in "abc"],
    }
    result = openkeito.run(model)
    t = result.time
    ia, ib, ic = metrics.phases(result, "I(R{})")
    r = metrics.harmonic_sequences(t, ia, ib, ic, F, start_time_s=0.25)
    assert r["window"]["iec"] and abs(r["window"]["fundamental_hz"] - F) < 1e-9
    i0 = int(np.searchsorted(t, 0.25 - 1e-9))
    n = int(round(r["window"]["rows"]))
    for q, x in zip("abc", (ia, ib, ic)):
        # numpy's FFT of the same 10 periods: bin 10 h is (N/2)(a_h - j b_h).
        spectrum = np.fft.rfft(x[i0:i0 + n]) * 2 / n
        for o in (1, 5, 7, 11, 13, 17, 19, 23, 25):
            z = spectrum[10 * o]
            expected = math.degrees(math.atan2(z.real, -z.imag))
            assert abs(_deg(r["phases"][q]["phases_deg"][o] - expected)) < 1e-8, (q, o)
            assert abs(r["phases"][q]["amplitudes"][o] - abs(z) / math.sqrt(2)) < 1e-9, (q, o)
    for o in (5, 7, 11, 13, 17, 19, 23, 25):
        s = r["sequences"][o]
        main, other = ("negative", "positive") if o % 6 == 5 else ("positive", "negative")
        assert abs(s[other]) < 1e-3 * abs(s[main]) and abs(s["zero"]) < 1e-9 * abs(s[main]), o
        pa, pb = r["phases"]["a"]["phases_deg"][o], r["phases"]["b"]["phases_deg"][o]
        assert abs(_deg(pb - pa + o * 120.0)) < 0.1, o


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
        assert metrics.harmonics(t, va, F, start_time_s=0.07, end_time_s=0.09)["thd"] < 1e-3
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
