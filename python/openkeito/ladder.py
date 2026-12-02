"""Frequency-dependent impedances as ladders of resistors and inductors.

An impedance Z(s) that rises in resistance and falls in inductance with
frequency, such as the internal impedance of a conductor with its skin
effect, is the impedance of a passive network of resistors and inductors.
:func:`fit_rl_ladder` fits

    Z(s) ~ R0 + s L + sum_i R_i s / (s + R_i / L_i)

to a table of Z at frequencies of a band: R0 the dc resistance, L an
inductance in series, and sections of a resistor R_i in parallel with an
inductor L_i, all in series: the first Foster form, which Foster gave for
networks of inductors and capacitors, applied to resistors and inductors as
in Guillemin's treatment of RL impedances (Foster 1924, Guillemin 1957). With
R0 known, (Z(s) - R0) / s = L + sum_i R_i / (s + R_i / L_i) is fitted by
vector fitting [Gustavsen and Semlyen 1999] (``openkeito.rational``) with
the weights |s| / |Z|, so that the error is relative to |Z|. Every element
is positive when the poles are real and negative and the residues positive;
the number of sections is the smallest whose fit is within the tolerance
with such elements. :meth:`RlLadder.components` writes the ladder as
``resistor`` and ``inductor`` components of a model.

:func:`skin_effect_ladder` fits the internal impedance of a round conductor
(``openkeito.line_constants.internal_impedance``, Schelkunoff's formula with
Bessel functions).
"""

from __future__ import annotations

import math
import warnings
from dataclasses import dataclass, field
from typing import Sequence

import numpy as np

from . import rational
from .line_constants import internal_impedance

__all__ = ["RlLadder", "fit_rl_ladder", "skin_effect_ladder", "LADDER_TOLERANCE"]

#: Default largest relative error |Z_fit - Z| / |Z| over the table.
LADDER_TOLERANCE = 1e-3


@dataclass
class RlLadder:
    """R0 + s L + sum of the sections R_i || L_i, in series.

    ``sections`` holds (R_i in ohm, L_i in henry) of each resistor and
    inductor in parallel, in the order of increasing R_i / L_i. ``error`` is
    the largest |Z_fit - Z| / |Z| at the frequencies of the table, ``band_hz``
    its lowest and highest frequency. ``passive`` is true when every element
    is positive (R0 > 0, L >= 0, R_i > 0, L_i > 0)."""

    resistance_ohm: float
    inductance_h: float
    sections: list[tuple[float, float]] = field(default_factory=list)
    error: float = 0.0
    tolerance: float = LADDER_TOLERANCE
    band_hz: tuple[float, float] = (0.0, 0.0)

    @property
    def within_tolerance(self) -> bool:
        return self.error <= self.tolerance

    @property
    def passive(self) -> bool:
        return (
            self.resistance_ohm > 0.0
            and self.inductance_h >= 0.0
            and all(r > 0.0 and l > 0.0 for r, l in self.sections)
        )

    def impedance(self, frequency_hz) -> np.ndarray:
        """Z of the ladder at the frequencies `frequency_hz` (0: dc)."""
        s = 2j * np.pi * np.asarray(frequency_hz, float)
        return self.impedance_at(s)

    def impedance_at(self, s) -> np.ndarray:
        """Z of the ladder at complex frequencies `s` (1/s)."""
        s = np.asarray(s, complex)
        z = self.resistance_ohm + s * self.inductance_h
        for r, l in self.sections:
            z = z + r * s / (s + r / l)
        return z

    def components(self, name: str, nodes: Sequence[str]) -> list[dict]:
        """The ladder as components of a model between ``nodes[0]`` and
        ``nodes[1]``: ``<name>.r0`` (R0), then each section k as
        ``<name>.r<k>`` and ``<name>.l<k>`` in parallel, then ``<name>.l``
        (L, left out when it is 0). The inner nodes are ``<name>.n<k>``.
        Refuses a ladder that is not passive (a negative element)."""
        if not self.passive:
            raise ValueError(f"the ladder {name!r} has an element that is not positive")
        a, b = nodes
        parts: list[list[dict]] = [[{"type": "resistor", "name": f"{name}.r0", "resistance_ohm": self.resistance_ohm}]]
        for k, (r, l) in enumerate(self.sections, start=1):
            parts.append(
                [
                    {"type": "resistor", "name": f"{name}.r{k}", "resistance_ohm": r},
                    {"type": "inductor", "name": f"{name}.l{k}", "inductance_h": l},
                ]
            )
        if self.inductance_h > 0.0:
            parts.append([{"type": "inductor", "name": f"{name}.l", "inductance_h": self.inductance_h}])
        out = []
        for k, group in enumerate(parts):
            left = a if k == 0 else f"{name}.n{k}"
            right = b if k == len(parts) - 1 else f"{name}.n{k + 1}"
            for c in group:
                out.append({**c, "nodes": [left, right]})
        return out


