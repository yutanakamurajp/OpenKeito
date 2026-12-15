"""Response metrics of waveforms: phasors and symmetrical components by the
DFT, powers, step responses, temporary overvoltages, voltage-time envelopes,
harmonics, the difference of two waveforms, the response of a frequency to
a disturbance (nadir, RoCoF, quasi-steady value, settling) and the pole
slips of an angle against a reference angle.

    from openkeito import metrics
    t, (va, vb, vc) = result.time, metrics.phases(result, "V(b1.{})")
    seq = metrics.sequence_components(t, va, vb, vc, 50.0, end_time_s=0.2)
    abs(seq["positive"]), abs(seq["negative"])          # rms, V

Every function takes numpy arrays: ``t`` is the time axis (uniform, as the
rows of result.csv), the values one per row. Windows of the DFT are a whole
number of periods of the fundamental, which must be a whole number of rows
(``ValueError`` otherwise): N rows ending at ``end_time_s``, the row at the
end included and the row one period earlier excluded, so that the window
holds exactly ``cycles`` periods. During a transient such a phasor is the
average over the window, not the instantaneous value. Phasors are rms with
the cosine reference at t = 0, as in a power flow and in the phasors of
``three_phase_source`` (docs/model.md). The phases of ``harmonics`` and
``harmonic_sequences`` are those of IEC 61000-4-7 instead: the sine, leading
positive, 0 at the start of the window, which by default is 10 (50 Hz) or 12
(60 Hz) periods synchronised with the fundamental. docs/python.md lists which
window each metric uses.
"""

from __future__ import annotations

import cmath
import csv
import math
import os
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np

from . import _binary

__all__ = [
    "FrequencyResponse",
    "PoleSlips",
    "StepResponse",
    "difference",
    "dft",
    "envelope",
    "frequency_response",
    "harmonic_sequences",
    "harmonics",
    "iec_window_periods",
    "nadir",
    "overvoltage",
    "phases",
    "pole_slips",
    "power",
    "quasi_steady",
    "read_result",
    "rocof",
    "sequence_components",
    "sequence_series",
    "settling_time",
    "sliding_phasor",
    "step_response",
    "window_rows",
]

A = cmath.exp(2j * math.pi / 3.0)


def read_result(path: str | os.PathLike) -> dict[str, np.ndarray]:
    """The columns of a result.csv or result.okbin (a file, or the directory of
    a run) as arrays, by the names of its header (``time_s`` included). A
    binary file (by its suffix, or its first bytes) is read with
    ``openkeito.load_result``'s reader: an error for a file that ends inside a
    row."""
    path = Path(path)
    if path.is_dir():
        path = path / "result.csv"
        if not path.exists() and (path.parent / "result.okbin").exists():
            path = path.parent / "result.okbin"
    if path.suffix == _binary.SUFFIX or _binary.is_binary(path):
        info, data = _binary.read_matrix(path)
        return {name: data[:, k] for k, name in enumerate([info.axis_name, *info.names])}
    with open(path, newline="", encoding="utf-8") as f:
        rows = list(csv.reader(f))
    if not rows:
        raise ValueError(f"{path} is empty")
    header, body = rows[0], rows[1:]
    data = np.array([[float(x) for x in r] for r in body], dtype=float).reshape(len(body), len(header))
    return {name: data[:, k] for k, name in enumerate(header)}


def _column(result: Any, name: str) -> np.ndarray:
    return np.asarray(result[name], dtype=float)


def phases(result: Any, pattern: str) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """The three columns ``pattern.format(p)`` for p in a, b, c of a Result
    or of ``read_result`` (``"V(b1.{})"``, ``"I(PV1.{})"``)."""
    return tuple(_column(result, pattern.format(p)) for p in "abc")  # type: ignore[return-value]


def _step(t: np.ndarray) -> float:
    t = np.asarray(t, dtype=float)
    if t.ndim != 1 or len(t) < 2:
        raise ValueError("the time axis needs at least two rows")
    d = np.diff(t)
    h = float(np.median(d))
    if h <= 0 or np.max(np.abs(d - h)) > 1e-6 * h:
        raise ValueError("the time axis is not uniform")
    return h


def _mean_step(t: np.ndarray) -> float:
    """The step of a uniform time axis from its ends (the differences of
    neighbouring rows carry the rounding of the times)."""
    _step(t)
    return float(t[-1] - t[0]) / (len(t) - 1)


def window_rows(t: np.ndarray, frequency_hz: float, cycles: float = 1) -> int:
    """The number of rows N of ``cycles`` periods of ``frequency_hz``; a
    window that is not a whole number of rows raises ValueError."""
    h = _step(t)
    span = cycles / float(frequency_hz)
    n = int(round(span / h))
    if n < 2 or abs(n * h - span) > 1e-6 * h:
        raise ValueError(f"{cycles} period(s) of {frequency_hz} Hz ({span:g} s) is not a whole number of rows "
                         f"of {h:g} s; choose time_step_s (times output_interval_steps) that divides it")
    return n


def _end_index(t: np.ndarray, end_time_s: float | None, n: int) -> int:
    if end_time_s is None:
        i = len(t) - 1
    else:
        h = _step(t)
        i = int(np.searchsorted(t, float(end_time_s) + 1e-6 * h, side="right")) - 1
    if i < n - 1:
        raise ValueError(f"the window of {n} rows ending at t = {t[max(i, 0)]:g} s starts before the first row")
    return i


def dft(t: np.ndarray, x: np.ndarray, frequency_hz: float, *, order: int = 1, cycles: float = 1,
        end_time_s: float | None = None) -> complex:
    """The rms phasor of harmonic ``order`` of ``x`` over the window of
    ``cycles`` periods of the fundamental ending at ``end_time_s`` (default:
    the last row): sqrt(2)/N * sum x_k exp(-j order w t_k)."""
    t = np.asarray(t, dtype=float)
    x = np.asarray(x, dtype=float)
    n = window_rows(t, frequency_hz, cycles)
    i = _end_index(t, end_time_s, n)
    tw, xw = t[i - n + 1:i + 1], x[i - n + 1:i + 1]
    w = 2.0 * math.pi * float(frequency_hz) * order
    return complex(math.sqrt(2.0) / n * np.sum(xw * np.exp(-1j * w * tw)))


