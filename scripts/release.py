"""Build the files of a release: archives, SBOMs, build inputs and SHA256SUMS.

The workflow `.github/workflows/release.yml` runs these commands on the tag of a
release, and they run the same on a computer of one's own
(docs/releases.md):

    python scripts/release.py build --target x86_64-unknown-linux-gnu --out-dir dist
    python scripts/release.py source --out-dir dist
    python scripts/release.py checksums dist          # writes dist/SHA256SUMS
    python scripts/release.py checksums dist --check  # verifies it

`build` compiles `openkeito` for one target with `cargo build --release --locked`
and writes, for that target, the archive of the program (the program, README.md
and the license files, read from the commit and not from the working tree), its
SBOM (CycloneDX 1.6 JSON: the crates that `cargo tree` resolves for the target,
with their licenses and the SHA-256 of Cargo.lock) and its build inputs (the
commit, the versions of rustc, cargo, Python and git, the flags, the runner).
`source` writes the archive of the commit (`git archive`) and the SBOM of every
package of Cargo.lock. The archives do not depend on the time of the build:
every entry has the time of the commit, a fixed owner and mode, in sorted order,
and the gzip header carries no time.

Only the Python standard library is used (3.11 or later, for tomllib).
"""

from __future__ import annotations

import argparse
import datetime as dt
import gzip
import hashlib
import io
import json
import os
import platform
import re
import subprocess
import sys
import tarfile
import tomllib
import uuid
import zipfile
import zlib
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
ROOT_PACKAGE = "openkeito-cli"
PROGRAM = "openkeito"
# Read from the commit (git show), so that a checkout with other line ends
# gives the same archive.
DOCUMENTS = ("README.md", "LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY-LICENSES")
CHECKSUMS = "SHA256SUMS"
# Files that are not listed in SHA256SUMS: the list itself and the Sigstore
# bundles of the attestations, which are made from it.
UNLISTED_SUFFIXES = (".sigstore.json",)
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
BUILD_INPUTS_FORMAT = "openkeito-build-inputs"
BUILD_INPUTS_VERSION = "1"


class ReleaseError(Exception):
    """A check that stops the release (a wrong tag, a host path, a bad sum)."""


# --- the repository ---------------------------------------------------------


def _run(args: list[str], cwd: Path = REPO_ROOT, env: dict[str, str] | None = None) -> str:
    proc = subprocess.run(
        args, cwd=cwd, env=env, capture_output=True, text=True, encoding="utf-8", check=False
    )
    if proc.returncode != 0:
        raise ReleaseError(f"{' '.join(args)} failed ({proc.returncode}):\n{proc.stderr.strip()}")
    return proc.stdout


def _git_bytes(*args: str) -> bytes:
    proc = subprocess.run(["git", *args], cwd=REPO_ROOT, capture_output=True, check=False)
    if proc.returncode != 0:
        raise ReleaseError(f"git {' '.join(args)} failed: {proc.stderr.decode(errors='replace')}")
    return proc.stdout


def workspace_version() -> str:
    data = tomllib.loads(_git_bytes("show", "HEAD:Cargo.toml").decode("utf-8"))
    return data["workspace"]["package"]["version"]


def repository_url() -> str:
    data = tomllib.loads(_git_bytes("show", "HEAD:Cargo.toml").decode("utf-8"))
    return data["workspace"]["package"]["repository"]


def commit() -> dict[str, Any]:
    sha = _run(["git", "rev-parse", "HEAD"]).strip()
    seconds = int(_run(["git", "log", "-1", "--format=%ct", "HEAD"]).strip())
    tags = sorted(_run(["git", "tag", "--points-at", "HEAD"]).split())
    clean = _run(["git", "status", "--porcelain", "--untracked-files=no"]).strip() == ""
    return {"sha": sha, "time": seconds, "tags": tags, "clean": clean}


