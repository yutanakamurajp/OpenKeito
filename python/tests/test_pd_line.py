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


def _cable(f, a, b, permittivity):
    """A coaxial cable per km (F x 1 x 1): a copper core of radius `a`, an
    insulation of permittivity(s) to `b`, a lead sheath of 2 mm at earth."""
    s = 2j * np.pi * f
    core = np.array([lc.internal_impedance(x, a, 1.7e-5 / (math.pi * a * a)) for x in f]) / 1e3
    ms = np.sqrt(s * lc.MU0 / 2.2e-7)
    z = core + 2.2e-7 * ms / (2 * np.pi * b) / np.tanh(ms * 0.002) + s * lc.MU0 / (2 * np.pi) * math.log(b / a)
    y = s * permittivity(s) * 2 * np.pi * lc.EPS0 / math.log(b / a)
    return 1e3 * z.reshape(-1, 1, 1), 1e3 * y.reshape(-1, 1, 1)


def _largest_errors(line, table, f):
    """The errors of H and Yc of one conductor over the band, from the exact
    `table`."""
    q = np.geomspace(f[0], f[-1], 20001)
    z, y = table(q)
    c = table(f[:1])[1][0].imag / (2 * np.pi * f[0])
    y = y + c / line.leakage_time_constant_s
    s = 2j * np.pi * q
    h, yc = np.exp(-np.sqrt(z * y) * line.length_km), np.sqrt(y / z)
    return np.max(np.abs(line.propagation_at(s) - h)), np.max(np.abs(line.characteristic_admittance(s) / yc - 1.0))


def test_a_cable_meets_the_rule_between_the_points_too():
    # 0.6 km to 10 MHz, 10 points per decade, an insulation whose loss angle
    # of about 1e-3 has the permittivity that causality asks for: the first
    # candidate within 1e-3 at the points was off by 1.13e-3 between them.
    def table(f):
        wide = 2 * np.pi * 1e12, 2 * np.pi * 10.0
        return _cable(f, 0.011, 0.024, lambda s: 2.4 * (1 + 2e-3 / np.pi * np.log((wide[0] + s) / (wide[1] + s))))

    f = lc.fit_frequencies(high_hz=1e7, include=(50.0,))
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        line = lc.fit_phase_domain_line((f, *table(f)), 0.6)
    assert line.within_rule and max(_largest_errors(line, table, f)) < 1.01e-3


def test_the_record_of_a_fit_outside_the_rule_is_its_error():
    # A constant loss angle, which no causal line has: with 10 points per
    # decade the closest fit was off by 1.5e-3 at the points and by 8.6e-2
    # between them, and only the first was recorded.
    def table(f):
        return _cable(f, 0.015, 0.030, lambda s: 3.0 * (1 - 1e-3j))

    f = lc.fit_frequencies(high_hz=1e7, include=(50.0,))
    with pytest.warns(UserWarning, match="and between them"):
        line = lc.fit_phase_domain_line((f, *table(f)), 1.0)
    h, yc = _largest_errors(line, table, f)
    assert not line.within_rule and 1e-3 < h < 2e-2
    assert line.propagation_error == pytest.approx(h, rel=1e-2)
    assert line.characteristic_admittance_error == pytest.approx(yc, rel=1e-2)


def test_the_check_of_both_functions_finds_a_peak_between_the_points():
    # A pair of poles of 0.02 % damping between two points of the table,
    # added to the exact Yc and H: small at the points and on the grid.
    f, z, y = lc._table_arrays(_table(FLAT3))
    c = lc._Table((f, z, y), 5.0, 50.0, 30.0)
    w = 2 * np.pi * 7.3e5
    pole = np.array([complex(-2e-4 * w, w)])

    def exact(s):
        return c._functions(np.asarray(s).imag / (2 * np.pi), 6)

    class Fit:
        poles = pole

        def __init__(self, k, size):
            self.k, self.peak = k, rational.RationalFunction(0.0, pole, np.array([size * 1e-5 * w + 0j]))

        def __call__(self, s):
            return exact(s)[self.k] + self.peak(s)[:, None, None]

    s, yc, scale, h, _, _ = c.grid
    assert np.max(np.abs(Fit(1, 1.0)(s) - h)) < 2e-3 and c.h_error(Fit(1, 1.0), pole) > 4e-2
    size = scale[-1].min()
    assert np.max(np.abs(Fit(0, size)(s) - yc) / scale) < 2e-3 and c.yc_error(Fit(0, size)) > 4e-2


