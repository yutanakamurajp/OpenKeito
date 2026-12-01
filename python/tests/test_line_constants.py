"""openkeito.line_constants against closed forms, between its own formulas,
and against a published impedance matrix."""

from __future__ import annotations

import cmath
import math

import numpy as np
import pytest

import openkeito
from openkeito import line_constants as lc
from openkeito.line_constants import Conductor


def test_bessel_functions_at_one_and_their_wronskian_everywhere():
    # Values at 1 (Abramowitz and Stegun, chapter 9).
    i0, i1, k0, k1 = lc.bessel_i0_i1_k0_k1(1.0)
    e = math.e
    assert abs(i0 * e - 1.2660658777520082) < 2e-16
    assert abs(i1 * e - 0.5651591039924851) < 2e-16
    assert abs(k0 / e - 0.42102443824070834) < 2e-16
    assert abs(k1 / e - 0.6019072301972346) < 2e-16
    # I0 K1 + I1 K0 = 1/z, with the power series and the integral below
    # |z| = 25 and the asymptotic expansions above, on the ray of the
    # skin effect (arg z = 45 degrees) and on the real axis.
    for r in np.logspace(-8, 3, 45):
        for arg in (0.0, math.pi / 4):
            z = r * complex(math.cos(arg), math.sin(arg))
            i0, i1, k0, k1 = lc.bessel_i0_i1_k0_k1(z)
            assert abs((i0 * k1 + i1 * k0) * z - 1.0) < 1e-13, z


def test_carson_series_and_integral_agree_to_rounding():
    # Two forms of one quantity: the series (with the exact constants) and
    # the integral evaluated numerically, from k = 0.001 to 4.
    for k in (0.001, 0.01, 0.1, 0.5, 1.0, 2.0, 4.0):
        for theta in (0.0, 0.5, 1.2):
            j = lc._carson_integral(k * math.cos(theta), k * math.sin(theta))
            s = lc._carson_series(k, theta, None)
            assert abs(1j * j - s) < 1e-13 * abs(s), (k, theta)


def test_carson_series_refuses_k_beyond_its_range():
    # Up to k = 5 (Dommel); beyond, the rounding of the sum grows (9e-9 at
    # k = 20) until no digit is left and k^i overflows. Without the powers
    # of k (the modified equations) there is nothing to refuse.
    j = lc._carson_integral(5.0 * math.cos(0.3), 5.0 * math.sin(0.3))
    assert abs(1j * j - lc._carson_series(5.0, 0.3, None)) < 1e-13 * abs(j)
    for k in (5.01, 40.0, 60.0):
        with pytest.raises(ValueError, match="Carson's series"):
            lc._carson_series(k, 0.0, None)
    lc._carson_series(60.0, 0.0, 0)
    with pytest.raises(ValueError, match="Carson's series"):
        lc.earth_return_impedance(10.0, 10.0, 0.0, 1e6, 100.0, "carson_series")
    # The integral has no such limit.
    lc.earth_return_impedance(10.0, 10.0, 0.0, 1e6, 100.0, "carson")


def test_bessel_functions_refuse_z_outside_the_sector_they_are_tested_in():
    lc.bessel_i0_i1_k0_k1(cmath.rect(30.0, math.pi / 4))
    for z in (0.0, -1.0, 1.0j, cmath.rect(2.0, math.pi / 3), cmath.rect(30.0, -0.8)):
        with pytest.raises(ValueError, match="arg z"):
            lc.bessel_i0_i1_k0_k1(z)


def test_complex_depth_is_within_three_percent_of_carson():
    # The earth-return correction of the self and mutual impedances of
    # conductors 10 to 30 m high, 0 to 20 m apart, 1 Hz to 1 MHz over
    # 100 ohm m. Measured: at most 2.8 %, near k = 0.5.
    worst = 0.0
    for f in np.logspace(0, 6, 25):
        for x in (0.0, 5.0, 20.0):
            for h in (10.0, 30.0):
                a = lc.earth_return_impedance(h, h, x, f, 100.0, "carson")
                b = lc.earth_return_impedance(h, h, x, f, 100.0, "complex_depth")
                worst = max(worst, abs(a - b) / abs(a))
    assert 0.02 < worst < 0.03


