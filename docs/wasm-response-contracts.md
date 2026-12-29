# WASM response contracts (`rwml-wasm`)

[Back to README](../README.md) · [npm release guide](npm-release.md) · [Errors and warnings](errors-and-warnings.md) · [Compatibility](compatibility.md)

This document specifies the public JavaScript/TypeScript API, size and resource
ceilings, structured error shape, JSON report schema, and compatibility rules
for **`rwml-wasm 0.3.0`** (built from `bindings/wasm/` over `rwml::wasm`).

`rwml-wasm` is a **synchronous** adapter over the shared `rwml` document
parser, exporters, `.docx` converter, and package-preserving `.docx` editor for
legacy Word 97–2003 `.doc`, modern `.docx`, and Rich Text Format (`.rtf`,
including `.doc`-named RTF) files. PDF rendering and bundled fonts remain
native-only (`rwml` with the `render` / `bundled-fonts` features).

## Package entry points and runtime targets

`bindings/wasm/npm/package.json` exposes conditional exports for Node.js `>= 20`
and browsers (`"sideEffects": false`, zero runtime npm dependencies):

| Import specifier | Export condition | Resolved files | Initialization |
|---|---|---|---|
| `"rwml-wasm"` | `"node"` / default | `./node/rwml_wasm.js`, `./node/rwml_wasm.d.ts` | Synchronous on `import` or `require` (no `init` export) |
| `"rwml-wasm"` | `"browser"` | `./web/rwml_wasm.js`, `./web/rwml_wasm.d.ts` | Async default export `await init(module_or_path?)` required before calling read functions |
| `"rwml-wasm/web"` | explicit browser entry | `./web/rwml_wasm.js`, `./web/rwml_wasm.d.ts` | Async default export `await init(module_or_path?)` required before calling read functions |
| `"rwml-wasm/web/rwml_wasm_bg.wasm"` | static asset export | `./web/rwml_wasm_bg.wasm` | Serve as `application/wasm` if a bundler relocates the `.wasm` file |

`web/package.json` sets `"type": "module"`. Node.js 20+ supports both CommonJS
(`require("rwml-wasm")`) and ESM (`import { ... } from "rwml-wasm"`) against the
same synchronous binding.

## Public exported API

`bindings/wasm/src/lib.rs` exports eleven functions and two TypeScript
interfaces:

