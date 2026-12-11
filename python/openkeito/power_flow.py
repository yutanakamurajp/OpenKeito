"""The operating point of a converter from a simple power flow.

The ``operating_point`` of a ``grid_following_converter`` or a
``grid_forming_converter`` holds the voltage and the angle of its bus that a
power flow gives for its powers (model.md). For a converter on one bus of an
otherwise linear network this needs no power-flow tool:

- :func:`thevenin` gives the Thevenin equivalent of the network at a bus,
  from two phasor solutions of the model itself, each with an ideal source
  at the bus (so every component the simulator solves in the steady state
  is included as it is: sources, lines, transformers with their clocks,
  loads);
- :func:`converter_operating_point` solves the two-bus power flow of a
  converter behind that equivalent in closed form and returns the
  ``operating_point`` to write into the converter. With ``dc_power_mw`` it
  adds the losses of the converter's reactor, so that a stack or a load on
  its dc side takes exactly that power.

The equivalent holds the injections of the other converters at their own
operating points; when several converters change together, use a power-flow
tool (python.md, "From a power flow").
"""

from __future__ import annotations

import cmath
import copy
import json
import math
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable, Mapping

__all__ = ["Thevenin", "thevenin", "converter_operating_point"]

_CONVERTERS = ("grid_following_converter", "grid_forming_converter")


@dataclass
class Thevenin:
    """The network seen from ``bus`` at ``frequency_hz``: the bus voltage is
    ``voltage + impedance_ohm * i`` for a balanced current ``i`` (phase a,
    rms) injected into the bus. ``voltage`` is the open-circuit phase-a
    voltage (rms phasor, cosine reference, V) and ``impedance_ohm`` the
    positive-sequence impedance per phase."""

    bus: str
    frequency_hz: float
    voltage: complex
    impedance_ohm: complex

    @property
    def line_voltage_kv(self) -> float:
        """The open-circuit line voltage in kV (rms)."""
        return math.sqrt(3.0) * abs(self.voltage) / 1e3

    @property
    def short_circuit_mva(self) -> float:
        """The three-phase short-circuit power at the open-circuit voltage."""
        return 3.0 * abs(self.voltage) ** 2 / abs(self.impedance_ohm) / 1e6


def _model(model: Any) -> dict[str, Any]:
    if isinstance(model, Mapping):
        return copy.deepcopy(dict(model))
    text = str(model)
    if not text.lstrip().startswith("{"):
        text = Path(text).read_text(encoding="utf-8")
    return json.loads(text)


def _converter(model: Mapping[str, Any], name: str) -> dict[str, Any]:
    for c in model.get("components", []):
        if c.get("name") == name:
            if c.get("type") not in _CONVERTERS:
                raise ValueError(f"{name} is a {c.get('type')}, not one of {', '.join(_CONVERTERS)}")
            return c
    raise ValueError(f"the model has no component {name}")


def thevenin(
    model: Any,
    bus: str,
    *,
    frequency_hz: float | None = None,
    without: str | Iterable[str] = (),
) -> Thevenin:
    """The Thevenin equivalent of the network of ``model`` (a dict, JSON text
    or a path) at ``bus``. The converters named in ``without`` (a name or
    several) inject nothing
    (their ``operating_point`` powers are set to 0 in a copy); every other
    component is as the model has it. ``frequency_hz`` defaults to the
    ``rated_frequency_hz`` of the first converter named in ``without``, else
    of the first converter on the bus, else 50 Hz.

    Two one-step runs of the model with an ideal three-phase source at the
    bus (at 1.0 and 0.9 of the bus's rated voltage) give two currents; the
    network being linear in the phasor solution, they give the equivalent."""
    from openkeito.gridtest import _probe

    m = _model(model)
    names = [without] if isinstance(without, str) else list(without)
    silenced = [_converter(m, name) for name in names]
    for c in silenced:
        op = dict(c.get("operating_point") or {})
        op.update(active_power_mw=0.0, reactive_power_mvar=0.0)
        c["operating_point"] = op
    on_bus = [c for c in m.get("components", []) if c.get("type") in _CONVERTERS and c.get("bus") == bus]
    if not on_bus:
        raise ValueError(f"no converter on bus {bus}: give the rated voltage through a converter there")
    kv = float(on_bus[0]["rated_voltage_kv"])
    if frequency_hz is None:
        frequency_hz = float((silenced or on_bus)[0].get("rated_frequency_hz", 50.0))
    v1 = kv / math.sqrt(3.0) * 1e3
    v2 = 0.9 * v1
    # The probe's current flows from the network into the probe: the
    # network receives its negative.
    i1 = -_probe(m, bus, kv, 0.0, frequency_hz, "_thevenin_probe")
    i2 = -_probe(m, bus, 0.9 * kv, 0.0, frequency_hz, "_thevenin_probe")
    z = (v1 - v2) / (i1 - i2)
    return Thevenin(bus=bus, frequency_hz=frequency_hz, voltage=v1 - z * i1, impedance_ohm=z)


