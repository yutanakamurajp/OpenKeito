"""The impedance of a device with its controls, measured by perturbation in
the time domain (openkeito.impedance, #56): against the frequency scan for
passive circuits, against linearized models (python/tests/linear_models.py)
for the converters, and against runs for the stability that it predicts."""

from __future__ import annotations

import cmath
import itertools
import json
import math
import warnings
from pathlib import Path

import numpy as np
import pytest

import linear_models as lm
import openkeito
from openkeito import impedance as imp
from openkeito.gridtest import GridEquivalent, VoltageStep, attach
from openkeito import requirements as reqs
from openkeito.requirements import run_suite, validate_requirements

ROOT = Path(__file__).resolve().parents[2]
GRID_TEST = ROOT / "examples" / "grid_test"
V_BASE = math.sqrt(2.0 / 3.0) * 6600.0                       # peak phase voltage, V
I_BASE = math.sqrt(2.0) * 2e6 / (math.sqrt(3.0) * 6600.0)    # peak phase current, A
Y_BASE = I_BASE / V_BASE


def rlc_model(h: float, version: str = "0.15") -> tuple[dict, list[str]]:
    """A balanced R-L in parallel with C (resonance at 252 Hz) at b1, fed by
    a source behind an R-L; the device is the R-L-C."""
    dev = []
    for p in "abc":
        dev += [{"type": "resistor", "name": f"R{p}", "nodes": [f"b1.{p}", f"x.{p}"], "resistance_ohm": 5.0},
                {"type": "inductor", "name": f"L{p}", "nodes": [f"x.{p}", "gnd"], "inductance_h": 0.02},
                {"type": "capacitor", "name": f"C{p}", "nodes": [f"b1.{p}", "gnd"], "capacitance_f": 20e-6}]
    model = {"format": "openkeito-model", "version": version, "name": "rlc",
             "simulation": {"time_step_s": h, "end_time_s": 0.1, "initialization": "steady_state"},
             "components": [{"type": "three_phase_source", "name": "G", "bus": "b0", "line_voltage_rms_v": 6600.0,
                             "frequency_hz": 50.0},
                            {"type": "coupled_rl", "name": "Z", "buses": ["b0", "b1"],
                             "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.01, "r0_ohm": 0.5,
                                           "l0_h": 0.01}}] + dev,
             "outputs": []}
    return model, [c["name"] for c in dev]


def scan_of(device: list[dict], h: float, frequencies: list[float]) -> openkeito.Result:
    return openkeito.scan({"format": "openkeito-model", "version": "0.15", "name": "device",
                           "simulation": {"time_step_s": h, "end_time_s": 0.01}, "components": device,
                           "outputs": [], "frequency_scan": {"frequencies_hz": frequencies, "buses": ["b1"]}})


def worst_against_scan(z: imp.ImpedanceResult, s: openkeito.Result) -> float:
    worst = 0.0
    for k, f in enumerate(z.sequence_frequencies_hz):
        for seq, tag in (("positive", "1"), ("negative", "2")):
            if seq == "positive" and f == 50.0:
                continue
            ref = s[f"Z{tag}mag(b1)"][k] * cmath.exp(1j * math.radians(s[f"Z{tag}deg(b1)"][k]))
            worst = max(worst, abs(z.device_impedance(f, seq) / ref - 1.0))
    return worst


@pytest.mark.parametrize("h, limit", [(1e-5, 7e-4), (5e-5, 1.7e-2)])
def test_a_passive_rlc_matches_the_frequency_scan(h, limit):
    # #56: 0.1 % in magnitude and angle from 10 Hz to 2 kHz. The difference
    # is the error of the integration (2S-DIRK), about (2 pi f h)^2 / 24: at
    # 2 kHz 6.6e-4 at 10 us, 1.6e-2 at 50 us; the measurement itself is exact
    # to 1e-7 at 10 Hz.
    model, device = rlc_model(h)
    z = imp.measure(model, "b1", device, frequencies_hz=imp.frequency_grid(10, 2000, 25), jobs=8)
    assert z.settings["runs"] == 101       # 2 per frequency and one without perturbation
    assert set(z.warnings) <= {"W183", "W220"}
    s = scan_of([c for c in model["components"] if c["name"] in device], h, z.sequence_frequencies_hz)
    worst = worst_against_scan(z, s)
    assert worst < limit
    if h == 1e-5:
        assert worst < 1e-3
        assert abs(z.device_impedance(10.0) / (s["Z1mag(b1)"][0] * cmath.exp(
            1j * math.radians(s["Z1deg(b1)"][0]))) - 1) < 1e-7
        # The network (the source behind 0.5 ohm + 10 mH) at 1031 Hz, positive sequence.
        zn = z.network_sequence_impedance(1031.0)
        assert abs(zn / complex(0.5, 2 * math.pi * 1031.0 * 0.01) - 1) < 2e-3


