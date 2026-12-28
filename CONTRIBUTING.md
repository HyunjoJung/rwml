# Contributing to rwml

Thanks for your interest in improving `rwml` — a native Rust toolkit that reads,
exports, converts, and previews legacy `.doc` (Word 97–2003 binary, [MS-DOC]),
and reads, writes, package-preservingly edits, and previews modern `.docx`
(OOXML WordprocessingML, [ECMA-376]) through one shared `DocModel`.

## Your first contribution

Start with a [good first issue] or browse [help wanted]. Documentation, usage
examples, small synthetic reproductions, and tests are welcome contributions; you
do not need to understand every Word format detail to help.

1. Read the issue and its comments, then leave a short comment if you plan to
   work on it so others can coordinate. Small documentation corrections or
   self-contained fixes can go straight to a pull request; open an issue first
   when behavior, public API, or compatibility boundaries need discussion.
2. Fork the repository and create a topic branch from `main` (`main` is
   protected, including for maintainers). Keep the change focused on one
   problem. For a bug fix, add a focused regression test that fails before the
   fix and passes afterward.
3. Open a pull request against `main` stating the problem, the change, the
   exact checks you ran, and any intentional compatibility boundary. A draft PR
   with a minimal reproduction or a specific question is welcome even before a
   fix is complete.

Run the focused checks for your changed area below before opening a PR. **You do
not need to reproduce the full release matrix locally to request review.** State
any check you could not run and why; passing the applicable hosted CI checks is
still required before merge.

If none of the listed tasks fits, open a [contribution question] with the area
you want to work on. For a short runnable entry point before choosing a task,
see [First successful file operation](docs/first-success.md). Please follow the
[Code of Conduct].

Every contribution must be reviewable from public repository material (the code,
tests, pull request, and any related issue). **Never upload confidential,
private, or proprietary documents, personal data, credentials, or files you do
not have permission to redistribute.** Report suspected vulnerabilities through
the [private security reporting channel], following the [Security Policy].

## Set up only what you need

- **Core Rust changes (legacy `.doc` and default `.docx`, MSRV `1.88.0`):**
  install [Rust through rustup], then run from the repository root:

  ```sh
  rustup toolchain install 1.88.0 --profile minimal --component rustfmt --component clippy
  cargo +1.88.0 test --lib --locked
  ```

  This uses the committed `Cargo.lock` and does not need Word, Java,
  LibreOffice, Node.js, or an external document corpus. On macOS, ensure
  rustup's `cargo` proxy comes before any Homebrew Rust installation on `PATH`.

- **Renderer, rustdoc, and public-API checks (`render` / `bundled-fonts`, MSRV
  `1.92.0`):** install Rust `1.92.0` and, on Linux, the fontconfig development
  headers:

  ```sh
  sudo apt-get update && sudo apt-get install -y libfontconfig1-dev pkg-config
  rustup toolchain install 1.92.0 --profile minimal --component rustfmt --component clippy
  cargo +1.92.0 test --lib --features render --locked
  ```

- **Documentation-only edits:** start with your editor, `git diff --check`, and
  a check of relative links, anchors, and any changed code examples.

- **Python repository scripts (hygiene, corpus, workflow policy, release
  identity):** require Python 3.11 or newer (CI runs Python 3.13). Pinned
  validation libraries (`PyMuPDF==1.28.2`, `Pillow==12.3.0`,
  `python-docx==1.2.0`) are only needed for package-preserving edit
  interoperability, render-evidence scripts, and release preflight.

- **WASM and npm package (`bindings/wasm/`):** hosted packaging uses Node.js
  `24.20.0`, Rust `1.92.0` with the `wasm32-unknown-unknown` target, and
  `wasm-bindgen-cli` `0.2.126`:

  ```sh
  rustup target add wasm32-unknown-unknown --toolchain 1.92.0
  cargo +1.92.0 install wasm-bindgen-cli --version 0.2.126 --locked
  ```

  See [Building and publishing rwml-wasm](docs/npm-release.md) for offline
  tarball packing and Playwright/Chromium browser consumer tests.

## Choose a focused check

All commands below run from the repository root. For any Rust change, also run
`cargo fmt --all -- --check` and
`cargo clippy --all-targets --locked -- -D warnings`, and run
`python3 scripts/public_hygiene_audit.py` before opening a PR.

