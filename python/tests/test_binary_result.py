"""The binary result files (result_format="binary"; docs/model.md, "Binary result
files"): the same numbers as the CSV files, bit for bit, read back with
``load_result`` in memory or memory-mapped, and what a file that was cut gives."""

from __future__ import annotations

import gc
import json
import shutil
import struct
import weakref
from pathlib import Path

import numpy as np
import pytest

import openkeito
from openkeito import _binary, metrics

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "examples"
RLC = EXAMPLES / "rlc.json"
SCAN = EXAMPLES / "three_phase_fault.json"
#: An open-circuit current source: the run fails (E200) after its first rows.
FLOATING = {
    "format": "openkeito-model", "version": "0.1",
    "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
    "components": [
        {"type": "current_source", "name": "J1", "nodes": ["gnd", "n1"], "waveform": {"type": "dc", "value": 1.0}},
        {"type": "switch", "name": "SW1", "nodes": ["n1", "n2"], "initially_closed": True,
         "open_time_s": 1e-5, "open_at_current_zero": False},
        {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 1.0},
    ],
}


def names(directory: Path) -> list[str]:
    return sorted(p.name for p in directory.iterdir())


def same_bits(a: np.ndarray, b: np.ndarray) -> bool:
    """The two arrays hold the same bits (a NaN equals a NaN)."""
    a, b = np.asarray(a, dtype="<f8"), np.asarray(b, dtype="<f8")
    return a.shape == b.shape and a.tobytes() == b.tobytes()


@pytest.fixture
def runs(tmp_path):
    """The RLC example run into memory, into a CSV directory and a binary one."""
    memory = openkeito.run(RLC)
    openkeito.run(RLC, tmp_path / "csv")
    binary = openkeito.run(RLC, tmp_path / "bin", result_format="binary")
    return memory, tmp_path / "csv", tmp_path / "bin", binary


def test_a_binary_run_holds_the_bits_of_the_run_in_memory(runs):
    memory, csv_dir, bin_dir, binary = runs
    assert names(bin_dir) == ["events.csv", "result.okbin", "summary.json"]
    assert names(csv_dir) == ["events.csv", "result.csv", "summary.json"]
    # The run that wrote the file returns the same rows as one that kept them in memory.
    assert same_bits(binary.time, memory.time)
    assert same_bits(binary["V(n3)"], memory["V(n3)"])
    loaded = openkeito.load_result(bin_dir)
    assert loaded.columns == memory.columns
    assert same_bits(loaded.time, memory.time)
    for column in memory.columns:
        assert same_bits(loaded[column], memory[column]), column
    assert loaded.status == "completed" and loaded.ok and loaded.code == 0
    # The CSV file holds the shortest text of the same number: it reads back to the same bits.
    from_csv = openkeito.load_result(csv_dir)
    assert same_bits(from_csv.time, memory.time)
    for column in memory.columns:
        assert same_bits(from_csv[column], memory[column]), column
    # And the binary file is much smaller.
    assert (bin_dir / "result.okbin").stat().st_size * 2 < (csv_dir / "result.csv").stat().st_size


def test_the_summary_names_the_format_and_the_file(runs):
    memory, csv_dir, bin_dir, binary = runs
    assert memory.summary["result"]["result_format"] == "csv"
    assert memory.summary["result"]["csv_path"] is None and memory.summary["result"]["binary_path"] is None
    csv_summary = json.loads((csv_dir / "summary.json").read_text(encoding="utf-8"))
    assert csv_summary["result"]["result_format"] == "csv"
    assert csv_summary["result"]["csv_path"].endswith("result.csv") and csv_summary["result"]["binary_path"] is None
    summary = json.loads((bin_dir / "summary.json").read_text(encoding="utf-8"))
    assert summary == binary.summary
    assert summary["format_version"] == "1"
    assert summary["result"]["result_format"] == "binary"
    assert summary["result"]["csv_path"] is None and summary["result"]["binary_path"].endswith("result.okbin")
    for key in ("rows", "last_time_s", "time_column", "columns", "statistics"):
        assert summary["result"][key] == csv_summary["result"][key]
    info = _binary.read_info(bin_dir / "result.okbin")
    assert info.complete_rows == summary["result"]["rows"] and info.trailing_bytes == 0
    assert info.header["columns"] == summary["result"]["columns"]
    assert info.header["version"] == openkeito.__version__ and info.kind == "run" and info.axis_name == "time_s"


