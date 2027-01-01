"""OpenKeito: an open electromagnetic transient (EMT) simulator.

The models, summaries and diagnostics are those of the `openkeito` command
(see docs/model.md); this package runs the same Rust core in process.

    import openkeito
    result = openkeito.run(model)          # a dict, a JSON string or a path
    result.status                          # "completed"
    result["V(n3)"]                        # numpy array, one value per row
    result.time                            # the time_s column

A run can write its rows as a binary file (``result_format="binary"``: 8 bytes
a value, much faster to write and to read), and ``load_result`` reads a result
directory or file back, as text or binary, in memory or memory-mapped.

Failures raise OpenKeitoError, which carries the diagnostics (code, path,
message, hint) of the summary; so does a model file that cannot be read (E300).
"""

from __future__ import annotations

import csv
import json
import math
import os
from collections.abc import Callable, Iterable, Mapping
from pathlib import Path
from typing import Any, Union

import numpy as np

from . import _binary, _native, _output

__all__ = [
    "BatchResult",
    "OpenKeitoError",
    "Result",
    "components",
    "load_result",
    "run",
    "run_batch",
    "scan",
    "schema",
    "topology",
    "validate",
]

__version__: str = _native.version()

ModelLike = Union[Mapping[str, Any], str, os.PathLike]


class OpenKeitoError(Exception):
    """A model was invalid or a run failed. `summary` is the whole document,
    `diagnostics` its errors and `warnings` the warnings found beside them,
    each with code, path, message and hint."""

    def __init__(self, summary: Mapping[str, Any]):
        self.summary = dict(summary)
        self.diagnostics: list[dict[str, Any]] = list(summary.get("errors", []))
        self.warnings: list[dict[str, Any]] = list(summary.get("warnings", []))
        lines = [
            f"{d.get('code')} at {d.get('path')}: {d.get('message')} (hint: {d.get('hint')})"
            for d in self.diagnostics
        ]
        super().__init__("\n".join(lines) or "the run failed")


def _failed(format: str, kind: str, label: str, errors: list[dict[str, Any]],
            **extra: Any) -> dict[str, Any]:
    """The document of a request that failed before it ran, as the command
    gives it: `kind` ("model" or "batch") names what `label` is."""
    return {**_output.header(format), kind: {"path": label}, "errors": errors, "warnings": [], **extra}


def _model_text(model: ModelLike, format: str = _output.RUN_SUMMARY) -> str:
    """JSON text of a model given as a dict, as JSON text or as a file path.
    A file that cannot be read, or is not UTF-8 text, raises OpenKeitoError
    with E300, as the command reports it, in a failed document of `format`."""
    if isinstance(model, Mapping):
        return json.dumps(model)
    if not isinstance(model, os.PathLike):
        text = str(model)
        if text.lstrip().startswith("{"):
            return text
    path = Path(model)
    try:
        return path.read_bytes().decode("utf-8")
    except UnicodeDecodeError:
        message, hint = "the model file is not UTF-8 text", "Save the model as UTF-8 JSON."
    except OSError as e:
        message, hint = f"the model file cannot be read: {e}", "Check the path."
    error = {"code": "E300", "severity": "error", "path": str(path), "message": message, "hint": hint}
    raise OpenKeitoError(_failed(format, "model", str(path), [error], status="failed"))


def _unreadable(e: OpenKeitoError, format: str, **extra: Any) -> dict[str, Any]:
    """The document of `validate` or `topology` (`format`) for a model file
    that cannot be read: `valid` false and the error, as the command gives."""
    return {**_output.header(format), **extra, "valid": False, "errors": e.diagnostics, "warnings": []}


def _model_dir(model: ModelLike) -> str | None:
    """The folder of a model given as a file path, which the paths of its dll
    blocks are relative to; None (the current directory) for a dict or text."""
    if isinstance(model, Mapping):
        return None
    if not isinstance(model, os.PathLike) and str(model).lstrip().startswith("{"):
        return None
    return os.fspath(Path(model).parent)


