"""The impedance of a device with its controls, measured in the time domain:
small sinusoidal perturbations at its terminals, one frequency (or a few) at
a time, and the DFT of the response.

    from openkeito import impedance
    z = impedance.measure("device.json", "poi", ["PV1"], frequencies_hz=impedance.frequency_grid(10, 1000, 40),
                          jobs=4, out="z")
    z.sequence_table()        # Z1, Z2 of the device and of the network (ohm, degrees), as scan.csv
    z.device_admittance       # (n, 2, 2): the dq admittance matrix at z.frequencies_hz (S)

The device (the components named in ``device``) is moved from ``bus`` to a
bus of its own, ``<name>_dev``, joined to ``bus`` by one source per phase:
with ``injection="voltage"`` (the default) a `controlled_voltage_source` in
series that carries the perturbation, with ``injection="current"`` a
voltage source of 0 V (an ammeter) and `current_source`s from ``gnd`` into
``bus`` that carry it. The perturbation is a sinusoid in the
rotating frame of the fundamental (the d or the q axis, frame angle
2 pi f1 t + the angle of the voltage at ``bus``): each frequency is run
twice, once on each axis, and the two independent responses give the 2 x 2
matrices in the dq frame, Y = I V^-1 of the device (current into the
device) and Z of the network at ``bus`` [Francis et al. 2011; Wen et al.
2016]. The sequence impedances follow from the dq matrices [Rygg et al.
2016; Sun 2009]: Z1 at f is that of the positive-sequence component at f
(dq frequency f - f1), Z2 that of the negative-sequence component at f (dq
frequency f + f1), each the inverse of the direct admittance term, as
measured with an ideal voltage at the coupled frequency. The equations are
in docs/numerical-method.md ("Impedance by perturbation"), the use in
docs/python.md ("Impedance by perturbation").

The runs are independent and go through ``openkeito.run_batch``: they give
the same result, bit for bit, for any number of jobs. Every run lasts
``settle_s`` (the transient of the start of the perturbation decays) plus
``window_s`` (the DFT window). Frequencies are rounded to multiples of
1 / ``window_s`` in the dq frame, so that the window holds a whole number of
periods of every component; the fundamental must be one too.
"""

from __future__ import annotations

import cmath
import copy
import csv
import importlib.util
import io
import json
import math
import os
import re
import warnings
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import numpy as np

import openkeito

__all__ = [
    "ImpedanceResult",
    "ImpedanceWarning",
    "frequency_grid",
    "generalized_nyquist",
    "measure",
    "rl_dq",
    "sequence_from_dq",
    "stability_frequencies",
]

PHASES = ("a", "b", "c")
SHIFT = {"a": 0.0, "b": -2.0 * math.pi / 3.0, "c": 2.0 * math.pi / 3.0}
FORMAT = "openkeito-impedance"
VERSION = "0.1"


class ImpedanceWarning(UserWarning):
    """A measurement or a criterion whose result is in doubt: the runs had
    not reached a periodic steady state over the window, or the frequencies
    of the generalized Nyquist criterion are too sparse."""


def frequency_grid(start_hz: float, stop_hz: float, points: int, spacing: str = "log") -> list[float]:
    """``points`` frequencies from ``start_hz`` to ``stop_hz``, evenly
    (``"linear"``) or logarithmically (``"log"``, the default) spaced, as
    the frequency scan spaces them."""
    if points < 1 or start_hz <= 0.0 or stop_hz < start_hz:
        raise ValueError("need 0 < start_hz <= stop_hz and points >= 1")
    if points == 1:
        return [float(start_hz)]
    if spacing == "linear":
        return [float(x) for x in np.linspace(start_hz, stop_hz, points)]
    if spacing == "log":
        return [float(x) for x in np.geomspace(start_hz, stop_hz, points)]
    raise ValueError(f'spacing is "linear" or "log", not {spacing!r}')


def stability_frequencies(time_step_s: float, fundamental_hz: float, *, resolution_hz: float = 1.0,
                          dense_to_hz: float = 200.0, points: int = 60) -> list[float]:
    """dq frequencies for the generalized Nyquist criterion: every multiple
    of ``resolution_hz`` up to ``dense_to_hz`` (where the loops of the
    controls act), then ``points`` logarithmically spaced up to the highest
    frequency the time step allows (the phase quantities below 0.45 / h),
    rounded to the resolution."""
    top = 0.45 / time_step_s - fundamental_hz
    n = int(round(dense_to_hz / resolution_hz))
    dense = [k * resolution_hz for k in range(1, n + 1)]
    if top <= dense[-1] * 1.01:
        return [f for f in dense if f < top]
    sparse = np.geomspace(dense[-1], top, points + 1)[1:]
    ks = sorted({int(round(f / resolution_hz)) for f in sparse} - {n})
    return dense + [k * resolution_hz for k in ks if k * resolution_hz < top]


def _conj_at(matrix: np.ndarray, signed: bool) -> np.ndarray:
    return np.conj(matrix) if signed else matrix


def sequence_from_dq(m_pos: np.ndarray, m_neg: np.ndarray) -> tuple[complex, complex]:
    """The direct sequence terms (positive at f, negative at f) of a real dq
    transfer matrix: ``m_pos`` is the matrix at the dq frequency f - f1
    (signed: the conjugate of the matrix at |f - f1| when f < f1), ``m_neg``
    the matrix at f + f1. Positive: (Mdd + Mqq)/2 + j (Mqd - Mdq)/2 of
    ``m_pos``; negative: (Mdd + Mqq)/2 - j (Mqd - Mdq)/2 of ``m_neg``
    [Harnefors 2007; Rygg et al. 2016]."""
    p = 0.5 * (m_pos[0, 0] + m_pos[1, 1]) + 0.5j * (m_pos[1, 0] - m_pos[0, 1])
    n = 0.5 * (m_neg[0, 0] + m_neg[1, 1]) - 0.5j * (m_neg[1, 0] - m_neg[0, 1])
    return complex(p), complex(n)


def rl_dq(frequencies_hz: Sequence[float], resistance_ohm: float, inductance_h: float,
          fundamental_hz: float) -> np.ndarray:
    """The dq impedance matrices (n, 2, 2) of a balanced series R-L at the
    dq frequencies: [[R + sL, -w1 L], [w1 L, R + sL]], s = j 2 pi f."""
    s = 2j * math.pi * np.asarray(frequencies_hz, dtype=float)
    x1 = 2.0 * math.pi * fundamental_hz * inductance_h
    z = np.zeros((len(s), 2, 2), dtype=complex)
    z[:, 0, 0] = z[:, 1, 1] = resistance_ohm + s * inductance_h
    z[:, 0, 1] = -x1
    z[:, 1, 0] = x1
    return z


