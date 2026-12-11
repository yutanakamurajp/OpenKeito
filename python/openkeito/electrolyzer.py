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
  turns a power reference into a dc voltage reference;
- :func:`stack_at_power` the current, voltage, current density and hydrogen
  of the stack at a power;
- :func:`size_stack` a stack of given coefficients sized for a power: the
  electrode area for a current density at that power and a number of cells
  (or a dc voltage);
- :func:`tafel_coefficients` the coefficients of the component for a cell
  written in the Tafel form (an anode and a cathode, each with an exchange
  current density and a charge transfer coefficient, and an area
  resistance), as published for PEM cells, at one temperature.

Ulleberg, O. (2003). Modeling of advanced alkaline electrolyzers: a system
simulation approach. Int. J. Hydrogen Energy 28(1), 21-33.
"""

from __future__ import annotations

import math
from typing import Any, Mapping, Sequence

__all__ = [
    "FARADAY_C_PER_MOL",
    "GAS_J_PER_MOL_K",
    "HYDROGEN_KG_PER_MOL",
    "stack_voltage",
    "stack_current",
    "stack_power",
    "hydrogen_mol_per_s",
    "hydrogen_kg_per_h",
    "power_to_voltage_table",
    "stack_at_power",
    "size_stack",
    "tafel_coefficients",
]

#: The Faraday constant in C/mol (CODATA 2018, exact).
FARADAY_C_PER_MOL = 96485.33212
#: The molar gas constant in J/(mol K) (CODATA 2018, exact).
GAS_J_PER_MOL_K = 8.314462618
#: The molar mass of H2 in kg/mol (twice the standard atomic weight of
#: hydrogen, 1.00794 g/mol).
HYDROGEN_KG_PER_MOL = 2.01588e-3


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


def hydrogen_kg_per_h(stack: Mapping[str, Any], current_a: float) -> float:
    """Hydrogen made in kg/h: :func:`hydrogen_mol_per_s` times the molar mass
    of H2 and 3600 s/h. The signal ``<name>.h2_mol_per_s`` of a run converts
    the same way."""
    return hydrogen_mol_per_s(stack, current_a) * HYDROGEN_KG_PER_MOL * 3600.0


def _current_at_power(stack: Mapping[str, Any], power_w: float) -> float:
    """The current >= 0 at which the stack takes ``power_w`` >= 0 W."""
    if power_w == 0.0:
        return 0.0
    # P(I) = V(I) I increases from 0; bracket the current and bisect.
    lo, hi = 0.0, 1.0
    while stack_power(stack, hi) < power_w:
        hi *= 2.0
    for _ in range(200):
        mid = 0.5 * (lo + hi)
        if stack_power(stack, mid) < power_w:
            lo = mid
        else:
            hi = mid
        if hi - lo <= 1e-15 * hi:
            break
    return 0.5 * (lo + hi)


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
    volts = [stack_voltage(stack, _current_at_power(stack, p * 1e6)) for p in powers]
    return powers, volts


def stack_at_power(stack: Mapping[str, Any], power_mw: float) -> dict[str, float]:
    """The steady state of the stack when it takes ``power_mw`` (>= 0, MW):
    ``current_a``, ``voltage_v``, ``current_density_a_per_cm2``,
    ``cell_voltage_v``, ``hydrogen_kg_per_h`` and ``energy_kwh_per_kg`` (the
    electric energy per kilogram of hydrogen at the terminals of the stack;
    nan at zero power)."""
    p = float(power_mw)
    if not p >= 0.0:
        raise ValueError("power_mw must be >= 0")
    i = _current_at_power(stack, p * 1e6)
    v = stack_voltage(stack, i)
    h2 = hydrogen_kg_per_h(stack, i)
    return {
        "current_a": i,
        "voltage_v": v,
        "current_density_a_per_cm2": i / float(stack["electrode_area_m2"]) / 1e4,
        "cell_voltage_v": v / float(stack["cells_in_series"]),
        "hydrogen_kg_per_h": h2,
        "energy_kwh_per_kg": 1e3 * p / h2 if h2 > 0.0 else math.nan,
    }


def size_stack(
    like: Mapping[str, Any],
    power_mw: float,
    current_density_a_per_cm2: float,
    *,
    cells_in_series: int | None = None,
    dc_voltage_v: float | None = None,
) -> dict[str, Any]:
    """A copy of the stack ``like`` (its coefficients, temperature and other
    fields) sized to take ``power_mw`` (MW) at the current density
    ``current_density_a_per_cm2``: with ``cells_in_series`` given, the
    electrode area that does so exactly; with ``dc_voltage_v`` instead, the
    number of cells that comes nearest to that voltage at that current
    density, and then the area. Give one of the two.

    The cell voltage at a current density does not depend on the area or the
    number of cells, so N cells of area A take N u(j) j A at the density j:
    the area is P / (N u(j) j). The stack returned takes ``power_mw`` at the
    voltage :func:`stack_at_power` gives (within 1e-12 of the density)."""
    p = float(power_mw) * 1e6
    j = float(current_density_a_per_cm2) * 1e4  # A/m2
    if not p > 0.0 or not j > 0.0:
        raise ValueError("power_mw and current_density_a_per_cm2 must be > 0")
    if (cells_in_series is None) == (dc_voltage_v is None):
        raise ValueError("give one of cells_in_series and dc_voltage_v")
    unit = dict(like, cells_in_series=1, electrode_area_m2=1.0)
    u = stack_voltage(unit, j)  # the cell voltage at j
    if cells_in_series is None:
        n = max(1, round(float(dc_voltage_v) / u))
    else:
        n = int(cells_in_series)
        if n < 1 or n != cells_in_series:
            raise ValueError("cells_in_series must be a whole number >= 1")
    return dict(like, cells_in_series=n, electrode_area_m2=p / (n * u * j))


def tafel_coefficients(
    *,
    temperature_c: float,
    reversible_voltage_v: float,
    area_resistance_ohm_cm2: float,
    exchange_current_density_a_per_cm2: tuple[float, float],
    charge_transfer_coefficients: tuple[float, float] = (0.5, 0.5),
    electrons: float = 2.0,
) -> dict[str, Any]:
    """The fields of an ``electrolyzer_stack`` for a cell of the Tafel form

        u(j) = u_rev + r j + (R T / (n F)) [ln(j / i0_a) / alpha_a + ln(j / i0_c) / alpha_c],

    with T = ``temperature_c`` + 273.15 K, ``exchange_current_density_a_per_cm2``
    = (i0_a, i0_c) of the anode and the cathode, ``charge_transfer_coefficients``
    = (alpha_a, alpha_c) and n = ``electrons``; ``reversible_voltage_v`` and
    ``area_resistance_ohm_cm2`` (r, of the membrane, plates and collectors of
    one cell) are the values at that temperature, from whatever expressions a
    source gives for them.

    The two logarithms add up to one, s log10(j / i0_eff), exactly for any
    alpha_a and alpha_c:

        s = ln(10) (R T / (n F)) (1 / alpha_a + 1 / alpha_c),
        ln i0_eff = (ln(i0_a) / alpha_a + ln(i0_c) / alpha_c) / (1 / alpha_a + 1 / alpha_c),

    and the component's s log10(t j + 1) with t = 1 / i0_eff differs from it
    only by the "+ 1": the cell voltage of the component is higher by
    s log10(1 + i0_eff / j), which falls as the current density rises. (The
    Tafel form itself is not meant for j near i0_c or below.)

    Returns ``temperature_c``, ``reversible_voltage_v``, ``ohmic_coefficients``
    [r, 0] (ohm m2), ``overvoltage_coefficients`` [s, 0, 0] (V) and
    ``current_density_coefficients`` [1 / i0_eff, 0, 0] (m2/A), to put in a
    stack with ``dict(stack, **coefficients)``. Every coefficient is a
    constant: the set holds at ``temperature_c`` only. For another
    temperature, evaluate u_rev, r and the exchange current densities there
    and call the function again; changing ``temperature_c`` of the stack
    alone would leave them at the old temperature."""
    temperature = float(temperature_c)
    kelvin = temperature + 273.15
    r = float(area_resistance_ohm_cm2)
    i0 = [float(v) for v in exchange_current_density_a_per_cm2]
    alpha = [float(v) for v in charge_transfer_coefficients]
    n = float(electrons)
    if len(i0) != 2 or len(alpha) != 2:
        raise ValueError("give (anode, cathode) for the exchange current densities and the coefficients")
    if not kelvin > 0.0 or temperature == 0.0:
        raise ValueError("temperature_c must be above -273.15 and not 0 (the component divides by it)")
    if not r > 0.0:
        raise ValueError("area_resistance_ohm_cm2 must be > 0")
    if not all(v > 0.0 for v in i0) or not all(v > 0.0 for v in alpha) or not n > 0.0:
        raise ValueError("exchange current densities, charge transfer coefficients and electrons must be > 0")
    weights = [1.0 / a for a in alpha]
    slope = math.log(10.0) * GAS_J_PER_MOL_K * kelvin / (n * FARADAY_C_PER_MOL) * sum(weights)
    ln_i0_eff = sum(w * math.log(v) for w, v in zip(weights, i0)) / sum(weights)
    i0_eff = math.exp(ln_i0_eff) * 1e4  # A/m2
    return {
        "temperature_c": temperature,
        "reversible_voltage_v": float(reversible_voltage_v),
        "ohmic_coefficients": [r * 1e-4, 0.0],
        "overvoltage_coefficients": [slope, 0.0, 0.0],
        "current_density_coefficients": [1.0 / i0_eff, 0.0, 0.0],
    }
