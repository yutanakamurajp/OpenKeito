"""Conversion of a pandapower network and its power flow into an OpenKeito model.

The model starts from the steady state of the power flow: the converter
chooses the values of the components so that the phasor solution of the EMT
model is the power-flow solution, and the model asks for
``"initialization": "steady_state"`` (docs/numerical-method.md).

- External grids and generators: a three-phase source behind an impedance
  Z, with the internal voltage E = V + Z I, I = conj(S / 3V) (V, S from the
  power flow).
- Loads and shunts: constant impedances that take the power-flow P and Q at
  the power-flow voltage.
- Static generators and storage: balanced current injections I = conj(S / 3V).
- Lines: nominal pi lines (lines without capacitance: coupled RL); the shunt
  conductance g_us_per_km is a resistance to ground at each end.
- Two-winding transformers: banks of single-phase units; the tap changes the
  rated voltage of its side where pandapower's power flow applies it
  (tap_changer_type "Ratio" or "Symmetrical" with tap_side "hv" or "lv");
  the phase shift sets the clock number.
- Three-winding transformers (``trafo3w``): per phase one single-phase
  ``transformer`` of three windings (the format version 0.22), whose pairs
  of windings carry the short-circuit voltages of the table; the winding
  of the loss side comes first, and its magnetizing branch sits behind half
  the leakage of that winding (at the star point: all of it), where
  pandapower's power flow puts it. The tap changer changes the rated voltage
  of its winding (``tap_at_star_point``: and the leakage of the winding as
  pandapower's equivalent two-winding transformer does); the clocks are
  built from the connections of the vector group (30 degrees steps), and the
  star point of an ungrounded wye is the node ``trafo3w<k>_<side>_n``.
- Bus-bus switches: closed ones join the buses (or, with z_ohm > 0, become an
  impedance as in pandapower); open line and transformer switches leave the
  end of the branch on a node of its own, as does an out-of-service bus at
  one end of a line. A branch without a closed end is left out, as is a
  transformer at an out-of-service bus (pandapower takes it out).

The bus of pandapower index k becomes the bus ``b<k>`` (buses joined by a
closed switch take the smallest index), the element of row k of table t the
component ``<t><k>``. ``Conversion.mapping`` lists both.

Example::

    import openkeito, pandapower.networks as pn
    from openkeito.pandapower import from_pandapower
    conv = from_pandapower(pn.case39(), end_time_s=0.2)
    result = openkeito.run(conv.model)
    conv.compare(result)["max_abs_dv_pu"]
"""

from __future__ import annotations

import cmath
import math
import re
from collections import defaultdict
from typing import Any

from .convert import (
    Conversion,
    ConversionError,
    TimeSlice,
    TimeSliceRun,
    check_generators,
    check_inverter_model,
    consumption_components,
    fault,
    finite,
    get,
    grid_following_converter,
    machine_rating,
    model_document,
    phasors,
    run_slices,
    schedule_slices,
    source_component,
    split_machine_parameters,
    summarize,
    synchronous_machine,
)

__all__ = [
    "UNSUPPORTED_TABLES", "TABLE_QUANTITIES", "Conversion", "ConversionError", "TimeSlice", "TimeSliceRun",
    "apply_schedule", "branch_powers", "check_schedule", "fault", "from_pandapower", "run_time_slices",
    "schedule_from_opf", "time_slices", "transition", "run_transitions",
]

#: Tables whose in-service elements the converter cannot represent yet.
UNSUPPORTED_TABLES = [
    "impedance", "ward", "xward", "dcline", "svc", "tcsc", "ssc", "vsc", "vsc_stacked", "vsc_bipolar",
    "bus_dc", "line_dc", "source_dc", "load_dc",
    "asymmetric_load", "asymmetric_sgen", "motor",
]

#: Vector groups of three_phase_transformer, without the N of the star points.
_VECTOR_GROUPS = {"Yy0", "Yy6", "Yd1", "Yd5", "Yd7", "Yd11", "Dy1", "Dy5", "Dy7", "Dy11", "Dd0", "Dd6"}


def _in_service(row: Any) -> bool:
    return bool(row["in_service"]) if "in_service" in row.index else True


def _flag(value: Any) -> bool:
    """A cell of a boolean column that may hold None, NaN or pandas.NA."""
    try:
        return bool(value) and finite(value)
    except (TypeError, ValueError):
        return False


def _vector_group(letters: Any, shift_degree: float) -> tuple[str | None, str | None]:
    """(vector group, problem) from pandapower's letters (such as "Dyn",
    optional) and phase shift (the low-voltage side lags by shift_degree =
    clock * 30 degrees)."""
    clock_f = (shift_degree / 30.0) % 12.0
    clock = int(round(clock_f)) % 12
    if abs(clock_f - round(clock_f)) > 1e-9:
        return None, (f"phase shift {shift_degree} degrees is not a multiple of 30 "
                      "(phase-shifting transformers are not supported yet)")
    if isinstance(letters, str) and letters:
        hv = "YN" if letters.startswith("YN") else letters[:1]
        lv = letters[len(hv):]
        if lv in ("y", "yn", "d") and f"{hv[0]}{lv[0]}{clock}" in _VECTOR_GROUPS:
            return f"{hv}{lv}{clock}", None
    # Without letters (or with ones we cannot build): grounded stars for an
    # even clock, a delta on the high-voltage side otherwise, so that the
    # low-voltage network keeps a grounded star point.
    return (f"YNyn{clock}" if clock % 2 == 0 else f"Dyn{clock}"), None


def _taps(row: Any, sides: tuple[str, ...] = ("hv", "lv")) -> tuple[dict[str, float], float, str | None, bool]:
    """What the tap changers of a transformer (tap_* and tap2_*) do in the
    power flow of pandapower 3: (factors on the rated voltages of the
    ``sides`` ("hv" and "lv"; a three-winding transformer also has "mv"),
    added phase shift in degrees (the side that is not "hv" lags more
    behind with it), problem, ignored).

    pandapower applies a tap only with tap_changer_type "Ratio",
    "Symmetrical" or "Ideal" and a tap_side of the ``sides``; `ignored` says
    that a tap away from its neutral position was left out for that reason."""
    factor = {side: 1.0 for side in sides}
    shift = 0.0
    ignored = False
    if "tap_dependency_table" in row.index and _flag(row["tap_dependency_table"]):
        return factor, shift, "tap_dependency_table (tap changer characteristics) is not supported yet", ignored
    for t in ("", "2"):
        if f"tap{t}_pos" not in row.index:
            continue
        steps = get(row, f"tap{t}_pos", math.nan) - get(row, f"tap{t}_neutral", math.nan)
        percent, degree = get(row, f"tap{t}_step_percent", 0.0), get(row, f"tap{t}_step_degree", 0.0)
        if not finite(steps) or steps == 0 or (percent == 0 and degree == 0):
            continue
        kind = row[f"tap{t}_changer_type"] if f"tap{t}_changer_type" in row.index else None
        side = row[f"tap{t}_side"] if f"tap{t}_side" in row.index else None
        if kind not in ("Ratio", "Symmetrical", "Ideal") or side not in sides:
            ignored = True
            continue
        direction = 1.0 if side == "hv" else -1.0
        if kind == "Ideal":
            # A phase shifter: by tap_step_degree, or by the angle that
            # tap_step_percent gives.
            shift += direction * (steps * degree if degree != 0
                                  else 2 * math.degrees(math.asin(steps * percent / 200)))
        else:
            # The added voltage du at the angle tap_step_degree.
            du = steps * percent / 100
            re, im = 1 + du * math.cos(math.radians(degree)), du * math.sin(math.radians(degree))
            factor[side] *= math.hypot(re, im)
            shift += math.degrees(math.atan(direction * im / re))
    return factor, shift, None, ignored

#: The sides of a three-winding transformer; the pairs of windings and the
#: short-circuit voltage of each in the table.
_SIDES = ("hv", "mv", "lv")
_ABC = "abc"
_PAIR_COLUMN = {("hv", "mv"): "hv", ("mv", "lv"): "mv", ("hv", "lv"): "lv"}


