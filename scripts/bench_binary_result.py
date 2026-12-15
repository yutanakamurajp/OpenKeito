#!/usr/bin/env python3
"""Text against binary result files on a run of a million rows (docs/performance.md,
"Binary result files").

The model is examples/buck.json with end_time_s = 1.0 s at h = 1 us and an
output at every step: 1 000 001 rows. The two formats are run in turn, as
many rounds as asked (the first of each is as good as the others: the files
are made again every time), and the files are read back in Python.

    python scripts/bench_binary_result.py --exe target/release/openkeito \\
        --rounds 7 --read-rounds 5 --cpu 2 --out bench-binary.json

``--cpu`` pins this process, and with it the command that it starts, to one
logical processor (Linux and Windows). ``--exe`` is the command, with or without
``.exe`` (default: target/release/openkeito, as built here). The reading times are of files in the page cache
(a cold read is a matter of the disk). Prints a table and writes the numbers
as JSON.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "python"))


def median_best(values: list[float]) -> dict[str, float]:
    return {"best": min(values), "median": statistics.median(values), "worst": max(values),
            "noise": statistics.median(values) / min(values) - 1.0}


def find_exe(name: str | None) -> str:
    """The absolute path of the command: `name`, or target/release/openkeito of this checkout;
    the suffix `.exe` is tried too (Windows)."""
    candidates = [Path(name)] if name else [ROOT / "target" / "release" / "openkeito"]
    for path in candidates:
        for found in (path, path.with_name(path.name + ".exe")):
            if found.is_file():
                return str(found.resolve())
    on_path = shutil.which(name) if name else None
    if on_path:
        return str(Path(on_path).resolve())
    raise SystemExit(f"the command is not there: {candidates[0]} (build it with cargo build --release, or give --exe)")


def pin(cpu: int) -> None:
    """Restricts this process, and the processes that it starts, to the logical processor `cpu`."""
    if hasattr(os, "sched_setaffinity"):
        os.sched_setaffinity(0, {cpu})
    elif os.name == "nt":
        import ctypes

        kernel32 = ctypes.windll.kernel32  # type: ignore[attr-defined]
        kernel32.GetCurrentProcess.restype = ctypes.c_void_p
        kernel32.SetProcessAffinityMask.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
        if not kernel32.SetProcessAffinityMask(kernel32.GetCurrentProcess(), 1 << cpu):
            raise SystemExit(f"cannot pin the process to the logical processor {cpu}")
    else:
        raise SystemExit("--cpu is not supported on this system")


def run_cli(exe: str, model: Path, out: Path, result_format: str) -> dict:
    command = [exe, "run", str(model), "--out", str(out), "--result-format", result_format]
    started = time.perf_counter()
    done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", check=False)
    wall = time.perf_counter() - started
    summary = json.loads(done.stdout)
    if done.returncode != 0 or summary["status"] != "completed":
        raise SystemExit(f"the run failed: {summary.get('errors')}")
    file = out / ("result.okbin" if result_format == "binary" else "result.csv")
    return {"wall_s": wall, "output_s": summary["timing"]["output_s"], "run_s": summary["timing"]["run_s"],
            "rows": summary["result"]["rows"], "bytes": file.stat().st_size}


def timed(f, rounds: int) -> dict:
    times = []
    for _ in range(rounds):
        started = time.perf_counter()
        f()
        times.append(time.perf_counter() - started)
    return median_best(times)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", default=None,
                        help="the openkeito command (default: target/release/openkeito of this checkout)")
    parser.add_argument("--rounds", type=int, default=7, help="runs of each format, in turn (default 7)")
    parser.add_argument("--read-rounds", type=int, default=5, help="readings of each kind (default 5)")
    parser.add_argument("--csv-read-rounds", type=int, default=3, help="readings of the CSV with the "
                        "standard library, which takes seconds (default 3)")
    parser.add_argument("--cpu", type=int, default=None, help="pin to this logical processor")
    parser.add_argument("--end-time-s", type=float, default=1.0)
    parser.add_argument("--work-dir", default=None, help="where the files go (default: a temporary folder)")
    parser.add_argument("--out", default=None, help="write the numbers as JSON here")
    args = parser.parse_args()

    if args.cpu is not None:
        pin(args.cpu)
    exe = find_exe(args.exe)
    import numpy as np

    import openkeito
    from openkeito import metrics

    version = subprocess.run([exe, "--version"], capture_output=True, text=True, encoding="utf-8",
                             check=True).stdout.strip()
    work = Path(args.work_dir) if args.work_dir else Path(tempfile.mkdtemp(prefix="openkeito-bench-"))
    work.mkdir(parents=True, exist_ok=True)
    model = json.loads((ROOT / "examples" / "buck.json").read_text(encoding="utf-8"))
    model["simulation"]["end_time_s"] = args.end_time_s
    model_file = work / "buck.json"
    model_file.write_text(json.dumps(model), encoding="utf-8")

    runs: dict[str, list[dict]] = {"csv": [], "binary": []}
    try:
        for n in range(args.rounds):
            for fmt in ("csv", "binary"):
                out = work / f"{fmt}-{n}"
                runs[fmt].append(run_cli(exe, model_file, out, fmt))
                if n < args.rounds - 1:
                    shutil.rmtree(out)
        csv_dir = work / f"csv-{args.rounds - 1}"
        bin_dir = work / f"binary-{args.rounds - 1}"
        rows = runs["csv"][0]["rows"]
        columns = len(openkeito.load_result(bin_dir, mmap=True).columns) + 1

        report: dict = {"version": version, "model": "examples/buck.json", "rows": rows, "columns": columns,
                        "rounds": args.rounds, "cpu": args.cpu, "numpy": np.__version__}
        for fmt in ("csv", "binary"):
            report[fmt] = {
                "bytes": runs[fmt][0]["bytes"],
                "wall_s": median_best([r["wall_s"] for r in runs[fmt]]),
                "output_s": median_best([r["output_s"] for r in runs[fmt]]),
                "run_s": median_best([r["run_s"] for r in runs[fmt]]),
            }

        def mapped() -> None:
            with openkeito.load_result(bin_dir, mmap=True) as r:
                r["V(out)"].sum()  # touch one column

        def mapped_open_only() -> None:
            with openkeito.load_result(bin_dir, mmap=True):
                pass

        def to_pandas(copy: bool, mmap: bool = False):
            def f() -> None:
                with openkeito.load_result(bin_dir, mmap=mmap) as r:
                    r.to_pandas(copy=copy)
            return f

        reads = {
            "csv: metrics.read_result": timed(lambda: metrics.read_result(csv_dir), args.csv_read_rounds),
            "binary: metrics.read_result": timed(lambda: metrics.read_result(bin_dir), args.read_rounds),
            "binary: load_result(mmap=False)": timed(lambda: openkeito.load_result(bin_dir), args.read_rounds),
            "binary: load_result(mmap=True), open only": timed(mapped_open_only, args.read_rounds),
            "binary: load_result(mmap=True) + sum of a column": timed(mapped, args.read_rounds),
            "binary: load_result(mmap=False).to_pandas(copy=False)": timed(to_pandas(False), args.read_rounds),
            "binary: load_result(mmap=True).to_pandas(copy=False)": timed(to_pandas(False, True), args.read_rounds),
            "binary: load_result(mmap=False).to_pandas()": timed(to_pandas(True), args.read_rounds),
        }
        try:
            import pandas as pd

            reads["csv: pandas.read_csv"] = timed(lambda: pd.read_csv(csv_dir / "result.csv"), args.read_rounds)
        except ImportError:
            pass
        report["reads"] = reads

        # The same numbers, bit for bit.
        a = openkeito.load_result(csv_dir)
        b = openkeito.load_result(bin_dir)
        report["identical_bits"] = all(
            np.asarray(a[c]).tobytes() == np.asarray(b[c]).tobytes() for c in a.columns
        ) and np.asarray(a.time).tobytes() == np.asarray(b.time).tobytes()
    finally:
        if not args.work_dir:
            shutil.rmtree(work, ignore_errors=True)

    print(f"{report['version']}  {rows} rows x {columns} values (warm cache; best / median of rounds)")
    print(f"{'':44}{'csv':>14}{'binary':>14}")
    print(f"{'file size (bytes)':44}{report['csv']['bytes']:>14,}{report['binary']['bytes']:>14,}")
    for key, label in (("output_s", "timing.output_s (s)"), ("run_s", "timing.run_s (s)"),
                       ("wall_s", "CLI end to end (s)")):
        c, bi = report["csv"][key], report["binary"][key]
        print(f"{label:44}{c['best']:>8.3f}/{c['median']:<5.3f}{bi['best']:>8.3f}/{bi['median']:<5.3f}")
    print()
    for label, t in reads.items():
        print(f"{label:60}{t['best'] * 1000:>10.1f} ms best {t['median'] * 1000:>10.1f} ms median")
    print(f"\nthe two files hold the same bits: {report['identical_bits']}")
    if args.out:
        Path(args.out).write_text(json.dumps(report, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