def test_the_current_injection_matches_the_scan_and_needs_format_0_7():
    model, device = rlc_model(1e-5, version="0.7")
    z = imp.measure(model, "b1", device, frequencies_hz=imp.frequency_grid(10, 2000, 25), jobs=8,
                    injection="current", amplitude_si=50.0)
    s = scan_of([c for c in model["components"] if c["name"] in device], 1e-5, z.sequence_frequencies_hz)
    assert worst_against_scan(z, s) < 3e-4
    old, _ = rlc_model(1e-5, version="0.5")
    with pytest.raises(ValueError, match="format 0.7"):
        imp.measure(old, "b1", device, frequencies_hz=[100.0], injection="current", amplitude_si=50.0)


def converter_test(device: str = "converter_device.json", scr: float = 5.0, h: float | None = None,
                   version: str | None = None, angle_deg: float = 0.0, **changes):
    d = json.loads((GRID_TEST / device).read_text(encoding="utf-8"))
    d["components"][0].update(changes)
    d["components"][0]["operating_point"]["angle_deg"] = angle_deg
    if version:
        d["version"] = version
    grid = GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=scr, x_over_r=10.0)
    return attach(d, "poi", grid, end_time_s=1.0, time_step_s=h)


def compare(z: imp.ImpedanceResult, model, skip_hz: float = 5.5) -> tuple[float, float, float]:
    """The largest difference of Z1 and Z2 (magnitude, relative; angle,
    degrees) from the linearized model, and of the dq matrix relative to
    its norm, from 10 Hz to 1 kHz without the fundamental +- 5 Hz."""
    worst_m = worst_a = worst_matrix = 0.0
    for f in z.sequence_frequencies_hz:
        for seq in ("positive", "negative"):
            if seq == "positive" and abs(f - 50.0) < skip_hz:
                continue
            fd = f - 50.0 if seq == "positive" else f + 50.0
            ya = model(2j * math.pi * fd) * Y_BASE
            ys = imp.sequence_from_dq(ya, np.eye(2))[0] if seq == "positive" else imp.sequence_from_dq(np.eye(2), ya)[1]
            ratio = z.device_impedance(f, seq) * ys
            worst_m = max(worst_m, abs(abs(ratio) - 1.0))
            worst_a = max(worst_a, abs(math.degrees(cmath.phase(ratio))))
            ym = z.device_dq(fd)
            worst_matrix = max(worst_matrix, np.linalg.norm(ym - ya, 2) / np.linalg.norm(ya, 2))
    return worst_m, worst_a, worst_matrix


@pytest.mark.parametrize("h, magnitude, angle, matrix_limit, bus_angle",
                         [(1e-5, 4e-4, 0.011, 5e-4, 0.0), (5e-5, 9.2e-3, 0.08, 1.1e-2, 30.0)])
def test_the_grid_following_converter_matches_its_linearized_model(h, magnitude, angle, matrix_limit, bus_angle):
    # #56: 2 % and 2 degrees from 10 Hz to 1 kHz without the fundamental
    # +- 5 Hz, with the default constants (phase-locked loop, current
    # control, voltage filter, one step of delay). The dq matrices are in
    # the frame of the voltage at the bus, also when its angle is not 0.
    z = imp.measure(converter_test(h=h, angle_deg=bus_angle).model, "poi", ["PV1"],
                    frequencies_hz=imp.frequency_grid(10, 1000, 30), jobs=8)
    assert z.settings["frame_angle_deg"] == pytest.approx(bus_angle, abs=1e-4)
    m, a, matrix = compare(z, lambda s: lm.grid_following(s, p=0.8, q=0.0, h=h))
    assert m < magnitude and a < angle and matrix < matrix_limit
    assert m < 0.02 and a < 2.0


def test_the_grid_forming_converter_matches_its_linearized_model():
    z = imp.measure(converter_test("grid_forming_device.json", h=1e-5).model, "poi", ["G1"],
                    frequencies_hz=imp.frequency_grid(10, 1000, 30), jobs=8)
    m, a, matrix = compare(z, lambda s: lm.grid_forming_droop(s, p=0.8, q=0.0, h=1e-5))
    assert m < 1e-3 and a < 0.005 and matrix < 1e-3