def _out(out: str | os.PathLike | None) -> str | None:
    return None if out is None else os.fspath(out)


def _result_format(value: Any) -> str:
    """`value` if it is "csv" or "binary"; ValueError before anything runs."""
    if not isinstance(value, str) or value not in ("csv", "binary"):
        raise ValueError(f"result_format is \"csv\" or \"binary\", not {value!r}")
    return value


def _thread_search(value: Any) -> str:
    """`value` if it is "repeat", "once" or "off"; ValueError before anything runs."""
    if not isinstance(value, str) or value not in ("repeat", "once", "off"):
        raise ValueError(f"thread_search is \"repeat\", \"once\" or \"off\", not {value!r}")
    return value


def _output_thread(value: Any) -> bool:
    if not isinstance(value, (bool, np.bool_)):
        raise ValueError(f"output_thread is True or False, not {value!r}")
    return bool(value)


def _keep_rows(value: Any) -> bool:
    if not isinstance(value, (bool, np.bool_)):
        raise ValueError(f"keep_rows is True or False, not {value!r}")
    return bool(value)


class Result:
    """The result of a run or a scan: its summary and its recorded values.

    ``result["V(n3)"]`` and ``result.time`` are arrays of one value per row.
    Of a result from ``load_result(path, mmap=True)`` they are views of the
    mapped file. ``close()`` (or the end of the ``with`` block) makes the
    Result itself drop them, and it refuses values afterwards, but an array
    that was taken from it earlier (or a DataFrame from ``to_pandas(copy=False)``)
    still reads, and keeps the file mapped, until it is dropped too: on Windows
    a mapped file cannot be removed or overwritten meanwhile. Use the result
    as a context manager and do not keep its arrays beyond it."""

    def __init__(self, raw: Mapping[str, Any]):
        self.summary: dict[str, Any] = json.loads(raw["summary"])
        self.code: int = int(raw["code"])
        names = list(raw.get("names", []))
        values = raw.get("values")
        self.axis: np.ndarray = raw.get("axis", np.zeros(0))
        self.columns: list[str] = names
        self._values = {n: values[k] for k, n in enumerate(names)} if values is not None else {}
        # The same values as one (rows, columns) array, which `to_pandas`
        # hands to pandas as it is: the transpose of the (columns, rows) array
        # of the run, a view of it.
        if values is None:
            self._matrix: np.ndarray | None = None
        else:
            self._matrix = values.T if names else np.empty((len(self.axis), 0))
        self._owner: Any = None
        self._closed = False

    @classmethod
    def _loaded(cls, summary: dict[str, Any], code: int, data: np.ndarray, names: list[str],
                owner: Any = None) -> "Result":
        """A result over the (rows, 1 + columns) array of a file: the axis and
        every column are views of it. `owner` is what `close` lets go of."""
        result = cls.__new__(cls)
        result.summary = summary
        result.code = code
        data = data.view(np.ndarray)
        result.axis = data[:, 0]
        result.columns = names
        result._matrix = data[:, 1:]
        result._values = {n: result._matrix[:, k] for k, n in enumerate(names)}
        result._owner = owner
        result._closed = False
        return result

    @property
    def status(self) -> str:
        return self.summary.get("status", "failed")

    @property
    def ok(self) -> bool:
        return self.status == "completed"

    @property
    def warnings(self) -> list[dict[str, Any]]:
        return list(self.summary.get("warnings", []))

    @property
    def time(self) -> np.ndarray:
        """The time_s column of a run (frequency_hz of a scan)."""
        return self.axis

    @property
    def frequency(self) -> np.ndarray:
        return self.axis

    def __getitem__(self, column: str) -> np.ndarray:
        if self._closed:
            raise ValueError("the result is closed: its values were views of a file that is released")
        try:
            return self._values[column]
        except KeyError:
            raise KeyError(f"no column {column!r}; columns: {', '.join(self.columns)}") from None

    def __contains__(self, column: str) -> bool:
        return column in self._values

    def to_pandas(self, copy: bool = True):
        """The values as a pandas DataFrame indexed by time (or frequency).

        By default the DataFrame has its own copy of the values. With
        ``copy=False`` it shares them with the result (no copy of the columns:
        for a result of ``load_result(path, mmap=True)`` it is a read-only view
        of the file, which stays mapped for as long as the DataFrame is
        referenced, also after ``close()``); writing into it then writes into
        the result, or is refused for a read-only file."""
        import pandas as pd

        if self._closed:
            raise ValueError("the result is closed: its values were views of a file that is released")
        result = self.summary.get("result", {})
        index_name = result.get("time_column") or result.get("frequency_column", "time_s")
        matrix = self._matrix if self._matrix is not None else np.empty((len(self.axis), 0))
        return pd.DataFrame(matrix, index=pd.Index(self.axis, name=index_name, copy=copy),
                            columns=self.columns, copy=copy)

    def close(self) -> None:
        """Lets go of the file of a result read with ``mmap=True``: the result
        gives no values afterwards, and the file is unmapped once no array
        taken from the result earlier is referenced any more. Does nothing to a result in memory."""
        if self._owner is None:
            return
        self._owner = None
        self._closed = True
        self.axis = np.zeros(0)
        self._matrix = None
        self._values = {}

    def __enter__(self) -> "Result":
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def raise_for_status(self) -> "Result":
        if not self.ok:
            raise OpenKeitoError(self.summary)
        return self

    def __repr__(self) -> str:
        return f"<openkeito.Result {self.status}, {len(self.axis)} rows, columns {self.columns}>"


