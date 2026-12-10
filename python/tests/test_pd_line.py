"""The line in the phase domain: the matrix fits of openkeito.rational, the
fit of openkeito.line_constants.fit_phase_domain_line and the
``phase_domain_line`` of the solver against the exact solution
(exact_lines.py: the line constants at complex s, numerical Laplace
inversion with cT = 16).

The conditions set in advance for the fit: the step on the untransposed
double circuit, the three phases, the
trapped charge and the two-ports of lines of 5 km and less; and the rule of
the fit on random lines of a fixed seed.
"""

from __future__ import annotations

import json
import math
import warnings
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import line_constants as lc
from openkeito import rational
from openkeito.line_constants import Conductor

import exact_lines as ex

# Lines of our own (round numbers). Three phases in flat formation with an
# overhead ground wire eliminated (the line of test_fd_line.py), and two
# circuits on one tower, vertical, untransposed, four-conductor bundles, two
# ground wires eliminated.
FLAT3 = [
    Conductor(1, -5.0, 14.0, 0.0125, 0.12),
    Conductor(2, 0.0, 14.0, 0.0125, 0.12),
    Conductor(3, 5.0, 14.0, 0.0125, 0.12),
    Conductor(0, 0.0, 20.0, 0.0045, 0.9),
]


def _bundle(k, x, y):
    return Conductor(k, x, y, 0.0143, 0.06, bundle=4, bundle_spacing_m=0.4)


DOUBLE6 = [
    _bundle(1, -8.0, 42.0),
    _bundle(2, -8.5, 31.0),
    _bundle(3, -9.0, 20.0),
    _bundle(4, 8.0, 42.0),
    _bundle(5, 8.5, 31.0),
    _bundle(6, 9.0, 20.0),
    Conductor(0, -6.0, 52.0, 0.0075, 0.5),
    Conductor(0, 6.0, 52.0, 0.0075, 0.5),
]
LINES = {"flat3": FLAT3, "double6": DOUBLE6}
EXAMPLE = Path(__file__).resolve().parents[2] / "examples" / "double_circuit_line.json"


def _table(conductors, rho=100.0, dc=True):
    """0 Hz and 0.1 Hz to 1 MHz, 20 points per decade, and 50 Hz; the
    complex depth (exact_lines continues it to complex s)."""
    f = lc.fit_frequencies(per_decade=20, include=(50.0,), dc=dc)
    return lc.frequency_table(conductors, f, rho, "complex_depth")


def _fit(name, km, rho=100.0, **kw):
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        return lc.fit_phase_domain_line(_table(LINES[name], rho), km, **kw)


@pytest.fixture(scope="module")
def fits():
    out = {}
    for key in [("flat3", 50.0), ("double6", 200.0)] + [(n, km) for n in LINES for km in (1.0, 2.0, 5.0)]:
        out[key] = _fit(*key)
    return out


def _ends(n):
    return [[f"s{k}" for k in range(1, n + 1)], [f"r{k}" for k in range(1, n + 1)]]


def _model(components, h, end, outputs, method="2s-dirk"):
    return {
        "format": "openkeito-model",
        "version": "0.18",
        "simulation": {"time_step_s": h, "end_time_s": end, "method": method, "initialization": "none"},
        "components": components,
        "outputs": outputs,
    }


def _voltages(n):
    return [{"type": "node_voltage", "node": f"{e}{k}"} for e in "sr" for k in range(1, n + 1)]


def _codes(diagnostics):
    return sorted({d["code"] for d in diagnostics})


# ------------------------------------------------- matrices with common poles


