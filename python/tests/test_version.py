"""The versions of the model format: the native module is their one source,
and every version the package writes is one it reads."""

import json
import re
from pathlib import Path

import openkeito
from openkeito import _native, _version, convert, dynamics, opendss

ROOT = Path(__file__).resolve().parents[2]


def test_the_versions_come_from_the_native_module():
    assert _version.CURRENT == _native.format_version()
    assert _version.SUPPORTED == tuple(_native.supported_format_versions())
    assert _version.SUPPORTED[0] == "0.1"
    assert _version.SUPPORTED[-1] == _version.CURRENT
    ranks = [_version.rank(v) for v in _version.SUPPORTED]
    assert ranks == sorted(ranks) and len(set(ranks)) == len(ranks)
    # A model of the current version validates; one of the next does not.
    model = {"format": "openkeito-model", "version": _version.CURRENT,
             "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-4},
             "components": [{"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}]}
    assert openkeito.validate(json.dumps(model))["valid"]
    major, minor = _version.rank(_version.CURRENT)
    model["version"] = f"{major}.{minor + 1}"
    errors = openkeito.validate(json.dumps(model))["errors"]
    assert [e["code"] for e in errors] == ["E101"]


def test_the_page_and_the_documents_name_the_current_version():
    page = (ROOT / "web/src/model_file.js").read_text(encoding="utf-8")
    assert re.search(r'export const FORMAT_VERSION = "([0-9.]+)";', page).group(1) == _version.CURRENT
    assert f'`"{_version.CURRENT}"` is the current version' in (ROOT / "docs/model.md").read_text(encoding="utf-8")


def test_versions_are_compared_as_numbers():
    assert _version.rank("0.10") > _version.rank("0.9") > _version.rank("0.5")
    assert _version.rank("x") < _version.rank("0.1")
    assert _version.rank(None) == ()
    assert _version.at_least("0.10", "0.9") and not _version.at_least("0.9", "0.10")
    assert _version.newest("0.9", "0.10", "0.5") == "0.10"
    assert convert.version_rank is _version.rank


def test_a_version_is_raised_and_never_lowered():
    assert _version.raise_to({"version": "0.4"}, "0.5") == {"version": "0.5"}
    assert _version.raise_to({"version": "0.21"}, "0.5") == {"version": "0.21"}
    assert _version.raise_to({}, "0.5") == {"version": "0.5"}


def test_every_version_the_package_writes_is_supported():
    written = {
        convert.model_version([]),
        convert.model_version([{"type": "three_phase_controlled_source"}]),
        convert.model_version([{"type": "coupled_rl", "impedance_changes": [{}]}]),
        dynamics._VERSION,
        opendss._MODEL_VERSION,
        "0.3", "0.5", "0.7",  # gridtest.attach and impedance
    }
    assert written <= set(_version.SUPPORTED), written - set(_version.SUPPORTED)


def test_machine_controls_raise_the_version_and_never_lower_it():
    from openkeito.convert import Conversion, synchronous_machine
    from openkeito.transition import add_machine_controls

    for version, expected in [("0.21", "0.21"), ("0.10", "0.10"), ("0.4", "0.5")]:
        machine = synchronous_machine("G1", "b1", frequency_hz=60.0, rated_power_mva=555.0, rated_voltage_kv=24.0,
                                      s_mva=complex(0.9, 0.3) * 555.0, voltage_pu=1.0, angle_deg=0.0,
                                      parameters={"inertia_h_s": 3.5})[0]
        conv = Conversion(model={"version": version, "components": [machine], "controls": []},
                          mapping={"elements": [{"component": "G1", "element": "gen/0"}], "buses": {}})
        done = add_machine_controls(conv)
        assert "G1" in done
        assert conv.model["controls"], version
        assert conv.model["version"] == expected, version