def source_date_epoch(info: dict[str, Any]) -> int:
    """The time of every entry of a program's archive: SOURCE_DATE_EPOCH, else the commit's.

    The archive of the source always has the time of the commit (git archive
    writes it), whatever SOURCE_DATE_EPOCH says.
    """
    value = os.environ.get("SOURCE_DATE_EPOCH")
    return int(value) if value else info["time"]


def _iso(seconds: int) -> str:
    return dt.datetime.fromtimestamp(seconds, dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def check_tag(version: str) -> None:
    """On the tag of a GitHub Actions run, the tag must be v<version>."""
    if os.environ.get("GITHUB_REF_TYPE") == "tag":
        tag = os.environ.get("GITHUB_REF_NAME", "")
        if tag != f"v{version}":
            raise ReleaseError(
                f"the tag {tag!r} does not match the version {version!r} of Cargo.toml; "
                f"a release is tagged v{version}"
            )


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


# --- deterministic archives ---------------------------------------------------


def _tar_gz(entries: list[tuple[str, bytes, int]], mtime: int) -> bytes:
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as tar:
        for name, data, mode in sorted(entries):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mtime = mtime
            info.mode = mode
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            tar.addfile(info, io.BytesIO(data))
    return _gzip(raw.getvalue())


def _gzip(data: bytes) -> bytes:
    out = io.BytesIO()
    # No file name and a zero time in the header.
    with gzip.GzipFile(filename="", mode="wb", fileobj=out, compresslevel=9, mtime=0) as gz:
        gz.write(data)
    return out.getvalue()


def _zip(entries: list[tuple[str, bytes, int]], mtime: int) -> bytes:
    # The DOS time of a zip entry has no zone and starts in 1980.
    stamp = max(mtime, 315532800)
    date_time = dt.datetime.fromtimestamp(stamp, dt.timezone.utc).timetuple()[:6]
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as zf:
        for name, data, mode in sorted(entries):
            info = zipfile.ZipInfo(name, date_time=date_time)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3  # Unix, so that the mode below is read
            info.external_attr = (0o100000 | mode) << 16
            zf.writestr(info, data, compresslevel=9)
    return out.getvalue()


# --- SBOM ----------------------------------------------------------------------


def _cargo_tree(target: str | None, edges: str) -> set[tuple[str, str]]:
    """(name, version) of every package that `cargo tree` resolves for the program."""
    args = ["cargo", "tree", "--locked", "-p", ROOT_PACKAGE, "-e", edges]
    args += ["--prefix", "none", "--format", "{p}", "--target", target or "all"]
    found = set()
    for line in _run(args).splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1].startswith("v"):
            found.add((parts[0], parts[1][1:]))
    return found


def _cargo_metadata(target: str | None, manifest: str | None = None) -> dict[str, Any]:
    args = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if manifest:
        args += ["--manifest-path", str(REPO_ROOT / manifest)]
    if target:
        args += ["--filter-platform", target]
    return json.loads(_run(args))


def _lock_checksums(lock_file: str = "Cargo.lock") -> dict[tuple[str, str], str]:
    lock = tomllib.loads(_git_bytes("show", f"HEAD:{lock_file}").decode("utf-8"))
    return {
        (pkg["name"], pkg["version"]): pkg["checksum"]
        for pkg in lock.get("package", [])
        if "checksum" in pkg
    }


# The lock files of the source: the workspace and the fuzz targets, which are a
# workspace of their own (fuzz/README.md).
SOURCE_WORKSPACES = (("Cargo.lock", None), ("fuzz/Cargo.lock", "fuzz/Cargo.toml"))


def _license(expression: str | None) -> list[dict[str, str]]:
    if not expression:
        return []
    # Old manifests write "MIT/Apache-2.0" for "MIT OR Apache-2.0".
    return [{"expression": re.sub(r"\s*/\s*", " OR ", expression.strip())}]


def _ref(name: str, version: str) -> str:
    return f"{name}@{version}"


