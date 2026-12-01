"""Line constants from the arrangement of the conductors of an overhead line.

From the positions, radii and resistances of the conductors and the
resistivity of the earth, :func:`line_constants` gives the series impedance
and the shunt admittance per km of the line at one frequency, as N x N
matrices of its N conductors; :meth:`LineConstants.per_km` writes them in the
form that the ``per_km`` field of a ``pi_line`` or ``bergeron_line`` takes
(``{"type": "matrix", ...}``), and :func:`frequency_table` gives them at many
frequencies. The parts (references in ``docs/python.md``):

* the earth return: Carson's integral evaluated numerically (``"carson"``,
  the default), Carson's series (``"carson_series"``; with
  ``series_terms=0`` the "modified" Carson equations of the distribution
  textbooks), the complex depth of Deri, Tevan, Semlyen and Castanheira
  (``"complex_depth"``), or a perfectly conducting earth (``"perfect"``);
* the internal impedance of a round conductor, solid or tubular, from the
  Bessel functions of Schelkunoff's formula, or a frequency-independent one
  from a geometric mean radius (``gmr_m``);
* bundles of subconductors on a circle and wires grounded at every tower
  (``phase=0``), eliminated by Kron's reduction (the conductors of a phase
  share its voltage and carry its current; a grounded wire is at 0 V).

The potential coefficients take the earth as a perfect conductor (images),
as is usual for the shunt admittance of overhead lines. Displacement
currents in the earth are neglected (the earth is a conductor), and its
permeability is that of free space.
"""

from __future__ import annotations

import cmath
import math
from dataclasses import dataclass
from typing import Iterable, Sequence

import numpy as np

__all__ = [
    "Conductor",
    "LineConstants",
    "line_constants",
    "frequency_table",
    "earth_return_impedance",
    "internal_impedance",
    "bessel_i0_i1_k0_k1",
    "CARSON_SERIES_MAX_K",
    "MU0",
    "EPS0",
]

#: Permeability of free space (H/m), the value 4 pi 1e-7 of line-constant
#: programs (the SI value since 2019 differs by 5.5e-10 relative).
MU0 = 4e-7 * math.pi
#: Permittivity of free space (F/m), 1 / (MU0 c^2).
EPS0 = 1.0 / (MU0 * 299_792_458.0**2)

EARTH_METHODS = ("carson", "carson_series", "complex_depth", "perfect")


@dataclass(frozen=True)
class Conductor:
    """One conductor of a line, or one bundle of subconductors.

    ``phase`` is the conductor of the line (1 to N) that it belongs to:
    conductors with the same number are in parallel (a phase of two
    circuits joined, or subconductors given one by one). ``phase=0`` is a
    wire grounded at every tower (an overhead ground wire), eliminated from
    the matrices. A ground wire that is to stay a conductor of the line
    gets its own number.

    ``x_m`` is the horizontal position and ``height_m`` the height above
    the earth (the average height over a span, usually the height at the
    tower minus two thirds of the sag). ``outer_radius_m`` and
    ``inner_radius_m`` (0 for a solid conductor) give the cross section of
    a tube that carries the current, with the dc resistance
    ``dc_resistance_ohm_per_km`` and the relative permeability
    ``relative_permeability``. With ``gmr_m`` (geometric mean radius of a
    stranded conductor) the internal impedance is instead
    R_dc + j omega mu0 / (2 pi) ln(r / GMR), the same at every frequency.

    A bundle has ``bundle`` subconductors (each as above) on a circle, the
    neighbouring ones ``bundle_spacing_m`` apart, with a horizontal side at
    the bottom: two side by side, three with one on top, four in a square.
    """

    phase: int
    x_m: float
    height_m: float
    outer_radius_m: float
    dc_resistance_ohm_per_km: float
    inner_radius_m: float = 0.0
    relative_permeability: float = 1.0
    gmr_m: float | None = None
    bundle: int = 1
    bundle_spacing_m: float = 0.0

    def subconductors(self) -> list[tuple[float, float]]:
        """The positions (x, height) of the subconductors."""
        n = self.bundle
        if n == 1:
            return [(self.x_m, self.height_m)]
        radius = self.bundle_spacing_m / (2.0 * math.sin(math.pi / n))
        start = -math.pi / 2.0 + math.pi / n
        return [
            (
                self.x_m + radius * math.cos(start + 2.0 * math.pi * k / n),
                self.height_m + radius * math.sin(start + 2.0 * math.pi * k / n),
            )
            for k in range(n)
        ]