class BatchResult:
    """The result of `run_batch`: the batch summary and one Result per case."""

    def __init__(self, raw: Mapping[str, Any], names: list[str]):
        self.summary: dict[str, Any] = json.loads(raw["summary"])
        self.code: int = int(raw["code"])
        self.cases: dict[str, Result] = {
            name: Result(case) for name, case in zip(names, raw["cases"])
        }

    @property
    def status(self) -> str:
        return self.summary.get("status", "failed")

    @property
    def ok(self) -> bool:
        return self.status == "completed"

    def __getitem__(self, name: str) -> Result:
        return self.cases[name]

    def __repr__(self) -> str:
        return f"<openkeito.BatchResult {self.status}, {self.summary.get('counts')}>"


def validate(model: ModelLike) -> dict[str, Any]:
    """The document of `openkeito validate`: valid, errors, warnings. A model
    file that cannot be read is not valid (E300)."""
    try:
        text = _model_text(model)
    except OpenKeitoError as e:
        return _unreadable(e, _output.VALIDATE, model={"path": e.diagnostics[0]["path"]})
    return json.loads(_native.validate(text, _model_dir(model)))


def topology(model: ModelLike) -> dict[str, Any]:
    """The document of `openkeito topology`: the connections of a model.

    `components` (each with its `terminals`: the field that names it, its
    place in the model and its nodes), `nodes`, `buses`, `controls` (the
    blocks with their inputs and outputs), `signals` (which block gives a
    signal and which blocks, components and outputs read it) and
    `diagnostics` (the components, blocks, nodes and buses that each error
    and warning is about), with `valid`, `errors` and `warnings` as
    `validate` reports them. A model that can be read has its connections
    also when it is not valid; a text or a file that cannot be read has only
    `errors`.
    """
    try:
        text = _model_text(model)
    except OpenKeitoError as e:
        return _unreadable(e, _output.TOPOLOGY, command="topology")
    return json.loads(_native.topology(text))


