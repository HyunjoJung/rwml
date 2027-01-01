# Building and publishing `rwml-native`

The Node.js binding (`bindings/node/`) exposes native napi-rs addons for `rwml`
under the npm package name **`rwml-native`** with per-platform prebuilt binary
packages distributed via `optionalDependencies`.

No Rust toolchain, JVM, LibreOffice, or WebAssembly runtime is needed by
consumers installing prebuilt binaries on supported platforms.

## Package identity and toolchain floors

| Property | Value |
|---|---|
| npm main package | `rwml-native` |
| Prebuilt platform packages | `rwml-native-linux-x64-gnu`, `rwml-native-linux-arm64-gnu`, `rwml-native-darwin-x64`, `rwml-native-darwin-arm64`, `rwml-native-win32-x64-msvc` |
| Node.js runtime / ABI | Node.js `>=20` (N-API v8) |
| Module formats | CommonJS (`require("rwml-native")`), ESM (`import ... from "rwml-native"`), strict TypeScript (`index.d.ts` + `index.d.mts`) |
| Independent Cargo root | `bindings/node/Cargo.toml` + `bindings/node/Cargo.lock` |
| Core Cargo features | `rwml` `docx` + `external-wasm-bindings` (`.docx`, `.doc`, `.rtf`) — Rust MSRV **1.88** |
| Optional PDF render features | `render`, `bundled-fonts` — Rust MSRV **1.92** |

The core `rwml` crate never depends on `napi` / `napi-derive`, keeps
`#![forbid(unsafe_code)]`, and excludes `bindings/` from its published `.crate`
archive.

## Supported platforms (5 prebuilt targets)

| Platform package | OS | CPU | libc / floor | Rust target |
|---|---|---|---|---|
| `rwml-native-linux-x64-gnu` | `linux` | `x64` | `glibc` (`2.39+`, Ubuntu 24.04) | `x86_64-unknown-linux-gnu` |
| `rwml-native-linux-arm64-gnu` | `linux` | `arm64` | `glibc` (`2.39+`, Ubuntu 24.04) | `aarch64-unknown-linux-gnu` |
| `rwml-native-darwin-x64` | `darwin` | `x64` | — | `x86_64-apple-darwin` |
| `rwml-native-darwin-arm64` | `darwin` | `arm64` | — | `aarch64-apple-darwin` |
| `rwml-native-win32-x64-msvc` | `win32` | `x64` | — | `x86_64-pc-windows-msvc` |

Prebuilt Linux binaries are compiled on Ubuntu 24.04 (`glibc 2.39+`). Consumers
on older Linux distributions (`glibc < 2.39`, such as Ubuntu 22.04, Debian 12,
or RHEL 9) or musl libc should build from source or use `rwml-wasm`.

At runtime, `binding.js` checks for a locally built `./rwml-native.<triple>.node`
addon first (for local development and source builds) and then resolves the
installed platform package (`require("rwml-native-<triple>")`).

## `rwml-native` vs `rwml-wasm`

| Capability | `rwml-native` (napi-rs) | `rwml-wasm` (WebAssembly) |
|---|---|---|
| Target environment | Node.js 20+ servers & CLIs | Node.js 20+ and browsers |
| Document handle & typed API | Stateful `Document` class + direct editing methods | Stateless byte/JSON functions |
| Input size ceiling | No 32 MiB WASM ceiling (optional `maxInputBytes`) | 32 MiB input ceiling |
| Native `EditSession` edits | Direct in-memory, **no 16 MiB cap** | 16 MiB export ceiling |
| Native PDF rendering (`toPdf()`) | Included in prebuilt release binaries (`render,bundled-fonts`) | Not included |
| File path helpers (`openPath`, `savePath`) | Built-in with pre-read `maxInputBytes` check & fail-closed writes | Byte buffers only |

## Build profiles

`bindings/node/Cargo.toml` supports two profiles:

1. **Default (`docx` + `.doc` + `.rtf`, MSRV 1.88, `render` OFF):**
   - Text extraction, Markdown/HTML/`.docx` export, `reportJson()`,
     `modelJson()`, and package-preserving `.docx` editing.
   - `hasRenderSupport()` returns `false`, and `toPdf()` / `doc.toPdf()` fail
     closed with `RwmlError` (`kind === "unsupported_feature"`).
   ```sh
   node bindings/node/scripts/build.mjs
   ```
2. **Render + bundled fonts (`--features render,bundled-fonts`, MSRV 1.92+):**
   - Everything above plus native PDF preview (`toPdf()` / `doc.toPdf()`) with
     bundled Noto Sans KR (Hangul + Hanja), Arabic, and Hebrew subsets for
     reliable headless CJK/RTL rendering.
   - Release platform packages published to npm are built with
     `--features render,bundled-fonts` on Rust 1.92+.
   ```sh
   node bindings/node/scripts/build.mjs --render
   ```

## Local build, parity, and clean-consumer verification

```sh
# 1. Generate native Rust parity fixtures and expectations
cargo +1.92.0 run --manifest-path bindings/node/Cargo.toml \
  --example parity-fixtures --locked -- target/node-parity-fixtures

# 2. Verify locked third-party notices
python3 scripts/generate_node_notices.py --check --toolchain 1.92.0

# 3. Build native addon and stage platform package (add --render for PDF support)
node bindings/node/scripts/build.mjs --toolchain 1.92.0 --stage-platform target/node-platform

# 4. Pack main + platform tarballs and run package & hygiene gates
mkdir -p target/node-tarballs
npm pack ./bindings/node --pack-destination target/node-tarballs
npm pack ./target/node-platform --pack-destination target/node-tarballs
python3 scripts/check_node_package.py target/node-tarballs/*.tgz
python3 scripts/public_hygiene_audit.py --archive target/node-tarballs/rwml-native-0.3.0.tgz

# 5. Run functional, Rust parity, and clean-consumer (CJS/ESM/strict TS) tests
RWML_NODE_PARITY_DIR="$PWD/target/node-parity-fixtures" \
  node --test bindings/node/tests/test_bindings.mjs bindings/node/tests/test_rust_parity.mjs
node bindings/node/tests/test_clean_consumer.mjs target/node-tarballs
```

After any change to `bindings/node/Cargo.lock`, regenerate and commit
`bindings/node/THIRD_PARTY_NOTICES.txt`:

```sh
python3 scripts/generate_node_notices.py --toolchain 1.92.0
```

## Automated release via npm OIDC Trusted Publishing

`rwml-native` publishes from GitHub Actions using npm OIDC Trusted Publishing
and SLSA provenance (`npm publish --provenance --access public --ignore-scripts`,
with zero long-lived npm tokens or repository secrets).

### Trusted publisher and GitHub environment setup

Configure an npm Trusted Publisher on npmjs.com for **each of the 6 packages**
(`rwml-native` and the 5 platform packages `rwml-native-linux-x64-gnu`,
`rwml-native-linux-arm64-gnu`, `rwml-native-darwin-x64`,
`rwml-native-darwin-arm64`, `rwml-native-win32-x64-msvc`) with:

- **GitHub repository:** `HyunjoJung/rwml`
- **Workflow filename:** `node-package-release.yml`
  ([`.github/workflows/node-package-release.yml`](../.github/workflows/node-package-release.yml))
- **GitHub Deployment Environment:** `npm-rwml-native` (deployment tag policy
  restricted to `node-v*` tags)
- **Runtime requirements:** Node.js 24.20.0 and npm `>=11.5.1` (checked and
  upgraded in `publish` if needed)

### Why `node-v*` tags (and not `v*`)?

Core crate releases use `v*` tags, WASM uses `v*`/`wasm-v*`, and Python uses
`python-v*`. Scoping Node native releases to explicit `node-v<version>` tags
ensures core `v*` releases cannot be blocked by npm platform-package setup and
allows independent Node packaging fixes.

