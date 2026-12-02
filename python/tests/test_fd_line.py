"""The frequency-dependent line: vector fitting (openkeito.rational), the
fit of a line (openkeito.line_constants.fit_line) and the
``frequency_dependent_line`` against the frequency-domain solution.

The time-domain comparisons solve the same circuit in the frequency domain
at the points of a Fourier series of a long period (20 ms, up to 5 MHz,
with a Hann taper over the upper half) and transform back with an FFT:

* the "modal" solution uses the constant transformation of the fit and the
  exact modal Yc and A (no fit): what the line approximates with rational
  functions. #60 asks for 1 % of the source voltage within 1 ms after the
  arrival.
* the "phase-domain" solution uses the exact matrices (modes of Z Y at
  every frequency): its difference from the modal one is what a constant
  transformation leaves out. It is recorded, not required (#60).

Z and Y come from line_constants on a dense logarithmic grid (100 points
per decade) and are interpolated linearly in log f for the points of the
series.
"""

from __future__ import annotations

import math
import warnings
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import line_constants as lc
from openkeito import rational
from openkeito.line_constants import Conductor

FLAT = [
    Conductor(1, -5.0, 14.0, 0.0125, 0.12),
    Conductor(2, 0.0, 14.0, 0.0125, 0.12),
    Conductor(3, 5.0, 14.0, 0.0125, 0.12),
]
WIRE = Conductor(4, 0.0, 20.0, 0.0045, 0.9)
LINES = {
    "one conductor": [Conductor(1, 0.0, 14.0, 0.0125, 0.12)],
    "three untransposed": FLAT,
    "ground wire as a conductor": FLAT + [WIRE],
    "ground wire eliminated": FLAT + [Conductor(0, 0.0, 20.0, 0.0045, 0.9)],
}
LENGTH_KM = 50.0


@pytest.fixture(scope="module")
def fitted():
    """The fit of every line of LINES over the default band."""
    out = {}
    for name, conductors in LINES.items():
        table = lc.frequency_table(conductors, lc.fit_frequencies())
        with warnings.catch_warnings():
            warnings.simplefilter("error")
            out[name] = (table, lc.fit_line(table, LENGTH_KM))
    return out


# ------------------------------------------------------------ vector fitting


def test_vector_fitting_finds_the_poles_of_a_rational_function():
    s = 1j * 2 * np.pi * np.logspace(-1, 6, 71)
    true = rational.RationalFunction(
        2.0,
        np.array([-10.0, -1e3, -5e4 + 2e4j]),
        np.array([5.0, -300.0, 1e4 + 3e3j]),
    )
    fit = rational.vector_fit(s, true(s), 4)
    assert fit.order == 4
    assert np.allclose(sorted(fit.poles, key=abs), sorted(true.poles, key=abs), rtol=1e-10)
    assert np.max(np.abs(fit(s) - true(s))) < 1e-12 * np.max(np.abs(true(s)))
    # The JSON of a pair is [re, im] of the member with im > 0.
    j = fit.to_json("poles_per_s", "residues_per_s", "constant")
    pairs = [p for p in j["poles_per_s"] if isinstance(p, list)]
    assert len(pairs) == 1 and pairs[0][1] > 0


def test_the_order_is_the_smallest_within_the_tolerance():
    s = 1j * 2 * np.pi * np.logspace(-1, 6, 71)
    true = rational.RationalFunction(1.0, np.array([-30.0, -3e3, -3e5]), np.array([10.0, 2e3, -1e5]))

    def error(fit):
        return float(np.max(np.abs(fit(s) - true(s))))

    fit, e, ok = rational.fit_order(s, true(s), error, 1e-8, 10)
    assert ok and fit.order == 3 and e < 1e-8
    fit, e, ok = rational.fit_order(s, true(s), error, 1e-8, 2)
    assert not ok and fit.order <= 2 and e > 1e-8


# ----------------------------------------------------------------- the fit