def test_the_reference_between_the_points_is_the_line_itself(monkeypatch):
    # At the points it is the Yc and H that are fitted (with the leakage) ...
    table = lc._table_arrays(_table(FLAT3))
    c = lc._Table(table, 50.0, 50.0, 30.0)
    yc, h = c._functions(c.f[1:], 6)
    assert np.allclose(yc, c.yc[1:], rtol=1e-7, atol=1e-12) and np.allclose(h, c.h[1:], rtol=0, atol=1e-7)
    # ... and between them the exact ones, up to the doubt of the table,
    # which is not held against a fit (here H itself).
    f = lc.fit_frequencies(per_decade=4, include=(50.0,), dc=True)
    coarse = lc._Table(lc.frequency_table(FLAT3, f, 100.0, "complex_depth"), 50.0, 50.0, 30.0)
    s, _, _, h, _, _ = coarse.grid
    t = lc.frequency_table(FLAT3, s.imag / (2 * np.pi), 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t]) + coarse.leakage_s_per_km
    lam, v = np.linalg.eig(y @ z)
    exact = np.einsum("fij,fj,fjk->fik", v, np.exp(-np.sqrt(lam) * 50.0), np.linalg.inv(v))
    assert np.max(np.abs(exact - h)) > 1e-5
    assert coarse.h_error(lambda q: exact if len(q) == len(s) else None, np.zeros(0)) < 0.5 * np.max(np.abs(exact - h))
    # The error of the fit of Yc counts what is found between the points.
    monkeypatch.setattr(c, "yc_error", lambda fit: 0.5)
    assert lc._fit_characteristic_admittance(c, 8)[1] == 0.5
    # Four digits: through 50 and 50.12 Hz the table would leave Yc open by
    # 2e-4 around them, through one of them by 1e-5.
    f, z, y = table

    def digits(x):
        scale = 10.0 ** (3 - np.floor(np.log10(np.maximum(np.abs(x), 1e-300))))
        return np.round(x * scale) / scale

    c = lc._Table((f, digits(z.real) + 1j * digits(z.imag), 1j * digits(y.imag)), 1.0, 50.0, 30.0)
    near = np.abs(c.grid[0].imag / (2 * np.pi) / 50.0 - 1.0) < 0.1
    assert c.grid[4][near].max() < 5e-5


@pytest.mark.parametrize("f", [[0.0, 50.0, 1e3, 1e4, 1e5], [50.0, 50.1, 1e3, 1e4, 1e5]])
def test_a_table_of_four_points_does_not_say_what_is_between_them(f):
    # The point at 0 Hz does not count, and two that stand close together
    # count as one: four are left, through which there is one cubic.
    table = lc.frequency_table(FLAT3, np.array(f), 100.0, "complex_depth")
    with pytest.warns(UserWarning, match="five above 0 Hz"):
        line = lc.fit_phase_domain_line(table, 1.0)
    assert line.interpolation_doubt == math.inf and not line.within_rule
    # A fifth one makes a difference that can be told.
    more = np.sort(np.append(f, 5e3))
    c = lc._Table(lc.frequency_table(FLAT3, more, 100.0, "complex_depth"), 1.0, 50.0, 30.0)
    assert c.doubt < math.inf


def test_what_the_table_leaves_open_is_taken_off_once():
    # Two points per decade leave both functions of 20 km open.
    f = lc.fit_frequencies(per_decade=2, include=(50.0,), dc=True)
    c = lc._Table(lc.frequency_table(FLAT3, f, 100.0, "complex_depth"), 20.0, 50.0, 30.0)
    s, yc, scale, h, open_yc, open_h = c.grid
    assert open_yc.max() > 1e-4 and open_h.max() > 1e-4 and c.doubt == max(open_yc.max(), open_h.max())
    none = np.zeros(0)

    class Fit:
        poles = none

        def __init__(self, values):
            self.values = values

        def __call__(self, s):
            return self.values

    # Fits off by the doubt are not blamed, by twice the doubt for one.
    for times, left in ((1.0, 0.0), (2.0, 1.0)):
        assert c.yc_error(Fit(yc + times * open_yc * scale)) == pytest.approx(left * open_yc.max(), abs=1e-9)
        assert c.h_error(Fit(h + times * open_h), none) == pytest.approx(left * open_h.max(), abs=1e-9)
    # On a short line Yc is the more open of the two, and counts.
    short = lc._Table(lc.frequency_table(FLAT3, f, 100.0, "complex_depth"), 0.1, 50.0, 30.0)
    assert short.grid[4].max() > 2 * short.grid[5].max() and short.doubt == short.grid[4].max()


