"""The versions of the model format, for the modules of the package.

The native module (crate ``openkeito-model``, ``FormatVersion``) is the one
source of the versions: ``CURRENT`` is the version a new model declares and
``SUPPORTED`` every version this build reads, oldest first. Versions are
compared as numbers ("0.10" is later than "0.9"), never as text.
"""

from __future__ import annotations

from typing import Any

from . import _native

__all__ = ["CURRENT", "SUPPORTED", "rank", "at_least", "newest", "raise_to"]

#: The current version of the model format ("0.21").
CURRENT: str = _native.format_version()
#: Every version of the model format this build reads, oldest first.
SUPPORTED: tuple[str, ...] = tuple(_native.supported_format_versions())


def rank(version: Any) -> tuple[int, ...]:
    """The rank of a format version: "0.10" is later than "0.5" and "0.9" (a
    version that is not one ranks lowest)."""
    try:
        return tuple(int(x) for x in str(version).split("."))
    except ValueError:
        return ()


def at_least(version: Any, needed: str) -> bool:
    """True when ``version`` is ``needed`` or later."""
    return rank(version) >= rank(needed)


def newest(*versions: Any) -> Any:
    """The latest of ``versions`` (the first of equal ones)."""
    return max(versions, key=rank)


def raise_to(model: dict[str, Any], needed: str) -> dict[str, Any]:
    """Sets ``"version"`` of ``model`` to ``needed`` when it is older; never
    lowers it. Returns ``model``."""
    if not at_least(model.get("version"), needed):
        model["version"] = needed
    return model
