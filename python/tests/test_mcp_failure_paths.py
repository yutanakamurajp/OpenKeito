"""Failures of the file system and of the input, through the Python package
and the MCP server: the answer is a document with the diagnostic (or a tool
error that says why), never a traceback of the native layer, and an output
directory holds no summary.json that is not that of the run. The failures
that the system cannot be made to give here (a full disk, a rename or a
thread that fails) are injected in the tests of openkeito-cli."""

from __future__ import annotations

import asyncio
import json
import os
import shutil
from pathlib import Path

import pytest

import openkeito

EXAMPLES = Path(__file__).resolve().parents[2] / "examples"


def _old_result_with_a_file_that_cannot_be_removed(out: Path) -> None:
    """A completed run in `out` whose events.csv is a directory: removing it
    fails on every system."""
    openkeito.run(EXAMPLES / "rlc.json", out)
    (out / "events.csv").unlink()
    (out / "events.csv").mkdir()


def test_an_output_path_that_is_a_file_raises_e300(tmp_path):
    out = tmp_path / "out"
    out.write_text("a file", encoding="utf-8")
    with pytest.raises(openkeito.OpenKeitoError) as e:
        openkeito.run(EXAMPLES / "rlc.json", out)
    assert e.value.diagnostics[0]["code"] == "E300"
    result = openkeito.run(EXAMPLES / "rlc.json", out, check=False)
    assert result.code == 2 and result.status == "failed"
    result = openkeito.scan(EXAMPLES / "three_phase_fault.json", out, check=False)
    assert result.code == 2 and result.summary["errors"][0]["code"] == "E300"
    for jobs in (1, 2):
        with pytest.raises(openkeito.OpenKeitoError) as e:
            openkeito.run_batch({"a": EXAMPLES / "rlc.json", "b": EXAMPLES / "rlc.json"}, out, jobs=jobs)
        assert e.value.diagnostics[0]["code"] == "E300"
        assert "cases" not in e.value.summary
    assert out.read_text(encoding="utf-8") == "a file"


def test_a_forced_run_over_a_file_it_cannot_remove_raises_e300(tmp_path):
    out = tmp_path / "out"
    _old_result_with_a_file_that_cannot_be_removed(out)
    with pytest.raises(openkeito.OpenKeitoError) as e:
        openkeito.run(EXAMPLES / "rlc.json", out, force=True)
    assert e.value.diagnostics[0]["code"] == "E300"
    assert "the old result cannot be removed" in e.value.diagnostics[0]["message"]
    # summary.json went first: what is left does not pass for a result.
    assert sorted(os.listdir(out)) == ["events.csv"]


@pytest.mark.parametrize("text", ["", "{\"format\": \"openkeito-model\", \"version\": \"0.1\", \"simul"])
def test_a_model_cut_short_raises_e001(tmp_path, text):
    model = tmp_path / "cut.json"
    model.write_text(text, encoding="utf-8")
    out = tmp_path / "out"
    with pytest.raises(openkeito.OpenKeitoError) as e:
        openkeito.run(model, out)
    assert e.value.diagnostics[0]["code"] == "E001"
    assert e.value.summary["status"] == "failed"
    assert not out.exists()


@pytest.mark.parametrize("name, message", [("latin1.json", "not UTF-8"), ("missing.json", "cannot be read")])
def test_a_model_file_that_cannot_be_read_is_e300(tmp_path, name, message):
    model = tmp_path / name
    if name == "latin1.json":
        model.write_bytes(b"{\"name\": \"caf\xe9\"}")
    for given in (model, str(model)):
        for call in (lambda: openkeito.run(given, tmp_path / "out"),
                     lambda: openkeito.run(given, controller=lambda t, state: None),
                     lambda: openkeito.scan(given)):
            with pytest.raises(openkeito.OpenKeitoError) as e:
                call()
            (error,) = e.value.diagnostics
            assert error["code"] == "E300" and message in error["message"] and error["hint"]
            assert error["path"] == str(model)
            assert e.value.summary["status"] == "failed"
        result = openkeito.run(given, check=False)
        assert result.code == 2 and result.status == "failed" and len(result.time) == 0
        assert result.summary["format"] == "openkeito-run-summary"
        assert openkeito.scan(given, check=False).summary["format"] == "openkeito-scan-summary"
        # validate and topology answer with their document, as the command.
        for document, format in ((openkeito.validate(given), "openkeito-validate"),
                                 (openkeito.topology(given), "openkeito-topology")):
            assert document["format"] == format and document["valid"] is False
            assert [d["code"] for d in document["errors"]] == ["E300"]
    assert not (tmp_path / "out").exists()

    # A batch: refused before anything runs, the error under its case.
    with pytest.raises(openkeito.OpenKeitoError) as e:
        openkeito.run_batch({"rlc": EXAMPLES / "rlc.json", "bad": model}, tmp_path / "batch")
    assert "cases" not in e.value.summary and e.value.summary["format"] == "openkeito-batch-summary"
    (error,) = e.value.diagnostics
    assert error["code"] == "E300" and error["path"] == f'case "bad": {model}'
    assert not (tmp_path / "batch").exists()


def _call(name: str, arguments: dict) -> tuple[bool, object]:
    """(is_error, the tool's JSON document or error text)."""
    pytest.importorskip("mcp")
    from mcp.client import Client

    from openkeito.mcp_server import server

    async def go():
        async with Client(server()) as c:
            return await c.call_tool(name, arguments)

    r = asyncio.run(go())
    text = r.content[0].text
    return r.is_error, (text if r.is_error else json.loads(text))


def test_mcp_run_model_answers_failures_with_their_diagnostic(tmp_path):
    # The root of the server is tmp_path (conftest.py).
    rlc = Path(shutil.copy(EXAMPLES / "rlc.json", tmp_path / "rlc.json"))

    # An output path that is a file: the run's own E300.
    out = tmp_path / "file"
    out.write_text("a file", encoding="utf-8")
    error, summary = _call("run_model", {"path": str(rlc), "out": str(out)})
    assert not error and summary["status"] == "failed"
    assert summary["errors"][0]["code"] == "E300"
    assert out.read_text(encoding="utf-8") == "a file"

    # An old result that cannot be removed: E300, and no summary.json.
    out = tmp_path / "old"
    _old_result_with_a_file_that_cannot_be_removed(out)
    error, summary = _call("run_model", {"path": str(rlc), "out": str(out), "force": True})
    assert not error and summary["errors"][0]["code"] == "E300"
    assert sorted(os.listdir(out)) == ["events.csv"]

    # A model file cut short: E001 with where it ends.
    cut = tmp_path / "cut.json"
    cut.write_text(rlc.read_text(encoding="utf-8")[:100], encoding="utf-8")
    error, summary = _call("run_model", {"path": str(cut), "out": str(tmp_path / "cut")})
    assert not error and summary["status"] == "failed"
    assert summary["errors"][0]["code"] == "E001" and summary["errors"][0]["path"].startswith("line ")
    assert not (tmp_path / "cut").exists()

    # A model file that is not UTF-8: a tool error that says so.
    latin1 = tmp_path / "latin1.json"
    latin1.write_bytes(b"{\"name\": \"caf\xe9\"}")
    error, text = _call("run_model", {"path": str(latin1), "out": str(tmp_path / "latin1")})
    assert error and "not UTF-8" in text
    assert not (tmp_path / "latin1").exists()
