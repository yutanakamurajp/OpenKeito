"""Governors, excitation systems and stabilizers of synchronous machines as
control blocks.

Every function takes the name of a ``synchronous_machine`` and the constants
of a model under the symbols of its source, and returns a list of control
blocks (plain dicts of the model format):

- governors: :func:`tgov1`, :func:`ieeeg1`, :func:`steam_nonreheat`,
  :func:`hydro`; the torque of the machine G is the signal ``G_tm``;
- excitation systems: :func:`sexs`, :func:`st1a`, :func:`ac1c`; the field
  voltage is ``G_efd``;
- the stabilizer :func:`pss1a`; its output ``G_vs`` is an input of the
  excitation systems (``stabilizer=True``).

:func:`saturation_curve` turns the saturation of a machine given by two
factors or by Kundur's ``Asat``, ``Bsat``, ``psi_T1`` into the points of the
open-circuit curve of the field ``saturation`` (format 0.20), and
:func:`saturation_factor` gives the factor Ks of such a curve as the machine
computes it.

:func:`add_controls` puts the blocks into a model and connects the machine:

    from openkeito import dynamics

    dynamics.add_controls(
        model, "G1",
        dynamics.tgov1("G1", r=0.05, t1=0.5, t2=2.1, t3=7.0, vmax=1.1, vmin=0.0),
        dynamics.sexs("G1", k=100.0, ta=1.0, tb=10.0, te=0.1, emin=-4.0, emax=5.0))

The references are the values that hold the operating point the machine
starts from, taken at t = 0 (``initial_value`` blocks), plus a change that is
a constant 0 and can be replaced by a function of time: ``G_pref_change`` (per
unit of the rated power; of the gate for :func:`hydro`) and ``G_vref_change``
(per unit of the rated voltage). At the rated speed a change of
``G_pref_change`` by 0.01 moves the power (the gate) by 0.01, whatever the
droop, and the integral of the AGC has the same unit. Powers are in per unit of
``rated_power_mva``, the torque is the power over the speed. Limits hold the
state of their integrator or lag (no wind-up).

The equations and their sources are in docs/python.md ("Machine controls").
"""

from __future__ import annotations

import math
from typing import Any, Iterable, Mapping, MutableMapping

import numpy as np

__all__ = [
    "ac1c",
    "add_controls",
    "hydro",
    "ieeeg1",
    "pss1a",
    "saturation_curve",
    "saturation_factor",
    "sexs",
    "st1a",
    "steam_nonreheat",
    "tgov1",
]

Block = dict[str, Any]

#: The format version with every block and field that the functions use
#: (``expression``; signals as limits are older).
_VERSION = (0, 8)
#: Points of the table that inverts V (KE + SE(V)) for the limit VFEMAX.
_CEILING_POINTS = 401


def _positive(**values: float) -> None:
    for name, v in values.items():
        if not (math.isfinite(v) and v > 0.0):
            raise ValueError(f"{name} must be > 0, not {v}")


def _non_negative(**values: float) -> None:
    for name, v in values.items():
        if not (math.isfinite(v) and v >= 0.0):
            raise ValueError(f"{name} must be >= 0, not {v}")


def _ordered(low_name: str, low: float | None, high_name: str, high: float | None) -> None:
    if low is not None and high is not None and not low < high:
        raise ValueError(f"{low_name} ({low}) must be < {high_name} ({high})")


def _lead(lead_name: str, lead: float, lag_name: str, lag: float) -> None:
    """A lead needs its lag: (1 + s lead) alone has no finite response to a step."""
    _non_negative(**{lead_name: lead, lag_name: lag})
    if lead > 0.0 and lag == 0.0:
        raise ValueError(f"{lead_name} > 0 needs {lag_name} > 0")


def _signal(g: str, name: str, signal: str) -> Block:
    return {"type": "measurement", "name": f"{g}_{name}",
            "quantity": {"type": "component_signal", "component": g, "signal": signal}}


def _sum(name: str, *terms: tuple[str, float]) -> Block:
    """The sum of factor * signal: a ``sum`` block for factors of 1 and -1, an ``expression`` for others."""
    terms = tuple(t for t in terms if t[1] != 0.0)
    inputs = [t[0] for t in terms]
    if all(abs(t[1]) == 1.0 for t in terms):
        return {"type": "sum", "name": name, "inputs": inputs, "signs": [t[1] for t in terms]}
    return {"type": "expression", "name": name, "inputs": inputs,
            "expression": " + ".join(f"({t[1]!r})*u{n}" for n, t in enumerate(terms))}


def _limited(block: Block, minimum: float | str | None, maximum: float | str | None) -> Block:
    if minimum is not None:
        block["minimum"] = minimum
    if maximum is not None:
        block["maximum"] = maximum
    return block


def _speed(g: str) -> list[Block]:
    """``G_dw`` = speed - 1."""
    return [_signal(g, "speed", "speed_pu"), {"type": "constant", "name": f"{g}_one", "value": 1.0},
            _sum(f"{g}_dw", (f"{g}_speed", 1.0), (f"{g}_one", -1.0))]


