#!/usr/bin/env python3
"""The gate of a release: is the tag a commit of `main` that the CI has passed?

The job `verify` of `.github/workflows/release.yml` runs this before anything is built,
and the maintainer can run it on a computer of one's own before pushing a tag
(docs/releases.md, "Making a release"):

    python scripts/verify_release_ref.py --tag vX.Y.Z --sha <commit> --repo OWNER/REPO

For the tag `vX.Y.Z` and its commit it checks that

1. the tag has the form `vX.Y.Z` and names the commit given (`refs/tags/<tag>^{commit}`,
   for an annotated tag as for a lightweight one);
2. the version is `X.Y.Z` in `Cargo.toml` (the workspace and its crates), `CITATION.cff`
   and the headings of `CHANGELOG.md`;
3. the commit is an ancestor of `main` (`git merge-base --is-ancestor`; a shallow clone
   cannot answer that and is refused);
4. the ruleset of `main` still requires the ten checks of `ci.yml`, all from GitHub
   Actions, as `REQUIRED_CHECKS` says;
5. for each of the ten there is a job of the workflow `ci.yml`, run by a push or by hand
   (not by a pull request) on exactly this commit, that has completed with `success`.
   Jobs still queued or running are not waited for and do not count; a job that
   `skipped`, was `cancelled` or failed does not count either.

Nothing is waited for: if one check fails, the script says which and stops with 1. The
job `verify` runs from the `release.yml` of the tagged commit itself, so it guards
against mistakes, not against someone who can write to the repository.

Only the Python standard library is used (`tomllib` from 3.11 on, imported when the
versions are checked). With `--offline-ci` and `--offline-rules` the answers of the API
are read from files, which is how the tests run it.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.request

# The ten jobs of ci.yml that the ruleset `main` requires (docs/releases.md, "Protection
# of `main` and the tags"). A change of the jobs or their matrix changes this, the list
# in that page and the ruleset together; the tests compare the three.
REQUIRED_CHECKS = (
    "test (ubuntu-latest)",
    "test (windows-latest)",
    "test (macos-latest)",
    "msrv",
    "licenses",
    "wasm",
    "python (ubuntu-latest, 3.11)",
    "python (windows-latest, 3.11)",
    "python (macos-latest, 3.11)",
    "python (ubuntu-latest, 3.10)",
)
CI_WORKFLOW = ".github/workflows/ci.yml"
# The app that GitHub Actions checks come from; the ruleset requires each check from it.
GITHUB_ACTIONS_APP_ID = 15368
# A pull request's run tested a merge commit, not the commit that carries its checks.
CI_EVENTS = ("push", "workflow_dispatch")
API = "https://api.github.com"

TAG_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")

RETRY_HINT = (
    "Wait for the CI to pass on `main` for this commit, then run the Release again with "
    "`gh workflow run Release --ref <tag>`."
)


class GateError(Exception):
    """The gate cannot answer (not the same as refusing the tag)."""


# ----------------------------------------------------------------------------- tag, versions


def parse_tag(tag: str) -> str:
    """`vX.Y.Z` -> `X.Y.Z`; anything else is refused."""
    m = TAG_RE.match(tag)
    if not m:
        raise GateError(f"the tag {tag!r} is not of the form vX.Y.Z (digits only)")
    return ".".join(m.groups())


def check_versions(
    version: str, cargo_toml_text: str, citation_text: str, changelog_text: str
) -> list[str]:
    """The problems (empty when all agree) with `version` in the files of a release."""
    import tomllib  # Python 3.11; imported here so that the rest runs on 3.10

    problems: list[str] = []
    try:
        cargo = tomllib.loads(cargo_toml_text)
    except tomllib.TOMLDecodeError as err:
        return [f"Cargo.toml cannot be read: {err}"]
    workspace = cargo.get("workspace", {})
    found = workspace.get("package", {}).get("version")
    if found != version:
        problems.append(
            f"Cargo.toml [workspace.package] version is {found!r}, the tag says {version!r}"
        )
    crates = 0
    for name, spec in workspace.get("dependencies", {}).items():
        if not name.startswith("openkeito-") or not isinstance(spec, dict):
            continue
        if "version" not in spec:
            continue
        crates += 1
        if spec["version"] != version:
            problems.append(
                f"Cargo.toml [workspace.dependencies] {name} has version "
                f"{spec['version']!r}, the tag says {version!r}"
            )
    if crates == 0:
        problems.append("Cargo.toml [workspace.dependencies] has no openkeito-* crate with a version")
    cff = re.findall(r"^version:\s*[\"']?([^\"'\s#]+)[\"']?\s*(?:#.*)?$", citation_text, re.M)
    if cff != [version]:
        problems.append(f"CITATION.cff version is {cff or 'missing'}, the tag says {version!r}")
    if not re.search(rf"^## {re.escape(version)} \(", changelog_text, re.M):
        problems.append(f"CHANGELOG.md has no heading '## {version} (' ")
    return problems


# ----------------------------------------------------------------------------- git


def _git(args: list[str], cwd: str | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", *args], cwd=cwd, capture_output=True, text=True, encoding="utf-8"
    )


def _git_out(args: list[str], cwd: str | None = None) -> str:
    done = _git(args, cwd)
    if done.returncode != 0:
        raise GateError(f"git {' '.join(args)} failed: {done.stderr.strip()}")
    return done.stdout.strip()


def peel_tag(tag: str, cwd: str | None = None) -> str:
    """The commit a tag names, through an annotated tag object if there is one."""
    return _git_out(["rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}"], cwd)


def is_ancestor(sha: str, ref: str, cwd: str | None = None) -> bool:
    """Whether `sha` is an ancestor of `ref` (`ref` itself counts).

    A shallow repository cannot say (it may answer "no" for an ancestor), and an unknown
    commit or ref is an error, not "no": both raise `GateError`.
    """
    if _git_out(["rev-parse", "--is-shallow-repository"], cwd) == "true":
        raise GateError(
            "the repository is shallow, so the ancestry of the commit cannot be decided; "
            "fetch the full history (actions/checkout with fetch-depth: 0)"
        )
    done = _git(["merge-base", "--is-ancestor", sha, ref], cwd)
    if done.returncode == 0:
        return True
    if done.returncode == 1:
        return False
    raise GateError(
        f"git merge-base --is-ancestor {sha} {ref} failed ({done.returncode}): "
        f"{done.stderr.strip()}"
    )


def _git_show(sha: str, path: str, cwd: str | None = None) -> str:
    return _git_out(["show", f"{sha}:{path}"], cwd) + "\n"


# ----------------------------------------------------------------------------- the ruleset


def check_rules(rules_json, required=REQUIRED_CHECKS) -> list[str]:
    """The problems with the rules that apply to `main` (`GET .../rules/branches/main`)."""
    contexts: list[tuple[str, object]] = []
    for rule in rules_json or []:
        if rule.get("type") != "required_status_checks":
            continue
        for check in rule.get("parameters", {}).get("required_status_checks", []):
            contexts.append((check.get("context"), check.get("integration_id")))
    if not contexts:
        return ["no rule on main requires status checks (is the ruleset `main` disabled?)"]
    problems: list[str] = []
    names = {name for name, _ in contexts}
    missing = sorted(set(required) - names)
    extra = sorted(n for n in names - set(required) if n)
    if missing:
        problems.append(f"the ruleset of main does not require: {', '.join(missing)}")
    if extra:
        problems.append(
            f"the ruleset of main requires checks this gate does not know: {', '.join(extra)}"
        )
    foreign = sorted(
        f"{name} (integration_id {app})"
        for name, app in contexts
        if app != GITHUB_ACTIONS_APP_ID
    )
    if foreign:
        problems.append(
            f"required checks not from GitHub Actions (app {GITHUB_ACTIONS_APP_ID}): "
            f"{', '.join(foreign)}"
        )
    return problems


# ----------------------------------------------------------------------------- the CI


def _runs(runs_json) -> list[dict]:
    if isinstance(runs_json, dict):
        return list(runs_json.get("workflow_runs", []))
    return list(runs_json or [])


def check_ci(runs_json, jobs_by_run, required=REQUIRED_CHECKS, sha=None):
    """Whether each required check has passed on the commit, from the runs of `ci.yml`.

    `runs_json` is the answer of the API for the workflow's runs on the commit (or its
    list of runs) and `jobs_by_run` maps a run id to its jobs. Returns `(ok, report)`;
    `report` has `problems`, `warnings`, `runs` (those that count) and `table`, one row
    `(name, state)` per required check.
    """
    problems: list[str] = []
    warnings: list[str] = []
    counted: list[dict] = []
    for run in _runs(runs_json):
        path = str(run.get("path", "")).split("@", 1)[0]
        if path != CI_WORKFLOW or run.get("event") not in CI_EVENTS:
            continue
        if sha is not None and run.get("head_sha") not in (None, sha):
            continue
        counted.append(run)
    if not counted:
        problems.append(
            f"no run of {CI_WORKFLOW} (push or workflow_dispatch) on this commit"
        )

    results: dict[str, dict[str, list[str]]] = {
        n: {"success": [], "other": [], "pending": []} for n in required
    }
    for run in counted:
        jobs = jobs_by_run.get(str(run["id"]), jobs_by_run.get(run["id"], []))
        attempt = run.get("run_attempt") or max(
            (j.get("run_attempt", 1) for j in jobs), default=1
        )
        where = f"run {run['id']} ({run.get('head_branch')}, {run.get('event')})"
        for job in jobs:
            name = job.get("name")
            if name not in results or job.get("run_attempt", attempt) != attempt:
                continue
            if job.get("status") != "completed":
                results[name]["pending"].append(f"{job.get('status')} in {where}")
            elif job.get("conclusion") == "success":
                results[name]["success"].append(where)
            else:
                results[name]["other"].append(f"{job.get('conclusion')} in {where}")

    table: list[tuple[str, str]] = []
    for name in required:
        r = results[name]
        if r["success"]:
            state = f"success ({len(r['success'])})"
            if r["other"]:
                warnings.append(
                    f"{name}: succeeded in {len(r['success'])} run(s) but also "
                    + "; ".join(r["other"])
                )
                state += " with other results"
        else:
            detail = r["other"] + r["pending"]
            state = "FAILED: " + ("; ".join(detail) if detail else "no job found")
            problems.append(f"{name}: no completed success ({'; '.join(detail) or 'no job found'})")
        table.append((name, state))
    ok = not problems
    if not ok:
        problems.append(RETRY_HINT)
    return ok, {"problems": problems, "warnings": warnings, "runs": counted, "table": table}


# ----------------------------------------------------------------------------- the API


def _get(url: str, token: str | None):
    headers = {
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "release-gate",
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            return json.loads(resp.read().decode("utf-8")), resp.headers.get("Link", "")
    except OSError as err:
        raise GateError(f"GET {url} failed: {err}") from err


def _next_link(link: str) -> str | None:
    m = re.search(r'<([^>]+)>\s*;\s*rel="next"', link or "")
    return m.group(1) if m else None


def paginate(url: str, token: str | None, key: str | None = None, fetch=_get) -> list:
    """All the items of a paged answer (`key` names the list inside an object)."""
    items: list = []
    seen = set()
    while url:
        if url in seen:
            raise GateError(f"the pages of {url} loop")
        seen.add(url)
        body, link = fetch(url, token)
        items.extend(body[key] if key else body)
        url = _next_link(link)
    return items


def fetch_rules(repo: str, token: str | None, branch: str = "main", fetch=_get) -> list:
    return paginate(f"{API}/repos/{repo}/rules/branches/{branch}?per_page=100", token, fetch=fetch)


def fetch_ci(repo: str, sha: str, token: str | None, fetch=_get):
    """`(runs, jobs_by_run)` of the workflow `ci.yml` on `sha`."""
    wf = CI_WORKFLOW.rsplit("/", 1)[1]
    runs = paginate(
        f"{API}/repos/{repo}/actions/workflows/{wf}/runs?head_sha={sha}&per_page=100",
        token,
        "workflow_runs",
        fetch,
    )
    jobs_by_run = {}
    for run in runs:
        if run.get("event") not in CI_EVENTS:
            continue
        jobs_by_run[str(run["id"])] = paginate(
            f"{API}/repos/{repo}/actions/runs/{run['id']}/jobs?filter=latest&per_page=100",
            token,
            "jobs",
            fetch,
        )
    return runs, jobs_by_run


# ----------------------------------------------------------------------------- the command


def _summary(lines: list[str]) -> None:
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if path:
        with open(path, "a", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


def run_gate(args) -> int:
    """Run every check, print what failed, return the exit code (0 only if all passed)."""
    failures: list[str] = []
    notes: list[str] = []
    table: list[tuple[str, str]] = []
    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    cwd = args.cwd

    version = parse_tag(args.tag)

    if not args.skip_git:
        try:
            peeled = peel_tag(args.tag, cwd)
        except GateError as err:
            failures.append(str(err))
            peeled = None
        if peeled is not None and peeled != args.sha:
            failures.append(f"the tag {args.tag} names {peeled}, not {args.sha}")
        try:
            on_main = is_ancestor(args.sha, args.main_ref, cwd)
        except GateError as err:
            failures.append(str(err))
        else:
            table.append((f"commit is on {args.main_ref}", "yes" if on_main else "NO"))
            if not on_main:
                failures.append(f"{args.sha} is not an ancestor of {args.main_ref}")
        try:
            texts = [_git_show(args.sha, p, cwd) for p in ("Cargo.toml", "CITATION.cff", "CHANGELOG.md")]
        except GateError as err:
            failures.append(str(err))
            texts = None
    else:
        notes.append("--skip-git: the tag, the ancestry and the versions were not checked")
        texts = None
    if texts is not None:
        problems = check_versions(version, *texts)
        failures.extend(problems)
        table.append((f"version {version} in Cargo.toml, CITATION.cff, CHANGELOG.md", "ok" if not problems else "NO"))

    try:
        if args.offline_rules:
            with open(args.offline_rules, encoding="utf-8") as f:
                rules = json.load(f)
        else:
            rules = fetch_rules(args.repo, token)
        problems = check_rules(rules)
        failures.extend(problems)
        table.append(("ruleset of main requires the ten checks from GitHub Actions", "ok" if not problems else "NO"))
    except GateError as err:
        failures.append(str(err))

    try:
        if args.offline_ci:
            with open(args.offline_ci, encoding="utf-8") as f:
                data = json.load(f)
            runs, jobs = data["runs"], data["jobs"]
        else:
            runs, jobs = fetch_ci(args.repo, args.sha, token)
        ok, report = check_ci(runs, jobs, sha=args.sha)
        failures.extend(report["problems"])
        notes.extend(f"warning: {w}" for w in report["warnings"])
        table.extend(report["table"])
    except GateError as err:
        failures.append(str(err))

    lines = [f"## Release gate for {args.tag} ({args.sha})", "", "| Check | Result |", "| --- | --- |"]
    lines += [f"| {name} | {state} |" for name, state in table]
    lines.append("")
    lines += [f"- {n}" for n in notes]
    lines += [f"- **{f}**" for f in failures]
    _summary(lines)
    for n in notes:
        print(n)
    for name, state in table:
        print(f"{name}: {state}")
    for f in failures:
        print(f"error: {f}", file=sys.stderr)
    if failures:
        print(f"the release gate refuses {args.tag}", file=sys.stderr)
        return 1
    print(f"the release gate accepts {args.tag}")
    return 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--tag", required=True, help="the tag, vX.Y.Z")
    p.add_argument("--sha", required=True, help="the commit the tag must name")
    p.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY"), help="OWNER/REPO")
    p.add_argument("--main-ref", default="origin/main", help="the ref of main (default origin/main)")
    p.add_argument("--cwd", default=None, help="the git checkout (default: the current folder)")
    p.add_argument("--offline-ci", help="read the runs and jobs of ci.yml from this JSON file")
    p.add_argument("--offline-rules", help="read the rules of main from this JSON file")
    p.add_argument(
        "--skip-git",
        action="store_true",
        help="check only the API (a dry run without a checkout); the release workflow never sets it",
    )
    args = p.parse_args(argv)
    if not args.repo and not (args.offline_ci and args.offline_rules):
        p.error("--repo (or GITHUB_REPOSITORY) is needed")
    try:
        return run_gate(args)
    except GateError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
