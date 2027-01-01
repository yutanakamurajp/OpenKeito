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


# ------------------------------------------- between the points of the table


def _short_line(length_m: float, corner_hz: float = 3e8, r_ohm_per_km: float = 0.05):
    """One conductor from formulas (#340): Yc = 1/400 S and A = the delay
    length/c, a first-order fall at `corner_hz` and a small loss. Returns
    the table (Z, Y per km) and the exact A, as functions of f."""

    def gamma(f):
        s, km = 2j * np.pi * f, length_m / 1e3
        loss = r_ohm_per_km * km * np.sqrt(1 + f / 1e3) / 800.0
        return (s * length_m / 299_792_458.0 + np.log(1 + s / (2 * np.pi * corner_hz)) + loss) / km

    def table(f):
        return f, (gamma(f) * 400.0).reshape(-1, 1, 1), (gamma(f) / 400.0).reshape(-1, 1, 1)

    return table, lambda f: np.exp(-gamma(f) * length_m / 1e3)


def _error_of_a(mode, exact, f):
    s = 2j * np.pi * f
    return np.max(np.abs(mode.propagation(s) * np.exp(-s * mode.travel_time_s) - exact(f)))


@pytest.mark.parametrize("per_decade", [10, 40])
@pytest.mark.parametrize("high_hz, length_m", [(1e8, 80.0), (3e7, 150.0), (3e7, 300.0)])
def test_a_short_line_is_fitted_between_the_points_too(high_hz, length_m, per_decade):
    # #340: with 10 points per decade the fits met 1e-3 at the points and
    # were off by 0.36 to 3.0 between them, with |A| up to 3.6.
    table, exact = _short_line(length_m)
    f = lc.fit_frequencies(high_hz=high_hz, per_decade=per_decade)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        (m,) = lc.fit_line(table(f), length_m / 1e3).modes
    error = _error_of_a(m, exact, np.geomspace(f[0], f[-1], 20001))
    assert error < 1.05e-3
    # The record is the error over the band, not only at the points.
    assert abs(m.propagation_error - error) < 5e-5
    assert m.interpolation_doubt < 1e-4


def test_no_wave_is_faster_than_light():
    # A delay below length/c fits the band of a short overhead line too and
    # goes wrong above it: up to 0.69 on 300 m to 10 MHz.
    conductors = [Conductor(1, 0.0, 15.0, 0.0125, 0.1)]
    high, km = 1e7, 0.3
    f = lc.fit_frequencies(high_hz=high, per_decade=40)
    (m,) = lc.fit_line(lc.frequency_table(conductors, f), km).modes
    assert m.travel_time_s >= km * 1e3 / 299_792_458.0 * (1.0 - 1.1e-5)
    above = np.geomspace(high, 10 * high, 200)

    def exact(f):
        t = lc.frequency_table(conductors, f)
        z = np.array([q.series_impedance_ohm_per_km[0, 0] for q in t])
        y = np.array([q.shunt_admittance_s_per_km[0, 0] for q in t])
        return np.exp(-np.sqrt(z * y) * km)

    assert _error_of_a(m, exact, above) < 0.15


def test_a_delay_a_little_below_length_over_c_is_taken_when_it_meets_the_tolerance():
    # The formula has a loss that rises with the frequency and turns no
    # phase: no fit with length/c or more meets the tolerance (1.7e-3 with
    # 30 poles).
    table, exact = _short_line(300.0)
    f = lc.fit_frequencies(high_hz=1e8, per_decade=20)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        line = lc.fit_line(table(f), 0.3)
    light = 300.0 / 299_792_458.0
    assert line.within_tolerance and line.modes[0].largest_propagation_magnitude <= 1.0
    assert light * (1.0 - 1e-3) < line.modes[0].travel_time_s < light


def test_no_more_is_taken_off_the_delay_than_the_tolerance_asks():
    # The search below length/c starts there, not at the phase delay of the
    # table (which gave 0.9995 length/c here), and the first that meets the
    # tolerance is 3e-5 below.
    light = 300.0 / 299_792_458.0
    table, _ = _short_line(300.0)
    (m,) = lc.fit_line(table(lc.fit_frequencies(high_hz=1e8, per_decade=20)), 0.3).modes
    assert light * (1.0 - 1e-4) < m.travel_time_s < light and m.propagation_error <= 1e-3
    # Nor more than 1 %: with ten times the loss 3 % would meet the
    # tolerance, and the fit with length/c or more is returned with a warning.
    table, _ = _short_line(100.0, corner_hz=1e8, r_ohm_per_km=0.5)
    with pytest.warns(UserWarning, match="misses the tolerance"):
        line = lc.fit_line(table(lc.fit_frequencies(high_hz=3e7, per_decade=20)), 0.1)
    assert line.modes[0].travel_time_s >= 100.0 / 299_792_458.0 * (1.0 - 1e-9) and not line.within_tolerance