def _references(g: str, scale: float, offset: float, agc_gain_per_s: float, change: float) -> list[Block]:
    """``G_pref`` = scale Tm0 + offset + change (``G_pref_change`` + the integral of the AGC); ``change`` is Pref per
    unit of the power, or of the gate."""
    _non_negative(agc_gain_per_s=agc_gain_per_s)
    blocks: list[Block] = [
        _signal(g, "tm0", "initial_mechanical_torque_pu"),
        {"type": "expression", "name": f"{g}_pref_now", "inputs": [f"{g}_tm0"],
         "expression": f"({scale!r})*u0 + ({offset!r})"},
        {"type": "initial_value", "name": f"{g}_pref0", "input": f"{g}_pref_now"},
        {"type": "constant", "name": f"{g}_pref_change", "value": 0.0},
    ]
    terms = [(f"{g}_pref0", 1.0), (f"{g}_pref_change", change)]
    if agc_gain_per_s > 0.0:
        blocks.append({"type": "integrator", "name": f"{g}_agc", "input": f"{g}_dw", "gain_per_s": -agc_gain_per_s})
        terms.append((f"{g}_agc", change))
    return blocks + [_sum(f"{g}_pref", *terms)]


def _torque(g: str) -> Block:
    return {"type": "quotient", "name": f"{g}_tm", "inputs": [f"{g}_pm", f"{g}_speed"], "minimum_denominator": 0.1}


# Governors ------------------------------------------------------------------------


def tgov1(machine: str, *, r: float, t1: float, t2: float, t3: float, vmax: float, vmin: float,
          dt: float = 0.0, agc_gain_per_s: float = 0.0) -> list[Block]:
    """The steam turbine and governor TGOV1 (IEEE PES-TR1, figure 2-1).

    The valve is (Pref - dw / R) behind 1 / (1 + s T1) within VMIN and VMAX,
    the power the valve behind (1 + s T2) / (1 + s T3) less DT dw; T2 / T3
    is the share of the high-pressure stage, T3 the time constant of the
    reheater. In a steady state dw = -R dP / (1 + R DT).

    agc_gain_per_s: the integral of -dw with this gain, ``G_agc``, in per unit
    of the rated power, is added to the reference like ``G_pref_change``,
    which brings the frequency of an island back to its rated value.
    """
    g = machine
    _positive(r=r, t1=t1)
    _lead("t2", t2, "t3", t3)
    _non_negative(dt=dt)
    _ordered("vmin", vmin, "vmax", vmax)
    blocks = _speed(g) + _references(g, 1.0, 0.0, agc_gain_per_s, 1.0) + [
        _sum(f"{g}_valve_command", (f"{g}_pref", 1.0), (f"{g}_dw", -1.0 / r)),
        {"type": "lag", "name": f"{g}_valve", "input": f"{g}_valve_command", "time_constant_s": t1,
         "minimum": vmin, "maximum": vmax},
    ]
    steam = f"{g}_valve"
    if t3 > 0.0:
        steam = f"{g}_steam"
        blocks.append({"type": "lead_lag", "name": steam, "input": f"{g}_valve",
                       "lead_time_constant_s": t2, "lag_time_constant_s": t3})
    return blocks + [_sum(f"{g}_pm", (steam, 1.0), (f"{g}_dw", -dt)), _torque(g)]


def steam_nonreheat(machine: str, *, r: float, tg: float, tch: float, pmax: float, pmin: float = 0.0,
                    agc_gain_per_s: float = 0.0) -> list[Block]:
    """A steam turbine without reheat: the governor 1 / (1 + s TG) with the
    droop R and the limits PMIN and PMAX of the valve, and the steam chest
    1 / (1 + s TCH). In a steady state dw = -R dP.

    agc_gain_per_s: as for :func:`tgov1`.
    """
    g = machine
    _positive(r=r, tg=tg, tch=tch)
    _ordered("pmin", pmin, "pmax", pmax)
    return _speed(g) + _references(g, 1.0, 0.0, agc_gain_per_s, 1.0) + [
        _sum(f"{g}_valve_command", (f"{g}_pref", 1.0), (f"{g}_dw", -1.0 / r)),
        {"type": "lag", "name": f"{g}_valve", "input": f"{g}_valve_command", "time_constant_s": tg,
         "minimum": pmin, "maximum": pmax},
        {"type": "lag", "name": f"{g}_pm", "input": f"{g}_valve", "time_constant_s": tch},
        _torque(g),
    ]