def test_the_grid_forming_converter_with_an_lc_filter_is_recorded():
    # No linearized model of the filter and its voltage control is written:
    # the values of docs/numerical-method.md (per unit of 21.78 ohm), and
    # half the amplitude within 0.2 % and 0.1 degree (0.13 % at Z1 of
    # 100 Hz, the dq frequency of a direct voltage in the phases).
    def measure(amplitude):
        test = converter_test("grid_forming_device.json", h=1e-5, version="0.13", filter={"type": "lc"})
        return imp.measure(test.model, "poi", ["G1"], frequencies_hz=[10.0, 45.0, 100.0, 300.0, 1000.0], jobs=8,
                           amplitude=amplitude)

    z, half = measure(0.01), measure(0.005)
    z_base = 6.6 ** 2 / 2.0
    expected = {10.0: (0.0696, -50.8, 0.195, 69.5), 45.0: (0.277, 124.1, 0.351, 78.2),
                100.0: (0.4235, 80.9, 0.631, 82.4), 300.0: (1.505, 84.7, 1.796, 82.6),
                1000.0: (2.736, 53.5, 2.593, 55.2)}
    for f, values in expected.items():
        got = []
        for seq in ("positive", "negative"):
            zz = z.device_impedance(f, seq) / z_base
            got += [abs(zz), math.degrees(cmath.phase(zz))]
            ratio = half.device_impedance(f, seq) / z.device_impedance(f, seq)
            assert abs(abs(ratio) - 1) < 2e-3 and abs(math.degrees(cmath.phase(ratio))) < 0.1
        assert got[0] == pytest.approx(values[0], rel=3e-3) and got[2] == pytest.approx(values[2], rel=3e-3)
        assert got[1] == pytest.approx(values[1], abs=0.06) and got[3] == pytest.approx(values[3], abs=0.06)


def test_half_the_amplitude_changes_the_result_by_less_than_0_5_percent():
    model = converter_test(h=1e-5).model
    freqs = imp.frequency_grid(10, 1000, 30)
    a = imp.measure(model, "poi", ["PV1"], frequencies_hz=freqs, jobs=8, amplitude=0.01)
    b = imp.measure(model, "poi", ["PV1"], frequencies_hz=freqs, jobs=8, amplitude=0.005)
    diff = {(f, s): abs(b.device_impedance(f, s) / a.device_impedance(f, s) - 1)
            for f in a.sequence_frequencies_hz for s in ("positive", "negative") if not (s == "positive" and f == 50)}
    # 9.8e-4 at Z1 of 49 Hz (the dq frequency 1 Hz, where the slow loops
    # act), 1.4e-4 without Z1 from 45 to 55 Hz (as complex ratios).
    assert max(diff.values()) < 1.5e-3
    assert max(v for (f, s), v in diff.items() if not (s == "positive" and 45 < f < 55)) < 2e-4


def test_several_frequencies_per_run_and_any_number_of_jobs():
    model = converter_test(h=1e-5).model
    freqs = imp.frequency_grid(10, 1000, 30)
    z8 = imp.measure(model, "poi", ["PV1"], frequencies_hz=freqs, jobs=8, tones_per_run=8, amplitude=0.0025)
    assert z8.settings["runs"] == 17
    m, a, _ = compare(z8, lambda s: lm.grid_following(s, p=0.8, q=0.0, h=1e-5))
    assert m < 6e-4 and a < 0.02
    z1 = imp.measure(model, "poi", ["PV1"], frequencies_hz=freqs, jobs=1, tones_per_run=8, amplitude=0.0025)
    assert np.array_equal(z1.device_admittance, z8.device_admittance)
    assert np.array_equal(z1.network_impedance, z8.network_impedance)
    assert z1.dq_table() == z8.dq_table() and z1.sequence_table() == z8.sequence_table()


def products_on_tones(group: list[int]) -> list[tuple]:
    """Every product of second or third order of the group (signed sums of
    two or three of its tones, with repetition) that falls on a tone of
    the group, but those in which a tone cancels against itself."""
    found = []
    for order in (2, 3):
        for terms in itertools.combinations_with_replacement(group, order):
            for signs in itertools.product((1, -1), repeat=order):
                plus = [x for x, sg in zip(terms, signs) if sg > 0]
                minus = [x for x, sg in zip(terms, signs) if sg < 0]
                if set(plus) & set(minus):
                    continue
                value = abs(sum(plus) - sum(minus))
                if value in group:
                    found.append((terms, signs, value))
    return found