| Export | Signature | Return / behavior | Core Rust backing |
|---|---|---|---|
| `maxInputBytes` | `maxInputBytes(): number` | Returns `33554432` (32 MiB), the maximum accepted input `Uint8Array` length. | `MAX_INPUT_BYTES` |
| `maxExportOutputBytes` | `maxExportOutputBytes(): number` | Returns `16777216` (16 MiB), the maximum byte length for `toMarkdown`, `toHtml`, `toDocx`, and `editDocx` outputs. | `rwml::wasm::MAX_EXPORT_OUTPUT_BYTES` |
| `maxEditOperationsJsonBytes` | `maxEditOperationsJsonBytes(): number` | Returns `1048576` (1 MiB), the maximum UTF-8 byte length for `operationsJson` passed to `editDocx`. | `rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES` |
| `maxEditOperations` | `maxEditOperations(): number` | Returns `1000`, the maximum number of operations in one `editDocx` JSON array. | `rwml::wasm::MAX_EDIT_OPERATIONS` |
| `extractText` | `extractText(bytes: Uint8Array): string` | Extracts normalized plain text from `.doc`, `.docx`, or `.rtf`. Throws `RwmlError` with `kind: "no_text"` if no alphanumeric text is present. | `rwml::wasm::extract_text` |
| `toMarkdown` | `toMarkdown(bytes: Uint8Array): string` | Exports Markdown with inline base64 `data:` URIs for supported raster images, bounded to `maxExportOutputBytes()`. | `rwml::wasm::markdown` |
| `toHtml` | `toHtml(bytes: Uint8Array): string` | Exports an HTML fragment with inline base64 `data:` URIs for supported raster images, bounded to `maxExportOutputBytes()`. | `rwml::wasm::html` |
| `reportJson` | `reportJson(bytes: Uint8Array): string` | Returns compact UTF-8 JSON combining `DocumentReport` and `ContentWarning` entries. | `rwml::wasm::report_json` |
| `toDocx` | `toDocx(bytes: Uint8Array): Uint8Array` | Converts `.doc`, `.docx`, or `.rtf` into a fresh `.docx` package bounded to `maxExportOutputBytes()`. | `rwml::wasm::to_docx` |
| `inspectEditableParagraphs` | `inspectEditableParagraphs(bytes: Uint8Array): string` | Returns compact JSON `{ schema_version, format, package_preserving, read_only_reasons, core_properties, body_block_count, paragraphs }`. | `rwml::wasm::inspect_editable_paragraphs` |
| `editDocx` | `editDocx(bytes: Uint8Array, operationsJson: string): RwmlEditResult` | Runs a JSON array of package-preserving edit operations inside an atomic `EditSession`, preserving untouched OOXML parts byte-for-byte. Fails closed with `kind: "read_only_document"` on `.doc`, `.rtf`, or non-package-preserving `.docx`. | `rwml::wasm::edit_docx` |
| `RwmlErrorObject` | `interface RwmlErrorObject extends Error` | TypeScript declaration for structured errors thrown by `rwml-wasm` functions. | `ERROR_TYPES` custom section |
| `RwmlEditResult` | `interface RwmlEditResult` | TypeScript declaration `{ readonly bytes: Uint8Array; readonly reportJson: string; readonly editedParts: string[]; readonly appliedOperations: number }` returned by `editDocx`. | `ERROR_TYPES` custom section |

### `editDocx` JSON operation schema

`operationsJson` must be a UTF-8 JSON array (`<= 1 MiB`, `<= 1,000` operations)
of objects discriminated by `"op"`. Unknown operations, missing/extra fields,
duplicate keys, or non-integer indices fail closed with
`kind: "invalid_edit_operations"`. Any failing operation rolls back the entire
`EditSession`:

| `"op"` | Required fields | Core behavior |
|---|---|---|
| `"set_paragraph_text"` | `index: number`, `text: string` | Rewrites the visible direct `w:t` text of the `index`-th direct `<w:p>` body child while preserving untouched parts and non-text siblings. Rejects paragraphs containing fields or inline content controls. |
| `"replace_body_text"` | `old: string`, `new: string` | Calls `Document::replace_body_text(old, new)` (exact `w:t` run replacement). |
| `"replace_body_substring"` | `old: string` (non-empty), `new: string` | Replaces matching substrings within accepted-current body `w:t` runs under node and attribute budgets. |
| `"replace_header_footer_text"` | `old: string`, `new: string` | Calls `Document::replace_header_footer_text(old, new)`. |
| `"replace_note_text"` | `old: string`, `new: string` | Calls `Document::replace_note_text(old, new)`. |
| `"set_core_property"` | `property: string`, `value: string` | Calls `Document::set_core_property(property, value)` for any of the 13 `core_properties` snake_case keys. |
| `"insert_body_paragraph"` | `block_index: number`, `text: string` | Calls `Document::insert_body_paragraph(block_index, text)`. |
| `"remove_body_block"` | `block_index: number` | Calls `Document::remove_body_block(block_index)`. |
| `"move_body_block"` | `from_index: number`, `to_index: number` | Calls `Document::move_body_block(from_index, to_index)`. |
| `"set_table_cell_text"` | `table_index: number`, `row_index: number`, `cell_index: number`, `text: string` | Calls `Document::set_table_cell_text(...)`. |
| `"accept_all_revisions"` | *(none)* | Calls `Document::accept_all_revisions()`. |
| `"reject_all_revisions"` | *(none)* | Calls `Document::reject_all_revisions()`. |

