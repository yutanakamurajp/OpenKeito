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
from typing import TYPE_CHECKING, Iterable, Sequence

import numpy as np

if TYPE_CHECKING:
    from .rational import RationalFunction, RationalMatrix

__all__ = [
    "Conductor",
    "LineConstants",
    "line_constants",
    "frequency_table",
    "earth_return_impedance",
    "internal_impedance",
    "bessel_i0_i1_k0_k1",
    "CARSON_SERIES_MAX_K",
    "FIT_TOLERANCE",
    "FittedLine",
    "FittedMode",
    "fit_frequencies",
    "fit_line",
    "FittedPhaseDomainLine",
    "TrappedCharge",
    "fit_phase_domain_line",
    "MU0",
    "EPS0",
]

#: Permeability of free space (H/m), the value 4 pi 1e-7 of line-constant
#: programs (the SI value since 2019 differs by 5.5e-10 relative).
MU0 = 4e-7 * math.pi
_SPEED_OF_LIGHT = 299_792_458.0
#: Permittivity of free space (F/m), 1 / (MU0 c^2).
EPS0 = 1.0 / (MU0 * _SPEED_OF_LIGHT**2)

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


# --------------------------------------------------- frequency-dependent line

#: The largest error of a fit that `fit_line` accepts without a warning
#: (relative for the characteristic admittance, absolute for the
#: propagation function, whose magnitude is at most 1).
FIT_TOLERANCE = 1e-3
#: The check between the points of the table (`_points_between`): at least
#: `_PER_INTERVAL` frequencies in every interval, `_PER_TURN` in the band in
#: which the phase between the two ends of the search of the delay turns
#: once, and about `_MOST_BETWEEN` in all at most.
_PER_INTERVAL = 4
_PER_TURN = 16
_MOST_BETWEEN = 100_000
#: Points of the table closer together than this fraction of both gaps beside
#: them count as one where it is interpolated (`_spread`).
_TOO_CLOSE = 0.25
#: The delay is searched down to this fraction below the phase delay at the
#: highest frequency, and not below length/c.
_DELAY_SEARCH = 0.2
#: The fractions below length/c tried, in this order, when no delay of
#: length/c or more gives a fit within the tolerance.
_BELOW_LIGHT = np.geomspace(1e-5, 1e-2, 7)
#: A delay below this times length/c is over 1 % faster than light: the fit
#: does not count as within the tolerance (the margin is for the rounding of
#: the last of `_BELOW_LIGHT`).
_FASTEST = 0.99 * (1.0 - 1e-9)
#: |A| up to this counts as at most 1: a line without losses has |A| = 1 up to
#: rounding (the validation takes the same limit, W233).
_PASSIVE_MAGNITUDE = 1.0 + 1e-9
#: A point of the table is rough when it lies further than this times the
#: tolerance from the polynomial through its neighbours (`_ModeBetween`): a
#: smooth line of 10 points per decade is below 0.07 of 1e-3.
_ROUGH = 0.1
#: Rough points explain an error of the fit up to this times the largest of
#: their distances from that polynomial. A larger one has another reason: too few
#: poles, or numbers that are off by an amount that changes gently with the
#: frequency (13 to 226 times). Sharp kinks gave up to 7.5 times but for one step of
#: the resistance (18), smooth tables of 10 points per decade with too few poles
#: 19 times and more.
_EXPLAINED = 10.0
#: In the second attempt for Yc of a table with rough points the tolerance is
#: larger by this times what its distance from that polynomial has above that:
#: the first of these with which some number of poles meets it (with the last
#: the closest one is taken, when none does).
_ALLOWANCES = (3.0, 10.0, 30.0, 100.0, 300.0)
#: Of the fits that meet it the one with the fewest poles is taken whose plain
#: error is within this of the smallest.
_NEAR_BEST = 1.2
#: No fit of the second attempt is further off the table (not: off the line that
#: it stands for) anywhere than this times the smallest largest error of the
#: first.
_MOST_IN_ROUGH = 5.0
#: The default band of `fit_frequencies` in Hz.
FIT_BAND_HZ = (0.1, 1.0e6)


def fit_frequencies(
    low_hz: float = FIT_BAND_HZ[0],
    high_hz: float = FIT_BAND_HZ[1],
    per_decade: int = 10,
    include: Iterable[float] = (50.0, 1.0e4),
    dc: bool = False,
) -> np.ndarray:
    """Frequencies for :func:`frequency_table` and :func:`fit_line`:
    `per_decade` points per decade from `low_hz` to `high_hz`, and the
    frequencies of `include` (the fundamental and the reference frequency
    of the transformation, which `fit_line` needs among the points). With
    `dc`, 0 Hz comes first (for :func:`fit_phase_domain_line`;
    :func:`line_constants` gives the dc resistances there)."""
    if not (0.0 < low_hz < high_hz) or per_decade < 1:
        raise ValueError("fit_frequencies needs 0 < low_hz < high_hz and per_decade >= 1")
    count = int(round(math.log10(high_hz / low_hz) * per_decade))
    points = [low_hz * (high_hz / low_hz) ** (k / count) for k in range(count + 1)]
    for f in include:
        if not any(abs(f - p) <= 1e-9 * f for p in points):
            points.append(float(f))
    if dc:
        points.append(0.0)
    return np.array(sorted(points))


@dataclass
class FittedMode:
    """One mode of a fitted line."""

    #: The delay taken out of the propagation function, in seconds.
    travel_time_s: float
    #: Yc(s) in S.
    characteristic_admittance: "RationalFunction"
    #: P(s) = A(s) exp(s tau), dimensionless.
    propagation: "RationalFunction"
    #: Largest relative error of Yc and absolute error of A over the band: at
    #: the points of the table and between them, where the table is
    #: interpolated.
    characteristic_admittance_error: float
    propagation_error: float
    #: The same at the fundamental frequency.
    characteristic_admittance_error_at_fundamental: float
    propagation_error_at_fundamental: float
    #: Smallest Re Yc(j omega) / |Yc(j omega)| and largest |A(j omega)| on a
    #: dense grid from 1e-3 times the lowest to 1e3 times the highest
    #: frequency of the table (> 0 and <= 1 in a passive line: necessary, not
    #: sufficient).
    least_conductance_ratio: float
    largest_propagation_magnitude: float
    #: How far the table leaves Yc (relative) and A (absolute) open between
    #: its points: the largest difference of its interpolation through six
    #: and through four points. Above the tolerance the table is too coarse,
    #: or its numbers have too few digits, for the errors to mean much
    #: (infinite with fewer than five points).
    interpolation_doubt: float = 0.0
    #: Where the table is not smooth, when the fit that was taken misses the
    #: tolerance: the stretches (the frequencies in Hz of the smooth points beside them, or
    #: the end of the table) for Yc and for A, and the largest error of each
    #: outside its own (None where it has none).
    rough_bands_hz: tuple[Sequence[tuple[float, float]], Sequence[tuple[float, float]]] = ((), ())
    errors_away: tuple[float | None, float | None] = (None, None)


@dataclass
class FittedLine:
    """A line of N conductors fitted for a ``frequency_dependent_line``."""

    length_km: float
    #: W (N x N): the voltages of the modes from those of the conductors,
    #: v_mode = W v; the currents of the conductors are i = W^T i_mode.
    transform: np.ndarray
    modes: list[FittedMode]
    frequency_range_hz: tuple[float, float]
    reference_frequency_hz: float
    fundamental_frequency_hz: float | None
    #: Largest |M_jk| / sqrt(|M_jj M_kk|) over the table of the impedance
    #: and the admittance in modal quantities: what a constant real
    #: transformation leaves out (0 when it diagonalizes both exactly).
    transform_error: float
    tolerance: float

    @property
    def within_tolerance(self) -> bool:
        """Whether every mode follows the table within `tolerance`, the table
        says enough between its points, and no delay is over 1 % shorter than
        length/c."""
        return all(
            m.characteristic_admittance_error <= self.tolerance
            and m.propagation_error <= self.tolerance
            and m.interpolation_doubt <= self.tolerance
            and not _too_fast(m.travel_time_s, self.length_km)
            for m in self.modes
        )

    def component(self, name: str, nodes: Sequence[Sequence[str]] | None = None, buses: Sequence | None = None) -> dict:
        """The ``frequency_dependent_line`` (model format "0.15") between
        `nodes` ([[from], [to]], one node per conductor) or `buses` (three
        phases)."""
        if (nodes is None) == (buses is None):
            raise ValueError("give nodes or buses")
        c: dict = {"type": "frequency_dependent_line", "name": name}
        if nodes is not None:
            c["nodes"] = [list(end) for end in nodes]
        else:
            c["buses"] = list(buses)
        c["transform"] = [[float(v) for v in row] for row in self.transform]
        c["modes"] = [
            {
                "travel_time_s": float(m.travel_time_s),
                "characteristic_admittance": m.characteristic_admittance.to_json(
                    "poles_per_s", "residues_s_per_s", "constant_s"
                ),
                "propagation": m.propagation.to_json("poles_per_s", "residues_per_s", "constant"),
            }
            for m in self.modes
        ]
        fit = {
            "length_km": float(self.length_km),
            "frequency_range_hz": [float(f) for f in self.frequency_range_hz],
            "reference_frequency_hz": float(self.reference_frequency_hz),
            "characteristic_admittance_error": [float(m.characteristic_admittance_error) for m in self.modes],
            "propagation_error": [float(m.propagation_error) for m in self.modes],
            "transform_error": float(self.transform_error),
        }
        if self.fundamental_frequency_hz is not None:
            fit["fundamental_frequency_hz"] = float(self.fundamental_frequency_hz)
            fit["characteristic_admittance_error_at_fundamental"] = [
                float(m.characteristic_admittance_error_at_fundamental) for m in self.modes
            ]
            fit["propagation_error_at_fundamental"] = [float(m.propagation_error_at_fundamental) for m in self.modes]
        c["fit"] = fit
        return c


