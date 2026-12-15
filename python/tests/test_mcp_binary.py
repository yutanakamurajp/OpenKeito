"""The MCP server and the binary result files: run_model and scan_frequency with
result_format="binary", their budget (8 bytes a value), and query_results over
result.okbin and scan.okbin as over the CSV files."""

from __future__ import annotations

import asyncio
import gc
import json
import os
from pathlib import Path

import numpy as np
import pytest

pytest.importorskip("mcp")

from mcp.client import Client  # noqa: E402

from openkeito import _binary, mcp_server  # noqa: E402
from openkeito.mcp_server import Budget, server  # noqa: E402

EXAMPLES = Path(__file__).resolve().parents[2] / "examples"


def call(name: str, arguments: dict, budget: Budget | None = None) -> tuple[bool, object]:
    """(is_error, the tool's JSON document or error text)."""

    async def go():
        async with Client(server(budget=budget)) as c:
            return await c.call_tool(name, arguments)

    r = asyncio.run(go())
    text = r.content[0].text
    return r.is_error, (text if r.is_error else json.loads(text))


def example(name: str = "rlc", **simulation) -> dict:
    model = json.loads((EXAMPLES / f"{name}.json").read_text(encoding="utf-8"))
    model["simulation"].update(simulation)
    if "output_interval_steps" in simulation:
        model["version"] = "0.20"
    return model


def names(directory: Path) -> list[str]:
    return sorted(p.name for p in directory.iterdir())


def without_file(answer: dict) -> dict:
    """The answer without the name of the file, which the note ends with."""
    answer = {k: v for k, v in answer.items() if k != "file"}
    if "note" in answer:
        answer["note"] = answer["note"].split("; or read the file")[0]
    return answer


def test_run_model_writes_a_binary_result_that_query_results_reads(tmp_path):
    error, run = call("run_model", {"model": example(), "out": "csv"})
    assert not error and run["status"] == "completed" and run["result"]["result_format"] == "csv"
    error, binary = call("run_model", {"model": example(), "out": "bin", "result_format": "binary"})
    assert not error and binary["status"] == "completed"
    assert binary["result"]["result_format"] == "binary" and binary["result"]["csv_path"] is None
    assert binary["result"]["binary_path"].endswith("result.okbin")
    assert names(tmp_path / "bin") == ["events.csv", "result.okbin", "summary.json"]

    # The same questions of the two files have the same answers (the numbers are the same bits).
    for arguments in ({}, {"columns": ["I(L1)"]}, {"start": 0.001, "stop": 0.004, "max_rows": 20},
                      {"columns": ["V(n3)", "I(L1)"], "max_rows": 7},
                      {"start": 0.5, "stop": 0.6}, {"start": 0.002, "stop": 0.002}, {"max_rows": 1}):
        error, from_csv = call("query_results", {"out": "csv", **arguments})
        assert not error, from_csv
        error, from_bin = call("query_results", {"out": "bin", **arguments})
        assert not error, from_bin
        assert from_csv["file"].endswith("result.csv") and from_bin["file"].endswith("result.okbin")
        assert without_file(from_bin) == without_file(from_csv), arguments
    error, q = call("query_results", {"out": "bin", "columns": ["I(L1)"], "start": 0.0, "stop": 0.005,
                                      "max_rows": 50})
    assert not error and q["axis"] == "time_s" and q["rows_in_range"] == 5001
    assert q["every"] > 1 and q["truncated"] and q["rows"][-1][0] == 0.005
    assert q["statistics"]["I(L1)"]["max_abs"] > 0


def test_a_binary_scan_is_queried_like_a_text_scan(tmp_path):
    model = example("three_phase_fault")
    assert call("scan_frequency", {"model": model, "out": "csv"})[1]["status"] == "completed"
    error, scan = call("scan_frequency", {"model": model, "out": "bin", "result_format": "binary"})
    assert not error and scan["status"] == "completed" and scan["result"]["binary_path"].endswith("scan.okbin")
    assert names(tmp_path / "bin") == ["scan.okbin", "summary.json"]
    for arguments in ({}, {"start": 100.0, "stop": 400.0, "max_rows": 30},
                      {"columns": ["Zmag(b2.a)"], "max_rows": 1000}):
        a = call("query_results", {"out": "csv", **arguments})[1]
        b = call("query_results", {"out": "bin", **arguments})[1]
        assert b["axis"] == "frequency_hz" and without_file(a) == without_file(b), arguments


def test_a_frequency_list_that_is_not_sorted_is_still_cut_by_value(tmp_path):
    model = example("three_phase_fault")
    model["frequency_scan"] = {**model["frequency_scan"], "frequencies_hz": [300.0, 100.0, 200.0, 50.0]}
    model["frequency_scan"].pop("points", None)
    model["frequency_scan"].pop("start_hz", None)
    model["frequency_scan"].pop("stop_hz", None)
    for fmt, out in (("csv", "u_csv"), ("binary", "u_bin")):
        error, run = call("scan_frequency", {"model": model, "out": out, "result_format": fmt})
        assert not error and run["status"] == "completed", run
    a = call("query_results", {"out": "u_csv", "start": 100.0, "stop": 250.0})[1]
    b = call("query_results", {"out": "u_bin", "start": 100.0, "stop": 250.0})[1]
    assert [r[0] for r in b["rows"]] == [100.0, 200.0] and without_file(a) == without_file(b)