def run(
    model: ModelLike,
    out: str | os.PathLike | None = None,
    *,
    force: bool = False,
    threads: int | None = None,
    check: bool = True,
    result_format: str = "csv",
    keep_rows: bool = True,
    controller: Callable[[float, Mapping[str, float]], Mapping[str, float] | None] | None = None,
    control_period_s: float | None = None,
    control_interval_steps: int | None = None,
    thread_search: str = "repeat",
    output_thread: bool = False,
) -> Result:
    """Runs a model. With `out`, also writes result.csv, events.csv and
    summary.json there, as `openkeito run`. `threads` overrides
    simulation.threads. Raises OpenKeitoError unless the run completed (with
    check=False, returns the failed Result instead).

    `result_format` is "csv" (result.csv) or "binary" (result.okbin, which
    `load_result` reads back; 8 bytes a value). With `keep_rows=False` the
    rows are not kept in memory either: the Result has the summary only (a
    run of millions of rows into `out` is then read back with `load_result`).
    Both are checked before anything runs (ValueError).

    `thread_search` is how often a run on several threads measures how many
    of them pay off: "repeat" (near the start and after every 16,384 steps),
    "once" (near the start only) or "off" (every step on `threads` threads,
    at most the processors and the parts). The results are the same.
    "once" can keep a slow number to the end of the run: use "off" when the
    fast number is known, otherwise "repeat".

    `output_thread=True` lets a thread of its own write the rows and
    events.csv, and keep the rows, so that the solver does not do it itself;
    it needs a free processor beside those of the solver. The results are the
    same. A controller is still called on the thread that called `run`.

    When `controller` is given, it is called as `controller(t, state)` at
    t = 0 and every `control_interval_steps` steps (or `control_period_s`,
    defaulting to 1 step), receiving a mapping of control signal names and
    output column names to floats, and returning a mapping of signal overrides
    (or None / {} to hold the current zero-order-held values)."""
    result_format = _result_format(result_format)
    keep_rows = _keep_rows(keep_rows)
    thread_search = _thread_search(thread_search)
    output_thread = _output_thread(output_thread)
    if controller is None:
        if control_period_s is not None or control_interval_steps is not None:
            raise ValueError("control_period_s and control_interval_steps require a controller")
        result = _unread_or(
            model, check,
            lambda text: _native.run(text, _out(out), force, threads, _model_dir(model), keep_rows,
                                     result_format, thread_search, output_thread),
        )
        return result.raise_for_status() if check else result

    if not callable(controller):
        raise ValueError("controller must be callable")
    if control_period_s is not None and control_interval_steps is not None:
        raise ValueError("pass at most one of control_period_s and control_interval_steps")

    interval_steps: int | None = None
    period_s: float | None = None
    if control_interval_steps is not None:
        if isinstance(control_interval_steps, bool) or not isinstance(
            control_interval_steps, (int, np.integer)
        ):
            raise ValueError("control_interval_steps must be an integer >= 1")
        interval_steps = int(control_interval_steps)
        if interval_steps < 1:
            raise ValueError("control_interval_steps must be >= 1")
    elif control_period_s is not None:
        if isinstance(control_period_s, bool) or not isinstance(
            control_period_s, (int, float, np.integer, np.floating)
        ):
            raise ValueError("control_period_s must be a finite positive number")
        period_s = float(control_period_s)
        if not math.isfinite(period_s) or period_s <= 0.0:
            raise ValueError("control_period_s must be a finite positive number")

    result = _unread_or(
        model,
        check,
        lambda text: _native.run_with_controller(
            text,
            controller,
            _out(out),
            force,
            threads,
            period_s,
            interval_steps,
            _model_dir(model),
            keep_rows,
            result_format,
            thread_search,
            output_thread,
        ),
    )
    return result.raise_for_status() if check else result


def _unread_or(model: ModelLike, check: bool, run: Callable[[str], Any],
               format: str = _output.RUN_SUMMARY) -> Result:
    """`run(text)` of the model's text as a Result. A model file that cannot
    be read raises OpenKeitoError (E300), or with check=False is a failed
    Result with code 2, as the command exits."""
    try:
        text = _model_text(model, format)
    except OpenKeitoError as e:
        if check:
            raise
        return Result({"summary": json.dumps(e.summary), "code": 2})
    return Result(run(text))