@pytest.mark.parametrize("ks", [list(range(1, 201)), [int(round(f)) for f in imp.stability_frequencies(5e-5, 50.0)]])
def test_no_group_of_frequencies_has_products_of_second_or_third_order_on_its_own(ks):
    groups = imp._groups(ks, 8)
    assert sorted(k for g in groups for k in g) == sorted(ks)
    for g in groups:
        assert len(g) <= 8
        assert products_on_tones(g) == []
    # 3a, 2a + b and a + b + c are products of third order too.
    assert products_on_tones([1, 7]) == [] and products_on_tones([10, 11, 13]) == []
    assert imp._collides(3, [1]) and imp._collides(9, [1, 7]) and imp._collides(34, [10, 11, 13])
    assert not imp._collides(4, [1]) and not imp._collides(10, [7])


def test_the_current_injection_into_a_bus_held_only_by_inductances_misjudges_a_converter():
    # The admittance of the converter above a few hundred hertz is of the
    # order of h / L (its one step of delay), and so is the error of the
    # voltage of a bus that only inductances hold when a current is
    # injected there: 17 % at 1 kHz, at any time step. A capacitance at the
    # bus (5 uF) makes its voltage a state, and the two injections agree
    # within 0.3 %.
    test = converter_test(h=1e-5, version="0.7")
    freqs = [1000.0]
    v = imp.measure(test.model, "poi", ["PV1"], frequencies_hz=freqs, sequences=("positive",), jobs=4)
    c = imp.measure(test.model, "poi", ["PV1"], frequencies_hz=freqs, sequences=("positive",), jobs=4,
                    injection="current")
    assert 0.1 < abs(c.device_impedance(1000.0) / v.device_impedance(1000.0) - 1) < 0.25
    for p in "abc":
        test.model["components"].append({"type": "capacitor", "name": f"Cx{p}", "nodes": [f"poi.{p}", "gnd"],
                                         "capacitance_f": 5e-6})
    v = imp.measure(test.model, "poi", ["PV1"], frequencies_hz=freqs, sequences=("positive",), jobs=4)
    c = imp.measure(test.model, "poi", ["PV1"], frequencies_hz=freqs, sequences=("positive",), jobs=4,
                    injection="current")
    assert abs(c.device_impedance(1000.0) / v.device_impedance(1000.0) - 1) < 3e-3


def grid_dq(s: complex, scr: float) -> np.ndarray:
    zabs = (6.6 ** 2 / 2.0) / scr
    r = zabs / math.sqrt(101.0)
    x = 10.0 * r
    l_h = x / (2 * math.pi * 50.0)
    return np.array([[r + s * l_h, -x], [x, r + s * l_h]])


def test_the_generalized_nyquist_criterion_counts_the_zeros_of_the_linearized_loop():
    # The linearized converter (PLL at 80 Hz) behind the grid: the
    # encirclements equal the zeros of det(I + Z Y) in the right half plane,
    # found by Newton's method from the frequency of the smallest margin.
    f = np.array(imp.stability_frequencies(5e-5, 50.0, resolution_hz=0.5))

    def y(s):
        return lm.grid_following(s, p=0.8, q=0.0, h=5e-5, f_pll=80.0) * Y_BASE

    ys = np.array([y(2j * math.pi * x) for x in f])
    for scr, expected in ((2.0, 0), (1.5, 2)):
        g = imp.generalized_nyquist(f, ys, np.array([grid_dq(2j * math.pi * x, scr) for x in f]))
        assert g["encirclements"] == expected
        # Up to 1 kHz only, where det(I + Z Y) is in the second quadrant and
        # the curve is closed through the factors 1 + lambda_i: the same.
        top = f <= 1000.0
        g1 = imp.generalized_nyquist(f[top], ys[top], np.array([grid_dq(2j * math.pi * x, scr) for x in f[top]]))
        assert g1["encirclements"] == expected and np.angle(g1["determinant"][-1]) > math.pi / 2

        def det(s):
            return np.linalg.det(np.eye(2) + grid_dq(s, scr) @ y(s))

        s = 2j * math.pi * g["margin_frequency_hz"]
        for _ in range(50):
            d = det(s)
            step = d / ((det(s + 1e-3) - d) / 1e-3)
            s -= step
            if abs(step) < 1e-9:
                break
        assert abs(det(s)) < 1e-9
        assert (s.real > 0) == (expected > 0)


def swing_growth(device: dict, scr: float) -> float:
    """The swing of the active power over the last 0.5 s of a run of 3 s
    over that from 1.0 to 1.5 s, after a voltage step of 2 % for 20 ms."""
    grid = GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=scr, x_over_r=10.0)
    r = openkeito.run(attach(device, "poi", grid, [VoltageStep(0.2, 0.02, 0.02)], end_time_s=3.0).model)
    p, t = np.asarray(r["S(PV1.p)"]), r.time

    def swing(a, b):
        w = p[(t >= a) & (t < b)]
        return float(w.max() - w.min())

    return swing(2.5, 3.0) / swing(1.0, 1.5)


