"""The gate of a release (scripts/verify_release_ref.py, docs/releases.md)."""

from __future__ import annotations

import importlib.util
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "verify_release_ref.py"


def _load():
    spec = importlib.util.spec_from_file_location("verify_release_ref_script", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


gate = _load()
REQUIRED = gate.REQUIRED_CHECKS

needs_git = pytest.mark.skipif(shutil.which("git") is None, reason="needs git")


# ----------------------------------------------------------------------------- data builders


def make_run(run_id, event="push", branch="main", path=".github/workflows/ci.yml", sha=None, **extra):
    run = {"id": run_id, "event": event, "head_branch": branch, "path": path}
    if sha:
        run["head_sha"] = sha
    run.update(extra)
    return run


def make_jobs(names=REQUIRED, status="completed", conclusion="success", attempt=1):
    return [
        {"name": n, "status": status, "conclusion": conclusion if status == "completed" else None, "run_attempt": attempt}
        for n in names
    ]


def check_ci(runs, jobs, **kw):
    return gate.check_ci({"workflow_runs": runs}, jobs, **kw)


# ----------------------------------------------------------------------------- tag and versions


@pytest.mark.parametrize("tag", ["vfoo", "v1.2", "1.2.3", "v1.2.3-rc1", "v1.2.3.4", "v1.2.x", "vv1.2.3", ""])
def test_a_tag_that_is_not_vXYZ_is_refused(tag):
    with pytest.raises(gate.GateError):
        gate.parse_tag(tag)


def test_a_tag_gives_its_version():
    assert gate.parse_tag("v0.33.1") == "0.33.1"
    assert gate.parse_tag("v10.0.12") == "10.0.12"


CARGO = """
[workspace.package]
version = "1.2.3"

[workspace.dependencies]
serde = "1"
openkeito-model = { path = "crates/openkeito-model", version = "1.2.3" }
openkeito-core = { path = "crates/openkeito-core", version = "1.2.3" }
openkeito-cli = { path = "crates/openkeito-cli", version = "1.2.3", default-features = false }
"""
CITATION = 'cff-version: 1.2.0\ntitle: x\nversion: "1.2.3"\ndate-released: 2026-01-01\n'
CHANGELOG = "# Changelog\n\n## Unreleased\n\n## 1.2.3 (2026-01-01)\n\ntext\n\n## 1.2.2 (2025-12-01)\n"


@pytest.fixture
def versions():
    pytest.importorskip("tomllib")  # the version check needs Python 3.11
    return gate.check_versions


def test_versions_that_agree_pass(versions):
    assert versions("1.2.3", CARGO, CITATION, CHANGELOG) == []
    assert versions("1.2.3", CARGO, CITATION.replace('"1.2.3"', "1.2.3"), CHANGELOG) == []


def test_workspace_package_version_must_match(versions):
    cargo = CARGO.replace('[workspace.package]\nversion = "1.2.3"', '[workspace.package]\nversion = "1.2.2"')
    problems = versions("1.2.3", cargo, CITATION, CHANGELOG)
    assert len(problems) == 1 and "workspace.package" in problems[0]


def test_every_workspace_crate_version_must_match(versions):
    cargo = CARGO.replace(
        'openkeito-core = { path = "crates/openkeito-core", version = "1.2.3" }',
        'openkeito-core = { path = "crates/openkeito-core", version = "1.2.2" }',
    )
    problems = versions("1.2.3", cargo, CITATION, CHANGELOG)
    assert len(problems) == 1 and "openkeito-core" in problems[0]


def test_citation_version_must_match(versions):
    problems = versions("1.2.3", CARGO, CITATION.replace("1.2.3", "1.2.2"), CHANGELOG)
    assert len(problems) == 1 and "CITATION.cff" in problems[0]
    assert versions("1.2.3", CARGO, "title: x\n", CHANGELOG)


def test_changelog_needs_a_heading_of_the_version(versions):
    problems = versions("1.2.3", CARGO, CITATION, "## Unreleased\n\n## 1.2.2 (2025-12-01)\n")
    assert len(problems) == 1 and "CHANGELOG.md" in problems[0]
    # A mention in the text, or a prefix of another version, is not a heading.
    assert versions("1.2.3", CARGO, CITATION, "see 1.2.3 (done)\n## 1.2.30 (2026-02-01)\n")


def test_the_real_files_agree_with_each_other(versions):
    cargo = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    import tomllib

    version = tomllib.loads(cargo)["workspace"]["package"]["version"]
    problems = versions(
        version,
        cargo,
        (REPO_ROOT / "CITATION.cff").read_text(encoding="utf-8"),
        (REPO_ROOT / "CHANGELOG.md").read_text(encoding="utf-8"),
    )
    assert problems == []


# ----------------------------------------------------------------------------- git


def git(cwd, *args):
    return subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false",
         "-c", "tag.gpgsign=false", *args],
        cwd=cwd, check=True, capture_output=True, text=True,
    ).stdout.strip()


