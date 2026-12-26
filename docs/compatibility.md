# Compatibility

[Back to README](../README.md) · [First success](first-success.md) · [Errors and warnings](errors-and-warnings.md)

This document describes the compatibility contract of **`rwml 0.1.8`** and
**`rwml-wasm 0.1.8`**. Reading, authoring, package-preserving editing, and PDF
preview are separate capabilities with distinct guarantees and limits.

## Format matrix

| Input | Read into `DocModel` | Write / convert to `.docx` | Package-preserving edit | Export and preview | Cargo requirement |
|---|:---:|:---:|:---:|---|---|
| `.doc` (Word 97–2003 binary, `nFib >= 0x00C1`) | Yes | Convert (`Document::to_docx`, `rwml to-docx`) | No (`EditReadOnlyReason::LegacyDoc`) | text, Markdown, HTML, PDF preview | Always available |
| `.doc` (Word 6/95, `nFib < 0x00C1`) | Rejected (`Error::UnsupportedVersion`) | No | No | No | Always available |
| Encrypted or XOR-obfuscated `.doc` | Rejected (`Error::Encrypted`) | No | No | No | Always available |
| `.docx` (OOXML WordprocessingML) | Yes | Fresh conversion (`to_docx`) or new authoring (`write_docx`) | Yes, when package and OPC metadata are complete | text, Markdown, HTML, PDF preview | `docx` (default) |
| `DocModel` built in Rust | Already modeled | `write_docx` / `try_write_docx` | Not applicable | Markdown, HTML, PDF preview | `docx` for write; `render` for PDF |

`Document::open` inspects magic bytes rather than filenames: OLE2/CFB
(`D0 CF 11 E0 A1 B1 1A E1`) routes to the `.doc` parser and ZIP (`PK\x03\x04`)
routes to the `.docx` parser when `docx` is enabled.

### Reading coverage

Both readers populate the same [`DocModel`](format-internals.md#docmodel-structure)
and expose shared text, Markdown, HTML, image, and report APIs:

- **Body and inline content:** paragraphs, headings, styles, rich character
  runs (font, size, bold, italic, underline, strike, caps/small-caps, color,
  highlight, superscript/subscript, hidden text, RTL direction), lists
  (ordered/unordered, multi-level labels), hyperlinks, inline and block images,
  page breaks, and section breaks.
- **Tables:** rows, cells, horizontal (`colspan`) and vertical (`rowspan`)
  merges, header rows, borders, cell shading, cell margins, column widths,
  alignment, and nested tables up to 64 levels deep (`MAX_MODEL_TABLE_DEPTH`).
- **Document surfaces and metadata:** `core_properties()`, `comments()`,
  `notes()` (footnotes and endnotes), `text_boxes()`, `floating_shapes()`,
  `header_footers()`, `fields()`, `fields_in_part()`, `fields_with_context()`,
  `revisions()`, and `main_text_with_revision_view()`.
- **Legacy `.doc` codepages:** compressed 8-bit pieces decode from the FIB
  language ID (including Korean cp949 and Western cp1252) in-process via
  `encoding_rs`; uncompressed pieces decode as UTF-16LE.
- **Charts and metafiles:** literal-cache core OOXML and ChartEx charts are
  modeled; WMF/EMF/EMZ/WMZ parts extract a single-raster fallback when bounded
  and otherwise remain preserved with `MetafileInfo` diagnostics and
  `UnsupportedMetafileImages` warnings.

Legacy `.doc` subdocuments (footnotes, headers/footers, annotations, endnotes,
text boxes) are exposed through `DocModel::regions` and `Document::*text()`
helpers, while the rich model flattens them into the block stream and emits
`DocumentWarning::LegacyDocFlattenedSubdocuments` when present.

## Rust version and Cargo features

| Cargo feature | Default | MSRV | Additional dependencies | Surface |
|---|:---:|:---:|---|---|
| *(none / `--no-default-features`)* | — | **1.88** | `cfb`, `encoding_rs`, `thiserror` | Legacy `.doc` reader, `DocModel`, text/Markdown/HTML export, `DocumentReport`, `rwml::wasm` |
| `docx` | Yes | **1.88** | `zip`, `quick-xml`, `flate2` | `.docx` reader, `write_docx`/`try_write_docx`, `Document::to_docx`, package-preserving edits and `EditSession`, `rwml` CLI binary |
| `render` | No | **1.92** | `krilla`, `parley`, `skrifa` | Native PDF rendering (`render_pdf*`, `try_render_pdf*`, `Document::to_pdf*`), `layout_pages_with_fonts`, `rwml to-pdf` |
| `bundled-fonts` | No | **1.92** | `render` + `rwml-fonts` | Registers bundled OFL Noto subsets (Korean/hanja, Arabic, Hebrew) via `render_pdf_bundled`, `try_render_pdf_bundled`, and `rwml to-pdf` |
| `external-wasm-bindings` | No | **1.88** | *(none)* | Keeps `rwml::wasm` helpers as Rust `Result` functions on `wasm32` when an outer crate (such as `bindings/wasm`) owns `#[wasm_bindgen]` exports |

On **Rust 1.88**, resolve dependencies with Cargo's MSRV-aware resolver (for
example `resolver = "3"` in your workspace or
`CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`), because newer releases
of `uuid` (1.27+, via `cfb`) and `zip` (9.8+) require Rust 1.89. On **Rust
1.92–1.95** with the `render` feature, use the same setting because `parlance`
0.1.2 (via `parley`) requires Rust 1.96.