def _digits(x, n):
    """The real and imaginary parts of `x` to `n` significant digits."""
    scale = 10.0 ** (n - 1 - np.floor(np.log10(np.abs(x))))
    return np.round(x * scale) / scale


@pytest.mark.parametrize("km, digits", [(1.0, 4), (50.0, 5)])
def test_a_rounded_table_does_not_shorten_the_delay(km, digits):
    # The rounding alone puts the fits of this line outside the tolerance. A
    # delay of 0.8 length/c met it on the 1 km, with an error of 1.3 above the
    # band; 0.998 length/c did not on the 50 km and was off by 0.56 there.
    def table(f):
        t = lc.frequency_table(FLAT + [Conductor(0, 0.0, 20.0, 0.0045, 0.9)], f)
        return (
            np.array([q.series_impedance_ohm_per_km for q in t]),
            np.array([q.shunt_admittance_s_per_km for q in t]),
        )

    f = lc.fit_frequencies()
    z, y = table(f)
    with pytest.warns(UserWarning, match="more digits"):
        line = lc.fit_line((f, _digits(z.real, digits) + 1j * _digits(z.imag, digits), 1j * _digits(y.imag, digits)), km)
    light = km * 1e3 / 299_792_458.0
    assert min(m.travel_time_s for m in line.modes) >= 0.99 * light * (1.0 - 1e-9)
    if km == 50.0:
        # None within 1 % meets the tolerance: the fit with length/c or more.
        assert min(m.travel_time_s for m in line.modes) >= light * (1.0 - 1e-9) and not line.within_tolerance
        above = np.geomspace(1e6, 1e7, 100)
        z, y = table(above)
        w = line.transform
        zk = np.einsum("ij,fjk,ik->fi", w, z, w)
        yk = np.einsum("ji,fjk,ki->fi", np.linalg.inv(w), y, np.linalg.inv(w))
        a = np.exp(-np.sqrt(zk * yk) * km)
        assert max(_error_of_a(m, lambda _, k=k: a[:, k], above) for k, m in enumerate(line.modes)) < 0.3


@pytest.mark.parametrize("high_hz", [1e6, 1e7, 1e8])
@pytest.mark.parametrize("km", [0.08, 1.0, 50.0])
def test_a_line_without_losses_is_a_delay_whatever_the_rounding(km, high_hz):
    # L C = 1/c^2: A is exp(-s length/c) and |A| = 1 up to rounding (1e-14
    # above 1 on some of them, which counted as not passive).
    f = lc.fit_frequencies(high_hz=high_hz)
    l, w = 1.4e-3, 2 * np.pi * f
    z = (1j * w * l).reshape(-1, 1, 1)
    y = (1j * w * (1e3 / 299_792_458.0) ** 2 / l).reshape(-1, 1, 1)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        (m,) = lc.fit_line((f, z, y), km).modes
    assert m.propagation.order == 0 and abs(m.propagation.constant - 1.0) < 1e-9
    assert m.travel_time_s == pytest.approx(km * 1e3 / 299_792_458.0, rel=1e-12)


def test_a_wave_faster_than_light_gives_a_warning():
    # Z and Y per m given as per km: the delay is 1000 times too short, and
    # fits. A line without losses 0.5 % too fast is within what rounded
    # constants can do.
    f = lc.fit_frequencies()
    t = lc.frequency_table(LINES["one conductor"], f)
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t])
    with pytest.warns(UserWarning, match="as fast as light"):
        lc.fit_line((f, z / 1e3, y / 1e3), 1.0)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        s, l = 2j * np.pi * f, 1.4e-3
        c = 0.99 * (1e3 / 299_792_458.0) ** 2 / l
        (m,) = lc.fit_line((f, (s * l).reshape(-1, 1, 1), (s * c).reshape(-1, 1, 1)), 1.0).modes
    assert m.travel_time_s == pytest.approx(math.sqrt(0.99) * 1e3 / 299_792_458.0, rel=1e-12)


def _lossless(f, speed):
    """1.4 mH/km without losses, its wave `speed` times as fast as light."""
    s, l = 2j * np.pi * f, 1.4e-3
    return f, (s * l).reshape(-1, 1, 1), (s * (1e3 / (speed * 299_792_458.0)) ** 2 / l).reshape(-1, 1, 1)


