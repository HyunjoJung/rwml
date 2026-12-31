# Errors and warnings

[Back to README](../README.md) · [Compatibility](compatibility.md) · [Fields and formulas](fields.md)

`rwml` separates **hard failures** (`rwml::Error`, where a document cannot be
opened, edited, saved, or rendered) from **recoverable diagnostics**:

- **`ContentWarning`** (`Document::content_warnings()`) — content stored in the
  document that is missing from, or not faithfully represented in, rwml's
  output (damaged parts/streams, deep nesting, omitted repeated content,
  unmapped symbol-font characters).
- **`DocumentWarning`** (`DocumentReport::warnings`) — feature-fidelity and
  capability notices (unevaluated fields, tracked changes, floating shapes,
  unmodeled charts/OLE/metafiles, flattened legacy subdocuments, read-only
  package status).
- **`RenderWarning`** (`RenderReport::warnings`) — PDF renderer notices
  (cached fields, shape/chart/OLE/metafile placeholders, missing or undecodable
  raster images).

## Hard errors (`rwml::Error`)

Every fallible Rust API returns `rwml::Result<T>` (`std::result::Result<T, rwml::Error>`).
In `rwml-wasm`, errors are thrown as JavaScript `Error` objects implementing
`RwmlErrorObject` (`name: "RwmlError"`, `kind`, `location`, `cause: string | null`).

| Rust `Error` variant | WASM `kind` | WASM `location` | When it occurs |
|---|---|---|---|
| `Error::NotOle2` | `"not_ole2"` | `"container"` | Input is empty or has neither OLE2/CFB, ZIP, nor RTF (`{\rtf`) magic bytes. |
| `Error::Cfb(io::Error)` | `"cfb"` | `"container"` | OLE2/CFB compound file container could not be opened or read. |
| `Error::MissingStream(&'static str)` | `"missing_stream"` | `"container"` | Required legacy `.doc` stream (`WordDocument`, `0Table`, or `1Table`) is absent. |
| `Error::Fib(&'static str)` | `"fib"` | `"document"` | Legacy `.doc` File Information Block has a bad `wIdent` (not `0xA5EC`, `0xA5DC`, or verified `0xA699` + `fExtChar`), out-of-bounds `fcMin`/`fcMac`, or is truncated. |
| `Error::PieceTable(String)` | `"piece_table"` | `"document"` | Legacy `.doc` piece table (`CLX` / `PlcPcd`) is malformed or exceeds bounds. |
| `Error::Encrypted { obfuscated: bool }` | `"encrypted"` | `"document"` | Legacy `.doc` has `fEncrypted` set (`obfuscated = true` for XOR obfuscation, `false` for RC4/CryptoAPI); refused instead of emitting ciphertext. |
| `Error::UnsupportedVersion(u16)` | `"unsupported_version"` | `"document"` | Unsupported pre-Word-97 `.doc` version (e.g., `nFib` outside supported Word 6.0/95 `101..=104`, or mismatched `0xA5EC` header with `nFib < 0x00C1`). |
| `Error::NoText` | `"no_text"` | `"document"` | `extract_text` or `rwml extract` parsed the document but found no alphanumeric text. |
| `Error::Docx(String)` | `"docx"` | `"document"` | Malformed/oversized ZIP, unsupported ZIP compression method, missing `word/document.xml`, XML nesting > 512 in required `.docx` parts, exceeded `DocumentLimits` (decompression, entry count, XML general refs, extracted text), `.docx` feature disabled, invalid edit/save operation (including saving a document opened with `skip_image_bytes`), or `try_write_docx` failure (including > 64 nested tables). |
| `Error::Rtf(String)` | `"rtf"` | `"document"` | Malformed or unsupported `.rtf` document, or exceeded RTF resource limits (group nesting > 512, table cells > 1,024 per row or 1,000,000 total, pictures > 16,384, or incremental `max_text_bytes`). |
| `Error::Render(String)` (export byte cap) | `"output_too_large"` | `"output"` | Markdown or HTML export exceeded a configured `*_with_max_bytes` limit or WASM `maxExportOutputBytes()` (`16,777,216` bytes / 16 MiB). Detectable in Rust with `Error::is_export_output_limit_exceeded()` and `Error::is_limit_exceeded()`. |
| `Error::Render(String)` (PDF render) | `"render"` | `"output"` | PDF rendering failed (`try_render_pdf*`, `try_to_pdf*`, `*_with_options*`, `layout_pages_with_fonts`), such as exceeded `RenderLimits` (`max_pages`, `max_pdf_bytes`, `max_table_depth`), no registered fixed font, unembeddable face, or missing visible glyph in fixed-font mode. |
| *(WASM guard only)* | `"input_type"` | `"input"` | Argument passed to `rwml-wasm` is not a `Uint8Array`. |
| *(WASM guard only)* | `"input_too_large"` | `"input"` | Input passed to `rwml-wasm` exceeds `maxInputBytes()` (`33,554,432` bytes / 32 MiB). |

