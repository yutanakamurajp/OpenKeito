# Releases and how to verify them

A release of OpenKeito is a tag `vX.Y.Z` of this repository and a GitHub release of that
tag, which Zenodo archives with a DOI. For the releases after 0.30.0, the workflow
[`.github/workflows/release.yml`](../.github/workflows/release.yml) builds files for the
release from the tag and puts them on the GitHub release; this page says what they are and
how to check them. The releases up to 0.30.0 have no such files: only the archive of the
source that GitHub and Zenodo make from the tag.

## The files of a release

For the version `X.Y.Z`:

| File | What it is |
| --- | --- |
| `openkeito-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` | the command `openkeito` for Linux x86-64 (glibc; the oldest version it runs on is in its `.build.json`) |
| `openkeito-X.Y.Z-x86_64-pc-windows-msvc.zip` | the command `openkeito.exe` for Windows x64 (the C runtime linked in) |
| `openkeito-X.Y.Z-aarch64-apple-darwin.tar.gz` | the command `openkeito` for macOS on Apple silicon |
| `openkeito-X.Y.Z-source.tar.gz` | the source at the tag (`git archive`) |
| `openkeito-X.Y.Z-<target>.cdx.json`, `openkeito-X.Y.Z-source.cdx.json` | the SBOM of each archive (CycloneDX 1.6, JSON) |
| `openkeito-X.Y.Z-<target>.build.json`, `openkeito-X.Y.Z-source.build.json` | the build inputs of each archive |
| `SHA256SUMS` | the SHA-256 of every file above |
| `openkeito-X.Y.Z.provenance.sigstore.json` | the attestation of the provenance of every file of `SHA256SUMS` |
| `openkeito-X.Y.Z-SHA256SUMS.provenance.sigstore.json` | the attestation of the provenance of `SHA256SUMS` itself |
| `openkeito-X.Y.Z-<target>.sbom.sigstore.json`, `openkeito-X.Y.Z-source.sbom.sigstore.json` | the attestation of each SBOM for its archive |

An archive of the command holds the program, `README.md`, `LICENSE-MIT`,
`LICENSE-APACHE` and `THIRD-PARTY-LICENSES` in a folder `openkeito-X.Y.Z-<target>/`. The
command is built with its default features: the control DLLs (feature `dll`) are not in it,
and the Python package is not among the files (it is built from the source, as
[python.md](python.md) says).

The Linux program is built on GitHub's `ubuntu-latest` runner and needs the glibc of that
system or an older one down to the version that `requires.glibc` of its `.build.json`
names (2.35 for a build on Ubuntu 26.04 when the workflow was added; a build on another
system can need another version). The runner images behind `ubuntu-latest`,
`windows-latest` and `macos-latest` change over time; `ci.runner_image` and
`ci.runner_image_version` of the build inputs say which one built a release.

The programs for macOS and Windows are not signed with a code-signing certificate. macOS
refuses to start a downloaded program that is not signed (Gatekeeper): after checking the
download as below, remove the mark of the download with
`xattr -d com.apple.quarantine openkeito`. Windows may warn about a program from the
Internet (SmartScreen) before it runs the first time. The attestations below, not a
signature of the program, show where these files come from.

## Checking a download against SHA256SUMS

Download `SHA256SUMS` with the files and, in their folder:

```sh
sha256sum --check --ignore-missing SHA256SUMS                                  # Linux
grep openkeito-X.Y.Z-aarch64-apple-darwin.tar.gz SHA256SUMS | shasum -a 256 --check  # macOS
```

Each file checked prints `OK`. In PowerShell, compare one file by hand:

```powershell
(Get-FileHash openkeito-X.Y.Z-x86_64-pc-windows-msvc.zip -Algorithm SHA256).Hash.ToLower()
Select-String x86_64-pc-windows-msvc.zip SHA256SUMS
```

A matching sum shows that the file is the one listed; it does not show who made the list.
That is what the attestations below show.

## Checking where a file comes from