def _line_modes_transform(r: np.ndarray, l: np.ndarray, c: np.ndarray) -> np.ndarray:
    """W of the modes of L C (rows of length 1, the slowest mode first),
    as the solver computes it for a ``bergeron_line``: L = S S^T,
    S^T C S = Q diag Q^T, W = Q^T S^-1; within modes of one velocity the
    basis that diagonalizes R."""
    s = np.linalg.cholesky(l)
    s_inv = np.linalg.inv(s)
    lam, q = np.linalg.eigh(s.T @ c @ s)
    b = s_inv @ r @ s_inv.T
    order = np.argsort(-lam)
    lam, q = lam[order], q[:, order]
    n = len(lam)
    start = 0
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
    return w / np.linalg.norm(w, axis=1)[:, None]


def _off_diagonal(m: np.ndarray) -> float:
    d = np.sqrt(np.abs(np.diag(m)))
    ratio = np.abs(m) / np.outer(d, d)
    np.fill_diagonal(ratio, 0.0)
    return float(ratio.max()) if len(m) > 1 else 0.0


def _table_arrays(table) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    if isinstance(table, tuple):
        f, z, y = table
        return np.asarray(f, float), np.asarray(z, complex), np.asarray(y, complex)
    table = list(table)
    f = np.array([t.frequency_hz for t in table])
    z = np.array([t.series_impedance_ohm_per_km for t in table], complex)
    y = np.array([t.shunt_admittance_s_per_km for t in table], complex)
    return f, z, y


def _index_of(f: np.ndarray, value: float, what: str) -> int:
    k = int(np.argmin(np.abs(f - value)))
    if abs(f[k] - value) > 1e-9 * value:
        raise ValueError(
            f"the table has no point at the {what} {value:g} Hz; make it with fit_frequencies(include=...)"
        )
    return k