def _component(pkg: dict[str, Any], members: set[str], checksum: str | None) -> dict[str, Any]:
    component: dict[str, Any] = {
        "type": "library",
        "bom-ref": _ref(pkg["name"], pkg["version"]),
        "name": pkg["name"],
        "version": pkg["version"],
    }
    if pkg.get("license"):
        component["licenses"] = _license(pkg["license"])
    if checksum:
        component["hashes"] = [{"alg": "SHA-256", "content": checksum}]
    if pkg.get("source") == CRATES_IO:
        component["purl"] = f"pkg:cargo/{pkg['name']}@{pkg['version']}"
    if pkg["id"] in members:
        component["externalReferences"] = [{"type": "vcs", "url": repository_url()}]
    elif pkg.get("repository"):
        component["externalReferences"] = [{"type": "vcs", "url": pkg["repository"]}]
    if any("proc-macro" in t.get("kind", []) for t in pkg.get("targets", [])):
        component["properties"] = [{"name": "cargo:proc-macro", "value": "true"}]
    return component


def _edges(
    metadata: dict[str, Any], keep: set[tuple[str, str]], kinds: set[str | None] | None
) -> dict[tuple[str, str], set[str]]:
    """Dependencies among the packages `keep` (of the given kinds; None: all)."""
    packages = {pkg["id"]: pkg for pkg in metadata["packages"]}
    edges: dict[tuple[str, str], set[str]] = {}
    for node in metadata["resolve"]["nodes"]:
        pkg = packages[node["id"]]
        key = (pkg["name"], pkg["version"])
        if key not in keep:
            continue
        depends = edges.setdefault(key, set())
        for dep in node.get("deps", []):
            dep_kinds = {k.get("kind") for k in dep.get("dep_kinds", [])}
            if kinds is not None and not dep_kinds & kinds:
                continue
            child = packages[dep["pkg"]]
            child_key = (child["name"], child["version"])
            if child_key in keep:
                depends.add(_ref(*child_key))
    return edges


def _bom(
    *,
    version: str,
    info: dict[str, Any],
    subject: str,
    epoch: int,
    root: dict[str, Any],
    properties: list[dict[str, str]],
    components: list[dict[str, Any]],
    dependencies: list[dict[str, Any]],
) -> dict[str, Any]:
    serial = uuid.uuid5(uuid.NAMESPACE_URL, f"{repository_url()}#{version}/{subject}/{info['sha']}")
    return {
        "$schema": "http://cyclonedx.org/schema/bom-1.6.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": f"urn:uuid:{serial}",
        "version": 1,
        "metadata": {
            "timestamp": _iso(epoch),
            "tools": {
                "components": [
                    {"type": "application", "name": "scripts/release.py", "version": version}
                ]
            },
            "component": root,
            "properties": [
                {"name": "openkeito:subject", "value": subject},
                {"name": "openkeito:commit", "value": info["sha"]},
                *properties,
            ],
        },
        "components": components,
        "dependencies": dependencies,
    }


def make_sbom(
    *,
    version: str,
    info: dict[str, Any],
    subject: str,
    target: str,
    subject_sha256: str | None = None,
) -> dict[str, Any]:
    """CycloneDX 1.6 SBOM of the program for `target`.

    The components are the packages that `cargo tree` resolves for
    `openkeito-cli` with its default features: scope "required" for the normal
    dependencies (compiled into the program, or a procedural macro that
    generates its code) and "excluded" for the packages only needed by build
    scripts. The root component is the program; its hash is that of the program.
    """
    metadata = _cargo_metadata(target)
    members = set(metadata["workspace_members"])
    by_key = {(p["name"], p["version"]): p for p in metadata["packages"]}
    checksums = _lock_checksums()
    normal = _cargo_tree(target, "normal")
    everything = _cargo_tree(target, "normal,build")
    root_key = (ROOT_PACKAGE, version)
    if root_key not in everything:
        raise ReleaseError(f"{ROOT_PACKAGE} {version} is not in the dependency tree")

    components = []
    for key in sorted(everything - {root_key}):
        component = _component(by_key[key], members, checksums.get(key))
        # The scope comes after the version, as in the specification.
        components.append(
            {
                **{k: component[k] for k in ("type", "bom-ref", "name", "version")},
                "scope": "required" if key in normal else "excluded",
                **component,
            }
        )
    # Development dependencies are not part of the program.
    edges = _edges(metadata, everything, {None, "build"})
    dependencies = [{"ref": _ref(*key), "dependsOn": sorted(edges.get(key, ()))} for key in sorted(everything)]

    root: dict[str, Any] = {
        "type": "application",
        "bom-ref": _ref(*root_key),
        "name": PROGRAM,
        "version": version,
        "licenses": _license(by_key[root_key].get("license")),
        "externalReferences": [{"type": "vcs", "url": repository_url()}],
    }
    if subject_sha256:
        root["hashes"] = [{"alg": "SHA-256", "content": subject_sha256}]
    return _bom(
        version=version,
        info=info,
        subject=subject,
        epoch=source_date_epoch(info),
        root=root,
        properties=[{"name": "openkeito:target", "value": target}],
        components=components,
        dependencies=dependencies,
    )