@pytest.mark.parametrize("max_poles", [0, 30])
def test_a_table_faster_than_light_is_not_within_the_tolerance(max_poles):
    # #368: Yc is constant and A a delay of 0.98 length/c, both followed to
    # rounding. The fit is what the table asks for and is returned as it is,
    # but it is no line: a warning, and not within the tolerance.
    with pytest.warns(UserWarning, match="1.02 times as fast as light"):
        line = lc.fit_line(_lossless(lc.fit_frequencies(), 1 / 0.98), 1.0, max_poles=max_poles)
    (m,) = line.modes
    assert m.travel_time_s == pytest.approx(3.268928133e-6, rel=1e-9)
    assert m.propagation.order == 0 and m.propagation_error < 1e-12 and m.characteristic_admittance_error < 1e-12
    assert not line.within_tolerance
    c = line.component("L", nodes=[["a"], ["b"]])
    assert c["modes"][0]["travel_time_s"] == m.travel_time_s
    # The JSON does not say so: its record is of the errors (W232).
    assert max(c["fit"]["propagation_error"] + c["fit"]["characteristic_admittance_error"]) < 1e-12


def test_a_delay_counts_as_too_short_from_one_per_cent_below_length_over_c():
    f = lc.fit_frequencies()
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        assert lc.fit_line(_lossless(f, 1 / 0.9901), 1.0).within_tolerance
    with pytest.warns(UserWarning, match="as fast as light"):
        assert not lc.fit_line(_lossless(f, 1 / 0.9899), 1.0).within_tolerance
    # The search below length/c ends at 1 %, which still counts.
    assert not lc._too_fast(0.3 * 1e3 / 299_792_458.0 * (1.0 - lc._BELOW_LIGHT[-1]), 0.3)


def test_the_delay_of_the_fit_decides_and_not_that_of_the_table():
    # An overhead line of 1 km whose capacitance is 4 % too small: at 1 MHz
    # its wave is slower than 1.01 times light, but the fit takes 0.981
    # length/c, which had no warning.
    f = lc.fit_frequencies()
    t = lc.frequency_table([Conductor(1, 0.0, 15.0, 0.0125, 0.1)], f, 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t]) / 1.02**2
    light = 1e3 / 299_792_458.0
    assert np.sqrt(z[-1, 0, 0] * y[-1, 0, 0]).imag / (2 * np.pi * f[-1]) > 0.99 * light
    with pytest.warns(UserWarning, match="the delay of the fit is that of a wave 1.019 times as fast as light"):
        line = lc.fit_line((f, z, y), 1.0)
    assert line.modes[0].travel_time_s < 0.985 * light and line.modes[0].propagation_error <= 1e-3
    assert not line.within_tolerance


def _cable(f):
    """A coaxial cable per km: a copper core of 15 mm, insulation of a
    constant permittivity 3 and loss angle 1e-3 to 30 mm, a lead sheath of
    2 mm held at earth. The delay is 1.7 times length/c, so the bound at
    length/c says nothing here."""
    s, a, b = 2j * np.pi * f, 0.015, 0.030
    core = np.array([lc.internal_impedance(x, a, 1.7e-5 / (np.pi * a * a)) for x in f]) / 1e3
    ms = np.sqrt(s * lc.MU0 / 2.2e-7)
    z = core + 2.2e-7 * ms / (2 * np.pi * b) / np.tanh(ms * 0.002) + s * lc.MU0 / (2 * np.pi) * math.log(b / a)
    y = s * 3.0 * (1 - 1e-3j) * 2 * np.pi * lc.EPS0 / math.log(b / a)
    return f, 1e3 * z.reshape(-1, 1, 1), 1e3 * y.reshape(-1, 1, 1)


def test_a_cable_is_judged_between_the_points_too():
    # 1 km to 1 MHz with 10 points per decade: the fit met 1e-3 at the
    # points and was off by 3.8e-3 between them, without a warning.
    f = lc.fit_frequencies(high_hz=1e6)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        (m,) = lc.fit_line(_cable(f), 1.0).modes

    def exact(q):
        _, z, y = _cable(q)
        return np.exp(-np.sqrt(z * y))[:, 0, 0]

    error = _error_of_a(m, exact, np.geomspace(1e3, 1e6, 2001))
    assert error < 1.05e-3 and error < 1.05 * m.propagation_error
    # So is Yc: its record is not only the error at the points.
    _, z, y = _cable(f)
    yc = np.sqrt(y / z)[:, 0, 0]
    at_points = np.max(np.abs(m.characteristic_admittance(2j * np.pi * f) / yc - 1.0))
    assert m.characteristic_admittance_error > 1.001 * at_points


def test_the_record_of_a_fit_outside_the_tolerance_is_its_error():
    # 1 km of the cable to 10 MHz: no fit follows its constant loss angle. The
    # record, which W232 reads, is the error over the band (2.3e-3), not the
    # tolerance and not the error at the points (8 % less).
    f = lc.fit_frequencies(high_hz=1e7, per_decade=20)
    with pytest.warns(UserWarning, match="misses the tolerance"):
        line = lc.fit_line(_cable(f), 1.0)
    (m,) = line.modes

    def exact(q):
        _, z, y = _cable(q)
        return np.exp(-np.sqrt(z * y))[:, 0, 0]

    error = _error_of_a(m, exact, np.geomspace(f[0], f[-1], 20001))
    assert not line.within_tolerance and error > 2e-3
    assert _error_of_a(m, exact, f) < 0.95 * error
    assert m.propagation_error == pytest.approx(error, rel=1e-2)
    assert line.component("L", nodes=[["a"], ["b"]])["fit"]["propagation_error"] == [m.propagation_error]