def _interpolate(x: np.ndarray, v: np.ndarray, q: np.ndarray, points: int) -> np.ndarray:
    """The values `v` (F x ...) given at the ascending `x`, at `q`: the
    polynomial through the `points` nearest points (as many on each side;
    one-sided at the ends)."""
    m = min(points, len(x))
    first = np.clip(np.searchsorted(x, q) - m // 2, 0, len(x) - m)
    at = first[:, None] + np.arange(m)
    out = np.zeros((len(q),) + v.shape[1:])
    for i in range(m):
        w = np.ones(len(q))
        for j in range(m):
            if j != i:
                w *= (q - x[at[:, j]]) / (x[at[:, i]] - x[at[:, j]])
        out += w.reshape((-1,) + (1,) * (v.ndim - 1)) * v[at[:, i]]
    return out


def _spread(x: np.ndarray) -> np.ndarray:
    """The indices of the ascending points `x` through which a table is
    interpolated: of points that stand closer together than `_TOO_CLOSE` of
    the gap on either side (50 Hz beside 50.12 Hz of a grid) one stays, the
    one that leaves the more even gaps, and the ends always stay.

    A polynomial through two points d apart, with the others h apart,
    multiplies the rounding of their numbers by about h / (2 d): by 46 for
    that pair with 10 points per decade, so that numbers of four digits (up
    to 5e-4 off) leave the table open by more than 1e-3. An even table
    multiplies it by 1.4, and by 3.1 at its ends; a pair a quarter of the
    gaps apart by 3.2. Without the point the gap is at most a quarter wider,
    so the interpolation loses little. The fit keeps every point."""
    gap = np.concatenate([[math.inf], np.diff(x), [math.inf]])
    end, keep, k = len(x) - 1, [], 0
    while k <= end:
        last = k
        for j in range(k + 1, end + 1):
            wide = x[j] - x[k]
            if wide >= _TOO_CLOSE * gap[k]:
                break
            if wide < _TOO_CLOSE * gap[j + 1] and (k, j) != (0, end):
                last = j
        if last in (k, end):
            keep.append(last)
        elif k == 0:
            keep.append(0)
        else:
            keep.append(min(range(k, last + 1), key=lambda i: max(x[i] - x[k - 1], x[last + 1] - x[i])))
        k = last + 1
    return np.array(keep)


def _points_between(f: np.ndarray, delay_range_s: float) -> np.ndarray:
    """Frequencies between the points `f` (> 0) of a table at which a fit is
    checked. Fits with the two ends of a search of the delay over
    `delay_range_s` turn against each other once per 1 / delay_range_s: they
    can agree at points about that far apart and differ between them. So
    every interval gets `_PER_TURN` points per turn, and at least
    `_PER_INTERVAL` for the parts that vary with log f."""
    count = np.maximum(np.ceil(np.diff(f) * delay_range_s * _PER_TURN), _PER_INTERVAL)
    if count.sum() > _MOST_BETWEEN:
        count = np.maximum(np.floor(count * (_MOST_BETWEEN / count.sum())), _PER_INTERVAL)
    return np.concatenate([np.geomspace(a, b, int(n) + 2)[1:-1] for a, b, n in zip(f[:-1], f[1:], count)])


def _around_poles(poles: np.ndarray, low_hz: float, high_hz: float) -> np.ndarray:
    """Frequencies around the complex poles in the band: a pole close to the
    imaginary axis makes a peak narrower than any grid chosen beforehand."""
    pairs = poles[poles.imag > 0]
    f = pairs.imag[:, None] + pairs.real[:, None] * np.array([-4, -2, -1, -0.5, 0, 0.5, 1, 2, 4])
    f = f.ravel() / (2.0 * math.pi)
    return f[(f > low_hz) & (f < high_hz)]


def _doubt(points: int, *differences: np.ndarray) -> float:
    """The largest difference of the interpolations through six and through
    four of the `points` of a table: how far it leaves its values open. With
    four points or fewer both are the same polynomial and say nothing."""
    return float(max(d.max() for d in differences)) if points > 4 else math.inf


class _ModeBetween:
    """One mode between the points of the table, and the errors of its fits
    there. Re Z, Im Z / omega, Re Y / omega and Im Y / omega vary slowly with
    log f and are interpolated through six points; Yc and A, whose phase
    turns fast, are computed from them. The difference from four points is
    the doubt of the table, which is taken off the errors: what the table
    does not say is not held against a fit."""

    def __init__(self, f, zk, yk, length_km: float, delay_range_s: float):
        w = 2.0 * math.pi * f
        self.f, self.length_km = f, length_km
        keep = _spread(np.log(f))
        self.log_f = np.log(f)[keep]
        self.values = np.stack([zk.real, zk.imag / w, yk.real / w, yk.imag / w], axis=1)[keep]
        self.grid = self._reference(_points_between(f, delay_range_s))
        self.doubt = _doubt(len(keep), self.grid[3], self.grid[4])
        self.points = f
        self.roughness = self._roughness(np.log(f))

    def _roughness(self, log_f):
        """How far Yc (relative) and A (absolute) of every point of the table lie
        from the polynomial through the six points beside it, without it
        (F x 2), and not less than the doubt of the interpolation next to it,
        which is all that the ends have. The larger one of a point and its two
        neighbours counts: a fit cannot turn sharply beside a kink either."""
        x, v, n = self.log_f, self.values, len(self.log_f)
        if n < 8:
            return np.zeros((len(log_f), 2))
        w = 2.0 * math.pi * np.exp(x)
        others = v.copy()
        for i in range(1, n - 1):
            rest = np.arange(n) != i
            others[i] = _interpolate(x[rest], v[rest], x[i : i + 1], 6)[0]
        (yc, _, a), (yo, _, ao) = (
            _mode_functions(q[:, 0] + 1j * w * q[:, 1], w * (q[:, 2] + 1j * q[:, 3]), self.length_km) for q in (v, others)
        )
        own = np.stack([np.abs(yo - yc) / np.abs(yc), np.abs(ao - a)], axis=1)
        doubt = np.zeros((n - 1, 2))
        interval = np.searchsorted(x, np.log(self.grid[0].imag / (2.0 * math.pi))) - 1
        np.maximum.at(doubt, np.clip(interval, 0, n - 2), np.stack(self.grid[3:], axis=1))
        own[:-1], own[1:] = np.maximum(own[:-1], doubt), np.maximum(own[1:], doubt)
        own = np.maximum(own, np.maximum(np.vstack([own[1:], own[-1:]]), np.vstack([own[:1], own[:-1]])))
        # A point that was left out (`_spread`) takes the larger of the two beside it.
        low = np.clip(np.searchsorted(x, log_f + 1e-9) - 1, 0, n - 1)
        high = np.clip(np.searchsorted(x, log_f - 1e-9), 0, n - 1)
        return np.maximum(own[low], own[high])

    def rough_bands(self, which: int, tolerance: float, error: float) -> list[tuple[float, float]]:
        """The stretches in which Yc (0) or A (1) of the table is rough, each
        from the smooth point below it to the one above (or to the end of the
        table); stretches that touch are one. None when the highest frequency
        and most of the points are rough: such a table is too coarse, or its
        numbers have too few digits, for the whole band. None either when the
        roughness does not explain the `error` of the fit."""
        rough = self.roughness[:, which] > _ROUGH * tolerance
        if rough[-1] and 2 * np.count_nonzero(rough) > len(rough):
            return []
        if error > _EXPLAINED * self.roughness[:, which].max():
            return []
        edges = np.flatnonzero(np.diff(np.concatenate([[False], rough, [False]]).astype(int)))
        bands: list[tuple[float, float]] = []
        for first, after in zip(edges[::2], edges[1::2]):
            low, high = float(self.points[max(first - 1, 0)]), float(self.points[min(after, len(rough) - 1)])
            if bands and low <= bands[-1][1]:
                low = bands.pop()[0]
            bands.append((low, high))
        return bands

    def only_outside(self, bands_hz):
        """For the errors outside `bands_hz`: infinite allowance within them, 1
        elsewhere. The points at their ends are outside, but for the first and
        the last of the table: these belong to a stretch that reaches them."""
        ends = self.points[0], self.points[-1]

        def slack(f):
            within = np.zeros(np.shape(f), bool)
            for low, high in bands_hz:
                above = f >= low * (1.0 - 1e-9) if low == ends[0] else f > low * (1.0 + 1e-9)
                below = f <= high * (1.0 + 1e-9) if high == ends[1] else f < high * (1.0 - 1e-9)
                within |= above & below
            return np.where(within, math.inf, 1.0)

        return slack

    def slack_yc(self, f, tolerance: float, allowance: float):
        """The factor of the tolerance of Yc at `f`: 1 where the table is smooth."""
        rough = np.maximum(self.roughness[:, 0] - _ROUGH * tolerance, 0.0)
        last = len(rough) - 1
        low = np.clip(np.searchsorted(self.points, f * (1.0 + 1e-9)) - 1, 0, last)
        high = np.clip(np.searchsorted(self.points, f * (1.0 - 1e-9)), 0, last)
        return 1.0 + allowance * np.maximum(rough[low], rough[high]) / tolerance

    def _functions(self, f, points):
        w = 2.0 * math.pi * f
        r, l, g, c = _interpolate(self.log_f, self.values, np.log(f), points).T
        return _mode_functions(r + 1j * w * l, w * (g + 1j * c), self.length_km)

    def _reference(self, f):
        """s, Yc and A at `f`, and their doubts."""
        yc, _, a = self._functions(f, 6)
        yc4, _, a4 = self._functions(f, 4)
        return 2j * math.pi * f, yc, a, np.abs(yc4 - yc) / np.abs(yc), np.abs(a4 - a)

    def _at(self, fit):
        """The grid, and the frequencies around the complex poles of `fit`."""
        yield self.grid
        f = _around_poles(fit.poles, self.f[0], self.f[-1])
        if len(f):
            yield self._reference(f)

    def yc_error(self, fit, slack=None) -> float:
        slack = slack or (lambda f: 1.0)
        return max(
            float(np.max((np.abs(fit(s) - yc) / np.abs(yc) - e) / slack(s.imag / (2.0 * math.pi))))
            for s, yc, _, e, _ in self._at(fit)
        )

    def a_error(self, fit, tau: float, slack=None) -> float:
        slack = slack or (lambda f: 1.0)
        return max(
            float(np.max((np.abs(fit(s) * np.exp(-s * tau) - a) - e) / slack(s.imag / (2.0 * math.pi))))
            for s, _, a, _, e in self._at(fit)
        )


def _too_fast(delay_s: float, length_km: float) -> bool:
    """Whether a wave that takes `delay_s` is over 1 % faster than light."""
    return delay_s < _FASTEST * length_km * 1e3 / _SPEED_OF_LIGHT


def _rough_part(what: str, bands_hz, error: float) -> str:
    """The warning for a table whose `what` is not smooth in `bands_hz`."""
    where = ", ".join(f"{a:.3g} to {b:.3g} Hz" for a, b in bands_hz[:4]) + (", ..." if len(bands_hz) > 4 else "")
    return (
        f"{what} of the table is not smooth ({where}): its points lie off the curve through their neighbours (a kink, "
        f"rounding or noise), and no fit follows them there; everywhere else the largest error of {what} is {error:.2e}. "
        "Mend the numbers of the table there, or start the table above them (end it below them, where they are at its "
        "top) when the study does not need the frequencies left out; a gap in the table does not help"
    )


def _faster_than_light(delay_s: float, length_km: float, high_hz: float) -> str | None:
    """The warning for a table whose wave, with the phase delay `delay_s` at
    its highest frequency, is over 1 % faster than light."""
    if not _too_fast(delay_s, length_km):
        return None
    light = length_km * 1e3 / _SPEED_OF_LIGHT
    return (
        f"the wave of the table is {light / delay_s:.4g} times as fast as light at {high_hz:g} Hz; check the units "
        "of the table (ohm and S per km) and its frequencies (Hz)"
    )


def _open_between(doubt: float, tolerance: float) -> str | None:
    """The warning for a table that leaves its values between the points open
    by `doubt`, more than `tolerance`."""
    if doubt <= tolerance:
        return None
    if math.isinf(doubt):
        return (
            "the table has too few points to tell what the line does between them (five above 0 Hz that are not close "
            "together are the least); give more points per decade (fit_frequencies(per_decade=...))"
        )
    return (
        f"the table does not say what the line does between its points (its interpolation is open by {doubt:.2e}, "
        f"the tolerance is {tolerance:g}); give more points per decade (fit_frequencies(per_decade=...)), or more "
        "digits if the numbers are rounded or measured"
    )


def _mode_functions(zk, yk, length_km: float):
    """Yc, the propagation constant per km and A of a mode, from its series
    impedance and shunt admittance per km."""
    yc, gamma = np.sqrt(yk / zk), np.sqrt(zk * yk)
    yc = np.where(yc.real < 0, -yc, yc)
    gamma = np.where(gamma.real < 0, -gamma, gamma)
    return yc, gamma, np.exp(-gamma * length_km)


def _second_choice(fits, loose, plain, tolerance: float):
    """Of the `fits` (pairs of the same number of poles, fewest first: with the
    weights of the first attempt, and with less weight on the rough part of
    the table) the first of the former that meets the tolerance as `loose`
    measures it. When none does, of all that meet it the one with the fewest
    poles among those whose `plain` error is near the smallest; None when no
    fit meets it."""
    meet = [(q, usual) for q, usual in fits if loose(q) <= tolerance]
    if any(usual for _, usual in meet):
        return next(q for q, usual in meet if usual)
    errors = [plain(q) for q, _ in meet]
    return next((q for (q, _), e in zip(meet, errors) if e <= _NEAR_BEST * min(errors)), None)


def fit_line(
    table,
    length_km: float,
    reference_frequency_hz: float = 1.0e4,
    fundamental_frequency_hz: float | None = 50.0,
    fundamental_weight: float = 100.0,
    tolerance: float = FIT_TOLERANCE,
    max_poles: int = 30,
) -> FittedLine:
    """Fits a frequency-dependent line of `length_km` to the series
    impedance and shunt admittance per km of `table`: the output of
    :func:`frequency_table`, or a tuple (frequencies in Hz, Z in ohm/km and
    Y in S/km as arrays F x N x N) of one's own.

    The modes [J. Marti 1982] use one constant real transformation W, that
    of L C at `reference_frequency_hz` (L = Im Z / omega and C = Im Y /
    omega there, as for a ``bergeron_line``); W Z W^T and W^-T Y W^-1 keep
    their diagonals and `transform_error` says how much is dropped. Every
    mode k has Yc = sqrt(Y_k / Z_k) and A = exp(-sqrt(Z_k Y_k) length); Yc
    and P = A exp(s tau) are fitted by vector fitting [Gustavsen and
    Semlyen 1999] with the fewest poles (0 to `max_poles`) that keep the
    error within `tolerance`, at the points of the table and between them,
    where the table is interpolated. The delay tau is searched below the
    phase delay at the highest frequency for the smallest error of P, down
    to length/c (up to 1 % less only when that meets the tolerance and
    length/c does not). The point at `fundamental_frequency_hz` (None: no weight) has the weight
    `fundamental_weight` in the least-squares problems, so that the steady
    state is close; its errors are recorded. A fit that misses the
    tolerance, or is not passive (Re Yc <= 0 or |A| > 1 somewhere: these
    are necessary conditions of passivity, not sufficient), gives a
    warning, and so do a table too coarse to be interpolated within the
    tolerance and a delay over 1 % shorter than length/c, which a table whose
    wave is faster than light asks for. Such a fit is returned as it is, but
    `within_tolerance` is false.

    A fit of a table that is not smooth in a part of the band (a kink,
    rounding or noise at low frequencies) can miss the tolerance there with any
    number of poles. Yc is then chosen by its error where the table is smooth.
    When Yc or A still misses the tolerance, the warnings give its rough
    stretches and the largest error everywhere else."""
    import warnings

    from .rational import fit_order, vector_fit

    f, z, y = _table_arrays(table)
    if not (len(f) >= 2 and np.all(np.diff(f) > 0) and f[0] > 0):
        raise ValueError("the table needs at least two frequencies above 0, ascending")
    if z.ndim != 3 or z.shape[1] != z.shape[2] or y.shape != z.shape or z.shape[0] != len(f):
        raise ValueError("Z and Y must be arrays of F x N x N")
    if not length_km > 0.0:
        raise ValueError("length_km must be > 0")
    n = z.shape[1]
    omega = 2.0 * math.pi * f
    s = 1j * omega
    k_ref = _index_of(f, reference_frequency_hz, "reference frequency")
    sym = lambda m: 0.5 * (m + m.T)  # noqa: E731
    w = _line_modes_transform(
        sym(z[k_ref].real), sym(z[k_ref].imag) / omega[k_ref], sym(y[k_ref].imag) / omega[k_ref]
    )
    w_inv = np.linalg.inv(w)
    zm = np.einsum("ij,fjk,lk->fil", w, z, w)
    ym = np.einsum("ji,fjk,kl->fil", w_inv, y, w_inv)
    transform_error = max(max(_off_diagonal(zm[k]), _off_diagonal(ym[k])) for k in range(len(f)))
    weight = np.ones(len(f))
    k_fund = None
    if fundamental_frequency_hz is not None:
        k_fund = _index_of(f, fundamental_frequency_hz, "fundamental frequency")
        weight[k_fund] = fundamental_weight
    dense = 1j * 2.0 * math.pi * np.logspace(math.log10(f[0]) - 3, math.log10(f[-1]) + 3, 2001)
    modes = []
    for k in range(n):
        zk, yk = zm[:, k, k], ym[:, k, k]
        yc, gamma, a = _mode_functions(zk, yk, length_km)
        tau_top = float(length_km * gamma[-1].imag / omega[-1])
        between = _ModeBetween(f, zk, yk, length_km, _DELAY_SEARCH * tau_top)

        def yc_error(fit, slack=None, yc=yc, between=between):
            at = slack(f) if slack else 1.0
            return max(float(np.max(np.abs(fit(s) - yc) / np.abs(yc) / at)), between.yc_error(fit, slack))

        yc_fit, yc_err, met = fit_order(s, yc, yc_error, tolerance, max_poles, weight / np.abs(yc))
        first_err = yc_err
        if not met and between.rough_bands(0, tolerance, yc_err):
            # The largest error of every order is that of the rough part of
            # the table, and says nothing of the rest: allow it there, and see
            # that the rest meets the tolerance. The weight of the fundamental
            # stays, also when its point is rough: the steady state follows the
            # table there, as in the first attempt.
            def allowed(allowance, between=between):
                return lambda q: between.slack_yc(q, tolerance, allowance)

            less = weight / allowed(_ALLOWANCES[0])(f)
            if k_fund is not None:
                less[k_fund] = weight[k_fund]
            fits = [
                (vector_fit(s, yc, order, w_fit / np.abs(yc)), w_fit is weight)
                for order in range(max_poles + 1)
                for w_fit in (weight, less)
            ]
            fits = [q for q in fits if q[0].constant > 0.0 and np.min(q[0](dense).real) > 0.0]
            # A pair of poles close to the axis can make a peak in the rough
            # part, where the allowance lets it through.
            fits = [q for q in fits if yc_error(q[0]) <= _MOST_IN_ROUGH * yc_err]
            for allowance in _ALLOWANCES:
                slack = allowed(allowance)
                new = _second_choice(fits, lambda q, slack=slack: yc_error(q, slack), yc_error, tolerance)
                if new is not None:
                    break
            else:
                new = min((q for q, _ in fits), key=lambda q: yc_error(q, slack), default=yc_fit)
            yc_fit, yc_err = new, yc_error(new)

        def p_of(tau, a=a):
            return a * np.exp(s * tau)

        def p_error(fit, tau, slack=None, a=a, between=between):
            at = slack(f) if slack else 1.0
            return max(float(np.max(np.abs(fit(s) * np.exp(-s * tau) - a) / at)), between.a_error(fit, tau, slack))

        def magnitude(fit):
            return float(max(np.max(np.abs(fit(dense))), abs(fit.constant)))

        search_order = min(max_poles, 16)

        def trial(shortfall):
            # The better of a constant (a line without losses) and a
            # strictly proper fit.
            tau = tau_top * (1.0 - shortfall)
            p = p_of(tau)
            return min(
                p_error(vector_fit(s, p, 0, weight), tau),
                p_error(vector_fit(s, p, search_order, weight, constant=False), tau),
            )

        def fit_propagation(tau):
            # The fewest poles within the tolerance and with |A| <= 1.
            def error(fit):
                e = p_error(fit, tau)
                largest = magnitude(fit) if e <= tolerance else 0.0
                return e if largest <= _PASSIVE_MAGNITUDE else tolerance * largest

            return tau, *fit_order(s, p_of(tau), error, tolerance, max_poles, weight, constant=False)

        # The delay lies below the phase delay at the highest frequency by a
        # fraction that ranges over decades (1e-4 for a line mode to 0.1 for
        # the earth mode): a logarithmic grid, then golden sections between
        # the neighbours of the best point. No wave is faster than light, so
        # the search ends at length/c: a shorter delay can fit the band as
        # well, but above the band its front comes too early. (A cable is
        # slower than the whole search.)
        light = length_km * 1e3 / _SPEED_OF_LIGHT
        widest = min(max(1.0 - light / tau_top, 0.0), _DELAY_SEARCH)
        grid = [0.0] + [x for x in np.logspace(-4.0, math.log10(_DELAY_SEARCH), 27) if x < widest] + [widest]
        tau, p_fit, _, met = fit_propagation(tau_top * (1.0 - _golden(trial, grid, 20)))
        if not met and widest < _DELAY_SEARCH:
            # The numbers of a table can ask for a delay a little below
            # length/c: a line rounded to few digits, a permittivity or a
            # speed of light rounded down, losses that turn no phase. The
            # first that meets the tolerance is taken; if none does, the
            # fit with length/c or more stays, for a shorter delay then only
            # bends the fit above the band.
            for less in _BELOW_LIGHT:
                other = fit_propagation(min(light, tau_top) * (1.0 - less))
                if other[3]:
                    tau, p_fit = other[:2]
                    break
        # What decided above may be |A| in place of the error.
        p_err = p_error(p_fit, tau)
        # The delay of the fit is never above that of the table, so this is
        # said of every table that is too fast, and of one nearly so whose fit
        # takes a shorter delay.
        if _too_fast(tau, length_km):
            too_fast = _faster_than_light(tau_top, length_km, f[-1]) or (
                f"the delay of the fit is that of a wave {light / tau:.4g} times as fast as light (the wave of the table "
                f"{light / tau_top:.4g} times at {f[-1]:g} Hz); check the units of the table (ohm and S per km) and its "
                "numbers"
            )
            warnings.warn(f"mode {k + 1}: {too_fast}", stacklevel=2)
        yc_dense = yc_fit(dense)
        # A second choice of Yc that meets the tolerance is as good as a first
        # one that does, and nothing is said of it. Whether the roughness explains
        # the error is asked of the first choice, as above.
        bands = (
            between.rough_bands(0, tolerance, first_err) if yc_err > tolerance else [],
            between.rough_bands(1, tolerance, p_err) if p_err > tolerance else [],
        )
        away = (
            yc_error(yc_fit, between.only_outside(bands[0])) if bands[0] else None,
            p_error(p_fit, tau, between.only_outside(bands[1])) if bands[1] else None,
        )
        modes.append(
            FittedMode(
                travel_time_s=tau,
                characteristic_admittance=yc_fit,
                propagation=p_fit,
                characteristic_admittance_error=yc_err,
                propagation_error=p_err,
                characteristic_admittance_error_at_fundamental=(
                    float(abs(yc_fit(s[k_fund]) - yc[k_fund]) / abs(yc[k_fund])) if k_fund is not None else math.nan
                ),
                propagation_error_at_fundamental=(
                    float(abs(p_fit(s[k_fund]) * np.exp(-s[k_fund] * tau) - a[k_fund])) if k_fund is not None else math.nan
                ),
                least_conductance_ratio=float(
                    min(np.min(yc_dense.real / np.abs(yc_dense)), 1.0 if yc_fit.constant > 0 else -1.0)
                ),
                largest_propagation_magnitude=magnitude(p_fit),
                interpolation_doubt=between.doubt,
                rough_bands_hz=bands,
                errors_away=away,
            )
        )
    line = FittedLine(
        length_km=float(length_km),
        transform=w,
        modes=modes,
        frequency_range_hz=(float(f[0]), float(f[-1])),
        reference_frequency_hz=float(f[k_ref]),
        fundamental_frequency_hz=None if k_fund is None else float(f[k_fund]),
        transform_error=transform_error,
        tolerance=tolerance,
    )
    for k, m in enumerate(modes, 1):
        if m.characteristic_admittance_error > tolerance or m.propagation_error > tolerance:
            warnings.warn(
                f"mode {k}: the fit misses the tolerance {tolerance:g} with {max_poles} poles "
                f"(Yc {m.characteristic_admittance_error:.2e}, A {m.propagation_error:.2e}, at the points of the table "
                "and between them)",
                stacklevel=2,
            )
        for what, bands, error in zip(("Yc", "A"), m.rough_bands_hz, m.errors_away):
            if bands:
                warnings.warn(f"mode {k}: {_rough_part(what, bands, error)}", stacklevel=2)
        too_open = _open_between(m.interpolation_doubt, tolerance)
        if too_open:
            warnings.warn(f"mode {k}: {too_open}", stacklevel=2)
        if m.least_conductance_ratio <= 0.0 or m.largest_propagation_magnitude > _PASSIVE_MAGNITUDE:
            warnings.warn(
                f"mode {k}: the fit is not passive (least Re Yc/|Yc| {m.least_conductance_ratio:.2e}, "
                f"largest |A| {m.largest_propagation_magnitude:.6f})",
                stacklevel=2,
            )
    return line


# ------------------------------------ frequency-dependent line in the phase domain

# The rule of fit_phase_domain_line. Every number was set by measurement on
# lines of our own while the fit was developed, not taken from the
# literature.
#: The largest error of Yc (relative to sqrt(|Yc_ii Yc_jj|)) and of H
#: (absolute), at the points of the table and between them.
PHASE_DOMAIN_TOLERANCE = 1e-3
#: The delay of a group is searched down to this fraction below the phase
#: delay of its fastest mode at the highest frequency.
_GROUP_DELAY_SEARCH = 0.05
#: No delay is searched below this times length/c: no wave is faster than
#: light, and above the band the front of a shorter delay comes too early. The
#: next is tried only when no candidate with the one before meets the rule:
#: with the front exactly at length/c a short line can ask for a correction far
#: beyond the rule, and 1e-4 less is mostly enough. (Four steps where
#: `fit_line` has seven, for every step tries all the candidates.)
_LEAST_DELAYS = (1.0, 1.0 - 1e-4, 1.0 - 1e-3, 0.99)
_RESIDUE_OVER_POLE = 10.0  # largest |R| / |p| of H
_TWO_PORT = 3e-3  # open and shorted halves at dc and the fundamental (2-norm, relative)
_CORRECTION = 1e-5  # largest ||passivity correction|| / ||Yc(inf)||
_TRAPPED_CHARGE = 1e-2  # largest departure of the trapped charge from the leakage
_USABLE_CORRECTION = 1e-3  # a fit outside the rule with a larger correction is passed over
_CHARGING = 1e-2  # largest `charging_error` of the fit that is preferred; not in the rule
_SINGULAR_VALUES = 1e-6  # dropped below this in the residues of H [GN08 IV-C]
_GROUPING_US = (0.5, 0.1)  # modes whose delays differ by less join a group
_LEAKAGE_TIME_CONSTANT_S = 30.0  # G = C/T [G08] (17)
_ENFORCE_MARGIN = 1.1


@dataclass
class TrappedCharge:
    """What the fitted line, open at both ends, keeps of a trapped charge
    from 0.1 s to 1 s after it is opened, in every direction of the charge
    (q = C l v for the voltages v of the N conductors). The leakage
    G = C/T alone takes 1 - exp(-0.9/T) in every direction (2.96 % for
    T = 30 s); the rest is what the fit adds."""

    #: The 2-norm of M(1 s) M(0.1 s)^-1 - exp(-0.9/T) I: the largest
    #: departure, over all directions, from the leakage (a fraction).
    departure: float
    #: 100 (1 - exp(-0.9/T)).
    leakage_percent: float
    #: Lost (%) with v = (1, -1/2, -1/2, 0, ...) and with all conductors at
    #: one voltage.
    three_phase_percent: float
    all_equal_percent: float
    #: The least and the most lost (%) over all directions (from the
    #: eigenvalues of M(1 s) M(0.1 s)^-1).
    least_percent: float
    most_percent: float


@dataclass
class FittedPhaseDomainLine:
    """A line of N conductors fitted for a ``phase_domain_line`` (model
    format "0.18") by :func:`fit_phase_domain_line`."""

    length_km: float
    frequency_range_hz: tuple[float, float]
    #: Yc(s) in S: constant (Yc at infinite frequency) and poles common to
    #: all entries, symmetric.
    characteristic_admittance: "RationalMatrix"
    #: The delay of every group of the propagation function, in seconds.
    travel_times_s: list[float]
    #: P_g(s) of every group: H(s) = sum_g P_g(s) exp(-s tau_g), applied to
    #: the current waves.
    propagation: list["RationalMatrix"]
    #: The shunt admittance added at each end (None when the fit is passive
    #: without it).
    passivity_correction: "RationalMatrix | None"
    #: The modes (numbered from the slowest at the highest frequency) of
    #: every group.
    groups: list[list[int]]
    #: The poles of every group of H, whether the residues of H were fitted
    #: with weights, and the grouping of the delays (us) of the candidate
    #: taken; how many candidates were tried.
    poles_per_group: int
    weighted: bool
    grouping_us: float
    candidates_tried: int
    #: Largest error of Yc (relative to sqrt(|Yc_ii Yc_jj|)) and of H
    #: (absolute) of the entries over the band: at the points of the table and
    #: between them, where the table is interpolated (above 0 Hz).
    characteristic_admittance_error: float
    propagation_error: float
    two_port_error: float
    largest_residue_over_pole: float
    leakage_time_constant_s: float
    least_eigenvalue_before_s: float
    least_eigenvalue_after_s: float
    correction_over_characteristic_admittance: float
    trapped_charge: TrappedCharge
    #: Whether every condition of the rule holds.
    within_rule: bool
    #: Whether Z at 0 Hz was extrapolated (the table has no 0 Hz point).
    dc_extrapolated: bool = False
    #: How far the table leaves Yc (relative) and H (absolute) open between
    #: its points (as in :class:`FittedMode`); above 1e-3 the rule does not
    #: hold.
    interpolation_doubt: float = 0.0
    #: Largest relative error (2-norm) of the admittance of one end with the
    #: other open, with the correction, at the points of the table from 5 Hz to
    #: 1 kHz (nan without any): how far the charging current can be off. Not in
    #: the rule, and not in the JSON: on lines of some km and less the
    #: correction can put it above 1e-2.
    charging_error: float = math.nan

    def propagation_at(self, s) -> np.ndarray:
        """H(s) at the points `s` (len(s) x N x N)."""
        s = np.atleast_1d(np.asarray(s, complex))
        return sum(p(s) * np.exp(-s * t)[:, None, None] for t, p in zip(self.travel_times_s, self.propagation))

    def admittance(self, s, correction: bool = True) -> tuple[np.ndarray, np.ndarray]:
        """The two-port [[A, B], [B, A]] of the fitted line at `s`
        (i = A v_own + B v_other at each end): A = (I - H^2)^-1 (I + H^2) Yc
        (+ the correction), B = -2 (I - H^2)^-1 H Yc."""
        s = np.atleast_1d(np.asarray(s, complex))
        yc, h = self.characteristic_admittance(s), self.propagation_at(s)
        i = np.eye(yc.shape[1])
        h2 = h @ h
        a = np.linalg.solve(i - h2, (i + h2) @ yc)
        b = -2.0 * np.linalg.solve(i - h2, h @ yc)
        if correction and self.passivity_correction is not None:
            a = a + self.passivity_correction(s)
        return a, b

    def component(self, name: str, nodes: Sequence[Sequence[str]] | None = None, buses: Sequence | None = None) -> dict:
        """The ``phase_domain_line`` (model format "0.18") between `nodes`
        ([[from], [to]], one node per conductor) or `buses` (three phases).
        The numbers are written in full (not rounded): a short line needs
        ten digits or more (docs/python.md)."""
        if (nodes is None) == (buses is None):
            raise ValueError("give nodes or buses")
        c: dict = {"type": "phase_domain_line", "name": name}
        if nodes is not None:
            c["nodes"] = [list(end) for end in nodes]
        else:
            c["buses"] = list(buses)
        c["characteristic_admittance"] = self.characteristic_admittance.to_json(
            "poles_per_s", "residues_s_per_s", "constant_s"
        )
        c["propagation"] = [
            {"travel_time_s": float(t), **p.to_json("poles_per_s", "residues_per_s", None)}
            for t, p in zip(self.travel_times_s, self.propagation)
        ]
        if self.passivity_correction is not None:
            c["passivity_correction"] = self.passivity_correction.to_json("poles_per_s", "residues_s_per_s", None)
        c["fit"] = {
            "length_km": float(self.length_km),
            "frequency_range_hz": [float(f) for f in self.frequency_range_hz],
            "characteristic_admittance_error": float(self.characteristic_admittance_error),
            "propagation_error": float(self.propagation_error),
            "two_port_error": float(self.two_port_error),
            "largest_residue_over_pole": float(self.largest_residue_over_pole),
            "leakage_time_constant_s": float(self.leakage_time_constant_s),
            "least_eigenvalue_before_s": float(self.least_eigenvalue_before_s),
            "least_eigenvalue_after_s": float(self.least_eigenvalue_after_s),
            "correction_over_characteristic_admittance": float(self.correction_over_characteristic_admittance),
            "trapped_charge_departure": float(self.trapped_charge.departure),
        }
        return c


def _assignment(cost: np.ndarray) -> list[int]:
    """The column of every row of the square `cost` that minimizes the sum
    (the Hungarian method with potentials, O(n^3))."""
    n = cost.shape[0]
    u = [0.0] * (n + 1)
    v = [0.0] * (n + 1)
    p = [0] * (n + 1)
    way = [0] * (n + 1)
    for i in range(1, n + 1):
        p[0] = i
        j0 = 0
        minv = [math.inf] * (n + 1)
        used = [False] * (n + 1)
        while True:
            used[j0] = True
            i0, delta, j1 = p[j0], math.inf, 0
            for j in range(1, n + 1):
                if not used[j]:
                    cur = cost[i0 - 1, j - 1] - u[i0] - v[j]
                    if cur < minv[j]:
                        minv[j], way[j] = cur, j0
                    if minv[j] < delta:
                        delta, j1 = minv[j], j
            for j in range(n + 1):
                if used[j]:
                    u[p[j]] += delta
                    v[j] -= delta
                else:
                    minv[j] -= delta
            j0 = j1
            if p[j0] == 0:
                break
        while j0:
            j1 = way[j0]
            p[j0] = p[j1]
            j0 = j1
    col = [0] * n
    for j in range(1, n + 1):
        col[p[j] - 1] = j - 1
    return col


class _Table:
    """The table of a line in the phase domain: with a point at 0 Hz first
    and the leakage G = C/T in Y; the modes of Y Z tracked from the highest
    frequency down; Yc = sqrt(Y Z) Z^-1 and H = exp(-sqrt(Y Z) l) (the
    current form, H^T of [GN08] (2))."""

    def __init__(self, table, length_km: float, fundamental_hz: float | None, leakage_s: float):
        f, z, y = _table_arrays(table)
        if not (len(f) >= 3 and np.all(np.diff(f) > 0) and f[0] >= 0.0):
            raise ValueError("the table needs at least three frequencies, ascending, from 0 Hz or above")
        if z.ndim != 3 or z.shape[1] != z.shape[2] or y.shape != z.shape or z.shape[0] != len(f):
            raise ValueError("Z and Y must be arrays of F x N x N")
        if not length_km > 0.0:
            raise ValueError("length_km must be > 0")
        if not leakage_s > 0.0:
            raise ValueError("leakage_time_constant_s must be > 0")
        self.dc_extrapolated = f[0] > 0.0
        if self.dc_extrapolated:
            # Linear in f through the two lowest points: the earth adds
            # omega mu0 / 8 per m, linear in f, at low frequencies.
            z0 = z[0].real - f[0] * (z[1].real - z[0].real) / (f[1] - f[0])
            f = np.concatenate([[0.0], f])
            z = np.concatenate([z0[None].astype(complex), z])
            y = np.concatenate([np.zeros_like(y[:1]), y])
        else:
            z = z.copy()
            z[0] = z[0].real
        n = z.shape[1]
        # C from the first point above 0 Hz (Y = j omega C).
        cap = y[1].imag / (2.0 * math.pi * f[1])
        self.capacitance_f_per_km = 0.5 * (cap + cap.T)
        self.leakage_s_per_km = self.capacitance_f_per_km / leakage_s
        w = 2.0 * math.pi * f[1:, None, None]
        keep = _spread(np.log(f[1:]))
        self.log_f = np.log(f[1:])[keep]
        self.values = np.stack([z[1:].real, z[1:].imag / w, y[1:].real / w, y[1:].imag / w], axis=1)[keep]
        y = y + self.leakage_s_per_km
        self.f, self.s, self.n, self.length = f, 2j * math.pi * f, n, float(length_km)
        self.k_fund = None if fundamental_hz is None else _index_of(f, fundamental_hz, "fundamental frequency")
        lam, t = np.linalg.eig(y @ z)
        g = np.sqrt(lam)
        g = np.where(g.real < 0, -g, g)
        ti = np.linalg.inv(t)
        # Track the modes from the highest frequency down by the overlap of
        # the left and right vectors of neighbouring points.
        order = np.argsort(-(g[-1].imag))
        g[-1], t[-1], ti[-1] = g[-1][order], t[-1][:, order], ti[-1][order]
        for k in range(len(f) - 2, -1, -1):
            overlap = np.abs(ti[k + 1] @ t[k]) * np.abs(ti[k] @ t[k + 1]).T
            c = _assignment(-overlap)
            g[k], t[k], ti[k] = g[k][c], t[k][:, c], ti[k][c]
        self.gamma = g
        self.yc = np.einsum("fij,fj,fjk->fik", t, g, ti) @ np.linalg.inv(z)
        self.h = np.einsum("fij,fj,fjk->fik", t, np.exp(-g * self.length), ti)
        self.modal = np.exp(-g * self.length)
        self.f_low = 0.2 * f[1]
        delays = g[-1].imag / self.s[-1].imag * self.length
        self.least_delay = float(delays.min())
        self.grid = self._reference(_points_between(f[1:], _GROUP_DELAY_SEARCH * float(delays.max())))
        self.doubt = _doubt(len(keep), self.grid[4], self.grid[5])

    def starting_poles(self, order: int) -> np.ndarray:
        """Real poles spaced logarithmically from a fifth of the lowest
        frequency above 0 Hz to the highest."""
        return -2.0 * math.pi * np.geomspace(self.f_low, self.f[-1], order).astype(complex)

    def groups(self, limit_us: float) -> list[list[int]]:
        """Modes whose phase delays at the highest frequency differ by less
        than `limit_us` from the next join a group (slowest first)."""
        tau = self.gamma[-1].imag / self.s[-1].imag * self.length * 1e6
        order = np.argsort(-tau)
        out = [[int(order[0])]]
        for a, b in zip(order[:-1], order[1:]):
            if tau[a] - tau[b] < limit_us:
                out[-1].append(int(b))
            else:
                out.append([int(b)])
        return out

    def _functions(self, f: np.ndarray, points: int) -> tuple[np.ndarray, np.ndarray]:
        """Yc and H at `f` > 0, from Z and Y interpolated as in
        :class:`_ModeBetween`."""
        w = 2.0 * math.pi * f[:, None, None]
        r, l, g, c = np.moveaxis(_interpolate(self.log_f, self.values, np.log(f), points), 1, 0)
        z, y = r + 1j * w * l, w * (g + 1j * c) + self.leakage_s_per_km
        lam, t = np.linalg.eig(y @ z)
        gamma = np.sqrt(lam)
        gamma = np.where(gamma.real < 0, -gamma, gamma)
        ti = np.linalg.inv(t)
        yc = np.einsum("fij,fj,fjk->fik", t, gamma, ti) @ np.linalg.inv(z)
        return yc, np.einsum("fij,fj,fjk->fik", t, np.exp(-gamma * self.length), ti)

    def _reference(self, f: np.ndarray):
        """s, Yc, the scale of its entries and H at `f`, and the doubts of Yc
        and H."""
        yc, h = self._functions(f, 6)
        yc4, h4 = self._functions(f, 4)
        d = np.sqrt(np.abs(np.einsum("fii->fi", yc)))
        scale = np.einsum("fi,fj->fij", d, d)
        return 2j * math.pi * f, yc, scale, h, np.abs(yc4 - yc) / scale, np.abs(h4 - h)

    def _at(self, poles: np.ndarray):
        """The grid between the points, and the frequencies around the
        complex ones of `poles`."""
        yield self.grid
        f = _around_poles(poles, self.f[1], self.f[-1])
        if len(f):
            yield self._reference(f)

    def yc_error(self, fit) -> float:
        """The largest error of a fit of Yc between the points, less the
        doubt of the table."""
        return max(float(np.max(np.abs(fit(s) - yc) / d - e)) for s, yc, d, _, e, _ in self._at(fit.poles))

    def h_error(self, fit, poles: np.ndarray) -> float:
        """The same of a fit of H with `poles`."""
        return max(float(np.max(np.abs(fit(s) - h) - e)) for s, _, _, h, _, e in self._at(poles))

    def halves(self, yc: np.ndarray, h: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
        """The open (A + B) and shorted (A - B) halves of the two-port."""
        i = np.eye(yc.shape[1])
        return np.linalg.solve(i + h, (i - h) @ yc), np.linalg.solve(i - h, (i + h) @ yc)


def _golden(fun, grid, iterations: int) -> float:
    """The point of `grid` with the least `fun`, refined by golden sections
    between its neighbours."""
    e = [fun(x) for x in grid]
    b = int(np.argmin(e))
    lo, hi = grid[max(b - 1, 0)], grid[min(b + 1, len(grid) - 1)]
    best = (e[b], grid[b])
    r = (math.sqrt(5.0) - 1.0) / 2.0
    x1, x2 = hi - r * (hi - lo), lo + r * (hi - lo)
    e1, e2 = fun(x1), fun(x2)
    for _ in range(iterations):
        if e1 <= e2:
            hi, x2, e2 = x2, x1, e1
            x1 = hi - r * (hi - lo)
            e1 = fun(x1)
        else:
            lo, x1, e1 = x1, x2, e2
            x2 = lo + r * (hi - lo)
            e2 = fun(x2)
        best = min(best, (e1, x1), (e2, x2))
    return best[1]


def _opened(halves, extra=0.0) -> np.ndarray:
    """The admittance of one end of a line whose other end is open, from the
    halves A + B and A - B of its two-port and an admittance at each end."""
    a, b = 0.5 * (halves[0] + halves[1]) + extra, 0.5 * (halves[0] - halves[1])
    return a - b @ np.linalg.solve(a, b)


def _fit_characteristic_admittance(c: _Table, order: int):
    """Yc with poles common to the entries of the upper triangle, the dc
    point weighted 100 and the fundamental 10, relative to
    sqrt(|Yc_ii Yc_jj|); returns the fit and its largest relative error, at
    the points of the table and between them."""
    from .rational import RationalMatrix, _basis, _scaled_lstsq, _stack, _unpack, common_poles

    s, yc, n = c.s, c.yc, c.n
    iu = np.triu_indices(n)
    f = yc[:, iu[0], iu[1]]
    dg = np.sqrt(np.abs(np.einsum("fii->fi", yc)))
    scale = np.einsum("fi,fj->fij", dg, dg)
    w = 1.0 / scale[:, iu[0], iu[1]]
    w[0] *= 100.0
    if c.k_fund is not None:
        w[c.k_fund] *= 10.0
    poles = common_poles(s, f, w, c.starting_poles(order), 15, constant=True)
    phi = np.hstack([_basis(s, poles), np.ones((len(s), 1))])
    d = np.zeros((n, n))
    res = np.zeros((len(poles), n, n), complex)
    for k, (i, j) in enumerate(zip(*iu)):
        x = _scaled_lstsq(_stack(phi * w[:, k : k + 1]), _stack((f[:, k] * w[:, k])[:, None])[:, 0])
        res[:, i, j] = res[:, j, i] = _unpack(x[:-1], poles)
        d[i, j] = d[j, i] = x[-1]
    fit = RationalMatrix(d, poles, res)
    return fit, max(float(np.max(np.abs(fit(s) - yc) / scale)), c.yc_error(fit))


class _Candidate:
    """H fitted with one grouping, number of poles per group and weight:
    the poles of every group from its modes (delay searched for the least
    error, not below `least_delay_s`: no mode of the group is faster than
    light), then the residues of all groups together in the phase domain
    ([GN08] (8)), dropping small singular values."""

    def __init__(self, c: _Table, groups, order: int, weighted: bool, rcond: float | None, least_delay_s: float = 0.0):
        from .rational import RationalMatrix, _basis, _scaled_lstsq, _stack, _unpack, common_poles

        s = c.s
        if weighted:
            w = np.sqrt(1.0 / np.maximum(np.abs(1.0 - c.modal).min(axis=1), 1e-4))
        else:
            w = np.ones(len(s))
        top = w.max()
        w[0] = max(w[0], 100.0 * top)
        if c.k_fund is not None:
            w[c.k_fund] = max(w[c.k_fund], 10.0 * top)
        self.groups, self.order, self.weighted = groups, order, weighted
        taus, poles = [], []
        for members in groups:
            resp = c.modal[:, members]
            ww = np.repeat(w[:, None], len(members), 1)
            tau_top = float(min(c.gamma[-1, members].imag / s[-1].imag) * c.length)

            def solve(tau, iterations, resp=resp, ww=ww):
                f = resp * np.exp(s * tau)[:, None]
                p = common_poles(s, f, ww, c.starting_poles(order), iterations)
                phi = _basis(s, p)
                x = _scaled_lstsq(_stack(phi * w[:, None]), _stack(f * w[:, None]))
                return p, float(np.sqrt(np.mean(np.abs((phi @ x - f) * w[:, None]) ** 2)))

            grid = [0.0] + list(np.logspace(-5, math.log10(_GROUP_DELAY_SEARCH), 14))
            widest = max(1.0 - least_delay_s / tau_top, 0.0)
            if widest < _GROUP_DELAY_SEARCH:
                grid = [x for x in grid if x < widest] + [widest]
            x = _golden(lambda q: solve(tau_top * (1.0 - q), 5)[1], grid, 10)
            taus.append(tau_top * (1.0 - x))
            poles.append(solve(taus[-1], 15)[0])
        n = c.n
        a = np.hstack([_basis(s, p) * np.exp(-s * t)[:, None] for t, p in zip(taus, poles)])
        x = _scaled_lstsq(_stack(a * w[:, None]), _stack(c.h.reshape(len(s), -1) * w[:, None]), rcond)
        self.taus, self.parts, k = taus, [], 0
        for p in poles:
            m = int(sum(2 if q.imag > 0 else 1 for q in p))
            self.parts.append(RationalMatrix(np.zeros((n, n)), p, _unpack(x[k : k + m].reshape(m, n, n), p)))
            k += m
        self.error = max(float(np.abs(self.h(s) - c.h).max()), c.h_error(self.h, np.concatenate(poles)))
        self.ratio = max(float(np.max(np.abs(g.residues) / np.abs(g.poles)[:, None, None])) for g in self.parts)

    def h(self, s) -> np.ndarray:
        s = np.atleast_1d(np.asarray(s, complex))
        return sum(p(s) * np.exp(-s * t)[:, None, None] for t, p in zip(self.taus, self.parts))


def _passivity_grid(tau: float, f_top: float, f_low: float, per_resonance: int, per_decade: int = 60) -> np.ndarray:
    """Frequencies of the check of passivity: `per_decade` points per decade
    from `f_low` to 100 `f_top`, and from a tenth of the first resonance of
    the longest delay `tau` to `f_top`, `per_resonance` points per
    resonance (at most 400,000)."""
    f = np.logspace(math.log10(f_low), math.log10(f_top) + 2, int((math.log10(f_top / f_low) + 2) * per_decade))
    lin = np.arange(0.05 / tau, f_top, 1.0 / (2.0 * tau) / per_resonance)[:400000]
    return np.unique(np.concatenate([f, lin]))


def _hermitian_halves(c: _Table, yc_fit, h_fit, f: np.ndarray) -> list[np.ndarray]:
    s = 2j * math.pi * f
    out = []
    for m in c.halves(yc_fit(s), h_fit(s)):
        out.append(0.5 * (m + np.conj(np.swapaxes(m, 1, 2))))
    return out


def _chunks(f: np.ndarray, size: int = 20000):
    return [f[k : k + size] for k in range(0, len(f), size)]


def _enforce(c: _Table, yc_fit, h_fit, f: np.ndarray):
    """A real symmetric conductance at each end, shaped by a band-pass
    filter around the violations [G08 V, (24)-(26)], on the diagonal blocks
    only [DGD09]: returns (correction or None, least eigenvalue before,
    norm of the correction over that of Yc(inf))."""
    from .rational import RationalMatrix

    viol_f, viol_m, worst = [], [], 0.0
    for fc in _chunks(f):
        for m in _hermitian_halves(c, yc_fit, h_fit, fc):
            e = np.linalg.eigvalsh(m)[:, 0]
            worst = min(worst, float(e.min()))
            k = e < 0
            viol_f.append(fc[k])
            viol_m.append(m[k])
    vf, vm = np.concatenate(viol_f), np.concatenate(viol_m)
    if len(vf) == 0:
        return None, worst, 0.0
    w1, w2 = 2.0 * math.pi * vf.min(), 2.0 * math.pi * vf.max()
    k0 = 1.01 * 10.0 * w2
    sv = 2j * math.pi * vf
    gain = (k0 * sv / ((sv + 0.1 * w1) * (sv + 10.0 * w2))).real
    d = np.zeros((c.n, c.n))
    for _ in range(400):
        e, t = np.linalg.eigh(vm + gain[:, None, None] * d)
        k = int(np.argmin(e[:, 0]))
        if e[k, 0] >= 0:
            break
        neg = np.minimum(e[k], 0.0)
        add = -(t[k] * neg) @ np.conj(t[k].T)
        d = d + _ENFORCE_MARGIN * (add.real + add.real.T) / 2.0 / gain[k]
    a1, a2 = -0.1 * w1, -10.0 * w2
    corr = RationalMatrix(
        np.zeros((c.n, c.n)), np.array([a1, a2], complex), np.array([d * k0 * a1 / (a1 - a2), d * k0 * a2 / (a2 - a1)])
    )
    return corr, worst, float(np.linalg.norm(d, 2) / np.linalg.norm(yc_fit.constant, 2))


def _least_eigenvalue(c: _Table, yc_fit, h_fit, corr, f: np.ndarray) -> tuple[float, np.ndarray]:
    """The least eigenvalue of the Hermitian parts of both halves with the
    correction, and the frequencies where it is negative."""
    worst, bad = 0.0, []
    for fc in _chunks(f):
        p = 0.0
        if corr is not None:
            p = corr(2j * math.pi * fc)
            p = 0.5 * (p + np.conj(np.swapaxes(p, 1, 2)))
        for m in _hermitian_halves(c, yc_fit, h_fit, fc):
            e = np.linalg.eigvalsh(m + p)[:, 0]
            worst = min(worst, float(e.min()))
            bad.append(fc[e < 0])
    return worst, np.unique(np.concatenate(bad))


def _trapped_charge(c: _Table, yc_fit, h_fit, corr, leakage_s: float, n_points: int = 20) -> TrappedCharge:
    """The charge q = C l v put on the line open at both ends at t = 0
    (both ends at the same voltages, the slow part): V(s) =
    [2 (I + H)^-1 (I - H) Yc + 2 Yp]^-1 q, whose inverse transform M(t) q
    is taken by the fixed Talbot contour (the resonances of the line lie
    outside it) at 0.1 s and 1 s; P = M(1 s) M(0.1 s)^-1."""
    cap = c.capacitance_f_per_km * c.length
    theta = (np.arange(n_points) + 0.5) * math.pi / n_points
    m = []
    for t in (0.1, 1.0):
        r = 2.0 * n_points / (5.0 * t)
        cot = 1.0 / np.tan(theta)
        s = r * theta * (cot + 1j)
        ds = 1j * r * (1.0 + 1j * (theta + (theta * cot - 1.0) * cot))
        yc, h = yc_fit(s), h_fit(s)
        i = np.eye(c.n)
        y = 2.0 * np.linalg.solve(i + h, (i - h) @ yc)
        if corr is not None:
            y = y + 2.0 * corr(s)
        v = np.linalg.solve(y, np.broadcast_to(cap.astype(complex), y.shape))
        m.append(((np.exp(s * t) * ds)[:, None, None] * v).sum(0).imag / n_points)
    p = m[1] @ np.linalg.inv(m[0])
    keep = math.exp(-0.9 / leakage_s)
    e3 = np.zeros(c.n)
    e3[: min(3, c.n)] = (1.0, -0.5, -0.5)[: min(3, c.n)]
    one = np.ones(c.n)

    def lost(v):
        return float(100.0 * (1.0 - (p @ v) @ v / (v @ v)))

    ev = np.abs(np.linalg.eigvals(p))
    return TrappedCharge(
        departure=float(np.linalg.norm(p - keep * np.eye(c.n), 2)),
        leakage_percent=100.0 * (1.0 - keep),
        three_phase_percent=lost(e3) if c.n >= 2 else lost(one),
        all_equal_percent=lost(one),
        least_percent=float(100.0 * (1.0 - ev.max())),
        most_percent=float(100.0 * (1.0 - ev.min())),
    )


def fit_phase_domain_line(
    table,
    length_km: float,
    fundamental_frequency_hz: float | None = 50.0,
    leakage_time_constant_s: float = _LEAKAGE_TIME_CONSTANT_S,
    max_poles: int = 30,
    *,
    grouping_us: Sequence[float] = _GROUPING_US,
    singular_value_cutoff: float | None = _SINGULAR_VALUES,
    enforce_passivity: bool = True,
) -> FittedPhaseDomainLine:
    """Fits a line of N conductors in the phase domain (a
    ``phase_domain_line``) to the series impedance and shunt admittance per
    km of `table`: the output of :func:`frequency_table`, best with a point
    at 0 Hz first (``fit_frequencies(per_decade=20, dc=True)``), or a tuple
    (frequencies in Hz, Z in ohm/km and Y in S/km as arrays F x N x N).

    Yc = sqrt(Y Z) Z^-1 and H = exp(-sqrt(Y Z) l) of the current waves
    [Gustavsen and Nordstrom 2008]. Y has the leakage G = C/T
    (`leakage_time_constant_s`) so that the line is defined at dc
    [Gustavsen 2008, (17)]. Without a point at 0 Hz, Z(0) is extrapolated
    linearly from the two lowest points. The modes whose delays at the
    highest frequency are close are grouped [Morched, Gustavsen and Tartibi
    1999]; the poles of a group come from its modes and its delay is the one
    of the least error, not below length/c (up to 1 % less only when no fit
    with length/c or more meets the rule); the residues of all groups are
    fitted together in the phase domain. Candidates (two groupings, `grouping_us`, x 8 to
    `max_poles` poles per group x two weights) are tried in the order of
    the number of poles, and the first that meets the rule is taken: H
    within 1e-3 at the points of the table and between them, where the table
    is interpolated (as in :func:`fit_line`; so is Yc), |R/p| <= 10, the open
    and shorted halves at dc and the fundamental within 3e-3, the passivity
    correction (a shunt conductance at each end [Gustavsen 2008;
    Deschrijver, Gustavsen and Dhaene 2009]) at most 1e-5 of Yc, and the trapped charge within 1 % of what the
    leakage alone takes between 0.1 s and 1 s. A candidate that meets it with
    a charging current over 1 % off (`charging_error`) is passed over for the
    next within 1 %, if there is one. When none meets the rule, the closest
    whose correction is at most 1e-3 of Yc is returned with a warning that
    gives these numbers (one with a shorter delay only where no other is
    left). A table too coarse
    to be interpolated within 1e-3 and one whose fastest wave is over 1 %
    faster than light give a warning too and do not meet the rule. The
    keywords `grouping_us`, `singular_value_cutoff` (None: none dropped) and
    `enforce_passivity` are there to show what each part of the rule does;
    the defaults are the rule. See docs/python.md."""
    import warnings

    if max_poles < 8:
        raise ValueError("max_poles must be at least 8")
    c = _Table(table, length_km, fundamental_frequency_hz, leakage_time_constant_s)
    # A table of few points does not determine the higher numbers of poles:
    # their least squares can have no solution in finite numbers. Such a fit
    # is no candidate; the ones before it stay.
    stopped = None
    unsolved = (
        f"no number of poles (8 or more per group) can be fitted to this table of {len(c.f)} points: they are too few, or "
        "their values are far from those of a line; give more points per decade (fit_frequencies(per_decade=20, dc=True))"
    )
    for order in range(8, 25, 2):
        try:
            yc_fit, yc_error = _fit_characteristic_admittance(c, order)
        except np.linalg.LinAlgError as e:
            if order == 8:
                raise np.linalg.LinAlgError(unsolved) from e
            break
        if yc_error <= PHASE_DOMAIN_TOLERANCE / 2:
            break
    sel = [0] + ([c.k_fund] if c.k_fund is not None else [])
    exact = c.halves(c.yc[sel], c.h[sel])
    low = np.flatnonzero((c.f >= 5.0) & (c.f <= 1e3))
    exact_open = _opened(c.halves(c.yc[low], c.h[low]))

    def charging_error(cand) -> float:
        if not len(low):
            return math.nan
        corr = 0.0 if cand.corr is None else cand.corr(c.s[low])
        off = _opened(c.halves(yc_fit(c.s[low]), cand.h(c.s[low])), corr) - exact_open
        return float(np.max(np.linalg.norm(off, 2, axis=(1, 2)) / np.linalg.norm(exact_open, 2, axis=(1, 2))))

    candidates, seen = [], set()
    for limit in grouping_us:
        groups = c.groups(limit)
        for order in range(8, max_poles + 1, 2):
            for weighted in (False, True):
                key = (str(groups), order, weighted)
                if key not in seen:
                    seen.add(key)
                    candidates.append((len(groups) * order, limit, order, weighted, groups))
    candidates.sort(key=lambda q: q[:4])
    # A table faster than light is fitted as it is (and does not meet the rule).
    fastest = min(length_km * 1e3 / _SPEED_OF_LIGHT, c.least_delay)
    tried = 0

    def correct(cand) -> float:
        """Makes the passivity correction on the grid of the rule; returns the
        worst ratio to its limit of what depends on it."""
        cand.grid = _passivity_grid(max(cand.taus), min(1e6, 400.0 / max(cand.taus)), 1e-5, 24)
        if enforce_passivity:
            cand.corr, cand.before, cand.added = _enforce(c, yc_fit, cand.h, cand.grid)
        else:
            cand.corr, cand.added = None, 0.0
            cand.before = _least_eigenvalue(c, yc_fit, cand.h, None, cand.grid)[0]
        cand.trapped = _trapped_charge(c, yc_fit, cand.h, cand.corr, leakage_time_constant_s)
        return max(cand.added / _CORRECTION, cand.trapped.departure / _TRAPPED_CHARGE)

    def finish(cand) -> None:
        """A finer grid (60 points per resonance, up to 10 MHz): where it
        finds what the grid of the rule missed, the correction is made again
        with those points too."""
        fine = _passivity_grid(max(cand.taus), 1e7, 1e-5, 60, 200)
        cand.after, bad = _least_eigenvalue(c, yc_fit, cand.h, cand.corr, fine)
        for _ in range(3):
            if not (enforce_passivity and len(bad)):
                break
            cand.grid = np.unique(np.concatenate([cand.grid, bad]))
            cand.corr, before, cand.added = _enforce(c, yc_fit, cand.h, cand.grid)
            cand.before = min(cand.before, before)
            cand.after, bad = _least_eigenvalue(c, yc_fit, cand.h, cand.corr, fine)
            cand.trapped = _trapped_charge(c, yc_fit, cand.h, cand.corr, leakage_time_constant_s)

    def search(least: float):
        """Tries the candidates with delays of `least` times length/c or more:
        the one within the rule (or None), and those outside it with how far
        they are, (0, worst ratio), or (1, worst ratio) where already the fit
        without the correction misses it."""
        nonlocal tried, stopped
        best, within, outside = None, [], []
        for _, limit, order, weighted, groups in candidates:
            try:
                cand = _Candidate(c, groups, order, weighted, singular_value_cutoff, least * fastest)
            except np.linalg.LinAlgError as e:
                stopped = e
                continue
            cand.limit, cand.after = limit, None
            tried += 1
            fitted = c.halves(yc_fit(c.s[sel]), cand.h(c.s[sel]))
            cand.two_port = max(
                float(np.linalg.norm(p - q, 2) / np.linalg.norm(q, 2)) for x, y in zip(fitted, exact) for p, q in zip(x, y)
            )
            first = max(cand.error / PHASE_DOMAIN_TOLERANCE, cand.ratio / _RESIDUE_OVER_POLE, cand.two_port / _TWO_PORT)
            if not first <= 1.0:
                if first < math.inf:
                    outside.append((1, first, cand))
                continue
            score = correct(cand)
            cand.grid = None  # large, and made again where it is needed
            if score > 1.0:
                outside.append((0, score, cand))
                continue
            # The rule is met. Of such fits with this limit of the delay
            # the first whose charging current is close is taken, or the
            # closest: the correction can put a short line far off.
            cand.charging = charging_error(cand)
            within.append((0, score, cand))
            if best is None or cand.charging < best.charging:
                best = cand
            if not cand.charging > _CHARGING:
                break
        if best is not None:
            correct(best)
            finish(best)
            if best.added > _USABLE_CORRECTION:
                outside += within
                best = None
        return best, outside

    def closest(outside):
        """The closest to the rule whose correction leaves the line usable, or
        None. The finer grid can find violations above the band that ask for
        a correction many times Yc: the line is then all but shorted."""
        for _, _, cand in sorted(outside, key=lambda q: q[:2]):
            correct(cand)
            if cand.added <= _USABLE_CORRECTION:
                finish(cand)
            if cand.added <= _USABLE_CORRECTION:
                return cand
            cand.grid = None
        return None

    best, outside = None, []
    for least in _LEAST_DELAYS:
        # A limit below the whole search (a cable) changes nothing when lowered.
        if least < _LEAST_DELAYS[0] and fastest <= c.least_delay * (1.0 - _GROUP_DELAY_SEARCH):
            continue
        best, missed = search(least)
        outside += missed
        if best is not None:
            break
    if best is None:
        best = closest(outside)
    if best is None:
        # Then also shorter delays, only for something to return: such a line
        # does not meet the rule, whatever its numbers.
        best, missed = search(0.0)
        outside += missed
        if best is None:
            best = closest(missed)
    if best is None:
        if not outside:
            raise np.linalg.LinAlgError(unsolved) from stopped
        # The correction of every one is large: the least of all, with a
        # warning. (The finer grid only adds to a correction, so the search
        # ends at the first that starts above the least.)
        for cand in sorted((q[2] for q in outside), key=lambda q: q.added):
            if best is not None and cand.added >= best.added:
                break
            if cand.after is None:
                correct(cand)
                finish(cand)
                cand.grid = None
            if best is None or cand.added < best.added:
                best = cand
    after = best.after
    delay = min(best.taus) / (length_km * 1e3 / _SPEED_OF_LIGHT)
    met = (
        min(best.taus) >= _LEAST_DELAYS[-1] * fastest * (1.0 - 1e-9)
        and yc_error <= PHASE_DOMAIN_TOLERANCE
        and best.error <= PHASE_DOMAIN_TOLERANCE
        and best.ratio <= _RESIDUE_OVER_POLE
        and best.two_port <= _TWO_PORT
        and best.added <= _CORRECTION
        and best.trapped.departure <= _TRAPPED_CHARGE
    )
    line = FittedPhaseDomainLine(
        length_km=float(length_km),
        frequency_range_hz=(0.0, float(c.f[-1])),
        characteristic_admittance=yc_fit,
        travel_times_s=[float(t) for t in best.taus],
        propagation=best.parts,
        passivity_correction=best.corr,
        groups=best.groups,
        poles_per_group=best.order,
        weighted=best.weighted,
        grouping_us=best.limit,
        candidates_tried=tried,
        characteristic_admittance_error=yc_error,
        propagation_error=best.error,
        two_port_error=best.two_port,
        largest_residue_over_pole=best.ratio,
        leakage_time_constant_s=float(leakage_time_constant_s),
        least_eigenvalue_before_s=float(best.before),
        least_eigenvalue_after_s=float(after),
        correction_over_characteristic_admittance=float(best.added),
        trapped_charge=best.trapped,
        # Of the table and not of the delays chosen: those are searched below
        # length/c on correct lines too.
        within_rule=bool(met and c.doubt <= PHASE_DOMAIN_TOLERANCE and not _too_fast(c.least_delay, length_km)),
        dc_extrapolated=c.dc_extrapolated,
        interpolation_doubt=c.doubt,
        charging_error=charging_error(best),
    )
    too_fast = _faster_than_light(c.least_delay, length_km, c.f[-1])
    if too_fast:
        warnings.warn(too_fast, stacklevel=2)
    if not met:
        q = best.trapped
        warnings.warn(
            f"no fit of the line meets the rule with {max_poles} poles per group; the closest is returned "
            f"(Yc {yc_error:.2e} and H {best.error:.2e} at the points of the table and between them, "
            f"|R/p| {best.ratio:.3g}, two-port {best.two_port:.2e}, "
            f"correction {best.added:.2e} of Yc, trapped charge {100 * q.departure:.2f} % off the leakage; "
            f"lost from 0.1 s to 1 s: {q.three_phase_percent:.2f} % three-phase, {q.all_equal_percent:.2f} % "
            f"all equal, up to {q.most_percent:.2f} %, the leakage alone {q.leakage_percent:.2f} %; "
            f"charging current up to {100 * line.charging_error:.2g} % off; shortest delay {delay:.4g} times length/c, "
            "at least 0.99 in the rule)",
            stacklevel=2,
        )
        if best.added > _USABLE_CORRECTION:
            warnings.warn(
                f"the passivity correction of the fitted line is {best.added:.2e} of Yc and loads the line; no fit asks for "
                "less than 1e-3, and from about 1e-2 on the line is not usable. Compare admittance(s) with the line constants, "
                "try another table (more points per decade) or, for a short line, a pi_line",
                stacklevel=2,
            )
    too_open = _open_between(c.doubt, PHASE_DOMAIN_TOLERANCE)
    if too_open:
        warnings.warn(too_open, stacklevel=2)
    if after < 0.0:
        warnings.warn(f"the fitted line is not passive on the fine grid (least eigenvalue {after:.2e} S)", stacklevel=2)
    return line