def commit(cwd, name):
    (Path(cwd) / name).write_text(name, encoding="utf-8")
    git(cwd, "add", name)
    git(cwd, "commit", "-m", name)
    return git(cwd, "rev-parse", "HEAD")


@pytest.fixture
def repo(tmp_path):
    """main = c1 - c2 - c3, and a branch `side` from c1 with its own commit."""
    if shutil.which("git") is None:
        pytest.skip("needs git")
    root = tmp_path / "repo"
    root.mkdir()
    git(root, "init", "-b", "main")
    shas = {"c1": commit(root, "c1")}
    git(root, "checkout", "-b", "side")
    shas["side"] = commit(root, "side")
    git(root, "checkout", "main")
    shas["c2"] = commit(root, "c2")
    shas["c3"] = commit(root, "c3")
    # `origin/main` the way a checkout of the workflow has it: a ref of that name.
    git(root, "update-ref", "refs/remotes/origin/main", shas["c3"])
    return root, shas


@needs_git
def test_annotated_and_lightweight_tags_both_peel_to_the_commit(repo):
    root, shas = repo
    git(root, "tag", "-a", "v1.0.0", shas["c3"], "-m", "annotated")
    git(root, "tag", "v1.0.1", shas["c2"])
    # The annotated tag is an object of its own, which is not the commit.
    assert git(root, "rev-parse", "refs/tags/v1.0.0") != shas["c3"]
    assert gate.peel_tag("v1.0.0", cwd=root) == shas["c3"]
    assert gate.peel_tag("v1.0.1", cwd=root) == shas["c2"]
    with pytest.raises(gate.GateError):
        gate.peel_tag("v9.9.9", cwd=root)


@needs_git
def test_ancestor_of_main(repo):
    root, shas = repo
    for name in ("c1", "c2", "c3"):
        assert gate.is_ancestor(shas[name], "origin/main", cwd=root) is True
    assert gate.is_ancestor(shas["side"], "origin/main", cwd=root) is False


@needs_git
def test_an_unknown_commit_or_ref_is_an_error_not_a_no(repo):
    root, shas = repo
    with pytest.raises(gate.GateError):
        gate.is_ancestor("0" * 40, "origin/main", cwd=root)
    with pytest.raises(gate.GateError):
        gate.is_ancestor(shas["c1"], "origin/nowhere", cwd=root)


@needs_git
def test_a_shallow_clone_stops_the_gate(repo, tmp_path):
    root, shas = repo
    clone = tmp_path / "shallow"
    subprocess.run(
        ["git", "clone", "--depth", "1", "--no-local", root.as_uri(), str(clone)],
        check=True, capture_output=True,
    )
    with pytest.raises(gate.GateError, match="shallow"):
        gate.is_ancestor(shas["c3"], "origin/main", cwd=clone)