def test_the_short_circuit_ratio_of_instability_from_the_impedance_agrees_with_runs():
    # #56: the SCR at which the impedances predict instability (the
    # converter with its PLL at 80 Hz, measured once behind SCR 5) and the
    # SCR at which an oscillation starts to grow in runs agree within 10 %.
    device = json.loads((GRID_TEST / "converter_fast_pll_device.json").read_text(encoding="utf-8"))
    test = attach(device, "poi", GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=5.0, x_over_r=10.0),
                  end_time_s=1.0)
    z = imp.measure(test.model, "poi", ["PV1"], dq_frequencies_hz=imp.stability_frequencies(5e-5, 50.0),
                    sequences=("positive",), jobs=8, tones_per_run=8, amplitude=0.0035)
    assert z.unsteady_frequencies_hz == []

    def unstable(scr):
        zg = GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=scr, x_over_r=10.0).impedance_ohm
        net = imp.rl_dq(z.frequencies_hz, zg.real, zg.imag / (2 * math.pi * 50.0), 50.0)
        with warnings.catch_warnings():
            # Where the margin is below about 0.003 (ratios of about 1.62 to
            # 1.63) the curve passes the origin closely and its angle turns
            # by more than pi/2 from one hertz to the next, which the
            # criterion warns of.
            warnings.simplefilter("ignore", imp.ImpedanceWarning)
            return imp.generalized_nyquist(z.frequencies_hz, z.device_admittance, net)["encirclements"] != 0

    lo, hi = 1.0, 3.0                     # unstable at lo, stable at hi
    assert unstable(lo) and not unstable(hi)
    while hi - lo > 0.002:
        mid = 0.5 * (lo + hi)
        lo, hi = (mid, hi) if unstable(mid) else (lo, mid)
    predicted = 0.5 * (lo + hi)
    assert 1.60 < predicted < 1.65

    def oscillates(scr):
        # Below a ratio of about 1.6 the oscillation has reached a limit
        # cycle by 1 s and keeps its swing (the ratio is 1 within 3e-4, above
        # or below by platform); at 1.625 it still grows (1.6); a stable run
        # decays (0.63 at 1.627, 2e-5 at 1.65).
        return swing_growth(device, scr) > 0.99

    lo, hi = 0.9 * predicted, 1.1 * predicted
    assert oscillates(lo) and not oscillates(hi)
    while hi - lo > 0.01:
        mid = 0.5 * (lo + hi)
        lo, hi = (mid, hi) if oscillates(mid) else (lo, mid)
    in_runs = 0.5 * (lo + hi)
    assert abs(in_runs / predicted - 1) < 0.1
    assert abs(in_runs / predicted - 1) < 0.02


def test_the_requirement_file_judges_the_impedance_and_the_runs_alike(tmp_path):
    example = GRID_TEST / "impedance_requirements.json"
    suites = {jobs: run_suite(example, jobs=jobs, out=tmp_path / f"jobs{jobs}") for jobs in (8, 1)}
    for name in ("suite.csv", "suite.json", "impedance/z/impedance_dq.csv"):
        assert (tmp_path / "jobs8" / name).read_bytes() == (tmp_path / "jobs1" / name).read_bytes()
    suite = suites[8]
    assert suite.counts == {"cases": 10, "passed": 5, "failed": 5}
    values = {c["name"]: c["values"] for c in suite.cases}
    for scr in ("3", "2", "1.7"):
        assert values[f"scr{scr}.z"]["nyquist"] == 0 and values[f"scr{scr}.dip"]["stable"] < 1e-6
    for scr in ("1.6", "1.5"):
        assert values[f"scr{scr}.z"]["nyquist"] == 2 and values[f"scr{scr}.dip"]["stable"] > 0.1
    assert 0.04 < values["scr1.7.z"]["margin"] < 0.05
    assert {c["name"] for c in suite.cases if not c["passed"]} == {"scr1.7.z", "scr1.6.z", "scr1.6.dip",
                                                                   "scr1.5.z", "scr1.5.dip"}