def generalized_nyquist(frequencies_hz: Sequence[float], device_admittance: np.ndarray,
                        network_impedance: np.ndarray) -> dict[str, Any]:
    """The generalized Nyquist criterion for the device on the network
    [MacFarlane and Postlethwaite 1977; Belkhayat 1997]:
    the loop L = Z_network Y_device (dq frame) at the dq frequencies
    (ascending, from near 0). With the device stable on an ideal voltage and
    the network stable on its own, the two together are stable when
    det(I + L(s)) has no zero in the right half plane: when its curve for
    s = j w, w from -inf to inf, does not encircle the origin.

    The curve for w < 0 is the mirror image of that for w > 0 (the dq
    matrices are real transfer functions), so it is continuous through w = 0,
    and it is closed at the highest frequency with each factor 1 + lambda_i
    of det(I + L) (lambda_i the eigenvalues of L) through the right half
    plane, where each must lie there (as for a converter whose admittance is
    inductive or set by the delay of its controls; ``ValueError``
    otherwise). The frequencies must start near 0 and be dense enough that
    the angle of det(I + L) moves by less than pi from one to the next: an
    ``ImpedanceWarning`` says when a step of the angle exceeds 3 pi/4, or
    pi/2 where the chord between the two frequencies passes nearer the
    origin than the median of |det(I + L)| (the unwrapping may then have
    taken a turn the wrong way; a large step far from the origin, as at the
    weakly damped pole of a grid-forming converter, is not in doubt), or when det(I + L)
    at the first frequency is more than pi/4 from the real axis (it is real
    at 0, so the first frequency is not near 0).

    Returns ``encirclements`` (clockwise, over the whole axis: the number of
    zeros of det(I + L) in the right half plane; 0 is stable), ``margin``
    (the smallest distance of an eigenvalue of L from -1),
    ``margin_frequency_hz``, ``eigenvalues`` (n, 2), ``determinant``,
    ``largest_step_rad`` (the largest change of the angle of det(I + L)
    between two frequencies) and ``start_offset_rad`` (the angle of
    det(I + L) at the first frequency from the real axis)."""
    f = np.asarray(frequencies_hz, dtype=float)
    y = np.asarray(device_admittance, dtype=complex)
    z = np.asarray(network_impedance, dtype=complex)
    if len(f) < 2 or np.any(np.diff(f) <= 0):
        raise ValueError("need ascending frequencies, at least 2")
    loop = np.einsum("nij,njk->nik", z, y)
    det = np.linalg.det(np.eye(2)[None, :, :] + loop)
    eig = np.linalg.eigvals(loop)
    last = 1.0 + eig[-1]
    if np.any(last.real <= 0.0):
        raise ValueError("an eigenvalue of L is left of -1 at the highest frequency: measure higher")
    angles = np.unwrap(np.angle(det))
    steps = np.abs(np.diff(angles))
    step = float(np.max(steps))
    offset = float(min(abs(angles[0] % math.pi), math.pi - abs(angles[0] % math.pi)))
    # The distance of the origin from the chord between two neighbours: a
    # large step far from the origin (the loop of a weakly damped pole) is
    # no doubt, one where the chord passes nearer the origin than the curve
    # is at half of the frequencies is.
    chord = det[1:] - det[:-1]
    length2 = np.abs(chord) ** 2
    t = np.clip(np.divide(-(np.conj(chord) * det[:-1]).real, length2, out=np.zeros(len(chord)),
                          where=length2 > 0.0), 0.0, 1.0)
    passing = np.abs(det[:-1] + t * chord)
    doubtful = (steps > 3.0 * math.pi / 4.0) | ((steps > math.pi / 2.0) & (passing < np.median(np.abs(det))))
    if np.any(doubtful):
        k = int(np.argmax(np.where(doubtful, steps, -1.0)))
        warnings.warn(f"the angle of det(I + Z Y) changes by {steps[k]:.3g} rad from {float(f[k])!r} to "
                      f"{float(f[k + 1])!r} Hz, passing {passing[k]:.3g} from the origin: measure more densely "
                      "there (the count may be wrong)", ImpedanceWarning, stacklevel=2)
    if offset > math.pi / 4:
        warnings.warn(f"det(I + Z Y) at the first frequency, {f[0]!r} Hz, is {offset:.3g} rad from the real axis: "
                      "start nearer 0 (the count may be wrong)", ImpedanceWarning, stacklevel=2)
    # w from -wmax to wmax changes the angle by twice angles[-1] - r0 (r0 the
    # angle of the real axis that det(I + L) starts at, w = 0), and the
    # closing from wmax to -wmax, each factor through the right half plane,
    # by -2 (the sum of the angles of 1 + lambda_i at wmax).
    r0 = 0.0 if abs(angles[0]) <= math.pi / 2 else math.copysign(math.pi, angles[0])
    turns = (angles[-1] - r0 - float(np.sum(np.angle(last)))) / math.pi
    distance = np.abs(eig + 1.0)
    k = int(np.unravel_index(np.argmin(distance), distance.shape)[0])
    return {"encirclements": -int(round(turns)), "turns": float(-turns), "margin": float(np.min(distance)),
            "margin_frequency_hz": float(f[k]), "eigenvalues": eig, "determinant": det,
            "largest_step_rad": step, "start_offset_rad": offset}