def _bus_voltage(eq: Thevenin, s_mva: complex) -> complex:
    """The phase-a voltage (V) of the bus when it receives s_mva (MW + j Mvar,
    three phases) from a source on it: the higher root of the two-bus power
    flow."""
    e = eq.voltage
    z = eq.impedance_ohm
    # The network takes s = -S/3 per phase: |V|^4 + (2 Re(Z conj s) - |E|^2) |V|^2 + |Z|^2 |s|^2 = 0.
    s = -s_mva * 1e6 / 3.0
    b = 2.0 * (z * s.conjugate()).real - abs(e) ** 2
    c = abs(z) ** 2 * abs(s) ** 2
    disc = b * b - 4.0 * c
    if disc < 0.0:
        raise ValueError(
            f"no operating point: {s_mva.real:.6g} MW and {s_mva.imag:.6g} Mvar exceed what the network "
            f"carries at bus {eq.bus} (short-circuit power {eq.short_circuit_mva:.6g} MVA)")
    v2 = 0.5 * (-b + math.sqrt(disc))
    # |V|^2 + Z conj(s) = E conj(V).
    return (v2 + (z * s.conjugate()).conjugate()) / e.conjugate()


def converter_operating_point(
    model: Any,
    converter: str,
    *,
    active_power_mw: float | None = None,
    reactive_power_mvar: float | None = None,
    dc_power_mw: float | None = None,
    equivalent: Thevenin | None = None,
) -> dict[str, float]:
    """The ``operating_point`` of the converter named ``converter`` for its
    powers, from :func:`thevenin` at its bus without it: a dict with
    ``active_power_mw``, ``reactive_power_mvar``, ``voltage_kv`` (line, rms)
    and ``angle_deg`` (of phase a, as the model's phasors).

    Powers are injected into the bus (a rectifier has a negative active
    power). Those not given are taken from the converter's
    ``operating_point`` (else 0). ``dc_power_mw`` replaces
    ``active_power_mw`` by the power of the source behind the reactor of a
    ``grid_following_converter`` (its signal ``p_dc``, negative when the dc
    side takes power): the active power at the bus is then that power less
    the losses of ``reactor_resistance_pu`` (default 0.005), which this
    function finds by iteration. ``equivalent`` reuses an equivalent from
    :func:`thevenin` (it must be the one of the converter's bus)."""
    m = _model(model)
    conv = _converter(m, converter)
    op = conv.get("operating_point") or {}
    q = float(op.get("reactive_power_mvar", 0.0) if reactive_power_mvar is None else reactive_power_mvar)
    if dc_power_mw is not None and active_power_mw is not None:
        raise ValueError("give active_power_mw or dc_power_mw, not both")
    eq = equivalent or thevenin(m, conv["bus"], without=[converter])
    if dc_power_mw is None:
        p = float(op.get("active_power_mw", 0.0) if active_power_mw is None else active_power_mw)
        v = _bus_voltage(eq, complex(p, q))
    else:
        if conv["type"] != "grid_following_converter":
            raise ValueError("dc_power_mw needs a grid_following_converter")
        s_rated = float(conv["rated_power_mva"])
        v_rated = float(conv["rated_voltage_kv"]) * 1e3
        r_pu = float(conv.get("reactor_resistance_pu", 0.005))
        p = float(dc_power_mw)
        for _ in range(100):
            v = _bus_voltage(eq, complex(p, q))
            v_pu = math.sqrt(3.0) * abs(v) / v_rated
            loss = r_pu * s_rated * (abs(complex(p, q)) / (s_rated * v_pu)) ** 2
            p_new = float(dc_power_mw) - loss
            if abs(p_new - p) <= 1e-13 * max(1.0, abs(p)):
                p = p_new
                break
            p = p_new
        else:
            raise ValueError("the losses of the reactor did not converge")
        v = _bus_voltage(eq, complex(p, q))
    return {
        "active_power_mw": p,
        "reactive_power_mvar": q,
        "voltage_kv": math.sqrt(3.0) * abs(v) / 1e3,
        "angle_deg": math.degrees(cmath.phase(v)),
    }