def test_an_order_above_one_in_magnitude_is_passed_over():
    # 100 m of the cable: the 14 poles that meet the tolerance first are 6.5
    # in |A| above the band, 17 are not.
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        (mode,) = lc.fit_line(_cable(lc.fit_frequencies(high_hz=1e6)), 0.1).modes
    assert mode.largest_propagation_magnitude <= 1.0 and mode.propagation_error <= 1e-3


def test_the_check_is_as_fine_as_the_search_of_the_delay_asks():
    # Two delays 2 us apart turn against each other once in 500 kHz: at least
    # 16 points in it, and 4 in every interval. A search over 1 s would ask
    # for 1.6e7 points; it gets about 1e5.
    f = np.array([1.0, 2.0, 1e6, 2e6])
    q = lc._points_between(f, 2e-6)
    count = np.histogram(q, f)[0]
    assert list(count) == [4, 32, 32] and np.all(np.diff(q) > 0)
    assert 0.99e5 < len(lc._points_between(f, 1.0)) < 1.01e5
    # Around a pole at -10 + 1000j rad/s: its middle and both flanks.
    near = lc._around_poles(np.array([-10.0 + 1000j, -5.0 + 0j]), 1.0, 1e6) * 2 * np.pi
    assert near.min() < 995.0 and near.max() > 1005.0 and np.any(np.abs(near - 1000.0) < 1e-6)


def test_the_check_finds_a_peak_between_the_points():
    # A pair of poles of 0.02 % damping between two points of the table: a
    # grid of any density made beforehand can miss it, the check looks at
    # the poles.
    table, exact = _short_line(80.0)
    f, z, y = table(lc.fit_frequencies(high_hz=1e8))
    between = lc._ModeBetween(f, z[:, 0, 0], y[:, 0, 0], 0.08, 0.0)
    w = 2 * np.pi * 7.3e6
    peak = rational.RationalFunction(0.0, np.array([complex(-2e-4 * w, w)]), np.array([1e-5 * w + 0j]))
    a = exact(f)
    grid_s, _, grid_a, _, _ = between.grid
    s = 2j * np.pi * f

    class Fit:
        poles = peak.poles

        def __call__(self, q):
            return exact(np.asarray(q).imag / (2 * np.pi)) + peak(q)

    assert np.max(np.abs(Fit()(s) - a)) < 2e-4 and np.max(np.abs(Fit()(grid_s) - grid_a)) < 2e-3
    assert between.a_error(Fit(), 0.0) > 4e-2


def test_points_too_close_together_count_as_one_between_the_points():
    # 50 Hz beside 50.12 Hz of the grid: the interpolation leaves one out, and
    # one of three, but no end, no 60 Hz (0.28 of the gaps beside it from
    # 63.1 Hz) and nothing of a part of the table that is finer throughout.
    grid = lc.fit_frequencies(include=())

    def left_out(*more):
        f = np.sort(np.append(grid, more))
        return list(np.delete(f, lc._spread(np.log(f))))

    # 48.5 Hz is 0.17 of the gap beside it from 50.12 Hz.
    assert left_out(50.0) == [50.0] and left_out(48.5) == [48.5] and left_out(60.0) == []
    assert left_out(49.9, 50.0, 50.05) == [49.9, 50.0, 50.05]
    assert left_out(0.1001, 0.999e6) == [0.1001, 0.999e6]
    finer = np.append(grid[grid < 0.99e5], np.geomspace(1e5, 1e6, 200))
    assert len(lc._spread(np.log(finer))) == len(finer)
    assert list(lc._spread(np.array([0.0, 1e-3]))) == [0, 1]