def make_source_sbom(*, version: str, info: dict[str, Any], subject: str) -> dict[str, Any]:
    """CycloneDX 1.6 SBOM of the source: every package of its lock files.

    The packages of `Cargo.lock` (all crates of the workspace, for every
    platform) and of `fuzz/Cargo.lock` (the fuzz targets, a workspace of their
    own), without a scope; the property `cargo:lock` names the lock files that
    hold each package. The root component is the source of the release, which
    depends on the crates of both workspaces. The Python packages that
    pyproject.toml names are resolved when the package is installed and are not
    listed.
    """
    components: dict[tuple[str, str], dict[str, Any]] = {}
    locks: dict[tuple[str, str], list[str]] = {}
    edges: dict[tuple[str, str], set[str]] = {}
    workspace_crates: set[str] = set()
    for lock_file, manifest in SOURCE_WORKSPACES:
        if manifest and not (REPO_ROOT / manifest).is_file():
            continue
        metadata = _cargo_metadata(None, manifest)
        members = set(metadata["workspace_members"])
        checksums = _lock_checksums(lock_file)
        keys = set()
        for pkg in metadata["packages"]:
            key = (pkg["name"], pkg["version"])
            keys.add(key)
            components.setdefault(key, _component(pkg, members, checksums.get(key)))
            locks.setdefault(key, []).append(lock_file)
            if pkg["id"] in members:
                workspace_crates.add(_ref(*key))
        for key, depends in _edges(metadata, keys, None).items():
            edges.setdefault(key, set()).update(depends)

    listed = []
    for key in sorted(components):
        component = components[key]
        properties = [p for p in component.get("properties", []) if p["name"] != "cargo:lock"]
        properties += [{"name": "cargo:lock", "value": lock} for lock in locks[key]]
        listed.append({**component, "properties": properties})
    root_ref = f"openkeito-source@{version}"
    dependencies = [{"ref": root_ref, "dependsOn": sorted(workspace_crates)}]
    dependencies += [{"ref": _ref(*key), "dependsOn": sorted(edges.get(key, ()))} for key in sorted(components)]
    root = {
        "type": "application",
        "bom-ref": root_ref,
        "name": "openkeito-source",
        "version": version,
        "licenses": components[(ROOT_PACKAGE, version)].get("licenses", []),
        "externalReferences": [{"type": "vcs", "url": repository_url()}],
    }
    return _bom(
        version=version,
        info=info,
        subject=subject,
        epoch=info["time"],
        root=root,
        properties=[],
        components=listed,
        dependencies=dependencies,
    )


def _write_json(path: Path, data: Any) -> None:
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")


# --- build inputs --------------------------------------------------------------


def _version_of(args: list[str]) -> str | None:
    try:
        return _run(args).strip()
    except (OSError, ReleaseError):
        return None