On the browser entry (`rwml-wasm/web` or the `"browser"` export condition),
`wasm-bindgen --target web` also generates the default async initializer
`init(module_or_path?)` (and `initSync`). Node declarations intentionally omit
the async browser initializer.

## Size, budget, and execution limits

### Adapter ceilings

| Limit | Value | Checked by | Error when exceeded |
|---|---:|---|---|
| Maximum input length (`maxInputBytes()`) | `33,554,432` bytes (32 MiB) | Checked on `Uint8Array.length` **before** copying bytes into WASM linear memory | Throws `RwmlError` with `kind: "input_too_large"`, `location: "input"`, `cause: null` |
| Input type check | Must be `Uint8Array` (and `string` for `editDocx` `operationsJson`) | Checked before copying bytes into WASM linear memory | Throws `RwmlError` with `kind: "input_type"`, `location: "input"`, `cause: null` |
| Maximum Markdown/HTML/`.docx` export (`maxExportOutputBytes()`) | `16,777,216` bytes (16 MiB) | `toMarkdown`, `toHtml`, `toDocx`, and `editDocx` | Throws `RwmlError` with `kind: "output_too_large"`, `location: "output"`, non-null `cause` |
| Maximum edit operations JSON (`maxEditOperationsJsonBytes()`) | `1,048,576` bytes (1 MiB) | `editDocx` | Throws `RwmlError` with `kind: "input_too_large"`, `location: "input"` |
| Maximum edit operations per batch (`maxEditOperations()`) | `1,000` operations | `editDocx` | Throws `RwmlError` with `kind: "invalid_edit_operations"`, `location: "input"`, non-null `cause` |

`maxExportOutputBytes()` is intentionally smaller than native Rust's
`DEFAULT_MAX_EXPORT_BYTES` (256 MiB) because WebAssembly retains the Rust
`String` while `wasm-bindgen` copies it into JavaScript memory.

### Built-in core parsing limits

`rwml-wasm 0.3.0` opens documents with `Document::open` using `rwml`'s default
`DocumentLimits` (per-call limit overrides are currently a Rust-only API):

| Core limit | Default | Behavior when exceeded |
|---|---:|---|
| Single OPC ZIP part (decompressed) | 64 MiB | Throws `RwmlError` (`kind: "docx"`) |
| Whole OPC archive (decompressed) | 512 MiB | Throws `RwmlError` (`kind: "docx"`) |
| OPC ZIP entry count | 65,536 | Throws `RwmlError` (`kind: "docx"`) |
| OPC ZIP compression method | `Stored` or `Deflated` only | Throws `RwmlError` (`kind: "docx"`) before payload read |
| Global extracted UTF-8 text | 256 MiB | Throws `RwmlError` (`kind: "docx"` for `.docx`, `"piece_table"` for `.doc`, `"rtf"` for `.rtf`) |
| XML `&` entity/character references per part | 1,048,576 | Throws `RwmlError` (`kind: "docx"`) on any `.docx` XML part |
| WordprocessingML XML element nesting | 512 | Throws `RwmlError` (`kind: "docx"`) for body, styles, numbering, settings, or extended comments; records `UnreadablePart` warning for active headers, footers, footnotes, endnotes, or comments |
| RTF group nesting / table cells (row / doc) / pictures | 512 / 1,024 / 1,000,000 / 16,384 | Throws `RwmlError` (`kind: "rtf"`, `location: "document"`) |
| OPC metadata XML element nesting | 128 | Throws `RwmlError` (`kind: "docx"`) or marks package read-only |
| Nested table depth | 64 | Deeper `.docx` tables are omitted with a `TooDeepPart` warning |
| Embedded picture data (unique `.docx` parts / cumulative `.rtf` `\pict`) | 256 MiB | Further pictures omit bytes and emit `OmittedPictures` |
| Repeated model copies (headers/footers, charts, pictures) | 128 MiB / 128 MiB / 512 MiB | First copy kept; later copies omitted with `OmittedRepeatedHeadersFooters`, `OmittedCharts`, or `OmittedPictures` |

### Synchronous execution and recovery

