"""The files of a release (scripts/release.py, docs/releases.md)."""

from __future__ import annotations

import gzip
import importlib.util
import io
import re
import shutil
import tarfile
import zipfile
from pathlib import Path

import pytest

pytest.importorskip("tomllib")  # the script needs Python 3.11

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "release.py"


def _load():
    spec = importlib.util.spec_from_file_location("release_script", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


release = _load()

needs_git_and_cargo = pytest.mark.skipif(
    shutil.which("cargo") is None
    or shutil.which("git") is None
    or not (REPO_ROOT / ".git").exists(),
    reason="needs cargo and a git checkout",
)

ENTRIES = [
    ("openkeito-1.2.3-t/openkeito", b"\x7fELF program", 0o755),
    ("openkeito-1.2.3-t/README.md", b"# OpenKeito\n", 0o644),
]


def test_tar_gz_does_not_depend_on_the_time_or_the_order():
    first = release._tar_gz(ENTRIES, 1_700_000_000)
    again = release._tar_gz(list(reversed(ENTRIES)), 1_700_000_000)
    assert first == again
    # No time and no file name in the gzip header.
    assert first[4:8] == b"\0\0\0\0"
    assert first[3] & 0x08 == 0
    with tarfile.open(fileobj=io.BytesIO(first)) as tar:
        members = tar.getmembers()
        assert [m.name for m in members] == sorted(name for name, _, _ in ENTRIES)
        assert {m.mtime for m in members} == {1_700_000_000}
        assert {(m.uid, m.gid, m.uname, m.gname) for m in members} == {(0, 0, "", "")}
        modes = {m.name.rsplit("/", 1)[1]: m.mode for m in members}
        assert modes == {"openkeito": 0o755, "README.md": 0o644}
        assert tar.extractfile("openkeito-1.2.3-t/openkeito").read() == b"\x7fELF program"
    assert release._tar_gz(ENTRIES, 1_700_000_001) != first


def test_zip_does_not_depend_on_the_order_and_keeps_the_modes():
    first = release._zip(ENTRIES, 1_700_000_000)
    assert first == release._zip(list(reversed(ENTRIES)), 1_700_000_000)
    with zipfile.ZipFile(io.BytesIO(first)) as zf:
        infos = zf.infolist()
        assert [i.filename for i in infos] == sorted(name for name, _, _ in ENTRIES)
        assert {i.date_time for i in infos} == {(2023, 11, 14, 22, 13, 20)}
        assert {i.filename.rsplit("/", 1)[1]: (i.external_attr >> 16) & 0o777 for i in infos} == {
            "openkeito": 0o755,
            "README.md": 0o644,
        }


def test_gzip_of_the_same_data_is_the_same():
    data = b"x" * 100_000
    assert release._gzip(data) == release._gzip(data)
    assert gzip.decompress(release._gzip(data)) == data


def test_checksums_are_written_and_checked(tmp_path):
    (tmp_path / "a.tar.gz").write_bytes(b"archive")
    (tmp_path / "a.cdx.json").write_text("{}\n")
    (tmp_path / "x.provenance.sigstore.json").write_text("{}\n")
    path = release.write_checksums(tmp_path)
    lines = path.read_text().splitlines()
    # The format of sha256sum, sorted by name, without the bundles.
    assert [line.split("  ")[1] for line in lines] == ["a.cdx.json", "a.tar.gz"]
    assert all(re.fullmatch(r"[0-9a-f]{64}  \S+", line) for line in lines)
    assert release.verify_checksums(tmp_path) == []
    assert release.main(["checksums", str(tmp_path), "--check"]) == 0

    (tmp_path / "a.tar.gz").write_bytes(b"archivf")
    assert release.verify_checksums(tmp_path) == ["a.tar.gz: SHA-256 differs"]
    (tmp_path / "late.zip").write_bytes(b"zip")
    assert "late.zip: not in SHA256SUMS" in release.verify_checksums(tmp_path)
    (tmp_path / "a.cdx.json").unlink()
    assert "a.cdx.json: missing" in release.verify_checksums(tmp_path)
    assert release.main(["checksums", str(tmp_path), "--check"]) == 1


def test_a_tag_must_name_the_version(monkeypatch):
    monkeypatch.setenv("GITHUB_REF_TYPE", "tag")
    monkeypatch.setenv("GITHUB_REF_NAME", "v1.2.3")
    release.check_tag("1.2.3")
    with pytest.raises(release.ReleaseError, match="does not match"):
        release.check_tag("1.2.4")
    monkeypatch.setenv("GITHUB_REF_TYPE", "branch")
    release.check_tag("1.2.4")


def test_a_program_with_a_path_of_the_build_computer_is_refused():
    release.check_host_paths(b"panicked at ./crates/openkeito-core/src/lib.rs", "openkeito")
    for path in (str(REPO_ROOT), str(Path.home())):
        for data in (path.encode("utf-8"), path.encode("utf-16-le")):
            with pytest.raises(release.ReleaseError, match="paths of the build computer"):
                release.check_host_paths(b"..." + data + b"/src/main.rs", "openkeito")


def test_windows_flags_link_the_runtime_statically_and_drop_the_pdb_path():
    flags = release.rustflags("x86_64-pc-windows-msvc")
    assert f"--remap-path-prefix={REPO_ROOT}=." in flags
    assert "target-feature=+crt-static" in flags
    assert "link-arg=/PDBALTPATH:%_PDB%" in flags
    linux = release.rustflags("x86_64-unknown-linux-gnu")
    assert "target-feature=+crt-static" not in linux


@needs_git_and_cargo
@pytest.mark.parametrize(
    "target", ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
)
def test_sbom_of_the_program(target):
    version = release.workspace_version()
    info = release.commit()
    bom = release.make_sbom(
        version=version, info=info, subject="archive", target=target, subject_sha256="0" * 64
    )
    assert bom["bomFormat"] == "CycloneDX" and bom["specVersion"] == "1.6"
    assert re.fullmatch(r"urn:uuid:[0-9a-f-]{36}", bom["serialNumber"])
    root = bom["metadata"]["component"]
    assert root["bom-ref"] == f"openkeito-cli@{version}"
    assert root["hashes"] == [{"alg": "SHA-256", "content": "0" * 64}]
    assert {"name": "openkeito:target", "value": target} in bom["metadata"]["properties"]
    assert {"name": "openkeito:commit", "value": info["sha"]} in bom["metadata"]["properties"]

    components = {c["bom-ref"]: c for c in bom["components"]}
    assert len(components) == len(bom["components"])
    assert components[f"openkeito-core@{version}"]["scope"] == "required"
    checksums = release._lock_checksums()
    faer = next(c for c in bom["components"] if c["name"] == "faer")
    assert faer["scope"] == "required"
    assert faer["purl"] == f"pkg:cargo/faer@{faer['version']}"
    assert faer["hashes"] == [{"alg": "SHA-256", "content": checksums[("faer", faer["version"])]}]
    # Every crate from crates.io carries its sum from Cargo.lock and a license.
    for component in bom["components"]:
        assert component.get("licenses"), component["name"]
        if "purl" in component:
            assert component["hashes"][0]["content"] == checksums[
                (component["name"], component["version"])
            ]
    # The packages of other platforms are not in it.
    names = {c["name"] for c in bom["components"]}
    assert ("windows-sys" in names) == ("windows" in target)
    # Only the build scripts' packages are "excluded"; the Python bindings and
    # the WebAssembly module are not part of the program.
    assert {c.get("scope") for c in bom["components"]} <= {"required", "excluded"}
    assert not names & {"openkeito-py", "openkeito-wasm", "pyo3", "wasm-bindgen"}

    refs = set(components) | {root["bom-ref"]}
    assert {d["ref"] for d in bom["dependencies"]} == refs
    for dependency in bom["dependencies"]:
        assert set(dependency["dependsOn"]) <= refs
    cli = next(d for d in bom["dependencies"] if d["ref"] == root["bom-ref"])
    assert f"openkeito-core@{version}" in cli["dependsOn"]


@needs_git_and_cargo
def test_sbom_of_the_source_lists_every_package_of_the_lock_files():
    version = release.workspace_version()
    bom = release.make_source_sbom(version=version, info=release.commit(), subject="source")
    import tomllib

    def packages(lock_file):
        lock = tomllib.loads((REPO_ROOT / lock_file).read_text(encoding="utf-8"))
        return {(p["name"], p["version"]) for p in lock["package"]}

    main, fuzz = packages("Cargo.lock"), packages("fuzz/Cargo.lock")
    listed = {(c["name"], c["version"]): c for c in bom["components"]}
    assert set(listed) == main | fuzz
    assert fuzz - main, "the fuzz targets have packages of their own"
    for key, component in listed.items():
        assert "scope" not in component
        locks = [p["value"] for p in component["properties"] if p["name"] == "cargo:lock"]
        assert locks == [f for f, keys in (("Cargo.lock", main), ("fuzz/Cargo.lock", fuzz)) if key in keys]
    root = bom["metadata"]["component"]
    assert root["bom-ref"] == f"openkeito-source@{version}"
    assert root["name"] == "openkeito-source"
    # Every crate of both workspaces is reached from the root.
    top = next(d for d in bom["dependencies"] if d["ref"] == root["bom-ref"])
    assert {f"openkeito-{n}@{version}" for n in ("cli", "core", "model", "py", "wasm", "test-dll")} <= set(
        top["dependsOn"]
    )
    assert any(ref.startswith("openkeito-fuzz@") for ref in top["dependsOn"])
    refs = set(listed_ref for listed_ref in (c["bom-ref"] for c in bom["components"])) | {root["bom-ref"]}
    for dependency in bom["dependencies"]:
        assert dependency["ref"] in refs and set(dependency["dependsOn"]) <= refs


@needs_git_and_cargo
def test_source_archive_has_the_commit_time_and_git_default_modes(tmp_path, monkeypatch):
    # Neither SOURCE_DATE_EPOCH nor a tar.umask of the user changes it.
    monkeypatch.setenv("SOURCE_DATE_EPOCH", "1")
    monkeypatch.setenv("GIT_CONFIG_COUNT", "1")
    monkeypatch.setenv("GIT_CONFIG_KEY_0", "tar.umask")
    monkeypatch.setenv("GIT_CONFIG_VALUE_0", "0077")
    assert release.main(["source", "--out-dir", str(tmp_path)]) == 0
    version = release.workspace_version()
    commit_time = release.commit()["time"]
    with tarfile.open(tmp_path / f"openkeito-{version}-source.tar.gz") as tar:
        files = [m for m in tar.getmembers() if m.isfile()]
        assert {m.mtime for m in files} == {commit_time}
        assert {m.mode for m in files} <= {0o664, 0o775}
    import json

    inputs = json.loads((tmp_path / f"openkeito-{version}-source.build.json").read_text(encoding="utf-8"))
    assert inputs["source_date_epoch"] == commit_time
    assert "tar.umask=0002" in inputs["build"]["command"]
    sbom = json.loads((tmp_path / f"openkeito-{version}-source.cdx.json").read_text(encoding="utf-8"))
    assert sbom["metadata"]["timestamp"] == release._iso(commit_time)


def test_glibc_required_is_the_newest_version_named():
    program = b"\x7fELF...GLIBC_2.2.5\x00libc.so.6\x00GLIBC_2.34\x00GLIBC_2.3.4\x00GLIBC_PRIVATE\x00"
    assert release.glibc_required(program) == "2.34"
    assert release.glibc_required(b"no glibc") is None
