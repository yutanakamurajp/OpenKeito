"""The time of a run with every part taking its own switching actions and
instants (issue #51, the default where the circuit allows it), against the
run with the steps with actions solved over the whole circuit
(``OPENKEITO_WHOLE_SWITCHING``) and, with ``--baseline``, against an older
``openkeito`` (for example the last release) run as it is.

For every model given, the runs are taken in turn, ``--rounds`` times, with
``openkeito run --threads 1``; the time of a run is ``run_s`` minus
``output_s`` of its summary, and the best of each is kept. A ratio is the time
of the other run divided by the time by parts: above 1, the parts on their
own are faster. The table also gives the share of the time by parts that the
steps with actions take (``timing.action_steps_s``, the steps not solved as
steps without an action): what solving the parts of those steps side by side
could shorten. The rows of the runs are compared too (largest difference
relative to the largest value of each column).

On a processor with fast and slow cores, pin the runs to one fast core
(``--affinity 400`` on the machine of docs/performance.md: Windows
``start /affinity``). Models with only one part, or whose steps cannot be
solved by parts (``solver.switching_by_parts`` false), are reported with the
reason the summary gives.

    python scripts/switching_by_parts.py --openkeito target/release/openkeito.exe \\
        --baseline ../v0.22.0/target/release/openkeito.exe \\
        --rounds 3 --affinity 400 --out runs/by_parts examples/line_areas.json

``--partitioning every_line`` (or ``auto``, ``off``) runs a copy of every model
with that partitioning, written next to the model (so that paths in it
still hold) and removed afterwards. The table is printed as Markdown, and
written with every number to ``<out>/switching_by_parts.json``.
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

# The runs of a model: name, executable chosen by `main`, and whether the
# steps with actions are solved over the whole circuit.
KINDS = ("baseline", "whole", "parts")


def run_once(exe: Path, model: Path, out: Path, whole: bool, affinity: str | None) -> dict:
    """One run; returns its summary, or the reason there is none."""
    if out.exists():
        shutil.rmtree(out)
    env = dict(os.environ)
    env.pop("OPENKEITO_WHOLE_SWITCHING", None)
    if whole:
        env["OPENKEITO_WHOLE_SWITCHING"] = "1"
    args = [str(exe), "run", str(model), "--out", str(out), "--threads", "1"]
    if affinity and os.name == "nt":
        # The empty title: `start` takes a first argument in quotes (a path
        # with spaces) for the title of a window.
        args = ["cmd", "/c", "start", "", "/b", "/wait", "/affinity", affinity, *args]
    done = subprocess.run(args, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False)
    path = out / "summary.json"
    if not path.exists():
        return {"status": "no summary", "message": failure(done)}
    return json.loads(path.read_text(encoding="utf-8"))


def failure(done: subprocess.CompletedProcess) -> str:
    """Why a run left no summary: the first error that `openkeito run` wrote
    as JSON on its standard output, or else the last line it wrote."""
    try:
        printed = json.loads(done.stdout)
        diagnostics = printed.get("errors") or printed.get("diagnostics") or []
        if diagnostics:
            d = diagnostics[0]
            return f"{d.get('code', '')} {d.get('message', '')}".strip()
    except (ValueError, AttributeError):
        pass
    lines = (done.stderr or done.stdout or "").strip().splitlines()
    return lines[-1] if lines else f"exit {done.returncode}"


def rows(path: Path) -> list[list[float]]:
    with path.open(newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        next(reader)
        return [[float(v) for v in row[1:]] for row in reader]


def apart(a: Path, b: Path) -> float | None:
    """Largest difference of two result.csv, relative to the largest value of each column."""
    if not (a.exists() and b.exists()):
        return None
    ra, rb = rows(a), rows(b)
    if len(ra) != len(rb) or not ra:
        return None
    worst = 0.0
    for c in range(len(ra[0])):
        largest = max(abs(r[c]) for r in ra)
        if largest > 0:
            worst = max(worst, max(abs(x[c] - y[c]) for x, y in zip(ra, rb)) / largest)
    return worst


def per_step(summary: dict) -> float | None:
    timing, solver = summary.get("timing", {}), summary.get("solver", {})
    steps = solver.get("steps") or 0
    if summary.get("status") != "completed" or steps == 0:
        return None
    return (timing["run_s"] - timing.get("output_s", 0.0)) / steps


def us(t: float | None) -> str:
    return "—" if t is None else f"{1e6 * t:.2f}"


def ratio(a: float | None, b: float | None) -> str:
    return "—" if not (a and b) else f"{a / b:.2f}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("models", nargs="+", type=Path)
    parser.add_argument("--openkeito", type=Path, default=Path("target/release/openkeito.exe" if os.name == "nt" else "target/release/openkeito"))
    parser.add_argument("--baseline", type=Path, help="an older openkeito to compare with, run as it is")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--affinity", help="hexadecimal mask of the processors (Windows start /affinity)")
    parser.add_argument("--partitioning", choices=["as-is", "auto", "every_line", "off"], default="as-is")
    parser.add_argument("--out", type=Path, default=Path("switching_by_parts"))
    a = parser.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    # The table has dashes that a console in a legacy code page cannot show.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    def version(exe: Path) -> str:
        return subprocess.run([str(exe), "--version"], capture_output=True, text=True).stdout.strip()

    kinds = [k for k in KINDS if k != "baseline" or a.baseline]
    exes = {"baseline": a.baseline, "whole": a.openkeito, "parts": a.openkeito}
    versions = {k: version(exes[k]) for k in kinds}
    print(f"{versions['parts']} (baseline {versions.get('baseline', 'none')}); {a.rounds} rounds; "
          f"partitioning {a.partitioning}; affinity {a.affinity or 'none'}\n")
    print("| Model | Parts (links) | Baseline (us/step) | Over the whole (us/step) | By parts (us/step) | "
          "Ratio baseline / by parts | Ratio whole / by parts | Steps with actions (share of the time) | "
          "Split steps (whole / by parts) | Rows apart (whole / baseline) |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    results = []
    for given in a.models:
        name = given.stem
        model = given
        if a.partitioning != "as-is":
            m = json.loads(given.read_text(encoding="utf-8"))
            m["simulation"]["partitioning"] = a.partitioning
            model = given.with_name(f"{name}.{a.partitioning}.by_parts.json")
            model.write_text(json.dumps(m), encoding="utf-8")
        best: dict[str, float | None] = {k: None for k in kinds}
        last: dict[str, dict] = {}
        try:
            for _ in range(a.rounds):
                for k in kinds:
                    s = run_once(exes[k], model, a.out / f"{name}.{k}", k == "whole", a.affinity)
                    last[k] = s
                    t = per_step(s)
                    if t is not None and (best[k] is None or t < best[k]):
                        best[k] = t
        finally:
            if model != given:
                model.unlink(missing_ok=True)
        sp = last["parts"]
        solver, timing = sp.get("solver", {}), sp.get("timing", {})
        steps = solver.get("steps") or 0
        run_s = timing.get("run_s", 0.0) - timing.get("output_s", 0.0)
        share = timing.get("action_steps_s", 0.0) / run_s if run_s > 0 else None
        row = {
            "model": str(given),
            "versions": versions,
            "status": {k: last[k].get("status") for k in kinds},
            "messages": {k: last[k].get("message") for k in kinds if last[k].get("message")},
            "parts": solver.get("parts"),
            "links": solver.get("links"),
            "switching_by_parts": solver.get("switching_by_parts"),
            "switching_whole_reason": solver.get("switching_whole_reason"),
            "s_per_step": best,
            "steps": steps,
            "steps_with_actions": solver.get("steps_with_actions"),
            "action_steps_share": share,
            "split_steps": {k: last[k].get("solver", {}).get("split_steps") for k in kinds},
            "events": {k: last[k].get("event_count") for k in kinds},
            "rows_apart": {
                k: apart(a.out / f"{name}.{k}" / "result.csv", a.out / f"{name}.parts" / "result.csv")
                for k in kinds if k != "parts"
            },
        }
        results.append(row)
        if any(v != "completed" for v in row["status"].values()):
            print(f"| {name} | — | — | — | — | not completed: {row['status']} {row['messages']} | — | — | — | — |")
            continue
        base = best.get("baseline")
        if not row["switching_by_parts"]:
            print(f"| {name} | {row['parts']} ({row['links']}) | {us(base)} | {us(best['whole'])} | — | "
                  f"{ratio(base, best['parts'])} | not by parts: {row['switching_whole_reason']} | — | — | — |")
            continue
        split = row["split_steps"]
        apart_rows = row["rows_apart"]
        fmt = lambda v: "—" if v is None else f"{v:.1e}"  # noqa: E731
        print(f"| {name} | {row['parts']} ({row['links']}) | {us(base)} | {us(best['whole'])} | {us(best['parts'])} | "
              f"{ratio(base, best['parts'])} | {ratio(best['whole'], best['parts'])} | "
              f"{100 * (row['steps_with_actions'] or 0) / steps:.1f} % "
              f"({'—' if share is None else f'{100 * share:.0f} %'}) | "
              f"{100 * (split['whole'] or 0) / steps:.1f} / {100 * (split['parts'] or 0) / steps:.1f} % | "
              f"{fmt(apart_rows.get('whole'))} / {fmt(apart_rows.get('baseline'))} |")
    (a.out / "switching_by_parts.json").write_text(
        json.dumps({"rounds": a.rounds, "affinity": a.affinity, "partitioning": a.partitioning,
                    "results": results}, indent=1),
        encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