def test_a_binary_scan_and_a_batch(tmp_path):
    scan = openkeito.scan(SCAN)
    written = openkeito.scan(SCAN, tmp_path / "scan", result_format="binary")
    assert names(tmp_path / "scan") == ["scan.okbin", "summary.json"]
    assert written.summary["result"]["binary_path"].endswith("scan.okbin")
    loaded = openkeito.load_result(tmp_path / "scan")
    assert loaded.frequency[0] == 10.0 and len(loaded.frequency) == 250
    assert same_bits(loaded.frequency, scan.frequency)
    for column in scan.columns:
        assert same_bits(loaded[column], scan[column]), column
    assert loaded.to_pandas().index.name == "frequency_hz"

    batch = openkeito.run_batch({"a": RLC, "c": RLC}, tmp_path / "batch", result_format="binary", keep_rows=True)
    assert names(tmp_path / "batch") == ["a", "batch-metrics.csv", "batch-summary.json", "c"]
    assert names(tmp_path / "batch" / "a") == ["events.csv", "model.json", "result.okbin", "summary.json"]
    again = openkeito.load_result(tmp_path / "batch" / "c")
    assert same_bits(again.time, batch["c"].time) and same_bits(again["I(L1)"], batch["c"]["I(L1)"])


def test_the_run_can_leave_the_rows_on_disk(tmp_path):
    result = openkeito.run(RLC, tmp_path / "out", result_format="binary", keep_rows=False)
    assert result.ok and len(result.time) == 0 and result.columns == []
    assert result.summary["result"]["rows"] == 10001
    assert len(openkeito.load_result(tmp_path / "out").time) == 10001
    scan = openkeito.scan(SCAN, tmp_path / "scan", result_format="binary", keep_rows=False)
    assert len(scan.frequency) == 0 and scan.summary["result"]["rows"] == 250


def test_a_format_that_does_not_exist_is_refused_before_the_run(tmp_path):
    for bad in ("okbin", "CSV", "", None, 1):
        with pytest.raises(ValueError, match="result_format"):
            openkeito.run(RLC, tmp_path / "x", result_format=bad)
        with pytest.raises(ValueError, match="result_format"):
            openkeito.scan(SCAN, tmp_path / "x", result_format=bad)
        with pytest.raises(ValueError, match="result_format"):
            openkeito.run_batch({"a": RLC}, tmp_path / "x", result_format=bad)
    with pytest.raises(ValueError, match="result_format"):  # also without a directory, and a model that is not read
        openkeito.run("nothing.json", result_format="parquet")
    with pytest.raises(ValueError, match="keep_rows"):
        openkeito.run(RLC, keep_rows="yes")
    assert not (tmp_path / "x").exists()


def test_a_forced_run_in_the_other_format_leaves_one_result_file(tmp_path):
    out = tmp_path / "out"
    openkeito.run(RLC, out)
    with pytest.raises(openkeito.OpenKeitoError):
        openkeito.run(RLC, out, result_format="binary")
    openkeito.run(RLC, out, force=True, result_format="binary")
    assert names(out) == ["events.csv", "result.okbin", "summary.json"]
    openkeito.run(RLC, out, force=True)
    assert names(out) == ["events.csv", "result.csv", "summary.json"]


def test_a_failed_run_leaves_a_partial_that_reads(tmp_path):
    result = openkeito.run(FLOATING, tmp_path / "out", check=False, result_format="binary")
    assert result.status == "failed" and result.summary["errors"][0]["code"] == "E200"
    loaded = openkeito.load_result(tmp_path / "out")
    assert loaded.status == "failed" and not loaded.ok and loaded.code == 1
    assert len(loaded.time) == result.summary["result"]["rows"] >= 1
    assert same_bits(loaded.time, result.time)
    with pytest.raises(openkeito.OpenKeitoError):
        loaded.raise_for_status()


