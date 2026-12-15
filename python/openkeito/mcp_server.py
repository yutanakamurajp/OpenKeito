"""MCP server of OpenKeito (stdio): validate, run, query, convert, schedule.

Start it with ``openkeito-mcp`` (or ``python -m openkeito.mcp_server``) and
register that command in an MCP client. Every tool returns a JSON document.
Results are written to output directories that the client names; the
tools return their summaries and paths, and ``query_results`` reads the
recorded values back in pieces.

The documents and diagnostics are those of the ``openkeito`` command and the
Python package (docs/model.md): a run is good only when its summary's status is
"completed"; then check its events and warnings.

A mistake in the model comes back as the document with its diagnostics; a
mistake in the call (a file that cannot be read, an unknown name, a file that
exists already) is a tool error whose message says what to change. No tool
replaces an existing file or result unless ``force`` is given, and no answer
is larger than the limits below: what is left out is named in the answer,
with where to read it.

The tools read and write only under one folder, the root: the working
directory in which the server starts, or ``--root <folder>``, or the
environment variable ``OPENKEITO_MCP_ROOT``. Every path that a tool is given
is taken from the root when it is relative, resolved (``..``, symbolic links,
junctions) and refused when it then lies outside the root. ``--allow-any-path``
lifts the limit; the server says so on standard error when it starts. The
Python API and the ``openkeito`` command have no such limit.

The tools also have a resource budget (``Budget``): limits on the size of a
model, the number of its components, the time steps, the rows and bytes of the
results, the cases of a batch and the estimated wall time. What is over a limit
is refused before any output file or directory is made or changed. The options
``--max-...`` (or the environment variables ``OPENKEITO_MCP_MAX_...``) change
single limits; ``--no-budget`` lifts them all.
"""

from __future__ import annotations

import argparse
import csv
import inspect
import json
import math
import os
import sys
import time
from dataclasses import asdict, dataclass, fields
from pathlib import Path
from collections.abc import Mapping
from typing import Any, Iterator

import numpy as np

import openkeito
from openkeito import _binary, _output

__all__ = ["Budget", "server", "main"]

INSTRUCTIONS = """OpenKeito is an electromagnetic transient (EMT) simulator. Models are JSON documents:
read get_schema and list_components instead of guessing field names; units are part of the
field names. Validate before running and fix every diagnostic by its hint; get_topology returns
the connections of a model (components, terminals, nodes, buses, controls, signals and
diagnostics). Give every run a new
output directory. A run is good only when the summary's status is "completed"; then check its
events and warnings before reading values with query_results. Power-flow networks (pandapower
or PowSyBl/CGMES) convert into models that start from their power flow; schedules (values of
network elements over time) and disturbances run as time slices in parallel; run_transitions
follows a schedule from one time to the next with machines and converters under control, each
interval as a case of its own or (chain=true) all times in one run. The server has a resource
budget (model size, components, time steps, result rows and bytes, cases, estimated wall time):
a call over a limit is refused before anything is written, and the message says what to change."""

#: The environment variable that names the root when --root is not given.
ROOT_VARIABLE = "OPENKEITO_MCP_ROOT"

