"""Linearized small-signal models of the averaged converters, written from
their equations (docs/model.md, "Grid-following converter" and "Grid-forming
converter"; docs/numerical-method.md), independently of the measurement in
openkeito.impedance. Each gives the dq admittance matrix of the converter in
per unit of its ratings, at complex frequencies s = j 2 pi f of the dq frame
whose d axis is on the terminal voltage of the operating point.

Signs: the current is the one from the converter into the bus (as I(PV1.a));
``device`` = -that, the admittance looking into the converter, which is
what openkeito.impedance measures. The controls reach the circuit one time
step later (exp(-s h)); the discretization of the controls (trapezoidal) and
of the circuit is not modelled, so the agreement improves as h shrinks.
"""

from __future__ import annotations

import math

import numpy as np

J = np.array([[0.0, -1.0], [1.0, 0.0]])
E1 = np.array([1.0, 0.0])
I2 = np.eye(2)


def rotation(angle: float) -> np.ndarray:
    c, s = math.cos(angle), math.sin(angle)
    return np.array([[c, -s], [s, c]])


def grid_following(s: complex, *, p: float, q: float, v: float = 1.0, r: float = 0.005, x: float = 0.15,
                   tau: float = 1e-3, f_pll: float = 20.0, zeta: float = 0.707, t_v: float = 0.02,
                   t_ff: float = 0.0, f0: float = 50.0, h: float = 0.0) -> np.ndarray:
    """Admittance into a grid_following_converter with a power reference
    (p, q per unit at the terminal voltage v per unit), per unit.

    PLL: theta' = w0 + Kp e + int(Ki e), e = v_q (Kp = 2 zeta wn, Ki = wn^2):
    dtheta = G(s) dv_q, G = (Kp s + Ki) / (s^2 + v Kp s + v Ki).
    In the frame of the PLL: dx^c = dx - J X0 dtheta (X0 the steady vector).
    References: i_d = p / v_f, i_q = -q / v_f, v_f the lag t_v of v_d^c.
    Current control: e^c = v_ff^c + x J i^c + (Kp_c + Ki_c / s)(i_ref - i^c),
    Kp_c = x / (w0 tau), Ki_c = r / tau. Source: e = e^{-sh} e^c e^{j dtheta}.
    Reactor: (r + x s / w0 + j x) i = e - v."""
    w0 = 2.0 * math.pi * f0
    wn = 2.0 * math.pi * f_pll
    kp, ki = 2.0 * zeta * wn, wn * wn
    g_pll = (kp * s + ki) / (s * s + v * kp * s + v * ki)
    g = np.array([0.0, g_pll])
    v0 = v * E1
    i0 = np.array([p / v, -q / v])
    e0 = v0 + (r * I2 + x * J) @ i0
    p_v = I2 - np.outer(J @ v0, g)
    f_v = 1.0 / (1.0 + t_v * s)
    f_ff = 1.0 / (1.0 + t_ff * s)
    c = x / (w0 * tau) + (r / tau) / s
    a = (f_ff * p_v - x * J @ np.outer(J @ i0, g)
         + c * (np.outer(i0, -(f_v / v) * (E1 @ p_v)) + np.outer(J @ i0, g)))
    d = np.exp(-s * h)
    z_l = (r + x * s / w0) * I2 + x * J
    y_out = np.linalg.solve(z_l - d * (x * J - c * I2), d * (a + np.outer(J @ e0, g)) - I2)
    return -y_out