def test_mmap_shares_the_file_and_closes_with_the_block(runs):
    memory, _, bin_dir, _ = runs
    with openkeito.load_result(bin_dir, mmap=True) as result:
        owner = weakref.ref(result._owner)
        assert isinstance(result._owner, np.memmap) and not result.time.flags.writeable
        # The arrays are views of the one mapping: no copy.
        assert np.shares_memory(result["V(n3)"], result._owner)
        assert np.shares_memory(result.time, result._owner)
        assert same_bits(result["I(L1)"], memory["I(L1)"])
        assert result.time.strides == (3 * 8,)
    assert result._closed and result._owner is None
    with pytest.raises(ValueError, match="closed"):
        result["V(n3)"]
    with pytest.raises(ValueError, match="closed"):
        result.to_pandas()
    gc.collect()
    assert owner() is None  # nothing keeps the mapping
    result.close()  # a second close is nothing
    # A result in memory is not affected by close().
    kept = openkeito.run(RLC)
    with kept:
        pass
    assert len(kept.time) == 10001 and kept["V(n3)"].shape == (10001,)


def test_the_file_can_be_replaced_after_the_block(tmp_path):
    out = tmp_path / "out"
    openkeito.run(RLC, out, result_format="binary", keep_rows=False)
    with openkeito.load_result(out, mmap=True) as result:
        assert result["V(n3)"][-1] != 0
    openkeito.run(RLC, out, force=True, result_format="binary", keep_rows=False)  # --force removes the mapped file
    shutil.rmtree(out)


def test_the_copies_of_a_result_are_those_of_the_table(runs):
    memory, _, bin_dir, _ = runs
    # In memory: the columns are rows of the array of the run, and the values of
    # the DataFrame are that array.
    assert memory["V(n3)"].flags.c_contiguous
    frame = memory.to_pandas(copy=False)
    assert np.shares_memory(frame["V(n3)"].to_numpy(), memory["V(n3)"])
    own = memory.to_pandas()
    assert not np.shares_memory(own["V(n3)"].to_numpy(), memory["V(n3)"])
    assert own.equals(frame) and list(own.columns) == memory.columns and own.index.name == "time_s"
    # Read into memory: one array, every column a strided view of it.
    loaded = openkeito.load_result(bin_dir)
    assert loaded._owner is None and loaded["V(n3)"].base is not None
    assert np.shares_memory(loaded["V(n3)"], loaded["I(L1)"].base)
    shared = loaded.to_pandas(copy=False)
    assert np.shares_memory(shared["V(n3)"].to_numpy(), loaded["V(n3)"])
    assert not np.shares_memory(loaded.to_pandas()["V(n3)"].to_numpy(), loaded["V(n3)"])
    # Mapped: the DataFrame is a view of the file.
    with openkeito.load_result(bin_dir, mmap=True) as mapped:
        view = mapped.to_pandas(copy=False)
        assert np.shares_memory(view["V(n3)"].to_numpy(), mapped._owner)
        assert same_bits(view["V(n3)"].to_numpy(), memory["V(n3)"])
        assert same_bits(view.index.to_numpy(), memory.time)
        copied = mapped.to_pandas()
        assert not np.shares_memory(copied["V(n3)"].to_numpy(), mapped._owner)
    assert same_bits(copied["V(n3)"].to_numpy(), memory["V(n3)"])  # the copy outlives the block


def test_a_file_that_is_cut(tmp_path):
    out = tmp_path / "out"
    openkeito.run(RLC, out, result_format="binary", keep_rows=False)
    file = out / "result.okbin"
    whole = file.read_bytes()
    info = _binary.read_info(file)
    row = info.column_count * 8

    # Cut inside the last row: refused, unless the whole rows are asked for.
    file.write_bytes(whole[:-5])
    with pytest.raises(ValueError, match="ends inside a row.*allow_partial"):
        openkeito.load_result(out)
    with pytest.raises(ValueError, match="allow_partial"):
        openkeito.load_result(file, mmap=True)
    with pytest.raises(ValueError, match="allow_partial"):
        metrics.read_result(out)
    for mmap in (False, True):
        with openkeito.load_result(out, mmap=mmap, allow_partial=True) as partial:
            assert len(partial.time) == 10000
            assert partial.summary["result"]["truncated_bytes"] == row - 5
            assert partial["V(n3)"][-1] == openkeito.load_result(file, allow_partial=True)["V(n3)"][-1]

    # Cut at a row: the rows are whole, but summary.json says there were more.
    file.write_bytes(whole[:info.data_offset + 9000 * row])
    with pytest.raises(ValueError, match="holds 9000 rows and summary.json says 10001"):
        openkeito.load_result(out)
    assert len(openkeito.load_result(out, allow_partial=True).time) == 9000
    # A file alone has no summary to differ from.
    alone = openkeito.load_result(file)
    assert len(alone.time) == 9000 and alone.status == "unknown" and not alone.ok

    # No row at all, and the empty array of a result without rows.
    file.write_bytes(whole[:info.data_offset])
    for mmap in (False, True):
        empty = openkeito.load_result(file, mmap=mmap)
        assert empty.time.shape == (0,) and empty["V(n3)"].shape == (0,)
        assert empty.to_pandas(copy=False).shape == (0, 2)
        empty.close()