def ieeeg1(machine: str, *, k: float, t1: float, t2: float, t3: float, uo: float, uc: float, pmax: float,
           pmin: float, t4: float, k1: float, t5: float = 0.0, k3: float = 0.0, t6: float = 0.0, k5: float = 0.0,
           t7: float = 0.0, k7: float = 0.0, agc_gain_per_s: float = 0.0) -> list[Block]:
    """The steam turbine and governor IEEEG1 (IEEE Committee Report 1973;
    IEEE PES-TR1, figure 2-3) of a unit with one shaft.

    The valve is an integrator within PMIN and PMAX, driven by
    (Pref - K (1 + s T2) / (1 + s T1) dw - valve) / T3 within the rates UC
    (closing, < 0) and UO (opening, > 0) in per unit per second. The steam
    passes the lags T4, T5, T6 and T7 in turn (a lag of 0 is left out), and
    the stages after them give the shares K1, K3, K5 and K7 of the power. K
    is 1 / droop; in a steady state dw = -dP / (K (K1 + K3 + K5 + K7)). Pref
    is a position of the valve: the changes of the power in ``G_pref_change``
    and ``G_agc`` enter it divided by K1 + K3 + K5 + K7.

    The shares K2, K4, K6 and K8 of a second shaft and the dead band of the
    speed are left out. agc_gain_per_s: as for :func:`tgov1`.
    """
    g = machine
    _positive(k=k, t3=t3, uo=uo)
    _lead("t2", t2, "t1", t1)
    _non_negative(t4=t4, t5=t5, t6=t6, t7=t7, k1=k1, k3=k3, k5=k5, k7=k7)
    if not (math.isfinite(uc) and uc < 0.0):
        raise ValueError(f"uc, the closing rate, must be < 0, not {uc}")
    _ordered("pmin", pmin, "pmax", pmax)
    total = k1 + k3 + k5 + k7
    _positive(**{"k1 + k3 + k5 + k7": total})
    blocks = _speed(g) + _references(g, 1.0 / total, 0.0, agc_gain_per_s, 1.0 / total)
    if t1 > 0.0:
        blocks.append({"type": "lead_lag", "name": f"{g}_governor", "input": f"{g}_dw", "gain": k,
                       "lead_time_constant_s": t2, "lag_time_constant_s": t1})
    else:
        blocks.append({"type": "gain", "name": f"{g}_governor", "input": f"{g}_dw", "gain": k})
    blocks += [
        _sum(f"{g}_valve_error", (f"{g}_pref", 1.0 / t3), (f"{g}_governor", -1.0 / t3), (f"{g}_valve", -1.0 / t3)),
        {"type": "limiter", "name": f"{g}_valve_rate", "input": f"{g}_valve_error", "minimum": uc, "maximum": uo},
        {"type": "integrator", "name": f"{g}_valve", "input": f"{g}_valve_rate", "initial_value": f"{g}_pref0",
         "minimum": pmin, "maximum": pmax},
    ]
    last, shares = f"{g}_valve", []
    for n, (t, share) in enumerate(((t4, k1), (t5, k3), (t6, k5), (t7, k7)), start=1):
        if t > 0.0:
            blocks.append({"type": "lag", "name": f"{g}_steam{n}", "input": last, "time_constant_s": t})
            last = f"{g}_steam{n}"
        if share > 0.0:
            shares.append((last, share))
    return blocks + [_sum(f"{g}_pm", *shares), _torque(g)]


def hydro(machine: str, *, rp: float, rt: float, tr: float, tg: float, tp: float, velop: float, velcl: float,
          pmax: float, pmin: float, tw: float, at: float = 1.0, qnl: float = 0.0, dturb: float = 0.0,
          agc_gain_per_s: float = 0.0) -> list[Block]:
    """A hydro turbine with a mechanical hydraulic governor: the governor of
    IEEE PES-TR1, figure 4-3, and the turbine with an inelastic water column
    of its figure 4-15, which together are the model called HYGOV there.

    Governor: the gate is an integrator within PMIN and PMAX, driven by
    (Pref - dw - (RP + RT s TR / (1 + s TR)) gate) / (TG (1 + s TP)) within
    the rates VELCL (< 0) and VELOP (> 0). Turbine: the head h = (q / gate)^2,
    the flow TW dq/dt = 1 - h and the power P = AT h (q - QNL) - DTURB gate dw.
    In a steady state dw = -(RP / AT) dP (without DTURB): the droop RP is one
    of the gate.

    The dead bands and the table from the gate to the power are left out; PMIN
    must be > 0, since the head divides by the gate. Pref is RP times the gate
    at the rated speed: ``G_pref_change`` and ``G_agc``, in per unit of the
    gate, enter it times RP. agc_gain_per_s: as for :func:`tgov1`, on the gate.
    """
    g = machine
    _positive(rp=rp, tr=tr, tg=tg, velop=velop, pmin=pmin, tw=tw, at=at)
    _non_negative(rt=rt, tp=tp, qnl=qnl, dturb=dturb)
    if not (math.isfinite(velcl) and velcl < 0.0):
        raise ValueError(f"velcl, the closing rate, must be < 0, not {velcl}")
    _ordered("pmin", pmin, "pmax", pmax)
    blocks = _speed(g) + _references(g, rp / at, rp * qnl, agc_gain_per_s, rp) + [
        {"type": "gain", "name": f"{g}_gate0", "input": f"{g}_pref0", "gain": 1.0 / rp},
        # The temporary droop as a share of the gate less its slow part: 0 in
        # the steady state.
        {"type": "lag", "name": f"{g}_gate_slow", "input": f"{g}_gate", "time_constant_s": tr},
        _sum(f"{g}_pilot_input", (f"{g}_pref", 1.0 / tg), (f"{g}_dw", -1.0 / tg), (f"{g}_gate", -(rp + rt) / tg),
             (f"{g}_gate_slow", rt / tg)),
    ]
    pilot = f"{g}_pilot_input"
    if tp > 0.0:
        pilot = f"{g}_pilot"
        blocks.append({"type": "lag", "name": pilot, "input": f"{g}_pilot_input", "time_constant_s": tp})
    return blocks + [
        {"type": "limiter", "name": f"{g}_gate_rate", "input": pilot, "minimum": velcl, "maximum": velop},
        {"type": "integrator", "name": f"{g}_gate", "input": f"{g}_gate_rate", "initial_value": f"{g}_gate0",
         "minimum": pmin, "maximum": pmax},
        {"type": "expression", "name": f"{g}_head", "inputs": [f"{g}_flow", f"{g}_gate"], "expression": "(u0/u1)^2"},
        _sum(f"{g}_flow_rate", (f"{g}_one", 1.0), (f"{g}_head", -1.0)),
        {"type": "integrator", "name": f"{g}_flow", "input": f"{g}_flow_rate", "gain_per_s": 1.0 / tw,
         "initial_value": f"{g}_gate0"},
        {"type": "expression", "name": f"{g}_pm", "inputs": [f"{g}_head", f"{g}_flow", f"{g}_gate", f"{g}_dw"],
         "expression": f"({at!r})*u0*(u1 - ({qnl!r})) - ({dturb!r})*u2*u3"},
        _torque(g),
    ]