def _rustc() -> dict[str, str]:
    text = _version_of(["rustc", "-vV"]) or ""
    fields = {}
    for line in text.splitlines()[1:]:
        if ":" in line:
            key, value = line.split(":", 1)
            fields[key.strip()] = value.strip()
    return {"version": text.splitlines()[0] if text else "", **fields}


def build_inputs(
    *,
    version: str,
    info: dict[str, Any],
    artifact: Path,
    target: str | None,
    command: list[str] | None,
    epoch: int,
) -> dict[str, Any]:
    env = os.environ
    data: dict[str, Any] = {
        "format": BUILD_INPUTS_FORMAT,
        "format_version": BUILD_INPUTS_VERSION,
        "artifact": artifact.name,
        "sha256": sha256_file(artifact),
        "version": version,
        "source": {
            "repository": repository_url(),
            "commit": info["sha"],
            "commit_time": _iso(info["time"]),
            "tags": info["tags"],
            "tracked_files_clean": info["clean"],
            "cargo_lock_sha256": hashlib.sha256(_git_bytes("show", "HEAD:Cargo.lock")).hexdigest(),
        },
        "source_date_epoch": epoch,
        "tools": {
            "python": sys.version.split()[0],
            # The gzip of the archives depends on it.
            "zlib": zlib.ZLIB_RUNTIME_VERSION,
            "git": _version_of(["git", "--version"]),
        },
        "host": {"system": platform.system(), "release": platform.release(), "machine": platform.machine()},
    }
    data["build"] = {"command": command}
    if target is not None:
        data["target"] = target
        data["tools"]["rustc"] = _rustc()
        data["tools"]["cargo"] = _version_of(["cargo", "-V"])
        data["build"]["rustflags"] = []
        data["build"]["profile"] = "release"
    if env.get("GITHUB_ACTIONS") == "true":
        server = env.get("GITHUB_SERVER_URL", "https://github.com")
        data["ci"] = {
            "repository": env.get("GITHUB_REPOSITORY"),
            "workflow_ref": env.get("GITHUB_WORKFLOW_REF"),
            "workflow_sha": env.get("GITHUB_WORKFLOW_SHA"),
            "ref": env.get("GITHUB_REF"),
            "event": env.get("GITHUB_EVENT_NAME"),
            "run_id": env.get("GITHUB_RUN_ID"),
            "run_attempt": env.get("GITHUB_RUN_ATTEMPT"),
            "run_url": f"{server}/{env.get('GITHUB_REPOSITORY')}/actions/runs/{env.get('GITHUB_RUN_ID')}",
            "job": env.get("GITHUB_JOB"),
            "runner_os": env.get("RUNNER_OS"),
            "runner_arch": env.get("RUNNER_ARCH"),
            "runner_image": env.get("ImageOS"),
            "runner_image_version": env.get("ImageVersion"),
        }
    return data


# --- the commands --------------------------------------------------------------


def rustflags(target: str) -> list[str]:
    """Flags of a release build: no host paths in the program.

    The workspace and the cargo and rustup homes are written as ".", "/cargo"
    and "/rustup" in panic messages and debug paths. On Windows the C runtime is
    linked statically (no Visual C++ redistributable needed), the program
    keeps only the file name of its PDB, not the path of the build, and the
    linker writes no time (/Brepro).
    """
    home = Path.home()
    cargo_home = os.environ.get("CARGO_HOME") or str(home / ".cargo")
    rustup_home = os.environ.get("RUSTUP_HOME") or str(home / ".rustup")
    flags = [
        f"--remap-path-prefix={REPO_ROOT}=.",
        f"--remap-path-prefix={cargo_home}=/cargo",
        f"--remap-path-prefix={rustup_home}=/rustup",
    ]
    if "windows-msvc" in target:
        flags += ["-C", "target-feature=+crt-static", "-C", "link-arg=/PDBALTPATH:%_PDB%"]
        # The time stamps of the PE header and the GUID of the PDB from a
        # hash of the output, not from the clock.
        flags += ["-C", "link-arg=/Brepro"]
    return flags