def test_a_file_that_is_not_a_binary_result_is_refused(tmp_path):
    out = tmp_path / "out"
    openkeito.run(RLC, out, result_format="binary", keep_rows=False)
    whole = (out / "result.okbin").read_bytes()
    info = _binary.read_info(out / "result.okbin")

    def broken(name: str, data: bytes) -> Path:
        path = tmp_path / name
        path.write_bytes(data)
        return path

    def patch(offset: int, fmt: str, value: int) -> bytes:
        return whole[:offset] + struct.pack(fmt, value) + whole[offset + struct.calcsize(fmt):]

    cases = {
        "short": (whole[:10], "less than the prefix"),
        "magic": (b"XKBIN\r\n\x1a" + whole[8:], "magic"),
        "converted": (whole.replace(b"\r\n", b"\n", 1), "magic|header|data"),
        "version": (patch(8, "<H", 2), "binary version 2"),
        "flags": (patch(10, "<H", 1), "flags"),
        "header too large": (patch(12, "<I", 1 << 30), "larger than"),
        "no axis": (patch(16, "<I", 0), "no axis"),
        "columns": (patch(16, "<I", 5), "lists 2 columns"),
        "offset": (patch(20, "<I", info.data_offset + 1), "data offset"),
        "offset before the header": (patch(20, "<I", 16), "data offset"),
        "ends in the header": (whole[:info.data_offset - 12], "ends|header"),
        "not json": (whole[:24] + b"x" * (info.data_offset - 24) + whole[info.data_offset:], "JSON"),
    }
    for label, (data, message) in cases.items():
        path = broken(label.replace(" ", "_") + ".okbin", data)
        with pytest.raises(ValueError, match=message):
            openkeito.load_result(path)
        with pytest.raises(ValueError):
            openkeito.load_result(path, allow_partial=True)
    # A header of another format, or with another layout.
    header = dict(info.header)
    for key, value in (("format", "other"), ("dtype", "f32"), ("endianness", "big"), ("layout", "column_major"),
                       ("format_version", "2"), ("kind", "table")):
        text = json.dumps({**header, key: value}, separators=(",", ":")).encode()
        padded = text + b"\0" * (-(24 + len(text)) % 8)
        prefix = whole[:12] + struct.pack("<I", len(text)) + whole[16:20] + struct.pack("<I", 24 + len(padded))
        with pytest.raises(ValueError):
            openkeito.load_result(broken("other.okbin", prefix + padded + whole[info.data_offset:]))
    # The padding after the header is zero bytes, and the data starts right after it.
    for extra in range(8):
        text = json.dumps({**header, "note": "x" * extra}, separators=(",", ":")).encode()
        if (-(24 + len(text))) % 8:
            break
    gap = -(24 + len(text)) % 8
    prefix = whole[:12] + struct.pack("<I", len(text)) + whole[16:20] + struct.pack("<I", 24 + len(text) + gap)
    body = whole[info.data_offset:]
    assert _binary.read_info(broken("padded.okbin", prefix + text + b"\0" * gap + body)).complete_rows == 10001
    with pytest.raises(ValueError, match="padding"):
        openkeito.load_result(broken("dirty.okbin", prefix + text + b"\0" * (gap - 1) + b"\x01" + body))
    with pytest.raises(ValueError, match="data offset"):
        openkeito.load_result(broken("far.okbin", prefix[:20] + struct.pack("<I", 24 + len(text) + gap + 8)
                                     + text + b"\0" * (gap + 8) + body))
    # Text is not binary, and a missing or ambiguous directory is an error of its own.
    with pytest.raises(ValueError, match="mmap"):
        openkeito.run(RLC, tmp_path / "csv")
        openkeito.load_result(tmp_path / "csv", mmap=True)
    with pytest.raises(FileNotFoundError):
        openkeito.load_result(tmp_path)
    (out / "result.csv").write_text("time_s\n", encoding="utf-8")
    with pytest.raises(ValueError, match="more than one"):
        openkeito.load_result(out)


