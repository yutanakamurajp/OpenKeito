"""The resource budget of the MCP server (``openkeito.mcp_server.Budget``):
what is over a limit is refused before anything is written."""

from __future__ import annotations

import asyncio
import copy
import json
import shutil
from pathlib import Path
from types import SimpleNamespace

import pytest

pytest.importorskip("mcp")

from mcp.client import Client  # noqa: E402

import openkeito  # noqa: E402
from openkeito import mcp_server  # noqa: E402
from openkeito.mcp_server import Budget, server  # noqa: E402

EXAMPLES = Path(__file__).resolve().parents[2] / "examples"
MiB = 1024 * 1024


def call(name: str, arguments: dict, budget: Budget | None = None) -> tuple[bool, object]:
    """(is_error, the tool's JSON document or error text)."""

    async def go():
        async with Client(server(budget=budget)) as c:
            return await c.call_tool(name, arguments)

    r = asyncio.run(go())
    text = r.content[0].text
    return r.is_error, (text if r.is_error else json.loads(text))


def example(name: str = "rlc", **simulation) -> dict:
    model = json.loads((EXAMPLES / f"{name}.json").read_text(encoding="utf-8"))
    model["simulation"].update(simulation)
    if "output_interval_steps" in simulation:
        model["version"] = "0.20"  # the field is newer than the format of rlc.json
    return model


def refused(name: str, arguments: dict, limit: str, budget: Budget | None = None) -> str:
    """The message of a call that is over ``limit``, which names the limit, the
    value of the limit and how to raise it."""
    error, text = call(name, arguments, budget)
    assert error, text
    assert f"over the budget of this server ({limit})" in text, text
    assert "and the limit is" in text
    assert "--" + limit.replace("_", "-") in text and "OPENKEITO_MCP_" + limit.upper() in text
    return text


def snapshot(folder: Path) -> dict:
    return {p.relative_to(folder).as_posix(): (p.read_bytes() if p.is_file() else None)
            for p in folder.rglob("*")}


def test_the_default_budget():
    assert Budget() == Budget(
        max_model_bytes=10 * MiB, max_components=5_000, max_steps=10_000_000, max_output_rows=1_000_000,
        max_output_bytes=512 * MiB, max_cases=100, max_estimated_wall_s=120.0)
    assert set(vars(Budget.unbounded()).values()) == {None}
    for wrong in (0, -1, 1.5, float("nan"), float("inf"), "10", True):
        with pytest.raises(ValueError, match="max_steps"):
            Budget(max_steps=wrong)
    for wrong in (0, -1.0, float("nan"), float("inf"), "1"):
        with pytest.raises(ValueError, match="max_estimated_wall_s"):
            Budget(max_estimated_wall_s=wrong)


def test_a_very_small_time_step_is_refused(tmp_path):
    model = example(time_step_s=1e-12)
    text = refused("run_model", {"model": model, "out": "tiny"}, "max_steps")
    assert "10000000000" in text and "10000000." in text and "time_step_s" in text and "end_time_s" in text
    (tmp_path / "tiny.json").write_text(json.dumps(model), encoding="utf-8")
    refused("run_model", {"path": "tiny.json", "out": "tiny", "force": True}, "max_steps")
    # A byte order mark, which the loader skips, does not hide the model from the check.
    (tmp_path / "bom.json").write_text(json.dumps(model), encoding="utf-8-sig")
    refused("run_model", {"path": "bom.json", "out": "tiny"}, "max_steps")
    # A quotient that overflows is still counted as too many steps.
    refused("run_model", {"model": example(time_step_s=1e-320, end_time_s=1e300), "out": "tiny"}, "max_steps")
    assert not (tmp_path / "tiny").exists()
    # Validation does not step through time, and says what the model's own limits are.
    error, report = call("validate_model", {"model": model})
    assert not error and report["steps"] == 10**10