def test_a_rounded_point_beside_another_does_not_raise_the_errors():
    # Three phases of 1 km over 700 ohm m, four digits: interpolated through
    # 50 and 50.12 Hz the rounding stood 46 times larger beside them, and the
    # record of Yc was 3.6e-3 where the fit is off by 9.5e-4.
    conductors = [
        Conductor(1, 4.2, 38.0, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
        Conductor(2, 5.6, 29.5, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
        Conductor(3, 4.8, 21.0, 0.0112, 0.075, bundle=2, bundle_spacing_m=0.45),
        Conductor(0, 0.0, 47.0, 0.0065, 0.45),
    ]

    def table(f):
        t = lc.frequency_table(conductors, f, 700.0, "complex_depth")
        return (
            np.array([q.series_impedance_ohm_per_km for q in t]),
            np.array([q.shunt_admittance_s_per_km for q in t]),
        )

    f = lc.fit_frequencies()
    z, y = table(f)
    line = lc.fit_line((f, _digits(z.real, 4) + 1j * _digits(z.imag, 4), 1j * _digits(y.imag, 4)), 1.0)
    q = np.geomspace(0.1, 1e6, 701)
    z, y = table(q)
    w = line.transform
    zk = np.einsum("ij,fjk,ik->fi", w, z, w)
    yk = np.einsum("ji,fjk,ki->fi", np.linalg.inv(w), y, np.linalg.inv(w))
    yc = np.sqrt(yk / zk)
    error = max(np.max(np.abs(m.characteristic_admittance(2j * np.pi * q) / yc[:, k] - 1.0)) for k, m in enumerate(line.modes))
    assert error < 1.05e-3
    assert max(m.characteristic_admittance_error for m in line.modes) < 1.2 * error


def test_a_table_too_coarse_to_say_gives_a_warning():
    # Three points per decade to 100 MHz leave the phase of 1 km open by more
    # than the tolerance between them.
    table, exact = _short_line(1000.0)
    f = lc.fit_frequencies(high_hz=1e8, per_decade=3)
    with pytest.warns(UserWarning, match="more points per decade"):
        line = lc.fit_line(table(f), 1.0)
    assert line.modes[0].interpolation_doubt > 1e-3 and not line.within_tolerance
    # What the table leaves open is not held against a fit (here A itself),
    # and is enough alone to put a line outside the tolerance.
    f, z, y = table(f)
    between = lc._ModeBetween(f, z[:, 0, 0], y[:, 0, 0], 1.0, 0.0)

    class Exact:
        poles = np.zeros(0, complex)

        def __call__(self, s):
            return exact(s.imag / (2 * np.pi))

    s, _, a, _, _ = between.grid
    assert np.max(np.abs(Exact()(s) - a)) > 1e-4 > 1e-5 > between.a_error(Exact(), 0.0)
    (mode,) = line.modes
    mode.propagation_error = mode.characteristic_admittance_error = 0.0
    assert not line.within_tolerance
    mode.interpolation_doubt = 0.0
    assert line.within_tolerance


def _in_modes(w, z, y):
    w_inv = np.linalg.inv(w)
    return np.einsum("ij,fjk,ik->fi", w, z, w), np.einsum("ji,fjk,ki->fi", w_inv, y, w_inv)


def _error_of_yc(line, f, z, y):
    """The error of Yc of every mode (F x N) against the table f, Z, Y."""
    zk, yk = _in_modes(line.transform, z, y)
    exact = np.sqrt(yk / zk)
    fit = np.stack([m.characteristic_admittance(2j * np.pi * f) for m in line.modes], axis=1)
    return np.abs(fit - exact) / np.abs(exact)


def _kinked(kind):
    """The three conductors from 0.1 Hz to 10 MHz, and the same with numbers
    that are off below 6 Hz only: (f, Z, Y) twice."""
    f = lc.fit_frequencies(high_hz=1e7)
    table = lc.frequency_table(FLAT, f)
    z = np.array([t.series_impedance_ohm_per_km for t in table])
    y = np.array([t.shunt_admittance_s_per_km for t in table])
    off = np.ones(len(f))
    if kind == "step":
        off[f < 6.0] = 1.05
    elif kind == "noise":
        off[f < 6.0] += 3e-3 * np.random.default_rng(440).standard_normal(int(np.sum(f < 6.0)))
    return (f, z, y), (f, z * off[:, None, None], y)


@pytest.mark.parametrize("kind", ["step", "noise"])
def test_a_kink_at_low_frequencies_does_not_spoil_the_high_ones(kind):
    """The largest error of every order is that of the kink, so it does not
    choose the order (#440): away from the kink Yc keeps the tolerance."""
    (f, z, y), kinked = _kinked(kind)
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line(kinked, 1.0)
    assert _error_of_yc(line, f, z, y)[f > 20.0].max() < 1.05e-3
    for m in line.modes:
        assert m.characteristic_admittance_error > line.tolerance
        bands, _ = m.rough_bands_hz
        assert bands[0][0] < 6.0 < bands[-1][1] < 16.0
        assert m.errors_away[0] <= 5.0 * line.tolerance
        assert m.least_conductance_ratio > 0.0
    assert not line.within_tolerance
    assert any("is not smooth" in str(c.message) for c in caught)


@pytest.mark.parametrize("max_poles", [4, 30])
def test_a_smooth_table_has_no_second_attempt(monkeypatch, max_poles):
    """Whether its fit meets the tolerance (30 poles) or not (4)."""

    def never(*_):
        raise AssertionError("a smooth table was taken for a rough one")

    monkeypatch.setattr(lc, "_second_choice", never)
    smooth, _ = _kinked("step")
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        line = lc.fit_line(smooth, 1.0, max_poles=max_poles)
    assert line.within_tolerance == (max_poles == 30)
    assert all(m.rough_bands_hz == ([], []) and m.errors_away == (None, None) for m in line.modes)


@pytest.mark.parametrize("max_poles", [4, 8])
def test_too_few_poles_for_a_smooth_table_are_not_taken_for_a_kink(monkeypatch, max_poles):
    """With 7 points per decade some points of a smooth table lie off the curve
    through their neighbours by a little over 1e-4. The fit is off by far more
    than that explains: it lacks poles, and the first choice stays."""

    def never(*_):
        raise AssertionError("a smooth table was taken for a rough one")

    monkeypatch.setattr(lc, "_second_choice", never)
    seen = []
    roughness = lc._ModeBetween._roughness
    monkeypatch.setattr(lc._ModeBetween, "_roughness", lambda *a: seen.append(roughness(*a)) or seen[-1])
    f = lc.fit_frequencies(high_hz=1e6, per_decade=7)
    table = lc.frequency_table(LINES["ground wire eliminated"], f, 100.0, "complex_depth")
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line(table, 1.0, max_poles=max_poles)
    assert seen[0][:, 0].max() > lc._ROUGH * line.tolerance
    assert line.modes[0].characteristic_admittance_error > line.tolerance
    assert all(m.rough_bands_hz[0] == [] for m in line.modes)
    assert not any("Yc of the table is not smooth" in str(c.message) for c in caught)


@pytest.mark.parametrize("fundamental", [50.0, 60.0])
@pytest.mark.parametrize("edge", [0.7, 1.1])
def test_the_second_choice_keeps_the_weight_of_the_fundamental(fundamental, edge):
    """A leakage of 5 % below `edge` times the fundamental. Yc there is that of
    the line without the fault where its point is right (0.7), and that of the
    table where it is not (1.1). The first choice is off by 1.1e-5 at most."""
    f = lc.fit_frequencies(high_hz=1e7, include=(fundamental, 1e4))
    t = lc.frequency_table(FLAT, f, 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t])
    low = f < edge * fundamental
    off = y.copy()
    off[low] += 0.05 * np.abs(y[low].imag).max() * np.eye(3)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        line = lc.fit_line((f, z, off), 1.0, fundamental_frequency_hz=fundamental)
    k = int(np.argmin(abs(f - fundamental)))
    assert any(m.rough_bands_hz[0] for m in line.modes)
    assert _error_of_yc(line, f, z, y if edge < 1.0 else off)[k].max() < 2e-5


@pytest.mark.parametrize("fault, meets", [(2.2e-3, True), (4e-3, False)])
def test_the_warning_of_a_rough_part_agrees_with_within_tolerance(monkeypatch, fault, meets):
    """Z of a line of one conductor off between 200 Hz and 1 kHz. Both tables
    are fitted a second time; when that fit meets the tolerance nothing is said,
    as of a first one that does, and when it does not the stretch is named."""
    chosen = []
    choice = lc._second_choice
    monkeypatch.setattr(lc, "_second_choice", lambda *a: chosen.append(choice(*a)) or chosen[-1])
    f = lc.fit_frequencies(high_hz=1e7)
    t = lc.frequency_table([lc.Conductor(1, 0.0, 12.0, 0.007, 0.18)], f, 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t])
    z = z * np.where((f > 200.0) & (f < 1e3), 1.0 + fault, 1.0)[:, None, None]
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line((f, z, y), 0.1)
    (m,) = line.modes
    assert chosen and m.characteristic_admittance is chosen[-1]
    assert (_error_of_yc(line, f, z, y).max() <= line.tolerance) == line.within_tolerance == meets
    said = [str(c.message) for c in caught]
    if meets:
        assert said == [] and m.rough_bands_hz == ([], []) and m.errors_away == (None, None)
    else:
        assert any("Yc of the table is not smooth" in q for q in said)
        ((low, high),) = m.rough_bands_hz[0]
        # The wrong points are at 251 to 794 Hz; those near them, whose
        # neighbours they are, count as rough too.
        assert 50.0 < low < 251.0 and 794.0 < high < 4e3