@dataclass
class ImpedanceResult:
    """The measured matrices and the settings that gave them.

    ``frequencies_hz`` are the dq frequencies (> 0, ascending) at which the
    2 x 2 matrices are known: ``device_admittance`` (S; current into the
    device per voltage at its terminals) and ``network_impedance`` (ohm; the
    network at ``bus`` without the device), both in the frame of the
    fundamental with the d axis on the voltage at ``bus``. ``requested`` are
    the frequencies of the sequence table (Hz, as asked and as rounded).
    ``condition`` holds the condition numbers of the voltage matrices,
    ``drift`` the difference of the admittance matrices from the first and
    the second half of the window, relative to its norm (the runs are in a
    periodic steady state when it is small; NaN below 2 / ``window_s``,
    where a half holds less than one period; ``unsteady_frequencies_hz``
    lists those above ``settings["steady_tolerance"]``)."""

    fundamental_hz: float
    frequencies_hz: np.ndarray
    device_admittance: np.ndarray
    network_impedance: np.ndarray
    sequence_frequencies_hz: list[float]
    sequences: tuple[str, ...]
    settings: dict[str, Any]
    warnings: dict[str, int] = field(default_factory=dict)
    condition: np.ndarray | None = None
    drift: np.ndarray | None = None

    @property
    def unsteady_frequencies_hz(self) -> list[float]:
        """The dq frequencies whose drift is above the tolerance."""
        tol = self.settings.get("steady_tolerance")
        if self.drift is None or tol is None:
            return []
        return [float(f) for f, d in zip(self.frequencies_hz, self.drift) if d > tol]

    def _index(self, f_dq: float) -> int:
        k = int(np.argmin(np.abs(self.frequencies_hz - abs(f_dq))))
        if abs(self.frequencies_hz[k] - abs(f_dq)) > 1e-6 * max(1.0, abs(f_dq)):
            raise KeyError(f"no measurement at the dq frequency {abs(f_dq)!r} Hz")
        return k

    def device_dq(self, f_dq: float) -> np.ndarray:
        """The device admittance matrix at a signed dq frequency."""
        return _conj_at(self.device_admittance[self._index(f_dq)], f_dq < 0)

    def network_dq(self, f_dq: float) -> np.ndarray:
        """The network impedance matrix at a signed dq frequency."""
        return _conj_at(self.network_impedance[self._index(f_dq)], f_dq < 0)

    def device_impedance(self, f_hz: float, sequence: str = "positive") -> complex:
        """The sequence impedance of the device at ``f_hz`` (ohm): the
        inverse of the direct admittance term."""
        y = self._sequence(self.device_dq, f_hz, sequence)
        return complex(1.0 / y) if y != 0 else complex("inf")

    def network_sequence_impedance(self, f_hz: float, sequence: str = "positive") -> complex:
        """The direct sequence term of the network impedance at ``f_hz``."""
        return self._sequence(self.network_dq, f_hz, sequence)

    def _sequence(self, get: Callable[[float], np.ndarray], f_hz: float, sequence: str) -> complex:
        f1 = self.fundamental_hz
        if sequence == "positive":
            return sequence_from_dq(get(f_hz - f1), np.eye(2))[0]
        if sequence == "negative":
            return sequence_from_dq(np.eye(2), get(f_hz + f1))[1]
        raise ValueError(f'sequence is "positive" or "negative", not {sequence!r}')

    def sequence_rows(self) -> list[dict[str, float]]:
        rows = []
        for f in self.sequence_frequencies_hz:
            row: dict[str, float] = {"frequency_hz": f}
            for seq, tag in (("positive", "1"), ("negative", "2")):
                if seq not in self.sequences:
                    continue
                if seq == "positive" and abs(f - self.fundamental_hz) < 1e-9:
                    continue
                zd = self.device_impedance(f, seq)
                zn = self.network_sequence_impedance(f, seq)
                row[f"Z{tag}mag(device)"] = abs(zd)
                row[f"Z{tag}deg(device)"] = math.degrees(cmath.phase(zd))
                row[f"Z{tag}mag(network)"] = abs(zn)
                row[f"Z{tag}deg(network)"] = math.degrees(cmath.phase(zn))
            rows.append(row)
        return rows

    def sequence_table(self) -> str:
        """The sequence impedances as CSV (``impedance.csv``): frequency_hz,
        Z1mag(device), Z1deg(device), Z2mag(device), Z2deg(device) and the
        same for the network, in ohm and degrees (empty where a frequency
        has no value, as Z1 at the fundamental)."""
        cols = ["frequency_hz"]
        for tag in ("1", "2"):
            if ("positive" if tag == "1" else "negative") in self.sequences:
                cols += [f"Z{tag}mag(device)", f"Z{tag}deg(device)", f"Z{tag}mag(network)",
                         f"Z{tag}deg(network)"]
        return _csv(cols, self.sequence_rows())

    def dq_table(self) -> str:
        """The dq matrices as CSV (``impedance_dq.csv``): frequency_hz (dq),
        the real and imaginary parts of Ydd ... Yqq of the device (S) and of
        Zdd ... Zqq of the network (ohm)."""
        cols = ["frequency_hz"]
        names = ("dd", "dq", "qd", "qq")
        for what, sym in (("device", "Y"), ("network", "Z")):
            for n in names:
                cols += [f"{sym}{n}_re({what})", f"{sym}{n}_im({what})"]
        rows = []
        for k, f in enumerate(self.frequencies_hz):
            row = {"frequency_hz": float(f)}
            for what, sym, m in (("device", "Y", self.device_admittance[k]),
                                 ("network", "Z", self.network_impedance[k])):
                for n, (i, j) in zip(names, ((0, 0), (0, 1), (1, 0), (1, 1))):
                    row[f"{sym}{n}_re({what})"] = float(m[i, j].real)
                    row[f"{sym}{n}_im({what})"] = float(m[i, j].imag)
            rows.append(row)
        return _csv(cols, rows)

    def to_json(self) -> str:
        doc = {"format": FORMAT, "version": VERSION, "fundamental_hz": self.fundamental_hz,
               "settings": self.settings, "warnings": self.warnings,
               "frequencies_hz": [float(f) for f in self.frequencies_hz],
               "sequence_frequencies_hz": self.sequence_frequencies_hz,
               "condition": None if self.condition is None else [float(c) for c in self.condition],
               "drift": None if self.drift is None else [None if math.isnan(d) else float(d) for d in self.drift]}
        return json.dumps(doc, indent=2) + "\n"

    def plot(self, path: str | os.PathLike | None = None, *, title: str | None = None):
        """A Bode plot of the sequence impedances of the device and the
        network (needs matplotlib). With ``path`` the figure is drawn
        without pyplot (the backend of the process is left as it is) and
        saved there; without it, it is a figure of pyplot. Returns the
        figure."""
        if path is not None:
            from matplotlib.backends.backend_agg import FigureCanvasAgg
            from matplotlib.figure import Figure

            fig = Figure(figsize=(6.4, 5.6))
            FigureCanvasAgg(fig)
        else:
            import matplotlib.pyplot as plt

            fig = plt.figure(figsize=(6.4, 5.6))
        ax_m, ax_a = fig.subplots(2, 1, sharex=True)

        rows = self.sequence_rows()
        if not any(len(r) > 1 for r in rows):
            # No sequence impedance asked for: the elements of the dq
            # admittance of the device.
            f = self.frequencies_hz
            for n, (i, j) in zip(("dd", "dq", "qd", "qq"), ((0, 0), (0, 1), (1, 0), (1, 1))):
                y = self.device_admittance[:, i, j]
                ax_m.loglog(f, np.abs(y), marker=".", ms=3, label=f"Y{n} device")
                ax_a.semilogx(f, np.degrees(np.angle(y)), marker=".", ms=3, label=f"Y{n} device")
            ax_m.set_ylabel("|Y| (S)")
            ax_a.set_xlabel("frequency in the dq frame (Hz)")
            rows = []
        else:
            ax_m.set_ylabel("|Z| (ohm)")
            ax_a.set_xlabel("frequency (Hz)")
        styles = {("1", "device"): ("C0", "-"), ("2", "device"): ("C1", "-"),
                  ("1", "network"): ("C0", ":"), ("2", "network"): ("C1", ":")}
        for (tag, what), (color, ls) in styles.items():
            key = f"Z{tag}mag({what})"
            pts = [(r["frequency_hz"], r[key], r[f"Z{tag}deg({what})"]) for r in rows if key in r]
            if not pts:
                continue
            f, m, a = (np.array(x) for x in zip(*pts))
            label = f"Z{tag} {what}"
            ax_m.loglog(f, m, color=color, ls=ls, marker=".", ms=3, label=label)
            ax_a.semilogx(f, a, color=color, ls=ls, marker=".", ms=3, label=label)
        ax_a.set_ylabel("angle (deg)")
        ax_a.set_ylim(-180, 180)
        ax_a.set_yticks(range(-180, 181, 90))
        for ax in (ax_m, ax_a):
            ax.grid(True, which="both", alpha=0.3)
        ax_m.legend(fontsize="small")
        if title:
            ax_m.set_title(title)
        fig.tight_layout()
        if path is not None:
            fig.savefig(path, dpi=150)
        return fig

    def write(self, out: str | os.PathLike, *, force: bool = False, plot: bool = True) -> None:
        """Writes impedance.csv, impedance_dq.csv, impedance.json and (with
        matplotlib, when ``plot``) impedance.png into ``out``."""
        out = Path(out)
        out.mkdir(parents=True, exist_ok=True)
        names = ["impedance.csv", "impedance_dq.csv", "impedance.json", "impedance.png"]
        if not force and any((out / n).exists() for n in names):
            raise FileExistsError(f"{out} already holds an impedance result; pass force=True or another out")
        (out / "impedance.csv").write_text(self.sequence_table(), encoding="utf-8", newline="\n")
        (out / "impedance_dq.csv").write_text(self.dq_table(), encoding="utf-8", newline="\n")
        (out / "impedance.json").write_text(self.to_json(), encoding="utf-8", newline="\n")
        if plot and importlib.util.find_spec("matplotlib") is not None:
            self.plot(out / "impedance.png")