def _letters3(letters: Any) -> list[tuple[bool, bool]] | None:
    """(delta, grounded star point) of the three sides from the vector group
    of a trafo3w ("YNyn0d5", "YN0yn0yn0", "Dyyn": the letters of each side,
    optionally followed by its clock number, which the phase shifts decide),
    or None when it does not say them."""
    if not isinstance(letters, str):
        return None
    text = letters.strip()
    tokens = re.findall(r"([YyDd][Nn]?)(\d*)", text)
    if len(tokens) != 3 or "".join(a + b for a, b in tokens) != text:
        return None
    out = []
    for letter, _ in tokens:
        delta = letter[0] in "Dd"
        if delta and len(letter) > 1:
            return None
        out.append((delta, len(letter) > 1))
    return out


def _winding_of_phase(delta: bool, lag_degree: float, hv_offset: float) -> tuple[int, int, int] | None:
    """How the winding of the unit of phase p of a side that lags the high
    voltage side by ``lag_degree`` joins the lines: (m, reversed, d), the
    winding between line p + m and, for a delta, line p + m + d (a wye:
    that and the star point), with the ends swapped when ``reversed``. The
    voltage across it has the angle of the winding of the high voltage side
    (``hv_offset`` from its line voltage), as the single-phase windings
    of one unit need; None when no connection does. Positive and negative
    sequence then both shift as the standard connections do."""
    for d in ((1, -1) if delta else (0,)):
        for m in range(3):
            for reversed_ in (0, 1):
                angle = -lag_degree - 120.0 * m + 180.0 * reversed_ + (30.0 * d if delta else 0.0)
                if abs((angle - hv_offset + 180.0) % 360.0 - 180.0) < 1e-6:
                    return m, reversed_, d
    return None


def _connections(types: list[tuple[bool, bool]], lag: dict[str, float]) -> list[tuple[int, int, int]] | None:
    """The connection of every side (``_winding_of_phase``) for its type
    (delta, grounded), or None when one side cannot be built."""
    hv_offset = 30.0 if types[0][0] else 0.0
    out: list[tuple[int, int, int]] = [(0, 0, 1 if types[0][0] else 0)]
    for k, side in enumerate(_SIDES[1:], start=1):
        found = _winding_of_phase(types[k][0], lag[side], hv_offset)
        if found is None:
            return None
        out.append(found)
    return out