def _ladder(r0: float, fit: rational.RationalFunction) -> tuple[float, list[tuple[float, float]]] | None:
    """L and the sections of a fit of (Z - R0)/s, or None when the fit has a
    complex pole or a residue that is not positive."""
    sections = []
    for p, r in zip(fit.poles, fit.residues):
        if p.imag != 0.0 or p.real >= 0.0 or r.real <= 0.0:
            return None
        sections.append((float(r.real), float(r.real / -p.real)))
    sections.sort(key=lambda x: x[0] / x[1])
    return float(fit.constant), sections


def fit_rl_ladder(
    frequency_hz: Sequence[float],
    impedance_ohm: Sequence[complex],
    dc_resistance_ohm: float | None = None,
    tolerance: float = LADDER_TOLERANCE,
    max_sections: int = 30,
) -> RlLadder:
    """Fits an RL ladder to Z at frequencies of a band.

    ``frequency_hz``: > 0, increasing. ``dc_resistance_ohm``: R0, the
    resistance at 0 Hz; when omitted, Re Z at the lowest frequency (exact
    only when the table starts where Z is still R0 + j omega L). The ladder
    has the fewest sections (0 to ``max_sections``) whose error is within
    ``tolerance`` with every element positive; when none is, the passive
    fit with the smallest error (or, when no fit is passive, the one with
    the smallest error) with a warning."""
    f = np.asarray(frequency_hz, float)
    z = np.asarray(impedance_ohm, complex)
    if f.ndim != 1 or f.shape != z.shape or len(f) < 2:
        raise ValueError("needs two lists of the same length, at least two frequencies")
    if not (np.all(f > 0.0) and np.all(np.diff(f) > 0.0)):
        raise ValueError("the frequencies must be > 0 and increasing")
    r0 = float(z[0].real if dc_resistance_ohm is None else dc_resistance_ohm)
    if not (math.isfinite(r0) and r0 > 0.0):
        raise ValueError(f"the dc resistance must be > 0, got {r0}")
    s = 2j * np.pi * f
    g = (z - r0) / s
    weight = np.abs(s) / np.abs(z)

    def error(fit: rational.RationalFunction) -> float:
        return float(np.max(np.abs(r0 + s * fit(s) - z) / np.abs(z)))

    best_passive: tuple[float, RlLadder] | None = None
    best_any: tuple[float, RlLadder] | None = None
    band = (float(f[0]), float(f[-1]))
    for order in range(0, max_sections + 1):
        fit = rational.vector_fit(s, g, order, weight, constant=True)
        e = error(fit)
        if not math.isfinite(e):
            continue
        parts = _ladder(r0, fit)
        if parts is None:
            # Not a ladder of positive elements: kept as a last resort, with
            # the sections a complex pair or a negative residue would give.
            sections = [(float(r.real), float(r.real / -p.real)) for p, r in zip(fit.poles, fit.residues)]
            ladder = RlLadder(r0, float(fit.constant), sections, e, tolerance, band)
            if best_any is None or e < best_any[0]:
                best_any = (e, ladder)
            continue
        ladder = RlLadder(r0, parts[0], parts[1], e, tolerance, band)
        if ladder.passive and e <= tolerance:
            return ladder
        if ladder.passive and (best_passive is None or e < best_passive[0]):
            best_passive = (e, ladder)
        if best_any is None or e < best_any[0]:
            best_any = (e, ladder)
    if best_passive is not None:
        ladder = best_passive[1]
        warnings.warn(
            f"no ladder of up to {max_sections} sections is within {tolerance:g}: the best passive one "
            f"has {len(ladder.sections)} sections and an error of {ladder.error:.3g}",
            stacklevel=2,
        )
        return ladder
    assert best_any is not None
    ladder = best_any[1]
    warnings.warn(
        f"no fit of up to {max_sections} sections gives a ladder of positive elements; the closest "
        f"fit (error {ladder.error:.3g}) has a negative or complex element (passive is False)",
        stacklevel=2,
    )
    return ladder


def skin_effect_ladder(
    outer_radius_m: float,
    dc_resistance_ohm_per_km: float,
    length_km: float,
    inner_radius_m: float = 0.0,
    relative_permeability: float = 1.0,
    frequencies_hz: Sequence[float] | None = None,
    tolerance: float = LADDER_TOLERANCE,
    max_sections: int = 30,
) -> RlLadder:
    """The RL ladder of the internal impedance of a round conductor of
    ``length_km``, solid or a tube (as ``internal_impedance``), over
    ``frequencies_hz`` (default 1 Hz to 1 MHz, 10 points per decade). R0 is
    the dc resistance."""
    if not length_km > 0.0:
        raise ValueError("needs length_km > 0")
    f = np.logspace(0.0, 6.0, 61) if frequencies_hz is None else np.asarray(frequencies_hz, float)
    z = np.array(
        [
            length_km * internal_impedance(x, outer_radius_m, dc_resistance_ohm_per_km, inner_radius_m, relative_permeability)
            for x in f
        ]
    )
    return fit_rl_ladder(f, z, dc_resistance_ohm_per_km * length_km, tolerance, max_sections)
