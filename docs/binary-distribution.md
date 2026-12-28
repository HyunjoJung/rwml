# Binary distribution and artifact verification

[Back to README](../README.md) · [npm release guide](npm-release.md) · [Validation](validation.md) · [Compatibility](compatibility.md)

This document describes how `rwml`, `rwml-fonts`, `rwml-wasm`, and native `rwml`
CLI binary candidates are packaged, verified, and distributed, and how
consumers can check artifact integrity after downloading or installing them.

## Distribution channels at a glance

| Channel | Package / artifact | Published on tags? | Integrity & provenance |
|---|---|---|---|
| **crates.io** | `rwml` (`0.2.0`), `rwml-fonts` (`0.2.0`) | Yes (`v*` via `.github/workflows/release.yml`) | Exact `.crate` archives also attached to the GitHub Release with SHA-256 digests in `rwml-release-manifest.json` |
| **GitHub Releases** | Source `.crate` archives, CycloneDX 1.5 SBOM, release manifest, and verification reports | Yes (`v*` via `.github/workflows/release.yml`) | SHA-256 digests recorded in `rwml-release-manifest.json` (`rwml.release-manifest.v1`) |
| **npm** | `rwml-wasm` (`0.2.0`) | Yes (`v*` and `wasm-v*` via `.github/workflows/wasm-package-release.yml`) | OIDC Trusted Publishing (no long-lived token) + SLSA Provenance v1 (`npm audit signatures`) |
| **GitHub Actions CI artifacts** | Unsigned native CLI binary candidates (`linux-x64`, `windows-x64`, `macos-arm64`) | **No** — CI verification artifacts only (`.github/workflows/binary-candidate.yml`, 14-day retention) | Per-archive `.zip.sha256`, `candidate.json`, and `.verification.json` (`publication: "not_published"`) |

> **Current status of prebuilt native binaries:** GitHub Releases currently
> attach the verified `.crate` source packages, CycloneDX SBOM, release
> manifest, and validation reports — **not** prebuilt native executables.
> Prebuilt native CLI binaries are built and verified as unsigned CI candidate
> artifacts by `.github/workflows/binary-candidate.yml`. For production native
> CLI installs today, build from crates.io with `cargo install rwml --version =0.2.0 --locked`.

## Multi-package identity alignment

`scripts/check_release_identity.py` enforces version, dependency-graph,
lockfile, MSRV, and `CHANGELOG.md` alignment against
`scripts/package-identities.json` across every workflow:

- `Cargo.toml` (`rwml`, core MSRV `1.88`, `render` MSRV `1.92`),
  `rwml-fonts/Cargo.toml` (`rwml-fonts`, MSRV `1.74`),
  `bindings/wasm/Cargo.toml` (`rwml-wasm`, `publish = false`, MSRV `1.88`), and
  `bindings/wasm/npm/package.json` (`rwml-wasm`) must share the exact same
  SemVer release version.
- `wasm-bindgen` is pinned to `=0.2.126` across `Cargo.lock`,
  `bindings/wasm/Cargo.lock`, and `fuzz/Cargo.lock`.
- `CHANGELOG.md` must contain one dated `## [<version>] - YYYY-MM-DD` heading
  and matching comparison links before release workflows run.

## Native binary candidates (`.github/workflows/binary-candidate.yml`)

The `Native binary candidates` workflow runs on pushes to `main`, relevant pull
requests, and manual `workflow_dispatch`. It builds, packages, and smokes
native `rwml` CLI executables on three native hosts (cross-compilation is
explicitly rejected by `scripts/binary_candidate.py`):

| Platform ID | Rust target | GitHub Actions runner | Binary path inside zip | Expected binary header |
|---|---|---|---|---|
| `linux-x64` | `x86_64-unknown-linux-gnu` | `ubuntu-24.04` | `bin/rwml` | 64-bit little-endian ELF (`x86_64`) |
| `windows-x64` | `x86_64-pc-windows-msvc` | `windows-latest` | `bin/rwml.exe` | PE/COFF `x86_64` (`0x8664`) |
| `macos-arm64` | `aarch64-apple-darwin` | `macos-latest` | `bin/rwml` | 64-bit Mach-O ARM64 (`0x0100000C`) |

### Build, archive, and smoke contract

Each matrix job checks out the exact commit SHA with pinned Rust `1.92.0` and
runs `python scripts/binary_candidate.py build`:

1. **Clean source snapshot:** exports the exact `HEAD` commit via `git archive`
   (refusing dirty checkouts or inherited `RUSTFLAGS`/`RUSTC` wrapper env vars)
   and builds `cargo +1.92.0 build --release --locked --target <target> --bin rwml`.
2. **Bounded archive layout:** writes
   `rwml-<version>-candidate-<git_sha>-<platform>.zip` containing exactly five
   regular, unencrypted files under `<stem>/`:
   - `bin/rwml` (or `bin/rwml.exe`, mode `0755`, max 32 MiB)
   - `LICENSE`, `THIRD_PARTY_LICENSES.md`, `README.txt` (mode `0644`, max 512 KiB each)
   - `candidate.json` (`schema: "rwml.binary-candidate.v1"`, recording commit
     SHA, git tree SHA, source archive SHA-256, `Cargo.toml`/`Cargo.lock`
     SHA-256, compiler version, host metadata, and per-file SHA-256/byte/mode
     records)
   - Archive limits: <= 64 MiB compressed, <= 96 MiB expanded, <= 16 members,
     no symlinks, no path traversal, no case-colliding names.
3. **Unpacked native smoke (`scripts/binary_smoke.py`):** unpacks the verified
   zip into a fresh directory and runs bounded child processes against a
   synthetic `.docx` fixture, checking `--help`, invalid usage exit code `64`,
   `extract`, `diagnose` JSON, `convert md`, `convert html`, and `to-docx`
   roundtrip without mutating the input file.
4. **Retained CI artifacts (14 days):** uploads
   `binary-candidate-<sha>-<platform>-<attempt>` containing the `.zip`,
   `.zip.sha256`, and `.verification.json`
   (`schema: "rwml.binary-candidate-verification.v1"`,
   `publication: "not_published"`).

### Verifying a downloaded binary candidate archive locally

```sh
# 1. Verify the outer archive SHA-256
sha256sum --check rwml-0.2.0-candidate-<sha>-linux-x64.zip.sha256

# 2. Validate archive envelope, member hashes/modes, native header, and metadata
python3 scripts/binary_candidate.py verify \
  rwml-0.2.0-candidate-<sha>-linux-x64.zip \
  --expected-sha <40-hex-git-sha> \
  --platform linux-x64 \
  --expected-sha256 <64-hex-archive-sha256>
```

## crates.io and GitHub Release verification

### Release packaging and publication pipeline (`.github/workflows/release.yml`)

Tag pushes (`v<version>`) pointing to an ancestor of protected `origin/main`
run a multi-stage workflow:

1. **`verify` job:** runs `cargo audit`, `check_workflow_policy.py`,
   `check_release_identity.py`, `public_hygiene_audit.py`, Python unit tests,
   `semver_check.py`, `fmt`/`clippy`/test/doc matrix across feature sets,
   LibreOffice render validation (`--recall-min 0.97 --min-mean-recall 0.90 --max-skipped 0 --verify-oracle`),
   legacy `.doc` extraction benchmarks against Apache POI and LibreOffice,
   diagnose performance/RSS checks, CycloneDX 1.5 SBOM generation
   (`scripts/generate-sbom.py`), `check_core_package.py` (`rwml.core-package-gate.v1`:
   archive <= 2 MiB, unpacked <= 10 MiB, <= 160 files, MSRV `1.88`, exact
   allowed dependency/feature sets, no dev/corpus/docs/scripts subtrees), and
   isolated crate distribution smoke (`scripts/smoke_crate_distribution.py`).
   Exact-SHA `CI` and `CodeQL` push runs are required before publication.
2. **`publish` job (`environment: crates-io`):** publishes `rwml-fonts` first
   via `scripts/publish_crate.py` and waits for live crates.io visibility
   (`--wait-visible`), then packages and publishes `rwml`, verifies live
   crates.io consumption with `scripts/smoke_crate_distribution.py --registry-version <version>`
   and `https://docs.rs/rwml/<version>/rwml/`, and attaches the verified assets
   to the GitHub Release.

### GitHub Release assets

Each `v<version>` GitHub Release includes eight files:

| Asset | Purpose |
|---|---|
| `rwml-<version>.crate` | Exact source crate published to crates.io |
| `rwml-fonts-<version>.crate` | Exact bundled-font dependency crate published to crates.io |
| `rwml-sbom.cdx.json` | Deterministic CycloneDX 1.5 JSON SBOM covering `Cargo.toml` and `bindings/wasm/Cargo.toml` (`scripts/generate-sbom.py`) |
| `rwml-release-manifest.json` | Strict revision-bound manifest (`rwml.release-manifest.v1`) with `git_rev`, `release_policy: "public-release"`, embedded gate summaries, and per-artifact byte sizes + SHA-256 digests |
| `public-hygiene.json` | Static hygiene audit report (`scripts/public_hygiene_audit.py --json`) |
| `render-validation.json` | 21-document LibreOffice render validation report |
| `extract-benchmark.json` | Legacy `.doc` Apache POI / LibreOffice extraction benchmark report |
| `release-performance-diagnose.json` | Release-mode wall-time and Peak RSS diagnose report |

### Verifying GitHub Release assets and `.crate` archives

Download the release bundle and check every asset's byte length and SHA-256
digest against `rwml-release-manifest.json`:

```sh
gh release download v0.2.0 --repo HyunjoJung/rwml --dir target/verify-release

python3 - <<'PY'
import hashlib, json
from pathlib import Path

root = Path("target/verify-release")
manifest = json.loads((root / "rwml-release-manifest.json").read_text(encoding="utf-8"))
assert manifest["schema"] == "rwml.release-manifest.v1"
assert manifest["version"] == "0.2.0"

for item in manifest["artifacts"]:
    asset = root / item["name"]
    data = asset.read_bytes()
    assert len(data) == item["bytes"], f"size mismatch: {item['name']}"
    actual = hashlib.sha256(data).hexdigest()
    assert actual == item["sha256"], f"sha256 mismatch: {item['name']}"
    print(f"OK  {item['name']}  {actual}")
PY
```

From a repository checkout, you can also re-run the core crate gate, archive
hygiene scan, and crates.io download comparison:

```sh
python3 scripts/check_core_package.py target/verify-release/rwml-0.2.0.crate
python3 scripts/public_hygiene_audit.py \
  --archive target/verify-release/rwml-0.2.0.crate \
  --archive target/verify-release/rwml-fonts-0.2.0.crate

# Optional: compare the GitHub Release .crate SHA-256 with crates.io
curl -fsSL https://static.crates.io/crates/rwml/rwml-0.2.0.crate -o target/verify-release/crates-io-rwml-0.2.0.crate
sha256sum target/verify-release/rwml-0.2.0.crate target/verify-release/crates-io-rwml-0.2.0.crate
```

Inspect the deterministic CycloneDX 1.5 SBOM (`bomFormat: "CycloneDX"`,
`specVersion: "1.5"`, `metadata.component.name: "rwml-distribution"`):

```sh
python3 - <<'PY'
import json
from pathlib import Path

sbom = json.loads(Path("target/verify-release/rwml-sbom.cdx.json").read_text(encoding="utf-8"))
assert sbom["bomFormat"] == "CycloneDX"
assert sbom["specVersion"] == "1.5"
print("SBOM root:", sbom["metadata"]["component"]["purl"])
print("Components:", len(sbom["components"]))
PY
```

## npm `rwml-wasm` OIDC Trusted Publishing and SLSA Provenance v1

`rwml-wasm` is published exclusively through `.github/workflows/wasm-package-release.yml`
using **npm OIDC Trusted Publishing** (zero long-lived npm tokens or repository
secrets):

- **Protected environment:** `npm-rwml-wasm` (`permissions: { contents: read, id-token: write }`),
  gated to `push` on `v<version>` or `wasm-v<version>` tags on `origin/main`
  with passing exact-SHA `CI` and `CodeQL` push runs.
- **Immutable handoff:** `verify` builds the `.tgz` tarball offline, runs
  Node/TypeScript/Chromium consumer tests, bundle/CSP gates
  (`scripts/check_wasm_package.py`), archive hygiene, and CycloneDX SBOM
  generation (`rwml-wasm-sbom.cdx.json`). `publish` downloads that exact
  artifact (`digest-mismatch: error`), re-checks its SHA-256, and publishes
  with `--provenance --access public --ignore-scripts`.
- **Automated post-publish audit:** `publish` polls npm for metadata visibility,
  installs `rwml-wasm@<version>` in a clean directory, runs
  `npm audit signatures --json --include-attestations`, and validates every
  provenance field with `scripts/check_npm_registry_evidence.py`.