def _csv(cols: list[str], rows: list[Mapping[str, float]]) -> str:
    buf = io.StringIO()
    w = csv.writer(buf, lineterminator="\n")
    w.writerow(cols)
    for r in rows:
        w.writerow(["" if c not in r else repr(float(r[c])) for c in cols])
    return buf.getvalue()


# --- building the runs ------------------------------------------------------


def _load(model: Any) -> dict[str, Any]:
    return json.loads(openkeito._model_text(model))


def _version(version: Any) -> tuple[int, ...]:
    try:
        return tuple(int(x) for x in str(version).split("."))
    except ValueError:
        return ()


def _fundamental(model: Mapping[str, Any]) -> float | None:
    for c in model.get("components", []):
        if c.get("type") in ("three_phase_source", "three_phase_current_source") and "frequency_hz" in c:
            return float(c["frequency_hz"])
    for c in model.get("components", []):
        if "rated_frequency_hz" in c:
            return float(c["rated_frequency_hz"])
    return None


def _move(value: Any, bus: str, new: str, *, bus_key: bool) -> Any:
    """``value`` with the bus ``bus`` (under a key that names buses) and its
    phase nodes ``bus.a`` ... renamed to ``new``."""
    if isinstance(value, str):
        if bus_key and value == bus:
            return new
        for p in PHASES:
            if value == f"{bus}.{p}":
                return f"{new}.{p}"
        return value
    if isinstance(value, list):
        return [_move(v, bus, new, bus_key=bus_key) for v in value]
    if isinstance(value, dict):
        return {k: (v if k == "name" else _move(v, bus, new, bus_key=bus_key or "bus" in k)) for k, v in
                value.items()}
    return value


def _names(model: Mapping[str, Any]) -> set[str]:
    names = {c.get("name") for c in model.get("components", [])}
    names |= {c.get("name") for c in model.get("controls", [])}
    for c in model.get("components", []):
        for key in ("bus", "buses"):
            value = c.get(key)
            for b in ([value] if isinstance(value, str) else value or []):
                if isinstance(b, str):
                    names.add(b)
    return {n for n in names if isinstance(n, str)}


_TOKEN = re.compile(r"[A-Za-z0-9_.\-]+")


def _references(value: Any) -> set[str]:
    """The names that ``value`` (a component or a control block) may refer
    to: every word of its strings (but its name and type) and each prefix
    of it before a dot (the signal ``v.a`` is of the block ``v``)."""
    out: set[str] = set()
    if isinstance(value, str):
        for token in _TOKEN.findall(value):
            parts = token.split(".")
            out |= {".".join(parts[:i]) for i in range(1, len(parts) + 1)}
    elif isinstance(value, list):
        for v in value:
            out |= _references(v)
    elif isinstance(value, dict):
        for k, v in value.items():
            if k not in ("name", "type"):
                out |= _references(v)
    return out


def _controls_of(model: Mapping[str, Any], device: Sequence[str]) -> set[str]:
    """The control blocks whose signals reach a component of the device,
    directly or through other blocks."""
    blocks = {c.get("name"): c for c in model.get("controls", []) if isinstance(c.get("name"), str)}
    todo = set()
    for c in model.get("components", []):
        if c.get("name") in device:
            todo |= _references(c) & blocks.keys()
    used: set[str] = set()
    while todo:
        name = todo.pop()
        used.add(name)
        todo |= (_references(blocks[name]) & blocks.keys()) - used
    return used


@dataclass
class _Setup:
    model: dict[str, Any]
    bus: str
    device_bus: str
    name: str
    injection: str
    fundamental_hz: float
    h: float