@dataclass(frozen=True)
class LineConstants:
    """The constants of a line of N conductors at one frequency, per km."""

    frequency_hz: float
    #: How the earth return was computed, with the resistivity.
    earth: str
    #: Series impedance Z (N x N, complex, ohm/km).
    series_impedance_ohm_per_km: np.ndarray
    #: Nodal (Maxwell) capacitance matrix C (N x N, F/km).
    capacitance_f_per_km: np.ndarray

    @property
    def shunt_admittance_s_per_km(self) -> np.ndarray:
        """j omega C (N x N, complex, S/km)."""
        return 2j * math.pi * self.frequency_hz * self.capacitance_f_per_km

    def per_km(self, resistance: str = "matrix") -> dict:
        """R = Re Z, L = Im Z / omega and C as the ``per_km`` field of a
        ``pi_line`` or ``bergeron_line`` written with ``nodes`` (format
        "0.14"), in the order of the conductors 1 to N. The matrices are
        made exactly symmetric.

        ``resistance="modal"`` keeps of R only what is diagonal in the modes
        of L C: with W the modal transformation (W L W^T = 1,
        W^-T C W^-1 diagonal, the one the solver uses), R is replaced by
        W^-1 diag(W R W^T) W^-T. A ``bergeron_line`` lets every mode travel
        on its own and needs this (it rejects a resistance that couples the
        modes by more than 0.1, E231); the earth return of an untransposed
        line couples them more. The damping of each mode stays, the
        exchange of losses between modes is dropped, as in every
        constant-parameter line with a real transformation."""
        if resistance not in ("matrix", "modal"):
            raise ValueError(f"resistance must be 'matrix' or 'modal', got {resistance!r}")
        omega = 2.0 * math.pi * self.frequency_hz
        if omega <= 0.0:
            raise ValueError("per_km needs a frequency above 0 for the inductance")
        z = self.series_impedance_ohm_per_km
        r = 0.5 * (z.real + z.real.T)
        l = 0.5 * (z.imag + z.imag.T) / omega
        c = 0.5 * (self.capacitance_f_per_km + self.capacitance_f_per_km.T)
        if resistance == "modal":
            r = _modal_resistance(r, l, c)

        def rows(m: np.ndarray) -> list[list[float]]:
            m = 0.5 * (m + m.T)
            return [[float(v) for v in row] for row in m]

        return {
            "type": "matrix",
            "resistance_ohm_per_km": rows(r),
            "inductance_h_per_km": rows(l),
            "capacitance_f_per_km": rows(c),
        }


def _modal_resistance(r: np.ndarray, l: np.ndarray, c: np.ndarray) -> np.ndarray:
    """W^-1 diag(W R W^T) W^-T with the modes of L C: L = S S^T (Cholesky),
    S^T C S = Q diag Q^T, W = Q^T S^-1. Within modes of one velocity (to
    1e-9) the basis that diagonalizes R is taken, as the solver does."""
    s = np.linalg.cholesky(l)
    s_inv = np.linalg.inv(s)
    lam, q = np.linalg.eigh(s.T @ c @ s)
    b = s_inv @ r @ s_inv.T
    order = np.argsort(lam)
    lam, q = lam[order], q[:, order]
    start = 0
    n = len(lam)
    while start < n:
        end = start + 1
        while end < n and abs(lam[end] - lam[start]) <= 1e-9 * abs(lam).max():
            end += 1
        if end - start > 1:
            block = q[:, start:end]
            _, u = np.linalg.eigh(block.T @ b @ block)
            q[:, start:end] = block @ u
        start = end
    w = q.T @ s_inv
    modal = np.diag(np.diag(w @ r @ w.T))
    w_inv = np.linalg.inv(w)
    return w_inv @ modal @ w_inv.T


# --------------------------------------------------------------- Bessel


def _asymptotic_terms(n: int, z: complex, alternate: bool) -> complex:
    """sum_k (+-1)^k a_k(n) / z^k, a_k(n) = prod_{j<=k} (4n^2 - (2j-1)^2) / (k! 8^k),
    summed while the terms fall."""
    total = 1.0 + 0j
    term = 1.0 + 0j
    mu = 4.0 * n * n
    previous = math.inf
    for k in range(1, 80):
        term = term * (mu - (2 * k - 1) ** 2) / (k * 8.0 * z)
        size = abs(term)
        if size >= previous:
            break
        total += -term if (alternate and k % 2 == 1) else term
        previous = size
        if size < 1e-17 * abs(total):
            break
    return total


