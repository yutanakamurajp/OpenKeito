"""RL ladders of frequency-dependent impedances (openkeito.ladder).

* The fit of the internal impedance of round conductors (Schelkunoff's
  formula, ``line_constants.internal_impedance``) is within 1e-3 of |Z| over
  the band, also between the points of the table, with every element
  positive.
* The step response of a ladder run by the solver follows the numerical
  inverse Laplace transform of the exact Z(s) [Wilcox 1978]: the transform
  along s = c + j omega (a damping c, a Lanczos factor against the Gibbs
  oscillation) by an FFT. #109 asks for 1 %.
"""

from __future__ import annotations

import json
import math
import warnings
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import ladder
from openkeito.line_constants import MU0, bessel_i0_i1_k0_k1, internal_impedance

#: (outer radius m, dc resistance ohm/km, inner radius m): an aluminium
#: conductor, a steel ground wire, a tube.
CONDUCTORS = {
    "solid 12.5 mm": (0.0125, 0.12, 0.0),
    "solid 4.5 mm": (0.0045, 0.9, 0.0),
    "tube 10 mm / 4 mm": (0.01, 0.05, 0.004),
}


@pytest.mark.parametrize("name", list(CONDUCTORS))
def test_the_ladder_of_the_skin_effect_is_within_the_tolerance_with_positive_elements(name):
    r, rdc, inner = CONDUCTORS[name]
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        lad = ladder.skin_effect_ladder(r, rdc, 1.0, inner_radius_m=inner)
    assert lad.passive and lad.within_tolerance and lad.error <= 1e-3
    assert 1 <= len(lad.sections) <= 12
    assert lad.band_hz == (1.0, 1e6)
    assert lad.resistance_ohm == rdc
    # Between the points of the table (40 per decade).
    f = np.logspace(0.0, 6.0, 241)
    z = np.array([internal_impedance(x, r, rdc, inner) for x in f])
    dense = np.max(np.abs(lad.impedance(f) - z) / np.abs(z))
    assert dense <= 1e-3, dense
    # At dc and low frequency: R_dc and the internal inductance of the
    # conductor (mu0 / 8 pi per m for a solid one).
    assert abs(lad.impedance([0.0])[0] - rdc) < 1e-15
    low = lad.inductance_h + sum(l for _, l in lad.sections)
    exact = internal_impedance(1e-3, r, rdc, inner).imag / (2 * math.pi * 1e-3)
    assert abs(low - exact) < 2e-3 * exact, (low, exact)
    print(name, len(lad.sections), f"table {lad.error:.2e}", f"dense {dense:.2e}")


def test_the_slowest_section_of_a_solid_conductor_is_that_of_the_partial_fractions():
    # Z = R_dc (x/2) I0(x)/I1(x) with x^2 = s tau, tau = mu0 r^2 / rho, has
    # the partial fractions R_dc (1 + sum_k s tau / (s tau + j_k^2)), j_k the
    # zeros of J1: sections R_k = R_dc, L_k = R_dc tau / j_k^2. The fit
    # finds the slowest one (j_1 = 3.8317) on its own.
    r, rdc = 0.0125, 0.12
    lad = ladder.skin_effect_ladder(r, rdc, 1.0)
    rho = rdc / 1000 * math.pi * r * r
    tau = MU0 * r * r / rho
    r1, l1 = lad.sections[0]
    assert abs(r1 - rdc) < 0.02 * rdc and abs(l1 - rdc * tau / 3.8317059702**2) < 0.02 * l1, (r1, l1)


def test_a_ladder_is_found_again_from_its_impedance():
    true = ladder.RlLadder(0.5, 2e-6, [(2.0, 1e-3), (5.0, 1e-5), (40.0, 2e-6)])
    f = np.logspace(-1, 7, 81)
    lad = ladder.fit_rl_ladder(f, true.impedance(f), dc_resistance_ohm=0.5, tolerance=1e-9)
    assert len(lad.sections) == 3 and lad.error < 1e-9
    for (a, b), (c, d) in zip(lad.sections, true.sections):
        assert abs(a - c) < 1e-6 * c and abs(b - d) < 1e-6 * d
    assert abs(lad.inductance_h - true.inductance_h) < 1e-6 * true.inductance_h
    # Without the dc resistance, Re Z at the lowest frequency.
    assert abs(ladder.fit_rl_ladder(f, true.impedance(f)).resistance_ohm - 0.5) < 1e-6


def test_an_impedance_that_is_not_of_resistors_and_inductors_gives_a_warning():
    # A resistor with a capacitor in series: the reactance is negative.
    f = np.logspace(1, 5, 41)
    z = 1.0 + 1.0 / (2j * np.pi * f * 1e-6)
    with pytest.warns(UserWarning):
        lad = ladder.fit_rl_ladder(f, z, dc_resistance_ohm=1.0, max_sections=6)
    assert not (lad.passive and lad.within_tolerance)
    if not lad.passive:
        with pytest.raises(ValueError):
            lad.components("Z", ["a", "b"])
    with pytest.raises(ValueError):
        ladder.fit_rl_ladder([1.0, 1.0], [1.0, 1.0])
    with pytest.raises(ValueError):
        ladder.fit_rl_ladder([1.0, 2.0], [1.0, 1.0], dc_resistance_ohm=0.0)


# ---------------------------------------------------------------- time domain


def _z_solid(s: np.ndarray, r: float, rdc: float) -> np.ndarray:
    """Z(s) of 1 km of a solid round conductor, at s with Re s > 0 (where
    x = sqrt(s tau) has |arg x| < pi/4)."""
    rho = rdc / 1000 * math.pi * r * r
    tau = MU0 * r * r / rho
    out = np.empty(len(s), complex)
    for k, x in enumerate(np.sqrt(s * tau)):
        i0, i1, _, _ = bessel_i0_i1_k0_k1(x)
        out[k] = rdc * 0.5 * x * i0 / i1
    return out


