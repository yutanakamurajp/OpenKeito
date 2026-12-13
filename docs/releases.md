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
passed; they are not signed yet. What ties a release to this repository today:

- the attestation of provenance of each file names the tag and the commit it was built from
  (above), signed with a certificate that GitHub's identity token for the workflow run
  stands behind;
- Zenodo archives the source of each published GitHub release under a DOI. Its record
  names the tag (a link to the release), not the commit; the commit is only in the archive
  it keeps, the source at the tag, which can be compared file by file with
  `openkeito-X.Y.Z-source.tar.gz`;
- `git rev-parse 'vX.Y.Z^{commit}'` in a clone of this repository and the commit of the
  attestation must be the same.

The tags `v*` are not yet protected by a ruleset of the repository (a rule that no one can
move or delete them); the maintainer sets one in the settings of the repository. Until
then the attestations, which name the commit, are what shows that a tag still points where
it did when the release was built.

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

1. Tag the release commit (`vX.Y.Z`, annotated or signed) after its CI has passed, and
   push the tag. The workflow `Release` starts on it. Do not create the release with
   `gh release create`: the workflow makes it.
2. The workflow builds the programs on Linux, Windows and macOS, writes the source
   archive, the SBOMs, the build inputs and `SHA256SUMS`, attests them, and puts them on
   a new **draft** release of the tag (or on the release of the tag, if one exists).
3. When it has finished, write the title and the notes of the draft and publish it:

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
