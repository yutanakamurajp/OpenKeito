"""The run times of the representative models, of one ``openkeito`` and, with
``--baseline``, of an older one, and the verdict of docs/performance.md on the
change ("Changes that must not slow down other models": at most 20 % per step
for a reference case, at most 5 % for a model that does not use what the
change adds). docs/benchmarks.md says how it is used.

The models are the cases of ``benchmarks/work_counts.json``: every example and
every benchmark model, the same that ``tests/work_counts.rs`` of
``openkeito-cli`` counts the work of. Each is run with
``openkeito run --threads 1`` (``--threads`` to change), ``--rounds`` times,
the two programs in turn and in the opposite order every other round, so that
a machine that gets slower or faster during the measurement moves both. The
time of a run is ``run_s - output_s`` of its summary (without building the
circuit and writing the result), divided by its steps; the best of the rounds
is kept, and the noise of a program on a case is how far its median lies
above its best.

The verdict is a report, not a test: it never fails. Times on a shared
machine (a hosted runner of GitHub Actions) move by several percent from run
to run, more than the 5 % rule. A change beyond the noise is a reason to
measure on a quiet machine as docs/performance.md says (one fast core, the
builds in turn), not a finding. The work of the solver is compared too: when
the counts of the two programs differ, the change of the time has a cause in
the work (and ``work_counts.json`` changed with it).

    python scripts/benchmark.py --openkeito target/release/openkeito \\
        --baseline ../base/target/release/openkeito --rounds 7 --out bench-report

On a processor with fast and slow cores, pin the runs to one fast core with
``--affinity`` (a hexadecimal mask of logical processors: Windows
``start /affinity``, Linux ``taskset``). The report is written to
``<out>/report.md`` and, with every time, to ``<out>/report.json``.
"""

from __future__ import annotations

import argparse
import datetime
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECORD = ROOT / "benchmarks" / "work_counts.json"

# The limits of docs/performance.md, as fractions of the time per step.
OTHER_MODELS = 0.05
REFERENCE_CASES = 0.20

# Counts of the summary's solver section that are not work (as in
# tests/work_counts.rs).
NOT_COUNTED = ("threads", "max_condition_estimate")


def default_exe() -> Path:
    return ROOT / "target" / "release" / ("openkeito.exe" if os.name == "nt" else "openkeito")


def run_once(exe: Path, model: Path, out: Path, threads: int, affinity: str | None) -> dict:
    """One run; returns its summary, or the reason there is none."""
    if out.exists():
        shutil.rmtree(out)
    args = [str(exe), "run", str(model), "--out", str(out), "--threads", str(threads)]
    if affinity:
        if os.name == "nt":
            # The empty title: `start` takes a first argument in quotes (a
            # path with spaces) for the title of a window.
            args = ["cmd", "/c", "start", "", "/b", "/wait", "/affinity", affinity, *args]
        elif shutil.which("taskset"):
            args = ["taskset", affinity, *args]
        else:
            raise SystemExit("--affinity needs Windows or taskset")
    done = subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False)
    path = out / "summary.json"
    summary = json.loads(path.read_text(encoding="utf-8")) if path.exists() else None
    shutil.rmtree(out, ignore_errors=True)
    if summary is None:
        return {"status": "no summary", "message": failure(done)}
    return summary


def failure(done: subprocess.CompletedProcess) -> str:
    """Why a run left no summary: the first error it printed, or its last line."""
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


def per_step(summary: dict) -> float | None:
    """Time per step without the output, or None for a run that did not complete."""
    timing, solver = summary.get("timing", {}), summary.get("solver", {})
    steps = solver.get("steps") or 0
    if summary.get("status") != "completed" or steps == 0:
        return None
    return (timing["run_s"] - timing.get("output_s", 0.0)) / steps


def work(summary: dict) -> dict:
    counts = {k: v for k, v in summary.get("solver", {}).items() if k not in NOT_COUNTED}
    counts["event_count"] = summary.get("event_count")
    return counts