# Excitation systems ---------------------------------------------------------------


def _voltage_error(g: str, tr: float, initial: Iterable[Block], initial_error: str, stabilizer: bool | str,
                   feedback: str | None = None) -> list[Block]:
    """``G_vi`` = ``G_vref`` - ``G_vc`` + the stabilizer - the rate feedback.
    The reference is Vt + ``initial_error`` at t = 0."""
    _non_negative(tr=tr)
    blocks: list[Block] = [_signal(g, "vt", "terminal_voltage_pu"), *initial]
    vc = f"{g}_vt"
    if tr > 0.0:
        vc = f"{g}_vc"
        blocks.append({"type": "lag", "name": vc, "input": f"{g}_vt", "time_constant_s": tr})
    terms = [(f"{g}_vref", 1.0), (vc, -1.0)]
    if stabilizer:
        terms.append((f"{g}_vs" if stabilizer is True else stabilizer, 1.0))
    if feedback is not None:
        terms.append((feedback, -1.0))
    return blocks + [
        _sum(f"{g}_vref_now", (f"{g}_vt", 1.0), (initial_error, 1.0)),
        {"type": "initial_value", "name": f"{g}_vref0", "input": f"{g}_vref_now"},
        {"type": "constant", "name": f"{g}_vref_change", "value": 0.0},
        _sum(f"{g}_vref", (f"{g}_vref0", 1.0), (f"{g}_vref_change", 1.0)),
        _sum(f"{g}_vi", *terms),
    ]


def _lead_lag(g: str, name: str, source: str, lead: float, lag: float, blocks: list[Block]) -> str:
    """Adds (1 + s lead) / (1 + s lag) when it is in use; returns the signal after it."""
    if lag == 0.0 or lead == lag:
        return source
    blocks.append({"type": "lead_lag", "name": f"{g}_{name}", "input": source, "lead_time_constant_s": lead,
                   "lag_time_constant_s": lag})
    return f"{g}_{name}"


def sexs(machine: str, *, k: float, ta: float, tb: float, te: float, emin: float, emax: float, tr: float = 0.0,
         stabilizer: bool | str = False) -> list[Block]:
    """The simplified excitation system SEXS: Efd = K / (1 + s TE)
    (1 + s TA) / (1 + s TB) (Vref - Vt + Vs), within EMIN and EMAX.

    ta: the time constant TA in seconds, not the ratio ``tatb`` = TA / TB of
    ExcSEXS in the CIM (IEC 61970-302), whose proportional-integral stage is
    not part of this model.
    tr: a lag of the measured voltage (0: none). stabilizer: True for the
    output ``<machine>_vs`` of :func:`pss1a`, or the name of a signal.
    """
    g = machine
    _positive(k=k, te=te)
    _lead("ta", ta, "tb", tb)
    _ordered("emin", emin, "emax", emax)
    initial = [_signal(g, "efd0", "initial_field_voltage_pu"),
               {"type": "gain", "name": f"{g}_error0", "input": f"{g}_efd0", "gain": 1.0 / k}]
    blocks = _voltage_error(g, tr, initial, f"{g}_error0", stabilizer)
    last = _lead_lag(g, "compensated", f"{g}_vi", ta, tb, blocks)
    return blocks + [{"type": "lag", "name": f"{g}_efd", "input": last, "gain": k, "time_constant_s": te,
                      "minimum": emin, "maximum": emax}]