# ----------------------------------------------------------------------------- the ruleset


def rules(names=REQUIRED, app=gate.GITHUB_ACTIONS_APP_ID):
    return [
        {"type": "deletion"},
        {"type": "non_fast_forward"},
        {
            "type": "required_status_checks",
            "parameters": {
                "strict_required_status_checks_policy": False,
                "required_status_checks": [{"context": n, "integration_id": app} for n in names],
            },
        },
    ]


def test_the_ruleset_that_requires_the_ten_checks_passes():
    assert gate.check_rules(rules()) == []


def test_a_ruleset_without_required_checks_is_refused():
    assert gate.check_rules([]) and gate.check_rules(None)
    assert gate.check_rules([{"type": "deletion"}])
    assert gate.check_rules(rules(names=()))


def test_a_ruleset_that_misses_or_adds_a_check_is_refused():
    problems = gate.check_rules(rules(names=REQUIRED[1:]))
    assert len(problems) == 1 and REQUIRED[0] in problems[0]
    problems = gate.check_rules(rules(names=(*REQUIRED, "extra")))
    assert len(problems) == 1 and "extra" in problems[0]


def test_a_check_from_another_app_is_refused():
    problems = gate.check_rules(rules(app=12345))
    assert len(problems) == 1 and "12345" in problems[0]
    mixed = rules()
    mixed[2]["parameters"]["required_status_checks"][0]["integration_id"] = None
    assert gate.check_rules(mixed)


# ----------------------------------------------------------------------------- the CI

SHA = "7f7e201" + "0" * 33


def test_the_three_runs_of_a_release_are_accepted():
    # The time of v0.33.1 when the Release starts: the release branch has finished, the
    # run on main is going, the run on the tag has only been queued.
    runs = [
        make_run(1, branch="release/v1.0.0", sha=SHA),
        make_run(2, branch="main", sha=SHA),
        make_run(3, branch="v1.0.0", sha=SHA),
    ]
    jobs = {
        "1": make_jobs(),
        "2": make_jobs(status="in_progress"),
        "3": make_jobs(status="queued"),
    }
    ok, report = check_ci(runs, jobs, sha=SHA)
    assert ok, report
    assert report["problems"] == [] and report["warnings"] == []
    assert [name for name, _ in report["table"]] == list(REQUIRED)


def test_no_run_is_refused_with_what_to_do():
    ok, report = check_ci([], {})
    assert not ok
    assert any("gh workflow run Release --ref" in p for p in report["problems"])


@pytest.mark.parametrize(
    "status,conclusion",
    [
        ("completed", "failure"),
        ("completed", "timed_out"),
        ("completed", "skipped"),
        ("completed", "cancelled"),
        ("completed", "neutral"),
        ("completed", "stale"),
        ("in_progress", None),
        ("queued", None),
    ],
)
def test_a_check_that_has_not_succeeded_is_refused(status, conclusion):
    jobs = {"1": make_jobs(status=status, conclusion=conclusion)}
    ok, report = check_ci([make_run(1)], jobs)
    assert not ok
    # Every one of the ten is named, with its state.
    text = "\n".join(report["problems"])
    assert all(n in text for n in REQUIRED)


def test_one_missing_check_is_named():
    jobs = {"1": make_jobs(names=[n for n in REQUIRED if n != "msrv"])}
    ok, report = check_ci([make_run(1)], jobs)
    assert not ok
    assert [p for p in report["problems"] if p.startswith("msrv:")]
    assert len([p for p in report["problems"] if ": no completed success" in p]) == 1


def test_success_with_a_failure_beside_it_is_accepted_with_a_warning():
    runs = [make_run(1, branch="release/v1.0.0"), make_run(2, branch="main")]
    jobs = {
        "1": make_jobs(),
        "2": make_jobs(names=["wasm"], conclusion="failure") + make_jobs(names=[n for n in REQUIRED if n != "wasm"]),
    }
    ok, report = check_ci(runs, jobs)
    assert ok
    assert len(report["warnings"]) == 1 and report["warnings"][0].startswith("wasm:")
    assert "failure" in report["warnings"][0]