def test_a_rough_point_within_the_tolerance_is_not_named():
    """One point of Z 0.04 % off at 100 kHz lies off its neighbours by more than
    0.1 of the tolerance, in A too (0.02 % of the phase of 2.1 rad), and the fit
    meets the tolerance all the same."""
    f, z, y, off = _spoilt((0.9e5, 1.1e5), 1.0004)
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line((f, off, y), 1.0)
    zk, yk = _in_modes(line.transform, off, y)
    assert lc._ModeBetween(f, zk[:, 0], yk[:, 0], 1.0, 0.0).roughness[:, 1].max() > lc._ROUGH * line.tolerance
    assert line.within_tolerance and not any("is not smooth" in str(c.message) for c in caught)
    assert all(m.rough_bands_hz == ([], []) for m in line.modes)


def test_a_table_of_three_digits_has_no_second_attempt(monkeypatch):
    """Such a table is rough from end to end: no part of it could tell which
    number of poles is right, and the first choice stays."""

    def never(*_):
        raise AssertionError("a table that is rough as a whole was fitted again")

    monkeypatch.setattr(lc, "_second_choice", never)
    (f, z, y), _ = _kinked("step")
    z = _digits(z.real, 3) + 1j * _digits(z.imag, 3)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        line = lc.fit_line((f, z, y), 1.0)
    assert any(m.characteristic_admittance_error > line.tolerance for m in line.modes)
    assert not line.within_tolerance