def test_one_conductor_over_a_perfect_earth_has_the_textbook_l_and_c():
    # L = mu0 / (2 pi) ln(2h / r) and C = 2 pi eps0 / ln(2h / r) per m; the
    # internal impedance is the dc resistance alone (gmr = r).
    r, h = 0.01, 15.0
    one = lc.line_constants([Conductor(1, 0.0, h, r, 0.1, gmr_m=r)], 50.0, earth="perfect")
    omega = 2.0 * math.pi * 50.0
    z = one.series_impedance_ohm_per_km[0, 0]
    assert abs(z.real - 0.1) < 1e-15
    assert abs(z.imag / omega / 1000.0 / (lc.MU0 / (2.0 * math.pi) * math.log(2.0 * h / r)) - 1.0) < 1e-15
    c = one.capacitance_f_per_km[0, 0] / 1000.0
    assert abs(c / (2.0 * math.pi * lc.EPS0 / math.log(2.0 * h / r)) - 1.0) < 1e-15
    assert "perfectly conducting" in one.earth


def test_internal_impedance_from_dc_to_the_skin_effect():
    r, rdc = 0.01, 0.1
    # Low frequency: R_dc (1 + (r / delta)^4 / 48) + j omega mu0 / (8 pi).
    z = lc.internal_impedance(1e-3, r, rdc)
    omega = 2.0 * math.pi * 1e-3
    rho = rdc / 1000.0 * math.pi * r * r
    delta = math.sqrt(2.0 * rho / (omega * lc.MU0))
    assert abs(z.real / rdc - 1.0 - (r / delta) ** 4 / 48.0) < 1e-14
    assert abs(z.imag / (omega * lc.MU0 / (8.0 * math.pi) * 1000.0) - 1.0) < 1e-6
    # High frequency: (1 + j) rho / (2 pi r delta), with the first
    # correction 1 / (2 m r) of I0 / I1.
    for f in (1e5, 1e7):
        z = lc.internal_impedance(f, r, rdc)
        m = abs(complex(math.sqrt(2 * math.pi * f * lc.MU0 / rho)) / math.sqrt(2.0) * (1 + 1j))
        delta = math.sqrt(2.0 * rho / (2.0 * math.pi * f * lc.MU0))
        asymptote = (1 + 1j) * rho / (2.0 * math.pi * r * delta) * 1000.0
        assert abs(abs(z / asymptote - 1.0) / (1.0 / (2.0 * m * r)) - 1.0) < 0.02, f
    # A tube with a tiny hole is the solid conductor, and a thin tube at
    # low frequency has the inductance of its formula.
    assert abs(lc.internal_impedance(50.0, r, rdc, 1e-9) / lc.internal_impedance(50.0, r, rdc) - 1.0) < 1e-12
    r_in = 0.006
    z = lc.internal_impedance(1e-3, r, rdc, r_in)
    d = r * r - r_in * r_in
    l_tube = lc.MU0 / (2.0 * math.pi) * (r_in**4 * math.log(r / r_in) / d**2 - (3.0 * r_in**2 - r * r) / (4.0 * d))
    assert abs(z.imag / (2.0 * math.pi * 1e-3 * l_tube * 1000.0) - 1.0) < 1e-6


FT = 0.3048
MILE = 1.609344