def _trafo3w(idx: Any, row: Any, names: list[str], closed: list[bool], out: list[bool], f_hz: float,
             losses: str, trafo_model: str, angles: bool) -> tuple[list[dict[str, Any]], dict[str, Any], list[str], list[str]]:
    """The three single-phase transformers of a trafo3w: (components, what
    the mapping says of them, assumptions, problems). ``closed`` says which
    sides are joined to their bus, ``out`` which branches pandapower's power
    flow takes out (at an out-of-service bus, or with an open switch when it
    neglects them); at an open switch the branch stays and keeps its
    magnetizing branch.

    The star equivalent that pandapower builds (a two-winding transformer
    per side to an auxiliary bus at the high rated voltage, with the
    short-circuit voltages of the pairs turned into the branches of a star)
    is what the pairs of windings give back: the leakage between the
    windings of a pair of the table is the one of the table. A tap changer
    changes the rated voltage of its winding, and at the star point also
    the leakage of that branch, in proportion to the square of the change
    (the rated voltage of the star side stays, that of the terminal does
    not). The magnetizing branch of the loss side is behind half the leakage
    of its winding."""
    label = f"trafo3w/{idx}"
    problems: list[str] = []
    assumed: list[str] = []
    sn = {s: get(row, f"sn_{s}_mva", math.nan) for s in _SIDES}
    vn = {s: get(row, f"vn_{s}_kv", math.nan) for s in _SIDES}
    vk = {s: get(row, f"vk_{s}_percent", math.nan) for s in _SIDES}
    vkr = {s: get(row, f"vkr_{s}_percent", math.nan) for s in _SIDES}
    for what, values in (("sn_*_mva", sn), ("vn_*_kv", vn), ("vk_*_percent", vk)):
        if not all(finite(v) and v > 0 for v in values.values()):
            problems.append(f"{label}: {what} must be > 0 on every side")
    if not all(finite(v) and v >= 0 for v in vkr.values()):
        problems.append(f"{label}: vkr_*_percent must be >= 0 on every side")
    for s in _SIDES:
        if finite(vk[s]) and finite(vkr[s]) and vkr[s] >= vk[s]:
            problems.append(f"{label}: vkr_{s}_percent must be less than vk_{s}_percent")
    if problems:
        return [], {}, assumed, problems

    factor, tap_shift, problem, ignored = _taps(row, _SIDES)
    if problem:
        return [], {}, assumed, [f"{label}: {problem}"]
    if ignored:
        assumed.append("tap position left out as in pandapower's power flow, which applies a tap only with "
                       "tap_changer_type Ratio, Symmetrical or Ideal and tap_side hv, mv or lv")
    tap_side = row["tap_side"] if "tap_side" in row.index else None
    star_tap = "tap_at_star_point" in row.index and _flag(row["tap_at_star_point"])
    if star_tap and tap_shift != 0 and "tap_changer_type" in row.index and row["tap_changer_type"] == "Ideal":
        return [], {}, assumed, [f"{label}: tap_at_star_point with a tap_changer_type 'Ideal' away from its "
                                 "neutral position is not supported yet"]
    # The lag of each side behind the high-voltage side: the shift of the
    # table, and that of the tap changer for the sides behind its winding.
    lag = {"hv": 0.0, "mv": get(row, "shift_mv_degree", 0.0), "lv": get(row, "shift_lv_degree", 0.0)}
    if tap_side == "hv":
        lag["mv"] += tap_shift
        lag["lv"] += tap_shift
    elif tap_side in ("mv", "lv"):
        lag[tap_side] += tap_shift
    for s in ("mv", "lv"):
        clock = lag[s] / 30.0
        if abs(clock - round(clock)) > 1e-9:
            problems.append(f"{label}: phase shift {lag[s]:g} degrees of the {s} side is not a multiple of 30 "
                            "(phase-shifting transformers are not supported yet)")
    if problems:
        return [], {}, assumed, problems
    if any(lag[s] != 0 for s in _SIDES) and not angles:
        return [], {}, assumed, [f"{label}: the power flow ran with calculate_voltage_angles=False, without the "
                                 f"phase shift of {max(lag.values(), key=abs):g} degrees; run it with "
                                 "calculate_voltage_angles=True"]

    # Where the magnetizing branch is: pandapower puts it behind half the
    # leakage of the loss side (the column loss_side of the row, else the
    # option of the power flow) and, with the option "star", at the star point.
    column = row["loss_side"] if "loss_side" in row.index else losses
    branch_side = column if isinstance(column, str) and column in _SIDES else None
    if branch_side and losses == "star":
        return [], {}, assumed, [f"{label}: the loss_side {branch_side!r} of the row and the option "
                                 "trafo3w_losses='star' both put the magnetizing branch in the power flow; "
                                 "keep one of them"]
    place = branch_side or ("star" if losses == "star" else None)
    i0 = get(row, "i0_percent", 0.0)
    pfe = get(row, "pfe_kw", 0.0)
    sn_loss = sn[place] if place in _SIDES else sn["hv"]
    if i0 < 0:
        assumed.append("negative i0_percent taken by its magnitude, as pandapower does")
    excited = abs(i0) > 0 or pfe > 0
    if excited and place is None:
        assumed.append("the loss side of the row is none of hv, mv, lv and the options are not 'star': no "
                       "magnetizing branch, as in pandapower's power flow")
        excited = False
    if excited and trafo_model != "t":
        return [], {}, assumed, [f"{label}: the power flow ran with trafo_model={trafo_model!r}; the model has "
                                 "the magnetizing branch of trafo_model='t' (the default)"]
    if excited and place in _SIDES and out[_SIDES.index(place)]:
        # The branch of the loss side is out in pandapower's power flow, and
        # its magnetizing branch with it.
        assumed.append("magnetizing branch of a loss side that is out (out-of-service bus, or an open switch "
                       "with neglect_open_switch_branches) left out with its branch, as pandapower does")
        excited = False

    # The star equivalent in per cent of the rating of the loss side (the
    # first winding), and the pairs the model is given.
    to_sc = {pair: sn_loss / min(sn[pair[0]], sn[pair[1]]) for pair in _PAIR_COLUMN}
    z_pair: dict[tuple[str, str], complex] = {}
    for pair, col in _PAIR_COLUMN.items():
        z_pair[pair] = complex(vkr[col], math.sqrt(vk[col] ** 2 - vkr[col] ** 2)) * to_sc[pair]
    star = {
        "hv": (z_pair["hv", "mv"] + z_pair["hv", "lv"] - z_pair["mv", "lv"]) / 2,
        "mv": (z_pair["hv", "mv"] + z_pair["mv", "lv"] - z_pair["hv", "lv"]) / 2,
        "lv": (z_pair["hv", "lv"] + z_pair["mv", "lv"] - z_pair["hv", "mv"]) / 2,
    }
    moved = star_tap and any(abs(f - 1.0) > 0 for f in factor.values())
    if moved:
        # tap_at_star_point: the rated voltage of the star side of the
        # branch stays and that of the winding is the changed one, so the
        # leakage in per cent of the changed winding is the table's over f^2.
        star = {s: star[s] / factor[s] ** 2 for s in _SIDES}
        z_pair = {pair: star[pair[0]] + star[pair[1]] for pair in _PAIR_COLUMN}
    first = place if place in _SIDES else "hv"
    order = [first] + [s for s in _SIDES if s != first]
    pairs = [(i, j) for i in range(3) for j in range(i + 1, 3)]
    key = {(i, j): tuple(sorted((order[i], order[j]), key=_SIDES.index)) for i, j in pairs}
    x = {(i, j): z_pair[key[i, j]].imag for i, j in pairs}
    a, d, b = x[0, 1], x[0, 2], (x[0, 1] + x[0, 2] - x[1, 2]) / 2
    det = a * d - b * b
    if not (a > 0 and d > 0 and x[1, 2] > 0 and det > 1e-9 * a * d):
        return [], {}, assumed, [
            f"{label}: the short-circuit voltages of the three pairs of windings are not those of a passive "
            f"transformer: their reactances (per cent of {sn_loss:g} MVA) {x[0, 1]:.4g}, {x[0, 2]:.4g} and "
            f"{x[1, 2]:.4g} do not make a positive definite matrix (the square roots of the three must satisfy "
            "the strict triangle inequality)"]
    c_max = det / x[1, 2]

    short_circuit = []
    for (i, j) in pairs:
        pair = key[i, j]
        base = min(sn[pair[0]], sn[pair[1]])
        if moved:
            z = z_pair[pair] / to_sc[pair]
            k_percent, r_percent = abs(z), z.real
        else:
            k_percent, r_percent = vk[_PAIR_COLUMN[pair]], vkr[_PAIR_COLUMN[pair]]
        if r_percent < 0:
            problems.append(f"{label}: the resistance of the pair {pair[0]}-{pair[1]} is negative after the "
                            "tap at the star point")
        short_circuit.append({"windings": [i, j], "impedance_percent": k_percent, "resistance_percent": r_percent,
                              "base_power_mva": base / 3.0})
    if problems:
        return [], {}, assumed, problems

    # The no-load current is not less than the loss in the model, in the
    # figures of the unit of one phase (the rounding must not decide).
    scale = factor[place] ** 2 if moved and place in _SIDES else 1.0
    unit_loss_kw, unit_rated_mva = pfe * scale / 3.0, sn_loss / 3.0
    no_load_current = max(abs(i0) * scale, 100 * unit_loss_kw / (1000 * unit_rated_mva))
    leak = star[place] / 2 if place in _SIDES else (star["hv"] if place == "star" else 0j)
    magnetizing: dict[str, Any] = {}
    if excited:
        r_leak, x_leak = leak.real, leak.imag
        if abs(r_leak) < 1e-12 * max(abs(leak), 1.0):
            r_leak = 0.0
        if abs(x_leak) < 1e-12 * max(abs(leak), 1.0):
            x_leak = 0.0
        if r_leak < 0 or x_leak < 0 or x_leak >= c_max * (1 - 1e-9):
            where = "the star point" if place == "star" else f"half the leakage of the {place} winding"
            reason = ("is not positive" if r_leak < 0 or x_leak < 0 else
                      f"is not less than {c_max:.4g} per cent, the reactance of the first winding with the others "
                      "short-circuited")
            return [], {}, assumed, [
                f"{label}: the magnetizing branch (trafo3w_losses {place!r}) would sit behind {where}, "
                f"{r_leak:.4g} + j{x_leak:.4g} per cent of {sn_loss:g} MVA, which {reason}; the star equivalent "
                "of the table has a branch the magnetizing branch cannot be placed behind"]
        if r_leak > 0 or x_leak > 0:
            magnetizing = {"resistance_percent": r_leak, "reactance_percent": x_leak}

    # The connections: the letters of the vector group when they can be
    # built with the phase shifts, else grounded stars where the clock is
    # even and a delta where it is odd.
    types = _letters3(row["vector_group"] if "vector_group" in row.index else None)
    conn = _connections(types, lag) if types else None
    if conn is None:
        clocks = [round(lag[s] / 30.0) % 12 for s in _SIDES]
        odd = [c % 2 == 1 for c in clocks]
        if odd[1] and odd[2]:
            types = [(True, False), (False, True), (False, True)]
        else:
            types = [(False, True)] + [(o, not o) for o in odd[1:]]
        conn = _connections(types, lag)
        assumed.append("no usable vector group; assumed YNynyn (even clocks), Dynyn (both odd) or YNynd/YNdyn "
                       "(one odd, a delta where the clock is odd)")
    assert conn is not None and types is not None

    # An open side carries no current whatever its connection: a delta or a
    # star without a grounded star point there would float (E141), so it is
    # made a grounded star of the same rated voltage, whose winding does not
    # have the current of a circulating zero-sequence flux either.
    refloat = [not closed[k] and not (not types[k][0] and types[k][1]) for k in range(3)]
    if any(refloat):
        assumed.append("open side that is a delta or a star without a grounded star point: made a grounded star "
                       "without current, as pandapower takes the branch out (its zero-sequence path is not kept)")
    neutrals = {s: f"trafo3w{idx}_{s}_n" for k, s in enumerate(_SIDES)
                if not types[k][0] and not types[k][1] and closed[k]}
    components = []
    for p in range(3):
        windings = []
        for w, side in enumerate(order):
            k = _SIDES.index(side)
            m, reversed_, d_step = (0, 0, 0) if refloat[k] else conn[k]
            line = f"{names[k]}.{_ABC[(p + m) % 3]}"
            if types[k][0] and not refloat[k]:
                ends_ = [line, f"{names[k]}.{_ABC[(p + m + d_step) % 3]}"]
            else:
                ends_ = [line, neutrals.get(side, "gnd")]
            windings.append(ends_[::-1] if reversed_ else ends_)
        unit = {
            "type": "transformer", "name": f"trafo3w{idx}_{_ABC[p]}", "windings": windings,
            "rated_voltage_kv": [vn[s] * factor[s] / (1.0 if types[_SIDES.index(s)][0] else math.sqrt(3))
                                 for s in order],
            "rated_power_mva": unit_rated_mva, "rated_frequency_hz": f_hz,
            "short_circuit": short_circuit,
        }
        if excited:
            unit["no_load_current_percent"] = no_load_current
            unit["no_load_loss_kw"] = unit_loss_kw
            if magnetizing:
                unit["magnetizing_leakage"] = magnetizing
        components.append(unit)
    info = {
        "winding_sides": order,
        "open_sides": [s for k, s in enumerate(_SIDES) if not closed[k]],
        "neutral_nodes": list(neutrals.values()),
    }
    return components, info, assumed, []