def _invert(f_of_s, t: np.ndarray, t_end: float, dt: float) -> np.ndarray:
    """f(t) from F(s) by the numerical Laplace transform: the Fourier series
    of f(t) e^{-ct} over a period of 2 t_end, at the points
    c + j 2 pi k / T up to the spacing dt, with c T = 13.8 (what wraps
    around from the next period is e^{-cT} = 1e-6 of it) and Lanczos'
    factor."""
    period = 2.0 * t_end
    count = int(round(period / (2.0 * dt)))
    c = 13.8 / period
    w = 2.0 * np.pi * np.arange(count + 1) / period
    values = f_of_s(c + 1j * w) * np.sinc(np.arange(count + 1) / (count + 1))
    x = np.fft.irfft(values, n=2 * count) * (2 * count) / period
    grid = np.arange(2 * count) * period / (2 * count)
    return np.interp(t, grid, x * np.exp(c * grid))


def test_the_step_response_of_the_ladder_follows_the_exact_impedance():
    # 1 V switched at t = 0 across 1 km of the 12.5 mm conductor alone: the
    # current rises from 0 (Z is infinite at infinite frequency) to
    # 1 / R_dc.
    r, rdc = 0.0125, 0.12
    lad = ladder.skin_effect_ladder(r, rdc, 1.0)
    t_end, h = 5e-3, 0.5e-6
    model = {
        "format": "openkeito-model",
        "version": "0.15",
        "simulation": {"time_step_s": h, "end_time_s": t_end, "initialization": "none"},
        "components": [{"type": "voltage_source", "name": "E1", "nodes": ["a", "gnd"], "waveform": {"type": "dc", "value": 1.0}}]
        + lad.components("Z", ["a", "gnd"]),
        "outputs": [{"type": "branch_current", "component": "Z.r0"}],
    }
    result = openkeito.run(model)
    assert result.ok and not result.warnings, result.warnings
    t, i = result.time, result["I(Z.r0)"]
    final = 1.0 / rdc
    after = t > 0  # row 0 is the solution at t = 0+
    exact = _invert(lambda s: 1.0 / (s * _z_solid(s, r, rdc)), t, t_end, 1e-7)
    fitted = _invert(lambda s: 1.0 / (s * lad.impedance_at(s)), t, t_end, 1e-7)
    error = np.max(np.abs(i - exact)[after]) / final
    # What the fit changes (both inverted alike) and what the time step
    # adds (the run against the inverse of its own ladder).
    fit = np.max(np.abs(fitted - exact)[after]) / final
    step = np.max(np.abs(i - fitted)[after]) / final
    # The largest differences are at the first row, within which the
    # fastest sections of the ladder (time constants down to 0.03 us) settle;
    # from 10 us on the run follows its ladder to second order in the step.
    later = np.max(np.abs(i - fitted)[t > 10e-6]) / final
    print(f"run against exact {error:.2e}, fit {fit:.2e}, run against its ladder {step:.2e} ({later:.2e} from 10 us)")
    assert error < 1e-2
    assert fit < 1e-4 and step < 5e-3 and later < 1e-5
    assert abs(i[-1] - final) < 1e-3 * final


def test_the_example_is_the_ladder_of_the_function_and_damps_the_ring():
    path = Path(__file__).resolve().parents[2] / "examples" / "skin_effect_ladder.json"
    model = json.loads(path.read_text())
    lad = ladder.skin_effect_ladder(0.0125, 0.12, 1.0)
    written = {c["name"]: c for c in model["components"] if c["name"].startswith("Z.")}
    for c in lad.components("Z", ["e", "a1"]):
        w = written[c["name"]]
        key = "resistance_ohm" if c["type"] == "resistor" else "inductance_h"
        assert w["nodes"] == c["nodes"] and abs(w[key] - c[key]) <= 1e-6 * c[key], c["name"]
    assert len(written) == len(lad.components("Z", ["e", "a1"]))
    result = openkeito.run(path)
    assert result.ok and not result.warnings, result.warnings
    t = result.time

    def decay(v):
        # The rate from the maxima above the final value 1 V over the first
        # 0.6 ms (the least-squares slope of their logarithms).
        k = [n for n in range(1, len(v) - 1) if v[n] > v[n - 1] and v[n] >= v[n + 1] and v[n] > 1.0 and t[n] < 6e-4]
        return -np.polyfit(t[k], np.log(v[k] - 1.0), 1)[0]

    ladder_rate, constant_rate = decay(result["V(b1)"]), decay(result["V(b2)"])
    # R / 2L at the ring frequency f0 = 1 / (2 pi sqrt(L C)), with the
    # resistance and the inductance of the exact formula at f0 (the internal
    # inductance falls with frequency, so f0 is found by iteration).
    f0 = 1.0 / (2 * math.pi * math.sqrt(1.05e-3 * 1e-7))
    for _ in range(20):
        z = internal_impedance(f0, 0.0125, 0.12)
        inductance = 1e-3 + z.imag / (2 * math.pi * f0)
        f0 = 1.0 / (2 * math.pi * math.sqrt(inductance * 1e-7))
    expected = z.real / (2 * inductance)
    print(f"decay {ladder_rate:.1f} and {constant_rate:.1f} 1/s, R(f0)/2L {expected:.1f} 1/s at {f0:.0f} Hz")
    assert abs(constant_rate - 0.12 / (2 * 1.05e-3)) < 0.02 * constant_rate
    assert abs(ladder_rate - expected) < 0.02 * expected