def test_common_poles_recover_a_matrix_of_rational_functions():
    true = rational.RationalMatrix(
        np.array([[2.0, 0.5], [0.5, 1.0]]),
        np.array([-10.0, -1e3, -5e4 + 2e4j]),
        np.array([[[5.0, 1.0], [1.0, -2.0]], [[-300.0, 40.0], [40.0, 80.0]], [[1e4 + 3e3j, -2e3j], [-2e3j, 5e3]]]),
    )
    s = 2j * np.pi * np.logspace(-1, 6, 71)
    f = true(s).reshape(len(s), 4)
    poles = rational.common_poles(s, f, np.ones(f.shape), -2 * np.pi * np.geomspace(0.02, 1e6, 4).astype(complex), 20, constant=True)
    assert len(poles) == 3 and sum(2 if p.imag > 0 else 1 for p in poles) == 4
    assert np.allclose(sorted(poles, key=abs), sorted(true.poles, key=abs), rtol=1e-10)
    j = true.to_json("poles_per_s", "residues_s_per_s", "constant_s")
    # A real pole has a matrix of numbers, a pair [re, im] of its member with
    # im > 0 and a matrix of [re, im].
    assert j["poles_per_s"][2] == [-5e4, 2e4] and j["residues_s_per_s"][2][0][1] == [0.0, -2e3]
    assert j["residues_s_per_s"][0] == [[5.0, 1.0], [1.0, -2.0]]


# ----------------------------------------------------------------- the fit


def test_the_fits_meet_the_rule_and_the_validation_is_quiet(fits):
    for (name, km), line in fits.items():
        n = line.characteristic_admittance.constant.shape[0]
        assert line.within_rule, (name, km)
        assert line.characteristic_admittance_error <= 1e-3 and line.propagation_error <= 1e-3
        assert line.largest_residue_over_pole <= 10 and line.two_port_error <= 3e-3
        assert line.correction_over_characteristic_admittance <= 1e-5
        assert line.trapped_charge.departure <= 1e-2
        # Passive on the fine grid (60 points per resonance up to 10 MHz).
        assert line.least_eigenvalue_after_s >= 0.0, (name, km, line.least_eigenvalue_after_s)
        assert not line.dc_extrapolated
        # The poles: at most 30 per group, every pole of H stable.
        assert line.poles_per_group <= 30 and all(p.real < 0 for g in line.propagation for p in g.poles)
        component = line.component("L", nodes=_ends(n))
        text = json.dumps(component)
        # Written in full: the JSON reads back to the same numbers.
        assert json.loads(text) == component
        model = _model([component], 1e-7, 1e-6, _voltages(n))
        report = openkeito.validate(model)
        assert report["valid"], report
        assert not [w for w in report["warnings"] if w["code"] in ("W236", "W237", "W239")], (name, km, report["warnings"])
    # The groups: the double circuit has four (its line modes 0.1 us apart
    # are together), the short lines one.
    assert len(fits[("double6", 200.0)].groups) == 4
    assert all(len(fits[(n, km)].groups) == 1 for n in LINES for km in (1.0, 2.0))


def test_the_fit_follows_the_exact_functions_between_its_points(fits):
    # 37 points per decade, none of them a point of the table: H within
    # 2e-3 (absolute), Yc within 2e-3 relative to sqrt(|Yc_ii Yc_jj|).
    f = np.logspace(-0.95, 5.95, 256)
    s = 2j * np.pi * f
    for (name, km), line in fits.items():
        conductors = LINES[name]
        z = ex.series_impedance(conductors, s)
        cap = lc.line_constants(conductors, 50.0, 100.0, "complex_depth").capacitance_f_per_km
        y = s[:, None, None] * cap + cap / line.leakage_time_constant_s
        lam, t = np.linalg.eig(y @ z)
        g = np.sqrt(lam)
        g = np.where(g.real < 0, -g, g)
        ti = np.linalg.inv(t)
        yc = np.einsum("fij,fj,fjk->fik", t, g, ti) @ np.linalg.inv(z)
        h = np.einsum("fij,fj,fjk->fik", t, np.exp(-g * km), ti)
        d = np.sqrt(np.abs(np.einsum("fii->fi", yc)))
        e_yc = np.max(np.abs(line.characteristic_admittance(s) - yc) / np.einsum("fi,fj->fij", d, d))
        e_h = np.max(np.abs(line.propagation_at(s) - h))
        assert e_yc < 2e-3 and e_h < 2e-3, (name, km, e_yc, e_h)