def test_the_four_wire_line_of_the_ieee_4_node_test_feeder():
    # The line of the IEEE 4 Node Test Feeder (IEEE PES Distribution System
    # Analysis Subcommittee, document revised Sept. 19, 2006): phases a, b,
    # c 28 ft high at 0, 2.5 and 7 ft (336,400 26/7 ACSR: GMR 0.0244 ft,
    # 0.306 ohm/mile, 0.721 in), the neutral 24 ft high at 4 ft (4/0 6/1
    # ACSR: GMR 0.00814 ft, 0.592 ohm/mile, 0.563 in), 60 Hz and, as in
    # every solution of the test feeders, 100 ohm m; the neutral grounded
    # and eliminated. With the "modified" Carson equations (the series
    # without the powers of k) the phase impedance matrix is the one the
    # document prints, to its digits: every part within 5.4e-5 ohm/mile.
    # The largest, X_bc = 0.423654 printed 0.4236, comes from the constants
    # that the modified equations round (0.12134 and 7.93402 per mile).
    published = np.array(
        [
            [0.4576 + 1.078j, 0.1559 + 0.5017j, 0.1535 + 0.3849j],
            [0.1559 + 0.5017j, 0.4666 + 1.0482j, 0.158 + 0.4236j],
            [0.1535 + 0.3849j, 0.158 + 0.4236j, 0.4615 + 1.0651j],
        ]
    )
    phase = dict(outer_radius_m=0.721 / 24 * FT, gmr_m=0.0244 * FT, dc_resistance_ohm_per_km=0.306 / MILE)
    neutral = dict(outer_radius_m=0.563 / 24 * FT, gmr_m=0.00814 * FT, dc_resistance_ohm_per_km=0.592 / MILE)
    conductors = [
        Conductor(1, 0.0, 28.0 * FT, **phase),
        Conductor(2, 2.5 * FT, 28.0 * FT, **phase),
        Conductor(3, 7.0 * FT, 28.0 * FT, **phase),
        Conductor(0, 4.0 * FT, 24.0 * FT, **neutral),
    ]
    modified = lc.line_constants(conductors, 60.0, 100.0, "carson_series", series_terms=0)
    z = modified.series_impedance_ohm_per_km * MILE
    difference = np.abs(z - published)
    assert difference.max() < 7e-5
    assert np.abs(z.real - published.real).max() < 5.5e-5
    assert np.abs(z.imag - published.imag).max() < 5.5e-5
    # The full integral differs from the truncated series by about 1e-3
    # ohm/mile at 60 Hz (k = 0.04 for the self impedances).
    full = lc.line_constants(conductors, 60.0, 100.0).series_impedance_ohm_per_km * MILE
    assert 5e-4 < np.abs(full - published).max() < 2e-3


def test_the_neutral_eliminated_is_kron_on_the_matrix_with_it():
    conductors = [
        Conductor(1, 0.0, 12.0, 0.012, 0.1),
        Conductor(2, 3.0, 12.0, 0.012, 0.1),
        Conductor(3, 6.0, 12.0, 0.012, 0.1),
        Conductor(0, 3.0, 16.0, 0.005, 0.8),
    ]
    reduced = lc.line_constants(conductors, 1000.0).series_impedance_ohm_per_km
    with_it = lc.line_constants(conductors[:3] + [Conductor(4, 3.0, 16.0, 0.005, 0.8)], 1000.0)
    z = with_it.series_impedance_ohm_per_km
    kron = z[:3, :3] - np.outer(z[:3, 3], z[3, :3]) / z[3, 3]
    assert np.abs(kron - reduced).max() < 1e-12 * np.abs(reduced).max()
    c = with_it.capacitance_f_per_km
    assert np.abs(c[:3, :3] - lc.line_constants(conductors, 1000.0).capacitance_f_per_km).max() < 1e-12 * c[0, 0]


def test_a_bundle_is_its_subconductors_given_one_by_one():
    # Two subconductors 0.4 m apart, given as a bundle and as two
    # conductors of the same phase, and the equivalent radius sqrt(r s) of
    # the capacitance for a bundle high above the earth.
    r, s = 0.015, 0.4
    bundle = lc.line_constants([Conductor(1, 0.0, 20.0, r, 0.06, bundle=2, bundle_spacing_m=s)], 50.0)
    apart = lc.line_constants(
        [Conductor(1, -s / 2, 20.0, r, 0.06), Conductor(1, s / 2, 20.0, r, 0.06)], 50.0
    )
    assert abs(bundle.series_impedance_ohm_per_km[0, 0] - apart.series_impedance_ohm_per_km[0, 0]) < 1e-14
    assert abs(bundle.capacitance_f_per_km[0, 0] / apart.capacitance_f_per_km[0, 0] - 1.0) < 1e-14
    high = 1000.0
    c = lc.line_constants([Conductor(1, 0.0, high, r, 0.06, bundle=2, bundle_spacing_m=s)], 50.0, earth="perfect")
    equivalent = 2.0 * math.pi * lc.EPS0 / math.log(2.0 * high / math.sqrt(r * s)) * 1000.0
    assert abs(c.capacitance_f_per_km[0, 0] / equivalent - 1.0) < 1e-7
    # Four in a square: the side at the bottom is horizontal.
    positions = Conductor(1, 0.0, 20.0, r, 0.06, bundle=4, bundle_spacing_m=s).subconductors()
    ys = sorted(y for _, y in positions)
    assert abs(ys[0] - ys[1]) < 1e-12 and abs(ys[2] - ys[3]) < 1e-12 and abs(ys[2] - ys[0] - s) < 1e-12


