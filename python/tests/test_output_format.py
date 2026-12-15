"""The structured documents name their format and version, and the files that
record a result are put in place as a whole (docs/model.md, "Output formats")."""

from __future__ import annotations

import asyncio
import json
import math
import os
import re
from pathlib import Path

import pytest

import openkeito
from openkeito import _binary, _output

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "examples"
RLC = EXAMPLES / "rlc.json"
SCAN = EXAMPLES / "three_phase_fault.json"

SCHEDULE = {"format": "openkeito-schedule", "version": "0.1",
            "times": ["2026-11-21T00:00:00+09:00", "2026-11-21T01:00:00+09:00"],
            "series": [{"target": "load/0", "quantity": "active_power_mw", "values": [70.0, 90.0]}]}


def named(document: dict, format: str) -> dict:
    assert (document["format"], document["format_version"]) == (format, "1"), document
    assert (document["tool"], document["version"]) == ("openkeito", openkeito.__version__), document
    return document


def names(directory: Path) -> list[str]:
    return sorted(p.name for p in directory.iterdir())


def test_the_names_are_those_of_the_command():
    source = (ROOT / "crates" / "openkeito-cli" / "src" / "output.rs").read_text(encoding="utf-8")
    constants = dict(re.findall(r'^pub const (\w+): &str = "([^"]+)";', source, re.MULTILINE))
    assert constants.pop("FORMAT_VERSION") == _output.FORMAT_VERSION
    assert set(constants) == {"RUN_SUMMARY", "SCAN_SUMMARY", "BATCH_SUMMARY", "TOPOLOGY", "VALIDATE",
                              "RESULT_BINARY"}
    for name, value in constants.items():
        assert getattr(_output, name) == value
    assert _binary.RESULT_BINARY == _output.RESULT_BINARY


def test_the_binary_layout_is_that_of_the_command():
    source = (ROOT / "crates" / "openkeito-cli" / "src" / "binary.rs").read_text(encoding="utf-8")
    assert 'pub const MAGIC: [u8; 8] = *b"OKBIN\\r\\n\\x1a";' in source
    assert _binary.MAGIC == b"OKBIN\r\n\x1a"
    constants = dict(re.findall(r"^pub const (\w+): (?:u16|usize) = ([^;]+);", source, re.MULTILINE))
    assert int(constants["BINARY_VERSION"]) == _binary.BINARY_VERSION
    assert int(constants["PREFIX_LEN"]) == _binary.PREFIX_LEN
    assert math.prod(int(n) for n in constants["MAX_HEADER_LEN"].split("*")) == _binary.MAX_HEADER_LEN


def test_the_documents_of_the_package(tmp_path):
    named(openkeito.validate(RLC), _output.VALIDATE)
    named(openkeito.validate("{"), _output.VALIDATE)
    named(json.loads(openkeito._native.validate_schedule(json.dumps(SCHEDULE))), _output.VALIDATE)
    named(openkeito.topology(RLC), _output.TOPOLOGY)

    result = openkeito.run(RLC, tmp_path / "run")
    named(result.summary, _output.RUN_SUMMARY)
    assert json.loads((tmp_path / "run" / "summary.json").read_text(encoding="utf-8")) == result.summary
    assert names(tmp_path / "run") == ["events.csv", "result.csv", "summary.json"]
    named(openkeito.run(RLC).summary, _output.RUN_SUMMARY)
    named(openkeito.run("{", check=False).summary, _output.RUN_SUMMARY)
    named(openkeito.run("{", check=False, controller=lambda t, state: None).summary, _output.RUN_SUMMARY)
    named(openkeito.scan(SCAN).summary, _output.SCAN_SUMMARY)
    named(openkeito.scan("{", check=False).summary, _output.SCAN_SUMMARY)

    batch = openkeito.run_batch({"a": RLC, "b": "{"}, tmp_path / "batch")
    named(batch.summary, _output.BATCH_SUMMARY)
    named(batch["a"].summary, _output.RUN_SUMMARY)
    named(batch["b"].summary, _output.RUN_SUMMARY)
    written = json.loads((tmp_path / "batch" / "batch-summary.json").read_text(encoding="utf-8"))
    assert written == batch.summary
    assert names(tmp_path / "batch") == ["a", "batch-metrics.csv", "batch-summary.json"]
    with pytest.raises(openkeito.OpenKeitoError) as refused:
        openkeito.run_batch({"a": RLC}, tmp_path / "batch")
    named(refused.value.summary, _output.BATCH_SUMMARY)