def bessel_i0_i1_k0_k1(z: complex) -> tuple[complex, complex, complex, complex]:
    """The scaled modified Bessel functions e^{-z} I0(z), e^{-z} I1(z),
    e^{z} K0(z), e^{z} K1(z) of a complex z with |arg z| <= pi/4, the
    sector of the internal impedance (its argument m r has arg pi/4) and
    of the real axis, where they are tested; other z are refused.

    For |z| <= 25 the power series of I0 and I1 and the integral
    K_n(z) = int_0^inf e^{-z cosh t} cosh(n t) dt by the trapezoidal rule
    (which converges exponentially for this integrand, analytic in a strip
    around the real axis); beyond, the asymptotic expansions (Hankel), whose
    error is about e^{-2|z|}."""
    z = complex(z)
    if not (z.real > 0.0 and abs(z.imag) <= z.real * (1.0 + 1e-12)):
        raise ValueError(f"needs |arg z| <= pi/4 (and z != 0), got {z}")
    if abs(z) > 25.0:
        root = cmath.sqrt(2.0 * math.pi * z)
        i0 = _asymptotic_terms(0, z, True) / root
        i1 = _asymptotic_terms(1, z, True) / root
        root_k = cmath.sqrt(math.pi / (2.0 * z))
        k0 = root_k * _asymptotic_terms(0, z, False)
        k1 = root_k * _asymptotic_terms(1, z, False)
        return i0, i1, k0, k1
    # I0 and I1: sum (z/2)^{2k} / (k!)^2 and (z/2) sum (z/2)^{2k} / (k! (k+1)!).
    q = 0.25 * z * z
    i0 = 1.0 + 0j
    i1 = 1.0 + 0j
    term0 = 1.0 + 0j
    term1 = 1.0 + 0j
    for k in range(1, 200):
        term0 = term0 * q / (k * k)
        term1 = term1 * q / (k * (k + 1))
        i0 += term0
        i1 += term1
        if abs(term0) < 1e-17 * abs(i0) and abs(term1) < 1e-17 * abs(i1):
            break
    i1 = i1 * 0.5 * z
    scale = cmath.exp(-z)
    # K0 and K1, scaled: int_0^inf e^{-z (cosh t - 1)} cosh(n t) dt.
    upper = math.acosh(1.0 + 45.0 / z.real)
    step = 0.05
    count = int(math.ceil(upper / step))
    t = np.arange(count + 1) * step
    e = np.exp(-z * (np.cosh(t) - 1.0))
    weights = np.full(count + 1, step)
    weights[0] = 0.5 * step
    k0 = complex(np.sum(weights * e))
    k1 = complex(np.sum(weights * e * np.cosh(t)))
    return i0 * scale, i1 * scale, k0, k1


# ---------------------------------------------------- internal impedance


def internal_impedance(
    frequency_hz: float,
    outer_radius_m: float,
    dc_resistance_ohm_per_km: float,
    inner_radius_m: float = 0.0,
    relative_permeability: float = 1.0,
) -> complex:
    """Internal impedance (ohm/km) of a round conductor, solid or a tube
    with the return outside [Schelkunoff 1934]: with m = sqrt(j omega mu / rho),
    a = m r_out and b = m r_in,

        Z = rho m / (2 pi r_out) (I0(a) K1(b) + K0(a) I1(b)) / (I1(a) K1(b) - I1(b) K1(a)),

    and for a solid conductor Z = rho m / (2 pi r) I0(a) / I1(a). The
    resistivity rho comes from the dc resistance and the cross section."""
    r_out, r_in = float(outer_radius_m), float(inner_radius_m)
    if not (r_out > 0.0 and 0.0 <= r_in < r_out):
        raise ValueError("needs 0 <= inner_radius_m < outer_radius_m")
    r_dc = dc_resistance_ohm_per_km / 1000.0
    if frequency_hz <= 0.0:
        return complex(dc_resistance_ohm_per_km)
    rho = r_dc * math.pi * (r_out * r_out - r_in * r_in)
    mu = relative_permeability * MU0
    omega = 2.0 * math.pi * frequency_hz
    m = cmath.sqrt(1j * omega * mu / rho)
    a = m * r_out
    if abs(a) < 1e-6:
        # Below the rounding of the formula: R_dc + j omega L_int.
        if r_in == 0.0:
            l_int = mu / (8.0 * math.pi)
        else:
            d = r_out * r_out - r_in * r_in
            l_int = mu / (2.0 * math.pi) * (
                r_in**4 * math.log(r_out / r_in) / (d * d) - (3.0 * r_in * r_in - r_out * r_out) / (4.0 * d)
            )
        return 1000.0 * (r_dc + 1j * omega * l_int)
    i0a, i1a, k0a, k1a = bessel_i0_i1_k0_k1(a)
    if r_in == 0.0:
        ratio = i0a / i1a
    else:
        b = m * r_in
        i0b, i1b, k0b, k1b = bessel_i0_i1_k0_k1(b)
        # Scaled: I(x) = e^x I~(x), K(x) = e^-x K~(x); divide both by e^{a-b}.
        e2 = cmath.exp(2.0 * (b - a))
        ratio = (i0a * k1b + e2 * k0a * i1b) / (i1a * k1b - e2 * i1b * k1a)
    return 1000.0 * rho * m / (2.0 * math.pi * r_out) * ratio