def test_the_fits_are_within_the_tolerance_passive_and_close_at_50_hz(fitted):
    for name, (table, line) in fitted.items():
        assert line.within_tolerance, name
        for m in line.modes:
            assert m.characteristic_admittance_error <= 1e-3
            assert m.propagation_error <= 1e-3
            # The largest order of these lines is 16.
            assert m.characteristic_admittance.order <= 16 and m.propagation.order <= 16
            # The weight of the fundamental.
            assert m.characteristic_admittance_error_at_fundamental < 1e-6, name
            assert m.propagation_error_at_fundamental < 1e-6, name
            assert m.least_conductance_ratio > 0.5
            assert m.largest_propagation_magnitude < 1.0
            assert all(p.real < 0 for p in m.characteristic_admittance.poles)
            assert all(p.real < 0 for p in m.propagation.poles)
        if name == "one conductor":
            assert line.transform_error == 0.0


def test_the_fit_holds_between_the_points_of_the_table(fitted):
    # 40 points per decade, none of them a point of the fit: Yc within
    # 2e-3 (relative) and A within 2e-3.
    f = np.logspace(-0.95, 5.95, 277)
    s = 1j * 2 * np.pi * f
    for name in ("one conductor", "ground wire as a conductor"):
        table, line = fitted[name]
        between = lc.frequency_table(LINES[name], f)
        w = line.transform
        w_inv = np.linalg.inv(w)
        z = np.array([t.series_impedance_ohm_per_km for t in between])
        y = np.array([t.shunt_admittance_s_per_km for t in between])
        zm = np.einsum("ij,fjk,lk->fil", w, z, w)
        ym = np.einsum("ji,fjk,kl->fil", w_inv, y, w_inv)
        for k, m in enumerate(line.modes):
            yc = np.sqrt(ym[:, k, k] / zm[:, k, k])
            a = np.exp(-np.sqrt(zm[:, k, k] * ym[:, k, k]) * LENGTH_KM)
            e_yc = np.max(np.abs(m.characteristic_admittance(s) - yc) / np.abs(yc))
            e_a = np.max(np.abs(m.propagation(s) * np.exp(-s * m.travel_time_s) - a))
            assert e_yc < 2e-3 and e_a < 2e-3, (name, k, e_yc, e_a)


def test_the_weight_of_the_fundamental_costs_little_in_the_band():
    # Recorded in docs/python.md: without the weight the 50 Hz errors are
    # about 1e-5 to 3e-4; with it below 1e-6, and the largest error over the
    # band moves by less than 10 %.
    table = lc.frequency_table(FLAT + [WIRE], lc.fit_frequencies())
    plain = lc.fit_line(table, LENGTH_KM, fundamental_weight=1.0)
    weighted = lc.fit_line(table, LENGTH_KM)
    for p, w in zip(plain.modes, weighted.modes):
        assert w.characteristic_admittance_error_at_fundamental < 1e-6
        assert w.propagation_error_at_fundamental < 1e-6
        assert p.characteristic_admittance_error_at_fundamental > 1e-5
        assert w.characteristic_admittance_error < 1.1 * p.characteristic_admittance_error + 1e-5
        assert w.propagation_error <= 1e-3


def test_a_lossless_table_is_a_constant_and_a_delay():
    # A perfect earth, the internal inductance from the geometric mean
    # radius and the resistance taken out (a table of one's own): Yc = 1/Zc
    # and A = exp(-s tau) exactly, without poles.
    conductors = [Conductor(1, 0.0, 14.0, 0.0125, 0.1, gmr_m=0.0125 * math.exp(-0.25))]
    f = lc.fit_frequencies()
    table = lc.frequency_table(conductors, f, earth="perfect")
    z = np.array([1j * t.series_impedance_ohm_per_km.imag for t in table])
    y = np.array([t.shunt_admittance_s_per_km for t in table])
    line = lc.fit_line((f, z, y), LENGTH_KM)
    (m,) = line.modes
    assert m.characteristic_admittance.order == 0 and m.propagation.order == 0
    c = table[0].capacitance_f_per_km[0, 0]
    l = table[0].series_impedance_ohm_per_km[0, 0].imag / (2 * math.pi * table[0].frequency_hz)
    assert abs(m.characteristic_admittance.constant - math.sqrt(c / l)) < 1e-12 * math.sqrt(c / l)
    assert abs(m.propagation.constant - 1.0) < 1e-12
    assert abs(m.travel_time_s - LENGTH_KM * math.sqrt(l * c)) < 1e-12 * m.travel_time_s