def host_paths() -> list[bytes]:
    """Paths of this computer that must not appear in a program."""
    paths = {str(REPO_ROOT), str(Path.home())}
    for name in ("CARGO_HOME", "RUSTUP_HOME", "GITHUB_WORKSPACE", "RUNNER_TEMP"):
        if os.environ.get(name):
            paths.add(os.environ[name])
    needles = set()
    for path in paths:
        if len(path) > 3:
            for variant in (path, path.replace("\\", "/"), path.replace("/", "\\")):
                needles.add(variant.encode("utf-8"))
                needles.add(variant.encode("utf-16-le"))
    return sorted(needles)


def glibc_required(program: bytes) -> str | None:
    """The newest version of glibc that a Linux program names, i.e. the oldest it runs on."""
    # The version names of the symbols it needs (GLIBC_2.34 and so on) are
    # strings ended by a zero byte.
    found = re.finditer(rb"GLIBC_(\d+(?:\.\d+)+)\x00", program)
    versions = {tuple(int(x) for x in m.group(1).split(b".")) for m in found}
    return ".".join(map(str, max(versions))) if versions else None


def check_host_paths(data: bytes, name: str) -> None:
    found = [n for n in host_paths() if n in data]
    if found:
        raise ReleaseError(f"{name} contains paths of the build computer: {found[:3]}")


def command_build(args: argparse.Namespace) -> int:
    version = workspace_version()
    check_tag(version)
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    target = args.target
    command = ["cargo", "build", "--release", "--locked", "-p", ROOT_PACKAGE, "--target", target]
    flags = rustflags(target)
    if not args.no_compile:
        env = dict(os.environ)
        # Separated by 0x1f, so that a path with a space stays one argument;
        # it takes the place of RUSTFLAGS.
        env.pop("RUSTFLAGS", None)
        env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
        print(f"rustflags: {flags}", flush=True)
        print(" ".join(command), flush=True)
        subprocess.run(command, cwd=REPO_ROOT, env=env, check=True)
    exe = PROGRAM + (".exe" if "windows" in target else "")
    target_dir = Path(os.environ.get("CARGO_TARGET_DIR") or REPO_ROOT / "target")
    binary = target_dir / target / "release" / exe
    if not binary.is_file():
        raise ReleaseError(f"no program at {binary}")
    package(version=version, target=target, binary=binary, out_dir=out_dir, command=command, flags=flags)
    return 0


def package(
    *, version: str, target: str, binary: Path, out_dir: Path, command: list[str], flags: list[str]
) -> Path:
    info = commit()
    program = binary.read_bytes()
    check_host_paths(program, binary.name)
    stem = f"openkeito-{version}-{target}"
    entries = [(f"{stem}/{binary.name}", program, 0o755)]
    entries += [(f"{stem}/{doc}", _git_bytes("show", f"HEAD:{doc}"), 0o644) for doc in DOCUMENTS]
    mtime = source_date_epoch(info)
    if "windows" in target:
        archive = out_dir / f"{stem}.zip"
        archive.write_bytes(_zip(entries, mtime))
    else:
        archive = out_dir / f"{stem}.tar.gz"
        archive.write_bytes(_tar_gz(entries, mtime))
    program_sha = hashlib.sha256(program).hexdigest()
    sbom = make_sbom(version=version, info=info, subject=archive.name, target=target, subject_sha256=program_sha)
    _write_json(out_dir / f"{stem}.cdx.json", sbom)
    inputs = build_inputs(
        version=version, info=info, artifact=archive, target=target, command=command, epoch=mtime
    )
    inputs["build"]["rustflags"] = flags
    inputs["program_sha256"] = program_sha
    if "linux-gnu" in target:
        inputs["requires"] = {"glibc": glibc_required(program)}
    _write_json(out_dir / f"{stem}.build.json", inputs)
    print(f"{archive.name}  {inputs['sha256']}")
    print(f"  program {binary.name} {program_sha}, {len(program)} bytes, {len(sbom['components'])} components")
    return archive