#: Names that Windows gives to devices in every folder, whatever follows the first dot.
WINDOWS_DEVICES = frozenset(["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
                            + [f"{port}{n}" for port in ("COM", "LPT") for n in "0123456789¹²³"])

#: Values (rows times the axis and the columns) in one answer of query_results.
MAX_VALUES = 20_000
#: Columns in one answer of query_results.
MAX_COLUMNS = 500
#: Above this many columns a summary gives the column names instead of the per-column lists.
MAX_SUMMARY_COLUMNS = 50
#: Column names in a summary.
MAX_COLUMN_NAMES = 2000
#: Cases in the answer of run_time_slices.
MAX_CASES = 200
#: Diagnostics per case that did not complete.
MAX_CASE_ERRORS = 3

#: The modules and classes of the objects that pandapower writes into a network's JSON file.
PANDAPOWER_JSON_MODULES = ("builtins", "geopandas", "networkx", "numpy", "pandapower", "pandas", "shapely")
BUILTIN_JSON_CLASSES = frozenset({"complex", "tuple", "set", "frozenset"})
PANDAS_JSON_CLASSES = frozenset({
    "DataFrame", "Series", "Index", "RangeIndex", "MultiIndex", "DatetimeIndex",
    "TimedeltaIndex", "PeriodIndex", "CategoricalIndex", "IntervalIndex", "NumericIndex",
    "Int64Index", "UInt64Index", "Float64Index",
})
NUMPY_JSON_CLASSES = frozenset({
    "array", "ndarray", "dtype", "bool", "bool_", "bytes_", "str_", "object_",
    "int8", "int16", "int32", "int64", "intp", "int_",
    "uint8", "uint16", "uint32", "uint64", "uintp", "uint",
    "float16", "float32", "float64", "float96", "float128", "longdouble",
    "complex64", "complex128", "complex192", "complex256", "clongdouble",
    "datetime64", "timedelta64", "byte", "ubyte", "short", "ushort", "intc", "uintc",
    "longlong", "ulonglong", "half", "single", "double", "csingle", "cdouble",
})
MAX_WARNINGS = 50
PICKLE_SUFFIXES = (".p", ".pkl", ".pickle")
POWSYBL_FORMATS = "CGMES, XIIDM, UCTE, IEEE-CDF, MATPOWER, PSS/E or PowerFactory"

#: Bytes of one value of a result file with its comma, at most (a number such
#: as -1.2345678901234567e-308).
BYTES_PER_VALUE = 25
#: Bytes of one value of a binary result file (result_format "binary").
BINARY_BYTES_PER_VALUE = 8
#: Bytes of the prefix of a binary result file and of the parts of its JSON
#: header that do not depend on the columns (see _binary_header_bytes).
BINARY_HEADER_BYTES = 400
RESULT_FORMATS = ("csv", "binary")
#: Time steps of the short run that estimates the wall time.
CALIBRATION_STEPS = 200
#: run_model and run_time_slices estimate the wall time only from this many
#: time steps times (components and control blocks + 1), summed over the
#: cases: smaller runs are not worth a short run of their own.
CALIBRATION_WORK = 10_000_000
#: The prefix of the environment variables that change single limits.
BUDGET_VARIABLE_PREFIX = "OPENKEITO_MCP_"


@dataclass(frozen=True)
class Budget:
    """The resource limits of the MCP server's tools; None is no limit.

    max_model_bytes: size of a model, as a file or as an inline document.
    max_components: components and control blocks of one model together.
    max_steps: time steps, summed over the cases of a call.
    max_output_rows: rows of result.csv (or frequencies of scan.csv), summed
    over the cases.
    max_output_bytes: size of the result files as estimated before the run
    (BYTES_PER_VALUE a value of a CSV file, BINARY_BYTES_PER_VALUE of a binary
    file, and the model.json of a case of a batch).
    max_cases: cases of run_time_slices, intervals of run_transitions, times of
    make_schedule.
    max_estimated_wall_s: wall time as estimated from a short run, summed over
    the cases.

    A value that is not a positive finite number (a whole number, except for
    the seconds) raises ValueError."""

    max_model_bytes: int | None = 10 * 1024 * 1024
    max_components: int | None = 5_000
    max_steps: int | None = 10_000_000
    max_output_rows: int | None = 1_000_000
    max_output_bytes: int | None = 512 * 1024 * 1024
    max_cases: int | None = 100
    max_estimated_wall_s: float | None = 120.0

    def __post_init__(self) -> None:
        for f in fields(self):
            value = getattr(self, f.name)
            if value is None:
                continue
            seconds = f.name == "max_estimated_wall_s"
            kinds = (int, float) if seconds else int
            if isinstance(value, bool) or not isinstance(value, kinds) or not 0 < value < math.inf:
                raise ValueError(f"{f.name} is {value!r}; give a positive {'number' if seconds else 'whole number'}"
                                 " (None: no limit)")

    @classmethod
    def unbounded(cls) -> "Budget":
        """No limit at all."""
        return cls(**{f.name: None for f in fields(cls)})


def _option(limit: str) -> str:
    return "--" + limit.replace("_", "-")


def _variable(limit: str) -> str:
    return BUDGET_VARIABLE_PREFIX + limit.upper()


def _tool_error(message: str) -> Exception:
    from mcp.server.mcpserver.exceptions import ToolError

    return ToolError(message)


def _dll_refusal(source: Any) -> list[dict[str, Any]]:
    """E321 for every control block of type "dll" of a model (a dict or JSON
    text): the server never loads a DLL, which would run as code of the
    server, whatever the build of the package."""
    try:
        data = json.loads(source) if isinstance(source, str) else source
    except ValueError:
        return []
    controls = data.get("controls") if isinstance(data, Mapping) else None
    if not isinstance(controls, list):
        return []
    return [
        {"code": "E321", "severity": "error", "path": f"controls[{i}]",
         "message": f"\"{c.get('name', '')}\" is a dll block, and the MCP server does not load control DLLs",
         "hint": "A control DLL runs as code of the program that loads it. Run models with dll blocks "
                 "yourself with `openkeito run` built with the feature dll (Windows x64), not through "
                 "the MCP server."}
        for i, c in enumerate(controls)
        if isinstance(c, Mapping) and c.get("type") == "dll"
    ]


def _shown(value: float) -> str:
    if value >= 10**15:
        return f"{float(value):.3g}" if value < 10**300 else "more than 1e300"
    return f"{value:.3g}" if isinstance(value, float) else str(value)


def _excess(budget: Budget, limit: str, what: str, value: float, adjust: str) -> str:
    """The message of a call that is over a limit of the server."""
    return (f"over the budget of this server ({limit}): {what} {_shown(value)}, and the limit is "
            f"{_shown(getattr(budget, limit))}. {adjust}, or start openkeito-mcp with {_option(limit)} <value> "
            f"(or {_variable(limit)}) to raise the limit (--no-budget lifts every limit)")


def _over(budget: Budget, limit: str, what: str, value: float, adjust: str) -> None:
    """Refuses a value above a limit."""
    maximum = getattr(budget, limit)
    if maximum is not None and value > maximum:
        raise _tool_error(_excess(budget, limit, what, value, adjust))


def _document(source: Any) -> Mapping[str, Any] | None:
    """The model of a dict or JSON text; None for what is not a JSON object
    (which the tool then reports as it does)."""
    if isinstance(source, str):
        try:
            source = json.loads(source.removeprefix("\ufeff"))
        except (ValueError, RecursionError):
            return None
    return source if isinstance(source, Mapping) else None


def _component_count(document: Mapping[str, Any]) -> int:
    return sum(len(part) for part in (document.get("components"), document.get("controls"))
               if isinstance(part, list))


def _check_components(document: Mapping[str, Any], budget: Budget) -> None:
    _over(budget, "max_components", "the number of components and control blocks of the model is",
          _component_count(document), "Reduce the model (components and controls)")


def _run_size(document: Mapping[str, Any]) -> tuple[int, int | None] | None:
    """(time steps, rows of result.csv) as openkeito-model counts them
    (step_count). None where the simulation settings are not numbers that a run
    could start with, which the run itself reports; the rows are None when
    output_interval_steps is not one."""
    sim = document.get("simulation")
    if not isinstance(sim, Mapping):
        return None
    h, end = sim.get("time_step_s"), sim.get("end_time_s")
    if any(isinstance(x, bool) or not isinstance(x, (int, float)) for x in (h, end)):
        return None
    try:
        if not (h > 0 and end > 0):
            return None
        ratio = float(end) / float(h)
    except (OverflowError, ZeroDivisionError):
        return None
    if math.isnan(ratio):
        return None
    if math.isinf(ratio):
        steps = 10**30
    else:
        steps = round(ratio) if abs(ratio - round(ratio)) <= 1e-6 else math.floor(ratio)
    interval = sim.get("output_interval_steps")
    if interval is None:
        interval = 1
    if isinstance(interval, bool) or not isinstance(interval, int) or interval < 1:
        return steps, None
    return steps, steps // interval + 1


def _sizes(documents: list[Mapping[str, Any]]) -> list[tuple[Mapping[str, Any], int, int | None]]:
    """(document, time steps, rows) of the documents that have a size."""
    return [(d, *size) for d, size in ((d, _run_size(d)) for d in documents) if size is not None]


def _sample(document: Mapping[str, Any], steps: int) -> Any:
    """The result of the first ``steps`` time steps of a model, in memory."""
    sim = document["simulation"]
    end = min(sim["end_time_s"], steps * sim["time_step_s"])
    return openkeito.run({**document, "simulation": {**sim, "end_time_s": end}}, check=False)


def _result_bytes(document: Mapping[str, Any], rows: int, result_format: str = "csv") -> int:
    """The size of result.csv (result.okbin, for result_format "binary"), from
    the columns that a run of one step has."""
    columns = (_sample(document, 1).summary.get("result") or {}).get("columns")
    if not isinstance(columns, list):
        return 0  # the model does not run: the run itself says why
    if result_format == "binary":
        # 8 bytes a value after the JSON header that describes the columns.
        return (BINARY_HEADER_BYTES + len(json.dumps(columns, separators=(",", ":")).encode("utf-8"))
                + rows * (len(columns) + 1) * BINARY_BYTES_PER_VALUE)
    names = [str(c.get("name", "")) if isinstance(c, Mapping) else str(c) for c in columns]
    header = sum(len(n.encode("utf-8")) + 1 for n in names)
    return header + rows * (len(names) + 1) * BYTES_PER_VALUE


def _wall_estimate(document: Mapping[str, Any], steps: int) -> float:
    """The estimated wall time of a run: the time of a short run, with the
    part spent stepping scaled to all the steps. The model is built once, so
    that part is not scaled (openkeito.transition.estimate scales it too,
    which for a large network gives several times the time of the run). A
    model whose short run does not complete raises OpenKeitoError."""
    start = time.perf_counter()
    result = _sample(document, CALIBRATION_STEPS)
    wall = time.perf_counter() - start
    result.raise_for_status()
    done = max(int(result.summary["simulation"]["steps"]), 1)
    stepping = min(float(result.summary.get("elapsed_s", wall)), wall)
    return (wall - stepping) + stepping * max(steps / done, 1.0)


_MODEL_ADVICE = {
    "steps": "Raise simulation.time_step_s or lower simulation.end_time_s",
    "rows": "Raise simulation.output_interval_steps, raise time_step_s or lower end_time_s",
    "bytes": "Raise simulation.output_interval_steps, list fewer outputs or lower end_time_s",
}
_SLICES_ADVICE = {
    "steps": "Raise options.time_step_s, lower options.end_time_s, or give fewer times or disturbances",
    "rows": "Raise options.output_interval_steps, lower options.end_time_s, or give fewer times or disturbances",
    "bytes": "Raise options.output_interval_steps, record fewer options.outputs, or give fewer times or "
             "disturbances",
}
_TRANSITIONS_ADVICE = {
    "steps": "Raise options.time_step_s, shorten options.settle_time_s, ramp_time_s or start_time_s, or give "
             "fewer intervals",
    "rows": "Raise options.output_interval_steps, shorten options.settle_time_s or give fewer intervals",
    "bytes": "Raise options.output_interval_steps, record fewer options.outputs or give fewer intervals",
}


def _size_excesses(documents: list[Mapping[str, Any]], budget: Budget, advice: Mapping[str, str],
                   batch: bool, result_format: str = "csv") -> Iterator[str]:
    """The messages of the limits on steps, rows and bytes that the runs of
    ``documents`` are over together, in this order. The bytes are looked at
    (which builds every model) only when they are asked for."""
    sizes = _sizes(documents)
    of_all = "of all cases together " if batch else ""
    steps = sum(n for _, n, _ in sizes)
    if budget.max_steps is not None and steps > budget.max_steps:
        yield _excess(budget, "max_steps", f"the number of time steps {of_all}is", steps, advice["steps"])
    rows = sum(r or 0 for _, _, r in sizes)
    if budget.max_output_rows is not None and rows > budget.max_output_rows:
        yield _excess(budget, "max_output_rows", f"the number of result rows {of_all}is", rows, advice["rows"])
    if budget.max_output_bytes is None:
        return
    total = 0
    for document, _, case_rows in sizes:
        if case_rows is None:
            continue
        total += _result_bytes(document, case_rows, result_format)
        if batch:
            total += len(json.dumps(document))  # the case's model.json
    if total > budget.max_output_bytes:
        yield _excess(budget, "max_output_bytes", f"the estimated size {of_all}of the results in bytes is", total,
                      advice["bytes"])


def _check_runs(documents: list[Mapping[str, Any]], budget: Budget, advice: Mapping[str, str],
                batch: bool = False, result_format: str = "csv") -> None:
    """Refuses runs that are over the budget, before anything is written: the
    steps, rows and bytes, and then, for runs that are not small, the wall
    time estimated from a short run of each."""
    for message in _size_excesses(documents, budget, advice, batch, result_format):
        raise _tool_error(message)
    if budget.max_estimated_wall_s is None:
        return
    sizes = _sizes(documents)
    if sum(n * (_component_count(d) + 1) for d, n, _ in sizes) < CALIBRATION_WORK:
        return
    total = 0.0
    for document, steps, _ in sizes:
        try:
            total += _wall_estimate(document, steps)
        except openkeito.OpenKeitoError:
            continue  # the model does not run: the run itself says why
        _over(budget, "max_estimated_wall_s", "the estimated wall time in seconds is at least", total,
              advice["steps"])


def _check_scan(document: Mapping[str, Any], budget: Budget, result_format: str = "csv") -> None:
    """The limits on the rows (frequencies) and bytes of a frequency scan."""
    scan = document.get("frequency_scan")
    if not isinstance(scan, Mapping):
        return
    listed, points = scan.get("frequencies_hz"), scan.get("points")
    if isinstance(listed, list):
        rows = len(listed)
    elif isinstance(points, int) and not isinstance(points, bool):
        rows = max(points, 0)
    else:
        rows = 1
    advice = "Lower frequency_scan.points (or give fewer frequencies_hz)"
    _over(budget, "max_output_rows", "the number of frequencies of the scan is", rows, advice)
    nodes, buses = (v if isinstance(v, list) else [] for v in (scan.get("nodes"), scan.get("buses")))
    # Magnitude and angle of every node and pair of nodes, and of the three
    # sequences of every bus; a header name holds at most two node names.
    columns = len(nodes) * (len(nodes) + 1) + 6 * len(buses)
    header = (2 * sum(len(str(n)) + 12 for n in nodes) * (len(nodes) + 1)
              + 6 * sum(len(str(b)) + 10 for b in buses))
    if result_format == "binary":
        size = BINARY_HEADER_BYTES + header + 80 * columns + rows * (columns + 1) * BINARY_BYTES_PER_VALUE
    else:
        size = header + rows * (columns + 1) * BYTES_PER_VALUE
    _over(budget, "max_output_bytes", "the estimated size of the results in bytes is", size,
          advice + " or scan fewer nodes and buses")


def _format_of(result_format: str) -> str:
    """`result_format` of run_model and scan_frequency, or a tool error."""
    if result_format not in RESULT_FORMATS:
        raise _tool_error(f"result_format is 'csv' (the default, result.csv) or 'binary' (result.okbin, "
                          f"8 bytes a value), not {result_format!r}")
    return result_format


def _reason(e: BaseException) -> str:
    """Why a file operation failed, without the path (the message names it)."""
    if isinstance(e, OSError) and e.strerror:
        return e.strerror
    return str(e) or type(e).__name__


def _failure(what: str, e: Exception) -> Exception:
    """The tool error of a failed conversion or run."""
    problems = getattr(e, "problems", None)
    if problems:
        return _tool_error("cannot convert: " + "; ".join(problems))
    text = str(e.args[0]) if isinstance(e, KeyError) and e.args else str(e)
    return _tool_error(f"{what}: {text or type(e).__name__}")


class _Paths:
    """The folder under which the tools read and write (the root), and the
    check of the paths that they are given."""

    def __init__(self, root: str | os.PathLike | None = None, allow_any_path: bool = False):
        given = root if root is not None else (os.environ.get(ROOT_VARIABLE) or os.getcwd())
        try:
            self.root = Path(given).resolve(strict=True)
            self._id = os.stat(self.root).st_ino
        except (OSError, ValueError, RuntimeError) as e:
            raise ValueError(f"the root folder {os.fspath(given)!r} cannot be used: {_reason(e)}; give an "
                             f"existing folder with --root or {ROOT_VARIABLE}") from e
        if not self.root.is_dir():
            raise ValueError(f"the root {os.fspath(given)!r} is not a folder; give an existing folder with "
                             f"--root or {ROOT_VARIABLE}")
        self.allow_any_path = allow_any_path
        self.how = (f"Put it under {self.root} and give that path (a relative path is taken from this root), "
                    f"or start openkeito-mcp with --root <folder> (or {ROOT_VARIABLE}) naming a folder that "
                    "holds it, or with --allow-any-path to lift the limit")

    def inside(self, resolved: Path) -> bool:
        """Whether a resolved path is the root or below it. The folders are
        compared as the file system knows them (so that upper and lower case,
        short names and other spellings of the root count as the root), and
        by their names only where the file system gives no identities."""
        if not self._id:
            return resolved == self.root or self.root in resolved.parents
        for folder in (resolved, *resolved.parents):
            try:
                if os.path.samefile(folder, self.root):
                    return True
            except (OSError, ValueError):
                continue
        return False

    def path(self, given: str, argument: str, *, display: str | None = None) -> Path:
        """The resolved path of an argument: taken from the root when it is
        relative, with ``..`` and links followed (also the links above a file
        or folder that does not exist yet). Outside the root it is refused.
        ``display`` names the path as the caller gave it when checking a file
        inside an argument directory."""
        shown = given if display is None else display
        try:
            resolved = (self.root / given).resolve()
        except (OSError, ValueError, RuntimeError) as e:
            raise _tool_error(f"{argument} {shown!r} is not a path that can be used: {_reason(e)}; give the "
                              f"path of a file or folder under {self.root}") from e
        if self.allow_any_path:
            return resolved
        if os.name == "nt":
            # A device name is a device in every folder: it is not a file under the root.
            device = next((part for part in resolved.parts[1:]
                           if part.split(".")[0].split(":")[0].rstrip(" ").upper() in WINDOWS_DEVICES), None)
            if device is not None:
                raise _tool_error(f"{argument} {shown!r} names the Windows device {device!r}, not a file or "
                                  f"folder under the root folder {self.root}; give another name (or start "
                                  "openkeito-mcp with --allow-any-path to lift the limit)")
        if self.inside(resolved):
            return resolved
        raise _tool_error(f"{argument} {shown!r} is outside the root folder of this server: it resolves to "
                          f"{resolved}, which is not under {self.root}. {self.how}")

    def folder(self, given: str, argument: str, depth: int = 1) -> Path:
        """The resolved path of a folder that a tool reads or writes as a
        whole: an output directory, or a network given as a folder of files.
        What it holds already (down to ``depth`` levels: the files of a run,
        or the case directories of a batch and their files) must not be links
        to outside the root, since the tool would read them, or with ``force``
        write through them."""
        directory = self.path(given, argument)
        if not self.allow_any_path:
            self._no_links_out(directory, given, argument, depth)
        return directory

    def _no_links_out(self, folder: Path, given: str, argument: str, depth: int) -> None:
        try:
            names = sorted(os.listdir(folder))
        except OSError:
            return  # not there yet, or not a directory: the run says so
        for name in names:
            entry = folder / name
            try:
                real = entry.resolve()
            except (OSError, ValueError, RuntimeError):
                real = None
            if real is None or not self.inside(real):
                raise _tool_error(f"{argument} {given!r} holds {entry}, a link to "
                                  f"{real if real is not None else 'a place that cannot be resolved'}, which is "
                                  f"not under the root folder {self.root}: the tool would read or write "
                                  f"through it. Give a folder under {self.root} without such a link (for "
                                  "results, a new directory), or start openkeito-mcp with --root <folder> "
                                  "naming a folder that holds both, or with --allow-any-path to lift the limit")
            # A link to a place under the root is not followed further.
            if depth > 1 and real == entry and entry.is_dir():
                self._no_links_out(entry, given, argument, depth - 1)


def _model(model: dict[str, Any] | None, path: str | None, paths: _Paths, budget: Budget) -> Any:
    """The model of a call (the document, or the text of the file), refused
    when it is over the limits on its size and its number of components."""
    if (model is None) == (path is None):
        raise _tool_error("give either model (the JSON document) or path (a model file), not both")
    source = model if model is not None else _model_file(paths.path(path, "path"), budget)
    if model is not None and budget.max_model_bytes is not None:
        text = json.dumps(model, ensure_ascii=False, separators=(",", ":"))
        _over(budget, "max_model_bytes", "the size of the model in bytes is",
              len(text.encode("utf-8", "surrogatepass")), "Reduce the model")
    if budget.max_components is not None:
        document = _document(source)
        if document is not None:
            _check_components(document, budget)
    return source


def _model_file(file: Path, budget: Budget) -> str:
    """The text of a model file; its size is checked before it is read."""
    limit = budget.max_model_bytes
    try:
        if limit is not None:
            _over(budget, "max_model_bytes", "the size of the model file in bytes is", file.stat().st_size,
                  "Reduce the model")
        with file.open(encoding="utf-8") as f:
            # Bounded also when the file grows after the check.
            text = f.read(-1 if limit is None else limit + 1)
        if limit is not None:
            _over(budget, "max_model_bytes", "the size of the model file in bytes is at least", len(text),
                  "Reduce the model")
        return text
    except UnicodeDecodeError as e:
        raise _tool_error(f"the model file {file} is not UTF-8 text; give the path of a model (a JSON "
                          "document, see get_schema)") from e
    except (OSError, ValueError) as e:
        raise _tool_error(f"cannot read the model file {file}: {_reason(e)}; give the path of a model, or "
                          "the document itself as model") from e


def _short_summary(summary: dict[str, Any], out: Path | None) -> dict[str, Any]:
    """The summary without the per-row parts, plus where the files are. For a
    model with many columns, the lists with an entry per column are left out
    (they are in summary.json) and the column names are given instead."""
    s = dict(summary)
    s.pop("all_events", None)
    omitted, more = [], ""
    for section, key in (("result", "columns"), ("result", "statistics"), ("initialization", "phasors")):
        part = s.get(section)
        items = part.get(key) if isinstance(part, dict) else None
        if not isinstance(items, list) or len(items) <= MAX_SUMMARY_COLUMNS:
            continue
        part = s[section] = {k: v for k, v in part.items() if k != key}
        omitted.append(f"{section}.{key}")
        if key == "columns":
            names = [c.get("name") if isinstance(c, dict) else c for c in items]
            part["column_count"] = len(names)
            part["column_names"] = names[:MAX_COLUMN_NAMES]
            if len(names) > MAX_COLUMN_NAMES:
                more = f" column_names holds the first {MAX_COLUMN_NAMES} of {len(names)} names."
        elif key == "phasors":
            part["phasor_count"] = len(items)
    if out is not None:
        s["output_directory"] = str(out)
    if omitted:
        s["omitted"] = omitted
        where = "summary.json"
        if out is not None:
            s["summary_path"] = where = str(out / "summary.json")
        s["note"] = (f"{', '.join(omitted)} are left out because there are more than {MAX_SUMMARY_COLUMNS} "
                     f"columns; they are in {where}. query_results gives the statistics and the values "
                     f"of chosen columns.{more}")
    return s


def _example(module: Any, name: str, package: str) -> Any:
    """The function ``name`` of ``module`` when it is a public function of
    ``package`` that needs no arguments (as the example networks are)."""
    f = None if name.startswith("_") else getattr(module, name, None)
    if not inspect.isfunction(f) or not (getattr(f, "__module__", None) or "").startswith(package):
        return None
    try:
        parameters = inspect.signature(f).parameters.values()
    except (TypeError, ValueError):
        return None
    if any(p.default is p.empty and p.kind not in (p.VAR_POSITIONAL, p.VAR_KEYWORD) for p in parameters):
        return None
    return f


def _allowed_pandapower_object(module: Any, cls: Any) -> bool:
    if not isinstance(module, str) or not isinstance(cls, str) or not cls:
        return False
    top = module.split(".")[0]
    if top not in PANDAPOWER_JSON_MODULES:
        return False
    if top == "builtins":
        return cls in BUILTIN_JSON_CLASSES
    if top == "numpy":
        return cls in NUMPY_JSON_CLASSES
    if top == "pandas":
        return cls in PANDAS_JSON_CLASSES
    return True


def _foreign_modules(value: Any, found: set[str]) -> None:
    """Collects the modules/classes that a pandapower JSON document names for
    its objects ("_module", "_class") other than the safe types pandapower
    writes itself. The objects can be inside strings that hold JSON again."""
    if isinstance(value, dict):
        if "_module" in value:
            module = value.get("_module")
            cls = value.get("_class")
            if not _allowed_pandapower_object(module, cls):
                if isinstance(module, str) and module.split(".")[0] in PANDAPOWER_JSON_MODULES:
                    found.add(f"{module}.{cls}" if isinstance(cls, str) else f"{module}.<missing>")
                else:
                    found.add(str(module))
        for v in value.values():
            _foreign_modules(v, found)
    elif isinstance(value, list):
        for v in value:
            _foreign_modules(v, found)
    elif isinstance(value, str) and value.lstrip()[:1] in ("{", "[", '"'):
        try:
            inner = json.loads(value)
        except ValueError:
            return
        _foreign_modules(inner, found)


def _pandapower_file(file: Path) -> Any:
    """A network from a JSON file written by pandapower.to_json."""
    import pandapower as pp

    how = "give a file written by pandapower.to_json(net, path)"
    try:
        document = json.loads(file.read_text(encoding="utf-8"))
    except OSError as e:
        raise _tool_error(f"cannot read the network file {file}: {_reason(e)}; {how}") from e
    except (ValueError, RecursionError) as e:
        raise _tool_error(f"the network file {file} is not JSON ({_reason(e)}); {how}") from e
    # pandapower imports the module that an object in the file names. Only
    # the safe classes of what pandapower itself writes are let through.
    foreign: set[str] = set()
    try:
        _foreign_modules(document, foreign)
    except RecursionError as e:
        raise _tool_error(f"the network file {file} is nested too deeply; {how}") from e
    if foreign:
        raise _tool_error(f"the network file {file} names objects ({', '.join(sorted(foreign))}), which are "
                          f"not loaded (only safe types of {', '.join(PANDAPOWER_JSON_MODULES)}); remove these "
                          "objects (such as controllers) from the net and save it again with pandapower.to_json")
    try:
        net = pp.from_json(str(file))
    except Exception as e:
        raise _tool_error(f"cannot read the pandapower network {file}: {_reason(e)}; {how}") from e
    if not isinstance(net, pp.pandapowerNet):
        raise _tool_error(f"the file {file} does not hold a pandapower network; {how}")
    return net


def _network(source: str, network: str, paths: _Paths) -> tuple[Any, Path | None]:
    """(a pandapower or PowSyBl network: a built-in example by name or a
    file; the file, if it is one). A name that is a path to outside the root
    is refused before anything is looked up."""
    if source == "pandapower":
        import pandapower as pp
        import pandapower.networks as examples

        suffix = Path(network).suffix.lower()
        if suffix in PICKLE_SUFFIXES:
            raise _tool_error(f"pickle files are not loaded, because loading one can run code: {network}; save "
                              "the net with pandapower.to_json(net, 'net.json') and give that file")
        if suffix == ".json":
            file = paths.path(network, "network")
            return _pandapower_file(file), file
        factory = _example(examples, network, "pandapower.networks")
        if factory is None:
            raise _tool_error(f"pandapower.networks has no example network {network!r}; give a name such as "
                              "'case9', 'case39' or 'case118', or a .json file written by pandapower.to_json")
        try:
            net = factory()
        except Exception as e:
            raise _tool_error(f"pandapower.networks.{network}() failed: {_reason(e)}; give another example such "
                              "as 'case9' or 'case39', or a .json file written by pandapower.to_json") from e
        if not isinstance(net, pp.pandapowerNet):
            raise _tool_error(f"pandapower.networks has no example network {network!r} (it does not make a "
                              "network); give a name such as 'case9', 'case39' or 'case118'")
        return net, None
    if source == "powsybl":
        import pypowsybl.network as pn

        file = paths.path(network, "network")
        if file.is_dir():
            file = paths.folder(network, "network")  # a folder of files, such as those of CGMES
        if file.exists():
            try:
                return pn.load(str(file)), file
            except Exception as e:
                raise _tool_error(f"cannot read the network file {file}: {_reason(e)}; give a file that "
                                  f"pypowsybl imports ({POWSYBL_FORMATS})") from e
        base = network[len("create_"):] if network.startswith("create_") else network
        factory = next((f for f in (_example(pn, n, "pypowsybl") for n in (f"create_{base}", f"create_{base}_network"))
                        if f is not None), None)
        unknown = (f"pypowsybl has no example network {network!r}, and there is no such file; give a name such "
                   f"as 'ieee14' or 'micro_grid_be', or a file that pypowsybl imports ({POWSYBL_FORMATS})")
        if factory is None:
            raise _tool_error(unknown)
        try:
            net = factory()
        except Exception as e:
            raise _tool_error(f"pypowsybl.network.{factory.__name__}() failed: {_reason(e)}; give another "
                              "example such as 'ieee14' or 'micro_grid_be'") from e
        if not isinstance(net, pn.Network):
            raise _tool_error(unknown)
        return net, None
    raise _tool_error("source is 'pandapower' or 'powsybl'")


def _convert(source: str, net: Any, options: dict[str, Any]) -> Any:
    if source == "pandapower":
        from .pandapower import from_pandapower

        return from_pandapower(net, **options)
    from .powsybl import from_powsybl

    return from_powsybl(net, **options)


def _short_circuit(source: str, file: Path | None, net: Any, options: dict[str, Any] | None,
                   wanted: bool) -> tuple[dict[str, Any], dict[str, Any], list[str]]:
    """(the options with the short-circuit attributes of a CGMES file, which
    pypowsybl's import leaves out, as from_cgmes has them; what was read; the
    warning about attributes left out). Other networks keep their options."""
    options = dict(options or {})
    if not (wanted and source == "powsybl" and file is not None):
        return options, {}, []
    from .powsybl import with_cgmes_short_circuit_data

    try:
        return with_cgmes_short_circuit_data(str(file), net, options)
    except Exception as e:
        raise _tool_error(f"cannot read the short-circuit attributes of {file}: {_reason(e)}; correct the "
                          "file, or give short_circuit_profile=false to convert without them") from e


def _schedule(file: Path, argument: str) -> Any:
    """The checked schedule of a file."""
    from .schedule import Schedule

    how = "give a schedule file (format openkeito-schedule, see get_schema with kind 'schedule')"
    try:
        document = json.loads(file.read_text(encoding="utf-8"))
    except UnicodeDecodeError as e:
        raise _tool_error(f"{argument} {file} is not UTF-8 text; {how}") from e
    except OSError as e:
        raise _tool_error(f"cannot read {argument} {file}: {_reason(e)}; {how}") from e
    except (ValueError, RecursionError) as e:
        raise _tool_error(f"{argument} {file} is not JSON ({_reason(e)}); {how}") from e
    try:
        return Schedule(document)
    except (openkeito.OpenKeitoError, TypeError, ValueError, KeyError) as e:
        raise _tool_error(f"{argument} {file} is not a valid schedule: {_reason(e)}") from e


def _target(file: Path, force: bool, argument: str) -> Path:
    """The file that a tool is to write: not a directory, and not an existing
    file unless ``force``."""
    if file.is_dir():
        raise _tool_error(f"{argument} {file} is a directory; give the path of the file to write")
    if file.exists() and not force:
        raise _tool_error(f"{file} already exists and is not overwritten; give another {argument}, or "
                          "force=true to replace the file")
    return file


def _write_json(file: Path, value: Any, force: bool) -> str:
    try:
        file.parent.mkdir(parents=True, exist_ok=True)
        text = json.dumps(value, indent=2) + "\n"
        _output.write_atomic(file, text.replace("\n", os.linesep), overwrite=force)
    except FileExistsError as e:
        raise _tool_error(f"{file} already exists and is not overwritten; give another path, or force=true "
                          "to replace the file") from e
    except OSError as e:
        raise _tool_error(f"cannot write {file}: {_reason(e)}; give a path that can be written") from e
    return str(file)


def _rows(file: Path, start: float | None, stop: float | None) -> Iterator[list[str]]:
    """The rows of a result file whose axis value is between start and stop."""
    with file.open(encoding="utf-8", newline="") as f:
        reader = csv.reader(f)
        next(reader, None)
        for row in reader:
            if not row:
                continue
            axis = float(row[0])
            if (start is None or axis >= start) and (stop is None or axis <= stop):
                yield row


def _number(text: str) -> float | None:
    return float(text) if text != "" else None


def _query(file: Path, columns: list[str] | None, start: float | None, stop: float | None,
           max_rows: int) -> dict[str, Any]:
    with file.open(encoding="utf-8", newline="") as f:
        header = next(csv.reader(f), None)
    if not header:
        raise _tool_error(f"{file} is empty; run run_model or scan_frequency again into a new directory")
    names = header[1:]
    shown = f"{names[:20]}" + (f" and {len(names) - 20} more (the header of {file})" if len(names) > 20 else "")
    if columns:
        missing = [c for c in columns if c not in names]
        if missing:
            raise _tool_error(f"no columns {missing[:20]}; the columns are {shown}")
        if len(columns) > MAX_COLUMNS:
            raise _tool_error(f"{len(columns)} columns are chosen; choose at most {MAX_COLUMNS} in one call")
    wanted = list(columns) if columns else names[:MAX_COLUMNS]
    idx = [header.index(c) for c in wanted]

    # First pass: the statistics and the number of rows; second pass: the rows
    # to return. Nothing but the answer is kept in memory.
    count = 0
    low: list[float | None] = [None] * len(idx)
    high: list[float | None] = [None] * len(idx)
    last: list[float | None] = [None] * len(idx)
    for row in _rows(file, start, stop):
        count += 1
        for j, k in enumerate(idx):
            if row[k] == "":
                continue
            v = float(row[k])
            if low[j] is None or v < low[j]:
                low[j] = v
            if high[j] is None or v > high[j]:
                high[j] = v
            last[j] = v
    stats = {c: {"min": low[j], "max": high[j], "max_abs": max(abs(low[j]), abs(high[j])), "last": last[j]}
             for j, c in enumerate(wanted) if last[j] is not None}

    limit = min(max_rows, max(1, MAX_VALUES // (len(wanted) + 1)))
    if count <= limit:
        step = 1
    elif limit == 1:
        step = count
    else:
        step = math.ceil((count - 1) / (limit - 1))
    rows = []
    for n, row in enumerate(_rows(file, start, stop)):
        # Every step-th row and the last one; the last one alone when only one fits.
        if n == count - 1 or (n % step == 0 and limit > 1):
            rows.append([_number(row[0])] + [_number(row[k]) for k in idx])

    notes = []
    if step > 1:
        notes.append(f"{len(rows)} of the {count} rows in the range are returned (every {step}th and the last): "
                     f"an answer holds at most max_rows rows and {MAX_VALUES} values. For more detail choose "
                     "fewer columns or a narrower range (start, stop)")
    if len(wanted) < len(names) and not columns:
        notes.append(f"only the first {MAX_COLUMNS} of the {len(names)} columns are returned; choose others "
                     "with columns")
    answer = {
        **_output.header(_output.QUERY_RESULT),
        "file": str(file), "axis": header[0], "columns": wanted, "columns_total": len(names),
        "rows_in_range": count, "rows_returned": len(rows), "every": step, "truncated": bool(notes),
    }
    if notes:
        answer["note"] = "; ".join(notes) + f"; or read the file {file} (CSV, one row per step)."
    answer["statistics"] = stats
    answer["rows"] = rows
    return answer


def _query_binary(file: Path, columns: list[str] | None, start: float | None, stop: float | None,
                  max_rows: int) -> dict[str, Any]:
    """`_query` of a binary result file: the file is memory-mapped, the range is found on the
    sorted axis by bisection, and only the chosen columns of the range are read."""
    # The header says what is wrong with the request, so a request that is refused
    # never opens the file as a mapping (on Windows a mapping that an error keeps
    # alive locks the file).
    info = _binary.read_info(file)
    names = info.names
    shown = f"{names[:20]}" + (f" and {len(names) - 20} more (the header of {file})" if len(names) > 20 else "")
    if columns:
        missing = [c for c in columns if c not in names]
        if missing:
            raise _tool_error(f"no columns {missing[:20]}; the columns are {shown}")
        if len(columns) > MAX_COLUMNS:
            raise _tool_error(f"{len(columns)} columns are chosen; choose at most {MAX_COLUMNS} in one call")
    wanted = list(columns) if columns else names[:MAX_COLUMNS]
    idx = [names.index(c) + 1 for c in wanted]
    return _query_mapped(file, info, wanted, idx, columns, start, stop, max_rows)


def _query_mapped(file: Path, info: Any, wanted: list[str], idx: list[int], columns: list[str] | None,
                  start: float | None, stop: float | None, max_rows: int) -> dict[str, Any]:
    """The part of `_query_binary` that reads the mapped file. Whatever happens, no name of
    this frame keeps an array of the mapping when the function ends or raises (a traceback
    keeps its frames alive), so the file is unmapped at once."""
    names = info.names
    data = axis = column = block = picked = select = mask = None
    try:
        data = _binary.matrix_of(info, mmap=True)
        axis = data[:, 0]
        # The time of a run only grows; the frequencies of a scan are the model's own list.
        if info.kind == "run" or bool(np.all(axis[1:] >= axis[:-1])):
            lo = 0 if start is None else int(np.searchsorted(axis, start, side="left"))
            hi = len(axis) if stop is None else int(np.searchsorted(axis, stop, side="right"))
            select: Any = slice(lo, max(lo, hi))
            count = max(lo, hi) - lo
        else:
            mask = np.ones(len(axis), dtype=bool)
            if start is not None:
                mask &= axis >= start
            if stop is not None:
                mask &= axis <= stop
            select = np.flatnonzero(mask)
            count = len(select)

        stats = {}
        for c, k in zip(wanted, idx):
            column = np.asarray(data[select, k])
            column = column[~np.isnan(column)]
            if column.size:
                low, high = float(column.min()), float(column.max())
                stats[c] = {"min": low, "max": high, "max_abs": max(abs(low), abs(high)), "last": float(column[-1])}

        limit = min(max_rows, max(1, MAX_VALUES // (len(wanted) + 1)))
        if count <= limit:
            step = 1
        elif limit == 1:
            step = count
        else:
            step = math.ceil((count - 1) / (limit - 1))
        positions = np.arange(0, count, step) if limit > 1 or count <= 1 else np.zeros(0, dtype=np.int64)
        if count and (len(positions) == 0 or positions[-1] != count - 1):
            positions = np.append(positions, count - 1)
        if isinstance(select, slice):
            picked = select.start + positions
        else:
            picked = select[positions]
        block = np.asarray(data[picked][:, [0, *idx]]) if len(picked) else np.empty((0, 1 + len(idx)))
        rows = [[None if np.isnan(v) else float(v) for v in row] for row in block]

        notes = []
        if step > 1:
            notes.append(f"{len(rows)} of the {count} rows in the range are returned (every {step}th and the last): "
                         f"an answer holds at most max_rows rows and {MAX_VALUES} values. For more detail choose "
                         "fewer columns or a narrower range (start, stop)")
        if len(wanted) < len(names) and not columns:
            notes.append(f"only the first {MAX_COLUMNS} of the {len(names)} columns are returned; choose others "
                         "with columns")
        if info.trailing_bytes:
            notes.append(f"the file ends inside a row (the run was interrupted): {info.trailing_bytes} bytes after "
                         f"the last of its {info.complete_rows} whole rows are not read")
        answer = {
            **_output.header(_output.QUERY_RESULT),
            "file": str(file), "axis": info.axis_name, "columns": wanted, "columns_total": len(names),
            "rows_in_range": count, "rows_returned": len(rows), "every": step, "truncated": bool(notes),
        }
        if notes:
            answer["note"] = "; ".join(notes) + f"; or read the file {file} (binary, see openkeito.load_result)."
        answer["statistics"] = stats
        answer["rows"] = rows
        return answer
    finally:
        data = axis = column = block = picked = select = mask = None


def _with_warnings(seen: list[str]) -> dict[str, Any]:
    if not seen:
        return {}
    out: dict[str, Any] = {"warnings": seen[:MAX_WARNINGS]}
    if len(seen) > MAX_WARNINGS:
        out["warnings_total"] = len(seen)
        out["warnings_truncated"] = True
    return out


def _prepare_schedule_run(
    source: str,
    network: str,
    schedule_path: str,
    out: str,
    jobs: int | None,
    options: dict[str, Any] | None,
    short_circuit_profile: bool,
    paths: _Paths,
) -> tuple[Path, Any, Any, dict[str, Any], list[str]]:
    """Shared argument checks and loading for run_time_slices and run_transitions."""
    if source not in ("pandapower", "powsybl"):
        raise _tool_error("source is 'pandapower' or 'powsybl'")
    if jobs is not None and jobs < 1:
        raise _tool_error("jobs is the number of cases to run at once: 1 or more, or leave it out")
    directory = paths.folder(out, "out", depth=2)
    schedule_file = paths.path(schedule_path, "schedule_path")
    net, file = _network(source, network, paths)
    options, _, notes = _short_circuit(source, file, net, options, short_circuit_profile)
    plan = _schedule(schedule_file, "schedule_path")
    return directory, net, plan, options, notes


def _cases(result: Any) -> dict[str, Any]:
    """The rows of the time slices, with the diagnostics of the cases that did
    not complete; at most MAX_CASES of them, those that did not complete first."""
    rows = []
    for row in result.rows:
        row = dict(row)
        if row.get("status") != "completed":
            case = result.batch.cases.get(row.get("case"))
            errors = case.summary.get("errors") if case is not None else None
            if errors:
                row["errors"] = errors[:MAX_CASE_ERRORS]
        rows.append(row)
    answer: dict[str, Any] = {"cases_total": len(rows), "cases_truncated": len(rows) > MAX_CASES}
    if len(rows) > MAX_CASES:
        rows.sort(key=lambda r: r.get("status") == "completed")
        rows = rows[:MAX_CASES]
        answer["note"] = (f"{MAX_CASES} of the {answer['cases_total']} cases are listed, those that did not "
                          "complete first; all are in batch-summary.json and batch-metrics.csv in the output "
                          "directory, and each case's summary.json is in its own directory")
    answer["cases"] = rows
    return answer


def server(root: str | os.PathLike | None = None, allow_any_path: bool = False,
           budget: Budget | None = None) -> Any:
    """The MCP server with every tool registered.

    root: the folder under which the tools read and write (default: the
    environment variable OPENKEITO_MCP_ROOT, or else the working directory).
    Relative paths are taken from it. A root that is not an existing folder
    raises ValueError.
    allow_any_path: do not refuse paths outside the root.
    budget: the resource limits of the tools (default: Budget();
    Budget.unbounded() for none). The environment variables of the limits are
    read by the command openkeito-mcp, not here."""
    from mcp.server.mcpserver import MCPServer

    paths = _Paths(root, allow_any_path)
    budget = Budget() if budget is None else budget
    limit = (f"\nPaths: relative paths are taken from the root folder {paths.root}. "
             + ("Paths outside it are allowed (the server was started with --allow-any-path)."
                if allow_any_path else
                "The tools read and write only under it; a path that resolves to outside it is refused."))
    limits = ", ".join(f"{name} {value}" for name, value in asdict(budget).items() if value is not None)
    limit += f"\nBudget: {limits or 'no limits'}."
    s = MCPServer("openkeito", instructions=INSTRUCTIONS + limit, version=openkeito.__version__)

    @s.tool()
    def get_schema(kind: str = "model") -> dict[str, Any]:
        """JSON Schema of a file format: kind "model" (default), "batch" or "schedule"."""
        if kind not in ("model", "batch", "schedule"):
            raise _tool_error("kind is 'model', 'batch' or 'schedule'")
        return openkeito.schema(batch=kind == "batch", schedule=kind == "schedule")

    @s.tool()
    def list_components() -> dict[str, Any]:
        """Component types with parameters (units in the names), sign conventions and an example each."""
        return {**_output.header(_output.COMPONENTS), "components": openkeito.components()}

    @s.tool()
    def validate_model(model: dict[str, Any] | None = None, path: str | None = None) -> dict[str, Any]:
        """Checks a model (the JSON document, or a file path) without running it. Returns valid,
        errors and warnings; each diagnostic has code, path, message and a hint saying what to change."""
        source = _model(model, path, paths, budget)
        refused = _dll_refusal(source)
        if refused:
            return {**_output.header(_output.VALIDATE), "model": {"path": path or "<inline>"},
                    "errors": refused, "warnings": [], "valid": False}
        if isinstance(source, str) and not source.lstrip().startswith("{"):
            return json.loads(openkeito._native.validate(source))
        return openkeito.validate(source)

    @s.tool()
    def get_topology(model: dict[str, Any] | None = None, path: str | None = None) -> dict[str, Any]:
        """Returns the connections of a model (the JSON document, or a file path) without running
        it: components with their terminals and signals, nodes, buses, control blocks, signals and
        diagnostics, plus valid, errors and warnings."""
        source = _model(model, path, paths, budget)
        if isinstance(source, str) and not source.lstrip().startswith("{"):
            return json.loads(openkeito._native.topology(source))
        return openkeito.topology(source)

    @s.tool()
    def run_model(out: str, model: dict[str, Any] | None = None, path: str | None = None,
                  force: bool = False, result_format: str = "csv") -> dict[str, Any]:
        """Runs a model and writes result.csv, events.csv and summary.json into `out` (a new
        directory; a directory that holds a result is refused unless force=true). With
        result_format="binary" the values go into result.okbin instead (8 bytes a value: far smaller
        and faster for long runs; query_results and openkeito.load_result read it). Returns the summary:
        status, events, warnings and per-column statistics. For a model with more than 50 columns the
        per-column lists are left out (`omitted`; they are in the file `summary_path`) and
        result.column_names lists the columns. Read values with query_results.
        A run over the server's budget (time steps, result rows or bytes, estimated wall time) is
        refused before anything is written."""
        result_format = _format_of(result_format)
        directory = paths.folder(out, "out")
        source = _model(model, path, paths, budget)
        refused = _dll_refusal(source)
        if refused:
            return {**_output.header(_output.RUN_SUMMARY), "model": {"path": path or "<inline>"},
                    "errors": refused, "warnings": [], "status": "failed"}
        document = _document(source)
        if document is not None:
            _check_runs([document], budget, _MODEL_ADVICE, result_format=result_format)
        try:
            # Only the summary is returned: the rows stay in the file.
            if isinstance(source, str) and not source.lstrip().startswith("{"):
                result = openkeito.Result(openkeito._native.run(
                    source, str(directory), force, None, None, False, result_format))
            else:
                result = openkeito.run(source, directory, force=force, check=False, keep_rows=False,
                                       result_format=result_format)
        except OSError as e:
            raise _tool_error(f"cannot run into {directory}: {_reason(e)}") from e
        return _short_summary(result.summary, directory)

    @s.tool()
    def scan_frequency(out: str, model: dict[str, Any] | None = None, path: str | None = None,
                       force: bool = False, result_format: str = "csv") -> dict[str, Any]:
        """Computes the model's frequency_scan (impedances against frequency) into `out`/scan.csv
        (scan.okbin with result_format="binary"; a new directory; a directory that holds a result
        is refused unless force=true). Returns the
        summary, shortened as that of run_model. A scan over the server's budget (frequencies, size
        of the result) is refused before anything is written."""
        result_format = _format_of(result_format)
        directory = paths.folder(out, "out")
        source = _model(model, path, paths, budget)
        document = _document(source)
        if document is not None:
            _check_scan(document, budget, result_format)
        try:
            if isinstance(source, str) and not source.lstrip().startswith("{"):
                result = openkeito.Result(openkeito._native.scan(
                    source, str(directory), force, False, result_format))
            else:
                result = openkeito.scan(source, directory, force=force, check=False, keep_rows=False,
                                        result_format=result_format)
        except OSError as e:
            raise _tool_error(f"cannot scan into {directory}: {_reason(e)}") from e
        return _short_summary(result.summary, directory)

    @s.tool()
    def query_results(out: str, columns: list[str] | None = None, start: float | None = None,
                      stop: float | None = None, max_rows: int = 500) -> dict[str, Any]:
        """Reads recorded values from the directory of a run (result.csv or result.okbin) or a scan
        (scan.csv or scan.okbin):
        the chosen columns (default: all, up to 500), rows with the axis (time_s or frequency_hz)
        between start and stop, and per column min, max, max_abs and last over the whole range.
        An answer holds at most max_rows rows and 20000 values (rows times the axis and the columns):
        beyond that the rows are thinned evenly (every `every`-th row and the last), `truncated` is
        true and `note` says how to get more: fewer columns, a narrower range, or the file itself."""
        if max_rows < 1:
            raise _tool_error("max_rows is the largest number of rows to return: 1 or more")
        d = paths.path(out, "out")
        file = next((d / n for n in ("result.csv", "result.okbin", "scan.csv", "scan.okbin")
                     if (d / n).exists()), d / "scan.csv")
        if not file.exists():
            raise _tool_error(f"{d} has no result.csv, result.okbin, scan.csv or scan.okbin; run run_model "
                              "or scan_frequency first")
        file = paths.path(str(file), "out", display=out)  # the file itself can be a link
        try:
            if file.suffix == _binary.SUFFIX:
                return _query_binary(file, columns, start, stop, max_rows)
            return _query(file, columns, start, stop, max_rows)
        except (OSError, ValueError, IndexError, csv.Error) as e:
            raise _tool_error(f"cannot read {file}: {_reason(e)}; it is not the result file of a run or a "
                              "scan, so run the model again into a new directory") from e

    @s.tool()
    def convert_network(source: str, network: str, model_path: str, options: dict[str, Any] | None = None,
                        force: bool = False, short_circuit_profile: bool = True) -> dict[str, Any]:
        """Converts a power-flow network into a model that starts from its power flow, and writes
        the model to model_path and the element mapping next to it (<model>.mapping.json); existing
        files are refused unless force=true.
        source: "pandapower" (network: the name of an example in pandapower.networks such as "case39",
        or a .json file written by pandapower.to_json; pickle files are not loaded) or "powsybl"
        (network: a pypowsybl example such as "micro_grid_be" or "ieee14", or a file that pypowsybl
        imports: CGMES, XIIDM, UCTE, IEEE-CDF, MATPOWER, PSS/E or PowerFactory).
        options go to from_pandapower / from_powsybl, such as end_time_s, time_step_s or outputs
        ("buses" or "all"). For "powsybl", {"phase_angle_clocks": "rotate"} turns the model by the
        phase-angle clocks of the transformers (Yd and Dy shift by 30 degrees; the default leaves
        them out, as the load flow does).
        short_circuit_profile: for a CGMES file of source "powsybl", also read the short-circuit
        attributes of its equipment profile (subtransient reactances, zero-sequence impedances,
        winding connections, grounding), which replace the converter's assumptions; attributes that
        could not be used are named in `warnings`. false keeps the assumptions."""
        if source not in ("pandapower", "powsybl"):
            raise _tool_error("source is 'pandapower' or 'powsybl'")
        model_file = _target(paths.path(model_path, "model_path"), force, "model_path")
        mapping_file = _target(paths.path(str(model_file.with_suffix("")) + ".mapping.json", "model_path"),
                               force, "model_path")
        net, file = _network(source, network, paths)
        given = (options or {}).get("short_circuit_data")
        options, read, notes = _short_circuit(source, file, net, options, short_circuit_profile)
        try:
            conv = _convert(source, net, options)
        except Exception as e:
            raise _failure("cannot convert", e) from e
        if read:
            from .powsybl import label_cgmes_short_circuit_data

            label_cgmes_short_circuit_data(conv, read, given)
        conv.warnings.extend(notes)
        _check_components(conv.model, budget)
        mapping = {"format": _output.MAPPING, "format_version": _output.FORMAT_VERSION, **conv.mapping}
        return {
            **_output.header(_output.CONVERSION),
            "model_path": _write_json(model_file, conv.model, force),
            "mapping_path": _write_json(mapping_file, mapping, force),
            "components": len(conv.model["components"]), "buses": len(conv.mapping["buses"]),
            "warnings": conv.warnings,
        }

    @s.tool()
    def make_schedule(network: str, inputs_path: str, schedule_path: str, opf: str = "ac",
                      force: bool = False) -> dict[str, Any]:
        """Generator set points from pandapower's optimal power flow ("ac" or "dc") at every time of
        an input schedule (loads and other inputs, format openkeito-schedule; see
        get_schema("schedule")). network: the name of an example in pandapower.networks, or a .json
        file written by pandapower.to_json. Writes the schedule (inputs plus generator outputs and
        voltages) to schedule_path; an existing file is refused unless force=true."""
        if opf not in ("ac", "dc"):
            raise _tool_error("opf is 'ac' or 'dc'")
        schedule_file = _target(paths.path(schedule_path, "schedule_path"), force, "schedule_path")
        inputs_file = paths.path(inputs_path, "inputs_path")
        net, _ = _network("pandapower", network, paths)
        inputs = _schedule(inputs_file, "inputs_path")
        _over(budget, "max_cases", "the number of times of the input schedule is", len(inputs.times),
              "Give a schedule with fewer times")
        from .pandapower import schedule_from_opf

        try:
            plan, notes = schedule_from_opf(net, inputs, opf=opf)
        except Exception as e:
            raise _failure("cannot make the schedule", e) from e
        return {**_output.header(_output.SCHEDULE_GENERATION),
                "schedule_path": _write_json(schedule_file, plan.data, force), "times": len(plan.times),
                "series": len(plan.series), "warnings": notes}

    @s.tool()
    def run_time_slices(source: str, network: str, schedule_path: str, out: str,
                        disturbances: list[dict[str, Any]] | None = None, times: list[str] | None = None,
                        jobs: int | None = None, force: bool = False,
                        options: dict[str, Any] | None = None,
                        short_circuit_profile: bool = True) -> dict[str, Any]:
        """Applies a schedule to a network at each of its times (or the given times), solves the power
        flow, converts it, adds each disturbance and runs every case in parallel into out/<case>
        (a case directory that holds a result is refused unless force=true).
        source, network and short_circuit_profile are those of convert_network (`warnings`: the
        short-circuit attributes of a CGMES file that could not be used). A disturbance is {"name", "components":
        [...], "outputs": [...]}; a component's "bus" may be a bus of the source network (pandapower
        index, IIDM bus id). Returns one row per case: status, the largest steady-state difference
        from the power flow, the departure from the steady state before the first switching, the
        number of warnings, and the diagnostics (`errors`) of a case that did not complete. Above
        200 cases, 200 are listed (those that did not complete first; `cases_truncated`, `note`).
        More cases than the server's budget allows, or cases that are over it together (time steps,
        result rows or bytes, estimated wall time), are refused before anything is written."""
        directory, net, plan, options, notes = _prepare_schedule_run(
            source, network, schedule_path, out, jobs, options, short_circuit_profile, paths)
        count = len(plan.times if times is None else times) * max(len(disturbances or []), 1)
        _over(budget, "max_cases", "the number of cases (times x disturbances) is", count,
              "Give fewer times or disturbances")
        if source == "pandapower":
            from .pandapower import time_slices
        else:
            from .powsybl import time_slices
        from .convert import run_slices

        options = dict(options)
        keep_rows = options.pop("keep_rows", False)
        try:
            slices = time_slices(net, plan, disturbances, times=times, **options)
        except Exception as e:
            raise _failure("cannot run the time slices", e) from e
        for case in slices:
            _check_components(case.model, budget)
        _check_runs([case.model for case in slices], budget, _SLICES_ADVICE, batch=True)
        try:
            result = run_slices(slices, jobs=jobs, out=directory, force=force, keep_rows=keep_rows)
        except Exception as e:
            raise _failure("cannot run the time slices", e) from e
        seen: list[str] = list(notes)
        for s in result.slices:
            seen += [w for w in s.conversion.warnings if w not in seen]
        return {**_output.header(_output.TIME_SLICES),
                "output_directory": str(directory), "status": result.batch.status,
                "counts": result.batch.summary.get("counts"), **_with_warnings(seen), **_cases(result)}

    @s.tool()
    def run_transitions(source: str, network: str, schedule_path: str, out: str,
                        intervals: list[list[str]] | None = None, jobs: int | None = None,
                        force: bool = False, options: dict[str, Any] | None = None,
                        short_circuit_profile: bool = True, chain: bool = False,
                        times: list[str] | None = None, estimate_only: bool = False,
                        max_wall_s: float | None = None) -> dict[str, Any]:
        """Follows a schedule from one of its times to the next in an EMT run: for every pair of
        neighbouring times (or the given intervals, [[from_time, to_time], ...]) the model starts from
        the power flow of from_time, and the set points of machines (governor and voltage regulator),
        converters, loads and breakers move to the values of to_time. Runs the cases in parallel into
        out/<case> (i000, i001, ...; refused when it holds a result unless force=true).
        chain=true (or times, a list of two or more times of the schedule) makes one run instead, the
        case `chain`, through all times of the schedule (or the times given, or the intervals when
        each begins where the one before ends): steady state, then for each following time its
        changes and its settling time, one after the other; the hours between the times are not
        run. Choose it to see what one change leaves for the next; the cases of their own start
        each from an exact steady state and use several cores. A machine may start at any time of
        a chain and stop once, loads and breakers go in and out as often as the schedule says; a
        machine that is to come back after stopping is refused with the time at which to split.
        source, network and short_circuit_profile are those of convert_network. options:
        start_time_s (steady state before
        the change, default 1), ramp_time_s (seconds, or {element: seconds}; 0 is a step; "schedule"
        is the real time between the two times of a linear schedule; default 5),
        ramp_rate_mw_per_min, settle_time_s (default 10), load_steps, exciter, governor, pss (the
        machines get a power system stabilizer unless pss is false; a dict changes its values),
        machine_controls ({element: {"exciter": ..., "governor": ..., "pss": ...}} for single
        machines), and the options of the converter (time_step_s, ...). In a chain, ramp_time_s,
        ramp_rate_mw_per_min, settle_time_s and switch_delay_s (seconds after the beginning of the
        changes at which breakers act) also take a list with one entry per interval. One simulated
        second costs up to about (number of buses / 40) seconds on one core at 50 us
        (docs/performance.md): keep the times short. A chain lasts start_time_s plus, for every
        interval, its ramp and settling time (end_time_s of its row), on one core.
        Returns one row per case: status; max_abs_dv_pu (start against the power flow of from_time);
        drift_before_change_pu; end_max_abs_dv_pu, end_max_abs_dva_degree and end_max_abs_dp_mw (end
        against the power flow of to_time); the smallest and largest voltage and frequency and the
        largest machine and converter currents on the way; end_voltage_swing_pu and
        end_frequency_swing_hz (what still moves at the end); and `changes` and `warnings`: what was
        changed and what could not be followed (tap changes, sources), and what was assumed: "no
        stabilizer for machines that deliver less than 0.1 of their rating ..." names the machines
        that got none, "no rating; rated for all times of the transition ..." those without a rating
        in the data. The row of a chain also has `times`: for every time after the first, time_s
        (the end of its settling time in the run) and the end_... values there against the power
        flow of that time.
        estimate_only=true returns the steps and the estimated wall time without running, with
        `budget`: whether the run is within the server's limits, and which it is over. max_wall_s
        refuses a run whose estimate is above it. The server's budget applies in any case: the
        effective limit is the smaller of max_wall_s and the server's max_estimated_wall_s, so
        max_wall_s cannot raise it. The intervals (of a chain too) count against max_cases."""
        if source not in ("pandapower", "powsybl"):
            raise _tool_error("source is 'pandapower' or 'powsybl'")
        if max_wall_s is not None and not max_wall_s > 0:  # also NaN
            raise _tool_error("max_wall_s must be > 0")
        directory, net, plan, options, notes = _prepare_schedule_run(
            source, network, schedule_path, out, jobs, options, short_circuit_profile, paths)
        if source == "pandapower":
            from .pandapower import apply_schedule, check_schedule, from_pandapower, transition as make_case
            rename_buses = False
        else:
            from .powsybl import apply_schedule, check_schedule, from_powsybl as from_pandapower, transition as make_case
            rename_buses = True
        from .transition import (ComponentLimitError, chain_times, component_limit, estimate as estimate_transition,
                                 make_transitions, run as run_cases, schedule_intervals)

        # Counted before anything is converted; make_transitions reports what is wrong with them.
        try:
            if chain or times is not None:
                count = len(chain_times(plan, times, intervals)) - 1
            else:
                count = len(schedule_intervals(plan, intervals))
        except Exception:
            count = 0
        _over(budget, "max_cases", "the number of intervals is", count, "Give fewer intervals or times")
        # The limit holds while the models are put together: options such as load_steps multiply the components.
        previous = component_limit.set(budget.max_components)
        try:
            cases = make_transitions(
                net, plan, intervals, make=make_case, options=options, times=times, chain=chain,
                check=check_schedule, apply=apply_schedule, convert=from_pandapower, rename_buses=rename_buses)
        except ComponentLimitError as e:
            raise _tool_error(_excess(budget, "max_components", "the number of components of a transition is at least",
                                      e.components, "Lower options.load_steps or reduce the network")) from e
        except Exception as e:
            raise _failure("cannot build the transitions", e) from e
        finally:
            component_limit.reset(previous)
        for t in cases:
            _check_components(t.model, budget)
        models = [t.model for t in cases]
        server_wall = budget.max_estimated_wall_s
        if not estimate_only:
            for message in _size_excesses(models, budget, _TRANSITIONS_ADVICE, batch=True):
                raise _tool_error(message)
        if estimate_only or max_wall_s is not None or server_wall is not None:
            limits = [x for x in (max_wall_s, server_wall) if x is not None]
            effective = min(limits) if limits else None
            estimates = []
            total_wall = 0.0
            for t in cases:
                # A run that is refused needs no estimate of the cases left; estimate_only reports them all.
                if not estimate_only and effective is not None and total_wall > effective:
                    break
                try:
                    size = estimate_transition(t, calibrate=False)
                    wall = _wall_estimate(t.model, size["steps"])
                    estimates.append({"case": t.name, "from_time": t.from_time, "to_time": t.to_time, **size,
                                      "step_wall_us": wall / max(size["steps"], 1) * 1e6,
                                      "estimated_wall_s": wall})
                    total_wall += wall
                except Exception as e:
                    # When only the server's limit asks, a case that does not run is left to the run to report.
                    if estimate_only or max_wall_s is not None:
                        raise _failure("cannot estimate the transitions", e) from e
            total_steps = sum(n for _, n, _ in _sizes(models))
            at_least = "at least " if len(estimates) < len(cases) else ""
            wall_message = None
            if effective is not None and total_wall > effective:
                if server_wall is not None and effective == server_wall:
                    advice = _TRANSITIONS_ADVICE["steps"]
                    if max_wall_s is not None:
                        advice = f"max_wall_s={max_wall_s:g} does not raise the server's limit. {advice}"
                    wall_message = _excess(budget, "max_estimated_wall_s",
                                           f"the estimated wall time in seconds is {at_least}".rstrip(), total_wall,
                                           advice)
                else:
                    wall_message = (f"estimated wall time {at_least}{total_wall:.2f} s exceeds "
                                    f"max_wall_s={max_wall_s:g} s "
                                    f"({total_steps} steps); shorten settle_time_s, increase time_step_s, or raise "
                                    "max_wall_s")
            if estimate_only:
                seen_est: list[str] = list(notes)
                for t in cases:
                    seen_est += [w for w in t.warnings if w not in seen_est]
                est_extra: dict[str, Any] = _with_warnings(seen_est)
                if len(estimates) == 1:
                    est_extra.update({
                        k: estimates[0][k] for k in (
                            "time_step_s", "end_time_s", "stages", "components", "controls", "switches", "step_wall_us"
                        )
                    })
                exceeded = list(_size_excesses(models, budget, _TRANSITIONS_ADVICE, batch=True))
                if wall_message is not None:
                    exceeded.append(wall_message)
                return {
                    **_output.header(_output.TRANSITIONS_ESTIMATE),
                    "estimate_only": True,
                    "steps": total_steps,
                    "estimated_wall_s": total_wall,
                    "budget": {"within_budget": not exceeded, "exceeded": exceeded, "limits": asdict(budget),
                               "effective_max_wall_s": effective},
                    "cases": estimates,
                    **est_extra,
                }
            if wall_message is not None:
                raise _tool_error(wall_message)
        try:
            result = run_cases(cases, jobs=jobs, out=directory, force=force)
        except Exception as e:
            raise _failure("cannot run the transitions", e) from e
        answer = _cases(result)
        made = {t.name: t for t in result.transitions}
        for row in answer["cases"]:
            t = made.get(row.get("case"))
            if t is not None:
                row["changes"] = t.changes
                row["end_time_s"] = t.end_time_s
                if len(t.stages) > 1:
                    row["times"] = [{key: value for key, value in at.items()
                                     if key in ("time", "time_s", "settled") or key.startswith("end_")}
                                    for at in result.time_rows if at.get("case") == t.name]
        seen: list[str] = list(notes)
        for w in result.warnings:
            if w not in seen:
                seen.append(w)
        return {**_output.header(_output.TRANSITIONS),
                "output_directory": str(directory), "status": result.batch.status,
                "counts": result.batch.summary.get("counts"), "warnings": seen[:MAX_WARNINGS],
                **{k: v for k, v in _with_warnings(seen).items() if k != "warnings"}, **answer}

    return s


def _budget(arguments: argparse.Namespace) -> Budget:
    """The budget of the command line: for every limit the option, or else the
    environment variable, or else the default. --no-budget lifts them all.
    A value that is not a positive number raises ValueError."""
    given = {}
    for f in fields(Budget):
        text, source = getattr(arguments, f.name), _option(f.name)
        if text is not None and arguments.no_budget:
            raise ValueError(f"{source} and --no-budget exclude each other")
        if text is None:
            text, source = os.environ.get(_variable(f.name)) or None, _variable(f.name)
        if text is None:
            continue
        seconds = f.name == "max_estimated_wall_s"
        try:
            value = float(text) if seconds else int(text)
            Budget(**{f.name: value})
        except ValueError:
            raise ValueError(f"{source} is {text!r}; give a positive {'number' if seconds else 'whole number'}"
                             ) from None
        given[f.name] = value
    return Budget.unbounded() if arguments.no_budget else Budget(**given)


def main(argv: list[str] | None = None) -> None:
    """Runs the server on stdio. The transport reads and writes UTF-8 whatever
    the encoding of the console is."""
    parser = argparse.ArgumentParser(
        prog="openkeito-mcp",
        description="MCP server of OpenKeito on stdio. Its tools read and write only under the root folder.")
    parser.add_argument("--root", metavar="DIR",
                        help="the folder under which the tools read and write; relative paths are taken from "
                             f"it (default: the environment variable {ROOT_VARIABLE}, or else the working "
                             "directory)")
    parser.add_argument("--allow-any-path", action="store_true",
                        help="let the tools read and write outside the root too (anywhere the user who starts "
                             "the server can)")
    for f in fields(Budget):
        default = f"{f.default:g}" if isinstance(f.default, float) else str(f.default)
        parser.add_argument(_option(f.name), metavar="N",
                            help=f"resource limit of the tools (default: the environment variable "
                                 f"{_variable(f.name)}, or else {default})")
    parser.add_argument("--no-budget", action="store_true",
                        help="lift every resource limit of the tools (no environment variable does this)")
    parser.add_argument("--version", action="version", version=f"openkeito-mcp {openkeito.__version__}")
    arguments = parser.parse_args(argv)
    try:
        s = server(root=arguments.root, allow_any_path=arguments.allow_any_path, budget=_budget(arguments))
    except ValueError as e:
        parser.error(str(e))
    if arguments.allow_any_path:
        print("openkeito-mcp: warning: started with --allow-any-path: the tools read and write any path that "
              "this user can, not only those under the root", file=sys.stderr, flush=True)
    if arguments.no_budget:
        print("openkeito-mcp: warning: started with --no-budget: the tools have no limit on processor time, "
              "memory or disk space", file=sys.stderr, flush=True)
    s.run("stdio")


if __name__ == "__main__":
    main()