def st1a(machine: str, *, ka: float, ta: float, vrmax: float, vrmin: float, kc: float = 0.0, tc: float = 0.0,
         tb: float = 0.0, tc1: float = 0.0, tb1: float = 0.0, vamax: float | None = None, vamin: float | None = None,
         vimax: float | None = None, vimin: float | None = None, kf: float = 0.0, tf: float = 0.0, klr: float = 0.0,
         ilr: float = 0.0, tr: float = 0.0, stabilizer: bool | str = False) -> list[Block]:
    """The potential-source static exciter ST1A of IEEE Std 421.5.

    VI = Vref - VC + Vs - VF within VIMIN and VIMAX, the lead-lags
    (1 + s TC) / (1 + s TB) and (1 + s TC1) / (1 + s TB1), the regulator
    KA / (1 + s TA) within VAMIN and VAMAX, less KLR (IFD - ILR) while that is
    > 0, and Efd within VT VRMIN and VT VRMAX - KC IFD. VF = s KF / (1 + s TF)
    Efd. A limit of None, a lead-lag with TB = 0 and the gains of 0 are left
    out. The limits by an under- or overexcitation limiter are not part.

    tr, stabilizer: as for :func:`sexs`.
    """
    g = machine
    _positive(ka=ka)
    _non_negative(ta=ta, kc=kc, kf=kf, tf=tf, klr=klr, ilr=ilr)
    _lead("tc", tc, "tb", tb)
    _lead("tc1", tc1, "tb1", tb1)
    _ordered("vrmin", vrmin, "vrmax", vrmax)
    _ordered("vamin", vamin, "vamax", vamax)
    _ordered("vimin", vimin, "vimax", vimax)
    if kf > 0.0 and (tf == 0.0 or ta == 0.0):
        raise ValueError("the rate feedback (kf > 0) needs tf > 0 and ta > 0")
    initial = [_signal(g, "efd0", "initial_field_voltage_pu"), _signal(g, "ifd", "field_current_pu")]
    # What the regulator gives in the steady state, divided by its gain.
    if klr > 0.0:
        initial.append({"type": "expression", "name": f"{g}_error0", "inputs": [f"{g}_efd0", f"{g}_ifd"],
                        "expression": f"(u0 + ({klr!r})*max(u1 - ({ilr!r}), 0))/({ka!r})"})
    else:
        initial.append({"type": "gain", "name": f"{g}_error0", "input": f"{g}_efd0", "gain": 1.0 / ka})
    blocks = _voltage_error(g, tr, initial, f"{g}_error0", stabilizer, f"{g}_vf" if kf > 0.0 else None)
    last = f"{g}_vi"
    if vimin is not None or vimax is not None:
        blocks.append(_limited({"type": "limiter", "name": f"{g}_vi_limited", "input": last}, vimin, vimax))
        last = f"{g}_vi_limited"
    last = _lead_lag(g, "compensated", last, tc, tb, blocks)
    last = _lead_lag(g, "compensated1", last, tc1, tb1, blocks)
    if ta > 0.0:
        blocks.append(_limited({"type": "lag", "name": f"{g}_va", "input": last, "gain": ka, "time_constant_s": ta},
                               vamin, vamax))
    else:
        blocks.append({"type": "gain", "name": f"{g}_va" if vamin is None and vamax is None else f"{g}_va_free",
                       "input": last, "gain": ka})
        if vamin is not None or vamax is not None:
            blocks.append(_limited({"type": "limiter", "name": f"{g}_va", "input": f"{g}_va_free"}, vamin, vamax))
    last = f"{g}_va"
    if klr > 0.0:
        blocks.append({"type": "expression", "name": f"{g}_va_less_current", "inputs": [last, f"{g}_ifd"],
                       "expression": f"u0 - ({klr!r})*max(u1 - ({ilr!r}), 0)"})
        last = f"{g}_va_less_current"
    blocks += [
        {"type": "gain", "name": f"{g}_efd_min", "input": f"{g}_vt", "gain": vrmin},
        _sum(f"{g}_efd_max", (f"{g}_vt", vrmax), (f"{g}_ifd", -kc)),
        {"type": "limiter", "name": f"{g}_efd", "input": last, "minimum": f"{g}_efd_min", "maximum": f"{g}_efd_max"},
    ]
    if kf > 0.0:
        blocks.append({"type": "transfer_function", "name": f"{g}_vf", "input": f"{g}_efd",
                       "numerator": [kf, 0.0], "denominator": [tf, 1.0]})
    return blocks


def _saturation(e1: float, se1: float, e2: float, se2: float) -> tuple[float, float]:
    """A and B of SE(V) = A exp(B V) through (E1, SE1) and (E2, SE2)."""
    if se1 == 0.0 and se2 == 0.0:
        return 0.0, 0.0
    _positive(e1=e1, se1=se1, e2=e2, se2=se2)
    if (e1 - e2) * (se1 - se2) <= 0.0:
        raise ValueError("the saturation must rise with the voltage: se1 and se2 are in the order of e1 and e2")
    b = math.log(se1 / se2) / (e1 - e2)
    return se1 * math.exp(-b * e1), b