## Platform support

| Platform | Core & `docx` | `render` / `bundled-fonts` | Notes |
|---|---|---|---|
| Linux | Supported | Supported | `render` requires `libfontconfig1-dev` and `pkg-config` at build time. |
| macOS | Supported | Supported | Native system font discovery works; use fixed-font APIs for deterministic font sets. |
| Windows | Supported | Supported | Corpus determinism and Python tooling tests run in Windows CI (`windows-latest`). |
| `wasm32-unknown-unknown` | Supported | Not supported | Read-only extraction, Markdown/HTML export, and JSON diagnostics via `rwml::wasm` and `rwml-wasm`. |

The crate enforces `#![forbid(unsafe_code)]` across all features and targets.

## CLI contract (`rwml`)

Building the `rwml` binary requires the default `docx` feature. `rwml to-pdf`
additionally requires `render` (and benefits from `bundled-fonts`).

| Command | Stdout | Stderr | Exit codes |
|---|---|---|---|
| `rwml extract <file.doc\|.docx>` | Normalized plain text | `ContentWarning` lines; error messages | `0` success, `1` open/`NoText`/I/O error, `64` usage |
| `rwml convert <file.doc\|.docx> [txt\|md\|html]` | Converted output (`md` default) | `ContentWarning` lines; error messages | `0` success, `1` open/I/O error, `64` usage or unknown format |
| `rwml diagnose <file.doc\|.docx>` | Compact `DocumentReport` JSON (includes `ContentWarning` entries in `warnings`) | Error messages | `0` success, `1` open/I/O error, `64` usage |
| `rwml to-docx <input.doc\|.docx> <output.docx>` | *(none)* | `ContentWarning` lines; error messages | `0` success, `1` open/write error, `64` usage |
| `rwml to-pdf <input.doc\|.docx> <output.pdf> [--report-json report.json]` | *(none)* | `ContentWarning` lines; error messages | `0` success, `1` open/render/write error, `64` usage or missing `render` feature |
| `rwml help` / `-h` / `--help` | Usage summary | *(none)* | `0` |