def scan(
    model: ModelLike,
    out: str | os.PathLike | None = None,
    *,
    force: bool = False,
    check: bool = True,
    result_format: str = "csv",
    keep_rows: bool = True,
) -> Result:
    """Computes the model's frequency_scan. Columns are those of scan.csv
    (or of scan.okbin, with `result_format="binary"`; see `run`)."""
    result_format = _result_format(result_format)
    keep_rows = _keep_rows(keep_rows)
    result = _unread_or(model, check,
                        lambda text: _native.scan(text, _out(out), force, keep_rows, result_format),
                        _output.SCAN_SUMMARY)
    return result.raise_for_status() if check else result


def run_batch(
    cases: Mapping[str, ModelLike] | Iterable[tuple[str, ModelLike]],
    out: str | os.PathLike | None = None,
    *,
    jobs: int | None = None,
    force: bool = False,
    keep_rows: bool = False,
    result_format: str = "csv",
) -> BatchResult:
    """Runs many models in parallel (`jobs` threads; default: the logical
    processors that the process may run on). Every case is independent, so the results are the same as
    in a sequential run, bit for bit. With `out`, each valid case writes its
    result files and `model.json` into out/<name>, plus batch-summary.json and
    batch-metrics.csv. With keep_rows, every case's values are kept in memory.
    `result_format` ("csv" or "binary") is that of the result file of every case
    (batch-metrics.csv stays CSV).

    A case name is also a directory name: letters, digits, '_', '-' and '.',
    unique also when upper and lower case are not told apart. Names that are
    not, an `out` that already holds a batch result (without force), a
    model file that cannot be read (E300), and threads that the system
    refuses to start (E302; jobs=1 starts none) raise OpenKeitoError before
    anything runs."""
    result_format = _result_format(result_format)
    items = list(cases.items()) if isinstance(cases, Mapping) else list(cases)
    names = [name for name, _ in items]
    texts, errors = [], []
    for name, m in items:
        try:
            texts.append((name, _model_text(m)))
        except OpenKeitoError as e:
            errors.extend({**d, "path": f"case \"{name}\": {d['path']}"} for d in e.diagnostics)
    if errors:
        raise OpenKeitoError(_failed(_output.BATCH_SUMMARY, "batch", "<inline>", errors,
                                     command="batch", status="failed"))
    raw = _native.run_batch(texts, _out(out), jobs, force, keep_rows, result_format)
    result = BatchResult(raw, names)
    if "cases" not in result.summary:
        # The request itself was refused: nothing ran.
        raise OpenKeitoError(result.summary)
    return result


def schema(batch: bool = False, schedule: bool = False) -> dict[str, Any]:
    """JSON Schema of the model format (or of the batch or the schedule
    format)."""
    return json.loads(_native.schema(batch, schedule))


def components() -> list[dict[str, Any]]:
    """Component types with parameters, units, sign conventions, examples."""
    return json.loads(_native.components())


#: The files of the rows in a result directory, by what they hold.
_RESULT_FILES = ("result.okbin", "result.csv", "scan.okbin", "scan.csv")