def ac1c(machine: str, *, ka: float, ta: float, vamax: float, vamin: float, vrmax: float, vrmin: float, te: float,
         ke: float, kd: float, kc: float, kf: float, tf: float, e1: float = 0.0, se1: float = 0.0, e2: float = 0.0,
         se2: float = 0.0, vfemax: float | None = None, vemin: float = 0.0, tc: float = 0.0, tb: float = 0.0,
         tr: float = 0.0, stabilizer: bool | str = False) -> list[Block]:
    """The field-controlled alternator with rectifiers AC1C of IEEE Std 421.5
    (the main path of AC1A with the limit VFEMAX of the exciter field current).

    VI = Vref - VC + Vs - VF, the lead-lag (1 + s TC) / (1 + s TB), the
    regulator KA / (1 + s TA) within VAMIN and VAMAX, and VR within VRMIN and
    VRMAX (EFEMIN and EFEMAX in published block diagrams, at the same place).
    The exciter: TE dVE/dt = VR - VFE with VFE = KD IFD + (KE + SE(VE))
    VE; VE is held above VEMIN and (with VFEMAX) below the voltage at which
    VFE is VFEMAX. Efd = FEX(IN) VE with IN = KC IFD / VE and the regulation
    of a three-phase bridge, FEX = 1 - IN / sqrt(3) up to IN = sqrt(3) / 4,
    sqrt(3/4 - IN^2) up to 3/4 and sqrt(3) (1 - IN) up to 1. The stabilizing
    feedback VF = s KF / (1 + s TF) VFE. The saturation is SE(VE) = A
    exp(B VE) through SE1 at E1 and SE2 at E2 (0 for both: none). The limits by
    an under- or overexcitation limiter are not part.

    tr, stabilizer: as for :func:`sexs`.
    """
    g = machine
    _positive(ka=ka, ta=ta, te=te)
    _non_negative(ke=ke, kd=kd, kc=kc, kf=kf, tf=tf, vemin=vemin)
    _lead("tc", tc, "tb", tb)
    _ordered("vamin", vamin, "vamax", vamax)
    _ordered("vrmin", vrmin, "vrmax", vrmax)
    a, b = _saturation(e1, se1, e2, se2)
    if ke == 0.0 and a == 0.0:
        raise ValueError("ke must be > 0 without saturation")
    if kf > 0.0 and tf == 0.0:
        raise ValueError("the rate feedback (kf > 0) needs tf > 0")
    # With m the point of the circle x^2 + y^2 = 3/4 at which its tangent
    # passes (IN, FEX): IN itself between sqrt(3)/4 and 3/4, and the nearer of
    # these two outside, where FEX is the tangent. So 3/4 = m IN +
    # sqrt(3/4 - m^2) FEX, which gives FEX from IN and, times VE, VE from Efd
    # and KC IFD.
    low, high = f"{math.sqrt(3.0) / 4.0!r}", "0.75"
    vfe = f"({kd!r})*u1 + (({ke!r}) + ({a!r})*exp(({b!r})*u0))*u0"
    initial: list[Block] = [
        _signal(g, "efd0", "initial_field_voltage_pu"), _signal(g, "ifd", "field_current_pu"),
        {"type": "gain", "name": f"{g}_kc_ifd", "input": f"{g}_ifd", "gain": kc},
        {"type": "expression", "name": f"{g}_tangent0", "inputs": [f"{g}_efd0", f"{g}_kc_ifd"],
         "expression": f"min(max(sqrt(0.75)*u1/max(hypot(u0, u1), 1e-9), {low}), {high})"},
        {"type": "expression", "name": f"{g}_ve0", "inputs": [f"{g}_efd0", f"{g}_kc_ifd", f"{g}_tangent0"],
         "expression": "(u2*u1 + sqrt(0.75 - u2^2)*u0)/0.75"},
        {"type": "expression", "name": f"{g}_error0", "inputs": [f"{g}_ve0", f"{g}_ifd"],
         "expression": f"({vfe})/({ka!r})"},
    ]
    blocks = _voltage_error(g, tr, initial, f"{g}_error0", stabilizer, f"{g}_vf" if kf > 0.0 else None)
    last = _lead_lag(g, "compensated", f"{g}_vi", tc, tb, blocks)
    exciter: Block = {"type": "integrator", "name": f"{g}_ve", "input": f"{g}_ve_rate", "gain_per_s": 1.0 / te,
                      "initial_value": f"{g}_ve0", "minimum": vemin}
    if vfemax is not None:
        _positive(vfemax=vfemax)
        # VE at which (KE + SE(VE)) VE = VFEMAX - KD IFD.
        top = vfemax / ke if ke > 0.0 else 1.0
        while (ke + a * math.exp(b * top)) * top < vfemax:
            top *= 2.0
        v = np.linspace(0.0, top, _CEILING_POINTS)
        field = (ke + a * np.exp(b * v)) * v
        blocks += [
            {"type": "constant", "name": f"{g}_vfemax", "value": vfemax},
            _sum(f"{g}_vfe_left", (f"{g}_vfemax", 1.0), (f"{g}_ifd", -kd)),
            {"type": "piecewise_linear", "name": f"{g}_ve_max", "input": f"{g}_vfe_left",
             "x": [float(x) for x in field], "y": [float(x) for x in v]},
        ]
        exciter["maximum"] = f"{g}_ve_max"
    blocks += [
        {"type": "lag", "name": f"{g}_va", "input": last, "gain": ka, "time_constant_s": ta, "minimum": vamin,
         "maximum": vamax},
        {"type": "limiter", "name": f"{g}_vr", "input": f"{g}_va", "minimum": vrmin, "maximum": vrmax},
        {"type": "expression", "name": f"{g}_vfe", "inputs": [f"{g}_ve", f"{g}_ifd"], "expression": vfe},
        _sum(f"{g}_ve_rate", (f"{g}_vr", 1.0), (f"{g}_vfe", -1.0)),
        exciter,
        {"type": "expression", "name": f"{g}_in", "inputs": [f"{g}_kc_ifd", f"{g}_ve"],
         "expression": "max(u0, 0)/max(u1, 1e-9)"},
        {"type": "expression", "name": f"{g}_tangent", "inputs": [f"{g}_in"], "expression": f"min(max(u0, {low}), {high})"},
        {"type": "expression", "name": f"{g}_efd", "inputs": [f"{g}_ve", f"{g}_in", f"{g}_tangent"],
         "expression": "u0*max((0.75 - u2*u1)/sqrt(0.75 - u2^2), 0)"},
    ]
    if kf > 0.0:
        blocks.append({"type": "transfer_function", "name": f"{g}_vf", "input": f"{g}_vfe",
                       "numerator": [kf, 0.0], "denominator": [tf, 1.0]})
    return blocks


# Stabilizer -----------------------------------------------------------------------