def test_the_requirement_file_checks_the_impedance_fields():
    doc = json.loads((GRID_TEST / "impedance_requirements.json").read_text(encoding="utf-8"))
    doc["device"]["model"] = str(GRID_TEST / "converter_fast_pll_device.json")
    assert validate_requirements(doc) == []

    def codes(change):
        d = json.loads(json.dumps(doc))
        change(d)
        return [(e["code"], e["path"]) for e in validate_requirements(d)]

    assert codes(lambda d: d["criteria"][0].update(signal="PV1.p")) == [("E514", "criteria[0].signal")]
    assert codes(lambda d: d["criteria"][0].update(disturbances=["dip"])) == [("E514", "criteria[0].disturbances")]
    assert codes(lambda d: d["criteria"][2].update(disturbances=["z"])) == [("E514", "criteria[2].disturbances")]
    assert codes(lambda d: d["disturbances"].pop(0)) == [("E514", "criteria[0].metric"), ("E514", "criteria[1].metric")]
    assert codes(lambda d: d["disturbances"][0].update(time_s=0.2)) == [("E512", "disturbances[0].time_s")]
    assert codes(lambda d: d["disturbances"][0].update(dq_frequencies_hz=[5, 1])) == [
        ("E512", "disturbances[0].dq_frequencies_hz")]
    assert codes(lambda d: d["disturbances"][0].update(tones_per_run=0)) == [("E512", "disturbances[0].tones_per_run")]


def test_the_outputs_and_the_refusals(tmp_path):
    model, device = rlc_model(5e-5)
    z = imp.measure(model, "b1", device, frequencies_hz=[10.0, 100.0], jobs=2, out=tmp_path / "z")
    table = (tmp_path / "z" / "impedance.csv").read_text(encoding="utf-8").splitlines()
    assert table[0] == ("frequency_hz,Z1mag(device),Z1deg(device),Z1mag(network),Z1deg(network),"
                        "Z2mag(device),Z2deg(device),Z2mag(network),Z2deg(network)")
    assert [row.split(",")[0] for row in table[1:]] == ["10.0", "100.0"]
    dq = (tmp_path / "z" / "impedance_dq.csv").read_text(encoding="utf-8").splitlines()
    assert [row.split(",")[0] for row in dq[1:]] == ["40.0", "50.0", "60.0", "150.0"]
    doc = json.loads((tmp_path / "z" / "impedance.json").read_text(encoding="utf-8"))
    assert doc["format"] == "openkeito-impedance" and doc["settings"]["runs"] == 9
    assert doc["format_version"] == "1" and doc["version"] == "0.1"
    assert not list((tmp_path / "z").glob("*.tmp.*"))
    assert max(doc["drift"]) < 1e-9
    with pytest.raises(FileExistsError):
        z.write(tmp_path / "z")
    with pytest.raises(ValueError, match="no component"):
        imp.measure(model, "b1", ["nothing"], frequencies_hz=[100.0])
    with pytest.raises(ValueError, match="no bus"):
        imp.measure(model, "b9", device, frequencies_hz=[100.0])
    with pytest.raises(ValueError, match="whole number of time steps"):
        imp.measure(model, "b1", device, frequencies_hz=[100.0], window_s=1.00001)
    with pytest.raises(ValueError, match="half the sampling rate"):
        imp.measure(model, "b1", device, frequencies_hz=[9990.0])
    taken = json.loads(json.dumps(model))
    taken["components"][2]["name"] = "zscan_x"
    with pytest.raises(ValueError, match="already uses"):
        imp.measure(taken, "b1", device[1:], frequencies_hz=[100.0])


def test_the_run_without_perturbation_is_taken_off_the_steady_state_at_the_frequencies():
    # A balanced R-L || C that also emits 50 A of negative sequence at 50 Hz
    # (current sources inside the device, as a converter emits harmonics):
    # its steady state has the negative-sequence component at 50 Hz that Z2
    # at 50 Hz is measured with (the dq frequency 100 Hz), and there the
    # voltage and the current of the steady state are related by the
    # network, not by the device. Without the run without perturbation
    # taken off, Z2 at 50 Hz is wrong; with it, every value is that of the
    # R-L || C.
    model, device = rlc_model(1e-5)
    for p, angle in zip("abc", (0.0, 120.0, -120.0)):
        model["components"].append({"type": "current_source", "name": f"H{p}", "nodes": ["gnd", f"b1.{p}"],
                                    "waveform": {"type": "sine", "amplitude": 50.0, "frequency_hz": 50.0,
                                                 "phase_deg": angle, "offset": 0.0}})
        device.append(f"H{p}")

    def errors(z):
        out = {}
        for f in (50.0, 150.0, 160.0):
            s = 2j * math.pi * f
            for seq in ("positive", "negative"):
                if not (seq == "positive" and f == 50):
                    out[(f, seq)] = abs(z.device_impedance(f, seq) * (1.0 / (5.0 + s * 0.02) + s * 20e-6) - 1.0)
        return out

    kw = dict(frequencies_hz=[50.0, 150.0, 160.0], jobs=4)
    z = imp.measure(model, "b1", device, **kw)
    assert max(errors(z).values()) < 2e-5
    assert z.settings["baseline"] and z.settings["runs"] == 9
    raw = errors(imp.measure(model, "b1", device, baseline=False, **kw))
    assert raw[(50.0, "negative")] > 1.0
    assert max(v for k, v in raw.items() if k != (50.0, "negative")) < 2e-5