def test_a_file_is_replaced_as_a_whole(tmp_path):
    path = tmp_path / "record.json"
    _output.write_atomic(path, "one\n", overwrite=False)
    assert path.read_bytes() == b"one\n"
    with pytest.raises(FileExistsError):
        _output.write_atomic(path, "two\n", overwrite=False)
    assert path.read_bytes() == b"one\n"
    _output.write_atomic(path, "three\n")
    assert path.read_bytes() == b"three\n"
    assert names(tmp_path) == ["record.json"]


@pytest.mark.parametrize("failing", ["fsync", "replace"])
def test_a_failed_write_leaves_the_old_file_and_nothing_else(tmp_path, monkeypatch, failing):
    path = tmp_path / "record.json"
    path.write_bytes(b"old")

    def fail(*args):
        raise OSError("no space left")

    monkeypatch.setattr(os, failing, fail)
    with pytest.raises(OSError, match="no space left"):
        _output.write_atomic(path, "new")
    assert path.read_bytes() == b"old"
    assert names(tmp_path) == ["record.json"]


def test_the_answers_of_the_mcp_server(tmp_path):
    pytest.importorskip("mcp")
    pytest.importorskip("pandapower")
    from mcp.client import Client

    from openkeito.mcp_server import server

    def call(name, arguments):
        async def go():
            async with Client(server(root=tmp_path)) as c:
                return await c.call_tool(name, arguments)

        r = asyncio.run(go())
        assert not r.is_error, r.content[0].text
        return json.loads(r.content[0].text)

    model = json.loads(RLC.read_text(encoding="utf-8"))
    named(call("list_components", {}), _output.COMPONENTS)
    named(call("validate_model", {"model": model}), _output.VALIDATE)
    named(call("get_topology", {"model": model}), _output.TOPOLOGY)
    dll = {**model, "controls": [{"type": "dll", "name": "c", "path": "c.dll", "inputs": [], "outputs": ["y"]}]}
    named(call("validate_model", {"model": dll}), _output.VALIDATE)
    named(call("run_model", {"model": dll, "out": str(tmp_path / "dll")}), _output.RUN_SUMMARY)
    named(call("run_model", {"model": model, "out": str(tmp_path / "run")}), _output.RUN_SUMMARY)
    query = named(call("query_results", {"out": str(tmp_path / "run"), "max_rows": 3}), _output.QUERY_RESULT)
    assert query["rows_returned"] == 3
    scan = json.loads(SCAN.read_text(encoding="utf-8"))
    named(call("scan_frequency", {"model": scan, "out": str(tmp_path / "scan")}), _output.SCAN_SUMMARY)

    # The files that the tools write are replaced as a whole.
    convert = {"source": "pandapower", "network": "case9", "model_path": str(tmp_path / "net" / "case9.json"),
               "options": {"end_time_s": 0.02}}
    for force in (False, True):
        conv = named(call("convert_network", {**convert, "force": force}), _output.CONVERSION)
    mapping = json.loads(Path(conv["mapping_path"]).read_text(encoding="utf-8"))
    assert (mapping["format"], mapping["format_version"]) == (_output.MAPPING, "1")
    assert mapping["source"] == "pandapower" and mapping["buses"]
    assert names(tmp_path / "net") == ["case9.json", "case9.mapping.json"]

    (tmp_path / "inputs.json").write_text(json.dumps(SCHEDULE), encoding="utf-8")
    plan = named(call("make_schedule", {"network": "case9", "inputs_path": str(tmp_path / "inputs.json"),
                                        "schedule_path": str(tmp_path / "plan.json")}),
                 _output.SCHEDULE_GENERATION)
    schedule = {"source": "pandapower", "network": "case9", "schedule_path": plan["schedule_path"]}
    named(call("run_time_slices", {**schedule, "out": str(tmp_path / "slices"), "options": {"end_time_s": 0.02}}),
          _output.TIME_SLICES)
    options = {"start_time_s": 0.02, "ramp_time_s": 0.02, "settle_time_s": 0.02}
    moves = {**schedule, "out": str(tmp_path / "moves"), "options": options}
    estimate = named(call("run_transitions", {**moves, "estimate_only": True}), _output.TRANSITIONS_ESTIMATE)
    assert estimate["estimate_only"] is True and estimate["steps"] > 0
    named(call("run_transitions", moves), _output.TRANSITIONS)
    named(json.loads((tmp_path / "moves" / "batch-summary.json").read_text(encoding="utf-8")),
          _output.BATCH_SUMMARY)