def command_source(args: argparse.Namespace) -> int:
    version = workspace_version()
    check_tag(version)
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    info = commit()
    stem = f"openkeito-{version}-source"
    # git archive gives every entry the time of the commit (not
    # SOURCE_DATE_EPOCH) and the modes of tar.umask, fixed here to git's
    # default 0002 so that a setting of the user does not change them. The gzip
    # of Python, with no time in its header, compresses the same with the same
    # zlib (recorded in the build inputs).
    command = ["git", "-c", "tar.umask=0002", "archive", "--format=tar", f"--prefix=openkeito-{version}/", "HEAD"]
    tar = _git_bytes(*command[1:])
    archive = out_dir / f"{stem}.tar.gz"
    archive.write_bytes(_gzip(tar))
    sbom = make_source_sbom(version=version, info=info, subject=archive.name)
    _write_json(out_dir / f"{stem}.cdx.json", sbom)
    inputs = build_inputs(
        version=version, info=info, artifact=archive, target=None, command=command, epoch=info["time"]
    )
    _write_json(out_dir / f"{stem}.build.json", inputs)
    print(f"{archive.name}  {inputs['sha256']}")
    print(f"  {len(sbom['components'])} components (every package of Cargo.lock and fuzz/Cargo.lock)")
    return 0


def listed_files(directory: Path) -> list[Path]:
    return sorted(
        p
        for p in directory.iterdir()
        if p.is_file() and p.name != CHECKSUMS and not p.name.endswith(UNLISTED_SUFFIXES)
    )


def write_checksums(directory: Path) -> Path:
    lines = [f"{sha256_file(p)}  {p.name}\n" for p in listed_files(directory)]
    if not lines:
        raise ReleaseError(f"no files in {directory}")
    path = directory / CHECKSUMS
    path.write_text("".join(lines), encoding="utf-8", newline="\n")
    return path


def verify_checksums(directory: Path) -> list[str]:
    """Problems with SHA256SUMS in `directory` (empty when every sum agrees)."""
    path = directory / CHECKSUMS
    if not path.is_file():
        return [f"no {CHECKSUMS} in {directory}"]
    problems = []
    named = set()
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        match = re.fullmatch(r"([0-9a-f]{64}) [ *](\S+)", line)
        if not match:
            problems.append(f"{CHECKSUMS}:{number}: not '<sha256>  <name>'")
            continue
        digest, name = match.groups()
        named.add(name)
        file = directory / name
        if not file.is_file():
            problems.append(f"{name}: missing")
        elif sha256_file(file) != digest:
            problems.append(f"{name}: SHA-256 differs")
    for file in listed_files(directory):
        if file.name not in named:
            problems.append(f"{file.name}: not in {CHECKSUMS}")
    return problems


def command_checksums(args: argparse.Namespace) -> int:
    directory = Path(args.directory)
    if args.check:
        problems = verify_checksums(directory)
        for problem in problems:
            print(problem, file=sys.stderr)
        if problems:
            return 1
        print(f"{CHECKSUMS}: {len(listed_files(directory))} files OK")
        return 0
    path = write_checksums(directory)
    sys.stdout.write(path.read_text(encoding="utf-8"))
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    build = sub.add_parser("build", help="compile and package openkeito for one target")
    build.add_argument("--target", required=True, help="Rust target triple, e.g. x86_64-unknown-linux-gnu")
    build.add_argument("--out-dir", required=True)
    build.add_argument(
        "--no-compile", action="store_true",
        help="package target/<target>/release/openkeito as it is (built before with the same flags)",
    )
    build.set_defaults(func=command_build)
    source = sub.add_parser("source", help="archive the commit and write the SBOM of Cargo.lock")
    source.add_argument("--out-dir", required=True)
    source.set_defaults(func=command_source)
    sums = sub.add_parser("checksums", help=f"write (or --check) {CHECKSUMS} of a directory")
    sums.add_argument("directory")
    sums.add_argument("--check", action="store_true")
    sums.set_defaults(func=command_checksums)
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except ReleaseError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
