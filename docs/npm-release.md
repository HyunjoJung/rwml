# Building and publishing rwml-wasm

The npm package exposes synchronous DOC/DOCX text, Markdown, HTML and JSON
diagnostics in Node and browsers. PDF rendering is outside this package. See
[the package README](../bindings/wasm/npm/README.md) for quick examples,
[WASM response contracts](wasm-response-contracts.md) for exported signatures,
limits, errors, and `reportJson` schema details, and
[Binary distribution and artifact verification](binary-distribution.md) for
consumer-side provenance and checksum checks.

## Build and verify

Use Node 24.20.0, Rust 1.92.0 and wasm-bindgen-cli 0.2.126. Bootstrap dependencies
once with network access:

```sh
rustup target add wasm32-unknown-unknown --toolchain 1.92.0
cargo +1.92.0 install wasm-bindgen-cli --version 0.2.126 --locked
cargo +1.92.0 fetch --manifest-path bindings/wasm/Cargo.toml --locked
npm install --prefix target/npm-tools --ignore-scripts --no-audit --no-fund --package-lock=false --save-exact playwright@1.54.1 typescript@5.9.3
node target/npm-tools/node_modules/playwright/cli.js install chromium
```

The following builds use the committed lockfile and the local Cargo cache:

```sh
node scripts/build_wasm_package.mjs
cargo +1.92.0 run --manifest-path bindings/wasm/Cargo.toml --example package-fixtures --locked --offline -- target/wasm-fixtures
npm pack ./target/wasm-package --offline --ignore-scripts --json
```

The build requires a fresh output directory; for another attempt, pass a new
`target/wasm-package-<suffix>` path. The npm and both Rust package versions must
agree. After any change to `bindings/wasm/Cargo.lock`, including a version bump,
run `python3 scripts/generate_wasm_notices.py` and commit the regenerated notices.
Compilation is offline after bootstrap; this does not assert identical
WASM bytes across different host toolchains.

Install the resulting `.tgz` into a fresh directory with a private `package.json`,
using `npm install --prefix <consumer> --offline --ignore-scripts --no-audit
--no-fund --package-lock=false <absolute-tarball-path>`. Then run:

```sh
node tests/wasm_package_node.mjs <consumer>/node_modules/rwml-wasm target/wasm-fixtures
node tests/wasm_package_consumer.mjs <consumer> target/npm-tools target/wasm-package-files.json
node tests/wasm_package_browser.mjs <consumer>/node_modules/rwml-wasm target/wasm-fixtures target/npm-tools
```

These checks compare Korean CP949 DOC and Korean DOCX outputs with native Rust,
exercise structured errors, verify Node/browser exports and declarations, and
compare every installed file with the build inventory. The
installed WASM also checks all five PNG occurrences in the licensed
`having-images.docx` fixture for nonempty data URI targets and PNG signatures. The
[WASM npm package workflow](../.github/workflows/wasm-package.yml) runs the same
packed-consumer checks and retains the tarball, source revision and SHA-256 for
14 days. It never publishes, including on manual dispatch.

## Automated release via OIDC Trusted Publishing

`rwml-wasm` publishes automatically from GitHub Actions using npm OIDC Trusted
Publishing and SLSA provenance (no long-lived npm tokens or repository secrets).

### Trusted publisher and environment configuration

- **GitHub repository:** `HyunjoJung/rwml`
- **Workflow filename:** `wasm-package-release.yml`
  ([`.github/workflows/wasm-package-release.yml`](../.github/workflows/wasm-package-release.yml))
- **GitHub Deployment Environment:** `npm-rwml-wasm` (tag policies `v*` and `wasm-v*`)
- **Package config:** `bindings/wasm/npm/package.json` sets
  `"publishConfig": { "access": "public", "provenance": true }`
- **Runtime requirements:** Node 24.20.0 (22.14+) and npm 11.5.1+ (the `publish`
  job checks `npm --version` and upgrades to a pinned 11.x release if needed)

### Rehearsal and tag publication flow

1. **Optional dry-run rehearsal (`workflow_dispatch`):** dispatch
   `WASM npm package release` with `rehearse_publication: true` on `main`. The
   `verify` job enforces workflow policy, release identity, third-party notices,
   exact-SHA CI and CodeQL checks, Node/Chromium consumer tests, WASM size/CSP
   gates, archive hygiene, and CycloneDX SBOM generation, then uploads the
   `.tgz` candidate. The read-only `rehearse` job downloads that exact artifact,
   re-verifies its SHA-256 digest, and runs `npm publish --dry-run`. Neither job
   holds `id-token: write` or uses the `npm-rwml-wasm` environment.
2. **Tag publication (`v<version>` or `wasm-v<version>`):** pushing a release tag
   pointing to a commit on `origin/main` whose version matches `Cargo.toml`,
   `bindings/wasm/Cargo.toml`, and `bindings/wasm/npm/package.json` runs
   `verify` followed by the protected `publish` job.
3. **Immutable handoff and OIDC publish:** `publish` runs in the `npm-rwml-wasm`
   environment with `permissions: { contents: read, id-token: write }`, downloads
   the exact `.tgz` candidate uploaded by `verify`, re-verifies its SHA-256
   checksum and hosted tag, and runs:

   ```sh
   npm publish ./rwml-wasm-<version>.tgz --provenance --access public --ignore-scripts
   ```

4. **Post-publish registry and provenance verification:** after publication (or
   if an identical immutable release is already present), `publish` polls
   `npm view`, installs `rwml-wasm@<version>` in a clean consumer, runs
   `npm audit signatures --json --include-attestations`, and validates version,
   tarball `shasum`/`integrity`, and SLSA provenance binding (`HyunjoJung/rwml`,
   `.github/workflows/wasm-package-release.yml`, exact commit SHA, tag ref, and
   workflow run) with `scripts/check_npm_registry_evidence.py`.

See [npm trusted publishers](https://docs.npmjs.com/trusted-publishers/),
[npm publish](https://docs.npmjs.com/cli/v11/commands/npm-publish/), and
[Binary distribution and artifact verification](binary-distribution.md#npm-rwml-wasm-oidc-trusted-publishing-and-slsa-provenance-v1).

## First publication (bootstrap fallback)

Before a package exists on npm for the first time, if npm requires initial
package creation prior to binding the trusted publisher, the package owner can
publish the reviewed tarball once interactively via `npm login --auth-type=web`:

```sh
npm publish <verified-tarball.tgz> --access public --ignore-scripts
```

Never rebuild between verification and publication, and never put credentials in
repository files. Immediately afterward, configure the GitHub Trusted Publisher
(`HyunjoJung/rwml`, `wasm-package-release.yml`, environment `npm-rwml-wasm`) so
all subsequent releases publish exclusively through the OIDC workflow with SLSA
provenance.