def same_work(a: dict, b: dict) -> bool:
    """Whether two runs did the same work: the counts that both programs
    report are equal (a count that only the newer one has is not a change)."""
    return all(a[k] == b[k] for k in a.keys() & b.keys())


def verdict(change: float, noise: float) -> str:
    """The rule of docs/performance.md on a change of the time per step."""
    if change > REFERENCE_CASES:
        text = "above 20 %"
    elif change > OTHER_MODELS:
        text = "above 5 %"
    elif change < -OTHER_MODELS:
        text = "faster by more than 5 %"
    else:
        text = "within 5 %"
    if abs(change) <= noise and text != "within 5 %":
        text += " (within the noise)"
    return text


def version(exe: Path) -> str:
    done = subprocess.run([str(exe), "--version"], capture_output=True, text=True, check=False)
    return done.stdout.strip() or f"{exe} (no version)"


def us(t: float | None) -> str:
    return "—" if t is None else f"{1e6 * t:.3f}"


def pct(x: float | None) -> str:
    return "—" if x is None else f"{100 * x:+.1f} %"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--openkeito", type=Path, default=default_exe(), help="the program to measure")
    parser.add_argument("--baseline", type=Path, help="an older openkeito to compare with")
    parser.add_argument("--label", help="name of the program in the report (default: its version)")
    parser.add_argument("--baseline-label", help="name of the baseline in the report")
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--threads", type=int, default=1)
    parser.add_argument("--affinity", help="hexadecimal mask of the processors to run on")
    parser.add_argument("--cases", help="names of the cases to run, separated by commas (default: all)")
    parser.add_argument("--out", type=Path, default=Path("bench-report"))
    a = parser.parse_args()
    if a.rounds < 1:
        parser.error("--rounds must be 1 or more")
    a.out.mkdir(parents=True, exist_ok=True)
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    cases = json.loads(RECORD.read_text(encoding="utf-8"))["cases"]
    if a.cases:
        wanted = set(a.cases.split(","))
        unknown = wanted - {c["name"] for c in cases}
        if unknown:
            parser.error(f"no such case: {', '.join(sorted(unknown))}")
        cases = [c for c in cases if c["name"] in wanted]
    programs = {"candidate": a.openkeito}
    if a.baseline:
        programs["baseline"] = a.baseline
    versions = {k: version(exe) for k, exe in programs.items()}
    labels = {"candidate": a.label or versions["candidate"]}
    if a.baseline:
        labels["baseline"] = a.baseline_label or versions["baseline"]

    times: dict[str, dict[str, list[float]]] = {c["name"]: {k: [] for k in programs} for c in cases}
    last: dict[str, dict[str, dict]] = {c["name"]: {} for c in cases}
    scratch = a.out / "runs"
    for r in range(a.rounds):
        order = list(programs) if r % 2 == 0 else list(reversed(programs))
        for c in cases:
            for k in order:
                s = run_once(programs[k], ROOT / c["model"], scratch / f"{c['name']}.{k}", a.threads, a.affinity)
                last[c["name"]][k] = s
                t = per_step(s)
                if t is not None:
                    times[c["name"]][k].append(t)
        print(f"round {r + 1} of {a.rounds} done", file=sys.stderr)
    shutil.rmtree(scratch, ignore_errors=True)

    rows = []
    for c in cases:
        name = c["name"]
        row: dict = {"case": name, "model": c["model"]}
        for k in programs:
            ts = times[name][k]
            s = last[name][k]
            row[k] = {
                "status": s.get("status"),
                "message": s.get("message"),
                "steps": s.get("solver", {}).get("steps"),
                "s_per_step": ts,
                "best_s_per_step": min(ts) if len(ts) == a.rounds else None,
                "noise": (statistics.median(ts) / min(ts) - 1) if len(ts) == a.rounds else None,
            }
        if a.baseline:
            b, n = row["baseline"]["best_s_per_step"], row["candidate"]["best_s_per_step"]
            if b and n:
                row["change"] = n / b - 1
                row["noise"] = max(row["baseline"]["noise"], row["candidate"]["noise"])
                row["verdict"] = verdict(row["change"], row["noise"])
                row["same_work"] = same_work(work(last[name]["baseline"]), work(last[name]["candidate"]))
            else:
                row["change"] = row["noise"] = row["same_work"] = None
                row["verdict"] = "not compared: " + "; ".join(
                    f"{labels[k]} {row[k]['status']} {row[k]['message'] or ''}".strip()
                    for k in programs
                    if row[k]["best_s_per_step"] is None
                )
        rows.append(row)

    meta = {
        "date": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "machine": {
            "platform": platform.platform(),
            "processor": platform.processor() or platform.machine(),
            "logical_processors": os.cpu_count(),
            "runner": os.environ.get("RUNNER_NAME"),
        },
        "programs": {k: {"label": labels[k], "version": versions[k], "path": str(programs[k])} for k in programs},
        "rounds": a.rounds,
        "threads": a.threads,
        "affinity": a.affinity,
        "limits": {"other_models": OTHER_MODELS, "reference_cases": REFERENCE_CASES},
    }
    (a.out / "report.json").write_text(json.dumps({"meta": meta, "cases": rows}, indent=1) + "\n", encoding="utf-8")
    report = markdown(meta, rows, labels, bool(a.baseline))
    (a.out / "report.md").write_text(report, encoding="utf-8")
    print(report)
    failed = [r["case"] for r in rows if r["candidate"]["best_s_per_step"] is None]
    if failed:
        print(f"runs that did not complete with {labels['candidate']}: {', '.join(failed)}", file=sys.stderr)
    return 1 if failed else 0