def _base(model: Any, bus: str, device: Iterable[str], injection: str, name: str, settle_s: float,
          window_s: float, time_step_s: float | None, fundamental_hz: float | None) -> _Setup:
    m = _load(model)
    if not isinstance(m.get("components"), list):
        raise ValueError("the model has no list of components")
    device = list(device)
    names = {c.get("name") for c in m["components"]}
    missing = [d for d in device if d not in names]
    if missing:
        raise ValueError(f"the model has no component(s) {', '.join(missing)}")
    if not device:
        raise ValueError("name at least one component of the device")
    taken = _names(m)
    if bus not in taken:
        raise ValueError(f"the model has no bus {bus!r}")
    device_bus = f"{name}_dev"
    ours = {device_bus, *(f"{name}_{p}" for p in PHASES)}
    clash = sorted(n for n in taken if n in ours or n.startswith(f"{name}_"))
    if clash:
        raise ValueError(f"the model already uses the name(s) {', '.join(clash)}; pass another name=")
    if injection not in ("voltage", "current"):
        raise ValueError(f'injection is "voltage" or "current", not {injection!r}')
    f1 = fundamental_hz if fundamental_hz is not None else _fundamental(m)
    if f1 is None:
        raise ValueError("the fundamental frequency is not known from the model; pass fundamental_hz=")
    sim = m.setdefault("simulation", {})
    if time_step_s is not None:
        sim["time_step_s"] = float(time_step_s)
    if "time_step_s" not in sim:
        raise ValueError("the simulation needs time_step_s")
    h = float(sim["time_step_s"])
    for what, value in (("window_s", window_s), ("1/fundamental", 1.0 / f1)):
        rows = value / h
        if abs(rows - round(rows)) > 1e-6 * max(1.0, rows):
            raise ValueError(f"{what} = {value!r} s is not a whole number of time steps ({h!r} s)")
    cycles = window_s * f1
    if abs(cycles - round(cycles)) > 1e-9 * max(1.0, cycles):
        raise ValueError(f"window_s = {window_s!r} s is not a whole number of periods of {f1!r} Hz")
    sim["end_time_s"] = settle_s + window_s
    sim.pop("output_interval_steps", None)
    m.pop("frequency_scan", None)

    comps = []
    for c in m["components"]:
        if c.get("name") in device:
            c = _move(c, bus, device_bus, bus_key=False)
        comps.append(c)
    m["components"] = comps
    # Measurements of the bus in the controls of the device follow it; those
    # of the rest of the model stay at the bus.
    used = _controls_of(m, device)
    m["controls"] = [_move(c, bus, device_bus, bus_key=False) if c.get("type") in (
        "measurement", "three_phase_measurement") and c.get("name") in used else c for c in m.get("controls", [])]
    for p in PHASES:
        if injection == "voltage":
            m["components"].append({"type": "controlled_voltage_source", "name": f"{name}_{p}",
                                    "nodes": [f"{bus}.{p}", f"{device_bus}.{p}"], "signal": f"{name}_{p}_v",
                                    "steady_state": {"voltage_rms_v": 0.0, "angle_deg": 0.0}})
        else:
            # An ammeter; the current sources of the perturbation are added
            # per run (_with_tones).
            m["components"].append({"type": "voltage_source", "name": f"{name}_{p}",
                                    "nodes": [f"{bus}.{p}", f"{device_bus}.{p}"],
                                    "waveform": {"type": "dc", "value": 0.0}})
    outputs = [{"type": "bus_voltage", "bus": bus}, {"type": "bus_voltage", "bus": device_bus}]
    outputs += [{"type": "branch_current", "component": f"{name}_{p}"} for p in PHASES]
    m["outputs"] = outputs
    return _Setup(model=m, bus=bus, device_bus=device_bus, name=name, injection=injection,
                  fundamental_hz=float(f1), h=h)


def _terms(setup: _Setup, tones: Sequence[tuple[float, float, float]], axis: str, theta0: float,
           phase: str) -> list[tuple[str, float, float, float]]:
    """The sinusoids of one phase of the perturbation: for each tone (dq
    frequency fd, amplitude A, phase phi), A cos(2 pi fd t + phi) on the d or
    the q axis of the frame theta = 2 pi f1 t + theta0 is, in the phase,
    (A/2) cos((w1 + wd) t + theta0 + shift + phi + q) + (A/2) cos((w1 - wd) t
    + theta0 + shift - phi + q) with q = pi/2 on the q axis. Returned as
    (name, amplitude, frequency >= 0 in Hz, phase of the sine in rad)."""
    w1 = 2.0 * math.pi * setup.fundamental_hz
    q = math.pi / 2.0 if axis == "q" else 0.0
    out = []
    for k, (fd, amp, phi) in enumerate(tones):
        wd = 2.0 * math.pi * fd
        for j, (w, sign) in enumerate(((w1 + wd, 1.0), (w1 - wd, -1.0))):
            psi = theta0 + SHIFT[phase] + sign * phi + q
            if w < 0.0:
                w, psi = -w, -psi
            # (A/2) cos(w t + psi) = (A/2) sin(w t + psi + pi/2)
            out.append((f"{setup.name}_{phase}_{k}_{j}", 0.5 * amp, w / (2.0 * math.pi), psi + math.pi / 2.0))
    return out


def _with_tones(setup: _Setup, tones: Sequence[tuple[float, float, float]], axis: str, theta0: float,
                period_s: float) -> dict[str, Any]:
    """The base model with the perturbation. Voltage: sine_wave blocks
    summed into the signal of the series source of each phase (a controlled
    source joins its values at grid points by straight lines, so the
    voltage at the device stays continuous). Current: one `current_source`
    per sinusoid from gnd into the bus, exact within a step (a current that
    is a straight line within each step would put a voltage that jumps at
    every grid point across the inductance of the network); they are left
    out of the phasor solution, which they do not belong to."""
    m = copy.deepcopy(setup.model)
    m["simulation"]["end_time_s"] = period_s
    controls = m.setdefault("controls", [])
    steady = m["simulation"].get("initialization") == "steady_state"
    for p in PHASES:
        terms = _terms(setup, tones, axis, theta0, p)
        if setup.injection == "voltage":
            for name, amp, f, phase in terms:
                controls.append({"type": "sine_wave", "name": name, "amplitude": amp, "frequency_hz": f,
                                 "phase_deg": math.degrees(phase)})
            if terms:
                controls.append({"type": "sum", "name": f"{setup.name}_{p}_v", "inputs": [t[0] for t in terms],
                                 "signs": [1.0] * len(terms)})
            else:
                controls.append({"type": "constant", "name": f"{setup.name}_{p}_v", "value": 0.0})
        else:
            for name, amp, f, phase in terms:
                wave = ({"type": "sine", "amplitude": amp, "frequency_hz": f, "phase_deg": math.degrees(phase),
                         "offset": 0.0} if f > 0.0 else {"type": "dc", "value": amp * math.sin(phase)})
                c = {"type": "current_source", "name": name, "nodes": ["gnd", f"{setup.bus}.{p}"],
                     "waveform": wave}
                if steady:
                    c["initialization"] = "exclude"
                m["components"].append(c)
    return m


