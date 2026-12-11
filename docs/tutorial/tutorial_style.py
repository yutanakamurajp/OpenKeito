"""The look of the tutorials' figures: one quantity per panel, at most three
series, axes labelled "symbol (unit)", events as dotted lines, a title that
says what the figure shows. The four hues are those of paper/style.py, told
apart also by the line style."""

from __future__ import annotations

import matplotlib

matplotlib.use("Agg")

import matplotlib.pyplot as plt  # noqa: E402

COLORS = ["#0072B2", "#D55E00", "#009E73", "#AA4499"]
LINES = ["-", "--", "-.", ":"]
WIDTH_IN = 4.2
DPI = 200


def apply() -> None:
    plt.rcParams.update({
        "font.family": ["DejaVu Sans"],
        "mathtext.fontset": "dejavusans",
        "font.size": 9,
        "axes.titlesize": 9,
        "legend.fontsize": 8,
        "legend.frameon": False,
        "axes.grid": True,
        "grid.color": "#d9d9d9",
        "axes.spines.top": False,
        "axes.spines.right": False,
        "savefig.dpi": DPI,
        # The same PNG bytes on every run of the same matplotlib.
        "svg.hashsalt": "openkeito",
    })


def series(k: int) -> dict:
    """Keyword arguments of the k-th series for Axes.plot."""
    return {"color": COLORS[k], "linestyle": LINES[k]}


def event(ax, t: float, label: str | None = None, y: float = 1.0) -> None:
    """A dotted line at the time of an event, with a short label beside it at
    the height y (a fraction of the axes)."""
    ax.axvline(t, color="black", linewidth=0.8, linestyle=":")
    if label:
        ax.annotate(label, (t, y), xycoords=("data", "axes fraction"), xytext=(4, -3),
                    textcoords="offset points", ha="left", va="top", fontsize=8)


def save(fig, path) -> None:
    fig.savefig(path, metadata={"Software": None})
    plt.close(fig)