def test_a_job_of_another_workflow_with_the_same_name_does_not_count():
    run = make_run(1, path=".github/workflows/other.yml")
    ok, _ = check_ci([run], {"1": make_jobs()})
    assert not ok
    # The path of a run can carry the ref it came from.
    ok, _ = check_ci([make_run(1, path=".github/workflows/ci.yml@refs/heads/main")], {"1": make_jobs()})
    assert ok


@pytest.mark.parametrize("event", ["pull_request", "pull_request_target", "schedule", "workflow_run"])
def test_only_push_and_workflow_dispatch_runs_count(event):
    ok, _ = check_ci([make_run(1, event=event)], {"1": make_jobs()})
    assert not ok
    # With a push run beside it that has not finished, the pull request does not help.
    runs = [make_run(1, event=event), make_run(2)]
    ok, _ = check_ci(runs, {"1": make_jobs(), "2": make_jobs(status="queued")})
    assert not ok


def test_workflow_dispatch_counts():
    ok, _ = check_ci([make_run(1, event="workflow_dispatch", branch="release/v1.0.0")], {"1": make_jobs()})
    assert ok


def test_a_run_of_another_commit_does_not_count():
    ok, _ = check_ci([make_run(1, sha="a" * 40)], {"1": make_jobs()}, sha=SHA)
    assert not ok


def test_only_the_latest_attempt_of_a_run_counts():
    # A first attempt that passed and a second that failed: the run's result is the second.
    jobs = {"1": make_jobs(attempt=1) + make_jobs(conclusion="failure", attempt=2)}
    ok, _ = check_ci([make_run(1, run_attempt=2)], jobs)
    assert not ok
    # The opposite: failed first, passed on the re-run.
    jobs = {"1": make_jobs(conclusion="failure", attempt=1) + make_jobs(attempt=2)}
    ok, report = check_ci([make_run(1, run_attempt=2)], jobs)
    assert ok and report["warnings"] == []


# ----------------------------------------------------------------------------- the pages of the API


def fake_fetch(pages):
    calls = []

    def fetch(url, token):
        calls.append((url, token))
        return pages[url]

    fetch.calls = calls
    return fetch


def test_the_link_header_gives_the_next_page():
    link = '<https://api.github.com/x?page=2>; rel="next", <https://api.github.com/x?page=9>; rel="last"'
    assert gate._next_link(link) == "https://api.github.com/x?page=2"
    assert gate._next_link('<https://api.github.com/x?page=1>; rel="prev"') is None
    assert gate._next_link("") is None


def test_paginate_joins_the_pages():
    pages = {
        "u1": ({"jobs": [1, 2]}, '<u2>; rel="next"'),
        "u2": ({"jobs": [3]}, '<u3>; rel="next"'),
        "u3": ({"jobs": [4]}, ""),
    }
    f = fake_fetch(pages)
    assert gate.paginate("u1", "tok", "jobs", f) == [1, 2, 3, 4]
    assert [t for _, t in f.calls] == ["tok"] * 3
    pages = {"u1": ([1], '<u2>; rel="next"'), "u2": ([2], "")}
    assert gate.paginate("u1", None, None, fake_fetch(pages)) == [1, 2]


def test_paginate_stops_on_a_loop():
    pages = {"u1": ([1], '<u1>; rel="next"')}
    with pytest.raises(gate.GateError):
        gate.paginate("u1", None, None, fake_fetch(pages))