def pss1a(machine: str, *, ks: float, t5: float, t1: float = 0.0, t2: float = 0.0, t3: float = 0.0, t4: float = 0.0,
          t6: float = 0.0, a1: float = 0.0, a2: float = 0.0, vstmax: float, vstmin: float,
          signal: str = "speed") -> list[Block]:
    """The stabilizer PSS1A of IEEE Std 421.5 with one input: the transducer
    1 / (1 + s T6), KS s T5 / (1 + s T5), the filter 1 / (1 + A1 s + A2 s^2)
    and the lead-lags (1 + s T1) / (1 + s T2) and (1 + s T3) / (1 + s T4),
    within VSTMIN and VSTMAX. The output is ``<machine>_vs``.

    signal: "speed" (the speed less 1) or "power" (the active power in per
    unit of the rating, for which KS is negative).
    """
    g = machine
    _positive(t5=t5)
    _non_negative(t6=t6, a1=a1, a2=a2)
    _lead("t1", t1, "t2", t2)
    _lead("t3", t3, "t4", t4)
    _ordered("vstmin", vstmin, "vstmax", vstmax)
    if not (math.isfinite(ks) and ks != 0.0):
        raise ValueError(f"ks must be a number other than 0, not {ks}")
    if signal == "speed":
        blocks, last = _speed(g), f"{g}_dw"
    elif signal == "power":
        blocks, last = [_signal(g, "pe", "active_power_pu")], f"{g}_pe"
    else:
        raise ValueError(f'signal must be "speed" or "power", not {signal!r}')
    if t6 > 0.0:
        blocks.append({"type": "lag", "name": f"{g}_vs_input", "input": last, "time_constant_s": t6})
        last = f"{g}_vs_input"
    blocks.append({"type": "transfer_function", "name": f"{g}_vs_washout", "input": last,
                   "numerator": [ks * t5, 0.0], "denominator": [t5, 1.0]})
    last = f"{g}_vs_washout"
    if a1 > 0.0 or a2 > 0.0:
        blocks.append({"type": "transfer_function", "name": f"{g}_vs_filtered", "input": last, "numerator": [1.0],
                       "denominator": [a2, a1, 1.0] if a2 > 0.0 else [a1, 1.0]})
        last = f"{g}_vs_filtered"
    last = _lead_lag(g, "vs_lead1", last, t1, t2, blocks)
    last = _lead_lag(g, "vs_lead2", last, t3, t4, blocks)
    return blocks + [{"type": "limiter", "name": f"{g}_vs", "input": last, "minimum": vstmin, "maximum": vstmax}]


# Saturation of the machine ----------------------------------------------------------


def _saturation_cubic(voltage: list[float], excess: list[float]) -> tuple[list[float], list[float]]:
    """r = psi_I / V at the points (0 at the first) and the slopes dr/dV of
    the monotone cubic through them: the weighted harmonic means of the
    neighbouring secants (Fritsch and Butland, 1984; 0 where one is 0), 0 at
    the first point and the last secant at the last (as the machine)."""
    n = len(voltage)
    r = [0.0 if k == 0 or voltage[k] <= 0.0 else excess[k] / voltage[k] for k in range(n)]
    secant = [(r[k + 1] - r[k]) / (voltage[k + 1] - voltage[k]) for k in range(n - 1)]
    slope = [0.0] * n
    for k in range(1, n - 1):
        before, after = voltage[k] - voltage[k - 1], voltage[k + 1] - voltage[k]
        s0, s1 = secant[k - 1], secant[k]
        if s0 > 0.0 and s1 > 0.0:
            w0, w1 = 2.0 * after + before, after + 2.0 * before
            slope[k] = (w0 + w1) / (w0 / s0 + w1 / s1)
    slope[n - 1] = secant[n - 2]
    return r, slope


def saturation_factor(saturation: Mapping[str, Any], psi: float) -> float:
    """Ks = 1 / (1 + r(psi)) of the field ``saturation`` of a
    synchronous_machine at the air-gap flux ``psi`` (per unit), as the
    machine computes it: r = psi_I / V joins the points of
    ``open_circuit_curve`` by a monotone cubic, is 0 below the first point,
    and beyond the last psi_I is the straight line with its slope there."""
    curve = saturation["open_circuit_curve"]
    voltage = [float(p[1]) for p in curve]
    excess = [float(p[0]) - float(p[1]) for p in curve]
    if psi <= 1e-12 or psi <= voltage[0]:
        return 1.0
    r, slope = _saturation_cubic(voltage, excess)
    n = len(voltage)
    if psi >= voltage[-1]:
        v, rv, dv = voltage[-1], r[-1], slope[-1]
        return 1.0 / (1.0 + (rv * v + (rv + v * dv) * (psi - v)) / psi)
    k = next(k for k in range(1, n) if psi <= voltage[k])
    h = voltage[k] - voltage[k - 1]
    t = (psi - voltage[k - 1]) / h
    value = ((2 * t ** 3 - 3 * t ** 2 + 1) * r[k - 1] + (t ** 3 - 2 * t ** 2 + t) * h * slope[k - 1]
             + (-2 * t ** 3 + 3 * t ** 2) * r[k] + (t ** 3 - t ** 2) * h * slope[k])
    return 1.0 / (1.0 + value)