def from_pandapower(
    net: Any,
    *,
    time_step_s: float = 5e-5,
    end_time_s: float = 0.1,
    method: str = "2s-dirk",
    outputs: list[dict[str, Any]] | str = "buses",
    output_interval_steps: int = 1,
    run_power_flow: bool = True,
    power_flow_options: dict[str, Any] | None = None,
    generator_x_pu: float = 0.2,
    generator_r_pu: float = 0.005,
    ext_grid_sc_mva: float = 10000.0,
    ext_grid_rx: float = 0.1,
    generators: str = "source",
    machine_parameters: dict[str, Any] | None = None,
    name: str | None = None,
    inverter_model: str = "current_source",
    converter_parameters: dict[str, Any] | None = None,
) -> Conversion:
    """Converts ``net`` and its AC power flow into an OpenKeito model.

    run_power_flow: run ``pandapower.runpp`` first (default), which
    replaces ``net.res_*``. With False, ``net.res_*`` must hold a converged
    power flow, which is then left as it is.
    power_flow_options: keyword arguments of ``pandapower.runpp``, such as
    {"init": "results", "tolerance_mva": 1e-10}. The model needs the power
    flow's defaults calculate_voltage_angles=True and trafo_model="t".
    outputs: model outputs; "buses" records every bus voltage, "all" also the
    currents of lines and transformers; or a list of model outputs.
    generator_x_pu, generator_r_pu: internal impedance of generators without
    ``xdss_pu``, per unit of their rating (net.sn_mva when unknown).
    ext_grid_sc_mva, ext_grid_rx: short-circuit power and R/X of external
    grids without ``s_sc_max_mva``.
    generators: what the rows of ``net.gen`` become: "source" (default), a
    three-phase source behind the subtransient impedance, or "machine", a
    synchronous_machine with its rotor windings and inertia, which starts
    from the power flow with a constant field voltage and torque. External
    grids stay sources: they stand for a network, not for one machine.
    machine_parameters: parameters of the machines (fields of
    synchronous_machine, such as {"inertia_h_s": 6.0}); an entry
    {"gen/<index>": {...}} holds those of one generator. What neither they
    nor the network give (``sn_mva``, ``xdss_pu``, ``rdss_ohm``) is taken
    from ``openkeito.convert.TYPICAL_MACHINE`` and named in the warnings; a
    generator without ``sn_mva`` gets the rating that its output (or
    ``max_p_mw``, unless that is more than ten times the output) loads to
    85 %.
    inverter_model: what static generators and storage become.
    "current_source" (default): a balanced current injection, which keeps
    its current whatever the voltage does. "converter": the averaged
    grid-following converter (``grid_following_converter``, with its
    phase-locked loop, current control and current limit), rated at
    ``sn_mva`` (when missing: its apparent power / 0.9, with a warning) and
    the rated voltage of its bus; the model then has format version 0.5.
    converter_parameters: more fields of every such converter, for example
    {"current_limit_pu": 1.2, "priority": "active"}.
    """
    import pandapower as pp

    check_generators(generators)
    machine_common, machine_own = split_machine_parameters(machine_parameters)
    if machine_own:
        known_gens = {f"gen/{idx}" for idx in net.gen.index}
        unknown_gens = sorted(set(machine_own) - known_gens)
        if unknown_gens:
            raise ValueError(f"machine_parameters names no generator in the network: {', '.join(unknown_gens)}")
    check_inverter_model(inverter_model, converter_parameters)
    problems: list[str] = []
    for table in UNSUPPORTED_TABLES:
        frame = net[table] if table in net else None
        if frame is None or not len(frame):
            continue
        count = int(frame["in_service"].sum()) if "in_service" in frame else len(frame)
        if count:
            problems.append(f"{table}: {count} element(s) in service; this table is not supported yet")
    if problems:
        raise ConversionError(problems)

    if run_power_flow:
        try:
            pp.runpp(net, **(power_flow_options or {}))
        except pp.LoadflowNotConverged as e:
            raise ConversionError([f"the power flow did not converge ({e}); fix the network or pass "
                                   "power_flow_options"]) from e
    elif power_flow_options:
        raise ValueError("power_flow_options are for run_power_flow=True")
    if not getattr(net, "converged", True) or net.res_bus.empty:
        raise ConversionError(["the power flow did not converge; fix the network first"])
    # The options of the power flow that is in net.res_* (none: a network
    # loaded with its results).
    options = getattr(net, "_options", None) or {}

    f_hz = float(getattr(net, "f_hz", 50.0) or 50.0)
    w = 2 * math.pi * f_hz
    sn_system = float(getattr(net, "sn_mva", 1.0) or 1.0)
    # What was assumed, per kind: kind -> elements.
    assumed: dict[str, list[str]] = defaultdict(list)
    assumed_ratings: dict[str, dict[str, Any]] = {}

    # Closed bus-bus switches without impedance join their buses.
    parent = {int(b): int(b) for b in net.bus.index}

    def root(b: int) -> int:
        while parent[b] != b:
            parent[b] = parent[parent[b]]
            b = parent[b]
        return b

    switch_branches = []
    open_ends: dict[tuple[str, int, int], str] = {}
    for idx, sw in net.switch.iterrows():
        closed = bool(sw["closed"])
        if sw["et"] == "b":
            if not closed:
                continue
            if get(sw, "z_ohm", 0.0) > 0.0:
                switch_branches.append((idx, sw))
            else:
                a, b = root(int(sw["bus"])), root(int(sw["element"]))
                parent[max(a, b)] = min(a, b)
        elif not closed and sw["et"] in ("l", "t", "t3"):
            open_ends[(str(sw["et"]), int(sw["element"]), int(sw["bus"]))] = f"sw{idx}"

    res_bus = net.res_bus
    live = sorted(
        int(b) for b in net.bus.index
        if bool(net.bus.at[b, "in_service"]) and finite(res_bus.at[b, "vm_pu"])
    )
    live_set = set(live)
    bus_name = {b: f"b{root(b)}" for b in live}
    vn = {int(b): float(net.bus.at[b, "vn_kv"]) for b in net.bus.index}
    pf = {b: (float(res_bus.at[b, "vm_pu"]), float(res_bus.at[b, "va_degree"]), vn[b]) for b in live}

    def v_phase(b: int) -> complex:
        """Phase-to-neutral voltage phasor of a bus (rms, V)."""
        vm, va, kv = pf[b]
        return cmath.rect(vm * kv * 1e3 / math.sqrt(3), math.radians(va))

    components: list[dict[str, Any]] = []
    elements: list[dict[str, Any]] = []

    def add(table: str, idx: Any, row: Any, component: dict[str, Any] | list[dict[str, Any]],
            buses: list[int]) -> None:
        comps = component if isinstance(component, list) else [component]
        components.extend(comps)
        label = row["name"] if "name" in row.index else None
        entry: dict[str, Any] = {
            "element": f"{table}/{idx}",
            "name": label if isinstance(label, str) else "",
            "component": comps[0]["name"],
            "type": comps[0]["type"],
            "buses": [bus_name[b] for b in buses if b in bus_name],
        }
        if len(comps) > 1:
            entry["components"] = [c["name"] for c in comps]
        elements.append(entry)

    def source(table: str, idx: Any, row: Any, bus: int, s_mva: complex, z_ohm: complex) -> None:
        add(table, idx, row, source_component(
            f"{table}{idx}", bus_name[bus], v_phase(bus), s_mva, z_ohm, f_hz), [bus])

    def machine(table: str, idx: Any, row: Any, bus: int, s_mva: complex) -> None:
        """A generator as a synchronous machine at the power flow of its bus."""
        own = machine_own.get(f"{table}/{idx}", {})
        chosen = {**machine_common, **own}
        sn, assumed_rating = machine_rating(chosen.pop("rated_power_mva", get(row, "sn_mva", math.nan)), s_mva,
                                            get(row, "max_p_mw", math.nan))
        if assumed_rating:
            assumed["no rating; assumed that the output of the power flow (or max_p_mw) is 85 % of "
                    "it"].append(f"{table}/{idx} ({sn:.4g} MVA)")
            assumed_ratings[f"{table}/{idx}"] = {"component": f"{table}{idx}", "xd_from_ohm": False}
        z_base = vn[bus] ** 2 / sn
        data = {}
        xdss = get(row, "xdss_pu", math.nan)
        if finite(xdss) and xdss > 0:
            data["xd_subtransient_pu"] = data["xq_subtransient_pu"] = xdss
        rdss = get(row, "rdss_ohm", math.nan)
        if finite(rdss) and rdss >= 0:
            data["ra_pu"] = rdss / z_base
        component, notes = synchronous_machine(
            f"{table}{idx}", bus_name[bus], frequency_hz=f_hz, rated_power_mva=sn, rated_voltage_kv=vn[bus],
            s_mva=s_mva, voltage_pu=pf[bus][0], angle_deg=pf[bus][1], data=data, parameters=chosen)
        for note in notes:
            assumed[note].append(f"{table}/{idx}")
        add(table, idx, row, component, [bus])

    def injection(table: str, idx: Any, row: Any, bus: int, s_injected_mva: complex) -> None:
        if s_injected_mva == 0:
            return
        if inverter_model == "converter" and table in ("sgen", "storage"):
            sn = get(row, "sn_mva", float("nan"))
            v_ll = cmath.rect(pf[bus][0] * vn[bus], math.radians(pf[bus][1]))
            add(table, idx, row, grid_following_converter(
                f"{table}{idx}", bus_name[bus], s_injected_mva, v_ll, f_hz, sn if finite(sn) else None, vn[bus],
                converter_parameters, assumed, f"{table}/{idx}"), [bus])
            return
        i = (s_injected_mva * 1e6 / (3 * v_phase(bus))).conjugate()
        add(table, idx, row, {
            "type": "three_phase_current_source", "name": f"{table}{idx}", "bus": bus_name[bus],
            "current_rms_a": abs(i), "frequency_hz": f_hz, "angle_deg": math.degrees(cmath.phase(i)),
        }, [bus])

    def load(table: str, idx: Any, row: Any, bus: int, s_mva: complex) -> None:
        comps = consumption_components(
            f"{table}{idx}", bus_name[bus], pf[bus][0] * vn[bus], v_phase(bus), s_mva, f_hz,
            assumed, f"{table}/{idx}", "negative active power, represented as a current injection")
        if comps:
            add(table, idx, row, comps, [bus])

    # With neglect_open_switch_branches the power flow takes a branch with
    # an open switch out; otherwise it leaves the open end on a bus of its own.
    neglect_open = bool(options.get("neglect_open_switch_branches", False))

    def ends(et: str, idx: Any, buses: tuple[int, int]) -> tuple[list[str], list[bool]]:
        """(node names of the two ends, whether each is closed): an end is
        open at an open switch or at an out-of-service bus and then has a
        node of its own."""
        names, closed = [], []
        for b in buses:
            switch = open_ends.get((et, int(idx), b))
            closed.append(switch is None and b in live_set)
            names.append(bus_name[b] if closed[-1] else switch or f"{'line' if et == 'l' else 'trafo'}{idx}_open")
        if neglect_open and any((et, int(idx), b) in open_ends for b in buses):
            closed = [False, False]
        return names, closed

    # External grids and generators.
    for idx, row in net.ext_grid.iterrows():
        b = int(row["bus"])
        if not _in_service(row) or b not in live_set:
            continue
        r = net.res_ext_grid.loc[idx]
        sc, rx = get(row, "s_sc_max_mva", math.nan), get(row, "rx_max", math.nan)
        if not finite(sc) or sc <= 0:
            sc, rx = ext_grid_sc_mva, ext_grid_rx
            assumed[f"no short-circuit data; assumed {sc:g} MVA with R/X {rx:g}"].append(f"ext_grid/{idx}")
        elif not finite(rx):
            rx = ext_grid_rx
        x = (vn[b] * 1e3) ** 2 / (sc * 1e6) / math.sqrt(1 + rx * rx)
        source("ext_grid", idx, row, b, complex(r["p_mw"], r["q_mvar"]), complex(rx * x, x))
    for idx, row in net.gen.iterrows():
        b = int(row["bus"])
        if not _in_service(row) or b not in live_set:
            continue
        r = net.res_gen.loc[idx]
        if generators == "machine":
            machine("gen", idx, row, b, complex(r["p_mw"], r["q_mvar"]))
            continue
        sn = get(row, "sn_mva", math.nan)
        if not finite(sn) or sn <= 0:
            sn = sn_system
            assumed[f"no rating; assumed sn_mva = net.sn_mva = {sn:g}"].append(f"gen/{idx}")
        z_base = (vn[b] * 1e3) ** 2 / (sn * 1e6)
        xdss = get(row, "xdss_pu", math.nan)
        if finite(xdss) and xdss > 0:
            z = complex(get(row, "rdss_ohm", 0.0), xdss * z_base)
        else:
            z = complex(generator_r_pu, generator_x_pu) * z_base
            assumed[f"no subtransient reactance; assumed r = {generator_r_pu:g}, x = {generator_x_pu:g} pu "
                    "on the rating"].append(f"gen/{idx}")
        source("gen", idx, row, b, complex(r["p_mw"], r["q_mvar"]), z)

    # Loads, shunts, static generators and storage.
    for idx, row in net.load.iterrows():
        b = int(row["bus"])
        if _in_service(row) and b in live_set:
            r = net.res_load.loc[idx]
            load("load", idx, row, b, complex(r["p_mw"], r["q_mvar"]))
    for idx, row in net.shunt.iterrows():
        b = int(row["bus"])
        if _in_service(row) and b in live_set:
            r = net.res_shunt.loc[idx]
            load("shunt", idx, row, b, complex(r["p_mw"], r["q_mvar"]))
    for idx, row in net.sgen.iterrows():
        b = int(row["bus"])
        if _in_service(row) and b in live_set:
            r = net.res_sgen.loc[idx]
            injection("sgen", idx, row, b, complex(r["p_mw"], r["q_mvar"]))
    for idx, row in net.storage.iterrows():
        b = int(row["bus"])
        if _in_service(row) and b in live_set:
            r = net.res_storage.loc[idx]
            # p_mw > 0 charges (consumes); the injection is its negative.
            injection("storage", idx, row, b, -complex(r["p_mw"], r["q_mvar"]))

    # Lines: per-circuit values, then `parallel` circuits in parallel.
    for idx, row in net.line.iterrows():
        fb, tb = int(row["from_bus"]), int(row["to_bus"])
        names, closed = ends("l", idx, (fb, tb))
        if not _in_service(row) or not any(closed):
            continue
        if names[0] == names[1]:
            assumed["both ends on the same bus; left out"].append(f"line/{idx}")
            continue
        n = get(row, "parallel", 1.0)
        length = float(row["length_km"])
        r1, x1 = float(row["r_ohm_per_km"]), float(row["x_ohm_per_km"])
        c1 = get(row, "c_nf_per_km", 0.0) * 1e-9
        if x1 <= 0 or length <= 0:
            problems.append(f"line/{idx}: x_ohm_per_km and length_km must be > 0")
            continue
        g1 = get(row, "g_us_per_km", 0.0) * 1e-6
        if g1 < 0:
            problems.append(f"line/{idx}: g_us_per_km must be >= 0")
            continue
        r0, x0 = get(row, "r0_ohm_per_km", math.nan), get(row, "x0_ohm_per_km", math.nan)
        c0 = get(row, "c0_nf_per_km", math.nan) * 1e-9
        if not (finite(r0) and finite(x0) and x0 > 0):
            r0, x0, c0 = 3 * r1, 3 * x1, 0.6 * c1
            assumed["no zero-sequence data; assumed R0 = 3 R1, X0 = 3 X1, C0 = 0.6 C1"].append(f"line/{idx}")
        elif not (finite(c0) and c0 > 0):
            c0 = 0.6 * c1
        if c1 > 0:
            comp = {
                "type": "pi_line", "name": f"line{idx}", "buses": names, "length_km": length,
                "per_km": {"type": "sequence",
                           "r1_ohm_per_km": r1 / n, "l1_h_per_km": x1 / n / w, "c1_f_per_km": c1 * n,
                           "r0_ohm_per_km": r0 / n, "l0_h_per_km": x0 / n / w, "c0_f_per_km": c0 * n},
            }
        else:
            comp = {
                "type": "coupled_rl", "name": f"line{idx}", "buses": names,
                "impedance": {"type": "sequence",
                              "r1_ohm": r1 * length / n, "l1_h": x1 * length / n / w,
                              "r0_ohm": r0 * length / n, "l0_h": x0 * length / n / w},
            }
        line_comps = [comp]
        if g1 > 0:
            # Half the shunt conductance at each end, as the capacitance of
            # the pi line: a resistance to ground, written as the load that
            # takes G V^2 at the rated voltage.
            for k, b in enumerate((fb, tb)):
                line_comps.append({
                    "type": "three_phase_load", "name": f"line{idx}_g{k}", "bus": names[k],
                    "rated_voltage_kv": vn[b], "rated_frequency_hz": f_hz,
                    "active_power_mw": g1 * length * n / 2 * vn[b] ** 2, "reactive_power_mvar": 0.0,
                })
        add("line", idx, row, line_comps, [fb, tb])

    # Bus-bus switches with an impedance, as pandapower: |Z| = z_ohm with
    # R/X = switch_rx_ratio (2 by default).
    rx_switch = float((getattr(net, "_options", None) or {}).get("switch_rx_ratio", 2.0) or 2.0)
    for idx, sw in switch_branches:
        a, b = int(sw["bus"]), int(sw["element"])
        if a not in live_set or b not in live_set:
            continue
        x = float(sw["z_ohm"]) / math.sqrt(1 + rx_switch ** 2)
        add("switch", idx, sw, {
            "type": "coupled_rl", "name": f"switch{idx}", "buses": [bus_name[a], bus_name[b]],
            "impedance": {"type": "sequence", "r1_ohm": rx_switch * x, "l1_h": x / w,
                          "r0_ohm": rx_switch * x, "l0_h": x / w},
        }, [a, b])

    # Two-winding transformers.
    angles = bool(options.get("calculate_voltage_angles", True))
    trafo_model = options.get("trafo_model", "t")
    for idx, row in net.trafo.iterrows():
        hb, lb = int(row["hv_bus"]), int(row["lv_bus"])
        # pandapower takes a transformer at an out-of-service bus out.
        if not _in_service(row) or hb not in live_set or lb not in live_set:
            continue
        names, closed = ends("t", idx, (hb, lb))
        if not any(closed):
            continue
        n = get(row, "parallel", 1.0)
        factor, tap_shift, problem, ignored = _taps(row)
        if problem:
            problems.append(f"trafo/{idx}: {problem}")
            continue
        if ignored:
            assumed["tap position left out as in pandapower's power flow, which applies a tap only with "
                    "tap_changer_type Ratio, Symmetrical or Ideal and tap_side hv or lv"].append(f"trafo/{idx}")
        vhv, vlv = float(row["vn_hv_kv"]) * factor["hv"], float(row["vn_lv_kv"]) * factor["lv"]
        shift = get(row, "shift_degree", 0.0) + tap_shift
        if shift != 0 and not angles:
            problems.append(f"trafo/{idx}: the power flow ran with calculate_voltage_angles=False, without the "
                            f"phase shift of {shift:g} degrees; run it with calculate_voltage_angles=True")
            continue
        letters = row["vector_group"] if "vector_group" in row.index else None
        group, problem = _vector_group(letters, shift)
        if problem:
            problems.append(f"trafo/{idx}: {problem}")
            continue
        if not (isinstance(letters, str) and group.startswith(letters)):
            assumed["no usable vector group; assumed YNyn (even clock) or Dyn (odd clock)"].append(f"trafo/{idx}")
        if not all(closed):
            open_side = closed.index(False)
            grounded = group.startswith("YN") if open_side == 0 else "yn" in group
            if not grounded:
                # The open winding (a delta, or a star without a grounded
                # star point) would float: the transformer is what it takes
                # at no load from the closed side in the power flow.
                r = net.res_trafo.loc[idx]
                side = ("hv", "lv")[1 - open_side]
                s = complex(r[f"p_{side}_mw"], r[f"q_{side}_mvar"])
                assumed["open at a winding without a grounded star point; represented by its no-load impedance "
                        "at the closed side"].append(f"trafo/{idx} ({s.real:.3g} MW, {s.imag:.3g} Mvar)")
                if finite(s.real) and finite(s.imag) and abs(s) > 1e-12:
                    load("trafo", idx, row, (hb, lb)[1 - open_side], s)
                continue
        # pandapower takes the magnetizing susceptance as -sqrt(Ym^2 - G^2)
        # with Ym from i0_percent and G from pfe_kw: the sign of i0_percent
        # does not matter, and below the loss the susceptance is 0.
        i0 = get(row, "i0_percent", 0.0)
        pfe = get(row, "pfe_kw", 0.0)
        if i0 < 0:
            assumed["negative i0_percent taken by its magnitude, as pandapower does"].append(f"trafo/{idx}")
        i0 = max(abs(i0), 100 * pfe / (1000 * float(row["sn_mva"])))
        if (i0 > 0 or pfe > 0) and trafo_model != "t":
            problems.append(f"trafo/{idx}: the power flow ran with trafo_model={trafo_model!r}; the model has the "
                            "magnetizing branch of trafo_model='t' (the default)")
            continue
        add("trafo", idx, row, {
            "type": "three_phase_transformer", "name": f"trafo{idx}", "buses": names,
            "vector_group": group, "rated_voltage_kv": [vhv, vlv],
            "rated_power_mva": float(row["sn_mva"]) * n, "rated_frequency_hz": f_hz,
            "impedance_percent": float(row["vk_percent"]),
            "resistance_percent": get(row, "vkr_percent", 0.0),
            "no_load_current_percent": i0,
            "no_load_loss_kw": pfe * n,
        }, [hb, lb])

    # Three-winding transformers.
    trafo3w_losses = str(options.get("trafo3w_losses", "hv")).lower()
    neutral_nodes: list[str] = []
    for idx, row in net.trafo3w.iterrows():
        side_buses = [int(row[f"{side}_bus"]) for side in _SIDES]
        if not _in_service(row):
            continue
        names3, closed3, out3 = [], [], []
        for side, b in zip(_SIDES, side_buses):
            switch = open_ends.get(("t3", int(idx), b))
            closed3.append(switch is None and b in live_set)
            out3.append(not bool(net.bus.at[b, "in_service"]) or (neglect_open and switch is not None))
            names3.append(bus_name[b] if closed3[-1] else switch or f"trafo3w{idx}_{side}_open")
        if not any(closed3):
            continue
        units, info, notes, found = _trafo3w(idx, row, names3, closed3, out3, f_hz, trafo3w_losses, trafo_model, angles)
        for note in notes:
            assumed[note].append(f"trafo3w/{idx}")
        problems.extend(found)
        if not units:
            continue
        add("trafo3w", idx, row, units, side_buses)
        elements[-1].update(info)
        neutral_nodes.extend(info["neutral_nodes"])

    if problems:
        raise ConversionError(problems)

    model_buses = sorted(set(bus_name.values()), key=lambda s: int(s[1:]))
    if outputs in ("buses", "all"):
        outs: list[dict[str, Any]] = [{"type": "bus_voltage", "bus": b} for b in model_buses]
        if outputs == "all":
            outs += [{"type": "branch_current", "component": c["name"]} for c in components
                     if c["type"] in ("pi_line", "coupled_rl", "three_phase_transformer", "transformer")]
            outs += [{"type": "node_voltage", "node": n} for n in neutral_nodes]
    else:
        outs = list(outputs)

    warnings = summarize(assumed)

    model = model_document(
        name or str(getattr(net, "name", "") or "pandapower network"),
        "Converted from pandapower by openkeito.pandapower.from_pandapower; starts from its power flow.",
        components,
        outs,
        time_step_s=time_step_s,
        end_time_s=end_time_s,
        method=method,
        output_interval_steps=output_interval_steps,
    )
    mapping = {
        "source": "pandapower",
        "frequency_hz": f_hz,
        "buses": {str(b): bus_name[b] for b in live},
        "elements": elements,
    }
    return Conversion(model=model, mapping=mapping, warnings=warnings,
                      power_flow={str(b): pf[b] for b in live}, assumed_machine_ratings=assumed_ratings)


