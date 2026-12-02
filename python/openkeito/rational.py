"""Rational functions fitted to samples of a frequency response.

:func:`vector_fit` approximates a scalar function f(s), given at points
s = j omega, by

    f(s) ~ d + sum_n r_n / (s - p_n)

with stable poles p_n (real, or complex pairs of which one member is
stored), by vector fitting [Gustavsen and Semlyen 1999]: the poles are moved
by solving a linear least-squares problem for the zeros of a weighting
function sigma(s) again and again, and the residues follow from a last
least-squares problem with the poles fixed. :func:`fit_order` raises the
number of poles until the fit is within a tolerance.

The frequency-dependent line (``openkeito.line_constants.fit_line``) fits
its characteristic admittances and propagation functions with these.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Callable, Sequence

import numpy as np

__all__ = ["RationalFunction", "vector_fit", "fit_order"]

#: A complex pole whose imaginary part is below this fraction of its
#: magnitude is taken as real.
_REAL = 1e-9


@dataclass
class RationalFunction:
    """d + sum_n r_n / (s - p_n). A complex pole stands for a conjugate
    pair: it is stored once (imaginary part > 0) with its residue, and the
    other member has the conjugates."""

    constant: float
    poles: np.ndarray = field(default_factory=lambda: np.zeros(0, complex))
    residues: np.ndarray = field(default_factory=lambda: np.zeros(0, complex))

    @property
    def order(self) -> int:
        """Number of poles, a complex pair counting two."""
        return int(sum(2 if p.imag > 0 else 1 for p in self.poles))

    def __call__(self, s) -> np.ndarray:
        s = np.asarray(s, complex)
        value = np.full(s.shape, complex(self.constant))
        for p, r in zip(self.poles, self.residues):
            if p.imag > 0:
                value += r / (s - p) + np.conj(r) / (s - np.conj(p))
            else:
                value += r.real / (s - p.real)
        return value

    def to_json(self, pole_key: str, residue_key: str, constant_key: str) -> dict:
        """The form of a ``frequency_dependent_line``: a real pole and its
        residue as numbers, a pair as [real, imaginary] of its member with
        the positive imaginary part."""

        def item(z: complex, pair: bool):
            return [float(z.real), float(z.imag)] if pair else float(z.real)

        pairs = [p.imag > 0 for p in self.poles]
        return {
            constant_key: float(self.constant),
            pole_key: [item(p, q) for p, q in zip(self.poles, pairs)],
            residue_key: [item(r, q) for r, q in zip(self.residues, pairs)],
        }


def _basis(s: np.ndarray, poles: np.ndarray) -> np.ndarray:
    """The columns 1/(s - p) of a real pole, and 1/(s - p) + 1/(s - p*) and
    j/(s - p) - j/(s - p*) of a pair, so that the coefficients are real."""
    columns = []
    for p in poles:
        if p.imag > 0:
            a, b = 1.0 / (s - p), 1.0 / (s - np.conj(p))
            columns += [a + b, 1j * a - 1j * b]
        else:
            columns.append(1.0 / (s - p.real))
    return np.array(columns).T.reshape(len(s), len(columns))


def _real_rows(a: np.ndarray, b: np.ndarray, w: np.ndarray):
    """The weighted complex equations a x = b as real ones."""
    a = a * w[:, None]
    b = b * w
    return np.vstack([a.real, a.imag]), np.concatenate([b.real, b.imag])


def _lstsq(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    """Least squares with the columns scaled to length 1."""
    scale = np.linalg.norm(a, axis=0)
    scale[scale == 0.0] = 1.0
    x, *_ = np.linalg.lstsq(a / scale, b, rcond=None)
    return x / scale


def _residues(coefficients: np.ndarray, poles: np.ndarray) -> np.ndarray:
    """Complex residues from the real coefficients of `_basis`."""
    out = []
    k = 0
    for p in poles:
        if p.imag > 0:
            out.append(coefficients[k] + 1j * coefficients[k + 1])
            k += 2
        else:
            out.append(complex(coefficients[k]))
            k += 1
    return np.array(out, complex)


def _tidy(eigenvalues: np.ndarray) -> np.ndarray:
    """Stable poles from the zeros of sigma: unstable ones are reflected
    into the left half plane, a pair is kept once (imaginary part > 0)."""
    poles = []
    for z in eigenvalues:
        if abs(z.imag) <= _REAL * abs(z):
            z = complex(z.real, 0.0)
        elif z.imag < 0:
            continue
        if z.real > 0:
            z = complex(-z.real, z.imag)
        if z.real == 0.0:
            # A pole on the imaginary axis (rare): moved off it.
            z = complex(-1e-6 * max(abs(z), 1.0), z.imag)
        poles.append(z)
    return np.array(sorted(poles, key=lambda z: (abs(z), z.imag)), complex)


def _relocate(s, f, poles, w, constant: bool) -> np.ndarray:
    """One pole relocation: sigma(s) f(s) ~ sum c phi + d with
    sigma = 1 + sum c~ phi; the new poles are the zeros of sigma, the
    eigenvalues of A - b c~^T [Gustavsen and Semlyen 1999, appendix]."""
    phi = _basis(s, poles)
    m = phi.shape[1]
    columns = [phi]
    if constant:
        columns.append(np.ones((len(s), 1)))
    columns.append(-f[:, None] * phi)
    a, b = _real_rows(np.hstack(columns), f, w)
    x = _lstsq(a, b)
    c_sigma = x[-m:]
    # State space of sigma - 1: A block diagonal, b of ones (pairs [2, 0]).
    big_a = np.zeros((m, m))
    big_b = np.zeros(m)
    k = 0
    for p in poles:
        if p.imag > 0:
            big_a[k : k + 2, k : k + 2] = [[p.real, p.imag], [-p.imag, p.real]]
            big_b[k] = 2.0
            k += 2
        else:
            big_a[k, k] = p.real
            big_b[k] = 1.0
            k += 1
    return _tidy(np.linalg.eigvals(big_a - np.outer(big_b, c_sigma)))


def _identify(s, f, poles, w, constant: bool) -> RationalFunction:
    """The residues and the constant for fixed poles (least squares)."""
    phi = _basis(s, poles)
    columns = [phi] + ([np.ones((len(s), 1))] if constant else [])
    a, b = _real_rows(np.hstack(columns) if columns else np.zeros((len(s), 0)), f, w)
    x = _lstsq(a, b) if a.shape[1] else np.zeros(0)
    d = float(x[-1]) if constant else 0.0
    return RationalFunction(d, poles.copy(), _residues(x[: phi.shape[1]], poles))


def starting_poles(order: int, omega_min: float, omega_max: float) -> np.ndarray:
    """`order` real poles spaced logarithmically from -omega_min to
    -omega_max (smooth responses, [Gustavsen and Semlyen 1999])."""
    if order == 0:
        return np.zeros(0, complex)
    return -np.logspace(np.log10(omega_min), np.log10(omega_max), order).astype(complex)


def vector_fit(
    s: Sequence[complex],
    f: Sequence[complex],
    order: int,
    weight: Sequence[float] | None = None,
    iterations: int = 20,
    constant: bool = True,
) -> RationalFunction:
    """Fits d + sum r / (s - p) of `order` poles to the samples `f` at the
    points `s` (on the imaginary axis), minimizing the sum of
    |weight (fit - f)|^2. The poles start real and logarithmically spaced
    over the band, and are relocated `iterations` times."""
    s = np.asarray(s, complex)
    f = np.asarray(f, complex)
    w = np.ones(len(s)) if weight is None else np.asarray(weight, float)
    omega = np.abs(s.imag)
    positive = omega[omega > 0]
    lo = positive.min() if len(positive) else 1.0
    hi = omega.max() if omega.max() > 0 else 1.0
    poles = starting_poles(order, lo, max(hi, lo))
    for _ in range(iterations if order else 0):
        moved = _relocate(s, f, poles, w, constant)
        if len(moved) == 0:
            break
        poles = moved
    return _identify(s, f, poles, w, constant)


def fit_order(
    s: Sequence[complex],
    f: Sequence[complex],
    error: Callable[[RationalFunction], float],
    tolerance: float,
    max_order: int,
    weight: Sequence[float] | None = None,
    constant: bool = True,
) -> tuple[RationalFunction, float, bool]:
    """The fit of the fewest poles (0 to `max_order`) whose `error` is at
    most `tolerance`: (fit, its error, True). When none is, the fit with
    the smallest error and False. With `constant` false the fits of 1 pole
    or more are strictly proper; 0 poles is always a constant."""
    best: tuple[RationalFunction, float] | None = None
    for order in range(0, max_order + 1):
        # Order 0 is the constant alone, whatever `constant` says.
        fit = vector_fit(s, f, order, weight, constant=constant or order == 0)
        if fit.order > max_order:
            continue
        e = error(fit)
        if not np.isfinite(e):
            continue
        if best is None or e < best[1]:
            best = (fit, e)
        if e <= tolerance:
            return fit, e, True
    assert best is not None
    return best[0], best[1], False