def grid_forming_droop(s: complex, *, p: float, q: float, v: float = 1.0, r: float = 0.005,
                       x: float = 0.15, rv: float = 0.0, xv: float = 0.0, tau: float = 1e-3,
                       m: float = 0.05, t_p: float = 0.02, n_q: float = 0.05, t_q: float = 0.02,
                       f0: float = 50.0, h: float = 0.0) -> np.ndarray:
    """Admittance into a grid_forming_converter without a filter, with a
    droop (or a machine: m = 1/D, t_p = 2H/D), no voltage integral and no
    limit acting, per unit, in the frame of the terminal voltage.

    The frame of the converter is theta (E on its d axis), an angle delta
    ahead of the terminal voltage: the model is set up there and turned.
    dw = -(m / (1 + t_p s)) e^{-sh} dp_v (pu), dtheta = w0 dw / s;
    p_v = Re(v^c conj(i_cmd)); E = const - n_q q / (1 + t_q s), q = Im(v conj(i));
    reference circuit (x_t / w0) s i_cmd = E e1 - v^c - (r_t + j x_t) i_cmd;
    current control as for the grid-following converter, following i_cmd;
    source e = e^{-sh} e^c e^{j (dtheta + w0 h dw)}."""
    w0 = 2.0 * math.pi * f0
    rt, xt = r + rv, x + xv
    # Operating point in the frame of the terminal voltage, then in that of E.
    v_t = v * E1
    i_t = np.array([p / v, -q / v])
    emf = v_t + (rt * I2 + xt * J) @ i_t
    delta = math.atan2(emf[1], emf[0])
    rot = rotation(-delta)                       # terminal frame -> frame of E
    v0, i0 = rot @ v_t, rot @ i_t
    e_src = v0 + (r * I2 + x * J) @ i0           # voltage of the source
    # Unknowns: u = [di (2), dtheta, dw, dE, di_cmd (2)] for dv (2), in the frame of E.
    n = 7
    a = np.zeros((n, n), dtype=complex)
    b = np.zeros((n, 2), dtype=complex)
    d = np.exp(-s * h)
    I_, TH, W, E, IC = slice(0, 2), 2, 3, 4, slice(5, 7)
    # dv^c = dv - J v0 dtheta, di^c = di - J i0 dtheta
    jv0, ji0 = J @ v0, J @ i0
    # theta: s dtheta = w0 dw
    a[TH, TH] = s
    a[TH, W] = -w0
    # dw (1 + t_p s) = -m d dp_v; dp_v = Re-part linearization:
    # p_v = v^c . i_cmd -> dp_v = i0 . dv^c + v0 . di_cmd (i_cmd0 = i0)
    a[W, W] = 1.0 + t_p * s
    a[W, TH] += m * d * (-(i0 @ jv0))
    a[W, IC] += m * d * v0
    b[W, :] = -m * d * i0
    # dE (1 + t_q s) = -n_q dq; q = v_q i_d - v_d i_q (frame free):
    # dq = (dv_q i0d - dv_d i0q) + (v0q di_d - v0d di_q)
    a[E, E] = 1.0 + t_q * s
    a[E, I_] += n_q * np.array([v0[1], -v0[0]])
    b[E, :] = -n_q * np.array([-i0[1], i0[0]])
    # reference circuit: ((x_t / w0) s + rt + j xt) di_cmd = dE e1 - dv^c
    zc = (xt / w0) * s * I2 + rt * I2 + xt * J
    a[IC, IC] = zc
    a[IC, E] = -E1
    # With dv^c = dv - J v0 dtheta: zc di_cmd - dE e1 + dv - J v0 dtheta = 0,
    # so a[IC, TH] = -J v0 and b = -I (dv on the right).
    a[IC, TH] = -jv0
    b[IC, :] = -I2
    # current control and reactor:
    # e^c = dv^c + x J di^c + C (di_cmd - di^c)
    # Z_L di = d (e^c + J e_src (dtheta + w0 h dw)) - dv   (grid frame = frame of E at rest)
    c = x / (w0 * tau) + (r / tau) / s
    z_l = (r + x * s / w0) * I2 + x * J
    # Z_L di - d (x J - C) di - d C di_cmd - d [(-J v0) - x J J i0 + C J i0 + J e_src] dtheta
    #   - d J e_src w0 h dw = d dv - dv
    a[I_, I_] = z_l - d * (x * J - c * I2)
    a[I_, IC] = -d * c * I2
    a[I_, TH] = -d * (-jv0 - x * (J @ ji0) + c * ji0 + J @ e_src)
    a[I_, W] = -d * (J @ e_src) * w0 * h
    b[I_, :] = (d - 1.0) * I2
    u = np.linalg.solve(a, b)
    y_out = u[I_, :]
    # Back to the frame of the terminal voltage: Y_t = R(delta) Y R(-delta).
    y_t = rotation(delta) @ y_out @ rotation(-delta)
    return -y_t