def branch_powers(conversion: Conversion, result: Any) -> dict[str, list[complex]]:
    """Three-phase complex powers (MVA) flowing from each bus into the
    converted lines and transformers, from the steady-state phasors of a run
    with ``outputs="all"``: component -> [S at buses[0], S at buses[1]].
    Comparable with pandapower's res_line / res_trafo p and q. A trafo3w
    is under the name ``trafo3w<k>`` with [S at hv, S at mv, S at lv] (0 at
    an open side), comparable with res_trafo3w."""
    ph = phasors(result)
    out: dict[str, list[complex]] = {}
    for c in conversion.model["components"]:
        if c["type"] not in ("pi_line", "coupled_rl", "three_phase_transformer"):
            continue
        powers = []
        for k, bus in enumerate(c["buses"]):
            if c["type"] == "coupled_rl":
                i = ph.get(f"I({c['name']}.a)")
                i = None if i is None else (i if k == 0 else -i)
            else:
                i = ph.get(f"I({c['name']}.{k}.a)")
            v = ph.get(f"V({bus}.a)")
            if i is None or v is None:
                break
            powers.append(3 * v * i.conjugate() / 1e6)
        if len(powers) == 2:
            out[c["name"]] = powers
    units = {c["name"]: c for c in conversion.model["components"] if c["type"] == "transformer"}
    for e in conversion.mapping.get("elements", []):
        if "winding_sides" not in e:
            continue
        # The power into each side: the voltage across each of its windings
        # times the current into its dotted end, summed over the phases.
        total = {side: 0j for side in _SIDES}
        complete = True
        for unit in e["components"]:
            for w, (dot, other) in enumerate(units[unit]["windings"]):
                side = e["winding_sides"][w]
                if side in e["open_sides"]:
                    continue
                i = ph.get(f"I({unit}.{w})")
                v_dot = 0j if dot == "gnd" else ph.get(f"V({dot})")
                v_other = 0j if other == "gnd" else ph.get(f"V({other})")
                if i is None or v_dot is None or v_other is None:
                    complete = False
                    break
                total[side] += (v_dot - v_other) * i.conjugate()
        if complete:
            out[e["element"].replace("/", "")] = [total[side] / 1e6 for side in _SIDES]
    return out