@pytest.mark.parametrize("h, end", [(1e-6, 0.01), (2.5e-6, 60.0), (3e-6, 1e-5), (1e-5, 1e-5), (0.1, 0.7)])
def test_the_steps_are_counted_as_the_model_counts_them(h, end):
    model = example(time_step_s=h, end_time_s=end, output_interval_steps=3)
    steps = openkeito.validate(model)["steps"]
    assert mcp_server._run_size(model) == (steps, steps // 3 + 1)


def test_a_large_model_is_refused_before_it_is_read(tmp_path):
    # Not UTF-8: reading it would give another message.
    (tmp_path / "huge.json").write_bytes(b"\xff" * (10 * MiB + 1))
    for tool, more in (("validate_model", {}), ("get_topology", {}), ("run_model", {"out": "out"}),
                       ("scan_frequency", {"out": "out"})):
        text = refused(tool, {"path": "huge.json", **more}, "max_model_bytes")
        assert str(10 * MiB + 1) in text
        model = example()
        model["description"] = "x" * 2000
        refused(tool, {"model": model, **more}, "max_model_bytes", Budget(max_model_bytes=1000))
    # The size is that of UTF-8, not of characters or of \u escapes.
    model = example()
    model["description"] = "あ" * 1000
    size = len(json.dumps(model, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    refused("validate_model", {"model": model}, "max_model_bytes", Budget(max_model_bytes=size - 1))
    assert call("validate_model", {"model": model}, Budget(max_model_bytes=size))[0] is False
    assert not (tmp_path / "out").exists()


def test_many_components_are_refused(tmp_path):
    model = example()
    model["components"] += [{"type": "resistor", "name": f"r{k}", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}
                            for k in range(5_000)]
    for tool, more in (("validate_model", {}), ("get_topology", {}), ("run_model", {"out": "out"}),
                       ("scan_frequency", {"out": "out"})):
        text = refused(tool, {"model": model, **more}, "max_components")
        assert "5004" in text and "5000" in text
    # Control blocks count with the components.
    model = example("buck")
    count = len(model["components"]) + len(model["controls"])
    refused("validate_model", {"model": model}, "max_components", Budget(max_components=count - 1))
    assert call("validate_model", {"model": model}, Budget(max_components=count))[0] is False
    assert not (tmp_path / "out").exists()


def test_a_converted_network_with_many_components_is_not_written(tmp_path):
    pytest.importorskip("pandapower")
    (tmp_path / "model.json").write_text("old", encoding="utf-8")
    arguments = {"source": "pandapower", "network": "case9", "model_path": "model.json", "force": True}
    refused("convert_network", arguments, "max_components", Budget(max_components=5))
    assert (tmp_path / "model.json").read_text(encoding="utf-8") == "old"
    assert not (tmp_path / "model.mapping.json").exists()


@pytest.mark.parametrize("limit, budget", [
    ("max_output_rows", Budget(max_output_rows=1000)),
    ("max_output_bytes", Budget(max_output_bytes=40_000)),
])
def test_many_rows_and_bytes_are_refused_until_fewer_are_recorded(tmp_path, limit, budget):
    text = refused("run_model", {"model": example(), "out": "out"}, limit, budget)
    assert "output_interval_steps" in text and not (tmp_path / "out").exists()
    error, run = call("run_model", {"model": example(output_interval_steps=100), "out": "out"}, budget)
    assert not error and run["status"] == "completed"


def test_the_estimate_of_the_bytes_is_not_below_the_file(tmp_path):
    for name in ("rlc", "three_phase_fault", "buck"):
        model = example(name)
        error, run = call("run_model", {"model": model, "out": name})
        assert not error and run["status"] == "completed"
        size = (tmp_path / name / "result.csv").stat().st_size
        assert size <= mcp_server._result_bytes(model, mcp_server._run_size(model)[1])
    # All node voltages and branch currents when the model lists no outputs.
    model = example()
    del model["outputs"]
    assert mcp_server._result_bytes(model, 100) > mcp_server._result_bytes(example(), 100)


def test_a_large_frequency_scan_is_refused(tmp_path):
    model = example("three_phase_fault")
    points = model["frequency_scan"]["points"]
    text = refused("scan_frequency", {"model": model, "out": "scan"}, "max_output_rows",
                   Budget(max_output_rows=points - 1))
    assert "frequency_scan.points" in text
    refused("scan_frequency", {"model": model, "out": "scan"}, "max_output_bytes", Budget(max_output_bytes=1000))
    assert not (tmp_path / "scan").exists()
    error, scan = call("scan_frequency", {"model": model, "out": "scan"})
    assert not error and scan["status"] == "completed"
    size = (tmp_path / "scan" / "scan.csv").stat().st_size
    refused("scan_frequency", {"model": model, "out": "again"}, "max_output_bytes",
            Budget(max_output_bytes=size - 1))


def test_the_wall_time_of_a_large_run_is_estimated(tmp_path, monkeypatch):
    budget = Budget(max_estimated_wall_s=1e-9)
    # A small run is not worth a short run of its own.
    error, run = call("run_model", {"model": example(), "out": "small"}, budget)
    assert not error and run["status"] == "completed"
    monkeypatch.setattr(mcp_server, "CALIBRATION_WORK", 1)
    text = refused("run_model", {"model": example(), "out": "out"}, "max_estimated_wall_s", budget)
    assert "time_step_s" in text and not (tmp_path / "out").exists()
    error, run = call("run_model", {"model": example(), "out": "out"})
    assert not error and run["status"] == "completed"


def test_an_invalid_model_keeps_its_diagnostics(monkeypatch):
    monkeypatch.setattr(mcp_server, "CALIBRATION_WORK", 1)
    model = example()
    model["components"][1]["resistance_ohm"] = -1.0
    error, run = call("run_model", {"model": model, "out": "bad"})
    assert not error and run["errors"][0]["code"] == "E130"


def over_budget_calls():
    yield "run_model", {"model": example(time_step_s=1e-12), "out": "kept", "force": True}, None
    yield "run_model", {"model": example(), "out": "kept", "force": True}, Budget(max_output_rows=10)
    yield "run_model", {"model": example(), "out": "kept", "force": True}, Budget(max_output_bytes=1000)
    yield "scan_frequency", {"model": example("three_phase_fault"), "out": "kept", "force": True}, \
        Budget(max_output_rows=10)


def test_nothing_is_changed_by_a_refused_call(tmp_path):
    error, run = call("run_model", {"model": example(), "out": "kept"})
    assert not error and run["status"] == "completed"
    (tmp_path / "kept" / "notes.txt").write_text("mine", encoding="utf-8")
    before = snapshot(tmp_path)
    for tool, arguments, budget in over_budget_calls():
        error, text = call(tool, arguments, budget)
        assert error and "over the budget" in text
        assert snapshot(tmp_path) == before


@pytest.fixture
def plan(tmp_path):
    """A schedule of case9 with three times, saved under the root."""
    pytest.importorskip("pandapower")
    import pandapower.networks as pn
    from test_transition import opf_plan

    schedule = opf_plan(pn.case9())
    schedule.save(tmp_path / "plan.json")
    return schedule


def slices(**more) -> dict:
    return {"source": "pandapower", "network": "case9", "schedule_path": "plan.json", "out": "slices",
            "options": {"end_time_s": 0.01}, **more}


def moves(**more) -> dict:
    return {"source": "pandapower", "network": "case9", "schedule_path": "plan.json", "out": "moves",
            "options": {"start_time_s": 0.05, "ramp_time_s": 0.05, "settle_time_s": 0.1}, **more}


def test_large_batches_are_refused(tmp_path, plan):
    disturbances = [{"name": f"d{k}", "components": [], "outputs": []} for k in range(40)]
    text = refused("run_time_slices", slices(disturbances=disturbances), "max_cases")
    assert "120" in text and "disturbances" in text
    refused("run_time_slices", slices(), "max_cases", Budget(max_cases=2))
    refused("run_time_slices", slices(times=plan.times[:1], disturbances=disturbances[:3]), "max_cases",
            Budget(max_cases=2))
    refused("run_transitions", moves(), "max_cases", Budget(max_cases=1))
    refused("run_transitions", moves(chain=True), "max_cases", Budget(max_cases=1))
    refused("run_transitions", moves(estimate_only=True), "max_cases", Budget(max_cases=1))
    refused("make_schedule", {"network": "case9", "inputs_path": "plan.json", "schedule_path": "made.json"},
            "max_cases", Budget(max_cases=2))
    assert not any((tmp_path / name).exists() for name in ("slices", "moves", "made.json"))


def test_the_cases_of_a_batch_count_together(tmp_path, plan):
    # 200 steps and 201 rows a case.
    for limit, budget in (("max_steps", Budget(max_steps=500)),
                          ("max_output_rows", Budget(max_output_rows=500)),
                          ("max_output_bytes", Budget(max_output_bytes=200_000)),
                          ("max_components", Budget(max_components=5))):
        refused("run_time_slices", slices(), limit, budget)
    assert not (tmp_path / "slices").exists()
    error, run = call("run_time_slices", slices(), Budget(max_steps=600, max_output_rows=603))
    assert not error and run["status"] == "completed"
    # An existing batch stays as it is, also with force.
    before = snapshot(tmp_path)
    refused("run_time_slices", slices(force=True), "max_steps", Budget(max_steps=500))
    refused("run_transitions", moves(out="slices", force=True), "max_steps", Budget(max_steps=500))
    assert snapshot(tmp_path) == before


def test_the_wall_time_of_time_slices_is_estimated(tmp_path, plan, monkeypatch):
    monkeypatch.setattr(mcp_server, "CALIBRATION_WORK", 1)
    refused("run_time_slices", slices(), "max_estimated_wall_s", Budget(max_estimated_wall_s=1e-9))
    assert not (tmp_path / "slices").exists()


def test_max_wall_s_does_not_raise_the_limit_of_the_server(tmp_path, plan):
    tight = Budget(max_estimated_wall_s=1e-9)
    for more in ({}, {"max_wall_s": 1e9}, {"max_wall_s": float("inf")}):
        refused("run_transitions", moves(**more), "max_estimated_wall_s", tight)
    assert "does not raise" in refused("run_transitions", moves(max_wall_s=1e9), "max_estimated_wall_s", tight)
    # The smaller one holds in the other direction too.
    error, text = call("run_transitions", moves(max_wall_s=1e-9))
    assert error and "max_wall_s=1e-09" in text and "settle_time_s" in text
    # NaN compares as neither above nor below any limit.
    for wrong in ("nan", 0, -1):
        error, text = call("run_transitions", moves(max_wall_s=wrong), tight)
        assert error and "max_wall_s must be > 0" in text
    assert not (tmp_path / "moves").exists()

    error, estimate = call("run_transitions", moves(estimate_only=True, max_wall_s=1e9), tight)
    assert not error and estimate["estimated_wall_s"] > 0
    verdict = estimate["budget"]
    assert verdict["within_budget"] is False and verdict["effective_max_wall_s"] == 1e-9
    assert "max_estimated_wall_s" in verdict["exceeded"][0]
    assert verdict["limits"]["max_estimated_wall_s"] == 1e-9
    error, estimate = call("run_transitions", moves(estimate_only=True), Budget(max_steps=10, max_output_rows=10))
    assert not error and estimate["budget"]["within_budget"] is False
    assert [m.split("(")[1].split(")")[0] for m in estimate["budget"]["exceeded"]] == ["max_steps", "max_output_rows"]
    error, estimate = call("run_transitions", moves(estimate_only=True))
    assert not error and estimate["budget"]["within_budget"] is True and estimate["budget"]["exceeded"] == []
    assert estimate["budget"]["effective_max_wall_s"] == 120.0
    assert not (tmp_path / "moves").exists()
    error, run = call("run_transitions", moves())
    assert not error and run["status"] == "completed"


class Stub:
    def run(self, transport):
        assert transport == "stdio"


@pytest.fixture
def started(monkeypatch):
    """The budgets with which ``main`` starts the server, without running it."""
    budgets = []

    def stub(root=None, allow_any_path=False, budget=None):
        budgets.append(budget)
        return Stub()

    monkeypatch.setattr(mcp_server, "server", stub)
    return budgets


def test_the_command_line_and_the_environment(started, monkeypatch, capsys):
    mcp_server.main([])
    assert started[-1] == Budget()
    monkeypatch.setenv("OPENKEITO_MCP_MAX_STEPS", "5")
    monkeypatch.setenv("OPENKEITO_MCP_MAX_CASES", "7")
    mcp_server.main(["--max-steps", "9", "--max-estimated-wall-s", "2.5"])
    assert started[-1] == Budget(max_steps=9, max_cases=7, max_estimated_wall_s=2.5)
    mcp_server.main(["--max-model-bytes", "1", "--max-components", "2", "--max-output-rows", "3",
                     "--max-output-bytes", "4"])
    assert started[-1] == Budget(max_model_bytes=1, max_components=2, max_steps=5, max_output_rows=3,
                                 max_output_bytes=4, max_cases=7)
    assert capsys.readouterr().err == ""


def test_no_budget_is_a_flag_of_the_command_line_alone(started, monkeypatch, capsys):
    for variable in ("OPENKEITO_MCP_NO_BUDGET", "OPENKEITO_MCP_MAX_NO_BUDGET"):
        monkeypatch.setenv(variable, "1")
    mcp_server.main([])
    assert started[-1] == Budget()
    capsys.readouterr()
    monkeypatch.setenv("OPENKEITO_MCP_MAX_STEPS", "5")
    mcp_server.main(["--no-budget"])
    assert started[-1] == Budget.unbounded()
    err = capsys.readouterr().err
    assert err.count("\n") == 1 and "warning" in err and "--no-budget" in err


@pytest.mark.parametrize("option, value", [
    ("--max-steps", "0"), ("--max-steps", "-1"), ("--max-steps", "many"), ("--max-steps", "1.5"),
    ("--max-steps", "nan"), ("--max-estimated-wall-s", "nan"), ("--max-estimated-wall-s", "inf"),
    ("--max-estimated-wall-s", "0"), ("--max-cases", ""),
])
def test_wrong_limits_stop_the_server(started, monkeypatch, capsys, option, value):
    with pytest.raises(SystemExit) as stopped:
        mcp_server.main([option, value])
    assert stopped.value.code == 2 and option in capsys.readouterr().err
    variable = "OPENKEITO_MCP_" + option[2:].replace("-", "_").upper()
    if value:  # an empty variable is one that is not set
        monkeypatch.setenv(variable, value)
        with pytest.raises(SystemExit) as stopped:
            mcp_server.main([])
        assert stopped.value.code == 2 and variable in capsys.readouterr().err
    assert started == []


def test_no_budget_excludes_single_limits(started, capsys):
    with pytest.raises(SystemExit):
        mcp_server.main(["--no-budget", "--max-steps", "5"])
    assert "exclude each other" in capsys.readouterr().err and started == []


def test_without_a_budget_nothing_is_limited(tmp_path):
    # 20 000 000 steps, more than the default allows.
    model = example(time_step_s=5e-10, output_interval_steps=10_000)
    refused("run_model", {"model": model, "out": "out"}, "max_steps")
    error, run = call("run_model", {"model": model, "out": "out"}, Budget.unbounded())
    assert not error and run["status"] == "completed"
    # The Python API has no budget.
    assert openkeito.run(model).ok


@pytest.mark.parametrize("file", sorted(EXAMPLES.rglob("*.json")), ids=lambda p: p.stem)
def test_the_examples_are_within_the_default_budget(file):
    document = json.loads(file.read_text(encoding="utf-8"))
    if document.get("format") != "openkeito-model":
        pytest.skip("not a model")
    budget = Budget()
    assert file.stat().st_size <= budget.max_model_bytes
    mcp_server._check_components(document, budget)
    mcp_server._check_runs([copy.deepcopy(document)], budget, mcp_server._MODEL_ADVICE)
    mcp_server._check_scan(document, budget)


@pytest.mark.parametrize("name", ["rlc", "buck_pi", "load_step", "three_phase_fault", "wecc_ibr"])
def test_examples_run_with_the_default_budget(tmp_path, name):
    shutil.copy(EXAMPLES / f"{name}.json", tmp_path / "model.json")
    error, run = call("run_model", {"path": "model.json", "out": "out"})
    assert not error, run
    assert run["status"] == "completed"


def test_the_time_to_build_the_model_is_counted_once(monkeypatch):
    # A short run of 10 s of which 0.2 s are its 200 steps: 20 000 steps take 9.8 + 100 x 0.2 s.
    # Scaling the whole short run, building included, would give 1000 s.
    class Short:
        summary = {"elapsed_s": 0.2, "simulation": {"steps": 200}}

        def raise_for_status(self):
            return self

    clock = iter([100.0, 110.0])
    monkeypatch.setattr(mcp_server, "_sample", lambda document, steps: Short())
    monkeypatch.setattr(mcp_server, "time", SimpleNamespace(perf_counter=lambda: next(clock)))
    assert mcp_server._wall_estimate({}, 20_000) == pytest.approx(29.8)


def test_nothing_is_changed_by_a_run_refused_for_its_wall_time(tmp_path, plan, monkeypatch):
    error, run = call("run_model", {"model": example(), "out": "kept"})
    assert not error and run["status"] == "completed"
    error, run = call("run_time_slices", slices())
    assert not error and run["status"] == "completed"
    error, run = call("run_transitions", moves())
    assert not error and run["status"] == "completed"
    before = snapshot(tmp_path)
    monkeypatch.setattr(mcp_server, "CALIBRATION_WORK", 1)
    tight = Budget(max_estimated_wall_s=1e-9)
    for tool, arguments in (("run_model", {"model": example(), "out": "kept", "force": True}),
                            ("run_time_slices", slices(force=True)),
                            ("run_transitions", moves(force=True))):
        refused(tool, arguments, "max_estimated_wall_s", tight)
        assert snapshot(tmp_path) == before


def test_make_schedule_keeps_an_existing_file(tmp_path, plan):
    (tmp_path / "made.json").write_text("old", encoding="utf-8")
    before = snapshot(tmp_path)
    refused("make_schedule", {"network": "case9", "inputs_path": "plan.json", "schedule_path": "made.json",
                              "force": True}, "max_cases", Budget(max_cases=2))
    assert snapshot(tmp_path) == before


def test_a_refused_transition_is_not_estimated_further(plan, monkeypatch):
    estimated = []

    def slow(document, steps):
        estimated.append(steps)
        return 200.0

    monkeypatch.setattr(mcp_server, "_wall_estimate", slow)
    text = refused("run_transitions", moves(), "max_estimated_wall_s")
    assert "at least 200" in text and len(estimated) == 1
    error, text = call("run_transitions", moves(max_wall_s=100.0))
    assert error and "at least 200.00 s exceeds max_wall_s=100 s" in text and len(estimated) == 2
    # estimate_only reports every case.
    error, estimate = call("run_transitions", moves(estimate_only=True))
    assert not error and estimate["estimated_wall_s"] == 400.0 and len(estimated) == 4
    assert [c["estimated_wall_s"] for c in estimate["cases"]] == [200.0, 200.0]


def test_many_load_steps_are_refused_before_the_model_is_made(tmp_path, plan):
    from openkeito.transition import component_limit

    for load_steps in (20_000, 10**6):  # the second would be millions of components
        options = {**moves()["options"], "load_steps": load_steps}
        for more in ({}, {"chain": True}, {"estimate_only": True}):
            text = refused("run_transitions", moves(options=options, **more), "max_components")
            assert "load_steps" in text and "at least" in text
    assert not (tmp_path / "moves").exists()
    # The limit is only that of the call.
    assert component_limit.get() is None


def daily(net, count):
    """``count`` hourly times at which every load changes."""
    from datetime import datetime, timedelta, timezone

    from openkeito.schedule import Schedule

    start = datetime(2026, 1, 1, tzinfo=timezone.utc)
    values = {(f"load/{i}", "active_power_mw"): [float(p) * (1 + 0.002 * (k % 12)) for k in range(count)]
              for i, p in net.load.p_mw.items()}
    return Schedule.from_values([start + timedelta(hours=k) for k in range(count)], values)


@pytest.mark.parametrize("network, count", [("case9", 24), ("case39", 5), ("case118", 2)])
def test_representative_transitions_are_within_the_default_budget(network, count):
    """The checks before the run, apart from the wall time, which depends on the machine."""
    pytest.importorskip("pandapower")
    import pandapower.networks as pn

    from openkeito.pandapower import apply_schedule, check_schedule, from_pandapower, transition
    from openkeito.transition import component_limit, make_transitions

    net, budget = getattr(pn, network)(), Budget()
    previous = component_limit.set(budget.max_components)
    try:
        cases = make_transitions(net, daily(net, count), None, make=transition, options={}, check=check_schedule,
                                 apply=apply_schedule, convert=from_pandapower)
    finally:
        component_limit.reset(previous)
    assert len(cases) == count - 1 <= budget.max_cases
    for case in cases:
        mcp_server._check_components(case.model, budget)
    models = [case.model for case in cases]
    assert list(mcp_server._size_excesses(models, budget, mcp_server._TRANSITIONS_ADVICE, batch=True)) == []


def test_the_help_gives_the_defaults_as_whole_numbers(capsys):
    with pytest.raises(SystemExit):
        mcp_server.main(["--help"])
    text = " ".join(capsys.readouterr().out.split())
    for default in ("10485760", "5000", "10000000", "1000000", "536870912", "100", "120"):
        assert f"or else {default})" in text
    assert "e+0" not in text