### Release and rehearsal flow

1. **Read-only rehearsal (`workflow_dispatch`):** dispatch **Node native package
   release** from `main` with `rehearse_publication: true`. The `verify` job
   validates exact-SHA `ci.yml`, `codeql.yml`, and `node-bindings.yml` push
   runs, `origin/main` ancestry, workflow policy, release identity, locked
   third-party notices, public hygiene, and CycloneDX SBOM generation (uploaded
   as `rwml-native-sbom-<sha>-<attempt>`). The `build-main` job packs and audits
   `rwml-native-<version>.tgz` (`rwml-native-dist-main-<attempt>`), and the
   5-target `build-platforms` matrix builds `--features render,bundled-fonts`
   platform packages (`rwml-native-dist-platform-<label>-<attempt>`), each with
   `.sha256` checksums and native-host clean-consumer smoke tests. The read-only
   `rehearse` job (no `id-token: write`, no `npm-rwml-native` environment)
   downloads `rwml-native-dist-*-<attempt>` with `digest-mismatch: error`,
   verifies all 6 `.sha256` files via `sha256sum --check --strict`, runs
   `npm publish --dry-run`, and writes `SHA256SUMS` outside the package
   staging directory under `target/release-checksums/`.
2. **Tag publication (`node-v<version>`):** pushing a `node-v<version>` tag
   pointing to an `origin/main` commit matching `Cargo.toml`,
   `bindings/node/Cargo.toml`, and `bindings/node/package.json` runs `verify`,
   `build-main`, `build-platforms`, and the protected `publish` job in
   `environment: npm-rwml-native` with
   `permissions: { contents: read, id-token: write }`.
3. **Immutable handoff, idempotent publish, & post-publish provenance verification:**
   `publish` re-verifies `origin/main` ancestry, hosted tag binding
   (`FETCH_HEAD^{commit}`), clean working tree, and exact SHA-256 digests for
   all 6 tarballs (writing `SHA256SUMS` outside `dist/` under
   `target/release-checksums/SHA256SUMS`). For each of the 6 packages (5
   platform packages first, root `rwml-native` last), it computes the local
   tarball `shasum`/`integrity` and runs an idempotent `npm view` preflight:
   if absent (`E404`), it publishes from inside `dist/` with an explicit `./`
   path (`npm publish "./<tarball>" --provenance --access public --ignore-scripts`);
   if already published, it safely skips only when `version`, `dist.shasum`,
   `dist.integrity`, `repository.url`, and `dist.attestations.provenance.predicateType`
   (`https://slsa.dev/provenance/v1`) match the local verified tarball 100%
   (failing closed on any mismatch). Finally, it polls `npm view` for all 6
   packages and verifies each package's live `dist.attestations.url` returns
   HTTP 200 with a valid `https://slsa.dev/provenance/v1` attestation.

## `rwml 0.3.0` editing ceiling note

- Native `EditSession` operations (`replaceBodyText`, `setTableCellText`,
  `setCoreProperty`, `save`, `savePath`, and `applyEditOperations` batches using
  the 13 native operations) operate directly on the retained OPC package in
  memory with **no 16 MiB adapter cap**.
- In `rwml 0.3.0`, `replaceBodySubstring`, `setBodyParagraphText`, and
  `applyEditOperations` batches containing `replace_body_substring` or
  `set_paragraph_text` delegate through `rwml::wasm::edit_docx`, which enforces
  a **16 MiB** saved `.docx` output ceiling. Use native operations for `>16 MiB`
  packages.
- In `rwml 0.3.0`, the 3 `EditSession`-only operations (`set_hyperlink_target`,
  `set_comment_text`, `fill_content_control_by_tag`) cannot be combined with
  `set_paragraph_text` or `replace_body_substring` in a single
  `applyEditOperations()` call; split them into separate calls.