# Schedules -------------------------------------------------------------------

#: Scheduled quantities of each pandapower table and their columns. Values
#: keep the sign of the table: p_mw of gen and sgen is generated, of load
#: and storage consumed (storage: charging).
TABLE_QUANTITIES: dict[str, dict[str, str]] = {
    "gen": {"active_power_mw": "p_mw", "voltage_pu": "vm_pu", "in_service": "in_service"},
    "ext_grid": {"voltage_pu": "vm_pu", "in_service": "in_service"},
    "load": {"active_power_mw": "p_mw", "reactive_power_mvar": "q_mvar", "in_service": "in_service"},
    "sgen": {"active_power_mw": "p_mw", "reactive_power_mvar": "q_mvar", "in_service": "in_service"},
    "storage": {"active_power_mw": "p_mw", "reactive_power_mvar": "q_mvar", "in_service": "in_service"},
    "shunt": {"active_power_mw": "p_mw", "reactive_power_mvar": "q_mvar", "in_service": "in_service"},
    "trafo": {"tap_position": "tap_pos", "in_service": "in_service"},
    "trafo3w": {"tap_position": "tap_pos", "in_service": "in_service"},
    "line": {"in_service": "in_service"},
}


def _target(net: Any, target: str, quantity: str) -> tuple[str, int, str] | str:
    """(table, index, column) of a series, or what is wrong with it."""
    table, sep, index = target.partition("/")
    if not sep or not index.isdigit():
        return f"target {target!r} is not '<table>/<index>', such as 'gen/0'"
    if table not in TABLE_QUANTITIES:
        return f"target {target!r}: table {table!r} cannot be scheduled (tables: {', '.join(TABLE_QUANTITIES)})"
    if table not in net or int(index) not in net[table].index:
        return f"target {target!r}: the network has no {table} with index {index}"
    column = TABLE_QUANTITIES[table].get(quantity)
    if column is None:
        return (f"target {target!r}: {quantity} cannot be scheduled for {table} "
                f"(quantities: {', '.join(TABLE_QUANTITIES[table])})")
    return table, int(index), column


