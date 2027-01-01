# rwml roadmap

This document describes the current state of `rwml` (`v0.3.0`) and its
near-term priorities — not release dates or an exhaustive feature wish list.
Follow [GitHub issues](https://github.com/HyunjoJung/rwml/issues) for current
status and discussion.

## Where `rwml 0.3.0` stands

`rwml` is a native, `#![forbid(unsafe_code)]` Rust toolkit that reads legacy
`.doc` (Word 6.0/95 and Word 97–2003 binary), modern `.docx` (OOXML
WordprocessingML), and Rich Text Format (`.rtf`) into one `DocModel`:

- **Unified reading & export:** `.doc`, `.docx`, and `.rtf` parsing, fast
  streaming `extract_text`, Markdown/HTML with inline data-URI images, feature
  reports, and explicit `ContentWarning` completeness diagnostics (including
  bounded repeated-content and damaged-stream reporting introduced in `v0.1.8`).
- **Fresh authoring & conversion:** `DocBuilder` / `write_docx` /
  `try_write_docx`, plus `Document::to_docx()` with source layout hints and
  shared header/footer deduplication.
- **Package-preserving DOCX editing:** Lazy part promotion with per-part
  payload byte stability, transactional `EditSession`, and focused edit APIs
  guarded by `EditCapability`.
- **Bounded preview rendering:** Optional `render` (`parley` + `krilla` +
  `skrifa`) and `bundled-fonts` (`rwml-fonts`) PDF previews, plus font-isolated
  diagnostic APIs and Render Oracle evidence tooling.
- **Portable interfaces:** Native `rwml` CLI binary, `rwml-wasm` npm package
  for Node.js 20+ and browsers (read, `.docx` conversion, and package-preserving
  `.docx` editing), and the 100% local WebAssembly web viewer.

See [Compatibility](docs/compatibility.md),
[Preservation and conversion](docs/preservation.md),
[Word fields and table formulas](docs/fields.md), and
[Errors and warnings](docs/errors-and-warnings.md) for current contracts.

## Priorities

### 1. Deepen bounded DOC and DOCX parsing fidelity

- Expand deterministic parsing for real-world WordprocessingML and legacy
  MS-DOC structures when backed by minimal, license-clean public reproducers.
- Keep resource bounds, linear-time scanning, and explicit `ContentWarning`
  reporting intact whenever new constructs or recovery paths are added.
- Improve legacy `.doc` subdocument and note conversion fidelity so more
  formatting, links, images, and tables carry cleanly into `Document::to_docx()`.

### 2. Broaden deterministic field evaluation carefully

- Extend supported Word field switches, cross-references, numbering, and table
  formula coverage where results are unambiguous without Word's layout engine
  or external state.
- Preserve cached display text with typed `FieldEvaluationReason` and
  `UnsupportedFieldEvaluation` diagnostics for volatile, layout-dependent, or
  over-budget expressions.

### 3. Grow preservation-safe edits only with clear ownership

- Add new package-preserving edit operations only when part ownership,
  relationship/content-type updates, and `EditSession` rollback invariants are
  explicitly tested against external validators such as `python-docx`.
- Never trade away fail-closed `EditCapability` checks or untouched-part
  byte stability for convenience.

### 4. Improve preview rendering and diagnostic evidence

- Incrementally improve model-backed PDF layout for tables, multi-column
  sections, running surfaces, lists, images, and complex scripts (Korean/CJK
  and RTL) driven by reproducible public fixtures and Render Oracle diagnostics.
- Keep ordinary rendering, bundled-font rendering, and strict font-isolated
  diagnostics cleanly separated.

### 5. Expand public fixtures and documentation clarity

- Add minimal synthetic or clearly licensed public fixtures covering producer
  quirks alongside regression tests and mature-tool oracles.
- Keep documentation, examples, CLI help, and `rwml-wasm` guides synchronized
  with released crate contracts.

## Explicit non-goals

`rwml` intentionally does **not** plan to build:

- a legacy `.doc` writer or in-place `.doc` binary editor;
- a generic low-level OOXML XML/DOM editor;
- Word-exact pagination or a drop-in replacement for Microsoft Word /
  LibreOffice archival PDF conversion;
- macro execution, external network/file fetching during field evaluation, or
  silent best-effort rewrites when a retained `.docx` package is incomplete.

## Proposing work

Open a [GitHub issue](https://github.com/HyunjoJung/rwml/issues) with a minimal
synthetic or clearly licensed public reproducer, expected behavior, and
compatibility boundary before starting large changes. Follow
[CONTRIBUTING.md](CONTRIBUTING.md) for validation gates and report security
vulnerabilities privately through the [Security policy](.github/SECURITY.md).