def test_the_check_of_a_long_line_is_as_fine_as_its_slowest_mode_asks():
    # 200 km of two conductors without a coupling, the second in an insulation
    # of permittivity 3 and so 1.7 times slower: fits with the two ends of the
    # search (5 % of its delay) turn against each other once per
    # 1/(0.05 delay), 16 points in it.
    f, z1, y1 = lc._table_arrays(_table([Conductor(1, 0.0, 14.0, 0.0125, 0.12)]))
    z, y = z1 * np.eye(2), y1 * np.diag([1.0, 3.0])
    slowest = np.sqrt(3.0 * y1[-1, 0, 0] * z1[-1, 0, 0]).imag / (2 * np.pi * f[-1]) * 200.0
    c = lc._Table((f, z, y), 200.0, 50.0, 30.0)
    q = np.sort(np.concatenate([f[1:], c.grid[0].imag / (2 * np.pi)]))
    assert np.diff(q).max() <= 1.2 / (16 * 0.05 * slowest)


def test_a_table_that_does_not_say_enough_gives_a_warning(monkeypatch):
    # Two points per decade leave the phase of 200 km open between them.
    f = lc.fit_frequencies(per_decade=2, include=(50.0,), dc=True)
    table = lc.frequency_table(FLAT3, f, 100.0, "complex_depth")
    with pytest.warns(UserWarning, match="more points per decade"):
        line = lc.fit_phase_domain_line(table, 200.0)
    assert line.interpolation_doubt > 1e-3 and not line.within_rule
    # That is enough alone to put a line outside the rule, with this warning
    # only: a fit that meets it otherwise does not get the other one.
    init = lc._Table.__init__

    def open_between(self, *args):
        init(self, *args)
        self.doubt = 2e-3

    with monkeypatch.context() as m:
        m.setattr(lc._Table, "__init__", open_between)
        with warnings.catch_warnings(record=True) as record:
            warnings.simplefilter("always")
            line = lc.fit_phase_domain_line(_table(FLAT3), 50.0)
    assert line.interpolation_doubt == 2e-3 and not line.within_rule
    assert ["more points per decade" in str(w.message) for w in record] == [True]
    # Z and Y per m given as per km: 1000 times faster than light; and the
    # two line modes 1.5 % faster, where the earth mode is still slower.
    f, z, y = lc._table_arrays(_table(FLAT3))
    delays = np.sort(np.sqrt(np.linalg.eigvals(y[-1] @ z[-1]) / 1.015**2 + 0j).imag / (2 * np.pi * f[-1])) * 299_792.458
    assert delays[1] < 0.99 and delays[2] > 1.0, delays
    for scale in (1e-3, 1 / 1.015):
        with warnings.catch_warnings(record=True) as record:
            warnings.simplefilter("always")
            lc.fit_phase_domain_line((f, z * scale, y * scale), 50.0)
        assert any("as fast as light" in str(w.message) for w in record), scale


def _exact_h(conductors, km, f, rho=100.0):
    """H of the exact line at `f`, from its impedance at s = j omega."""
    s = 2j * np.pi * f
    c = lc.line_constants(conductors, 50.0, rho, "complex_depth").capacitance_f_per_km
    lam, t = np.linalg.eig(s[:, None, None] * c @ ex.series_impedance(conductors, s, rho))
    return np.einsum("fij,fj,fjk->fik", t, np.exp(-np.sqrt(lam) * km), np.linalg.inv(t))