You can append a test-name filter to any `cargo test` command while iterating.
Check that the output reports the intended tests actually ran (a result with
zero tests does not verify the change), and run the containing suite before
requesting review.

### Validation by change area

| Changed area | Start here | More context |
| --- | --- | --- |
| Documentation, prose, and links | `git diff --check`<br>`python3 scripts/public_hygiene_audit.py`<br>Verify relative links, heading anchors, and any changed example | [README](README.md), [compatibility](docs/compatibility.md), [first success](docs/first-success.md) |
| Core `.doc`/`.docx` parsers, writer, or editor | `cargo test --all-targets --locked`<br>`cargo test --all-targets --no-default-features --locked` | `src/`, [format internals](docs/format-internals.md), [preservation](docs/preservation.md) |
| CLI (`rwml` binary) | `cargo test --test cli --locked` | `src/bin/rwml.rs`, `tests/cli.rs` |
| Renderer (`--features render` / `bundled-fonts`) | `cargo clippy --all-targets --all-features --locked -- -D warnings`<br>`cargo test --all-targets --features render --locked`<br>`cargo test --doc --all-features --locked` | `src/render/`, [validation](docs/validation.md) |
| Public Rust API, rustdoc, or public fixtures | `python3 scripts/check_public_api.py`<br>`cargo test --test api_contract --test public_corpus --all-features --locked`<br>`python3 scripts/gen_public_corpus.py --check`<br>`python3 scripts/semver_check.py --toolchain 1.92.0` | `tests/api_contract.rs`, `tests/public_corpus.rs`, [public corpus](corpus/public/README.md) |
| Python scripts or workflow policy | `python3 scripts/check_workflow_policy.py`<br>`python3 scripts/check_release_identity.py`<br>`python3 -m unittest discover -s tests -p 'test_*.py'` | `scripts/`, `.github/workflows/` |
| Fuzz targets or parsing/edit/field/render fuzz surfaces | `cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked` | `fuzz/` (`parse`, `author`, `edit`, `field`, `render`) |
| Bundled fonts (`rwml-fonts/`) | `cargo clippy --manifest-path rwml-fonts/Cargo.toml --all-targets --offline -- -D warnings`<br>`cargo test --test bundled_fonts --all-features --locked`<br>`cargo test --manifest-path rwml-fonts/Cargo.toml`<br>`cargo package --manifest-path rwml-fonts/Cargo.toml` | [rwml-fonts](rwml-fonts/README.md), [provenance](rwml-fonts/PROVENANCE.md) |
| WASM adapter or npm package (`bindings/wasm/`) | `cargo clippy --manifest-path bindings/wasm/Cargo.toml --target wasm32-unknown-unknown --locked -- -D warnings`<br>`cargo build --lib --target wasm32-unknown-unknown --locked`<br>`wasm-bindgen --target nodejs --out-dir target/wasm-node target/wasm32-unknown-unknown/debug/rwml.wasm`<br>`node tests/wasm_node_smoke.cjs target/wasm-node corpus/public/synthetic/comments.docx`<br>`node tests/wasm_demo_report_format.mjs`<br>`python3 scripts/generate_wasm_notices.py --check` | [npm release guide](docs/npm-release.md), [WASM response contracts](docs/wasm-response-contracts.md), [wasm-demo](examples/wasm-demo/README.md) |
| Dependencies, lockfiles, Cargo features, or MSRV | `cargo audit`<br>`cargo deny check --locked --all-features`<br>`python3 scripts/check_release_identity.py`<br>`cargo +1.88.0 build --no-default-features --locked`<br>`cargo +1.88.0 build --locked`<br>`cargo +1.92.0 build --features render --locked` | `Cargo.toml`, `deny.toml`, `.github/dependabot.yml` |

Changes to readers, XML/ZIP handling, dependencies, rendering, or resource
limits may also trigger hosted corpus, fuzz, or render-oracle checks. Describe
the affected formats in your PR so reviewers can inspect the relevant CI runs.

## Ground rules

- **No `unsafe`.** `Cargo.toml` sets `[lints.rust] unsafe_code = "forbid"` and
  `src/lib.rs` declares `#![forbid(unsafe_code)]` (as does
  `rwml-fonts/Cargo.toml`).