def test_two_kinks_are_reported_apart_with_the_errors_between_them():
    """One band from the first kink to the last would hide what lies between
    (#440): every stretch is named, and so is the largest error elsewhere."""
    (f, z, y), (_, kinked, _) = _kinked("step")
    kinked = kinked.copy()
    kinked[np.argmin(abs(f - 2e5))] *= 1.02
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line((f, kinked, y), 1.0)
    between = _error_of_yc(line, f, z, y)[(f > 20.0) & (f < 2e4)].max(axis=0)
    for k, m in enumerate(line.modes):
        low, high = m.rough_bands_hz[0]
        assert low[1] < 16.0 and 5e4 < high[0] < 2e5 < high[1] < 8e5
        assert between[k] <= m.errors_away[0] <= 5.0 * line.tolerance
        # Nothing is left out between the stretches and the error elsewhere.
        outside = ~np.any([(f > a) & (f < b) for a, b in m.rough_bands_hz[0]], axis=0) & (f > f[0])
        assert _error_of_yc(line, f, kinked, y)[outside, k].max() <= m.errors_away[0]
    assert any("Yc of the table is not smooth" in str(c.message) for c in caught)


def _attenuation_put_back(length_km=0.5, edge_hz=3.0, factor=300.0):
    """(f, Z, Y) of a smooth line, and the same with the attenuation below
    `edge_hz` put to 1e-6 of the phase and `factor` times the phase on the next
    three points, as where the propagation function of a short line, known to a
    few digits, is put back to |A| <= 1. Yc is the same in both, to rounding."""
    f = lc.fit_frequencies(high_hz=1e7)
    t = lc.frequency_table(FLAT, f, 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t])
    k = int(np.argmin(abs(f - 1e4)))
    w = lc._line_modes_transform(z[k].real, z[k].imag / (2 * np.pi * f[k]), y[k].imag / (2 * np.pi * f[k]))
    yc, gamma, _ = lc._mode_functions(*_in_modes(w, z, y), length_km)
    w_inv = np.linalg.inv(w)

    def table(gamma):
        return np.einsum("ij,fj,kj->fik", w_inv, gamma / yc, w_inv), np.einsum("ji,fj,jk->fik", w, gamma * yc, w)

    smooth = table(gamma)
    low = f < edge_hz
    near = np.nonzero(~low)[0][:3]
    gamma[low] = 1e-6 * gamma[low].imag + 1j * gamma[low].imag
    gamma[near] = factor * gamma[near].imag + 1j * gamma[near].imag
    return (f, *smooth), (f, *table(gamma)), f[near[-1]]


def test_attenuation_put_back_to_nothing_at_low_frequencies_does_not_spoil_yc():
    """Yc is smooth at every point and only the values between the points,
    from R, L, G and C each by itself, are off (#440): above the kink Yc keeps
    the tolerance."""
    smooth, kinked, top = _attenuation_put_back()
    f, z, y = smooth
    assert np.allclose(kinked[1][f > top], z[f > top], rtol=1e-9) and np.allclose(kinked[2][f > top], y[f > top], rtol=1e-9)
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        line = lc.fit_line(kinked, 0.5)
    error = _error_of_yc(line, f, z, y)
    assert error[f > 3.0 * top].max() < 1.05e-3, error.max(axis=0)
    # It is said, and the line does not pass for a good one.
    assert not line.within_tolerance and any("is not smooth" in str(c.message) for c in caught)


def _spoilt(low_hz=None, by=None, last=None):
    """(f, Z, Y) of FLAT from 0.1 Hz to 10 MHz, and Z with the factors `by`
    below `low_hz` (a point of the table by itself: `low_hz` a pair) and `last`
    at the highest frequency."""
    f = lc.fit_frequencies(high_hz=1e7)
    t = lc.frequency_table(FLAT, f, 100.0, "complex_depth")
    z = np.array([q.series_impedance_ohm_per_km for q in t])
    y = np.array([q.shunt_admittance_s_per_km for q in t])
    at = f < low_hz if np.isscalar(low_hz) else (f >= low_hz[0]) & (f <= low_hz[1])
    off = np.ones(len(f))
    off[at] = by(int(at.sum())) if callable(by) else by
    if last:
        off[-1] = last
    return f, z, y, z * off[:, None, None]