def markdown(meta: dict, rows: list[dict], labels: dict, compared: bool) -> str:
    m = meta["machine"]
    lines = [
        "# Benchmark report",
        "",
        f"{meta['date']}; {m['platform']}, {m['processor']}, {m['logical_processors']} logical processors"
        + (f", runner {m['runner']}" if m["runner"] else ""),
        f"{meta['rounds']} rounds, {meta['threads']} thread(s), affinity {meta['affinity'] or 'none'}; "
        "time per step without the output (`run_s - output_s`), best of the rounds; noise: the median "
        "above the best.",
        "",
    ]
    for k, p in meta["programs"].items():
        lines.append(f"- {k}: {p['label']} ({p['version']})")
    lines.append("")
    if compared:
        moved = [r for r in rows if r.get("change") is not None]
        counts = {}
        for r in moved:
            key = r["verdict"]
            counts[key] = counts.get(key, 0) + 1
        lines += [
            "The rule of docs/performance.md: a change must not make a reference case slower by more than "
            "20 % per step, nor a model that does not use what it adds by more than 5 %. Times on a shared "
            "machine move by several percent; confirm a change beyond the noise on a quiet machine before "
            "acting on it. A row whose work differs had its counts changed (benchmarks/work_counts.json).",
            "",
            "Cases compared: " + ", ".join(f"{v} {k}" for k, v in sorted(counts.items())) + f" (of {len(rows)}).",
            "",
            f"| Case | {labels['baseline']} (µs/step) | {labels['candidate']} (µs/step) | Change | Noise | Same work | Verdict |",
            "|---|---|---|---|---|---|---|",
        ]
        order = sorted(rows, key=lambda r: -(r.get("change") if r.get("change") is not None else -1e9))
        for r in order:
            lines.append(
                f"| {r['case']} | {us(r['baseline']['best_s_per_step'])} | {us(r['candidate']['best_s_per_step'])} "
                f"| {pct(r.get('change'))} | {pct(r.get('noise'))} | "
                f"{'—' if r.get('same_work') is None else ('yes' if r['same_work'] else 'no')} | {r['verdict']} |"
            )
    else:
        lines += [f"| Case | Steps | {labels['candidate']} (µs/step) | Noise |", "|---|---|---|---|"]
        for r in rows:
            c = r["candidate"]
            lines.append(
                f"| {r['case']} | {c['steps'] or '—'} | {us(c['best_s_per_step'])} | {pct(c['noise'])} |"
                + ("" if c["best_s_per_step"] is not None else f" {c['status']}: {c['message']}")
            )
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    sys.exit(main())