### Verifying `rwml-wasm` provenance locally

Check registry metadata and SLSA Provenance v1 predicate type before or after
installing:

```sh
npm view rwml-wasm@0.2.0 \
  version dist.shasum dist.integrity repository.url dist.attestations --json
```

Expected fields include:
- `repository.url`: `"git+https://github.com/HyunjoJung/rwml.git"`
- `dist.attestations.provenance.predicateType`: `"https://slsa.dev/provenance/v1"`

Verify cryptographic signatures and attestations in a consumer project (requires
npm 9.5+ / Node 20+; npm 11.5.1+ recommended):

```sh
mkdir rwml-wasm-verify && cd rwml-wasm-verify
npm init --yes
npm install --ignore-scripts rwml-wasm@0.2.0
npm audit signatures
```

To inspect the full decoded in-toto DSSE statements (matching what
`scripts/check_npm_registry_evidence.py` enforces in CI), run:

```sh
npm audit signatures --json --include-attestations > registry-signatures.json
```

The verified SLSA Provenance v1 statement binds:
- **Subject:** `pkg:npm/rwml-wasm@<version>` with exact `sha512` digest of the
  published `.tgz`
- **Build type:** `https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1`
- **Builder:** `https://github.com/actions/runner/github-hosted`
- **Source workflow:** repository `https://github.com/HyunjoJung/rwml`, path
  `.github/workflows/wasm-package-release.yml`, tag ref `refs/tags/v<version>`
  or `refs/tags/wasm-v<version>`, `event_name: "push"`, and exact 40-character
  `gitCommit` digest.

See [docs/npm-release.md](npm-release.md) for the full offline build,
rehearsal, and publication workflow.

## Post-install local smoke verification

### `rwml` CLI smoke

After installing from crates.io (`cargo install rwml --version =0.2.0 --locked`)
or unpacking a verified binary candidate:

```sh
# 1. Version and usage contract
rwml --version
rwml --help

# 2. Text extraction, diagnostics JSON, Markdown/HTML conversion, and DOCX roundtrip
rwml extract corpus/public/synthetic/comments.docx
rwml diagnose corpus/public/synthetic/comments.docx
rwml convert corpus/public/synthetic/comments.docx md
rwml convert corpus/public/synthetic/comments.docx html
rwml to-docx corpus/public/synthetic/comments.docx target/smoke-roundtrip.docx
rwml extract target/smoke-roundtrip.docx
```

Confirm that `rwml diagnose` emits valid JSON with `"schema_version": 1`,
`"format": "docx"`, `"edit": {"package_preserving": true, "read_only_reasons": []}`,
and `"warnings": []` on `corpus/public/synthetic/comments.docx`.

If you installed with PDF preview support
(`cargo install rwml --version =0.2.0 --locked --features bundled-fonts`), also
verify PDF generation:

```sh
rwml to-pdf corpus/public/synthetic/comments.docx target/smoke.pdf --report-json target/smoke-render.json
```

From a repository checkout, you can also run the automated isolated crates.io
distribution smoke script:

```sh
python3 scripts/smoke_crate_distribution.py --registry-version 0.2.0
```

### `rwml-wasm` local smoke

In a project with `rwml-wasm@0.2.0` installed (`npm install --ignore-scripts rwml-wasm@0.2.0`):

```sh
npm audit signatures

node --input-type=module -e '
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  extractText,
  toMarkdown,
  reportJson,
  maxInputBytes,
  maxExportOutputBytes,
} from "rwml-wasm";

assert.equal(maxInputBytes(), 32 * 1024 * 1024);
assert.equal(maxExportOutputBytes(), 16 * 1024 * 1024);

assert.throws(
  () => extractText(new Uint8Array([1, 2, 3])),
  (err) => err instanceof Error && err.name === "RwmlError" && err.kind === "not_ole2",
);

const bytes = readFileSync("corpus/public/synthetic/comments.docx");
const report = JSON.parse(reportJson(bytes));
assert.equal(report.schema_version, 1);
assert.equal(report.format, "docx");
assert.ok(extractText(bytes).includes("Alpha"));
assert.ok(toMarkdown(bytes).includes("Alpha"));
console.log("rwml-wasm local smoke passed");
'
```

For full details on `rwml-wasm` API signatures, error kinds, and report JSON
fields, see [WASM response contracts](wasm-response-contracts.md).
