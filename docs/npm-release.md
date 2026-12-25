# Building and publishing rwml-wasm

The npm package exposes synchronous DOC/DOCX text, Markdown, HTML and JSON
diagnostics in Node and browsers. PDF rendering is outside this package. See
[the package README](../bindings/wasm/npm/README.md) for API examples and limits.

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

## First publication

Use a reviewed source revision with successful checks. Preserve the exact
verified tarball and its digest. Authenticate as the package owner using
`npm login --auth-type=web`, then publish that file:

```sh
npm publish <verified-tarball.tgz> --access public --ignore-scripts
```

No trusted-publisher setup is required for this interactive path. Local
publication does not claim CI provenance. Never rebuild between verification
and publication, and never put credentials in repository files.

After publishing, check the registry version and install that exact version
in a fresh consumer; repeat the Node/browser checks. Registry visibility can
lag a successful upload: retry the read/install checks before treating the
publication as absent. npm does not allow reusing a published name/version,
even after unpublishing. See [npm publish](https://docs.npmjs.com/cli/v11/commands/npm-publish/).

## Optional trusted publishing

After the package exists, its owner can configure a GitHub trusted publisher
for this repository and a dedicated release workflow. This requires npm
11.5.1+, Node 22.14+ and `id-token: write` in the publishing job. npm generates
provenance automatically for supported public GitHub repositories and public
packages. Add that workflow only after the package-owner configuration matches
its filename and environment; ordinary verification needs no publish token or
OIDC permission. See [npm trusted publishers](https://docs.npmjs.com/trusted-publishers/).