def load_result(path: str | os.PathLike, *, mmap: bool = False, allow_partial: bool = False) -> Result:
    """Reads the result of a run or a scan: the directory that `openkeito run`
    or `openkeito scan` wrote (its summary.json and result.okbin, result.csv,
    scan.okbin or scan.csv), or one such file.

    A directory gives the summary of summary.json (`status`, also of a run that
    failed: check `ok` or call `raise_for_status`); a file alone has the
    status "unknown". Without ``mmap`` a binary file is read into memory
    (one copy, and the file is closed). With ``mmap=True`` the arrays are views
    of the file (no copy; binary files only): use the result in a ``with``
    block, or call ``close()``, to release the file.

    The rows of a binary file are those that its length holds. A file that
    ends inside a row, or a directory whose summary.json says another number
    of rows (an interrupted run, a full disk), raises ValueError unless
    ``allow_partial=True``, which reads the whole rows that are there (for a
    text file: the rows before one that is not whole). The Result of a file
    that was cut has ``summary["result"]["truncated_bytes"]`` when bytes were
    dropped."""
    path = Path(path)
    summary: dict[str, Any] | None = None
    if path.is_dir():
        found = [n for n in _RESULT_FILES if (path / n).is_file()]
        if not found:
            raise FileNotFoundError(f"{path} holds none of {', '.join(_RESULT_FILES)}")
        if len(found) > 1:
            raise ValueError(f"{path} holds more than one result file ({', '.join(found)}); "
                             "pass the file you mean")
        file = path / found[0]
        if (path / "summary.json").is_file():
            try:
                summary = json.loads((path / "summary.json").read_text(encoding="utf-8"))
            except (OSError, ValueError) as e:
                raise ValueError(f"{path / 'summary.json'} cannot be read: {e}") from None
            if not isinstance(summary, dict):
                raise ValueError(f"{path / 'summary.json'} is not a summary")
    else:
        file = path
    recorded = None
    if summary is not None:
        rows = (summary.get("result") or {}).get("rows")
        recorded = rows if isinstance(rows, int) and not isinstance(rows, bool) else None

    if file.suffix == _binary.SUFFIX or _binary.is_binary(file):
        info, data = _binary.read_matrix(file, mmap=mmap, allow_partial=allow_partial, rows=recorded)
        names = info.names
        owner = data if mmap and data.size else None
        axis_name, columns, trailing = info.axis_name, info.columns, info.trailing_bytes
        form = "binary"
    else:
        if mmap:
            raise ValueError(f"mmap=True needs a binary result file (result.okbin); {file} is text")
        names, axis_name, data, trailing = _read_text_matrix(file, allow_partial, recorded)
        columns, form, owner = [{"name": n} for n in names], "csv", None
    if summary is None:
        key = "frequency_column" if axis_name == "frequency_hz" else "time_column"
        summary = {"status": "unknown",
                   "result": {"result_format": form, "rows": len(data), key: axis_name, "columns": columns}}
        code = 0
    else:
        code = 0 if summary.get("status") == "completed" else 1
    if trailing:
        summary.setdefault("result", {})["truncated_bytes"] = trailing
    return Result._loaded(summary, code, data, names, owner)


def _read_text_matrix(file: Path, allow_partial: bool,
                      recorded: int | None) -> tuple[list[str], str, np.ndarray, int]:
    """The names of the columns after the axis of a result.csv or scan.csv, the
    name of its axis, its (rows, 1 + columns) array (an empty cell is NaN) and
    the characters dropped from a row that was not whole (with allow_partial)."""
    rows: list[list[float]] = []
    dropped = 0
    with open(file, newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        header = next(reader, None)
        if not header:
            raise ValueError(f"{file} is empty")
        for row in reader:
            if not row:
                continue
            try:
                if len(row) != len(header):
                    raise ValueError("wrong number of cells")
                rows.append([float(x) if x != "" else math.nan for x in row])
            except ValueError:
                if not allow_partial:
                    raise ValueError(
                        f"{file}: row {len(rows) + 1} is not whole (the run was interrupted, or the disk was "
                        "full); pass allow_partial=True to read the rows before it") from None
                dropped = len(",".join(row))
                break
    if recorded is not None and recorded != len(rows) and not allow_partial:
        raise ValueError(f"{file} holds {len(rows)} rows and summary.json says {recorded} (the run was "
                         "interrupted or the disk was full); pass allow_partial=True to read the rows that are there")
    matrix = np.array(rows, dtype=float).reshape(len(rows), len(header))
    return header[1:], header[0], matrix, dropped