def sliding_phasor(t: np.ndarray, x: np.ndarray, frequency_hz: float, *, order: int = 1,
                   cycles: float = 1) -> np.ndarray:
    """The phasor of ``dft`` for the window ending at every row (NaN for the
    rows before the first full window)."""
    t = np.asarray(t, dtype=float)
    x = np.asarray(x, dtype=float)
    n = window_rows(t, frequency_hz, cycles)
    w = 2.0 * math.pi * float(frequency_hz) * order
    z = x * np.exp(-1j * w * t)
    out = np.full(len(t), np.nan + 0j, dtype=complex)
    if len(t) >= n:
        out[n - 1:] = math.sqrt(2.0) / n * np.convolve(z, np.ones(n), mode="valid")
    return out


def _sequences(xa: Any, xb: Any, xc: Any) -> dict[str, Any]:
    return {"zero": (xa + xb + xc) / 3.0,
            "positive": (xa + A * xb + A * A * xc) / 3.0,
            "negative": (xa + A * A * xb + A * xc) / 3.0}


def sequence_components(t: np.ndarray, a: np.ndarray, b: np.ndarray, c: np.ndarray, frequency_hz: float, *,
                        cycles: float = 1, end_time_s: float | None = None) -> dict[str, complex]:
    """The zero, positive and negative sequence (rms phasors of phase a) of
    three phase quantities, from the DFT of each phase over the window of
    ``dft``."""
    return _sequences(*(dft(t, x, frequency_hz, cycles=cycles, end_time_s=end_time_s) for x in (a, b, c)))


def sequence_series(t: np.ndarray, a: np.ndarray, b: np.ndarray, c: np.ndarray, frequency_hz: float, *,
                    cycles: float = 1) -> dict[str, np.ndarray]:
    """``sequence_components`` for the window ending at every row (NaN before
    the first full window)."""
    return _sequences(*(sliding_phasor(t, x, frequency_hz, cycles=cycles) for x in (a, b, c)))