- **No panics in production code.** `[lints.clippy]` denies `unwrap_used`,
  `expect_used`, `panic`, `todo`, `unimplemented`, and `unreachable`. Do not
  bypass these lints with `#[allow(...)]` in production code. Every byte access
  must be bounds-checked, and malformed or hostile input must surface as an
  `Error` or read-only warning (`ContentWarning` / `DocumentWarning`), never a
  panic. See [Errors and warnings](docs/errors-and-warnings.md).
- **Document every public item.** The crate sets `#![deny(missing_docs)]`, and
  CI builds docs with `RUSTDOCFLAGS="-D warnings"`.
- **Enforce explicit resource budgets and bounds.** `DocumentLimits` (archive
  entry, part-size, decompression, and export caps) and `RenderLimits` (page
  and rendering bounds) must hold on untrusted input across read, export, edit,
  and render paths.
- **Preserve package bytes before interpreting.** `.docx` edits mutate live
  WordprocessingML element trees and reserialize **only** touched parts; a
  no-op open → save must remain byte-stable for untouched part payloads.
- **Deterministic output.** Text/Markdown/HTML export, field evaluation,
  diagnostics, and PDF preview output must be deterministic and source-order
  stable.
- **Keep dependencies minimal and cite specifications.** The legacy `.doc` core
  depends only on `cfb`, `encoding_rs`, and `thiserror`; the default `docx`
  feature adds `zip`, `quick-xml`, and `flate2`; the opt-in `render` feature
  adds `krilla`, `parley`, and `skrifa` (`bundled-fonts` adds `rwml-fonts`).
  Trace format behavior to [MS-DOC], [MS-CFB], or [ECMA-376] and cite the
  relevant section in comments and PR descriptions.

## Dependency and MSRV constraints

`rwml` enforces strict MSRV floors, synchronized multi-package lockfiles, and
pinned GitHub Actions SHAs across `.github/dependabot.yml`, `Cargo.toml`,
`scripts/package-identities.json`, and `scripts/check_workflow_policy.py`:

- **Core MSRV (`1.88`):** `uuid >= 1.27` (pulled in via `cfb`) and `zip >= 9.8`
  require Rust `1.89+`, so both are intentionally ignored in
  `.github/dependabot.yml` to preserve the Rust `1.88` core floor. `quick-xml`
  semver-minor updates are also held for deliberate review.
- **Render MSRV (`1.92`):** `parlance >= 0.1.2` (pulled in via `parley`) and
  `parley >= 0.14` require Rust `1.96+`, and `parley >= 0.12` introduces
  breaking `render` API changes. Both `parlance >= 0.1.2` and `parley >= 0.12`
  are intentionally held back in `.github/dependabot.yml` until a coordinated
  render upgrade.
- **Multi-package identity alignment:** `Cargo.toml` (`rwml`, core MSRV `1.88`,
  `render` MSRV `1.92`), `rwml-fonts/Cargo.toml` (MSRV `1.74`),
  `bindings/wasm/Cargo.toml` (MSRV `1.88`), and `bindings/wasm/npm/package.json`
  must share one version, and `wasm-bindgen` is pinned to `=0.2.126` across
  `Cargo.lock`, `bindings/wasm/Cargo.lock`, and `fuzz/Cargo.lock`. Verify with
  `python3 scripts/check_release_identity.py`.
- **GitHub Actions SHA pins:** every workflow action uses a pinned 40-character
  commit SHA checked against `REVIEWED_ACTION_PINS` in
  `scripts/check_workflow_policy.py`. Whenever you update an action SHA in
  `.github/workflows/`, update `REVIEWED_ACTION_PINS` in the same PR and run
  `python3 scripts/check_workflow_policy.py`. (`dtolnay/rust-toolchain` ref
  updates are ignored by Dependabot because MSRV changes are deliberate.)
- **WASM lockfile and third-party notices:** whenever dependencies affecting
  `bindings/wasm/` change, keep `bindings/wasm/Cargo.lock` synchronized and
  regenerate `bindings/wasm/THIRD_PARTY_NOTICES.txt` with
  `python3 scripts/generate_wasm_notices.py` (verified in CI with `--check`).

## Pull request checklist