def _injected(setup: _Setup, tones: Sequence[tuple[float, float, float]], axis: str, theta0: float,
              t: np.ndarray) -> list[np.ndarray]:
    """The phase currents of the current sources of the perturbation at the
    times t (into the bus)."""
    cols = []
    for p in PHASES:
        x = np.zeros(len(t))
        for _, amp, f, phase in _terms(setup, tones, axis, theta0, p):
            x += amp * np.sin(2.0 * math.pi * f * t + phase)
        cols.append(x)
    return cols


def _products(tones: Iterable[int]) -> set[int]:
    """The frequencies (> 0) of the products of second and third order of
    the tones: |+-a +- b| and |+-a +- b +- c| over the tones with repetition
    (2a, a + b, |a - b|, 3a, 2a +- b, a + b +- c, ...), without those in
    which a tone cancels against itself (a + b - b = a: the response of the
    tone itself) [the intermodulation of a multisine, Pintelon and
    Schoukens 2012]."""
    g = sorted(set(tones))
    out: set[int] = set()
    for i, a in enumerate(g):
        for j in range(i, len(g)):
            b = g[j]
            out.add(a + b)
            if a != b:
                out.add(b - a)
            for c in g[j:]:
                out.add(a + b + c)
                # One sign differs from the other two: c - a - b, b - a - c,
                # a - b - c (in absolute value); not where it meets its own
                # tone with the other sign.
                for neg, pos in ((c, (a, b)), (b, (a, c)), (a, (b, c))):
                    if neg not in pos:
                        out.add(abs(pos[0] + pos[1] - neg))
    out.discard(0)
    return out


def _collides(k: int, group: Sequence[int]) -> bool:
    """Whether a product of second or third order of the dq frequency k (in
    multiples of the resolution) and the group falls on one of them."""
    tones = set(group) | {k}
    return bool(_products(tones) & tones)


def _groups(ks: Sequence[int], size: int) -> list[list[int]]:
    """The dq frequencies in groups of at most ``size`` that are perturbed at
    once, each without products of second or third order on its own
    frequencies (first fit, in ascending order)."""
    groups: list[list[int]] = []
    for k in ks:
        for group in groups:
            if len(group) < size and not _collides(k, group):
                group.append(k)
                break
        else:
            groups.append([k])
    return groups


def _phasor(xa: float, xb: float, xc: float) -> complex:
    """The rms phasor (cosine reference) of balanced phases at t = 0."""
    a = cmath.exp(2j * math.pi / 3.0)
    return (2.0 / 3.0) * (xa + a * xb + a * a * xc) / math.sqrt(2.0)


def _probe(setup: _Setup) -> tuple[complex, complex]:
    """The voltage at the bus and the current into the device (rms phasors)
    of the steady state: one step of the model without perturbation."""
    m = _with_tones(setup, [], "d", 0.0, setup.h)
    r = openkeito.run(m)
    v = _phasor(*(float(r[f"V({setup.device_bus}.{p})"][0]) for p in PHASES))
    i = _phasor(*(float(r[f"I({setup.name}_{p})"][0]) for p in PHASES))
    return v, i