def _line_model(kind: str, per_km: dict) -> dict:
    return {
        "format": "openkeito-model",
        "version": "0.14",
        "simulation": {"time_step_s": 5e-6, "end_time_s": 2e-3},
        "components": [
            {"type": "three_phase_source", "name": "G", "bus": "s", "line_voltage_rms_v": 66e3, "frequency_hz": 50.0},
            {"type": kind, "name": "L1", "nodes": [["s.a", "s.b", "s.c", "g1"], ["r.a", "r.b", "r.c", "g2"]],
             "length_km": 50.0, "per_km": per_km},
            {"type": "resistor", "name": "R1", "nodes": ["g1", "gnd"], "resistance_ohm": 10.0},
            {"type": "resistor", "name": "R2", "nodes": ["g2", "gnd"], "resistance_ohm": 10.0},
        ],
        "outputs": [{"type": "bus_voltage", "bus": "r"}, {"type": "node_voltage", "node": "g2"}],
    }


def test_per_km_is_what_a_line_of_n_conductors_takes():
    conductors = [
        Conductor(1, -5.0, 14.0, 0.0125, 0.12),
        Conductor(2, 0.0, 14.0, 0.0125, 0.12),
        Conductor(3, 5.0, 14.0, 0.0125, 0.12),
        Conductor(4, 0.0, 20.0, 0.0045, 0.9),
    ]
    constants = lc.line_constants(conductors, 50.0, 100.0)
    assert "Carson's integral" in constants.earth and "100 ohm m" in constants.earth
    per_km = constants.per_km()
    assert per_km["type"] == "matrix" and len(per_km["resistance_ohm_per_km"]) == 4
    # The pi line takes the matrices as they are.
    result = openkeito.run(_line_model("pi_line", per_km))
    assert result.summary["status"] == "completed"
    # The earth return couples the modes of an untransposed line: the
    # bergeron_line takes the resistance that is diagonal in them.
    report = openkeito.validate(_line_model("bergeron_line", per_km))
    assert [e["code"] for e in report["errors"]] == ["E231"]
    modal = constants.per_km(resistance="modal")
    assert modal["inductance_h_per_km"] == per_km["inductance_h_per_km"]
    report = openkeito.validate(_line_model("bergeron_line", modal))
    assert report["valid"] and report["warnings"] == []
    result = openkeito.run(_line_model("bergeron_line", modal))
    assert result.summary["status"] == "completed"
    # The modal resistances themselves are those of the full matrix.
    l = np.array(per_km["inductance_h_per_km"])
    c = np.array(per_km["capacitance_f_per_km"])
    s = np.linalg.cholesky(l)
    _, q = np.linalg.eigh(s.T @ c @ s)
    w = q.T @ np.linalg.inv(s)
    full = w @ np.array(per_km["resistance_ohm_per_km"]) @ w.T
    kept = w @ np.array(modal["resistance_ohm_per_km"]) @ w.T
    assert np.abs(np.diag(full) - np.diag(kept)).max() < 1e-12 * np.abs(np.diag(full)).max()
    assert np.abs(kept - np.diag(np.diag(kept))).max() < 1e-12 * np.abs(np.diag(full)).max()


def test_a_frequency_table_and_wrong_input():
    conductors = [Conductor(1, 0.0, 10.0, 0.01, 0.2)]
    table = lc.frequency_table(conductors, [50.0, 500.0, 5000.0], 100.0)
    r = [t.series_impedance_ohm_per_km[0, 0].real for t in table]
    assert r[0] < r[1] < r[2]  # skin effect and earth return
    y = table[1].shunt_admittance_s_per_km[0, 0]
    assert abs(y - 2j * math.pi * 500.0 * table[1].capacitance_f_per_km[0, 0]) < 1e-20
    with pytest.raises(ValueError):
        lc.line_constants([Conductor(2, 0.0, 10.0, 0.01, 0.2)], 50.0)  # no conductor 1
    with pytest.raises(ValueError):
        lc.line_constants(conductors, 50.0, earth="flat")
    with pytest.raises(ValueError):
        table[0].per_km(resistance="diagonal")