def test_the_budget_counts_eight_bytes_a_value_of_a_binary_file(tmp_path):
    for name in ("rlc", "three_phase_fault", "buck"):
        model = example(name)
        rows = mcp_server._run_size(model)[1]
        error, run = call("run_model", {"model": model, "out": name, "result_format": "binary"})
        assert not error and run["status"] == "completed"
        size = (tmp_path / name / "result.okbin").stat().st_size
        estimate = mcp_server._result_bytes(model, rows, "binary")
        assert size <= estimate < mcp_server._result_bytes(model, rows, "csv") / 2, name
        # Within a few percent of the real size, header and all.
        assert estimate < size * 1.05 + 4096, name

    # A limit that the text file is over and the binary file is not.
    model = example()
    rows = mcp_server._run_size(model)[1]
    limit = mcp_server._result_bytes(model, rows, "csv") - 1
    budget = Budget(max_output_bytes=limit)
    error, text = call("run_model", {"model": model, "out": "refused"}, budget)
    assert error and "max_output_bytes" in text and not (tmp_path / "refused").exists()
    error, run = call("run_model", {"model": model, "out": "allowed", "result_format": "binary"}, budget)
    assert not error and run["status"] == "completed"
    # And the other way: a limit under the binary file refuses it.
    tight = Budget(max_output_bytes=mcp_server._result_bytes(model, rows, "binary") - 1)
    error, text = call("run_model", {"model": model, "out": "tight", "result_format": "binary"}, tight)
    assert error and "max_output_bytes" in text and not (tmp_path / "tight").exists()

    # The scan too.
    scan = example("three_phase_fault")
    error, text = call("scan_frequency", {"model": scan, "out": "s1"}, Budget(max_output_bytes=60_000))
    assert error and "max_output_bytes" in text
    error, run = call("scan_frequency", {"model": scan, "out": "s2", "result_format": "binary"},
                      Budget(max_output_bytes=60_000))
    assert not error and run["status"] == "completed"


def test_a_format_that_does_not_exist_is_refused(tmp_path):
    for tool, model in (("run_model", example()), ("scan_frequency", example("three_phase_fault"))):
        error, text = call(tool, {"model": model, "out": "x", "result_format": "parquet"})
        assert error and "result_format" in text and "'binary'" in text
    assert not (tmp_path / "x").exists()


def test_a_binary_result_that_was_cut_is_read_as_far_as_it_goes(tmp_path):
    error, run = call("run_model", {"model": example(), "out": "cut", "result_format": "binary"})
    assert not error
    file = tmp_path / "cut" / "result.okbin"
    data = file.read_bytes()
    file.write_bytes(data[:-5])
    error, q = call("query_results", {"out": "cut", "columns": ["V(n3)"], "max_rows": 3})
    assert not error and q["rows_in_range"] == 10000 and q["truncated"]
    assert "ends inside a row" in q["note"]
    # A file that is not a result at all.
    file.write_bytes(b"not a result" * 4)
    error, text = call("query_results", {"out": "cut"})
    assert error and "cannot read" in text and "OKBIN" in text
    # A column that is not there is named, with the ones that are.
    file.write_bytes(data)
    error, text = call("query_results", {"out": "cut", "columns": ["nope"]})
    assert error and "no columns ['nope']" in text and "V(n3)" in text
    info = _binary.read_info(file)
    assert info.names == ["V(n3)", "I(L1)"]


def test_a_directory_without_a_result_says_what_it_looks_for(tmp_path):
    (tmp_path / "empty").mkdir()
    error, text = call("query_results", {"out": "empty"})
    assert error and "result.okbin" in text and "scan.okbin" in text


def mapped(file: Path) -> bool:
    """Whether this process still maps `file` (Linux: /proc/self/maps)."""
    with open("/proc/self/maps", encoding="utf-8") as maps:
        return any(str(file) in line for line in maps)


def test_a_refused_query_leaves_the_file_free(tmp_path, monkeypatch):
    """An error of query_results does not keep the mapping alive until the collector runs:
    on Windows the file could not be replaced meanwhile (run_model with force=true failed
    with E300 after it had removed the old summary)."""
    error, run = call("run_model", {"model": example(), "out": "free", "result_format": "binary"})
    assert not error
    file = tmp_path / "free" / "result.okbin"

    def refused(arguments: dict) -> str:
        error, text = call("query_results", {"out": "free", **arguments})
        assert error, text
        return text

    def inside(*args, **kwargs):
        del args, kwargs  # the frame of this error is in the traceback: it keeps no array
        raise RuntimeError("fails while the file is mapped")

    gc.collect()
    gc.disable()
    try:
        assert "no columns ['nope']" in refused({"columns": ["nope"]})
        assert "choose at most 500" in refused({"columns": ["V(n3)"] * 501})
        # An error after the file is mapped.
        with monkeypatch.context() as m:
            m.setattr(np, "searchsorted", inside)
            assert "Error executing tool" in refused({"start": 0.001})
        if os.path.exists("/proc/self/maps"):
            assert not mapped(file)
        # The file is replaced at once, with the collector off.
        error, again = call("run_model", {"model": example(), "out": "free", "result_format": "binary",
                                          "force": True})
        assert not error and again["status"] == "completed"
        file.unlink()
    finally:
        gc.enable()