def _step(line, conductors, km, h, end=1e-3):
    """1 V behind 300 ohm on conductor 1 from t = 0, the rest open: the rms
    of every node voltage (both ends) against the exact solution, in % of
    the largest value of its column."""
    n = line.characteristic_admittance.constant.shape[0]
    components = [
        {"type": "voltage_source", "name": "E", "nodes": ["src", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
        {"type": "resistor", "name": "RS", "nodes": ["src", "s1"], "resistance_ohm": 300.0},
        line.component("L", nodes=_ends(n)),
    ]
    result = openkeito.run(_model(components, h, end, _voltages(n)))
    assert result.ok and not result.warnings, result.warnings
    v = np.array([result[f"V({e}{k})"] for e in "sr" for k in range(1, n + 1)]).T

    def terminations(s):
        g = np.zeros((len(s), 2 * n, 2 * n), complex)
        g[:, 0, 0] = 1 / 300.0
        j = np.zeros((len(s), 2 * n), complex)
        j[:, 0] = 1 / 300.0 / s
        return g, j

    tr, vr = ex.invert(lambda s: ex.exact_two_port(conductors, km, s), n, terminations, end, min(h / 2, 5e-8))
    return ex.rms_percent(result.time, v, tr, vr, skip=1e-6)


def test_a_step_on_the_double_circuit_follows_the_exact_solution(fits):
    # Condition: the untransposed double circuit of 200 km, 0.2 us, 1 ms, at most
    # 0.2 % (#117 asks for about 1 %); measured 0.027 %.
    r = _step(fits[("double6", 200.0)], DOUBLE6, 200.0, 0.2e-6)
    print("double circuit 200 km, 0.2 us: rms %", np.round(r, 3))
    assert r.max() <= 0.2, r


def test_three_phases_are_as_close_as_the_frequency_dependent_line(fits):
    # Condition: 3 phases 50 km, 0.2 us and 1 us: at most 0.5 % and 1.5 %
    # (measured 0.172 and 0.700). The frequency_dependent_line fitted to the
    # same table (fit_line, modes of a constant transformation): the new
    # line within 0.1 point of it at 0.2 us. At 1 us the delays of the new
    # line are read by the cubic through four steps (#162), which spreads
    # the front more than the reading of the frequency_dependent_line.
    line = fits[("flat3", 50.0)]
    table = lc.frequency_table(FLAT3, lc.fit_frequencies(per_decade=20), 100.0, "complex_depth")
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        fd = lc.fit_line(table, 50.0)
    for h, limit in ((0.2e-6, 0.5), (1e-6, 1.5)):
        new = _step(line, FLAT3, 50.0, h)
        components = [
            {"type": "voltage_source", "name": "E", "nodes": ["src", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
            {"type": "resistor", "name": "RS", "nodes": ["src", "s1"], "resistance_ohm": 300.0},
            fd.component("L", nodes=_ends(3)),
        ]
        model = _model(components, h, 1e-3, _voltages(3))
        model["version"] = "0.18"
        result = openkeito.run(model)
        assert result.ok and not result.warnings, result.warnings
        v = np.array([result[f"V({e}{k})"] for e in "sr" for k in range(1, 4)]).T

        def terminations(s):
            g = np.zeros((len(s), 6, 6), complex)
            g[:, 0, 0] = 1 / 300.0
            j = np.zeros((len(s), 6), complex)
            j[:, 0] = 1 / 300.0 / s
            return g, j

        tr, vr = ex.invert(lambda s: ex.exact_two_port(FLAT3, 50.0, s), 3, terminations, 1e-3, min(h / 2, 5e-8))
        old = ex.rms_percent(result.time, v, tr, vr, skip=1e-6)
        print(f"three phases 50 km, {h * 1e6:g} us: phase_domain_line {new.max():.3f} %, frequency_dependent_line {old.max():.3f} %")
        assert new.max() <= limit, (h, new)
        if h < 0.5e-6:
            assert new.max() <= old.max() + 0.1, (new, old)


def _trapped(line, n, direction, h, opening=5e-3, end=1.0):
    """The line charged by dc sources (`direction`, V) behind 300 ohm (about
    its surge impedance, so that the waves settle within a few travel times)
    through switches that open at `opening`, the far end open: the node
    voltages of the far end at 0.105 s and 0.995 s."""
    components = [line.component("L", nodes=_ends(n))]
    for k in range(1, n + 1):
        components += [
            {"type": "voltage_source", "name": f"E{k}", "nodes": [f"e{k}", "gnd"],
             "waveform": {"type": "dc", "value": float(direction[k - 1])}},
            {"type": "resistor", "name": f"R{k}", "nodes": [f"e{k}", f"q{k}"], "resistance_ohm": 300.0},
            {"type": "switch", "name": f"S{k}", "nodes": [f"q{k}", f"s{k}"], "initially_closed": True,
             "open_time_s": opening, "open_at_current_zero": False},
        ]
    outputs = [{"type": "node_voltage", "node": f"r{k}"} for k in range(1, n + 1)]
    result = openkeito.run(_model(components, h, end, outputs))
    assert result.ok and not result.warnings, result.warnings
    t = result.time
    v = np.array([result[f"V(r{k})"] for k in range(1, n + 1)]).T
    return [v[np.argmin(np.abs(t - q))] for q in (0.105, 0.995)]


@pytest.mark.parametrize("key", [("flat3", 50.0), ("double6", 200.0)])
def test_a_trapped_charge_decays_as_the_leakage_alone(fits, key):
    # Condition: the line opened at both ends after being charged; the charge left
    # from 0.105 s to 0.995 s in the three-phase direction and with all
    # conductors at one voltage, in the solver (2S-DIRK, h = min(20 us,
    # tau/1.3)), within 0.5 point of the value of the fitted functions,
    # which is within 0.5 point of what the leakage G = C/T alone takes
    # (2.96 %), and the departure of the rule within 1 %.
    line = fits[key]
    n = line.characteristic_admittance.constant.shape[0]
    h = min(20e-6, min(line.travel_times_s) / 1.3)
    q = line.trapped_charge
    assert q.departure <= 1e-2 and abs(q.leakage_percent - 2.96) < 0.005
    three = np.zeros(n)
    three[:3] = (1.0, -0.5, -0.5)
    for direction, formula in ((three, q.three_phase_percent), (np.ones(n), q.all_equal_percent)):
        a, b = _trapped(line, n, direction, h)
        lost = 100.0 * (1.0 - (b @ a) / (a @ a))
        print(key, "lost %", f"{lost:.3f}", "fitted functions", f"{formula:.3f}")
        assert abs(lost - formula) <= 0.5 and abs(formula - 2.96) <= 0.5, (key, lost, formula)


def test_the_two_ports_of_short_lines_are_close(fits):
    # Condition: 3 phases and the double circuit of 1, 2 and 5 km, 300 points from
    # 5 Hz to 1 kHz, the three-phase voltages (1, a^2, a) at conductors 1 to
    # 3 of one end (the others at 0 V): the currents with the far end
    # shorted within 0.2 % and with it open (charging) within 1 % of the
    # exact ones (the largest error over the points, relative to the largest
    # current of the point).
    f = np.logspace(math.log10(5.0), 3.0, 300)
    s = 2j * np.pi * f
    for name in LINES:
        for km in (1.0, 2.0, 5.0):
            line = fits[(name, km)]
            n = line.characteristic_admittance.constant.shape[0]
            e = np.zeros(n, complex)
            e[:3] = np.exp(-2j * np.pi * np.arange(3) / 3)
            out = []
            for a, b in (ex.exact_two_port(LINES[name], km, s), line.admittance(s)):
                out.append(((a @ e)[:, :3], ((a - b @ np.linalg.solve(a, b)) @ e)[:, :3]))
            short, charging = (100 * float((np.abs(y - x).max(1) / np.abs(x).max(1)).max()) for x, y in zip(*out))
            print(name, km, f"short {short:.3f} % charging {charging:.3f} %")
            assert short <= 0.2 and charging <= 1.0, (name, km, short, charging)


# ---------------------------------------------------- each part of the rule


def test_the_dc_point_gives_the_dc_resistance(fits):
    # The point at 0 Hz: the series resistance of the fitted line at dc
    # (2 Re(A - B)^-1 at s = 0, shorted half) is that of the conductors,
    # within 1e-3; without the point (a band from 0.1 Hz) it was 2 to 4
    # times too large in our tests. A table that starts above 0 Hz gets the
    # point extrapolated linearly (here within 1e-3 too).
    for key in [("flat3", 1.0), ("flat3", 50.0), ("double6", 200.0)]:
        line = fits[key]
        exact = lc.line_constants(LINES[key[0]], 0.0, 100.0, "complex_depth").series_impedance_ohm_per_km.real * key[1]
        a, b = line.admittance(np.array([0.0]), correction=False)
        r = 2.0 * np.linalg.inv((a - b)[0].real)
        assert np.abs(r - exact).max() <= 1e-3 * np.abs(exact).max(), (key, r, exact)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        line = lc.fit_phase_domain_line(_table(FLAT3, dc=False), 1.0)
    assert line.dc_extrapolated
    a, b = line.admittance(np.array([0.0]), correction=False)
    r = 2.0 * np.linalg.inv((a - b)[0].real)
    exact = lc.line_constants(FLAT3, 0.0, 100.0, "complex_depth").series_impedance_ohm_per_km.real
    assert np.abs(r - exact).max() <= 1e-3 * np.abs(exact).max(), (r, exact)


def test_the_numbers_need_ten_digits(fits):
    # The JSON is written in full. Read back with ten
    # significant digits the dc resistance of 3 phases of 1 km is within
    # 1e-4; with six it is not within 1e-2.
    line = fits[("flat3", 1.0)]
    j = line.component("L", nodes=_ends(3))

    def resistance(digits):
        def r(x):
            return float(f"{x:.{digits - 1}e}") if isinstance(x, float) else [r(q) for q in x]

        a = j["characteristic_admittance"]
        poles = np.array([complex(*p) if isinstance(p, list) else p for p in r(a["poles_per_s"])], complex)
        res = np.array([[[complex(*v) if isinstance(v, list) else v for v in row] for row in m] for m in r(a["residues_s_per_s"])])
        yc = rational.RationalMatrix(np.array(r(a["constant_s"])), poles, res)(np.array([0.0]))[0]
        hh = 0
        for g in j["propagation"]:
            p = np.array([complex(*q) if isinstance(q, list) else q for q in r(g["poles_per_s"])], complex)
            m = np.array([[[complex(*v) if isinstance(v, list) else v for v in row] for row in x] for x in r(g["residues_per_s"])])
            hh = hh + rational.RationalMatrix(np.zeros((3, 3)), p, m)(np.array([0.0]))[0]
        i = np.eye(3)
        return 2.0 * np.linalg.inv(np.linalg.solve(i - hh, (i + hh) @ yc).real)

    full = resistance(17)
    assert np.abs(resistance(10) - full).max() <= 1e-4 * np.abs(full).max()
    assert np.abs(resistance(6) - full).max() > 1e-2 * np.abs(full).max()


def test_the_correction_makes_the_fit_passive():
    # Without the correction the fit of 3 phases of 50 km is not passive at
    # low frequencies (-5e-9 S) and the validation says so (W237); the
    # correction adds 2e-6 of Yc.
    with warnings.catch_warnings(record=True):
        warnings.simplefilter("always")
        bare = lc.fit_phase_domain_line(_table(FLAT3), 50.0, enforce_passivity=False)
    assert bare.passivity_correction is None and bare.least_eigenvalue_after_s < -1e-9
    report = openkeito.validate(_model([bare.component("L", nodes=_ends(3))], 1e-7, 1e-6, _voltages(3)))
    assert "W237" in _codes(report["warnings"]), report["warnings"]
    line = _fit("flat3", 50.0)
    assert line.passivity_correction is not None and line.least_eigenvalue_after_s >= 0.0
    assert 1e-7 < line.correction_over_characteristic_admittance <= 1e-5


def test_the_grouping_and_the_singular_values_keep_the_residues_small():
    # The double circuit of 200 km over 1000 ohm m: its fast modes are less
    # than 0.5 us apart. With 12 poles per group, the residues of H fitted
    # together in five groups (0.1 us) stay below their poles when the
    # singular values below 1e-6 are dropped, and are 200 times their poles
    # when none is; in six groups (every mode its own) 9e4 times.
    c = lc._Table(_table(DOUBLE6, 1000.0), 200.0, 50.0, 30.0)
    ratio = {
        (len(g), rcond): lc._Candidate(c, g, 12, False, rcond).ratio
        for g in (c.groups(0.1), c.groups(0.0))
        for rcond in (1e-6, None)
    }
    print({k: f"{v:.3g}" for k, v in ratio.items()})
    assert ratio[(5, 1e-6)] < 1 and ratio[(5, None)] > 100 and ratio[(6, None)] > 1e4
    # So the rule is met with the defaults and not without either part.
    line = _fit("double6", 200.0, rho=1000.0, max_poles=12)
    assert line.within_rule and line.largest_residue_over_pole <= 10
    for kw in (dict(singular_value_cutoff=None), dict(grouping_us=(0.0,))):
        with pytest.warns(UserWarning, match="no fit of the line meets the rule"):
            other = lc.fit_phase_domain_line(_table(DOUBLE6, 1000.0), 200.0, max_poles=12, **kw)
        assert not other.within_rule, kw


def test_a_line_outside_the_rule_is_returned_with_a_warning():
    # The one line of the 60 random lines of the check of the fit (seeds 41
    # and 43) that misses the rule: 3 phases of 3.8 km over 3000 ohm m,
    # whose closest fit loses 1.59 % more of a trapped charge than the
    # leakage. The fit comes back with a warning that gives the losses, and
    # the validation gives W236. (10,000 ohm m and 200 km, also tried for
    # this test, meets the rule: 3 phases in 3 groups of 14
    # poles, the double circuit in 4 of 20.)
    rng = np.random.default_rng(43)
    for _ in range(6):
        conductors = _random_line(rng)
        km = float(np.round(10 ** rng.uniform(0.0, 2.6), 1))
        rho = float(rng.choice([10, 100, 1000, 3000]))
    assert (km, rho, max(c.phase for c in conductors)) == (3.8, 3000.0, 3)
    with pytest.warns(UserWarning, match=r"lost from 0.1 s to 1 s: .* three-phase") as record:
        line = lc.fit_phase_domain_line(_table(conductors, rho), km)
    assert not line.within_rule and 1e-2 < line.trapped_charge.departure < 2e-2
    assert line.trapped_charge.three_phase_percent > 3.5
    print(record[0].message)
    report = openkeito.validate(_model([line.component("L", nodes=_ends(3))], 1e-7, 1e-6, _voltages(3)))
    assert report["valid"] and "W236" in _codes(report["warnings"]), report["warnings"]


def test_a_table_needs_the_fundamental_and_ascending_points():
    table = _table(FLAT3)
    with pytest.raises(ValueError, match="fundamental"):
        lc.fit_phase_domain_line(table, 10.0, fundamental_frequency_hz=60.0)
    with pytest.raises(ValueError, match="ascending"):
        lc.fit_phase_domain_line(table[::-1], 10.0)


# --------------------------------------------------------- random lines


def _random_line(rng):
    """A random arrangement (the generator used to set the rule): one circuit or
    two, bundles of 1, 2 or 4, 0 to 2 ground wires eliminated."""
    two = rng.random() < 0.6
    bundle = int(rng.choice([1, 2, 4]))
    r, rdc = rng.uniform(0.009, 0.018), rng.uniform(0.04, 0.2)
    low, dy, x = rng.uniform(10, 22), rng.uniform(3.5, 12), rng.uniform(3, 10)
    c = []

    def ph(k, px, py):
        c.append(Conductor(k, px, py, r, rdc, bundle=bundle, bundle_spacing_m=0.4 if bundle > 1 else 0.0))

    if two:
        off = rng.uniform(-1.5, 1.5, 3)
        for k in range(3):
            ph(k + 1, -(x + off[k]), low + (2 - k) * dy)
            ph(k + 4, x + off[k], low + (2 - k) * dy)
        top = low + 2 * dy
    else:
        for k in range(3):
            ph(k + 1, (k - 1) * x + rng.uniform(-0.5, 0.5), low + rng.uniform(0, 4))
        top = low + 4
    for q in range(int(rng.integers(0, 3))):
        c.append(Conductor(0, (-1) ** q * rng.uniform(1, x), top + rng.uniform(4, 8), 0.006, 0.6))
    return c


def test_random_lines_meet_the_rule_or_say_how_far_they_are():
    # Seed 53 (not used to set the rule): 8 lines of 1 to 400 km over 10 to
    # 3000 ohm m. A line that meets the rule is passive on the fine grid and
    # the validation is quiet; one that does not gives the warning with the
    # numbers of the trapped charge and W236.
    rng = np.random.default_rng(53)
    met = 0
    for k in range(8):
        conductors = _random_line(rng)
        km = float(np.round(10 ** rng.uniform(0.0, 2.6), 1))
        rho = float(rng.choice([10, 100, 1000, 3000]))
        with warnings.catch_warnings(record=True) as record:
            warnings.simplefilter("always")
            line = lc.fit_phase_domain_line(_table(conductors, rho), km)
        n = line.characteristic_admittance.constant.shape[0]
        report = openkeito.validate(_model([line.component("L", nodes=_ends(n))], 1e-7, 1e-6, _voltages(n)))
        codes = _codes(report["warnings"])
        print(k, n, km, rho, line.within_rule, len(line.groups), line.poles_per_group, f"{100 * line.trapped_charge.departure:.2f} %")
        assert report["valid"] and line.least_eigenvalue_after_s >= 0.0, (k, report)
        if line.within_rule:
            met += 1
            assert not record and not set(codes) & {"W236", "W237", "W239"}, (k, codes, [str(w.message) for w in record])
        else:
            assert any("lost from 0.1 s to 1 s" in str(w.message) for w in record) and "W236" in codes, (k, codes)
    assert met >= 6, met


# ------------------------------------------------------------- the example


def test_the_example_shows_the_voltage_induced_on_the_idle_circuit():
    # examples/double_circuit_line.json: circuit 1 of the untransposed
    # double circuit energized, circuit 2 open at both ends. Circuit 2 takes
    # a 50 Hz voltage through the capacitances between the circuits, which
    # differs between its phases (the line is not transposed).
    result = openkeito.run(EXAMPLE)
    assert result.ok and not result.warnings, result.warnings
    (line,) = result.summary["phase_domain_lines"]
    assert line["fit"]["trapped_charge_departure"] <= 1e-2
    t = result.time
    late = t >= t[-1] - 0.02
    induced = [np.abs(result[f"V(r2.{p})"][late]).max() for p in "abc"]
    energized = np.abs(result["V(r1.a)"][late]).max()
    print("induced", np.round(induced, 4), "energized", round(float(energized), 4))
    assert all(0.02 * energized < v < 0.2 * energized for v in induced), (induced, energized)
    assert max(induced) - min(induced) > 0.1 * max(induced)