def _dq(cols: Sequence[np.ndarray], theta: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """The d and q components of three phases in the frame theta."""
    a, b, c = cols
    ca, sa = np.cos(theta), np.sin(theta)
    cb, sb = np.cos(theta - 2.0 * math.pi / 3.0), np.sin(theta - 2.0 * math.pi / 3.0)
    cc, sc = np.cos(theta + 2.0 * math.pi / 3.0), np.sin(theta + 2.0 * math.pi / 3.0)
    d = (2.0 / 3.0) * (a * ca + b * cb + c * cc)
    q = -(2.0 / 3.0) * (a * sa + b * sb + c * sc)
    return d, q


def _dft(t: np.ndarray, signals: Sequence[np.ndarray], fd: Sequence[float]) -> np.ndarray:
    """(len(fd), len(signals)) complex: the phasors (peak, cosine reference)
    of the signals at the frequencies fd, over whole periods of them."""
    n = len(t)
    out = np.zeros((len(fd), len(signals)), dtype=complex)
    for k, f in enumerate(fd):
        e = np.exp(-2j * math.pi * f * t)
        for j, x in enumerate(signals):
            out[k, j] = 2.0 / n * np.sum(x * e)
    return out


def _halves(t: np.ndarray, signals: Sequence[np.ndarray], fd: Sequence[float]) -> tuple[np.ndarray, np.ndarray]:
    """The phasors of the signals at fd over the first and over the second
    half of the window, each fitted by least squares to a constant and the
    sinusoids at fd (half the window need not hold whole periods of them)."""
    out = []
    half = len(t) // 2
    for sl in (slice(0, half), slice(half, 2 * half)):
        tt = t[sl] - t[sl][0]
        cols = [np.ones(len(tt))]
        for f in fd:
            w = 2.0 * math.pi * f * tt
            cols += [np.cos(w), np.sin(w)]
        a = np.column_stack(cols)
        x = np.linalg.lstsq(a, np.column_stack([s[sl] for s in signals]), rcond=None)[0]
        # Referred to t = 0, as the DFT gives them.
        shift = np.exp(-2j * math.pi * np.asarray(fd) * t[sl][0])
        out.append((x[1::2] - 1j * x[2::2]) * shift[:, None])
    return out[0], out[1]


def _fundamental_angle(t: np.ndarray, cols: Sequence[np.ndarray], f1: float) -> float:
    """The angle at t = 0 of the positive-sequence fundamental of three
    phases over the window: the d axis of the frame of the measurement."""
    a, b, c = cols
    alpha = (2.0 / 3.0) * (a - 0.5 * b - 0.5 * c)
    beta = (2.0 / 3.0) * (math.sqrt(3.0) / 2.0) * (b - c)
    s = np.sum((alpha + 1j * beta) * np.exp(-2j * math.pi * f1 * t))
    return float(cmath.phase(s))


def measure(
    model: Any,
    bus: str,
    device: Iterable[str],
    *,
    frequencies_hz: Sequence[float] = (),
    sequences: Sequence[str] = ("positive", "negative"),
    dq_frequencies_hz: Sequence[float] = (),
    injection: str = "voltage",
    amplitude: float = 0.01,
    amplitude_si: float | None = None,
    window_s: float = 1.0,
    settle_s: float = 0.5,
    time_step_s: float | None = None,
    fundamental_hz: float | None = None,
    tones_per_run: int = 1,
    baseline: bool = True,
    steady_tolerance: float = 0.05,
    jobs: int | None = None,
    out: str | os.PathLike | None = None,
    force: bool = False,
    plot: bool = True,
    name: str = "zscan",
) -> ImpedanceResult:
    """Measures the impedance of the components ``device`` at ``bus`` of
    ``model`` (a dict, JSON text or a path) by perturbation in the time
    domain, and of the network that the rest of the model forms there.

    ``frequencies_hz`` are the frequencies (Hz, in the phase quantities) of
    the sequence impedances; ``sequences`` which of them (positive at f:
    the dq frequency f - f1; negative at f: f + f1). Each is rounded to a
    multiple of 1 / ``window_s`` in the dq frame; the fundamental itself has
    no positive-sequence value. ``dq_frequencies_hz`` adds dq frequencies
    (> 0) of the dq table only, as the generalized Nyquist criterion needs
    them (dense from near 0). ``amplitude`` is the peak of the
    perturbation on its axis as a fraction of the peak phase voltage at
    ``bus`` in the steady state (``injection="voltage"``) or of the peak
    current of the device there (``"current"``); ``amplitude_si`` gives it
    in volt or ampere instead (needed when the model does not start in the
    steady state, or the device draws no current). ``tones_per_run``
    perturbs that many dq frequencies at once (Schroeder phases), with
    ``amplitude`` each. ``time_step_s`` replaces that of the model.

    ``baseline`` (the default) adds one run without perturbation and takes
    it off every run with perturbation before the DFT: what the steady
    state has at the frequencies of the measurement (the harmonics of a
    switching converter, the unbalance of the network or the device, at the
    dq frequency 2 f1) is then not taken for a response. ``drift`` of the
    result compares the admittance from the first and from the second half
    of the window (from 2 / ``window_s`` up); above ``steady_tolerance``
    (relative to its norm) at a frequency, an ``ImpedanceWarning`` says
    that the runs had not reached a periodic steady state (too short a
    ``settle_s``, or a device that is not stable on the network of the
    model). The method assumes a balanced device: an unbalanced one couples
    each frequency with others, which the 2 x 2 matrix does not hold.

    With ``out`` the tables, the settings and a plot are written there
    (``ImpedanceResult.write``). Runs that do not complete raise
    OpenKeitoError."""
    seqs = tuple(sequences)
    for s in seqs:
        if s not in ("positive", "negative"):
            raise ValueError(f'a sequence is "positive" or "negative", not {s!r}')
    if not seqs:
        raise ValueError("ask for at least one sequence")
    if window_s <= 0.0 or settle_s < 0.0 or amplitude <= 0.0:
        raise ValueError("need window_s > 0, settle_s >= 0 and amplitude > 0")
    if tones_per_run < 1:
        raise ValueError("tones_per_run must be >= 1")
    if not steady_tolerance > 0.0:
        raise ValueError("steady_tolerance must be > 0")
    setup = _base(model, bus, device, injection, name, settle_s, window_s, time_step_s, fundamental_hz)
    f1, h = setup.fundamental_hz, setup.h
    df = 1.0 / window_s

    # The dq frequencies (as multiples of df) and the rounded frequencies of
    # the table.
    ks: set[int] = set()
    table: list[float] = []
    for f in frequencies_hz:
        f = float(f)
        if f <= 0.0:
            raise ValueError(f"a frequency must be > 0, not {f!r}")
        rounded = None
        if "positive" in seqs:
            k = int(round((f - f1) / df))
            if k != 0:
                ks.add(abs(k))
            rounded = f1 + k * df
        if "negative" in seqs:
            k = int(round((f + f1) / df))
            ks.add(k)
            if rounded is None:
                rounded = k * df - f1
        if rounded is not None and rounded > 0.0 and rounded not in table:
            table.append(rounded)
    table.sort()
    for f in dq_frequencies_hz:
        k = int(round(float(f) / df))
        if k < 1:
            raise ValueError(f"a dq frequency must be at least the resolution {df!r} Hz, not {f!r}")
        ks.add(k)
    kd = sorted(ks)
    if not kd:
        raise ValueError("no frequency to measure (the fundamental has no positive-sequence value)")
    fd = [k * df for k in kd]
    nyquist = 0.5 / h
    if fd[-1] + f1 >= nyquist:
        raise ValueError(f"the highest frequency in the phases, {fd[-1] + f1!r} Hz, is not below half the "
                         f"sampling rate ({nyquist!r} Hz); use a smaller time_step_s")

    steady = setup.model["simulation"].get("initialization") == "steady_state"
    if injection == "current" and steady and _version(setup.model.get("version")) < (0, 7):
        raise ValueError(f"the current sources of the perturbation are left out of the phasor solution, which needs "
                         f"format 0.7; the model has version {setup.model.get('version')!r}: set \"version\": \"0.7\" "
                         "or later, or use injection=\"voltage\"")
    theta0 = 0.0
    if amplitude_si is None:
        if not steady:
            raise ValueError("the model does not start in the steady state: give amplitude_si (V or A)")
        v0, i0 = _probe(setup)
        theta0 = cmath.phase(v0) if abs(v0) > 0 else 0.0
        scale = math.sqrt(2.0) * (abs(v0) if injection == "voltage" else abs(i0))
        if scale <= 0.0:
            raise ValueError(f"the steady state has no {'voltage' if injection == 'voltage' else 'current'} "
                             "at the bus: give amplitude_si (V or A)")
        amp = amplitude * scale
    else:
        amp = float(amplitude_si)
        if amp <= 0.0:
            raise ValueError("amplitude_si must be > 0")
        if steady:
            v0, _ = _probe(setup)
            theta0 = cmath.phase(v0) if abs(v0) > 0 else 0.0

    groups = _groups(kd, tones_per_run)
    end = settle_s + window_s
    cases: list[tuple[str, dict[str, Any], list[tuple[float, float, float]]]] = []
    if baseline:
        cases.append(("base", _with_tones(setup, [], "d", theta0, end), []))
    for g, group in enumerate(groups):
        n = len(group)
        tones = [(k * df, amp, math.pi * j * (j - 1) / n) for j, k in enumerate(group)]
        for axis in ("d", "q"):
            cases.append((f"g{g:04d}_{axis}", _with_tones(setup, tones, axis, theta0, end), tones))

    rows = int(round(window_s / h))
    first = int(round(settle_s / h))
    v_dev: dict[int, dict[str, np.ndarray]] = {}
    v_net: dict[int, dict[str, np.ndarray]] = {}
    i_dev: dict[int, dict[str, np.ndarray]] = {}
    i_inj: dict[int, dict[str, np.ndarray]] = {}
    halves: dict[int, dict[str, tuple[np.ndarray, np.ndarray]]] = {}
    base: dict[str, list[np.ndarray]] = {}
    base_angle = None
    codes: dict[str, int] = {}
    per = max(1, (jobs or os.cpu_count() or 1)) * 2
    for start in range(0, len(cases), per):
        chunk = cases[start:start + per]
        batch = openkeito.run_batch([(c[0], c[1]) for c in chunk], jobs=jobs, keep_rows=True)
        for case_name, _, tones in chunk:
            freqs = [tone[0] for tone in tones]
            r = batch[case_name]
            if not r.ok:
                raise openkeito.OpenKeitoError(r.summary)
            for w in r.warnings:
                codes[w["code"]] = codes.get(w["code"], 0) + 1
            t = np.asarray(r.time, dtype=float)
            if len(t) < first + rows:
                raise ValueError(f"the run {case_name} has {len(t)} rows, fewer than settle_s + window_s")
            sl = slice(first, first + rows)
            tw = t[sl]
            columns = {what: [np.asarray(r[pattern.format(p)], dtype=float)[sl] for p in PHASES]
                       for what, pattern in (("v", f"V({setup.device_bus}.{{}})"), ("n", f"V({bus}.{{}})"),
                                             ("i", f"I({name}_{{}})"))}
            if case_name == "base":
                # The run without perturbation: its steady state (with what
                # it has at the frequencies of the measurement, as the
                # harmonics of a switching converter or the unbalance of the
                # network) is taken off the runs with perturbation.
                base = columns
                base_angle = _fundamental_angle(tw, columns["v"], f1)
                continue
            if base:
                columns = {what: [x - y for x, y in zip(cols, base[what])] for what, cols in columns.items()}
                angle = base_angle
            else:
                angle = _fundamental_angle(tw, columns["v"], f1)
            theta = 2.0 * math.pi * f1 * tw + angle
            axis = case_name[-1]
            g = int(case_name[1:5])
            vd, vq = _dq(columns["v"], theta)
            id_, iq = _dq(columns["i"], theta)
            nd, nq = _dq(columns["n"], theta)
            x = _dft(tw, [vd, vq, id_, iq, nd, nq], freqs)
            v_dev.setdefault(g, {})[axis] = x[:, 0:2]
            i_dev.setdefault(g, {})[axis] = x[:, 2:4]
            v_net.setdefault(g, {})[axis] = x[:, 4:6]
            halves.setdefault(g, {})[axis] = _halves(tw, [vd, vq, id_, iq], freqs)
            if injection == "current":
                i_inj.setdefault(g, {})[axis] = _dft(tw, _dq(_injected(setup, tones, axis, theta0, tw), theta), freqs)

    n = len(fd)
    y_dev = np.zeros((n, 2, 2), dtype=complex)
    z_net = np.zeros((n, 2, 2), dtype=complex)
    cond = np.zeros(n)
    drift = np.zeros(n)
    for g, group in enumerate(groups):
        for j, k in enumerate(group):
            index = kd.index(k)
            vm = np.column_stack([v_dev[g]["d"][j], v_dev[g]["q"][j]])
            im = np.column_stack([i_dev[g]["d"][j], i_dev[g]["q"][j]])
            vb = np.column_stack([v_net[g]["d"][j], v_net[g]["q"][j]])
            cond[index] = np.linalg.cond(vm)
            y_dev[index] = im @ np.linalg.inv(vm)
            if injection == "voltage":
                z_net[index] = -vb @ np.linalg.inv(im)
            else:
                ij = np.column_stack([i_inj[g]["d"][j], i_inj[g]["q"][j]])
                z_net[index] = vb @ np.linalg.inv(ij - im)
            y_half = []
            for part in (0, 1):
                hd, hq = halves[g]["d"][part][j], halves[g]["q"][part][j]
                vh, ih = np.column_stack([hd[0:2], hq[0:2]]), np.column_stack([hd[2:4], hq[2:4]])
                y_half.append(ih @ np.linalg.inv(vh))
            # A half of the window with less than one period of the
            # frequency does not tell a sinusoid from a drift: not judged.
            drift[index] = (np.linalg.norm(y_half[0] - y_half[1], 2) / np.linalg.norm(y_dev[index], 2) if k >= 2
                            else math.nan)

    settings = {"bus": bus, "device": list(device), "injection": injection, "amplitude": amplitude,
                "amplitude_peak": amp, "amplitude_unit": "V" if injection == "voltage" else "A",
                "window_s": window_s, "settle_s": settle_s, "time_step_s": h, "resolution_hz": df,
                "tones_per_run": tones_per_run, "runs": len(cases), "baseline": baseline,
                "steady_tolerance": steady_tolerance, "frame_angle_deg": math.degrees(theta0),
                "sequences": list(seqs), "requested_frequencies_hz": [float(f) for f in frequencies_hz]}
    result = ImpedanceResult(fundamental_hz=f1, frequencies_hz=np.array(fd), device_admittance=y_dev,
                             network_impedance=z_net, sequence_frequencies_hz=table, sequences=seqs,
                             settings=settings, warnings=dict(sorted(codes.items())), condition=cond, drift=drift)
    unsteady = result.unsteady_frequencies_hz
    if unsteady:
        warnings.warn(f"the runs are not in a periodic steady state over the window at {len(unsteady)} of {n} dq "
                      f"frequencies (the admittance of the two halves of the window differs by up to "
                      f"{float(np.nanmax(drift)):.3g} of its norm, above {steady_tolerance!r}; the first at "
                      f"{unsteady[0]!r} Hz): settle longer, lower the amplitude (too large an amplitude for "
                      f"tones_per_run = {tones_per_run}), or check that the device is stable on this network",
                      ImpedanceWarning, stacklevel=2)
    if out is not None:
        result.write(out, force=force, plot=plot)
    return result