def saturation_curve(*, asat: float | None = None, bsat: float | None = None, psi_t1: float | None = None,
                     s10: float | None = None, s12: float | None = None,
                     voltages: Iterable[float] | None = None) -> list[list[float]]:
    """The points ``[field current, voltage]`` of an open-circuit curve
    (the field ``open_circuit_curve`` of ``saturation``, format 0.20) for a
    saturation given in one of two forms, with psi_I = field current - V:

    - ``asat``, ``bsat``, ``psi_t1``: psi_I = Asat exp(Bsat (V - psi_T1))
      above psi_T1 and 0 below (Kundur, section 3.8; the book is not
      checked). The form jumps from 0 to Asat at psi_T1; the points start on
      the air-gap line at psi_T1 and take the exponential at the voltages
      after it, so the curve that joins them rises from 0 to the
      exponential within the first interval and is the exponential at every
      later point.
    - ``s10``, ``s12``: the saturation factors S(1.0) and S(1.2), with
      psi_I = B (V - A)^2 above A and 0 below (the quadratic form that
      fits both; IEEE Std 1110-2002, the standard is not checked). It
      requires s12 > 1.2 s10 > 0, which gives 0 < A < 1.

    ``voltages``: those of the points after the first (increasing, above the
    first). Default: the multiples of 0.05 above the first point up to 1.5.

    The points must keep psi_I / V from decreasing (E284: Ks would increase
    with the flux), or a ``ValueError`` says where it decreases. The
    exponential form has a decreasing psi_I / V below V = 1 / Bsat: with a
    small Bsat (below 1 / psi_T1) its points near psi_T1 are such points.
    """
    if asat is not None or bsat is not None or psi_t1 is not None:
        if s10 is not None or s12 is not None:
            raise ValueError("give asat, bsat and psi_t1, or s10 and s12, not both")
        if asat is None or bsat is None or psi_t1 is None:
            raise ValueError("give asat, bsat and psi_t1 together")
        _positive(asat=asat, bsat=bsat, psi_t1=psi_t1)
        start = float(psi_t1)

        def excess(v: float) -> float:
            return asat * math.exp(bsat * (v - psi_t1))
    elif s10 is not None and s12 is not None:
        _positive(s10=s10, s12=s12)
        k = math.sqrt(1.2 * s12 / s10)
        if not k > 1.2:
            raise ValueError("the saturation must grow faster than the voltage: s12 > 1.2 s10")
        start = (1.2 - k) / (1.0 - k)
        b = s10 / (1.0 - start) ** 2

        def excess(v: float) -> float:
            return b * (v - start) ** 2
    else:
        raise ValueError("give asat, bsat and psi_t1, or s10 and s12")
    if voltages is None:
        points = [round(0.05 * k, 10) for k in range(1, 31) if 0.05 * k > start + 1e-9]
    else:
        points = [float(v) for v in voltages]
    if not points or any(b <= a for a, b in zip([start] + points, points)):
        raise ValueError(f"voltages must increase from above the first point {start}")
    curve = [[start, start]] + [[v + excess(v), v] for v in points]
    # psi_I / V must not decrease from a point to the next (E284; the
    # tolerance of the validation, 1e-12 relative).
    ratios = [(curve[0][1], 0.0)] + [(v, (i - v) / v) for i, v in curve[1:]]
    for (a, ra), (b, rb) in zip(ratios, ratios[1:]):
        if rb < ra * (1.0 - 1e-12):
            raise ValueError(f"psi_I / V decreases from {ra:.6g} at V = {a:.6g} to {rb:.6g} at V = {b:.6g}: "
                             "the machine would reject the curve (E284). Give points where psi_I / V grows "
                             "(above V = 1 / bsat for the exponential form) or a larger bsat")
    return curve


# In a model -----------------------------------------------------------------------


def add_controls(model: MutableMapping[str, Any], machine: str, *groups: Iterable[Mapping[str, Any]]) -> None:
    """Adds the blocks of a governor, an excitation system and a stabilizer of
    the machine to the controls of ``model``, in place, and connects the
    machine to ``<machine>_tm`` and ``<machine>_efd`` where they are among them.

    A block that several groups share (the measured speed) is added once. A
    block of the model with one of the names but another content, a machine
    that already has the signal, and a stabilizer whose output no excitation
    system reads are errors. A format version before 0.8 is raised to it.
    """
    component = next((c for c in model["components"]
                      if c["name"] == machine and c["type"] == "synchronous_machine"), None)
    if component is None:
        raise ValueError(f"the model has no synchronous_machine {machine!r}")
    known = {c["name"]: c for c in model.get("controls", [])}
    new: list[Block] = []
    for block in (dict(b) for group in groups for b in group):
        name = block["name"]
        if name not in known:
            known[name] = block
            new.append(block)
        elif known[name] != block:
            raise ValueError(f"two control blocks with the name {name!r}")
    names = {b["name"] for b in new}
    fields = {"mechanical_torque_signal": f"{machine}_tm", "field_voltage_signal": f"{machine}_efd"}
    for field, output in fields.items():
        if output in names and component.get(field) is not None:
            raise ValueError(f"{machine!r} already has a {field}: {component[field]!r}")
    if f"{machine}_vs" in names:
        error = known.get(f"{machine}_vi")
        if error is None or f"{machine}_vs" not in error["inputs"]:
            raise ValueError(f"no excitation system of {machine!r} reads its stabilizer: give it stabilizer=True")
    for field, output in fields.items():
        if output in names:
            component[field] = output
    model["controls"] = list(model.get("controls", [])) + new
    if tuple(int(x) for x in str(model["version"]).split(".")) < _VERSION:
        model["version"] = ".".join(str(x) for x in _VERSION)