def check_schedule(net: Any, schedule: Any) -> None:
    """Raises ConversionError unless every series of the schedule names an
    element of the network and a quantity of its table."""
    problems = []
    for k, s in enumerate(schedule.series):
        found = _target(net, s["target"], s["quantity"])
        if isinstance(found, str):
            problems.append(f"series[{k}]: {found}")
    if problems:
        raise ConversionError(problems)


def _scale(net: Any, table: str, index: int) -> float:
    """The factor by which pandapower's power flow multiplies p_mw and q_mvar
    of an element: its ``scaling``, or the ``step`` of a shunt."""
    column = "step" if table == "shunt" else "scaling"
    if table not in ("load", "sgen", "storage", "gen", "shunt") or column not in net[table].columns:
        return 1.0
    return get(net[table].loc[index], column, 1.0)


def apply_schedule(net: Any, schedule: Any, time: Any) -> Any:
    """A copy of ``net`` with the values of the schedule at ``time``.

    A scheduled active or reactive power is the power that enters the power
    flow (for a shunt: at its rated voltage). pandapower multiplies p_mw and
    q_mvar by the element's ``scaling`` (a shunt's by its ``step``), so the
    copy gets the scheduled value divided by it; with a scaling or step of 0
    only a power of 0 can be scheduled."""
    import copy

    check_schedule(net, schedule)
    out = copy.deepcopy(net)
    problems = []
    for (target, quantity), value in schedule.values_at(time).items():
        table, index, column = _target(out, target, quantity)
        if quantity == "in_service":
            value = bool(value)
        elif quantity == "tap_position":
            value = int(round(value))
        elif quantity in ("active_power_mw", "reactive_power_mvar"):
            scale = _scale(out, table, index)
            if scale != 0:
                value = value / scale
            elif value != 0:
                problems.append(f"{target}: {quantity} = {value:g} cannot be scheduled, because the "
                                f"{'step' if table == 'shunt' else 'scaling'} of the element is 0")
        out[table].at[index, column] = value
    if problems:
        raise ConversionError(problems)
    return out