# --------------------------------------------------------- earth return

# Carson's series [Carson 1926; Dommel, EMTP Theory Book]. The constants
# that the literature rounds (-0.0386 and c2 = 1.3659315) are taken exactly:
# (1 - 2 gamma) / 4 and 5/4 - gamma + ln 2 (gamma: Euler's constant); the
# rounded -0.0386 is 7.8e-6 above, which moves Q by that much.
_EULER = 0.5772156649015329
_Q0 = (1.0 - 2.0 * _EULER) / 4.0
_C2 = 1.25 - _EULER + math.log(2.0)
#: The largest k of Carson's series with powers of k: the range in which
#: Dommel's EMTP Theory Book (chapter 4) sums the series (beyond it, the
#: asymptotic expansion). The terms grow like k^i / (i!)^2 before they fall,
#: so the rounding of their sum grows with k: measured against the integral,
#: 4e-15 at k = 5, 7e-13 at 10, 9e-9 at 20, 1e-4 at 30 and no digit at 40
#: (and k^i can overflow a float, at k = 60 with theta = 0).
CARSON_SERIES_MAX_K = 5.0


def _carson_series(k: float, theta: float, terms: int | None) -> complex:
    """P + j Q of Carson's series for k and theta; `terms` powers of k
    beyond the constant and logarithmic terms (None: until they are below
    1e-16 of the sum, at most 200). With powers of k (terms None or > 0),
    k above CARSON_SERIES_MAX_K is refused."""
    if terms != 0 and k > CARSON_SERIES_MAX_K:
        raise ValueError(
            f"Carson's series is used up to k = {CARSON_SERIES_MAX_K:g} (k = {k:.3g} here: "
            "a high frequency, a low earth resistivity or a far image); use earth='carson' "
            "(the integral) or 'complex_depth'"
        )
    p = math.pi / 8.0
    q = _Q0 + 0.5 * math.log(2.0 / k)
    b = {1: math.sqrt(2.0) / 6.0, 2: 1.0 / 16.0}
    c = {2: _C2}
    limit = 200 if terms is None else terms
    ln_k = math.log(k)
    for i in range(1, limit + 1):
        if i > 2:
            # |b_i| = |b_{i-2}| / (i (i + 2)); the sign is + for i = 1 to 4,
            # - for 5 to 8, + for 9 to 12, ...
            sign = 1.0 if ((i - 1) // 4) % 2 == 0 else -1.0
            b[i] = sign * abs(b[i - 2]) / (i * (i + 2))
        if i % 2 == 0 and i > 2:
            c[i] = c[i - 2] + 1.0 / i + 1.0 / (i + 2)
        bi = b[i]
        di = math.pi / 4.0 * bi
        ki = k**i
        cos_i, sin_i = math.cos(i * theta), math.sin(i * theta)
        r = i % 4
        if r == 1:
            dp, dq = -bi * ki * cos_i, bi * ki * cos_i
        elif r == 2:
            dp = bi * ((c[i] - ln_k) * ki * cos_i + theta * ki * sin_i)
            dq = -di * ki * cos_i
        elif r == 3:
            dp, dq = bi * ki * cos_i, bi * ki * cos_i
        else:
            dp = -di * ki * cos_i
            dq = -bi * ((c[i] - ln_k) * ki * cos_i + theta * ki * sin_i)
        p += dp
        q += dq
        if terms is None and abs(dp) + abs(dq) < 1e-16 * (abs(p) + abs(q)) and i > 8:
            break
    return complex(p, q)


_GAUSS = np.polynomial.legendre.leggauss(24)


def _carson_integral(a: float, b: float) -> complex:
    """J = int_0^inf e^{-a u} cos(b u) / (u + sqrt(u^2 + j)) du by
    Gauss-Legendre on intervals that follow its scales: the bend of the
    denominator near u = 1, the decay 1/a and the oscillation 1/b."""
    nodes, weights = _GAUSS
    upper = 42.0 / a
    width = min(0.125, 0.25 / a)
    if b > 0.0:
        width = min(width, 0.5 / b)
    total = 0j
    start = 0.0
    while start < upper:
        end = min(start + width, upper)
        u = 0.5 * (end - start) * nodes + 0.5 * (end + start)
        f = np.exp(-a * u) * np.cos(b * u) / (u + np.sqrt(u * u + 1j))
        total += 0.5 * (end - start) * complex(np.sum(weights * f))
        start = end
        # Wider steps where only the decay and the 1/u fall-off are left.
        grow = 1.25 * width
        if b > 0.0:
            grow = min(grow, 0.5 / b)
        width = min(grow, 0.5 / a, max(width, 0.25 * start))
    return total


def earth_return_impedance(
    height_i_m: float,
    height_j_m: float,
    distance_m: float,
    frequency_hz: float,
    earth_resistivity_ohm_m: float,
    method: str = "carson",
    series_terms: int | None = None,
) -> complex:
    """The earth-return correction (ohm/km) of the self (i = j, distance 0)
    or mutual impedance of conductors at the heights h_i and h_j, the
    horizontal distance x apart, over an earth of resistivity rho:

        carson:        j omega mu0 / pi * J,
                       J = int_0^inf e^{-(h_i + h_j) l} cos(x l) / (l + sqrt(l^2 + j omega mu0 / rho)) dl
        carson_series: omega mu0 / pi * (P + j Q) of Carson's series in k and
                       theta, k = D' sqrt(omega mu0 / rho), D' the distance to
                       the image, theta its angle from the vertical; with
                       powers of k only up to k = CARSON_SERIES_MAX_K (5)
        complex_depth: j omega mu0 / (2 pi) ln(|D'' | / D'), D'' to the image
                       at the complex depth p = sqrt(rho / (j omega mu0))
        perfect:       0
    """
    if method not in EARTH_METHODS:
        raise ValueError(f"method must be one of {EARTH_METHODS}, got {method!r}")
    if method == "perfect" or frequency_hz <= 0.0:
        return 0j
    if not earth_resistivity_ohm_m > 0.0:
        raise ValueError("earth_resistivity_ohm_m must be > 0 (use method='perfect' for a perfect earth)")
    omega = 2.0 * math.pi * frequency_hz
    h = height_i_m + height_j_m
    x = abs(distance_m)
    alpha = math.sqrt(omega * MU0 / earth_resistivity_ohm_m)
    per_m: complex
    if method == "carson":
        per_m = 1j * omega * MU0 / math.pi * _carson_integral(alpha * h, alpha * x)
    elif method == "carson_series":
        d_image = math.hypot(h, x)
        theta = math.atan2(x, h)
        per_m = omega * MU0 / math.pi * _carson_series(alpha * d_image, theta, series_terms)
    else:
        depth = cmath.sqrt(earth_resistivity_ohm_m / (1j * omega * MU0))
        per_m = 1j * omega * MU0 / (2.0 * math.pi) * cmath.log(
            cmath.sqrt((h + 2.0 * depth) ** 2 + x * x) / math.hypot(h, x)
        )
    return 1000.0 * per_m


# ------------------------------------------------------------ the line


def _check(conductors: Sequence[Conductor]) -> int:
    if not conductors:
        raise ValueError("no conductors")
    n = max(c.phase for c in conductors)
    for c in conductors:
        if c.phase < 0:
            raise ValueError(f"phase must be >= 0, got {c.phase}")
        if not (c.height_m > 0.0 and c.outer_radius_m > 0.0 and c.dc_resistance_ohm_per_km > 0.0):
            raise ValueError(f"height, radius and resistance must be > 0: {c}")
        if c.bundle < 1 or (c.bundle > 1 and not c.bundle_spacing_m > 0.0):
            raise ValueError(f"a bundle needs bundle >= 1 and bundle_spacing_m > 0: {c}")
        if c.gmr_m is not None and not (0.0 < c.gmr_m <= c.outer_radius_m):
            raise ValueError(f"gmr_m must be in (0, outer_radius_m]: {c}")
    missing = sorted(set(range(1, n + 1)) - {c.phase for c in conductors})
    if n == 0 or missing:
        raise ValueError(f"the conductors of the line are 1 to N without gaps; missing {missing or [1]}")
    return n


def line_constants(
    conductors: Iterable[Conductor],
    frequency_hz: float,
    earth_resistivity_ohm_m: float = 100.0,
    earth: str = "carson",
    series_terms: int | None = None,
) -> LineConstants:
    """The series impedance and the capacitance per km of the line of
    `conductors` at `frequency_hz` (see the module documentation).

    Z of every pair of subconductors is Z_int (on the diagonal) +
    j omega mu0 / (2 pi) ln(D' / d) + the earth return, with d the distance
    (the radius on the diagonal) and D' the distance to the image; the
    potential coefficients are ln(D' / d) / (2 pi eps0). With A the matrix
    that gives the voltages of the subconductors from those of the N
    conductors (1 where a subconductor belongs to a conductor, 0 for a
    grounded wire), Z_N = (A^T Z^-1 A)^-1 and C_N = A^T P^-1 A."""
    conductors = list(conductors)
    n = _check(conductors)
    if earth not in EARTH_METHODS:
        raise ValueError(f"earth must be one of {EARTH_METHODS}, got {earth!r}")
    subs = []  # (phase, x, height, conductor)
    for c in conductors:
        for x, y in c.subconductors():
            if not y > 0.0:
                raise ValueError(f"a subconductor of {c} is not above the earth")
            subs.append((c.phase, x, y, c))
    m = len(subs)
    omega = 2.0 * math.pi * frequency_hz
    z = np.zeros((m, m), complex)
    p = np.zeros((m, m))
    for i, (_, xi, yi, ci) in enumerate(subs):
        for j, (_, xj, yj, cj) in enumerate(subs):
            if i == j:
                d = ci.outer_radius_m
            else:
                d = math.hypot(xi - xj, yi - yj)
                if not d > 0.0:
                    raise ValueError("two subconductors at one place")
            image = math.hypot(xi - xj, yi + yj)
            geometric = math.log(image / d)
            # Potential coefficient per km of line, so that P^-1 is in F/km.
            p[i, j] = geometric / (2.0 * math.pi * EPS0) / 1000.0
            zij = 1j * omega * MU0 / (2.0 * math.pi) * geometric * 1000.0
            zij += earth_return_impedance(yi, yj, xi - xj, frequency_hz, earth_resistivity_ohm_m, earth, series_terms)
            if i == j:
                if ci.gmr_m is not None:
                    zij += ci.dc_resistance_ohm_per_km + 1j * omega * MU0 / (2.0 * math.pi) * math.log(
                        ci.outer_radius_m / ci.gmr_m
                    ) * 1000.0
                else:
                    zij += internal_impedance(
                        frequency_hz,
                        ci.outer_radius_m,
                        ci.dc_resistance_ohm_per_km,
                        ci.inner_radius_m,
                        ci.relative_permeability,
                    )
            z[i, j] = zij
    a = np.zeros((m, n))
    for i, (phase, *_rest) in enumerate(subs):
        if phase > 0:
            a[i, phase - 1] = 1.0
    # Kron's reduction: equal voltages within a conductor, 0 on grounded wires.
    z_n = np.linalg.inv(a.T @ np.linalg.inv(z) @ a)
    c_n = a.T @ np.linalg.inv(p) @ a
    names = {
        "carson": "Carson's integral (numerical)",
        "carson_series": "Carson's series"
        + (" (all terms)" if series_terms is None else f" ({series_terms} terms of k)"),
        "complex_depth": "complex depth (Deri et al. 1981)",
        "perfect": "perfectly conducting earth",
    }
    text = names[earth] + ("" if earth == "perfect" else f", {earth_resistivity_ohm_m:g} ohm m")
    return LineConstants(
        frequency_hz=float(frequency_hz),
        earth=text,
        series_impedance_ohm_per_km=z_n,
        capacitance_f_per_km=c_n,
    )


def frequency_table(
    conductors: Iterable[Conductor],
    frequencies_hz: Iterable[float],
    earth_resistivity_ohm_m: float = 100.0,
    earth: str = "carson",
    series_terms: int | None = None,
) -> list[LineConstants]:
    """:func:`line_constants` at every frequency of `frequencies_hz`: the
    series impedance Z(omega) and the shunt admittance j omega C per km."""
    conductors = list(conductors)
    return [
        line_constants(conductors, f, earth_resistivity_ohm_m, earth, series_terms)
        for f in frequencies_hz
    ]