The workflow signs an attestation of provenance ([SLSA](https://slsa.dev/spec/v1.0/provenance)
v1, through [Sigstore](https://www.sigstore.dev/)) for every file of `SHA256SUMS`. The
certificate of the signature is issued for the workflow run and names the repository, the
workflow file, the tag and the commit; the workflow cannot write these itself. With the
[GitHub CLI](https://cli.github.com/):

```sh
gh attestation verify openkeito-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz \
  --repo yutanakamurajp/OpenKeito \
  --signer-workflow yutanakamurajp/OpenKeito/.github/workflows/release.yml \
  --source-ref refs/tags/vX.Y.Z \
  --deny-self-hosted-runners
```

It fails unless the file was attested by `release.yml` of this repository, run on the tag
`vX.Y.Z` on a GitHub-hosted runner. To see the commit it was built from, add
`--format json --jq '.[].verificationResult.signature.certificate.sourceRepositoryDigest'`,
and compare it with the commit of the tag in a clone:

```sh
git rev-parse 'vX.Y.Z^{commit}'
```

`--source-digest <commit>` makes `gh attestation verify` require that commit.

The SBOM of an archive is attested for that archive:

```sh
gh attestation verify openkeito-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz \
  --repo yutanakamurajp/OpenKeito \
  --signer-workflow yutanakamurajp/OpenKeito/.github/workflows/release.yml \
  --source-ref refs/tags/vX.Y.Z \
  --predicate-type https://cyclonedx.org/bom
```

### Without the attestation API

The bundles (`*.sigstore.json`) on the release hold the same attestations, so a file can be
verified from them, also after years and without access to the attestations of GitHub. Pass
the bundle with `--bundle`:

```sh
gh attestation verify openkeito-X.Y.Z-source.tar.gz \
  --bundle openkeito-X.Y.Z.provenance.sigstore.json \
  --repo yutanakamurajp/OpenKeito \
  --signer-workflow yutanakamurajp/OpenKeito/.github/workflows/release.yml \
  --source-ref refs/tags/vX.Y.Z
```

On a computer without a network, add `--custom-trusted-root trusted_root.jsonl`, a file
written with `gh attestation trusted-root > trusted_root.jsonl` on a computer with one; keep
it with the downloads.

## Reading the SBOM

`openkeito-X.Y.Z-<target>.cdx.json` lists the Rust packages from which the program of that
target is built, as `cargo tree -p openkeito-cli --target <target>` resolves them with the
default features and `Cargo.lock`:

- `metadata.component` is the program: its version, its license and, in `hashes`, the
  SHA-256 of the program itself (not of the archive). `metadata.properties` names the
  archive, the commit and the target.
- Each entry of `components` is a package with its `version`, its license (`licenses`, an
  SPDX expression from its manifest), the SHA-256 of its crate as `Cargo.lock` records it
  (`hashes`; the crates of this repository have none), its `purl` for crates.io and its
  repository. `scope` is `required` for a package that is compiled into the program or
  generates its code (a procedural macro, marked by the property `cargo:proc-macro`), and
  `excluded` for one that only a build script uses.
- `dependencies` gives, for each package, the packages it depends on.

The SBOM of the source, `openkeito-X.Y.Z-source.cdx.json`, lists every package of
`Cargo.lock` and of `fuzz/Cargo.lock` (the fuzz targets, a workspace of their own), for
every platform, without `scope`; the property `cargo:lock` names the lock files that hold
each package. Its `metadata.component` is the source (`openkeito-source`), which depends
on every crate of both workspaces (the command, the solver, the model, the Python module,
the WebAssembly module, the test DLL and the fuzz targets). The Python packages that
`pyproject.toml` names are resolved when the package is installed and are not in it.

For example, with [jq](https://jqlang.org/), the packages and their licenses, and the
packages under each license:

```sh
jq -r '.components[] | [.name, .version, .scope, .licenses[0].expression] | @tsv' \
  openkeito-X.Y.Z-x86_64-unknown-linux-gnu.cdx.json
jq -r '[.components[] | .licenses[0].expression] | group_by(.) | map("\(length)\t\(.[0])")[]' \
  openkeito-X.Y.Z-x86_64-unknown-linux-gnu.cdx.json
```

`THIRD-PARTY-LICENSES` in each archive gives the same licenses with the authors.

## Build inputs and building again

`openkeito-X.Y.Z-<target>.build.json` records what the archive was built from and with:

| Field | Content |
| --- | --- |
| `sha256`, `program_sha256` | the SHA-256 of the archive and of the program in it |
| `source` | the repository, the commit, its time, the tags on it, whether the tracked files were unchanged, the SHA-256 of `Cargo.lock` |
| `source_date_epoch` | the time written into every entry of the archive (the time of the commit) |
| `tools` | `rustc -vV` (version, commit hash, LLVM version, host), `cargo -V`, Python, the zlib that compressed the archive, git |
| `build` | the command (`cargo build --release --locked -p openkeito-cli --target <target>`, or `git archive` for the source), the flags of rustc, the profile |
| `requires` | for Linux, the oldest glibc the program runs on (the newest symbol version it names) |
| `ci` | the workflow, its run, attempt and job, the runner image and its version |
| `host` | the system the build ran on |

The flags remove the paths of the build computer from the program
(`--remap-path-prefix`); on Windows they also link the C runtime statically, keep only the
name of the PDB and let the linker write no time (`/Brepro`). The script refuses a program
that still contains the path of the checkout or of the home folder.

The same commands build the files on a computer of one's own, with Python 3.11 or later
and the Rust toolchain that `tools.rustc` names:

```sh
git clone https://github.com/yutanakamurajp/OpenKeito.git && cd OpenKeito
git checkout vX.Y.Z
rustup override set <version of tools.rustc>   # this folder builds with that toolchain
rustup target add <target>
python scripts/release.py build --target <target> --out-dir dist
python scripts/release.py source --out-dir dist
python scripts/release.py checksums dist
```

The archives are written the same way on every computer: the entries in sorted order, with
the time of the commit, owner 0 and fixed modes, and a gzip header without a time; the
documents are read from the commit, not from the working tree. The archive of a program
takes the time from `SOURCE_DATE_EPOCH` when it is set; the archive of the source always
has the time of the commit (`git archive` writes it), with the modes of git's default
`tar.umask` (0002) whatever the user's git configuration says. The gzip compression is
that of the zlib Python uses (`tools.zlib`): the tar inside is the same with any zlib, the
compressed bytes only with the same zlib (1.3.1 for every build below; a Python built with
another zlib, such as zlib-ng, can compress differently). What was checked when the
workflow was added (the sources of 0.30.0, rustc 1.100):

- the archive of the source and its SBOM came out the same to the byte on Windows (git
  2.49) and on Linux (git 2.53), and the SBOM of the Linux program the same whether it was
  written on Windows or on Linux;
- the Linux program, its archive and its SBOM came out the same to the byte from two clones
  in different folders (Ubuntu on WSL), and the Windows program and its archive the same
  from two builds in empty target folders and from a third folder.

Programs built on other computers, with another version of the toolchain or of the linker
and system libraries, can differ, and building the release again on a runner of GitHub has
not been compared yet: the provenance of a release rests on the attestations, not on
building it again. The build inputs (`.build.json`) differ between builds in different
folders, since the flags name the folder.

## Tags and their authenticity

The tags are annotated tags, made by the maintainer after the CI of the release commit has
passed; they are not signed yet. The workflow `Release` checks that before it builds
anything: its job `verify` refuses a tag whose commit is not on `main` or has not passed
the ten checks ([Making a release](#making-a-release-for-the-maintainer)). What ties a
release to this repository today:

- the attestation of provenance of each file names the tag and the commit it was built from
  (above), signed with a certificate that GitHub's identity token for the workflow run
  stands behind;
- Zenodo archives the source of each published GitHub release under a DOI. Its record
  names the tag (a link to the release), not the commit; the commit is only in the archive
  it keeps, the source at the tag, which can be compared file by file with
  `openkeito-X.Y.Z-source.tar.gz`;
- `git rev-parse 'vX.Y.Z^{commit}'` in a clone of this repository and the commit of the
  attestation must be the same.

Since 2026-12-16 a ruleset of the repository protects the tags `v*`: no one can delete
one or move it to another commit, the maintainer included
([Protection of `main` and the tags](#protection-of-main-and-the-tags)). The attestations,
which name the commit, still show independently that a tag points where it did when the
release was built, also for the tags made before that date.

### What each part guarantees

| What | Guaranteed by | What it shows |
| --- | --- | --- |
| A file was built by `release.yml` of this repository, on the tag and commit it names, on a GitHub-hosted runner | the attestations (Sigstore, SLSA provenance) | where and from what the file was built; nothing about the history of the commit |
| The commit is on `main` and the ten checks of `ci.yml` passed on that exact commit | the job `verify` of `release.yml`, which runs before any file is built | that the release was not made from a branch or from a commit that the CI has not tested |
| `main` cannot be rewritten or deleted, and its head has passed the ten checks | the ruleset `main` | that "on `main`" stays true once it is true |
| A tag `v*` cannot be moved or deleted | the ruleset `release tags` | that the tag names the commit the files were built from, for good |
| The maintainer made the tag | not yet (the tags are not signed) | see [Signing the tags](#signing-the-tags-open) |

The job `verify` runs from the `release.yml` of the tagged commit itself, so it guards
against mistakes, not against someone with write access to the repository, who today is the
maintainer alone; the attestations alone do not show that a commit is on `main` either. To
check a release independently, confirm that the commit of its attestation is on `main`
(in a clone):

```sh
git fetch origin main
git merge-base --is-ancestor "$(git rev-parse 'vX.Y.Z^{commit}')" origin/main && echo "on main"
```

### Signing the tags (open)

Signed tags would let `git tag -v vX.Y.Z` show that the maintainer made the tag, without
GitHub. The ways that git supports, and what each asks of the maintainer:

| | What the maintainer does once | At each release | How others verify |
| --- | --- | --- | --- |
| SSH key | make a signing key (`ssh-keygen -t ed25519`), keep it safe; add it to the GitHub account as a *signing key*; set `gpg.format ssh` and `user.signingkey`; publish the public key in a file of allowed signers in the repository | `git tag -s vX.Y.Z -m "OpenKeito vX.Y.Z"` | `git -c gpg.ssh.allowedSignersFile=<file> tag -v vX.Y.Z`; GitHub shows the tag as verified |
| OpenPGP (GPG) key | make a key (`gpg --quick-gen-key`, ed25519) with an expiry date, keep a revocation certificate and a backup; add the public key to the GitHub account; publish its fingerprint (for example in SECURITY.md); set `user.signingkey` | `git tag -s vX.Y.Z -m "OpenKeito vX.Y.Z"`; renew the expiry in time | import the public key, check its fingerprint, `git tag -v vX.Y.Z`; GitHub shows the tag as verified |
| gitsign (Sigstore, no key to keep) | install gitsign; set `gpg.format x509` and `gpg.x509.program gitsign` | `git tag -s ...` opens a sign-in in the browser; the certificate names the e-mail address of the account used, and that address is written into Sigstore's public transparency log | `gitsign verify-tag` with that identity and its issuer; GitHub does not show such a tag as verified |

A key must be kept as long as the tags made with it should be checked; when one is lost or
replaced, the published public key or fingerprint says from which tag on the new one is
used. None of this changes the release workflow: it runs on the tag either way.

## Making a release (for the maintainer)

Before step 1, prepare the release commit:

- Take the commits since the last tag and choose the next version. While the version is
  0.y.z, a breaking change or a `feat` raises y, and a `fix` or a `perf` raises z.
- Update `version` in `[workspace.package]` of `Cargo.toml` (the single source of the
  version; every crate inherits it) and, with it, the `version` of the three workspace
  crates in `[workspace.dependencies]`. Refresh `Cargo.lock` with `cargo check`, and
  `fuzz/Cargo.lock` with `cargo metadata --manifest-path fuzz/Cargo.toml --format-version 1`.
- Add a section at the top of `CHANGELOG.md`, and set `version` and `date-released` in
  `CITATION.cff`.
- Build the browser page (`node web/build.mjs`) and write its number of files and its size into
  `web/README.md` ("Cloudflare Pages"), when they have changed.
- Commit it as `chore(release): X.Y.Z`. The annotated tag `vX.Y.Z` is made in step 2, on
  this commit once it is the head of `main`.

1. Push the release commit to a branch of its own, not to `main`:

   ```sh
   git push origin <commit>:refs/heads/release/vX.Y.Z
   ```

   The workflow `CI` runs on it. Wait until its ten jobs (the
   [required checks](#protection-of-main-and-the-tags)) have passed. If one fails, fix it
   on that branch (a new commit, or the commit made again and the branch force-pushed);
   `main` is not touched. When all ten have passed on the commit, move `main` to it, which
   is a fast-forward to the same commit:

   ```sh
   git push origin release/vX.Y.Z:main
   git push origin --delete release/vX.Y.Z
   ```

   The ruleset of `main` accepts the push because the commit has passed the checks on the
   other branch; a commit whose checks have not passed is refused.
2. Tag the release commit (`vX.Y.Z`, annotated or signed), now the head of `main`, and
   push the tag. The workflow `Release` starts on it. Do not create the release with
   `gh release create`: the workflow makes it. Before pushing, the same check that the
   workflow makes can be run on a computer of one's own (it needs Python 3.11 or later, the
   full history and `origin/main` up to date):

   ```sh
   git fetch origin main
   python scripts/verify_release_ref.py --tag vX.Y.Z --sha "$(git rev-parse 'vX.Y.Z^{commit}')" \
     --repo yutanakamurajp/OpenKeito
   ```
3. The job `verify` of the workflow runs first and, if it fails, nothing is built. It checks
   that the tag is `vX.Y.Z` and the version agrees in `Cargo.toml` (the workspace and its
   crates), `CITATION.cff` and `CHANGELOG.md`; that the commit is an ancestor of `main`;
   that the ruleset of `main` still requires the ten checks from GitHub Actions; and that
   each of the ten has completed with `success` in a run of `ci.yml` (a push or a manual
   run, not a pull request) on exactly this commit, which the run on `release/vX.Y.Z`
   provides. It does not wait for runs that are still going, and a check that failed,
   skipped or was cancelled does not count; a failure beside a success (a re-run) is only
   listed in the summary of the job. If it fails, the summary says which check is missing:
   get the CI to pass for the commit on `main`, then start the workflow again on the tag
   with `gh workflow run Release --ref vX.Y.Z`. There is no way to skip it.
4. The workflow builds the programs on Linux, Windows and macOS, writes the source
   archive, the SBOMs, the build inputs and `SHA256SUMS`, attests them, and puts them on
   a new **draft** release of the tag (or on the release of the tag, if one exists).
5. When it has finished, write the title and the notes of the draft and publish it:

   ```sh
   gh release edit vX.Y.Z --draft=false --title "OpenKeito vX.Y.Z (...)" --notes-file notes.md
   ```

   Zenodo archives a release when it is published, so the DOI of the version appears
   after this step, not when the tag is pushed.

`gh release create vX.Y.Z` after the workflow has made the draft would make a second
release of the same tag, without the files, and Zenodo would archive that one. If it
happens, delete the release without files and publish the draft. A release published
before the workflow has finished gets the files when it finishes; with immutable releases
switched on in the settings of the repository, files can no longer be added after
publishing, so publish only once the workflow has put them on the draft. The workflow can
be started again on a tag by hand (`gh workflow run Release --ref vX.Y.Z`); it then
builds and attests again and replaces the files of the release.

## Protection of `main` and the tags

Two rulesets of the repository (Settings → Rules → Rulesets) protect what a release rests
on. They have been active since 2026-12-16.

| Ruleset | Applies to | Rules | Bypass |
| --- | --- | --- | --- |
| `main` | the default branch, `main` | no deletion; no force-push (non-fast-forward); the required status checks below | Repository admin, only when merging a pull request |
| `release tags` | the tags `refs/tags/v*` | no deletion; no update (a tag cannot be moved to another commit) | none |

The required status checks are the ten jobs of the workflow `CI`
([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)), each required from GitHub
Actions, so that no other app or commit status of the same name can stand in for it:

- `test (ubuntu-latest)`, `test (windows-latest)`, `test (macos-latest)`
- `msrv`, `licenses`, `wasm`
- `python (ubuntu-latest, 3.11)`, `python (windows-latest, 3.11)`,
  `python (macos-latest, 3.11)`, `python (ubuntu-latest, 3.10)`

The ruleset of the tags does not restrict who creates a tag: whoever can write to the
repository can make a `v*` tag on any commit, and today that is the maintainer alone. The
job `verify` of the workflow `Release` is what refuses a tag that is not on `main` or
that the CI has not passed. A rule that restricts the creation of the tags (with the
Repository admin role as its bypass) is added when more people get write access.

A commit can become the head of `main` only when these have passed on it, on `main` or on
another branch (as in [Making a release](#making-a-release-for-the-maintainer)). The checks
need not have run against the latest `main`: the push of a release is a fast-forward
anyway. No pull request is required; contributors without write access open one as
before, and it is merged once the checks have passed.

The names of the checks come from the jobs and their matrix: changing a job's name, an
operating system or a Python version in `ci.yml` changes them, and `main` then waits for a
check that never comes. A change of the matrix therefore changes the list of the ruleset
`main`, and this page, in the same step. The list is also `REQUIRED_CHECKS` in
`scripts/verify_release_ref.py`, which the job `verify` uses; a test compares it with
`ci.yml` and with this page, so a change of the matrix changes all of them.

The bypass is for emergencies only, and a normal release never uses it:

1. It may be used for a fix of a serious defect or a vulnerability of the published
   version when the ten checks cannot be waited for, or when a correct change cannot get
   through because of the CI itself (runners down, a check that GitHub does not deliver).
2. The fix goes on a branch, into a pull request, which the maintainer merges with the
   bypass (in the page of the pull request, or `gh pr merge --admin`). A direct push to
   `main` is refused even for the maintainer. Only when a force-push or a deletion is
   unavoidable (for example a tag pushed by mistake, which the ruleset of the tags does
   not let anyone delete) is the ruleset switched to `disabled` for that one step and
   switched back to `active` right after it.
3. The pull request (or an issue opened right after) says why and which checks did not
   pass. The CI is then run again on `main` (`gh workflow run CI --ref main`), and no tag
   is made until it has passed.
   The job `verify` of the workflow `Release` does not bypass anything and has no switch:
   a commit that came in this way gets a tag only after the CI has passed on `main`, and a
   tag made too early is stopped by it before any file or attestation exists.