AI coding tools are optional external aids: `rwml` does not require `AGENTS.md`
or any repository-level AI configuration, and AI-assisted submissions must meet
the same understanding, verification, and public-explanation bar as hand-written
code. When resolving an issue, link it with `Closes #N` only when the merged PR
fully satisfies it.

Before requesting review, check the items that apply to your change:

- [ ] Formatting passes (`cargo fmt --all -- --check`)
- [ ] Clippy passes with warnings denied (`cargo clippy --all-targets --locked -- -D warnings`, plus `--no-default-features` and `--all-features` when touching feature boundaries or rendering)
- [ ] Relevant tests pass (`cargo test` for the changed area, including a focused regression test for bug fixes)
- [ ] Public hygiene passes (`python3 scripts/public_hygiene_audit.py`)
- [ ] Public API changes checked with `python3 scripts/check_public_api.py` and `python3 scripts/semver_check.py --toolchain 1.92.0` (when touching public items, features, or docs)
- [ ] Workflow or action changes checked with `python3 scripts/check_workflow_policy.py` (when touching `.github/workflows/`)
- [ ] `git status --short` confirms no confidential/private documents, personal paths, credentials, unlicensed fixtures, or local tool caches are included
- [ ] PR description explains what changed, why, the exact verification commands run, and any intentional compatibility boundary or deferred scope

## Full integration validation (reference)

Maintainers and contributors working across multiple surfaces can run the full
local integration gate below. It is a reference matching `.github/workflows/ci.yml`,
not a prerequisite for opening a focused or draft PR.

Install the pinned security and SemVer tools if not already available:

```sh
cargo install cargo-audit --version 0.22.1 --locked
cargo install cargo-semver-checks --version 0.48.0 --locked
cargo install cargo-deny --locked
```

Run the core integration checks (fetch tags first with `git fetch --tags` so
`semver_check.py` resolves the latest stable `v*` baseline tag):

```sh
python3 scripts/public_hygiene_audit.py
python3 scripts/check_workflow_policy.py
python3 scripts/check_release_identity.py
cargo audit
cargo deny check --locked --all-features
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --no-default-features --all-targets --locked -- -D warnings
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo clippy --manifest-path rwml-fonts/Cargo.toml --all-targets --offline -- -D warnings
cargo test --all-targets --locked
cargo test --all-targets --no-default-features --locked
cargo test --all-targets --features render --locked
cargo test --test bundled_fonts --all-features --locked
cargo test --doc --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features --locked
python3 scripts/check_public_api.py
python3 scripts/semver_check.py --toolchain 1.92.0
python3 scripts/gen_public_corpus.py --check
python3 -m unittest discover -s tests -p 'test_*.py'
cargo check --manifest-path fuzz/Cargo.toml --all-targets --locked
version=$(python3 -c "import pathlib,tomllib; print(tomllib.loads(pathlib.Path('Cargo.toml').read_text(encoding='utf-8'))['package']['version'])")
cargo package --locked --config 'patch.crates-io.rwml-fonts.path="rwml-fonts"'
python3 scripts/check_core_package.py "target/package/rwml-${version}.crate"
python3 scripts/public_hygiene_audit.py --archive "target/package/rwml-${version}.crate"
```

To reproduce the external pinned public Word corpus baseline locally:

```sh
python3 scripts/fetch-public-corpus.py
cargo run --release --bin rwml --locked -- corpus-report local/public-corpus > target/public-corpus-report.json
python3 scripts/verify_public_baseline.py \
  --corpus-report target/public-corpus-report.json \
  --manifest local/public-corpus/manifest.json \
  --expectations tests/oracles/public-corpus-expectations.json \
  --baseline tests/oracles/public-corpus-baseline.json \
  --readme README.md \
  --readme-ko README.ko.md \
  --validation-doc docs/validation.md
```

For deeper oracle, packaging, and provenance workflows, see:

- [Validation and reproducibility](docs/validation.md) (public corpus, external
  baseline, edit interoperability, and Render Oracle)
- [Building and publishing rwml-wasm](docs/npm-release.md) (Node/browser npm
  tarball verification and OIDC Trusted Publishing)
- [Binary distribution and artifact verification](docs/binary-distribution.md)
  (native CLI candidates, CycloneDX SBOM, and crates.io/npm verification)

## Release validation