Host callers that want to distinguish resource-budget rejections from malformed
files without parsing error strings can call `error.is_limit_exceeded()` (all
`DocumentLimits`, `RenderLimits`, and bounded export limits) or
`error.is_export_output_limit_exceeded()` (specifically `*_with_max_bytes`
Markdown/HTML export rejections).

## Content warnings (`ContentWarning` — all 9 variants)

`ContentWarning` is `#[non_exhaustive]` and returned by
`Document::content_warnings()`. A damaged file is read as far as possible
rather than rejected outright, so **an `Ok(Document)` result does not guarantee
the entire file was read cleanly**.

| Variant | JSON `kind` & payload fields | Formats | Meaning |
|---|---|---|---|
| `TruncatedPart { part, byte_offset }` | `kind: "TruncatedPart"`, `part`, `byte_offset` | `.docx`, `.rtf` | Uncompressed XML part (`.docx`) or `\binN` payload (`.rtf`, `part: "rtf"`) ended early at `byte_offset`; content before that point was read, anything after is missing. |
| `MalformedPart { part, byte_offset }` | `kind: "MalformedPart"`, `part`, `byte_offset` | `.docx` | Markup error (for example a mismatched end tag) at `byte_offset`; parsing continued, but later content may be missing or misplaced. |
| `UnreadablePart { part, reason }` | `kind: "UnreadablePart"`, `part`, `reason` | `.docx`, `.rtf` | An active `.docx` header, footer, footnote, endnote, or comment part could not be read at all, or an `.rtf` document contained a Phase 1 unmodeled construct (`part`: `"rtf:footnote"`, `"rtf:header_footer"`, `"rtf:nested_table"`, or `"rtf:shape"`). |
| `TooDeepPart { part }` | `kind: "TooDeepPart"`, `part` | `.docx` | Part contains content nested deeper than rwml reads (for example > 64 nested tables); only the over-deep content is missing. |
| `OmittedRepeatedHeadersFooters { sections }` | `kind: "OmittedRepeatedHeadersFooters"`, `sections` | `.doc`, `.docx` | Document repeated shared headers/footers past the ~128 MiB model-copy limit (`v0.1.8`). Every header/footer is complete in the first section that shows it; `sections` counts later sections missing a header/footer or its fields. |
| `OmittedPictures { count }` | `kind: "OmittedPictures"`, `count` | `.doc`, `.docx`, `.rtf` | Document held more than 256 MiB of embedded picture bytes (`.docx`/`.rtf`, or tightened `max_total_media_bytes`), repeated picture bytes past the 512 MiB model-copy limit, or contained an unsupported/empty RTF `\pict`. `count` pictures remain in the model without bytes (PDF renders a placeholder; Markdown/HTML emits `[image unavailable: ...]`; converted `.docx` writes `[rwml image placeholder: bytes unavailable]`). |
| `OmittedCharts { count }` | `kind: "OmittedCharts"`, `count` | `.docx` | Document repeated chart data past the ~128 MiB model-copy limit (`v0.1.8`). The first copy of each chart is complete; `count` later occurrences remain in the model without title, categories, and series. |
| `DamagedStream { stream }` | `kind: "DamagedStream"`, `stream` | `.doc` | Legacy `.doc` FAT/MiniFAT chains overlap, are cut short, or leave a stream unreachable (`v0.1.8`). `stream` names the first affected stream; required streams still opened, but text or pictures may be missing or wrong. |
| `UnmappedSymbolCharacters { count }` | `kind: "UnmappedSymbolCharacters"`, `count` | `.doc`, `.docx`, `.rtf` | `count` characters in symbol fonts (such as Wingdings 2 or Webdings), or symbols inserted in a `.doc`/`.rtf`, have no known Unicode mapping. Text output preserves their stored codepoints; PDFs show the glyph only if the font is available. |

### Error vs `UnreadablePart` for deep XML nesting (> 512 elements)

DOCX markup nested deeper than **512** XML elements (including unclosed tags)
is handled in two ways depending on the part:

- **Body, styles, numbering, settings, or extended comment data:**
  `Document::open` refuses the document with `Error::Docx` (for example
  `word/document.xml: XML nesting exceeds 512 elements`).
- **Active headers, footers, footnotes, endnotes, or comments:**
  `Document::open` succeeds and records `ContentWarning::UnreadablePart` with
  that part name and reason while still returning the readable body.

In contrast, exceeding `DocumentLimits::max_xml_general_refs` or
`DocumentLimits::max_decompressed_bytes` always fails `Document::open*` with
`Error::Docx` across all `.docx` parts (including `[Content_Types].xml`,
`.rels`, headers/footers, notes, comments, charts, properties, and customXml)
so budget enforcement never degrades into silent content loss.

## Document feature warnings (`DocumentWarning`)

Returned in `DocumentReport::warnings`:

| Variant (`kind` in JSON) | Fields | Meaning |
|---|---|---|
| `UnsupportedFieldEvaluation` | `count`, `field_kinds` | Fields that could not be evaluated; cached display text is preserved. |
| `TrackedChangesPresent` | `insertions`, `deletions`, `moves` | Tracked-change markup is present. |
| `IncompleteRevisionView` | `property_changes` | Tracked formatting/property changes (`w:pPrChange`, `w:rPrChange`, etc.) are present; revision text views do not reconstruct prior formatting. |
| `FloatingShapePlaceholderOnly` | `count` | Floating or `mc:AlternateContent` shape markers are present. |
| `ChartsPreservedButNotModeled` | `count` | Chart parts/references are preserved in the package but not modeled. |
| `OleObjectsPreservedButNotModeled` | `count` | Embedded OLE object markers are preserved but not modeled. |
| `UnsupportedMetafileImages` | `count` | WMF/EMF/EMZ/WMZ parts without an extracted single-raster fallback. |
| `LegacyDocFlattenedSubdocuments` | `footnotes`, `headers_footers`, `annotations`, `endnotes`, `text_boxes` | Legacy `.doc` subdocuments flattened into the body flow (also addressable via `DocModel::regions`). |
| `PackageReadOnly` | `reasons` (`legacy_doc`, `rtf`, `incomplete_package`, `lossy_opc_metadata`) | Package-preserving edits and `save()` are unavailable. |

## PDF renderer warnings (`RenderWarning`)

Returned in `RenderReport::warnings`:

| Variant (`kind` in JSON) | Fields | Meaning |
|---|---|---|
| `UnsupportedFieldEvaluation` | `count`, `field_kinds` | Unevaluated fields drawn from cached visible text. |
| `FloatingShapePlaceholderOnly` | `count` | Floating shapes rendered as bounded hints/placeholders. |
| `ChartsPreservedButNotModeled` | `count` | Unmodeled chart references not drawn. |
| `OleObjectsPreservedButNotModeled` | `count` | Embedded OLE objects not drawn. |
| `UnsupportedMetafileImages` | `count` | Unconverted WMF/EMF metafiles not drawn. |
| `MissingImageBytes` | `count` | Model images lacking bytes rendered as placeholders. |
| `UndecodableRasterImages` | `count` | Present raster bytes that the PDF backend could not decode. |

## Where warnings appear across surfaces

- **Rust library:** `doc.content_warnings()` returns `Vec<ContentWarning>`
  separately from `doc.report().warnings` (`Vec<DocumentWarning>`) and
  `rendered.report.warnings` (`Vec<RenderWarning>`). To emit combined JSON, use
  `report.to_json_with_content_warnings(&doc.content_warnings())` (available on
  both `DocumentReport` and `RenderReport`).
- **CLI (`rwml`):**
  - `rwml diagnose` writes combined `DocumentWarning` + `ContentWarning` objects
    into the JSON `warnings` array on stdout.
  - `rwml extract`, `rwml convert`, `rwml to-docx`, and `rwml to-pdf` print
    every `ContentWarning` to stderr; `rwml to-pdf --report-json` also writes
    combined `RenderWarning` + `ContentWarning` entries into the report file.
- **WASM (`rwml-wasm` / `rwml::wasm::report_json`):** `reportJson(bytes)`
  appends `ContentWarning` objects into the JSON `warnings` array alongside
  `DocumentWarning` objects.

## Detecting incomplete documents

When your pipeline needs to reject or flag partial extractions (while still
allowing symbol-font warnings or feature-fidelity warnings), check the eight
content-loss variants of `ContentWarning`:

### Rust

```rust
use rwml::{ContentWarning, Document};

fn is_incomplete(doc: &Document) -> bool {
    doc.content_warnings().iter().any(|warning| match warning {
        ContentWarning::UnmappedSymbolCharacters { .. } => false,
        ContentWarning::TruncatedPart { .. }
        | ContentWarning::MalformedPart { .. }
        | ContentWarning::UnreadablePart { .. }
        | ContentWarning::TooDeepPart { .. }
        | ContentWarning::OmittedRepeatedHeadersFooters { .. }
        | ContentWarning::OmittedPictures { .. }
        | ContentWarning::OmittedCharts { .. }
        | ContentWarning::DamagedStream { .. } => true,
        // `ContentWarning` is `#[non_exhaustive]`; treat future variants conservatively.
        _ => true,
    })
}
```

### JavaScript / TypeScript (`rwml-wasm`)

```js
import { reportJson } from "rwml-wasm";

const INCOMPLETE_KINDS = new Set([
  "TruncatedPart",
  "MalformedPart",
  "UnreadablePart",
  "TooDeepPart",
  "OmittedRepeatedHeadersFooters",
  "OmittedPictures",
  "OmittedCharts",
  "DamagedStream",
]);

export function incompleteWarnings(bytes) {
  const { warnings } = JSON.parse(reportJson(bytes));
  return warnings.filter((w) => INCOMPLETE_KINDS.has(w.kind));
}
```

Note on performance for legacy `.doc`: `Document::text()` avoids building the
rich model, whereas `Document::content_warnings()` builds the model only when a
cheap pre-check detects shared headers, pictures, or symbol-font/private-use
characters. If you already plan to call `to_markdown()`, `to_html()`, or
`to_docx()`, call `content_warnings()` afterward so the model is built at most
once.