def test_a_table_without_the_reference_or_the_fundamental_is_refused():
    table = lc.frequency_table(LINES["one conductor"], lc.fit_frequencies(include=()))
    with pytest.raises(ValueError, match="fit_frequencies"):
        lc.fit_line(table, LENGTH_KM)
    # Tables of one's own: (frequencies, Z, Y).
    f = lc.fit_frequencies()
    z = np.array([t.series_impedance_ohm_per_km for t in lc.frequency_table(FLAT, f)])
    y = np.array([t.shunt_admittance_s_per_km for t in lc.frequency_table(FLAT, f)])
    line = lc.fit_line((f, z, y), LENGTH_KM)
    assert len(line.modes) == 3 and line.within_tolerance


def test_too_few_poles_give_a_warning_and_the_validation_says_so_too():
    table = lc.frequency_table(LINES["one conductor"], lc.fit_frequencies())
    with pytest.warns(UserWarning, match="misses the tolerance"):
        line = lc.fit_line(table, LENGTH_KM, max_poles=3)
    model = _model(line.component("L", nodes=[["s"], ["r"]]), 1, 1e-6, 1e-4)
    codes = [d["code"] for d in openkeito.validate(model)["warnings"]]
    assert "W232" in codes


# ------------------------------------------------------------- the circuit

RS = 100.0
#: The inductance of the source: the front rises in about LS / (RS + Zc),
#: 4 us. A step behind a resistor alone reaches the far end of the line
#: modes as a front of well below a microsecond, which no time step of
#: 1 us follows (the travel times are interpolated between the steps).
LS = 2e-3
WIRE_FOOTING = 10.0
PULSE_S = 0.5e-3


def _model(line_component: dict, n: int, h: float, end: float, wire: int | None = None) -> dict:
    """A pulse of 1 V (0 after PULSE_S) behind RS and LS on conductor 1, the other
    conductors of the sending end through RS to gnd, the receiving end
    open; a ground wire (conductor `wire`) through WIRE_FOOTING to gnd at
    both ends."""
    components = [
        {"type": "voltage_source", "name": "E", "nodes": ["e", "gnd"],
         "waveform": {"type": "step", "time_s": PULSE_S, "before": 1.0, "after": 0.0}},
        {"type": "resistor", "name": "RS1", "nodes": ["e", "m"], "resistance_ohm": RS},
        {"type": "inductor", "name": "LS1", "nodes": ["m", "s1"], "inductance_h": LS},
    ]
    for k in range(2, n + 1):
        r = WIRE_FOOTING if k == wire else RS
        components.append({"type": "resistor", "name": f"RS{k}", "nodes": [f"s{k}", "gnd"], "resistance_ohm": r})
    if wire is not None:
        components.append({"type": "resistor", "name": "RW", "nodes": [f"r{wire}", "gnd"], "resistance_ohm": WIRE_FOOTING})
    components.append(line_component)
    return {
        "format": "openkeito-model",
        "version": "0.15",
        "simulation": {"time_step_s": h, "end_time_s": end},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": f"r{k}"} for k in range(1, n + 1)],
    }