Release publication is maintainer-controlled and tag-bound (`v*` for crates.io
and GitHub Releases; `v*` or `wasm-v*` for `rwml-wasm` on npm). Do not create a
release tag or publish a package from a contributor branch.

The release workflow verifies that the tag points at an exact revision on
protected `origin/main` with green exact-SHA `CI` and `CodeQL` push runs, checks
public-API compatibility against the previous stable tag's lockfile, generates
strict render and extraction evidence, packages `rwml-fonts` and `rwml`, records
SHA-256 digests and a CycloneDX 1.5 SBOM, and attaches the verified assets to
the GitHub Release. See [Binary distribution and artifact verification](docs/binary-distribution.md)
and [Building and publishing rwml-wasm](docs/npm-release.md) for the full
hosted release pipelines.

The GitHub Release notes start with the version's dated `CHANGELOG.md` section
(replace `Unreleased` with the release date before tagging). Preview the text
with:

```sh
python3 scripts/release_notes.py --version X.Y.Z
```

To reproduce the local non-publishing release evidence and package contract
(requires a clean worktree, pinned `cargo-audit`, and local LibreOffice; all
generated files stay under the ignored `target/release-preflight/` tree):

```sh
cargo audit
python3 scripts/release_preflight.py --output-dir target/release-preflight
```

The preflight creates a platform-correct virtual environment pinned to
`PyMuPDF==1.28.2`, `Pillow==12.3.0`, and `python-docx==1.2.0`; runs the Python
tooling tests without optional image-metric skips; generates and externally
opens all 21 package-preserving edit outputs; requires the exact three Apache
POI and three LibreOffice legacy oracles; and produces both crate archives plus
the revision-bound evidence manifest without any registry or GitHub write path.

## Tests and fixtures

- `.doc` unit tests build minimal valid OLE2/`.doc` files in memory so the
  parser is exercised end-to-end without private binary fixtures; `.docx` tests
  drive the public API (`Document::open`, `fields()`, `write_docx`,
  `edit_session()`, and exporters) and the synthetic public corpus under
  `corpus/public/`.
- Prefer TDD (a failing test first) for behavior changes. When fixing a
  real-world file, add a focused regression test capturing the structural quirk
  (piece table shape, encoding, control marks, element layout, package
  relationship, or rendering input) rather than committing the original
  document.
- Contributed fixtures must be synthetic or clearly licensed for public
  redistribution and recorded per [`corpus/public/PROVENANCE.md`](corpus/public/PROVENANCE.md).
- Fuzz targets under `fuzz/` (`parse`, `author`, `edit`, `field`, `render`) run
  in `.github/workflows/fuzz.yml` with deterministic seed replay
  (`scripts/fuzz_seeds.py`). On Linux/macOS with nightly Rust and `cargo-fuzz`,
  run a target locally with:

  ```sh
  cargo +nightly fuzz run parse -- -max_total_time=20
  ```

## Scope, Code of Conduct, and Security

`rwml` maps both `.doc` and `.docx` into one shared `DocModel`. Legacy `.doc`
supports reading, inspection, export, conversion, and preview, with no writer or
in-place editing path. Modern `.docx` additionally supports fresh writing and
bounded package-preserving edits. Preview-grade PDF rendering is not a
LibreOffice/Word replacement, and layout-exact pagination is intentionally out
of scope; see the [Roadmap](README.md#roadmap).

By participating, you agree to the repository's [Code of Conduct]. Report
security vulnerabilities privately through the
[private security reporting channel] following the [Security Policy].

[good first issue]: https://github.com/HyunjoJung/rwml/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22good%20first%20issue%22
[help wanted]: https://github.com/HyunjoJung/rwml/issues?q=is%3Aissue%20is%3Aopen%20label%3A%22help%20wanted%22
[contribution question]: https://github.com/HyunjoJung/rwml/issues/new?template=contribution_question.md
[Code of Conduct]: .github/CODE_OF_CONDUCT.md
[Security Policy]: .github/SECURITY.md
[private security reporting channel]: https://github.com/HyunjoJung/rwml/security/advisories/new
[Rust through rustup]: https://rustup.rs/
[MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/ccd7b486-7881-484c-a137-51170af7cc22
[MS-CFB]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/53989ce4-7b05-4f8d-829b-d08d6148375b
[ECMA-376]: https://ecma-international.org/publications-and-standards/standards/ecma-376/