`rwml to-docx` writes footnotes and endnotes at the end of the body so rich
note formatting, links, images, and tables are preserved without dropping
unsupported note constructs; see [Preservation and conversion](preservation.md#fresh-conversion-to_docx-and-write_docx).

## WASM and npm (`rwml-wasm 0.1.8`)

`rwml-wasm` wraps `rwml::wasm` through `bindings/wasm`:

- **Runtime:** Node.js `>= 20` (CommonJS and ESM, synchronous initialization)
  and browsers via `rwml-wasm/web` (async `init()`).
- **Exports:** `extractText`, `toMarkdown`, `toHtml`, `reportJson`,
  `maxInputBytes`.
- **Input ceiling:** `maxInputBytes()` returns **`33,554,432` bytes (32 MiB)**.
  Inputs larger than 32 MiB throw `RwmlError` with `kind: "input_too_large"`
  before copying bytes into WASM linear memory. Non-`Uint8Array` inputs throw
  `kind: "input_type"`.
- **Scope:** Read-only. Authoring, package-preserving editing, and PDF
  rendering are intentionally excluded from `rwml-wasm`.
- **Threading:** All calls are synchronous with no streaming or cancellation;
  run large files in a Web Worker in browser applications.

See [bindings/wasm/npm/README.md](../bindings/wasm/npm/README.md) and
[docs/npm-release.md](npm-release.md) for package usage and verification.

## Markdown and HTML export boundaries

`Document::to_markdown()`, `Document::to_html()`, and `rwml convert` embed
extracted PNG, JPEG, GIF, BMP, TIFF, and WebP bytes inline as base64 `data:`
URIs in document order without writing external asset files. Markdown tables
containing images emit HTML `<table>` markup so mixed text and images stay in
order. Missing image bytes and unsupported image media types (including SVG,
metafiles without a raster fallback, and internal raw pixels) produce visible
`[image unavailable: ...]` placeholders. Callers that want separate asset files
should read `Document::images()` directly.

## PDF bounded preview

The `render` feature (`parley` + `krilla` + `skrifa`) is a **deterministic
preview and report renderer**, not a Word-exact layout engine.

### What it renders

- Selectable text with subsetted font embedding, CJK/Korean line breaking, and
  bounded Arabic/Hebrew RTL shaping.
- Page geometry, margins, landscape orientation, multi-column sections
  (up to 64 columns), running headers/footers (default/first/even), paragraph
  spacing/alignment/indentation/tabs/borders/shading, keep-with-next chains
  (bounded to 32), lists, bordered/shaded tables with merges and nested tables
  (up to 64 levels, 1,024 columns), inline/block raster images, literal-cache
  charts, hyperlinks, and bounded floating-shape hints (up to 64 overlays).
- Single-pass PDF + report output via `try_render_pdf_with_report`,
  `try_render_pdf_with_fonts_and_report`, and `Document` equivalents.
- Font-isolated diagnostic rendering via
  `try_render_pdf_with_fixed_fonts_and_report`,
  `Document::try_to_pdf_with_fixed_fonts_and_report`, and
  `layout_pages_with_fonts`: system font discovery is disabled, and missing
  visible glyph resources or unembeddable fonts return `Error::Render`.

### Explicit PDF preview boundaries

- **Not Word-exact pagination:** line breaks, page breaks, orphan/widow
  heuristics, and footnote/endnote bottom-of-page flow do not claim parity with
  Microsoft Word. `layout_pages_with_fonts` returns physical 1-based page
  numbers matching rwml's own PDF output.
- **No general floating-object reflow or complete OfficeArt:** floating shapes
  and `mc:AlternateContent` fallbacks emit `FloatingShapePlaceholderOnly`;
  vector WMF/EMF metafiles, unmodeled charts, and embedded OLE objects emit
  warnings or placeholders rather than drawing arbitrary vector/embedded
  graphics.
- **Resource ceilings:** rendering caps scene operations (`262,144`), path
  points (`1,048,576`), links (`16,384`), image resources (`4,096`), font
  resources (`4,096`), glyphs (`1,048,576`), graphics state depth (`128`),
  cell lines (`4,096`), and table columns (`1,024`).
- **Ordinary vs fixed-font fallback:** `render_pdf`, `render_pdf_with_fonts`,
  `render_pdf_bundled`, and `rwml to-pdf` allow system font fallback. Use the
  `fixed_fonts` APIs or `examples/to_pdf.rs --font ...` when strict font
  isolation is required.

For Word-exact or archival PDF conversion, use Microsoft Word or LibreOffice.

## Known parser and model limits

These bounds protect callers against hostile or degenerate inputs without
panicking:

| Limit | Value | Behavior when exceeded |
|---|---:|---|
| Single OPC ZIP part (decompressed) | 64 MiB | `Error::Docx` on required parts or `ContentWarning::UnreadablePart` on optional parts |
| Whole OPC archive (decompressed) | 512 MiB | `Error::Docx` |
| OPC ZIP entry count | 65,536 | `Error::Docx` |
| OPC metadata records (`[Content_Types].xml`, `.rels`) | 65,536 | Lossy/read-only metadata or `Error::Docx` |
| WordprocessingML XML element nesting | 512 | `Error::Docx` for body/styles/numbering/settings/extended comments; `UnreadablePart` for header/footer/note/comment parts |
| OPC metadata XML element nesting | 128 | `Error::Docx` / read-only metadata |
| `XmlTree` edit nesting / nodes / attrs per element | 256 / 8,000,000 / 65,536 | Edit returns `Error::Docx` |
| Nested table depth | 64 | Deeper DOCX tables skipped with `TooDeepPart`; `try_write_docx`/`try_render_pdf` return error |
| Embedded DOCX picture data (unique parts) | 256 MiB | Further pictures omit bytes and emit `OmittedPictures` |
| Repeated model copies (headers/footers, charts, pictures) | 128 MiB / 128 MiB / 512 MiB | First copy always kept; later copies omitted with `OmittedRepeatedHeadersFooters` / `OmittedCharts` / `OmittedPictures` |
| Field expression nesting / reads | 64 / 1,048,576 | Keeps cached text, reported as unsupported |
| Table formula cells (per formula / per document) | 1,048,576 / 16,777,216 | Keeps cached text, reported as unsupported |
| Synchronous `rwml-wasm` input size | 32 MiB | Throws `RwmlError` (`kind: "input_too_large"`) |
