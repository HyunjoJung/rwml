# rwml-native

Native Node.js bindings (napi-rs, Node.js 20+) for [`rwml`](https://github.com/HyunjoJung/rwml) — read legacy Word 97–2003 `.doc` (including Korean CP949), modern `.docx` (OOXML), and `.rtf` (including `.doc`-named RTF) documents, export Markdown/HTML/`.docx`, apply package-preserving `.docx` edits, and render native PDF previews (when built with `render`).

No JVM, LibreOffice, WebAssembly memory cap, or Rust toolchain is required when installing prebuilt binaries.

## Installation

```sh
npm install rwml-native
```

`rwml-native` installs the matching prebuilt native binary via `optionalDependencies` for:
- Linux `x64` glibc (`rwml-native-linux-x64-gnu`, Ubuntu 24.04 / glibc `2.39+`)
- Linux `arm64` glibc (`rwml-native-linux-arm64-gnu`, Ubuntu 24.04 / glibc `2.39+`)
- macOS `x64` (`rwml-native-darwin-x64`)
- macOS `arm64` (`rwml-native-darwin-arm64`)
- Windows `x64` MSVC (`rwml-native-win32-x64-msvc`)

On older Linux distributions with glibc `< 2.39` (such as Ubuntu 22.04, Debian 12, or RHEL 9) or musl libc, build from source or use [`rwml-wasm`](https://www.npmjs.com/package/rwml-wasm). For browsers or environments where native addons cannot run, use [`rwml-wasm`](https://www.npmjs.com/package/rwml-wasm).

## Quick start

### CommonJS

```js
const { openPath, hasRenderSupport, RwmlError } = require("rwml-native");

const doc = openPath("report.docx");
console.log(doc.format);          // "docx" | "doc" | "rtf"
console.log(doc.text());          // normalized plain text
console.log(doc.toMarkdown());    // GitHub-Flavored Markdown
console.log(doc.toHtml());        // semantic HTML with inline base64 images

const report = JSON.parse(doc.reportJson());
const model = JSON.parse(doc.modelJson());

// Convert legacy .doc or .rtf to .docx
const docxBuf = doc.toDocx();

// Package-preserving .docx editing (untouched ZIP parts stay byte-identical)
doc.replaceBodySubstring("Draft", "Final");
doc.setCoreProperty("title", "Final Report");
doc.savePath("report-final.docx");

// Native PDF preview (available when built with the `render` feature)
if (hasRenderSupport()) {
  const pdfBuf = doc.toPdf();
}
```

### ESM / TypeScript

```ts
import { open, extractText, RwmlError, type OpenOptions } from "rwml-native";
import { readFileSync } from "node:fs";

const opts: OpenOptions = { maxInputBytes: 32 * 1024 * 1024 };
const raw = readFileSync("report.docx");
const doc = open(raw, opts);
console.log(doc.format, extractText(raw, opts).length);
```

## Error handling

All document, limit, read-only, edit, feature, and I/O errors throw a single typed `RwmlError` (`err instanceof RwmlError === true` and `err instanceof Error === true`, shared identically between CommonJS and ESM) with `.kind`, `.message`, and optional `.details`:

- `malformed_document` — corrupt or unrecognized container/document bytes
- `encrypted_document` — encrypted or XOR-obfuscated legacy `.doc`
- `limit_exceeded` — input, decompression, text, nesting, export, or PDF page limit exceeded
- `read_only_document` — package-preserving edit attempted on `.doc`, `.rtf`, or a non-preservable `.docx`
- `edit_rejected` — invalid edit operation, out-of-range index, or edit constraint violation
- `unsupported_feature` — `toPdf()` called on a build without the `render` feature
- `no_text` — `extractText()` found no indexable text
- `io_error` — filesystem read or write error in `openPath()` / `savePath()`
- `render_error` — PDF rendering failure
- `internal_error` — unexpected internal failure (panics are always caught and never unwind into Node.js)

## Package-preserving editing and `rwml 0.3.0` limits

- Native `EditSession` operations (`replaceBodyText`, `setTableCellText`, `setCoreProperty`, `save`, `savePath`, and `applyEditOperations` batches using the 13 native operations `replace_body_text`, `replace_header_footer_text`, `replace_note_text`, `set_core_property`, `insert_body_paragraph`, `remove_body_block`, `move_body_block`, `set_table_cell_text`, `accept_all_revisions`, `reject_all_revisions`, `set_hyperlink_target`, `set_comment_text`, `fill_content_control_by_tag`) execute directly in memory against the retained OPC package with **no 16 MiB adapter cap**.
- In `rwml 0.3.0`, `replaceBodySubstring`, `setBodyParagraphText`, and `applyEditOperations` batches containing `replace_body_substring` or `set_paragraph_text` delegate through `rwml::wasm::edit_docx`, which enforces a **16 MiB** saved `.docx` output ceiling. For larger `.docx` packages (`>16 MiB`), use the native operations listed above.
- **Mixed-batch constraint (`rwml 0.3.0`):** Because `set_hyperlink_target`, `set_comment_text`, and `fill_content_control_by_tag` are `EditSession`-only (not supported by `rwml::wasm::edit_docx`), do not mix those 3 operations with `set_paragraph_text` or `replace_body_substring` inside the same `applyEditOperations()` array — execute them in separate calls.
- Legacy `.doc`, `.rtf`, and non-preservable `.docx` documents always fail closed with `RwmlError(kind="read_only_document")`, and `savePath()` never creates or truncates the destination file on failure.

## Building from source

```sh
# Default build (docx + doc + rtf, core MSRV 1.88, render OFF)
node bindings/node/scripts/build.mjs

# Render-enabled build with bundled CJK/RTL fonts (requires Rust 1.92+)
node bindings/node/scripts/build.mjs --render
```

See [`docs/node-release.md`](https://github.com/HyunjoJung/rwml/blob/main/docs/node-release.md) for platform packages, verification, and npm OIDC Trusted Publishing details.
