"""The voltage, current and power of an ``electrolyzer_stack``.

The component (format 0.16) gives a stack of cells in series the cell
voltage of the empirical form of Ulleberg (2003),

    u(j) = u_rev + (r1 + r2 T) j + (s1 + s2 T + s3 T^2) log10((t1 + t2/T + t3/T^2) j + 1),

with j = I / A the current density and T the temperature in degrees
Celsius; the stack of N cells has N u(I / A). These functions take the
component as it is written in a model (a mapping with the fields of
``electrolyzer_stack``) and give the steady state that the solver computes:

- :func:`stack_voltage` the voltage at a current;
- :func:`stack_current` the current at a voltage (the inverse);
- :func:`power_to_voltage_table` the voltages at which the stack takes given
  powers, as the points ``x`` and ``y`` of a ``piecewise_linear`` block that
  turns a power reference into a dc voltage reference.

Ulleberg, O. (2003). Modeling of advanced alkaline electrolyzers: a system
simulation approach. Int. J. Hydrogen Energy 28(1), 21-33.
"""

from __future__ import annotations

import math
from typing import Any, Mapping, Sequence

__all__ = [
    "FARADAY_C_PER_MOL",
    "stack_voltage",
    "stack_current",
    "stack_power",
    "hydrogen_mol_per_s",
    "power_to_voltage_table",
]

#: The Faraday constant in C/mol (CODATA 2018, exact).
FARADAY_C_PER_MOL = 96485.33212


def _parts(stack: Mapping[str, Any]) -> tuple[float, float, float, float]:
    """(E_rev, R, a, b) of the stack: V(I) = E_rev + R I + a log10(b |I| + 1) sign(I)."""
    n = float(stack["cells_in_series"])
    area = float(stack["electrode_area_m2"])
    temperature = float(stack["temperature_c"])
    r1, r2 = (float(v) for v in stack["ohmic_coefficients"])
    s1, s2, s3 = (float(v) for v in stack["overvoltage_coefficients"])
    t1, t2, t3 = (float(v) for v in stack["current_density_coefficients"])
    if n < 1 or area <= 0.0 or temperature == 0.0:
        raise ValueError("cells_in_series >= 1, electrode_area_m2 > 0 and temperature_c != 0")
    s = s1 + s2 * temperature + s3 * temperature * temperature
    t = t1 + t2 / temperature + t3 / (temperature * temperature)
    r = r1 + r2 * temperature
    if r <= 0.0 or s < 0.0 or t < 0.0:
        raise ValueError("r1 + r2 T must be > 0, s >= 0 and t >= 0 at temperature_c")
    return n * float(stack["reversible_voltage_v"]), n * r / area, n * s, t / area


def stack_voltage(stack: Mapping[str, Any], current_a: float) -> float:
    """The voltage of the stack in volt at the current ``current_a`` (steady state)."""
    e, r, a, b = _parts(stack)
    i = float(current_a)
    return e + r * i + math.copysign(a * math.log10(b * abs(i) + 1.0), i)


def stack_current(stack: Mapping[str, Any], voltage_v: float) -> float:
    """The current of the stack in ampere at the voltage ``voltage_v``: the
    inverse of :func:`stack_voltage`, which increases strictly."""
    e, r, a, b = _parts(stack)
    v = float(voltage_v)
    # Bracket: |I| <= |V - E| / R, since the overvoltage has the sign of I.
    hi = abs(v - e) / r
    lo, hi = (-hi, 0.0) if v < e else (0.0, hi)
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if stack_voltage(stack, mid) < v:
            lo = mid
        else:
            hi = mid
        if hi - lo <= 1e-15 * max(abs(hi), abs(lo), 1e-300):
            break
    return 0.5 * (lo + hi)


def stack_power(stack: Mapping[str, Any], current_a: float) -> float:
    """The power the stack takes in watt at the current ``current_a``."""
    return stack_voltage(stack, current_a) * float(current_a)


def hydrogen_mol_per_s(stack: Mapping[str, Any], current_a: float) -> float:
    """Hydrogen made in mol/s: faraday_efficiency N I / (2 F)."""
    eta = float(stack.get("faraday_efficiency", 1.0))
    return eta * float(stack["cells_in_series"]) * float(current_a) / (2.0 * FARADAY_C_PER_MOL)


def power_to_voltage_table(
    stack: Mapping[str, Any], powers_mw: Sequence[float]
) -> tuple[list[float], list[float]]:
    """The voltages at which the stack takes the powers ``powers_mw`` (each
    >= 0, in MW), as ``(x, y)`` for a ``piecewise_linear`` block: ``x`` the
    powers in MW in ascending order, ``y`` the voltages in volt. The power
    V I increases strictly with the current for I >= 0, so each power has one
    voltage."""
    powers = sorted(float(p) for p in powers_mw)
    if not powers or powers[0] < 0.0:
        raise ValueError("powers_mw must be one or more powers >= 0")
    if any(q <= p for p, q in zip(powers, powers[1:])):
        raise ValueError("powers_mw must not repeat a power")
    volts = []
    for p in powers:
        w = p * 1e6
        if w == 0.0:
            volts.append(stack_voltage(stack, 0.0))
            continue
        # P(I) = V(I) I increases from 0; bracket the current and bisect.
        lo, hi = 0.0, 1.0
        while stack_power(stack, hi) < w:
            hi *= 2.0
        for _ in range(200):
            mid = 0.5 * (lo + hi)
            if stack_power(stack, mid) < w:
                lo = mid
            else:
                hi = mid
            if hi - lo <= 1e-15 * hi:
                break
        volts.append(stack_voltage(stack, 0.5 * (lo + hi)))
    return powers, volts