def fast_pll_test(scr: float):
    device = json.loads((GRID_TEST / "converter_fast_pll_device.json").read_text(encoding="utf-8"))
    return attach(device, "poi", GridEquivalent(rated_power_mva=2.0, rated_voltage_kv=6.6, scr=scr, x_over_r=10.0),
                  end_time_s=1.0)


def test_a_measurement_that_does_not_reach_a_steady_state_says_so():
    # The converter with its phase-locked loop at 80 Hz is not stable
    # behind a short-circuit ratio of 1.5: the perturbation starts an
    # oscillation that grows over the window, and the admittances of its two
    # halves differ by more than their norm. Behind 5 they agree within 1 %.
    kw = dict(dq_frequencies_hz=[20.0, 106.0, 300.0], sequences=("positive",), jobs=3, amplitude=0.0035)
    with pytest.warns(imp.ImpedanceWarning, match="not in a periodic steady state"):
        z = imp.measure(fast_pll_test(1.5).model, "poi", ["PV1"], **kw)
    assert z.unsteady_frequencies_hz == [20.0, 106.0, 300.0] and np.min(z.drift) > 0.5
    with warnings.catch_warnings():
        warnings.simplefilter("error", imp.ImpedanceWarning)
        z = imp.measure(fast_pll_test(5.0).model, "poi", ["PV1"], **kw)
    assert z.unsteady_frequencies_hz == [] and np.max(z.drift) < 0.01


def test_the_generalized_nyquist_criterion_warns_of_sparse_frequencies():
    def loop(f, tau):
        lam = 2.0 * np.exp(-2j * math.pi * np.asarray(f) * tau)
        return np.array([x * np.eye(2) for x in lam]), np.array([np.eye(2) for _ in f])

    dense = np.linspace(1.0, 100.0, 2000)
    with warnings.catch_warnings():
        warnings.simplefilter("error", imp.ImpedanceWarning)
        g = imp.generalized_nyquist(dense, *loop(dense, 0.01))
    assert g["largest_step_rad"] < 0.1 and g["start_offset_rad"] < 0.1
    sparse = np.array([1.0, 26.0, 51.0, 76.0, 100.0])
    with pytest.warns(imp.ImpedanceWarning, match="changes by"):
        imp.generalized_nyquist(sparse, *loop(sparse, 0.01))
    late = np.array([20.0, 21.0])
    y, z = np.array([1j * np.eye(2)] * 2), np.array([np.eye(2)] * 2)
    with pytest.warns(imp.ImpedanceWarning, match="from the real axis"):
        imp.generalized_nyquist(late, y, z)


def test_a_large_step_of_the_angle_far_from_the_origin_is_no_doubt():
    # The grid-forming converter (droop) has a weakly damped pole of its
    # admittance near 48 Hz: at 1 Hz spacing the angle of det(I + Z Y) steps
    # by 1.66 to 1.89 rad from 48 to 49 Hz for ratios of 1 to 10, on a loop
    # far from the origin (|det| 7 to 750, its median 2 to 37). Stable, no
    # warning.
    f = np.array(imp.stability_frequencies(5e-5, 50.0))
    ys = np.array([lm.grid_forming_droop(2j * math.pi * x, p=0.8, q=0.0, h=5e-5) * Y_BASE for x in f])
    for scr in range(1, 11):
        with warnings.catch_warnings():
            warnings.simplefilter("error", imp.ImpedanceWarning)
            g = imp.generalized_nyquist(f, ys, np.array([grid_dq(2j * math.pi * x, scr) for x in f]))
        assert g["encirclements"] == 0 and g["largest_step_rad"] > math.pi / 2


