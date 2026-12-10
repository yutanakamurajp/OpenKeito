"""The exact line in the phase domain at complex s, and the numerical
Laplace inversion of circuits around it (helpers of test_pd_line.py).

Z(s) per km is that of ``line_constants(..., earth="complex_depth")``
continued to complex s: the internal impedance of solid round conductors
rho m / (2 pi r) I0(m r) / I1(m r) with m = sqrt(s mu0 / rho), the
geometric part and the earth return at the complex depth
p = sqrt(rho_earth / (s mu0)), Kron's reduction of bundles and grounded
wires. Y(s) = s C. On s = j omega it is the table of ``frequency_table``
to rounding.

The inversion (``invert``) takes the period 2 t_end, c T = 16 (cT = 6
leaves a fold of e^-6 = 0.25 %), Lanczos factors, and an inverse FFT.
"""

from __future__ import annotations

import cmath
import math

import numpy as np

from openkeito import line_constants as lc


def _internal(s: np.ndarray, radius: float, rdc_ohm_per_km: float) -> np.ndarray:
    rho = rdc_ohm_per_km / 1000.0 * math.pi * radius * radius
    out = np.empty(len(s), complex)
    for k, q in enumerate(s):
        a = cmath.sqrt(q * lc.MU0 / rho) * radius
        if abs(a) < 1e-6:
            ratio = 2.0 / a + a / 4.0
        else:
            i0, i1, _, _ = lc.bessel_i0_i1_k0_k1(a)
            ratio = i0 / i1
        out[k] = 1000.0 * rho * (a / radius) / (2.0 * math.pi * radius) * ratio
    return out


def series_impedance(conductors, s, rho: float = 100.0) -> np.ndarray:
    """Z(s) in ohm/km (len(s) x N x N), solid conductors without gmr_m."""
    s = np.atleast_1d(np.asarray(s, complex))
    subs = [(c.phase, x, y, c) for c in conductors for x, y in c.subconductors()]
    m, n = len(subs), max(c.phase for c in conductors)
    x = np.array([q[1] for q in subs])
    y = np.array([q[2] for q in subs])
    r = np.array([q[3].outer_radius_m for q in subs])
    dx = x[:, None] - x[None, :]
    d = np.hypot(dx, y[:, None] - y[None, :]) + np.diag(r)
    image = np.hypot(dx, y[:, None] + y[None, :])
    p = np.sqrt(rho / (s * lc.MU0))[:, None, None]
    h = (y[:, None] + y[None, :])[None]
    z = s[:, None, None] * lc.MU0 / (2.0 * math.pi) * (
        np.log(image / d)[None] + 0.5 * np.log((h + 2.0 * p) ** 2 + dx[None] ** 2) - np.log(image)[None]
    )
    cache = {}
    for i, q in enumerate(subs):
        c = q[3]
        if c.inner_radius_m or c.gmr_m is not None or c.relative_permeability != 1.0:
            raise ValueError("solid round conductors only")
        key = (c.outer_radius_m, c.dc_resistance_ohm_per_km)
        if key not in cache:
            cache[key] = _internal(s, *key)
        z[:, i, i] += cache[key] / 1000.0
    a = np.zeros((m, n))
    for i, q in enumerate(subs):
        if q[0] > 0:
            a[i, q[0] - 1] = 1.0
    return np.linalg.inv(a.T @ np.linalg.inv(z) @ a) * 1000.0


def exact_two_port(conductors, length_km: float, s, rho: float = 100.0) -> tuple[np.ndarray, np.ndarray]:
    """A and B of the exact line (i = A v_own + B v_other at each end)."""
    s = np.atleast_1d(np.asarray(s, complex))
    z = series_impedance(conductors, s, rho)
    cap = lc.line_constants(conductors, 50.0, rho, "complex_depth").capacitance_f_per_km
    y = s[:, None, None] * cap[None]
    lam, t = np.linalg.eig(y @ z)
    g = np.sqrt(lam)
    g = np.where(g.real < 0, -g, g)
    ti = np.linalg.inv(t)
    yc = np.einsum("fij,fj,fjk->fik", t, g, ti) @ np.linalg.inv(z)
    hh = np.einsum("fij,fj,fjk->fik", t, np.exp(-2.0 * g * length_km), ti)
    h = np.einsum("fij,fj,fjk->fik", t, np.exp(-g * length_km), ti)
    i = np.eye(z.shape[1])
    return np.linalg.solve(i - hh, (i + hh) @ yc), -2.0 * np.linalg.solve(i - hh, h @ yc)


def invert(two_port, n: int, terminations, t_end: float, dt: float):
    """The node voltages [end 1 (n), end 2 (n)] of a line between
    terminations, by numerical Laplace inversion: `two_port(s)` gives
    (A, B), `terminations(s)` gives (G, J): the admittance matrix
    (len(s) x 2n x 2n) to add and the source currents (len(s) x 2n).
    Returns t and v (len(t) x 2n) up to t_end."""
    period = 2.0 * t_end
    count = int(2 ** math.ceil(math.log2(period / dt)))
    c = 16.0 / period
    k = np.arange(count // 2 + 1)
    s = c + 2j * math.pi * k / period
    v = np.empty((len(s), 2 * n), complex)
    for start in range(0, len(s), 8192):
        q = s[start : start + 8192]
        a, b = two_port(q)
        m = np.zeros((len(q), 2 * n, 2 * n), complex)
        m[:, :n, :n] = m[:, n:, n:] = a
        m[:, :n, n:] = m[:, n:, :n] = b
        g, j = terminations(q)
        v[start : start + 8192] = np.linalg.solve(m + g, j[:, :, None])[:, :, 0]
    v *= np.sinc(k / (count // 2 + 1))[:, None]
    x = np.fft.irfft(v, n=count, axis=0) * count / period
    t = np.arange(count) * period / count
    x *= np.exp(c * t)[:, None]
    keep = t <= t_end * (1.0 + 1e-9)
    return t[keep], x[keep]


def rms_percent(t, v, tr, vr, skip: float = 0.0) -> np.ndarray:
    """The rms of v - vr (vr interpolated linearly at t) per column over
    t >= skip, in % of the largest |vr| of the column."""
    k = t >= skip
    r = np.array([np.interp(t[k], tr, vr[:, j]) for j in range(v.shape[1])]).T
    return 100.0 * np.sqrt(np.mean((v[k] - r) ** 2, axis=0)) / np.abs(r).max(axis=0)