def test_fetch_ci_joins_paged_runs_and_jobs_and_the_gate_accepts_them():
    api = gate.API
    wf = f"{api}/repos/o/r/actions/workflows/ci.yml/runs?head_sha={SHA}&per_page=100"
    wf2 = f"{api}/page2-runs"
    jobs1 = f"{api}/repos/o/r/actions/runs/1/jobs?filter=latest&per_page=100"
    jobs1b = f"{api}/page2-jobs"
    jobs2 = f"{api}/repos/o/r/actions/runs/2/jobs?filter=latest&per_page=100"
    pages = {
        wf: ({"workflow_runs": [make_run(1, sha=SHA)]}, f'<{wf2}>; rel="next"'),
        wf2: ({"workflow_runs": [make_run(2, event="pull_request", sha=SHA)]}, ""),
        jobs1: ({"jobs": make_jobs(REQUIRED[:6])}, f'<{jobs1b}>; rel="next"'),
        jobs1b: ({"jobs": make_jobs(REQUIRED[6:])}, ""),
        # No call for the pull request's jobs is needed; a missing page would raise.
        jobs2: ({"jobs": []}, ""),
    }
    runs, jobs = gate.fetch_ci("o/r", SHA, None, fake_fetch(pages))
    assert [r["id"] for r in runs] == [1, 2]
    assert len(jobs["1"]) == 10
    ok, report = gate.check_ci(runs, jobs, sha=SHA)
    assert ok, report


# ----------------------------------------------------------------------------- the whole command


def write_offline(tmp_path, runs, jobs, rule_list):
    ci = tmp_path / "ci.json"
    ci.write_text(json.dumps({"runs": runs, "jobs": jobs}), encoding="utf-8")
    rl = tmp_path / "rules.json"
    rl.write_text(json.dumps(rule_list), encoding="utf-8")
    return ["--offline-ci", str(ci), "--offline-rules", str(rl)]


def test_main_accepts_with_offline_answers_and_writes_a_summary(tmp_path, monkeypatch, capsys):
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    offline = write_offline(tmp_path, [make_run(1, sha=SHA)], {"1": make_jobs()}, rules())
    code = gate.main(["--tag", "v1.2.3", "--sha", SHA, "--repo", "o/r", "--skip-git", *offline])
    assert code == 0
    text = summary.read_text(encoding="utf-8")
    assert "| msrv | success (1) |" in text and "--skip-git" in text


def test_main_refuses_a_failed_check_and_a_bad_tag(tmp_path, capsys):
    offline = write_offline(tmp_path, [make_run(1, sha=SHA)], {"1": make_jobs(conclusion="failure")}, rules())
    assert gate.main(["--tag", "v1.2.3", "--sha", SHA, "--repo", "o/r", "--skip-git", *offline]) == 1
    err = capsys.readouterr().err
    assert "gh workflow run Release --ref" in err and "refuses v1.2.3" in err
    assert gate.main(["--tag", "vfoo", "--sha", SHA, "--repo", "o/r", "--skip-git", *offline]) == 1