def test_a_large_step_of_the_angle_near_the_origin_warns_with_its_frequencies():
    # The converter with its phase-locked loop at 80 Hz near its critical
    # ratio (1.626): det(I + Z Y) passes within 0.003 of the origin and its
    # angle steps by 1.8 to 3.1 rad from 106 to 107 Hz at 1 Hz spacing.
    f = np.array(imp.stability_frequencies(5e-5, 50.0))
    ys = np.array([lm.grid_following(2j * math.pi * x, p=0.8, q=0.0, h=5e-5, f_pll=80.0) * Y_BASE for x in f])
    for scr in (1.625, 1.626, 1.63):
        with pytest.warns(imp.ImpedanceWarning, match=r"from 106\.0 to 107\.0 Hz"):
            g = imp.generalized_nyquist(f, ys, np.array([grid_dq(2j * math.pi * x, scr) for x in f]))
        assert g["margin"] < 3e-3
    # Further from it (1.62, margin 0.0037, step 1.44 rad; 1.7) no warning.
    for scr in (1.62, 1.7):
        with warnings.catch_warnings():
            warnings.simplefilter("error", imp.ImpedanceWarning)
            imp.generalized_nyquist(f, ys, np.array([grid_dq(2j * math.pi * x, scr) for x in f]))


def test_only_the_measurements_that_the_device_uses_follow_it():
    # A measurement of the bus in the controls of the device moves to the
    # device; one in the controls of the rest of the model (a compensator
    # of the network) stays at the bus, as does one that feeds nothing.
    model, _ = rlc_model(5e-5)
    model["components"] += [
        {"type": "controlled_current_source", "name": "D", "nodes": ["gnd", "b1.a"], "signal": "k_dev"},
        {"type": "controlled_current_source", "name": "N", "nodes": ["gnd", "b1.b"], "signal": "k_net"}]
    model["controls"] = [
        {"type": "measurement", "name": "m_dev", "quantity": {"type": "node_voltage", "node": "b1.a"}},
        {"type": "lag", "name": "f_dev", "input": "v3.a", "time_constant_s": 0.01},
        {"type": "sum", "name": "k_dev", "inputs": ["m_dev", "f_dev"], "signs": [1.0, 1.0]},
        {"type": "measurement", "name": "m_net", "quantity": {"type": "node_voltage", "node": "b1.b"}},
        {"type": "gain", "name": "k_net", "input": "m_net", "gain": 0.01},
        {"type": "three_phase_measurement", "name": "v3", "quantity": {"type": "bus_voltage", "bus": "b1"}},
        {"type": "three_phase_measurement", "name": "v_free", "quantity": {"type": "bus_voltage", "bus": "b1"}}]
    setup = imp._base(model, "b1", ["D"], "voltage", "zscan", 0.5, 1.0, None, None)
    quantity = {c["name"]: c.get("quantity") for c in setup.model["controls"]}
    assert quantity["m_dev"]["node"] == "zscan_dev.a" and quantity["v3"]["bus"] == "zscan_dev"
    assert quantity["m_net"]["node"] == "b1.b" and quantity["v_free"]["bus"] == "b1"


def test_the_plot_leaves_the_backend_of_the_process_alone(tmp_path):
    matplotlib = pytest.importorskip("matplotlib")
    model, device = rlc_model(5e-5)
    z = imp.measure(model, "b1", device, frequencies_hz=[100.0], jobs=2)
    before = matplotlib.get_backend()
    matplotlib.use("pdf")
    try:
        z.write(tmp_path / "z")
        assert matplotlib.get_backend() == "pdf"
        assert (tmp_path / "z" / "impedance.png").read_bytes()[:4] == b"\x89PNG"
    finally:
        matplotlib.use(before)


def test_the_requirement_file_measures_behind_a_strong_grid_whatever_the_order(tmp_path, monkeypatch):
    # The ratios in another order: the device is measured behind the same
    # grid (max(10, the largest ratio)), so the judgements are the same.
    # Measured behind a grid on which it is not stable (1.5), the
    # measurement does not reach a steady state and every case fails.
    doc = json.loads((GRID_TEST / "impedance_requirements.json").read_text(encoding="utf-8"))
    doc["device"]["model"] = str(GRID_TEST / "converter_fast_pll_device.json")
    assert reqs.measurement_scr(doc["scr"]) == 10.0 and reqs.measurement_scr([20, 3]) == 20.0
    doc["disturbances"] = doc["disturbances"][:1]
    doc["criteria"] = doc["criteria"][:2]
    doc["scr"] = [1.5, 1.6, 1.7, 2, 3]
    suite = run_suite(doc, jobs=8)
    values = {c["name"]: c["values"] for c in suite.cases}
    assert [values[f"scr{s}.z"]["nyquist"] for s in ("1.5", "1.6", "1.7", "2", "3")] == [2, 2, 0, 0, 0]
    assert 0.04 < values["scr1.7.z"]["margin"] < 0.05
    monkeypatch.setattr(reqs, "MEASUREMENT_SCR", 1.5)
    doc["scr"] = [1.5]
    with pytest.warns(imp.ImpedanceWarning):
        suite = run_suite(doc, jobs=8)
    assert suite.cases[0]["failures"][0]["criterion"] == "measurement"