def schedule_from_opf(
    net: Any,
    inputs: Any,
    *,
    opf: str = "ac",
    slack_tolerance: float = 0.01,
    name: str | None = None,
    **opf_options: Any,
) -> tuple[Any, list[str]]:
    """Generator set points from an optimal power flow at every time of
    ``inputs`` (a Schedule of the loads and other inputs; its values are
    applied first). Returns (schedule, warnings): the schedule holds the
    inputs and, for every time, active_power_mw of the generators (and of
    controllable static generators, storage and loads) and, for opf="ac",
    voltage_pu of generators and external grids and reactive_power_mvar of
    the controllable static generators, storage and loads. The powers are
    those of the OPF's result, as ``apply_schedule`` takes them, so the power
    flow of a time slice is the OPF's. An element that is out of service at
    a time keeps its set point there; one that is out at every time gets no
    series.

    opf="dc" solves ``rundcopp``; reactive power and voltages then come from
    the AC power flow of each time slice, and a warning lists the times at
    which the slack moved by more than ``slack_tolerance`` of the total
    generation from the plan.
    """
    import pandapower as pp

    from .schedule import Schedule

    if opf not in ("ac", "dc"):
        raise ValueError("opf is 'ac' or 'dc'")
    values: dict[tuple[str, str], list[float]] = {
        (s["target"], s["quantity"]): list(s["values"]) for s in inputs.series
    }
    added: dict[tuple[str, str], list[float]] = defaultdict(list)
    # The series with a result of the OPF at one time at least.
    solved: set[tuple[str, str]] = set()
    problems: list[str] = []
    warnings: list[str] = []
    slack_moved = []

    def record(table: str, idx: Any, row: Any, quantity: str, result: Any, set_point: float) -> None:
        """The OPF's result of an element in service; otherwise (out of
        service, or at a bus without voltage) its set point, so that the
        series has a value at every time."""
        key = (f"{table}/{idx}", quantity)
        if _in_service(row) and finite(result):
            added[key].append(float(result))
            solved.add(key)
        else:
            added[key].append(float(set_point))

    for time in inputs.times:
        n = apply_schedule(net, inputs, time)
        try:
            (pp.runopp if opf == "ac" else pp.rundcopp)(n, **opf_options)
        except Exception as e:  # pandapower raises OPFNotConverged and others
            problems.append(f"{time}: the {opf.upper()} optimal power flow failed ({e})")
            continue
        for table in ("gen", "sgen", "storage", "load"):
            res = n[f"res_{table}"]
            for idx, row in n[table].iterrows():
                if table != "gen" and not ("controllable" in row.index and _flag(row["controllable"])):
                    continue
                scale = _scale(n, table, idx)
                record(table, idx, row, "active_power_mw", res.at[idx, "p_mw"], get(row, "p_mw", 0.0) * scale)
                if opf == "ac" and table != "gen":
                    record(table, idx, row, "reactive_power_mvar", res.at[idx, "q_mvar"],
                           get(row, "q_mvar", 0.0) * scale)
        if opf == "ac":
            for idx, row in n.gen.iterrows():
                record("gen", idx, row, "voltage_pu", n.res_gen.at[idx, "vm_pu"], get(row, "vm_pu", 1.0))
            for idx, row in n.ext_grid.iterrows():
                record("ext_grid", idx, row, "voltage_pu", n.res_bus.at[int(row["bus"]), "vm_pu"],
                       get(row, "vm_pu", 1.0))
        else:
            planned = float(n.res_ext_grid.p_mw.sum())
            total = planned + float(n.res_gen.p_mw.sum()) + float(n.res_sgen.p_mw.sum())
            for idx, row in n.gen.iterrows():
                scale = _scale(n, "gen", idx)
                if _in_service(row) and finite(n.res_gen.at[idx, "p_mw"]) and scale != 0:
                    n.gen.at[idx, "p_mw"] = float(n.res_gen.at[idx, "p_mw"]) / scale
            pp.runpp(n)
            moved = float(n.res_ext_grid.p_mw.sum()) - planned
            if abs(moved) > slack_tolerance * max(abs(total), 1e-9):
                slack_moved.append(f"{time} ({moved:+.1f} MW)")
    if problems:
        raise ConversionError(problems)
    if opf == "dc":
        warnings.append("DC optimal power flow: reactive power and voltages come from the AC power flow "
                        "of each time slice")
    if slack_moved:
        warnings.append(f"the slack moved by more than {100 * slack_tolerance:g} % of the generation from "
                        f"the DC plan at: {', '.join(slack_moved)}")
    values.update({key: series for key, series in added.items() if key in solved})
    schedule = Schedule.from_values(
        inputs.times, values, name=name or f"{inputs.name or 'schedule'} ({opf.upper()} OPF)",
        description=f"Inputs of {inputs.name or 'the input schedule'} and the generator set points of "
                    f"pandapower's {opf.upper()} optimal power flow at each time.",
        interpolation=inputs.interpolation,
    )
    return schedule, warnings


# Time slices -----------------------------------------------------------------


def time_slices(
    net: Any,
    schedule: Any,
    disturbances: list[dict[str, Any]] | None = None,
    *,
    times: list[Any] | None = None,
    **convert_options: Any,
) -> list[TimeSlice]:
    """For every time (default: every time of the schedule) and every
    disturbance (default: none), the network with the schedule's values,
    its AC power flow, and the converted model with the disturbance's
    components and outputs added.

    A disturbance is {"name": ..., "components": [...], "outputs": [...]};
    a component's "bus" (or an entry of "buses") that is a pandapower bus
    index becomes its model bus. ``fault`` makes one; disturbances need
    names of their own. convert_options go to ``from_pandapower``. A time
    whose power flow or conversion fails raises ConversionError with the
    time.
    """
    return schedule_slices(net, schedule, disturbances, times, check=check_schedule, apply=apply_schedule,
                           convert=from_pandapower, convert_options=convert_options)


def run_time_slices(
    net: Any,
    schedule: Any,
    disturbances: list[dict[str, Any]] | None = None,
    *,
    times: list[Any] | None = None,
    jobs: int | None = None,
    out: Any = None,
    force: bool = False,
    keep_rows: bool = False,
    **convert_options: Any,
) -> TimeSliceRun:
    """Makes the time slices (see ``time_slices``) and runs them in parallel;
    see ``openkeito.convert.run_slices`` for the rows of the result."""
    slices = time_slices(net, schedule, disturbances, times=times, **convert_options)
    return run_slices(slices, jobs=jobs, out=out, force=force, keep_rows=keep_rows)


# Transitions -----------------------------------------------------------------


def transition(net: Any, schedule: Any, from_time: Any = None, to_time: Any = None, *, times: Any = None,
               name: str | None = None, **options: Any) -> Any:
    """The model that starts from the power flow of ``from_time`` and moves
    the set points to the schedule's values of ``to_time`` (default: the
    first two times of the schedule): an ``openkeito.transition.Transition``
    with the model, the mapping, the warnings and the conversions (with
    their power flows) at both times.

    times: instead of from_time and to_time, a list of two or more times of
    the schedule (or "all"): one model that goes through all of them, each
    with its changes and its settling time
    (``openkeito.transition.build_sequence``); ramp_time_s,
    ramp_rate_mw_per_min, settle_time_s and switch_delay_s then also take a
    list with one entry per interval.

    options: those of ``openkeito.transition.build`` (start_time_s,
    ramp_time_s, ramp_rate_mw_per_min, settle_time_s, end_time_s,
    switch_time_s, switch_delay_s, load_steps, exciter, governor, pss,
    machine_controls, sources) and
    those of ``from_pandapower``; unless given, generators="machine",
    inverter_model="converter" and output_interval_steps=20. Elements are
    named as in the schedule ("gen/0") where an option takes them."""
    from .transition import make_transition

    return make_transition(net, schedule, from_time, to_time, times=times, check=check_schedule,
                           apply=apply_schedule, convert=from_pandapower, name=name, options=options)


def run_transitions(net: Any, schedule: Any, intervals: Any = None, *, times: Any = None, chain: bool = False,
                    jobs: int | None = None, out: Any = None, force: bool = False, window_s: float | None = None,
                    **options: Any) -> Any:
    """Makes the transition (see ``transition``) of every pair of
    neighbouring times of the schedule, or of the ``intervals`` given as
    (from_time, to_time) pairs, and runs them in parallel. Returns an
    ``openkeito.transition.TransitionRun``; each of its rows says whether
    the start is the power flow of from_time, how close the end comes to the
    power flow of to_time and what the voltages, the frequency and the
    currents reach on the way (``openkeito.transition.measure``).

    chain=True: one run (the case ``chain``) through all times of the
    schedule instead, or through the ``times`` given (which imply it), or
    through the intervals when each begins where the one before ends. Its
    ``time_rows`` have one row per time, measured at the end of the
    settling time of that time against its power flow. The run is as long
    as all changes and settling times together, on one core, where the
    intervals as cases of their own use several."""
    from .transition import make_and_run

    return make_and_run(net, schedule, intervals, make=transition, jobs=jobs, out=out, force=force,
                        window_s=window_s, options=options, times=times, chain=chain,
                        check=check_schedule, apply=apply_schedule, convert=from_pandapower, rename_buses=False)