- All document calls (`extractText`, `toMarkdown`, `toHtml`, `reportJson`,
  `toDocx`, `inspectEditableParagraphs`, and `editDocx`) are synchronous with
  no streaming or cancellation. In browsers, run parsing, conversion, and
  editing on large files in a Web Worker to avoid blocking the UI thread.
- Parsing, conversion, editing, and export allocate additional memory beyond
  `maxInputBytes()`; the 32 MiB input check is not a total-memory or CPU-time
  limit.
- Errors return cleanly without trapping the WebAssembly instance. After a
  thrown `RwmlError` (including hostile deep nesting or invalid container
  bytes), subsequent calls on the same initialized module continue to succeed.
- Treat `toHtml(bytes)` output as untrusted document content: sanitize it or
  render it inside a sandboxed preview according to your application's security
  policy.

## Structured error contract (`RwmlErrorObject`)

Every failure thrown by `extractText`, `toMarkdown`, `toHtml`, `reportJson`,
`toDocx`, `inspectEditableParagraphs`, or `editDocx` is an `Error` instance
matching:

```ts
export interface RwmlErrorObject extends Error {
  readonly name: "RwmlError";
  readonly kind: string;
  readonly location: string;
  readonly cause: string | null;
}
```

| `kind` | `location` | `cause` | Meaning |
|---|---|---|---|
| `"input_type"` | `"input"` | `null` | Document bytes input is not a `Uint8Array`, or `operationsJson` passed to `editDocx` is not a `string`. |
| `"input_too_large"` | `"input"` | `null` or detail string | Input length exceeds `maxInputBytes()` (32 MiB), or `operationsJson` exceeds `maxEditOperationsJsonBytes()` (1 MiB). |
| `"not_ole2"` | `"container"` | `null` | Input is empty or has neither OLE2/CFB, ZIP, nor RTF (`{\rtf`) magic bytes. |
| `"cfb"` | `"container"` | detail string | OLE2/CFB compound file could not be opened or read. |
| `"missing_stream"` | `"container"` | stream name | Required legacy `.doc` stream (`WordDocument`, `0Table`, or `1Table`) is absent. |
| `"fib"` | `"document"` | detail string | Legacy `.doc` File Information Block is truncated or invalid. |
| `"piece_table"` | `"document"` | detail string | Legacy `.doc` piece table is malformed or exceeds text limits. |
| `"encrypted"` | `"document"` | `null` | Legacy `.doc` is encrypted or XOR-obfuscated. |
| `"unsupported_version"` | `"document"` | `null` | Pre-Word-97 `.doc` (Word 6/95). |
| `"no_text"` | `"document"` | `null` | `extractText` found no alphanumeric text in the opened document. |
| `"docx"` | `"document"` | detail string | Malformed `.docx`/ZIP, unsupported compression method, core-part XML nesting > 512, exceeded `.docx` `DocumentLimits`, or edit target/constraint violation. |
| `"read_only_document"` | `"document"` | detail string | `editDocx` was called on a document whose `edit.package_preserving` is `false` (`.doc`, `.rtf`, incomplete package, or lossy OPC metadata). |
| `"invalid_edit_operations"` | `"input"` | detail string | Malformed `operationsJson`, unknown `"op"`, missing/extra field, invalid property name, or operation count exceeding `maxEditOperations()`. |
| `"rtf"` | `"document"` | detail string | Malformed `.rtf` or exceeded RTF resource limits (group nesting > 512, table cell limits, picture count > 16,384, or `max_text_bytes`). |
| `"output_too_large"` | `"output"` | detail string | `toMarkdown`, `toHtml`, `toDocx`, or `editDocx` output exceeded `maxExportOutputBytes()` (16 MiB). |
| `"render"` | `"output"` | detail string | Other `rwml::Error::Render` failure. |

## JSON response schema (`reportJson`)