def _fit(f, z, y):
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        return lc.fit_line((f, z, y), 1.0)


def test_the_allowance_grows_until_the_smooth_part_is_met():
    """Z 3 % off below 3 Hz: with three times the excess no number of poles
    meets it, and the closest leaves Yc 0.2 % off above 10 Hz."""
    f, z, y, off = _spoilt(3.0, 1.03)
    line = _fit(f, off, y)
    assert _error_of_yc(line, f, z, y)[f > 10.0].max() < 1.05e-3


def test_the_second_choice_is_passive():
    """Noise of 0.3 % below 20 Hz: without the condition a fit is taken whose
    Re Yc is below 0 outside the band."""
    f, z, y, off = _spoilt(20.0, lambda n: 1.0 + 3e-3 * np.random.default_rng(2).standard_normal(n))
    line = _fit(f, off, y)
    assert min(m.least_conductance_ratio for m in line.modes) > 0.0
    assert _error_of_yc(line, f, z, y)[f > 60.0].max() < 1.05e-3


def test_a_wrong_point_does_not_spoil_the_ones_below_it():
    """One point 10 % off at 0.32 Hz: with less weight around it the points
    below it would have none that hold them, and be up to 3 % off."""
    f, z, y, off = _spoilt((0.3, 0.33), 1.1)
    line = _fit(f, off, y)
    error = _error_of_yc(line, f, z, y)
    assert error[(f < 0.17) | (f > 1.0)].max() < 1.05e-3


def test_a_wrong_point_at_the_highest_frequency_does_not_stop_the_second_attempt():
    """A step below 3 Hz, and the last point 0.3 % off."""
    f, z, y, off = _spoilt(3.0, 1.01, last=1.003)
    line = _fit(f, off, y)
    assert _error_of_yc(line, f, z, y)[(f > 10.0) & (f < 3e6)].max() < 2e-3


def test_the_second_choice_makes_no_peak_in_the_rough_part():
    """Z 3 % off below 8 Hz: the first attempt is off by up to 1.3 %. With an
    allowance large enough a pair of poles close to the axis puts a peak of
    91 % of Yc into the step."""
    f, z, y, off = _spoilt(8.0, 1.03)
    line = _fit(f, off, y)
    assert max(m.characteristic_admittance_error for m in line.modes) < 0.1
    assert _error_of_yc(line, f, z, y)[f > 30.0].max() < 1.5e-3


def test_a_table_of_four_points_does_not_say_what_is_between_them():
    # Through four points there is one cubic and nothing to compare it with:
    # the doubt came out as 0 and the warning was gone. Of five points, two
    # that stand close together count as one.
    table, _ = _short_line(80.0)
    for f in ([50.0, 1e3, 1e4, 1e5], [50.0, 50.1, 1e3, 1e4, 1e5]):
        with pytest.warns(UserWarning, match="too few points"):
            line = lc.fit_line(table(np.array(f)), 0.08)
        assert line.modes[0].interpolation_doubt == math.inf and not line.within_tolerance
    with warnings.catch_warnings(record=True) as record:
        warnings.simplefilter("always")
        line = lc.fit_line(table(np.array([50.0, 200.0, 1e3, 1e4, 1e5])), 0.08)
    assert line.modes[0].interpolation_doubt < math.inf
    assert not any("too few points" in str(w.message) for w in record)


def test_least_squares_goes_on_when_the_svd_does_not_converge(monkeypatch):
    # LAPACK gives up on a rare matrix of finite numbers (one of ours, 644 x
    # 32, under Linux and not under Windows): the fit went down with it.
    solve, seen = np.linalg.lstsq, []

    def fails_first(a, b, rcond=None):
        seen.append(rcond)
        if len(seen) % 2:
            raise np.linalg.LinAlgError("SVD did not converge in Linear Least Squares")
        return solve(a, b, rcond=rcond)

    a, x = np.random.default_rng(1).normal(size=(20, 4)), np.array([1.0, -2.0, 3.0, -4.0])
    monkeypatch.setattr(np.linalg, "lstsq", fails_first)
    assert np.allclose(rational._lstsq(a, a @ x), x, rtol=1e-12) and len(seen) == 2
    # The second try drops the same small singular values: two columns that
    # differ by 1e-8 share what one of them would carry (1.5 each, where the
    # rounding alone would allow any split), for one right-hand side and two.
    a = np.column_stack([a[:, 0], a[:, 0] + 1e-8 * a[:, 1], a[:, 2]])
    b = 3.0 * a[:, 0] + 2.0 * a[:, 2] + 1e-6 * np.random.default_rng(2).normal(size=20)
    for rhs in (b, np.column_stack([b, b])):
        got = rational._scaled_lstsq(a, rhs, rcond=1e-6)
        assert np.allclose(got.T, [1.5, 1.5, 2.0], atol=1e-4)
    assert seen[2:] == [1e-6] * 4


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