def _terminations(n: int, wire: int | None, s: np.ndarray) -> tuple[np.ndarray, int]:
    """Admittances to gnd of the 2n nodes [s1..sn, r1..rn] at every point
    of `s`, and the node of the source."""
    g = np.zeros((len(s), 2 * n), complex)
    for k in range(1, n + 1):
        g[:, k - 1] = 1.0 / (WIRE_FOOTING if k == wire else RS)
    g[:, 0] = 1.0 / (RS + s * LS)
    if wire is not None:
        g[:, n + wire - 1] = 1.0 / WIRE_FOOTING
    return g, 0


def _dense_table(conductors, f):
    """Z and Y per km at the frequencies `f`, interpolated in log f from a
    grid of 100 points per decade."""
    grid = np.logspace(-3.0, math.log10(1.2 * f.max()), int(100 * (math.log10(1.2 * f.max()) + 3)) + 1)
    table = lc.frequency_table(conductors, grid)
    z = np.array([t.series_impedance_ohm_per_km for t in table])
    c = table[0].capacitance_f_per_km
    lf = np.log(np.clip(f, grid[0], grid[-1]))
    lg = np.log(grid)
    n = z.shape[1]
    out = np.empty((len(f), n, n), complex)
    for i in range(n):
        for j in range(n):
            r = np.interp(lf, lg, z[:, i, j].real)
            l = np.interp(lf, lg, z[:, i, j].imag / (2 * np.pi * grid))
            out[:, i, j] = r + 1j * 2 * np.pi * f * l
    y = 1j * 2 * np.pi * f[:, None, None] * c[None, :, :]
    return out, y


def _two_port(yc, a):
    """Y11 and Y12 of one mode."""
    d = 1.0 - a * a
    return yc * (1.0 + a * a) / d, -2.0 * yc * a / d


def _frequency_domain(conductors, line, n, wire, t, *, phase_domain=False, period=20e-3, top=5e6):
    """The receiving-end voltages at the times `t` (n x len(t))."""
    count = int(top * period)
    f = np.arange(count + 1) / period
    f[0] = 1e-3  # the mean, at a frequency low enough to be dc
    s = 2j * np.pi * f
    z, y = _dense_table(conductors, f)
    if phase_domain:
        # Modes of Z Y at every frequency: T_v^-1 Z Y T_v diagonal,
        # currents with T_i = T_v^-T.
        lam, tv = np.linalg.eig(z @ y)
        tv_inv = np.linalg.inv(tv)
        ti = np.transpose(tv_inv, (0, 2, 1))
        zm = np.einsum("fij,fjk,fkl->fil", tv_inv, z, ti)
        ym = np.einsum("fji,fjk,fkl->fil", ti, y, tv)
        left, right = ti, tv_inv
    else:
        w = line.transform
        w_inv = np.linalg.inv(w)
        zm = np.einsum("ij,fjk,lk->fil", w, z, w)
        ym = np.einsum("ji,fjk,kl->fil", w_inv, y, w_inv)
        left = np.broadcast_to(w.T, (len(f), n, n))
        right = np.broadcast_to(w, (len(f), n, n))
    zk = np.einsum("fkk->fk", zm)
    yk = np.einsum("fkk->fk", ym)
    yc = np.sqrt(yk / zk)
    yc = np.where(yc.real < 0, -yc, yc)
    gamma = np.sqrt(zk * yk)
    gamma = np.where(gamma.real < 0, -gamma, gamma)
    a = np.exp(-gamma * LENGTH_KM)
    y11, y12 = _two_port(yc, a)
    y11 = np.einsum("fij,fj,fjk->fik", left, y11, right)
    y12 = np.einsum("fij,fj,fjk->fik", left, y12, right)
    big = np.zeros((len(f), 2 * n, 2 * n), complex)
    big[:, :n, :n] = y11
    big[:, n:, n:] = y11
    big[:, :n, n:] = y12
    big[:, n:, :n] = y12
    g, source = _terminations(n, wire, s)
    idx = np.arange(2 * n)
    big[:, idx, idx] += g
    e = np.where(f > 1e-2, (1.0 - np.exp(-s * PULSE_S)) / s, PULSE_S)
    rhs = np.zeros((len(f), 2 * n), complex)
    rhs[:, source] = e / (RS + s * LS)
    v = np.linalg.solve(big, rhs[:, :, None])[:, n:, 0]
    taper = np.where(f < top / 2, 1.0, 0.5 * (1.0 + np.cos(np.pi * (f - top / 2) / (top / 2))))
    v = v * taper[:, None]
    # x(t) = (1/P) sum_k V_k e^{j w_k t} over k = -count..count: an inverse
    # real FFT of 2 count points (spacing period / (2 count)).
    x = np.fft.irfft(v, n=2 * count, axis=0) * (2 * count) / period
    grid = np.arange(2 * count) * period / (2 * count)
    return np.array([np.interp(t, grid, x[:, k]) for k in range(n)])