`reportJson(bytes)` returns compact UTF-8 JSON emitted by
`DocumentReport::to_json_with_content_warnings(&document.content_warnings())`.
Notice that `RenderReport` (also `schema_version: 1`) is a separate native-only
PDF report emitted by `rwml to-pdf --report-json` and is not produced by
`rwml-wasm`.

### Top-level object

| Field | JSON type | Contract |
|---|---|---|
| `schema_version` | integer (`1`) | Schema version constant (`DOCUMENT_REPORT_SCHEMA_VERSION = 1`). |
| `format` | `"doc" \| "docx" \| "rtf"` | Detected source container format. |
| `stats` | object | Visible model counts: `{ paragraphs, tables, figures, text_chars }` (all non-negative integers). |
| `core_properties` | object | Standard document metadata; all 13 keys are always present with value `string \| null`: `title`, `subject`, `creator`, `description`, `keywords`, `category`, `content_status`, `last_modified_by`, `created`, `modified`, `last_printed`, `revision`, `version`. |
| `custom_properties` | `Record<string, string>` | Custom string metadata sorted lexicographically by key (`{}` when absent). |
| `edit` | object | Core package-preservation capability: `{ package_preserving: boolean, read_only_reasons: Array<"legacy_doc" \| "rtf" \| "incomplete_package" \| "lossy_opc_metadata"> }`. |
| `edited_parts` | `string[]` | Package part paths modified in the committed edit session (`[]` for `reportJson(bytes)`, populated in `editDocx(bytes, ops).reportJson`). |
| `features` | object | Observed feature inventory (see below). Counts reflect observed format markers, not full layout fidelity. |
| `warnings` | array of objects | Combined list of `DocumentWarning` entries followed by `ContentWarning` entries, each discriminated by a string `kind` field. |

### `features` object

| Field | JSON type | Meaning |
|---|---|---|
| `comments` | integer | Comment anchors or records. |
| `footnotes` | integer | Footnote records. |
| `endnotes` | integer | Endnote records. |
| `text_boxes` | integer | Text-box records. |
| `tracked_insertions` | integer | Tracked insertion markers. |
| `tracked_deletions` | integer | Tracked deletion markers. |
| `tracked_moves` | integer | Tracked move markers. |
| `tracked_property_changes` | integer | Tracked formatting/property-change markers (`w:pPrChange`, `w:rPrChange`, etc.). |
| `fields` | integer | Observed field markers or instructions. |
| `field_kinds` | `Array<{ kind: string, count: number }>` | Observed field counts grouped by normalized field kind. |
| `unsupported_field_kinds` | `Array<{ kind: string, count: number }>` | Counts of fields whose computed values `rwml` cannot evaluate. |
| `unsupported_field_reasons` | `Array<{ reason: string, count: number }>` | Unsupported field counts grouped by reason: `"UnknownField"`, `"UnresolvedBookmark"`, `"UnsupportedSwitch"`, or `"NoComputedResult"`. |
| `hyperlinks` | integer | Relationship-backed or field-backed hyperlinks. |
| `content_controls` | integer | Content controls. |
| `nested_tables` | integer | Tables nested inside another table cell. |
| `floating_shapes` | integer | Floating or `mc:AlternateContent` shape markers. |
| `charts` | integer | Chart parts or references. |
| `unsupported_charts` | integer | Preserved charts not modeled into `DocModel`. |
| `ole_objects` | integer | Embedded OLE object markers. |
| `unsupported_metafiles` | integer | WMF/EMF/EMZ/WMZ parts without an extracted single-raster fallback. |
| `metafiles` | `Array<MetafileInfo>` | Best-effort metadata for preserved WMF/EMF parts: `{ path: string, format: "EMF" \| "WMF", bytes: number, compressed: boolean, width_px: number \| null, height_px: number \| null }`. |

### `warnings` array items

`reportJson(bytes)` appends `ContentWarning` entries after `DocumentWarning`
entries in the same `warnings` array. Each entry is a JSON object containing a
`kind` string and variant-specific fields:

#### Feature and capability warnings (`DocumentWarning`)

