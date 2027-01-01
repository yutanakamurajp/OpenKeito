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

:class:`RationalMatrix` is an N x N matrix of rational functions with common
poles, and :func:`common_poles` relocates the poles that many responses
share: the rows of the weighting function of every response come from a QR
factorization of its own columns [Deschrijver et al. 2008], so that the
problem grows with the number of responses, not with its square. The line in
the phase domain (``openkeito.line_constants.fit_phase_domain_line``) fits
its characteristic admittance and its propagation function with these.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Callable, Sequence

import numpy as np

__all__ = ["RationalFunction", "RationalMatrix", "vector_fit", "fit_order", "common_poles"]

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


def _least_squares(a: np.ndarray, b: np.ndarray, rcond: float | None) -> np.ndarray:
    """numpy's least squares, tried again with the columns in reverse order
    when its SVD does not converge: the iteration of LAPACK gives up on a
    rare matrix of finite numbers and full rank (one was seen under Linux),
    and the same problem with other rounding goes through."""
    try:
        return np.linalg.lstsq(a, b, rcond=rcond)[0]
    except np.linalg.LinAlgError:
        return np.linalg.lstsq(a[:, ::-1], b, rcond=rcond)[0][::-1]


def _lstsq(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    """Least squares with the columns scaled to length 1."""
    scale = np.linalg.norm(a, axis=0)
    scale[scale == 0.0] = 1.0
    return _least_squares(a / scale, b, None) / scale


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


# ------------------------------------------------- matrices with common poles


@dataclass
class RationalMatrix:
    """constant + sum_n R_n / (s - p_n), N x N, with poles common to all
    entries. A complex pole stands for a conjugate pair as in
    :class:`RationalFunction`: stored once (imaginary part > 0) with its
    residue matrix, the other member having the conjugates."""

    constant: np.ndarray
    poles: np.ndarray = field(default_factory=lambda: np.zeros(0, complex))
    #: One N x N matrix per pole (P x N x N).
    residues: np.ndarray | None = None

    def __post_init__(self):
        self.constant = np.asarray(self.constant, float)
        self.poles = np.asarray(self.poles, complex)
        n = self.constant.shape[0]
        if self.residues is None:
            self.residues = np.zeros((0, n, n), complex)
        self.residues = np.asarray(self.residues, complex).reshape(len(self.poles), n, n)

    @property
    def order(self) -> int:
        """Number of poles, a complex pair counting two."""
        return int(sum(2 if p.imag > 0 else 1 for p in self.poles))

    def __call__(self, s) -> np.ndarray:
        """The values at the points `s`, an array len(s) x N x N."""
        s = np.atleast_1d(np.asarray(s, complex))
        value = np.broadcast_to(self.constant.astype(complex), (len(s),) + self.constant.shape).copy()
        for p, r in zip(self.poles, self.residues):
            if p.imag > 0:
                value += (1.0 / (s - p))[:, None, None] * r + (1.0 / (s - np.conj(p)))[:, None, None] * np.conj(r)
            else:
                value += (1.0 / (s - p.real))[:, None, None] * r.real
        return value

    def to_json(self, pole_key: str, residue_key: str, constant_key: str | None) -> dict:
        """The form of a ``phase_domain_line``: a real pole as a number and
        its residue as a matrix of numbers, a pair as [real, imaginary] of its
        member with the positive imaginary part and its residue as a matrix
        of [real, imaginary]. The numbers are written in full (the shortest
        text that reads back to the same double), not rounded. Without
        `constant_key` the constant is left out."""
        out: dict = {}
        if constant_key is not None:
            out[constant_key] = [[float(v) for v in row] for row in self.constant]
        pairs = [p.imag > 0 for p in self.poles]
        out[pole_key] = [[float(p.real), float(p.imag)] if q else float(p.real) for p, q in zip(self.poles, pairs)]
        out[residue_key] = [
            [[[float(v.real), float(v.imag)] if q else float(v.real) for v in row] for row in r]
            for r, q in zip(self.residues, pairs)
        ]
        return out


def _scaled_lstsq(a: np.ndarray, b: np.ndarray, rcond: float | None = None) -> np.ndarray:
    """Least squares with the columns scaled to length 1; singular values
    below `rcond` times the largest are dropped (None: rounding only)."""
    scale = np.linalg.norm(a, axis=0)
    scale[scale == 0.0] = 1.0
    return (_least_squares(a / scale, b, rcond).T / scale).T


def _stack(a: np.ndarray) -> np.ndarray:
    return np.concatenate([a.real, a.imag], axis=0)


def common_poles(
    s: Sequence[complex],
    f: np.ndarray,
    weight: np.ndarray,
    poles: Sequence[complex],
    iterations: int,
    constant: bool = False,
) -> np.ndarray:
    """Relocates `poles` common to the responses `f` (F x M, the columns at
    the points `s`) `iterations` times, minimizing sum |weight (fit - f)|^2
    (`weight` F x M). Every response has its own residues (and constant,
    with `constant`), which a QR factorization of its columns eliminates
    from the problem of the weighting function sigma [Deschrijver et al.
    2008]; the new poles are the zeros of sigma, made stable and sorted by
    magnitude. Returns the poles, pairs once (imaginary part > 0)."""
    s = np.asarray(s, complex)
    f = np.asarray(f, complex)
    w = np.asarray(weight, float)
    poles = np.asarray(poles, complex)
    for _ in range(iterations):
        phi = _basis(s, poles)
        m = phi.shape[1]
        base = np.hstack([phi, np.ones((len(s), 1))]) if constant else phi
        k = base.shape[1]
        rows, rhs = [], []
        for j in range(f.shape[1]):
            a = _stack(np.hstack([base, -f[:, j : j + 1] * phi]) * w[:, j : j + 1])
            b = _stack((f[:, j] * w[:, j])[:, None])[:, 0]
            scale = np.linalg.norm(a, axis=0)
            scale[scale == 0.0] = 1.0
            q, r = np.linalg.qr(a / np.concatenate([scale[:k], np.ones(m)]))
            rows.append(r[k:, k:])
            rhs.append(q[:, k:].T @ b)
        c_sigma = _scaled_lstsq(np.vstack(rows), np.concatenate(rhs))
        big_a = np.zeros((m, m))
        big_b = np.zeros(m)
        i = 0
        for p in poles:
            if p.imag > 0:
                big_a[i : i + 2, i : i + 2] = [[p.real, p.imag], [-p.imag, p.real]]
                big_b[i] = 2.0
                i += 2
            else:
                big_a[i, i] = p.real
                big_b[i] = 1.0
                i += 1
        moved = []
        for z in np.linalg.eigvals(big_a - np.outer(big_b, c_sigma)):
            if abs(z.imag) <= _REAL * abs(z):
                z = complex(-abs(z.real), 0.0)
            elif z.imag < 0:
                continue
            moved.append(complex(-abs(z.real), z.imag))
        poles = np.array(sorted(moved, key=abs), complex)
    return poles


def _unpack(x: np.ndarray, poles: np.ndarray) -> np.ndarray:
    """Complex residues (P x ...) from the real coefficients of `_basis`
    (rows of `x`)."""
    out, k = [], 0
    for p in poles:
        if p.imag > 0:
            out.append(x[k] + 1j * x[k + 1])
            k += 2
        else:
            out.append(x[k].astype(complex))
            k += 1
    return np.array(out)
