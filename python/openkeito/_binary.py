"""Reading the binary result files (``result.okbin``, ``scan.okbin``; OKBIN
version 1, docs/model.md "Binary result files").

A file is a prefix of 24 bytes, a JSON header, zero bytes up to a multiple of
8, and rows of little-endian float64 ``[axis, column 0, ...]``. The number of
rows is the length of the file, so the file of a run that was killed is still
read: whole rows only, and what is left over is refused unless
``allow_partial`` says to drop it.

The names and sizes are those of crates/openkeito-cli/src/binary.rs; a test
reads files that the command writes.
"""

from __future__ import annotations

import json
import os
import struct
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np

from . import _output

#: ``format`` of the JSON header.
RESULT_BINARY = _output.RESULT_BINARY
#: The first 8 bytes of a file.
MAGIC = b"OKBIN\r\n\x1a"
#: Version of the layout of the prefix and the rows.
BINARY_VERSION = 1
#: Bytes before the JSON header.
PREFIX_LEN = 24
#: The largest header that is read.
MAX_HEADER_LEN = 16 * 1024 * 1024
#: The suffixes of the binary result files, and the CSV files they stand for.
SUFFIX = ".okbin"
FILES = ("result.okbin", "scan.okbin")

_PREFIX = struct.Struct("<8sHHIII")


@dataclass(frozen=True)
class BinaryInfo:
    """What the prefix and the header of a file say, and what its length
    makes of the rest."""

    path: Path
    header: dict[str, Any]
    #: Values per row: the axis and the columns.
    column_count: int
    #: Where the rows start.
    data_offset: int
    file_size: int
    #: Rows that are whole.
    complete_rows: int
    #: Bytes after the last whole row; 0 for a file that was written to its end.
    trailing_bytes: int

    @property
    def kind(self) -> str:
        """``"run"`` or ``"scan"``."""
        return self.header["kind"]

    @property
    def axis_name(self) -> str:
        return self.header["axis"]["name"]

    @property
    def columns(self) -> list[dict[str, Any]]:
        """``name``, ``kind``, ``unit`` and ``target`` of every column after the axis."""
        return self.header["columns"]

    @property
    def names(self) -> list[str]:
        return [c["name"] for c in self.columns]


def _bad(path: Path, why: str) -> ValueError:
    return ValueError(f"{path} is not a binary result file that can be read: {why}")


