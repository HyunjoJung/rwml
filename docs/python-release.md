# Building and publishing `rwml-py`

The Python binding (`bindings/python/`) exposes native PyO3 + maturin `abi3-py39`
wheels for `rwml` under the PyPI distribution name **`rwml-py`** and Python import
name **`rwml_py`**.

No Rust toolchain, JVM, or LibreOffice installation is needed by consumers
installing prebuilt wheels.

## Package identity and toolchain floors

| Property | Value |
|---|---|
| PyPI distribution name | `rwml-py` |
| Python import module | `rwml_py` |
| Python ABI / minimum version | `cp39-abi3` (Python 3.9+) |
| Independent Cargo root | `bindings/python/Cargo.toml` + `bindings/python/Cargo.lock` |
| Core Cargo features | `rwml` default `docx` (`.docx`, `.doc`, `.rtf`) — Rust MSRV **1.88** |
| Optional PDF render features | `render`, `bundled-fonts` — Rust MSRV **1.92** |

The core `rwml` crate never depends on `pyo3`, keeps `#![forbid(unsafe_code)]`,
and excludes `bindings/` from its published `.crate` archive.

## Wheel feature variants

`bindings/python/Cargo.toml` exposes two build profiles:

1. **Default (`docx` + `.doc` + `.rtf`, MSRV 1.88):**
   - Text extraction, Markdown/HTML/`.docx` export, `report_json()`,
     `model_json()`, and package-preserving `.docx` editing.
   - `has_render_support()` returns `False`, and `to_pdf()` / `Document.to_pdf()`
     fail closed with `RwmlError(kind="unsupported_feature")`.
   ```sh
   maturin build --release --locked -m bindings/python/Cargo.toml
   ```
2. **Render + bundled fonts (`--features render,bundled-fonts`, MSRV 1.92+):**
   - Everything above plus native PDF preview (`to_pdf()` / `Document.to_pdf()`)
     with bundled Noto Sans KR (Hangul + Hanja), Arabic, and Hebrew subsets so
     headless Linux/container servers render CJK and RTL text reliably.
   - Release wheels published to PyPI are built with `--features render,bundled-fonts`
     on Rust 1.92+ across Linux `manylinux` (`x86_64`, `aarch64`), macOS
     (`x86_64`, `arm64`), and Windows (`x86_64`).
   ```sh
   maturin build --release --locked -m bindings/python/Cargo.toml --features extension-module,render,bundled-fonts
   ```

## Local build, parity, and clean-venv verification

```sh
# 1. Generate native Rust parity fixtures and expectations
cargo +1.92.0 run --manifest-path bindings/python/Cargo.toml \
  --example parity-fixtures --locked -- target/python-parity-fixtures

# 2. Verify locked third-party notices
python3 scripts/generate_python_notices.py --check

# 3. Build abi3 wheel (repeat with --features render,bundled-fonts for render verification)
maturin build --release --locked -m bindings/python/Cargo.toml -o target/wheels

# 4. Validate wheel contents, metadata, and typing stubs
python3 scripts/check_python_package.py target/wheels/rwml_py-*.whl

# 5. Install into a completely clean virtual environment and run tests from outside bindings/python
python3 -m venv target/py-smoke-venv
target/py-smoke-venv/bin/pip install --no-deps --force-reinstall target/wheels/rwml_py-*.whl
RWML_PYTHON_PARITY_DIR="$PWD/target/python-parity-fixtures" \
  target/py-smoke-venv/bin/python -m unittest discover -s bindings/python/tests -v
```

After any change to `bindings/python/Cargo.lock`, regenerate and commit
`bindings/python/THIRD_PARTY_NOTICES.txt`:

```sh
python3 scripts/generate_python_notices.py
```

## Automated release via PyPI OIDC Trusted Publishing

`rwml-py` publishes from GitHub Actions using PyPI OIDC Trusted Publishing
(`pypa/gh-action-pypi-publish`, no long-lived API tokens or repository secrets).

### Trusted publisher and GitHub environment setup

Configure a **Pending Publisher** (or project Trusted Publisher once created) on
[PyPI](https://pypi.org/manage/account/publishing/) with:

- **PyPI Project Name:** `rwml-py`
- **Owner:** `HyunjoJung`
- **Repository name:** `rwml`
- **Workflow name:** `python-package-release.yml`
  ([`.github/workflows/python-package-release.yml`](../.github/workflows/python-package-release.yml))
- **Environment name:** `pypi-rwml-py`

Create a protected GitHub Deployment Environment named `pypi-rwml-py` with
deployment branch/tag policy restricted to `python-v*` tags.

### Why `python-v*` tags (and not `v*`)?

Core crate releases use `v*` tags. Separating Python releases onto explicit
`python-v<version>` tags (matching `Cargo.toml`, `bindings/python/Cargo.toml`,
and `bindings/python/pyproject.toml`) guarantees that core `v*` tags cannot fail
while PyPI Trusted Publishing is being configured or when publishing a
Python-only packaging fix.

### Release and rehearsal flow

1. **Dry-run rehearsal (`workflow_dispatch`):** manually run **Python package
   release** from `main`. All platform wheels (`manylinux` x86_64/aarch64, macOS
   x86_64/arm64, Windows x86_64) and the source distribution (`sdist`) are built,
   validated with `scripts/check_python_package.py`, smoke-tested in clean
   virtual environments, audited with `scripts/public_hygiene_audit.py`, and
   uploaded as workflow artifacts alongside a CycloneDX SBOM and SHA-256
   checksums. The `publish` job does **not** run on `workflow_dispatch`.
2. **Tag publication (`python-v<version>`):** pushing a `python-v<version>` tag
   pointing at a commit on `origin/main` whose version matches `Cargo.toml`,
   `bindings/python/Cargo.toml`, and `bindings/python/pyproject.toml` runs the
   full build/verify matrix followed by the protected `publish` job in
   `environment: pypi-rwml-py` with `permissions: { contents: read, id-token: write }`.
3. **Immutable handoff:** `publish` downloads the exact verified wheel and sdist
   artifacts produced by the build jobs (strict digest check + `sha256sum`),
   never rebuilds, and publishes them to PyPI with OIDC attestation.
