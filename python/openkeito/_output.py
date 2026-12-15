"""The documents the Python package writes: their names and versions, and how a
file of one is put in place (docs/model.md, "Output formats").

The names of the documents of the command (RUN_SUMMARY ... VALIDATE) are those
of crates/openkeito-cli/src/output.rs; a test holds the two together.
"""

from __future__ import annotations

import itertools
import os
import time
from pathlib import Path
from typing import Any

#: ``format_version`` of every document below.
FORMAT_VERSION = "1"

# The documents of the command, which the MCP server also returns.
RUN_SUMMARY = "openkeito-run-summary"
SCAN_SUMMARY = "openkeito-scan-summary"
BATCH_SUMMARY = "openkeito-batch-summary"
TOPOLOGY = "openkeito-topology"
VALIDATE = "openkeito-validate"
# The JSON header of the binary result files (result.okbin, scan.okbin).
RESULT_BINARY = "openkeito-result-binary"

# The answers of the other tools of the MCP server.
COMPONENTS = "openkeito-components"
QUERY_RESULT = "openkeito-query-result"
CONVERSION = "openkeito-conversion"
SCHEDULE_GENERATION = "openkeito-schedule-generation"
TIME_SLICES = "openkeito-time-slices"
TRANSITIONS = "openkeito-transitions"
TRANSITIONS_ESTIMATE = "openkeito-transitions-estimate"

# Files (impedance.json and suite.json keep their own ``version`` "0.1").
MAPPING = "openkeito-mapping"
IMPEDANCE = "openkeito-impedance"
SUITE_RESULT = "openkeito-suite-result"

_counter = itertools.count()
#: Attempts to move a finished file onto its name while another program holds
#: the old one open (Windows only).
_REPLACE_ATTEMPTS = 10


def header(format: str) -> dict[str, Any]:
    """``format``, ``format_version``, ``tool`` and ``version`` of a document."""
    from . import __version__

    return {"format": format, "format_version": FORMAT_VERSION, "tool": "openkeito", "version": __version__}


def _put(temporary: Path, path: Path, overwrite: bool) -> None:
    """Moves a finished file onto ``path``. Without ``overwrite`` an existing
    file is left (FileExistsError), also one that appeared just now."""
    if not overwrite:
        if os.name == "nt":
            os.rename(temporary, path)  # refuses an existing file on Windows
            return
        try:
            os.link(temporary, path)
        except FileExistsError:
            raise
        except OSError:
            # A file system without hard links: check, then rename.
            if os.path.lexists(path):
                raise FileExistsError(f"{path} exists") from None
        else:
            os.unlink(temporary)
            return
    for attempt in range(1, _REPLACE_ATTEMPTS + 1):
        try:
            os.replace(temporary, path)
            return
        except PermissionError:
            if os.name != "nt" or attempt == _REPLACE_ATTEMPTS:
                raise
            time.sleep(attempt * 0.01)


def write_atomic(path: str | os.PathLike, text: str, *, overwrite: bool = True) -> None:
    """Writes a text (UTF-8, line ends as in ``text``) so that ``path`` never
    holds a part of it: into a new file in the same directory, which takes the
    name only when it is written and synced. When this fails, ``path`` is left
    as it was and the new file is removed."""
    path = Path(path)
    while True:
        temporary = path.with_name(f".{path.name}.tmp.{os.getpid()}.{next(_counter)}")
        try:
            f = open(temporary, "x", encoding="utf-8", newline="")
        except FileExistsError:
            continue  # left by a killed process with the same id
        break
    try:
        with f:
            f.write(text)
            f.flush()
            os.fsync(f.fileno())
        _put(temporary, path, overwrite)
    finally:
        # Gone already when it took the name.
        temporary.unlink(missing_ok=True)