CASES = {
    # name: (number of conductors of the line, the ground wire among them)
    "one conductor": (1, None),
    "three untransposed": (3, None),
    "ground wire as a conductor": (4, 4),
    "ground wire eliminated": (3, None),
}


@pytest.mark.parametrize("name", list(CASES))
def test_energizing_an_open_line_follows_the_frequency_domain_solution(fitted, name):
    n, wire = CASES[name]
    table, line = fitted[name]
    h = 1e-6
    component = line.component("L", nodes=[[f"s{k}" for k in range(1, n + 1)], [f"r{k}" for k in range(1, n + 1)]])
    model = _model(component, n, h, 1.5e-3, wire)
    result = openkeito.run(model)
    assert result.ok and not result.warnings, result.warnings
    lines = result.summary["frequency_dependent_lines"]
    assert lines[0]["name"] == "L" and len(lines[0]["travel_times_s"]) == n
    t = result.time
    tau = min(m.travel_time_s for m in line.modes)
    window = (t >= tau) & (t <= tau + 1e-3)
    got = np.array([result[f"V(r{k})"] for k in range(1, n + 1)])
    modal = _frequency_domain(LINES[name], line, n, wire, t)
    error = np.max(np.abs(got - modal)[:, window])
    assert error < 1e-2, (name, error)
    record = {"error": error}
    if n > 1:
        exact = _frequency_domain(LINES[name], line, n, wire, t, phase_domain=True)
        record["constant_transformation"] = np.max(np.abs(exact - modal)[:, window])
        record["exact"] = np.max(np.abs(got - exact)[:, window])
    print(name, {k: f"{v:.2e}" for k, v in record.items()}, f"transform_error {line.transform_error:.3f}")


def test_the_example_shows_what_the_constant_parameters_miss():
    # examples/frequency_dependent_line.json: a front rising in about 1 us
    # on phase a of the frequency-dependent line (LFD) and of the same line
    # with its constant parameters at 50 Hz (LCP). The constant line brings
    # the wave later (its earth mode has the slower velocity of 50 Hz) and
    # keeps the front steeper and higher.
    path = Path(__file__).resolve().parents[2] / "examples" / "frequency_dependent_line.json"
    result = openkeito.run(path)
    assert result.ok and not result.warnings, result.warnings
    t = result.time
    fd, cp = result["V(f2.a)"], result["V(c2.a)"]

    def first(v, level):
        return t[np.argmax(v >= level * v.max())]

    assert 1.6 < fd.max() < 1.7 and 1.75 < cp.max() < 1.85, (fd.max(), cp.max())
    assert first(cp, 0.1) - first(fd, 0.1) > 2e-6
    # The coupled phase b first swings negative on the frequency-dependent
    # line as its modes arrive apart.
    assert result["V(f2.b)"].min() < -0.4
    (line,) = result.summary["frequency_dependent_lines"]
    assert line["name"] == "LFD" and max(line["fit"]["propagation_error"]) <= 1e-3