@needs_git
def test_main_end_to_end_on_a_repository(repo, tmp_path, capsys):
    pytest.importorskip("tomllib")
    root, shas = repo
    # A commit of main that carries the version files, tagged; and one off main.
    (root / "Cargo.toml").write_text(CARGO, encoding="utf-8")
    (root / "CITATION.cff").write_text(CITATION, encoding="utf-8")
    (root / "CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
    git(root, "add", ".")
    git(root, "commit", "-m", "release")
    release = git(root, "rev-parse", "HEAD")
    git(root, "update-ref", "refs/remotes/origin/main", release)
    later = commit(root, "later")
    git(root, "update-ref", "refs/remotes/origin/main", later)
    git(root, "tag", "-a", "v1.2.3", release, "-m", "v1.2.3")
    offline = write_offline(tmp_path, [make_run(1, sha=release)], {"1": make_jobs()}, rules())

    def run(tag, sha):
        return gate.main(["--tag", tag, "--sha", sha, "--repo", "o/r", "--cwd", str(root), *offline])

    assert run("v1.2.3", release) == 0

    # The tag names another commit than the one the run is for.
    assert run("v1.2.3", later) == 1
    assert "names" in capsys.readouterr().err

    # A tag on a commit that is not on main (and has no versions to agree).
    git(root, "tag", "v1.2.4", shas["side"])
    assert run("v1.2.4", shas["side"]) == 1
    assert "not an ancestor" in capsys.readouterr().err

    # A commit in the middle of main, whose CI has not run: the runs are of another commit.
    git(root, "tag", "v1.2.5", shas["c2"])
    offline[:] = write_offline(tmp_path, [make_run(1, sha=release)], {"1": make_jobs()}, rules())
    assert run("v1.2.5", shas["c2"]) == 1
    err = capsys.readouterr().err
    assert "no run of" in err and "not an ancestor" not in err


@needs_git
def test_main_stops_on_a_shallow_checkout(repo, tmp_path, capsys):
    root, shas = repo
    clone = tmp_path / "shallow"
    subprocess.run(
        ["git", "clone", "--depth", "1", "--no-local", root.as_uri(), str(clone)],
        check=True, capture_output=True,
    )
    offline = write_offline(tmp_path, [make_run(1, sha=shas["c3"])], {"1": make_jobs()}, rules())
    git(clone, "tag", "v1.0.0")
    code = gate.main(
        ["--tag", "v1.0.0", "--sha", shas["c3"], "--repo", "o/r", "--cwd", str(clone), *offline]
    )
    assert code == 1
    assert "shallow" in capsys.readouterr().err


# ----------------------------------------------------------------------------- one list in three places


def ci_yml_checks():
    """The names of the jobs of ci.yml as GitHub gives them (from the text, no YAML library)."""
    text = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
    body = text.split("\njobs:\n", 1)[1]
    names: list[str] = []
    blocks = re.split(r"\n  (?=[A-Za-z0-9_-]+:\n)", "\n" + body)
    for block in blocks:
        m = re.match(r"([A-Za-z0-9_-]+):\n", block)
        if not m:
            continue
        key = m.group(1)
        if key == "test":
            oses = re.search(r"os: \[([^\]]*)\]", block).group(1).split(", ")
            names += [f"test ({o})" for o in oses]
        elif key == "python":
            oses = re.search(r"os: \[([^\]]*)\]", block).group(1).split(", ")
            ver = re.search(r'python: \["([^"]+)"\]', block).group(1)
            extra = re.findall(r'- os: (\S+)\n\s+python: "([^"]+)"', block)
            names += [f"python ({o}, {ver})" for o in oses]
            names += [f"python ({o}, {v})" for o, v in extra]
        else:
            names.append(key)
    return names


def test_the_required_checks_are_the_jobs_of_ci_yml():
    jobs = ci_yml_checks()
    assert sorted(jobs) == sorted(REQUIRED), jobs
    assert len(set(REQUIRED)) == len(REQUIRED) == 10


def test_the_required_checks_are_the_list_of_releases_md():
    text = (REPO_ROOT / "docs" / "releases.md").read_text(encoding="utf-8")
    section = text.split("The required status checks are", 1)[1].split("A commit can become", 1)[0]
    # The list: the lines of the bullets (and their continuation) that follow the sentence.
    bullets = [ln for ln in section.splitlines() if ln.startswith(("- `", "  `"))]
    listed = re.findall(r"`([^`]+)`", "\n".join(bullets))
    assert sorted(listed) == sorted(REQUIRED)


def test_release_yml_runs_the_gate_before_building():
    text = (REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
    assert "scripts/verify_release_ref.py" in text
    verify = text.split("\n  verify:\n", 1)[1].split("\n  build:\n", 1)[0]
    assert "fetch-depth: 0" in verify and "actions: read" in verify
    assert "contents: write" not in verify and "id-token" not in verify
    build = text.split("\n  build:\n", 1)[1].split("\n  assemble:\n", 1)[0]
    assert "needs: verify" in build