def power(va: np.ndarray, vb: np.ndarray, vc: np.ndarray, ia: np.ndarray, ib: np.ndarray,
          ic: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """Instantaneous active and reactive power of three phases:
    p = va ia + vb ib + vc ic and q = ((vb - vc) ia + (vc - va) ib + (va - vb) ic) / sqrt(3),
    in the direction of the currents (positive q: the currents lag the
    voltages). In a balanced steady state both are constant, P and Q of the
    phasors."""
    va, vb, vc, ia, ib, ic = (np.asarray(x, dtype=float) for x in (va, vb, vc, ia, ib, ic))
    p = va * ia + vb * ib + vc * ic
    q = ((vb - vc) * ia + (vc - va) * ib + (va - vb) * ic) / math.sqrt(3.0)
    return p, q


def _crossing(t: np.ndarray, y: np.ndarray, i: int, level: float) -> float:
    """The time between rows i - 1 and i at which y crosses level (linear)."""
    if i <= 0:
        return float(t[0])
    y0, y1 = y[i - 1], y[i]
    if y1 == y0:
        return float(t[i])
    return float(t[i - 1] + (level - y0) / (y1 - y0) * (t[i] - t[i - 1]))


def settling_time(t: np.ndarray, y: np.ndarray, target: float, tolerance: float, *,
                  start_time_s: float = 0.0) -> float:
    """The time after ``start_time_s`` from which y stays within
    ``tolerance`` of ``target`` until the last row (the crossing of the band
    interpolated linearly); ``math.inf`` when the last row is outside, 0 when
    no row after the start is. ``target`` must be finite and ``tolerance``
    finite and at least 0 (``ValueError`` otherwise)."""
    t = np.asarray(t, dtype=float)
    y = np.asarray(y, dtype=float)
    if not math.isfinite(float(target)):
        raise ValueError(f"the target {target!r} is not a finite number")
    if not (math.isfinite(float(tolerance)) and float(tolerance) >= 0):
        raise ValueError(f"the tolerance {tolerance!r} is not a finite number at least 0")
    k = int(np.searchsorted(t, start_time_s, side="left"))
    e = np.abs(y[k:] - target)
    if len(e) == 0:
        raise ValueError("no rows after start_time_s")
    if e[-1] > tolerance or not np.isfinite(e[-1]):
        return math.inf
    out = np.nonzero(~(e <= tolerance))[0]
    if len(out) == 0:
        return 0.0
    i = k + int(out[-1]) + 1
    tt = _crossing(t, np.abs(y - target), i, tolerance)
    return max(tt - start_time_s, 0.0)


@dataclass(frozen=True)
class StepResponse:
    """Metrics of a step response; times are counted from the step.

    ``rise_time_s`` from 10 % to 90 % of the change (``rise`` levels),
    ``delay_time_s`` to 50 %, ``settling_time_s`` until y stays within the
    band, ``overshoot`` the largest excursion beyond the final value over
    the change (0 when there is none), ``peak_time_s`` its time,
    ``steady_state_error`` final minus ``target`` (None without a target)."""

    initial: float
    final: float
    rise_time_s: float
    delay_time_s: float
    settling_time_s: float
    overshoot: float
    peak_time_s: float
    steady_state_error: float | None


def step_response(t: np.ndarray, y: np.ndarray, step_time_s: float, *, initial: float | None = None,
                  final: float | None = None, target: float | None = None, band: float = 0.02,
                  tolerance: float | None = None, rise: tuple[float, float] = (0.1, 0.9)) -> StepResponse:
    """Step-response metrics of y after a step at ``step_time_s``.

    ``initial`` defaults to the last row at or before the step, ``final`` to
    the last row. The settling band is ``band`` times the change (or the
    absolute ``tolerance``) around ``final``. The levels are crossed in the
    direction of the change; a level that is never reached gives
    ``math.inf``. The peak is refined by a parabola through the largest row
    and its neighbours."""
    t = np.asarray(t, dtype=float)
    y = np.asarray(y, dtype=float)
    k0 = int(np.searchsorted(t, step_time_s, side="right")) - 1
    if k0 < 0:
        raise ValueError("the step is before the first row")
    y0 = float(y[k0]) if initial is None else float(initial)
    y1 = float(y[-1]) if final is None else float(final)
    if not (math.isfinite(y0) and math.isfinite(y1)):
        raise ValueError(f"the initial ({y0!r}) or final ({y1!r}) value is not a finite number")
    span = y1 - y0
    if span == 0:
        raise ValueError("the response has no change (final equals initial)")
    z = (y - y0) / span
    tt, zz = t[k0:], z[k0:]

    def first(level: float) -> float:
        above = np.nonzero(zz >= level)[0]
        if len(above) == 0:
            return math.inf
        return _crossing(tt, zz, int(above[0]), level) - step_time_s

    lo, hi = rise
    t_lo, t_hi = first(lo), first(hi)
    rise_s = math.inf if math.isinf(t_lo) else t_hi - t_lo
    delay_s = first(0.5)
    tol = abs(span) * band if tolerance is None else float(tolerance)
    settle = settling_time(t, y, y1, tol, start_time_s=step_time_s)
    i = int(np.argmax(zz))
    peak, t_peak = float(zz[i]), float(tt[i])
    if 0 < i < len(zz) - 1:
        a, b, c = zz[i - 1], zz[i], zz[i + 1]
        den = a - 2.0 * b + c
        if den < 0:
            off = 0.5 * (a - c) / den
            peak = float(b - 0.25 * (a - c) * off)
            t_peak = float(tt[i] + off * (tt[i + 1] - tt[i]))
    return StepResponse(initial=y0, final=y1, rise_time_s=rise_s, delay_time_s=delay_s,
                        settling_time_s=settle, overshoot=max(peak - 1.0, 0.0), peak_time_s=t_peak - step_time_s,
                        steady_state_error=None if target is None else y1 - float(target))


def _segments_above(t: np.ndarray, y: np.ndarray, level: float) -> list[tuple[float, float]]:
    """Intervals in which y > level, with the crossings interpolated."""
    above = y > level
    out = []
    k, n = 0, len(y)
    while k < n:
        if not above[k]:
            k += 1
            continue
        j = k
        while j + 1 < n and above[j + 1]:
            j += 1
        start = _crossing(t, y, k, level) if k > 0 else float(t[0])
        end = _crossing(t, y, j + 1, level) if j + 1 < n else float(t[-1])
        out.append((start, end))
        k = j + 1
    return out


def overvoltage(t: np.ndarray, v: np.ndarray, threshold: float, *, start_time_s: float | None = None,
                end_time_s: float | None = None) -> dict[str, Any]:
    """A temporary overvoltage: the largest value of v and how long it is
    above ``threshold`` (v is a magnitude: an rms value or a sequence
    component from ``sequence_series``, in any unit). ``duration_s`` is the
    total time above, ``longest_s`` the longest interval, ``first_s`` the
    time it is first exceeded (None if never); crossings are interpolated
    linearly between rows. Rows outside [start_time_s, end_time_s] are left
    out."""
    t = np.asarray(t, dtype=float)
    v = np.asarray(v, dtype=float)
    keep = np.isfinite(v)
    if start_time_s is not None:
        keep &= t >= start_time_s
    if end_time_s is not None:
        keep &= t <= end_time_s
    t, v = t[keep], v[keep]
    if len(t) == 0:
        raise ValueError("no rows in the window")
    segs = _segments_above(t, v, threshold)
    lengths = [b - a for a, b in segs]
    return {"maximum": float(np.max(v)), "time_of_maximum_s": float(t[int(np.argmax(v))]),
            "duration_s": float(sum(lengths)), "longest_s": float(max(lengths, default=0.0)),
            "first_s": segs[0][0] if segs else None}


def envelope(t: np.ndarray, v: np.ndarray, points: Sequence[Sequence[float]], *, start_time_s: float,
             side: str = "lower", interpolation: str = "step") -> dict[str, Any]:
    """Compares v with a voltage-time envelope given as points
    (time after ``start_time_s``, level): with ``side="lower"`` v must stay
    at or above it (a ride-through curve), with ``"upper"`` at or below it.
    With ``"step"`` each level holds until the time of the next point, with
    ``"linear"`` the levels are joined by straight lines; the last level
    holds to the end. Rows before ``start_time_s`` and NaN values are not
    compared.

    ``violated`` says whether any row is outside, ``excess`` the largest
    distance outside (0 when none), ``first_s`` and ``time_of_excess_s`` the
    times of the first row outside and of the largest excess, and
    ``duration_s`` the number of rows outside times the step."""
    if side not in ("lower", "upper"):
        raise ValueError('side must be "lower" or "upper"')
    if interpolation not in ("step", "linear"):
        raise ValueError('interpolation must be "step" or "linear"')
    pts = np.asarray(points, dtype=float)
    if pts.ndim != 2 or pts.shape[1] != 2 or len(pts) == 0 or np.any(np.diff(pts[:, 0]) <= 0):
        raise ValueError("points must be (time, level) pairs with ascending times")
    t = np.asarray(t, dtype=float)
    v = np.asarray(v, dtype=float)
    h = _step(t)
    tau = t - start_time_s
    keep = (tau >= -1e-9 * h) & (tau >= pts[0, 0] - 1e-9 * h) & np.isfinite(v)
    if interpolation == "linear":
        level = np.interp(tau, pts[:, 0], pts[:, 1])
    else:
        idx = np.searchsorted(pts[:, 0], tau + 1e-9 * h, side="right") - 1
        level = pts[np.clip(idx, 0, len(pts) - 1), 1]
    gap = (level - v) if side == "lower" else (v - level)
    gap = np.where(keep, gap, -np.inf)
    out = np.nonzero(gap > 0)[0]
    if len(out) == 0:
        return {"violated": False, "excess": 0.0, "first_s": None, "time_of_excess_s": None, "duration_s": 0.0}
    k = int(np.argmax(gap))
    return {"violated": True, "excess": float(gap[k]), "first_s": float(t[out[0]]),
            "time_of_excess_s": float(t[k]), "duration_s": float(len(out) * h)}


# Harmonic phases (IEC 61000-4-7, 3.1): a spectral line is
# c_h sin(h w1 (t - t_win) + phi_h), phi_h = atan2(a_h, b_h) with a_h and b_h
# the cosine and sine coefficients, a lead positive and 0 at the start of the
# window t_win. The window (4.4.1) is rectangular, 10 periods (50 Hz
# systems) or 12 (60 Hz systems), synchronised with the fundamental.
IEC_WINDOW_PERIODS_50_HZ = 10
IEC_WINDOW_PERIODS_60_HZ = 12
# The window is synchronised within +-5 % of the rated frequency (4.4.1).
_SYNC_RANGE = 0.05
# A window within this part of a row of a whole number of rows is that number.
_ROW_SNAP = 1e-6
# An order whose amplitude is at most this part of the largest of the result
# is rounding: its phase is not defined (NaN).
PHASE_RELATIVE_FLOOR = 1e-9


def iec_window_periods(frequency_hz: float) -> int:
    """The periods of the window of IEC 61000-4-7 for a system of rated
    ``frequency_hz``: 10 below 55 Hz (50 Hz systems), 12 from 55 Hz (60 Hz
    systems)."""
    return IEC_WINDOW_PERIODS_50_HZ if float(frequency_hz) < 55.0 else IEC_WINDOW_PERIODS_60_HZ


@dataclass(frozen=True)
class _Window:
    first: int            # the row at the start of the window
    rows: float           # its length in rows (not whole when off the grid of rows)
    fundamental_hz: float
    periods: int
    iec: bool
    note: str | None

    def info(self, t: np.ndarray, h: float) -> dict[str, Any]:
        start = float(t[self.first])
        return {"start_s": start, "end_s": start + self.rows * h, "periods": self.periods,
                "fundamental_hz": float(self.fundamental_hz), "rows": float(self.rows), "iec": self.iec,
                "note": self.note}


def _line(t: np.ndarray, x: np.ndarray, first: int, rows: float, frequency_hz: float, h: float,
          orders: Sequence[int]) -> tuple[float, dict[int, complex]]:
    """The mean c_0 and, per order, (b_h + j a_h) / sqrt(2) (the rms value
    with the phase of IEC 61000-4-7 against the row ``first``) over a window
    of ``rows`` rows. A whole number of rows is the DFT. Otherwise (a window
    synchronised with a fundamental off the grid of rows) c_0 and the orders
    1 to 50 (and those asked for; at most below half the rows per period) are
    fitted by least squares to the rows of the window, which is the DFT for
    a whole number of rows and keeps the orders apart when it is not."""
    if abs(rows - round(rows)) <= _ROW_SNAP:
        rows = float(round(rows))
    count = int(math.ceil(rows))
    xw = np.asarray(x[first:first + count], dtype=float)
    tau = np.asarray(t[first:first + count], dtype=float) - float(t[first])
    w = 2.0 * math.pi * frequency_hz
    if count == rows:
        # A whole number of periods in a whole number of rows: the bins of
        # the DFT, by the index of the row (the times carry rounding).
        cycles = frequency_hz * rows * h
        if abs(cycles - round(cycles)) <= _ROW_SNAP:
            cycles = float(round(cycles))
        k = np.arange(count, dtype=float)
        out = {}
        for o in orders:
            # sum x e^{-j theta} = (a - j b) L/2, so j times it is (b + j a) L/2.
            z = 1j * np.sum(xw * np.exp(-2j * math.pi * o * cycles / rows * k))
            out[o] = complex(math.sqrt(2.0) * z / rows)
        return float(np.mean(xw)), out
    top = max(max(orders), min(50, int(math.ceil(0.5 / (frequency_hz * h))) - 1))
    top = min(top, (count - 1) // 2)
    if top < max(orders):
        raise ValueError(f"order {max(orders)} needs more rows than the window holds ({count})")
    fit = np.arange(1, top + 1, dtype=float)
    m = 2 * top + 1
    gram = np.zeros((m, m))
    rhs = np.zeros(m)
    for k in range(0, count, 8192):
        theta = np.outer(tau[k:k + 8192], w * fit)
        basis = np.hstack([np.ones((len(theta), 1)), np.cos(theta), np.sin(theta)])
        gram += basis.T @ basis
        rhs += basis.T @ xw[k:k + 8192]
    coef = np.linalg.solve(gram, rhs)
    # coef: c_0, then the cosine (a_h) and the sine (b_h) coefficients.
    out = {o: complex(coef[top + o], coef[o]) / math.sqrt(2.0) for o in orders}
    return float(coef[0]), out


def _estimate_fundamental(t: np.ndarray, x: np.ndarray, first: int, available: int, h: float,
                          frequency_hz: float, periods: int) -> float | None:
    """The fundamental of x from the slope of the phase of its fundamental
    over consecutive one-period windows from ``first`` (at most ``periods``
    of them), until it changes by less than 1e-12 of itself (at most 8
    times); None with fewer than two whole periods."""
    f = float(frequency_hz)
    # A fundamental at the rounding of the waveform has no phase to follow.
    scale = float(np.max(np.abs(x[first:first + available]), initial=0.0))
    for _ in range(8):
        per = 1.0 / (f * h)
        k = min(periods, int(math.floor(available / per + 1e-9)))
        if k < 2:
            return None
        mids, angles = [], []
        for i in range(k):
            start = first + int(round(i * per))
            rows = per - (start - first - i * per)
            if math.ceil(rows - _ROW_SNAP) + start - first > available:
                break
            _, line = _line(t, x, start, rows, f, h, [1])
            if abs(line[1]) <= PHASE_RELATIVE_FLOOR * scale:
                return None
            # The phase against t = 0: that of the window less w t_start.
            angles.append(cmath.phase(line[1]) - 2.0 * math.pi * f * float(t[start]))
            mids.append(float(t[start]) + 0.5 * rows * h)
        if len(angles) < 2:
            return None
        slope = np.polyfit(np.asarray(mids), np.unwrap(np.asarray(angles)), 1)[0]
        step = slope / (2.0 * math.pi)
        f += step
        if abs(step) <= 1e-12 * f or abs(f - frequency_hz) > 2 * _SYNC_RANGE * frequency_hz:
            break
    return f


def _harmonic_window(t: np.ndarray, x: np.ndarray, frequency_hz: float, cycles: int | None,
                     start_time_s: float | None, end_time_s: float | None, synchronize: bool,
                     synchronize_to: Any = None) -> _Window:
    h = _mean_step(t)
    if synchronize_to is not None:
        x = np.asarray(synchronize_to, dtype=float)
        if x.shape != t.shape:
            raise ValueError("synchronize_to must have one value per row of t")
    first = 0 if start_time_s is None else int(np.searchsorted(t, float(start_time_s) - _ROW_SNAP * h, side="left"))
    last = len(t) - 1 if end_time_s is None else int(np.searchsorted(t, float(end_time_s) + _ROW_SNAP * h,
                                                                       side="right")) - 1
    if first >= len(t) or last < first:
        raise ValueError(f"no rows from {start_time_s!r} s to {end_time_s!r} s")
    available = last - first + 1
    if cycles is not None and (int(cycles) != cycles or cycles < 1):
        raise ValueError("cycles must be a whole number of periods")
    iec = cycles is None
    periods = iec_window_periods(frequency_hz) if iec else int(cycles)
    f, note = float(frequency_hz), None
    if synchronize:
        est = _estimate_fundamental(t, x, first, available, h, frequency_hz, periods)
        if est is not None and abs(est - f) <= _SYNC_RANGE * f:
            f = est
        elif est is not None:
            note = (f"the fundamental estimated from the waveform ({est:g} Hz) is outside +-5 % of "
                    f"{f:g} Hz; the window is not synchronised")
        else:
            note = ("the fundamental could not be estimated from the waveform (less than two periods, or no "
                    "fundamental); the window is not synchronised")

    def rows_of(p: int) -> float:
        r = p / (f * h)
        return float(round(r)) if abs(r - round(r)) <= _ROW_SNAP else r

    if math.ceil(rows_of(periods) - _ROW_SNAP) > available:
        if not iec:
            raise ValueError(f"{periods} period(s) of {f:g} Hz from t = {t[first]:g} s go past the rows "
                             f"(the last at {t[last]:g} s)")
        fit = periods - 1
        while fit >= 1 and math.ceil(rows_of(fit) - _ROW_SNAP) > available:
            fit -= 1
        if fit < 1:
            raise ValueError(f"the rows from {t[first]:g} s to {t[last]:g} s hold less than one period of {f:g} Hz")
        short = (f"the range holds less than the {periods} periods of the window of IEC 61000-4-7; "
                 f"a rectangular window of {fit} whole period(s) is used")
        return _made(first, rows_of(fit), f, h, fit, False, short if note is None else f"{note}; {short}")
    return _made(first, rows_of(periods), f, h, periods, iec, note)


def _made(first: int, rows: float, f: float, h: float, periods: int, iec: bool, note: str | None) -> _Window:
    # A window of a whole number of rows is that many periods of the
    # fundamental of exactly those rows, so that its lines are the bins of
    # the DFT (an estimate within rounding of the rated frequency is that).
    if rows == round(rows):
        f = periods / (rows * h)
    return _Window(first, rows, f, periods, iec, note)


def _default_orders(window: _Window, h: float, orders: Sequence[int] | None) -> list[int]:
    if orders is None:
        per = 1.0 / (window.fundamental_hz * h)
        top = min(50, int(math.ceil(per / 2.0)) - 1)
        orders = range(1, top + 1)
    orders = [int(o) for o in orders]
    if any(o < 1 for o in orders):
        raise ValueError("orders are whole numbers from 1")
    return orders if 1 in orders else [1, *orders]


def _degrees(phasor: complex, floor: float) -> float:
    if abs(phasor) <= floor:
        return math.nan
    return _wrap_deg(math.degrees(cmath.phase(phasor)))


def _wrap_deg(deg: float) -> float:
    """An angle in [-180, 180) degrees."""
    return (deg + 180.0) % 360.0 - 180.0


def _rotate(lines: Mapping[int, complex], reference: complex | None) -> dict[int, complex]:
    """The lines referred to the fundamental of phase ``reference``
    (phi_h - h phi_ref), or as they are (reference None)."""
    if reference is None:
        return dict(lines)
    turn = cmath.exp(-1j * cmath.phase(reference))
    return {o: z * turn ** o for o, z in lines.items()}


def _phase_reference(phase_reference: str) -> str:
    if phase_reference not in ("window", "fundamental"):
        raise ValueError(f"phase_reference is 'window' or 'fundamental', not {phase_reference!r}")
    return phase_reference


def _no_fundamental(lines: Mapping[int, complex]) -> bool:
    """Whether the fundamental is at most the rounding of the largest order."""
    return abs(lines[1]) <= PHASE_RELATIVE_FLOOR * max(abs(z) for z in lines.values())


def _spectrum(lines: Mapping[int, complex], dc: float, window: dict[str, Any],
              phase_reference: str) -> dict[str, Any]:
    amps = {o: abs(z) for o, z in lines.items()}
    fund = amps[1]
    floor = PHASE_RELATIVE_FLOOR * max(amps.values())
    thd = math.nan if _no_fundamental(lines) else math.sqrt(sum(a * a for o, a in amps.items() if o >= 2)) / fund
    return {"fundamental": fund, "amplitudes": amps, "phases_deg": {o: _degrees(z, floor) for o, z in lines.items()},
            "phasors": dict(lines), "thd": thd, "dc": dc, "window": window, "phase_reference": phase_reference}


def harmonics(t: np.ndarray, x: np.ndarray, frequency_hz: float, *, orders: Sequence[int] | None = None,
              cycles: int | None = None, start_time_s: float | None = None, end_time_s: float | None = None,
              synchronize: bool = True, synchronize_to: np.ndarray | None = None,
              phase_reference: str = "window") -> dict[str, Any]:
    """Harmonics of x by IEC 61000-4-7: x(t) = dc + sum over h of
    sqrt(2) C_h sin(h w1 (t - t_win) + phi_h), phases leading positive and 0
    at the start of the window t_win.

    The window starts at the row at or after ``start_time_s`` (default the
    first row). By default it is rectangular and 10 periods of the
    fundamental long for a rated ``frequency_hz`` below 55 Hz, 12 from 55 Hz;
    ``cycles`` asks for another whole number of periods. With
    ``synchronize`` the fundamental w1 is estimated from x, or from
    ``synchronize_to`` (a waveform on the same rows, such as a voltage, for
    a current that is distorted or not steady), within +-5 % of
    ``frequency_hz`` (otherwise, or when it cannot be estimated,
    ``frequency_hz`` is kept and ``window["note"]`` says so), and the window
    is that many of its periods; without, it is ``frequency_hz``. A decaying
    level or a start from rest in the window moves the estimate: start the
    window where the waveform is steady, or pass ``synchronize_to`` or
    ``synchronize=False``. When the rows up to ``end_time_s`` (default the last
    row) are fewer than the default window, the window is the whole periods
    that fit and ``window["note"]`` says so (``window["iec"]`` false).

    ``amplitudes`` maps each order to its rms value C_h, ``phases_deg`` to
    phi_h in degrees in [-180, 180) (NaN for an amplitude at most 1e-9 of the
    largest), ``phasors`` to C_h e^{j phi_h}; ``thd`` is sqrt(sum of the
    squares of orders 2 and up) / the fundamental, ``dc`` the mean over the
    window (``thd`` is NaN when the fundamental is zero). With
    ``phase_reference="fundamental"`` the phases are phi_h - h phi_1, which
    do not depend on where the window starts (a zero fundamental is then a
    ``ValueError``). ``orders`` default to 1 up to 50 (or the highest below half the rows per
    period); interharmonics and orders not listed are left out of the THD."""
    phase_reference = _phase_reference(phase_reference)
    t = np.asarray(t, dtype=float)
    x = np.asarray(x, dtype=float)
    window = _harmonic_window(t, x, frequency_hz, cycles, start_time_s, end_time_s, synchronize, synchronize_to)
    h = _mean_step(t)
    orders = _default_orders(window, h, orders)
    dc, lines = _line(t, x, window.first, window.rows, window.fundamental_hz, h, orders)
    if phase_reference == "fundamental":
        if _no_fundamental(lines):
            raise ValueError("the fundamental is zero")
        lines = _rotate(lines, lines[1])
    return _spectrum(lines, dc, window.info(t, h), phase_reference)


def harmonic_sequences(t: np.ndarray, a: np.ndarray, b: np.ndarray, c: np.ndarray, frequency_hz: float, *,
                       orders: Sequence[int] | None = None, cycles: int | None = None,
                       start_time_s: float | None = None, end_time_s: float | None = None,
                       synchronize: bool = True, synchronize_to: np.ndarray | None = None,
                       phase_reference: str = "window") -> dict[str, Any]:
    """The harmonics of three phases over one window (that of ``harmonics``,
    with the fundamental estimated from phase a, or from ``synchronize_to``)
    and their symmetrical components per order.

    ``phases`` holds the result of ``harmonics`` for "a", "b" and "c";
    ``sequences`` maps each order to the "zero", "positive" and "negative"
    sequence (rms phasors C e^{j phi} of phase a, phases as in
    ``harmonics``): positive = (X_a + alpha X_b + alpha^2 X_c)/3 with
    alpha = e^{j 120 deg}. Of a balanced set whose phase b lags a by a third
    of a period, order h has phi_b = phi_a - h 120 deg: orders 1, 4, 7, 10,
    13, ... are positive sequence, 2, 5, 8, 11, ... negative and the
    multiples of 3 zero. With ``phase_reference="fundamental"`` every phase
    is referred to the fundamental of phase a (phi_h - h phi_a1), so that
    the sequences stay those of the waveforms (a zero fundamental of phase
    a is then a ``ValueError``; otherwise the ``thd`` of a phase without
    fundamental is NaN, as in ``harmonics``)."""
    phase_reference = _phase_reference(phase_reference)
    t = np.asarray(t, dtype=float)
    xs = [np.asarray(v, dtype=float) for v in (a, b, c)]
    window = _harmonic_window(t, xs[0], frequency_hz, cycles, start_time_s, end_time_s, synchronize,
                              synchronize_to)
    h = _mean_step(t)
    orders = _default_orders(window, h, orders)
    info = window.info(t, h)
    raw = [_line(t, x, window.first, window.rows, window.fundamental_hz, h, orders) for x in xs]
    reference = raw[0][1][1] if phase_reference == "fundamental" else None
    if reference is not None and _no_fundamental(raw[0][1]):
        raise ValueError("the fundamental is zero (phase a)")
    lines = [_rotate(r[1], reference) for r in raw]
    phases = {p: _spectrum(lines[k], raw[k][0], info, phase_reference) for k, p in enumerate("abc")}
    sequences = {o: _sequences(lines[0][o], lines[1][o], lines[2][o]) for o in orders}
    return {"phases": phases, "sequences": sequences, "window": info, "phase_reference": phase_reference}


def _stats(d: np.ndarray) -> dict[str, float]:
    return {"max_abs": float(np.max(np.abs(d))), "mean": float(np.mean(d)), "mean_abs": float(np.mean(np.abs(d))),
            "rms": float(np.sqrt(np.mean(d * d))), "rows": int(len(d))}


def difference(t: np.ndarray, x: np.ndarray, y: np.ndarray, *, t_y: np.ndarray | None = None,
               windows: Sequence[tuple[float, float]] | Mapping[str, tuple[float, float]] | None = None
               ) -> dict[str, Any]:
    """The difference x - y of two waveforms: its largest magnitude
    (``max_abs``), mean (``mean``, with its sign), mean magnitude
    (``mean_abs``) and rms (``rms``) over all rows of ``t``, and the same
    for each window (start, end) (both ends included; a mapping names the
    windows). y on another time axis ``t_y`` (a measurement, a run with
    another step) is interpolated linearly onto ``t``, which must lie
    within it."""
    t = np.asarray(t, dtype=float)
    x = np.asarray(x, dtype=float)
    y = np.asarray(y, dtype=float)
    if t_y is not None:
        t_y = np.asarray(t_y, dtype=float)
        if t[0] < t_y[0] - 1e-12 or t[-1] > t_y[-1] + 1e-12:
            raise ValueError("t lies outside the time axis of y")
        y = np.interp(t, t_y, y)
    if len(x) != len(t) or len(y) != len(t):
        raise ValueError("x and y need one value per row of t")
    d = x - y
    out: dict[str, Any] = _stats(d)
    if windows is not None:
        named = windows.items() if isinstance(windows, Mapping) else enumerate(windows)
        out["windows"] = {}
        for key, (a, b) in named:
            sel = (t >= a) & (t <= b)
            if not np.any(sel):
                raise ValueError(f"window {key} ({a}, {b}) holds no rows")
            out["windows"][key] = {"start_s": float(a), "end_s": float(b), **_stats(d[sel])}
    return out


def _rows_in(t: np.ndarray, start_time_s: float | None, end_time_s: float | None) -> np.ndarray:
    """The indices of the rows with start_time_s <= t <= end_time_s (both
    ends within 1e-9 of a step; an end left out is unbounded)."""
    h = _step(t)
    keep = np.ones(len(t), dtype=bool)
    if start_time_s is not None:
        keep &= t >= float(start_time_s) - 1e-9 * h
    if end_time_s is not None:
        keep &= t <= float(end_time_s) + 1e-9 * h
    return np.nonzero(keep)[0]


def _row_at_or_before(t: np.ndarray, time_s: float) -> int:
    h = _step(t)
    k = int(np.searchsorted(t, float(time_s) + 1e-9 * h, side="right")) - 1
    if k < 0:
        raise ValueError(f"t = {time_s:g} s is before the first row")
    return k


def nadir(t: np.ndarray, f: np.ndarray, start_time_s: float, *, direction: str = "down",
          end_time_s: float | None = None) -> dict[str, Any]:
    """The extreme of f after a disturbance at ``start_time_s``: with
    ``direction="down"`` its smallest value (the nadir of a frequency that
    falls), with ``"up"`` its largest (the zenith of one that rises), over
    the rows from ``start_time_s`` to ``end_time_s`` (default the last
    row). The extreme is refined by a parabola through its row and the two
    next to it (as the peak of ``step_response``) when both are in the
    window. ``value`` and ``time_s`` (absolute) are the extreme,
    ``change`` the extreme less the row at or before ``start_time_s``."""
    if direction not in ("down", "up"):
        raise ValueError('direction must be "down" or "up"')
    t = np.asarray(t, dtype=float)
    f = np.asarray(f, dtype=float)
    k0 = _row_at_or_before(t, start_time_s)
    rows = _rows_in(t, start_time_s, end_time_s)
    if len(rows) == 0:
        raise ValueError("no rows after start_time_s")
    w = f[rows]
    if not np.all(np.isfinite(w)) or not math.isfinite(float(f[k0])):
        raise ValueError("f is not finite after start_time_s")
    sign = -1.0 if direction == "down" else 1.0
    z = sign * w
    i = int(np.argmax(z))
    peak, t_peak = float(z[i]), float(t[rows[i]])
    if 0 < i < len(z) - 1:
        a, b, c = z[i - 1], z[i], z[i + 1]
        den = a - 2.0 * b + c
        if den < 0:
            off = 0.5 * (a - c) / den
            peak = float(b - 0.25 * (a - c) * off)
            t_peak = float(t[rows[i]] + off * (t[rows[i + 1]] - t[rows[i]]))
    value = sign * peak
    return {"value": value, "time_s": t_peak, "change": value - float(f[k0])}


def rocof(t: np.ndarray, f: np.ndarray, window_s: float, *, start_time_s: float | None = None,
          end_time_s: float | None = None) -> dict[str, Any]:
    """The rate of change of f over a moving window of ``window_s``:
    (f(t + w) - f(t)) / w for every window that starts at a row from
    ``start_time_s`` to ``end_time_s`` (default all rows) and ends at a row
    (``window_s`` must be a whole number of rows, ``ValueError``
    otherwise). ``value`` is the largest magnitude, ``rate`` its value with
    its sign and ``time_s`` the start of that window (the first, if two are
    equal); windows with a value that is not finite are left out."""
    t = np.asarray(t, dtype=float)
    f = np.asarray(f, dtype=float)
    h = _step(t)
    w = float(window_s)
    n = int(round(w / h)) if math.isfinite(w) else 0
    if not (math.isfinite(w) and w > 0 and n >= 1 and abs(n * h - w) <= 1e-6 * h):
        raise ValueError(f"the window of {window_s!r} s is not a whole number of rows of {h:g} s; choose a window "
                         "or time_step_s (times output_interval_steps) that divides it")
    starts = _rows_in(t, start_time_s, end_time_s)
    starts = starts[starts + n < len(t)]
    if len(starts) == 0:
        raise ValueError(f"no window of {w:g} s starts within the rows and ends at a row")
    rate = (f[starts + n] - f[starts]) / (t[starts + n] - t[starts])
    mag = np.where(np.isfinite(rate), np.abs(rate), -np.inf)
    i = int(np.argmax(mag))
    if not math.isfinite(float(mag[i])):
        raise ValueError("f is not finite in any window")
    return {"value": float(mag[i]), "rate": float(rate[i]), "time_s": float(t[starts[i]])}


def quasi_steady(t: np.ndarray, f: np.ndarray, start_time_s: float, end_time_s: float) -> float:
    """The mean of f over the rows from ``start_time_s`` to ``end_time_s``
    (both included): the quasi-steady value after a disturbance."""
    t = np.asarray(t, dtype=float)
    f = np.asarray(f, dtype=float)
    rows = _rows_in(t, start_time_s, end_time_s)
    if len(rows) == 0:
        raise ValueError(f"no rows from {start_time_s:g} s to {end_time_s:g} s")
    w = f[rows]
    if not np.all(np.isfinite(w)):
        raise ValueError(f"f is not finite from {start_time_s:g} s to {end_time_s:g} s")
    return float(np.mean(w))


@dataclass(frozen=True)
class FrequencyResponse:
    """Metrics of a frequency (or a speed) after a disturbance; times are
    counted from the disturbance, values are in the unit of the frequency.

    ``direction`` is ``"down"`` (the frequency falls: ``nadir`` is its
    smallest value) or ``"up"`` (it rises: ``nadir`` is its largest, the
    zenith); ``initial`` the row at or before the disturbance;
    ``nadir_time_s`` the time of the extreme; ``rocof_per_s`` the largest
    magnitude of the rate of change over the window of ``rocof`` and
    ``rocof_time_s`` the start of that window; ``quasi_steady`` the mean
    over the steady window (the last row without one); ``settling_time_s``
    the time from which the frequency stays within ``band`` of the target
    (``math.inf`` if the last row is outside; None without a band)."""

    direction: str
    initial: float
    nadir: float
    nadir_time_s: float
    rocof_per_s: float
    rocof_time_s: float
    quasi_steady: float
    settling_time_s: float | None


def frequency_response(t: np.ndarray, f: np.ndarray, start_time_s: float, *, rocof_window_s: float,
                       rocof_within_s: float | None = None, steady_window_s: tuple[float, float] | None = None,
                       band: float | None = None, target: float | None = None,
                       direction: str = "auto") -> FrequencyResponse:
    """The nadir (or zenith), RoCoF, quasi-steady value and settling time
    of a frequency after a disturbance at ``start_time_s``.

    The RoCoF is that of ``rocof`` over windows of ``rocof_window_s`` that
    start from the disturbance to ``rocof_within_s`` after it (default to
    the end). The quasi-steady value is the mean over ``steady_window_s``
    (start, end; absolute times) or the last row. The settling time (with
    ``band``) is that of ``settling_time`` to ``target`` (default the
    quasi-steady value). ``direction="auto"`` takes the side of the larger
    excursion from the initial value after the disturbance (``"down"`` when
    they are equal), so that a frequency that comes back to where it was,
    or a run that ends during a swing, still gives its nadir."""
    if direction not in ("auto", "down", "up"):
        raise ValueError('direction must be "auto", "down" or "up"')
    t = np.asarray(t, dtype=float)
    f = np.asarray(f, dtype=float)
    start = float(start_time_s)
    initial = float(f[_row_at_or_before(t, start)])
    if steady_window_s is None:
        steady = float(f[-1])
    else:
        a, b = steady_window_s
        steady = quasi_steady(t, f, a, b)
    if not (math.isfinite(initial) and math.isfinite(steady)):
        raise ValueError(f"the initial ({initial!r}) or quasi-steady ({steady!r}) value is not a finite number")
    if direction == "auto":
        after = f[_rows_in(t, start, None)]
        direction = "down" if initial - float(np.min(after)) >= float(np.max(after)) - initial else "up"
    low = nadir(t, f, start, direction=direction)
    end = None if rocof_within_s is None else start + float(rocof_within_s)
    rate = rocof(t, f, rocof_window_s, start_time_s=start, end_time_s=end)
    settle = None
    if band is not None:
        settle = settling_time(t, f, steady if target is None else float(target), float(band), start_time_s=start)
    return FrequencyResponse(direction=direction, initial=initial, nadir=low["value"],
                             nadir_time_s=low["time_s"] - start, rocof_per_s=rate["value"],
                             rocof_time_s=rate["time_s"] - start, quasi_steady=steady, settling_time_s=settle)


@dataclass(frozen=True)
class PoleSlips:
    """The pole slips of an angle against a reference angle: the crossings
    of their difference, unwrapped, through odd multiples of pi.

    ``count`` is the number of crossings, ``times_s`` their times
    (interpolated linearly between rows) and ``directions`` +1 for a
    crossing with the angle moving ahead of the reference, -1 behind;
    ``net`` is the sum of the directions, ``turns`` the change of the
    difference from the first to the last row over 2 pi, ``initial_rad``
    the difference at the first row (in [-pi, pi)) and ``largest_step_rad``
    the largest change of the difference from one row to the next (less the
    change of the reference given by ``reference_change_rad``)."""

    count: int
    times_s: tuple[float, ...]
    directions: tuple[int, ...]
    net: int
    turns: float
    initial_rad: float
    largest_step_rad: float


def _wrap(x: np.ndarray) -> np.ndarray:
    """x in [-pi, pi)."""
    return np.remainder(x + math.pi, 2.0 * math.pi) - math.pi


def pole_slips(t: np.ndarray, angle: np.ndarray, reference: np.ndarray | None = None, *,
               frequency_hz: float | None = None, reference_angle_rad: float = 0.0,
               reference_change_rad: np.ndarray | None = None, start_time_s: float | None = None,
               end_time_s: float | None = None, max_step_rad: float = math.pi / 2) -> PoleSlips:
    """The pole slips of ``angle`` (rad, such as the signal
    ``<converter>.theta``) against ``reference``: an angle per row (rad,
    such as ``theta`` of a ``pll`` at a remote bus), or, with
    ``frequency_hz``, the angle 2 pi f t + ``reference_angle_rad`` of a
    source of that frequency. The reference is chosen by the user: the
    angle of the converter alone does not say whether it has slipped. With
    ``frequency_hz``, ``reference_change_rad`` (rad per row, not wrapped)
    adds the changes of the angle of the source (phase jumps, changes of
    frequency): it is taken as it is, so that a jump of the source larger
    than ``max_step_rad`` can be judged (the angle of the converter does not
    jump with it).

    The difference angle - reference is unwrapped from the first row from
    ``start_time_s`` to the last up to ``end_time_s``, and a slip is a
    crossing of an odd multiple of pi (both are angles of the cosine, so
    that their difference in the steady state is the angle between the two
    voltages, well within +-pi). The unwrapping assumes that the difference
    changes by less than pi from one row to the next; a change above
    ``max_step_rad`` (a quarter of a turn by default) cannot be told from
    one the other way round and raises ValueError, as does an angle that
    is not finite."""
    t = np.asarray(t, dtype=float)
    angle = np.asarray(angle, dtype=float)
    if (reference is None) == (frequency_hz is None):
        raise ValueError("give either reference (an angle per row) or frequency_hz")
    if reference is None:
        ref = 2.0 * math.pi * float(frequency_hz) * t + float(reference_angle_rad)
    else:
        ref = np.asarray(reference, dtype=float)
    change = np.zeros(len(t)) if reference_change_rad is None else np.asarray(reference_change_rad, dtype=float)
    if reference_change_rad is not None and reference is not None:
        raise ValueError("reference_change_rad goes with frequency_hz, not with a reference per row")
    if len(angle) != len(t) or len(ref) != len(t) or len(change) != len(t):
        raise ValueError("angle and reference need one value per row of t")
    if not (math.isfinite(float(max_step_rad)) and 0 < float(max_step_rad) < math.pi):
        raise ValueError("max_step_rad must be above 0 and below pi")
    rows = _rows_in(t, start_time_s, end_time_s)
    if len(rows) == 0:
        raise ValueError("no rows in the window")
    tt = t[rows]
    d = angle[rows] - ref[rows]
    dc = change[rows]
    bad = np.nonzero(~np.isfinite(d) | ~np.isfinite(dc))[0]
    if len(bad):
        raise ValueError(f"the angle or the reference is not finite at t = {tt[bad[0]]:g} s")
    d = _wrap(d)
    steps = _wrap(np.diff(d))
    largest = float(np.max(np.abs(steps))) if len(steps) else 0.0
    if largest > max_step_rad:
        k = int(np.argmax(np.abs(steps)))
        raise ValueError(f"the difference of the angles changes by {steps[k]:.4g} rad from t = {tt[k]:g} s to "
                         f"{tt[k + 1]:g} s, more than {max_step_rad:.4g} rad: a slip cannot be told from a turn the "
                         "other way; give rows closer in time (output_interval_steps) or check the reference")
    # The difference at the first row less the change of the reference there (the window
    # may start after a jump or a change of frequency), then the steps of the difference
    # without it and the change of the reference since the first row.
    d0 = float(_wrap(np.array([d[0] - dc[0]]))[0])
    delta = d0 + np.concatenate(([0.0], np.cumsum(steps))) - (dc - dc[0])
    index = np.floor((delta + math.pi) / (2.0 * math.pi))
    times: list[float] = []
    directions: list[int] = []
    for i in np.nonzero(np.diff(index))[0] + 1:
        n0, n1 = int(index[i - 1]), int(index[i])
        ks = range(n0, n1) if n1 > n0 else range(n0 - 1, n1 - 1, -1)
        for k in ks:
            level = (2 * k + 1) * math.pi
            a, b = delta[i - 1], delta[i]
            times.append(float(tt[i - 1] + (level - a) / (b - a) * (tt[i] - tt[i - 1])))
            directions.append(1 if n1 > n0 else -1)
    return PoleSlips(count=len(times), times_s=tuple(times), directions=tuple(directions), net=int(sum(directions)),
                     turns=float((delta[-1] - delta[0]) / (2.0 * math.pi)), initial_rad=d0,
                     largest_step_rad=largest)