VERTICAL3 = [
    Conductor(1, 4.2, 38.0, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
    Conductor(2, 5.6, 29.5, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
    Conductor(3, 4.8, 21.0, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
    Conductor(0, 0.0, 47.0, 0.0065, 0.45),
]


@pytest.mark.parametrize("name, km, rho", [("vertical3", 1.0, 700.0), ("vertical3", 3.0, 700.0), ("double6", 1.0, 100.0)])
def test_no_group_is_faster_than_light(name, km, rho):
    # #380: the delays came out as 0.971, 0.990 and 0.974 length/c. That fits
    # the table to 1 MHz as well, but H was off by 0.89 to 1.03 above it.
    conductors = {"vertical3": VERTICAL3, "double6": DOUBLE6}[name]
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        line = lc.fit_phase_domain_line(_table(conductors, rho), km)
    light = km * 1e3 / 299_792_458.0
    # Two of them ask for 1e-4 less than length/c: with length/c itself no
    # candidate meets the rule.
    assert line.within_rule and min(line.travel_times_s) >= light * (1.0 - 1.001e-4)
    f = np.geomspace(1e6, 1e7, 200)
    assert np.max(np.abs(line.propagation_at(2j * np.pi * f) - _exact_h(conductors, km, f, rho))) < 0.1


def _largest_surge_error(line, conductors, km, rho, end=15e-6):
    """1.2/50 us behind 400 ohm on conductor 1, 400 ohm to ground at every
    other end: the largest difference at any instant between the fitted
    functions and the exact line, both by the same inversion, relative to the
    largest voltage of the node."""
    n = line.characteristic_admittance.constant.shape[0]
    slow, fast = 1 / 68.2e-6, 1 / 0.405e-6

    def terminations(s):
        j = np.zeros((len(s), 2 * n), complex)
        j[:, 0] = 1.037 * (1 / (s + slow) - 1 / (s + fast)) / 400.0
        return np.broadcast_to(np.eye(2 * n) / 400.0, (len(s), 2 * n, 2 * n)), j

    _, exact = ex.invert(lambda s: ex.exact_two_port(conductors, km, s, rho), n, terminations, end, 1e-8)
    _, fitted = ex.invert(line.admittance, n, terminations, end, 1e-8)
    return float((np.abs(fitted - exact).max(0) / np.abs(exact).max(0)).max())


SHORT3 = [
    Conductor(1, -4.9, 9.8, 0.0121, 0.05, bundle=4, bundle_spacing_m=0.4),
    Conductor(2, 0.0, 10.3, 0.0072, 0.15),
    Conductor(3, 6.4, 10.6, 0.0086, 0.24),
]


def test_a_fit_whose_correction_shorts_the_line_is_not_returned():
    # Three phases of 25 m over 2073 ohm m. No fit meets the rule, and every
    # one with 0.99 length/c or more needs a correction above 1e-3 of Yc once
    # the finer grid is looked at: the closest one asked for 1.1 times Yc
    # and put the voltages of a surge off by 11 times their size. A shorter
    # delay is then the last resort, never within the rule (9 % off on the
    # node of the least voltage).
    table = lc.frequency_table(SHORT3, lc.fit_frequencies(include=(50.0,), dc=True), 2073.0, "complex_depth")
    with pytest.warns(UserWarning, match=r"shortest delay 0\.9[5-8]\d* times length/c") as record:
        line = lc.fit_phase_domain_line(table, 0.025)
    assert not line.within_rule and min(line.travel_times_s) < 0.99 * 25.0 / 299_792_458.0
    assert line.correction_over_characteristic_admittance <= 1e-3
    assert not any("not usable" in str(w.message) for w in record)
    off = _largest_surge_error(line, SHORT3, 0.025, 2073.0)
    print(f"25 m: correction {line.correction_over_characteristic_admittance:.1e} of Yc, surge {100 * off:.2f} % off")
    assert off < 0.2


def test_the_correction_made_again_on_the_finer_grid_counts():
    # Three phases of 33 m (seed 903 of _random_line; rounded coordinates can
    # hide it), a table to 10 MHz. No fit meets the rule, for the trapped
    # charge. The closest one asks for little on the grid of the rule and
    # hundreds of times Yc once the points of the finer grid are added: the
    # limit of 1e-3 of Yc holds for the correction that is returned, not only
    # for the one before.
    def phase(k, x, y):
        return Conductor(k, x, y, 0.00923159918215897, 0.05501435587231038, bundle=2, bundle_spacing_m=0.4)

    conductors = [
        phase(1, -6.244445722482503, 17.437309345879992),
        phase(2, 0.32829158000827297, 16.95630293873881),
        phase(3, 6.06973279100107, 16.64244609017651),
        Conductor(0, 5.875647303308897, 26.79712920745149, 0.006, 0.6),
        Conductor(0, -3.1890645424271584, 24.713208979719134, 0.006, 0.6),
    ]
    f = lc.fit_frequencies(high_hz=1e7, include=(50.0,), dc=True)
    table = lc.frequency_table(conductors, f, 1000.0, "complex_depth")
    with pytest.warns(UserWarning, match="no fit of the line meets the rule") as record:
        line = lc.fit_phase_domain_line(table, 0.033)
    assert not line.within_rule
    assert line.correction_over_characteristic_admittance <= 1e-3
    assert not any("passivity correction of the fitted line" in str(w.message) for w in record)
    assert _largest_surge_error(line, conductors, 0.033, 1000.0) < 0.01


def test_a_correction_found_too_large_at_last_sends_the_search_on():
    # Three phases of 100 m, a table to 10 MHz: the first fit with length/c
    # meets the rule on its own grid, and asks for 78 times Yc on the finer
    # one. The next limit of the delay has one that meets it on both.
    conductors = [
        Conductor(1, -5.9, 14.1, 0.0119, 0.15),
        Conductor(2, 0.5, 11.9, 0.0119, 0.15),
        Conductor(3, 5.7, 11.6, 0.0119, 0.15),
        Conductor(0, 3.2, 22.5, 0.006, 0.6),
    ]
    f = lc.fit_frequencies(high_hz=1e7, include=(50.0,), dc=True)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        line = lc.fit_phase_domain_line(lc.frequency_table(conductors, f, 1000.0, "complex_depth"), 0.1)
    assert line.within_rule and min(line.travel_times_s) >= 0.99 * 100.0 / 299_792_458.0
    assert _largest_surge_error(line, conductors, 0.1, 1000.0) < 0.01


def test_a_delay_below_the_limit_is_never_within_the_rule(monkeypatch):
    # 3 phases of 1 km searched without a limit first: a fit with 0.971
    # length/c meets every number of the rule, and is outside it all the same.
    monkeypatch.setattr(lc, "_LEAST_DELAYS", (0.0, 0.99))
    with pytest.warns(UserWarning, match=r"shortest delay 0\.97\d* times length/c"):
        line = lc.fit_phase_domain_line(_table(VERTICAL3, 700.0), 1.0)
    assert not line.within_rule and line.propagation_error <= 1e-3 and line.trapped_charge.departure <= 1e-2
    assert line.correction_over_characteristic_admittance <= 1e-5 and line.two_port_error <= 3e-3


def test_a_line_without_a_usable_fit_says_so(monkeypatch):
    # With no correction allowed at all, none of the fits of a line that
    # misses the rule qualifies: the one with the least correction comes back
    # with a warning of its own.
    monkeypatch.setattr(lc, "_USABLE_CORRECTION", 0.0)
    with pytest.warns(UserWarning, match="passivity correction of the fitted line is .* not usable") as record:
        line = lc.fit_phase_domain_line(_table(FLAT3), 0.025, max_poles=10)
    assert not line.within_rule and 0.0 < line.correction_over_characteristic_admittance
    assert any("no fit of the line meets the rule" in str(w.message) for w in record)


def test_the_least_correction_of_all_is_the_one_of_the_finer_grid():
    # Three phases of 115 m (seed 905 of _random_line) without a usable fit:
    # the fit with the least correction is returned. The candidates of up to
    # 10 poles are among those of up to 14, so more poles cannot end with a
    # larger correction. Chosen by the grid of the rule alone they do: 1,400
    # times Yc instead of 3.
    def phase(k, x, y):
        return Conductor(k, x, y, 0.011084039550002962, 0.13039039176076975, bundle=4, bundle_spacing_m=0.4)

    conductors = [
        phase(1, -4.597484295068549, 16.557944452160168),
        phase(2, 0.10952008337197472, 17.520857373372564),
        phase(3, 4.410970379431394, 17.00616939797089),
        Conductor(0, 3.741314063342877, 23.90287078389441, 0.006, 0.6),
        Conductor(0, -4.0731502813685045, 23.783209059019075, 0.006, 0.6),
    ]
    added = {}
    for poles in (10, 14):
        with pytest.warns(UserWarning, match="passivity correction of the fitted line is .* not usable"):
            line = lc.fit_phase_domain_line(_table(conductors, 3000.0), 0.115, max_poles=poles)
        assert not line.within_rule
        added[poles] = line.correction_over_characteristic_admittance
    assert 1e-3 < added[14] <= added[10] * (1 + 1e-9)


def test_a_lightning_surge_induces_what_the_exact_line_does():
    # 1.2/50 us behind 400 ohm on conductor 1 of 3 phases of 1 km, 400 ohm to
    # ground at every other end. The induced voltage was 9 % off where the
    # wave arrives; conductor 1 itself by 1 %.
    km, rho, h, end = 1.0, 700.0, 1e-8, 20e-6
    line = lc.fit_phase_domain_line(_table(VERTICAL3, rho), km)
    slow, fast = 1 / 68.2e-6, 1 / 0.405e-6
    t = np.unique(np.concatenate([np.linspace(0.0, 5e-6, 1001), np.geomspace(5e-6, 2 * end, 500)]))
    wave = {"type": "table", "times_s": t.tolist(), "values": (1.037 * (np.exp(-slow * t) - np.exp(-fast * t))).tolist()}
    ends = _ends(3)
    components = [
        {"type": "voltage_source", "name": "E", "nodes": ["src", "gnd"], "waveform": wave},
        {"type": "resistor", "name": "RS", "nodes": ["src", "s1"], "resistance_ohm": 400.0},
        line.component("L", nodes=ends),
    ] + [
        {"type": "resistor", "name": "R" + n, "nodes": [n, "gnd"], "resistance_ohm": 400.0}
        for n in ends[0][1:] + ends[1]
    ]
    result = openkeito.run(_model(components, h, end, _voltages(3)))
    assert result.ok and not result.warnings, result.warnings
    v = np.array([result[f"V({e}{k})"] for e in "sr" for k in (1, 2, 3)]).T

    def terminations(s):
        j = np.zeros((len(s), 6), complex)
        j[:, 0] = 1.037 * (1 / (s + slow) - 1 / (s + fast)) / 400.0
        return np.broadcast_to(np.eye(6) / 400.0, (len(s), 6, 6)), j

    tr, vr = ex.invert(lambda s: ex.exact_two_port(VERTICAL3, km, s, rho), 3, terminations, end, h / 2)
    off = np.array([np.abs(v[:, k] - np.interp(result.time, tr, vr[:, k])).max() / np.abs(vr[:, k]).max() for k in range(6)])
    print("surge: largest difference %", np.round(100 * off, 2))
    assert off.max() < 0.02 and off[[0, 3]].max() < 0.005


def test_the_charging_error_chooses_among_fits_of_the_rule_and_does_not_judge():
    # Three phases of 1 km: the first fit that meets the rule has a charging
    # current 1.1 % off from the correction, the next one 0.4 %.
    f, z, y = lc._table_arrays(_table(FLAT3))
    line = _fit("flat3", 1.0)
    low = (f >= 5.0) & (f <= 1e3)
    s = 2j * np.pi * f[low]
    c = y[1].imag / (2 * np.pi * f[1])

    def opened(a, b):
        return a - b @ np.linalg.solve(a, b)

    # The exact two-port of the table, with the leakage of the fit.
    leaky = y[low] + 0.5 * (c + c.T) / line.leakage_time_constant_s
    lam, t = np.linalg.eig(leaky @ z[low])
    g, ti = np.sqrt(lam), np.linalg.inv(t)
    yc = np.einsum("fij,fj,fjk->fik", t, g, ti) @ np.linalg.inv(z[low])
    coth = np.einsum("fij,fj,fjk->fik", t, 1.0 / np.tanh(g), ti) @ yc
    csch = np.einsum("fij,fj,fjk->fik", t, 1.0 / np.sinh(g), ti) @ yc
    exact = opened(coth, -csch)
    norm = lambda m: np.linalg.norm(m, 2, axis=(1, 2))  # noqa: E731
    off = np.max(norm(opened(*line.admittance(s)) - exact) / norm(exact))
    assert line.charging_error == pytest.approx(off, rel=1e-3) and line.charging_error < 1e-2
    # 0.1 km of the same line: no fit of the rule brings it below 1 %. The
    # line meets the rule all the same, keeps its delay and gives no warning.
    line = _fit("flat3", 0.1)
    assert line.within_rule and line.charging_error > 1e-2
    # Without the correction there is nothing to choose.
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        bare = lc.fit_phase_domain_line((f, z, y), 1.0, enforce_passivity=False)
    assert bare.passivity_correction is None and bare.charging_error < 2e-3
    # A table without a point from 5 Hz to 1 kHz says nothing about it.
    sparse = np.flatnonzero((f < 5.0) | (f > 1e3))
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        line = lc.fit_phase_domain_line((f[sparse], z[sparse], y[sparse]), 1.0, fundamental_frequency_hz=None)
    assert math.isnan(line.charging_error)


def test_a_table_faster_than_light_does_not_meet_the_rule():
    # #368: one conductor of 5 km whose capacitance is changed so that its
    # wave takes 0.9899 and 0.9901 length/c at the highest frequency. Both are
    # fitted within every number of the rule.
    f, z, y = lc._table_arrays(_table([Conductor(1, 0.0, 14.0, 0.0125, 0.12)]))
    own = np.sqrt(z[-1, 0, 0] * y[-1, 0, 0]).imag / (2 * np.pi * f[-1]) * 299_792.458
    for wanted, warned in ((0.9901, False), (0.9899, True)):
        with warnings.catch_warnings(record=True) as record:
            warnings.simplefilter("always")
            line = lc.fit_phase_domain_line((f, z, y * (wanted / own) ** 2), 5.0)
        assert ["times as fast as light" in str(w.message) for w in record] == [True] * warned
        assert line.within_rule is not warned
        assert line.propagation_error <= 1e-3 and line.two_port_error <= 3e-3 and line.trapped_charge.departure <= 1e-2


def test_a_number_of_poles_that_cannot_be_solved_is_passed_over(monkeypatch):
    # 24 points do not determine 28 poles: the least squares of that candidate
    # stopped the fit of 500 km with 3 points per decade.
    f = lc.fit_frequencies(per_decade=3, include=(50.0,), dc=True)
    table = lc.frequency_table(FLAT3, f, 100.0, "complex_depth")
    with pytest.warns(UserWarning, match="no fit of the line meets the rule"):
        line = lc.fit_phase_domain_line(table, 500.0)
    assert not line.within_rule and 1e-3 < line.propagation_error < 1e-2

    def fails(*args):
        raise np.linalg.LinAlgError("SVD did not converge")

    # The same for Yc: what fewer poles gave stays.
    fit = lc._fit_characteristic_admittance
    with monkeypatch.context() as m:
        m.setattr(lc, "_fit_characteristic_admittance", lambda c, order: fit(c, order) if order == 8 else fails())
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            line = lc.fit_phase_domain_line(_table(FLAT3), 50.0)
    assert line.characteristic_admittance.order == 8 and line.characteristic_admittance_error > 5e-4
    # Where none can be solved, the error says what to do.
    for name in ("_Candidate", "_fit_characteristic_admittance"):
        with monkeypatch.context() as m:
            m.setattr(lc, name, fails)
            with pytest.raises(np.linalg.LinAlgError, match="24 points: they are too few.* more points per decade"):
                lc.fit_phase_domain_line(table, 500.0)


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
    # A line of the 60 random lines of the check of the fit (seeds 41 and 43):
    # 3 phases of 3.8 km over 3000 ohm m. With at most 12 poles per group,
    # too few for it, the closest fit loses 6.1 % more of a trapped charge
    # than the leakage. The fit comes back with a warning that gives the losses, and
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
        line = lc.fit_phase_domain_line(_table(conductors, rho), km, max_poles=12)
    assert not line.within_rule and 5e-2 < line.trapped_charge.departure < 7e-2
    assert line.trapped_charge.three_phase_percent > 3.2 and line.trapped_charge.all_equal_percent > 8.0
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