def read_info(path: str | os.PathLike) -> BinaryInfo:
    """Reads the prefix and the header of a binary result file. Raises
    ValueError for a file that is not one, whose version or flags are not
    known, or whose header does not describe its columns."""
    path = Path(path)
    with open(path, "rb") as f:
        head = f.read(PREFIX_LEN)
        if len(head) < PREFIX_LEN:
            raise _bad(path, f"it has {len(head)} bytes, less than the prefix of {PREFIX_LEN}")
        magic, version, flags, header_len, column_count, data_offset = _PREFIX.unpack(head)
        if magic != MAGIC:
            raise _bad(path, "it does not start with the magic bytes OKBIN (is it a text-mode copy?)")
        if version != BINARY_VERSION:
            raise _bad(path, f"binary version {version} is not known (this package reads {BINARY_VERSION}); "
                             "update openkeito")
        if flags != 0:
            raise _bad(path, f"flags {flags:#x} are not known; update openkeito")
        if header_len > MAX_HEADER_LEN:
            raise _bad(path, f"the header of {header_len} bytes is larger than {MAX_HEADER_LEN}")
        if column_count < 1:
            raise _bad(path, "it has no axis column")
        if data_offset != -(-(PREFIX_LEN + header_len) // 8) * 8:
            raise _bad(path, f"the data offset {data_offset} is not that of a header of {header_len} bytes "
                             "(the next multiple of 8 after the prefix and the header)")
        text = f.read(header_len)
        padding = f.read(data_offset - PREFIX_LEN - header_len)
        if len(text) < header_len or len(padding) < data_offset - PREFIX_LEN - header_len:
            raise _bad(path, "it ends inside the header")
        file_size = os.fstat(f.fileno()).st_size
    if file_size < data_offset:
        raise _bad(path, "it ends before its data")
    try:
        header = json.loads(text.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as e:
        raise _bad(path, f"the header is not JSON text ({e})") from None
    if not isinstance(header, dict) or header.get("format") != RESULT_BINARY:
        raise _bad(path, f"the header is not of the format {RESULT_BINARY!r}")
    if padding.strip(b"\0"):
        raise _bad(path, "the padding after the header is not zero bytes")
    if header.get("format_version") != "1":
        raise _bad(path, f"header format_version {header.get('format_version')!r} is not known")
    for key, expected in (("dtype", "f64"), ("endianness", "little"), ("layout", "row_major")):
        if header.get(key) != expected:
            raise _bad(path, f"{key} is {header.get(key)!r}, not {expected!r}")
    axis, columns = header.get("axis"), header.get("columns")
    if not isinstance(axis, dict) or not isinstance(axis.get("name"), str) or header.get("kind") not in ("run", "scan"):
        raise _bad(path, "the header does not name its axis and kind")
    if not isinstance(columns, list) or not all(isinstance(c, dict) and isinstance(c.get("name"), str)
                                                for c in columns):
        raise _bad(path, "the header does not list the columns")
    if len(columns) + 1 != column_count:
        raise _bad(path, f"the header lists {len(columns)} columns and the prefix says {column_count - 1}")
    rows, extra = divmod(file_size - data_offset, column_count * 8)
    return BinaryInfo(path, header, column_count, data_offset, file_size, rows, extra)


def check_complete(info: BinaryInfo, allow_partial: bool, rows: int | None = None) -> None:
    """Raises ValueError for a file with bytes after its last whole row, or
    (``rows``: what summary.json says) with another number of rows, unless
    ``allow_partial``."""
    if allow_partial:
        return
    if info.trailing_bytes:
        raise ValueError(
            f"{info.path} ends inside a row: {info.trailing_bytes} bytes after {info.complete_rows} whole rows "
            "(the run was interrupted, or the file was cut); pass allow_partial=True to read the whole rows")
    if rows is not None and rows != info.complete_rows:
        raise ValueError(
            f"{info.path} holds {info.complete_rows} rows and summary.json says {rows} (the run was interrupted "
            "or the disk was full); pass allow_partial=True to read the rows that are there")


def read_matrix(path: str | os.PathLike, *, mmap: bool = False, allow_partial: bool = False,
                rows: int | None = None) -> tuple[BinaryInfo, np.ndarray]:
    """The rows of a binary result file as an array of shape (rows, 1 + columns),
    the axis first. With ``mmap`` it is a read-only ``numpy.memmap`` of the
    file (no copy: close it by dropping every reference); without, the file is
    read into memory once and closed."""
    info = read_info(path)
    check_complete(info, allow_partial, rows)
    return info, matrix_of(info, mmap=mmap)


def matrix_of(info: BinaryInfo, *, mmap: bool = False) -> np.ndarray:
    """The whole rows of the file that ``info`` describes, as `read_matrix`
    gives them (the checks of `check_complete` are the caller's)."""
    shape = (info.complete_rows, info.column_count)
    if info.complete_rows == 0:
        return np.empty(shape, dtype="<f8")
    if mmap:
        return np.memmap(info.path, dtype="<f8", mode="r", offset=info.data_offset, shape=shape)
    data = np.fromfile(info.path, dtype="<f8", count=shape[0] * shape[1], offset=info.data_offset)
    if data.size != shape[0] * shape[1]:
        raise ValueError(f"{info.path} was cut while it was read")
    return data.reshape(shape)


def is_binary(path: str | os.PathLike) -> bool:
    """True for a file that starts with the magic bytes of the format."""
    try:
        with open(path, "rb") as f:
            return f.read(len(MAGIC)) == MAGIC
    except OSError:
        return False