| `kind` | Additional fields |
|---|---|
| `"UnsupportedFieldEvaluation"` | `count: number`, `field_kinds: Array<{ kind: string, count: number }>` |
| `"TrackedChangesPresent"` | `insertions: number`, `deletions: number`, `moves: number` |
| `"IncompleteRevisionView"` | `property_changes: number` |
| `"FloatingShapePlaceholderOnly"` | `count: number` |
| `"ChartsPreservedButNotModeled"` | `count: number` |
| `"OleObjectsPreservedButNotModeled"` | `count: number` |
| `"UnsupportedMetafileImages"` | `count: number` |
| `"LegacyDocFlattenedSubdocuments"` | `footnotes: number`, `headers_footers: number`, `annotations: number`, `endnotes: number`, `text_boxes: number` |
| `"PackageReadOnly"` | `reasons: Array<"legacy_doc" \| "rtf" \| "incomplete_package" \| "lossy_opc_metadata">` |

#### Content-loss and symbol warnings (`ContentWarning`)

A damaged file is read as far as possible rather than refused, so consumers
that require complete extraction must inspect `warnings` for these entries (see
[Errors and warnings](errors-and-warnings.md#detecting-incomplete-documents)):

| `kind` | Additional fields | Indicates incomplete extraction? |
|---|---|---|
| `"TruncatedPart"` | `part: string`, `byte_offset: number` | Yes |
| `"MalformedPart"` | `part: string`, `byte_offset: number` | Yes |
| `"UnreadablePart"` | `part: string`, `reason: string` | Yes |
| `"TooDeepPart"` | `part: string` | Yes |
| `"OmittedRepeatedHeadersFooters"` | `sections: number` | Yes |
| `"OmittedPictures"` | `count: number` | Yes |
| `"OmittedCharts"` | `count: number` | Yes |
| `"DamagedStream"` | `stream: string` | Yes |
| `"UnmappedSymbolCharacters"` | `count: number` | No (characters kept with stored codepoints) |

### Example `reportJson` output

Pretty-printed excerpt matching the pinned v1 golden contract in
`tests/golden/document-report-v1.json`:

```json
{
  "schema_version": 1,
  "format": "docx",
  "stats": {
    "paragraphs": 1,
    "tables": 0,
    "figures": 0,
    "text_chars": 60
  },
  "core_properties": {
    "title": null,
    "subject": null,
    "creator": null,
    "description": null,
    "keywords": null,
    "category": null,
    "content_status": null,
    "last_modified_by": null,
    "created": null,
    "modified": null,
    "last_printed": null,
    "revision": null,
    "version": null
  },
  "custom_properties": {},
  "edit": {
    "package_preserving": true,
    "read_only_reasons": []
  },
  "edited_parts": [],
  "features": {
    "comments": 0,
    "footnotes": 0,
    "endnotes": 0,
    "text_boxes": 0,
    "tracked_insertions": 0,
    "tracked_deletions": 0,
    "tracked_moves": 0,
    "tracked_property_changes": 0,
    "fields": 0,
    "field_kinds": [],
    "unsupported_field_kinds": [],
    "unsupported_field_reasons": [],
    "hyperlinks": 0,
    "content_controls": 0,
    "nested_tables": 0,
    "floating_shapes": 2,
    "charts": 1,
    "unsupported_charts": 1,
    "ole_objects": 1,
    "unsupported_metafiles": 2,
    "metafiles": [
      {
        "path": "word/media/vector1.emf",
        "format": "EMF",
        "bytes": 30,
        "compressed": false,
        "width_px": null,
        "height_px": null
      }
    ]
  },
  "warnings": [
    { "kind": "FloatingShapePlaceholderOnly", "count": 2 },
    { "kind": "ChartsPreservedButNotModeled", "count": 1 },
    { "kind": "OleObjectsPreservedButNotModeled", "count": 1 },
    { "kind": "UnsupportedMetafileImages", "count": 2 }
  ]
}
```

## Backward compatibility and version evolution

`reportJson` output is contract-tested against `tests/golden/document-report-v1.json`
in `tests/report_json_contract.rs`.

### Additive changes (keep `schema_version: 1`)

The following changes are considered backward-compatible and do **not** bump
`schema_version`:

- Adding new optional or additive keys to the top-level report, `stats`,
  `core_properties`, `features`, or individual warning objects.
- Adding new `warnings[].kind` variants (mirroring Rust's `#[non_exhaustive]`
  on `ContentWarning`), new `field_kinds[].kind` strings, or new
  `RwmlErrorObject.kind` strings.
- Adding new named exports to `rwml-wasm` without changing existing signatures.

Consumers **must** ignore unknown JSON keys and handle unrecognized
`warnings[].kind` or `RwmlErrorObject.kind` values defensively rather than
assuming a closed set.

### Breaking changes (increment `schema_version` / SemVer breaking release)

The following changes require bumping `schema_version` (and a SemVer-breaking
package release):

- Removing or renaming any existing key in `reportJson`.
- Changing the JSON type or nullability contract of an existing field.
- Removing or redefining existing `format`, `warnings[].kind`, or
  `edit.read_only_reasons` values.
- Changing exported function names, parameter types, return types, or the
  `RwmlErrorObject` (`name`, `kind`, `location`, `cause`) contract.

## Consumer validation examples

### Node.js (ESM) consumer check

```js
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  extractText,
  toMarkdown,
  toHtml,
  reportJson,
  maxInputBytes,
  maxExportOutputBytes,
} from "rwml-wasm";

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

export function readAndValidateDocument(path) {
  const bytes = readFileSync(path);
  if (bytes.byteLength > maxInputBytes()) {
    throw new Error(`Input exceeds ${maxInputBytes()} bytes`);
  }

  try {
    const report = JSON.parse(reportJson(bytes));
    assert.equal(report.schema_version, 1, "Unsupported report schema_version");
    assert.ok(report.format === "doc" || report.format === "docx" || report.format === "rtf");

    const incomplete = report.warnings.filter((w) => INCOMPLETE_KINDS.has(w.kind));
    const text = extractText(bytes);
    const markdown = toMarkdown(bytes);
    const html = toHtml(bytes);

    assert.ok(Buffer.byteLength(markdown, "utf8") <= maxExportOutputBytes());
    assert.ok(Buffer.byteLength(html, "utf8") <= maxExportOutputBytes());

    return { report, incomplete, text, markdown, html };
  } catch (error) {
    if (error instanceof Error && error.name === "RwmlError") {
      throw new Error(
        `rwml-wasm rejected document (${error.kind} at ${error.location}): ${error.message}`,
        { cause: error },
      );
    }
    throw error;
  }
}
```

### Browser (`rwml-wasm/web`) consumer check

```js
import init, {
  extractText,
  toMarkdown,
  reportJson,
  maxInputBytes,
  maxExportOutputBytes,
} from "rwml-wasm/web";

let ready;

function ensureInitialized() {
  ready ??= init();
  return ready;
}

export async function inspectUploadedFile(file) {
  await ensureInitialized();

  if (file.size > maxInputBytes()) {
    throw new Error(
      `File size (${file.size} bytes) exceeds rwml-wasm limit (${maxInputBytes()} bytes)`,
    );
  }

  const bytes = new Uint8Array(await file.arrayBuffer());
  try {
    const report = JSON.parse(reportJson(bytes));
    if (report.schema_version !== 1) {
      throw new Error(`Unsupported report schema_version: ${report.schema_version}`);
    }
    return {
      format: report.format,
      stats: report.stats,
      warnings: report.warnings,
      text: extractText(bytes),
      markdown: toMarkdown(bytes),
      exportLimitBytes: maxExportOutputBytes(),
    };
  } catch (error) {
    if (error instanceof Error && error.name === "RwmlError") {
      return {
        error: {
          kind: error.kind,
          location: error.location,
          cause: error.cause,
          message: error.message,
        },
      };
    }
    throw error;
  }
}
```
