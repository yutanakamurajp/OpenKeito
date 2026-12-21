"""Lightweight tests for scripts/realtime_eval.py generators, aggregation, and CLI."""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

import openkeito

ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = ROOT / "scripts" / "realtime_eval.py"


def _load_realtime_eval():
    spec = importlib.util.spec_from_file_location("realtime_eval", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules["realtime_eval"] = module
    spec.loader.exec_module(module)
    return module


rt = _load_realtime_eval()


@pytest.mark.parametrize(
    "label,model",
    [
        ("pi_ring_10us", rt.generate_pi_ring(10, 10e-6, 0.02)),
        ("pi_ring_50us", rt.generate_pi_ring(10, 50e-6, 0.05)),
        ("artificial_line_ring", rt.generate_artificial_line_ring(12, 10e-6, 0.02, splits=4)),
        ("bergeron_ring_1us", rt.generate_bergeron_ring(6, 1e-6, 0.005)),
        ("bergeron_ring_50us", rt.generate_bergeron_ring(6, 50e-6, 0.05)),
        ("fd_line_ring_10us", rt.generate_fd_line_ring(3, 10e-6, 0.02)),
        ("fd_line_ring_50us", rt.generate_fd_line_ring(3, 50e-6, 0.05)),
        ("pd_line_ref", rt.generate_pd_line_ref(1, 10e-6, 0.02)),
        ("sync_machine_pi", rt.generate_sync_machine_areas(2, 10e-6, 0.02, line_type="pi_line", partitioning="off")),
        ("sync_machine_bergeron", rt.generate_sync_machine_areas(2, 50e-6, 0.05, line_type="bergeron_line")),
        ("gfl_shared", rt.generate_gfl_system(2, 10e-6, 0.02, divided=False)),
        ("gfl_divided", rt.generate_gfl_system(2, 50e-6, 0.05, divided=True)),
        ("buck_grid", rt.generate_buck(1e-6, 0.002, switching="grid")),
        ("buck_interpolated", rt.generate_buck(10e-6, 0.01, switching="interpolated")),
        ("pwm_1", rt.generate_pwm_inverters(1, 10e-6, 0.005, switching="interpolated")),
        ("pwm_4_50us", rt.generate_pwm_inverters(4, 50e-6, 0.02, switching="grid")),
        ("gfm_vsm_shared", rt.generate_gfm_system(2, 10e-6, 0.02, lc_filter=False, divided=False)),
        ("gfm_lc_shared", rt.generate_gfm_system(2, 10e-6, 0.02, lc_filter=True, divided=False)),
        ("gfm_lc_divided", rt.generate_gfm_system(2, 50e-6, 0.05, lc_filter=True, divided=True)),
    ],
)
def test_all_six_model_family_generators_pass_validator(label: str, model: dict) -> None:
    report = openkeito.validate(model)
    assert report["valid"], f"{label} failed validation: {report.get('errors')}"
    # Verify JSON round-trip succeeds cleanly.
    encoded = json.dumps(model)
    assert '"openkeito-model"' in encoded


def test_event_times_placed_after_warmup() -> None:
    for h_us in rt.TIME_STEPS_US:
        h = h_us * 1e-6
        w = rt.default_warmup_steps(h, 1.0)
        step_t, f_start, f_clear = rt.compute_event_times(h, 1.0, w)
        assert step_t >= max(w * h, 0.05)
        assert f_start > step_t
        assert f_clear > f_start
        assert f_clear < 1.0

    # Short probe duration also keeps events strictly after warm-up and before end.
    for end_s in (0.005, 0.02, 0.10):
        h = 10e-6
        w = rt.default_warmup_steps(h, end_s)
        step_t, f_start, f_clear = rt.compute_event_times(h, end_s, w)
        assert step_t > w * h
        assert f_start > step_t
        assert f_clear > f_start
        assert f_clear < end_s


def test_aggregate_interleaved_rounds_and_markdown_rendering() -> None:
    tp_runs = [
        {
            "unknowns": 48,
            "parts": 4,
            "largest_part_unknowns": 12,
            "columns": 6,
            "time_step_s": 10e-6,
            "steps": 10_000,
            "threads_requested": "4",
            "threads_used": 4,
            "max_chunk_requested": 1,
            "max_chunk_observed": None,
            "output_mode": "none",
            "output_interval_steps": 1,
            "rtf": 0.42,
            "compute_rtf": 0.40,
            "mean_step_ns": 4200.0,
            "compute_mean_step_ns": 4000.0,
        },
        {
            "unknowns": 48,
            "parts": 4,
            "largest_part_unknowns": 12,
            "columns": 6,
            "time_step_s": 10e-6,
            "steps": 10_000,
            "threads_requested": "4",
            "threads_used": 4,
            "max_chunk_requested": 1,
            "max_chunk_observed": None,
            "output_mode": "none",
            "output_interval_steps": 1,
            "rtf": 0.44,
            "compute_rtf": 0.42,
            "mean_step_ns": 4400.0,
            "compute_mean_step_ns": 4200.0,
        },
    ]
    lat_runs = [
        {
            **tp_runs[0],
            "compute_mean_step_ns": 4050.0,
            "max_chunk_observed": 1,
            "timer_calibration_ns": 20,
            "chunk_max_ns": None,
            "chunk_max_ratio_to_lh": None,
            "steady": {
                "compute_ns": {
                    "mean": 4150.0,
                    "median": 3900.0,
                    "p95": 4500.0,
                    "p99": 5000.0,
                    "p99_9": 6200.0,
                    "p99_99": 7100.0,
                    "max": 8500.0,
                }
            },
            "all_steps": {"compute_ns": {"max": 12000.0}},
        },
        {
            **tp_runs[1],
            "compute_mean_step_ns": 4250.0,
            "max_chunk_observed": 1,
            "timer_calibration_ns": 22,
            "chunk_max_ns": None,
            "chunk_max_ratio_to_lh": None,
            "steady": {
                "compute_ns": {
                    "mean": 4250.0,
                    "median": 4000.0,
                    "p95": 4600.0,
                    "p99": 5200.0,
                    "p99_9": 6400.0,
                    "p99_99": 7500.0,
                    "max": 8900.0,
                }
            },
            "all_steps": {"compute_ns": {"max": 12400.0}},
        },
    ]
    summary = rt.aggregate_interleaved_rounds(tp_runs, lat_runs, use_total_ns=False)
    assert summary["throughput_compute_rtf"] == pytest.approx(0.41)
    assert summary["throughput_mean_step_ns"] == pytest.approx(4100.0)
    assert summary["mean_ns"] == pytest.approx(4200.0)
    assert summary["observer_overhead_ns"] == pytest.approx(50.0)
    assert summary["p99_9_ns"] == pytest.approx(6300.0)
    assert summary["steady_max_ns"] == pytest.approx(8700.0)
    assert summary["all_max_ns"] == pytest.approx(12200.0)
    assert summary["max_chunk_observed"] == 1

    md = rt.render_markdown_tables(
        {
            "environment": {
                "timestamp_utc": "2026-12-21T00:00:00+00:00",
                "platform": "test-os",
                "machine": "x86_64",
                "logical_processors": 8,
                "openkeito_version": "openkeito 0.39.0",
            },
            "mode": "smoke",
            "latency_cases": [{"label": "case_a", "family": "pi_ring", "summary": summary}],
            "output_comparison": [],
            "scale_limits": [],
        }
    )
    assert "| case_a | pi_ring | 48 | 10 |" in md
    assert "6.30" in md


def test_parse_affinity_and_cli_args() -> None:
    assert rt.parse_affinity_mask(None) is None
    assert rt.parse_affinity_mask("0x400") == 0x400
    assert rt.parse_affinity_mask("C03C03") == 0xC03C03
    assert rt.parse_affinity_mask("16") == 16
    with pytest.raises(ValueError):
        rt.parse_affinity_mask("0")

    parser = rt.build_arg_parser()
    parsed = parser.parse_args(
        ["--smoke", "--threads-mt", "4", "--affinity-1t", "0x400", "--rounds", "2"]
    )
    assert parsed.smoke is True
    assert parsed.threads_mt == 4
    assert parsed.affinity_1t == "0x400"
    assert parsed.rounds == 2


def test_check_run_health_rejects_w223_and_failed_status() -> None:
    rt.check_run_health({"valid": True, "status": "completed", "warnings": []}, "ok")
    with pytest.raises(RuntimeError, match="W223"):
        rt.check_run_health(
            {
                "valid": True,
                "status": "completed",
                "warnings": [{"code": "W223", "path": "V(b0.a)", "message": "growing"}],
            },
            "diverged",
        )
    with pytest.raises(RuntimeError, match="failed"):
        rt.check_run_health({"valid": True, "status": "failed", "error": "singular"}, "fail")


def test_optional_ieee9_benchmark_validates_when_pandapower_present() -> None:
    if not rt.pandapower_available():
        pytest.skip("pandapower not installed")
    model = rt.generate_ieee_benchmark("ieee9", 10e-6, 0.01)
    assert model is not None
    report = openkeito.validate(model)
    assert report["valid"], f"ieee9 failed validation: {report.get('errors')}"


def _stub_bench_doc(scale: int, h: float, *, rtf: float, p99_9_ns: float, max_ns: float) -> dict:
    return {
        "valid": True,
        "status": "completed",
        "unknowns": 5 * scale,
        "parts": 1,
        "largest_part_unknowns": 5 * scale,
        "columns": 6,
        "time_step_s": h,
        "steps": 1000,
        "threads_requested": "1",
        "threads_used": 1,
        "max_chunk_requested": None,
        "max_chunk_observed": 1,
        "output_mode": "none",
        "output_interval_steps": 1,
        "timer_calibration_ns": 20,
        "rtf": rtf,
        "compute_rtf": rtf,
        "mean_step_ns": rtf * h * 1e9,
        "compute_mean_step_ns": rtf * h * 1e9,
        "chunk_max_ns": None,
        "chunk_max_ratio_to_lh": None,
        "steady": {
            "compute_ns": {
                "mean": rtf * h * 1e9,
                "median": rtf * h * 1e9,
                "p95": p99_9_ns * 0.9,
                "p99": p99_9_ns * 0.95,
                "p99_9": p99_9_ns,
                "p99_99": max_ns,
                "max": max_ns,
            }
        },
        "all_steps": {"compute_ns": {"max": max_ns}},
        "warnings": [],
    }


def test_binary_search_scale_and_run_full_matrix_create_nested_work_dir(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def fake_validate(_bench_exe: Path, model_path: Path) -> dict:
        assert model_path.is_file()
        return {"valid": True, "warnings": []}

    def fake_run_once(
        _bench_exe: Path,
        model_path: Path,
        *,
        threads: str | int,
        max_chunk: int | None = None,
        mode: str = "latency",
        output_mode: str = "none",
        out_dir: Path | None = None,
        output_interval_steps: int | None = None,
        warmup_steps: int | None = None,
        affinity_mask: int | None = None,
        timeout_s: float | None = None,
    ) -> dict:
        assert model_path.is_file()
        # Extract scale from filename probe_<N>.json or confirm_<N>.json.
        scale = int(model_path.stem.split("_")[-1])
        h = 50e-6
        rtf = scale / 25.0
        return _stub_bench_doc(scale, h, rtf=rtf, p99_9_ns=rtf * h * 1e9, max_ns=rtf * h * 1e9)

    monkeypatch.setattr(rt, "validate_model_json", fake_validate)
    monkeypatch.setattr(rt, "run_bench_once", fake_run_once)

    # 1) Direct call to binary_search_scale with a non-existent nested work_dir.
    nested_dir = tmp_path / "does" / "not" / "exist" / "yet"
    res = rt.binary_search_scale(
        tmp_path / "fake_bench",
        nested_dir,
        lambda n, hh, end: rt.generate_pi_ring(n, hh, end),
        h=50e-6,
        threads=1,
        max_chunk=None,
        affinity_mask=None,
        min_scale=10,
        step_granularity=5,
        metric="rtf",
        sim_time_s=0.05,
        rounds=1,
    )
    assert nested_dir.is_dir()
    assert res["status"] == "confirmed"
    assert res["confirmed_passed"] is True
    assert res["confirmed"] is not None
    assert res["limit_scale"] == 25

    # 2) run_full_matrix with skip_search=False and an uncreated nested work_dir.
    matrix_dir = tmp_path / "matrix" / "nested" / "work"
    report = rt.run_full_matrix(
        tmp_path / "fake_bench",
        matrix_dir,
        families=("pi_ring",),
        time_steps_us=(50,),
        sim_time_s=0.05,
        rounds=1,
        affinity_1t=None,
        affinity_mt=None,
        threads_mt=2,
        skip_search=False,
        skip_output_cmp=True,
    )
    assert matrix_dir.is_dir()
    assert len(report["scale_limits"]) >= 1
    assert all(entry["status"] == "confirmed" for entry in report["scale_limits"])


@pytest.mark.parametrize(
    "case_name,min_scale,probe_pass_limit",
    [
        ("fails_at_min_scale_boundary", 10, 10),
        ("exhausts_all_three_stage2_attempts", 10, 40),
    ],
)
def test_binary_search_scale_does_not_mark_failing_stage2_as_confirmed(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    case_name: str,
    min_scale: int,
    probe_pass_limit: int,
) -> None:
    def fake_validate(_bench_exe: Path, _model_path: Path) -> dict:
        return {"valid": True, "warnings": []}

    def fake_run_once(
        _bench_exe: Path,
        model_path: Path,
        *,
        threads: str | int,
        max_chunk: int | None = None,
        mode: str = "latency",
        output_mode: str = "none",
        out_dir: Path | None = None,
        output_interval_steps: int | None = None,
        warmup_steps: int | None = None,
        affinity_mask: int | None = None,
        timeout_s: float | None = None,
    ) -> dict:
        scale = int(model_path.stem.split("_")[-1])
        h = 50e-6
        if model_path.stem.startswith("probe_"):
            # Stage 1 passes up to probe_pass_limit.
            rtf = 0.8 if scale <= probe_pass_limit else 1.5
        else:
            # Stage 2 full duration always fails (e.g. RTF = 1.25 > 1.0).
            rtf = 1.25
        return _stub_bench_doc(scale, h, rtf=rtf, p99_9_ns=rtf * h * 1e9, max_ns=rtf * h * 1e9)

    monkeypatch.setattr(rt, "validate_model_json", fake_validate)
    monkeypatch.setattr(rt, "run_bench_once", fake_run_once)

    res = rt.binary_search_scale(
        tmp_path / "fake_bench",
        tmp_path / case_name,
        lambda n, hh, end: rt.generate_pi_ring(n, hh, end),
        h=50e-6,
        threads=1,
        max_chunk=None,
        affinity_mask=None,
        min_scale=min_scale,
        step_granularity=5,
        metric="rtf",
        sim_time_s=0.05,
        rounds=1,
    )
    assert res["status"] == "unconfirmed"
    assert res["confirmed_passed"] is False
    assert res["confirmed"] is None
    assert res["limit_scale"] is None
    assert res["limit_unknowns"] is None
    assert res["provisional_scale"] == probe_pass_limit
    assert res["last_attempt"] is not None
    assert "did not pass" in res["note"]

    md = rt.render_markdown_tables(
        {
            "environment": {
                "timestamp_utc": "2026-12-21T00:00:00+00:00",
                "platform": "test-os",
                "machine": "x86_64",
                "logical_processors": 8,
                "openkeito_version": "openkeito 0.39.0",
            },
            "mode": "full",
            "latency_cases": [],
            "output_comparison": [],
            "scale_limits": [
                {"family": "pi_ring", "config": "1T", "time_step_us": 50, **res}
            ],
        }
    )
    assert f"unconfirmed (provisional {probe_pass_limit})" in md
    assert "| — | — |" in md