def test_a_text_scan_and_a_cut_text_file(tmp_path):
    scan = openkeito.scan(SCAN, tmp_path / "scan")
    loaded = openkeito.load_result(tmp_path / "scan")
    assert loaded.frequency[0] == 10.0 and loaded.status == "completed"
    for column in scan.columns:
        assert same_bits(loaded[column], scan[column]), column
    # A cut line is a row that is not whole; an empty cell is NaN.
    file = tmp_path / "scan" / "scan.csv"
    text = file.read_text(encoding="utf-8")
    cut = text[:text.rindex(",") - 3]
    file.write_text(cut, encoding="utf-8")
    with pytest.raises(ValueError, match="allow_partial"):
        openkeito.load_result(tmp_path / "scan")
    partial = openkeito.load_result(tmp_path / "scan", allow_partial=True)
    assert len(partial.frequency) == 249
    single = tmp_path / "gaps.csv"
    single.write_text("time_s,a,b\n0,1,\n1,,4\n", encoding="utf-8")
    gaps = openkeito.load_result(single)
    assert gaps.time.tolist() == [0.0, 1.0] and np.isnan(gaps["b"][0]) and np.isnan(gaps["a"][1])
    assert gaps.status == "unknown"
    empty = tmp_path / "empty.csv"
    empty.write_text("", encoding="utf-8")
    with pytest.raises(ValueError, match="empty"):
        openkeito.load_result(empty)


def test_a_missing_value_is_the_quiet_nan(tmp_path):
    """A column that does not exist at a frequency (an empty cell in scan.csv) is a
    NaN of the one pattern in the binary file."""
    path = tmp_path / "gaps.okbin"
    header = json.dumps({
        "format": _binary.RESULT_BINARY, "format_version": "1", "tool": "openkeito", "version": "0",
        "kind": "scan", "dtype": "f64", "endianness": "little", "layout": "row_major",
        "axis": {"name": "frequency_hz", "unit": "Hz"},
        "columns": [{"name": "z", "kind": "impedance", "unit": "ohm", "target": "b"}]}).encode()
    padded = header + b"\0" * (-(24 + len(header)) % 8)
    nan = struct.pack("<Q", 0x7FF8_0000_0000_0000)
    rows = struct.pack("<dd", 10.0, 1.5) + struct.pack("<d", 20.0) + nan
    path.write_bytes(_binary.MAGIC + struct.pack("<HHIII", 1, 0, len(header), 2, 24 + len(padded)) + padded + rows)
    loaded = openkeito.load_result(path)
    assert loaded.frequency.tolist() == [10.0, 20.0] and loaded["z"][0] == 1.5 and np.isnan(loaded["z"][1])


def test_metrics_reads_both_formats(runs, tmp_path):
    memory, csv_dir, bin_dir, _ = runs
    from_csv = metrics.read_result(csv_dir)
    from_bin = metrics.read_result(bin_dir)
    from_file = metrics.read_result(bin_dir / "result.okbin")
    assert list(from_bin) == list(from_csv) == ["time_s", *memory.columns]
    for name in from_csv:
        assert same_bits(from_bin[name], from_csv[name]) and same_bits(from_file[name], from_csv[name])
        assert isinstance(from_bin[name], np.ndarray) and from_bin[name].ndim == 1
    # By its first bytes, whatever it is called.
    renamed = tmp_path / "result.dat"
    shutil.copy(bin_dir / "result.okbin", renamed)
    assert same_bits(metrics.read_result(renamed)["I(L1)"], from_csv["I(L1)"])
